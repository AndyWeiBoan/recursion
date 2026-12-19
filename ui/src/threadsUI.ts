// 產出 drawer (threads, documents, pages) state per chat panel, plus the chat panel the layout is zoomed to
// (shown alone, its splits hidden) when its drawer asks for the whole window.
// Kept outside React: zooming re-mounts the chat panel, and the drawer must survive that.
import { useSyncExternalStore } from "react";

export type ThreadView = { kind: "list" } | { kind: "thread"; id: string } | { kind: "new"; msg: string; quote: string } | { kind: "poll"; id: string } | { kind: "files" };

export interface ThreadsUI {
  open: boolean;
  view: ThreadView;
  /** Search text typed in the list. */
  query: string;
  /** Only threads about this main-chat message (set by its 💬 badge). */
  msg: string | null;
  /** Which kind of 產出 the list shows. */
  filter: ArtifactFilter;
  /** The run (and its task) to show, asked for from the chat's line about it: a debate in 辯論, a
   *  workflow's run under its workflow in 任務; `at` tells asks apart. */
  run?: { plan: string; task?: string; workflow?: string; at: number };
}

export type ArtifactFilter = "all" | "thread" | "doc" | "debate" | "todo" | "poll" | "image" | "recap" | "task";

const CLOSED: ThreadsUI = { open: false, view: { kind: "list" }, query: "", msg: null, filter: "all" };
let state: Record<string, ThreadsUI> = {};
let zoomed: string | null = null;
const subs = new Set<() => void>();
const notify = () => subs.forEach((f) => f());
const subscribe = (f: () => void) => (subs.add(f), () => subs.delete(f));

/** Whether a chat's drawer is open now (outside React). */
export const drawerOpen = (panel: string) => !!state[panel]?.open;

export function useThreadsUI(panel: string): ThreadsUI {
  return useSyncExternalStore(subscribe, () => state[panel] ?? CLOSED);
}

/** The chat panel shown alone (its splits hidden, not closed) while its drawer is open. */
export function useZoomed(): string | null {
  return useSyncExternalStore(subscribe, () => zoomed);
}

/** Opens a chat's drawer in the chat's own place: the splits beside it (a browser, say) stay. */
export function openThreads(panel: string, patch: Partial<ThreadsUI>) {
  // Another chat shown alone would hide this one.
  if (zoomed && zoomed !== panel) zoomed = null;
  state = { ...state, [panel]: { ...(state[panel] ?? CLOSED), ...patch, open: true } };
  notify();
}

/** The drawer's ⤢: the chat (and its drawer) take the whole window, or give it back. */
export function toggleZoom(panel: string) {
  zoomed = zoomed === panel ? null : panel;
  notify();
}

/** Keep the drawer open but show the chat's splits again (something it opened is in one of them). */
export function unzoom() {
  if (!zoomed) return;
  zoomed = null;
  notify();
}

/** A run, its task open: a debate in Materials › 辯論; a workflow's run under its workflow in
 *  Materials › 任務 (`workflow` says which). */
export function openRun(panel: string, plan: string, task?: string, workflow?: string) {
  openThreads(panel, { filter: workflow ? "todo" : "debate", view: { kind: "list" }, msg: null, query: "", run: { plan, task, workflow, at: Date.now() } });
}

export function closeThreads(panel: string) {
  state = { ...state, [panel]: { ...(state[panel] ?? CLOSED), open: false } };
  if (zoomed === panel) zoomed = null;
  notify();
}

export function setThreadView(panel: string, view: ThreadView) {
  if (!state[panel]?.open) return;
  state = { ...state, [panel]: { ...state[panel], view } };
  notify();
}

export function setThreadSearch(panel: string, patch: Partial<Pick<ThreadsUI, "query" | "msg" | "filter">>) {
  state = { ...state, [panel]: { ...(state[panel] ?? CLOSED), ...patch } };
  notify();
}
