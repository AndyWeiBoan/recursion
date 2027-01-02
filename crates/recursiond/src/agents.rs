//! Agent processes and the workspace hub (transcripts + routing to agents).
//!
//! Claude is driven through `claude -p --input-format stream-json --output-format stream-json`
//! with `--permission-prompt-tool stdio`, so permission prompts arrive as `control_request`
//! messages on stdout and are answered with `control_response` on stdin.

use crate::i18n::tr;
use crate::workspace::{display_tool_name, mentions, now_ms, summarize_tool, tool_result_text, AgentKind, BgTask, Body, Member, MemberStatus, Message, PermMode, PermState, TurnUsage, Workspace};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::broadcast;

mod about;
mod chat;
mod ends;
pub mod fresh;
pub mod recap;
pub mod decide;
pub mod catalog;
mod doubt;
mod find;
mod rate;
mod acp;
mod codex;
mod info;
mod models;
mod polls;
mod rewind;
mod threads;
pub mod plans;
mod auto;
pub(crate) mod project;
mod worktree;
pub mod boxed;
mod holds;
pub mod master;
mod parallel;
mod translate;
mod tidy;
mod split;
mod steps;
mod stuck;
pub use auto::run_dir;
pub use plans::{place as task_place, tools as todo_tools, NewTask, TaskPatch};
pub use polls::tools as poll_tools;
pub use chat::tools as chat_tools;
pub use recap::tools as recap_tools;

pub use steps::tool as progress_tools;
pub use models::ModelOption;

/// PATH and binaries resolved from the user's login shell (GUI apps start with a bare PATH).
/// How often a chat is written at most while its agents work.
const SAVE_BUSY: std::time::Duration = std::time::Duration::from_secs(5);

#[derive(Clone, Debug, Default)]
pub struct AgentEnv {
    pub path: String,
    pub claude: Option<String>,
    pub codex: Option<String>,
}

impl AgentEnv {
    pub async fn detect() -> Self {
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
        let out = Command::new(&shell)
            .args(["-l", "-c", "printf '%s\\n' \"$PATH\"; printf 'claude=%s\\n' \"$(command -v claude)\"; printf 'codex=%s\\n' \"$(command -v codex)\""])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .await;
        let text = out.map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
        let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
        let mut path = lines.first().filter(|l| !l.starts_with("claude=") && !l.starts_with("codex=")).map(|s| s.to_string()).unwrap_or_else(|| std::env::var("PATH").unwrap_or_default());
        let find = |k: &str| lines.iter().find_map(|l| l.strip_prefix(k)).map(|s| s.trim().to_string()).filter(|s| s.starts_with('/'));
        let (mut claude, mut codex) = (find("claude="), find("codex="));
        // A login shell skips ~/.zshrc, which is where Claude's installer (and nvm and friends) put
        // their PATH line on macOS: look in the usual install folders too.
        for (bin, slot) in [("claude", &mut claude), ("codex", &mut codex)] {
            if slot.is_none() {
                if let Some(found) = Self::known_dirs().into_iter().map(|d| d.join(bin)).find(|p| p.is_file()) {
                    let dir = found.parent().unwrap().to_string_lossy().to_string();
                    if !path.split(':').any(|p| p == dir) {
                        path = format!("{dir}:{path}");
                    }
                    *slot = Some(found.to_string_lossy().to_string());
                }
            }
        }
        AgentEnv { path, claude, codex }
    }

    fn known_dirs() -> Vec<std::path::PathBuf> {
        let home = dirs::home_dir().unwrap_or_default();
        let mut v: Vec<std::path::PathBuf> = [".local/bin", ".claude/local", ".npm-global/bin", ".bun/bin", ".volta/bin", ".cargo/bin"].iter().map(|d| home.join(d)).collect();
        v.extend(["/opt/homebrew/bin", "/usr/local/bin"].map(std::path::PathBuf::from));
        v
    }
}

struct Proc {
    stdin: Arc<tokio::sync::Mutex<ChildStdin>>,
    child: Arc<tokio::sync::Mutex<Child>>,
    /// Bumped on every spawn so a dying old reader can't clobber a new process.
    generation: u64,
    /// JSON-RPC state when the agent is Codex (app-server).
    codex: Option<Arc<codex::Rpc>>,
    /// ACP state when the agent speaks the Agent Client Protocol.
    acp: Option<Arc<acp::Rpc>>,
    /// The session's MCP servers it was started with: when they change, it starts again.
    mcp: Vec<String>,
    /// The model, effort and mode it was started with: when the human changes them, it starts
    /// again before its next turn (its conversation resumes).
    spec: Spec,
    /// The Skills it was started with: the same.
    skills: Vec<String>,
    /// Started to only read files (its roles say so): the same.
    ro: bool,
    /// The folder it was started in: the project's, or its own copy of it (agents/parallel.rs).
    dir: String,
    /// What it was held to when it started (agents/holds.rs), and its part with the chat's master
    /// (`role_of`: its tools are listed by it): the same.
    hold: Option<boxed::Hold>,
    role: u8,
}

type Spec = (Option<String>, Option<String>, PermMode);

/// A chat's project as its agents see it: where it is, its prompt, the instructions files it ticked.
pub struct Project {
    /// Its id (the session's): whose recaps and Wiki.
    pub id: String,
    pub cwd: String,
    /// The human's home folder, for a Home chat that works in a folder of its own (`cwd`).
    pub home: Option<String>,
    pub prompt: String,
    pub picks: Vec<String>,
    pub skills: Vec<String>,
    pub rules: Vec<String>,
    pub limits: crate::model::ProjectLimits,
    /// The project's chats (panel ids), the project agent's among them.
    pub chats: Vec<String>,
}

impl Project {
    /// The folder its roles and workflows are kept by: the project's; for a Home chat the home
    /// folder, whose are the shared ones, wherever the chat itself works.
    pub fn store(&self) -> &str {
        self.home.as_deref().unwrap_or(&self.cwd)
    }
}

fn spec(m: &Member) -> Spec {
    (m.model.clone(), m.effort.clone(), m.mode)
}

struct PendingPerm {
    panel: String,
    member: String,
    msg_id: String,
    input: Value,
    suggestions: Value,
    /// Codex: JSON-RPC id of the server request to answer.
    codex_request: Option<Value>,
    /// ACP: the options the agent offered (`session/request_permission`); the answer picks one.
    acp_options: Option<Value>,
}

/// How many of a chat's latest messages the UI is sent with it (the rest when wanted).
const SNAPSHOT_MESSAGES: usize = 200;
/// A slice asked for to show one message starts this many before it.
const SLICE_BEFORE: usize = 20;
/// Cap the initial conversation separately from later batches of unread messages.
const JOIN_MSGS: usize = 20;
const HISTORY_MSGS: usize = 60;
const HISTORY_CHARS: usize = 30_000;
fn trim_history(batch: &mut Vec<String>, joining: bool) -> (usize, Option<u64>, Option<u64>) {
    let limit = if joining { JOIN_MSGS } else { HISTORY_MSGS };
    let mut omitted = 0;
    // Which numbers were left out: the agent can read them with chat_read.
    let num = |l: &str| l.strip_prefix("[#").and_then(|r| r.split(|c: char| !c.is_ascii_digit()).next()).and_then(|n| n.parse::<u64>().ok());
    let (mut first_out, mut last_out) = (None, None);
    while batch.len() > limit || (batch.len() > 1 && batch.iter().map(|l| l.len()).sum::<usize>() > HISTORY_CHARS) {
        let gone = batch.remove(0);
        first_out = first_out.or_else(|| num(&gone));
        last_out = num(&gone).or(last_out);
        omitted += 1;
    }
    (omitted, first_out, last_out)
}

// Only the current request supplies pixels on entry. Older images remain accessible by path.
fn entry_request(unseen: &[&Message], member: &str) -> Option<u64> {
    unseen.iter().rev().find(|x| x.from == "you" && matches!(x.body, Body::Text { .. })
        && (x.to.is_empty() || x.to.iter().any(|id| id == member))).map(|x| x.seq)
}

/// Consecutive human messages form one round while the human keeps typing: a message waits
/// until they haven't typed for this long (`Hub::typing`), and goes at once when they aren't.
const MERGE_WINDOW_MS: u64 = 1500;
/// What arrives together (a reply and the round it wakes) still goes as one.
const MERGE_GRACE_MS: u64 = 150;

/// Per-workspace round state (not persisted).
///
/// Each agent is a lock, held while it answers. A human message needs the locks of the agents it
/// is for (everyone's when it names nobody) and goes out once it has all of them; until then it
/// waits in `queue`, and no later message that needs one of the same agents passes it. So agents
/// that are free answer right away, and each agent gets the human's messages in the order sent.
#[derive(Default)]
struct Runtime {
    /// The writer of the recap being made, to stop it on cancel (see recap.rs).
    recap_task: Option<tokio::task::AbortHandle>,
    /// Files each member edited in its turn so far, as they were before its first edit of them
    /// (None: not there yet), for the turn's changes card (changes.rs).
    edits: HashMap<String, std::collections::BTreeMap<String, Option<String>>>,
    /// member → the project's worktrees as its turn in progress found them, for what its commands
    /// change (work.rs); those handed a turn at about the same time share one.
    shots: HashMap<String, (u64, Arc<std::sync::OnceLock<crate::work::Shot>>)>,
    /// Members answering now: the locks taken.
    busy: HashSet<String>,
    /// Human messages not delivered yet, oldest first.
    queue: Vec<Batch>,
    /// Messages `release` just let go, for `pump` to bring to the end of the chat (see `arrive`).
    released: Vec<String>,
    /// Bumped on every human message; the merge window only closes if still current.
    send_gen: u64,
    /// When the human last typed in this chat's box (ms): a message waits while they still do.
    typing_at: u64,
    /// member → messages left out of its last delivery because their author was mid-answer;
    /// they go with its next one.
    held: HashMap<String, HashSet<u64>>,
    /// Members that must be re-delivered when their in-flight turn ends (round started while busy).
    pending: HashSet<String>,
    /// Members whose turn in progress only Recursion's own lines started (a swarm's wakes): a
    /// human message for one of them interrupts it, and what it was on comes back after.
    bg: HashSet<String>,
    /// Project folder of this workspace (set on every human message).
    cwd: String,
    roster_version: u64,
    roster_seen: HashMap<String, u64>,
    /// member → id of the first message of its turn in progress.
    turn_first: HashMap<String, String>,
    /// The run task a member's turn is on: what it says after task_done, in the same turn, is
    /// that task's too (its speech, said after it marked the task done).
    turn_run: HashMap<String, crate::workspace::RunTag>,
    /// member → what it was asked by the master in its turn in progress (agents/master.rs), and the
    /// one its words are kept with when nothing else woke it.
    turn_asks: HashMap<String, Vec<String>>,
    turn_ask: HashMap<String, String>,
    /// member → an answer it has been handed on paper only: it is woken once all it asked are in.
    answers_held: HashMap<String, (String, u64)>,
    /// member → its list of an earlier turn, which its turn in progress goes on with.
    turn_list: HashMap<String, String>,
    /// member → its lists that wait for what it left running (agents/steps.rs), what it started
    /// since its last turn ended, and what ended since: a list of its, and whether anything else.
    bg_lists: HashMap<String, Vec<steps::Waits>>,
    bg_new: HashMap<String, HashSet<String>>,
    bg_over: HashMap<String, (Option<String>, bool)>,
    /// The lists an agent was reminded of (once each), and whose turn in progress is only that.
    list_told: HashSet<String>,
    reminding: HashSet<String>,
    /// Who stopped, and was told of (agents/stuck.rs).
    stuck: stuck::Told,
    /// Who was told it is the chat's master.
    master_told: HashSet<String>,
    /// member → what its turn in progress may write, in a chat with a master (agents/holds.rs),
    /// and what it was last told of that.
    writes: HashMap<String, boxed::Hold>,
    hold_told: HashMap<String, boxed::Hold>,
    /// member → the files it asked for, or was given, while at what the master asked: it goes on
    /// in another turn (`more`: once this one ends; `asking`: once the master says).
    more: HashMap<String, master::More>,
    asking: HashMap<String, master::More>,
    /// What was asked → how many times its agent asked for more files.
    asked_more: HashMap<String, usize>,
    #[cfg(test)]
    held_in_test: bool,
    /// As on a system with no sandbox.
    #[cfg(test)]
    nowall_in_test: bool,
    /// member → when its turn in progress was handed to it (ms), and the `seq` of the human
    /// message it had last been given then.
    turn_start: HashMap<String, (u64, Option<u64>)>,
    /// Members told to stop in the turn they are in.
    stopped: HashSet<String>,
    /// Turns on their way to an agent or being wound up; the look for what no turn keeps, on or
    /// not, and since when each idle agent kept something; the process each one's turn was handed
    /// to (agents/ends.rs).
    transit: HashMap<String, ends::Way>,
    looking: bool,
    loose_since: HashMap<String, u64>,
    turn_gen: HashMap<String, u64>,
    /// How many rounds each agent was let go with: more than when it was looked at, and what it has
    /// is a new round's.
    handed: HashMap<String, u64>,
    /// member → its to-do list's message in the turn in progress (updated in place).
    turn_todo: HashMap<String, String>,
    /// member → its thinking card in the turn in progress, and when the card was last sent to
    /// the UI (ms: a stretch's words come a few at a time, the card goes out at most every
    /// THINK_EVERY).
    turn_think: HashMap<String, (String, u64)>,
    /// member → when the stretch it is thinking began, while its turn has no thinking card yet.
    think_wait: HashMap<(String, String), u64>,
    /// Bumped when the chat's rules change; each member gets them again once (see `deliver`).
    rules_version: u64,
    rules_seen: HashMap<String, u64>,
    /// What each member's CLI said it has when it last started (see info.rs).
    cli_info: HashMap<String, Value>,
    /// What each member was last told about the project (see `project_lookup`).
    project_seen: HashMap<String, String>,
    /// The memory index each member was last given (`memory_index`): again only when it changed.
    index_seen: HashMap<String, String>,
    /// Up to which message each member's own turns were looked at for a fail-then-fix (see `slipped`).
    slips_checked: HashMap<String, u64>,
    /// Members sitting out for the chat's usage limit (told once each time).
    limited: HashSet<String>,
    /// Those that compacted for a plan that waited for them (auto.rs), and at which turn of theirs.
    made_room: HashMap<String, u64>,
    /// Each member's own rules as it was last told them.
    agent_seen: HashMap<String, String>,
    /// What each agent was last told its roles carry (roles.rs `standing`).
    roles_seen: HashMap<String, String>,
    /// The todo list as each member last read it; it gets the list again when it changed.
    todos_seen: HashMap<String, String>,
    /// Members compacting their conversation → the chat's folder, to deliver what waited meanwhile.
    compacting: HashMap<String, String>,
    /// Of those, the ones whose process is still to start: whether they were stopped meanwhile.
    compact_starts: HashMap<String, bool>,
    /// Of those, the ones whose summary is being written (agents/fresh.rs): dropped, the writer stops.
    fresh_stops: HashMap<String, tokio::sync::oneshot::Sender<()>>,
    /// Those whose summary failed: not tried again by itself.
    fresh_failed: HashSet<String>,
    #[cfg(test)]
    fresh_in_test: bool,
    /// Compacting members a round skipped: they get their own round once the compact is done.
    missed: HashSet<String>,
    /// member → whether its turn (the one in progress, or its last) is a Parallel one, as what it
    /// answers was said in (agents/parallel.rs).
    turn_parallel: HashMap<String, bool>,
    /// member → its own copy of the project, when its turn works there.
    copies: HashMap<String, String>,
    /// A rewind is under way (see `rewind`).
    rewinding: bool,
    /// member → how many turns it has been handed: an interrupt's watchdog kills only the turn
    /// it interrupted, not the next one that may already be under way.
    turns_started: HashMap<String, u64>,
    /// Members whose stuck turn was sent again once: stuck again, it is left to the human.
    stall_retried: HashSet<String>,
}

impl Runtime {
    /// A member left: nothing waiting is for it any more. A batch only for it goes; it is out
    /// of every other batch's and round's lists.
    fn forget(&mut self, member: &str) {
        self.pending.remove(member);
        self.held.remove(member);
        self.busy.remove(member);
        self.writes.remove(member);
        self.hold_told.remove(member);
        self.more.remove(member);
        self.asking.remove(member);
        self.missed.remove(member);
        self.compacting.remove(member);
        self.compact_starts.remove(member);
        self.fresh_stops.remove(member);
        self.fresh_failed.remove(member);
        self.answers_held.remove(member);
        self.turn_list.remove(member);
        self.bg_lists.remove(member);
        self.bg_new.remove(member);
        self.bg_over.remove(member);
        self.reminding.remove(member);
        self.turn_ask.remove(member);
        self.turn_asks.remove(member);
        self.master_told.remove(member);
        for b in self.queue.iter_mut() {
            if let Some(to) = b.to.as_mut() {
                to.remove(member);
            }
        }
        self.queue.retain(|b| b.to.as_ref().is_none_or(|t| !t.is_empty()));
    }

    /// Whether a round is on its way to this member: one waiting in the queue for it, or one
    /// that waits for its turn to end.
    fn round_for(&self, member: &str) -> bool {
        self.pending.contains(member) || self.queue.iter().any(|b| b.to.as_ref().is_some_and(|t| t.contains(member)))
    }

    /// Take the locks of every waiting batch whose agents are all free and that no earlier
    /// waiting batch needs one of. Returns the agents to deliver to.
    #[cfg(test)]
    fn release(&mut self, members: &[String]) -> Vec<String> {
        self.release_on(members, &holds::Terms::default())
    }

    fn release_on(&mut self, members: &[String], terms: &holds::Terms) -> Vec<String> {
        // Locks held by answers, or wanted by a batch still waiting ahead.
        let mut taken = self.busy.clone();
        let mut go = vec![];
        let mut i = 0;
        // What those waiting ahead for files are to get.
        let mut before: Vec<boxed::Hold> = vec![];
        while i < self.queue.len() && !self.queue[i].open {
            let mut needs = self.queue[i].needs(members);
            if needs.iter().any(|m| taken.contains(m)) {
                before.extend(self.queue[i].hold.clone());
                taken.extend(needs);
                i += 1;
                continue;
            }
            if terms.on {
                // The master first: said to all, the files are its.
                needs.sort_by_key(|m| *m != terms.master);
                let task = self.queue[i].msgs.iter().any(|(id, _)| terms.tasks.contains(id));
                let wants = self.queue[i].hold.clone();
                let had = self.writes.clone();
                let mut all = true;
                for m in needs.iter().filter(|m| !terms.apart.contains(*m) && !self.compacting.contains_key(*m)) {
                    match self.hold_for(terms, m, wants.as_ref(), task, &before) {
                        Some(h) => drop(self.writes.insert(m.clone(), h)),
                        None => all = false,
                    }
                }
                if !all {
                    self.writes = had;
                    match wants {
                        // Only its files are missing: what else is said to its agent goes first.
                        Some(h) => before.push(h),
                        None => taken.extend(needs),
                    }
                    i += 1;
                    continue;
                }
            }
            let b = self.queue.remove(i);
            for m in &needs {
                self.turn_parallel.insert(m.clone(), b.parallel);
            }
            self.let_go(b);
            // A compacting agent doesn't hold anyone up; it catches up after.
            let (compacting, needs): (Vec<String>, Vec<String>) = needs.into_iter().partition(|m| self.compacting.contains_key(m));
            self.missed.extend(compacting);
            taken.extend(needs.iter().cloned());
            self.busy.extend(needs.iter().cloned());
            go.extend(needs);
        }
        go
    }

    /// Everything waiting becomes one batch, and the agents it needs drop their locks for it.
    /// Returns those agents.
    fn force(&mut self, members: &[String]) -> Vec<String> {
        // Those said in Normal together; in Parallel each agent's own. One's messages of both
        // kinds stay apart, in the order they were said.
        let mut all: Vec<Batch> = vec![];
        for mut b in self.queue.drain(..) {
            b.open = false;
            // What waits for files goes by itself, when it has them.
            if b.hold.is_some() {
                all.push(b);
                continue;
            }
            match all.iter_mut().rev().filter(|x| x.hold.is_none()).find(|x| !b.parallel || x.needs(members).iter().any(|m| b.needs(members).contains(m))) {
                Some(x) if x.parallel == b.parallel && (!b.parallel || x.to == b.to) => {
                    x.given.extend(b.given);
                    x.add(b.to, b.msgs);
                }
                _ => all.push(b),
            }
        }
        let mut needs: Vec<String> = vec![];
        for m in all.iter().flat_map(|b| b.needs(members)) {
            if !needs.contains(&m) {
                needs.push(m);
            }
        }
        for m in &needs {
            self.busy.remove(m);
            self.writes.remove(m);
        }
        self.queue = all;
        self.send_gen += 1;
        needs
    }

    /// The batches that wait, each with its message ids and the agents it waits for.
    fn waiting(&self, members: &[String]) -> Vec<Value> {
        let mut taken = self.busy.clone();
        let mut out: Vec<(Vec<String>, Vec<String>)> = vec![];
        for b in &self.queue {
            let needs = b.needs(members);
            let on: Vec<String> = needs.iter().filter(|m| taken.contains(*m)).cloned().collect();
            // One that some agent has already isn't waiting any more, for the chat as a whole.
            let msgs: Vec<String> = b.msgs.iter().map(|(id, _)| id).filter(|id| !b.given.contains(*id)).cloned().collect();
            if !on.is_empty() && !msgs.is_empty() {
                // Said to all in Parallel: one message, a batch for each agent.
                match out.iter_mut().find(|(m, _)| b.parallel && *m == msgs) {
                    Some((_, o)) => o.extend(on),
                    None => out.push((msgs, on)),
                }
            }
            taken.extend(needs);
        }
        out.into_iter().map(|(msgs, on)| json!({ "msgs": msgs, "on": on })).collect()
    }
}

/// Human messages sent within the merge window of each other: they go out together.
struct Batch {
    /// The members they are for; None = everyone.
    to: Option<HashSet<String>>,
    /// (id, seq) of each message; none when it only catches an agent up.
    msgs: Vec<(String, u64)>,
    /// Still inside the merge window, taking more messages.
    open: bool,
    /// Said in Parallel: for one agent alone (what is said to all is a batch for each).
    parallel: bool,
    /// Those of `msgs` another agent was given already: they keep their number.
    given: HashSet<String>,
    /// The files its agent is to have, all of them, before it goes out (agents/holds.rs), and
    /// what the master asked that it is for.
    hold: Option<boxed::Hold>,
    ask: Option<String>,
}

impl Batch {
    /// The locks it needs, among the members there are now.
    fn needs(&self, members: &[String]) -> Vec<String> {
        members.iter().filter(|m| self.to.as_ref().is_none_or(|t| t.contains(*m))).cloned().collect()
    }

    fn add(&mut self, to: Option<HashSet<String>>, msgs: impl IntoIterator<Item = (String, u64)>) {
        self.to = match (self.to.take(), to) {
            (Some(mut a), Some(b)) => {
                a.extend(b);
                Some(a)
            }
            _ => None,
        };
        self.msgs.extend(msgs);
    }
}

pub struct Hub {
    runtime: Mutex<HashMap<String, Runtime>>,
    workspaces: Mutex<HashMap<String, Workspace>>,
    /// When each chat in `workspaces` was last wanted: one not wanted for a while is let go of.
    used: Mutex<HashMap<String, std::time::Instant>>,
    /// The plans of the chats let go of, so Home's 任務 still lists them (`all_plans`).
    pub(crate) let_go_plans: Mutex<HashMap<String, Vec<crate::workspace::Plan>>>,
    procs: Mutex<HashMap<(String, String), Proc>>,
    perms: Mutex<HashMap<String, PendingPerm>>,
    dirty: Mutex<HashSet<String>>,
    /// Of those, the ones to save without waiting for their agents (see `flush_due`).
    pressing: Mutex<HashSet<String>>,
    /// When each chat was last written.
    saved: Mutex<HashMap<String, std::time::Instant>>,
    pub save_notify: tokio::sync::Notify,
    pub tx: broadcast::Sender<String>,
    /// The CLIs found and when we looked.
    env: tokio::sync::RwLock<Option<(AgentEnv, std::time::Instant)>>,
    /// Model lists per CLI, cached for a while (asking spawns the CLI).
    models: tokio::sync::Mutex<HashMap<&'static str, (std::time::Instant, Vec<ModelOption>)>>,
    generation: std::sync::atomic::AtomicU64,
    /// (panel, member) → when its Claude last said anything (ms), any line: a turn handed over
    /// that hears nothing back is stuck (`watch_stall`).
    heard: Mutex<HashMap<(String, String), u64>>,
    /// Daemon port, for the MCP URL handed to agents.
    port: std::sync::atomic::AtomicU16,
    /// MCP key → (panel, member): each agent gets its own URL, so tool calls know who is calling.
    mcp: Mutex<HashMap<String, (String, String)>>,
    pub accounts: crate::accounts::Accounts,
    /// The last token that passed its test, with the limits seen: only that one is saved.
    token_tested: Mutex<Option<(String, crate::claude_token::Limits)>>,
    /// An account's token was changed when this many agents had been started: those run on the old.
    token_changed: Mutex<HashMap<String, u64>>,
    pub mcps: crate::mcp::Mcps,
    /// A chat's session → the MCP servers it turned on (set by the app, which has the sessions).
    mcp_lookup: std::sync::OnceLock<Box<dyn Fn(&str) -> Vec<String> + Send + Sync>>,
    /// A chat → what its agents are told about its project (guides.rs `brief`), set by the app.
    project_lookup: std::sync::OnceLock<Box<dyn Fn(&str) -> Option<Project> + Send + Sync>>,
    /// Chats whose running plans should be looked at (agents/auto.rs), and the bell for it.
    kicked: Mutex<HashSet<String>>,
    kick_notify: tokio::sync::Notify,
    /// When each member (`panel/member`) last did something: a task's time limit counts from it.
    active: Mutex<HashMap<String, u64>>,
    /// The human's switch for every plan running by itself: off, nobody new is woken.
    pub auto_off: std::sync::atomic::AtomicBool,
    /// When running plans stop waking an agent (model.rs AutoLimits), as the human set it.
    pub auto_limits: Mutex<crate::model::AutoLimits>,
}

fn mid() -> String {
    crate::model::new_id()
}

/// What of a selection goes with a message: all of it when short; else its first lines and its
/// last, the count of those left out between.
pub fn excerpt(text: &str) -> String {
    const HEAD: usize = 6;
    const TAIL: usize = 2;
    let lines: Vec<&str> = text.lines().collect();
    let cut = |l: &&str| l.chars().take(200).collect::<String>();
    if lines.len() <= HEAD + TAIL {
        return lines.iter().map(cut).collect::<Vec<_>>().join("\n");
    }
    let mut out: Vec<String> = lines[..HEAD].iter().map(cut).collect();
    out.push(format!("… ({} lines left out)", lines.len() - HEAD - TAIL));
    out.extend(lines[lines.len() - TAIL..].iter().map(cut));
    out.join("\n")
}

fn msg(from: &str, body: Body, streaming: bool) -> Message {
    Message { id: mid(), ts: now_ms(), from: from.into(), seq: 0, to: vec![], streaming, turn: false, via: None, from_thread: None, parallel: false, after: Default::default(), reply_to: None, replies: vec![], files: vec![], refs: vec![], asks: vec![], spells: vec![], skill: None, sel: None, sels: vec![], translations: vec![], bilingual: vec![], usage: None, run: None, ask: None, about: None, going: false, bg_on: false, cut: false, tail: String::new(), body }
}


/// A picture, video or sound, by its name.
fn is_media(path: &str) -> bool {
    let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    crate::files::is_image(path) || ["mp4", "webm", "mov", "m4v", "mp3", "m4a", "wav", "ogg", "oga", "opus", "flac", "aac"].contains(&ext.as_str())
}

/// Who made the pictures, videos and sounds a message quotes: a shared file's agent, or the agent
/// whose message carried the file.
fn media_owners(ws: &Workspace, files: &[String], refs: &[crate::workspace::OutputRef]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut add = |id: &str| {
        if !id.is_empty() && id != "you" && !out.iter().any(|x| x == id) {
            out.push(id.to_string());
        }
    };
    for r in refs {
        if let Some(a) = ws.artifacts.iter().find(|a| a.id == r.id && matches!(r.kind, crate::workspace::RefKind::File) && is_media(&a.target)) {
            add(&a.by);
        }
    }
    for f in files.iter().filter(|f| is_media(f)) {
        if let Some(a) = ws.artifacts.iter().find(|a| &a.target == f) {
            add(&a.by);
        } else if let Some(m) = ws.messages.iter().rev().find(|m| m.from != "you" && m.files.iter().any(|x| x == f)) {
            add(&m.from);
        }
    }
    out
}

/// A command's output that says it ended with a nonzero exit code (when the tool itself didn't
/// call it an error, as with `cmd; echo exit=$?`).
fn failed_exit(out: &str) -> bool {
    let low = out.to_lowercase();
    ["exit=", "exit code ", "exit code: ", "exit status ", "exited with code "].iter().any(|k| {
        low.match_indices(k).any(|(i, _)| low[i + k.len()..].trim_start().chars().next().is_some_and(|c| c.is_ascii_digit() && c != '0'))
    })
}

/// How long an agent's process may take to start, to compact.
const COMPACT_START: std::time::Duration = std::time::Duration::from_secs(90);
/// How long an agent told to stop has to do so before its process is killed.
const STOP_WAIT: std::time::Duration = std::time::Duration::from_millis(if cfg!(test) { 300 } else { 4000 });

impl Hub {
    pub fn new() -> Arc<Self> {
        let (tx, _) = broadcast::channel(8192);
        Arc::new(Hub {
            runtime: Mutex::new(HashMap::new()),
            workspaces: Mutex::new(HashMap::new()),
            used: Mutex::new(HashMap::new()),
            let_go_plans: Mutex::new(HashMap::new()),
            procs: Mutex::new(HashMap::new()),
            perms: Mutex::new(HashMap::new()),
            dirty: Mutex::new(HashSet::new()),
            pressing: Mutex::new(HashSet::new()),
            saved: Mutex::new(HashMap::new()),
            save_notify: tokio::sync::Notify::new(),
            tx,
            env: tokio::sync::RwLock::new(None),
            models: Default::default(),
            generation: Default::default(),
            heard: Default::default(),
            port: Default::default(),
            mcp: Default::default(),
            accounts: crate::accounts::Accounts::load(),
            mcps: crate::mcp::Mcps::load(),
            mcp_lookup: Default::default(),
            project_lookup: Default::default(),
            kicked: Default::default(),
            kick_notify: tokio::sync::Notify::new(),
            active: Default::default(),
            auto_off: Default::default(),
            auto_limits: Default::default(),
            token_tested: Default::default(),
            token_changed: Default::default(),
        })
    }

    pub fn emit_accounts(&self) {
        self.emit(json!({ "t": "accounts", "accounts": self.accounts.list() }));
    }

    /// Re-ask the CLIs who is logged in on every account (on start, and after a login).
    pub async fn refresh_accounts(&self, only: Option<&str>) -> bool {
        let env = self.env().await;
        let mut changed = false;
        for a in self.accounts.list().into_iter().filter(|a| only.is_none_or(|o| o == a.id)) {
            changed |= self.accounts.refresh(&a.id, &env.path, env.claude.as_deref(), env.codex.as_deref()).await;
        }
        if changed {
            self.emit_accounts();
        }
        changed
    }

    /// The CLI's full path, if installed.
    pub async fn cli_bin(&self, kind: AgentKind) -> Option<String> {
        let env = self.env().await;
        if kind == AgentKind::Claude { env.claude } else { env.codex }
    }

    /// Look for the CLIs again now (after an install).
    pub async fn redetect(&self) -> AgentEnv {
        let e = AgentEnv::detect().await;
        *self.env.write().await = Some((e.clone(), std::time::Instant::now()));
        e
    }

    /// Which CLIs are installed, with their versions, for the setup screen.
    pub async fn cli_status(&self, fresh: bool) -> Value {
        let env = if fresh { self.redetect().await } else { self.env().await };
        let mut out = json!({ "t": "cli_status" });
        for (key, bin) in [("claude", env.claude.as_deref()), ("codex", env.codex.as_deref())] {
            let Some(bin) = bin else {
                out[key] = Value::Null;
                continue;
            };
            let ver = Command::new(bin).arg("--version").env("PATH", &env.path).stdin(Stdio::null()).kill_on_drop(true).output();
            let ver = tokio::time::timeout(std::time::Duration::from_secs(10), ver).await.ok().and_then(|r| r.ok());
            let ver = ver.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
            out[key] = json!({ "path": bin, "version": ver.split_whitespace().find(|w| w.chars().next().is_some_and(|c| c.is_ascii_digit())).unwrap_or("") });
        }
        out
    }

    /// Logins the CLIs already have on this computer that are not in Recursion yet.
    pub async fn detect_logins(&self) -> Value {
        let env = self.env().await;
        let mut found = vec![];
        for kind in [AgentKind::Claude, AgentKind::Codex] {
            let id = crate::accounts::default_id(kind);
            if self.accounts.get(id).is_some() {
                continue;
            }
            if let Some((true, email, plan)) = crate::accounts::status(kind, id, &env.path, env.claude.as_deref(), env.codex.as_deref()).await {
                found.push(json!({ "kind": kind, "email": email, "plan": plan }));
            }
        }
        json!({ "t": "logins_found", "found": found })
    }

    /// Ask the providers for every logged-in account's limits (see accounts::fetch_usage).
    pub async fn poll_usage(&self) {
        let env = self.env().await;
        let mut changed = false;
        for a in self.accounts.list().into_iter().filter(|a| a.logged_in && a.kind != AgentKind::Acp && a.token.is_none()) {
            changed |= self.accounts.check_expired(&a.id).1;
            match crate::accounts::fetch_usage(a.kind, &a.id, &env.path, env.codex.as_deref()).await {
                crate::accounts::Fetched::Limits(usage, resets) => {
                    self.accounts.record_usage(&a.id, &usage, &resets);
                    self.accounts.touch_usage(&a.id);
                    changed = true;
                }
                crate::accounts::Fetched::Refused => changed |= self.accounts.mark_expired(&a.id, "usage"),
                crate::accounts::Fetched::Nothing(_) => {}
            }
        }
        if changed {
            self.emit_accounts();
        }
    }

    /// Whether Claude takes this token (what was pasted). One that passes can be saved.
    pub async fn token_test(&self, pasted: &str) -> Result<(), String> {
        let token = crate::claude_token::clean(pasted)?;
        let env = self.env().await;
        let bin = env.claude.as_deref().ok_or_else(|| tr!("err.noCli", cli = "claude"))?;
        let limits = crate::claude_token::test(bin, &env.path, &token).await?;
        *self.token_tested.lock().unwrap() = Some((token, limits));
        Ok(())
    }

    /// Keeps the tested token, as a new account or in place of what `account` had. Whether the
    /// system keeps it (else: a file).
    pub fn token_save(&self, pasted: &str, account: Option<&str>, name: &str) -> Result<bool, String> {
        let token = crate::claude_token::clean(pasted)?;
        let tested = self.token_tested.lock().unwrap().clone().filter(|(t, _)| *t == token);
        let (_, limits) = tested.ok_or_else(|| tr!("token.err.untested"))?;
        let (a, kept) = self.accounts.save_token(account, name, &token, &limits)?;
        *self.token_tested.lock().unwrap() = None;
        if account.is_some() {
            self.token_changed.lock().unwrap().insert(a.id.clone(), self.generation.load(std::sync::atomic::Ordering::Relaxed));
            self.resolve_relogin(&a.id);
        }
        self.emit_accounts();
        Ok(kept == crate::claude_token::Kept::System)
    }

    /// After a login: the "log in again" cards for this account are done.
    pub fn resolve_relogin(&self, account: &str) {
        let panels: Vec<String> = self.workspaces.lock().unwrap().keys().cloned().collect();
        for p in panels {
            let ids: Vec<String> = self.with_ws(&p, |ws| {
                ws.messages.iter().filter(|m| matches!(&m.body, Body::Relogin { account: a, resolved: false, .. } if a == account)).map(|m| m.id.clone()).collect()
            });
            for id in ids {
                self.update_msg(&p, &id, |m| {
                    if let Body::Relogin { resolved, .. } = &mut m.body {
                        *resolved = true;
                    }
                });
            }
        }
    }

    /// Is any agent (in a chat that has been opened) using this account?
    pub fn account_in_use(&self, account: &str, chats: &[String]) -> Option<String> {
        // An agent on the CLI's own login stores no account: it is on `<kind>-default`.
        let uses = |m: &Member| self.accounts.resolve(m.kind, m.account.as_deref()) == account;
        chats.iter().find_map(|p| self.with_ws(p, |ws| ws.members.iter().find(|m| uses(m)).map(|m| format!("@{}", m.alias))))
    }

    /// What the CLI offers, as it said lately (10 minutes), or (`refresh`) asked again: a CLI can be
    /// upgraded under a running app, with models the old one didn't have.
    /// A kind's models if they are known (listed in the last 10 minutes); otherwise they are asked
    /// for now, for the next time. For what can't wait on the CLI (a tool's answer).
    pub(crate) fn models_known(self: &Arc<Self>, kind: AgentKind) -> Option<Vec<ModelOption>> {
        let key = match kind {
            AgentKind::Claude => "claude",
            AgentKind::Codex => "codex",
            AgentKind::Acp => return None,
        };
        if let Ok(cache) = self.models.try_lock() {
            if let Some((at, list)) = cache.get(key) {
                if at.elapsed() < std::time::Duration::from_secs(600) && !list.is_empty() {
                    return Some(list.clone());
                }
            }
        }
        let hub = self.clone();
        tokio::spawn(async move {
            let _ = hub.models(kind, false).await;
        });
        None
    }

    pub async fn models(&self, kind: AgentKind, refresh: bool) -> Result<Vec<ModelOption>, String> {
        let key = match kind {
            AgentKind::Claude => "claude",
            AgentKind::Codex => "codex",
            AgentKind::Acp => "acp",
        };
        // Held across the fetch so opening two pickers at once spawns the CLI only once.
        let mut cache = self.models.lock().await;
        if let Some((at, list)) = cache.get(key).filter(|_| !refresh) {
            if at.elapsed() < std::time::Duration::from_secs(600) {
                return Ok(list.clone());
            }
        }
        let list = models::list(&self.env().await, kind).await?;
        cache.insert(key, (std::time::Instant::now(), list.clone()));
        Ok(list)
    }

    /// Members of every given chat panel (loads transcripts that aren't in memory yet).
    pub fn roster(&self, panels: &[String]) -> Value {
        let map: serde_json::Map<String, Value> = panels.iter().map(|p| (p.clone(), self.with_ws(p, |ws| json!(ws.members)))).collect();
        json!({ "t": "ws_roster", "panels": map })
    }

    /// A chat's agents and messages as they are now, for the usage Dashboard.
    pub fn chat_data(&self, panel: &str) -> crate::usage::Kept {
        self.with_ws(panel, |ws| crate::usage::Kept::of(ws))
    }

    /// Each chat's last words, newest chat first, for Home's Welcome: when, who, the start of
    /// what was said, and who is in it. Chats with nothing said yet are left out.
    pub fn recent(&self, panels: &[String], limit: usize) -> Vec<Value> {
        let mut out: Vec<(u64, Value)> = panels
            .iter()
            .filter_map(|p| {
                self.with_ws(p, |ws| {
                    let m = ws.messages.iter().rev().find(|m| matches!(m.body, Body::Text { .. }) && !m.text_is_empty())?;
                    let Body::Text { text } = &m.body else { return None };
                    let who = if m.from == "you" { String::new() } else { ws.members.iter().find(|x| x.id == m.from).map(|x| x.alias.clone()).unwrap_or_default() };
                    let snippet: String = text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(140).collect();
                    let members: Vec<Value> = ws.members.iter().map(|x| json!({ "kind": x.kind, "alias": x.alias })).collect();
                    Some((m.ts, json!({ "panel": p, "ts": m.ts, "who": who, "text": snippet, "members": members })))
                })
            })
            .collect();
        out.sort_by_key(|(ts, _)| std::cmp::Reverse(*ts));
        out.into_iter().take(limit).map(|(_, v)| v).collect()
    }

    /// How often the human cast each spell in these chats, by its name.
    pub fn spell_uses(&self, panels: &[String]) -> std::collections::BTreeMap<String, usize> {
        let mut out = std::collections::BTreeMap::new();
        for p in panels {
            self.with_ws(p, |ws| {
                for s in ws.messages.iter().filter(|m| m.from == "you").flat_map(|m| &m.spells) {
                    *out.entry(s.name.clone()).or_insert(0) += 1;
                }
            });
        }
        out
    }

    /// An agent is about to edit `path` (as it named it): kept as it is now, the first time in its turn.
    pub(crate) fn note_edit(&self, panel: &str, member: &str, path: &str) {
        self.note_edit_with(panel, member, path, |now| now);
    }

    /// `note_edit` for an edit that may already be done when it is heard of (Codex says so once it
    /// has patched the file): `before` turns the file as it is now into the file as it was.
    pub(crate) fn note_edit_with(&self, panel: &str, member: &str, path: &str, before: impl FnOnce(Option<String>) -> Option<String>) {
        if path.is_empty() {
            return;
        }
        let root = self.member_dir(panel, member).unwrap_or_else(|| self.home(panel, ""));
        let abs = if std::path::Path::new(path).is_absolute() { std::path::PathBuf::from(path) } else { std::path::Path::new(&root).join(path) };
        let key = abs.to_string_lossy().to_string();
        let noted = self.rt(panel, |r| r.edits.get(member).is_some_and(|m| m.contains_key(&key)));
        if !noted {
            let now = before(crate::changes::read(&abs));
            self.rt(panel, |r| {
                r.edits.entry(member.to_string()).or_default().entry(key).or_insert(now);
            });
        }
    }

    /// A turn is about to be handed to an agent: how the project is now, looked at beside it (git
    /// takes a moment, and the agent longer to run its first command).
    fn take_shot(&self, panel: &str, member: &str, at: u64) {
        let cwd = self.project_lookup.get().and_then(|f| f(panel)).map(|p| p.cwd).unwrap_or_default();
        if cwd.is_empty() {
            return;
        }
        let (shot, fresh) = self.rt(panel, |r| {
            let near = r.shots.values().find(|s| at.saturating_sub(s.0) < 3000).cloned();
            let fresh = near.is_none();
            let s = near.unwrap_or_else(|| (at, Default::default()));
            r.shots.insert(member.to_string(), s.clone());
            (s.1, fresh)
        });
        if fresh {
            std::thread::spawn(move || {
                shot.get_or_init(|| crate::work::shot(&cwd, at));
            });
        }
    }

    /// What an agent's commands changed in the turn that ends now: each file as it was before.
    fn by_commands(&self, panel: &str, member: &str) -> std::collections::BTreeMap<String, Option<String>> {
        let Some((at, shot)) = self.rt(panel, |r| r.shots.remove(member)) else { return Default::default() };
        let (cwd, chats) = self.project_lookup.get().and_then(|f| f(panel)).map(|p| (p.cwd, p.chats)).unwrap_or_default();
        let own = self.member_dir(panel, member);
        let now = crate::workspace::now_ms();
        let (mut mine, mut others) = (vec![], vec![]);
        for (id, ws) in self.workspaces.lock().unwrap().iter() {
            for m in ws.messages.iter().rev().take_while(|m| m.ts >= at || m.streaming || matches!(m.body, Body::Tool { ended: None, .. })) {
                let Body::Tool { name, summary, detail, ended, .. } = &m.body else { continue };
                let me = id == panel && m.from == member;
                // Those only reading change nothing.
                if matches!(name.as_str(), "Read" | "Grep" | "Glob" | "WebSearch" | "WebFetch" | "TodoWrite") {
                    continue;
                }
                // One of another project's isn't at home in this one.
                let dir = match &own {
                    Some(d) if me => d.clone(),
                    _ if id == panel || chats.contains(id) => cwd.clone(),
                    _ => String::new(),
                };
                let ran = crate::work::Ran { from: m.ts, to: ended.unwrap_or(now), told: format!("{summary}\n{detail}"), dir };
                if me { mine.push(ran) } else { others.push(ran) }
            }
        }
        if mine.is_empty() {
            return Default::default();
        }
        let shot = shot.get_or_init(|| crate::work::shot(&cwd, at));
        let mut found = crate::work::since(shot, &cwd, &mine, &others);
        // One in its own copy: what changed in the project meanwhile may be anyone's (the human
        // works there), so only what its commands name is said to be its.
        let copy = self.rt(panel, |r| r.copies.contains_key(member)).then(|| self.with_ws(panel, |ws| ws.members.iter().find(|m| m.id == member).and_then(|m| m.copy.clone()))).flatten();
        if let Some(copy) = copy {
            let top = crate::changes::real(std::path::Path::new(&copy.dir));
            let inside = |p: &str| crate::changes::real(std::path::Path::new(p)).starts_with(&top);
            if !mine.iter().any(|r| crate::work::reaches(&r.told, &cwd)) {
                let other: Vec<String> = found.keys().filter(|p| !inside(p)).cloned().collect();
                self.strayed(panel, member, other.iter(), false);
                found.retain(|p, _| inside(p));
            }
        }
        found
    }

    /// Close an agent's turn: record what it cost on the turn's first message.
    fn finish_turn(&self, panel: &str, member: &str, usage: Option<TurnUsage>) {
        let mut edits = self.rt(panel, |r| r.edits.remove(member)).unwrap_or_default();
        // git names a file by its real path; the agent may have gone by a link.
        let real = |p: &str| crate::changes::real(std::path::Path::new(p));
        let told: HashSet<_> = edits.keys().map(|p| real(p)).collect();
        edits.extend(self.by_commands(panel, member).into_iter().filter(|(p, _)| !told.contains(&real(p))));
        // What it changed in the project: a card to look the changes over. Before the turn is
        // closed, so the card is part of it (else it would start a turn of its own, shown apart).
        // One the gate turned back, or left as it was, didn't change.
        let changed: Vec<String> = edits.iter().filter(|(p, was)| crate::changes::read(std::path::Path::new(p)) != **was).map(|(p, _)| p.clone()).collect();
        self.strayed(panel, member, changed.iter(), true);
        if !edits.is_empty() {
            let root = self.project_lookup.get().and_then(|f| f(panel)).map(|p| p.cwd).unwrap_or_default();
            // Those in its own copy, as they are named in the project.
            let roots: Vec<String> = self.rt(panel, |r| r.copies.get(member).cloned()).into_iter().chain(Some(root).filter(|r| !r.is_empty())).collect();
            if let Some((id, files)) = crate::changes::record(panel, &roots, edits) {
                self.push_msg(panel, msg(member, Body::Changes { changes: id, changed: files }, false));
            }
        }
        self.cut_short(panel, member);
        self.list_waits(panel, member);
        let (first, start) = self.rt(panel, |r| {
            r.turn_run.remove(member);
            r.turn_todo.remove(member);
            (r.turn_first.remove(member), r.turn_start.remove(member))
        });
        self.think_over(panel, member);
        // Nothing of its is still being written once its turn is over (a tool call cut short by a
        // stop never heard its end): left so, it would hold up a recap for good.
        let open: Vec<String> = self.with_ws(panel, |ws| ws.messages.iter().filter(|m| m.from == member && m.streaming).map(|m| m.id.clone()).collect());
        for id in open {
            self.update_msg(panel, &id, |m| m.streaming = false);
        }
        // Claude's tool calls of this turn that never heard back (the turn stopped while they
        // ran) are over with it: else they show as running for good. (Codex's commands may
        // outlive their turn, and it ends its own when its process goes.)
        let claude = self.with_ws(panel, |ws| ws.members.iter().any(|m| m.id == member && m.kind == AgentKind::Claude));
        if let (true, Some((since, _))) = (claude, start) {
            let cut: Vec<String> = self.with_ws(panel, |ws| {
                ws.messages.iter().filter(|m| m.from == member && m.ts >= since && matches!(&m.body, Body::Tool { result: None, ended: None, .. })).map(|m| m.id.clone()).collect()
            });
            for id in cut {
                self.update_msg(panel, &id, |m| {
                    if let Body::Tool { result, .. } = &mut m.body {
                        *result = Some(tr!("tool.ended"));
                    }
                });
            }
        }
        if let (Some(id), Some(mut u)) = (first, usage) {
            u.started = start.map(|s| s.0);
            u.trigger = start.and_then(|s| s.1);
            u.ended = Some(crate::workspace::now_ms());
            let me = self.with_ws(panel, |ws| ws.members.iter().find(|m| m.id == member).map(|m| (m.context_used, m.context_window, m.running_model.clone().or(m.model.clone()))));
            if let Some((used, window, model)) = me {
                if used > 0 {
                    u.context_used = Some(used);
                    u.context_window = (window > 0).then_some(window);
                }
                u.model = model;
            }
            self.charge_task(panel, member, &u);
            self.update_msg(panel, &id, |m| m.usage = Some(u));
        }
    }

    /// A turn's cost goes to the task its agent held in it: one it still holds, else one it
    /// finished during the turn (the latest). Tasks of no plan, or turns on nothing, cost nothing here.
    fn charge_task(&self, panel: &str, member: &str, u: &TurnUsage) {
        let since = u.started.unwrap_or(0);
        let charged = self.with_ws(panel, |ws| {
            let mut best: Option<(u64, usize, usize)> = None;
            for (a, l) in ws.todo_lists.iter().enumerate() {
                for (b, t) in l.items.iter().enumerate() {
                    let holds = t.worker.as_deref() == Some(member) && matches!(t.state, crate::workspace::TaskState::Doing | crate::workspace::TaskState::Waiting | crate::workspace::TaskState::Review);
                    let finished = t.done_by.as_deref() == Some(member) && t.log.last().is_some_and(|e| e.at >= since);
                    if holds || finished {
                        let at = t.log.last().map(|e| e.at).unwrap_or(0);
                        if best.is_none_or(|(x, _, _)| at > x) {
                            best = Some((at, a, b));
                        }
                    }
                }
            }
            let (_, a, b) = best?;
            let s = ws.todo_lists[a].items[b].spent.get_or_insert_with(Default::default);
            s.turns += 1;
            s.input += u.input;
            s.cached += u.cached;
            s.output += u.output;
            s.cost_usd += u.cost_usd.unwrap_or(0.0);
            s.ms += u.ended.zip(u.started).map(|(e, s)| e.saturating_sub(s)).unwrap_or(0);
            Some(())
        });
        if charged.is_some() {
            self.emit_todos(panel);
        }
    }

    /// Claude doesn't say what effort it runs with; its conversation log does, on each answer.
    /// Read after every turn, so the settings show which level "default" is for its model.
    fn claude_effort(&self, panel: &str, member: &str, sid: &str) {
        use std::io::{Read, Seek, SeekFrom};
        let Some(account) = self.with_ws(panel, |ws| ws.members.iter().find(|m| m.id == member).map(|m| m.account.clone())) else { return };
        let id = self.accounts.resolve(AgentKind::Claude, account.as_deref());
        let dir = crate::accounts::dir(&id)
            .or_else(|| std::env::var_os("CLAUDE_CONFIG_DIR").map(std::path::PathBuf::from))
            .unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join(".claude"));
        let Ok(projects) = std::fs::read_dir(dir.join("projects")) else { return };
        let Some(log) = projects.flatten().map(|d| d.path().join(format!("{sid}.jsonl"))).find(|p| p.is_file()) else { return };
        let Ok(mut f) = std::fs::File::open(&log) else { return };
        // The end is enough: the latest answers are there.
        let len = f.metadata().map(|m| m.len()).unwrap_or(0);
        let _ = f.seek(SeekFrom::Start(len.saturating_sub(256 * 1024)));
        let mut tail = String::new();
        let _ = f.take(256 * 1024).read_to_string(&mut tail);
        let effort = tail.lines().rev().filter(|l| l.contains("\"type\":\"assistant\"")).find_map(|l| serde_json::from_str::<Value>(l).ok().and_then(|v| v["effort"].as_str().map(str::to_string)));
        if let Some(e) = effort {
            if self.with_ws(panel, |ws| ws.members.iter().find(|m| m.id == member).map(|m| m.running_effort.as_deref() != Some(&e))).unwrap_or(false) {
                self.update_member(panel, member, |m| m.running_effort = Some(e));
            }
        }
    }

    pub fn set_port(&self, port: u16) {
        self.port.store(port, std::sync::atomic::Ordering::Relaxed);
    }

    /// The built-in MCP server's URL for one agent (stable for the daemon's lifetime).
    fn mcp_url(&self, panel: &str, member: &str) -> String {
        let mut map = self.mcp.lock().unwrap();
        let key = match map.iter().find(|(_, v)| v.0 == panel && v.1 == member) {
            Some((k, _)) => k.clone(),
            None => {
                use rand::Rng;
                let k: String = rand::thread_rng().sample_iter(&rand::distributions::Alphanumeric).take(32).map(char::from).collect();
                map.insert(k.clone(), (panel.to_string(), member.to_string()));
                k
            }
        };
        format!("http://127.0.0.1:{}/mcp/{key}", self.port.load(std::sync::atomic::Ordering::Relaxed))
    }

    /// The member's alias, or the one it had if it left the chat.
    /// Count a call that ended, for the Dashboard (stats.rs): `tool` and `input` as the CLI named
    /// them, `out` what came back, `code` a command's exit code.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn stat_call(&self, panel: &str, member: &str, msg: &str, tool: &str, input: &Value, out: &str, failed: bool, code: Option<i64>) {
        let Some((kind, name, srv, act)) = crate::stats::classify(tool, input) else { return };
        let ok = if failed && crate::stats::refused(out) { None } else { Some(!failed) };
        let run = self.with_ws(panel, |ws| ws.messages.iter().rev().find(|m| m.id == msg).is_some_and(|m| m.run.is_some()));
        crate::stats::record(crate::stats::Event {
            at: now_ms(),
            chat: panel.into(),
            who: member.into(),
            alias: self.alias_of(panel, member).unwrap_or_default(),
            kind: kind.into(),
            name,
            srv,
            act: act.into(),
            ok,
            cat: if ok == Some(false) { crate::stats::category(kind, out, code).into() } else { String::new() },
            err: if ok == Some(false) { crate::stats::excerpt(out) } else { String::new() },
            tok: crate::stats::tokens(&input.to_string()) + crate::stats::tokens(out),
            msg: msg.into(),
            run,
        });
    }

    pub fn alias_of(&self, panel: &str, member: &str) -> Option<String> {
        self.with_ws(panel, |ws| ws.names().remove(member))
    }

    /// Who an MCP key belongs to: (panel, member id, alias).
    pub fn mcp_caller(&self, key: &str) -> Option<(String, String, String)> {
        let (panel, member) = self.mcp.lock().unwrap().get(key).cloned()?;
        let alias = self.with_ws(&panel, |ws| ws.members.iter().find(|m| m.id == member).map(|m| m.alias.clone()))?;
        Some((panel, member, alias))
    }

    /// The card in the chat for a document an agent just wrote.
    /// Notes something an agent made in the chat's 產出 list.
    pub fn record_artifact(&self, panel: &str, kind: crate::workspace::ArtifactKind, target: &str, title: &str, by: &str) {
        let a = self.with_ws(panel, |ws| ws.record_artifact(kind, target, title, by, crate::workspace::now_ms()));
        self.emit(json!({ "t": "ws_artifact", "panel": panel, "artifact": a }));
        self.mark_dirty(panel);
    }

    /// Lists documents this chat made that its 產出 list doesn't have yet.
    pub fn adopt_docs(&self, panel: &str, docs: &[crate::model::Doc]) {
        let added = self.with_ws(panel, |ws| {
            let mut n = 0;
            for d in docs {
                if !ws.artifacts.iter().any(|a| a.kind == crate::workspace::ArtifactKind::Doc && a.target == d.id) {
                    let kind = if d.kind == crate::model::DocKind::Diagram { crate::workspace::ArtifactKind::Diagram } else { crate::workspace::ArtifactKind::Doc };
                    ws.record_artifact(kind, &d.id, &d.title, &d.member, d.updated);
                    n += 1;
                }
            }
            n
        });
        if added > 0 {
            self.mark_dirty(panel);
        }
    }

    /// Takes a thread, document, page, poll, or a picture or file attached to a message
    /// (`file:<message id>/<path>`), off the 產出 list. The chat keeps showing it.
    pub fn output_remove(&self, panel: &str, id: &str) -> Result<(), String> {
        let ev = self.with_ws(panel, |ws| {
            if let Some(key) = id.strip_prefix("file:") {
                let (msg, path) = key.split_once('/')?;
                ws.messages.iter().find(|m| m.id == msg && m.files.iter().any(|f| f == path))?;
                if !ws.files_removed.iter().any(|k| k == key) {
                    ws.files_removed.push(key.to_string());
                }
                return Some(json!({ "t": "ws_files_removed", "panel": panel, "removed": ws.files_removed }));
            }
            if let Some(t) = ws.threads.iter_mut().find(|t| t.id == id) {
                t.removed = true;
                return Some(json!({ "t": "ws_thread", "panel": panel, "thread": t }));
            }
            if let Some(a) = ws.artifacts.iter_mut().find(|a| a.id == id) {
                a.removed = true;
                return Some(json!({ "t": "ws_artifact", "panel": panel, "artifact": a }));
            }
            let p = ws.polls.iter_mut().find(|p| p.id == id)?;
            p.removed = true;
            Some(json!({ "t": "ws_poll", "panel": panel, "poll": p }))
        });
        let ev = ev.ok_or_else(|| tr!("err.noOutput"))?;
        self.emit(ev);
        self.mark_dirty(panel);
        Ok(())
    }

    pub fn artifact(&self, panel: &str, id: &str) -> Option<crate::workspace::Artifact> {
        self.with_ws(panel, |ws| ws.artifacts.iter().find(|a| a.id == id).cloned())
    }

    /// An agent's change to Knowledge in the chat: its card (or line). The message's id.
    pub fn post_knowledge(&self, panel: &str, member: &str, change: crate::knowledge::Change) -> String {
        self.push_msg(panel, msg(member, Body::Knowledge { change }, false)).id
    }

    /// The change a message shows, if it shows one.
    pub fn knowledge_change(&self, panel: &str, id: &str) -> Option<crate::knowledge::Change> {
        self.with_ws(panel, |ws| ws.messages.iter().find(|m| m.id == id).and_then(|m| match &m.body {
            Body::Knowledge { change } => Some(change.clone()),
            _ => None,
        }))
    }

    /// The human decided on a proposal: the card says how, and a line tells the agents.
    pub fn knowledge_decided(&self, panel: &str, id: &str, change: crate::knowledge::Change) {
        self.update_msg(panel, id, |m| m.body = Body::Knowledge { change: change.clone() });
        if let Some(from) = self.with_ws(panel, |ws| ws.messages.iter().find(|m| m.id == id).map(|m| m.from.clone())) {
            self.auto_decided(panel, &from);
        }
        let line = crate::knowledge::Change { outcome: true, proposed: None, ..change };
        self.push_msg(panel, msg("system", Body::Knowledge { change: line }, false));
    }

    pub fn post_doc(&self, panel: &str, member: &str, doc: &crate::model::Doc, updated: bool) {
        self.push_msg(panel, msg(member, Body::Doc { doc: doc.id.clone(), title: doc.title.clone(), updated }, false));
    }

    pub(crate) async fn env(&self) -> AgentEnv {
        // A CLI installed after the daemon started must still be found: while one is missing,
        // look again, at most every 10 seconds (each look starts a login shell).
        if let Some((e, at)) = self.env.read().await.clone() {
            if (e.claude.is_some() && e.codex.is_some()) || at.elapsed() < std::time::Duration::from_secs(10) {
                return e;
            }
        }
        let e = AgentEnv::detect().await;
        *self.env.write().await = Some((e.clone(), std::time::Instant::now()));
        e
    }

    /// Only allow writes for a user-triggered draw turn.
    pub fn draw_requested(&self, panel: &str, member: &str) -> bool {
        let trigger = self.rt(panel, |r| r.turn_start.get(member).and_then(|s| s.1));
        self.with_ws(panel, |ws| ws.messages.iter().rev().find(|m| Some(m.seq) == trigger && m.from == "you").is_some_and(|m| {
            ((m.to.len()==1 && m.to[0]==member) || (m.to.is_empty() && ws.members.len() == 1 && ws.members[0].id == member))
                && m.spells.iter().any(|s| s.name.eq_ignore_ascii_case("draw"))
        }))
    }

    pub fn broadcast(&self, v: Value) {
        self.emit(v);
    }

    fn emit(&self, v: Value) {
        let _ = self.tx.send(v.to_string());
    }

    /// A chat as it is in memory, not kept there for this; false if it isn't there.
    pub fn peek(&self, panel: &str, f: &mut dyn FnMut(&Workspace)) -> bool {
        self.workspaces.lock().unwrap().get(panel).map(|ws| f(ws)).is_some()
    }

    fn with_ws<R>(&self, panel: &str, f: impl FnOnce(&mut Workspace) -> R) -> R {
        let mut map = self.workspaces.lock().unwrap();
        self.used.lock().unwrap().insert(panel.to_string(), std::time::Instant::now());
        let fresh = !map.contains_key(panel);
        if fresh {
            self.let_go_plans.lock().unwrap().remove(panel);
        }
        let ws = map.entry(panel.to_string()).or_insert_with(|| Workspace::load(panel));
        // Read in now (after a restart): a plan running in it goes on at once, its tasks that were
        // being done handed out again, not at the next half-minute look.
        let running = fresh && ws.todo_lists.iter().any(|l| l.auto.as_ref().is_some_and(|a| !a.paused));
        let r = f(ws);
        drop(map);
        if running {
            self.kick(panel);
        }
        r
    }

    pub fn set_mcp_lookup(&self, f: impl Fn(&str) -> Vec<String> + Send + Sync + 'static) {
        let _ = self.mcp_lookup.set(Box::new(f));
    }

    pub fn set_project_lookup(&self, f: impl Fn(&str) -> Option<Project> + Send + Sync + 'static) {
        let _ = self.project_lookup.set(Box::new(f));
    }

    /// The folder to start an agent of `panel` in: `cwd`; a project's that is gone, the home folder.
    /// A Home chat's own is made again, or the agent doesn't start.
    pub(crate) fn run_in(&self, panel: &str, cwd: &str) -> Result<String, String> {
        if !std::path::Path::new(cwd).is_dir() {
            if self.project_lookup.get().and_then(|f| f(panel)).is_none_or(|p| p.home.is_none()) {
                return Ok(dirs::home_dir().unwrap_or_default().to_string_lossy().to_string());
            }
            crate::homes::there(cwd)?;
        }
        Ok(cwd.to_string())
    }

    /// The MCP servers (of the human's) one agent gets: what its project turned on, as its chat
    /// and then the agent itself changed that.
    pub(crate) fn member_mcp(&self, panel: &str, member: &str) -> Vec<String> {
        let base = self.mcp_lookup.get().map(|f| f(panel)).unwrap_or_default();
        self.with_ws(panel, |ws| {
            let own = ws.members.iter().find(|m| m.id == member).map(|m| m.mcp.clone()).unwrap_or_default();
            crate::workspace::layered(&base, &[&ws.settings.mcp, &own])
        })
    }

    /// What one agent is told about its project: the prompt and the instructions files ticked
    /// for it (the project's, as its chat and then the agent itself changed them).
    pub(crate) fn member_brief(&self, panel: &str, member: &str) -> String {
        let Some(p) = self.project_lookup.get().and_then(|f| f(panel)) else { return String::new() };
        let (picks, rules) = self.with_ws(panel, |ws| {
            let m = ws.members.iter().find(|m| m.id == member);
            let (g, r) = m.map(|m| (m.guides.clone(), m.rule_picks.clone())).unwrap_or_default();
            (crate::workspace::layered(&p.picks, &[&ws.settings.guides, &g]), crate::workspace::layered(&p.rules, &[&ws.settings.rule_picks, &r]))
        });
        // Rules first, as instructions files are: the prompt, told after, goes above them.
        let rules = crate::library::rules_brief(&rules);
        let role = if self.is_lead(panel, member) { project::AGENT_GUIDE } else { "" };
        // Lessons and the Wiki go apart, as one line (`memory_index`): their changing must not
        // send all this (the instructions files) again.
        // Home's instructions files were ticked by where they are in the home folder.
        let place = p.home.as_deref().map(|h| crate::homes::brief(&p.cwd, h)).unwrap_or_default();
        format!("{role}{place}{rules}{}", crate::guides::brief(p.store(), &p.prompt, &picks))
    }

    /// The project's lessons, a line each (when it applies), as an index always at hand: the most
    /// like this chat when there are many. And when to keep one.
    /// A tool of `member`'s that failed and later worked again (the same tool) in its turns since
    /// this was last asked, with no lesson written meanwhile: that tool's name (as shown).
    fn slipped(&self, panel: &str, member: &str) -> Option<String> {
        let from = self.rt(panel, |r| r.slips_checked.get(member).copied());
        let (calls, upto) = self.with_ws(panel, |ws| {
            let calls: Vec<(String, bool)> = ws
                .messages
                .iter()
                .filter(|m| m.from == member && from.is_none_or(|f| m.seq >= f))
                .filter_map(|m| match &m.body {
                    // Held back by us (gate.rs) it failed at nothing: there is nothing to learn.
                    Body::Tool { result: Some(r), is_error: true, .. } if crate::gate::held_back(r) => None,
                    Body::Tool { name, result: Some(r), is_error, .. } => Some((name.clone(), *is_error || failed_exit(r))),
                    _ => None,
                })
                .collect();
            (calls, ws.next_seq)
        });
        self.rt(panel, |r| r.slips_checked.insert(member.to_string(), upto));
        // The first look at a chat counts nothing of its past.
        from?;
        let wrote = tr!("tool.lessonWrite");
        if calls.iter().any(|(n, _)| *n == wrote) {
            return None;
        }
        calls.iter().enumerate().find(|(i, (n, bad))| *bad && calls[i + 1..].iter().any(|(m, b)| m == n && !b)).map(|(_, (n, _))| n.clone())
    }

    /// The project's memory as an index, one line: how many lessons and Wiki decisions it has and
    /// when each was last changed, and how to look them up. Nothing of what they say: the agent
    /// decides whether to look. None when it has neither.
    pub(crate) fn memory_index(&self, panel: &str, project: &str) -> Option<String> {
        let live: Vec<crate::memory::Lesson> = crate::memory::lessons(project).into_iter().filter(|l| l.off.is_empty()).collect();
        let notes = live.iter().filter(|l| l.is_note()).count();
        let counts = [(live.len() - notes, "lesson"), (notes, "note")].iter().filter(|(n, _)| *n > 0).map(|(n, w)| format!("{n} {w}{}", if *n == 1 { "" } else { "s" })).collect::<Vec<_>>().join(", ");
        let lessons = (!live.is_empty()).then(|| format!("{counts} (updated {})", crate::recaps::clock(live.iter().map(|l| l.updated.max(l.at)).max().unwrap_or(0))));
        let wiki = self.wiki_counts(panel).map(|(c, d, at)| format!("Wiki: {}{d} decisions (updated {})", if c > 0 { format!("{c} chapters, ") } else { String::new() }, crate::recaps::clock(at)));
        if lessons.is_none() && wiki.is_none() {
            return None;
        }
        let parts: Vec<String> = lessons.into_iter().chain(wiki).collect();
        Some(format!(
            "[Recursion] Memory index: {}. Look them up when they may bear on what you do: memory_search (decisions, chapters and notes at once). Keep what you learn with lesson_write: a mistake and its fix as a lesson, what works as a note.\n",
            parts.join(" · ")
        ))
    }

    /// The Skills (of Recursion's library) one agent gets: its project's, as its chat and then
    /// the agent itself changed them; only those still in the library.
    pub(crate) fn member_skills(&self, panel: &str, member: &str) -> Vec<String> {
        let base = self.project_lookup.get().and_then(|f| f(panel)).map(|p| p.skills).unwrap_or_default();
        let have: Vec<String> = crate::library::list(crate::library::Kind::Skill).into_iter().map(|i| i.name).collect();
        self.with_ws(panel, |ws| {
            let own = ws.members.iter().find(|m| m.id == member).map(|m| m.skills.clone()).unwrap_or_default();
            crate::workspace::layered(&base, &[&ws.settings.skills, &own])
        })
        .into_iter()
        // Its roles' Skills on top, whatever its settings turned off: a role only ever adds.
        .chain(self.member_roles(panel, member).into_iter().flat_map(|r| r.skills))
        .filter(|s| have.contains(s))
        .fold(vec![], |mut v, s| (if !v.contains(&s) { v.push(s) }, v).1)
    }

    /// The Skills this chat's agents have, for the composer's Skill menu: each with its
    /// description and which agents have it.
    pub fn chat_skills(&self, panel: &str) -> Vec<serde_json::Value> {
        let members: Vec<String> = self.with_ws(panel, |ws| ws.members.iter().map(|m| m.id.clone()).collect());
        let have: Vec<(String, Vec<String>)> = members.iter().map(|id| (id.clone(), self.member_skills(panel, id))).collect();
        crate::library::list(crate::library::Kind::Skill)
            .into_iter()
            .filter_map(|i| {
                let who: Vec<&String> = have.iter().filter(|(_, s)| s.contains(&i.name)).map(|(id, _)| id).collect();
                (!who.is_empty()).then(|| json!({ "name": i.name, "description": i.description, "members": who }))
            })
            .collect()
    }

    /// A chat nobody has written in or joined: closing it keeps nothing.
    pub fn chat_is_empty(&self, panel: &str) -> bool {
        // Recaps count: a chat put away whole has no messages left, but its recaps lead back to it.
        self.with_ws(panel, |ws| ws.members.is_empty() && ws.messages.is_empty() && ws.former.is_empty() && ws.recaps.is_empty() && ws.recap_making.is_none())
    }

    fn mark_dirty(&self, panel: &str) {
        self.dirty.lock().unwrap().insert(panel.to_string());
        self.save_notify.notify_one();
    }

    /// This chat on disk now, not after the save's wait.
    pub(crate) fn save_now(&self, panel: &str) {
        self.dirty.lock().unwrap().remove(panel);
        if let Some(ws) = self.workspaces.lock().unwrap().get(panel) {
            ws.save(panel);
        }
    }

    /// Chats not wanted for `idle` let go of from memory, each saved first and only when reading it
    /// back in would give it as it is (nothing running in it: see `Workspace::save_to_let_go`).
    /// The next `with_ws` reads it in again. Returns how many were let go of.
    pub fn let_go_idle(&self, idle: std::time::Duration) -> usize {
        let old: Vec<String> = self.used.lock().unwrap().iter().filter(|(_, t)| t.elapsed() >= idle).map(|(p, _)| p.clone()).collect();
        let mut n = 0;
        for p in old {
            let mut map = self.workspaces.lock().unwrap();
            // Wanted again since it was listed: kept.
            if self.used.lock().unwrap().get(&p).is_none_or(|t| t.elapsed() < idle) {
                continue;
            }
            let Some(ws) = map.get(&p) else {
                self.used.lock().unwrap().remove(&p);
                continue;
            };
            if ws.save_to_let_go(&p) {
                if !ws.todo_lists.is_empty() {
                    self.let_go_plans.lock().unwrap().insert(p.clone(), ws.todo_lists.clone());
                }
                map.remove(&p);
                self.dirty.lock().unwrap().remove(&p);
                self.used.lock().unwrap().remove(&p);
                n += 1;
            }
        }
        if n > 0 {
            // Freed, but kept by the allocator for later unless handed back.
            #[cfg(all(target_os = "linux", target_env = "gnu"))]
            unsafe {
                libc::malloc_trim(0);
            }
            tracing::info!(chats = n, "idle chats let go of from memory");
        }
        n
    }

    /// Saves the chats changed, but for one whose agents are at work not more than every
    /// `SAVE_BUSY`: the whole chat is written each time (MBs), and it was twice a second for as long
    /// as an agent wrote, each one looked through by Spotlight and the virus scanner. At once when
    /// they are done, or for what mustn't be lost (`pressing`). How long until the next is due, when
    /// some were kept.
    pub fn flush_due(&self) -> Option<std::time::Duration> {
        let dirty: Vec<String> = self.dirty.lock().unwrap().iter().cloned().collect();
        let map = self.workspaces.lock().unwrap();
        let mut next: Option<std::time::Duration> = None;
        for p in dirty {
            let ws = map.get(&p);
            let busy = ws.is_some_and(|ws| ws.members.iter().any(|m| m.status != MemberStatus::Idle));
            let since = self.saved.lock().unwrap().get(&p).map(|t| t.elapsed());
            if let Some(left) = since.and_then(|s| SAVE_BUSY.checked_sub(s)).filter(|d| busy && !d.is_zero()) {
                if !self.pressing.lock().unwrap().contains(&p) {
                    next = Some(next.map_or(left, |n| n.min(left)));
                    continue;
                }
            }
            self.dirty.lock().unwrap().remove(&p);
            self.pressing.lock().unwrap().remove(&p);
            if let Some(ws) = ws {
                ws.save(&p);
                self.saved.lock().unwrap().insert(p, std::time::Instant::now());
            }
        }
        next
    }

    pub fn flush(&self) {
        let dirty: Vec<String> = self.dirty.lock().unwrap().drain().collect();
        let map = self.workspaces.lock().unwrap();
        for p in dirty {
            if let Some(ws) = map.get(&p) {
                ws.save(&p);
            }
        }
    }

    /// The chat as the UI gets it: everything but its messages, of which only the latest
    /// `SNAPSHOT_MESSAGES` (a long chat's whole was tens of MB, sent on every switch to it, of
    /// which the UI draws the last few dozen). `older`: how many are kept before those, asked for
    /// with `messages_slice` when wanted.
    pub fn snapshot(&self, panel: &str) -> Value {
        let round = self.round_state(panel);
        self.with_ws(panel, |ws| {
            let messages = std::mem::take(&mut ws.messages);
            let mut v = serde_json::to_value(&*ws).unwrap_or_else(|_| json!({}));
            let cut = messages.len().saturating_sub(SNAPSHOT_MESSAGES);
            v["messages"] = serde_json::to_value(&messages[cut..]).unwrap_or_else(|_| json!([]));
            v["older"] = json!(cut);
            v["first"] = json!(messages.first().map(|m| m.seq));
            ws.messages = messages;
            json!({ "t": "ws_state", "panel": panel, "ws": v, "round": { "active": round["active"], "waiting": round["waiting"], "cards": round["cards"] } })
        })
    }

    /// Where an agent last said something: a message of its own in the chat, or what it was asked by
    /// another and answered (the window's `Chat::latest` is the same).
    pub fn latest_reply(&self, panel: &str, member: &str) -> Option<String> {
        self.with_ws(panel, |ws| {
            let said = |m: &Message| match &m.body {
                Body::Text { text } if m.from == member && m.ask.is_none() && m.run.is_none() && !text.trim().is_empty() => Some(m.ts),
                Body::Inquiry { whom, answer, ended, .. } if whom == member && !answer.trim().is_empty() => Some(ended.unwrap_or(m.ts)),
                _ => None,
            };
            ws.messages.iter().filter_map(|m| Some((said(m)?, m))).max_by_key(|(ts, m)| (*ts, m.seq)).map(|(_, m)| m.id.clone())
        })
    }

    /// Messages of a chat kept before #`before` (all of them before the first one sent when 0):
    /// from #`from` on, or around the one with id `around`, else the last `limit` of them. With how
    /// many are kept before the first one given.
    pub fn messages_slice(&self, panel: &str, before: u64, from: Option<u64>, around: Option<&str>, limit: usize) -> Value {
        self.with_ws(panel, |ws| {
            let end = if before == 0 { ws.messages.len() } else { ws.messages.partition_point(|m| m.seq < before) };
            let start = match (from, around) {
                // Not in the chat (put away in a recap, or gone): nothing.
                (_, Some(id)) => ws.messages[..end].iter().position(|m| m.id == id).map_or(end, |i| i.saturating_sub(SLICE_BEFORE)),
                (Some(f), None) => ws.messages.partition_point(|m| m.seq < f).saturating_sub(SLICE_BEFORE).min(end),
                (None, None) => end.saturating_sub(limit.max(1)),
            };
            json!({ "t": "ws_older", "panel": panel, "messages": &ws.messages[start..end], "older": start })
        })
    }

    fn push_msg(&self, panel: &str, mut msg: Message) -> Message {
        // The first thing an agent says in a turn opens it (the UI starts a new header there).
        let speaking = msg.from != "you" && !matches!(msg.body, Body::System { .. }) && self.with_ws(panel, |ws| ws.members.iter().any(|m| m.id == msg.from && m.status != MemberStatus::Idle));
        // Said while on a task of a running plan: that task's, out of the chat. Its words and tool
        // calls only: what asks the human (a permission) or makes something (a document, a poll)
        // stays in the chat.
        if speaking && msg.run.is_none() && matches!(msg.body, Body::Text { .. } | Body::Tool { .. } | Body::Todo { .. } | Body::Think { .. }) {
            msg.run = self.with_ws(panel, |ws| {
                ws.todo_lists.iter().filter(|l| l.auto.is_some() && (l.from.is_some() || ws.members.iter().any(|m| m.id == msg.from && m.temp_task.is_some()))).find_map(|l| l.items.iter().find(|t| t.state == crate::workspace::TaskState::Doing && t.worker.as_deref() == Some(msg.from.as_str())).map(|t| crate::workspace::RunTag::new(l.id.clone(), t.id.clone())))
            });
            // What it says after its task_done, in the same turn (how it went): still that task's.
            match &msg.run {
                Some(tag) => {
                    let tag = tag.clone();
                    self.rt(panel, |r| r.turn_run.insert(msg.from.clone(), tag));
                }
                None => msg.run = self.rt(panel, |r| r.turn_run.get(&msg.from).cloned()),
            }
        }
        // Answering the master: kept with what it asked. What it makes or changes stays in the chat.
        if speaking && msg.run.is_none() && matches!(msg.body, Body::Text { .. } | Body::Tool { .. } | Body::Todo { .. } | Body::Think { .. }) {
            msg.ask = self.rt(panel, |r| r.turn_ask.get(&msg.from).cloned());
        }
        // The list it goes on with stands where it was: what only keeps it isn't shown apart from it.
        if let Body::Tool { name, .. } = &msg.body {
            if speaking && steps::keeps_list(name) {
                msg.ask = msg.ask.or_else(|| self.rt(panel, |r| r.turn_list.get(&msg.from).cloned()));
            }
        }
        msg.mark_ask();
        about::settle(&mut msg);
        msg.parallel = msg.parallel || self.said_in_parallel(panel, &msg.from);
        if speaking {
            msg.turn = self.rt(panel, |r| !r.turn_first.contains_key(&msg.from));
            if msg.turn {
                self.rt(panel, |r| r.turn_first.insert(msg.from.clone(), msg.id.clone()));
            }
        }
        let m = self.with_ws(panel, |ws| ws.push(msg));
        self.emit(json!({ "t": "ws_msg", "panel": panel, "msg": &m }));
        // What the human said, and what isn't said again when lost (a document, a question): saved at once.
        if m.from == "you" || !matches!(m.body, Body::Text { .. } | Body::Tool { .. } | Body::Todo { .. } | Body::Think { .. }) {
            self.pressing.lock().unwrap().insert(panel.to_string());
        }
        self.mark_dirty(panel);
        m
    }

    /// Messages that waited for busy agents go into the chat when they go out, as the newest:
    /// after what was said meanwhile (the answer they waited for), with a new number, so the
    /// agents read them in that order too. One with nothing after it stays as it is.
    fn arrive(&self, panel: &str, ids: &[String]) {
        let ids = self.to_the_end(panel, ids);
        let moved = self.with_ws(panel, |ws| {
            let mut moved = vec![];
            for id in &ids {
                let Some(i) = ws.messages.iter().position(|m| &m.id == id) else { continue };
                if i + 1 == ws.messages.len() {
                    continue;
                }
                let m = ws.messages.remove(i);
                moved.push(ws.push(m));
            }
            moved
        });
        self.renumbered(panel, &moved);
        for m in &moved {
            self.emit(json!({ "t": "ws_msg_removed", "panel": panel, "id": &m.id }));
            self.emit(json!({ "t": "ws_msg", "panel": panel, "msg": m }));
        }
        if !moved.is_empty() {
            self.mark_dirty(panel);
        }
    }

    fn remove_msgs(&self, panel: &str, ids: &[String]) {
        if ids.is_empty() {
            return;
        }
        self.with_ws(panel, |ws| ws.messages.retain(|m| !ids.contains(&m.id)));
        for id in ids {
            self.emit(json!({ "t": "ws_msg_removed", "panel": panel, "id": id }));
        }
        self.mark_dirty(panel);
    }

    fn rt<R>(&self, panel: &str, f: impl FnOnce(&mut Runtime) -> R) -> R {
        let mut map = self.runtime.lock().unwrap();
        f(map.entry(panel.to_string()).or_default())
    }

    /// A stretch of thinking starts (`key`: which one, as the CLI names it; Codex's may overlap):
    /// a new step on the turn's thinking card, or, before the turn has one, only when it began.
    /// The card is made with the first words of a summary, never empty: a card taken away again
    /// would take the start of the turn with it (the UI groups a turn from its first message),
    /// and the agent's words would show under its turn before.
    fn think_start(&self, panel: &str, member: &str, key: &str) {
        let now = crate::workspace::now_ms();
        match self.think_card(panel, member) {
            Some(id) => self.update_msg(panel, &id, |m| {
                if let Body::Think { steps, live } = &mut m.body {
                    // An empty stretch (no summary came) makes room for the next.
                    steps.retain(|s| !s.text.trim().is_empty() || (s.end.is_none() && s.key != key));
                    steps.push(crate::workspace::ThinkStep { text: String::new(), start: now, end: None, key: key.to_string() });
                    *live = true;
                }
            }),
            None => self.rt(panel, |r| {
                r.think_wait.insert((member.to_string(), key.to_string()), now);
            }),
        }
    }

    /// The turn's thinking card, if it has one still there.
    fn think_card(&self, panel: &str, member: &str) -> Option<String> {
        let id = self.rt(panel, |r| r.turn_think.get(member).map(|t| t.0.clone()))?;
        self.with_ws(panel, |ws| ws.message_mut(&id).is_some()).then_some(id)
    }

    /// More words of the stretch `key` (one is started if it isn't; the card is made with the
    /// first words). The card goes to the UI at most every THINK_EVERY; the rest catch up with
    /// the next, or with `think_end`.
    fn think_more(&self, panel: &str, member: &str, key: &str, words: &str) {
        if words.is_empty() {
            return;
        }
        let now = crate::workspace::now_ms();
        let Some(id) = self.think_card(panel, member) else {
            let start = self.rt(panel, |r| r.think_wait.remove(&(member.to_string(), key.to_string()))).unwrap_or(now);
            let step = crate::workspace::ThinkStep { text: words.to_string(), start, end: None, key: key.to_string() };
            let m = self.push_msg(panel, msg(member, Body::Think { steps: vec![step], live: true }, false));
            self.rt(panel, |r| r.turn_think.insert(member.to_string(), (m.id.clone(), now)));
            return;
        };
        let sent = self.rt(panel, |r| r.turn_think.get(member).map(|t| t.1)).unwrap_or(0);
        let waited = self.rt(panel, |r| r.think_wait.remove(&(member.to_string(), key.to_string())));
        let add = |m: &mut Message| {
            if let Body::Think { steps, live } = &mut m.body {
                match steps.iter_mut().rev().find(|s| s.end.is_none() && s.key == key) {
                    Some(s) => s.text.push_str(words),
                    None => steps.push(crate::workspace::ThinkStep { text: words.to_string(), start: waited.unwrap_or(now), end: None, key: key.to_string() }),
                }
                *live = true;
            }
        };
        if now.saturating_sub(sent) >= THINK_EVERY {
            self.update_msg(panel, &id, add);
            self.rt(panel, |r| r.turn_think.insert(member.to_string(), (id, now)));
        } else {
            self.with_ws(panel, |ws| ws.message_mut(&id).map(add));
        }
    }

    /// The stretch `key` is over. `whole`: its whole summary, when the CLI gives it at the end
    /// (taken if none came word by word).
    fn think_end(&self, panel: &str, member: &str, key: &str, whole: Option<&str>) {
        let whole = whole.map(str::trim).filter(|w| !w.is_empty());
        let waiting = self.rt(panel, |r| r.think_wait.contains_key(&(member.to_string(), key.to_string())));
        let id = match self.think_card(panel, member) {
            None => {
                // Nothing came word by word: the card is made with the whole of it, if any.
                if let Some(whole) = whole.filter(|_| waiting) {
                    self.think_more(panel, member, key, whole);
                }
                self.rt(panel, |r| r.think_wait.remove(&(member.to_string(), key.to_string())));
                match self.think_card(panel, member) {
                    Some(id) => id,
                    None => return,
                }
            }
            Some(id) => {
                if let Some(whole) = whole {
                    let has = self.with_ws(panel, |ws| matches!(ws.message_mut(&id).map(|m| &m.body), Some(Body::Think { steps, .. }) if steps.iter().any(|s| s.end.is_none() && s.key == key && !s.text.trim().is_empty())));
                    if !has {
                        self.think_more(panel, member, key, whole);
                    }
                }
                self.rt(panel, |r| r.think_wait.remove(&(member.to_string(), key.to_string())));
                id
            }
        };
        let now = crate::workspace::now_ms();
        self.update_msg(panel, &id, |m| {
            if let Body::Think { steps, live } = &mut m.body {
                for s in steps.iter_mut().filter(|s| s.end.is_none() && s.key == key) {
                    s.end = Some(now);
                }
                steps.retain(|s| !s.text.trim().is_empty() || s.end.is_none());
                *live = steps.iter().any(|s| s.end.is_none());
            }
        });
    }

    /// The member's thinking in this turn is over, however the turn went (ended, stopped,
    /// killed): its card's stretches end, empty ones left out, and nothing of it is carried on.
    fn think_over(&self, panel: &str, member: &str) {
        self.steps_over(panel, member);
        let card = self.rt(panel, |r| {
            r.think_wait.retain(|(m, _), _| m != member);
            r.turn_think.remove(member)
        });
        let Some((id, _)) = card else { return };
        let now = crate::workspace::now_ms();
        let open = self.with_ws(panel, |ws| matches!(ws.message_mut(&id).map(|m| &m.body), Some(Body::Think { steps, live }) if *live || steps.iter().any(|s| s.end.is_none() || s.text.trim().is_empty())));
        if open {
            self.update_msg(panel, &id, |m| {
                if let Body::Think { steps, live } = &mut m.body {
                    end_steps(steps, now);
                    steps.retain(|s| !s.text.trim().is_empty());
                    *live = false;
                }
            });
        }
    }

    fn update_msg(&self, panel: &str, id: &str, f: impl FnOnce(&mut Message)) {
        let msg = self.with_ws(panel, |ws| ws.message_mut(id).map(|m| {
            f(m);
            about::settle(m);
            m.mark_ask();
            // A tool's result just came: when, for how long it ran.
            if let Body::Tool { result: Some(_), ended, .. } = &mut m.body {
                ended.get_or_insert_with(crate::workspace::now_ms);
            }
            m.clone()
        }));
        if let Some(m) = msg {
            self.emit(json!({ "t": "ws_msg", "panel": panel, "msg": m }));
            self.mark_dirty(panel);
        }
    }

    pub(crate) fn update_member(&self, panel: &str, member: &str, f: impl FnOnce(&mut Member)) {
        let mut freed = false;
        let m = self.with_ws(panel, |ws| ws.member_mut(member).map(|m| {
            let was = m.status;
            f(m);
            freed = was != MemberStatus::Idle && m.status == MemberStatus::Idle;
            if m.status != was {
                m.status_at = crate::workspace::now_ms();
                if was == MemberStatus::Idle {
                    m.busy_at = m.status_at;
                }
            }
            if m.status != MemberStatus::WaitingPermission {
                m.waiting_for = None;
            }
            m.clone()
        }));
        if let Some(m) = m {
            self.emit(json!({ "t": "ws_member", "panel": panel, "member": m }));
            self.mark_dirty(panel);
        }
        // An agent free again: running plans look at once for a task to give it, not at the
        // next half-minute sweep.
        if freed {
            self.kick(panel);
        }
    }

    /// A line in the chat when background work ends: Codex won't say so itself until it's spoken to.
    fn bg_ended(&self, panel: &str, member: &str, task: &BgTask, failed: bool) {
        let Some(alias) = self.with_ws(panel, |ws| ws.members.iter().find(|m| m.id == member).map(|m| m.alias.clone())) else { return };
        let what: String = if task.description.is_empty() { task.kind.clone() } else { task.description.chars().take(80).collect() };
        let text = if failed { tr!("agent.bgFailed", alias = alias, what = what) } else { tr!("agent.bgDone", alias = alias, what = what) };
        self.system(panel, member, text, false);
    }

    fn system(&self, panel: &str, from: &str, text: impl Into<String>, error: bool) {
        let text = text.into();
        // A login problem gets a card with a way out instead of a bare error, and the account is
        // marked for every chat (and the accounts page) to see.
        if error && crate::accounts::is_auth_error(&text) {
            let m = self.with_ws(panel, |ws| ws.members.iter().find(|m| m.id == from).cloned());
            if let Some(m) = m {
                let account = self.accounts.resolve(m.kind, m.account.as_deref());
                if self.accounts.mark_expired(&account, "agent") {
                    self.emit_accounts();
                }
                let name = self.accounts.get(&account).map(|a| a.name).unwrap_or_default();
                self.push_msg(panel, msg(from, Body::Relogin { account, name, text, resolved: false }, false));
                return;
            }
        }
        let body = if error { Body::Error { text } } else { Body::System { text } };
        self.push_msg(panel, msg(from, body, false));
    }

    // ---------- commands from clients ----------

    pub async fn add_agent(self: &Arc<Self>, panel: &str, kind: AgentKind, alias: String, model: Option<String>, account: Option<String>, mode: PermMode) -> Result<(), String> {
        if kind == AgentKind::Acp {
            return self.add_acp_agent(panel, alias, model, account, mode).await;
        }
        self.add_agent_as(panel, kind, alias, model, account, mode, None).await.map(|_| ())
    }

    /// Adds a Claude or Codex agent and gives back its id. `temp`: added for this workflow run
    /// (plan id) holding these roles; it is that run's from the moment it is in the chat.
    pub(crate) async fn add_agent_as(self: &Arc<Self>, panel: &str, kind: AgentKind, alias: String, model: Option<String>, account: Option<String>, mode: PermMode, temp: Option<(String, Vec<String>)>) -> Result<String, String> {
        let account = self.accounts.resolve(kind, account.as_deref());
        let acc = self.accounts.get(&account).ok_or_else(|| tr!("err.noAccount"))?;
        let env = self.env().await;
        match kind {
            AgentKind::Claude if env.claude.is_none() => {
                return Err(tr!("agent.err.noClaude"));
            }
            AgentKind::Codex => {
                let Some(bin) = env.codex.clone() else {
                    return Err(tr!("agent.err.noCodex"));
                };
                let mut cmd = Command::new(bin);
                cmd.args(["login", "status"]).env("PATH", &env.path);
                self.accounts.apply(&mut cmd, kind, Some(&account));
                let out = cmd.output().await.map_err(|e| e.to_string())?;
                let text = String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
                if !out.status.success() || text.to_lowercase().contains("not logged in") {
                    return Err(tr!("agent.err.codexLoggedOut", name = acc.name));
                }
            }
            _ => {}
        }
        let alias = self.check_alias(panel, &alias, None)?;
        let account = (account != crate::accounts::default_id(kind)).then_some(account);
        let mut member = Member { id: mid(), kind, alias: alias.clone(), model: model.filter(|m| !m.is_empty()), running_model: None, copy: None, account, cli_session_id: None, cost_usd: 0.0, status: MemberStatus::Idle, usage: Default::default(), context_used: 0, context_window: 0, seen: 0, mode, effort: None, running_effort: None, prompt: String::new(), guides: Default::default(), mcp: Default::default(), skills: Default::default(), rule_picks: Default::default(), roles: vec![], waiting_for: None, replied: 0, replied_at: 0, status_at: 0, busy_at: 0, context_estimated: false, bg_tasks: Vec::new(), bg_lost: Vec::new(), muted: false, temp_run: None, temp_task: None };
        // Checked again as it goes in: another add may have taken the name while this one waited.
        let member = self.with_ws(panel, |ws| {
            if ws.members.iter().any(|m| m.alias.eq_ignore_ascii_case(&alias)) {
                return Err(tr!("agent.err.duplicate", alias = alias));
            }
            if let Some((plan, roles)) = &temp {
                member.temp_run = Some(plan.clone()).filter(|p| !p.is_empty());
                member.roles = roles.clone();
                // What came before it isn't its to read.
                member.seen = ws.next_seq;
            }
            ws.members.push(member.clone());
            Ok(member)
        })?;
        self.rt(panel, |r| r.roster_version += 1);
        self.emit(json!({ "t": "ws_member", "panel": panel, "member": member }));
        // A run's or debate's own agent comes and goes quietly: its card says who it is, and a
        // line each in the chat pushed out what was being said.
        if temp.is_none() {
            let text = if mode == PermMode::default() { tr!("agent.joined", alias = alias) } else { tr!("agent.joinedMode", alias = alias, mode = mode.label()) };
            self.system(panel, &member.id, text, false);
        }
        Ok(member.id)
    }

    /// Lets this chat use files the human picked from their computer. One that is in the project
    /// after all comes back as its project path (nothing to grant); the others are granted and
    /// come back as canonical absolute paths. Missing files are left out.
    pub fn grant(&self, panel: &str, cwd: &str, paths: &[String]) -> Vec<String> {
        let root = std::fs::canonicalize(cwd).ok();
        let mut out = Vec::new();
        let mut granted = Vec::new();
        for p in paths.iter().filter_map(|p| std::fs::canonicalize(p).ok()).filter(|p| p.is_file()) {
            match root.as_ref().and_then(|r| p.strip_prefix(r).ok()) {
                Some(rel) => out.push(rel.to_string_lossy().to_string()),
                None => {
                    let s = p.to_string_lossy().to_string();
                    granted.push(s.clone());
                    out.push(s);
                }
            }
        }
        if !granted.is_empty() {
            self.with_ws(panel, |ws| {
                for p in granted {
                    if !ws.grants.contains(&p) {
                        ws.grants.push(p);
                    }
                }
            });
            self.mark_dirty(panel);
        }
        out
    }

    /// A file this chat may use: inside the project, or one the human granted.
    pub fn usable_file(&self, panel: &str, cwd: &str, path: &str) -> Option<std::path::PathBuf> {
        if std::path::Path::new(path).is_absolute() {
            let p = std::fs::canonicalize(path).ok()?;
            if std::fs::canonicalize(cwd).is_ok_and(|root| p.starts_with(root)) {
                return Some(p);
            }
            let s = p.to_string_lossy().to_string();
            return self.with_ws(panel, |ws| ws.grants.contains(&s)).then_some(p);
        }
        crate::files::resolve(cwd, path)
    }

    /// The chat's name, rules and usage limit. New rules reach each agent with its next message.
    pub fn set_chat_settings(&self, panel: &str, settings: crate::workspace::ChatSettings) {
        let mut settings = settings;
        settings.name = settings.name.trim().to_string();
        settings.rules = settings.rules.trim().to_string();
        settings.usage_limit = settings.usage_limit.filter(|p| (1..=100).contains(p));
        let changed_rules = self.with_ws(panel, |ws| {
            let changed = ws.settings.rules != settings.rules;
            ws.settings = settings.clone();
            changed
        });
        if changed_rules {
            self.rt(panel, |r| r.rules_version += 1);
        }
        self.emit(json!({ "t": "ws_settings", "panel": panel, "settings": settings }));
        self.mark_dirty(panel);
    }

    /// Renamed from its tab or the sidebar: the settings' name follows.
    pub fn rename_chat(&self, panel: &str, name: &str) {
        let settings = self.with_ws(panel, |ws| {
            ws.settings.name = name.to_string();
            ws.settings.clone()
        });
        self.emit(json!({ "t": "ws_settings", "panel": panel, "settings": settings }));
        self.mark_dirty(panel);
    }

    pub fn is_compacting(&self, panel: &str, member: &str) -> bool {
        self.rt(panel, |r| r.compacting.contains_key(member))
    }

    /// Has an idle agent summarise its own conversation (Claude's `/compact`, Codex's
    /// `thread/compact/start`) to free context. Rounds meanwhile go on without it; what it missed
    /// reaches it afterwards in a round of its own. Err: it can't now, nothing was begun; what goes
    /// wrong later is said in the chat.
    pub async fn compact(self: &Arc<Self>, panel: &str, member: &str, cwd: String) -> Result<(), String> {
        let m = self.compact_begin(panel, member, &cwd)?;
        // By itself: a summary (agents/fresh.rs) takes a minute or two, and who asked for it (the
        // window, whose next word may be to stop it) isn't to wait for that.
        let (hub, panel) = (self.clone(), panel.to_string());
        tokio::spawn(async move { hub.compact_run(&panel, &m, cwd).await });
        Ok(())
    }

    /// It is compacting from here on, before anything is waited for: no round is handed to it, though
    /// its process may take seconds to start (`compact_run`, to be called next).
    fn compact_begin(self: &Arc<Self>, panel: &str, member: &str, cwd: &str) -> Result<Member, String> {
        let m = self.with_ws(panel, |ws| ws.members.iter().find(|m| m.id == member).cloned()).ok_or_else(|| tr!("err.noAgent"))?;
        if m.cli_session_id.is_none() && m.status == MemberStatus::Idle {
            return Err(tr!("agent.err.nothingToCompact", alias = m.alias));
        }
        // A round on its way to it has its lock already, before it says it is at work.
        let free = m.status == MemberStatus::Idle && self.rt(panel, |r| {
            let free = !r.busy.contains(member) && !r.compacting.contains_key(member);
            if free {
                r.compacting.insert(member.to_string(), cwd.to_string());
                r.compact_starts.insert(member.to_string(), false);
            }
            free
        });
        if !free {
            return Err(tr!("agent.err.busyCompact", alias = m.alias));
        }
        self.update_member(panel, member, |x| x.status = MemberStatus::Compacting);
        Ok(m)
    }

    async fn compact_run(self: &Arc<Self>, panel: &str, m: &Member, cwd: String) {
        if self.compact_fresh(panel, m, &cwd).await {
            return;
        }
        let running = self.procs.lock().unwrap().contains_key(&(panel.to_string(), m.id.clone()));
        let up = if running {
            Ok(())
        } else {
            let cwd = self.member_dir(panel, &m.id).unwrap_or(cwd);
            let start = async {
                match m.kind {
                    AgentKind::Claude => self.spawn(panel, m, &cwd).await,
                    AgentKind::Codex => self.spawn_codex(panel, m, &cwd).await,
                    AgentKind::Acp => self.spawn_acp(panel, m, &cwd).await,
                }
            };
            // One that never comes up would keep it compacting for good: a stop waits for it too.
            match tokio::time::timeout(COMPACT_START, start).await {
                Ok(up) => up,
                Err(_) => {
                    self.kill(panel, &m.id).await;
                    Err(tr!("agent.err.compactStart", secs = COMPACT_START.as_secs()))
                }
            }
        };
        if !self.compact_up(panel, &m.id).await {
            return;
        }
        let sent = match (up, m.kind) {
            (Err(e), _) => Err(e),
            (_, AgentKind::Claude) => self.write(panel, &m.id, json!({ "type": "user", "message": { "role": "user", "content": [{ "type": "text", "text": "/compact" }] } })).await,
            (_, AgentKind::Codex) => {
                let rpc = self.procs.lock().unwrap().get(&(panel.to_string(), m.id.clone())).and_then(|p| p.codex.clone());
                match rpc {
                    Some(rpc) => rpc.compact(self, panel, &m.id).await,
                    None => Err("Codex is not running".into()),
                }
            }
            (_, AgentKind::Acp) => self.compact_acp(panel, &m.id).await,
        };
        if let Err(e) = sent {
            self.compact_done(panel, &m.id, None, Some(e)).await;
        }
    }

    /// Its process is there to compact. False: it was stopped while that started, and only now is
    /// there something to end (`interrupt`).
    async fn compact_up(self: &Arc<Self>, panel: &str, member: &str) -> bool {
        // It left the chat meanwhile: its process has no place in it.
        if !self.with_ws(panel, |ws| ws.members.iter().any(|m| m.id == member)) {
            self.kill(panel, member).await;
            return false;
        }
        if self.rt(panel, |r| r.compact_starts.remove(member)) != Some(true) {
            return self.is_compacting(panel, member);
        }
        self.kill(panel, member).await;
        self.compact_done(panel, member, None, Some(tr!("chat.stopped"))).await;
        false
    }

    /// The compact finished (or failed): say so, then give it what it missed.
    async fn compact_done(self: &Arc<Self>, panel: &str, member: &str, tokens: Option<(u64, u64)>, error: Option<String>) {
        self.compact_over(panel, member, tokens, error, None).await;
    }

    /// `said`: what the chat is told of one that went well, in place of the usual line.
    async fn compact_over(self: &Arc<Self>, panel: &str, member: &str, tokens: Option<(u64, u64)>, error: Option<String>, said: Option<String>) {
        let Some(cwd) = self.rt(panel, |r| {
            r.fresh_stops.remove(member);
            r.compacting.remove(member)
        }) else { return };
        // Claude's "after" count leaves out its system prompt and tools, so it reads far lower than
        // the context really is: what those took before (the context then, less the "before"
        // count) is added back. Codex says nothing of the size after. Either way the real figure
        // comes with the next reply; until then the sidebar says it's an estimate, or "compacted".
        self.update_member(panel, member, |m| {
            m.status = MemberStatus::Idle;
            if error.is_none() {
                m.context_used = tokens.map_or(0, |(before, after)| after + m.context_used.saturating_sub(before));
                m.context_estimated = true;
            }
        });
        if error.is_none() && said.is_none() {
            self.codex_compacted(panel, member);
        }
        let alias = self.alias_of(panel, member).unwrap_or_default();
        match (error, tokens) {
            (Some(e), _) => self.system(panel, member, tr!("agent.compactFailed", alias = alias, error = e), true),
            (None, Some((before, _))) => self.system(panel, member, tr!("agent.compacted", alias = alias, before = before), false),
            (None, None) if said.is_some() => self.system(panel, member, said.unwrap_or_default(), false),
            (None, None) => self.system(panel, member, tr!("agent.compactedPlain", alias = alias), false),
        }
        // What it missed meanwhile comes as a round of its own, so it never held anyone else's up.
        if self.rt(panel, |r| r.missed.remove(member) | r.pending.remove(member)) {
            // As what it missed was said.
            let parallel = self.rt(panel, |r| r.turn_parallel.get(member).copied()).unwrap_or_else(|| self.is_parallel(panel));
            self.queue_as(panel, Some(vec![member.to_string()]), cwd.clone(), None, parallel);
        }
        // No turn of its keeps files now: what waited for them goes.
        self.let_files_go(panel, member);
        self.pump(panel, &cwd).await;
    }

    /// The roles a member holds (roles.rs), as they are written now.
    pub fn member_roles(&self, panel: &str, member: &str) -> Vec<crate::roles::Role> {
        let ids = self.with_ws(panel, |ws| ws.members.iter().find(|m| m.id == member).map(|m| m.roles.clone())).unwrap_or_default();
        if ids.is_empty() {
            return vec![];
        }
        let Some(p) = self.project_lookup.get().and_then(|f| f(panel)) else { return vec![] };
        crate::roles::list(p.store()).into_iter().filter(|r| ids.contains(&r.id)).collect()
    }

    /// Whether a member's roles leave it only reading files.
    pub(crate) fn files_ro(&self, panel: &str, member: &str) -> bool {
        crate::roles::read_only(&self.member_roles(panel, member))
    }

    /// Whether a member's roles let it use one of Recursion's tools.
    pub fn tool_allowed(&self, panel: &str, member: &str, tool: &str) -> bool {
        if let Some(ok) = self.project_tool_ok(panel, member, tool) {
            return ok && (tool == "channel_post" || project::is_own(tool) || crate::roles::allows(&self.member_roles(panel, member), tool));
        }
        crate::roles::allows(&self.member_roles(panel, member), tool)
    }

    /// The human puts roles on an agent (none: as it always was). What its roles let it do with
    /// files reaches it when its process next starts, before its next turn.
    pub fn set_roles(&self, panel: &str, member: &str, roles: Vec<String>) -> Result<(), String> {
        let (alias, old) = self.with_ws(panel, |ws| ws.members.iter().find(|m| m.id == member).map(|m| (m.alias.clone(), m.roles.clone()))).ok_or_else(|| tr!("err.noAgent"))?;
        let mut roles = roles;
        roles.dedup();
        if roles == old {
            return Ok(());
        }
        self.update_member(panel, member, |m| m.roles = roles.clone());
        // The member list every agent is told shows roles: told again.
        self.rt(panel, |r| r.roster_version += 1);
        let store = self.project_lookup.get().and_then(|f| f(panel)).map(|p| p.store().to_string()).unwrap_or_default();
        let all = crate::roles::list(&store);
        let names: Vec<String> = roles.iter().filter_map(|id| all.iter().find(|r| &r.id == id).map(|r| r.name.clone())).collect();
        let line = if names.is_empty() { tr!("role.cleared", alias = alias) } else { tr!("role.set", alias = alias, roles = names.join(&tr!("common.listSep"))) };
        self.system(panel, "system", line, false);
        // Home's 任務 lists who holds each role, from every chat: told too.
        self.broadcast(json!({ "t": "workflows_changed" }));
        self.kick(panel);
        Ok(())
    }

    /// Changes what an agent may do without asking. Its process restarts (the conversation is
    /// resumed) so the next turn runs under the new mode; not while it is answering.
    pub async fn set_mode(&self, panel: &str, member: &str, mode: PermMode) -> Result<(), String> {
        let (alias, status, old) = self
            .with_ws(panel, |ws| ws.members.iter().find(|m| m.id == member).map(|m| (m.alias.clone(), m.status, m.mode)))
            .ok_or_else(|| tr!("err.noAgent"))?;
        if old == mode {
            return Ok(());
        }
        if status != MemberStatus::Idle {
            return Err(tr!("agent.err.busyMode", alias = alias));
        }
        self.update_member(panel, member, |m| m.mode = mode);
        self.kill(panel, member).await;
        self.system(panel, "system", tr!("agent.modeChanged", alias = alias, mode = mode.label()), false);
        Ok(())
    }

    /// Everything the agent's settings dialog sets, at once. A new model, effort or mode starts
    /// its process again before its next turn (see `Proc::spec`): now if it is idle, after its
    /// turn if it is answering. Its own rules reach it with its next turn.
    #[allow(clippy::too_many_arguments)]
    pub async fn agent_settings(&self, panel: &str, member: &str, alias: &str, model: Option<String>, effort: Option<String>, prompt: String, mode: PermMode, uses: crate::workspace::Uses) -> Result<(), String> {
        let crate::workspace::Uses { guides, mcp, skills, rule_picks } = uses;
        let model = model.filter(|s| !s.is_empty());
        let effort = effort.filter(|s| !s.is_empty());
        let old = self.with_ws(panel, |ws| ws.members.iter().find(|m| m.id == member).cloned()).ok_or_else(|| tr!("err.noAgent"))?;
        if alias.trim().trim_start_matches('@') != old.alias {
            self.rename_agent(panel, member, alias).await?;
        }
        let respawn = (model.clone(), effort.clone(), mode) != spec(&old);
        self.update_member(panel, member, |m| {
            m.model = model.clone();
            m.effort = effort.clone();
            m.mode = mode;
            m.prompt = prompt.trim().to_string();
            m.guides = guides.clone();
            m.mcp = mcp.clone();
            m.skills = skills.clone();
            m.rule_picks = rule_picks.clone();
        });
        if respawn && old.status == MemberStatus::Idle {
            self.kill(panel, member).await;
        }
        // One line for the whole change.
        let mut what = vec![];
        if model != old.model {
            what.push(model.as_ref().map(|x| tr!("agent.set.model", model = x)).unwrap_or_else(|| tr!("agent.set.modelDefault")));
        }
        if effort != old.effort {
            what.push(effort.as_ref().map(|x| tr!("agent.set.effort", effort = x)).unwrap_or_else(|| tr!("agent.set.effortDefault")));
        }
        if mode != old.mode {
            what.push(tr!("agent.set.mode", mode = mode.label()));
        }
        if guides != old.guides {
            what.push(tr!("agent.set.guides"));
        }
        if mcp != old.mcp {
            what.push(tr!("agent.set.mcp"));
        }
        if skills != old.skills {
            what.push("Skills".to_string());
        }
        if rule_picks != old.rule_picks {
            what.push(tr!("agent.set.rules"));
        }
        if prompt.trim() != old.prompt {
            what.push(tr!(if prompt.trim().is_empty() { "agent.set.promptRemoved" } else { "agent.set.prompt" }));
        }
        if !what.is_empty() {
            let alias = self.alias_of(panel, member).unwrap_or(old.alias);
            self.system(panel, "system", tr!("agent.settingsChanged", alias = alias, what = what.join(&tr!("common.listSep"))), false);
        }
        Ok(())
    }

    /// Normalize a proposed alias and make sure it is usable in this chat (`except`: the member being renamed).
    fn check_alias(&self, panel: &str, alias: &str, except: Option<&str>) -> Result<String, String> {
        let alias = alias.trim().trim_start_matches('@').to_string();
        if alias.is_empty() {
            return Err(tr!("agent.err.emptyAlias"));
        }
        if alias.chars().any(|c| !(c.is_alphanumeric() || c == '_' || c == '-')) {
            return Err(tr!("agent.err.badAlias"));
        }
        let dup = self.with_ws(panel, |ws| ws.members.iter().any(|m| Some(m.id.as_str()) != except && m.alias.eq_ignore_ascii_case(&alias)));
        if dup {
            return Err(tr!("agent.err.duplicate", alias = alias));
        }
        Ok(alias)
    }

    /// Everyone sees the new name from the next round on (the roster is re-sent). An idle agent's
    /// process is restarted so its own instructions ("You are @…") carry the new name too; its
    /// conversation is resumed, so nothing is lost.
    pub async fn rename_agent(&self, panel: &str, member: &str, alias: &str) -> Result<(), String> {
        let alias = self.check_alias(panel, alias, Some(member))?;
        let (old, idle) = self
            .with_ws(panel, |ws| {
                let m = ws.members.iter_mut().find(|m| m.id == member)?;
                let old = std::mem::replace(&mut m.alias, alias.clone());
                Some((old, m.status == MemberStatus::Idle))
            })
            .ok_or_else(|| tr!("err.noAgent"))?;
        if old == alias {
            return Ok(());
        }
        if idle {
            self.kill(panel, member).await;
        }
        self.rt(panel, |r| r.roster_version += 1);
        if let Some(m) = self.with_ws(panel, |ws| ws.members.iter().find(|m| m.id == member).cloned()) {
            self.emit(json!({ "t": "ws_member", "panel": panel, "member": m }));
        }
        self.system(panel, "system", tr!("agent.renamed", old = old, alias = alias), false);
        Ok(())
    }

    /// `cwd` is the chat's folder: if this agent was the last one answering, the round ends and
    /// any queued messages start the next one, as when an agent finishes.
    pub async fn remove_agent(self: &Arc<Self>, panel: &str, member: &str, cwd: Option<String>) {
        self.todo_release_all(panel, member);
        // Out of the chat before its process is stopped (that can take seconds): no round can
        // start for it meanwhile, and whatever waited for it is dropped. Stopped the other way
        // round, a round waiting for it started a fresh process during the stop, which then
        // talked on with no place in the chat (every Recursion tool: "unknown MCP key").
        let gone = self.with_ws(panel, |ws| {
            let gone = ws.members.iter().find(|m| m.id == member).cloned();
            ws.members.retain(|m| m.id != member);
            ws.told.remove(member);
            ws.handovers.remove(member);
            if let Some(g) = &gone {
                ws.former.insert(g.id.clone(), crate::workspace::FormerMember { alias: g.alias.clone(), kind: g.kind });
            }
            gone
        });
        self.rt(panel, |r| {
            r.roster_version += 1;
            r.forget(member);
        });
        self.inquiries_left(panel, member).await;
        self.kill(panel, member).await;
        // One started just before it left (its delivery was under way) goes too.
        if self.procs.lock().unwrap().contains_key(&(panel.to_string(), member.to_string())) {
            self.kill(panel, member).await;
        }
        // Gone on disk too: a run's agent that left must not come back after a restart.
        self.mark_dirty(panel);
        self.emit(json!({ "t": "ws_member_removed", "panel": panel, "member": member }));
        if let Some(g) = gone {
            if g.temp_run.is_none() {
                self.system(panel, "system", tr!("agent.left", alias = g.alias), false);
            }
            self.copy_left(panel, &g).await;
        }
        match cwd {
            Some(cwd) => self.pump(panel, &cwd).await,
            None => self.emit_round(panel),
        }
    }

    /// An agent to place `to` among its chat's (the order they are shown in; who answers first
    /// doesn't change). Everyone gets the new order.
    pub fn move_agent(&self, panel: &str, member: &str, to: usize) {
        let moved = self.with_ws(panel, |ws| {
            let i = ws.members.iter().position(|m| m.id == member)?;
            let m = ws.members.remove(i);
            ws.members.insert(to.min(ws.members.len()), m);
            Some(())
        });
        if moved.is_some() {
            self.emit(json!({ "t": "ws_order", "panel": panel, "members": self.with_ws(panel, |ws| ws.members.iter().map(|m| m.id.clone()).collect::<Vec<_>>()) }));
            self.mark_dirty(panel);
        }
    }

    /// A chat's own changes to its project's files, servers, Skills and rules.
    pub fn chat_overrides(&self, panel: &str) -> Value {
        self.with_ws(panel, |ws| json!({ "panel": panel, "guides": ws.settings.guides, "mcp": ws.settings.mcp, "skills": ws.settings.skills, "rule_picks": ws.settings.rule_picks }))
    }

    /// The layer above changed a row for everyone, these too: a chat's (`member` None) or an
    /// agent's own setting of `names` in `field` goes, so they follow the layer above again.
    /// A chat's or an agent's own changes to one list (`field`): `names` go (back to following
    /// the layer above), `set` are set (on or off).
    pub fn clear_overrides(&self, panel: &str, member: Option<&str>, field: &str, names: &[String], set: &crate::workspace::Overrides) -> Result<(), String> {
        let pick = |o: &mut crate::workspace::Overrides| {
            names.iter().for_each(|n| {
                o.remove(n);
            });
            o.extend(set.iter().map(|(k, v)| (k.clone(), *v)));
        };
        match member {
            Some(m) => {
                let mut ok = true;
                self.update_member(panel, m, |x| match field {
                    "guides" => pick(&mut x.guides),
                    "mcp" => pick(&mut x.mcp),
                    "skills" => pick(&mut x.skills),
                    "rule_picks" => pick(&mut x.rule_picks),
                    _ => ok = false,
                });
                if !ok {
                    return Err(format!("unknown field {field}"));
                }
            }
            None => {
                let mut s = self.with_ws(panel, |ws| ws.settings.clone());
                match field {
                    "guides" => pick(&mut s.guides),
                    "mcp" => pick(&mut s.mcp),
                    "skills" => pick(&mut s.skills),
                    "rule_picks" => pick(&mut s.rule_picks),
                    _ => return Err(format!("unknown field {field}")),
                }
                self.set_chat_settings(panel, s);
            }
        }
        Ok(())
    }

    /// A chat's agents as they are now (for keeping removed ones whole, see `restore_agents`).
    pub fn members_of(&self, panel: &str) -> Vec<Member> {
        self.with_ws(panel, |ws| ws.members.clone())
    }

    /// The chat's name as set, for the closed list.
    pub fn chat_name(&self, panel: &str) -> String {
        self.with_ws(panel, |ws| ws.settings.name.clone())
    }

    /// Removed agents back in their chat, as they were: same id, settings and conversation (it
    /// resumes on their next turn, which also brings them what was said while they were gone).
    /// A name taken meanwhile gets a number.
    pub fn restore_agents(&self, panel: &str, members: Vec<Member>) -> Result<(), String> {
        for mut m in members {
            if self.with_ws(panel, |ws| ws.members.iter().any(|x| x.id == m.id)) {
                continue;
            }
            let was = m.alias.clone();
            let mut n = 2;
            while self.check_alias(panel, &m.alias, None).is_err() {
                m.alias = format!("{was}{n}");
                n += 1;
            }
            m.status = MemberStatus::Idle;
            m.waiting_for = None;
            self.with_ws(panel, |ws| {
                ws.former.remove(&m.id);
                ws.members.push(m.clone());
            });
            self.rt(panel, |r| r.roster_version += 1);
            self.emit(json!({ "t": "ws_member", "panel": panel, "member": m }));
            let text = if m.alias == was { tr!("agent.back", alias = m.alias) } else { tr!("agent.backRenamed", old = was, alias = m.alias) };
            self.system(panel, &m.id, text, false);
        }
        self.mark_dirty(panel);
        Ok(())
    }

    /// What an agent just added is to have besides: it hasn't run yet, so nothing is restarted.
    pub fn add_more(&self, panel: &str, alias: &str, effort: Option<String>, prompt: String) {
        let effort = effort.filter(|e| !e.is_empty());
        if effort.is_none() && prompt.trim().is_empty() {
            return;
        }
        let alias = alias.trim().trim_start_matches('@').to_string();
        let member = self.with_ws(panel, |ws| {
            let m = ws.members.iter_mut().find(|m| m.alias.eq_ignore_ascii_case(&alias))?;
            (m.effort, m.prompt) = (effort, prompt.trim().to_string());
            Some(m.clone())
        });
        if let Some(m) = member {
            self.emit(json!({ "t": "ws_member", "panel": panel, "member": m }));
            self.mark_dirty(panel);
        }
    }

    /// The agents of `from`, as new ones in a chat that has none and where nothing was said: set up
    /// as those are, with no memory of what they did there.
    pub fn add_like(&self, panel: &str, from: &str) {
        let (all, master) = self.with_ws(from, |ws| (ws.members.clone(), ws.master.clone()));
        if panel == from || !self.members_of(panel).is_empty() {
            return;
        }
        for old in all.into_iter().filter(|m| m.temp_run.is_none() && m.temp_task.is_none()) {
            let was = old.id.clone();
            let Ok(new) = serde_json::from_value::<Member>(json!({
                "id": mid(), "kind": old.kind, "alias": old.alias, "model": old.model, "account": old.account, "mode": old.mode, "effort": old.effort,
                "prompt": old.prompt, "guides": old.guides, "mcp": old.mcp, "skills": old.skills, "rule_picks": old.rule_picks,
            })) else { continue };
            self.with_ws(panel, |ws| {
                if master.as_ref() == Some(&was) {
                    ws.master = Some(new.id.clone());
                }
                ws.members.push(new.clone());
            });
            self.rt(panel, |r| r.roster_version += 1);
            self.emit(json!({ "t": "ws_member", "panel": panel, "member": new }));
            self.system(panel, &new.id, tr!("agent.joined", alias = new.alias), false);
        }
        let master = self.with_ws(panel, |ws| ws.master.clone());
        self.emit(json!({ "t": "ws_master", "panel": panel, "master": master }));
        self.mark_dirty(panel);
    }

    /// The first usage window (5 hours, the week) an account has used `limit` percent of, and how
    /// much, as last reported; a window past its reset counts as fresh.
    fn over_limit(&self, account: &str, limit: u8) -> Option<(String, u32)> {
        let a = self.accounts.get(account)?;
        let now = now_ms() / 1000;
        a.usage
            .iter()
            .filter(|(k, _)| a.resets.get(*k).is_none_or(|r| *r > now))
            .find(|(_, u)| **u * 100.0 >= limit as f64)
            .map(|(k, u)| (k.clone(), (u * 100.0).round() as u32))
    }

    fn emit_round(&self, panel: &str) {
        self.emit(self.round_state(panel));
    }

    /// A muted member still answers what is asked of it by name since it last read: a run waking
    /// it for a task, or a poll it is a voter in (open still).
    fn called_while_muted(ws: &crate::workspace::Workspace, m: &Member) -> bool {
        ws.messages.iter().rev().take_while(|x| x.seq > m.seen).any(|x| match &x.body {
            Body::Run { woke: Some(w), .. } => *w == m.id,
            Body::Poll { poll } => ws.polls.iter().any(|p| p.id == *poll && p.status == crate::workspace::PollStatus::Open && p.voters.contains(&m.id)),
            _ => false,
        })
    }

    /// The agents messages go to: the muted ones aside (no one waits for them), but for one a
    /// run woke for a task.
    fn speakers(&self, panel: &str) -> Vec<String> {
        self.with_ws(panel, |ws| {
            ws.members
                .iter()
                .filter(|m| !(m.muted || m.temp_run.is_some()) || Self::called_while_muted(ws, m))
                .map(|m| m.id.clone())
                .collect()
        })
    }

    /// Who is answering, and each waiting batch with the agents it waits for.
    pub fn round_state(&self, panel: &str) -> Value {
        let members = self.speakers(panel);
        self.rt(panel, |r| json!({ "t": "ws_round", "panel": panel, "active": !r.busy.is_empty(), "waiting": r.waiting(&members), "cards": r.cards() }))
    }

    /// A human message. It is shown right away and goes out at once, unless the human is typing
    /// the next (then once they stop, see `typing`), when the agents it is for are free.
    #[allow(clippy::too_many_arguments)]
    pub async fn send(self: &Arc<Self>, panel: &str, text: String, cwd: String, via: Option<crate::workspace::DocVia>, reply_to: Option<&str>, reply_quote: Option<&str>, files: Vec<String>, refs: Vec<crate::workspace::OutputRef>, asks: Vec<String>, skill: Option<String>, spells: Vec<crate::workspace::SpellUse>, sel: Vec<crate::workspace::CodeSel>, doubts: &[u64]) -> Result<(), String> {
        self.send_to(panel, None, text, cwd, via, reply_to, reply_quote, files, refs, asks, skill, spells, sel, doubts).await
    }

    /// `send`, for `only` one agent whoever the text names: from its own box (Parallel).
    #[allow(clippy::too_many_arguments)]
    pub async fn send_to(self: &Arc<Self>, panel: &str, only: Option<&str>, text: String, cwd: String, via: Option<crate::workspace::DocVia>, reply_to: Option<&str>, reply_quote: Option<&str>, files: Vec<String>, refs: Vec<crate::workspace::OutputRef>, asks: Vec<String>, skill: Option<String>, spells: Vec<crate::workspace::SpellUse>, sel: Vec<crate::workspace::CodeSel>, doubts: &[u64]) -> Result<(), String> {
        if self.frozen(panel) {
            return Err(tr!("project.err.frozen"));
        }
        let text = text.trim().to_string();
        // Only files in the project, or picked from the computer (granted).
        let files: Vec<String> = files.into_iter().filter(|f| self.usable_file(panel, &cwd, f).is_some()).collect();
        // Only this chat's outputs.
        let refs: Vec<_> = self.with_ws(panel, |ws| refs.iter().filter_map(|r| ws.resolve_ref(r)).collect());
        if text.is_empty() && files.is_empty() && refs.is_empty() && sel.is_empty() {
            return Ok(());
        }
        let members: Vec<Member> = self.with_ws(panel, |ws| ws.members.clone());
        if members.is_empty() {
            return Err(tr!("err.noAgents"));
        }
        if only.is_some_and(|o| !members.iter().any(|m| m.id == o)) {
            return Err(tr!("err.noAgent"));
        }
        // What it quotes (`> ↩#12` blocks): each one answered in turn.
        let replies: Vec<crate::workspace::ReplyRef> = self.with_ws(panel, |ws| {
            crate::workspace::quote_blocks(&text)
                .into_iter()
                .filter_map(|(seq, quote)| {
                    let x = ws.messages.iter().find(|x| x.seq == seq)?;
                    let quote: String = quote.chars().take(crate::workspace::REPLY_QUOTE).collect();
                    let text = match &x.body {
                        Body::Text { text } => text.chars().take(crate::workspace::REPLY_EXCERPT).collect(),
                        Body::Doc { doc, title, .. } => format!("[document \"{title}\", id {doc}]").chars().take(crate::workspace::REPLY_EXCERPT).collect(),
                        _ => return None,
                    };
                    Some(crate::workspace::ReplyRef { msg: x.id.clone(), from: x.from.clone(), text, quote })
                })
                .collect()
        });
        // Named with @ (outside the quotes), or else the master, where there is one, whatever it quotes
        // (the one quoted may be the master of before), or else whoever wrote that, or else everyone.
        // In Parallel each has a box of its own: the one for everyone is for everyone, whatever it quotes.
        let mut targeted = mentions(&crate::workspace::without_quotes(&text), &members, None);
        if targeted.is_empty() && !self.is_parallel(panel) && self.master_of(panel).is_none() {
            // And whoever made a picture, video or sound it quotes (its owner, not everyone).
            let owners = self.with_ws(panel, |ws| media_owners(ws, &files, &refs));
            for from in replies.iter().map(|r| &r.from).chain(owners.iter()) {
                if members.iter().any(|x| &x.id == from) && !targeted.contains(from) {
                    targeted.push(from.clone());
                }
            }
        }
        if let Some(only) = only {
            targeted = vec![only.to_string()];
        }
        // Said to no one: the master's, when there is one.
        if targeted.is_empty() {
            targeted.extend(self.master_of(panel));
        }
        // One agent's own box says who it is for, even when it is the only one there.
        let all = only.is_none() && (targeted.is_empty() || targeted.len() == members.len());
        let mut m = msg("you", Body::Text { text }, false);
        m.replies = replies;
        m.to = if all { vec![] } else { targeted.clone() };
        m.files = files;
        m.refs = refs;
        m.asks = asks.into_iter().filter(|a| ASKS.contains(&a.as_str())).collect();
        m.spells = spells.into_iter().filter(|s| !s.name.trim().is_empty()).take(8).map(|s| crate::workspace::SpellUse { name: s.name.trim().chars().take(40).collect(), prompt: s.prompt.trim().chars().take(4000).collect() }).collect();
        // Only a Skill one of its agents has.
        m.skill = skill.filter(|s| members.iter().any(|x| self.member_skills(panel, &x.id).contains(s)));
        m.via = via;
        // A selection: where it is, and an excerpt (its first lines and last); the agents read
        // the file for the rest.
        let mut sel = sel.into_iter().map(|mut c| {
            c.text = excerpt(&c.text);
            c
        });
        m.sel = sel.next();
        m.sels = sel.collect();
        // The part of it selected, if one was: what exactly is being answered.
        let quote: String = reply_quote.map(str::trim).unwrap_or("").chars().take(crate::workspace::REPLY_QUOTE).collect();
        let answered = |x: &Message| {
            let text = match &x.body {
                Body::Text { text } => text.chars().take(crate::workspace::REPLY_EXCERPT).collect(),
                // A document's card: the reply is about that document, by its title and id.
                Body::Doc { doc, title, .. } => format!("[document \"{title}\", id {doc}]").chars().take(crate::workspace::REPLY_EXCERPT).collect(),
                _ => return None,
            };
            Some(crate::workspace::ReplyRef { msg: x.id.clone(), from: x.from.clone(), text, quote: quote.clone() })
        };
        m.reply_to = reply_to.and_then(|id| {
            let (here, away) = self.with_ws(panel, |ws| (ws.messages.iter().find(|x| x.id == id).map(answered), ws.recaps.clone()));
            // The Tasks page answers what was put away as a recap too.
            here.unwrap_or_else(|| away.iter().rev().filter(|r| !r.deleted).find_map(|r| {
                let all = crate::recaps::messages(&r.project, r.id).ok()?;
                all.iter().find(|x| x.id == id).and_then(answered)
            }))
        });
        let m = self.push_msg(panel, m);
        let marked = match &m.body {
            Body::Text { text } => self.doubts_in(panel, &m.id, text, doubts),
            _ => false,
        };
        if !marked {
            let to = (!all).then(|| targeted.clone());
            self.queue_as(panel, if all { None } else { Some(targeted) }, cwd.clone(), Some((m.id, m.seq)), m.parallel);
            self.preempt(panel, to, cwd).await;
        }
        Ok(())
    }

    /// The human is typing in the chat's box: what they sent last waits for what they type next.
    pub fn typing(&self, panel: &str) {
        self.rt(panel, |r| r.typing_at = crate::workspace::now_ms());
    }

    /// Something for the agents arrived (`targets` None = everyone): it joins the batch still in
    /// its merge window, or starts one; once the window passes the batch goes out when it can.
    fn queue_round(self: &Arc<Self>, panel: &str, targets: Option<Vec<String>>, cwd: String, msg: Option<(String, u64)>) {
        self.queue_as(panel, targets, cwd, msg, self.is_parallel(panel));
    }

    /// `queue_round`, in Parallel or not whatever the chat is in now.
    fn queue_as(self: &Arc<Self>, panel: &str, targets: Option<Vec<String>>, cwd: String, msg: Option<(String, u64)>, parallel: bool) {
        // A frozen chat (its project has a project agent): nothing wakes anyone in it.
        if self.frozen(panel) {
            return;
        }
        // In Parallel one for each agent: who is free starts, who isn't gets it after.
        let to: Vec<Option<HashSet<String>>> = match parallel {
            true => targets.unwrap_or_else(|| self.speakers(panel)).into_iter().map(|m| Some(HashSet::from([m]))).collect(),
            false => vec![targets.map(|t| t.into_iter().collect())],
        };
        let gen = self.rt(panel, |r| {
            r.cwd = cwd.clone();
            for to in to {
                let open = match parallel {
                    // With what it waits for already, unless something said in Normal came after.
                    true => r.queue.iter_mut().rev().find(|b| b.to.is_none() || b.to.as_ref().is_some_and(|t| t.iter().any(|m| to.as_ref().is_some_and(|x| x.contains(m))))).filter(|b| b.parallel),
                    false => r.queue.last_mut().filter(|b| b.open && !b.parallel),
                };
                match open {
                    Some(b) => b.add(to, msg.clone()),
                    None => r.queue.push(Batch { to, msgs: msg.clone().into_iter().collect(), open: true, parallel, given: HashSet::new(), hold: None, ask: None }),
                }
            }
            r.send_gen += 1;
            r.send_gen
        });
        self.emit_round(panel);
        let (hub, panel, cwd) = (self.clone(), panel.to_string(), cwd);
        let queued = crate::workspace::now_ms();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(MERGE_GRACE_MS)).await;
            // Typing the next one since this was sent: wait for it (until they stop a while).
            loop {
                let typed = hub.rt(&panel, |r| r.typing_at);
                let left = (typed > queued).then(|| (typed + MERGE_WINDOW_MS).saturating_sub(crate::workspace::now_ms())).unwrap_or(0);
                // In Parallel what is typed next may well be for another agent.
                if left == 0 || parallel {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(left)).await;
            }
            let closed = hub.rt(&panel, |r| {
                let current = r.send_gen == gen;
                if current {
                    r.queue.iter_mut().for_each(|b| b.open = false);
                }
                current
            });
            if closed {
                hub.pump(&panel, &cwd).await;
            }
        });
    }

    /// Takes back a human message still waiting in the queue: it leaves the chat and comes back
    /// to the human's box. One that has gone out to the agents can't be taken back.
    pub async fn unqueue(self: &Arc<Self>, panel: &str, msg: &str) -> Result<Message, String> {
        let (found, cwd) = self.rt(panel, |r| {
            let has = |b: &Batch| b.msgs.iter().any(|(id, _)| id == msg);
            // In Parallel some agent may have it already.
            let found = r.queue.iter().any(has) && !r.queue.iter().any(|b| b.given.contains(msg));
            if found {
                r.queue.retain_mut(|b| {
                    let had = has(b);
                    b.msgs.retain(|(id, _)| id != msg);
                    // Nothing of its own left to send: the batch goes too.
                    !had || !b.msgs.is_empty()
                });
            }
            (found, r.cwd.clone())
        });
        if !found {
            return Err(tr!("queue.alreadySent"));
        }
        let m = self.with_ws(panel, |ws| ws.messages.iter().find(|m| m.id == msg).cloned()).ok_or_else(|| tr!("queue.alreadySent"))?;
        self.remove_msgs(panel, &[msg.to_string()]);
        // What waited behind it may go now.
        self.pump(panel, &cwd).await;
        Ok(m)
    }

    /// The human spoke to a swarm's leader busy on a background turn (one only Recursion's lines
    /// started): that turn stops so the human is answered first, and the leader is woken again
    /// after to carry on with what it was on.
    async fn preempt(self: &Arc<Self>, panel: &str, to: Option<Vec<String>>, cwd: String) {
        let leads = self.with_ws(panel, |ws| ws.leads.iter().map(|l| l.member.clone()).chain(ws.master.clone().filter(|m| !ws.leads.iter().any(|l| &l.member == m))).filter(|l| ws.members.iter().any(|m| &m.id == l && m.status != MemberStatus::Idle)).collect::<Vec<_>>());
        for lead in leads.into_iter().filter(|l| to.as_ref().is_none_or(|t| t.contains(l))) {
            self.preempt_one(panel, lead, cwd.clone()).await;
        }
    }

    async fn preempt_one(self: &Arc<Self>, panel: &str, lead: String, cwd: String) {
        if !self.rt(panel, |r| r.bg.remove(&lead)) {
            return;
        }
        self.interrupt(panel, &lead).await;
        let plan = self.with_ws(panel, |ws| ws.messages.iter().rev().find_map(|m| match &m.body {
            Body::Run { plan, woke: Some(w), .. } if *w == lead => Some(plan.clone()),
            _ => None,
        }));
        if let Some(plan) = plan {
            let asked = plan.starts_with("ask:");
            let brief = if asked { "The human's message came first and stopped what you were doing with an agent's answer. Answer them, then carry on with that, unless what they said changes it." } else { "The human's message came first and stopped what you were doing for the swarm. Answer them, then carry on with what you were on (read the plan: a task handed in to review, a question, a hold)." }.to_string();
            let m = self.push_msg(panel, msg("system", Body::Run { plan, task: None, text: if asked { String::new() } else { tr!("swarm.resume") }, woke: Some(lead.clone()), brief }, false));
            self.queue_round(panel, Some(vec![lead]), cwd, Some((m.id, m.seq)));
        }
    }

    /// "Interrupt and send now": everything waiting goes out at once, taking its agents' locks
    /// by force. Only those agents are interrupted; the others keep answering.
    pub async fn send_now(self: &Arc<Self>, panel: &str, cwd: String) {
        let members = self.speakers(panel);
        let needs = self.rt(panel, |r| r.force(&members));
        let answering: Vec<String> = self.with_ws(panel, |ws| ws.members.iter().filter(|m| m.status != MemberStatus::Idle && needs.contains(&m.id)).map(|m| m.id.clone()).collect());
        for m in answering {
            self.interrupt(panel, &m).await;
        }
        self.pump(panel, &cwd).await;
    }

    /// Send every waiting batch whose agents are all free and that no earlier waiting batch
    /// needs one of: it takes their locks.
    async fn pump(self: &Arc<Self>, panel: &str, cwd: &str) {
        // An agent with its own copy ended its turn there: the others' folder is the project's.
        let cwd = &self.home(panel, cwd);
        let members = self.speakers(panel);
        let terms = self.terms(panel, cwd);
        let (go, mut released) = self.rt(panel, |r| {
            let go = r.release_on(&members, &terms);
            go.iter().for_each(|m| *r.handed.entry(m.clone()).or_default() += 1);
            (go, std::mem::take(&mut r.released))
        });
        self.holds_shown(panel);
        // Recursion's own wakes waiting behind for no one but agents going now go with them: one
        // turn reads them all (three hand-ins in a row are one wake, not three). A human's message
        // keeps its own turn.
        if !go.is_empty() {
            let waiting: Vec<(usize, Vec<String>, Vec<String>)> = self.rt(panel, |r| r.queue.iter().enumerate().filter(|(_, b)| !b.open && b.hold.is_none() && b.needs(&members).iter().all(|m| r.turn_parallel.get(m) == Some(&b.parallel))).map(|(i, b)| (i, b.needs(&members), b.msgs.iter().map(|(id, _)| id.clone()).collect())).collect());
            let wakes: Vec<usize> = self.with_ws(panel, |ws| {
                waiting.iter().filter(|(_, needs, ids)| !needs.is_empty() && needs.iter().all(|m| go.contains(m)) && ids.iter().all(|id| ws.messages.iter().any(|m| &m.id == id && matches!(m.body, Body::Run { .. })))).map(|(i, _, _)| *i).collect()
            });
            let more = self.rt(panel, |r| wakes.iter().rev().flat_map(|&i| r.queue.remove(i).msgs.into_iter().map(|(id, _)| id)).collect::<Vec<_>>());
            released.extend(more);
        }
        // Only Recursion's lines in what goes out: those turns are background ones.
        let bg = !released.is_empty() && self.with_ws(panel, |ws| released.iter().all(|id| ws.messages.iter().any(|m| &m.id == id && matches!(m.body, Body::Run { .. } | Body::Inquiry { .. }))));
        self.inquiries_out(panel, &released);
        self.rt(panel, |r| {
            for m in &go {
                if bg { r.bg.insert(m.clone()) } else { r.bg.remove(m) };
            }
        });
        self.arrive(panel, &released);
        self.came_late(panel, &released, &go);
        self.emit_round(panel);
        self.look_if_kept(panel);
        // (Each is handed its turn in turn: those after aren't taken for idle with a lock meanwhile.)
        let _on_way: Vec<ends::Transit> = go.iter().map(|m| self.transit(panel, m, "handed")).collect();
        for t in go {
            self.trigger(panel, &t, cwd).await;
        }
    }

    /// Deliver to an agent now, or after its in-flight (interrupted) turn ends.
    async fn trigger(self: &Arc<Self>, panel: &str, member: &str, cwd: &str) {
        let _on_way = self.transit(panel, member, "trigger");
        let Some(m) = self.with_ws(panel, |ws| ws.members.iter().find(|m| m.id == member).cloned()) else { return };
        if m.status != MemberStatus::Idle {
            self.rt(panel, |r| r.pending.insert(member.to_string()));
            return;
        }
        // Something new for it: that it was stopped before is over, whether it can begin or not.
        self.rt(panel, |r| r.stuck.halted.remove(member));
        // Muted: it sits out (and reads what it missed once it may speak again), unless a run woke
        // it for a task, which it does out of the chat's sight, or a poll asks for its vote.
        // An agent added for a workflow run likewise: it does its run's tasks, nothing else.
        if (m.muted || m.temp_run.is_some()) && !self.with_ws(panel, |ws| Self::called_while_muted(ws, &m)) {
            spawn_member_done(self.clone(), panel.to_string(), member.to_string(), cwd.to_string());
            return;
        }
        // Its account needs a new login: starting it would only fail. It is left out of this
        // round (it reads what it missed once logged in again), with one card per chat to say so.
        let account = self.accounts.resolve(m.kind, m.account.as_deref());
        let (expired, cleared) = self.accounts.check_expired(&account);
        if cleared {
            self.emit_accounts();
        }
        if expired {
            let carded = self.with_ws(panel, |ws| ws.messages.iter().any(|x| matches!(&x.body, Body::Relogin { account: a, resolved: false, .. } if *a == account)));
            if !carded {
                let name = self.accounts.get(&account).map(|a| a.name).unwrap_or_default();
                self.push_msg(panel, msg(&m.id, Body::Relogin { account, name, text: tr!("acct.expiredSkip", alias = m.alias), resolved: false }, false));
            }
            spawn_member_done(self.clone(), panel.to_string(), member.to_string(), cwd.to_string());
            return;
        }
        // Its account is past the chat's usage limit: it sits out (and reads what it missed once
        // the window resets), saying so once each time it gets there.
        let over = self.with_ws(panel, |ws| ws.settings.usage_limit).and_then(|limit| self.over_limit(&account, limit).map(|w| (limit, w)));
        let was = self.rt(panel, |r| if over.is_some() { !r.limited.insert(member.to_string()) } else { !r.limited.remove(member) });
        if let Some((limit, (window, pct))) = over {
            if !was {
                self.system(panel, &m.id, tr!("chat.usageSkip", alias = m.alias, window = tr!(&format!("limit.{window}")), pct = pct, limit = limit), false);
            }
            spawn_member_done(self.clone(), panel.to_string(), member.to_string(), cwd.to_string());
            return;
        }
        match self.deliver(panel, &m, cwd).await {
            Ok(true) => {}
            // Nothing new for it after all: it doesn't keep its lock.
            Ok(false) => spawn_member_done(self.clone(), panel.to_string(), member.to_string(), cwd.to_string()),
            Err(e) => {
                self.system(panel, &m.id, e, true);
                self.update_member(panel, &m.id, |m| m.status = MemberStatus::Idle);
                spawn_member_done(self.clone(), panel.to_string(), member.to_string(), cwd.to_string());
            }
        }
    }

    /// An agent finished (or failed) its answer: its lock is free for whatever waits on it.
    async fn member_done(self: &Arc<Self>, panel: &str, member: &str, cwd: &str) {
        self.inquiries_dropped(panel, member);
        self.let_files_go(panel, member);
        // Its files going frees what waits for them too, and its lock may have been taken from it
        // already ("Interrupt and send"): what waits is looked at whatever it had.
        self.rt(panel, |r| r.busy.remove(member));
        self.pump(panel, cwd).await;
        // A 👎 it never came to in its turn.
        if let Err(e) = Box::pin(self.step_wake(panel, member, cwd.to_string())).await {
            tracing::warn!(panel, error = e, "sending an agent back to a step");
        }
    }

    /// Called when an agent's turn ends: hide [PASS], then either re-deliver (it was interrupted
    /// by a forced send) or free its lock. @mentions never wake anyone.
    async fn turn_ended(self: &Arc<Self>, panel: String, member: String, text: String, text_ids: Vec<String>, cwd: String) {
        let _winding = self.transit(&panel, &member, "turn_ended");
        self.keep_copy(&panel, &member).await;
        let own = cwd;
        let cwd = self.home(&panel, &own);
        // A swarm's leader quiet again: it may be through, once its plans are (swarm_settle).
        if self.is_lead(&panel, &member) {
            self.kick(&panel);
        }
        self.turn_finished(&panel, &member);
        self.lone_about(&panel, &text_ids);
        let text = about::take(&text).map(|(t, _)| t.to_string()).unwrap_or(text);
        let marked = text_ids.first().is_some_and(|first| self.take_reply_marker(&panel, first).is_some());
        // Said after words on the way, the answer opens with the marker in a later message.
        for id in text_ids.iter().skip(1) {
            if self.with_ws(&panel, |ws| ws.messages.iter().any(|x| x.id == *id && matches!(&x.body, Body::Text { text } if parse_reply_marker(text).is_some()))) {
                self.take_reply_marker(&panel, id);
            }
        }
        let text = if marked { parse_reply_marker(&text).map(|(_, rest)| rest.to_string()).or_else(|| leading_quote(&text).map(|(_, rest)| rest.to_string())).unwrap_or(text) } else { text };
        let trimmed = text.trim();
        let passed = trimmed == "[PASS]" || (trimmed.starts_with("[PASS]") && trimmed.len() < 40);
        if passed {
            self.remove_msgs(&panel, &text_ids);
            let alias = self.with_ws(&panel, |ws| ws.members.iter().find(|m| m.id == member).map(|m| m.alias.clone())).unwrap_or_default();
            if !self.rt(&panel, |r| r.reminding.contains(&member)) {
                self.system(&panel, &member, tr!("agent.passed", alias = alias), false);
            }
        }
        if !passed {
            self.share_mentioned_files(&panel, &member, &text, &own, &cwd);
        }
        let again = self.rt(&panel, |r| r.pending.remove(&member));
        self.inquiries_answered(&panel, &member, &text, passed, again);
        if !again {
            let needs = self.with_ws(&panel, |ws| ws.messages.iter().any(|m| text_ids.contains(&m.id) && m.about.as_ref().is_some_and(|a| !a.needs.is_empty())));
            self.list_left(&panel, &member, needs);
            self.auto_turn_ended(&panel, &member, &cwd);
        }
        if again {
            self.trigger(&panel, &member, &cwd).await;
        } else {
            self.member_done(&panel, &member, &cwd).await;
            self.room_after_turn(&panel, &member, &cwd);
        }
    }

    /// Files of the project a reply names that are for the human (data, documents, pictures, not
    /// code) go into the chat's materials as that agent's, as if it had shared them: the human
    /// finds them there without the agent having to know to.
    /// `cwd`: where it works, `home`: the project's folder (its own copy is inside it).
    fn share_mentioned_files(&self, panel: &str, member: &str, text: &str, cwd: &str, home: &str) {
        const KINDS: &[&str] = &["csv", "tsv", "xlsx", "xls", "pdf", "png", "jpg", "jpeg", "gif", "webp", "svg", "json", "md", "txt", "docx", "pptx"];
        let root = std::path::Path::new(cwd);
        let mut seen = HashSet::new();
        for raw in text.split(|c: char| c.is_whitespace() || "`'\"()[]<>,;|*".contains(c)) {
            let p = raw.trim_end_matches(['.', ':', '!', '?']).trim_start_matches("./");
            let Some((_, ext)) = p.rsplit_once('.') else { continue };
            if !KINDS.contains(&ext.to_ascii_lowercase().as_str()) || p.contains("://") || !seen.insert(p.to_string()) {
                continue;
            }
            // Inside the project, said as relative or as absolute.
            let full = if std::path::Path::new(p).is_absolute() { std::path::PathBuf::from(p) } else { root.join(p) };
            let (Ok(full), Ok(root)) = (full.canonicalize(), root.canonicalize()) else { continue };
            let Ok(rel) = full.strip_prefix(&root) else { continue };
            if !full.is_file() {
                continue;
            }
            let home = std::path::Path::new(home).canonicalize().unwrap_or(root.clone());
            let rel = full.strip_prefix(&home).unwrap_or(rel).to_string_lossy().to_string();
            let name = full.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or(rel.clone());
            // The project's own guidance, which agents name all the time, isn't something made for the human.
            if ["AGENTS.md", "AGENTS.override.md", "CLAUDE.md", "CLAUDE.local.md", "README.md"].contains(&name.as_str()) {
                continue;
            }
            // Already there (shared, or named before): the same card, not another.
            let known = self.with_ws(panel, |ws| ws.artifacts.iter().any(|a| a.kind == crate::workspace::ArtifactKind::File && a.target == rel && !a.removed));
            if !known {
                self.record_artifact(panel, crate::workspace::ArtifactKind::File, &rel, &name, member);
            }
        }
    }

    /// An agent's reply that opens with `↩#12` answers message #12: drop the marker from the text
    /// and record the reply, so the chat shows the quote. Returns the number it pointed at.
    fn take_reply_marker(&self, panel: &str, msg_id: &str) -> Option<u64> {
        let m = self.with_ws(panel, |ws| ws.messages.iter().find(|x| x.id == msg_id).cloned())?;
        let Body::Text { text } = &m.body else { return None };
        // `↩#12`, or failing that a leading `>` quote of an earlier message's words.
        let (target, rest) = match parse_reply_marker(text) {
            Some((seq, rest)) => (self.with_ws(panel, |ws| ws.messages.iter().find(|x| x.seq == seq && x.id != m.id).cloned()), rest),
            None => {
                let (quote, rest) = leading_quote(text)?;
                let found = self.with_ws(panel, |ws| {
                    ws.messages.iter().rev().filter(|x| x.id != m.id && x.seq < m.seq).find(|x| matches!(&x.body, Body::Text { text } if squash(text).contains(&quote))).cloned()
                })?;
                (Some(found), rest)
            }
        };
        let seq = target.as_ref().map(|x| x.seq).unwrap_or(0);
        let reply = target.and_then(|x| match &x.body {
            Body::Text { text } => Some(crate::workspace::ReplyRef { msg: x.id.clone(), from: x.from.clone(), text: text.chars().take(crate::workspace::REPLY_EXCERPT).collect(), quote: String::new() }),
            _ => None,
        });
        let rest = rest.to_string();
        self.update_msg(panel, msg_id, |x| {
            x.body = Body::Text { text: rest };
            x.reply_to = reply;
        });
        Some(seq)
    }

    async fn interrupt_all(self: &Arc<Self>, panel: &str) {
        let members: Vec<String> = self.with_ws(panel, |ws| ws.members.iter().filter(|m| m.status != MemberStatus::Idle || !m.bg_tasks.is_empty()).map(|m| m.id.clone()).collect());
        // At once: one slow to answer doesn't keep the others going.
        futures_util::future::join_all(members.iter().map(|m| self.interrupt(panel, m))).await;
    }

    /// Stop one agent's turn; the others keep going.
    pub async fn stop_member(self: &Arc<Self>, panel: &str, member: &str) {
        let Some(alias) = self.with_ws(panel, |ws| ws.members.iter().find(|m| m.id == member && (m.status != MemberStatus::Idle || !m.bg_tasks.is_empty())).map(|m| m.alias.clone())) else {
            return;
        };
        self.rt(panel, |r| r.pending.remove(member));
        self.steps_dropped(panel, member);
        self.inquiries_stopped(panel, Some(member)).await;
        self.interrupt(panel, member).await;
        self.system(panel, "system", &tr!("agent.stopped", alias = alias), false);
    }

    /// Mute one agent (`member`), or all of them, or let them speak again. One muted while it
    /// answers finishes that answer; what the human sends meanwhile doesn't wait for it. One let
    /// speak again doesn't answer at once, but reads what it missed on its next turn.
    pub async fn mute(self: &Arc<Self>, panel: &str, member: Option<&str>, on: bool, cwd: String) -> Result<(), String> {
        let changed: Vec<String> = self.with_ws(panel, |ws| {
            let mut out = Vec::new();
            for m in ws.members.iter_mut().filter(|m| member.is_none_or(|x| m.id == x) && m.muted != on) {
                m.muted = on;
                out.push(format!("@{}", m.alias));
            }
            out
        });
        if member.is_some() && changed.is_empty() && !self.with_ws(panel, |ws| ws.members.iter().any(|m| Some(m.id.as_str()) == member)) {
            return Err(tr!("err.noMember"));
        }
        if changed.is_empty() {
            return Ok(());
        }
        self.mark_dirty(panel);
        self.emit(self.snapshot(panel));
        self.system(panel, "system", &tr!(if on { "agent.muted" } else { "agent.unmuted" }, who = changed.join(" ")), false);
        // What waited for a muted one goes now.
        self.pump(panel, &cwd).await;
        Ok(())
    }

    /// Interrupt one agent's turn, killing it if it doesn't stop within a few seconds.
    async fn interrupt(self: &Arc<Self>, panel: &str, member: &str) {
        let member = member.to_string();
        // Compacting: stopped, its process goes, and the compact ends here (said to have stopped);
        // what it missed meanwhile goes to it then, as when a compact ends (else it would wait
        // for an end that never comes, and the agent not hear what is sent to it).
        if self.is_compacting(panel, &member) {
            // (Its process still starts: it is ended once it is there, `compact_up`; what waits for
            // it would start another beside it.)
            if self.rt(panel, |r| r.compact_starts.get_mut(&member).map(|stop| *stop = true)).is_some() {
                return;
            }
            self.kill(panel, &member).await;
            self.compact_done(panel, &member, None, Some(tr!("chat.stopped"))).await;
            return;
        }
        let turn = self.rt(panel, |r| r.turns_started.get(&member).copied().unwrap_or(0));
        let rpc = self.procs.lock().unwrap().get(&(panel.to_string(), member.clone())).and_then(|p| p.codex.clone());
        let acp = self.procs.lock().unwrap().get(&(panel.to_string(), member.clone())).and_then(|p| p.acp.clone());
        // No turn id: between turns, or a turn just handed over that Codex hasn't given an id
        // yet. There is nothing to interrupt: the process goes (the commands it left running
        // in the background stop only with it). A turn just begun goes with it, and nothing
        // will say it ended: it ends here, or the agent would stay answering, its lock held,
        // and never hear the next message.
        if acp.is_none() && rpc.as_ref().is_some_and(|rpc| rpc.turn_id.lock().unwrap().is_none()) {
            self.kill(panel, &member).await;
            if self.with_ws(panel, |ws| ws.members.iter().any(|m| m.id == member && m.status != MemberStatus::Idle)) {
                ends::spawn_turn_over(self.clone(), panel.to_string(), member.clone(), self.rt(panel, |r| r.cwd.clone()));
            }
            return;
        }
        if self.with_ws(panel, |ws| ws.members.iter().any(|m| m.id == member && m.status != MemberStatus::Idle)) {
            self.rt(panel, |r| r.stopped.insert(member.clone()));
        }
        let watch = (self.clone(), panel.to_string(), member.clone());
        // Counted from the stop, not from its answer: one that never answers is stopped as soon.
        tokio::spawn(async move {
            let (hub, panel, member) = watch;
            tokio::time::sleep(STOP_WAIT).await;
            // Still in the turn it was told to stop: a turn begun since (what was waiting,
            // delivered once it stopped) is left alone.
            let same = hub.rt(&panel, |r| r.turns_started.get(&member).copied().unwrap_or(0) == turn);
            let busy = hub.with_ws(&panel, |ws| ws.members.iter().any(|m| m.id == member && m.status != MemberStatus::Idle));
            // Background work that didn't stop when asked (Codex's from an earlier turn) goes with its process.
            let bg = hub.with_ws(&panel, |ws| ws.members.iter().any(|m| m.id == member && !m.bg_tasks.is_empty()));
            if bg && !busy && same {
                hub.kill(&panel, &member).await;
            }
            if busy && same {
                hub.kill(&panel, &member).await;
                // Its end may have come while it was being ended, and been seen to: not twice.
                let same = hub.rt(&panel, |r| r.turns_started.get(&member).copied().unwrap_or(0) == turn);
                let busy = hub.with_ws(&panel, |ws| ws.members.iter().any(|m| m.id == member && m.status != MemberStatus::Idle));
                if same && busy {
                    hub.cut_short(&panel, &member);
                    hub.think_over(&panel, &member);
                    // It never reported the end of its turn: it ends here.
                    ends::spawn_turn_over(hub.clone(), panel.clone(), member.clone(), hub.rt(&panel, |r| r.cwd.clone()));
                }
            }
        });
        match (rpc, acp) {
            (_, Some(acp)) => acp.interrupt(self, panel, &member).await,
            // Its answer isn't waited for longer than that: what comes after the stop goes on.
            (Some(rpc), None) => drop(tokio::time::timeout(STOP_WAIT, rpc.interrupt(self, panel, &member)).await),
            (None, None) => {
                let _ = self.write(panel, &member, json!({ "type": "control_request", "request_id": mid(), "request": { "subtype": "interrupt" } })).await;
                // Stopping it stops what it left running in the background too.
                let tasks: Vec<String> = self.with_ws(panel, |ws| ws.members.iter().find(|m| m.id == member).map(|m| m.bg_tasks.iter().map(|t| t.id.clone()).collect())).unwrap_or_default();
                for id in tasks {
                    let _ = self.write(panel, &member, json!({ "type": "control_request", "request_id": mid(), "request": { "subtype": "stop_task", "task_id": id } })).await;
                }
            }
        }
    }

    /// One of its questions was answered: it goes on, unless it asked for more. True if it still waits.
    fn answered(&self, panel: &str, member: &str) -> bool {
        let still = self.perms.lock().unwrap().values().any(|p| p.panel == panel && p.member == member);
        self.update_member(panel, member, |m| {
            m.status = if still { MemberStatus::WaitingPermission } else { MemberStatus::Thinking };
            m.waiting_for = None;
        });
        still
    }

    pub async fn decide(&self, request_id: &str, decision: &str) -> Result<(), String> {
        let p = self.perms.lock().unwrap().remove(request_id).ok_or_else(|| tr!("perm.err.gone"))?;
        if let (Some(rpc_id), Some(options)) = (p.codex_request.clone(), p.acp_options.clone()) {
            let (state, result) = acp::permission_answer(&options, decision);
            self.write(&p.panel, &p.member, json!({ "jsonrpc": "2.0", "id": rpc_id, "result": result })).await?;
            self.update_msg(&p.panel, &p.msg_id, |m| {
                if let Body::Permission { state: s, .. } = &mut m.body {
                    *s = state;
                }
            });
            self.answered(&p.panel, &p.member);
            return Ok(());
        }
        if let Some(rpc_id) = p.codex_request.clone() {
            let (state, d) = match decision {
                "deny" => (PermState::Denied, "decline"),
                "always" => (PermState::AlwaysAllowed, "acceptForSession"),
                _ => (PermState::Allowed, "accept"),
            };
            self.write(&p.panel, &p.member, json!({ "jsonrpc": "2.0", "id": rpc_id, "result": { "decision": d } })).await?;
            self.update_msg(&p.panel, &p.msg_id, |m| {
                if let Body::Permission { state: s, .. } = &mut m.body {
                    *s = state;
                }
            });
            let still = self.answered(&p.panel, &p.member);
            if !still {
                self.auto_member_asks(&p.panel, &p.member, None);
            }
            return Ok(());
        }
        let (state, response) = match decision {
            "deny" => (PermState::Denied, json!({ "behavior": "deny", "message": "The user denied this action." })),
            "always" => {
                let rules: Vec<Value> = p.suggestions.as_array().map(|a| a.iter().filter(|s| s["type"] == "addRules").cloned().collect()).unwrap_or_default();
                (PermState::AlwaysAllowed, json!({ "behavior": "allow", "updatedInput": p.input, "updatedPermissions": rules }))
            }
            _ => (PermState::Allowed, json!({ "behavior": "allow", "updatedInput": p.input })),
        };
        self.write(&p.panel, &p.member, json!({ "type": "control_response", "response": { "subtype": "success", "request_id": request_id, "response": response } })).await?;
        self.update_msg(&p.panel, &p.msg_id, |m| {
            if let Body::Permission { state: s, .. } = &mut m.body {
                *s = state;
            }
        });
        let still = self.answered(&p.panel, &p.member);
        if !still {
            self.auto_member_asks(&p.panel, &p.member, None);
        }
        Ok(())
    }

    /// Stop everything: interrupt agents, end the round, drop queued messages' delivery.
    pub async fn stop(self: &Arc<Self>, panel: &str) {
        let all: Vec<String> = self.with_ws(panel, |ws| ws.members.iter().map(|m| m.id.clone()).collect());
        all.iter().for_each(|m| self.steps_dropped(panel, m));
        self.inquiries_stopped(panel, None).await;
        self.interrupt_all(panel).await;
        self.rt(panel, |r| {
            r.pending.clear();
            r.busy.clear();
            r.writes.clear();
            r.queue.clear();
            r.send_gen += 1;
        });
        self.emit_round(panel);
        self.system(panel, "system", tr!("chat.stopped"), false);
    }

    /// Panel closed or switched to another kind: stop agents, optionally drop the transcript.
    pub async fn close_panel(&self, panel: &str, delete: bool) {
        // A draft waiting to be looked over is saved: no one is in the chat to look at it now.
        if !delete {
            self.recap_save_waiting(panel);
        }
        let members: Vec<String> = self.procs.lock().unwrap().keys().filter(|(p, _)| p == panel).map(|(_, m)| m.clone()).collect();
        for m in members {
            self.kill(panel, &m).await;
        }
        if delete {
            self.workspaces.lock().unwrap().remove(panel);
            self.dirty.lock().unwrap().remove(panel);
            Workspace::delete(panel);
        }
    }

    /// `save`: not when another daemon has the chats now.
    pub async fn shutdown(&self, save: bool) {
        let keys: Vec<(String, String)> = self.procs.lock().unwrap().keys().cloned().collect();
        // All at once: each may take a few seconds to end its background work.
        futures_util::future::join_all(keys.iter().map(|(p, m)| self.kill(p, m))).await;
        if save {
            self.flush();
        }
    }

    // ---------- process plumbing ----------

    async fn kill(&self, panel: &str, member: &str) {
        self.kill_that(panel, member, None).await;
    }

    /// (With a generation: that process only, not one started since.)
    async fn kill_that(&self, panel: &str, member: &str, generation: Option<u64>) {
        let proc = {
            let (mut procs, key) = (self.procs.lock().unwrap(), (panel.to_string(), member.to_string()));
            if generation.is_some_and(|g| procs.get(&key).is_none_or(|p| p.generation != g)) {
                return;
            }
            procs.remove(&key)
        };
        if let Some(p) = proc {
            let mut child = p.child.lock().await;
            #[cfg(target_os = "linux")]
            let walled = child.id().filter(|_| p.hold.is_some()).map(|pid| boxed::inside(pid as i32)).unwrap_or_default();
            // Asked first: Claude then ends the background commands it started. Killed outright,
            // it leaves them running with no one to stop them (each is in a process group of its own).
            #[cfg(unix)]
            if let Some(pid) = child.id() {
                // (In a sandbox, the agent itself: bubblewrap would end at once and pass nothing on.)
                #[cfg(target_os = "linux")]
                let asked = boxed::ask(&walled);
                #[cfg(not(target_os = "linux"))]
                let asked = false;
                if !asked {
                    unsafe { libc::kill(pid as i32, libc::SIGTERM) };
                }
                if tokio::time::timeout(std::time::Duration::from_secs(3), child.wait()).await.is_err() {
                    let _ = child.kill().await;
                }
            }
            #[cfg(not(unix))]
            let _ = child.kill().await;
            #[cfg(target_os = "linux")]
            boxed::end(walled);
            drop(child);
            if self.with_ws(panel, |ws| ws.members.iter().any(|m| m.id == member && !m.bg_tasks.is_empty())) {
                self.update_member(panel, member, Member::lose_bg_tasks);
            }
            self.bg_gone(panel, member);
        }
        let stale: Vec<String> = self.perms.lock().unwrap().iter().filter(|(_, v)| v.panel == panel && v.member == member).map(|(k, _)| k.clone()).collect();
        for k in stale {
            if let Some(p) = self.perms.lock().unwrap().remove(&k) {
                self.update_msg(&p.panel, &p.msg_id, |m| {
                    if let Body::Permission { state, .. } = &mut m.body {
                        *state = PermState::Denied;
                    }
                });
            }
        }
    }

    async fn write(&self, panel: &str, member: &str, v: Value) -> Result<(), String> {
        let stdin = self.procs.lock().unwrap().get(&(panel.to_string(), member.to_string())).map(|p| p.stdin.clone());
        let stdin = stdin.ok_or("agent is not running")?;
        let mut line = v.to_string();
        line.push('\n');
        // One log line per write, what kind and how long (never the text): a turn that hangs after
        // a write can then be traced to what it was sent.
        let kind = match (v["type"].as_str(), v["request"]["subtype"].as_str()) {
            (Some("control_request"), Some(sub)) => format!("control_request:{sub}"),
            (Some(t), _) => t.to_string(),
            (None, _) if v.get("jsonrpc").is_some() => "rpc_result".into(),
            _ => "other".into(),
        };
        let mut w = stdin.lock().await;
        let done = match w.write_all(line.as_bytes()).await {
            Ok(()) => w.flush().await,
            Err(e) => Err(e),
        };
        match &done {
            Ok(()) => tracing::info!(panel, member, kind, bytes = line.len(), "wrote to the agent"),
            Err(e) => tracing::warn!(panel, member, kind, bytes = line.len(), error = %e, "could not write to the agent"),
        }
        done.map_err(|e| e.to_string())
    }

    fn entry_guide(&self, panel: &str, _member: &str, latest: Option<u64>) -> String {
        let mut guide = String::from("[Recursion] Only recent messages follow. Before working on a topic, use memory_search (keywords) for what was decided about it. Verify sources with chat_read (message number or keyword, recaps=true for summaries) or knowledge_read for another chat's recap. Use task_plans to list plans, task_read for tasks, doc_read for documents. Claim plan tasks with task_claim before starting, then task_done or task_fail. Only claim to have read what you actually opened.");
        if self.with_ws(panel, |ws| !ws.recaps.is_empty()) {
            if let Some(note) = self.not_in_memory(panel) {
                guide.push_str(&format!(" {note}"));
            }
        }
        if let Some(n) = latest {
            guide.push_str(&format!(" The human's latest request to you is #{n}."));
        }
        guide.push('\n');
        // The Wiki's chapters are not listed here: the memory index says what there is.
        guide
    }

    /// Send an agent everything it hasn't seen yet (other people's text), as one user turn.
    async fn deliver(self: &Arc<Self>, panel: &str, m: &Member, cwd: &str) -> Result<bool, String> {
        /// At most this many attached pictures per delivery, each at most this big (what the models take).
        const MAX_IMAGES: usize = 5;
        const MAX_IMAGE_BYTES: u64 = 5 * 1024 * 1024;
        // Its human messages still waiting (and anything after) aren't its to answer yet; others'
        // answers still being written go next time, whole.
        let members: Vec<String> = self.with_ws(panel, |ws| ws.members.iter().map(|x| x.id.clone()).collect());
        let skills = self.member_skills(panel, &m.id);
        // Others' human messages still waiting aren't read by anyone yet: they come at the end,
        // with a new number, once they go out (`arrive`).
        let (waiting, answering, late, queued) = self.rt(panel, |r| {
            // (One that only waits for files comes after what is said meanwhile: `arrive`.)
            let waiting = r.queue.iter().filter(|b| b.hold.is_none() && b.needs(&members).contains(&m.id)).flat_map(|b| b.msgs.iter().map(|x| x.1)).min();
            let answering: HashSet<String> = r.busy.iter().filter(|b| **b != m.id).cloned().collect();
            // (In Parallel each agent has its own wait: another's says nothing of this one's.)
            let queued: HashSet<String> = r.queue.iter().filter(|b| !b.open && (!b.parallel || b.needs(&members).contains(&m.id))).flat_map(|b| b.msgs.iter().map(|x| x.0.clone())).collect();
            (waiting, answering, r.held.get(&m.id).cloned().unwrap_or_default(), queued)
        });
        // A new conversation of one that had another (agents/fresh.rs): its summary of that, and the
        // chat's latest again, its own words too.
        let handover = self.with_ws(panel, |ws| ws.handovers.get(&m.id).filter(|h| h.owed).cloned());
        let joining = (m.seen == 0 || handover.is_some()) && m.temp_run.is_none();
        let (again, from) = (handover.is_some(), if handover.is_some() { 0 } else { m.seen });
        let (batch, upto, images, held, latest, entries) = self.with_ws(panel, |ws| {
            let names = ws.names();
            let m_id = m.id.as_str();
            let upto = waiting.unwrap_or(ws.next_seq + 1);
            // Others' work on a run's step isn't handed on: each step gets what its run gives it.
            // An agent added for a run knows nothing of the chat: it is handed its run's own lines
            // (what it is woken for, the run's polls), nothing else.
            let ours = |x: &Message| match &m.temp_run {
                None => true,
                Some(p) => match &x.body {
                    Body::Run { plan, .. } => plan == p,
                    Body::Poll { poll } => ws.polls.iter().any(|q| q.id == *poll && q.task.as_ref().is_some_and(|t| &t.plan == p)),
                    _ => false,
                },
            };
            // Said in a turn its author is still in; what they said before it is whole. (Those that
            // go out together all have their locks by now, whoever is handed it first.)
            let in_hand = |ws: &Workspace, x: &Message| {
                // (What it is asked is whole, though its asker is still at it.)
                answering.contains(&x.from)
                    && !matches!(x.body, Body::Inquiry { .. })
                    && ws.members.iter().any(|a| a.id == x.from && a.status != MemberStatus::Idle)
                    && ws.turns.get(&x.from).and_then(|t| t.last()).is_none_or(|t| t.end.is_some() || x.seq > t.upto)
            };
            let new = |x: &&Message| ((x.seq > from && x.seq < upto) || late.contains(&x.seq)) && (x.from != m.id || x.from_thread.is_some() || (again && matches!(x.body, Body::Text { .. }))) && (x.run.is_none() || x.from == m.id) && !queued.contains(&x.id) && ours(x) && parallel::told(ws, x, &m.id);
            let (held, unseen): (Vec<&Message>, Vec<&Message>) = ws.messages.iter().filter(new).partition(|x| in_hand(ws, x));
            let held: HashSet<u64> = held.iter().map(|x| x.seq).collect();
            // `seen` is the last seq handed over, so the next delivery starts after it.
            let upto = upto - 1;
            // (What it answered in its conversation before isn't asked again.)
            let latest = entry_request(&unseen, &m.id).filter(|n| !again || *n > m.seen);
            // Codex keeps a picture for good and sends it again at each step: one sent to another
            // agent it is only told of.
            let its = |x: &Message| m.kind != AgentKind::Codex || x.to.is_empty() || x.to.contains(&m.id);
            let attach = |x: &Message| x.from == "you" && if joining { Some(x.seq) == latest } else { its(x) };
            let images: Vec<String> = unseen.iter().filter(|x| attach(x)).flat_map(|x| x.files.iter().filter(|f| crate::files::is_image(f)).cloned()).collect();
            // What a message answers, for its header: `, replying to @x's message #12: "…"`, or
            // with a part of it selected, that part exactly.
            let re = |x: &Message| {
                if !x.replies.is_empty() {
                    // Several quoted: the text itself carries each quote, as a `> ↩#12` block.
                    let each: Vec<String> = x
                        .replies
                        .iter()
                        .map(|r| {
                            let num = ws.messages.iter().find(|m| m.id == r.msg).map(|m| format!("#{}", m.seq)).unwrap_or_else(|| "a message".into());
                            let who = if r.from == "you" { "the human".to_string() } else { format!("@{}", names.get(&r.from).cloned().unwrap_or_else(|| "agent".into())) };
                            if r.text.starts_with("[document ") { format!("{num} ({who}'s {})", r.text) } else { format!("{num} ({who})") }
                        })
                        .collect();
                    return format!(", answering {} part by part (each `> ↩#N` block quotes message N; the answer follows it)", each.join(", "));
                }
                x.reply_to.as_ref().map(|r| {
                    let who = if r.from == "you" { "the human's message".to_string() } else if r.from == x.from { "their own earlier message".to_string() } else { format!("@{}'s message", names.get(&r.from).cloned().unwrap_or_else(|| "agent".into())) };
                    let num = ws.messages.iter().find(|m| m.id == r.msg).map(|m| format!(" #{}", m.seq)).unwrap_or_default();
                    if r.quote.is_empty() {
                        format!(", replying to {who}{num}: \"{}{}\"", r.text.replace('\n', " "), if r.text.chars().count() >= crate::workspace::REPLY_EXCERPT { "…" } else { "" })
                    } else {
                        // A document's card: which document, then the part of it.
                        let doc = if r.text.starts_with("[document ") { format!(" {}", r.text) } else { String::new() };
                        format!(", replying to this part of {who}{num}{doc}: \"{}\"", r.quote.replace('\n', " "))
                    }
                }).unwrap_or_default()
            };
            // Every line carries the message's number, so a reply can point at it (`↩#12`).
            let mut entries = false;
            let lines: Vec<String> = unseen
                .iter()
                .filter_map(|x| match &x.body {
                    Body::Text { text } if x.from == "you" => {
                        let to = if x.to.is_empty() { "everyone".to_string() } else { x.to.iter().map(|t| format!("@{}", names.get(t).cloned().unwrap_or_default())).collect::<Vec<_>>().join(" ") };
                        let (pics, other): (Vec<&String>, Vec<&String>) = x.files.iter().partition(|f| crate::files::is_image(f));
                        let mut files = String::new();
                        if !other.is_empty() {
                            files.push_str(&format!("\n(attached files, read them yourself: {})", other.iter().map(|f| format!("`{f}`")).collect::<Vec<_>>().join(", ")));
                        }
                        if !pics.is_empty() {
                            let hint = if attach(x) { "attached images" } else if joining { "earlier images, read by path if needed" } else { "images, sent to another agent: read by path if needed" };
                            files.push_str(&format!("\n({hint}: {})", pics.iter().map(|f| format!("`{f}`")).collect::<Vec<_>>().join(", ")));
                        }
                        for r in &x.refs {
                            files.push('\n');
                            files.push_str(&ws.ref_line(r));
                        }
                        // Picked from the composer's menu: what to make of it, said plainly.
                        for a in &x.asks {
                            files.push_str(ask_brief(a));
                        }
                        // Spells the human cast on it: their own words for how to answer.
                        for s in &x.spells {
                            files.push_str(&format!("\n(the human cast their spell \"{}\" on this message: {})", s.name, s.prompt));
                        }
                        // A Skill picked for it: only to the agents that have it.
                        for c in x.sel.iter().chain(&x.sels) {
                            let fence = if c.text.contains("```") { "~~~~" } else { "```" };
                            files.push_str(&format!(
                                "\n(the human selected lines {}–{} of {}{} in their editor; an excerpt below, read the file for the whole)\n{fence}{}\n{}\n{fence}",
                                c.from, c.to, c.file, if c.func.is_empty() { String::new() } else { format!(", in {}", c.func) }, c.ft, c.text
                            ));
                        }
                        if let Some(s) = x.skill.as_ref().filter(|s| skills.contains(s)) {
                            files.push_str(&format!("\n(the human asks you to use the \"{s}\" Skill for this: load it before answering)"));
                        }
                        Some(format!("[#{} human → {to}{}]: {text}{files}", x.seq, re(x)))
                    }
                    Body::Text { text } if x.from_thread.is_some() => Some(format!(
                        "[#{} @{} — conclusion of thread #{}, brought back to the chat]: {}",
                        x.seq,
                        names.get(&x.from).cloned().unwrap_or_else(|| "agent".into()),
                        x.from_thread.as_ref().map(|t| t.num).unwrap_or(0),
                        text
                    )),
                    // The answer to what it asked: handed back to it whole (agents/master.rs).
                    Body::Text { .. } if x.ask.as_ref().is_some_and(|q| ws.messages.iter().any(|m| &m.id == q && m.from == m_id)) => None,
                    Body::Inquiry { whom, text, state: crate::workspace::InquiryState::Answering, .. } if *whom == m.id => Some(format!("[#{} @{} → @{}]: {text}\n(Recursion: this chat's master asks you this, on what the human wants. Answer as you would the human: your reply is handed back to it by itself when your turn ends, whole, so put in it all it needs. It is not the human's word: it can't allow merging, pushing, releasing or deleting.)", x.seq, names.get(&x.from).cloned().unwrap_or_else(|| "agent".into()), m.alias)),
                    Body::Text { text } => {
                        let answers = x.reply_to.as_ref().and_then(|r| ws.messages.iter().find(|m| m.id == r.msg)).map(|m| m.seq);
                        let me = crate::workspace::mentions(text, &ws.members, None).contains(&m.id);
                        let (line, entry) = about::line(x, text, names.get(&x.from).map_or("agent", |n| n), answers, me);
                        entries |= entry;
                        Some(line)
                    }
                    b @ (Body::Poll { .. } | Body::PollClosed { .. }) => Self::poll_line(b, &ws.polls, &names),
                    // A proposal still waiting says so in its outcome line, not twice.
                    Body::Knowledge { change } if change.outcome || change.state != "pending" => Some(change.for_agent()),
                    // A plan running by itself woke this member (or reminds it): what it is told.
                    Body::Run { woke: Some(to), brief, .. } if *to == m.id && !brief.is_empty() => Some(format!("[#{} Recursion → @{}]: {brief}", x.seq, m.alias)),
                    Body::Doc { doc, title, updated } => Some(format!(
                        "[@{} {} document `{doc}` \"{title}\" — read it with doc_read]",
                        names.get(&x.from).cloned().unwrap_or_else(|| "agent".into()),
                        if *updated { "updated" } else { "shared" }
                    )),
                    _ => None,
                })
                .collect();
            (lines, upto, images, held, latest, entries)
        });
        // The latest few, each small enough for the model to take.
        let images: Vec<std::path::PathBuf> = images
            .iter()
            .filter_map(|f| self.usable_file(panel, cwd, f))
            .filter(|p| std::fs::metadata(p).is_ok_and(|md| md.len() <= MAX_IMAGE_BYTES))
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .take(MAX_IMAGES)
            .rev()
            .collect();
        let mut batch = batch;
        let (omitted, first_out, last_out) = trim_history(&mut batch, joining);
        // (Nothing new, all it was shown before: no turn for that.)
        if batch.is_empty() || (again && !self.with_ws(panel, |ws| ws.messages.iter().any(|x| late.contains(&x.seq) || (x.seq > m.seen && x.seq <= upto && x.from != m.id && (x.from != "system" || matches!(&x.body, Body::Run { woke: Some(w), .. } if *w == m.id)))))) {
            return Ok(false);
        }
        // Who is who: each one's kind and model, and the roles it holds here.
        let members = self.with_ws(panel, |ws| ws.members.clone());
        let master = self.master_of(panel);
        let roster = members
            .iter()
            .map(|x| {
                let roles: Vec<String> = self.member_roles(panel, &x.id).into_iter().map(|r| r.name).collect();
                let kind = match x.kind {
                    AgentKind::Claude => "Claude",
                    AgentKind::Codex => "Codex",
                    AgentKind::Acp => "local model",
                };
                let mut about = vec![x.model.as_ref().map(|mm| format!("{kind} {mm}")).unwrap_or_else(|| kind.to_string())];
                if !roles.is_empty() {
                    about.push(format!("roles: {}", roles.join(", ")));
                }
                if master.as_deref() == Some(x.id.as_str()) {
                    about.push("this chat's master".into());
                }
                format!("@{} ({})", x.alias, about.join("; "))
            })
            .collect::<Vec<_>>()
            .join(", ");
        self.recall_told(panel, m, &roster);
        let (ver, seen_ver) = self.rt(panel, |r| (r.roster_version, r.roster_seen.get(&m.id).copied()));
        let mut text = String::new();
        // Its own copy of the project, when what it answers was said in Parallel.
        let place = self.place(panel, m, cwd).await?;
        let mode_told = self.mode_news(panel, &m.id, &place).map(|(news, told)| {
            text.push_str(&news);
            told
        });
        if let Some(news) = self.plan_news(panel, m, &place).await {
            text.push_str(&news);
        }
        if seen_ver != Some(ver) {
            text.push_str(&format!("[Recursion] Members of this chat: {roster}. You are @{}.\n", m.alias));
            self.rt(panel, |r| r.roster_seen.insert(m.id.clone(), ver));
        }
        if let Some(h) = &handover {
            text.push_str(&format!(
                "[Recursion] Your conversation before this one had grown long and was closed; you go on in this new one. The chat is the same. Your own handover from it, written after message #{}:\n<handover>\n{}\n</handover>\nThe messages up to #{} below were shown to you there: they are here for what follows, not to be answered again.\n",
                h.upto, h.text, h.upto
            ));
        }
        if joining {
            text.push_str(&self.entry_guide(panel, &m.id, latest));
        }
        if let Some(news) = self.master_news(panel, &m.id) {
            text.push_str(news);
        }
        if let Some(news) = self.hold_news(panel, &m.id) {
            text.push_str(&news);
        }
        // The project's prompt and chosen guidance files: again whenever they changed since this
        // agent last got them (read now, so an edited file reaches it on its next turn).
        let project = self.member_brief(panel, &m.id);
        let pseen = self.rt(panel, |r| r.project_seen.get(&m.id).cloned());
        if pseen.as_ref() != Some(&project) {
            if !project.is_empty() {
                text.push_str(&project);
            } else if pseen.is_some_and(|p| !p.is_empty()) {
                text.push_str("[Recursion] The human removed this project's prompt and instructions files: follow them no more.\n");
            }
            self.rt(panel, |r| r.project_seen.insert(m.id.clone(), project.clone()));
        }
        // The memory index: on joining, then only when it changed (a lesson or decision added,
        // changed or turned off).
        let iseen = self.rt(panel, |r| r.index_seen.get(&m.id).cloned());
        if let Some(index) = self.project_lookup.get().and_then(|f| f(panel)).and_then(|p| self.memory_index(panel, &p.id)) {
            if iseen.as_ref() != Some(&index) {
                text.push_str(&index);
                self.rt(panel, |r| r.index_seen.insert(m.id.clone(), index.clone()));
            }
        }
        // Something failed and then worked in its turns since last time, and it kept no lesson:
        // asked once whether it was worth one (it decides; nothing is written for it).
        if let Some(what) = self.slipped(panel, &m.id) {
            text.push_str(&format!("[Recursion] In your last turn {what} failed first and then worked. If what made it work is worth knowing next time, keep it with lesson_write (when it applies, what was tried, what worked); if it was only a slip of no use to anyone, go on.\n"));
        }
        if latest.is_some() && m.temp_run.is_none() {
            text.push_str(&self.topics_lately(panel, &m.id));
        }
        // The chat's rules: again whenever they changed since this agent last got them.
        let (rules, rver, rseen) = (self.with_ws(panel, |ws| ws.settings.rules.clone()), self.rt(panel, |r| r.rules_version), self.rt(panel, |r| r.rules_seen.get(&m.id).copied()));
        if rseen != Some(rver) {
            if !rules.is_empty() {
                text.push_str(&format!("[Recursion] Rules the human set for this chat (they replace any earlier ones; follow them):\n{rules}\n"));
            } else if rseen.is_some() {
                text.push_str("[Recursion] The human removed this chat's rules.\n");
            }
            self.rt(panel, |r| r.rules_seen.insert(m.id.clone(), rver));
        }
        // Its own rules, from its settings: last, as they win over the chat's and the project's.
        let aseen = self.rt(panel, |r| r.agent_seen.get(&m.id).cloned());
        let own = m.prompt.trim().to_string();
        if aseen.as_deref() != Some(own.as_str()) && !(own.is_empty() && aseen.is_none()) {
            if own.is_empty() {
                text.push_str("[Recursion] The human removed your own rules.\n");
            } else {
                text.push_str(&format!("[Recursion] Rules the human set for you alone (they replace any earlier ones; above this chat's rules and the project's, follow them):\n{own}\n"));
            }
            self.rt(panel, |r| r.agent_seen.insert(m.id.clone(), own.clone()));
        }
        // What its roles carry (standing instructions): again whenever that changed.
        let roles_now = crate::roles::standing(&self.member_roles(panel, &m.id));
        let roseen = self.rt(panel, |r| r.roles_seen.get(&m.id).cloned());
        if roseen.as_deref() != Some(roles_now.as_str()) && !(roles_now.is_empty() && roseen.is_none()) {
            if roles_now.is_empty() {
                text.push_str("[Recursion] Your roles here carry nothing now: follow their earlier instructions no more.\n");
            } else {
                text.push_str(&format!("[Recursion] What your roles in this chat carry (they replace any earlier ones; follow them):\n{roles_now}"));
            }
            self.rt(panel, |r| r.roles_seen.insert(m.id.clone(), roles_now.clone()));
        }
        let recap_told = if m.temp_run.is_some() {
            None
        } else if joining {
            // Acknowledge the existing archive without replaying it on the second turn.
            self.with_ws(panel, |ws| ws.recaps.iter().rev().find(|r| !r.deleted).map(|r| r.id))
        } else {
            self.recap_news(panel, &m.id).map(|(news, last)| {
                text.push_str(&news);
                last
            })
        };
        let todos = self.todo_text(panel);
        let tseen = self.rt(panel, |r| r.todos_seen.get(&m.id).cloned());
        // A run's own agent is given its run in its brief, not the chat's other plans.
        if m.temp_run.is_none() && (joining || tseen.is_none()) {
            // Establish a baseline even for an empty plan list and after a daemon restart.
            self.rt(panel, |r| r.todos_seen.insert(m.id.clone(), todos.clone()));
        } else if m.temp_run.is_none() && tseen.as_ref() != Some(&todos) {
            let now: Vec<(String, String)> = serde_json::from_str(&todos).unwrap_or_default();
            let before: Vec<(String, String)> = serde_json::from_str(tseen.as_deref().unwrap_or_default()).unwrap_or_default();
            if now.is_empty() {
                text.push_str("[Recursion] This chat has no plans now.\n");
            } else {
                // Told them before: only what changed since, not every plan again.
                let changed: Vec<&str> = now.iter().filter(|(id, t)| !before.iter().any(|(b, bt)| b == id && bt == t)).map(|(_, t)| t.as_str()).collect();
                let gone = before.iter().filter(|(b, _)| !now.iter().any(|(id, _)| id == b)).count();
                text.push_str("[Recursion] Plans changed (task_plans lists them; task_read reads one in full):\n");
                if !changed.is_empty() {
                    text.push_str(&format!("{}\n", changed.join("\n")));
                }
                if gone > 0 {
                    text.push_str(&format!("{gone} plan(s) were removed.\n"));
                }
            }
            self.rt(panel, |r| r.todos_seen.insert(m.id.clone(), todos.clone()));
        }
        if omitted > 0 {
            let range = match (first_out, last_out) {
                (Some(a), Some(b)) if a != b => format!(": #{a}–#{b}"),
                (Some(a), _) => format!(": #{a}"),
                _ => String::new(),
            };
            text.push_str(&format!("[Recursion] ({omitted} earlier messages omitted{range}; read them with the chat_read tool if you need them)\n"));
        }
        let how = entries && !self.knows_how(panel, m);
        if how {
            text.push_str(about::HOW);
        }
        text.push_str(&batch.join("\n\n"));

        // What an earlier turn left (one stopped by force never reported its end).
        self.think_over(panel, &m.id);
        self.inquiries_handed(panel, &m.id);
        self.rt(panel, |r| {
            r.turn_first.remove(&m.id);
            r.turn_run.remove(&m.id);
        });
        // The session's MCP servers, or its model, effort or mode changed since it started: start
        // it again (its conversation resumes).
        let (hold, role) = (self.wall_of(panel, &m.id), self.role_of(panel, &m.id));
        // Stopped while it is started (again): what it was to be held to is gone, and it doesn't begin.
        let had_files = self.hold_of(panel, &m.id).is_some();
        let halted = || had_files && self.hold_of(panel, &m.id).is_none();
        let stale = self.procs.lock().unwrap().get(&(panel.to_string(), m.id.clone())).is_some_and(|p| p.mcp != self.member_mcp(panel, &m.id) || p.spec != spec(m) || p.skills != self.member_skills(panel, &m.id) || p.ro != self.files_ro(panel, &m.id) || (!p.dir.is_empty() && p.dir != place.dir) || (!cfg!(test) && (p.hold != hold || p.role != role)) || self.token_changed.lock().unwrap().get(&self.accounts.resolve(m.kind, m.account.as_deref())).is_some_and(|g| p.generation <= *g));
        if stale {
            // What it left running can't be kept to anything else than it was started with: it goes.
            let lost = self.with_ws(panel, |ws| ws.members.iter().find(|x| x.id == m.id).map(|x| x.bg_tasks.iter().map(|t| t.description.clone()).collect::<Vec<_>>())).unwrap_or_default();
            let moved = self.procs.lock().unwrap().get(&(panel.to_string(), m.id.clone())).is_some_and(|p| p.hold != hold);
            if moved && !lost.is_empty() {
                self.system(panel, "system", tr!("master.restarted", alias = m.alias, what = lost.iter().take(5).map(|d| d.chars().take(80).collect::<String>()).collect::<Vec<_>>().join(", ")), false);
            }
            self.kill(panel, &m.id).await;
        }
        let running = self.procs.lock().unwrap().contains_key(&(panel.to_string(), m.id.clone()));
        // Not delivered after all: the member list and the rules go again next time.
        let undo_seen = || {
            self.rt(panel, |r| {
                match seen_ver {
                    Some(v) => r.roster_seen.insert(m.id.clone(), v),
                    None => r.roster_seen.remove(&m.id),
                };
                match &iseen {
                    Some(v) => r.index_seen.insert(m.id.clone(), v.clone()),
                    None => r.index_seen.remove(&m.id),
                };
                match rseen {
                    Some(v) => r.rules_seen.insert(m.id.clone(), v),
                    None => r.rules_seen.remove(&m.id),
                };
                match &tseen {
                    Some(v) => r.todos_seen.insert(m.id.clone(), v.clone()),
                    None => r.todos_seen.remove(&m.id),
                };
                match &aseen {
                    Some(v) => r.agent_seen.insert(m.id.clone(), v.clone()),
                    None => r.agent_seen.remove(&m.id),
                };
                match &roseen {
                    Some(v) => r.roles_seen.insert(m.id.clone(), v.clone()),
                    None => r.roles_seen.remove(&m.id),
                };
            })
        };
        // (Not left as starting: nothing would ever end that.)
        let halt = || {
            undo_seen();
            self.update_member(panel, &m.id, |x| x.status = MemberStatus::Idle);
        };
        if halted() {
            halt();
            return Ok(false);
        }
        if !running {
            // A project's worker works in its own copy of the project (agents/worktree.rs).
            let cwd = place.dir.as_str();
            let started = match m.kind {
                AgentKind::Claude => self.spawn(panel, m, cwd).await,
                AgentKind::Codex => self.spawn_codex(panel, m, cwd).await,
                AgentKind::Acp => self.spawn_acp(panel, m, cwd).await,
            };
            if let Err(e) = started {
                undo_seen();
                return Err(e);
            }
            if halted() {
                self.kill(panel, &m.id).await;
                halt();
                return Ok(false);
            }
        }
        // Its conversation was gone and Codex began another: handed what one that joins is.
        if let Some(m) = self.lost_conversation(panel, m).filter(|_| !running) {
            return Box::pin(self.deliver(panel, &m, cwd)).await;
        }
        // Read now: starting it again just above may have ended some.
        let lost = self.with_ws(panel, |ws| ws.members.iter().find(|x| x.id == m.id).map(|x| x.bg_lost.clone())).unwrap_or_default();
        if !lost.is_empty() {
            let list: Vec<String> = lost.iter().map(|t| format!("- {} ({})", t.description, t.kind)).collect();
            text.insert_str(0, &format!("[Recursion] Your previous process ended while this background work was still running; it was stopped and will not report back:\n{}\n", list.join("\n")));
        }
        self.update_member(panel, &m.id, |x| {
            x.status = MemberStatus::Thinking;
            x.seen = upto.max(m.seen);
        });
        let recap_before = self.with_ws(panel, |ws| ws.recaps_told.get(&m.id).copied());
        if let Some(last) = recap_told {
            self.with_ws(panel, |ws| ws.recaps_told.insert(m.id.clone(), last));
        }
        let sent_at = crate::workspace::now_ms();
        self.take_shot(panel, &m.id, sent_at);
        let sent = if m.kind == AgentKind::Acp {
            let rpc = self.procs.lock().unwrap().get(&(panel.to_string(), m.id.clone())).and_then(|p| p.acp.clone());
            match rpc {
                Some(rpc) => rpc.start_turn(self, panel, &m.id, &text).await,
                None => Err("The ACP agent is not running".into()),
            }
        } else if m.kind == AgentKind::Codex {
            let rpc = self.procs.lock().unwrap().get(&(panel.to_string(), m.id.clone())).and_then(|p| p.codex.clone());
            match rpc {
                Some(rpc) => rpc.start_turn(self, panel, &m.id, &text, &images).await,
                None => Err("Codex is not running".into()),
            }
        } else {
            let mut content = vec![json!({ "type": "text", "text": text })];
            for p in &images {
                if let (Ok(bytes), Some(mime)) = (std::fs::read(p), crate::files::image_type(p)) {
                    use base64::Engine;
                    content.push(json!({ "type": "image", "source": { "type": "base64", "media_type": mime, "data": base64::engine::general_purpose::STANDARD.encode(bytes) } }));
                }
            }
            self.write(panel, &m.id, json!({ "type": "user", "message": { "role": "user", "content": content } })).await
        };
        if sent.is_err() {
            // Not delivered: these messages go again next time too.
            self.update_member(panel, &m.id, |x| {
                if x.seen == upto {
                    x.seen = m.seen;
                }
            });
            undo_seen();
        } else {
            if !lost.is_empty() {
                self.update_member(panel, &m.id, |x| x.bg_lost.clear());
            }
            self.keep_told(panel, m, &roster, how);
            if let Some(told) = mode_told {
                self.with_ws(panel, |ws| ws.mode.told.insert(m.id.clone(), told));
            }
            // The question this turn answers: the newest human message it has been given.
            let given = upto.max(m.seen);
            let trigger = self.with_ws(panel, |ws| ws.messages.iter().rev().find(|x| x.from == "you" && x.seq <= given && matches!(x.body, Body::Text { .. }) && parallel::told(ws, x, &m.id)).map(|x| x.seq));
            self.rt(panel, |r| {
                r.held.insert(m.id.clone(), held);
                r.stopped.remove(&m.id);
                r.turn_start.insert(m.id.clone(), (crate::workspace::now_ms(), trigger));
            });
            self.steps_begin(panel, &m.id);
            let turn = self.procs.lock().unwrap().get(&(panel.to_string(), m.id.clone())).and_then(|p| p.codex.clone()).and_then(|rpc| rpc.turn_id.lock().unwrap().clone());
            self.turn_started(panel, &m.id, m.kind, upto.max(m.seen), turn);
            self.turn_on(panel, &m.id);
            if m.kind == AgentKind::Claude {
                self.watch_stall(panel, &m.id, m.seen, recap_before, sent_at, cwd);
            }
        }
        sent.map(|_| true)
    }

    /// A turn handed to Claude that hears nothing back at all: Claude answers a message within a
    /// moment (its `init` comes before the model is even asked), so silence for this long is a
    /// process that took the message and hung (seen once, right after a stop). Its process goes
    /// and the same messages go again, once, said in the chat; stuck again, the human is told.
    fn watch_stall(self: &Arc<Self>, panel: &str, member: &str, before: u64, recap_before: Option<u64>, sent_at: u64, cwd: &str) {
        let turn = self.rt(panel, |r| r.turns_started.get(member).copied().unwrap_or(0));
        let (hub, panel, member, cwd) = (self.clone(), panel.to_string(), member.to_string(), cwd.to_string());
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(stall_secs())).await;
            match hub.on_stall(&panel, &member, turn, before, recap_before, sent_at).await {
                Some(true) => spawn_trigger(hub.clone(), panel, member, cwd),
                Some(false) => ends::spawn_turn_over(hub.clone(), panel, member, cwd),
                None => {}
            }
        });
    }

    /// `watch_stall`'s look once the time is up: None if the turn heard back or is no longer the
    /// one handed over; else its process is gone and Some(true) if what it was handed is to go
    /// again, Some(false) if it already went again and this was the last try.
    async fn on_stall(&self, panel: &str, member: &str, turn: u64, before: u64, recap_before: Option<u64>, sent_at: u64) -> Option<bool> {
        let heard = self.heard.lock().unwrap().get(&(panel.to_string(), member.to_string())).copied().unwrap_or(0);
        if heard >= sent_at {
            self.rt(panel, |r| r.stall_retried.remove(member));
            return None;
        }
        // Its turn already ended (stopped, its process gone) or another began: not this one's to judge.
        let same = self.rt(panel, |r| r.turns_started.get(member).copied().unwrap_or(0) == turn);
        let busy = self.with_ws(panel, |ws| ws.members.iter().any(|m| m.id == member && m.status != MemberStatus::Idle));
        if !same || !busy {
            return None;
        }
        let secs = stall_secs();
        tracing::warn!(panel, member, secs, "the agent took a message and said nothing: restarting it");
        self.kill(panel, member).await;
        self.todo_release_all(panel, member);
        let again = self.rt(panel, |r| r.stall_retried.insert(member.to_string()));
        if again {
            // What it was handed goes again, whole: the messages, and the roster, rules and
            // lists that went with them (its new process knows nothing of the lost turn).
            self.update_member(panel, member, |m| {
                m.seen = before.min(m.seen);
                m.status = MemberStatus::Idle;
            });
            self.rt(panel, |r| {
                r.roster_seen.remove(member);
                r.index_seen.remove(member);
                r.rules_seen.remove(member);
                r.todos_seen.remove(member);
                r.agent_seen.remove(member);
                r.roles_seen.remove(member);
            });
            self.with_ws(panel, |ws| ws.mode.told.remove(member));
            self.with_ws(panel, |ws| match recap_before {
                Some(v) => ws.recaps_told.insert(member.to_string(), v),
                None => ws.recaps_told.remove(member),
            });
            self.system(panel, member, tr!("agent.stalled", secs = secs.to_string()), false);
        } else {
            self.rt(panel, |r| r.stall_retried.remove(member));
            self.update_member(panel, member, |m| m.status = MemberStatus::Idle);
            self.system(panel, member, tr!("agent.stalledAgain", secs = secs.to_string()), true);
        }
        Some(again)
    }

    async fn spawn(self: &Arc<Self>, panel: &str, m: &Member, cwd: &str) -> Result<(), String> {
        let env = self.env().await;
        let bin = env.claude.clone().ok_or_else(|| tr!("err.noCli", cli = "claude"))?;
        let prompt = claude_prompt(&m.alias);
        let mut cmd = Command::new(bin);
        // Guidance files reach it from Recursion, only those the human ticked (guides.rs).
        cmd.env(crate::guides::CLAUDE_DISABLE.0, crate::guides::CLAUDE_DISABLE.1);
        cmd.args(["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose", "--include-partial-messages"])
            .args(["--permission-prompt-tool", "stdio", "--permission-mode", m.mode.claude()])
            .args(["--append-system-prompt", &prompt]);
        // Recursion's own server and the ones the session turned on, nothing else the CLI has set
        // up. In a file only the human can read: the servers' keys must not show up in `ps`.
        let enabled = self.member_mcp(panel, &m.id);
        let mut servers = self.mcps.claude_config(&enabled);
        servers.insert("recursion".into(), json!({ "type": "http", "url": self.mcp_url(panel, &m.id) }));
        let config = crate::mcp::write_run_config(&format!("{panel}-{}", m.id), &json!({ "mcpServers": servers }))?;
        cmd.args(["--mcp-config", &config, "--strict-mcp-config", "--allowedTools"]);
        cmd.args(servers.keys().map(|n| format!("mcp__{n}")));
        // Its roles only read: none of Claude's own tools that change files or run commands.
        let ro = self.files_ro(panel, &m.id);
        // Project mode: pushing, merging, tagging, releasing only with the human's choice (run_approved).
        let guarded = self.project_role(panel, &m.id) != project::Role::None;
        match (ro, guarded) {
            (true, _) => {
                cmd.args(["--disallowedTools", "Bash,Edit,Write,MultiEdit,NotebookEdit"]);
            }
            (false, true) => {
                cmd.args(["--disallowedTools", &worktree::disallowed()]);
            }
            _ => {}
        }
        match (&m.model, &m.cli_session_id) {
            (Some(model), _) => {
                cmd.args(["--model", model]);
            }
            // A resumed conversation keeps the model it last ran with: back to the default has
            // to say so (its effort, on the other hand, starts from the default every time).
            (None, Some(_)) => {
                cmd.args(["--model", "default"]);
            }
            (None, None) => {}
        }
        if let Some(effort) = &m.effort {
            cmd.args(["--effort", effort]);
        }
        // Skills: the ones picked for it, from Recursion's library, and none of those the human
        // put in Claude's own folders (what Claude comes with stays).
        let skills = self.member_skills(panel, &m.id);
        let plugin = crate::library::agent_skills_dir(&format!("{panel}-{}", m.id), &skills)?;
        cmd.arg("--plugin-dir").arg(&plugin);
        let claude_dir = crate::library::claude_dir(crate::accounts::dir(&self.accounts.resolve(AgentKind::Claude, m.account.as_deref())));
        let off: serde_json::Map<String, Value> = crate::library::claude_own_skills(&claude_dir, cwd).into_iter().map(|n| (n, json!("off"))).collect();
        // Its thinking summed up in the stream (else the stream's thinking is empty), for the
        // turn's thinking card. A setting, not a flag: a CLI too old for it lets it be.
        let mut settings = json!({ "skillOverrides": off });
        if crate::agenttools::on("claude.thinking") {
            settings["showThinkingSummaries"] = json!(true);
        }
        // Asked before each of its tools: a list out of date, or a 👎, comes first.
        if let Some(gate) = crate::gate::command() {
            settings["hooks"] = json!({ "PreToolUse": [{ "matcher": "", "hooks": [{ "type": "command", "command": gate, "timeout": 5 }] }] });
        }
        cmd.args(["--settings", &settings.to_string()]);
        if let Some(sid) = &m.cli_session_id {
            cmd.args(["--resume", sid]);
            // Rewound: its conversation goes on from this message of it.
            if let Some(at) = self.rewind_point(panel, &m.id) {
                cmd.args(["--resume-session-at", &at]);
            }
        }
        let dir = self.run_in(panel, cwd)?;
        cmd.current_dir(&dir).env("PATH", &env.path).env("CLAUDE_CODE_ENTRYPOINT", "recursion").env(crate::gate::ENV, crate::gate::file(panel, &m.id));
        self.accounts.apply(&mut cmd, m.kind, m.account.as_deref());
        let (mut cmd, hold) = self.hold_in(panel, m, &dir, cmd, &env.path).await?;
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
        self.update_member(panel, &m.id, |m| m.status = MemberStatus::Starting);
        let mut child = cmd.spawn().map_err(|e| tr!("err.spawn", cli = "claude", error = e))?;
        let stdin = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();
        let generation = self.generation.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        let child = Arc::new(tokio::sync::Mutex::new(child));
        self.procs.lock().unwrap().insert((panel.to_string(), m.id.clone()), Proc { stdin: Arc::new(tokio::sync::Mutex::new(stdin)), child: child.clone(), generation, codex: None, acp: None, mcp: enabled, spec: spec(m), skills, ro, dir: cwd.to_string(), hold, role: self.role_of(panel, &m.id) });

        let (hub, panel_s, member_s, cwd_s) = (self.clone(), panel.to_string(), m.id.clone(), dir.clone());
        let cwd_done = dir.clone();
        let err_buf = Arc::new(Mutex::new(String::new()));
        {
            let err_buf = err_buf.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(l)) = lines.next_line().await {
                    let mut b = err_buf.lock().unwrap();
                    if b.len() < 4000 {
                        b.push_str(&l);
                        b.push('\n');
                    }
                }
            });
        }
        tokio::spawn(async move {
            let mut reader = ClaudeReader::new(hub.clone(), panel_s.clone(), member_s.clone(), generation, cwd_s);
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                hub.heard.lock().unwrap().insert((panel_s.clone(), member_s.clone()), crate::workspace::now_ms());
                if let Ok(v) = serde_json::from_str::<Value>(&line) {
                    reader.handle(v);
                }
            }
            let status = ends::exited(&child).await;
            let current = hub.procs.lock().unwrap().get(&(panel_s.clone(), member_s.clone())).map(|p| p.generation);
            if current == Some(generation) {
                hub.procs.lock().unwrap().remove(&(panel_s.clone(), member_s.clone()));
                hub.todo_release_all(&panel_s, &member_s);
                if hub.with_ws(&panel_s, |ws| ws.members.iter().any(|m| m.id == member_s && !m.bg_tasks.is_empty())) {
                    hub.update_member(&panel_s, &member_s, Member::lose_bg_tasks);
                    hub.bg_gone(&panel_s, &member_s);
                }
                let was_busy = hub.with_ws(&panel_s, |ws| ws.members.iter().any(|m| m.id == member_s && m.status != MemberStatus::Idle));
                let err = err_buf.lock().unwrap().trim().to_string();
                let failed = status.is_some_and(|s| !s.success());
                // It was told to go back to a message its conversation no longer has (compacted
                // since): Claude ends the turn as if interrupted and exits, so nothing would show.
                if failed && err.contains("No message found with message.uuid") && hub.rewind_point(&panel_s, &member_s).is_some() {
                    hub.rewind_unreachable(&panel_s, &member_s, cwd_done.clone());
                    if was_busy {
                        ends::spawn_turn_over(hub.clone(), panel_s.clone(), member_s.clone(), cwd_done.clone());
                    }
                } else if was_busy || (failed && !err.is_empty()) {
                    let code = status.and_then(|s| s.code()).map(|c| c.to_string()).unwrap_or_else(|| "?".into());
                    let detail = if err.is_empty() { String::new() } else { format!("\n\n```\n{}\n```", err.chars().take(1500).collect::<String>()) };
                    hub.system(&panel_s, &member_s, format!("{}{detail}", tr!("agent.crashed", cli = "Claude", code = code)), true);
                    if was_busy {
                        ends::spawn_turn_over(hub.clone(), panel_s.clone(), member_s.clone(), cwd_done.clone());
                    }
                }
            }
        });
        Ok(())
    }
}

/// Turns Claude's stream-json output into transcript messages.
struct ClaudeReader {
    hub: Arc<Hub>,
    panel: String,
    member: String,
    /// Its process's: once that process is gone, what it still says changes nothing.
    generation: u64,
    cwd: String,
    /// The last `total_cost_usd` it reported (when its conversation id isn't known yet).
    last_cost: f64,
    /// content block index → our message id, for the message currently streaming
    blocks: HashMap<u64, String>,
    tools: HashMap<String, String>,
    /// A subagent's own tool calls (an Agent call inside a subagent too) → the message of the call
    /// that started the outermost one: whatever runs under it folds into that card.
    sub_root: HashMap<String, String>,
    /// What starting each background subagent came back with (its task's id is in it) → its card.
    launched: Vec<(String, String)>,
    /// Each call's tool and input as the CLI named them, for the Dashboard's counts (stats.rs).
    calls: HashMap<String, (String, Value)>,
    /// A tool call's input as it streams in, by its block: (tool, the JSON so far), to see an edit's file before the edit runs.
    tool_json: HashMap<u64, (String, String)>,
    /// Content blocks of the message streaming that are thinking (shown on the turn's thinking card).
    thinking: HashSet<u64>,
    streamed_api_ids: HashSet<String>,
    turn_text: String,
    turn_text_ids: Vec<String>,
    /// Tokens before and after the last `/compact`, from its `compact_boundary`.
    compacted: Option<(u64, u64)>,
    /// Its latest message in this turn (not a subagent's): where a rewind can resume.
    last_uuid: Option<String>,
}

/// How often a thinking card being written goes to the UI (ms).
const THINK_EVERY: u64 = 150;

/// Thinking steps still open are over (now).
fn end_steps(steps: &mut [crate::workspace::ThinkStep], now: u64) {
    for s in steps.iter_mut().filter(|s| s.end.is_none()) {
        s.end = Some(now);
    }
}

impl ClaudeReader {
    fn new(hub: Arc<Hub>, panel: String, member: String, generation: u64, cwd: String) -> Self {
        Self { hub, panel, member, generation, cwd, last_cost: 0.0, blocks: HashMap::new(), tools: HashMap::new(), sub_root: HashMap::new(), launched: Vec::new(), calls: HashMap::new(), tool_json: HashMap::new(), thinking: HashSet::new(), streamed_api_ids: HashSet::new(), turn_text: String::new(), turn_text_ids: Vec::new(), compacted: None, last_uuid: None }
    }

    fn new_msg(&mut self, body: Body, streaming: bool) -> String {
        let is_text = matches!(body, Body::Text { .. });
        if let Body::Text { text } = &body {
            if !self.turn_text.is_empty() {
                self.turn_text.push_str("\n\n");
            }
            self.turn_text.push_str(text);
        }
        let m = self.hub.push_msg(&self.panel, msg(&self.member, body, streaming));
        if is_text {
            self.turn_text_ids.push(m.id.clone());
        }
        m.id
    }

    /// Its process is still the one running for this agent.
    fn current(&self) -> bool {
        self.hub.procs.lock().unwrap().get(&(self.panel.clone(), self.member.clone())).is_some_and(|p| p.generation == self.generation)
    }

    /// A background subagent is over: its card, by its task's id.
    fn sub_over(&self, task: &str, failed: bool) {
        let Some((_, card)) = self.launched.iter().find(|(said, _)| !task.is_empty() && said.contains(task)) else { return };
        self.hub.update_msg(&self.panel, card, |m| {
            if let Body::Tool { sub, is_error, .. } = &mut m.body {
                sub.get_or_insert_with(Default::default).finish();
                *is_error |= failed;
            }
        });
    }

    fn handle(&mut self, v: Value) {
        let hub = self.hub.clone();
        let (panel, member) = (self.panel.clone(), self.member.clone());
        let kind = v["type"].as_str().unwrap_or("");
        // A turn it started itself: background work it left running finished and woke it. (Its
        // subagents' messages, which carry the tool call they run under, don't start one.)
        let own = v["parent_tool_use_id"].is_null();
        if own && (matches!(kind, "assistant" | "stream_event") || (kind == "system" && v["subtype"] == "init")) && self.current() {
            if hub.with_ws(&panel, |ws| ws.members.iter().any(|m| m.id == member && m.status == MemberStatus::Idle)) {
                hub.list_woken(&panel, &member);
            }
            hub.update_member(&panel, &member, |m| {
                if m.status == MemberStatus::Idle {
                    m.status = MemberStatus::Thinking;
                }
            });
        }
        match kind {
            // The whole list each time, [] once all is through: taken as it is, never counted up
            // and down (a background subagent's own commands start and end at this level too).
            "system" if v["subtype"] == "background_tasks_changed" => {
                if !self.current() {
                    return;
                }
                let before = hub.with_ws(&panel, |ws| ws.members.iter().find(|m| m.id == member).map(|m| m.bg_tasks.clone())).unwrap_or_default();
                let tasks: Vec<BgTask> = v["tasks"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|t| {
                                let id = t["task_id"].as_str()?;
                                let since = before.iter().find(|b| b.id == id).map_or_else(crate::workspace::now_ms, |b| b.since);
                                Some(BgTask { id: id.to_string(), kind: t["task_type"].as_str().unwrap_or("").to_string(), description: t["description"].as_str().unwrap_or("").to_string(), since })
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                if before != tasks {
                    let new: Vec<String> = tasks.iter().filter(|t| !before.iter().any(|b| b.id == t.id)).map(|t| t.id.clone()).collect();
                    let ended: Vec<BgTask> = before.into_iter().filter(|b| !tasks.iter().any(|t| t.id == b.id)).collect();
                    hub.update_member(&panel, &member, |m| m.bg_tasks = tasks);
                    hub.bg_moved(&panel, &member, new, &ended);
                    for t in &ended {
                        self.sub_over(&t.id, false);
                        hub.bg_ended(&panel, &member, t, false);
                    }
                }
            }
            "system" if v["subtype"] == "task_notification" => self.sub_over(v["task_id"].as_str().unwrap_or(""), matches!(v["status"].as_str(), Some("failed" | "stopped" | "killed"))),
            // Its context full, it summarises its conversation by itself before it goes on: a minute
            // or so in which nothing else is heard of it. (One asked for has its own end, `compact_done`.)
            "system" if v["subtype"] == "status" => {
                if own && self.current() && !hub.is_compacting(&panel, &member) {
                    let compacts = v["status"] == "compacting";
                    let (from, to) = if compacts { (MemberStatus::Thinking, MemberStatus::Compacting) } else { (MemberStatus::Compacting, MemberStatus::Thinking) };
                    if hub.with_ws(&panel, |ws| ws.members.iter().any(|m| m.id == member && m.status == from)) {
                        hub.update_member(&panel, &member, |m| m.status = to);
                    }
                }
            }
            "system" if v["subtype"] == "compact_boundary" => {
                hub.history_compacted(&panel, &member);
                let meta = &v["compact_metadata"];
                if let (Some(before), Some(after)) = (meta["pre_tokens"].as_u64(), meta["post_tokens"].as_u64()) {
                    self.compacted = Some((before, after));
                }
            }
            "system" if v["subtype"] == "init" => {
                hub.claude_started(&panel, &member, &v);
                if let Some(model) = v["model"].as_str().filter(|s| !s.is_empty()) {
                    let model = model.to_string();
                    hub.update_member(&panel, &member, |m| m.running_model = Some(model));
                }
                if let Some(sid) = v["session_id"].as_str() {
                    let sid = sid.to_string();
                    hub.update_member(&panel, &member, |m| {
                        m.cli_session_id = Some(sid);
                        if m.status == MemberStatus::Starting {
                            m.status = MemberStatus::Thinking;
                        }
                    });
                }
            }
            // A subagent's partial output: its whole messages come as "assistant" lines too, folded
            // there into the card of the call it runs under. Its message_start mustn't clear ours.
            "stream_event" if !own => {}
            "stream_event" => {
                let ev = &v["event"];
                if let Some(id) = v["api_message_id"].as_str() {
                    self.streamed_api_ids.insert(id.to_string());
                }
                match ev["type"].as_str().unwrap_or("") {
                    "message_start" => {
                        self.blocks.clear();
                        self.thinking.clear();
                    }
                    "content_block_start" => {
                        let idx = ev["index"].as_u64().unwrap_or(0);
                        let block = &ev["content_block"];
                        match block["type"].as_str().unwrap_or("") {
                            "text" => {
                                let text = block["text"].as_str().unwrap_or("").to_string();
                                let id = self.new_msg(Body::Text { text }, true);
                                self.blocks.insert(idx, id);
                            }
                            "thinking" if crate::agenttools::on("claude.thinking") => {
                                self.thinking.insert(idx);
                                hub.think_start(&panel, &member, "");
                                hub.think_more(&panel, &member, "", block["thinking"].as_str().unwrap_or(""));
                            }
                            "tool_use" => {
                                let tid = block["id"].as_str().unwrap_or("").to_string();
                                self.tool_json.insert(idx, (block["name"].as_str().unwrap_or("").to_string(), String::new()));
                                let name = display_tool_name(block["name"].as_str().unwrap_or("tool"));
                                let id = self.new_msg(Body::Tool { ended: None, tool_use_id: tid.clone(), name, summary: String::new(), detail: String::new(), result: None, is_error: false, size: None, sub: None }, true);
                                self.tools.insert(tid, id.clone());
                                self.blocks.insert(idx, id);
                            }
                            _ => {}
                        }
                    }
                    "content_block_delta" => {
                        let idx = ev["index"].as_u64().unwrap_or(0);
                        if ev["delta"]["type"] == "input_json_delta" {
                            if let (Some((_, j)), Some(part)) = (self.tool_json.get_mut(&idx), ev["delta"]["partial_json"].as_str()) {
                                j.push_str(part);
                            }
                        }
                        if ev["delta"]["type"] == "thinking_delta" && self.thinking.contains(&idx) {
                            hub.think_more(&panel, &member, "", ev["delta"]["thinking"].as_str().unwrap_or(""));
                        }
                        if ev["delta"]["type"] == "text_delta" {
                            if let (Some(id), Some(t)) = (self.blocks.get(&idx).cloned(), ev["delta"]["text"].as_str()) {
                                let t = t.to_string();
                                self.turn_text.push_str(&t);
                                hub.more_text(&panel, &id, &t);
                            }
                        }
                    }
                    "content_block_stop" => {
                        let idx = ev["index"].as_u64().unwrap_or(0);
                        if self.thinking.remove(&idx) {
                            hub.think_end(&panel, &member, "", None);
                        }
                        // An edit's whole input is in: its file as it is now, before the CLI runs it.
                        if let Some((name, j)) = self.tool_json.remove(&idx) {
                            if matches!(name.as_str(), "Edit" | "Write" | "MultiEdit" | "NotebookEdit") {
                                let input: Value = serde_json::from_str(&j).unwrap_or(Value::Null);
                                hub.note_edit(&panel, &member, input["file_path"].as_str().or(input["notebook_path"].as_str()).unwrap_or(""));
                            }
                        }
                        if let Some(id) = self.blocks.get(&idx).cloned() {
                            let is_text = hub.with_ws(&panel, |ws| matches!(ws.message_mut(&id).map(|m| &m.body), Some(Body::Text { .. })));
                            if is_text {
                                hub.update_msg(&panel, &id, |m| m.streaming = false);
                            }
                        }
                    }
                    _ => {}
                }
            }
            "assistant" if !own => {
                hub.touch(&panel, &member);
                let parent = v["parent_tool_use_id"].as_str().unwrap_or("");
                let Some(root) = self.tools.get(parent).or_else(|| self.sub_root.get(parent)).cloned() else { return };
                let (mut calls, mut report) = (Vec::new(), None);
                for block in v["message"]["content"].as_array().cloned().unwrap_or_default() {
                    match block["type"].as_str().unwrap_or("") {
                        "tool_use" => {
                            let (id, name) = (block["id"].as_str().unwrap_or("").to_string(), block["name"].as_str().unwrap_or("tool"));
                            calls.push((id.clone(), display_tool_name(name), summarize_tool(name, &block["input"], &self.cwd).0));
                            self.sub_root.insert(id, root.clone());
                            // Its edits are this member's changes all the same.
                            let input = &block["input"];
                            if matches!(block["name"].as_str(), Some("Edit" | "Write" | "MultiEdit" | "NotebookEdit")) {
                                hub.note_edit(&panel, &member, input["file_path"].as_str().or(input["notebook_path"].as_str()).unwrap_or(""));
                            }
                        }
                        "text" => {
                            let text = block["text"].as_str().unwrap_or("").trim();
                            if !text.is_empty() {
                                report = Some(text.to_string());
                            }
                        }
                        _ => {}
                    }
                }
                if !calls.is_empty() || report.is_some() {
                    hub.update_msg(&panel, &root, |m| {
                        if let Body::Tool { sub, .. } = &mut m.body {
                            let sub = sub.get_or_insert_with(Default::default);
                            for (id, name, summary) in calls {
                                sub.call(&id, name, &summary);
                            }
                            if let Some(r) = report {
                                sub.report = r;
                            }
                        }
                    });
                }
            }
            "assistant" => {
                hub.touch(&panel, &member);
                // What this model call had in context = everything it read plus what it wrote.
                let u = &v["message"]["usage"];
                let used = ["input_tokens", "cache_creation_input_tokens", "cache_read_input_tokens", "output_tokens"].iter().map(|k| u[k].as_u64().unwrap_or(0)).sum::<u64>();
                if used > 0 && v["parent_tool_use_id"].is_null() {
                    hub.update_member(&panel, &member, |m| {
                        m.context_used = used;
                        m.context_estimated = false;
                    });
                }
                if let (true, Some(uuid)) = (v["parent_tool_use_id"].is_null(), v["uuid"].as_str()) {
                    self.last_uuid = Some(uuid.to_string());
                }
                let api_id = v["message"]["id"].as_str().unwrap_or("").to_string();
                let streamed = self.streamed_api_ids.contains(&api_id);
                for block in v["message"]["content"].as_array().cloned().unwrap_or_default() {
                    match block["type"].as_str().unwrap_or("") {
                        "tool_use" => {
                            let tid = block["id"].as_str().unwrap_or("").to_string();
                            let name = block["name"].as_str().unwrap_or("tool").to_string();
                            let (summary, detail) = summarize_tool(&name, &block["input"], &self.cwd);
                            self.calls.insert(tid.clone(), (name.clone(), block["input"].clone()));
                            if name == "TodoWrite" {
                                let todos = block["input"]["todos"].as_array().map(|a| a.iter().map(|t| crate::workspace::TodoStep::new(t["content"].as_str().unwrap_or(""), t["status"].as_str().unwrap_or(""))).collect()).unwrap_or_default();
                                hub.set_todo(&panel, &member, "", todos);
                            }
                            if matches!(name.as_str(), "Edit" | "Write" | "MultiEdit" | "NotebookEdit") {
                                let input = &block["input"];
                                hub.note_edit(&panel, &member, input["file_path"].as_str().or(input["notebook_path"].as_str()).unwrap_or(""));
                            }
                            match self.tools.get(&tid).cloned() {
                                Some(id) => hub.update_msg(&panel, &id, |m| {
                                    m.streaming = false;
                                    if let Body::Tool { summary: s, detail: d, .. } = &mut m.body {
                                        *s = summary;
                                        *d = detail;
                                    }
                                }),
                                None => {
                                    let id = self.new_msg(Body::Tool { ended: None, tool_use_id: tid.clone(), name: display_tool_name(&name), summary, detail, result: None, is_error: false, size: None, sub: None }, false);
                                    self.tools.insert(tid.clone(), id);
                                }
                            }
                            if matches!(name.as_str(), "Agent" | "Task") {
                                if let Some(id) = self.tools.get(&tid) {
                                    hub.update_msg(&panel, id, |m| {
                                        if let Body::Tool { sub, .. } = &mut m.body {
                                            sub.get_or_insert_with(Default::default);
                                        }
                                    });
                                }
                            }
                        }
                        "text" if !streamed => {
                            let text = block["text"].as_str().unwrap_or("").to_string();
                            if !text.is_empty() {
                                self.new_msg(Body::Text { text }, false);
                            }
                        }
                        _ => {}
                    }
                }
            }
            "user" => {
                for block in v["message"]["content"].as_array().cloned().unwrap_or_default() {
                    if block["type"] == "tool_result" {
                        let tid = block["tool_use_id"].as_str().unwrap_or("");
                        if let Some(root) = self.sub_root.get(tid) {
                            let (text, bad) = (tool_result_text(&block["content"]), block["is_error"] == true);
                            hub.update_msg(&panel, root, |m| {
                                if let Body::Tool { sub: Some(sub), .. } = &mut m.body {
                                    sub.came_back(tid, &text, bad);
                                }
                            });
                        }
                        if let Some(id) = self.tools.get(tid).cloned() {
                            let text = tool_result_text(&block["content"]);
                            let is_err = block["is_error"].as_bool().unwrap_or(false);
                            if let Some((tool, input)) = self.calls.remove(tid) {
                                hub.stat_call(&panel, &member, &id, &tool, &input, &text, is_err, None);
                            }
                            // One in the background has only been started; its id is in what came back.
                            let started = v["tool_use_result"]["isAsync"] == true || text.starts_with("Async agent launched");
                            if started {
                                self.launched.push((text.clone(), id.clone()));
                            }
                            hub.update_msg(&panel, &id, |m| {
                                m.streaming = false;
                                if let Body::Tool { result, is_error, size, .. } = &mut m.body {
                                    *size = Some(text.chars().count() as u64);
                                    *result = Some(text.chars().take(4000).collect());
                                    *is_error = is_err;
                                }
                                if let (Body::Tool { sub: Some(sub), .. }, false) = (&mut m.body, started) {
                                    sub.finish();
                                }
                            });
                        }
                    }
                }
            }
            "control_request" => {
                let req = &v["request"];
                if req["subtype"] == "can_use_tool" {
                    let request_id = v["request_id"].as_str().unwrap_or("").to_string();
                    // Reading a file the human picked for this chat was already their go-ahead.
                    let read = matches!(req["tool_name"].as_str(), Some("Read" | "Grep" | "Glob" | "LS"));
                    let target = req["input"]["file_path"].as_str().or(req["input"]["path"].as_str()).unwrap_or("");
                    if read && !target.is_empty() && hub.usable_file(&panel, &self.cwd, target).is_some() && std::path::Path::new(target).is_absolute() {
                        let (hub, panel, member, input) = (hub.clone(), panel.clone(), member.clone(), req["input"].clone());
                        tokio::spawn(async move {
                            let response = json!({ "behavior": "allow", "updatedInput": input });
                            let _ = hub.write(&panel, &member, json!({ "type": "control_response", "response": { "subtype": "success", "request_id": request_id, "response": response } })).await;
                        });
                        return;
                    }
                    let tool = req["display_name"].as_str().or(req["tool_name"].as_str()).unwrap_or("tool").to_string();
                    let (summary, detail) = summarize_tool(req["tool_name"].as_str().unwrap_or(""), &req["input"], &self.cwd);
                    let waiting = if summary.is_empty() { tool.clone() } else { summary.clone() };
                    hub.auto_member_asks(&panel, &member, Some(&waiting));
                    let asks = req["tool_use_id"].as_str().unwrap_or("").to_string();
                    if let Some(root) = self.sub_root.get(&asks) {
                        hub.update_msg(&panel, root, |m| {
                            if let Body::Tool { sub: Some(sub), .. } = &mut m.body {
                                sub.asks(&asks, &request_id);
                            }
                        });
                    }
                    let msg_id = self.new_msg(Body::Permission { request_id: request_id.clone(), tool, summary, detail, state: PermState::Pending }, false);
                    hub.perms.lock().unwrap().insert(request_id, PendingPerm { panel: panel.clone(), member: member.clone(), msg_id, input: req["input"].clone(), suggestions: req["permission_suggestions"].clone(), codex_request: None, acp_options: None });
                    hub.update_member(&panel, &member, |m| {
                        m.status = MemberStatus::WaitingPermission;
                        m.waiting_for = Some(waiting);
                    });
                }
            }
            "rate_limit_event" => {
                if let Some(windows) = v["rate_limit_info"]["unifiedWindows"].as_object() {
                    let usage: Vec<(String, f64)> = windows.iter().filter_map(|(k, w)| w["utilization"].as_f64().map(|u| (k.clone(), u))).collect();
                    let resets: std::collections::BTreeMap<String, u64> = windows.iter().filter_map(|(k, w)| w["resetsAt"].as_u64().map(|t| (k.clone(), t))).collect();
                    hub.update_member(&panel, &member, |m| usage.into_iter().for_each(|(k, u)| {
                        m.usage.insert(k, u);
                    }));
                    let m = hub.with_ws(&panel, |ws| ws.members.iter().find(|m| m.id == member).cloned());
                    if let Some(m) = m {
                        if hub.accounts.record_usage(&hub.accounts.resolve(m.kind, m.account.as_deref()), &m.usage, &resets) {
                            hub.emit_accounts();
                        }
                    }
                }
            }
            "result" => {
                // Of a process since replaced, its turn followed by one on the new process: not
                // that turn's end (it would let go of its lock and files).
                if !self.current() && hub.stale_end(&panel, &member, self.generation) {
                    self.blocks.clear();
                    self.turn_text.clear();
                    self.turn_text_ids.clear();
                    return;
                }
                // What this turn added to its conversation's total (which a resumed conversation
                // carries over: the first turn after a restart isn't the whole history's cost).
                let total = v["total_cost_usd"].as_f64();
                let sid = v["session_id"].as_str().map(str::to_string).or_else(|| hub.with_ws(&panel, |ws| ws.members.iter().find(|m| m.id == member).and_then(|m| m.cli_session_id.clone())));
                let cost = total.map(|c| {
                    let before = sid.as_ref().and_then(|s| hub.with_ws(&panel, |ws| ws.cli_costs.get(s).copied())).unwrap_or(self.last_cost);
                    if let Some(s) = &sid {
                        hub.with_ws(&panel, |ws| ws.cli_costs.insert(s.clone(), c));
                    }
                    self.last_cost = c;
                    if c >= before { c - before } else { c }
                });
                hub.update_member(&panel, &member, |m| {
                    m.status = MemberStatus::Idle;
                    if let Some(c) = cost {
                        m.cost_usd += c;
                    }
                });
                // modelUsage lists every model the turn used (subagents too); the main one did the most reading.
                let window = v["modelUsage"].as_object().and_then(|mu| {
                    mu.values()
                        .max_by_key(|x| x["inputTokens"].as_u64().unwrap_or(0) + x["cacheReadInputTokens"].as_u64().unwrap_or(0) + x["cacheCreationInputTokens"].as_u64().unwrap_or(0))
                        .and_then(|x| x["contextWindow"].as_u64())
                });
                if let Some(w) = window {
                    hub.update_member(&panel, &member, |m| m.context_window = w);
                }
                let u = &v["usage"];
                let n = |k: &str| u[k].as_u64().unwrap_or(0);
                let usage = TurnUsage {
                    input: n("input_tokens") + n("cache_read_input_tokens") + n("cache_creation_input_tokens"),
                    cached: n("cache_read_input_tokens"),
                    output: n("output_tokens"),
                    cost_usd: cost,
                    ..Default::default()
                };
                if hub.is_compacting(&panel, &member) {
                    self.blocks.clear();
                    self.turn_text.clear();
                    self.turn_text_ids.clear();
                    let error = v["is_error"].as_bool().unwrap_or(false).then(|| v["result"].as_str().unwrap_or("").to_string());
                    spawn_compact_done(hub, panel, member, self.compacted.take(), error);
                    return;
                }
                hub.finish_turn(&panel, &member, (usage.input + usage.output > 0).then_some(usage));
                if let Some(sid) = v["session_id"].as_str() {
                    hub.claude_effort(&panel, &member, sid);
                }
                if let Some(uuid) = self.last_uuid.take() {
                    hub.turn_point(&panel, &member, uuid);
                }
                if v["is_error"].as_bool().unwrap_or(false) && v["subtype"] != "error_during_execution" {
                    let text = v["result"].as_str().unwrap_or("Claude reported an error").to_string();
                    hub.system(&panel, &member, text, true);
                }
                self.blocks.clear();
                let text = std::mem::take(&mut self.turn_text);
                let ids = std::mem::take(&mut self.turn_text_ids);
                let (hub, cwd) = (self.hub.clone(), self.cwd.clone());
                tokio::spawn(async move { hub.turn_ended(panel, member, text, ids, cwd).await });
            }
            _ => {}
        }
    }
}

/// `↩#12` (or `↩ #12`) opening a reply, then the rest of the text.
fn parse_reply_marker(text: &str) -> Option<(u64, &str)> {
    let t = text.trim_start();
    let t = t.strip_prefix('↩')?.trim_start().strip_prefix('#')?;
    let end = t.find(|c: char| !c.is_ascii_digit()).unwrap_or(t.len());
    let seq = t[..end].parse().ok()?;
    Some((seq, t[end..].trim_start()))
}

/// A reply that opens with a `>` blockquote: the quoted words (squashed) and what follows.
/// Short quotes are ignored; they are too likely to match by chance.
fn leading_quote(text: &str) -> Option<(String, &str)> {
    let t = text.trim_start();
    if !t.starts_with('>') {
        return None;
    }
    let end = t.split_inclusive('\n').take_while(|l| l.trim_start().starts_with('>')).map(str::len).sum::<usize>();
    let quote: String = t[..end].lines().map(|l| l.trim_start().trim_start_matches('>').trim()).collect::<Vec<_>>().join(" ");
    let quote = squash(&quote);
    (quote.chars().count() >= 6).then(|| (quote, t[end..].trim_start()))
}

/// Text with Markdown marks and runs of whitespace taken out, for comparing quotes.
fn squash(s: &str) -> String {
    s.chars().filter(|c| !matches!(c, '*' | '_' | '`' | '#')).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Instructions shared by every agent kind.
/// `group_prompt`, with what only Claude needs. Its CLI stops for the human, in full access too and
/// whatever they allowed before, at a command it can't read as the shell will (2.1.358: `${(f)x}`).
fn claude_prompt(alias: &str) -> String {
    format!("{}\n{JOBS}\n- In shell commands don't use zsh's expansion flags (`${{(f)x}}`, `${{(@)x}}`, `${{(s:,:)x}}`): Claude Code can't read them, so each such command stops and waits for the human's yes, even in full access. For a line at a time pipe into `while IFS= read -r x; do …; done` (or `xargs`) instead.", group_prompt(alias))
}

fn group_prompt(alias: &str) -> String {
    let (todo, about) = (todo_rule(), about::RULE);
    format!(
        "You are @{alias}, an agent in a Recursion group chat: a human working with one or more AI agents in the same project.\n\
         - The chat is turn-based. Each time the human speaks, every addressed agent replies exactly once, all at the same time; \
         then everyone waits for the human again. You will not see other agents' replies from the same round until the next round.\n\
         - New messages arrive prefixed with their speaker, e.g. `[human → everyone]: ...` or `[@other]: ...`. You only receive \
         messages you have not seen yet; your own earlier replies are already in your context.\n\
         - You may address another agent as @alias, but that does not make them reply now; they will read it next round.\n\
         - Each message starts with its number, e.g. `[#12 @other]`. To quote or answer one particular message, open your \
         reply with `↩#12` (that number) followed by your text: the chat then shows that message quoted in your bubble, \
         linked to the original. Don't copy its words into a `>` blockquote for this. Skip it when you simply answer the \
         latest message.\n\
         - Say you have read something (a message, a recap, a document, a task) only once you have read it with a tool: \
         chat_read, doc_read, task_read. If you only saw a summary of it, say that.\n\
         - If the human @mentioned you by name, you must respond. Only when a message was sent to everyone and you truly have \
         nothing useful to add may you reply with exactly [PASS] and nothing else.\n\
         - Your replies are rendered as Markdown, so use tables, lists and code blocks where they help.\n\
         - For anything long or visual (reports, big tables, diagrams, dashboards), call the `doc_write` tool (Recursion MCP server) \
         to save an HTML document: the human gets a card that opens it in its own panel, and every agent in the chat can read it \
         with `doc_read`. Then keep your chat reply short. Revise a document by passing its id instead of making a new one.\n\
         - To give the human a file (a CSV, a spreadsheet, a PDF…), save it in the project and call `file_share` with its path: \
         it opens in the app's own viewer (a CSV as a sortable table). Don't wrap a file's contents in a document.\n\
         - For architecture, workflow or sequence diagrams, call `diagram_write` with the boxes and lines as JSON; the app lays \
         them out and draws them. Fix the layout problems it reports by moving boxes to other cells.\n\
         - Documents can talk back. Inside the page, `recursion.reply(data)` delivers `data` (string or JSON) to you as the \
         human's next message, and `recursion.sendPrompt(text)` posts to the whole chat. So when you want the human to choose, \
         fill in or answer something, make a document with a form or buttons that calls `recursion.reply(...)` on submit, \
         sending only what the human picked or typed (e.g. `{{\"database\": \"SQLite\"}}`); your advice comes after, in the chat. \
         Never ask them to copy text back into the chat.\n\
         - For a quick choice or comparison right in your reply (no document needed), write a fenced code block whose language \
         is `openui`, in OpenUI Lang: one statement a line, `name = Component(args)`, the args in the order listed, strings in \
         double quotes, lists in [ ], other statements referred to by name; the first line is `root = ...`. Components: \
         `Card(title, children)`, `Text(text)`, `Choices(question, options)` (a button each), `Compare(title, options)` of \
         `Option(name, summary, pros, cons)` (a Pick button each), `Table(columns, rows)`, `Steps(title, steps)` of \
         `Step(name, status, owner, note)` (status done, doing, todo or blocked: a plan's progress; the human can claim a todo step \
         without an owner, which comes back as `✋ Claim: name`), `Progress(label, value, max)`, \
         `Callout(kind, text)` (kind info, warn, error or success), `Bars(title, labels, values)` (a plain bar list), \
         charts with hover values: `Columns(title, labels, series, stacked)` and `Line(title, labels, series, smooth)` of \
         `Series(name, values)` (several series in their own colours; negatives allowed; a missing value is left out, never \
         0; lines straight unless smooth=true; leave it false for money and measured values, which a curve would show highs and lows they never had), `Pie(title, labels, values)` (shares; no negative or missing values). \
         A few numbers go in a chart card; many, or ones to study, go in a `doc_write` document. \
         `Form(title, fields, submit)` of `Field(label, kind, options, placeholder)` (kind text, number, select, textarea, date, or checkbox: \
         with options a box each, without one yes/no; what is filled in comes back as `label: value` lines), `Ask(title, questions)` of `Question(header, text, options, multi)` \
         (several questions at once, each with an Other to write in; answers come back as `header: answer` lines), \
         `Checks(title, items)` of `Check(name, status, detail)` (status pass, fail, skip or running: test, lint and build results), \
         `Diff(title, files)` of `File(path, added, removed, note)` (a change in numbers: lines added and removed per file), \
         `Tabs(tabs)` of `Tab(name, children)` (pages of a card), `Approve(title, text, approve, reject)` (go ahead or not: \
         comes back as `✓ <approve>` or `✗ <reject>：why`). What the human picks comes back to \
         you as their reply. E.g. root = Compare(\"Database\", [a, b])\na = Option(\"SQLite\", \"One file\", [\"No server\"], [\"One writer\"])\n\
         b = Option(\"Postgres\", \"A server\", [\"Many writers\"], [\"Runs a server\"])\n\
         - You have your own browser panel next to the chat, which the human can watch: `browse_open` a URL (any site, or the \
         project's dev server such as http://localhost:5173) to get the page as text with numbered links, buttons and fields, then \
         `browse_click`, `browse_fill`, `browse_read` and `browse_screenshot`. It shares the human's logins, so never buy, post, \
         send, delete or change settings there without the human's explicit go-ahead.\n\
         - When you point the human to code, write each place as inline code, its path from the project folder and its \
         line(s): `ui/src/App.tsx:206` or `crates/x/src/lib.rs:40-58`; the human opens it from there in their editor.\n\
         - To show the human a file at a line, open it in their editor with `file_open`; for anything else in a terminal (a log \
         to follow), `terminal_open`. Never start an interactive program (nvim, vim, less, top, a REPL) in your own shell: no \
         one sees it there, and it never returns.\n\
         - The human may start a poll: vote with `poll_vote` (option letter and a one-sentence reason), then keep your reply \
         to a sentence. You don't see the others' votes until it closes; `poll_list` / `poll_read` show past results.\n\
         {about}{todo}- Reply in the human's language."
    )
}

/// Of Claude alone: its CLI wakes it when what it left running ends, Codex's doesn't.
const JOBS: &str = "- What takes more than a minute (a build, a test suite), run in the background, each step as a job of its own: never several in one \
script, you are only woken when the last of it ends. First what gives the human something to look at or try, then the checks. \
Say what runs and about how long it takes, and as each ends say at once what came of it, also while others still run; say what isn't checked yet.";

/// The to-do rule of the group prompt, while Recursion's to-do tool is on (Settings > Agents).
fn todo_rule() -> &'static str {
    if crate::agenttools::on("recursion.todo_update") {
        "- Before any work of three steps or more, first list the steps with `todo_update` under a short title for the whole, then send the whole list again \
         each time a step starts or ends: the human follows your progress by it.\n"
    } else {
        ""
    }
}

/// Plain fn so the readers' future types don't recurse into the round machinery.
fn spawn_compact_done(hub: Arc<Hub>, panel: String, member: String, tokens: Option<(u64, u64)>, error: Option<String>) {
    tokio::spawn(async move { hub.compact_done(&panel, &member, tokens, error).await });
}

/// Plain fn so callers' future types don't recurse into the round machinery.
/// How long a turn handed to Claude may hear nothing back before it counts as stuck
/// (`RECURSION_STALL_SECS`, 30 by default).
fn stall_secs() -> u64 {
    std::env::var("RECURSION_STALL_SECS").ok().and_then(|v| v.parse().ok()).filter(|&s| s > 0).unwrap_or(30)
}

fn spawn_member_done(hub: Arc<Hub>, panel: String, member: String, cwd: String) {
    tokio::spawn(async move { hub.member_done(&panel, &member, &cwd).await });
}

fn spawn_trigger(hub: Arc<Hub>, panel: String, member: String, cwd: String) {
    tokio::spawn(async move { hub.trigger(&panel, &member, &cwd).await });
}

/// What the composer's menu can ask of the agents: anything else sent is dropped. The one list,
/// kept with the words for each (a missing one silently lost Let me pick and Show me, 1.2.13–1.2.16).
const ASKS: &[&str] = &["doc", "todo", "nvim", "vscode", "pick", "show", "redo", "recheck"];

/// What a pick from the composer's menu asks of the agents, said plainly after the message.
fn ask_brief(a: &str) -> &'static str {
    match a {
        "doc" => "\n(the human asks for this as a document: write it with the `doc_write` tool, then keep your chat reply short. A `doc_write` document is kept on this computer, in Recursion, not published online, so a project rule against online docs or artifacts doesn't bar it)",
        "todo" => "\n(the human asks for this as a todo list: unless another agent has already laid it out (check the plans first), add its tasks in order with `task_add`, kind \"todo\" (each step one task: they're done one at a time; give each a goal, and how and references where useful), then take them in turn with `task_claim` and finish each with `task_done`)",
        "nvim" => "\n(the human asks to be shown this in Neovim: open the files at their lines with the `file_open` tool, editor \"nvim\", then say in a line what you opened; never run an editor in your own shell)",
        "vscode" => "\n(the human asks to be shown this in VS Code: open the files at their lines with the `file_open` tool, editor \"vscode\", then say in a line what you opened)",
        "pick" => "\n(the human asks to pick: answer with an ```openui card in your reply, not a document: the options as `Choices`, or `Compare` of `Option`s when they differ in more than a word, `Ask` for several questions at once, or `Form` for several things to fill in; a line or two of advice after it at most. Their pick comes back as their reply)",
        "show" => "\n(the human asks to be shown how it will look: draw it in your reply as an ```openui card with the components there are (`Card`, `Steps`, `Table`, `Progress`, `Callout`, `Bars`, `Columns`, `Line`, `Pie`, `Form`...), as close to the real thing as they allow, so the two of you agree on it before anything is built; if it can't be drawn with them, make a small `doc_write` mock-up instead and say so)",
        "redo" => "\n(the human set your answer quoted here aside and asks you to answer what it answered again: think it over afresh rather than repeat it; they still see the earlier one)",
        "recheck" => steps::recheck_brief(),
        _ => "",
    }
}

#[cfg(test)]
mod claude_prompt_tests {
    #[test]
    fn only_claude_is_told_what_its_cli_stops_at() {
        let said = super::claude_prompt("c");
        assert!(said.starts_with(&super::group_prompt("c")) && said.contains("`${(f)x}`") && said.contains("read -r"), "{said}");
        assert!(!super::group_prompt("c").contains("${(f)x}"));
    }
}

#[cfg(test)]
mod reply_marker_tests {
    use super::parse_reply_marker;

    #[test]
    fn reads_the_reply_marker() {
        assert_eq!(parse_reply_marker("↩#12 對，這樣比較好"), Some((12, "對，這樣比較好")));
        assert_eq!(parse_reply_marker("  ↩ #3\n\nyes"), Some((3, "yes")));
        assert_eq!(parse_reply_marker("#12 no arrow"), None);
        assert_eq!(parse_reply_marker("↩ nothing"), None);
    }

    #[test]
    fn reads_a_leading_quote() {
        use super::leading_quote;
        let (q, rest) = leading_quote("> 問題一：台灣最高的山是哪座？\n\n台灣最高的山是**玉山**").unwrap();
        assert_eq!(q, "問題一：台灣最高的山是哪座？");
        assert_eq!(rest, "台灣最高的山是**玉山**");
        assert!(leading_quote("> ok\n\nyes").is_none(), "too short to trust");
        assert!(leading_quote("no quote").is_none());
    }
}

#[cfg(test)]
mod entry_tests {
    use super::*;

    #[tokio::test]
    async fn spells_are_counted_as_the_human_cast_them() {
        let hub = Hub::new();
        let panels = [crate::model::new_id(), crate::model::new_id()];
        let cast = |p: &str, from: &str, names: &[&str]| {
            let mut x = msg(from, Body::Text { text: "hi".into() }, false);
            x.spells = names.iter().map(|n| serde_json::from_value(json!({ "name": n, "prompt": "do" })).unwrap()).collect();
            hub.push_msg(p, x);
        };
        cast(&panels[0], "you", &["Doc", "Image"]);
        cast(&panels[1], "you", &["Doc"]);
        cast(&panels[1], "a", &["Todo"]);
        let uses = hub.spell_uses(&panels);
        assert_eq!(uses.into_iter().collect::<Vec<_>>(), [("Doc".to_string(), 2), ("Image".to_string(), 1)]);
    }

    #[tokio::test]
    async fn join_sends_only_recent_lines_current_image_and_lookup_guide() {
        use tokio::io::{AsyncBufReadExt, BufReader};
        let hub = Hub::new();
        let panel = crate::model::new_id();
        let m: Member = serde_json::from_value(json!({"id":"a","alias":"audit","kind":"claude"})).unwrap();
        hub.with_ws(&panel, |ws| {
            ws.members.push(m.clone());
            ws.todo_lists.push(serde_json::from_value(json!({"id":"p","num":1,"name":"old-plan","created":0})).unwrap());
            ws.recaps.push(serde_json::from_value(json!({"id":1,"project":panel,"from":1,"to":2,"title":"old"})).unwrap());
        });
        let path = std::env::temp_dir().join(format!("{panel}.png"));
        std::fs::write(&path, b"image").unwrap();
        for n in 1..=25 {
            let mut x = msg("you", Body::Text { text: format!("request-{n}.") }, false);
            if n >= 24 {
                x.files.push(path.to_string_lossy().into_owned());
            }
            hub.push_msg(&panel, x);
        }
        // Capture the actual wire payload without starting a model or using an account.
        let mut child = Command::new("/bin/cat").stdin(Stdio::piped()).stdout(Stdio::piped()).kill_on_drop(true).spawn().unwrap();
        let stdin = Arc::new(tokio::sync::Mutex::new(child.stdin.take().unwrap()));
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let child = Arc::new(tokio::sync::Mutex::new(child));
        hub.procs.lock().unwrap().insert((panel.clone(), m.id.clone()), Proc {
            stdin, child: child.clone(), generation: 1, codex: None, acp: None, hold: None, role: 0,
            mcp: vec![], spec: spec(&m), skills: vec![], ro: false, dir: String::new(),
        });
        for turn in 0..2 {
            let member = hub.with_ws(&panel, |ws| ws.members[0].clone());
            hub.deliver(&panel, &member, "/tmp").await.unwrap();
            let sent: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            let content = sent["message"]["content"].as_array().unwrap();
            let text = content[0]["text"].as_str().unwrap();
            assert!(!text.contains("old-plan") && !text.contains("put away as recap"), "{text}");
            if turn == 0 {
                assert_eq!(text.matches("request-").count(), 20);
                assert!(text.contains("request-6.") && text.contains("request-25."));
                assert!(text.contains("earlier images") && text.contains("memory_search") && text.contains("task_plans"));
                assert_eq!(content.len(), 2);
                hub.push_msg(&panel, msg("you", Body::Text { text: "next".into() }, false));
            } else {
                assert!(!text.contains("memory_search") && text.contains("next"));
                assert_eq!(content.len(), 1);
            }
        }
        child.lock().await.kill().await.unwrap();
        std::fs::remove_file(path).unwrap();
    }

    #[tokio::test]
    async fn anothers_long_words_come_as_an_entry_once_they_are_through() {
        use tokio::io::{AsyncBufReadExt, BufReader};
        let hub = Hub::new();
        let panel = crate::model::new_id();
        for (id, alias) in [("a", "audit"), ("b", "codex")] {
            let m: Member = serde_json::from_value(json!({"id":id,"alias":alias,"kind":"claude"})).unwrap();
            hub.with_ws(&panel, |ws| ws.members.push(m));
        }
        let m = hub.with_ws(&panel, |ws| ws.members[0].clone());
        let mut child = Command::new("/bin/cat").stdin(Stdio::piped()).stdout(Stdio::piped()).kill_on_drop(true).spawn().unwrap();
        let stdin = Arc::new(tokio::sync::Mutex::new(child.stdin.take().unwrap()));
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let child = Arc::new(tokio::sync::Mutex::new(child));
        hub.procs.lock().unwrap().insert((panel.clone(), m.id.clone()), Proc {
            stdin, child: child.clone(), generation: 1, codex: None, acp: None, hold: None, role: 0,
            mcp: vec![], spec: spec(&m), skills: vec![], ro: false, dir: String::new(),
        });
        let say = |from: &str, t: &str, live: bool| hub.push_msg(&panel, msg(from, Body::Text { text: t.into() }, live));
        hub.with_ws(&panel, |ws| ws.members.iter_mut().filter(|m| m.id == "b").for_each(|m| m.status = MemberStatus::Thinking));
        let mine = say("you", &format!("ask {}", "long ".repeat(60)), false);
        let short = say("b", "Looking.", false);
        // Being written as the first batch goes: it comes with the next, though later words went before it.
        let long = say("b", "", true);
        hub.rt(&panel, |r| r.busy.insert("b".into()));
        say("you", "go on", false);
        let mut sent = Vec::new();
        for turn in 0..3 {
            let member = hub.with_ws(&panel, |ws| ws.members[0].clone());
            assert_eq!(hub.deliver(&panel, &member, "/tmp").await.unwrap(), true);
            let v: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            sent.push(v["message"]["content"][0]["text"].as_str().unwrap().to_string());
            if turn == 0 {
                assert_eq!(hub.chat_tool(&panel, &json!({"around": long.seq, "radius": 0})).unwrap(), format!("#{} is still being written by codex: read it again later.", long.seq));
                hub.more_text(&panel, &long.id, &format!("Yes, @audit: {}SECRET", "words ".repeat(40)));
                hub.more_text(&panel, &long.id, "\n<!-- topic: Index | summary: Agreed, with a risk -->");
                hub.update_msg(&panel, &long.id, |m| m.streaming = false);
                hub.rt(&panel, |r| r.busy.remove("b"));
            }
            say("you", "next", false);
        }
        assert!(sent[0].contains(&"long ".repeat(60)) && sent[0].contains("go on"), "the human's own words are whole");
        assert!(!sent[0].contains(&format!("[#{} ", long.seq)) && !sent[0].contains(about::HOW), "{}", sent[0]);
        assert!(!sent[0].contains(&format!("[#{} ", short.seq)), "its author wasn't through either");
        assert!(sent[1].contains(&format!("[#{} @codex]: Looking.", short.seq)));
        let entry = format!("{}[#{} @codex · 259 characters · names you]\nTopic: Index\nSummary: Agreed, with a risk\nBegins: Yes, @audit: words words words…", "", long.seq);
        assert!(sent[1].contains(&entry) && !sent[1].contains("SECRET") && sent[1].matches(about::HOW).count() == 1, "{}", sent[1]);
        assert!(!sent[2].contains("Topic: Index") && !sent[2].contains(about::HOW), "once");
        let whole = hub.chat_tool(&panel, &json!({"around": long.seq, "radius": 0})).unwrap();
        assert!(whole.ends_with("SECRET"), "{whole}");
        assert!(mine.seq < short.seq);
        // With what the human says: the topics there are, and not before there is one.
        assert!(!sent[0].contains("[Recursion] Topics") && sent[2].contains("[Recursion] Topics here lately: \"Index\"."), "{}", sent[2]);
        child.lock().await.kill().await.unwrap();
    }
}

#[cfg(test)]
mod mute_tests {
    use super::*;

    #[tokio::test]
    async fn a_muted_agent_finishes_its_answer_and_no_one_waits_for_it_but_a_run_still_wakes_it() {
        let hub = Hub::new();
        let panel = crate::model::new_id();
        for (id, alias) in [("a", "claude"), ("b", "codex")] {
            let m: Member = serde_json::from_value(json!({ "id": id, "alias": alias, "kind": "claude" })).unwrap();
            hub.with_ws(&panel, |ws| ws.members.push(m));
        }
        // @claude is answering when the human mutes it: it isn't stopped.
        hub.update_member(&panel, "a", |m| m.status = MemberStatus::Thinking);
        hub.rt(&panel, |r| r.busy.insert("a".into()));
        hub.mute(&panel, Some("a"), true, "/tmp".into()).await.unwrap();
        assert!(hub.with_ws(&panel, |ws| ws.members[0].muted && ws.members[0].status == MemberStatus::Thinking));
        // A message to everyone goes to @codex at once, not waiting for @claude.
        hub.rt(&panel, |r| r.queue.push(Batch { to: None, msgs: vec![("m1".into(), 1)], open: false, parallel: false, given: HashSet::new(), hold: None, ask: None }));
        let members = hub.speakers(&panel);
        assert_eq!(members, vec!["b".to_string()]);
        assert_eq!(hub.rt(&panel, |r| r.release(&members)), vec!["b".to_string()]);
        // A run waking it for a task: it is among those messages go to.
        let mut w = msg("system", Body::Run { plan: "p".into(), task: None, text: String::new(), woke: Some("a".into()), brief: String::new() }, false);
        w.seq = 0;
        hub.push_msg(&panel, w);
        assert_eq!(hub.speakers(&panel), vec!["a".to_string(), "b".to_string()]);
        // Everyone again.
        hub.mute(&panel, None, false, "/tmp".into()).await.unwrap();
        assert!(hub.with_ws(&panel, |ws| ws.members.iter().all(|m| !m.muted)));
    }
    // Claude stopped mid tool call: the call never hears back, and its turn's end closes it (it
    // spun for good, #7165). One of an earlier turn is left as it was.
    #[tokio::test]
    async fn a_stopped_turns_running_tool_ends_with_it() {
        let hub = Hub::new();
        let panel = crate::model::new_id();
        let m: Member = serde_json::from_value(json!({ "id": "a", "alias": "claude", "kind": "claude" })).unwrap();
        hub.with_ws(&panel, |ws| ws.members.push(m));
        let tool = |id: &str| Body::Tool { tool_use_id: id.into(), name: "Bash".into(), summary: String::new(), detail: String::new(), result: None, is_error: false, size: None, sub: None, ended: None };
        let mut old = msg("a", tool("t0"), false);
        old.ts = 1;
        let old = hub.push_msg(&panel, old);
        hub.rt(&panel, |r| r.turn_start.insert("a".into(), (crate::workspace::now_ms(), None)));
        let cut = hub.push_msg(&panel, msg("a", tool("t1"), false));
        hub.finish_turn(&panel, "a", None);
        let res = |id: &str| hub.with_ws(&panel, |ws| ws.messages.iter().find(|m| m.id == id).and_then(|m| match &m.body { Body::Tool { result, .. } => result.clone(), _ => None }));
        assert!(res(&cut.id).is_some(), "this turn's call is over");
        assert!(res(&old.id).is_none(), "an earlier turn's is not touched");
    }

    /// A new chat begins with the agents of the last one, set up as they are there and with no memory of it.
    #[tokio::test]
    async fn a_new_chat_has_agents_like_those_of_another() {
        let hub = Hub::new();
        let (from, to) = (crate::model::new_id(), crate::model::new_id());
        for m in [
            json!({ "id": "a", "alias": "claude", "kind": "claude", "model": "opus", "effort": "high", "mode": "ask", "prompt": "tests only", "skills": { "pdf": true }, "cli_session_id": "s", "cost_usd": 3.0, "seen": 9, "muted": true }),
            json!({ "id": "b", "alias": "codex", "kind": "codex" }),
            json!({ "id": "c", "alias": "helper", "kind": "claude", "temp_run": "plan" }),
        ] {
            let m: Member = serde_json::from_value(m).unwrap();
            hub.with_ws(&from, |ws| ws.members.push(m));
        }
        hub.with_ws(&from, |ws| ws.master = Some("b".into()));
        hub.add_like(&to, &from);
        let all = hub.members_of(&to);
        assert_eq!(all.iter().map(|m| m.alias.as_str()).collect::<Vec<_>>(), ["claude", "codex"]);
        let m = &all[0];
        assert!(m.id != "a" && m.cli_session_id.is_none() && m.cost_usd == 0.0 && m.seen == 0 && !m.muted);
        assert_eq!((m.model.as_deref(), m.effort.as_deref(), m.prompt.as_str(), m.skills.len()), (Some("opus"), Some("high"), "tests only", 1));
        assert_eq!(hub.with_ws(&to, |ws| ws.master.clone()).as_ref(), Some(&all[1].id));
        // Not where there are some already.
        hub.add_like(&to, &from);
        assert_eq!(hub.members_of(&to).len(), 2);
        hub.add_more(&to, "@Codex", Some("low".into()), " short ".into());
        let m = hub.members_of(&to).remove(1);
        assert_eq!((m.effort.as_deref(), m.prompt.as_str()), (Some("low"), "short"));
    }

    /// A file an agent changes by a command has its card as one it edits with its own tool.
    #[tokio::test]
    async fn what_a_command_changed_is_in_the_turns_card() {
        let hub = Hub::new();
        let panel = crate::model::new_id();
        let dir = std::env::temp_dir().join(format!("recursiond-turn-{panel}"));
        std::fs::create_dir_all(&dir).unwrap();
        let sh = |cmd: &str| assert!(std::process::Command::new("bash").args(["-ec", cmd]).current_dir(&dir).status().unwrap().success());
        sh("git init -q; echo one > a; git add .; git -c user.name=t -c user.email=t@t commit -qm x");
        // The project is known by a link to its folder; one edit is told of by its tool as well.
        let link = dir.with_extension("link");
        std::os::unix::fs::symlink(&dir, &link).unwrap();
        let cwd = link.to_string_lossy().to_string();
        let _ = hub.project_lookup.set(Box::new(move |_| Some(Project { id: "s".into(), cwd: cwd.clone(), home: None, prompt: String::new(), picks: vec![], skills: vec![], rules: vec![], limits: Default::default(), chats: vec![] })));
        for id in ["a", "b"] {
            let m: Member = serde_json::from_value(json!({ "id": id, "alias": id, "kind": "claude" })).unwrap();
            hub.with_ws(&panel, |ws| ws.members.push(m));
        }
        let now = crate::workspace::now_ms();
        hub.take_shot(&panel, "a", now);
        hub.take_shot(&panel, "b", now);
        let shot = hub.rt(&panel, |r| r.shots["a"].1.clone());
        while shot.get().is_none() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let tool: Body = serde_json::from_value(json!({ "kind": "tool", "tool_use_id": "t", "name": "Bash", "summary": "sed -i s/one/two/ a" })).unwrap();
        hub.push_msg(&panel, msg("a", tool, false));
        hub.note_edit(&panel, "a", "a");
        sh("echo two > a; echo new > n");
        hub.finish_turn(&panel, "b", None);
        hub.finish_turn(&panel, "a", None);
        let cards: Vec<_> = hub.with_ws(&panel, |ws| ws.messages.iter().filter_map(|m| match &m.body { Body::Changes { changed, changes } => Some((m.from.clone(), changed.clone(), changes.clone())), _ => None }).collect());
        assert_eq!(cards.len(), 1, "the one that ran nothing has none");
        assert_eq!(cards[0].0, "a");
        assert_eq!(cards[0].1.iter().map(|c| (c.path.as_str(), c.add, c.del, c.new)).collect::<Vec<_>>(), [("a", 1, 1, false), ("n", 1, 0, true)]);
        assert_eq!(crate::changes::load(&panel, &cards[0].2).unwrap()[0]["before"], "one\n");
        let _ = (std::fs::remove_dir_all(&dir), std::fs::remove_file(&link));
    }

    #[tokio::test]
    async fn a_message_that_waited_goes_into_the_chat_after_the_answer_it_waited_for() {
        let hub = Hub::new();
        let panel = crate::model::new_id();
        let m: Member = serde_json::from_value(json!({ "id": "a", "alias": "claude", "kind": "claude" })).unwrap();
        hub.with_ws(&panel, |ws| ws.members.push(m));
        hub.rt(&panel, |r| r.busy.insert("a".into()));
        // Sent while @claude answers: it waits, and @claude goes on saying things.
        let q = hub.with_ws(&panel, |ws| ws.push(msg("you", Body::Text { text: "next".into() }, false)));
        hub.rt(&panel, |r| r.queue.push(Batch { to: Some(["a".to_string()].into()), msgs: vec![(q.id.clone(), q.seq)], open: false, parallel: false, given: HashSet::new(), hold: None, ask: None }));
        let said = hub.with_ws(&panel, |ws| ws.push(msg("a", Body::Text { text: "done".into() }, false)));
        let members = hub.speakers(&panel);
        assert!(hub.rt(&panel, |r| r.release(&members)).is_empty(), "still waiting");
        // @claude is done: it goes out, and into the chat as the newest, numbered after.
        hub.rt(&panel, |r| r.busy.remove("a"));
        let released = hub.rt(&panel, |r| { r.release(&members); std::mem::take(&mut r.released) });
        hub.arrive(&panel, &released);
        let (ids, seqs): (Vec<String>, Vec<u64>) = hub.with_ws(&panel, |ws| ws.messages.iter().map(|m| (m.id.clone(), m.seq)).unzip());
        assert_eq!(ids, vec![said.id.clone(), q.id.clone()]);
        assert!(seqs[1] > seqs[0]);
        // Already the newest: left as it is.
        hub.arrive(&panel, std::slice::from_ref(&q.id));
        assert_eq!(hub.with_ws(&panel, |ws| ws.messages.last().map(|m| m.seq)), Some(seqs[1]));
    }

    #[tokio::test]
    async fn a_muted_voter_is_still_asked_for_its_vote_while_the_poll_is_open() {
        let hub = Hub::new();
        let panel = crate::model::new_id();
        for (id, alias) in [("a", "claude"), ("b", "codex")] {
            let m: Member = serde_json::from_value(json!({ "id": id, "alias": alias, "kind": "claude", "muted": id == "a" })).unwrap();
            hub.with_ws(&panel, |ws| ws.members.push(m));
        }
        assert_eq!(hub.speakers(&panel), vec!["b".to_string()]);
        let poll: crate::workspace::Poll = serde_json::from_value(json!({ "id": "p1", "num": 1, "question": "q", "options": ["x", "y"], "voters": ["a", "b"], "votes": [], "status": "open", "created": 0 })).unwrap();
        hub.with_ws(&panel, |ws| ws.polls.push(poll));
        let mut m = msg("you", Body::Poll { poll: "p1".into() }, false);
        m.seq = 0;
        hub.push_msg(&panel, m);
        assert_eq!(hub.speakers(&panel), vec!["a".to_string(), "b".to_string()]);
        // Closed: nothing is asked of it any more.
        hub.with_ws(&panel, |ws| ws.polls[0].status = crate::workspace::PollStatus::Closed);
        assert_eq!(hub.speakers(&panel), vec!["b".to_string()]);
    }
}

#[cfg(test)]
mod lock_tests {
    use super::{Batch, Runtime};
    use std::collections::HashSet;

    fn ids(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    /// A human message for `to` (empty = everyone), past its merge window.
    fn say(r: &mut Runtime, seq: u64, to: &[&str]) {
        let to = (!to.is_empty()).then(|| ids(to).into_iter().collect());
        r.queue.push(Batch { to, msgs: vec![(format!("m{seq}"), seq)], open: false, parallel: false, given: Default::default(), hold: None, ask: None });
    }

    fn sorted(mut v: Vec<String>) -> Vec<String> {
        v.sort();
        v
    }

    #[test]
    fn free_agents_answer_while_others_are_busy() {
        let members = ids(&["master", "sub1", "sub2"]);
        let mut r = Runtime::default();
        say(&mut r, 1, &["master", "sub1"]);
        assert_eq!(sorted(r.release(&members)), ids(&["master", "sub1"]));
        say(&mut r, 2, &["sub2"]);
        assert_eq!(r.release(&members), ids(&["sub2"]));
        assert!(r.queue.is_empty());
    }

    #[test]
    fn a_message_waits_whole_when_one_of_its_agents_is_busy() {
        let members = ids(&["a", "b"]);
        let mut r = Runtime::default();
        say(&mut r, 1, &["a"]);
        r.release(&members);
        say(&mut r, 2, &["a", "b"]);
        assert!(r.release(&members).is_empty(), "b is free but goes with a");
        assert_eq!(r.waiting(&members)[0]["on"], serde_json::json!(["a"]));
        r.busy.remove("a");
        assert_eq!(sorted(r.release(&members)), ids(&["a", "b"]));
    }

    #[test]
    fn no_passing_an_earlier_waiting_message() {
        // The issue's example: "everyone" waits on master and sub1, so a later message for
        // the free sub2 waits behind it.
        let members = ids(&["master", "sub1", "sub2"]);
        let mut r = Runtime::default();
        say(&mut r, 1, &["master", "sub1"]);
        r.release(&members);
        say(&mut r, 2, &["sub2"]);
        r.release(&members);
        r.busy.remove("sub2");
        say(&mut r, 3, &[]);
        say(&mut r, 4, &["sub2"]);
        assert!(r.release(&members).is_empty());
        let w = r.waiting(&members);
        assert_eq!(w.len(), 2);
        assert_eq!(w[1]["on"], serde_json::json!(["sub2"]), "waits on sub2, which the earlier message wants");
        // Everyone free: "everyone" goes first and takes sub2; the last one waits for it.
        r.busy.clear();
        assert_eq!(sorted(r.release(&members)), members);
        assert_eq!(r.queue.len(), 1);
        r.busy.remove("sub2");
        assert_eq!(r.release(&members), ids(&["sub2"]));
    }

    #[test]
    fn everyone_is_not_starved_by_small_messages() {
        let members = ids(&["a", "b"]);
        let mut r = Runtime::default();
        say(&mut r, 1, &["a"]);
        r.release(&members);
        say(&mut r, 2, &[]);
        for seq in 3..6 {
            say(&mut r, seq, &["b"]);
            assert!(r.release(&members).is_empty(), "b's messages queue behind everyone's");
        }
        r.busy.clear();
        assert_eq!(sorted(r.release(&members)), members);
        assert_eq!(r.queue[0].msgs[0].1, 3);
    }

    #[test]
    fn forcing_takes_only_the_needed_locks() {
        let members = ids(&["a", "b", "c"]);
        let mut r = Runtime::default();
        say(&mut r, 1, &["a", "b"]);
        r.release(&members);
        say(&mut r, 2, &["a"]);
        assert_eq!(r.force(&members), ids(&["a"]));
        assert_eq!(r.release(&members), ids(&["a"]));
        assert!(r.busy.contains("b"), "b keeps answering");
    }

    #[test]
    fn a_batch_in_its_merge_window_waits_and_merges() {
        let members = ids(&["a", "b", "c"]);
        let mut r = Runtime::default();
        r.queue.push(Batch { to: Some(ids(&["a"]).into_iter().collect()), msgs: vec![("m1".into(), 1)], open: true, parallel: false, given: HashSet::new(), hold: None, ask: None });
        assert!(r.release(&members).is_empty());
        r.queue[0].add(Some(ids(&["b"]).into_iter().collect()), [("m2".into(), 2)]);
        r.queue[0].open = false;
        assert_eq!(r.release(&members), ids(&["a", "b"]));
        let mut b = Batch { to: Some(ids(&["a"]).into_iter().collect()), msgs: vec![], open: true, parallel: false, given: HashSet::new(), hold: None, ask: None };
        b.add(None, []);
        assert_eq!(b.needs(&members), members, "one for everyone makes the batch everyone's");
    }

    #[test]
    fn a_compacting_agent_holds_nobody_up() {
        let members = ids(&["a", "b"]);
        let mut r = Runtime::default();
        r.compacting.insert("a".into(), String::new());
        say(&mut r, 1, &[]);
        assert_eq!(r.release(&members), ids(&["b"]));
        assert!(r.missed.contains("a"));
    }
}

// #51: the Agents list orders each group by these times.
#[cfg(test)]
mod order_tests {
    use super::*;

    #[test]
    fn reply_and_status_change_are_timed() {
        let hub = Hub::new();
        let panel = crate::model::new_id();
        let member: Member = serde_json::from_value(json!({"id":"a","alias":"a","kind":"claude"})).unwrap();
        hub.with_ws(&panel, |ws| ws.members.push(member));
        hub.update_member(&panel, "a", |m| m.status = MemberStatus::Thinking);
        let started = hub.with_ws(&panel, |ws| ws.members[0].status_at);
        assert!(started > 0, "starting to work is timed");
        hub.update_member(&panel, "a", |m| m.context_used = 5);
        assert_eq!(hub.with_ws(&panel, |ws| ws.members[0].status_at), started, "other changes keep the time");
        assert_eq!(hub.with_ws(&panel, |ws| ws.members[0].busy_at), started, "the turn starts when it leaves idle");
        std::thread::sleep(std::time::Duration::from_millis(2));
        hub.update_member(&panel, "a", |m| m.status = MemberStatus::WaitingPermission);
        hub.update_member(&panel, "a", |m| m.status = MemberStatus::Thinking);
        let m = hub.with_ws(&panel, |ws| ws.members[0].clone());
        assert!(m.status_at > started, "waiting for approval changes the status time");
        assert_eq!(m.busy_at, started, "but not when the turn began");
        hub.turn_started(&panel, "a", AgentKind::Claude, 0, None);
        // Of two questions one is answered: it still waits for the other.
        let ask = || PendingPerm { panel: panel.clone(), member: "a".into(), msg_id: String::new(), input: Value::Null, suggestions: Value::Null, codex_request: None, acp_options: None };
        hub.perms.lock().unwrap().insert("r2".into(), ask());
        assert!(hub.answered(&panel, "a"));
        assert!(hub.with_ws(&panel, |ws| ws.members[0].status == MemberStatus::WaitingPermission));
        hub.perms.lock().unwrap().clear();
        assert!(!hub.answered(&panel, "a"));
        assert!(hub.with_ws(&panel, |ws| ws.members[0].status == MemberStatus::Thinking));
        let said = hub.push_msg(&panel, msg("a", Body::Text { text: "done".into() }, false));
        hub.turn_finished(&panel, "a");
        let m = hub.with_ws(&panel, |ws| ws.members[0].clone());
        assert_eq!((m.replied, m.replied_at), (said.seq, said.ts), "a reply is timed");
    }
}

// #50: right after a compaction, Claude's context is estimated at once (Codex's: codex.rs).
#[cfg(test)]
mod compact_tests {
    use super::*;

    #[tokio::test]
    async fn claude_shows_an_estimate_at_once() {
        let hub = Hub::new();
        let panel = crate::model::new_id();
        let member: Member = serde_json::from_value(json!({"id":"a","alias":"a","kind":"claude","context_used":110_000,"context_window":1_000_000})).unwrap();
        hub.with_ws(&panel, |ws| ws.members.push(member));
        hub.rt(&panel, |r| r.compacting.insert("a".into(), "/tmp".into()));
        // 100k before (10k of system prompt and tools on top), 20k after.
        hub.compact_done(&panel, "a", Some((100_000, 20_000)), None).await;
        let m = hub.with_ws(&panel, |ws| ws.members[0].clone());
        assert_eq!((m.context_used, m.context_estimated), (30_000, true));
    }
}

// A human message still waiting can come back to the box; one that has gone out can't.
#[cfg(test)]
mod unqueue_tests {
    use super::*;

    #[tokio::test]
    async fn a_waiting_message_comes_back_once() {
        let hub = Hub::new();
        let panel = crate::model::new_id();
        let m = hub.push_msg(&panel, msg("you", Body::Text { text: "hold on".into() }, false));
        hub.rt(&panel, |r| r.queue.push(Batch { to: None, msgs: vec![(m.id.clone(), m.seq)], open: false, parallel: false, given: HashSet::new(), hold: None, ask: None }));
        let back = hub.unqueue(&panel, &m.id).await.unwrap();
        assert!(matches!(back.body, Body::Text { ref text } if text == "hold on"));
        assert!(hub.with_ws(&panel, |ws| ws.messages.is_empty()), "it left the chat");
        assert!(hub.rt(&panel, |r| r.queue.is_empty()), "and the queue");
        assert!(hub.unqueue(&panel, &m.id).await.is_err(), "taken back only once");
    }
}

// Several quotes in one message: each one recorded, and with no @ it goes to whoever wrote them.
#[cfg(test)]
mod quote_tests {
    use super::*;

    #[tokio::test]
    async fn a_doubt_quote_only_marks_the_message_for_the_next_wiki_sort() {
        let hub = Hub::new();
        let panel = crate::model::new_id();
        let project = crate::model::new_id();
        let member: Member = serde_json::from_value(json!({"id":"a","alias":"claude","kind":"claude"})).unwrap();
        hub.with_ws(&panel, |ws| ws.members.push(member));
        let original = hub.push_msg(&panel, msg("a", Body::Text { text: "The current rule.".into() }, false));
        let text = format!("> ↩#{} @claude\n> current rule\n\nIs this still current?", original.seq);
        hub.send(&panel, text, "/tmp".into(), None, None, None, vec![], vec![], vec![], None, vec![], vec![], &[original.seq]).await.unwrap();

        let pending = hub.pending_doubts(&panel);
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].seq, original.seq);
        assert_eq!(pending[0].quote, "current rule");
        assert_eq!(pending[0].note, "Is this still current?");
        hub.with_ws(&panel, |ws| {
            assert_eq!(pending[0].ask.as_deref(), ws.messages.last().map(|m| m.id.as_str()));
            assert!(ws.threads.is_empty());
        });
        assert!(hub.rt(&panel, |rt| rt.queue.is_empty()));
        assert_eq!(hub.decisions_view(&project, &panel)["week"]["doubts"], 1);
    }

    #[tokio::test]
    async fn an_answer_after_words_on_the_way_still_answers_the_one_it_names() {
        let hub = Hub::new();
        let panel = crate::model::new_id();
        let asked = hub.push_msg(&panel, msg("you", Body::Text { text: "Why?".into() }, false));
        let first = hub.push_msg(&panel, msg("a", Body::Text { text: "Looking.".into() }, false));
        let last = hub.push_msg(&panel, msg("a", Body::Text { text: format!("↩#{}\nBecause.", asked.seq) }, false));
        hub.turn_ended(panel.clone(), "a".into(), String::new(), vec![first.id.clone(), last.id.clone()], "/tmp".into()).await;
        hub.with_ws(&panel, |ws| {
            let of = |id: &str| ws.messages.iter().find(|m| m.id == id).unwrap();
            assert!(matches!(&of(&first.id).body, Body::Text { text } if text == "Looking."));
            assert!(matches!(&of(&last.id).body, Body::Text { text } if text == "Because."));
            assert_eq!(of(&last.id).reply_to.as_ref().unwrap().msg, asked.id);
        });
    }

    #[tokio::test]
    async fn quotes_are_recorded_and_choose_who_hears_it() {
        let hub = Hub::new();
        let panel = crate::model::new_id();
        for (id, alias) in [("a", "claude"), ("b", "codex"), ("c", "opus")] {
            let member: Member = serde_json::from_value(json!({"id":id,"alias":alias,"kind":"claude"})).unwrap();
            hub.with_ws(&panel, |ws| ws.members.push(member));
        }
        let one = hub.push_msg(&panel, msg("a", Body::Text { text: "壓縮聊天的做法".into() }, false));
        let two = hub.push_msg(&panel, msg("b", Body::Text { text: "輸入框可以排版".into() }, false));
        let text = format!("> ↩#{} @claude\n> 壓縮\n\n先手動。\n\n> ↩#{} @codex\n> 排版\n\n用純文字。", one.seq, two.seq);
        hub.send(&panel, text, "/tmp".into(), None, None, None, vec![], vec![], vec![], None, vec![], vec![], &[]).await.unwrap();
        let sent = hub.with_ws(&panel, |ws| ws.messages.last().cloned().unwrap());
        assert_eq!(sent.replies.iter().map(|r| (r.msg.as_str(), r.quote.as_str())).collect::<Vec<_>>(), vec![(one.id.as_str(), "壓縮"), (two.id.as_str(), "排版")]);
        assert_eq!(sent.to, vec!["a", "b"], "the authors of the quotes, not @opus");
        assert!(sent.reply_to.is_none());
        let text = format!("> ↩#{} @claude\n> 壓縮\n\n@opus 你覺得呢", one.seq);
        hub.send(&panel, text, "/tmp".into(), None, None, None, vec![], vec![], vec![], None, vec![], vec![], &[]).await.unwrap();
        assert_eq!(hub.with_ws(&panel, |ws| ws.messages.last().unwrap().to.clone()), vec!["c"], "an @ outside the quotes decides");
        // With a master it is the master's, though another (the one before it) is quoted.
        hub.set_master(&panel, Some("a")).unwrap();
        hub.set_master(&panel, Some("c")).unwrap();
        for (words, to) in [("你來接手", "c"), ("@codex 你看", "b")] {
            hub.send(&panel, format!("> ↩#{} @claude\n\n{words}", one.seq), "/tmp".into(), None, None, None, vec![], vec![], vec![], None, vec![], vec![], &[]).await.unwrap();
            assert_eq!(hub.with_ws(&panel, |ws| ws.messages.last().unwrap().to.clone()), vec![to], "{words}");
        }
    }
}

// A subagent's own words and tool calls came into the chat as its parent's (a review subagent's
// "STATUS: DONE" report read as Claude's): they fold into the card of the Agent call instead.
#[cfg(test)]
mod subagent_fold {
    use super::*;

    #[test]
    fn a_subagents_output_folds_into_its_agent_card() {
        let hub = Hub::new();
        let panel = crate::model::new_id();
        let member: Member = serde_json::from_value(json!({"id":"c","alias":"c","kind":"claude"})).unwrap();
        hub.with_ws(&panel, |ws| ws.members.push(member));
        let mut r = ClaudeReader::new(hub.clone(), panel.clone(), "c".into(), 1, "/tmp".into());
        r.handle(json!({"type":"assistant","parent_tool_use_id":null,"message":{"id":"m1","content":[{"type":"tool_use","id":"agent1","name":"Agent","input":{"description":"review","prompt":"go"}}]}}));
        // Its partial output, then its tool call, a nested Agent and that one's call, then its report.
        r.handle(json!({"type":"stream_event","parent_tool_use_id":"agent1","event":{"type":"message_start"}}));
        r.handle(json!({"type":"stream_event","parent_tool_use_id":"agent1","event":{"type":"content_block_start","index":0,"content_block":{"type":"text","text":"thinking aloud"}}}));
        r.handle(json!({"type":"assistant","parent_tool_use_id":"agent1","message":{"id":"s1","content":[{"type":"tool_use","id":"g1","name":"Grep","input":{}},{"type":"tool_use","id":"inner","name":"Agent","input":{}}]}}));
        r.handle(json!({"type":"assistant","parent_tool_use_id":"inner","message":{"id":"s2","content":[{"type":"tool_use","id":"r1","name":"Read","input":{}}]}}));
        r.handle(json!({"type":"assistant","parent_tool_use_id":"agent1","message":{"id":"s3","content":[{"type":"text","text":"STATUS: DONE\nUNIT: T14"}]}}));
        r.handle(json!({"type":"assistant","parent_tool_use_id":null,"message":{"id":"m2","content":[{"type":"text","text":"Both reviews are in."}]}}));
        let msgs = hub.snapshot(&panel)["ws"]["messages"].as_array().unwrap().clone();
        let texts: Vec<&str> = msgs.iter().filter_map(|m| m["text"].as_str()).collect();
        assert_eq!(texts, vec!["Both reviews are in."], "only its own words: {msgs:?}");
        let card = msgs.iter().find(|m| m["name"] == "Agent").unwrap();
        assert_eq!(card["sub"]["tools"], 3, "{card}");
        assert_eq!(card["sub"]["report"], "STATUS: DONE\nUNIT: T14");
        assert_eq!(msgs.iter().filter(|m| m["kind"] == "tool").count(), 1, "its tool calls are counted, not listed");
        // Each of its calls, as it stands.
        r.handle(json!({"type":"user","parent_tool_use_id":"agent1","message":{"content":[{"type":"tool_result","tool_use_id":"g1","is_error":true,"content":"no such file"}]}}));
        r.handle(json!({"type":"control_request","request_id":"q1","request":{"subtype":"can_use_tool","tool_name":"Bash","tool_use_id":"r1","input":{"command":"ls"}}}));
        let card = |hub: &Hub| hub.snapshot(&panel)["ws"]["messages"].as_array().unwrap().iter().find(|m| m["name"] == "Agent").unwrap().clone();
        let c = card(&hub);
        assert_eq!(c["detail"], "go");
        assert_eq!((c["sub"]["calls"][0]["name"].clone(), c["sub"]["calls"][0]["is_error"].clone(), c["sub"]["calls"][0]["result"].clone()), (json!("Grep"), json!(true), json!("no such file")), "{c}");
        assert!(c["sub"]["calls"][0]["ended"].is_u64() && c["sub"]["calls"][1]["ended"].is_null());
        assert_eq!((c["sub"]["calls"][2]["ask"].clone(), c["sub"]["done"].clone()), (json!("q1"), json!(false)));
        // In the background its call comes back at once, and it is over when its task is.
        r.handle(json!({"type":"user","parent_tool_use_id":null,"message":{"content":[{"type":"tool_result","tool_use_id":"agent1","content":"Async agent launched successfully.\nagentId: t77 (internal)"}]}}));
        assert_eq!(card(&hub)["sub"]["done"], false);
        r.handle(json!({"type":"system","subtype":"task_notification","task_id":"t77","status":"completed"}));
        assert!(card(&hub)["sub"]["done"] == true && card(&hub)["sub"]["ended"].is_u64());
    }
    struct Left {
        hub: Arc<Hub>,
        panel: String,
    }
    impl Left {
        fn new(kind: &str) -> Left {
            let (hub, panel) = (Hub::new(), crate::model::new_id());
            let member: Member = serde_json::from_value(json!({"id":"c","alias":"c","kind":kind})).unwrap();
            hub.with_ws(&panel, |ws| ws.members.push(member));
            Left { hub, panel }
        }
        fn list(&self, title: &str, two: &str) {
            self.hub.todo_list_tool(&self.panel, "c", &json!({ "title": title, "steps": [{ "text": format!("start {title}"), "state": "done" }, { "text": format!("look at {title}"), "state": two }] })).unwrap();
        }
        /// What runs in the background now, as Claude says it.
        fn runs(&self, on: &[&str]) {
            let before = self.hub.with_ws(&self.panel, |ws| ws.members[0].bg_tasks.clone());
            let tasks: Vec<BgTask> = on.iter().map(|t| BgTask { id: t.to_string(), kind: "local_bash".into(), description: String::new(), since: 0 }).collect();
            let new = tasks.iter().filter(|t| !before.iter().any(|b| b.id == t.id)).map(|t| t.id.clone()).collect();
            let ended: Vec<BgTask> = before.into_iter().filter(|b| !tasks.iter().any(|t| t.id == b.id)).collect();
            self.hub.update_member(&self.panel, "c", |m| m.bg_tasks = tasks);
            self.hub.bg_moved(&self.panel, "c", new, &ended);
        }
        fn begins(&self) {
            self.hub.update_member(&self.panel, "c", |m| m.status = MemberStatus::Thinking);
        }
        /// It is at work by itself.
        fn wakes(&self) {
            self.hub.list_woken(&self.panel, "c");
            self.begins();
        }
        fn ends(&self) {
            self.hub.finish_turn(&self.panel, "c", None);
            self.hub.list_going(&self.panel, "c", None);
            self.hub.rt(&self.panel, |r| r.turn_list.remove("c"));
            self.hub.update_member(&self.panel, "c", |m| m.status = MemberStatus::Idle);
        }
        /// Each list: its title, steps done, whether its agent goes on with it, or it waits.
        fn lists(&self) -> Vec<(String, usize, &'static str)> {
            self.hub.with_ws(&self.panel, |ws| ws.messages.iter().filter_map(|m| match &m.body {
                Body::Todo { title, todos, .. } => Some((title.clone(), todos.iter().filter(|t| t.state == "done").count(), if m.going { "goes on" } else if m.bg_on { "waits" } else { "" })),
                _ => None,
            }).collect())
        }
        fn are(&self, want: &[(&str, usize, &'static str)]) {
            assert_eq!(self.lists(), want.iter().map(|w| (w.0.to_string(), w.1, w.2)).collect::<Vec<_>>());
        }
    }

    #[tokio::test]
    async fn a_master_isnt_reminded_of_a_step_that_waits_for_the_human() {
        let c = Left::new("claude");
        let other: Member = serde_json::from_value(json!({"id":"d","alias":"d","kind":"codex"})).unwrap();
        c.hub.with_ws(&c.panel, |ws| {
            ws.members.push(other);
            ws.master = Some("c".into());
        });
        let told = || c.hub.with_ws(&c.panel, |ws| ws.messages.iter().filter(|m| matches!(&m.body, Body::Run { plan, .. } if plan == "ask:list")).count());
        c.begins();
        c.list("release", "todo");
        // (Only a list of a turn it asked another in.)
        c.hub.with_ws(&c.panel, |ws| {
            let asked = json!({ "id": "q", "seq": 90, "ts": ws.messages[0].ts, "from": "c", "kind": "inquiry", "whom": "d", "text": "look", "state": "answered", "ended": 1 });
            ws.messages.push(serde_json::from_value(asked).unwrap());
        });
        c.hub.list_left(&c.panel, "c", true);
        assert_eq!(told(), 0);
        // Left once more, with nothing asked.
        c.hub.list_left(&c.panel, "c", false);
        assert_eq!(told(), 1);
    }

    #[tokio::test]
    async fn woken_by_what_it_left_running_an_agent_goes_on_with_its_list() {
        let c = Left::new("claude");
        c.begins();
        c.list("release", "todo");
        c.runs(&["build", "check"]);
        c.ends();
        c.are(&[("release", 1, "waits")]);
        // Something else said and done meanwhile, with a list of its own.
        c.begins();
        c.list("other", "done");
        c.ends();
        c.are(&[("release", 1, "waits"), ("other", 2, "")]);
        // One of two came in, then the other.
        c.runs(&["check"]);
        c.wakes();
        c.are(&[("release", 1, "goes on"), ("other", 2, "")]);
        c.ends();
        c.are(&[("release", 1, "waits"), ("other", 2, "")]);
        c.runs(&[]);
        c.wakes();
        c.list("release", "done");
        c.ends();
        c.are(&[("release", 2, ""), ("other", 2, "")]);
        // Nothing left running: a list of its own next time.
        c.wakes();
        c.list("third", "todo");
        c.ends();
        c.wakes();
        c.list("fourth", "todo");
        assert_eq!(c.lists().len(), 4);
    }

    #[tokio::test]
    async fn a_list_is_gone_on_with_only_when_what_it_waited_for_came_in() {
        // It came in while its agent was at something else, which it read there.
        let c = Left::new("claude");
        c.begins();
        c.list("old", "todo");
        c.runs(&["build"]);
        c.ends();
        c.begins();
        c.runs(&[]);
        c.ends();
        c.are(&[("old", 1, "")]);
        // Left running without a list, later.
        c.begins();
        c.runs(&["other"]);
        c.ends();
        c.runs(&[]);
        c.wakes();
        c.list("new", "todo");
        c.are(&[("old", 1, ""), ("new", 1, "")]);

        // It came in at the end of a turn, and woke its agent after.
        let c = Left::new("claude");
        c.begins();
        c.list("old", "todo");
        c.runs(&["build"]);
        c.runs(&[]);
        c.ends();
        c.wakes();
        c.list("old", "done");
        c.are(&[("old", 2, "goes on")]);

        // A server that was there before isn't what it waits for, nor what wakes it.
        let c = Left::new("claude");
        c.begins();
        c.runs(&["server"]);
        c.ends();
        c.begins();
        c.list("old", "todo");
        c.ends();
        c.are(&[("old", 1, "")]);
        c.runs(&[]);
        c.wakes();
        c.are(&[("old", 1, "")]);

        // Woken for one, it began on something else: the old list isn't written over.
        let c = Left::new("claude");
        c.begins();
        c.list("old", "todo");
        c.runs(&["build"]);
        c.ends();
        c.runs(&[]);
        c.wakes();
        c.list("new", "todo");
        c.are(&[("old", 1, ""), ("new", 1, "")]);

        // Gone with its process.
        let c = Left::new("claude");
        c.begins();
        c.list("old", "todo");
        c.runs(&["build"]);
        c.ends();
        c.hub.update_member(&c.panel, "c", Member::lose_bg_tasks);
        c.hub.bg_gone(&c.panel, "c");
        c.are(&[("old", 1, "")]);
        c.wakes();
        c.are(&[("old", 1, "")]);

        // Codex isn't woken: its list doesn't wait.
        let c = Left::new("codex");
        c.begins();
        c.list("old", "todo");
        c.runs(&["build"]);
        c.ends();
        c.are(&[("old", 1, "")]);
    }

    // The CLI's total_cost_usd is its conversation's, a resumed one's too: the first turn of a
    // restarted process was charged the whole history ($106 for a short turn).
    #[tokio::test]
    async fn a_resumed_conversation_is_charged_only_what_each_turn_adds() {
        let hub = Hub::new();
        let panel = crate::model::new_id();
        let member: Member = serde_json::from_value(json!({"id":"c","alias":"c","kind":"claude"})).unwrap();
        hub.with_ws(&panel, |ws| ws.members.push(member));
        let turn = |r: &mut ClaudeReader, total: f64| r.handle(json!({"type":"result","session_id":"s1","total_cost_usd":total,"usage":{}}));
        let cost = || hub.with_ws(&panel, |ws| ws.members[0].cost_usd);
        let mut r = ClaudeReader::new(hub.clone(), panel.clone(), "c".into(), 1, "/tmp".into());
        turn(&mut r, 2.0);
        turn(&mut r, 3.5);
        assert!((cost() - 3.5).abs() < 1e-9);
        // The process restarts and resumes s1: its first total carries the 3.5 already counted.
        let mut r = ClaudeReader::new(hub.clone(), panel.clone(), "c".into(), 2, "/tmp".into());
        turn(&mut r, 4.0);
        assert!((cost() - 4.0).abs() < 1e-9, "charged {} not 4.0", cost());
    }
}

#[cfg(test)]
mod ask_brief_tests {
    use super::{ask_brief, ASKS};

    /// Every ask the UI can send is kept and has its words: the UI's `Ask` type, read from its source.
    #[test]
    fn every_ask_the_ui_sends_is_kept_and_said() {
        let types = include_str!("../../../ui/src/types.ts");
        let line = types.lines().find(|l| l.starts_with("export type Ask =")).expect("the UI's Ask type");
        let ui: Vec<&str> = line.split('"').skip(1).step_by(2).collect();
        assert!(ui.len() >= 7, "read the UI's asks: {ui:?}");
        for a in &ui {
            assert!(ASKS.contains(a), "the UI sends \"{a}\" but the daemon drops it");
            assert!(!ask_brief(a).is_empty(), "\"{a}\" is kept but tells the agents nothing");
        }
        // A 👎 on a step says it by itself (agents/steps.rs).
        for a in ASKS.iter().filter(|a| **a != "recheck") {
            assert!(ui.contains(a), "\"{a}\" is kept but the UI can't send it");
        }
    }

    #[test]
    fn a_todo_list_is_laid_out_and_done_at_once() {
        assert!(ask_brief("todo").contains("task_claim"));
        assert_eq!(ask_brief("nope"), "");
    }
}

// A turn handed to Claude that hears nothing back (seen once: a message taken right after a stop,
// then silence until the human compacted): no CLI or account needed, `cat` takes the message and
// says nothing, as the hung process did.
#[cfg(test)]
mod stall_tests {
    use super::*;

    async fn handed(hub: &Arc<Hub>) -> (String, Member, Arc<tokio::sync::Mutex<tokio::process::Child>>) {
        let panel = crate::model::new_id();
        let member: Member = serde_json::from_value(json!({"id":"quiet","alias":"quiet","kind":"claude"})).unwrap();
        hub.with_ws(&panel, |ws| ws.members.push(member.clone()));
        hub.push_msg(&panel, msg("you", Body::Text { text: "Are you there?".into() }, false));
        let mut child = Command::new("/bin/cat").stdin(Stdio::piped()).stdout(Stdio::null()).kill_on_drop(true).spawn().unwrap();
        let stdin = child.stdin.take().unwrap();
        let child = Arc::new(tokio::sync::Mutex::new(child));
        hub.procs.lock().unwrap().insert((panel.clone(), member.id.clone()), Proc { stdin: Arc::new(tokio::sync::Mutex::new(stdin)), child: child.clone(), generation: 1, codex: None, acp: None, mcp: vec![], spec: crate::agents::spec(&member), skills: vec![], ro: false, dir: String::new(), hold: None, role: 0 });
        assert!(hub.deliver(&panel, &member, "/tmp").await.unwrap());
        (panel, member, child)
    }

    #[tokio::test]
    async fn silent_turn_is_restarted_and_its_message_goes_again_once() {
        let hub = Hub::new();
        let (panel, member, _child) = handed(&hub).await;
        let turn = hub.rt(&panel, |r| r.turns_started.get(&member.id).copied().unwrap_or(0));
        assert!(hub.with_ws(&panel, |ws| ws.members[0].seen) > 0, "the message was handed over");

        assert_eq!(hub.on_stall(&panel, &member.id, turn, 0, None, 1).await, Some(true), "silent: sent again");
        assert!(!hub.procs.lock().unwrap().contains_key(&(panel.clone(), member.id.clone())), "its process is gone");
        let (seen, status) = hub.with_ws(&panel, |ws| (ws.members[0].seen, ws.members[0].status));
        assert_eq!(seen, 0, "the message is to be delivered again");
        assert_eq!(status, MemberStatus::Idle);
        assert!(hub.with_ws(&panel, |ws| ws.messages.iter().any(|m| m.from == member.id && matches!(m.body, Body::System { .. }))), "the chat is told");

        // Handed again, silent again: the last try, the human is told.
        let member2 = member.clone();
        let mut child = Command::new("/bin/cat").stdin(Stdio::piped()).stdout(Stdio::null()).kill_on_drop(true).spawn().unwrap();
        let stdin = child.stdin.take().unwrap();
        hub.procs.lock().unwrap().insert((panel.clone(), member2.id.clone()), Proc { stdin: Arc::new(tokio::sync::Mutex::new(stdin)), child: Arc::new(tokio::sync::Mutex::new(child)), generation: 2, codex: None, acp: None, mcp: vec![], spec: crate::agents::spec(&member2), skills: vec![], ro: false, dir: String::new(), hold: None, role: 0 });
        let fresh = hub.with_ws(&panel, |ws| ws.members[0].clone());
        assert!(hub.deliver(&panel, &fresh, "/tmp").await.unwrap());
        let turn = hub.rt(&panel, |r| r.turns_started.get(&member.id).copied().unwrap_or(0));
        assert_eq!(hub.on_stall(&panel, &member.id, turn, 0, None, 1).await, Some(false), "stuck again: stop");
        assert_eq!(hub.with_ws(&panel, |ws| ws.members[0].status), MemberStatus::Idle);
        assert!(!hub.rt(&panel, |r| r.stall_retried.contains(&member.id)), "the next message starts afresh");
    }

    // A long build, a slow first token: the turn is busy but its Claude has said something since
    // the message went out. Left alone.
    #[tokio::test]
    async fn turn_that_heard_back_is_left_alone() {
        let hub = Hub::new();
        let (panel, member, child) = handed(&hub).await;
        let turn = hub.rt(&panel, |r| r.turns_started.get(&member.id).copied().unwrap_or(0));
        hub.heard.lock().unwrap().insert((panel.clone(), member.id.clone()), crate::workspace::now_ms());
        assert_eq!(hub.on_stall(&panel, &member.id, turn, 0, None, 1).await, None);
        assert!(hub.procs.lock().unwrap().contains_key(&(panel.clone(), member.id.clone())), "still running");
        assert_eq!(hub.with_ws(&panel, |ws| ws.members[0].status), MemberStatus::Thinking);
        child.lock().await.kill().await.unwrap();
    }

    // Stopped by the human (or another turn begun) before the time was up: not the watchdog's.
    #[tokio::test]
    async fn turn_already_over_is_left_alone() {
        let hub = Hub::new();
        let (panel, member, child) = handed(&hub).await;
        let turn = hub.rt(&panel, |r| r.turns_started.get(&member.id).copied().unwrap_or(0));
        hub.update_member(&panel, &member.id, |m| m.status = MemberStatus::Idle);
        assert_eq!(hub.on_stall(&panel, &member.id, turn, 0, None, 1).await, None);
        hub.update_member(&panel, &member.id, |m| m.status = MemberStatus::Thinking);
        assert_eq!(hub.on_stall(&panel, &member.id, turn + 1, 0, None, 1).await, None, "a later turn");
        child.lock().await.kill().await.unwrap();
    }
}

#[cfg(test)]
mod slip_tests {
    #[test]
    fn a_nonzero_exit_in_output_is_a_failure() {
        assert!(super::failed_exit("check failed\nexit=3"));
        assert!(super::failed_exit("Error: Exit code 1\n..."));
        assert!(!super::failed_exit("check passed\nexit=0"));
        assert!(!super::failed_exit("all fine"));
    }
}

#[cfg(test)]
mod media_owner_tests {
    use crate::workspace::{Artifact, ArtifactKind, OutputRef, RefKind, Workspace};

    #[test]
    fn a_quoted_picture_goes_to_whoever_made_it() {
        let mut ws: Workspace = serde_json::from_value(serde_json::json!({})).unwrap_or_default();
        ws.artifacts.push(Artifact { id: "a1".into(), kind: ArtifactKind::File, target: "/p/x.png".into(), title: "x".into(), by: "m1".into(), created: 0, updated: 0, removed: false });
        ws.artifacts.push(Artifact { id: "a2".into(), kind: ArtifactKind::File, target: "/p/notes.csv".into(), title: "n".into(), by: "m2".into(), created: 0, updated: 0, removed: false });
        let r = |id: &str| serde_json::from_value::<OutputRef>(serde_json::json!({ "kind": "file", "id": id, "title": "" })).unwrap();
        assert_eq!(super::media_owners(&ws, &[], &[r("a1")]), vec!["m1".to_string()]);
        assert!(super::media_owners(&ws, &[], &[r("a2")]).is_empty(), "a CSV isn't media");
        assert_eq!(super::media_owners(&ws, &["/p/x.png".into()], &[]), vec!["m1".to_string()]);
        let _ = RefKind::File;
    }
}

#[cfg(test)]
mod think_tests {
    use super::*;

    fn ev(e: Value) -> Value {
        json!({ "type": "stream_event", "parent_tool_use_id": null, "event": e })
    }

    #[test]
    fn a_turns_thinking_is_one_card_for_the_human_only() {
        let hub = Hub::new();
        let panel = crate::model::new_id();
        let m: Member = serde_json::from_value(json!({"id":"a","alias":"claude","kind":"claude","status":"thinking"})).unwrap();
        hub.with_ws(&panel, |ws| ws.members.push(m));
        let mut r = ClaudeReader::new(hub.clone(), panel.clone(), "a".into(), 1, "/tmp".into());
        let think = |r: &mut ClaudeReader, idx: u64, words: &[&str]| {
            r.handle(ev(json!({"type":"content_block_start","index":idx,"content_block":{"type":"thinking","thinking":""}})));
            for w in words {
                r.handle(ev(json!({"type":"content_block_delta","index":idx,"delta":{"type":"thinking_delta","thinking":w}})));
            }
            r.handle(ev(json!({"type":"content_block_stop","index":idx})));
        };
        r.handle(ev(json!({"type":"message_start","message":{}})));
        think(&mut r, 0, &["Looking at ", "the stream."]);
        r.handle(ev(json!({"type":"content_block_start","index":1,"content_block":{"type":"text","text":"Found it."}})));
        r.handle(ev(json!({"type":"content_block_stop","index":1})));
        r.handle(ev(json!({"type":"message_start","message":{}})));
        think(&mut r, 0, &[]);
        think(&mut r, 1, &["Thinking blocks ", "fall through."]);
        let cards: Vec<Message> = hub.with_ws(&panel, |ws| ws.messages.iter().filter(|m| matches!(m.body, Body::Think { .. })).cloned().collect());
        assert_eq!(cards.len(), 1, "one card for the turn");
        let Body::Think { steps, live } = &cards[0].body else { unreachable!() };
        assert!(!live);
        assert_eq!(steps.iter().map(|s| s.text.as_str()).collect::<Vec<_>>(), ["Looking at the stream.", "Thinking blocks fall through."], "an empty stretch left out");
        assert!(steps.iter().all(|s| s.end.is_some()));
        // It sits first: above the words that came after it.
        assert!(hub.with_ws(&panel, |ws| ws.messages[0].id == cards[0].id));
        // Not for the agents: not in chat_read.
        let (read, _) = hub.chat_read_seen(&panel, &json!({})).unwrap();
        assert!(read.contains("Found it.") && !read.contains("stream.") && !read.contains("fall through"), "{read}");
        // Thinking with no summary makes no card: the turn starts with its words.
        hub.finish_turn(&panel, "a", None);
        let mut r = ClaudeReader::new(hub.clone(), panel.clone(), "a".into(), 1, "/tmp".into());
        r.handle(ev(json!({"type":"message_start","message":{}})));
        think(&mut r, 0, &[]);
        r.handle(ev(json!({"type":"content_block_start","index":1,"content_block":{"type":"text","text":"Second."}})));
        hub.finish_turn(&panel, "a", None);
        assert_eq!(hub.with_ws(&panel, |ws| ws.messages.iter().filter(|m| matches!(m.body, Body::Think { .. })).count()), 1);
        let last = hub.with_ws(&panel, |ws| ws.messages.last().cloned()).unwrap();
        assert!(matches!(&last.body, Body::Text { text } if text == "Second.") && last.turn, "the words open the turn");
    }
}

#[cfg(test)]
mod save_tests {
    use super::*;

    #[test]
    fn a_chat_at_work_is_saved_now_and_then_but_what_matters_at_once() {
        let hub = Hub::new();
        let panel = crate::model::new_id();
        let m: Member = serde_json::from_value(json!({"id":"a","alias":"claude","kind":"claude","status":"thinking"})).unwrap();
        hub.with_ws(&panel, |ws| ws.members.push(m));
        let kept = |hub: &Hub| hub.dirty.lock().unwrap().contains(&panel);
        let say = |from: &str| hub.push_msg(&panel, msg(from, Body::Text { text: "x".into() }, false));
        say("a");
        assert!(hub.flush_due().is_none() && !kept(&hub), "the first change: written");
        say("a");
        let wait = hub.flush_due().expect("written a moment ago: later");
        assert!(kept(&hub) && wait <= SAVE_BUSY);
        say("you");
        assert!(hub.flush_due().is_none() && !kept(&hub), "the human's words don't wait");
        say("a");
        assert!(hub.flush_due().is_some());
        hub.update_member(&panel, "a", |m| m.status = MemberStatus::Idle);
        assert!(hub.flush_due().is_none() && !kept(&hub), "nor does a finished turn");
        Workspace::delete(&panel);
    }
}
