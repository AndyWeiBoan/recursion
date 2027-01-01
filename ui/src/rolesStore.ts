// The roles of a chat's project (roles.rs), and who a plan's task is for. Asked for per chat, again
// whenever any changes.
import { useEffect, useSyncExternalStore } from "react";
import { send } from "./client";

/** Who does a step: anyone, a role, an agent on a model ("" the usual, "codex:<m>"); `member` is from before runs had their own agents. */
export type Assign = "anyone" | { member: string } | { role: string } | { agent: string };
export type Rel = "any" | "same" | "other";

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

const roleLists = new Map<string, Role[]>();
const subs = new Set<() => void>();
const changed = () => subs.forEach((f) => f());
const watching = new Map<string, number>();

export function onRolesEvent(m: { t: string; panel?: string; roles?: Role[] }) {
  if (m.t === "roles" && m.panel) {
    roleLists.set(m.panel, m.roles ?? []);
    changed();
  } else if (m.t === "auto_changed") {
    for (const p of watching.keys()) send({ t: "roles_list", panel: p });
    // Nobody shows the others now: forgotten, so the next to open one waits for them afresh.
    for (const p of [...roleLists.keys()]) if (!watching.has(p)) roleLists.delete(p);
  }
}

/** The roles a chat's project has (its own and shared ones); [] while they load. */
const none: Role[] = [];
export function useRoles(panel: string): Role[] {
  useEffect(() => {
    watching.set(panel, (watching.get(panel) ?? 0) + 1);
    send({ t: "roles_list", panel });
    return () => {
      const n = (watching.get(panel) ?? 1) - 1;
      if (n) watching.set(panel, n);
      else watching.delete(panel);
    };
  }, [panel]);
  return useSyncExternalStore(
    (f) => (subs.add(f), () => subs.delete(f)),
    () => roleLists.get(panel) ?? none,
  );
}
