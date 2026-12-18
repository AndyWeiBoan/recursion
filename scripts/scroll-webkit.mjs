// Reading a chat scrolled up, what is read must not move while agents write above it (the chat
// scrolling plan, rev 2 §3). Each scenario starts a daemon on a made-up chat, opens it in WebKit,
// scrolls up with the wheel, plays agents' messages in over the socket as the daemon sends them,
// and measures, every frame, where the line being read is.
//
//   node scripts/scroll-webkit.mjs            (needs playwright-core and its WebKit: npx playwright install webkit;
//                                               PLAYWRIGHT=/path/to/node_modules/playwright-core when not installed here)
//   ONLY=partial node scripts/scroll-webkit.mjs
//   BROWSER=chromium node scripts/scroll-webkit.mjs
import { spawn, execSync } from "node:child_process";
import { mkdtempSync, mkdirSync, writeFileSync, readFileSync, existsSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const pw = await import(process.env.PLAYWRIGHT ? join(process.env.PLAYWRIGHT, "index.mjs") : "playwright-core");
const root = new URL("..", import.meta.url).pathname;
const daemonBin = join(root, "target/debug/recursiond");
if (!existsSync(daemonBin)) execSync("cargo build -q -p recursiond", { cwd: root, stdio: "inherit" });

const PANEL = "c0ffee000001";
const CLAUDE = "m-claude0001", CODEX = "m-codex00001";
const para = (who, n, k) => Array.from({ length: n }, (_, i) => `${who} paragraph ${k}.${i + 1}: ` + "words to read that wrap across the line ".repeat(6)).join("\n\n");
let seq = 0, ts = 1797000000000;
const msg = (from, kind, extra) => ({ id: `msg${String(++seq).padStart(6, "0")}`, ts: (ts += 1000), from, seq, kind, ...extra });

/** The chat: earlier turns, then @codex begins a turn, then @claude answers at length after it. */
function fixture() {
  seq = 0;
  const m = [];
  for (let k = 1; k <= 3; k++) {
    m.push(msg("you", "text", { text: `question ${k}` }));
    m.push(msg(CLAUDE, "text", { text: para("Claude", 4, k), turn: true }));
    m.push(msg(CODEX, "text", { text: para("Codex", 3, k), turn: true }));
  }
  m.push(msg("you", "text", { text: "question 4" }));
  const codexHead = msg(CODEX, "text", { text: para("Codex", 3, 4), turn: true });
  m.push(codexHead);
  m.push(msg(CODEX, "tool", { tool_use_id: "t1", name: "Bash", summary: "ls", detail: "", result: "ok" }));
  const claudeHead = msg(CLAUDE, "text", { text: para("Claude", 30, 4), turn: true });
  m.push(claudeHead);
  return { messages: m, codexHead, claudeHead };
}

function home(f) {
  const dir = mkdtempSync(join(tmpdir(), "scroll-webkit-"));
  mkdirSync(join(dir, "workspaces"), { recursive: true });
  mkdirSync(join(dir, "project"), { recursive: true });
  const members = [
    { id: CLAUDE, kind: "claude", alias: "claude", status: "idle" },
    { id: CODEX, kind: "codex", alias: "codex", status: "idle" },
  ];
  writeFileSync(join(dir, "workspaces", PANEL + ".json"), JSON.stringify({ members, messages: f.messages, next_seq: seq + 1 }));
  const win = { id: "w-scroll0001", name: "", root: { type: "leaf", panel: PANEL }, focus: PANEL };
  writeFileSync(
    join(dir, "state.json"),
    JSON.stringify({ lang: "en", sessions: [{ id: "s-scroll0001", name: "scroll", group: "scroll", cwd: join(dir, "project"), windows: [win], active_window: win.id }], active_session: "s-scroll0001", panels: { [PANEL]: { id: PANEL, kind: "workspace", url: null, title: "scroll" } } }),
  );
  return { dir, members };
}

async function startDaemon(dir) {
  const p = spawn(daemonBin, [], { env: { ...process.env, RECURSION_HOME: dir }, stdio: "ignore" });
  for (let i = 0; i < 100 && !existsSync(join(dir, "daemon.json")); i++) await new Promise((r) => setTimeout(r, 100));
  return { p, d: JSON.parse(readFileSync(join(dir, "daemon.json"), "utf8")) };
}

// The UI from source, apart from any dev server running (its own port, no pinned daemon).
const VITE_PORT = 1448;
const vite = spawn("npx", ["vite", "--port", String(VITE_PORT), "--strictPort", "--host", "127.0.0.1"], { cwd: root, env: { ...process.env, VITE_DEV_DAEMON: "" }, stdio: "ignore" });
for (let i = 0; i < 100; i++) {
  try {
    if ((await fetch(`http://127.0.0.1:${VITE_PORT}/`)).ok) break;
  } catch {}
  await new Promise((r) => setTimeout(r, 200));
}
// BROWSER=chromium: Chrome, its wheel sliding a notch over several scroll events as it does for people.
const browser = process.env.BROWSER === "chromium" ? await pw.chromium.launch({ args: ["--enable-smooth-scrolling"] }) : await pw.webkit.launch();

/** Open the chat, scroll up with the wheel until `place(log)` says how far, start measuring. */
async function open(f, place) {
  const h = home(f);
  const { p, d } = await startDaemon(h.dir);
  const page = await browser.newPage({ viewport: { width: 1100, height: 900 } });
  await page.addInitScript(() => {
    const OW = window.WebSocket;
    window.__socks = [];
    window.WebSocket = function (...a) {
      const s = new OW(...a);
      window.__socks.push(s);
      return s;
    };
    window.WebSocket.prototype = OW.prototype;
    Object.assign(window.WebSocket, OW);
    window.__inject = (o) => {
      for (const s of window.__socks) s.dispatchEvent(new MessageEvent("message", { data: JSON.stringify(o) }));
    };
  });
  await page.goto(`http://127.0.0.1:${VITE_PORT}/?port=${d.port}&token=${d.token}`);
  // Home's Welcome opens first: the chat from the sidebar (the project's name is the same word, above it).
  for (let i = 0; i < 100; i++) {
    const clicked = await page.evaluate(() => {
      const leaves = [...document.querySelectorAll("aside *")].filter((e) => e.children.length === 0 && e.textContent.trim() === "scroll");
      const el = leaves[leaves.length - 1];
      if (!el || leaves.length < 2) return false;
      el.click();
      return true;
    });
    if (clicked) break;
    await page.waitForTimeout(200);
  }
  await page.waitForSelector(".ws-log [data-msg]", { timeout: 20000 }).catch(async (e) => {
    if (process.env.SHOT) await page.screenshot({ path: process.env.SHOT });
    throw new Error(`the chat didn't open: ${(await page.evaluate(() => document.body.innerText)).slice(0, 200).replace(/\n+/g, " | ")}`);
  });
  await page.waitForTimeout(1500);
  // A new home shows the first-run setup over it: closed.
  await page.evaluate(() => [...document.querySelectorAll(".setup button, [role=dialog] button")].find((b) => !b.textContent.trim())?.click());
  await page.waitForTimeout(300);
  await page.mouse.move(550, 400);
  // Up by the wheel (the human's own scroll), to where the scenario wants the view.
  for (let i = 0; i < 40; i++) {
    const left = await page.evaluate(place[0], place[1]);
    if (Math.abs(left) < 30) break;
    await page.mouse.wheel(0, Math.max(-300, Math.min(300, left)));
    await page.waitForTimeout(120);
  }
  await page.waitForTimeout(800);
  const reading = await page.evaluate(() => {
    const l = document.querySelector(".ws-log"), r = l.getBoundingClientRect();
    const line = r.top + r.height / 3;
    const els = [...l.querySelectorAll(".md p")];
    const el = els.find((e) => e.getBoundingClientRect().top >= line - 40) ?? els[els.length - 1];
    window.__read = el;
    window.__log = [];
    // Followed by its words: drawn anew, the same element can hold another paragraph.
    const words = el.textContent;
    const tick = () => {
      const now = el.isConnected && el.textContent === words ? el : [...l.querySelectorAll(".md p")].find((e) => e.textContent === words) ?? el;
      const b = now.getBoundingClientRect();
      window.__log.push([Math.round(b.top * 100) / 100, l.scrollTop, l.scrollHeight, l.clientHeight]);
      window.__raf = requestAnimationFrame(tick);
    };
    tick();
    return el.textContent.slice(0, 40);
  });
  const inject = (o) => page.evaluate((o) => window.__inject(o), o);
  const done = async () => {
    const log = await page.evaluate(() => (cancelAnimationFrame(window.__raf), window.__log));
    let moved = 0, corrections = 0, heights = 0;
    for (let i = 1; i < log.length; i++) {
      moved = Math.max(moved, Math.abs(log[i][0] - log[0][0]));
      if (log[i][1] !== log[i - 1][1]) corrections++;
      if (log[i][3] !== log[i - 1][3]) heights++;
    }
    return { moved, corrections, heights };
  };
  const close = async () => {
    await page.close();
    const gone = new Promise((r) => p.once("exit", r));
    p.kill();
    await gone;
    try {
      rmSync(h.dir, { recursive: true, force: true });
    } catch {}
  };
  return { page, inject, done, close, reading, members: h.members };
}

/** Plays @codex's next messages into its turn above, the way the daemon sends them. */
async function codexWrites(t, f) {
  const tool = { id: "msg900001", ts: ts + 5000, from: CODEX, seq: 900001, kind: "tool", tool_use_id: "t9", name: "Bash", summary: "cargo test", detail: "", result: null };
  await t.inject({ t: "ws_msg", panel: PANEL, msg: tool });
  await t.page.waitForTimeout(250);
  await t.inject({ t: "ws_msg", panel: PANEL, msg: { ...tool, result: "ok\n".repeat(20) } });
  await t.page.waitForTimeout(250);
  const text = { id: "msg900002", ts: ts + 6000, from: CODEX, seq: 900002, kind: "text", text: "", streaming: true };
  await t.inject({ t: "ws_msg", panel: PANEL, msg: text });
  const words = para("Codex late", 3, 9);
  for (const part of words.match(/[\s\S]{1,24}/g)) {
    await t.inject({ t: "ws_delta", panel: PANEL, id: text.id, text: part });
    await t.page.waitForTimeout(15);
  }
  await t.inject({ t: "ws_msg", panel: PANEL, msg: { ...text, text: words, streaming: false } });
  await t.page.waitForTimeout(600);
}

// Where to stop scrolling: how far the wheel still has to go (negative: up).
const partlyInView = (id) => [(id) => {
  // @codex's block partly in view: its last ~150px at the top of the log.
  const l = document.querySelector(".ws-log");
  const head = document.querySelector(`[data-msg="${id}"]`).closest(".turn") ?? document.querySelector(`[data-msg="${id}"]`);
  const rows = [...head.querySelectorAll(".row")];
  const bottom = Math.max(...rows.map((r) => r.getBoundingClientRect().bottom));
  return bottom - l.getBoundingClientRect().top - 150;
}, id];
const wellAbove = (id) => [(id) => {
  // @codex's block wholly above, the view inside @claude's long answer.
  const l = document.querySelector(".ws-log");
  const el = document.querySelector(`[data-msg="${id}"]`);
  return el.getBoundingClientRect().top - l.getBoundingClientRect().top + 600;
}, id];

// Not scrolled: at the bottom, following the end.
const stayDown = [() => 0, null];
const offBottom = (t) => t.page.evaluate(() => { const l = document.querySelector(".ws-log"); return l.scrollHeight - l.scrollTop - l.clientHeight; });
const inView = (t, id) => t.page.evaluate((id) => {
  const l = document.querySelector(".ws-log").getBoundingClientRect(), e = document.querySelector(`[data-msg="${id}"]`)?.getBoundingClientRect();
  return !!e && e.bottom > l.top && e.top < l.bottom;
}, id);
/** @claude writes on at the end, as the daemon streams it. */
async function claudeStreams(t, id = "msg900050", n = 4) {
  const more = { id, ts: ts + 20000, from: CLAUDE, seq: 900050, kind: "text", text: "", streaming: true };
  await t.inject({ t: "ws_msg", panel: PANEL, msg: more });
  for (const part of para("Claude end", n, 6).match(/[\s\S]{1,30}/g)) {
    await t.inject({ t: "ws_delta", panel: PANEL, id, text: part });
    await t.page.waitForTimeout(12);
  }
  await t.page.waitForTimeout(400);
}
// An image that takes a while to come.
import { createServer } from "node:http";
const slow = createServer((q, res) => setTimeout(() => {
  res.writeHead(200, { "content-type": "image/svg+xml", "access-control-allow-origin": "*" });
  res.end('<svg xmlns="http://www.w3.org/2000/svg" width="300" height="500"><rect width="300" height="500" fill="teal"/></svg>');
}, 900)).listen(1449, "127.0.0.1");

const scenarios = {
  // The screenshot's moment: @codex's block partly in view, the reader in @claude's answer under it.
  async partial() {
    const f = fixture();
    const t = await open(f, partlyInView(f.codexHead.id));
    await codexWrites(t, f);
    const r = await t.done();
    await t.close();
    return [r.moved < 0.5 && r.corrections === 0, `moved ${r.moved}px, ${r.corrections} corrections`];
  },
  // The same with @codex's block wholly above the view.
  async above() {
    const f = fixture();
    const t = await open(f, wellAbove(f.claudeHead.id));
    await codexWrites(t, f);
    const r = await t.done();
    await t.close();
    return [r.moved < 0.5 && r.corrections === 0, `moved ${r.moved}px, ${r.corrections} corrections`];
  },
  // The answer being read writes on: it updates, and the line read stays.
  async readingTurn() {
    const f = fixture();
    const t = await open(f, wellAbove(f.claudeHead.id));
    const more = { id: "msg900010", ts: ts + 7000, from: CLAUDE, seq: 900010, kind: "text", text: "", streaming: true };
    await t.inject({ t: "ws_msg", panel: PANEL, msg: more });
    for (const part of para("Claude more", 3, 5).match(/[\s\S]{1,24}/g)) {
      await t.inject({ t: "ws_delta", panel: PANEL, id: more.id, text: part });
      await t.page.waitForTimeout(15);
    }
    await t.page.waitForTimeout(500);
    const shown = await t.page.evaluate(() => document.querySelector(".ws-log").textContent.includes("Claude more paragraph"));
    const r = await t.done();
    await t.close();
    return [r.moved < 0.5 && shown, `moved ${r.moved}px, its new words ${shown ? "shown" : "not shown"}`];
  },
  // A permission asked in @codex's held turn: shown at once over the composer, the log's height kept.
  async permission() {
    const f = fixture();
    const t = await open(f, partlyInView(f.codexHead.id));
    const perm = { id: "msg900020", ts: ts + 8000, from: CODEX, seq: 900020, kind: "permission", request_id: "r1", tool: "Bash", summary: "rm -rf build", detail: "", state: "pending" };
    await t.inject({ t: "ws_msg", panel: PANEL, msg: perm });
    await t.page.waitForTimeout(600);
    const bar = await t.page.evaluate(() => !!document.querySelector(".perm-bar") && document.querySelector(".perm-bar").textContent.includes("rm -rf build"));
    const r = await t.done();
    await t.close();
    return [bar && r.moved < 0.5 && r.heights === 0, `bar ${bar ? "shown" : "missing"}, moved ${r.moved}px, log height changed ${r.heights}×`];
  },
  // Held, then back at the bottom, then up again: the turn shows as it is now, not the old snapshot.
  async comeBack() {
    const f = fixture();
    const t = await open(f, partlyInView(f.codexHead.id));
    await codexWrites(t, f);
    for (let i = 0; i < 30; i++) {
      await t.page.mouse.wheel(0, 600);
      await t.page.waitForTimeout(80);
    }
    await t.page.waitForTimeout(600);
    const place = partlyInView(f.codexHead.id);
    for (let i = 0; i < 40; i++) {
      const left = await t.page.evaluate(place[0], place[1]);
      if (Math.abs(left) < 30) break;
      await t.page.mouse.wheel(0, Math.max(-300, Math.min(300, left)));
      await t.page.waitForTimeout(120);
    }
    await t.page.waitForTimeout(500);
    const shown = await t.page.evaluate(() => document.querySelector(".ws-log").textContent.includes("Codex late paragraph"));
    await t.close();
    return [shown, `@codex's late words ${shown ? "shown" : "missing (an old snapshot)"}`];
  },
  // Two permissions in held turns: one at a time, "1 more" goes to the other, one answered goes.
  async twoAsks() {
    const f = fixture();
    const t = await open(f, partlyInView(f.codexHead.id));
    const perm = (n, what) => ({ id: `msg90003${n}`, ts: ts + 9000 + n, from: CODEX, seq: 900030 + n, kind: "permission", request_id: `r${n}`, tool: "Bash", summary: what, detail: "", state: "pending" });
    await t.inject({ t: "ws_msg", panel: PANEL, msg: perm(1, "first thing") });
    await t.inject({ t: "ws_msg", panel: PANEL, msg: perm(2, "second thing") });
    await t.page.waitForTimeout(500);
    const bar = () => t.page.evaluate(() => document.querySelector(".perm-bar")?.textContent ?? "");
    const one = await bar();
    await t.page.evaluate(() => [...document.querySelectorAll(".perm-bar-acts button")][0]?.click());
    await t.page.waitForTimeout(300);
    const two = await bar();
    await t.inject({ t: "ws_msg", panel: PANEL, msg: { ...perm(1, "first thing"), state: "allowed" } });
    await t.inject({ t: "ws_msg", panel: PANEL, msg: { ...perm(2, "second thing"), state: "allowed" } });
    await t.page.waitForTimeout(400);
    const after = await bar();
    const r = await t.done();
    await t.close();
    const ok = one.includes("first thing") && two.includes("second thing") && !after && r.heights === 0 && r.moved < 0.5;
    return [ok, `first ${one.includes("first thing")}, then the other ${two.includes("second thing")}, gone once answered ${!after}, moved ${r.moved}px`];
  },
  // @codex's held turn finished: "↑ updates" says so, and a click shows its whole answer.
  async updated() {
    const f = fixture();
    const t = await open(f, partlyInView(f.codexHead.id));
    await codexWrites(t, f);
    const hint = await t.page.evaluate(() => !!document.querySelector(".to-updates"));
    await t.page.evaluate(() => document.querySelector(".to-updates")?.click());
    await t.page.waitForTimeout(800);
    const shown = await t.page.evaluate(() => document.querySelector(".ws-log").textContent.includes("Codex late paragraph"));
    await t.close();
    return [hint && shown, `hint ${hint ? "shown" : "missing"}, after a click its answer ${shown ? "shown" : "not shown"}`];
  },
};

Object.assign(scenarios, {
  // Inside the turn being read, words put in above the reading line (its message written anew): one
  // correction, and the line read where it was.
  async insertAbove() {
    const f = fixture();
    const t = await open(f, wellAbove(f.claudeHead.id));
    await t.inject({ t: "ws_msg", panel: PANEL, msg: { ...f.claudeHead, text: para("Claude first", 2, 0) + "\n\n" + f.claudeHead.text } });
    await t.page.waitForTimeout(600);
    const r = await t.done();
    await t.close();
    return [r.moved < 0.5 && r.corrections <= 1, `moved ${r.moved}px, ${r.corrections} corrections`];
  },
  // P1, problem G: at the bottom, @codex writes into its turn above the view: "↑" says so, a click
  // goes there, and @claude writing on at the end doesn't pull the view back down.
  async problemG() {
    const f = fixture();
    const t = await open(f, stayDown);
    await codexWrites(t, f);
    const hint = await t.page.evaluate(() => document.querySelector(".to-updates")?.textContent ?? "");
    await t.page.evaluate(() => document.querySelector(".to-updates")?.click());
    await t.page.waitForTimeout(600);
    const there = await inView(t, "msg900002");
    await claudeStreams(t);
    const stayed = await inView(t, "msg900002");
    await t.close();
    return [hint.includes("@codex") && there && stayed, `hint "${hint.trim()}", went there ${there}, stayed ${stayed}`];
  },
  // P1: the held turn's hint, clicked, isn't undone by the end growing.
  async releaseStays() {
    const f = fixture();
    const t = await open(f, partlyInView(f.codexHead.id));
    await codexWrites(t, f);
    await t.page.evaluate(() => document.querySelector(".to-updates")?.click());
    await t.page.waitForTimeout(600);
    const there = await inView(t, "msg900002");
    await claudeStreams(t);
    const stayed = await inView(t, "msg900002");
    await t.close();
    return [there && stayed, `went there ${there}, stayed ${stayed}`];
  },
  // P2: the wheel going up mid-stream stops following at the first event.
  async wheelUp() {
    const f = fixture();
    const t = await open(f, stayDown);
    const streaming = claudeStreams(t, "msg900060", 8);
    await t.page.waitForTimeout(200);
    await t.page.mouse.wheel(0, -60);
    await t.page.waitForTimeout(50);
    await t.page.mouse.wheel(0, -60);
    await streaming;
    const off = await offBottom(t);
    await t.close();
    return [off > 100, `${Math.round(off)}px off the bottom after the reply went on`];
  },
  // Nothing written: at the bottom, a trackpad's small wheel steps up leave the end at once.
  async idleUp() {
    const f = fixture();
    const t = await open(f, stayDown);
    const steps = [];
    for (let i = 0; i < 12; i++) {
      await t.page.mouse.wheel(0, -6);
      await t.page.waitForTimeout(16);
      steps.push(Math.round(await offBottom(t)));
    }
    await t.page.waitForTimeout(500);
    const off = await offBottom(t);
    await t.close();
    return [off > 50, `off the bottom per step ${steps.join(",")}; then ${Math.round(off)}px`];
  },
  // Nothing written: one notch of a mouse wheel up from the bottom stays up.
  async notchUp() {
    const f = fixture();
    const t = await open(f, stayDown);
    await t.page.mouse.wheel(0, -100);
    await t.page.waitForTimeout(800);
    const off = await offBottom(t);
    await t.close();
    return [off > 50, `${Math.round(off)}px off the bottom`];
  },
  // A small wheel up at the bottom (less than "near the bottom") while a reply streams: still up.
  async nudgeUp() {
    const f = fixture();
    const t = await open(f, stayDown);
    const streaming = claudeStreams(t, "msg900080", 8);
    await t.page.waitForTimeout(200);
    await t.page.mouse.wheel(0, -25);
    await streaming;
    const off = await offBottom(t);
    await t.close();
    return [off > 20, `${Math.round(off)}px off the bottom after the reply went on`];
  },
  // P2: at the bottom, going to a message (Materials, a thread) stays there.
  async goToFromBottom() {
    const f = fixture();
    const t = await open(f, stayDown);
    const id = f.messages[7].id;
    await t.page.evaluate((id) => import("/src/ThreadDrawer.tsx").then((m) => m.showInChat(id)), id);
    await t.page.waitForTimeout(900);
    const there = await inView(t, id);
    await claudeStreams(t);
    const stayed = await inView(t, id);
    await t.close();
    return [there && stayed, `went there ${there}, stayed ${stayed}`];
  },
  // P2: at the bottom, an image coming late still leaves the view at the end.
  async lateImage() {
    const f = fixture();
    const t = await open(f, stayDown);
    const m = { id: "msg900070", ts: ts + 30000, from: CLAUDE, seq: 900070, kind: "text", text: "a picture:\n\n![x](http://127.0.0.1:1449/x.svg)\n\nunder it" };
    await t.inject({ t: "ws_msg", panel: PANEL, msg: m });
    await t.page.waitForTimeout(1800);
    const img = await t.page.evaluate(() => document.querySelector('.ws-log img[src*="1449"]')?.getBoundingClientRect().height ?? -1);
    const off = await offBottom(t);
    await t.close();
    return [img > 100 && off < 5, `image ${Math.round(img)}px tall, ${Math.round(off)}px off the bottom`];
  },
});

let failed = 0;
try {
  for (const [name, run] of Object.entries(scenarios)) {
    if (process.env.ONLY && !process.env.ONLY.split(",").includes(name)) continue;
    let ok = false, why = "";
    try {
      [ok, why] = await run();
    } catch (e) {
      why = String(e).split("\n")[0];
    }
    if (!ok) failed++;
    console.log(`${ok ? "ok  " : "FAIL"} ${name}: ${why}`);
  }
} finally {
  await browser.close();
  vite.kill();
  slow.close();
}
process.exit(failed ? 1 : 0);
