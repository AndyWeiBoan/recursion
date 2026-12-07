// Opens the built UI (dist/) in headless Chrome and fails on any error thrown while it starts:
// a release whose window would come up blank (0.1.73: an import cycle threw at load) stops here.
// No daemon or Tauri is behind it; the UI must still load cleanly and wait to connect.
// Usage: pnpm test:ui, or node scripts/ui-smoke.mjs [dist]   (CHROME=/path/to/chrome to pick the browser)
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { existsSync, mkdtempSync } from "node:fs";
import { spawn } from "node:child_process";
import { tmpdir } from "node:os";
import { join, extname, resolve } from "node:path";

const dist = resolve(process.argv[2] ?? "dist");
const TYPES = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".svg": "image/svg+xml", ".json": "application/json", ".png": "image/png", ".woff2": "font/woff2" };
const server = createServer(async (req, res) => {
  const path = decodeURIComponent(new URL(req.url, "http://x").pathname);
  const file = join(dist, path === "/" ? "index.html" : path);
  try {
    const body = await readFile(file.startsWith(dist) ? file : join(dist, "index.html"));
    res.writeHead(200, { "content-type": TYPES[extname(file)] ?? "application/octet-stream" }).end(body);
  } catch {
    res.writeHead(404).end();
  }
});
await new Promise((r) => server.listen(0, "127.0.0.1", r));
const url = `http://127.0.0.1:${server.address().port}/`;

const chrome =
  process.env.CHROME ??
  ["/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", "/usr/bin/google-chrome", "/usr/bin/chromium", "/usr/bin/chromium-browser"].find(existsSync);
if (!chrome) throw new Error("no Chrome found (set CHROME)");
const proc = spawn(chrome, ["--headless=new", "--disable-gpu", "--no-first-run", "--no-default-browser-check", `--user-data-dir=${mkdtempSync(join(tmpdir(), "ui-smoke-"))}`, "--remote-debugging-port=0", "about:blank"], { stdio: ["ignore", "ignore", "pipe"] });
const wsUrl = await new Promise((ok, no) => {
  let err = "";
  proc.stderr.on("data", (d) => {
    err += d;
    const m = err.match(/DevTools listening on (ws:\/\/\S+)/);
    if (m) ok(m[1]);
  });
  proc.on("exit", () => no(new Error(`Chrome quit: ${err}`)));
  setTimeout(() => no(new Error("Chrome did not start")), 20000);
});

const ws = new WebSocket(wsUrl);
await new Promise((r, j) => ((ws.onopen = r), (ws.onerror = j)));
let next = 0;
const pending = new Map();
const errors = [];
ws.onmessage = (e) => {
  const m = JSON.parse(e.data);
  if (m.id && pending.has(m.id)) return pending.get(m.id)(m.result ?? m);
  if (m.method === "Runtime.exceptionThrown") errors.push(m.params.exceptionDetails.exception?.description ?? m.params.exceptionDetails.text);
  if (m.method === "Log.entryAdded" && m.params.entry.level === "error" && m.params.entry.source === "javascript") errors.push(m.params.entry.text);
};
const call = (method, params = {}, sessionId) => new Promise((r) => { const id = ++next; pending.set(id, r); ws.send(JSON.stringify({ id, method, params, sessionId })); });

const { targetId } = await call("Target.createTarget", { url: "about:blank" });
const { sessionId } = await call("Target.attachToTarget", { targetId, flatten: true });
await call("Runtime.enable", {}, sessionId);
await call("Log.enable", {}, sessionId);
await call("Page.enable", {}, sessionId);
await call("Page.navigate", { url }, sessionId);
await new Promise((r) => setTimeout(r, 5000));
const { result } = await call("Runtime.evaluate", { expression: "document.getElementById('root')?.childElementCount ?? -1", returnByValue: true }, sessionId);

proc.kill();
server.close();
ws.close();
if (errors.length || !(result?.value > 0)) {
  console.error(`UI smoke test failed: ${errors.length} error(s) at startup, root children ${result?.value}`);
  for (const e of errors) console.error("  " + e.split("\n").slice(0, 4).join("\n    "));
  process.exit(1);
}
console.log("UI smoke test: the window loads without errors");
