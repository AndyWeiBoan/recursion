// End-to-end test of running a workflow for a card, with checks, by REAL Claude agents (a little quota; haiku).
// Usage: node scripts/workflow-smoke.mjs
import { spawn } from "node:child_process";
import { mkdtempSync, readFileSync, existsSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const bin = new URL("../target/debug/recursiond", import.meta.url).pathname;
const home = mkdtempSync(join(tmpdir(), "recursion-wf-"));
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
send({ t: "session_create", name: "wf", cwd: proj });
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
// A card to do: a task of a todo list.
send({ t: "todo_list_create", panel, name: "backlog", kind: "todo" });
const bl = await until((m) => m.t === "ws_todos" && m.lists.some((l) => l.name === "backlog"), 3000);
const backlog = bl.lists.find((l) => l.name === "backlog").id;
send({ t: "todo_add", panel, list: backlog, text: "greeting.txt" });
const withCard = await until((m) => m.t === "ws_todos" && m.lists.find((l) => l.id === backlog)?.items.length === 1, 3000);
const card = withCard.lists.find((l) => l.id === backlog).items[0].id;

send({ t: "workflow_save", panel, scope: "project", name: "make a file", note: "", steps: [
  [{ text: "Create the file {卡片} in the project folder containing exactly the word hi", checks: [{ kind: "file", path: "greeting.txt" }, { kind: "cmd", cmd: "grep -qx hi greeting.txt" }] }],
  [{ text: "Review {卡片}: check it says hi; change nothing", rel: "other" }],
] });
const saved = await until((m) => m.t === "workflow_saved", 3000);
check(saved?.version === 1, "saved as version 1");
check(existsSync(join(proj, ".recursion", "workflows", `${saved.id}.json`)), "kept in the project's folder");
send({ t: "workflow_run", panel, id: saved.id, card: { list: backlog, item: card } });
const started = await until((m) => m.t === "workflow_started", 3000);
const run = started?.plan;
console.log("run", run, msgs.filter((m) => m.t === "error").map((m) => m.msg));
// The check command waits for the human the first time it would run.
const allow = await until((m) => m.t === "ws_todos" && m.lists.find((l) => l.id === run)?.items[0]?.state === "waiting", 240000);
check(!!allow && /grep/.test(allow.lists.find((l) => l.id === run).items[0].wait), "the check command waits to be allowed");
send({ t: "plan_check_allow", panel, list: run, id: allow.lists.find((l) => l.id === run).items[0].id });
const done = await until((m) => m.t === "ws_todos" && m.lists.find((l) => l.id === run)?.items.length === 2 && m.lists.find((l) => l.id === run).items.every((t) => t.state === "done"), 300000);
check(!!done, "the run went to the end");
const last = msgs.findLast((m) => m.t === "ws_todos");
check(last.lists.find((l) => l.id === backlog).items[0].state === "done", "its card is done");
const items = last.lists.find((l) => l.id === run).items;
check(items[1].done_by && items[1].done_by !== items[0].done_by, "the review went to someone else");
console.log(msgs.filter((m) => m.t === "ws_msg" && m.msg.kind === "run" && m.msg.text).map((m) => m.msg.text).join("\n"));
ws.close();
p.kill("SIGTERM");
process.exit(failures ? 1 : 0);
