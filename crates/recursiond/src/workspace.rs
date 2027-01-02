//! Group-chat workspaces: members, transcript, persistence.

use crate::i18n::tr;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentKind {
    Claude,
    Codex,
    /// Any agent speaking the Agent Client Protocol; which one is its `account` (agents/acp.rs).
    Acp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MemberStatus {
    #[default]
    Idle,
    Starting,
    Thinking,
    WaitingPermission,
    /// Summarising its own conversation to free context (compact).
    Compacting,
}

/// How much an agent may do without asking. Same three levels for both CLIs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PermMode {
    /// Asks before editing files and before running commands.
    Ask,
    /// Edits files on its own, asks before running commands.
    #[default]
    Edits,
    /// Never asks; no sandbox.
    Auto,
}

impl PermMode {
    pub fn label(self) -> String {
        match self {
            PermMode::Ask => tr!("perm.ask"),
            PermMode::Edits => tr!("perm.edits"),
            PermMode::Auto => tr!("perm.auto"),
        }
    }
    /// Claude's `--permission-mode`.
    pub fn claude(self) -> &'static str {
        match self {
            PermMode::Ask => "default",
            PermMode::Edits => "acceptEdits",
            PermMode::Auto => "bypassPermissions",
        }
    }
    /// Codex's (approvalPolicy, sandbox).
    pub fn codex(self) -> (&'static str, &'static str) {
        match self {
            PermMode::Ask => ("untrusted", "workspace-write"),
            PermMode::Edits => ("on-request", "workspace-write"),
            PermMode::Auto => ("never", "danger-full-access"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Member {
    pub id: String,
    pub kind: AgentKind,
    pub alias: String,
    #[serde(default)]
    pub model: Option<String>,
    /// The model the CLI says it is running: the one in `model`, or, with none picked, the CLI's
    /// own default (which only the CLI knows).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub running_model: Option<String>,
    /// Account id it runs under (see accounts.rs); None = the default account of its kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// Its own copy of the project, once it had one (agents/parallel.rs): the same ever after.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copy: Option<Copy>,
    /// CLI conversation id, used to resume after restarts.
    #[serde(default)]
    pub cli_session_id: Option<String>,
    #[serde(default)]
    pub cost_usd: f64,
    #[serde(default)]
    pub status: MemberStatus,
    /// Latest rate-limit utilisation reported by the CLI (0–1), e.g. {"five_hour": 0.1}.
    #[serde(default)]
    pub usage: std::collections::BTreeMap<String, f64>,
    /// Tokens in the agent's context as of its latest model call, and the model's limit (0 = unknown).
    #[serde(default)]
    pub context_used: u64,
    #[serde(default)]
    pub context_window: u64,
    /// Highest message `seq` this agent has been shown.
    #[serde(default)]
    pub seen: u64,
    #[serde(default)]
    pub mode: PermMode,
    /// How hard it thinks, in its CLI's own words (Claude's `--effort`, Codex's reasoning
    /// effort); None = the CLI's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// The effort its CLI says it ran its latest turn with (what "default" is, when `effort` is None).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub running_effort: Option<String>,
    /// Rules the human gave this agent alone: above the chat's rules and the project's.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub prompt: String,
    /// Its own changes to the chat's instructions files, MCP servers, Skills and rules (see `Overrides`).
    #[serde(default, skip_serializing_if = "Overrides::is_empty")]
    pub guides: Overrides,
    #[serde(default, skip_serializing_if = "Overrides::is_empty")]
    pub mcp: Overrides,
    #[serde(default, skip_serializing_if = "Overrides::is_empty")]
    pub skills: Overrides,
    #[serde(default, skip_serializing_if = "Overrides::is_empty")]
    pub rule_picks: Overrides,
    /// The roles it holds here (roles.rs ids): the steps for them it may be given, and what it may do.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roles: Vec<String>,
    /// While it waits for the human's permission: what for (the request's summary), for the
    /// sidebar's Agents list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting_for: Option<String>,
    /// The chat's `next_seq` when it last finished a turn: a reply after the human last looked
    /// at the chat is a new one.
    #[serde(default)]
    pub replied: u64,
    /// When it last replied (ms): the sidebar's Agents list puts the latest first, across chats.
    #[serde(default)]
    pub replied_at: u64,
    /// When its status last changed (ms): blocked and working agents, the latest first.
    #[serde(default)]
    pub status_at: u64,
    /// When it last went from idle to busy (ms): how long this turn has taken, approvals included.
    #[serde(default)]
    pub busy_at: u64,
    /// Since a compaction, `context_used` is an estimate (0: not known); its next reply brings
    /// the real figure.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub context_estimated: bool,
    /// Background work still running after its turn ended: Claude's own `background_tasks_changed`
    /// list (it wakes itself when one finishes), or Codex's commands that outlived their turn.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bg_tasks: Vec<BgTask>,
    /// Background work its process took with it when it ended: told to it on its next turn.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bg_lost: Vec<BgTask>,
    /// Muted by the human: it doesn't speak in the chat (not even named with @), only does the
    /// tasks a run gives it; it reads what it missed once it may speak again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub muted: bool,
    /// Added for one workflow run (that plan's id): it starts with nothing of the chat, sees only
    /// its run, and leaves when the run is over.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temp_run: Option<String>,
    /// A project's worker: added for this one task (its id), with nothing of the chat; it leaves
    /// once the task is through (agents/project.rs).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temp_task: Option<String>,
}

impl Member {
    /// Its process ended: what still ran in the background ended with it.
    pub fn lose_bg_tasks(&mut self) {
        let lost = std::mem::take(&mut self.bg_tasks);
        self.bg_lost.extend(lost);
    }
}

/// One piece of an agent's background work: a command or a subagent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BgTask {
    pub id: String,
    /// Claude's `task_type` (`local_bash`, `local_agent`, …), or `command` for Codex.
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub description: String,
    /// When it was first told of.
    #[serde(default)]
    pub since: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermState {
    Pending,
    Allowed,
    AlwaysAllowed,
    Denied,
}

/// What came of a card that says the master stopped (`Body::MasterStopped`): nothing yet, it was
/// told to go on, another took over, or it went on without.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopState {
    Open,
    Again,
    Moved,
    Over,
}

/// How far what the master asked is (`Body::Inquiry`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InquiryState {
    /// Its agent is busy: it gets it after.
    Waiting,
    Answering,
    Answered,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Body {
    Text { text: String },
    /// `size`: how long the tool's whole answer was (characters), before `result` was cut short:
    /// what the agent took into its context, for the usage Dashboard.
    Tool { tool_use_id: String, name: String, summary: String, #[serde(default)] detail: String, #[serde(default)] result: Option<String>, #[serde(default)] is_error: bool, #[serde(default, skip_serializing_if = "Option::is_none")] size: Option<u64>, #[serde(default, skip_serializing_if = "Option::is_none")] sub: Option<Sub>, /** When its result came (ms since epoch): with the message's `ts`, how long it ran. */ #[serde(default, skip_serializing_if = "Option::is_none")] ended: Option<u64> },
    Permission { request_id: String, tool: String, summary: String, detail: String, state: PermState },
    System { text: String },
    Error { text: String },
    /// The master asked another agent of the chat something (agents/master.rs): `whom` (a member
    /// id), and, once it ended, its `answer` (or why there is none).
    Inquiry { whom: String, text: String, state: InquiryState, #[serde(default, skip_serializing_if = "String::is_empty")] answer: String, #[serde(default, skip_serializing_if = "Option::is_none")] ended: Option<u64>,
        /// What it may write for it (paths from the project's folder; none: it only reads), what
        /// more it asked for and why, and whose turn has files it waits for (member ids).
        /// (`may`: a message has `files` of its own.)
        /// `sort`: what sort of help it is (`agents/master.rs`, SORTS; empty: not said), for the Dashboard.
        #[serde(default, skip_serializing_if = "String::is_empty")] sort: String,
        #[serde(rename = "may", default, skip_serializing_if = "Vec::is_empty")] files: Vec<String>, #[serde(default, skip_serializing_if = "Vec::is_empty")] needs: Vec<String>, #[serde(default, skip_serializing_if = "String::is_empty")] why: String, #[serde(default, skip_serializing_if = "Vec::is_empty")] waits: Vec<String> },
    /// The chat's master (`who`, a member id) stopped before it was through (agents/stuck.rs):
    /// why, and what is `left`, for the human, who has it go on or picks another.
    MasterStopped { who: String, why: String, #[serde(default, skip_serializing_if = "String::is_empty")] left: String,
        /// The human's message (its number) it was at: that is gone on with, whatever was said to others since.
        asked: u64, state: StopState },
    /// An agent created (`updated: false`) or replaced a session document.
    Doc { doc: String, title: String, #[serde(default)] updated: bool },
    /// The agent's account needs logging in again; the UI offers a button for it.
    Relogin { account: String, name: String, text: String, #[serde(default)] resolved: bool },
    /// Loop guard tripped; the UI offers "continue".
    Guard { text: String, #[serde(default)] resolved: bool },
    /// The human started a poll; the card shows its live state from `Workspace.polls`.
    Poll { poll: String },
    /// A poll ended: the point where agents are told the result.
    PollClosed { poll: String },
    /// An agent's change to Knowledge: done, or put to the human (knowledge.rs).
    Knowledge { change: crate::knowledge::Change },
    /// What an agent changed in the project in a turn (changes.rs): each file's lines added and
    /// removed; the card opens the two sides.
    /// `changes`: the record's id; `changed`: its files (not `id` nor `files`: a body sits
    /// flattened in its message, which has both).
    Changes { changes: String, changed: Vec<crate::changes::Changed> },
    /// What a plan running by itself did (agents/auto.rs): a line for the human, and, when it
    /// wakes a member (`woke`), what that member is told. Not `to`: a body sits flattened in its
    /// message, whose `to` is the human's addressees.
    Run { plan: String, #[serde(default, skip_serializing_if = "Option::is_none")] task: Option<String>, text: String, #[serde(default, skip_serializing_if = "Option::is_none")] woke: Option<String>, #[serde(default, skip_serializing_if = "String::is_empty")] brief: String },
    /// What an agent means to do in its turn and how far it is (Claude's TodoWrite, Codex's plan,
    /// an ACP agent's plan): one per turn, updated in place as the agent ticks it off. `title`:
    /// what it is all for; those CLIs' own plans have none, nor have lists of before there was one.
    Todo { #[serde(default, skip_serializing_if = "String::is_empty")] title: String, #[serde(default, skip_serializing_if = "Option::is_none")] split: Option<Split>, todos: Vec<TodoStep> },
    /// What an agent thought in its turn, as its CLI sums it up (Claude's thinking summaries,
    /// Codex's reasoning summaries): one per turn, a step for each stretch of thinking, updated
    /// in place. For the human to see only: never given to the agents, kept out of recaps and
    /// memory. `live`: a stretch is still being thought.
    Think { steps: Vec<ThinkStep>, #[serde(default, skip_serializing_if = "std::ops::Not::not")] live: bool },
}

/// One stretch of an agent's thinking: its summary, and when it started and ended (ms since
/// epoch; the UI puts each next to the tool call that came after it).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ThinkStep {
    pub text: String,
    pub start: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<u64>,
    /// Which stretch of the CLI's it is, while it streams (Codex's reasoning item: two may come
    /// at once, their words interleaved). Not kept.
    #[serde(skip)]
    pub key: String,
}

/// What a chat's master decided on having others help with what it does (agents/split.rs). On its
/// list, or by itself when it keeps none (`todos` empty).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Split {
    /// "share": others do some of it. "own": it does all of it itself.
    pub how: String,
    /// Why, in a line of its own for the human.
    pub why: String,
    /// The human's message (its number) it was decided for.
    #[serde(default)]
    pub from: u64,
    /// How many steps the list had then; 0: there was none yet.
    #[serde(default)]
    pub of: usize,
    /// It was asked to think again: as the list had grown, and as it was through.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub grew: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub closing: bool,
}

/// One thing an agent means to do. `state`: "todo", "doing" or "done".
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct TodoStep {
    pub text: String,
    pub state: String,
    /// Which one it is in its list, whatever its words and place (agents/steps.rs). 0: of a list
    /// of before they were told apart.
    #[serde(default, skip_serializing_if = "zero")]
    pub id: u32,
    /// When it was being done: from, to (ms since epoch; to 0: still is).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spans: Vec<(u64, u64)>,
    /// The human's 👎: "bad" (its agent doesn't know yet), "asked" (a message tells it), "again"
    /// (it is checking), "checked" (it ran something and ticked it again), "unchecked" (it didn't).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub redo: String,
    /// Since when it is checking.
    #[serde(default, skip_serializing_if = "none_yet")]
    pub redo_at: u64,
}

fn zero(n: &u32) -> bool {
    *n == 0
}
fn none_yet(n: &u64) -> bool {
    *n == 0
}

impl TodoStep {
    /// From the agents' own words for a step's state: Claude's and ACP's `pending` /
    /// `in_progress` / `completed`, Codex's `pending` / `inProgress` / `completed`.
    pub fn new(text: &str, status: &str) -> Self {
        let state = match status {
            "completed" | "done" => "done",
            "in_progress" | "inProgress" | "doing" => "doing",
            _ => "todo",
        };
        TodoStep { text: text.trim().to_string(), state: state.into(), ..Default::default() }
    }

    /// Said wrong by the human, and not looked at again yet.
    pub fn open_redo(&self) -> bool {
        matches!(self.redo.as_str(), "bad" | "asked" | "again")
    }

    /// Its time runs while it is being done.
    pub fn timed(&mut self, at: u64) {
        let open = self.spans.last().is_some_and(|s| s.1 == 0);
        match (self.state == "doing", open) {
            (true, false) => self.spans.push((at, 0)),
            (false, true) => self.stopped(at),
            _ => {}
        }
    }

    pub fn stopped(&mut self, at: u64) {
        if let Some(s) = self.spans.last_mut().filter(|s| s.1 == 0) {
            s.1 = at.max(s.0);
        }
    }
}

/// A part of a message translated for the human: the words picked, and their translation
/// (empty while it is being made; `failed` if it couldn't be).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Translation {
    pub quote: String,
    #[serde(default)]
    pub text: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub failed: bool,
}

/// A whole message translated for the human, sentence by sentence (the button under it): into
/// `to` ("en" or "zh-TW"), each sentence (`src`, as the chat cut it) with its translation (`dst`,
/// at the same index). `making` while it is done; `error` if it couldn't be.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Bilingual {
    pub to: String,
    #[serde(default)]
    pub src: Vec<String>,
    #[serde(default)]
    pub dst: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub making: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// What a subagent did under a tool call that started it (Claude's Agent tool, Codex's spawned
/// agent): kept out of the chat, so it doesn't read as its parent's own words; the card folds it
/// under the call. `report`: the last thing it wrote (its hand-back); `done`: it has finished.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Sub {
    #[serde(default)]
    pub tools: u32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub report: String,
    #[serde(default)]
    pub done: bool,
    /// When it finished (ms since epoch): one in the background goes on after its call came back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<u64>,
    /// Its latest tool calls (`tools` counts them all).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub calls: Vec<SubCall>,
}

/// A tool call of a subagent's. `result`: only how it begins, for the whole card is sent anew with
/// each of them; `ask`: the permission it waits, or waited, for (its `request_id`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SubCall {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub summary: String,
    pub ts: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<u64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_error: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub result: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ask: Option<String>,
}

impl Sub {
    const KEPT: usize = 60;

    pub fn call(&mut self, id: &str, name: String, summary: &str) {
        self.tools += 1;
        if self.calls.len() >= Self::KEPT {
            self.calls.remove(0);
        }
        self.calls.push(SubCall { id: id.into(), name, summary: summary.lines().next().unwrap_or("").chars().take(200).collect(), ts: now_ms(), ..Default::default() });
    }

    pub fn came_back(&mut self, id: &str, result: &str, is_error: bool) {
        if let Some(c) = self.calls.iter_mut().find(|c| c.id == id) {
            (c.ended, c.is_error, c.result) = (Some(now_ms()), is_error, result.trim().chars().take(300).collect());
        }
    }

    /// That call waits for the human's yes to this request.
    pub fn asks(&mut self, id: &str, request: &str) {
        if let Some(c) = self.calls.iter_mut().find(|c| c.id == id) {
            c.ask = Some(request.into());
        }
    }

    pub fn finish(&mut self) {
        self.done = true;
        self.ended.get_or_insert_with(now_ms);
    }
}

/// Lines selected in an editor: where (inside the project), the function they are in, and the text.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CodeSel {
    pub file: String,
    pub from: u64,
    pub to: u64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub func: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub ft: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Message {
    pub id: String,
    pub ts: u64,
    /// "you" for the human, otherwise a member id.
    pub from: String,
    /// Monotonic per workspace; agents track what they've seen by seq.
    #[serde(default)]
    pub seq: u64,
    /// Addressed members (empty = everyone). Only set on human messages. (A run line once kept
    /// the member it woke in a `to` of its own, one id: read, and moved back by `load`.)
    #[serde(default, skip_serializing_if = "Vec::is_empty", deserialize_with = "one_or_many")]
    pub to: Vec<String>,
    #[serde(default)]
    pub streaming: bool,
    /// First message of an agent's turn: starts a new header row in the UI.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub turn: bool,
    /// Sent from a doc page (`recursion.reply` / `sendPrompt`) rather than typed: shown as a card.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<DocVia>,
    /// A thread's conclusion brought back to the main chat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_thread: Option<ThreadRef>,
    /// The message the human was answering (their "回覆").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<ReplyRef>,
    /// The messages the human quoted in the text (`> ↩#12` blocks), in order: one message
    /// answering several.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub replies: Vec<ReplyRef>,
    /// Project files the human attached (paths relative to the session's folder).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    /// Things from the chat's 產出 the human pointed at (dragged into the box).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub refs: Vec<OutputRef>,
    /// What the human asked the agents to make of it, from the composer's menu: "doc" (a
    /// document, doc_write), "todo" (the chat's todo list).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub asks: Vec<String>,
    /// The spells the human cast on it, as they were then (a spell changed later doesn't
    /// change what this message said).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spells: Vec<SpellUse>,
    /// The Skill the human picked in the composer for this message: the agents that have it are
    /// told to load it before answering.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skill: Option<String>,
    /// Code the human had selected in their editor when sending (nvimsel.rs): shown as a tag, given whole to the agents.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sel: Option<CodeSel>,
    /// More code quoted with it, after `sel` (several picked in the diff window).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sels: Vec<CodeSel>,
    /// Parts of it the human had translated (English to Chinese, Chinese to English): shown
    /// under it, for the human only; agents are never given them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub translations: Vec<Translation>,
    /// The whole of it translated sentence by sentence, one per language asked for: for the human only.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bilingual: Vec<Bilingual>,
    /// What the whole turn cost; set on the turn's first message when the turn ends.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<TurnUsage>,
    /// Said while doing a task of a running plan (a run's step): kept with that task, out of the
    /// chat, and not handed to the other agents (each step sees what its run hands it, no more).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<RunTag>,
    /// Said answering what the master asked (the id of that `Body::Inquiry`): shown folded there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ask: Option<String>,
    /// What an agent said its reply is about, for the other agents (see agents/about.rs).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<About>,
    /// A to-do list that its agent goes on with in a later turn, now under way.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub going: bool,
    /// A to-do list that waits for background work its agent left running, which wakes it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub bg_on: bool,
    /// It was stopped before it was through.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cut: bool,
    /// Said while the chat was in Parallel (agents/parallel.rs), or in a turn that began then: only
    /// who it is for is told of it, and it stays so when the chat goes back to Normal.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub parallel: bool,
    /// In Parallel, one agent may get a message long after another did: member → the number it
    /// comes after in that agent's own card.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub after: std::collections::BTreeMap<String, u64>,
    /// While it is written: its end so far, not shown because it may be the line `about` comes from.
    #[serde(skip)]
    pub tail: String,
    #[serde(flatten)]
    pub body: Body,
}

/// A reply in short, by the agent that wrote it.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct About {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub topic: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub summary: String,
    /// What it waits for the human to decide or do.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub needs: String,
}

/// The task of a running plan a message was said doing.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RunTag {
    pub plan: String,
    pub task: String,
    /// It speaks to the human (names them, or ends asking something): shown in the chat too,
    /// with where it comes from, not only in its task's thread.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ask: bool,
}

impl RunTag {
    pub fn new(plan: impl Into<String>, task: impl Into<String>) -> Self {
        RunTag { plan: plan.into(), task: task.into(), ask: false }
    }
}

/// Whether words said on a run's task are for the human: they name them (`@you`, `@human`,
/// `@你`), or their last line asks something.
pub fn asks_human(text: &str) -> bool {
    let lower = text.to_lowercase();
    let named = ["@you", "@human", "@你"].iter().any(|n| {
        lower.match_indices(n).any(|(i, _)| {
            let after = lower[i + n.len()..].chars().next();
            // `@you` but not `@youtube`; `@你` is whole whatever follows.
            *n == "@你" || !after.is_some_and(|c| c.is_alphanumeric() || c == '_')
        })
    });
    let last = text.lines().map(|l| l.trim().trim_end_matches(['*', '_', '`', ' '])).filter(|l| !l.is_empty()).last().unwrap_or("");
    named || last.ends_with('?') || last.ends_with('？')
}

impl Message {
    /// A message said on a run's task: whether it is for the human, from its words as they are now
    /// (a streamed text's grow).
    pub fn mark_ask(&mut self) {
        if let (Some(tag), Body::Text { text }) = (self.run.as_mut(), &self.body) {
            tag.ask = asks_human(text);
        }
    }
    /// A text message with nothing in it (an answer that streamed nothing).
    pub fn text_is_empty(&self) -> bool {
        matches!(&self.body, Body::Text { text } if text.trim().is_empty())
    }
}

/// One of the chat's outputs a human message points at.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OutputRef {
    pub kind: RefKind,
    /// The artifact's, poll's, thread's or todo list's id.
    pub id: String,
    /// A todo item's id, when it is one item of the list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<String>,
    /// Its title when sent, so the message still reads right once it is gone.
    #[serde(default)]
    pub title: String,
    /// A document marked up by the human: the edition drawn on. `id` is then the document's own, and
    /// `item` the picture's path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rev: Option<u64>,
    /// The document's edition when it was sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub now: Option<u64>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum RefKind {
    Doc,
    Diagram,
    Page,
    File,
    Poll,
    Todo,
    Thread,
    /// One of this chat's recaps (#55), by its id.
    Recap,
    /// Something in Knowledge (knowledge.rs): an item, a recap (`r:<project>:<id>`) or a group (`g:<group>`).
    Knowledge,
    /// A workflow (workflows.rs), or one step of it (`item`: its place, "2.1").
    Workflow,
    /// This chat's Wiki: its decisions in force (decisions.rs), or one chapter of it (`item`: its title).
    Wiki,
}

impl RefKind {
    fn word(self) -> &'static str {
        match self {
            RefKind::Doc => "document",
            RefKind::Diagram => "diagram",
            RefKind::Page => "web page",
            RefKind::File => "file",
            RefKind::Poll => "poll",
            RefKind::Todo => "plan",
            RefKind::Thread => "side thread",
            RefKind::Recap => "recap",
            RefKind::Knowledge => "knowledge",
            RefKind::Workflow => "workflow",
            RefKind::Wiki => "wiki",
        }
    }
}

/// What a reply points at, copied when sent so it still reads right if the original changes.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ReplyRef {
    pub msg: String,
    /// "you" or a member id.
    pub from: String,
    /// The start of its text.
    pub text: String,
    /// The part of it the human selected and answers (empty: the whole message).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub quote: String,
}

pub const REPLY_EXCERPT: usize = 300;
/// The most of a selected part a reply keeps.
pub const REPLY_QUOTE: usize = 2000;

/// The human's 👍 or 👎 on an agent's answer (a turn, by its first message): agents/rate.rs.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Rating {
    pub msg: String,
    pub up: bool,
    /// 👎: what the human said was wrong (may be none).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    pub time: u64,
    /// 👍: "working" while its decisions are written into the Wiki, then "done" or "failed".
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub state: String,
    /// 👍: the Wiki entries it made (decisions::Fix "pin" ids).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// The human doubts an agent's message: checked against the chat's Wiki and messages.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Doubt {
    /// The message doubted, the part of it quoted, and what the human asked about it (may be none).
    pub msg: String,
    #[serde(default)]
    pub seq: u64,
    #[serde(default)]
    pub quote: String,
    #[serde(default)]
    pub note: String,
    /// The human's message that raised it (quoting the doubted one).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ask: Option<String>,
    pub time: u64,
    /// "pending", "checking", "done" or "failed".
    pub state: String,
    /// What checking found ("supported", "misused", …): see agents/doubt.rs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verdict: Option<String>,
    /// The inline finding on the message that raised the doubt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report: Option<String>,
    /// A thread made by versions that opened one for every doubt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ThreadRef {
    pub thread: String,
    pub num: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DocVia {
    pub doc: String,
    pub title: String,
    /// What the page sent, as it sent it (the message text adds the label and @mention for agents).
    pub data: String,
}

/// One round of a task before its run was sent back: what came of it, who did it, and why the
/// round ended (the sending step's words).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Round {
    pub n: u32,
    #[serde(default)]
    pub result: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    pub at: u64,
    /// Why it was sent back (on every task of the round); "" for the step that sent it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub why: String,
    /// Its outputs, as kept in the run's folder for this round (`round-1/report.md`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
}

/// What a task of a plan cost: the turns its agents spent holding it.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct TaskCost {
    pub turns: u32,
    /// Tokens read, the cached ones (far cheaper) among them.
    pub input: u64,
    #[serde(default)]
    pub cached: u64,
    pub output: u64,
    /// Claude's price; Codex (subscription) says none.
    #[serde(default)]
    pub cost_usd: f64,
    /// Time in its agents' turns (ms).
    #[serde(default)]
    pub ms: u64,
}

/// Tokens used by one agent turn. `input` includes cached tokens; `cached` is the cache-read part.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct TurnUsage {
    pub input: u64,
    pub cached: u64,
    pub output: u64,
    /// Claude reports a price; Codex (subscription) does not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_usd: Option<f64>,
    /// When the turn was handed to the agent and when it ended (ms since epoch).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<u64>,
    /// How full the agent's context was at the end of the turn, and how much it holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_used: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u64>,
    /// The `seq` of the human message the agent had last been given when the turn began: the
    /// question the turn answers, even when its first words come after the next question.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trigger: Option<u64>,
    /// The model it ran on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

/// A turn whose messages a rewind took away: what it used stays counted (see usage.rs).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Spent {
    pub ts: u64,
    /// The member's id.
    pub from: String,
    pub usage: TurnUsage,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Workspace {
    /// Frozen while its project has a project agent: read only, its agents stopped (still
    /// members), its plans paused, nothing wakes anyone (agents/project.rs).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frozen: Option<Frozen>,
    /// Who led this chat's swarm when there was one (a member id): read into `leads` on load.
    #[serde(default, skip_serializing)]
    pub swarm: Option<String>,
    /// Who lead a swarm in this chat now (`/Swarm @x`, agents/project.rs), several at once: each
    /// until the plans it laid out are over.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub leads: Vec<Lead>,
    /// The agent (a member id) that hears what the human says to no one by name, and may ask the
    /// others (agents/master.rs). None: everyone hears it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub master: Option<String>,
    pub members: Vec<Member>,
    pub messages: Vec<Message>,
    #[serde(default)]
    pub next_seq: u64,
    /// Side discussions about one message, each with a forked copy of its author's conversation.
    #[serde(default)]
    pub threads: Vec<Thread>,
    #[serde(default)]
    pub next_thread: u64,
    /// Things the agents made for this chat (documents, pages they opened), listed beside threads.
    #[serde(default)]
    pub artifacts: Vec<Artifact>,
    #[serde(default)]
    pub polls: Vec<Poll>,
    /// Files outside the project the human picked from their computer: picking one lets the
    /// chat's agents read it (and the viewer show it). Absolute, canonical paths.
    #[serde(default)]
    pub grants: Vec<String>,
    /// Pictures and files attached to messages, taken off the 產出 list (`<message id>/<path>`):
    /// the messages keep them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files_removed: Vec<String>,
    #[serde(default)]
    pub next_poll: u64,
    /// The chat's todo lists, kept by the human and the agents alike.
    #[serde(default)]
    pub todo_lists: Vec<Plan>,
    #[serde(default)]
    pub next_list: u64,
    /// Before named lists there was one list: read only, to move it into `todo_lists`.
    #[serde(default, skip_serializing)]
    todos: Vec<Task>,
    #[serde(default)]
    pub settings: ChatSettings,
    /// Normal (one conversation) or Parallel (each agent its own): agents/parallel.rs.
    #[serde(default, skip_serializing_if = "Mode::is_new")]
    pub mode: Mode,
    /// Agents that left, by member id: their messages, votes and threads keep their names.
    #[serde(default)]
    pub former: std::collections::BTreeMap<String, FormerMember>,
    /// Each agent's turns, oldest first: what lets a rewind take its conversation back.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub turns: std::collections::BTreeMap<String, Vec<TurnMark>>,
    /// Rewinds an agent's conversation still has to take, done when it next starts: the point
    /// to go back to (Claude: the message to resume at; Codex: the first turn to drop).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub rewinds: std::collections::BTreeMap<String, String>,
    /// Stretches of this chat put away as recaps, oldest first: their messages are no longer in
    /// `messages` but in `~/.recursion/recaps/<project>/` (see recaps.rs).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recaps: Vec<crate::recaps::RecapRef>,
    /// Messages the human doubted, and what checking them found (agents/doubt.rs).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub doubts: Vec<Doubt>,
    /// The human's 👍 / 👎 on agents' answers (agents/rate.rs).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ratings: Vec<Rating>,
    /// The recap being made, if any (see recaps.rs).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recap_making: Option<crate::recaps::Making>,
    /// member id → the last recap it was told about.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub recaps_told: std::collections::BTreeMap<String, u64>,
    /// member id → what its Codex conversation was told, and the summary of the one before it
    /// (agents/fresh.rs).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub told: std::collections::BTreeMap<String, crate::agents::fresh::Told>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub handovers: std::collections::BTreeMap<String, crate::agents::fresh::Handover>,
    /// Turns a rewind took out of the chat, kept for the usage they cost.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spent: Vec<Spent>,
    /// Claude CLI conversation id → the `total_cost_usd` it last reported. That total is the whole
    /// conversation's, a resumed one's too: a turn costs what it adds to it.
    #[serde(default, skip_serializing_if = "std::collections::HashMap::is_empty")]
    pub cli_costs: std::collections::HashMap<String, f64>,
    /// Matters (matters.rs) the human said are over, and when.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub closed: std::collections::BTreeMap<String, u64>,
}

/// An agent's own copy of the project (a git worktree): its top folder and branch.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Copy {
    pub dir: String,
    pub branch: String,
}

/// How a chat's agents work together: in one conversation (Normal), or each in its own (Parallel).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Mode {
    #[serde(default)]
    pub parallel: bool,
    /// In Parallel: the first message number since it was turned on.
    #[serde(default)]
    pub from: u64,
    /// The stretches that were in Parallel and are over: first and last message number.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub past: Vec<(u64, u64)>,
    /// The project isn't in git: in Parallel its agents share the folder.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shared: bool,
    /// member → what it was last told of the mode: in Parallel or not, and up to which message
    /// it knows of the stretches past.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub told: std::collections::BTreeMap<String, (bool, u64)>,
}

impl Mode {
    fn is_new(&self) -> bool {
        *self == Mode::default()
    }
}

/// When a chat was frozen, and its plans that were running then (they stay paused after).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Frozen {
    pub at: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paused: Vec<String>,
}

/// One turn of an agent.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct TurnMark {
    /// The last message seq it was shown for this turn.
    pub upto: u64,
    /// The last seq in the chat when the turn ended; None while it runs (or if it never ended).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<u64>,
    /// Claude: its last message in the turn (to resume at). Codex: the turn's id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub point: Option<String>,
}

/// Where a rewind takes an agent's conversation.
#[derive(Debug, PartialEq)]
pub enum Back {
    /// It has nothing from the target on: leave it.
    Keep,
    /// Go back to `point` (see `Workspace::rewinds`) and keep the first `turns` marks;
    /// it has then been shown messages up to `seen`.
    To { point: String, turns: usize, seen: u64 },
    /// Nothing to go back to: a new conversation, fed the chat from the start.
    Fresh,
}

impl Back {
    /// Taking the chat back to before message `seq`: keep the turns that ended before it was sent.
    pub fn plan(kind: AgentKind, marks: &[TurnMark], seq: u64) -> Back {
        // A turn that never recorded its end (the daemon stopped during it) was over by the time
        // the next one was handed what it was shown: without that, one such turn would make
        // everything after it look newer than the target.
        let ended_before = |i: usize| marks[i].end.or_else(|| marks.get(i + 1).map(|n| n.upto)).is_some_and(|e| e < seq);
        let Some(cut) = (0..marks.len()).position(|i| !ended_before(i)) else { return Back::Keep };
        match kind {
            // Claude resumes at the last message of the last turn kept.
            AgentKind::Claude => match marks[..cut].iter().rposition(|t| t.point.is_some()) {
                Some(i) => Back::To { point: marks[i].point.clone().unwrap(), turns: i + 1, seen: marks[i].upto },
                None => Back::Fresh,
            },
            // Codex drops the first turn not kept and everything after it.
            AgentKind::Codex => match (&marks[cut].point, cut) {
                (Some(turn), 1..) => Back::To { point: turn.clone(), turns: cut, seen: marks[cut - 1].upto },
                _ => Back::Fresh,
            },
            // An ACP session can't be cut back: it starts over.
            AgentKind::Acp => Back::Fresh,
        }
    }
}

/// What the human set for one chat.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ChatSettings {
    /// Shown instead of 群聊 in the tree and the chat's header.
    #[serde(default)]
    pub name: String,
    /// Standing instructions for every agent in this chat.
    #[serde(default)]
    pub rules: String,
    /// An agent whose account has used this much (percent) of a usage window (5 hours, the week)
    /// sits out until the window resets; the others go on. None = no limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage_limit: Option<u8>,
    /// Instructions files and MCP servers turned on (true) or off (false) for this chat, over
    /// what its project has; absent = as the project has it (see `Overrides`).
    #[serde(default, skip_serializing_if = "Overrides::is_empty")]
    pub guides: Overrides,
    #[serde(default, skip_serializing_if = "Overrides::is_empty")]
    pub mcp: Overrides,
    #[serde(default, skip_serializing_if = "Overrides::is_empty")]
    pub skills: Overrides,
    /// The library's rules (not `rules`, the chat's own text above).
    #[serde(default, skip_serializing_if = "Overrides::is_empty")]
    pub rule_picks: Overrides,
}

/// What one agent changed of its chat's: instructions files, MCP servers, Skills, rules.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Uses {
    pub guides: Overrides,
    pub mcp: Overrides,
    pub skills: Overrides,
    pub rule_picks: Overrides,
}

/// A layer's changes to the one above it: on or off by name; what isn't named follows the layer
/// above. Project → chat → agent, the nearest wins.
pub type Overrides = std::collections::BTreeMap<String, bool>;

/// `base` (the top layer's list) with each layer's changes applied, nearest last. Keeps `base`'s
/// order; what a layer turns on comes after.
pub fn layered(base: &[String], layers: &[&Overrides]) -> Vec<String> {
    let mut out: Vec<String> = base.to_vec();
    for l in layers {
        for (name, on) in l.iter() {
            let has = out.contains(name);
            if *on && !has {
                out.push(name.clone());
            } else if !*on && has {
                out.retain(|x| x != name);
            }
        }
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TaskState {
    #[default]
    Todo,
    Doing,
    /// A project's worker handed in what came of it: the project agent looks it over (passes it,
    /// or sends it back saying why) before it is done.
    Review,
    Done,
    /// Its agent gave up on it, saying why (`error`). The plan stops until it is done after all
    /// or someone ignores it.
    Failed,
    /// Stopped until the human decides something (`wait` says what); the rest of the plan goes on.
    Waiting,
}

/// Who let a failed task go, and why.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Ignored {
    /// "you" or a member id.
    pub by: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub why: String,
}

/// What happened to a task: written by Recursion as it happens, not by the agents.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskEvent {
    pub at: u64,
    /// "you" or a member id.
    pub by: String,
    /// claim, done, fail, release, ignore, interrupted.
    pub what: String,
    /// The chat message it happened by (the agent's reply then), to show it in the chat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub msg: Option<String>,
}

/// A task of a plan (a todo list), in the plan's order. Tasks follow one another: a step starts
/// once the step before it is through. Next to each other with the same `group`, tasks are one
/// step and run alongside. A `detach`ed task (fire-and-forget) is never waited for: its step is
/// through without it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Task {
    pub id: String,
    /// Kept for references; the task is shown by its place (2, 2.1…).
    pub num: u64,
    pub text: String,
    /// Tasks next to each other with the same non-zero group are one step.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub group: u64,
    /// Fire-and-forget: the next step doesn't wait for it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub detach: bool,
    /// The card, in Markdown: what it is for, how to do it (`note`), what to look at, and what came
    /// of it (written when it's done).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub goal: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub refs: String,
    /// Knowledge items (ids) whoever does it is pointed to: a workflow step's data sources.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub knowledge: Vec<String>,
    /// A run's step: the files it is to make in the run's folder; and the files its agent said it
    /// made (task_done), wherever they are.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outputs: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    /// What the turns spent on it cost: its agents' turns while they held it, summed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spent: Option<TaskCost>,
    /// A run's step that may send it back: to which step (0 the first), at most how many times,
    /// and how many times it has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub back_to: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub back_max: Option<u32>,
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub backs: u32,
    /// What came of it in the rounds before the run was sent back (oldest first).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rounds: Vec<Round>,
    /// A run's step done by Recursion itself (no agent), what it prints kept as `var`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script: Option<crate::workflows::Script>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub var: String,
    /// A script's: the file what it printed is written to (also among its outputs).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub file: String,
    /// Where the run goes from here when something holds, and how often each went back so far.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub branches: Vec<crate::workflows::Branch>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hits: Vec<u32>,
    /// Not done: a branch went past it, or the run ended before it (why, for the human). It counts
    /// as through.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub skipped: String,
    /// Project mode: why it waits to be handed out though it could start (another task changes the
    /// same files, no room for a worker), for its card.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub queue: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub result: String,
    /// Why it failed (the last time).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub error: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ignored: Option<Ignored>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub log: Vec<TaskEvent>,
    #[serde(default)]
    pub state: TaskState,
    /// Who is on it while it's being done ("you" or a member id). An agent holds it until it
    /// finishes, lets go, or disconnects, so two agents never take the same item.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker: Option<String>,
    /// "you" or a member id.
    pub by: String,
    /// Who ticked it ("you" or a member id).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub done_by: Option<String>,
    /// A todo list's, put away in its 完成區 (at the end of the list): done, or not to be done.
    /// Nobody waits for it; it can be taken out again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub archived: bool,
    pub created: u64,
    /// Who is to do it, when the plan runs by itself: anyone free, a member, or (later) whoever
    /// holds a role in the chat.
    #[serde(default, skip_serializing_if = "Assign::is_anyone")]
    pub assign: Assign,
    /// Whether it goes to whoever did the step before, or to someone else (a review).
    #[serde(default, skip_serializing_if = "Rel::is_any")]
    pub rel: Rel,
    /// The step (0 the first) `rel` is about; None: the step before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rel_to: Option<usize>,
    /// How many times it was started: a check that fails, or a stop and redo, starts it again.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub attempts: u32,
    /// How many times it may be started again before it waits for the human (None: the default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retries: Option<u32>,
    /// While waiting: what for, for the human.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub wait: String,
    /// How to tell it is done, checked when its agent says it is (from its workflow).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<crate::workflows::Check>,
    /// Done by its agent, it waits for the human to pass it (or send it back) before the plan goes on.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub gate: bool,
    /// Minutes without a sign of life from its agent before it is reminded; as long again, and it
    /// waits for the human (agents/auto.rs). None: no limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_m: Option<u32>,
    /// A project's task card (agents/project.rs): its version, raised each time the project agent
    /// changes it; and the version a worker's result was made from (older: "done on an old card").
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub ver: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_ver: Option<u32>,
    /// How to tell it is done, and what not to do: the card's, apart from the goal.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub accept: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub forbid: String,
    /// The paths it changes: two tasks touching the same never run at once. Empty: the whole
    /// project (it runs alone).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub touches: Vec<String>,
    /// What the human is asked to decide, with its choices and, once chosen, the answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ask: Option<Ask>,
    /// The task's channel: what happened on it, in order (handed out, asked, answered, card
    /// changed, handed in, reviewed). The human reads it; nobody types into it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub channel: Vec<ChanMsg>,
    /// Its worker's own copy of the project (agents/worktree.rs), when the project is a repository.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<String>,
}

/// A question for the human on a project's task, answered by one of its choices.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Ask {
    pub q: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub why: String,
    pub options: Vec<String>,
    /// The main choice (shown filled), by its place in `options`.
    #[serde(default)]
    pub main: usize,
    /// "stall": Recursion asked (its worker stopped answering), and Recursion acts on the answer.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
    #[serde(default)]
    pub at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answered: Option<u64>,
    /// Who asked: the project agent (a member id), or "auto".
    #[serde(default)]
    pub by: String,
}

/// One entry of a task's channel.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ChanMsg {
    pub at: u64,
    /// "auto", "you", or a member id.
    pub by: String,
    /// dispatch, post, edit, result, pass, back, ask, answer, restart, stall, note.
    pub kind: String,
    pub text: String,
    /// The card's version then.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub ver: u32,
}

impl Task {
    /// The member it is assigned to by name, if any.
    pub fn assign_member(&self) -> Option<String> {
        match &self.assign {
            Assign::Member(m) => Some(m.clone()),
            _ => None,
        }
    }

    /// Says something on its channel.
    pub fn say(&mut self, by: &str, kind: &str, text: impl Into<String>) {
        let ver = self.ver;
        self.channel.push(ChanMsg { at: now_ms(), by: by.to_string(), kind: kind.to_string(), text: text.into(), ver });
        // A long-running task keeps its last entries: the start, and the latest.
        if self.channel.len() > 400 {
            self.channel.drain(20..120);
        }
    }
}

/// Who a task goes to when a plan runs by itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Assign {
    /// Any agent of the chat, picked by who is free (then quota, then context).
    #[default]
    Anyone,
    /// This member (by id).
    Member(String),
    /// Whoever holds this role in the chat. Kept for roles; until then it is read as anyone.
    Role(String),
    /// A workflow run's step: an agent on this model ("" the summary's; "codex:<m>" a Codex one).
    Agent(String),
}

impl Assign {
    fn is_anyone(&self) -> bool {
        *self == Assign::Anyone
    }
}

/// A task's tie to the step before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Rel {
    #[default]
    Any,
    /// Preferably whoever did the step before (its context already has the work).
    Same,
    /// Not whoever did the step before (a review).
    Other,
}

impl Rel {
    fn is_any(&self) -> bool {
        *self == Rel::Any
    }
}

fn is_zero_u32(n: &u32) -> bool {
    *n == 0
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// What kind of plan: a todo list (one task at a time, in order) or a workflow (steps, a step's
/// tasks alongside, fire-and-forget ones). Chosen when it's made; it doesn't change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PlanKind {
    #[default]
    Todo,
    Workflow,
}

/// A plan of a chat (named): its tasks in order.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Plan {
    pub id: String,
    /// Shown as #n, per chat.
    pub num: u64,
    pub name: String,
    #[serde(default)]
    pub items: Vec<Task>,
    #[serde(default)]
    pub next_item: u64,
    #[serde(default)]
    pub kind: PlanKind,
    #[serde(default)]
    pub next_group: u64,
    /// 1: a plan. 0: a list from before plans.
    #[serde(default)]
    pub v: u32,
    pub created: u64,
    /// Running by itself: Recursion hands its tasks out and wakes the agents (agents/auto.rs).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto: Option<Auto>,
    /// A run of a workflow (workflows.rs): which, which version, and the card it is for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<PlanFrom>,
    /// A run's variables (`{issue}` in its steps): given when it starts, or printed by its scripts.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub vars: std::collections::BTreeMap<String, String>,
    /// A branch ended the run before its last step: done or failed, why, at which step.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<Ended>,
    /// A swarm's plan: the member who laid it out and leads it (only it changes it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lead: Option<String>,
}

/// One swarm's leader: an agent of the chat the human cast `/Swarm` on, and the plans it laid out
/// since. Once they are all over (and it is quiet), it leads no more.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Lead {
    pub member: String,
    #[serde(default)]
    pub plans: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Ended {
    pub ok: bool,
    #[serde(default)]
    pub why: String,
    /// The step's place (2, 2.1).
    #[serde(default)]
    pub at_step: String,
    pub at: u64,
}

/// The workflow a plan is a run of.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlanFrom {
    pub workflow: String,
    pub version: u32,
    /// The card (a task of another plan) it is for: done when the run is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card: Option<CardRef>,
    /// How it started, for the human ("" by hand): a trigger's words, or 立刻跑一次.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub how: String,
    /// Its own folder for what its steps make (`<project>/.recursion/runs/<plan id>`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub dir: String,
    /// A debate's run: what it is about and who is in it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub debate: Option<DebateRun>,
    /// How many agents it may have at once (its own, added for it); None: RUN_AGENTS.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_agents: Option<u8>,
    /// Other chats its agents may read (their messages and recaps).
    #[serde(default, skip_serializing_if = "Sources::is_none")]
    pub sources: Sources,
    /// Its agents' permission mode, when the workflow (or this run) says one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<PermMode>,
    /// Its agents' account for each kind ("claude" / "codex" → account id).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub accounts: std::collections::BTreeMap<String, String>,
}

/// A run's agents start knowing nothing; these chats are what they may read: every chat, or the
/// ones picked (panel ids).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Sources {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub any: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub chats: Vec<String>,
}

impl Sources {
    pub fn is_none(&self) -> bool {
        !self.any && self.chats.is_empty()
    }
    pub fn allows(&self, panel: &str) -> bool {
        self.any || self.chats.iter().any(|c| c == panel)
    }
}

/// A run's agents at once, unless its workflow says.
pub const RUN_AGENTS: u8 = 3;

/// What the human gives a debate when it starts: the topic, who debates (member ids, in order),
/// who moderates (not one of them; it doesn't vote), and how many rounds (from the workflow).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct DebateRun {
    pub topic: String,
    pub debaters: Vec<String>,
    pub moderator: String,
    #[serde(default)]
    pub rounds: u8,
    /// The moderator was added for this debate (on the summary model): it leaves when the run is over.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub temp: bool,
    /// Debaters to add for it, a model each ("" the summary's, "codex:<m>"): they join with nothing
    /// of the chat and leave when it is over. Given instead of `debaters`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub picks: Vec<String>,
    /// The moderator's model, when one is added for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mod_pick: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CardRef {
    pub list: String,
    pub item: String,
}

/// A plan running by itself.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Auto {
    /// Paused (by the human, or because it stopped getting anywhere): nobody is woken.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub paused: bool,
    /// Why it is paused, or what it is waiting for, for the human.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub why: String,
    /// Wakes since a task last got done (or failed): three without, and it pauses.
    #[serde(default)]
    pub idle_wakes: u32,
    /// How many tasks were through when it last looked: more now is progress.
    #[serde(default)]
    pub done_seen: usize,
    /// The agent (its id) that paused it. Empty: the human or Recursion did (or a plan kept before
    /// this was kept, read so), and then only the human sets it going again.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub paused_by: String,
    /// Held by the human's switch for everything (Home's 自動化), not by anything of its own.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub held: bool,
    pub started: u64,
    /// Every reason said at its last look (one per task waiting): said again, they stay quiet.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub said: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PollStatus {
    #[default]
    Open,
    Closed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Vote {
    /// "you" or a member id.
    pub voter: String,
    pub option: usize,
    #[serde(default)]
    pub reason: String,
    pub ts: u64,
}

/// A question with fixed options. Who voted for what stays hidden from the agents until it closes,
/// so the later ones can't just follow the earlier ones.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Poll {
    pub id: String,
    /// Shown as #n, per chat.
    pub num: u64,
    pub question: String,
    /// Background for the question (optional).
    #[serde(default)]
    pub description: String,
    pub options: Vec<String>,
    /// Members asked to vote (everyone in the chat when it started).
    pub voters: Vec<String>,
    pub votes: Vec<Vote>,
    pub status: PollStatus,
    pub created: u64,
    #[serde(default)]
    pub closed: Option<u64>,
    /// The chat message that shows it.
    #[serde(default)]
    pub msg: String,
    /// The run's task (a debate's vote) that waits for it to close: done with its result then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<RunTag>,
    /// Taken off the 產出 list by the human (the chat still shows it).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub removed: bool,
}

pub const POLL_OPTIONS_MAX: usize = 8;

/// A, B, C… for option `i`.
pub fn option_letter(i: usize) -> char {
    (b'A' + i as u8) as char
}

impl Poll {
    /// "B", "2" or the option's own text (any case) → its index.
    pub fn parse_option(&self, s: &str) -> Option<usize> {
        let s = s.trim().trim_end_matches([')', '.', '）']).trim();
        let n = self.options.len();
        if s.chars().count() == 1 {
            let c = s.chars().next()?.to_ascii_uppercase();
            if c.is_ascii_uppercase() && ((c as u8 - b'A') as usize) < n {
                return Some((c as u8 - b'A') as usize);
            }
        }
        if let Ok(k) = s.parse::<usize>() {
            return (1..=n).contains(&k).then(|| k - 1);
        }
        self.options.iter().position(|o| o.trim().eq_ignore_ascii_case(s))
    }

    /// Records (or changes) a vote while the poll is open.
    pub fn vote(&mut self, voter: &str, option: usize, reason: &str, ts: u64) -> Result<(), String> {
        if self.status != PollStatus::Open {
            return Err(format!("Poll #{} is already closed.", self.num));
        }
        if option >= self.options.len() {
            return Err(format!("Poll #{} has no option {}.", self.num, option + 1));
        }
        self.votes.retain(|v| v.voter != voter);
        self.votes.push(Vote { voter: voter.to_string(), option, reason: reason.trim().to_string(), ts });
        Ok(())
    }

    /// Every agent asked who is still in the chat has voted.
    pub fn agents_done(&self, members: &[String]) -> bool {
        self.voters.iter().filter(|v| members.contains(v)).all(|v| self.votes.iter().any(|x| &x.voter == v))
    }

    pub fn close(&mut self, ts: u64) -> bool {
        if self.status == PollStatus::Closed {
            return false;
        }
        self.status = PollStatus::Closed;
        self.closed = Some(ts);
        true
    }

    /// The question and options as agents read them.
    pub fn ballot(&self) -> String {
        let opts: Vec<String> = self.options.iter().enumerate().map(|(i, o)| format!("{}) {o}", option_letter(i))).collect();
        let about = if self.description.trim().is_empty() { String::new() } else { format!(" ({})", self.description.trim().replace('\n', " ")) };
        format!("poll #{} (id `{}`): \"{}\"{about} — options: {}", self.num, self.id, self.question, opts.join("; "))
    }

    /// The result with who voted what and why; `name` turns a voter into "@alias" / "the human".
    pub fn result(&self, name: &dyn Fn(&str) -> String) -> String {
        let mut out = format!("Poll #{} \"{}\" — {} vote(s):", self.num, self.question, self.votes.len());
        for (i, o) in self.options.iter().enumerate() {
            let who: Vec<String> = self.votes.iter().filter(|v| v.option == i).map(|v| name(&v.voter)).collect();
            out.push_str(&format!("\n  {}) {o}: {}{}", option_letter(i), who.len(), if who.is_empty() { String::new() } else { format!(" ({})", who.join(", ")) }));
        }
        let reasons: Vec<String> = self.votes.iter().filter(|v| !v.reason.is_empty()).map(|v| format!("\n  {} chose {}: {}", name(&v.voter), option_letter(v.option), v.reason)).collect();
        if !reasons.is_empty() {
            out.push_str("\nReasons:");
            out.push_str(&reasons.concat());
        }
        out
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactKind {
    /// A document; `target` is its doc id.
    Doc,
    /// A web page the agent opened in its browser; `target` is the url.
    Page,
    /// A diagram (a document drawn from JSON); `target` is its doc id.
    Diagram,
    /// A file of the project an agent shared (file_share); `target` is its path.
    File,
}

/// One entry in a chat's 產出 list. Same kind and target = the same artifact, updated in place.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Artifact {
    pub id: String,
    pub kind: ArtifactKind,
    pub target: String,
    pub title: String,
    /// Member id of the agent that made it.
    pub by: String,
    pub created: u64,
    pub updated: u64,
    /// Taken off the 產出 list by the human (the chat still shows it).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub removed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FormerMember {
    pub alias: String,
    pub kind: AgentKind,
}

/// A recap chapter's messages, from a reference's item ("41-45").
fn chapter_span(item: &str) -> Option<(u64, u64)> {
    let (a, b) = item.split_once('-')?;
    Some((a.parse().ok()?, b.parse().ok()?))
}

impl Workspace {
    /// Tasks being done when the daemon stopped: back to be handed out again, their worker's
    /// process gone with it. Returns how many.
    pub fn release_interrupted(&mut self) -> usize {
        let mut n = 0;
        for t in self.todo_lists.iter_mut().flat_map(|l| l.items.iter_mut()) {
            // (A script step of a workflow's old run has no worker.)
            if t.state == TaskState::Doing && (t.worker.is_some() || t.script.is_some()) {
                t.state = TaskState::Todo;
                let by = t.worker.take().unwrap_or_default();
                t.log.push(TaskEvent { at: now_ms(), by, what: "interrupted".into(), msg: Some("Recursion restarted".into()) });
                n += 1;
            }
        }
        n
    }

    /// A reference as sent by the UI, checked against this chat and titled from it; None if
    /// the chat has no such thing.
    pub fn resolve_ref(&self, r: &OutputRef) -> Option<OutputRef> {
        // Checked against the project's documents before it gets here (`App::marked`).
        if r.rev.is_some() {
            return Some(r.clone());
        }
        let title = match r.kind {
            RefKind::Doc | RefKind::Diagram | RefKind::Page | RefKind::File => self.artifacts.iter().find(|a| a.id == r.id && !a.removed).map(|a| a.title.clone())?,
            RefKind::Poll => self.polls.iter().find(|p| p.id == r.id && !p.removed).map(|p| p.question.clone())?,
            RefKind::Thread => self.threads.iter().find(|t| t.id == r.id && !t.removed).map(|t| t.quote.clone())?,
            RefKind::Recap => {
                let x = self.recaps.iter().find(|x| x.id.to_string() == r.id && !x.deleted)?;
                match &r.item {
                    // One chapter of it, as "from-to": the title it was sent with, if the range is its.
                    Some(i) => {
                        let (a, b) = chapter_span(i)?;
                        (a >= x.from && b <= x.to && a <= b).then(|| r.title.clone())?
                    }
                    // Not summed up yet: its range.
                    None if x.title.is_empty() => format!("#{}–#{}", x.from, x.to),
                    None => x.title.clone(),
                }
            }
            RefKind::Knowledge => crate::knowledge::title_of(&r.id)?,
            // Made from the chat's recaps: there must be one.
            RefKind::Wiki => self.recaps.iter().any(|x| !x.deleted).then(|| r.title.clone())?,
            // Kept in the project's folder, not the chat: the name it was sent with.
            RefKind::Workflow => Some(r.title.clone()).filter(|t| !t.is_empty())?,
            RefKind::Todo => {
                let list = self.todo_lists.iter().find(|l| l.id == r.id)?;
                match &r.item {
                    Some(i) => list.items.iter().find(|t| &t.id == i).map(|t| t.text.clone())?,
                    None => list.name.clone(),
                }
            }
        };
        Some(OutputRef { title, ..r.clone() })
    }

    /// How a reference reads for the agents: what it is and how to look at it.
    pub fn ref_line(&self, r: &OutputRef) -> String {
        const EXCERPT: usize = 600;
        if let (Some(rev), Some(pic)) = (r.rev, &r.item) {
            let since = match r.now.filter(|n| *n != rev) {
                Some(n) => format!(" It has changed since: it is at edition {n} now, and the one drawn on is read with doc_read, id \"{}@{rev}\".", r.id),
                None => String::new(),
            };
            return format!("(the picture `{pic}` is the document \"{}\" (id `{}`), edition {rev}, as the human drew on it: look at their strokes, arrows and words there for what is meant where. The document itself: doc_read, id \"{}\".{since})", r.title, r.id, r.id);
        }
        let gone = || format!("(reference: {} \"{}\" — the human has since removed it; it is no longer available)", r.kind.word(), r.title);
        match r.kind {
            RefKind::Doc | RefKind::Diagram | RefKind::Page | RefKind::File => match self.artifacts.iter().find(|a| a.id == r.id && !a.removed) {
                Some(a) if r.kind == RefKind::Page => format!("(reference: web page \"{}\" {})", a.title, a.target),
                Some(a) if r.kind == RefKind::File => format!("(reference: file `{}` \"{}\" — read it yourself)", a.target, a.title),
                Some(a) => format!("(reference: {} `{}` \"{}\" — read it with doc_read, id \"{}\")", r.kind.word(), a.target, a.title, a.target),
                None => gone(),
            },
            RefKind::Recap => match self.recaps.iter().find(|x| x.id.to_string() == r.id && !x.deleted) {
                Some(x) if r.item.as_deref().and_then(chapter_span).is_some() => {
                    let (a, b) = r.item.as_deref().and_then(chapter_span).unwrap();
                    format!("(reference: chapter \"{}\" of recap {} \"{}\" — messages #{a}–#{b}, put away; read them with chat_read from {a} to {b})", r.title, x.id, x.title)
                }
                Some(x) => format!("(reference: recap {} \"{}\" — messages #{}–#{} put away; you were told what is known of it, and chat_read reads its messages)", x.id, x.title, x.from, x.to),
                None => gone(),
            },
            RefKind::Wiki => match &r.item {
                Some(c) => format!("(reference: the chapter \"{c}\" of this chat's Wiki — read it with wiki_read, chapter \"{c}\"; each decision gives its message to read with chat_read)"),
                None => "(reference: this chat's Wiki, its decisions by chapter — wiki_read lists the chapters and reads one; each decision gives its message to read with chat_read)".to_string(),
            },
            RefKind::Knowledge => match crate::knowledge::title_of(&r.id) {
                Some(title) => match r.id.strip_prefix("g:") {
                    Some(g) => format!("(reference: the knowledge group \"{g}\" — find what is in it with knowledge_search, read each with knowledge_read)"),
                    None => format!("(reference: knowledge \"{title}\" — read it with knowledge_read, id \"{}\")", r.id),
                },
                None => gone(),
            },
            // Kept in old messages; there are no workflows to read any more.
            RefKind::Workflow => format!("(reference: workflow \"{}\", which Recursion no longer keeps)", r.title),
            RefKind::Poll => match self.polls.iter().find(|p| p.id == r.id && !p.removed) {
                Some(p) => format!("(reference: poll #{} \"{}\" — read it with poll_read, poll \"#{}\")", p.num, p.question, p.num),
                None => gone(),
            },
            RefKind::Todo => match self.todo_lists.iter().find(|l| l.id == r.id) {
                Some(l) => match r.item.as_ref().map(|i| l.items.iter().find(|t| &t.id == i)) {
                    None => format!("(reference: plan #{} \"{}\" — read it with task_read, plan \"#{}\")", l.num, l.name, l.num),
                    Some(Some(t)) => format!(
                        "(reference: task {} \"{}\" of plan #{} \"{}\" — task_read, plan \"#{}\", shows it with its card)",
                        crate::agents::task_place(&l.items, &t.id).unwrap_or_default(),
                        t.text,
                        l.num,
                        l.name,
                        l.num
                    ),
                    Some(None) => gone(),
                },
                None => gone(),
            },
            // Threads have no tool: what it reached comes along.
            RefKind::Thread => match self.threads.iter().find(|t| t.id == r.id && !t.removed) {
                Some(t) => {
                    let last = t.messages.iter().rev().find(|m| m.from != "you" && m.from != "system").map(|m| m.text.chars().take(EXCERPT).collect::<String>());
                    let about = if t.whole { "a whole message".to_string() } else { format!("\"{}\"", t.quote.replace('\n', " ")) };
                    match last {
                        Some(l) => format!("(reference: side thread #{} about {about}; where it ended up: {})", t.num, l.replace('\n', " ")),
                        None => format!("(reference: side thread #{} about {about}; nothing said in it yet)", t.num),
                    }
                }
                None => gone(),
            },
        }
    }

    /// Member id → alias, for everyone who has been in the chat (current names win).
    pub fn names(&self) -> std::collections::HashMap<String, String> {
        let mut n: std::collections::HashMap<String, String> = self.former.iter().map(|(id, f)| (id.clone(), f.alias.clone())).collect();
        n.extend(self.members.iter().map(|m| (m.id.clone(), m.alias.clone())));
        n
    }

    /// Adds an artifact, or refreshes the one with the same kind and target. Returns it.
    pub fn record_artifact(&mut self, kind: ArtifactKind, target: &str, title: &str, by: &str, at: u64) -> Artifact {
        if let Some(a) = self.artifacts.iter_mut().find(|a| a.kind == kind && a.target == target) {
            if !title.is_empty() {
                a.title = title.to_string();
            }
            a.by = by.to_string();
            a.updated = at;
            // Made again: it's news again.
            a.removed = false;
            return a.clone();
        }
        let a = Artifact {
            id: crate::model::new_id(),
            kind,
            target: target.to_string(),
            title: title.to_string(),
            by: by.to_string(),
            created: at,
            updated: at,
            removed: false,
        };
        self.artifacts.push(a.clone());
        a
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ThreadStatus {
    /// The agent is answering.
    Replying,
    /// The agent answered; the human's turn.
    #[default]
    Waiting,
    /// Its conclusion was posted to the main chat.
    Brought,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Thread {
    pub id: String,
    /// Short number shown as #n, per chat.
    pub num: u64,
    /// The main-chat message it is about, and the part of it that was quoted.
    pub msg: String,
    pub quote: String,
    /// About the whole message rather than a selected part (`quote` is then the message itself).
    #[serde(default)]
    pub whole: bool,
    /// Member who answers (the author of `msg`).
    pub agent: String,
    /// The CLI conversation of the fork (Claude session id / Codex thread id), once it exists.
    #[serde(default)]
    pub fork: Option<String>,
    pub messages: Vec<ThreadMsg>,
    #[serde(default)]
    pub status: ThreadStatus,
    pub updated: u64,
    /// Taken off the 產出 list by the human (the chat still shows it).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub removed: bool,
    /// The reply being written: its words so far and the tools it used, as they come.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live: Option<ThreadLive>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ThreadLive {
    pub text: String,
    pub tools: Vec<ThreadTool>,
}

/// A tool an agent used in a thread reply (the main chat's tool message, in short).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ThreadTool {
    pub id: String,
    pub name: String,
    pub summary: String,
    #[serde(default)]
    pub detail: String,
    /// None while it runs.
    #[serde(default)]
    pub result: Option<String>,
    #[serde(default)]
    pub is_error: bool,
    pub ts: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ThreadMsg {
    /// "you", a member id, or "system" for errors.
    pub from: String,
    pub text: String,
    pub ts: u64,
    /// The tools the agent used for this reply.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<ThreadTool>,
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

pub fn dir() -> PathBuf {
    // Tests write theirs out of the way, never among the human's chats.
    if cfg!(test) {
        return std::env::temp_dir().join("recursiond-test-workspaces");
    }
    crate::home().join("workspaces")
}

fn one_or_many<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum OneOrMany {
        One(String),
        Many(Vec<String>),
    }
    Ok(match OneOrMany::deserialize(d)? {
        OneOrMany::One(s) => vec![s],
        OneOrMany::Many(v) => v,
    })
}

impl Workspace {
    /// One swarm leader for good, once: it leads the plans it laid out, until they are over.
    pub fn old_swarm(&mut self) {
        let Some(lead) = self.swarm.take() else { return };
        let mut plans = vec![];
        for l in self.todo_lists.iter_mut().filter(|l| l.from.is_none() && l.lead.is_none() && l.items.iter().any(|t| t.by == lead || t.ver > 0)) {
            l.lead = Some(lead.clone());
            plans.push(l.id.clone());
        }
        if self.leads.is_empty() && self.members.iter().any(|m| m.id == lead) {
            self.leads.push(Lead { member: lead, plans });
        }
    }

    pub fn path(panel: &str) -> std::path::PathBuf {
        dir().join(format!("{panel}.json"))
    }

    pub fn load(panel: &str) -> Self {
        let path = Self::path(panel);
        std::fs::read(&path)
            .ok()
            .and_then(|b| match serde_json::from_slice::<Workspace>(&b) {
                Ok(w) => Some(w),
                // Unreadable (a newer version wrote it, or a bug): kept aside before an empty chat
                // in its place is saved over it.
                Err(e) => {
                    let aside = path.with_extension(format!("json.unreadable-{}", now_ms()));
                    tracing::error!(panel, error = %e, kept = %aside.display(), "a chat's file can't be read");
                    let _ = std::fs::copy(&path, &aside);
                    None
                }
            })
            .map(|mut w| {
                crate::recaps::settle(panel, &mut w);
                w.settle_loaded();
                w
            })
            .unwrap_or_default()
    }

    /// What a chat read in from its file is made into: older files brought up to date, and nothing
    /// left running (its processes and their background work are gone after a load).
    fn settle_loaded(&mut self) {
        let w = self;
        // Project mode froze a project's other chats; a swarm freezes nothing.
        w.frozen = None;
        w.old_swarm();
        // Run lines kept the member they woke as `to` once: back where it belongs.
        for m in w.messages.iter_mut() {
            if let Body::Run { woke, .. } = &mut m.body {
                if woke.is_none() && m.to.len() == 1 {
                    *woke = m.to.pop();
                }
            }
        }
        // Older files had no seq: number messages in order.
        if w.messages.iter().any(|m| m.seq == 0) {
            for (i, m) in w.messages.iter_mut().enumerate() {
                m.seq = i as u64 + 1;
            }
            w.next_seq = w.messages.len() as u64;
        }
        // A check interrupted by shutdown is retried the next time the Wiki is sorted.
        for d in w.doubts.iter_mut().filter(|d| d.state == "checking") {
            d.state = "pending".into();
            d.error = None;
        }
        // Nothing is running right after a load: its processes, and their background work, are gone.
        w.members.iter_mut().for_each(|m| {
            m.status = MemberStatus::Idle;
            m.lose_bg_tasks();
        });
        // So nobody is on a task either: what was being done goes back to be handed out
        // again (as when an agent's process ends), or it would wait for a worker who isn't.
        w.release_interrupted();
        // From before replies were timed: its last message's time.
        for m in w.members.iter_mut().filter(|m| m.replied_at == 0) {
            m.replied_at = w.messages.iter().rev().find(|x| x.from == m.id && matches!(x.body, Body::Text { .. })).map_or(0, |x| x.ts);
        }
        crate::agents::master::settle(w);
        // The single list from before named lists.
        if !w.todos.is_empty() && w.todo_lists.is_empty() {
            let items = std::mem::take(&mut w.todos);
            w.next_list = 1;
            w.todo_lists.push(Plan { id: crate::model::new_id(), num: 1, name: tr!("todo.defaultList"), next_item: items.iter().map(|t| t.num).max().unwrap_or(0), items, kind: PlanKind::Todo, next_group: 0, v: 0, created: now_ms(), auto: None, from: None, vars: Default::default(), ended: None, lead: None });
        }
        for l in w.todo_lists.iter_mut() {
            // A list from before plans is a todo list (what was put away was done, and shows so).
            if l.v == 0 {
                l.kind = PlanKind::Todo;
                l.v = 1;
            }
            // No agent is connected yet: what they were on is free again.
            for t in l.items.iter_mut() {
                if t.state == TaskState::Doing && t.worker.as_deref() != Some("you") {
                    let by = t.worker.take().unwrap_or_default();
                    t.state = TaskState::Todo;
                    t.log.push(TaskEvent { at: now_ms(), by, what: "interrupted".into(), msg: None });
                }
            }
        }
        // A thread reply in flight died with the daemon.
        w.threads.iter_mut().filter(|t| t.status == ThreadStatus::Replying).for_each(|t| t.status = ThreadStatus::Waiting);
        w.threads.iter_mut().for_each(|t| t.live = None);
        // Threads saved before `whole` existed: a quote equal to its message meant the whole message.
        for t in w.threads.iter_mut().filter(|t| !t.whole) {
            let text = w.messages.iter().find(|m| m.id == t.msg).and_then(|m| if let Body::Text { text } = &m.body { Some(text) } else { None });
            t.whole = text.is_some_and(|x| x.chars().take(1200).collect::<String>() == t.quote);
        }
        w.messages.iter_mut().for_each(|m| {
            // Words still being written stopped with the daemon.
            m.cut |= m.streaming && matches!(m.body, Body::Text { .. });
            m.streaming = false;
            if let Body::Permission { state, .. } = &mut m.body {
                if *state == PermState::Pending {
                    *state = PermState::Denied;
                }
            }
            // A tool call still running died with the daemon (no agent is connected yet):
            // over, not running for good.
            if let Body::Tool { result: result @ None, ended: None, .. } = &mut m.body {
                *result = Some(tr!("tool.ended"));
            }
        });
    }

    pub fn save(&self, panel: &str) {
        if let Ok(b) = serde_json::to_vec(self) {
            let _ = Self::write(panel, &b);
        }
    }

    /// Its file written with these bytes (by way of a temporary one): whether it was.
    fn write(panel: &str, b: &[u8]) -> bool {
        let _ = std::fs::create_dir_all(dir());
        let path = dir().join(format!("{panel}.json"));
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, b).is_ok() && std::fs::rename(&tmp, &path).is_ok()
    }

    /// Saved, when reading it back in would give it as it is now (`unchanged_by_load`): then it may be
    /// let go of, and read in again when next wanted. Whether it was saved.
    pub fn save_to_let_go(&self, panel: &str) -> bool {
        self.unchanged_by_load().is_some_and(|b| Self::write(panel, &b))
    }

    /// Its file's bytes, when reading them back in would give it as it is now: nothing running in it
    /// (a load stops what was), no plan that runs by itself, no recap being written, no login card
    /// waiting.
    fn unchanged_by_load(&self) -> Option<Vec<u8>> {
        let waiting = self.messages.iter().any(|m| matches!(&m.body, Body::Relogin { resolved: false, .. }));
        if self.todo_lists.iter().any(|l| l.auto.is_some()) || !self.todos.is_empty() || !self.leads.is_empty() || self.recap_making.is_some() || self.frozen.is_some() || waiting {
            return None;
        }
        // Compared as values: maps write their keys in no set order.
        let now = serde_json::to_value(self).ok()?;
        let mut again = serde_json::from_value::<Workspace>(now.clone()).ok()?;
        again.settle_loaded();
        if serde_json::to_value(&again).ok()? != now {
            return None;
        }
        serde_json::to_vec(&now).ok()
    }

    pub fn delete(panel: &str) {
        let _ = std::fs::remove_file(dir().join(format!("{panel}.json")));
    }

    pub fn push(&mut self, mut m: Message) -> Message {
        self.next_seq += 1;
        m.seq = self.next_seq;
        // An answer begun in Parallel and finished after: that stretch reaches to here.
        if m.parallel && !self.mode.parallel {
            if let Some(p) = self.mode.past.last_mut() {
                p.1 = m.seq;
            }
        }
        self.messages.push(m.clone());
        m
    }

    pub fn member_mut(&mut self, id: &str) -> Option<&mut Member> {
        self.members.iter_mut().find(|m| m.id == id)
    }

    pub fn message_mut(&mut self, id: &str) -> Option<&mut Message> {
        self.messages.iter_mut().rev().find(|m| m.id == id)
    }
}

/// One-line summary of a tool call for the transcript, plus a fuller detail string.
/// Our own MCP tools, however the CLI spells them (`mcp__recursion__doc_write`, `recursion.doc_write`).
fn recursion_tool(name: &str) -> Option<&str> {
    name.strip_prefix("mcp__recursion__").or_else(|| name.strip_prefix("recursion."))
}

/// The tool name as shown in the chat.
pub fn display_tool_name(name: &str) -> String {
    match recursion_tool(name) {
        Some("doc_write") => tr!("tool.docWrite"),
        Some("diagram_write") => tr!("tool.diagramWrite"),
        Some("doc_read") => tr!("tool.docRead"),
        Some("doc_list") => tr!("tool.docList"),
        Some("chat_read") => tr!("tool.chatRead"),
        Some("wiki_read") => tr!("tool.wikiRead"),
        Some("memory_search") => tr!("tool.memorySearch"),
        Some("knowledge_search") => tr!("tool.knowledgeSearch"),
        Some("knowledge_read") => tr!("tool.knowledgeRead"),
        Some("knowledge_write") => tr!("tool.knowledgeWrite"),
        Some("knowledge_delete") => tr!("tool.knowledgeDelete"),
        Some("lesson_write") => tr!("tool.lessonWrite"),
        Some("spell_list") => tr!("tool.spellList"),
        Some("spell_write") => tr!("tool.spellWrite"),
        Some("spell_delete") => tr!("tool.spellDelete"),
        Some("browse_open") => tr!("tool.browseOpen"),
        Some("terminal_open") => tr!("tool.terminalOpen"),
        Some("file_open") => tr!("tool.fileOpen"),
        Some("browse_read") => tr!("tool.browseRead"),
        Some("browse_click") => tr!("tool.browseClick"),
        Some("browse_fill") => tr!("tool.browseFill"),
        Some("browse_screenshot") => tr!("tool.browseScreenshot"),
        Some("poll_vote") => tr!("tool.pollVote"),
        Some("poll_list") => tr!("tool.pollList"),
        Some("poll_read") => tr!("tool.pollRead"),
        Some("task_plans") | Some("task_read") => tr!("tool.taskRead"),
        Some("task_add") => tr!("tool.taskAdd"),
        Some("task_claim") => tr!("tool.taskClaim"),
        Some("task_write") => tr!("tool.taskWrite"),
        Some("task_done") => tr!("tool.taskDone"),
        Some("task_fail") => tr!("tool.taskFail"),
        Some("task_release") => tr!("tool.taskRelease"),
        Some("task_ignore") => tr!("tool.taskIgnore"),
        Some("task_remove") => tr!("tool.taskRemove"),
        Some("task_run") => tr!("tool.taskRun"),
        _ => name.to_string(),
    }
}

pub fn summarize_tool(name: &str, input: &serde_json::Value, cwd: &str) -> (String, String) {
    let s = |k: &str| input.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let rel = |p: String| {
        let prefix = format!("{}/", cwd.trim_end_matches('/'));
        p.strip_prefix(&prefix).map(|r| r.to_string()).unwrap_or(p)
    };
    let summary = match name {
        "Bash" => s("command"),
        "Read" | "Write" | "Edit" | "MultiEdit" | "NotebookEdit" => rel(s("file_path")),
        "Grep" => format!("{}{}", s("pattern"), if s("path").is_empty() { String::new() } else { format!(" in {}", rel(s("path"))) }),
        "Glob" => s("pattern"),
        "WebFetch" => s("url"),
        "WebSearch" => s("query"),
        "Task" | "Agent" => s("description"),
        "TodoWrite" => tr!("tool.todo"),
        _ if recursion_tool(name) == Some("diagram_write") => format!("「{}」{}", s("title"), if s("id").is_empty() { String::new() } else { tr!("tool.updatedSuffix") }),
        _ if recursion_tool(name) == Some("doc_write") => format!("「{}」{}", s("title"), if s("id").is_empty() { String::new() } else { tr!("tool.updatedSuffix") }),
        _ if recursion_tool(name) == Some("doc_read") => s("id"),
        // A lookup: what it looks for, then why, when the agent said.
        _ if matches!(recursion_tool(name), Some("knowledge_search" | "wiki_read" | "memory_search" | "chat_read")) => {
            let what = match recursion_tool(name) {
                Some("wiki_read") => [s("term"), s("chapter"), s("query")].into_iter().find(|x| !x.is_empty()).unwrap_or_default(),
                Some("chat_read") => {
                    let n = |k: &str| input.get(k).and_then(|v| v.as_u64());
                    let span = match (n("around"), n("from"), n("last")) {
                        (Some(a), _, _) => format!("#{a}"),
                        (_, Some(f), _) => format!("#{f}–{}", n("to").map(|t| t.to_string()).unwrap_or_default()),
                        (_, _, Some(l)) => format!("last {l}"),
                        _ => String::new(),
                    };
                    [span, s("who"), s("query")].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" ")
                }
                _ => s("query"),
            };
            match (what.is_empty(), s("why").trim().is_empty()) {
                (_, true) => what,
                (true, false) => s("why").trim().to_string(),
                (false, false) => format!("{what} — {}", s("why").trim()),
            }
        }
        _ if recursion_tool(name) == Some("file_share") => rel(s("path")),
        _ if recursion_tool(name) == Some("doc_list") => String::new(),
        _ if recursion_tool(name) == Some("browse_open") => s("url"),
        _ if recursion_tool(name) == Some("file_open") => input["files"].as_array().map(|a| a.iter().map(|f| format!("{}:{}", f["path"].as_str().unwrap_or(""), f["line"].as_u64().unwrap_or(1))).collect::<Vec<_>>().join(" ")).unwrap_or_default(),
        _ if recursion_tool(name) == Some("terminal_open") => input["command"].as_str().or(input["cwd"].as_str()).unwrap_or("").to_string(),
        _ if recursion_tool(name) == Some("browse_click") => format!("#{}", input.get("ref").map(|v| v.to_string()).unwrap_or_default()),
        _ if recursion_tool(name) == Some("browse_fill") => {
            format!("#{} ← {}", input.get("ref").map(|v| v.to_string()).unwrap_or_default(), s("value").chars().take(60).collect::<String>())
        }
        _ if recursion_tool(name).is_some_and(|t| t.starts_with("browse_")) => String::new(),
        _ if recursion_tool(name).is_some_and(|t| t.starts_with("task_")) => [s("plan"), s("task")].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" "),
        // What it voted shows on the poll card when the poll closes, not in the tool line before.
        _ if recursion_tool(name).is_some_and(|t| t.starts_with("poll_")) => input.get("poll").and_then(|v| v.as_str()).map(|p| if p.starts_with('#') { p.to_string() } else { String::new() }).unwrap_or_default(),
        _ => {
            let j = input.to_string();
            j.chars().take(120).collect()
        }
    };
    let detail = match name {
        "Task" | "Agent" => s("prompt"),
        "Bash" => {
            let d = s("description");
            if d.is_empty() { s("command") } else { format!("{}\n\n{}", d, s("command")) }
        }
        "Write" => s("content"),
        "Edit" => format!("- {}\n+ {}", s("old_string"), s("new_string")),
        _ if recursion_tool(name) == Some("doc_write") => s("html"),
        _ if recursion_tool(name) == Some("poll_vote") => String::new(),
        _ => serde_json::to_string_pretty(input).unwrap_or_default(),
    };
    let one_line: String = summary.lines().next().unwrap_or("").chars().take(200).collect();
    (one_line, detail.chars().take(8000).collect())
}

/// Text of a tool_result content (string or list of blocks).
pub fn tool_result_text(content: &serde_json::Value) -> String {
    match content {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Array(items) => items
            .iter()
            .filter_map(|b| b.get("text").and_then(|t| t.as_str()))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_lookup_shows_what_and_why() {
        let k = |v: serde_json::Value| super::summarize_tool("mcp__recursion__knowledge_search", &v, "/").0;
        assert_eq!(k(serde_json::json!({"query": "推送 push"})), "推送 push");
        assert_eq!(k(serde_json::json!({"query": "推送 push", "why": "要發版，先查有沒有被擋過"})), "推送 push — 要發版，先查有沒有被擋過");
        let w = super::summarize_tool("recursion.wiki_read", &serde_json::json!({"term": "咒語", "why": "改 Spells 前"}), "/").0;
        assert_eq!(w, "咒語 — 改 Spells 前");
        let c = super::summarize_tool("mcp__recursion__chat_read", &serde_json::json!({"around": 9290, "why": "找回話不見的那則"}), "/").0;
        assert_eq!(c, "#9290 — 找回話不見的那則");
    }

    #[test]
    fn layers_nearest_wins() {
        let base = vec!["github".to_string(), "linear".to_string()];
        let chat: Overrides = [("postgres".to_string(), true), ("linear".to_string(), false)].into();
        let agent: Overrides = [("linear".to_string(), true), ("github".to_string(), false)].into();
        assert_eq!(layered(&base, &[&chat]), vec!["github", "postgres"]);
        assert_eq!(layered(&base, &[&chat, &agent]), vec!["postgres", "linear"]);
        assert_eq!(layered(&base, &[&Overrides::new()]), base);
    }

    use super::*;

    #[test]
    fn our_tools_are_named_in_words_without_emoji() {
        for t in ["chat_read", "diagram_write", "knowledge_search", "browse_open", "terminal_open", "file_open", "poll_vote", "task_add"] {
            let n = display_tool_name(&format!("mcp__recursion__{t}"));
            assert!(!n.is_empty() && n.chars().all(|c| c.is_alphanumeric() || c.is_whitespace() || c.is_ascii_punctuation() || ('\u{3000}'..='\u{9fff}').contains(&c) || ('\u{ff00}'..='\u{ffef}').contains(&c)), "{t}: {n}");
        }
    }
    use serde_json::json;

    #[test]
    fn summarizes_common_tools() {
        let (s, _) = summarize_tool("Bash", &json!({"command": "ls -la\necho hi"}), "/p");
        assert_eq!(s, "ls -la");
        let (s, _) = summarize_tool("Edit", &json!({"file_path": "/p/src/a.rs", "old_string": "a", "new_string": "b"}), "/p");
        assert_eq!(s, "src/a.rs");
        let (s, _) = summarize_tool("Grep", &json!({"pattern": "foo", "path": "/p/src"}), "/p");
        assert_eq!(s, "foo in src");
    }

    #[test]
    fn tool_result_blocks() {
        assert_eq!(tool_result_text(&json!("x")), "x");
        assert_eq!(tool_result_text(&json!([{"type":"text","text":"a"},{"type":"text","text":"b"}])), "a\nb");
    }

    #[test]
    fn message_roundtrip_flattens_body() {
        let m = Message { id: "1".into(), ts: 1, from: "you".into(), seq: 1, to: vec![], streaming: false, turn: false, via: None, from_thread: None, reply_to: None, replies: vec![], files: vec![], refs: vec![], asks: vec![], spells: vec![], skill: None, sel: None, sels: vec![], translations: vec![], bilingual: vec![], usage: None, run: None, ask: None, about: None, going: false, bg_on: false, cut: false, parallel: false, after: Default::default(), tail: String::new(), body: Body::Text { text: "hi".into() } };
        let v = serde_json::to_value(&m).unwrap();
        assert_eq!(v["kind"], "text");
        assert_eq!(v["text"], "hi");
        let back: Message = serde_json::from_value(v).unwrap();
        assert!(matches!(back.body, Body::Text { .. }));
    }
}

/// Text with fenced and inline code removed, so `@names` inside code don't count as mentions.
fn strip_code(text: &str) -> String {
    let mut out = String::new();
    let mut in_fence = false;
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        let mut in_tick = false;
        for ch in line.chars() {
            if ch == '`' {
                in_tick = !in_tick;
            } else if !in_tick {
                out.push(ch);
            }
        }
        out.push('\n');
    }
    out
}

/// The quotes a human's message answers part by part: each `> ↩#12 …` line (the number of the
/// message quoted; the rest of the line is who or what it is) and the quoted lines under it.
pub fn quote_blocks(text: &str) -> Vec<(u64, String)> {
    let mut out = Vec::new();
    let mut lines = text.lines().peekable();
    let mut code = false;
    while let Some(line) = lines.next() {
        // A ``` block (a pasted log, say) quotes nothing.
        if line.trim_start().starts_with("```") {
            code = !code;
        }
        if code {
            continue;
        }
        let Some(num) = line.trim_start().strip_prefix('>').map(str::trim_start).and_then(|r| r.strip_prefix("↩#")) else { continue };
        let digits: String = num.chars().take_while(|c| c.is_ascii_digit()).collect();
        let Ok(seq) = digits.parse::<u64>() else { continue };
        let mut quote = Vec::new();
        while let Some(q) = lines.peek().and_then(|l| l.trim_start().strip_prefix('>')) {
            if q.trim_start().starts_with("↩#") {
                break;
            }
            quote.push(q.strip_prefix(' ').unwrap_or(q).to_string());
            lines.next();
        }
        out.push((seq, quote.join("\n").trim().to_string()));
    }
    out
}

/// The text without its quoted lines: an @name inside a quote is not the human calling them.
pub fn without_quotes(text: &str) -> String {
    text.lines().filter(|l| !l.trim_start().starts_with('>')).collect::<Vec<_>>().join("\n")
}

/// Member ids mentioned with @alias (case-insensitive). `@all` / `@全部` mean everyone.
pub fn mentions(text: &str, members: &[Member], exclude: Option<&str>) -> Vec<String> {
    let clean = strip_code(text);
    let mut found: Vec<String> = Vec::new();
    let chars: Vec<char> = clean.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '@' && (i == 0 || !chars[i - 1].is_alphanumeric()) {
            let mut j = i + 1;
            while j < chars.len() && (chars[j].is_alphanumeric() || chars[j] == '_' || chars[j] == '-' || chars[j] == '.') {
                j += 1;
            }
            let name: String = chars[i + 1..j].iter().collect::<String>().trim_end_matches('.').to_string();
            if name.eq_ignore_ascii_case("all") || name == "全部" || name == "所有人" {
                for m in members {
                    if Some(m.id.as_str()) != exclude && !found.contains(&m.id) {
                        found.push(m.id.clone());
                    }
                }
            } else if let Some(m) = members.iter().find(|m| m.alias.eq_ignore_ascii_case(&name)) {
                if Some(m.id.as_str()) != exclude && !found.contains(&m.id) {
                    found.push(m.id.clone());
                }
            }
            i = j;
        } else {
            i += 1;
        }
    }
    found
}

#[cfg(test)]
mod mention_tests {
    use super::*;

    fn m(id: &str, alias: &str) -> Member {
        Member { id: id.into(), kind: AgentKind::Claude, alias: alias.into(), model: None, running_model: None, copy: None, account: None, cli_session_id: None, cost_usd: 0.0, status: MemberStatus::Idle, usage: Default::default(), context_used: 0, context_window: 0, seen: 0, mode: PermMode::default(), effort: None, running_effort: None, prompt: String::new(), guides: Default::default(), mcp: Default::default(), skills: Default::default(), rule_picks: Default::default(), roles: vec![], waiting_for: None, replied: 0, replied_at: 0, status_at: 0, busy_at: 0, context_estimated: false, bg_tasks: Vec::new(), bg_lost: Vec::new(), muted: false, temp_run: None, temp_task: None }
    }

    #[test]
    fn finds_mentions_case_insensitive_and_skips_code() {
        let ms = vec![m("a", "claude"), m("b", "Opus")];
        assert_eq!(mentions("hey @Claude and @opus.", &ms, None), vec!["a", "b"]);
        assert_eq!(mentions("`@claude` and\n```\n@opus\n```\nno", &ms, None), Vec::<String>::new());
        assert_eq!(mentions("mail me at x@claude.com", &ms, None), Vec::<String>::new());
        assert_eq!(mentions("@all go", &ms, Some("a")), vec!["b"]);
        assert_eq!(mentions("@全部 開始", &ms, None), vec!["a", "b"]);
    }

    #[test]
    fn quote_blocks_are_read_in_order_and_their_names_are_not_mentions() {
        let text = "> ↩#12 @claude\n> 怎麼壓縮聊天\n> 第二行\n\n先做手動的。\n\n> ↩#30 文件「計畫」\n> 拖曳\n試過了\n> just a quote, @opus\n";
        assert_eq!(quote_blocks(text), vec![(12, "怎麼壓縮聊天\n第二行".to_string()), (30, "拖曳".to_string())]);
        assert_eq!(quote_blocks("> ↩#7\n\nwhole message"), vec![(7, String::new())]);
        assert_eq!(quote_blocks("no ↩#5 here\n> ↩#x"), vec![]);
        assert_eq!(quote_blocks("```\n> ↩#9 @claude\n> log line\n```\n> ↩#4\n> real"), vec![(4, "real".to_string())], "not in a code block");
        let ms = vec![m("a", "claude"), m("b", "Opus")];
        assert_eq!(mentions(&without_quotes(text), &ms, None), Vec::<String>::new());
        assert_eq!(mentions(&without_quotes("> ↩#12 @claude\n> hi\n@opus 你看"), &ms, None), vec!["b"]);
    }

    #[test]
    fn same_target_is_the_same_artifact() {
        let mut ws = Workspace::default();
        let a = ws.record_artifact(ArtifactKind::Page, "https://a.test/", "A", "m1", 1);
        let b = ws.record_artifact(ArtifactKind::Page, "https://a.test/", "", "m2", 2);
        assert_eq!(a.id, b.id);
        assert_eq!((b.title.as_str(), b.by.as_str(), b.created, b.updated), ("A", "m2", 1, 2), "keeps the title when none is given");
        ws.record_artifact(ArtifactKind::Doc, "https://a.test/", "doc", "m1", 3);
        assert_eq!(ws.artifacts.len(), 2, "a different kind is a different artifact");
    }
    #[test]
    fn polls_parse_options_and_hide_nothing_after_closing() {
        let mut p = Poll {
            id: "p".into(),
            num: 1,
            question: "Q".into(),
            description: String::new(),
            options: vec!["Ship it".into(), "Wait".into()],
            voters: vec!["a".into(), "b".into()],
            votes: vec![],
            status: PollStatus::Open,
            created: 0,
            closed: None,
            msg: String::new(),
            removed: false,
            task: None,
        };
        assert_eq!(p.parse_option("b"), Some(1));
        assert_eq!(p.parse_option("A)"), Some(0));
        assert_eq!(p.parse_option("2"), Some(1));
        assert_eq!(p.parse_option("ship it"), Some(0));
        assert_eq!(p.parse_option("C"), None);
        assert_eq!(p.parse_option("3"), None);
        p.vote("a", 0, "fast", 1).unwrap();
        p.vote("a", 1, "changed my mind", 2).unwrap();
        assert_eq!(p.votes.len(), 1, "a second vote replaces the first");
        assert!(!p.agents_done(&["a".into(), "b".into()]));
        assert!(p.agents_done(&["a".into()]), "agents who left don't hold it open");
        assert!(p.close(3) && !p.close(4));
        assert!(p.vote("b", 0, "", 5).is_err());
        let r = p.result(&|v| format!("@{v}"));
        assert!(r.contains("B) Wait: 1 (@a)") && r.contains("@a chose B: changed my mind"), "{r}");
    }
}

#[cfg(test)]
mod former_tests {
    use super::*;

    #[test]
    fn departed_members_keep_their_names() {
        let mut ws = Workspace::default();
        ws.members.push(Member { id: "a".into(), kind: AgentKind::Codex, alias: "codex".into(), model: None, running_model: None, copy: None, account: None, cli_session_id: None, cost_usd: 0.0, status: MemberStatus::Idle, usage: Default::default(), context_used: 0, context_window: 0, seen: 0, mode: PermMode::default(), effort: None, running_effort: None, prompt: String::new(), guides: Default::default(), mcp: Default::default(), skills: Default::default(), rule_picks: Default::default(), roles: vec![], waiting_for: None, replied: 0, replied_at: 0, status_at: 0, busy_at: 0, context_estimated: false, bg_tasks: Vec::new(), bg_lost: Vec::new(), muted: false, temp_run: None, temp_task: None });
        ws.former.insert("b".into(), FormerMember { alias: "claude".into(), kind: AgentKind::Claude });
        let n = ws.names();
        assert_eq!(n.get("a").map(String::as_str), Some("codex"));
        assert_eq!(n.get("b").map(String::as_str), Some("claude"));
    }
}

#[cfg(test)]
mod rewind_tests {
    use super::*;

    fn mark(upto: u64, end: Option<u64>, point: &str) -> TurnMark {
        TurnMark { upto, end, point: (!point.is_empty()).then(|| point.to_string()) }
    }

    #[test]
    fn claude_goes_back_to_the_last_turn_that_ended_before_the_target() {
        let marks = [mark(4, Some(6), "u1"), mark(8, Some(11), "u2"), mark(12, Some(14), "u3")];
        assert_eq!(Back::plan(AgentKind::Claude, &marks, 9), Back::To { point: "u1".into(), turns: 1, seen: 4 });
        assert_eq!(Back::plan(AgentKind::Claude, &marks, 12), Back::To { point: "u2".into(), turns: 2, seen: 8 });
        assert_eq!(Back::plan(AgentKind::Claude, &marks, 15), Back::Keep, "it has nothing from the target on");
        assert_eq!(Back::plan(AgentKind::Claude, &marks, 3), Back::Fresh);
    }

    #[test]
    fn a_turn_still_answering_when_the_target_came_is_dropped() {
        // Shown up to 8, but its answer ran past the target (10).
        let marks = [mark(4, Some(6), "u1"), mark(8, Some(12), "u2")];
        assert_eq!(Back::plan(AgentKind::Claude, &marks, 10), Back::To { point: "u1".into(), turns: 1, seen: 4 });
        let unfinished = [mark(4, Some(6), "u1"), mark(8, None, "")];
        assert_eq!(Back::plan(AgentKind::Claude, &unfinished, 20), Back::To { point: "u1".into(), turns: 1, seen: 4 });
    }

    #[test]
    fn a_turn_cut_short_by_a_restart_does_not_hide_the_turns_after_it() {
        // The daemon stopped during the second turn: no end. The turns after it still count.
        let marks = [mark(4, Some(6), "u1"), mark(8, None, "u2"), mark(12, Some(14), "u3"), mark(20, Some(22), "u4")];
        assert_eq!(Back::plan(AgentKind::Claude, &marks, 18), Back::To { point: "u3".into(), turns: 3, seen: 12 });
        assert_eq!(Back::plan(AgentKind::Claude, &marks, 10), Back::To { point: "u1".into(), turns: 1, seen: 4 });
    }

    #[test]
    fn claude_skips_turns_with_nothing_to_resume_at() {
        let marks = [mark(4, Some(6), "u1"), mark(7, Some(8), ""), mark(12, Some(14), "u3")];
        assert_eq!(Back::plan(AgentKind::Claude, &marks, 10), Back::To { point: "u1".into(), turns: 1, seen: 4 });
    }

    #[test]
    fn codex_drops_from_the_first_turn_not_kept() {
        let marks = [mark(4, Some(6), "t1"), mark(8, Some(11), "t2"), mark(12, Some(14), "t3")];
        assert_eq!(Back::plan(AgentKind::Codex, &marks, 9), Back::To { point: "t2".into(), turns: 1, seen: 4 });
        assert_eq!(Back::plan(AgentKind::Codex, &marks, 5), Back::Fresh, "no turn kept");
        assert_eq!(Back::plan(AgentKind::Codex, &marks, 15), Back::Keep);
    }

    #[test]
    fn an_agent_that_joined_after_the_target_starts_fresh() {
        let marks = [mark(12, Some(14), "u3")];
        assert_eq!(Back::plan(AgentKind::Claude, &marks, 10), Back::Fresh);
        assert_eq!(Back::plan(AgentKind::Claude, &[], 10), Back::Keep);
    }
}

#[cfg(test)]
mod ref_tests {
    use super::*;
    use serde_json::json;

    fn ws() -> Workspace {
        serde_json::from_value(json!({
            "members": [], "messages": [],
            "artifacts": [
                { "id": "a1", "kind": "doc", "target": "d9", "title": "BBU-4398 合併審查", "by": "m", "created": 1, "updated": 1 },
                { "id": "a2", "kind": "doc", "target": "d8", "title": "舊的", "by": "m", "created": 1, "updated": 1, "removed": true }
            ],
            "todo_lists": [{ "id": "l1", "num": 2, "name": "十題二分搜尋", "items": [{ "id": "i1", "num": 3, "text": "寫測試", "state": "todo", "by": "you", "created": 1 }], "next_item": 4, "created": 1 }]
        }))
        .unwrap()
    }

    fn r(kind: RefKind, id: &str, item: Option<&str>) -> OutputRef {
        OutputRef { kind, id: id.into(), item: item.map(Into::into), title: String::new(), rev: None, now: None }
    }

    #[test]
    fn only_this_chats_outputs_are_taken_and_titled_from_it() {
        let w = ws();
        assert_eq!(w.resolve_ref(&r(RefKind::Doc, "a1", None)).unwrap().title, "BBU-4398 合併審查");
        assert_eq!(w.resolve_ref(&r(RefKind::Todo, "l1", Some("i1"))).unwrap().title, "寫測試");
        assert!(w.resolve_ref(&r(RefKind::Doc, "elsewhere", None)).is_none());
        assert!(w.resolve_ref(&r(RefKind::Doc, "a2", None)).is_none(), "taken off the list");
    }

    #[test]
    fn of_a_document_drawn_on_agents_are_told_which_edition() {
        let w = ws();
        let m = OutputRef { title: "方案".into(), rev: Some(1), now: Some(1), ..r(RefKind::Doc, "d9", Some("/x/a.png")) };
        let line = w.ref_line(&w.resolve_ref(&m).unwrap());
        assert!(line.contains("`/x/a.png`") && line.contains("edition 1") && !line.contains("d9@1"), "{line}");
        let line = w.ref_line(&OutputRef { now: Some(3), ..m });
        assert!(line.contains("edition 3 now") && line.contains("\"d9@1\""), "{line}");
    }

    #[test]
    fn agents_are_told_what_it_is_and_how_to_read_it() {
        let w = ws();
        let line = w.ref_line(&w.resolve_ref(&r(RefKind::Doc, "a1", None)).unwrap());
        assert!(line.contains("`d9`") && line.contains("doc_read"), "{line}");
        let line = w.ref_line(&w.resolve_ref(&r(RefKind::Todo, "l1", Some("i1"))).unwrap());
        assert!(line.contains("task 1 ") && line.contains("plan #2"), "{line}");
        let gone = OutputRef { title: "舊的".into(), ..r(RefKind::Doc, "a2", None) };
        assert!(w.ref_line(&gone).contains("no longer available"));
    }
}

#[cfg(test)]
mod run_line_tests {
    use super::*;

    #[test]
    fn a_chat_with_a_run_line_reads_back_and_old_ones_too() {
        let line = r#"{"id":"a","ts":1,"from":"system","seq":1,"streaming":false,"kind":"run","plan":"p","text":"t","woke":"m1","brief":"b"}"#;
        let mut w = Workspace::default();
        w.messages.push(serde_json::from_str(line).unwrap());
        let back: Workspace = serde_json::from_slice(&serde_json::to_vec(&w).unwrap()).expect("a chat with a run line reads back");
        assert!(matches!(&back.messages[0].body, Body::Run { woke: Some(m), .. } if m == "m1"));
        // As 0.1.54's first builds wrote it: the woken member as `to`, which is the message's own.
        let old: Message = serde_json::from_str(&line.replace(r#""woke":"m1""#, r#""to":"m1""#)).expect("an old run line reads");
        assert_eq!(old.to, vec!["m1".to_string()]);
    }
}

/// A spell as cast on a message: its name and what it said.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SpellUse {
    pub name: String,
    pub prompt: String,
}

#[cfg(test)]
mod let_go_tests {
    use super::*;

    fn chat() -> Workspace {
        let mut ws = Workspace::default();
        let mut m: Member = serde_json::from_value(serde_json::json!({ "id": "a", "kind": "claude", "alias": "claude" })).unwrap();
        m.status = MemberStatus::Idle;
        ws.members.push(m);
        ws.push(serde_json::from_value(serde_json::json!({ "id": "m1", "from": "you", "ts": 1, "kind": "text", "text": "hi" })).unwrap());
        ws
    }

    #[test]
    fn a_chat_with_nothing_running_reads_back_as_it_is_so_it_may_be_let_go_of() {
        let mut ws = chat();
        ws.settle_loaded();
        assert!(ws.unchanged_by_load().is_some());
    }

    #[test]
    fn a_chat_with_an_agent_at_work_or_its_background_work_or_a_plan_is_kept() {
        let mut ws = chat();
        ws.settle_loaded();
        ws.members[0].status = MemberStatus::Thinking;
        assert!(ws.unchanged_by_load().is_none(), "a load would stop the agent's turn");

        let mut ws = chat();
        ws.settle_loaded();
        ws.members[0].bg_tasks.push(serde_json::from_value(serde_json::json!({ "id": "t1" })).unwrap());
        assert!(ws.unchanged_by_load().is_none(), "a load would lose its background work");

        let mut ws = chat();
        ws.settle_loaded();
        ws.todo_lists.push(serde_json::from_value(serde_json::json!({ "id": "p", "num": 1, "name": "x", "items": [], "created": 0, "v": 1 })).unwrap());
        assert!(ws.unchanged_by_load().is_some(), "a plan nobody runs goes with it");
        ws.todo_lists[0].auto = Some(serde_json::from_value(serde_json::json!({ "started": 0 })).unwrap());
        assert!(ws.unchanged_by_load().is_none(), "a plan that runs by itself is looked at in memory");
    }
}


