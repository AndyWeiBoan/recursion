// Knowledge (knowledge.rs): one library of what the agents should know, across projects —
// recaps, data sources, connections (databases, caches, queues, APIs), notes, fields of one's own. Organised by groups
// only; a project's agents see the groups its settings tick, and what a chat references by hand.
import { useEffect, useSyncExternalStore } from "react";
import { send } from "./client";
import { t } from "./i18n";
import type { IconName } from "./icons";
import { recapName, type Recap } from "./recaps";

export type KFieldType = "text" | "multiline" | "url" | "code" | "select" | "date" | "secret";
/** `kept`: a secret typed in, held in the system keyring (its `value` stays empty). */
export type KField = { key: string; label: string; type: KFieldType; value: string; kept?: boolean };
export type KKind = "source" | "conn" | "note" | "custom";
export type KItem = {
  id: string;
  kind: KKind;
  name: string;
  group: string;
  tags: string[];
  fields: KField[];
  body: string;
  version: number;
  created: number;
  updated: number;
  by: string;
  verified: number;
  archived?: boolean;
  /** In the trash since (ms), by whom ("" the human), why. */
  deleted?: number;
  deleted_by?: string;
  deleted_why?: string;
};
export type KRecap = {
  key: string;
  project: string;
  project_name: string;
  group: string;
  recap: Recap;
};
export type KRef = { id: string; v: number };
export type KProject = { id: string; name: string; home: boolean };
export type KData = {
  items: KItem[];
  recaps: KRecap[];
  projects: KProject[];
  scopes: Record<string, string[]>;
  refs: Record<string, KRef[]>;
  rules: KRules;
  log: KLog[];
  /** Each chat's decisions in force, from its recaps: a row of its own. */
  decisions?: KDecisions[];
  /** Each project's memory (lessons, what happened, terms): a row of its own. */
  memory?: KMemory[];
  /** The chat each recap came from (by its id): open, closed (`closed` reopens it) or deleted for good. */
  chats?: Record<string, KChat>;
};
export type KDecisions = {
  key: string;
  project: string;
  project_name: string;
  chat: string;
  chat_label: string;
  group: string;
  in_force: number;
  replaced: number;
  not_decision: number;
  upto: number | null;
  recaps_upto: number;
  built: number | null;
  stale: boolean;
  sorted: boolean;
  working: boolean;
};
export type KMemory = { key: string; project: string; project_name: string; group: string; updated: number; lessons: number; notes?: number; lessons_off: number; events: number; terms: number; bare: number };
export type KChat = { state: "open" | "closed" | "gone"; name?: string; closed?: string };
/** What agents may do without asking: "auto", or "ask" (the human says yes or no in the chat). */
export type KRules = { create: "auto" | "ask"; update: "auto" | "ask"; delete: "auto" | "ask" };
/** Who made a change, from which chat, why; an agent's the human said yes to is `approved`. */
export type KMeta = { by: string; chat?: string; reason?: string; approved?: boolean };
export type KLog = KMeta & { at: number; action: "create" | "update" | "delete" | "restore" | "purge"; id: string; name: string; version: number };
export type KVersion = { item: KItem; changed: string[]; meta?: KMeta };
/** An agent's change, as a chat message: put to the human (`pending` → `approved`/`rejected`) or done at once. */
export type KChange = {
  action: "create" | "update" | "delete";
  by: string;
  item: string;
  name: string;
  reason: string;
  state: "pending" | "approved" | "rejected" | "done";
  proposed?: KItem;
  from_v: number;
  to_v: number;
  changed?: string[];
  outcome?: boolean;
};

/** One row of the library: an item or a recap, in the shape the table and the lists show. */
export type KRow = {
  key: string;
  kind: KKind | "recap" | "decisions" | "memory";
  name: string;
  group: string;
  tags: string[];
  version: number;
  updated: number;
  by: string;
  verified: number;
  archived: boolean;
  /** A recap with no summary yet: listed last, faded. */
  pending: boolean;
  /** In the trash since (ms; 0: not). */
  deleted: number;
  item?: KItem;
  recap?: KRecap;
  decisions?: KDecisions;
  memory?: KMemory;
};

/** Unverified this long, a data source or connection is flagged. */
export const STALE_MS = 90 * 24 * 3600 * 1000;
export const KINDS: (KKind | "recap" | "decisions" | "memory")[] = ["recap", "decisions", "memory", "source", "conn", "note", "custom"];
export const KIND_ICON: Record<KKind | "recap" | "decisions" | "memory", IconName> = {
  recap: "recap",
  decisions: "wiki",
  memory: "memory",
  source: "source",
  conn: "conn",
  note: "noteKind",
  custom: "custom",
};
export const kindName = (k: KKind | "recap" | "decisions" | "memory") => t(`know.kind.${k}`);

export const ENGINES = ["Postgres", "MySQL", "Redis", "Kafka", "other"] as const;

/** The fields each kind starts with; any of them can take fields of one's own on top. */
export function template(kind: KKind, engine = "Postgres"): KField[] {
  const f = (key: string, type: KFieldType = "text"): KField => ({
    key,
    label: t(`know.f.${key}`),
    type,
    value: "",
  });
  switch (kind) {
    case "source":
      return [f("url", "url"), f("env", "select"), f("grain"), f("metric", "multiline"), f("owner"), f("basis", "url")];
    case "conn": {
      const base = [{ ...f("engine", "select"), value: engine }, f("host"), f(engine === "Kafka" ? "topic" : "database"), f("user"), f("password", "secret"), f("access", "select"), f("owner")];
      if (engine === "Redis") return [...base, f("redisUse"), f("keys"), f("ttl")];
      if (engine === "Kafka") return [...base, f("partitions"), f("retention"), f("message", "multiline"), f("schema", "code")];
      return base;
    }
    case "note":
      return [];
    case "custom":
      return [];
  }
}
/** A select field's choices. */
export function choices(key: string): string[] {
  if (key === "engine") return [...ENGINES];
  if (key === "env") return ["prod", "staging", "dev"];
  if (key === "access") return [t("know.readOnly"), t("know.readWrite")];
  return [];
}
/** What the usage box of a kind is for. */
export const bodyLabel = (kind: KKind) => t(`know.body.${kind}`);

export const fieldValue = (it: KItem, key: string) => it.fields.find((f) => f.key === key)?.value ?? "";

let data: KData | null = null;
/** Secrets asked for from the keyring (to show or copy): `<id>/<key>` → it, or null if none. */
const secrets = new Map<string, string | null>();
const secretWaiters = new Map<string, ((v: string | null) => void)[]>();
/** A secret kept in the keyring, for the human to see or copy. */
export function askSecret(id: string, key: string): Promise<string | null> {
  return new Promise((done) => {
    const k = `${id}/${key}`;
    secretWaiters.set(k, [...(secretWaiters.get(k) ?? []), done]);
    send({ t: "knowledge_secret", id, key });
  });
}
const history = new Map<string, KVersion[]>();
let lastSaved: KItem | null = null;
const subs = new Set<() => void>();
const changed = () => subs.forEach((f) => f());
const subscribe = (f: () => void) => (subs.add(f), () => subs.delete(f));
/** Whether anything shows Knowledge now: only then is it asked for again when it changes. */
let watching = 0;

export function onKnowledgeEvent(m: { t: string; [k: string]: unknown }) {
  switch (m.t) {
    case "knowledge":
      data = m as unknown as KData;
      break;
    case "knowledge_changed":
      if (watching > 0) send({ t: "knowledge_list" });
      for (const id of history.keys()) send({ t: "knowledge_history", id });
      return;
    case "knowledge_saved":
      lastSaved = m.item as KItem;
      if (watching > 0) send({ t: "knowledge_list" });
      break;
    case "knowledge_history":
      history.set(m.id as string, m.versions as KVersion[]);
      break;
    case "knowledge_secret": {
      const k = `${m.id}/${m.key}`;
      secrets.set(k, (m.value as string | null) ?? null);
      secretWaiters.get(k)?.forEach((f) => f((m.value as string | null) ?? null));
      secretWaiters.delete(k);
      return;
    }
  }
  changed();
}

export function useKnowledge(): KData | null {
  useEffect(() => {
    watching++;
    send({ t: "knowledge_list" });
    return () => void watching--;
  }, []);
  return useSyncExternalStore(subscribe, () => data);
}
export function useHistory(id: string | null): KVersion[] | undefined {
  useEffect(() => {
    if (id) send({ t: "knowledge_history", id });
  }, [id]);
  return useSyncExternalStore(subscribe, () => (id ? history.get(id) : undefined));
}
export const useLastSaved = () => useSyncExternalStore(subscribe, () => lastSaved);

export function rowsOf(d: KData): KRow[] {
  const items: KRow[] = d.items.map((it) => ({
    key: it.id,
    kind: it.kind,
    name: it.name,
    group: it.group,
    tags: it.tags,
    version: it.version,
    updated: it.updated,
    by: it.by,
    verified: it.verified,
    archived: !!it.archived,
    pending: false,
    deleted: it.deleted ?? 0,
    item: it,
  }));
  const recaps: KRow[] = d.recaps.map((r) => ({
    key: r.key,
    kind: "recap",
    name: recapName(r.recap),
    group: r.group,
    tags: [],
    version: 1,
    updated: r.recap.created,
    by: r.recap.by,
    verified: 0,
    archived: !!r.recap.hidden,
    pending: !r.recap.chapters.length,
    deleted: 0,
    recap: r,
  }));
  const decisions: KRow[] = (d.decisions ?? []).map((x) => ({
    key: x.key,
    kind: "decisions",
    name: t("dec.rowName", { project: x.project_name || "—" }),
    group: x.group,
    tags: [],
    version: 1,
    updated: x.built ?? 0,
    by: "",
    verified: 0,
    archived: false,
    pending: false,
    deleted: 0,
    decisions: x,
  }));
  const memory: KRow[] = (d.memory ?? []).map((x) => ({
    key: x.key,
    kind: "memory",
    name: t("mem.rowName", { project: x.project_name || "—" }),
    group: x.group,
    tags: [],
    version: 1,
    updated: x.updated,
    by: "",
    verified: 0,
    archived: false,
    pending: false,
    deleted: 0,
    memory: x,
  }));
  return [...items, ...recaps, ...decisions, ...memory];
}

/** Whether `group` is `scope` or inside it. */
export const within = (group: string, scope: string) => group === scope || group.startsWith(scope + "/");
export const cleanGroup = (g: string) =>
  g
    .split("/")
    .map((s) => s.trim())
    .filter(Boolean)
    .join("/");

/** Every group there is (and the groups they nest in), in order. */
export function groupsOf(rows: KRow[]): string[] {
  const all = new Set<string>();
  for (const r of rows) {
    const parts = r.group.split("/").filter(Boolean);
    for (let i = 1; i <= parts.length; i++) all.add(parts.slice(0, i).join("/"));
  }
  return [...all].sort((a, b) => a.localeCompare(b));
}

/** How many chats reference a row by hand (itself, or a group it is in). */
export function usesOf(d: KData, row: KRow): number {
  return Object.values(d.refs).filter((refs) => refs.some((r) => r.id === row.key || (r.id.startsWith("g:") && within(row.group, r.id.slice(2))))).length;
}

/** What a chat's agents see: the groups its project ticks, and its own references. Nothing in
 *  the trash: the agents' tools leave it out too. */
export function seenBy(d: KData, all: KRow[], project: string, panel: string) {
  const scope = d.scopes[project] ?? [];
  const refs = d.refs[panel] ?? [];
  const rows = all.filter((r) => !r.deleted);
  const auto = rows.filter((r) => !r.archived && scope.some((s) => (s ? within(r.group, s) : !r.group)));
  const manual = rows.filter((r) => !auto.includes(r) && refs.some((x) => x.id === r.key || (x.id.startsWith("g:") && within(r.group, x.id.slice(2)))));
  return { scope, refs, auto, manual };
}

export const isStale = (r: KRow) => (r.kind === "source" || r.kind === "conn") && Date.now() - (r.verified || r.updated) > STALE_MS;

/** Every word of `q` in a row's words. */
export function matches(r: KRow, q: string) {
  const words = q.toLowerCase().split(/\s+/).filter(Boolean);
  if (!words.length) return true;
  const text = [
    r.name,
    r.group,
    ...r.tags,
    r.item?.body ?? "",
    ...(r.item?.fields.filter((f) => f.type !== "secret").map((f) => f.value) ?? []),
    r.recap?.recap.summary ?? "",
    ...(r.recap?.recap.chapters.map((c) => c.title) ?? []),
    ...(r.recap?.recap.glossary.map((g) => g.name) ?? []),
  ]
    .join(" ")
    .toLowerCase();
  return words.every((w) => text.includes(w));
}

/** Knowledge's own page in Home, opened from anywhere (a card's "open in Home"), at a row. */
let focusKey: string | null = null;
export function openInHome(key: string) {
  focusKey = key;
  changed();
  send({ t: "home_page", kind: "knowledge" });
}
export function takeFocus() {
  const k = focusKey;
  focusKey = null;
  return k;
}
export const useFocusKey = () => useSyncExternalStore(subscribe, () => focusKey);
