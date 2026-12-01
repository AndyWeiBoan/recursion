// What shows an agent at work (blinking dots and badges, the three dots, spinners) moves by this
// one slow beat instead of CSS animations. On Linux, WebKitGTK repaints every frame of a running
// CSS animation, steps() or not, and each frame redraws the whole GTK window (its shadow in
// software): one pulsing 8px dot kept a third of a core busy. Here the page changes only when the
// beat does, a few times a second, and not at all when nothing on it moves.
//
// The beat is on <html>: data-blink 0/1 (every 500ms), data-dot 0/1/2 (the dot lit, every 500ms),
// data-turn 0-7 (a spinner's eighth of a turn, every 250ms). styles.css reads them.

const TICK = 250;
const BLINKS = ".tree-agent.st-thinking, .tree-agent.st-starting, .chip.st-thinking, .chip.st-starting, .caret, .td-row.st-replying, .mcp-dot.busy, .task-breathe, .brand.run.on-screen, .dots";
const TURNS = ".spin, .usage-refresh.spinning";

let n = 0;
function set(key: string, value: string) {
  const d = document.documentElement.dataset;
  if (d[key] !== value) d[key] = value;
}

function tick() {
  if (document.hidden) return;
  n++;
  if (document.querySelector(BLINKS)) {
    set("blink", String((n >> 1) & 1));
    set("dot", String((n >> 1) % 3));
  }
  if (document.querySelector(TURNS)) set("turn", String(n % 8));
}

export function startBeat() {
  // Nothing moves for those who asked for less motion: everything shows in its "on" state.
  if (matchMedia("(prefers-reduced-motion: reduce)").matches) return;
  setInterval(tick, TICK);
}
