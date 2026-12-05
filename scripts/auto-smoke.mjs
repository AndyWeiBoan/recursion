// End-to-end test of a plan running by itself, with REAL Claude agents (a little quota; haiku).
// Usage: node scripts/auto-smoke.mjs
import { spawn } from "node:child_process";
import { mkdtempSync, readFileSync, existsSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const bin = new URL("../target/debug/recursiond", import.meta.url).pathname;
const home = mkdtempSync(join(tmpdir(), "recursion-auto-"));
const proj = mkdtempSync(join(tmpdir(), "recursion-proj-"));
const env = { ...process.env, RECURSION_HOME: home, RUST_LOG: "warn" };
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let failures = 0;
const check = (ok, what) => { console.log(`${ok ? "✓" : "✗"} ${what}`); if (!ok) failures++; };

const p = spawn(bin, { env, stdio: "inherit" });
let d;
for (let i = 0; i < 50 && !d; i++) { await sleep(100); if (existsSync(join(home, "daemon.json"))) d = JSON.parse(readFileSync(join(home, "daemon.json"))); }
const ws = new WebSocket(`ws://127.0.0.1:${d.port}/ws?token=${d.token}`);
const msgs = [];
ws.onmessage = (e) => msgs.push(JSON.parse(e.data));
await new Promise((r) => (ws.onopen = r));
const send = (o) => ws.send(JSON.stringify(o));
const until = async (pred, ms = 60000) => { const end = Date.now() + ms; while (Date.now() < end) { const hit = msgs.findLast(pred); if (hit) return hit; await sleep(200); } return null; };

await until((m) => m.t === "state");
send({ t: "session_create", name: "auto", cwd: proj });
const st = await until((m) => m.t === "state" && m.state.sessions.filter((s) => !s.home).length === 1);
const panel = st.state.sessions.find((s) => !s.home).windows[0].focus;
send({ t: "panel_kind", panel, kind: "workspace" });
send({ t: "ws_attach", panel });
await until((m) => m.t === "ws_state" && m.panel === panel, 3000);
send({ t: "account_adopt", kind: "claude" });
await sleep(1500);
for (const alias of ["ann", "bob"]) {
  send({ t: "ws_add_agent", panel, kind: "claude", alias, model: "haiku", mode: "auto" });
  await until((m) => m.t === "ws_member" && m.member.alias === alias, 5000);
}
send({ t: "todo_list_create", panel, name: "flow", kind: "workflow" });
const made = await until((m) => m.t === "ws_todos" && m.lists.some((l) => l.name === "flow"), 3000);
const list = made.lists.find((l) => l.name === "flow").id;
for (const text of ["Create a file hello.txt in the project folder containing exactly the word hi", "Review: check that hello.txt exists and says hi; do not change it", "Append a line with the word bye to hello.txt"]) {
  send({ t: "todo_add", panel, list, text });
  await sleep(300);
}
const three = await until((m) => m.t === "ws_todos" && m.lists.find((l) => l.id === list)?.items.length === 3, 3000);
const [t1, t2, t3] = three.lists.find((l) => l.id === list).items;
send({ t: "todo_update", panel, list, id: t2.id, rel: "other" });
send({ t: "todo_update", panel, list, id: t3.id, rel: "same" });
await sleep(500);
send({ t: "plan_auto", panel, list, on: true });
const done = await until((m) => m.t === "ws_todos" && m.lists.find((l) => l.id === list)?.items.length === 3 && m.lists.find((l) => l.id === list).items.every((t) => t.state === "done"), 360000);
check(!!done, "the plan ran to the end with nobody saying anything");
const items = (done ?? msgs.findLast((m) => m.t === "ws_todos")).lists.find((l) => l.id === list).items;
console.log(items.map((t) => `${t.text.slice(0, 30)} · ${t.state} · ${t.done_by ?? t.worker} · tries ${t.attempts}`).join("\n"));
check(items[1].done_by && items[1].done_by !== items[0].done_by, "the review went to someone else");
check(items[2].done_by === items[0].done_by, "the step after it went to whoever did step 1 when free");
const runs = msgs.filter((m) => m.t === "ws_msg" && m.msg.kind === "run").map((m) => m.msg.text);
console.log(runs.join("\n"));
check(runs.some((t) => /叫醒|woke/.test(t)), "wakes are lines in the chat");
check(existsSync(join(proj, "hello.txt")) && /hi[\s\S]*bye/.test(readFileSync(join(proj, "hello.txt"), "utf8")), "the work was really done");
ws.close();
p.kill("SIGTERM");
process.exit(failures ? 1 : 0);
