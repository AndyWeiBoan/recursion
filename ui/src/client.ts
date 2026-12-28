// Connection to recursiond plus a tiny external store for React.
import { syncLang, t } from "./i18n";
import { syncTheme } from "./theme";
import { useEffect, useMemo, useSyncExternalStore } from "react";
import { onRecapEvent } from "./recaps";
import { onEditorSelection } from "./editorSel";
import { onKnowledgeEvent } from "./knowledgeStore";
import { onMemoryEvent } from "./memoryStore";
import { onDecisionsEvent } from "./decisions";
import { onWorkflowEvent } from "./workflowStore";
import { agentBrowse } from "./browsers";
import { setThreadView } from "./threadsUI";
import type { Account, AgentKind, ChatSkill, Cmd, Member, Msg, ServerModel, State, TermInfo, Workspace } from "./types";

export type ConnStatus = "connecting" | "open" | "closed" | "error";

interface Snapshot {
  state: State | null;
  terms: Record<string, TermInfo>;
  status: ConnStatus;
  error: string | null;
}

type TermListener = {
  onReplay(data: Uint8Array): void;
  onOutput(data: Uint8Array): void;
  onExit(): void;
};

const isTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

let snap: Snapshot = { state: null, terms: {}, status: "connecting", error: null };
const subs = new Set<() => void>();
const termListeners = new Map<string, TermListener>();
const reconnectHooks = new Set<() => void>();
/** The diff window's handlers, which it fills in when it loads. Importing DiffView here instead
 *  would pull most of the UI (ThreadDrawer, WorkspaceView, terminals…) into an import cycle with
 *  this module, and those run code at load that needs this module's values: a blank window. */
export const diffHooks = {
  threadOpened: (_m: { panel: string; thread: string }) => false,
  changes: (_m: any) => {},
  gitDiff: (_m: any) => {},
};
let ws: WebSocket | null = null;
let lastError: string | null = null;

function set(p: Partial<Snapshot>) {
  snap = { ...snap, ...p };
  subs.forEach((f) => f());
}

function b64(data: string): Uint8Array {
  const bin = atob(data);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}

const TOKEN_KEY = "recursion.webToken";
/** Connected to the daemon at this page's own address: not the app's window, whatever bridge it has. */
let atDaemon = false;
/** Joined to a daemon named in its address (?port=&token=, or a dev page's own): a page in the
 *  app's browser panel, say, not one of the app's own windows. It carries Tauri's bridge but not the
 *  app's rights, so it must not take the agents' browser steps (the daemon gives them to the last
 *  window that offered, and every one then failed "not allowed by ACL"). */
let notTheApp = false;

/** `pnpm dev:isolated`: the test daemon this page was started with, and no other (never the
 *  Recursion in use, whatever the address says). */
const devDaemon = (import.meta.env.VITE_DEV_DAEMON as string | undefined) || "";
if (devDaemon) {
  const mark = () => !document.title.startsWith("[DEV]") && (document.title = `[DEV] ${document.title}`);
  mark();
  new MutationObserver(mark).observe(document.querySelector("title") ?? document.head, { childList: true, subtree: true, characterData: true });
}

async function daemonAddress(): Promise<{ host: string; token: string }> {
  if (devDaemon) {
    const [port, token] = devDaemon.split(":");
    notTheApp = true;
    return { host: `127.0.0.1:${port}`, token };
  }
  // Given in the address (http://localhost:1420/?port=…&token=…): a browser, or the app's own
  // browser panel, which carries Tauri's bridge too but may not ask the app for its daemon.
  const q = new URLSearchParams(location.search);
  const port = Number(q.get("port"));
  const token = q.get("token") ?? "";
  // The app's own windows given one (a remote host's, over its tunnel) are the app: they keep it.
  const appPage = location.protocol === "tauri:" || location.hostname === "tauri.localhost";
  if (port && token) return (notTheApp = !appPage), { host: `127.0.0.1:${port}`, token };
  // Opened at a daemon's own address (another computer's browser, or the app's browser panel, which
  // carries Tauri's bridge too): the token from ?token= once, remembered after that and taken out of
  // the address.
  let saved: string | null = null;
  try {
    saved = localStorage.getItem(TOKEN_KEY);
  } catch {}
  if (token) {
    try {
      localStorage.setItem(TOKEN_KEY, token);
    } catch {}
    q.delete("token");
    const rest = q.toString();
    history.replaceState(history.state, "", location.pathname + (rest ? `?${rest}` : "") + location.hash);
    atDaemon = true;
    return { host: location.host, token };
  }
  if (isTauri && (appPage || !saved)) {
    const { invoke } = await import("@tauri-apps/api/core");
    const d = await invoke<{ port: number; token: string }>("daemon_info");
    return { host: `127.0.0.1:${d.port}`, token: d.token };
  }
  if (saved) {
    atDaemon = true;
    return { host: location.host, token: saved };
  }
  throw new Error(t("conn.browserNeedsToken"));
}

let retry = 0;
// Pages that follow some of the daemon's messages as they come (Home's 自動化).
// eslint-disable-next-line @typescript-eslint/no-explicit-any
const msgSubs = new Set<(m: any) => void>();
// eslint-disable-next-line @typescript-eslint/no-explicit-any
export function onMessage(f: (m: any) => void) {
  msgSubs.add(f);
  return () => void msgSubs.delete(f);
}

/** The daemon this page is joined to, for a URL a `<video>` can play from (`fileUrl`). */
let joined: { base: string; token: string } | null = null;

/** A file a chat may use as a URL for a player: read a piece at a time (Range), never whole. */
export function fileUrl(panel: string, path: string): string | null {
  if (!joined) return null;
  return `${joined.base}/file?token=${encodeURIComponent(joined.token)}&panel=${encodeURIComponent(panel)}&path=${encodeURIComponent(path)}`;
}

/** A link to one file for the computer's browser: a ticket for that file (ten minutes), never the
 *  daemon's token, which its history would keep. Null when the file isn't this chat's. */
export function fileLink(panel: string, path: string): Promise<string | null> {
  return new Promise((resolve) => {
    if (!joined) return resolve(null);
    const base = joined.base;
    const off = onMessage((m) => {
      if (m.t !== "file_ticket" || m.panel !== panel || m.path !== path) return;
      off();
      resolve(m.ticket ? `${base}/file?ticket=${encodeURIComponent(m.ticket)}` : null);
    });
    send({ t: "file_ticket", panel, path });
    setTimeout(() => (off(), resolve(null)), 5000);
  });
}

export async function connect() {
  set({ status: "connecting" });
  try {
    const { host, token } = await daemonAddress();
    const scheme = location.protocol === "https:" && host === location.host ? "wss" : "ws";
    joined = { base: `${scheme === "wss" ? "https" : "http"}://${host}`, token };
    const sock = new WebSocket(`${scheme}://${host}/ws?token=${encodeURIComponent(token)}`);
    ws = sock;
    sock.onopen = () => {
      retry = 0;
      set({ status: "open", error: null });
      // The desktop app runs agents' browser steps in its native webviews.
      if (isTauri && !atDaemon && !notTheApp) send({ t: "browser_host" });
      send({ t: "accounts_list" });
      reconnectHooks.forEach((f) => f());
    };
    sock.onmessage = (e) => {
      const m = JSON.parse(e.data);
      msgSubs.forEach((f) => f(m));
      if (m.t !== "ws_delta") flushDeltas();
      switch (m.t) {
        case "state":
          set({ state: m.state, terms: m.terms ?? {} });
          syncLang(m.state.lang);
          syncTheme(m.state.theme);
          break;
        case "replay":
          termListeners.get(m.panel)?.onReplay(b64(m.data));
          break;
        case "out":
          termListeners.get(m.panel)?.onOutput(b64(m.data));
          break;
        case "exit":
          termListeners.get(m.panel)?.onExit();
          break;
        case "dir_list":
          dirWaiters.get(m.req)?.(m.error ? { error: m.error } : { home: m.home, path: m.path, parent: m.parent ?? null, entries: m.entries ?? [] });
          break;
        case "error":
          // A daemon that doesn't know dir_list yet: its folder pickers ask for a typed path.
          if (/unknown variant `dir_list`/.test(m.msg ?? "") && dirWaiters.size) {
            [...dirWaiters.values()].forEach((f) => f("old"));
            break;
          }
          lastError = m.msg;
          console.warn("recursiond:", m.msg);
          // A daemon older than this screen (a dev setup out of step): say so, not its parse error.
          toast(/unknown variant `[a-z_]+`/.test(m.msg ?? "") ? t("conn.oldDaemon") : m.msg);
          home = { ...home, sending: false };
          homeSubs.forEach((f) => f());
          break;
        case "home_chat":
          home = { ...home, sending: false, sent: home.sent + 1 };
          homeSubs.forEach((f) => f());
          break;
        case "recent_chats":
          home = { ...home, recent: m.chats };
          homeSubs.forEach((f) => f());
          break;
        case "usage_report":
          home = { ...home, report: m };
          homeSubs.forEach((f) => f());
          break;
        case "stats_report":
          home = { ...home, stats: m };
          homeSubs.forEach((f) => f());
          break;
        case "git_report":
          home = { ...home, git: m };
          homeSubs.forEach((f) => f());
          break;
        case "worktree_cleaned":
          toast(t("wt.cleaned", { size: m.freed < 1e9 ? `${Math.round(m.freed / 1e6)} MB` : `${(m.freed / 1e9).toFixed(1)} GB` }));
          break;
        case "worktree_released":
          toast(t("wt.released", { branch: m.branch }));
          break;
        case "ws_thread":
          wsUpdate(m.panel, (w) => {
            const list = w.threads ?? [];
            const i = list.findIndex((x) => x.id === m.thread.id);
            return { ...w, threads: i >= 0 ? list.map((x, k) => (k === i ? m.thread : x)) : [...list, m.thread] };
          });
          break;
        case "ws_settings":
          wsUpdate(m.panel, (w) => ({ ...w, settings: m.settings }));
          break;
        case "ws_poll":
          wsUpdate(m.panel, (w) => {
            const list = w.polls ?? [];
            const i = list.findIndex((x) => x.id === m.poll.id);
            return { ...w, polls: i >= 0 ? list.map((x, k) => (k === i ? m.poll : x)) : [...list, m.poll] };
          });
          break;
        case "ws_files_removed":
          wsUpdate(m.panel, (w) => ({ ...w, files_removed: m.removed }));
          break;
        case "ws_todos":
          wsUpdate(m.panel, (w) => ({ ...w, todo_lists: m.lists }));
          break;
        case "sys_mem":
          sysMem = { pct: m.pct ?? null, memMax: m.mem_max ?? 80, workersMax: m.workers_max ?? 8 };
          sysMemSubs.forEach((f) => f());
          break;
        case "ws_swarm":
          wsUpdate(m.panel, (w) => ({ ...w, leads: m.leads }));
          break;
        case "ws_artifact":
          wsUpdate(m.panel, (w) => {
            const list = w.artifacts ?? [];
            const i = list.findIndex((x) => x.id === m.artifact.id);
            return { ...w, artifacts: i >= 0 ? list.map((x, k) => (k === i ? m.artifact : x)) : [...list, m.artifact] };
          });
          break;
        case "daemon_info":
          daemonInfo = m;
          accountSubs.forEach((f) => f());
          break;
        case "accounts":
          accounts = m.accounts;
          logins = accounts.filter((a) => a.kind !== "acp");
          accountsLoaded = true;
          accountSubs.forEach((f) => f());
          break;
        case "mcp_state":
          setMcp(m);
          break;
        case "cli_status":
          setSetup({ cli: { claude: m.claude ?? null, codex: m.codex ?? null } });
          break;
        case "logins_found":
          setSetup({ logins: m.found });
          break;
        case "setup_panel":
          setSetup({ panel: { id: m.panel, title: m.title } });
          break;
        case "browse_req":
          agentBrowse(m.panel, m.op, m.args).then(
            (result) => send({ t: "browse_result", id: m.id, ok: true, result }),
            (e) => send({ t: "browse_result", id: m.id, ok: false, error: String(e) }),
          );
          break;
        case "thread_opened":
          // One opened from the diff window stays there; else it shows in the chat's drawer.
          if (!diffHooks.threadOpened(m)) setThreadView(m.panel, { kind: "thread", id: m.thread });
          break;
        case "ws_roster":
          for (const [panel, members] of Object.entries(m.panels)) rosterSet(panel, members as Member[]);
          break;
        case "ws_state": {
          rosterSet(m.panel, m.ws.members);
          // Only the latest messages come: those fetched before them stay (unless put away since).
          const was = workspaces.get(m.panel), next = m.ws as Workspace;
          const first = next.messages[0]?.seq ?? Infinity;
          // A recap takes the earliest away: of those, at most as many as are still kept before.
          const before = (was?.messages ?? []).filter((x) => x.seq < first);
          const kept = before.slice(Math.max(0, before.length - (next.older ?? 0)));
          workspaces.set(m.panel, { ...next, messages: kept.length ? [...kept, ...next.messages] : next.messages, older: Math.max(0, (next.older ?? 0) - kept.length), round: m.round });
          wsChanged(m.panel);
          break;
        }
        case "ws_older":
          wsUpdate(m.panel, (w) => {
            const have = new Set(w.messages.map((x) => x.id));
            const first = w.messages[0]?.seq ?? Infinity;
            const more = (m.messages as Msg[]).filter((x) => !have.has(x.id) && x.seq < first);
            return { ...w, messages: [...more, ...w.messages], older: Math.min(w.older ?? 0, m.older) };
          });
          olderWaits.get(m.panel)?.forEach((f) => f());
          olderWaits.delete(m.panel);
          break;
        case "ws_msg":
          wsUpdate(m.panel, (w) => {
            // A change to one not fetched (kept before those sent): nothing to show.
            if (w.older && w.messages.length && m.msg.seq < w.messages[0].seq) return w;
            const i = w.messages.findIndex((x) => x.id === m.msg.id);
            const messages = [...w.messages];
            if (i >= 0) messages[i] = m.msg as Msg;
            else messages.push(m.msg as Msg);
            return { ...w, messages };
          });
          break;
        case "ws_delta":
          addDelta(m.panel, m.id, m.text);
          break;
        case "ws_member":
          rosterUpsert(m.panel, m.member as Member);
          wsUpdate(m.panel, (w) => {
            const i = w.members.findIndex((x) => x.id === m.member.id);
            const members = [...w.members];
            if (i >= 0) members[i] = m.member as Member;
            else members.push(m.member as Member);
            return { ...w, members };
          });
          break;
        case "ws_unqueued":
          unqueuedListeners.get(m.panel)?.(m.msg as Msg);
          break;
        case "ws_round":
          wsUpdate(m.panel, (w) => ({ ...w, round: { active: m.active, waiting: m.waiting } }));
          break;
        case "ws_mode":
          wsUpdate(m.panel, (w) => ({ ...w, mode: m.mode }));
          break;
        case "ws_msg_removed":
          wsUpdate(m.panel, (w) => ({ ...w, messages: w.messages.filter((x) => x.id !== m.id) }));
          break;
        case "doc":
          docHtml.set(`${m.session}/${m.doc}`, m.html ?? null);
          docSubs.forEach((f) => f());
          break;
        case "files":
          projectFiles.set(m.panel, m.files);
          fileSubs.forEach((f) => f());
          break;
        case "recap_pending":
        case "recap_writing":
        case "recap_progress":
        case "recap_draft":
        case "recap_error":
        case "recap_index":
        case "recap_messages":
        case "recap_found":
        case "recap_batch":
        case "recap_changed":
          onRecapEvent(m);
          if (m.t === "recap_changed") onKnowledgeEvent({ t: "knowledge_changed" });
          break;
        case "decisions":
        case "decisions_working":
        case "decisions_progress":
        case "decisions_error":
        case "decisions_doubts_changed":
        case "decisions_undone":
        case "decisions_changed":
          onDecisionsEvent(m);
          if (m.t === "decisions_changed") onKnowledgeEvent({ t: "knowledge_changed" });
          break;
        case "changes":
          diffHooks.changes(m);
          break;
        case "git_diff":
          diffHooks.gitDiff(m);
          break;
        case "server_models":
          serverModels.set(m.account, { loading: false, models: m.models ?? [], error: m.ok ? undefined : m.error });
          modelSubs.forEach((f) => f());
          break;
        case "server_test":
          serverTests.get(m.rid)?.({ ok: m.ok, models: m.models, error: m.error });
          serverTests.delete(m.rid);
          break;
        case "editor_selection":
          onEditorSelection(m);
          break;
        case "workflows":
        case "workflows_changed":
          onWorkflowEvent(m);
          break;
        case "workflow_started":
        case "workflow_saved":
          break;
        case "knowledge":
        case "knowledge_saved":
        case "knowledge_changed":
        case "knowledge_history":
        case "knowledge_secret":
          onKnowledgeEvent(m);
          break;
        case "canvas_draw":
          window.dispatchEvent(new CustomEvent("recursion-canvas-draw", { detail: m }));
          break;
        case "canvas":
          canvasWaiters.get(m.request)?.(m.data);
          break;
        case "memory":
        case "memory_changed":
        case "memory_tidy":
        case "memory_stats":
          onMemoryEvent(m);
          break;
        case "ws_skills":
          chatSkills.set(m.panel, m.skills);
          fileSubs.forEach((f) => f());
          break;
        case "file":
          fileContent.set(`${m.panel}/${m.path}`, m.file);
          tell(fileWatch, `${m.panel}/${m.path}`);
          fileSubs.forEach((f) => f());
          break;
        case "file_thumb": {
          // None made (gone, unreadable just now): null, said as such, and asked again the next time it is shown.
          // An older daemon doesn't say which size it made (a remote one not updated): it is the
          // answer for every size asked of that file, or the wall waited for ever.
          const keys = m.px ? [thumbKey(m.panel, m.path, m.px)] : [160, 256, 512].map((px) => thumbKey(m.panel, m.path, px));
          for (const key of keys) {
            thumbs.set(key, m.thumb || null);
            tell(thumbWatch, key);
          }
          break;
        }
        case "guides":
          guideLists.set(m.session, { found: m.found, picks: m.picks });
          guideSubs.forEach((f) => f());
          break;
        case "agent_info":
          agentInfo.set(`${m.panel}/${m.member}`, m as AgentInfo);
          guideSubs.forEach((f) => f());
          break;
        case "guide":
          guideText.set(`${m.session}/${m.path}`, m.text);
          guideSubs.forEach((f) => f());
          break;
        case "chat_layers":
          chatLayers.set(m.session, m.chats);
          librarySubs.forEach((f) => f());
          break;
        case "library":
          libraries.set(m.kind, { items: m.items, found: m.found, repos: m.repos ?? {} });
          librarySubs.forEach((f) => f());
          break;
        case "library_repo_scan":
          repoScans.set(m.repo, { root: m.root, pieces: m.pieces as RepoPiece[] });
          if (m.done) toast(t("repos.applied", { added: m.done.added, removed: m.done.removed }));
          librarySubs.forEach((f) => f());
          break;
        case "library_repo":
          repoResult = { n: (repoResult?.n ?? 0) + 1, did: m.did, repo: m.repo ?? undefined, moved: m.moved, error: m.error };
          librarySubs.forEach((f) => f());
          break;
        case "library_folder":
          folderResult = { n: (folderResult?.n ?? 0) + 1, kind: m.kind, path: m.path, found: m.found, error: m.error };
          librarySubs.forEach((f) => f());
          break;
        case "library_wrote":
          wroteResult = { n: (wroteResult?.n ?? 0) + 1, kind: m.kind, name: m.name, error: m.error };
          librarySubs.forEach((f) => f());
          break;
        case "library_text":
          if (m.name && m.parts) libraryParts.set(`${m.kind}/${m.name}`, m.parts);
          libraryText.set(`${m.kind}/${m.name ?? ""}/${m.path ?? ""}`, m.text);
          librarySubs.forEach((f) => f());
          break;
        case "files_granted":
          grantWaiters.get(m.panel)?.(m.paths);
          grantWaiters.delete(m.panel);
          break;
        case "models":
          setModels(m.kind, { models: m.models, error: m.error ?? null, loading: false });
          break;
        case "ws_member_removed":
          rosterSet(m.panel, (roster[m.panel] ?? []).filter((x) => x.id !== m.member));
          wsUpdate(m.panel, (w) => ({ ...w, members: w.members.filter((x) => x.id !== m.member) }));
          break;
        // A chat's agents in a new order (dragged in the sidebar).
        case "ws_order": {
          const at = (id: string) => (m.members as string[]).indexOf(id);
          const sort = (list: Member[]) => [...list].sort((a, b) => at(a.id) - at(b.id));
          rosterSet(m.panel, sort(roster[m.panel] ?? []));
          wsUpdate(m.panel, (w) => ({ ...w, members: sort(w.members) }));
          break;
        }
      }
    };
    sock.onclose = () => {
      if (ws !== sock) return;
      // A question on its way when the line dropped: the button comes back, the question stays
      // in the box (it may have gone through: its chat then shows in Home and among the recent).
      if (home.sending) {
        home = { ...home, sending: false };
        homeSubs.forEach((f) => f());
      }
      set({ status: "closed" });
      setTimeout(connect, Math.min(4000, 300 * 2 ** retry++));
    };
  } catch (err) {
    set({ status: "error", error: String(err instanceof Error ? err.message : err) });
    setTimeout(connect, Math.min(6000, 500 * 2 ** retry++));
  }
}

/** Tokens and cost of some agent turns (see usage.rs). `unpriced`: tokens with no price (a subscription). */
export interface UsageSum {
  tokens: number;
  input: number;
  cached: number;
  output: number;
  cost: number;
  unpriced: number;
  turns: number;
  cache_rate: number | null;
}
export type Why = "everyone" | "relay" | "cold" | "context" | "tools";
/** Home's Dashboard: what the agents used over a span of days (see usage.rs). */
export interface UsageReport {
  days: number;
  session: string | null;
  now: number;
  bucket: "hour" | "day";
  total: UsageSum;
  prev: UsageSum;
  asked: number;
  per_msg: number | null;
  series: { at: number; by: Partial<Record<"claude" | "codex" | "other", number>> }[];
  chats: { panel: string; title: string; place: string; open: boolean; asked: number; per_msg: number | null; context: number | null; why: Why[]; sum: UsageSum }[];
  models: { model: string; turns: number; avg_in: number; avg_out: number; avg_ms: number | null; cost_per_turn: number | null; priced: number; sum: UsageSum }[];
  top: { panel: string; msg: string; text: string; title: string; place: string; open: boolean; to: string[]; turns: number; tokens: number; cost: number; unpriced: number; why: { k: Why; n?: number }[] }[];
}

/** A chat last talked in, for Home's Welcome. `who`: the agent's alias, "" for the human. */
export interface RecentChat {
  panel: string;
  ts: number;
  who: string;
  text: string;
  members: { kind: AgentKind; alias: string }[];
}
/** Home's Welcome: a question on its way (until the chat is made, or it failed), how many
 * went through, and the chats last talked in. */
/** Home's Dashboard, "Tools & data" (stats.rs): each kind's rows, the most used first. */
export type StatsRow = {
  key: string;
  name: string;
  srv: string;
  calls: number;
  fails: number;
  refused: number;
  /** Worked ÷ (calls − what the human stopped); null with none to count. */
  rate: number | null;
  views: number;
  refs: number;
  hits: number;
  human: number;
  tok: number;
  last: number;
  cats: Record<string, number>;
  errs: { at: number; err: string; cat: string; who: string; chat: string; chat_title: string; place: string; msg: string }[];
  who: [string, number][];
  /** Each day, oldest first: [count, failed]. */
  daily: [number, number][];
};
/** Home's Dashboard, "Project activity" (gitstats.rs). */
export type GitTree = { path: string; branch: string | null; head: string; used: number; bytes: number; /** Of it, build output (target/, node_modules/…) that can go on its own. */ build: number; merged: boolean | null; state: "free" | "young" | "dirty" | "ignored" | "use" | "lock" | "gone"; why: string };
export type GitCommit = { hash: string; at: number; subject: string; agent: boolean; add: number; del: number; n: number; files: [string, number, number][] };
export type GitProject = { id: string; name: string; git: boolean; repo?: string; trunk?: string; commits?: number; agent?: number; files?: number; add?: number; del?: number;
  /** Each day, oldest first: [commits, by agents, lines added, lines removed, files changed]. */
  daily?: [number, number, number, number, number][]; top?: [string, number, number, number][]; recent?: GitCommit[]; trees?: GitTree[] };
export type GitReport = { days: number; projects: GitProject[] };
export type StatsKind = "cli" | "mcp" | "skill" | "know";
export type StatsReport = { days: number; session?: string | null; runs?: string; kinds: Record<StatsKind, StatsRow[]> };
let home: { sending: boolean; sent: number; recent: RecentChat[] | null; report: UsageReport | null; stats: StatsReport | null; git: GitReport | null } = { sending: false, sent: 0, recent: null, report: null, stats: null, git: null };
const homeSubs = new Set<() => void>();
/** `rid`: the same for the same question sent again, so the daemon makes its chat only once. */
export function askFromHome(text: string, agents: { kind: AgentKind; alias: string; account?: string | null }[], rid: string, images: { data: string; mime: string }[] = []) {
  // Not connected: nothing would go, so nothing waits for an answer.
  if (ws?.readyState !== WebSocket.OPEN) return toast(t("conn.lost"));
  home = { ...home, sending: true };
  homeSubs.forEach((f) => f());
  send({ t: "home_chat", text, agents, rid, images });
}
export function useHome() {
  return useSyncExternalStore(
    (f) => (homeSubs.add(f), () => homeSubs.delete(f)),
    () => home,
  );
}

type CanvasReply = { rev: number; items?: unknown[]; error?: string };
const canvasWaiters = new Map<string, (data: CanvasReply) => void>();
export function canvasRequest(panel: string, save?: { rev: number; items: unknown[]; png: string }, ticket?: string, error?: string) {
  const request = crypto.randomUUID();
  return new Promise<CanvasReply>((resolve, reject) => {
    const timer = setTimeout(() => {
      canvasWaiters.delete(request);
      reject(new Error("Canvas request timed out"));
    }, 12000);
    canvasWaiters.set(request, (data) => {
      canvasWaiters.delete(request);
      clearTimeout(timer);
      if (data.error) reject(new Error(data.error));
      else resolve(data);
    });
    send({ t: "canvas", panel, request, save, ticket, error });
  });
}

export function send(cmd: Cmd) {
  if (ws?.readyState === WebSocket.OPEN) ws.send(JSON.stringify(cmd));
}

export function onTerm(panel: string, l: TermListener) {
  termListeners.set(panel, l);
  return () => {
    if (termListeners.get(panel) === l) termListeners.delete(panel);
  };
}

/** Called after every (re)connect — terminals re-attach to get their scrollback. */
export function onReconnect(f: () => void) {
  reconnectHooks.add(f);
  return () => reconnectHooks.delete(f);
}

/** One value out of the snapshot: redraws only when it changes (a string or number, not a new object). */
export function useSelect<T>(pick: (s: Snapshot) => T): T {
  return useSyncExternalStore(
    (f) => {
      subs.add(f);
      return () => subs.delete(f);
    },
    () => pick(snap),
  );
}

export function useSnapshot(): Snapshot {
  return useSyncExternalStore(
    (f) => {
      subs.add(f);
      return () => subs.delete(f);
    },
    () => snap,
  );
}

export function getSnapshot() {
  return snap;
}

export function lastDaemonError() {
  return lastError;
}

/** The host this window shows, when it is another computer's Recursion (see Remote.tsx). */
export const remoteHostOf = () => (typeof location !== "undefined" ? new URLSearchParams(location.search).get("remote") : null);
/** The folders and files to pick are the daemon's computer's, not this one's: a remote window, or a
 *  browser opened at that daemon's address. */
export const daemonDisk = () => !!remoteHostOf() || atDaemon;
/** The daemon's computer, to name it: the remote window's host, or the address this page came from. */
export const daemonHostName = () => remoteHostOf() ?? (atDaemon ? location.hostname : null);

export type DirEntry = { name: string; path: string; is_git: boolean; is_dir: boolean };
export type DirListing = { home: string; path: string; parent: string | null; entries: DirEntry[] };
const dirWaiters = new Map<string, (r: DirListing | { error: string } | "old") => void>();
let dirSeq = 0;

/** What is in a folder of the computer the daemon runs on. "old": a daemon that doesn't know how
 *  to say (it answered that it doesn't, or nothing came in 3 s). */
export function dirList(path: string, opts: { hidden?: boolean; files?: boolean } = {}): Promise<DirListing | { error: string } | "old"> {
  const req = `d${++dirSeq}`;
  return new Promise((resolve) => {
    const timer = setTimeout(() => (dirWaiters.delete(req), resolve("old")), 3000);
    dirWaiters.set(req, (r) => (clearTimeout(timer), dirWaiters.delete(req), resolve(r)));
    send({ t: "dir_list", req, path, hidden: !!opts.hidden, files: !!opts.files });
  });
}

export async function pickFolder(): Promise<string | null> {
  // Another computer's window: its disk, not this one's, so not the system's own dialog.
  if (daemonDisk()) {
    const { browseFolder } = await import("./FolderBrowser");
    return (await browseFolder({ title: t("folder.pick") }))?.[0] ?? null;
  }
  if (isTauri) {
    const { open } = await import("@tauri-apps/plugin-dialog");
    const r = await open({ directory: true, multiple: false, title: t("folder.pick") });
    return typeof r === "string" ? r : null;
  }
  return window.prompt(t("folder.prompt"), "") || null;
}

// ---------- workspaces (group chats) ----------
const workspaces = new Map<string, Workspace>();
const wsSubs = new Map<string, Set<() => void>>();

function wsChanged(panel: string) {
  wsSubs.get(panel)?.forEach((f) => f());
}
// Streamed text comes a few characters at a time, dozens of times a second. Each change redraws
// the chat, so they are gathered and applied together, at most every DELTA_MS (anything else
// from the daemon applies them first, to keep the order).
const DELTA_MS = 50;
const deltas = new Map<string, Map<string, string>>();
let deltaTimer: ReturnType<typeof setTimeout> | null = null;

function addDelta(panel: string, id: string, text: string) {
  let p = deltas.get(panel);
  if (!p) deltas.set(panel, (p = new Map()));
  p.set(id, (p.get(id) ?? "") + text);
  deltaTimer ??= setTimeout(flushDeltas, DELTA_MS);
}

function flushDeltas() {
  if (deltaTimer) clearTimeout(deltaTimer);
  deltaTimer = null;
  for (const [panel, texts] of deltas)
    wsUpdate(panel, (w) => ({
      ...w,
      messages: w.messages.map((x) => (x.kind === "text" && texts.has(x.id) ? { ...x, text: x.text + texts.get(x.id) } : x)),
    }));
  deltas.clear();
}

function wsUpdate(panel: string, f: (w: Workspace) => Workspace) {
  const cur = workspaces.get(panel);
  if (!cur) return;
  workspaces.set(panel, f(cur));
  wsChanged(panel);
}

const olderWaits = new Map<string, (() => void)[]>();

/** Fetches messages of a chat kept before those it has: the `limit` before them, or back to
 *  #`from`, or to a little before the one with id `around`. Resolves once they are in. */
export function loadOlder(panel: string, ask: { from?: number; around?: string; limit?: number } = {}): Promise<void> {
  const w = workspaces.get(panel);
  if (!w?.older) return Promise.resolve();
  return new Promise((done) => {
    const waits = olderWaits.get(panel) ?? [];
    waits.push(done);
    olderWaits.set(panel, waits);
    send({ t: "ws_messages", panel, before: w.messages[0]?.seq ?? 0, ...ask });
  });
}

/** A chat's workspace as last received (outside React). */
export const getWorkspace = (panel: string): Workspace | null => workspaces.get(panel) ?? null;

/** How many of a chat's messages are kept before those fetched (see `loadOlder`). */
export function useOlder(panel: string): number {
  return useSyncExternalStore(
    (f) => {
      let set = wsSubs.get(panel);
      if (!set) wsSubs.set(panel, (set = new Set()));
      set.add(f);
      return () => set!.delete(f);
    },
    () => workspaces.get(panel)?.older ?? 0,
  );
}

export function useWorkspace(panel: string): Workspace | null {
  return useSyncExternalStore(
    (f) => {
      let set = wsSubs.get(panel);
      if (!set) wsSubs.set(panel, (set = new Set()));
      set.add(f);
      return () => set!.delete(f);
    },
    () => workspaces.get(panel) ?? null,
  );
}

// ---------- toasts ----------
let toastMsg: { id: number; text: string; ok: boolean } | null = null;
const toastSubs = new Set<() => void>();
/** A short note at the bottom of the window: an error by default, `ok` for a confirmation. */
export function toast(text: string, ok = false) {
  const id = Date.now();
  toastMsg = { id, text, ok };
  toastSubs.forEach((f) => f());
  setTimeout(() => {
    if (toastMsg?.id === id) {
      toastMsg = null;
      toastSubs.forEach((f) => f());
    }
  }, ok ? 1800 : 5000);
}
export function useToast() {
  return useSyncExternalStore(
    (f) => {
      toastSubs.add(f);
      return () => toastSubs.delete(f);
    },
    () => toastMsg,
  );
}

export async function openExternal(url: string) {
  if (isTauri) {
    const { openUrl } = await import("@tauri-apps/plugin-opener");
    await openUrl(url);
  } else {
    window.open(url, "_blank", "noopener");
  }
}

export const isMac = /Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent);

// Model lists come from the CLIs themselves (recursiond asks `claude` / `codex`), so they match
// each CLI's own /model menu without us maintaining a list.
export interface ModelOption {
  value: string;
  label: string;
  description: string;
  /** The efforts it takes, in its CLI's words (empty: none). */
  efforts: string[];
  /** The one it runs with when none is picked, when the CLI says (Codex does, Claude doesn't). */
  default_effort?: string | null;
}
export interface ModelList {
  models: ModelOption[];
  error: string | null;
  loading: boolean;
}

const LOADING: ModelList = { models: [], error: null, loading: true };
const modelLists = new Map<AgentKind, ModelList>();
const modelSubs = new Set<() => void>();

function setModels(kind: AgentKind, l: ModelList) {
  modelLists.set(kind, l);
  modelSubs.forEach((f) => f());
}

/** What an agent kind's CLI offers. Each time a form wanting it opens, the list is asked for again
 *  (the daemon answers from what it asked lately), keeping the one shown meanwhile. */
export function useModels(kind: AgentKind): ModelList {
  useEffect(() => {
    const cur = modelLists.get(kind);
    if (!cur || cur.error) setModels(kind, LOADING);
    send({ t: "models_list", kind });
  }, [kind]);
  return useSyncExternalStore(
    (f) => (modelSubs.add(f), () => modelSubs.delete(f)),
    () => modelLists.get(kind) ?? LOADING,
  );
}

/** A local model server's models (asked when the add-agent form shows it), by account. */
export type ServerModels = { loading: boolean; models: ServerModel[]; error?: string };
const serverModels = new Map<string, ServerModels>();
export function useServerModels(account: string | null): ServerModels | null {
  useEffect(() => {
    if (!account) return;
    serverModels.set(account, { models: serverModels.get(account)?.models ?? [], loading: true });
    modelSubs.forEach((f) => f());
    send({ t: "server_models", account });
  }, [account]);
  return useSyncExternalStore(
    (f) => (modelSubs.add(f), () => modelSubs.delete(f)),
    () => (account ? serverModels.get(account) ?? null : null),
  );
}
/** Try a server's address (and key) before saving it: its models, or why not. */
export type ServerTest = { ok: boolean; models?: ServerModel[]; error?: string };
const serverTests = new Map<string, (r: ServerTest) => void>();
export function testServer(url: string, key: string | null, account: string | null): Promise<ServerTest> {
  const rid = Math.random().toString(36).slice(2);
  return new Promise((done) => {
    serverTests.set(rid, done);
    send({ t: "server_test", url, key, account, rid });
  });
}

/** Ask the CLI again now (it may have been upgraded since). */
export function refreshModels(kind: AgentKind) {
  setModels(kind, { ...(modelLists.get(kind) ?? LOADING), loading: true });
  send({ t: "models_list", kind, refresh: true });
}

// Document contents, fetched on demand and refetched when the doc's rev changes.
// Project files (📎 picker) per panel, and the content of files open in viewers.
const projectFiles = new Map<string, string[]>();
const chatSkills = new Map<string, ChatSkill[]>();
const fileContent = new Map<string, FileContent>();
const fileSubs = new Set<() => void>();
// Each file's (and thumbnail's) own listeners: one arriving redraws what shows it, not every viewer.
const fileWatch = new Map<string, Set<() => void>>();
const thumbs = new Map<string, string | null>();
const thumbWatch = new Map<string, Set<() => void>>();
function watch(subs: Map<string, Set<() => void>>, key: string) {
  return (f: () => void) => {
    const set = subs.get(key) ?? new Set();
    subs.set(key, set.add(f));
    return () => {
      set.delete(f);
      if (!set.size) subs.delete(key);
    };
  };
}
const tell = (subs: Map<string, Set<() => void>>, key: string) => subs.get(key)?.forEach((f) => f());
export interface FileContent {
  text?: string;
  image?: string;
  error?: string;
  size: number;
}

const grantWaiters = new Map<string, (paths: string[]) => void>();

/**
 * Pick files anywhere on the computer (the system's own dialog) and let this chat use them:
 * picking is the go-ahead for its agents to read them. Resolves to the accepted paths.
 */
export async function pickComputerFiles(panel: string): Promise<string[]> {
  let paths: string[] = [];
  if (daemonDisk()) {
    const { browseFolder } = await import("./FolderBrowser");
    paths = (await browseFolder({ title: t("file.fromComputer"), files: true })) ?? [];
  } else if (isTauri) {
    const { open } = await import("@tauri-apps/plugin-dialog");
    const r = await open({ multiple: true, directory: false, title: t("file.fromComputer") });
    paths = Array.isArray(r) ? r : typeof r === "string" ? [r] : [];
  } else {
    const p = window.prompt(t("file.fromComputerPrompt"), "");
    paths = p ? [p] : [];
  }
  return grantComputerFiles(panel, paths);
}

/** Let this chat use files from anywhere on the computer (picked, or dragged in). Resolves to the accepted paths. */
export function grantComputerFiles(panel: string, paths: string[]): Promise<string[]> {
  if (!paths.length) return Promise.resolve([]);
  return new Promise((resolve) => {
    grantWaiters.set(panel, resolve);
    send({ t: "files_grant", panel, paths });
  });
}

/** A picture pasted into the composer: the daemon keeps it and lets this chat use it. Resolves to its path. */
export async function pasteImage(panel: string, blob: Blob): Promise<string | null> {
  const data = await new Promise<string>((resolve, reject) => {
    const r = new FileReader();
    r.onload = () => resolve(String(r.result).split(",")[1] ?? "");
    r.onerror = () => reject(r.error);
    r.readAsDataURL(blob);
  });
  return new Promise((resolve) => {
    grantWaiters.set(panel, (paths) => resolve(paths[0] ?? null));
    send({ t: "image_paste", panel, data, mime: blob.type });
  });
}

/** The project's files for a chat panel, asked for when `active` turns on; undefined while loading. */
export function useProjectFiles(panel: string, active: boolean): string[] | undefined {
  useEffect(() => {
    if (active) send({ t: "files_list", panel });
  }, [panel, active]);
  return useSyncExternalStore(
    (f) => (fileSubs.add(f), () => fileSubs.delete(f)),
    () => projectFiles.get(panel),
  );
}

/** The Skills a chat's agents have, asked for when `active` turns on; undefined while loading. */
export function useChatSkills(panel: string, active: boolean): ChatSkill[] | undefined {
  useEffect(() => {
    if (active) send({ t: "ws_skills", panel });
  }, [panel, active]);
  return useSyncExternalStore(
    (f) => (fileSubs.add(f), () => fileSubs.delete(f)),
    () => chatSkills.get(panel),
  );
}

/** A project file's content for the viewer; `rev` asks again (reload). */
export function useProjectFile(panel: string, path: string, rev: number): FileContent | undefined {
  useEffect(() => {
    send({ t: "file_get", panel, path });
  }, [panel, path, rev]);
  const key = `${panel}/${path}`;
  const subscribe = useMemo(() => watch(fileWatch, key), [key]);
  return useSyncExternalStore(subscribe, () => fileContent.get(key));
}

/** The default size (a chip, a list row) keeps its old key; a bigger one (the chat's picture wall) has its own. */
const thumbKey = (panel: string, path: string, px?: number) => (px && px !== 160 ? `${panel}/${path}@${px}` : `${panel}/${path}`);

/** A picture made small enough for any chip or list row on a 2× screen (or `px` on its longer
 * side), asked for once `visible`; undefined while loading, null when there is none. */
export function useThumb(panel: string, path: string, visible: boolean, px = 160): string | null | undefined {
  const key = thumbKey(panel, path, px);
  useEffect(() => {
    if (visible && !thumbs.get(key)) send({ t: "file_thumb", panel, path, px });
  }, [key, visible]);
  const subscribe = useMemo(() => watch(thumbWatch, key), [key]);
  return useSyncExternalStore(subscribe, () => thumbs.get(key));
}

const docHtml = new Map<string, string | null>();
const docSubs = new Set<() => void>();

/** A doc's HTML now, asked for if it isn't here (null: gone). For a menu's copy or save. */
export function fetchDocHtml(session: string, doc: string): Promise<string | null> {
  const key = `${session}/${doc}`;
  if (docHtml.has(key)) return Promise.resolve(docHtml.get(key) ?? null);
  return new Promise((done) => {
    const check = () => docHtml.has(key) && (docSubs.delete(check), done(docHtml.get(key) ?? null));
    docSubs.add(check);
    send({ t: "doc_get", session, doc });
    setTimeout(() => (docSubs.delete(check), done(docHtml.get(key) ?? null)), 5000);
  });
}
/** A project file's content now, asked for (as useProjectFile). For a menu's copy or save. */
export function fetchFile(panel: string, path: string): Promise<FileContent | undefined> {
  const key = `${panel}/${path}`;
  if (fileContent.has(key)) return Promise.resolve(fileContent.get(key));
  return new Promise((done) => {
    const check = () => fileContent.has(key) && (fileSubs.delete(check), done(fileContent.get(key)));
    fileSubs.add(check);
    send({ t: "file_get", panel, path });
    setTimeout(() => (fileSubs.delete(check), done(fileContent.get(key))), 5000);
  });
}

/** HTML of a session doc (undefined while loading, null if it is gone). */
export function useDocHtml(session: string, doc: string, rev: number): string | null | undefined {
  const key = `${session}/${doc}`;
  useEffect(() => {
    send({ t: "doc_get", session, doc });
  }, [session, doc, rev]);
  return useSyncExternalStore(
    (f) => (docSubs.add(f), () => docSubs.delete(f)),
    () => docHtml.get(key),
  );
}

// Members of every chat panel, for the sidebar (chats that aren't on screen included).
// Seeded by `ws_roster`, then kept current by the member events every client receives.
let roster: Record<string, Member[]> = {};
const rosterSubs = new Set<() => void>();

function rosterSet(panel: string, members: Member[]) {
  roster = { ...roster, [panel]: members };
  rosterSubs.forEach((f) => f());
}

function rosterUpsert(panel: string, member: Member) {
  const cur = roster[panel] ?? [];
  const i = cur.findIndex((x) => x.id === member.id);
  rosterSet(panel, i >= 0 ? cur.map((x, k) => (k === i ? member : x)) : [...cur, member]);
}

/** Members per chat panel. Re-requests the list whenever the set of chats (`chatsKey`) changes. */
export function useRoster(chatsKey: string): Record<string, Member[]> {
  useEffect(() => {
    if (snap.status === "open") send({ t: "ws_roster" });
  }, [chatsKey, snap.status]);
  return useSyncExternalStore(
    (f) => (rosterSubs.add(f), () => rosterSubs.delete(f)),
    () => roster,
  );
}

// A chat's add-agent form or its settings, asked for from outside the chat (a panel's menu).
type ChatAsk = "addAgent" | "settings" | "extensions";
const chatListeners = new Map<string, (what: ChatAsk) => void>();
// A queued message taken back: the chat's box takes it in again.
const unqueuedListeners = new Map<string, (m: Msg) => void>();
export function onUnqueued(panel: string, f: (m: Msg) => void) {
  unqueuedListeners.set(panel, f);
  return () => {
    if (unqueuedListeners.get(panel) === f) unqueuedListeners.delete(panel);
  };
}
export function onChatRequest(panel: string, f: (what: ChatAsk) => void) {
  chatListeners.set(panel, f);
  return () => {
    if (chatListeners.get(panel) === f) chatListeners.delete(panel);
  };
}
/** Focus the chat panel and open that there (once it is on screen). */
function requestInChat(panel: string, what: ChatAsk) {
  send({ t: "panel_focus", panel });
  let tries = 0;
  const tick = () => {
    const f = chatListeners.get(panel);
    if (f) f(what);
    else if (tries++ < 20) setTimeout(tick, 50);
  };
  tick();
}
export const requestAddAgent = (panel: string) => requestInChat(panel, "addAgent");
export const requestChatSettings = (panel: string) => requestInChat(panel, "settings");
export const requestChatExtensions = (panel: string) => requestInChat(panel, "extensions");

// ---------- a project's guidance files (AGENTS.md, CLAUDE.md…; see guides.rs) ----------
export type GuideFile = { path: string; lines: number };
const guideLists = new Map<string, { found: GuideFile[]; picks: string[] }>();
const guideText = new Map<string, string>();
const guideSubs = new Set<() => void>();
const useGuideStore = <T,>(get: () => T) =>
  useSyncExternalStore(
    (f) => (guideSubs.add(f), () => guideSubs.delete(f)),
    get,
  );
/** The files found in the session's folder and which are ticked; looked up afresh on open. */
export function useGuides(session: string) {
  useEffect(() => {
    if (session) send({ t: "guides_list", session });
  }, [session]);
  return useGuideStore(() => guideLists.get(session));
}
/** One of them, for its preview card. */
export function useGuide(session: string, path: string | null) {
  useEffect(() => {
    if (path) send({ t: "guide_read", session, path });
  }, [session, path]);
  return useGuideStore(() => (path ? guideText.get(`${session}/${path}`) : undefined));
}

// ---------- one agent's info card (agents/info.rs) ----------
export type AgentInfo = {
  kind: AgentKind;
  account: string;
  /** Its CLI has started (and said what it has) since the daemon did. */
  running: boolean;
  cli: Record<string, unknown> | null;
  mcp: string[];
  parts: { id: "system" | "project" | "rules" | "members" | "todos"; text: string; how?: string }[];
};
const agentInfo = new Map<string, AgentInfo>();
/** Asked afresh on open and on `refresh` changing. */
export function useAgentInfo(panel: string, member: string, refresh: number) {
  useEffect(() => send({ t: "agent_info", panel, member }), [panel, member, refresh]);
  return useGuideStore(() => agentInfo.get(`${panel}/${member}`));
}

// ---------- accounts ----------
/** The human's MCP servers (keys hidden), their last connection test, and what the CLIs have. */
export interface McpServer {
  command?: string | null;
  args?: string[];
  /** Values are never sent here: `null` means "set, unchanged". */
  env?: Record<string, string | null>;
  url?: string | null;
  headers?: Record<string, string | null>;
  sse?: boolean;
  from?: string | null;
}
export interface McpStatus {
  state: "testing" | "ok" | "failed";
  tools?: number;
  error?: string;
  at: number;
}
export interface McpFound {
  name: string;
  from: string;
  server: McpServer;
  state: "new" | "same" | "changed";
}
// Recursion's Skills and rules (library.rs in the daemon): what is imported, what can be.
export type LibraryKind = "skill" | "rule";
export interface LibraryItem {
  name: string;
  from: string;
  at: number;
  description: string;
  /** A rule's "only when working on these files". */
  paths?: string[];
  /** The original changed since it was imported / is gone. */
  changed: boolean;
  missing: boolean;
  /** From a Git repo: which ("owner/name"), and the commit it was copied at. */
  repo?: string;
  sha?: string;
  /** Recursion's own: written here or copied once from a folder; edited here, nothing followed. */
  own: boolean;
}
export interface LibraryFound {
  name: string;
  path: string;
  /** "git": in a Git repo's download, `repo`; "folder": in one the human picked. */
  vendor: "claude" | "codex" | "cursor" | "git" | "folder";
  repo?: string;
  description: string;
  state: "new" | "same" | "changed";
}
/** A Git repo Skills come from (repos.rs): downloaded at `sha`. */
export interface SkillRepo {
  url: string;
  branch?: string;
  sha: string;
  at: number;
  via: "git" | "archive";
}
/** One thing found in a downloaded repo (reposcan.rs), sorted into what Recursion uses. */
export interface RepoPiece {
  path: string;
  kind: "skill" | "instr" | "rule" | "mcp" | "role" | "know";
  /** Its format is known; else a guess. */
  sure: boolean;
  why: string;
  name: string;
  description: string;
  group?: string;
  taken: boolean;
  /** The safety check's findings (audit.rs), the worst first, and that worst level. */
  findings?: { level: "high" | "mid" | "low"; rule: string; file: string; line: number; text: string }[];
  risk?: "high" | "mid" | "low";
  /** What it needs installed before its scripts run. */
  deps?: string[];
}
const repoScans = new Map<string, { root: string; pieces: RepoPiece[] }>();
/** A repo's pieces, asked for when first shown (and on `again`). */
export function useRepoScan(repo: string, again = 0) {
  useEffect(() => send({ t: "library_repo_scan", repo }), [repo, again]);
  return useLibraryStore(() => repoScans.get(repo));
}
/** What adding or checking repos came to: for whoever asked, numbered so each one shows. */
export interface RepoResult {
  n: number;
  did: "add" | "check";
  repo?: string;
  moved?: string[];
  error?: string | null;
}
const libraries = new Map<LibraryKind, { items: LibraryItem[]; found: LibraryFound[]; repos: Record<string, SkillRepo> }>();
let repoResult: RepoResult | null = null;
/** A folder's Skills or rules to copy in (`library_folder`), and how writing one went (`library_wrote`): numbered like RepoResult. */
export interface FolderResult { n: number; kind: LibraryKind; path: string; found?: LibraryFound[] | null; error?: string | null }
export interface WroteResult { n: number; kind: LibraryKind; name: string; error?: string | null }
let folderResult: FolderResult | null = null;
let wroteResult: WroteResult | null = null;
/** One's parts, for editing it: by `${kind}/${name}`. */
export interface LibraryParts { description: string; paths: string[]; body: string }
const libraryParts = new Map<string, LibraryParts>();
const libraryText = new Map<string, string>();
const librarySubs = new Set<() => void>();
const useLibraryStore = <T,>(get: () => T) =>
  useSyncExternalStore(
    (f) => (librarySubs.add(f), () => librarySubs.delete(f)),
    get,
  );
/** A chat's own changes to its project's files, servers, Skills and rules. */
export type ChatLayer = { panel: string; guides?: Record<string, boolean>; mcp?: Record<string, boolean>; skills?: Record<string, boolean>; rule_picks?: Record<string, boolean> };
const chatLayers = new Map<string, ChatLayer[]>();
/** Each chat's of a project, for its settings (who of them set a row otherwise). */
export function useChatLayers(session: string) {
  useEffect(() => {
    if (session) send({ t: "chat_layers", session });
  }, [session]);
  return useLibraryStore(() => chatLayers.get(session));
}

/** One library and what can be imported into it, asked for when first used (and on `again`). */
export function useLibrary(kind: LibraryKind, again = 0) {
  useEffect(() => send({ t: "library_list", kind }), [kind, again]);
  return useLibraryStore(() => libraries.get(kind));
}
/** The last answer to adding or checking a Git repo. */
export const useRepoResult = () => useLibraryStore(() => repoResult);
export const useFolderResult = () => useLibraryStore(() => folderResult);
export const useWroteResult = () => useLibraryStore(() => wroteResult);
/** One of the library's, in parts (asked for when `name` is set). */
export function useLibraryParts(kind: LibraryKind, name: string | null) {
  useEffect(() => {
    if (name) send({ t: "library_read", kind, name, path: null });
  }, [kind, name]);
  return useLibraryStore(() => (name ? libraryParts.get(`${kind}/${name}`) : undefined));
}
/** One's text, for its preview: in the library (`name`) or found on this computer (`path`). */
export function useLibraryText(kind: LibraryKind, name: string | null, path: string | null) {
  useEffect(() => {
    if (name || path) send({ t: "library_read", kind, name, path });
  }, [kind, name, path]);
  return useLibraryStore(() => libraryText.get(`${kind}/${name ?? ""}/${path ?? ""}`));
}

export interface McpState {
  servers: Record<string, McpServer>;
  status: Record<string, McpStatus>;
  found: McpFound[];
}
let mcp: McpState | null = null;
const mcpSubs = new Set<() => void>();
function setMcp(m: McpState) {
  mcp = { servers: m.servers, status: m.status, found: m.found };
  mcpSubs.forEach((f) => f());
}
/** The MCP list, asked for once when first used. */
export function useMcp(): McpState | null {
  useEffect(() => send({ t: "mcp_list" }), []);
  return useSyncExternalStore(
    (f) => (mcpSubs.add(f), () => mcpSubs.delete(f)),
    () => mcp,
  );
}

let accounts: Account[] = [];
let logins: Account[] = [];
let accountsLoaded = false;
const accountSubs = new Set<() => void>();

/** Whether the daemon has sent the account list yet (an empty list then means "none"). */
export function useAccountsLoaded(): boolean {
  return useSyncExternalStore(
    (f) => (accountSubs.add(f), () => accountSubs.delete(f)),
    () => accountsLoaded,
  );
}

export interface CliInfo {
  path: string;
  version: string;
}
/** What the setup screens know: installed CLIs, logins found on this computer, the open setup terminal. */
export interface SetupState {
  cli: { claude: CliInfo | null; codex: CliInfo | null } | null;
  logins: { kind: AgentKind; email?: string | null; plan?: string | null }[] | null;
  panel: { id: string; title: string } | null;
}
let setup: SetupState = { cli: null, logins: null, panel: null };
const setupSubs = new Set<() => void>();
export function setSetup(p: Partial<SetupState>) {
  setup = { ...setup, ...p };
  setupSubs.forEach((f) => f());
}
/** Look for logins the CLIs already have; `logins` is null until the answer comes (it takes seconds). */
export function detectLogins() {
  setSetup({ logins: null });
  send({ t: "logins_detect" });
}
export function useSetup(): SetupState {
  return useSyncExternalStore(
    (f) => (setupSubs.add(f), () => setupSubs.delete(f)),
    () => setup,
  );
}

/** The CLI logins (Claude, Codex): what limits, usage and setup are about. */
export function useAccounts(): Account[] {
  return useSyncExternalStore(
    (f) => (accountSubs.add(f), () => accountSubs.delete(f)),
    () => logins,
  );
}
/** Every account, the local model servers too (adding an agent, the accounts page, an agent's account name). */
export function useAllAccounts(): Account[] {
  return useSyncExternalStore(
    (f) => (accountSubs.add(f), () => accountSubs.delete(f)),
    () => accounts,
  );
}

/** The name of the selected account, with the same default fallback as the daemon. */
export function accountName(list: Account[], m: Pick<Member, "account" | "kind">) {
  const a = list.find((x) => x.id === m.account && x.kind === m.kind)
    ?? list.find((x) => x.id === `${m.kind}-default` && x.kind === m.kind);
  return a ? a.name || a.email || "" : "";
}

export interface DaemonInfo {
  version: string;
  protocol: number;
  pid: number;
  home: string;
  exe: string | null;
  started: number;
}
let daemonInfo: DaemonInfo | null = null;

/** The daemon's version and whereabouts (asks for it when first used). */
export function useDaemonInfo(): DaemonInfo | null {
  useEffect(() => send({ t: "daemon_info" }), []);
  return useSyncExternalStore(
    (f) => (accountSubs.add(f), () => accountSubs.delete(f)),
    () => daemonInfo,
  );
}

/** This machine's memory use and the app's worker limits (the summary's Worker tab asks for it). */
let sysMem: { pct: number | null; memMax: number; workersMax: number } = { pct: null, memMax: 80, workersMax: 8 };
const sysMemSubs = new Set<() => void>();
export function useSysMem() {
  return useSyncExternalStore(
    (f) => (sysMemSubs.add(f), () => sysMemSubs.delete(f)),
    () => sysMem,
  );
}

/** The members of a chat as last heard (its roster, or its state when it is open). */
export function rosterNow(chat: string): Member[] {
  return roster[chat] ?? workspaces.get(chat)?.members ?? [];
}
