//! The map of a chat, at its right: what the human said in it and what came of each, under what it
//! was about, to go back to. Only of what isn't put away. The daemon makes it (matters.rs): the
//! window has the latest messages alone.
use crate::find::Jump;
use crate::icons;
use crate::look::{clock, tool, Look};
use crate::model::Chat;
use crate::sys::time::{Duration, Instant};
use crate::view::Window;
use cpui::Ui;
use serde::Deserialize;
use serde_json::json;

/// Not answered by then: asked again.
const LOST: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Point {
    pub id: String,
    pub seq: u64,
    pub ts: u64,
    pub text: String,
    pub topic: String,
    /// What came of it.
    pub summary: String,
}

/// The one gone to: the one read, wherever in sight it came to be, till it is out of sight.
pub struct Gone {
    pub id: String,
    seq: u64,
    /// In Parallel, the card it is in, once it is found.
    pub card: Option<String>,
}

/// What a map was asked for by: with another, it may be another.
type Key = (String, Option<u64>, Vec<u64>, usize);

#[derive(Default)]
pub struct State {
    asked: Option<(Key, Instant)>,
    /// What the map shown is of.
    of: Option<Key>,
    pub gone: Option<Gone>,
    /// The number of the message that is read.
    reading: Option<u64>,
    /// The line marked, which the list was moved to.
    shown: Option<usize>,
}

impl State {
    /// The one of the points that is marked, by its number.
    #[cfg(test)]
    pub fn line(&self, points: &[Point]) -> Option<u64> {
        self.reading.and_then(|seq| points.iter().rfind(|p| p.seq <= seq)).map(|p| p.seq)
    }

    /// Told by the chat what is read in it, and whether the one gone to is in sight, or on its
    /// way; whether that is something else than it was.
    pub fn reads(&mut self, seq: Option<u64>, there: bool) -> bool {
        if !there {
            self.gone = None;
        }
        let now = self.gone.as_ref().map(|g| g.seq).or(seq);
        std::mem::replace(&mut self.reading, now) != now
    }
}

/// What the map of a chat depends on: what the human said last, since when each agent is at rest
/// (what came of it is told at the end of a turn), and what was put away.
fn key(panel: &str, chat: &Chat) -> Key {
    let said = chat.messages.iter().rev().find(|m| m.from == "you").map(|m| m.seq);
    (panel.into(), said, chat.members.iter().map(|m| if m.status == "idle" { m.status_at } else { 0 }).collect(), chat.recaps.len())
}

impl Window {
    fn ask_map(&mut self, ui: &mut Ui<'_>, panel: &str, chat: &Chat) {
        let (key, map) = (key(panel, chat), &mut self.mat.map);
        if map.of.as_ref() == Some(&key) || self.model.no_maps {
            return;
        }
        if let Some((of, since)) = &map.asked {
            if self.model.mapped.remove(panel) {
                map.of = Some(of.clone());
                map.asked = None;
                return ui.request_repaint();
            }
            let left = LOST.saturating_sub(since.elapsed());
            if !left.is_zero() {
                return ui.request_repaint_after(left);
            }
        }
        self.model.mapped.remove(panel);
        map.asked = Some((key, Instant::now()));
        self.send(json!({ "t": "ws_map", "panel": panel }));
    }

    pub fn map(&mut self, ui: &mut Ui<'_>, panel: &str, chat: &Chat, l: Look) {
        self.ask_map(ui, panel, chat);
        ui.row().w_fill().h(35).px(12).items_center().children(|ui| {
            ui.text(tr!("地圖")).text_size(13).font_semibold();
            ui.spacer();
            if tool(ui, icons::CLOSE, tr!("關閉地圖"), false).clicked() {
                self.materials = None;
            }
        });
        ui.column().w_fill().h(1).bg(l.line).children(|_| {});
        let points = self.model.maps.get(panel).map_or(&[][..], |p| p);
        if points.is_empty() {
            let none = if self.model.no_maps { tr!("背景程式還是舊版，更新後就看得到地圖") } else if self.mat.map.of.is_some() { tr!("這段聊天還沒有主題可以列。agent 回覆後，說過的事會出現在這裡。") } else { "" };
            ui.column().w_fill().pt(24).px(20).items_center().children(|ui| drop(ui.text(none).text_size(12.5).text_color(l.dim)));
            return;
        }
        let here = self.mat.map.reading.map(|seq| points.partition_point(|p| p.seq <= seq).saturating_sub(1));
        let mut go = None;
        let list = ui.key(("map", panel), |ui| ui.list(points.len()).fill().estimated_row_height(56).stick_to_end().show(|ui, i| {
            let p = &points[i];
            ui.column().w_fill().px(8).when(i + 1 == points.len(), |c| c.pb(16)).children(|ui| {
                if !p.topic.is_empty() && (i == 0 || points[i - 1].topic != p.topic) {
                    ui.row().w_fill().px(8).pt(if i == 0 { 10 } else { 16 }).pb(3).gap(8).items_center().children(|ui| {
                        ui.text(&p.topic).text_size(18).font_semibold().text_color(l.dim).truncate().w_fill();
                        ui.text(clock(p.ts)).text_size(12.5).text_color(l.dim);
                    });
                }
                let on = here == Some(i);
                let (_, r) = ui.column().w_fill().px(8).py(6).gap(2).rounded(7).when(on, |r| r.bg(l.sel)).when(!on, |r| r.hover(|s| s.bg(l.lit(0.5)))).children_with_response(|ui| {
                    ui.text(&p.text).text_size(14).truncate().w_fill();
                    if !p.summary.is_empty() {
                        ui.text(&p.summary).text_size(12.5).text_color(l.dim).truncate().w_fill();
                    }
                });
                if r.clicked() {
                    go = Some(i);
                }
            });
        }));
        // The list goes along as the chat is read; not when a line of it was pressed.
        if here.is_some() && self.mat.map.shown != here {
            if let Some(i) = here.filter(|_| self.mat.map.gone.is_none()) {
                ui.scroll_to_row(&list, i);
            }
            self.mat.map.shown = here;
        }
        if let Some(p) = go.and_then(|i| points.get(i)) {
            self.mat.map.gone = Some(Gone { id: p.id.clone(), seq: p.seq, card: None });
            self.mat.map.reading = Some(p.seq);
            self.find.jump = Some(Jump { panel: panel.into(), id: p.id.clone(), seq: p.seq, top: true, drawn: None });
            // The chat was drawn before it.
            ui.request_repaint();
        }
    }
}
