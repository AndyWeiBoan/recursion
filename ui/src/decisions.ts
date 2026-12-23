// A project's Wiki (the daemon's decisions.rs): the decisions its chats' recaps brought to it,
// each with its state. Asked for (from a chat) while something shows them, again whenever
// they change; what happens to the project's Wiki goes to every chat of it watching.
import { useEffect, useState, useSyncExternalStore } from "react";
import { send } from "./client";

export type DecisionStatus = "in_force" | "replaced" | "not_decision" | "out";
export type Decision = {
  /** Its own, for good: one message can hold several. */
  id: string;
  at: number;
  recap: number;
  recap_title?: string;
  /** The chat it was made in (whose message `at` is), and its name. */
  chat: string;
  chat_label?: string | null;
  text: string;
  /** None: never sorted out yet (taken as in force). */
  status: DecisionStatus | null;
  by: string | null;
  why: string;
  /** Later decisions that changed only a part of it: it still holds. */
  partly?: { by: string; why: string }[];
  judged: "llm" | "human" | "check" | null;
  /** Costly to miss: given to an agent as it joins. */
  important?: boolean;
  /** Why it isn't sure, if it isn't; `other`: the one it may be in other words. */
  pending?: { kind: "no_yes" | "maybe_same" | "unclear" | "replacer_gone"; why?: string; other?: string } | null;
  /** Its earlier words, oldest first. */
  history?: { text: string; at: number; until: number }[];
  /** How a recap written again says it, when the human set it: theirs to take or leave. */
  offer?: string | null;
  /** Its message is nowhere any more (its recap or chat was deleted). */
  gone?: boolean;
  /** Its words rewritten after a checked doubt; one added by a checked doubt (no recap). */
  rewritten?: boolean;
  added?: boolean;
  stats?: DecisionStats | null;
  /** Its chapter while in force ("" none). */
  chapter: string;
};
export type DecisionStats = { found: number; opened: number; used: number; doubts: number; wrong: number; missed: number; misused: number; last: number };
/** `aliases`: its other names (中英), from the glossary. */
export type WikiTerm = { name: string; desc: string; aliases?: string[]; recaps: number[]; sources: { recap: number; at: number }[] };

/** The decisions a search finds, as the daemon's (memory.rs) finds them: the words split on spaces
 *  and commas, each looked for under the glossary's other names for it too (推送 ↔ push); any may
 *  match, those matching more first. */
export function rankDecisions<T extends { text: string }>(items: T[], query: string, terms: WikiTerm[]): T[] {
  const keys = [...new Set(query.toLowerCase().split(/[\s,，、;；|]+/).filter(Boolean))];
  if (!keys.length) return [];
  const groups = keys.map((k) => {
    const names = new Set([k]);
    for (const t of terms) {
      const all = [t.name, ...(t.aliases ?? [])].map((n) => n.toLowerCase());
      if (all.includes(k)) all.forEach((n) => names.add(n));
    }
    return [...names];
  });
  const whole = query.trim().toLowerCase();
  return items
    .map((d, i) => {
      const text = d.text.toLowerCase();
      const hits = groups.filter((g) => g.some((n) => text.includes(n))).length;
      return { d, i, score: hits + (keys.length > 1 && text.includes(whole) ? 0.5 : 0) };
    })
    .filter((x) => x.score > 0)
    .sort((a, b) => b.score - a.score || a.i - b.i)
    .map((x) => x.d);
}
/** `kind` "tidy": the human asked; `out` moved out, `unsure` marked so, `batch` to undo it by. */
export type DecisionLog = { out?: number; unsure?: number; batch?: string; undone?: boolean; time: number; kind: "all" | "new" | "tidy"; added: number; replaced: number; model?: string; tokens_in?: number; tokens_out?: number; cost_usd?: number | null; secs?: number; skipped?: number };
export type Decisions = {
  project: string;
  chat: string;
  items: Decision[];
  /** This chat: sorted out up to; how far its summed-up recaps go now. */
  upto: number | null;
  recaps_upto: number;
  /** Every chat with recaps in the project. */
  chats?: { chat: string; label?: string | null; upto?: number | null; recaps_upto?: number }[];
  built: number | null;
  stale: boolean;
  sorted: boolean;
  working: boolean;
  chapters: string[];
  terms: WikiTerm[];
  /** The chat's recaps it was sorted out from, as they are now. */
  sorted_recaps: number[];
  /** The last 7 days, all decisions together. */
  week?: { found: number; opened: number; used: number; doubts: number; fixed: number };
  log: DecisionLog[];
  /** In force and not read against its messages by a tidying yet. */
  unread?: number;
  /** What a tidying would move out: too many to do without asking. */
  proposal?: { time: number; batch: string; moves: { id: string; why: string; by?: string }[] } | null;
  /** Why the Wiki's file can't be read or converted. */
  trouble?: string | null;
};

const views = new Map<string, Decisions>();
/** Being sorted out now: by which model, since when (as seen here); or why it last failed. */
const working = new Map<string, { model: string; since: number; pct?: number }>();
const errors = new Map<string, string>();
/** The last undoing: how many decisions stayed, changed again since. */
const undone = new Map<string, number>();
const watched = new Map<string, number>();
const subs = new Set<() => void>();
const changed = () => subs.forEach((f) => f());
const subscribe = (f: () => void) => (subs.add(f), () => subs.delete(f));
const key = (project: string, chat: string) => `${project}/${chat}`;
const ask = (project: string, chat: string) => send({ t: "decisions", project, chat });

export function onDecisionsEvent(m: { t: string; [k: string]: unknown }) {
  const project = m.project as string;
  const chat = m.chat as string;
  if (m.t === "decisions") {
    const k = key(project, chat);
    views.set(k, m as unknown as Decisions);
    if (!(m as unknown as Decisions).working) working.delete(k);
    else if (!working.has(k)) working.set(k, { model: "", since: Date.now() });
    changed();
    return;
  }
  // The project's Wiki: to every chat of it shown or watched here (and the one it came from).
  const ks = new Set([key(project, chat), ...[...views.keys(), ...watched.keys()].filter((x) => x.startsWith(`${project}/`))]);
  for (const k of ks) one(m, project, k.slice(project.length + 1), k);
  changed();
}

function one(m: { t: string; [k: string]: unknown }, project: string, chat: string, k: string) {
  switch (m.t) {
    case "decisions_working":
      working.set(k, { model: (m.model as string) ?? "", since: working.get(k)?.since ?? Date.now() });
      errors.delete(k);
      break;
    case "decisions_progress": {
      const w = working.get(k) ?? { model: "", since: Date.now() };
      working.set(k, { ...w, pct: m.pct as number });
      break;
    }
    case "decisions_error":
      errors.set(k, m.error as string);
      working.delete(k);
      break;
    case "decisions_changed":
      working.delete(k);
      if (watched.get(k)) ask(project, chat);
      break;
    case "decisions_undone":
      undone.set(k, (m.left as string[]).length);
      break;
    case "decisions_doubts_changed":
      if (watched.get(k)) ask(project, chat);
      break;
  }
}

export function useDecisions(project: string | undefined, chat: string | undefined) {
  const k = project && chat ? key(project, chat) : "";
  useEffect(() => {
    if (!project || !chat) return;
    watched.set(k, (watched.get(k) ?? 0) + 1);
    ask(project, chat);
    return () => void watched.set(k, (watched.get(k) ?? 1) - 1);
  }, [k]); // eslint-disable-line react-hooks/exhaustive-deps
  const view = useSyncExternalStore(subscribe, () => views.get(k));
  const run = useSyncExternalStore(subscribe, () => working.get(k));
  const error = useSyncExternalStore(subscribe, () => errors.get(k));
  const left = useSyncExternalStore(subscribe, () => undone.get(k));
  // How long it has been at it, a tick a second while it is.
  const [, tick] = useState(0);
  useEffect(() => {
    if (!run) return;
    const t = setInterval(() => tick((n) => n + 1), 1000);
    return () => clearInterval(t);
  }, [run]);
  const secs = run ? Math.max(0, Math.floor((Date.now() - run.since) / 1000)) : 0;
  const elapsed = `${Math.floor(secs / 60)}:${String(secs % 60).padStart(2, "0")}`;
  // How far it has come (chapters first, then each chapter judged): never quite done until it is.
  const progress = run?.pct ? Math.min(0.97, run.pct) : null;
  return { view, working: !!run || !!view?.working, model: run?.model, elapsed, progress, error, left };
}

export function sortDecisions(project: string, chat: string) {
  errors.delete(key(project, chat));
  undone.delete(key(project, chat));
  working.set(key(project, chat), { model: "", since: Date.now() });
  changed();
  send({ t: "decisions_sort", project, chat });
}

/** The human sets a decision's state; none gives it back to the agent's judging. */
export function setDecision(project: string, chat: string, id: string, status: DecisionStatus | null, by?: string | null) {
  send({ t: "decisions_set", project, chat, id, status, by: by ?? null });
}

/** Take or leave the words a recap written again has for a decision the human set. */
export const answerOffer = (project: string, chat: string, id: string, take: boolean) => send({ t: "decisions_offer", project, chat, id, take });
/** What a tidying would move out: these go, the others stay as the human's (none: nothing changes). */
export const answerProposal = (project: string, chat: string, ids: string[]) => send({ t: "decisions_proposal", project, chat, ids });
export const undoTidy = (project: string, chat: string, batch: string) => send({ t: "decisions_undo", project, chat, batch });

/** In force: so it was judged, or it hasn't been yet. */
export const holds = (d: Decision) => d.status === null || d.status === "in_force";

/** Tokens as people read them: 812, 12.4k, 1.2M. */
export const tokens = (n: number) => (n < 1000 ? String(n) : n < 1e6 ? `${(n / 1000).toFixed(n < 1e4 ? 1 : 0)}k` : `${(n / 1e6).toFixed(1)}M`);
/** Seconds as m:ss. */
export const mss = (s: number) => `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
