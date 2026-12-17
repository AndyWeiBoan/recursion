// Following the end of a chat log (ui/src/follow.ts): sending slides down, a slide cut short is
// given up, and scrolled up nothing pulls the view away. Usage: node --test scripts/follow-test.mjs
import { test, mock } from "node:test";
import assert from "node:assert/strict";
import { Follow, SLIDE_MS, INPUT_MS, atBottom } from "../ui/src/follow.ts";

// A log 1000px tall in a 400px view: the end is at 600.
const geo = (scrollTop, scrollHeight = 1000, clientHeight = 400) => ({ scrollTop, scrollHeight, clientHeight });

// What the component does when a slide is given up: take where the view is, as a scroll would.
function follower(view) {
  const calls = { settle: 0 };
  const f = new Follow(() => {
    calls.settle++;
    f.stick = atBottom(view.g);
  });
  return { f, calls };
}

test("at the bottom, new content keeps the end in view, at once", () => {
  const { f } = follower({ g: geo(600) });
  assert.equal(f.layout(geo(600)), null, "already at the bottom");
  assert.deepEqual(f.layout(geo(600, 1100)), { top: 700, smooth: false });
  assert.equal(f.layout(geo(700, 1100)), null, "the end didn't move: the view is left alone");
});

test("sending from history slides down; its own scroll events aren't the human leaving", () => {
  mock.timers.enable({ apis: ["setTimeout"] });
  const { f, calls } = follower({ g: geo(600) });
  f.layout(geo(600));
  f.stick = false;
  f.sent();
  assert.deepEqual(f.layout(geo(600, 1200)), { top: 800, smooth: true });
  assert.equal(f.jumping, true);
  assert.equal(f.scrolled(geo(650, 1200)), false, "on the way down");
  assert.equal(f.scrolled(geo(790, 1200)), false, "at the bottom");
  assert.equal(f.jumping, false);
  mock.timers.tick(SLIDE_MS);
  assert.equal(calls.settle, 0, "got there: nothing to give up");
  mock.timers.reset();
});

test("sending from the bottom keeps the latest message visible without an animation", () => {
  const { f } = follower({ g: geo(600) });
  f.layout(geo(600));
  f.sent();
  assert.deepEqual(f.layout(geo(600, 1230)), { top: 830, smooth: false });
  assert.equal(f.jumping, false);
});

test("typing that grows the composer keeps a bottom-pinned chat pinned", () => {
  const { f } = follower({ g: geo(600) });
  f.layout(geo(600));
  assert.deepEqual(f.layout(geo(600, 1000, 360)), { top: 640, smooth: false });
  assert.equal(f.layout(geo(640, 1000, 360)), null, "typing with the same height leaves scroll alone");
});

test("a slide that moves on as the reply grows slides to the new end", () => {
  const { f } = follower({ g: geo(600) });
  f.layout(geo(600));
  f.stick = false;
  f.sent();
  f.layout(geo(600, 1200));
  assert.deepEqual(f.layout(geo(700, 1300)), { top: 900, smooth: true });
  f.dispose();
});

test("a slide cut short is given up: the view's real place is taken, jump to latest can show", () => {
  mock.timers.enable({ apis: ["setTimeout"] });
  const view = { g: geo(600) };
  const { f, calls } = follower(view);
  f.layout(view.g);
  f.stick = false;
  f.sent();
  f.layout(geo(600, 1200));
  view.g = geo(650, 1200); // it stopped half-way, with no more scroll events
  mock.timers.tick(SLIDE_MS);
  assert.equal(f.jumping, false);
  assert.equal(calls.settle, 1);
  assert.equal(f.stick, false, "not at the bottom: not following");
  assert.equal(f.layout(geo(650, 1250)), null, "typing, a reply growing: nothing pulls the view");
  mock.timers.reset();
});

test("the human's wheel during a slide takes over: their scroll counts at once", () => {
  mock.timers.enable({ apis: ["setTimeout"] });
  const { f, calls } = follower({ g: geo(600) });
  f.layout(geo(600));
  f.toLatest();
  f.input();
  assert.equal(f.scrolled(geo(300)), true, "a scroll by the human: settle");
  mock.timers.tick(SLIDE_MS);
  assert.equal(calls.settle, 0, "the timer has nothing left to give up");
  mock.timers.reset();
});

test("while sliding, scroll events near the top don't count (no earlier messages drawn mid-slide)", () => {
  const { f } = follower({ g: geo(100) });
  f.stick = false;
  f.toLatest();
  assert.equal(f.scrolled(geo(150)), false);
  f.dispose();
});

test("scrolled up, content growing or the box resizing doesn't move the view", () => {
  const { f } = follower({ g: geo(200) });
  f.stick = false;
  assert.equal(f.layout(geo(200, 1100)), null);
  assert.equal(f.layout(geo(200, 1100, 350)), null);
});

// The browser moves the view by itself now and then while the end is followed (a node above put
// back, a height gone and back in one change): measured in WebKit, about 1 send in 12 showed "Jump
// to latest" mid-reply and stopped following. Only the human's own input leaves the bottom.
test("following the end, a scroll the human didn't make doesn't leave the bottom: the end is taken back", () => {
  let t = 0;
  const f = new Follow(() => {}, SLIDE_MS, () => t);
  f.layout(geo(600));
  t = 5000;
  assert.equal(f.scrolled(geo(243)), false, "not theirs");
  assert.equal(f.stick, true, "still following");
  assert.deepEqual(f.layout(geo(243)), { top: 600, smooth: false }, "the end is put back");
});

test("the human's wheel, a key or touch leaves the bottom; long after it, a scroll is no longer theirs", () => {
  let t = 0;
  const f = new Follow(() => {}, SLIDE_MS, () => t);
  f.layout(geo(600));
  f.input();
  t = 200;
  assert.equal(f.scrolled(geo(300)), true, "theirs: take where it is");
  f.stick = false;
  // Back at the bottom by their own hand, then much later the browser moves it.
  f.stick = true;
  f.layout(geo(600));
  t = 200 + INPUT_MS + 1;
  assert.equal(f.scrolled(geo(300)), false);
});

test("a press held in the log (dragging the scrollbar) is the human however long it lasts", () => {
  let t = 0;
  const f = new Follow(() => {}, SLIDE_MS, () => t);
  f.layout(geo(600));
  f.hold(true);
  t = 10 * INPUT_MS;
  assert.equal(f.scrolled(geo(100)), true);
  f.hold(false);
  f.stick = true;
  t = 20 * INPUT_MS;
  assert.equal(f.scrolled(geo(100)), false, "let go long ago");
});
