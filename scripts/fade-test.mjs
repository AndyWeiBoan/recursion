// New words revealed at an even pace, each fading in (ui/src/fade.ts): how far the reveal gets,
// and the pieces it reveals by.
// Usage: node --test scripts/fade-test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { advance, chunks, FAR, MAX_CPS, MIN_CPS } from "../ui/src/fade.ts";

test("the reveal goes at an even pace, never past what came", () => {
  let shown = 0;
  for (let i = 0; i < 60; i++) shown = advance(shown, 200, 1 / 60);
  assert.ok(shown > MAX_CPS * 0.9 && shown <= MAX_CPS + 1e-9, `about MAX_CPS in a second, not all at once (${shown})`);
  assert.equal(advance(99.5, 100, 1), 100);
  assert.equal(advance(100, 100, 1), 100);
});

test("far behind, the pace is let go to catch up", () => {
  assert.ok(advance(0, FAR * 3, 0.1) > MAX_CPS * 0.1 * 2);
});

test("a little behind, it still goes at least MIN_CPS; done, it goes faster", () => {
  assert.ok(Math.abs(advance(0, 3, 0.01) - MIN_CPS * 0.01) < 1e-9);
  assert.ok(advance(0, 100, 0.05, false) > advance(0, 100, 0.05, true));
});

test("Chinese by the character, English by the word with its spaces", () => {
  assert.deepEqual(chunks("你好，世界"), [[0, 1], [1, 2], [2, 3], [3, 4], [4, 5]]);
  assert.deepEqual(chunks("hello big world", 10), [[10, 16], [16, 20], [20, 25]]);
  assert.deepEqual(chunks("ok 好"), [[0, 3], [3, 4]]);
});

test("an emoji isn't cut between its halves", () => {
  assert.deepEqual(chunks("a😀b"), [[0, 1], [1, 3], [3, 4]]);
  assert.deepEqual(chunks("好😀"), [[0, 1], [1, 3]]);
});

test("a table row shows whole, from where it is still unseen", async () => {
  const { byRow } = await import("../ui/src/fade.ts");
  assert.deepEqual(byRow([[0, 1], [1, 2], [5, 6], [6, 7], [9, 10]], [[4, 8]]), [[0, 1], [1, 2], [5, 8], [9, 10]]);
});
