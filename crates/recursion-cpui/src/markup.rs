//! Drawing on a document, as on a photo: the page stands still as a picture, the marks are a layer
//! over it, and the two go into the chat's box as one. The daemon keeps the edition drawn on
//! (crates/recursiond/src/docs.rs), so that the marks stay true once the document is changed.

use crate::icons;
use crate::look::{tool, tool_if, Look};
use crate::scene::{self, At, View};
use crate::sys::time::{Duration, Instant};
use crate::view::{Act, Draft, Window};
use base64::Engine;
use cpui::{App, Bitmap, Color, CursorIcon, Font, FontKind, FontWeight, Key, LineCap, LineJoin, Painter, Path, Rect, Shortcut, Sizing, StrokeStyle, Ui};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;

const INKS: [u32; 4] = [0xe03131, 0xf2b800, 0x1c7ed6, 0x1f1f1e];
const WIDE: f32 = 3.5;
/// Written words: their size, and a line's height.
const SIZE: f64 = 17.0;
const LINE: f64 = 23.0;
/// How near the eraser is to touch.
const NEAR: f64 = 10.0;
/// A second press within this long gives the marks up.
const SURE: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Tool {
    Pen,
    Arrow,
    Words,
    Rub,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    Pen(Vec<At>),
    Arrow(At, At),
    Words(At, String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Mark {
    pub shape: Shape,
    pub ink: usize,
}

type Marks = Vec<Arc<Mark>>;

/// One page being drawn on, or drawn on and in a box. Its places are the page's, whatever size it is
/// shown at.
#[derive(Clone)]
pub struct Sheet {
    /// The page's name in `web`, and the box it goes to.
    page: String,
    panel: String,
    project: String,
    doc: String,
    rev: u64,
    html: Arc<str>,
    picture: Bitmap,
    /// The picture's dots to a point of the page.
    scale: f32,
    marks: Marks,
    past: Vec<Marks>,
    next: Vec<Marks>,
    tool: Tool,
    ink: usize,
    /// What the hand is drawing; whether it is rubbing out, and did.
    live: Option<Mark>,
    rubbing: Option<bool>,
    words: Option<Words>,
    sure: Option<Instant>,
    /// Drawn on again: the picture it takes the place of, and what was on that.
    old: Option<(String, Marks)>,
}

/// Words being written: where, and over which mark.
#[derive(Clone)]
struct Words {
    at: At,
    text: String,
    of: Option<usize>,
    new: bool,
}

#[derive(Default)]
pub struct Markup {
    /// Being drawn on now, by page.
    pub on: HashMap<String, Sheet>,
    /// On their way to the daemon.
    sent: HashMap<u64, Sheet>,
    /// In a box, by the picture's path: they can be drawn on again.
    kept: HashMap<String, Sheet>,
    /// What a message says of each picture, until it is in its box.
    refs: HashMap<String, Value>,
    next: u64,
}

/// How much of a line's height a character is wide, near enough: a measure is only to be had while
/// painting.
fn wide(c: char) -> f64 {
    if c >= '\u{2e80}' { 1.0 } else { 0.62 }
}

fn width(line: &str) -> f64 {
    line.chars().map(wide).sum::<f64>() * SIZE
}

/// Words as lines no wider than `room`.
fn lines(text: &str, room: f64) -> Vec<String> {
    let mut all = Vec::new();
    for l in text.lines() {
        let (mut now, mut w) = (String::new(), 0.0);
        for c in l.chars() {
            let more = wide(c) * SIZE;
            if w + more > room && !now.is_empty() {
                all.push(std::mem::take(&mut now));
                w = 0.0;
            }
            now.push(c);
            w += more;
        }
        all.push(now);
    }
    all
}

/// Where words stand, all of them on the page.
fn block(at: At, text: &str, (w, h): At) -> (Rect, Vec<String>) {
    let all = lines(text, (w - 16.0).max(SIZE));
    let (bw, bh) = (all.iter().map(|l| width(l)).fold(0.0, f64::max), all.len() as f64 * LINE);
    let (x, y) = (at.0.min(w - bw - 8.0).max(8.0), at.1.min(h - bh - 4.0).max(4.0));
    (Rect::new(x as f32, y as f32, bw as f32, bh as f32), all)
}

fn far(p: At, a: At, b: At) -> f64 {
    let (x, y) = (b.0 - a.0, b.1 - a.1);
    let l = x * x + y * y;
    let t = if l > 0.0 { (((p.0 - a.0) * x + (p.1 - a.1) * y) / l).clamp(0.0, 1.0) } else { 0.0 };
    (p.0 - a.0 - t * x).hypot(p.1 - a.1 - t * y)
}

impl Mark {
    fn touched(&self, p: At, page: At) -> bool {
        match &self.shape {
            Shape::Pen(all) => all.windows(2).any(|w| far(p, w[0], w[1]) < NEAR),
            Shape::Arrow(a, b) => far(p, *a, *b) < NEAR,
            Shape::Words(at, text) => {
                let r = block(*at, text, page).0;
                let (x, y) = (p.0 as f32, p.1 as f32);
                x > r.x - 5.0 && x < r.x + r.w + 5.0 && y > r.y - 4.0 && y < r.y + r.h + 4.0
            }
        }
    }

    /// Something was drawn, not only pressed.
    fn is_one(&self) -> bool {
        match &self.shape {
            Shape::Pen(all) => {
                let of = |f: fn(&At) -> f64| all.iter().map(f).fold((f64::MAX, f64::MIN), |(a, b), n| (a.min(n), b.max(n)));
                let (x, y) = (of(|p| p.0), of(|p| p.1));
                (x.1 - x.0).hypot(y.1 - y.0) > 5.0
            }
            Shape::Arrow(a, b) => (b.0 - a.0).hypot(b.1 - a.1) > 8.0,
            Shape::Words(_, t) => !t.trim().is_empty(),
        }
    }

    fn paint(&self, p: &mut Painter<'_>, k: f64, page: At) {
        let color = Color::hex(INKS[self.ink]);
        let v = View { k, x: 0.0, y: 0.0 };
        match &self.shape {
            Shape::Pen(all) if all.len() > 1 => {
                for (at, places, of) in scene::parts(all, &v, WIDE) {
                    let here: Vec<(f32, f32)> = places.iter().map(|q| (q.0 + at.x, q.1 + at.y)).collect();
                    scene::paint_part(p, &here, of, WIDE * k as f32, color);
                }
            }
            Shape::Pen(_) => {}
            Shape::Arrow(a, b) => {
                let t = (b.1 - a.1).atan2(b.0 - a.0);
                let long = 15.0_f64.min((b.0 - a.0).hypot(b.1 - a.1));
                let side = |d: f64| v.on((b.0 - long * (t + d).cos(), b.1 - long * (t + d).sin()));
                let (from, to, one, two) = (v.on(*a), v.on(*b), side(0.5), side(-0.5));
                let mut path = Path::default();
                path.move_to(from.0, from.1).line_to(to.0, to.1).move_to(one.0, one.1).line_to(to.0, to.1).line_to(two.0, two.1);
                p.stroke_path(&path, StrokeStyle::new(WIDE * k as f32).cap(LineCap::Round).join(LineJoin::Round), color);
            }
            Shape::Words(at, text) => {
                let (r, all) = block(*at, text, page);
                let font = Font::new(FontKind::Ui, (SIZE * k) as f32).weight(FontWeight::SEMIBOLD);
                // White about them, to be read on any ground.
                let out = 1.6 * k as f32;
                for (i, l) in all.iter().enumerate() {
                    let (x, y) = (r.x * k as f32, (r.y as f64 * k + i as f64 * LINE * k) as f32);
                    for n in 0..8 {
                        let t = n as f32 * std::f32::consts::FRAC_PI_4;
                        p.text(font, (x + out * t.cos(), y + out * t.sin()), l, Color::hex(0xffffff));
                    }
                    p.text(font, (x, y), l, color);
                }
            }
        }
    }
}

/// The picture with what is drawn on it, as it is sent.
struct Whole(Sheet);

impl App for Whole {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        let (w, h) = self.0.picture.size();
        ui.stack().size(w as f32, h as f32).children(|ui| {
            ui.image(&self.0.picture).size(w as f32, h as f32);
            self.0.layer(ui, self.0.scale as f64, w as f32, h as f32);
        });
    }
}

impl Sheet {
    /// Of a page as it stands: its picture, edition and text.
    pub fn new(page: &str, panel: &str, (project, doc): (&str, &str), rev: u64, html: &str, picture: Bitmap, scale: f32) -> Sheet {
        Sheet {
            page: page.into(),
            panel: panel.into(),
            project: project.into(),
            doc: doc.into(),
            rev,
            html: html.into(),
            picture,
            scale,
            marks: vec![],
            past: vec![],
            next: vec![],
            tool: Tool::Pen,
            ink: 0,
            live: None,
            rubbing: None,
            words: None,
            sure: None,
            old: None,
        }
    }

    fn page_size(&self) -> At {
        let (w, h) = self.picture.size();
        (w as f64 / self.scale as f64, h as f64 / self.scale as f64)
    }

    fn layer(&self, ui: &mut Ui<'_>, k: f64, w: f32, h: f32) {
        let hidden = self.words.as_ref().and_then(|w| w.of);
        ui.canvas(w, h).pointer_events_none().paint(|p| {
            self.marks.iter().enumerate().filter(|(i, _)| Some(*i) != hidden).for_each(|(_, m)| m.paint(p, k, self.page_size()));
        });
    }

    fn png(&self) -> Option<Vec<u8>> {
        let (w, h) = self.picture.size();
        let mut to = cpui::Offscreen::with_fonts(w as f32, h as f32, 1.0, &crate::board::FONTS.lock().unwrap().clone()).ok()?;
        cpui::Context::new(cpui::Theme::light()).frame(&mut to, &mut Whole(self.clone()));
        let s = to.snapshot();
        let rgba: Vec<u8> = s.pixels.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8, 255]).collect();
        Some(cpui::ClipboardImage::from_bitmap(&Bitmap::from_rgba(s.width, s.height, rgba)?)?.into_png())
    }

    fn change(&mut self, to: Marks) {
        self.past.push(std::mem::replace(&mut self.marks, to));
        self.next.clear();
        self.sure = None;
    }

    fn back(&mut self, redo: bool) {
        let (from, to) = if redo { (&mut self.next, &mut self.past) } else { (&mut self.past, &mut self.next) };
        if let Some(m) = from.pop() {
            to.push(std::mem::replace(&mut self.marks, m));
        }
    }

    /// What is being written becomes a mark; emptied, it is one no more.
    fn written(&mut self, keep: bool) {
        let Some(w) = self.words.take().filter(|_| keep) else { return };
        let text = w.text.trim().to_string();
        let mut all = self.marks.clone();
        match w.of.filter(|i| *i < all.len()) {
            Some(i) if text.is_empty() => drop(all.remove(i)),
            Some(i) => {
                let m = Mark { shape: Shape::Words(w.at, text), ink: self.ink };
                if *all[i] == m {
                    return;
                }
                all[i] = Arc::new(m);
            }
            None if text.is_empty() => return,
            None => all.push(Arc::new(Mark { shape: Shape::Words(w.at, text), ink: self.ink })),
        }
        self.change(all);
    }

    fn press(&mut self, p: At) {
        if self.words.is_some() {
            return self.written(true);
        }
        match self.tool {
            Tool::Pen => self.live = Some(Mark { shape: Shape::Pen(vec![p]), ink: self.ink }),
            Tool::Arrow => self.live = Some(Mark { shape: Shape::Arrow(p, p), ink: self.ink }),
            Tool::Words => {
                let page = self.page_size();
                let of = self.marks.iter().rposition(|m| matches!(m.shape, Shape::Words(..)) && m.touched(p, page));
                let (at, text) = match of.map(|i| (&self.marks[i].shape, self.marks[i].ink)) {
                    Some((Shape::Words(at, t), ink)) => {
                        self.ink = ink;
                        (*at, t.clone())
                    }
                    _ => ((p.0, p.1 - LINE / 2.0), String::new()),
                };
                self.words = Some(Words { at, text, of, new: true });
            }
            Tool::Rub => {
                self.rubbing = Some(false);
                self.rub(p);
            }
        }
    }

    fn rub(&mut self, p: At) {
        let page = self.page_size();
        let left: Marks = self.marks.iter().filter(|m| !m.touched(p, page)).cloned().collect();
        if left.len() == self.marks.len() {
            return;
        }
        // All that one stroke rubs out comes back at once.
        if self.rubbing.replace(true) == Some(true) {
            self.marks = left;
        } else {
            self.change(left);
        }
    }

    fn pull(&mut self, p: At, k: f64) {
        if self.rubbing.is_some() {
            return self.rub(p);
        }
        match self.live.as_mut().map(|m| &mut m.shape) {
            Some(Shape::Pen(all)) => {
                if all.last().is_none_or(|q| (p.0 - q.0).hypot(p.1 - q.1) * k > 1.5) {
                    all.push(p);
                }
            }
            Some(Shape::Arrow(_, b)) => *b = p,
            _ => {}
        }
    }

    fn lift(&mut self) {
        self.rubbing = None;
        if let Some(m) = self.live.take().filter(Mark::is_one) {
            let mut all = self.marks.clone();
            all.push(Arc::new(m));
            self.change(all);
        }
    }

    /// Nothing is drawn that isn't in the box already.
    fn same(&self) -> bool {
        self.words.as_ref().is_none_or(|w| w.text.trim().is_empty() && w.of.is_none()) && self.old.as_ref().map_or(self.marks.is_empty(), |o| o.1 == self.marks)
    }
}

/// What the bar was pressed for.
#[derive(PartialEq)]
enum Pressed {
    Nothing,
    Done,
    Cancel,
}

fn divider(ui: &mut Ui<'_>, l: Look) {
    ui.column().w(1).h(18).mx(4).bg(l.line_strong).children(|_| {});
}

/// The page with its marks, and the hand at it.
fn mark_paper(ui: &mut Ui<'_>, s: &mut Sheet, pressed: &mut Pressed) {
    let page = s.page_size();
    let mut k = 1.0;
    let r = ui.canvas(Sizing::FILL, Sizing::FILL).pointer_events_none().paint(|_| {}).rect();
    if r.w > 8.0 && r.h > 8.0 {
        // All of it is seen, however small its place is made.
        k = (r.w as f64 / page.0).min(r.h as f64 / page.1).min(1.0);
    }
    let (w, h) = ((page.0 * k) as f32, (page.1 * k) as f32);
    let v = View { k, x: 0.0, y: 0.0 };
    let mut hand = None;
    // Out of the flow: a page that doesn't fit yet would push the bar out.
    ui.column().absolute().top(0).left(0).fill().items_center().children(|ui| {
        ui.stack().size(w, h).overflow_hidden().children(|ui| {
            ui.image(&s.picture).size(w, h);
            s.layer(ui, k, w, h);
            match s.live.as_ref().map(|m| (&m.shape, m)) {
                Some((Shape::Pen(all), m)) if all.len() > 1 => {
                    let color = Color::hex(INKS[m.ink]);
                    // On small sheets of its own, so that only its end is drawn anew.
                    for (n, (at, places, of)) in scene::parts(all, &v, WIDE).into_iter().enumerate() {
                        ui.key(n, |ui| ui.column().fill().pl(at.x).pt(at.y).children(|ui| {
                            ui.canvas(at.w, at.h).pointer_events_none().paint(|p| scene::paint_part(p, &places, of, WIDE * k as f32, color));
                        }));
                    }
                }
                Some((Shape::Arrow(..), m)) => drop(ui.canvas(w, h).pointer_events_none().paint(|p| m.paint(p, k, page))),
                _ => {}
            }
            let r = ui.canvas(w, h).aria_label(tr!("標示層")).keys(&[Key::Escape]).track_pointer().paint(|_| {});
            if let Some(mut e) = s.words.take() {
                let ink = Color::hex(INKS[s.ink]);
                let (x, y) = v.on(e.at);
                let long = e.text.lines().map(width).fold(0.0, f64::max) as f32;
                let wide = (long + 60.0).clamp(160.0, 360.0).min(w - 8.0);
                let rows = e.text.split('\n').count().max(lines(&e.text, wide as f64 - 30.0).len()) as u32;
                let (x, y) = ((x - 9.0).min(w - wide - 4.0).max(4.0), (y - 7.0).min(h - 44.0).max(2.0));
                let i = ui.input();
                let (composing, enter) = (!i.preedit.is_empty(), !i.shift);
                let esc = !composing && ui.take_key(Key::Escape);
                let end = !composing && enter && ui.take_key(Key::Enter);
                ui.column().absolute().left(x).top(y).w(wide).rounded(7).bg(Color::hex(0xffffff)).border(1, ink).children(|ui| {
                    let mut t = cpui::Theme::light().with_font_size(SIZE as f32);
                    t.foreground = ink;
                    ui.with_theme(t, |ui| {
                        let r = ui.text_input(&mut e.text).placeholder(tr!("寫字，Enter 完成")).unframed().w_fill().multiline(rows.min(8)).autofocus().response();
                        if std::mem::take(&mut e.new) {
                            ui.focus(&r);
                            let to = e.text.len();
                            ui.select_text(&r, to..to);
                        }
                    });
                });
                s.words = Some(e);
                if esc || end {
                    s.written(end);
                    ui.focus(&r);
                    ui.request_repaint();
                }
            }
            hand = Some(r);
        });
    });
    let Some(r) = hand else { return };
    let at = r.rect();
    let down = ui.input().down;
    let now = ui.input().pressed;
    if let Some(p) = ui.pointer() {
        let p = v.off(((p.0 - at.x).clamp(0.0, at.w), (p.1 - at.y).clamp(0.0, at.h)));
        if now && (r.pressed() || r.clicked()) {
            s.press(p);
            if s.words.is_none() {
                ui.focus(&r);
            }
            ui.request_repaint();
        } else if s.live.is_some() || s.rubbing.is_some() {
            s.pull(p, k);
        }
    }
    if !down && (s.live.is_some() || s.rubbing.is_some()) {
        s.lift();
        ui.request_repaint();
    }
    if r.hovered() {
        ui.set_cursor(if s.tool == Tool::Words { CursorIcon::Text } else { CursorIcon::Crosshair });
    }
    if s.words.is_none() && r.focused() {
        if ui.shortcut_pressed(Shortcut::command('z').shift()) {
            s.back(true);
            ui.request_repaint();
        } else if ui.shortcut_pressed(Shortcut::command('z')) {
            s.back(false);
            ui.request_repaint();
        }
        if ui.key_pressed_on(&r, Key::Escape) {
            if s.live.take().is_none() {
                *pressed = Pressed::Cancel;
            }
            ui.request_repaint();
        }
    }
}

impl Window {
    /// The page `name` is being drawn on: it stands still, with the marks over it and the bar below.
    pub fn marking(&mut self, ui: &mut Ui<'_>, name: &str, l: Look) {
        let Some(mut s) = self.markup.on.remove(name) else { return };
        let mut pressed = Pressed::Nothing;
        ui.column().fill().children(|ui| {
            ui.stack().fill().bg(l.raised).overflow_hidden().children(|ui| mark_paper(ui, &mut s, &mut pressed));
            ui.column().w_fill().h(1).bg(l.line).children(|_| {});
            s.bar(ui, l, &mut pressed);
        });
        let gone = match pressed {
            Pressed::Cancel => {
                let sure = s.same() || s.sure.is_some_and(|t| t.elapsed() < SURE);
                if !sure {
                    s.sure = Some(Instant::now());
                    ui.request_repaint_after(SURE);
                }
                ui.request_repaint();
                sure
            }
            _ => false,
        };
        if !gone {
            self.markup.on.insert(name.into(), s);
        }
        if pressed == Pressed::Done {
            self.marked(name);
            ui.request_repaint();
        }
    }

    /// A page drawn on goes into its chat's box; whether all is well, so that what is written there can go.
    pub fn marked(&mut self, name: &str) -> bool {
        let Some(mut s) = self.markup.on.remove(name) else { return true };
        s.lift();
        s.written(true);
        if s.marks.is_empty() {
            if let Some((old, _)) = &s.old {
                self.markup.kept.remove(old);
                let d = self.drafts.entry(s.panel.clone()).or_default();
                d.files.retain(|f| f != old);
                untie(d);
                self.acts.push(Act::Say(tr!("已移除標示").into()));
            }
            return true;
        }
        if s.same() {
            return true;
        }
        let png = if self.away.is_some() { Err(tr!("還沒連上 daemon，標示先留著")) } else { s.png().ok_or(tr!("這張圖存不下來，標示先留著")) };
        let png = match png {
            Ok(p) => p,
            Err(why) => {
                self.markup.on.insert(name.into(), s);
                self.acts.push(Act::Say(why.into()));
                return false;
            }
        };
        self.markup.next += 1;
        let key = self.markup.next;
        self.acts.push(Act::Send(json!({ "t": "doc_mark", "panel": s.panel, "key": key, "session": s.project, "doc": s.doc, "rev": s.rev, "html": &*s.html, "data": base64::engine::general_purpose::STANDARD.encode(png) })));
        self.acts.push(Act::Marked(s.panel.clone()));
        self.markup.sent.insert(key, s);
        true
    }

    /// Pages drawn on for this box go with what is sent from it.
    pub fn marked_for(&mut self, panel: &str) -> bool {
        let all: Vec<String> = self.markup.on.iter().filter(|(_, s)| s.panel == panel).map(|(k, _)| k.clone()).collect();
        all.iter().fold(true, |ok, k| self.marked(k) && ok)
    }

    /// Something drawn is there for this box, not in it yet.
    pub fn marking_for(&self, panel: &str) -> bool {
        self.markup.on.values().any(|s| s.panel == panel && !s.same())
    }

    /// The daemon has a picture: it is about to be put in its box.
    pub fn mark_came(&mut self, paths: &[String], m: &Value) {
        let Some(path) = paths.first() else { return };
        self.markup.refs.insert(path.clone(), m["ref"].clone());
        if let Some(s) = m["key"].as_u64().and_then(|k| self.markup.sent.remove(&k)) {
            self.markup.kept.insert(path.clone(), s);
        }
    }

    /// The daemon didn't take them, or went: they are on their pages again.
    pub fn marks_back(&mut self) {
        for (_, s) in std::mem::take(&mut self.markup.sent) {
            self.markup.on.entry(s.page.clone()).or_insert(s);
        }
    }

    /// What is in no box any longer is let go of: each holds a picture.
    pub fn marks_rest(&mut self) {
        if self.markup.kept.is_empty() && self.markup.refs.is_empty() {
            return;
        }
        let coming = |p: &String| self.letters.values().flatten().filter_map(|l| l.came.as_ref()).any(|c| c.contains(p));
        let there = |p: &String| coming(p) || self.drafts.values().chain(&self.held).chain(self.on_way.iter().map(|o| &o.draft)).any(|d| d.files.contains(p));
        let lost: Vec<String> = self.markup.kept.keys().chain(self.markup.refs.keys()).filter(|p| !there(p)).cloned().collect();
        for p in lost {
            self.markup.kept.remove(&p);
            self.markup.refs.remove(&p);
        }
    }

    /// A picture in the box is drawn on again.
    pub fn mark_again(&mut self, path: &str) {
        let Some(mut s) = self.markup.kept.get(path).cloned() else { return };
        s.old = Some((path.into(), s.marks.clone()));
        let (page, panel, doc) = (s.page.clone(), s.panel.clone(), s.doc.clone());
        // What is being drawn on that page now goes in first.
        if !self.marked(&page) {
            return;
        }
        self.markup.on.insert(page.clone(), s);
        if page.starts_with("beside:") {
            self.acts.push(Act::Doc { panel, id: doc });
        } else {
            self.acts.push(Act::DocWindow { panel, id: doc });
        }
    }
}

impl Markup {
    pub fn can_again(&self, path: &str) -> bool {
        self.kept.contains_key(path)
    }

    /// Of files just put with a message: what it says of them, and which one they take the place of.
    pub fn tie(&mut self, d: &mut Draft) {
        for p in d.files.clone() {
            if let Some(r) = self.refs.remove(&p) {
                if !d.refs.iter().any(|x| x["item"] == r["item"]) {
                    d.refs.push(r);
                }
            }
            if let Some((old, _)) = self.kept.get_mut(&p).and_then(|s| s.old.take()) {
                self.kept.remove(&old);
                if let Some(i) = d.files.iter().position(|f| *f == old) {
                    d.files.retain(|f| *f != p);
                    d.files[i] = p;
                }
            }
        }
        untie(d);
    }
}

/// What is said of a picture goes with it.
pub fn untie(d: &mut Draft) {
    d.refs.retain(|r| r["rev"].is_null() || r["item"].as_str().is_some_and(|p| d.files.iter().any(|f| f == p)));
}

impl Sheet {
    /// The bar under it: the tools, the inks, back and on, and the two ways out.
    fn bar(&mut self, ui: &mut Ui<'_>, l: Look, pressed: &mut Pressed) {
        ui.flow().w_fill().px(8).py(6).gap(3).items_center().justify_center().bg(l.side).children(|ui| {
            for (t, icon, name) in [(Tool::Pen, icons::BOARD_PENCIL, tr!("畫筆")), (Tool::Arrow, icons::BOARD_MOVE_UP_RIGHT, tr!("箭頭")), (Tool::Words, icons::TYPE, tr!("文字")), (Tool::Rub, icons::ERASER, tr!("橡皮擦"))] {
                if tool(ui, icon.at(16.0), name, self.tool == t).clicked() {
                    self.written(true);
                    self.tool = t;
                }
            }
            divider(ui, l);
            for (i, (c, name)) in INKS.into_iter().zip([tr!("紅"), tr!("黃"), tr!("藍"), tr!("黑")]).enumerate() {
                let on = self.ink == i && self.tool != Tool::Rub;
                let r = ui.canvas(26.0, 26.0).aria_role(cpui::accesskit::Role::Button).aria_label(name).paint(|p| {
                    if on {
                        p.circle((13.0, 13.0), 11.0, 2.0, l.fg2);
                    }
                    p.rounded(Rect::new(5.0, 5.0, 16.0, 16.0), 8.0, l.line_strong);
                    p.rounded(Rect::new(6.0, 6.0, 14.0, 14.0), 7.0, Color::hex(c));
                });
                ui.tooltip(&r, name);
                if r.clicked() {
                    self.ink = i;
                    if self.tool == Tool::Rub {
                        self.tool = Tool::Pen;
                    }
                }
            }
            divider(ui, l);
            if tool_if(ui, icons::BOARD_UNDO2.at(16.0), tr!("復原"), false, !self.past.is_empty()).clicked() {
                self.words = None;
                self.back(false);
            }
            if tool_if(ui, icons::BOARD_REDO2.at(16.0), tr!("重做"), false, !self.next.is_empty()).clicked() {
                self.words = None;
                self.back(true);
            }
            let again = self.old.is_some();
            // Said on the button itself: a notice would lie over it.
            let out = match (self.sure.is_some_and(|t| t.elapsed() < SURE), again) {
                (true, true) => tr!("再按一次放棄"),
                (true, false) => tr!("再按一次取消"),
                (false, true) => tr!("放棄修改"),
                (false, false) => tr!("取消"),
            };
            if ui.key("out", |ui| ui.button(out).small().ghost().clicked()) {
                *pressed = Pressed::Cancel;
            }
            let empty = self.marks.is_empty() && self.words.is_none();
            let (name, can) = if empty && again { (tr!("移除標示"), true) } else { (tr!("完成"), !empty) };
            if ui.button(name).small().primary().disabled(!can).clicked() {
                *pressed = Pressed::Done;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cpui_test::{Harness, Role, Setup};

    /// A chat with a document beside it, which is being drawn on: a white page, 2 dots to a point.
    fn window() -> Harness<Window> {
        let mut w = Window::new(std::path::PathBuf::new(), true);
        w.model.apply(state(1));
        w.model.apply(json!({ "t": "ws_state", "panel": "p", "ws": { "members": [{ "id": "a", "alias": "claude", "status": "idle" }], "messages": [{ "id": "m", "seq": 7, "from": "a", "kind": "doc", "doc": "d1", "title": "方案" }], "artifacts": [{ "id": "o", "kind": "doc", "target": "d1", "title": "方案", "by": "a" }] } }));
        w.away = None;
        w.open = Some("p".into());
        w.tabs = vec!["p".into()];
        let mut fonts = cpui_test::fonts();
        fonts.ui.insert(0, cpui::FontSpec::Name("PingFang TC".into()));
        *crate::board::FONTS.lock().unwrap() = fonts.clone();
        let theme = crate::look::theme(crate::look::palette("default-dark").unwrap());
        crate::look::LOW.store(true, std::sync::atomic::Ordering::Relaxed);
        let mut h = Harness::with(Setup::new().size(1900, 700).scale(2.0).fonts(fonts).theme(theme), w);
        h.settle();
        draw_on(&mut h);
        h
    }

    fn state(rev: u64) -> Value {
        json!({ "t": "state", "state": { "panels": { "p": { "kind": "workspace", "title": "dev" } },
            "sessions": [{ "id": "s", "name": "Recursion", "docs": [{ "id": "d1", "title": "方案", "kind": "html", "author": "claude", "rev": rev, "chat": "p" }], "windows": [{ "id": "w", "root": { "panel": "p" } }] }] } })
    }

    fn draw_on(h: &mut Harness<Window>) {
        h.app.acts.push(Act::Doc { panel: "p".into(), id: "d1".into() });
        let page = Bitmap::from_rgba(600, 800, vec![255; 600 * 800 * 4]).unwrap();
        h.app.markup.on.insert("beside:d1".into(), Sheet::new("beside:d1", "p", ("s", "d1"), 1, "<p>v1", page, 2.0));
        h.app.mat.show(crate::materials::Thing::Doc("d1".into()));
        h.app.materials = Some(crate::materials::Tab::Docs);
        // It unfolds.
        for _ in 0..60 {
            h.frame();
        }
        h.settle();
    }

    fn on(h: &Harness<Window>) -> &Sheet {
        &h.app.markup.on["beside:d1"]
    }

    fn drag(h: &mut Harness<Window>, from: (f32, f32), to: (f32, f32)) {
        let r = h.find(Role::Image, "標示層").expect("the page").rect();
        let k = r.w / 300.0;
        let at = |p: (f32, f32)| (r.x + p.0 * k, r.y + p.1 * k);
        h.press_at(at(from));
        for i in 1..=8 {
            let t = i as f32 / 8.0;
            h.move_to(at((from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t)));
        }
        h.release_at(at(to));
        h.settle();
    }

    fn press(h: &mut Harness<Window>, name: &str) {
        let b = h.find(Role::Button, name).unwrap_or_else(|| panic!("no {name}")).rect();
        h.click_at((b.x + b.w / 2.0, b.y + b.h / 2.0));
        h.settle();
    }

    fn sent(h: &Harness<Window>, t: &str) -> Vec<Value> {
        h.app.sent.borrow().iter().filter(|m| m["t"] == t).cloned().collect()
    }

    fn came(h: &mut Harness<Window>, key: u64, path: &str) {
        h.app.got(json!({ "t": "files_granted", "panel": "p", "paths": [path], "mark": { "key": key, "ref": { "kind": "doc", "id": "d1", "item": path, "title": "方案", "rev": 1 } } }));
        h.settle();
    }

    #[test]
    fn marks_are_drawn_rubbed_out_and_taken_back() {
        let mut h = window();
        drag(&mut h, (40.0, 60.0), (200.0, 60.0));
        press(&mut h, "箭頭");
        press(&mut h, "藍");
        drag(&mut h, (60.0, 200.0), (160.0, 140.0));
        assert!(matches!((&on(&h).marks[0].shape, &on(&h).marks[1].shape), (Shape::Pen(_), Shape::Arrow(..))) && on(&h).marks[1].ink == 2);
        press(&mut h, "文字");
        drag(&mut h, (60.0, 300.0), (60.0, 300.0));
        h.type_text("這裡改小");
        h.key(Key::Enter);
        h.settle();
        assert!(matches!(&on(&h).marks[2].shape, Shape::Words(_, t) if t == "這裡改小"), "{:?}", on(&h).marks);
        if std::env::var_os("CPUI_UPDATE_SNAPSHOTS").is_some() {
            h.assert_snapshot("markup");
        }
        // One stroke of the eraser over two of them; both come back at once.
        press(&mut h, "橡皮擦");
        drag(&mut h, (100.0, 50.0), (100.0, 190.0));
        assert_eq!(on(&h).marks.len(), 1);
        press(&mut h, "復原");
        assert_eq!(on(&h).marks.len(), 3);
        press(&mut h, "重做");
        assert_eq!(on(&h).marks.len(), 1);
        // Given up only when asked twice.
        press(&mut h, "取消");
        assert!(h.app.markup.on.contains_key("beside:d1"));
        press(&mut h, "再按一次取消");
        assert!(h.app.markup.on.is_empty() && sent(&h, "doc_mark").is_empty());
    }

    #[test]
    fn it_goes_into_the_box_and_is_drawn_on_again() {
        let mut h = window();
        drag(&mut h, (40.0, 60.0), (200.0, 60.0));
        press(&mut h, "完成");
        let m = sent(&h, "doc_mark").pop().expect("sent");
        assert_eq!((&m["panel"], &m["doc"], &m["rev"], &m["html"]), (&json!("p"), &json!("d1"), &json!(1), &json!("<p>v1")));
        let png = base64::engine::general_purpose::STANDARD.decode(m["data"].as_str().unwrap()).unwrap();
        let p = image::load_from_memory(&png).unwrap().to_rgb8();
        // As large as the page was, the line where it was drawn.
        assert_eq!((p.dimensions(), p.get_pixel(240, 120).0, p.get_pixel(240, 400).0), ((600, 800), [0xe0, 0x31, 0x31], [255; 3]));
        came(&mut h, m["key"].as_u64().unwrap(), "/x/one.png");
        assert_eq!((&h.app.drafts["p"].files[..], &h.app.drafts["p"].refs[0]["rev"]), (&["/x/one.png".to_string()][..], &json!(1)));
        // Again: given up, all is as it was; changed, the new picture is where the old one was.
        h.app.drafts.get_mut("p").unwrap().files.push("/x/other.txt".into());
        h.app.acts.push(Act::MarkAgain("/x/one.png".into()));
        h.settle();
        assert_eq!(on(&h).marks.len(), 1);
        press(&mut h, "放棄修改");
        assert!(h.app.markup.on.is_empty() && h.app.drafts["p"].files.len() == 2);
        h.app.acts.push(Act::MarkAgain("/x/one.png".into()));
        h.settle();
        drag(&mut h, (40.0, 160.0), (200.0, 160.0));
        press(&mut h, "完成");
        let m = sent(&h, "doc_mark").pop().unwrap();
        came(&mut h, m["key"].as_u64().unwrap(), "/x/two.png");
        let d = &h.app.drafts["p"];
        assert_eq!((&d.files[..], d.refs.len(), &d.refs[0]["item"]), (&["/x/two.png".to_string(), "/x/other.txt".into()][..], 1, &json!("/x/two.png")));
        // All of it rubbed out: it is taken out of the box.
        h.app.acts.push(Act::MarkAgain("/x/two.png".into()));
        h.settle();
        press(&mut h, "橡皮擦");
        drag(&mut h, (100.0, 40.0), (100.0, 190.0));
        press(&mut h, "移除標示");
        assert!(h.app.drafts["p"].files == ["/x/other.txt"] && h.app.drafts["p"].refs.is_empty() && h.app.markup.on.is_empty());
    }

    #[test]
    fn what_is_sent_while_drawing_has_the_marks_as_they_are() {
        let mut h = window();
        drag(&mut h, (40.0, 60.0), (200.0, 60.0));
        press(&mut h, "送出");
        let m = sent(&h, "doc_mark").pop().expect("finished first");
        assert!(sent(&h, "ws_send").is_empty(), "not without its picture");
        came(&mut h, m["key"].as_u64().unwrap(), "/x/one.png");
        let s = sent(&h, "ws_send").pop().expect("sent");
        assert_eq!((&s["files"], &s["refs"][0]["item"], &s["refs"][0]["rev"]), (&json!(["/x/one.png"]), &json!("/x/one.png"), &json!(1)));
        // Refused, they are on their page again.
        draw_on(&mut h);
        drag(&mut h, (40.0, 60.0), (200.0, 60.0));
        press(&mut h, "完成");
        assert!(h.app.markup.on.is_empty());
        h.app.marks_back();
        h.settle();
        assert_eq!(on(&h).marks.len(), 1);
    }

    #[test]
    fn a_later_edition_is_told_of_and_the_one_drawn_on_opens() {
        let mut h = window();
        drag(&mut h, (40.0, 60.0), (200.0, 60.0));
        press(&mut h, "完成");
        let key = sent(&h, "doc_mark")[0]["key"].as_u64().unwrap();
        came(&mut h, key, "/x/one.png");
        h.app.model.apply(state(2));
        h.settle();
        assert!(h.find(Role::Label, "這張圖是第 1 版，現在是第 2 版").is_some());
        h.app.got(json!({ "t": "ws_msg", "panel": "p", "msg": { "id": "9", "seq": 9, "from": "you", "kind": "text", "text": "改這裡", "files": ["/x/one.png"], "refs": [{ "kind": "doc", "id": "d1", "item": "/x/one.png", "title": "方案", "rev": 1 }] } }));
        h.settle();
        press(&mut h, "第 1 版");
        // Nothing here draws one in a test without its program: then it is asked for, to be opened outside.
        assert!(h.app.mat.doc() == Some("d1@1") || sent(&h, "doc_get").iter().any(|m| m["doc"] == "d1@1"));
        h.app.mat.show(crate::materials::Thing::Doc("d1@1".into()));
        h.settle();
        assert!( h.find(Role::Label, "第 1 版，你標示時的樣子").is_some());
        assert!(h.find(Role::Button, "標示").is_none());
    }

    #[test]
    fn words_stay_on_the_page() {
        let (r, all) = block((280.0, 395.0), "這一段的意思不清楚，請寫得短一點，放到最上面", (300.0, 400.0));
        assert!(all.len() == 2 && r.x >= 8.0 && r.x + r.w <= 300.0 && r.y + r.h <= 400.0, "{r:?} {all:?}");
    }
}
