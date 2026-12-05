// End-to-end test of roles, without waking any agent: written and kept, put on agents, a step for a
// role nobody holds says so instead of waking anyone.
// Usage: node scripts/role-smoke.mjs
import { spawn } from "node:child_process";
import { mkdtempSync, readFileSync, existsSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const bin = new URL("../target/debug/recursiond", import.meta.url).pathname;
const home = mkdtempSync(join(tmpdir(), "recursion-role-"));
const proj = mkdtempSync(join(tmpdir(), "recursion-proj-"));
// An account for the agent to join with (the CLI's own login): nothing here ever wakes it.
writeFileSync(join(home, "accounts.json"), JSON.stringify([{ id: "claude-default", kind: "claude", name: "test", email: "test@example.invalid", logged_in: false }]));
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

await until((m) => m.t === "state");
send({ t: "session_create", name: "roles", cwd: proj });
const st = await until((m) => m.t === "state" && m.state.sessions.filter((s) => !s.home).length === 1);
const panel = st.state.sessions.find((s) => !s.home).windows[0].focus;
send({ t: "panel_kind", panel, kind: "workspace" });
send({ t: "ws_attach", panel });
await until((m) => m.t === "ws_state" && m.panel === panel);
send({ t: "ws_add_agent", panel, kind: "claude", alias: "ann", mode: "edits" });
const ann = (await until((m) => m.t === "ws_member" && m.member.alias === "ann"))?.member;
check(!!ann, "an agent joined"); if (!ann) console.log(msgs.filter((m) => m.t === "error").map((m) => m.msg));

const role = { name: "審查", duty: "只挑問題", brief: "不要改檔案", prefer: "", pick: "quota", perms: { read: true, materials: true, tasks: true, workflows: false, browser: true, manage: false, talk: false, files: "read_only" } };
send({ t: "role_save", panel, role, scope: "project" });
const saved = await until((m) => m.t === "role_saved");
check(!!saved && existsSync(join(proj, ".recursion", "roles", `${saved.id}.json`)), "a role is kept in the project's folder");
send({ t: "role_save", panel, role: { ...role }, scope: "project" });
check(!!(await until((m) => m.t === "error" && /審查/.test(m.msg ?? ""))), "two roles can't share a name");
send({ t: "workflow_list", panel });
const listed = await until((m) => m.t === "workflows" && m.panel === panel && m.roles?.length);
check(listed?.roles[0].name === "審查" && listed.roles[0].log[0].what[0] === "created", "the chat's project lists it, its change log begun");
send({ t: "role_save", panel, role: { ...listed.roles[0], perms: { ...listed.roles[0].perms, browser: false } }, scope: "project" });
await sleep(400);
send({ t: "workflow_list", panel });
const relisted = await until((m) => m.t === "workflows" && m.roles?.[0]?.log.length === 2);
check(relisted?.roles[0].log[1].what.join() === "browser:off", "a change is logged as what changed");

// A step for the role, nobody holding it: the run says so, nobody is woken.
send({ t: "workflow_save", panel, scope: "project", name: "review", note: "", steps: [[{ text: "Review it", assign: { role: saved.id } }]] });
const wf = await until((m) => m.t === "workflow_saved");
send({ t: "workflow_run", panel, id: wf.id });
const run = (await until((m) => m.t === "workflow_started"))?.plan;
// A run has its own folder for what its steps make, listed by run_files.
const runDir = join(proj, ".recursion", "runs", run);
check(existsSync(runDir), "a run gets its own folder");
writeFileSync(join(runDir, "report.md"), "hi");
send({ t: "run_files", panel, plan: run });
const listedFiles = await until((m) => m.t === "run_files" && m.plan === run);
check(listedFiles?.files?.[0]?.name === "report.md" && listedFiles.files[0].path === `.recursion/runs/${run}/report.md`, "run_files lists what is in it, by path from the project");
const said = await until((m) => m.t === "ws_msg" && m.msg.kind === "run" && /審查/.test(m.msg.text ?? ""), 8000);
check(!!said, "a role nobody holds stops its step with a reason");
check(!msgs.some((m) => m.t === "ws_msg" && m.msg.kind === "run" && m.msg.woke), "nobody was woken");

// Held from here on, the run would wake ann: stopped first, so no CLI ever runs in this test.
send({ t: "plan_auto", panel, list: run, on: false });
await sleep(300);
send({ t: "ws_member_roles", panel, member: ann.id, roles: [saved.id] });
const held = await until((m) => m.t === "ws_member" && m.member.id === ann.id && m.member.roles?.includes(saved.id));
check(!!held, "the agent holds the role");
await sleep(1500);
check(!msgs.some((m) => m.t === "ws_msg" && m.msg.kind === "run" && m.msg.woke), "a stopped run wakes nobody");
check(!!(await until((m) => m.t === "ws_msg" && /@ann/.test(m.msg.text ?? "") && /審查/.test(m.msg.text ?? ""))), "the chat is told who holds what");
send({ t: "auto_overview" });
const ov = await until((m) => m.t === "auto_overview");
check(ov?.projects.some((x) => x.roles?.some((r) => r.id === saved.id)), "Home's 任務 has it");

// Shared from now on: moved out of the project's folder into every project's.
send({ t: "role_save", panel, role: { ...ov.projects.flatMap((x) => x.roles ?? []).find((r) => r.id === saved.id) }, scope: "shared" });
await sleep(400);
check(!existsSync(join(proj, ".recursion", "roles", `${saved.id}.json`)) && existsSync(join(home, "roles", `${saved.id}.json`)), "a role made shared moves to every project's");
// A check command tried before saving: whether it passes, and what it printed.
send({ t: "check_try", panel, cmd: "echo hi" });
const tried = await until((m) => m.t === "check_tried" && m.cmd === "echo hi");
send({ t: "check_try", panel, cmd: "no-such-command-xyz" });
const bad = await until((m) => m.t === "check_tried" && m.cmd === "no-such-command-xyz");
check(tried?.ok === true && /hi/.test(tried.out) && bad?.ok === false && /127/.test(bad.out), "a check command can be tried first");
// A Starlark rule, run by its own program beside the daemon.
send({ t: "rule_try", panel, code: 'len("abc") == 3' });
const ruleOk = await until((m) => m.t === "rule_tried" && m.code === 'len("abc") == 3');
send({ t: "rule_try", panel, code: "len(" });
const ruleBad = await until((m) => m.t === "rule_tried" && m.code === "len(");
check(ruleOk?.ok === true && ruleBad?.ok === false && /parse/.test(ruleBad.out), "a Starlark rule runs apart, and a broken one says so");
send({ t: "role_delete", panel, id: saved.id });
await sleep(400);
check(!existsSync(join(home, "roles", `${saved.id}.json`)), "a role can be deleted");
ws.close();
p.kill("SIGTERM");
await sleep(300);
rmSync(home, { recursive: true, force: true });
rmSync(proj, { recursive: true, force: true });
process.exit(failures ? 1 : 0);
