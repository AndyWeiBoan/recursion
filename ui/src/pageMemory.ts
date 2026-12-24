// The WebView frees what the page is done with when it sees fit, which for a page left open all day
// was late: half of what it held was no longer used. Asked to now and then, at a quiet moment.
import { onMessage } from "./client";
import { revealing } from "./fade";
import { due } from "./pageMemoryDue";

export function keepPageSmall(free: () => Promise<unknown>) {
  let changed = false, last = Date.now(), touched = 0;
  onMessage(() => (changed = true));
  for (const e of ["keydown", "pointerdown", "wheel"]) window.addEventListener(e, () => ((touched = Date.now()), (changed = true)), { capture: true, passive: true });
  setInterval(() => {
    const now = Date.now();
    if (!due(changed, now - last, now - touched, revealing())) return;
    (changed = false), (last = now);
    free().catch(() => {});
  }, 3_000);
}
