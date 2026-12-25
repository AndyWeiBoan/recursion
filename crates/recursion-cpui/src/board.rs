//! A chat's whiteboard: the app's own (ui/src/canvasEditor.html), drawn by WebKit like any page, on
//! a card over the chat that is dragged by its handle and resized from its corner
//! (ui/src/ChatCanvas.tsx).

use crate::icons;
use crate::look::{look, tool};
use crate::view::{Act, Window};
use crate::web::Of;
use cpui::{Place, Rect, Ui};
use serde_json::{json, Value};

const HANDLE: f32 = 16.0;
const LEAST: (f32, f32) = (360.0, 240.0);

/// The page of a chat's board.
pub fn page_of(panel: &str) -> String {
    format!("board:{panel}")
}

/// The editor's own ground (`--paper` there), until its page is here.
pub fn paper(ui: &Ui<'_>) -> cpui::Color {
    cpui::Color::hex(if ui.theme().is_dark() { 0x1e1f21 } else { 0xfcfcff })
}

/// Kept within the window.
fn fit([x, y, w, h]: [f32; 4], (tw, th): (f32, f32)) -> [f32; 4] {
    let (w, h) = (w.min(tw - 16.0).max(LEAST.0), h.min(th - 16.0).max(LEAST.1));
    [x.min(tw - w - 8.0).max(8.0), y.min(th - h - 8.0).max(8.0), w, h]
}

impl Window {
    /// What a page's board asked of the window.
    pub fn board_said(&mut self, ui: &mut Ui<'_>, name: &str, m: &Value) {
        let Some(panel) = name.strip_prefix("board:").map(str::to_string) else { return };
        let text = m["text"].as_str().unwrap_or_default();
        match m["what"].as_str().unwrap_or_default() {
            "request" => {
                let mut ask = json!({ "t": "canvas", "panel": panel, "request": format!("{name}#{}", m["request"].as_str().unwrap_or_default()) });
                for k in ["save", "ticket", "error"] {
                    if !m[k].is_null() {
                        ask[k] = m[k].clone();
                    }
                }
                self.acts.push(Act::Quiet(ask));
            }
            "send" => self.acts.push(Act::Send(json!({ "t": "ws_send", "panel": panel, "text": text }))),
            // It comes back as a file let in to the chat, which goes into its box.
            "png" => self.acts.push(Act::Send(json!({ "t": "image_paste", "panel": panel, "data": m["data"], "mime": "image/png" }))),
            "toast" => drop(ui.toast(text).key("board")),
            "expand" => self.board_full = !self.board_full,
            _ => {}
        }
    }

    /// What the daemon said of boards.
    pub fn board_news(&mut self) {
        for m in std::mem::take(&mut self.model.boards) {
            if m["t"] == "canvas_draw" {
                let panel = m["panel"].as_str().unwrap_or_default();
                // Only the one looked at draws; another window may have it open.
                if self.boards.contains(panel) && self.open.as_deref() == Some(panel) {
                    self.web.say(&page_of(panel), json!({ "type": "draw", "ticket": m["ticket"], "rev": m["rev"], "items": m["items"] }));
                }
            } else if let Some((name, n)) = m["request"].as_str().and_then(|r| r.rsplit_once('#')) {
                self.web.say(name, json!({ "type": "reply", "request": n, "data": m["data"] }));
            }
        }
    }

    /// Where a chat's board is, not over the whole window.
    fn board_place(&self, panel: &str, whole: (f32, f32)) -> [f32; 4] {
        let kept = self.prefs.boards.get(panel).copied().unwrap_or_else(|| {
            let (w, h) = ((whole.0 - 48.0).min(760.0), (whole.1 - 220.0).min(480.0));
            [whole.0 - w - 32.0, whole.1 - h - 180.0, w, h]
        });
        fit(kept, whole)
    }

    /// A board about to be opened: its page is made ready out of sight.
    pub fn board_soon(&mut self, ui: &mut Ui<'_>, panel: &str) {
        if !self.boards.contains(panel) && crate::web::there() {
            let [_, _, w, h] = self.board_place(panel, ui.window_size());
            self.board_page(ui, &page_of(panel), (w, h - HANDLE));
        }
    }

    pub fn board(&mut self, ui: &mut Ui<'_>, panel: &str) {
        if !self.boards.contains(panel) {
            return;
        }
        let (l, whole) = (look(ui), ui.window_size());
        let full = self.board_full;
        let [x, y, w, h] = if full { [0.0, 0.0, whole.0, whole.1] } else { self.board_place(panel, whole) };
        let bg = paper(ui);
        let mut shut = false;
        let (mut moved, mut sized) = (None, None);
        let name = page_of(panel);
        ui.key(&name, |ui| {
            // Its shadow is outside what is cut to its round corners.
            let card = ui.overlay(Place::At(x, y)).w(w).h(h).bg(bg);
            let card = if full { card } else { card.rounded(14).shadow(40, 12, cpui::Color::hex(0).alpha(0.35)) };
            card.children(|ui| {
                let inner = ui.column().fill().overflow_hidden();
                let inner = if full { inner } else { inner.rounded(14).border(1, l.line) };
                inner.children(|ui| {
                    ui.stack().w_fill().h(HANDLE).bg(l.side).children(|ui| {
                        let grip = ui.canvas(cpui::Sizing::FILL, cpui::Sizing::FILL).aria_label("拖動白板").paint(|p| {
                            let (w, h) = p.size();
                            for i in 0..6 {
                                let at = ((w / 2.0).round() - 5.0 + (i % 3) as f32 * 4.0, (h / 2.0).round() - 2.0 + (i / 3) as f32 * 4.0);
                                p.rect(Rect::new(at.0, at.1, 1.5, 1.5), l.dim);
                            }
                        });
                        if grip.hovered() || grip.pressed() {
                            ui.set_cursor(if grip.pressed() { cpui::CursorIcon::Grabbing } else { cpui::CursorIcon::Grab });
                        }
                        if grip.clicks() == 2 && grip.clicked() {
                            self.board_full = !full;
                        }
                        moved = Some(grip);
                        ui.row().fill().justify_end().items_center().pr(4).children(|ui| {
                            let mut th = ui.theme();
                            th.control_height_sm = HANDLE;
                            ui.with_theme(th, |ui| shut = tool(ui, icons::CLOSE.at(13.0), "關閉白板", false).clicked());
                        });
                    });
                    ui.stack().fill().children(|ui| {
                        ui.column().fill().children(|ui| self.sheet(ui, &name, Of::Board, l));
                        if !full {
                            ui.column().fill().justify_end().items_end().children(|ui| sized = Some(ui.canvas(12, 12).aria_label("白板的大小").paint(|_| {})));
                        }
                    });
                });
            });
        });
        if shut {
            self.boards.remove(panel);
            self.board_full = false;
        }
        let (Some(grip), Some(at)) = (moved, ui.pointer()) else { return };
        let corner = sized.filter(|c| c.hovered() || c.pressed());
        if corner.is_some() {
            ui.set_cursor(cpui::CursorIcon::ResizeNwse);
        }
        let held = if full { None } else if grip.pressed() { Some(false) } else { corner.filter(|c| c.pressed()).map(|_| true) };
        match (held, self.board_held) {
            (Some(size), Some((from, was))) => {
                let (dx, dy) = (at.0 - from.0, at.1 - from.1);
                let [x, y, w, h] = was;
                if (dx, dy) != (0.0, 0.0) {
                    let to = if size { [x, y, w + dx, h + dy] } else { [x + dx, y + dy, w, h] };
                    self.prefs.boards.insert(panel.into(), fit(to, whole));
                }
            }
            (Some(_), None) => self.board_held = Some((at, [x, y, w, h])),
            (None, _) => self.board_held = None,
        }
    }

    /// How the page of a board looks, and who it can be sent to.
    pub fn board_host(&self, ui: &Ui<'_>, name: &str) -> Value {
        let chat = name.strip_prefix("board:").and_then(|p| self.model.chats.get(p));
        let old = |id: &str| self.model.accounts.iter().flatten().any(|a| a.id == id && a.expired.is_some());
        let agents: Vec<&str> = chat.into_iter().flat_map(|c| &c.members).filter(|m| !m.passing() && !m.muted && !old(&m.account)).map(|m| m.alias.as_str()).collect();
        json!({ "light": !ui.theme().is_dark(), "full": self.board_full, "agents": agents, "everyone": format!("everyone（{} 位）", agents.len()) })
    }
}
