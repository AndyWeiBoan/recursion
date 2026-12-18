// New words fading in (ui/src/fade.ts): only what is new fades, nothing plays twice.
// Usage: node --test scripts/fade-test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { step, FADE_MS, CATCH_UP } from "../ui/src/fade.ts";

test("what came since the last render is a run of its own; older runs keep their start", () => {
  let r = step([], 0, 10, 0);
  assert.deepEqual(r, [{ from: 0, to: 10, at: 0 }]);
  r = step(r, 10, 25, 50);
  assert.deepEqual(r, [{ from: 0, to: 10, at: 0 }, { from: 10, to: 25, at: 50 }], "the first run isn't started again");
});

test("a run done fading is dropped", () => {
  const r = step([{ from: 0, to: 10, at: 0 }], 10, 12, FADE_MS + 1);
  assert.deepEqual(r, [{ from: 10, to: 12, at: FADE_MS + 1 }]);
});

test("nothing new: nothing added, what is still fading stays", () => {
  assert.deepEqual(step([{ from: 0, to: 5, at: 0 }], 5, 5, 10), [{ from: 0, to: 5, at: 0 }]);
});

test("shorter than before (redrawn otherwise): nothing fades", () => {
  assert.deepEqual(step([{ from: 0, to: 30, at: 0 }], 30, 20, 10), []);
});

test("a big chunk at once is shown as it is", () => {
  assert.deepEqual(step([], 100, 100 + CATCH_UP + 1, 0), []);
});
