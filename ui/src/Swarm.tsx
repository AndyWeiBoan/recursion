// Swarm (crates/recursiond/src/agents/project.rs): `/Swarm @x` makes x lead the chat's swarm. Each
// of its plans is one card in the chat, drawn where the plan last moved and updated in place: a row
// per task (who, how far, what it waits for), the human's choices and a worker's permission asks on
// their row, a row folding out its card, result and what was said on it. No board, no summary page.
import { useEffect, useMemo, useState, useSyncExternalStore } from "react";
import { send, useWorkspace } from "./client";
import { t } from "./i18n";
import { BrandMark, Icon } from "./icons";
import type { AgentKind, Msg, Plan, Task, Workspace } from "./types";
import { renderMarkdown, TaskTranscript } from "./WorkspaceView";

type TaskRef = { list: string; task: string };
type Who = AgentKind | "script" | "agent" | "engine";

// ── Which rows are folded out, per chat; a link elsewhere (Materials) folds one out and scrolls to it. ──
const opened = new Map<string, string>();
// Plans folded (or unfolded) by the human; otherwise a finished plan is folded, a running one open.
const folded = new Map<string, boolean>();
const subs = new Set<() => void>();
const ping = () => subs.forEach((f) => f());
const useOpened = (panel: string) => useSyncExternalStore((f) => (subs.add(f), () => subs.delete(f)), () => opened.get(panel) ?? "");
const setOpened = (panel: string, id: string) => (opened.set(panel, id), ping());
export function openSwarmTask(panel: string, r: TaskRef) {
  setOpened(panel, r.task);
  requestAnimationFrame(() => document.querySelector(`[data-swarm-task="${r.task}"]`)?.scrollIntoView({ block: "center", behavior: "smooth" }));
}

/** The plans this chat's swarm leader laid out (a workflow run or a debate is not one). */
export function swarmPlans(ws: Workspace | null | undefined): Plan[] {
  const lead = ws?.swarm;
  if (!lead) return [];
  return (ws.todo_lists ?? []).filter((l) => !l.from && l.items.some((x) => x.by === lead || !!x.ver));
}

// ── What a task is. ──
const asking = (x: Task) => !!x.ask && !x.ask.answer;
const through = (x: Task) => x.state === "done" || (x.state === "failed" && !!x.ignored);
const claimedAt = (x: Task) => [...(x.log ?? [])].reverse().find((e) => e.what === "claim")?.at;
const doneAt = (x: Task) => [...(x.log ?? [])].reverse().find((e) => e.what === "done" || e.what === "pass")?.at;
const STALL_MS = 5 * 60_000;
/** What the task's worker waits for the human to allow (a tool it asked for), if anything. */
function permOf(x: Task, ws: Workspace): (Msg & { kind: "permission" }) | undefined {
  if (!x.worker) return undefined;
  const ps = ws.messages.filter((m): m is Msg & { kind: "permission" } => m.kind === "permission" && m.state === "pending" && m.from === x.worker);
  return ps[ps.length - 1];
}
function lastSign(x: Task, ws: Workspace, now: number) {
  const m = ws.members.find((y) => y.id === x.worker);
  if (m && m.status !== "idle") return now;
  const said = ws.messages.filter((y) => y.from === x.worker).slice(-1)[0]?.ts ?? 0;
  return Math.max(claimedAt(x) ?? 0, m?.status_at ?? 0, said);
}
type Dot = "done" | "doing" | "wait" | "todo" | "bad";
/** A task's mark and what it waits for, in words. */
function stateOf(x: Task, l: Plan, ws: Workspace, now: number): { dot: Dot; text: string; tone?: "a" | "r" | "g" } {
  if (through(x)) return { dot: "done", text: (x.ver ?? 0) > 1 ? `✓ v${x.ver}` : "✓", tone: "g" };
  if (x.state === "failed") return { dot: "bad", text: t("pm.st.failed"), tone: "r" };
  if (asking(x)) return x.ask!.kind === "stall" ? { dot: "bad", text: t("pm.st.stalled"), tone: "r" } : { dot: "wait", text: t("pm.st.decide"), tone: "a" };
  const perm = permOf(x, ws);
  if (perm) return { dot: "wait", text: t("pm.st.allowTool", { tool: perm.tool }), tone: "a" };
  if (l.auto?.paused) return { dot: "todo", text: t("pm.st.paused") };
  if (x.state === "review") return { dot: "doing", text: t("pm.col.review") };
  if (x.state === "todo") return { dot: "todo", text: x.queue || t("pm.waitPrev") };
  if (x.state === "waiting") return { dot: "wait", text: x.wait || t("pm.st.waiting"), tone: "a" };
  if (now - lastSign(x, ws, now) >= STALL_MS) return { dot: "bad", text: t("pm.st.stalled"), tone: "r" };
  const back = (x.log ?? []).some((e) => e.what === "back");
  const mins = Math.max(0, Math.round((now - (claimedAt(x) ?? now)) / 60_000));
  if (back) return { dot: "doing", text: t("swarm.st.again", { v: x.ver ?? 2 }), tone: "r" };
  return { dot: "doing", text: mins < 1 ? t("swarm.st.started") : t("swarm.st.working", { m: mins }) };
}

/** Who does it: the one on it, or who it is for (a new worker of a kind, the leader, a script). */
function whoOf(x: Task, ws: Workspace): { k: Who; name: string } {
  if (x.script) return { k: "script", name: t("pm.script") };
  const id = x.worker ?? x.done_by ?? [...(x.log ?? [])].reverse().find((e) => e.what === "claim")?.by;
  const m = id ? ws.members.find((y) => y.id === id) : undefined;
  const kind = (k: AgentKind) => (k === "codex" ? "Codex" : "Claude");
  if (m) return { k: m.temp_task ? m.kind : "agent", name: `@${m.alias}` };
  const f = id ? ws.former?.[id] : undefined;
  if (f) return { k: f.kind, name: `@${f.alias}` };
  const a = x.assign;
  if (a && typeof a === "object" && "member" in a) {
    const lead = ws.members.find((y) => y.id === a.member);
    return { k: "agent", name: lead ? `@${lead.alias}` : t("pm.agent") };
  }
  const codex = a && typeof a === "object" && "agent" in a && a.agent.startsWith("codex");
  return { k: codex ? "codex" : "claude", name: kind(codex ? "codex" : "claude") };
}
function Mark({ k, size = 15 }: { k: Who; size?: number }) {
  if (k === "codex") return <BrandMark kind="codex" size={size} />;
  if (k === "script" || k === "engine") return <span className="pmx-mark-sys" style={{ width: size, height: size }} />;
  return <BrandMark kind="claude" size={size} />;
}

/** Things waiting for the human in a chat's swarm: questions on its cards and its workers' permission asks. */
export const pendingAsks = (ws: Workspace | null | undefined) => {
  if (!ws) return 0;
  return swarmPlans(ws).flatMap((l) => l.items).filter((x) => !x.archived && (asking(x) || !!permOf(x, ws))).length;
};

function useNow(ms = 15_000) {
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    const id = window.setInterval(() => setNow(Date.now()), ms);
    return () => window.clearInterval(id);
  }, [ms]);
  return now;
}
const md = (s: string) => <span className="pmx-md" dangerouslySetInnerHTML={{ __html: renderMarkdown(s, {}) }} />;

/** What was said on a task, as messages: its workers' words, tools and permission asks, and the card's
 * events among them (Recursion's as a ⚙ line, the leader's and the workers' as what they said). */
function taskMsgs(task: Task, ws: Workspace, lead?: string): Msg[] {
  const mine = new Set((task.log ?? []).filter((e) => e.what === "claim" && e.by !== lead).map((e) => e.by));
  const out: Msg[] = ws.messages.filter((m) => m.kind !== "run" && m.kind !== "permission" && (m.run?.task === task.id || (!m.run && mine.has(m.from))));
  (task.channel ?? []).forEach((ch, i) => {
    let c = ch;
    const base = { id: `ch-${task.id}-${i}`, ts: c.at, seq: 0, streaming: false };
    const label = c.kind === "said" ? "" : t(`pm.ck.${c.kind}`);
    if (c.kind === "ask" && asking(task)) return;
    const copy = c.by === "auto" && /^own copy: .* \(branch (\S+)\)$/.exec(c.text);
    if (copy) c = { ...c, text: t("pm.ownCopy", { branch: copy[1] }) };
    if (c.by === "auto" || c.kind === "edit") out.push({ ...base, from: "system", kind: "system", text: `⚙ ${c.kind === "edit" ? `${label} v${c.ver ?? task.ver ?? 1} · ` : label ? label + " · " : ""}${c.text}` });
    else if (c.kind === "answer") out.push({ ...base, from: "system", kind: "system", text: `✓ ${t("pm.chose", { pick: c.text })}` });
    else out.push({ ...base, from: c.by, kind: "text", turn: true, text: label ? `**${label}**　${c.text}` : c.text });
  });
  return out.sort((a, b) => a.ts - b.ts);
}

/** A plan of the swarm, as one card in the chat. */
export function SwarmCard({ panel, ws, plan }: { panel: string; ws: Workspace; plan: Plan }) {
  const now = useNow();
  const open = useOpened(panel);
  useSyncExternalStore((f) => (subs.add(f), () => subs.delete(f)), () => folded.get(plan.id));
  const items = plan.items.filter((x) => !x.archived);
  const done = items.filter(through).length;
  const started = Math.min(...items.map((x) => claimedAt(x) ?? Infinity));
  const ended = done === items.length ? Math.max(...items.map((x) => doneAt(x) ?? 0)) : now;
  const mins = Number.isFinite(started) ? Math.max(0, Math.round((ended - started) / 60_000)) : 0;
  const cost = items.reduce((s, x) => s + (x.spent?.cost_usd ?? 0), 0);
  const all = items.length > 0 && done === items.length;
  const fold = folded.get(plan.id) ?? all;
  const toggle = () => (folded.set(plan.id, !fold), ping());
  // Folded: what waits for the human still shows.
  const shown = fold ? items.filter((x) => asking(x) || !!permOf(x, ws)) : items;
  return (
    <div className={`swc${fold ? " fold" : ""}`}>
      <div className="swc-h" role="button" tabIndex={0} aria-expanded={!fold} onClick={toggle} onKeyDown={(e) => (e.key === "Enter" || e.key === " ") && (e.preventDefault(), toggle())}>
        <Icon name="expand" size={12} className="chev" />
        {all && <span className="swc-i i-done" />}
        <b>{plan.name}</b>
        <span className="r">
          {done} / {items.length}
          {mins > 0 && <> · {t("swarm.mins", { m: mins })}</>}
          {cost > 0 && <> · ${cost.toFixed(2)}</>}
        </span>
      </div>
      {!all && <div className="swc-bar"><i style={{ width: `${items.length ? (done / items.length) * 100 : 0}%` }} /></div>}
      {shown.map((x) => (
        <Row key={x.id} panel={panel} ws={ws} plan={plan} x={x} now={now} open={open === x.id} />
      ))}
      {plan.auto?.paused && !all && !fold && (
        <div className="swc-f">
          <span>{plan.auto.why || t("pm.st.paused")}</span>
          <button className="p" onClick={() => send({ t: "plan_auto", panel, list: plan.id, on: true })}>{t("pm.resume")}</button>
        </div>
      )}
    </div>
  );
}

function Row({ panel, ws, plan, x, now, open }: { panel: string; ws: Workspace; plan: Plan; x: Task; now: number; open: boolean }) {
  const st = stateOf(x, plan, ws, now);
  const who = whoOf(x, ws);
  const perm = permOf(x, ws);
  const toggle = () => setOpened(panel, open ? "" : x.id);
  return (
    <div className={`swc-t${open ? " open" : ""}`} data-swarm-task={x.id}>
      <div className="swc-r" role="button" tabIndex={0} aria-expanded={open} onClick={toggle} onKeyDown={(e) => (e.key === "Enter" || e.key === " ") && e.target === e.currentTarget && (e.preventDefault(), toggle())}>
        <span className={`swc-i i-${st.dot}`} />
        <span className={`n${through(x) ? " dim" : ""}`}>
          {x.text}
          {x.state === "todo" && x.queue && <small>{x.queue}</small>}
        </span>
        <span className="w"><Mark k={who.k} size={14} />{who.name}</span>
        <span className={`s${st.tone ? " " + st.tone : ""}`}>{st.text}</span>
        <Icon name="expand" size={12} className="chev" />
      </div>
      {asking(x) && (
        <div className="swc-ask">
          <div className="q">{x.ask!.q}</div>
          {x.ask!.why && <div className="d">{x.ask!.why}</div>}
          <div className="o">
            {x.ask!.options.map((o, i) => (
              <button key={i} className={i === (x.ask!.main ?? 0) ? "p" : ""} onClick={() => send({ t: "task_answer", panel, list: plan.id, id: x.id, choice: i })}>{o}</button>
            ))}
          </div>
        </div>
      )}
      {!asking(x) && perm && (
        <div className="swc-ask">
          <div className="q">{t("pm.st.allowTool", { tool: perm.tool })}</div>
          <div className="o row">
            <button className="p" onClick={() => send({ t: "ws_perm", request_id: perm.request_id, decision: "allow" })}>{t("pm.permAllow")}</button>
            <button onClick={() => send({ t: "ws_perm", request_id: perm.request_id, decision: "deny" })}>{t("pm.permDeny")}</button>
          </div>
        </div>
      )}
      {open && <Detail panel={panel} ws={ws} x={x} />}
    </div>
  );
}

/** A row folded out: its card (what, acceptance, limits), what came of it, and what was said on it. */
function Detail({ panel, ws, x }: { panel: string; ws: Workspace; x: Task }) {
  const msgs = useMemo(() => taskMsgs(x, ws, ws.swarm ?? undefined), [ws.messages, x, ws.swarm]);
  const by = new Set([x.worker, x.done_by, ...(x.log ?? []).filter((e) => e.what === "claim").map((e) => e.by)].filter(Boolean));
  const mats = (ws.artifacts ?? []).filter((a) => !a.removed && by.has(a.by));
  const old = x.result_ver != null && (x.ver ?? 0) > x.result_ver;
  return (
    <div className="swc-d">
      <div className="kv">
        {x.goal && <><span>{t("pm.c.goal")}</span><Fold>{md(x.goal)}</Fold></>}
        {x.accept && <><span>{t("pm.c.accept")}</span><div>{x.accept}</div></>}
        {x.forbid && <><span>{t("pm.c.forbid")}</span><div>{x.forbid}</div></>}
        {(x.result || (x.files ?? []).length > 0 || mats.length > 0) && (
          <>
            <span>{t("pm.c.result")}{old && <> · {t("pm.c.old")}</>}</span>
            <div>
              {x.result && md(x.result)}
              {(x.files ?? []).map((f) => <div key={f} className="f"><Icon name="file" size={13} />{f}</div>)}
              {mats.map((a) => <div key={a.id} className="f"><Icon name={a.kind === "doc" ? "doc" : "file"} size={13} />{a.title}</div>)}
            </div>
          </>
        )}
        {x.spent && <><span>{t("pm.c.spent")}</span><div>${x.spent.cost_usd.toFixed(2)}{(x.ver ?? 0) > 1 && ` · v${x.ver}`}</div></>}
      </div>
      <div className="lg">{msgs.length ? <TaskTranscript panel={panel} ws={ws} messages={msgs} /> : <div className="pmx-empty">{t("pm.notStarted")}</div>}</div>
    </div>
  );
}

/** Long text shown a few lines high, the rest a click away. */
function Fold({ children }: { children: React.ReactNode }) {
  const [all, setAll] = useState(false);
  return (
    <div className={`swc-fold${all ? " all" : ""}`}>
      <div className="in">{children}</div>
      <button onClick={() => setAll(!all)}>{t(all ? "swarm.less" : "swarm.more")}</button>
    </div>
  );
}

/** A task's chat window from project mode (one left open from before): what was said on it, read only. */
export function TaskChatView({ chat, r }: { chat: string; r: TaskRef }) {
  const ws = useWorkspace(chat);
  useEffect(() => send({ t: "ws_attach", panel: chat }), [chat]);
  const l = ws?.todo_lists?.find((x) => x.id === r.list);
  const x = l?.items.find((y) => y.id === r.task);
  if (!ws || !l || !x) return <div className="ws"><div className="pmx-empty">{ws ? t("pm.noTask") : ""}</div></div>;
  return (
    <div className="ws">
      <div className="ws-main"><div className="swc swc-solo"><Row panel={chat} ws={ws} plan={l} x={x} now={Date.now()} open /></div></div>
    </div>
  );
}
