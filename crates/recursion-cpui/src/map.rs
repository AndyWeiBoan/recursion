//! The map of a chat, at its right: what the human said in it and what came of each, under what it
//! was about, down a line of time, to go back to. Only of what isn't put away. The daemon makes it (matters.rs): the
//! window has the latest messages alone.
use crate::find::Jump;
use crate::icons;
use crate::look::{clock, day, today, tool, Look};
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
    /// The topics opened or shut by hand, by the number of their first; the others are open while read.
    hand: std::collections::HashMap<u64, bool>,
    /// The one told whole, by its number.
    whole: Option<u64>,
}

/// What was said of one topic in a row: the points from one up to another.
type Part = std::ops::Range<usize>;

/// A point with no topic yet goes with those before it.
fn parts(points: &[Point]) -> Vec<Part> {
    let mut all: Vec<Part> = vec![];
    for (i, p) in points.iter().enumerate() {
        match all.last_mut() {
            Some(a) if p.topic.is_empty() || points[a.start].topic == p.topic => a.end = i + 1,
            _ => all.push(i..i + 1),
        }
    }
    all
}

#[derive(Clone, Copy, PartialEq)]
enum Row {
    Day(usize),
    /// A topic, by its place among them.
    Topic(usize),
    /// What was said, by its place among the points.
    Said(usize),
}

/// The line of time beside a row, `y` down it the dot; `up` and `down`: whether it goes on there.
fn rail(ui: &mut Ui<'_>, l: Look, y: f32, size: f32, full: bool, ink: cpui::Color, up: bool, down: bool) {
    ui.column().w(15).items_center().children(|ui| {
        ui.column().w(1.5).h(y - size / 2.0).when(up, |c| c.bg(l.line_strong)).children(|_| {});
        ui.column().w(size).h(size).rounded(size / 2.0).when(full, |c| c.bg(ink)).when(!full, |c| c.border(2, ink)).children(|_| {});
        ui.column().w(1.5).h_fill().when(down, |c| c.bg(l.line_strong)).children(|_| {});
    });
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
        let points = self.model.maps.get(panel).map_or(&[][..], |p| p);
        let here = self.mat.map.reading.map(|seq| points.partition_point(|p| p.seq <= seq).saturating_sub(1));
        let parts = parts(points);
        let at = here.unwrap_or(points.len().saturating_sub(1));
        let open: Vec<bool> = parts.iter().map(|a| self.mat.map.hand.get(&points[a.start].seq).copied().unwrap_or(a.contains(&at))).collect();
        let all = open.iter().all(|o| *o);
        ui.row().w_fill().h(35).px(12).gap(4).items_center().children(|ui| {
            ui.text(tr!("地圖")).text_size(13).font_semibold();
            ui.spacer();
            if parts.len() > 1 && ui.button(if all { tr!("全部收起") } else { tr!("全部展開") }).ghost().small().clicked() {
                self.mat.map.hand = parts.iter().map(|a| (points[a.start].seq, !all)).collect();
                ui.request_repaint();
            }
            if tool(ui, icons::CLOSE, tr!("關閉地圖"), false).clicked() {
                self.materials = None;
            }
        });
        ui.column().w_fill().h(1).bg(l.line).children(|_| {});
        if points.is_empty() {
            let none = if self.model.no_maps { tr!("背景程式還是舊版，更新後就看得到地圖") } else if self.mat.map.of.is_some() { tr!("這段聊天還沒有主題可以列。agent 回覆後，說過的事會出現在這裡。") } else { "" };
            ui.column().w_fill().pt(24).px(20).items_center().children(|ui| drop(ui.text(none).text_size(12.5).text_color(l.dim)));
            return;
        }
        let now = today();
        let dates: Vec<_> = parts.iter().map(|a| day(points[a.start].ts)).collect();
        let mut rows = vec![];
        for (i, a) in parts.iter().enumerate() {
            if i == 0 || dates[i - 1].0 != dates[i].0 {
                rows.push(Row::Day(i));
            }
            rows.push(Row::Topic(i));
            if open[i] {
                rows.extend(a.clone().map(Row::Said));
            }
        }
        let whole = self.mat.map.whole;
        let (mut go, mut flip) = (None, None);
        let list = ui.key(("map", panel), |ui| ui.list(rows.len()).fill().estimated_row_height(50).show(|ui, n| {
            // The line goes through a day, not from one to the next.
            let goes = |n: usize| rows.get(n).is_some_and(|r| !matches!(r, Row::Day(_)));
            let last = n + 1 == rows.len();
            ui.row().w_fill().pl(4).pr(8).when(last, |r| r.pb(16)).items_stretch().children(|ui| match rows[n] {
                Row::Day(i) => {
                    let (d, _, month, of) = dates[i];
                    let name = match now - d {
                        0 => tr!("今天").to_string(),
                        1 => tr!("昨天").into(),
                        _ => format!("{month}/{of}"),
                    };
                    ui.row().w_fill().pl(65).pt(if i == 0 { 10 } else { 16 }).pb(4).children(|ui| drop(ui.text(name).text_size(12).text_color(l.dim)));
                }
                Row::Topic(i) => {
                    let (a, first) = (&parts[i], &points[parts[i].start]);
                    let on = a.contains(&at);
                    ui.row().w(38).pt(8).items_start().justify_end().children(|ui| drop(ui.text(clock(first.ts)).text_size(12).line_height(20).text_color(l.dim)));
                    ui.column().w(8).children(|_| {});
                    rail(ui, l, 18.0, 11.0, on, if on { l.accent } else { l.dim }, goes(n - 1), goes(n + 1));
                    let (_, r) = ui.column().w_fill().ml(4).px(8).py(8).rounded(7).hover(|s| s.bg(l.lit(0.5))).children_with_response(|ui| {
                        ui.row().w_fill().gap(6).items_center().children(|ui| {
                            ui.text(if first.topic.is_empty() { tr!("沒有主題") } else { &first.topic }).text_size(15).line_height(20).font_semibold().truncate().w_fill();
                            ui.text(tr!("{} 則", a.len())).text_size(12).text_color(l.dim);
                            ui.icon(if open[i] { icons::DROPDOWN } else { icons::EXPAND }).size(14).text_color(l.dim);
                        });
                        // Shut, it tells what came of it last.
                        if !open[i] {
                            let last = points[a.clone()].iter().rev().map(|p| &p.summary).find(|s| !s.is_empty()).unwrap_or(&points[a.end - 1].text);
                            ui.text(last).text_size(12.5).text_color(l.dim).truncate().w_fill();
                        }
                    });
                    if r.clicked() {
                        flip = Some((first.seq, !open[i]));
                    }
                }
                Row::Said(i) => {
                    let (p, on) = (&points[i], here == Some(i));
                    ui.column().w(46).children(|_| {});
                    let size = if on { 8.0 } else { 5.0 };
                    rail(ui, l, 16.0, size, true, if on { l.accent } else { l.dim }, true, goes(n + 1));
                    let (_, r) = ui.column().w_fill().ml(4).px(8).py(6).gap(2).rounded(7).when(on, |r| r.bg(l.sel)).when(!on, |r| r.hover(|s| s.bg(l.lit(0.5)))).children_with_response(|ui| {
                        let cut = whole != Some(p.seq);
                        let t = ui.text(&p.text).text_size(14).w_fill();
                        drop(if cut { t.truncate() } else { t });
                        if !p.summary.is_empty() {
                            let t = ui.text(&p.summary).text_size(12.5).text_color(l.dim).w_fill();
                            drop(if cut { t.truncate() } else { t });
                        }
                    });
                    if r.clicked() {
                        go = Some(i);
                    }
                }
            });
        }));
        if let Some((seq, on)) = flip {
            self.mat.map.hand.insert(seq, on);
            ui.request_repaint();
        }
        // The list goes along as the chat is read; not when a line of it was pressed.
        if here.is_some() && self.mat.map.shown != here {
            let row = rows.iter().position(|r| Some(*r) == here.map(Row::Said)).or_else(|| rows.iter().position(|r| matches!(r, Row::Topic(i) if parts[*i].contains(&at))));
            if let Some(i) = row.filter(|_| self.mat.map.gone.is_none()) {
                ui.scroll_to_row(&list, i);
            }
            self.mat.map.shown = here;
        }
        if let Some(p) = go.and_then(|i| points.get(i)) {
            // Pressed, it is told whole; once more, cut again. Its topic stays open.
            self.mat.map.whole = (whole != Some(p.seq)).then_some(p.seq);
            // So does the one read till now: shut, it would move what was pressed away.
            for a in parts.iter().zip(&open).filter(|(a, open)| **open || go.is_some_and(|i| a.contains(&i))).map(|(a, _)| a) {
                self.mat.map.hand.insert(points[a.start].seq, true);
            }
            self.mat.map.gone = Some(Gone { id: p.id.clone(), seq: p.seq, card: None });
            self.mat.map.reading = Some(p.seq);
            self.find.jump = Some(Jump { panel: panel.into(), id: p.id.clone(), seq: p.seq, top: true, own: false, drawn: None });
            // The chat was drawn before it.
            ui.request_repaint();
        }
    }
}
