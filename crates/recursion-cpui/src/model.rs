//! What the window knows: the projects and their chats, and each chat opened, as the daemon says.

use base64::Engine;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Msg {
    pub id: String,
    pub seq: u64,
    pub ts: u64,
    /// "you", "system", or a member's id.
    pub from: String,
    pub streaming: bool,
    /// The first of an agent's turn.
    pub turn: bool,
    pub kind: String,
    pub text: String,
    pub title: String,
    /// A tool's.
    pub name: String,
    pub summary: String,
    pub detail: String,
    pub result: Option<String>,
    pub is_error: bool,
    pub ended: Option<u64>,
    /// What a subagent did under it, if it started one.
    pub sub: Option<Sub>,
    pub files: Vec<String>,
    /// Brought over from a thread: stands alone.
    pub from_thread: Option<Value>,
    /// Said while doing a run's step: kept out of the chat.
    pub run: Option<Value>,
    /// Said answering what the master asked (that message's id): shown under it.
    pub ask: Option<String>,
    /// What the master asked: whom, and what came of it (`state`: how far it is).
    pub whom: String,
    pub answer: String,
    /// Which master stopped before it was through, and what is still open of its work (`why`, `state`).
    pub who: String,
    pub left: String,
    /// Which files it may change for it, what more it asked for and why, and whose turn (ids) has
    /// some it waits for.
    pub may: Vec<String>,
    pub needs: Vec<String>,
    pub why: String,
    pub waits: Vec<String>,
    /// A permission's: what to answer it by, for which tool, and how it stands ("pending", …).
    pub request_id: String,
    pub tool: String,
    pub state: String,
    /// A poll's, and a document's: which.
    pub poll: String,
    pub doc: String,
    pub translations: Vec<Translation>,
    /// What an agent means to do in its turn.
    pub todos: Vec<Step>,
    /// A list of an earlier turn its agent is at again now.
    pub going: bool,
    /// A list that waits for what its agent left running, which wakes it.
    pub bg_on: bool,
    /// What its master decided on sharing that work: its list may have no steps then.
    pub split: Option<Split>,
    /// What it thought in its turn, as its CLI sums it up; `live`: it thinks now.
    pub steps: Vec<Thought>,
    pub live: bool,
    /// What the human's was sent with.
    pub spells: Vec<Spell>,
    pub skill: Option<String>,
    /// What it points to in the chat (a document, a poll, …), as the daemon has it.
    pub refs: Vec<Value>,
    /// Buttons it was sent with: "doc", "todo", ….
    pub asks: Vec<String>,
    pub to: Vec<String>,
    /// Said while the chat was in Parallel.
    pub parallel: bool,
    /// In an agent's card, the number it comes after, where that isn't its own (agent → number).
    pub after: HashMap<String, u64>,
    /// The message it answers.
    pub reply_to: Option<ReplyTo>,
    /// What an agent would change of Knowledge, or did.
    pub change: Option<crate::books::Change>,
    /// What its turn changed in the project: by which id to ask for it, and its files.
    pub changes: String,
    pub changed: Vec<crate::changes::Changed>,
    /// Of a turn's first, once it is over.
    pub usage: Option<Spent>,
}

/// A subagent's work, as the daemon keeps it (Sub in crates/recursiond/src/workspace.rs).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Sub {
    pub tools: usize,
    pub report: String,
    pub done: bool,
    pub ended: Option<u64>,
    /// The latest of its calls; those of a chat of before weren't kept.
    pub calls: Vec<SubCall>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct SubCall {
    pub id: String,
    pub name: String,
    pub summary: String,
    pub ts: u64,
    pub ended: Option<u64>,
    pub is_error: bool,
    pub result: String,
    pub ask: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Waiting {
    pub msgs: Vec<String>,
    pub on: Vec<String>,
    /// Of these, those some other agent has already: not to be taken back.
    pub given: Vec<String>,
}

/// What waits for one agent, in Parallel.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Held {
    pub on: String,
    pub msgs: Vec<String>,
    pub given: Vec<String>,
}

/// How a chat's agents work together: in one conversation, or each in its own.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Mode {
    pub parallel: bool,
    /// Its project isn't in git: in Parallel its agents share the folder.
    pub shared: bool,
    /// The stretches that were in Parallel and are over: first and last message number.
    pub past: Vec<(u64, u64)>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ReplyTo {
    pub msg: String,
    pub from: String,
}

/// One stretch of an agent's thinking, and when.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Thought {
    pub text: String,
    pub start: u64,
    pub end: Option<u64>,
}

/// What a chat's master decided on sharing its work (recursiond's agents/split.rs): `how` is
/// "share" or "own", `why` its own line on it.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Split {
    pub how: String,
    pub why: String,
}

/// `state`: "todo", "doing" or "done".
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Step {
    pub text: String,
    pub state: String,
    /// Which it is, whatever its words; 0 in a list of before they were told apart.
    pub id: u32,
    /// When it was being done: from, to (0: still is).
    pub spans: Vec<(u64, u64)>,
    /// The human's 👎 and what came of it (recursiond's agents/steps.rs).
    pub redo: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Translation {
    pub text: String,
    pub failed: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Member {
    pub id: String,
    pub alias: String,
    pub kind: String,
    pub status: String,
    pub model: String,
    pub running_model: String,
    pub muted: bool,
    pub account: String,
    /// There for one task or run of a workflow only.
    pub temp_task: Value,
    pub temp_run: Value,
    pub waiting_for: String,
    /// What it left running between its turns.
    pub bg_tasks: Vec<Value>,
    pub replied: u64,
    pub replied_at: u64,
    pub status_at: u64,
    pub busy_at: u64,
    pub context_used: u64,
    pub context_window: u64,
    /// Its conversation, once it has one.
    pub cli_session_id: String,
    pub mode: String,
    pub effort: String,
    pub running_effort: String,
    /// The human's rules for it alone, and its own changes to what its chat may use: sent back
    /// as they came with any change to the rest.
    pub prompt: String,
    pub guides: Value,
    pub mcp: Value,
    pub skills: Value,
    pub rule_picks: Value,
}

/// A model's name as one says it: "claude-opus-5-6-20260101[1m]" is "opus 5.6".
pub fn named_model(raw: &str) -> String {
    let raw = raw.split('[').next().unwrap_or(raw);
    let Some(own) = raw.strip_prefix("claude-") else { return raw.into() };
    let number = |s: &str| s.len() < 4 && s.bytes().all(|b| b.is_ascii_digit());
    let mut out = String::new();
    let mut last = "";
    // A date of eight figures says nothing here.
    for part in own.split('-').filter(|p| !p.is_empty() && !(p.len() == 8 && p.bytes().all(|b| b.is_ascii_digit()))) {
        if !out.is_empty() {
            out.push(if number(part) && number(last) { '.' } else { ' ' });
        }
        out.push_str(part);
        last = part;
    }
    out
}

/// What an agent's turn took.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Spent {
    pub input: u64,
    pub output: u64,
    pub cost_usd: Option<f64>,
    pub started: Option<u64>,
    pub ended: Option<u64>,
    pub model: Option<String>,
}

impl Msg {
    /// A tool's, that hasn't come back.
    pub fn under_way(&self) -> bool {
        self.result.is_none() && self.ended.is_none()
    }

    /// Turned back by Recursion before it ran, its agent told to do something else first and make it
    /// again (the daemon's `gate::held_back`): nothing went wrong, and no subagent was sent out.
    pub fn held_back(&self) -> bool {
        const FIRST: [&str; 3] = ["Not run yet: the human follows", "Not run: the human pressed", "Not done yet: you are this chat's master"];
        // At its start, after what the CLI puts before it: not in what a command printed.
        self.is_error && self.result.as_ref().is_some_and(|r| FIRST.iter().any(|w| r.find(w).is_some_and(|at| at < 80)))
    }

    pub fn failed(&self) -> bool {
        self.is_error && !self.held_back()
    }

    /// A subagent that was sent out.
    pub fn is_sub(&self) -> bool {
        self.sub.is_some() && !self.held_back()
    }
}

impl Member {
    pub fn passing(&self) -> bool {
        [&self.temp_task, &self.temp_run].iter().any(|v| !matches!(v, Value::Null | Value::Bool(false)))
    }
    pub fn runs(&self) -> &str {
        if self.running_model.is_empty() { &self.model } else { &self.running_model }
    }
    /// The model it runs, as one says it.
    pub fn model_name(&self) -> String {
        named_model(self.runs())
    }
    /// How full its context is, 0 to 1, if that is known.
    pub fn context(&self) -> Option<f32> {
        (self.context_window > 0).then(|| (self.context_used as f32 / self.context_window as f32).min(1.0))
    }
    /// What it is doing, in a word; nothing at rest.
    pub fn state(&self) -> String {
        match self.status.as_str() {
            "" | "idle" if self.bg_tasks.is_empty() => String::new(),
            "" | "idle" => tr!("背景 {}", self.bg_tasks.len()),
            "starting" => tr!("啟動中").into(),
            "compacting" => tr!("壓縮中").into(),
            "waiting_permission" => tr!("等你核准").into(),
            _ => tr!("思考中").into(),
        }
    }
    pub fn waits(&self) -> bool {
        self.status == "waiting_permission"
    }
    pub fn idle(&self) -> bool {
        matches!(self.status.as_str(), "" | "idle")
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Vote {
    pub voter: String,
    pub option: usize,
    pub reason: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Poll {
    pub id: String,
    pub num: u64,
    pub question: String,
    pub description: String,
    pub options: Vec<String>,
    pub voters: Vec<String>,
    pub votes: Vec<Vote>,
    pub status: String,
    pub created: u64,
    pub removed: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Task {
    pub id: String,
    pub num: u64,
    pub text: String,
    pub state: String,
    pub worker: String,
    pub archived: bool,
    /// What it waits for the human to decide, why it failed, and who let it go then.
    pub wait: String,
    pub error: String,
    pub ignored: Option<Value>,
    /// Why it was passed over: done as far as the plan goes, but not by anyone.
    pub skipped: String,
    pub ask: Option<TaskAsk>,
    pub log: Vec<TaskEvent>,
}

/// A question of a task's, with choices.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct TaskAsk {
    pub q: String,
    pub why: String,
    pub options: Vec<String>,
    /// The choice shown first of all.
    pub main: usize,
    pub answer: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct TaskEvent {
    pub what: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Plan {
    pub id: String,
    pub num: u64,
    pub name: String,
    pub items: Vec<Task>,
    /// Recursion hands its tasks out itself.
    pub auto: Option<Auto>,
    /// Made by a run, which isn't started again.
    pub from: Option<Value>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Auto {
    pub paused: bool,
    /// Why it goes no further.
    pub why: String,
}

impl Task {
    /// Done, or failed and let go, as the daemon's `through` (agents/plans.rs).
    pub fn through(&self) -> bool {
        self.state == "done" || self.state == "failed" && self.ignored.is_some()
    }
}

impl Plan {
    pub fn done(&self) -> usize {
        self.items.iter().filter(|t| t.state == "done" && t.skipped.is_empty()).count()
    }

    /// Passed over, or failed and let go: nothing more is done about them.
    pub fn skipped(&self) -> usize {
        self.items.iter().filter(|t| t.through() && (t.state != "done" || !t.skipped.is_empty())).count()
    }

    /// How far it is: 3/5, and how many were skipped.
    pub fn stands(&self) -> String {
        let (done, all) = (self.done(), self.items.len());
        match self.skipped() {
            0 => format!("{done}/{all}"),
            n => tr!("{done}/{all} · 跳過 {n}"),
        }
    }
}

/// A document, page or file made for the chat; `target`: the document's id, the page's address or
/// the file's path.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Artifact {
    pub id: String,
    pub kind: String,
    pub target: String,
    pub title: String,
    pub by: String,
    pub updated: u64,
    pub removed: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ThreadMsg {
    pub from: String,
    pub text: String,
    pub ts: u64,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Thread {
    pub id: String,
    pub num: u64,
    pub msg: String,
    /// About all of it, not some words.
    pub whole: bool,
    pub quote: String,
    pub agent: String,
    /// The agent's own fork for it: none before it first answered.
    pub fork: Option<String>,
    pub messages: Vec<ThreadMsg>,
    pub status: String,
    pub updated: u64,
    pub removed: bool,
    pub live: Option<ThreadMsg>,
}

/// An agent's message the human doubted; `ask`: the message that asks about it, if one does.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Doubt {
    pub msg: String,
    pub ask: String,
    pub state: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Rating {
    pub msg: String,
    pub up: bool,
}

/// A prompt cast on a message, or a Skill the agents are told to answer with.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Spell {
    pub id: String,
    pub name: String,
    pub prompt: String,
    #[serde(alias = "desc")]
    pub description: String,
    pub action: String,
    pub hidden: bool,
}

impl Spell {
    /// Out of the app's menus.
    pub fn retired(&self) -> bool {
        self.action == "debate" || self.id == "workflow"
    }

    pub fn what(&self) -> &str {
        if self.description.is_empty() { &self.prompt } else { &self.description }
    }
}

/// A model an agent's CLI offers.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Offer {
    pub value: String,
    pub label: String,
    pub description: String,
    /// How hard it can think, in its CLI's words.
    pub efforts: Vec<String>,
    pub default_effort: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Account {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub email: String,
    pub plan: String,
    pub logged_in: bool,
    /// How much of each window is used, 0 to 1.
    pub usage: HashMap<String, f32>,
    /// When each starts anew, in seconds since 1970, and when they were read.
    pub resets: HashMap<String, f64>,
    pub usage_at: u64,
    pub expired: Option<Value>,
    pub url: String,
    pub error: String,
    /// A Claude token instead of a login: when it was saved.
    pub token: Option<u64>,
}

impl Account {
    /// Two of one login have the same limits.
    pub fn same_login(&self, b: &Account) -> bool {
        self.kind == b.kind && !self.email.is_empty() && self.email == b.email && self.logged_in && b.logged_in
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Info {
    pub version: String,
    pub protocol: u64,
    pub pid: u64,
    pub home: String,
    pub exe: String,
    pub started: u64,
}

/// An MCP server of Recursion's or a CLI's, and how its last test went. The values of what it is
/// given aren't told.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Server {
    pub command: String,
    pub args: Vec<String>,
    pub env: Value,
    pub url: String,
    pub headers: Value,
    pub sse: bool,
    pub from: String,
    #[serde(skip)]
    pub state: String,
    #[serde(skip)]
    pub tools: u64,
    #[serde(skip)]
    pub error: String,
}

impl Server {
    /// Names alone are kept of what has values: read before the nulls in them are cleaned away.
    fn read(v: &Value) -> Server {
        let mut rest = v.clone();
        let mut s: Server = read(&mut rest);
        (s.env, s.headers) = (v["env"].clone(), v["headers"].clone());
        s
    }

    pub fn what(&self) -> String {
        if self.command.is_empty() { self.url.clone() } else { std::iter::once(&self.command).chain(&self.args).map(String::as_str).collect::<Vec<_>>().join(" ") }
    }
}

/// A Skill or a rule: Recursion's own copy, or one found on this computer.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Piece {
    pub name: String,
    pub description: String,
    pub paths: Vec<String>,
    pub from: String,
    pub changed: bool,
    pub missing: bool,
    pub repo: String,
    pub own: bool,
    /// One found: where, whose, and "new", "same" or "changed".
    pub path: String,
    pub vendor: String,
    pub state: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Guide {
    pub path: String,
    pub lines: u64,
}

/// A chat or project closed, to open again.
#[derive(Debug, Clone, Default)]
pub struct Closed {
    pub id: String,
    pub what: String,
    /// Of agents that left: the chat, and each one's name and kind.
    pub chat: Option<String>,
    pub agents: Vec<(String, String)>,
}

#[derive(Debug, Clone, Default)]
pub struct Chat {
    pub messages: Vec<Msg>,
    pub members: Vec<Member>,
    /// The agent that hears what is said to no one by name (crates/recursiond/src/agents/master.rs).
    pub master: Option<String>,
    /// Agents that left, by id: their messages keep their names.
    pub former: HashMap<String, String>,
    /// How many messages are kept before the first one here.
    pub older: usize,
    pub loading_older: bool,
    /// The last one there was when the line to the daemon dropped: some after it may be missing.
    pub whole_to: Option<u64>,
    pub polls: Vec<Poll>,
    pub plans: Vec<Plan>,
    pub artifacts: Vec<Artifact>,
    pub threads: Vec<Thread>,
    pub ratings: Vec<Rating>,
    pub doubts: Vec<Doubt>,
    /// The stretches of it put away.
    pub recaps: Vec<crate::books::RecapRef>,
    /// The number of the first message still in the chat, fetched or not.
    pub first: Option<u64>,
    /// Its settings as the daemon has them: sent back whole with any change.
    pub settings: Value,
    /// An agent is answering.
    pub active: bool,
    /// The messages not given to their agents yet, and the agents they wait for.
    pub waiting: Vec<Waiting>,
    pub mode: Mode,
    pub held: Vec<Held>,
    /// Counts the changes, for what is worked out from it (view.rs).
    pub rev: u64,
}

impl Chat {
    /// Whether anything was said in it: that agents joined isn't yet.
    pub fn begun(&self) -> bool {
        self.older > 0 || !self.recaps.is_empty() || self.messages.iter().any(|m| m.kind != "system")
    }

    /// Who has something in the background, what it is (several are not named) and since when (ms; 0:
    /// not known). Not what one began for the master: that is told where it was asked ([`Chat::behind`]).
    pub fn background(&self) -> Vec<(&Member, String, u64)> {
        let text = |t: &Value| t["description"].as_str().unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ");
        self.members.iter().filter_map(|m| {
            let own: Vec<&Value> = m.bg_tasks.iter().filter(|t| self.mode.parallel || self.ask_of(m, t).is_none()).collect();
            let what = match own[..] {
                [] => return None,
                [t] if !text(t).is_empty() => { let what = text(t); tr!("背景：{what}") }
                _ => tr!("背景執行中").into(),
            };
            Some((m, what, since(&own)))
        }).collect()
    }

    /// What the master asked an agent that this, which it has in the background, was begun for: what
    /// the agent was at then says it, the last it did or said before. Not known since when, not
    /// for anything the master asked, or that waits (its line says so): none, and the box tells it.
    fn ask_of(&self, m: &Member, task: &Value) -> Option<&Msg> {
        let since = task["since"].as_u64().filter(|s| *s > 0)?;
        let ask = self.messages.iter().rev().find(|x| x.from == m.id && x.ts <= since)?.ask.as_ref()?;
        self.messages.iter().rev().find(|x| x.id == *ask && x.kind == "inquiry" && x.whom == m.id && x.state != "waiting")
    }

    /// Since when something runs in the background that was begun for what the master asked.
    pub fn behind(&self, ask: &Msg) -> Option<u64> {
        let m = self.members.iter().find(|m| m.id == ask.whom)?;
        let its: Vec<&Value> = m.bg_tasks.iter().filter(|t| self.ask_of(m, t).is_some_and(|a| a.id == ask.id)).collect();
        (!its.is_empty()).then(|| since(&its))
    }

    /// Whether what an agent is at is what the master asked: said there. That it waits for the
    /// human's yes is said by the box all the same.
    pub fn asked_of(&self, m: &Member) -> bool {
        m.status != "waiting_permission" && self.messages.iter().rev().any(|x| x.kind == "inquiry" && x.whom == m.id && x.state == "answering")
    }

    /// What each agent in a turn is on, those doing the same together:
    /// who, the words, and whether it is a step of its own list.
    pub fn doing(&self) -> Vec<(Vec<&Member>, String, bool)> {
        let (mut steps, mut rest): (Vec<(Vec<&Member>, String, bool)>, Vec<(Vec<&Member>, String, bool)>) = Default::default();
        for m in self.members.iter().filter(|m| !m.idle()) {
            // The list it wrote in this turn, if it did (not one a turn before it left, stopped or
            // not); while it compacts it is at none of its steps.
            let mut own = self.messages.iter().rev().filter(|x| x.from == m.id);
            let list = own.find(|x| x.kind == "todo" || x.turn).filter(|x| x.kind == "todo" && x.ts >= m.busy_at && m.status != "compacting");
            let list = list.or_else(|| self.messages.iter().rev().find(|x| x.kind == "todo" && x.from == m.id).filter(|x| m.status != "compacting" && self.goes_on(x)));
            if let Some((i, s, of)) = list.and_then(|x| x.todos.iter().position(|t| t.state == "doing").map(|i| (i, &x.todos[i], x.todos.len()))) {
                steps.push((vec![m], tr!("正在：{}（{} / {of}）", s.text, i + 1), true));
                continue;
            }
            let what = match m.status.as_str() {
                "starting" => tr!("啟動中…"),
                "compacting" => tr!("壓縮中…"),
                "waiting_permission" => tr!("等你核准…"),
                _ => tr!("思考中…"),
            };
            match rest.iter_mut().find(|r| r.1 == what) {
                Some(r) => r.0.push(m),
                None => rest.push((vec![m], what.into(), false)),
            }
        }
        steps.extend(rest);
        steps
    }

    pub fn name<'a>(&'a self, from: &'a str) -> &'a str {
        match from {
            "you" => tr!("你"),
            "system" => tr!("系統"),
            id => self.members.iter().find(|m| m.id == id).map(|m| m.alias.as_str()).or_else(|| self.former.get(id).map(String::as_str)).unwrap_or("agent"),
        }
    }
}

/// When the first of some background work began (ms; 0: not known).
fn since(tasks: &[&Value]) -> u64 {
    tasks.iter().filter_map(|t| t["since"].as_u64().filter(|s| *s > 0)).min().unwrap_or(0)
}

/// The number a message is called by, and who wrote it, for `> ↩#12` in a text.
pub fn quoted(text: &str) -> Vec<u64> {
    text.lines()
        .filter_map(|l| l.trim_start().strip_prefix('>')?.trim_start().strip_prefix("↩#"))
        .filter_map(|n| n.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok())
        .collect()
}

/// The names called with @ in a text, as the daemon reads them: not those in a quote or in code.
pub fn named(text: &str) -> Vec<String> {
    let (mut out, mut fenced) = (Vec::new(), false);
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
            continue;
        }
        if fenced || line.trim_start().starts_with('>') {
            continue;
        }
        // Every other piece between backticks is code.
        for plain in line.split('`').step_by(2) {
            let mut before = ' ';
            for (i, c) in plain.char_indices() {
                if c == '@' && !before.is_alphanumeric() {
                    let rest = &plain[i + 1..];
                    let end = rest.find(|c: char| !(c.is_alphanumeric() || "_-.".contains(c))).unwrap_or(rest.len());
                    let name = rest[..end].trim_end_matches('.').to_lowercase();
                    if !name.is_empty() {
                        out.push(name);
                    }
                }
                before = c;
            }
        }
    }
    out
}

impl Chat {
    /// Those a message may name, and the colour each is named in.
    pub fn names(&self, all: cpui::Color) -> Vec<(String, cpui::Color)> {
        let everyone = ["all", "全部", "所有人"].map(|n| (n.to_string(), all));
        self.members.iter().map(|m| (m.alias.to_lowercase(), crate::look::color_of(&m.id))).chain(everyone).collect()
    }

    /// What the human said, as one conversation has it: written in an agent's card (Parallel) it
    /// names nobody, so whom it was for is put before it, as if they had been named.
    pub fn said<'a>(&self, m: &'a Msg) -> std::borrow::Cow<'a, str> {
        let there = if m.parallel && m.from == "you" { named(&m.text) } else { return (&m.text).into() };
        let who: Vec<String> = m.to.iter().map(|t| self.name(t)).filter(|n| !there.contains(&n.to_lowercase())).map(|n| format!("@{n}")).collect();
        if who.is_empty() {
            return (&m.text).into();
        }
        // Under what it quotes; a line that is a block of its own (code, a list, a table) stays one.
        let at = m.text.split_inclusive('\n').take_while(|l| l.trim().is_empty() || l.trim_start().starts_with('>')).map(str::len).sum();
        let (quote, rest) = m.text.split_at(at);
        let quote = if quote.is_empty() || quote.ends_with("\n\n") { quote.to_string() } else { format!("{}\n\n", quote.trim_end()) };
        let block = rest.starts_with(|c: char| "`~#|-*+ \t".contains(c) || c.is_ascii_digit());
        format!("{quote}{}{}{rest}", who.join(" "), if block { "\n\n" } else { " " }).into()
    }

    /// Who a text would go to (the daemon decides in the same way): those named, else the master, else
    /// those quoted (not in Parallel, where each has a box of its own), else everyone. The flag: they were not picked, it is everyone.
    pub fn to(&self, text: &str) -> (Vec<&Member>, bool) {
        let names = named(text);
        let all = |n: &String| ["all", tr!("全部"), tr!("所有人")].contains(&n.as_str());
        let picked: Vec<&Member> = if names.iter().any(all) {
            vec![]
        } else if names.is_empty() && (self.mode.parallel || self.chief().is_some()) {
            vec![]
        } else if names.is_empty() {
            let from: Vec<&str> = quoted(text).iter().filter_map(|n| self.messages.iter().find(|m| m.seq == *n)).map(|m| m.from.as_str()).collect();
            self.members.iter().filter(|m| from.contains(&m.id.as_str())).collect()
        } else {
            self.members.iter().filter(|m| names.contains(&m.alias.to_lowercase())).collect()
        };
        match self.chief().filter(|_| picked.is_empty() && !names.iter().any(all)) {
            Some(m) => (vec![m], false),
            None if picked.is_empty() => (self.members.iter().collect(), true),
            None => (picked, false),
        }
    }

    /// A list of what its agent asked others for as well: whom it still waits for.
    pub fn shared(&self, list: &Msg) -> Vec<&str> {
        let said = |ts: u64| self.messages.iter().filter(|m| m.from == "you" && m.ts <= ts).map(|m| m.ts).max();
        let of = said(list.ts);
        self.messages.iter().filter(|m| m.kind == "inquiry" && m.from == list.from && ["waiting", "answering"].contains(&m.state.as_str()) && said(m.ts) == of).map(|m| self.name(&m.whom)).collect()
    }

    /// Whether an agent at work, woken, is at a list of a turn before this one.
    pub fn goes_on(&self, list: &Msg) -> bool {
        self.members.iter().any(|m| m.id == list.from && !m.idle()) && list.going
    }

    /// Where an agent last said something: a message of its own, or the card of what another asked
    /// it and it answered (the daemon's `latest_reply` is the same).
    pub fn latest(&self, member: &str) -> Option<&Msg> {
        let said = |m: &Msg| match m.kind.as_str() {
            "text" if m.from == member && m.ask.is_none() && m.run.is_none() && !m.text.trim().is_empty() => Some(m.ts),
            "inquiry" if m.whom == member && !m.answer.trim().is_empty() => Some(m.ended.unwrap_or(m.ts)),
            _ => None,
        };
        self.messages.iter().filter_map(|m| Some((said(m)?, m))).max_by_key(|(ts, m)| (*ts, m.seq)).map(|(_, m)| m)
    }

    /// The chat's master, where it counts: not muted, and not in Parallel.
    pub fn chief(&self) -> Option<&Member> {
        self.members.iter().find(|m| self.master.as_ref() == Some(&m.id) && !m.muted && !self.mode.parallel)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Chat,
    Terminal,
    Browser,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub window: String,
    pub panel: String,
    pub title: String,
    pub kind: Kind,
    /// What a browser is at: an address, or `doc:<id>`, a document.
    pub url: String,
    /// The chat it is a sub-window of.
    pub under: Option<String>,
    /// Which of its window's panels stands for it in the tabs and the sidebar: its first chat, else
    /// its first; itself, where the window isn't split.
    pub lead: String,
    /// The folder it works in, where that isn't its project's: a Home chat's own.
    pub cwd: Option<String>,
}

/// How a window is divided (`Node` in crates/recursiond/src/model.rs).
#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    Leaf(String),
    /// Beside each other, or `row` false: one over the other; `sizes`: shares of 1.
    Split { id: String, row: bool, children: Vec<Node>, sizes: Vec<f32> },
}

/// The least of a split that a panel is dragged to.
const LEAST: f32 = 0.06;

impl Node {
    /// Of the daemon's, with the panels shown here alone.
    fn read(v: &Value, shown: &[String]) -> Option<Node> {
        let Some(all) = v["children"].as_array() else {
            return v["panel"].as_str().filter(|p| shown.iter().any(|s| s == p)).map(|p| Node::Leaf(p.into()));
        };
        let size = |i: usize| v["sizes"][i].as_f64().filter(|s| *s > 0.0).map_or(1.0 / all.len() as f32, |s| s as f32);
        let (mut children, mut sizes): (Vec<_>, Vec<_>) = all.iter().enumerate().filter_map(|(i, c)| Some((Node::read(c, shown)?, size(i)))).unzip();
        let sum: f32 = sizes.iter().sum();
        sizes.iter_mut().for_each(|s| *s /= sum);
        // One left out of it can't be told a size: such a split isn't dragged.
        let id = if children.len() == all.len() { v["id"].as_str().unwrap_or_default() } else { "" };
        match children.len() {
            0 | 1 => children.pop(),
            _ => Some(Node::Split { id: id.into(), row: v["dir"] != "column", children, sizes }),
        }
    }

    pub fn panels(&self) -> Vec<&str> {
        match self {
            Node::Leaf(p) => vec![p],
            Node::Split { children, .. } => children.iter().flat_map(Node::panels).collect(),
        }
    }

    /// Puts the edge before the `i`th child of the split `of` at `at` of 1; its sizes then.
    pub fn drag(&mut self, of: &str, i: usize, at: f32) -> Option<&[f32]> {
        let Node::Split { id, children, sizes, .. } = self else { return None };
        if id != of {
            return children.iter_mut().find_map(|c| c.drag(of, i, at));
        }
        let before: f32 = sizes[..i - 1].iter().sum();
        let both = sizes[i - 1] + sizes[i];
        // Two already smaller than that share what they have.
        let least = LEAST.min(both / 2.0);
        sizes[i - 1] = (at - before).clamp(least, both - least);
        sizes[i] = both - sizes[i - 1];
        Some(sizes)
    }
}

impl Entry {
    /// It stands for its window.
    pub fn leads(&self) -> bool {
        self.lead == self.panel
    }


    /// The sidebar lists chats alone (#12106): a terminal
    /// or a browser has its tab.
    pub fn listed(&self) -> bool {
        self.under.is_none() && self.kind == Kind::Chat && self.leads()
    }

    /// The document it shows.
    pub fn doc(&self) -> Option<&str> {
        self.url.strip_prefix("doc:")
    }

    pub fn icon(&self) -> crate::look::Icon {
        match self.kind {
            Kind::Chat => crate::icons::CHAT,
            Kind::Terminal => crate::icons::TERMINAL,
            Kind::Browser if self.doc().is_some() => crate::icons::DOC,
            Kind::Browser if path(&self.url).is_some() => crate::icons::FILE,
            Kind::Browser => crate::icons::BROWSER,
        }
    }
}

/// The project's file a browser shows (`file:<path>`); a `file://` address is a page.
pub fn path(url: &str) -> Option<&str> {
    url.strip_prefix("file:").filter(|p| !p.starts_with("//"))
}

/// The host of an address.
fn host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |u| u.1);
    rest.split(['/', '?', '#']).next().unwrap_or(rest)
}

/// A document of a project's, without its text.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Doc {
    pub id: String,
    pub title: String,
    pub kind: String,
    pub author: String,
    /// Counts up as it is written anew.
    pub rev: u64,
    pub chat: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Project {
    pub id: String,
    pub name: String,
    pub cwd: String,
    pub home: bool,
    pub chats: Vec<Entry>,
    pub docs: Vec<Doc>,
    /// As the daemon has it, without its windows: what its settings are read from.
    pub raw: Value,
}

#[derive(Default)]
pub struct Model {
    pub projects: Vec<Project>,
    /// The windows that are split, by their ids; and how often the daemon told of windows.
    pub splits: HashMap<String, Node>,
    pub told: u64,
    /// Home's own id, there with no chat in it too.
    pub home: Option<String>,
    /// When each chat was last talked in.
    pub recent: HashMap<String, u64>,
    /// How often the human cast each spell, by its name.
    pub spell_uses: HashMap<String, usize>,
    /// What was found of the words looked for (find.rs).
    pub found: Option<crate::find::Found>,
    /// The maps of chats (map.rs).
    pub maps: HashMap<String, Vec<crate::map::Point>>,
    /// Those that came and weren't looked at yet.
    pub mapped: HashSet<String>,
    /// The daemon is of before there were any: not asked again.
    pub no_maps: bool,
    /// The chat a question on Welcome made.
    pub answered: Option<String>,
    /// Done as asked, to be said once.
    pub said: Vec<String>,
    pub reports: crate::dash::Reports,
    /// The files of a turn's changes before and after, by its id, once asked for.
    pub sides: HashMap<String, Vec<crate::changes::Side>>,
    pub tasks: crate::tasks::Told,
    /// Knowledge, recaps and what goes with them.
    pub books: crate::books::Books,
    pub chats: HashMap<String, Chat>,
    /// Why something asked of the daemon wasn't done, to be shown once.
    pub error: Option<String>,
    /// Every chat's agents, opened here or not.
    pub roster: HashMap<String, Vec<Member>>,
    pub spells: Vec<Spell>,
    /// The spells as the daemon has them, sent back whole with any change.
    pub raw_spells: Vec<Value>,
    /// The theme chosen; none yet while nothing has come from the daemon.
    pub theme: Option<Option<String>>,
    /// The language chosen, "" for the system's; none yet, as the theme.
    pub lang: Option<String>,
    pub tools_off: Vec<String>,
    pub offers: HashMap<String, Vec<Offer>>,
    pub accounts: Option<Vec<Account>>,
    /// When they last came.
    pub accounts_at: u64,
    pub servers: Option<std::collections::BTreeMap<String, Server>>,
    /// Those the CLIs have, each "new", "same" or "changed" against ours.
    pub found_servers: Vec<(String, Server, String)>,
    /// Ours and those found, of "skill" and "rule".
    pub library: HashMap<String, (Vec<Piece>, Vec<Piece>)>,
    /// A project's guidance files, and those on.
    pub guides: HashMap<String, (Vec<Guide>, Vec<String>)>,
    /// Texts asked for: "<project>/<path>" or "<kind>/<name>/<path>".
    pub texts: HashMap<String, String>,
    /// What an agent has in its context, while it is looked at (context.rs).
    pub contexts: HashMap<String, crate::context::Context>,
    /// A local server's models, and whether each is loaded; none yet while it is asked.
    pub served: HashMap<String, Option<Vec<(String, bool)>>>,
    pub info: Option<Info>,
    /// What each terminal runs.
    pub running: HashMap<String, String>,
    /// What the daemon said of terminals, for those that keep them (term.rs).
    pub news: Vec<(String, crate::term::News)>,
    /// A terminal to log in with, just begun: its panel and title.
    pub setup: Option<(String, String)>,
    /// Answers about a Claude token being entered (token.rs).
    pub token_news: Vec<Value>,
    /// What the daemon said of a server being written (server.rs).
    pub server_news: Vec<Value>,
    /// Which CLIs are on the daemon's machine, by kind: its version, or null. None: not asked yet.
    pub clis: Option<Value>,
    pub skills: HashMap<String, Vec<Spell>>,
    pub closed: Vec<Closed>,
    /// Come for the window to take: documents asked for, files let in to a chat, a thread opened.
    pub docs: Vec<(String, Option<String>)>,
    /// What agents are to do in their browsers.
    pub steps: Vec<Value>,
    /// Answers about whiteboards, and drawings for them.
    pub boards: Vec<Value>,
    pub granted: Vec<(String, Vec<String>, Value)>,
    pub thread: Option<(String, String)>,
}

fn panels(node: &Value, out: &mut Vec<String>) {
    if let Some(p) = node["panel"].as_str() {
        out.push(p.into());
    }
    for c in node["children"].as_array().into_iter().flatten() {
        panels(c, out);
    }
}

/// The daemon writes null for what there isn't: left out, or serde refuses the whole for it.
fn clean(v: &mut Value) {
    match v {
        Value::Object(o) => {
            o.retain(|_, v| !v.is_null());
            o.values_mut().for_each(clean);
        }
        Value::Array(a) => a.iter_mut().for_each(clean),
        _ => {}
    }
}

pub(crate) fn read<T: for<'a> Deserialize<'a> + Default>(v: &mut Value) -> T {
    clean(v);
    serde_json::from_value(v.take()).unwrap_or_default()
}

/// A list, but for what in it can't be read.
pub(crate) fn list<T: for<'a> Deserialize<'a>>(v: &mut Value) -> Vec<T> {
    clean(v);
    let Value::Array(a) = v.take() else { return vec![] };
    a.into_iter().filter_map(|x| serde_json::from_value(x).ok()).collect()
}

fn put<T>(list: &mut Vec<T>, x: T, same: impl Fn(&T, &T) -> bool) {
    match list.iter_mut().find(|y| same(y, &x)) {
        Some(y) => *y = x,
        None => list.push(x),
    }
}

impl Model {
    /// Takes in one message of the daemon's.
    pub fn apply(&mut self, mut m: Value) {
        let kind = m["t"].as_str().unwrap_or_default().to_string();
        if kind == "state" {
            self.running = m["terms"].as_object().into_iter().flatten().filter_map(|(id, t)| Some((id.clone(), t["fg"].as_str()?.to_string()))).collect();
            let state = if m["state"].is_object() { m["state"].take() } else { m };
            return self.state(&state);
        }
        if kind == "error" {
            let why = m["msg"].as_str().unwrap_or("?");
            if why.contains("unknown variant `ws_map`") {
                self.no_maps = true;
            } else if !self.tasks.unknown(why) && !crate::context::unknown(&mut self.contexts, why) {
                self.error = Some(why.into());
            }
            return;
        }
        if self.books.apply(&kind, &mut m) {
            return;
        }
        match kind.as_str() {
            "home_chat" => return self.answered = m["panel"].as_str().map(str::to_string),
            "recent_chats" => {
                // Left as it is by a daemon that doesn't tell.
                if let Some(uses) = m["spells"].as_object() {
                    self.spell_uses = uses.iter().filter_map(|(k, n)| Some((k.clone(), n.as_u64()? as usize))).collect();
                }
                self.recent = m["chats"].as_array().into_iter().flatten().filter_map(|c| Some((c["panel"].as_str()?.into(), c["ts"].as_u64()?))).collect();
                return;
            }
            "ws_found" => return self.found = Some(read(&mut m)),
            "ws_map" => {
                let (panel, points) = (m["panel"].as_str().unwrap_or_default().to_string(), list(&mut m["points"]));
                self.mapped.insert(panel.clone());
                return drop(self.maps.insert(panel, points));
            }
            "tasks" => return self.tasks.report(&mut m),
            "task_turn" => return self.tasks.turn(&mut m),
            "task_times" => return self.tasks.times(&mut m),
            "usage_report" => return self.reports.usage = Some((crate::look::now(), read(&mut m))),
            "stats_report" => return self.reports.stats = Some((crate::look::now(), read(&mut m))),
            "git_report" => return self.reports.git = Some((crate::look::now(), read(&mut m))),
            "memory_stats" => return self.reports.mistakes = Some((crate::look::now(), read(&mut m))),
            "worktree_cleaned" => {
                let freed = m["freed"].as_f64().unwrap_or(0.0);
                let freed = if freed < 1e9 { format!("{:.0} MB", freed / 1e6) } else { format!("{:.1} GB", freed / 1e9) };
                return self.said.push(tr!("已清掉編譯產物，約 {freed}"));
            }
            "worktree_released" => return self.said.push(tr!("已釋放，分支 {} 保留著", m["branch"].as_str().unwrap_or_default())),
            "ws_roster" => {
                self.roster = m["panels"].as_object_mut().into_iter().flatten().map(|(p, v)| (p.clone(), list(v))).collect();
                return;
            }
            "models" => {
                self.offers.insert(m["kind"].as_str().unwrap_or_default().into(), list(&mut m["models"]));
                return;
            }
            "mcp_state" => {
                let status = m["status"].take();
                let one = |(n, v): (&String, &Value)| {
                    let (mut s, at) = (Server::read(v), &status[n.as_str()]);
                    let text = |k: &str| at[k].as_str().unwrap_or_default().to_string();
                    (s.state, s.error, s.tools) = (text("state"), text("error"), at["tools"].as_u64().unwrap_or(0));
                    (n.clone(), s)
                };
                self.servers = Some(m["servers"].as_object().into_iter().flatten().map(one).collect());
                self.found_servers = m["found"].as_array().into_iter().flatten().map(|f| (f["name"].as_str().unwrap_or_default().into(), Server { from: f["from"].as_str().unwrap_or_default().into(), ..Server::read(&f["server"]) }, f["state"].as_str().unwrap_or_default().into())).collect();
                return;
            }
            "library" => return drop(self.library.insert(m["kind"].as_str().unwrap_or_default().into(), (list(&mut m["items"]), list(&mut m["found"])))),
            "context_text" => {
                let of = |k: &str| m[k].as_str().unwrap_or_default();
                if let Some(c) = self.contexts.get_mut(&crate::context::key(of("panel"), of("member"))) {
                    c.take(&mut m);
                }
                return;
            }
            "library_text" => {
                let of = |k: &str| m[k].as_str().unwrap_or_default();
                return drop(self.texts.insert(format!("{}/{}/{}", of("kind"), of("name"), of("path")), of("text").into()));
            }
            "guides" => return drop(self.guides.insert(m["session"].as_str().unwrap_or_default().into(), (list(&mut m["found"]), list(&mut m["picks"])))),
            "guide" => {
                let of = |k: &str| m[k].as_str().unwrap_or_default();
                return drop(self.texts.insert(format!("{}/{}", of("session"), of("path")), of("text").into()));
            }
            "server_models" => {
                let all = m["models"].as_array().into_iter().flatten().filter_map(|x| Some((x["id"].as_str()?.to_string(), x["loaded"] == true))).collect();
                return drop(self.served.insert(m["account"].as_str().unwrap_or_default().into(), Some(all)));
            }
            "accounts" => {
                self.accounts_at = crate::look::now();
                return self.accounts = Some(list(&mut m["accounts"]));
            }
            "claude_token" => return self.token_news.push(m),
            "server_test" | "server_saved" => return self.server_news.push(m),
            "cli_status" => return self.clis = Some(m),
            "setup_panel" => return self.setup = Some((m["panel"].as_str().unwrap_or_default().into(), m["title"].as_str().unwrap_or_default().into())),
            "replay" | "out" | "exit" => {
                use crate::term::News;
                let data = base64::engine::general_purpose::STANDARD.decode(m["data"].as_str().unwrap_or_default()).unwrap_or_default();
                self.news.push((
                    m["panel"].as_str().unwrap_or_default().into(),
                    match kind.as_str() {
                        "replay" => News::Replay(data),
                        "out" => News::Out(data),
                        _ => News::Exit,
                    },
                ));
                return;
            }
            "canvas" | "canvas_draw" => return self.boards.push(m),
            "browse_req" => return self.steps.push(m),
            "changes" => return drop(self.sides.insert(m["id"].as_str().unwrap_or_default().into(), list(&mut m["files"]))),
            "daemon_info" => return self.info = Some(read(&mut m)),
            "doc" => {
                if let Some(id) = m["doc"].as_str() {
                    self.docs.push((id.into(), m["html"].as_str().map(str::to_string)));
                }
                return;
            }
            _ => {}
        }
        let Some(panel) = m["panel"].as_str().map(str::to_string) else { return };
        match kind.as_str() {
            "ws_skills" => return drop(self.skills.insert(panel, list(&mut m["skills"]))),
            "files_granted" => return self.granted.push((panel, list(&mut m["paths"]), m["mark"].take())),
            "thread_opened" => {
                self.thread = Some((panel, m["thread"].as_str().unwrap_or_default().into()));
                return;
            }
            "ws_member" => {
                let mut one = m["member"].clone();
                put(self.roster.entry(panel.clone()).or_default(), read::<Member>(&mut one), |a, b| a.id == b.id);
            }
            "ws_member_removed" => {
                if let Some(r) = self.roster.get_mut(&panel) {
                    r.retain(|x| Some(x.id.as_str()) != m["member"].as_str());
                }
            }
            _ => {}
        }
        if kind == "ws_state" {
            let active = m["round"]["active"] == true;
            let waiting = list(&mut m["round"]["waiting"]);
            let held = list(&mut m["round"]["cards"]);
            return self.open(panel, m["ws"].take(), active, waiting, held);
        }
        let Some(chat) = self.chats.get_mut(&panel) else { return };
        match kind.as_str() {
            "ws_msg" => {
                let msg: Msg = read(&mut m["msg"]);
                match chat.messages.iter().rposition(|x| x.id == msg.id) {
                    Some(i) => chat.messages[i] = msg,
                    // A change to one not fetched: nothing to show.
                    None if chat.older > 0 && chat.messages.first().is_some_and(|f| msg.seq < f.seq) => return,
                    None => chat.messages.push(msg),
                }
            }
            "ws_delta" => {
                let (id, text) = (m["id"].as_str().unwrap_or_default(), m["text"].as_str().unwrap_or_default());
                let Some(x) = chat.messages.iter_mut().rev().find(|x| x.id == id) else { return };
                x.text.push_str(text);
            }
            "ws_older" => {
                let first = chat.messages.first().map_or(u64::MAX, |x| x.seq);
                let mut more: Vec<Msg> = list(&mut m["messages"]);
                more.retain(|x| x.seq < first);
                chat.messages.splice(0..0, more);
                chat.older = m["older"].as_u64().unwrap_or(0) as usize;
                chat.loading_older = false;
            }
            "ws_msg_removed" => chat.messages.retain(|x| Some(x.id.as_str()) != m["id"].as_str()),
            "ws_member" => {
                let member: Member = read(&mut m["member"]);
                put(&mut chat.members, member, |a, b| a.id == b.id);
            }
            "ws_poll" => put(&mut chat.polls, read(&mut m["poll"]), |a: &Poll, b| a.id == b.id),
            "ws_thread" => put(&mut chat.threads, read(&mut m["thread"]), |a: &Thread, b| a.id == b.id),
            "ws_artifact" => put(&mut chat.artifacts, read(&mut m["artifact"]), |a: &Artifact, b| a.id == b.id),
            "ws_todos" => chat.plans = list(&mut m["lists"]),
            "ws_settings" => chat.settings = m["settings"].take(),
            "ws_round" => (chat.active, chat.waiting, chat.held) = (m["active"] == true, list(&mut m["waiting"]), list(&mut m["cards"])),
            "ws_master" => chat.master = m["master"].as_str().map(str::to_string),
            "ws_mode" => chat.mode = read(&mut m["mode"]),
            "ws_member_removed" => {
                let id = m["member"].as_str().unwrap_or_default();
                if let Some(i) = chat.members.iter().position(|x| x.id == id) {
                    let gone = chat.members.remove(i);
                    chat.former.insert(gone.id, gone.alias);
                }
            }
            _ => return,
        }
        chat.rev += 1;
    }

    fn state(&mut self, state: &Value) {
        self.home = state["sessions"].as_array().into_iter().flatten().find(|s| s["home"] == true).and_then(|s| s["id"].as_str()).map(str::to_string);
        self.told += 1;
        self.splits.clear();
        let splits = &mut self.splits;
        self.projects = state["sessions"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|s| {
                let mut ids = Vec::new();
                for w in s["windows"].as_array().into_iter().flatten() {
                    let mut own = Vec::new();
                    panels(&w["root"], &mut own);
                    // A chat's settings are beside the chat here, no window of their own.
                    let ours = |p: &Value| p["kind"] == "browser" && !p["url"].as_str().is_some_and(|u| u.starts_with("settings:"));
                    own.retain(|p| ["workspace", "terminal"].iter().any(|k| state["panels"][p]["kind"] == *k) || ours(&state["panels"][p]));
                    if let Some(n @ Node::Split { .. }) = Node::read(&w["root"], &own) {
                        splits.insert(w["id"].as_str().unwrap_or_default().into(), n);
                    }
                    ids.extend(own.into_iter().map(|p| (p, w["id"].as_str().unwrap_or_default().to_string())));
                }
                // A task's chat is no chat of its own: it goes with the one it came out of.
                let heads: Vec<(String, String)> = ids.iter().filter(|(p, _)| state["panels"][p]["kind"] == "workspace" && state["panels"][p]["task"].is_null()).cloned().collect();
                let under = |window: &str| {
                    if heads.iter().any(|(_, w)| w == window) {
                        return None;
                    }
                    ids.iter().filter(|(_, w)| w == window).find_map(|(p, _)| heads.iter().find(|(h, _)| state["panels"][p]["from"] == h.as_str())).map(|(h, _)| h.clone())
                };
                let lead = |window: &str| {
                    let mut own = ids.iter().filter(|(_, w)| w == window).map(|(p, _)| p);
                    let first = own.clone().next().cloned().unwrap_or_default();
                    own.find(|p| state["panels"][p]["kind"] == "workspace").cloned().unwrap_or(first)
                };
                let docs: Vec<Doc> = list(&mut s["docs"].clone());
                let mut i = 0;
                let chats = ids
                    .iter()
                    .cloned()
                    .map(|(panel, window)| {
                        let p = &state["panels"][&panel];
                        let kind = match p["kind"].as_str() {
                            Some("terminal") => Kind::Terminal,
                            Some("browser") => Kind::Browser,
                            _ => Kind::Chat,
                        };
                        i += (kind == Kind::Chat) as usize;
                        let url = p["url"].as_str().unwrap_or_default().to_string();
                        let title = p["title"].as_str().filter(|t| !t.is_empty()).map(str::to_string);
                        let named = || match kind {
                            Kind::Terminal => tr!("終端").into(),
                            Kind::Chat => tr!("群聊 {i}"),
                            Kind::Browser => match (url.strip_prefix("doc:"), path(&url)) {
                                (Some(id), _) => docs.iter().find(|d| d.id == id).map_or(tr!("文件").into(), |d| d.title.clone()),
                                (_, Some(f)) => f.rsplit('/').next().filter(|n| !n.is_empty()).unwrap_or(tr!("檔案")).into(),
                                _ => Some(host(&url)).filter(|h| !h.is_empty()).unwrap_or(tr!("瀏覽器")).into(),
                            },
                        };
                        Entry { title: title.unwrap_or_else(named), under: under(&window), lead: lead(&window), cwd: p["cwd"].as_str().map(str::to_string), panel, window, kind, url }
                    })
                    .collect();
                let mut raw = s.clone();
                if let Some(o) = raw.as_object_mut() {
                    o.retain(|k, _| k != "windows" && k != "docs");
                }
                Project { id: s["id"].as_str().unwrap_or_default().into(), name: s["name"].as_str().unwrap_or_default().into(), cwd: s["cwd"].as_str().unwrap_or_default().into(), chats, docs, home: s["home"] == true, raw }
            })
            // Home's own pages aren't drawn here.
            .filter(|p: &Project| !p.home || !p.chats.is_empty())
            .collect();
        self.spells = list(&mut state["spells"].clone());
        self.raw_spells = state["spells"].as_array().cloned().unwrap_or_default();
        self.lang = Some(state["lang"].as_str().unwrap_or_default().to_string());
        self.theme = Some(state["theme"].as_str().map(str::to_string));
        self.tools_off = list(&mut state["tools_off"].clone());
        self.closed = state["closed"]
            .as_array()
            .into_iter()
            .flatten()
            .rev()
            .filter_map(|c| {
                let what = match c["kind"].as_str()? {
                    "session" => tr!("專案 {}", c["session"]["name"].as_str()?),
                    "chat" => format!("{} › {}", c["session_name"].as_str()?, c["panel"]["title"].as_str().unwrap_or(tr!("群聊"))),
                    "agents" => tr!("{} 的 agent", c["chat_name"].as_str().unwrap_or(tr!("群聊"))),
                    _ => return None,
                };
                let agents = c["members"].as_array().into_iter().flatten().map(|m| (m["alias"].as_str().unwrap_or_default().to_string(), m["kind"].as_str().unwrap_or_default().to_string())).collect();
                let chat = (c["kind"] == "agents").then(|| c["panel"].as_str().map(str::to_string)).flatten();
                Some(Closed { id: c["id"].as_str()?.into(), what, chat, agents })
            })
            .collect();
    }

    /// A chat as sent whole: its latest messages. Those fetched before them stay, but for any
    /// put away since.
    fn open(&mut self, panel: String, mut ws: Value, active: bool, waiting: Vec<Waiting>, held: Vec<Held>) {
        let was = self.chats.remove(&panel).unwrap_or_default();
        let messages: Vec<Msg> = list(&mut ws["messages"]);
        let older = ws["older"].as_u64().unwrap_or(0) as usize;
        let first = messages.first().map_or(u64::MAX, |m| m.seq);
        // Only if none is missing between: else they are fetched again, back from these.
        let last = was.whole_to.or(was.messages.last().map(|m| m.seq));
        let whole = last.is_some_and(|l| l.saturating_add(1) >= first);
        let mut kept: Vec<Msg> = was.messages.into_iter().filter(|m| whole && m.seq < first).collect();
        kept.drain(..kept.len().saturating_sub(older));
        let older = older - kept.len();
        kept.extend(messages);
        let former = ws["former"].as_object().into_iter().flatten().map(|(id, f)| (id.clone(), f["alias"].as_str().unwrap_or_default().to_string())).collect();
        let members: Vec<Member> = list(&mut ws["members"]);
        self.roster.insert(panel.clone(), members.clone());
        let polls = list(&mut ws["polls"]);
        let plans = list(&mut ws["todo_lists"]);
        let artifacts = list(&mut ws["artifacts"]);
        let threads = list(&mut ws["threads"]);
        let ratings = list(&mut ws["ratings"]);
        let (doubts, first) = (list(&mut ws["doubts"]), ws["first"].as_u64());
        let recaps = list(&mut ws["recaps"]);
        let settings = ws["settings"].take();
        let mode = read(&mut ws["mode"]);
        let master = ws["master"].as_str().map(str::to_string);
        self.chats.insert(panel, Chat { messages: kept, members, master, polls, plans, artifacts, threads, ratings, doubts, recaps, first, settings, active, waiting, mode, held, former, older, loading_older: false, whole_to: None, rev: was.rev + 1 });
    }

    /// What to ask the daemon for the messages before those of a chat: nothing while it is asked.
    /// The line dropped: what is said till a chat is sent whole again isn't had.
    pub fn dropped(&mut self) {
        self.contexts.clear();
        self.no_maps = false;
        // One may be installed by the time it is back.
        self.clis = None;
        for c in self.chats.values_mut() {
            c.whole_to = c.whole_to.or(Some(c.messages.last().map_or(0, |m| m.seq)));
            c.loading_older = false;
        }
    }

    /// The same, back to a message further up.
    pub fn ask_from(&mut self, panel: &str, seq: u64) -> Option<Value> {
        let mut ask = self.ask_older(panel)?;
        ask["from"] = json!(seq);
        Some(ask)
    }

    pub fn ask_older(&mut self, panel: &str) -> Option<Value> {
        let chat = self.chats.get_mut(panel).filter(|c| c.older > 0 && !c.loading_older)?;
        chat.loading_older = true;
        Some(json!({ "t": "ws_messages", "panel": panel, "before": chat.messages.first()?.seq, "limit": 200 }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(id: &str, seq: u64) -> Value {
        json!({ "id": id, "seq": seq, "from": "a", "kind": "text", "text": id })
    }
    fn seqs(m: &Model) -> Vec<u64> {
        m.chats["p"].messages.iter().map(|m| m.seq).collect()
    }

    #[test]
    fn a_model_is_named_as_one_says_it() {
        for (raw, name) in [("claude-opus-5-6", "opus 5.6"), ("claude-sonnet-5-20260101[1m]", "sonnet 5"), ("claude-3-5-haiku-20241022", "3.5 haiku"), ("opus", "opus"), ("gpt-6.3-astra", "gpt-6.3-astra"), ("", "")] {
            assert_eq!(named_model(raw), name);
        }
    }

    #[test]
    fn what_the_daemon_refuses_is_said_in_its_words() {
        let mut m = Model::default();
        m.apply(json!({ "t": "error", "msg": "no such chat" }));
        assert_eq!(m.error.as_deref(), Some("no such chat"));
    }

    #[test]
    fn a_reply_grows_older_ones_come_before_and_a_chat_sent_again_keeps_them() {
        let mut m = Model::default();
        m.apply(json!({ "t": "ws_state", "panel": "p", "ws": { "messages": [msg("c", 3), msg("d", 4)], "older": 2, "members": [{ "id": "a", "alias": "claude" }] } }));
        m.apply(json!({ "t": "ws_delta", "panel": "p", "id": "d", "text": "!" }));
        assert_eq!(m.chats["p"].messages[1].text, "d!");
        assert_eq!(m.ask_older("p").unwrap()["before"], 3);
        assert!(m.ask_older("p").is_none(), "asked once");
        m.apply(json!({ "t": "ws_older", "panel": "p", "messages": [msg("a", 1), msg("b", 2)], "older": 0 }));
        assert_eq!(seqs(&m), [1, 2, 3, 4]);
        m.apply(json!({ "t": "ws_state", "panel": "p", "ws": { "messages": [msg("d", 4), msg("e", 5)], "older": 3 } }));
        assert_eq!((seqs(&m), m.chats["p"].older), (vec![1, 2, 3, 4, 5], 0));
        // Two put away in a recap meanwhile.
        m.apply(json!({ "t": "ws_state", "panel": "p", "ws": { "messages": [msg("e", 5)], "older": 2 } }));
        assert_eq!(seqs(&m), [3, 4, 5]);
    }

    #[test]
    fn what_was_missed_while_away_leaves_no_hole() {
        let mut m = Model::default();
        let all = |r: std::ops::RangeInclusive<u64>| r.map(|i| msg(&i.to_string(), i)).collect::<Vec<_>>();
        m.apply(json!({ "t": "ws_state", "panel": "p", "ws": { "messages": all(1..=200), "older": 0 } }));
        m.dropped();
        // One said to all before the chat is sent again.
        m.apply(json!({ "t": "ws_msg", "panel": "p", "msg": msg("501", 501) }));
        m.apply(json!({ "t": "ws_state", "panel": "p", "ws": { "messages": all(302..=501), "older": 301 } }));
        assert_eq!((m.chats["p"].messages.len(), m.chats["p"].older), (200, 301));
        assert_eq!(m.ask_older("p").unwrap()["before"], 302);
        m.apply(json!({ "t": "ws_older", "panel": "p", "messages": all(102..=301), "older": 101 }));
        m.ask_older("p").unwrap();
        m.apply(json!({ "t": "ws_older", "panel": "p", "messages": all(1..=101), "older": 0 }));
        assert_eq!(seqs(&m), (1..=501).collect::<Vec<_>>());
        // None missed: what there was stays.
        m.dropped();
        m.apply(json!({ "t": "ws_state", "panel": "p", "ws": { "messages": all(400..=502), "older": 399 } }));
        assert_eq!(seqs(&m), (1..=502).collect::<Vec<_>>());
    }

    #[test]
    fn chats_are_listed_under_their_projects_in_order() {
        let mut m = Model::default();
        m.apply(json!({ "t": "state", "state": {
            "panels": { "a": { "kind": "workspace", "title": "dev" }, "b": { "kind": "terminal" }, "c": { "kind": "workspace" } },
            "sessions": [{ "id": "s", "name": "recursion", "windows": [{ "root": { "type": "split", "children": [{ "panel": "a" }, { "panel": "b" }] } }, { "root": { "panel": "c" } }] }, { "id": "t", "name": "empty", "windows": [] }]
        } }));
        assert_eq!(m.projects.len(), 2, "one without a chat is there too, to make one in");
        assert_eq!(m.projects[0].chats.iter().map(|c| c.title.as_str()).collect::<Vec<_>>(), ["dev", "終端", "群聊 2"]);
    }

    #[test]
    fn null_and_what_cannot_be_read_do_not_lose_the_rest() {
        let mut m = Model::default();
        let (mut a, bad) = (msg("a", 1), json!({ "id": 7, "seq": "x" }));
        a["result"] = Value::Null;
        a["summary"] = Value::Null;
        m.apply(json!({ "t": "ws_state", "panel": "p", "round": { "active": true }, "ws": { "messages": [a, bad, msg("c", 3)], "members": [{ "id": "x", "alias": "claude", "model": null }] } }));
        assert_eq!(seqs(&m), [1, 3]);
        assert_eq!((m.chats["p"].members[0].alias.as_str(), m.chats["p"].active), ("claude", true));
        assert_eq!(m.roster["p"].len(), 1);
    }

    #[test]
    fn a_text_goes_to_those_named_else_quoted_else_all() {
        let mut m = Model::default();
        m.apply(json!({ "t": "ws_state", "panel": "p", "ws": { "messages": [msg("m", 204)], "members": [{ "id": "a", "alias": "Codex" }, { "id": "b", "alias": "claude" }] } }));
        let to = |t: &str| m.chats["p"].to(t).0.iter().map(|m| m.alias.clone()).collect::<Vec<_>>().join(",");
        assert_eq!(to("hi"), "Codex,claude");
        assert_eq!(to("> ↩#204 @claude\n> x\n\n好"), "Codex", "the one quoted, not the name in the quote");
        assert_eq!(to("> ↩#204 @Codex\n@claude 你看"), "claude");
        assert_eq!(to("`@claude` a@claude.com"), "Codex,claude");
        assert_eq!(to("@all"), "Codex,claude");
    }
}
