//! What the window's parts have in common: its colours (ui/src/styles.css) and small controls.

use cpui::{Bitmap, Color, IconSource, IconStep, Response, Theme, Ui};
use std::time::{SystemTime, UNIX_EPOCH};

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
    pub warn: Color,
    pub err: Color,
}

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
    warn: Color::hex(0xf6c177),
   
    err: Color::hex(0xe05a4f),
};

const PAPER: Color = Color::hex(0xece9e4);

/// Claude Dark, worked out as `tokens` in ui/src/themes.ts does.
const CLAUDE: Look = Look {
    side: Color::hex(0x252220),
    raised: Color::hex(0x2b2b2a),
    menu: CLAUDE_BG,
    field: Color::hex(0x2c2c2b),
    bubble: Color::hex(0x2b2b2a),
    sel: PAPER.alpha(0.13),
    line: PAPER.alpha(0.11),
    line_strong: PAPER.alpha(0.28),
    fg2: Color::hex(0xcccac6),
    dim: Color::hex(0x9e9a94),
    dim2: Color::hex(0x83807b),
    faint: Color::hex(0x636260),
    accent: Color::hex(0xd97757),
    warn: Color::hex(0xe0a55c),
    err: Color::hex(0xe0705f),
};
const CLAUDE_BG: Color = Color::hex(0x191919);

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
    warn: Color::hex(0xa15c00),
   
    err: Color::hex(0xcc3439),
};

impl Look {
    /// `sel`, fainter.
    pub fn lit(&self, part: f32) -> Color {
        self.sel.alpha(self.sel.a * part)
    }
}

pub fn look(ui: &Ui<'_>) -> Look {
    let t = ui.theme();
    match t.is_dark() {
        true if t.background == CLAUDE_BG => CLAUDE,
        true => DARK,
        false => LIGHT,
    }
}

/// The app's own (ui/src/themes.ts): "claude-dark", "light" (Default Light), else Default Dark.
pub fn theme(id: &str) -> Theme {
    let (claude, dark) = (id == "claude-dark", id != "light");
    let l = if claude { CLAUDE } else if dark { DARK } else { LIGHT };
    let mut t = if dark { Theme::dark() } else { Theme::light() };
    t.background = Color::hex(if dark { 0x1d1e22 } else { 0xffffff });
    t.foreground = Color::hex(if dark { 0xe8e8ea } else { 0x18181b });
    if claude {
        (t.background, t.foreground) = (CLAUDE_BG, PAPER);
    }
    t.surface = l.menu;
    t.muted = if dark { Color::hex(0x2f3036) } else { Color::hex(0xefeff0) };
    if claude {
        t.muted = PAPER.alpha(0.07);
    }
    t.muted_foreground = l.dim;
    t.border = l.line;
    t.border_strong = l.line_strong;
    t.secondary = l.sel;
    t.danger = l.err;
    let mut t = t.with_accent(l.accent).with_font_size(14);
    // White on it, as the app writes.
    t.accent_foreground = Color::hex(0xffffff);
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

/// The colour an agent's name is written in (colorFor in ui/src/WorkspaceView.tsx).
pub fn color_of(id: &str) -> Color {
    const COLORS: [u32; 8] = [0xe8714a, 0x3fb8a8, 0x6a8cff, 0xc792ea, 0xe0a83a, 0x4ab36b, 0xe05d8c, 0x4aa3d9];
    let h = id.encode_utf16().fold(0u32, |h, c| h.wrapping_mul(31).wrapping_add(c.into()));
    Color::hex(COLORS[h as usize % COLORS.len()])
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

/// Words beside an icon, their middle at its middle.
pub fn beside<'a>(ui: &mut Ui<'a>, f: impl FnOnce(&mut Ui<'a>)) {
    let low = LOW.load(std::sync::atomic::Ordering::Relaxed);
    ui.row().pb(if low { 2 } else { 0 }).children(f);
}

/// Round, of one colour.
pub fn dot(ui: &mut Ui<'_>, size: f32, color: Color) {
    ui.column().size(size, size).rounded_full().bg(color).children(|_| {});
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// A time of day here, of milliseconds since 1970.
#[cfg(unix)]
pub fn clock(ms: u64) -> String {
    let t = (ms / 1000) as libc::time_t;
    // SAFETY: both point to values of this function's own.
    let tm = unsafe {
        let mut tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        tm
    };
    format!("{:02}:{:02}", tm.tm_hour, tm.tm_min)
}
#[cfg(not(unix))]
pub fn clock(ms: u64) -> String {
    format!("{:02}:{:02} UTC", ms / 3_600_000 % 24, ms / 60_000 % 60)
}

pub fn ago(ms: u64) -> String {
    match now().saturating_sub(ms) / 60_000 {
        0 => "剛剛".into(),
        m @ 1..60 => format!("{m} 分鐘前"),
        m @ 60..1440 => format!("{} 小時前", m / 60),
        m => format!("{} 天前", m / 1440),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_dark_is_the_apps() {
        // --box, --fg-2, --dim-2 and --faint: mixes of its few colors.
        let near = |a: Color, b: Color| (a.r - b.r).abs().max((a.g - b.g).abs()).max((a.b - b.b).abs()) < 0.004;
        assert!(near(CLAUDE.field, CLAUDE_BG.mix(PAPER, 0.09)));
        assert!(near(CLAUDE.fg2, CLAUDE_BG.mix(PAPER, 0.85)));
        assert!(near(CLAUDE.dim2, CLAUDE_BG.mix(CLAUDE.dim, 0.8)));
        assert!(near(CLAUDE.faint, CLAUDE_BG.mix(PAPER, 0.35)));
    }

    #[test]
    fn names_have_the_colours_they_have_in_the_app() {
        assert_eq!(color_of("claude"), Color::hex(0xe05d8c));
        assert_eq!(color_of("codex"), Color::hex(0xc792ea));
    }
}
