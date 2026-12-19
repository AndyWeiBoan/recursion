// OpenUI charts' data (ui/src/chartData.ts): what isn't a number is missing, never 0; a pie that
// can't give true shares isn't drawn; colours: same name same colour in a message, never two alike
// in one chart, patterns only past 8. Usage: node --test scripts/chart-test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { listClosed, prepare, reserveOwn, slotsFor, watchColours, clashes } from "../ui/src/chartData.ts";

const cols = (series, labels = ["a", "b", "c"]) => ({ kind: "Columns", labels, series });

test("a value that isn't a number is missing, not 0, and said so", () => {
  const d = prepare(cols([{ name: "x", values: [1, "n/a", null] }]));
  assert.deepEqual(d.series[0].values, [1, null, null]);
  assert.deepEqual(d.notes, [{ k: "missing", n: 2 }]);
});

test("lengths that don't match: only what lines up is drawn, and it says so", () => {
  const d = prepare(cols([{ name: "x", values: [1, 2] }]));
  assert.deepEqual(d.series[0].values, [1, 2, null]);
  assert.deepEqual(d.notes, [{ k: "uneven" }]);
  assert.deepEqual(prepare(cols([{ name: "x", values: [1, 2, 3, 4] }])).series[0].values, [1, 2, 3], "extra values dropped");
});

test("negative values are kept for columns", () => {
  assert.deepEqual(prepare(cols([{ name: "x", values: [5, -3, 2] }])).series[0].values, [5, -3, 2]);
});

test("a pie with a negative, a missing value, uneven lengths or nothing in it isn't drawn", () => {
  const pie = (values, labels = ["a", "b"]) => prepare({ kind: "Pie", labels, series: [{ name: "", values }] }).refuse;
  assert.equal(pie([3, -1]), "pieNegative");
  assert.equal(pie([3, "x"]), "pieIncomplete");
  assert.equal(pie([3]), "pieIncomplete");
  assert.equal(pie([0, 0]), "empty");
  assert.equal(pie([3, 1]), undefined);
});

test("the same name keeps its colour across a message's charts; no two alike in one chart", () => {
  const a = slotsFor("m", ["Claude", "Codex"]);
  const b = slotsFor("m", ["Codex", "Claude", "Gemini"]);
  assert.equal(b[0].slot, a[1].slot, "Codex");
  assert.equal(b[1].slot, a[0].slot, "Claude");
  assert.equal(new Set(b.map((x) => x.slot)).size, 3);
  // Names entered in another chart that fall on the same slot don't collide here.
  for (let i = 0; i < 8; i++) slotsFor("m2", [`n${i}`]);
  const c = slotsFor("m2", ["n0", "late"]); // "late" is the 9th name: slot 0 again, taken
  assert.notEqual(c[0].slot, c[1].slot);
});

test("past 8 series in one chart a colour comes round with a pattern", () => {
  const s = slotsFor("m3", Array.from({ length: 10 }, (_, i) => `s${i}`));
  assert.deepEqual(s.slice(0, 8).map((x) => x.look), [0, 0, 0, 0, 0, 0, 0, 0]);
  assert.deepEqual(s.slice(8).map((x) => x.look), [1, 1]);
  assert.equal(new Set(s.slice(0, 8).map((x) => x.slot)).size, 8);
});

test("an own colour is kept; an auto one never takes the same slot in that chart", () => {
  const s = slotsFor("m4", ["A", "B"], ["chart-1", undefined]);
  assert.equal(s[0].own, "chart-1");
  assert.notEqual(s[1].slot, 0, "chart-1 is slot 0: B gets another");
});

test("a hex colour of its own takes no slot: the other series keep their colours between charts", () => {
  const first = slotsFor("m6", ["b", "c"]);
  const s = slotsFor("m6", ["a", "b", "c"], ["#123456", undefined, undefined]);
  assert.equal(s[1].slot, first[0].slot);
  assert.equal(s[2].slot, first[1].slot);
});

test("an own colour given in one chart stays with that name in the message's other charts", () => {
  slotsFor("m5", ["a"], ["#123456"]);
  assert.equal(slotsFor("m5", ["b", "a"])[1].own, "#123456");
});

test("a series cut off after its list keeps every value; one cut inside its list doesn't (#9 review)", () => {
  assert.equal(listClosed('root = Columns("t", ["a", "b"], [b])\nb = Series("x", [15, 20], "chart-', "b", "x"), true, "by statement");
  assert.equal(listClosed('root = Columns("t", ["a", "b"], [Series("x", [15, 20], "chart-', undefined, "x"), true, "inline");
  assert.equal(listClosed('root = Columns("t", ["a", "b"], [Series("x", [15, 2', undefined, "x"), false, "inline, mid-list");
  assert.equal(listClosed('b = Series("x", [15, 2', "b", "x"), false, "by statement, mid-list");
  assert.equal(listClosed('b = Series("x", ["a]", 2', "b", "x"), false, "a ] inside a string isn't the end");
});

test("two charts with the same series name: the cut-off one is the last, not the first chart's", () => {
  const src = 'a = Columns("1", ["x", "y"], [Series("s", [1, 2])])\nb = Columns("2", ["x", "y"], [Series("s", [15, 2';
  assert.equal(listClosed(src, undefined, "s"), false);
});

test("own palette colours anywhere in the message are kept clear of from the start: nobody changes colour between charts", () => {
  reserveOwn("m7", 'x = Series("A", [1], "chart-1")');
  const first = slotsFor("m7", ["B", "C"]);
  const second = slotsFor("m7", ["A", "B", "C"], ["chart-1", undefined, undefined]);
  assert.ok(first.every((x) => x.slot !== 0), "no auto colour on chart-1");
  assert.equal(second[1].slot, first[0].slot, "B the same in both");
  assert.equal(second[2].slot, first[1].slot, "C the same in both");
});

test("streaming: a later chart naming a slot or giving a name its own colour tells the charts already drawn (#9 review)", async () => {
  reserveOwn("m8", 'a = Columns("1", ["x"], [Series("A", [1])])');
  let told = 0;
  const stop = watchColours("m8", () => told++);
  const before = slotsFor("m8", ["A"]);
  reserveOwn("m8", 'a = Columns("1", ["x"], [Series("A", [1])])\nb = Columns("2", ["x"], [Series("B", [2], "chart-' + (before[0].slot + 1) + '")])');
  slotsFor("m8", ["A"], ["#abcdef"]);
  await Promise.resolve();
  assert.equal(told, 1, "both changes told once, after the render");
  assert.equal(slotsFor("m8", ["A"])[0].own, "#abcdef", "drawn again, A takes its new colour");
  reserveOwn("m8", 'a = Columns("1", ["x"], [Series("A", [1])])\nb = Columns("2", ["x"], [Series("B", [2], "chart-' + (before[0].slot + 1) + '")])');
  slotsFor("m8", ["A"], ["#abcdef"]);
  await Promise.resolve();
  assert.equal(told, 1, "nothing changed: not drawn again");
  stop();
});

test("two names given the same own colour are said to clash; distinct ones aren't", () => {
  slotsFor("m9", ["A", "B"], ["chart-2", "#ABCDEF"]);
  slotsFor("m9", ["C"], ["#abcdef"]);
  assert.deepEqual(clashes("m9", ["A"]), []);
  assert.deepEqual(clashes("m9", ["C"]), [["B", "C"]]);
});

test("a pie keeps the colour a name was given, as the other charts do (#9 review)", async () => {
  const { paint } = await import("../ui/src/chartData.ts");
  const slots = ["#s1", "#s2", "#s3", "#s4", "#s5", "#s6", "#s7", "#s8"];
  slotsFor("m10", ["A"], ["#00ff00"]);
  const pie = slotsFor("m10", ["A", "B"]);
  assert.equal(paint(pie[0], slots).color, "#00ff00", "own hex kept in the pie");
  assert.equal(paint({ slot: -1, look: 0, own: "chart-3" }, slots).color, "#s3");
  assert.equal(paint(pie[1], slots).color, slots[pie[1].slot]);
});
