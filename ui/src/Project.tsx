// Project mode (crates/recursiond/src/agents/project.rs): the project agent's chat switches between
// the conversation and its summary (a board of every task card, and tabs: stats, workers, recent,
// decisions); a card opens its task's channel, with the card floating at the top right. What only
// the human decides shows on the card, the Worker tab and the channel alike, answered from any.
import { useEffect, useMemo, useState, useSyncExternalStore } from "react";
import { send, useSelect } from "./client";
import { t } from "./i18n";
import { BrandMark, Icon } from "./icons";
import { leaves } from "./types";
import type { ChanMsg, Member, Msg, Plan, Session, Task, Workspace } from "./types";
import { renderMarkdown } from "./WorkspaceView";

export type ProjectView = { view: "chat" } | { view: "summary" } | { view: "channel"; list: string; task: string };

const views = new Map<string, ProjectView>();
const viewSubs = new Set<() => void>();
let pinned = false;
let cardOpen = false;
const CHAT: ProjectView = { view: "chat" };

export function setProjectView(panel: string, v: ProjectView) {
  views.set(panel, v);
  // Not pinned, the card folds when the task changes.
  if (!pinned) cardOpen = false;
  viewSubs.forEach((f) => f());
}

export function useProjectView(panel: string): ProjectView {
  return useSyncExternalStore(
    (f) => (viewSubs.add(f), () => viewSubs.delete(f)),
    () => views.get(panel) ?? CHAT,
  );
}

/** The task card: 0 shut, 1 open, 2 shut and pinned, 3 open and pinned. */
function useCard(): number {
  return useSyncExternalStore(
    (f) => (viewSubs.add(f), () => viewSubs.delete(f)),
    () => (cardOpen ? (pinned ? 3 : 1) : pinned ? 2 : 0),
  );
}

function setCard(open: boolean, pin = pinned) {
  cardOpen = open;
  pinned = pin;
  viewSubs.forEach((f) => f());
}

/** The session a chat belongs to, and what it is in project mode. */
export function useProjectOf(panel: string): { session: Session | null; agentChat: boolean; frozen: boolean } {
  const session = useSelect((s) => s.state?.sessions.find((x) => !x.home && x.windows.some((w) => leaves(w.root).includes(panel))) ?? null);
  const agent = session?.agent;
  return { session, agentChat: !!agent && agent.chat === panel, frozen: !!agent && agent.chat !== panel };
}

/** Where a card sits on the board. */
export type Col = "todo" | "doing" | "review" | "done";
const asking = (t: Task) => !!t.ask && !t.ask.answer;
export function colOf(task: Task): Col {
  if (task.state === "done") return "done";
  if (task.state === "review" || (task.state === "waiting" && asking(task) && task.ask!.kind !== "stall")) return "review";
  if (task.state === "todo") return "todo";
  return "doing";
}

const LONG_MS = 30 * 60_000;
const STALL_MS = 5 * 60_000;

/** When it was last handed out (its worker took it). */
const claimedAt = (task: Task) => [...(task.log ?? [])].reverse().find((e) => e.what === "claim")?.at;

/** A card's status: a dot's colour and its words, by what matters first. */
export function statusOf(task: Task, members: Member[], now: number): { dot: "ok" | "warn" | "err" | ""; label: string; rank: number } {
  if (asking(task)) return { dot: task.ask!.kind === "stall" ? "err" : "warn", label: t("pm.st.decide"), rank: 0 };
  if (task.state === "failed") return { dot: "err", label: t("pm.st.failed"), rank: 1 };
  if (task.state === "waiting") return { dot: "warn", label: task.wait || t("pm.st.waiting"), rank: 1 };
  if (task.state === "review") return { dot: "", label: t("pm.st.review"), rank: 4 };
  if (task.state === "done") return { dot: "", label: t("pm.st.done"), rank: 6 };
  if (task.state === "todo") return { dot: "", label: task.error ? t("pm.st.again") : t("pm.st.todo"), rank: 5 };
  const w = members.find((m) => m.id === task.worker);
  const since = claimedAt(task) ?? now;
  if (w && w.status === "idle" && now - Math.max(since, w.status_at ?? 0) > STALL_MS) return { dot: "err", label: t("pm.st.stalled"), rank: 2 };
  if (now - since > LONG_MS) return { dot: "warn", label: t("pm.st.long", { m: Math.round((now - since) / 60_000) }), rank: 3 };
  return { dot: "ok", label: t("pm.st.doing"), rank: 3 };
}

function useNow(ms = 30_000) {
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    const id = window.setInterval(() => setNow(Date.now()), ms);
    return () => window.clearInterval(id);
  }, [ms]);
  return now;
}

/** Who did or does it: the worker, or the agent (by kind and name), for a card. */
function whoOf(task: Task, ws: Workspace): { kind?: Member["kind"]; name: string } {
  const id = task.worker ?? task.done_by ?? (task.assign && typeof task.assign === "object" && "member" in task.assign ? (task.assign as { member: string }).member : undefined);
  const m = ws.members.find((x) => x.id === id);
  if (m) return { kind: m.kind, name: m.temp_task ? t("pm.worker", { kind: m.kind === "codex" ? "Codex" : "Claude" }) : m.alias };
  const f = id ? ws.former?.[id] : undefined;
  if (f) return { kind: f.kind, name: t("pm.worker", { kind: f.kind === "codex" ? "Codex" : "Claude" }) };
  return { name: "—" };
}

const allTasks = (ws: Workspace) => (ws.todo_lists ?? []).flatMap((l) => l.items.filter((x) => !x.archived).map((task) => ({ l, task })));

export function pendingAsks(ws: Workspace | null) {
  return ws ? allTasks(ws).filter(({ task }) => asking(task)).length : 0;
}

/** The chat's header in project mode: 對話 / 摘要 as two icons (a dot when something waits for the
 *  human), and in a channel where it is and the task card's button. */
export function ProjectHead({ panel, ws }: { panel: string; ws: Workspace }) {
  const v = useProjectView(panel);
  const asks = pendingAsks(ws);
  const at = v.view === "channel" ? (ws.todo_lists ?? []).find((l) => l.id === v.list) : undefined;
  const task = at?.items.find((x) => x.id === (v as { task: string }).task);
  return (
    <span className="pm-head">
      <span className="pm-seg">
        <button className={v.view === "chat" ? "on" : ""} onClick={() => setProjectView(panel, CHAT)} title={t("pm.chat")} aria-label={t("pm.chat")}>
          <Icon name="chat" size={15} />
        </button>
        <button className={v.view !== "chat" ? "on" : ""} onClick={() => setProjectView(panel, { view: "summary" })} title={t("pm.summary")} aria-label={t("pm.summary")}>
          <Icon name="summary" size={15} />
          {asks > 0 && <span className="pm-dot warn" />}
        </button>
      </span>
      {at && task && (
        <span className="pm-crumbs">
          <span className="sep">/</span>
          <button onClick={() => setProjectView(panel, { view: "summary" })}>{t("pm.summary")}</button>
          <span className="sep">/</span>
          <span className="dim">{at.name}</span>
          <span className="sep">/</span>
          <span>{task.text}</span>
        </span>
      )}
    </span>
  );
}

/** Right of the header in a channel: the task card's button (a dot while it waits for the human). */
export function TaskCardButton({ panel, ws }: { panel: string; ws: Workspace }) {
  const v = useProjectView(panel);
  const c = useCard();
  if (v.view !== "channel") return null;
  const task = (ws.todo_lists ?? []).find((l) => l.id === v.list)?.items.find((x) => x.id === v.task);
  const open = c === 1 || c === 3;
  return (
    <button className={`pm-cardbtn${open ? " on" : ""}`} onClick={() => setCard(!open)} title={t("pm.card")} aria-label={t("pm.card")}>
      <Icon name="taskCard" size={15} />
      {task && asking(task) && <span className="pm-dot warn" />}
    </button>
  );
}

/** The summary: the project at a glance, its board, and tabs beside it. */
export function ProjectSummary({ panel, ws, session }: { panel: string; ws: Workspace; session: Session }) {
  const now = useNow();
  const [goal, setGoal] = useState<string>("");
  const goals = (ws.todo_lists ?? []).filter((l) => l.items.length > 0);
  const tasks = allTasks(ws).filter(({ l }) => !goal || l.id === goal);
  const week = now - 7 * 86_400_000;
  const doneWeek = allTasks(ws).filter(({ task }) => task.state === "done" && (doneAt(task) ?? 0) >= week).length;
  const doing = allTasks(ws).filter(({ task }) => colOf(task) === "doing").length;
  const spent = allTasks(ws).reduce((s, { task }) => s + (task.spent?.cost_usd ?? 0), 0);
  const asks = pendingAsks(ws);
  const desc = (session.prompt ?? "").split("\n").find((x) => x.trim()) ?? "";
  const cols: { col: Col; label: string }[] = [
    { col: "todo", label: t("pm.col.todo") },
    { col: "doing", label: t("pm.col.doing") },
    { col: "review", label: t("pm.col.review") },
    { col: "done", label: t("pm.col.done") },
  ];
  return (
    <div className="pm-summary">
      <div className="pm-top">
        <div className="pm-title">{session.name}</div>
        <div className="pm-nums">
          <span><b>{doneWeek}</b> {t("pm.n.doneWeek")}</span>
          <span><b>{doing}</b> {t("pm.n.doing")}</span>
          <span><b>${spent.toFixed(2)}</b> {t("pm.n.spent")}</span>
          {asks > 0 && <span className="warn"><span className="pm-dot warn inline" /> {t("pm.n.asks", { n: asks })}</span>}
        </div>
        {desc && <div className="pm-desc">{desc}</div>}
        {goals.length > 1 && (
          <div className="pm-goals">
            <button className={!goal ? "on" : ""} onClick={() => setGoal("")}>{t("pm.allGoals")}</button>
            {goals.map((l) => (
              <button key={l.id} className={goal === l.id ? "on" : ""} onClick={() => setGoal(l.id)}>{l.name}</button>
            ))}
          </div>
        )}
      </div>
      <div className="pm-body">
        <div className="pm-board">
          {cols.map(({ col, label }) => {
            const here = tasks.filter(({ task }) => colOf(task) === col);
            const shown = col === "done" ? here.slice(-12).reverse() : here;
            return (
              <div key={col} className="pm-col">
                <div className="pm-col-head">{label} <span className="dim">{here.length}</span></div>
                {shown.map(({ l, task }) => <BoardCard key={task.id} panel={panel} ws={ws} l={l} task={task} now={now} />)}
                {here.length === 0 && <div className="pm-empty">—</div>}
              </div>
            );
          })}
        </div>
        <SideTabs panel={panel} ws={ws} session={session} now={now} />
      </div>
    </div>
  );
}

const doneAt = (task: Task) => [...(task.log ?? [])].reverse().find((e) => e.what === "done")?.at;

function BoardCard({ panel, ws, l, task, now }: { panel: string; ws: Workspace; l: Plan; task: Task; now: number }) {
  const st = statusOf(task, ws.members, now);
  const who = whoOf(task, ws);
  return (
    <div className="pm-card" role="button" tabIndex={0} onClick={() => setProjectView(panel, { view: "channel", list: l.id, task: task.id })} onKeyDown={(e) => e.key === "Enter" && setProjectView(panel, { view: "channel", list: l.id, task: task.id })}>
      <div className="pm-card-goal">{l.name}</div>
      <div className="pm-card-title">{task.text}{(task.ver ?? 0) > 1 && <span className="dim"> v{task.ver}</span>}</div>
      <div className="pm-card-foot">
        {who.kind && <BrandMark kind={who.kind} size={14} />}
        <span className="dim">{who.name}</span>
        <span className="pm-st">{st.dot && <span className={`pm-dot ${st.dot}`} />}{st.label}</span>
      </div>
      {asking(task) && <AskButtons panel={panel} l={l} task={task} small />}
    </div>
  );
}

/** A question's choices: the main one filled. Picked anywhere, it is answered everywhere. */
function AskButtons({ panel, l, task, small }: { panel: string; l: Plan; task: Task; small?: boolean }) {
  const a = task.ask!;
  return (
    <div className={`pm-ask-btns${small ? " small" : ""}`} onClick={(e) => e.stopPropagation()}>
      {a.options.map((o, i) => (
        <button key={i} className={i === (a.main ?? 0) ? "pri" : ""} onClick={() => send({ t: "task_answer", panel, list: l.id, id: task.id, choice: i })}>
          {o}
        </button>
      ))}
    </div>
  );
}

type Tab = "stats" | "workers" | "recent" | "decisions";

function SideTabs({ panel, ws, session, now }: { panel: string; ws: Workspace; session: Session; now: number }) {
  const [tab, setTab] = useState<Tab>("workers");
  const tabs: [Tab, string][] = [["stats", t("pm.tab.stats")], ["workers", t("pm.tab.workers")], ["recent", t("pm.tab.recent")], ["decisions", t("pm.tab.decisions")]];
  return (
    <div className="pm-side">
      <div className="pm-tabs">
        {tabs.map(([k, label]) => (
          <button key={k} className={tab === k ? "on" : ""} onClick={() => setTab(k)}>{label}</button>
        ))}
      </div>
      <div className="pm-tab-body">
        {tab === "stats" && <Stats ws={ws} now={now} />}
        {tab === "workers" && <Workers panel={panel} ws={ws} session={session} now={now} />}
        {tab === "recent" && <Recent panel={panel} ws={ws} />}
        {tab === "decisions" && <Decisions panel={panel} ws={ws} />}
      </div>
    </div>
  );
}

function Workers({ panel, ws, session, now }: { panel: string; ws: Workspace; session: Session; now: number }) {
  const rows = allTasks(ws)
    .filter(({ task }) => (task.state === "doing" || task.state === "review" || task.state === "waiting") && task.worker)
    .map(({ l, task }) => ({ l, task, st: statusOf(task, ws.members, now), who: whoOf(task, ws) }))
    .sort((a, b) => a.st.rank - b.st.rank);
  const running = ws.members.filter((m) => m.temp_task && allTasks(ws).some(({ task }) => task.worker === m.id && (task.state === "doing" || task.state === "review"))).length;
  const lim = session.limits?.workers ?? 5;
  return (
    <div>
      <div className="pm-meter">
        <div className="row"><span>{t("pm.workersNow")}</span><span><b>{running}</b> / {lim}</span></div>
        <div className="pm-bar"><i style={{ width: `${Math.min(100, (running / lim) * 100)}%` }} /></div>
      </div>
      {rows.length === 0 && <div className="pm-empty">{t("pm.noWorkers")}</div>}
      {rows.map(({ l, task, st, who }) => (
        <button key={task.id} className="pm-wrow" onClick={() => setProjectView(panel, { view: "channel", list: l.id, task: task.id })}>
          {who.kind && <BrandMark kind={who.kind} size={18} />}
          <span className="pm-wrow-main">
            <span>{task.text}</span>
            <span className="dim">{who.name} · {l.name}{claimedAt(task) ? ` · ${Math.max(1, Math.round((now - claimedAt(task)!) / 60_000))} ${t("pm.min")}` : ""}</span>
          </span>
          <span className="pm-st">{st.dot && <span className={`pm-dot ${st.dot}`} />}{st.label}</span>
        </button>
      ))}
    </div>
  );
}

type Range = "week" | "month" | "all";

function Stats({ ws, now }: { ws: Workspace; now: number }) {
  const [range, setRange] = useState<Range>("week");
  const from = range === "week" ? now - 7 * 86_400_000 : range === "month" ? now - 30 * 86_400_000 : 0;
  const done = allTasks(ws).filter(({ task }) => task.state === "done" && (doneAt(task) ?? task.created) >= from);
  const spent = done.reduce((s, { task }) => s + (task.spent?.cost_usd ?? 0), 0);
  const backs = done.filter(({ task }) => (task.backs ?? 0) > 0).length;
  const mins = done.map(({ task }) => ((doneAt(task) ?? 0) - (claimedAt(task) ?? doneAt(task) ?? 0)) / 60_000).filter((m) => m > 0);
  const avg = mins.length ? Math.round(mins.reduce((a, b) => a + b, 0) / mins.length) : 0;
  const days = Array.from({ length: 7 }, (_, i) => {
    const d0 = new Date(now - (6 - i) * 86_400_000);
    d0.setHours(0, 0, 0, 0);
    const d1 = d0.getTime() + 86_400_000;
    return { label: `${d0.getMonth() + 1}/${d0.getDate()}`, n: done.filter(({ task }) => (doneAt(task) ?? 0) >= d0.getTime() && (doneAt(task) ?? 0) < d1).length };
  });
  const max = Math.max(1, ...days.map((d) => d.n));
  const byWho = new Map<string, number>();
  for (const { task } of done) {
    const w = whoOf(task, ws).name;
    byWho.set(w, (byWho.get(w) ?? 0) + 1);
  }
  return (
    <div>
      <div className="pm-range">
        {(["week", "month", "all"] as Range[]).map((r) => (
          <button key={r} className={range === r ? "on" : ""} onClick={() => setRange(r)}>{t(`pm.range.${r}`)}</button>
        ))}
      </div>
      <div className="pm-kpis">
        <div><b>{done.length}</b><span>{t("pm.k.done")}</span></div>
        <div><b>${spent.toFixed(2)}</b><span>{t("pm.k.spent")}</span></div>
        <div><b>{done.length ? Math.round((backs / done.length) * 100) : 0}%</b><span>{t("pm.k.backs")}</span></div>
        <div><b>{avg}</b><span>{t("pm.k.avg")}</span></div>
      </div>
      <div className="lbl">{t("pm.k.perDay")}</div>
      <div className="pm-days">
        {days.map((d) => (
          <div key={d.label} title={`${d.label}: ${d.n}`}>
            <i style={{ height: `${(d.n / max) * 100}%` }} />
            <span>{d.label}</span>
          </div>
        ))}
      </div>
      <div className="lbl">{t("pm.k.byWho")}</div>
      {[...byWho.entries()].sort((a, b) => b[1] - a[1]).map(([w, n]) => (
        <div key={w} className="pm-who"><span>{w}</span><span className="dim">{n}</span></div>
      ))}
    </div>
  );
}

const KIND_ICON: Record<string, string> = { dispatch: "→", post: "·", question: "?", edit: "✎", result: "↑", pass: "✓", back: "↩", ask: "!", answer: "✓", restart: "↻", stall: "!", note: "·" };

function Recent({ panel, ws }: { panel: string; ws: Workspace }) {
  const items = allTasks(ws)
    .flatMap(({ l, task }) => (task.channel ?? []).map((c) => ({ l, task, c })))
    .sort((a, b) => b.c.at - a.c.at)
    .slice(0, 40);
  if (!items.length) return <div className="pm-empty">{t("pm.nothingYet")}</div>;
  return (
    <div>
      {items.map(({ l, task, c }, i) => (
        <button key={i} className="pm-recent" onClick={() => setProjectView(panel, { view: "channel", list: l.id, task: task.id })}>
          <span className="pm-recent-k">{KIND_ICON[c.kind] ?? "·"}</span>
          <span className="pm-wrow-main">
            <span>{chanWords(c, ws)}</span>
            <span className="dim">{task.text} · {clock(c.at)}</span>
          </span>
        </button>
      ))}
    </div>
  );
}

function Decisions({ panel, ws }: { panel: string; ws: Workspace }) {
  const items = allTasks(ws)
    .filter(({ task }) => task.ask?.answer)
    .sort((a, b) => (b.task.ask!.answered ?? 0) - (a.task.ask!.answered ?? 0));
  if (!items.length) return <div className="pm-empty">{t("pm.noDecisions")}</div>;
  return (
    <div>
      {items.map(({ l, task }) => (
        <button key={task.id} className="pm-recent" onClick={() => setProjectView(panel, { view: "channel", list: l.id, task: task.id })}>
          <span className="pm-recent-k">✓</span>
          <span className="pm-wrow-main">
            <span>{task.ask!.q} — {t("pm.chose", { pick: task.ask!.answer! })}</span>
            <span className="dim">{task.text} · {clock(task.ask!.answered ?? task.ask!.at)}</span>
          </span>
        </button>
      ))}
    </div>
  );
}

const clock = (ms: number) => {
  const d = new Date(ms);
  const today = new Date().toDateString() === d.toDateString();
  return today ? d.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" }) : `${d.getMonth() + 1}/${d.getDate()} ${d.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })}`;
};

function nameOf(id: string, ws: Workspace) {
  if (id === "auto") return t("pm.engine");
  if (id === "you") return t("pm.you");
  const m = ws.members.find((x) => x.id === id);
  if (m) return m.temp_task ? `${m.alias} · ${t("pm.worker", { kind: m.kind === "codex" ? "Codex" : "Claude" })}` : m.alias;
  return ws.former?.[id]?.alias ?? id;
}

function chanWords(c: ChanMsg, ws: Workspace) {
  const who = nameOf(c.by, ws);
  const k = t(`pm.ck.${c.kind}`);
  return `${who} ${k === `pm.ck.${c.kind}` ? "" : k}${c.text ? `：${c.text.split("\n")[0].slice(0, 120)}` : ""}`;
}

/** A task's channel: what happened on it and what its workers said, in order; you read it, the
 *  card floats at the top right. */
export function ProjectChannel({ panel, ws, list, task: id }: { panel: string; ws: Workspace; list: string; task: string }) {
  const l = (ws.todo_lists ?? []).find((x) => x.id === list);
  const task = l?.items.find((x) => x.id === id);
  const c = useCard();
  const entries = useMemo(() => {
    if (!task) return [];
    const said: { at: number; by: string; kind: string; text: string; msg?: Msg }[] = (task.channel ?? []).map((x) => ({ ...x }));
    // What its workers said, tagged with the task or not: whoever was handed it (the agent aside).
    const agent = Object.values(ws.members).find((m) => !m.temp_task && !m.temp_run)?.id;
    const mine = new Set((task.log ?? []).filter((e) => e.what === "claim" && e.by !== agent).map((e) => e.by));
    for (const m of ws.messages) {
      if (m.kind === "text" && m.text.trim() && (m.run?.task === task.id || (!m.run && mine.has(m.from)))) said.push({ at: m.ts, by: m.from, kind: "said", text: m.text, msg: m });
    }
    return said.sort((a, b) => a.at - b.at);
  }, [task, ws.messages]);
  if (!l || !task) return <div className="pm-empty">{t("pm.noTask")}</div>;
  const open = c === 1 || c === 3;
  return (
    <div className="pm-channel">
      <div className="pm-chan-head">
        <b>{task.text}</b>
        {task.goal && <span className="dim">{task.goal.split("\n")[0]}</span>}
      </div>
      <div className="pm-chan-log">
        {entries.map((e, i) => (
          <div key={i} className={`pm-chan-msg k-${e.kind}`}>
            <div className="pm-chan-who">
              {e.by === "auto" ? <span className="pm-engine" /> : e.by === "you" ? <span className="pm-you">{t("pm.you").slice(0, 1)}</span> : <WhoMark id={e.by} ws={ws} />}
              <span className="name">{nameOf(e.by, ws)}</span>
              <span className="dim">{clock(e.at)}</span>
              {e.kind !== "said" && t(`pm.ck.${e.kind}`) !== `pm.ck.${e.kind}` && <span className="pm-chan-kind">{t(`pm.ck.${e.kind}`)}</span>}
            </div>
            <div className="md" dangerouslySetInnerHTML={{ __html: renderMarkdown(e.text, {}) }} />
          </div>
        ))}
        {task.ask && (
          <div className="pm-askcard">
            <div className="q">{task.ask.q}</div>
            {task.ask.why && <div className="dim">{task.ask.why}</div>}
            {task.ask.answer ? <div className="ok">✓ {t("pm.chose", { pick: task.ask.answer })}</div> : <AskButtons panel={panel} l={l} task={task} />}
          </div>
        )}
        <div className="pm-readonly">{t("pm.readOnly")}</div>
      </div>
      {open && <TaskCard l={l} task={task} ws={ws} pinned={c === 3} />}
    </div>
  );
}

function WhoMark({ id, ws }: { id: string; ws: Workspace }) {
  const m = ws.members.find((x) => x.id === id);
  const kind = m?.kind ?? ws.former?.[id]?.kind;
  return kind ? <BrandMark kind={kind} size={20} /> : <span className="pm-you">?</span>;
}

/** The task card, floating under the header at the right: what it is, who, which version, the cost,
 *  and what came of it. Pinned, it stays open as you go from task to task. */
function TaskCard({ l, task, ws, pinned: pin }: { l: Plan; task: Task; ws: Workspace; pinned: boolean }) {
  const now = Date.now();
  const st = statusOf(task, ws.members, now);
  const who = whoOf(task, ws);
  const old = task.result_ver != null && (task.ver ?? 0) > task.result_ver;
  const rows: [string, string][] = [
    [t("pm.c.goal"), task.goal ?? ""],
    [t("pm.c.accept"), task.accept ?? ""],
    [t("pm.c.forbid"), task.forbid ?? ""],
    [t("pm.c.touches"), (task.touches ?? []).join(", ") || t("pm.c.wholeProject")],
    [t("pm.c.who"), who.name],
    [t("pm.c.ver"), task.ver ? `v${task.ver}` : "—"],
    [t("pm.c.spent"), task.spent ? `$${task.spent.cost_usd.toFixed(2)}` : "—"],
  ];
  return (
    <div className="pm-taskcard">
      <div className="pm-tc-head">
        <b>{t("pm.card")}</b>
        <span className="pm-st">{st.dot && <span className={`pm-dot ${st.dot}`} />}{st.label}</span>
        <button className={`pm-tc-pin${pin ? " on" : ""}`} onClick={() => setCard(true, !pin)} title={t("pm.pin")} aria-label={t("pm.pin")}>
          <Icon name="pin" size={13} />
        </button>
        <button onClick={() => setCard(false, false)} aria-label={t("common.close")}>
          <Icon name="close" size={13} />
        </button>
      </div>
      <div className="pm-tc-goal dim">{l.name}</div>
      <div className="pm-tc-rows">
        {rows.filter(([, v]) => v).map(([k, v]) => (
          <div key={k} className="pm-tc-row"><span className="k">{k}</span><span className="v">{v}</span></div>
        ))}
      </div>
      <div className="pm-tc-result">
        <div className="k">{t("pm.c.result")}{old && <span className="warn"> · {t("pm.c.old")}</span>}</div>
        {task.result ? <div className="md" dangerouslySetInnerHTML={{ __html: renderMarkdown(task.result, {}) }} /> : <div className="dim">{t("pm.c.noResult")}</div>}
        {(task.files ?? []).length > 0 && (
          <ul className="pm-tc-files">
            {task.files!.map((f) => <li key={f}><Icon name="file" size={12} /> {f}</li>)}
          </ul>
        )}
      </div>
    </div>
  );
}

/** In a frozen chat, in place of the composer. */
export function FrozenBar({ session }: { session: Session }) {
  return (
    <div className="pm-frozen">
      <Icon name="lock" size={14} />
      <span>{t("pm.frozen")}</span>
      {session.agent && (
        <button onClick={() => send({ t: "panel_focus", panel: session.agent!.chat })}>{t("pm.toAgent")}</button>
      )}
    </div>
  );
}
