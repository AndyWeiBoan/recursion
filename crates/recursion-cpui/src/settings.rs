//! The settings: the app's in a window over the rest (ui/src/Settings.tsx), and a chat's in place
//! of its messages (ui/src/SettingsWindow.tsx). A change is saved as it is made.

use crate::extras::{layered, Kind};
use crate::icons;
use crate::look::{ago, avatar, chosen, dot, flick, look, palette, tool, Icon, Look};
use crate::model::{Member, Project, Spell};
use crate::themes::{Palette, FAMILIES, THEMES};
use crate::view::{Act, Window};
use cpui::{Align, Color, Rect, Response, Ui};
use serde_json::{json, Value};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Page {
    #[default]
    General,
    Agents,
    Accounts,
    Extras,
    Spells,
    Remote,
    Storage,
    Keys,
    About,
}

fn pages() -> [(Page, &'static str, Icon); 9] {
    [
    (Page::General, tr!("一般"), icons::SETTINGS),
    (Page::Agents, "Agents", icons::AGENTS),
    (Page::Accounts, tr!("帳號"), icons::USER),
    (Page::Extras, tr!("擴充功能"), icons::PLUG),
    (Page::Spells, tr!("咒語"), icons::ASKS),
    (Page::Remote, tr!("遠端主機"), icons::CONN),
    (Page::Storage, tr!("儲存空間"), icons::FOLDER),
    (Page::Keys, tr!("快捷鍵"), icons::KEYBOARD),
    (Page::About, tr!("軟體資訊"), icons::INFO),
]
}

/// Which of a chat's settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Of {
    Chat,
    Agents,
    Project,
    Extras,
}

/// A text being changed, sent once it is left.
#[derive(Debug, Default)]
struct Field {
    text: String,
    focused: bool,
    seen: bool,
    /// Sent, and not come back from the daemon yet.
    sent: Option<String>,
    /// What would be sent of it now.
    due: Option<Value>,
}

#[derive(Debug, Default)]
pub struct Fields(HashMap<String, Field>);

impl Fields {
    /// The field `key`, whose text is `now` as the daemon has it. `send`: what saves a new one;
    /// nothing when it can't be that, and the old one comes back.
    fn show(&mut self, ui: &mut Ui<'_>, acts: &mut Vec<Act>, key: &str, now: &str, send: impl Fn(&str) -> Option<Value>, input: impl FnOnce(&mut Ui<'_>, &mut String) -> Response) {
        let f = self.0.entry(key.into()).or_insert_with(|| Field { text: now.into(), ..Field::default() });
        if f.sent.as_deref().is_some_and(|s| s == now.trim()) {
            f.sent = None;
        }
        if !f.focused && f.sent.is_none() {
            f.text = now.into();
        }
        let r = ui.key(key, |ui| input(ui, &mut f.text));
        let text = f.text.trim().to_string();
        let new = text != now.trim() && f.sent.as_ref() != Some(&text);
        f.due = new.then(|| send(&text)).flatten();
        if r.lost_focus() || r.submitted() {
            match f.due.take() {
                Some(m) => {
                    acts.push(Act::Send(m));
                    f.sent = Some(text);
                }
                None if new => f.text = now.into(),
                None => {}
            }
        }
        (f.focused, f.seen) = (r.focused(), true);
    }

    /// Once all that is shown was: what went from view while it was written in is saved too.
    pub fn sweep(&mut self, acts: &mut Vec<Act>) {
        self.0.retain(|_, f| {
            if !f.seen {
                acts.extend(f.due.take().map(Act::Send));
            }
            std::mem::take(&mut f.seen)
        });
    }

    /// Something wasn't taken: back to what the daemon has.
    pub fn refused(&mut self) {
        self.0.values_mut().for_each(|f| f.sent = None);
    }
}

/// A spell being written: where it stands among them, or at the end.
#[derive(Debug, Default)]
struct Writing {
    at: Option<usize>,
    builtin: bool,
    name: String,
    desc: String,
    prompt: String,
}

#[derive(Default)]
pub struct State {
    page: Page,
    /// The chat whose settings are in place of its messages.
    pub chat: Option<(String, Of)>,
    /// The agent whose settings are folded out.
    pub member: Option<String>,
    /// Asked whether it is to leave.
    leaving: bool,
    /// One more being added.
    pub join: Option<crate::join::Join>,
    pub extras: crate::extras::State,
    pub fields: Fields,
    spell: Option<Writing>,
    restart: bool,
    /// A font of another name is being written: the interface's, the fixed-width one.
    own_font: [bool; 2],
}

/// The app's own steps of zoom (ui/src/zoom.ts).
pub const LEVELS: [f32; 11] = [0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0];

pub fn step(from: f32, up: bool) -> f32 {
    if up { LEVELS.into_iter().find(|&l| l > from) } else { LEVELS.into_iter().rev().find(|&l| l < from) }.unwrap_or(from)
}

/// A few common ones to pick from, of those installed; any other can be written (ui/src/Settings.tsx).
/// Codex's conversation begun again from a summary (the daemon's agents/fresh.rs).
const FRESH: &str = "codex.fresh.on";
const SANS: [&str; 6] = ["Inter", "Noto Sans TC", "PingFang TC", "Source Han Sans TC", "Roboto", "Ubuntu"];
const MONO: [&str; 8] = ["JetBrains Mono", "SF Mono", "Menlo", "Fira Code", "Cascadia Code", "Hack", "Iosevka", "Noto Sans Mono CJK TC"];

/// Whether a font is installed; looked up once.
fn has_font(name: &str) -> bool {
    static KNOWN: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<String, bool>>> = std::sync::LazyLock::new(Default::default);
    *KNOWN.lock().unwrap().entry(name.into()).or_insert_with(|| cpui::FontSpec::Name(name.into()).check().is_ok())
}

pub fn modes() -> [(&'static str, &'static str, &'static str); 3] {
    [("ask", tr!("每次都問"), tr!("改檔案、跑指令都先問你")), ("edits", tr!("自動改檔"), tr!("改檔案不用問，跑指令先問你")), ("auto", tr!("全自動"), tr!("什麼都不問直接做：能跑任何指令、改專案外的檔案"))]
}

pub fn mode_icon(mode: &str) -> Icon {
    match mode {
        "ask" => icons::ASK,
        "auto" => icons::AUTO,
        _ => icons::EDITS,
    }
}

pub fn hint(ui: &mut Ui<'_>, l: Look, text: &str) {
    ui.text(text).text_size(12.5).line_height(19).text_color(l.dim).w_fill();
}

pub fn label(ui: &mut Ui<'_>, text: &str) {
    ui.text(text).text_size(13).font_medium();
}

/// A button with a line around it, of a mark or word.
pub fn small(ui: &mut Ui<'_>, text: &str, can: bool) -> bool {
    ui.button(text).outline().small().disabled(!can).clicked()
}

/// − value +, and back to what it is by itself when it isn't: -1, 1 or 0.
fn stepper(ui: &mut Ui<'_>, value: &str, down: bool, up: bool, back: bool) -> Option<i8> {
    let mut to = None;
    ui.row().gap(4).items_center().children(|ui| {
        if small(ui, "−", down) {
            to = Some(-1);
        }
        ui.row().w(56).center().children(|ui| drop(ui.text(value).mono().text_size(12.5)));
        if small(ui, tr!("＋"), up) {
            to = Some(1);
        }
        if back && ui.button(tr!("還原")).ghost().small().clicked() {
            to = Some(0);
        }
    });
    to
}

/// A font: the built-in one, a common one, or any other by its name; the window is written in it at once.
#[allow(clippy::too_many_arguments)]
fn font_pick(ui: &mut Ui<'_>, l: Look, name: &str, what: &str, sample: &str, all: &[&'static str], mono: bool, font: &mut String, own: &mut bool) {
    const OWN: &str = "\0own";
    ui.key(name, |ui| {
        ui.column().w_fill().gap(7).children(|ui| {
            label(ui, name);
            let mut of = vec![(String::new(), tr!("預設"))];
            of.extend(all.iter().filter(|f| has_font(f) || **f == *font).map(|f| (f.to_string(), *f)));
            of.push((OWN.into(), tr!("其他…")));
            *own |= !of.iter().any(|(f, _)| f == font);
            let mut now = if *own { OWN.into() } else { font.clone() };
            ui.row().gap(8).items_center().children(|ui| {
                if ui.select(&mut now, &of).aria_label(name).w(240).changed() {
                    *own = now == OWN;
                    if !*own {
                        *font = now;
                    }
                }
                if *own {
                    ui.text_input(font).placeholder(tr!("字型名稱，例如 IBM Plex Sans")).w(240);
                }
            });
            let text = ui.text(sample).text_size(14);
            if mono { drop(text.mono()) } else { drop(text) }
            if *own && !font.trim().is_empty() && !has_font(font.trim()) {
                ui.text(tr!("這台電腦沒有這個字型，先用預設的。")).text_size(12.5).text_color(l.warn);
            }
            hint(ui, l, what);
        });
    });
}

/// One of a few, in a menu under `r`: the one picked.
pub fn choose<'o>(ui: &mut Ui<'_>, r: &Response, cur: &str, of: impl IntoIterator<Item = (&'o str, &'o str, &'o str)>) -> Option<String> {
    let mut picked = None;
    ui.dropdown_menu(r).align(Align::End).children(|ui| {
        for (value, name, note) in of {
            ui.key(value, |ui| {
                let item = ui.menu_item(name).checked(value == cur);
                if if note.is_empty() { item.clicked() } else { item.description(note).clicked() } {
                    picked = Some(value.to_string());
                }
            });
        }
        // A checked item leaves its menu open, for several to be switched; here one is picked.
        if picked.is_some() {
            ui.close_popover();
        }
    });
    picked
}

/// A row of a card: what it is, and at its right what it is now. It answers as a whole.
pub fn row(ui: &mut Ui<'_>, l: Look, deep: bool, icon: impl FnOnce(&mut Ui<'_>), name: &str, value: impl FnOnce(&mut Ui<'_>)) -> Response {
    let row = ui.row().w_fill().min_h(if deep { 42 } else { 46 }).pl(if deep { 38 } else { 14 }).pr(14).gap(10).items_center();
    let (_, r) = row.hover(|s| s.bg(l.lit(0.35))).children_with_response(|ui| {
        ui.row().w(20).center().children(icon);
        ui.text(name).text_size(14);
        ui.spacer();
        value(ui);
    });
    r
}

pub fn mark(icon: Icon, l: Look) -> impl FnOnce(&mut Ui<'_>) {
    move |ui| drop(ui.icon(icon).size(17).text_color(l.dim))
}

/// What a row is now, and that there is more to pick from.
pub fn value(ui: &mut Ui<'_>, l: Look, text: &str, open: bool) {
    ui.row().max_w(240).children(|ui| drop(ui.text(text).text_size(13.5).text_color(l.dim).truncate()));
    ui.icon(if open { icons::DROPDOWN } else { icons::EXPAND }).size(14).text_color(l.dim);
}

pub fn rule(ui: &mut Ui<'_>, l: Look) {
    ui.column().w_fill().h(1).bg(l.line).children(|_| {});
}

fn card(ui: &mut Ui<'_>, l: Look, f: impl FnOnce(&mut Ui<'_>)) {
    ui.column().w_fill().rounded(12).border(1, l.line_strong.alpha(l.line_strong.a * 0.6)).max_h(10_000).overflow_hidden().children(f);
}

/// A name, at the right of its row.
fn name_input(hint: &'static str) -> impl FnOnce(&mut Ui<'_>, &mut String) -> Response {
    move |ui, text| ui.row().w(200).children(|ui| ui.text_input(text).placeholder(hint).small().w_fill().response())
}

/// A theme in small, as in the app: the sidebar, a message, a button in its accent, a terminal.
fn thumb(ui: &mut Ui<'_>, of: [&Palette; 2]) {
    let c = |p: &Palette| (p.bg, p.side, p.fg, p.raised, p.accent, [p.screen.bg, p.screen.ansi[4], p.screen.fg]);
    let sides = [c(of[1]), c(of[0])];
    ui.canvas(64, 40).rounded(5).paint(move |p| {
        for (i, (bg, side, fg, raised, accent, term)) in sides.into_iter().enumerate() {
            // The dark one whole, then the right half of the light one over it.
            let from = 32.0 * i as f32;
            let mut bar = |x: f32, y: f32, w: f32, h: f32, color: Color| {
                let left = x.max(from);
                if x + w > left {
                    p.rect(Rect::new(left, y, x + w - left, h), color);
                }
            };
            bar(0.0, 0.0, 64.0, 40.0, bg);
            bar(0.0, 0.0, 16.0, 40.0, side);
            bar(3.0, 5.0, 9.0, 2.5, fg.alpha(0.55));
            bar(3.0, 10.0, 7.0, 2.5, fg.alpha(0.35));
            bar(21.0, 5.0, 26.0, 7.0, raised);
            bar(24.0, 7.5, 18.0, 2.0, fg.alpha(0.7));
            bar(46.0, 16.0, 13.0, 6.0, accent);
            bar(21.0, 27.0, 38.0, 9.0, term[0]);
            bar(24.0, 30.5, 12.0, 2.0, term[1]);
            bar(38.0, 30.5, 9.0, 2.0, term[2].alpha(0.7));
        }
    });
}

/// What saves an agent's settings: all of them, with `patch` in place of what it has.
pub fn agent(panel: &str, m: &Member, patch: Value) -> Value {
    let some = |s: &String| if s.is_empty() { Value::Null } else { json!(s) };
    let map = |v: &Value| if v.is_object() { v.clone() } else { json!({}) };
    let mut all = json!({
        "t": "ws_agent_settings", "panel": panel, "member": m.id, "alias": m.alias, "model": some(&m.model), "effort": some(&m.effort),
        "prompt": m.prompt, "mode": if m.mode.is_empty() { "edits" } else { &m.mode },
        "guides": map(&m.guides), "mcp": map(&m.mcp), "skills": map(&m.skills), "rule_picks": map(&m.rule_picks)
    });
    for (k, v) in patch.as_object().into_iter().flatten() {
        all[k] = v.clone();
    }
    all
}

/// What saves a chat's settings, in the same way.
fn chat(panel: &str, now: &Value, title: &str, patch: Value) -> Value {
    let mut all = if now.is_object() { now.clone() } else { json!({ "rules": "" }) };
    all["name"] = json!(title);
    for (k, v) in patch.as_object().into_iter().flatten() {
        all[k] = v.clone();
    }
    json!({ "t": "ws_settings", "panel": panel, "settings": all })
}

fn project(p: &Project, prompt: &str) -> Value {
    let list = |k: &str| if p.raw[k].is_array() { p.raw[k].clone() } else { json!([]) };
    json!({ "t": "session_settings", "session": p.id, "cwd": p.cwd, "defaults": {}, "mcp": list("mcp"), "skills": list("skills"), "rules": list("rules"), "prompt": prompt })
}

impl Window {
    pub fn open_settings(&mut self, ui: &mut Ui<'_>, page: Page) {
        self.set.page = page;
        self.set.restart = false;
        self.set.spell = None;
        self.send(json!({ "t": "accounts_list" }));
        self.send(json!({ "t": "daemon_info" }));
        self.ask_extras(None);
        ui.open_dialog("settings");
    }

    #[cfg(test)]
    pub fn page(&mut self, name: &str) {
        self.set.page = pages().iter().find(|p| p.1 == name).unwrap().0;
    }

    pub fn open_chat_settings(&mut self, panel: &str, of: Of) {
        self.open(panel);
        self.set.chat = Some((panel.into(), of));
        self.set.member = None;
        self.set.join = None;
        self.set.extras.open = None;
        let session = self.project_of(panel).map(|p| p.id.clone());
        self.ask_extras(session.as_deref());
        self.send(json!({ "t": "accounts_list" }));
        for kind in ["claude", "codex"] {
            self.send(json!({ "t": "models_list", "kind": kind }));
        }
    }

    /// The app's settings, over everything.
    pub fn settings(&mut self, ui: &mut Ui<'_>) {
        let l = look(ui);
        let page = self.set.page;
        ui.dialog("settings").pane(860.0, 620.0).children(|ui| {
            ui.row().fill().items_stretch().children(|ui| {
                ui.column().w(190).h_fill().px(10).py(22).gap(2).children(|ui| {
                    ui.row().px(10).pb(12).children(|ui| drop(ui.text(tr!("設定")).text_size(15).font_bold()));
                    // Other computers are reached from the window, not from a page.
                    for (p, name, icon) in pages().into_iter().filter(|p| !crate::sys::WEB || p.0 != Page::Remote) {
                        ui.key(name, |ui| {
                            let (on, th) = (p == page, ui.theme());
                            let ink = if on { th.foreground } else { l.dim };
                            let row = ui.row().w_fill().h(33).px(10).gap(10).items_center().rounded(8).when(on, |r| r.bg(l.sel)).hover(|s| s.bg(l.lit(if on { 1.0 } else { 0.5 })));
                            let (_, r) = row.children_with_response(|ui| {
                                ui.icon(icon).size(15).text_color(ink);
                                ui.text(name).text_size(13.5).text_color(ink);
                            });
                            if r.clicked() {
                                self.set.page = p;
                                self.set.spell = None;
                            }
                        });
                    }
                });
                ui.column().w(1).h_fill().bg(l.line).children(|_| {});
                ui.column().fill().children(|ui| {
                    ui.row().w_fill().pl(30).pr(18).pt(18).pb(8).items_center().children(|ui| {
                        ui.text(pages().iter().find(|p| p.0 == page).map_or("", |p| p.1)).text_size(17).font_bold();
                        ui.spacer();
                        if tool(ui, icons::CLOSE, tr!("關閉設定"), false).clicked() {
                            ui.close_dialog("settings");
                        }
                    });
                    ui.key(page as u8, |ui| {
                        ui.scroll().fill().pl(30).pr(30).pb(26).gap(22).children(|ui| match page {
                            Page::General => self.general(ui, l),
                            Page::Agents => self.agent_tools(ui, l),
                            Page::Accounts => self.accounts(ui, l),
                            Page::Spells => self.spells(ui, l),
                            Page::Storage => self.storage(ui, l),
                            Page::Keys => keys(ui, l),
                            Page::About => self.about(ui, l),
                            Page::Extras => self.resources(ui, l),
                            Page::Remote => self.hosts(ui, l),
                        });
                    });
                });
            });
        });
    }

    fn general(&mut self, ui: &mut Ui<'_>, l: Look) {
        ui.column().w_fill().gap(7).children(|ui| {
            label(ui, tr!("語言"));
            let mut lang = self.prefs.lang.clone();
            let own = crate::i18n::all().find(|x| x.0 == crate::i18n::system()).map_or("", |x| x.1);
            let of: Vec<_> = std::iter::once((String::new(), tr!("跟隨系統（{}）", own))).chain(crate::i18n::all().map(|(c, n)| (c.to_string(), n.to_string()))).collect();
            if ui.select(&mut lang, &of).aria_label(tr!("語言")).w(240).changed() {
                self.prefs.lang = lang.clone();
                // As the theme: not undone by the daemon's last word.
                self.model.lang = None;
                self.acts.push(Act::Send(json!({ "t": "set_lang", "lang": if lang.is_empty() { Value::Null } else { json!(lang) } })));
                ui.request_repaint();
            }
            hint(ui, l, tr!("換了馬上生效。聊天裡已經有的系統訊息不會變，agent 照你打的語言回答。"));
        });
        ui.column().w_fill().gap(7).children(|ui| {
            label(ui, tr!("配色"));
            self.theme_pick(ui, l);
        });
        ui.column().w_fill().gap(7).children(|ui| {
            label(ui, tr!("終端機"));
            let was = self.prefs.term_dark;
            ui.segmented(&mut self.prefs.term_dark).aria_label(tr!("終端機")).children(|g| {
                g.item(false, tr!("跟著配色"));
                g.item(true, tr!("一律深色"));
            });
            hint(ui, l, if ui.theme().is_dark() { tr!("現在是深色配色，兩個選項看起來一樣。") } else if was { tr!("介面是淺色時，終端機改用搭配的深色配色（背景和 16 色一起換）。") } else { tr!("終端機用這套配色自己的底色和 16 色。") });
        });
        ui.column().w_fill().gap(7).children(|ui| {
            label(ui, tr!("縮放"));
            let now = self.prefs.zoom;
            let to = stepper(ui, &format!("{:.0}%", now * 100.0), now > LEVELS[0], now < LEVELS[10], now != 1.0);
            self.prefs.zoom = to.map_or(now, |t| if t == 0 { 1.0 } else { step(now, t > 0) });
            hint(ui, l, if cfg!(target_os = "macos") { tr!("整個 app 一起放大縮小。也可以按 ⌘ + = / - / 0。") } else { tr!("整個 app 一起放大縮小。也可以按 Ctrl + = / - / 0。") });
        });
        let was = (self.prefs.font.clone(), self.prefs.mono.clone());
        // A page can't tell which fonts there are here.
        if !crate::sys::WEB {
            font_pick(ui, l, tr!("介面字型"), tr!("選單、按鈕、對話。沒有的字（例如中文）會用預設的補上。只記在這台電腦。"), tr!("Recursion 讓 agent 一起工作 · 0123456789"), &SANS, false, &mut self.prefs.font, &mut self.set.own_font[0]);
            font_pick(ui, l, tr!("等寬字型"), tr!("程式碼、路徑和終端機。只記在這台電腦。"), "const x = 42; // 中文 0Oo1lI", &MONO, true, &mut self.prefs.mono, &mut self.set.own_font[1]);
        }
        if was != (self.prefs.font.clone(), self.prefs.mono.clone()) {
            ui.set_fonts(crate::look::fonts(self.prefs.font.trim(), self.prefs.mono.trim()));
        }
        ui.column().w_fill().gap(7).children(|ui| {
            label(ui, tr!("終端機字級"));
            let (now, all) = (self.prefs.term_px, crate::term::SIZES);
            match stepper(ui, &format!("{now}px"), now > *all.start(), now < *all.end(), now != crate::term::SIZE) {
                Some(0) => self.prefs.term_px = crate::term::SIZE,
                Some(by) => self.prefs.term_px = now.saturating_add_signed(by),
                None => {}
            }
            hint(ui, l, tr!("只改終端機的字，跟縮放分開。只記在這台電腦。"));
        });
    }

    fn theme_pick(&mut self, ui: &mut Ui<'_>, l: Look) {
        let choice = chosen(Some(&self.prefs.theme)).to_string();
        let family = FAMILIES.iter().find(|f| f.id == choice);
        let shown = crate::look::pair(&choice)[ui.theme().is_dark() as usize];
        let edge = l.line_strong;
        let two = |ui: &mut Ui<'_>, name: &str, sub: &str| {
            ui.column().w_fill().children(|ui| {
                ui.text(name).text_size(13).font_medium().truncate();
                if !sub.is_empty() {
                    ui.text(sub).text_size(11.5).text_color(l.dim).truncate();
                }
            });
        };
        let (_, r) = ui.row().w(380).h(54).px(10).gap(10).items_center().rounded(9).border(1, edge).hover(|s| s.bg(l.lit(0.4))).children_with_response(|ui| {
            thumb(ui, crate::look::pair(&choice));
            match family {
                Some(f) => two(ui, f.name, &tr!("跟隨系統 · 現在是 {}", shown.name)),
                None => two(ui, shown.name, if shown.dark { tr!("深色，不跟系統") } else { tr!("淺色，不跟系統") }),
            }
            ui.icon(icons::DROPDOWN).size(14).text_color(l.dim);
        });
        let mut th = ui.theme();
        th.spacing = 3.0;
        let mut picked = None;
        ui.with_theme(th, |ui| {
            ui.popover(&r).w(340).children(|ui| {
                ui.scroll().w_fill().max_h(420).gap(1).children(|ui| {
                    let mut one = |ui: &mut Ui<'_>, id: &'static str, name: &str, sub: &str| {
                        ui.key(id, |ui| {
                            let on = id == choice;
                            let row = ui.row().w_fill().h(50).px(8).gap(12).items_center().rounded(7).when(on, |r| r.bg(l.sel)).hover(|s| s.bg(l.lit(if on { 1.0 } else { 0.6 })));
                            let (_, r) = row.children_with_response(|ui| {
                                thumb(ui, crate::look::pair(id));
                                two(ui, name, sub);
                                if on {
                                    ui.icon(icons::CHECK).size(14);
                                }
                            });
                            if r.clicked() {
                                picked = Some(id);
                            }
                        });
                    };
                    let head = |ui: &mut Ui<'_>, text: &str| ui.row().px(8).pt(8).pb(4).children(|ui| drop(ui.text(text).text_size(11).font_semibold().text_color(l.dim)));
                    head(ui, tr!("跟隨系統"));
                    FAMILIES.iter().for_each(|f| one(ui, f.id, f.name, f.sub));
                    head(ui, tr!("深色"));
                    THEMES.iter().filter(|t| t.dark).for_each(|t| one(ui, t.id, t.name, ""));
                    head(ui, tr!("淺色"));
                    THEMES.iter().filter(|t| !t.dark).for_each(|t| one(ui, t.id, t.name, ""));
                });
                if picked.is_some() {
                    ui.close_popover();
                }
            });
        });
        if let Some(id) = picked {
            self.prefs.theme = id.into();
            // Kept until the daemon says what it has, or its last word would undo it.
            self.model.theme = None;
            self.acts.push(Act::Send(json!({ "t": "set_theme", "theme": if id == "fam:default" { Value::Null } else { json!(id) } })));
        }
        let name = |id| palette(id).map_or("", |p| p.name);
        match family {
            Some(f) => hint(ui, l, &tr!("系統深色時用 {}，淺色時用 {}。換了馬上生效。", name(f.dark), name(f.light))),
            None => hint(ui, l, tr!("不管系統怎麼設，一直用這個。換了馬上生效。")),
        }
    }

    fn agent_tools(&mut self, ui: &mut Ui<'_>, l: Look) {
        hint(ui, l, tr!("Recursion 幫各家 agent 開的工具，除了另外註明的，預設全開；改了之後，agent 下次啟動才生效。"));
        let tools_there: [(&str, &[(&str, &str, &str)]); 3] = [
            ("Codex", &[("codex.update_plan", "update_plan", tr!("Codex 的計畫：工作時在聊天裡顯示待辦清單")), ("codex.reasoning", "reasoning summary", tr!("Codex 的思考摘要：工作時在聊天裡顯示一行（只給你看，不給 agent）")), (FRESH, "fresh conversation", tr!("Codex 對話變長時（約 11 萬 token），做完手上的事就寫摘要、換一個新對話，比較省用量；手動壓縮也一樣。整理約要 1～2 分鐘，聊天記錄不變。預設關閉，換了馬上生效"))]),
            ("Claude · Gemini · ACP", &[("recursion.todo_update", "todo_update", tr!("Recursion 提供的待辦工具，給沒有內建計畫的 agent 用"))]),
            ("Claude", &[("claude.thinking", "thinking", tr!("Claude 的思考摘要：工作時在聊天裡顯示一行（只給你看，不給 agent）"))]),
        ];
        for (kind, tools) in tools_there {
            ui.column().w_fill().gap(6).children(|ui| {
                label(ui, kind);
                for (id, name, what) in tools {
                    ui.key(id, |ui| {
                        ui.row().w_fill().py(6).gap(12).items_center().children(|ui| {
                            ui.column().w_fill().gap(2).children(|ui| {
                                ui.text(name).mono().text_size(13);
                                hint(ui, l, what);
                            });
                            // (This one is off unless listed, the others on.)
                            let listed = self.model.tools_off.iter().any(|x| x == id);
                            let on = listed == (*id == FRESH);
                            if flick(ui, on, name) {
                                let mut off = self.model.tools_off.clone();
                                off.retain(|x| x != id);
                                if !listed {
                                    off.push(id.to_string());
                                }
                                self.acts.push(Act::Send(json!({ "t": "set_tools_off", "off": off })));
                            }
                        });
                    });
                }
            });
        }
    }

    fn accounts(&mut self, ui: &mut Ui<'_>, l: Look) {
        hint(ui, l, tr!("每個 agent 用加入時選的帳號。登入會開一個終端，跑那家 CLI 自己的登入。"));
        let Some(all) = &self.model.accounts else {
            ui.spinner();
            return;
        };
        let mut acts = vec![];
        // A Claude token asked for: a new account's, or this one's.
        let mut token = None;
        for (kind, name) in [("claude", "Claude"), ("codex", "Codex"), ("acp", tr!("本機模型"))] {
            let of: Vec<_> = all.iter().filter(|a| a.kind == kind).collect();
            if of.is_empty() && kind == "acp" {
                continue;
            }
            ui.column().w_fill().gap(6).children(|ui| {
                ui.text(name).text_size(12).font_semibold().text_color(l.dim);
                for a in of {
                    ui.key(&a.id, |ui| {
                        ui.row().w_fill().px(12).py(10).gap(10).items_center().rounded(10).border(1, l.line).children(|ui| {
                            let stale = a.logged_in && a.expired.is_some();
                            dot(ui, 8.0, if stale { l.warn } else if a.logged_in { l.ok } else { l.dim2 });
                            ui.column().w_fill().gap(4).children(|ui| {
                                let own = [&a.name, &a.email, &a.url].into_iter().find(|s| !s.is_empty()).map_or(tr!("新帳號"), |s| s.as_str());
                                ui.row().w_fill().gap(8).items_center().children(|ui| {
                                    ui.text(own).text_size(13.5).font_semibold().truncate();
                                    let state = if stale && a.token.is_some() { tr!("token 失效了，請更換") } else if stale { tr!("需要重新登入") } else if a.logged_in { "" } else { tr!("還沒登入") };
                                    ui.text(state).text_size(12).text_color(l.warn);
                                });
                                let more: Vec<&str> = [a.email.as_str(), a.plan.as_str(), a.error.as_str()].into_iter().filter(|s| !s.is_empty() && *s != own).collect();
                                if !more.is_empty() {
                                    ui.text(more.join(" · ")).text_size(12).text_color(l.dim).truncate();
                                }
                                ui.row().gap(16).items_center().children(|ui| {
                                    for (k, name) in [("five_hour", tr!("5 小時")), ("seven_day", tr!("7 天"))] {
                                        if let Some(v) = a.usage.get(k).map(|v| v.clamp(0.0, 1.0)) {
                                            ui.row().gap(6).items_center().children(|ui| {
                                                ui.text(name).text_size(11).text_color(l.dim);
                                                ui.row().w(70).h(4).rounded_full().bg(l.sel).children(|ui| ui.column().w(70.0 * v).h(4).rounded_full().bg(if v > 0.9 { l.err } else if v > 0.7 { l.warn } else { l.ok }).children(|_| {}));
                                                ui.text(format_args!("{:.0}%", v * 100.0)).text_size(11).text_color(l.dim);
                                            });
                                        }
                                    }
                                    // Only its agents tell, as they work: how old it is matters.
                                    if a.token.is_some() && a.usage_at > 0 {
                                        ui.text(ago(a.usage_at)).text_size(11).text_color(l.dim);
                                    }
                                });
                            });
                            if kind == "acp" {
                                return;
                            }
                            if a.token.is_some() {
                                if small(ui, tr!("更換 token"), true) {
                                    token = Some(Some(a.id.clone()));
                                }
                            } else if small(ui, if a.logged_in { tr!("重新登入") } else { tr!("登入") }, true) {
                                acts.push(Act::Send(json!({ "t": "account_login", "account": a.id })));
                            }
                            // The CLI's own login is its own, and stays.
                            let text = if a.id.ends_with("-default") { tr!("只從這裡拿掉，CLI 自己的登入還在。") } else if a.token.is_some() { tr!("存著的 token 會一起刪掉。它在 Claude 那邊還有效，要作廢請到 claude.ai/settings/claude-code 撤銷。") } else { tr!("這個帳號的登入會一起刪掉。") };
                            if tool(ui, icons::CLOSE, tr!("移除帳號"), false).clicked() {
                                acts.push(Act::Sure { title: tr!("移除帳號「{own}」？", own = [&a.name, &a.email].into_iter().find(|s| !s.is_empty()).map_or(tr!("新帳號"), |s| s.as_str())), text: text.into(), yes: tr!("移除").into(), then: json!({ "t": "account_remove", "account": a.id }) });
                            }
                        });
                    });
                }
                ui.row().gap(6).children(|ui| {
                    if kind != "acp" && ui.button(tr!("新增 {name} 帳號")).icon(icons::ADD).ghost().small().clicked() {
                        acts.push(Act::Send(json!({ "t": "account_create", "kind": kind })));
                    }
                    if kind == "claude" && ui.button(tr!("輸入 token")).icon(icons::ADD).ghost().small().clicked() {
                        token = Some(None);
                    }
                });
            });
        }
        self.acts.extend(acts);
        if let Some(of) = token {
            self.enter_token(ui, of);
        }
        if ui.button(tr!("重新讀取用量")).icon(icons::RELOAD).ghost().small().clicked() {
            self.acts.push(Act::Send(json!({ "t": "accounts_refresh" })));
        }
    }

    /// All the spells sent, those not read here as they came.
    fn save_spells(&mut self, all: Vec<Value>) {
        self.acts.push(Act::Send(json!({ "t": "set_spells", "spells": all })));
    }

    fn spells(&mut self, ui: &mut Ui<'_>, l: Look) {
        hint(ui, l, tr!("所有 chat 共用。在輸入框的選單點一個，它的提示詞會接在你的訊息後面交給 agent。"));
        let mut raw = self.model.raw_spells.clone();
        let read: Vec<Spell> = raw.iter().map(|v| serde_json::from_value(v.clone()).unwrap_or_default()).collect();
        ui.column().w_fill().gap(6).children(|ui| {
            for (i, s) in read.iter().enumerate().filter(|(_, s)| !s.retired()) {
                if self.set.spell.as_ref().is_some_and(|w| w.at == Some(i)) {
                    self.write_spell(ui, l, &read);
                    continue;
                }
                ui.key((i, &s.name), |ui| {
                    ui.row().w_fill().h(42).pr(12).gap(8).items_center().rounded(9).border(1, l.line).children(|ui| {
                        let (_, r) = ui.row().fill().px(12).gap(10).items_center().rounded(9).hover(|x| x.bg(l.lit(0.4))).children_with_response(|ui| {
                            let ink = if s.hidden { l.dim } else { ui.theme().foreground };
                            ui.text(format_args!("/{}", s.name)).text_size(13).font_semibold().text_color(ink);
                            ui.text(s.what().lines().next().unwrap_or_default()).text_size(12).text_color(l.dim).truncate().w_fill();
                            if !s.action.is_empty() {
                                ui.text(tr!("內建")).text_size(11).text_color(l.dim);
                            }
                        });
                        if flick(ui, !s.hidden, &tr!("在選單顯示 /{}", s.name)) {
                            raw[i]["hidden"] = json!(!s.hidden);
                            self.save_spells(raw.clone());
                        }
                        if r.clicked() {
                            self.set.spell = Some(Writing { at: Some(i), builtin: !s.action.is_empty(), name: s.name.clone(), desc: s.description.clone(), prompt: s.prompt.clone() });
                        }
                    });
                });
            }
            match &self.set.spell {
                Some(w) if w.at.is_none() => self.write_spell(ui, l, &read),
                _ => {
                    if ui.button(tr!("新增咒語")).icon(icons::ADD).ghost().small().clicked() {
                        self.set.spell = Some(Writing::default());
                    }
                }
            }
        });
    }

    fn write_spell(&mut self, ui: &mut Ui<'_>, l: Look, all: &[Spell]) {
        let Some(w) = &mut self.set.spell else { return };
        let (mut done, mut save, mut gone) = (false, false, false);
        ui.column().w_fill().p(14).gap(8).rounded(10).border(1, l.line_strong).children(|ui| {
            label(ui, tr!("名稱（也是 / 指令，不能有空白）"));
            ui.text_input(&mut w.name).w_fill().autofocus();
            let name = w.name.trim().trim_start_matches('/').to_lowercase();
            let twin = all.iter().enumerate().any(|(i, s)| Some(i) != w.at && s.name.to_lowercase() == name);
            let bad = if name.contains(char::is_whitespace) { tr!("要有名稱，不能有空白") } else if twin { tr!("已經有同名的咒語") } else { "" };
            if !bad.is_empty() {
                ui.text(bad).text_size(12).text_color(l.err);
            }
            label(ui, tr!("一句說明（列表上顯示這個）"));
            ui.text_input(&mut w.desc).w_fill();
            if !w.builtin {
                label(ui, tr!("提示詞"));
                ui.text_input(&mut w.prompt).multiline(5).max_rows(14).w_fill();
            }
            ui.row().w_fill().gap(8).children(|ui| {
                if w.at.is_some() && !w.builtin {
                    gone = ui.button(tr!("刪除這個咒語")).ghost().small().clicked();
                }
                ui.spacer();
                done = ui.button(tr!("取消")).ghost().small().clicked();
                let ready = bad.is_empty() && !name.is_empty() && (w.builtin || !w.prompt.trim().is_empty());
                save = ui.button(tr!("儲存")).primary().small().disabled(!ready).clicked();
            });
        });
        if !(done || save || gone) {
            return;
        }
        let w = self.set.spell.take().unwrap_or_default();
        let mut raw = self.model.raw_spells.clone();
        if gone {
            let mut rest = raw;
            rest.remove(w.at.unwrap_or_default());
            self.acts.push(Act::Sure { title: tr!("刪除咒語「{}」？", w.name.trim()), text: tr!("用過它的訊息不受影響。").into(), yes: tr!("刪除").into(), then: json!({ "t": "set_spells", "spells": rest }) });
        } else if save {
            let at = w.at.unwrap_or_else(|| {
                raw.push(json!({ "id": format!("{:x}", crate::look::now()) }));
                raw.len() - 1
            });
            raw[at]["name"] = json!(w.name.trim().trim_start_matches('/'));
            raw[at]["desc"] = if w.desc.trim().is_empty() { Value::Null } else { json!(w.desc.trim()) };
            raw[at]["prompt"] = json!(w.prompt.trim());
            self.save_spells(raw);
        }
    }

    fn about(&mut self, ui: &mut Ui<'_>, l: Look) {
        let Some(i) = &self.model.info else {
            // With no daemon to say of itself, an update may be the way out.
            if self.far.is_none() {
                self.release_box(ui);
            }
            return;
        };
        let rows = [
            (tr!("視窗"), crate::update::RELEASE.to_string()),
            (tr!("背景服務"), tr!("{}（協定 {}）", i.version, i.protocol)),
            ("", tr!("執行中，pid {}，{}啟動", i.pid, ago(i.started))),
            (tr!("資料資料夾"), i.home.clone()),
            (tr!("執行檔"), if i.exe.is_empty() { "—".into() } else { i.exe.clone() }),
        ];
        ui.column().w_fill().gap(12).children(|ui| {
            for (n, (k, v)) in rows.iter().enumerate() {
                ui.key(n, |ui| {
                    ui.row().w_fill().items_start().children(|ui| {
                        ui.row().w(110).children(|ui| drop(ui.text(k).text_size(13).text_color(l.dim)));
                        ui.text(v).mono().text_size(12).selectable().w_fill();
                    });
                });
            }
        });
        // Another computer's Recursion is updated there, and this program from its own window.
        if self.far.is_none() {
            self.release_box(ui);
        }
        self.voice_box(ui, l);
        ui.row().w_fill().px(16).py(14).gap(16).items_center().rounded(10).border(1, l.line).children(|ui| {
            ui.column().w_fill().gap(4).children(|ui| {
                ui.text(tr!("重啟背景服務")).text_size(13).font_semibold();
                hint(ui, l, tr!("版面和對話都會保留，但正在回覆的 agent 會中斷。"));
            });
            if !self.set.restart {
                self.set.restart = small(ui, tr!("重啟"), true);
            } else if ui.button(tr!("確定重啟？")).danger().small().clicked() {
                self.set.restart = false;
                self.acts.push(Act::Send(json!({ "t": "daemon_restart" })));
                ui.close_dialog("settings");
            }
        });
    }

    /// A chat's own settings, where its messages were.
    pub fn chat_settings(&mut self, ui: &mut Ui<'_>, panel: &str, of: Of) {
        let l = look(ui);
        ui.key((panel, of as u8), |ui| {
            ui.scroll().fill().px(16).pt(48).pb(40).gap(14).items_center().children(|ui| {
                ui.row().gap(2).children(|ui| {
                    for (o, name) in [(Of::Chat, tr!("這個聊天")), (Of::Agents, "Agents"), (Of::Project, tr!("one§專案")), (Of::Extras, tr!("擴充"))] {
                        ui.key(name, |ui| {
                            let on = o == of;
                            let ink = if on { ui.theme().foreground } else { l.dim };
                            let (_, r) = ui.row().h(30).px(12).items_center().rounded(8).when(on, |r| r.bg(l.lit(0.6))).hover(|s| s.bg(l.lit(0.6))).children_with_response(|ui| drop(ui.text(name).text_size(13.5).text_color(ink)));
                            if r.clicked() {
                                self.set.chat = Some((panel.into(), o));
                                self.set.extras.open = None;
                            }
                        });
                    }
                });
                ui.column().w_fill().max_w(460).gap(14).children(|ui| match of {
                    Of::Chat => self.of_chat(ui, panel, l),
                    Of::Agents => self.of_agents(ui, panel, l),
                    Of::Project => self.of_project(ui, panel, l),
                    Of::Extras => self.of_extras(ui, panel, l),
                });
            });
        });
    }

    /// Words of a few lines under their name, in a card.
    #[allow(clippy::too_many_arguments)]
    fn rules(&mut self, ui: &mut Ui<'_>, l: Look, deep: bool, key: &str, name: &str, hint: &str, now: &str, send: impl Fn(&str) -> Option<Value>) {
        ui.column().w_fill().pl(if deep { 38 } else { 14 }).pr(14).py(12).gap(8).children(|ui| {
            ui.row().gap(10).items_center().children(|ui| {
                ui.row().w(20).center().children(mark(icons::NOTE, l));
                ui.text(name).text_size(14);
            });
            self.set.fields.show(ui, &mut self.acts, key, now, send, |ui, text| ui.row().w_fill().pl(30).children(|ui| ui.text_input(text).placeholder(hint).multiline(4).max_rows(16).w_fill().unframed().response()));
        });
    }

    fn of_chat(&mut self, ui: &mut Ui<'_>, panel: &str, l: Look) {
        let now = self.model.chats[panel].settings.clone();
        let title = self.title_of(panel).to_string();
        card(ui, l, |ui| {
            row(ui, l, false, mark(icons::CHAT, l), tr!("名字"), |ui| {
                let send = |v: &str| (!v.is_empty()).then(|| chat(panel, &now, v, json!({})));
                self.set.fields.show(ui, &mut self.acts, &format!("{panel}/name"), &title, send, name_input(tr!("群聊")));
            });
            rule(ui, l);
            let limit = now["usage_limit"].as_u64();
            let r = row(ui, l, false, mark(icons::USAGE, l), tr!("用量上限"), |ui| value(ui, l, &limit.map_or(tr!("不設上限").into(), |n| format!("{n}%")), false));
            let of = [("", tr!("不設上限"), ""), ("50", "50%", ""), ("70", "70%", ""), ("80", "80%", ""), ("90", "90%", "")];
            if let Some(v) = choose(ui, &r, &limit.map_or(String::new(), |n| n.to_string()), of) {
                self.acts.push(Act::Send(chat(panel, &now, &title, json!({ "usage_limit": v.parse::<u64>().ok() }))));
            }
            rule(ui, l);
            let rules = now["rules"].as_str().unwrap_or_default().to_string();
            self.rules(ui, l, false, &format!("{panel}/rules"), tr!("群聊規則"), tr!("例如：一律用繁體中文回答；回答簡短；改程式之前先問我"), &rules, |v| Some(chat(panel, &now, &title, json!({ "rules": v }))));
        });
    }

    fn of_agents(&mut self, ui: &mut Ui<'_>, panel: &str, l: Look) {
        let members = self.model.chats[panel].members.clone();
        card(ui, l, |ui| {
            for m in &members {
                ui.key(&m.id, |ui| {
                    let open = self.set.member.as_ref() == Some(&m.id);
                    let model = self.model_name(m);
                    let r = row(ui, l, false, |ui| avatar(ui, &m.kind, 20), &format!("@{}", m.alias), |ui| value(ui, l, &format!("{model}{}", if m.muted { tr!(" · 靜音") } else { "" }), open));
                    if r.clicked() {
                        self.set.member = if open { None } else { Some(m.id.clone()) };
                        self.set.join = None;
                        self.set.leaving = false;
                        self.set.extras.open = None;
                    }
                    rule(ui, l);
                    if open {
                        self.of_agent(ui, panel, m, l);
                        rule(ui, l);
                    }
                });
            }
            let open = self.set.join.is_some();
            if row(ui, l, false, mark(icons::ADD, l), tr!("加入 agent"), |ui| value(ui, l, "", open)).clicked() {
                self.set.member = None;
                self.set.join = None;
                if !open {
                    self.begin_join(panel);
                }
            }
            if self.set.join.is_some() {
                rule(ui, l);
                ui.key("join", |ui| self.join(ui, l, panel));
            }
        });
    }

    pub fn model_name(&self, m: &Member) -> String {
        let of = self.model.offers.get(&m.kind).and_then(|o| o.iter().find(|x| x.value == m.model));
        match of {
            Some(o) => o.label.clone(),
            None if m.model.is_empty() => tr!("預設模型").into(),
            None => m.model.clone(),
        }
    }

    fn of_agent(&mut self, ui: &mut Ui<'_>, panel: &str, m: &Member, l: Look) {
        let save = |patch: Value| Act::Send(agent(panel, m, patch));
        row(ui, l, true, mark(icons::USER, l), tr!("別名"), |ui| {
            let send = |v: &str| Some(v.trim_start_matches('@')).filter(|v| !v.is_empty()).map(|v| agent(panel, m, json!({ "alias": v })));
            self.set.fields.show(ui, &mut self.acts, &format!("{}/alias", m.id), &m.alias, send, name_input(""));
        });
        rule(ui, l);
        let offers = self.model.offers.get(&m.kind).cloned().unwrap_or_default();
        let r = row(ui, l, true, mark(icons::SKILL, l), tr!("模型"), |ui| value(ui, l, &self.model_name(m), true));
        // Asked for again when it opens: a model may have come out since.
        if r.clicked() {
            self.acts.push(Act::Send(json!({ "t": "models_list", "kind": m.kind })));
        }
        if let Some(v) = choose(ui, &r, &m.model, offers.iter().map(|o| (o.value.as_str(), o.label.as_str(), o.description.as_str()))) {
            let keeps = offers.iter().any(|o| o.value == v && o.efforts.contains(&m.effort));
            let mut patch = json!({ "model": if v.is_empty() { Value::Null } else { json!(v) } });
            if !keeps {
                patch["effort"] = Value::Null;
            }
            self.acts.push(save(patch));
        }
        if let Some(o) = offers.iter().find(|o| o.value == m.model && !o.efforts.is_empty()) {
            rule(ui, l);
            let own = [&m.effort, &m.running_effort, &o.default_effort].into_iter().find(|e| !e.is_empty()).cloned().unwrap_or_default();
            let r = row(ui, l, true, mark(icons::CLOCK, l), tr!("思考程度"), |ui| value(ui, l, if own.is_empty() { tr!("預設") } else { &own }, true));
            let of = std::iter::once(("", tr!("預設"), "")).chain(o.efforts.iter().map(|e| (e.as_str(), e.as_str(), "")));
            if let Some(v) = choose(ui, &r, &m.effort, of) {
                self.acts.push(save(json!({ "effort": if v.is_empty() { Value::Null } else { json!(v) } })));
            }
        }
        rule(ui, l);
        let all = modes();
        let mode = all.iter().find(|x| x.0 == m.mode).unwrap_or(&all[1]);
        let r = row(ui, l, true, mark(mode_icon(mode.0), l), tr!("權限"), |ui| {
            if mode.0 == "auto" {
                ui.icon(icons::WARN).size(13).text_color(l.warn);
            }
            value(ui, l, mode.1, true);
        });
        if let Some(v) = choose(ui, &r, mode.0, modes()) {
            self.acts.push(save(json!({ "mode": v })));
        }
        rule(ui, l);
        row(ui, l, true, mark(if m.muted { icons::MUTED } else { icons::UNMUTED }, l), tr!("靜音"), |ui| {
            if flick(ui, m.muted, tr!("靜音")) {
                self.acts.push(Act::Send(json!({ "t": "ws_mute", "panel": panel, "member": m.id, "on": !m.muted })));
            }
        });
        rule(ui, l);
        let own = json!({ "skills": m.skills, "mcp": m.mcp, "guides": m.guides, "rule_picks": m.rule_picks });
        let above = self.model.chats[panel].settings.clone();
        let base = |w: &Window, k: Kind| layered(&w.of_project_on(panel, k), &above[k.field()]);
        self.extras(ui, l, true, panel, &own, base, |k, id| if above[k.field()][id].is_boolean() { tr!("群聊") } else { tr!("one§專案") }, |k, own| save(json!({ k.field(): own })));
        rule(ui, l);
        self.rules(ui, l, true, &format!("{}/prompt", m.id), tr!("Agent 規則"), tr!("只給它的規則，例如：你負責寫測試，不改正式程式碼"), &m.prompt, |v| Some(agent(panel, m, json!({ "prompt": v }))));
        rule(ui, l);
        let leaving = self.set.leaving;
        if row(ui, l, true, mark(icons::CLOSE, l), &tr!("移除 @{}", m.alias), |ui| value(ui, l, "", leaving)).clicked() {
            self.set.leaving = !leaving;
        }
        if leaving {
            ui.row().w_fill().pl(68).pr(14).pb(10).gap(8).items_center().children(|ui| {
                hint(ui, l, &tr!("要把 @{} 移出這個群聊嗎？它說過的話會留著，正在做的事會停下。", m.alias));
                if ui.button(tr!("取消")).ghost().small().clicked() {
                    self.set.leaving = false;
                }
                if ui.button(tr!("移除")).danger().small().clicked() {
                    self.set.leaving = false;
                    self.set.member = None;
                    self.acts.push(Act::Send(json!({ "t": "ws_remove_agent", "panel": panel, "member": m.id })));
                }
            });
        }
    }

    /// What its agents may use, on top of the project's.
    fn of_extras(&mut self, ui: &mut Ui<'_>, panel: &str, l: Look) {
        let now = self.model.chats[panel].settings.clone();
        let title = self.title_of(panel).to_string();
        card(ui, l, |ui| {
            self.extras(ui, l, false, panel, &now, |w, k| w.of_project_on(panel, k), |_, _| tr!("one§專案"), |k, own| Act::Send(chat(panel, &now, &title, json!({ k.field(): own }))));
        });
    }

    fn of_project(&mut self, ui: &mut Ui<'_>, panel: &str, l: Look) {
        let Some(p) = self.project_of(panel).cloned() else { return };
        card(ui, l, |ui| {
            row(ui, l, false, mark(icons::FOLDER, l), tr!("名稱"), |ui| {
                let send = |v: &str| (!v.is_empty()).then(|| json!({ "t": "session_rename", "session": p.id, "name": v }));
                self.set.fields.show(ui, &mut self.acts, &format!("{}/name", p.id), &p.name, send, name_input(""));
            });
            rule(ui, l);
            let home = std::env::home_dir().unwrap_or_default();
            let short = std::path::Path::new(&p.cwd).strip_prefix(&home).map_or(p.cwd.clone(), |rest| format!("~/{}", rest.display()));
            let r = row(ui, l, false, mark(icons::COPY, l), tr!("資料夾"), |ui| ui.row().max_w(280).children(|ui| drop(ui.text(&short).text_size(13.5).text_color(l.dim).truncate())));
            if r.clicked() {
                ui.copy_text(&p.cwd);
                self.acts.push(Act::Say(tr!("已複製路徑").into()));
            }
            rule(ui, l);
            let prompt = p.raw["prompt"].as_str().unwrap_or_default().to_string();
            self.rules(ui, l, false, &format!("{}/prompt", p.id), tr!("專案 prompt"), tr!("例如：這是 Rust 專案，測試用 cargo test；回答用中文；改動前先說明計畫。"), &prompt, |v| Some(project(&p, v)));
        });
        if !p.home {
            self.swarm(ui, &p, l);
        }
    }

    /// How a swarm's workers go.
    fn swarm(&mut self, ui: &mut Ui<'_>, p: &Project, l: Look) {
        let mut now = json!({ "workers": 3, "per_goal": 3, "quota_left": 10, "kinds": [] });
        for (k, v) in p.raw["limits"].as_object().into_iter().flatten() {
            now[k] = v.clone();
        }
        let send = |patch: Value| {
            let mut all = now.clone();
            for (k, v) in patch.as_object().into_iter().flatten() {
                all[k] = v.clone();
            }
            Act::Send(json!({ "t": "project_limits_set", "session": p.id, "limits": all }))
        };
        ui.column().w_fill().gap(8).children(|ui| {
            ui.text("Swarm").text_size(13).text_color(l.dim);
            card(ui, l, |ui| {
                let like = ("", tr!("跟帶頭的一樣"), tr!("worker 能做的事跟帶頭的 agent 一樣"));
                let own = now["worker_mode"].as_str().unwrap_or_default();
                let mode = modes().into_iter().find(|m| m.0 == own).unwrap_or(like);
                let r = row(ui, l, false, mark(mode_icon(mode.0), l), tr!("worker 權限"), |ui| value(ui, l, mode.1, true));
                if let Some(v) = choose(ui, &r, mode.0, std::iter::once(like).chain(modes())) {
                    self.acts.push(send(json!({ "worker_mode": if v.is_empty() { Value::Null } else { json!(v) } })));
                }
                rule(ui, l);
                let n = now["workers"].as_u64().unwrap_or(3).to_string();
                let r = row(ui, l, false, mark(icons::WORKFLOW, l), tr!("這個專案最多同時"), |ui| value(ui, l, &tr!("{n} 個"), false));
                if let Some(v) = choose(ui, &r, &n, ["1", "2", "3", "4", "5", "6", "8"].map(|n| (n, n, ""))).and_then(|v| v.parse::<u64>().ok()) {
                    self.acts.push(send(json!({ "workers": v, "per_goal": v })));
                }
            });
            hint(ui, l, tr!("用 /Swarm 點名一位 agent 帶頭時，它派出的 worker 照這裡跑。"));
        });
    }
}

/// The keys this window answers to.
fn keys(ui: &mut Ui<'_>, l: Look) {
    let all_keys: [(&str, &[(&[&str], &str)]); 3] = [
        (tr!("版面"), &[(&["Ctrl+Shift+B"], tr!("顯示或隱藏側欄")), (&["Ctrl+,"], tr!("設定")), (&["Ctrl+=", "Ctrl+-", "Ctrl+0"], tr!("放大、縮小、回到 100%"))]),
        (tr!("群聊"), &[(&["Enter"], tr!("送出")), (&["Shift+Enter"], tr!("換行")), (&["@"], tr!("指定要問哪個 agent（沒有 @ 就問全部）")), (&[tr!("反白一段字")], tr!("引用、針對那段開討論串、複製")), (&["R"], tr!("反白時：引用那段")), (&["Ctrl+F"], tr!("在這個聊天裡找"))]),
        (tr!("終端"), &[(&["Ctrl+Shift+C", "Ctrl+Shift+V"], tr!("複製、貼上")), (&["Shift+PageUp", "Shift+PageDown"], tr!("往前、往後翻一頁")), (&[tr!("Shift+拖曳")], tr!("程式接管滑鼠時，照樣選字"))]),
    ];
    for (group, rows) in all_keys {
        ui.column().w_fill().children(|ui| {
            ui.row().pb(6).children(|ui| drop(ui.text(group).text_size(13).font_semibold().text_color(l.dim)));
            for (keys, what) in rows {
                ui.key(what, |ui| {
                    ui.row().w_fill().h(34).items_center().children(|ui| {
                        ui.row().w(250).gap(6).children(|ui| keys.iter().for_each(|k| drop(ui.kbd(k))));
                        ui.text(what).text_size(13);
                    });
                    rule(ui, l);
                });
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_to_one_setting_sends_the_others_as_they_were() {
        let m: Member = serde_json::from_value(json!({ "id": "a", "alias": "claude", "kind": "claude", "model": "opus", "effort": "high", "mode": "auto", "prompt": "p", "mcp": { "x": false }, "skills": { "s": true } })).unwrap();
        let v = agent("p", &m, json!({ "mode": "ask" }));
        assert_eq!((&v["mode"], &v["model"], &v["effort"], &v["prompt"], &v["mcp"], &v["skills"], &v["guides"]), (&json!("ask"), &json!("opus"), &json!("high"), &json!("p"), &json!({ "x": false }), &json!({ "s": true }), &json!({})));
        let v = chat("p", &json!({ "name": "old", "rules": "r", "usage_limit": 80, "mcp": { "x": true } }), "new", json!({ "usage_limit": null }));
        assert_eq!(v["settings"], json!({ "name": "new", "rules": "r", "usage_limit": null, "mcp": { "x": true } }));
    }

    /// With a daemon of its own (JOIN: its home, PANEL: a chat of it with an agent): each kind of change is
    /// taken, and comes back as it was sent.
    #[test]
    #[ignore]
    fn saves() {
        let home = std::env::var("JOIN").unwrap();
        assert!(home.contains("scratch"), "never one in use");
        let panel = std::env::var("PANEL").unwrap();
        let p = panel.as_str();
        let mut h = cpui_test::Harness::new(Window::new(home.into(), true));
        let until = |h: &mut cpui_test::Harness<Window>, what: &str, f: &dyn Fn(&Window) -> bool| {
            for _ in 0..1500 {
                h.frame();
                if f(&h.app) {
                    return;
                }
                crate::sys::thread::sleep(crate::sys::time::Duration::from_millis(5));
            }
            panic!("{what}: {:?}", h.app.model.error);
        };
        until(&mut h, "projects", &|w| !w.model.projects.is_empty());
        h.app.open(p);
        until(&mut h, "chat", &|w| w.model.chats.contains_key(p));
        let now = h.app.model.chats[p].settings.clone();
        h.app.send(chat(p, &now, "改名", json!({ "rules": "短一點", "usage_limit": 80 })));
        until(&mut h, "chat settings", &|w| w.model.chats[p].settings["usage_limit"] == 80 && w.model.chats[p].settings["rules"] == "短一點" && w.title_of(p) == "改名");
        let m = h.app.model.chats[p].members[0].clone();
        h.app.send(agent(p, &m, json!({ "alias": "小克", "mode": "ask", "prompt": "寫測試", "model": "opus", "effort": "high" })));
        until(&mut h, "agent settings", &|w| {
            let m = &w.model.chats[p].members[0];
            (m.alias.as_str(), m.mode.as_str(), m.prompt.as_str(), m.model.as_str(), m.effort.as_str()) == ("小克", "ask", "寫測試", "opus", "high")
        });
        let of = h.app.project_of(p).unwrap().clone();
        h.app.send(project(&of, "專案的"));
        until(&mut h, "project prompt", &|w| w.project_of(p).unwrap().raw["prompt"] == "專案的");
        h.app.send(json!({ "t": "project_limits_set", "session": of.id, "limits": { "workers": 5, "per_goal": 5, "quota_left": 10, "kinds": [], "worker_mode": "ask" } }));
        until(&mut h, "limits", &|w| w.project_of(p).unwrap().raw["limits"]["workers"] == 5);
        // Its extras: a chat's and an agent's say, a server of ours, and what there is to copy in.
        let now = h.app.model.chats[p].settings.clone();
        h.app.send(chat(p, &now, "改名", json!({ "skills": { "x": true } })));
        until(&mut h, "a chat's extras", &|w| w.model.chats[p].settings["skills"]["x"] == true && w.model.chats[p].settings["usage_limit"] == 80);
        let m = h.app.model.chats[p].members[0].clone();
        h.app.send(agent(p, &m, json!({ "mcp": { "gh": false }, "rule_picks": { "r": true } })));
        until(&mut h, "an agent's extras", &|w| w.model.chats[p].members[0].mcp["gh"] == false && w.model.chats[p].members[0].rule_picks["r"] == true && w.model.chats[p].members[0].prompt == "寫測試");
        h.app.ask_extras(Some(&of.id));
        until(&mut h, "what there is", &|w| w.model.servers.is_some() && w.model.library.len() == 2 && w.model.guides.contains_key(&of.id));
        h.app.send(json!({ "t": "mcp_save", "name": "gh", "old": null, "server": { "command": "true", "args": ["a"], "env": { "KEY": "secret" } } }));
        until(&mut h, "a server", &|w| w.model.servers.as_ref().unwrap().get("gh").is_some_and(|s| s.what() == "true a" && s.env["KEY"].is_null() && s.env.as_object().unwrap().contains_key("KEY")));
        h.app.send(json!({ "t": "mcp_remove", "name": "gh" }));
        until(&mut h, "no server", &|w| w.model.servers.as_ref().unwrap().is_empty());
        h.app.send(json!({ "t": "set_tools_off", "off": ["claude.thinking"] }));
        until(&mut h, "tools", &|w| w.model.tools_off == ["claude.thinking"]);
        let mut raw = h.app.model.raw_spells.clone();
        raw.push(json!({ "id": "zz", "name": "Mine", "desc": "d", "prompt": "p", "hidden": true }));
        h.app.send(json!({ "t": "set_spells", "spells": raw }));
        until(&mut h, "spells", &|w| w.model.spells.last().is_some_and(|s| s.name == "Mine" && s.description == "d" && s.hidden));
        h.app.send(json!({ "t": "set_theme", "theme": "tokyo-night" }));
        until(&mut h, "theme", &|w| w.model.theme == Some(Some("tokyo-night".into())));
        assert_eq!(h.app.prefs.theme, "tokyo-night");
        h.app.send(json!({ "t": "set_theme", "theme": null }));
        until(&mut h, "theme of the system", &|w| w.model.theme == Some(None));
        h.app.send(json!({ "t": "accounts_list" }));
        h.app.send(json!({ "t": "daemon_info" }));
        h.app.send(json!({ "t": "models_list", "kind": "claude" }));
        until(&mut h, "accounts", &|w| w.model.accounts.is_some());
        until(&mut h, "info", &|w| w.model.info.as_ref().is_some_and(|i| i.pid > 0 && !i.version.is_empty()));
        until(&mut h, "models", &|w| w.model.offers.get("claude").is_some_and(|o| !o.is_empty()));
    }
}
