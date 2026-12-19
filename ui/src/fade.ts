// New words fading in as they come (plan #11; the voice box shares it, plan #10). Not word by word:
// what comes is held, its room kept but unseen, until a piece of it is there (a sentence ended, a
// line, a couple of dozen characters, or a moment gone by), and that piece fades in whole. Calmer
// to read, and far fewer pieces to animate. A message streaming is drawn anew on every delta, so
// a piece still fading is wrapped again with its animation already that far along (a negative
// delay): nothing played twice, no flash of words already shown.
// The arithmetic is kept apart from the DOM so it can be tested (scripts/fade-test.mjs).

/** How long a piece takes from unseen to full. */
export const FADE_MS = 320;
/** The longest a piece is held before it shows, whatever came. */
export const HOLD_MS = 260;
/** A piece this long shows without waiting for the end of its sentence. */
export const PIECE = 24;
/** More than this many characters at once (a long paste, a tab come back to): shown as they are. */
export const CATCH_UP = 600;

/** Where each piece starts and when it began to show: `[from, to)` from `at`. */
export type Run = { from: number; to: number; at: number };
/** What came and isn't shown yet: from `from`, held since `since`. */
export type Held = { from: number; since: number } | null;

/** The end of a sentence or a line: a piece shows there. */
const END = /[。！？；.!?;:：\n]\s*$/;

/** After `len` characters are drawn at `now` (`added`: the characters past what was shown, or
 *  held, before): the pieces still fading and what is held. `seen`: how many were drawn before.
 *  `last`: the message is written, everything shows. */
export function step(runs: Run[], held: Held, seen: number, len: number, added: string, now: number, last = false): { runs: Run[]; held: Held } {
  // Shorter than before (a mark closed: `**word` drawn bold, two stars gone): what is fading or
  // held stays so, cut to the new length; it was a reset, and what was held showed all at once.
  const live = runs.filter((r) => now - r.at < FADE_MS).map((r) => ({ ...r, to: Math.min(r.to, len) })).filter((r) => r.from < r.to);
  const from = Math.min(held?.from ?? seen, len);
  if (held && held.from >= len) held = null;
  if (len <= from) return { runs: live, held };
  if (len - from > CATCH_UP) return { runs: live, held: null };
  const since = held?.since ?? now;
  const show = last || END.test(added) || len - from >= PIECE || now - since >= HOLD_MS;
  return show ? { runs: [...live, { from, to: len, at: now }], held: null } : { runs: live, held: { from, since } };
}

type State = { seen: number; runs: Run[]; held: Held; root: HTMLElement; timer?: ReturnType<typeof setTimeout> };
const states = new Map<string, State>();

/** Whether this computer wants things to move. */
const still = () => typeof matchMedia !== "undefined" && matchMedia("(prefers-reduced-motion: reduce)").matches;

/** The text nodes of `root` that are the message's words: in its markdown (or marked `data-fade`,
 *  the words being said in the chat box), not in a card drawn in it. */
function words(root: HTMLElement): Text[] {
  const out: Text[] = [];
  // Each markdown block walked on its own (cards are never inside one): no ancestor looked up per
  // word, which on a long reply was most of the cost.
  for (const box of root.querySelectorAll<HTMLElement>(".md, [data-fade]")) {
    if (box.parentElement?.closest(".md, [data-fade]")) continue;
    const walk = document.createTreeWalker(box, NodeFilter.SHOW_TEXT);
    for (let n = walk.nextNode(); n; n = walk.nextNode()) if (!n.parentElement?.classList.contains("caret")) out.push(n as Text);
  }
  return out;
}

/** Wraps `[from, to)` of the words in spans of `cls` (a piece fading for `delay` ms already, or held). */
function wrap(nodes: Text[], ranges: { from: number; to: number; cls: string; delay: number }[]) {
  const first = Math.min(...ranges.map((r) => r.from));
  let at = 0;
  for (const n of nodes) {
    const start = at;
    at += n.data.length;
    if (at <= first) continue;
    // Back to front within a node, so the offsets before stay right as it is split.
    for (const r of [...ranges].reverse()) {
      // Never between the halves of a character outside the basic plane (an emoji).
      const whole = (i: number) => (i > 0 && i < n.data.length && (n.data.charCodeAt(i) & 0xfc00) === 0xdc00 ? i - 1 : i);
      const a = whole(Math.max(r.from, start) - start);
      // The part after a later range is split off already: what is left of the node is as long as it is.
      const b = Math.min(whole(Math.min(r.to, at) - start), n.data.length);
      if (a >= b) continue;
      // From the node's start: the node itself (splitting at 0 left an empty node before it). It is
      // the last range of the node to be done, so nothing after uses it.
      const mid = a > 0 ? n.splitText(a) : n;
      if (b - a < mid.data.length) mid.splitText(b - a);
      const s = document.createElement("span");
      s.className = r.cls;
      if (r.delay) s.style.animationDelay = `${-r.delay}ms`;
      mid.replaceWith(s);
      s.append(mid);
    }
  }
}

/** What is held shows now: its spans start fading where they are (no redraw needed). */
function release(id: string) {
  const st = states.get(id);
  if (!st?.held) return;
  st.runs = [...st.runs, { from: st.held.from, to: st.seen, at: performance.now() }];
  st.held = null;
  st.root.querySelectorAll(".fade-held").forEach((s) => (s.className = "fade-in"));
}

/** After a render of message `id` in `root`: what came since the last one is held or shown as a
 *  piece fading in (and what is still fading wrapped again). `live`: the message is still being
 *  written; a message drawn finished the first time (history, a remount) never fades. */
export function fadeIn(root: HTMLElement | null, id: string, live: boolean) {
  if (!root) return;
  const was = states.get(id);
  if (!live && !was) return;
  const nodes = words(root);
  const len = nodes.reduce((a, n) => a + n.data.length, 0);
  const now = performance.now();
  const seen = was?.seen ?? 0;
  const from = was?.held?.from ?? seen;
  // Only the text past what was shown is looked at, for where a sentence ends.
  let added = "";
  if (len > from) {
    let at = 0;
    for (const n of nodes) {
      const a = Math.max(from - at, 0);
      if (a < n.data.length) added += n.data.slice(a);
      at += n.data.length;
    }
  }
  // A message first seen while written fades in from its start (a long one, the log opened mid-reply: shown as it is).
  const next = still() || document.hidden ? { runs: [], held: null } : step(was?.runs ?? [], was?.held ?? null, seen, len, added, now, !live);
  if (was?.timer) clearTimeout(was.timer);
  const st: State = { seen: len, runs: next.runs, held: next.held, root };
  states.set(id, st);
  // Held: it shows by itself after a moment, even if nothing more comes.
  if (st.held) st.timer = setTimeout(() => release(id), Math.max(0, HOLD_MS - (now - st.held.since)));
  // Written: forgotten once the last piece is in (a later render of it never fades).
  if (!live) setTimeout(() => states.get(id) === st && states.delete(id), FADE_MS);
  // Already wrapped (a render that didn't redraw the HTML): the spans are kept, but what was held
  // and isn't now (the reply ended with the same HTML) shows. Left held, its last words stayed
  // unseen for good (#9 review).
  if (root.querySelector(".fade-in, .fade-held")) {
    if (!st.held) root.querySelectorAll(".fade-held").forEach((s) => (s.className = "fade-in"));
    return;
  }
  if (!st.runs.length && !st.held) return;
  wrap(nodes, [
    ...st.runs.map((r) => ({ from: r.from, to: r.to, cls: "fade-in", delay: now - r.at })),
    ...(st.held ? [{ from: st.held.from, to: len, cls: "fade-held", delay: 0 }] : []),
  ]);
}

/** A message gone from the view (the chat left mid-reply, a recording over): its timer stopped and
 *  its drawing let go. Only if it is still that drawing's: a newer one of the same id stays. */
export function forget(id: string, root?: HTMLElement | null) {
  const st = states.get(id);
  if (!st || (root && st.root !== root)) return;
  clearTimeout(st.timer);
  states.delete(id);
}
