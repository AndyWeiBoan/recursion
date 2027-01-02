//! When a project's agents were on what, a chat at a time: a lane an agent, a bar a stretch of work
//! for one matter; under it what there was, and at the right one's details.

use super::matters::At;
use super::project::{answers, lasted, when, Page};
use super::projects::{edge, faces};
use super::{everyone, Of, Report, State};
use crate::icons;
use crate::look::{avatar, clock, color_of, day, dot, now, slide, today, zone, Look};
use crate::sys::time::{Duration, Instant};
use crate::view::{Act, Window};
use cpui::{Color, Font, FontKind, FontWeight, Key, Rect, Sizing, Ui};
use serde::Deserialize;
use serde_json::json;
use std::collections::{HashMap, HashSet};

/// The page needs this much for the chart beside the details; how wide those are.
pub(super) const BOTH: f32 = 980.0;
pub(super) const SIDE: f32 = 420.0;
/// How often what is on screen is asked for again: a chart; the documents of a whole project.
const EVERY: [Duration; 2] = [Duration::from_secs(3), Duration::from_secs(10)];
/// No stretch of work is longer.
const LONGEST: u64 = 7 * 86_400_000;
const HOUR: f64 = 3_600_000.0;
/// Hours with nothing in them, from this many on, are a narrow gap.
const SILENT: f64 = 1.5;
const GAP: f32 = 92.0;
/// A lane, its bar, and what is over the first one.
const LANE: f32 = 60.0;
const BAR: f32 = 36.0;
const TOP: f32 = 58.0;
/// The names before the lanes; only the marks where it is narrow.
const NAMES: [f32; 2] = [54.0, 168.0];
const NARROW: f32 = 620.0;
/// A bar shorter than this is solid; than this, without its name in it.
const SOLID: f32 = 17.0;
const NAMED: f32 = 64.0;
const ROWS: usize = 9;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub(super) struct Span {
    at: u64,
    to: u64,
    from: String,
    key: String,
    topic: String,
    going: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub(super) struct Doc {
    pub(super) id: String,
    pub(super) title: String,
    pub(super) at: u64,
}

/// A turn of the matter asked for.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Turn {
    from: String,
    msg: String,
    at: u64,
    going: bool,
    took: u64,
    title: String,
    summary: String,
    steps: Vec<super::matters::Step>,
    asked: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub(super) struct Chat {
    pub(super) panel: String,
    spans: Vec<Span>,
    pub(super) docs: Vec<Doc>,
    turns: Vec<Turn>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Which {
    panel: String,
    key: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub(super) struct Times {
    mark: String,
    pub(super) chats: Vec<Chat>,
    of: Option<Which>,
}

impl Times {
    /// What is known of other chats stays.
    pub(super) fn with(mut self, was: Option<Times>) -> Times {
        // Times that can't be would be hours without end.
        let now = now();
        for c in &mut self.chats {
            c.spans.retain(|s| s.at > 0 && s.at <= now + LONGEST);
            for s in &mut c.spans {
                // One still going is drawn up to now.
                s.at = if s.going { s.at.max(now.saturating_sub(LONGEST)) } else { s.at };
                s.to = s.to.clamp(s.at, s.at + LONGEST);
            }
        }
        let old = was.map_or_else(Vec::new, |w| w.chats);
        let more: Vec<Chat> = old.into_iter().filter(|o| !self.chats.iter().any(|c| c.panel == o.panel)).collect();
        self.chats.extend(more);
        self
    }
}

/// Which chats, and the matter whose turns.
pub type Asked = (Vec<String>, Option<(String, String)>);

#[derive(Debug, Clone, Default)]
pub(super) struct Chart {
    /// The chat the chart was drawn of, how far it was scrolled, and whether that was its end.
    of: String,
    pub(super) off: f32,
    end: bool,
    /// It was just opened, and isn't at its end yet.
    opens: bool,
    /// What was picked elsewhere is brought into sight.
    pub(super) aim: bool,
    /// The matter under the pointer.
    over: Option<String>,
    all: bool,
    /// What the details take of the page's width, and of which matter they are or were.
    taken: f32,
    last: Option<String>,
    /// Turns folded or unfolded by the human.
    hand: HashMap<String, bool>,
}

/// Hours side by side, from one stretch of work to the next.
struct Part {
    from: f64,
    to: f64,
    x: f32,
    /// The silence after it, and where it is drawn.
    gap: Option<(f64, f32)>,
}

struct Axis {
    parts: Vec<Part>,
    /// How wide an hour is, and all of it.
    hour: f32,
    wide: f32,
    end: f64,
}

impl Axis {
    fn new(spans: &[Span], live: Option<u64>, room: f32) -> Axis {
        let shift = zone() as f64 * 60_000.0;
        let half = |t: f64| ((t + shift) / HOUR * 2.0).floor() / 2.0 * HOUR - shift;
        let mut all: Vec<(f64, f64)> = spans.iter().map(|s| (s.at as f64, s.to.max(s.at) as f64)).collect();
        all.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut stretches: Vec<(f64, f64)> = vec![];
        for (at, to) in all {
            let at = half(at);
            match stretches.last_mut().filter(|p| at - p.1 < SILENT * HOUR) {
                Some(p) => p.1 = p.1.max(to),
                None => stretches.push((at, to)),
            }
        }
        if let (Some(now), Some(p)) = (live, stretches.last_mut()) {
            p.1 = p.1.max(now as f64);
        }
        let end = stretches.last().map_or(0.0, |p| p.1);
        let tail = if live.is_some() { 60.0 } else { 30.0 };
        let hours: f64 = stretches.iter().map(|p| (p.1 - p.0) / HOUR).sum();
        let left = room - 24.0 - tail - GAP * stretches.len().saturating_sub(1) as f32;
        let hour = (left / (hours as f32 + 0.15)).clamp(220.0, 700.0);
        let mut x = 24.0;
        let n = stretches.len();
        let parts = (0..n).map(|i| {
            let (from, last) = stretches[i];
            let next = stretches.get(i + 1).map(|p| p.0);
            let to = if next.is_some() { last + 0.12 * HOUR } else { last };
            let at = x;
            x += ((to - from) / HOUR) as f32 * hour;
            let gap = next.map(|n| (n - last, x));
            x += if gap.is_some() { GAP } else { 0.0 };
            Part { from, to, x: at, gap }
        }).collect();
        Axis { parts, hour, wide: x + tail, end }
    }

    fn part(&self, t: f64) -> Option<&Part> {
        self.parts.iter().rev().find(|p| t >= p.from).or(self.parts.first())
    }

    fn x(&self, t: f64) -> f32 {
        self.part(t).map_or(0.0, |p| p.x + ((t.min(p.to) - p.from) / HOUR) as f32 * self.hour)
    }

    /// The days, from where to where.
    fn days(&self) -> Vec<(i64, f32, f32)> {
        let shift = zone() as f64 * 60_000.0;
        let mut out: Vec<(i64, f32, f32)> = vec![];
        for p in &self.parts {
            let mut t = p.from;
            while t < p.to {
                let n = ((t + shift) / (24.0 * HOUR)).floor();
                let e = p.to.min((n + 1.0) * 24.0 * HOUR - shift);
                match out.last_mut().filter(|o| o.0 == n as i64) {
                    Some(o) => o.2 = self.x(e - 1.0),
                    None => out.push((n as i64, self.x(t), self.x(e - 1.0))),
                }
                t = e;
            }
        }
        out
    }
}

fn date(n: i64) -> String {
    match today() - n {
        0 => tr!("今天").into(),
        1 => tr!("昨天").into(),
        _ => {
            // Its noon here.
            let (_, _, m, d) = day(((n * 1440 + 720 - zone()) * 60_000) as u64);
            format!("{m}/{d}")
        }
    }
}

/// From when to when.
fn span(at: u64, to: u64) -> String {
    let end = if day(at).0 == day(to).0 { clock(to) } else { when(to) };
    tr!("{} 到 {end}", when(at))
}

/// How a matter stands, in a word.
fn word(a: &At<'_>) -> &'static str {
    match a.m.state.as_str() {
        "doing" => tr!("進行中"),
        "you" => tr!("等你回答"),
        "done" if a.m.proof => tr!("做好了"),
        "done" => tr!("已回答"),
        _ => tr!("停著"),
    }
}

fn ink(ui: &Ui<'_>, l: Look, a: &At<'_>) -> Color {
    match a.m.state.as_str() {
        "doing" => ui.theme().foreground,
        "you" => l.warn,
        _ => l.dim,
    }
}

pub(super) fn chip(ui: &mut Ui<'_>, words: &str, ink: Color) {
    ui.row().h(22).px(9).items_center().rounded(11).border(1, ink.alpha(0.32)).children(|ui| drop(ui.text(words).text_size(12).text_color(ink)));
}

/// An agent's lane: who, how it stands, and what it was on.
struct Lane<'a> {
    id: &'a str,
    alias: &'a str,
    kind: &'a str,
    works: bool,
    at: u64,
    spans: Vec<&'a Span>,
}

fn lanes<'a>(of: &'a Of, spans: &'a [Span]) -> Vec<Lane<'a>> {
    let here = everyone(&[of]);
    let mut ids: Vec<&str> = here.iter().map(|(_, r)| r.from.as_str()).collect();
    for s in spans {
        if !ids.contains(&s.from.as_str()) {
            ids.push(&s.from);
        }
    }
    ids.into_iter().map(|id| {
        let run = here.iter().find(|(_, r)| r.from == id).map(|x| x.1);
        let mut own: Vec<&Span> = spans.iter().filter(|s| s.from == id).collect();
        own.sort_by_key(|s| s.at);
        let name = of.names.get(id);
        Lane {
            id,
            alias: name.map_or("", |n| &n.alias),
            kind: name.map_or("", |n| &n.kind),
            works: run.is_some_and(|r| !r.idle()),
            at: own.last().map(|s| s.to).or(run.map(|r| r.at)).unwrap_or(0),
            spans: own,
        }
    }).collect()
}

/// A bar as it is drawn, and the words beside a short one with the room they have.
struct Bar<'a> {
    s: &'a Span,
    lane: usize,
    x: f32,
    w: f32,
    beside: Option<f32>,
}

fn bars<'a>(axis: &Axis, lanes: &[Lane<'a>]) -> Vec<Bar<'a>> {
    let mut out = vec![];
    for (lane, of) in lanes.iter().enumerate() {
        let mut told: Option<(&str, f32)> = None;
        for (i, s) in of.spans.iter().enumerate() {
            let x = axis.x(s.at as f64);
            let to = if s.going { axis.end } else { s.to as f64 };
            let next = of.spans.get(i + 1).map_or(f32::MAX, |n| axis.x(n.at as f64) - 2.0);
            let w = (axis.x(to) - x - if s.going { 0.0 } else { 2.0 }).min(next - x).max(9.0);
            let gap = axis.part(s.at as f64).and_then(|p| p.gap).map_or(f32::MAX, |g| g.1);
            let free = next.min(axis.x(axis.end) - 6.0).min(gap) - x - w;
            // Not again what the one just before it said.
            let same = told.is_some_and(|(k, at)| k == s.key && x - at < 260.0);
            let beside = (w < NAMED && free > 72.0 && !same).then_some(free - 12.0);
            told = Some((&s.key, if beside.is_some() { x } else { told.map_or(f32::MIN, |t| t.1) }));
            out.push(Bar { s, lane, x, w, beside });
        }
    }
    out
}

/// How much of an agent's colour a bar has: at rest, pointed at or picked, going.
fn parts(ui: &Ui<'_>) -> [f32; 3] {
    if ui.theme().is_dark() { [0.26, 0.40, 0.56] } else { [0.22, 0.36, 0.52] }
}

fn font(size: f32) -> Font {
    Font::new(FontKind::Ui, size)
}

/// The days, hours and silences under the bars.
fn ground(ui: &mut Ui<'_>, l: Look, axis: &Axis, lanes: usize, live: bool, (off, seen): (f32, f32)) {
    let (bg, fg) = (ui.theme().background, ui.theme().foreground);
    let high = TOP + lanes as f32 * LANE;
    let shift = zone() as f64 * 60_000.0;
    ui.row().absolute().left(0).top(0).children(|ui| drop(ui.canvas(axis.wide, high).pointer_events_none().paint(|p| {
        for i in 0..lanes {
            p.rect(Rect::new(0.0, TOP + i as f32 * LANE, axis.wide, 1.0), l.line);
        }
        for part in &axis.parts {
            let mut t = ((part.from + shift) / HOUR).ceil() * HOUR - shift;
            let mut mark = |t: f64, first: bool| {
                let x = axis.x(t);
                // Not under the "now".
                if live && (axis.end - t).abs() / HOUR * (axis.hour as f64) < 46.0 || x < off - 60.0 || x > off + seen + 60.0 {
                    return;
                }
                let words = clock(t as u64);
                let wide = p.measure(font(12.0), &words);
                p.text(font(12.0), (if first { x } else { x - wide / 2.0 }, 34.0), words, l.dim);
                if !first {
                    p.rect(Rect::new(x, TOP, 1.0, high - TOP), l.line.alpha(l.line.a * 0.7));
                }
            };
            if t - part.from > 60_000.0 {
                mark(part.from, true);
                // Its words would be on those of the next hour.
                if (t - part.from) / HOUR * (axis.hour as f64) < 60.0 {
                    t += HOUR;
                }
            }
            while t <= part.to {
                mark(t, false);
                t += HOUR;
            }
            if let Some((long, x)) = part.gap {
                let (mid, half) = (x + GAP / 2.0, TOP + (high - TOP) / 2.0);
                let mut y = TOP + 6.0;
                while y < high - 6.0 {
                    p.circle((mid, y), 1.0, 1.0, l.dim2);
                    y += 7.0;
                }
                let words = tr!("停 {} 小時", (long / HOUR).round() as i64);
                let wide = p.measure(font(12.0), &words) + 18.0;
                let pill = Rect::new(mid - wide / 2.0, half - 11.0, wide, 22.0);
                p.rounded(pill, 11.0, l.line_strong);
                p.rounded(Rect::new(pill.x + 1.0, pill.y + 1.0, wide - 2.0, 20.0), 10.0, bg);
                p.text(font(12.0), (pill.x + 9.0, half - 8.0), words, l.dim);
            }
        }
        // A day's name stays in sight while its hours go by.
        for (n, from, to) in axis.days() {
            let (f, words) = (font(13.0).weight(FontWeight::SEMIBOLD), date(n));
            let wide = p.measure(f, &words);
            p.text(f, (from.max((off + 24.0).min(to - wide)), 11.0), words, fg);
        }
    })));
}

fn now_line(ui: &mut Ui<'_>, l: Look, axis: &Axis, lanes: usize) {
    let high = TOP + lanes as f32 * LANE;
    let (words, x) = (tr!("現在"), axis.x(axis.end));
    ui.row().absolute().left(x - 30.0).top(0).children(|ui| drop(ui.canvas(60, high).pointer_events_none().paint(|p| {
        let f = font(12.0).weight(FontWeight::SEMIBOLD);
        let wide = p.measure(f, words);
        p.text(f, (30.0 - wide / 2.0, 30.0), words, l.accent);
        p.rounded(Rect::new(29.0, 48.0, 2.0, high - 48.0), 1.0, l.accent);
    })));
}

/// A turn's steps as a ring: how far it came.
fn ring(ui: &mut Ui<'_>, done: usize, of: usize, going: bool) {
    let (bg, fg) = (ui.theme().background, ui.theme().foreground);
    ui.canvas(20, 20).pointer_events_none().paint(|p| {
        let (c, r) = (10.0, 7.5);
        p.circle((c, c), r, 2.0, bg.mix(fg, 0.15));
        let ink = if going { fg } else { bg.mix(fg, 0.62) };
        let n = (40 * done / of.max(1)).min(40);
        let at = |i: usize| {
            let a = i as f32 / 40.0 * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
            (c + r * a.cos(), c + r * a.sin())
        };
        (0..n).for_each(|i| p.line(at(i), at(i + 1), 2.0, ink));
        if done == of {
            p.line((6.8, 10.3), (9.0, 12.5), 1.6, ink);
            p.line((9.0, 12.5), (13.3, 7.8), 1.6, ink);
        }
    });
}

fn steps(ui: &mut Ui<'_>, l: Look, t: &Turn) {
    let (bg, fg) = (ui.theme().background, ui.theme().foreground);
    for (i, s) in t.steps.iter().enumerate() {
        // Of a turn that is over nothing goes on.
        let state = if s.state == "doing" && !t.going { "todo" } else { &s.state };
        ui.key(i, |ui| ui.row().w_fill().py(3.5).gap(10).items_start().children(|ui| {
            ui.canvas(15, 21).pointer_events_none().paint(|p| match state {
                "done" => p.rounded(Rect::new(3.0, 6.0, 9.0, 9.0), 4.5, bg.mix(fg, 0.62)),
                "doing" => {
                    p.rounded(Rect::new(0.0, 3.0, 15.0, 15.0), 7.5, fg.alpha(0.18));
                    p.rounded(Rect::new(3.0, 6.0, 9.0, 9.0), 4.5, fg);
                }
                _ => p.circle((7.5, 10.5), 3.75, 1.5, fg.alpha(0.3)),
            });
            ui.text(&s.text).text_size(13).line_height(21).text_color(if state == "doing" { fg } else { l.dim }).w_fill();
        }));
    }
}

impl Window {
    /// What the page shows, asked for at once if that is another thing than before.
    pub(super) fn ask_times(&mut self, page: &Page) {
        if self.away.is_some() || self.model.tasks.no_times {
            return;
        }
        let Some(p) = self.model.projects.iter().find(|p| p.id == page.id) else { return };
        let (panels, of) = match &page.chat {
            Some(c) if page.times => (vec![c.clone()], page.sel.clone().map(|k| (c.clone(), k))),
            _ => (p.chats.iter().filter(|c| c.kind == crate::model::Kind::Chat).map(|c| c.panel.clone()).collect(), None),
        };
        let asks = (panels, of);
        let every = EVERY[!page.times as usize];
        let same = self.model.tasks.asked.as_ref().filter(|(a, _)| *a == asks);
        if same.is_some_and(|(_, at)| at.elapsed() < every) {
            return;
        }
        let have = self.model.tasks.times.as_ref().filter(|_| same.is_some()).map_or("", |t| &t.mark);
        self.send(json!({ "t": "task_times", "panels": asks.0, "of": asks.1, "have": have }));
        self.model.tasks.asked = Some((asks, Instant::now()));
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn times_page(&mut self, ui: &mut Ui<'_>, l: Look, st: &mut State, report: &Report, page: &mut Page, chats: &[(&str, &str)], all: &[At<'_>]) {
        let of = |panel: &str| report.chats.iter().find(|c| c.panel == panel);
        if !page.chat.as_ref().is_some_and(|p| chats.iter().any(|c| c.0 == p)) {
            // The one at work, else the one something was done in last.
            let first = chats.iter().find(|c| of(c.0).is_some_and(|o| !o.runs.is_empty())).map(|c| c.0).or(all.first().map(|a| a.panel)).or(chats.first().map(|c| c.0));
            page.chat = first.map(str::to_string);
        }
        let Some(panel) = page.chat.clone() else {
            ui.text(tr!("還沒有聊天")).text_size(13.5).text_color(l.dim);
            return;
        };
        let mine: Vec<&At> = all.iter().filter(|a| a.panel == panel).collect();
        let waits = |panel: &str| all.iter().find(|a| a.panel == panel && a.m.state == "you" && !st.matters.said.contains_key(&a.id()));
        let fg = ui.theme().foreground;
        let mut to = None;
        ui.row().w_fill().pb(12).gap(10).items_start().children(|ui| {
            ui.flow().w(Sizing::FILL).gap(6).children(|ui| for (id, title) in chats {
                let on = *id == panel;
                let runs = of(id).is_some_and(|o| !o.runs.is_empty());
                let mark = if runs { fg } else if waits(id).is_some() { l.warn } else { l.line_strong };
                ui.key(id, |ui| {
                    let (_, r) = ui.row().h(30).px(11).gap(7).items_center().rounded(8).when(on, |r| r.bg(fg.alpha(0.09))).hover(|s| s.bg(fg.alpha(0.09))).children_with_response(|ui| {
                        dot(ui, 7.0, mark);
                        ui.text(title).text_size(13).text_color(if on { fg } else { l.dim }).truncate();
                    });
                    if r.clicked() && !on {
                        to = Some(id.to_string());
                    }
                });
            });
            if ui.button(tr!("打開聊天")).outline().small().clicked() {
                self.acts.push(Act::Open(panel.clone()));
            }
        });
        if let Some(a) = waits(&panel) {
            let mut did = None;
            ui.key("ask", |ui| ui.column().w_fill().px(16).py(11).mb(12).gap(8).rounded(12).border(1, l.warn.alpha(0.45)).children(|ui| {
                ui.row().w_fill().gap(10).items_start().children(|ui| {
                    ui.text(tr!("等你回答")).text_size(13).line_height(20).font_semibold().text_color(l.warn);
                    ui.text(tr!("{}：{}", a.m.topic, a.now())).text_size(13).line_height(20).line_clamp(3).w_fill();
                });
                did = answers(ui, &mut self.acts, a);
            }));
            if let Some(did) = did {
                self.answered(st, a, did);
            }
        }
        let times = self.model.tasks.times.take();
        let told = times.as_ref().and_then(|t| t.chats.iter().find(|c| c.panel == panel));
        let mut pick: Option<String> = None;
        let mut over = None;
        match (told, of(&panel)) {
            _ if self.model.tasks.no_times => drop(ui.text(tr!("背景程式還是舊版，更新後就看得到時間圖")).text_size(13).text_color(l.dim)),
            (Some(c), Some(o)) if !c.spans.is_empty() => chart(ui, l, page, &panel, &lanes(o, &c.spans), c, &mine, (&mut pick, &mut over)),
            (Some(_), _) => drop(ui.text(tr!("最近三天沒有工作紀錄")).text_size(13).text_color(l.dim)),
            _ => drop(ui.text(tr!("載入中…")).text_size(13).text_color(l.dim)),
        }
        // What the chart has, and what isn't done.
        let keys: HashSet<&str> = told.iter().flat_map(|c| &c.spans).map(|s| s.key.as_str()).collect();
        let rows: Vec<&&At> = mine.iter().filter(|a| keys.contains(a.m.key.as_str()) || matches!(a.m.state.as_str(), "you" | "doing")).collect();
        if !rows.is_empty() {
            ui.row().w_fill().pt(24).pb(8).px(4).children(|ui| drop(ui.text(tr!("{} 件事，最近的在上面", rows.len())).tabular_nums(true).text_size(13).text_color(l.dim)));
        }
        let most = if page.chart.all { usize::MAX } else { ROWS };
        let slim = ui.available_width() < 560.0;
        for (i, a) in rows.iter().take(most).enumerate() {
            ui.key(&a.m.key, |ui| {
                if i > 0 {
                    ui.row().w_fill().px(14).children(|ui| ui.column().w_fill().h(1).bg(l.line).children(|_| {}));
                }
                let on = page.sel.as_ref() == Some(&a.m.key);
                let (_, r) = ui.row().w_fill().px(14).py(10).gap(14).items_center().rounded(10).when(on, |r| r.bg(fg.alpha(0.07))).when(!on, |r| r.hover(|s| s.bg(fg.alpha(0.04)))).children_with_response(|ui| {
                    dot(ui, 7.0, ink(ui, l, a));
                    ui.column().w(Sizing::FILL).children(|ui| {
                        ui.text(&a.m.topic).text_size(14).line_height(22).font_semibold().truncate().w_fill();
                        ui.text(a.now()).text_size(13).line_height(20).text_color(l.dim).truncate().w_fill();
                    });
                    if !slim {
                        let marks: Vec<(&str, bool)> = a.m.from.iter().map(|f| (a.kind(f), false)).collect();
                        faces(ui, 18, &marks);
                    }
                    let ink = ink(ui, l, a);
                    ui.row().min_w(64).children(|ui| drop(ui.text(word(a)).text_size(12.5).text_color(ink)));
                    if !slim {
                        ui.row().w(92).justify_end().children(|ui| drop(ui.text(when(a.m.at)).tabular_nums(true).text_size(13).text_color(l.dim)));
                    }
                });
                if r.hovered() {
                    over = Some(a.m.key.clone());
                }
                if r.clicked() {
                    pick = Some(a.m.key.clone());
                    page.chart.aim = true;
                }
            });
        }
        if rows.len() > most && ui.button(tr!("再看 {} 件", rows.len() - most)).outline().small().clicked() {
            page.chart.all = true;
        }
        self.model.tasks.times = times;
        if over != page.chart.over {
            page.chart.over = over;
            ui.request_repaint();
        }
        if let Some(k) = pick {
            page.sel = if page.sel.as_ref() == Some(&k) { None } else { Some(k) };
            ui.request_repaint();
        }
        if let Some(c) = to {
            (page.chat, page.sel, page.chart.all) = (Some(c), None, false);
            ui.request_repaint();
        }
    }

    /// The details, `wide` or in the whole page's place: slid in and out beside it.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn times_side(&mut self, ui: &mut Ui<'_>, l: Look, st: &mut State, page: &mut Page, all: &[At<'_>], wide: Option<f32>) {
        if page.sel.is_some() && ui.take_key(Key::Escape) {
            page.sel = None;
            ui.request_repaint();
        }
        let turn = ui.animate_with("side", if page.sel.is_some() { 1.0 } else { 0.0 }, slide());
        if page.sel.is_some() && page.chart.last != page.sel {
            (page.chart.last, page.chart.hand) = (page.sel.clone(), HashMap::new());
        }
        page.chart.taken = wide.map_or(0.0, |w| w * turn);
        let shown = page.sel.is_some() || turn > 0.0 && wide.is_some();
        let Some(a) = all.iter().find(|a| shown && Some(a.panel) == page.chat.as_deref() && Some(&a.m.key) == page.chart.last.as_ref()) else {
            page.chart.taken = 0.0;
            return;
        };
        match wide {
            Some(w) => ui.column().w(w * turn).h_fill().overflow_hidden().children(|ui| ui.row().w(w).h_fill().children(|ui| {
                ui.column().w(1).h_fill().bg(edge(l)).children(|_| {});
                ui.key(a.id(), |ui| self.times_one(ui, l, st, page, a));
            })),
            None => ui.key(a.id(), |ui| self.times_one(ui, l, st, page, a)),
        };
    }

    fn times_one(&mut self, ui: &mut Ui<'_>, l: Look, st: &mut State, page: &mut Page, a: &At<'_>) {
        let fg = ui.theme().foreground;
        let times = self.model.tasks.times.take();
        let told = times.as_ref().filter(|t| t.of.as_ref().is_some_and(|o| o.panel == a.panel && o.key == a.m.key)).and_then(|t| t.chats.iter().find(|c| c.panel == a.panel));
        let small = |ui: &mut Ui<'_>, words: &str| ui.row().w_fill().pt(22).pb(6).children(|ui| drop(ui.text(words).tabular_nums(true).text_size(13).text_color(l.dim)));
        let who = |ui: &mut Ui<'_>, id: &str| drop(ui.text(format!("@{}", a.alias(id))).text_size(13).font_semibold().text_color(color_of(id)).truncate());
        ui.column().w(Sizing::FILL).h_fill().children(|ui| ui.scroll().fill().children(|ui| ui.column().w_fill().px(22).pt(18).pb(30).children(|ui| {
            ui.row().w_fill().items_center().children(|ui| {
                let ink = ink(ui, l, a);
                chip(ui, word(a), ink);
                ui.spacer();
                if crate::look::tool(ui, icons::CLOSE, tr!("關閉"), false).clicked() {
                    page.sel = None;
                    ui.request_repaint();
                }
            });
            ui.row().w_fill().pt(10).children(|ui| drop(ui.text(&a.m.topic).text_size(17).line_height(25).font_semibold().selectable().w_fill()));
            let said = st.matters.said.get(&a.id()).map(|s| tr!("你回答了：{}", s.0));
            let waits = said.is_none() && a.m.state == "you";
            let words = said.unwrap_or_else(|| a.now());
            if !words.is_empty() {
                ui.row().w_fill().pt(6).children(|ui| drop(ui.text(words).text_size(13.5).line_height(21).text_color(l.fg2).selectable().w_fill()));
            }
            if waits {
                let mut did = None;
                ui.row().w_fill().pt(10).children(|ui| did = answers(ui, &mut self.acts, a));
                if let Some(did) = did {
                    self.answered(st, a, did);
                }
            }
            ui.row().w_fill().pt(14).gap(6).children(|ui| {
                if ui.button(tr!("到聊天裡看")).outline().small().clicked() {
                    self.acts.push(Act::Open(a.panel.to_string()));
                }
                let over = a.m.state == "done";
                if (!over || a.m.closed) && a.m.state != "doing" && ui.button(if over { tr!("還沒做完") } else { tr!("算做完") }).ghost().small().clicked() {
                    self.acts.push(Act::Send(json!({ "t": "matter_close", "panel": a.panel, "key": a.m.key, "over": !over })));
                    st.asked = None;
                }
            });
            let Some(c) = told else {
                small(ui, if self.model.tasks.no_times { "" } else { tr!("載入中…") });
                return;
            };
            let (lists, talks): (Vec<&Turn>, Vec<&Turn>) = c.turns.iter().partition(|t| !t.steps.is_empty());
            if !lists.is_empty() {
                small(ui, &tr!("{} 個 task，最近的在上面", lists.len()));
            }
            for (i, t) in lists.iter().enumerate() {
                let open = page.chart.hand.get(&t.msg).copied().unwrap_or(i == 0);
                ui.key(&t.msg, |ui| {
                    if i > 0 {
                        ui.column().w_fill().h(1).bg(l.line).children(|_| {});
                    }
                    let done = t.steps.iter().filter(|s| s.state == "done").count();
                    let (_, r) = ui.row().w_fill().px(8).mx(-8).py(10).gap(11).items_center().rounded(9).hover(|s| s.bg(fg.alpha(0.05))).children_with_response(|ui| {
                        ring(ui, done, t.steps.len(), t.going);
                        ui.column().w(Sizing::FILL).children(|ui| {
                            ui.text(if t.title.is_empty() { &t.steps[0].text } else { &t.title }).text_size(13.5).line_height(20).font_semibold().line_clamp(2).w_fill();
                            ui.row().gap(6).children(|ui| {
                                ui.text(format!("@{}", a.alias(&t.from))).text_size(12.5).line_height(18).text_color(color_of(&t.from)).truncate();
                                let (words, ink) = if t.going { (tr!("進行中").to_string(), fg) } else { (when(t.at), l.dim) };
                                ui.text(words).tabular_nums(true).text_size(12.5).line_height(18).text_color(ink);
                            });
                        });
                        ui.text(format!("{done}/{}", t.steps.len())).tabular_nums(true).text_size(12.5).text_color(l.dim);
                        super::folds(ui, open, l.dim);
                    });
                    if r.clicked() {
                        page.chart.hand.insert(t.msg.clone(), !open);
                        ui.request_repaint();
                    }
                    ui.fold("steps", open, slide(), |ui| ui.column().w_fill().pl(28).pb(12).children(|ui| {
                        steps(ui, l, t);
                        if !t.summary.is_empty() {
                            ui.row().w_fill().pt(8).pl(3).children(|ui| drop(ui.text(tr!("結果：{}", t.summary)).text_size(13).line_height(20).text_color(l.dim).selectable().w_fill()));
                        }
                    }));
                });
            }
            let mut by: Vec<(&str, u64)> = vec![];
            for t in &c.turns {
                match by.iter_mut().find(|b| b.0 == t.from) {
                    Some(b) => b.1 += t.took,
                    None => by.push((&t.from, t.took)),
                }
            }
            by.sort_by_key(|b| std::cmp::Reverse(b.1));
            if !by.is_empty() {
                small(ui, tr!("誰做的"));
            }
            for (id, took) in by {
                ui.key(("by", id), |ui| ui.row().w_fill().h(32).gap(10).items_center().children(|ui| {
                    avatar(ui, a.kind(id), 20);
                    who(ui, id);
                    ui.spacer();
                    ui.text(lasted(took)).tabular_nums(true).text_size(13).text_color(l.dim);
                }));
            }
            let talks: Vec<&Turn> = talks.into_iter().filter(|t| !t.summary.is_empty()).collect();
            if talks.is_empty() {
                return;
            }
            let open = page.chart.hand.get("").copied().unwrap_or(lists.is_empty());
            let (_, r) = ui.row().w_fill().h(34).mt(14).px(8).mx(-8).gap(8).items_center().rounded(9).hover(|s| s.bg(fg.alpha(0.05))).children_with_response(|ui| {
                super::folds(ui, open, l.dim);
                ui.text(tr!("其他對話 {} 則", talks.len())).tabular_nums(true).text_size(13).text_color(l.dim);
            });
            if r.clicked() {
                page.chart.hand.insert(String::new(), !open);
                ui.request_repaint();
            }
            ui.fold("talks", open, slide(), |ui| ui.column().w_fill().children(|ui| for (i, t) in talks.iter().enumerate() {
                ui.key(&t.msg, |ui| {
                    if i > 0 {
                        ui.column().w_fill().h(1).bg(l.line).children(|_| {});
                    }
                    ui.column().w_fill().py(10).gap(4).children(|ui| {
                        ui.row().w_fill().items_center().children(|ui| {
                            who(ui, &t.from);
                            ui.spacer();
                            ui.text(when(t.at)).tabular_nums(true).text_size(12.5).text_color(l.dim);
                        });
                        if let Some(asked) = t.asked.as_ref().filter(|a| !a.is_empty()) {
                            ui.row().w_fill().px(10).py(5).rounded(8).bg(fg.alpha(0.05)).children(|ui| drop(ui.text(tr!("你說：{asked}")).text_size(13).line_height(20).text_color(l.fg2).line_clamp(3).w_fill()));
                        }
                        ui.text(&t.summary).text_size(13).line_height(20).text_color(l.fg2).w_fill();
                    });
                });
            }));
        })));
        self.model.tasks.times = times;
    }
}

#[allow(clippy::too_many_arguments)]
fn chart(ui: &mut Ui<'_>, l: Look, page: &mut Page, panel: &str, lanes: &[Lane<'_>], c: &Chat, mine: &[&At<'_>], (pick, over): (&mut Option<String>, &mut Option<String>)) {
    let (bg, fg) = (ui.theme().background, ui.theme().foreground);
    // As wide as without the details: what is in it doesn't move while they slide.
    let full = (ui.available_width() + page.chart.taken).min(super::project::MOST);
    let names = NAMES[(full >= NARROW) as usize];
    let live = lanes.iter().any(|l| l.works) || c.spans.iter().any(|s| s.going);
    let axis = Axis::new(&c.spans, live.then(|| now() / 10_000 * 10_000), full - names - 2.0);
    let seen = ui.available_width() - names - 2.0;
    let (off, fresh) = (page.chart.off, page.chart.of != panel);
    let high = TOP + lanes.len() as f32 * LANE;
    let sel = page.sel.as_deref();
    let all = bars(&axis, lanes);
    let hues: Vec<Color> = lanes.iter().map(|l| color_of(l.id)).collect();
    let parts = parts(ui);
    ui.row().w_fill().items_start().rounded(12).border(1, edge(l)).overflow_hidden().children(|ui| {
        ui.column().w(names).pt(TOP).children(|ui| for (i, a) in lanes.iter().enumerate() {
            ui.key(a.id, |ui| {
                ui.column().w_fill().h(1).bg(l.line).children(|_| {});
                let (_, r) = ui.row().w_fill().h(LANE - 1.0).pl(if names > 100.0 { 18 } else { 12 }).pr(8).gap(10).items_center().children_with_response(|ui| {
                    ui.row().size(30, 30).rounded(15).center().when(a.works, |r| r.border(1.5, fg)).children(|ui| avatar(ui, a.kind, 24));
                    if names > 100.0 {
                        ui.column().w(Sizing::FILL).children(|ui| {
                            ui.text(format!("@{}", a.alias)).text_size(13.5).line_height(20).font_semibold().text_color(hues[i]).truncate().w_fill();
                            let (words, ink) = if a.works { (tr!("執行中").to_string(), fg) } else if a.at == 0 { (tr!("沒有紀錄").into(), l.dim) } else { (tr!("{} 停", when(a.at)), l.dim) };
                            ui.text(words).tabular_nums(true).text_size(12).line_height(16).text_color(ink).truncate().w_fill();
                        });
                    }
                });
                if names < 100.0 && r.hovered() {
                    ui.tooltip(&r, format!("@{}", a.alias));
                }
            });
        });
        let (_, area) = ui.key(panel, |ui| ui.scroll().flex_row().w(seen).children_with_response(|ui| ui.column().w(axis.wide).min_w(axis.wide).h(high + 10.0).children(|ui| {
            ground(ui, l, &axis, lanes.len(), live, (off, seen));
            for b in all.iter().filter(|b| fresh || b.x < off + seen + 300.0 && b.x + b.w > off - 300.0) {
                let (k, s) = (hues[b.lane], b.s);
                let y = TOP + b.lane as f32 * LANE + (LANE - BAR) / 2.0;
                let (on, hot) = (sel == Some(s.key.as_str()), page.chart.over.as_ref() == Some(&s.key));
                let faded = if sel.is_some() && !on && !hot { 0.32 } else { 1.0 };
                let solid = b.w < SOLID;
                let ink = match () {
                    _ if solid => bg.mix(k, if on || hot { 1.0 } else { 0.72 }),
                    _ if s.going => bg.mix(k, parts[2]),
                    _ => bg.mix(k, parts[(on || hot) as usize]),
                };
                ui.key((&s.from, s.at), |ui| {
                    let bar = ui.row().absolute().left(b.x).top(y).w(b.w).h(BAR).items_center().overflow_hidden().rounded(if solid { 4.0 } else if b.w < NAMED { 5.0 } else { 7.0 }).bg(ink).opacity(faded).when(on && !solid, |r| r.border(1.5, k));
                    let (_, r) = bar.children_with_response(|ui| if b.w >= NAMED {
                        // The words of a long one stay in sight too.
                        let gone = (off + 14.0 - b.x).clamp(0.0, (b.w - 90.0).max(0.0));
                        ui.row().w_fill().pl(11.0 + gone).pr(9).gap(8).items_center().children(|ui| {
                            ui.text(&s.topic).text_size(13).truncate();
                            if b.w - gone > 190.0 {
                                let to = if s.going { now() } else { s.to };
                                ui.text(lasted(to.saturating_sub(s.at))).tabular_nums(true).text_size(12).text_color(fg.alpha(0.68));
                            }
                        });
                    });
                    if r.hovered() {
                        ui.set_cursor(cpui::CursorIcon::Pointer);
                        *over = Some(s.key.clone());
                    }
                    if r.clicked() {
                        *pick = Some(s.key.clone());
                    }
                    ui.hover_card(&r).children(|ui| {
                        ui.text(&s.topic).text_size(13.5).font_semibold();
                        ui.row().gap(8).children(|ui| {
                            ui.text(format!("@{}", lanes[b.lane].alias)).text_size(12.5).font_semibold().text_color(k);
                            if let Some(a) = mine.iter().find(|a| a.m.key == s.key) {
                                ui.text(word(a)).text_size(12.5).text_color(l.dim);
                            }
                        });
                        let to = if s.going { now() } else { s.to };
                        ui.text(tr!("{}，{}", span(s.at, to), lasted(to.saturating_sub(s.at)))).tabular_nums(true).text_size(12.5).text_color(l.dim);
                    });
                    if let Some(free) = b.beside {
                        ui.row().absolute().left(b.x + b.w + 7.0).top(y + 8.0).max_w(free).opacity(faded).children(|ui| drop(ui.text(&s.topic).text_size(12.5).line_height(20).text_color(l.dim).truncate()));
                    }
                });
            }
            if live {
                now_line(ui, l, &axis, lanes.len());
            }
        })));
        // Only as the chart opens or grows: at any other time the hand would be working against it.
        let there = ui.scroll_metrics(&area);
        let was = (page.chart.off, page.chart.end);
        let grown = there.is_none_or(|m| axis.wide > m.extent + 0.5 || (m.viewport - seen).abs() > 0.5);
        let aimed = all.iter().filter(|b| page.chart.aim && sel == Some(b.s.key.as_str())).max_by(|a, b| a.x.total_cmp(&b.x));
        page.chart.opens |= fresh;
        match aimed {
            Some(b) => ui.set_scroll_offset(&area, (b.x - seen / 3.0).max(0.0)),
            None if page.chart.opens || page.chart.end && grown => ui.scroll_to_end(&area),
            None => {}
        }
        page.chart.of = panel.into();
        // One not laid out yet can't be scrolled: in the next frame then.
        if let Some(m) = there.filter(|_| !fresh) {
            (page.chart.off, page.chart.aim) = (m.offset, false);
            let last = m.offset >= m.max_offset() - 1.0;
            page.chart.opens &= !last && aimed.is_none();
            page.chart.end = aimed.is_none() && (last || page.chart.opens || page.chart.end && grown);
        }
        if was != (page.chart.off, page.chart.end) || fresh {
            ui.request_repaint();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_that_cant_be_are_no_hours_without_end() {
        let now = now();
        let span = |at: u64, to: u64, going: bool| Span { at, to, going, ..Default::default() };
        let t = Times { chats: vec![Chat { spans: vec![span(0, now, false), span(1, 1, true), span(now - 1000, now * 1000, false), span(now * 1000, now * 1000, false)], ..Default::default() }], ..Default::default() }.with(None);
        let spans = &t.chats[0].spans;
        assert_eq!(spans.len(), 2);
        let axis = Axis::new(spans, Some(now), 900.0);
        assert!(axis.days().len() < 20 && axis.wide < 100_000.0, "{}", axis.wide);
    }
}
