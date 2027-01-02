//! The Tasks page by matter: one thing the human wants, with every round done for it (recursiond's
//! matters.rs says what is one). As a list, as a board, or only those that wait for the human.

use super::{folds, pick, said, two_words, Did, Name, Report, Sel, State, EVERY};
use crate::chat::{decide, flip};
use crate::dash::segments;
use crate::icons;
use crate::look::{agent, ago, now, Look};
use crate::model::{Kind, Msg};
use crate::view::{Act, Window};
use cpui::{Color, Key, Sizing, Ui};
use serde::Deserialize;
use serde_json::json;
use std::collections::{HashMap, HashSet};
use crate::sys::time::{Duration, Instant};

const ROW: f32 = 44.0;
const STEP: f32 = 32.0;
/// Narrower than this a row says less, and the details take the list's place.
const WIDE: f32 = 820.0;
/// The list beside the details.
const BESIDE: f32 = 320.0;
/// How many of what is done are in sight before the rest is asked for.
const DONE: usize = 8;
/// How long an answer given here stands for the daemon's word.
pub(super) const SENT: Duration = Duration::from_secs(8);

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub(super) struct Step {
    pub(super) text: String,
    pub(super) state: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Goal {
    seq: u64,
    text: String,
}

/// What it waits for, by whom and in which message.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub(super) struct Needs {
    text: String,
    pub(super) of: Vec<String>,
    pub(super) from: String,
    msg: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct Round {
    from: String,
    msg: String,
    at: u64,
    recap: Option<u64>,
    going: bool,
    title: String,
    summary: String,
    done: usize,
    of: usize,
    asked: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Matter {
    pub(super) key: String,
    pub(super) topic: String,
    /// `you`, `doing`, `left`, `done` or `cut` (broken off).
    pub(super) state: String,
    pub(super) at: u64,
    since: Option<u64>,
    pub(super) now: String,
    pub(super) from: Vec<String>,
    pub(super) closed: bool,
    /// Something shows that it was done: else it was only answered.
    pub(super) proof: bool,
    goal: Option<Goal>,
    pub(super) needs: Option<Needs>,
    last: Option<Needs>,
    pub(super) permits: Vec<Msg>,
    pub(super) steps: Vec<Step>,
    pub(super) done: usize,
    pub(super) of: usize,
    count: usize,
    rounds: Vec<Round>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum View {
    #[default]
    Projects,
    List,
    Board,
    Agents,
}

#[derive(Default)]
pub struct Matters {
    pub view: View,
    /// Only those that wait for the human.
    you: bool,
    picked: Option<(String, String)>,
    /// Rows whose steps are shown.
    open: HashSet<String>,
    /// Projects whose chats are shown.
    pub(super) unfolded: HashSet<String>,
    /// All that is done, not only the latest.
    all: bool,
    /// Those broken off too.
    cut: bool,
    drafts: HashMap<String, String>,
    typing: bool,
    /// What was said here, by matter, and when.
    pub(super) said: HashMap<(String, String), (String, Instant)>,
    /// The round opened in the details, by its message.
    round: Option<String>,
}

/// One, with where it is.
pub(super) struct At<'a> {
    pub(super) m: &'a Matter,
    pub(super) panel: &'a str,
    pub(super) names: &'a HashMap<String, Name>,
    pub(super) project: &'a str,
    pub(super) chat: &'a str,
}

impl At<'_> {
    pub(super) fn id(&self) -> (String, String) {
        (self.panel.to_string(), self.m.key.clone())
    }
    pub(super) fn alias(&self, id: &str) -> &str {
        self.names.get(id).map_or("", |n| &n.alias)
    }
    pub(super) fn gone(&self, id: &str) -> bool {
        self.names.get(id).is_none_or(|n| n.gone)
    }
    pub(super) fn kind(&self, id: &str) -> &str {
        self.names.get(id).map_or("", |n| &n.kind)
    }
    /// What there is to say of it now.
    pub(super) fn now(&self) -> String {
        let m = self.m;
        match (m.state.as_str(), m.permits.first()) {
            (_, Some(p)) => tr!("等你允許：{}", p.tool),
            ("doing", _) if m.now.is_empty() => tr!("進行中…").into(),
            ("you", _) if m.now.is_empty() => tr!("等你回覆").into(),
            _ => m.now.clone(),
        }
    }
    fn when(&self) -> String {
        match self.m.since {
            Some(at) => tr!("{} 分", (now().saturating_sub(at) / 60_000).max(1)),
            None => ago(self.m.at),
        }
    }
}

fn rank(state: &str) -> usize {
    ["you", "doing", "left", "done", "cut"].iter().position(|s| *s == state).unwrap_or(3)
}

/// What is under way: the one colour no theme has for it.
fn going(ui: &Ui<'_>) -> Color {
    let bg = ui.theme().background;
    if bg.r + bg.g + bg.b < 1.5 { Color::hex(0x86aedb) } else { Color::hex(0x3a72ad) }
}

/// How a matter or a step stands: a ring, open while it is done, with a dot if it waits for the human.
fn mark(ui: &mut Ui<'_>, l: Look, state: &str) {
    let (ink, state) = match state {
        "you" => (l.accent, 0),
        "doing" => (going(ui), 1),
        "done" => (l.ok, 2),
        _ => (l.dim2, 3),
    };
    ui.canvas(16, 16).pointer_events_none().paint(|p| {
        let (c, r) = (8.0, 6.2);
        if state == 1 {
            let at = |i: usize| {
                let a = i as f32 / 40.0 * std::f32::consts::TAU - 0.9;
                (c + r * a.cos(), c + r * a.sin())
            };
            (0..30).for_each(|i| p.line(at(i), at(i + 1), 1.6, ink));
        } else {
            p.circle((c, c), r, 1.5, ink);
        }
        match state {
            0 => (0..3).for_each(|i| p.circle((c, c), 0.6 + i as f32 * 0.6, 1.3, ink)),
            2 => {
                p.line((5.3, 8.2), (7.2, 10.1), 1.5, ink);
                p.line((7.2, 10.1), (10.8, 6.2), 1.5, ink);
            }
            _ => {}
        }
    });
}

/// How far it is, and in how many steps.
fn far(ui: &mut Ui<'_>, l: Look, (done, of): (usize, usize), bar: bool) {
    if of == 0 {
        return;
    }
    if bar {
        ui.canvas(Sizing::FILL, 4).pointer_events_none().paint(|p| {
            let w = p.size().0;
            let mut part = |w: f32, ink: Color| if w > 0.0 { p.rounded(cpui::Rect::new(0.0, 0.0, w, 4.0), 2.0, ink) };
            part(w, l.sel);
            part(w * done as f32 / of as f32, l.ok);
        });
    }
    ui.text(format!("{done}/{of}")).tabular_nums(true).text_size(12.5).text_color(l.dim);
}

fn steps(ui: &mut Ui<'_>, l: Look, all: &[&Step], waits: bool) {
    for (i, s) in all.iter().enumerate() {
        let waits = waits && s.state != "done" && all[..i].iter().all(|s| s.state == "done");
        ui.key(i, |ui| ui.row().w_fill().h(STEP).gap(10).items_center().children(|ui| {
            mark(ui, l, if waits { "you" } else { &s.state });
            let ink = if s.state == "done" { l.dim } else { l.fg2 };
            ui.text(&s.text).text_size(13.5).text_color(ink).truncate().w_fill();
        }));
    }
}

fn label(ui: &mut Ui<'_>, l: Look, words: &str) {
    ui.text(words).text_size(12.5).text_color(l.dim);
}

/// What was done with what waits, or picked.
pub(super) enum Gave {
    Pick,
    Say(String),
    Permit,
}

/// What a matter waits for, to answer where it stands. `whole`: in its own details.
fn ask(ui: &mut Ui<'_>, l: Look, acts: &mut Vec<Act>, a: &At<'_>, whole: bool) -> Option<Gave> {
    let mut out = None;
    let who = a.m.permits.first().map(|p| &p.from).or(a.m.needs.as_ref().map(|n| &n.from)).cloned().unwrap_or_default();
    ui.column().w_fill().p(16).gap(6).rounded(10).border(1, l.line).bg(l.raised).children(|ui| {
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            agent(ui, a.kind(&who), 18, true);
            let place = if whole { String::new() } else { format!(" · {} › {}", a.project, a.chat) };
            ui.text(format!("@{}{place}", a.alias(&who))).text_size(12.5).text_color(l.dim).truncate().w_fill();
            ui.text(tr!("等了 {}", waited(a.m.at))).text_size(12.5).text_color(l.dim);
        });
        for p in &a.m.permits {
            ui.key(&p.id, |ui| ui.column().w_fill().gap(8).children(|ui| {
                ui.text(tr!("想要使用 {}", p.tool)).text_size(14.5).font_semibold();
                if decide(ui, acts, p) {
                    out = Some(Gave::Permit);
                }
            }));
        }
        if a.m.permits.is_empty() {
            ui.text(a.now()).text_size(14.5).line_height(22).font_semibold().selectable().w_fill();
        }
        let of: &[String] = a.m.needs.as_ref().map_or(&[], |n| &n.of);
        if !whole || !of.is_empty() && a.m.permits.is_empty() {
            ui.row().w_fill().pt(8).gap(8).items_center().children(|ui| {
                if !whole {
                    let (_, r) = ui.row().h(28).gap(8).items_center().children_with_response(|ui| {
                        mark(ui, l, "you");
                        ui.text(&a.m.topic).text_size(13).text_color(l.fg2);
                        ui.icon(icons::EXPAND).size(12).text_color(l.dim);
                    });
                    if r.clicked() {
                        out = Some(Gave::Pick);
                    }
                }
                ui.spacer();
                for (i, o) in of.iter().enumerate().filter(|_| a.m.permits.is_empty()) {
                    ui.key(i, |ui| if ui.button(o).outline().small().clicked() {
                        out = Some(Gave::Say(o.clone()));
                    });
                }
                if !whole && of.is_empty() && a.m.permits.is_empty() && ui.button(tr!("回覆")).outline().small().clicked() {
                    out = Some(Gave::Pick);
                }
            });
        }
    });
    out
}

/// How long since then, with no "ago".
fn waited(at: u64) -> String {
    match now().saturating_sub(at) / 60_000 {
        m @ 0..60 => tr!("{} 分", m.max(1)),
        m @ 60..1440 => tr!("{} 小時", m / 60),
        m => tr!("{} 天", m / 1440),
    }
}

impl Window {
    /// The bar over the page; true if what is under it is told by matter.
    pub(super) fn matters_head(&self, ui: &mut Ui<'_>, l: Look, st: &mut State, report: &Report) -> bool {
        let old = report.chats.iter().all(|c| c.matters.is_none()) && !report.chats.is_empty();
        let by = !old && st.matters.view != View::Agents;
        let all = self.tasks_of(report);
        if st.project.as_ref().is_some_and(|p| !all.iter().any(|x| x.0.id == *p)) {
            (st.project, st.chat) = (None, None);
        }
        let waits = matters_in(&self.model.projects, st, report).iter().filter(|a| a.m.state == "you" && !st.matters.said.contains_key(&a.id())).count();
        // A project's page has a head of its own.
        if by && st.matters.view == View::Projects && st.page.is_some() {
            return true;
        }
        let room = ui.available_width();
        ui.row().w_fill().h(60).px(24).gap(10).items_center().children(|ui| {
            if room >= WIDE {
                ui.text(tr!("任務")).text_size(17).font_semibold();
                ui.row().w(4).children(|_| {});
            }
            if by && st.matters.view != View::Projects {
                let mut at = st.matters.you as usize;
                let you = if waits > 0 { tr!("等你 {waits}") } else { tr!("等你").into() };
                if ui.key("which", |ui| segments(ui, l, &[tr!("全部"), &you], &mut at)) {
                    (st.matters.you, st.matters.picked) = (at == 1, None);
                }
            }
            ui.spacer();
            if by && st.matters.view != View::Projects {
                st.picking = false;
                let count = |c: &[&super::Of]| c.iter().map(|c| c.runs.len()).sum::<usize>();
                let names: Vec<(&str, &str, usize)> = all.iter().map(|(p, c)| (p.id.as_str(), p.name.as_str(), count(c))).collect();
                if let Some(p) = ui.key("project", |ui| pick(ui, l, st.project.as_deref(), tr!("所有專案"), &names, 120.0, (&mut st.query, &mut st.picking))) {
                    (st.project, st.chat, st.matters.picked) = (p, None, None);
                }
                if let Some((p, chats)) = all.iter().find(|(p, _)| Some(&p.id) == st.project.as_ref()) {
                    let runs = |panel: &str| chats.iter().filter(|o| o.panel == panel).map(|o| o.runs.len()).sum();
                    let names: Vec<(&str, &str, usize)> = p.chats.iter().filter(|c| c.kind == Kind::Chat).map(|c| (c.panel.as_str(), c.title.as_str(), runs(&c.panel))).collect();
                    if let Some(c) = ui.key("chat", |ui| pick(ui, l, st.chat.as_deref(), tr!("所有聊天"), &names, 120.0, (&mut st.query, &mut st.picking))) {
                        (st.chat, st.matters.picked) = (c, None);
                    }
                }
            }
            // The projects are the page: the other ways to look are only reached by their tests, until they go.
            if cfg!(test) && !old && !st.matters.you {
                let mut at = st.matters.view as usize;
                if ui.key("view", |ui| segments(ui, l, &[tr!("one§專案"), tr!("清單"), tr!("看板"), "Agent"], &mut at)) {
                    st.matters.view = [View::Projects, View::List, View::Board, View::Agents][at];
                    st.matters.picked = None;
                    st.elsewhere();
                }
            }
        });
        by
    }

    pub(super) fn matters_page(&mut self, ui: &mut Ui<'_>, l: Look, st: &mut State, report: &Report) {
        st.matters.said.retain(|_, s| s.1.elapsed() < SENT);
        // Taken out while the page is drawn: what it shows is of them.
        let projects = std::mem::take(&mut self.model.projects);
        let mut all = matters_in(&projects, st, report);
        let wide = ui.available_width() >= WIDE;
        let sel = st.matters.picked.clone();
        let at = sel.as_ref().and_then(|s| matters_in(&projects, st, report).into_iter().find(|a| a.id() == *s));
        if st.matters.you {
            all.retain(|a| a.m.state == "you" && !st.matters.said.contains_key(&a.id()));
        }
        if at.is_none() {
            st.matters.picked = None;
        }
        let mut order: Vec<(String, String)> = vec![];
        let mut to = None;
        ui.row().fill().px(24).pb(16).gap(16).items_stretch().children(|ui| {
            if at.is_none() || wide {
                let room = if at.is_some() { Sizing::from(BESIDE) } else { Sizing::FILL };
                ui.column().w(room).h_fill().children(|ui| ui.key(at.is_some(), |ui| ui.scroll().fill().children(|ui| ui.column().w_fill().pb(16).children(|ui| {
                    if all.is_empty() {
                        let words = if st.matters.you { tr!("沒有事情在等你") } else { tr!("還沒有事情。跟 agent 說要做什麼，這裡就會出現。") };
                        ui.row().w_fill().py(60).justify_center().children(|ui| drop(ui.text(words).text_size(13.5).text_color(l.dim)));
                    } else if at.is_none() && st.matters.you {
                        self.waits(ui, l, st, &all, &mut to);
                    } else if at.is_none() && st.matters.view == View::Board && wide {
                        self.matter_board(ui, l, st, &all, &mut to);
                    } else {
                        rows(ui, l, st, &all, wide, at.is_some(), &mut order, &mut to);
                    }
                }))));
            }
            if let Some(a) = &at {
                ui.key(a.id(), |ui| self.matter(ui, l, st, a, &order, &mut to));
            }
        });
        if let Some(to) = to {
            if to != st.matters.picked {
                st.matters.round = None;
                st.elsewhere();
            }
            st.matters.picked = to;
            ui.request_repaint();
        }
        drop((all, at));
        self.model.projects = projects;
    }

    /// What waits for the human, each to be answered at once.
    fn waits(&mut self, ui: &mut Ui<'_>, l: Look, st: &mut State, all: &[At<'_>], to: &mut Option<Option<(String, String)>>) {
        ui.row().w_fill().justify_center().children(|ui| ui.column().w_fill().max_w(720).gap(12).children(|ui| for a in all {
            ui.key(a.id(), |ui| match ask(ui, l, &mut self.acts, a, false) {
                Some(Gave::Pick) => *to = Some(Some(a.id())),
                Some(did) => self.answered(st, a, did),
                None => {}
            });
        }));
    }

    pub(super) fn answered(&mut self, st: &mut State, a: &At<'_>, did: Gave) {
        let words = match did {
            Gave::Say(words) => {
                let Some(of) = a.m.needs.as_ref().or(a.m.last.as_ref()) else { return };
                // To one that left there is no telling it: then it is said to the chat.
                let who = if a.gone(&of.from) { "" } else { a.alias(&of.from) };
                let text = if who.is_empty() { words.clone() } else { format!("@{who} {words}") };
                // For it alone, whoever the words themselves name.
                let to = (!who.is_empty()).then_some(&of.from);
                self.acts.push(Act::Send(json!({ "t": "ws_send", "panel": a.panel, "text": text, "to": to, "reply_to": of.msg, "reply_quote": if of.text.is_empty() { &a.m.topic } else { &of.text } })));
                words
            }
            Gave::Permit => tr!("已回答").to_string(),
            Gave::Pick => return,
        };
        st.matters.said.insert(a.id(), (words, Instant::now()));
        st.asked = None;
    }

    /// One, with all of its rounds.
    fn matter(&mut self, ui: &mut Ui<'_>, l: Look, st: &mut State, a: &At<'_>, order: &[(String, String)], to: &mut Option<Option<(String, String)>>) {
        let m = a.m;
        let mut go = if st.matters.typing || st.picking { 0 } else if ui.take_key(Key::Down) { 1 } else if ui.take_key(Key::Up) { -1 } else { 0 };
        let mut shut = !st.picking && ui.take_key(Key::Escape);
        ui.column().w(Sizing::FILL).h_fill().rounded(12).border(1, l.line).bg(l.side).overflow_hidden().children(|ui| {
            ui.row().w_fill().h(46).pl(20).pr(10).gap(4).items_center().children(|ui| {
                ui.text(format!("{} › {}", a.project, a.chat)).text_size(13).text_color(l.dim).truncate().w_fill();
                if ui.button(tr!("到聊天看")).icon(icons::CHAT).ghost().small().clicked() {
                    self.acts.push(Act::Open(a.panel.to_string()));
                }
                let over = m.state == "done";
                if (!over || m.closed) && ui.button(if over { tr!("還沒做完") } else { tr!("算做完") }).icon(icons::CHECK).ghost().small().clicked() {
                    self.acts.push(Act::Send(json!({ "t": "matter_close", "panel": a.panel, "key": m.key, "over": !over })));
                    st.asked = None;
                }
                for (icon, tip, by) in [(icons::UP, tr!("上一件"), -1), (icons::DOWN, tr!("下一件"), 1)] {
                    if crate::look::tool(ui, icon, tip, false).clicked() {
                        go = by;
                    }
                }
                shut |= crate::look::tool(ui, icons::CLOSE, tr!("關閉"), false).clicked();
            });
            ui.column().w_fill().h(1).bg(l.line).children(|_| {});
            ui.scroll().w_fill().h(Sizing::FILL).children(|ui| ui.column().w_fill().max_w(820).px(20).pt(18).pb(24).gap(18).children(|ui| {
                ui.text(&m.topic).text_size(19).line_height(27).font_semibold().selectable().w_fill();
                let said_here = st.matters.said.get(&a.id()).map(|s| s.0.clone());
                match said_here {
                    Some(words) => drop(ui.text(tr!("你回答了：{words}")).text_size(13.5).text_color(l.dim).w_fill()),
                    None if m.state == "you" => {
                        if let Some(did) = ui.key("ask", |ui| ask(ui, l, &mut self.acts, a, true)) {
                            self.answered(st, a, did);
                        }
                    }
                    None => {}
                }
                if let Some(g) = &m.goal {
                    ui.column().w_fill().gap(6).children(|ui| {
                        label(ui, l, tr!("目標（你一開始說的）"));
                        ui.text(said(&g.text)).text_size(14).line_height(22).text_color(l.fg2).line_clamp(4).w_fill();
                    });
                }
                if m.of > 0 {
                    ui.column().w_fill().children(|ui| {
                        ui.row().w_fill().pb(4).gap(10).items_center().children(|ui| {
                            label(ui, l, tr!("進度"));
                            far(ui, l, (m.done, m.of), true);
                        });
                        let next = m.steps.iter().position(|s| s.state == "doing").or(m.steps.iter().position(|s| s.state != "done"));
                        if let Some(n) = next {
                            let words = match m.state.as_str() { "you" => tr!("卡在這一步"), "doing" => tr!("正在做"), "cut" => tr!("中斷在這一步"), _ => tr!("下一步") };
                            ui.row().pt(10).children(|ui| label(ui, l, words));
                            ui.key("next", |ui| steps(ui, l, &[&m.steps[n]], m.state == "you"));
                        }
                        let rest: Vec<&Step> = m.steps.iter().enumerate().filter(|(i, _)| Some(*i) != next).map(|s| s.1).collect();
                        if !rest.is_empty() {
                            ui.row().pt(10).children(|ui| label(ui, l, if next.is_some() { tr!("其他步驟") } else { tr!("步驟") }));
                            ui.key("rest", |ui| steps(ui, l, &rest, false));
                        }
                    });
                }
                ui.column().w_fill().children(|ui| {
                    ui.row().pb(4).children(|ui| label(ui, l, &tr!("做過的 {} 輪", m.count)));
                    for r in &m.rounds {
                        ui.key(&r.msg, |ui| self.round(ui, l, st, a, r));
                    }
                });
            }));
            // Said to the agent that did the last of it, in its chat.
            if let Some(of) = m.needs.as_ref().or(m.last.as_ref()) {
                let draft = st.matters.drafts.entry(format!("{}/{}", a.panel, m.key)).or_default();
                let mut send = false;
                ui.row().w_fill().px(14).pb(14).children(|ui| ui.row().w_fill().pl(12).pr(6).py(5).gap(6).items_center().rounded(10).border(1, l.line).bg(l.field).children(|ui| {
                    let r = ui.text_input(draft).placeholder(if a.gone(&of.from) { tr!("回覆…").into() } else { tr!("回覆 @{}…", a.alias(&of.from)) }).unframed().w_fill().response();
                    st.matters.typing = r.focused();
                    send = r.submitted();
                    send |= ui.button(tr!("送出")).primary().small().disabled(draft.trim().is_empty()).clicked();
                }));
                let words = draft.trim().to_string();
                if send && !words.is_empty() {
                    draft.clear();
                    self.answered(st, a, Gave::Say(words));
                    ui.request_repaint();
                }
            }
        });
        if shut {
            *to = Some(None);
        } else if go != 0 && !order.is_empty() {
            let at = order.iter().position(|o| *o == a.id()).map_or(0, |i| i.saturating_add_signed(go).min(order.len() - 1));
            *to = Some(Some(order[at].clone()));
        }
    }

    /// A round: what it was for and came to; opened, all that was done in it.
    fn round(&mut self, ui: &mut Ui<'_>, l: Look, st: &mut State, a: &At<'_>, r: &Round) {
        let open = st.matters.round.as_ref() == Some(&r.msg);
        let name = [&r.summary, &r.title].into_iter().find(|t| !t.is_empty()).cloned().or(r.asked.clone()).unwrap_or_else(|| if r.going { tr!("進行中…").into() } else { tr!("沒有留下摘要").into() });
        let mut sub = vec![format!("@{}", a.alias(&r.from)), if r.going { tr!("現在").into() } else { ago(r.at) }];
        if r.of > 0 {
            sub.push(tr!("{} / {} 步", r.done, r.of));
        }
        let row = ui.row().w_fill().h(52).px(8).mx(-8).gap(12).items_center().rounded(8).when(open, |r| r.bg(l.sel)).when(!open, |r| r.hover(|s| s.bg(l.lit(0.5))));
        let (_, hit) = row.children_with_response(|ui| {
            agent(ui, a.kind(&r.from), 20, r.going);
            two_words(ui, l, &name, &sub.join(" · "));
            folds(ui, open, l.dim);
        });
        if hit.clicked() {
            st.matters.round = (!open).then(|| r.msg.clone());
            st.sel = (!open).then(|| Sel { panel: a.panel.to_string(), from: r.from.clone(), msg: r.msg.clone(), step: None, recap: r.recap, run: false });
            st.unfolded.clear();
            ui.request_repaint();
        }
        if !open {
            return;
        }
        let Some(sel) = st.sel.clone() else { return };
        let turn = self.model.tasks.turn.take();
        ui.column().w_fill().pl(24).pt(6).pb(14).children(|ui| match turn.as_ref().filter(|t| t.of == sel.turn()) {
            Some(t) => {
                let asked = said(&t.asked);
                if !asked.is_empty() {
                    ui.column().w_fill().pb(10).gap(4).children(|ui| {
                        label(ui, l, tr!("你說的"));
                        ui.text(asked).text_size(13.5).line_height(21).text_color(l.fg2).selectable().line_clamp(6).w_fill();
                    });
                }
                Did { l, chat: &t.chat, sel: &sel, waits: false, unfolded: &mut st.unfolded }.show(ui);
            }
            None => label(ui, l, tr!("載入中…")),
        });
        self.model.tasks.turn = turn;
        if r.going && st.asked_turn.as_ref().is_some_and(|(_, at)| at.elapsed() >= EVERY) {
            st.asked_turn = None;
        }
    }
}

/// Those of the project and chat picked: what waits for the human first, then what goes on.
fn matters_in<'a>(projects: &'a [crate::model::Project], st: &State, report: &'a Report) -> Vec<At<'a>> {
    let mut out: Vec<At> = projects.iter().filter(|p| st.project.as_ref().is_none_or(|x| *x == p.id)).flat_map(|p| {
        p.chats.iter().filter(|c| st.chat.as_ref().is_none_or(|x| *x == c.panel)).filter_map(|x| Some((x, report.chats.iter().find(|c| c.panel == x.panel)?))).flat_map(move |(x, c)| {
            c.matters.iter().flatten().map(move |m| At { m, panel: &c.panel, names: &c.names, project: &p.name, chat: &x.title })
        })
    }).collect();
    out.sort_by_key(|a| (rank(&a.m.state), std::cmp::Reverse(a.m.at)));
    out
}

/// The rows; `side`: beside the details, by their names only.
#[allow(clippy::too_many_arguments)]
fn rows(ui: &mut Ui<'_>, l: Look, st: &mut State, all: &[At<'_>], wide: bool, side: bool, order: &mut Vec<(String, String)>, to: &mut Option<Option<(String, String)>>) {
    let wide = wide && !side;
    if wide {
        ui.row().w_fill().h(32).pl(58).pr(6).gap(12).items_center().children(|ui| {
            for (words, room) in [(tr!("事情"), Sizing::FILL), (tr!("這輪的步驟"), 110.0.into()), (tr!("現在怎樣"), 280.0.into()), ("", 70.0.into())] {
                ui.key(words, |ui| ui.row().w(room).children(|ui| label(ui, l, words)));
            }
        });
        ui.column().w_fill().h(1).bg(l.line).children(|_| {});
    }
    let over = all.iter().filter(|a| a.m.state == "done").count();
    let mut shown = 0;
    for a in all {
        let id = a.id();
        let on = st.matters.picked.as_ref() == Some(&id);
        if a.m.state == "done" {
            shown += 1;
            if shown > DONE && !st.matters.all && !on {
                continue;
            }
        }
        if a.m.state == "cut" && !st.matters.cut && !on {
            continue;
        }
        order.push(id.clone());
        let key = format!("{}/{}", a.panel, a.m.key);
        let open = !side && st.matters.open.contains(&key) && a.m.of > 0;
        ui.key(&key, |ui| {
            let ink = if matches!(a.m.state.as_str(), "done" | "cut") { l.dim } else { ui.theme().foreground };
            let mut folded = false;
            let (_, hit) = ui.row().w_fill().h(ROW).px(6).gap(10).items_center().when(side, |r| r.rounded(8)).when(on, |r| r.bg(l.sel)).when(!on, |r| r.hover(|s| s.bg(l.lit(0.45)))).children_with_response(|ui| {
                if !side {
                    let (_, r) = ui.row().size(18, 28).center().children_with_response(|ui| if a.m.of > 0 { folds(ui, open, l.dim) });
                    folded = r.clicked() && a.m.of > 0;
                }
                mark(ui, l, &a.m.state);
                ui.text(&a.m.topic).text_size(14).text_color(ink).truncate().w_fill();
                if side {
                    return far(ui, l, (a.m.done, a.m.of), false);
                }
                if wide {
                    ui.row().w(110).pl(2).gap(8).items_center().children(|ui| far(ui, l, (a.m.done, a.m.of), true));
                }
                let words = st.matters.said.get(&id).map_or_else(|| a.now(), |s| tr!("你回答了：{}", s.0));
                let ink = if a.m.state == "you" { l.accent } else { l.dim };
                ui.row().w(if wide { 280.0 } else { 170.0 }).pl(2).children(|ui| drop(ui.text(words).text_size(13).text_color(ink).truncate().w_fill()));
                ui.row().w(70).justify_end().children(|ui| drop(ui.text(a.when()).tabular_nums(true).text_size(12.5).text_color(l.dim2)));
            });
            if folded {
                flip(&mut st.matters.open, &key);
            } else if hit.clicked() {
                *to = Some(Some(id));
            }
            if open {
                ui.column().w_fill().pl(34).pb(6).children(|ui| steps(ui, l, &a.m.steps.iter().collect::<Vec<_>>(), a.m.state == "you"));
            }
            if !side {
                ui.column().w_fill().h(1).bg(l.line).children(|_| {});
            }
        });
    }
    if over > DONE && !st.matters.all {
        ui.row().pt(8).children(|ui| if ui.button(tr!("再顯示 {} 件做完的", over - DONE)).ghost().small().clicked() {
            st.matters.all = true;
        });
    }
    broken_off(ui, st, all);
}

/// How many were broken off, to show them or put them away again: they are no work laid out to do.
fn broken_off(ui: &mut Ui<'_>, st: &mut State, all: &[At<'_>]) {
    let n = all.iter().filter(|a| a.m.state == "cut").count();
    let words = if st.matters.cut { tr!("收起中斷的").into() } else { tr!("中斷的 {n} 件") };
    if n > 0 && ui.button(words).ghost().small().clicked() {
        st.matters.cut = !st.matters.cut;
        ui.request_repaint();
    }
}

impl Window {
    /// By how they stand, side by side.
    fn matter_board(&mut self, ui: &mut Ui<'_>, l: Look, st: &mut State, all: &[At<'_>], to: &mut Option<Option<(String, String)>>) {
        ui.row().w_fill().gap(16).items_start().children(|ui| {
            for (state, name) in [("left", tr!("待辦事項")), ("doing", tr!("正在進行")), ("you", tr!("等你處理")), ("done", tr!("做完了"))] {
                let of: Vec<&At> = all.iter().filter(|a| a.m.state == state).collect();
                let cut: Vec<&At> = all.iter().filter(|a| state == "left" && st.matters.cut && a.m.state == "cut").collect();
                let most = if state == "done" && !st.matters.all { DONE } else { usize::MAX };
                ui.key(state, |ui| ui.column().w(Sizing::FILL).gap(8).children(|ui| {
                    ui.row().w_fill().h(34).gap(8).items_center().children(|ui| {
                        mark(ui, l, state);
                        ui.text(name).text_size(13).text_color(l.fg2);
                        ui.text(of.len()).tabular_nums(true).text_size(13).text_color(l.dim);
                        ui.spacer();
                        if state == "left" && !of.is_empty() && ui.button(tr!("全部算做完")).ghost().small().clicked() {
                            for a in &of {
                                self.acts.push(Act::Send(json!({ "t": "matter_close", "panel": a.panel, "key": a.m.key, "over": true })));
                            }
                            st.asked = None;
                        }
                    });
                    for (i, a) in of.iter().take(most).chain(&cut).enumerate() {
                        if i == of.len() && state == "left" {
                            broken_off(ui, st, all);
                        }
                        ui.key(a.id(), |ui| {
                            let card = ui.column().w_fill().px(12).py(11).gap(3).rounded(8).border(1, l.line).bg(l.side).hover(|s| s.border(1, l.line_strong));
                            let (_, hit) = card.children_with_response(|ui| {
                                ui.text(&a.m.topic).text_size(14).truncate().w_fill();
                                ui.text(a.now()).text_size(13).text_color(l.dim).truncate().w_fill();
                                ui.row().w_fill().h(20).pt(4).gap(8).items_center().children(|ui| {
                                    if a.m.of > 0 { far(ui, l, (a.m.done, a.m.of), true) } else { ui.spacer() }
                                    ui.text(a.when()).tabular_nums(true).text_size(12.5).text_color(l.dim2);
                                });
                            });
                            if hit.clicked() {
                                *to = Some(Some(a.id()));
                            }
                        });
                    }
                    if of.len() > most && ui.button(tr!("再顯示 {} 件做完的", of.len() - most)).ghost().small().clicked() {
                        st.matters.all = true;
                    }
                    if state == "left" && cut.is_empty() {
                        broken_off(ui, st, all);
                    }
                }));
            }
        });
    }
}
