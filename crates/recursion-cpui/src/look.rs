//! What the window's parts have in common: its colours (ui/src/styles.css) and small controls.

use crate::themes::{Palette, FAMILIES, THEMES};
use cpui::{Bitmap, Color, FontSpec, IconSource, IconStep, Response, Theme, Ui};
use crate::sys::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy)]
pub struct Look {
    pub side: Color,
    pub raised: Color,
    pub menu: Color,
    /// The box to write in, and the human's bubbles.
    pub field: Color,
    pub bubble: Color,
    pub sel: Color,
    pub line: Color,
    pub line_strong: Color,
    pub fg2: Color,
    pub dim: Color,
    pub dim2: Color,
    pub faint: Color,
    pub accent: Color,
    pub ok: Color,
    pub warn: Color,
    pub err: Color,
}

/// The app's own two have colours of their own (ui/src/styles.css).
const DARK: Look = Look {
    side: Color::hex(0x26272c),
    raised: Color::hex(0x2b2c32),
    menu: Color::hex(0x232429),
    field: Color::hex(0x2f3034),
    bubble: Color::hex(0x2b2c30),
    sel: Color::hex(0x3a3b42),
    line: Color::hex(0x34353c),
    line_strong: Color::hex(0x5a5d68),
    fg2: Color::hex(0xc5c7ce),
    dim: Color::hex(0x8d8f98),
    dim2: Color::hex(0x6b6d76),
    faint: Color::hex(0x55575f),
    accent: Color::hex(0xe8714a),
    ok: Color::hex(0x4fae7a),
    warn: Color::hex(0xf6c177),
    err: Color::hex(0xe05a4f),
};

const LIGHT: Look = Look {
    side: Color::hex(0xe5e5e5),
    raised: Color::hex(0xf4f4f5),
    menu: Color::hex(0xffffff),
    field: Color::hex(0xffffff),
    bubble: Color::hex(0xf3f3f4),
    sel: Color::hex(0xd0d0d2),
    line: Color::hex(0xe4e4e6),
    line_strong: Color::hex(0xc2c2c5),
    fg2: Color::hex(0x3f3f46),
    dim: Color::hex(0x5b5c64),
    dim2: Color::hex(0x6b6c74),
    faint: Color::hex(0xa1a1aa),
    accent: Color::hex(0xc2501f),
    ok: Color::hex(0x1a7f4b),
    warn: Color::hex(0xa15c00),
    err: Color::hex(0xcc3439),
};

impl Look {
    /// `sel`, fainter.
    pub fn lit(&self, part: f32) -> Color {
        self.sel.alpha(self.sel.a * part)
    }

    /// A theme's, worked out of its few colours as `tokens` in ui/src/themes.ts does.
    fn of(p: &Palette) -> Look {
        match p.id {
            "default-dark" => return DARK,
            "default-light" => return LIGHT,
            _ => {}
        }
        let (d, white) = (p.dark, Color::hex(0xffffff));
        let paper = p.bg.mix(white, 0.7);
        Look {
            side: p.side,
            raised: p.raised,
            menu: if d { p.bg } else { paper },
            field: if d { p.bg.mix(p.fg, 0.09) } else { paper },
            bubble: p.raised,
            sel: p.fg.alpha(if d { 0.13 } else { 0.08 }),
            line: p.fg.alpha(if d { 0.11 } else { 0.09 }),
            line_strong: p.fg.alpha(if d { 0.28 } else { 0.26 }),
            fg2: p.bg.mix(p.fg, 0.85),
            dim: p.dim,
            dim2: p.bg.mix(p.dim, 0.8),
            faint: p.bg.mix(p.fg, if d { 0.35 } else { 0.38 }),
            accent: p.accent,
            ok: p.ok,
            warn: p.warn,
            err: p.err,
        }
    }
}

/// The colours that go with the theme shown, known by its ground and accent.
pub fn look(ui: &Ui<'_>) -> Look {
    static ALL: std::sync::LazyLock<Vec<(Color, Color, Look)>> = std::sync::LazyLock::new(|| THEMES.iter().map(|p| (p.bg, p.accent, Look::of(p))).collect());
    let t = ui.theme();
    ALL.iter().find(|(bg, accent, _)| *bg == t.background && *accent == t.accent).map_or(if t.is_dark() { DARK } else { LIGHT }, |x| x.2)
}

pub fn palette(id: &str) -> Option<&'static Palette> {
    THEMES.iter().find(|p| p.id == id)
}

/// What is chosen, as the daemon keeps it: a family following the system, or one theme always.
/// Nothing, or one there no longer is, is the app's own family; "light" and "dark" are from
/// before there were themes.
pub fn chosen(saved: Option<&str>) -> &str {
    match saved {
        Some("light") => "default-light",
        Some("dark") => "default-dark",
        Some(id) if palette(id).is_some() || FAMILIES.iter().any(|f| f.id == id) => id,
        _ => "fam:default",
    }
}

/// The light and the dark one of a choice; both the same for one theme always.
pub fn pair(choice: &str) -> [&'static Palette; 2] {
    let of = |id| palette(id).unwrap_or(&THEMES[0]);
    match FAMILIES.iter().find(|f| f.id == choice) {
        Some(f) => [of(f.light), of(f.dark)],
        None => [of(choice); 2],
    }
}

pub fn theme(p: &Palette) -> Theme {
    let (l, dark) = (Look::of(p), p.dark);
    let mut t = if dark { Theme::dark() } else { Theme::light() };
    t.background = p.bg;
    t.foreground = p.fg;
    t.surface = l.menu;
    t.muted = match p.id {
        "default-dark" => Color::hex(0x2f3036),
        "default-light" => Color::hex(0xefeff0),
        _ => p.fg.alpha(if dark { 0.07 } else { 0.05 }),
    };
    t.muted_foreground = l.dim;
    t.border = l.line;
    t.border_strong = l.line_strong;
    t.secondary = l.sel;
    t.danger = l.err;
    let mut t = t.with_accent(l.accent).with_font_size(14);
    // On it, as the app writes: white, but on a light one the ground's colour.
    t.accent_foreground = if luminance(p.accent) > 0.4 { p.bg } else { Color::hex(0xffffff) };
    // What is written in: the ground and border of the box under the chat.
    (t.field, t.field_focus) = (Some(l.field), Some(l.line_strong));
    t.radius_lg = 12.0;
    t.control_height_sm = 28.0;
    // As the app's menus and buttons write.
    (t.font_size, t.font_size_sm) = (13.5, 12.5);
    if dark {
        t.selection = Color::hex(0xffffff).alpha(0.25);
    }
    t
}

fn luminance(c: Color) -> f32 {
    let f = |v: f32| if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
    0.2126 * f(c.r) + 0.7152 * f(c.g) + 0.0722 * f(c.b)
}

/// A switch, on in the words' colour as the app's are; true once it is flicked.
pub fn flick(ui: &mut Ui<'_>, on: bool, label: &str) -> bool {
    let mut t = ui.theme();
    (t.accent, t.accent_foreground) = (t.foreground, t.background);
    let mut now = on;
    ui.with_theme(t, |ui| ui.switch(&mut now, "").aria_label(label).changed())
}

/// As the sidebar slides, so does all that comes from an edge or folds.
pub fn slide() -> cpui::Motion {
    cpui::Motion::new(0.18).cubic_bezier(0.4, 0.0, 0.2, 1.0)
}

/// The human asked the system for less movement: things are where they go at once.
pub fn still() -> bool {
    static STILL: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *STILL.get_or_init(|| {
        let says = |cmd: &str, args: &[&str]| std::process::Command::new(cmd).args(args).output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
        if cfg!(test) {
            false
        } else if cfg!(target_os = "macos") {
            says("defaults", &["read", "com.apple.universalaccess", "reduceMotion"]) == "1"
        } else {
            says("gsettings", &["get", "org.gnome.desktop.interface", "enable-animations"]) == "false"
        }
    })
}

/// The colour an agent's name is written in (colorFor in ui/src/WorkspaceView.tsx).
pub fn color_of(id: &str) -> Color {
    const COLORS: [u32; 8] = [0xe8714a, 0x3fb8a8, 0x6a8cff, 0xc792ea, 0xe0a83a, 0x4ab36b, 0xe05d8c, 0x4aa3d9];
    let h = id.encode_utf16().fold(0u32, |h, c| h.wrapping_mul(31).wrapping_add(c.into()));
    Color::hex(COLORS[h as usize % COLORS.len()])
}

/// An agent's mark by whether it is at work: at rest it is gray and faint, as what is disabled.
pub fn agent(ui: &mut Ui<'_>, kind: &str, size: u32, works: bool) {
    thread_local! {
        static GRAY: [Bitmap; 2] = [include_bytes!("../assets/claude-rest.png").as_slice(), include_bytes!("../assets/acp-rest.png")].map(|b| Bitmap::from_png(b).expect("a mark of ours"));
    }
    ui.row().opacity(if works { 1.0 } else { 0.38 }).children(|ui| match kind {
        // Black and white as it is.
        _ if works || kind == "codex" => avatar(ui, kind, size),
        _ => {
            let mark = GRAY.with(|m| m[(kind != "claude") as usize].clone());
            ui.image(&mark).size(size, size);
        }
    });
}

/// An agent's mark: its maker's.
pub fn avatar(ui: &mut Ui<'_>, kind: &str, size: u32) {
    thread_local! {
        static MARKS: [Bitmap; 4] = [
            include_bytes!("../assets/claude.png").as_slice(),
            include_bytes!("../assets/codex.png"),
            include_bytes!("../assets/codex-light.png"),
            include_bytes!("../assets/acp.png"),
        ]
        .map(|b| Bitmap::from_png(b).expect("a mark of ours"));
    }
    let n = match kind {
        "claude" => 0,
        "codex" if ui.theme().is_dark() => 1,
        "codex" => 2,
        _ => 3,
    };
    let mark = MARKS.with(|m| m[n].clone());
    ui.image(&mark).size(size, size);
}

/// One of the app's icons (icons.rs), at the size and weight the app draws it: thin at 16 beside
/// words, `bold` in the bars and the sidebar.
#[derive(Debug, Clone, Copy)]
pub struct Icon {
    steps: &'static [IconStep],
    size: f32,
    width: f32,
    bright: bool,
}

impl Icon {
    pub const fn new(steps: &'static [IconStep]) -> Icon {
        Icon { steps, size: 16.0, width: 1.5, bright: false }
    }
    pub const fn at(self, size: f32) -> Icon {
        Icon { size, ..self }
    }
    /// As bright as words.
    pub const fn lit(self) -> Icon {
        Icon { bright: true, ..self }
    }
    /// Drawn thicker.
    pub const fn thick(self, size: f32) -> Icon {
        Icon { size, width: 2.0, ..self }
    }
    /// Thicker, and as bright as words.
    pub const fn bold(self, size: f32) -> Icon {
        Icon { size, width: 2.0, bright: true, ..self }
    }
}

impl From<Icon> for IconSource {
    fn from(i: Icon) -> IconSource {
        IconSource::Steps { steps: i.steps, width: i.width }
    }
}

/// A small button of one icon; `on`: what it shows is open.
pub fn tool(ui: &mut Ui<'_>, icon: Icon, tip: &str, on: bool) -> Response {
    tool_if(ui, icon, tip, on, true)
}

pub fn tool_if(ui: &mut Ui<'_>, icon: Icon, tip: &str, on: bool, can: bool) -> Response {
    let (l, mut t) = (look(ui), ui.theme());
    t.foreground = if on || icon.bright && can { t.foreground } else { l.dim };
    t.secondary_foreground = t.foreground;
    // A button's icon is 2 larger than its words, which this one hasn't.
    t.font_size_sm = icon.size - 2.0;
    ui.with_theme(t, |ui| {
        let b = ui.button(tip).icon(icon).icon_only().small().disabled(!can).tooltip(tip);
        if on { b.response() } else { b.ghost().response() }
    })
}

/// The app's font is there, whose words sit a point low in their line.
pub static LOW: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(target_arch = "wasm32")]
thread_local! {
    /// The fonts the page came with, those for most words first.
    pub static FONTS: std::cell::RefCell<Vec<&'static [u8]>> = const { std::cell::RefCell::new(vec![]) };
    static REPAINT: std::cell::RefCell<Option<cpui::Waker>> = const { std::cell::RefCell::new(None) };
    static CHANGED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The remaining CJK glyphs arrive after the first frame. FontSpec owns a
/// static reference, so keep only one copy for the lifetime of this page.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn more_font(bytes: Vec<u8>) {
    FONTS.with_borrow_mut(|all| {
        if all.len() == 3 {
            all.push(Box::leak(bytes.into_boxed_slice()));
            CHANGED.set(true);
            REPAINT.with_borrow(|w| {
                if let Some(w) = w { w.wake(); }
            });
        }
    });
}

#[cfg(target_arch = "wasm32")]
pub fn refresh_fonts(ui: &mut Ui<'_>, own: &str, mono: &str) {
    REPAINT.with_borrow_mut(|w| { w.get_or_insert_with(|| ui.waker()); });
    if CHANGED.replace(false) {
        ui.set_fonts(fonts(own, mono));
    }
}

/// What the window writes in: the fonts chosen first, then the app's, then the system's for what
/// those lack (ui/src/appearance.ts). Pictures of whiteboards are written in the same.
pub fn fonts(own: &str, mono: &str) -> cpui::FontSet {
    let there = |f: &str| !f.is_empty() && FontSpec::Name(f.into()).check().is_ok();
    let mut set = cpui::FontSet::default();
    if there("PingFang TC") {
        set.ui.insert(0, FontSpec::Name("PingFang TC".into()));
    }
    LOW.store(there("PingFang TC") && !there(own), std::sync::atomic::Ordering::Relaxed);
    if there(own) {
        set.ui.insert(0, FontSpec::Name(own.into()));
    }
    for f in ["JetBrains Mono", mono] {
        if there(f) {
            set.mono.insert(0, FontSpec::Name(f.into()));
        }
    }
    #[cfg(target_arch = "wasm32")]
    FONTS.with_borrow(|all| {
        // build-web.sh supplies the fixed-width Latin face first, then
        // proportional text, emoji and (once downloaded) the rest of CJK.
        if let Some((fixed, text)) = all.split_first() {
            set.mono.insert(0, FontSpec::Bytes(fixed));
            for b in text {
                set.ui.push(FontSpec::Bytes(b));
                set.mono.push(FontSpec::Bytes(b));
            }
        }
    });
    crate::term::fonts(&mut set, mono);
    *crate::board::FONTS.lock().unwrap() = set.clone();
    set
}

/// Words beside an icon, their middle at its middle.
pub fn beside<'a>(ui: &mut Ui<'a>, f: impl FnOnce(&mut Ui<'a>)) {
    let low = LOW.load(std::sync::atomic::Ordering::Relaxed);
    ui.row().pb(if low { 2 } else { 0 }).children(f);
}

/// Round, of one colour.
pub fn dot(ui: &mut Ui<'_>, size: f32, color: Color) {
    ui.column().size(size, size).rounded_full().bg(color).children(|_| {});
}

/// How wide what is beside an edge was as the edge was taken hold of (`held`), and how far right the
/// pointer has pulled it since. Not by where the edge was drawn: that is of the frame before, and the two
/// would push each other to and fro.
pub fn pulled(ui: &Ui<'_>, edge: &cpui::Response, held: &mut Option<(f32, f32)>, wide: f32) -> Option<(f32, f32)> {
    let Some((x, _)) = ui.pointer().filter(|_| edge.pressed()) else {
        *held = None;
        return None;
    };
    let (from, was) = *held.get_or_insert((x, wide));
    Some((was, x - from))
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

#[cfg(unix)]
fn local(ms: u64) -> libc::tm {
    let t = (ms / 1000) as libc::time_t;
    // SAFETY: both point to values of this function's own.
    unsafe {
        let mut tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        tm
    }
}

/// The month, day, hour and minute it is here, of milliseconds since 1970.
#[cfg(unix)]
pub fn date(ms: u64) -> (i32, i32, i32, i32) {
    let tm = local(ms);
    (tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min)
}

/// How many minutes ahead of UTC it is here now.
#[cfg(unix)]
pub fn zone() -> i64 {
    local(now()).tm_gmtoff as i64 / 60
}
#[cfg(target_arch = "wasm32")]
pub fn zone() -> i64 {
    -js_sys::Date::new_0().get_timezone_offset() as i64
}
#[cfg(target_arch = "wasm32")]
pub fn date(ms: u64) -> (i32, i32, i32, i32) {
    let d = js_sys::Date::new(&(ms as f64).into());
    (d.get_month() as i32 + 1, d.get_date() as i32, d.get_hours() as i32, d.get_minutes() as i32)
}
#[cfg(not(any(unix, target_arch = "wasm32")))]
pub fn zone() -> i64 {
    0
}

/// UTC, from the days since 1970 (Howard Hinnant's `civil_from_days`).
#[cfg(not(any(unix, target_arch = "wasm32")))]
pub fn date(ms: u64) -> (i32, i32, i32, i32) {
    let z = (ms / 86_400_000) as i64 + 719_468;
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (month as i32, (doy - (153 * mp + 2) / 5 + 1) as i32, (ms / 3_600_000 % 24) as i32, (ms / 60_000 % 60) as i32)
}

/// Which day it is here, counted from 1970, and its year, month and day.
pub fn day(ms: u64) -> (i64, i64, u32, u32) {
    let n = (ms as i64 / 60_000 + zone()).div_euclid(1440);
    // Howard Hinnant's `civil_from_days`.
    let z = n + 719_468;
    let (era, doe) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (n, yoe + era * 400 + (m <= 2) as i64, m as u32, (doy - (153 * mp + 2) / 5 + 1) as u32)
}

pub fn today() -> i64 {
    day(now()).0
}

/// A time of day here, of milliseconds since 1970.
pub fn clock(ms: u64) -> String {
    let (_, _, h, m) = date(ms);
    format!("{h:02}:{m:02}")
}

/// How long something has run, to the second.
pub fn lasts(ms: u64) -> String {
    match ms / 1000 {
        s @ 0..60 => tr!("{s} 秒"),
        s @ 60..3600 => tr!("{} 分 {} 秒", s / 60, s % 60),
        s => tr!("{} 小時 {} 分", s / 3600, s / 60 % 60),
    }
}

pub fn ago(ms: u64) -> String {
    match now().saturating_sub(ms) / 60_000 {
        0 => tr!("剛剛").into(),
        m @ 1..60 => tr!("{m} 分鐘前"),
        m @ 60..1440 => tr!("{} 小時前", m / 60),
        m => tr!("{} 天前", m / 1440),
    }
}

/// When a window of an account's starts anew: soon, how long until then; later, the day and time.
pub fn anew(at: f64) -> String {
    let ms = (at * 1000.0) as u64;
    match ((at * 1000.0 - now() as f64) / 60_000.0).round() as i64 {
        ..=0 => tr!("已重置").into(),
        m @ 1..60 => tr!("{m} 分後"),
        m @ 60..1440 => tr!("{} 小時 {} 分後", m / 60, m % 60),
        // 1970 began on a Thursday.
        _ => tr!("週{} {}", [tr!("四"), tr!("五"), tr!("六"), tr!("日"), tr!("一"), tr!("二"), tr!("三")][((ms as i64 / 60_000 + zone()) / 1440).rem_euclid(7) as usize], clock(ms)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_theme_is_worked_out_as_the_app_does() {
        let l = Look::of(palette("claude-dark").unwrap());
        let near = |a: Color, b: u32| {
            let b = Color::hex(b);
            assert!((a.r - b.r).abs().max((a.g - b.g).abs()).max((a.b - b.b).abs()) < 0.004, "{a:?} {b:?}");
        };
        // As the app drew them: --box, --fg-2, --dim-2 and --faint.
        near(l.field, 0x2c2c2b);
        near(l.fg2, 0xccc9c5);
        near(l.dim2, 0x83807b);
        near(l.faint, 0x636260);
    }

    #[test]
    fn a_choice_kept_from_before_or_unknown_is_still_a_theme() {
        assert_eq!([Some("dark"), Some("nord"), Some("fam:claude"), Some("gone"), None].map(chosen), ["default-dark", "nord", "fam:claude", "fam:default", "fam:default"]);
        assert_eq!(pair("fam:claude").map(|p| p.id), ["claude-light", "claude-dark"]);
        assert_eq!(pair("nord").map(|p| p.id), ["nord", "nord"]);
    }

    #[test]
    fn names_have_the_colours_they_have_in_the_app() {
        assert_eq!(color_of("claude"), Color::hex(0xe05d8c));
        assert_eq!(color_of("codex"), Color::hex(0xc792ea));
    }
}
