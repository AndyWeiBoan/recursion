//! The window: the projects' chats on the left, the one open with its messages and the box to
//! write in on the right.

use crate::daemon::{Daemon, Event};
use crate::markdown::{self, Block};
use crate::model::{Chat, Model, Msg};
use cpui::{App, IconName, Key, Ui};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::PathBuf;
use std::rc::Rc;

/// Chats kept in memory besides the one open.
const KEPT: usize = 3;
/// Messages whose Markdown is kept read: those in view and around.
const READ: usize = 300;

/// A line of the log.
#[derive(Debug, PartialEq)]
enum Row {
    /// A message in words, by its place; `head`: with its author's name above.
    Text { at: usize, head: bool },
    /// Tool calls one after another, folded into one line.
    Tools { from: usize, to: usize },
    Note(usize),
}

/// The log's lines, out of a chat's messages; `more`: there are earlier ones, not fetched yet.
fn rows(messages: &[Msg], more: bool) -> Vec<Row> {
    let mut out = Vec::new();
    let mut last = "";
    for (i, m) in messages.iter().enumerate().filter(|(_, m)| m.run.is_none()) {
        match m.kind.as_str() {
            "text" if m.text.is_empty() && !m.streaming => continue,
            "text" => out.push(Row::Text { at: i, head: m.turn || m.from != last || m.from == "you" }),
            "tool" => {
                match out.last_mut() {
                    Some(Row::Tools { to, .. }) if messages[*to].from == m.from => *to = i,
                    _ => out.push(Row::Tools { from: i, to: i }),
                }
                continue;
            }
            "think" | "todo" | "changes" => continue,
            _ => out.push(Row::Note(i)),
        }
        last = &m.from;
    }
    // Tools the chat was cut in the middle of wait for the rest of theirs: their line would become
    // another once it comes, and the list lose its place by it.
    if more && out.len() > 1 && matches!(out[0], Row::Tools { .. }) {
        out.remove(0);
    }
    out
}

pub struct Window {
    home: PathBuf,
    daemon: Option<Daemon>,
    pub model: Model,
    /// Why the daemon isn't joined, while it isn't.
    away: Option<String>,
    open: Option<String>,
    /// The chats opened, the latest last.
    recent: Vec<String>,
    drafts: HashMap<String, String>,
    lines: (String, u64, Vec<Row>),
    read: HashMap<String, (u64, Rc<Vec<Block>>)>,
    unfolded: HashSet<String>,
    /// The width of the sidebar.
    side: f32,
    /// Where the log is: how far down, and how far it goes.
    #[cfg(test)]
    at: (f32, f32),
}

impl Window {
    pub fn new(home: PathBuf) -> Window {
        Window {
            home,
            daemon: None,
            model: Model::default(),
            away: Some("連線中…".into()),
            open: None,
            recent: vec![],
            drafts: HashMap::new(),
            lines: Default::default(),
            read: HashMap::new(),
            unfolded: HashSet::new(),
            side: 240.0,
            #[cfg(test)]
            at: (0.0, 0.0),
        }
    }

    fn send(&self, m: Value) {
        if let Some(d) = &self.daemon {
            d.send(m);
        }
    }

    pub fn open(&mut self, panel: &str) {
        self.open = Some(panel.into());
        self.recent.retain(|p| p != panel);
        self.recent.push(panel.into());
        while self.recent.len() > KEPT + 1 {
            self.model.chats.remove(&self.recent.remove(0));
        }
        self.send(json!({ "t": "ws_attach", "panel": panel }));
    }

    fn take_in(&mut self) {
        let Some(d) = self.daemon.take() else { return };
        while let Ok(e) = d.events.try_recv() {
            match e {
                Event::Joined => {
                    self.away = None;
                    // What was missed while away comes with the chat.
                    if let Some(p) = &self.open {
                        d.send(json!({ "t": "ws_attach", "panel": p }));
                    }
                }
                Event::Dropped(why) => self.away = Some(why),
                Event::Got(m) => {
                    // The daemon says things of chats let go of, too: not taken back in for that.
                    let other = m["t"] == "ws_state" && !self.recent.iter().any(|p| m["panel"] == p.as_str());
                    if !other {
                        self.model.apply(m);
                    }
                }
            }
        }
        self.daemon = Some(d);
        // Nothing open yet, or its chat was closed elsewhere.
        let mut chats = self.model.projects.iter().flat_map(|p| &p.chats);
        if self.open.as_ref().is_none_or(|o| !chats.clone().any(|c| c.panel == *o)) {
            if let Some(first) = chats.next().map(|c| c.panel.clone()) {
                self.open(&first);
            }
        }
    }

    fn sidebar(&mut self, ui: &mut Ui<'_>) {
        let mut pick = None;
        ui.scroll().fill().p(10).gap(2).bg_muted().children(|ui| {
            for p in &self.model.projects {
                ui.key(&p.id, |ui| {
                    ui.row().px(8).pt(10).pb(4).children(|ui| {
                        ui.text(&p.name).font_bold().truncate();
                    });
                    for c in &p.chats {
                        ui.key(&c.panel, |ui| {
                            let mut at = self.open.clone().unwrap_or_default();
                            if ui.sidebar_item(&mut at, c.panel.clone(), &c.title).icon(IconName::MessageSquare).clicked() {
                                pick = Some(c.panel.clone());
                            }
                        });
                    }
                });
            }
        });
        if let Some(p) = pick {
            self.open(&p);
        }
    }

    fn chat(&mut self, ui: &mut Ui<'_>) {
        let Some(panel) = self.open.clone() else {
            ui.column().fill().center().children(|ui| {
                ui.text("從左邊選一個聊天").muted();
            });
            return;
        };
        ui.column().fill().children(|ui| {
            self.head(ui, &panel);
            ui.separator();
            if self.model.chats.contains_key(&panel) {
                self.log(ui, &panel);
            } else {
                ui.column().fill().center().children(|ui| {
                    ui.spinner();
                });
            }
            self.composer(ui, &panel);
        });
    }

    fn head(&self, ui: &mut Ui<'_>, panel: &str) {
        let th = ui.theme();
        let title = self.model.projects.iter().flat_map(|p| &p.chats).find(|c| c.panel == panel).map_or("", |c| c.title.as_str());
        ui.row().w_fill().h(44).px(16).gap(14).items_center().children(|ui| {
            ui.text(title).font_bold();
            for m in self.model.chats.get(panel).iter().flat_map(|c| &c.members) {
                ui.key(&m.id, |ui| {
                    ui.row().gap(6).items_center().children(|ui| {
                        let color = match m.status.as_str() {
                            "" | "idle" => th.border_strong,
                            "waiting_permission" => th.warning,
                            _ => th.accent,
                        };
                        ui.column().size(8, 8).rounded_full().bg(color).children(|_| {});
                        ui.text(format_args!("@{}", m.alias)).text_sm().muted();
                    });
                });
            }
            ui.spacer();
            if let Some(why) = &self.away {
                ui.badge("未連線").tooltip(why);
            }
        });
    }

    fn log(&mut self, ui: &mut Ui<'_>, panel: &str) {
        let chat = &self.model.chats[panel];
        if (self.lines.0.as_str(), self.lines.1) != (panel, chat.rev) {
            self.lines = (panel.into(), chat.rev, rows(&chat.messages, chat.older > 0));
        }
        if self.read.len() > READ {
            self.read.clear();
        }
        let (lines, read, unfolded) = (&self.lines.2, &mut self.read, &mut self.unfolded);
        let mut link = None;
        // Its own place for each chat: one goes back to where it was read.
        let (top, away) = ui.key(panel, |ui| ui.column().fill().children(|ui| {
            let log = ui.list(lines.len()).fill().estimated_row_height(90).stick_to_end().row_key(|i| match &lines[i] {
                Row::Text { at, .. } | Row::Note(at) => &chat.messages[*at].id,
                Row::Tools { from, .. } => &chat.messages[*from].id,
            });
            let log = log.show(|ui, i| {
                ui.column().w_fill().px(24).py(5).children(|ui| match &lines[i] {
                    Row::Text { at, head } => {
                        let m = &chat.messages[*at];
                        link = link.take().or(text(ui, chat, m, *head, read));
                    }
                    Row::Tools { from, to } => tools(ui, &chat.messages[*from..=*to], unfolded),
                    Row::Note(at) => {
                        let m = &chat.messages[*at];
                        let what = [&m.text, &m.title, &m.summary].into_iter().find(|t| !t.is_empty()).map_or(m.kind.as_str(), |t| t);
                        ui.text(format_args!("{} · {what}", chat.name(&m.from))).text_sm().muted().line_clamp(2);
                    }
                });
            });
            let away = !ui.is_scrolled_to_end(&log);
            // Over the log, taking none of its room.
            if away && ui.button("回到最新").icon(IconName::ArrowDown).small().absolute().bottom(12).self_center().clicked() {
                ui.scroll_to_end(&log);
            }
            #[cfg(test)]
            if let Some(m) = ui.scroll_metrics(&log) {
                self.at = (m.offset, m.max_offset());
            }
            (ui.top_row(&log).0, away)
        }));
        if let Some(url) = link {
            // Only the web's: a message must not open whatever program a link names.
            if url.starts_with("https://") || url.starts_with("http://") {
                open_url(&url);
            }
        }
        // Near the first line: those before it, their place kept by `row_key`.
        if away && top < 20 {
            if let Some(ask) = self.model.ask_older(panel) {
                self.send(ask);
            }
        }
    }

    fn composer(&mut self, ui: &mut Ui<'_>, panel: &str) {
        let away = self.away.is_some();
        let draft = self.drafts.entry(panel.into()).or_default();
        let mut go = false;
        // Enter sends, Shift+Enter starts a line; while a word is being composed (注音) Enter is
        // the input method's and doesn't come here.
        let enter = ui.input().keys.contains(&Key::Enter) && !ui.input().shift && ui.input().preedit.is_empty();
        ui.row().w_fill().px(20).pb(16).pt(8).gap(8).items_end().children(|ui| {
            let r = ui.text_input(draft).placeholder("輸入訊息，@ 指定對象，Enter 送出，Shift+Enter 換行").multiline(1).max_rows(10).w_fill().autofocus().response();
            if enter && r.changed() {
                if let Some(at) = ui.text_selection(&r).map(|s| s.range().start).filter(|&at| at > 0 && draft.as_bytes().get(at - 1) == Some(&b'\n')) {
                    draft.remove(at - 1);
                    go = true;
                }
            }
            go |= ui.button("送出").icon(IconName::Send).primary().disabled(away || draft.trim().is_empty()).clicked();
        });
        // Not joined: it stays in the box.
        if go && !away && !draft.trim().is_empty() {
            let text = std::mem::take(draft).trim().to_string();
            self.send(json!({ "t": "ws_send", "panel": panel, "text": text }));
        }
    }
}

fn text(ui: &mut Ui<'_>, chat: &Chat, m: &Msg, head: bool, read: &mut HashMap<String, (u64, Rc<Vec<Block>>)>) -> Option<String> {
    let mut h = DefaultHasher::new();
    m.text.hash(&mut h);
    let h = h.finish();
    let blocks = match read.get(&m.id) {
        Some((was, b)) if *was == h => b.clone(),
        _ => {
            let b = Rc::new(markdown::parse(&m.text));
            read.insert(m.id.clone(), (h, b.clone()));
            b
        }
    };
    let mine = m.from == "you";
    let mut link = None;
    if head {
        ui.row().w_fill().gap(8).pt(8).items_center().children(|ui| {
            ui.text(chat.name(&m.from)).font_bold().text_sm();
            ui.text(format_args!("#{}", m.seq)).text_sm().muted();
            if m.streaming {
                ui.spinner();
            }
            ui.spacer();
            // Selecting stops at a paragraph's end in CPUI: the whole of it is copied from here.
            if ui.button("複製").ghost().small().tooltip("複製整則訊息").clicked() {
                ui.copy_text(&m.text);
            }
        });
    }
    ui.column().w_fill().gap(8).when(mine, |c| c.bg_muted().rounded_lg().px(14).py(10)).children(|ui| {
        link = markdown::show(ui, &blocks);
        for f in &m.files {
            ui.text(format_args!("📎 {f}")).text_sm().muted().truncate();
        }
    });
    link
}

/// `among`: the messages from the first call to the last; what isn't shown of an agent's turn (its
/// thoughts, its steps) can stand between.
fn tools(ui: &mut Ui<'_>, among: &[Msg], unfolded: &mut HashSet<String>) {
    let calls: Vec<&Msg> = among.iter().filter(|m| m.kind == "tool").collect();
    let id = &calls[0].id;
    let open = unfolded.contains(id);
    let running = calls.iter().any(|c| c.result.is_none() && c.ended.is_none());
    let failed = calls.iter().filter(|c| c.is_error).count();
    let label = match failed {
        0 => format!("{} {} 個工具", if running { "正在跑" } else { "跑了" }, calls.len()),
        n => format!("跑了 {} 個工具，{n} 個失敗", calls.len()),
    };
    let icon = if open { IconName::ChevronDown } else { IconName::ChevronRight };
    if ui.button(label).ghost().small().icon(icon).loading(running).clicked() {
        if open {
            unfolded.remove(id);
        } else {
            unfolded.insert(id.clone());
        }
    }
    if !open {
        return;
    }
    let th = ui.theme();
    ui.column().w_fill().pl(12).gap(6).children(|ui| {
        for c in calls {
            ui.key(&c.id, |ui| {
                ui.column().w_fill().bordered().rounded_md().px(10).py(6).gap(4).children(|ui| {
                    ui.row().w_fill().gap(8).children(|ui| {
                        ui.text(&c.name).text_sm().font_bold();
                        ui.text(&c.summary).text_sm().muted().truncate();
                    });
                    if let Some(r) = c.result.as_deref().filter(|r| !r.is_empty()) {
                        let t = ui.text(r).mono().text_sm().selectable().line_clamp(12);
                        if c.is_error {
                            t.text_color(th.danger);
                        }
                    }
                });
            });
        }
    });
}

fn open_url(url: &str) {
    let with = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    if let Ok(mut child) = std::process::Command::new(with).arg(url).spawn() {
        std::thread::spawn(move || child.wait());
    }
}

impl App for Window {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        if self.daemon.is_none() && !self.home.as_os_str().is_empty() {
            self.daemon = Some(Daemon::join(self.home.clone(), ui.waker()));
        }
        self.take_in();
        // The panes borrow the window one after the other.
        let mut side = self.side;
        let me = std::cell::RefCell::new(&mut *self);
        ui.resizable(&mut side).min(160).max(420).first(|ui| me.borrow_mut().sidebar(ui)).second(|ui| me.borrow_mut().chat(ui));
        self.side = side;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cpui_test::{Harness, Role, Setup};

    fn msg(id: &str, seq: u64, from: &str, kind: &str, text: &str) -> Value {
        json!({ "id": id, "seq": seq, "from": from, "kind": kind, "text": text, "name": "Bash", "summary": "ls", "result": "ok", "ended": 1 })
    }

    fn window(messages: Vec<Value>) -> Harness<Window> {
        let mut w = Window::new(PathBuf::new());
        w.model.apply(json!({ "t": "state", "state": { "panels": { "p": { "kind": "workspace", "title": "dev" } }, "sessions": [{ "id": "s", "name": "recursion", "windows": [{ "root": { "panel": "p" } }] }] } }));
        w.model.apply(json!({ "t": "ws_state", "panel": "p", "ws": { "members": [{ "id": "a", "alias": "claude", "status": "idle" }], "messages": messages } }));
        w.away = None;
        w.open = Some("p".into());
        Harness::with(Setup::new().size(1100, 700).theme(crate::dark()), w)
    }

    #[test]
    fn tools_between_words_fold_into_one_line() {
        let m: Vec<Msg> = [msg("1", 1, "you", "text", "hi"), msg("2", 2, "a", "tool", ""), msg("3", 3, "a", "tool", ""), msg("4", 4, "a", "text", "done")].into_iter().map(|v| serde_json::from_value(v).unwrap()).collect();
        assert_eq!(rows(&m, false), [Row::Text { at: 0, head: true }, Row::Tools { from: 1, to: 2 }, Row::Text { at: 3, head: true }]);
    }

    #[test]
    fn enter_sends_what_is_written_and_shift_enter_starts_a_line() {
        let mut h = window(vec![msg("1", 1, "a", "text", "hello")]);
        h.settle();
        h.type_text("一");
        h.hold_shift(true);
        h.key(Key::Enter);
        h.hold_shift(false);
        h.type_text("二");
        assert_eq!(h.app.drafts["p"], "一\n二");
        h.key(Key::Enter);
        assert_eq!(h.app.drafts["p"], "", "sent, and nothing of the Enter left");
    }

    #[test]
    fn what_is_written_stays_while_the_daemon_is_away() {
        let mut h = window(vec![]);
        h.app.away = Some("gone".into());
        h.settle();
        h.type_text("wait");
        h.key(Key::Enter);
        assert_eq!(h.app.drafts["p"], "wait");
    }

    #[test]
    fn a_long_chat_opens_at_its_end_and_its_tools_unfold() {
        let mut m: Vec<Value> = (1..400).map(|i| msg(&format!("m{i}"), i, "a", "text", &format!("message {i}"))).collect();
        m.push(msg("t", 400, "a", "tool", ""));
        let mut h = window(m);
        h.settle();
        assert!(h.find(Role::Label, "message 399").is_some());
        assert!(h.find(Role::Label, "message 1").is_none(), "only what is in view is drawn");
        h.click(Role::Button, "跑了 1 個工具");
        h.settle();
        assert!(h.find(Role::Label, "Bash").is_some());
    }

    #[test]
    fn a_chat_at_rest_draws_nothing_more() {
        // A step's list between two calls has no result of its own: nothing is running for that.
        let steps = json!({ "id": "s", "seq": 2, "from": "a", "kind": "todo" });
        let mut h = window(vec![msg("t", 1, "a", "tool", ""), steps, msg("u", 3, "a", "tool", "")]);
        h.settle();
        assert!(h.find(Role::Button, "跑了 2 個工具").is_some());
    }

    /// Draws a chat's file, to look at: `CHAT=<workspaces/….json> CPUI_UPDATE_SNAPSHOTS=1 cargo
    /// test look -- --ignored` leaves tests/snapshots/<system>/look.png.
    #[test]
    #[ignore]
    fn look() {
        let mut ws: Value = serde_json::from_slice(&std::fs::read(std::env::var("CHAT").unwrap()).unwrap()).unwrap();
        let all = ws["messages"].as_array_mut().unwrap();
        let skip = all.len().saturating_sub(200 + std::env::var("BACK").map_or(0, |b| b.parse().unwrap()));
        let latest: Vec<Value> = all.drain(skip..).take(200).collect();
        let mut h = window(vec![]);
        ws["messages"] = latest.into();
        ws["older"] = json!(0);
        h.app.model.apply(json!({ "t": "ws_state", "panel": "p", "ws": ws }));
        h.settle();
        h.assert_snapshot("look");
    }

    /// Against a real daemon: `JOIN=<its folder> cargo test joins -- --ignored`. Reads only.
    #[test]
    #[ignore]
    fn joins() {
        let mut h = Harness::with(Setup::new().size(1100, 700).theme(crate::dark()), Window::new(std::env::var("JOIN").unwrap().into()));
        let until = |h: &mut Harness<Window>, what: &str, f: &dyn Fn(&Window) -> bool| {
            let t = std::time::Instant::now();
            while !f(&h.app) {
                assert!(t.elapsed().as_secs() < 20, "{what}");
                std::thread::sleep(std::time::Duration::from_millis(5));
                h.frame();
            }
            eprintln!("{what}: {} ms", t.elapsed().as_millis());
        };
        until(&mut h, "projects listed", &|w| !w.model.projects.is_empty());
        let p = std::env::var("PANEL").unwrap();
        h.app.open(&p);
        until(&mut h, "chat open", &|w| w.model.chats.contains_key(&p));
        let (had, older) = (h.app.model.chats[&p].messages.len(), h.app.model.chats[&p].older);
        assert!(older > 0);
        h.settle();
        for _ in 0..600 {
            h.scroll_at((700.0, 300.0), 0.0, -400.0);
            if h.app.model.chats[&p].messages.len() > had {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let c = &h.app.model.chats[&p];
        assert!(c.messages.len() > had && c.older < older, "scrolled up: earlier ones fetched");
        assert!(c.messages.windows(2).all(|m| m[0].seq < m[1].seq));
        eprintln!("{had} → {} messages, {} older", c.messages.len(), c.older);
    }

    /// A chat of messages of all heights, in a window drawn at 120 Hz.
    struct Drawn {
        w: Window,
        ctx: cpui::Context,
        target: cpui::Offscreen,
        now: std::time::Instant,
    }

    impl Drawn {
        fn new() -> Drawn {
            let mut w = Window::new(PathBuf::new());
            w.away = None;
            w.open = Some("p".into());
            let messages: Vec<Value> = (200..400).map(tall).collect();
            w.model.apply(json!({ "t": "ws_state", "panel": "p", "ws": { "members": [], "messages": messages, "older": 200 } }));
            let mut d = Drawn { w, ctx: cpui::Context::new(crate::dark()), target: cpui::Offscreen::new(1100.0, 700.0, 1.0).unwrap(), now: std::time::Instant::now() };
            d.ctx.input.pointer = Some((700.0, 300.0));
            for _ in 0..10 {
                d.frame();
            }
            d
        }

        /// Whether more is to be drawn, and how far the view moved against what it shows.
        fn frame(&mut self) -> (bool, f32) {
            self.now += std::time::Duration::from_micros(8333);
            self.ctx.input.time = Some(self.now);
            let was = self.w.at.0 - self.w.at.1;
            let more = self.ctx.frame(&mut self.target, &mut self.w).repaint;
            (more, self.w.at.0 - self.w.at.1 - was)
        }
    }

    fn tall(i: u64) -> Value {
        msg(&format!("m{i}"), i, "a", if i % 200 < 3 { "tool" } else { "text" }, &"line\n\n".repeat(1 + (i * 7 % 5) as usize))
    }

    #[test]
    fn a_swipe_goes_on_after_the_fingers_lift_and_comes_to_rest() {
        let mut d = Drawn::new();
        for i in 0..12 {
            d.ctx.input.scroll_began = i == 0;
            d.ctx.input.scroll = -20.0;
            d.frame();
        }
        d.ctx.input.scroll_ended = true;
        let (mut gone, mut frames, mut before) = (0.0, 0, f32::INFINITY);
        loop {
            let (more, by) = d.frame();
            assert!(by <= 0.0 && frames < 300, "on the same way, and not forever");
            if frames > 2 {
                assert!(-by <= before + 1.5, "slower and slower");
                before = -by;
            }
            gone -= by;
            frames += 1;
            if !more {
                break;
            }
        }
        assert!((300.0..900.0).contains(&gone), "{gone}");
    }

    #[test]
    fn the_scrollbar_follows_the_hand_while_rows_are_measured() {
        let mut d = Drawn::new();
        // At the window's very edge.
        let mut y = 590.0;
        d.ctx.input.pointer = Some((1099.0, y));
        d.frame();
        (d.ctx.input.pressed, d.ctx.input.down) = (true, true);
        d.frame();
        for i in 0..650 {
            let rests = i % 10 == 9;
            y -= if rests { 0.0 } else { 1.0 };
            d.ctx.input.pointer = Some((1099.0, y));
            let by = d.frame().1;
            assert!(by <= 1.0 && by > -60.0 && (!rests || by > -1.0), "{i}: moved by {by}");
        }
        assert_eq!(d.w.at.0, 0.0, "the top of the bar is the top of the chat");
        for _ in 0..700 {
            y += 1.0;
            d.ctx.input.pointer = Some((1099.0, y));
            assert!(d.frame().1 >= -1.0);
        }
        assert_eq!(d.w.at.0, d.w.at.1, "and its end the end");
    }

    #[test]
    fn earlier_messages_leave_the_view_where_it_is() {
        let mut d = Drawn::new();
        for _ in 0..100 {
            d.ctx.input.scroll = -1000.0;
            d.frame();
        }
        assert_eq!(d.w.at.0, 0.0);
        let from_end = d.w.at.1;
        // The tools it began with are the end of a longer run of them.
        let mut older: Vec<Value> = (1..200).map(tall).collect();
        older.push(msg("m199b", 199, "a", "tool", ""));
        d.w.model.apply(json!({ "t": "ws_older", "panel": "p", "messages": older, "older": 0 }));
        for _ in 0..3 {
            d.frame();
        }
        let moved = d.w.at.1 - d.w.at.0 - from_end;
        assert!(d.w.at.0 > 1000.0 && moved.abs() < 60.0, "{:?}, moved by {moved}", d.w.at);
    }
}
