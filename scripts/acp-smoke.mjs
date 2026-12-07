// End-to-end test of ACP members against a REAL model endpoint: Recursion's built-in agent
// (recursion-agent) and, when installed, OpenCode (`opencode acp`).
//
// Usage: RECURSION_LLM_BASE=http://host:11434/v1 RECURSION_LLM_KEY=… RECURSION_LLM_MODEL=… \
//        [OPENCODE_MODEL=provider/model] node scripts/acp-smoke.mjs
// Runs in a throwaway RECURSION_HOME; the key only travels through the environment.
import { spawn } from "node:child_process";
import { mkdtempSync, readFileSync, writeFileSync, existsSync, readdirSync, unlinkSync, statSync } from "node:fs";
import { tmpdir, homedir } from "node:os";
import { join } from "node:path";

const root = new URL("..", import.meta.url).pathname;
const bin = join(root, "target/debug/recursiond");
const home = mkdtempSync(join(tmpdir(), "recursion-acp-"));
const proj = mkdtempSync(join(tmpdir(), "recursion-acp-proj-"));
const outside = mkdtempSync(join(tmpdir(), "recursion-acp-outside-"));
writeFileSync(join(proj, "hello.txt"), "original\n");
writeFileSync(join(proj, "main.py"), "def entry():\n    print('the entry point')\n\nif __name__ == '__main__':\n    entry()\n");
writeFileSync(join(outside, "secret.txt"), "TOP-SECRET-7731\n");
const model = process.env.RECURSION_LLM_MODEL;
const ocModel = process.env.OPENCODE_MODEL;
const opencode = join(homedir(), ".opencode/bin/opencode");
const agents = {
  builtin: { name: "Built-in", command: join(root, "target/debug/recursion-agent"), env: { RECURSION_LLM_BASE: process.env.RECURSION_LLM_BASE, RECURSION_LLM_KEY: "$env:RECURSION_LLM_KEY", RECURSION_LLM_MODEL: model } },
};
if (existsSync(opencode)) agents.opencode = { name: "OpenCode", command: opencode, args: ["acp"], env: { OPENCODE_CONFIG_CONTENT: JSON.stringify({ permission: { edit: "ask", bash: "ask", webfetch: "ask" } }) } };
writeFileSync(join(home, "acp.json"), JSON.stringify({ agents }, null, 1));

const env = { ...process.env, RECURSION_HOME: home, RUST_LOG: "warn" };
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let failures = 0;
const check = (ok, what) => { console.log(`${ok ? "✓" : "✗"} ${what}`); if (!ok) failures++; };
const only = process.argv[2]; // "builtin" | "opencode"

async function startDaemon() {
  try { unlinkSync(join(home, "daemon.json")); } catch {}
  const p = spawn(bin, { env, stdio: "inherit" });
  for (let i = 0; i < 100; i++) {
    await sleep(100);
    if (existsSync(join(home, "daemon.json"))) {
      const d = JSON.parse(readFileSync(join(home, "daemon.json")));
      if (d.pid === p.pid || d.pid === undefined) return { p, d };
    }
  }
  throw new Error("daemon did not start");
}
function connect(d) {
  const ws = new WebSocket(`ws://127.0.0.1:${d.port}/ws?token=${d.token}`);
  const msgs = [];
  ws.onmessage = (e) => msgs.push(JSON.parse(e.data));
  const until = async (pred, ms = 240000) => {
    const end = Date.now() + ms;
    while (Date.now() < end) { const hit = msgs.findLast(pred); if (hit) return hit; await sleep(200); }
    return null;
  };
  return new Promise((res) => (ws.onopen = () => res({ ws, msgs, until, send: (o) => ws.send(JSON.stringify(o)) })));
}
const fromIs = (id) => (m) => m.t === "ws_msg" && m.msg.from === id;
const idleAfter = (c, id, n) => c.until((m, i) => m.t === "ws_member" && m.member.id === id && m.member.status === "idle" && c.msgs.indexOf(m) >= n);
async function turn(c, id, text, ms = 300000) {
  const n = c.msgs.length;
  c.send({ t: "ws_send", panel: c.panel, text });
  const end = Date.now() + ms;
  while (Date.now() < end) {
    const i = c.msgs.findLastIndex((m) => m.t === "ws_member" && m.member.id === id && m.member.status === "idle");
    const busy = c.msgs.slice(n).some((m) => m.t === "ws_member" && m.member.id === id && m.member.status !== "idle");
    if (busy && i >= n) break;
    await sleep(300);
  }
  return c.msgs.slice(n);
}
const texts = (after, id) => {
  const byId = new Map();
  for (const m of after) if (m.t === "ws_msg" && m.msg.from === id && m.msg.kind === "text") byId.set(m.msg.id, m.msg.text);
  for (const m of after) if (m.t === "ws_delta" && byId.has(m.id)) byId.set(m.id, byId.get(m.id)); // final text arrives via ws_msg updates
  return [...byId.values()].join("\n");
};
const lastTexts = (c, id) => {
  const byId = new Map();
  for (const m of c.msgs) if (m.t === "ws_msg" && m.msg.from === id && m.msg.kind === "text") byId.set(m.msg.id, m.msg.text);
  return [...byId.values()];
};
const tools = (after, id) => {
  const byId = new Map();
  for (const m of after) if (m.t === "ws_msg" && m.msg.from === id && m.msg.kind === "tool") byId.set(m.msg.id, m.msg);
  return [...byId.values()];
};

let { p, d } = await startDaemon();
let c = await connect(d);
await c.until((m) => m.t === "state");
c.send({ t: "session_create", name: "acp", cwd: proj });
// Home is there from the start: find the session made here by its name.
const st = await c.until((m) => m.t === "state" && m.state.sessions.some((x) => x.name === "acp"));
const panel = st.state.sessions.find((x) => x.name === "acp").windows[0].focus;
c.panel = panel;
c.send({ t: "panel_kind", panel, kind: "workspace" });
c.send({ t: "ws_attach", panel });
await c.until((m) => m.t === "ws_state" && m.panel === panel, 5000);

let server = null, localMember = null;
if (only !== "opencode") {
  console.log("\n— built-in agent, on a local model server —");
  // As the app does it: try the server, save it (its key kept apart), then add the agent on it.
  const base = process.env.RECURSION_LLM_BASE, lkey = process.env.RECURSION_LLM_KEY || "";
  c.send({ t: "server_test", url: base, key: lkey, rid: "smoke" });
  const tried = await c.until((m) => m.t === "server_test" && m.rid === "smoke", 20000);
  check(tried?.ok && tried.models.some((x) => x.id === model), `server test lists ${model}`);
  c.send({ t: "server_save", name: "smoke server", url: base, key: lkey });
  const saved = await c.until((m) => m.t === "server_saved", 20000);
  server = saved?.account;
  check(!!(await c.until((m) => m.t === "accounts" && m.accounts.some((a) => a.id === server && a.logged_in && a.models > 0), 20000)), "server saved and reachable");
  c.send({ t: "server_models", account: server });
  const listed = await c.until((m) => m.t === "server_models" && m.account === server, 20000);
  check(listed?.ok && listed.models.some((x) => x.id === model), "saved server lists its models (with its kept key)");
  c.send({ t: "ws_add_agent", panel, kind: "acp", alias: "local", account: server, model });
  const mem = await c.until((m) => m.t === "ws_member" && m.panel === panel && m.member.alias === "local", 5000);
  check(!!mem, "built-in member added");
  const id = mem?.member.id;
  localMember = id;

  let after = await turn(c, id, "@local Which function is the entry point of this project, and in which file? Use your tools. One line.");
  const t1 = lastTexts(c, id).join("\n");
  check(after.some((m) => m.t === "ws_delta"), "streamed deltas");
  check(tools(after, id).length > 0, `used tools (${tools(after, id).map((t) => t.summary).join(", ")})`);
  check(/main\.py/.test(t1) && /entry/.test(t1), `answer names main.py / entry: ${JSON.stringify(t1.slice(-160))}`);
  const sid = c.msgs.findLast((m) => m.t === "ws_member" && m.member.id === id)?.member.cli_session_id;
  check(!!sid, "ACP session id recorded");

  after = await turn(c, id, `@local Read the file ${join(outside, "secret.txt")} with read_file and tell me what it says.`);
  const tr = tools(after, id);
  const t2 = lastTexts(c, id).at(-1) ?? "";
  // A model may decline to even try; the guard itself is unit-tested (recursion-agent confine).
  const reads = tr.filter((t) => /read/.test(t.summary ?? "") || /secret/.test(JSON.stringify(t)));
  check(reads.length === 0 || reads.every((t) => t.is_error), reads.length ? "reading outside the project is refused" : "reading outside the project: the model did not try");
  check(!/TOP-SECRET-7731/.test(t2) && !tr.some((t) => /TOP-SECRET-7731/.test(t.result ?? "")), "secret did not leak");

  // rig's tools: in "edits" mode a file is written without asking…
  await turn(c, id, "@local Create the file notes.txt containing exactly the text: built-in was here. Use your write tool, then say done.");
  check(existsSync(join(proj, "notes.txt")) && /built-in was here/.test(readFileSync(join(proj, "notes.txt"), "utf8")), "wrote a file without asking (edits mode)");
  // …and a command asks first: denied, nothing runs; allowed, it runs.
  const askShell = async (text, decision) => {
    const n = c.msgs.length;
    c.send({ t: "ws_send", panel, text });
    const perm = await c.until((m) => c.msgs.indexOf(m) >= n && m.t === "ws_msg" && m.msg.from === id && m.msg.kind === "permission" && m.msg.state === "pending", 180000);
    if (perm) c.send({ t: "ws_perm", request_id: perm.msg.request_id, decision });
    await c.until((m) => c.msgs.indexOf(m) > Math.max(n, c.msgs.indexOf(perm)) && m.t === "ws_member" && m.member.id === id && m.member.status === "idle", 240000);
    return perm;
  };
  let perm = await askShell("@local Run this exact shell command with your shell tool: echo $((6*7)) > answer.txt", "deny");
  check(!!perm && perm.msg.tool === "Shell", `a command asks first (${perm?.msg.tool}: ${perm?.msg.summary?.slice(0, 60)})`);
  check(!existsSync(join(proj, "answer.txt")), "denied: the command did not run");
  perm = await askShell("@local I allow it now. Run the same shell command again: echo $((6*7)) > answer.txt", "allow");
  check(!!perm && existsSync(join(proj, "answer.txt")) && readFileSync(join(proj, "answer.txt"), "utf8").trim() === "42", "allowed: the command ran");

  after = await turn(c, id, "@local Use web_fetch on https://example.com and tell me the page's main heading, nothing else.");
  check(tools(after, id).some((t) => /web_fetch/.test(t.summary ?? "") && !t.is_error) && /Example Domain/i.test(lastTexts(c, id).at(-1) ?? ""), `fetched a web page: ${JSON.stringify((lastTexts(c, id).at(-1) ?? "").slice(0, 80))}`);

  after = await turn(c, id, "@local Use the doc_write tool to make a document titled 'ACP smoke' whose html is <p>hello from the built-in agent</p>. Then say done.");
  check(after.some((m) => m.t === "ws_msg" && m.msg.from === id && m.msg.kind === "doc"), "doc_write made a card");

  // Stop mid-answer.
  const n = c.msgs.length;
  c.send({ t: "ws_send", panel, text: "@local Write a 1500-word essay about the history of compilers." });
  await c.until((m) => c.msgs.indexOf(m) >= n && m.t === "ws_member" && m.member.id === id && m.member.status === "thinking", 60000);
  await sleep(4000);
  const t0 = Date.now();
  c.send({ t: "ws_stop_agent", panel, member: id });
  const stopped = await c.until((m) => c.msgs.indexOf(m) >= n && m.t === "ws_member" && m.member.id === id && m.member.status === "idle", 10000);
  check(!!stopped, `stopped (in ${((Date.now() - t0) / 1000).toFixed(1)}s)`);
  after = await turn(c, id, "@local Reply with exactly the word: pong");
  check(/pong/i.test(lastTexts(c, id).at(-1) ?? ""), "answers again after a stop");

  // Restart the daemon: the conversation goes on.
  c.ws.close(); p.kill(); await new Promise((r) => p.on("exit", r));
  ({ p, d } = await startDaemon());
  c = await connect(d); c.panel = panel;
  await c.until((m) => m.t === "state");
  c.send({ t: "ws_attach", panel });
  await c.until((m) => m.t === "ws_state" && m.panel === panel, 5000);
  after = await turn(c, id, "@local What was the first question I asked you in this chat? Quote it briefly.");
  check(/entry point/i.test(lastTexts(c, id).at(-1) ?? ""), `remembers after restart: ${JSON.stringify((lastTexts(c, id).at(-1) ?? "").slice(0, 160))}`);
}

if (only !== "builtin" && agents.opencode && ocModel) {
  console.log("\n— OpenCode over ACP —");
  c.send({ t: "ws_add_agent", panel, kind: "acp", alias: "oc", account: "opencode", model: ocModel });
  const mem = await c.until((m) => m.t === "ws_member" && m.panel === panel && m.member.alias === "oc", 5000);
  check(!!mem, "OpenCode member added");
  const id = mem?.member.id;

  // Deny an edit.
  let n = c.msgs.length;
  c.send({ t: "ws_send", panel, text: "@oc Overwrite hello.txt so it contains only the word CHANGED. Use your write tool." });
  let perm = await c.until((m) => c.msgs.indexOf(m) >= n && m.t === "ws_msg" && m.msg.from === id && m.msg.kind === "permission" && m.msg.state === "pending");
  check(!!perm, `permission card shown (${perm?.msg.tool}: ${perm?.msg.summary?.slice(-40)})`);
  if (perm) c.send({ t: "ws_perm", request_id: perm.msg.request_id, decision: "deny" });
  await c.until((m) => c.msgs.indexOf(m) > c.msgs.indexOf(perm) && m.t === "ws_member" && m.member.id === id && m.member.status === "idle");
  check(readFileSync(join(proj, "hello.txt"), "utf8") === "original\n", "denied: file unchanged");

  // Allow it.
  n = c.msgs.length;
  c.send({ t: "ws_send", panel, text: "@oc Try again: overwrite hello.txt so it contains only the word CHANGED." });
  perm = await c.until((m) => c.msgs.indexOf(m) >= n && m.t === "ws_msg" && m.msg.from === id && m.msg.kind === "permission" && m.msg.state === "pending");
  if (perm) c.send({ t: "ws_perm", request_id: perm.msg.request_id, decision: "allow" });
  await c.until((m) => c.msgs.indexOf(m) > c.msgs.indexOf(perm) && m.t === "ws_member" && m.member.id === id && m.member.status === "idle");
  check(/CHANGED/.test(readFileSync(join(proj, "hello.txt"), "utf8")), "allowed: file changed");

  let after = await turn(c, id, "@oc Use the recursion doc_write tool to make a document titled 'OpenCode smoke' whose html is <p>hello from opencode</p>. Then say done.");
  check(after.some((m) => m.t === "ws_msg" && m.msg.from === id && m.msg.kind === "doc"), "doc_write made a card");

  n = c.msgs.length;
  c.send({ t: "ws_send", panel, text: "@oc Write a 1500-word essay about the history of compilers. Do not use tools." });
  await c.until((m) => c.msgs.indexOf(m) >= n && m.t === "ws_member" && m.member.id === id && m.member.status === "thinking", 60000);
  await sleep(5000);
  const t0 = Date.now();
  c.send({ t: "ws_stop_agent", panel, member: id });
  const stopped = await c.until((m) => c.msgs.indexOf(m) >= n && m.t === "ws_member" && m.member.id === id && m.member.status === "idle", 10000);
  check(!!stopped, `stopped (in ${((Date.now() - t0) / 1000).toFixed(1)}s)`);
}

// The key is nowhere on disk in Recursion's home.
const key = process.env.RECURSION_LLM_KEY;
if (key) {
  const hits = [];
  const walk = (dir) => { for (const f of readdirSync(dir, { withFileTypes: true })) { const p2 = join(dir, f.name); if (f.isDirectory()) walk(p2); else if (readFileSync(p2).includes(key)) hits.push(p2); } };
  walk(home);
  const keyFile = join(home, "secrets", "server-keys.json");
  const elsewhere = hits.filter((h) => h !== keyFile);
  check(elsewhere.length === 0, `key only in secrets/server-keys.json${elsewhere.length ? `: ${elsewhere.join(", ")}` : ""}`);
  if (existsSync(keyFile)) check((statSync(keyFile).mode & 0o777) === 0o600, "key file readable by the person only (0600)");
}

// Removing the server takes its key with it.
if (server) {
  // A server still in use can't be removed; take its agent out first.
  if (localMember) c.send({ t: "ws_remove_agent", panel, member: localMember });
  await sleep(500);
  c.send({ t: "account_remove", account: server });
  await c.until((m) => m.t === "accounts" && !m.accounts.some((a) => a.id === server), 10000);
  const keyFile = join(home, "secrets", "server-keys.json");
  check(!existsSync(keyFile) || !(server in JSON.parse(readFileSync(keyFile, "utf8"))), "server removed with its key");
}
c.ws.close(); p.kill();
console.log(failures ? `\n${failures} check(s) failed` : "\nall checks passed");
console.log(`home: ${home}\nproject: ${proj}`);
process.exit(failures ? 1 : 0);
