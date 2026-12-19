// Project mode (crates/recursiond/src/agents/project.rs), drawn as the "Project mode 互動 mock"
// draws it: the project agent's chat has 對話 / 摘要; the summary is a board of every task card with
// tabs beside it (統計, Worker, 最近, 決定); a card opens its task's channel (read only) with the
// task card floating at the top right; a card or a Worker row opens the channel as a sub-window
// (a small tab in the agent's top bar) or beside it (a split). What only the human decides shows
// on the card, the Worker tab and the channel alike, answered from any of them. The frozen chats
// say so at the top and read only at the bottom.
import { useEffect, useState, useSyncExternalStore } from "react";
import { createPortal } from "react-dom";
import { send, useSelect, useSysMem } from "./client";
import { t } from "./i18n";
import { BrandMark, Icon } from "./icons";
import { leaves } from "./types";
import type { AgentKind, Member, Msg, Plan, Session, Task, Workspace } from "./types";
import { renderMarkdown } from "./WorkspaceView";
import { openSettingsWindow } from "./SettingsWindow";

// ── Where each agent chat is: 對話 or 摘要, the task open in it, its sub-windows and split. ──
type TaskRef = { list: string; task: string };
type View = { tab: "talk" | "summary"; sub: TaskRef | null; subwin: TaskRef[]; subAct: number | null; split: TaskRef | null };
const START: View = { tab: "summary", sub: null, subwin: [], subAct: null, split: null };
const views = new Map<string, View>();
const subs = new Set<() => void>();
let card = { open: false, pinned: false };
const ping = () => subs.forEach((f) => f());
function useStore<T>(get: () => T): T {
  return useSyncExternalStore((f) => (subs.add(f), () => subs.delete(f)), get);
}

export function useProjectView(panel: string): View {
  return useStore(() => views.get(panel) ?? START);
}
export function setProjectView(panel: string, patch: Partial<View>) {
  // Another task, unpinned: its card folds.
  if (patch.sub !== undefined && !card.pinned) card = { ...card, open: false };
  views.set(panel, { ...(views.get(panel) ?? START), ...patch });
  ping();
}
/** A task's channel, in the agent's chat (from the sidebar, a card, a Worker row). */
export function openChannel(panel: string, r: TaskRef) {
  setProjectView(panel, { tab: "summary", sub: r, subAct: null });
}
const useCard = () => useStore(() => card);
const setCard = (c: Partial<typeof card>) => ((card = { ...card, ...c }), ping());

// ── Chat or project mode: the switch beside the sidebar's toggle. ──
const MODE_KEY = "recursion.sidebarMode";
let mode: "chat" | "project" = (() => {
  try {
    return localStorage.getItem(MODE_KEY) === "chat" ? "chat" : "project";
  } catch {
    return "project";
  }
})();
export const useSidebarMode = () => useStore(() => mode);
export function switchSidebarMode() {
  mode = mode === "chat" ? "project" : "chat";
  try {
    localStorage.setItem(MODE_KEY, mode);
  } catch {}
  ping();
}

// ── Appointing and taking back: from the project's ⋯, Settings › 專案, and a frozen chat. ──
let dialog: { kind: "assign" | "revoke"; session: string; swap?: boolean } | null = null;
export const openAssign = (session: string, swap = false) => ((dialog = { kind: "assign", session, swap }), ping());
export const openRevoke = (session: string) => ((dialog = { kind: "revoke", session }), ping());
// What the dialogs read of other chats (the sidebar's roster, the agent chat's plans).
let rosterOf: (chat: string) => Member[] = () => [];
let openTasks: (s: Session) => number = () => 0;
export const setProjectLookups = (r: typeof rosterOf, o: typeof openTasks) => ((rosterOf = r), (openTasks = o));

/** The session a chat belongs to, and what it is in project mode. */
export function useProjectOf(panel: string): { session: Session | null; agentChat: boolean; frozen: boolean } {
  const session = useSelect((s) => s.state?.sessions.find((x) => !x.home && x.windows.some((w) => leaves(w.root).includes(panel))) ?? null);
  const agent = session?.agent;
  return { session, agentChat: !!agent && agent.chat === panel, frozen: !!agent && agent.chat !== panel };
}

// ── What a task is, for the board. ──
type Col = "todo" | "run" | "review" | "done";
type Who = AgentKind | "script" | "agent" | "engine";
const asking = (x: Task) => !!x.ask && !x.ask.answer;
function colOf(x: Task): Col {
  if (x.state === "done" || (x.state === "failed" && x.ignored)) return "done";
  if (x.state === "review" || (asking(x) && x.ask!.kind !== "stall")) return "review";
  if (x.state === "todo") return "todo";
  return "run";
}
const LONG_MS = 30 * 60_000;
const STALL_MS = 5 * 60_000;
const claimedAt = (x: Task) => [...(x.log ?? [])].reverse().find((e) => e.what === "claim")?.at;
const doneAt = (x: Task) => [...(x.log ?? [])].reverse().find((e) => e.what === "done")?.at;
/** Its worker's last sign of life: what it said, its status, its claim (working now: now). */
function lastSign(x: Task, ws: Workspace, now: number) {
  const m = ws.members.find((y) => y.id === x.worker);
  if (m && m.status !== "idle") return now;
  const said = ws.messages.filter((y) => y.from === x.worker).slice(-1)[0]?.ts ?? 0;
  return Math.max(claimedAt(x) ?? 0, m?.status_at ?? 0, said);
}
type WState = "wait" | "stall" | "long" | "ok";
function wstate(x: Task, ws: Workspace, now: number): WState {
  if (asking(x) || x.state === "waiting") return "wait";
  if (x.state === "doing" && now - lastSign(x, ws, now) >= STALL_MS) return "stall";
  if (now - (claimedAt(x) ?? now) >= LONG_MS) return "long";
  return "ok";
}
/** Who does it: the one on it, or who it is for (a new worker of a kind, the agent, a script). */
function whoOf(x: Task, ws: Workspace): Who {
  if (x.script) return "script";
  const id = x.worker ?? x.done_by;
  const m = id ? ws.members.find((y) => y.id === id) : undefined;
  if (m) return m.temp_task ? m.kind : "agent";
  const f = id ? ws.former?.[id] : undefined;
  if (f) return f.kind;
  const a = x.assign;
  if (a && typeof a === "object" && "member" in a) return "agent";
  if (a && typeof a === "object" && "agent" in a) return a.agent.startsWith("codex:") ? "codex" : "claude";
  return "claude";
}
const kindName = (k: Who) => (k === "script" ? t("pm.script") : k === "agent" ? t("pm.agent") : k === "codex" ? "Codex" : k === "engine" ? t("pm.engine") : "Claude");
const workerName = (k: Who) => (k === "script" || k === "agent" || k === "engine" ? kindName(k) : t("pm.worker", { kind: kindName(k) }));
function Mark({ k, size = 18 }: { k: Who; size?: number }) {
  if (k === "claude" || k === "agent" || k === "acp") return <BrandMark kind="claude" size={size} />;
  if (k === "codex") return <BrandMark kind="codex" size={size} />;
  return <span className="pmx-mark-sys" style={{ width: size, height: size }} />;
}
const allTasks = (ws: Workspace) => (ws.todo_lists ?? []).flatMap((l) => l.items.filter((x) => !x.archived).map((task) => ({ l, task })));
export const pendingAsks = (ws: Workspace | null) => (ws ? allTasks(ws).filter(({ task }) => asking(task)).length : 0);
function useNow(ms = 15_000) {
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    const id = window.setInterval(() => setNow(Date.now()), ms);
    return () => window.clearInterval(id);
  }, [ms]);
  return now;
}
const hhmm = (ms: number) => new Date(ms).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", hour12: false });
function dayOf(ms: number) {
  const d = new Date(ms);
  if (d.toDateString() === new Date().toDateString()) return t("pm.today");
  if (d.toDateString() === new Date(Date.now() - 86_400_000).toDateString()) return t("pm.yesterday");
  return `${d.getMonth() + 1}/${d.getDate()}`;
}
const md = (s: string) => <span className="pmx-md" dangerouslySetInnerHTML={{ __html: renderMarkdown(s, {}) }} />;
function find(ws: Workspace, r: TaskRef | null) {
  const l = r ? (ws.todo_lists ?? []).find((x) => x.id === r.list) : undefined;
  const task = l?.items.find((x) => x.id === r!.task);
  return l && task ? { l, task } : null;
}

// ── The agent chat's top bar: its name and project, 對話 / 摘要, the sub-window tabs, where a channel is, its card. ──
export function ProjectTop({ panel, ws, session }: { panel: string; ws: Workspace; session: Session }) {
  const v = useProjectView(panel);
  const c = useCard();
  const asks = pendingAsks(ws);
  const agent = ws.members.find((m) => m.id === session.agent?.member);
  const inSub = v.subAct != null && !!v.subwin[v.subAct];
  const open = v.tab === "summary" && !inSub ? find(ws, v.sub) : null;
  return (
    <div className="pmx-top">
      <span className={`t${inSub ? " back" : ""}`} onClick={() => inSub && setProjectView(panel, { subAct: null })}>{agent?.alias ?? t("pm.agent")}</span>
      <span className="s">{session.name}</span>
      <span className="pmx-seg">
        <button className={v.tab === "talk" && !inSub ? "on" : ""} onClick={() => setProjectView(panel, { tab: "talk", subAct: null })} title={t("pm.chat")} aria-label={t("pm.chat")}>
          <Icon name="chat" size={14} />
        </button>
        <button className={v.tab === "summary" && !inSub ? "on" : ""} onClick={() => setProjectView(panel, { tab: "summary", sub: null, subAct: null })} title={t("pm.summary")} aria-label={t("pm.summary")}>
          <Icon name="todoList" size={14} />
          {asks > 0 && <span className="pmx-sd a pos" />}
        </button>
      </span>
      {v.subwin.length > 0 && (
        <span className="pmx-subtabs">
          {v.subwin.map((r, i) => {
            const f = find(ws, r);
            if (!f) return null;
            return (
              <span key={r.task} className={`pmx-subtab${v.subAct === i ? " on" : ""}`} onClick={() => setProjectView(panel, { subAct: i })}>
                <Mark k={whoOf(f.task, ws)} size={14} />
                <span>{f.task.text}</span>
                <button onClick={(e) => (e.stopPropagation(), setProjectView(panel, { subwin: v.subwin.filter((_, k) => k !== i), subAct: null }))} aria-label={t("common.close")}>
                  <Icon name="close" size={11} />
                </button>
              </span>
            );
          })}
        </span>
      )}
      {open && (
        <span className="pmx-crumb">
          <span className="sep">/</span>
          <button onClick={() => setProjectView(panel, { sub: null })}>{t("pm.summary")}</button>
          <span className="sep">/</span>
          <span className="g">{open.l.name}</span>
          <span className="sep">/</span>
          <span className="tt"><Mark k={whoOf(open.task, ws)} size={16} />{open.task.text}</span>
        </span>
      )}
      <span className="r">
        {open && (
          <button className={`pmx-tcb${c.open ? " on" : ""}`} onClick={() => setCard({ open: !c.open })} title={t("pm.card")} aria-label={t("pm.card")}>
            <Icon name="taskCard" size={15} />
            {asking(open.task) && <span className="pmx-sd a pos" />}
          </button>
        )}
      </span>
    </div>
  );
}

/** What fills the agent chat besides the conversation: the summary, a channel, a sub-window. */
export function ProjectBody({ panel, ws, session }: { panel: string; ws: Workspace; session: Session }) {
  const v = useProjectView(panel);
  const inSub = v.subAct != null ? v.subwin[v.subAct] : null;
  if (inSub) return <div className="pmx-subview"><SubChannel panel={panel} ws={ws} r={inSub} /></div>;
  if (v.sub) return <ProjectChannel panel={panel} ws={ws} r={v.sub} />;
  return <div className="pmx-scroll"><Summary panel={panel} ws={ws} session={session} /></div>;
}

/** Beside the agent chat: a channel opened in a split. */
export function ProjectSplit({ panel, ws }: { panel: string; ws: Workspace }) {
  const v = useProjectView(panel);
  if (!v.split) return null;
  return <aside className="pmx-splitc"><SubChannel panel={panel} ws={ws} r={v.split} close={() => setProjectView(panel, { split: null })} /></aside>;
}

// ── The summary. ──
function Summary({ panel, ws, session }: { panel: string; ws: Workspace; session: Session }) {
  const now = useNow();
  const [gf, setGf] = useState("all");
  const goals = (ws.todo_lists ?? []).filter((l) => l.items.length > 0);
  const all = allTasks(ws);
  const shown = all.filter(({ l }) => gf === "all" || l.id === gf);
  const week = now - 7 * 86_400_000;
  const doneWeek = all.filter(({ task }) => task.state === "done" && (doneAt(task) ?? 0) >= week).length;
  const spentWeek = all.filter(({ task }) => (claimedAt(task) ?? task.created) >= week).reduce((s, { task }) => s + (task.spent?.cost_usd ?? 0), 0);
  const asks = pendingAsks(ws);
  const cols: [Col, string][] = [["todo", t("pm.col.todo")], ["run", t("pm.col.doing")], ["review", t("pm.col.review")], ["done", t("pm.col.done")]];
  const desc = (session.prompt ?? "").split("\n").find((x) => x.trim()) ?? "";
  return (
    <div className="pmx-kbw">
      <div className="pmx-kbh">
        <span className="pn2">{session.name}</span>
        <span className="ks">
          {t("pm.ks", { done: doneWeek, run: all.filter(({ task }) => colOf(task) === "run").length, spent: spentWeek.toFixed(2) })}
          {asks > 0 && <> · <span className="kwait"><span className="pmx-sd a" />{t("pm.n.asks", { n: asks })}</span></>}
        </span>
        {goals.length > 0 && (
          <span className="kf">
            {[["all", t("pm.allGoals")] as const, ...goals.map((l) => [l.id, l.name] as const)].map(([k, label]) => (
              <button key={k} className={gf === k ? "on" : ""} onClick={() => setGf(k)}>{label}</button>
            ))}
          </span>
        )}
      </div>
      {desc && <div className="pmx-kd">{desc}</div>}
      <div className="pmx-klay">
        <div className="pmx-kboard">
          {!goals.length && <div className="pmx-empty wide">{t("pm.noTasks")}</div>}
          {goals.length > 0 &&
            cols.map(([k, label]) => {
              const xs = shown.filter(({ task }) => colOf(task) === k);
              const list = k === "done" ? [...xs].sort((a, b) => (doneAt(b.task) ?? 0) - (doneAt(a.task) ?? 0)).slice(0, 12) : xs;
              return (
                <div key={k} className="pmx-kcol">
                  <div className="kch"><b>{label}</b><span>{xs.length}</span></div>
                  {list.map(({ l, task }) => <BoardCard key={task.id} panel={panel} ws={ws} l={l} task={task} col={k} now={now} />)}
                  {k === "done" && xs.length > list.length && <div className="kmore">{t("pm.more", { n: xs.length - list.length })}</div>}
                </div>
              );
            })}
        </div>
        <SideTabs panel={panel} ws={ws} session={session} now={now} />
      </div>
    </div>
  );
}

function OpenButtons({ panel, r }: { panel: string; r: TaskRef }) {
  const v = useProjectView(panel);
  return (
    <span className="pmx-kopen" onClick={(e) => e.stopPropagation()}>
      <button
        title={t("pm.openSub")}
        aria-label={t("pm.openSub")}
        onClick={() => {
          const i = v.subwin.findIndex((x) => x.task === r.task);
          setProjectView(panel, i >= 0 ? { subAct: i } : { subwin: [...v.subwin, r], subAct: v.subwin.length });
        }}
      >
        <Icon name="page" size={13} />
      </button>
      <button title={t("pm.openSplit")} aria-label={t("pm.openSplit")} onClick={() => setProjectView(panel, { split: r })}>
        <Icon name="splitRight" size={13} />
      </button>
    </span>
  );
}

function BoardCard({ panel, ws, l, task, col, now }: { panel: string; ws: Workspace; l: Plan; task: Task; col: Col; now: number }) {
  const k = whoOf(task, ws);
  const r = { list: l.id, task: task.id };
  let meta: React.ReactNode;
  let cls = "";
  if (col === "todo") meta = k === "script" ? <><Mark k="script" size={14} />{t("pm.script")} · {t("pm.waitPrev")}</> : <span>{t("pm.unclaimed")}</span>;
  else if (col === "run") {
    const s = k === "script" ? "ok" : wstate(task, ws, now);
    cls = s === "ok" ? "live" : s;
    const mins = Math.max(0, Math.round((now - (claimedAt(task) ?? now)) / 60_000));
    meta = (
      <>
        <Mark k={k} size={14} />
        {k === "script" ? t("pm.scriptRunning") : kindName(k)}
        {s !== "wait" && ` · ${mins} ${t("pm.min")}`}
        {s === "long" && <> · <span className="pmx-sd a" />{t("pm.st.longShort")}</>}
        {s === "wait" && <> · <span className="pmx-sd a" />{t("pm.st.decide")}</>}
        {s === "stall" && <> · <span className="pmx-sd r" />{t("pm.st.stalled")}</>}
      </>
    );
  } else if (col === "review") meta = asking(task) ? <><Mark k={k} size={14} />{kindName(k)} · <span className="pmx-sd a" />{t("pm.st.decide")}</> : <><Mark k={k} size={14} />{t("pm.handedIn")}</>;
  else meta = <><Mark k={k} size={14} />{k === "script" ? t("pm.passed") : `$${(task.spent?.cost_usd ?? 0).toFixed(2)}`}</>;
  return (
    <div className={`pmx-kc ${col} ${cls}${asking(task) ? " kyou" : ""}`} role="button" tabIndex={0} onClick={() => openChannel(panel, r)} onKeyDown={(e) => e.key === "Enter" && openChannel(panel, r)}>
      <OpenButtons panel={panel} r={r} />
      <div className="kg">{l.name}</div>
      <div className="kn">{task.text}{(task.ver ?? 0) > 1 && <span className="v"> v{task.ver}</span>}</div>
      <div className="km">{meta}</div>
      {asking(task) && <AskButtons panel={panel} l={l} task={task} compact />}
    </div>
  );
}

/** A question's choices: the main one filled. Picked anywhere, answered everywhere. */
function AskButtons({ panel, l, task, compact }: { panel: string; l: Plan; task: Task; compact?: boolean }) {
  const a = task.ask!;
  return (
    <div className={compact ? "pmx-ka" : "o"} onClick={(e) => e.stopPropagation()}>
      {a.options.map((o, i) => (
        <button key={i} className={i === (a.main ?? 0) ? "p" : ""} onClick={() => send({ t: "task_answer", panel, list: l.id, id: task.id, choice: i })}>{o}</button>
      ))}
    </div>
  );
}

type Tab = "stats" | "workers" | "recent" | "dec";
function SideTabs({ panel, ws, session, now }: { panel: string; ws: Workspace; session: Session; now: number }) {
  const [tab, setTab] = useState<Tab>("workers");
  const running = allTasks(ws).filter(({ task }) => colOf(task) === "run" && task.worker && whoOf(task, ws) !== "script");
  const off = running.filter(({ task }) => wstate(task, ws, now) !== "ok").length;
  const tabs: [Tab, string][] = [["stats", t("pm.tab.stats")], ["workers", t("pm.tab.workers")], ["recent", t("pm.tab.recent")], ["dec", t("pm.tab.decisions")]];
  return (
    <div className="pmx-kpn">
      <div className="ktabs">
        {tabs.map(([k, label]) => (
          <button key={k} className={tab === k ? "on" : ""} onClick={() => setTab(k)}>
            {label}{k === "workers" && off > 0 && <i> {off}</i>}
          </button>
        ))}
      </div>
      {tab === "stats" && <Stats ws={ws} now={now} />}
      {tab === "workers" && <Workers panel={panel} ws={ws} session={session} now={now} rows={running} />}
      {tab === "recent" && <Recent ws={ws} />}
      {tab === "dec" && <Decisions ws={ws} />}
    </div>
  );
}

function Workers({ panel, ws, session, now, rows }: { panel: string; ws: Workspace; session: Session; now: number; rows: { l: Plan; task: Task }[] }) {
  const mem = useSysMem();
  useEffect(() => {
    send({ t: "sys_mem" });
    const id = window.setInterval(() => send({ t: "sys_mem" }), 15_000);
    return () => window.clearInterval(id);
  }, []);
  const lim = session.limits?.workers ?? 5;
  const order: Record<WState, number> = { wait: 0, stall: 1, long: 2, ok: 3 };
  const sorted = rows.map((x) => ({ ...x, s: wstate(x.task, ws, now) })).sort((a, b) => order[a.s] - order[b.s]);
  const busy = rows.filter(({ task }) => task.state !== "waiting").length;
  return (
    <div>
      <div className="pmx-kcap">
        <div className="t">{t("pm.workersNow")}<span>{busy} / {lim}<button className="lnk" onClick={() => openSettingsWindow(panel, "project")}>{t("pm.adjust")}</button></span></div>
        <div className="kpb"><i style={{ width: `${Math.min(100, (busy / lim) * 100)}%` }} /></div>
        <div className="t">{t("pm.memory")}<span>{mem.pct == null ? "—" : `${mem.pct}%`}</span></div>
        <div className="kpb"><i style={{ width: `${mem.pct ?? 0}%` }} /></div>
      </div>
      {sorted.map(({ l, task, s }) => {
        const k = whoOf(task, ws);
        const mins = Math.max(0, Math.round((now - (claimedAt(task) ?? now)) / 60_000));
        const quiet = Math.round((now - lastSign(task, ws, now)) / 60_000);
        return (
          <div key={task.id} className="pmx-kw" role="button" tabIndex={0} onClick={() => openChannel(panel, { list: l.id, task: task.id })}>
            <OpenButtons panel={panel} r={{ list: l.id, task: task.id }} />
            <Mark k={k} size={22} />
            <div>
              <div className="n">{task.text}</div>
              <div className="s">{kindName(k)} · {mins} {t("pm.minutes")} · {quiet >= 5 ? t("pm.quietFor", { m: quiet }) : t("pm.signNow")}</div>
            </div>
            <span className={`kst ${s}`}>{t(`pm.ws.${s}`)}</span>
          </div>
        );
      })}
      {!sorted.length && <div className="pmx-empty">{t("pm.noWorkers")}</div>}
      <div className="krule">{t("pm.rule1")}<br />{t("pm.rule2")}<br />{t("pm.rule3")}<br />{t("pm.rule4")}</div>
    </div>
  );
}

type Range = "week" | "month" | "all";
function Stats({ ws, now }: { ws: Workspace; now: number }) {
  const [range, setRange] = useState<Range>("week");
  const span = range === "week" ? 7 : range === "month" ? 30 : Infinity;
  const done = allTasks(ws).filter(({ task }) => task.state === "done");
  const inSpan = (from: number, to: number) => done.filter(({ task }) => (doneAt(task) ?? 0) >= from && (doneAt(task) ?? 0) < to);
  const cur = span === Infinity ? done : inSpan(now - span * 86_400_000, now + 1);
  const prev = span === Infinity ? [] : inSpan(now - 2 * span * 86_400_000, now - span * 86_400_000);
  const spent = cur.reduce((s, { task }) => s + (task.spent?.cost_usd ?? 0), 0);
  const backs = cur.filter(({ task }) => (task.backs ?? 0) > 0).length;
  const mins = cur.map(({ task }) => ((doneAt(task) ?? 0) - (claimedAt(task) ?? doneAt(task) ?? 0)) / 60_000).filter((m) => m > 0);
  const avg = mins.length ? Math.round(mins.reduce((a, b) => a + b, 0) / mins.length) : 0;
  const delta = span === Infinity ? null : cur.length - prev.length;
  // A bar a day this week, a week this month, a month in all.
  const buckets: { label: string; from: number; to: number }[] = [];
  const day0 = new Date(now);
  day0.setHours(0, 0, 0, 0);
  const D = 86_400_000;
  if (range === "week") for (let i = 6; i >= 0; i--) { const f = day0.getTime() - i * D; buckets.push({ label: i === 0 ? t("pm.todayShort") : t(`pm.wd${new Date(f).getDay()}`), from: f, to: f + D }); }
  else if (range === "month") for (let i = 6; i >= 0; i--) { const to = day0.getTime() + D - i * 7 * D; buckets.push({ label: i === 0 ? t("pm.thisWeek") : `W${7 - i}`, from: to - 7 * D, to }); }
  else for (let i = 4; i >= 0; i--) { const d = new Date(day0.getFullYear(), day0.getMonth() - i, 1); buckets.push({ label: t("pm.monthN", { n: d.getMonth() + 1 }), from: d.getTime(), to: new Date(d.getFullYear(), d.getMonth() + 1, 1).getTime() }); }
  const counts = buckets.map((b) => inSpan(b.from, b.to).length);
  const mx = Math.max(1, ...counts);
  const by = new Map<string, { n: number; usd: number; k: Who }>();
  for (const { task } of cur) {
    const k = whoOf(task, ws);
    const e = by.get(kindName(k)) ?? { n: 0, usd: 0, k };
    by.set(kindName(k), { n: e.n + 1, usd: e.usd + (task.spent?.cost_usd ?? 0), k });
  }
  return (
    <div>
      <div className="pmx-kper">{(["week", "month", "all"] as Range[]).map((r) => <button key={r} className={range === r ? "on" : ""} onClick={() => setRange(r)}>{t(`pm.range.${r}`)}</button>)}</div>
      <div className="pmx-kkv">
        <div><div className="l">{t("pm.k.done")}</div><div className="v">{cur.length}{delta != null && <small>{delta >= 0 ? `+${delta}` : delta}</small>}</div></div>
        <div><div className="l">{t("pm.k.spent")}</div><div className="v">${spent.toFixed(2)}</div></div>
        <div><div className="l">{t("pm.k.backs")}</div><div className="v">{cur.length ? Math.round((backs / cur.length) * 100) : 0}%<small>{backs} / {cur.length}</small></div></div>
        <div><div className="l">{t("pm.k.avg")}</div><div className="v">{avg}<small>{t("pm.minutes")}</small></div></div>
      </div>
      <div className="klb">{t(range === "week" ? "pm.perDay" : range === "month" ? "pm.perWeek" : "pm.perMonth")}</div>
      <div className="pmx-kbars">{counts.map((n, i) => <i key={i} className={i === counts.length - 1 ? "t" : ""} style={{ height: `${Math.max(6, (n / mx) * 100)}%` }} title={`${buckets[i].label}: ${n}`} />)}</div>
      <div className="pmx-kdays">{buckets.map((b) => <span key={b.label}>{b.label}</span>)}</div>
      <div className="klb" style={{ marginTop: 22 }}>{t("pm.k.byWho")}</div>
      {[...by.entries()].map(([name, e]) => (
        <div key={name} className="pmx-krow"><Mark k={e.k} size={18} />{name}<span>{t("pm.nTasks", { n: e.n })} · ${e.usd.toFixed(2)}</span></div>
      ))}
      {!by.size && <div className="pmx-empty">{t("pm.nothingYet")}</div>}
    </div>
  );
}

function Recent({ ws }: { ws: Workspace }) {
  const items: { at: number; text: string; by: string }[] = [];
  for (const l of ws.todo_lists ?? []) {
    const first = l.items.flatMap((x) => (x.log ?? []).filter((e) => e.what === "claim")).sort((a, b) => a.at - b.at)[0];
    if (first) items.push({ at: first.at, text: t("pm.r.start", { goal: l.name }), by: t("pm.agent") });
    for (const task of l.items) {
      for (const c of task.channel ?? []) {
        if (c.kind === "pass") items.push({ at: c.at, text: t("pm.r.done", { task: task.text }), by: nameOf(task.done_by ?? "", ws) });
        else if (c.kind === "back") items.push({ at: c.at, text: t("pm.r.back", { task: task.text }), by: t("pm.agent") });
        else if (c.kind === "answer") items.push({ at: c.at, text: t("pm.r.dec", { q: task.ask?.q ?? task.text, pick: c.text }), by: t("pm.you") });
        else if (c.kind === "ran") items.push({ at: c.at, text: c.text, by: t("pm.engine") });
      }
      if (task.state === "done" && !(task.channel ?? []).some((c) => c.kind === "pass") && doneAt(task)) items.push({ at: doneAt(task)!, text: t("pm.r.done", { task: task.text }), by: nameOf(task.done_by ?? "", ws) });
    }
  }
  items.sort((a, b) => b.at - a.at);
  if (!items.length) return <div className="pmx-empty">{t("pm.nothingYet")}</div>;
  let last = "";
  return (
    <div>
      {items.slice(0, 40).map((x, i) => {
        const d = dayOf(x.at);
        const head = d !== last ? <div className="klb" style={{ margin: `${last ? 16 : 0}px 0 6px` }}>{d}</div> : null;
        last = d;
        return (
          <div key={i}>
            {head}
            <div className="pmx-krec"><span className="tm">{hhmm(x.at)}</span><div>{x.text}{x.by && <span>{x.by}</span>}</div></div>
          </div>
        );
      })}
    </div>
  );
}

function Decisions({ ws }: { ws: Workspace }) {
  const items = allTasks(ws).filter(({ task }) => task.ask?.answer).sort((a, b) => (b.task.ask!.answered ?? 0) - (a.task.ask!.answered ?? 0));
  if (!items.length) return <div className="pmx-empty">{t("pm.noDecisions")}</div>;
  return <div>{items.map(({ task }) => <div key={task.id} className="pmx-krow">{task.ask!.q} — {task.ask!.answer}<span>{dayOf(task.ask!.answered ?? task.ask!.at)}</span></div>)}</div>;
}

// ── A task's channel. ──
function nameOf(id: string, ws: Workspace) {
  if (id === "auto") return t("pm.engine");
  if (id === "you") return t("pm.you");
  const m = ws.members.find((x) => x.id === id);
  if (m) return m.temp_task ? t("pm.worker", { kind: kindName(m.kind) }) : t("pm.agent");
  const f = ws.former?.[id];
  return f ? t("pm.worker", { kind: kindName(f.kind) }) : "";
}
function markOf(id: string, ws: Workspace): Who {
  if (id === "auto" || id === "you") return "engine";
  const m = ws.members.find((x) => x.id === id);
  if (m) return m.temp_task ? m.kind : "agent";
  return ws.former?.[id]?.kind ?? "engine";
}

type Line = { at: number; by: string; kind: string; text: string };
function linesOf(task: Task, ws: Workspace, agent?: string): Line[] {
  // The card's events, and what its workers said (tagged with it or not); the answer shows in its question.
  const out: Line[] = (task.channel ?? []).filter((c) => !(c.kind === "answer" && task.ask)).map((c) => ({ ...c }));
  const mine = new Set((task.log ?? []).filter((e) => e.what === "claim" && e.by !== agent).map((e) => e.by));
  for (const m of ws.messages as Msg[]) {
    if (m.kind === "text" && m.text.trim() && (m.run?.task === task.id || (!m.run && mine.has(m.from)))) out.push({ at: m.ts, by: m.from, kind: "said", text: m.text });
  }
  return out.sort((a, b) => a.at - b.at);
}

function Lines({ panel, ws, l, task }: { panel: string; ws: Workspace; l: Plan; task: Task }) {
  const agent = useSelect((s) => s.state?.sessions.find((x) => x.agent?.chat === panel)?.agent?.member);
  const ls = linesOf(task, ws, agent);
  const askAt = ls.findIndex((x) => x.kind === "ask");
  return (
    <>
      {!ls.length && !task.ask && <div className="pmx-empty">{t("pm.notStarted")}</div>}
      {ls.map((x, i) => {
        if (x.kind === "ask") return task.ask && i === askAt ? <AskCard key={i} panel={panel} l={l} task={task} at={x.at} /> : null;
        const sys = x.by === "auto";
        const edit = x.kind === "edit";
        const label = x.kind === "said" ? "" : t(`pm.ck.${x.kind}`);
        return (
          <div key={i} className={`pmx-ag${edit ? " edit" : ""}`}>
            <Mark k={edit ? "engine" : markOf(x.by, ws)} size={26} />
            <div>
              <div className={`nm${sys ? " dim" : ""}`}>{edit ? t("pm.edited") : nameOf(x.by, ws)}<span>{hhmm(x.at)}</span></div>
              <div className={`tx${sys ? " dim" : ""}`}>{label && !sys && !edit ? <span className="pmx-kind">{label}</span> : null}{md(x.text)}</div>
            </div>
          </div>
        );
      })}
      {task.ask && askAt < 0 && <AskCard panel={panel} l={l} task={task} at={task.ask.at} />}
    </>
  );
}

function AskCard({ panel, l, task, at }: { panel: string; l: Plan; task: Task; at: number }) {
  const a = task.ask!;
  return (
    <div className="pmx-ag">
      <Mark k={a.by === "auto" ? "engine" : "agent"} size={26} />
      <div style={{ flex: 1, minWidth: 0 }}>
        <div className="nm">{a.by === "auto" ? t("pm.engine") : t("pm.agent")}<span>{hhmm(at)}</span></div>
        <div className={`pmx-chq${a.answer ? " done" : ""}`}>
          <div className="h"><span className="pmx-sd a" />{a.answer ? t("pm.decided") : t("pm.st.decide")}</div>
          <div className="q">{a.q}</div>
          {a.why && <div className="d">{a.why}</div>}
          {a.answer ? <div className="ans"><Icon name="check" size={14} />{t("pm.chose", { pick: a.answer })}</div> : <AskButtons panel={panel} l={l} task={task} />}
        </div>
      </div>
    </div>
  );
}

function ProjectChannel({ panel, ws, r }: { panel: string; ws: Workspace; r: TaskRef }) {
  const f = find(ws, r);
  const c = useCard();
  if (!f) return <div className="pmx-scroll"><div className="pmx-empty">{t("pm.noTask")}</div></div>;
  return (
    <div className="pmx-chwrap">
      <div className="pmx-scroll"><div className="pmx-col"><Lines panel={panel} ws={ws} l={f.l} task={f.task} /></div></div>
      {c.open && <FloatCard ws={ws} l={f.l} task={f.task} />}
      <div className="pmx-ro"><Icon name="lock" size={14} />{t("pm.roChannel")}</div>
    </div>
  );
}

function SubChannel({ panel, ws, r, close }: { panel: string; ws: Workspace; r: TaskRef; close?: () => void }) {
  const f = find(ws, r);
  if (!f) return <div className="pmx-empty">{t("pm.noTask")}</div>;
  return (
    <>
      <div className="pmx-schd">
        <Mark k={whoOf(f.task, ws)} size={18} />
        <b>{f.task.text}</b>
        <span className="f">{f.l.name}</span>
        <span className="st2"><CardState task={f.task} /></span>
        {close && <button onClick={close} aria-label={t("common.close")}><Icon name="close" size={13} /></button>}
      </div>
      <div className="pmx-scol"><Lines panel={panel} ws={ws} l={f.l} task={f.task} /></div>
      <div className="pmx-ro small"><Icon name="lock" size={14} />{t("pm.roOnly")}</div>
    </>
  );
}

function CardState({ task }: { task: Task }) {
  if (asking(task)) return <><span className="pmx-sd a" /> {t("pm.st.decide")}</>;
  const c = colOf(task);
  if (c === "run") return <><span className="pmx-dot" />{t("pm.col.doing")}</>;
  return <>{t(c === "review" ? "pm.col.review" : c === "done" ? "pm.col.done" : "pm.col.todo")}</>;
}

function FloatCard({ ws, l, task }: { ws: Workspace; l: Plan; task: Task }) {
  const c = useCard();
  const k = whoOf(task, ws);
  const old = task.result_ver != null && (task.ver ?? 0) > task.result_ver;
  const rows: [string, string][] = [
    [t("pm.c.goal"), task.goal || task.text],
    [t("pm.c.accept"), task.accept || "—"],
    [t("pm.c.forbid"), task.forbid || "—"],
    [t("pm.c.who"), k === "agent" || k === "script" ? workerName(k) : `${workerName(k)}${t("pm.newChat")}`],
    [t("pm.c.ver"), `v${task.ver || 1}`],
    [t("pm.c.spent"), task.spent ? `$${task.spent.cost_usd.toFixed(2)}` : "—"],
  ];
  const by = new Set([task.worker, task.done_by, ...(task.log ?? []).filter((e) => e.what === "claim").map((e) => e.by)].filter(Boolean));
  const mats = (ws.artifacts ?? []).filter((a) => !a.removed && by.has(a.by));
  return (
    <div className="pmx-tcf">
      <div className="hd">
        {t("pm.card")}
        <span className="r"><CardState task={task} /></span>
        <button className={`pinb${c.pinned ? " on" : ""}`} onClick={() => setCard({ pinned: !c.pinned })} title={t(c.pinned ? "pm.unpin" : "pm.pin")}><Icon name="pin" size={14} /></button>
        <button className="pinb" onClick={() => setCard({ open: false })} title={t("pm.fold")}><Icon name="close" size={13} /></button>
      </div>
      <div className="bd">
        <div className="g">{l.name}</div>
        {rows.map(([key, val]) => <div key={key}><span className="k">{key}</span><span className="vv">{val}</span></div>)}
        <div className="res">
          <span className="dim">{t("pm.c.result")}{old && <> · {t("pm.c.old")}</>}</span>
          <br />
          {task.result ? md(task.result) : t("pm.c.noResult")}
          {(task.files ?? []).map((f) => <div key={f} className="cmat"><Icon name="file" size={13} />{f}</div>)}
          {mats.map((a) => <div key={a.id} className="cmat"><Icon name={a.kind === "doc" ? "doc" : "file"} size={13} />{a.title}</div>)}
        </div>
      </div>
    </div>
  );
}

// ── Frozen chats: said at the top, read only at the bottom. ──
export function FrozenNotice({ session }: { session: Session }) {
  return (
    <div className="pmx-notice">
      <Icon name="lock" size={15} />
      {t("pm.frozenNotice")}
      <button onClick={() => openRevoke(session.id)}>{t("pm.set.clear")}</button>
    </div>
  );
}
export function FrozenRo() {
  return <div className="pmx-ro"><Icon name="lock" size={14} />{t("pm.roFrozen")}</div>;
}

// ── The dialogs. ──
export function ProjectDialogs() {
  const d = useStore(() => dialog);
  const state = useSelect((x) => x.state);
  const [pick, setPick] = useState<"existing" | "new">("existing");
  const [who, setWho] = useState(0);
  const [kind, setKind] = useState<AgentKind>("claude");
  const s = d && state ? state.sessions.find((y) => y.id === d.session) : undefined;
  if (!d || !s || !state) return null;
  const close = () => ((dialog = null), ping());
  const chats = s.windows.flatMap((w) => leaves(w.root)).filter((p) => state.panels[p]?.kind === "workspace");
  const others = chats.filter((c) => c !== s.agent?.chat).length;
  if (d.kind === "revoke") {
    return createPortal(
      <div className="pmx-scrim" onMouseDown={(e) => e.target === e.currentTarget && close()}>
        <div className="pmx-modal">
          <h3>{t("pm.revokeTitle")}</h3>
          <div className="s">{s.name}</div>
          <div className="eff">
            <div><Icon name="todoList" size={14} />{t("pm.eff.left", { n: openTasks(s) })}</div>
            <div><Icon name="busy" size={14} />{t("pm.eff.workersGo")}</div>
            <div><Icon name="lock" size={14} />{t("pm.eff.thaw", { n: others })}</div>
            <div><Icon name="chat" size={14} />{t("pm.eff.plain")}</div>
          </div>
          <div className="btns">
            <button className="pmx-btn" onClick={close}>{t("common.cancel")}</button>
            <button className="pmx-btn p" onClick={() => (close(), send({ t: "project_agent_clear", session: s.id }))}>{t("pm.set.clear")}</button>
          </div>
        </div>
      </div>,
      document.body,
    );
  }
  const used = usedMembers(chats);
  const mode2 = used.length ? pick : "new";
  return createPortal(
    <div className="pmx-scrim" onMouseDown={(e) => e.target === e.currentTarget && close()}>
      <div className="pmx-modal">
        <h3>{t(d.swap ? "pm.swapTitle" : "pm.assignTitle")}</h3>
        <div className="s">{s.name}　·　{t("pm.assignSub")}</div>
        <button className={`pmx-opt${mode2 === "existing" ? " on" : ""}`} onClick={() => setPick("existing")} disabled={!used.length}>
          <span className="radio" />
          <div style={{ flex: 1 }}>
            {t("pm.pickExisting")}
            <div className="d">{used.length ? t("pm.pickExistingHint") : t("pm.pickExistingNone")}</div>
            {mode2 === "existing" && (
              <select className="pmx-pick" value={who} onClick={(e) => e.stopPropagation()} onChange={(e) => setWho(Number(e.target.value))}>
                {used.map((m, i) => <option key={i} value={i}>{kindName(m.kind)} {m.model ?? ""}</option>)}
              </select>
            )}
          </div>
        </button>
        <button className={`pmx-opt${mode2 === "new" ? " on" : ""}`} onClick={() => setPick("new")}>
          <span className="radio" />
          <div style={{ flex: 1 }}>
            {t("pm.pickNew")}
            <div className="d">{t("pm.pickNewHint")}</div>
            {mode2 === "new" && (
              <select className="pmx-pick" value={kind} onClick={(e) => e.stopPropagation()} onChange={(e) => setKind(e.target.value as AgentKind)}>
                <option value="claude">Claude</option>
                <option value="codex">Codex</option>
              </select>
            )}
          </div>
        </button>
        <div className="eff">
          <div><Icon name="lock" size={14} />{t("pm.eff.freeze", { n: others })}</div>
          <div><Icon name="busy" size={14} />{t("pm.eff.stop")}</div>
          <div><Icon name="todoList" size={14} />{t("pm.eff.pause")}</div>
          <div><Icon name="check" size={14} />{t("pm.eff.undo")}</div>
        </div>
        <div className="btns">
          <button className="pmx-btn" onClick={close}>{t("common.cancel")}</button>
          <button
            className="pmx-btn p"
            onClick={() => {
              close();
              const m = mode2 === "existing" ? used[who] : undefined;
              if (d.swap) send({ t: "project_agent_clear", session: s.id });
              send({ t: "project_agent_set", session: s.id, kind: m?.kind ?? kind, model: m?.model ?? null, account: m?.account ?? null });
            }}
          >
            {t("pm.assign")}
          </button>
        </div>
      </div>
    </div>,
    document.body,
  );
}

/** Who the project's chats have had: a kind, model and account each, to appoint one like them. */
function usedMembers(chats: string[]): Member[] {
  const seen = new Set<string>();
  const out: Member[] = [];
  for (const c of chats)
    for (const m of rosterOf(c)) {
      const key = `${m.kind}:${m.model ?? ""}:${m.account ?? ""}`;
      if (m.temp_task || m.temp_run || m.kind === "acp" || seen.has(key)) continue;
      seen.add(key);
      out.push(m);
    }
  return out;
}
