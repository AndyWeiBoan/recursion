// Swarm (crates/recursiond/src/agents/project.rs): `/Swarm @x` makes x lead the chat's swarm. It
// works in the background: the chat keeps what was said to the human, a card where a plan began and
// one where it waits for them. Its plans are the chat's plans (Materials › 任務), each task's row
// saying what its worker does now; what was said on a task, or by the leader, opens in a window.
import { useEffect, useMemo, useState } from "react";
import { getWorkspace, onReconnect, send, useSelect, useWorkspace } from "./client";
import { openDiff } from "./DiffView";
import { t } from "./i18n";
import { BrandMark, Icon } from "./icons";
import type { AgentKind, Msg, Plan, Task, Workspace } from "./types";
import { openThreads } from "./threadsUI";
import { showTodoList } from "./todoOpen";
import { QuoteButton } from "./refs";
import { modelLabel, renderMarkdown, TaskTranscript, toolName } from "./WorkspaceView";

type TaskRef = { list: string; task: string };
type Who = AgentKind | "script" | "agent" | "engine";

/** The plans this chat's swarm leader laid out (a workflow run or a debate is not one). */
export function swarmPlans(ws: Workspace | null | undefined): Plan[] {
  return (ws?.todo_lists ?? []).filter((l) => !l.from && !!l.lead);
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
/** Why the engine holds a running plan for the human (no worker of a kind to start, the quota low…), in
 * its words without the ⚙ and the plan's name; and the task it holds, by name. */
export function held(l: Plan): { why: string; task?: string } | null {
  const why = l.auto?.why;
  if (!why || l.auto?.paused || l.items.filter((x) => !x.archived).every(through)) return null;
  const m = /「[^」]*」\s*([\d.]+)?「([^」]*)」\s*(?:等人[:：])?\s*(.*)$/.exec(why);
  return m ? { why: m[3] || why, task: m[2] } : { why: why.replace(/^⚙\s*/, "") };
}
/** A task's mark and what it waits for, in words. */
function stateOf(x: Task, l: Plan, ws: Workspace, now: number): { dot: Dot; text: string; tone?: "a" | "r" | "g" } {
  if (through(x)) return { dot: "done", text: outcome(x) };
  if (x.state === "failed") return { dot: "bad", text: t("pm.st.failed"), tone: "r" };
  if (asking(x)) return x.ask!.kind === "stall" ? { dot: "bad", text: t("pm.st.stalled"), tone: "r" } : { dot: "wait", text: t("pm.st.decide"), tone: "a" };
  const perm = permOf(x, ws);
  if (perm) return { dot: "wait", text: t("pm.st.allowTool", { tool: perm.tool }), tone: "a" };
  if (l.auto?.paused) return { dot: "todo", text: t("pm.st.paused") };
  if (x.state === "review") return { dot: "doing", text: t("pm.col.review") };
  const h = held(l);
  if (h?.task === x.text && (x.state === "todo" || x.state === "waiting")) return { dot: "wait", text: h.why, tone: "a" };
  if (x.state === "todo") return { dot: "todo", text: x.queue || t("pm.waitPrev") };
  if (x.state === "waiting") return { dot: "wait", text: x.wait || t("pm.st.waiting"), tone: "a" };
  if (now - lastSign(x, ws, now) >= STALL_MS) return { dot: "bad", text: t("pm.st.stalled"), tone: "r" };
  const back = (x.log ?? []).some((e) => e.what === "back");
  const mins = Math.max(0, Math.round((now - (claimedAt(x) ?? now)) / 60_000));
  if (back) return { dot: "doing", text: t("swarm.st.again", { v: x.ver ?? 2 }), tone: "r" };
  return { dot: "doing", text: mins < 1 ? t("swarm.st.started") : t("swarm.st.working", { m: mins }) };
}

// A preview of the recorded decision or hand-in. Leave the complete Markdown in the channel.
function outcome(x: Task) {
  if (x.ignored) return t("task.state.ignored");
  const review = [...(x.channel ?? [])].reverse().find((c) => c.kind === "pass");
  // Prefer a short, verbatim verification line. Never infer success from the task state.
  const check = review?.text.match(/(?:^|[，,。\s])(\d+\s*項(?:測試)?(?:全部通過|全過|通過)|\d+ tests? passed)(?=[。.!，,\s]|$)/i);
  if (check) return check[1];
  const decision = x.ask?.kind !== "stall" && x.ask?.answer;
  const result = (x.result || decision || "").trim().split(/[\n。！？]|\.\s/)[0];
  return result.replace(/^#+\s*/, "").replace(/[`*]/g, "").trim() || t("pm.st.done");
}

/** Who does it: the one on it, or who it is for (a new worker of a kind, the leader, a script). */
export function whoOf(x: Task, ws: Workspace): { k: Who; name: string } {
  if (x.script) return { k: "script", name: t("pm.script") };
  const id = x.worker ?? x.done_by ?? [...(x.log ?? [])].reverse().find((e) => e.what === "claim")?.by;
  const m = id ? ws.members.find((y) => y.id === id) : undefined;
  const kind = (k: AgentKind) => k === "acp" ? "ACP" : k === "codex" ? "Codex" : "Claude";
  if (m) return { k: m.kind, name: m.temp_task ? kind(m.kind) : `@${m.alias}` };
  const f = id ? ws.former?.[id] : undefined;
  if (f) return { k: f.kind, name: kind(f.kind) };
  const a = x.assign;
  if (a && typeof a === "object" && "member" in a) {
    const lead = ws.members.find((y) => y.id === a.member);
    return { k: lead?.kind ?? "agent", name: lead ? `@${lead.alias}` : t("pm.agent") };
  }
  const codex = a && typeof a === "object" && "agent" in a && a.agent.startsWith("codex");
  return { k: codex ? "codex" : "claude", name: kind(codex ? "codex" : "claude") };
}
export function Mark({ k, size = 15 }: { k: Who; size?: number }) {
  if (k === "codex" || k === "acp") return <BrandMark kind={k} size={size} />;
  if (k === "script" || k === "engine") return <span className="pmx-mark-sys" style={{ width: size, height: size }} />;
  return <BrandMark kind="claude" size={size} />;
}

/** Things waiting for the human in a chat's swarm: questions on its cards and its workers' permission asks. */
export const pendingAsks = (ws: Workspace | null | undefined) => {
  if (!ws) return 0;
  return swarmPlans(ws).flatMap((l) => l.items).filter((x) => !x.archived && (asking(x) || !!permOf(x, ws))).length;
};

export function useNow(ms = 15_000) {
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    const id = window.setInterval(() => setNow(Date.now()), ms);
    return () => window.clearInterval(id);
  }, [ms]);
  return now;
}
const md = (s: string) => <div className="pmx-md md" dangerouslySetInnerHTML={{ __html: renderMarkdown(s, {}) }} />;

/** What was said on a task, as messages: its workers' words, tools and permission asks, and the card's
 * events among them (Recursion's as a ⚙ line, the leader's and the workers' as what they said). */
function taskMsgs(task: Task, ws: Workspace, lead?: string): Msg[] {
  const mine = new Set((task.log ?? []).filter((e) => e.what === "claim" && e.by !== lead && e.by !== "you" &&
    !ws.members.some((m) => m.id === e.by && !m.temp_task)).map((e) => e.by));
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

/** The leader's turns the engine woke it for (a task handed in, a choice made): what it said there is
 * the swarm's, on its window's 代理人 row, not in the chat; its plan by message. A finished plan's last
 * such turn is its report: its words stay in the chat too. */
export function swarmTurns(ws: Workspace | null | undefined): { lead: Map<string, string>; report: Set<string> } {
  const lead = new Map<string, string>();
  const report = new Set<string>();
  const plans = new Map(swarmPlans(ws).map((p) => [p.id, p]));
  if (!ws || !plans.size) return { lead, report };
  // Each leader on its own (several may lead at once): the plan its next turn was woken for, and the turn it is on.
  // The human spoke since a leader's last turn: that turn answers them too (a wake may come with it), so it is the chat's.
  const st = new Map<string, { woke: string | null; heard: boolean; cur: string | null }>();
  for (const p of plans.values()) st.set(p.lead!, { woke: null, heard: false, cur: null });
  const lastTurn = new Map<string, string[]>();
  for (const m of ws.messages) {
    if (m.kind === "run" && m.woke && plans.get(m.plan)?.lead === m.woke) st.get(m.woke)!.woke = m.plan;
    else if (m.from === "you" && m.kind === "text") for (const s of st.values()) s.heard = true;
    const s = st.get(m.from);
    if (!s) continue;
    if (m.turn) {
      s.cur = s.heard ? null : s.woke;
      s.woke = null;
      s.heard = false;
      if (s.cur) lastTurn.set(s.cur, []);
    }
    if (!s.cur || m.kind === "permission") continue;
    lead.set(m.id, s.cur);
    if (m.kind === "text") lastTurn.get(s.cur)!.push(m.id);
  }
  for (const [id, ids] of lastTurn) {
    const p = plans.get(id)!;
    const items = p.items.filter((x) => !x.archived);
    if (items.length && items.every(through)) ids.forEach((x) => report.add(x));
  }
  return { lead, report };
}

/** Which channel a plan's window shows: a task's, or the leader's (LEAD). */
const picks = new Map<string, string>();
const pickSubs = new Set<() => void>();
export const LEAD = "lead";
export function openSwarm(panel: string, list: string, task = "") {
  const first = getWorkspace(panel)?.todo_lists?.find((l) => l.id === list)?.items[0]?.id;
  if (!first) return;
  if (task) picks.set(list, task);
  pickSubs.forEach((f) => f());
  // A sub-window is a task's (by its first task, so one per plan); the window names itself after the plan.
  send({ t: "task_chat_open", panel, list, task: first });
}

/** A swarm plan in Materials › 任務, as the chat's other plans (its card in the chat was clicked). */
export function openPlan(panel: string, list: string) {
  showTodoList(panel, list);
  openThreads(panel, { view: { kind: "list" }, filter: "todo", msg: null });
}

/** What a task's worker is doing right now: its latest tool, while it is at work. */
function liveOf(x: Task, ws: Workspace) {
  if (x.state !== "doing" || !busyOf(ws, x.worker)) return undefined;
  for (let i = ws.messages.length - 1; i >= 0; i--) {
    const m = ws.messages[i];
    if (m.from === x.worker && m.kind === "tool") return `${toolName(m.name)} ${m.summary}`.trim();
  }
  return undefined;
}

/** A swarm task's row in its plan, after its name: what its worker does now (or asks, or waits for), and whose it is. */
export function SwarmRow({ ws, plan, x }: { ws: Workspace; plan: Plan; x: Task }) {
  const now = useNow();
  const st = stateOf(x, plan, ws, now);
  const w = whoOf(x, ws);
  const live = st.dot === "doing" && !st.tone ? liveOf(x, ws) : undefined;
  const text = asking(x) && x.ask!.kind !== "stall" ? x.ask!.q : (live ?? st.text);
  // Its model, while its worker is here (one gone is known by its kind only).
  const on = ws.members.find((m) => m.id === (x.worker ?? x.done_by));
  const model = on ? modelLabel(on) : undefined;
  return (
    <>
      {/* Done needs no words: its mark says it, its card what came of it. */}
      {st.dot !== "done" && <span className={`task-sw${st.tone ? " " + st.tone : ""}${live ? " live" : ""}`} title={text}>{text}</span>}
      <span className="task-swho" title={w.name}><Mark k={w.k} size={14} />{model ?? w.name}</span>
    </>
  );
}

/** Above a swarm plan's tasks: its leader (a click opens what it said in the background), and why the plan is held. */
export function SwarmLead({ panel, ws, plan }: { panel: string; ws: Workspace; plan: Plan }) {
  const lead = ws.members.find((m) => m.id === plan.lead);
  const h = held(plan);
  if (!lead) return null;
  const busy = busyOf(ws, lead.id);
  return (
    <>
      <button className="task-swlead" onClick={() => openSwarm(panel, plan.id, LEAD)} title={t("swarm.leadChannel")}>
        <Mark k={lead.kind} size={16} />
        <b>@{lead.alias}</b>
        <span className={busy ? "live" : ""}>{busy ? t(busy.status === "waiting_permission" ? "status.waitingPermission" : `status.${busy.status}`) + "…" : t("swarm.leadDoes")}</span>
        <Icon name="expand" size={12} />
      </button>
      {h && <div className="task-swheld">{h.task ? `「${h.task}」` : ""}{h.why}</div>}
    </>
  );
}

function tally(plan: Plan, now: number) {
  const items = plan.items.filter((x) => !x.archived);
  const done = items.filter(through).length;
  const started = Math.min(...items.map((x) => claimedAt(x) ?? Infinity));
  const all = items.length > 0 && done === items.length;
  const ended = all ? Math.max(...items.map((x) => doneAt(x) ?? 0)) : now;
  const mins = Number.isFinite(started) ? Math.max(0, Math.round((ended - started) / 60_000)) : 0;
  const cost = items.reduce((s, x) => s + (x.spent?.cost_usd ?? 0), 0);
  return { items, done, all, mins, cost };
}
export function AskBox({ panel, ws, plan, x }: { panel: string; ws: Workspace; plan: Plan; x: Task }) {
  const perm = permOf(x, ws);
  if (asking(x))
    return (
      <div className="swc-ask">
        <div className="q">{x.ask!.q}</div>
        {x.ask!.why && <div className="d">{x.ask!.why}</div>}
        <div className="o">
          {x.ask!.options.map((o, i) => (
            <button key={i} className={i === (x.ask!.main ?? 0) ? "p" : ""} onClick={() => send({ t: "task_answer", panel, list: plan.id, id: x.id, choice: i })}>{o}</button>
          ))}
        </div>
      </div>
    );
  if (perm)
    return (
      <div className="swc-ask">
        <div className="q">{t("pm.st.allowTool", { tool: perm.tool })}</div>
        <div className="o row">
          <button className="p" onClick={() => send({ t: "ws_perm", request_id: perm.request_id, decision: "allow" })}>{t("pm.permAllow")}</button>
          <button onClick={() => send({ t: "ws_perm", request_id: perm.request_id, decision: "deny" })}>{t("pm.permDeny")}</button>
        </div>
      </div>
    );
  return null;
}

/** A plan in the chat, where it last moved: what it asks the human, or that it is done; nothing while it runs. */
export function SwarmNote({ panel, ws, plan }: { panel: string; ws: Workspace; plan: Plan }) {
  const now = useNow();
  const { items, done, mins, cost } = tally(plan, now);
  const asks = items.filter((x) => asking(x));
  const h = held(plan);
  if (!asks.length && !h) return null;
  return (
    <div className="swn">
      <div className="swn-h">
        <b>{t("swarm.decide", { name: plan.name })}</b>
        <span className="r">
          {done} / {items.length}
          {mins > 0 && <> · {t("swarm.mins", { m: mins })}</>}
          {cost > 0 && <> · ${cost.toFixed(2)}</>}
        </span>
      </div>
      {asks.map((x) => <AskBox key={x.id} panel={panel} ws={ws} plan={plan} x={x} />)}
      {h && !asks.length && <div className="swn-why">{h.task ? `「${h.task}」` : ""}{h.why}</div>}
      <div className="swn-f">
        <button onClick={() => openPlan(panel, plan.id)}>{t("swarm.open")}</button>
      </div>
    </div>
  );
}

/** A plan's card in the chat where it began: how far, who is on what now, what it cost; updated in
 * place, a click opens its window for the details. */
export function SwarmCard({ panel, ws, plan }: { panel: string; ws: Workspace; plan: Plan }) {
  const now = useNow();
  const { items, done, all, mins, cost } = tally(plan, now);
  const going = items.filter((x) => !through(x) && x.state !== "todo");
  const open = () => openPlan(panel, plan.id);
  return (
    <div className={`swk${all ? " done" : ""}`} role="button" tabIndex={0} onClick={open} onKeyDown={(e) => (e.key === "Enter" || e.key === " ") && (e.preventDefault(), open())}>
      <div className="swk-h">
        <span className="swk-tag">Swarm</span>
        <b>{all ? t("swarm.done", { name: plan.name }) : plan.name}</b>
        <span className="r">
          {done} / {items.length}
          {mins > 0 && <> · {t("swarm.mins", { m: mins })}</>}
          {cost > 0 && <> · ${cost.toFixed(2)}</>}
        </span>
        <QuoteButton panel={panel} p={{ ref: { kind: "todo", id: plan.id, title: plan.name } }} />
      </div>
      {!all && <div className="swk-bar"><i style={{ width: `${items.length ? (done / items.length) * 100 : 0}%` }} /></div>}
      {going.slice(0, 3).map((x) => {
        const st = stateOf(x, plan, ws, now);
        const w = whoOf(x, ws);
        return (
          <div key={x.id} className="swk-r">
            <span className={`swc-i i-${st.dot}`} />
            <span className="n">{x.text}</span>
            <span className={`s${st.tone ? " " + st.tone : ""}`}>{st.text}</span>
            <Mark k={w.k} size={13} />
          </div>
        );
      })}
      {going.length > 3 && <div className="swk-more">{t("swarm.moreGoing", { n: going.length - 3 })}</div>}
      <div className="swk-f">{t("swarm.openHint")}<Icon name="expand" size={12} /></div>
    </div>
  );
}

/** A plan's window: what was said on one of its tasks (picked from the plan, in Materials › 任務), or by its leader. */
function SwarmWindow({ panel, chat, list }: { panel: string; chat: string; list: string }) {
  const ws = useWorkspace(chat);
  const title = useSelect((s) => s.state?.panels[panel]?.title);
  const name = ws?.todo_lists?.find((x) => x.id === list)?.name;
  useEffect(() => {
    if (name && title !== undefined && title !== `Swarm · ${name}`) send({ t: "panel_rename", panel, name: `Swarm · ${name}` });
  }, [name, title, panel]);
  const now = useNow();
  const [pick, setPick] = useState(() => (picks.get(list) === LEAD ? "" : (picks.get(list) ?? "")));
  const [lead, setLead] = useState(() => picks.get(list) === LEAD);
  useEffect(() => {
    const f = () => {
      const p = picks.get(list);
      if (!p) return;
      picks.delete(list);
      if (p === LEAD) setLead(true);
      else (setPick(p), setLead(false));
    };
    f();
    pickSubs.add(f);
    return () => void pickSubs.delete(f);
  }, [list]);
  const plan = ws?.todo_lists?.find((x) => x.id === list);
  const turns = useMemo(() => swarmTurns(ws), [ws?.messages, ws?.todo_lists, ws?.leads]);
  // The leader's words on the turns the engine woke it for, among the plan's ⚙ lines (as lines, not the plan's note).
  const leadMsgs = useMemo(
    () =>
      ws
        ? ws.messages.flatMap((m): Msg[] =>
            m.kind === "run" ? (m.plan === list && m.text ? [{ id: m.id, ts: m.ts, seq: m.seq, streaming: false, from: "system", kind: "system", text: m.text }] : []) : turns.lead.get(m.id) === list ? [m] : [],
          )
        : [],
    [ws?.messages, turns, list],
  );
  const visible = useMemo(() => plan?.items.filter((y) => !y.archived) ?? [], [plan]);
  const preferred = !pick && ws ? (visible.find((y) => asking(y) || permOf(y, ws)) ?? visible.find((y) => y.state === "doing")) : undefined;
  const x = visible.find((y) => y.id === pick) ?? preferred ?? visible[0];
  // Pin the initial selection. A status update must never move someone out of a channel.
  useEffect(() => {
    if (x && x.id !== pick) setPick(x.id);
  }, [pick, x?.id]);
  const msgs = useMemo(() => (ws && x ? taskMsgs(x, ws, plan?.lead ?? undefined) : []), [ws?.messages, x, plan?.lead]);
  const channel = lead || !x ? leadMsgs : msgs;
  const changes = msgs.filter((m): m is Msg & { kind: "changes" } => m.kind === "changes" && !!m.changed.length);
  if (!ws || !plan) return <div className="ws"><div className="pmx-empty">{ws ? t("pm.noTask") : t("common.loading")}</div></div>;
  const { items, done, all, cost } = tally(plan, now);
  const showTask = !lead && !!x;

  const made = showTask ? artifactsFor(ws, x) : [];
  const hasDelivery = showTask && !!(x.result || x.files?.length || changes.length > 1 || made.length);
  return (
    <div className="ws sww">
      <div className="sww-top">
        <div className="sww-h">
          <b title={plan.name}>{plan.name}</b>
          <span>{all && <Icon name="check" size={13} />}{done} / {items.length} {t("pm.st.done")}</span>
          {cost > 0 && <span className="sww-cost">${cost.toFixed(2)}</span>}
        </div>
        {held(plan) && <div className="sww-why">{held(plan)!.task ? `「${held(plan)!.task}」` : ""}{held(plan)!.why}</div>}
      </div>
      <div className="sww-ch">
        {x && <button aria-pressed={showTask} title={x.text} onClick={() => { setLead(false); }}>{x.text}</button>}
        <button aria-pressed={!showTask} onClick={() => { setLead(true); }}>{t("swarm.leadChannel")}</button>
        <div className="sww-actions">
          {showTask && changes.length === 1 && <button title={t("swarm.diff")} aria-label={t("swarm.diff")} onClick={() => openDiff(chat, changes[0].changes)}><Icon name="compare" size={14}/><span>{t("swarm.diff")}</span></button>}
        </div>
      </div>
      <div className="sww-log" key={showTask ? x.id : "lead"}>
        {showTask && <AskBox panel={chat} ws={ws} plan={plan} x={x} />}
        {hasDelivery ? (
          <details className="sww-result">
            <summary><Icon name="expand" size={13} />{t("swarm.delivery")}</summary>
            {x.result && md(x.result)}
            <Made mats={made} x={x} />
            {changes.length > 1 && changes.map((m) => <button key={m.id} onClick={() => openDiff(chat, m.changes)}><Icon name="compare" size={14} />{m.changed.map((f) => f.path).join(", ")}</button>)}
          </details>
        ) : null}
        {channel.length ? <TaskTranscript panel={chat} ws={ws} messages={channel} /> : !busyOf(ws, showTask ? x.worker : plan.lead ?? undefined) && <div className="pmx-empty">{showTask ? t("pm.notStarted") : t("swarm.leadQuiet")}</div>}
        <Busy ws={ws} who={showTask ? x.worker : plan.lead ?? undefined} />
      </div>
    </div>
  );
}

const busyOf = (ws: Workspace, id?: string | null) => {
  const m = id ? ws.members.find((y) => y.id === id) : undefined;
  return m && m.status !== "idle" ? m : undefined;
};
/** As the chat shows it: who is at work in this channel right now. */
function Busy({ ws, who }: { ws: Workspace; who?: string }) {
  const m = busyOf(ws, who);
  if (!m) return null;
  return (
    <div className="sww-busy"><Mark k={m.kind} size={16} />@{m.alias} {t(m.status === "waiting_permission" ? "status.waitingPermission" : `status.${m.status}`)}…</div>
  );
}

/** What a task's workers made: the files it names and their pages (once a tab of Materials of its own). */
function artifactsFor(ws: Workspace, x: Task) {
  const by = new Set([x.worker, x.done_by, ...(x.log ?? []).filter((e) => e.what === "claim").map((e) => e.by)].filter(Boolean));
  return (ws.artifacts ?? []).filter((a) => !a.removed && by.has(a.by) && !(ws.todo_lists ?? []).some((l) => l.lead === a.by));
}

function Made({ mats, x }: { mats: ReturnType<typeof artifactsFor>; x: Task }) {
  if (!(x.files ?? []).length && !mats.length) return null;
  return (
    <div className="sww-res">
      <span>{t("swarm.made")}</span>
      <div className="sww-files">
        {(x.files ?? []).map((f) => <span key={f}><Icon name="file" size={12} />{f}</span>)}
        {mats.map((a) => <span key={a.id}><Icon name={a.kind === "doc" ? "doc" : "file"} size={12} />{a.title}</span>)}
      </div>
    </div>
  );
}

/** A sub-window of a chat: a swarm plan's window (or a task's, one left open from project mode). */
export function TaskChatView({ panel, chat, r }: { panel: string; chat: string; r: TaskRef }) {
  useEffect(() => {
    const attach = () => send({ t: "ws_attach", panel: chat });
    attach();
    const off = onReconnect(attach);
    return () => { off(); };
  }, [chat]);
  return <SwarmWindow panel={panel} chat={chat} list={r.list} />;
}
