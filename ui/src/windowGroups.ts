import { leaves, type Panel, type PanelKind, type Window as Win } from "./types";

export const GROUP_AT = 3;

/** Windows opened out of a chat (a doc, page, file or terminal) go with the chat's window: the
 * chat's window heads a group, theirs follow it. `under`: a head window's id → the windows in its
 * group, in the session's order; `owner`: a window's id → its head, for those in a group. */
export function windowGroups(windows: Win[], panels: Record<string, Panel>) {
  // A task's chat (project mode) is no chat of its own: it goes with the agent chat it came out of.
  const chatIn = (w: Win) => leaves(w.root).find((id) => panels[id]?.kind === "workspace" && !panels[id]?.task);
  const homeOf = new Map<string, Win>();
  for (const w of windows) {
    const c = chatIn(w);
    if (c) homeOf.set(c, w);
  }
  const owner = new Map<string, Win>();
  const under = new Map<string, Win[]>();
  for (const w of windows) {
    if (chatIn(w)) continue;
    for (const id of [w.focus, ...leaves(w.root)]) {
      const head = homeOf.get(panels[id]?.from ?? "");
      if (head && head !== w) {
        owner.set(w.id, head);
        under.set(head.id, [...(under.get(head.id) ?? []), w]);
        break;
      }
    }
  }
  return { owner, under };
}

/** Among `rest` (windows not riding in a group): a window of one panel goes by that panel's kind,
 * and GROUP_AT or more of one kind (not chats: they stay in plain sight) fold into one. */
export function kindGroups(rest: Win[], panels: Record<string, Panel>, under: Map<string, Win[]>) {
  const kindOf = (w: Win): PanelKind | null => (leaves(w.root).length === 1 && !under.has(w.id) ? (panels[w.focus]?.kind ?? null) : null);
  const counts = new Map<PanelKind, number>();
  for (const w of rest) {
    const k = kindOf(w);
    if (k) counts.set(k, (counts.get(k) ?? 0) + 1);
  }
  const crowded = new Set([...counts].filter(([k, n]) => n >= GROUP_AT && k !== "workspace").map(([k]) => k));
  return { kindOf, crowded };
}
