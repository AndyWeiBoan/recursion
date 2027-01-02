//! A terminal: the daemon runs the shell, here its screen is kept (alacritty_terminal) and drawn,
//! and what is typed goes back as the bytes a terminal sends (ui/src/terminals.ts).

use crate::look::look;
use crate::themes::{Palette, Screen};
use crate::view::{Act, Window};
use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Term as Emulator, TermMode};
use alacritty_terminal::vte::ansi::{Color as Ansi, CursorShape, NamedColor, Processor, Rgb};
use cpui::{Color, Font, FontKind, FontSpec, Key, KeyCode, Rect, Response, Shortcut, Sizing, Typed, Ui};
use serde_json::json;
use std::cell::RefCell;
use std::rc::Rc;
use crate::sys::time::{Duration, Instant};

/// The sizes it may be written in (ui/src/appearance.ts).
pub const SIZES: std::ops::RangeInclusive<u8> = 9..=24;
pub const SIZE: u8 = 13;

/// Its lines' height at a size (terminals.ts: 1.15 of the font's own).
fn line(size: f32) -> f32 {
    (size * 1.32 * 1.15).ceil()
}
/// The first of our own stacks (`fonts`).
const FACE: FontKind = FontKind::Custom(0);
const BLINK: u128 = 530;

/// The terminals' fonts, as in the app (ui/src/appearance.ts): each covers what those before lack.
pub fn fonts(set: &mut cpui::FontSet, own: &str) {
    let all = ["JetBrains Mono", "SF Mono", "Menlo", "JetBrainsMono Nerd Font Mono", "Symbols Nerd Font Mono", "Hack Nerd Font Mono", "Noto Sans Mono CJK TC", "PingFang TC"];
    let there = [own].into_iter().filter(|f| !f.is_empty()).chain(all).map(|f| FontSpec::Name(f.into())).filter(|f| f.check().is_ok()).collect();
    // `!=` stays two characters, each in its cell.
    let plain = [*b"calt", *b"liga"].map(|tag| cpui::FontFeature::new(tag, 0));
    set.stacks.insert(0, cpui::FontStack::monospaced(there).features(plain));
}

/// What the daemon says of a terminal.
#[derive(Debug, Clone, PartialEq)]
pub enum News {
    /// All that was put out so far, sent once it is attached to.
    Replay(Vec<u8>),
    Out(Vec<u8>),
    Exit,
}

#[derive(Clone, Default)]
struct Heard(Rc<RefCell<Vec<Event>>>);

impl EventListener for Heard {
    fn send_event(&self, e: Event) {
        self.0.borrow_mut().push(e);
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Size {
    cols: usize,
    rows: usize,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.rows
    }

    fn screen_lines(&self) -> usize {
        self.rows
    }

    fn columns(&self) -> usize {
        self.cols
    }
}

pub struct Term {
    emu: Emulator<Heard>,
    parser: Processor,
    heard: Heard,
    size: Size,
    /// The size it is written in, and its lines' height.
    px: f32,
    line: f32,
    /// The size asked for by its place, and since when: told once it holds still.
    wants: Option<(Size, Instant)>,
    attached: bool,
    pub exited: bool,
    /// Less than a line scrolled.
    rest: f32,
    /// The button held in it is the program's, and where it was last told of.
    told: Option<(u8, usize, usize)>,
    /// Shown solid from here, blinking after.
    since: Instant,
    pub focus: bool,
    /// What a browser's clipboard had, once it says so.
    #[cfg(target_arch = "wasm32")]
    pasted: (std::sync::mpsc::Sender<Option<String>>, std::sync::mpsc::Receiver<Option<String>>),
}

impl Term {
    pub fn new() -> Term {
        let (heard, size) = (Heard::default(), Size { cols: 80, rows: 24 });
        let emu = Emulator::new(Config { scrolling_history: 10_000, ..Config::default() }, &size, heard.clone());
        Term { emu, parser: Processor::new(), heard, size, px: SIZE as f32, line: line(SIZE as f32), wants: None, attached: false, exited: false, rest: 0.0, told: None, since: Instant::now(), focus: true, #[cfg(target_arch = "wasm32")] pasted: std::sync::mpsc::channel() }
    }

    /// The daemon went: attached to again once it is back.
    pub fn lost(&mut self) {
        self.attached = false;
    }

    /// Takes in what the shell put out, and gives back what the terminal answers to it.
    pub fn hear(&mut self, news: News, look: &Screen) -> String {
        let mut answer = String::new();
        match news {
            News::Replay(bytes) => {
                let at = self.size;
                self.emu = Emulator::new(Config { scrolling_history: 10_000, ..Config::default() }, &at, self.heard.clone());
                self.parser = Processor::new();
                self.exited = false;
                self.parser.advance(&mut self.emu, &bytes);
                // Asked then, and answered then.
                self.heard.0.borrow_mut().clear();
            }
            News::Out(bytes) => {
                self.parser.advance(&mut self.emu, &bytes);
                for e in self.heard.0.borrow_mut().drain(..) {
                    match e {
                        Event::PtyWrite(s) => answer.push_str(&s),
                        Event::ColorRequest(i, f) => {
                            let [r, g, b] = rgb(indexed(i, look));
                            answer.push_str(&f(Rgb { r, g, b }));
                        }
                        Event::TextAreaSizeRequest(f) => {
                            answer.push_str(&f(WindowSize { num_lines: self.size.rows as u16, num_cols: self.size.cols as u16, cell_width: 8, cell_height: self.line as u16 }));
                        }
                        // The clipboard is the human's: no program reads or writes it from here.
                        _ => {}
                    }
                }
            }
            News::Exit => self.exited = true,
        }
        answer
    }

    fn fit(&mut self, size: Size) {
        self.size = size;
        self.emu.resize(size);
    }

    fn mode(&self) -> TermMode {
        *self.emu.mode()
    }

    /// Text put in at once, as the program inside asked to be told of it.
    fn paste(&self, text: &str) -> String {
        let text = text.replace("\r\n", "\r").replace('\n', "\r");
        match self.mode().contains(TermMode::BRACKETED_PASTE) {
            // Nothing in it can end the paste early.
            true => format!("\x1b[200~{}\x1b[201~", text.replace('\x1b', "")),
            false => text,
        }
    }

    /// What the clipboard has. A browser tells it later: then it is put in by `pasted`.
    #[cfg(not(target_arch = "wasm32"))]
    fn clipboard(&self, ui: &Ui<'_>) -> Option<String> {
        ui.clipboard_text()
    }
    #[cfg(target_arch = "wasm32")]
    fn clipboard(&self, ui: &Ui<'_>) -> Option<String> {
        let (to, waker) = (self.pasted.0.clone(), ui.waker());
        crate::sys::later(async move {
            let _ = to.send(crate::sys::clipboard().await);
            waker.wake();
        });
        None
    }

    #[cfg(target_arch = "wasm32")]
    fn pasted(&mut self, acts: &mut Vec<Act>, panel: &str) {
        while let Ok(got) = self.pasted.1.try_recv() {
            match got {
                Some(t) => acts.push(input(panel, &self.paste(&t))),
                None => acts.push(Act::Say(tr!("瀏覽器不讓這一頁讀剪貼簿。請在終端機裡按 Ctrl+V（Mac 是 ⌘V）貼上。").into())),
            }
        }
    }

    fn point(&self, (x, y): (f32, f32), wide: f32) -> (Point, Side) {
        let col = (x / wide).max(0.0);
        let row = (y / self.line).clamp(0.0, self.size.rows as f32 - 1.0) as i32;
        let side = if col.fract() < 0.5 { Side::Left } else { Side::Right };
        let last = self.size.cols - 1;
        let (col, side) = if col as usize > last { (last, Side::Right) } else { (col as usize, side) };
        (Point::new(alacritty_terminal::index::Line(row - self.emu.grid().display_offset() as i32), Column(col)), side)
    }

    /// What is on it, line by line.
    #[cfg(test)]
    pub fn text(&self) -> String {
        let (last, off) = (self.size.rows as i32 - 1, self.emu.grid().display_offset() as i32);
        self.emu.bounds_to_string(Point::new(alacritty_terminal::index::Line(-off), Column(0)), Point::new(alacritty_terminal::index::Line(last - off), Column(self.size.cols - 1))).trim_end().into()
    }
}

/// The bytes of a key, as xterm sends them. None: it types text, which comes by itself, or nothing.
fn bytes(s: Shortcut, mode: TermMode) -> Option<String> {
    let m = s.mods;
    let n = 1 + m.shift as u8 + 2 * m.alt as u8 + 4 * m.ctrl as u8;
    let esc = if m.alt { "\x1b" } else { "" };
    let arrow = |c: char| match (n, mode.contains(TermMode::APP_CURSOR)) {
        (1, true) => format!("\x1bO{c}"),
        (1, false) => format!("\x1b[{c}"),
        _ => format!("\x1b[1;{n}{c}"),
    };
    let tilde = |k: u8| if n == 1 { format!("\x1b[{k}~") } else { format!("\x1b[{k};{n}~") };
    let first = |c: char| if n == 1 { format!("\x1bO{c}") } else { format!("\x1b[1;{n}{c}") };
    Some(match s.key {
        KeyCode::Named(k) => match k {
            Key::Up => arrow('A'),
            Key::Down => arrow('B'),
            Key::Right => arrow('C'),
            Key::Left => arrow('D'),
            Key::Home => arrow('H'),
            Key::End => arrow('F'),
            Key::Insert => tilde(2),
            Key::Delete => tilde(3),
            Key::PageUp => tilde(5),
            Key::PageDown => tilde(6),
            Key::F1 => first('P'),
            Key::F2 => first('Q'),
            Key::F3 => first('R'),
            Key::F4 => first('S'),
            Key::F5 => tilde(15),
            Key::F6 => tilde(17),
            Key::F7 => tilde(18),
            Key::F8 => tilde(19),
            Key::F9 => tilde(20),
            Key::F10 => tilde(21),
            Key::F11 => tilde(23),
            Key::F12 => tilde(24),
            Key::Enter => format!("{esc}\r"),
            Key::Tab if m.shift => "\x1b[Z".into(),
            Key::Tab => format!("{esc}\t"),
            Key::Backspace => format!("{esc}{}", if m.ctrl { '\x08' } else { '\x7f' }),
            Key::Escape => format!("{esc}\x1b"),
            Key::Space if m.ctrl => format!("{esc}\0"),
            _ => return None,
        },
        KeyCode::Char(c) if m.ctrl => {
            let b = match c {
                'a'..='z' => c as u8 & 0x1f,
                '@' | '2' => 0,
                '[' | '3' => 0x1b,
                '\\' | '4' => 0x1c,
                ']' | '5' => 0x1d,
                '^' | '6' => 0x1e,
                '_' | '/' | '-' | '7' => 0x1f,
                '8' => 0x7f,
                _ => return None,
            };
            format!("{esc}{}", b as char)
        }
        KeyCode::Char(_) => return None,
    })
}

/// A move of the mouse, told to a program that asked for them.
fn mouse(mode: TermMode, button: u8, down: bool, (col, row): (usize, usize)) -> String {
    if mode.contains(TermMode::SGR_MOUSE) {
        return format!("\x1b[<{button};{};{}{}", col + 1, row + 1, if down { 'M' } else { 'm' });
    }
    // The old way holds no place past 223, and a release says no button.
    if col > 94 || row > 94 {
        return String::new();
    }
    let b = if down { button } else { 3 };
    ["\x1b[M".to_string(), ((32 + b) as char).into(), ((33 + col) as u8 as char).into(), ((33 + row) as u8 as char).into()].concat()
}

/// Files let go over it: their paths, quoted where the shell would take them apart.
pub fn paths(files: &[std::path::PathBuf]) -> String {
    let plain = |p: &str| p.chars().all(|c| c.is_alphanumeric() || "_@%+=:,./~-".contains(c));
    files.iter().map(|p| p.to_string_lossy()).map(|p| if plain(&p) { p.to_string() } else { format!("'{}'", p.replace('\'', "'\\''")) }).fold(String::new(), |all, p| all + &p + " ")
}

fn rgb(c: Color) -> [u8; 3] {
    [c.r, c.g, c.b].map(|v| (v * 255.0).round() as u8)
}

fn of(c: Rgb) -> Color {
    Color::hex((c.r as u32) << 16 | (c.g as u32) << 8 | c.b as u32)
}

fn indexed(i: usize, look: &Screen) -> Color {
    let level = |n: usize| if n == 0 { 0 } else { 55 + 40 * n as u32 };
    match i {
        0..16 => look.ansi[i],
        16..232 => {
            let n = i - 16;
            Color::hex(level(n / 36) << 16 | level(n / 6 % 6) << 8 | level(n % 6))
        }
        232..256 => Color::hex((8 + 10 * (i as u32 - 232)) * 0x010101),
        i if i == NamedColor::Background as usize => look.bg,
        i if i == NamedColor::Cursor as usize => look.cursor,
        i if (NamedColor::DimBlack as usize..=NamedColor::DimWhite as usize).contains(&i) => look.ansi[i - NamedColor::DimBlack as usize].mix(look.bg, 0.5),
        _ => look.fg,
    }
}

/// Lines and blocks that must meet those of the cells beside them are drawn, not written: a font's
/// stop short of a line higher than its own.
fn drawn(p: &mut cpui::Painter<'_>, c: char, at: Rect, ink: Color) -> bool {
    let Rect { x, y, w, h } = at;
    let (cx, cy) = ((x + w / 2.0).round(), (y + h / 2.0).round());
    // Left, right, up, down: 1 for a thin line, 2 for a thick one.
    let arms = match c {
        '─' => [1, 1, 0, 0],
        '━' => [2, 2, 0, 0],
        '│' => [0, 0, 1, 1],
        '┃' => [0, 0, 2, 2],
        '┌' | '╭' => [0, 1, 0, 1],
        '┐' | '╮' => [1, 0, 0, 1],
        '└' | '╰' => [0, 1, 1, 0],
        '┘' | '╯' => [1, 0, 1, 0],
        '├' => [0, 1, 1, 1],
        '┤' => [1, 0, 1, 1],
        '┬' => [1, 1, 0, 1],
        '┴' => [1, 1, 1, 0],
        '┼' => [1, 1, 1, 1],
        '┏' => [0, 2, 0, 2],
        '┓' => [2, 0, 0, 2],
        '┗' => [0, 2, 2, 0],
        '┛' => [2, 0, 2, 0],
        '┣' => [0, 2, 2, 2],
        '┫' => [2, 0, 2, 2],
        '┳' => [2, 2, 0, 2],
        '┻' => [2, 2, 2, 0],
        '╋' => [2, 2, 2, 2],
        '╴' => [1, 0, 0, 0],
        '╵' => [0, 0, 1, 0],
        '╶' => [0, 1, 0, 0],
        '╷' => [0, 0, 0, 1],
        _ => [0; 4],
    };
    if matches!(c, '╭' | '╮' | '╰' | '╯') {
        let r = (w / 2.0).min(4.0);
        let (dx, dy) = (if arms[1] == 1 { 1.0 } else { -1.0 }, if arms[3] == 1 { 1.0 } else { -1.0 });
        let (mx, my) = (cx + 0.5, cy + 0.5);
        let (ex, ey) = (if dx > 0.0 { x + w } else { x }, if dy > 0.0 { y + h } else { y });
        p.rect(Rect::new(ex.min(mx + dx * r), cy, (ex - mx - dx * r).abs(), 1.0), ink);
        p.rect(Rect::new(cx, ey.min(my + dy * r), 1.0, (ey - my - dy * r).abs()), ink);
        let bend = |i: usize| {
            let (s, c) = (std::f32::consts::FRAC_PI_2 * i as f32 / 5.0).sin_cos();
            (mx + dx * r * (1.0 - s), my + dy * r * (1.0 - c))
        };
        (0..5).for_each(|i| p.line(bend(i), bend(i + 1), 1.0, ink));
        return true;
    }
    if arms != [0; 4] {
        let most = *arms.iter().max().unwrap_or(&1) as f32;
        for (i, t) in arms.into_iter().enumerate().filter(|(_, t)| *t > 0) {
            let t = t as f32;
            let (l, u) = (cx - (t - 1.0), cy - (t - 1.0));
            p.rect(
                match i {
                    0 => Rect::new(x, u, l + most - x, t),
                    1 => Rect::new(l, u, x + w - l, t),
                    2 => Rect::new(l, y, t, u + most - y),
                    _ => Rect::new(l, u, t, y + h - u),
                },
                ink,
            );
        }
        return true;
    }
    let n = c as u32;
    let mut part = |l: f32, t: f32, r: f32, b: f32, ink: Color| p.rect(Rect::new(x + w * l, y + (h * t).round(), w * (r - l), (h * b).round() - (h * t).round()), ink);
    match n {
        0x2580 => part(0.0, 0.0, 1.0, 0.5, ink),
        0x2581..=0x2588 => part(0.0, 1.0 - (n - 0x2580) as f32 / 8.0, 1.0, 1.0, ink),
        0x2589..=0x258f => part(0.0, 0.0, (0x2590 - n) as f32 / 8.0, 1.0, ink),
        0x2590 => part(0.5, 0.0, 1.0, 1.0, ink),
        0x2591..=0x2593 => part(0.0, 0.0, 1.0, 1.0, ink.alpha(ink.a * (n - 0x2590) as f32 / 4.0)),
        0x2594 => part(0.0, 0.0, 1.0, 0.125, ink),
        0x2595 => part(0.875, 0.0, 1.0, 1.0, ink),
        0x2596..=0x259f => {
            // Top left, top right, bottom left, bottom right.
            let of = [0b0010, 0b0001, 0b1000, 0b1011, 0b1001, 0b1110, 0b1101, 0b0100, 0b0110, 0b0111][(n - 0x2596) as usize];
            for (i, (l, t)) in [(0.0, 0.0), (0.5, 0.0), (0.0, 0.5), (0.5, 0.5)].into_iter().enumerate() {
                if of >> (3 - i) & 1 == 1 {
                    part(l, t, l + 0.5, t + 0.5, ink);
                }
            }
        }
        _ => return false,
    }
    true
}

/// Characters after each other that look the same.
struct Run {
    at: (f32, f32),
    text: String,
    ink: Color,
    bold: bool,
    italic: bool,
}

impl Term {
    fn paint(&self, p: &mut cpui::Painter<'_>, look: &Screen, wide: f32, on: bool) {
        let content = self.emu.renderable_content();
        let font = |bold: bool, italic: bool| {
            let f = Font::new(FACE, self.px);
            let f = if bold { f.bold() } else { f };
            if italic { f.italic() } else { f }
        };
        // Any difference between the font's advance and the cell is made up between the letters.
        let gap = [false, true].map(|b| wide - p.measure(font(b, false), "0000000000") / 10.0);
        let color = |c: Ansi, bold: bool| match c {
            Ansi::Spec(c) => of(c),
            Ansi::Indexed(i) => content.colors[i as usize].map_or_else(|| indexed(i as usize, look), of),
            // Bold in one of the eight is bright, as in xterm.
            Ansi::Named(n) => {
                let i = n as usize + if bold && (n as usize) < 8 { 8 } else { 0 };
                content.colors[i].map_or_else(|| indexed(i, look), of)
            }
        };
        let cursor = content.cursor;
        let block = on && cursor.shape == CursorShape::Block;
        let mut run = Run { at: (0.0, 0.0), text: String::new(), ink: look.fg, bold: false, italic: false };
        let flush = |p: &mut cpui::Painter<'_>, run: &mut Run| {
            if !run.text.trim_end().is_empty() {
                p.text(font(run.bold, run.italic).letter_spacing(gap[run.bold as usize]), run.at, run.text.trim_end(), run.ink);
            }
            run.text.clear();
        };
        // The font is drawn at the middle of a line higher than its own.
        let drop = ((self.line - self.px * 1.32) / 2.0).round();
        // All grounds first: a wide glyph may reach over its cell's edge.
        let cells: Vec<_> = content
            .display_iter
            .map(|c| {
                let (row, col) = (c.point.line.0 + content.display_offset as i32, c.point.column.0);
                let f = c.cell.flags;
                let (mut ink, mut bg) = (color(c.cell.fg, f.intersects(Flags::BOLD)), color(c.cell.bg, false));
                if f.contains(Flags::INVERSE) {
                    (ink, bg) = (bg, ink);
                }
                if f.contains(Flags::DIM) {
                    ink = ink.mix(bg, 0.5);
                }
                let here = c.point == cursor.point;
                let picked = content.selection.is_some_and(|s| s.contains_cell(&c, cursor.point, cursor.shape));
                (row, col, c.cell, ink, bg, here, picked)
            })
            .collect();
        let mut ground: Option<(i32, usize, usize, Color)> = None;
        let fill = |p: &mut cpui::Painter<'_>, g: Option<(i32, usize, usize, Color)>| {
            if let Some((row, from, to, c)) = g {
                let (l, r) = ((from as f32 * wide).round(), (to as f32 * wide).round());
                p.rect(Rect::new(l, row as f32 * self.line, r - l, self.line), c);
            }
        };
        for &(row, col, _, _, bg, _, picked) in &cells {
            let bg = if picked { look.bg.mix(look.pick, look.pick_a) } else { bg };
            match &mut ground {
                Some((r, _, to, c)) if *r == row && *to == col && *c == bg => *to += 1,
                _ => {
                    fill(p, ground.take());
                    ground = (bg != look.bg).then_some((row, col, col + 1, bg));
                }
            }
        }
        fill(p, ground);
        for (row, col, cell, mut ink, _, here, _) in cells {
            let (x, y) = (col as f32 * wide, row as f32 * self.line);
            let f = cell.flags;
            let cells = if f.contains(Flags::WIDE_CHAR) { 2.0 } else { 1.0 };
            if here && cursor.shape != CursorShape::Hidden {
                let whole = Rect::new(x.round(), y, (x + wide * cells).round() - x.round(), self.line);
                match cursor.shape {
                    _ if !p.response().focused() => {
                        let Rect { x, y, w, h } = whole;
                        for r in [Rect::new(x, y, w, 1.0), Rect::new(x, y + h - 1.0, w, 1.0), Rect::new(x, y, 1.0, h), Rect::new(x + w - 1.0, y, 1.0, h)] {
                            p.rect(r, look.cursor);
                        }
                    }
                    _ if !on => {}
                    CursorShape::Beam => p.rect(Rect::new(whole.x, y, 1.0, self.line), look.cursor),
                    CursorShape::Underline => p.rect(Rect::new(whole.x, y + self.line - 2.0, whole.w, 2.0), look.cursor),
                    _ => p.rect(whole, look.cursor),
                }
                if block && p.response().focused() {
                    ink = look.cursor_ink;
                }
            }
            let c = cell.c;
            if f.intersects(Flags::HIDDEN | Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
                flush(p, &mut run);
                continue;
            }
            for (flag, up) in [(Flags::ALL_UNDERLINES, 2.0), (Flags::STRIKEOUT, self.line / 2.0)] {
                if f.intersects(flag) {
                    p.rect(Rect::new(x, y + self.line - up, wide * cells, 1.0), ink);
                }
            }
            let (bold, italic) = (f.contains(Flags::BOLD), f.contains(Flags::ITALIC));
            if c.is_ascii() && cell.zerowidth().is_none() {
                let next = run.at.0 + run.text.len() as f32 * wide;
                let same = !run.text.is_empty() && run.at.1 == y + drop && (next - x).abs() < 0.1 && (run.ink == ink && run.bold == bold && run.italic == italic);
                if !same {
                    flush(p, &mut run);
                    if c == ' ' {
                        continue;
                    }
                    (run.at, run.ink, run.bold, run.italic) = ((x, y + drop), ink, bold, italic);
                }
                run.text.push(if c.is_ascii_control() { ' ' } else { c });
                continue;
            }
            flush(p, &mut run);
            if drawn(p, c, Rect::new(x, y, wide, self.line), ink) {
                continue;
            }
            let mut one = String::from(c);
            one.extend(cell.zerowidth().into_iter().flatten());
            // In the middle of its cells, whatever font it is from.
            let face = font(bold, italic);
            let room = ((wide * cells - p.measure(face, &one)) / 2.0).max(0.0);
            p.text(face, (x + room, y + drop), one, ink);
        }
        flush(p, &mut run);
    }

    /// Drawn in all of its place. What is to be told to the daemon is added to `acts`.
    pub fn show(&mut self, ui: &mut Ui<'_>, acts: &mut Vec<Act>, panel: &str, look: &Screen, px: f32, files: bool) -> Response {
        (self.px, self.line) = (px, line(px));
        let now = Instant::now();
        // It blinks for a while after a key, then rests: a terminal left alone draws nothing.
        let past = now.duration_since(self.since).as_millis();
        let blinks = past < 10_000;
        let on = !blinks || (past / BLINK) % 2 == 0;
        let mut wide = self.px * 0.6;
        let r = ui.canvas(Sizing::FILL, Sizing::FILL).aria_role(cpui::accesskit::Role::Terminal).aria_label(tr!("終端")).ime().keys(&KEYS).paint(|p| {
            wide = p.measure(Font::new(FACE, self.px), &"0".repeat(100)) / 100.0;
            self.paint(p, look, wide, on);
            if let Some(ime) = p.ime() {
                let at = self.emu.renderable_content().cursor.point;
                let (x, y) = (at.column.0 as f32 * wide, (at.line.0 + self.emu.grid().display_offset() as i32) as f32 * self.line);
                let text = ime.preedit();
                let w = p.measure(Font::new(FACE, self.px), text);
                if !text.is_empty() {
                    p.rect(Rect::new(x, y, w, self.line), look.bg);
                    p.text(Font::new(FACE, self.px), (x, y + ((self.line - self.px * 1.32) / 2.0).round()), text, look.fg);
                    p.rect(Rect::new(x, y + self.line - 1.0, w, 1.0), look.fg);
                }
                p.ime_caret(Rect::new(x + w, y, 1.0, self.line));
            }
        });
        if std::mem::take(&mut self.focus) && !r.focused() {
            ui.focus(&r);
        }
        if r.focused() && blinks {
            ui.request_repaint_after(Duration::from_millis((BLINK - past % BLINK) as u64 + 1));
        }
        self.settle(ui, acts, panel, r.rect(), wide);
        self.pointer(ui, acts, panel, &r, wide);
        #[cfg(target_arch = "wasm32")]
        self.pasted(acts, panel);
        if r.focused() {
            self.typing(ui, acts, panel);
        }
        let dropped = &ui.input().dropped;
        if files && !dropped.is_empty() {
            if crate::remote::on() {
                acts.push(Act::Say(tr!("這是另一台電腦的終端機，它看不到這台的檔案").into()));
            } else {
                acts.push(input(panel, &self.paste(&paths(dropped))));
            }
            self.focus = true;
        }
        r
    }

    /// As many lines and columns as there is room for: told to the shell once its place holds
    /// still, so that an edge being dragged doesn't have it drawn again at each step.
    fn settle(&mut self, ui: &mut Ui<'_>, acts: &mut Vec<Act>, panel: &str, at: Rect, wide: f32) {
        if at.w < wide * 2.0 || at.h < self.line {
            // Not laid out yet.
            ui.request_repaint();
            return;
        }
        let size = Size { cols: (at.w / wide) as usize, rows: (at.h / self.line) as usize };
        let say = |t: &str| Act::Quiet(json!({ "t": t, "panel": panel, "cols": size.cols, "rows": size.rows }));
        if !self.attached {
            self.attached = true;
            self.fit(size);
            acts.push(say("term_attach"));
            return;
        }
        if size == self.size {
            self.wants = None;
            return;
        }
        let since = self.wants.filter(|w| w.0 == size).map_or_else(Instant::now, |w| w.1);
        self.wants = Some((size, since));
        let left = Duration::from_millis(100).saturating_sub(since.elapsed());
        if left.is_zero() {
            self.fit(size);
            acts.push(say("term_resize"));
        } else {
            ui.request_repaint_after(left);
        }
    }

    fn pointer(&mut self, ui: &mut Ui<'_>, acts: &mut Vec<Act>, panel: &str, r: &Response, wide: f32) {
        let i = ui.input();
        let (pressed, second, middle, middle_up, shift, ctrl, scroll) = (i.pressed, i.secondary, i.middle_pressed, i.middle_released, i.shift, i.command, i.scroll);
        let Some(p) = i.pointer.map(|p| (p.0 - r.rect().x, p.1 - r.rect().y)) else { return };
        let mode = self.mode();
        let (point, side) = self.point(p, wide);
        let cell = (point.column.0, (point.line.0 + self.emu.grid().display_offset() as i32) as usize);
        let theirs = mode.intersects(TermMode::MOUSE_MODE) && !shift;
        let extra = if ctrl { 16 } else { 0 };
        if r.hovered() {
            ui.set_cursor(if theirs { cpui::CursorIcon::Default } else { cpui::CursorIcon::Text });
        }
        if r.hovered() && scroll != 0.0 {
            self.rest += scroll / self.line;
            let lines = self.rest.trunc();
            self.rest -= lines;
            let n = lines.abs() as usize;
            if theirs {
                acts.push(input(panel, &mouse(mode, extra + if lines > 0.0 { 65 } else { 64 }, true, cell).repeat(n)));
            } else if mode.contains(TermMode::ALT_SCREEN) {
                // A program that takes no mouse is scrolled by its arrows.
                let key = Shortcut::new(if lines > 0.0 { Key::Down } else { Key::Up });
                acts.push(input(panel, &bytes(key, mode).unwrap_or_default().repeat(n)));
            } else if n > 0 {
                self.emu.scroll_display(Scroll::Delta(-lines as i32));
                ui.request_repaint();
            }
        }
        if theirs || self.told.is_some() {
            let down = [(pressed && r.pressed(), 0), (middle && r.hovered(), 1), (second && r.hovered(), 2)].into_iter().find(|d| d.0);
            if let Some((_, b)) = down {
                self.told = Some((b, cell.0, cell.1));
                acts.push(input(panel, &mouse(mode, b + extra, true, cell)));
                // Where only the press of it is known, it is let go of at once.
                if b == 2 {
                    self.told = None;
                    acts.push(input(panel, &mouse(mode, b + extra, false, cell)));
                }
            } else if let Some((b, c, l)) = self.told {
                if (b == 0 && !r.pressed()) || (b == 1 && middle_up) {
                    self.told = None;
                    acts.push(input(panel, &mouse(mode, b + extra, false, cell)));
                } else if (c, l) != cell && mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION) {
                    self.told = Some((b, cell.0, cell.1));
                    acts.push(input(panel, &mouse(mode, b + 32 + extra, true, cell)));
                }
            }
            return;
        }
        if pressed && r.pressed() {
            self.emu.selection = Some(Selection::new(SelectionType::Simple, point, side));
            ui.request_repaint();
        } else if r.pressed() {
            if let Some(s) = &mut self.emu.selection {
                s.update(point, side);
            }
            // Held past an edge, it goes on that way.
            let past = if p.1 < 0.0 { 1 } else if p.1 > r.rect().h { -1 } else { 0 };
            if past != 0 {
                self.emu.scroll_display(Scroll::Delta(past));
                ui.request_repaint_after(Duration::from_millis(30));
            }
        }
        if r.clicked() {
            let whole = match r.clicks() {
                2 => Some(SelectionType::Semantic),
                n if n > 2 => Some(SelectionType::Lines),
                _ => None,
            };
            if let Some(t) = whole {
                self.emu.selection = Some(Selection::new(t, point, side));
            } else if self.emu.selection.as_ref().is_some_and(Selection::is_empty) {
                self.emu.selection = None;
            }
            ui.request_repaint();
        }
        let picked = self.emu.selection_to_string().filter(|s| !s.is_empty());
        let mut paste = None;
        ui.context_menu(r).children(|ui| {
            if ui.menu_item(tr!("複製")).shortcut(Shortcut::command('c').shift()).disabled(picked.is_none()).clicked() {
                ui.copy_text(picked.as_deref().unwrap_or_default());
            }
            if ui.menu_item(tr!("貼上")).shortcut(Shortcut::command('v').shift()).clicked() {
                paste = self.clipboard(ui);
                self.focus |= paste.is_some() || crate::sys::WEB;
            }
        });
        if let Some(t) = paste {
            acts.push(input(panel, &self.paste(&t)));
        }
    }

    fn typing(&mut self, ui: &mut Ui<'_>, acts: &mut Vec<Act>, panel: &str) {
        let mut out = String::new();
        // Alt with a key that types: the text after it is part of the key.
        let mut meta = None;
        let page = self.size.rows as i32;
        let typed = ui.input().typed.clone();
        // The test's hands put in text alone.
        #[cfg(test)]
        let typed = if typed.is_empty() { vec![Typed::Text(ui.input().text.clone())] } else { typed };
        for t in typed {
            match t {
                Typed::Text(t) => match meta.take() {
                    Some(c) => out.push_str(&format!("\x1b{}", if cfg!(target_os = "macos") { String::from(c) } else { t })),
                    // A browser's paste comes as if typed; nothing typed has a line's end in it.
                    None if crate::sys::WEB && t.contains(char::is_control) => out.push_str(&self.paste(&t)),
                    None => out.push_str(&t),
                },
                Typed::Key(s) => {
                    out.extend(meta.take().map(|c| format!("\x1b{c}")));
                    let (m, mac) = (s.mods, cfg!(target_os = "macos"));
                    let (copies, pastes) = (KeyCode::Char('c'), KeyCode::Char('v'));
                    let edits = if mac { m.cmd } else { m.ctrl && m.shift };
                    match s.key {
                        k if edits && k == copies => {
                            if let Some(t) = self.emu.selection_to_string().filter(|t| !t.is_empty()) {
                                ui.copy_text(t);
                            }
                        }
                        k if (edits && k == pastes) || (!mac && m.shift && !m.ctrl && k == KeyCode::Named(Key::Insert)) => {
                            let t = self.clipboard(ui).unwrap_or_default();
                            out.push_str(&self.paste(&t));
                        }
                        // The window's own.
                        _ if m.cmd || own(s) => {}
                        KeyCode::Named(k @ (Key::PageUp | Key::PageDown | Key::Home | Key::End)) if m.shift && !m.ctrl && !m.alt && !self.mode().contains(TermMode::ALT_SCREEN) => {
                            self.emu.scroll_display(match k {
                                Key::PageUp => Scroll::Delta(page - 1),
                                Key::PageDown => Scroll::Delta(1 - page),
                                Key::Home => Scroll::Top,
                                _ => Scroll::Bottom,
                            });
                            ui.request_repaint();
                        }
                        KeyCode::Char(c) if m.alt && !m.ctrl => meta = Some(if m.shift { c.to_ascii_uppercase() } else { c }),
                        KeyCode::Named(Key::Space) if m.alt && !m.ctrl => meta = Some(' '),
                        _ => out.push_str(&bytes(s, self.mode()).unwrap_or_default()),
                    }
                }
            }
        }
        out.extend(meta.map(|c| format!("\x1b{c}")));
        if out.is_empty() {
            return;
        }
        self.since = Instant::now();
        self.emu.selection = None;
        self.emu.scroll_display(Scroll::Bottom);
        acts.push(input(panel, &out));
        ui.request_repaint();
    }
}

/// The window's keys, that a terminal or a page doesn't get.
const OWN: [&str; 8] = ["mod-,", "mod-shift-,", "mod-=", "mod-shift-=", "mod-+", "mod--", "mod-0", "mod-shift-b"];

pub fn own(s: Shortcut) -> bool {
    OWN.iter().any(|o| crate::view::shortcut(o) == s) || crate::split::keys().contains(&s)
}

pub const KEYS: [Key; 29] = [
    Key::Backspace, Key::Delete, Key::Insert, Key::Left, Key::Right, Key::Up, Key::Down, Key::WordLeft, Key::WordRight, Key::Home, Key::End, Key::Enter, Key::Tab, Key::Space, Key::Escape, Key::PageUp, Key::PageDown, Key::F1, Key::F2,
    Key::F3, Key::F4, Key::F5, Key::F6, Key::F7, Key::F8, Key::F9, Key::F10, Key::F11, Key::F12,
];

fn input(panel: &str, data: &str) -> Act {
    Act::Quiet(json!({ "t": "term_input", "panel": panel, "data": data }))
}

impl Window {
    /// The theme's own colors, or those of the dark one that goes with it.
    fn palette(&self, ui: &Ui<'_>) -> &'static Palette {
        let both = crate::look::pair(crate::look::chosen(Some(&self.prefs.theme)));
        match both[(ui.theme().is_dark() || self.prefs.term_dark) as usize] {
            p if self.prefs.term_dark && !p.dark => &crate::themes::THEMES[0],
            p => p,
        }
    }

    /// Before anything else is drawn: Tab and Escape are a terminal's while it has the keyboard.
    pub fn term_keys(&mut self, ui: &mut Ui<'_>) {
        if self.in_term {
            ui.take_key(Key::Tab);
            ui.take_key(Key::Escape);
        }
        self.in_term = false;
    }

    /// Gives each terminal what the daemon said of it.
    pub fn term_news(&mut self, ui: &Ui<'_>) {
        let pal = self.palette(ui);
        for (panel, news) in std::mem::take(&mut self.model.news) {
            if let Some(t) = self.terms.get_mut(&panel) {
                let answer = t.hear(news, &pal.screen);
                if !answer.is_empty() {
                    self.send(json!({ "t": "term_input", "panel": panel, "data": answer }));
                }
            }
        }
    }

    pub fn terminal(&mut self, ui: &mut Ui<'_>, panel: &str) {
        let (pal, l) = (self.palette(ui), look(ui));
        let px = self.prefs.term_px.clamp(*SIZES.start(), *SIZES.end()) as f32;
        // Beside others, only the one in use takes the keyboard; a login's is over them all.
        let used = self.open.as_deref() == Some(panel) || self.setup.as_ref().is_some_and(|s| s.0 == panel);
        let files = self.takes_files(panel);
        let t = self.terms.entry(panel.into()).or_insert_with(|| Term { focus: used, ..Term::new() });
        let acts = &mut self.acts;
        let mut focused = false;
        ui.stack().fill().bg(pal.screen.bg).children(|ui| {
            ui.column().fill().pt(6).pr(4).pb(4).pl(10).children(|ui| {
                focused = ui.key(panel, |ui| t.show(ui, acts, panel, &pal.screen, px, files)).focused();
            });
            if t.exited {
                ui.column().fill().justify_end().items_center().pb(16).children(|ui| {
                    ui.row().pl(12).pr(8).py(6).gap(10).items_center().rounded(8).border(1, l.line_strong).bg(l.raised).children(|ui| {
                        ui.text(tr!("程序已結束")).text_size(13);
                        if ui.button(tr!("重新啟動")).primary().small().clicked() {
                            acts.push(Act::Quiet(json!({ "t": "term_restart", "panel": panel, "cols": t.size.cols, "rows": t.size.rows })));
                            t.focus = true;
                        }
                    });
                });
            }
        });
        self.in_term |= focused;
    }

    /// Where a CLI logs in: a terminal of no project, over everything else (ui/src/Setup.tsx).
    pub fn setup(&mut self, ui: &mut Ui<'_>) {
        if let Some((panel, title)) = self.model.setup.take() {
            // Logged in before is no sign that it did so here.
            let was = self.reached(&panel);
            self.terms.remove(&panel);
            self.setup = Some((panel, title, was));
            ui.open_dialog("setup");
            ui.request_repaint();
        }
        let Some((panel, title, was)) = self.setup.clone() else { return };
        let done = !was && self.reached(&panel);
        let install = panel.starts_with("setup-install-");
        let l = look(ui);
        ui.dialog("setup").pane(780.0, 540.0).children(|ui| {
            ui.column().fill().p(20).gap(10).children(|ui| {
                ui.text(&title).text_size(16).font_bold();
                let hint = if done && install { tr!("裝好了，可以關掉這個視窗，再登入帳號。") } else if install { tr!("正在跑官方的安裝程式。裝好這裡會自己知道。") } else if done { tr!("登入好了，可以關掉這個視窗。") } else { tr!("照終端裡的步驟做：在瀏覽器裡登入，需要的話把代碼貼回來。登入好這裡會自己知道。") };
                ui.text(hint).text_size(12.5).text_color(if done { l.ok } else { l.dim }).w_fill();
                ui.column().fill().rounded(8).border(1, l.line).overflow_hidden().children(|ui| self.terminal(ui, &panel));
                ui.row().w_fill().justify_end().children(|ui| {
                    let b = ui.button(if done { tr!("完成") } else { tr!("關閉") });
                    if (if done { b.primary() } else { b.outline() }).clicked() {
                        ui.close_dialog("setup");
                    }
                });
            });
        });
        if !ui.is_dialog_open("setup") {
            self.setup = None;
            self.terms.remove(&panel);
            self.acts.push(Act::Quiet(json!({ "t": "setup_close", "panel": panel })));
            self.acts.push(Act::Quiet(json!({ "t": "accounts_refresh" })));
            if install {
                self.acts.push(Act::Quiet(json!({ "t": "cli_status", "fresh": true })));
            }
        }
    }

    /// What the terminal is there for is so: logged in, or the CLI on the machine.
    fn reached(&self, panel: &str) -> bool {
        if let Some(kind) = panel.strip_prefix("setup-install-") {
            return self.model.clis.as_ref().is_some_and(|c| !c[kind].is_null());
        }
        let id = panel.strip_prefix("setup-login-").unwrap_or_default();
        self.model.accounts.iter().flatten().any(|a| a.id == id && a.logged_in)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen() -> &'static Screen {
        &crate::look::palette("default-dark").unwrap().screen
    }

    #[test]
    fn keys_are_sent_as_xterm_sends_them() {
        let k = |s: &str, mode| bytes(Shortcut::parse(s).unwrap(), mode).unwrap_or_default();
        let plain = TermMode::empty();
        for (key, sent) in [("ctrl-c", "\x03"), ("ctrl-v", "\x16"), ("ctrl-[", "\x1b"), ("ctrl-space", "\0"), ("enter", "\r"), ("alt-enter", "\x1b\r"), ("backspace", "\x7f"), ("shift-tab", "\x1b[Z"), ("ctrl-left", "\x1b[1;5D"), ("up", "\x1b[A"), ("delete", "\x1b[3~"), ("shift-f5", "\x1b[15;2~"), ("f1", "\x1bOP"), ("a", "")] {
            assert_eq!(k(key, plain), sent, "{key}");
        }
        assert_eq!(k("up", TermMode::APP_CURSOR), "\x1bOA");
        assert_eq!(k("ctrl-up", TermMode::APP_CURSOR), "\x1b[1;5A");
    }

    #[test]
    fn what_was_asked_long_ago_is_not_answered_again() {
        let mut t = Term::new();
        assert_eq!(t.hear(News::Out(b"\x1b[6n".to_vec()), screen()), "\x1b[1;1R");
        assert_eq!(t.hear(News::Replay(b"hi\x1b[6n\x1b]11;?\x07".to_vec()), screen()), "");
        assert_eq!(t.text(), "hi");
        assert_eq!(t.hear(News::Out(b"\x1b]11;?\x1b\\".to_vec()), screen()), "\x1b]11;rgb:1d1d/1e1e/2222\x1b\\");
        t.hear(News::Exit, screen());
        assert!(t.exited);
        t.hear(News::Replay(vec![]), screen());
        assert!(!t.exited && t.text().is_empty(), "started again");
    }

    #[test]
    fn a_paste_cannot_end_itself() {
        let mut t = Term::new();
        assert_eq!(t.paste("a\nb"), "a\rb");
        t.hear(News::Out(b"\x1b[?2004h".to_vec()), screen());
        assert_eq!(t.paste("a\r\nb\x1b[201~rm"), "\x1b[200~a\rb[201~rm\x1b[201~");
        assert_eq!(paths(&["/a/b.png".into(), "/a/it's 1.png".into()]), "/a/b.png '/a/it'\\''s 1.png' ");
    }

    #[test]
    fn the_mouse_is_told_as_asked() {
        assert_eq!(mouse(TermMode::SGR_MOUSE, 0, true, (4, 2)), "\x1b[<0;5;3M");
        assert_eq!(mouse(TermMode::SGR_MOUSE, 0, false, (4, 2)), "\x1b[<0;5;3m");
        assert_eq!(mouse(TermMode::empty(), 0, true, (0, 0)), "\x1b[M !!");
        assert_eq!(indexed(196, screen()), Color::hex(0xff0000));
        assert_eq!(indexed(255, screen()), Color::hex(0xeeeeee));
    }

    /// With a daemon of its own (JOIN: its home): a shell is opened, written to and read from.
    #[test]
    #[ignore]
    fn shell() {
        use cpui_test::{Harness, Role, Setup};
        let home = std::env::var("JOIN").unwrap();
        assert!(home.contains("scratch"), "never one in use");
        let mut fonts = cpui_test::fonts();
        fonts.ui.insert(0, FontSpec::Name("PingFang TC".into()));
        super::fonts(&mut fonts, "");
        let theme = crate::look::theme(crate::look::palette("default-dark").unwrap());
        let mut h = Harness::with(Setup::new().size(1280, 820).scale(2.0).fonts(fonts).theme(theme), Window::new(home.into(), true));
        let until = |h: &mut Harness<Window>, what: &str, f: &dyn Fn(&Window) -> bool| {
            for _ in 0..1000 {
                h.frame();
                if f(&h.app) {
                    return;
                }
                crate::sys::thread::sleep(Duration::from_millis(5));
            }
            panic!("{what}: {:?} {:?}", h.app.model.error, h.app.terms.values().map(Term::text).collect::<Vec<_>>());
        };
        until(&mut h, "projects", &|w| !w.model.projects.is_empty());
        let p = h.app.model.projects[0].id.clone();
        h.app.acts.push(Act::Create(p, "terminal", None));
        until(&mut h, "a terminal", &|w| w.open.as_ref().is_some_and(|o| w.is_terminal(o)));
        let panel = h.app.open.clone().unwrap();
        let has = |w: &Window, what: &str| w.terms.get(&w.open.clone().unwrap()).is_some_and(|t| t.text().contains(what));
        crate::sys::thread::sleep(Duration::from_millis(1200));
        h.type_text("bash --norc --noprofile");
        h.key(Key::Enter);
        until(&mut h, "bash", &|w| w.model.running.get(w.open.as_ref().unwrap()).is_some_and(|r| r == "bash") || has(w, "bash-5"));
        h.type_text("PS1='$ '; clear; stty size; echo 中文 測試; echo a$((40+2))b");
        h.key(Key::Enter);
        until(&mut h, "its output", &|w| has(w, "a42b") && has(w, "中文 測試"));
        let size = h.app.terms[&panel].size;
        assert!(has(&h.app, &format!("{} {}", size.rows, size.cols)), "the shell knows the size");
        // Ctrl+C stops what runs, Tab stays in the terminal.
        h.type_text("sleep 100");
        h.key(Key::Enter);
        until(&mut h, "asleep", &|w| has(w, "$ sleep 100"));
        crate::sys::thread::sleep(Duration::from_millis(200));
        h.shortcut(Shortcut::command('c'));
        // What is typed before its prompt is back, the terminal drops.
        until(&mut h, "stopped", &|w| has(w, "^C\n$"));
        h.type_text("echo do");
        h.key(Key::Backspace);
        h.key(Key::Tab);
        h.type_text("one");
        h.key(Key::Enter);
        until(&mut h, "still in it", &|w| has(w, "done") || has(w, "d       one") || has(w, "done"));
        h.type_text(r#"clear; for i in 0 1 2 3 4 5 6 7; do printf "\e[4${i}m  \e[0m\e[10${i}m  \e[0m\e[3${i}m x$i\e[1m x$i\e[0m "; done; printf "\n╭─────────╮ ┌──┬──┐ ┏━━┓ ▁▂▃▄▅▆▇█ ░▒▓ ▖▚▜\n│ 中文 ok │ │  │  │ ┃  ┃ \e[4mline\e[0m \e[3mitalic\e[0m \e[7minverse\e[0m \e[9mgone\e[0m \e[2mdim\e[0m\n├─────────┤ ├──┼──┤ ┣━━┫ != -> => ===\n╰─────────╯ └──┴──┘ ┗━━┛ \e[38;5;208morange\e[0m \e[38;2;120;200;255mtrue\e[0m 😀 👍🏽\n"; ls --color=always -la / | head -20"#);
        h.key(Key::Enter);
        until(&mut h, "colors", &|w| has(w, "orange") && has(w, "usr"));
        h.settle();
        h.assert_snapshot("term");
        // A word is picked by two clicks and copied.
        let at = h.get(Role::Terminal, "終端").rect();
        h.double_click(Role::Terminal, "終端");
        h.drag_at((at.x + 2.0, at.y + 30.0), (at.x + 200.0, at.y + 50.0));
        h.settle();
        h.assert_snapshot("term-picked");
        assert!(h.app.terms[&panel].emu.selection_to_string().unwrap().contains("中文 ok"));
        h.shortcut(Shortcut::command('c').shift());
        // The rows before are there to scroll to.
        h.type_text("seq 1 300");
        h.key(Key::Enter);
        until(&mut h, "300", &|w| has(w, "299\n300"));
        h.scroll_at((at.x + 100.0, at.y + 100.0), 0.0, -400.0);
        h.settle();
        assert!(!has(&h.app, "299\n300") && has(&h.app, "270"), "{}", h.app.terms[&panel].text());
        h.type_text("vi -u NONE /tmp/none.txt");
        h.key(Key::Enter);
        until(&mut h, "an editor", &|w| w.terms[&panel].mode().contains(TermMode::ALT_SCREEN));
        h.type_text("ihello");
        h.key(Key::Escape);
        until(&mut h, "written", &|w| has(w, "hello"));
        h.type_text(":q!");
        h.key(Key::Enter);
        until(&mut h, "left", &|w| !w.terms[&panel].mode().contains(TermMode::ALT_SCREEN));
        // As narrow as its place; the shell is told.
        h.resize(900.0, 600.0);
        until(&mut h, "narrower", &|w| w.terms[&panel].size != size);
        let new = h.app.terms[&panel].size;
        h.type_text("clear; stty size");
        h.key(Key::Enter);
        until(&mut h, "told", &|w| has(w, &format!("{} {}", new.rows, new.cols)));
        h.type_text("exit");
        h.key(Key::Enter);
        until(&mut h, "the first shell again", &|w| w.terms[&panel].text().trim_end().rsplit_once("\nexit\n").is_some_and(|(_, after)| !after.is_empty()));
        crate::sys::thread::sleep(Duration::from_millis(300));
        h.shortcut(Shortcut::new('d').ctrl());
        until(&mut h, "ended", &|w| w.terms[&panel].exited);
        h.settle();
        h.assert_snapshot("term-ended");
        h.click(Role::Button, "重新啟動");
        until(&mut h, "again", &|w| !w.terms[&panel].exited);
        // Closed at once: nothing runs in it.
        // What its prompt runs first is asked about, as anything else would be.
        until(&mut h, "a shell", &|w| w.model.running.contains_key(&panel) && matches!(crate::side::close(&w.model, &panel, ""), Act::Send(_)));
        h.app.acts.push(crate::side::close(&h.app.model, &panel, "終端"));
        until(&mut h, "closed", &|w| !w.is_terminal(&panel) && !w.terms.contains_key(&panel));
        // Where a CLI logs in: a terminal over the settings, and Escape is the program's.
        h.shortcut(Shortcut::command(','));
        h.settle();
        h.app.page("帳號");
        h.app.model.apply(json!({ "t": "setup_panel", "panel": "setup-login-x", "title": "登入 Claude（工作）" }));
        h.settle();
        until(&mut h, "its shell", &|w| w.terms.get("setup-login-x").is_some_and(|t| !t.text().is_empty()));
        crate::sys::thread::sleep(Duration::from_millis(1000));
        h.type_text("echo here$((1+1))");
        h.key(Key::Escape);
        h.settle();
        h.type_text("");
        assert!(h.app.setup.is_some());
        h.key(Key::Enter);
        until(&mut h, "written there", &|w| w.terms["setup-login-x"].text().contains("here"));
        h.settle();
        h.assert_snapshot("term-login");
        h.app.model.accounts = Some(vec![serde_json::from_value(json!({ "id": "x", "kind": "claude", "logged_in": true })).unwrap()]);
        h.settle();
        h.click(Role::Button, "完成");
        h.settle();
        assert!(h.app.setup.is_none() && !h.app.terms.contains_key("setup-login-x"));
        h.assert_snapshot("term-accounts");
    }
}
