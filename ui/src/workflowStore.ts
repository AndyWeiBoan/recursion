// Workflows (workflows.rs): ways of working kept to run again, per project (and shared ones).
// Asked for per chat (its project's), again whenever any changes.
import { useEffect, useSyncExternalStore } from "react";
import { send } from "./client";
import type { Branch, Script, Task } from "./types";

/** Who does a step: anyone, a role, an agent on a model ("" the usual, "codex:<m>"); `member` is from before runs had their own agents. */
export type Assign = "anyone" | { member: string } | { role: string } | { agent: string };
/** Chats a run's agents may read: every one, or those picked (ids). */
export type Sources = { any?: boolean; chats?: string[] };
export type Rel = "any" | "same" | "other";
export type Check = { kind: "cmd"; cmd: string; timeout_s?: number } | { kind: "file"; path: string } | { kind: "prompt"; text: string } | { kind: "rule"; code: string };
export type Spec = { text: string; goal?: string; how?: string; refs?: string; knowledge?: string[]; outputs?: string[]; script?: Script; var?: string; file?: string; branches?: Branch[]; detach?: boolean; assign?: Assign; rel?: Rel; rel_to?: number; checks?: Check[]; retries?: number; gate?: boolean; timeout_m?: number };
export type { Branch, Script };

/** `{name}` in a run's words: its variable, as it is now ({卡片} is the card's, put in when it starts). */
export const fillVars = (s: string, vars?: Record<string, string>) => (vars ? Object.entries(vars).reduce((x, [k, v]) => x.split(`{${k}}`).join(v), s) : s);

/** The variables a workflow's steps use that nothing in it sets: asked for when it is run by hand. */
export function varsWanted(steps: Spec[][]): string[] {
  const set = new Set(steps.flat().map((t) => t.var).filter(Boolean));
  const out: string[] = [];
  for (const t of steps.flat()) {
    const words = [t.text, t.goal, t.how, t.refs, t.script?.kind === "cmd" ? t.script.cmd : t.script?.code].filter(Boolean).join(" ");
    for (const m of words.matchAll(/\{([A-Za-z_][\w-]*)\}/g)) if (!set.has(m[1]) && !out.includes(m[1])) out.push(m[1]);
  }
  return out;
}
/** When a trigger starts a run (local time): every day, some weekdays (0 Sunday), every n seconds, minutes or hours (`hours`: as first kept), or a cron. */
export type When = { kind: "daily"; at: string } | { kind: "weekly"; days: number[]; at: string } | { kind: "every"; n: number; unit: "s" | "m" | "h" } | { kind: "hours"; n: number } | { kind: "cron"; expr: string };
export type Fired = { at: number; what: "ran" | "missed" | "skipped" | "now"; why?: string; run?: string };
export type Trigger = { id: string; on: boolean; when: When; chat: string; overlap?: boolean; next: number; fired?: Fired[]; created: number };
export type Draft = { name: string; note: string; steps: Spec[][]; by: string; why: string; at: number; chat: string };
export type Workflow = {
  id: string;
  name: string;
  note: string;
  version: number;
  steps: Spec[][];
  draft?: Draft;
  history: { version: number; by: string; at: number; note: string }[];
  chats: string[];
  created: number;
  updated: number;
  scope: "project" | "shared";
  /** Minutes a task may go without a sign of life before its agent is reminded (then it waits for the human). */
  timeout_m?: number;
  triggers?: Trigger[];
  /** "debate": no steps of its own; each run is rounds of its debaters on a topic, then a vote. */
  kind?: string;
  rounds?: number;
  /** Its runs' agents at once (each run adds its own); absent: 3. */
  max_agents?: number;
  sources?: Sources;
  /** Its runs' agents' permission mode; absent: the chat's agents' (when they agree). */
  mode?: import("./types").PermMode;
  /** Its runs' agents' account per kind ("claude" / "codex" → account id). */
  accounts?: Record<string, string>;
};

/** A role (roles.rs): who does a kind of step, and what an agent holding it may do. */
export type Files = "agent" | "read_only" | "read_write";
export type Perms = { read: boolean; materials: boolean; tasks: boolean; workflows: boolean; browser: boolean; manage: boolean; talk: boolean; off?: string[]; files: Files };
export type Role = {
  id: string;
  name: string;
  duty: string;
  brief: string;
  prefer: string;
  /** The model an agent added for its steps runs on ("" the kind's usual; "codex:<m>"). */
  model?: string;
  pick: "quota" | "context" | "order";
  perms: Perms;
  /** What an agent holding it carries: Skills (added to its own) and standing instructions. */
  skills?: string[];
  instructions?: string;
  log: { at: number; what: string[] }[];
  created: number;
  updated: number;
  scope: "project" | "shared";
  /** Its project's name, where a page lists every project's roles. */
  where?: string;
};

const lists = new Map<string, Workflow[]>();
const roleLists = new Map<string, Role[]>();
const subs = new Set<() => void>();
const changed = () => subs.forEach((f) => f());
const watching = new Map<string, number>();

export function onWorkflowEvent(m: { t: string; panel?: string; list?: Workflow[]; roles?: Role[] }) {
  if (m.t === "workflows" && m.panel) {
    lists.set(m.panel, m.list ?? []);
    roleLists.set(m.panel, m.roles ?? []);
    changed();
  } else if (m.t === "workflows_changed") {
    for (const p of watching.keys()) send({ t: "workflow_list", panel: p });
    // Nobody shows the others now: forgotten, so the next to open one waits for them afresh
    // (an editor opened on what was kept would start from an older version).
    for (const p of [...lists.keys()]) if (!watching.has(p)) (lists.delete(p), roleLists.delete(p));
  }
}

/** The workflows a chat's project can run; undefined while they load. */
export function useWorkflows(panel: string): Workflow[] | undefined {
  useEffect(() => {
    watching.set(panel, (watching.get(panel) ?? 0) + 1);
    send({ t: "workflow_list", panel });
    return () => {
      const n = (watching.get(panel) ?? 1) - 1;
      if (n) watching.set(panel, n);
      else watching.delete(panel);
    };
  }, [panel]);
  return useSyncExternalStore(
    (f) => (subs.add(f), () => subs.delete(f)),
    () => lists.get(panel),
  );
}

/** The roles a chat's project has (its own and shared ones); [] while they load. */
const none: Role[] = [];
export function useRoles(panel: string): Role[] {
  useWorkflows(panel);
  return useSyncExternalStore(
    (f) => (subs.add(f), () => subs.delete(f)),
    () => roleLists.get(panel) ?? none,
  );
}

/** The editor open over a chat: a workflow by id, or a new one (from a plan's tasks, maybe). */
/** `places`: a new one from Home, where it may go (shared by every project, or one project's): picked in the editor. */
export type Place = { panel: string; label: string; shared: boolean };
export type Editing = { panel: string; id?: string; seed?: { name: string; steps: Spec[][] }; places?: Place[] };
let editing: Editing | null = null;
const editSubs = new Set<() => void>();
export function openWorkflow(e: Editing | null) {
  editing = e;
  editSubs.forEach((f) => f());
}
export function useEditing() {
  return useSyncExternalStore(
    (f) => (editSubs.add(f), () => editSubs.delete(f)),
    () => editing,
  );
}

/** A plan's tasks as a workflow's steps: whoever did each is its doer (the human changes it to
 *  anyone in the editor), the words left as they are ({卡片} is the human's to put in). */
export function stepsOf(items: Task[], steps: number[][]): Spec[][] {
  return steps.map((s) =>
    s.map((i) => {
      const t = items[i];
      // Who did it in the plan stays its doer; the human changes it to anyone if it shouldn't.
      const did = t.done_by ?? t.worker;
      const assign: Assign = t.assign && t.assign !== "anyone" ? t.assign : did && did !== "you" ? { member: did } : "anyone";
      return { text: t.text, goal: t.goal || undefined, how: t.note || undefined, refs: t.refs || undefined, detach: t.detach || undefined, assign, rel: t.rel ?? "any" };
    }),
  );
}
