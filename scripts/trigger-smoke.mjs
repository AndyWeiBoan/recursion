// End-to-end test of triggers and the rules a run follows, without waking any agent: a trigger
// kept with its workflow, run now, coming due on its own (skipped while the last run goes on),
// turned off; a step's gate and time limit carried into the run; a task reassigned.
// Takes about a minute and a half (it waits for a trigger's minute to come).
// Usage: node scripts/trigger-smoke.mjs
import { spawn } from "node:child_process";
import { mkdtempSync, readFileSync, existsSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const bin = new URL("../target/debug/recursiond", import.meta.url).pathname;
const home = mkdtempSync(join(tmpdir(), "recursion-trig-"));
const proj = mkdtempSync(join(tmpdir(), "recursion-proj-"));
const env = { ...process.env, RECURSION_HOME: home, RUST_LOG: "warn" };
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let failures = 0;
const check = (ok, what) => { console.log(`${ok ? "✓" : "✗"} ${what}`); if (!ok) failures++; };

const p = spawn(bin, { env, stdio: "inherit" });
process.on("exit", () => p.kill("SIGTERM"));
let d;
for (let i = 0; i < 50 && !d; i++) { await sleep(100); if (existsSync(join(home, "daemon.json"))) d = JSON.parse(readFileSync(join(home, "daemon.json"))); }
const ws = new WebSocket(`ws://127.0.0.1:${d.port}/ws?token=${d.token}`);
const msgs = [];
ws.onmessage = (e) => msgs.push(JSON.parse(e.data));
await new Promise((r) => (ws.onopen = r));
const send = (o) => ws.send(JSON.stringify(o));
const until = async (pred, ms = 5000) => { const end = Date.now() + ms; while (Date.now() < end) { const hit = msgs.findLast(pred); if (hit) return hit; await sleep(100); } return null; };
const fresh = () => (msgs.length = 0);

await until((m) => m.t === "state");
send({ t: "session_create", name: "trig", cwd: proj });
const st = await until((m) => m.t === "state" && m.state.sessions.filter((s) => !s.home).length === 1);
const panel = st.state.sessions.find((s) => !s.home).windows[0].focus;
send({ t: "panel_kind", panel, kind: "workspace" });
send({ t: "ws_attach", panel });
await until((m) => m.t === "ws_state" && m.panel === panel);

send({ t: "workflow_save", panel, scope: "project", name: "nightly", note: "", timeout_m: 30, steps: [[{ text: "Build", timeout_m: 120 }], [{ text: "Look it over", gate: true }]] });
const wf = await until((m) => m.t === "workflow_saved");
const list = async () => { fresh(); send({ t: "workflow_list", panel }); return (await until((m) => m.t === "workflows" && m.panel === panel))?.list.find((w) => w.id === wf.id); };
let w = await list();
check(w?.timeout_m === 30 && w.steps[1][0].gate === true && w.steps[0][0].timeout_m === 120, "a workflow keeps its time limit and a step's gate");

// A trigger for the coming minute, in this chat.
const soon = new Date(Date.now() + 60_000);
const at = `${String(soon.getHours()).padStart(2, "0")}:${String(soon.getMinutes()).padStart(2, "0")}`;
send({ t: "trigger_set", panel, id: wf.id, trigger: { id: "", on: true, when: { kind: "daily", at }, chat: panel, next: 0, created: 0 } });
await sleep(300);
w = await list();
const trig = w?.triggers?.[0];
check(!!trig && trig.next > Date.now() && trig.next - Date.now() <= 61_000, "a trigger is kept with its workflow, its next time worked out");
check(w?.version === 1, "a trigger isn't a new version");
send({ t: "trigger_set", panel, id: wf.id, trigger: { ...trig, when: { kind: "cron", expr: "61 * * * *" } } });
check(!!(await until((m) => m.t === "error")), "a cron that isn't one is refused");

fresh();
send({ t: "trigger_run_now", panel, id: wf.id, trigger: trig.id });
const started = await until((m) => m.t === "workflow_started");
check(!!started, "run now starts a run");
const plans = async () => { fresh(); send({ t: "auto_overview" }); const o = await until((m) => m.t === "auto_overview"); return o?.projects.flatMap((p) => p.plans).map((x) => x.plan).filter((l) => l.from?.workflow === wf.id) ?? []; };
let runs = await plans();
const run = runs.find((l) => l.id === started?.plan);
check(!!run?.from?.how, `the run says how it started ("${run?.from?.how}")`);
check(run?.items[0].timeout_m === 120 && run?.items[1].timeout_m === 30 && run?.items[1].gate === true, "the run's tasks carry their time limits (a step's own, else the workflow's) and the gate");
w = await list();
check(w?.triggers[0].fired?.[0]?.what === "now", "the trigger records it ran now");

// Reassigned: the task goes to that member.
send({ t: "plan_task_assign", panel, list: run.id, id: run.items[0].id, assign: { member: "nobody" } });
await sleep(400);
runs = await plans();
check(JSON.stringify(runs.find((l) => l.id === run.id)?.items[0].assign) === JSON.stringify({ member: "nobody" }), "a task reassigned goes to whoever it was given to");

// Its minute comes: the last run is still going, so this time is skipped.
console.log(`… waiting for ${at}`);
let skipped;
for (let i = 0; i < 60 && !skipped; i++) {
  await sleep(2000);
  w = await list();
  skipped = w?.triggers[0].fired?.find((f) => f.what !== "now");
}
check(skipped?.what === "skipped" && !!skipped.why, `due while the last run goes on: skipped (${skipped?.what}: ${skipped?.why})`);
check(w?.triggers[0].next > Date.now(), "and moved on to its next time");

send({ t: "trigger_set", panel, id: wf.id, trigger: { ...w.triggers[0], on: false } });
await sleep(300);
w = await list();
check(w?.triggers[0].on === false && w.triggers[0].fired.length === 2, "turned off, it keeps what came of it");
send({ t: "trigger_delete", panel, id: wf.id, trigger: trig.id });
await sleep(300);
w = await list();
check(!w?.triggers?.length, "and goes when deleted");

// Every few seconds: it comes due between the half-minute looks.
send({ t: "trigger_set", panel, id: wf.id, trigger: { id: "", on: true, when: { kind: "every", n: 5, unit: "s" }, chat: panel, overlap: true, next: 0, created: 0 } });
await sleep(13_000);
w = await list();
const ran = w?.triggers?.[0]?.fired?.filter((f) => f.what === "ran").length ?? 0;
check(ran >= 2, `every 5 seconds, it ran ${ran} times in 13 seconds`);

console.log(failures ? `${failures} failed` : "all passed");
process.exit(failures ? 1 : 0);
