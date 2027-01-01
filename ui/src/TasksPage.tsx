// 任務: Home's page of every chat's todo lists and the roles, and a chat's own lists in its 素材 › 任務.
// One table per tab; a row picked rises into a card filling the table's room while the others fold
// away. What waits for the human says so on the tab and leads its card.
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { useKept } from "./kept";
import { createPortal } from "react-dom";
import { onMessage, send, useWorkspace } from "./client";
import { ask } from "./ask";
import { t as tr } from "./i18n";
import { Icon } from "./icons";
import type { AutoLimits, Member, Plan, Task } from "./types";
import { WhoPicker, whoAssign, whoValue } from "./WhoPicker";
import { addToChat, QuoteButton, startRefDrag, type Payload } from "./refs";
import { copyText } from "./clipboard";
import type { Role } from "./rolesStore";
import { RoleCard, TEMPLATES, blankRole, type RoleAt } from "./Roles";
import { AutoRun, finished, Peek, progress, TaskGraph } from "./Todos";
import { showTodoList } from "./todoOpen";
import { labels } from "./tasks";

type Who = Member;
type Chat = { id: string; name: string; members: Who[] };
type Proj = { id: string; name: string; home: boolean; cwd: string; chats: string[]; named: Chat[]; roles?: Role[]; plans: { panel: string; chat: string; plan: Plan }[] };
type Overview = { off: boolean; limits?: AutoLimits; projects: Proj[] };

/** A plan as the page shows it: where it is, and who its members are. */
type PlanAt = { panel: string; chat: string; project: string; plan: Plan; members: Who[] };

let last: Overview | null = null;
function useOverview(on: boolean): Overview | null {
  const [o, setO] = useState<Overview | null>(last);
  useEffect(() => {
    if (!on) return;
    const off = onMessage((m) => {
      if (m.t === "auto_overview") setO((last = m as unknown as Overview));
      else if (m.t === "ws_todos" || m.t === "auto_changed" || m.t === "workspace") send({ t: "auto_overview" });
    });
    send({ t: "auto_overview" });
    return off;
  }, [on]);
  return o;
}


/** The one place to drag something from into a chat's box; the rest of the words are for picking. */
function Grip({ panel, p, label }: { panel: string; p: Payload; label: string }) {
  return (
    <span className="tk-grip" data-stop onPointerDown={(e) => (e.stopPropagation(), startRefDrag(e, panel, p, label))} onClick={(e) => e.stopPropagation()} title={tr("tk.dragHint")}>
      <Icon name="grip" size={12} />
    </span>
  );
}

/** What right-click on picked words quotes: the row, run, step or task they are in. */
const refAt = (panel: string, p: Payload) => ({ "data-ref": JSON.stringify({ panel, p }) });
const planRef = (l: Plan): Payload => ({ ref: { kind: "todo", id: l.id, title: l.name } });
const go = (panel: string) => send({ t: "panel_focus", panel });
const waitingIn = (plans: PlanAt[]) => plans.flatMap((p) => p.plan.items.filter((t) => t.state === "waiting").map((t) => ({ at: p, t })));

/** Home's page. */
export function TasksPage() {
  const o = useOverview(true);
  if (!o) return <div className="tk-page dim">{tr("common.loading")}</div>;
  const plans: PlanAt[] = o.projects.flatMap((p) => p.plans.map((x) => ({ ...x, project: p.home ? "Home" : p.name, members: p.named.find((c) => c.id === x.panel)?.members ?? [] })));
  const roles: RoleAt[] = o.projects.flatMap((p) => (p.roles ?? []).map((r) => ({ r, panel: p.chats[0] ?? p.id, project: p.home ? tr("wf.shared") : p.name, chats: p.home ? o.projects.flatMap((q) => q.named) : p.named})));
  const todos = plans.filter((x) => !x.plan.from);
  const home = o.projects.find((p) => p.home);
  const places = [...o.projects].sort((a, b) => Number(b.home) - Number(a.home)).map((p) => ({ panel: p.chats[0] ?? p.id, label: p.home ? tr("au.homeShared") : p.name, shared: p.home }));
  return (
    <div className="tk-page">
      <Tasks
        todos={todos}
        home
        newPanel={places[0]?.panel ?? home?.id ?? ""}
        places={places}
        roles={roles}
        off={o.off}
        limits={o.limits}
        projects={o.projects.filter((p) => !p.home).map((p) => p.name)}
      />
    </div>
  );
}

/** A chat's 素材 › 任務. */
export function ChatTasks({ panel, query = "" }: { panel: string; query?: string }) {
  const ws = useWorkspace(panel);
  if (!ws) return null;
  const lists = ws.todo_lists ?? [];
  return <Tasks todos={lists.filter((l) => !l.from).map((plan): PlanAt => ({ panel, chat: "", project: "", plan, members: ws.members }))} newPanel={panel} chat={panel} query={query} />;
}

function Tasks({ todos, home, newPanel, places, off, limits, projects, chat, query, roles }: { todos: PlanAt[]; home?: boolean; newPanel: string; places?: { panel: string; label: string; shared: boolean }[]; off?: boolean; limits?: AutoLimits; projects?: string[]; chat?: string; query?: string; roles?: RoleAt[] }) {
  // Its sub-tab and open/done, as left: coming back from another tab of Materials keeps them.
  const [kept, setTab] = useKept<"todo" | "role">(`tasks.tab.${chat ?? "home"}`, "todo");
  // No roles here (or a tab since gone, as kept): the todo lists.
  const tab = roles && kept === "role" ? "role" : "todo";
  const [freshRole, setFreshRole] = useState<Role | null>(null);
  const [roleMenu, setRoleMenu] = useState(false);
  const [open, setOpen] = useState<string | null>(null);
  const [q, setQ] = useState("");
  const [proj, setProj] = useState<string | null>(null);
  const [done, setDone] = useKept(`tasks.done.${chat ?? "home"}`, false);
  // Asked for a new todo list from ＋: its name box, focused (on the todo lists' tab).
  const [naming, setNaming] = useState(0);
  const close = () => (setOpen(null), setFreshRole(null));
  useEffect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || document.querySelector(".todo-card")) return;
      close();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [open]);
  // A chat's drawer has its own search box above.
  const words = (chat ? query ?? "" : q).trim().toLowerCase();
  const hit = (s: string) => !words || s.toLowerCase().includes(words);
  const openTodos = todos.filter((x) => !finished(x.plan));
  const doneTodos = todos.filter((x) => finished(x.plan));
  // A chat's plans all in one list, the finished ones after: one that ends stays where it was.
  const shownTodo = (chat ? [...openTodos, ...doneTodos] : done ? doneTodos : openTodos).filter((x) => hit(x.plan.name) && (!proj || x.project === proj));
  const waitTodo = waitingIn(todos).length;
  const pick = (t: "todo" | "role") => (close(), setTab(t));
  const shownRoles = (roles ?? []).filter((x) => hit(x.r.name + " " + x.r.duty) && (!proj || x.project === proj));
  const newRole = (r: Role) => (setRoleMenu(false), close(), setFreshRole(r), setOpen("newrole"));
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
        {/* One tab alone (no roles here) needs no row of tabs. */}
        {!!roles && (
        <div className="tk-tabs" role="tablist">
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
        {chat && <NewMenu onNewPlan={() => (close(), setTab("todo"), setDone(false), setNaming((n) => n + 1))} />}
      </div>
      <div className={`tk-stage${open ? " focus" : ""}`}>
        <div className="tk-tools">
          {home && (
            <span className="tk-search">
              <Icon name="search" size={12} />
              <input value={q} onChange={(e) => setQ(e.target.value)} placeholder={tr(tab === "role" ? "role.search" : "tk.searchTodo")} />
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
                <RoleCard key={x.r.updated} x={x} home={!!home} onClose={close} />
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

function Table({ cols, head, empty, n, children }: { cols: "todo" | "role"; head: string[]; empty: string; n: number; children: React.ReactNode }) {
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

/** The chat's ＋: a new todo list. */
function NewMenu({ onNewPlan }: { onNewPlan: () => void }) {
  return (
    <button className="icon-btn" onClick={onNewPlan} aria-label={tr("todo.addPlan")} title={tr("todo.addPlan")}>
      <Icon name="add" size={14} />
    </button>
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


