import { leaves, type Panel, type Window as Win } from "./types";

/** Windows opened out of a chat (a doc, page, file or terminal) go with the chat's window: the
 * chat's window heads a group, theirs follow it. `under`: a head window's id → the windows in its
 * group, in the session's order; `owner`: a window's id → its head, for those in a group. */
export function windowGroups(windows: Win[], panels: Record<string, Panel>) {
  const chatIn = (w: Win) => leaves(w.root).find((id) => panels[id]?.kind === "workspace");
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
