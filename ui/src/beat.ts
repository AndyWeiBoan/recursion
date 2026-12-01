// The streaming caret blinks by this one slow beat instead of a CSS animation. On Linux, WebKitGTK repaints every frame of a running
// CSS animation, steps() or not, and each frame redraws the whole GTK window (its shadow in
// software): one pulsing 8px dot kept a third of a core busy. Here the page changes only when the
// beat does, a few times a second, and not at all when nothing on it moves.
//
// The beat is on <html>: data-blink 0/1 (every 500ms). styles.css reads it.

const TICK = 250;
const BLINKS = ".caret";

let n = 0;
function set(key: string, value: string) {
  const d = document.documentElement.dataset;
  if (d[key] !== value) d[key] = value;
}

function tick() {
  if (document.hidden) return;
  n++;
  if (document.querySelector(BLINKS)) set("blink", String((n >> 1) & 1));
}

export function startBeat() {
  // Nothing moves for those who asked for less motion: everything shows in its "on" state.
  if (matchMedia("(prefers-reduced-motion: reduce)").matches) return;
  setInterval(tick, TICK);
}
