// The data side of OpenUI's charts (OuiCharts.tsx), with no drawing in it so it can be tested
// (scripts/chart-test.mjs): values as written (what isn't a number is missing, never 0), what a
// pie refuses, and each series' colour slot.

export type ChartKind = "Columns" | "Line" | "Pie";
export type SeriesIn = { name: string; values: unknown[]; color?: string };
export type ChartIn = { kind: ChartKind; title?: string; labels: string[]; series: SeriesIn[]; stacked?: boolean; smooth?: boolean };

/** A value as written: a number, or missing (text, null, NaN). */
const num = (v: unknown): number | null => (typeof v === "number" && Number.isFinite(v) ? v : null);

/** What can be drawn, and what is said under it: values that weren't numbers, lengths that didn't
 *  match, and for a pie, why it isn't drawn. */
export type Note = { k: "missing"; n: number } | { k: "uneven" };
export type Refusal = "pieNegative" | "pieIncomplete" | "empty";
export function prepare(c: ChartIn): { labels: string[]; series: { name: string; values: (number | null)[]; color?: string }[]; notes: Note[]; refuse?: Refusal } {
  const notes: Note[] = [];
  const n = c.labels.length;
  let missing = 0;
  let uneven = false;
  const series = c.series.map((s) => {
    if (s.values.length !== n) uneven = true;
    const values = c.labels.map((_, i) => {
      const v = num(s.values[i]);
      if (v === null && i < s.values.length) missing++;
      return v;
    });
    return { name: s.name, values, color: s.color };
  });
  if (c.kind === "Pie") {
    const vals = series[0]?.values ?? [];
    if (vals.some((v) => v !== null && v < 0)) return { labels: c.labels, series, notes, refuse: "pieNegative" };
    if (missing || uneven || vals.some((v) => v === null)) return { labels: c.labels, series, notes, refuse: "pieIncomplete" };
    if (vals.reduce<number>((a, v) => a + (v ?? 0), 0) === 0) return { labels: c.labels, series, notes, refuse: "empty" };
  }
  if (missing) notes.push({ k: "missing", n: missing });
  if (uneven) notes.push({ k: "uneven" });
  return { labels: c.labels, series, notes };
}

// One colour table per message: a series name is entered the first time it shows in the message and
// keeps that place, so the same name has the same colour in every chart of it. Within one chart no
// two series share a colour: one whose colour is taken there gets the next free one (issue #65 review).
const tables = new Map<string, Map<string, number>>();
function placeOf(msg: string, name: string): number {
  let tb = tables.get(msg);
  if (!tb) tables.set(msg, (tb = new Map()));
  if (!tb.has(name)) tb.set(name, tb.size);
  return tb.get(name)!;
}
/** Each series of one chart: its colour slot (0–7) and its look (0 plain; 1 striped / dashed, 2
 *  dotted, only for a chart of more than 8 series). Own colours are kept and taken out of the free ones. */
// A colour an agent gave a series is kept for that name in the rest of the message too.
const owned = new Map<string, Map<string, string>>();
// Palette slots an agent named itself anywhere in the message (`"chart-3"`): read from the whole
// message before any colour is given, so auto colours keep clear of them in every chart and no
// name's colour changes from one chart to the next (#9 review).
const reserved = new Map<string, Set<number>>();
export function reserveOwn(msg: string, text: string) {
  const now = new Set([...text.matchAll(/"chart-([1-8])"/g)].map((m) => Number(m[1]) - 1));
  const was = reserved.get(msg);
  reserved.set(msg, now);
  if (was && (was.size !== now.size || [...now].some((x) => !was.has(x)))) changed(msg);
}

// A chart already drawn when a later one, still being written, changes the message's table (a slot
// named, a name given its own colour) is drawn again, so a name keeps one colour in all of them
// (#9 review: the first chart drawn, the second then gave a colour).
const watchers = new Map<string, Set<() => void>>();
const due = new Set<string>();
function changed(msg: string) {
  if (due.has(msg)) return;
  due.add(msg);
  // After the render that changed it: never a chart redrawn inside another's drawing.
  queueMicrotask(() => {
    due.delete(msg);
    for (const f of watchers.get(msg) ?? []) f();
  });
}
/** Be told when the message's colour table changes; returns the unsubscribe. */
export function watchColours(msg: string, f: () => void): () => void {
  let s = watchers.get(msg);
  if (!s) watchers.set(msg, (s = new Set()));
  s.add(f);
  return () => s!.delete(f);
}
export function slotsFor(msg: string, names: string[], own: (string | undefined)[] = []): { slot: number; look: number; own?: string }[] {
  let ow = owned.get(msg);
  if (!ow) owned.set(msg, (ow = new Map()));
  const mine = names.map((n, i) => {
    if (own[i] && ow!.get(n) !== own[i]) (ow!.set(n, own[i]!), changed(msg));
    return own[i] ?? ow!.get(n);
  });
  const res = reserved.get(msg) ?? new Set<number>();
  // The slots auto colours come from: the 8 but those reserved (all 8 if every one is).
  const free = [0, 1, 2, 3, 4, 5, 6, 7].filter((x) => !res.has(x));
  const pool = free.length ? free : [0, 1, 2, 3, 4, 5, 6, 7];
  // No two series of one chart alike: an own palette colour takes its slot here too.
  const used = new Set<number>(mine.flatMap((o) => (o?.startsWith("chart-") ? [Number(o.slice(6)) - 1] : [])));
  let round = 0;
  return names.map((n, i) => {
    if (mine[i]) return { slot: -1, look: 0, own: mine[i] };
    if (pool.every((x) => used.has(x))) (used.clear(), round++);
    let k = placeOf(msg, n) % pool.length;
    while (used.has(pool[k])) k = (k + 1) % pool.length;
    used.add(pool[k]);
    return { slot: pool[k], look: Math.min(2, round) };
  });
}
/** Series of this chart whose own colour another name in the message also took: they can't be
 *  told apart by colour, which is said under the chart (the agent chose it, it is kept). */
export function clashes(msg: string, names: string[]): string[][] {
  const ow = owned.get(msg);
  if (!ow) return [];
  const by = new Map<string, string[]>();
  for (const [n, c] of ow) by.set(c.toLowerCase(), [...(by.get(c.toLowerCase()) ?? []), n]);
  return [...by.values()].filter((g) => g.length > 1 && g.some((n) => names.includes(n)));
}
export const OWN = /^(chart-[1-8]|#[0-9a-fA-F]{6})$/;


/** Whether a series' list of values was closed in the source (`[1, 2]` yes, `[1, 2` no): found by its
 *  statement (`b = Series(...)`), or, written inline, by `Series("name"`. */
export function listClosed(src: string, id?: string, name?: string): boolean {
  let from = -1;
  // What was cut off is the last thing written: take the last statement of that id, or the last
  // `Series("name"`, not an earlier chart's (#9 review).
  if (id) {
    const re = new RegExp(`(^|\\n)\\s*${id.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}\\s*=`, "g");
    for (const m of src.matchAll(re)) from = (m.index ?? 0) + m[0].length;
  }
  if (from < 0 && name !== undefined) from = src.lastIndexOf(`Series(${JSON.stringify(name)}`);
  if (from < 0) return false;
  const at = src.indexOf("[", from);
  if (at < 0) return false;
  let depth = 0, quoted = false;
  for (let i = at; i < src.length; i++) {
    const c = src[i];
    if (c === '"' && src[i - 1] !== "\\") quoted = !quoted;
    else if (!quoted && c === "[") depth++;
    else if (!quoted && c === "]" && --depth === 0) return true;
    else if (!quoted && c === "\n" && depth > 0 && /^\s*\w+\s*=/.test(src.slice(i + 1))) return false;
  }
  return false;
}


/** A series' colour from what slotsFor gave it: its own (a palette name or #rrggbb), else its slot
 *  with its look. One way for every kind of chart: a pie read the slot alone, -1 for an own colour,
 *  and drew none (#9 review). */
export function paint(g: { slot: number; look: number; own?: string }, slots: string[]): { color: string; look: number } {
  if (g.own) return { color: g.own.startsWith("chart-") ? slots[Number(g.own.slice(6)) - 1] : g.own, look: 0 };
  return { color: slots[g.slot], look: g.look };
}
