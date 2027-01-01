//! Home's Dashboard (ui/src/Dashboard*.tsx): what the agents used, what they did for each
//! other, how their tools fared and the mistakes made; and what their worktrees take, for Settings. The numbers are the daemon's.

use crate::icons;
use crate::look::{ago, avatar, date, look, now, tool, zone, Look};
use crate::settings::choose;
use crate::view::{Act, Window};
use cpui::{Color, Font, Motion, Rect, Response, Sizing, Ui};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use crate::sys::time::{Duration, Instant};

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Sum {
    tokens: u64,
    cost: f64,
    unpriced: u64,
    turns: u64,
    cache_rate: Option<f64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Bucket {
    at: u64,
    by: HashMap<String, u64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct ByChat {
    panel: String,
    title: String,
    place: String,
    open: bool,
    asked: u64,
    per_msg: Option<u64>,
    context: Option<f64>,
    why: Vec<String>,
    sum: Sum,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct ByModel {
    model: String,
    turns: u64,
    avg_in: u64,
    avg_out: u64,
    avg_ms: Option<u64>,
    cost_per_turn: Option<f64>,
    priced: u64,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Why {
    k: String,
    n: u64,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Top {
    panel: String,
    msg: String,
    text: String,
    title: String,
    place: String,
    open: bool,
    to: Vec<String>,
    turns: u64,
    tokens: u64,
    why: Vec<Why>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Usage {
    days: u64,
    session: Option<String>,
    bucket: String,
    total: Sum,
    prev: Sum,
    asked: u64,
    per_msg: Option<u64>,
    series: Vec<Bucket>,
    chats: Vec<ByChat>,
    models: Vec<ByModel>,
    top: Vec<Top>,
    team: Team,
}

/// What masters had other agents do (empty from a daemon that doesn't count it yet).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Team {
    all: Helped,
    /// What the masters themselves took for the questions they asked others for.
    own: Helped,
    sorts: Vec<BySort>,
    agents: Vec<ByHelper>,
    series: Vec<Bucket>,
    list: Vec<Help>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Helped {
    n: u64,
    answered: u64,
    failed: u64,
    cancelled: u64,
    fresh: u64,
    cached: u64,
    ms: u64,
    each: Option<Each>,
}

/// What one that was answered took on average.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Each {
    fresh: u64,
    ms: u64,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct BySort {
    sort: String,
    sum: Helped,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct ByHelper {
    name: String,
    kind: String,
    sum: Helped,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Help {
    at: u64,
    panel: String,
    msg: String,
    open: bool,
    from: String,
    to: String,
    sort: String,
    text: String,
    state: String,
    fresh: u64,
    cached: u64,
    ms: u64,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Failure {
    at: u64,
    err: String,
    who: String,
    chat: String,
    chat_title: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Used {
    key: String,
    name: String,
    srv: String,
    calls: u64,
    fails: u64,
    refused: u64,
    rate: Option<f64>,
    views: u64,
    refs: u64,
    hits: u64,
    tok: u64,
    last: u64,
    cats: BTreeMap<String, u64>,
    errs: Vec<Failure>,
    who: Vec<(String, u64)>,
    daily: Vec<(u64, u64)>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Stats {
    days: u64,
    session: Option<String>,
    runs: String,
    kinds: HashMap<String, Vec<Used>>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Tree {
    path: String,
    branch: Option<String>,
    head: String,
    used: u64,
    bytes: u64,
    build: u64,
    merged: Option<bool>,
    state: String,
    why: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Repo {
    id: String,
    name: String,
    git: bool,
    repo: String,
    trees: Vec<Tree>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Git {
    projects: Vec<Repo>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Mistake {
    project: String,
    project_name: String,
    id: String,
    at: u64,
    chat: String,
    chat_title: String,
    chat_open: bool,
    alias: String,
    kind: String,
    text: String,
    model: String,
    lesson: String,
    group: String,
    category: String,
    msgs: Vec<u64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Lesson {
    project: String,
    id: String,
    label: String,
    at: u64,
    when: String,
    off: bool,
    group: String,
    category: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Mistakes {
    project: Option<String>,
    mistakes: Vec<Mistake>,
    lessons: Vec<Lesson>,
}

/// The answers, each with when it came.
#[derive(Default)]
pub struct Reports {
    pub usage: Option<(u64, Usage)>,
    pub stats: Option<(u64, Stats)>,
    pub git: Option<(u64, Git)>,
    pub mistakes: Option<(u64, Mistakes)>,
}

/// What is looked at, kept for the next time.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pick {
    pub days: u64,
    pub session: Option<String>,
    pub tab: String,
    pub runs: String,
}

impl Default for Pick {
    fn default() -> Pick {
        Pick { days: 7, session: None, tab: "usage".into(), runs: "all".into() }
    }
}

#[derive(Default)]
pub struct State {
    /// When Settings' Storage was asked last.
    trees: Option<(Instant, u64)>,
    /// What was asked last, and when.
    asked: Option<(Pick, Instant, u64)>,
    /// What was asked last is for the human, who is shown it: not the look of each minute.
    told: bool,
    /// How often they asked, and how often it came: each has its movement.
    asks: u32,
    came: u32,
    kind: usize,
    open: Option<String>,
    query: String,
    model: String,
    by_agent: bool,
    group: Option<String>,
    category: Option<String>,
    all: bool,
}

impl State {
    /// The numbers again, at the next frame.
    pub fn again(&mut self) {
        self.asked = None;
    }
}

/// What moves to its place, and from where: numbers and bars, from none when first shown.
#[derive(Clone, Default)]
struct Slide {
    from: Vec<f64>,
    to: Vec<f64>,
    began: f32,
    round: u16,
}

/// These, on their way from what they were.
fn slide(ui: &mut Ui<'_>, to: &[f64]) -> Vec<f64> {
    if crate::look::still() {
        return to.to_vec();
    }
    let at = ui.local("slid", || 0.0f32);
    let mut new = false;
    let s = ui.local_mut("slide", || { new = true; Slide::default() }, |s| {
        if s.to != to {
            let was = s.at(at);
            s.from = if was.len() == to.len() { was } else { vec![0.0; to.len()] };
            (s.to, s.began, s.round) = (to.to_vec(), at, s.round + 1);
        }
        s.clone()
    });
    // It starts where it is first said to be.
    let goal = if new { 0.0 } else { s.round as f32 };
    let at = ui.animate_with("slides", goal, Motion::new(0.8).ease_out());
    ui.local_mut("slid", || 0.0, |x| *x = at);
    if new {
        ui.request_repaint();
    }
    s.at(at)
}

impl Slide {
    fn at(&self, at: f32) -> Vec<f64> {
        let whole = self.round as f32 - self.began;
        let part = if whole > 0.0 { ((at - self.began) / whole).clamp(0.0, 1.0) as f64 } else { 0.0 };
        if part == 1.0 {
            return self.to.clone();
        }
        self.from.iter().zip(&self.to).map(|(a, b)| a + (b - a) * part).collect()
    }
}

fn tabs() -> [(&'static str, &'static str); 4] {
    [("usage", tr!("用量")), ("team", tr!("協作")), ("tools", tr!("工具與資料")), ("errors", tr!("錯誤"))]
}
/// Below this a rate is marked.
const LOW: f64 = 0.8;

pub fn tokens(n: u64) -> String {
    match n {
        0..1000 => n.to_string(),
        1000..10_000 => format!("{:.1}k", n as f64 / 1e3),
        10_000..1_000_000 => format!("{:.0}k", n as f64 / 1e3),
        _ => format!("{:.1}M", n as f64 / 1e6),
    }
}

fn about(n: u64) -> String {
    if n == 0 { "—".into() } else { format!("≈ {}", tokens(n)) }
}

fn money(n: f64) -> String {
    if n > 0.0 && n < 0.01 { "<$0.01".into() } else { format!("${n:.2}") }
}

fn pct(n: Option<f64>) -> String {
    n.map_or("—".into(), |n| format!("{:.0}%", n * 100.0))
}

/// 12345 as 12,345.
pub fn num(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 { format!("−{out}") } else { out }
}

fn size(b: u64) -> String {
    match b {
        0 => "—".into(),
        1..1_000_000_000 => format!("{:.0} MB", b as f64 / 1e6),
        _ => format!("{:.1} GB", b as f64 / 1e9),
    }
}

fn cost(s: &Sum) -> String {
    if s.cost > 0.0 { money(s.cost) } else if s.unpriced > 0 { tr!("訂閱").into() } else { "—".into() }
}

fn or<'a>(s: &'a str, other: &'a str) -> &'a str {
    if s.is_empty() { other } else { s }
}

/// A row of words, one of them picked; true once another is.
pub fn segments(ui: &mut Ui<'_>, l: Look, names: &[&str], at: &mut usize) -> bool {
    let was = *at;
    ui.row().p(2).rounded(8).border(1, l.line).bg(l.raised).children(|ui| {
        for (i, name) in names.iter().enumerate() {
            ui.key(i, |ui| {
                let on = i == was;
                let ink = if on { ui.theme().foreground } else { l.dim };
                let (_, r) = ui.row().h(24).px(10).items_center().rounded(6).when(on, |r| r.bg(l.sel)).children_with_response(|ui| drop(ui.text(name).text_size(13).text_color(ink)));
                if r.clicked() {
                    *at = i;
                }
            });
        }
    });
    *at != was
}

/// A box that shows what is picked of a list, and opens it.
pub fn picker(ui: &mut Ui<'_>, l: Look, cur: &str, all: &[(String, String)]) -> Option<String> {
    let name = all.iter().find(|(id, _)| id == cur).or(all.first()).map_or("", |x| x.1.as_str());
    let (_, r) = ui.row().h(30).px(10).gap(6).items_center().rounded(8).border(1, l.line).bg(l.raised).hover(|s| s.bg(l.lit(0.6))).children_with_response(|ui| {
        ui.row().max_w(200).children(|ui| drop(ui.text(name).text_size(13).truncate()));
        ui.icon(icons::DROPDOWN).size(12).text_color(l.dim);
    });
    choose(ui, &r, cur, all.iter().map(|(id, n)| (id.as_str(), n.as_str(), "")))
}

fn card(ui: &mut Ui<'_>, l: Look, w: Sizing, title: &str, note: &str, f: impl FnOnce(&mut Ui<'_>)) {
    ui.column().w(w).px(16).py(14).gap(2).rounded(12).border(1, l.line).bg(l.raised).children(|ui| {
        if !title.is_empty() {
            ui.row().w_fill().pb(8).gap(8).items_center().children(|ui| {
                ui.text(title).text_size(13).font_semibold();
                ui.spacer();
                ui.text(note).text_size(11.5).text_color(l.dim);
            });
        }
        f(ui);
    });
}

/// A number with what it counts over it and more about it under it.
struct Kpi {
    name: String,
    big: String,
    /// The number it is, and how it is written: it runs to it.
    n: Option<(f64, fn(f64) -> String)>,
    ink: Option<Color>,
    under: Vec<(String, Color)>,
}

fn kpis(ui: &mut Ui<'_>, l: Look, all: Vec<Kpi>, on: Option<usize>) -> Option<usize> {
    let mut hit = None;
    let columns = if ui.available_width() > 700.0 { 4 } else { 2 };
    ui.grid_cols(columns).gap(12).children(|ui| {
        for (i, k) in all.into_iter().enumerate() {
            ui.key(i, |ui| {
                let c = ui.column().w_fill().px(16).py(14).gap(3).rounded(12).border(1, if on == Some(i) { l.accent } else { l.line }).bg(l.raised);
                let (_, r) = c.children_with_response(|ui| {
                    ui.text(&k.name).text_size(12).text_color(l.dim).truncate();
                    let ink = k.ink.unwrap_or(ui.theme().foreground);
                    // A name takes less room than a number.
                    let long = k.big.chars().count() > 9;
                    ui.row().w_fill().h(32).items_center().children(|ui| {
                        let big = k.n.map_or(k.big, |(n, show)| show(slide(ui, &[n])[0]));
                        ui.text(&big).text_size(if long { 17 } else { 24 }).font_semibold().text_color(ink).truncate();
                    });
                    ui.flow().w_fill().gap(4).children(|ui| {
                        for (t, c) in &k.under {
                            ui.text(t).text_size(11.5).text_color(*c);
                        }
                    });
                });
                if on.is_some() && r.clicked() {
                    hit = Some(i);
                }
            });
        }
    });
    hit
}

/// A column of a table: its name, its width (0: what is left), and whether it is at the right.
type Col = (&'static str, f32, bool);

fn cells(ui: &mut Ui<'_>, l: Look, cols: &[Col], shape: (f32, bool, bool), mut f: impl FnMut(&mut Ui<'_>, usize)) -> Response {
    let (h, on, hover) = shape;
    let row = ui.row().w_fill().min_h(h).px(6).py(4).gap(12).items_center().when(on, |r| r.bg(l.lit(0.6))).when(hover && !on, |r| r.hover(|s| s.bg(l.lit(0.4))));
    let (_, r) = row.children_with_response(|ui| {
        for (i, &(_, w, right)) in cols.iter().enumerate() {
            ui.key(i, |ui| {
                let c = if w > 0.0 { ui.row().w(w) } else { ui.row().w(Sizing::FILL).min_w(90) };
                let c = if right { c.justify_end() } else { c };
                c.gap(5).items_center().children(|ui| f(ui, i));
            });
        }
    });
    ui.column().w_fill().h(1).bg(l.line).children(|_| {});
    r
}

fn heads(ui: &mut Ui<'_>, l: Look, cols: &[Col]) {
    cells(ui, l, cols, (28.0, false, false), |ui, i| drop(ui.text(cols[i].0).text_size(12.5).text_color(l.dim).truncate()));
}

fn line(ui: &mut Ui<'_>, l: Look, cols: &[Col], on: bool, f: impl FnMut(&mut Ui<'_>, usize)) -> Response {
    cells(ui, l, cols, (33.0, on, true), f)
}

fn word(ui: &mut Ui<'_>, s: &str, ink: Color) {
    ui.text(s).text_size(12.5).text_color(ink).truncate();
}

fn figure(ui: &mut Ui<'_>, s: &str, ink: Color) {
    ui.text(s).mono().text_size(12).text_color(ink);
}

fn pill(ui: &mut Ui<'_>, s: &str, ink: Color, bg: Color) -> Response {
    ui.row().px(8).py(1).rounded_full().bg(bg).children_with_response(|ui| drop(ui.text(s).text_size(11).text_color(ink).truncate())).1
}

/// A thin bar, `part` of it full.
fn meter(ui: &mut Ui<'_>, l: Look, w: Sizing, part: f64) {
    let part = part.clamp(0.0, 1.0) as f32;
    let ink = if part >= 0.8 { l.err } else if part >= 0.5 { l.warn } else { l.ok };
    let part = ui.key("meter", |ui| slide(ui, &[part as f64]))[0] as f32;
    ui.canvas(w, 5).paint(|p| {
        let (w, h) = p.size();
        p.rounded(Rect::new(0.0, 0.0, w, h), 2.5, l.line);
        if part > 0.0 {
            p.rounded(Rect::new(0.0, 0.0, (w * part).max(h), h), 2.5, ink);
        }
    });
}

/// A bar of one colour, by itself.
fn bar(ui: &mut Ui<'_>, w: f32, h: f32, ink: Color) {
    ui.column().size(w.max(2.0), h).rounded(h / 2.0).bg(ink).children(|_| {});
}

/// One moment of a chart: its name, and of each kind how much.
struct Stack {
    at: String,
    parts: Vec<f64>,
}

/// Stacked bars over time, what the pointer is on told under them.
fn chart(ui: &mut Ui<'_>, l: Look, all: &[Stack], kinds: &[(String, Color)], average: bool, show: impl Fn(f64) -> String) {
    let sums: Vec<f64> = all.iter().map(|s| s.parts.iter().sum()).collect();
    let max = sums.iter().copied().fold(1.0, f64::max);
    // A few of something: the middle line is a whole number too.
    let max = if max < 100.0 { (max / 2.0).ceil() * 2.0 } else { max };
    const LEFT: f32 = 40.0;
    const TOP: f32 = 8.0;
    const LOW: f32 = 20.0;
    let mut over = None;
    let ink = ui.theme().foreground;
    let at = ui.pointer();
    let parts: Vec<f64> = all.iter().flat_map(|s| s.parts.iter().map(|v| v / max)).collect();
    let mut parts = ui.key("bars", |ui| slide(ui, &parts)).into_iter();
    ui.canvas(Sizing::FILL, 170).track_pointer().paint(|p| {
        let (w, h) = p.size();
        let font = Font::ui(10.0);
        let step = (w - LEFT - 6.0) / all.len().max(1) as f32;
        let y = |v: f64| TOP + (h - TOP - LOW) * (1.0 - (v / max) as f32);
        for f in [0.0, 0.5, 1.0] {
            let v = max * f;
            p.rect(Rect::new(LEFT, y(v).round(), w - LEFT - 6.0, 1.0), l.line);
            let s = show(v);
            let wide = p.measure(font, &s);
            p.text(font, (LEFT - 6.0 - wide, y(v) - 7.0), s, l.dim);
        }
        let r = p.response();
        if r.hovered() {
            over = at.map(|at| ((at.0 - r.rect().x - LEFT) / step).floor()).filter(|i| *i >= 0.0 && (*i as usize) < all.len()).map(|i| i as usize);
        }
        let every = all.len().div_ceil(10).max(1);
        for (i, s) in all.iter().enumerate() {
            let x = LEFT + i as f32 * step;
            if over == Some(i) {
                p.rect(Rect::new(x, TOP, step, h - TOP - LOW), ink.alpha(0.05));
            }
            let mut under = 0.0;
            for (_, (_, c)) in s.parts.iter().zip(kinds) {
                let v = parts.next().unwrap_or(0.0) * max;
                if v > 0.0 {
                    let (top, low) = (y(under + v), y(under));
                    p.rounded(Rect::new(x + step * 0.18, top, step * 0.64, (low - top - 1.0).max(1.0)), 2.0, *c);
                    under += v;
                }
            }
            if i % every == 0 {
                let wide = p.measure(font, &s.at);
                p.text(font, ((x + step / 2.0 - wide / 2.0).min(w - wide), h - 15.0), &s.at, l.dim);
            }
        }
        if average {
            let avg = y(sums.iter().sum::<f64>() / sums.len().max(1) as f64);
            let mut x = LEFT;
            while x < w - 6.0 {
                p.rect(Rect::new(x, avg, 4.0f32.min(w - 6.0 - x), 1.0), l.dim);
                x += 8.0;
            }
        }
    });
    ui.flow().w_fill().pt(4).gap(14).children(|ui| {
        for (i, (name, c)) in kinds.iter().enumerate() {
            ui.key(i, |ui| {
                ui.row().gap(5).items_center().children(|ui| {
                    ui.column().size(9, 9).rounded(2).bg(*c).children(|_| {});
                    ui.text(name).text_size(11.5).text_color(l.dim);
                });
            });
        }
        if average {
            ui.text(tr!("- - 平均")).text_size(11.5).text_color(l.dim);
        }
        if let Some(i) = over {
            let what: Vec<String> = all[i].parts.iter().zip(kinds).filter(|(v, _)| **v > 0.0).map(|(v, (n, _))| format!("{n} {}", show(*v))).collect();
            let what = if what.is_empty() { "—".into() } else { what.join(" · ") };
            ui.text(tr!("{}：{what}", all[i].at)).text_size(11.5).text_color(l.fg2);
        }
    });
}

/// The kinds of agents in the charts, by the colours the usage has them in.
const KINDS: [(&str, &str); 3] = [("claude", "Claude"), ("codex", "Codex"), ("acp", "")];

fn helper(kind: &str, l: Look) -> Color {
    match kind {
        "claude" => l.accent,
        "codex" => Color::hex(TEAL),
        _ => Color::hex(BLUE),
    }
}

/// What one time of help took on average, by who gave it: the least first.
fn each_time(ui: &mut Ui<'_>, l: Look, agents: &[ByHelper]) {
    let ink = ui.theme().foreground;
    let mut all: Vec<(&ByHelper, &Each)> = agents.iter().filter_map(|x| Some((x, x.sum.each.as_ref()?))).collect();
    all.sort_by_key(|x| x.1.fresh);
    all.truncate(7);
    if all.is_empty() {
        return nothing(ui, l, tr!("還沒有回覆過的"));
    }
    let most = |f: fn(&Each) -> u64| all.iter().map(|x| f(x.1)).max().unwrap_or(1).max(1) as f32;
    let (fresh, ms) = (most(|x| x.fresh), most(|x| x.ms));
    let cols: [Col; 3] = [("agent", 104.0, false), ("tokens", 0.0, false), (tr!("耗時"), 118.0, false)];
    heads(ui, l, &cols);
    for (x, e) in all {
        ui.key((&x.name, &x.kind), |ui| {
            let c = helper(&x.kind, l);
            line(ui, l, &cols, false, |ui, i| match i {
                0 => {
                    avatar(ui, &x.kind, 14);
                    ui.text(format_args!("@{}", or(&x.name, "agent"))).text_size(12.5).text_color(ink).truncate();
                    ui.text(format_args!("×{}", x.sum.answered)).text_size(11.5).text_color(l.dim);
                }
                1 => {
                    bar(ui, (e.fresh as f32 / fresh * 84.0).max(2.0), 8.0, c);
                    figure(ui, &tokens(e.fresh), ink);
                }
                _ => {
                    bar(ui, (e.ms as f32 / ms * 48.0).max(2.0), 8.0, c.alpha(0.55));
                    figure(ui, &crate::chat::took(e.ms / 1000 * 1000), ink);
                }
            });
        });
    }
}

/// Small bars, each day's.
fn spark(ui: &mut Ui<'_>, h: f32, days: &[Vec<(f64, Color)>]) {
    let peak = days.iter().map(|d| d.iter().map(|x| x.0).sum::<f64>()).fold(1.0, f64::max);
    let parts: Vec<f64> = days.iter().flatten().map(|x| x.0 / peak).collect();
    let mut parts = ui.key("spark", |ui| slide(ui, &parts)).into_iter();
    ui.canvas(Sizing::FILL, h).paint(|p| {
        let step = (p.size().0 / days.len().max(1) as f32).min(40.0);
        for (i, d) in days.iter().enumerate() {
            let mut low = h;
            for (_, c) in d {
                let tall = parts.next().unwrap_or(0.0) as f32 * (h - 2.0);
                low -= tall;
                if tall > 0.0 {
                    p.rect(Rect::new(i as f32 * step, low, (step - 3.0).max(1.0), tall), *c);
                }
            }
            if low == h {
                p.rect(Rect::new(i as f32 * step, h - 1.0, (step - 3.0).max(1.0), 1.0), days[0].last().map_or(Color::hex(0x888888), |x| x.1).alpha(0.3));
            }
        }
    });
}

fn sub(ui: &mut Ui<'_>, l: Look, s: &str) {
    ui.row().w_fill().pt(6).pb(2).children(|ui| drop(ui.text(s).text_size(11.5).text_color(l.dim)));
}

fn note(ui: &mut Ui<'_>, l: Look, s: &str) {
    ui.text(s).text_size(11.5).line_height(18).text_color(l.dim).w_fill();
}

fn nothing(ui: &mut Ui<'_>, l: Look, s: &str) {
    ui.column().w_fill().py(40).items_center().children(|ui| drop(ui.text(s).text_size(13).text_color(l.dim)));
}

/// The place of what is still being counted: as it will stand, so that nothing jumps.
fn bones(ui: &mut Ui<'_>, l: Look, waiting: bool) {
    // Not once it gave up waiting: nothing moves for nothing.
    let dim = if waiting && !crate::look::still() { 0.7 + 0.3 * (ui.turn(1.2) * std::f32::consts::TAU).cos() } else { 1.0 };
    let bone = |ui: &mut Ui<'_>, w: Sizing, h: f32| ui.column().w(w).h(h).rounded(5).bg(l.line_strong.alpha(0.32 * dim)).children(|_| {});
    let columns = if ui.available_width() > 700.0 { 4 } else { 2 };
    ui.grid_cols(columns).gap(12).children(|ui| {
        for i in 0..4 {
            ui.key(i, |ui| ui.column().w_fill().h(98).px(16).py(16).gap(12).rounded(12).border(1, l.line).bg(l.raised).children(|ui| {
                bone(ui, Sizing::Percent(0.5), 11.0);
                bone(ui, Sizing::Percent(0.7), 22.0);
            }));
        }
    });
    ui.column().w_fill().h(250).px(16).py(16).rounded(12).border(1, l.line).bg(l.raised).children(|ui| {
        bone(ui, Sizing::Fixed(90.0), 12.0);
        ui.row().w_fill().h(200).gap(22).items_end().children(|ui| {
            for (i, h) in [70.0, 100.0, 85.0, 125.0, 105.0, 150.0, 135.0].into_iter().enumerate() {
                ui.key(i, |ui| bone(ui, Sizing::FILL, h));
            }
        });
    });
}

/// Asks again; its mark turns while it does.
pub fn reload(ui: &mut Ui<'_>, tip: &str, turning: bool) -> bool {
    if !turning {
        return tool(ui, icons::RELOAD.at(14.0), tip, false).clicked();
    }
    let (l, at) = (look(ui), if crate::look::still() { 0.0 } else { ui.turn(1.1) } * std::f32::consts::TAU);
    ui.row().size(28, 28).center().children(|ui| { ui.canvas(14, 14).pointer_events_none().paint(|p| {
        let spot = |a: f32, r: f32| (7.0 + r * (a + at).cos(), 7.0 + r * (a + at).sin());
        let mut path = cpui::Path::new();
        path.arc((7.0, 7.0), 5.2, at, at + 5.3);
        // Its head, at the end of the arc.
        let tip = spot(5.3, 5.2);
        for by in [2.3f32, -2.0] {
            let way = at + 5.3 + std::f32::consts::FRAC_PI_2 + std::f32::consts::PI + by * 0.35;
            path.move_to(tip.0, tip.1);
            path.line_to(tip.0 + 3.4 * way.cos(), tip.1 + 3.4 * way.sin());
        }
        p.stroke_path(&path, cpui::StrokeStyle::new(1.4).cap(cpui::LineCap::Round), l.dim);
    }); });
    false
}

fn button(ui: &mut Ui<'_>, s: &str, can: bool) -> bool {
    ui.button(s).outline().small().disabled(!can).clicked()
}

/// Two parts beside each other when there is room for both.
fn beside(ui: &mut Ui<'_>, need: f32, f: impl FnOnce(&mut Ui<'_>, bool)) {
    let wide = ui.available_width() >= need;
    let c = if wide { ui.row().items_stretch() } else { ui.column() };
    c.w_fill().gap(12).children(|ui| f(ui, wide));
}

fn part(wide: bool, share: f32) -> Sizing {
    if wide { Sizing::Percent(share) } else { Sizing::FILL }
}

/// The colours the charts tell kinds apart by, as the app's --or, --tl, --bl.
const BLUE: u32 = 0x6a8cff;
const TEAL: u32 = 0x3fb8a8;

/// A day, or an hour of one, for a chart.
fn moment(ms: u64, hours: bool) -> String {
    let (m, d, h, _) = date(ms);
    if hours { format!("{h}:00") } else { format!("{m}/{d}") }
}

/// What a kind of cause is called, and what it means.
fn cause(k: &str, l: Look) -> (&'static str, Color) {
    match k {
        "everyone" => ("everyone", l.err),
        "relay" => (tr!("接力"), Color::hex(TEAL)),
        "cold" => (tr!("cache 過期"), Color::hex(BLUE)),
        "context" => (tr!("上下文"), l.accent),
        _ => (tr!("工具"), l.warn),
    }
}

fn why(ui: &mut Ui<'_>, l: Look, k: &str, n: u64) {
    let (name, c) = cause(k, l);
    ui.key(k, |ui| {
        pill(ui, &if n > 0 { format!("{name} ×{n}") } else { name.into() }, c, c.alpha(0.18));
    });
}

impl Window {
    pub fn dashboard(&mut self, ui: &mut Ui<'_>) {
        let l = look(ui);
        let mut pick = self.prefs.dash.clone();
        if pick.session.as_ref().is_some_and(|s| self.model.theme.is_some() && !self.model.projects.iter().any(|p| p.id == *s)) {
            pick.session = None;
        }
        // One kept from before may be there no more.
        if tabs().iter().all(|t| t.0 != pick.tab) {
            pick.tab = "usage".into();
        }
        // Asked again with each new pick, and every minute while it is on screen.
        const EVERY: Duration = Duration::from_secs(60);
        let fresh = self.dash.asked.as_ref().is_some_and(|(p, at, _)| *p == pick && at.elapsed() < EVERY);
        // Opened, or another pick, or asked by its button.
        let seen = ui.local_mut("seen", || false, |s| std::mem::replace(s, true));
        if !fresh && self.away.is_none() {
            self.dash.told = !seen || self.dash.asked.as_ref().is_none_or(|a| a.0 != pick);
            self.dash.asks += self.dash.told as u32;
            let tz = zone();
            let usage = json!({ "t": "usage_report", "days": pick.days, "session": pick.session, "tz": tz });
            match pick.tab.as_str() {
                "tools" => self.send(json!({ "t": "stats_report", "days": pick.days, "session": pick.session, "tz": tz, "runs": pick.runs })),
                "errors" => {
                    self.send(json!({ "t": "memory_stats", "project": pick.session }));
                    // Its turns: how many mistakes to a hundred.
                    self.send(usage);
                }
                _ => self.send(usage),
            }
            self.dash.asked = Some((pick.clone(), Instant::now(), now()));
        }
        ui.request_repaint_after(self.dash.asked.as_ref().map_or(EVERY, |(_, at, _)| EVERY.saturating_sub(at.elapsed()).max(Duration::from_millis(50))));

        let r = &self.model.reports;
        let came = match pick.tab.as_str() {
            "tools" => r.stats.as_ref().map(|x| x.0),
            "errors" => r.mistakes.as_ref().map(|x| x.0),
            _ => r.usage.as_ref().map(|x| x.0),
        };
        let waiting = self.dash.asked.as_ref().is_some_and(|(_, at, ms)| came.is_none_or(|c| c < *ms) && at.elapsed() < Duration::from_secs(20));
        // It turns for as long as it takes, and long enough to be seen to.
        let quick = Motion::new(0.6);
        let least = ui.animate_with("asks", self.dash.asks as f32, quick) < self.dash.asks as f32;
        let turning = self.dash.told && waiting || least;
        if self.dash.told && !waiting {
            (self.dash.told, self.dash.came) = (false, self.dash.came + 1);
        }
        let lit = self.dash.came as f32 - ui.animate_with("came", self.dash.came as f32, Motion::new(0.9));
        let mut again = false;
        ui.scroll().fill().children(|ui| {
            ui.column().w_fill().px(22).pt(18).pb(30).gap(12).children(|ui| {
                let wide = ui.available_width() > 780.0;
                let head = if wide { ui.row() } else { ui.flow() };
                head.w_fill().gap(10).items_center().children(|ui| {
                    ui.row().pr(8).children(|ui| drop(ui.text(tr!("總覽")).text_size(18).font_semibold()));
                    let mut span = [1, 7, 30].iter().position(|d| *d == pick.days).unwrap_or(1);
                    if segments(ui, l, &[tr!("24 小時"), tr!("7 天"), tr!("30 天")], &mut span) {
                        pick.days = [1, 7, 30][span];
                    }
                    let mut places = vec![(String::new(), tr!("全部").to_string())];
                    places.extend(self.model.projects.iter().map(|p| (p.id.clone(), p.name.clone())));
                    if let Some(s) = ui.key("place", |ui| picker(ui, l, pick.session.as_deref().unwrap_or(""), &places)) {
                        pick.session = Some(s).filter(|s| !s.is_empty());
                    }
                    if pick.tab == "tools" {
                        let runs = [("all", tr!("含 Run")), ("only", tr!("只看 Run")), ("none", tr!("不含 Run"))].map(|(a, b)| (a.to_string(), b.to_string()));
                        if let Some(r) = ui.key("runs", |ui| picker(ui, l, &pick.runs, &runs)) {
                            pick.runs = r;
                        }
                    }
                    again = reload(ui, tr!("重新整理"), turning);
                    if turning {
                        ui.text(tr!("更新中…")).text_size(12).text_color(l.dim);
                    } else if let Some(at) = came {
                        let ink = l.dim.mix(ui.theme().foreground, lit.clamp(0.0, 1.0));
                        ui.text(tr!("更新於 {}", crate::look::clock(at))).text_size(12).text_color(ink);
                    }
                    if wide {
                        ui.spacer();
                    }
                    ui.text(tr!("資料只存在本機")).text_size(12).text_color(l.dim);
                });
                ui.column().w_fill().children(|ui| {
                    ui.row().gap(18).children(|ui| {
                        for (id, name) in tabs() {
                            ui.key(id, |ui| {
                                let on = pick.tab == id;
                                let ink = if on { ui.theme().foreground } else { l.dim };
                                let (_, r) = ui.column().children_with_response(|ui| {
                                    let row = ui.row().h(30).items_center();
                                    row.children(|ui| {
                                        let t = ui.text(name).text_size(13).text_color(ink);
                                        drop(if on { t.font_semibold() } else { t });
                                    });
                                    ui.column().w_fill().h(2).bg(if on { l.accent } else { l.accent.alpha(0.0) }).children(|_| {});
                                });
                                if r.clicked() {
                                    pick.tab = id.into();
                                }
                            });
                        }
                    });
                    ui.column().w_fill().h(1).bg(l.line).children(|_| {});
                });
                // Of the pick asked for, or nothing yet.
                ui.key((&pick.tab, pick.days), |ui| match pick.tab.as_str() {
                    "tools" => match self.model.reports.stats.take_if(|(_, s)| s.days == pick.days && s.session == pick.session && s.runs == pick.runs) {
                        Some((at, s)) => {
                            self.tools_tab(ui, l, &s);
                            self.model.reports.stats = Some((at, s));
                        }
                        None => bones(ui, l, waiting),
                    },
                    "errors" => match self.model.reports.mistakes.take_if(|(_, m)| m.project == pick.session) {
                        Some((at, m)) => {
                            self.errors_tab(ui, l, &m, &pick);
                            self.model.reports.mistakes = Some((at, m));
                        }
                        None => bones(ui, l, waiting),
                    },
                    _ => match self.model.reports.usage.take_if(|(_, u)| u.days == pick.days && u.session == pick.session) {
                        Some((at, u)) => {
                            if pick.tab == "team" {
                                self.team_tab(ui, l, &u.team, u.bucket == "hour");
                            } else {
                                self.usage_tab(ui, l, &u);
                            }
                            self.model.reports.usage = Some((at, u));
                        }
                        None => bones(ui, l, waiting),
                    },
                });
            });
        });
        self.prefs.dash = pick;
        if again {
            self.dash.again();
            ui.request_repaint();
        }
    }

    fn usage_tab(&mut self, ui: &mut Ui<'_>, l: Look, u: &Usage) {
        let ink = ui.theme().foreground;
        if u.total.turns == 0 {
            ui.column().w_fill().pt(8).gap(6).items_center().children(|ui| {
                ui.icon(icons::USAGE).size(30).text_color(l.dim);
                ui.text(tr!("還沒有用量資料")).text_size(15).font_semibold();
                ui.text(tr!("聊幾輪之後，每天和每個專案的用量、花費會出現在這裡。")).text_size(13).text_color(l.dim);
            });
            return;
        }
        let t = &u.total;
        // Up is more spent, or, of the cache, better.
        let delta = |now: Option<f64>, before: Option<f64>, points: bool| match (now, before) {
            (Some(n), Some(b)) if b != 0.0 => {
                let d = if points { (n - b) * 100.0 } else { (n - b) / b * 100.0 };
                let up = d >= 0.0;
                let by = if points { tr!("{:.0} 個百分點", d.abs()) } else { format!("{:.0}%", d.abs()) };
                vec![(format!("{} {by}", if up { "▲" } else { "▼" }), if up != points { l.err } else { l.ok }), (tr!("比前一段").into(), l.dim)]
            }
            _ => vec![(tr!("沒有可比較的資料").into(), l.dim)],
        };
        let dim = |s: String| vec![(s, l.dim)];
        kpis(ui, l, vec![
            Kpi { name: tr!("總 tokens").into(), big: tokens(t.tokens), n: Some((t.tokens as f64, |v| tokens(v.round() as u64))), ink: None, under: delta(Some(t.tokens as f64), Some(u.prev.tokens as f64), false) },
            Kpi { name: tr!("API 花費").into(), big: money(t.cost), n: Some((t.cost, money)), ink: None, under: dim(if t.unpriced > 0 { tr!("另有訂閱 {} tokens", tokens(t.unpriced)) } else { " ".into() }) },
            Kpi { name: tr!("Cache 命中率").into(), big: pct(t.cache_rate), n: t.cache_rate.map(|n| (n, (|v| pct(Some(v))) as fn(f64) -> String)), ink: t.cache_rate.filter(|r| *r < 0.6).map(|_| l.warn), under: delta(t.cache_rate, u.prev.cache_rate, true) },
            Kpi { name: tr!("每個問題平均").into(), big: u.per_msg.map_or("—".into(), tokens), n: u.per_msg.map(|n| (n as f64, (|v| tokens(v.round() as u64)) as fn(f64) -> String)), ink: None, under: dim(tr!("{} 個問題 · {} 回合", u.asked, t.turns)) },
        ], None);
        beside(ui, 700.0, |ui, wide| {
            let hours = u.bucket == "hour";
            card(ui, l, part(wide, 0.61), if hours { tr!("每小時用量") } else { tr!("每日用量") }, "", |ui| {
                let mut kinds = vec![("claude", "Claude", l.accent), ("codex", "Codex", Color::hex(TEAL))];
                if u.series.iter().any(|b| b.by.get("other").is_some_and(|n| *n > 0)) {
                    kinds.push(("other", tr!("其他"), Color::hex(BLUE)));
                }
                let all: Vec<Stack> = u.series.iter().map(|b| Stack { at: moment(b.at, hours), parts: kinds.iter().map(|k| b.by.get(k.0).copied().unwrap_or(0) as f64).collect() }).collect();
                let kinds: Vec<(String, Color)> = kinds.iter().map(|k| (k.1.into(), k.2)).collect();
                chart(ui, l, &all, &kinds, true, |v| tokens(v.round() as u64));
            });
            self.quotas(ui, l, if wide { Sizing::FILL } else { part(false, 1.0) });
        });
        card(ui, l, Sizing::FILL, tr!("依群聊"), tr!("點一列，打開那個群聊"), |ui| {
            let cols: [Col; 9] = [(tr!("群聊"), 0.0, false), (tr!("位置"), 96.0, false), ("tokens", 56.0, true), (tr!("花費"), 58.0, true), (tr!("問題數"), 46.0, true), (tr!("每題平均"), 58.0, true), ("Cache", 44.0, true), (tr!("上下文"), 84.0, false), (tr!("原因"), 150.0, false)];
            heads(ui, l, &cols);
            for c in u.chats.iter().take(12) {
                ui.key(&c.panel, |ui| {
                    let (ink, dim) = if c.open { (ink, l.dim) } else { (ink.alpha(0.55), l.dim.alpha(0.55)) };
                    let r = line(ui, l, &cols, false, |ui, i| match i {
                        0 => word(ui, or(&c.title, tr!("群聊")), ink),
                        1 => word(ui, or(&c.place, "Home"), dim),
                        2 => figure(ui, &tokens(c.sum.tokens), ink),
                        3 => figure(ui, &cost(&c.sum), ink),
                        4 => figure(ui, &c.asked.to_string(), ink),
                        5 => figure(ui, &c.per_msg.map_or("—".into(), tokens), ink),
                        6 => figure(ui, &pct(c.sum.cache_rate), if c.sum.cache_rate.is_some_and(|r| r < 0.5) { l.err } else { ink }),
                        7 => match c.context {
                            None => word(ui, "—", dim),
                            Some(x) => {
                                meter(ui, l, Sizing::Fixed(44.0), x);
                                figure(ui, &pct(c.context), ink);
                            }
                        },
                        _ => drop(ui.flow().w_fill().gap(4).children(|ui| c.why.iter().for_each(|k| why(ui, l, k, 0)))),
                    });
                    self.to_chat(&r, &c.panel, c.open);
                });
            }
        });
        beside(ui, 1050.0, |ui, wide| {
            card(ui, l, part(wide, 0.494), tr!("依模型"), "", |ui| {
                let cols: [Col; 6] = [(tr!("模型"), 0.0, false), (tr!("回合"), 46.0, true), (tr!("平均輸入"), 62.0, true), (tr!("平均輸出"), 62.0, true), (tr!("平均耗時"), 58.0, true), (tr!("每回合"), 96.0, true)];
                heads(ui, l, &cols);
                for m in &u.models {
                    ui.key(&m.model, |ui| {
                        // Turns from before the model was kept say which kind of agent ran them.
                        let name = match m.model.strip_prefix('?') {
                            Some("claude") => tr!("Claude（未記錄模型）"),
                            Some("codex") => tr!("Codex（未記錄模型）"),
                            Some(_) => tr!("未記錄模型"),
                            None => &m.model,
                        };
                        line(ui, l, &cols, false, |ui, i| match i {
                            0 => word(ui, name, if m.model.starts_with('?') { l.dim } else { ink }),
                            1 => figure(ui, &m.turns.to_string(), ink),
                            2 => figure(ui, &tokens(m.avg_in), ink),
                            3 => figure(ui, &tokens(m.avg_out), ink),
                            4 => figure(ui, &m.avg_ms.map_or("—".into(), |ms| format!("{}s", (ms + 500) / 1000)), if m.avg_ms.is_some() { ink } else { l.dim }),
                            _ => match m.cost_per_turn {
                                None => word(ui, tr!("訂閱"), l.dim),
                                Some(c) => {
                                    figure(ui, &money(c), ink);
                                    if m.priced < m.turns {
                                        ui.text(tr!("不完整")).text_size(11).text_color(l.dim);
                                    }
                                }
                            },
                        });
                    });
                }
            });
            card(ui, l, if wide { Sizing::FILL } else { part(false, 1.0) }, tr!("最花的問題"), tr!("點一下，打開那個群聊"), |ui| {
                let cols: [Col; 4] = [(tr!("問題"), 0.0, false), (tr!("發給"), 96.0, false), ("tokens", 84.0, true), (tr!("原因"), 150.0, false)];
                heads(ui, l, &cols);
                for m in &u.top {
                    ui.key(&m.msg, |ui| {
                        let ink = if m.open { ink } else { ink.alpha(0.55) };
                        let r = line(ui, l, &cols, false, |ui, i| match i {
                            0 => word(ui, &m.text, ink),
                            1 => word(ui, &if m.to.is_empty() { "everyone".into() } else { m.to.iter().map(|a| format!("@{a}")).collect::<Vec<_>>().join(" ") }, ink),
                            2 => {
                                figure(ui, &tokens(m.tokens), ink);
                                figure(ui, &format!("· {}", m.turns), l.dim);
                            }
                            _ => drop(ui.flow().w_fill().gap(4).children(|ui| m.why.iter().for_each(|w| why(ui, l, &w.k, w.n)))),
                        });
                        self.to_chat(&r, &m.panel, m.open);
                    });
                }
            });
        });
    }

    /// What masters had others do: how often, how it ended, how long they were at it, what it took.
    fn team_tab(&mut self, ui: &mut Ui<'_>, l: Look, t: &Team, hours: bool) {
        let ink = ui.theme().foreground;
        if t.all.n == 0 {
            ui.column().w_fill().pt(8).gap(6).items_center().children(|ui| {
                ui.icon(icons::USAGE).size(30).text_color(l.dim);
                ui.text(tr!("這段時間沒有協作")).text_size(15).font_semibold();
                ui.text(tr!("在群聊裡設一位 master，它找其他 agent 幫忙時，會記在這裡。")).text_size(13).text_color(l.dim);
            });
            return;
        }
        let a = &t.all;
        let dim = |s: String| (s, l.dim);
        let took = |ms: u64| crate::chat::took(ms / 1000 * 1000);
        let mut ended = vec![dim(tr!("{} 次有回覆", a.answered))];
        if a.failed > 0 {
            ended.push((tr!("· {} 次失敗", a.failed), l.err));
        }
        if a.cancelled > 0 {
            ended.push(dim(tr!("· {} 次取消", a.cancelled)));
        }
        let read = |x: &Helped| dim(tr!("另重讀 {}", tokens(x.cached)));
        kpis(ui, l, vec![
            Kpi { name: tr!("協作次數").into(), big: num(a.n as i64), n: Some((a.n as f64, |v| num(v.round() as i64))), ink: None, under: ended },
            Kpi { name: tr!("幫忙的時間").into(), big: took(a.ms), n: None, ink: None, under: vec![dim(tr!("平均 {}", took(a.ms / a.n)))] },
            Kpi { name: tr!("幫忙用的 tokens").into(), big: tokens(a.fresh), n: Some((a.fresh as f64, |v| tokens(v.round() as u64))), ink: None, under: vec![read(a)] },
            Kpi { name: tr!("Master 自己用的 tokens").into(), big: tokens(t.own.fresh), n: Some((t.own.fresh as f64, |v| tokens(v.round() as u64))), ink: None, under: vec![read(&t.own), dim(format!("· {}", took(t.own.ms)))] },
        ], None);
        {
            beside(ui, 700.0, |ui, wide| {
                card(ui, l, part(wide, 0.55), if hours { tr!("每小時協作次數") } else { tr!("每日協作次數") }, "", |ui| {
                    let kinds: Vec<_> = KINDS.into_iter().filter(|k| k.0 != "acp" || t.series.iter().any(|b| b.by.contains_key("acp"))).collect();
                    let all: Vec<Stack> = t.series.iter().map(|b| Stack { at: moment(b.at, hours), parts: kinds.iter().map(|k| b.by.get(k.0).copied().unwrap_or(0) as f64).collect() }).collect();
                    chart(ui, l, &all, &kinds.iter().map(|k| (if k.0 == "acp" { tr!("其他").into() } else { k.1.into() }, helper(k.0, l))).collect::<Vec<_>>(), false, |v| num(v.round() as i64));
                });
                card(ui, l, if wide { Sizing::FILL } else { part(false, 1.0) }, tr!("每次幫忙平均花多少"), tr!("只算有回覆的，越上面越省"), |ui| each_time(ui, l, &t.agents));
            });
        }
        let most = |all: &mut dyn Iterator<Item = u64>| all.max().unwrap_or(1).max(1) as f32;
        let (sorts, agents) = (most(&mut t.sorts.iter().map(|x| x.sum.n)), most(&mut t.agents.iter().map(|x| x.sum.n)));
        let sums = |name: &'static str| -> [Col; 5] { [(name, 0.0, false), (tr!("次數"), 40.0, true), (tr!("失敗"), 40.0, true), (tr!("耗時"), 68.0, true), ("tokens", 54.0, true)] };
        let sum = |ui: &mut Ui<'_>, i: usize, x: &Helped| match i {
            1 => figure(ui, &x.n.to_string(), ink),
            2 => figure(ui, &x.failed.to_string(), if x.failed > 0 { l.err } else { l.dim }),
            3 => figure(ui, &took(x.ms), ink),
            _ => figure(ui, &tokens(x.fresh), ink),
        };
        beside(ui, 900.0, |ui, wide| {
            card(ui, l, part(wide, 0.494), tr!("依事情"), "", |ui| {
                let cols = sums(tr!("事情"));
                heads(ui, l, &cols);
                for x in &t.sorts {
                    ui.key(&x.sort, |ui| {
                        line(ui, l, &cols, false, |ui, i| match i {
                            0 => {
                                ui.row().w(70).children(|ui| word(ui, sort(&x.sort), if x.sort.is_empty() { l.dim } else { ink }));
                                bar(ui, x.sum.n as f32 / sorts * 48.0, 6.0, l.line_strong);
                            }
                            _ => sum(ui, i, &x.sum),
                        });
                    });
                }
            });
            card(ui, l, if wide { Sizing::FILL } else { part(false, 1.0) }, tr!("依幫忙的 agent"), "", |ui| {
                let cols = sums("agent");
                heads(ui, l, &cols);
                for x in &t.agents {
                    ui.key((&x.name, &x.kind), |ui| {
                        line(ui, l, &cols, false, |ui, i| match i {
                            0 => {
                                avatar(ui, &x.kind, 14);
                                ui.row().w(70).children(|ui| word(ui, &if x.name.is_empty() { "agent".into() } else { format!("@{}", x.name) }, ink));
                                bar(ui, x.sum.n as f32 / agents * 32.0, 6.0, helper(&x.kind, l));
                            }
                            _ => sum(ui, i, &x.sum),
                        });
                    });
                }
            });
        });
        card(ui, l, Sizing::FILL, tr!("每一次"), tr!("點一列，打開那個群聊"), |ui| {
            let cols: [Col; 8] = [(tr!("什麼事"), 0.0, false), (tr!("誰找誰"), 150.0, false), (tr!("分類"), 64.0, false), (tr!("結果"), 60.0, false), (tr!("耗時"), 64.0, true), ("tokens", 54.0, true), (tr!("重讀"), 54.0, true), (tr!("何時"), 84.0, false)];
            heads(ui, l, &cols);
            for x in &t.list {
                ui.key(&x.msg, |ui| {
                    let (ink, dim) = if x.open { (ink, l.dim) } else { (ink.alpha(0.55), l.dim.alpha(0.55)) };
                    let (state, c) = match x.state.as_str() {
                        "answered" => (tr!("已回答"), dim),
                        "cancelled" => (tr!("已取消"), dim),
                        "failed" => (tr!("沒有回答"), l.err),
                        "waiting" => (tr!("排隊中"), dim),
                        _ => (tr!("回答中"), ink),
                    };
                    let r = line(ui, l, &cols, false, |ui, i| match i {
                        0 => word(ui, &x.text, ink),
                        1 => word(ui, &format!("@{} → @{}", or(&x.from, "agent"), or(&x.to, "agent")), ink),
                        2 => word(ui, sort(&x.sort), dim),
                        3 => word(ui, state, c),
                        4 => figure(ui, &if x.ms > 0 { took(x.ms) } else { "—".into() }, ink),
                        5 => figure(ui, &tokens(x.fresh), ink),
                        6 => figure(ui, &tokens(x.cached), dim),
                        _ => word(ui, &ago(x.at), dim),
                    });
                    self.to_chat(&r, &x.panel, x.open);
                });
            }
        });
        note(ui, l, tr!("時間只算 agent 實際在做的，不含排隊。tokens 是新讀和寫出的；「重讀」是每一步重送的舊對話，單價便宜很多。Master 那格是它自己為這些問題用的，含它自己動手做的部分。分類由 master 找人時選，更新前的紀錄沒有。最多列最近 50 次。"));
    }

    /// A row pressed opens its chat, unless that is closed.
    fn to_chat(&mut self, r: &Response, panel: &str, open: bool) {
        if open && r.clicked() {
            self.acts.push(Act::Open(panel.into()));
        }
    }

    /// Each account's limits of 5 hours and a week.
    fn quotas(&mut self, ui: &mut Ui<'_>, l: Look, w: Sizing) {
        ui.column().w(w).px(16).py(14).gap(10).rounded(12).border(1, l.line).bg(l.raised).children(|ui| {
            ui.row().w_fill().h(22).items_center().children(|ui| {
                ui.text(tr!("帳號額度")).text_size(13).font_semibold();
                ui.spacer();
                let asking = self.asking_usage();
                if reload(ui, tr!("重新讀取所有帳號的用量"), asking) {
                    self.asked_usage = now();
                    self.acts.push(Act::Send(json!({ "t": "accounts_refresh" })));
                }
            });
            let all: Vec<_> = self.model.accounts.iter().flatten().filter(|a| a.logged_in).collect();
            if all.is_empty() {
                ui.text(tr!("還沒有登入的帳號")).text_size(12.5).text_color(l.dim);
            }
            for (i, a) in all.iter().enumerate() {
                if all[..i].iter().any(|b| a.same_login(b)) {
                    continue;
                }
                ui.key(&a.id, |ui| {
                    ui.column().w_fill().gap(5).children(|ui| {
                        ui.row().w_fill().gap(6).items_center().children(|ui| {
                            avatar(ui, &a.kind, 14);
                            let kind = match a.kind.as_str() { "claude" => "Claude", "codex" => "Codex", _ => tr!("本機模型") };
                            let who = or(&a.name, or(&a.email, "")).to_string();
                            ui.text(if who.is_empty() { kind.into() } else { format!("{kind} · {who}") }).text_size(12.5).truncate();
                            let n = all.iter().filter(|b| a.same_login(b)).count();
                            if n > 1 {
                                ui.text(tr!("{n} 個帳號共用")).text_size(11).text_color(l.dim);
                            }
                            ui.spacer();
                            if a.usage_at > 0 {
                                ui.text(tr!("更新於 {}", ago(a.usage_at))).text_size(11).text_color(l.dim);
                            }
                        });
                        for (key, name) in [("five_hour", "5h"), ("seven_day", tr!("週"))] {
                            let Some(v) = a.usage.get(key) else { continue };
                            ui.key(key, |ui| {
                                let (when, old) = resets(a.resets.get(key).copied());
                                ui.row().w_fill().gap(8).items_center().opacity(if old { 0.5 } else { 1.0 }).children(|ui| {
                                    ui.row().w(22).children(|ui| drop(ui.text(name).text_size(12).text_color(l.dim)));
                                    meter(ui, l, Sizing::FILL, *v as f64);
                                    ui.row().w(36).justify_end().children(|ui| drop(ui.text(format_args!("{:.0}%", v.min(1.0) * 100.0)).mono().text_size(12)));
                                    ui.row().w(96).justify_end().children(|ui| drop(ui.text(&when).text_size(12).text_color(l.dim).truncate()));
                                });
                            });
                        }
                        if a.usage.is_empty() {
                            ui.text(tr!("讀不到用量")).text_size(12).text_color(l.dim);
                        }
                    });
                });
            }
        });
    }

    fn tools_tab(&mut self, ui: &mut Ui<'_>, l: Look, s: &Stats) {
        let kinds: [(&str, &str, &str, &str); 4] = [("cli", tr!("CLI 指令"), "CLI", tr!("指令")), ("mcp", tr!("MCP 呼叫"), "MCP", tr!("工具")), ("skill", tr!("Skill 載入"), "Skill", "Skill"), ("know", tr!("資料目錄查看"), tr!("資料目錄"), tr!("項目"))];
        let ink = ui.theme().foreground;
        let none = vec![];
        let of = |k: &str| s.kinds.get(k).unwrap_or(&none);
        let all = kinds.iter().map(|&(k, name, ..)| {
            let rows = of(k);
            let sum = |f: fn(&Used) -> u64| rows.iter().map(f).sum::<u64>();
            let (calls, fails, refused) = (sum(|x| x.calls), sum(|x| x.fails), sum(|x| x.refused));
            let counted = calls.saturating_sub(refused);
            let (big, under, low) = match k {
                "skill" => (calls, tr!("{} 種", rows.len()), false),
                "know" => (calls + sum(|x| x.views), tr!("被引用 {} 項", rows.iter().filter(|x| x.refs > 0).count()), false),
                _ if counted == 0 => (calls, "—".into(), false),
                _ => {
                    let rate = counted.saturating_sub(fails) as f64 / counted as f64;
                    (calls, tr!("成功率 {} · 錯誤 {}", pct(Some(rate)), num(fails as i64)), rate < LOW)
                }
            };
            Kpi { name: name.into(), big: num(big as i64), n: Some((big as f64, |v| num(v.round() as i64))), ink: None, under: vec![(under, if low { l.err } else { l.dim }), (format!("· {} token", about(sum(|x| x.tok))), l.dim)] }
        });
        let all = all.collect();
        if let Some(k) = kpis(ui, l, all, Some(self.dash.kind)) {
            (self.dash.kind, self.dash.open) = (k, None);
        }
        card(ui, l, Sizing::FILL, "", "", |ui| {
            ui.row().w_fill().pb(6).items_center().children(|ui| {
                if segments(ui, l, &kinds.map(|k| k.2), &mut self.dash.kind) {
                    self.dash.open = None;
                }
                ui.spacer();
                ui.row().w(180).children(|ui| ui.text_input(&mut self.dash.query).placeholder(tr!("篩選名稱…")).small().w_fill().response());
            });
            let (kind, _, _, name) = kinds[self.dash.kind.min(3)];
            let q = self.dash.query.to_lowercase();
            let rows: Vec<&Used> = of(kind).iter().filter(|x| q.is_empty() || format!("{}/{}", x.srv, x.name).to_lowercase().contains(&q)).collect();
            if rows.is_empty() {
                return nothing(ui, l, tr!("這段時間沒有紀錄"));
            }
            let max = rows.iter().map(|x| x.calls + x.views + x.refs).max().unwrap_or(1).max(1) as f32;
            let calls = kind == "cli" || kind == "mcp";
            let cols: [Col; 6] = match kind {
                "skill" => [(name, 0.0, false), (tr!("載入"), 56.0, true), (tr!("查看"), 56.0, true), (tr!("引用"), 56.0, true), ("≈ token", 72.0, true), (tr!("最近使用"), 130.0, false)],
                "know" => [(name, 0.0, false), (tr!("引用"), 56.0, true), (tr!("查看"), 56.0, true), (tr!("搜尋命中"), 60.0, true), ("≈ token", 72.0, true), (tr!("最近使用"), 130.0, false)],
                _ => [(name, 0.0, false), (if kind == "cli" { tr!("執行") } else { tr!("呼叫") }, 56.0, true), (tr!("錯誤"), 56.0, true), (tr!("成功率"), 60.0, true), ("≈ token", 72.0, true), (tr!("最常見錯誤"), 170.0, false)],
            };
            heads(ui, l, &cols);
            for x in rows {
                ui.key(&x.key, |ui| {
                    let open = self.dash.open.as_ref() == Some(&x.key);
                    let n = |ui: &mut Ui<'_>, n: u64| figure(ui, &num(n as i64), ink);
                    let r = line(ui, l, &cols, open, |ui, i| match i {
                        0 => {
                            ui.icon(if open { icons::DROPDOWN } else { icons::EXPAND }).size(12).text_color(l.dim);
                            word(ui, &x.name, ink);
                            if !x.srv.is_empty() {
                                ui.text(&x.srv).text_size(11).text_color(l.dim).truncate();
                            }
                            bar(ui, (x.calls + x.views + x.refs) as f32 / max * 48.0, 5.0, l.line_strong);
                        }
                        1 => n(ui, if kind == "know" { x.refs } else { x.calls }),
                        2 if calls => figure(ui, &num(x.fails as i64), if x.fails > 0 { l.err } else { ink }),
                        2 => n(ui, if kind == "know" { x.calls + x.views } else { x.views }),
                        3 if calls => figure(ui, &pct(x.rate), if x.rate.is_some_and(|r| r < LOW) { l.err } else { ink }),
                        3 => n(ui, if kind == "know" { x.hits } else { x.refs }),
                        4 => figure(ui, &about(x.tok), ink),
                        _ if calls => match x.cats.iter().max_by_key(|c| c.1) {
                            Some((c, n)) => drop(pill(ui, &tr!("{}（{n}）", fault(c)), l.err, l.err.alpha(0.12))),
                            None => word(ui, "—", l.dim),
                        },
                        _ => word(ui, &if x.last > 0 { ago(x.last) } else { "—".into() }, ink),
                    });
                    if r.clicked() {
                        self.dash.open = if open { None } else { Some(x.key.clone()) };
                    }
                    if open {
                        ui.column().w_fill().px(14).py(10).bg(l.lit(0.25)).children(|ui| self.tool_detail(ui, l, x, kind, calls));
                    }
                });
            }
        });
        note(ui, l, tr!("≈ token 依內容長度估算（英數 ÷4、中日韓字 ×1），是佔用的 context，不是花費；花費看「用量」。成功率不含你拒絕或停止的呼叫，低於 80% 標紅。保留六個月。"));
    }

    fn tool_detail(&mut self, ui: &mut Ui<'_>, l: Look, x: &Used, kind: &str, calls: bool) {
        let count = |ui: &mut Ui<'_>, name: &str, n: u64, max: u64, c: Color| {
            ui.row().w_fill().h(22).gap(8).items_center().children(|ui| {
                ui.row().w(120).children(|ui| drop(ui.text(name).text_size(12).truncate()));
                bar(ui, n as f32 / max.max(1) as f32 * 120.0, 7.0, c);
                ui.text(n).text_size(12).font_semibold();
            });
        };
        beside(ui, 620.0, |ui, wide| {
            ui.column().w(part(wide, 0.5)).children(|ui| {
                if calls {
                    sub(ui, l, tr!("錯誤類別"));
                    let mut cats: Vec<_> = x.cats.iter().collect();
                    cats.sort_by_key(|c| std::cmp::Reverse(*c.1));
                    if cats.is_empty() {
                        ui.text(tr!("沒有錯誤")).text_size(12).text_color(l.dim);
                    }
                    for (c, n) in &cats {
                        ui.key(c, |ui| count(ui, fault(c), **n, *cats[0].1, l.err.alpha(0.75)));
                    }
                    if x.refused > 0 {
                        note(ui, l, &tr!("另有 {} 次被你拒絕或停止，不算進成功率", x.refused));
                    }
                    if !x.errs.is_empty() {
                        sub(ui, l, tr!("最近的錯誤（已遮蔽敏感內容）"));
                    }
                    for (i, e) in x.errs.iter().enumerate() {
                        ui.key(i, |ui| {
                            ui.column().w_fill().py(5).gap(2).children(|ui| {
                                ui.text(or(&e.err, "—")).mono().text_size(11.5).line_height(17).selectable().w_fill();
                                ui.row().w_fill().gap(6).items_center().children(|ui| {
                                    ui.text(format_args!("{} · {}", if e.who == "run" { "Run" } else { &e.who }, ago(e.at))).text_size(12).text_color(l.dim);
                                    if !e.chat.is_empty() && self.model.projects.iter().any(|p| p.chats.iter().any(|c| c.panel == e.chat)) {
                                        let (_, r) = ui.row().children_with_response(|ui| drop(ui.text(format_args!("{} ↗", or(&e.chat_title, tr!("群聊")))).text_size(12).text_color(l.accent)));
                                        if r.clicked() {
                                            self.acts.push(Act::Open(e.chat.clone()));
                                        }
                                    }
                                });
                            });
                        });
                    }
                } else if kind == "know" {
                    sub(ui, l, tr!("查看者"));
                    ui.text(tr!("你 {} · agent {}", x.views, x.calls)).text_size(12);
                } else {
                    note(ui, l, tr!("載入：用到這個 skill；查看：讀了它資料夾裡的其他檔案；引用：你在訊息裡附上它。"));
                }
            });
            ui.column().w(Sizing::FILL).children(|ui| {
                sub(ui, l, tr!("每日次數"));
                let days: Vec<_> = x.daily.iter().map(|(n, f)| vec![(*f as f64, l.err), (n.saturating_sub(*f) as f64, l.line_strong)]).collect();
                spark(ui, 42.0, &days);
                sub(ui, l, tr!("誰最常用"));
                let max = x.who.iter().map(|w| w.1).max().unwrap_or(1);
                for (w, n) in &x.who {
                    ui.key(w, |ui| count(ui, match w.as_str() { "you" => tr!("你"), "run" => "Run", w => w }, *n, max, l.line_strong));
                }
            });
        });
    }

    /// Settings: what the projects' worktrees take, and letting go of it.
    pub fn storage(&mut self, ui: &mut Ui<'_>, l: Look) {
        // Asked as the page opens, and every minute while it is open.
        const EVERY: Duration = Duration::from_secs(60);
        let seen = ui.local_mut("seen", || false, |s| std::mem::replace(s, true));
        let mut ask = !seen || self.dash.trees.is_none_or(|(at, _)| at.elapsed() >= EVERY);
        let came = self.model.reports.git.as_ref().map(|x| x.0);
        let waiting = self.dash.trees.is_some_and(|(at, ms)| came.is_none_or(|c| c < ms) && at.elapsed() < Duration::from_secs(20));
        ui.row().w_fill().items_center().children(|ui| {
            ui.text(tr!("agent 在自己的 worktree（專案的副本）裡工作，做完會留在硬碟上。")).text_size(12.5).text_color(l.dim).w_fill();
            ask |= reload(ui, tr!("重新整理"), waiting);
        });
        if ask {
            let at = *self.dash.trees.insert((Instant::now(), now()));
            self.send(json!({ "t": "git_report", "days": 1, "tz": zone() }));
            ui.request_repaint_after(EVERY.saturating_sub(at.0.elapsed()));
        }
        match self.model.reports.git.take() {
            Some((at, g)) => {
                let repos: Vec<&Repo> = g.projects.iter().filter(|p| p.git).collect();
                let trees: Vec<(&Repo, &Tree)> = repos.iter().flat_map(|p| p.trees.iter().map(move |t| (*p, t))).collect();
                let free: Vec<_> = trees.iter().filter(|t| t.1.state == "free").copied().collect();
                self.trees(ui, l, &trees, &free, repos.len() > 1);
                self.model.reports.git = Some((at, g));
            }
            None => bones(ui, l, waiting),
        }
        note(ui, l, tr!("可釋放：超過 7 天沒用，而且沒有未提交的改動、機密或資料檔。釋放只刪資料夾，分支會留著。大小在背景估算，十分鐘更新一次。"));
    }

    /// Every project's worktrees: how big, when last used, and whether each can be let go of.
    fn trees(&mut self, ui: &mut Ui<'_>, l: Look, all: &[(&Repo, &Tree)], free: &[(&Repo, &Tree)], many: bool) {
        let ink = ui.theme().foreground;
        let again = json!({ "t": "git_report", "days": 1, "tz": zone() });
        let one = |t: &str, (p, x): &(&Repo, &Tree)| json!({ "t": t, "repo": p.repo, "path": x.path });
        let and = |mut list: Vec<Value>| {
            list.push(again.clone());
            Value::Array(list)
        };
        let release = |list: &[(&Repo, &Tree)]| Act::Sure {
            title: tr!("釋放 {} 個 worktree（約 {}）？", list.len(), size(list.iter().map(|t| t.1.bytes).sum())),
            text: tr!("只刪資料夾，分支都保留，之後可以開回來。\n\n{}", list.iter().map(|(_, x)| format!("• {}  ⎇ {}", x.path, x.branch.as_deref().unwrap_or(tr!("會先建分支")))).collect::<Vec<_>>().join("\n")),
            yes: tr!("釋放").into(),
            then: and(list.iter().map(|t| one("worktree_release", t)).collect()),
        };
        let can_clean = |x: &Tree| x.build > 0 && x.state != "use" && x.state != "gone";
        let builds: Vec<_> = all.iter().filter(|t| can_clean(t.1)).copied().collect();
        let built = |t: &[(&Repo, &Tree)]| size(t.iter().map(|t| t.1.build).sum());
        let mut rows = all.to_vec();
        rows.sort_by_key(|t| std::cmp::Reverse(t.1.used));
        card(ui, l, Sizing::FILL, "", "", |ui| {
            let wide = ui.available_width() > 800.0;
            let head = if wide { ui.row() } else { ui.flow() };
            head.w_fill().pb(6).gap(8).items_center().children(|ui| {
                ui.text("Worktree").text_size(13).font_semibold();
                if !all.is_empty() {
                    ui.text(tr!("{} 個 · {} · 可釋放 {} 個（{}）", all.len(), size(all.iter().map(|t| t.1.bytes).sum()), free.len(), size(free.iter().map(|t| t.1.bytes).sum()))).text_size(12.5).text_color(l.dim);
                }
                if wide {
                    ui.spacer();
                }
                let mut gone: Vec<&str> = all.iter().filter(|t| t.1.state == "gone").map(|t| t.0.repo.as_str()).collect();
                gone.sort();
                gone.dedup();
                if !gone.is_empty() && button(ui, tr!("清掉遺失的紀錄"), true) {
                    self.acts.extend(gone.iter().map(|r| Act::Send(json!({ "t": "worktree_prune", "repo": r }))).chain([Act::Send(again.clone())]));
                }
                if button(ui, &tr!("清全部編譯產物（{}）", built(&builds)), !builds.is_empty()) {
                    self.acts.push(Act::Sure {
                        title: tr!("清掉 {} 個 worktree 的編譯產物（約 {}）？", builds.len(), built(&builds)),
                        text: tr!("正在使用的不會動；被其他 worktree 共用的 node_modules 也會保留。").into(),
                        yes: tr!("清掉").into(),
                        then: and(builds.iter().map(|t| one("worktree_clean_build", t)).collect()),
                    });
                }
                if button(ui, tr!("釋放全部可釋放的"), !free.is_empty()) {
                    self.acts.push(release(free));
                }
            });
            if all.is_empty() {
                ui.text(tr!("沒有其他 worktree")).text_size(12.5).text_color(l.dim);
                return;
            }
            let cols: [Col; 5] = [(tr!("資料夾 / 分支"), 0.0, false), (tr!("大小"), 56.0, true), (tr!("編譯產物"), 104.0, true), (tr!("狀態"), 104.0, false), ("", 96.0, true)];
            heads(ui, l, &cols);
            for t in &rows {
                let (p, x) = *t;
                ui.key(&x.path, |ui| {
                    cells(ui, l, &cols, (46.0, false, true), |ui, i| match i {
                        0 => {
                            ui.column().w_fill().gap(1).children(|ui| {
                                // Its own name: the folders it is in are the same for all. Whole where it is asked about.
                                ui.row().w_fill().gap(8).items_center().children(|ui| {
                                    ui.text(x.path.rsplit(['/', '\\']).next().unwrap_or(&x.path)).mono().text_size(11.5).truncate();
                                    if x.used > 0 {
                                        ui.text(ago(x.used)).text_size(11.5).text_color(l.dim);
                                    }
                                });
                                let branch = x.branch.clone().unwrap_or_else(|| tr!("沒有分支（{}），釋放時會先建一個", x.head));
                                let of = if many { format!("{} · ", p.name) } else { String::new() };
                                let merged = if x.merged == Some(true) { tr!(" · 已併進主線") } else { "" };
                                ui.text(format_args!("{of}⎇ {branch}{merged}")).text_size(12).text_color(l.dim).truncate().w_fill();
                            });
                        }
                        1 => figure(ui, &size(x.bytes), ink),
                        2 => {
                            figure(ui, &size(x.build), ink);
                            if can_clean(x) && button(ui, tr!("清掉"), true) {
                                self.acts.push(Act::Sure {
                                    title: tr!("清掉編譯產物（約 {}）？", size(x.build)),
                                    text: tr!("{}\nworktree 和程式碼都留著，下次編譯會重新產生。", x.path),
                                    yes: tr!("清掉").into(),
                                    then: and(vec![one("worktree_clean_build", t)]),
                                });
                            }
                        }
                        3 => {
                            let (name, c) = match x.state.as_str() {
                                "free" => (tr!("可釋放"), l.ok),
                                "young" => (tr!("閒置未滿 7 天"), l.dim),
                                "dirty" => (tr!("有沒提交的改動"), l.warn),
                                "ignored" => (tr!("有機密或資料檔"), l.warn),
                                "use" => (tr!("使用中"), Color::hex(BLUE)),
                                "lock" => (tr!("已鎖定"), l.dim),
                                _ => (tr!("資料夾已遺失"), l.err),
                            };
                            pill(ui, name, c, c.alpha(0.14));
                        }
                        _ => {
                            if x.state == "free" && button(ui, tr!("釋放"), true) {
                                self.acts.push(release(&[*t]));
                            }
                            let locked = x.state == "lock";
                            if x.state != "gone" && button(ui, if locked { tr!("解鎖") } else { tr!("鎖定") }, true) {
                                let mut m = one("worktree_lock", t);
                                m["on"] = json!(!locked);
                                self.acts.extend([Act::Send(m), Act::Send(again.clone())]);
                            }
                        }
                    });
                });
            }
        });
    }

    fn errors_tab(&mut self, ui: &mut Ui<'_>, l: Look, all: &Mistakes, pick: &Pick) {
        const DAY: u64 = 86_400_000;
        let ink = ui.theme().foreground;
        let since = now().saturating_sub(pick.days * DAY);
        let of = |m: &Mistake| or(&m.model, tr!("沒記錄模型")).to_string();
        let span: Vec<&Mistake> = all.mistakes.iter().filter(|m| m.at >= since).collect();
        let mut models: Vec<String> = span.iter().map(|m| of(m)).collect();
        models.sort();
        models.dedup();
        if !models.contains(&self.dash.model) {
            self.dash.model.clear();
        }
        let mut ms: Vec<&Mistake> = span.into_iter().filter(|m| self.dash.model.is_empty() || of(m) == self.dash.model).collect();
        ms.sort_by_key(|m| std::cmp::Reverse(m.at));
        let (groups, unsorted) = kinds(&ms);
        ui.flow().w_fill().gap(10).items_center().children(|ui| {
            let list: Vec<(String, String)> = std::iter::once((String::new(), tr!("所有模型").into())).chain(models.iter().map(|m| (m.clone(), m.clone()))).collect();
            if let Some(m) = picker(ui, l, &self.dash.model, &list) {
                self.dash.model = m;
            }
            if unsorted > 0 {
                ui.text(tr!("{unsorted} 筆還沒分類：在 Recursion 的 知識 › 記憶 按「整理記憶」會分好")).text_size(12).text_color(l.dim);
            }
        });
        if ms.is_empty() {
            return nothing(ui, l, tr!("這段時間沒有錯誤記錄。"));
        }
        let turns: HashMap<String, u64> = self.model.reports.usage.iter().filter(|(_, u)| u.days == pick.days && u.session == pick.session).flat_map(|(_, u)| &u.models).filter(|m| !m.model.starts_with('?')).map(|m| (m.model.clone(), m.turns)).collect();
        // Fewer turns than this say too little for a rate.
        let rate = |m: &str, n: usize| turns.get(m).filter(|t| **t >= 10).map(|t| n as f64 / *t as f64 * 100.0);
        let per = |r: f64| if r >= 10.0 { format!("{r:.0}") } else { format!("{r:.1}") };
        let lessons: Vec<&Lesson> = all.lessons.iter().filter(|x| !x.off && !x.group.is_empty()).collect();
        let part_of = |n: usize| pct(Some(n as f64 / ms.len() as f64));
        // Per 100 turns where its turns are known, else by how many.
        let mut by: Vec<(&str, usize, Option<f64>)> = vec![];
        for m in ms.iter().filter(|m| !m.model.is_empty()) {
            match by.iter_mut().find(|b| b.0 == m.model) {
                Some(b) => b.1 += 1,
                None => by.push((&m.model, 1, None)),
            }
        }
        by.iter_mut().for_each(|b| b.2 = rate(b.0, b.1));
        let worst = by.iter().filter(|b| b.2.is_some()).max_by(|a, b| a.2.partial_cmp(&b.2).unwrap()).or(by.iter().max_by_key(|b| b.1));
        let again = after_lessons(&ms, &lessons);
        let learned = ms.iter().filter(|m| !m.lesson.is_empty()).count();
        let dim = |s: String| vec![(s, l.dim)];
        kpis(ui, l, vec![
            Kpi { name: tr!("錯誤次數").into(), big: ms.len().to_string(), n: Some((ms.len() as f64, |v| format!("{v:.0}"))), ink: None, under: dim(tr!("{} 有寫成教訓", part_of(learned))) },
            Kpi { name: tr!("最常犯").into(), big: groups.first().map_or("—".into(), |g| g.0.to_string()), n: None, ink: None, under: dim(groups.first().map_or(" ".into(), |g| tr!("{} 次 · 佔 {}", g.1, part_of(g.1)))) },
            Kpi { name: tr!("錯最多的模型").into(), big: worst.map_or("—".into(), |w| w.0.into()), n: None, ink: None, under: dim(match worst {
                None => " ".into(),
                Some((m, n, Some(r))) => tr!("每 100 回合 {} 次（{n} 次 / {} 回合）", per(*r), turns[*m]),
                Some((_, n, None)) => tr!("{n} 次 · 佔 {}", part_of(*n)),
            }) },
            Kpi { name: tr!("有教訓後又犯").into(), big: again.iter().map(|a| a.1).sum::<usize>().to_string(), n: None, ink: (!again.is_empty()).then_some(l.warn), under: dim(if again.is_empty() { tr!("寫了教訓的錯都沒再犯").into() } else { tr!("教訓 {} 之後又犯", again.iter().map(|a| a.0.label.as_str()).collect::<Vec<_>>().join(tr!("、"))) }) },
        ], None);
        const SHOWN: usize = 8;
        let top: Vec<&str> = groups.iter().take(SHOWN).map(|g| g.0).collect();
        card(ui, l, Sizing::FILL, tr!("最常犯的錯"), tr!("點一類看小類和每一次"), |ui| {
            let mut list: Vec<(&str, usize)> = groups.iter().take(if self.dash.all { usize::MAX } else { SHOWN }).copied().collect();
            if unsorted > 0 {
                list.push(("", unsorted));
            }
            let max = list.iter().map(|g| g.1).max().unwrap_or(1) as f32;
            for (g, n) in list {
                ui.key(g, |ui| {
                    let on = self.dash.group.as_deref() == Some(g);
                    let mine: Vec<&Lesson> = lessons.iter().filter(|x| !g.is_empty() && x.group == g).copied().collect();
                    let (_, r) = ui.row().w_fill().min_h(32).px(8).gap(12).items_center().rounded(8).when(on, |r| r.bg(l.lit(0.6))).hover(|s| s.bg(l.lit(0.5))).children_with_response(|ui| {
                        ui.row().w(200).gap(5).items_center().children(|ui| {
                            ui.icon(if on { icons::DROPDOWN } else { icons::EXPAND }).size(12).text_color(l.dim);
                            ui.text(or(g, tr!("還沒分類"))).text_size(13).text_color(if g.is_empty() { l.dim } else { ink }).truncate();
                        });
                        ui.canvas(Sizing::FILL, 8).paint(|p| {
                            let w = p.size().0;
                            p.rounded(Rect::new(0.0, 0.0, w, 8.0), 4.0, ink.alpha(0.06));
                            p.rounded(Rect::new(0.0, 0.0, (w * n as f32 / max).max(8.0), 8.0), 4.0, if g.is_empty() { l.line_strong } else { l.err });
                        });
                        ui.row().w(32).justify_end().children(|ui| drop(ui.text(n).text_size(13).font_semibold()));
                        ui.row().w(130).gap(4).overflow_hidden().children(|ui| {
                            if g.is_empty() {
                                return;
                            }
                            if mine.is_empty() {
                                pill(ui, tr!("沒教訓"), l.err, l.err.alpha(0.12));
                            }
                            for x in &mine {
                                ui.key(&x.id, |ui| {
                                    pill(ui, &x.label, l.fg2, l.lit(0.6));
                                });
                            }
                        });
                    });
                    if r.clicked() {
                        self.dash.group = if on { None } else { Some(g.into()) };
                        self.dash.category = None;
                    }
                    if on {
                        let list: Vec<&Mistake> = ms.iter().filter(|m| m.group == g).copied().collect();
                        self.mistakes(ui, l, &list, &mine);
                    }
                });
            }
            if groups.len() > SHOWN {
                let name = if self.dash.all { tr!("less§收起").into() } else { tr!("其他 {} 類", groups.len() - SHOWN) };
                if ui.button(name).ghost().small().clicked() {
                    self.dash.all = !self.dash.all;
                }
            }
        });
        beside(ui, 1050.0, |ui, wide| {
            let hours = pick.days == 1;
            card(ui, l, part(wide, 0.56), if hours { tr!("每小時") } else { tr!("每天") }, "", |ui| {
                let hues = [l.err, l.accent, Color::hex(BLUE), Color::hex(TEAL), l.warn];
                let mut kinds: Vec<(String, Color)> = top.iter().zip(hues).map(|(t, c)| (t.to_string(), c)).collect();
                kinds.push((tr!("其他").into(), l.line_strong));
                let (step, n) = if hours { (DAY / 24, 24) } else { (DAY, pick.days) };
                let zone = zone() * 60_000;
                // The day or hour it is here now, the last of them.
                let first = (now() as i64 + zone) / step as i64 - n as i64 + 1;
                let mut stacks: Vec<Stack> = (0..n as i64).map(|i| Stack { at: moment(((first + i) * step as i64 - zone).max(0) as u64, hours), parts: vec![0.0; kinds.len()] }).collect();
                for m in &ms {
                    let i = (m.at as i64 + zone) / step as i64 - first;
                    if let Some(s) = usize::try_from(i).ok().and_then(|i| stacks.get_mut(i)) {
                        let k = kinds.iter().position(|k| k.0 == m.group).unwrap_or(kinds.len() - 1);
                        s.parts[k] += 1.0;
                    }
                }
                chart(ui, l, &stacks, &kinds, false, |v| if v.fract() == 0.0 { format!("{v:.0}") } else { format!("{v:.1}") });
            });
            card(ui, l, Sizing::FILL, "", "", |ui| {
                ui.row().w_fill().pb(8).items_center().children(|ui| {
                    ui.text(if self.dash.by_agent { tr!("Agent × 類別") } else { tr!("模型 × 類別") }).text_size(13).font_semibold();
                    ui.spacer();
                    let mut at = self.dash.by_agent as usize;
                    if segments(ui, l, &[tr!("模型"), "Agent"], &mut at) {
                        self.dash.by_agent = at == 1;
                    }
                });
                let agents = self.dash.by_agent;
                let row_of = |m: &Mistake| if agents { format!("@{}", or(&m.alias, "?")) } else { of(m) };
                let mut rows: Vec<(String, Vec<usize>)> = vec![];
                for m in &ms {
                    let name = row_of(m);
                    let k = top.iter().position(|t| *t == m.group).unwrap_or(top.len());
                    let at = rows.iter().position(|r| r.0 == name).unwrap_or_else(|| {
                        rows.push((name, vec![0; top.len() + 1]));
                        rows.len() - 1
                    });
                    rows[at].1[k] += 1;
                }
                rows.sort_by_key(|r| std::cmp::Reverse(r.1.iter().sum::<usize>()));
                let used: Vec<usize> = (0..=top.len()).filter(|k| rows.iter().any(|r| r.1[*k] > 0)).collect();
                let max = rows.iter().flat_map(|r| &r.1).copied().max().unwrap_or(1) as f32;
                let line = |ui: &mut Ui<'_>, name: &str, dim: bool, cell: &mut dyn FnMut(&mut Ui<'_>, usize)| {
                    ui.row().w_fill().h(30).gap(3).items_center().children(|ui| {
                        ui.row().w(120).children(|ui| drop(ui.text(name).text_size(12).text_color(if dim { l.dim } else { ink }).truncate()));
                        for i in 0..used.len() + 1 + !agents as usize {
                            ui.key(i, |ui| cell(ui, i));
                        }
                    });
                };
                let end = |ui: &mut Ui<'_>, s: &str, w: u32, ink: Color| ui.row().w(w).justify_end().children(|ui| drop(ui.text(s).text_size(12).text_color(ink)));
                line(ui, "", true, &mut |ui, i| match used.get(i) {
                    Some(&k) => {
                        let name = top.get(k).copied().unwrap_or(tr!("其他"));
                        ui.row().w(Sizing::FILL).center().overflow_hidden().children(|ui| drop(ui.text(name).text_size(11.5).text_color(l.dim).truncate()));
                    }
                    None if i == used.len() => end(ui, tr!("合計"), 34, l.dim),
                    None => end(ui, tr!("每百回合"), 54, l.dim),
                });
                for (name, counts) in &rows {
                    let total = counts.iter().sum::<usize>();
                    ui.key(name, |ui| line(ui, name, false, &mut |ui, i| match used.get(i) {
                        Some(&k) => {
                            let n = counts[k];
                            let bg = if n > 0 { l.err.alpha(0.12 + n as f32 / max * 0.58) } else { l.err.alpha(0.0) };
                            ui.row().w(Sizing::FILL).h(26).center().rounded(4).bg(bg).children(|ui| {
                                if n > 0 {
                                    ui.text(n).text_size(12);
                                }
                            });
                        }
                        None if i == used.len() => end(ui, &total.to_string(), 34, ink),
                        None => end(ui, &rate(name, total).map_or("—".into(), per), 54, ink),
                    }));
                }
            });
        });
    }

    /// A kind opened: its close kinds, each a click away from every time it happened.
    fn mistakes(&mut self, ui: &mut Ui<'_>, l: Look, ms: &[&Mistake], lessons: &[&Lesson]) {
        let ink = ui.theme().foreground;
        let mut cats: Vec<(&str, usize)> = vec![];
        for m in ms {
            match cats.iter_mut().find(|c| c.0 == m.category) {
                Some(c) => c.1 += 1,
                None => cats.push((&m.category, 1)),
            }
        }
        cats.sort_by_key(|c| std::cmp::Reverse(c.1));
        ui.column().w_fill().pl(30).py(6).gap(8).children(|ui| {
            if let [(only, _)] = cats[..] {
                ui.text(or(only, tr!("（沒有小類）"))).text_size(12).text_color(l.dim);
            } else {
                ui.flow().w_fill().gap(6).children(|ui| {
                    for (c, n) in &cats {
                        ui.key(c, |ui| {
                            let on = self.dash.category.as_deref() == Some(*c);
                            let (_, r) = ui.row().h(26).px(10).gap(6).items_center().rounded_full().border(1, if on { l.accent } else { l.line }).when(on, |r| r.bg(l.sel)).children_with_response(|ui| {
                                ui.text(or(c, tr!("（沒有小類）"))).text_size(12);
                                ui.text(n).text_size(12).font_semibold();
                            });
                            if r.clicked() {
                                self.dash.category = if on { None } else { Some(c.to_string()) };
                            }
                        });
                    }
                });
            }
            let shown: Vec<&&Mistake> = match &self.dash.category {
                Some(c) => ms.iter().filter(|m| m.category == *c).collect(),
                None if cats.len() == 1 => ms.iter().collect(),
                None => return,
            };
            let cols: [Col; 5] = [(tr!("時間"), 84.0, false), (tr!("種類"), 56.0, false), (tr!("誰"), 150.0, false), (tr!("教訓"), 70.0, false), (tr!("內容"), 0.0, false)];
            heads(ui, l, &cols);
            for m in shown {
                ui.key(&m.id, |ui| {
                    let ink = if m.chat_open { ink } else { ink.alpha(0.6) };
                    let r = line(ui, l, &cols, false, |ui, i| match i {
                        0 => {
                            let (mo, d, h, mi) = date(m.at);
                            figure(ui, &format!("{mo}/{d} {h:02}:{mi:02}"), l.dim);
                        }
                        1 => drop(pill(ui, match m.kind.as_str() { "task_failed" => tr!("失敗"), "task_back" => tr!("退回"), "doubt" => tr!("質疑"), "thumbs_down" => tr!("倒讚"), _ => tr!("出錯") }, l.err, l.err.alpha(0.12))),
                        2 => {
                            word(ui, &format!("@{}", or(&m.alias, "?")), ink);
                            word(ui, or(&m.model, tr!("沒記錄模型")), l.dim);
                        }
                        3 => match lessons.iter().find(|x| x.id == m.lesson) {
                            Some(x) => drop(pill(ui, &x.label, l.fg2, l.lit(0.6))),
                            None => word(ui, if m.lesson.is_empty() { "—" } else { "✓" }, l.dim),
                        },
                        _ => {
                            let refs: Vec<String> = m.msgs.iter().map(|n| format!("#{n}")).collect();
                            let from = or(&m.chat_title, &m.project_name);
                            ui.column().w_fill().gap(1).children(|ui| {
                                ui.text(&m.text).text_size(12.5).line_height(18).text_color(ink).w_fill();
                                ui.text(format_args!("{} {from}", refs.join(" "))).text_size(11.5).text_color(l.dim);
                            });
                        }
                    });
                    self.to_chat(&r, &m.chat, m.chat_open);
                });
            }
        });
    }
}

/// How often each kind of mistake was made, the most first, and how many have no kind yet.
fn kinds<'a>(ms: &[&'a Mistake]) -> (Vec<(&'a str, usize)>, usize) {
    let mut out: Vec<(&str, usize)> = vec![];
    let mut none = 0;
    for m in ms {
        match out.iter_mut().find(|g| g.0 == m.group) {
            _ if m.group.is_empty() => none += 1,
            Some(g) => g.1 += 1,
            None => out.push((&m.group, 1)),
        }
    }
    out.sort_by_key(|g| std::cmp::Reverse(g.1));
    (out, none)
}

/// The lessons after which the same mistake was made again, not counting the one each came from.
fn after_lessons<'a>(ms: &[&Mistake], lessons: &[&'a Lesson]) -> Vec<(&'a Lesson, usize)> {
    let again = |x: &Lesson| ms.iter().filter(|m| m.group == x.group && m.category == x.category && m.at > x.at && m.lesson != x.id && m.project == x.project).count();
    lessons.iter().map(|x| (*x, again(x))).filter(|x| x.1 > 0).collect()
}

/// What sort of help was asked for (the daemon's agents/master.rs, SORTS).
fn sort(s: &str) -> &'static str {
    match s {
        "check" => tr!("檢查"),
        "discuss" => tr!("討論"),
        "make" => tr!("做東西"),
        "look" => tr!("查資料"),
        _ => tr!("未分類"),
    }
}

fn fault(c: &str) -> &'static str {
    match c {
        "notfound" => tr!("找不到指令或檔案"),
        "auth" => tr!("權限或登入"),
        "timeout" => tr!("逾時"),
        "network" => tr!("網路或連線"),
        "args" => tr!("參數錯誤"),
        "exit" => tr!("指令本身失敗"),
        _ => tr!("其他"),
    }
}

/// When a limit starts anew (in seconds since 1970), and whether that is past: the number read is
/// then from the window before.
fn resets(at: Option<f64>) -> (String, bool) {
    let Some(at) = at.filter(|a| *a > 0.0) else { return (String::new(), false) };
    match ((at * 1000.0 - now() as f64) / 60_000.0).round() as i64 {
        ..=0 => (tr!("已重置").into(), true),
        m @ 1..60 => (tr!("{m} 分後重置"), false),
        m if (m + 30) / 60 < 48 => (tr!("{} 小時後重置", (m + 30) / 60), false),
        m => (tr!("{} 天後重置", (m + 720) / 1440), false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_written_as_the_app_does() {
        assert_eq!([999, 1500, 12_300, 2_500_000].map(tokens), ["999", "1.5k", "12k", "2.5M"]);
        assert_eq!([0, 999, 1000, -1_234_567].map(num), ["0", "999", "1,000", "−1,234,567"]);
        assert_eq!([0.0, 0.004, 1.5].map(money), ["$0.00", "<$0.01", "$1.50"]);
        assert_eq!([0, 5_000_000, 2_340_000_000].map(size), ["—", "5 MB", "2.3 GB"]);
    }

    #[test]
    fn a_mistake_made_after_its_lesson_counts_but_the_one_it_came_from_does_not() {
        let m = |at, lesson: &str, group: &str| Mistake { at, lesson: lesson.into(), group: group.into(), ..Default::default() };
        let all = [m(1, "", "a"), m(5, "L", "a"), m(9, "", "a"), m(9, "", "b"), m(9, "", "")];
        let all: Vec<&Mistake> = all.iter().collect();
        let l = Lesson { id: "L".into(), at: 4, group: "a".into(), ..Default::default() };
        assert_eq!(after_lessons(&all, &[&l]).iter().map(|x| x.1).collect::<Vec<_>>(), [1]);
        assert_eq!(kinds(&all), (vec![("a", 3), ("b", 1)], 1));
    }
}
