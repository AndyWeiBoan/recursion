//! A window divided among several panels (ui/src/Layout.tsx): the one in use is `Window::open`, and
//! what the others' boxes to write in were at waits beside it.
use crate::look::{look, tool};
use crate::model::{Entry, Kind, Node};
use crate::view::{shortcut, Act, Prefs, Window};
use crate::icons;
use cpui::{Response, Shortcut, Sizing, Ui};
use serde_json::json;

/// How wide a divider takes the pointer; its line is in the middle.
const EDGE: f32 = 5.0;

/// What there is one of for each chat on screen.
#[derive(Default)]
pub struct Pane {
    pub mention: crate::composer::Mention,
    pub typing: bool,
    pub tall: bool,
    pub formats: bool,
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
    /// The panels on screen: those of the window `panel` is in.
    pub fn beside(&self, panel: &str) -> Vec<String> {
        let split = self.entry(panel).and_then(|e| self.model.splits.get(&e.window));
        split.map_or_else(|| vec![panel.to_string()], |n| n.panels().into_iter().map(str::to_string).collect())
    }

    pub fn is_split(&self, panel: &str) -> bool {
        self.entry(panel).is_some_and(|e| self.model.splits.contains_key(&e.window))
    }

    pub fn together(&self, a: &str, b: &str) -> bool {
        a == b || self.entry(a).zip(self.entry(b)).is_some_and(|(a, b)| a.window == b.window)
    }

    /// Where one was in the window a tab or a row is of.
    pub fn last_in(&self, lead: &str) -> String {
        let last = self.entry(lead).and_then(|e| self.spots.get(&e.window)).filter(|p| self.together(p, lead));
        last.map_or(lead, |p| p).to_string()
    }

    /// The chat whose materials are shown: the one in use, or else the one last in use beside it.
    pub fn mat_chat(&self) -> Option<String> {
        let open = self.open.as_ref()?;
        if self.is_chat(open) {
            return Some(open.clone());
        }
        let there = self.beside(open);
        self.recent.iter().rev().chain(&there).find(|p| there.contains(p) && self.is_chat(p)).cloned()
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
        if let Some(w) = self.entry(panel).map(|e| e.window.clone()) {
            self.spots.insert(w, panel.into());
        }
    }

    fn swap(&mut self, p: &mut Pane) {
        std::mem::swap(&mut self.mention, &mut p.mention);
        std::mem::swap(&mut self.typing, &mut p.typing);
        std::mem::swap(&mut self.tall, &mut p.tall);
        std::mem::swap(&mut self.formats, &mut p.formats);
    }

    /// What is open, alone or beside others.
    pub fn panes(&mut self, ui: &mut Ui<'_>) {
        let split = self.open.as_ref().and_then(|o| self.entry(o)).map(|e| e.window.clone()).and_then(|w| Some((self.model.splits.get(&w)?.clone(), w)));
        match split {
            Some((node, window)) => self.node(ui, &node, &window),
            None => {
                self.panes.clear();
                self.pane(ui, self.open.clone());
            }
        }
    }

    fn node(&mut self, ui: &mut Ui<'_>, node: &Node, window: &str) {
        let Node::Split { id, row, children, sizes } = node else {
            return node.panels().first().map_or((), |p| self.framed(ui, p));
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
                        ui.column().fill().overflow_hidden().children(|ui| self.node(ui, child, window));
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

    /// One of several, under a line that says which it is.
    fn framed(&mut self, ui: &mut Ui<'_>, panel: &str) {
        let Some(c) = self.entry(panel).cloned() else { return };
        let used = self.open.as_deref() == Some(panel);
        let (_, r) = ui.column().fill().overflow_hidden().children_with_response(|ui| {
            self.pane_head(ui, &c, used);
            if used {
                return self.pane(ui, Some(panel.into()));
            }
            // As if it were the one in use, for as long as it is drawn.
            let mut own = self.panes.remove(panel).unwrap_or_default();
            self.swap(&mut own);
            self.pane(ui, Some(panel.into()));
            self.swap(&mut own);
            self.panes.insert(panel.into(), own);
        });
        let input = ui.input();
        if !used && r.hovered() && (input.pressed || input.secondary) || !used && input.pressed && r.pressed() {
            self.acts.push(Act::Use(panel.into()));
        }
    }

    fn pane_head(&mut self, ui: &mut Ui<'_>, c: &Entry, used: bool) {
        let l = look(ui);
        let ink = if used { ui.theme().foreground } else { l.dim };
        let (_, r) = ui.row().w_fill().h(30).pl(12).pr(6).gap(6).items_center().children_with_response(|ui| {
            ui.icon(c.icon()).size(14).text_color(ink);
            ui.text(&c.title).text_size(12.5).text_color(ink).truncate();
            ui.spacer();
            self.split_tools(ui, &c.panel, 15.0);
            if tool(ui, icons::CLOSE.at(15.0), &tr!("關閉 {}", c.title), false).clicked() {
                self.acts.push(crate::side::close(&self.model, &c.panel, &c.title));
            }
        });
        ui.context_menu(&r).children(|ui| {
            if ui.menu_item(tr!("移到自己的分頁")).clicked() {
                self.acts.push(Act::Send(json!({ "t": "panel_to_window", "panel": c.panel, "window": null })));
            }
            crate::side::term_menu(ui, &mut self.acts, &self.model, c);
        });
        ui.column().w_fill().h(1).bg(l.line).children(|_| {});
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
            if let Some((kind, panel)) = kind.zip(self.open.clone()) {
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
        let mut h = Harness::with(Setup::new().size(1200, 760).theme(crate::look::theme(crate::look::palette("default-dark").unwrap())), w);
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
        assert!(h.find(Role::Button, "關閉 under").is_some());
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
        // Its tab goes back to where one was.
        h.app.open("u");
        h.settle();
        let tab = h.all(Role::Label).into_iter().filter(|e| e.name() == Some("dev")).map(|e| e.rect()).min_by(|a, b| a.y.total_cmp(&b.y)).unwrap();
        h.click_at((tab.x + 5.0, tab.y + tab.h / 2.0));
        h.settle();
        assert_eq!(h.app.open.as_deref(), Some("q"));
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
        h.app.materials = Some(crate::materials::Tab::All);
        h.settle();
        assert!(h.find(Role::Splitter, "素材的寬度").is_some());
    }

    #[test]
    fn an_edge_leaves_each_its_least() {
        let mut n = Node::Split { id: "a".into(), row: true, children: vec![Node::Leaf("1".into()), Node::Leaf("2".into()), Node::Leaf("3".into())], sizes: vec![0.4, 0.4, 0.2] };
        assert_eq!(n.drag("a", 1, 0.0).unwrap(), [0.06, 0.74, 0.2]);
        assert!(n.drag("b", 1, 0.5).is_none());
    }
}
