// 任務: Home's page of every chat's workflows and todo lists, and a chat's own in its 素材 › 任務.
// One table per tab (Workflow, 待辦清單); a row picked rises into a card filling the table's room
// while the others fold away: a workflow's overview, its runs by version, its triggers, and
// writing it; a todo list's tasks. A run lives under its workflow only. What waits for the human
// says so on the tab and leads its card. Writing a workflow's steps is Home's: a chat's card sends
// you there.
import { useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore } from "react";
import { useKept } from "./kept";
import { createPortal } from "react-dom";
import { onMessage, send, useWorkspace } from "./client";
import { ask } from "./ask";
import { colorFor, endRun, needsYou, RunCard } from "./WorkspaceView";
import { t as tr } from "./i18n";
import { Icon } from "./icons";
import type { AutoLimits, Member, Plan, Task } from "./types";
import { runWorkflow, tweakWorkflow, WhoPicker, whoAssign, whoValue, WorkflowForm } from "./Workflows";
import { openTodoCard } from "./TodoCard";
import { addToChat, QuoteButton, startRefDrag, type Payload } from "./refs";
import { copyText } from "./clipboard";
import { fillVars, openWorkflow, stepsOf, useRoles, useWorkflows, type Role, type Spec, type Trigger, type When, type Workflow } from "./workflowStore";
import { whoWords } from "./Workflows";
import { WORKFLOWS } from "./retired";
import { RoleCard, TEMPLATES, blankRole, type RoleAt } from "./Roles";
import { AutoRun, finished, outcome, Peek, progress, StateMark, tally, TaskGraph, Who as WhoMark, type RunFocus } from "./Todos";
import { showTodoList } from "./todoOpen";
import { labels, steps as stepsIn } from "./tasks";

type Who = Member;
type Chat = { id: string; name: string; members: Who[] };
type Proj = { id: string; name: string; home: boolean; cwd: string; chats: string[]; named: Chat[]; workflows: Workflow[]; roles?: Role[]; plans: { panel: string; chat: string; plan: Plan }[] };
type Overview = { off: boolean; limits?: AutoLimits; projects: Proj[] };

/** A plan as the page shows it: where it is, and who its members are. */
type PlanAt = { panel: string; chat: string; project: string; plan: Plan; members: Who[] };
/** A workflow as the page shows it: where it is written from, where it may run, its runs. */
type WfAt = { w: Workflow; project: string; edit: string; runIn: { id: string; name: string; project: string }[]; runs: PlanAt[]; members: Who[]; roles: Role[] };

let last: Overview | null = null;
function useOverview(on: boolean): Overview | null {
  const [o, setO] = useState<Overview | null>(last);
  useEffect(() => {
    if (!on) return;
    const off = onMessage((m) => {
      if (m.t === "auto_overview") setO((last = m as unknown as Overview));
      else if (m.t === "ws_todos" || m.t === "workflows_changed" || m.t === "workspace") send({ t: "auto_overview" });
    });
    send({ t: "auto_overview" });
    return off;
  }, [on]);
  return o;
}

/** Open Home's 任務 at a workflow (to write it), or at a new one (from a plan's tasks). */
/** `role`: open 角色 at that role (from a step that names it). */
type Focus = { workflow?: string; edit?: boolean; seed?: { panel: string; name: string; steps: Spec[][] }; role?: string };
let focus: Focus | null = null;
const focusSubs = new Set<() => void>();
export function openTasks(f: Focus) {
  focus = f;
  focusSubs.forEach((s) => s());
  send({ t: "home_page", kind: "automation" });
}
const useFocus = () =>
  useSyncExternalStore(
    (f) => (focusSubs.add(f), () => focusSubs.delete(f)),
    () => focus,
  );

const wfRef = (w: Workflow, step?: string, text?: string): Payload => ({ ref: { kind: "workflow", id: w.id, ...(step ? { item: step, title: `${w.name} · ${step} ${text ?? ""}`.trim() } : { title: w.name }) } });
/** The one place to drag something from into a chat's box; the rest of the words are for picking. */
function Grip({ panel, p, label }: { panel: string; p: Payload; label: string }) {
  return (
    <span className="tk-grip" data-stop onPointerDown={(e) => (e.stopPropagation(), startRefDrag(e, panel, p, label))} onClick={(e) => e.stopPropagation()} title={tr("tk.dragHint")}>
      <Icon name="grip" size={12} />
    </span>
  );
}

/** A click that is a click: not on a button or the grip, not the end of picking words. */
const plainClick = (e: React.MouseEvent) => !(e.target as HTMLElement).closest("button, [data-stop], a, input") && !String(getSelection() ?? "");

/** What right-click on picked words quotes: the row, run, step or task they are in. */
const refAt = (panel: string, p: Payload) => ({ "data-ref": JSON.stringify({ panel, p }) });
const planRef = (l: Plan): Payload => ({ ref: { kind: "todo", id: l.id, title: l.name } });
const taskRef = (l: Plan, t: Task, label: string): Payload => ({ ref: { kind: "todo", id: l.id, item: t.id, title: `${label} ${t.text}` } });
const go = (panel: string) => send({ t: "panel_focus", panel });
const waitingIn = (plans: PlanAt[]) => plans.flatMap((p) => p.plan.items.filter((t) => t.state === "waiting").map((t) => ({ at: p, t })));

/** Home's page. */
export function TasksPage() {
  const o = useOverview(true);
  if (!o) return <div className="tk-page dim">{tr("common.loading")}</div>;
  const everyRole: Role[] = o.projects.flatMap((p) => (p.roles ?? []).map((r) => (p.home ? r : { ...r, where: p.name })));
  const plans: PlanAt[] = o.projects.flatMap((p) => p.plans.map((x) => ({ ...x, project: p.home ? "Home" : p.name, members: p.named.find((c) => c.id === x.panel)?.members ?? [] })));
  const wfs: WfAt[] = o.projects.flatMap((p) =>
    p.workflows.filter((w) => WORKFLOWS || w.kind !== "debate").map((w) => ({
      w,
      project: p.home ? tr("wf.shared") : p.name,
      // Written from a chat of its project (the one it belongs to), else the project itself.
      edit: w.chats.find((c) => p.chats.includes(c)) ?? p.chats[0] ?? p.id,
      // Run in a chat: the project's; a shared one, any project's.
      runIn: (p.home ? o.projects : [p]).flatMap((q) => q.named.map((c) => ({ id: c.id, name: c.name, project: q.home ? "Home" : q.name }))),
      runs: plans.filter((x) => x.plan.from?.workflow === w.id),
      members: p.named.find((c) => c.id === (w.chats.find((x) => p.chats.includes(x)) ?? p.chats[0]))?.members ?? [],
      // Home writes any workflow: every role there is, each project's named in the menu.
      roles: everyRole,
    })),
  );
  // A project's roles may be held in its chats; shared ones, in any project's.
  // The workflows naming a role, and at which steps (their draft's, if one waits).
  const usedIn = (id: string) =>
    wfs.flatMap(({ w }) => {
      const steps = w.draft?.steps ?? w.steps;
      const at = steps.flatMap((s, i) => s.map((t, k) => (typeof t.assign === "object" && "role" in t.assign && t.assign.role === id ? (s.length > 1 ? `${i + 1}.${k + 1}` : `${i + 1}`) : null))).filter((x): x is string => !!x);
      return at.length ? [{ id: w.id, name: w.name, steps: at }] : [];
    });
  const roles: RoleAt[] = o.projects.flatMap((p) => (p.roles ?? []).map((r) => ({ r, panel: p.chats[0] ?? p.id, project: p.home ? tr("wf.shared") : p.name, chats: p.home ? o.projects.flatMap((q) => q.named) : p.named, usedIn: usedIn(r.id) })));
  const todos = plans.filter((x) => !x.plan.from);
  const home = o.projects.find((p) => p.home);
  const places = [...o.projects].sort((a, b) => Number(b.home) - Number(a.home)).map((p) => ({ panel: p.chats[0] ?? p.id, label: p.home ? tr("au.homeShared") : p.name, shared: p.home }));
  return (
    <div className="tk-page">
      <Tasks
        wfs={wfs}
        todos={todos}
        home
        newPanel={places[0]?.panel ?? home?.id ?? ""}
        places={places}
        roles={roles}
        off={o.off}
        limits={o.limits}
        projects={o.projects.filter((p) => !p.home || p.workflows.length).map((p) => (p.home ? tr("wf.shared") : p.name))}
      />
    </div>
  );
}

/** A chat's 素材 › 任務. */
export function ChatTasks({ panel, query = "", run }: { panel: string; query?: string; run?: RunFocus }) {
  const ws = useWorkspace(panel);
  const all = useWorkflows(panel);
  if (!ws) return null;
  const members: Who[] = ws.members;
  const roles = useRoles(panel);
  const lists = ws.todo_lists ?? [];
  const at = (plan: Plan): PlanAt => ({ panel, chat: "", project: "", plan, members });
  const mine = (all ?? []).filter((w) => (WORKFLOWS || w.kind !== "debate") && (w.chats.includes(panel) || w.draft?.chat === panel || lists.some((l) => l.from?.workflow === w.id)));
  const wfs: WfAt[] = mine.map((w) => ({ w, project: "", edit: panel, runIn: [{ id: panel, name: "", project: "" }], runs: lists.filter((l) => l.from?.workflow === w.id).map(at), members, roles }));
  return <Tasks wfs={wfs} todos={lists.filter((l) => !l.from).map(at)} newPanel={panel} chat={panel} query={query} others={(all ?? []).filter((w) => !mine.includes(w) && w.version > 0)} runFocus={run} />;
}

function Tasks({ wfs, todos, home, newPanel, places, off, limits, projects, chat, others, query, roles, runFocus }: { wfs: WfAt[]; todos: PlanAt[]; home?: boolean; newPanel: string; places?: { panel: string; label: string; shared: boolean }[]; off?: boolean; limits?: AutoLimits; projects?: string[]; chat?: string; others?: Workflow[]; query?: string; roles?: RoleAt[]; runFocus?: RunFocus }) {
  // Its sub-tab and open/done, as left: coming back from another tab of Materials keeps them.
  const [kept, setTab] = useKept<"wf" | "todo" | "role">(`tasks.tab.${chat ?? "home"}`, "wf");
  // Only the todo lists here (no Workflow, no roles): their tab, whatever was left.
  const tab = !WORKFLOWS && !roles ? "todo" : kept;
  // No Workflow tab while it is hidden (to be made again): its lists instead.
  useEffect(() => void (!WORKFLOWS && tab === "wf" && setTab("todo")), [tab]);
  const [freshRole, setFreshRole] = useState<Role | null>(null);
  const [roleMenu, setRoleMenu] = useState(false);
  const [open, setOpen] = useState<string | null>(null);
  const [editing, setEditing] = useState(false);
  const [fresh, setFresh] = useState<Focus["seed"] | "blank" | null>(null);
  const [q, setQ] = useState("");
  const [proj, setProj] = useState<string | null>(null);
  const [done, setDone] = useKept(`tasks.done.${chat ?? "home"}`, false);
  // Asked for a new todo list from ＋: its name box, focused (on the todo lists' tab).
  const [naming, setNaming] = useState(0);
  const f = useFocus();
  // Sent here to write a workflow, or to make one from a plan.
  useEffect(() => {
    if (!home || !f || (!WORKFLOWS && !f.role)) return;
    focus = null;
    if (f.role) return (close(), setTab("role"), setOpen(f.role));
    setTab("wf");
    if (f.seed) (setFresh(f.seed), setOpen("new"), setEditing(true));
    else if (f.workflow) (setOpen(f.workflow), setEditing(!!f.edit));
  }, [f, home]);
  const close = () => (setOpen(null), setEditing(false), setFresh(null), setFreshRole(null));
  // A workflow's run asked for from the chat: its workflow, open, the run under it.
  useEffect(() => {
    if (!WORKFLOWS || !runFocus?.workflow) return;
    setTab("wf");
    setFresh(null);
    setEditing(false);
    setOpen(runFocus.workflow);
  }, [runFocus?.at]);
  useEffect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || document.querySelector(".todo-card, .wf-ov")) return;
      if (editing && open !== "new") setEditing(false);
      else close();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [open, editing]);
  // A chat's drawer has its own search box above.
  const words = (chat ? query ?? "" : q).trim().toLowerCase();
  const hit = (s: string) => !words || s.toLowerCase().includes(words);
  const shownWf = wfs.filter((x) => hit(x.w.name) && (!proj || x.project === proj));
  const openTodos = todos.filter((x) => !finished(x.plan));
  const doneTodos = todos.filter((x) => finished(x.plan));
  // A chat's plans all in one list, the finished ones after: one that ends stays where it was.
  const shownTodo = (chat ? [...openTodos, ...doneTodos] : done ? doneTodos : openTodos).filter((x) => hit(x.plan.name) && (!proj || x.project === proj));
  const waitWf = waitingIn(wfs.flatMap((x) => x.runs)).length;
  const waitTodo = waitingIn(todos).length;
  const pick = (t: "wf" | "todo" | "role") => (close(), setTab(t));
  const shownRoles = (roles ?? []).filter((x) => hit(x.r.name + " " + x.r.duty) && (!proj || x.project === proj));
  const newRole = (r: Role) => (setRoleMenu(false), close(), setFreshRole(r), setOpen("newrole"));
  // In Home, a new workflow is written in its card; in a chat, in the dialog over it.
  const fresher = () => (chat ? openWorkflow({ panel: chat }) : (close(), setTab("wf"), setFresh("blank"), setOpen("new"), setEditing(true)));
  // Right-click on picked words: copy them, or quote what they are in.
  const [pickMenu, setPickMenu] = useState<{ x: number; y: number; text: string; at?: { panel: string; p: Payload } } | null>(null);
  const onContext = (e: React.MouseEvent) => {
    const text = String(getSelection() ?? "").trim();
    if (!text) return;
    e.preventDefault();
    const holder = (e.target as HTMLElement).closest<HTMLElement>("[data-ref]");
    setPickMenu({ x: e.clientX, y: e.clientY, text, at: holder ? JSON.parse(holder.dataset.ref!) : undefined });
  };
  return (
    <div className={`tk${home ? " tk-home" : " tk-chat"}`} onContextMenu={onContext} onPointerDown={() => pickMenu && setPickMenu(null)}>
      {pickMenu && (
        <span className="tk-menu tk-pickmenu" style={{ left: pickMenu.x, top: pickMenu.y }} onPointerDown={(e) => e.stopPropagation()}>
          <button onClick={() => (void copyText(pickMenu.text), setPickMenu(null))}>
            <Icon name="copy" size={12} /> {tr("menu.copySelection")}
          </button>
          {pickMenu.at && (
            <button onClick={() => (addToChat(pickMenu.at!.panel, pickMenu.at!.p), setPickMenu(null))}>
              <Icon name="quote" size={12} /> {tr("tk.quoteIt")}
            </button>
          )}
        </span>
      )}
      <div className="tk-head">
        {home && (
          <h2>
            <Icon name="todoList" size={18} /> {tr("kind.automation")}
          </h2>
        )}
        {/* One tab alone (no Workflow, no roles here) needs no row of tabs. */}
        {(WORKFLOWS || !!roles) && (
        <div className="tk-tabs" role="tablist">
          {/* Workflow is hidden (to be made again), its tab too. */}
          {WORKFLOWS && (
            <button className={tab === "wf" ? "on" : ""} onClick={() => pick("wf")} role="tab" aria-selected={tab === "wf"}>
              <Icon name="workflow" size={13} /> Workflow <span className="tk-n">{wfs.length}</span>
              {waitWf > 0 && <span className="tk-badge">{waitWf}</span>}
            </button>
          )}
          <button className={tab === "todo" ? "on" : ""} onClick={() => pick("todo")} role="tab" aria-selected={tab === "todo"}>
            <Icon name="todoList" size={13} /> {tr("todo.partPlans")} <span className="tk-n">{openTodos.length}</span>
            {waitTodo > 0 && <span className="tk-badge">{waitTodo}</span>}
          </button>
          {roles && (
            <button className={tab === "role" ? "on" : ""} onClick={() => pick("role")} role="tab" aria-selected={tab === "role"}>
              <Icon name="user" size={13} /> {tr("role.title")} <span className="tk-n">{roles.length}</span>
            </button>
          )}
        </div>
        )}
        <span className="tk-sp" />
        {home && (
          <label className={`tk-switch${off ? "" : " on"}`} title={tr(off ? "au.switchOffHint" : "au.switchOnHint")}>
            <input type="checkbox" checked={!off} onChange={() => send({ t: "auto_off", off: !off })} />
            <span className="tk-sw" /> {tr("tk.autoRun")}
          </label>
        )}
        {home && limits && <LimitsMenu limits={limits} />}
        {chat && <NewMenu chat={chat} others={others ?? []} onNewWorkflow={fresher} onNewPlan={() => (close(), setTab("todo"), setDone(false), setNaming((n) => n + 1))} />}
      </div>
      <div className={`tk-stage${open ? " focus" : ""}`}>
        <div className="tk-tools">
          {home && (
            <span className="tk-search">
              <Icon name="search" size={12} />
              <input value={q} onChange={(e) => setQ(e.target.value)} placeholder={tr(tab === "wf" ? "tk.searchWf" : tab === "role" ? "role.search" : "tk.searchTodo")} />
            </span>
          )}
          {tab === "todo" && !chat && (
            <span className="tk-chips">
              <button className={!done ? "on" : ""} onClick={() => setDone(false)}>{tr("tk.going", { n: openTodos.length })}</button>
              <button className={done ? "on" : ""} onClick={() => setDone(true)}>{tr("tk.done", { n: doneTodos.length })}</button>
            </span>
          )}
          {home && projects && projects.length > 1 && (
            <span className="tk-chips">
              <button className={!proj ? "on" : ""} onClick={() => setProj(null)}>{tr("tk.allProjects")}</button>
              {projects.map((p) => (
                <button key={p} className={proj === p ? "on" : ""} onClick={() => setProj(p)}>{p}</button>
              ))}
            </span>
          )}
          <span className="tk-sp" />
          {WORKFLOWS && home && tab === "wf" && (
            <button className="tk-btn pri" onClick={fresher}>
              <Icon name="add" size={12} /> {tr("tk.newWf")}
            </button>
          )}
          {tab === "role" && (
            <span className="tk-menuwrap">
              <button className="tk-btn pri" onClick={() => setRoleMenu((m) => !m)} aria-expanded={roleMenu}>
                <Icon name="add" size={12} /> {tr("role.new")} <Icon name="dropdown" size={11} />
              </button>
              {roleMenu && (
                <Pop onClose={() => setRoleMenu(false)}>
                  <button onClick={() => newRole(blankRole())}>
                    <Icon name="add" size={12} /> {tr("role.blank")}
                  </button>
                  {TEMPLATES.map((t) => {
                    const r = t.make();
                    return (
                      <button key={t.k} onClick={() => newRole(r)}>
                        <Icon name="user" size={12} /> {tr("role.tpl", { name: r.name })} <span className="dim">· {r.duty}</span>
                      </button>
                    );
                  })}
                </Pop>
              )}
            </span>
          )}
        </div>
        {tab === "role" ? (
          <Table cols="role" head={chat ? [tr("au.colName"), tr("role.colPerms"), ""] : [tr("au.colName"), tr("role.duty"), tr("role.holders"), tr("role.colPerms"), ""]} empty={(roles ?? []).length ? tr("todo.searchNone") : tr("role.none")} n={shownRoles.length + (open === "newrole" ? 1 : 0)}>
            {open === "newrole" && freshRole && (
              <Row key="newrole" id="newrole" open={open} setOpen={setOpen} cols="role" keep>
                <RoleCard x={{ r: freshRole, panel: newPanel, project: "", chats: [] }} home={!!home} places={places} onClose={close} />
              </Row>
            )}
            {shownRoles.map((x) => (
              <Row key={x.r.id} id={x.r.id} open={open} setOpen={setOpen} cols="role">
                <RoleCard key={x.r.updated} x={x} home={!!home} onClose={close} onOpenWorkflow={(id) => (close(), setTab("wf"), setOpen(id))} />
              </Row>
            ))}
          </Table>
        ) : tab === "wf" ? (
          <Table cols="wf" head={[tr("au.colName"), tr("au.colVersion"), ...(home ? [tr("au.colWhere")] : []), tr("tk.colThis"), ...(home ? [tr("tk.colLast")] : []), ""]} empty={wfs.length ? tr("todo.searchNone") : tr(home ? "au.emptyTitle" : "tk.noWfHere")} n={shownWf.length + (open === "new" ? 1 : 0)}>
            {open === "new" && home && (
              <Row key="new" id="new" open={open} setOpen={setOpen} cols="wf" keep>
                <NewWorkflowCard seed={fresh && fresh !== "blank" ? fresh : null} panel={fresh && fresh !== "blank" ? fresh.panel : newPanel} places={places} roles={roles?.map((x) => (x.r.scope === "shared" ? x.r : { ...x.r, where: x.project }))} onClose={close} />
              </Row>
            )}
            {shownWf.map((x) => (
              <Row key={x.w.id} id={x.w.id} open={open} setOpen={(v) => (setEditing(false), setOpen(v))} keep={editing && open === x.w.id} cols="wf" drag={{ panel: chat ?? x.edit, p: wfRef(x.w), label: x.w.name }}>
                <WorkflowCard x={x} home={!!home} editing={editing && open === x.w.id} setEditing={(v) => (v && setOpen(x.w.id), setEditing(v))} onClose={close} focus={runFocus?.workflow === x.w.id ? runFocus : undefined} />
              </Row>
            ))}
          </Table>
        ) : (
          <Table cols="todo" head={[tr("au.colName"), ...(home ? [tr("tk.colWhere")] : []), tr("tk.colProgress"), ...(home ? [tr("tk.colState"), tr("tk.colUpdated")] : [])]} empty={todos.length ? tr("todo.searchNone") : tr("todo.noLists")} n={shownTodo.length}>
            {shownTodo.map((x) => (
              // In a chat, a plan opens as its full view (as its card in the chat opens it), not a card here.
              <Row key={x.plan.id} id={x.plan.id} open={open} setOpen={chat ? (v) => v && showTodoList(chat, v) : setOpen} cols="todo" drag={{ panel: chat ?? x.panel, p: planRef(x.plan), label: x.plan.name }}>
                <TodoCard x={x} home={!!home} onClose={close} />
              </Row>
            ))}
          </Table>
        )}
        {tab === "todo" && chat && !open && <NewPlan panel={chat} focus={naming} />}
      </div>
    </div>
  );
}

function Table({ cols, head, empty, n, children }: { cols: "wf" | "todo" | "role"; head: string[]; empty: string; n: number; children: React.ReactNode }) {
  return (
    <div className={`tk-table tk-${cols}`}>
      <div className="tk-thead">
        {head.map((h, i) => (
          <span key={i}>{h}</span>
        ))}
      </div>
      <div className="tk-rows">
        {children}
        {n === 0 && <p className="tk-empty">{empty}</p>}
      </div>
    </div>
  );
}

/** A row that rises into its card: the others fold away (CSS), this one slides up from where it
 *  was and its card grows to fill the table's room. */
/** `drag`: what the row carries into a chat's box when dragged there. */
function Row({ id, open, setOpen, cols, children, drag, keep }: { id: string; open: string | null; setOpen: (v: string | null) => void; cols: string; children: React.ReactNode; drag?: { panel: string; p: Payload; label: string }; keep?: boolean }) {
  const el = useRef<HTMLDivElement>(null);
  const top = useRef<number | null>(null);
  const picked = open === id;
  useLayoutEffect(() => {
    const row = el.current;
    if (!row || !picked) return;
    const card = row.querySelector<HTMLElement>(".tk-card");
    const stage = row.closest<HTMLElement>(".tk-stage");
    if (!card || !stage) return;
    const fit = () => {
      const head = row.querySelector<HTMLElement>(".tk-tr")?.offsetHeight ?? 44;
      card.style.height = `${Math.max(160, stage.clientHeight - head - 2)}px`;
    };
    fit();
    const reduce = matchMedia("(prefers-reduced-motion: reduce)").matches;
    if (!reduce && top.current !== null) {
      const now = stage.getBoundingClientRect().top;
      row.animate([{ transform: `translateY(${top.current - now}px)` }, { transform: "none" }], { duration: 320, easing: "cubic-bezier(.2,.8,.2,1)" });
      card.animate([{ opacity: 0.3, height: "0px" }, { opacity: 1, height: card.style.height }], { duration: 340, easing: "cubic-bezier(.2,.8,.2,1)" });
    }
    top.current = null;
    const ro = new ResizeObserver(fit);
    ro.observe(stage);
    return () => ro.disconnect();
  }, [picked]);
  return (
    <div
      ref={el}
      className={`tk-item${picked ? " picked" : ""}`}
      data-cols={cols}
      {...(drag ? refAt(drag.panel, drag.p) : {})}
      onClickCapture={(e) => {
        const t = e.target as HTMLElement;
        if (t.closest("[data-stop]") || !t.closest(".tk-tr") || String(getSelection() ?? "")) return;
        // Its head again: back to the table (not while it is being written).
        if (picked) return keep || setOpen(null);
        top.current = el.current?.getBoundingClientRect().top ?? null;
        setOpen(id);
      }}
    >
      {children}
    </div>
  );
}

/** A workflow: its row, and its card once picked. */
function WorkflowCard({ x, home, editing, setEditing, onClose, focus }: { x: WfAt; home: boolean; editing: boolean; setEditing: (v: boolean) => void; onClose: () => void; focus?: RunFocus }) {
  const { w } = x;
  const [tab, setTab] = useState<"ov" | "runs" | "trg">("ov");
  const [menu, setMenu] = useState(false);
  // A run of it asked for: its runs are on the overview.
  useEffect(() => void (focus && setTab("ov")), [focus?.at]);
  const now = x.runs.filter((r) => r.plan.from?.version === w.version);
  const waits = waitingIn(x.runs);
  const latest = [...x.runs].sort((a, b) => b.plan.created - a.plan.created)[0];
  const edit = () => (home ? (setTab("ov"), setEditing(true)) : openWorkflow({ panel: x.edit, id: w.id }));
  return (
    <>
      <div className="tk-tr">
        <span className="tk-name">
          <Grip panel={x.edit} p={wfRef(w)} label={w.name} />
          <b>{w.name}</b>
          {w.draft && <span className="tk-tag draft">{tr("wf.draftBy", { who: w.draft.by })}</span>}
          {waits.length > 0 && (
            <span className="tk-tag wait">
              <Icon name="ask" size={11} /> {waits.length}
            </span>
          )}
        </span>
        <span>{w.version > 0 ? <span className="tk-ver">v{w.version}</span> : <span className="dim">—</span>}</span>
        {home && <span className="tk-cell">{x.project}</span>}
        <span className="tk-cell">{now.length ? <Tally runs={now} /> : w.version > 0 ? tr("wf.notRunYet") : tr("tk.notPublished")}</span>
        {home && <span className="tk-cell mono">{latest ? when(latest.plan.created) : "—"}</span>}
        <span className="tk-acts" data-stop>
          <QuoteButton panel={x.edit} p={wfRef(w)} />
          {w.version > 0 && !editing && (now.some((r) => outcome(r.plan) === "going") ? <StopRuns runs={now.filter((r) => outcome(r.plan) === "going")} compact={!home} /> : WORKFLOWS ? <RunButton x={x} compact={!home} /> : null)}
          {WORKFLOWS && !editing && (
            <button className="icon-btn" onClick={edit} title={tr(w.draft ? "wf.openDraft" : "wf.edit")} aria-label={tr(w.draft ? "wf.openDraft" : "wf.edit")}>
              <Icon name="edit" size={13} />
            </button>
          )}
          {/* Delete: beside 編輯, on its row (not while hidden: its runs are looked up by it). */}
          {WORKFLOWS && !editing && (
            <button className="icon-btn tk-del" onClick={() => void ask(tr("tk.deleteConfirm", { name: w.name })).then((ok) => ok && (send({ t: w.version === 0 ? "workflow_discard" : "workflow_delete", panel: x.edit, id: w.id }), onClose()))} title={tr("tk.deleteWf")} aria-label={tr("tk.deleteWf")}>
              <Icon name="trash" size={13} />
            </button>
          )}
          {/* Copy: in its card's menu, once it is open. */}
          {WORKFLOWS && !editing && (
            <span className="tk-only-open tk-menuwrap">
              <button className="icon-btn" onClick={() => setMenu((m) => !m)} aria-label={tr("tk.more")}>
                <Icon name="more" size={14} />
              </button>
              {menu && (
                <Pop onClose={() => setMenu(false)}>
                  <button onClick={() => (setMenu(false), send({ t: "workflow_save", panel: x.edit, scope: w.scope, name: tr("tk.copyName", { name: w.name }), note: w.note, steps: w.steps, kind: w.kind, rounds: w.rounds }))}>
                    <Icon name="copy" size={12} /> {tr("tk.copy")}
                  </button>
                </Pop>
              )}
            </span>
          )}
          <span className="tk-only-open">
            <button className="icon-btn" onClick={onClose} aria-label={tr("common.close")} title={tr("tk.backHint")}>
              <Icon name="close" size={14} />
            </button>
          </span>
        </span>
      </div>
      <div className="tk-card">
        {editing ? (
          <div className="tk-cbody">
            <div className="tk-info">
              <Icon name="edit" size={13} />
              {w.version > 0 ? tr("tk.editingNote", { v: w.version, next: w.version + 1 }) : tr("tk.draftNote")}
            </div>
            <WorkflowForm panel={x.edit} id={w.id} inline roles={x.roles} onClose={() => setEditing(false)} />
          </div>
        ) : (
          <>
            <div className="tk-ctabs">
              <button className={tab === "ov" ? "on" : ""} onClick={() => setTab("ov")}>{tr("tk.overview")}</button>
              {/* In a chat its runs (debates aside: 辯論 has them) are under its definition, each its card: no list of them apart. */}
              {home && (
                <button className={tab === "runs" ? "on" : ""} onClick={() => setTab("runs")}>
                  {tr("tk.runs")} <span className="tk-n">{x.runs.length}</span>
                </button>
              )}
              <button className={tab === "trg" ? "on" : ""} onClick={() => setTab("trg")}>
                {tr("tk.triggers")} {(w.triggers?.length ?? 0) > 0 && <span className="tk-n">{w.triggers!.length}</span>}
              </button>
            </div>
            <div className="tk-cbody">
              {tab === "ov" && (
                <>
                  {home && waits.map(({ at, t }) => (
                    <Ask key={t.id} at={at} t={t} home={home} />
                  ))}
                  {w.draft && (
                    <div className="tk-info">
                      <Icon name="workflow" size={13} />
                      <span>
                        {tr("tk.draftFrom", { who: w.draft.by })}
                        {w.draft.why && <> — {w.draft.why}</>}
                      </span>
                    </div>
                  )}
                  {w.note && <p className="tk-note">{w.note}</p>}
                  {home && latest && <RunStrip r={latest} onOpen={() => setTab("runs")} />}
                  {w.kind === "debate" ? <p className="dim tk-note">{tr("wf.kind.debate")} · {tr("debate.formHint", { n: w.rounds ?? 3 })}</p> : <StepsView steps={w.draft?.steps ?? w.steps} members={x.members} roles={x.roles} run={home ? latest : undefined} w={w} panel={x.edit} />}
                  {!home && <WfRuns panel={x.edit} runs={x.runs.map((r) => r.plan).filter((l) => !l.from?.debate)} focus={focus} />}
                </>
              )}
              {tab === "runs" && <Runs x={x} home={home} />}
              {tab === "trg" && <Triggers x={x} />}
            </div>
          </>
        )}
      </div>
    </>
  );
}

/** A new workflow, written in its card right away. */
function NewWorkflowCard({ seed, panel, places, roles, onClose }: { seed: Focus["seed"] | null; panel: string; places?: { panel: string; label: string; shared: boolean }[]; roles?: Role[]; onClose: () => void }) {
  return (
    <>
      <div className="tk-tr">
        <span className="tk-name">
          <b>{seed?.name || tr("tk.newWf")}</b>
          <span className="tk-tag draft">{tr("tk.unsaved")}</span>
        </span>
        <span />
        <span />
        <span />
        <span />
        <span className="tk-acts" data-stop>
          <button className="icon-btn" onClick={onClose} aria-label={tr("common.close")}>
            <Icon name="close" size={14} />
          </button>
        </span>
      </div>
      <div className="tk-card">
        <div className="tk-cbody">
          <WorkflowForm panel={panel} seed={seed ? { name: seed.name, steps: seed.steps } : undefined} places={seed ? undefined : places} inline roles={roles} onClose={onClose} />
        </div>
      </div>
    </>
  );
}

/** While a workflow runs: stop it (each of its runs going), its agents too. */
function StopRuns({ runs, compact }: { runs: PlanAt[]; compact?: boolean }) {
  return (
    <button className="tk-btn run stop" onClick={() => void ask(tr("run.stopAsk")).then((ok) => ok && runs.forEach((r) => endRun(r.panel, r.plan)))} title={tr("run.stop")}>
      <Icon name="stop" size={12} />
      {!compact && ` ${tr("debate.stop")}`}
    </button>
  );
}

/** ▶ runs it as it is; ⚙ first asks what to change for this run (who does each step, how many at
 *  once, their permission mode and accounts, what they may read). In several chats: which one. */
function RunButton({ x, compact }: { x: WfAt; compact?: boolean }) {
  const [open, setOpen] = useState<null | "run" | "tweak">(null);
  if (!x.runIn.length) return <span className="dim tk-cell" title={tr("au.noChat")}>{tr("au.noChatShort")}</span>;
  const go = (how: "run" | "tweak", panel: string) => ((how === "run" ? runWorkflow : tweakWorkflow)(panel, x.w), setOpen(null));
  const pick = (how: "run" | "tweak") => (x.runIn.length === 1 ? go(how, x.runIn[0].id) : setOpen((o) => (o === how ? null : how)));
  return (
    <span className="tk-menuwrap tk-runpair">
      <button className="tk-btn run" onClick={() => pick("run")} title={tr("wf.runHint")}>
        <Icon name="play" size={12} />
        {!compact && ` ${tr(x.runIn.length === 1 ? "wf.run" : "au.runIn")}`}
      </button>
      {x.w.kind !== "debate" && (
        <button className="tk-btn run tweak" onClick={() => pick("tweak")} title={tr("wf.tweak.hint")} aria-label={tr("wf.tweak.button")}>
          <Icon name="custom" size={12} />
        </button>
      )}
      {open && (
        <Pop onClose={() => setOpen(null)}>
          {x.runIn.map((c) => (
            <button key={c.id} onClick={() => go(open, c.id)}>
              {c.project} › {c.name || tr("kind.workspace")}
            </button>
          ))}
        </Pop>
      )}
    </span>
  );
}

/** A workflow's steps: a list or the graph. */
/** `children`: what follows the steps in the list (the graph, opened to be looked at, has the room alone). */
function StepsView({ steps, members, roles, run, children, w, panel }: { steps: Spec[][]; members: Who[]; roles: Role[]; run?: PlanAt; children?: React.ReactNode; w: Workflow; panel: string }) {
  const [graph, setGraph] = useState(false);
  // The latest run of these very steps: each step shows how it went there and who is on it.
  const last = run && run.plan.from?.version === w.version && !w.draft ? run.plan : undefined;
  // A step with no run of it yet folds out what it is for.
  const [shown, setShown] = useState<number | null>(null);
  // The graph draws a plan: the steps as tasks, colored as the latest run went.
  let n = 0;
  const plan = {
    id: "wf",
    name: "",
    kind: "workflow",
    items: steps.flatMap((s, si) =>
      s.map((t) => {
        const ran = last?.items[n];
        n++;
        return { id: `s${si}-${n}`, num: n, text: t.text || "…", group: s.length > 1 ? si + 1 : 0, detach: t.detach, state: ran?.state ?? "todo", by: "you", created: 0, worker: ran?.done_by ?? ran?.worker } as Task;
      }),
    ),
  } as unknown as Plan;
  const lb = labels(plan.items);
  const st = stepsIn(plan.items);
  return (
    <>
      <div className="tk-sec">
        {tr("tk.steps")}
        <span className="tk-sp" />
        <span className="tk-seg">
          <button className={!graph ? "on" : ""} onClick={() => setGraph(false)} title={tr("tk.asList")}>
            <Icon name="todoList" size={12} />
          </button>
          <button className={graph ? "on" : ""} onClick={() => setGraph(true)} title={tr("tk.asGraph")}>
            <Icon name="workflow" size={12} />
          </button>
        </span>
      </div>
      {graph ? (
        <div className="tk-graph">
          <TaskGraph panel="" list={plan} members={members} />
        </div>
      ) : (
        <div className="tk-steps">
          {st.map((ids, si) => (
            <div key={si} className="tk-step">
              {ids.map((i) => {
                const t = steps.flat()[i];
                const ran = last?.items[i];
                const by = ran?.done_by ?? ran?.worker;
                return (
                  <div
                    key={i}
                    className={`tk-spec${shown === i ? " shown" : ""}`}
                    {...refAt(panel, wfRef(w, lb[i], t.text))}
                    onClick={(e) => plainClick(e) && (ran && run ? openTodoCard({ panel: run.panel, list: run.plan.id, item: ran.id }) : setShown(shown === i ? null : i))}
                  >
                    <span className="tk-num">
                      <Grip panel={panel} p={wfRef(w, lb[i], t.text)} label={`${lb[i]} ${t.text}`} />
                      {lb[i]}
                    </span>
                    <span className="tk-stext">{t.text || "…"}</span>
                    <span className="tk-cell tk-runwho">
                      {ran && <StateMark t={ran} />}
                      {by ? <WhoMark id={by} members={run?.members ?? members} /> : specWho(t, members, roles)}
                    </span>
                    <span className="tk-cell">
                      {WORKFLOWS && ran && run && (ran.state === "done" || ran.state === "failed") && (
                        <button className={`tk-redo${ran.state === "failed" ? " failed" : ""}`} data-stop onClick={() => send({ t: "plan_task_redo", panel: run.panel, list: run.plan.id, id: ran.id })} title={tr("tk.redoHint")}>
                          <Icon name="rewind" size={12} /> {tr("tk.redo")}
                        </button>
                      )}
                      {ran && run && ran.state === "waiting" && <WaitActs panel={run.panel} list={run.plan.id} t={ran} />}
                      {ran && run && run.plan.auto && (ran.state === "todo" || ran.state === "doing") && <Reassign panel={run.panel} list={run.plan.id} t={ran} members={run.members} roles={roles} run={!!run.plan.from} />}
                      {t.gate && !(ran?.state === "waiting") && (
                        <span className="tk-tag" title={tr("wf.gateOn")}>
                          <Icon name="lock" size={10} /> {tr("tk.gateTag")}
                        </span>
                      )}
                      {t.detach && <span className="tk-tag">{tr("task.ff")}</span>}
                      {(t.knowledge?.length ?? 0) > 0 && <span className="tk-tag" title={tr("wf.addKnowledge")}><Icon name="knowledge" size={12} /> {t.knowledge!.length}</span>}
                      {(t.outputs?.length ?? 0) > 0 && <span className="tk-tag" title={t.outputs!.join("\n")}><Icon name="file" size={12} /> {t.outputs!.length}</span>}
                      {t.script && <span className="tk-tag" title={t.script.kind === "cmd" ? t.script.cmd : t.script.code}>{tr("wf.script")}</span>}
                      {(t.branches?.length ?? 0) > 0 && <span className="tk-tag" title={tr("wf.branches")}>↪ {t.branches!.length}</span>}
                      {(t.checks?.length ?? 0) > 0 && <span className="tk-tag">{tr("tk.checksN", { n: t.checks!.length })}</span>}
                    </span>
                    <QuoteButton panel={panel} p={wfRef(w, lb[i], t.text)} />
                    {shown === i && !ran && (
                      <div className="tk-specmore">
                        {[["task.part.goal", t.goal], ["task.part.note", t.how], ["task.part.refs", t.refs]].filter(([, v]) => v?.trim()).map(([k, v]) => (
                          <p key={k}>
                            <b>{tr(k!)}</b> {v}
                          </p>
                        ))}
                        {!t.goal?.trim() && !t.how?.trim() && <p className="dim">{tr("tk.noMore")}</p>}
                      </div>
                    )}
                  </div>
                );
              })}
            </div>
          ))}
        </div>
      )}
      {!graph && children}
    </>
  );
}

function specWho(t: Spec, members: Who[], roles: Role[]) {
  const base = whoWords(t, members, roles);
  return t.rel === "other" ? `${base} · ${tr("auto.rel.other")}` : t.rel === "same" ? `${base} · ${tr("auto.rel.same")}` : base;
}

/** In a chat, a workflow's runs under its definition, each its card (as a debate's): the ones going
 *  or waiting for the human first, open; then the last few through, folded; the rest behind a line.
 *  Asked for from the chat's line about one: scrolled to it, its task open. */
function WfRuns({ panel, runs, focus }: { panel: string; runs: Plan[]; focus?: RunFocus }) {
  const ws = useWorkspace(panel);
  const [more, setMore] = useState(false);
  const byId = new Map((ws?.members ?? []).map((m) => [m.id, m] as [string, Member]));
  const aliases = Object.fromEntries((ws?.members ?? []).map((m) => [m.alias.toLowerCase(), colorFor(m.id)]));
  const newest = (a: Plan, b: Plan) => b.created - a.created;
  const live = runs.filter((l) => l.auto || needsYou(l)).sort((a, b) => Number(needsYou(b)) - Number(needsYou(a)) || newest(a, b));
  const through = runs.filter((l) => !live.includes(l)).sort(newest);
  const KEEP = 3;
  const all = more || through.slice(KEEP).some((l) => l.id === focus?.plan);
  useEffect(() => {
    if (!focus) return;
    // After the card unfolds to that task.
    const t = setTimeout(() => {
      const card = document.getElementById(`run-${focus.plan}`);
      const step = focus.task ? card?.querySelector(".debate-step.open") : null;
      (step ?? card)?.scrollIntoView({ block: step ? "center" : "start", behavior: "smooth" });
    }, 80);
    return () => clearTimeout(t);
  }, [focus?.at]);
  if (!runs.length) return null;
  const card = (l: Plan, folded: boolean) => <RunCard key={l.id} panel={panel} plan={l} byId={byId} aliases={aliases} defaultFolded={folded} focus={focus?.plan === l.id ? focus : undefined} />;
  return (
    <div className="td-debates tk-wfruns">
      {live.map((l) => card(l, false))}
      {(all ? through : through.slice(0, KEEP)).map((l) => card(l, true))}
      {!all && through.length > KEEP && (
        <button className="debate-more tk-earlier" onClick={() => setMore(true)}>
          {tr("tk.earlierRuns", { n: through.length - KEEP })}
        </button>
      )}
    </div>
  );
}

/** A workflow's runs, the version on now first, each version's apart. */
function Runs({ x, home }: { x: WfAt; home: boolean }) {
  if (!x.runs.length) return <p className="tk-empty">{tr("tk.noRuns")}</p>;
  const versions = [...new Set(x.runs.map((r) => r.plan.from?.version ?? 0))].sort((a, b) => b - a);
  return (
    <>
      {versions.map((v) => {
        const of = x.runs.filter((r) => (r.plan.from?.version ?? 0) === v).sort((a, b) => b.plan.created - a.plan.created);
        const hist = x.w.history.find((h) => h.version === v);
        return (
          <div key={v} className="tk-version">
            <div className="tk-vhead">
              <b>v{v}</b>
              <Tally runs={of} />
              {v === x.w.version && <span className="dim">{tr("tk.thisVersion")}</span>}
              {hist && <span className="dim">{when(hist.at)} · {hist.by ? tr("tk.byDraft", { who: hist.by }) : tr("task.you")}</span>}
            </div>
            {of.map((r) => (
              <RunRow key={r.plan.id} r={r} home={home} roles={x.roles} />
            ))}
          </div>
        );
      })}
    </>
  );
}

function RunRow({ r, home, defaultOpen, roles }: { r: PlanAt; home: boolean; defaultOpen?: boolean; roles?: Role[] }) {
  const [open, setOpen] = useState(!!defaultOpen);
  const l = r.plan;
  const o = outcome(l);
  const waiting = l.items.some((t) => t.state === "waiting");
  const p = progress(l);
  const lb = labels(l.items);
  const how = l.from?.how || (l.from?.card ? tr("tk.byCard") : tr("tk.byHand"));
  // Running, nobody taking its next step (the run says why): that step.
  const stuck = stuckStep(l);
  return (
    <div className={`tk-run${open ? " open" : ""}`}>
      <div className="tk-rh" {...refAt(r.panel, planRef(l))} role="button" tabIndex={0} onClick={() => setOpen((v) => !v)} onKeyDown={(e) => e.key === "Enter" && setOpen((v) => !v)} aria-expanded={open}>
        <Icon name={open ? "dropdown" : "expand"} size={11} />
        <span className={`tk-tag ${waiting ? "wait" : o === "ok" ? "ok" : o === "failed" ? "err" : "run"}`}>{tr(waiting ? "tk.st.wait" : `tk.st.${o}`)}</span>
        <span className="mono tk-numcell">
          <Grip panel={r.panel} p={planRef(l)} label={l.name} />#{l.num}
        </span>
        <span className="tk-cell">
          {home ? `${r.project} › ${r.chat || tr("kind.workspace")} · ` : ""}
          {how}
          {costWords(l.items) && <span className="tk-cost"> · {costWords(l.items)}</span>}
        </span>
        <span className="tk-prog">
          <MiniBar l={l} /> {p.done}/{p.total}
        </span>
        <span className="tk-cell mono">{when(l.created)}</span>
        <span data-stop onClick={(e) => e.stopPropagation()}>
          <QuoteButton panel={r.panel} p={planRef(l)} />
        </span>
      </div>
      {open && (
        <div className="tk-rd">
          {l.items.map((t, i) => (
            <div key={t.id} className="tk-rt" {...refAt(r.panel, taskRef(l, t, lb[i]))} onClick={(e) => plainClick(e) && openTodoCard({ panel: r.panel, list: l.id, item: t.id })}>
              <span className="tk-mark">
                <Grip panel={r.panel} p={taskRef(l, t, lb[i])} label={`${lb[i]} ${t.text}`} />
                <StateMark t={t} endedRun={!!l.ended && !l.ended.ok && l.ended.at_step === lb[i]} />
              </span>
              <span className="tk-stext">
                <span className="tk-num">{lb[i]}</span> {fillVars(t.text, l.vars)}
                {t.script && <span className="tk-tag tk-backs">{tr("wf.script")}</span>}
                {costWords([t]) && <span className="tk-cost"> · {costWords([t])}</span>}
                {(t.backs ?? 0) > 0 && <span className="tk-tag wait tk-backs">↩ {tr("tk.backs", { n: t.backs!, max: t.branches?.find((b) => b.to.kind === "step")?.max ?? t.back_max ?? 3 })}</span>}
                {(t.rounds?.length ?? 0) > 0 && <span className="tk-tag tk-backs" title={tr("tk.roundsHint")}>{tr("task.roundN", { n: t.rounds!.length + 1 })}</span>}
                {t.state === "waiting" && t.wait && <span className="tk-why"> — {t.wait}</span>}
                {t.state === "waiting" && t.error && <span className="tk-why err"> — {t.error}</span>}

                {t.state === "failed" && t.error && <span className="tk-why err"> — {t.error}</span>}
                {t.state === "done" && t.skipped && <span className="tk-why"> — {tr("tk.skipped", { why: t.skipped })}</span>}
                {t.state === "done" && !t.skipped && t.result && <span className="tk-why"> — {t.result}</span>}
                {l.ended && !l.ended.ok && l.ended.at_step === lb[i] && <span className="tk-why err"> — {tr("tk.endedHere")}</span>}
              </span>
              <span className="tk-cell tk-runwho">
                {!t.script && (t.done_by ?? t.worker) && <WhoMark id={(t.done_by ?? t.worker)!} members={r.members} />}
                {WORKFLOWS && (t.state === "done" || t.state === "failed") && (
                  <button className={`tk-redo${t.state === "failed" ? " failed" : ""}`} data-stop onClick={() => send({ t: "plan_task_redo", panel: r.panel, list: l.id, id: t.id })} title={tr("tk.redoHint")}>
                    <Icon name="rewind" size={12} />
                  </button>
                )}

                {l.auto && (t.state === "todo" || t.state === "doing") && <Reassign panel={r.panel} list={l.id} t={t} members={r.members} roles={roles ?? []} run={!!l.from} />}
              </span>
              <QuoteButton panel={r.panel} p={taskRef(l, t, lb[i])} />
              {/* Waiting for the human: answered right here, on a line of its own under the row
                  (outside its clamped text, so a narrow drawer shows it too). */}
              {t.state === "waiting" && (
                <span className="tk-waitrow" data-stop onClick={(e) => e.stopPropagation()}>
                  <WaitActs panel={r.panel} list={l.id} t={t} />
                </span>
              )}
            </div>
          ))}
          {l.vars && Object.keys(l.vars).length > 0 && <p className="dim tk-vars mono">{Object.entries(l.vars).map(([k, v]) => `${k} = ${v}`).join(" · ")}</p>}
          {l.ended && <p className={`tk-vars ${l.ended.ok ? "ok" : "err"}`}>{l.ended.at_step ? tr(l.ended.ok ? "tk.ended" : "tk.endedFail", { step: l.ended.at_step, why: l.ended.why || "—" }) : `${l.ended.ok ? "✓" : "✕"} ${l.ended.why}`}</p>}
          {l.auto?.why && <p className="tk-why-run tk-why-block">{l.auto.why.replace(/^⚙\s*/, "")}</p>}
          {/* Nobody could take a step: what can be done about it, right here. */}
          {stuck && <StuckActions panel={r.panel} l={l} members={r.members} roles={roles ?? []} />}
          <RunOutputs r={r} />
          <div className="tk-ract">
            <AutoRun panel={r.panel} list={l} compact />
            <span className="tk-sp" />
            {/* Only from Home: in the chat's own drawer it would go nowhere. */}
            {home && (
              <button className="tk-btn" onClick={() => go(r.panel)}>
                <Icon name="chat" size={12} /> {tr("au.goChat")}
              </button>
            )}
          </div>
        </div>
      )}
    </div>
  );
}

/** When running plans stop waking an agent: its 5-hour and week quota, its context, how old its
 *  usage may be. The human's to set; saved on Save, for every plan of every chat. */
function LimitsMenu({ limits }: { limits: AutoLimits }) {
  const [open, setOpen] = useState(false);
  // As typed (a number is clamped on leaving the field and on save, not at each key: "100" starts as "1").
  const asText = (l: AutoLimits) => Object.fromEntries(Object.entries({ max_agents: 6, ...l }).map(([k, n]) => [k, String(n)])) as Record<keyof AutoLimits, string>;
  const [text, setText] = useState(() => asText(limits));
  // Taken afresh when it opens, or when what is saved changes (not each time the chat redraws).
  const saved = JSON.stringify(limits);
  useEffect(() => setText(asText(limits)), [saved, open]);
  const rows: { k: keyof AutoLimits; unit: string; min: number; max: number }[] = [
    { k: "five_hour", unit: "%", min: 10, max: 100 },
    { k: "week", unit: "%", min: 10, max: 100 },
    { k: "context", unit: "%", min: 10, max: 100 },
    { k: "stale_min", unit: tr("tk.lim.min"), min: 1, max: 240 },
    { k: "max_agents", unit: tr("tk.lim.agents"), min: 1, max: 20 },
  ];
  const clamp = (r: (typeof rows)[number]) => Math.max(r.min, Math.min(r.max, Math.round(Number(text[r.k])) || r.min));
  const v = Object.fromEntries(rows.map((r) => [r.k, clamp(r)])) as AutoLimits;
  const changed = rows.some((r) => v[r.k] !== (limits[r.k] ?? (r.k === "max_agents" ? 6 : undefined)));
  return (
    <span className="tk-menuwrap">
      <button className="icon-btn" onClick={() => setOpen((o) => !o)} title={tr("tk.lim.title")} aria-label={tr("tk.lim.title")} aria-expanded={open}>
        <Icon name="settings" size={14} />
      </button>
      {open && (
        <Pop onClose={() => setOpen(false)}>
          <div className="tk-lim" onClick={(e) => e.stopPropagation()}>
            <b>{tr("tk.lim.title")}</b>
            <p className="dim">{tr("tk.lim.hint")}</p>
            {rows.map((r) => (
              <label key={r.k} className="tk-lim-row">
                <span>{tr(`tk.lim.${r.k}`)}</span>
                <span className="tk-lim-in">
                  <input type="number" min={r.min} max={r.max} value={text[r.k]} onChange={(e) => setText({ ...text, [r.k]: e.target.value })} onBlur={() => setText({ ...text, [r.k]: String(clamp(r)) })} />
                  {r.unit}
                </span>
              </label>
            ))}
            <div className="tk-lim-foot">
              <button className="tk-btn" onClick={() => setText(asText({ five_hour: 70, week: 95, context: 80, stale_min: 15, max_agents: 6 }))}>{tr("tk.lim.reset")}</button>
              <span className="tk-sp" />
              <button className="tk-btn pri" disabled={!changed} onClick={() => (send({ t: "auto_limits", limits: v }), setOpen(false))}>{tr("scope.save")}</button>
            </div>
          </div>
        </Pop>
      )}
    </span>
  );
}

/** What tasks cost, in a few words: Claude's price when there is one, the tokens with the cached
 *  ones (far cheaper) told apart, the time in their agents' turns ("$0.04 · 405k tokens（快取 370k）
 *  · 1m 20s"); "" when nothing was spent on them. */
function costWords(items: Task[]) {
  const s = items.reduce((a, t) => (t.spent ? { usd: a.usd + t.spent.cost_usd, tok: a.tok + t.spent.input + t.spent.output, cached: a.cached + (t.spent.cached ?? 0), ms: a.ms + t.spent.ms } : a), { usd: 0, tok: 0, cached: 0, ms: 0 });
  if (!s.tok && !s.ms) return "";
  const k = (n: number) => (n >= 1e6 ? `${(n / 1e6).toFixed(1)}M` : n >= 1e3 ? `${Math.round(n / 1e3)}k` : `${n}`);
  const tok = tr("tk.tokens", { n: k(s.tok) }) + (s.cached > 0 ? tr("tk.cachedPart", { n: k(s.cached) }) : "");
  const sec = Math.round(s.ms / 1000);
  const time = sec >= 60 ? `${Math.floor(sec / 60)}m ${sec % 60}s` : `${sec}s`;
  return [s.usd >= 0.005 ? `$${s.usd.toFixed(2)}` : "", tok, time].filter(Boolean).join(" · ");
}

/** What a run's steps made: the files in its folder (asked for again as its tasks change), then
 *  any other files its agents listed. A click opens one in the app's viewer. */
function RunOutputs({ r }: { r: PlanAt }) {
  const l = r.plan;
  const [files, setFiles] = useState<{ path: string; name: string; size: number; at: number }[] | null>(null);
  const stamp = l.items.map((t) => `${t.state}${t.files?.length ?? 0}`).join();
  useEffect(() => {
    if (!l.from?.dir) return;
    const off = onMessage((m) => m.t === "run_files" && m.plan === l.id && setFiles((m as unknown as { files: typeof files }).files));
    send({ t: "run_files", panel: r.panel, plan: l.id });
    return off;
  }, [l.id, r.panel, stamp]);
  if (!l.from?.dir) return null;
  const dir = l.from.dir;
  const other = [...new Set(l.items.flatMap((t) => t.files ?? []))].filter((f) => !f.startsWith(dir));
  const size = (n: number) => (n < 1024 ? `${n} B` : n < 1048576 ? `${(n / 1024).toFixed(1)} KB` : `${(n / 1048576).toFixed(1)} MB`);
  return (
    <div className="tk-outs">
      <div className="tk-outs-h">
        <Icon name="file" size={12} /> {tr("tk.outputs")} {files && files.length > 0 && <span className="dim">{files.length}</span>}
      </div>
      {files?.map((f) => (
        <button key={f.path} className="tk-out" onClick={() => send({ t: "file_open", panel: r.panel, path: f.path })} title={f.path}>
          <span className="mono">{f.name}</span>
          <span className="dim">{size(f.size)}</span>
          <span className="dim mono">{when(f.at)}</span>
        </button>
      ))}
      {files && !files.length && !other.length && <p className="dim tk-outs-none">{tr("tk.noOutputs")}</p>}
      {other.length > 0 && (
        <>
          <div className="tk-outs-sub dim">{tr("tk.outputsOutside")}</div>
          {other.map((f) => (
            <button key={f} className="tk-out" onClick={() => send({ t: "file_open", panel: r.panel, path: f })} title={f}>
              <span className="mono">{f}</span>
            </button>
          ))}
        </>
      )}
    </div>
  );
}

/** The latest run, at a glance on the overview: how it stands, how far, when; its full record is a tab away. */
function RunStrip({ r, onOpen }: { r: PlanAt; onOpen: () => void }) {
  const l = r.plan;
  const o = outcome(l);
  const waiting = l.items.some((t) => t.state === "waiting");
  const p = progress(l);
  return (
    <button className="tk-strip" onClick={onOpen} title={tr("tk.toRuns")}>
      <span className="dim">{tr(o === "going" ? "tk.now" : "tk.latest")}</span>
      <span className={`tk-tag ${waiting ? "wait" : o === "ok" ? "ok" : o === "failed" ? "err" : "run"}`}>{tr(waiting ? "tk.st.wait" : `tk.st.${o}`)}</span>
      <span className="mono">#{l.num}</span>
      <span className="tk-strip-bar">
        <MiniBar l={l} wide />
      </span>
      <span className="tk-prog">{p.done}/{p.total}</span>
      {l.auto?.why ? <span className="tk-why-run" title={l.auto.why}>{l.auto.why.replace(/^⚙\s*/, "")}</span> : costWords(l.items) && <span className="tk-cost">{costWords(l.items)}</span>}
      <span className="tk-cell mono">{when(l.created)}</span>
    </button>
  );
}

/** How a task waiting for the human is answered, right where it shows: a check command allowed,
 *  a gated task passed or sent back (saying what to change), or anything else handed out again. */
export function WaitActs({ panel, list, t }: { panel: string; list: string; t: Task }) {
  const [back, setBack] = useState(false);
  const [note, setNote] = useState("");
  const last = t.log?.[t.log.length - 1]?.what;
  const ids = { panel, list, id: t.id };
  // Besides what it waits for: go on without it, or end the run (a script that can't work, say).
  const out = (
    <>
      <button className="tk-btn tk-waitbtn" data-stop onClick={() => send({ t: "plan_task_skip", ...ids })} title={tr("tk.skipHint")}>
        {tr("tk.skip")}
      </button>
      <button className="tk-btn tk-waitbtn" data-stop onClick={() => void ask(tr("tk.endAsk")).then((ok) => ok && send({ t: "plan_end", panel, list }))} title={tr("tk.endHint")}>
        {tr("tk.end")}
      </button>
    </>
  );
  if (last === "allow")
    return (
      <span className="tk-gate" data-stop>
        <button className="tk-btn pri tk-waitbtn" onClick={() => send({ t: "plan_check_allow", ...ids })}>{tr("tk.allow")}</button>
        {out}
      </span>
    );
  if (last !== "gate")
    return (
      <span className="tk-gate" data-stop>
        <button className="tk-btn tk-waitbtn" onClick={() => send({ t: "plan_task_resume", ...ids })} title={tr("auto.resumeHint")}>
          {tr("auto.resume")}
        </button>
        {out}
      </span>
    );
  return (
    <span className="tk-gate" data-stop>
      <button className="tk-btn pri tk-waitbtn" onClick={() => send({ t: "plan_gate", ...ids, pass: true })} title={tr("tk.passHint")}>
        {tr("tk.pass")}
      </button>
      <span className="tk-menuwrap">
        <button className="tk-btn tk-waitbtn" onClick={() => setBack((b) => !b)}>{tr("tk.sendBack")}</button>
        {back && (
          <Pop onClose={() => setBack(false)}>
            <span className="tk-backbox">
              <textarea autoFocus rows={3} value={note} placeholder={tr("tk.sendBackPh")} onChange={(e) => setNote(e.target.value)} />
              <span className="tk-backrow">
                <span className="dim">{tr("tk.sendBackHint")}</span>
                <button className="tk-btn pri" onClick={() => (send({ t: "plan_gate", ...ids, pass: false, note }), setBack(false))}>{tr("tk.sendBackGo")}</button>
              </span>
            </span>
          </Pop>
        )}
      </span>
    </span>
  );
}

/** A task of a running plan given to someone else: whoever was on it lets go. */
/** A run's next step nobody can take: who should, not minding who, skipping it, or ending the
 *  run, right where it shows (the run in Tasks, a debate's card in the chat). */
export function StuckActions({ panel, l, members, roles }: { panel: string; l: Plan; members: Member[]; roles: Role[] }) {
  const stuck = stuckStep(l);
  if (!stuck) return null;
  return (
    <span className="tk-waitrow tk-stuck" data-stop>
      <span className="dim">{tr("tk.stuck", { step: labels(l.items)[l.items.indexOf(stuck)] })}</span>
      <Reassign panel={panel} list={l.id} t={stuck} members={members.filter((m) => !m.temp_run)} roles={roles} run={!!l.from && !l.from.debate} />
      <button className="tk-btn tk-waitbtn" onClick={() => send({ t: "todo_update", panel, list: l.id, id: stuck.id, rel: "any" })} disabled={(stuck.rel ?? "any") === "any"} title={tr("tk.anyoneHint")}>
        {tr("tk.anyone")}
      </button>
      <button className="tk-btn tk-waitbtn" onClick={() => send({ t: "plan_task_skip", panel, list: l.id, id: stuck.id })} title={tr("tk.skipHint")}>
        {tr("tk.skip")}
      </button>
      <button className="tk-btn tk-waitbtn" onClick={() => void ask(tr("tk.endAsk")).then((ok) => ok && send({ t: "plan_end", panel, list: l.id }))} title={tr("tk.endHint")}>
        {tr("tk.end")}
      </button>
      <span className="dim">{tr("tk.stuckLimits")}</span>
    </span>
  );
}

/** Running, nobody taking its next step (the run says why): that step. */
export function stuckStep(l: Plan): Task | undefined {
  return l.auto && !l.auto.paused && l.auto.why && !l.items.some((t) => t.state === "doing" || t.state === "waiting") ? l.items.find((t) => t.state === "todo" && !t.archived) : undefined;
}

export function Reassign({ panel, list, t, members, roles, run }: { panel: string; list: string; t: Task; members: Who[]; roles: Role[]; run?: boolean }) {
  return (
    <span className="tk-reassign" data-stop>
      <WhoPicker value={whoValue(t)} onPick={(v) => send({ t: "plan_task_assign", panel, list, id: t.id, assign: whoAssign(v) ?? "anyone" })} members={members} roles={roles} run={run} title={tr("tk.reassignHint")}>
        <Icon name="move" size={12} /> {tr("tk.reassign")}
      </WhoPicker>
    </span>
  );
}

/** A trigger's when, in words ("每週五 17:00"). */
function whenWords(w: When) {
  switch (w.kind) {
    case "daily":
      return tr("trig.daily", { at: w.at });
    case "weekly":
      return tr("trig.weekly", { days: w.days.map((d) => tr(`trig.day${d}`)).join("、"), at: w.at });
    case "every":
      return tr(`trig.every.${w.unit}`, { n: w.n });
    case "hours":
      return tr("trig.every.h", { n: w.n });
    default:
      return `cron ${w.expr}`;
  }
}

/** A day and time, short ("12/06 17:00"). */
function stamp(ms: number) {
  const d = new Date(ms);
  return `${d.getMonth() + 1}/${String(d.getDate()).padStart(2, "0")} ${d.toTimeString().slice(0, 5)}`;
}

/** The next few times a trigger would fire (none worked out here for a cron). */
function nextTimes(w: When, n: number, from = Date.now()): number[] {
  const out: number[] = [];
  if (w.kind === "cron") return out;
  if (w.kind === "every" || w.kind === "hours") {
    const every = w.n * (w.kind === "hours" ? 3600e3 : UNIT_MS[w.unit]);
    for (let i = 1; i <= n; i++) out.push(from + i * every);
    return out;
  }
  const [h, m] = w.at.split(":").map(Number);
  const d = new Date(from);
  d.setSeconds(0, 0);
  for (let i = 0; i < 400 && out.length < n; i++) {
    const c = new Date(d.getFullYear(), d.getMonth(), d.getDate() + i, h, m);
    if (c.getTime() > from && (w.kind === "daily" || w.days.includes(c.getDay()))) out.push(c.getTime());
  }
  return out;
}

const UNIT_MS = { s: 1e3, m: 60e3, h: 3600e3 };

/** A workflow's triggers: when it starts a run by itself and where, each on or off, and run now. */
function Triggers({ x }: { x: WfAt }) {
  const { w } = x;
  const list = w.triggers ?? [];
  const [form, setForm] = useState<Trigger | null>(null);
  const where = (id: string) => {
    const c = x.runIn.find((c) => c.id === id);
    return c ? `${c.project} › ${c.name || tr("kind.workspace")}` : tr("trig.noChat");
  };
  const save = (t: Trigger) => send({ t: "trigger_set", panel: x.edit, id: w.id, trigger: t });
  if (w.version === 0) return <p className="tk-empty">{tr("trig.publishFirst")}</p>;
  return (
    <>
      {list.length > 0 && (
        <div className="tk-trg">
          <div className="tk-trg-h">
            <span>{tr("trig.on")}</span>
            <span>{tr("trig.when")}</span>
            <span>{tr("trig.where")}</span>
            <span>{tr("trig.last")}</span>
            <span>{tr("trig.next")}</span>
            <span />
          </div>
          {list.map((t) => {
            const f = t.fired?.[t.fired.length - 1];
            return (
              <div key={t.id} className={`tk-trg-r${t.on ? "" : " off"}`}>
                {/* While Workflow is hidden a trigger can only be turned off. */}
                <label className={`tk-switch${t.on ? " on" : ""}`} title={tr(t.on ? "trig.turnOff" : "trig.turnOn")}>
                  <input type="checkbox" checked={t.on} disabled={!WORKFLOWS && !t.on} onChange={() => (WORKFLOWS || t.on) && save({ ...t, on: !t.on })} />
                  <span className="tk-sw" />
                </label>
                <span className="tk-trg-what">
                  <b>{whenWords(t.when)}</b>
                  {t.overlap && <small>{tr("trig.overlapShort")}</small>}
                </span>
                <span className="tk-cell">{where(t.chat)}</span>
                <span className="tk-cell" title={f?.why}>
                  {!f ? (
                    "—"
                  ) : (
                    <>
                      <span className={f.what === "ran" || f.what === "now" ? "ok" : f.what === "missed" ? "warn" : "dim"}>{tr(`trig.f.${f.what}`)}</span> <span className="mono">{when(f.at)}</span>
                    </>
                  )}
                </span>
                <span className="tk-cell mono">{t.on ? (t.next ? stamp(t.next) : "—") : <span className="dim">{tr("trig.offNow")}</span>}</span>
                <span className="tk-acts">
                  {WORKFLOWS && (
                    <>
                      <button className="tk-btn" onClick={() => send({ t: "trigger_run_now", panel: x.edit, id: w.id, trigger: t.id })} title={tr("trig.nowHint")}>
                        <Icon name="play" size={11} /> {tr("trig.now")}
                      </button>
                      <button className="icon-btn" onClick={() => setForm(t)} aria-label={tr("wf.edit")}>
                        <Icon name="edit" size={13} />
                      </button>
                    </>
                  )}
                </span>
              </div>
            );
          })}
        </div>
      )}
      {!list.length && !form && <p className="tk-empty">{tr("trig.none")}</p>}
      {form ? (
        <TriggerForm t={form} chats={x.runIn} onSave={(t) => (save(t), setForm(null))} onDelete={form.id ? () => (send({ t: "trigger_delete", panel: x.edit, id: w.id, trigger: form.id }), setForm(null)) : undefined} onClose={() => setForm(null)} />
      ) : WORKFLOWS && (
        <button className="link-btn tk-trg-add" onClick={() => setForm({ id: "", on: true, when: { kind: "weekly", days: [1, 2, 3, 4, 5], at: "09:00" }, chat: x.runIn[0]?.id ?? "", next: 0, created: 0 })}>
          <Icon name="add" size={12} /> {tr("trig.add")}
        </button>
      )}
      <p className="tk-hint">{tr("trig.missedHint")}</p>
    </>
  );
}

function TriggerForm({ t, chats, onSave, onDelete, onClose }: { t: Trigger; chats: WfAt["runIn"]; onSave: (t: Trigger) => void; onDelete?: () => void; onClose: () => void }) {
  // Every n hours as first kept reads as every n of the hour.
  const [d, setD] = useState<Trigger>(t.when.kind === "hours" ? { ...t, when: { kind: "every", n: t.when.n, unit: "h" } } : t);
  const w = d.when;
  const at = "at" in w ? w.at : "09:00";
  const kind = (k: Exclude<When["kind"], "hours">) =>
    setD({ ...d, when: k === "daily" ? { kind: k, at } : k === "weekly" ? { kind: k, at, days: w.kind === "weekly" ? w.days : [1, 2, 3, 4, 5] } : k === "every" ? { kind: k, n: w.kind === "every" ? w.n : 30, unit: w.kind === "every" ? w.unit : "m" } : { kind: k, expr: w.kind === "cron" ? w.expr : "0 9 * * 1-5" } });
  const set = (patch: Partial<When>) => setD({ ...d, when: { ...w, ...patch } as When });
  const next = nextTimes(w, 3);
  const ok = !!d.chat && (w.kind !== "weekly" || w.days.length > 0);
  return (
    <div className="tk-trform">
      <div className="tk-trf">
        <span>{tr("trig.freq")}</span>
        <span className="tk-seg">
          {(["daily", "weekly", "every", "cron"] as const).map((k) => (
            <button key={k} className={w.kind === k ? "on" : ""} onClick={() => kind(k)}>
              {tr(`trig.k.${k}`)}
            </button>
          ))}
        </span>
      </div>
      {w.kind === "weekly" && (
        <div className="tk-trf">
          <span>{tr("trig.days")}</span>
          <span className="tk-days">
            {[1, 2, 3, 4, 5, 6, 0].map((n) => (
              <button key={n} className={w.days.includes(n) ? "on" : ""} onClick={() => set({ days: w.days.includes(n) ? w.days.filter((x) => x !== n) : [...w.days, n].sort() })}>
                {tr(`trig.day${n}`)}
              </button>
            ))}
          </span>
        </div>
      )}
      {(w.kind === "daily" || w.kind === "weekly") && (
        <div className="tk-trf">
          <span>{tr("trig.time")}</span>
          <input type="time" value={w.at} onChange={(e) => set({ at: e.target.value })} />
        </div>
      )}
      {w.kind === "every" && (
        <div className="tk-trf">
          <span>{tr("trig.every")}</span>
          <span className="tk-every">
            <input type="number" min={1} value={w.n} onChange={(e) => set({ n: Math.max(1, Math.floor(Number(e.target.value)) || 1) })} className="tk-num-in" />
            <select value={w.unit} onChange={(e) => set({ unit: e.target.value as "s" | "m" | "h" })}>
              {(["s", "m", "h"] as const).map((u) => (
                <option key={u} value={u}>{tr(`trig.unit.${u}`)}</option>
              ))}
            </select>
          </span>
        </div>
      )}
      {w.kind === "cron" && (
        <div className="tk-trf">
          <span>cron</span>
          <span>
            <input className="mono" value={w.expr} onChange={(e) => set({ expr: e.target.value })} /> <span className="dim">{tr("trig.cronHint")}</span>
          </span>
        </div>
      )}
      <div className="tk-trf">
        <span>{tr("trig.where")}</span>
        {chats.length ? (
          <select value={d.chat} onChange={(e) => setD({ ...d, chat: e.target.value })}>
            {chats.map((c) => (
              <option key={c.id} value={c.id}>
                {c.project} › {c.name || tr("kind.workspace")}
              </option>
            ))}
          </select>
        ) : (
          <span className="dim">{tr("au.noChat")}</span>
        )}
      </div>
      <div className="tk-trf">
        <span>{tr("trig.overlap")}</span>
        <span className="tk-seg">
          <button className={!d.overlap ? "on" : ""} onClick={() => setD({ ...d, overlap: false })}>{tr("trig.skipIt")}</button>
          <button className={d.overlap ? "on" : ""} onClick={() => setD({ ...d, overlap: true })}>{tr("trig.startAnyway")}</button>
        </span>
      </div>
      <div className="tk-trfoot">
        <span className="dim">{next.length ? tr("trig.preview", { times: next.map(stamp).join(" · ") }) : ""}</span>
        <span className="tk-sp" />
        {onDelete && (
          <button className="tk-btn danger" onClick={onDelete}>
            {tr("common.delete")}
          </button>
        )}
        <button className="tk-btn" onClick={onClose}>{tr("common.cancel")}</button>
        <button className="tk-btn pri" disabled={!ok} onClick={() => onSave(d)}>
          {tr(t.id ? "trig.save" : "trig.create")}
        </button>
      </div>
    </div>
  );
}

/** Something a run or a todo list waits on the human for, with the way to answer it. */
function Ask({ at, t, home }: { at: PlanAt; t: Task; home: boolean }) {
  const gate = t.log?.[t.log.length - 1]?.what === "gate";
  return (
    <div className="tk-ask">
      <Icon name="ask" size={14} />
      <div>
        <b>
          #{at.plan.num} · {t.text}
        </b>{" "}
        <span>{t.wait || tr("task.state.waiting")}</span>
        {gate && t.result && <div className="tk-askres">{t.result}</div>}
        <div className="tk-askrow">
          <WaitActs panel={at.panel} list={at.plan.id} t={t} />
          {home && (
            <button className="tk-btn" onClick={() => go(at.panel)}>
              <Icon name="chat" size={12} /> {tr("au.goChat")}
            </button>
          )}
        </div>
      </div>
    </div>
  );
}

/** A todo list: its row, and its tasks once picked. */
function TodoCard({ x, home, onClose }: { x: PlanAt; home: boolean; onClose: () => void }) {
  const l = x.plan;
  const p = progress(l);
  const waits = waitingIn([x]);
  const running = !!l.auto && !l.auto.paused;
  const [graph, setGraph] = useState(false);
  const members = x.members;
  return (
    <>
      <div className="tk-tr">
        <span className="tk-name">
          <Grip panel={x.panel} p={planRef(l)} label={l.name} />
          <b>{l.name}</b>
          {waits.length > 0 && (
            <span className="tk-tag wait">
              <Icon name="ask" size={11} /> {waits.length}
            </span>
          )}
        </span>
        {home && <span className="tk-cell">{x.project} › {x.chat || tr("kind.workspace")}</span>}
        <span className="tk-prog">
          <MiniBar l={l} /> {p.done}/{p.total}
        </span>
        {home && <span>{running ? <span className="tk-tag run">{tr("auto.running")}</span> : finished(l) ? <span className="tk-tag ok">{tr("tk.st.ok")}</span> : <span className="dim">—</span>}</span>}
        {home && <span className="tk-cell mono">{when(Math.max(l.created, ...l.items.map((t) => t.log?.[t.log.length - 1]?.at ?? t.created)))}</span>}
        <span className="tk-acts" data-stop>
          <QuoteButton panel={x.panel} p={planRef(l)} />
          <button className="icon-btn tk-only-open" onClick={onClose} aria-label={tr("common.close")}>
            <Icon name="close" size={14} />
          </button>
        </span>
      </div>
      <div className="tk-card">
        <div className="tk-ctabs">
          <button className="on">{tr("tk.tasks")}</button>
          <span className="tk-sp" />
          <span className="tk-seg">
            <button className={!graph ? "on" : ""} onClick={() => setGraph(false)} title={tr("tk.asList")}>
              <Icon name="todoList" size={12} />
            </button>
            <button className={graph ? "on" : ""} onClick={() => setGraph(true)} title={tr("tk.asGraph")}>
              <Icon name="workflow" size={12} />
            </button>
          </span>
        </div>
        <div className="tk-cbody">
          {waits.map(({ at, t }) => (
            <Ask key={t.id} at={at} t={t} home={home} />
          ))}
          {graph ? (
            <div className="tk-graph">
              <TaskGraph panel={x.panel} list={l} members={members} />
            </div>
          ) : (
            <div className="todos tk-peek">
              <Peek panel={x.panel} list={l} members={members} query="" />
            </div>
          )}
          <div className="tk-ract">
            <AutoRun panel={x.panel} list={l} />
            <span className="tk-sp" />
            {WORKFLOWS && l.items.length > 0 && (
              <button className="tk-btn" onClick={() => (home ? openTasks({ seed: { panel: x.panel, name: l.name, steps: stepsOf(l.items, stepsIn(l.items)) } }) : openWorkflow({ panel: x.panel, seed: { name: l.name, steps: stepsOf(l.items, stepsIn(l.items)) } }))}>
                <Icon name="workflow" size={12} /> {tr("wf.fromPlan")}
              </button>
            )}
            {home && (
              <button className="tk-btn" onClick={() => go(x.panel)}>
                <Icon name="chat" size={12} /> {tr("au.goChat")}
              </button>
            )}
          </div>
        </div>
      </div>
    </>
  );
}

/** A menu off a button, over everything (a row clips what hangs out of it): below the button, its right edge to the button's. */
function Pop({ onClose, children }: { onClose: () => void; children: React.ReactNode }) {
  const here = useRef<HTMLSpanElement>(null);
  const [at, setAt] = useState<{ top: number; right: number } | null>(null);
  useLayoutEffect(() => {
    const r = here.current?.parentElement?.getBoundingClientRect();
    if (r) setAt({ top: r.bottom + 4, right: window.innerWidth - r.right });
  }, []);
  useEffect(() => {
    const away = (e: PointerEvent) => {
      const t = e.target as HTMLElement;
      if (!t.closest(".tk-pop") && !here.current?.parentElement?.contains(t)) onClose();
    };
    window.addEventListener("pointerdown", away, true);
    return () => window.removeEventListener("pointerdown", away, true);
  }, [onClose]);
  return <span ref={here} hidden>{at && createPortal(<span className="tk-menu tk-pop" style={{ top: at.top, right: at.right }}>{children}</span>, document.body)}</span>;
}

/** The chat's one ＋: a todo list, a run of another workflow, a new workflow (written in Home). */
function NewMenu({ chat, others, onNewWorkflow, onNewPlan }: { chat: string; others: Workflow[]; onNewWorkflow: () => void; onNewPlan: () => void }) {
  const [open, setOpen] = useState<null | "menu" | "run">(null);
  return (
    <span className="tk-menuwrap">
      <button className="icon-btn" onClick={() => setOpen(open ? null : "menu")} aria-label={tr("todo.add")} title={tr("todo.add")}>
        <Icon name="add" size={14} />
      </button>
      {open === "menu" && (
        <Pop onClose={() => setOpen(null)}>
          <button onClick={() => (setOpen(null), onNewPlan())}>
            <Icon name="todoList" size={12} /> {tr("todo.addPlan")}
          </button>
          {WORKFLOWS && (
            <>
              <button onClick={() => setOpen("run")} disabled={!others.length}>
                <Icon name="play" size={12} /> {tr("wf.startOther")}
              </button>
              <button onClick={() => (setOpen(null), onNewWorkflow())}>
                <Icon name="workflow" size={12} /> {tr("tk.newWf")}
              </button>
            </>
          )}
        </Pop>
      )}
      {open === "run" && (
        <Pop onClose={() => setOpen(null)}>
          {others.map((w) => (
            <button key={w.id} onClick={() => (runWorkflow(chat, w), setOpen(null))}>
              <Icon name="play" size={12} /> {w.name} <span className="dim">{w.scope === "shared" ? tr("wf.shared") : `v${w.version}`}</span>
            </button>
          ))}
        </Pop>
      )}
    </span>
  );
}

function NewPlan({ panel, focus }: { panel: string; focus: number }) {
  const [v, setV] = useState("");
  const box = useRef<HTMLInputElement>(null);
  useEffect(() => void (focus && box.current?.focus()), [focus]);
  return (
    <label className="tk-newplan">
      <Icon name="add" size={12} />
      <input
        ref={box}
        value={v}
        onChange={(e) => setV(e.target.value)}
        placeholder={tr("todo.newList")}
        onKeyDown={(e) => {
          if (e.key !== "Enter" || !v.trim()) return;
          send({ t: "todo_list_create", panel, name: v.trim(), kind: "workflow" });
          setV("");
        }}
      />
    </label>
  );
}

/** Where a running run is: its step on now. */
function nowAt(l: Plan) {
  const t = l.items.find((x) => x.state === "doing" || x.state === "waiting") ?? l.items.find((x) => x.state === "todo");
  return `${l.name}　${tr("run.runningAt", { step: t?.text ?? "—" })}`;
}

function Tally({ runs }: { runs: PlanAt[] | Plan[] }) {
  const plans = (runs as (PlanAt | Plan)[]).map((r) => ("plan" in r ? r.plan : r));
  const n = { ok: 0, failed: 0, going: 0 };
  plans.forEach((l) => n[outcome(l)]++);
  return (
    <span className="tk-tally" title={tally(plans)}>
      {n.ok > 0 && <span className="o">✓ {n.ok}</span>}
      {n.failed > 0 && <span className="x">✕ {n.failed}</span>}
      {n.going > 0 && (
        <span className="w tk-going" title={plans.filter((l) => outcome(l) === "going").map(nowAt).join("\n")}>
          <i aria-hidden="true" /> <span className="tk-going-word">{tr("run.running", { n: n.going })}</span>
          <span className="tk-going-n">{n.going}</span>
        </span>
      )}
    </span>
  );
}

function MiniBar({ l, wide }: { l: Plan; wide?: boolean }) {
  const total = l.items.length || 1;
  // A run a branch ended as failed: the step that ended it is the red part; skipped steps are neither.
  const lb = labels(l.items);
  const endedAt = (t: Task, i: number) => !!l.ended && !l.ended.ok && lb[i] === l.ended.at_step && t.state !== "failed";
  const ok = l.items.filter((t, i) => t.state === "done" && !t.skipped && !endedAt(t, i)).length;
  const bad = l.items.filter((t, i) => (t.state === "failed" && !t.ignored) || endedAt(t, i)).length;
  return (
    <span className={`tk-bar${wide ? " wide" : ""}`} aria-hidden="true">
      <i className="g" style={{ width: `${(ok / total) * 100}%` }} />
      <i className="r" style={{ width: `${(bad / total) * 100}%` }} />
    </span>
  );
}

function when(ms: number) {
  if (!ms) return "—";
  const d = new Date(ms);
  const today = new Date();
  if (d.toDateString() === today.toDateString()) return d.toTimeString().slice(0, 5);
  const y = new Date(today.getTime() - 864e5);
  if (d.toDateString() === y.toDateString()) return tr("tk.yesterday");
  return `${d.getMonth() + 1}/${String(d.getDate()).padStart(2, "0")}`;
}


