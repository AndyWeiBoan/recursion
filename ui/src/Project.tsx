// Project mode (crates/recursiond/src/agents/project.rs), drawn as the "780px 置中與等尺寸卡片" mock
// draws it: the project agent's chat has 對話 / 摘要; the summary is centred like the chat, with tabs
// (看板, Worker, 統計, 舊聊天); a card or a Worker row opens its task as the whole page — its channel
// (read only) and its card. What only the human decides shows on the card, the Worker tab and the
// channel alike, answered from any of them. The frozen chats say so at the top and read only at the bottom.
import { useEffect, useMemo, useState, useSyncExternalStore } from "react";
import { createPortal } from "react-dom";
import { getSnapshot, send, useSelect, useSysMem, useWorkspace } from "./client";
import { t } from "./i18n";
import { BrandMark, Icon } from "./icons";
import { leaves } from "./types";
import type { AgentKind, Member, Msg, Plan, Session, Task, Workspace } from "./types";
import { renderMarkdown, TaskTranscript } from "./WorkspaceView";
import { openSettingsWindow } from "./SettingsWindow";

// ── Where each agent chat is: 對話 or 摘要, the task open in it, its sub-windows and split. ──
type TaskRef = { list: string; task: string };
type STab = "board" | "workers" | "stats" | "old";
type View = { tab: "talk" | "summary"; stab: STab; open: TaskRef | null };
const START: View = { tab: "summary", stab: "board", open: null };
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
  views.set(panel, { ...(views.get(panel) ?? START), ...patch });
  ping();
}
/** A task opens as the whole summary page of its agent chat. */
export function openChannel(panel: string, r: TaskRef) {
  setProjectView(panel, { tab: "summary", open: r });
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
let dialog: { kind: "revoke"; session: string } | null = null;
// Appointing happens in Settings › 專案, in the same rows as adding an agent: opened there, the form
// folded out (`swap`: another in place of the one there is).
let appointReq: { session: string; swap: boolean } | null = null;
export const useAppointReq = () => useStore(() => appointReq);
export const appointTaken = () => ((appointReq = null), ping());
export function openAssign(session: string, swap = false) {
  const st = getSnapshot().state;
  const s = st?.sessions.find((x) => x.id === session);
  const chat = s?.agent?.chat ?? (s && st ? s.windows.flatMap((w) => leaves(w.root)).find((p) => st.panels[p]?.kind === "workspace" && !st.panels[p]?.task) : undefined);
  appointReq = { session, swap };
  ping();
  if (chat) openSettingsWindow(chat, "project");
}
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
const claimedBy = (x: Task) => [...(x.log ?? [])].reverse().find((e) => e.what === "claim")?.by;
const doneAt = (x: Task) => [...(x.log ?? [])].reverse().find((e) => e.what === "done")?.at;
/** Its worker's last sign of life: what it said, its status, its claim (working now: now). */
function lastSign(x: Task, ws: Workspace, now: number) {
  const m = ws.members.find((y) => y.id === x.worker);
  if (m && m.status !== "idle") return now;
  const said = ws.messages.filter((y) => y.from === x.worker).slice(-1)[0]?.ts ?? 0;
  return Math.max(claimedAt(x) ?? 0, m?.status_at ?? 0, said);
}
type WState = "perm" | "wait" | "stall" | "long" | "ok";
/** What the task's worker waits for the human to allow (a tool it asked for), if anything. */
function permOf(x: Task, ws: Workspace): (Msg & { kind: "permission" }) | undefined {
  if (!x.worker) return undefined;
  const ps = ws.messages.filter((m): m is Msg & { kind: "permission" } => m.kind === "permission" && m.state === "pending" && m.from === x.worker);
  return ps[ps.length - 1];
}

function wstate(x: Task, ws: Workspace, now: number): WState {
  if (asking(x)) return x.ask!.kind === "stall" ? "stall" : "wait";
  if (permOf(x, ws)) return "perm";
  if (x.state === "waiting") return "wait";
  if (x.state === "doing" && now - lastSign(x, ws, now) >= STALL_MS) return "stall";
  if (now - (claimedAt(x) ?? now) >= LONG_MS) return "long";
  return "ok";
}
/** What a task waits for, in words, with its dot: one wording for its card, its Worker row and its
 * chat's title (rev 11 §4). `dot`: g green, a amber, r red, n grey; none for a plain column. */
function stateOf(x: Task, l: Plan, ws: Workspace, now: number): { dot?: "g" | "a" | "r" | "n"; text: string; paused?: boolean } {
  const mins = Math.max(0, Math.round((now - (claimedAt(x) ?? now)) / 60_000));
  const c = colOf(x);
  if (c === "done") return { text: t("pm.col.done") };
  if (l.auto?.paused && x.state !== "review" && !asking(x)) return { dot: "n", text: t("pm.st.paused"), paused: true };
  if (asking(x)) return x.ask!.kind === "stall" ? { dot: "r", text: x.wait ? `${t("pm.st.stalled")}：${x.wait}` : t("pm.st.stalled") } : { dot: "a", text: x.wait && x.wait !== t("pm.st.decide") ? x.wait : t("pm.st.decide") };
  if (c === "review") return { dot: "a", text: x.result_ver != null && (x.ver ?? 0) > x.result_ver ? t("pm.st.reviewOld") : t("pm.col.review") };
  const perm = permOf(x, ws);
  if (perm) return { dot: "a", text: t("pm.st.allowTool", { tool: perm.tool }) };
  if (x.state === "waiting") return { dot: "a", text: x.wait ? `${t("pm.st.decide")}：${x.wait}` : t("pm.st.decide") };
  if (c === "todo") return { dot: "n", text: x.queue || t("pm.waitPrev") };
  if (x.script) return { dot: "g", text: t("pm.scriptRunning") };
  const w = wstate(x, ws, now);
  if (w === "stall") return { dot: "r", text: t("pm.st.stalled") };
  if (w === "long") return { dot: "a", text: t("pm.st.long", { m: mins }) };
  return { dot: "g", text: t("pm.st.okMin", { m: mins }) };
}
function StateText({ s }: { s: ReturnType<typeof stateOf> }) {
  return <>{s.dot && <span className={`pmx-sd ${s.dot}`} />}{s.text}</>;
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

// ── The agent chat's head, centred like the chat: the project, 對話 / 摘要, this week's spending, what waits for the human. ──
const weekSpent = (ws: Workspace, now: number) => allTasks(ws).filter(({ task }) => (claimedAt(task) ?? task.created) >= now - 7 * 86_400_000).reduce((s, { task }) => s + (task.spent?.cost_usd ?? 0), 0);
export function ProjectTop({ panel, ws, session }: { panel: string; ws: Workspace; session: Session }) {
  const v = useProjectView(panel);
  const now = useNow();
  const asks = pendingAsks(ws);
  return (
    <div className="pmx-head">
      <div className="in">
        <span className="pn2">{session.name}</span>
        <span className="pmx-seg">
          <button className={v.tab === "talk" ? "on" : ""} onClick={() => setProjectView(panel, { tab: "talk" })} title={t("pm.chat")} aria-label={t("pm.chat")}>
            <Icon name="chat" size={15} />
          </button>
          <button className={v.tab === "summary" ? "on" : ""} onClick={() => setProjectView(panel, { tab: "summary" })} title={t("pm.summary")} aria-label={t("pm.summary")}>
            <Icon name="todoList" size={15} />
          </button>
        </span>
        <span className="ks">{t("pm.weekSpent", { usd: weekSpent(ws, now).toFixed(2) })}</span>
        {asks > 0 && <button className="kwait" onClick={() => setProjectView(panel, { tab: "summary", stab: "board", open: null })}><span className="pmx-sd a" />{t("pm.n.asks", { n: asks })}</button>}
      </div>
    </div>
  );
}

/** What fills the agent chat besides the conversation: the summary. */
export function ProjectBody({ panel, ws, session }: { panel: string; ws: Workspace; session: Session }) {
  return <div className="pmx-scroll"><Summary panel={panel} ws={ws} session={session} /></div>;
}

/** A task's chat: a sub-window of the agent chat, what was said on the task (by its workers, the
 *  agent, Recursion) in order, read only; its card floats out of the button at the right. */
export function TaskChatView({ chat, r }: { chat: string; r: TaskRef }) {
  const ws = useWorkspace(chat);
  const now = useNow();
  const c = useCard();
  useEffect(() => send({ t: "ws_attach", panel: chat }), [chat]);
  const agent = useSelect((s) => s.state?.sessions.find((x) => x.agent?.chat === chat)?.agent?.member);
  const f = ws ? find(ws, r) : null;
  const msgs = useMemo(() => (ws && f ? taskMsgs(f.task, ws, agent) : []), [ws?.messages, f?.task, agent]);
  if (!ws || !f) return <div className="ws pm-ws"><div className="pmx-empty">{ws ? t("pm.noTask") : ""}</div></div>;
  return (
    <div className="ws pm-ws pmx-taskchat">
      <div className="pmx-top">
        <Mark k={whoOf(f.task, ws)} size={18} />
        <span className="t">{f.task.text}</span>
        <span className="s">{f.l.name}</span>
        <span className="st2"><StateText s={stateOf(f.task, f.l, ws, now)} /></span>
        <span className="r">
          <button className={`pmx-tcb${c.open ? " on" : ""}`} onClick={() => setCard({ open: !c.open })} title={t("pm.card")} aria-label={t("pm.card")}>
            <Icon name="taskCard" size={15} />
            {asking(f.task) && <span className="pmx-sd a pos" />}
          </button>
        </span>
      </div>
      <div className="pmx-chwrap">
        <div className="ws-main">
          {msgs.length ? <TaskTranscript panel={chat} ws={ws} messages={msgs} /> : !asking(f.task) && <div className="pmx-empty">{t("pm.notStarted")}</div>}
        </div>
        {asking(f.task) && <div className="pmx-col"><AskCard panel={chat} l={f.l} task={f.task} at={f.task.ask!.at} /></div>}
        {c.open && <FloatCard ws={ws} l={f.l} task={f.task} />}
        <div className="pmx-ro"><Icon name="lock" size={14} />{t("pm.roChannel")}</div>
      </div>
    </div>
  );
}

// ── The summary: centred like the chat, its tabs (看板 / Worker / 統計 / 舊聊天), a card opened as the whole page. ──
function Summary({ panel, ws, session }: { panel: string; ws: Workspace; session: Session }) {
  const v = useProjectView(panel);
  const now = useNow();
  const [gf, setGf] = useState("all");
  const goals = (ws.todo_lists ?? []).filter((l) => l.items.length > 0);
  const all = allTasks(ws);
  const shown = all.filter(({ l }) => gf === "all" || l.id === gf);
  const running = all.filter(({ task }) => colOf(task) === "run" && task.worker && whoOf(task, ws) !== "script");
  // The project's chats from before the agent: read only, here instead of the sidebar.
  const old = useSelect((s) => {
    const chat = (id: string) => s.state?.panels[id]?.kind === "workspace" && !s.state?.panels[id]?.task;
    return session.windows.flatMap((w) => leaves(w.root)).filter((id) => id !== session.agent?.chat && chat(id)).join("\n");
  });
  const olds = old ? old.split("\n") : [];
  const lanes = boardLanes(shown, ws, now);
  const order = lanes.flatMap((x) => x.list);
  const f = v.open ? find(ws, v.open) : null;
  const tabs: [STab, string, number?][] = [["board", t("pm.tab.board")], ["workers", t("pm.tab.workers"), running.length], ["stats", t("pm.tab.stats")]];
  if (olds.length) tabs.push(["old", t("pm.tab.old"), olds.length]);
  return (
    <div className={`pmx-kbw${f ? " page" : ""}`}>
      {f ? (
        <TaskPage panel={panel} ws={ws} f={f} order={order} now={now} />
      ) : (
        <>
          <div className="pmx-ktabs">
            {tabs.map(([k, label, n]) => (
              <button key={k} className={v.stab === k ? "on" : ""} onClick={() => setProjectView(panel, { stab: k })}>
                <Icon name={k === "board" ? "todoList" : k === "workers" ? "agents" : k === "stats" ? "usage" : "recent"} size={14} />
                {label}
                {!!n && <i>{n}</i>}
              </button>
            ))}
          </div>
          {v.stab === "board" && (
            <div className="pmx-kboard">
              {!goals.length && <div className="pmx-empty wide">{t("pm.noTasks")}</div>}
              {goals.length > 0 &&
                lanes.map(({ k, label, list, more }) => (
                  <div key={k} className="pmx-kcol">
                    <div className="kch"><span className={`kci kci-${k}`} /><b>{label}</b><span className="kcn">{list.length + more}</span>{k === "done" && goals.length > 1 && <GoalPick goals={goals} gf={gf} setGf={setGf} />}</div>
                    {list.map(({ l, task }) => <BoardCard key={task.id} panel={panel} ws={ws} l={l} task={task} col={k} now={now} />)}
                    {more > 0 && <div className="kmore">{t("pm.more", { n: more })}</div>}
                  </div>
                ))}
            </div>
          )}
          {v.stab === "workers" && <Workers panel={panel} ws={ws} session={session} now={now} rows={running} />}
          {v.stab === "stats" && <Stats ws={ws} now={now} />}
          {v.stab === "old" && <OldChats chats={olds} />}
        </>
      )}
    </div>
  );
}

/** The board's three lanes: 待辦, 進行中 (what waits for the human first, 待驗收 among them), 完成 (the latest 12). */
function boardLanes(shown: { l: Plan; task: Task }[], ws: Workspace, now: number) {
  const rank = (x: Task) => (asking(x) || permOf(x, ws) ? 0 : colOf(x) === "review" ? 1 : wstate(x, ws, now) === "stall" ? 2 : 3);
  const todo = shown.filter(({ task }) => colOf(task) === "todo");
  const run = shown.filter(({ task }) => colOf(task) === "run" || colOf(task) === "review").sort((a, b) => rank(a.task) - rank(b.task));
  const done = shown.filter(({ task }) => colOf(task) === "done").sort((a, b) => (doneAt(b.task) ?? 0) - (doneAt(a.task) ?? 0));
  return [
    { k: "todo" as const, label: t("pm.col.todo"), list: todo, more: 0 },
    { k: "run" as const, label: t("pm.col.doing"), list: run, more: 0 },
    { k: "done" as const, label: t("pm.col.done"), list: done.slice(0, 12), more: Math.max(0, done.length - 12) },
  ];
}

/** 目標：全部 ▾ — which goal's cards the board shows (no menu with one goal). */
function GoalPick({ goals, gf, setGf }: { goals: Plan[]; gf: string; setGf: (k: string) => void }) {
  const [open, setOpen] = useState(false);
  useEffect(() => {
    if (!open) return;
    const close = () => setOpen(false);
    window.addEventListener("pointerdown", close);
    return () => window.removeEventListener("pointerdown", close);
  }, [open]);
  const cur = goals.find((l) => l.id === gf);
  return (
    <span className="kf">
      <button className="kfd" onClick={() => setOpen(!open)}><span className="tx">{t("pm.goalPick", { goal: cur ? cur.name : t("pm.allShort") })}</span><Icon name="expand" size={13} /></button>
      {open && (
        <div className="menu sess-menu" onPointerDown={(e) => e.stopPropagation()}>
          {[["all", t("pm.allShort")] as const, ...goals.map((l) => [l.id, l.name] as const)].map(([k, label]) => (
            <button key={k} className={gf === k ? "on" : ""} onClick={() => (setGf(k), setOpen(false))}>{label}</button>
          ))}
        </div>
      )}
    </span>
  );
}

const minsOf = (x: Task, now: number) => Math.max(0, Math.round(((x.state === "done" ? doneAt(x) ?? now : now) - (claimedAt(x) ?? now)) / 60_000));
const firstLine = (s?: string) => (s ?? "").split("\n").map((x) => x.replace(/^[#>*\-\s]+/, "").trim()).find(Boolean) ?? "";

/** A card, all the same size: its goal and number, what it is, a line on where it is, what only the
 *  human decides (answered here too), who is on it and its state. */
function BoardCard({ panel, ws, l, task, col, now }: { panel: string; ws: Workspace; l: Plan; task: Task; col: "todo" | "run" | "done"; now: number }) {
  const k = whoOf(task, ws);
  const perm = permOf(task, ws);
  const st = stateOf(task, l, ws, now);
  const open = () => openChannel(panel, { list: l.id, task: task.id });
  const sub = asking(task) ? task.ask!.q : perm ? t("pm.permQ", { tool: perm.tool }) : colOf(task) === "review" ? firstLine(task.result) : col === "todo" && task.queue && task.queue !== st.text ? task.queue : "";
  const acts = asking(task) || perm || st.paused;
  const who = col === "todo" && !task.worker ? <>{t("pm.unassigned")}</> : <><Mark k={k} size={14} />{k === "script" ? t("pm.script") : kindName(k)}{col !== "todo" && minsOf(task, now) > 0 && ` · ${minsOf(task, now)} ${t("pm.minutes")}`}</>;
  const state = col === "done" ? <><span className="pmx-sd g" />{t("pm.col.done")} · {dayOf(doneAt(task) ?? now) === t("pm.today") ? hhmm(doneAt(task) ?? now) : dayOf(doneAt(task) ?? now)}</> : <StateText s={st} />;
  return (
    <div className={`pmx-kc k-${col}${asking(task) || perm || colOf(task) === "review" ? " kyou" : ""}${st.dot === "r" ? " kred" : ""}${acts ? " acts" : ""}`} role="button" tabIndex={0} onClick={open} onKeyDown={(e) => e.key === "Enter" && e.target === e.currentTarget && open()}>
      <div className="kg"><span>{l.name}</span><span>#{task.num}</span></div>
      <div className="kn">{task.text}{(task.ver ?? 0) > 1 && <span className="v"> v{task.ver}</span>}</div>
      {sub && <div className="kp">{sub}</div>}
      {acts && (
        <div className="kact" onClick={(e) => e.stopPropagation()}>
          {asking(task) && task.ask!.options.map((o, i) => <button key={i} className={i === (task.ask!.main ?? 0) ? "p" : ""} onClick={() => send({ t: "task_answer", panel, list: l.id, id: task.id, choice: i })}>{o}</button>)}
          {!asking(task) && perm && (
            <>
              <button className="p" onClick={() => send({ t: "ws_perm", request_id: perm.request_id, decision: "allow" })}>{t("pm.permAllow")}</button>
              <button onClick={() => send({ t: "ws_perm", request_id: perm.request_id, decision: "deny" })}>{t("pm.permDeny")}</button>
            </>
          )}
          {!asking(task) && !perm && st.paused && <button className="p" onClick={() => send({ t: "plan_auto", panel, list: l.id, on: true })}>{t("pm.resume")}</button>}
        </div>
      )}
      <div className="km"><span className="kw">{who}</span><span className="kst">{state}</span></div>
    </div>
  );
}

/** A question's choices: the main one filled. Picked anywhere, answered everywhere. */
function AskButtons({ panel, l, task }: { panel: string; l: Plan; task: Task }) {
  const a = task.ask!;
  return (
    <div className="o" onClick={(e) => e.stopPropagation()}>
      {a.options.map((o, i) => (
        <button key={i} className={i === (a.main ?? 0) ? "p" : ""} onClick={() => send({ t: "task_answer", panel, list: l.id, id: task.id, choice: i })}>{o}</button>
      ))}
    </div>
  );
}

/** A card opened: the whole page is its task — what was said on it (read only) at the left, its card at
 *  the right; ‹ 看板 or Esc goes back, ↑ ↓ (K J) to the card before or after on the board. */
function TaskPage({ panel, ws, f, order, now }: { panel: string; ws: Workspace; f: { l: Plan; task: Task }; order: { l: Plan; task: Task }[]; now: number }) {
  const agent = useSelect((s) => s.state?.sessions.find((x) => x.agent?.chat === panel)?.agent?.member);
  const msgs = useMemo(() => taskMsgs(f.task, ws, agent), [ws.messages, f.task, agent]);
  const at = order.findIndex((x) => x.task.id === f.task.id);
  const close = () => setProjectView(panel, { open: null });
  const go = (d: number) => {
    const x = order[at + d];
    if (x) setProjectView(panel, { open: { list: x.l.id, task: x.task.id } });
  };
  useEffect(() => {
    const on = (e: KeyboardEvent) => {
      const el = e.target as HTMLElement | null;
      if (e.metaKey || e.ctrlKey || e.altKey || (el && (el.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(el.tagName)))) return;
      if (e.key === "Escape") close();
      else if (e.key === "ArrowUp" || e.key === "k") go(-1);
      else if (e.key === "ArrowDown" || e.key === "j") go(1);
      else return;
      e.preventDefault();
    };
    window.addEventListener("keydown", on);
    return () => window.removeEventListener("keydown", on);
  });
  const k = whoOf(f.task, ws);
  const owner = f.task.worker ?? f.task.done_by ?? claimedBy(f.task);
  const m = ws.members.find((y) => y.id === owner);
  const gone = owner ? ws.former?.[owner] : undefined;
  const alias = m ? `@${m.alias}` : gone ? `@${gone.alias}` : owner ? nameOf(owner, ws) || t("pm.unassigned") : t("pm.unassigned");
  const sp = f.task.spent;
  const ran = claimedAt(f.task) ? `${minsOf(f.task, now)} ${t("pm.minutes")}` : "—";
  const old = f.task.result_ver != null && (f.task.ver ?? 0) > f.task.result_ver;
  const by = new Set([f.task.worker, f.task.done_by, ...(f.task.log ?? []).filter((e) => e.what === "claim").map((e) => e.by)].filter(Boolean));
  const mats = (ws.artifacts ?? []).filter((a) => !a.removed && by.has(a.by));
  return (
    <div className="pmx-tp">
      <div className="pmx-crumb">
        <button className="bk" onClick={close}><Icon name="prev" size={14} />{t("pm.tab.board")}</button>
        <span className="sl">/</span>
        <span>#{f.task.num}</span>
        <span className="nav">
          <small>{t("pm.escBack")}</small>
          <button onClick={() => go(-1)} disabled={at <= 0} title="K"><Icon name="up" size={14} /></button>
          <small>{at + 1} / {order.length}</small>
          <button onClick={() => go(1)} disabled={at < 0 || at >= order.length - 1} title="J"><Icon name="down" size={14} /></button>
          <button onClick={close} title={t("pm.fold")}><Icon name="close" size={14} /></button>
        </span>
      </div>
      <div className="pmx-tph">
        <h1>{f.task.text}{(f.task.ver ?? 0) > 1 && <span className="v"> v{f.task.ver}</span>}<span className="st"><StateText s={stateOf(f.task, f.l, ws, now)} /></span></h1>
        <div className="s">{f.l.name}<span>·</span>{alias}</div>
      </div>
      <div className="pmx-tpg">
        <div className="pmx-tpc">
          <div className="hd"><Icon name="chat" size={14} />{t("pm.channel")}<span><Icon name="lock" size={13} />{t("pm.ro")}</span></div>
          <div className="ws-main">
            {msgs.length ? <TaskTranscript panel={panel} ws={ws} messages={msgs} /> : !asking(f.task) && <div className="pmx-empty">{t("pm.notStarted")}</div>}
            {asking(f.task) && <AskCard panel={panel} l={f.l} task={f.task} at={f.task.ask!.at} />}
          </div>
        </div>
        <div className="pmx-tpr">
          <div className="hd"><Icon name="taskCard" size={15} />{t("pm.card")}<span className="v">v{f.task.ver || 1}</span></div>
          <section>
            <div className="l">{t("pm.c.body")}</div><div className="p">{f.task.goal ? md(f.task.goal) : f.task.text}</div>
            {f.task.accept && <><div className="l">{t("pm.c.acceptL")}</div><div className="p">{f.task.accept}</div></>}
            {f.task.forbid && <><div className="l">{t("pm.c.forbidL")}</div><div className="p">{f.task.forbid}</div></>}
          </section>
          {(f.task.result || (f.task.files ?? []).length > 0 || mats.length > 0) && (
            <section>
              <div className="l">{t("pm.c.result")}{old && <> · {t("pm.c.old")}</>}</div>
              {f.task.result && <div className="p">{md(f.task.result)}</div>}
              {(f.task.files ?? []).map((x) => <div key={x} className="cmat"><Icon name="file" size={13} />{x}</div>)}
              {mats.map((a) => <div key={a.id} className="cmat"><Icon name={a.kind === "doc" ? "doc" : "file"} size={13} />{a.title}</div>)}
            </section>
          )}
          <div className="kv"><span>{t("pm.c.owner")}</span><b>{alias}</b></div>
          <div className="kv"><span>{t("pm.c.model")}</span><b>{m?.model || (k === "script" || k === "engine" ? "—" : kindName(gone?.kind ?? k))}</b></div>
          <div className="kv"><span>{t("pm.c.ran")}</span><b>{ran}</b></div>
          <div className="kv"><span>{t("pm.c.spent")}</span><b>{sp ? `$${sp.cost_usd.toFixed(2)}` : "—"}</b></div>
          <div className="kv"><span>{t("pm.c.ver")}</span><b>v{f.task.ver || 1}</b></div>
        </div>
      </div>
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
  const order: Record<WState, number> = { perm: 0, wait: 0, stall: 1, long: 2, ok: 3 };
  const sorted = rows.map((x) => ({ ...x, s: wstate(x.task, ws, now) })).sort((a, b) => order[a.s] - order[b.s]);
  const busy = rows.filter(({ task }) => task.state !== "waiting").length;
  return (
    <div className="pmx-kwk">
      <div className="pmx-kcap">
        <div>
          <div className="t">{t("pm.workersNow")}<span>{busy} / {lim}<button className="lnk" onClick={() => openSettingsWindow(panel, "project")}>{t("pm.adjust")}</button></span></div>
          <div className="kpb"><i style={{ width: `${Math.min(100, (busy / lim) * 100)}%` }} /></div>
        </div>
        <div>
          <div className="t">{t("pm.memory")}<span>{mem.pct == null ? "—" : `${mem.pct}%`}</span></div>
          <div className="kpb"><i style={{ width: `${mem.pct ?? 0}%` }} /></div>
        </div>
      </div>
      {sorted.map(({ l, task }) => {
        const k = whoOf(task, ws);
        const m = ws.members.find((y) => y.id === task.worker);
        return (
          <div key={task.id} className="pmx-kw" role="button" tabIndex={0} onClick={() => openChannel(panel, { list: l.id, task: task.id })}>
            <div className="n"><Mark k={k} size={16} />{task.text}</div>
            <span className="kst"><StateText s={stateOf(task, l, ws, now)} /></span>
            <div className="s">{m ? `@${m.alias}` : kindName(k)}<i>·</i>{m?.model || kindName(k)}<i>·</i>{minsOf(task, now)} {t("pm.minutes")}</div>
          </div>
        );
      })}
      {!sorted.length && <div className="pmx-empty">{t("pm.noWorkers")}</div>}
      <div className="krule">{t("pm.rules").split("\n").map((x, i) => <div key={i}>{x}</div>)}</div>
    </div>
  );
}

type Range = "week" | "month" | "all";
/** The numbers of the project: how much got done and what it cost over a week, a month or all; a bar
 *  a day (a week, a month); each goal's progress; who did what; where the money went; the tokens. */
function Stats({ ws, now }: { ws: Workspace; now: number }) {
  const [range, setRange] = useState<Range>("week");
  const span = range === "week" ? 7 : range === "month" ? 30 : Infinity;
  const D = 86_400_000;
  const all = allTasks(ws);
  const done = all.filter(({ task }) => task.state === "done");
  const inSpan = (from: number, to: number) => done.filter(({ task }) => (doneAt(task) ?? 0) >= from && (doneAt(task) ?? 0) < to);
  const cur = span === Infinity ? done : inSpan(now - span * D, now + 1);
  const prev = span === Infinity ? [] : inSpan(now - 2 * span * D, now - span * D);
  // What was spent in the span: on every task worked on in it, done or not.
  const worked = all.filter(({ task }) => task.spent && (span === Infinity || (claimedAt(task) ?? task.created) >= now - span * D || (doneAt(task) ?? 0) >= now - span * D));
  const spent = worked.reduce((s, { task }) => s + (task.spent?.cost_usd ?? 0), 0);
  const backs = cur.filter(({ task }) => (task.backs ?? 0) > 0 || (task.ver ?? 1) > 1).length;
  const mins = cur.map(({ task }) => minsOf(task, now)).filter((m) => m > 0);
  const avg = mins.length ? Math.round(mins.reduce((a, b) => a + b, 0) / mins.length) : 0;
  const delta = span === Infinity ? null : cur.length - prev.length;
  // A bar a day this week, a week this month, a month in all.
  const buckets: { label: string; from: number; to: number }[] = [];
  const day0 = new Date(now);
  day0.setHours(0, 0, 0, 0);
  if (range === "week") for (let i = 6; i >= 0; i--) { const f = day0.getTime() - i * D; buckets.push({ label: i === 0 ? t("pm.todayShort") : t(`pm.wd${new Date(f).getDay()}`), from: f, to: f + D }); }
  else if (range === "month") for (let i = 3; i >= 0; i--) { const to = day0.getTime() + D - i * 7 * D; buckets.push({ label: i === 0 ? t("pm.thisWeek") : `W${4 - i}`, from: to - 7 * D, to }); }
  else for (let i = 5; i >= 0; i--) { const d = new Date(day0.getFullYear(), day0.getMonth() - i, 1); buckets.push({ label: t("pm.monthN", { n: d.getMonth() + 1 }), from: d.getTime(), to: new Date(d.getFullYear(), d.getMonth() + 1, 1).getTime() }); }
  const counts = buckets.map((b) => inSpan(b.from, b.to).length);
  const mx = Math.max(1, ...counts);
  const by = new Map<string, { n: number; usd: number; k: Who }>();
  for (const { task } of cur) {
    const k = whoOf(task, ws);
    const e = by.get(kindName(k)) ?? { n: 0, usd: 0, k };
    by.set(kindName(k), { n: e.n + 1, usd: e.usd + (task.spent?.cost_usd ?? 0), k });
  }
  const whoMax = Math.max(1, ...[...by.values()].map((e) => e.n));
  const goals = (ws.todo_lists ?? []).filter((l) => l.items.some((x) => !x.archived)).map((l) => {
    const xs = l.items.filter((x) => !x.archived);
    return { l, n: xs.length, done: xs.filter((x) => colOf(x) === "done").length, run: xs.filter((x) => colOf(x) === "run" || colOf(x) === "review").length, usd: xs.reduce((s, x) => s + (x.spent?.cost_usd ?? 0), 0) };
  });
  const top = [...worked].sort((a, b) => (b.task.spent?.cost_usd ?? 0) - (a.task.spent?.cost_usd ?? 0)).slice(0, 5);
  const tok = worked.reduce((s, { task }) => ({ i: s.i + (task.spent?.input ?? 0), c: s.c + (task.spent?.cached ?? 0), o: s.o + (task.spent?.output ?? 0) }), { i: 0, c: 0, o: 0 });
  const kTok = (n: number) => (n >= 1e6 ? `${(n / 1e6).toFixed(1)}M` : n >= 1e3 ? `${Math.round(n / 1e3)}k` : `${n}`);
  return (
    <div className="pmx-kst">
      <div className="pmx-kper">{(["week", "month", "all"] as Range[]).map((r) => <button key={r} className={range === r ? "on" : ""} onClick={() => setRange(r)}>{t(`pm.range.${r}`)}</button>)}</div>
      <div className="pmx-kkv">
        <div><div className="l">{t("pm.k.done")}</div><div className="v">{cur.length}{delta != null && delta !== 0 && <small>{delta > 0 ? `+${delta}` : delta}</small>}</div></div>
        <div><div className="l">{t("pm.k.spent")}</div><div className="v">${spent.toFixed(2)}</div></div>
        <div><div className="l">{t("pm.k.avg")}</div><div className="v">{avg}<small>{t("pm.minutes")}</small></div></div>
        <div><div className="l">{t("pm.k.backs")}</div><div className="v">{cur.length ? Math.round((backs / cur.length) * 100) : 0}%<small>{backs} / {cur.length}</small></div></div>
      </div>
      <div className="klb">{t(range === "week" ? "pm.perDay" : range === "month" ? "pm.perWeek" : "pm.perMonth")}</div>
      <div className="pmx-kbars">
        {counts.map((n, i) => (
          <div key={i} title={`${buckets[i].label}：${t("pm.nTasks", { n })}`}>
            <em>{n || ""}</em>
            <i className={i === counts.length - 1 ? "t" : ""} style={{ height: `${n ? Math.max(4, (n / mx) * 100) : 0}%` }} />
          </div>
        ))}
      </div>
      <div className="pmx-kdays">{buckets.map((b) => <span key={b.label}>{b.label}</span>)}</div>
      <div className="pmx-k2">
        <div>
          <div className="klb">{t("pm.k.goals")}</div>
          {goals.map((g) => (
            <div key={g.l.id} className="pmx-kgo">
              <div className="r"><span className="nm">{g.l.name}</span><span>{g.done} / {g.n}</span></div>
              <div className="bar" title={`${t("pm.col.done")} ${g.done} · ${t("pm.col.doing")} ${g.run} · ${t("pm.col.todo")} ${g.n - g.done - g.run}`}>
                <i style={{ width: `${(g.done / g.n) * 100}%` }} />
                <i className="run" style={{ width: `${(g.run / g.n) * 100}%` }} />
              </div>
              <div className="s">{g.run ? t("pm.k.goalLine", { run: g.run, usd: g.usd.toFixed(2) }) : t("pm.k.goalUsd", { usd: g.usd.toFixed(2) })}</div>
            </div>
          ))}
          {!goals.length && <div className="pmx-empty">{t("pm.nothingYet")}</div>}
        </div>
        <div>
          <div className="klb">{t("pm.k.byWho")}</div>
          {[...by.entries()].map(([name, e]) => (
            <div key={name} className="pmx-kgo">
              <div className="r"><span className="nm"><Mark k={e.k} size={14} />{name}</span><span>{t("pm.nTasks", { n: e.n })} · ${e.usd.toFixed(2)}</span></div>
              <div className="bar"><i style={{ width: `${(e.n / whoMax) * 100}%` }} /></div>
            </div>
          ))}
          {!by.size && <div className="pmx-empty">{t("pm.nothingYet")}</div>}
          <div className="klb" style={{ marginTop: 22 }}>{t("pm.k.tokens")}</div>
          <div className="pmx-ktok">
            <div><span>{t("pm.k.tokIn")}</span><b>{kTok(tok.i + tok.c)}</b></div>
            <div><span>{t("pm.k.tokOut")}</span><b>{kTok(tok.o)}</b></div>
            <div><span>{t("pm.k.tokCache")}</span><b>{tok.i + tok.c ? `${Math.round((tok.c / (tok.i + tok.c)) * 100)}%` : "—"}</b></div>
          </div>
        </div>
      </div>
      <div className="klb" style={{ marginTop: 26 }}>{t("pm.k.topCost")}</div>
      {top.map(({ l, task }) => (
        <div key={task.id} className="pmx-krow"><Mark k={whoOf(task, ws)} size={14} /><span className="nm">{task.text}</span><span className="g">{l.name}</span><span>{claimedAt(task) ? `${minsOf(task, now)} ${t("pm.minutes")} · ` : ""}${(task.spent?.cost_usd ?? 0).toFixed(2)}</span></div>
      ))}
      {!top.length && <div className="pmx-empty">{t("pm.nothingYet")}</div>}
    </div>
  );
}

/** The chats from before the agent: one row each, unfolded to read its last messages; the whole chat opens read only. */
function OldChats({ chats }: { chats: string[] }) {
  const [open, setOpen] = useState<string | null>(null);
  if (!chats.length) return <div className="pmx-empty">{t("pm.nothingYet")}</div>;
  return (
    <div className="pmx-old">
      {chats.map((id) => <OldChat key={id} panel={id} open={open === id} toggle={() => setOpen(open === id ? null : id)} />)}
      <button className="pmx-old-arch" onClick={() => chats.forEach((panel) => send({ t: "recap_clear", panel }))}>{t("pm.archiveAll")}</button>
    </div>
  );
}
function OldChat({ panel, open, toggle }: { panel: string; open: boolean; toggle: () => void }) {
  const title = useSelect((s) => s.state?.panels[panel]?.title) || t("kind.workspace");
  const ws = useWorkspace(panel);
  const said = (ws?.messages ?? []).filter((m): m is Msg & { kind: "text" } => m.kind === "text" && !!m.text.trim());
  const alias = (id: string) => (id === "you" || id === "human" ? t("pm.you") : `@${ws?.members.find((m) => m.id === id)?.alias ?? id}`);
  const last = said[said.length - 1];
  return (
    <div className={`pmx-oldc${open ? " on" : ""}`}>
      <div className="pmx-krow" role="button" aria-expanded={open} onClick={toggle}>
        <Icon name={open ? "dropdown" : "expand"} size={12} />
        {title}
        <span>{last ? dayOf(last.ts) : ""}</span>
      </div>
      {open && (
        <div className="pmx-oldb">
          {said.slice(-6).map((m) => (
            <div key={m.id} className="pmx-oldm"><b>{alias(m.from)}</b>{m.text.length > 280 ? `${m.text.slice(0, 280)}…` : m.text}</div>
          ))}
          {!said.length && <div className="pmx-empty">{t("pm.oldEmpty")}</div>}
          <button onClick={() => send({ t: "panel_focus", panel })}>{t("pm.oldOpen")}</button>
        </div>
      )}
    </div>
  );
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
/** A task's chat as messages: what its workers did in the agent chat (their words, tools, permission
 * asks, tagged with the task or not), and the card's events among them: Recursion's as a ⚙ line, the
 * agent's and the workers' as what they said. A question still open is left to its card below. */
function taskMsgs(task: Task, ws: Workspace, agent?: string): Msg[] {
  const mine = new Set((task.log ?? []).filter((e) => e.what === "claim" && e.by !== agent).map((e) => e.by));
  const out: Msg[] = ws.messages.filter((m) => m.kind !== "run" && (m.run?.task === task.id || (!m.run && mine.has(m.from))));
  (task.channel ?? []).forEach((ch, i) => {
    let c = ch;
    const base = { id: `ch-${task.id}-${i}`, ts: c.at, seq: 0, streaming: false };
    const label = c.kind === "said" ? "" : t(`pm.ck.${c.kind}`);
    if (c.kind === "ask" && asking(task)) return;
    // Said before it was put in words: "own copy: <path> (branch <b>)".
    const copy = c.by === "auto" && /^own copy: .* \(branch (\S+)\)$/.exec(c.text);
    if (copy) c = { ...c, text: t("pm.ownCopy", { branch: copy[1] }) };
    if (c.by === "auto" || c.kind === "edit") out.push({ ...base, from: "system", kind: "system", text: `⚙ ${c.kind === "edit" ? `${label} v${c.ver ?? task.ver ?? 1} · ` : label ? label + " · " : ""}${c.text}` });
    else if (c.kind === "answer") out.push({ ...base, from: "system", kind: "system", text: `✓ ${t("pm.chose", { pick: c.text })}` });
    else out.push({ ...base, from: c.by, kind: "text", turn: true, text: label ? `**${label}**　${c.text}` : c.text });
  });
  return out.sort((a, b) => a.ts - b.ts);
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
        <span className="r"><StateText s={stateOf(task, l, ws, Date.now())} /></span>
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
  return null;
}

