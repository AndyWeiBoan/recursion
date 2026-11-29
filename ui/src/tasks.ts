// A plan's steps, as the daemon works them out (agents/todos.rs): tasks next to each other with the
// same non-zero group are one step, run alongside; a step is open once the one before it is
// through (each of its tasks done, or failed and let go, except the don't-wait ones); a failed
// task stops the plan until it is done after all or let go.
import type { Todo } from "./types";

/** Runs of task indexes (what's put away in a todo list's 完成區 is in none). */
export function steps(items: Todo[]): number[][] {
  const out: number[][] = [];
  items.forEach((t, i) => {
    if (t.archived) return;
    const last = out[out.length - 1];
    if (last && t.group && items[last[0]].group === t.group) last.push(i);
    else out.push([i]);
  });
  return out;
}

/** Each task's place: 1, 2.1, 2.2… (none for what's put away) */
export function labels(items: Todo[]): string[] {
  const out: string[] = items.map(() => "");
  steps(items).forEach((s, si) => s.forEach((i, k) => (out[i] = s.length > 1 ? `${si + 1}.${k + 1}` : `${si + 1}`)));
  return out;
}

export const through = (t: Todo) => t.state === "done" || (t.state === "failed" && !!t.ignored);

/** The open step's index (past the end when every step is through). */
export function openStep(items: Todo[], st = steps(items)): number {
  const i = st.findIndex((s) => s.some((j) => !items[j].detach && !through(items[j])));
  return i < 0 ? st.length : i;
}

/** The failed task the plan is stopped at. */
export const stopper = (items: Todo[]) => items.findIndex((t) => t.state === "failed" && !t.ignored && !t.archived);

/** Who it is with: on it now, who finished it, or who last failed it. */
export function actor(t: Todo): string | undefined {
  if (t.state === "doing") return t.worker;
  if (t.state === "done") return t.done_by;
  if (t.state === "failed") return [...(t.log ?? [])].reverse().find((e) => e.what === "fail")?.by;
}
