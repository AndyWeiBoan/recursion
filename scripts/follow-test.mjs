// Following the end of a chat log (ui/src/follow.ts): sending slides down, a slide cut short is
// given up, and scrolled up nothing pulls the view away. Usage: node --test scripts/follow-test.mjs
import { test, mock } from "node:test";
import assert from "node:assert/strict";
import { Follow, SLIDE_MS, atBottom } from "../ui/src/follow.ts";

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
  f.input(true);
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
  const f = new Follow(() => {});
  f.layout(geo(600));
  assert.equal(f.scrolled(geo(243)), false, "not theirs");
  assert.equal(f.stick, true, "still following");
  assert.deepEqual(f.layout(geo(243)), { top: 600, smooth: false }, "the end is put back");
});

test("the wheel going up stops following at once: a reply growing before the scroll event doesn't pull it back", () => {
  const f = new Follow(() => {});
  f.layout(geo(600));
  f.input(true);
  assert.equal(f.stick, false);
  assert.equal(f.layout(geo(590, 1100)), null, "the reply grew: the view stays");
  assert.equal(f.scrolled(geo(500, 1100)), true, "theirs: take where it is");
});

test("the wheel going down at the bottom keeps following", () => {
  const f = new Follow(() => {});
  f.layout(geo(600));
  f.input(false);
  assert.equal(f.stick, true);
  assert.deepEqual(f.layout(geo(600, 1100)), { top: 700, smooth: false });
});

test("a press held in the log (dragging the scrollbar) is the human however long it lasts", () => {
  const f = new Follow(() => {});
  f.layout(geo(600));
  f.hold(true);
  assert.equal(f.scrolled(geo(100)), true);
  f.hold(false);
  f.stick = true;
  assert.equal(f.scrolled(geo(100)), false, "let go: a scroll now isn't theirs");
});

test("where the log puts the view itself is not the human scrolling", () => {
  const f = new Follow(() => {});
  f.stick = false;
  f.mark(320);
  assert.equal(f.scrolled(geo(320)), false, "its own");
  assert.equal(f.scrolled(geo(300)), true, "the next one is the human's");
});

test("going to a message from the bottom stops following, and its scroll counts where it lands", () => {
  const f = new Follow(() => {});
  f.layout(geo(600));
  f.goTo();
  assert.equal(f.stick, false);
  assert.equal(f.scrolled(geo(250)), true);
  assert.equal(f.layout(geo(250, 1200)), null, "a reply growing doesn't pull it back");
});

test("going to a message: its first scroll events, still near the bottom, don't take following back", () => {
  mock.timers.enable({ apis: ["setTimeout"] });
  const view = { g: geo(600) };
  const { f, calls } = follower(view);
  f.layout(view.g);
  f.goTo();
  assert.equal(f.scrolled(geo(590)), false, "on the way");
  assert.equal(f.stick, false);
  assert.equal(f.scrolled(geo(200)), true, "landed: taken");
  mock.timers.tick(SLIDE_MS);
  assert.equal(calls.settle, 0, "nothing left to settle");
  mock.timers.reset();
});

test("going to a message already in view at the bottom: after a while it follows again", () => {
  mock.timers.enable({ apis: ["setTimeout"] });
  const view = { g: geo(600) };
  const { f, calls } = follower(view);
  f.layout(view.g);
  f.goTo();
  mock.timers.tick(SLIDE_MS);
  assert.equal(calls.settle, 1);
  assert.equal(f.stick, true);
  mock.timers.reset();
});

test("a small wheel up at the end leaves it (Chrome slides a notch over several scroll events)", () => {
  const f = new Follow(() => {});
  f.layout(geo(600));
  f.input(true);
  assert.equal(f.reached(geo(590)), false, "10px up, still near the end: left");
  assert.equal(f.scrolled(geo(560)), true, "the rest of the notch is the human's");
  assert.equal(f.layout(geo(560, 1100)), null, "a reply growing doesn't pull it");
  assert.equal(f.reached(geo(540, 1100)), false);
  assert.equal(f.reached(geo(690, 1100)), true, "back down to the end: following again");
});
