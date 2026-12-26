//! The Tasks page: at the left what every agent at work is on and what was done, by project or by
//! agent; at the right what the one picked did. What is told is the daemon's (recursiond's tasks.rs).

use crate::chat::{flip, took};
use crate::dash::segments;
use crate::icons;
use crate::look::{agent, ago, clock, day, look, now, today, Look};
use crate::model::{list, read, Chat, Kind, Msg, Project};
use crate::plan::{keeps_list, Plan};
use crate::view::{Act, Window};
use cpui::{Key, Sizing, Ui};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

/// How often what is on screen is asked for again.
const EVERY: Duration = Duration::from_secs(2);
/// How wide the details are, and what the page must have for both sides.
const SIDE: f32 = 420.0;
const BOTH: f32 = 860.0;
/// The most of a project's agents at work in sight, and of what it had done.
const RUNS: f32 = 5.0 * 48.0;
const PAST: f32 = 236.0;
const LINE: f32 = 32.0;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Name {
    alias: String,
    kind: String,
}

/// An agent at work.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Run {
    from: String,
    status: String,
    since: u64,
    /// Its list, and the step it is on; neither if it wrote none.
    msg: String,
    step: Option<usize>,
    text: String,
    done: usize,
    of: usize,
    /// What the human said, to be told by when it has no list.
    asked: String,
}

impl Run {
    fn what(&self) -> String {
        let asked = said(&self.asked);
        match self.status.as_str() {
            "waiting_permission" => tr!("等你核准：{}", if self.text.is_empty() { &asked } else { &self.text }),
            _ if !self.text.is_empty() => self.text.clone(),
            "compacting" => tr!("壓縮中…").into(),
            _ if !asked.is_empty() => asked,
            _ => tr!("思考中…").into(),
        }
    }
}

/// A step that was done.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Done {
    msg: String,
    step: usize,
    text: String,
    from: String,
    at: u64,
    took: u64,
    /// In which stretch put away its chat has it.
    recap: Option<u64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Of {
    panel: String,
    names: HashMap<String, Name>,
    runs: Vec<Run>,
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

/// What is picked: a step that was done, or what an agent is on (`run`), wherever it gets to.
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
        Sel { panel: c.panel.clone(), from: r.from.clone(), msg: r.msg.clone(), step: r.step, recap: None, run: true }
    }
    fn past(c: &Of, d: &Done) -> Sel {
        Sel { panel: c.panel.clone(), from: d.from.clone(), msg: d.msg.clone(), step: Some(d.step), recap: d.recap, run: false }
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
    by_agent: bool,
    /// Projects folded, and those whose history was turned from what it is at first.
    folded: HashSet<String>,
    turned: HashSet<String>,
    sel: Option<Sel>,
    /// The keys went to another: it is brought into sight.
    moved: bool,
    /// In a narrow window the details are in place of the list.
    shown: bool,
    asked: Option<Instant>,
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
        n @ 2..14 => tr!("{n} 天前"),
        n @ 14..60 => tr!("{} 週前", n / 7),
        n @ 60..365 => tr!("{} 個月前", n / 30),
        n => tr!("{} 年前", n / 365),
    }
}

/// A day as it is written: its year too, if that is another.
fn date(at: u64) -> String {
    let ((_, y, m, d), (_, this, ..)) = (day(at), day(now()));
    if y == this { tr!("{m} 月 {d} 日") } else { tr!("{y} 年 {m} 月 {d} 日") }
}

/// A line of what was done: a day, or a step of it.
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
}

impl<'a> Side<'a> {
    fn title(&self, c: &Of) -> &'a str {
        self.titles.get(c.panel.as_str()).map_or("", |t| t.1)
    }

    fn picked(&self, s: &Sel) -> bool {
        self.sel.as_ref().is_some_and(|x| x.is(s))
    }

    /// An agent at work: what it is on, who it is, and since when; `whose`: the agent first.
    fn run(&mut self, ui: &mut Ui<'_>, c: &Of, r: &Run, whose: bool) {
        let (l, s, n) = (self.l, Sel::of(c, r), c.names.get(&r.from).cloned().unwrap_or_default());
        let on = self.picked(&s);
        let row = ui.row().w_fill().h(48).px(10).gap(11).items_center().rounded(8).when(on, |r| r.bg(l.sel)).when(!on, |r| r.hover(|s| s.bg(l.lit(0.5))));
        let (_, hit) = row.children_with_response(|ui| {
            agent(ui, &n.kind, 24, true);
            ui.column().w(Sizing::FILL).gap(1).children(|ui| {
                let (what, ink) = (r.what(), if r.status == "waiting_permission" { l.warn } else { ui.theme().foreground });
                if whose {
                    ui.row().w_fill().gap(8).items_center().children(|ui| {
                        ui.text(format!("@{}", n.alias)).text_size(13).font_semibold();
                        ui.text(format!("{} › {}", self.titles.get(c.panel.as_str()).map_or("", |t| t.0.name.as_str()), self.title(c))).text_size(11.5).text_color(l.dim).truncate();
                    });
                    ui.text(what).text_size(12.5).text_color(if ink == l.warn { ink } else { l.fg2 }).truncate();
                } else {
                    ui.text(what).text_size(13).text_color(ink).truncate();
                    ui.text(format!("@{} · {}", n.alias, self.title(c))).text_size(11.5).text_color(l.dim).truncate();
                }
            });
            if whose && r.of > 0 {
                ui.row().w(64).h(4).rounded_full().bg(l.line).children(|ui| {
                    ui.row().w(64.0 * r.done as f32 / r.of as f32).h(4).rounded_full().bg(l.dim).children(|_| {});
                });
                ui.text(format!("{} / {}", r.done, r.of)).text_size(11.5).text_color(l.dim);
            }
            if r.since > 0 {
                ui.text(tr!("{} 分", now().saturating_sub(r.since) / 60_000)).text_size(11.5).text_color(l.dim);
            }
        });
        if hit.clicked() {
            self.hit = Some(s.clone());
        }
        if on && self.moved {
            ui.scroll_into_view(&hit);
        }
        self.order.push(s);
    }

    /// The agents at work; of a project a few in sight.
    fn runs(&mut self, ui: &mut Ui<'_>, all: &[(&Of, &Run)], whose: bool) {
        let mut each = |ui: &mut Ui<'_>| {
            for (c, r) in all {
                ui.key((&c.panel, &r.from), |ui| self.run(ui, c, r, whose));
            }
        };
        if whose {
            each(ui);
        } else {
            ui.scroll().w_fill().max_h(RUNS).children(|ui| ui.column().w_fill().children(each));
        }
    }

    /// What was done, under its days, no higher than `most` (none: all the room there is). The day
    /// of what is in sight stays above it.
    fn past(&mut self, ui: &mut Ui<'_>, lines: &[Past<'_>], most: Option<f32>) {
        let l = self.l;
        let head = |ui: &mut Ui<'_>, at: u64| {
            ui.row().w_fill().h(LINE).px(10).gap(8).items_center().bg(l.raised).children(|ui| {
                ui.text(since(today() - day(at).0)).text_size(12).font_semibold();
                ui.text(date(at)).text_size(12).text_color(l.dim);
            });
        };
        self.order.extend(lines.iter().filter_map(|p| if let Past::Step(c, d) = p { Some(Sel::past(c, d)) } else { None }));
        let high: Sizing = most.map_or(Sizing::FILL, |m| (lines.len() as f32 * LINE).min(m).into());
        let to = self.moved.then(|| lines.iter().position(|p| matches!(p, Past::Step(c, d) if self.picked(&Sel::past(c, d))))).flatten();
        ui.stack().w_fill().h(high).children(|ui| {
            let area = ui.list(lines.len()).w(Sizing::FILL).h(Sizing::FILL).row_height(LINE).show(|ui, i| match &lines[i] {
                Past::Day(at) => head(ui, *at),
                Past::Step(c, d) => {
                    let s = Sel::past(c, d);
                    let (on, n) = (self.picked(&s), c.names.get(&d.from).map_or("", |n| &n.alias));
                    let row = ui.row().w_fill().h(LINE).px(10).gap(9).items_center().rounded(8).when(on, |r| r.bg(l.sel)).when(!on, |r| r.hover(|s| s.bg(l.lit(0.5))));
                    let (_, hit) = row.children_with_response(|ui| {
                        ui.icon(icons::CHECK).size(13).text_color(l.dim2);
                        let ink = if on { ui.theme().foreground } else { l.fg2 };
                        ui.text(&d.text).text_size(13).text_color(ink).truncate().w_fill();
                        ui.text(format!("@{n} · {}", self.title(c))).text_size(11.5).text_color(l.dim2);
                        ui.text(clock(d.at)).text_size(11.5).text_color(l.dim);
                    });
                    if hit.clicked() {
                        self.hit = Some(s);
                    }
                }
            });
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

/// A line that folds what is under it; true once clicked.
fn fold(ui: &mut Ui<'_>, l: Look, open: bool, f: impl FnOnce(&mut Ui<'_>)) -> bool {
    let (_, r) = ui.row().w_fill().h(34).px(10).gap(8).items_center().rounded(8).hover(|s| s.bg(l.lit(0.5))).children_with_response(|ui| {
        ui.icon(if open { icons::DROPDOWN } else { icons::EXPAND }).size(13).text_color(l.dim);
        f(ui);
    });
    r.clicked()
}

/// What to look at, out of many: with a box to find one by, if they are more than one sees at once.
fn pick(ui: &mut Ui<'_>, l: Look, cur: Option<&str>, every: &str, of: &[(&str, &str, usize)], (query, picking): (&mut String, &mut bool)) -> Option<Option<String>> {
    let name = cur.and_then(|c| of.iter().find(|x| x.0 == c)).map_or(every, |x| x.1);
    let (_, by) = ui.row().h(32).px(8).gap(6).items_center().rounded(8).hover(|s| s.bg(l.lit(0.6))).children_with_response(|ui| {
        ui.row().max_w(220).children(|ui| drop(ui.text(name).text_size(16).font_semibold().truncate()));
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

fn card(ui: &mut Ui<'_>, l: Look, f: impl FnOnce(&mut Ui<'_>)) {
    ui.column().w_fill().p(6).rounded(12).border(1, l.line).bg(l.raised).children(f);
}

/// What a project had done: a line with the latest, or under it all of it.
fn history(ui: &mut Ui<'_>, side: &mut Side<'_>, turned: &mut HashSet<String>, id: &str, name: &str, chats: &[&Of], open: bool) {
    let l = side.l;
    let latest = chats.iter().flat_map(|c| &c.done).max_by_key(|d| d.at);
    let open = latest.is_some() && turned.contains(id) != open;
    let hit = fold(ui, l, open, |ui| {
        ui.text(name).text_size(13);
        match latest {
            Some(d) if !open => {
                ui.text(tr!("剛完成：{}", d.text)).text_size(12.5).text_color(l.dim).truncate().w_fill();
                ui.text(ago(d.at)).text_size(11.5).text_color(l.dim);
            }
            None => drop(ui.text(tr!("還沒有做完的事")).text_size(12.5).text_color(l.dim2).truncate()),
            _ => {}
        }
    });
    if hit && latest.is_some() {
        flip(turned, id);
    }
    if open {
        side.past(ui, &past(chats), Some(PAST));
    }
}

/// Those at work in these chats: who waits for the human first, then the latest.
fn at_work<'a>(chats: &[&'a Of]) -> Vec<(&'a Of, &'a Run)> {
    let mut all: Vec<(&Of, &Run)> = chats.iter().flat_map(|c| c.runs.iter().map(move |r| (*c, r))).collect();
    all.sort_by_key(|(_, r)| (r.status != "waiting_permission", std::cmp::Reverse(r.since)));
    all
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
        ui.row().fill().items_stretch().children(|ui| {
            if wide || !st.shown {
                ui.column().w(Sizing::FILL).h_fill().children(|ui| to = self.tasks_list(ui, l, &mut st, &report, wide));
            }
            if wide {
                ui.column().w(1).h_fill().bg(l.line).children(|_| {});
            }
            if wide || st.shown {
                let side = ui.column().h_fill();
                let side = if wide { side.w(SIDE) } else { side.w_fill() };
                side.children(|ui| self.tasks_side(ui, l, &mut st, &report, wide));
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

    fn tasks_list(&mut self, ui: &mut Ui<'_>, l: Look, st: &mut State, report: &Report, wide: bool) -> Option<Sel> {
        let projects = &self.model.projects;
        // Gone since it was picked.
        if st.project.as_ref().is_some_and(|p| !projects.iter().any(|x| x.id == *p)) {
            (st.project, st.chat) = (None, None);
        }
        let titles: HashMap<&str, (&Project, &str)> = projects.iter().flat_map(|p| p.chats.iter().map(move |c| (c.panel.as_str(), (p, c.title.as_str())))).collect();
        let runs = |all: &[&Of]| all.iter().map(|c| c.runs.len()).sum::<usize>();
        let all: Vec<(&Project, Vec<&Of>)> = projects.iter().filter(|p| !p.chats.is_empty()).map(|p| (p, report.chats.iter().filter(|c| titles.get(c.panel.as_str()).is_some_and(|t| t.0.id == p.id)).collect())).collect();
        let mut side = Side { l, titles: titles.clone(), sel: st.sel.clone(), hit: None, order: vec![], moved: std::mem::take(&mut st.moved) };

        let mut picking = false;
        ui.row().w_fill().px(16).pt(14).pb(10).gap(2).items_center().children(|ui| {
            let names: Vec<(&str, &str, usize)> = all.iter().map(|(p, c)| (p.id.as_str(), p.name.as_str(), runs(c))).collect();
            if let Some(p) = ui.key("project", |ui| pick(ui, l, st.project.as_deref(), tr!("所有專案"), &names, (&mut st.query, &mut picking))) {
                (st.project, st.chat, st.sel) = (p, None, None);
            }
            if let Some((p, chats)) = all.iter().find(|(p, _)| Some(&p.id) == st.project.as_ref()) {
                ui.text("/").text_size(16).text_color(l.dim2);
                let count = |panel: &str| chats.iter().filter(|o| o.panel == panel).map(|o| o.runs.len()).sum();
                let names: Vec<(&str, &str, usize)> = p.chats.iter().filter(|c| c.kind == Kind::Chat).map(|c| (c.panel.as_str(), c.title.as_str(), count(&c.panel))).collect();
                if let Some(c) = ui.key("chat", |ui| pick(ui, l, st.chat.as_deref(), tr!("所有聊天"), &names, (&mut st.query, &mut picking))) {
                    (st.chat, st.sel) = (c, None);
                }
            }
            ui.spacer();
            let n: usize = all.iter().map(|(_, c)| runs(c)).sum();
            let mut at = st.by_agent as usize;
            if segments(ui, l, &[tr!("one§專案"), &format!("Agent {n}")], &mut at) {
                (st.by_agent, st.sel) = (at == 1, None);
            }
        });

        let mut here = all;
        here.retain(|(p, _)| st.project.as_ref().is_none_or(|x| *x == p.id));
        here.iter_mut().for_each(|(_, c)| c.retain(|c| st.chat.as_ref().is_none_or(|x| *x == c.panel)));
        if st.by_agent {
            ui.scroll().fill().children(|ui| ui.column().w_fill().px(16).pb(20).children(|ui| {
                let all = at_work(&here.iter().flat_map(|h| h.1.iter().copied()).collect::<Vec<_>>());
                if all.is_empty() {
                    ui.row().w_fill().py(40).justify_center().children(|ui| drop(ui.text(tr!("現在沒有 agent 在跑")).text_size(13).text_color(l.dim)));
                } else {
                    card(ui, l, |ui| side.runs(ui, &all, true));
                }
            }));
        } else if st.project.is_some() {
            // One project: what was done has all the room that is left.
            ui.column().fill().px(16).pb(16).gap(12).children(|ui| {
                let chats = here.first().map(|h| h.1.clone()).unwrap_or_default();
                let (runs, lines) = (at_work(&chats), past(&chats));
                if !runs.is_empty() {
                    card(ui, l, |ui| side.runs(ui, &runs, false));
                }
                ui.column().w_fill().h(Sizing::FILL).p(6).rounded(12).border(1, l.line).bg(l.raised).children(|ui| {
                    ui.row().h(34).px(10).items_center().children(|ui| drop(ui.text(tr!("歷史")).text_size(13).font_semibold()));
                    if lines.is_empty() {
                        ui.row().px(10).children(|ui| drop(ui.text(tr!("還沒有做完的事")).text_size(12.5).text_color(l.dim)));
                    } else {
                        side.past(ui, &lines, None);
                    }
                });
            });
        } else {
            let few = here.len() < 5;
            let (busy, idle): (Vec<_>, Vec<_>) = here.iter().partition(|h| runs(&h.1) > 0);
            ui.scroll().fill().children(|ui| ui.column().w_fill().px(16).pb(20).gap(12).children(|ui| {
                for (p, chats) in busy {
                    ui.key(&p.id, |ui| card(ui, l, |ui| {
                        let (runs, open) = (at_work(chats), !st.folded.contains(&p.id));
                        if fold(ui, l, open, |ui| {
                            ui.text(&p.name).text_size(14).font_semibold().truncate();
                            ui.spacer();
                            for (c, r) in runs.iter().take(if open { 0 } else { 6 }) {
                                ui.key((&c.panel, &r.from), |ui| agent(ui, c.names.get(&r.from).map_or("", |n| &n.kind), 18, true));
                            }
                            ui.text(tr!("{} 位在跑", runs.len())).text_size(12).text_color(l.dim);
                        }) {
                            flip(&mut st.folded, &p.id);
                        }
                        if open {
                            side.runs(ui, &runs, false);
                            history(ui, &mut side, &mut st.turned, &p.id, tr!("歷史"), chats, few);
                        }
                    }));
                }
                if !idle.is_empty() {
                    ui.row().pt(6).px(4).children(|ui| drop(ui.text(tr!("沒有人在跑")).text_size(12).text_color(l.dim)));
                    card(ui, l, |ui| for (p, chats) in idle {
                        ui.key(&p.id, |ui| history(ui, &mut side, &mut st.turned, &p.id, &p.name, chats, false));
                    });
                }
            }));
        }
        // The first at once, where the details have a place of their own.
        if wide && st.sel.is_none() && !side.order.is_empty() {
            st.sel = side.order.first().cloned();
            ui.request_repaint();
        }
        let step = if picking { 0 } else if ui.take_key(Key::Down) { 1 } else if ui.take_key(Key::Up) { -1 } else { 0 };
        if step != 0 {
            let at = side.order.iter().position(|s| side.picked(s)).map_or(0, |i| i.saturating_add_signed(step).min(side.order.len() - 1));
            if let Some(s) = side.order.get(at) {
                (st.sel, st.moved) = (Some(s.clone()), true);
                ui.request_repaint();
            }
        }
        side.hit
    }

    fn tasks_side(&mut self, ui: &mut Ui<'_>, l: Look, st: &mut State, report: &Report, wide: bool) {
        let Some(s) = st.sel.clone() else {
            ui.column().fill().center().children(|ui| drop(ui.text(tr!("選一件事，看它做了什麼")).text_size(13).text_color(l.dim)));
            return;
        };
        let of = report.chats.iter().find(|c| c.panel == s.panel);
        let n = of.and_then(|c| c.names.get(&s.from)).cloned().unwrap_or_default();
        let place = self.model.projects.iter().find_map(|p| p.chats.iter().find(|c| c.panel == s.panel).map(|c| format!("{} › {}", p.name, c.title))).unwrap_or_default();
        let run = of.filter(|_| s.run).and_then(|c| c.runs.iter().find(|r| r.from == s.from));
        let done = of.filter(|_| !s.run).and_then(|c| c.done.iter().find(|d| d.msg == s.msg && Some(d.step) == s.step));
        ui.row().w_fill().px(16).pt(14).pb(10).gap(10).items_center().children(|ui| {
            if !wide && ui.button(tr!("返回")).icon(icons::BACK).small().ghost().clicked() {
                st.shown = false;
            }
            agent(ui, &n.kind, 26, s.run);
            ui.column().w(Sizing::FILL).children(|ui| {
                ui.text(format!("@{}", n.alias)).text_size(13.5).font_semibold().truncate();
                ui.text(&place).text_size(11.5).text_color(l.dim).truncate();
            });
            if ui.button(tr!("到聊天看")).small().clicked() {
                self.acts.push(Act::Open(s.panel.clone()));
            }
        });
        // What it did, once that came: until then of the turn it was in, if the agent is the same.
        let mut turn = self.model.tasks.turn.take();
        let here = turn.as_ref().is_some_and(|t| t.of == s.turn() || s.run && t.of.0 == s.panel && t.of.1 == s.from);
        let whose = (&s.panel, &s.from, if s.run { "" } else { &s.msg }, s.step.filter(|_| !s.run));
        ui.key(whose, |ui| ui.scroll().fill().children(|ui| ui.column().w_fill().px(16).pb(24).gap(14).children(|ui| {
            ui.column().w_fill().gap(4).children(|ui| {
                let step = turn.as_ref().filter(|_| here).and_then(|t| t.chat.messages.iter().find(|m| m.id == s.msg)?.todos.get(s.step?));
                let title = run.map(Run::what).or(done.map(|d| d.text.clone())).or(step.map(|t| t.text.clone())).unwrap_or_default();
                ui.text(title).text_size(16).line_height(23).font_semibold().selectable().w_fill();
                let how = match (run, done) {
                    (Some(r), _) if r.since == 0 => tr!("正在做").into(),
                    (Some(r), _) => tr!("正在做，這輪跑了 {} 分", now().saturating_sub(r.since) / 60_000),
                    (_, Some(d)) => {
                        let when = tr!("{}，{} {} 做完", since(today() - day(d.at).0), date(d.at), clock(d.at));
                        if d.took > 0 { tr!("{when}，花了 {}", took(d.took.max(1000) / 1000 * 1000)) } else { when }
                    }
                    _ => tr!("這輪結束了").into(),
                };
                ui.text(how).text_size(12.5).text_color(l.dim).w_fill();
            });
            let Some(t) = turn.as_mut().filter(|_| here) else {
                ui.text(tr!("載入中…")).text_size(12.5).text_color(l.dim);
                return;
            };
            let asked = said(&t.asked);
            if !asked.is_empty() {
                ui.column().w_fill().gap(5).children(|ui| {
                    ui.text(tr!("你交代的")).text_size(12).text_color(l.dim);
                    ui.column().w_fill().px(12).py(9).rounded(10).bg(l.bubble).children(|ui| {
                        ui.scroll().w_fill().max_h(130).children(|ui| drop(ui.text(asked).text_size(13).line_height(20).selectable().w_fill()));
                    });
                });
            }
            t.chat.members = self.model.roster.get(&s.panel).cloned().unwrap_or_default();
            let chat = &t.chat;
            let none = Msg { id: format!("{}:{}", s.from, s.msg), from: s.from.clone(), ..Default::default() };
            let mut lists = chat.messages.iter().rev().filter(|m| !m.todos.is_empty());
            let m = lists.clone().find(|m| m.id == s.msg).or(lists.next()).unwrap_or(&none);
            let of = |kind: &str| chat.messages.iter().filter(|m| m.kind == kind).collect::<Vec<_>>();
            let plan = Plan {
                chat,
                m,
                calls: of("tool").into_iter().filter(|m| !keeps_list(m)).collect(),
                said: of("text").into_iter().filter(|m| !m.text.trim().is_empty()).collect(),
                thoughts: of("think").first().copied(),
                live: s.run,
                // One put away can't be told that a step was wrong.
                panel: if s.recap.is_some() { "" } else { &s.panel },
            };
            let now = (t.of.clone(), s.step);
            if st.opened.as_ref() != Some(&now) {
                // Another's: all as at first. The next step of the same turn: only that is opened.
                let same = st.opened.as_ref().is_some_and(|o| o.0 == now.0);
                if !same {
                    st.unfolded.clear();
                }
                plan.open_at(s.step, &mut st.unfolded);
                st.opened = Some(now);
            }
            ui.column().w_fill().gap(4).children(|ui| {
                ui.text(tr!("這輪做了什麼")).text_size(12).text_color(l.dim);
                plan.whole(ui, &mut self.acts, &mut st.unfolded);
            });
        })));
        self.model.tasks.turn = turn;
    }
}

/// What is picked goes on with its agent, and stays at the last it was on once that is over.
fn follow(st: &mut State, report: &Report) {
    let Some(s) = st.sel.as_mut().filter(|s| s.run) else { return };
    match report.chats.iter().filter(|c| c.panel == s.panel).find_map(|c| c.runs.iter().find(|r| r.from == s.from)) {
        Some(r) => (s.msg, s.step) = (r.msg.clone(), r.step),
        None => s.run = false,
    }
}
