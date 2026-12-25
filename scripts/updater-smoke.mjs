// recursion-updater with real daemons, each in a data folder of its own, all at once (about 45 s).
//
//   cargo build --manifest-path crates/recursion-updater/Cargo.toml
//   node scripts/updater-smoke.mjs OLD NEW [only]
//
// With WINDOW=<the window's test program (cargo test --no-run in crates/recursion-cpui)>, of NEW's release,
// the window too: it begins the updater by itself and comes back to the new daemon.
//
// OLD: a recursiond of an earlier release, NEW: one of a later. No agent is asked: a script stands for Claude.
import { spawn, spawnSync } from "node:child_process";
import { mkdtempSync, mkdirSync, readFileSync, writeFileSync, copyFileSync, existsSync, readdirSync, rmSync, chmodSync } from "node:fs";
import { homedir } from "node:os";
import { join, resolve, dirname } from "node:path";

const [OLD, NEW, only] = [resolve(process.argv[2]), resolve(process.argv[3]), process.argv[4]];
const UPDATER = new URL("../crates/recursion-updater/target/debug/recursion-updater", import.meta.url).pathname;
const [, version, , protocol] = spawnSync(NEW, ["--version"], { env: { ...process.env, RECURSION_HOME: "/nonexistent" }, encoding: "utf8", timeout: 5000 }).stdout.trim().split(" ");
const root = mkdtempSync(join(homedir(), ".cache/rq-updater-smoke-"));
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const json = (p) => { try { return JSON.parse(readFileSync(p)); } catch { return null; } };
const alive = (pid) => { try { process.kill(pid, 0); return !readFileSync(`/proc/${pid}/stat`, "utf8").includes(") Z "); } catch { return false; } };
const until = async (f, ms, what) => {
  for (const end = Date.now() + ms; Date.now() < end; await sleep(50)) { const v = await f(); if (v) return v; }
  throw new Error(`not within ${ms} ms: ${what}`);
};
let failed = 0;

const script = (path, text) => { mkdirSync(dirname(path), { recursive: true }); writeFileSync(path, text); chmodSync(path, 0o755); return path; };
// Stands for an agent: answers what it is told after as many seconds.
const claude = script(join(root, "fake/claude"), `#!/usr/bin/python3
import json,sys,time
if "stream-json" not in sys.argv: sys.exit(0)
def out(m): print(json.dumps(m),flush=True)
for line in sys.stdin:
    m=json.loads(line)
    if m.get("type")=="control_request":
        out({"type":"control_response","response":{"subtype":"success","request_id":m["request_id"],"response":{}}}); continue
    if m.get("type")!="user": continue
    out({"type":"system","subtype":"init","session_id":"s1","model":"fake","tools":[]})
    time.sleep(60 if "LONG" in line else 4)
    out({"type":"assistant","session_id":"s1","message":{"id":"x","role":"assistant","content":[{"type":"text","text":"FINISHED"}]}})
    out({"type":"result","subtype":"success","is_error":False,"session_id":"s1","result":"FINISHED","num_turns":1,"usage":{"input_tokens":1,"output_tokens":1}})
`);
const shell = script(join(root, "fake/sh"), `#!/bin/bash
[ "$1" = -l ] && [ -n "$2" ] || exec /bin/bash --norc
printf '%s\\n' "${dirname(claude)}:/usr/bin:/bin"; printf 'claude=%s\\n' "${claude}"; printf 'codex=\\n'
`);

function place(name) {
  const home = join(root, name);
  mkdirSync(join(home, "workspaces"), { recursive: true });
  const leaf = (id, panel) => ({ id, name: "", root: { type: "leaf", panel }, focus: panel });
  writeFileSync(join(home, "state.json"), JSON.stringify({
    sessions: [{ id: "s", name: "Demo", cwd: root, group: "", windows: [leaf("w1", "p"), leaf("w2", "t")], active_window: "w1", docs: [] }],
    panels: { p: { id: "p", kind: "workspace", title: "dev" }, t: { id: "t", kind: "terminal", title: "server" } }, active_session: "s",
  }));
  writeFileSync(join(home, "workspaces/p.json"), JSON.stringify({ members: [{ id: "m1", kind: "claude", alias: "claude", mode: "edits", status: "idle" }], messages: [{ id: "a1", seq: 1, ts: 1790000000000, from: "you", kind: "text", text: "KEEP ME" }] }));
  const env = { ...process.env, RECURSION_HOME: home, SHELL: shell, RUST_LOG: "warn" };
  const t = {
    home, env,
    now: () => json(join(home, "daemon.json")),
    tale: () => json(join(home, "update.json")),
    chat: () => readFileSync(join(home, "workspaces/p.json"), "utf8"),
    async daemon(bin) {
      const p = spawn(bin, { env, stdio: "ignore", detached: true });
      return until(() => { const d = t.now(); return d?.pid === p.pid && d; }, 15000, "a daemon");
    },
    /** Runs the updater to its end: how it ended. */
    update(daemon = NEW, more = {}) {
      const p = spawn(UPDATER, ["--home", home, "--daemon", daemon, "--version", more.version ?? version, "--protocol", protocol], { env, stdio: "ignore" });
      t.updater = p;
      return new Promise((r) => p.on("exit", () => r(t.tale()?.phase)));
    },
    phase: (phase, ms = 15000) => until(() => t.tale()?.phase === phase && t.tale(), ms, `phase ${phase}`),
    async join() {
      const d = t.now();
      const ws = new WebSocket(`ws://127.0.0.1:${d.port}/ws?token=${d.token}`);
      await new Promise((r, no) => ((ws.onopen = r), (ws.onerror = no)));
      return (m) => ws.send(JSON.stringify(m));
    },
    end() {
      for (const pid of [t.updater?.pid, t.now()?.pid]) if (pid && alive(pid)) process.kill(pid, "SIGTERM");
    },
  };
  return t;
}

/** A daemon that says it is NEW and then does as `then` says. */
const broken = (t, then) => script(join(t.home, "../broken-" + t.home.split("/").pop(), "recursiond"), `#!/bin/bash
[ "$1" = --version ] && { echo "recursiond ${version} protocol ${protocol}"; exit 0; }
${then}
`);
const spoil = 'echo \'{"spoilt":1}\' > "$RECURSION_HOME/state.json"; echo spoilt > "$RECURSION_HOME/workspaces/p.json"; echo "cannot read this" >&2;';

const cases = {
  async "an idle one is changed at once, old windows closed, others left"(t, ok) {
    const old = await t.daemon(OLD);
    const app = join(root, "recursion-app");
    copyFileSync("/usr/bin/sleep", app);
    const mine = spawn(app, ["300"], { env: t.env }), other = spawn(app, ["300"], { env: { ...t.env, RECURSION_HOME: root } });
    await t.join();
    ok(await t.update() === "done", "done");
    const d = t.now();
    ok(d.version === version && d.pid !== old.pid && !alive(old.pid) && alive(d.pid), "the new daemon alone runs");
    ok(!alive(mine.pid), "the old window is closed");
    ok(alive(other.pid), "one on another folder is left");
    other.kill();
    ok(t.chat().includes("KEEP ME") && json(join(t.home, "state.json")).panels.p.title === "dev", "the data is there");
    ok(existsSync(join(t.home, "bin", old.version, "recursiond")), "the old daemon is kept");
    ok(readdirSync(join(t.home, "update-backups")).length === 1, "and a copy of the data");
    ok(await t.update() === "done" && t.now().pid === d.pid, "again: nothing to do");
  },
  async "a busy agent is waited for, and its answer kept"(t, ok) {
    const old = await t.daemon(OLD);
    (await t.join())({ t: "ws_send", panel: "p", text: "hello" });
    await sleep(1500);
    const done = t.update();
    const w = await t.phase("waiting");
    ok(JSON.stringify(w.busy) === '[{"chat":"dev","who":["claude"]}]', `says who: ${JSON.stringify(w.busy)}`);
    ok(alive(old.pid), "the old daemon goes on");
    ok(await done === "done" && t.chat().includes("FINISHED"), "changed once it had answered");
  },
  async "now, though busy; later, and it goes on"(t, ok) {
    const old = await t.daemon(OLD);
    const send = await t.join();
    send({ t: "ws_send", panel: "p", text: "LONG" });
    send({ t: "term_attach", panel: "t", cols: 80, rows: 24 });
    await sleep(1000);
    send({ t: "term_input", panel: "t", data: "sleep 300\n" });
    await sleep(1500);
    let done = t.update();
    await t.phase("waiting");
    const w = await until(() => t.tale().busy?.length === 2 && t.tale(), 5000, "both busy: " + JSON.stringify(t.tale())).catch((e) => (ok(false, e.message), t.tale()));
    ok(w.busy?.some((b) => b.terminal === "server" && b.runs === "sleep"), "a terminal's program too");
    writeFileSync(join(t.home, "update.later"), "");
    ok(await done === "later" && alive(old.pid), "later: the old one goes on");
    done = t.update();
    await sleep(2500);
    writeFileSync(join(t.home, "update.now"), "");
    ok(await done === "done" && !alive(old.pid) && t.now().version === version, "now: changed");
    ok(t.chat().includes("LONG"), "what was asked is kept");
  },
  async "one that can't run here: nothing is touched"(t, ok) {
    const old = await t.daemon(OLD);
    ok(await t.update(script(join(root, "bad/recursiond"), "#!/bin/bash\necho no such library >&2; exit 127\n")) === "failed", "failed");
    ok(t.tale().error.includes("no such library"), "says why");
    ok(alive(old.pid) && t.now().pid === old.pid, "the old daemon never stopped");
  },
  async "one that falls over the data: data and daemon put back"(t, ok) {
    const old = await t.daemon(OLD);
    ok(await t.update(broken(t, spoil + " exit 1")) === "restored", "restored");
    const d = t.now();
    ok(d.version === old.version && d.pid !== old.pid && alive(d.pid), "the old version runs again");
    ok(t.chat().includes("KEEP ME") && json(join(t.home, "state.json")).panels.p, "with its data");
    ok(t.tale().error.includes("cannot read this"), "says why");
  },
  async "one that hangs: put back"(t, ok) {
    const old = await t.daemon(OLD);
    ok(await t.update(broken(t, spoil + " trap '' TERM; while :; do sleep 1; done")) === "restored", "restored");
    ok(t.now().version === old.version && alive(t.now().pid) && t.chat().includes("KEEP ME"), "as it was");
  },
  async "cut short while starting: taken up from the first copy"(t, ok) {
    await t.daemon(OLD);
    t.update(broken(t, spoil + " sleep 20"));
    await t.phase("starting");
    await until(() => t.chat().includes("spoilt"), 5000, "spoilt");
    t.updater.kill("SIGKILL");
    await sleep(300);
    const first = t.tale().backup;
    ok(await t.update(broken(t, "exit 1")) === "restored", "the next one goes back");
    ok(t.tale().backup === first && t.chat().includes("KEEP ME"), "to the data from before the first");
  },
  async "never back to an earlier release; and with none running, one is started"(t, ok) {
    ok(await t.update() === "done" && t.now().version === version, "started");
    const d = t.now();
    ok(await t.update(NEW, { version: "1.0.0" }) === "newer" && alive(d.pid), "left as it is");
  },
  ...(process.env.WINDOW && {
    async "the window sees to it by itself"(t, ok) {
      await t.daemon(OLD);
      const send = await t.join();
      send({ t: "term_attach", panel: "t", cols: 80, rows: 24 });
      await sleep(1000);
      send({ t: "term_input", panel: "t", data: "sleep 300\n" });
      await sleep(1500);
      const p = spawn(resolve(process.env.WINDOW), ["changes_its_daemon", "--ignored", "--nocapture"], { env: { ...t.env, JOIN: t.home, RECURSION_DAEMON: NEW, RECURSION_UPDATER: UPDATER } });
      let out = "";
      for (const s of [p.stdout, p.stderr]) s.on("data", (d) => (out += d));
      ok((await new Promise((r) => p.on("exit", r))) === 0 && out.includes("1 passed"), "waits, is told now, joins the new one" + (out.includes("1 passed") ? "" : ":\n" + out));
    },
  }),
};

try {
  await Promise.all(Object.entries(cases).filter(([n]) => !only || n.includes(only)).map(async ([name, f], i) => {
    const t = place(`h${i}`);
    const said = [];
    const ok = (v, what) => { said.push(`   ${v ? "✓" : "✗"} ${what}`); if (!v) failed++; };
    const from = Date.now();
    try { await f(t, ok); } catch (e) { ok(false, `${e.message} ${JSON.stringify(t.tale())}`); }
    t.end();
    console.log([`${name} (${((Date.now() - from) / 1000).toFixed(0)} s)`, ...said].join("\n"));
  }));
  await sleep(2000);
} finally {
  if (failed) console.log(`${failed} failed; the folders: ${root}`);
  else rmSync(root, { recursive: true, force: true });
}
process.exit(failed ? 1 : 0);
