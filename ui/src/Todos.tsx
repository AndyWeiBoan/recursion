// The Tasks tab of the 產出 drawer: the chat's plans, then one plan, as a list or as a graph.
// A plan is a todo list (one task at a time, in order: ticked off, dragged into order any time
// before a task starts) or a workflow: steps in order, a step one task or several run alongside
// (picked together and grouped), a task marked 射後不理 (fire-and-forget) not waited for, dragged
// into place until anything starts. A failed task stops the plan until it is done after all or
// someone ignores it. Numbers are the tasks' places (2.1), worked out, not kept. Agents take
// tasks themselves; the human writes and arranges them, and can take one to do themselves.
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { send, useWorkspace } from "./client";
import { openTodoCard } from "./TodoCard";
import { CardRun } from "./Workflows";
import { openWorkflow, stepsOf, useWorkflows, type Workflow } from "./workflows";
import { QuoteButton, startRefDrag, type Payload } from "./refs";
import { t as tr } from "./i18n";
import type { Member, PlanKind, Task, Plan } from "./types";
import { Icon, type IconName } from "./icons";
import { Avatar } from "./WorkspaceView";
import { actor, labels, openStep, steps, stopper, through } from "./tasks";
import { Collapse } from "./Collapse";

// Which plan is open, per chat; outside React so it survives the drawer re-mounting.
const openList = new Map<string, string>();
// Which plans are folded out in the list, per chat (as a document folds out its preview).
const peeking = new Map<string, Set<string>>();
// A plan the human just named in the list: it folds out once it arrives, ready for its tasks.
const named = new Map<string, string>();
const openSubs = new Set<() => void>();

/** Show one plan (a reference to it was clicked); the Tasks tab follows. */
export function showTodoList(panel: string, id: string) {
  openList.set(panel, id);
  openSubs.forEach((f) => f());
}

/** Steps the human wrote, not running by themselves: ticked off by hand like a todo list's. */
const handTicked = (l: Plan) => !l.from && !(l.auto && !l.auto.paused);

const progress = (l: Plan) => ({ done: l.items.filter((x) => x.state === "done").length, total: l.items.length });

function Bar({ done, total }: { done: number; total: number }) {
  return (
    <span className={`todo-bar${total > 0 && done === total ? " full" : ""}`} aria-hidden="true">
      <span style={{ width: total ? `${(done / total) * 100}%` : 0 }} />
    </span>
  );
}

export function who(id: string, members: Member[]) {
  return id === "you" ? tr("todo.you") : "@" + (members.find((m) => m.id === id)?.alias ?? "?");
}

/** Who has a task (or did it): the agent's badge and @name, or 你. */
export function Who({ id, members }: { id: string; members: Member[] }) {
  const m = id === "you" ? undefined : members.find((x) => x.id === id);
  return (
    <span className="task-who">
      {m && <Avatar m={m} size={14} />}
      {who(id, members)}
    </span>
  );
}

/** A plan as an icon: a run of a workflow has the workflow's mark, any other plan a list's (its kind on hover). */
export function KindMark({ kind, run }: { kind?: PlanKind; run?: boolean }) {
  const k = kind ?? "todo";
  const label = run ? tr("todo.kind.run") : tr(`todo.kind.${k}`);
  return (
    <span className={`task-kind-ic k-${run ? "workflow" : "todo"}`} title={label} aria-label={label}>
      <Icon name={run ? "workflow" : "todoList"} size={14} />
    </span>
  );
}

const stored = (key: string, fallback: string) => {
  try {
    return localStorage.getItem(key) ?? fallback;
  } catch {
    return fallback;
  }
};
const store = (key: string, v: string) => {
  try {
    localStorage.setItem(key, v);
  } catch {}
};

/** Double-click to rename. With `onOpen`, a single click opens (the task's card): it waits a
 *  moment so a double-click doesn't open it too. */
function Editable({ text, onSave, className, onOpen, locked }: { text: string; onSave: (t: string) => void; className?: string; onOpen?: () => void; locked?: boolean }) {
  const [editing, setEditing] = useState(false);
  const [v, setV] = useState(text);
  if (!editing)
    return (
      <span
        className={className}
        onClick={
          onOpen &&
          ((e) => {
            if (e.detail !== 1) return;
            const tm = setTimeout(onOpen, locked ? 0 : 230);
            (e.currentTarget as HTMLElement).dataset.tm = String(tm);
          })
        }
        onDoubleClick={(e) => {
          if (locked) return;
          clearTimeout(Number((e.currentTarget as HTMLElement).dataset.tm));
          e.stopPropagation();
          setV(text);
          setEditing(true);
        }}
        title={(onOpen ? text + "\n" : "") + (onOpen ? tr(locked ? "todo.openOnly" : "todo.openHint") : tr("todo.editHint"))}
      >
        {text}
      </span>
    );
  const save = () => {
    setEditing(false);
    if (v.trim() && v.trim() !== text) onSave(v.trim());
  };
  return (
    <input
      className="todo-edit"
      autoFocus
      value={v}
      onChange={(e) => setV(e.target.value)}
      onBlur={save}
      onClick={(e) => e.stopPropagation()}
      onKeyDown={(e) => {
        if (e.nativeEvent.isComposing || e.keyCode === 229) return;
        if (e.key === "Enter") save();
        if (e.key === "Escape") setEditing(false);
      }}
    />
  );
}

/** Type and Enter. With `detach`, a 射後不理 switch beside it, set before typing (it goes off after each add). */
function AddBox({ placeholder, onAdd, detach, focus }: { placeholder: string; onAdd: (t: string, detach: boolean) => void; detach?: boolean; focus?: boolean }) {
  const [v, setV] = useState("");
  const [ff, setFf] = useState(false);
  return (
    <div className="todo-add">
      <input
        className="todo-new"
        autoFocus={focus}
        value={v}
        placeholder={placeholder}
        onChange={(e) => setV(e.target.value)}
        onKeyDown={(e) => {
          if (e.nativeEvent.isComposing || e.keyCode === 229) return;
          if (e.key === "Enter" && v.trim()) (onAdd(v.trim(), ff), setV(""), setFf(false));
        }}
      />
      {detach && (
        <button className={`task-ff-sw shown${ff ? " on" : ""}`} onClick={() => setFf(!ff)} title={tr("task.ffHint")} aria-pressed={ff}>
          {tr("task.ff")}
        </button>
      )}
    </div>
  );
}

// Dragging a row by its grip: it lifts and follows the pointer, an orange line (with what landing
// there means) shows where it would go, and it goes there when let go (Esc: back where it was).
// `slots` are where it may land, in the scrolled list's own coordinates.
// A slot counts only while the pointer is over its `area` (give or take a little): let go anywhere
// else and the task stays where it was.
type Slot = { y: number; label?: string; hot?: Element; noLine?: boolean; area: Element; drop: () => void };
const over = (el: Element, x: number, y: number, pad = 16) => {
  const r = el.getBoundingClientRect();
  return x >= r.left - pad && x <= r.right + pad && y >= r.top - pad && y <= r.bottom + pad;
};
function startDrag(e: React.PointerEvent, slots: () => Slot[]) {
  if (e.button !== 0) return;
  e.preventDefault();
  e.stopPropagation();
  const row = (e.currentTarget as HTMLElement).closest("li")!;
  const box = row.closest<HTMLElement>(".todos")!;
  const r = row.getBoundingClientRect();
  const float = row.cloneNode(true) as HTMLElement;
  float.className += " task-float";
  Object.assign(float.style, { left: `${r.left}px`, top: `${r.top}px`, width: `${r.width}px` });
  document.body.append(float);
  const line = document.createElement("div");
  line.className = "task-drop";
  box.append(line);
  row.classList.add("task-lifted");
  document.body.classList.add("task-dragging");
  const dy = e.clientY - r.top;
  const all = slots();
  let at: Slot | null = null;
  const move = (ev: PointerEvent) => {
    float.style.top = `${ev.clientY - dy}px`;
    const b = box.getBoundingClientRect();
    const y = ev.clientY - b.top + box.scrollTop;
    at = all.filter((s) => over(s.area, ev.clientX, ev.clientY)).reduce<Slot | null>((a, s) => (!a || Math.abs(s.y - y) < Math.abs(a.y - y) ? s : a), null);
    box.querySelectorAll(".task-hot").forEach((x) => x.classList.remove("task-hot"));
    if (!at) {
      line.style.display = "none";
      return;
    }
    line.style.top = `${at.y}px`;
    line.style.display = at.noLine ? "none" : "";
    line.innerHTML = at.label ? `<span>${at.label}</span>` : "";
    at.hot?.classList.add("task-hot");
  };
  const end = (drop: boolean) => {
    window.removeEventListener("pointermove", move);
    window.removeEventListener("pointerup", up);
    window.removeEventListener("keydown", key, true);
    float.remove();
    line.remove();
    row.classList.remove("task-lifted");
    document.body.classList.remove("task-dragging");
    box.querySelectorAll(".task-hot").forEach((x) => x.classList.remove("task-hot"));
    if (drop && at) at.drop();
  };
  const up = () => end(true);
  const key = (ev: KeyboardEvent) => ev.key === "Escape" && (ev.stopPropagation(), end(false));
  window.addEventListener("pointermove", move);
  window.addEventListener("pointerup", up);
  window.addEventListener("keydown", key, true);
  move(e.nativeEvent);
}
const yIn = (el: Element, box: HTMLElement, end = false) => {
  const r = el.getBoundingClientRect();
  return (end ? r.bottom : r.top) - box.getBoundingClientRect().top + box.scrollTop;
};

/** Click once to arm, again to delete. */
function DeleteButton({ onDelete }: { onDelete: () => void }) {
  const [armed, setArmed] = useState(false);
  return (
    <button
      className={`todo-del${armed ? " armed" : ""}`}
      onClick={(e) => (e.stopPropagation(), armed ? onDelete() : setArmed(true))}
      onMouseLeave={() => setArmed(false)}
      title={tr(armed ? "common.confirmDelete" : "common.delete")}
      aria-label={tr("common.delete")}
    >
      {armed ? tr("common.confirmDelete") : <Icon name="close" size={13} />}
    </button>
  );
}

/** A plan folded out in the list: its tasks, one line each (number, state, task, who), a task
 *  opening its card, and a box to add more at the end. The everyday acts are here too: a todo
 *  list's state mark ticks it, a row deletes on hover, and a todo list has its 完成區 at the end.
 *  Ordering, selecting and the graph are in its own view (完整畫面). */
function Peek({ panel, list, members, fresh, query }: { panel: string; list: Plan; members: Member[]; fresh?: boolean; query: string }) {
  const items = list.items.filter((t) => !t.archived && hit(t.text, query));
  const away = list.items.filter((t) => t.archived && hit(t.text, query));
  const [awayOpen, setAwayOpen] = useState(false);
  const lb = labels(list.items);
  const flow = list.kind === "workflow";
  const tick = (t: Task, done: boolean) => send({ t: "todo_tick", panel, list: list.id, ids: [t.id], done });
  const archive = (t: Task, put: boolean) => send({ t: "todo_archive", panel, list: list.id, ids: [t.id], put });
  const remove = (t: Task) => send({ t: "todo_remove", panel, list: list.id, ids: [t.id] });
  const row = (t: Task) => {
    const by = actor(t);
    const mine = t.state === "doing" && t.worker === "you";
    // As in the plan's own view: a todo list's mark is its tick (not while an agent is on it).
    const tickable = (!flow || handTicked(list)) && !t.archived && (t.state === "todo" || t.state === "done" || mine);
    return (
      <li
        key={t.id}
        data-state={t.state}
        // Dragged: this task, as in the plan's own view (not the whole plan, its row's).
        onPointerDown={(e) => (e.stopPropagation(), pin(box.current), startRefDrag(e, panel, { ref: { kind: "todo", id: list.id, item: t.id, title: t.text } }, `${lb[list.items.indexOf(t)]} ${t.text}`))}
        // WebKit reads a press and drag as selecting text, and scrolls the list along.
        onMouseDown={(e) => e.preventDefault()}
        onClick={() => openTodoCard({ panel, list: list.id, item: t.id })} title={tr("todo.peekOpen")}>
        <span className="task-num">{t.archived ? "–" : lb[list.items.indexOf(t)]}</span>
        {tickable ? (
          <button className="task-tick" onClick={(e) => (e.stopPropagation(), tick(t, t.state !== "done"))} title={tr(t.state === "done" ? "task.untickHint" : "task.tickHint")} aria-label={tr(t.state === "done" ? "task.untickHint" : "task.tickHint")}>
            <StateMark t={t} />
          </button>
        ) : (
          <StateMark t={t} />
        )}
        <span className="todo-peek-text">{t.text}</span>
        <Waiting panel={panel} list={list} t={t} />
        {!list.from && t.state === "todo" && !t.archived && <CardRun panel={panel} list={list.id} item={t.id} />}
        {by && <Who id={by} members={members} />}
        <span className="todo-peek-acts" onClick={(e) => e.stopPropagation()}>
          {!flow && (t.archived ? (
            <button className="task-hold" onClick={() => archive(t, false)}>{tr("task.unarchive")}</button>
          ) : t.state === "done" ? (
            <button className="task-hold" onClick={() => archive(t, true)}>{tr("task.archive")}</button>
          ) : null)}
          {t.state !== "doing" && <DeleteButton onDelete={() => remove(t)} />}
        </span>
      </li>
    );
  };
  // A long plan shows about ten lines and scrolls; it opens at its first task not done yet.
  const box = useRef<HTMLUListElement>(null);
  useLayoutEffect(() => {
    const ul = box.current;
    const next = ul?.querySelector<HTMLElement>("li:not([data-state=done])");
    if (ul && next && !query) ul.scrollTop += next.getBoundingClientRect().top - ul.getBoundingClientRect().top - 4;
  }, []);
  return (
    <>
    <ul className="todo-peek" ref={box}>
      {items.map(row)}
    </ul>
    {!flow && away.length > 0 && (
      <div className="todo-peek-away">
        <button className="todo-peek-awayhead" onClick={() => setAwayOpen((o) => !o)} aria-expanded={awayOpen}>
          <Icon name={awayOpen ? "dropdown" : "expand"} size={11} /> {tr("todo.away")} <span className="dim">{away.length}</span>
        </button>
        {awayOpen && <ul className="todo-peek">{away.map(row)}</ul>}
      </div>
    )}
    {!query && <div className="todo-peek-add">
      {!list.from && <AddBox focus={fresh} detach={list.kind === "workflow"} placeholder={tr(items.length ? "todo.addPlaceholder" : "task.firstPlaceholder")} onAdd={(text, detach) => send({ t: "todo_add", panel, list: list.id, text, detach })} />}
    </div>}
    </>
  );
}

/** Keeps a list where it is until the pointer is let go: dragging a task out of it, the engine
 *  would scroll it along toward the pointer (WebKit does, however the drag is started). */
function pin(el: HTMLElement | null) {
  if (!el) return;
  const top = el.scrollTop;
  const hold = () => {
    if (el.scrollTop !== top) el.scrollTop = top;
  };
  const done = () => {
    el.removeEventListener("scroll", hold);
    window.removeEventListener("pointerup", done);
    window.removeEventListener("pointercancel", done);
  };
  el.addEventListener("scroll", hold);
  window.addEventListener("pointerup", done);
  window.addEventListener("pointercancel", done);
}

/** Every word of the search in `text` (any case); no search: yes. */
const hit = (text: string, query: string) => {
  const t = text.toLowerCase();
  return query.toLowerCase().split(/\s+/).filter(Boolean).every((w) => t.includes(w));
};

function Lists({ panel, lists, members, open, query }: { panel: string; lists: Plan[]; members: Member[]; open: (id: string) => void; query: string }) {
  const [shown, setShown] = useState<Set<string>>(() => peeking.get(panel) ?? new Set());
  const fold = (id: string) =>
    setShown((s) => {
      const n = new Set(s);
      if (!n.delete(id)) n.add(id);
      peeking.set(panel, n);
      return n;
    });
  // The plan just named here: folded out, its box taking the first task.
  const [fresh, setFresh] = useState<string | null>(null);
  const known = useRef(new Set(lists.map((l) => l.id)));
  useEffect(() => {
    const made = lists.find((l) => !known.current.has(l.id) && l.name === named.get(panel));
    known.current = new Set(lists.map((l) => l.id));
    if (!made) return;
    named.delete(panel);
    setFresh(made.id);
    setShown((s) => {
      const n = new Set(s).add(made.id);
      peeking.set(panel, n);
      return n;
    });
  }, [lists]);
  // Searching: a plan whose name matches stays as it was; one with matching tasks folds out to
  // show just those.
  const q = query.trim();
  const tasksHit = (l: Plan) => !!q && l.items.some((t) => !t.archived && hit(t.text, q));
  const seen = lists.filter((l) => !q || hit(l.name, q) || tasksHit(l));
  // Three parts: this chat's workflows (each with its runs), the plans written here, the plans done.
  const all = useWorkflows(panel) ?? [];
  const mine = all.filter((w) => w.chats.includes(panel) || w.draft?.chat === panel || lists.some((l) => l.from?.workflow === w.id));
  const mineIds = new Set(mine.map((w) => w.id));
  const plain = seen.filter((l) => !(l.from && mineIds.has(l.from.workflow)));
  const active = plain.filter((l) => !finished(l));
  const done = plain.filter(finished);
  const row = (l: Plan) => {
    const unfolded = shown.has(l.id) || tasksHit(l);
    const p = progress(l);
    const ref: Payload = { ref: { kind: "todo", id: l.id, title: l.name } };
    const stop = stopper(l.items) >= 0;
    return (
      <li key={l.id} className="todo-listrow" onClick={() => fold(l.id)} onPointerDown={(e) => startRefDrag(e, panel, ref, l.name)} aria-expanded={unfolded}>
        <span className="todo-listmain">
          <span className="todo-fold" aria-hidden="true">
            <Icon name={unfolded ? "dropdown" : "expand"} size={12} />
          </span>
          <Editable className="todo-listname" text={l.name} onSave={(name) => send({ t: "todo_list_rename", panel, list: l.id, name })} />
          {stop && <span className="task-stopped-tag">{tr("task.stoppedTag")}</span>}
          <AutoRun panel={panel} list={l} compact />
          <span className="todo-count">
            ({p.done}/{p.total})
          </span>
          <button className="todo-openplan" onClick={(e) => (e.stopPropagation(), open(l.id))} title={tr("todo.openPlan")} aria-label={tr("todo.openPlan")}>
            <Icon name="open" size={13} /> {tr("todo.fullView")}
          </button>
          <QuoteButton panel={panel} p={ref} />
          <DeleteButton onDelete={() => send({ t: "todo_list_remove", panel, list: l.id })} />
        </span>
        <Bar {...p} />
        <Collapse open={unfolded}>
          <div onClick={(e) => e.stopPropagation()} onPointerDown={(e) => e.stopPropagation()}>
            <Peek panel={panel} list={l} members={members} fresh={fresh === l.id} query={tasksHit(l) ? q : ""} />
          </div>
        </Collapse>
      </li>
    );
  };
  const shownWf = mine.filter((w) => !q || hit(w.name, q) || seen.some((l) => l.from?.workflow === w.id));
  return (
    <div className="todos">
      {shownWf.length > 0 && (
        <Fold panel={panel} id="runs" title={tr("todo.partRuns")} icon="workflow" n={shownWf.length} part>
          {shownWf.map((w) => (
            <WorkflowRuns key={w.id} panel={panel} w={w} runs={seen.filter((l) => l.from?.workflow === w.id)} row={row} />
          ))}
        </Fold>
      )}
      <Fold panel={panel} id="plans" title={tr("todo.partPlans")} icon="todoList" n={plain.length} part>
        {lists.length === 0 && <p className="todo-empty">{tr("todo.noLists")}</p>}
        {lists.length > 0 && seen.length === 0 && <p className="todo-empty">{tr("todo.searchNone")}</p>}
        {active.length > 0 && (
          <Fold panel={panel} id="open" title={tr("todo.partOpen")} n={active.length} opened>
            <ul className="todo-lists">{active.map(row)}</ul>
          </Fold>
        )}
        {done.length > 0 && (
          <Fold panel={panel} id="done" title={tr("todo.partDone")} n={done.length}>
            <ul className="todo-lists">{done.map(row)}</ul>
          </Fold>
        )}
      </Fold>
      <NewMenu panel={panel} others={all.filter((w) => !mineIds.has(w.id) && w.version > 0)} />
    </div>
  );
}

/** A plan with every task through (and not running): it goes to the plans done. */
const finished = (l: Plan) => l.items.length > 0 && !l.auto && l.items.every((t) => through(t) || t.archived);

// Which parts of the Tasks tab are folded, per chat.
const folds = new Map<string, Map<string, boolean>>();

/** A part of the Tasks tab, or a part within one: its title folds it (open at first when `opened`, or a top `part`). */
function Fold({ panel, id, title, icon, n, part, opened, children }: { panel: string; id: string; title: string; icon?: IconName; n: number; part?: boolean; opened?: boolean; children: React.ReactNode }) {
  const [open, setOpen] = useState(() => folds.get(panel)?.get(id) ?? (!!part || !!opened));
  const flip = () =>
    setOpen((o) => {
      const m = folds.get(panel) ?? new Map<string, boolean>();
      m.set(id, !o);
      folds.set(panel, m);
      return !o;
    });
  return (
    <section className={part ? "todo-part" : "todo-sub"}>
      <button className={part ? "todo-parttitle" : "todo-parthead todo-partfold"} onClick={flip} aria-expanded={open}>
        <Icon name={open ? "dropdown" : "expand"} size={11} />
        {icon && <Icon name={icon} size={13} />}
        <span>{title}</span>
        <span className="todo-partn">{n}</span>
      </button>
      <Collapse open={open}>{children}</Collapse>
    </section>
  );
}

/** How a run went: through, stopped at a failed task, or still going. */
const outcome = (l: Plan): "ok" | "failed" | "going" => (finished(l) ? "ok" : stopper(l.items) >= 0 ? "failed" : "going");

/** How a workflow's runs went, in words: only what there is (3 through · 1 failed). */
function tally(runs: Plan[]) {
  const n = { ok: 0, failed: 0, going: 0 };
  runs.forEach((l) => n[outcome(l)]++);
  return (["ok", "failed", "going"] as const).filter((k) => n[k] > 0).map((k) => tr(`wf.run.${k}`, { n: n[k] })).join(" · ");
}

/** A workflow's runs as one bar: how many went through, failed, are going. */
function RunsBar({ runs }: { runs: Plan[] }) {
  const n = { ok: 0, failed: 0, going: 0 };
  runs.forEach((l) => n[outcome(l)]++);
  const total = runs.length;
  return (
    <span className="wf-runsbar" aria-hidden="true">
      {(["ok", "failed", "going"] as const).map((k) => n[k] > 0 && <span key={k} className={`r-${k}`} style={{ width: `${(n[k] / total) * 100}%` }} />)}
    </span>
  );
}

/** One of this chat's workflows: run it; its runs below (the ones going always, the rest folded). */
function WorkflowRuns({ panel, w, runs, row }: { panel: string; w: Workflow; runs: Plan[]; row: (l: Plan) => React.ReactNode }) {
  const [past, setPast] = useState(false);
  const going = runs.filter((l) => !finished(l));
  const over = runs.filter(finished);
  // The version on now is counted on its row; every version's runs are apart in 歷次執行.
  const now = runs.filter((l) => l.from?.version === w.version);
  const versions = [...new Set(over.map((l) => l.from?.version ?? 0))].sort((a, b) => b - a);
  return (
    <div className="wf-group">
      <div className="wf-row">
        <button className="wf-name" onClick={() => openWorkflow({ panel, id: w.id })} title={tr("wf.edit")}>
          {w.name}
        </button>
        {w.draft ? <span className="task-tag">{tr("wf.draft")}</span> : <span className="dim">v{w.version}</span>}
        {w.version > 0 && runs.length > 0 && <span className="dim wf-tally">{now.length ? tally(now) : tr("wf.notRunYet")}</span>}
        <span className="wf-sp" />
        <button className="icon-btn" onClick={() => openWorkflow({ panel, id: w.id })} title={tr(w.draft ? "wf.openDraft" : "wf.edit")} aria-label={tr(w.draft ? "wf.openDraft" : "wf.edit")}>
          <Icon name="edit" size={13} />
        </button>
        {!w.draft && (
          <button className="auto-btn" onClick={() => send({ t: "workflow_run", panel, id: w.id })} title={tr("wf.runHint")}>
            <Icon name="play" size={12} /> {tr("wf.run")}
          </button>
        )}
      </div>
      {now.length > 0 && <RunsBar runs={now} />}
      {over.length > 0 && (
        <div className="wf-meta">
          <button className="link-btn wf-past" onClick={() => setPast((o) => !o)} aria-expanded={past}>
            <Icon name={past ? "dropdown" : "expand"} size={11} /> {tr("wf.pastRuns", { n: over.length })}
          </button>
        </div>
      )}
      {going.length > 0 && <ul className="todo-lists wf-runs">{going.map(row)}</ul>}
      <Collapse open={past}>
        {versions.map((v) => {
          const of = over.filter((l) => (l.from?.version ?? 0) === v);
          return (
            <div key={v} className="wf-version">
              <div className="wf-vhead">
                <b>v{v}</b>
                <span className="dim">{tally(runs.filter((l) => (l.from?.version ?? 0) === v))}</span>
              </div>
              <ul className="todo-lists wf-runs">{of.map(row)}</ul>
            </div>
          );
        })}
      </Collapse>
    </div>
  );
}

/** The one way to add: a plan (its name next), a workflow (the editor), or a run of another workflow. */
function NewMenu({ panel, others }: { panel: string; others: Workflow[] }) {
  const [what, setWhat] = useState<null | "menu" | "plan" | "run">(null);
  if (what === "plan")
    return (
      <div className="task-new">
        <AddBox focus placeholder={tr("todo.newList")} onAdd={(name) => (named.set(panel, name), send({ t: "todo_list_create", panel, name, kind: "workflow" }), setWhat(null))} />
        <p className="task-new-hint">{tr("todo.newHintSteps")}</p>
      </div>
    );
  return (
    <div className="task-add">
      <button className="link-btn" onClick={() => setWhat(what ? null : "menu")} aria-expanded={!!what}>
        <Icon name="add" size={12} /> {tr("todo.add")}
      </button>
      {what === "menu" && (
        <div className="task-addmenu">
          <button onClick={() => setWhat("plan")}>
            <Icon name="todoList" size={13} /> <b>{tr("todo.addPlan")}</b> <span>{tr("todo.addPlanHint")}</span>
          </button>
          <button onClick={() => (openWorkflow({ panel }), setWhat(null))}>
            <Icon name="workflow" size={13} /> <b>{tr("wf.new")}</b> <span>{tr("todo.addWorkflowHint")}</span>
          </button>
          <button onClick={() => setWhat("run")} disabled={!others.length}>
            <Icon name="play" size={13} /> <b>{tr("wf.startOther")}</b> <span>{others.length ? tr("todo.addRunHint") : tr("wf.none")}</span>
          </button>
        </div>
      )}
      {what === "run" && (
        <div className="task-addmenu">
          {others.map((w) => (
            <div key={w.id} className="wf-row">
              <Icon name="workflow" size={13} />
              <button className="wf-name" onClick={() => openWorkflow({ panel, id: w.id })}>
                {w.name}
              </button>
              <span className="dim">{w.scope === "shared" ? tr("wf.shared") : `v${w.version}`}</span>
              <span className="wf-sp" />
              <button className="auto-btn" onClick={() => (send({ t: "workflow_run", panel, id: w.id }), setWhat(null))}>
                <Icon name="play" size={12} /> {tr("wf.run")}
              </button>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}

const STATE_ICON: Record<string, IconName> = { todo: "taskTodo", doing: "busy", done: "taskDone", failed: "taskFailed", ignored: "taskIgnored", waiting: "ask" };

/** Running by itself: Recursion hands the plan's tasks out and wakes the agents. Start, pause,
 *  and why it is paused or waiting. */
function AutoRun({ panel, list, compact }: { panel: string; list: Plan; compact?: boolean }) {
  const a = list.auto;
  const running = !!a && !a.paused;
  const left = list.items.some((t) => !t.archived && t.state !== "done" && !(t.state === "failed" && t.ignored));
  if (!a && !left) return null;
  return (
    <span className={`auto-run${compact ? " compact" : ""}`} onClick={(e) => e.stopPropagation()} onPointerDown={(e) => e.stopPropagation()}>
      {/* Held by the switch for everything: said everywhere, with the way out right here. */}
      {running && a?.held && (
        <>
          <span className="auto-tag held">{tr("auto.heldTag")}</span>
          <button className="auto-btn" onClick={() => send({ t: "auto_off", off: false })} title={tr("au.switchOffHint")}>
            <Icon name="auto" size={12} /> {tr("au.on")}
          </button>
        </>
      )}
      {/* Folded in the list: a mark, the reason on hover; in the plan's own view, said in full. */}
      {running && <span className={`auto-tag${a?.why ? " held" : ""}`} title={a?.why || tr("auto.running")}><Icon name="auto" size={11} />{!compact && ` ${tr("auto.running")}`}</span>}
      {running && a?.why && !a.held && !compact && <span className="auto-why" title={a.why}>{a.why}</span>}
      {a?.paused && <span className="auto-tag off" title={a.why || undefined}>{tr("auto.pausedTag")}{a.why && !compact ? ` · ${a.why}` : ""}</span>}
      {left && (
        <button className="auto-btn" onClick={() => send({ t: "plan_auto", panel, list: list.id, on: !running })} title={tr(running ? "auto.pauseHint" : "auto.startHint")}>
          <Icon name={running ? "stop" : "auto"} size={12} /> {tr(running ? "auto.pause" : "auto.start")}
        </button>
      )}
    </span>
  );
}

/** A task waiting for the human: what for, and handing it out again. */
function Waiting({ panel, list, t }: { panel: string; list: Plan; t: Task }) {
  if (t.state !== "waiting") return null;
  return (
    <span className="task-wait" onClick={(e) => e.stopPropagation()} onPointerDown={(e) => e.stopPropagation()}>
      <span className="task-tag" title={t.wait}>{t.wait || tr("task.state.waiting")}</span>
      {t.log?.[t.log.length - 1]?.what === "allow" ? (
        <button className="task-hold" onClick={() => send({ t: "plan_check_allow", panel, list: list.id, id: t.id })} title={tr("auto.allowHint")}>{tr("auto.allow")}</button>
      ) : (
        <button className="task-hold" onClick={() => send({ t: "plan_task_resume", panel, list: list.id, id: t.id })} title={tr("auto.resumeHint")}>{tr("auto.resume")}</button>
      )}
    </span>
  );
}
function StateMark({ t }: { t: Task }) {
  const s = t.state === "failed" && t.ignored ? "ignored" : t.state;
  return (
    <span className={`task-st s-${s}`} aria-label={tr(`task.state.${s}`)} title={tr(`task.state.${s}`)}>
      <Icon name={STATE_ICON[s]} size={15} />
    </span>
  );
}

function PlanView({ panel, list, members, back }: { panel: string; list: Plan; members: Member[]; back: () => void }) {
  const [picked, setPicked] = useState<Set<string>>(new Set());
  // Picking (as on iOS): 選取 shows each task's checkbox, and what can be done to the picked ones.
  const [selecting, setSelecting] = useState(false);
  const endSelect = () => (setSelecting(false), setPicked(new Set()));
  useEffect(() => {
    if (!selecting) return;
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && !document.querySelector(".todo-card") && (e.stopPropagation(), endSelect());
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [selecting]);
  const [chosen, setView] = useState(() => stored("recursion.tasks.view", "list"));
  const items = list.items;
  // What was picked and is gone (deleted, by anyone) stops being picked.
  useEffect(() => setPicked((p) => new Set([...p].filter((id) => items.some((t) => t.id === id)))), [items]);
  const st = steps(items);
  const lb = labels(items);
  const stop = stopper(items);
  const p = progress(list);
  const ids = [...picked];
  const pickedTasks = items.filter((t) => picked.has(t.id));
  const waiting = pickedTasks.filter((t) => t.state === "todo");
  // (What's put away is in no step.)
  const inGroup = pickedTasks.some((t) => (st.find((s) => s.includes(items.indexOf(t)))?.length ?? 0) > 1);
  const flow = list.kind === "workflow";
  // A todo list is a straight line: no graph for it.
  const view = flow ? chosen : "list";
  const open = openStep(items, st);
  // A workflow is arranged until anything starts; a todo list's tasks not started, any time.
  const begun = items.some((t) => t.state !== "todo" || (t.log ?? []).length > 0);
  const active = items.filter((t) => !t.archived);
  const away = items.filter((t) => t.archived);
  const firstOpen = (() => {
    const i = active.findIndex((t) => t.state === "todo");
    return i < 0 ? active.length : i;
  })();
  const update = (t: Task, patch: { text?: string; detach?: boolean }) => send({ t: "todo_update", panel, list: list.id, id: t.id, ...patch });
  const tick = (t: Task, done: boolean) => send({ t: "todo_tick", panel, list: list.id, ids: [t.id], done });
  const archive = (ids: string[], put: boolean, index?: number) => send({ t: "todo_archive", panel, list: list.id, ids, put, index });
  const hold = (t: Task, on: boolean) => send({ t: "todo_hold", panel, list: list.id, id: t.id, on });
  const box = (el: Element) => el.closest<HTMLElement>(".todos")!;
  // Where a dragged task may land: a todo list's, between rows below the ones started (one not
  // started, or one taken out of the 完成區) and into the 完成區; a workflow's, between steps (a
  // step of its own) or among a group's rows (joining it).
  const todoSlots = (t: Task, el: Element) => () => {
    const b = box(el);
    const rows = [...b.querySelectorAll(".task-steps li[data-task]")];
    const from = active.indexOf(t);
    const out: Slot[] = [];
    const list = b.querySelector(".task-steps")!;
    const to = (i: number) => (t.archived ? () => archive([t.id], false, i) : () => send({ t: "todo_move", panel, list: list.id, id: t.id, index: from >= 0 && i > from ? i - 1 : i }));
    if (t.state === "todo" || t.archived) {
      const low = t.state === "todo" ? firstOpen : 0;
      rows.forEach((li, i) => i >= low && out.push({ y: yIn(li, b) - 1, area: list, drop: to(i) }));
      out.push(rows.length ? { y: yIn(rows[rows.length - 1], b, true) + 1, area: list, drop: to(rows.length) } : { y: yIn(list, b), area: list, drop: to(0) });
    }
    const zone = b.querySelector(".task-away");
    // Into the 完成區: it goes at its end, so the whole zone lights up instead of a line.
    if (zone && !t.archived) out.push({ y: yIn(zone, b) + 14, hot: zone, noLine: true, area: zone, drop: () => archive([t.id], true) });
    return out;
  };
  const flowSlots = (t: Task, el: Element) => () => {
    const b = box(el);
    const place = (step: number, into?: number) => () => send({ t: "todo_place", panel, list: list.id, id: t.id, step, into });
    const boxes = [...b.querySelectorAll(".task-step")];
    const area = b.querySelector(".task-steps")!;
    const out: Slot[] = [];
    boxes.forEach((s, si) => {
      out.push({ y: yIn(s, b) - 4, label: tr("task.dragOwn"), area, drop: place(si) });
      if (st[si].length > 1) {
        const rows = [...s.querySelectorAll("li[data-task]")];
        rows.forEach((li, k) => out.push({ y: yIn(li, b), label: tr("task.dragJoin"), hot: s, area, drop: place(si, k) }));
        out.push({ y: yIn(rows[rows.length - 1], b, true), label: tr("task.dragJoin"), hot: s, area, drop: place(si, rows.length) });
      }
    });
    if (boxes.length) out.push({ y: yIn(boxes[boxes.length - 1], b, true) + 4, label: tr("task.dragOwn"), area, drop: place(st.length) });
    return out;
  };
  const act = (t: "todo_group" | "todo_ungroup" | "todo_remove", which = ids) => (send({ t, panel, list: list.id, ids: which }), setPicked(new Set()));
  const card = (t: Task) => () => openTodoCard({ panel, list: list.id, item: t.id });
  const pick = (id: string) =>
    setPicked((p) => {
      const n = new Set(p);
      if (!n.delete(id)) n.add(id);
      return n;
    });
  const choose = (v: string) => (setView(v), store("recursion.tasks.view", v));

  const row = (t: Task, i: number) => {
    const ref: Payload = { ref: { kind: "todo", id: list.id, item: t.id, title: t.text } };
    const mine = t.state === "doing" && t.worker === "you";
    const by = mine ? undefined : actor(t);
    const movable = flow ? t.state === "todo" && !begun : t.state !== "doing";
    return (
      <li key={t.id} data-task={t.id} className={`todo task st-${t.state}${picked.has(t.id) ? " picked" : ""}`} onPointerDown={(e) => startRefDrag(e, panel, ref, `${lb[i]} ${t.text}`)}>
        {movable ? (
          <span className="todo-grip" onPointerDown={(e) => startDrag(e, flow ? flowSlots(t, e.currentTarget) : todoSlots(t, e.currentTarget))} title={tr("task.dragHint")} aria-label={tr("task.dragHint")}>
            <Icon name="grip" />
          </span>
        ) : (
          <span className="todo-grip off" />
        )}
        {selecting && <input type="checkbox" checked={picked.has(t.id)} onChange={() => pick(t.id)} aria-label={tr("task.pick")} />}
        <span className="todo-num">{t.archived ? "–" : lb[i]}</span>
        {/* A todo list's state mark is its tick: click it to mark the task done, or back. */}
        {(!flow || handTicked(list)) && !t.archived && (t.state === "todo" || t.state === "done" || mine) ? (
          <button className="task-tick" onClick={() => tick(t, t.state !== "done")} title={tr(t.state === "done" ? "task.untickHint" : "task.tickHint")} aria-label={tr(t.state === "done" ? "task.untickHint" : "task.tickHint")}>
            <StateMark t={t} />
          </button>
        ) : (
          <StateMark t={t} />
        )}
        <Editable className="todo-text" text={t.text} onSave={(text) => update(t, { text })} onOpen={card(t)} locked={t.state !== "todo"} />
        {t.state === "failed" &&
          (t.ignored ? (
            <span className="task-tag" title={t.ignored.why || undefined}>
              {tr("task.ignoredBy", { who: who(t.ignored.by, members) })}
            </span>
          ) : (
            <button className="task-ignore" onClick={() => send({ t: "todo_ignore", panel, list: list.id, id: t.id })} title={tr("task.ignoreHint")}>
              {tr("task.ignore")}
            </button>
          ))}
        <Waiting panel={panel} list={list} t={t} />
        {!flow && !t.archived && t.state === "todo" && st.findIndex((s) => s.includes(i)) > open && <span className="task-who">{tr("task.waitFor", { n: open + 1 })}</span>}
        {mine ? (
          <>
            {flow && (
              <button className="task-hold shown" onClick={() => tick(t, true)} title={tr("task.markDoneHint")}>
                {tr("task.markDone")}
              </button>
            )}
            <button className="task-hold on" onClick={() => hold(t, false)} title={tr("task.youOnHint")}>
              {tr("task.youOn")}
            </button>
          </>
        ) : null}
        {flow && t.state === "todo" && t.detach && (
          <button className="task-ff-sw on" onClick={() => update(t, { detach: false })} title={tr("task.ffOffHint")} aria-pressed>
            {tr("task.ff")}
          </button>
        )}
        {flow && t.state !== "todo" && t.detach && <span className="task-ff">{tr("task.ff")}</span>}
        {by && <Who id={by} members={members} />}
        <span className="task-acts">
          {t.state === "todo" && !t.archived && (
            <button className="task-hold" onClick={() => hold(t, true)} title={tr("task.holdHint")}>
              {tr("task.hold")}
            </button>
          )}
          {flow && t.state === "todo" && !t.detach && (
            <button className="task-ff-sw" onClick={() => update(t, { detach: true })} title={tr("task.ffHint")} aria-pressed={false}>
              {tr("task.ff")}
            </button>
          )}
          <QuoteButton panel={panel} p={ref} />
          {t.state !== "doing" && <DeleteButton onDelete={() => act("todo_remove", [t.id])} />}
        </span>
      </li>
    );
  };

  return (
    <div className="todos">
      {/* Back to every plan, a line of its own above this one's title. */}
      <button className="todo-back" onClick={back}>
        ‹ {tr("todo.allLists")}
      </button>
      <div className="todo-head">
        <KindMark kind={list.kind} run={!!list.from} />
        <Editable className="todo-listname" text={list.name} onSave={(name) => send({ t: "todo_list_rename", panel, list: list.id, name })} />
        <span className="todo-count">
          ({p.done}/{p.total})
        </span>
        <AutoRun panel={panel} list={list} />
        {!list.from && items.length > 0 && (
          <button className="task-select" onClick={() => openWorkflow({ panel, seed: { name: list.name, steps: stepsOf(items, st) } })} title={tr("wf.fromPlanHint")}>
            {tr("wf.fromPlan")}
          </button>
        )}
        {view === "list" && items.length > 0 && (
          <button className={`task-select${selecting ? " on" : ""}`} onClick={() => (selecting ? endSelect() : setSelecting(true))}>
            {tr(selecting ? "task.selectEnd" : "task.select")}
          </button>
        )}
        {flow && <span className="task-seg" role="radiogroup" aria-label={tr("task.view")}>
          {(["list", "graph"] as const).map((v) => (
            <button key={v} role="radio" aria-checked={view === v} className={view === v ? "on" : ""} onClick={() => choose(v)}>
              {tr(`task.view.${v}`)}
            </button>
          ))}
        </span>}
      </div>
      <Bar {...p} />
      {stop >= 0 && (
        <div className="task-stop">
          <b>{tr("task.stoppedAt", { n: st.findIndex((s) => s.includes(stop)) + 1 })}</b>
          {tr("task.stoppedWhy", { task: `${lb[stop]}「${items[stop].text}」` })}
        </div>
      )}
      {view === "graph" ? (
        <TaskGraph panel={panel} list={list} members={members} />
      ) : (
        <>
          {selecting && (
            <div className="task-selbar">
              <span>{picked.size ? tr("task.picked", { n: picked.size }) : tr("task.pickSome")}</span>
              {flow ? <>
              <button onClick={() => act("todo_group")} disabled={picked.size < 2}>
                {tr("task.group")}
              </button>
              <button
                onClick={() => {
                  const on = !waiting.every((t) => t.detach);
                  waiting.forEach((t) => update(t, { detach: on }));
                  setPicked(new Set());
                }}
                disabled={!waiting.length}
                title={waiting.length ? undefined : tr("task.ffLocked")}
              >
                {tr(waiting.length && waiting.every((t) => t.detach) ? "task.ffOff" : "task.ff")}
              </button>
              <button onClick={() => act("todo_ungroup")} disabled={!inGroup}>
                {tr("task.ungroup")}
              </button>
              </> : <>
                <button onClick={() => (send({ t: "todo_tick", panel, list: list.id, ids: pickedTasks.filter((t) => t.state !== "done").map((t) => t.id), done: true }), setPicked(new Set()))} disabled={!pickedTasks.some((t) => t.state !== "done" && !(t.state === "doing" && t.worker !== "you"))}>
                  {tr("task.markDoneMany")}
                </button>
                <button onClick={() => (send({ t: "todo_tick", panel, list: list.id, ids: pickedTasks.filter((t) => t.state === "done").map((t) => t.id), done: false }), setPicked(new Set()))} disabled={!pickedTasks.some((t) => t.state === "done")}>
                  {tr("task.markUndone")}
                </button>
                <button onClick={() => (archive(pickedTasks.filter((t) => !t.archived).map((t) => t.id), true), setPicked(new Set()))} disabled={!pickedTasks.some((t) => !t.archived)}>
                  {tr("task.archive")}
                </button>
                {pickedTasks.some((t) => t.archived) && (
                  <button onClick={() => (archive(pickedTasks.filter((t) => t.archived).map((t) => t.id), false), setPicked(new Set()))}>{tr("task.unarchive")}</button>
                )}
              </>}
              <button className="danger" onClick={() => act("todo_remove")} disabled={!pickedTasks.some((t) => t.state !== "doing")} title={tr("task.deleteHint")}>
                {tr("common.delete")}
              </button>
            </div>
          )}
          {items.length === 0 && (
            <div className="task-empty">
              <b>{tr("task.emptyTitle")}</b>
              {tr(flow ? "task.emptyHint" : "task.emptyHintTodo")}
            </div>
          )}
          <div className="task-steps">
            {st.map((s, si) =>
              s.length > 1 ? (
                <div key={items[s[0]].id} className="task-step group">
                  <div className="task-ghead">
                    <b>{si + 1}</b>
                    <span className="task-par">{tr("task.parallel")}</span>
                    {tr("task.together", { n: s.length })}
                  </div>
                  <ul>{s.map((i) => row(items[i], i))}</ul>
                </div>
              ) : (
                <div key={items[s[0]].id} className="task-step">
                  <ul>{row(items[s[0]], s[0])}</ul>
                </div>
              ),
            )}
          </div>
          {!list.from && <AddBox detach={flow} placeholder={tr(items.length ? "todo.addPlaceholder" : "task.firstPlaceholder")} onAdd={(text, detach) => send({ t: "todo_add", panel, list: list.id, text, detach })} />}
          {!flow && (
            <div className="task-away">
              <h4>
                {tr("todo.away")} <span className="dim">{away.length || ""}</span>
              </h4>
              {away.length === 0 ? <p className="todo-empty">{tr("todo.awayHint")}</p> : <ul>{away.map((t) => row(t, items.indexOf(t)))}</ul>}
            </div>
          )}
        </>
      )}
    </div>
  );
}

// The graph: steps from left to right (or top to bottom), a step of several as a box, their
// tasks stacked across the flow. Click a card for its details.
const W = 172,
  NH = 70,
  GAP = 12,
  PAD = 12,
  HEAD = 34,
  STEP = 58;
// Theme tokens (styles.css), so the graph follows light and dark; set as style, where var() works.
const BORDER: Record<string, string> = { done: "var(--ok)", doing: "var(--or)", todo: "var(--line-strong)", failed: "var(--err)", ignored: "var(--dim-2)" };
const FF = "var(--blue)";
// How wide text of `size` px is, near enough: CJK about the size, the rest about 0.57 of it.
const width = (s: string, size: number) => [...s].reduce((w, c) => w + (c.charCodeAt(0) > 0x2e80 ? size : size * 0.57), 0);
// A title cut to fit a card.
function fit(s: string, px: number) {
  for (let i = s.length; i > 0; i--) if (width(s.slice(0, i), 13) <= px) return i === s.length ? s : s.slice(0, i) + "…";
  return "…";
}

function TaskGraph({ panel, list, members }: { panel: string; list: Plan; members: Member[] }) {
  const [dir, setDir] = useState(() => stored("recursion.tasks.dir", "lr"));
  const items = list.items;
  const st = steps(items);
  const lb = labels(items);
  if (!items.length) return <p className="todo-empty">{tr("task.emptyTitle")}</p>;
  const lr = dir === "lr";
  // Each step's box: along the flow one card deep; across, its tasks side by side.
  const size = st.map((s) => {
    const n = s.length,
      g = n > 1;
    return lr ? { w: g ? W + PAD * 2 : W, h: g ? HEAD + n * NH + (n - 1) * GAP + PAD : NH, g } : { w: g ? n * W + (n - 1) * GAP + PAD * 2 : W, h: g ? HEAD + NH + PAD : NH, g };
  });
  const cross = Math.max(...size.map((z) => (lr ? z.h : z.w))) + 40;
  let at = 20;
  const box = size.map((z) => {
    const b = lr ? { x: at, y: (cross - z.h) / 2 } : { x: (cross - z.w) / 2, y: at };
    at += (lr ? z.w : z.h) + STEP;
    return { ...z, ...b };
  });
  const gw = lr ? at - STEP + 20 : cross,
    gh = lr ? cross : at - STEP + 20;
  const pill: Record<string, [string, string]> = {
    done: [tr("task.state.done"), "var(--ok)"],
    doing: [tr("task.state.doing"), "var(--or)"],
    todo: [tr("task.state.todo"), "var(--sel)"],
    failed: [tr("task.state.failed"), "var(--err)"],
    ignored: [tr("task.state.ignored"), "var(--faint)"],
  };
  const pick = (v: string) => (setDir(v), store("recursion.tasks.dir", v));
  return (
    <div className="task-graph">
      <span className="task-seg" role="radiogroup" aria-label={tr("task.dir")}>
        {(["lr", "tb"] as const).map((v) => (
          <button key={v} role="radio" aria-checked={dir === v} className={dir === v ? "on" : ""} onClick={() => pick(v)}>
            {tr(`task.dir.${v}`)}
          </button>
        ))}
      </span>
      <div className="task-graph-scroll">
        <svg width={gw} height={gh} viewBox={`0 0 ${gw} ${gh}`}>
          {st.slice(0, -1).map((s, si) => {
            const b = box[si],
              n = box[si + 1],
              m = cross / 2;
            const ff = s.length === 1 && items[s[0]].detach;
            return (
              <g key={`e${si}`}>
                <path d={lr ? `M${b.x + b.w},${m} H${n.x}` : `M${m},${b.y + b.h} V${n.y}`} style={{ stroke: ff ? FF : "var(--dim-2)" }} strokeWidth={1.4} strokeDasharray={ff ? "5 4" : undefined} fill="none" />
                <circle cx={lr ? n.x : m} cy={lr ? m : n.y} r={3} style={{ fill: "var(--fg-2)" }} />
              </g>
            );
          })}
          {st.map((s, si) => {
            const b = box[si];
            return (
              <g key={items[s[0]].id}>
                {b.g && (
                  <>
                    <rect x={b.x} y={b.y} width={b.w} height={b.h} rx={8} style={{ fill: "color-mix(in srgb, var(--fg) 2%, transparent)", stroke: "var(--line-strong)" }} />
                    <text x={b.x + 12} y={b.y + 22} style={{ fill: "var(--fg)" }} fontSize={13} fontWeight={700}>
                      {si + 1} · {tr("task.parallel")}
                    </text>
                    <text x={b.x + b.w - 12} y={b.y + 22} style={{ fill: "var(--blue)" }} fontSize={11} textAnchor="end">
                      - {s.length} tasks
                    </text>
                  </>
                )}
                {s.map((i, k) => {
                  const t = items[i];
                  const x = b.g ? b.x + PAD + (lr ? 0 : k * (W + GAP)) : b.x;
                  const y = b.g ? b.y + HEAD + (lr ? k * (NH + GAP) : 0) : b.y;
                  const st = t.state === "failed" && t.ignored ? "ignored" : t.state;
                  const [pl, pc] = pill[st];
                  const by = actor(t);
                  const border = st === "failed" ? BORDER.failed : t.detach ? FF : BORDER[st];
                  return (
                    <g key={t.id} className="task-node" transform={`translate(${x},${y})`} onClick={() => openTodoCard({ panel, list: list.id, item: t.id })}>
                      {t.state === "doing" && <rect className="task-breathe" x={-2} y={-2} width={W + 4} height={NH + 4} rx={8} fill="none" style={{ stroke: "var(--or)" }} />}
                      <rect width={W} height={NH} rx={6} style={{ fill: "var(--side)", stroke: border }} strokeWidth={1.5} strokeDasharray={t.detach ? "5 4" : undefined} />
                      <text x={12} y={21} style={{ fill: "var(--fg)" }} fontSize={13} fontWeight={700}>
                        {fit(t.text, W - 54)}
                        <title>{t.text}</title>
                      </text>
                      <text x={W - 10} y={21} style={{ fill: "var(--dim-2)" }} fontSize={10.5} textAnchor="end" fontFamily="var(--mono)">
                        {lb[i]}
                      </text>
                      {by && (
                        <text x={12} y={38} style={{ fill: "var(--dim)" }} fontSize={11.5}>
                          {who(by, members)}
                        </text>
                      )}
                      <g transform={`translate(12,${by ? 44 : 32})`}>
                        <rect width={Math.round(width(pl, 11)) + 20} height={19} rx={9.5} style={{ fill: pc }} />
                        <text x={10} y={13.5} style={{ fill: t.state === "todo" ? "var(--fg-2)" : "var(--on-accent)" }} fontSize={11} fontWeight={600}>
                          {pl}
                        </text>
                      </g>
                    </g>
                  );
                })}
              </g>
            );
          })}
        </svg>
      </div>
    </div>
  );
}

/** The Tasks tab: every plan, or the one that's open. */
export function TodoPane({ panel, query = "" }: { panel: string; query?: string }) {
  const ws = useWorkspace(panel);
  const [open, setOpen] = useState<string | null>(openList.get(panel) ?? null);
  useEffect(() => {
    const f = () => setOpen(openList.get(panel) ?? null);
    openSubs.add(f);
    return () => void openSubs.delete(f);
  }, [panel]);
  const go = (id: string | null) => {
    if (id) openList.set(panel, id);
    else openList.delete(panel);
    setOpen(id);
  };
  if (!ws) return null;
  const lists = ws.todo_lists ?? [];
  const list = open ? lists.find((l) => l.id === open) : undefined;
  return list ? <PlanView key={list.id} panel={panel} list={list} members={ws.members} back={() => go(null)} /> : <Lists panel={panel} lists={lists} members={ws.members} open={go} query={query} />;
}
