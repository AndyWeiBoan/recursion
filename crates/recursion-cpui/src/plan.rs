//! An agent's to-do list in its turn. What it thinks, runs and sends out stands under the step it
//! was on, folded into that step's one line. Every list here folds the same way: its first line
//! shuts it, opened it shows the few that matter now, and a button all of it. One step is open at a
//! time. 👎 sends the agent back to a step.
use crate::chat::{call, flip, more, one_open, stands, sub_name, subs, took, Stands, TOOLS_SHOWN};
use crate::icons;
use crate::look::{look, now, tool};
use crate::model::{Chat, Msg, Step, Thought};
use crate::view::Act;
use cpui::Ui;
use serde_json::json;
use std::collections::HashSet;

/// Of more steps than `FEW`, how many show until all are asked for.
const STEPS: usize = 3;
const FEW: usize = 5;

/// The step that was being done then.
pub fn step_at(todos: &[Step], ts: u64) -> Option<usize> {
    todos.iter().position(|s| s.spans.iter().any(|&(from, to)| from <= ts && (to == 0 || ts < to)))
}

/// When a tool call was over: a subagent in the background goes on after its call came back.
pub fn over(m: &Msg) -> Option<u64> {
    match &m.sub {
        Some(s) => s.ended.or(m.ended.filter(|_| s.done || !m.result.as_ref().is_some_and(|r| r.starts_with("Async agent launched")))),
        None => m.ended,
    }
}

/// The step a tool call was of, out of its turn's `calls`. Subagents sent out one after another go
/// together, to the step they worked through longest: they are often sent out while the step before
/// theirs isn't ticked yet.
pub fn step_of(todos: &[Step], calls: &[&Msg], m: &Msg) -> Option<usize> {
    let begun = step_at(todos, m.ts);
    let Some(at) = calls.iter().position(|c| c.id == m.id).filter(|_| m.is_sub()) else { return begun };
    let with = |c: &&&Msg| c.is_sub() && step_at(todos, c.ts) == begun;
    let group: Vec<&&Msg> = calls[..at].iter().rev().take_while(with).chain(calls[at..].iter().take_while(with)).collect();
    let now = now();
    let within = |s: &Step| {
        let of = |c: &Msg, &(from, to): &(u64, u64)| (if to == 0 { now } else { to }).min(over(c).unwrap_or(now)).saturating_sub(from.max(c.ts));
        group.iter().flat_map(|c| s.spans.iter().map(move |x| of(c, x))).sum::<u64>()
    };
    // The first of those alike.
    let most = todos.iter().map(within).enumerate().rev().max_by_key(|x| x.1).filter(|x| x.1 > 0);
    most.map(|x| x.0).or(begun)
}

/// Whether a tool only keeps the list, which shows it.
pub fn keeps_list(m: &Msg) -> bool {
    m.name.ends_with("todo_update") || m.name == "TodoWrite"
}

/// One thing a step took.
enum Bit<'a> {
    Thought(&'a Thought, String),
    Call(&'a Msg),
    Sub(&'a Msg),
}

impl Bit<'_> {
    fn ts(&self) -> u64 {
        match self {
            Bit::Thought(t, _) => t.start,
            Bit::Call(m) | Bit::Sub(m) => m.ts,
        }
    }
    fn key(&self) -> String {
        match self {
            Bit::Thought(_, k) => k.clone(),
            Bit::Call(m) => format!("one:{}", m.id),
            Bit::Sub(m) => format!("sub:{}", m.id),
        }
    }
}

pub fn plain(s: &str) -> String {
    s.trim().replace("**", "").replace('`', "").split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Whole seconds: these run while one looks.
fn long(ms: u64) -> String {
    took(ms / 1000 * 1000)
}

/// What a call is, and what for, in a few words.
fn named(c: &Msg) -> String {
    let said = c.detail.split_once("\n\n").filter(|_| c.name == "Bash").map_or(c.summary.as_str(), |d| d.0);
    let line = said.lines().next().unwrap_or("").trim();
    if line.is_empty() { c.name.clone() } else { format!("{} · {line}", c.name) }
}

/// How long a step took, or has so far.
fn spent(s: &Step, live: bool) -> u64 {
    s.spans.iter().map(|&(from, to)| match to {
        0 if live => now().saturating_sub(from),
        0 => 0,
        to => to.saturating_sub(from),
    }).sum()
}

pub struct Plan<'a> {
    pub chat: &'a Chat,
    pub m: &'a Msg,
    /// The turn's calls and thoughts, whichever step they are of.
    pub calls: Vec<&'a Msg>,
    pub thoughts: Option<&'a Msg>,
    /// Its agent is on it now.
    pub live: bool,
    pub panel: &'a str,
}

impl Plan<'_> {
    pub fn show(&self, ui: &mut Ui<'_>, acts: &mut Vec<Act>, unfolded: &mut HashSet<String>) {
        let (l, m, n) = (look(ui), self.m, self.m.todos.len());
        if n == 0 {
            return self.split(ui);
        }
        let done = m.todos.iter().filter(|t| t.state == "done").count();
        let waits = if self.live || done == n { vec![] } else { self.chat.shared(m).0 };
        let stopped = if self.live || done == n {
            String::new()
        } else if waits.is_empty() && self.chat.runs_on(m) {
            tr!(" · 背景執行中").to_string()
        } else if waits.is_empty() {
            tr!(" · 已停止").to_string()
        } else {
            tr!(" · 等 {}", waits.iter().map(|w| format!("@{w}")).collect::<Vec<_>>().join(tr!("、")))
        };
        // Once its agent is through, a list shuts by itself: all of it was done, and nothing of it is
        // said to be wrong. (Of before a step was told from another it has no times: that shuts too.)
        let over = !self.live && (m.todos.iter().all(|t| t.id == 0) || done == n && !m.todos.iter().any(|t| self.open_redo(t) || t.redo == "unchecked"));
        // Opened again then it is by another word: shut by hand before, it stays so.
        let key = if over { format!("over:{}", m.id) } else { m.id.clone() };
        let shut = unfolded.contains(&key) != over;
        let whole: u64 = m.todos.iter().map(|t| spent(t, self.live)).sum();
        let mut head = if m.title.is_empty() { tr!("待辦 {done} / {}{stopped}", n) } else { format!("{} {done} / {n}{stopped}", m.title) };
        if whole > 0 {
            head += &format!(" · {}", long(whole));
        }
        let again = m.todos.iter().filter(|t| self.open_redo(t)).count();
        // Shut, its own line stands for the step that turns.
        let on = shut && self.live && !self.waits() && m.todos.iter().any(|t| t.state == "doing");
        ui.row().w_fill().ml(-8).gap(4).items_center().children(|ui| {
            let mut th = ui.theme();
            th.foreground = l.dim;
            if ui.with_theme(th, |ui| ui.button(head).icon(if shut { icons::EXPAND } else { icons::DROPDOWN }).small().ghost().busy(on).clicked()) {
                flip(unfolded, &key);
            }
            if shut {
                if let Some(on) = m.todos.iter().find(|t| self.live && t.state == "doing") {
                    ui.text(&on.text).text_size(12.5).text_color(l.dim2).truncate();
                }
                let asks = self.calls.iter().filter(|c| step_of(&m.todos, &self.calls, c).is_some() && self.stands(c) == Some(Stands::Asks)).count();
                if asks > 0 {
                    ui.text(tr!("{asks} 個 subagent 等你同意")).text_size(12.5).text_color(l.warn);
                }
            }
            if again > 0 {
                ui.text(tr!("{again} 項重查中")).text_size(12.5).text_color(l.err);
            }
        });
        // What it is at now says so even when shut; what is over only once opened.
        if !shut || self.live {
            ui.column().w_fill().pl(18).children(|ui| self.split(ui));
        }
        if !shut {
            let every = format!("all:{}", m.id);
            let all = unfolded.contains(&every);
            let shown = if n <= FEW || all { 0..n } else { let from = self.from(unfolded); from..from + STEPS };
            // Under the words of the list's own line, not beside its arrow.
            ui.column().w_fill().pl(18).children(|ui| {
                if n > FEW {
                    ui.row().ml(-5).children(|ui| more(ui, if all { tr!("只看目前 {STEPS} 項") } else { tr!("顯示全部 {n} 項") }, &every, unfolded));
                }
                let keys: Vec<String> = m.todos.iter().map(|s| self.key(s)).collect();
                let before: Vec<bool> = keys.iter().map(|k| unfolded.contains(k)).collect();
                for i in shown {
                    ui.key(i, |ui| self.step(ui, i, acts, unfolded));
                }
                one_open(unfolded, &keys, &before);
            });
        }
        if self.live && whole > 0 {
            ui.request_repaint_after(std::time::Duration::from_millis(1000 - whole % 1000));
        }
    }

    /// What a master decided on sharing the work, and why.
    fn split(&self, ui: &mut Ui<'_>) {
        let (l, Some(s)) = (look(ui), &self.m.split) else { return };
        ui.row().w_fill().gap(8).pb(4).children(|ui| {
            ui.text(if s.how == "share" { tr!("分工") } else { tr!("自己做") }).text_size(13).line_height(20).text_color(l.dim);
            ui.text(&s.why).text_size(13).line_height(20).text_color(l.dim2).w_fill();
        });
    }

    /// Whether its subagents may be at work: one in the background goes on after its turn.
    fn alive(&self) -> bool {
        self.live || self.chat.members.iter().any(|m| m.id == self.m.from && !m.bg_tasks.is_empty())
    }

    fn waits(&self) -> bool {
        self.chat.members.iter().any(|m| m.id == self.m.from && m.waits())
    }

    fn stands(&self, c: &Msg) -> Option<Stands> {
        c.is_sub().then(|| stands(self.chat, c, self.alive()))
    }

    fn open_redo(&self, s: &Step) -> bool {
        self.live && s.redo == "again" || matches!(s.redo.as_str(), "bad" | "asked") && self.chat.members.iter().any(|m| m.id == self.m.from && !m.idle())
    }

    /// The first step shown of many: the one said wrong, else the one it is on, with the next
    /// two; as many when few are left. While one of them is open they stay as they were.
    fn from(&self, unfolded: &mut HashSet<String>) -> usize {
        let t = &self.m.todos;
        let last = t.len().saturating_sub(STEPS);
        let hold = |i: usize| format!("hold:{}:{i}", self.m.id);
        let held = (0..=last).find(|&i| unfolded.contains(&hold(i)));
        let opened = t.iter().position(|s| unfolded.contains(&self.key(s)));
        let any = opened.is_some();
        match held {
            Some(i) if opened.is_some_and(|o| (i..i + STEPS).contains(&o)) => return i,
            Some(i) => drop(unfolded.remove(&hold(i))),
            None => {}
        }
        let at = |f: &dyn Fn(&Step) -> bool| t.iter().position(f);
        let on = at(&|s| self.open_redo(s)).or(at(&|s| s.state == "doing")).or(at(&|s| s.state != "done"));
        let from = on.unwrap_or(last).min(last);
        // One opened among all of them stays in sight.
        let from = opened.filter(|i| !(from..from + STEPS).contains(i)).map_or(from, |i| i.min(last));
        if any {
            unfolded.insert(hold(from));
        }
        from
    }

    fn key(&self, s: &Step) -> String {
        format!("step:{}:{}", self.m.id, s.id)
    }

    fn bits(&self, i: usize) -> Vec<Bit<'_>> {
        let of = |ts| step_at(&self.m.todos, ts) == Some(i);
        let mut all: Vec<Bit> = self.calls.iter().filter(|c| step_of(&self.m.todos, &self.calls, c) == Some(i)).map(|c| if c.is_sub() { Bit::Sub(c) } else { Bit::Call(c) }).collect();
        if let Some(m) = self.thoughts {
            all.extend(m.steps.iter().filter(|t| !t.text.trim().is_empty() && of(t.start)).map(|t| Bit::Thought(t, format!("thought:{}:{}", m.id, t.start))));
        }
        all.sort_by_key(Bit::ts);
        all
    }

    /// What it does now, or what it took, on the step's line.
    fn words(&self, s: &Step, bits: &[Bit], open: bool) -> String {
        let count = |f: fn(&Bit) -> bool| bits.iter().filter(|b| f(b)).count();
        let subs = count(|b| matches!(b, Bit::Sub(_)));
        if self.live && s.state == "doing" {
            let going = |b: &&Bit| match b {
                Bit::Thought(t, _) => t.end.is_none(),
                Bit::Call(c) => c.under_way(),
                Bit::Sub(c) => stands(self.chat, c, true) == Stands::Runs,
            };
            let out = bits.iter().filter(|b| matches!(b, Bit::Sub(_)) && going(b)).count();
            // Open, it stands right under.
            let word = match bits.iter().rev().find(going).or(bits.last()).filter(|_| !open) {
                Some(Bit::Sub(_)) if out > 1 => tr!("{out} 個 subagent 在做"),
                Some(Bit::Sub(c)) => format!("subagent · {}", sub_name(c)),
                Some(Bit::Call(c)) => named(c),
                Some(Bit::Thought(t, _)) => tr!("在想：{}", plain(t.text.trim().rsplit("\n\n").next().unwrap_or(""))),
                None => String::new(),
            };
            return if s.redo == "again" { tr!("重查中　{word}") } else { word };
        }
        let mut all = Vec::new();
        match s.redo.as_str() {
            _ if self.open_redo(s) => return tr!("你說不對，等它回來查").into(),
            "checked" => all.push(tr!("重查過，已記進錯誤").to_string()),
            "" => {}
            _ => all.push(tr!("你說不對，它沒有真的重查").to_string()),
        }
        let (thoughts, calls) = (count(|b| matches!(b, Bit::Thought(..))), count(|b| matches!(b, Bit::Call(_))));
        if thoughts > 0 {
            all.push(tr!("想了 {thoughts} 次"));
        }
        if calls > 0 {
            all.push(tr!("{calls} 個工具"));
        }
        if subs > 0 {
            all.push(tr!("{} 個 subagent", subs));
        }
        all.join(" · ")
    }

    fn step(&self, ui: &mut Ui<'_>, i: usize, acts: &mut Vec<Act>, unfolded: &mut HashSet<String>) {
        let (l, ink, s) = (look(ui), ui.theme().foreground, &self.m.todos[i]);
        let (doing, over) = (s.state == "doing" && self.live, s.state == "done");
        let wrong = self.open_redo(s) || s.redo == "unchecked";
        let color = if wrong { l.err } else if doing { ink } else if over { l.faint } else { l.dim };
        let (bits, key) = (self.bits(i), self.key(s));
        let open = unfolded.contains(&key);
        ui.row().w_fill().ml(-5).h(28).gap(6).items_center().children(|ui| {
            let (_, r) = ui.row().w_fill().h(28).px(8).gap(9).items_center().rounded(6).when(!bits.is_empty(), |r| r.hover(|s| s.bg(l.lit(0.5)))).children_with_response(|ui| {
                ui.row().w(12).children(|ui| if !bits.is_empty() {
                    ui.icon(if open { icons::DROPDOWN } else { icons::EXPAND }).size(12).text_color(l.dim);
                });
                // It turns while its agent is at it, not while that waits for the human.
                if doing && !self.waits() {
                    ui.row().text_color(color).children(|ui| drop(ui.spinner().size(10)));
                } else {
                    ui.canvas(10, 10).pointer_events_none().paint(|p| {
                        let mut line = cpui::Path::new();
                        if over {
                            line.move_to(0.8, 5.4);
                            line.line_to(3.6, 8.0);
                            line.line_to(9.2, 2.2);
                        } else {
                            line.arc((5.0, 5.0), 4.3, 0.0, std::f32::consts::TAU);
                        }
                        p.stroke_path(&line, cpui::StrokeStyle::new(if over { 1.5 } else { 1.0 }), color);
                        if doing {
                            p.rounded(cpui::Rect::new(2.75, 2.75, 4.5, 4.5), 2.25, color);
                        }
                    });
                }
                // The step's own words first: what it runs takes what they leave.
                ui.rich_text::<()>(|x| {
                    let run = x.text(&s.text);
                    if over { run.line_through(); }
                }).text_size(13).text_color(if wrong { ink } else { color }).truncate();
                let of = |how| bits.iter().filter(|b| matches!(b, Bit::Sub(c) if self.stands(c) == Some(how))).count();
                let (asks, failed) = if open { (0, 0) } else { (of(Stands::Asks), of(Stands::Failed)) };
                if asks > 0 {
                    ui.text(tr!("{asks} 個 subagent 等你同意")).text_size(12).text_color(l.warn);
                }
                if failed > 0 {
                    ui.text(tr!("{failed} 個 subagent 失敗")).text_size(12).text_color(l.err);
                }
                ui.text(self.words(s, &bits, open)).text_size(12).text_color(if wrong { l.err } else { l.dim2 }).truncate().w_fill();
                let ms = spent(s, self.live);
                if ms > 0 {
                    ui.text(long(ms)).text_size(12).text_color(if doing { l.dim } else { l.dim2 });
                }
            });
            if r.clicked() && !bits.is_empty() {
                flip(unfolded, &key);
            }
            // Its room is kept where there is none, for the times to stand under each other.
            ui.row().w(24).justify_center().children(|ui| {
                if s.id != 0 && (over || doing) && !self.open_redo(s) && tool(ui, icons::THUMB_DOWN.at(14.0), tr!("不對：要它回來重查這一項"), false).clicked() {
                    acts.push(Act::Send(json!({ "t": "step_wrong", "panel": self.panel, "msg": self.m.id, "step": s.id })));
                }
            });
        });
        if open && !bits.is_empty() {
            self.all(ui, &bits, &key, unfolded);
        }
    }

    /// What a step took: the latest few of what the agent did itself, then whom it sent out.
    fn all(&self, ui: &mut Ui<'_>, bits: &[Bit], key: &str, unfolded: &mut HashSet<String>) {
        let l = look(ui);
        let (out, own): (Vec<&Bit>, Vec<&Bit>) = bits.iter().partition(|b| matches!(b, Bit::Sub(_)));
        let (every, n) = (format!("all:{key}"), own.len());
        let whole = unfolded.contains(&every);
        ui.row().w_fill().pl(29).pr(35).pb(6).gap(8).children(|ui| {
            ui.column().w(1).h_fill().bg(l.line).children(|_| {});
            ui.column().w_fill().children(|ui| {
                if n > TOOLS_SHOWN {
                    more(ui, if whole { tr!("只看最後 {TOOLS_SHOWN} 個") } else { tr!("顯示前面 {} 個（共 {} 個）", n - TOOLS_SHOWN, n) }, &every, unfolded);
                }
                for b in &own[if whole { 0 } else { n.saturating_sub(TOOLS_SHOWN) }..] {
                    ui.key(b.key(), |ui| match b {
                        Bit::Call(c) => call(ui, c, self.live, true, unfolded),
                        Bit::Thought(t, key) => self.thought(ui, t, key, unfolded),
                        Bit::Sub(_) => {}
                    });
                }
                let out: Vec<&Msg> = out.iter().filter_map(|b| if let Bit::Sub(c) = b { Some(*c) } else { None }).collect();
                if !out.is_empty() {
                    subs(ui, self.chat, &out, self.alive(), unfolded);
                }
            });
        });
    }

    fn thought(&self, ui: &mut Ui<'_>, t: &Thought, key: &str, unfolded: &mut HashSet<String>) {
        let l = look(ui);
        let open = unfolded.contains(key);
        let (_, r) = ui.row().w_fill().h(26).px(6).gap(8).items_center().rounded(6).hover(|s| s.bg(l.lit(0.5))).children_with_response(|ui| {
            ui.icon(if open { icons::DROPDOWN } else { icons::EXPAND }).size(12).text_color(l.dim);
            ui.text(tr!("思考")).text_size(12.5).font_semibold().text_color(l.dim);
            ui.text(plain(&t.text)).text_size(12.5).italic().text_color(l.dim).truncate().w_fill();
            ui.text(t.end.map_or("…".into(), |e| took(e.saturating_sub(t.start)))).text_size(12).text_color(l.dim2);
        });
        if r.clicked() {
            flip(unfolded, key);
        }
        if open {
            ui.column().w_fill().pl(26).pt(2).pb(8).children(|ui| drop(ui.text(t.text.trim().replace("**", "")).text_size(13).line_height(20).italic().text_color(l.dim).selectable().w_fill()));
        }
    }
}
