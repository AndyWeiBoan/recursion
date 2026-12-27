//! The Tasks page: at the left what every agent at work is on and what was done, by project or by
//! agent; at the right what the one picked did. What is told is the daemon's (recursiond's tasks.rs).

use crate::chat::{decide, flip, report, sub_name};
use crate::dash::segments;
use crate::icons;
use crate::look::{agent, ago, clock, day, dot, look, now, pulled, today, Look};
use crate::markdown;
use crate::model::{list, read, Chat, Kind, Msg, Project};
use crate::plan::{keeps_list, over, plain, step_at, step_of};
use crate::view::{Act, Window};
use cpui::{Color, Key, Sizing, Ui};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

/// How often what is on screen is asked for again.
const EVERY: Duration = Duration::from_secs(2);
/// How wide the list is at least and at most, what the details keep, and what the page must have for both.
const LIST: [f32; 2] = [320.0, 720.0];
const SIDE: f32 = 420.0;
const BOTH: f32 = 860.0;
/// The most of a project's agents in sight, and of what it had done.
const RUNS: f32 = 7.0 * RUN;
const PAST: f32 = 270.0;
/// Lines, each with the thin one over it; a day; what a card or a part of one begins with.
const RUN: f32 = 52.0;
const LINE: f32 = 52.0;
const DAY: f32 = 32.0;
const HEAD: f32 = 46.0;
const SUB: f32 = 32.0;
/// The line of what was done, and what is left under a card's last line.
const OVER: f32 = 44.0;
const FOOT: f32 = 6.0;
/// What a line begins with (a face, a tick), its room and the gap after it: all words begin under
/// each other. And its end: how long, or when.
const MARK: f32 = 20.0;
const GAP: f32 = 12.0;
/// From a card's edge to its words, and to what is picked in it.
const EDGE: f32 = 16.0;
const IN: f32 = 6.0;
/// How far in a chat's own lines stand.
const CHAT: f32 = 20.0;
/// The details' own edge, and the widest they are read at.
const PAD: f32 = 32.0;
const READ: f32 = 760.0;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Name {
    alias: String,
    kind: String,
}

/// An agent at work; at rest (`idle`), what it did last and when.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Run {
    from: String,
    status: String,
    since: u64,
    /// Its list, and the step it is on; neither if it wrote none.
    msg: String,
    step: Option<usize>,
    /// Its list's name.
    title: String,
    text: String,
    done: usize,
    of: usize,
    /// What the human said, to be told by when it has no list.
    asked: String,
    /// Its place among its chat's agents.
    n: usize,
    /// One at rest: when it ran last (0: never), and where that is put away.
    at: u64,
    recap: Option<u64>,
}

impl Run {
    fn idle(&self) -> bool {
        self.status == "idle"
    }

    fn what(&self) -> String {
        let asked = said(&self.asked);
        match self.status.as_str() {
            "waiting_permission" => tr!("等你核准：{}", if self.text.is_empty() { &asked } else { &self.text }),
            _ if !self.title.is_empty() => self.title.clone(),
            _ if !self.text.is_empty() => self.text.clone(),
            "compacting" => tr!("壓縮中…").into(),
            _ if !asked.is_empty() => asked,
            _ => tr!("思考中…").into(),
        }
    }
}

/// A list that had something done; from a daemon of before lists had names (`step`), a step of one.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Done {
    msg: String,
    step: Option<usize>,
    text: String,
    from: String,
    at: u64,
    took: u64,
    /// How many of its steps are done, and of how many.
    done: usize,
    of: usize,
    /// In which stretch put away its chat has it.
    recap: Option<u64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Of {
    panel: String,
    names: HashMap<String, Name>,
    runs: Vec<Run>,
    rest: Vec<Run>,
    done: Vec<Done>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Report {
    mark: String,
    chats: Vec<Of>,
}

/// One turn, with all it took; `of`: its chat, its agent and the message it was asked for by.
#[derive(Default)]
struct Turn {
    mark: String,
    of: (String, String, String),
    chat: Chat,
    asked: String,
}

/// What came of the daemon.
#[derive(Default)]
pub struct Told {
    report: Option<Report>,
    turn: Option<Turn>,
    /// It is of before there was this page.
    old: bool,
}

impl Told {
    pub fn report(&mut self, m: &mut Value) {
        if m["same"] != true {
            self.report = Some(read(m));
        }
    }

    pub fn turn(&mut self, m: &mut Value) {
        if m["same"] == true {
            return;
        }
        let word = |k: &str| m[k].as_str().unwrap_or_default().to_string();
        let (mark, of, asked) = (word("mark"), (word("panel"), word("from"), word("msg")), m["asked"]["text"].as_str().unwrap_or_default().to_string());
        let chat = Chat { messages: list(&mut m["messages"]), ..Default::default() };
        self.turn = Some(Turn { mark, of, chat, asked });
    }

    /// Whether an error only says that the daemon doesn't know this page.
    pub fn unknown(&mut self, error: &str) -> bool {
        let is = error.contains("unknown variant `tasks`") || error.contains("unknown variant `task_turn`");
        self.old |= is;
        is
    }
}

/// What is picked: a list that was done, or what an agent is on (`run`), wherever it gets to.
#[derive(Debug, Clone, Default, PartialEq)]
struct Sel {
    panel: String,
    from: String,
    msg: String,
    step: Option<usize>,
    recap: Option<u64>,
    run: bool,
}

impl Sel {
    fn of(c: &Of, r: &Run) -> Sel {
        Sel { panel: c.panel.clone(), from: r.from.clone(), msg: r.msg.clone(), step: r.step, recap: r.recap, run: !r.idle() }
    }
    fn past(c: &Of, d: &Done) -> Sel {
        Sel { panel: c.panel.clone(), from: d.from.clone(), msg: d.msg.clone(), step: d.step, recap: d.recap, run: false }
    }
    fn is(&self, o: &Sel) -> bool {
        self.panel == o.panel && self.from == o.from && self.run == o.run && (self.run || self.msg == o.msg && self.step == o.step)
    }
    fn turn(&self) -> (String, String, String) {
        (self.panel.clone(), self.from.clone(), self.msg.clone())
    }
}

#[derive(Default)]
pub struct State {
    /// A project's id, and a chat's of it: only these.
    project: Option<String>,
    chat: Option<String>,
    query: String,
    /// A list to pick one from is open: the keys are its.
    picking: bool,
    by_agent: bool,
    /// Projects folded, and those whose history was turned from what it is at first.
    folded: HashSet<String>,
    turned: HashSet<String>,
    sel: Option<Sel>,
    /// The keys went to another: it is brought into sight.
    moved: bool,
    /// The edge of the details, as it was taken hold of.
    held: Option<(f32, f32)>,
    /// In a narrow window the details are in place of the list.
    shown: bool,
    asked: Option<Instant>,
    /// What was answered here, by its request, and when.
    answered: HashMap<String, Instant>,
    asked_turn: Option<(Sel, Instant)>,
    /// The turn and step last opened at the right, and what is unfolded there.
    opened: Option<((String, String, String), Option<usize>)>,
    unfolded: HashSet<String>,
}

/// The human's own words of a message, on a line: not what it quotes.
fn said(text: &str) -> String {
    let own = text.lines().filter(|l| !l.trim_start().starts_with('>')).flat_map(str::split_whitespace);
    own.filter(|w| !w.starts_with("↩#")).collect::<Vec<_>>().join(" ")
}

/// How long ago a day was.
fn since(days: i64) -> String {
    match days {
        ..=0 => tr!("今天").into(),
        1 => tr!("昨天").into(),
        n @ 2..7 => tr!("{n} 天前"),
        n @ 7..30 => tr!("{} 週前", n / 7),
        n @ 30..365 => tr!("{} 個月前", n / 30),
        n => tr!("{} 年前", n / 365),
    }
}

/// A day as it is written: its year too, if that is another.
fn date(at: u64) -> String {
    let ((_, y, m, d), (_, this, ..)) = (day(at), day(now()));
    if y == this { tr!("{m} 月 {d} 日") } else { tr!("{y} 年 {m} 月 {d} 日") }
}

/// How long something took, roughly.
fn long(ms: u64) -> String {
    match ms / 1000 {
        s @ 0..60 => tr!("{} 秒", s.max(1)),
        s => tr!("{} 分", (s + 30) / 60),
    }
}

/// A line of what was done: a day, or a list of it.
enum Past<'a> {
    Day(u64),
    Step(&'a Of, &'a Done),
}

/// What these chats had done, the latest first, under its days.
fn past<'a>(chats: &[&'a Of]) -> Vec<Past<'a>> {
    let mut all: Vec<(&Of, &Done)> = chats.iter().flat_map(|c| c.done.iter().map(|d| (*c, d))).collect();
    all.sort_by(|a, b| (b.1.at, b.1.step).cmp(&(a.1.at, a.1.step)));
    let (mut out, mut last) = (Vec::with_capacity(all.len() + 8), None);
    for (c, d) in all {
        let on = day(d.at).0;
        if last.replace(on) != Some(on) {
            out.push(Past::Day(d.at));
        }
        out.push(Past::Step(c, d));
    }
    out
}

/// What the parts of the list share.
struct Side<'a> {
    l: Look,
    titles: HashMap<&'a str, (&'a Project, &'a str)>,
    sel: Option<Sel>,
    hit: Option<Sel>,
    /// All that can be picked, in the order it stands in.
    order: Vec<Sel>,
    moved: bool,
    /// Only one chat is looked at.
    one: bool,
}

impl<'a> Side<'a> {
    fn picked(&self, s: &Sel) -> bool {
        self.sel.as_ref().is_some_and(|x| x.is(s))
    }

    /// An agent at work: what it is on, who it is, and for how long; `whose`: the agent first.
    fn run(&mut self, ui: &mut Ui<'_>, c: &Of, r: &Run, whose: bool) {
        let (l, s, n) = (self.l, Sel::of(c, r), c.names.get(&r.from).cloned().unwrap_or_default());
        let on = self.picked(&s);
        let (what, ink) = match r.status.as_str() {
            "idle" => (if r.at == 0 { tr!("還沒執行過").into() } else if r.text.is_empty() { tr!("閒置").into() } else { r.text.clone() }, l.dim),
            "waiting_permission" => (r.what(), l.warn),
            _ => (r.what(), ui.theme().foreground),
        };
        let ended = if r.idle() { if r.at > 0 { ago(r.at) } else { String::new() } } else if r.since > 0 { tr!("{} 分", (now().saturating_sub(r.since) / 60_000).max(1)) } else { String::new() };
        let far = if r.of > 0 { format!("{} / {}", r.done, r.of) } else { String::new() };
        // Told by its list's name, the step it is on comes after how far it is.
        let step = if !r.idle() && !r.title.is_empty() && r.status != "waiting_permission" { r.text.clone() } else { String::new() };
        let sub = self.who(c, &n.alias, whose, [far, step].into_iter().filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" · "));
        let hit = line(ui, l, RUN, on, |ui| two(ui, l, &n.kind, (&what, ink), &sub, ended));
        if hit.clicked() {
            self.hit = Some(s.clone());
        }
        if on && self.moved {
            ui.scroll_into_view(&hit);
        }
        self.order.push(s);
    }

    /// Whose something is, and `more` of it: its project too if it stands under none (`whose`), and its
    /// chat unless there is only that one.
    fn who(&self, c: &Of, alias: &str, whose: bool, more: String) -> String {
        let of = self.titles.get(c.panel.as_str());
        let many = of.is_some_and(|t| t.0.chats.iter().filter(|c| c.kind == Kind::Chat).count() > 1);
        let place = match of {
            Some((p, title)) if whose => format!("{} › {title}", p.name),
            Some((_, title)) if many && !self.one => title.to_string(),
            _ => String::new(),
        };
        [format!("@{alias}"), place, more].into_iter().filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" · ")
    }

    /// These agents; of a project no more than so many in sight.
    fn runs(&mut self, ui: &mut Ui<'_>, all: &[(&Of, &Run)], whose: bool, most: f32) {
        let each = |ui: &mut Ui<'_>| {
            for (c, r) in all {
                ui.key((&c.panel, &r.from), |ui| self.run(ui, c, r, whose));
            }
        };
        if whose {
            ui.column().w_fill().px(IN).children(each);
        } else {
            ui.scroll().w_fill().max_h(most).children(|ui| ui.column().w_fill().px(IN).children(each));
        }
    }

    /// What was done, under its days, no higher than `most`. The day of what is in sight stays above it.
    fn past(&mut self, ui: &mut Ui<'_>, lines: &[Past<'_>], most: f32) {
        let l = self.l;
        let head = |ui: &mut Ui<'_>, at: u64| {
            let page = ui.theme().background;
            ui.row().w_fill().h(DAY).pl(EDGE - IN + MARK + GAP).pt(4).gap(8).items_center().bg(page).children(|ui| {
                ui.text(since(today() - day(at).0)).text_size(12.5).text_color(l.dim);
                ui.text(date(at)).text_size(12.5).text_color(l.dim);
            });
        };
        self.order.extend(lines.iter().filter_map(|p| if let Past::Step(c, d) = p { Some(Sel::past(c, d)) } else { None }));
        let high = lines.iter().map(|p| if matches!(p, Past::Day(_)) { DAY } else { LINE }).sum::<f32>().min(most);
        let to = self.moved.then(|| lines.iter().position(|p| matches!(p, Past::Step(c, d) if self.picked(&Sel::past(c, d))))).flatten();
        ui.stack().w_fill().h(high).px(IN).children(|ui| {
            let area = ui.list(lines.len()).w(Sizing::FILL).h(Sizing::FILL).estimated_row_height(LINE).show(|ui, i| ui.column().w_fill().children(|ui| match &lines[i] {
                Past::Day(at) => head(ui, *at),
                Past::Step(c, d) => {
                    let s = Sel::past(c, d);
                    let on = self.picked(&s);
                    let n = c.names.get(&d.from).cloned().unwrap_or_default();
                    let ink = if on { ui.theme().foreground } else { l.fg2 };
                    let far = if d.of == 0 { String::new() } else if d.done < d.of { format!("{} / {}", d.done, d.of) } else { tr!("{} 步", d.of) };
                    let sub = self.who(c, &n.alias, false, far);
                    let hit = line(ui, l, LINE, on, |ui| two(ui, l, &n.kind, (&d.text, ink), &sub, clock(d.at)));
                    if hit.clicked() {
                        self.hit = Some(s);
                    }
                }
            }));
            if let Some(i) = to {
                // Not under the day that stays.
                ui.scroll_to_row(&area, i.saturating_sub(1));
                ui.scroll_to_row(&area, i);
            }
            let (top, off) = ui.top_row(&area);
            if top > 0 || off > 0.0 {
                let until = top.min(lines.len().saturating_sub(1));
                if let Some(at) = lines[..=until].iter().rev().find_map(|p| if let Past::Day(at) = p { Some(*at) } else { None }) {
                    head(ui, at);
                }
            }
        });
    }
}

/// A line of the list, in the look of what is picked if it is.
fn line(ui: &mut Ui<'_>, l: Look, high: f32, on: bool, f: impl FnOnce(&mut Ui<'_>)) -> cpui::Response {
    let row = ui.row().w_fill().h(high).px(EDGE - IN).gap(GAP).items_center().rounded(8).when(on, |r| r.bg(l.sel)).when(!on, |r| r.hover(|s| s.bg(l.lit(0.4))));
    row.children_with_response(f).1
}

/// What stands in a line: a face, what was done over whose it is, and when.
fn two(ui: &mut Ui<'_>, l: Look, kind: &str, (what, ink): (&str, Color), sub: &str, end: String) {
    ui.row().w(MARK).center().children(|ui| agent(ui, kind, 22, true));
    ui.column().w(Sizing::FILL).gap(1).children(|ui| {
        ui.text(what).text_size(14).text_color(ink).truncate().w_fill();
        ui.text(sub).text_size(12).text_color(l.dim).truncate().w_fill();
    });
    ui.text(end).tabular_nums(true).text_size(12.5).text_color(l.dim);
}

/// Parts a card from edge to edge.
fn part(ui: &mut Ui<'_>, l: Look) {
    ui.column().w_fill().h(1).bg(l.line).children(|_| {});
}

/// What a part of a card is, before its name.
fn mark(ui: &mut Ui<'_>, icon: crate::look::Icon, color: Color) {
    ui.row().w(MARK).justify_center().children(|ui| drop(ui.icon(icon).size(17).text_color(color)));
}

fn ring(ui: &mut Ui<'_>, l: Look) {
    ui.column().size(8, 8).rounded_full().border(1.5, l.dim2).children(|_| {});
}

/// Agents that stand alike.
struct Group<'a> {
    key: &'static str,
    name: &'static str,
    color: Color,
    of: Vec<(&'a Of, &'a Run)>,
}

fn groups<'a>(l: Look, all: &[(&'a Of, &'a Run)]) -> [Group<'a>; 3] {
    let of = |f: fn(&Run) -> bool| all.iter().copied().filter(|(_, r)| f(r)).collect();
    [
        Group { key: ":wait", name: tr!("等你"), color: l.warn, of: of(|r| r.status == "waiting_permission") },
        Group { key: ":run", name: tr!("執行中"), color: l.fg2, of: of(|r| !r.idle() && r.status != "waiting_permission") },
        Group { key: ":idle", name: tr!("閒置"), color: l.dim, of: of(Run::idle) },
    ]
}

/// A group's line, that folds it; true if it is open.
fn group(ui: &mut Ui<'_>, l: Look, g: &Group, key: String, folded: &mut HashSet<String>) -> bool {
    let open = !folded.contains(&key);
    let (_, hit) = ui.row().w_fill().h(SUB).px(EDGE).gap(GAP).items_center().hover(|s| s.bg(l.lit(0.4))).children_with_response(|ui| {
        ui.row().w(MARK).center().children(|ui| if g.key == ":idle" { ring(ui, l) } else { dot(ui, 8.0, g.color) });
        let ink = if g.key == ":wait" { l.warn } else { l.dim };
        ui.row().w(Sizing::FILL).gap(6).children(|ui| {
            ui.text(g.name).text_size(12.5).text_color(ink);
            ui.text(g.of.len()).tabular_nums(true).text_size(12.5).text_color(ink);
        });
        folds(ui, open, l.dim);
    });
    if hit.clicked() {
        flip(folded, &key);
    }
    open
}

/// Agents in a card, by how they stand; `whose`: of every project, and all in sight.
fn grouped(ui: &mut Ui<'_>, side: &mut Side<'_>, all: &[(&Of, &Run)], id: &str, folded: &mut HashSet<String>, whose: bool) {
    let l = side.l;
    for g in groups(l, all).into_iter().filter(|g| !g.of.is_empty()) {
        ui.key(g.key, |ui| if group(ui, l, &g, format!("{id}{}", g.key), folded) {
            side.runs(ui, &g.of, whose, RUNS);
        });
    }
    ui.column().w_fill().h(FOOT).children(|_| {});
}

fn tick(ui: &mut Ui<'_>, l: Look, room: f32) {
    ui.row().w(room).justify_center().children(|ui| drop(ui.icon(icons::CHECK.thick(15.0)).size(15).text_color(l.dim)));
}

/// A card's line that folds what is under it.
fn folds(ui: &mut Ui<'_>, open: bool, color: Color) {
    ui.icon(if open { icons::DROPDOWN } else { icons::EXPAND }).size(13).text_color(color);
}

/// The arrow that folds a project; true once clicked.
fn arrow(ui: &mut Ui<'_>, l: Look, open: bool) -> bool {
    let (_, r) = ui.row().size(26, 26).mr(-7).center().rounded(7).hover(|s| s.bg(l.lit(0.6))).children_with_response(|ui| {
        ui.icon(if open { icons::DROPDOWN } else { icons::EXPAND }).size(13).text_color(l.dim);
    });
    r.clicked()
}

/// What to look at, out of many: with a box to find one by, if they are more than one sees at once.
fn pick(ui: &mut Ui<'_>, l: Look, cur: Option<&str>, every: &str, of: &[(&str, &str, usize)], most: f32, (query, picking): (&mut String, &mut bool)) -> Option<Option<String>> {
    let name = cur.and_then(|c| of.iter().find(|x| x.0 == c)).map_or(every, |x| x.1);
    let (_, by) = ui.row().h(36).px(8).gap(6).items_center().rounded(9).hover(|s| s.bg(l.lit(0.6))).children_with_response(|ui| {
        ui.row().max_w(most).children(|ui| drop(ui.text(name).text_size(if most < 130.0 { 16.0 } else { 19.0 }).font_semibold().truncate()));
        ui.icon(icons::DROPDOWN).size(13).text_color(l.dim);
    });
    if by.clicked() {
        query.clear();
    }
    let mut out = None;
    ui.popover(&by).w(270).children(|ui| {
        *picking = true;
        if of.len() > 6 {
            ui.text_input(query).placeholder(tr!("搜尋…")).small().w_fill().autofocus();
        }
        let part = query.trim().to_lowercase();
        let mut line = |ui: &mut Ui<'_>, id: Option<&str>, name: &str, runs: usize| {
            let (_, r) = ui.row().w_fill().h(32).px(8).gap(8).items_center().rounded(7).hover(|s| s.bg(l.sel)).children_with_response(|ui| {
                ui.text(name).text_size(13).truncate().w_fill();
                if runs > 0 {
                    ui.text(tr!("{runs} 位在跑")).text_size(11.5).text_color(l.dim);
                }
                if id == cur {
                    ui.icon(icons::CHECK).size(13);
                }
            });
            if r.clicked() {
                out = Some(id.map(str::to_string));
            }
        };
        ui.scroll().w_fill().max_h(320).children(|ui| ui.column().w_fill().children(|ui| {
            if part.is_empty() {
                ui.key("", |ui| line(ui, None, every, of.iter().map(|x| x.2).sum()));
            }
            for (id, name, runs) in of.iter().filter(|x| x.1.to_lowercase().contains(&part)) {
                ui.key(id, |ui| line(ui, Some(id), name, *runs));
            }
        }));
        if out.is_some() {
            ui.close_popover();
        }
    });
    out
}

/// Edged as the settings' cards are.
fn card(ui: &mut Ui<'_>, l: Look, f: impl FnOnce(&mut Ui<'_>)) {
    ui.column().w_fill().rounded(12).border(1, l.line_strong.alpha(l.line_strong.a * 0.6)).max_h(10_000).overflow_hidden().children(f);
}

/// What was done: a line with how much, and under it all of it. `within`: among a chat's own lines,
/// not parted from them.
fn history(ui: &mut Ui<'_>, side: &mut Side<'_>, turned: &mut HashSet<String>, id: &str, chats: &[&Of], within: bool) {
    let l = side.l;
    let n: usize = chats.iter().map(|c| c.done.len()).sum();
    if n == 0 {
        return;
    }
    let open = turned.contains(id);
    if !within {
        part(ui, l);
    }
    let (_, hit) = ui.row().w_fill().h(if within { SUB } else { OVER }).px(EDGE).gap(GAP).items_center().hover(|s| s.bg(l.lit(0.4))).children_with_response(|ui| {
        mark(ui, icons::RECENT, l.dim);
        ui.row().w(Sizing::FILL).gap(6).children(|ui| {
            ui.text(tr!("歷史")).text_size(12.5).text_color(l.dim);
            ui.text(n).tabular_nums(true).text_size(12.5).text_color(l.dim);
        });
        folds(ui, open, l.dim);
    });
    if hit.clicked() {
        flip(turned, id);
    }
    if open {
        side.past(ui, &past(chats), PAST);
        ui.column().w_fill().h(FOOT).children(|_| {});
    }
}

/// The chats there is something to tell of: more than one stand apart.
fn told<'a>(chats: &[&'a Of]) -> Vec<&'a Of> {
    chats.iter().copied().filter(|c| c.runs.len() + c.rest.len() + c.done.len() > 0).collect()
}

/// A few words for what is folded.
fn summary(ui: &mut Ui<'_>, l: Look, all: &[(&Of, &Run)]) {
    let waits = all.iter().filter(|(_, r)| r.status == "waiting_permission").count();
    let runs = all.iter().filter(|(_, r)| !r.idle()).count() - waits;
    if waits > 0 {
        ui.text(tr!("{waits} 位等你")).text_size(12.5).text_color(l.warn);
    }
    if runs > 0 {
        ui.text(tr!("{runs} 位在跑")).text_size(12.5).text_color(l.dim);
    }
    let last = all.iter().map(|(_, r)| r.at).max().unwrap_or(0);
    if runs + waits == 0 && last > 0 {
        ui.text(tr!("最後執行：{}", ago(last))).text_size(12.5).text_color(l.dim);
    }
}

/// One of a project's chats: its line, that folds it, and under it its agents and what they did.
fn one_chat(ui: &mut Ui<'_>, side: &mut Side<'_>, c: &Of, folded: &mut HashSet<String>, turned: &mut HashSet<String>) {
    let (l, all) = (side.l, everyone(&[c]));
    let key = format!("chat:{}", c.panel);
    let open = !folded.contains(&key);
    let title = side.titles.get(c.panel.as_str()).map_or("", |t| t.1);
    let ink = if all.iter().any(|(_, r)| !r.idle()) { ui.theme().foreground } else { l.fg2 };
    let (_, hit) = ui.row().w_fill().h(OVER).px(EDGE).gap(GAP).items_center().hover(|s| s.bg(l.lit(0.4))).children_with_response(|ui| {
        mark(ui, icons::CHAT, l.dim);
        ui.text(title).text_size(14).font_medium().text_color(ink).truncate().w_fill();
        if !open {
            summary(ui, l, &all);
        }
        folds(ui, open, l.dim);
    });
    if hit.clicked() {
        flip(folded, &key);
    }
    if !open {
        return;
    }
    // Its name stands above: not at each agent too.
    let was = std::mem::replace(&mut side.one, true);
    ui.column().w_fill().pl(CHAT).children(|ui| {
        grouped(ui, side, &all, &c.panel, folded, false);
        history(ui, side, turned, &c.panel, &[c], true);
    });
    ui.column().w_fill().h(FOOT).children(|_| {});
    side.one = was;
}

/// All the agents of these chats, each always at its own place, at work or not.
fn everyone<'a>(chats: &[&'a Of]) -> Vec<(&'a Of, &'a Run)> {
    chats.iter().flat_map(|c| {
        let mut all: Vec<_> = c.runs.iter().chain(&c.rest).map(|r| (*c, r)).collect();
        all.sort_by_key(|(_, r)| r.n);
        all
    }).collect()
}

impl Window {
    pub fn tasks_page(&mut self, ui: &mut Ui<'_>) {
        let l = look(ui);
        let mut st = std::mem::take(&mut self.tasks);
        let Some(report) = self.model.tasks.report.take() else {
            self.ask_tasks(ui, &mut st, "");
            self.tasks = st;
            ui.column().fill().center().children(|ui| {
                ui.text(if self.model.tasks.old { tr!("背景程式還是舊版，更新後就看得到任務") } else { tr!("載入中…") }).text_size(13).text_color(l.dim);
            });
            return;
        };
        follow(&mut st, &report);
        let wide = ui.available_width() >= BOTH;
        let mut to = None;
        let room = ui.available_width();
        let most = (room - SIDE).clamp(LIST[0], LIST[1]);
        let list = self.prefs.tasks.clamp(LIST[0], most);
        ui.row().fill().items_stretch().children(|ui| {
            if wide || !st.shown {
                ui.column().w(if wide { Sizing::from(list) } else { Sizing::FILL }).h_fill().px(16).pt(18).children(|ui| {
                    ui.key("list", |ui| self.tasks_head(ui, l, &mut st, &report));
                    // The most a card may be: what is left under the head.
                    let high = (ui.window_size().1 - 160.0).max(200.0);
                    ui.column().w_fill().h(Sizing::FILL).children(|ui| to = self.tasks_list(ui, l, &mut st, &report, wide, high));
                });
            }
            if wide {
                let edge = ui.canvas(5, Sizing::FILL).aria_role(cpui::accesskit::Role::Splitter).aria_label(tr!("清單的寬度")).paint(|p| {
                    let h = p.size().1;
                    p.rect(cpui::Rect::new(2.0, 0.0, 1.0, h), l.line);
                });
                if edge.hovered() || edge.pressed() {
                    ui.set_cursor(cpui::CursorIcon::ResizeHorizontal);
                }
                if let Some((was, by)) = pulled(ui, &edge, &mut st.held, list) {
                    self.prefs.tasks = (was + by).clamp(LIST[0], most);
                }
            }
            if wide || st.shown {
                ui.column().w(Sizing::FILL).h_fill().children(|ui| self.tasks_side(ui, l, &mut st, &report, wide));
            }
        });
        if let Some(s) = to {
            (st.sel, st.shown) = (Some(s), true);
            ui.request_repaint();
        }
        self.ask_tasks(ui, &mut st, &report.mark);
        self.model.tasks.report = Some(report);
        self.tasks = st;
    }

    fn ask_tasks(&mut self, ui: &mut Ui<'_>, st: &mut State, have: &str) {
        if self.away.is_some() || self.model.tasks.old {
            return;
        }
        if st.asked.is_none_or(|at| at.elapsed() >= EVERY) {
            st.asked = Some(Instant::now());
            self.send(json!({ "t": "tasks", "have": have }));
        }
        if let Some(s) = &st.sel {
            let asked = st.asked_turn.as_ref().filter(|(x, _)| x.turn() == s.turn() && x.recap == s.recap && x.run == s.run);
            // One that is over is asked for once.
            if asked.is_none_or(|(_, at)| s.run && at.elapsed() >= EVERY) {
                let have = self.model.tasks.turn.as_ref().filter(|t| t.of == s.turn()).map_or("", |t| &t.mark);
                self.send(json!({ "t": "task_turn", "panel": s.panel, "from": s.from, "msg": s.msg, "recap": s.recap, "have": have }));
                st.asked_turn = Some((s.clone(), Instant::now()));
            }
        }
        ui.request_repaint_after(EVERY);
    }

    /// The projects there are, each with its chats that have something to tell.
    fn tasks_of<'a>(&'a self, report: &'a Report) -> Vec<(&'a Project, Vec<&'a Of>)> {
        let mut all: Vec<_> = self.model.projects.iter().filter(|p| !p.chats.is_empty()).collect();
        all.sort_by_cached_key(|p| p.name.to_lowercase());
        all.into_iter().map(|p| (p, p.chats.iter().filter_map(|x| report.chats.iter().find(|c| c.panel == x.panel)).collect())).collect()
    }

    /// Which project and chat, and by which of the two ways.
    fn tasks_head(&self, ui: &mut Ui<'_>, l: Look, st: &mut State, report: &Report) {
        let all = self.tasks_of(report);
        let runs = |all: &[&Of]| all.iter().map(|c| c.runs.len()).sum::<usize>();
        // Gone since it was picked.
        if st.project.as_ref().is_some_and(|p| !all.iter().any(|x| x.0.id == *p)) {
            (st.project, st.chat) = (None, None);
        }
        st.picking = false;
        // Beside the switch at the right; two share it.
        let most = ((ui.available_width() - 190.0) / if st.project.is_some() { 2.0 } else { 1.0 }).clamp(60.0, 260.0);
        ui.row().w_fill().pb(16).gap(2).items_center().children(|ui| {
            let names: Vec<(&str, &str, usize)> = all.iter().map(|(p, c)| (p.id.as_str(), p.name.as_str(), runs(c))).collect();
            let to = ui.row().ml(-8).children(|ui| ui.key("project", |ui| pick(ui, l, st.project.as_deref(), tr!("所有專案"), &names, most, (&mut st.query, &mut st.picking))));
            if let Some(p) = to {
                (st.project, st.chat, st.sel) = (p, None, None);
            }
            if let Some((p, chats)) = all.iter().find(|(p, _)| Some(&p.id) == st.project.as_ref()) {
                ui.text("/").text_size(20).text_color(l.dim2);
                let count = |panel: &str| chats.iter().filter(|o| o.panel == panel).map(|o| o.runs.len()).sum();
                let names: Vec<(&str, &str, usize)> = p.chats.iter().filter(|c| c.kind == Kind::Chat).map(|c| (c.panel.as_str(), c.title.as_str(), count(&c.panel))).collect();
                if let Some(c) = ui.key("chat", |ui| pick(ui, l, st.chat.as_deref(), tr!("所有聊天"), &names, most, (&mut st.query, &mut st.picking))) {
                    (st.chat, st.sel) = (c, None);
                }
            }
            ui.spacer();
            let n: usize = here(all, st).iter().map(|(_, c)| runs(c)).sum();
            let mut at = st.by_agent as usize;
            if segments(ui, l, &[tr!("one§專案"), &if n > 0 { format!("Agent {n}") } else { "Agent".into() }], &mut at) {
                (st.by_agent, st.sel) = (at == 1, None);
            }
        });
    }

    fn tasks_list(&self, ui: &mut Ui<'_>, l: Look, st: &mut State, report: &Report, wide: bool, high: f32) -> Option<Sel> {
        let titles = self.model.projects.iter().flat_map(|p| p.chats.iter().map(move |c| (c.panel.as_str(), (p, c.title.as_str())))).collect();
        let mut side = Side { l, titles, sel: st.sel.clone(), hit: None, order: vec![], moved: std::mem::take(&mut st.moved), one: st.chat.is_some() };
        let here = here(self.tasks_of(report), st);
        let nothing = |ui: &mut Ui<'_>, words: &str| ui.row().px(EDGE).py(13).children(|ui| drop(ui.text(words).text_size(14).text_color(l.dim)));
        ui.scroll().fill().children(|ui| ui.column().w_fill().pb(24).gap(18).children(|ui| {
            if st.by_agent {
                let all: Vec<_> = here.iter().flat_map(|h| everyone(&h.1)).collect();
                card(ui, l, |ui| if all.is_empty() { nothing(ui, tr!("還沒有 agent")) } else {
                    ui.column().w_fill().h(FOOT).children(|_| {});
                    grouped(ui, &mut side, &all, "", &mut st.folded, true);
                });
            } else if st.project.is_some() {
                let chats = here.first().map(|h| h.1.clone()).unwrap_or_default();
                let told = told(&chats);
                if told.len() > 1 {
                    for c in told {
                        ui.key(&c.panel, |ui| card(ui, l, |ui| one_chat(ui, &mut side, c, &mut st.folded, &mut st.turned)));
                    }
                    return;
                }
                let (runs, lines) = (everyone(&chats), past(&chats));
                let id = st.project.clone().unwrap_or_default();
                card(ui, l, |ui| if runs.is_empty() { nothing(ui, tr!("還沒有 agent")) } else {
                    ui.column().w_fill().h(FOOT).children(|_| {});
                    grouped(ui, &mut side, &runs, &id, &mut st.folded, false);
                });
                let shown = |g: &Group| if st.folded.contains(&format!("{id}{}", g.key)) { SUB } else { SUB + (g.of.len() as f32 * RUN).min(RUNS) };
                let left = high - 26.0 - 2.0 * FOOT - groups(l, &runs).iter().filter(|g| !g.of.is_empty()).map(shown).sum::<f32>();
                card(ui, l, |ui| if lines.is_empty() { nothing(ui, tr!("還沒有做完的事")) } else { side.past(ui, &lines, left.max(PAST)) });
            } else {
                for (p, chats) in &here {
                    ui.key(&p.id, |ui| card(ui, l, |ui| {
                        let (all, open) = (everyone(chats), !st.folded.contains(&p.id));
                        ui.row().w_fill().h(HEAD).px(EDGE).gap(GAP).items_center().children(|ui| {
                            // Bright while anyone is at work.
                            let name = if all.iter().any(|(_, r)| !r.idle()) { ui.theme().foreground } else { l.fg2 };
                            mark(ui, icons::FOLDER, l.dim);
                            let name = ui.text(&p.name).text_size(15).font_medium().text_color(name).truncate().response();
                            if name.clicked() {
                                (st.project, st.sel) = (Some(p.id.clone()), None);
                            }
                            ui.spacer();
                            if !open {
                                summary(ui, l, &all);
                            }
                            if arrow(ui, l, open) {
                                flip(&mut st.folded, &p.id);
                            }
                        });
                        if open {
                            let told = told(chats);
                            if told.len() > 1 {
                                for c in told {
                                    ui.key(&c.panel, |ui| {
                                        part(ui, l);
                                        one_chat(ui, &mut side, c, &mut st.folded, &mut st.turned);
                                    });
                                }
                            } else {
                                if all.is_empty() {
                                    nothing(ui, tr!("還沒有 agent"));
                                } else {
                                    grouped(ui, &mut side, &all, &p.id, &mut st.folded, false);
                                }
                                history(ui, &mut side, &mut st.turned, &p.id, chats, false);
                            }
                        }
                    }));
                }
            }
        }));
        // One at work at once, where the details have a place of their own; with none, what was done last.
        if wide && st.sel.is_none() {
            let last = || report.chats.iter().filter(|c| side.titles.contains_key(c.panel.as_str())).flat_map(|c| c.done.iter().map(move |d| (c, d))).max_by_key(|(_, d)| d.at).map(|(c, d)| Sel::past(c, d));
            st.sel = side.order.iter().find(|s| s.run).cloned().or_else(|| last().filter(|_| st.project.is_none() && !st.by_agent)).or_else(|| side.order.first().cloned());
            if st.sel.is_some() {
                ui.request_repaint();
            }
        }
        let step = if st.picking { 0 } else if ui.take_key(Key::Down) { 1 } else if ui.take_key(Key::Up) { -1 } else { 0 };
        if step != 0 && !side.order.is_empty() {
            let at = side.order.iter().position(|s| side.picked(s)).map_or(0, |i| i.saturating_add_signed(step).min(side.order.len() - 1));
            (st.sel, st.moved) = (side.order.get(at).cloned(), true);
            ui.request_repaint();
        }
        side.hit
    }

    fn tasks_side(&mut self, ui: &mut Ui<'_>, l: Look, st: &mut State, report: &Report, wide: bool) {
        let Some(s) = st.sel.clone() else {
            ui.row().p(EDGE).children(|ui| drop(ui.text(tr!("點左邊任何一件，這裡看細節")).text_size(13).text_color(l.dim)));
            return;
        };
        let of = report.chats.iter().find(|c| c.panel == s.panel);
        let n = of.and_then(|c| c.names.get(&s.from)).cloned().unwrap_or_default();
        let place = self.model.projects.iter().find_map(|p| p.chats.iter().find(|c| c.panel == s.panel).map(|c| format!("{} › {}", p.name, c.title))).unwrap_or_default();
        let run = of.filter(|_| s.run).and_then(|c| c.runs.iter().find(|r| r.from == s.from));
        let rest = of.filter(|_| !s.run).and_then(|c| c.rest.iter().find(|r| r.from == s.from && r.msg == s.msg));
        let done = of.filter(|_| !s.run).and_then(|c| c.done.iter().find(|d| d.msg == s.msg && d.step == s.step));
        // What it did, once that came: until then of the turn it was in, if the agent is the same.
        let turn = self.model.tasks.turn.take();
        let here = turn.as_ref().filter(|t| t.of == s.turn() || s.run && t.of.0 == s.panel && t.of.1 == s.from);
        let pad = if wide { PAD } else { EDGE };
        let head = |ui: &mut Ui<'_>, words: &str| drop(ui.text(words).tabular_nums(true).text_size(13).font_medium().text_color(l.dim));
        let whose = (&s.panel, &s.from, if s.run { "" } else { &s.msg }, s.step.filter(|_| !s.run));
        ui.key(whose, |ui| ui.scroll().fill().children(|ui| ui.column().w_fill().max_w(READ + 2.0 * pad).px(pad).pt(if wide { 24 } else { 0 }).pb(PAD).children(|ui| {
            if !wide {
                ui.row().ml(-8).py(10).children(|ui| if ui.button(tr!("返回")).icon(icons::BACK).small().ghost().clicked() {
                    st.shown = false;
                });
            }
            let step = here.and_then(|t| t.chat.messages.iter().find(|m| m.id == s.msg)?.todos.get(s.step?));
            let title = run.map(|r| if r.title.is_empty() { r.what() } else { r.title.clone() }).or(done.map(|d| d.text.clone())).or(rest.map(|r| r.text.clone()).filter(|t| !t.is_empty())).or(step.map(|t| t.text.clone())).unwrap_or_default();
            let how = match (run, done) {
                (Some(r), _) if r.since == 0 => tr!("正在做").into(),
                (Some(r), _) => tr!("正在做，這輪跑了 {} 分", (now().saturating_sub(r.since) / 60_000).max(1)),
                (_, Some(d)) => {
                    let days = today() - day(d.at).0;
                    let when = if days < 7 { tr!("{}，{} {} 做完", since(days), date(d.at), clock(d.at)) } else { tr!("{} {} 做完", date(d.at), clock(d.at)) };
                    if d.took > 0 { tr!("{when}，花了 {}", long(d.took)) } else { when }
                }
                _ => match rest {
                    Some(r) if r.at == 0 => tr!("還沒執行過").into(),
                    Some(r) => tr!("最後執行：{}", ago(r.at)),
                    None => tr!("這輪結束了").into(),
                },
            };
            let who = format!("@{}", n.alias);
            let (title, sub) = if title.is_empty() { (who, vec![place, how]) } else { (title, vec![who, place, how]) };
            let sub = sub.into_iter().filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" · ");
            ui.row().w_fill().gap(EDGE).items_center().children(|ui| {
                agent(ui, &n.kind, 36, true);
                ui.column().w(Sizing::FILL).gap(2).children(|ui| {
                    ui.text(title).text_size(19).line_height(27).font_semibold().selectable().w_fill();
                    ui.text(sub).tabular_nums(true).text_size(13).line_height(19).text_color(l.dim).w_fill();
                });
                let (_, go) = ui.row().h(32).px(12).gap(8).items_center().rounded(8).bg(l.sel).hover(|x| x.bg(l.lit(1.2))).children_with_response(|ui| {
                    ui.icon(icons::CHAT).size(15);
                    ui.text(tr!("到聊天看")).text_size(13);
                });
                if go.clicked() {
                    self.acts.push(Act::Open(s.panel.clone()));
                }
            });
            if rest.is_some_and(|r| r.msg.is_empty()) {
                return;
            }
            let Some(t) = here else {
                ui.row().pt(24).children(|ui| drop(ui.text(tr!("載入中…")).text_size(12.5).text_color(l.dim)));
                return;
            };
            let waits = run.is_some_and(|r| r.status == "waiting_permission");
            let todos = list_of(&t.chat, &s);
            if !todos.is_empty() {
                // How far it is: a piece for each step.
                let ink = ui.theme().foreground;
                ui.row().w_fill().pt(24).gap(4).children(|ui| for (i, t) in todos.iter().enumerate() {
                    let color = match t.state.as_str() {
                        "done" => l.dim,
                        "doing" if waits => l.warn,
                        "doing" if s.run => ink,
                        _ => l.sel,
                    };
                    ui.key(i, |ui| ui.column().w(Sizing::FILL).h(4).rounded(2).bg(color).children(|_| {}));
                });
            }
            // What it may not do without a yes, answered here as in its chat. One just answered is gone
            // until the daemon tells; back if it still waits.
            st.answered.retain(|_, at| at.elapsed() < 3 * EVERY);
            for m in t.chat.messages.iter().filter(|m| run.is_some() && m.kind == "permission" && m.state == "pending") {
                if st.answered.contains_key(&m.request_id) {
                    continue;
                }
                ui.key(&m.id, |ui| ui.column().w_fill().pt(24).children(|ui| card(ui, l, |ui| ui.column().w_fill().p(EDGE).gap(10).children(|ui| {
                    ui.text(tr!("@{} 想要使用 {}", n.alias, m.tool)).text_size(13).font_medium().text_color(l.warn);
                    if decide(ui, &mut self.acts, m) {
                        st.answered.insert(m.request_id.clone(), Instant::now());
                        (st.asked, st.asked_turn) = (None, None);
                        ui.request_repaint();
                    }
                }))));
            }
            let asked = said(&t.asked);
            if !asked.is_empty() {
                ui.column().w_fill().pt(PAD).gap(8).children(|ui| {
                    head(ui, tr!("你交代的"));
                    ui.scroll().w_fill().max_h(168).children(|ui| drop(ui.text(asked).text_size(15).line_height(24).selectable().w_fill()));
                });
            }
            ui.column().w_fill().pt(PAD).pb(8).children(|ui| {
                let done = todos.iter().filter(|t| t.state == "done").count();
                if todos.is_empty() { head(ui, tr!("這輪做了什麼")) } else { head(ui, &tr!("步驟 {done} / {}", todos.len())) }
            });
            let now = (t.of.clone(), s.step);
            if st.opened.as_ref() != Some(&now) {
                // Another's: all as at first. The next step of the same turn: that one is opened too.
                if st.opened.as_ref().is_none_or(|o| o.0 != now.0 || !s.run && s.step.is_some()) {
                    st.unfolded.clear();
                }
                st.unfolded.insert(format!("step:{}", s.step.map_or(String::new(), |i| i.to_string())));
                st.opened = Some(now);
            }
            Did { l, chat: &t.chat, sel: &s, waits, unfolded: &mut st.unfolded }.show(ui);
        })));
        self.model.tasks.turn = turn;
    }
}

/// One thing an agent did in its turn.
enum Bit<'a> {
    Said(&'a str),
    Thought(&'a str),
    Call(&'a Msg),
}

/// The list a turn is told by: the one picked, or its latest.
fn list_of<'a>(chat: &'a Chat, sel: &Sel) -> &'a [crate::model::Step] {
    let mut lists = chat.messages.iter().rev().filter(|m| !m.todos.is_empty());
    lists.clone().find(|m| m.id == sel.msg).or(lists.next()).map_or(&[], |m| &m.todos)
}

/// What a turn did, step by step.
struct Did<'a> {
    l: Look,
    chat: &'a Chat,
    sel: &'a Sel,
    /// It waits for a yes.
    waits: bool,
    unfolded: &'a mut HashSet<String>,
}

impl Did<'_> {
    fn show(&mut self, ui: &mut Ui<'_>) {
        let (l, chat) = (self.l, self.chat);
        let todos = list_of(chat, self.sel);
        // Each with the step it was of; none: of no step.
        let mut bits: Vec<(Option<usize>, u64, Bit)> = Vec::new();
        let calls: Vec<&Msg> = chat.messages.iter().filter(|m| m.kind == "tool" && !keeps_list(m)).collect();
        for m in &chat.messages {
            match m.kind.as_str() {
                "text" if !m.text.trim().is_empty() => bits.push((step_at(todos, m.ts), m.ts, Bit::Said(m.text.trim()))),
                "tool" if !keeps_list(m) => bits.push((step_of(todos, &calls, m), m.ts, Bit::Call(m))),
                "think" => bits.extend(m.steps.iter().filter(|t| !t.text.trim().is_empty()).map(|t| (step_at(todos, t.start), t.start, Bit::Thought(t.text.trim())))),
                _ => {}
            }
        }
        bits.sort_by_key(|b| b.1);
        if todos.is_empty() {
            if bits.is_empty() {
                ui.text(if self.sel.run { tr!("才剛開始") } else { tr!("沒有留下明細") }).text_size(13.5).text_color(l.dim);
            }
            return self.bits(ui, &bits, None, false);
        }
        for (i, t) in todos.iter().enumerate() {
            let took: u64 = t.spans.iter().filter(|x| x.1 > 0).map(|x| x.1.saturating_sub(x.0)).sum();
            ui.key(i, |ui| self.step(ui, Some(i), &t.text, &t.state, took, &bits));
        }
        if bits.iter().any(|b| b.0.is_none()) {
            ui.key("rest", |ui| self.step(ui, None, tr!("沒列在待辦裡的"), "", 0, &bits));
        }
    }

    fn step(&mut self, ui: &mut Ui<'_>, i: Option<usize>, text: &str, state: &str, took: u64, bits: &[(Option<usize>, u64, Bit)]) {
        let (l, key) = (self.l, format!("step:{}", i.map_or("rest".into(), |i| i.to_string())));
        let own = || bits.iter().filter(|b| b.0 == i);
        let (any, open) = (own().next().is_some(), self.unfolded.contains(&key));
        // One of before steps had times has nothing to open.
        let open = open && any;
        let doing = state == "doing" && self.sel.run;
        let cur = !self.sel.run && i.is_some() && i == self.sel.step;
        let ink = if doing || i.is_some() && i == self.sel.step { ui.theme().foreground } else { l.fg2 };
        let row = ui.row().w_fill().px(8).mx(-8).py(9).gap(GAP).rounded(8).when(cur, |r| r.bg(l.sel)).when(any && !cur, |r| r.hover(|s| s.bg(l.lit(0.5))));
        let (_, r) = row.children_with_response(|ui| {
            ui.row().w(MARK).h(21).center().children(|ui| match state {
                "done" => tick(ui, l, MARK),
                _ if doing => dot(ui, 8.0, if self.waits { l.warn } else { ink }),
                "" => {}
                _ => ring(ui, l),
            });
            let t = ui.text(text).text_size(14).line_height(21).text_color(if i.is_none() || state == "todo" { l.dim } else { ink }).w_fill();
            drop(if doing { t.font_medium() } else { t });
            // How much was done for it.
            let subs = own().filter(|b| matches!(b.2, Bit::Call(m) if m.sub.is_some())).count();
            let tools = own().filter(|b| matches!(b.2, Bit::Call(m) if m.sub.is_none())).count();
            let words: Vec<String> = [(tools > 0).then(|| tr!("{} 個工具", tools)), (subs > 0).then(|| tr!("{} 個 subagent", subs))].into_iter().flatten().collect();
            if !words.is_empty() {
                ui.row().h(21).items_center().children(|ui| drop(ui.text(words.join(" · ")).tabular_nums(true).text_size(12.5).text_color(l.dim)));
            }
            if state == "done" && took > 0 {
                ui.row().h(21).items_center().children(|ui| drop(ui.text(long(took)).tabular_nums(true).text_size(12.5).text_color(l.dim)));
            }
            ui.row().w(13).h(21).items_center().children(|ui| if any { folds(ui, open, l.dim) });
        });
        if r.clicked() && any {
            flip(self.unfolded, &key);
        }
        if open {
            ui.column().w_fill().pl(MARK + GAP).pb(12).children(|ui| self.bits(ui, bits, i, true));
        }
    }

    fn bits(&mut self, ui: &mut Ui<'_>, bits: &[(Option<usize>, u64, Bit)], of: Option<usize>, step: bool) {
        let l = self.l;
        let all = bits.iter().enumerate().filter(|(_, b)| !step || b.0 == of);
        for (i, (_, at, b)) in all {
            ui.key((i, at), |ui| match b {
                Bit::Said(text) => drop(ui.column().w_fill().py(6).children(|ui| drop(markdown::show(ui, &markdown::parse(text), 13.5)))),
                Bit::Thought(text) => {
                    if self.act(ui, &format!("think:{at}"), None, tr!("想"), &plain(text), None) {
                        ui.column().w_fill().py(5).children(|ui| drop(ui.text(text.replace("**", "")).text_size(13.5).line_height(20).text_color(l.fg2).selectable().w_fill()));
                    }
                }
                Bit::Call(m) => self.call(ui, m),
            });
        }
    }

    /// What was done, on a line: true if it is opened. `end`: how long it took, or that it failed.
    fn act(&mut self, ui: &mut Ui<'_>, key: &str, icon: Option<crate::look::Icon>, name: &str, what: &str, end: Option<(String, Color)>) -> bool {
        let (l, open) = (self.l, self.unfolded.contains(key));
        let row = ui.row().w_fill().h(28).px(8).mx(-8).gap(8).items_center().rounded(7).when(open, |r| r.bg(l.lit(0.5))).when(!open, |r| r.hover(|s| s.bg(l.lit(0.5))));
        let (_, r) = row.children_with_response(|ui| {
            match icon {
                Some(i) => drop(ui.icon(i).size(14).text_color(l.dim)),
                None => drop(ui.text(name).text_size(12).text_color(l.dim)),
            }
            ui.text(what).text_size(13).text_color(l.fg2).truncate().w_fill();
            if let Some((words, color)) = end {
                ui.text(words).text_size(12.5).text_color(color);
            }
            folds(ui, open, l.dim);
        });
        if r.clicked() {
            flip(self.unfolded, key);
        }
        open
    }

    fn call(&mut self, ui: &mut Ui<'_>, m: &Msg) {
        let (l, ink) = (self.l, ui.theme().foreground);
        let end = over(m);
        let going = (m.under_way() || m.sub.is_some() && end.is_none()) && self.sel.run;
        let end = match end {
            _ if m.is_error => Some((tr!("失敗").to_string(), l.err)),
            Some(e) if e >= m.ts + 1000 => Some((long(e - m.ts), l.dim)),
            None if going => Some((tr!("執行中…").to_string(), l.dim)),
            _ => None,
        };
        // What it is for, where that was said; then the command itself is under it.
        let (told, run) = m.detail.split_once("\n\n").filter(|_| m.name == "Bash").unwrap_or(("", &m.detail));
        let first = |s: &str| s.trim().lines().next().unwrap_or("").to_string();
        let name = m.name.rsplit("__").next().unwrap_or(&m.name);
        let what = [first(told), if m.sub.is_some() { sub_name(m).to_string() } else { first(&m.summary) }, first(run)].into_iter().find(|w| !w.is_empty()).unwrap_or_default();
        if !self.act(ui, &format!("call:{}", m.id), m.sub.is_some().then_some(icons::ROBOT), name, &what, end) {
            return;
        }
        if let Some(s) = &m.sub {
            for c in &s.calls {
                ui.key(&c.id, |ui| ui.row().w_fill().h(22).gap(7).items_center().children(|ui| {
                    ui.text(&c.name).text_size(12).text_color(if c.is_error { l.err } else { l.dim });
                    ui.text(first(&c.summary)).text_size(12.5).text_color(l.fg2).truncate().w_fill();
                }));
            }
            let said = [s.report.trim(), m.result.as_deref().unwrap_or("").trim()].into_iter().find(|t| !t.is_empty() && !t.starts_with("Async agent launched"));
            ui.column().w_fill().py(6).children(|ui| match said {
                Some(said) => drop(markdown::show(ui, &markdown::parse(&report(said)), 13.5)),
                None => drop(ui.text(tr!("還沒回報")).text_size(13).text_color(l.dim)),
            });
            return;
        }
        let block = |ui: &mut Ui<'_>, key: &str, text: &str, ink: Color| ui.key(key, |ui| {
            ui.column().w_fill().rounded(8).bg(l.lit(0.45)).children(|ui| ui.scroll().w_fill().max_h(190).children(|ui| ui.column().w_fill().px(10).py(8).children(|ui| {
                ui.text(text).mono().text_size(12).line_height(18.5).text_color(ink).selectable().w_fill();
            })));
        });
        ui.column().w_fill().pt(3).pb(8).gap(5).children(|ui| {
            if !run.trim().is_empty() {
                block(ui, "run", run.trim(), ink);
            }
            let got = m.result.as_deref().unwrap_or("").trim();
            block(ui, "got", if !got.is_empty() { got } else if going { tr!("執行中…") } else { tr!("沒有輸出") }, l.fg2);
        });
    }
}

/// Only of the project and chat picked.
fn here<'a>(mut all: Vec<(&'a Project, Vec<&'a Of>)>, st: &State) -> Vec<(&'a Project, Vec<&'a Of>)> {
    all.retain(|(p, _)| st.project.as_ref().is_none_or(|x| *x == p.id));
    all.iter_mut().for_each(|(_, c)| c.retain(|c| st.chat.as_ref().is_none_or(|x| *x == c.panel)));
    all
}

/// What is picked goes on with its agent, and stays at the last it was on once that is over.
fn follow(st: &mut State, report: &Report) {
    let Some(s) = st.sel.as_mut().filter(|s| s.run) else { return };
    match report.chats.iter().filter(|c| c.panel == s.panel).find_map(|c| c.runs.iter().find(|r| r.from == s.from)) {
        Some(r) => (s.msg, s.step) = (r.msg.clone(), r.step),
        None => {
            s.run = false;
            // From then on it is that list, whole.
            if report.chats.iter().filter(|c| c.panel == s.panel).flat_map(|c| &c.done).any(|d| d.msg == s.msg && d.step.is_none()) {
                s.step = None;
            }
        }
    }
}
