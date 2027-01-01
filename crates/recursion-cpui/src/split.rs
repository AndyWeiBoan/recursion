//! A window divided among several panels (ui/src/Layout.tsx): the one in use is `Window::open`, and
//! what the others' boxes to write in were at waits beside it.
use crate::look::{look, tool};
use crate::tabs::{tops, Part};
use crate::model::{Entry, Kind, Node};
use crate::view::{shortcut, Act, Prefs, Window};
use crate::icons;
use cpui::{Response, Shortcut, Sizing, Ui};
use serde_json::json;
use std::collections::HashMap;

/// How wide a divider takes the pointer; its line is in the middle.
const EDGE: f32 = 5.0;

/// What there is one of for each chat on screen.
#[derive(Default)]
pub struct Pane {
    pub mention: crate::composer::Mention,
    pub typing: bool,
    pub tall: bool,
    pub formats: bool,
    pub materials: Option<crate::materials::Tab>,
    pub mat: crate::materials::State,
}

/// The keys that split: beside, and one under the other. In a terminal Ctrl+D is its own.
pub fn keys() -> [Shortcut; 2] {
    if cfg!(target_os = "macos") {
        [Shortcut::command('d'), Shortcut::command('d').shift()]
    } else {
        [Shortcut::command('d').shift(), Shortcut::command('d').shift().alt()]
    }
}

/// A terminal or a chat, by a click or by its letter; the kind last opened is what Enter opens.
pub fn choose(ui: &mut Ui<'_>, prefs: &mut Prefs, chats: bool, changed: bool) -> Option<&'static str> {
    let mut chosen = None;
    let fresh = ui.local("fresh", || true) || changed;
    let (at, last) = (ui.pointer(), ui.pointer());
    let moved = ui.local("pointer", || last) != at;
    ui.local_mut("pointer", || last, |p| *p = at);
    let pick = if !chats && prefs.kind == "workspace" || !crate::web::kit() && prefs.kind == "browser" { "terminal".into() } else { prefs.kind.clone() };
    for (name, letter, kind, icon) in [(tr!("終端"), 't', "terminal", icons::TERMINAL), (tr!("群聊"), 'g', "workspace", icons::CHAT), (tr!("瀏覽器"), 'b', "browser", icons::PAGE)] {
        if !chats && kind == "workspace" || kind == "browser" && !crate::web::kit() {
            continue;
        }
        ui.key(kind, |ui| {
            let key = shortcut(&letter.to_string());
            let r = ui.menu_item(name).icon(icon.thick(16.0)).shortcut(key).response();
            // Where the pointer goes is what Enter opens, as is what the arrows go to.
            if (fresh && kind == pick) || (moved && r.hovered()) {
                ui.focus(&r);
            }
            if r.clicked() || ui.shortcut_pressed(key) {
                prefs.kind = kind.into();
                chosen = Some(kind);
            }
        });
    }
    ui.local_mut("fresh", || true, |o| *o = false);
    chosen
}

impl Window {
    /// The window on screen with a panel: its own, or for a chat's sub-window that of the chat where
    /// this one is divided, whose place there it takes.
    fn stage(&self, panel: &str) -> Option<&str> {
        let e = self.entry(panel)?;
        let of = e.under.as_ref().filter(|_| !self.model.splits.contains_key(&e.window)).and_then(|c| self.entry(c)).filter(|c| self.model.splits.contains_key(&c.window));
        Some(&of.unwrap_or(e).window)
    }

    /// The panels on screen: those of the window `panel` is in, and itself.
    pub fn beside(&self, panel: &str) -> Vec<String> {
        let mut all: Vec<String> = self.stage(panel).and_then(|w| self.model.splits.get(w)).map_or(vec![], |n| n.panels().into_iter().map(str::to_string).collect());
        if !all.iter().any(|p| p == panel) {
            all.push(panel.into());
        }
        all
    }

    pub fn is_split(&self, panel: &str) -> bool {
        self.entry(panel).is_some_and(|e| self.model.splits.contains_key(&e.window))
    }

    pub fn together(&self, a: &str, b: &str) -> bool {
        a == b || self.stage(a).zip(self.stage(b)).is_some_and(|(a, b)| a == b)
    }

    /// Where one was in the window a tab or a row is of.
    pub fn last_in(&self, lead: &str) -> String {
        let last = self.entry(lead).and_then(|e| self.spots.get(&e.window)).filter(|p| self.together(p, lead));
        last.map_or(lead, |p| p).to_string()
    }

    /// The chats on screen are all listened to, and kept.
    pub fn attend(&mut self) {
        let Some(open) = self.open.clone() else { return };
        for p in self.beside(&open) {
            if self.is_chat(&p) && !crate::home::is_page(&p) && !self.recent.contains(&p) {
                self.recent.insert(self.recent.len().saturating_sub(1), p.clone());
                self.send(json!({ "t": "ws_attach", "panel": p }));
            }
        }
    }

    /// Goes to a panel; from one beside it, each keeps its own box as it was.
    pub fn turn_to(&mut self, panel: &str) {
        if let Some(was) = self.open.replace(panel.into()).filter(|w| w != panel && self.together(w, panel)) {
            let mut new = self.panes.remove(panel).unwrap_or_default();
            self.swap(&mut new);
            self.panes.insert(was, new);
        }
        match self.entry(panel).and_then(|e| e.under.clone()) {
            Some(chat) => drop(self.shown.insert(chat, panel.into())),
            None => drop(self.shown.remove(panel)),
        }
        if let Some(w) = self.entry(panel).map(|e| e.window.clone()) {
            self.spots.insert(w, panel.into());
        }
    }

    fn swap(&mut self, p: &mut Pane) {
        std::mem::swap(&mut self.mention, &mut p.mention);
        std::mem::swap(&mut self.typing, &mut p.typing);
        std::mem::swap(&mut self.tall, &mut p.tall);
        std::mem::swap(&mut self.formats, &mut p.formats);
        std::mem::swap(&mut self.materials, &mut p.materials);
        std::mem::swap(&mut self.mat, &mut p.mat);
    }

    /// What is open, alone or beside others.
    pub fn panes(&mut self, ui: &mut Ui<'_>) {
        let split = self.open.as_ref().and_then(|o| self.stage(o)).and_then(|w| Some((self.model.splits.get(w)?.clone(), w.to_string())));
        let Some((node, window)) = split else {
            self.panes.clear();
            (self.files_to, self.parts) = (None, HashMap::new());
            let part = self.open.clone().map(|leaf| Part { leaf, top: true, lead: true, first: true });
            self.bar(ui, part.as_ref());
            if self.far_first(ui) {
                return;
            }
            let (_, area) = ui.column().fill().children_with_response(|ui| self.pane(ui, self.open.clone()));
            if let Some(p) = part {
                let of = self.base(&p.leaf).to_string();
                self.landing(ui, &of, &area);
            }
            return;
        };
        // Files go to the part they are dropped on; on none, to the one in use.
        let parts: Vec<String> = node.panels().into_iter().map(|p| self.shown_at(p)).filter(|p| self.is_terminal(p) || self.model.chats.contains_key(p)).collect();
        self.parts.retain(|p, _| parts.contains(p));
        let on = ui.pointer().and_then(|(x, y)| parts.iter().find(|p| self.parts.get(*p).is_some_and(|r| r.contains(x, y))));
        self.files_to = on.or(parts.iter().find(|p| self.open.as_ref() == Some(*p))).or(parts.first()).cloned();
        let at = tops(&node);
        // The tabs are over the chat the window is of, where that is at the top.
        let lead = self.entry(at[0]).map(|e| e.lead.as_str()).filter(|l| at.contains(l)).unwrap_or(at[0]).to_string();
        self.node(ui, &node, &window, &lead, true, true);
    }

    fn node(&mut self, ui: &mut Ui<'_>, node: &Node, window: &str, lead: &str, top: bool, first: bool) {
        let Node::Split { id, row, children, sizes } = node else {
            return node.panels().first().map_or((), |p| self.framed(ui, Part { leaf: p.to_string(), top, lead: *p == lead, first }));
        };
        let l = look(ui);
        let bg = ui.theme().background;
        let (mut held, mut let_go) = (None, false);
        let all = if *row { ui.row() } else { ui.column() };
        let (_, whole) = all.fill().gap(0).items_stretch().children_with_response(|ui| {
            for (i, (child, size)) in children.iter().zip(sizes).enumerate() {
                let key = match child {
                    Node::Leaf(p) => p,
                    Node::Split { id, .. } => id,
                };
                ui.key(key, |ui| {
                    let cell = if *row { ui.row().h_fill().w(Sizing::Percent(*size)) } else { ui.column().w_fill().h(Sizing::Percent(*size)) };
                    cell.gap(0).items_stretch().overflow_hidden().children(|ui| {
                        if i > 0 {
                            let (w, h) = if *row { (Sizing::from(EDGE), Sizing::FILL) } else { (Sizing::FILL, Sizing::from(EDGE)) };
                            let name = if *row { tr!("左右的分隔線") } else { tr!("上下的分隔線") };
                            let edge = ui.canvas(w, h).aria_role(cpui::accesskit::Role::Splitter).aria_label(name).paint(|p| {
                                let (w, h) = p.size();
                                p.rect(cpui::Rect::new(0.0, 0.0, w, h), bg);
                                let line = if *row { cpui::Rect::new(2.0, 0.0, 1.0, h) } else { cpui::Rect::new(0.0, 2.0, w, 1.0) };
                                p.rect(line, l.line);
                            });
                            if !id.is_empty() {
                                if edge.hovered() || edge.pressed() {
                                    ui.set_cursor(if *row { cpui::CursorIcon::ResizeHorizontal } else { cpui::CursorIcon::ResizeVertical });
                                }
                                if edge.pressed() || edge.released() {
                                    held = Some(i);
                                    let_go = edge.released();
                                }
                            }
                        }
                        ui.column().fill().overflow_hidden().children(|ui| self.node(ui, child, window, lead, top && (*row || i == 0), first && i == 0));
                    });
                });
            }
        });
        let (Some(i), Some((x, y))) = (held, ui.pointer()) else { return };
        let r = whole.rect();
        let at = if *row { (x - r.x - EDGE / 2.0) / r.w.max(1.0) } else { (y - r.y - EDGE / 2.0) / r.h.max(1.0) };
        // Pressed and not moved, it stays as it was.
        if ui.input().pressed {
            return;
        }
        let Some(now) = self.model.splits.get_mut(window).and_then(|n| n.drag(id, i, at)).map(<[f32]>::to_vec) else { return };
        if now != *sizes {
            ui.request_repaint();
        }
        if let_go {
            self.acts.push(Act::Send(json!({ "t": "layout_resize", "window": window, "split": id, "sizes": now })));
        }
    }

    /// One of several, under a row of its own.
    fn framed(&mut self, ui: &mut Ui<'_>, part: Part) {
        let panel = &self.shown_at(&part.leaf);
        let used = self.open.as_ref() == Some(panel);
        let (_, r) = ui.column().fill().overflow_hidden().children_with_response(|ui| {
            self.bar(ui, Some(&part));
            let (_, area) = ui.column().fill().overflow_hidden().children_with_response(|ui| ui.key(panel, |ui| {
                if used {
                    return self.pane(ui, Some(panel.clone()));
                }
                // As if it were the one in use, for as long as it is drawn.
                let mut own = self.panes.remove(panel).unwrap_or_default();
                self.swap(&mut own);
                self.pane(ui, Some(panel.clone()));
                self.swap(&mut own);
                self.panes.insert(panel.clone(), own);
            }));
            self.landing(ui, &part.leaf, &area);
        });
        self.parts.insert(panel.clone(), r.rect());
        let input = ui.input();
        if !used && r.hovered() && (input.pressed || input.secondary) || !used && input.pressed && r.pressed() {
            self.acts.push(Act::Use(panel.clone()));
        }
    }

    /// The two buttons that divide a panel, each with what the new half is.
    pub fn split_tools(&mut self, ui: &mut Ui<'_>, panel: &str, size: f32) {
        let mac = cfg!(target_os = "macos");
        for (icon, name, key, row) in [(icons::SPLIT_RIGHT, tr!("左右分割"), if mac { "⌘D" } else { "Ctrl+Shift+D" }, true), (icons::SPLIT_DOWN, tr!("上下分割"), if mac { "⇧⌘D" } else { "Ctrl+Shift+Alt+D" }, false)] {
            ui.key(name, |ui| {
                let by = tool(ui, icon.bold(size), name, false);
                ui.tooltip(&by, format!("{name}（{key}）"));
                self.split_menu(ui, &by, panel, name, row);
            });
        }
    }

    fn split_menu(&mut self, ui: &mut Ui<'_>, by: &Response, panel: &str, name: &str, row: bool) {
        let mut menu = ui.theme();
        (menu.spacing, menu.row_height, menu.radius_sm, menu.font_size, menu.font_size_sm) = (2.5, 34.0, 7.0, 13.5, 12.0);
        ui.with_theme(menu, |ui| {
            ui.popover(by).w(200).children(|ui| {
                ui.menu_label(name);
                if let Some(kind) = choose(ui, &mut self.prefs, true, false) {
                    self.acts.push(Act::Split { panel: panel.into(), row, kind });
                    ui.close_popover();
                }
            });
        });
    }

    /// By their keys, the same is asked in the middle of the window.
    pub fn split_keys(&mut self, ui: &mut Ui<'_>) {
        for (key, row) in keys().into_iter().zip([true, false]) {
            if ui.shortcut_pressed(key) && self.open.as_ref().is_some_and(|o| self.entry(o).is_some()) {
                self.splitting = row;
                ui.open_dialog("split");
            }
        }
        ui.dialog("split").title(if self.splitting { tr!("左右分割") } else { tr!("上下分割") }).children(|ui| {
            let kind = choose(ui, &mut self.prefs, true, false);
            // A chat's sub-window isn't divided: its chat is.
            if let Some((kind, panel)) = kind.zip(self.open.as_ref().map(|o| self.base(o).to_string())) {
                self.acts.push(Act::Split { panel, row: self.splitting, kind });
                ui.close_dialog("split");
            }
        });
    }

    /// A chat's window may hold more than its chat: closed as a whole only on a yes.
    pub fn close_split(&self, lead: &str) -> Act {
        let (Some(e), Some(p)) = (self.entry(lead), self.project_of(lead)) else { return Act::Quiet(json!({ "t": "hello" })) };
        let names: Vec<&str> = self.model.splits.get(&e.window).map_or(vec![], |n| n.panels()).into_iter().map(|p| self.title_of(p)).collect();
        Act::Sure {
            title: tr!("關閉整個分頁？").into(),
            text: tr!("裡面的 {} 個都會關閉：{}", names.len(), names.join(tr!("、"))),
            yes: tr!("關閉").into(),
            then: json!({ "t": "window_close", "session": p.id, "window": e.window }),
        }
    }
}

/// The names of all in a split window, for the row that stands for it.
pub fn names(model: &crate::model::Model, c: &Entry) -> Option<String> {
    let n = model.splits.get(&c.window)?;
    let all = model.projects.iter().flat_map(|p| &p.chats);
    let title = |p: &str| all.clone().find(|c| c.panel == p).map(|c| c.title.as_str());
    Some(n.panels().into_iter().filter_map(title).collect::<Vec<_>>().join(tr!("、")))
}

/// The chats in the window a row is of.
pub fn chats<'a>(model: &'a crate::model::Model, c: &'a Entry) -> impl Iterator<Item = &'a Entry> {
    model.projects.iter().flat_map(|p| &p.chats).filter(move |o| o.window == c.window && o.kind == Kind::Chat)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::Window;
    use cpui::Key;
    use cpui_test::{Harness, Role, Setup};
    use serde_json::Value;

    fn state(root: Value, more: Vec<Value>) -> Value {
        let mut windows = vec![json!({ "id": "w", "root": root, "focus": "p" })];
        windows.extend(more);
        json!({ "t": "state", "state": { "panels": {
            "p": { "kind": "workspace", "title": "dev" }, "q": { "kind": "workspace", "title": "review" }, "t": { "kind": "terminal", "title": "shell" }, "u": { "kind": "terminal", "title": "under", "from": "q" }
        }, "sessions": [{ "id": "s", "name": "Recursion", "windows": windows }] } })
    }

    fn leaf(p: &str) -> Value {
        json!({ "type": "leaf", "panel": p })
    }

    fn three() -> Value {
        let right = json!({ "type": "split", "id": "in", "dir": "column", "children": [leaf("q"), leaf("t")], "sizes": [0.6, 0.4] });
        json!({ "type": "split", "id": "out", "dir": "row", "children": [leaf("p"), right], "sizes": [0.5, 0.5] })
    }

    fn talk(panel: &str, text: &str) -> Value {
        json!({ "t": "ws_state", "panel": panel, "ws": { "members": [{ "id": "a", "alias": "claude", "status": "idle" }], "messages": [{ "id": format!("{panel}1"), "seq": 1, "from": "you", "kind": "text", "text": "看一下這段" }, { "id": format!("{panel}2"), "seq": 2, "from": "a", "kind": "text", "text": text, "ended": 1 }] } })
    }

    fn split() -> Harness<Window> {
        let mut w = Window::new(std::path::PathBuf::new(), true);
        w.away = None;
        w.got(state(three(), vec![json!({ "id": "x", "root": leaf("u") })]));
        w.follow();
        w.got(talk("p", "在左邊的回答"));
        w.got(talk("q", "在右邊的回答"));
        let mut h = Harness::with(Setup::new().size(1272, 760).theme(crate::look::theme(crate::look::palette("default-dark").unwrap())), w);
        h.settle();
        h
    }

    fn sent(h: &Harness<Window>, t: &str) -> Vec<Value> {
        h.app.sent.borrow().iter().filter(|m| m["t"] == t).cloned().collect()
    }

    fn picture(h: &mut Harness<Window>, name: &str) {
        if std::env::var_os("CPUI_UPDATE_SNAPSHOTS").is_some() {
            h.assert_snapshot(name);
        }
    }

    #[test]
    fn a_split_window_is_one_tab_with_all_of_it_on_screen() {
        let mut h = split();
        assert_eq!((h.app.open.as_deref(), &h.app.tabs[..]), (Some("p"), &["p".to_string()][..]));
        assert!(["在左邊的回答", "在右邊的回答"].iter().all(|t| h.find(Role::Label, t).is_some()));
        assert_eq!(sent(&h, "ws_attach").len(), 2, "both chats are listened to");
        assert!(h.app.terms.contains_key("t"));
        // A chat under the second one is on the row of the window's tab.
        assert_eq!((h.app.head("u"), h.app.head("q"), h.app.head("t")), ("p", "p", "p"));
        assert_eq!((h.app.base("u"), h.app.shown_at("q").as_str()), ("q", "q"));
        picture(&mut h, "split");
    }

    #[test]
    fn a_press_goes_to_a_panel_and_each_has_its_own_box() {
        let mut h = split();
        h.type_text("左");
        h.settle();
        assert_eq!(h.app.drafts["p"].text, "左");
        h.app.formats = true;
        h.click_at((900.0, 395.0));
        h.settle();
        assert_eq!(h.app.open.as_deref(), Some("q"));
        assert!(!h.app.formats && h.app.panes["p"].formats, "the row of formats is the first one's");
        h.type_text("右");
        h.settle();
        assert_eq!((h.app.drafts["p"].text.as_str(), h.app.drafts["q"].text.as_str()), ("左", "右"));
        h.key(Key::Enter);
        h.settle();
        assert_eq!(sent(&h, "ws_send").iter().map(|m| (m["panel"].clone(), m["text"].clone())).collect::<Vec<_>>(), [(json!("q"), json!("右"))]);
        assert!(!h.app.can_go().0, "no step to go back by");
        // A window's tab goes back to where one was.
        h.app.acts.push(Act::Tab("p".into()));
        h.settle();
        assert_eq!(h.app.open.as_deref(), Some("q"));
    }

    #[test]
    fn files_go_to_the_part_they_are_dropped_on_alone() {
        let mut h = split();
        let drop = |h: &mut Harness<Window>, at: (f32, f32)| {
            h.app.sent.borrow_mut().clear();
            h.move_to(at);
            h.ctx.input.file_hover = true;
            h.settle();
            (h.ctx.input.file_hover, h.ctx.input.dropped) = (false, vec!["/tmp/a.txt".into()]);
            h.frame();
            h.settle();
            let chats: Vec<Value> = sent(h, "files_grant").iter().map(|m| m["panel"].clone()).collect();
            (chats, sent(h, "term_input").len())
        };
        let at = |h: &Harness<Window>, p: &str| (h.app.parts[p].x + 90.0, h.app.parts[p].y + 90.0);
        assert_eq!(h.app.open.as_deref(), Some("p"));
        let (p, q, t) = (at(&h, "p"), at(&h, "q"), at(&h, "t"));
        assert_eq!(drop(&mut h, q), (vec![json!("q")], 0));
        assert_eq!(drop(&mut h, p), (vec![json!("p")], 0));
        // (It says it can't take them while another test has the window of another computer.)
        assert_eq!(drop(&mut h, t).0, Vec::<Value>::new());
        assert_eq!(h.app.files_to.as_deref(), Some("t"));
        // Beside them all, the one in use.
        h.app.open("p");
        h.settle();
        assert_eq!(drop(&mut h, (40.0, 500.0)), (vec![json!("p")], 0));
        h.move_to(q);
        h.ctx.input.file_hover = true;
        h.settle();
        picture(&mut h, "split-files-over");
        // A login's terminal over them takes them all.
        h.app.model.apply(json!({ "t": "setup_panel", "panel": "setup-login-x", "title": "登入" }));
        h.settle();
        assert!(h.app.setup.is_some());
        assert_eq!(drop(&mut h, q).0, Vec::<Value>::new());
        assert!(h.app.takes_files("setup-login-x") && !h.app.takes_files("q"));
    }

    #[test]
    fn an_edge_is_dragged_and_told_once_let_go() {
        let mut h = split();
        let edge = h.find(Role::Splitter, "左右的分隔線").unwrap().rect();
        let (x, y) = (edge.x + 2.5, edge.y + 100.0);
        h.press_at((x, y));
        h.move_to((x + 60.0, y));
        h.move_to((x + 120.0, y));
        h.settle();
        assert!(sent(&h, "layout_resize").is_empty());
        let now = h.find(Role::Splitter, "左右的分隔線").unwrap().rect();
        assert!((now.x - edge.x - 120.0).abs() < 2.0, "{now:?} {edge:?}");
        h.release_at((x + 120.0, y));
        h.settle();
        let all = sent(&h, "layout_resize");
        assert!(all.len() == 1 && all[0]["window"] == "w" && all[0]["split"] == "out");
        let sizes: Vec<f64> = all[0]["sizes"].as_array().unwrap().iter().map(|s| s.as_f64().unwrap()).collect();
        assert!(sizes[0] > 0.55 && (sizes.iter().sum::<f64>() - 1.0).abs() < 1e-5, "{sizes:?}");
    }

    #[test]
    fn a_chat_with_a_table_narrows_with_its_part() {
        let mut h = split();
        h.app.got(talk("p", "| 題目 | 說明 |\n|---|---|\n| 連線池 | 支付 API 要 3～8 秒，連線池從 50 調到 100，只是讓連線晚一點用光，讓連線晚一點用光。 |"));
        h.settle();
        for part in [0.7, 0.4, 0.7] {
            let mut root = three();
            root["sizes"] = json!([part, 1.0 - part]);
            h.app.got(state(root, vec![json!({ "id": "x", "root": leaf("u") })]));
            h.settle();
            let edge = h.find(Role::Splitter, "左右的分隔線").unwrap().rect().x;
            let first = |role, n: &str| h.all(role).into_iter().filter(|e| e.name() == Some(n)).map(|e| e.rect().right()).fold(f32::MAX, f32::min);
            let (bubble, tool) = (first(Role::Label, "看一下這段"), first(Role::Button, "聊天設定（Ctrl+Shift+,）"));
            assert!(bubble < edge && tool < edge && edge - tool < 20.0, "{part}: {bubble} {tool} {edge}");
        }
    }

    #[test]
    fn code_keeps_to_its_box_and_is_scrolled() {
        let long = (1..=30).map(|i| format!("  File \"/usr/local/lib/python3.12/site-packages/botocore/client.py\", line {i}, in _make_api_call_with_a_long_name_after_it_that_goes_on_and_on_{i}\n    ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^")).collect::<Vec<_>>().join("\n");
        let mut h = split();
        let one = |id: u32, from: &str, text: String| json!({ "id": format!("c{id}"), "seq": id, "from": from, "kind": "text", "turn": true, "text": text });
        for (name, from) in [("code-mine", "you"), ("code-theirs", "a")] {
            let all = [one(1, from, format!("```\n{long}\n```")), one(2, from, "```rust\nfn short() {}\n```".into())];
            h.app.got(json!({ "t": "ws_state", "panel": "p", "ws": { "members": [{ "id": "a", "alias": "claude", "kind": "claude" }], "messages": all } }));
            h.settle();
            picture(&mut h, name);
            let edge = h.find(Role::Splitter, "左右的分隔線").unwrap().rect().x;
            let copies: Vec<_> = h.all(Role::Button).into_iter().filter(|b| b.name() == Some("複製")).map(|b| b.rect()).collect();
            assert_eq!(copies.len(), 2);
            assert!(copies.iter().all(|r| r.right() < edge - 20.0), "{copies:?} {edge}");
            assert!(copies[1].y - copies[0].y < 520.0, "sixty lines are not all shown: {copies:?}");
        }
    }

    #[test]
    fn a_table_of_the_humans_is_seen_in_its_bubble() {
        let mut h = split();
        h.app.got(json!({ "t": "ws_state", "panel": "p", "ws": { "members": [], "messages": [{ "id": "p1", "seq": 1, "from": "you", "kind": "text", "text": "| 甲欄 | 乙欄 |\n|---|---|\n| 一 | 二 |" }] } }));
        h.settle();
        let words = h.all(Role::Label).into_iter().filter(|e| e.name().is_some_and(|n| n.contains("乙欄"))).map(|e| e.rect()).next().unwrap();
        // The bubble ends 24 before the part does: all of the table is in it.
        let edge = h.find(Role::Splitter, "左右的分隔線").unwrap().rect().x;
        assert!(words.w > 20.0 && words.right() < edge - 24.0, "{words:?} {edge}");
        picture(&mut h, "bubble-table");
        h.app.got(json!({ "t": "ws_state", "panel": "p", "ws": { "members": [], "messages": [{ "id": "p1", "seq": 1, "from": "you", "kind": "text", "text": "| 甲欄很長的一個標題 | 乙欄也是很長的一個標題 | 丙 |\n|---|---|---|\n| 一 | 二二二二二二二二二二二二二二二二二二二二二二二二二二二二二二 | 三 |" }] } }));
        h.settle();
        picture(&mut h, "bubble-table-wide");
    }

    #[test]
    fn the_box_to_write_in_is_dragged_by_its_top() {
        let mut h = split();
        let high = |h: &Harness<Window>| h.all(Role::TextInput).into_iter().chain(h.all(Role::MultilineTextInput)).map(|e| e.rect()).min_by(|a, b| a.x.total_cmp(&b.x)).unwrap().h;
        let edge = |h: &Harness<Window>| h.all(Role::Splitter).into_iter().filter(|e| e.name() == Some("輸入框的高度")).map(|e| e.rect()).min_by(|a, b| a.x.total_cmp(&b.x)).unwrap();
        let (was, r) = (high(&h), edge(&h));
        let at = (r.x + 50.0, r.y + 3.0);
        h.press_at(at);
        h.move_to((at.0, at.1 - 60.0));
        h.move_to((at.0, at.1 - 120.0));
        h.settle();
        h.release_at((at.0, at.1 - 120.0));
        h.settle();
        assert!((high(&h) - was - 120.0).abs() < 6.0, "{was} {}", high(&h));
        assert!((edge(&h).y - r.y + 120.0).abs() < 6.0);
        let now = edge(&h);
        for _ in 0..2 {
            h.click_at((now.x + 50.0, now.y + 3.0));
        }
        h.settle();
        assert_eq!((high(&h), h.app.prefs.box_high), (was, 0.0));
    }

    #[test]
    fn what_is_closed_leaves_one_beside_it() {
        let mut h = split();
        h.app.open("t");
        h.settle();
        h.click(Role::Button, "關閉 shell");
        h.frame();
        assert_eq!(sent(&h, "panel_close"), [json!({ "t": "panel_close", "panel": "t" })]);
        // The first chat goes: its window and tab stay, by the next one.
        h.app.open("p");
        h.app.got(state(leaf("q"), vec![json!({ "id": "x", "root": leaf("t") })]));
        h.app.follow();
        h.settle();
        assert_eq!((h.app.open.as_deref(), &h.app.tabs[..]), (Some("q"), &["q".to_string(), "t".to_string()][..]));
        assert!(h.find(Role::Splitter, "左右的分隔線").is_none());
    }

    #[test]
    fn it_is_split_by_its_button_and_by_its_keys() {
        let mut h = split();
        h.app.got(state(leaf("p"), vec![]));
        h.app.follow();
        h.settle();
        h.click(Role::Button, "左右分割");
        h.settle();
        h.shortcut(shortcut("g"));
        h.settle();
        assert_eq!(sent(&h, "panel_split"), [json!({ "t": "panel_split", "panel": "p", "dir": "row", "kind": "workspace" })]);
        h.shortcut(keys()[1]);
        h.settle();
        h.shortcut(shortcut("t"));
        h.settle();
        assert_eq!(sent(&h, "panel_split")[1], json!({ "t": "panel_split", "panel": "p", "dir": "column", "kind": "terminal" }));
        // The new one is gone to once it is there.
        h.app.got(state(json!({ "id": "n", "dir": "column", "children": [leaf("p"), leaf("t")], "sizes": [0.5, 0.5] }), vec![]));
        h.app.follow();
        h.settle();
        assert_eq!((h.app.open.as_deref(), h.app.tabs.len()), (Some("t"), 1));
        // What is beside a chat stays with it while the terminal is in use.
        h.app.open("p");
        h.app.materials = Some(crate::materials::Tab::All);
        h.app.open("t");
        h.settle();
        assert!(h.find(Role::Splitter, "素材的寬度").is_some());
    }

    /// Where a tab is, by the words on it.
    fn tab(h: &Harness<Window>, name: &str) -> (f32, f32) {
        let r = h.all(Role::Label).into_iter().filter(|e| e.name() == Some(name)).map(|e| e.rect()).filter(|r| r.x > 280.0).min_by(|a, b| a.y.total_cmp(&b.y)).unwrap();
        (r.x + 5.0, r.y + r.h / 2.0)
    }

    fn beside() -> Value {
        json!({ "type": "split", "id": "out", "dir": "row", "children": [leaf("p"), leaf("t")], "sizes": [0.5, 0.5] })
    }

    /// A chat with a sub-window beside a terminal, and another chat.
    fn two() -> Harness<Window> {
        let mut h = split();
        h.app.got(json!({ "t": "state", "state": { "panels": {
            "p": { "kind": "workspace", "title": "dev" }, "q": { "kind": "workspace", "title": "review" }, "t": { "kind": "terminal", "title": "shell" }, "u": { "kind": "terminal", "title": "a very long name of a sub-window", "from": "p" }, "v": { "kind": "terminal", "title": "tests", "from": "p" }
        }, "sessions": [{ "id": "s", "name": "Recursion", "windows": [{ "id": "w", "root": beside(), "focus": "p" }, { "id": "y", "root": leaf("q") }, { "id": "x", "root": leaf("u") }, { "id": "z", "root": leaf("v") }] }] } }));
        h.app.follow();
        h.app.open("q");
        h.app.open("p");
        h.settle();
        assert_eq!(h.app.tabs, ["p", "q"]);
        h
    }

    #[test]
    fn the_line_goes_to_the_top_and_each_side_has_its_tab() {
        let mut h = two();
        let edge = h.find(Role::Splitter, "左右的分隔線").unwrap().rect();
        assert!(edge.y < 1.0 && edge.h > 750.0, "{edge:?}");
        assert!(tab(&h, "review").0 < edge.x && tab(&h, "shell").0 > edge.x);
        assert!((tab(&h, "dev").1 - tab(&h, "shell").1).abs() < 2.0, "on one line");
        // Its materials are over the chat alone.
        let all: Vec<_> = h.all(Role::Button).into_iter().filter(|e| e.name() == Some("素材：討論串、文件、任務、投票")).map(|e| e.rect()).collect();
        assert!(all.len() == 1 && all[0].right() <= edge.x, "{all:?}");
        assert!(h.find(Role::Button, "關閉這個聊天").is_none());
        picture(&mut h, "split-subs");
        h.click(Role::Button, "關閉 shell");
        h.frame();
        assert_eq!(sent(&h, "panel_close"), [json!({ "t": "panel_close", "panel": "t" })]);
    }

    #[test]
    fn a_sub_window_takes_its_chats_place_and_what_is_beside_it_stays() {
        let mut h = two();
        h.app.acts.push(Act::Open("u".into()));
        h.settle();
        assert_eq!(h.app.open.as_deref(), Some("u"));
        assert!(h.find(Role::Splitter, "左右的分隔線").is_some() && h.find(Role::Label, "在左邊的回答").is_none());
        picture(&mut h, "split-sub-open");
        // The terminal in use, it is still there; its chat's tab goes back to the chat.
        let at = tab(&h, "shell");
        h.click_at(at);
        h.settle();
        assert_eq!((h.app.open.as_deref(), h.app.shown_at("p").as_str()), (Some("t"), "u"));
        let at = tab(&h, "dev");
        h.click_at(at);
        h.settle();
        assert_eq!((h.app.open.as_deref(), h.app.shown_at("p").as_str()), (Some("p"), "p"));
        assert!(h.find(Role::Label, "在左邊的回答").is_some());
        // Closed, its chat is there again.
        h.app.open("u");
        h.app.got(state(beside(), vec![json!({ "id": "y", "root": leaf("q") })]));
        h.app.follow();
        h.settle();
        assert_eq!(h.app.open.as_deref(), Some("p"));
    }

    #[test]
    fn sub_windows_are_as_wide_and_fold() {
        let mut h = two();
        h.app.got(state(leaf("p"), vec![json!({ "id": "x", "root": leaf("t") })]));
        h.app.got(json!({ "t": "state", "state": { "panels": { "p": { "kind": "workspace", "title": "dev" }, "u": { "kind": "terminal", "title": "a very long name of a sub-window", "from": "p" }, "v": { "kind": "terminal", "title": "tests", "from": "p" } },
            "sessions": [{ "id": "s", "name": "Recursion", "windows": [{ "id": "w", "root": leaf("p"), "focus": "p" }, { "id": "x", "root": leaf("u") }, { "id": "z", "root": leaf("v") }] }] } }));
        h.app.follow();
        h.settle();
        let (a, b) = (tab(&h, "a very long name of a sub-window").0, tab(&h, "tests").0);
        assert!((b - a - 126.0).abs() < 1.0, "{a} {b}");
        picture(&mut h, "subs");
        h.click(Role::Button, "折疊 sub-window");
        h.settle();
        assert_eq!(h.app.prefs.subs_folded, ["p"]);
        assert!(h.all(Role::Label).iter().all(|e| e.name() != Some("tests")));
        let (open, dev) = (h.get(Role::Button, "展開 sub-window").rect(), h.get(Role::Button, "收起 dev").rect());
        assert!(open.x - dev.right() < 16.0, "nothing but what unfolds them: {open:?} {dev:?}");
        picture(&mut h, "subs-away");
        h.app.open("v");
        h.settle();
        assert!(h.all(Role::Label).iter().any(|e| e.name() == Some("tests")), "the one looked at keeps its name");
        picture(&mut h, "subs-folded");
        h.click(Role::Button, "展開 sub-window");
        h.settle();
        assert!(h.app.prefs.subs_folded.is_empty());
    }

    #[test]
    fn a_part_is_carried_to_the_other_side_and_out() {
        let mut h = two();
        let at = tab(&h, "shell");
        h.press_at(at);
        h.move_to((at.0 - 30.0, at.1 + 60.0));
        h.move_to((500.0, 400.0));
        h.settle();
        assert!(h.find(Role::Label, "放開就交換位置").is_some());
        picture(&mut h, "split-carried");
        h.release_at((500.0, 400.0));
        h.settle();
        assert_eq!(sent(&h, "panel_move"), [json!({ "t": "panel_move", "panel": "t", "target": "p", "side": "center" })]);
        // The tabs go with the chat.
        h.app.got(state(json!({ "type": "split", "id": "out", "dir": "row", "children": [leaf("t"), leaf("p")], "sizes": [0.5, 0.5] }), vec![json!({ "id": "y", "root": leaf("q") })]));
        h.app.follow();
        h.settle();
        assert!(tab(&h, "shell").0 < tab(&h, "review").0 && tab(&h, "review").0 > 700.0);
        // To the empty part of the row: a window of its own.
        let at = tab(&h, "shell");
        h.press_at(at);
        h.move_to((at.0 + 40.0, at.1));
        h.move_to((600.0, at.1));
        h.release_at((600.0, at.1));
        h.settle();
        assert_eq!(sent(&h, "panel_to_window"), [json!({ "t": "panel_to_window", "panel": "t", "window": null })]);
        h.app.got(state(leaf("p"), vec![json!({ "id": "n", "root": leaf("t") }), json!({ "id": "y", "root": leaf("q") })]));
        h.app.follow();
        h.settle();
        let mut tabs = h.app.tabs.clone();
        tabs.sort();
        assert_eq!((tabs, h.app.open.as_deref()), (vec!["p".to_string(), "q".into(), "t".into()], Some("t")));
    }

    #[test]
    fn one_more_sub_window_leaves_the_names() {
        let mut h = split();
        let docs = ["任務可視化的底子", "任務的航跡", "Recursion 任務", "Recursion 畫面 mock", "待辦清單的讚和倒讚", "現在的 todo 加上讚和倒讚"];
        let give = |h: &mut Harness<Window>, n: usize| {
            let mut panels = json!({ "p": { "kind": "workspace", "title": "dev" }, "q": { "kind": "workspace", "title": "review" } });
            let mut windows = vec![json!({ "id": "w", "root": leaf("p") }), json!({ "id": "y", "root": leaf("q") })];
            for (i, d) in docs[..n].iter().enumerate() {
                panels[format!("d{i}")] = json!({ "kind": "terminal", "title": d, "from": "p" });
                windows.push(json!({ "id": format!("w{i}"), "root": leaf(&format!("d{i}")) }));
            }
            h.app.got(json!({ "t": "state", "state": { "panels": panels, "sessions": [{ "id": "s", "name": "Recursion", "windows": windows }] } }));
            h.app.follow();
        };
        give(&mut h, 5);
        h.app.open("q");
        h.app.open("p");
        h.settle();
        picture(&mut h, "subs-five");
        give(&mut h, 6);
        h.app.open("d5");
        for _ in 0..4 {
            h.frame();
        }
        picture(&mut h, "subs-six");
        h.app.model.theme = Some(Some("default-dark".into()));
        h.settle();
        picture(&mut h, "subs-six-dark");
        for d in docs {
            assert!(h.all(Role::Label).iter().any(|e| e.name() == Some(d)), "{d}");
        }
    }

    #[test]
    fn a_tab_is_carried_along_the_row_and_into_the_window() {
        let mut h = two();
        let (from, to) = (tab(&h, "review"), tab(&h, "shell"));
        h.press_at(from);
        h.move_to((from.0 + 20.0, 200.0));
        h.move_to((to.0, 740.0));
        h.settle();
        h.release_at((to.0 + 150.0, 740.0));
        h.settle();
        assert_eq!(sent(&h, "panel_to_window"), [json!({ "t": "panel_to_window", "panel": "q", "window": "w" })]);
        assert_eq!(sent(&h, "panel_move"), [json!({ "t": "panel_move", "panel": "q", "target": "t", "side": "bottom" })]);
        // On a tab of another window, a part joins it.
        let at = tab(&h, "shell");
        h.press_at(at);
        h.move_to((at.0 - 40.0, at.1));
        h.move_to(tab(&h, "review"));
        h.release_at(tab(&h, "review"));
        h.settle();
        assert_eq!(sent(&h, "panel_to_window")[1], json!({ "t": "panel_to_window", "panel": "t", "window": "y" }));
        // Windows that aren't divided change places.
        h.app.got(state(leaf("p"), vec![json!({ "id": "y", "root": leaf("q") })]));
        h.app.follow();
        h.settle();
        assert_eq!(h.app.tabs, ["p", "q"]);
        let (from, to) = (tab(&h, "review"), tab(&h, "dev"));
        h.press_at(from);
        h.move_to((from.0 - 20.0, from.1));
        h.move_to((to.0 - 20.0, to.1));
        h.release_at((to.0 - 20.0, to.1));
        h.settle();
        assert_eq!(h.app.tabs, ["q", "p"]);
    }

    #[test]
    fn a_chat_taken_off_leaves_what_is_beside_it() {
        let mut h = two();
        h.click(Role::Button, "收起 dev");
        h.settle();
        assert_eq!(h.app.open.as_deref(), Some("t"));
        assert_eq!(sent(&h, "panel_to_window"), [json!({ "t": "panel_to_window", "panel": "p", "window": null })]);
        h.app.got(state(leaf("t"), vec![json!({ "id": "n", "root": leaf("p") }), json!({ "id": "y", "root": leaf("q") })]));
        h.app.follow();
        h.settle();
        assert_eq!((&h.app.tabs[..], h.app.open.as_deref()), (&["t".to_string(), "q".into()][..], Some("t")));
    }

    #[test]
    fn each_chat_beside_another_has_its_own_materials() {
        let mut h = split();
        h.app.materials = Some(crate::materials::Tab::All);
        h.settle();
        h.app.open("q");
        h.settle();
        assert_eq!(h.all(Role::Splitter).iter().filter(|e| e.name() == Some("素材的寬度")).count(), 1);
        h.app.materials = Some(crate::materials::Tab::Docs);
        h.settle();
        assert_eq!(h.all(Role::Splitter).iter().filter(|e| e.name() == Some("素材的寬度")).count(), 2);
        h.app.open("p");
        assert_eq!(h.app.materials, Some(crate::materials::Tab::All));
    }

    #[test]
    fn an_edge_leaves_each_its_least() {
        let mut n = Node::Split { id: "a".into(), row: true, children: vec![Node::Leaf("1".into()), Node::Leaf("2".into()), Node::Leaf("3".into())], sizes: vec![0.4, 0.4, 0.2] };
        assert_eq!(n.drag("a", 1, 0.0).unwrap(), [0.06, 0.74, 0.2]);
        assert!(n.drag("b", 1, 0.5).is_none());
    }
}
