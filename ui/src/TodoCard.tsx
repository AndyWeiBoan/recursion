// A task's card, floating above everything: what it's for, how, what to look at, what came of it
// (Markdown each), its state, why it failed, and what happened to it (each line shows its message
// in the chat). Opened by clicking the task; moved by its title bar and resized by its corner grip
// (both remembered); the human edits it here, agents with `task_write` and `task_done`. Links
// open; right-click one to copy it.
import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { createPortal } from "react-dom";
import { overlay } from "./browsers";
import { copyText } from "./clipboard";
import { openExternal, send, toast, useWorkspace } from "./client";
import { t as tr } from "./i18n";
import { renderMarkdown, toolName } from "./WorkspaceView";
import { Icon } from "./icons";
import { actor, labels, steps } from "./tasks";
import { showInChat } from "./ThreadDrawer";
import { who, Who } from "./Todos";
import { AskBox, Mark, openSwarm, swarmPlans, whoOf } from "./Swarm";

type Open = { panel: string; list: string; item: string };
let open: Open | null = null;
const subs = new Set<() => void>();

export function openTodoCard(o: Open | null) {
  open = o;
  subs.forEach((f) => f());
}

const useOpen = () =>
  useSyncExternalStore(
    (f) => (subs.add(f), () => subs.delete(f)),
    () => open,
  );

type Place = { x: number; y: number; w: number; h: number };
// Not too big (a long card scrolls inside), and on screen however the window changed since.
const MAX_W = 720,
  MAX_H = 600;
const fit = (p: Place): Place => {
  const w = Math.min(Math.max(p.w, 280), MAX_W, window.innerWidth - 16);
  const h = Math.min(Math.max(p.h, 180), MAX_H, window.innerHeight - 16);
  return { w, h, x: Math.min(Math.max(p.x, 8), window.innerWidth - w - 8), y: Math.min(Math.max(p.y, 8), window.innerHeight - h - 8) };
};

/** A floating card's place: moved by its title bar (`drag`), resized by its corner grip
 *  (`resize`), both remembered under `key`. Shared by the todo cards and the guidance-file
 *  previews. */
export function useCardPlace(key: string) {
  const [place, setPlace] = useState<Place>(() => {
    try {
      const p = JSON.parse(localStorage.getItem(key) ?? "null");
      if (p && [p.x, p.y, p.w, p.h].every(Number.isFinite)) return fit(p);
    } catch {}
    return fit({ x: Math.max(16, window.innerWidth / 2 - 190), y: 80, w: 380, h: 300 });
  });
  const follow = (cls: string, to: (ev: PointerEvent) => Place) => {
    let last = place;
    const move = (ev: PointerEvent) => setPlace((last = to(ev)));
    const up = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
      document.body.classList.remove(cls);
      try {
        localStorage.setItem(key, JSON.stringify(last));
      } catch {}
    };
    document.body.classList.add(cls);
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
  };
  const drag = (e: React.PointerEvent) => {
    if (e.button !== 0 || (e.target as HTMLElement).closest("button")) return;
    e.preventDefault();
    const x0 = e.clientX - place.x,
      y0 = e.clientY - place.y;
    follow("card-dragging", (ev) => fit({ ...place, x: ev.clientX - x0, y: ev.clientY - y0 }));
  };
  // Our own corner grip: CSS `resize` does nothing in macOS's WebView, whose scrolling body
  // covers the corner. Growing stops at the window's edge rather than moving the card.
  const resize = (e: React.PointerEvent) => {
    if (e.button !== 0) return;
    e.preventDefault();
    e.stopPropagation();
    const x0 = e.clientX - place.w,
      y0 = e.clientY - place.h;
    follow("card-resizing", (ev) => ({
      ...place,
      w: Math.min(Math.max(ev.clientX - x0, 280), MAX_W, window.innerWidth - place.x - 8),
      h: Math.min(Math.max(ev.clientY - y0, 180), MAX_H, window.innerHeight - place.y - 8),
    }));
  };
  return { place, drag, resize };
}

/** The open card, if any. Mounted once, at the top of the app. */
export function TodoCardLayer() {
  const o = useOpen();
  return o ? <TodoCard key={`${o.list}/${o.item}`} {...o} /> : null;
}

type Parts = { goal: string; note: string; refs: string; result: string };
// The card's parts, in order: what for, how, what to look at, what came of it.
const PARTS = ["goal", "note", "refs", "result"] as const;

function TodoCard({ panel, list, item }: Open) {
  const ws = useWorkspace(panel);
  const l = ws?.todo_lists?.find((x) => x.id === list);
  const todo = l?.items.find((x) => x.id === item);
  const { place, drag, resize } = useCardPlace("recursion.todoCard");
  const [editing, setEditing] = useState<Parts | null>(null);
  const [link, setLink] = useState<{ x: number; y: number; href: string } | null>(null);
  const card = useRef<HTMLDivElement>(null);
  const close = () => openTodoCard(null);

  // Opened from Home's 任務, its chat may not be loaded in this window: ask for it.
  useEffect(() => {
    if (!ws) send({ t: "ws_attach", panel });
  }, [panel]);
  // Browser panels are drawn above the page: hide them while the card is up.
  useEffect(() => overlay(), []);
  // The task went away (deleted here or by someone else).
  useEffect(() => {
    if (ws && !todo) close();
  }, [ws, todo]);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.isComposing) return;
      e.stopPropagation();
      if (link) setLink(null);
      else if (editing !== null) setEditing(null);
      else close();
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [editing, link]);
  if (!todo || !l || !ws) return null;

  const parts: Parts = { goal: todo.goal ?? "", note: todo.note ?? "", refs: todo.refs ?? "", result: todo.result ?? "" };
  const markdown = PARTS.filter((k) => parts[k]).map((k) => `## ${tr(`task.part.${k}`)}\n\n${parts[k]}`).join("\n\n");
  const save = () => {
    if (editing === null) return;
    send({ t: "todo_update", panel, list, id: item, ...editing });
    setEditing(null);
  };
  const copy = () => void copyText(markdown).then((ok) => toast(ok ? tr("todoCard.copied") : tr("code.copyFailed"), ok));
  const st = steps(l.items);
  const i = l.items.indexOf(todo);
  const si = st.findIndex((s) => s.includes(i));
  const label = labels(l.items)[i] || "–";
  const by = actor(todo);
  // (What's put away is in no step.)
  const order = todo.archived
    ? tr("task.isAway")
    : l.kind === "workflow" ? tr(si > 0 ? "task.after" : "task.first", { n: si }) + tr(todo.detach ? "task.notWaited" : "task.waited") : tr(si > 0 ? "task.afterItem" : "task.first", { n: si });
  const process = ws.messages.filter((m) => m.run?.task === item);
  // A swarm's task: what its workers said is in the plan's window, not here.
  const swarm = swarmPlans(ws).some((x) => x.id === list);
  // A branch ended its run here as failed: it reads failed; a step skipped reads skipped.
  const endedHere = !!l.ended && !l.ended.ok && l.ended.at_step === label;
  const stateKey = endedHere ? "failed" : todo.state === "done" && todo.skipped ? "ignored" : todo.state === "failed" && todo.ignored ? "ignored" : todo.state;
  const stateWords = endedHere ? tr("task.state.endedRun") : todo.state === "done" && todo.skipped ? tr("task.state.skipped") : tr(`task.state.${stateKey}`);
  // Links open outside; right-click one to copy it.
  const links = {
    onClick: (e: React.MouseEvent) => {
      const a = (e.target as HTMLElement).closest("a");
      if (!a?.href) return;
      e.preventDefault();
      void openExternal(a.href);
    },
    onContextMenu: (e: React.MouseEvent) => {
      const a = (e.target as HTMLElement).closest("a");
      if (!a?.href) return;
      e.preventDefault();
      setLink({ x: e.clientX, y: e.clientY, href: a.href });
    },
  };
  const md = (text: string, cls = "") => <div className={`md ${cls}`} dangerouslySetInnerHTML={{ __html: renderMarkdown(text, {}) }} {...links} />;
  const time = (at: number) => new Date(at).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });

  return createPortal(
    <div ref={card} className="todo-card" style={{ left: place.x, top: place.y, width: place.w, height: place.h }} role="dialog" aria-label={todo.text}>
      <header className="tc-head" onPointerDown={drag}>
        <span className="tc-num">{label}</span>
        <span className="tc-title" title={`${l.name} · ${label} ${todo.text}`}>
          {todo.text}
        </span>
        {editing === null ? (
          <>
            {/* Ending a task from its card: a todo list's (not while an agent is on it), or a workflow task you took. */}
            {(() => {
              const mine = todo.state === "doing" && todo.worker === "you";
              const can = l.kind === "workflow" ? mine : !todo.archived && (todo.state === "todo" || todo.state === "done" || mine);
              if (!can) return null;
              const done = todo.state !== "done";
              return (
                <button onClick={() => send({ t: "todo_tick", panel, list, ids: [item], done })} title={tr(done ? "task.tickHint" : "task.untickHint")}>
                  {tr(done ? "task.markDone" : "task.markUndone")}
                </button>
              );
            })()}
            {swarm && (
              <button onClick={() => (close(), openSwarm(panel, list, item))} title={tr("swarm.talk")}>
                {tr("swarm.talk")}
              </button>
            )}
            <button onClick={() => setEditing(parts)} title={tr("todoCard.edit")}>
              {tr("todoCard.edit")}
            </button>
            <button onClick={copy} disabled={!markdown} title={tr("todoCard.copyHint")}>
              {tr("todoCard.copy")}
            </button>
          </>
        ) : (
          <>
            <button className="primary" onClick={save} title={tr("todoCard.saveHint")}>
              {tr("todoCard.save")}
            </button>
            <button onClick={() => setEditing(null)}>{tr("common.cancel")}</button>
          </>
        )}
        <button className="tc-x" onClick={close} aria-label={tr("common.close")} title={tr("common.close") + "（Esc）"}>
          <Icon name="close" />
        </button>
      </header>
      <div className="tc-meta">
        <span className={`tc-pill s-${stateKey}`}>{stateWords}</span>
        {todo.detach && <span className="task-ff">{tr("task.ff")}</span>}
        {(st[si]?.length ?? 0) > 1 && <span className="task-tag">{tr("task.parallel")}</span>}
        {swarm && !todo.script ? (() => { const w = whoOf(todo, ws); return <span className="task-who"><Mark k={w.k} size={14} />{w.name}</span>; })() : todo.script ? <span>{tr("wf.script")}</span> : by ? <Who id={by} members={ws.members} /> : <span>{tr("task.nobody")}</span>}
        <span>· {order}</span>
      </div>
      {/* Who it goes to when the plan runs by itself: settled before it starts. */}
      {todo.state === "todo" && !todo.archived && (
        <div className="tc-meta tc-assign">
          <label>
            {tr("auto.assign")}{" "}
            <select
              value={typeof todo.assign === "object" && "member" in todo.assign ? todo.assign.member : ""}
              onChange={(e) => send({ t: "todo_update", panel, list, id: item, assign: e.target.value ? { member: e.target.value } : "anyone" })}
            >
              <option value="">{tr("auto.anyone")}</option>
              {ws.members.map((m) => (
                <option key={m.id} value={m.id}>@{m.alias}</option>
              ))}
            </select>
          </label>
          {si > 0 && (
            <label>
              {tr("auto.rel")}{" "}
              <select value={todo.rel ?? "any"} onChange={(e) => send({ t: "todo_update", panel, list, id: item, rel: e.target.value as "any" | "same" | "other" })}>
                <option value="any">{tr("auto.rel.any")}</option>
                <option value="same">{tr("auto.rel.same")}</option>
                <option value="other">{tr("auto.rel.other")}</option>
              </select>
            </label>
          )}
        </div>
      )}
      {editing !== null ? (
        <div className="tc-body tc-form">
          {PARTS.map((k, n) => (
            <label key={k} className="tc-sec">
              <span>{tr(`task.part.${k}`)}</span>
              <textarea
                className="tc-part"
                autoFocus={n === 0}
                value={editing[k]}
                placeholder={tr(`task.partHint.${k}`)}
                onChange={(e) => setEditing({ ...editing, [k]: e.target.value })}
                onKeyDown={(e) => {
                  if ((e.metaKey || e.ctrlKey) && e.key === "Enter") (e.preventDefault(), save());
                }}
              />
            </label>
          ))}
        </div>
      ) : (
        <div className="tc-body">
          {swarm && <AskBox panel={panel} ws={ws} plan={l} x={todo} />}
          {/* A script step: what it runs, and where what it prints goes. */}
          {todo.script ? (
            <section className="tc-sec">
              <span>{tr("wf.script")} · {tr(todo.script.kind === "cmd" ? "wf.scriptCmd" : "wf.scriptStar")}</span>
              <pre className="tc-script mono">{todo.script.kind === "cmd" ? todo.script.cmd : todo.script.code}</pre>
              {(todo.var || todo.file) && <p className="dim">{[todo.var && `${tr("wf.var")}：{${todo.var}}`, todo.file && `${tr("wf.file")}：${todo.file}`].filter(Boolean).join(" · ")}</p>}
              {todo.skipped && <p className="dim">{tr("tk.skipped", { why: todo.skipped })}</p>}
            </section>
          ) : PARTS.slice(0, 3).some((k) => parts[k]) ? (
            PARTS.slice(0, 3)
              .filter((k) => parts[k])
              .map((k) => (
                <section key={k} className="tc-sec">
                  <span>{tr(`task.part.${k}`)}</span>
                  {md(parts[k])}
                </section>
              ))
          ) : (
            <button className="tc-empty" onClick={() => setEditing(parts)}>
              {tr("task.cardEmpty")}
            </button>
          )}
          {!(todo.state === "failed" && !parts.result) && (
            <section className="tc-sec">
              <span>
                {tr("task.part.result")}
                {parts.result && todo.done_by && !todo.script ? ` · ${who(todo.done_by, ws.members)}` : ""}
              </span>
              {parts.result ? md(parts.result, endedHere ? "tc-result tc-result-bad" : "tc-result") : <p className="dim">{tr("task.resultLater")}</p>}
              {endedHere && <p className="tc-endedhere">{tr("tk.endedHere")}</p>}
            </section>
          )}
          {todo.state === "failed" && (
            <section className="tc-sec">
              <span>
                {tr("task.failure")}
                {by ? ` · ${who(by, ws.members)}` : ""}
              </span>
              <div className="tc-fail">
                <p>{todo.error || tr("task.noReason")}</p>
                {todo.ignored ? (
                  <p className="dim">
                    {tr("task.ignoredBy", { who: who(todo.ignored.by, ws.members) })}
                    {todo.ignored.why ? `：「${todo.ignored.why}」` : ""}
                  </p>
                ) : (
                  <button className="task-ignore" onClick={() => send({ t: "todo_ignore", panel, list, id: item })} title={tr("task.ignoreHint")}>
                    {tr("task.ignoreGo")}
                  </button>
                )}
              </div>
            </section>
          )}
          {/* What its agent said and did on it (a run's step): kept here, not in the chat. */}
          {!swarm && process.length > 0 && (
            <details className="tc-sec tc-process">
              <summary>
                {tr("task.process")} <span className="dim">{process.length}</span>
              </summary>
              {process.map((m) =>
                m.kind === "text" ? (
                  <div key={m.id} className="tc-proc">
                    <span className="dim">{who(m.from, ws.members)}</span>
                    {md(m.text)}
                  </div>
                ) : m.kind === "tool" ? (
                  <div key={m.id} className={`tc-proc tc-proc-tool${m.is_error ? " err" : ""}`}>
                    <span className="mono">{toolName(m.name)}</span> <span className="dim">{m.summary}</span>
                  </div>
                ) : null,
              )}
            </details>
          )}
          {!!todo.rounds?.length && (
            <section className="tc-sec">
              <span>{tr("task.rounds")}</span>
              <div className="tc-rounds">
                {[...todo.rounds].reverse().map((r) => (
                  <div key={r.n} className="tc-round">
                    <div className="tc-round-h">
                      <b>{tr("task.roundN", { n: r.n })}</b>
                      {r.by && <span>{who(r.by, ws.members)}</span>}
                      <span className="dim">{time(r.at)}</span>
                    </div>
                    {r.result && <div className="tc-round-body">{r.result}</div>}
                    {r.why && <div className="tc-round-why">↩ {tr("task.roundWhy", { why: r.why })}</div>}
                    {r.files?.map((f) => (
                      <button key={f} className="tc-round-file" onClick={() => l.from?.dir && send({ t: "file_open", panel, path: `${l.from.dir.slice(Math.max(0, l.from.dir.indexOf(".recursion/")))}/${f}` })}>
                        <Icon name="file" size={12} /> {f}
                      </button>
                    ))}
                  </div>
                ))}
              </div>
            </section>
          )}
          {!!todo.log?.length && (
            <section className="tc-sec">
              <span>{tr("task.log")}</span>
              <div className="tc-log">
                {todo.log.map((e, n) => (
                  <button key={n} disabled={!e.msg} onClick={() => e.msg && (close(), showInChat(e.msg))} title={e.msg ? tr("task.logJump") : undefined}>
                    <span>{time(e.at)}</span>
                    <span>{who(e.by, ws.members)}</span>
                    <b>{tr(`task.event.${e.what}`)}</b>
                  </button>
                ))}
              </div>
            </section>
          )}
        </div>
      )}
      {link && (
        <div className="menu ctx-menu tc-link-menu" style={{ left: link.x - place.x, top: link.y - place.y }} onMouseLeave={() => setLink(null)}>
          <button
            onClick={() => {
              void copyText(link.href).then((ok) => toast(ok ? tr("todoCard.linkCopied") : tr("code.copyFailed"), ok));
              setLink(null);
            }}
          >
            <Icon name="copy" size={14} /> {tr("todoCard.copyLink")}
          </button>
          <button onClick={() => (void openExternal(link.href), setLink(null))}>
            <Icon name="open" size={14} /> {tr("todoCard.openLink")}
          </button>
        </div>
      )}
      <div className="tc-grip" onPointerDown={resize} title={tr("todoCard.resize")} aria-hidden />
    </div>,
    document.body,
  );
}
