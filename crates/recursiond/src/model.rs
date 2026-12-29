//! Persistent workspace model: Session → Window → Panel, with a split-tree layout per window.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..12].to_string()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PanelKind {
    Workspace,
    Terminal,
    Browser,
    /// Home's own pages: what to start with, and the usage across every project. They live in
    /// Home only, one of each.
    Welcome,
    Dashboard,
    /// Everything the agents should know, across projects (knowledge.rs).
    Knowledge,
    /// Workflows and the plans running by themselves, across projects; the switch for them all.
    Automation,
}

impl PanelKind {
    /// One of Home's own pages, not something a project opens.
    pub fn is_home_page(self) -> bool {
        matches!(self, PanelKind::Welcome | PanelKind::Dashboard | PanelKind::Knowledge | PanelKind::Automation)
    }
}

/// `Row` lays children out side by side (left → right); `Column` stacks them (top → bottom).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Dir {
    Row,
    Column,
}

/// Where a dragged panel goes, relative to the one it is dropped on.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Left,
    Right,
    Top,
    Bottom,
    Center,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Node {
    Split { id: String, dir: Dir, children: Vec<Node>, sizes: Vec<f32> },
    Leaf { panel: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Panel {
    pub id: String,
    pub kind: PanelKind,
    #[serde(default)]
    pub url: Option<String>,
    /// The agent (member id) whose browser this is; it opens pages here with the browse_* tools.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// A chat's own name (its settings), shown instead of the kind.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    /// The chat it was opened from (a doc, file, page or terminal an agent or the human opened
    /// out of that chat), so the sidebar can keep them together.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// Project mode: the task this chat is the channel of (a card of the agent chat it was opened
    /// out of, `from`). The human reads it; what is said there is the task's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<TaskChat>,
    /// A Home chat's own folder (homes.rs), and that of what was opened out of it. None: the
    /// project's folder, or for Home's chats from before they had one, the home folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskChat {
    pub list: String,
    pub task: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Window {
    pub id: String,
    pub name: String,
    pub root: Node,
    pub focus: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Session {
    pub id: String,
    pub name: String,
    pub cwd: String,
    pub group: String,
    /// The built-in Home: chats that belong to no project, and Home's own pages. Its folder is
    /// the human's home folder, but it is not the project of that folder (see `session_at`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub home: bool,
    pub windows: Vec<Window>,
    pub active_window: Option<String>,
    /// Documents agents wrote for this session (content lives in `docs/<session>/<id>.html`).
    #[serde(default)]
    pub docs: Vec<Doc>,
    /// What the add-agent form starts from in this session.
    #[serde(default)]
    pub defaults: AgentDefaults,
    /// The human's MCP servers (by name, from `mcp.json`) this session's agents get.
    #[serde(default)]
    pub mcp: Vec<String>,
    /// What every agent of the project is told (see guides.rs); a chat's rules go above it.
    #[serde(default)]
    pub prompt: String,
    /// The guidance files in the folder ticked for the agents; None = not chosen yet, the folder's
    /// own AGENTS.md and CLAUDE.md (and the human's own files), as the CLIs would read them.
    #[serde(default)]
    pub guides: Option<Vec<String>>,
    /// Skills and rules of Recursion's library (library.rs) this project's agents get.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<String>,
    /// The project agent (agents/project.rs): the human talks only to it, in its chat; the
    /// project's other chats are frozen meanwhile. Kept after it is taken back (`agent_was`), so
    /// appointing it again carries on in the same chat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<ProjectAgent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_was: Option<ProjectAgent>,
    /// How many workers the project agent's tasks may have at once, and when no more start.
    #[serde(default)]
    pub limits: ProjectLimits,
}

/// Who the project agent is: a member of one chat of the project.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ProjectAgent {
    pub chat: String,
    pub member: String,
    pub since: u64,
}

/// A project's own limits on workers; the app's (`AutoLimits`) hold too, the lower one counts.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ProjectLimits {
    #[serde(default = "d_pworkers")]
    pub workers: u32,
    #[serde(default = "d_pgoal")]
    pub per_goal: u32,
    /// An account with less than this left (% of its 5-hour quota) gets no new workers.
    #[serde(default = "d_pquota")]
    pub quota_left: u32,
    /// Who may be a worker: "claude", "codex" (empty: anyone).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kinds: Vec<String>,
    /// What its workers may do without asking (none: as the project agent may).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker_mode: Option<crate::workspace::PermMode>,
}
fn d_pworkers() -> u32 {
    3
}
fn d_pgoal() -> u32 {
    3
}
fn d_pquota() -> u32 {
    10
}
impl Default for ProjectLimits {
    fn default() -> Self {
        ProjectLimits { workers: d_pworkers(), per_goal: d_pgoal(), quota_left: d_pquota(), kinds: vec![], worker_mode: None }
    }
}
impl ProjectLimits {
    pub fn clamped(mut self) -> Self {
        self.workers = self.workers.clamp(1, 20);
        self.per_goal = self.per_goal.clamp(1, 10);
        self.quota_left = self.quota_left.clamp(0, 90);
        self.kinds.retain(|k| k == "claude" || k == "codex" || k == "script");
        self
    }
}

/// Starting values for agents added in a session; empty fields keep the form's own defaults.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct AgentDefaults {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<crate::workspace::AgentKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claude_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub codex_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<crate::workspace::PermMode>,
}

/// An HTML document attached to a session. Rewriting it replaces it (same id, higher rev).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Doc {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub kind: DocKind,
    /// Alias of the agent that last wrote it.
    pub author: String,
    pub rev: u64,
    pub updated: u64,
    /// Chat panel and member id of the last writer: where the page's `recursion.reply` goes.
    #[serde(default)]
    pub chat: String,
    #[serde(default)]
    pub member: String,
}

/// A page of HTML, or a diagram we drew from the agent's JSON (its file holds the SVG).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DocKind {
    #[default]
    Html,
    Diagram,
}

/// Browser panels show a doc when their url is `doc:<id>`.
pub fn doc_url(id: &str) -> String {
    format!("doc:{id}")
}

/// When running plans stop waking an agent: the human's to set (Home › 任務).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct AutoLimits {
    /// 5-hour quota used (%) past which it isn't woken: what is left is the human's.
    #[serde(default = "d_five")]
    pub five_hour: u32,
    /// The week's quota used (%): the 5-hour window refills, the week doesn't soon.
    #[serde(default = "d_week")]
    pub week: u32,
    /// Context used (%): past it, it would compact mid-task.
    #[serde(default = "d_ctx")]
    pub context: u32,
    /// Minutes since its usage was last heard of: older is unknown, no wakes on it.
    #[serde(default = "d_stale")]
    pub stale_min: u32,
    /// Agents added for workflow runs, all chats together, at once.
    #[serde(default = "d_agents")]
    pub max_agents: u32,
    /// Project workers, every project together, at once; and memory used (%) past which no new
    /// one starts (this machine once froze when memory ran out).
    #[serde(default = "d_workers")]
    pub max_workers: u32,
    #[serde(default = "d_mem")]
    pub mem_pct: u32,
}
fn d_workers() -> u32 {
    8
}
fn d_mem() -> u32 {
    80
}
fn d_agents() -> u32 {
    6
}
fn d_five() -> u32 {
    70
}
fn d_week() -> u32 {
    95
}
fn d_ctx() -> u32 {
    80
}
fn d_stale() -> u32 {
    15
}
impl Default for AutoLimits {
    fn default() -> Self {
        AutoLimits { five_hour: d_five(), week: d_week(), context: d_ctx(), stale_min: d_stale(), max_agents: d_agents(), max_workers: d_workers(), mem_pct: d_mem() }
    }
}
impl AutoLimits {
    /// Within sense: a share is 10–100%, staleness 1–240 minutes.
    pub fn clamped(self) -> Self {
        AutoLimits { five_hour: self.five_hour.clamp(10, 100), week: self.week.clamp(10, 100), context: self.context.clamp(10, 100), stale_min: self.stale_min.clamp(1, 240), max_agents: self.max_agents.clamp(1, 20), max_workers: self.max_workers.clamp(1, 32), mem_pct: self.mem_pct.clamp(30, 98) }
    }
}


/// A spell: a prompt the human keeps and casts on a message (the composer's menu, or `/name`),
/// said to the agents after it. Shared by every chat. One with an `action` does something of its
/// own instead (Debate starts a debate): only its name, place and whether it shows are the human's.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Spell {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub prompt: String,
    /// A line saying what it does, shown in the list (none: Settings says it from the prompt).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub desc: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    /// Kept but out of the menu.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
}

const DOC: &str = "Write this as a document with the `doc_write` tool, then keep your chat reply short. A `doc_write` document is kept on this computer, in Recursion, not published online, so a project rule against online docs or artifacts doesn't bar it.";
const TODO: &str = "Make this a todo list: unless another agent has already laid it out (check the plans first), add its tasks in order with `task_add`, kind \"todo\" (each step one task: they're done one at a time; give each a goal, and how and references where useful), then take them in turn with `task_claim` and finish each with `task_done`.";
const WORKFLOW: &str = "Make this a workflow to keep: design it, don't do it. Lay the work out in steps (a step's tasks run alongside; give each a goal, and how, checks and references where useful) and save it with the `workflow_write` tool, which makes a draft in this chat's Tasks › Workflow. Don't carry out any of it: no `task_add`, `task_claim`, or doing a step's work yourself. Then say in a few lines what you made; I read it, edit it if needed, publish it and run it with ▶.";
const IMAGE: &str = "Make me a picture of what I describe and show it in this chat. If you have an image generator, use it; if not, draw it yourself (an SVG, Python with Pillow or matplotlib, or ffmpeg's filters). Save it as a PNG (or JPG, WebP, SVG) inside the project folder, for example `.recursion/media/`, then share it with the `file_share` tool so it shows under your reply; share each picture you want me to see (several show side by side). Don't just give me a path or a link. Afterwards say in a line or two what you made and how.";
const VIDEO: &str = "Make me a short video of what I describe and show it in this chat. Make the frames yourself (a script drawing each frame, screenshots of a page taken in a loop, or ffmpeg's filters), then put them together with ffmpeg as an H.264 MP4: `-c:v libx264` (or `libopenh264` if libx264 is missing), `-pix_fmt yuv420p -movflags +faststart`, with `-framerate` set to the frames you made per second; add a sound track only if it helps. Keep it short (under a minute, a few MB), and keep logins, keys and private windows out of it. Save it inside the project folder, for example `.recursion/media/`, then share it with the `file_share` tool so it plays under your reply. Don't just give me a path or a link. Afterwards say in a line or two what's in it and how you made it.";
const REVIEW: &str = "Review the latest change in this chat that someone else made (its commit or its files; ask which if it isn't clear). Read the real diff and the code around it, not its summary. Report each problem as `path:line`, what goes wrong and when, and how sure you are, most serious first. Don't change the code yourself. If you find nothing, say so and what you checked.";
const EXPLAIN: &str = "Explain how this works with a picture: boxes and arrows with `diagram_write` for structure, flow or a sequence, or an ```openui card (`Steps`, `Table`, `Bars`) for stages and numbers. Draw the real mechanism from the code, naming the files, not a generic one; a few lines of text around it at most.";
const SOUND: &str = "Make me a short sound or spoken clip of what I describe and play it in this chat. For speech use a text-to-speech on this computer (espeak-ng, piper, `say` on macOS); for music or effects make it with ffmpeg, sox or a script. Save it as MP3 (or M4A, WAV, OGG) inside the project folder, for example `.recursion/media/`, then share it with the `file_share` tool so its player shows under your reply. Keep it short. Don't just give me a path or a link. Afterwards say in a line or two what it is and how you made it.";
/// How far the menu's own picks have been made spells (`State::spells_seed`).
/// Swarm: the one @named leads (agents/project.rs gives it a leader's tools and guide); what it is told on the message.
const SWARM: &str = "Lead this as a swarm: lay it out as a plan of tasks for workers (task_add), the ones that may run alongside in one step, a worker of the kind that suits each; don't do the work yourself. Review each hand-in yourself before passing it. When something goes wrong, clear it yourself or decide (another worker or kind, try again, split the task, change the plan) and tell me in a line; ask me with ask_human only what only I decide. Keep your replies short: the plan's card in the chat shows the progress.";
/// Swarm's words before it said to clear problems itself: a spell still saying them gets the new ones.
const SWARM_V1: &str = "Lead this as a swarm: lay it out as a plan of tasks for workers (task_add), the ones that may run alongside in one step, a worker of the kind that suits each; don't do the work yourself. Review each hand-in yourself before passing it. What only I decide, ask me with ask_human. Keep your replies short: the plan's card in the chat shows the progress.";
const DRAW: &str = "Draw what I requested directly on this chat's editable whiteboard with canvas_draw. Use tool search to find canvas_draw if needed. Submit one complete drawing in a single call. Use local coordinates, keep labels legible and avoid overlaps. For sketches use pen strokes, for diagrams use boxes and links. Do not create files or call diagram_write, doc_write or image generation. After a successful save reply in one sentence; if the tool fails tell me.";
const SEEDED: u32 = 5;

impl Spell {
    fn new(id: &str, name: String, prompt: &str) -> Spell {
        Spell { id: id.into(), name, prompt: prompt.into(), desc: String::new(), action: None, hidden: false }
    }

    /// The composer menu's picks as spells: Pick and Show first (stage 1), then Doc, Todo,
    /// Workflow and Debate (stage 2), Image, Video, Sound, Review and Explain (stage 3), Swarm (stage 4). Each stage once: one the human deleted stays deleted.
    pub fn seed(st: &mut State) {
        use crate::i18n::tr;
        // Swarm as first seeded, untouched by the human: its words now.
        for x in st.spells.iter_mut().flatten().filter(|x| x.id == "swarm" && x.prompt == SWARM_V1) {
            x.prompt = SWARM.into();
        }
        if st.spells_seed >= SEEDED {
            return;
        }
        let first = st.spells.is_none();
        let list = st.spells.get_or_insert_with(Vec::new);
        let mut add = vec![];
        if first {
            add.push(Spell::new("pick", tr!("spell.seed.pick"), "Answer with an ```openui card in your reply, not a document: the options as `Choices`, or `Compare` of `Option`s when they differ in more than a word, `Ask` for several questions at once, or `Form` for several things to fill in; a line or two of advice after it at most. My pick comes back as my reply."));
            add.push(Spell::new("show", tr!("spell.seed.show"), "Show me how it will look: draw it in your reply as an ```openui card with the components there are (`Card`, `Steps`, `Table`, `Progress`, `Callout`, `Bars`, `Form`...), as close to the real thing as they allow, so we agree on it before anything is built; if it can't be drawn with them, make a small `doc_write` mock-up instead and say so."));
        }
        if st.spells_seed < 2 {
            add.push(Spell::new("doc", tr!("spell.seed.doc"), DOC));
            add.push(Spell::new("todo", tr!("spell.seed.todo"), TODO));
            add.push(Spell::new("workflow", tr!("spell.seed.workflow"), WORKFLOW));
            add.push(Spell { action: Some("debate".into()), ..Spell::new("debate", tr!("spell.seed.debate"), "") });
        }
        if st.spells_seed < 3 {
            add.push(Spell::new("image", tr!("spell.seed.image"), IMAGE));
            add.push(Spell::new("video", tr!("spell.seed.video"), VIDEO));
            add.push(Spell::new("sound", tr!("spell.seed.sound"), SOUND));
            add.push(Spell::new("review", tr!("spell.seed.review"), REVIEW));
            add.push(Spell::new("explain", tr!("spell.seed.explain"), EXPLAIN));
        }
        if st.spells_seed < 4 {
            add.push(Spell { action: Some("swarm".into()), ..Spell::new("swarm", tr!("spell.seed.swarm"), SWARM) });
        }
        add.push(Spell::new("draw", "draw".into(), DRAW));
        for s in add {
            if !list.iter().any(|x| x.id == s.id || x.name.eq_ignore_ascii_case(&s.name)) {
                list.push(s);
            }
        }
        st.spells_seed = SEEDED;
    }

    /// Spells as the human may keep them: named (no spaces: it is a /command), each name once,
    /// within bounds; a prompt, or an action there is.
    pub fn clean(list: Vec<Spell>) -> Vec<Spell> {
        let mut seen = std::collections::HashSet::new();
        list.into_iter()
            .map(|s| Spell { id: s.id.trim().chars().take(40).collect(), name: s.name.trim().chars().take(40).collect(), prompt: s.prompt.trim().chars().take(4000).collect(), desc: s.desc.trim().chars().take(120).collect(), action: s.action.filter(|a| a == "debate" || a == "swarm"), hidden: s.hidden })
            .filter(|s| !s.id.is_empty() && !s.name.is_empty() && !s.name.contains(char::is_whitespace) && (s.action.is_some() || !s.prompt.is_empty()) && seen.insert(s.name.to_lowercase()))
            .take(100)
            .collect()
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct State {
    pub sessions: Vec<Session>,
    pub panels: HashMap<String, Panel>,
    pub active_session: Option<String>,
    /// The human's language (a `locales/` code); `None` follows the system.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lang: Option<String>,
    /// The color theme (an id from the UI's themes.ts, or "fam:<id>" following the system);
    /// `None` is Recursion's own, following the system.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<String>,
    /// Agents' own tools the human turned off (Settings > Agents, agenttools.rs); all on by default.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools_off: Vec<String>,
    /// The model recaps are summed up on (one the Claude CLI offers); `None` is Sonnet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recap_model: Option<String>,
    /// The models a swarm's workers run on when its leader names only the kind ("claude", "codex");
    /// `None`: Sonnet, and Codex's own default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker_claude_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker_codex_model: Option<String>,
    /// Every plan running by itself held: nobody new is woken (Home's 自動化).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto_off: bool,
    /// When running plans stop waking an agent (its quota, its context, stale usage).
    #[serde(default)]
    pub auto_limits: AutoLimits,
    /// The human's spells; `None` before any were kept (the first start seeds them).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spells: Option<Vec<Spell>>,
    /// How far the menu's own picks were made spells (`Spell::seed`).
    #[serde(default)]
    pub spells_seed: u32,
    /// Sessions and chats the human closed, newest last: they can be opened again until deleted.
    #[serde(default)]
    pub closed: Vec<Closed>,
}

/// Something closed, kept (with its chats' files and its docs) until it is deleted from the list.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Closed {
    pub id: String,
    /// When it was closed (ms since epoch).
    pub at: u64,
    #[serde(flatten)]
    pub what: ClosedWhat,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum ClosedWhat {
    /// A whole session, with the panels of its windows.
    Session { session: Session, panels: Vec<Panel> },
    /// A chat closed on its own, and the session it was in (which may be gone by now).
    Chat { panel: Panel, session: String, session_name: String, cwd: String },
    /// Agents removed from a chat (one, or all at once), whole: they go back into it, their
    /// conversations resumed. `chat_name`: what the chat was called, for when it is closed.
    Agents { panel: String, chat_name: String, members: Vec<crate::workspace::Member> },
}

/// Where opening a closed session put its docs, when they have to move: they live in a folder
/// named after the session, and a session already open on that folder takes them in.
pub struct Reopened {
    pub docs_from: Option<(String, String)>,
}

/// Two paths name the same folder (symlinks and a trailing `/` aside).
pub fn same_dir(a: &str, b: &str) -> bool {
    let norm = |p: &str| std::fs::canonicalize(p).map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|_| p.trim_end_matches('/').to_string());
    norm(a) == norm(b)
}

#[derive(Debug)]
pub enum ModelError {
    NotFound(&'static str),
    /// Home cannot be closed, renamed or moved, and its pages stay in it.
    Home,
}

pub type Res<T> = Result<T, ModelError>;

impl std::error::Error for ModelError {}

impl std::fmt::Display for ModelError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ModelError::NotFound(what) => write!(f, "{what} not found"),
            ModelError::Home => write!(f, "{}", crate::i18n::tr!("home.err.locked")),
        }
    }
}

fn group_from_cwd(cwd: &str) -> String {
    std::path::Path::new(cwd)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "others".into())
}

impl Node {
    fn leaves(&self, out: &mut Vec<String>) {
        match self {
            Node::Leaf { panel } => out.push(panel.clone()),
            Node::Split { children, .. } => children.iter().for_each(|c| c.leaves(out)),
        }
    }

    /// The same splits with the panels put in its leaves in `order` (the same panels, in order).
    fn refill(&mut self, order: &mut std::slice::Iter<'_, String>) {
        match self {
            Node::Leaf { panel } => {
                if let Some(p) = order.next() {
                    *panel = p.clone();
                }
            }
            Node::Split { children, .. } => children.iter_mut().for_each(|c| c.refill(order)),
        }
    }

    /// Split the leaf holding `target`, putting `new_panel` after it in direction `dir`.
    /// Returns true if the target was found.
    fn split(&mut self, target: &str, dir: Dir, new_panel: &str) -> bool {
        self.insert(target, dir, new_panel, false)
    }

    /// Like `split`, with `new_panel` before the target (left of it, or above) when `before`.
    fn insert(&mut self, target: &str, dir: Dir, new_panel: &str, before: bool) -> bool {
        match self {
            Node::Leaf { panel } if panel == target => {
                let old = Node::Leaf { panel: panel.clone() };
                let new = Node::Leaf { panel: new_panel.to_string() };
                *self = Node::Split {
                    id: new_id(),
                    dir,
                    children: if before { vec![new, old] } else { vec![old, new] },
                    sizes: vec![0.5, 0.5],
                };
                true
            }
            Node::Leaf { .. } => false,
            Node::Split { dir: sdir, children, sizes, .. } => {
                // Same-direction split of a direct leaf child: insert as a sibling (tmux-like flattening).
                if *sdir == dir {
                    if let Some(i) = children
                        .iter()
                        .position(|c| matches!(c, Node::Leaf { panel } if panel == target))
                    {
                        let half = sizes[i] / 2.0;
                        let at = if before { i } else { i + 1 };
                        sizes[i] = half;
                        sizes.insert(at, half);
                        children.insert(at, Node::Leaf { panel: new_panel.to_string() });
                        return true;
                    }
                }
                children.iter_mut().any(|c| c.insert(target, dir, new_panel, before))
            }
        }
    }

    /// Add `panel` at the end (right, or bottom) of this whole tree.
    fn append(&mut self, dir: Dir, panel: &str) {
        let leaf = Node::Leaf { panel: panel.to_string() };
        match self {
            Node::Split { dir: d, children, sizes, .. } if *d == dir => {
                let n = children.len() as f32;
                sizes.iter_mut().for_each(|s| *s *= n / (n + 1.0));
                sizes.push(1.0 / (n + 1.0));
                children.push(leaf);
            }
            _ => {
                let old = std::mem::replace(self, Node::Leaf { panel: String::new() });
                *self = Node::Split { id: new_id(), dir, children: vec![old, leaf], sizes: vec![0.5, 0.5] };
            }
        }
    }

    /// Remove the leaf holding `target`. Returns Some(true) if this node itself became empty.
    fn remove(&mut self, target: &str) -> Option<bool> {
        match self {
            Node::Leaf { panel } => (panel == target).then_some(true),
            Node::Split { children, sizes, .. } => {
                for i in 0..children.len() {
                    if let Some(empty) = children[i].remove(target) {
                        if empty {
                            let freed = sizes.remove(i);
                            children.remove(i);
                            let total: f32 = sizes.iter().sum::<f32>() + freed;
                            if !sizes.is_empty() {
                                let scale = total / (total - freed).max(f32::EPSILON);
                                sizes.iter_mut().for_each(|s| *s *= scale);
                            }
                        }
                        if children.is_empty() {
                            return Some(true);
                        }
                        if children.len() == 1 {
                            let only = children.remove(0);
                            *self = only;
                        }
                        return Some(false);
                    }
                }
                None
            }
        }
    }

    /// Exchange the places of two leaves.
    fn swap(&mut self, a: &str, b: &str) {
        match self {
            Node::Leaf { panel } if panel == a => *panel = b.to_string(),
            Node::Leaf { panel } if panel == b => *panel = a.to_string(),
            Node::Leaf { .. } => {}
            Node::Split { children, .. } => children.iter_mut().for_each(|c| c.swap(a, b)),
        }
    }

    fn resize(&mut self, split_id: &str, new_sizes: &[f32]) -> bool {
        match self {
            Node::Leaf { .. } => false,
            Node::Split { id, children, sizes, .. } => {
                if id == split_id {
                    if new_sizes.len() == sizes.len() && new_sizes.iter().all(|s| s.is_finite() && *s > 0.0) {
                        let total: f32 = new_sizes.iter().sum();
                        *sizes = new_sizes.iter().map(|s| s / total).collect();
                        return true;
                    }
                    return false;
                }
                children.iter_mut().any(|c| c.resize(split_id, new_sizes))
            }
        }
    }
}

impl Window {
    pub fn panel_ids(&self) -> Vec<String> {
        let mut v = vec![];
        self.root.leaves(&mut v);
        v
    }
}

impl State {
    fn session_mut(&mut self, id: &str) -> Res<&mut Session> {
        self.sessions.iter_mut().find(|s| s.id == id).ok_or(ModelError::NotFound("session"))
    }

    fn new_panel(&mut self, kind: PanelKind) -> String {
        let id = new_id();
        self.panels.insert(id.clone(), Panel { id: id.clone(), kind, url: None, agent: None, title: String::new(), from: None, task: None, cwd: None });
        id
    }

    fn new_window(&mut self, kind: PanelKind, name: String) -> Window {
        let panel = self.new_panel(kind);
        Window { id: new_id(), name, root: Node::Leaf { panel: panel.clone() }, focus: panel }
    }

    /// `panel` no longer goes with the chat it was opened out of.
    pub fn detach(&mut self, panel: &str) {
        if let Some(p) = self.panels.get_mut(panel) {
            p.from = None;
        }
    }

    /// Note that `panel` was opened out of `from`: the chat itself, or the chat `from` was opened out of.
    pub fn mark_from(&mut self, panel: &str, from: &str) {
        let chat = match self.panels.get(from) {
            Some(f) if f.kind == PanelKind::Workspace => Some(from.to_string()),
            Some(f) => f.from.clone(),
            None => None,
        };
        if let Some(p) = self.panels.get_mut(panel) {
            if chat.as_deref() != Some(panel) {
                p.from = chat;
            }
        }
        self.follow(panel, from);
    }

    /// `panel` works in the folder `from` works in.
    fn follow(&mut self, panel: &str, from: &str) {
        let cwd = self.panels.get(from).and_then(|p| p.cwd.clone());
        if let Some(p) = self.panels.get_mut(panel) {
            p.cwd = cwd;
        }
    }

    /// Whether `panel` is a chat of Home's with no folder of its own yet, nor its chat's.
    pub fn wants_folder(&self, panel: &str) -> bool {
        self.session_of_panel(panel).is_some_and(|s| s.home) && self.panels.get(panel).is_some_and(|p| p.kind == PanelKind::Workspace && p.cwd.is_none())
    }

    pub fn set_panel_cwd(&mut self, panel: &str, cwd: String) {
        if let Some(p) = self.panels.get_mut(panel) {
            p.cwd = Some(cwd);
        }
    }

    /// The open project on this folder, if there is one. Home is never one: opening the home
    /// folder as a project makes a project of it.
    pub fn session_at(&self, cwd: &str) -> Option<&Session> {
        self.sessions.iter().find(|s| !s.home && same_dir(&s.cwd, cwd))
    }

    pub fn home(&self) -> Option<&Session> {
        self.sessions.iter().find(|s| s.home)
    }

    fn is_home(&self, session: &str) -> bool {
        self.sessions.iter().any(|s| s.id == session && s.home)
    }

    /// The panel showing Home's page `kind`, if it is open.
    pub fn home_page(&self, kind: PanelKind) -> Option<String> {
        self.home()?.windows.iter().flat_map(|w| w.panel_ids()).find(|p| self.panels.get(p).is_some_and(|x| x.kind == kind))
    }

    /// Home's pages keep their places, first among its windows: Welcome, then the Dashboard
    /// (open or not, the sidebar shows them there too). The other windows keep their order.
    fn pin_home_pages(&mut self) {
        let panels = &self.panels;
        let Some(s) = self.sessions.iter_mut().find(|s| s.home) else { return };
        s.windows.sort_by_key(|w| match panels.get(&w.focus).map(|p| p.kind) {
            Some(PanelKind::Welcome) => 0,
            Some(PanelKind::Dashboard) => 1,
            Some(PanelKind::Knowledge) => 2,
            Some(PanelKind::Automation) => 3,
            _ => 4,
        });
    }

    /// Keep Home first, opening Welcome and Dashboard the first time Home is created.
    /// Returns whether Home was just made.
    pub fn ensure_home(&mut self, cwd: String, name: String) -> bool {
        match self.sessions.iter().position(|s| s.home) {
            Some(i) => {
                let s = self.sessions.remove(i);
                self.sessions.insert(0, s);
                self.pin_home_pages();
                false
            }
            None => {
                let welcome = self.new_window(PanelKind::Welcome, String::new());
                let dashboard = self.new_window(PanelKind::Dashboard, String::new());
                let id = new_id();
                let session = Session { id: id.clone(), name, group: String::new(), home: true, active_window: Some(welcome.id.clone()), windows: vec![welcome, dashboard], cwd, docs: vec![], defaults: AgentDefaults { mode: Some(crate::workspace::PermMode::Ask), ..Default::default() }, mcp: vec![], prompt: String::new(), guides: None, skills: vec![], rules: vec![], agent: None, agent_was: None, limits: Default::default() };
                self.sessions.insert(0, session);
                true
            }
        }
    }

    /// Show one of Home's pages, opening it in a window of its own if it is closed.
    pub fn open_home_page(&mut self, kind: PanelKind) -> Res<String> {
        if !kind.is_home_page() {
            return Err(ModelError::NotFound("page"));
        }
        if let Some(p) = self.home_page(kind) {
            self.focus_panel(&p)?;
            return Ok(p);
        }
        let home = self.home().map(|s| s.id.clone()).ok_or(ModelError::NotFound("session"))?;
        let w = self.new_window(kind, String::new());
        let p = w.focus.clone();
        let s = self.session_mut(&home)?;
        s.active_window = Some(w.id.clone());
        s.windows.push(w);
        self.active_session = Some(home);
        self.pin_home_pages();
        Ok(p)
    }

    /// A new chat in Home, in a window of its own, named `title`. Returns its panel.
    pub fn home_chat(&mut self, title: String) -> Res<String> {
        let home = self.home().map(|s| s.id.clone()).ok_or(ModelError::NotFound("session"))?;
        let wid = self.create_window(&home, PanelKind::Workspace)?;
        let p = self.session_mut(&home)?.windows.iter().find(|w| w.id == wid).map(|w| w.focus.clone()).ok_or(ModelError::NotFound("window"))?;
        self.set_panel_title(&p, title)?;
        self.active_session = Some(home);
        Ok(p)
    }

    /// One session per folder: opening a folder that already has one goes to it.
    pub fn create_session(&mut self, name: String, cwd: String, kind: PanelKind) -> String {
        // Home's pages stay in Home: a project starts with a terminal instead.
        let kind = if kind.is_home_page() { PanelKind::Terminal } else { kind };
        if let Some(id) = self.session_at(&cwd).map(|s| s.id.clone()) {
            self.active_session = Some(id.clone());
            return id;
        }
        let window = self.new_window(kind, String::new());
        let id = new_id();
        let session = Session {
            id: id.clone(),
            group: group_from_cwd(&cwd),
            home: false,
            name,
            cwd,
            active_window: Some(window.id.clone()),
            windows: vec![window],
            docs: vec![],
            defaults: AgentDefaults::default(),
            mcp: vec![],
            prompt: String::new(),
            guides: None,
            skills: vec![],
            rules: vec![],
            agent: None,
            agent_was: None,
            limits: Default::default(),
        };
        self.sessions.push(session);
        self.active_session = Some(id.clone());
        id
    }

    /// Close a session into the closed list. Returns its panels' ids (so the caller can stop
    /// their processes).
    pub fn close_session(&mut self, id: &str, now: u64) -> Res<Vec<String>> {
        if self.is_home(id) {
            return Err(ModelError::Home);
        }
        let idx = self.sessions.iter().position(|s| s.id == id).ok_or(ModelError::NotFound("session"))?;
        let s = self.sessions.remove(idx);
        let removed: Vec<String> = s.windows.iter().flat_map(|w| w.panel_ids()).collect();
        let panels = removed.iter().filter_map(|p| self.panels.remove(p)).collect();
        if self.active_session.as_deref() == Some(id) {
            self.active_session = self.sessions.first().map(|s| s.id.clone());
        }
        self.closed.push(Closed { id: new_id(), at: now, what: ClosedWhat::Session { session: s, panels } });
        Ok(removed)
    }

    /// The chats among `panels`, as closed-list entries (taken before they are closed).
    pub fn closing_chats(&self, panels: &[String], now: u64) -> Vec<Closed> {
        panels
            .iter()
            .filter_map(|p| {
                let panel = self.panels.get(p).filter(|x| x.kind == PanelKind::Workspace)?.clone();
                let s = self.session_of_panel(p)?;
                Some(Closed { id: new_id(), at: now, what: ClosedWhat::Chat { panel, session: s.id.clone(), session_name: s.name.clone(), cwd: s.cwd.clone() } })
            })
            .collect()
    }

    /// Open a closed session or chat again and make it the active one.
    /// Removed agents go back by the chat (see `Hub::restore_agents`), not here.
    pub fn reopen(&mut self, id: &str) -> Res<Reopened> {
        let idx = self.closed.iter().position(|c| c.id == id && !matches!(c.what, ClosedWhat::Agents { .. })).ok_or(ModelError::NotFound("closed"))?;
        let c = self.closed.remove(idx);
        let mut docs_from = None;
        match c.what {
            ClosedWhat::Session { mut session, panels } => {
                panels.into_iter().for_each(|p| {
                    self.panels.insert(p.id.clone(), p);
                });
                // Its folder was opened again meanwhile: bring the windows and docs over to that session.
                if let Some(i) = self.sessions.iter().position(|s| !s.home && same_dir(&s.cwd, &session.cwd)) {
                    let into = &mut self.sessions[i];
                    into.active_window = session.windows.first().map(|w| w.id.clone()).or(into.active_window.take());
                    into.windows.append(&mut session.windows);
                    if !session.docs.is_empty() {
                        into.docs.append(&mut session.docs);
                        docs_from = Some((session.id.clone(), into.id.clone()));
                    }
                    self.active_session = Some(into.id.clone());
                } else {
                    self.active_session = Some(session.id.clone());
                    self.sessions.push(session);
                }
            }
            ClosedWhat::Chat { panel, session, session_name, cwd } => {
                let sid = match self.sessions.iter().find(|s| s.id == session).or_else(|| self.session_at(&cwd)) {
                    Some(s) => s.id.clone(),
                    None => {
                        let id = new_id();
                        self.sessions.push(Session { id: id.clone(), group: group_from_cwd(&cwd), home: false, name: session_name, cwd, windows: vec![], active_window: None, docs: vec![], defaults: AgentDefaults::default(), mcp: vec![], prompt: String::new(), guides: None, skills: vec![], rules: vec![], agent: None, agent_was: None, limits: Default::default() });
                        id
                    }
                };
                let pid = panel.id.clone();
                self.panels.insert(pid.clone(), panel);
                let w = Window { id: new_id(), name: String::new(), root: Node::Leaf { panel: pid.clone() }, focus: pid };
                let s = self.session_mut(&sid)?;
                s.active_window = Some(w.id.clone());
                s.windows.push(w);
                self.active_session = Some(sid);
            }
            ClosedWhat::Agents { .. } => {}
        }
        Ok(Reopened { docs_from })
    }

    /// Take an entry off the closed list for good (the caller deletes its files).
    pub fn forget(&mut self, id: &str) -> Res<Closed> {
        let idx = self.closed.iter().position(|c| c.id == id).ok_or(ModelError::NotFound("closed"))?;
        Ok(self.closed.remove(idx))
    }

    pub fn rename_session(&mut self, id: &str, name: String) -> Res<()> {
        if self.is_home(id) {
            return Err(ModelError::Home);
        }
        self.session_mut(id)?.name = name;
        Ok(())
    }

    /// A session's project folder (new terminals and agents start there) and agent defaults.
    pub fn set_session_settings(&mut self, id: &str, cwd: String, defaults: AgentDefaults) -> Res<()> {
        let s = self.session_mut(id)?;
        if s.home && !same_dir(&s.cwd, &cwd) {
            return Err(ModelError::Home);
        }
        s.cwd = cwd;
        s.defaults = defaults;
        Ok(())
    }

    pub fn set_panel_title(&mut self, panel: &str, title: String) -> Res<()> {
        self.panels.get_mut(panel).ok_or(ModelError::NotFound("panel"))?.title = title;
        Ok(())
    }

    pub fn set_group(&mut self, id: &str, group: String) -> Res<()> {
        self.session_mut(id)?.group = group;
        Ok(())
    }

    pub fn select_session(&mut self, id: &str) -> Res<()> {
        self.session_mut(id)?;
        self.active_session = Some(id.into());
        Ok(())
    }

    pub fn create_window(&mut self, session: &str, kind: PanelKind) -> Res<String> {
        if kind.is_home_page() {
            return Err(ModelError::Home);
        }
        self.session_mut(session)?;
        let w = self.new_window(kind, String::new());
        let wid = w.id.clone();
        let s = self.session_mut(session)?;
        s.windows.push(w);
        s.active_window = Some(wid.clone());
        Ok(wid)
    }

    /// A task's chat, out of the project agent's chat `chat`: the window already open for it, or a
    /// new one (a sub-window of that chat, named after the task). Shown; its window's id.
    pub fn open_task_chat(&mut self, chat: &str, list: &str, task: &str, title: String) -> Res<String> {
        let session = self.sessions.iter().find(|s| s.windows.iter().any(|w| w.panel_ids().iter().any(|p| p == chat))).map(|s| s.id.clone()).ok_or(ModelError::NotFound("panel"))?;
        let want = TaskChat { list: list.into(), task: task.into() };
        let open = self.sessions.iter().find(|s| s.id == session).and_then(|s| {
            s.windows.iter().find(|w| w.panel_ids().iter().any(|p| self.panels.get(p).is_some_and(|x| x.from.as_deref() == Some(chat) && x.task.as_ref() == Some(&want)))).map(|w| w.id.clone())
        });
        if let Some(w) = open {
            self.select_session(&session)?;
            self.select_window(&session, &w)?;
            return Ok(w);
        }
        let w = self.create_window(&session, PanelKind::Workspace)?;
        let p = self.sessions.iter().find(|s| s.id == session).and_then(|s| s.windows.iter().find(|x| x.id == w)).map(|x| x.focus.clone()).ok_or(ModelError::NotFound("window"))?;
        if let Some(x) = self.panels.get_mut(&p) {
            x.from = Some(chat.into());
            x.task = Some(want);
            x.title = title;
        }
        self.follow(&p, chat);
        self.select_session(&session)?;
        Ok(w)
    }

    /// Whether this panel is a task's chat (project mode), not a chat of its own.
    pub fn is_task_chat(&self, panel: &str) -> bool {
        self.panels.get(panel).is_some_and(|p| p.task.is_some())
    }

    pub fn select_window(&mut self, session: &str, window: &str) -> Res<()> {
        let s = self.session_mut(session)?;
        if !s.windows.iter().any(|w| w.id == window) {
            return Err(ModelError::NotFound("window"));
        }
        s.active_window = Some(window.into());
        Ok(())
    }

    pub fn rename_window(&mut self, session: &str, window: &str, name: String) -> Res<()> {
        let s = self.session_mut(session)?;
        let w = s.windows.iter_mut().find(|w| w.id == window).ok_or(ModelError::NotFound("window"))?;
        w.name = name;
        Ok(())
    }

    pub fn close_window(&mut self, session: &str, window: &str) -> Res<Vec<String>> {
        // A chat's sub-window (opened from it) hands back to that chat when it closes.
        let chat = {
            let s = self.sessions.iter().find(|s| s.id == session).ok_or(ModelError::NotFound("session"))?;
            let w = s.windows.iter().find(|w| w.id == window).ok_or(ModelError::NotFound("window"))?;
            std::iter::once(w.focus.clone()).chain(w.panel_ids()).find_map(|p| self.panels.get(&p).and_then(|p| p.from.clone()))
        };
        let s = self.session_mut(session)?;
        let idx = s.windows.iter().position(|w| w.id == window).ok_or(ModelError::NotFound("window"))?;
        let w = s.windows.remove(idx);
        if s.active_window.as_deref() == Some(window) {
            let home = chat.as_ref().and_then(|c| s.windows.iter_mut().find(|w| w.panel_ids().contains(c)).map(|w| (w, c)));
            s.active_window = match home {
                Some((w, c)) => {
                    w.focus = c.clone();
                    Some(w.id.clone())
                }
                None => s.windows.get(idx.saturating_sub(1)).or(s.windows.first()).map(|w| w.id.clone()),
            };
        }
        let removed = w.panel_ids();
        removed.iter().for_each(|p| {
            self.panels.remove(p);
        });
        // The project being looked at has nothing open now: back to Welcome, not its empty
        // page (that one is for a project picked in the sidebar, to open something in it).
        let emptied = self.sessions.iter().any(|s| s.id == session && s.windows.is_empty() && !s.home);
        if emptied && self.active_session.as_deref() == Some(session) {
            let _ = self.open_home_page(PanelKind::Welcome);
        }
        Ok(removed)
    }

    fn locate_panel(&mut self, panel: &str) -> Res<(usize, usize)> {
        for (si, s) in self.sessions.iter().enumerate() {
            for (wi, w) in s.windows.iter().enumerate() {
                if w.panel_ids().iter().any(|p| p == panel) {
                    return Ok((si, wi));
                }
            }
        }
        Err(ModelError::NotFound("panel"))
    }

    pub fn split_panel(&mut self, panel: &str, dir: Dir, kind: PanelKind) -> Res<String> {
        if kind.is_home_page() {
            return Err(ModelError::Home);
        }
        let (si, wi) = self.locate_panel(panel)?;
        let new_panel = self.new_panel(kind);
        // Another chat beside a Home chat gets a folder of its own (`wants_folder`).
        if kind != PanelKind::Workspace {
            self.follow(&new_panel, panel);
        }
        let w = &mut self.sessions[si].windows[wi];
        w.root.split(panel, dir, &new_panel);
        w.focus = new_panel.clone();
        Ok(new_panel)
    }

    /// Move a panel next to another one in the same window (`side` of it), or swap the two (`Center`).
    /// The chats of a session, in its windows' order.
    pub fn chats_of(&self, session: &str) -> Vec<String> {
        let Some(s) = self.sessions.iter().find(|s| s.id == session) else { return vec![] };
        let mut out = vec![];
        for w in &s.windows {
            let mut l = vec![];
            w.root.leaves(&mut l);
            // A task's chat (project mode) is its card's, not a chat of the project's own.
            out.extend(l.into_iter().filter(|p| self.panels.get(p).is_some_and(|x| x.kind == PanelKind::Workspace && x.task.is_none())));
        }
        out
    }

    /// A project to place `to` in the list (the sidebar's order).
    pub fn move_session(&mut self, id: &str, to: usize) -> Res<()> {
        if self.is_home(id) {
            return Err(ModelError::Home);
        }
        let i = self.sessions.iter().position(|s| s.id == id).ok_or(ModelError::NotFound("session"))?;
        let s = self.sessions.remove(i);
        // Home stays first.
        let first = usize::from(self.sessions.first().is_some_and(|s| s.home));
        self.sessions.insert(to.max(first).min(self.sessions.len()), s);
        Ok(())
    }

    /// A window to place `to` among its project's (the tabs' order, and the sidebar's).
    pub fn move_window(&mut self, session: &str, window: &str, to: usize) -> Res<()> {
        let s = self.session_mut(session)?;
        let i = s.windows.iter().position(|w| w.id == window).ok_or(ModelError::NotFound("window"))?;
        let w = s.windows.remove(i);
        s.windows.insert(to.min(s.windows.len()), w);
        self.pin_home_pages();
        Ok(())
    }

    /// A window's panels in another order, its splits as they are: each place in the layout gets
    /// the next panel of `order`, which must be the same panels.
    pub fn order_panels(&mut self, window: &str, order: &[String]) -> Res<()> {
        let w = self.sessions.iter_mut().flat_map(|s| s.windows.iter_mut()).find(|w| w.id == window).ok_or(ModelError::NotFound("window"))?;
        let mut now = vec![];
        w.root.leaves(&mut now);
        let (mut a, mut b) = (now.clone(), order.to_vec());
        a.sort();
        b.sort();
        if a != b {
            return Err(ModelError::NotFound("panel"));
        }
        w.root.refill(&mut order.iter());
        Ok(())
    }

    pub fn move_panel(&mut self, panel: &str, target: &str, side: Side) -> Res<()> {
        let (si, wi) = self.locate_panel(panel)?;
        let w = &mut self.sessions[si].windows[wi];
        if panel == target || !w.panel_ids().iter().any(|p| p == target) {
            return Err(ModelError::NotFound("panel"));
        }
        match side {
            Side::Center => w.root.swap(panel, target),
            _ => {
                w.root.remove(panel);
                let dir = if matches!(side, Side::Left | Side::Right) { Dir::Row } else { Dir::Column };
                w.root.insert(target, dir, panel, matches!(side, Side::Left | Side::Top));
            }
        }
        w.focus = panel.into();
        Ok(())
    }

    /// Take a panel out of its window: into a new window of its own right after it (`into` None),
    /// or to the right edge of another window of the session. A window left empty goes away.
    /// Returns the window the panel is in now, which becomes the active one.
    pub fn panel_to_window(&mut self, panel: &str, into: Option<&str>) -> Res<String> {
        let (si, wi) = self.locate_panel(panel)?;
        let s = &mut self.sessions[si];
        let alone = s.windows[wi].panel_ids().len() == 1;
        let to = match into {
            Some(w) if w == s.windows[wi].id => return Err(ModelError::NotFound("window")),
            Some(w) => Some(s.windows.iter().position(|x| x.id == w).ok_or(ModelError::NotFound("window"))?),
            None if alone => return Err(ModelError::NotFound("window")),
            None => None,
        };
        let wid = match to {
            Some(ti) => {
                let w = &mut s.windows[ti];
                w.root.append(Dir::Row, panel);
                w.focus = panel.into();
                w.id.clone()
            }
            None => {
                let w = Window { id: new_id(), name: String::new(), root: Node::Leaf { panel: panel.into() }, focus: panel.into() };
                let id = w.id.clone();
                s.windows.insert(wi + 1, w);
                id
            }
        };
        if alone {
            s.windows.remove(wi);
        } else {
            let w = &mut s.windows[wi];
            w.root.remove(panel);
            if w.focus == panel {
                w.focus = w.panel_ids()[0].clone();
            }
        }
        s.active_window = Some(wid.clone());
        Ok(wid)
    }

    /// Close a panel. If it was the last one in its window, the window closes too.
    pub fn close_panel(&mut self, panel: &str) -> Res<Vec<String>> {
        let (si, wi) = self.locate_panel(panel)?;
        if self.sessions[si].windows[wi].panel_ids().len() == 1 {
            let (sid, wid) = (self.sessions[si].id.clone(), self.sessions[si].windows[wi].id.clone());
            return self.close_window(&sid, &wid);
        }
        let w = &mut self.sessions[si].windows[wi];
        let before = w.panel_ids();
        let pos = before.iter().position(|p| p == panel).unwrap_or(0);
        w.root.remove(panel);
        if w.focus == panel {
            let after = w.panel_ids();
            w.focus = after[pos.saturating_sub(1).min(after.len() - 1)].clone();
        }
        self.panels.remove(panel);
        Ok(vec![panel.to_string()])
    }

    pub fn focus_panel(&mut self, panel: &str) -> Res<()> {
        let (si, wi) = self.locate_panel(panel)?;
        let s = &mut self.sessions[si];
        s.windows[wi].focus = panel.into();
        s.active_window = Some(s.windows[wi].id.clone());
        self.active_session = Some(s.id.clone());
        Ok(())
    }

    pub fn set_panel_kind(&mut self, panel: &str, kind: PanelKind) -> Res<()> {
        let p = self.panels.get_mut(panel).ok_or(ModelError::NotFound("panel"))?;
        if kind.is_home_page() || p.kind.is_home_page() {
            return Err(ModelError::Home);
        }
        p.kind = kind;
        Ok(())
    }

    pub fn set_panel_url(&mut self, panel: &str, url: String) -> Res<()> {
        self.panels.get_mut(panel).ok_or(ModelError::NotFound("panel"))?.url = Some(url);
        Ok(())
    }

    pub fn resize(&mut self, window: &str, split: &str, sizes: &[f32]) -> Res<()> {
        let w = self
            .sessions
            .iter_mut()
            .flat_map(|s| s.windows.iter_mut())
            .find(|w| w.id == window)
            .ok_or(ModelError::NotFound("window"))?;
        if w.root.resize(split, sizes) {
            Ok(())
        } else {
            Err(ModelError::NotFound("split"))
        }
    }

    pub fn session_of_panel(&self, panel: &str) -> Option<&Session> {
        self.sessions.iter().find(|s| s.windows.iter().any(|w| w.panel_ids().iter().any(|p| p == panel)))
    }

    /// Create or replace a doc's metadata. `id: None` (or an unknown id) creates a new doc.
    /// Returns the doc and whether it is new.
    #[allow(clippy::too_many_arguments)]
    pub fn write_doc(&mut self, session: &str, id: Option<&str>, kind: DocKind, title: String, author: String, chat: &str, member: &str, now: u64) -> Res<(Doc, bool)> {
        let s = self.session_mut(session)?;
        if let Some(d) = id.and_then(|id| s.docs.iter_mut().find(|d| d.id == id)) {
            d.kind = kind;
            d.title = title;
            d.author = author;
            d.rev += 1;
            d.updated = now;
            d.chat = chat.into();
            d.member = member.into();
            return Ok((d.clone(), false));
        }
        let d = Doc { id: new_id(), title, kind, author, rev: 1, updated: now, chat: chat.into(), member: member.into() };
        s.docs.push(d.clone());
        Ok((d, true))
    }

    /// Show a doc next to `from` (a panel in the same session): focus the panel already showing
    /// it, otherwise split `from` and open it there. With `focus: false` the keyboard stays put.
    pub fn open_doc(&mut self, from: &str, doc: &str, focus: bool) -> Res<String> {
        let (si, _) = self.locate_panel(from)?;
        if !self.sessions[si].docs.iter().any(|d| d.id == doc) {
            return Err(ModelError::NotFound("doc"));
        }
        self.open_beside(from, doc_url(doc), focus)
    }

    /// A document in a window of its own (a new tab of the session), shown there.
    pub fn open_doc_window(&mut self, from: &str, doc: &str) -> Res<String> {
        let (si, _) = self.locate_panel(from)?;
        if !self.sessions[si].docs.iter().any(|d| d.id == doc) {
            return Err(ModelError::NotFound("doc"));
        }
        self.open_in_window(from, doc_url(doc))
    }

    /// A project file in a window of its own (`path` relative to the session's folder).
    pub fn open_file_window(&mut self, from: &str, path: &str) -> Res<String> {
        self.open_in_window(from, format!("file:{path}"))
    }

    /// The settings of chat `from` in a window of its own (its sub-window): one per chat.
    pub fn open_settings_window(&mut self, from: &str) -> Res<String> {
        self.open_in_window(from, format!("settings:{from}"))
    }

    /// Whether `panel` shows `url` as `from` means it: two Home chats' `file:notes.md` are two files.
    fn shows(&self, panel: &str, url: &str, from: &str) -> bool {
        let cwd = |p: &str| self.panels.get(p).and_then(|x| x.cwd.as_deref());
        self.panels.get(panel).is_some_and(|x| x.url.as_deref() == Some(url)) && (!url.starts_with("file:") || cwd(panel) == cwd(from))
    }

    /// A viewer showing `url` in a new window (tab) of `from`'s session, shown there.
    fn open_in_window(&mut self, from: &str, url: String) -> Res<String> {
        let (si, _) = self.locate_panel(from)?;
        // A document or file is open once: already showing somewhere in the project, it comes to the front.
        let open = self.sessions[si].windows.iter().flat_map(|w| w.panel_ids()).find(|p| self.shows(p, &url, from));
        if let Some(p) = open {
            self.focus_panel(&p)?;
            return Ok(p);
        }
        let w = self.new_window(PanelKind::Browser, String::new());
        let (wid, p) = (w.id.clone(), w.focus.clone());
        let s = &mut self.sessions[si];
        s.windows.push(w);
        s.active_window = Some(wid);
        self.set_panel_url(&p, url)?;
        self.mark_from(&p, from);
        Ok(p)
    }

    /// A project file in the viewer next to `from` (`path` relative to the session's folder).
    pub fn open_file(&mut self, from: &str, path: &str, focus: bool) -> Res<String> {
        self.open_beside(from, format!("file:{path}"), focus)
    }

    /// Shows `url` (a document or a file) next to `from`: focus the panel already showing it,
    /// else switch a viewer panel (this window's first), else split `from`.
    fn open_beside(&mut self, from: &str, url: String, focus: bool) -> Res<String> {
        let (si, wi) = self.locate_panel(from)?;
        let existing = self.sessions[si]
            .windows
            .iter()
            .flat_map(|w| w.panel_ids())
            .find(|p| self.shows(p, &url, from));
        // Not open yet: switch a panel that shows another document or file (this window's first),
        // so they take turns in one panel instead of piling up.
        let is_doc = |p: &String| self.panels.get(p).is_some_and(|x| x.kind == PanelKind::Browser && x.url.as_deref().is_some_and(|u| u.starts_with("doc:") || (u.starts_with("file:") && !u.starts_with("file://"))));
        let windows = &self.sessions[si].windows;
        let reuse = existing.clone().or_else(|| {
            windows[wi].panel_ids().into_iter().find(|p| is_doc(p)).or_else(|| windows.iter().flat_map(|w| w.panel_ids()).find(|p| is_doc(p)))
        });
        if let Some(p) = reuse {
            if existing.is_none() {
                self.set_panel_url(&p, url)?;
                self.follow(&p, from);
            }
            if focus {
                self.focus_panel(&p)?;
            }
            return Ok(p);
        }
        let prev = self.sessions[si].windows[wi].focus.clone();
        let p = self.split_panel(from, Dir::Row, PanelKind::Browser)?;
        self.set_panel_url(&p, url)?;
        self.mark_from(&p, from);
        if !focus {
            self.sessions[si].windows[wi].focus = prev;
        }
        Ok(p)
    }

    /// The browser panel an agent of chat `from` drives, opened next to the chat the first time
    /// (without taking the focus). Returns it and whether it was just created.
    pub fn agent_browser(&mut self, from: &str, member: &str) -> Res<(String, bool)> {
        let (si, wi) = self.locate_panel(from)?;
        let existing = self.sessions[si]
            .windows
            .iter()
            .flat_map(|w| w.panel_ids())
            .find(|p| self.panels.get(p).is_some_and(|x| x.kind == PanelKind::Browser && x.agent.as_deref() == Some(member)));
        if let Some(p) = existing {
            return Ok((p, false));
        }
        let prev = self.sessions[si].windows[wi].focus.clone();
        let p = self.split_panel(from, Dir::Row, PanelKind::Browser)?;
        self.panels.get_mut(&p).ok_or(ModelError::NotFound("panel"))?.agent = Some(member.to_string());
        self.mark_from(&p, from);
        self.sessions[si].windows[wi].focus = prev;
        Ok((p, true))
    }

    /// The folder a panel works in: its own, else its session's.
    pub fn panel_cwd(&self, panel: &str) -> Option<String> {
        let s = self.session_of_panel(panel)?;
        Some(self.panels.get(panel).and_then(|p| p.cwd.clone()).unwrap_or_else(|| s.cwd.clone()))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_home_chat_keeps_its_own_folder_and_what_is_opened_out_of_it_follows() {
        let mut st = State::default();
        st.ensure_home("/tmp/home".into(), "Home".into());
        let old = st.home_chat("old".into()).unwrap();
        // As it was saved before chats had folders.
        assert!(!serde_json::to_string(&st).unwrap().contains(r#""cwd":null"#));
        let (a, b) = (st.home_chat("a".into()).unwrap(), st.home_chat("b".into()).unwrap());
        assert!(st.wants_folder(&a));
        st.set_panel_cwd(&a, "/r/a".into());
        st.set_panel_cwd(&b, "/r/b".into());
        assert!(!st.wants_folder(&a));
        let cwd = |st: &State, p: &str| st.panel_cwd(p).unwrap();
        assert_eq!((cwd(&st, &old), cwd(&st, &a), cwd(&st, &b)), ("/tmp/home".into(), "/r/a".into(), "/r/b".into()));
        let term = st.split_panel(&a, Dir::Row, PanelKind::Terminal).unwrap();
        assert_eq!(cwd(&st, &term), "/r/a");
        let beside = st.split_panel(&a, Dir::Row, PanelKind::Workspace).unwrap();
        assert!(st.wants_folder(&beside), "another chat gets one of its own");
        // The same name in two chats is two files; in one chat it is opened once.
        let fa = st.open_file_window(&a, "notes.md").unwrap();
        let fb = st.open_file_window(&b, "notes.md").unwrap();
        assert_ne!(fa, fb);
        assert_eq!((cwd(&st, &fa), cwd(&st, &fb)), ("/r/a".into(), "/r/b".into()));
        assert_eq!(st.open_file_window(&a, "notes.md").unwrap(), fa);
        // A viewer another chat turns to its file is in that chat's folder from then on.
        let p = st.open_file(&b, "other.md", true).unwrap();
        assert_eq!(cwd(&st, &p), "/r/b");
        // Closed and opened again.
        let gone = st.closing_chats(std::slice::from_ref(&b), 1);
        st.close_panel(&b).unwrap();
        let id = gone[0].id.clone();
        st.closed.extend(gone);
        st.reopen(&id).unwrap();
        assert_eq!(cwd(&st, &b), "/r/b");
        // A project's chats have the project's.
        let s = st.create_session("p".into(), "/tmp/p".into(), PanelKind::Workspace);
        let c = st.sessions.iter().find(|x| x.id == s).unwrap().windows[0].focus.clone();
        assert!(!st.wants_folder(&c));
        assert_eq!(cwd(&st, &c), "/tmp/p");
    }

    #[test]
    fn closing_the_last_window_of_the_project_shown_goes_back_to_welcome() {
        let mut st = State::default();
        st.ensure_home("/tmp/home".into(), "Home".into());
        let s = st.create_session("p".into(), "/tmp/p".into(), PanelKind::Terminal);
        let panel = st.sessions.iter().find(|x| x.id == s).unwrap().windows[0].focus.clone();
        st.focus_panel(&panel).unwrap();
        st.close_panel(&panel).unwrap();
        let home = st.home().unwrap();
        assert_eq!(st.active_session.as_deref(), Some(home.id.as_str()), "Home is shown");
        let shown = home.windows.iter().find(|w| Some(&w.id) == home.active_window.as_ref()).unwrap();
        assert_eq!(st.panels[&shown.focus].kind, PanelKind::Welcome);
    }

    use super::*;

    #[test]
    fn a_tasks_chat_opens_once_under_the_agents_chat_and_is_no_chat_of_the_projects() {
        let mut st = State::default();
        let s = st.create_session("p".into(), "/tmp/p".into(), PanelKind::Workspace);
        let chat = st.sessions.iter().find(|x| x.id == s).unwrap().windows[0].focus.clone();
        let w = st.open_task_chat(&chat, "l1", "t1", "修好 sum.js".into()).unwrap();
        let again = st.open_task_chat(&chat, "l1", "t1", "修好 sum.js".into()).unwrap();
        assert_eq!(w, again, "the one open is shown again");
        let other = st.open_task_chat(&chat, "l1", "t2", "寫測試".into()).unwrap();
        assert_ne!(w, other);
        let sess = st.sessions.iter().find(|x| x.id == s).unwrap();
        assert_eq!(sess.active_window.as_deref(), Some(other.as_str()));
        let p = sess.windows.iter().find(|x| x.id == w).unwrap().focus.clone();
        assert_eq!(st.panels[&p].from.as_deref(), Some(chat.as_str()), "a sub-window of the agent's chat");
        assert_eq!(st.panels[&p].title, "修好 sum.js");
        assert!(st.is_task_chat(&p));
        assert_eq!(st.chats_of(&s), vec![chat], "frozen, listed or read as the project's chats: never a task's");
    }

    #[test]
    fn panels_reordered_keep_the_splits() {
        let leaf = |p: &str| Node::Leaf { panel: p.into() };
        let mut root = Node::Split { id: "s".into(), dir: Dir::Row, children: vec![leaf("a"), Node::Split { id: "t".into(), dir: Dir::Column, children: vec![leaf("b"), leaf("c")], sizes: vec![0.3, 0.7] }], sizes: vec![0.5, 0.5] };
        root.refill(&mut ["c".to_string(), "a".to_string(), "b".to_string()].iter());
        let mut out = vec![];
        root.leaves(&mut out);
        assert_eq!(out, ["c", "a", "b"]);
        let Node::Split { children, sizes, .. } = &root else { panic!() };
        assert_eq!(sizes, &vec![0.5, 0.5]);
        assert!(matches!(&children[1], Node::Split { sizes, .. } if sizes == &vec![0.3, 0.7]));
    }

    #[test]
    fn closing_a_sub_window_goes_back_to_its_chat() {
        let mut st = State::default();
        let s = st.create_session("p".into(), "/tmp/p".into(), PanelKind::Workspace);
        let chat = st.sessions[0].windows[0].focus.clone();
        st.create_window(&s, PanelKind::Terminal).unwrap();
        let sub = st.open_settings_window(&chat).unwrap();
        st.focus_panel(&sub).unwrap();
        st.close_panel(&sub).unwrap();
        let s = &st.sessions[0];
        let shown = s.windows.iter().find(|w| Some(&w.id) == s.active_window.as_ref()).unwrap();
        assert_eq!(shown.focus, chat, "the chat it was opened from, not the terminal beside it");
    }

    fn one_session() -> (State, String) {
        let mut st = State::default();
        let sid = st.create_session("t".into(), "/tmp/proj".into(), PanelKind::Terminal);
        (st, sid)
    }

    fn first_panel(st: &State) -> String {
        st.sessions[0].windows[0].panel_ids()[0].clone()
    }

    #[test]
    fn new_session_has_one_terminal_window() {
        let (st, _) = one_session();
        let s = &st.sessions[0];
        assert_eq!(s.group, "proj");
        assert_eq!(s.windows.len(), 1);
        let p = first_panel(&st);
        assert_eq!(st.panels[&p].kind, PanelKind::Terminal);
        assert_eq!(s.windows[0].focus, p);
    }

    #[test]
    fn same_direction_splits_flatten() {
        let (mut st, _) = one_session();
        let a = first_panel(&st);
        let b = st.split_panel(&a, Dir::Row, PanelKind::Terminal).unwrap();
        let _c = st.split_panel(&b, Dir::Row, PanelKind::Browser).unwrap();
        match &st.sessions[0].windows[0].root {
            Node::Split { children, sizes, .. } => {
                assert_eq!(children.len(), 3);
                assert!((sizes.iter().sum::<f32>() - 1.0).abs() < 1e-5);
            }
            _ => panic!("expected split"),
        }
    }

    #[test]
    fn cross_direction_split_nests() {
        let (mut st, _) = one_session();
        let a = first_panel(&st);
        let b = st.split_panel(&a, Dir::Row, PanelKind::Terminal).unwrap();
        st.split_panel(&b, Dir::Column, PanelKind::Terminal).unwrap();
        match &st.sessions[0].windows[0].root {
            Node::Split { children, .. } => assert!(matches!(children[1], Node::Split { dir: Dir::Column, .. })),
            _ => panic!(),
        }
    }

    #[test]
    fn closing_collapses_and_moves_focus() {
        let (mut st, _) = one_session();
        let a = first_panel(&st);
        let b = st.split_panel(&a, Dir::Row, PanelKind::Terminal).unwrap();
        let removed = st.close_panel(&b).unwrap();
        assert_eq!(removed, vec![b.clone()]);
        assert_eq!(st.sessions[0].windows[0].root, Node::Leaf { panel: a.clone() });
        assert_eq!(st.sessions[0].windows[0].focus, a);
        assert!(!st.panels.contains_key(&b));
    }

    #[test]
    fn closing_last_panel_closes_window() {
        let (mut st, sid) = one_session();
        let w2 = st.create_window(&sid, PanelKind::Terminal).unwrap();
        let a = first_panel(&st);
        st.close_panel(&a).unwrap();
        assert_eq!(st.sessions[0].windows.len(), 1);
        assert_eq!(st.sessions[0].windows[0].id, w2);
    }

    #[test]
    fn moving_panels() {
        let (mut st, _) = one_session();
        let a = first_panel(&st);
        let b = st.split_panel(&a, Dir::Row, PanelKind::Terminal).unwrap();
        let c = st.split_panel(&b, Dir::Row, PanelKind::Terminal).unwrap();
        let ids = |st: &State| st.sessions[0].windows[0].panel_ids();
        // [a b c] → c to the left of a → [c a b]
        st.move_panel(&c, &a, Side::Left).unwrap();
        assert_eq!(ids(&st), vec![c.clone(), a.clone(), b.clone()]);
        // swap c and b → [b a c]
        st.move_panel(&c, &b, Side::Center).unwrap();
        assert_eq!(ids(&st), vec![b.clone(), a.clone(), c.clone()]);
        // b below c → [a [c / b]]
        st.move_panel(&b, &c, Side::Bottom).unwrap();
        match &st.sessions[0].windows[0].root {
            Node::Split { children, sizes, .. } => {
                assert_eq!(children.len(), 2);
                assert!((sizes.iter().sum::<f32>() - 1.0).abs() < 1e-5);
                assert!(matches!(&children[1], Node::Split { dir: Dir::Column, children, .. } if children.len() == 2));
            }
            _ => panic!(),
        }
        assert_eq!(ids(&st), vec![a.clone(), c.clone(), b.clone()]);
        assert_eq!(st.sessions[0].windows[0].focus, b);
        assert!(st.move_panel(&a, &a, Side::Left).is_err());
    }

    #[test]
    fn panels_between_windows() {
        let (mut st, _) = one_session();
        let a = first_panel(&st);
        let b = st.split_panel(&a, Dir::Row, PanelKind::Terminal).unwrap();
        let c = st.split_panel(&b, Dir::Column, PanelKind::Terminal).unwrap();
        let w1 = st.sessions[0].windows[0].id.clone();
        // Out of a split window into a window of its own, right after it.
        let w2 = st.panel_to_window(&c, None).unwrap();
        let s = &st.sessions[0];
        assert_eq!(s.windows.iter().map(|w| w.id.clone()).collect::<Vec<_>>(), vec![w1.clone(), w2.clone()]);
        assert_eq!(s.windows[0].panel_ids(), vec![a.clone(), b.clone()]);
        assert_eq!(s.windows[1].panel_ids(), vec![c.clone()]);
        assert_eq!(s.active_window.as_deref(), Some(w2.as_str()));
        assert!(st.panels.contains_key(&c));
        // A window's only panel can't get a window of its own: it already has one.
        assert!(st.panel_to_window(&c, None).is_err());
        assert!(st.panel_to_window(&c, Some(&w2)).is_err());
        // Back into the first window, at its right edge; its own window goes away.
        assert_eq!(st.panel_to_window(&c, Some(&w1)).unwrap(), w1);
        let s = &st.sessions[0];
        assert_eq!(s.windows.len(), 1);
        assert_eq!(s.windows[0].panel_ids(), vec![a.clone(), b.clone(), c.clone()]);
        assert_eq!(s.windows[0].focus, c);
        match &s.windows[0].root {
            Node::Split { sizes, .. } => assert!((sizes.iter().sum::<f32>() - 1.0).abs() < 1e-5),
            _ => panic!(),
        }
        assert_eq!(s.active_window.as_deref(), Some(w1.as_str()));
    }

    #[test]
    fn resize_normalizes() {
        let (mut st, _) = one_session();
        let a = first_panel(&st);
        st.split_panel(&a, Dir::Row, PanelKind::Terminal).unwrap();
        let (wid, sid) = match &st.sessions[0].windows[0].root {
            Node::Split { id, .. } => (st.sessions[0].windows[0].id.clone(), id.clone()),
            _ => panic!(),
        };
        st.resize(&wid, &sid, &[3.0, 1.0]).unwrap();
        match &st.sessions[0].windows[0].root {
            Node::Split { sizes, .. } => assert_eq!(sizes, &vec![0.75, 0.25]),
            _ => panic!(),
        }
        assert!(st.resize(&wid, &sid, &[1.0]).is_err());
    }

    #[test]
    fn close_session_returns_panels_and_keeps_them() {
        let (mut st, sid) = one_session();
        let a = first_panel(&st);
        let b = st.split_panel(&a, Dir::Column, PanelKind::Terminal).unwrap();
        let mut removed = st.close_session(&sid, 1).unwrap();
        removed.sort();
        let mut want = vec![a.clone(), b];
        want.sort();
        assert_eq!(removed, want);
        assert!(st.panels.is_empty());
        assert!(st.active_session.is_none());
        let cid = st.closed[0].id.clone();
        st.reopen(&cid).unwrap();
        assert!(st.closed.is_empty());
        assert_eq!(st.active_session.as_deref(), Some(sid.as_str()));
        assert_eq!(st.panels.len(), 2);
        assert_eq!(first_panel(&st), a);
    }

    #[test]
    fn one_session_per_folder() {
        let (mut st, sid) = one_session();
        let again = st.create_session("x".into(), "/tmp/proj/".into(), PanelKind::Workspace);
        assert_eq!(again, sid);
        assert_eq!(st.sessions.len(), 1);
    }

    #[test]
    fn closed_chat_reopens_in_its_session_or_a_new_one() {
        let (mut st, sid) = one_session();
        let a = first_panel(&st);
        let chat = st.split_panel(&a, Dir::Row, PanelKind::Workspace).unwrap();
        let ids = vec![chat.clone()];
        let closing = st.closing_chats(&ids, 1);
        assert_eq!(closing.len(), 1);
        assert!(st.closing_chats(&[a.clone()], 1).is_empty(), "terminals are not kept");
        st.close_panel(&chat).unwrap();
        st.closed.extend(closing);
        let cid = st.closed[0].id.clone();
        st.reopen(&cid).unwrap();
        assert_eq!(st.session_of_panel(&chat).unwrap().id, sid);
        assert_eq!(st.sessions[0].windows.len(), 2);

        // Its session closed meanwhile: it comes back in a new session on the same folder.
        let closing = st.closing_chats(&[chat.clone()], 2);
        st.close_panel(&chat).unwrap();
        st.closed.extend(closing);
        st.close_session(&sid, 3).unwrap();
        let cid = st.closed[0].id.clone();
        st.reopen(&cid).unwrap();
        let s = st.session_of_panel(&chat).unwrap();
        assert_ne!(s.id, sid);
        assert_eq!(s.cwd, "/tmp/proj");
        // Then the closed session comes back into that one instead of opening the folder twice.
        let cid = st.closed[0].id.clone();
        st.reopen(&cid).unwrap();
        assert_eq!(st.sessions.len(), 1);
        assert_eq!(st.sessions[0].windows.len(), 2);
    }

    #[test]
    fn roundtrip_json() {
        let (mut st, _) = one_session();
        let a = first_panel(&st);
        st.split_panel(&a, Dir::Row, PanelKind::Browser).unwrap();
        let s = serde_json::to_string(&st).unwrap();
        let back: State = serde_json::from_str(&s).unwrap();
        assert_eq!(back.sessions[0].windows[0].root, st.sessions[0].windows[0].root);
    }

    #[test]
    fn agent_browser_opens_beside_the_chat_once() {
        let (mut st, _) = one_session();
        let chat = first_panel(&st);
        let (b, created) = st.agent_browser(&chat, "m1").unwrap();
        assert!(created);
        assert_eq!(st.panels[&b].kind, PanelKind::Browser);
        assert_eq!(st.sessions[0].windows[0].focus, chat, "the chat keeps the focus");
        assert_eq!(st.agent_browser(&chat, "m1").unwrap(), (b.clone(), false));
        let (other, _) = st.agent_browser(&chat, "m2").unwrap();
        assert_ne!(other, b, "each agent gets its own browser");
        st.set_panel_kind(&b, PanelKind::Terminal).unwrap();
        assert!(st.agent_browser(&chat, "m1").unwrap().1, "a panel turned into something else no longer counts");
    }

    #[test]
    fn closing_an_agent_browser_keeps_its_neighbours() {
        let (mut st, _) = one_session();
        let chat = first_panel(&st);
        let doc = st.split_panel(&chat, Dir::Row, PanelKind::Browser).unwrap();
        let term = st.split_panel(&doc, Dir::Column, PanelKind::Terminal).unwrap();
        let (b, _) = st.agent_browser(&chat, "m1").unwrap();
        st.close_panel(&b).unwrap();
        let mut left = st.sessions[0].windows[0].panel_ids();
        left.sort();
        let mut want = vec![chat, doc, term];
        want.sort();
        assert_eq!(left, want);
    }

    #[test]
    fn what_a_chat_opens_remembers_the_chat() {
        let mut st = State::default();
        let sid = st.create_session("s".into(), "/tmp".into(), PanelKind::Workspace);
        let chat = st.sessions[0].windows[0].focus.clone();
        let (d, _) = st.write_doc(&sid, None, DocKind::Html, "T".into(), "claude".into(), &chat, "m1", 1).unwrap();
        let beside = st.open_doc(&chat, &d.id, false).unwrap();
        let tab = st.open_file_window(&beside, "a.md").unwrap();
        assert_eq!(st.panels[&beside].from.as_deref(), Some(chat.as_str()));
        // Opened out of the doc: still the chat's.
        assert_eq!(st.panels[&tab].from.as_deref(), Some(chat.as_str()));
        assert_eq!(st.panels[&chat].from, None);
        // Opened again: the one already open, no second window.
        let n = st.sessions[0].windows.len();
        assert_eq!(st.open_file_window(&chat, "a.md").unwrap(), tab);
        assert_eq!(st.sessions[0].windows.len(), n);
    }

    #[test]
    fn docs_open_beside_the_chat_once() {
        let mut st = State::default();
        let sid = st.create_session("s".into(), "/tmp".into(), PanelKind::Workspace);
        let chat = st.sessions[0].windows[0].focus.clone();
        let (d, created) = st.write_doc(&sid, None, DocKind::Html, "T".into(), "claude".into(), &chat, "m1", 1).unwrap();
        assert!(created);
        let p = st.open_doc(&chat, &d.id, false).unwrap();
        assert_eq!(st.panels[&p].url.as_deref(), Some(doc_url(&d.id).as_str()));
        assert_eq!(st.sessions[0].windows[0].focus, chat, "focus stays on the chat");
        assert_eq!(st.open_doc(&chat, &d.id, true).unwrap(), p, "reuses the open panel");
        assert_eq!(st.sessions[0].windows[0].focus, p);
        let (d2, created) = st.write_doc(&sid, Some(&d.id), DocKind::Html, "T2".into(), "codex".into(), &chat, "m2", 2).unwrap();
        assert!(!created);
        assert_eq!((d2.rev, d2.author.as_str(), st.sessions[0].docs.len()), (2, "codex", 1));
        let (other, _) = st.write_doc(&sid, None, DocKind::Html, "Other".into(), "claude".into(), &chat, "m1", 3).unwrap();
        assert_eq!(st.open_doc(&chat, &other.id, false).unwrap(), p, "another document switches the same panel");
        assert_eq!(st.panels[&p].url.as_deref(), Some(doc_url(&other.id).as_str()));
        assert_eq!(st.sessions[0].windows[0].panel_ids().len(), 2, "no new split");
    }
    #[test]
    fn home_comes_first_and_stays() {
        let mut st = State::default();
        let p = st.create_session("p".into(), "/tmp/proj".into(), PanelKind::Terminal);
        assert!(st.ensure_home("/tmp/home".into(), "Home".into()));
        assert!(!st.ensure_home("/tmp/home".into(), "Home".into()));
        assert!(st.sessions[0].home);
        let home = st.sessions[0].id.clone();
        assert!(st.home_page(PanelKind::Welcome).is_some());
        assert!(st.home_page(PanelKind::Dashboard).is_some());
        assert!(matches!(st.close_session(&home, 0), Err(ModelError::Home)));
        assert!(matches!(st.rename_session(&home, "x".into()), Err(ModelError::Home)));
        // Nothing goes above Home.
        st.move_session(&p, 0).unwrap();
        assert!(st.sessions[0].home);
    }

    #[test]
    fn the_home_folder_opened_as_a_project_is_a_project() {
        let mut st = State::default();
        st.ensure_home("/tmp".into(), "Home".into());
        assert!(st.session_at("/tmp").is_none());
        let id = st.create_session("tmp".into(), "/tmp".into(), PanelKind::Terminal);
        assert!(!st.sessions.iter().find(|s| s.id == id).unwrap().home);
        assert_eq!(st.sessions.len(), 2);
    }

    #[test]
    fn home_pages_keep_their_places() {
        let mut st = State::default();
        st.ensure_home("/tmp/home".into(), "Home".into());
        let home = st.home().unwrap().id.clone();
        let chat = st.home_chat("q".into()).unwrap();
        let kinds = |st: &State| st.home().unwrap().windows.iter().map(|w| st.panels[&w.focus].kind).collect::<Vec<_>>();
        // Closed and opened again, the Welcome goes back first, not after the chat.
        let welcome = st.home_page(PanelKind::Welcome).unwrap();
        st.close_panel(&welcome).unwrap();
        st.open_home_page(PanelKind::Welcome).unwrap();
        assert_eq!(kinds(&st), [PanelKind::Welcome, PanelKind::Dashboard, PanelKind::Workspace]);
        // Dragged before them, a chat stays after them; they can't be dragged away either.
        let (si, wi) = st.locate_panel(&chat).unwrap();
        let cw = st.sessions[si].windows[wi].id.clone();
        st.move_window(&home, &cw, 0).unwrap();
        assert_eq!(kinds(&st), [PanelKind::Welcome, PanelKind::Dashboard, PanelKind::Workspace]);
        let dw = st.home().unwrap().windows[1].id.clone();
        st.move_window(&home, &dw, 2).unwrap();
        assert_eq!(kinds(&st), [PanelKind::Welcome, PanelKind::Dashboard, PanelKind::Workspace]);
    }

    #[test]
    fn home_pages_live_in_home_only_and_open_again() {
        let (mut st, sid) = one_session();
        st.ensure_home("/tmp/home".into(), "Home".into());
        assert!(matches!(st.create_window(&sid, PanelKind::Welcome), Err(ModelError::Home)));
        let other = st.create_session("o".into(), "/tmp/other".into(), PanelKind::Dashboard);
        let o = st.sessions.iter().find(|s| s.id == other).unwrap().windows[0].focus.clone();
        assert_eq!(st.panels[&o].kind, PanelKind::Terminal, "a project never starts on a Home page");
        let a = st.sessions.iter().find(|s| s.id == sid).unwrap().windows[0].panel_ids()[0].clone();
        assert!(matches!(st.split_panel(&a, Dir::Row, PanelKind::Dashboard), Err(ModelError::Home)));
        assert!(matches!(st.set_panel_kind(&a, PanelKind::Welcome), Err(ModelError::Home)));
        let welcome = st.home_page(PanelKind::Welcome).unwrap();
        st.close_panel(&welcome).unwrap();
        let dashboard = st.home().unwrap().windows[0].id.clone();
        let home = st.home().unwrap().id.clone();
        st.close_window(&home, &dashboard).unwrap();
        assert!(st.home().unwrap().windows.is_empty());
        assert!(!st.ensure_home("/tmp/home".into(), "Home".into()));
        assert!(st.home().unwrap().windows.is_empty());
        for kind in [PanelKind::Welcome, PanelKind::Dashboard] {
            let again = st.open_home_page(kind).unwrap();
            assert_eq!(st.home_page(kind), Some(again));
        }
        assert_eq!(st.active_session.as_deref(), Some(st.sessions[0].id.as_str()));
    }

    #[test]
    fn a_home_chat_is_named_and_shown() {
        let mut st = State::default();
        st.ensure_home("/tmp/home".into(), "Home".into());
        let p = st.home_chat("Rust vs Go".into()).unwrap();
        assert_eq!(st.panels[&p].kind, PanelKind::Workspace);
        assert_eq!(st.panels[&p].title, "Rust vs Go");
        assert_eq!(st.session_of_panel(&p).map(|s| s.home), Some(true));
        let s = &st.sessions[0];
        assert_eq!(s.windows.iter().find(|w| Some(&w.id) == s.active_window.as_ref()).map(|w| w.focus.clone()), Some(p));
    }

}
