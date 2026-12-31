//! recursiond — the long-running Recursion service.
//!
//! Owns the workspace model and all terminal processes. UI clients connect over a
//! localhost WebSocket (port + token are written to ~/.recursion/daemon.json).

mod accounts;
mod claude_token;
mod webui;
mod agents;
mod agenttools;
mod audit;
mod browse;
mod canvas;
mod changes;
mod diagram;
mod dirlist;
mod docs;
mod files;
mod gate;
mod guides;
mod library;
mod i18n;
mod homes;
mod knowledge;
mod memory;
/// Events the Knowledge page is given at most, the latest.
const MEMORY_EVENTS_SHOWN: usize = 300;
/// A chat not wanted for this long, with nothing running in it, is let go of from memory
/// (`RECURSION_IDLE_SECS` to try it sooner).
static IDLE_LET_GO: std::sync::LazyLock<std::time::Duration> = std::sync::LazyLock::new(|| {
    std::time::Duration::from_secs(std::env::var("RECURSION_IDLE_SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(600))
});
mod work;
mod workflows;
mod roles;
mod matters;
mod mcp;
mod model;
mod nvimsel;
mod pty;
mod recaps;
mod single;
mod decisions;
mod gitstats;
mod gitbase;
mod servers;
mod repos;
mod termtool;
mod reposcan;
mod stats;
mod tasks;
mod usage;
mod workspace;

use crate::i18n::tr;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State as AxState};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::Router;
use base64::Engine;
use futures_util::{SinkExt, StreamExt};
use model::{Dir, PanelKind, State};
use pty::{TermEvent, TermInfo, Terms};
use workspace::AgentKind;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tokio::sync::{broadcast, Notify};

/// Bump whenever the client↔daemon protocol changes; the app restarts an older daemon.
pub const PROTOCOL: u32 = 32;

const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;

pub fn home() -> PathBuf {
    if let Ok(dir) = std::env::var("RECURSION_HOME") {
        return PathBuf::from(dir);
    }
    dirs::home_dir().expect("no home dir").join(".recursion")
}

#[derive(Serialize, Deserialize)]
struct Discovery {
    port: u16,
    token: String,
    pid: u32,
    version: String,
    #[serde(default)]
    protocol: u32,
    /// When it started (ms since epoch): the app replaces it if its binary was rebuilt since.
    #[serde(default)]
    started: u64,
    /// Dev only: the app this daemon lives and dies with (`--parent <pid>`); 0 when it outlives
    /// the app, as a release daemon does.
    #[serde(default)]
    parent: u32,
}

/// `--parent <pid>`: a dev app (debug build, or a RECURSION_HOME test profile) asks the daemon
/// to stop with it, agents and all, instead of staying behind like a release one.
fn parent_arg() -> Option<u32> {
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--parent" {
            return args.next()?.parse().ok();
        }
    }
    None
}

/// Resolves once the process `parent` is no longer our parent (it exited; we were reparented).
async fn parent_gone(parent: Option<u32>) {
    #[cfg(unix)]
    if let Some(pid) = parent {
        loop {
            if unsafe { libc::getppid() } as u32 != pid {
                tracing::info!(pid, "app exited; stopping");
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        }
    }
    let _ = parent;
    std::future::pending::<()>().await
}

struct App {
    state: Mutex<State>,
    terms: Terms,
    token: String,
    /// Fires after every model change: broadcasts a snapshot and schedules a save.
    changed: broadcast::Sender<()>,
    save: Notify,
    /// `state.json` as last written.
    saved: Mutex<Vec<u8>>,
    term_infos: Mutex<HashMap<String, TermInfo>>,
    hub: Arc<agents::Hub>,
    /// Last time each doc page sent a message (rate limit).
    doc_last: Mutex<HashMap<String, std::time::Instant>>,
    /// Agents' browse_* calls, carried out by the desktop app.
    browser: browse::Bridge,
    /// A command to type into a terminal once it starts (account login windows).
    pending_cmd: Mutex<HashMap<String, String>>,
    /// When this daemon started (ms since epoch).
    started: u64,
    usage_polled: Mutex<Option<std::time::Instant>>,
    /// Welcome's questions by their request id → the chat each made: a question sent again
    /// (the line dropped before the answer came) goes to its chat instead of making another.
    home_asks: Mutex<HashMap<String, String>>,
    /// The soonest a trigger comes due (ms; 0: look now, a trigger changed).
    trig_soon: std::sync::atomic::AtomicU64,
}

/// An agent to add to a new chat (see `In::HomeChat`).
#[derive(Deserialize, Debug)]
struct NewAgent {
    kind: AgentKind,
    alias: String,
    #[serde(default)]
    account: Option<String>,
    #[serde(default)]
    model: Option<String>,
}

/// A new chat of Home's gets a folder of its own.
fn own_folder(st: &mut model::State, panel: &str) -> Result<(), String> {
    if st.wants_folder(panel) {
        let cwd = homes::make("")?;
        st.set_panel_cwd(panel, cwd);
    }
    Ok(())
}

/// A chat's name from its first message: its first line, cut short.
fn title_from(text: &str) -> String {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or_default();
    let mut out: String = line.chars().take(40).collect();
    if line.chars().count() > 40 {
        out.push('…');
    }
    out
}

/// The human's edit of a draft, published as it is now.
#[derive(Deserialize, Debug)]
struct WorkflowEdit {
    name: String,
    #[serde(default)]
    note: String,
    steps: Vec<Vec<workflows::Spec>>,
    #[serde(default)]
    timeout_m: Option<u32>,
    #[serde(default)]
    max_agents: Option<u8>,
    #[serde(default)]
    sources: Option<workspace::Sources>,
}

/// Messages from a UI client.
#[derive(Deserialize, Debug)]
#[serde(tag = "t", rename_all = "snake_case")]
enum In {
    SessionCreate { name: String, cwd: String, kind: Option<PanelKind> },
    /// Show one of Home's pages (Welcome, Dashboard), opening it again if it was closed.
    HomePage { kind: PanelKind },
    /// Home's Welcome sent a question: a new chat in Home with these agents, the question its
    /// first message. Answers `home_chat` with the chat's panel; nothing is left if it fails.
    /// `images`: pictures pasted into Home's box, sent with the question (its chat doesn't exist yet).
    HomeChat { text: String, agents: Vec<NewAgent>, #[serde(default)] rid: Option<String>, #[serde(default)] images: Vec<Pasted> },
    /// Close a session into the closed list.
    SessionClose { session: String },
    /// Open a closed session or chat again.
    ClosedReopen { id: String },
    /// Delete a closed session or chat for good, with its chats' files and docs.
    ClosedDelete { id: String },
    SessionRename { session: String, name: String },
    SessionGroup { session: String, group: String },
    /// A session's project folder and the defaults for agents added to it.
    SessionSettings { session: String, cwd: String, #[serde(default)] defaults: model::AgentDefaults, #[serde(default)] mcp: Option<Vec<String>>, #[serde(default)] prompt: Option<String>, #[serde(default)] guides: Option<Vec<String>>, #[serde(default)] skills: Option<Vec<String>>, #[serde(default)] rules: Option<Vec<String>> },
    /// Each chat's own changes to its project's files, servers, Skills and rules (for the project's settings).
    ChatLayers { session: String },
    /// The layer above changed a row for everyone, these too: a chat's own setting (no `member`)
    /// or an agent's of `names` in `field` goes.
    LayerClear { panel: String, #[serde(default)] member: Option<String>, field: String, names: Vec<String> },
    /// Set a chat's or an agent's own on/off for some of a list's rows (from the layer above's form).
    LayerSet { panel: String, #[serde(default)] member: Option<String>, field: String, set: workspace::Overrides },
    /// Recursion's Skills or rules (library.rs): what is in it, and what can be imported.
    LibraryList { kind: library::Kind },
    /// `own`: from a folder the human picked, copied once to be Recursion's own.
    LibraryImport { kind: library::Kind, paths: Vec<String>, #[serde(default)] own: bool },
    /// What can be imported from a folder the human picked (answered as `library_folder`).
    LibraryFolder { kind: library::Kind, path: String },
    /// What is in one of this computer's folders, for a remote window's folder picker (answered
    /// as `dir_list` with the same `req`): folders, and files when `files`; dot-names when `hidden`.
    DirList { req: String, #[serde(default)] path: String, #[serde(default)] hidden: bool, #[serde(default)] files: bool },
    /// Write one of Recursion's own: `new`, or one that is own already (answered as `library_wrote`).
    LibraryWrite { kind: library::Kind, name: String, description: String, body: String, #[serde(default)] new: bool },
    LibraryRemove { kind: library::Kind, name: String },
    /// Skills from a Git repo (repos.rs): add one (downloading it), ask each for what's new
    /// (downloading what moved on), forget one.
    LibraryRepoAdd { url: String, #[serde(default)] branch: Option<String> },
    LibraryRepoCheck,
    LibraryRepoRemove { repo: String },
    /// What a downloaded repo holds, sorted into Skills, rules, MCP servers, roles and Knowledge (reposcan.rs).
    LibraryRepoScan { repo: String },
    /// Take in what is ticked of a repo, let go of what isn't any more; index Skills for these collections.
    LibraryRepoApply { repo: String, picks: Vec<reposcan::Pick>, #[serde(default)] index: Vec<String> },
    /// One's text, for its preview: in the library (`name`) or found on this computer (`path`).
    LibraryRead { kind: library::Kind, #[serde(default)] name: Option<String>, #[serde(default)] path: Option<String> },
    /// What one agent works with, for its info card (see agents/info.rs).
    AgentInfo { panel: String, member: String },
    /// The guidance files found in a session's folder, and which are ticked (see guides.rs).
    GuidesList { session: String },
    /// One of them, to preview.
    GuideRead { session: String, path: String },
    /// The MCP settings page: our servers, their last test, what the CLIs have.
    McpList,
    /// Add or change a server (`old`: its name before, when editing).
    McpSave { name: String, #[serde(default)] old: Option<String>, server: mcp::Edit },
    McpRemove { name: String },
    /// Copy servers from Claude's or Codex's settings: (name, where from).
    McpImport { picks: Vec<(String, String)> },
    /// Connect to a server and list its tools.
    McpTest { name: String },
    /// A chat's name, rules and usage limit.
    WsSettings { panel: String, settings: workspace::ChatSettings },
    SessionSelect { session: String },
    /// `from`: a chat; the new window is its sub-window.
    WindowCreate { session: String, kind: Option<PanelKind>, #[serde(default)] from: Option<String> },
    WindowSelect { session: String, window: String },
    WindowRename { session: String, window: String, name: String },
    WindowClose { session: String, window: String },
    PanelSplit { panel: String, dir: Dir, kind: Option<PanelKind> },
    PanelClose { panel: String },
    PanelMove { panel: String, target: String, side: model::Side },
    /// Order by dragging in the sidebar or the tab bar: a project, a window, a window's panels, a chat's agents.
    SessionMove { session: String, to: usize },
    WindowMove { session: String, window: String, to: usize },
    PanelOrder { window: String, panels: Vec<String> },
    WsMoveAgent { panel: String, member: String, to: usize },
    PanelToWindow { panel: String, window: Option<String> },
    /// A chat's sub-window becomes a window of its own (it no longer goes with the chat).
    PanelDetach { panel: String },
    PanelFocus { panel: String },
    /// Name a panel in the sidebar ("" = back to its default, e.g. "Chat 2").
    PanelRename { panel: String, name: String },
    PanelKind { panel: String, kind: PanelKind },
    PanelUrl { panel: String, url: String },
    LayoutResize { window: String, split: String, sizes: Vec<f32> },
    TermAttach { panel: String, cols: u16, rows: u16 },
    TermInput { panel: String, data: String },
    TermResize { panel: String, cols: u16, rows: u16 },
    TermRestart { panel: String, cols: u16, rows: u16 },
    WsAttach { panel: String },
    /// Messages of a chat kept before those it was sent with (`Hub::messages_slice`).
    WsMessages { panel: String, #[serde(default)] before: u64, #[serde(default)] from: Option<u64>, #[serde(default)] around: Option<String>, #[serde(default)] limit: Option<usize> },
    /// Where words are in a chat (agents/find.rs): `who` said them (all if none), tool calls too.
    WsFind { panel: String, query: String, #[serde(default)] who: Option<String>, #[serde(default)] tools: bool },
    WsAddAgent { panel: String, kind: AgentKind, alias: String, model: Option<String>, account: Option<String>, #[serde(default)] mode: workspace::PermMode },
    WsSetMode { panel: String, member: String, mode: workspace::PermMode },
    /// The roles an agent holds in its chat (roles.rs ids).
    WsMemberRoles { panel: String, member: String, roles: Vec<String> },
    /// The human writes a role (new without an id), for this chat's project or every project.
    RoleSave { panel: String, role: roles::Role, #[serde(default)] scope: String },
    RoleDelete { panel: String, id: String },
    /// The files in a run's folder (what its steps made).
    RunFiles { panel: String, plan: String },
    /// The human tries a check command in this chat's project before saving it.
    CheckTry { panel: String, cmd: String },
    /// The human tries a rule before saving: on the latest run's folder of a workflow, if any.
    RuleTry { panel: String, code: String, #[serde(default)] workflow: Option<String>, #[serde(default)] script: bool },
    /// Have an idle agent compact (summarise) its conversation.
    WsCompact { panel: String, member: String },
    /// Put the chat away up to message `upto` (everything so far without one), at once, as a
    /// recap with no summary yet (#55); with `summarize` one is written for it right away, with
    /// `compact` every agent compacts its own conversation too.
    RecapClear { panel: String, #[serde(default)] upto: Option<u64>, #[serde(default)] summarize: bool, #[serde(default)] compact: bool },
    /// Have a recap summed up by an agent (`writer`, or one picked), in the background.
    RecapSummarize { panel: String, id: u64, #[serde(default)] writer: Option<String> },
    /// Sum every recap of the chat up again, each saved as written, the Wiki sorted out once after.
    RecapSummarizeAll { panel: String },
    /// Save the human's final draft as a recap's summary.
    RecapSave { panel: String, id: u64, draft: recaps::Draft },
    /// Take a recap off the list (`hidden`) or put it back; its messages stay readable.
    RecapHide { panel: String, id: u64, hidden: bool },
    /// Delete a recap for good, messages and all.
    RecapDelete { panel: String, id: u64 },
    /// Put the latest recap back into the chat and drop its card.
    RecapRestore { panel: String, id: u64 },
    RecapCancel { panel: String },
    /// The human doubts an agent's message (agents/doubt.rs): checked in the background.
    DoubtMark { panel: String, msg: String, #[serde(default)] quote: String, #[serde(default)] note: String },
    DoubtClear { panel: String, msg: String },
    /// 👍 (up true), 👎 (up false, with what is wrong) or neither (no up) on an agent's answer (agents/rate.rs).
    MsgRate { panel: String, msg: String, #[serde(default)] up: Option<bool>, #[serde(default)] note: String },
    /// The human's 👎 on a step of an agent's to-do list.
    StepWrong { panel: String, msg: String, step: u32 },
    /// The same agent answers again.
    MsgRedo { panel: String, msg: String },
    /// A chat's decisions in force (decisions.rs), with their states.
    Decisions { project: String, chat: String },
    /// Tidy the project's Wiki, in the background (agents/decide.rs).
    DecisionsSort { project: String, chat: String },
    /// A recap written again says a decision the human set otherwise: take its words, or leave them.
    DecisionsOffer { project: String, chat: String, id: String, take: bool },
    /// What a tidying would move out, answered: these go (none: nothing does).
    DecisionsProposal { project: String, chat: String, ids: Vec<String> },
    /// Undo a tidying whole.
    DecisionsUndo { project: String, chat: String, batch: String },
    /// The human sets a decision's state (`status` none: back to the agent's judging).
    DecisionsSet { project: String, chat: String, id: String, #[serde(default)] status: Option<String>, #[serde(default)] by: Option<String> },
    /// The recaps of this chat's project, oldest first (Materials, the read-only view).
    RecapIndex { panel: String },
    /// One recap's messages, whole, for the read-only view.
    RecapMessages { panel: String, id: u64 },
    /// Which recap a message (by id) went into, to show it there: a side thread's original, an old link.
    RecapFind { panel: String, msg: String },
    /// Knowledge (knowledge.rs): every item and recap, the groups each project sees, what chats reference.
    KnowledgeList,
    /// A project's memory (memory.rs): its lessons, latest events and terms with their other names.
    MemoryList { project: String },
    Canvas { panel: String, request: String, save: Option<canvas::Board>, ticket: Option<String>, error: Option<String> },
    /// The mistakes made (memory.rs events that are one), every project's or one's: for the
    /// Dashboard's 錯誤 tab. Answered as `memory_stats`.
    MemoryStats { #[serde(default)] project: Option<String> },
    /// The human turns a lesson off (`off`: why) or back on (""), or deletes it.
    LessonSet { project: String, id: String, #[serde(default)] off: Option<String>, #[serde(default)] delete: bool },
    /// Tidy the project's memory now (agents/tidy.rs); said as `memory_tidy` events.
    MemoryTidy { project: String },
    /// Save an item (new without an id).
    KnowledgeSave { item: knowledge::Item, #[serde(default)] secrets: std::collections::BTreeMap<String, String> },
    /// Move items and recaps into a group ("" is none): a new name makes the group.
    KnowledgeMove { ids: Vec<String>, group: String },
    KnowledgeArchive { ids: Vec<String>, archived: bool },
    /// Items to the trash; recaps deleted for good.
    KnowledgeDelete { ids: Vec<String> },
    /// Items out of the trash.
    KnowledgeRestore { ids: Vec<String> },
    /// Items in the trash deleted for good.
    KnowledgePurge { ids: Vec<String> },
    /// A secret kept in the keyring, for the human to see or copy (never to agents).
    KnowledgeSecret { id: String, key: String },
    /// What agents may do without asking.
    KnowledgeRules { rules: knowledge::Rules },
    /// The human's yes (perhaps with the item changed first) or no to an agent's proposal in `panel`'s message `msg`.
    KnowledgeDecide { panel: String, msg: String, approve: bool, #[serde(default)] item: Option<knowledge::Item>, #[serde(default)] secrets: std::collections::BTreeMap<String, String> },
    /// Mark a data source or connection as checked just now.
    KnowledgeVerify { id: String },
    /// The groups a project's agents see.
    KnowledgeScope { project: String, groups: Vec<String> },
    /// Reference more in a chat (an item, a recap, `g:<group>`), or stop referencing some.
    KnowledgeRefs { panel: String, #[serde(default)] add: Vec<knowledge::Ref>, #[serde(default)] remove: Vec<String> },
    KnowledgeHistory { id: String },
    /// One recap's messages by its project, for Knowledge's read-only view (answers `recap_messages` to `panel`).
    KnowledgeRecapMessages { panel: String, project: String, id: u64 },
    /// The human's language; `None` follows the system.
    SetLang { lang: Option<String> },
    SetTheme { theme: Option<String> },
    /// Agents' own tools turned off (Settings > Agents); all on by default.
    SetToolsOff { off: Vec<String> },
    /// The model recaps are summed up on (`None`: the default, Sonnet).
    SetRecapModel { model: Option<String> },
    /// A swarm worker's model when its leader names only the kind (None: the default).
    SetWorkerModel { kind: AgentKind, model: Option<String> },
    /// The human's spells, all of them, in order.
    SetSpells { spells: Vec<model::Spell> },
    WsRemoveAgent { panel: String, member: String },
    /// Every agent out of the chat at once; they can come back together from the closed list.
    WsRemoveAllAgents { panel: String },
    WsRenameAgent { panel: String, member: String, alias: String },
    WsAgentSettings { panel: String, member: String, alias: String, model: Option<String>, effort: Option<String>, #[serde(default)] prompt: String, mode: workspace::PermMode, #[serde(default)] guides: workspace::Overrides, #[serde(default)] mcp: workspace::Overrides, #[serde(default)] skills: workspace::Overrides, #[serde(default)] rule_picks: workspace::Overrides },
    WsSend { panel: String, text: String, #[serde(default)] reply_to: Option<String>, #[serde(default)] reply_quote: Option<String>, #[serde(default)] files: Vec<String>, #[serde(default)] refs: Vec<workspace::OutputRef>, #[serde(default)] asks: Vec<String>, #[serde(default)] skill: Option<String>, #[serde(default)] spells: Vec<workspace::SpellUse>, #[serde(default)] sel: Option<workspace::CodeSel>, #[serde(default)] sels: Vec<workspace::CodeSel>, #[serde(default)] doubts: Vec<u64>, #[serde(default)] swarm: Option<String>,
        /// From one agent's own box (Parallel): for it alone.
        #[serde(default)] to: Option<String> },
    /// The chat's agents each by themselves (Parallel), or in one conversation (Normal).
    WsParallel { panel: String, on: bool },
    /// Start the chat again from the human's message `msg`: it and everything after are deleted,
    /// the agents' conversations go back to before it, and `text` is sent in its place.
    WsRewind { panel: String, msg: String, text: String, #[serde(default)] reply_to: Option<String>, #[serde(default)] files: Vec<String>, #[serde(default)] refs: Vec<workspace::OutputRef>, #[serde(default)] asks: Vec<String>, #[serde(default)] skill: Option<String>, #[serde(default)] spells: Vec<workspace::SpellUse>, #[serde(default)] to: Option<String> },
    /// The project's files, for the 📎 picker.
    FilesList { panel: String },
    /// The Skills this chat's agents have, for the composer's Skill menu.
    WsSkills { panel: String },
    /// One project file's content, for the viewer.
    FileGet { panel: String, path: String },
    /// A picture made small for a list's thumbnail (`px` on its longer side): answers `file_thumb`.
    FileThumb { panel: String, path: String, px: u32 },
    /// A link to one file for the computer's browser, without the daemon's token in it: answers `file_ticket`.
    FileTicket { panel: String, path: String },
    /// Show a project file next to a panel.
    FileOpen { panel: String, path: String },
    /// A file in a new window (tab) of its own.
    FileOpenWindow { panel: String, path: String },
    /// Files the human picked from their computer: this chat may use them.
    FilesGrant { panel: String, paths: Vec<String> },
    /// A picture pasted into the composer (base64): kept, granted to the chat, path sent back.
    ImagePaste { panel: String, data: String, mime: String },
    WsPerm { request_id: String, decision: String },
    WsStop { panel: String },
    /// The human is typing in a chat's box (sent every half second or so while they do).
    WsTyping { panel: String },
    /// Start a poll; `vote` is the human's own pick (option index), if any.
    PollCreate { panel: String, question: String, #[serde(default)] description: String, options: Vec<String>, #[serde(default)] vote: Option<usize> },
    PollVote { panel: String, poll: String, option: usize },
    PollClose { panel: String, poll: String },
    /// The chat's plans (todo lists), from the human. Plans and tasks by id.
    TodoListCreate { panel: String, name: String, #[serde(default)] kind: workspace::PlanKind },
    TodoListRename { panel: String, list: String, name: String },
    TodoListRemove { panel: String, list: String },
    /// A step of its own at the end.
    TodoAdd { panel: String, list: String, text: String, #[serde(default)] detach: bool },
    /// Only what's given changes.
    TodoUpdate { panel: String, list: String, id: String, #[serde(flatten)] patch: agents::TaskPatch },
    /// These tasks become one step, run alongside; or each leaves its step.
    TodoGroup { panel: String, list: String, ids: Vec<String> },
    TodoUngroup { panel: String, list: String, ids: Vec<String> },
    TodoIgnore { panel: String, list: String, id: String },
    /// The human ticks a task done (or back), or takes one to do themselves (or lets it go).
    TodoTick { panel: String, list: String, ids: Vec<String>, done: bool },
    /// Into a todo list's 完成區, or out of it to `index`.
    TodoArchive { panel: String, list: String, ids: Vec<String>, put: bool, #[serde(default)] index: Option<usize> },
    TodoHold { panel: String, list: String, id: String, on: bool },
    /// A plan runs by itself (Recursion hands its tasks out and wakes the agents), or pauses.
    PlanAuto { panel: String, list: String, on: bool },
    /// A task waiting for the human is handed out again.
    PlanTaskResume { panel: String, list: String, id: String },
    /// One task of a run done again (see `plan_task_redo`).
    PlanTaskRedo { panel: String, list: String, id: String },
    /// A waiting task let go: the run goes on without it.
    PlanTaskSkip { panel: String, list: String, id: String },
    /// A run ended by the human: failed, the rest skipped.
    PlanEnd { panel: String, list: String },
    /// The human allows a task's check commands in this project; the checks run.
    PlanCheckAllow { panel: String, list: String, id: String },
    /// Home's 自動化: every project's workflows, the plans running (or waiting) in the chats open,
    /// and the switch. Answers `auto_overview`.
    AutoOverview,
    /// The switch for every plan running by itself.
    AutoOff { off: bool },
    /// When running plans stop waking an agent.
    AutoLimits { limits: model::AutoLimits },
    /// The workflows a chat's project can run (its own, then shared): answers `workflows`.
    WorkflowList { panel: String },
    /// The human saves a workflow (new without an id): a new version.
    WorkflowSave { panel: String, #[serde(default)] id: Option<String>, #[serde(default)] scope: String, name: String, #[serde(default)] note: String, #[serde(default)] steps: Vec<Vec<workflows::Spec>>, #[serde(default)] timeout_m: Option<u32>, #[serde(default)] kind: String, #[serde(default)] rounds: Option<u8>, #[serde(default)] max_agents: Option<u8>, #[serde(default)] sources: Option<workspace::Sources> },
    /// A workflow's trigger added or changed (no id: new). Not a new version.
    TriggerSet { panel: String, id: String, trigger: workflows::Trigger },
    TriggerDelete { panel: String, id: String, trigger: String },
    /// A trigger's run now, on or off: in its chat, as it would be.
    TriggerRunNow { panel: String, id: String, trigger: String },
    /// The human passes a gated task its agent finished, or sends it back (saying what to change).
    PlanGate { panel: String, list: String, id: String, pass: bool, #[serde(default)] note: String },
    /// A task of a running plan given to someone else.
    PlanTaskAssign { panel: String, list: String, id: String, assign: workspace::Assign },
    /// Project mode (agents/project.rs): the human appoints the project's agent (an agent of this
    /// kind and model in a chat of its own, or the one taken back before), or takes it back.
    /// A project's limits on workers.
    ProjectLimitsSet { session: String, limits: model::ProjectLimits },
    /// The human picks one of the choices of a project task's question.
    TaskAnswer { panel: String, list: String, id: String, choice: usize },
    /// Project mode: a task's chat, out of the project agent's chat, as its sub-window.
    TaskChatOpen { panel: String, list: String, task: String },
    /// How much memory this machine uses, for the summary's Worker tab (answered as `sys_mem`).
    SysMem,
    /// The human publishes a draft, as it is or as they edited it.
    WorkflowPublish { panel: String, id: String, #[serde(default)] edited: Option<WorkflowEdit> },
    WorkflowDiscard { panel: String, id: String },
    WorkflowDelete { panel: String, id: String },
    /// Shown first in this chat's Tasks, or not.
    WorkflowPin { panel: String, id: String, on: bool },
    /// Runs a workflow in this chat (for a card, if given): a plan that runs by itself.
    /// `tweak`: started with changes (⚙ 調整後執行), for this run only unless it says to save them.
    WorkflowRun { panel: String, id: String, #[serde(default)] card: Option<workspace::CardRef>, #[serde(default)] vars: std::collections::BTreeMap<String, String>, #[serde(default)] debate: Option<workspace::DebateRun>, #[serde(default)] tweak: Option<workflows::RunTweak> },
    /// A todo list's task dragged to `index`; a workflow's, before it starts, into a step's group or
    /// as a step of its own.
    TodoMove { panel: String, list: String, id: String, index: usize },
    TodoPlace { panel: String, list: String, id: String, step: usize, #[serde(default)] into: Option<usize> },
    TodoRemove { panel: String, list: String, ids: Vec<String> },
    /// Stop one agent's reply; the rest of the round goes on.
    WsStopAgent { panel: String, member: String },
    /// A project file as git's last commit has it and as it is now, for the diff viewer: answers `git_diff`.
    GitDiffRead { panel: String, path: String, #[serde(default)] base: Option<String> },
    /// A changes card's two sides (changes.rs), for the diff viewer: answers `changes`.
    ChangesRead { panel: String, id: String },
    /// Open a file of the chat's project at a line, from a location tag: in Neovim (a new tab) or VS Code.
    EditorOpen { panel: String, path: String, #[serde(default)] line: u64, editor: String },
    /// Mute an agent (`member`), or every agent of the chat (none given), or let them speak again.
    WsMute { panel: String, #[serde(default)] member: Option<String>, on: bool },
    /// The chat's master (agents/master.rs), or none (no `member`).
    WsMaster { panel: String, #[serde(default)] member: Option<String> },
    /// Take back what the master asked an agent (`msg`: its message).
    WsAskCancel { panel: String, msg: String },
    /// The master stopped (`msg`: the card that says so): it goes on, or `member` is it now and does.
    WsMasterAgain { panel: String, msg: String, #[serde(default)] member: Option<String> },
    WsSendNow { panel: String, #[serde(default)] member: Option<String> },
    /// Take back a human message still waiting in the queue, to the human's box.
    WsUnqueue { panel: String, msg: String },
    /// `refresh`: ask the CLI again rather than answer from what was asked lately.
    ModelsList { kind: AgentKind, #[serde(default)] refresh: bool },
    DocOpen { panel: String, doc: String },
    /// A document in a new window (tab) of its own.
    DocOpenWindow { panel: String, doc: String },
    /// A chat's settings (its own, its agents', its project's, their extensions) in a sub-window.
    SettingsOpenWindow { panel: String },
    /// Open an entry of a chat's 產出 list: a document in its panel, a page in the agent's browser.
    ArtifactOpen { panel: String, artifact: String },
    WsRoster,
    /// The chats last talked in, across Home and every project, for Home's Welcome; and how often
    /// the human cast each spell in them, for the composer's menu.
    RecentChats,
    /// Home's Dashboard: what the agents used over the last `days` days, for one session or all
    /// (`tz`: the human's minutes east of UTC, for where days begin).
    UsageReport { days: u64, #[serde(default)] session: Option<String>, #[serde(default)] tz: i64 },
    /// The Tasks page (tasks.rs): what those at work are on and what was done, in every open chat;
    /// `have`: the mark of the answer the page has, which isn't sent again.
    Tasks { #[serde(default)] have: String },
    /// The human says a chat's matter (matters.rs) is over, or that it isn't.
    MatterClose { panel: String, key: String, over: bool },
    /// One turn of an agent's, by a message of it ("": its latest), `recap`: in a stretch put away.
    TaskTurn { panel: String, from: String, #[serde(default)] msg: String, #[serde(default)] recap: Option<u64>, #[serde(default)] have: String },
    /// Home's Dashboard, "Tools & data" (stats.rs): `runs` "all", "only" or "none".
    StatsReport { days: u64, #[serde(default)] session: Option<String>, #[serde(default)] tz: i64, #[serde(default)] runs: String },
    /// Home's Dashboard, "Project activity" (gitstats.rs): every project's commits and worktrees.
    GitReport { days: u64, #[serde(default)] tz: i64 },
    /// Let a worktree of `repo` go (its folder removed, its branch kept), forget the ones whose
    /// folder is gone, or mark one not to be touched.
    WorktreeRelease { repo: String, path: String },
    WorktreePrune { repo: String },
    /// Remove a worktree's build output (`target/`, `node_modules/`…): the worktree stays.
    WorktreeCleanBuild { repo: String, path: String },
    WorktreeLock { repo: String, path: String, on: bool },
    /// The human opened something counted there (a Knowledge item): `kind` "know", `name` its id.
    StatsView { kind: String, name: String },
    ThreadOpen { panel: String, msg: String, quote: String, text: String },
    /// Translate a part of a message for the human (English↔Chinese), shown under it.
    WsTranslate { panel: String, msg: String, quote: String },
    WsUntranslate { panel: String, msg: String, quote: String },
    /// Translate a whole message sentence by sentence into `to` ("en" or "zh-TW"), each shown under its own.
    WsTranslateSentences { panel: String, msg: String, to: String, sentences: Vec<String> },
    ThreadSend { panel: String, thread: String, text: String },
    /// Start a thread again from the human's message at index `at` (see `Hub::thread_rewind`).
    ThreadRewind { panel: String, thread: String, at: usize, text: String },
    ThreadBring { panel: String, thread: String },
    /// Take a thread, document, page or poll off the 產出 list.
    OutputRemove { panel: String, id: String },
    DocGet { session: String, doc: String },
    DocAction { session: String, doc: String, action: String, data: String },
    AccountsList,
    /// Fetch every account's limits now (the usage panel or settings just opened).
    AccountsRefresh,
    /// For the settings' "about" page.
    DaemonInfo,
    /// Exit cleanly; the desktop app starts a fresh daemon (the current binary) when it reconnects.
    DaemonRestart,
    /// `name` may be empty: the account is then named after its email once logged in.
    AccountCreate { kind: AgentKind, #[serde(default)] name: String },
    AccountLogin { account: String },
    /// Add the login a CLI already has on this computer.
    AccountAdopt { kind: AgentKind },
    /// Logins the CLIs already have here that are not in Recursion yet (setup, add account).
    LoginsDetect,
    /// Which CLIs are installed; `fresh` looks again instead of using what is known.
    CliStatus { #[serde(default)] fresh: bool },
    /// Run a CLI's official installer in a setup terminal.
    CliInstall { kind: AgentKind },
    /// The setup terminal was closed.
    SetupClose { panel: String },
    AccountRename { account: String, name: String },
    AccountRemove { account: String },
    /// Whether Claude takes a token of `claude setup-token` (`rid`: whose answer it is).
    ClaudeTokenTest { token: String, #[serde(default)] rid: String },
    /// Keep the token just tested: a new account, or in place of the one `account` had.
    ClaudeTokenSave { token: String, #[serde(default)] account: Option<String>, #[serde(default)] name: String, #[serde(default)] rid: String },
    /// A local model server, new (no `account`) or changed. `key`: none keeps it, "" removes it.
    ServerSave { #[serde(default)] account: Option<String>, name: String, url: String, #[serde(default)] key: Option<String> },
    /// Ask a server for its models before it is saved (`key`, else the one kept for `account`).
    ServerTest { url: String, #[serde(default)] key: Option<String>, #[serde(default)] account: Option<String>, #[serde(default)] rid: Option<String> },
    /// A saved server's models, for the add-agent form.
    ServerModels { account: String },
    /// This client is the desktop app and can run agents' browser steps.
    BrowserHost,
    BrowseResult { id: u64, ok: bool, result: Option<serde_json::Value>, error: Option<String> },
}

/// Messages to a UI client.
#[derive(Serialize)]
#[serde(tag = "t", rename_all = "snake_case")]
enum Out<'a> {
    State { state: &'a State, terms: &'a HashMap<String, TermInfo> },
    Replay { panel: &'a str, data: String },
    Out { panel: &'a str, data: String },
    Exit { panel: &'a str },
    Error { msg: String },
    Models { kind: AgentKind, models: Vec<agents::ModelOption>, error: Option<String> },
    Doc { session: &'a str, doc: &'a str, html: Option<String> },
}

impl App {
    fn snapshot(&self) -> String {
        let st = self.state.lock().unwrap();
        let infos = self.term_infos.lock().unwrap();
        serde_json::to_string(&Out::State { state: &st, terms: &infos }).unwrap()
    }

    /// Each project's name, by id.
    fn project_names(&self) -> HashMap<String, String> {
        self.state.lock().unwrap().sessions.iter().map(|s| (s.id.clone(), s.name.clone())).collect()
    }

    /// Every chat, the closed ones too: (panel, title, its project's name or "" for Home, project id, open).
    fn every_chat(&self) -> Vec<(String, String, String, String, bool)> {
        let st = self.state.lock().unwrap();
        let place = |s: &model::Session| if s.home { String::new() } else { s.name.clone() };
        let mut list = vec![];
        for s in &st.sessions {
            for p in st.chats_of(&s.id) {
                let title = st.panels.get(&p).map(|x| x.title.clone()).unwrap_or_default();
                list.push((p, title, place(s), s.id.clone(), true));
            }
        }
        for c in &st.closed {
            match &c.what {
                model::ClosedWhat::Chat { panel, session, session_name, .. } => {
                    let home = st.sessions.iter().any(|s| s.id == *session && s.home);
                    list.push((panel.id.clone(), panel.title.clone(), if home { String::new() } else { session_name.clone() }, session.clone(), false));
                }
                model::ClosedWhat::Session { session, panels } => {
                    for p in panels.iter().filter(|p| p.kind == model::PanelKind::Workspace) {
                        list.push((p.id.clone(), p.title.clone(), session.name.clone(), session.id.clone(), false));
                    }
                }
                model::ClosedWhat::Agents { .. } => {}
            }
        }
        list
    }

    /// The projects (Home aside), and the folders worked in now (each project's own: one opened on
    /// a worktree is using it).
    fn git_projects(&self) -> (Vec<gitstats::Project>, Vec<String>) {
        let st = self.state.lock().unwrap();
        let projects: Vec<gitstats::Project> = st.sessions.iter().filter(|s| !s.home).map(|s| gitstats::Project { id: s.id.clone(), name: s.name.clone(), cwd: s.cwd.clone() }).collect();
        let mut in_use: Vec<String> = st.sessions.iter().map(|s| s.cwd.clone()).collect();
        in_use.extend(gitstats::busy_dirs());
        (projects, in_use)
    }

    /// Everything Knowledge shows.
    fn knowledge_list(&self) -> serde_json::Value {
        knowledge::empty_old_trash();
        let names = self.project_names();
        let recaps: Vec<serde_json::Value> = knowledge::recap_projects()
            .into_iter()
            .flat_map(|p| {
                let pname = names.get(&p).cloned().unwrap_or_default();
                recaps::index(&p).into_iter().map(move |r| serde_json::json!({ "key": knowledge::recap_id(&p, r.id), "project": p, "project_name": pname, "group": knowledge::recap_group(&r, &pname), "recap": r }))
            })
            .collect();
        // Each project's decisions in force (its Wiki), a row of its own beside its recaps (in the
        // group of its latest; `chat`: the chat of that one, to open it in).
        let mut decisions: Vec<serde_json::Value> = Vec::new();
        for r in recaps.iter().rev() {
            let (Some(p), Some(chat)) = (r["project"].as_str(), r["recap"]["chat"].as_str()) else { continue };
            if decisions.iter().any(|d| d["project"] == p) {
                continue;
            }
            let v = self.hub.decisions_view(p, chat);
            let items = v["items"].as_array().cloned().unwrap_or_default();
            if items.is_empty() {
                continue;
            }
            let count = |s: Option<&str>| items.iter().filter(|i| i["status"].as_str() == s).count();
            decisions.push(serde_json::json!({
                "key": format!("decisions:{p}"), "project": p, "project_name": r["project_name"], "chat": chat, "chat_label": r["recap"]["chat_label"],
                "group": r["group"], "in_force": count(Some("in_force")) + count(None), "replaced": count(Some("replaced")), "not_decision": count(Some("not_decision")),
                "upto": v["upto"], "recaps_upto": v["recaps_upto"], "built": v["built"], "stale": v["stale"], "sorted": v["sorted"], "working": v["working"],
            }));
        }
        // Each project's memory (memory.rs): its lessons, what happened and its terms, a row of its own
        // (in the group of its latest recap), opened to read and tidy.
        let mut memory: Vec<serde_json::Value> = Vec::new();
        for (p, pname) in &names {
            let (lessons, events, terms) = (memory::lessons(p), memory::events(p), memory::terms(p));
            if lessons.is_empty() && events.is_empty() && terms.is_empty() {
                continue;
            }
            let group = recaps.iter().rev().find(|r| r["project"] == p.as_str()).map(|r| r["group"].clone()).unwrap_or(serde_json::json!(""));
            let updated = lessons.iter().map(|l| l.updated.max(l.at)).chain(events.last().map(|e| e.at)).max().unwrap_or(0);
            memory.push(serde_json::json!({
                "key": format!("memory:{p}"), "project": p, "project_name": pname, "group": group, "updated": updated,
                "lessons": lessons.iter().filter(|l| l.off.is_empty() && !l.is_note()).count(), "notes": lessons.iter().filter(|l| l.off.is_empty() && l.is_note()).count(), "lessons_off": lessons.iter().filter(|l| !l.off.is_empty()).count(),
                "events": events.len(), "terms": terms.len(), "bare": terms.iter().filter(|t| t.aliases.is_empty()).count(),
            }));
        }
        // Where each recap came from: its chat, open, closed (to reopen) or deleted for good.
        let mut chats: HashMap<String, serde_json::Value> = HashMap::new();
        for r in &recaps {
            let Some(chat) = r["recap"]["chat"].as_str().filter(|c| !chats.contains_key(*c)) else { continue };
            let source = self.chat_source(chat);
            chats.insert(chat.to_string(), source);
        }
        let projects: Vec<serde_json::Value> = {
            let st = self.state.lock().unwrap();
            st.sessions.iter().map(|s| serde_json::json!({ "id": s.id, "name": s.name, "home": s.home })).collect()
        };
        let scopes: HashMap<String, Vec<String>> = names.iter().map(|(id, name)| (id.clone(), knowledge::scope(id, name))).collect();
        serde_json::json!({ "t": "knowledge", "items": knowledge::items(), "recaps": recaps, "decisions": decisions, "memory": memory, "projects": projects, "scopes": scopes, "refs": knowledge::all_refs(), "rules": knowledge::rules(), "log": knowledge::log_lines(200), "chats": chats })
    }

    /// A chat as Knowledge names it: open; closed, with the closed entry that reopens it; or gone.
    fn chat_source(&self, chat: &str) -> serde_json::Value {
        let (open, closed) = {
            let st = self.state.lock().unwrap();
            let open = st.panels.get(chat).map(|p| p.title.clone());
            let closed = st.closed.iter().rev().find_map(|c| match &c.what {
                model::ClosedWhat::Chat { panel, .. } if panel.id == chat => Some((c.id.clone(), panel.title.clone())),
                model::ClosedWhat::Session { panels, .. } => panels.iter().find(|p| p.id == chat).map(|p| (c.id.clone(), p.title.clone())),
                _ => None,
            });
            (open, closed)
        };
        let named = |title: String| Some(self.hub.chat_name(chat)).filter(|n| !n.is_empty()).unwrap_or(title);
        match (open, closed) {
            (Some(title), _) => serde_json::json!({ "state": "open", "name": named(title) }),
            (None, Some((id, title))) => serde_json::json!({ "state": "closed", "name": named(title), "closed": id }),
            (None, None) => serde_json::json!({ "state": "gone" }),
        }
    }

    /// The project folder of a chat (Home's for a Home chat, wherever it works itself), or of a
    /// project by its id (Home's 自動化 writes a project's workflows without a chat of it): what
    /// its roles and workflows are kept by.
    fn cwd_of(&self, panel: &str) -> Result<String, String> {
        let st = self.state.lock().unwrap();
        st.session_of_panel(panel).or_else(|| st.sessions.iter().find(|s| s.id == panel)).map(|s| s.cwd.clone()).ok_or_else(|| "This chat is no longer open.".to_string())
    }

    /// The folder a chat works in, or a project by its id.
    fn work_dir(&self, panel: &str) -> Result<String, String> {
        let own = self.state.lock().unwrap().panel_cwd(panel);
        own.map_or_else(|| self.cwd_of(panel), Ok)
    }

    /// Starts the runs of the triggers come due (checked every half minute). One due while
    /// Recursion wasn't running is missed, not made up for; one whose last run is still going is
    /// skipped (unless it may overlap), and so is every one while the switch for everything is off.
    async fn trigger_loop(self: Arc<Self>) {
        let mut looked = 0u64;
        loop {
            // Every second, but the folders are only read when one comes due (or every half minute).
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            let soon = self.trig_soon.load(std::sync::atomic::Ordering::Relaxed);
            let now = workspace::now_ms();
            if now < soon && now - looked < 30_000 {
                continue;
            }
            looked = now;
            // Workflow is hidden (to be made again): none of its triggers fire meanwhile.
            if !crate::workflows::SHOWN {
                continue;
            }
            let (cwds, off): (Vec<(String, bool)>, bool) = {
                let st = self.state.lock().unwrap();
                let mut seen = HashSet::new();
                (st.sessions.iter().filter(|s| seen.insert(s.cwd.clone())).map(|s| (s.cwd.clone(), s.home)).collect(), st.auto_off)
            };
            let mut any = false;
            let mut shared_done = false;
            let mut soonest = u64::MAX;
            for (cwd, home) in cwds {
                let (mut due, next) = workflows::due(&cwd, false, now);
                soonest = soonest.min(next);
                if !shared_done {
                    shared_done = true;
                    let (more, next) = workflows::due(&cwd, true, now);
                    due.extend(more);
                    soonest = soonest.min(next);
                }
                let _ = home;
                for (w, t, missed) in due {
                    any = true;
                    let fired = |what: &str, why: String, run: String| workflows::fired(&cwd, &w.id, &t.id, workflows::Fired { at: now, what: what.into(), why, run });
                    if missed {
                        fired("missed", String::new(), String::new());
                    } else if off {
                        fired("skipped", i18n::t("trig.skip.off"), String::new());
                    } else if self.cwd_of(&t.chat).is_err() {
                        fired("skipped", i18n::t("trig.skip.chat"), String::new());
                    } else if !t.overlap && self.hub.running_of(&t.chat, &w.id) {
                        fired("skipped", i18n::t("trig.skip.running"), String::new());
                    } else {
                        match self.hub.workflow_run(&t.chat, &w, None, &workflows::when_words(&t.when), Default::default(), None) {
                            Ok(plan) => fired("ran", String::new(), plan),
                            Err(e) => fired("skipped", e, String::new()),
                        }
                    }
                }
            }
            // A trigger set meanwhile (0) is looked at next time anyway.
            let _ = self.trig_soon.compare_exchange(soon, soonest, std::sync::atomic::Ordering::Relaxed, std::sync::atomic::Ordering::Relaxed);
            if any {
                self.hub.broadcast(serde_json::json!({ "t": "workflows_changed" }));
            }
        }
    }

    fn auto_overview(&self) -> String {
        let (sessions, off): (Vec<(String, String, String, bool, Vec<String>)>, bool) = {
            let st = self.state.lock().unwrap();
            (st.sessions.iter().map(|s| (s.id.clone(), s.name.clone(), s.cwd.clone(), s.home, s.windows.iter().flat_map(|w| w.panel_ids()).filter(|p| st.panels.get(p).is_some_and(|x| x.kind == PanelKind::Workspace)).collect())).collect(), st.auto_off)
        };
        let plans = self.hub.all_plans();
        // A chat's name as the sidebar shows it: its title, else its own name.
        let titles: HashMap<String, String> = self.state.lock().unwrap().panels.iter().map(|(id, p)| (id.clone(), p.title.clone())).collect();
        let projects: Vec<serde_json::Value> = sessions
            .iter()
            .map(|(id, name, cwd, home, chats)| {
                // Whole workflows (the 任務 page shows their steps and edits them); the shared ones once, under Home.
                let rls: Vec<serde_json::Value> = roles::list(cwd).into_iter().filter(|r| !(r.scope == "shared" && !home)).map(|r| { let mut v = serde_json::to_value(&r).unwrap_or_default(); v["scope"] = r.scope.clone().into(); v }).collect();
                let wfs: Vec<serde_json::Value> = workflows::list(cwd).into_iter().filter(|w| !(w.scope == "shared" && !home)).map(|w| { let mut v = serde_json::to_value(&w).unwrap_or_default(); v["scope"] = w.scope.clone().into(); v }).collect();
                let name_of = |c: &String| titles.get(c).cloned().filter(|t| !t.is_empty()).unwrap_or_else(|| self.hub.chat_name(c));
                let mine: Vec<serde_json::Value> = plans.iter().filter(|(p, _)| chats.contains(p)).map(|(p, l)| serde_json::json!({ "panel": p, "chat": name_of(p), "plan": l })).collect();
                let named: Vec<serde_json::Value> = chats.iter().map(|c| serde_json::json!({ "id": c, "name": name_of(c), "members": self.hub.members_of(c) })).collect();
                serde_json::json!({ "id": id, "name": name, "home": home, "cwd": cwd, "chats": chats, "named": named, "workflows": wfs, "roles": rls, "plans": mine })
            })
            .collect();
        let limits = *self.hub.auto_limits.lock().unwrap();
        serde_json::json!({ "t": "auto_overview", "off": off, "limits": limits, "projects": projects }).to_string()
    }

    fn workflows_reply(&self, panel: &str) -> Result<String, String> {
        let cwd = self.cwd_of(panel)?;
        let list = workflows::list(&cwd);
        let rls: Vec<serde_json::Value> = roles::list(&cwd).into_iter().map(|r| { let mut v = serde_json::to_value(&r).unwrap_or_default(); v["scope"] = r.scope.clone().into(); v }).collect();
        Ok(serde_json::json!({ "t": "workflows", "panel": panel, "list": list.iter().map(|w| { let mut v = serde_json::to_value(w).unwrap_or_default(); v["scope"] = w.scope.clone().into(); v }).collect::<Vec<_>>(), "roles": rls }).to_string())
    }

    /// The workflow tools, for agent `member` (`alias`) in `panel`: list and read the workflows the
    /// project can run, and write drafts the human publishes.
    pub fn workflow_tool(&self, panel: &str, alias: &str, name: &str, args: &serde_json::Value) -> Result<String, String> {
        let cwd = self.cwd_of(panel)?;
        let members = self.hub.members_of(panel);
        let names = |id: &str| members.iter().find(|m| m.id == id).map(|m| m.alias.clone()).unwrap_or_else(|| "agent".into());
        let all_roles = roles::list(&cwd);
        let role_name = |id: &str| all_roles.iter().find(|r| r.id == id).map(|r| r.name.clone()).unwrap_or_else(|| id.to_string());
        match name {
            "workflow_list" => {
                let list = workflows::list(&cwd);
                Ok(if list.is_empty() {
                    "No workflows yet. workflow_write drafts one for the human to publish.".into()
                } else {
                    list.iter().map(|w| format!("\"{}\" (id {}, {}{}){}", w.name, w.id, if w.scope == "shared" { "shared" } else { "this project" }, if w.version > 0 { format!(", v{}", w.version) } else { ", only a draft".into() }, if w.note.is_empty() { String::new() } else { format!(" — {}", w.note) })).collect::<Vec<_>>().join("\n")
                })
            }
            "workflow_read" => {
                let w = workflows::find(&cwd, args["workflow"].as_str().unwrap_or("")).ok_or_else(|| "No such workflow: see workflow_list.".to_string())?;
                Ok(workflows::for_agent(&w, &names, &role_name))
            }
            "workflow_write" => {
                let why = args["why"].as_str().unwrap_or("").trim().to_string();
                if why.is_empty() {
                    return Err("Say in `why` what it is based on, for the human.".into());
                }
                let spec = |v: &serde_json::Value| -> Result<workflows::Spec, String> {
                    let who = v["who"].as_str().unwrap_or("anyone").trim().trim_start_matches('@');
                    let assign = if who.is_empty() || who.eq_ignore_ascii_case("anyone") {
                        workspace::Assign::Anyone
                    } else if let Some(r) = who.strip_prefix("role:") {
                        workspace::Assign::Role(all_roles.iter().find(|x| x.id == r.trim() || x.name.eq_ignore_ascii_case(r.trim())).map(|x| x.id.clone()).ok_or_else(|| format!("No role {} in this project: the human writes roles in 任務 › 角色.", r.trim()))?)
                    } else {
                        workspace::Assign::Member(members.iter().find(|m| m.alias.eq_ignore_ascii_case(who)).map(|m| m.id.clone()).ok_or_else(|| format!("No member @{who} in this chat."))?)
                    };
                    let rel = match v["after"].as_str().unwrap_or("any") {
                        "same" => workspace::Rel::Same,
                        "other" => workspace::Rel::Other,
                        _ => workspace::Rel::Any,
                    };
                    let checks = v["done_when"].as_array().map(|a| a.iter().filter_map(|c| c.as_str()).filter_map(|c| match c.split_once(':') {
                        Some(("cmd", x)) => Some(workflows::Check::Cmd { cmd: x.trim().to_string(), timeout_s: None }),
                        Some(("file", x)) => Some(workflows::Check::File { path: x.trim().to_string() }),
                        Some(("prompt", x)) => Some(workflows::Check::Prompt { text: x.trim().to_string() }),
                        Some(("rule", x)) => Some(workflows::Check::Rule { code: x.trim().to_string() }),
                        _ => None,
                    }).collect()).unwrap_or_default();
                    // Knowledge items by name or id; an unknown one is said, not dropped quietly.
                    let all = knowledge::items();
                    let knowledge = v["knowledge"].as_array().map(|a| a.iter().filter_map(|k| k.as_str()).map(|k| all.iter().find(|i| i.id == k.trim() || i.name.eq_ignore_ascii_case(k.trim())).map(|i| i.id.clone()).ok_or_else(|| format!("No Knowledge item {k}: see knowledge_search."))).collect::<Result<Vec<_>, _>>()).transpose()?.unwrap_or_default();
                    let outputs = v["outputs"].as_array().map(|a| a.iter().filter_map(|o| o.as_str()).map(|o| o.trim().to_string()).filter(|o| !o.is_empty() && !o.starts_with('/') && !o.contains("..")).collect()).unwrap_or_default();
                    // A step number (1 the first) as written; the workflow keeps it from 0.
                    let back_to = v["back_to"].as_u64().filter(|n| *n >= 1).map(|n| n as usize - 1);
                    let back_max = v["back_max"].as_u64().map(|n| n.clamp(1, 20) as u32);
                    Ok(workflows::Spec { knowledge, outputs, back_to, back_max, text: v["title"].as_str().unwrap_or("").to_string(), goal: v["goal"].as_str().unwrap_or("").to_string(), how: v["how"].as_str().unwrap_or("").to_string(), refs: v["references"].as_str().unwrap_or("").to_string(), detach: v["dont_wait"].as_bool().unwrap_or(false), assign, rel, checks, retries: None, gate: v["human_passes"].as_bool().unwrap_or(false), timeout_m: None, ..Default::default() })
                };
                let steps = args["steps"].as_array().ok_or("Give `steps`: each a task, or a list of tasks to run alongside.")?.iter().map(|s| match s.as_array() { Some(a) => a.iter().map(spec).collect::<Result<Vec<_>, _>>(), None => spec(s).map(|t| vec![t]) }).collect::<Result<Vec<_>, _>>()?;
                let w = workflows::draft(&cwd, args["workflow"].as_str(), args["name"].as_str().unwrap_or(""), args["note"].as_str().unwrap_or(""), steps, alias, &why, panel)?;
                let name = w.draft.as_ref().map(|d| d.name.clone()).unwrap_or_default();
                self.hub.workflow_note(panel, &w.id, i18n::t("wf.drafted").replace("{alias}", alias).replace("{name}", &name));
                self.hub.broadcast(serde_json::json!({ "t": "workflows_changed" }));
                Ok(format!("Drafted \"{name}\" (id {}). The human opens it from the chat, edits it if needed, and publishes it; only then can it run. Tell them briefly what it does.", w.id))
            }
            _ => Err(format!("Unknown tool {name}")),
        }
    }

    /// Recaps changed from Knowledge: their chats' lists, and Knowledge itself.
    fn knowledge_recaps_changed(&self, ids: &[String]) {
        for (project, id) in ids.iter().filter_map(|i| knowledge::parse_recap_id(i)) {
            if let Some(r) = recaps::index(&project).into_iter().find(|r| r.id == id) {
                self.hub.broadcast(serde_json::json!({ "t": "recap_changed", "panel": r.chat }));
            }
        }
        self.hub.broadcast(serde_json::json!({ "t": "knowledge_changed" }));
    }

    /// The Knowledge tools, for agent `member` (`alias`) in `panel`: search and read what the chat
    /// can see; add, change and delete items, done at once or put to the human (`knowledge::rules`).
    pub fn knowledge_tool(&self, panel: &str, member: &str, alias: &str, name: &str, args: &serde_json::Value) -> Result<String, String> {
        let (project, pname) = self.state.lock().unwrap().session_of_panel(panel).map(|s| (s.id.clone(), s.name.clone())).ok_or("This chat is no longer open.")?;
        let names = self.project_names();
        let mut seen = knowledge::visible(knowledge::entries(&names), &knowledge::scope(&project, &pname), &knowledge::refs(panel));
        // The project's own memory: its lessons (those turned off too, said so) and what happened.
        memory::link_old_lessons(&project);
        for l in memory::lessons(&project) {
            let name = if l.off.is_empty() { l.when.clone() } else { format!("{} (off)", l.when) };
            seen.push(knowledge::Entry { id: l.label(), kind: "lesson".into(), name, group: String::new(), archived: !l.off.is_empty(), words: l.text().to_lowercase(), updated: l.updated, recap: None, item: None, text: Some(l.for_agent()) });
        }
        let labels: std::collections::HashMap<String, String> = memory::lessons(&project).into_iter().map(|l| (l.id.clone(), l.label())).collect();
        for e in memory::events(&project).into_iter().rev().take(2000) {
            let msgs = e.msgs.iter().map(|n| format!("#{n}")).collect::<Vec<_>>().join(", ");
            let lesson = labels.get(&e.lesson).map(|l| format!("Lesson learned from it: {l}\n")).unwrap_or_default();
            let model = if e.model.is_empty() { String::new() } else { format!(" ({})", e.model) };
            let text = format!("# Event {} · {} · @{}{model}\n{}\n{}\nmessages {msgs} of chat {}\n{lesson}", e.kind, recaps::clock(e.at), e.alias, e.text, e.outcome, e.chat);
            seen.push(knowledge::Entry { id: format!("E-{}", e.id), kind: "event".into(), name: format!("{} · {}", e.kind, e.text.chars().take(80).collect::<String>()), group: String::new(), archived: false, words: format!("{} {} {}", e.kind, e.text, e.outcome).to_lowercase(), updated: e.at, recap: None, item: None, text: Some(text) });
        }
        let reason = args["reason"].as_str().unwrap_or("").trim().to_string();
        let meta = knowledge::Meta { by: alias.to_string(), chat: panel.to_string(), reason: reason.clone(), approved: false };
        // An item this chat may change: one it can see, not a recap.
        let mine = |id: &str| -> Result<knowledge::Item, String> {
            seen.iter().find(|e| e.id == id).and_then(|e| e.item.clone()).ok_or_else(|| format!("No item `{id}` this chat can change (recaps can't be changed here). Find ids with knowledge_search."))
        };
        let rules = knowledge::rules();
        match name {
            "knowledge_search" => {
                let out = knowledge::search(seen, args["query"].as_str().unwrap_or(""), args["kind"].as_str().filter(|k| !k.is_empty()), &memory::aliases(&project));
                // Each item found counts as a hit: its id starts the line.
                for id in out.lines().filter_map(|l| l.split_once(" · ").map(|(id, _)| id.to_string())) {
                    self.know_stat(panel, member, alias, &id, "hit", 0);
                }
                Ok(out)
            }
            "lesson_write" => self.lesson_write(panel, member, alias, &project, &seen, args),
            "knowledge_write" | "knowledge_delete" if reason.is_empty() => Err("Say why in `reason`: the human sees it and it is kept with the change.".into()),
            "knowledge_write" => {
                let id = args["id"].as_str().map(str::trim).filter(|i| !i.is_empty());
                let base = id.map(&mine).transpose()?;
                let item = knowledge::from_agent(base.as_ref(), args)?;
                let action = if base.is_some() { "update" } else { "create" };
                let what: Vec<String> = base.as_ref().map(|b| knowledge::diff(b, &item)).unwrap_or_default();
                if base.is_some() && what.is_empty() {
                    return Ok("Nothing to change: it already says that.".into());
                }
                let mut change = knowledge::Change { action: action.into(), by: alias.into(), item: item.id.clone(), name: item.name.clone(), reason, from_v: base.as_ref().map(|b| b.version).unwrap_or(0), changed: what, ..Default::default() };
                if rules.asks(action) {
                    change.state = "pending".into();
                    change.proposed = Some(item);
                    self.hub.post_knowledge(panel, member, change);
                    return Ok("Put to the human: they approve or reject it in the chat, and you will see which there. Don't repeat it meanwhile.".into());
                }
                let saved = knowledge::save(item, &meta, &Default::default())?;
                knowledge::keep_in_view(panel, &knowledge::scope(&project, &pname), &saved)?;
                change.state = "done".into();
                change.item = saved.id.clone();
                change.to_v = saved.version;
                self.hub.post_knowledge(panel, member, change);
                self.hub.broadcast(serde_json::json!({ "t": "knowledge_changed" }));
                Ok(format!("Saved: `{}` \"{}\" v{}.", saved.id, saved.name, saved.version))
            }
            "knowledge_delete" => {
                let it = mine(args["id"].as_str().unwrap_or("").trim())?;
                let mut change = knowledge::Change { action: "delete".into(), by: alias.into(), item: it.id.clone(), name: it.name.clone(), reason, from_v: it.version, ..Default::default() };
                if rules.asks("delete") {
                    change.state = "pending".into();
                    self.hub.post_knowledge(panel, member, change);
                    return Ok("Put to the human: they approve or reject it in the chat, and you will see which there.".into());
                }
                knowledge::trash(&[it.id.clone()], &meta)?;
                change.state = "done".into();
                self.hub.post_knowledge(panel, member, change);
                self.hub.broadcast(serde_json::json!({ "t": "knowledge_changed" }));
                Ok(format!("Deleted \"{}\": it is in the trash, where the human can bring it back.", it.name))
            }
            _ => {
                let id = args["id"].as_str().unwrap_or("").trim();
                let e = seen.into_iter().find(|e| e.id == id).ok_or_else(|| format!("No knowledge `{id}` this chat can see. Find ids with knowledge_search."))?;
                let out = match (e.recap, e.item) {
                    _ if e.text.is_some() => e.text.unwrap_or_default(),
                    (Some((p, r)), _) => knowledge::recap_for_agent(&p, &r),
                    (_, Some(it)) => it.for_agent(),
                    _ => String::new(),
                };
                self.know_stat(panel, member, alias, id, "call", stats::tokens(&out));
                Ok(out)
            }
        }
    }

    /// `lesson_write`: an agent keeps (or changes, or turns off) one of the project's lessons. In use
    /// at once; its evidence must be messages of this chat. A near copy of one in use is refused,
    /// pointing at it.
    fn lesson_write(&self, panel: &str, member: &str, alias: &str, project: &str, seen: &[knowledge::Entry], args: &serde_json::Value) -> Result<String, String> {
        let s = |k: &str| args[k].as_str().unwrap_or("").trim().to_string();
        let (when, tried, worked, off) = (s("when"), s("tried"), s("worked"), s("off"));
        let (group, category) = (s("group"), s("category"));
        let note = s("kind") == "note";
        // The kinds in use, said back so the next lesson reuses them (and this one can be moved to one).
        let kinds = |project: &str| {
            let all = memory::categories(project);
            if all.is_empty() {
                return String::new();
            }
            format!("\nKinds of mistake in use (大類 › 小類, times): {}.", all.iter().map(|(g, c, n)| format!("{} ({n})", memory::category_name(g, c))).collect::<Vec<_>>().join("; "))
        };
        let evidence: Vec<u64> = args["evidence"].as_array().map(|a| a.iter().filter_map(|n| n.as_u64().or_else(|| n.as_str().and_then(|x| x.trim_start_matches('#').parse().ok()))).collect()).unwrap_or_default();
        let last = self.hub.last_seq(panel);
        if let Some(bad) = evidence.iter().find(|&&n| n == 0 || n > last) {
            return Err(format!("#{bad} isn't a message of this chat (its messages go up to #{last})."));
        }
        let now = workspace::now_ms();
        let id = s("id");
        if !id.is_empty() {
            let out = memory::with_lessons(project, |all| {
                let l = memory::find(all, &id).ok_or_else(|| format!("No lesson or note {id}: knowledge_search with kind lesson lists them."))?;
                for (f, v) in [(&mut l.when, &when), (&mut l.tried, &tried), (&mut l.worked, &worked)] {
                    if !v.is_empty() {
                        *f = v.clone();
                    }
                }
                for n in &evidence {
                    if !l.evidence.contains(n) {
                        l.evidence.push(*n);
                    }
                }
                if !off.is_empty() {
                    l.off = off.clone();
                }
                l.updated = now;
                Ok((l.label(), l.id.clone()))
            })?;
            if !group.is_empty() && !out.0.starts_with('N') {
                memory::set_category(project, &out.1, &group, &category)?;
            }
            let event = s("event");
            if !event.is_empty() && memory::events(project).iter().any(|e| e.id == event.trim().trim_start_matches("E-")) {
                let _ = memory::link_lesson(project, &out.1, Some(&event), Default::default());
            }
            let out = out.0;
            self.hub.broadcast(serde_json::json!({ "t": "memory_changed", "project": project }));
            return Ok(if off.is_empty() { format!("{out} changed.{}", kinds(project)) } else { format!("{out} turned off: agents no longer get it.") });
        }
        if note && (when.is_empty() || worked.is_empty()) {
            return Err("A note needs `when` (when it applies) and `worked` (what holds, and how you know).".into());
        }
        if !note && (when.is_empty() || tried.is_empty() || worked.is_empty()) {
            return Err("A lesson needs `when` (when it applies), `tried` (what failed first, and why) and `worked` (what worked, and how you know).".into());
        }
        if evidence.is_empty() {
            return Err("Give `evidence`: the numbers of this chat's messages it comes from.".into());
        }
        if !note && group.is_empty() {
            return Err(format!("Give `group` (大類) and `category` (小類): what kind of mistake it was, for counting the mistakes made.{}", kinds(project)));
        }
        // A near copy: one of its kind (lesson L, note N) in use already matching most of its `when`.
        let live: Vec<&knowledge::Entry> = seen.iter().filter(|e| e.kind == "lesson" && !e.archived && e.id.starts_with('N') == note).collect();
        let docs: Vec<(String, String, u64)> = live.iter().map(|e| (e.name.clone(), e.words.clone(), e.updated)).collect();
        let keys = memory::keywords(&when).into_iter().filter(|k| k.chars().count() >= 2).collect::<Vec<_>>();
        if let Some(&best) = memory::rank(&keys.join(" "), &[], &docs).first() {
            let groups = memory::expand(&keys, &[]);
            let hit = groups.iter().filter(|g| g.iter().any(|k| docs[best].0.to_lowercase().contains(k.as_str()))).count();
            if keys.len() >= 3 && hit * 3 >= keys.len() * 2 {
                return Err(format!("Much like {} \"{}\": change that one (`id`: {}) instead of adding a near copy, or say `when` more precisely if it is another thing.", live[best].id, live[best].name, live[best].id));
            }
        }
        let l = memory::with_lessons(project, |all| {
            let num = all.iter().map(|l| l.num).max().unwrap_or(0) + 1;
            let (group, category, kind) = if note { (String::new(), String::new(), "note".to_string()) } else { (group, category, String::new()) };
            let l = memory::Lesson { id: model::new_id(), num, at: now, updated: now, chat: panel.to_string(), by: alias.to_string(), when, tried, worked, evidence, off: String::new(), events: vec![], group, category, kind };
            all.push(l.clone());
            Ok(l)
        })?;
        if note {
            self.hub.broadcast(serde_json::json!({ "t": "memory_changed", "project": project }));
            return Ok(format!("Kept as note {}: in use at once; the project's agents are told the memory changed and find it by its `when` with knowledge_search.", l.label()));
        }
        // What went wrong, among the events: the one named, else one kept for it.
        let ev = memory::Event { at: now, chat: panel.to_string(), by: member.to_string(), alias: alias.to_string(), kind: "lesson".into(), text: l.when.chars().take(300).collect(), outcome: l.worked.chars().take(1500).collect(), msgs: l.evidence.clone(), model: self.hub.model_of(panel, member), ..Default::default() };
        let event = s("event");
        let linked = memory::link_lesson(project, &l.id, Some(event.as_str()).filter(|e| !e.is_empty()), ev).ok();
        self.hub.broadcast(serde_json::json!({ "t": "memory_changed", "project": project }));
        let from = match linked {
            Some(e) if !event.is_empty() && e == event.trim().trim_start_matches("E-") => format!(" Linked to the event it was learned from, E-{e}."),
            Some(e) => format!("{} Kept as event E-{e}.", if event.is_empty() { "" } else { " No event by that id:" }),
            None => String::new(),
        };
        Ok(format!("Kept as {} ({}): in use at once; the project's agents are told there is a new lesson and find it by its `when` with knowledge_search.{from}{}", l.label(), memory::category_name(&l.group, &l.category), kinds(project)))
    }

    /// Count something done with a Knowledge item (stats.rs): read, found, referenced.
    fn know_stat(&self, panel: &str, who: &str, alias: &str, id: &str, act: &str, tok: u64) {
        stats::record(stats::Event { at: workspace::now_ms(), chat: panel.into(), who: who.into(), alias: alias.into(), kind: "know".into(), name: id.into(), act: act.into(), ok: Some(true), tok, ..Default::default() });
    }

    /// The human's answer to an agent's proposal: applied (as it was, or as the human changed it)
    /// on a yes; on a no, only said. An item changed since the proposal is not overwritten.
    fn knowledge_decide(&self, panel: &str, msg: &str, approve: bool, edited: Option<knowledge::Item>, secrets: &std::collections::BTreeMap<String, String>) -> Result<(), String> {
        let mut change = self.hub.knowledge_change(panel, msg).ok_or_else(|| tr!("knowledge.err.noProposal"))?;
        if change.state != "pending" {
            return Err(tr!("knowledge.err.decided"));
        }
        if !approve {
            change.state = "rejected".into();
            self.hub.knowledge_decided(panel, msg, change);
            return Ok(());
        }
        let current = knowledge::items().into_iter().find(|x| x.id == change.item && x.deleted == 0);
        if change.action != "create" {
            let now = current.as_ref().ok_or_else(|| tr!("knowledge.err.gone"))?;
            if now.version != change.from_v {
                return Err(tr!("knowledge.err.stale", from = change.from_v, to = now.version));
            }
        }
        let meta = knowledge::Meta { by: change.by.clone(), chat: panel.to_string(), reason: change.reason.clone(), approved: true };
        if change.action == "delete" {
            knowledge::trash(&[change.item.clone()], &meta)?;
        } else {
            let item = edited.or_else(|| change.proposed.clone()).ok_or_else(|| tr!("knowledge.err.noProposal"))?;
            let saved = knowledge::save(item, &meta, secrets)?;
            if let Some((project, pname)) = self.state.lock().unwrap().session_of_panel(panel).map(|s| (s.id.clone(), s.name.clone())) {
                knowledge::keep_in_view(panel, &knowledge::scope(&project, &pname), &saved)?;
            }
            change.item = saved.id.clone();
            change.name = saved.name.clone();
            change.to_v = saved.version;
        }
        change.state = "approved".into();
        self.hub.knowledge_decided(panel, msg, change);
        self.hub.broadcast(serde_json::json!({ "t": "knowledge_changed" }));
        Ok(())
    }

    fn mark_changed(&self) {
        let _ = self.changed.send(());
        self.save.notify_one();
    }

    fn save_now(&self) {
        let json = serde_json::to_vec_pretty(&*self.state.lock().unwrap()).unwrap();
        // Told of a change that isn't in it (a terminal's running program): nothing to write.
        let mut last = self.saved.lock().unwrap();
        let path = home().join("state.json");
        if *last == json && path.exists() {
            return;
        }
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, &json).is_ok() && std::fs::rename(&tmp, &path).is_ok() {
            *last = json;
        }
    }

    /// Test a server in the background; the settings page sees "testing", then the result.
    fn mcp_test(&self, name: String) {
        let Some(server) = self.hub.mcps.get(&name) else { return };
        let hub = self.hub.clone();
        let status = |state, tools, error| mcp::Status { state, tools, error, at: workspace::now_ms() };
        hub.mcps.set_status(&name, status("testing", None, None));
        hub.broadcast(hub.mcps.view());
        tokio::spawn(async move {
            let path = hub.env().await.path;
            let s = match mcp::test(&server, &path).await {
                Ok(n) => status("ok", Some(n), None),
                Err(e) => status("failed", None, Some(e)),
            };
            // Changed or removed meanwhile: that result is stale.
            if hub.mcps.get(&name).as_ref() == Some(&server) {
                hub.mcps.set_status(&name, s);
                hub.broadcast(hub.mcps.view());
            }
        });
    }

    /// Stop what runs in these panels (terminals, agents), keeping chats' files.
    async fn stop_panels(&self, panels: &[String]) {
        for p in panels {
            self.terms.kill(p);
            self.hub.close_panel(p, false).await;
        }
    }

    /// Agents just removed from a chat go on the closed list, to be put back from there.
    fn keep_removed(&self, panel: &str, members: Vec<workspace::Member>) {
        if members.is_empty() {
            return;
        }
        let chat_name = self.hub.chat_name(panel);
        let chat_name = if chat_name.is_empty() { self.state.lock().unwrap().panels.get(panel).map(|p| p.title.clone()).unwrap_or_default() } else { chat_name };
        let at = workspace::now_ms();
        self.state.lock().unwrap().closed.push(model::Closed { id: model::new_id(), at, what: model::ClosedWhat::Agents { panel: panel.to_string(), chat_name, members } });
    }

    /// Closed panels: chats with something in them go to the closed list, empty ones are deleted.
    async fn close_panels(&self, panels: &[String], chats: Vec<model::Closed>) {
        self.stop_panels(panels).await;
        for c in chats {
            let model::ClosedWhat::Chat { panel, .. } = &c.what else { continue };
            if self.hub.chat_is_empty(&panel.id) {
                self.hub.close_panel(&panel.id, true).await;
                homes::drop_empty(panel.cwd.as_deref());
            } else {
                self.state.lock().unwrap().closed.push(c);
            }
        }
    }

    /// A file `panel` may show: what its own chat may use, or, for a viewer panel, what any chat
    /// of the same session may use (a file picked from the computer is granted to the chat).
    fn usable_file(&self, panel: &str, path: &str) -> Option<std::path::PathBuf> {
        let (cwds, chats) = {
            let st = self.state.lock().unwrap();
            let s = st.session_of_panel(panel)?;
            let chats: Vec<String> = s.windows.iter().flat_map(|w| w.panel_ids()).filter(|p| st.panels.get(p).is_some_and(|x| x.kind == model::PanelKind::Workspace)).collect();
            // A Home chat's own folder first; the human may open what it names anywhere at home.
            let own = st.panel_cwd(panel).filter(|c| *c != s.cwd);
            (own.into_iter().chain([s.cwd.clone()]).collect::<Vec<_>>(), chats)
        };
        let chats: Vec<String> = std::iter::once(panel.to_string()).chain(chats).collect();
        cwds.iter().find_map(|cwd| chats.iter().find_map(|p| self.hub.usable_file(p, cwd, path)))
    }

    /// A setup terminal (not part of any session) that runs `cmd` once the UI shows it. Returns
    /// the message telling the UI to show it, and whether it was started now: one that is still
    /// running is shown again, never started twice (a second CLI login wipes the first).
    fn setup_terminal(&self, panel: String, title: String, cmd: String) -> (String, bool) {
        let running = self.terms.infos().get(&panel).is_some_and(|i| i.alive);
        if !running {
            self.terms.kill(&panel);
            self.pending_cmd.lock().unwrap().insert(panel.clone(), cmd);
        }
        (serde_json::json!({ "t": "setup_panel", "panel": panel, "title": title }).to_string(), !running)
    }

    /// Run the CLI's own login for this account in a setup terminal, then watch until it lands.
    async fn account_login(&self, account: &str) -> Result<String, String> {
        let a = self.hub.accounts.get(account).ok_or_else(|| tr!("err.noAccount"))?;
        // A login would be put aside by the token.
        if a.token.is_some() {
            return Err(tr!("token.err.noLogin"));
        }
        let kind_name = if a.kind == AgentKind::Claude { "Claude" } else { "Codex" };
        let title = tr!("acct.loginWindow", kind = kind_name, name = if a.name.is_empty() { tr!("acct.newAccount") } else { a.name.clone() });
        let (reply, started) = self.setup_terminal(format!("setup-login-{}", a.id), title, accounts::login_command(a.kind, &a.id, self.hub.cli_bin(a.kind).await.as_deref()));
        if !started {
            return Ok(reply);
        }
        let hub = self.hub.clone();
        let (id, kind) = (a.id.clone(), a.kind);
        let before = accounts::credentials_mtime(kind, &id);
        tokio::spawn(async move {
            // The human has ten minutes to finish in the browser.
            for _ in 0..200 {
                tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                if accounts::credentials_mtime(kind, &id) == before {
                    continue;
                }
                hub.refresh_accounts(Some(&id)).await;
                if hub.accounts.get(&id).is_some_and(|a| a.logged_in) {
                    if hub.accounts.clear_expired(&id) {
                        hub.emit_accounts();
                    }
                    hub.resolve_relogin(&id);
                    return;
                }
            }
        });
        Ok(reply)
    }

    /// Run a CLI's official installer in a setup terminal; tell the UI when the CLI shows up.
    fn cli_install(&self, kind: AgentKind) -> String {
        let name = if kind == AgentKind::Claude { "Claude Code" } else { "Codex" };
        let (reply, started) = self.setup_terminal(format!("setup-install-{}", if kind == AgentKind::Claude { "claude" } else { "codex" }), tr!("setup.installing", name = name), accounts::install_command(kind).into());
        if started {
            let hub = self.hub.clone();
            tokio::spawn(async move {
                for _ in 0..200 {
                    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                    let env = hub.redetect().await;
                    if (kind == AgentKind::Claude && env.claude.is_some()) || (kind == AgentKind::Codex && env.codex.is_some()) {
                        hub.broadcast(hub.cli_status(false).await);
                        return;
                    }
                }
            });
        }
        reply
    }

    /// Apply one client command. Returns an optional direct reply for the sender.
    /// A library, what can be imported into it, and (for Skills) the Git repos it comes from.
    async fn library_msg(&self, kind: library::Kind) -> Result<serde_json::Value, String> {
        let projects: Vec<String> = self.state.lock().unwrap().sessions.iter().map(|s| s.cwd.clone()).collect();
        let (items, found) = tokio::task::spawn_blocking(move || (library::list(kind), library::scan(kind, &projects))).await.map_err(|e| e.to_string())?;
        let repos = if kind == library::Kind::Skill { serde_json::to_value(repos::load()).unwrap_or_default() } else { serde_json::json!({}) };
        Ok(serde_json::json!({ "t": "library", "kind": kind, "items": items, "found": found, "repos": repos }))
    }

    async fn handle(&self, msg: In) -> Result<Option<String>, String> {
        use In::*;
        let e = |e: model::ModelError| e.to_string();
        let mut changed = true;
        let mut reply = None;
        match msg {
            SessionCreate { name, cwd, kind } => {
                let mut st = self.state.lock().unwrap();
                let before = st.sessions.len();
                let id = st.create_session(name, cwd, kind.unwrap_or(model::PanelKind::Terminal));
                // A new one starts with the MCP servers the last session saved turned on.
                if st.sessions.len() > before {
                    if let Some(s) = st.sessions.iter_mut().find(|s| s.id == id) {
                        s.mcp = self.hub.mcps.last();
                    }
                }
            }
            HomePage { kind } => {
                self.state.lock().unwrap().open_home_page(kind).map_err(e)?;
            }
            HomeChat { text, agents, rid, images } => {
                // Sent before, by the same question: show its chat.
                if let Some(panel) = rid.as_ref().and_then(|r| self.home_asks.lock().unwrap().get(r).cloned()) {
                    if self.state.lock().unwrap().focus_panel(&panel).is_ok() {
                        self.mark_changed();
                        return Ok(Some(serde_json::json!({ "t": "home_chat", "panel": panel }).to_string()));
                    }
                }
                let text = text.trim().to_string();
                // A picture alone is a question too.
                if text.is_empty() && images.is_empty() {
                    return Err(tr!("home.err.empty"));
                }
                let title = if text.is_empty() { tr!("home.picturesTitle") } else { title_from(&text) };
                if agents.is_empty() {
                    return Err(tr!("err.noAgents"));
                }
                let cwd = homes::make(&title)?;
                let (panel, mode) = {
                    let mut st = self.state.lock().unwrap();
                    let panel = st.home_chat(title.clone()).map_err(e)?;
                    st.set_panel_cwd(&panel, cwd.clone());
                    let home = st.home().ok_or("no home")?;
                    (panel, home.defaults.mode.unwrap_or(workspace::PermMode::Ask))
                };
                self.mark_changed();
                // Known by its request id from now on: sent again, it finds this chat.
                if let Some(r) = &rid {
                    self.home_asks.lock().unwrap().insert(r.clone(), panel.clone());
                }
                self.hub.rename_chat(&panel, &title);
                let mut res = Ok(());
                for a in agents {
                    res = self.hub.add_agent(&panel, a.kind, a.alias, a.model, a.account, mode).await;
                    if res.is_err() {
                        break;
                    }
                }
                // Its pictures: saved as a paste in the chat would be, and allowed to it.
                let mut files = vec![];
                for im in &images {
                    match save_image(&im.data, &im.mime) {
                        Ok(path) => files.extend(self.hub.grant(&panel, &cwd, &[path])),
                        Err(err) => {
                            res = Err(err);
                            break;
                        }
                    }
                }
                if res.is_ok() {
                    res = self.hub.send(&panel, text, cwd.clone(), None, None, None, files, vec![], vec![], None, vec![], vec![], &[]).await;
                }
                if let Err(err) = res {
                    // Nothing half made: the chat goes, and its files with it.
                    let _ = self.state.lock().unwrap().close_panel(&panel);
                    self.hub.close_panel(&panel, true).await;
                    homes::drop_empty(Some(&cwd));
                    if let Some(r) = &rid {
                        self.home_asks.lock().unwrap().remove(r);
                    }
                    self.mark_changed();
                    return Err(err);
                }
                reply = Some(serde_json::json!({ "t": "home_chat", "panel": panel }).to_string());
            }
            SessionClose { session } => {
                let removed = self.state.lock().unwrap().close_session(&session, workspace::now_ms()).map_err(e)?;
                self.stop_panels(&removed).await;
            }
            ClosedReopen { id } => {
                // Removed agents: back into their chat, if it is open.
                let agents = self.state.lock().unwrap().closed.iter().find(|c| c.id == id).and_then(|c| match &c.what {
                    model::ClosedWhat::Agents { panel, members, .. } => Some((panel.clone(), members.clone())),
                    _ => None,
                });
                if let Some((panel, members)) = agents {
                    if !self.state.lock().unwrap().panels.contains_key(&panel) {
                        return Err(tr!("closed.err.chatClosed"));
                    }
                    self.hub.restore_agents(&panel, members)?;
                    self.state.lock().unwrap().forget(&id).map_err(e)?;
                } else {
                    let r = self.state.lock().unwrap().reopen(&id).map_err(e)?;
                    if let Some((from, to)) = r.docs_from {
                        docs::move_session(&from, &to);
                    }
                }
            }
            ClosedDelete { id } => {
                let c = self.state.lock().unwrap().forget(&id).map_err(e)?;
                match c.what {
                    model::ClosedWhat::Session { session, panels } => {
                        for p in panels.iter().filter(|p| p.kind == model::PanelKind::Workspace) {
                            self.hub.close_panel(&p.id, true).await;
                        }
                        docs::delete_session(&session.id);
                    }
                    model::ClosedWhat::Chat { panel, .. } => {
                        self.hub.close_panel(&panel.id, true).await;
                        homes::drop_empty(panel.cwd.as_deref());
                    }
                    model::ClosedWhat::Agents { .. } => {}
                }
            }
            SessionRename { session, name } => {
                let old = self.state.lock().unwrap().sessions.iter().find(|s| s.id == session).map(|s| s.name.clone());
                self.state.lock().unwrap().rename_session(&session, name.clone()).map_err(e)?;
                // Its group in Knowledge goes along (its recaps, the projects that tick it).
                if let Some(old) = old.filter(|o| *o != name) {
                    knowledge::rename_group(&old, &name)?;
                    self.hub.broadcast(serde_json::json!({ "t": "knowledge_changed" }));
                }
            }
            SessionGroup { session, group } => self.state.lock().unwrap().set_group(&session, group).map_err(e)?,
            SessionSettings { session, cwd, defaults, mcp, prompt, guides, skills, rules } => {
                let cwd = cwd.trim().to_string();
                if !std::path::Path::new(&cwd).is_dir() {
                    return Err(i18n::tr!("session.err.noFolder", path = cwd));
                }
                let mut st = self.state.lock().unwrap();
                if let Some(other) = st.sessions.iter().find(|s| s.id != session && !s.home && model::same_dir(&s.cwd, &cwd)) {
                    return Err(i18n::tr!("session.err.folderOpen", name = other.name));
                }
                st.set_session_settings(&session, cwd, defaults).map_err(e)?;
                if let Some(s) = st.sessions.iter_mut().find(|s| s.id == session) {
                    if let Some(p) = prompt {
                        s.prompt = p.trim().to_string();
                    }
                    if let Some(g) = guides {
                        s.guides = Some(g);
                    }
                    if let Some(k) = skills {
                        s.skills = k;
                    }
                    if let Some(r) = rules {
                        s.rules = r;
                    }
                }
                if let Some(names) = mcp {
                    let known = self.hub.mcps.names();
                    let names: Vec<String> = names.into_iter().filter(|n| known.contains(n)).collect();
                    self.hub.mcps.set_last(&names);
                    st.sessions.iter_mut().filter(|s| s.id == session).for_each(|s| s.mcp = names.clone());
                }
            }
            AgentInfo { panel, member } => {
                reply = Some(self.hub.agent_info(&panel, &member).ok_or_else(|| i18n::tr!("err.noMember"))?.to_string());
                changed = false;
            }
            GuidesList { session } => {
                let s = self.state.lock().unwrap().sessions.iter().find(|s| s.id == session).cloned().ok_or_else(|| i18n::tr!("err.noSession"))?;
                let found = tokio::task::spawn_blocking(move || {
                    let found = guides::scan(&s.cwd);
                    let picks = s.guides.clone().unwrap_or_else(|| guides::default_picks(&found));
                    (found, picks)
                })
                .await
                .map_err(|e| e.to_string())?;
                reply = Some(serde_json::json!({ "t": "guides", "session": session, "found": found.0, "picks": found.1 }).to_string());
                changed = false;
            }
            ChatLayers { session } => {
                let chats = self.state.lock().unwrap().chats_of(&session);
                let list: Vec<serde_json::Value> = chats.iter().map(|p| self.hub.chat_overrides(p)).collect();
                reply = Some(serde_json::json!({ "t": "chat_layers", "session": session, "chats": list }).to_string());
                changed = false;
            }
            LayerClear { panel, member, field, names } => {
                self.hub.clear_overrides(&panel, member.as_deref(), &field, &names, &Default::default())?;
                changed = false;
            }
            LayerSet { panel, member, field, set } => {
                self.hub.clear_overrides(&panel, member.as_deref(), &field, &[], &set)?;
                changed = false;
            }
            LibraryList { kind } => {
                reply = Some(self.library_msg(kind).await?.to_string());
                changed = false;
            }
            LibraryImport { kind, paths, own } => {
                library::import(kind, &paths, own)?;
                self.hub.broadcast(self.library_msg(kind).await?);
                changed = false;
            }
            LibraryRemove { kind, name } => {
                library::remove(kind, &name)?;
                self.hub.broadcast(self.library_msg(kind).await?);
                changed = false;
            }
            // Each answers `library_repo` (done, or why not) to the one who asked, and the new
            // library to everyone.
            LibraryRepoAdd { url, branch } => {
                let res = repos::add(&url, branch.as_deref()).await;
                self.hub.broadcast(self.library_msg(library::Kind::Skill).await?);
                reply = Some(serde_json::json!({ "t": "library_repo", "did": "add", "repo": res.as_ref().ok(), "error": res.as_ref().err() }).to_string());
                changed = false;
            }
            LibraryRepoCheck => {
                let (moved, errs) = repos::check().await;
                self.hub.broadcast(self.library_msg(library::Kind::Skill).await?);
                let error = (!errs.is_empty()).then(|| errs.join("\n"));
                reply = Some(serde_json::json!({ "t": "library_repo", "did": "check", "moved": moved, "error": error }).to_string());
                changed = false;
            }
            LibraryRepoRemove { repo } => {
                repos::remove(&repo)?;
                self.hub.broadcast(self.library_msg(library::Kind::Skill).await?);
                changed = false;
            }
            LibraryRepoScan { repo } => {
                let r = repo.clone();
                let pieces = tokio::task::spawn_blocking(move || reposcan::scan(&r)).await.map_err(|e| e.to_string())?;
                reply = Some(serde_json::json!({ "t": "library_repo_scan", "repo": repo, "root": repos::dir_of(&repo), "pieces": pieces }).to_string());
                changed = false;
            }
            LibraryRepoApply { repo, picks, index } => {
                // MCP servers into the running list (not unticked: other projects may use them).
                for p in picks.iter().filter(|p| p.on && p.path.contains('#')) {
                    if let Some((name, edit)) = reposcan::mcp_edit(&repo, &p.path) {
                        if !self.hub.mcps.names().contains(&name) {
                            self.hub.mcps.save_server(&name, None, edit)?;
                        }
                    }
                }
                let r = repo.clone();
                let done = tokio::task::spawn_blocking(move || reposcan::apply(&r, &picks, &index)).await.map_err(|e| e.to_string())??;
                self.hub.broadcast(self.library_msg(library::Kind::Skill).await?);
                self.hub.broadcast(self.library_msg(library::Kind::Rule).await?);
                self.hub.broadcast(serde_json::json!({ "t": "knowledge_changed" }));
                let r = repo.clone();
                let pieces = tokio::task::spawn_blocking(move || reposcan::scan(&r)).await.map_err(|e| e.to_string())?;
                reply = Some(serde_json::json!({ "t": "library_repo_scan", "repo": repo, "root": repos::dir_of(&repo), "pieces": pieces, "done": done }).to_string());
                changed = false;
            }
            LibraryRead { kind, name, path } => {
                let text = library::read(kind, name.as_deref(), path.as_deref()).ok_or_else(|| i18n::tr!("err.noFile"))?;
                // One in the library also in parts, for editing it.
                let parts = name.as_deref().and_then(|n| library::parts(kind, n)).map(|(d, p, b)| serde_json::json!({ "description": d, "paths": p, "body": b }));
                reply = Some(serde_json::json!({ "t": "library_text", "kind": kind, "name": name, "path": path, "text": text, "parts": parts }).to_string());
                changed = false;
            }
            LibraryFolder { kind, path } => {
                let p = path.clone();
                let res = tokio::task::spawn_blocking(move || library::scan_folder(kind, &p)).await.map_err(|e| e.to_string())?;
                reply = Some(serde_json::json!({ "t": "library_folder", "kind": kind, "path": path, "found": res.as_ref().ok(), "error": res.as_ref().err() }).to_string());
                changed = false;
            }
            DirList { req, path, hidden, files } => {
                let res = tokio::task::spawn_blocking(move || dirlist::list(&path, hidden, files)).await.map_err(|e| e.to_string())?;
                reply = Some(match res {
                    Ok(l) => serde_json::json!({ "t": "dir_list", "req": req, "home": l.home, "path": l.path, "parent": l.parent, "entries": l.entries }),
                    Err(e) => serde_json::json!({ "t": "dir_list", "req": req, "error": e }),
                }.to_string());
                changed = false;
            }
            LibraryWrite { kind, name, description, body, new } => {
                let res = library::write(kind, name.trim(), &description, &body, new);
                if res.is_ok() {
                    self.hub.broadcast(self.library_msg(kind).await?);
                }
                reply = Some(serde_json::json!({ "t": "library_wrote", "kind": kind, "name": name.trim(), "error": res.err() }).to_string());
                changed = false;
            }
            GuideRead { session, path } => {
                let cwd = self.state.lock().unwrap().sessions.iter().find(|s| s.id == session).map(|s| s.cwd.clone()).ok_or_else(|| i18n::tr!("err.noSession"))?;
                let text = guides::read(&cwd, &path).ok_or_else(|| i18n::tr!("err.noFile"))?;
                reply = Some(serde_json::json!({ "t": "guide", "session": session, "path": path, "text": text }).to_string());
                changed = false;
            }
            WsSettings { panel, settings } => {
                self.state.lock().unwrap().set_panel_title(&panel, settings.name.trim().to_string()).map_err(e)?;
                self.hub.set_chat_settings(&panel, settings);
            }
            SessionSelect { session } => self.state.lock().unwrap().select_session(&session).map_err(e)?,
            WindowCreate { session, kind, from } => {
                let kind = kind.unwrap_or(model::PanelKind::Terminal);
                let mut st = self.state.lock().unwrap();
                if kind.is_home_page() {
                    st.open_home_page(kind).map_err(e)?;
                } else {
                    let w = st.create_window(&session, kind).map_err(e)?;
                    let p = st.sessions.iter().find(|s| s.id == session).and_then(|s| s.windows.iter().find(|x| x.id == w)).map(|x| x.focus.clone());
                    if let Some(p) = p {
                        if let Some(chat) = from {
                            st.mark_from(&p, &chat);
                        }
                        if let Err(err) = own_folder(&mut st, &p) {
                            let _ = st.close_panel(&p);
                            return Err(err);
                        }
                    }
                }
            }
            WindowSelect { session, window } => self.state.lock().unwrap().select_window(&session, &window).map_err(e)?,
            WindowRename { session, window, name } => {
                self.state.lock().unwrap().rename_window(&session, &window, name).map_err(e)?
            }
            WindowClose { session, window } => {
                let (removed, chats) = {
                    let mut st = self.state.lock().unwrap();
                    let ids = st.sessions.iter().find(|s| s.id == session).and_then(|s| s.windows.iter().find(|w| w.id == window)).map(|w| w.panel_ids()).unwrap_or_default();
                    let chats = st.closing_chats(&ids, workspace::now_ms());
                    (st.close_window(&session, &window).map_err(e)?, chats)
                };
                self.close_panels(&removed, chats).await;
            }
            PanelSplit { panel, dir, kind } => {
                let mut st = self.state.lock().unwrap();
                let p = st.split_panel(&panel, dir, kind.unwrap_or(model::PanelKind::Terminal)).map_err(e)?;
                if let Err(err) = own_folder(&mut st, &p) {
                    let _ = st.close_panel(&p);
                    return Err(err);
                }
            }
            PanelClose { panel } => {
                let (removed, chats) = {
                    let mut st = self.state.lock().unwrap();
                    let chats = st.closing_chats(std::slice::from_ref(&panel), workspace::now_ms());
                    (st.close_panel(&panel).map_err(e)?, chats)
                };
                self.close_panels(&removed, chats).await;
            }
            PanelMove { panel, target, side } => self.state.lock().unwrap().move_panel(&panel, &target, side).map_err(e)?,
            SessionMove { session, to } => self.state.lock().unwrap().move_session(&session, to).map_err(e)?,
            WindowMove { session, window, to } => self.state.lock().unwrap().move_window(&session, &window, to).map_err(e)?,
            PanelOrder { window, panels } => self.state.lock().unwrap().order_panels(&window, &panels).map_err(e)?,
            WsMoveAgent { panel, member, to } => {
                self.hub.move_agent(&panel, &member, to);
                changed = false;
            }
            PanelToWindow { panel, window } => {
                let mut st = self.state.lock().unwrap();
                // Out of a split into a window of its own: a window, never a chat's sub-window (those
                // are opened out of a chat).
                if window.is_none() {
                    st.detach(&panel);
                }
                st.panel_to_window(&panel, window.as_deref()).map_err(e)?;
            }
            PanelDetach { panel } => self.state.lock().unwrap().detach(&panel),
            PanelFocus { panel } => self.state.lock().unwrap().focus_panel(&panel).map_err(e)?,
            PanelRename { panel, name } => {
                let chat = {
                    let mut st = self.state.lock().unwrap();
                    st.set_panel_title(&panel, name.trim().to_string()).map_err(e)?;
                    st.panels.get(&panel).is_some_and(|p| p.kind == model::PanelKind::Workspace)
                };
                // A chat's name is in its settings too; keep them the same, or saving the settings puts the old one back.
                if chat {
                    self.hub.rename_chat(&panel, name.trim());
                }
            }
            PanelKind { panel, kind } => {
                {
                    let mut st = self.state.lock().unwrap();
                    let was = st.panels.get(&panel).map(|p| p.kind);
                    st.set_panel_kind(&panel, kind).map_err(e)?;
                    if let Some(was) = was.filter(|w| *w != kind) {
                        if let Err(err) = own_folder(&mut st, &panel) {
                            let _ = st.set_panel_kind(&panel, was);
                            return Err(err);
                        }
                    }
                }
                if kind != model::PanelKind::Terminal {
                    self.terms.kill(&panel);
                }
                if kind != model::PanelKind::Workspace {
                    self.hub.close_panel(&panel, false).await;
                }
            }
            PanelUrl { panel, url } => self.state.lock().unwrap().set_panel_url(&panel, url).map_err(e)?,
            LayoutResize { window, split, sizes } => self.state.lock().unwrap().resize(&window, &split, &sizes).map_err(e)?,
            TermAttach { panel, cols, rows } | TermRestart { panel, cols, rows } => {
                let cwd = if panel.starts_with("setup-") {
                    dirs::home_dir().unwrap_or_default().to_string_lossy().to_string()
                } else {
                    let st = self.state.lock().unwrap();
                    if let Some(own) = st.panels.get(&panel).and_then(|p| p.cwd.as_deref()) {
                        homes::there(own)?;
                    }
                    st.panel_cwd(&panel).ok_or("panel not found")?
                };
                let back = self.terms.ensure(&panel, &cwd, cols.max(2), rows.max(2)).map_err(|e| e.to_string())?;
                if let Some(cmd) = self.pending_cmd.lock().unwrap().remove(&panel) {
                    self.terms.write(&panel, format!("{cmd}\r").as_bytes());
                }
                reply = Some(serde_json::to_string(&Out::Replay { panel: &panel, data: B64.encode(back) }).unwrap());
                changed = false;
            }
            TermInput { panel, data } => {
                self.terms.write(&panel, data.as_bytes());
                changed = false;
            }
            TermResize { panel, cols, rows } => {
                self.terms.resize(&panel, cols.max(2), rows.max(2));
                changed = false;
            }
            WsAttach { panel } => {
                // Documents from before the 產出 list existed.
                let docs: Vec<model::Doc> = self.state.lock().unwrap().session_of_panel(&panel).map(|s| s.docs.iter().filter(|d| d.chat == panel).cloned().collect()).unwrap_or_default();
                self.hub.adopt_docs(&panel, &docs);
                reply = Some(self.hub.snapshot(&panel).to_string());
                self.hub.recap_resend(&panel);
                changed = false;
            }
            WsMessages { panel, before, from, around, limit } => {
                reply = Some(self.hub.messages_slice(&panel, before, from, around.as_deref(), limit.unwrap_or(300)).to_string());
                changed = false;
            }
            WsFind { panel, query, who, tools } => {
                let hub = self.hub.clone();
                reply = Some(tokio::task::spawn_blocking(move || hub.find(&panel, &query, who, tools).to_string()).await.map_err(|e| e.to_string())?);
                changed = false;
            }
            WsTranslate { panel, msg, quote } => {
                self.hub.translate(&panel, &msg, &quote)?;
                changed = false;
            }
            WsTranslateSentences { panel, msg, to, sentences } => {
                self.hub.translate_sentences(&panel, &msg, &to, sentences)?;
                changed = false;
            }
            WsUntranslate { panel, msg, quote } => {
                self.hub.untranslate(&panel, &msg, &quote);
                changed = false;
            }
            ThreadOpen { panel, msg, quote, text } => {
                let cwd = self.state.lock().unwrap().panel_cwd(&panel).ok_or("panel not found")?;
                let id = self.hub.thread_open(&panel, &msg, &quote, &text, cwd).await?;
                reply = Some(serde_json::json!({ "t": "thread_opened", "panel": panel, "thread": id }).to_string());
                changed = false;
            }
            ThreadSend { panel, thread, text } => {
                let cwd = self.state.lock().unwrap().panel_cwd(&panel).ok_or("panel not found")?;
                self.hub.thread_send(&panel, &thread, &text, cwd).await?;
                changed = false;
            }
            ThreadRewind { panel, thread, at, text } => {
                let cwd = self.state.lock().unwrap().panel_cwd(&panel).ok_or("panel not found")?;
                self.hub.thread_rewind(&panel, &thread, at, &text, cwd).await?;
                changed = false;
            }
            OutputRemove { panel, id } => {
                self.hub.output_remove(&panel, &id)?;
                changed = false;
            }
            ThreadBring { panel, thread } => {
                let cwd = self.state.lock().unwrap().panel_cwd(&panel).ok_or("panel not found")?;
                self.hub.thread_bring(&panel, &thread, cwd).await?;
                changed = false;
            }
            WsRoster => {
                let panels: Vec<String> = {
                    let st = self.state.lock().unwrap();
                    st.panels.values().filter(|p| p.kind == model::PanelKind::Workspace).map(|p| p.id.clone()).collect()
                };
                reply = Some(self.hub.roster(&panels).to_string());
                changed = false;
            }
            UsageReport { days, session, tz } => {
                // Every chat, the closed ones too: what they used stays used.
                let list = self.every_chat();
                let hub = self.hub.clone();
                let report = tokio::task::spawn_blocking(move || {
                    let chats: Vec<usage::Chat> = list
                        .into_iter()
                        .map(|(panel, title, place, session, open)| {
                            let kept = if open { hub.chat_data(&panel) } else { usage::Kept::of(&workspace::Workspace::load(&panel)) };
                            usage::Chat { panel, title, place, session, open, kept: kept.whole() }
                        })
                        .collect();
                    usage::report(&chats, workspace::now_ms(), days, tz, session.as_deref())
                })
                .await
                .map_err(|e| e.to_string())?;
                reply = Some(report.to_string());
                changed = false;
            }
            Tasks { have } => {
                let panels: Vec<String> = self.every_chat().into_iter().filter(|c| c.4).map(|c| c.0).collect();
                let hub = self.hub.clone();
                let report = tokio::task::spawn_blocking(move || tasks::report(&panels, &have, |p, f| hub.peek(p, f))).await.map_err(|e| e.to_string())?;
                reply = Some(report.to_string());
                changed = false;
            }
            MatterClose { panel, key, over } => {
                self.hub.close_matter(&panel, &key, over);
                changed = false;
            }
            TaskTurn { panel, from, msg, recap, have } => {
                let project = self.state.lock().unwrap().session_of_panel(&panel).map(|s| s.id.clone()).ok_or("panel not found")?;
                let hub = self.hub.clone();
                let turn = tokio::task::spawn_blocking(move || {
                    let mut found = serde_json::json!({});
                    if let Some(id) = recap {
                        found = recaps::messages(&project, id).map_or(found, |all| tasks::one(&all, &from, &msg, 0));
                    } else {
                        let mut look = |ws: &workspace::Workspace| found = tasks::one(&ws.messages, &from, &msg, ws.members.iter().find(|m| m.id == from).map_or(0, |m| m.busy_at));
                        if !hub.peek(&panel, &mut look) {
                            look(&workspace::Workspace::load(&panel));
                        }
                    }
                    tasks::detail(found, &panel, &from, &msg, &have)
                })
                .await
                .map_err(|e| e.to_string())?;
                reply = Some(turn.to_string());
                changed = false;
            }
            StatsReport { days, session, tz, runs } => {
                let places: HashMap<String, stats::Place> = self.every_chat().into_iter().map(|(panel, title, place, session, _)| (panel, stats::Place { session, place, title })).collect();
                let names: HashMap<String, String> = knowledge::items().into_iter().map(|i| (i.id, i.name)).chain(knowledge::recap_projects().into_iter().flat_map(|p| recaps::index(&p).into_iter().map(move |r| (knowledge::recap_id(&p, r.id), if r.draft.title.is_empty() { format!("#{}–#{}", r.from, r.to) } else { r.draft.title.clone() })))).collect();
                let now = workspace::now_ms();
                let report = tokio::task::spawn_blocking(move || stats::report(&stats::since(now.saturating_sub(days * 86_400_000)), &places, &names, now, days, tz, session.as_deref(), &runs)).await.map_err(|e| e.to_string())?;
                reply = Some(report.to_string());
                changed = false;
            }
            GitReport { days, tz } => {
                let (projects, in_use) = self.git_projects();
                let now = workspace::now_ms();
                let report = tokio::task::spawn_blocking(move || gitstats::report(&projects, &in_use, now, days, tz)).await.map_err(|e| e.to_string())?;
                reply = Some(report.to_string());
                changed = false;
            }
            WorktreeRelease { repo, path } => {
                let (_, in_use) = self.git_projects();
                let p = path.clone();
                let branch = tokio::task::spawn_blocking(move || gitstats::release(&repo, &p, &in_use)).await.map_err(|e| e.to_string())??;
                reply = Some(serde_json::json!({ "t": "worktree_released", "path": path, "branch": branch }).to_string());
                changed = false;
            }
            WorktreeCleanBuild { repo, path } => {
                let (_, in_use) = self.git_projects();
                let p = path.clone();
                let freed = tokio::task::spawn_blocking(move || gitstats::clean_build(&repo, &p, &in_use)).await.map_err(|e| e.to_string())??;
                reply = Some(serde_json::json!({ "t": "worktree_cleaned", "path": path, "freed": freed }).to_string());
                changed = false;
            }
            WorktreePrune { repo } => {
                gitstats::prune(&repo)?;
                changed = false;
            }
            WorktreeLock { repo, path, on } => {
                gitstats::lock(&repo, &path, on)?;
                changed = false;
            }
            StatsView { kind, name } => {
                stats::record(stats::Event { at: workspace::now_ms(), who: "you".into(), kind, name, act: "view".into(), ok: Some(true), ..Default::default() });
                changed = false;
            }
            RecentChats => {
                let panels: Vec<String> = {
                    let st = self.state.lock().unwrap();
                    st.sessions.iter().flat_map(|s| st.chats_of(&s.id)).collect()
                };
                reply = Some(serde_json::json!({ "t": "recent_chats", "chats": self.hub.recent(&panels, 3), "spells": self.hub.spell_uses(&panels) }).to_string());
                changed = false;
            }
            DocOpen { panel, doc } => {
                self.state.lock().unwrap().open_doc(&panel, &doc, true).map_err(e)?;
            }
            DocOpenWindow { panel, doc } => {
                self.state.lock().unwrap().open_doc_window(&panel, &doc).map_err(e)?;
            }
            SettingsOpenWindow { panel } => {
                self.state.lock().unwrap().open_settings_window(&panel).map_err(e)?;
            }
            ArtifactOpen { panel, artifact } => {
                let a = self.hub.artifact(&panel, &artifact).ok_or_else(|| tr!("err.noOutput"))?;
                let mut st = self.state.lock().unwrap();
                match a.kind {
                    workspace::ArtifactKind::Doc | workspace::ArtifactKind::Diagram => {
                        st.open_doc(&panel, &a.target, true).map_err(e)?;
                    }
                    workspace::ArtifactKind::File => {
                        drop(st);
                        self.usable_file(&panel, &a.target).ok_or_else(|| i18n::t("file.err.outside"))?;
                        self.state.lock().unwrap().open_file(&panel, &a.target, true).map_err(e)?;
                    }
                    workspace::ArtifactKind::Page => {
                        let (p, _) = st.agent_browser(&panel, &a.by).map_err(e)?;
                        st.set_panel_url(&p, a.target).map_err(e)?;
                        st.focus_panel(&p).map_err(e)?;
                    }
                }
            }
            DocAction { session, doc, action, data } => {
                self.doc_action(&session, &doc, &action, &data).await?;
                changed = false;
            }
            BrowserHost | ModelsList { .. } | FileThumb { .. } | FileTicket { .. } => changed = false, // handled per connection in `client`
            BrowseResult { id, ok, result, error } => {
                let r = if ok { Ok(result.unwrap_or_default()) } else { Err(error.unwrap_or_else(|| "browser error".into())) };
                self.browser.resolve(id, r);
                changed = false;
            }
            DocGet { session, doc } => {
                reply = Some(serde_json::to_string(&Out::Doc { session: &session, doc: &doc, html: docs::read(&session, &doc) }).unwrap());
                changed = false;
            }
            DaemonInfo => {
                reply = Some(
                    serde_json::json!({
                        "t": "daemon_info",
                        "version": env!("CARGO_PKG_VERSION"),
                        "protocol": PROTOCOL,
                        "pid": std::process::id(),
                        "home": home(),
                        "exe": std::env::current_exe().ok(),
                        "started": self.started,
                    })
                    .to_string(),
                );
                changed = false;
            }
            DaemonRestart => {
                #[cfg(unix)]
                unsafe {
                    libc::kill(std::process::id() as i32, libc::SIGTERM);
                }
                changed = false;
            }
            AccountsRefresh => {
                // Opening the panel twice in a row must not hammer the providers.
                let due = {
                    let mut last = self.usage_polled.lock().unwrap();
                    let due = last.is_none_or(|t| t.elapsed() > std::time::Duration::from_secs(30));
                    if due {
                        *last = Some(std::time::Instant::now());
                    }
                    due
                };
                if due {
                    let hub = self.hub.clone();
                    tokio::spawn(async move { hub.poll_usage().await });
                } else {
                    // Read under 30 seconds ago: those numbers are the answer, and ↻ stops turning.
                    self.hub.emit_accounts();
                }
                changed = false;
            }
            AccountsList => {
                reply = Some(serde_json::json!({ "t": "accounts", "accounts": self.hub.accounts.list() }).to_string());
                changed = false;
            }
            AccountCreate { kind, name } => {
                let a = self.hub.accounts.create(kind, &name)?;
                self.hub.emit_accounts();
                reply = Some(self.account_login(&a.id).await?);
                changed = false;
            }
            AccountLogin { account } => {
                reply = Some(self.account_login(&account).await?);
                changed = false;
            }
            AccountAdopt { kind } => {
                let a = self.hub.accounts.adopt(kind);
                self.hub.refresh_accounts(Some(&a.id)).await;
                self.hub.emit_accounts();
                changed = false;
            }
            LoginsDetect => {
                reply = Some(self.hub.detect_logins().await.to_string());
                changed = false;
            }
            McpList => {
                reply = Some(self.hub.mcps.view().to_string());
                // First look since the daemon started: see whether they connect.
                for name in self.hub.mcps.untested() {
                    self.mcp_test(name);
                }
                changed = false;
            }
            McpSave { name, old, server } => {
                let name = name.trim().to_string();
                self.hub.mcps.save_server(&name, old.as_deref(), server)?;
                if let Some(o) = old.filter(|o| *o != name) {
                    self.state.lock().unwrap().sessions.iter_mut().flat_map(|s| s.mcp.iter_mut()).filter(|n| **n == o).for_each(|n| *n = name.clone());
                }
                self.mcp_test(name);
            }
            McpRemove { name } => {
                self.hub.mcps.remove(&name);
                self.state.lock().unwrap().sessions.iter_mut().for_each(|s| s.mcp.retain(|n| *n != name));
                self.hub.broadcast(self.hub.mcps.view());
            }
            McpImport { picks } => {
                for name in self.hub.mcps.import(&picks) {
                    self.mcp_test(name);
                }
                changed = false;
            }
            McpTest { name } => {
                self.mcp_test(name);
                changed = false;
            }
            CliStatus { fresh } => {
                reply = Some(self.hub.cli_status(fresh).await.to_string());
                changed = false;
            }
            CliInstall { kind } => {
                reply = Some(self.cli_install(kind));
                changed = false;
            }
            SetupClose { panel } => {
                if panel.starts_with("setup-") {
                    self.terms.kill(&panel);
                    self.pending_cmd.lock().unwrap().remove(&panel);
                }
                changed = false;
            }
            ServerSave { account, name, url, key } => {
                let a = self.hub.accounts.save_server(account.as_deref(), &name, &url)?;
                match key.as_deref() {
                    Some("") => servers::key_del(&a.id),
                    Some(k) => servers::key_set(&a.id, k.trim())?,
                    None => {}
                }
                self.hub.emit_accounts();
                self.hub.refresh_accounts(Some(&a.id)).await;
                reply = Some(serde_json::json!({ "t": "server_saved", "account": a.id }).to_string());
                changed = false;
            }
            ServerTest { url, key, account, rid } => {
                let key = key.filter(|k| !k.is_empty()).or_else(|| account.as_deref().and_then(servers::key_get));
                let r = match servers::normalize(&url) {
                    Ok(u) => servers::models(&u, key.as_deref()).await,
                    Err(e) => Err(e),
                };
                reply = Some(match r {
                    Ok(m) => serde_json::json!({ "t": "server_test", "rid": rid, "ok": true, "models": m }),
                    Err(e) => serde_json::json!({ "t": "server_test", "rid": rid, "ok": false, "error": e }),
                }.to_string());
                changed = false;
            }
            ServerModels { account } => {
                let a = self.hub.accounts.get(&account).filter(|a| a.url.is_some()).ok_or_else(|| tr!("err.noAccount"))?;
                let r = servers::models(a.url.as_deref().unwrap_or_default(), servers::key_get(&account).as_deref()).await;
                if self.hub.accounts.server_seen(&account, &r) {
                    self.hub.emit_accounts();
                }
                reply = Some(match r {
                    Ok(m) => serde_json::json!({ "t": "server_models", "account": account, "ok": true, "models": m }),
                    Err(e) => serde_json::json!({ "t": "server_models", "account": account, "ok": false, "error": e }),
                }.to_string());
                changed = false;
            }
            // Tested where the socket is read (serve_ws), so that it goes on meanwhile.
            ClaudeTokenTest { .. } => changed = false,
            ClaudeTokenSave { token, account, name, rid } => {
                let r = tokio::task::block_in_place(|| self.hub.token_save(&token, account.as_deref(), &name));
                reply = Some(serde_json::json!({ "t": "claude_token", "rid": rid, "saved": r.is_ok(), "file": r.as_ref().is_ok_and(|system| !system), "error": r.err() }).to_string());
                changed = false;
            }
            AccountRename { account, name } => {
                self.hub.accounts.rename(&account, &name)?;
                self.hub.emit_accounts();
                changed = false;
            }
            AccountRemove { account } => {
                let chats: Vec<String> = {
                    let st = self.state.lock().unwrap();
                    st.panels.values().filter(|p| p.kind == model::PanelKind::Workspace).map(|p| p.id.clone()).collect()
                };
                if let Some(who) = self.hub.account_in_use(&account, &chats) {
                    return Err(tr!("acct.err.inUse", who = who));
                }
                self.hub.accounts.remove(&account)?;
                self.hub.emit_accounts();
                changed = false;
            }
            WsAddAgent { panel, kind, alias, model, account, mode } => {
                self.hub.add_agent(&panel, kind, alias, model, account, mode).await?;
                changed = false;
            }
            WsCompact { panel, member } => {
                let cwd = self.state.lock().unwrap().panel_cwd(&panel).ok_or("panel not found")?;
                self.hub.compact(&panel, &member, cwd).await?;
                changed = false;
            }
            RecapClear { panel, upto, summarize, compact } => {
                let (project, label, cwd) = {
                    let st = self.state.lock().unwrap();
                    let s = st.session_of_panel(&panel).ok_or("panel not found")?;
                    let label = s.windows.iter().find(|w| w.panel_ids().iter().any(|p| *p == panel)).map(|w| w.name.clone()).unwrap_or_default();
                    (s.id.clone(), label, st.panel_cwd(&panel).unwrap_or_default())
                };
                self.hub.recap_clear(&panel, &project, &label, upto, summarize, compact, cwd).await?;
                changed = false;
            }
            RecapSummarizeAll { panel } => {
                let cwd = self.state.lock().unwrap().panel_cwd(&panel).unwrap_or_default();
                self.hub.recap_summarize_all(&panel, cwd)?;
                changed = false;
            }
            RecapSummarize { panel, id, writer } => {
                let cwd = self.state.lock().unwrap().panel_cwd(&panel).unwrap_or_default();
                self.hub.recap_summarize(&panel, id, writer, cwd)?;
                changed = false;
            }
            RecapSave { panel, id, draft } => {
                self.hub.recap_save(&panel, id, draft)?;
                // The chat's decisions in force follow its recaps.
                if let Some(project) = self.state.lock().unwrap().session_of_panel(&panel).map(|s| s.id.clone()) {
                    self.hub.decisions_kick(&project, &panel, false);
                }
                changed = false;
            }
            RecapHide { panel, id, hidden } => {
                self.hub.recap_hide(&panel, id, hidden)?;
                changed = false;
            }
            RecapDelete { panel, id } => {
                self.hub.recap_delete(&panel, id)?;
                // The chat's decisions in force follow its recaps.
                if let Some(project) = self.state.lock().unwrap().session_of_panel(&panel).map(|s| s.id.clone()) {
                    self.hub.decisions_kick(&project, &panel, false);
                }
                changed = false;
            }
            RecapRestore { panel, id } => {
                self.hub.recap_restore(&panel, id)?;
                // The chat's decisions in force follow its recaps.
                if let Some(project) = self.state.lock().unwrap().session_of_panel(&panel).map(|s| s.id.clone()) {
                    self.hub.decisions_kick(&project, &panel, false);
                }
                changed = false;
            }
            RecapCancel { panel } => {
                self.hub.recap_cancel(&panel);
                changed = false;
            }
            DoubtMark { panel, msg, quote, note } => {
                self.hub.doubt_mark(&panel, &msg, &quote, &note, None)?;
                changed = false;
            }
            DoubtClear { panel, msg } => {
                self.hub.doubt_clear(&panel, &msg);
                changed = false;
            }
            MsgRate { panel, msg, up, note } => {
                let cwd = self.state.lock().unwrap().panel_cwd(&panel).ok_or("panel not found")?;
                self.hub.rate(&panel, &msg, up, note, cwd).await?;
                changed = false;
            }
            StepWrong { panel, msg, step } => {
                let cwd = self.state.lock().unwrap().panel_cwd(&panel).ok_or("panel not found")?;
                self.hub.step_wrong(&panel, &msg, step, cwd).await?;
                changed = false;
            }
            MsgRedo { panel, msg } => {
                let cwd = self.state.lock().unwrap().panel_cwd(&panel).ok_or("panel not found")?;
                self.hub.redo(&panel, &msg, cwd).await?;
                changed = false;
            }
            Decisions { project, chat } => {
                reply = Some(self.hub.decisions_view(&project, &chat).to_string());
                changed = false;
            }
            DecisionsSort { project, chat } => {
                self.hub.decisions_kick(&project, &chat, true);
                changed = false;
            }
            DecisionsOffer { project, chat, id, take } => {
                self.hub.decisions_offer(&project, &chat, &id, take)?;
                changed = false;
            }
            DecisionsProposal { project, chat, ids } => {
                self.hub.decisions_proposal(&project, &chat, &ids)?;
                changed = false;
            }
            DecisionsUndo { project, chat, batch } => {
                self.hub.decisions_undo(&project, &chat, &batch)?;
                changed = false;
            }
            DecisionsSet { project, chat, id, status, by } => {
                self.hub.decisions_set(&project, &chat, &id, status.as_deref(), by)?;
                changed = false;
            }
            RecapIndex { panel } => {
                let project = self.state.lock().unwrap().session_of_panel(&panel).map(|s| s.id.clone()).ok_or("panel not found")?;
                reply = Some(serde_json::json!({ "t": "recap_index", "panel": panel, "recaps": recaps::index(&project) }).to_string());
                changed = false;
            }
            RecapMessages { panel, id } => {
                let project = self.state.lock().unwrap().session_of_panel(&panel).map(|s| s.id.clone()).ok_or("panel not found")?;
                let messages = recaps::messages(&project, id)?;
                reply = Some(serde_json::json!({ "t": "recap_messages", "panel": panel, "id": id, "messages": &*messages }).to_string());
                changed = false;
            }
            RecapFind { panel, msg } => {
                let project = self.state.lock().unwrap().session_of_panel(&panel).map(|s| s.id.clone()).ok_or("panel not found")?;
                let at = recaps::index(&project).iter().rev().find_map(|r| recaps::messages(&project, r.id).ok()?.iter().find(|m| m.id == msg).map(|m| (r.id, m.seq)));
                reply = Some(match at {
                    Some((id, seq)) => serde_json::json!({ "t": "recap_found", "panel": panel, "msg": msg, "id": id, "seq": seq }),
                    None => serde_json::json!({ "t": "recap_found", "panel": panel, "msg": msg, "id": null }),
                }.to_string());
                changed = false;
            }
            KnowledgeList => {
                reply = Some(self.knowledge_list().to_string());
                changed = false;
            }
            Canvas { panel, request, save, ticket, error } => {
                let data = self.cwd_of(&panel).and_then(|_| match ticket {
                    Some(id) => canvas::finish(&panel, &id, save, error),
                    None => canvas::request(&panel, save),
                })
                    .unwrap_or_else(|error| serde_json::json!({ "error": error }));
                reply = Some(serde_json::json!({ "t": "canvas", "request": request, "data": data }).to_string());
                changed = false;
            }
            MemoryList { project } => {
                memory::link_old_lessons(&project);
                let events = memory::events(&project);
                let events = &events[events.len().saturating_sub(MEMORY_EVENTS_SHOWN)..];
                let terms = memory::terms(&project);
                reply = Some(serde_json::json!({ "t": "memory", "project": project, "lessons": memory::lessons(&project), "events": events, "terms": terms }).to_string());
                changed = false;
            }
            MemoryStats { project } => {
                let names = self.project_names();
                let chats: std::collections::HashMap<String, (String, bool)> = self.every_chat().into_iter().map(|(p, title, _, _, open)| (p, (title, open))).collect();
                let mut mistakes = Vec::new();
                let mut lessons = Vec::new();
                for (p, pname) in names.iter().filter(|(p, _)| project.as_ref().is_none_or(|x| x == *p)) {
                    // Lessons from before events were kept for them count too (else a project
                    // whose memory page was never opened since showed no mistakes at all).
                    memory::link_old_lessons(p);
                    for l in memory::lessons(p).into_iter().filter(|l| !l.is_note()) {
                        lessons.push(serde_json::json!({ "project": p, "id": l.id, "label": l.label(), "at": l.at, "when": l.when, "off": !l.off.is_empty(), "group": l.group, "category": l.category }));
                    }
                    for e in memory::events(p).into_iter().filter(|e| memory::is_mistake(&e.kind)) {
                        let (title, open) = chats.get(&e.chat).cloned().unwrap_or_default();
                        mistakes.push(serde_json::json!({
                            "project": p, "project_name": pname, "id": e.id, "at": e.at, "chat": e.chat, "chat_title": title, "chat_open": open,
                            "alias": e.alias, "kind": e.kind, "text": e.text.chars().take(160).collect::<String>(), "model": e.model, "lesson": e.lesson,
                            "group": e.group, "category": e.category, "msgs": e.msgs,
                        }));
                    }
                }
                reply = Some(serde_json::json!({ "t": "memory_stats", "project": project, "mistakes": mistakes, "lessons": lessons }).to_string());
                changed = false;
            }
            LessonSet { project, id, off, delete } => {
                memory::with_lessons(&project, |all| {
                    let Some(l) = memory::find(all, &id) else { return Err(format!("no lesson {id}")) };
                    if delete {
                        let id = l.id.clone();
                        all.retain(|x| x.id != id);
                    } else if let Some(off) = off {
                        l.off = off.trim().to_string();
                        l.updated = workspace::now_ms();
                    }
                    Ok(())
                })?;
                self.hub.broadcast(serde_json::json!({ "t": "memory_changed", "project": project }));
                changed = false;
            }
            MemoryTidy { project } => {
                let chat = self.state.lock().unwrap().chats_of(&project).into_iter().next().ok_or_else(|| i18n::tr!("memory.tidy.noChat"))?;
                let hub = self.hub.clone();
                tokio::spawn(async move { hub.memory_tidy(&project, &chat).await });
                changed = false;
            }
            KnowledgeSave { item, secrets } => {
                let item = knowledge::save(item, &knowledge::Meta::human(), &secrets)?;
                reply = Some(serde_json::json!({ "t": "knowledge_saved", "item": item }).to_string());
                self.hub.broadcast(serde_json::json!({ "t": "knowledge_changed" }));
                changed = false;
            }
            KnowledgeMove { ids, group } => {
                knowledge::move_to(&ids, &group)?;
                self.knowledge_recaps_changed(&ids);
                changed = false;
            }
            KnowledgeArchive { ids, archived } => {
                knowledge::archive(&ids, archived)?;
                self.knowledge_recaps_changed(&ids);
                changed = false;
            }
            KnowledgeRestore { ids } => {
                knowledge::restore(&ids, &knowledge::Meta::human())?;
                self.hub.broadcast(serde_json::json!({ "t": "knowledge_changed" }));
                changed = false;
            }
            KnowledgePurge { ids } => {
                // Only from the trash.
                let ids: Vec<String> = knowledge::items().into_iter().filter(|x| x.deleted != 0 && ids.contains(&x.id)).map(|x| x.id).collect();
                knowledge::remove(&ids, &knowledge::Meta::human())?;
                self.hub.broadcast(serde_json::json!({ "t": "knowledge_changed" }));
                changed = false;
            }
            KnowledgeSecret { id, key } => {
                let value = knowledge::secret_get(&id, &key);
                reply = Some(serde_json::json!({ "t": "knowledge_secret", "id": id, "key": key, "value": value }).to_string());
                changed = false;
            }
            KnowledgeRules { rules } => {
                knowledge::set_rules(&rules)?;
                self.hub.broadcast(serde_json::json!({ "t": "knowledge_changed" }));
                changed = false;
            }
            KnowledgeDecide { panel, msg, approve, item, secrets } => {
                self.knowledge_decide(&panel, &msg, approve, item, &secrets)?;
                changed = false;
            }
            KnowledgeDelete { ids } => {
                knowledge::trash(&ids, &knowledge::Meta::human())?;
                for (project, id) in ids.iter().filter_map(|i| knowledge::parse_recap_id(i)) {
                    // Through its chat when it has one, so the chat marks it deleted too.
                    let chat = recaps::index(&project).into_iter().find(|r| r.id == id).map(|r| r.chat);
                    if chat.is_none_or(|c| self.hub.recap_delete(&c, id).is_err()) {
                        recaps::remove(&project, id)?;
                    }
                }
                self.hub.broadcast(serde_json::json!({ "t": "knowledge_changed" }));
                changed = false;
            }
            KnowledgeVerify { id } => {
                knowledge::verify(&id)?;
                self.hub.broadcast(serde_json::json!({ "t": "knowledge_changed" }));
                changed = false;
            }
            KnowledgeScope { project, groups } => {
                knowledge::set_scope(&project, groups)?;
                self.hub.broadcast(serde_json::json!({ "t": "knowledge_changed" }));
                changed = false;
            }
            KnowledgeRefs { panel, add, remove } => {
                for r in &add {
                    self.know_stat(&panel, "you", "", &r.id, "ref", 0);
                }
                knowledge::set_refs(&panel, add, &remove)?;
                self.hub.broadcast(serde_json::json!({ "t": "knowledge_changed" }));
                changed = false;
            }
            KnowledgeHistory { id } => {
                reply = Some(serde_json::json!({ "t": "knowledge_history", "id": id, "versions": knowledge::history(&id) }).to_string());
                changed = false;
            }
            KnowledgeRecapMessages { panel, project, id } => {
                let messages = recaps::messages(&project, id)?;
                reply = Some(serde_json::json!({ "t": "recap_messages", "panel": panel, "id": id, "messages": &*messages }).to_string());
                changed = false;
            }
            SetLang { lang } => {
                i18n::set_lang(lang.as_deref());
                self.state.lock().unwrap().lang = lang;
            }
            SetWorkerModel { kind, model } => {
                let model = model.map(|m| m.trim_start_matches("codex:").to_string()).filter(|m| agents::recap::writer_model_ok(m));
                let mut st = self.state.lock().unwrap();
                match kind {
                    AgentKind::Claude => st.worker_claude_model = model,
                    AgentKind::Codex => st.worker_codex_model = model,
                    AgentKind::Acp => {}
                }
                agents::plans::set_worker_models(st.worker_claude_model.as_deref(), st.worker_codex_model.as_deref());
            }
            SetRecapModel { model } => {
                let model = model.filter(|m| agents::recap::writer_model_ok(m));
                agents::recap::set_writer_model(model.as_deref());
                self.state.lock().unwrap().recap_model = model;
            }
            SetSpells { spells } => {
                self.state.lock().unwrap().spells = Some(model::Spell::clean(spells));
            }
            SetTheme { theme } => {
                // A theme's id or a family ("fam:<id>"), as the UI names them (themes.ts).
                self.state.lock().unwrap().theme = theme.filter(|t| !t.is_empty() && t.len() <= 40 && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == ':'));
            }
            SetToolsOff { off } => {
                let off = agenttools::clean(off);
                agenttools::set_off(&off);
                self.state.lock().unwrap().tools_off = off;
            }
            WsSetMode { panel, member, mode } => {
                self.hub.set_mode(&panel, &member, mode).await?;
                changed = false;
            }
            WsMemberRoles { panel, member, roles } => {
                self.hub.set_roles(&panel, &member, roles)?;
                changed = false;
            }
            RoleSave { panel, role, scope } => {
                let r = roles::save(&self.cwd_of(&panel)?, role, &scope)?;
                reply = Some(serde_json::json!({ "t": "role_saved", "panel": panel, "id": r.id }).to_string());
                self.hub.broadcast(serde_json::json!({ "t": "workflows_changed" }));
                changed = false;
            }
            CheckTry { panel, cmd } => {
                let (ok, out) = agents::try_check(&self.work_dir(&panel)?, &cmd).await;
                reply = Some(serde_json::json!({ "t": "check_tried", "panel": panel, "cmd": cmd, "ok": ok, "out": out }).to_string());
                changed = false;
            }
            RuleTry { panel, code, workflow, script } => {
                let cwd = self.work_dir(&panel)?;
                // The latest run of the workflow, if it has one: its folder and last result to try on.
                let last = workflow.and_then(|w| self.hub.all_plans().into_iter().filter(|(_, l)| l.from.as_ref().is_some_and(|f| f.workflow == w)).max_by_key(|(_, l)| l.created));
                let (dir, result) = last.map(|(_, l)| (l.from.map(|f| f.dir).unwrap_or_default(), l.items.iter().rev().find(|t| !t.result.is_empty()).map(|t| t.result.clone()).unwrap_or_default())).unwrap_or_default();
                let (ok, out) = if script {
                    agents::try_star_script(&cwd, &dir, &result, &code).await
                } else {
                    match agents::run_rule(&cwd, &dir, &result, &code).await {
                        Ok(None) => (true, String::new()),
                        Ok(Some(w)) => (false, w),
                        Err(w) => (false, format!("✗ {w}")),
                    }
                };
                reply = Some(serde_json::json!({ "t": "rule_tried", "panel": panel, "code": code, "ok": ok, "out": out, "on_run": !dir.is_empty() }).to_string());
                changed = false;
            }
            RunFiles { panel, plan } => {
                let cwd = self.work_dir(&panel)?;
                let dir = agents::run_dir(&cwd, &plan);
                let mut files = vec![];
                // Every file under it, by path from the project folder (as file_open takes them).
                let mut todo = vec![dir.clone()];
                while let Some(d) = todo.pop() {
                    for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
                        let (p, meta) = (e.path(), e.metadata().ok());
                        if meta.as_ref().is_some_and(|m| m.is_dir()) {
                            todo.push(p);
                        } else if let Some(m) = meta {
                            let rel = p.strip_prefix(&cwd).map(|r| r.to_string_lossy().to_string()).unwrap_or_default();
                            let name = p.strip_prefix(&dir).map(|r| r.to_string_lossy().to_string()).unwrap_or_default();
                            let at = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as u64).unwrap_or(0);
                            files.push(serde_json::json!({ "path": rel, "name": name, "size": m.len(), "at": at }));
                        }
                    }
                }
                files.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
                reply = Some(serde_json::json!({ "t": "run_files", "panel": panel, "plan": plan, "files": files }).to_string());
                changed = false;
            }
            RoleDelete { panel, id } => {
                roles::remove(&self.cwd_of(&panel)?, &id)?;
                self.hub.broadcast(serde_json::json!({ "t": "workflows_changed" }));
                changed = false;
            }
            WsAgentSettings { panel, member, alias, model, effort, prompt, mode, guides, mcp, skills, rule_picks } => {
                self.hub.agent_settings(&panel, &member, &alias, model, effort, prompt, mode, workspace::Uses { guides, mcp, skills, rule_picks }).await?;
                changed = false;
            }
            WsRenameAgent { panel, member, alias } => {
                self.hub.rename_agent(&panel, &member, &alias).await?;
                changed = false;
            }
            WsRemoveAgent { panel, member } => {
                let gone: Vec<_> = self.hub.members_of(&panel).into_iter().filter(|m| m.id == member).collect();
                let cwd = self.state.lock().unwrap().panel_cwd(&panel);
                self.hub.remove_agent(&panel, &member, cwd).await;
                self.keep_removed(&panel, gone);
            }
            WsRemoveAllAgents { panel } => {
                let gone = self.hub.members_of(&panel);
                let cwd = self.state.lock().unwrap().panel_cwd(&panel);
                for m in &gone {
                    self.hub.remove_agent(&panel, &m.id, cwd.clone()).await;
                }
                self.keep_removed(&panel, gone);
            }
            WsSend { panel, text, reply_to, reply_quote, files, refs, asks, skill, spells, sel, sels, doubts, swarm, to } => {
                // A task's chat is read only: the human says what they want to the project agent.
                if self.state.lock().unwrap().is_task_chat(&panel) {
                    return Err(tr!("project.err.taskChat"));
                }
                let cwd = self.state.lock().unwrap().panel_cwd(&panel).ok_or("panel not found")?;
                // Knowledge put in a message is referenced by the chat from then on: its agents may read what they were pointed at.
                let know: Vec<knowledge::Ref> = refs.iter().filter(|r| r.kind == workspace::RefKind::Knowledge).map(|r| knowledge::Ref { id: r.id.clone(), v: knowledge::items().iter().find(|x| x.id == r.id).map(|x| x.version).unwrap_or(0) }).collect();
                for r in &know {
                    self.know_stat(&panel, "you", "", &r.id, "ref", 0);
                }
                // One of this chat's own recaps, by its number: the same recap in Knowledge.
                let project = self.state.lock().unwrap().session_of_panel(&panel).map(|s| s.id.clone()).unwrap_or_default();
                for r in refs.iter().filter(|r| r.kind == workspace::RefKind::Recap) {
                    if let Ok(n) = r.id.parse::<u64>() {
                        self.know_stat(&panel, "you", "", &knowledge::recap_id(&project, n), "ref", 0);
                    }
                }
                if let Some(sk) = skill.as_deref().filter(|s| !s.is_empty()) {
                    stats::record(stats::Event { at: workspace::now_ms(), chat: panel.clone(), who: "you".into(), kind: "skill".into(), name: sk.trim_start_matches('/').into(), act: "ref".into(), ok: Some(true), ..Default::default() });
                }
                let fresh: Vec<knowledge::Ref> = { let have = knowledge::refs(&panel); know.into_iter().filter(|k| !have.iter().any(|h| h.id == k.id)).collect() };
                if !fresh.is_empty() {
                    knowledge::set_refs(&panel, fresh, &[])?;
                    self.hub.broadcast(serde_json::json!({ "t": "knowledge_changed" }));
                }
                // `/Swarm @x`: x leads this chat's swarm before it reads what was said.
                if let Some(lead) = swarm.as_deref() {
                    self.hub.swarm_start(&panel, lead).await?;
                }
                self.hub.send_to(&panel, to.as_deref(), text, cwd, None, reply_to.as_deref(), reply_quote.as_deref(), files, refs, asks, skill, spells, sel.into_iter().chain(sels).collect(), &doubts).await?;
                changed = false;
            }
            WsRewind { panel, msg, text, reply_to, files, refs, asks, skill, spells, to } => {
                let cwd = self.state.lock().unwrap().panel_cwd(&panel).ok_or("panel not found")?;
                self.hub.rewind(&panel, &msg, to.as_deref(), text, cwd, reply_to.as_deref(), files, refs, asks, skill, spells).await?;
                changed = false;
            }
            WsSkills { panel } => {
                reply = Some(serde_json::json!({ "t": "ws_skills", "panel": panel, "skills": self.hub.chat_skills(&panel) }).to_string());
                changed = false;
            }
            FilesList { panel } => {
                let cwd = self.state.lock().unwrap().panel_cwd(&panel).ok_or("panel not found")?;
                reply = Some(serde_json::json!({ "t": "files", "panel": panel, "files": files::list(&cwd).await }).to_string());
                changed = false;
            }
            FileGet { panel, path } => {
                reply = Some(serde_json::json!({ "t": "file", "panel": panel, "path": path, "file": files::read(self.usable_file(&panel, &path)) }).to_string());
                changed = false;
            }
            FilesGrant { panel, paths } => {
                let cwd = self.state.lock().unwrap().panel_cwd(&panel).ok_or("panel not found")?;
                reply = Some(serde_json::json!({ "t": "files_granted", "panel": panel, "paths": self.hub.grant(&panel, &cwd, &paths) }).to_string());
                changed = false;
            }
            ImagePaste { panel, data, mime } => {
                let cwd = self.state.lock().unwrap().panel_cwd(&panel).ok_or("panel not found")?;
                let path = save_image(&data, &mime)?;
                let paths = self.hub.grant(&panel, &cwd, &[path]);
                reply = Some(serde_json::json!({ "t": "files_granted", "panel": panel, "paths": paths }).to_string());
                changed = false;
            }
            FileOpen { panel, path } => {
                self.usable_file(&panel, &path).ok_or_else(|| i18n::t("file.err.outside"))?;
                self.state.lock().unwrap().open_file(&panel, &path, true).map_err(e)?;
            }
            FileOpenWindow { panel, path } => {
                self.usable_file(&panel, &path).ok_or_else(|| i18n::t("file.err.outside"))?;
                self.state.lock().unwrap().open_file_window(&panel, &path).map_err(e)?;
            }
            WsPerm { request_id, decision } => {
                self.hub.decide(&request_id, &decision).await?;
                changed = false;
            }
            WsStop { panel } => {
                self.hub.stop(&panel).await;
                changed = false;
            }
            WsTyping { panel } => {
                self.hub.typing(&panel);
                changed = false;
            }
            PollCreate { panel, question, description, options, vote } => {
                let cwd = self.state.lock().unwrap().panel_cwd(&panel).ok_or("panel not found")?;
                self.hub.poll_create(&panel, &question, &description, options, vote, cwd).await?;
                changed = false;
            }
            PollVote { panel, poll, option } => {
                self.hub.poll_vote(&panel, &poll, "you", option, "")?;
                changed = false;
            }
            PollClose { panel, poll } => {
                self.hub.poll_close(&panel, &poll);
                changed = false;
            }
            TodoListCreate { panel, name, kind } => {
                self.hub.todo_list_create(&panel, &name, kind)?;
                changed = false;
            }
            TodoListRename { panel, list, name } => {
                self.hub.todo_list_rename(&panel, &list, &name)?;
                changed = false;
            }
            TodoListRemove { panel, list } => {
                self.hub.todo_list_remove(&panel, &list);
                changed = false;
            }
            TodoAdd { panel, list, text, detach } => {
                self.hub.todo_add(&panel, &list, "you", vec![vec![agents::NewTask { text, detach, ..Default::default() }]])?;
                changed = false;
            }
            TodoUpdate { panel, list, id, patch } => {
                self.hub.todo_update(&panel, &list, &id, patch)?;
                changed = false;
            }
            TodoGroup { panel, list, ids } => {
                self.hub.todo_group(&panel, &list, &ids)?;
                changed = false;
            }
            TodoUngroup { panel, list, ids } => {
                self.hub.todo_ungroup(&panel, &list, &ids)?;
                changed = false;
            }
            TodoIgnore { panel, list, id } => {
                self.hub.todo_ignore(&panel, &list, &id, "you", "")?;
                changed = false;
            }
            TodoTick { panel, list, ids, done } => {
                self.hub.todo_tick(&panel, &list, &ids, done)?;
                changed = false;
            }
            TodoArchive { panel, list, ids, put, index } => {
                self.hub.todo_archive(&panel, &list, &ids, put, index)?;
                changed = false;
            }
            TodoHold { panel, list, id, on } => {
                self.hub.todo_hold(&panel, &list, &id, on)?;
                changed = false;
            }
            PlanAuto { panel, list, on } => {
                self.hub.plan_auto(&panel, &list, on)?;
                changed = false;
            }
            PlanTaskResume { panel, list, id } => {
                self.hub.plan_task_resume(&panel, &list, &id)?;
                changed = false;
            }
            PlanTaskRedo { panel, list, id } => {
                self.hub.plan_task_redo(&panel, &list, &id)?;
                changed = false;
            }
            PlanTaskSkip { panel, list, id } => {
                self.hub.plan_task_skip(&panel, &list, &id)?;
                changed = false;
            }
            PlanEnd { panel, list } => {
                self.hub.plan_end(&panel, &list)?;
                changed = false;
            }
            PlanCheckAllow { panel, list, id } => {
                self.hub.plan_check_allow(&panel, &list, &id)?;
                changed = false;
            }
            AutoOverview => {
                reply = Some(self.auto_overview());
                changed = false;
            }
            AutoLimits { limits } => {
                let limits = limits.clamped();
                *self.hub.auto_limits.lock().unwrap() = limits;
                self.state.lock().unwrap().auto_limits = limits;
                self.hub.broadcast(serde_json::json!({ "t": "workflows_changed" }));
                // Looser now: plans waiting on someone may go on.
                for p in self.hub.all_plans().into_iter().map(|(p, _)| p).collect::<std::collections::BTreeSet<_>>() {
                    self.hub.kick(&p);
                }
            }
            AutoOff { off } => {
                self.hub.set_auto_off(off);
                self.state.lock().unwrap().auto_off = off;
                self.hub.broadcast(serde_json::json!({ "t": "workflows_changed" }));
            }
            WorkflowList { panel } => {
                reply = Some(self.workflows_reply(&panel)?);
                changed = false;
            }
            WorkflowSave { panel, id, scope, name, note, steps, timeout_m, kind, rounds, max_agents, sources } => {
                let cwd = self.cwd_of(&panel)?;
                // Sent by the editor with both; an older one sends neither, and they stay as they were.
                let run = sources.map(|s| (max_agents, s));
                let w = workflows::save(&cwd, id.as_deref(), &scope, &name, &note, steps, timeout_m, Some(&panel), &kind, rounds, run)?;
                agents::allow_workflow_checks(&w.id, &workflows::commands(&w))?;
                reply = Some(serde_json::json!({ "t": "workflow_saved", "panel": panel, "id": w.id, "version": w.version }).to_string());
                self.hub.broadcast(serde_json::json!({ "t": "workflows_changed" }));
                changed = false;
            }
            WorkflowPublish { panel, id, edited } => {
                let run = edited.as_ref().and_then(|e| e.sources.clone().map(|s| (e.max_agents, s)));
                let w = workflows::publish(&self.cwd_of(&panel)?, &id, edited.map(|e| (e.name, e.note, e.steps, e.timeout_m)), run)?;
                agents::allow_workflow_checks(&w.id, &workflows::commands(&w))?;
                reply = Some(serde_json::json!({ "t": "workflow_saved", "panel": panel, "id": w.id, "version": w.version }).to_string());
                self.hub.broadcast(serde_json::json!({ "t": "workflows_changed" }));
                changed = false;
            }
            WorkflowDiscard { panel, id } => {
                workflows::discard(&self.cwd_of(&panel)?, &id)?;
                self.hub.broadcast(serde_json::json!({ "t": "workflows_changed" }));
                changed = false;
            }
            WorkflowDelete { panel, id } => {
                workflows::remove(&self.cwd_of(&panel)?, &id)?;
                self.hub.broadcast(serde_json::json!({ "t": "workflows_changed" }));
                changed = false;
            }
            WorkflowPin { panel, id, on } => {
                workflows::pin(&self.cwd_of(&panel)?, &id, &panel, on)?;
                self.hub.broadcast(serde_json::json!({ "t": "workflows_changed" }));
                changed = false;
            }
            WorkflowRun { panel, id, card, vars, mut debate, tweak } => {
                let cwd = self.cwd_of(&panel)?;
                // Added for this debate, knowing nothing of the chat: its debaters (a model each,
                // when picked so) and, with none picked, its moderator; they leave after it.
                let mut temps: Vec<String> = vec![];
                if let Some(d) = debate.as_mut() {
                    if d.topic.trim().is_empty() {
                        return Err(i18n::t("debate.err.topic"));
                    }
                    let mut added = async {
                        if !d.picks.is_empty() {
                            d.debaters.clear();
                            for p in d.picks.clone() {
                                let (kind, model) = agents::pick_parts(&p);
                                let id = self.hub.add_temp_agent(&panel, "", &i18n::t("debate.debaterAlias"), kind, model, vec![]).await?;
                                temps.push(id.clone());
                                d.debaters.push(id);
                            }
                        }
                        if d.moderator.is_empty() {
                            let (kind, model) = match d.mod_pick.as_deref() {
                                Some(p) => agents::pick_parts(p),
                                None => agents::recap::writer_pick(),
                            };
                            let id = self.hub.add_temp_agent(&panel, "", &i18n::t("debate.modAlias"), kind, model, vec![]).await?;
                            temps.push(id.clone());
                            d.moderator = id;
                            d.temp = true;
                        }
                        Ok::<(), String>(())
                    }
                    .await;
                    if let Err(e) = added.as_mut() {
                        let e = std::mem::take(e);
                        for id in &temps {
                            self.hub.remove_agent(&panel, id, self.work_dir(&panel).ok()).await;
                        }
                        return Err(e);
                    }
                }
                let temp = (!temps.is_empty()).then_some(());
                // `/辯論` in the chat names no workflow: the project's debate, made the first time.
                let w = if id.is_empty() && debate.is_some() {
                    match workflows::list(&cwd).into_iter().find(|w| w.is_debate()) {
                        Some(w) => w,
                        None => {
                            let w = workflows::save(&cwd, None, "project", &i18n::t("wf.kind.debate"), "", vec![], None, Some(&panel), "debate", None, None)?;
                            self.hub.broadcast(serde_json::json!({ "t": "workflows_changed" }));
                            w
                        }
                    }
                } else {
                    workflows::get(&cwd, &id).ok_or_else(|| i18n::t("wf.err.gone"))?
                };
                // Changed for this run (a debate has its own form): kept in the workflow if asked.
                let w = match tweak.filter(|_| !w.is_debate()) {
                    Some(t) if t.save => {
                        let saved = t.save_to(&cwd, &w, &panel)?;
                        self.hub.broadcast(serde_json::json!({ "t": "workflows_changed" }));
                        saved
                    }
                    Some(t) => t.apply(&w),
                    None => w,
                };
                let plan = match self.hub.workflow_run(&panel, &w, card, "", vars, debate) {
                    Ok(p) => p,
                    Err(e) => {
                        if temp.is_some() {
                            for id in &temps {
                                self.hub.remove_agent(&panel, id, self.work_dir(&panel).ok()).await;
                            }
                        }
                        return Err(e);
                    }
                };
                self.hub.temps_join_run(&panel, &temps, &plan);
                reply = Some(serde_json::json!({ "t": "workflow_started", "panel": panel, "plan": plan }).to_string());
                changed = false;
            }
            TriggerSet { panel, id, trigger } => {
                if self.cwd_of(&trigger.chat).is_err() {
                    return Err(i18n::t("trig.err.chat"));
                }
                workflows::set_trigger(&self.cwd_of(&panel)?, &id, trigger)?;
                self.trig_soon.store(0, std::sync::atomic::Ordering::Relaxed);
                self.hub.broadcast(serde_json::json!({ "t": "workflows_changed" }));
                changed = false;
            }
            TriggerDelete { panel, id, trigger } => {
                workflows::remove_trigger(&self.cwd_of(&panel)?, &id, &trigger)?;
                self.hub.broadcast(serde_json::json!({ "t": "workflows_changed" }));
                changed = false;
            }
            TriggerRunNow { panel, id, trigger } => {
                let cwd = self.cwd_of(&panel)?;
                let w = workflows::get(&cwd, &id).ok_or_else(|| i18n::t("wf.err.gone"))?;
                let t = w.triggers.iter().find(|t| t.id == trigger).cloned().ok_or_else(|| i18n::t("wf.err.gone"))?;
                self.cwd_of(&t.chat).map_err(|_| i18n::t("trig.err.chat"))?;
                let plan = self.hub.workflow_run(&t.chat, &w, None, &i18n::t("trig.now"), Default::default(), None)?;
                workflows::fired(&cwd, &id, &trigger, workflows::Fired { at: workspace::now_ms(), what: "now".into(), why: String::new(), run: plan.clone() });
                self.hub.broadcast(serde_json::json!({ "t": "workflows_changed" }));
                reply = Some(serde_json::json!({ "t": "workflow_started", "panel": t.chat, "plan": plan }).to_string());
                changed = false;
            }
            PlanGate { panel, list, id, pass, note } => {
                self.hub.plan_gate(&panel, &list, &id, pass, &note)?;
                changed = false;
            }
            PlanTaskAssign { panel, list, id, assign } => {
                self.hub.plan_task_assign(&panel, &list, &id, assign)?;
                changed = false;
            }
            ProjectLimitsSet { session, limits } => {
                let (chats, mode) = {
                    let mut st = self.state.lock().unwrap();
                    let s = st.sessions.iter_mut().find(|s| s.id == session).ok_or_else(|| tr!("err.noSession"))?;
                    s.limits = limits.clamped();
                    let mode = s.limits.worker_mode;
                    (st.chats_of(&session), mode)
                };
                // Every chat of the project with a swarm: its workers there now go by it too.
                for c in chats.into_iter().filter(|c| !self.hub.leads_here(c).is_empty()) {
                    // As set, or (back to "like its leader") as its plan's leader may.
                    for m in self.hub.temp_workers(&c) {
                        let lead = self.hub.worker_plan(&c, &m).and_then(|p| self.hub.lead_of(&c, &p)).unwrap_or_default();
                        if let Some(mode) = mode.or_else(|| self.hub.member_mode(&c, &lead)) {
                            let _ = self.hub.set_mode(&c, &m, mode).await;
                        }
                    }
                    self.hub.kick(&c);
                }
            }
            SysMem => {
                let lim = *self.hub.auto_limits.lock().unwrap();
                self.hub.broadcast(serde_json::json!({ "t": "sys_mem", "pct": agents::project::mem_used_pct(), "mem_max": lim.mem_pct, "workers_max": lim.max_workers }));
                changed = false;
            }
            TaskChatOpen { panel, list, task } => {
                let title = self.hub.task_title(&panel, &list, &task).ok_or_else(|| tr!("project.err.noTask"))?;
                self.state.lock().unwrap().open_task_chat(&panel, &list, &task, title).map_err(e)?;
            }
            TaskAnswer { panel, list, id, choice } => {
                self.hub.task_answer(&panel, &list, &id, choice)?;
                changed = false;
            }
            TodoMove { panel, list, id, index } => {
                self.hub.todo_move(&panel, &list, &id, index)?;
                changed = false;
            }
            TodoPlace { panel, list, id, step, into } => {
                self.hub.todo_place(&panel, &list, &id, step, into)?;
                changed = false;
            }
            TodoRemove { panel, list, ids } => {
                self.hub.todo_remove(&panel, &list, &ids)?;
                changed = false;
            }
            WsStopAgent { panel, member } => {
                self.hub.stop_member(&panel, &member).await;
                changed = false;
            }
            GitDiffRead { panel, path, base } => {
                let root = self.state.lock().unwrap().panel_cwd(&panel).ok_or("panel not found")?;
                let file = std::path::Path::new(&root).join(&path);
                let real = file.canonicalize().ok().filter(|p| std::path::Path::new(&root).canonicalize().is_ok_and(|r| p.starts_with(r)));
                let after = real.as_deref().and_then(changes::read).unwrap_or_default();
                // As the last commit has it, or where its branch started ("" for a file new since), in its own repo.
                let base = base.unwrap_or_else(|| "head".into());
                let (before, name, at) = if path.split('/').any(|c| c == "..") { (String::new(), None, None) } else { gitbase::before(&file, &base) };
                reply = Some(serde_json::json!({ "t": "git_diff", "panel": panel, "path": path, "base": base, "before": before, "after": after, "name": name, "at": at }).to_string());
                changed = false;
            }
            ChangesRead { panel, id } => {
                let files = changes::load(&panel, &id)?;
                reply = Some(serde_json::json!({ "t": "changes", "panel": panel, "id": id, "files": files }).to_string());
                changed = false;
            }
            EditorOpen { panel, path, line, editor } => {
                self.file_tool(&panel, "", &serde_json::json!({ "editor": editor, "files": [{ "path": path, "line": line.max(1) }] }))?;
            }
            WsMute { panel, member, on } => {
                let cwd = self.state.lock().unwrap().panel_cwd(&panel).ok_or("panel not found")?;
                self.hub.mute(&panel, member.as_deref(), on, cwd).await?;
                changed = false;
            }
            WsMaster { panel, member } => {
                self.hub.set_master(&panel, member.as_deref())?;
                changed = false;
            }
            WsMasterAgain { panel, msg, member } => {
                self.hub.master_again(&panel, &msg, member.as_deref()).await?;
                changed = false;
            }
            WsAskCancel { panel, msg } => {
                self.hub.stop_inquiry(&panel, &msg).await;
                changed = false;
            }
            WsParallel { panel, on } => {
                if self.state.lock().unwrap().is_task_chat(&panel) {
                    return Err(tr!("project.err.taskChat"));
                }
                let cwd = self.state.lock().unwrap().panel_cwd(&panel).ok_or("panel not found")?;
                self.hub.set_parallel(&panel, on, &cwd)?;
                changed = false;
            }
            WsSendNow { panel, member } => {
                let cwd = self.state.lock().unwrap().panel_cwd(&panel).ok_or("panel not found")?;
                match member {
                    Some(m) => self.hub.send_now_to(&panel, &m, cwd).await,
                    None => self.hub.send_now(&panel, cwd).await,
                }
                changed = false;
            }
            WsUnqueue { panel, msg } => {
                let m = self.hub.unqueue(&panel, &msg).await?;
                reply = Some(serde_json::json!({ "t": "ws_unqueued", "panel": panel, "msg": m }).to_string());
                changed = false;
            }
        }
        if changed {
            self.mark_changed();
        }
        Ok(reply)
    }
}

#[derive(Deserialize)]
struct Auth {
    token: String,
}

async fn health(AxState(app): AxState<Arc<App>>, Query(q): Query<Auth>) -> impl IntoResponse {
    if single::STOPPING.load(std::sync::atomic::Ordering::Relaxed) {
        // Still here for its last writes, but no one to join any more.
        (StatusCode::SERVICE_UNAVAILABLE, "stopping")
    } else if webui::same(&q.token, &app.token) {
        (StatusCode::OK, "ok")
    } else {
        (StatusCode::UNAUTHORIZED, "bad token")
    }
}

/// A fetch with a Range from another origin asks first.
async fn file_preflight() -> impl IntoResponse {
    use axum::http::header;
    ([(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*"), (header::ACCESS_CONTROL_ALLOW_HEADERS, "Range"), (header::ACCESS_CONTROL_ALLOW_METHODS, "GET")], "")
}

#[derive(Deserialize)]
struct FileQuery {
    #[serde(default)]
    token: String,
    #[serde(default)]
    panel: String,
    #[serde(default)]
    path: String,
    /// Instead of the token, panel and path: a ticket for one file (`file_ticket`).
    ticket: Option<String>,
}

/// Tickets for one file each, for a link opened in the computer's browser: the daemon's token
/// would be kept in its history and grant everything; a ticket opens that file for ten minutes.
static TICKETS: std::sync::Mutex<Vec<(String, std::path::PathBuf, std::time::Instant)>> = std::sync::Mutex::new(Vec::new());
const TICKET_LIFE: std::time::Duration = std::time::Duration::from_secs(600);

fn new_ticket(file: std::path::PathBuf) -> String {
    let id = format!("{}{}", model::new_id(), model::new_id());
    let mut t = TICKETS.lock().unwrap();
    t.retain(|(_, _, at)| at.elapsed() < TICKET_LIFE);
    t.push((id.clone(), file, std::time::Instant::now()));
    id
}

fn ticket_file(id: &str) -> Option<std::path::PathBuf> {
    let t = TICKETS.lock().unwrap();
    t.iter().find(|(i, _, at)| webui::same(i, id) && at.elapsed() < TICKET_LIFE).map(|(_, f, _)| f.clone())
}

/// The most of a file one request answers: a video is played a piece at a time (Range), never
/// read whole into memory.
const FILE_PIECE: u64 = 4 * 1024 * 1024;

/// A file a chat may use, for a `<video>` or `<audio>` in the page: by Range, as players ask.
async fn file(AxState(app): AxState<Arc<App>>, Query(q): Query<FileQuery>, headers: axum::http::HeaderMap) -> axum::response::Response {
    use axum::http::header;
    let full = match &q.ticket {
        Some(t) => ticket_file(t),
        None if webui::same(&q.token, &app.token) => app.usable_file(&q.panel, &q.path),
        None => return (StatusCode::UNAUTHORIZED, "bad token").into_response(),
    };
    let Some(full) = full else { return (StatusCode::NOT_FOUND, "not a file of this chat").into_response() };
    let Ok(meta) = std::fs::metadata(&full) else { return (StatusCode::NOT_FOUND, "gone").into_response() };
    let len = meta.len();
    let wanted = headers.get(header::RANGE).and_then(|v| v.to_str().ok()).and_then(|r| files::byte_range(r, len));
    if headers.contains_key(header::RANGE) && wanted.is_none() {
        return (StatusCode::RANGE_NOT_SATISFIABLE, [(header::CONTENT_RANGE, format!("bytes */{len}"))]).into_response();
    }
    let (start, end) = wanted.unwrap_or((0, len.saturating_sub(1)));
    let end = end.min(start + FILE_PIECE - 1);
    let partial = wanted.is_some() || end + 1 < len;
    let path = full.clone();
    let body = tokio::task::spawn_blocking(move || -> std::io::Result<Vec<u8>> {
        use std::io::{Read, Seek};
        let mut f = std::fs::File::open(path)?;
        f.seek(std::io::SeekFrom::Start(start))?;
        let mut buf = vec![0; if len == 0 { 0 } else { (end - start + 1) as usize }];
        f.read_exact(&mut buf)?;
        Ok(buf)
    })
    .await;
    let Ok(Ok(body)) = body else { return (StatusCode::INTERNAL_SERVER_ERROR, "unreadable").into_response() };
    let mut r = axum::response::Response::builder()
        .status(if partial { StatusCode::PARTIAL_CONTENT } else { StatusCode::OK })
        .header(header::CONTENT_TYPE, files::media_type(&full))
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CACHE_CONTROL, "private, max-age=60")
        // The app's own page (tauri://, another origin) saves it piece by piece with fetch.
        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
        .header(header::ACCESS_CONTROL_EXPOSE_HEADERS, "Content-Range, Content-Length");
    if partial {
        r = r.header(header::CONTENT_RANGE, format!("bytes {start}-{end}/{len}"));
    }
    r.body(axum::body::Body::from(body)).unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

async fn ws(ws: WebSocketUpgrade, AxState(app): AxState<Arc<App>>, Query(q): Query<Auth>) -> impl IntoResponse {
    if !webui::same(&q.token, &app.token) {
        return (StatusCode::UNAUTHORIZED, "bad token").into_response();
    }
    ws.on_upgrade(move |socket| client(socket, app)).into_response()
}

async fn client(socket: WebSocket, app: Arc<App>) {
    static NEXT_CLIENT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let me = NEXT_CLIENT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let (mut tx, mut rx) = socket.split();
    let (out_tx, mut out_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    let _ = out_tx.send(app.snapshot());

    // Fan-in: model changes + terminal output → this client.
    let mut changed = app.changed.subscribe();
    let mut term_rx = app.terms.tx.subscribe();
    let mut hub_rx = app.hub.tx.subscribe();
    let fan = {
        let (app, out_tx) = (app.clone(), out_tx.clone());
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    r = changed.recv() => match r {
                        Ok(()) | Err(broadcast::error::RecvError::Lagged(_)) => { let _ = out_tx.send(app.snapshot()); }
                        Err(_) => break,
                    },
                    r = hub_rx.recv() => match r {
                        Ok(s) => { let _ = out_tx.send(s); }
                        Err(broadcast::error::RecvError::Lagged(n)) => { tracing::warn!(n, "client lagged on workspace events"); }
                        Err(_) => break,
                    },
                    r = term_rx.recv() => match r {
                        Ok(TermEvent::Output { panel, data }) => {
                            let _ = out_tx.send(serde_json::to_string(&Out::Out { panel: &panel, data: B64.encode(data) }).unwrap());
                        }
                        Ok(TermEvent::Exit { panel }) => {
                            let _ = out_tx.send(serde_json::to_string(&Out::Exit { panel: &panel }).unwrap());
                            app.mark_changed();
                        }
                        Err(broadcast::error::RecvError::Lagged(_)) => {}
                        Err(_) => break,
                    },
                }
            }
        })
    };
    let writer = tokio::spawn(async move {
        while let Some(m) = out_rx.recv().await {
            if tx.send(Message::Text(m.into())).await.is_err() {
                break;
            }
        }
    });

    while let Some(Ok(msg)) = rx.next().await {
        let Message::Text(text) = msg else { continue };
        let reply = match serde_json::from_str::<In>(&text) {
            Ok(In::BrowserHost) => {
                app.browser.add_host(me, out_tx.clone());
                None
            }
            Ok(In::ModelsList { kind, refresh }) => {
                // Opening the model picker must leave navigation on this socket responsive.
                let (hub, out_tx) = (app.hub.clone(), out_tx.clone());
                tokio::spawn(async move {
                    let result = tokio::select! {
                        result = hub.models(kind, refresh) => result,
                        _ = out_tx.closed() => return,
                    };
                    let (models, error) = match result {
                        Ok(models) => (models, None),
                        Err(err) => (vec![], Some(err)),
                    };
                    let reply = serde_json::to_string(&Out::Models { kind, models, error }).unwrap();
                    let _ = out_tx.send(reply);
                });
                None
            }
            Ok(In::ClaudeTokenTest { token, rid }) => {
                let (hub, out_tx) = (app.hub.clone(), out_tx.clone());
                tokio::spawn(async move {
                    let r = tokio::select! {
                        r = hub.token_test(&token) => r,
                        _ = out_tx.closed() => return,
                    };
                    let _ = out_tx.send(serde_json::json!({ "t": "claude_token", "rid": rid, "ok": r.is_ok(), "error": r.err() }).to_string());
                });
                None
            }
            Ok(In::FileTicket { panel, path }) => {
                let ticket = app.usable_file(&panel, &path).map(|f| new_ticket(f));
                Some(serde_json::json!({ "t": "file_ticket", "panel": panel, "path": path, "ticket": ticket }).to_string())
            }
            Ok(In::FileThumb { panel, path, px }) => {
                // Decoding a big picture takes a while: the socket goes on meanwhile. A few at a
                // time, so scrolling past many pictures doesn't hold them all decoded at once.
                static DECODING: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(3);
                let (file, out_tx) = (app.usable_file(&panel, &path), out_tx.clone());
                tokio::spawn(async move {
                    let Ok(_turn) = DECODING.acquire().await else { return };
                    let thumb = tokio::task::spawn_blocking(move || files::thumb(file, px.clamp(16, 512))).await.ok().flatten();
                    let _ = out_tx.send(serde_json::json!({ "t": "file_thumb", "panel": panel, "path": path, "px": px, "thumb": thumb }).to_string());
                });
                None
            }
            Ok(cmd) => app.handle(cmd).await.unwrap_or_else(|e| Some(serde_json::to_string(&Out::Error { msg: e }).unwrap())),
            Err(e) => Some(serde_json::to_string(&Out::Error { msg: format!("bad message: {e}") }).unwrap()),
        };
        if let Some(r) = reply {
            let _ = out_tx.send(r);
        }
    }
    app.browser.remove_host(me);
    fan.abort();
    writer.abort();
}

fn load_state() -> State {
    let mut st: State = std::fs::read(home().join("state.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    i18n::set_lang(st.lang.as_deref());
    agenttools::set_off(&st.tools_off);
    agents::recap::set_writer_model(st.recap_model.as_deref());
    agents::plans::set_worker_models(st.worker_claude_model.as_deref(), st.worker_codex_model.as_deref());
    // The composer menu's own picks become spells, once: the human's to change, drop or reorder.
    model::Spell::seed(&mut st);
    // Home is always there, first: older states get it too.
    let had = st.active_session.is_some();
    let cwd = dirs::home_dir().unwrap_or_default().to_string_lossy().to_string();
    if st.ensure_home(cwd, "Home".into()) && !had {
        st.active_session = st.home().map(|s| s.id.clone());
    }
    st
}

/// Folders of an AppImage that is gone (or isn't us) left in a list of paths: an older Recursion
/// AppImage started this daemon, and its PATH-like variables (GST_PLUGIN_SYSTEM_PATH, …) still name
/// where it was mounted. Every agent and terminal inherited them, and a WebKit started from one
/// found no GStreamer plugin at all and crashed on the first video. Taken out before anything runs.
fn drop_appimage_mounts() {
    for (key, value) in std::env::vars_os() {
        let value = value.to_string_lossy().to_string();
        if !value.contains("/.mount_") {
            continue;
        }
        let kept: Vec<&str> = value.split(':').filter(|p| !p.is_empty() && !p.contains("/.mount_")).collect();
        // SAFETY: first thing in main, before any thread of ours reads the environment.
        unsafe {
            if kept.is_empty() {
                std::env::remove_var(&key);
            } else {
                std::env::set_var(&key, kept.join(":"));
            }
        }
    }
}

/// A chat is written whole at each save, tens of MB for a long one, from whichever thread does it:
/// glibc keeps a heap per thread and holds on to what each freed, several times the chat itself.
/// One heap, big pieces given straight back to the system. Before any thread starts.
fn give_memory_back() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, 1);
        libc::mallopt(libc::M_TRIM_THRESHOLD, 1024 * 1024);
        libc::mallopt(libc::M_MMAP_THRESHOLD, 256 * 1024);
    }
}

fn main() -> anyhow::Result<()> {
    // Asked by recursion-updater before it stops the daemon there is: whether this one runs here.
    if std::env::args().nth(1).as_deref() == Some("--version") {
        println!("recursiond {} protocol {PROTOCOL}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    if std::env::args().nth(1).as_deref() == Some("gate") {
        gate::run();
        return Ok(());
    }
    drop_appimage_mounts();
    give_memory_back();
    tokio::runtime::Builder::new_multi_thread().enable_all().build()?.block_on(run())
}

async fn run() -> anyhow::Result<()> {
    tracing_subscriber::fmt().with_env_filter(std::env::var("RUST_LOG").unwrap_or_else(|_| "info".into())).init();
    std::fs::create_dir_all(home())?;
    let parent = parent_arg();
    // Held till this process ends, before anything of the folder is read.
    let Some(_only) = single::take().await? else {
        tracing::info!("recursiond already running");
        return Ok(());
    };

    // Recaps' decisions from before they named the human's yes: given it, before anyone reads them.
    recaps::migrate_all();
    let (bind, port) = webui::listen();
    let token = webui::token(bind);
    let (changed, _) = broadcast::channel(64);
    let app = Arc::new(App {
        state: Mutex::new(load_state()),
        terms: Terms::new(),
        token: token.clone(),
        changed,
        save: Notify::new(),
        saved: Default::default(),
        term_infos: Mutex::new(HashMap::new()),
        hub: agents::Hub::new(),
        doc_last: Default::default(),
        browser: Default::default(),
        pending_cmd: Default::default(),
        started: workspace::now_ms(),
        usage_polled: Default::default(),
        home_asks: Default::default(),
        trig_soon: Default::default(),
    });
    // Who is logged in where (emails, plans), without holding up the start.
    {
        let hub = app.hub.clone();
        tokio::spawn(async move {
            hub.refresh_accounts(None).await;
            // Then the limits, every five minutes.
            loop {
                hub.poll_usage().await;
                tokio::time::sleep(std::time::Duration::from_secs(300)).await;
            }
        });
    }

    // Debounced saver.
    {
        let app = app.clone();
        tokio::spawn(async move {
            loop {
                app.save.notified().await;
                tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                app.save_now();
            }
        });
    }
    // Plans running by themselves: their tasks handed out as they may start (agents/auto.rs).
    app.hub.set_auto_off(app.state.lock().unwrap().auto_off);
    *app.hub.auto_limits.lock().unwrap() = app.state.lock().unwrap().auto_limits.clamped();
    tokio::spawn(app.hub.clone().auto_loop());
    tokio::spawn(app.hub.clone().stuck_loop());
    // Workflows' triggers: each minute, the ones come due start a run in their chat.
    tokio::spawn(app.clone().trigger_loop());
    // Debounced transcript saver.
    {
        let hub = app.hub.clone();
        tokio::spawn(async move {
            loop {
                hub.save_notify.notified().await;
                tokio::time::sleep(std::time::Duration::from_millis(400)).await;
                // Some kept for a moment, their agents still at it: looked at again then, or at the
                // next change.
                while let Some(wait) = hub.flush_due() {
                    let _ = tokio::time::timeout(wait, hub.save_notify.notified()).await;
                    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
                }
            }
        });
    }
    // Chats nobody has wanted for ten minutes, with nothing running in them, let go of from memory.
    {
        let hub = app.hub.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(60)).await;
                let h = hub.clone();
                let _ = tokio::task::spawn_blocking(move || h.let_go_idle(*IDLE_LET_GO)).await;
            }
        });
    }
    // Foreground-process poller (lets the UI hand Ctrl+H/J/K/L to nvim).
    {
        let app = app.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_millis(600)).await;
                let infos = app.terms.infos();
                let differs = *app.term_infos.lock().unwrap() != infos;
                if differs {
                    *app.term_infos.lock().unwrap() = infos;
                    let _ = app.changed.send(());
                }
            }
        });
    }

    // What is selected in a Neovim in one of the terminals, for the chats of its project.
    {
        let app = app.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                let fg = app.terms.fg();
                if !fg.values().any(|(_, n)| n == "nvim") {
                    continue;
                }
                let Ok(found) = tokio::task::spawn_blocking(move || nvimsel::poll(&fg)).await else { continue };
                for (panel, mut sel) in found {
                    let (session, cwd) = {
                        let st = app.state.lock().unwrap();
                        match st.session_of_panel(&panel) {
                            Some(s) => (s.id.clone(), st.panel_cwd(&panel).unwrap_or_else(|| s.cwd.clone())),
                            None => continue,
                        }
                    };
                    let file = sel["file"].as_str().unwrap_or("").to_string();
                    let rel = std::path::Path::new(&file).strip_prefix(&cwd).map(|p| p.to_string_lossy().to_string()).unwrap_or(file);
                    sel["rel"] = serde_json::json!(rel);
                    sel["t"] = serde_json::json!("editor_selection");
                    sel["session"] = serde_json::json!(session);
                    sel["panel"] = serde_json::json!(panel);
                    app.hub.broadcast(sel);
                }
            }
        });
    }

    let listener = tokio::net::TcpListener::bind((bind, port)).await?;
    let port = listener.local_addr()?.port();
    let disc = Discovery { port, token, pid: std::process::id(), version: env!("CARGO_PKG_VERSION").into(), protocol: PROTOCOL, started: app.started, parent: parent.unwrap_or(0) };
    let disc_path = home().join("daemon.json");
    std::fs::write(&disc_path, serde_json::to_vec_pretty(&disc)?)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&disc_path, std::fs::Permissions::from_mode(0o600))?;
    }
    tracing::info!(port, %bind, "recursiond listening");
    app.hub.set_port(port);
    {
        let app = Arc::downgrade(&app);
        let a2 = app.clone();
        app.upgrade().unwrap().hub.set_mcp_lookup(move |panel| {
            app.upgrade().and_then(|a| a.state.lock().unwrap().session_of_panel(panel).map(|s| s.mcp.clone())).unwrap_or_default()
        });
        // What a chat's agents are told about its project: its prompt and ticked guidance files.
        a2.upgrade().unwrap().hub.set_project_lookup(move |panel| {
            let (s, chats, cwd) = a2.upgrade().and_then(|a| {
                let st = a.state.lock().unwrap();
                let s = st.session_of_panel(panel).cloned()?;
                let chats = st.chats_of(&s.id);
                let cwd = st.panel_cwd(panel)?;
                Some((s, chats, cwd))
            })?;
            let picks = s.guides.clone().unwrap_or_else(|| guides::defaults(&s.cwd));
            let home = (cwd != s.cwd).then_some(s.cwd);
            Some(agents::Project { id: s.id, cwd, home, prompt: s.prompt, picks, skills: s.skills, rules: s.rules, limits: s.limits, chats })
        });
    }

    // Project agents appointed before swarms lead their chat's swarm; nothing is frozen any more.
    {
        let was: Vec<(String, String)> = {
            let mut st = app.state.lock().unwrap();
            st.sessions.iter_mut().filter_map(|s| { s.agent_was = None; s.agent.take().map(|a| (a.chat, a.member)) }).collect()
        };
        for (chat, member) in &was {
            app.hub.swarm_adopt(chat, member);
        }
        if !was.is_empty() {
            app.mark_changed();
        }
    }

    let router = Router::new().route("/health", get(health)).route("/ws", get(ws))
        .route("/mcp/{key}", post(docs::mcp).get(docs::mcp_get)).route("/file", get(file).options(file_preflight)).fallback(webui::serve).with_state(app.clone());
    let shutdown = {
        let app = app.clone();
        async move {
            #[cfg(unix)]
            {
                let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).unwrap();
                tokio::select! { _ = tokio::signal::ctrl_c() => {}, _ = term.recv() => {}, _ = parent_gone(parent) => {} }
            }
            #[cfg(not(unix))]
            tokio::select! { _ = tokio::signal::ctrl_c() => {}, _ = parent_gone(parent) => {} }
            single::STOPPING.store(true, std::sync::atomic::Ordering::Relaxed);
            // Another took over all the same (one from before `daemon.lock`): what is on disk is its.
            let replaced = single::replaced();
            if !replaced {
                app.save_now();
            }
            app.terms.kill_all();
            app.hub.shutdown(!replaced).await;
            if !single::replaced() {
                let _ = std::fs::remove_file(home().join("daemon.json"));
            }
        }
    };
    axum::serve(listener, router).with_graceful_shutdown(shutdown).await?;
    Ok(())
}

/// A picture pasted (base64 and its type), before it has a file.
#[derive(Deserialize, Debug)]
pub struct Pasted {
    data: String,
    mime: String,
}

/// A pasted picture into ~/.recursion/images, under a new name: its path.
fn save_image(data: &str, mime: &str) -> Result<String, String> {
    let ext = match mime {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        _ => return Err(i18n::t("image.err.type")),
    };
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD.decode(data.as_bytes()).map_err(|e| e.to_string())?;
    if bytes.len() > 20 * 1024 * 1024 {
        return Err(i18n::t("image.err.big"));
    }
    let dir = home().join("images");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(format!("{}.{ext}", model::new_id()));
    std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
    Ok(path.to_string_lossy().to_string())
}
