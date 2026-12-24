// New words coming in as Claude's app shows them (plan #11; the voice box shares it, plan #10):
// at an even pace, not in the bursts they arrive in, each character fading from unseen to full as
// the reveal passes it, so the end of what is written is a soft edge moving on. What came and
// isn't revealed yet isn't laid out: the reply grows as it is revealed. The reveal runs a
// little behind what came, faster the further behind it is. A message streaming is drawn anew on
// every delta: what is still fading is wrapped again with its animation that far along (a
// negative delay), nothing played twice. (Before: held till a sentence ended, then the sentence
// faded in whole: it read stiff.)
// The arithmetic is kept apart from the DOM so it can be tested (scripts/fade-test.mjs).

/** How long a character takes from unseen to full: the length of the soft edge. */
export const FADE_MS = 360;
/** The reveal aims to be this far behind what came (seconds): it shows what is behind in about this long. */
export const LAG_S = 1;
/** Never slower than this (characters a second), so the last words of a pause don't crawl. */
export const MIN_CPS = 30;
/** Nor faster, while it isn't far behind: an even pace one can follow. Shown faster, a line of a
 *  quick model came in all at once, "a lump", the human said. */
export const MAX_CPS = 90;
/** This far behind (characters), the pace is let go to catch up. */
export const FAR = 300;
/** More than this many characters behind (a long paste, a tab come back to): shown as they are. */
export const CATCH_UP = 600;

/** Characters `[from, to)` began to show at `at`. */
export type Run = { from: number; to: number; at: number };

/** Where the reveal is after `dt` seconds, from `shown` with `len` come. `live`: still written
 *  (once it is done, the rest comes twice as fast). */
export function advance(shown: number, len: number, dt: number, live = true): number {
  const left = len - shown;
  if (left <= 0) return len;
  const want = left / (live ? LAG_S : LAG_S / 2);
  const cps = left > FAR ? want : Math.max(MIN_CPS, Math.min(live ? MAX_CPS : MAX_CPS * 2, want));
  return Math.min(len, shown + cps * dt);
}

/** The pieces `text` (starting at `offset`) is revealed by: a character each for Chinese,
 *  Japanese and the like, a word (with the spaces after it) each for the rest. */
export function chunks(text: string, offset = 0): [number, number][] {
  const out: [number, number][] = [];
  const wide = (c: number) => c >= 0x2e80;
  let start = 0;
  for (let i = 0; i < text.length; i++) {
    const c = text.charCodeAt(i);
    // The second half of a character outside the basic plane goes with its first.
    if ((c & 0xfc00) === 0xd800) continue;
    const next = i + 1 < text.length ? text.charCodeAt(i + 1) : -1;
    const space = /\s/.test(text[i]);
    const end = next < 0 || wide(c) || (wide(next) && !space) || (space && !/\s/.test(text[i + 1]));
    if (end) {
      out.push([offset + start, offset + i + 1]);
      start = i + 1;
    }
  }
  return out;
}

type State = { len: number; shown: number; runs: Run[]; root: HTMLElement; live: boolean; running: boolean; last: number; done?: ReturnType<typeof setTimeout> };
const states = new Map<string, State>();

const growers = new Set<() => void>();
/** Calls `f` once in each frame in which revealed words made replies grow, before it is drawn:
 *  between renders no one else knows of it. */
export function onGrown(f: () => void): () => void {
  growers.add(f);
  return () => void growers.delete(f);
}

/** Whether a reply is being revealed now (growing between renders: the log follows it). */
export const revealing = () => [...states.values()].some((s) => s.running);

/** Whether this computer wants things to move. */
export const still = () => typeof matchMedia !== "undefined" && matchMedia("(prefers-reduced-motion: reduce)").matches;

/** The line breaks between a table's rows and cells: no words. Wrapped in a span, one stood in a row
 *  as a cell of its own, and the row's cells moved over by one. */
const TABLE_PARTS = new Set(["TABLE", "THEAD", "TBODY", "TFOOT", "TR", "COLGROUP"]);
const between = (n: Text) => TABLE_PARTS.has(n.parentElement?.nodeName ?? "") && !n.data.trim();

/** The text nodes of `root` that are the message's words: in its markdown (or marked `data-fade`,
 *  the words being said in the chat box), not in a card drawn in it. Not a table's either (drawn
 *  whole once written: WorkspaceView holds it till then), nor the line said in its place. */
function words(root: HTMLElement): Text[] {
  const out: Text[] = [];
  // Each markdown block walked on its own (cards are never inside one): no ancestor looked up per
  // word, which on a long reply was most of the cost.
  for (const box of root.querySelectorAll<HTMLElement>(".md, [data-fade]")) {
    if (box.parentElement?.closest(".md, [data-fade]")) continue;
    const walk = document.createTreeWalker(box, NodeFilter.SHOW_ELEMENT | NodeFilter.SHOW_TEXT, (n) =>
      n.nodeName === "TABLE" || (n as Element).classList?.contains("md-held") ? NodeFilter.FILTER_REJECT : NodeFilter.FILTER_ACCEPT,
    );
    for (let n = walk.nextNode(); n; n = walk.nextNode()) if (n.nodeType === Node.TEXT_NODE && !n.parentElement?.classList.contains("caret") && !between(n as Text)) out.push(n as Text);
  }
  return out;
}

/** Wraps `[from, to)` of the words in spans of `cls` (fading for `delay` ms already, or held:
 *  those carry where they start, for the reveal to find). `ranges` in order. Words in such a span
 *  already (a reply's finished blocks aren't drawn anew) keep it. */
function wrap(nodes: Text[], ranges: { from: number; to: number; cls: string; delay: number }[]) {
  if (!ranges.length) return;
  const first = ranges[0].from;
  let at = 0;
  for (const n of nodes) {
    const start = at;
    at += n.data.length;
    if (at <= first || n.parentElement?.closest(".fade-in, .fade-held")) continue;
    // Back to front within a node, so the offsets before stay right as it is split.
    for (let k = ranges.length - 1; k >= 0; k--) {
      const r = ranges[k];
      if (r.from >= at) continue;
      if (r.to <= start) break;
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
      if (r.cls === "fade-held") s.dataset.at = String(r.from);
      mid.replaceWith(s);
      s.append(mid);
    }
  }
}

/** Where each table row's words are, `[from, to)`: a row shows whole. Revealed a character at a
 *  time, the table worked out its columns anew every frame and shook (with lists, the worst). */
function rows(nodes: Text[]): [number, number][] {
  const out: [number, number][] = [];
  let at = 0, row: Element | null = null;
  for (const n of nodes) {
    const tr = n.parentElement?.closest("tr") ?? null;
    if (tr && tr === row) out[out.length - 1][1] = at + n.data.length;
    else if (tr) out.push([at, at + n.data.length]);
    row = tr;
    at += n.data.length;
  }
  return out;
}

/** `pieces` with those in a table row made one, from where it is still unseen to the row's end. */
export function byRow(pieces: [number, number][], rows: [number, number][]): [number, number][] {
  const out: [number, number][] = [];
  for (const [f, t] of pieces) {
    const r = rows.find(([a, b]) => f >= a && f < b);
    if (!r) out.push([f, t]);
    else if (!out.length || out[out.length - 1][1] <= f) out.push([f, r[1]]);
  }
  return out;
}

/** A block whose words are all still unseen (a list item, a paragraph, a table row) isn't laid out
 *  either: its bullet or its empty row stood there before its words. Shown as its first word is. */
const BLOCKS = "li, p, tr, table, ul, ol, h1, h2, h3, h4, h5, h6, blockquote, pre";
function hideEmpty(root: HTMLElement) {
  for (const b of root.querySelectorAll(BLOCKS)) {
    const walk = document.createTreeWalker(b, NodeFilter.SHOW_TEXT);
    let any = false, shown = false;
    for (let n = walk.nextNode(); n; n = walk.nextNode()) {
      if (!(n as Text).data.trim()) continue;
      any = true;
      if (!n.parentElement?.closest(".fade-held")) {
        shown = true;
        break;
      }
    }
    if (any && !shown) b.classList.add("fade-block");
  }
}

// All replies being revealed go on in one frame callback, and what grew is told once after: a frame
// each, with three agents writing the log was laid out three times a frame.
let loop = 0;
const go = () => void (loop ||= requestAnimationFrame(frame));
function frame() {
  loop = 0;
  const now = performance.now();
  let grew = false, more = false;
  for (const [id, st] of states) {
    if (!st.running) continue;
    if (tick(id, st, now)) grew = true;
    if (st.running) more = true;
  }
  if (more) go();
  if (grew) growers.forEach((f) => f());
}

/** One frame of a reply's reveal: on past what came since, the spans it passed start fading.
 *  Whether more of it shows. */
function tick(id: string, st: State, now: number): boolean {
  const dt = Math.min(0.1, (now - st.last) / 1000);
  st.last = now;
  const a = Math.floor(st.shown);
  st.shown = advance(st.shown, st.len, dt, st.live);
  const b = Math.floor(st.shown);
  if (b > a) {
    st.runs.push({ from: a, to: b, at: now });
    for (const s of st.root.querySelectorAll<HTMLElement>(".fade-held")) {
      if (Number(s.dataset.at) >= b) break;
      s.className = "fade-in";
      for (let e = s.closest(".fade-block"); e; e = e.parentElement?.closest(".fade-block") ?? null) e.classList.remove("fade-block");
    }
  }
  st.runs = st.runs.filter((r) => now - r.at < FADE_MS);
  if (st.shown >= st.len) {
    st.running = false;
    // Written and all shown: forgotten once the last has faded in (a later render never fades).
    if (!st.live) st.done = setTimeout(() => states.get(id) === st && states.delete(id), FADE_MS);
  }
  return b > a;
}

/** After a render of message `id` in `root`: what came is wrapped, revealed or fading as far as
 *  the reveal got and unseen past it, and the reveal goes on. `live`: the message is still being
 *  written; a message drawn finished the first time (history, a remount) never fades. */
export function fadeIn(root: HTMLElement | null, id: string, live: boolean) {
  if (!root) return;
  const was = states.get(id);
  if (!live && !was) return;
  const nodes = words(root);
  const len = nodes.reduce((a, n) => a + n.data.length, 0);
  const now = performance.now();
  const st: State = was ?? { len, shown: 0, runs: [], root, live, running: false, last: now };
  states.set(id, st);
  clearTimeout(st.done);
  st.len = len;
  st.root = root;
  st.live = live;
  // Shorter than before (a mark closed: `**word` drawn bold, two stars gone): cut to it.
  st.shown = Math.min(st.shown, len);
  st.runs = st.runs.filter((r) => now - r.at < FADE_MS && r.from < len).map((r) => ({ ...r, to: Math.min(r.to, len) }));
  // Far behind, or nothing to move: shown as it is.
  if (still() || document.hidden || len - st.shown > CATCH_UP) (st.shown = len), (st.runs = []);
  // Nothing held any more, what is still wrapped from before included (the reveal won't pass it again).
  if (st.shown >= len) {
    for (const s of root.querySelectorAll(".fade-held")) s.className = "";
    for (const e of root.querySelectorAll(".fade-block")) e.classList.remove("fade-block");
  }
  // What is wrapped already stays as it is: only what was drawn anew is wrapped. (Looked at as a
  // whole, a reply whose finished blocks still faded let the new words after them show at once.)
  let text = "";
  const from = Math.floor(st.shown);
  if (from < len) {
    let at = 0;
    for (const n of nodes) {
      const a = Math.max(from - at, 0);
      if (a < n.data.length) text += n.data.slice(a);
      at += n.data.length;
    }
  }
  wrap(nodes, [
    ...st.runs.map((r) => ({ from: r.from, to: r.to, cls: "fade-in", delay: now - r.at })),
    ...byRow(chunks(text, from), rows(nodes)).map(([f, t]) => ({ from: f, to: t, cls: "fade-held", delay: 0 })),
  ]);
  hideEmpty(root);
  if (st.shown < len && !st.running) {
    st.last = now;
    st.running = true;
    go();
  } else if (st.shown >= len && !live && !st.running) st.done = setTimeout(() => states.get(id) === st && states.delete(id), FADE_MS);
}

/** A message gone from the view (the chat left mid-reply, a recording over): its reveal stopped and
 *  its drawing let go. Only if it is still that drawing's: a newer one of the same id stays. */
export function forget(id: string, root?: HTMLElement | null) {
  const st = states.get(id);
  if (!st || (root && st.root !== root)) return;
  clearTimeout(st.done);
  states.delete(id);
}
