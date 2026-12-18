// New words fading in as they come (plan #11; the voice box shares it, plan #10): only what is
// new since the last render is wrapped, from dim to full. A message streaming is drawn anew on
// every delta, so what arrived a moment ago is wrapped again with its animation already that far
// along (a negative delay): nothing played twice, no flash of words already shown.
// The arithmetic is kept apart from the DOM so it can be tested (scripts/fade-test.mjs).

/** How long a word takes from dim to full. */
export const FADE_MS = 200;
/** More than this many characters at once (a long paste, a tab come back to): shown as they are. */
export const CATCH_UP = 600;

/** Where each run of characters starts and when it came: `[from, to)` arrived at `at`. */
export type Run = { from: number; to: number; at: number };

/** The runs still fading after `len` characters are shown at `now`, given the runs before and how
 *  many characters were shown before (`seen`). Shorter than before (the text redrawn otherwise, a
 *  quote taken out): nothing fades, the count starts again. */
export function step(runs: Run[], seen: number | undefined, len: number, now: number): Run[] {
  const live = runs.filter((r) => now - r.at < FADE_MS && r.to <= len);
  if (seen === undefined || len <= seen) return len < (seen ?? 0) ? [] : live;
  if (len - seen > CATCH_UP) return live;
  return [...live, { from: seen, to: len, at: now }];
}

type State = { seen: number; runs: Run[] };
const states = new Map<string, State>();

/** Whether this computer wants things to move. */
const still = () => typeof matchMedia !== "undefined" && matchMedia("(prefers-reduced-motion: reduce)").matches;

/** The text nodes of `root` that are the message's words: in its markdown (or marked `data-fade`,
 *  the words being said in the chat box), not in a card drawn in it. */
function words(root: HTMLElement): Text[] {
  const out: Text[] = [];
  const walk = document.createTreeWalker(root, NodeFilter.SHOW_TEXT, {
    acceptNode: (n) => {
      const p = n.parentElement;
      if (!p || !p.closest(".md, [data-fade]") || p.closest(".oui, .oui-raw, .caret")) return NodeFilter.FILTER_REJECT;
      return NodeFilter.FILTER_ACCEPT;
    },
  });
  for (let n = walk.nextNode(); n; n = walk.nextNode()) out.push(n as Text);
  return out;
}

/** After a render of message `id` in `root`: wrap what came since the last one (and what is still
 *  fading) so it fades in. `live`: the message is still being written; a message drawn finished
 *  the first time (history, a remount) never fades. */
export function fadeIn(root: HTMLElement | null, id: string, live: boolean) {
  if (!root) return;
  const was = states.get(id);
  if (!live && !was) return;
  const nodes = words(root);
  const len = nodes.reduce((a, n) => a + n.data.length, 0);
  const now = performance.now();
  // A message first seen while written fades in from its start (a long one, the log opened mid-reply: shown as it is).
  const runs = still() || document.hidden ? [] : step(was?.runs ?? [], was ? was.seen : 0, len, now);
  states.set(id, { seen: len, runs });
  // Written: forgotten once the last words are in (a later render of it never fades).
  if (!live) setTimeout(() => states.delete(id), FADE_MS);
  if (!runs.length) return;
  // Already wrapped (a render that didn't redraw the HTML): left as it is.
  if (root.querySelector(".fresh")) return;
  let at = 0;
  for (const n of nodes) {
    const start = at;
    at += n.data.length;
    // Back to front within a node, so the offsets before stay right as it is split.
    for (const r of [...runs].reverse()) {
      // Never between the halves of a character outside the basic plane (an emoji).
      const whole = (i: number) => (i > 0 && i < n.data.length && (n.data.charCodeAt(i) & 0xfc00) === 0xdc00 ? i - 1 : i);
      const a = whole(Math.max(r.from, start) - start);
      // The part after a later run is split off already: what is left of the node is as long as it is.
      const b = Math.min(whole(Math.min(r.to, at) - start), n.data.length);
      if (a >= b) continue;
      const mid = n.splitText(a);
      mid.splitText(b - a);
      const s = document.createElement("span");
      s.className = "fresh";
      s.style.animationDelay = `${-(now - r.at)}ms`;
      mid.replaceWith(s);
      s.append(mid);
    }
  }
}

/** A message gone from the log: forget it. */
export const forget = (id: string) => states.delete(id);
