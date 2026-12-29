import { t } from "./i18n";

/** `welcome`, `dashboard` and `knowledge` are Home's own pages: only in Home, one of each. */
export type PanelKind = "workspace" | "terminal" | "browser" | "welcome" | "dashboard" | "knowledge" | "automation";

export const isHomePage = (k: PanelKind | undefined) => k === "welcome" || k === "dashboard" || k === "knowledge";
export type Dir = "row" | "column";

export type Node =
  | { type: "split"; id: string; dir: Dir; children: Node[]; sizes: number[] }
  | { type: "leaf"; panel: string };

export interface Panel {
  id: string;
  kind: PanelKind;
  url?: string | null;
  /** A chat's own name, from its settings. */
  title?: string;
  /** The chat it was opened from (a doc, file, page or terminal), kept beside it in the sidebar. */
  from?: string;
  /** Project mode: the task this chat is the channel of (a card of the agent chat `from`). */
  task?: { list: string; task: string };
  /** A Home chat's own folder, and that of what was opened out of it; else its session's. */
  cwd?: string;
}

/** Starting values for agents added in a session. */
export interface AgentDefaults {
  kind?: AgentKind;
  claude_model?: string;
  codex_model?: string;
  mode?: PermMode;
}

/** A chat's name, standing rules for its agents, and spending limit. */
export interface ChatSettings {
  name: string;
  rules: string;
  /** An agent whose account used this much (percent) of a usage window sits out; absent = no limit. */
  usage_limit?: number;
  /** This chat's changes to its project's instructions files, MCP servers, Skills and rules (on/off by name). */
  guides?: Record<string, boolean>;
  mcp?: Record<string, boolean>;
  skills?: Record<string, boolean>;
  /** The library's rules (`rules` is the chat's own text). */
  rule_picks?: Record<string, boolean>;
}

export interface Window {
  id: string;
  name: string;
  root: Node;
  focus: string;
}

export interface Session {
  id: string;
  name: string;
  cwd: string;
  group: string;
  /** The built-in Home: chats that belong to no project, and Home's own pages. */
  home?: boolean;
  windows: Window[];
  active_window: string | null;
  docs?: Doc[];
  defaults?: AgentDefaults;
  /** The human's MCP servers this session's agents get. */
  mcp?: string[];
  /** What every agent of the project is told (a chat's rules go above it). */
  prompt?: string;
  /** Guidance files ticked for the agents; absent = not chosen yet (the daemon's defaults). */
  guides?: string[] | null;
  /** Skills and rules of Recursion's library its agents get. */
  skills?: string[];
  rules?: string[];
  /** Project mode: the project agent (its chat and member); the one taken back, kept to carry on. */
  limits?: ProjectLimits;
}

export interface ProjectAgent {
  chat: string;
  member: string;
  since: number;
}

export interface ProjectLimits {
  workers: number;
  per_goal: number;
  quota_left: number;
  kinds?: string[];
  /** What its workers may do without asking (none: as its agent may). */
  worker_mode?: PermMode | null;
}

/** An HTML document an agent wrote for the session; browser panels show it at `doc:<id>`. */
export interface Doc {
  id: string;
  title: string;
  kind?: "html" | "diagram";
  /** The chat panel that wrote it. */
  chat?: string;
  author: string;
  rev: number;
  updated: number;
}

export interface State {
  sessions: Session[];
  panels: Record<string, Panel>;
  active_session: string | null;
  /** The human's language; absent follows the system. */
  lang?: string | null;
  /** The color theme (themes.ts); absent: Recursion's own, following the system. */
  theme?: string | null;
  /** Agents' own tools turned off in Settings > Agents; all on by default. */
  tools_off?: string[];
  /** The model recaps are summed up on; absent: Sonnet. */
  recap_model?: string | null;
  /** The models a swarm's workers run on when its leader names only the kind; absent: Sonnet, Codex's own default. */
  worker_claude_model?: string | null;
  worker_codex_model?: string | null;
  /** Sessions and chats the human closed, newest last; they can be opened again. */
  closed?: Closed[];
  /** The human's spells (Spells.tsx), shared by every chat. */
  spells?: Spell[];
}

/** A prompt the human keeps and casts on a message; `name` is also its /command. */
export type Spell = { id: string; name: string; prompt: string; desc?: string; action?: "debate" | "swarm"; hidden?: boolean };
/** A spell as cast on a message: as it was then. */
export type SpellUse = { name: string; prompt: string };

export type Closed = { id: string; at: number } & (
  | { kind: "session"; session: Session; panels: Panel[] }
  | { kind: "chat"; panel: Panel; session: string; session_name: string; cwd: string }
  /** Agents removed from a chat, to put back into it (while it is open). */
  | { kind: "agents"; panel: string; chat_name: string; members: Member[] }
);

export interface TermInfo {
  alive: boolean;
  fg: string | null;
}

export type Cmd =
  | { t: "session_create"; name: string; cwd: string; kind?: PanelKind }
  | { t: "home_page"; kind: "welcome" | "dashboard" | "knowledge" | "automation" }
  | { t: "ws_typing"; panel: string }
  | { t: "home_chat"; text: string; agents: { kind: AgentKind; alias: string; account?: string | null }[]; rid: string; images?: { data: string; mime: string }[] }
  | { t: "recent_chats" }
  | { t: "usage_report"; days: number; session?: string | null; tz: number }
  | { t: "stats_report"; days: number; session?: string | null; tz: number; runs: string }
  | { t: "stats_view"; kind: string; name: string }
  | { t: "git_report"; days: number; tz: number }
  | { t: "worktree_release"; repo: string; path: string }
  | { t: "worktree_prune"; repo: string }
  | { t: "worktree_clean_build"; repo: string; path: string }
  | { t: "worktree_lock"; repo: string; path: string; on: boolean }
  | { t: "session_close"; session: string }
  | { t: "closed_reopen"; id: string }
  | { t: "mcp_list" }
  | { t: "mcp_save"; name: string; old?: string; server: { command?: string; args?: string[]; env?: Record<string, string | null>; url?: string; headers?: Record<string, string | null>; sse?: boolean } }
  | { t: "mcp_remove"; name: string }
  | { t: "mcp_import"; picks: [string, string][] }
  | { t: "mcp_test"; name: string }
  | { t: "closed_delete"; id: string }
  | { t: "session_rename"; session: string; name: string }
  | { t: "session_group"; session: string; group: string }
  | { t: "session_select"; session: string }
  | { t: "window_create"; session: string; kind?: PanelKind; from?: string }
  | { t: "window_select"; session: string; window: string }
  | { t: "window_rename"; session: string; window: string; name: string }
  | { t: "panel_rename"; panel: string; name: string }
  | { t: "window_close"; session: string; window: string }
  | { t: "panel_split"; panel: string; dir: Dir; kind?: PanelKind }
  | { t: "panel_move"; panel: string; target: string; side: "left" | "right" | "top" | "bottom" | "center" }
  | { t: "panel_to_window"; panel: string; window: string | null }
  | { t: "panel_detach"; panel: string }
  | { t: "panel_close"; panel: string }
  | { t: "panel_focus"; panel: string }
  | { t: "panel_kind"; panel: string; kind: PanelKind }
  | { t: "panel_url"; panel: string; url: string }
  | { t: "layout_resize"; window: string; split: string; sizes: number[] }
  | { t: "term_attach"; panel: string; cols: number; rows: number }
  | { t: "term_input"; panel: string; data: string }
  | { t: "term_resize"; panel: string; cols: number; rows: number }
  | { t: "term_restart"; panel: string; cols: number; rows: number }
  | { t: "ws_attach"; panel: string }
  | { t: "ws_messages"; panel: string; before?: number; from?: number; around?: string; limit?: number }
  | { t: "ws_add_agent"; panel: string; kind: AgentKind; alias: string; model?: string | null; account?: string | null; mode: PermMode }
  | { t: "ws_set_mode"; panel: string; member: string; mode: PermMode }
  | { t: "set_lang"; lang: string | null }
  | { t: "set_theme"; theme: string | null }
  | { t: "set_tools_off"; off: string[] }
  | { t: "ws_translate"; panel: string; msg: string; quote: string }
  | { t: "ws_untranslate"; panel: string; msg: string; quote: string }
  | { t: "ws_translate_sentences"; panel: string; msg: string; to: "en" | "zh-TW"; sentences: string[] }
  | { t: "session_settings"; session: string; cwd: string; defaults: AgentDefaults; mcp?: string[]; prompt?: string; guides?: string[]; skills?: string[]; rules?: string[] }
  | { t: "library_list"; kind: "skill" | "rule" }
  | { t: "chat_layers"; session: string }
  | { t: "layer_clear"; panel: string; member?: string; field: "guides" | "mcp" | "skills" | "rule_picks"; names: string[] }
  | { t: "layer_set"; panel: string; member?: string; field: "guides" | "mcp" | "skills" | "rule_picks"; set: Record<string, boolean> }
  | { t: "library_import"; kind: "skill" | "rule"; paths: string[]; own?: boolean }
  | { t: "library_folder"; kind: "skill" | "rule"; path: string }
  | { t: "dir_list"; req: string; path: string; hidden: boolean; files: boolean }
  | { t: "library_write"; kind: "skill" | "rule"; name: string; description: string; body: string; new?: boolean }
  | { t: "library_remove"; kind: "skill" | "rule"; name: string }
  | { t: "library_repo_add"; url: string; branch?: string }
  | { t: "library_repo_check" }
  | { t: "library_repo_remove"; repo: string }
  | { t: "library_repo_scan"; repo: string }
  | { t: "library_repo_apply"; repo: string; picks: { path: string; on: boolean }[]; index: string[] }
  | { t: "library_read"; kind: "skill" | "rule"; name: string | null; path: string | null }
  | { t: "guides_list"; session: string }
  | { t: "agent_info"; panel: string; member: string }
  | { t: "guide_read"; session: string; path: string }
  | { t: "ws_settings"; panel: string; settings: ChatSettings }
  | { t: "ws_compact"; panel: string; member: string }
  | { t: "accounts_list" }
  | { t: "accounts_refresh" }
  | { t: "daemon_info" }
  | { t: "daemon_restart" }
  | { t: "account_create"; kind: AgentKind; name?: string }
  | { t: "server_save"; account?: string | null; name: string; url: string; key?: string | null }
  | { t: "server_test"; url: string; key?: string | null; account?: string | null; rid: string }
  | { t: "server_models"; account: string }
  | { t: "account_adopt"; kind: AgentKind }
  | { t: "logins_detect" }
  | { t: "cli_status"; fresh?: boolean }
  | { t: "cli_install"; kind: AgentKind }
  | { t: "setup_close"; panel: string }
  | { t: "account_login"; account: string }
  | { t: "account_rename"; account: string; name: string }
  | { t: "account_remove"; account: string }
  | { t: "ws_remove_agent"; panel: string; member: string }
  | { t: "ws_rename_agent"; panel: string; member: string; alias: string }
  | { t: "ws_remove_all_agents"; panel: string }
  | { t: "session_move"; session: string; to: number }
  | { t: "window_move"; session: string; window: string; to: number }
  | { t: "panel_order"; window: string; panels: string[] }
  | { t: "ws_move_agent"; panel: string; member: string; to: number }
  | { t: "ws_agent_settings"; panel: string; member: string; alias: string; model: string | null; effort: string | null; prompt: string; mode: PermMode; guides: Record<string, boolean>; mcp: Record<string, boolean>; skills: Record<string, boolean>; rule_picks: Record<string, boolean> }
  | { t: "msg_rate"; panel: string; msg: string; up?: boolean; note?: string }
  | { t: "msg_redo"; panel: string; msg: string }
  | { t: "ws_send"; panel: string; text: string; reply_to?: string; reply_quote?: string; files?: string[]; refs?: OutputRef[]; asks?: Ask[]; skill?: string; spells?: SpellUse[]; sel?: CodeSel; sels?: CodeSel[]; doubts?: number[]; swarm?: string }
  | { t: "files_list"; panel: string }
  | { t: "ws_skills"; panel: string }
  | { t: "recap_clear"; panel: string; upto?: number; summarize?: boolean; compact?: boolean }
  | { t: "recap_summarize"; panel: string; id: number; writer?: string }
  | { t: "recap_save"; panel: string; id: number; draft: import("./recaps").RecapDraft }
  | { t: "recap_hide"; panel: string; id: number; hidden: boolean }
  | { t: "recap_delete"; panel: string; id: number }
  | { t: "recap_restore"; panel: string; id: number }
  | { t: "set_recap_model"; model: string | null }
  | { t: "set_worker_model"; kind: "claude" | "codex"; model: string | null }
  | { t: "set_spells"; spells: Spell[] }
  | { t: "recap_cancel"; panel: string }
  | { t: "recap_summarize_all"; panel: string }
  | { t: "recap_index"; panel: string }
  | { t: "doubt_mark"; panel: string; msg: string; quote?: string; note: string }
  | { t: "doubt_clear"; panel: string; msg: string }
  | { t: "decisions"; project: string; chat: string }
  | { t: "decisions_sort"; project: string; chat: string }
  | { t: "decisions_offer"; project: string; chat: string; id: string; take: boolean }
  | { t: "decisions_proposal"; project: string; chat: string; ids: string[] }
  | { t: "decisions_undo"; project: string; chat: string; batch: string }
  | { t: "decisions_set"; project: string; chat: string; id: string; status: string | null; by: string | null }
  | { t: "recap_messages"; panel: string; id: number }
  | { t: "knowledge_list" }
  | { t: "canvas"; ticket?: string; error?: string; panel: string; request: string; save?: { rev: number; items: unknown[]; png: string } }
  | { t: "memory_list"; project: string }
  | { t: "memory_stats"; project: string | null }
  | { t: "lesson_set"; project: string; id: string; off?: string; delete?: boolean }
  | { t: "memory_tidy"; project: string }
  | { t: "knowledge_save"; item: import("./knowledgeStore").KItem; secrets?: Record<string, string> }
  | { t: "knowledge_restore"; ids: string[] }
  | { t: "knowledge_purge"; ids: string[] }
  | { t: "knowledge_secret"; id: string; key: string }
  | { t: "knowledge_rules"; rules: import("./knowledgeStore").KRules }
  | { t: "knowledge_decide"; panel: string; msg: string; approve: boolean; item?: import("./knowledgeStore").KItem; secrets?: Record<string, string> }
  | { t: "knowledge_move"; ids: string[]; group: string }
  | { t: "knowledge_archive"; ids: string[]; archived: boolean }
  | { t: "knowledge_delete"; ids: string[] }
  | { t: "knowledge_verify"; id: string }
  | { t: "knowledge_scope"; project: string; groups: string[] }
  | { t: "knowledge_refs"; panel: string; add?: { id: string; v: number }[]; remove?: string[] }
  | { t: "knowledge_history"; id: string }
  | { t: "knowledge_recap_messages"; panel: string; project: string; id: number }
  | { t: "recap_find"; panel: string; msg: string }
  | { t: "ws_unqueue"; panel: string; msg: string }
  | { t: "file_get"; panel: string; path: string }
  | { t: "file_thumb"; panel: string; path: string; px: number }
  | { t: "file_ticket"; panel: string; path: string }
  | { t: "file_open"; panel: string; path: string }
  | { t: "file_open_window"; panel: string; path: string }
  | { t: "files_grant"; panel: string; paths: string[] }
  | { t: "image_paste"; panel: string; data: string; mime: string }
  | { t: "ws_stop_agent"; panel: string; member: string }
  | { t: "ws_parallel"; panel: string; on: boolean }
  | { t: "ws_mute"; panel: string; member?: string; on: boolean }
  | { t: "editor_open"; panel: string; path: string; line: number; editor: "nvim" | "vscode" }
  | { t: "changes_read"; panel: string; id: string }
  | { t: "git_diff_read"; panel: string; path: string; base?: string }
  | { t: "poll_create"; panel: string; question: string; description: string; options: string[]; vote?: number | null }
  | { t: "poll_vote"; panel: string; poll: string; option: number }
  | { t: "poll_close"; panel: string; poll: string }
  | { t: "todo_list_create"; panel: string; name: string; kind: PlanKind }
  | { t: "todo_list_rename"; panel: string; list: string; name: string }
  | { t: "todo_list_remove"; panel: string; list: string }
  | { t: "todo_add"; panel: string; list: string; text: string; detach?: boolean }
  | { t: "todo_update"; panel: string; list: string; id: string; text?: string; detach?: boolean; goal?: string; note?: string; refs?: string; result?: string; assign?: "anyone" | { member: string } | { role: string }; rel?: "any" | "same" | "other" }
  | { t: "todo_group" | "todo_ungroup" | "todo_remove"; panel: string; list: string; ids: string[] }
  | { t: "todo_ignore"; panel: string; list: string; id: string }
  | { t: "todo_tick"; panel: string; list: string; ids: string[]; done: boolean }
  | { t: "todo_archive"; panel: string; list: string; ids: string[]; put: boolean; index?: number }
  | { t: "todo_hold"; panel: string; list: string; id: string; on: boolean }
  | { t: "plan_auto"; panel: string; list: string; on: boolean }
  | { t: "plan_task_resume"; panel: string; list: string; id: string }
  | { t: "plan_task_redo"; panel: string; list: string; id: string }
  | { t: "ws_member_roles"; panel: string; member: string; roles: string[] }
  | { t: "role_save"; panel: string; role: unknown; scope: string }
  | { t: "role_delete"; panel: string; id: string }
  | { t: "run_files"; panel: string; plan: string }
  | { t: "auto_limits"; limits: AutoLimits }
  | { t: "project_limits_set"; session: string; limits: ProjectLimits }
  | { t: "task_answer"; panel: string; list: string; id: string; choice: number }
  | { t: "task_chat_open"; panel: string; list: string; task: string }
  | { t: "sys_mem" }
  | { t: "check_try"; panel: string; cmd: string }
  | { t: "rule_try"; panel: string; code: string; workflow?: string; script?: boolean }
  | { t: "plan_check_allow"; panel: string; list: string; id: string }
  | { t: "workflow_list"; panel: string }
  | { t: "auto_overview" }
  | { t: "auto_off"; off: boolean }
  | { t: "workflow_save"; panel: string; id?: string; scope: string; name: string; note: string; steps: import("./workflowStore").Spec[][]; timeout_m?: number; kind?: string; rounds?: number; max_agents?: number; sources?: import("./workflowStore").Sources }
  | { t: "workflow_publish"; panel: string; id: string; edited?: { name: string; note: string; steps: import("./workflowStore").Spec[][]; timeout_m?: number; max_agents?: number; sources?: import("./workflowStore").Sources } }
  | { t: "trigger_set"; panel: string; id: string; trigger: import("./workflowStore").Trigger }
  | { t: "trigger_delete"; panel: string; id: string; trigger: string }
  | { t: "trigger_run_now"; panel: string; id: string; trigger: string }
  | { t: "plan_gate"; panel: string; list: string; id: string; pass: boolean; note?: string }
  | { t: "plan_task_assign"; panel: string; list: string; id: string; assign: import("./workflowStore").Assign }
  | { t: "workflow_discard"; panel: string; id: string }
  | { t: "workflow_delete"; panel: string; id: string }
  | { t: "workflow_pin"; panel: string; id: string; on: boolean }
  | { t: "plan_task_skip"; panel: string; list: string; id: string }
  | { t: "plan_end"; panel: string; list: string }
  | { t: "workflow_run"; panel: string; id: string; card?: { list: string; item: string }; vars?: Record<string, string>; debate?: { topic: string; debaters: string[]; moderator: string; picks?: string[]; mod_pick?: string }; tweak?: RunTweak }
  | { t: "todo_move"; panel: string; list: string; id: string; index: number }
  | { t: "todo_place"; panel: string; list: string; id: string; step: number; into?: number }
  | { t: "ws_perm"; request_id: string; decision: "allow" | "always" | "deny" }
  | { t: "ws_stop"; panel: string }
  | { t: "ws_send_now"; panel: string }
  | { t: "ws_rewind"; panel: string; msg: string; text: string; files: string[]; refs: OutputRef[]; asks?: Ask[]; skill?: string; spells?: SpellUse[] }
  | { t: "models_list"; kind: AgentKind; refresh?: boolean }
  | { t: "doc_open"; panel: string; doc: string }
  | { t: "doc_open_window"; panel: string; doc: string }
  | { t: "settings_open_window"; panel: string }
  | { t: "artifact_open"; panel: string; artifact: string }
  | { t: "output_remove"; panel: string; id: string }
  | { t: "ws_roster" }
  | { t: "thread_open"; panel: string; msg: string; quote: string; text: string }
  | { t: "thread_send"; panel: string; thread: string; text: string }
  | { t: "thread_rewind"; panel: string; thread: string; at: number; text: string }
  | { t: "thread_bring"; panel: string; thread: string }
  | { t: "doc_get"; session: string; doc: string }
  | { t: "doc_action"; session: string; doc: string; action: "reply" | "prompt"; data: string }
  | { t: "browser_host" }
  | { t: "browse_result"; id: number; ok: boolean; result?: unknown; error?: string };

export type AgentKind = "claude" | "codex" | "acp";

export type MemberStatus = "idle" | "starting" | "thinking" | "waiting_permission" | "compacting";

/** How much an agent may do without asking. */
export type PermMode = "ask" | "edits" | "auto";
export const PERM_MODES: { id: PermMode; label: string; hint: string }[] = [
  { id: "ask", get label() { return t("perm.ask"); }, get hint() { return t("perm.ask.hint"); } },
  { id: "edits", get label() { return t("perm.edits"); }, get hint() { return t("perm.edits.hint"); } },
  { id: "auto", get label() { return t("perm.auto"); }, get hint() { return t("perm.auto.hint"); } },
];

export interface Member {
  id: string;
  kind: AgentKind;
  alias: string;
  mode?: PermMode;
  model?: string | null;
  /** How hard it thinks, in its CLI's words; absent = the CLI's default. */
  effort?: string | null;
  /** The effort its CLI says it last ran with. */
  running_effort?: string | null;
  /** The human's rules for this agent alone. */
  prompt?: string;
  /** Its own changes to its chat's instructions files, MCP servers, Skills and rules. */
  guides?: Record<string, boolean>;
  mcp?: Record<string, boolean>;
  skills?: Record<string, boolean>;
  rule_picks?: Record<string, boolean>;
  /** The roles it holds in this chat (ids). */
  roles?: string[];
  /** While waiting for the human's permission: what for. */
  waiting_for?: string | null;
  /** The `seq` of its latest reply (see seen.ts). */
  replied?: number;
  /** When it last replied (ms). */
  replied_at?: number;
  /** When its status last changed (ms). */
  status_at?: number;
  /** When it last went from idle to busy (ms). */
  busy_at?: number;
  /** What the CLI says it runs: `model`, or its own default when none was picked. */
  running_model?: string | null;
  /** Account id; absent = the default account of its kind. */
  account?: string | null;
  cli_session_id?: string | null;
  cost_usd: number;
  status: MemberStatus;
  usage: Record<string, number>;
  context_used?: number;
  /** Since a compaction, `context_used` is an estimate (0: not known) until its next reply. */
  context_estimated?: boolean;
  context_window?: number;
  /** Claude's background work still running after its turn ended: it wakes itself when one finishes. */
  bg_tasks?: BgTask[];
  /** Muted by the human: it doesn't speak in the chat, only does a run's tasks. */
  muted?: boolean;
  /** Added for one workflow run (its plan id): it knows nothing of the chat and leaves when the run is over. */
  temp_run?: string;
  /** A project's worker: added for this one task (its id). */
  temp_task?: string;
}

export interface BgTask {
  id: string;
  /** Claude's task_type: local_bash, local_agent, … */
  kind: string;
  description: string;
}

/** One login of a CLI (see accounts.rs). The default one of each kind is the CLI's own. */
export interface Account {
  id: string;
  kind: AgentKind;
  name: string;
  email?: string | null;
  plan?: string | null;
  logged_in: boolean;
  usage: Record<string, number>;
  usage_at: number;
  /** When each window resets, seconds since epoch. */
  resets?: Record<string, number>;
  /** Logged in, but the provider turned the login down since (see accounts.rs). */
  expired?: { at: number; why: string } | null;
  /** A local model server (kind "acp"): its address, how many models it offered when last asked, or why it could not be reached. */
  url?: string | null;
  models?: number | null;
  error?: string | null;
}

/** A model a local server offers; oMLX also says whether it is in memory and how big it is. */
export type ServerModel = { id: string; loaded?: boolean; size?: number };

export type PermState = "pending" | "allowed" | "always_allowed" | "denied";

/** Tokens one agent turn used; `input` includes `cached`. Codex has no price. */
export interface TurnUsage {
  input: number;
  cached: number;
  output: number;
  cost_usd?: number;
  /** When the turn was handed to the agent, and when it ended (ms since epoch). */
  started?: number;
  ended?: number;
}

/** A message a doc page sent in the human's name (`recursion.reply` / `sendPrompt`). */
export interface DocVia {
  doc: string;
  title: string;
  data: string;
}

/** The message a human message answers, as it read when sent. `from` is "you" or a member id. */
/** One of the chat's outputs a human message points at. */
export interface OutputRef {
  kind: "doc" | "diagram" | "page" | "file" | "poll" | "todo" | "thread" | "recap" | "knowledge" | "workflow" | "wiki";
  /** The artifact's, poll's, thread's or todo list's id. */
  id: string;
  /** A todo item's id, when it is one item of the list. */
  item?: string;
  /** Its title when sent. */
  title: string;
}

/** 👍 (up) or 👎 on an agent's answer; a 👍 is put in the Wiki (`state`, the entries it made in `ids`). */
export type Rating = { msg: string; up: boolean; note?: string; time: number; state?: "working" | "done" | "failed"; ids?: string[]; error?: string };

export interface ReplyRef {
  msg: string;
  from: string;
  text: string;
  /** The part of it selected and answered (absent: the whole message). */
  quote?: string;
}

/** What the human asked the agents to make of a message (the composer's menu). */
export type Ask = "doc" | "todo" | "workflow" | "nvim" | "vscode" | "redo" | "pick" | "show";

/** A file an agent changed in a turn (changes.rs): lines added and removed. */
export type ChangedFile = { path: string; add: number; del: number; new?: boolean; gone?: boolean };
/** Code selected in the human's editor, sent with a message: a tag in the chat, the whole to the agents. */
export type CodeSel = { file: string; from: number; to: number; func?: string; ft?: string; text: string };
/** What a subagent did under the call that started it (Claude's Agent, Codex's spawn): its tool calls
 * counted, its last words (its report), kept out of the chat. */
export type Sub = { tools: number; report?: string; done: boolean };

/** One thing an agent means to do in its turn. */
export type TodoStep = { text: string; state: "todo" | "doing" | "done" };
/** One stretch of an agent's thinking, summed up by its CLI (ms since epoch). */
export type ThinkStep = { text: string; start: number; end?: number };

/** A part of a message translated for the human (empty text: being made). */
export type Translation = { quote: string; text: string; failed?: boolean };
/** A whole message translated sentence by sentence (its 文A button): `dst[i]` is `src[i]`'s translation. */
export type Bilingual = { to: "en" | "zh-TW"; src: string[]; dst: string[]; making?: boolean; error?: string };
export type Msg = { id: string; ts: number; from: string; seq: number; to?: string[]; parallel?: boolean; streaming: boolean; turn?: boolean; via?: DocVia; from_thread?: { thread: string; num: number }; reply_to?: ReplyRef; replies?: ReplyRef[]; files?: string[]; refs?: OutputRef[]; asks?: Ask[]; spells?: SpellUse[]; skill?: string; sel?: CodeSel; sels?: CodeSel[]; translations?: Translation[]; bilingual?: Bilingual[]; usage?: TurnUsage; run?: { plan: string; task: string; ask?: boolean } } & (
  | { kind: "text"; text: string }
  | { kind: "tool"; tool_use_id: string; name: string; summary: string; detail: string; result?: string | null; is_error: boolean; sub?: Sub; ended?: number }
  | { kind: "permission"; request_id: string; tool: string; summary: string; detail: string; state: PermState }
  | { kind: "system"; text: string }
  /** What a plan running by itself did; `woke`: the member it woke (it was told `brief`). */
  | { kind: "run"; plan: string; task?: string; text: string; woke?: string; brief?: string }
  | { kind: "changes"; changes: string; changed: ChangedFile[] }
  /** What the agent means to do in its turn, updated in place as it ticks it off. */
  | { kind: "todo"; todos: TodoStep[] }
  /** What the agent thought in its turn (shown only, never given to the agents); `live`: thinking now. */
  | { kind: "think"; steps: ThinkStep[]; live?: boolean }
  | { kind: "error"; text: string }
  | { kind: "guard"; text: string; resolved: boolean }
  | { kind: "relogin"; account: string; name: string; text: string; resolved: boolean }
  | { kind: "doc"; doc: string; title: string; updated: boolean }
  | { kind: "poll"; poll: string }
  | { kind: "poll_closed"; poll: string }
  | { kind: "knowledge"; change: import("./knowledgeStore").KChange }
);

export interface Vote {
  /** "you" or a member id. */
  voter: string;
  option: number;
  reason: string;
  ts: number;
}

export type TaskState = "todo" | "doing" | "review" | "done" | "failed" | "waiting";

/** What happened to a task, logged by Recursion as it happened. */
export interface TaskEvent {
  at: number;
  /** "you" or a member id. */
  by: string;
  what: "claim" | "done" | "fail" | "release" | "ignore" | "interrupted" | "check" | "checking" | "check_failed" | "allow" | "remind" | "wait" | "permission" | "proposal" | "decided" | "resume" | (string & {});
  /** The chat message it happened by. */
  msg?: string;
}

/** A task of a plan (a todo list). Next to each other with the same non-zero `group`, tasks are
 *  one step, run alongside; `detach`: the next step doesn't wait for it. */
/** When running plans stop waking an agent (%, and minutes for stale usage). */
export type AutoLimits = { five_hour: number; week: number; context: number; stale_min: number; max_agents?: number; max_workers?: number; mem_pct?: number };

export interface Task {
  id: string;
  num: number;
  text: string;
  group?: number;
  detach?: boolean;
  /** The card, in Markdown: what for, how (`note`), what to look at, what came of it. */
  goal?: string;
  note?: string;
  refs?: string;
  /** A run's step: files it is to make in the run's folder, and those its agent said it made. */
  outputs?: string[];
  files?: string[];
  /** What its agents' turns cost while they held it. */
  spent?: { turns: number; input: number; cached?: number; output: number; cost_usd: number; ms: number };
  /** A run's step that may send it back: to which step (0 the first), at most, how often so far. */
  back_to?: number;
  back_max?: number;
  backs?: number;
  /** What came of it in the rounds before its run was sent back (oldest first). */
  rounds?: { n: number; result: string; by?: string; at: number; why?: string; files?: string[] }[];
  knowledge?: string[];
  result?: string;
  /** Why it failed. */
  error?: string;
  ignored?: { by: string; why?: string };
  log?: TaskEvent[];
  state: TaskState;
  /** Who is on it while it's being done: "you" or a member id. */
  worker?: string;
  /** "you" or a member id. */
  by: string;
  done_by?: string;
  /** A todo list's, put away in its 完成區: done, or not to be done. */
  archived?: boolean;
  created: number;
  /** Who it goes to when the plan runs by itself (absent: anyone free). A role is kept for later. */
  assign?: import("./workflowStore").Assign;
  /** Its tie to the step before: whoever did it, or someone else (absent: either). */
  rel?: "any" | "same" | "other";
  /** The step (0 the first) `rel` is about; absent: the step before. */
  rel_to?: number;
  attempts?: number;
  retries?: number;
  /** While waiting: what for. */
  wait?: string;
  /** Project mode: why it waits to be handed out (files another task changes, no room). */
  queue?: string;
  /** Done by its agent, it waits for the human to pass it (or send it back). */
  gate?: boolean;
  /** Minutes without a sign of life before its agent is reminded. */
  timeout_m?: number;
  /** A run's step done by Recursion itself (no agent), what it prints kept as `var`. */
  script?: Script;
  var?: string;
  file?: string;
  /** Where the run goes from here when something holds; how often each went back so far. */
  branches?: Branch[];
  hits?: number[];
  /** Not done: a branch went past it, or the run ended before it (why). */
  skipped?: string;
  /** Project mode: the card's version, the one its result was made from; acceptance, what not to
   *  do, the paths it changes; a question for the human; what happened on it (its channel). */
  ver?: number;
  result_ver?: number;
  accept?: string;
  forbid?: string;
  touches?: string[];
  ask?: TaskAsk | null;
  channel?: ChanMsg[];
}

export interface TaskAsk {
  q: string;
  why?: string;
  options: string[];
  main?: number;
  kind?: string;
  answer?: string | null;
  at: number;
  answered?: number | null;
  by: string;
}

export interface ChanMsg {
  at: number;
  by: string;
  kind: string;
  text: string;
  ver?: number;
}

/** A script step's: a command run in the project's folder, or Starlark. */
export type Script = { kind: "cmd"; cmd: string } | { kind: "star"; code: string };
/** A way out of a step: when `when` holds the run goes `to` (a step from 0, the end done or failed, or the human). */
export type Cond = { kind: "failed" } | { kind: "empty" } | { kind: "contains"; text: string } | { kind: "outcome"; name: string } | { kind: "rule"; code: string } | { kind: "else" };
export type Goto = { kind: "step"; n: number } | { kind: "done" } | { kind: "fail" } | { kind: "wait" };
export type Branch = { when: Cond; to: Goto; max?: number };

/** A todo list (one task at a time, in order) or a workflow (steps, alongside). */
export type PlanKind = "todo" | "workflow";

/** A debate's run: its topic, who speaks, who moderates, how many rounds. */
export type DebateRun = { topic: string; debaters: string[]; moderator: string; rounds?: number; temp?: boolean; picks?: string[]; mod_pick?: string };

/** A plan of a chat: its tasks, in order. */
/** A run started with changes (⚙ 調整後執行): for that run only unless `save`. */
export type RunTweak = { steps?: import("./workflowStore").Spec[][]; max_agents?: number; sources?: import("./workflowStore").Sources; mode?: PermMode; accounts?: Record<string, string>; save?: boolean };

export interface Plan {
  id: string;
  num: number;
  name: string;
  kind?: PlanKind;
  items: Task[];
  created: number;
  /** Running by itself (Recursion hands its tasks out); `paused`, and why. */
  auto?: { paused?: boolean; why?: string; idle_wakes?: number; started: number; held?: boolean };
  /** A run of a workflow: which, which version, the card it is for. */
  from?: { workflow: string; version: number; card?: { list: string; item: string }; how?: string; dir?: string; debate?: DebateRun; max_agents?: number; mode?: PermMode; accounts?: Record<string, string> };
  /** A run's variables (`{issue}` in its steps). */
  vars?: Record<string, string>;
  /** A branch ended the run before its last step: done or failed, why, at which step. */
  ended?: { ok: boolean; why: string; at_step: string; at: number };
  /** A swarm's plan: the member who laid it out and leads it. */
  lead?: string | null;
}

export interface Poll {
  id: string;
  num: number;
  question: string;
  /** Background for the question; may be empty. */
  description: string;
  options: string[];
  /** Members asked to vote. */
  voters: string[];
  votes: Vote[];
  status: "open" | "closed";
  created: number;
  closed?: number | null;
  /** The chat message showing it. */
  msg: string;
  /** Taken off the 產出 list (the chat still shows it). */
  removed?: boolean;
  /** A run's vote step it is for (a debate's). */
  task?: { plan: string; task: string };
}

export type ThreadStatus = "replying" | "waiting" | "brought";

/** A tool an agent used in a thread reply (a main-chat tool message, in short). */
export interface ThreadTool {
  id: string;
  name: string;
  summary: string;
  detail: string;
  /** null while it runs. */
  result?: string | null;
  is_error: boolean;
  ts: number;
  ended?: number;
}

export interface ThreadMsg {
  /** "you", a member id, or "system". */
  from: string;
  text: string;
  ts: number;
  /** The tools the agent used for this reply. */
  tools?: ThreadTool[];
}

/** A side discussion about one main-chat message, in a fork of its author's conversation. */
export interface Thread {
  id: string;
  num: number;
  msg: string;
  quote: string;
  /** About the whole message, not a selected part. */
  whole?: boolean;
  agent: string;
  fork?: string | null;
  messages: ThreadMsg[];
  status: ThreadStatus;
  updated: number;
  /** Taken off the 產出 list (the chat still shows it). */
  removed?: boolean;
  /** The reply being written: its words so far and its tools, as they come. */
  live?: { text: string; tools: ThreadTool[] } | null;
}

/** Who is answering, and the human's messages waiting for busy agents (`on`: the agents each waits for). */
export interface Round {
  active: boolean;
  waiting: { msgs: string[]; on: string[] }[];
}

/** How a chat's agents work together: in one conversation, or each in its own (Parallel). `shared`:
 *  not in git, so they share the project's folder. */
export type ChatMode = { parallel: boolean; shared?: boolean };

export interface Workspace {
  mode?: ChatMode;
  /** Who lead a swarm in this chat now (`/Swarm @x`), several at once: each until its plans are over. */
  leads?: { member: string; plans: string[] }[];
  members: Member[];
  /** The latest of its messages (all of those, once earlier ones are fetched with `loadOlder`). */
  messages: Msg[];
  /** How many are kept before `messages[0]`, not sent yet; and the number of the first one kept. */
  older?: number;
  first?: number | null;
  threads?: Thread[];
  polls?: Poll[];
  /** Pictures and files attached to messages, taken off the 產出 list (`<message id>/<path>`). */
  files_removed?: string[];
  todo_lists?: Plan[];
  /** Documents and pages the agents made for this chat. */
  artifacts?: Artifact[];
  round?: Round;
  settings?: ChatSettings;
  /** Agents that left, by member id, so their messages and votes keep their names. */
  former?: Record<string, { alias: string; kind: AgentKind }>;
  /** Stretches of it put away as recaps (#55), oldest first. */
  recaps?: import("./recaps").RecapRef[];
  /** Agent messages the human doubted, and what checking found. */
  /** The human's 👍 / 👎 on agents' answers, by the answer's first message (agents/rate.rs). */
  ratings?: Rating[];
  doubts?: { msg: string; quote?: string; ask?: string; note: string; time: number; state: "pending" | "checking" | "done" | "failed"; verdict?: string; report?: string; thread?: string; error?: string }[];
}

export interface Artifact {
  id: string;
  kind: "doc" | "page" | "diagram" | "file";
  /** Doc id, the page's url, or the file's path. */
  target: string;
  title: string;
  /** Member id of the agent that made it. */
  by: string;
  created: number;
  updated: number;
  /** Taken off the 產出 list (the chat still shows it). */
  removed?: boolean;
}

export function leaves(n: Node): string[] {
  return n.type === "leaf" ? [n.panel] : n.children.flatMap(leaves);
}

export interface Chat {
  panel: string;
  /** "群聊 · window 2" style label, for menus and the tree when a session has several chats. */
  label: string;
}

/** The chat panels of a session, in window then layout order. */
/** A session's chats, named as the sidebar names them: their own name, else "Chat 2" (numbered
 * across the session, like SessionTree's panelNumbers). */
export function chatsOf(s: Session, state: State): Chat[] {
  const out: Chat[] = [];
  for (const w of s.windows)
    for (const p of leaves(w.root).filter((p) => state.panels[p]?.kind === "workspace"))
      out.push({ panel: p, label: state.panels[p].title || `${t("kind.workspace")} ${out.length + 1}` });
  return out;
}

/** A Skill this chat's agents have, for the composer's Skill menu. */
export interface ChatSkill {
  name: string;
  description: string;
  /** Member ids of the agents that have it. */
  members: string[];
}
