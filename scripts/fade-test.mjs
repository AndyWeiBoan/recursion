// New words fading in a piece at a time (ui/src/fade.ts): held until a sentence ends, a piece is
// long enough or a moment has gone by; nothing plays twice.
// Usage: node --test scripts/fade-test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { step, FADE_MS, HOLD_MS, PIECE, CATCH_UP } from "../ui/src/fade.ts";

test("a few characters mid-sentence are held, not shown", () => {
  assert.deepEqual(step([], null, 0, 3, "你好今", 0), { runs: [], held: { from: 0, since: 0 } });
});

test("the end of a sentence shows the held piece whole, from where it was held", () => {
  const a = step([], null, 0, 3, "你好今", 0);
  const b = step(a.runs, a.held, 3, 6, "你好今天好。", 50);
  assert.deepEqual(b, { runs: [{ from: 0, to: 6, at: 50 }], held: null });
});

test("a long piece shows without its sentence ending; a held one shows after a moment", () => {
  assert.equal(step([], null, 0, PIECE, "x".repeat(PIECE), 0).runs.length, 1);
  const a = step([], null, 0, 4, "abcd", 0);
  assert.equal(step(a.runs, a.held, 4, 5, "abcde", HOLD_MS).runs.length, 1);
});

test("a piece fading keeps its start; one done fading is dropped", () => {
  const r = [{ from: 0, to: 6, at: 0 }];
  assert.deepEqual(step(r, null, 6, 8, "ab", 100).runs, r, "still fading, not started again");
  assert.deepEqual(step(r, null, 6, 8, "ab", FADE_MS + 1).runs, []);
});

test("the message written: what is held shows", () => {
  const a = step([], null, 0, 3, "abc", 0);
  assert.equal(step(a.runs, a.held, 3, 3, "abc", 10, true).runs.length, 1);
});

test("shorter than before (a mark closed): what fades or is held stays so, cut to the new length", () => {
  assert.deepEqual(step([{ from: 0, to: 30, at: 0 }], { from: 30, since: 0 }, 35, 33, "", 10), { runs: [{ from: 0, to: 30, at: 0 }], held: { from: 30, since: 0 } });
  assert.deepEqual(step([{ from: 0, to: 30, at: 0 }], null, 30, 28, "", 10).runs, [{ from: 0, to: 28, at: 0 }]);
});

test("a big chunk at once is shown as it is", () => {
  assert.deepEqual(step([], null, 100, 100 + CATCH_UP + 1, "x", 0), { runs: [], held: null });
});
