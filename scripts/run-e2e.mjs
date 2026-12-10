// End to end: a workflow run with temporary agents, by REAL Claude agents (haiku; a little quota).
// Four tasks alongside with at most two agents at once, then a review by a different agent. The
// daemon is killed while tasks are being done and started again; the run must finish by itself,
// never wait for a permission (the chat's own agent never asks), and every agent it added must leave.
// Usage: node scripts/run-e2e.mjs
import { spawn } from "node:child_process";
import { mkdtempSync, readFileSync, existsSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const bin = new URL("../target/debug/recursiond", import.meta.url).pathname;
const home = mkdtempSync(join(tmpdir(), "recursion-e2e-"));
const proj = mkdtempSync(join(tmpdir(), "recursion-e2e-proj-"));
const env = { ...process.env, RECURSION_HOME: home, RUST_LOG: "warn" };
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const t0 = Date.now();
const at = () => `${((Date.now() - t0) / 1000).toFixed(0).padStart(4)}s`;
let failures = 0;
const check = (ok, what) => { console.log(`${at()} ${ok ? "✓" : "✗"} ${what}`); if (!ok) failures++; };

let p, ws, msgs, send;
async function start() {
  rmSync(join(home, "daemon.json"), { force: true });
  p = spawn(bin, { env, stdio: ["ignore", "ignore", "inherit"] });
  let d;
  for (let i = 0; i < 100 && !d; i++) { await sleep(100); if (existsSync(join(home, "daemon.json"))) d = JSON.parse(readFileSync(join(home, "daemon.json"))); }
  ws = new WebSocket(`ws://127.0.0.1:${d.port}/ws?token=${d.token}`);
  msgs = [];
  ws.onmessage = (e) => msgs.push(JSON.parse(e.data));
  await new Promise((r) => (ws.onopen = r));
  send = (o) => ws.send(JSON.stringify(o));
}
const until = async (pred, ms = 60000) => { const end = Date.now() + ms; while (Date.now() < end) { const hit = msgs.findLast(pred); if (hit) return hit; await sleep(250); } return null; };

await start();
await until((m) => m.t === "state");
send({ t: "session_create", name: "e2e", cwd: proj });
const st = await until((m) => m.t === "state" && m.state.sessions.filter((s) => !s.home).length === 1);
const panel = st.state.sessions.find((s) => !s.home).windows[0].focus;
send({ t: "panel_kind", panel, kind: "workspace" });
send({ t: "ws_attach", panel });
await until((m) => m.t === "ws_state" && m.panel === panel, 3000);
send({ t: "account_adopt", kind: "claude" });
await sleep(1500);
// The chat's own agent: never asks. The run's agents should run the same way.
send({ t: "ws_add_agent", panel, kind: "claude", alias: "lead", model: "haiku", mode: "auto" });
await until((m) => m.t === "ws_member" && m.member.alias === "lead", 5000);

// The file is an output: it goes in the run's folder, and Recursion checks it is there.
const job = (k) => ({ text: `Run the shell command \`sleep 20\`, then write the file out/${k}.txt containing "${k}" — then finish the task`, assign: { agent: "haiku" }, outputs: [`out/${k}.txt`] });
send({ t: "workflow_save", panel, scope: "project", name: "e2e", note: "", max_agents: 2, sources: { any: false, chats: [] }, steps: [
  ["a", "b", "c", "d"].map(job),
  [{ text: "Review: check the run's out/ folder has a.txt b.txt c.txt d.txt; change nothing", rel: "other", assign: { agent: "haiku" } }],
  // Its check fails the first time it runs and passes the next: the task goes back to its agent
  // once, and no reminder comes while it is being checked.
  [{ text: "Write the file out/f.txt containing \"f\" — then finish the task", assign: { agent: "haiku" }, outputs: ["out/f.txt"], checks: [{ kind: "cmd", cmd: "test -f .e2e-again || { touch .e2e-again; echo first time fails; exit 1; }" }] }],
] });
const saved = await until((m) => m.t === "workflow_saved", 3000);
if (!saved) { console.log("not saved:", msgs.filter((m) => m.t === "error").map((m) => m.msg)); process.exit(1); }
send({ t: "workflow_run", panel, id: saved.id });
const run = (await until((m) => m.t === "workflow_started", 5000))?.plan;
check(!!run, "the run started");
if (!run) { console.log("errors:", msgs.filter((m) => m.t === "error").map((m) => m.msg)); p.kill(); process.exit(1); }

const lastPlan = () => { const m = msgs.findLast((m) => (m.t === "ws_todos" && m.lists.some((l) => l.id === run)) || (m.t === "ws_state" && m.panel === panel)); return m?.t === "ws_todos" ? m.lists.find((l) => l.id === run) : m?.ws?.todo_lists?.find((l) => l.id === run); };
const lastMembers = () => { const s = msgs.findLast((m) => m.t === "ws_state" && m.panel === panel); const ms = new Map((s?.ws?.members ?? s?.state?.members ?? s?.members ?? []).map((m) => [m.id, m])); for (const m of msgs) if (m.t === "ws_member" && m.panel === panel) ms.set(m.member.id, m.member); for (const m of msgs) if (m.t === "ws_member_removed" && m.panel === panel) ms.delete(m.member); return [...ms.values()]; };
let maxBusy = 0, permissions = 0, paused = false;
// Timeline: each time who is on what (or the agents' states) changes.
const timeline = [];
const names = new Map();
const watch = setInterval(() => {
  const l = lastPlan();
  if (!l) return;
  const ms = lastMembers();
  for (const m of ms) names.set(m.id, m.alias);
  const on = l.items.filter((t) => t.state === "doing" && t.worker);
  const busy = new Set(on.map((t) => t.worker)).size;
  maxBusy = Math.max(maxBusy, busy);
  if (l.auto?.paused) paused = true;
  const line = `doing [${on.map((t) => `${t.text.match(/out\/(\w)\.txt/)?.[1] ?? "review"}:${names.get(t.worker) ?? t.worker}`).join(" ")}] agents [${ms.map((m) => `${m.alias}${m.temp_run ? "*" : ""}=${m.status}`).join(" ")}]`;
  if (timeline.at(-1)?.line !== line) timeline.push({ at: at(), line });
}, 500);

// Kill the daemon once two tasks are being done, then start it again.
const doing = await until((m) => m.t === "ws_todos" && (m.lists.find((l) => l.id === run)?.items.filter((t) => t.state === "doing").length ?? 0) >= 2, 180000);
check(!!doing, "two tasks are being done at once");
// Only once that is on disk: what was never saved can't come back.
const onDisk = () => { try { const w = JSON.parse(readFileSync(join(home, "workspaces", `${panel}.json`))); return w.todo_lists.find((l) => l.id === run)?.items.filter((t) => t.state === "doing" && t.worker).length ?? 0; } catch { return 0; } };
for (let i = 0; i < 40 && onDisk() < 1; i++) await sleep(250);
check(onDisk() >= 1, `what is being done is on disk (${onDisk()} task(s))`);
console.log(`${at()}   killing the daemon mid-run`);
p.kill("SIGKILL");
await sleep(1000);
await start();
await until((m) => m.t === "state");
// Nobody opens the chat for a few seconds: the run must go on by itself.
await sleep(4000);
send({ t: "ws_attach", panel });
// Handed out again right on load, before we are back: the chat's state (or a later update) says so.
const runOf = (m) => (m.t === "ws_todos" ? m.lists : m.t === "ws_state" && m.panel === panel ? m.ws?.todo_lists : null)?.find((l) => l.id === run);
const back = (m) => runOf(m)?.items.filter((t) => t.log?.some((e) => e.what === "interrupted")).length ?? 0;
const after = await until((m) => back(m) > 0, 15000);
const interrupted = after ? back(after) : 0;
check(interrupted >= 1, `after the restart, ${interrupted} task(s) that were being done went back to be handed out`);
const again = after ? runOf(after).items.filter((t) => { const i = (t.log ?? []).findLastIndex((e) => e.what === "interrupted"); return i >= 0 && t.log.slice(i + 1).some((e) => e.what === "claim"); }).length : 0;
check(again >= 1, `and ${again} were handed out again before anyone opened the chat`);

const done = await until((m) => m.t === "ws_todos" && m.lists.find((l) => l.id === run)?.items.every((t) => t.state === "done"), 600000);
clearInterval(watch);
check(!!done, "every step got done with nobody stepping in");
for (const m of msgs) if (m.t === "ws_member" && m.member.status === "waiting_permission") permissions++;
check(permissions === 0, `no agent waited for a permission (${permissions})`);
check(!paused, "the run never paused itself");
check(maxBusy <= 2, `at most two agents worked at once (${maxBusy})`);
const review = done?.lists.find((l) => l.id === run).items[4];
const doers = new Set(done?.lists.find((l) => l.id === run).items.slice(0, 4).map((t) => t.done_by));
check(review && !doers.has(review.done_by), "the review was done by an agent that did none of the first step");
const fin = done?.lists.find((l) => l.id === run).items[5];
const failedOnce = (fin?.log ?? []).filter((e) => e.what === "check_failed").length;
check(failedOnce === 1, `the last step's check failed once, the task went back and then passed (${failedOnce})`);
const remindedWhileChecked = (done?.lists.find((l) => l.id === run).items ?? []).flatMap((t) => (t.log ?? []).filter((e, i, a) => e.what === "remind" && ["check", "checking"].includes(a[i - 1]?.what)).map(() => t.id));
check(remindedWhileChecked.length === 0, `nobody was reminded while their task was being checked (${remindedWhileChecked.length})`);
const gone = await (async () => { const end = Date.now() + 90000; while (Date.now() < end) { const ws_ = JSON.parse(readFileSync(join(home, "workspaces", `${panel}.json`))); if (!ws_.members.some((m) => m.temp_run)) return true; await sleep(2000); } return false; })();
check(gone, "every agent added for the run left");
// Nothing from an agent once it has left (it used to talk on, its every tool refused).
const left = new Map();
msgs.forEach((m, i) => { if (m.t === "ws_member_removed" && m.panel === panel) left.set(m.member, i); });
const firstSeen = new Map();
msgs.forEach((m, i) => { if (m.t === "ws_msg" && m.panel === panel && !firstSeen.has(m.msg.id)) firstSeen.set(m.msg.id, [i, m.msg.from]); });
const after_ = [...firstSeen.values()].filter(([i, from]) => left.has(from) && i > left.get(from)).length;
check(after_ === 0, `no agent said anything after it left (${after_})`);
console.log("timeline (* = added for the run):");
for (const e of timeline) console.log(`${e.at}   ${e.line}`);
console.log(`${at()} ${failures ? `${failures} FAILED` : "all passed"} — home ${home}`);
p.kill();
process.exit(failures ? 1 : 0);
