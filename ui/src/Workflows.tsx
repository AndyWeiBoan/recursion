// Workflows: a card run with one, and the form where the human writes one, saves a version, or
// publishes an agent's draft (in its card on the 任務 page, or over a chat).
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { send, useWorkspace } from "./client";
import { t as tr } from "./i18n";
import { Icon } from "./icons";
import type { Member } from "./types";
import { openWorkflow, useEditing, useRoles, useWorkflows, type Check, type Place, type Role, type Spec, type Workflow } from "./workflows";

/** On a task (a card): run a workflow for it; the card shows the run while it goes. */
export function CardRun({ panel, list, item }: { panel: string; list: string; item: string }) {
  const all = useWorkflows(panel);
  const lists = useWorkspace(panel)?.todo_lists ?? [];
  const [open, setOpen] = useState(false);
  const run = lists.find((l) => l.from?.card?.list === list && l.from.card.item === item && l.auto);
  if (run) {
    const done = run.items.filter((t) => t.state === "done").length;
    return (
      <span className="task-tag wf-cardrun" title={run.name}>
        <Icon name="workflow" size={11} /> {done}/{run.items.length}
      </span>
    );
  }
  const ready = (all ?? []).filter((w) => w.version > 0);
  if (!ready.length) return null;
  return (
    <span className="wf-cardmenu" onClick={(e) => e.stopPropagation()} onPointerDown={(e) => e.stopPropagation()}>
      <button className="task-hold" onClick={() => setOpen((o) => !o)} title={tr("wf.runForHint")}>
        <Icon name="workflow" size={11} /> {tr("wf.runFor")}
      </button>
      {open && (
        <span className="wf-menu">
          {ready.map((w) => (
            <button key={w.id} onClick={() => (send({ t: "workflow_run", panel, id: w.id, card: { list, item } }), setOpen(false))}>
              {w.name}
            </button>
          ))}
        </span>
      )}
    </span>
  );
}

const blank = (): Spec => ({ text: "", assign: "anyone", rel: "any" });

/** The editor over the chat: a workflow's steps, who does each task and how it is checked. The
 *  human's save is a version; an agent's draft is published from here. */
export function WorkflowEditorLayer() {
  const e = useEditing();
  return e ? <WorkflowForm key={`${e.panel}/${e.id ?? "new"}`} panel={e.panel} id={e.id} seed={e.seed} places={e.places} onClose={() => openWorkflow(null)} /> : null;
}

/** Writing a workflow: its name, what it is for, its steps (who does each, how each is checked).
 *  Over the chat (`inline` off), or in its card on the 任務 page. */
export function WorkflowForm({ panel, id, seed, places, onClose, inline }: { panel: string; id?: string; seed?: { name: string; steps: Spec[][] }; places?: Place[]; onClose: () => void; inline?: boolean }) {
  const all = useWorkflows(panel);
  const ws = useWorkspace(panel);
  const w: Workflow | undefined = id ? all?.find((x) => x.id === id) : undefined;
  const source = w?.draft ?? (w ? { name: w.name, note: w.note, steps: w.steps } : { name: seed?.name ?? "", note: "", steps: seed?.steps ?? [[blank()]] });
  const [name, setName] = useState(source.name);
  const [note, setNote] = useState(source.note);
  const [steps, setSteps] = useState<Spec[][]>(() => JSON.parse(JSON.stringify(source.steps)));
  const [scope, setScope] = useState<"project" | "shared">("project");
  const [place, setPlace] = useState(0);
  const [open, setOpen] = useState<string | null>(null);
  const [err, setErr] = useState("");
  // The workflow arrived after the editor opened (asked for just now).
  const [loaded, setLoaded] = useState(!id || !!w);
  useEffect(() => {
    if (loaded || !w) return;
    const s = w.draft ?? w;
    setName(s.name);
    setNote(s.note);
    setSteps(JSON.parse(JSON.stringify(s.steps)));
    setLoaded(true);
  }, [w, loaded]);
  useEffect(() => {
    if (inline) return;
    const onKey = (k: KeyboardEvent) => k.key === "Escape" && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
  const members: Member[] = ws?.members ?? [];
  // A shared workflow runs in any project: only shared roles mean the same there.
  const isShared = w ? w.scope === "shared" : places?.length ? !!places[place]?.shared : scope === "shared";
  const projectRoles = useRoles(!w && places?.length ? places[place]?.panel ?? panel : panel);
  const roles = isShared ? projectRoles.filter((r) => r.scope === "shared") : projectRoles;
  const hidden = projectRoles.length - roles.length;
  const set = (si: number, ti: number, patch: Partial<Spec>) => setSteps((s) => s.map((st, a) => (a !== si ? st : st.map((t, b) => (b !== ti ? t : { ...t, ...patch })))));
  const filled = steps.map((s) => s.filter((t) => t.text.trim())).filter((s) => s.length);
  const cmds = filled.flat().flatMap((t) => (t.checks ?? []).filter((c): c is Extract<Check, { kind: "cmd" }> => c.kind === "cmd").map((c) => c.cmd));
  const save = () => {
    if (!name.trim()) return setErr(tr("wf.err.noName"));
    if (!filled.length) return setErr(tr("wf.err.empty"));
    if (w?.draft) send({ t: "workflow_publish", panel, id: w.id, edited: { name, note, steps: filled } });
    else if (!w && places?.length) send({ t: "workflow_save", panel: places[place].panel, scope: places[place].shared ? "shared" : "project", name, note, steps: filled });
    else send({ t: "workflow_save", panel, id: w?.id, scope, name, note, steps: filled });
    onClose();
  };
  // The steps and the preview share the width: the line between them drags, and stays where it was left.
  const body = useRef<HTMLDivElement>(null);
  const [left, setLeft] = useState(() => Number(localStorage.getItem("recursion.wf.left")) || LEFT);
  const split = (e: React.PointerEvent) => {
    e.preventDefault();
    const box = body.current?.getBoundingClientRect();
    if (!box) return;
    const move = (m: PointerEvent) => setLeft(Math.round(Math.min(Math.max(m.clientX - box.left, 320), box.width - 220)));
    const up = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
      setLeft((v) => (localStorage.setItem("recursion.wf.left", String(v)), v));
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
  };
  const graph = useMemo(
    () =>
      filled.map((s, i) => (
        <div key={i} className="wf-gstep">
          {i > 0 && <div className="wf-garr">↓</div>}
          <div className="wf-grow">
            {s.map((t, k) => (
              <div key={k} className={`wf-node${t.detach ? " dash" : ""}`}>
                {t.text.replace("{卡片}", "").trim() || "…"}
                <small>{who(t, members, roles)}</small>
              </div>
            ))}
          </div>
        </div>
      )),
    [filled, members, roles],
  );
  const form = (
      <>
        {inline && (
          <div className="wf-namebox">
            <label>
              <span className="dim">{tr("wf.nameLabel")}</span>
              <input className="in" value={name} placeholder={tr("wf.namePh")} onChange={(e) => setName(e.target.value)} />
            </label>
            <label>
              <span className="dim">{tr("wf.noteLabel")}</span>
              <input className="in" value={note} placeholder={tr("wf.notePh")} onChange={(e) => setNote(e.target.value)} />
            </label>
            {w?.draft && <span className="task-tag">{tr("wf.draftBy", { who: w.draft.by })}</span>}
          </div>
        )}
        {w?.draft?.why && <div className="wf-why">{tr("wf.draftWhy", { why: w.draft.why })}</div>}
        <div className="wf-body" ref={body} style={{ gridTemplateColumns: `${left}px 7px minmax(0, 1fr)` }}>
          <div className="wf-steps">
            {!inline && <input className="wf-note" value={note} placeholder={tr("wf.notePh")} onChange={(e) => setNote(e.target.value)} />}
            {steps.map((s, si) => (
              <div key={si} className="wf-step">
                <div className="wf-stephead">
                  {tr("wf.step", { n: si + 1 })}
                  {s.length > 1 && <span className="task-par">{tr("task.parallel")}</span>}
                  <span className="wf-sp" />
                  {si > 0 && <button className="link-btn" onClick={() => setSteps((x) => (([x[si - 1], x[si]] = [x[si], x[si - 1]]), [...x]))} title={tr("wf.up")}>↑</button>}
                  {si < steps.length - 1 && <button className="link-btn" onClick={() => setSteps((x) => (([x[si], x[si + 1]] = [x[si + 1], x[si]]), [...x]))} title={tr("wf.down")}>↓</button>}
                  <button className="link-btn" onClick={() => setSteps((x) => x.map((st, a) => (a === si ? [...st, blank()] : st)))}>
                    <Icon name="add" size={11} /> {tr("wf.alongside")}
                  </button>
                </div>
                {s.map((t, ti) => {
                  const key = `${si}/${ti}`;
                  const isOpen = open === key;
                  return (
                    <div key={ti} className={`wf-task${isOpen ? " open" : ""}`}>
                      <div className="wf-taskline">
                        <input value={t.text} placeholder={tr("wf.taskPh")} onChange={(e) => set(si, ti, { text: e.target.value })} />
                        <select value={whoValue(t)} onChange={(e) => set(si, ti, { assign: whoAssign(e.target.value) })} title={tr("wf.who")}>
                          <option value="">{tr("auto.anyone")}</option>
                          {members.length > 0 && (
                            <optgroup label={tr("role.members")}>
                              {members.map((m) => (
                                <option key={m.id} value={"m:" + m.id}>@{m.alias}</option>
                              ))}
                            </optgroup>
                          )}
                          <optgroup label={tr("role.title")}>
                            {roles.map((r) => (
                              <option key={r.id} value={"r:" + r.id}>{r.name}</option>
                            ))}
                            {!roles.length && <option disabled value="-">{tr(hidden ? "role.onlyShared" : "role.noneYet")}</option>}
                            {typeof t.assign === "object" && "role" in t.assign && !roles.some((r) => r.id === (t.assign as { role: string }).role) && <option value={"r:" + t.assign.role}>{tr("role.gone")}</option>}
                          </optgroup>
                        </select>
                        <button className="link-btn" onClick={() => setOpen(isOpen ? null : key)} aria-expanded={isOpen}>
                          {tr("wf.more")}
                        </button>
                        <button className="link-btn" onClick={() => setSteps((x) => x.map((st, a) => (a === si ? st.filter((_, b) => b !== ti) : st)).filter((st) => st.length))} aria-label={tr("common.delete")}>
                          <Icon name="close" size={12} />
                        </button>
                      </div>
                      {isOpen && (
                        <div className="wf-detail">
                          {si > 0 && (
                            <label>
                              {tr("auto.rel")}
                              <span className="wf-seg">
                                {(["any", "same", "other"] as const).map((r) => (
                                  <button key={r} className={(t.rel ?? "any") === r ? "on" : ""} onClick={() => set(si, ti, { rel: r })}>
                                    {tr(`auto.rel.${r}`)}
                                  </button>
                                ))}
                              </span>
                            </label>
                          )}
                          <label>
                            {tr("wf.checks")}
                            <span className="wf-checks">
                              {(t.checks ?? []).map((c, ci) => (
                                <span key={ci} className="wf-check">
                                  <span className="dim">{tr(c.kind === "cmd" ? "wf.checkCmd" : "wf.checkFile")}</span>
                                  <input
                                    className="mono"
                                    value={c.kind === "cmd" ? c.cmd : c.path}
                                    onChange={(e) => set(si, ti, { checks: (t.checks ?? []).map((x, i) => (i !== ci ? x : x.kind === "cmd" ? { ...x, cmd: e.target.value } : { ...x, path: e.target.value })) })}
                                  />
                                  <button className="link-btn" onClick={() => set(si, ti, { checks: (t.checks ?? []).filter((_, i) => i !== ci) })} aria-label={tr("common.delete")}>
                                    <Icon name="close" size={11} />
                                  </button>
                                </span>
                              ))}
                              <span>
                                <button className="link-btn" onClick={() => set(si, ti, { checks: [...(t.checks ?? []), { kind: "cmd", cmd: "" }] })}>＋ {tr("wf.checkCmd")}</button>{" "}
                                <button className="link-btn" onClick={() => set(si, ti, { checks: [...(t.checks ?? []), { kind: "file", path: "" }] })}>＋ {tr("wf.checkFile")}</button>
                              </span>
                            </span>
                          </label>
                          <label>
                            {tr("task.part.goal")}
                            <textarea rows={2} value={t.goal ?? ""} onChange={(e) => set(si, ti, { goal: e.target.value })} />
                          </label>
                          <label>
                            {tr("task.part.note")}
                            <textarea rows={2} value={t.how ?? ""} onChange={(e) => set(si, ti, { how: e.target.value })} />
                          </label>
                          <label className="wf-inline">
                            <input type="checkbox" checked={!!t.detach} onChange={(e) => set(si, ti, { detach: e.target.checked })} /> {tr("wf.detach")}
                          </label>
                        </div>
                      )}
                    </div>
                  );
                })}
              </div>
            ))}
            <button className="link-btn" onClick={() => setSteps((x) => [...x, [blank()]])}>
              <Icon name="add" size={12} /> {tr("wf.addStep")}
            </button>
            <p className="dim wf-hint">{tr("wf.cardHint")}</p>
          </div>
          <div className="wf-split" onPointerDown={split} onDoubleClick={() => setLeft(LEFT)} role="separator" aria-orientation="vertical" title={tr("wf.splitHint")} />
          <div className="wf-graph">
            <div className="dim">{tr("wf.preview")}</div>
            <FitBox>{graph}</FitBox>
            {cmds.length > 0 && <p className="dim wf-hint">{tr("wf.cmdHint", { n: cmds.length })}</p>}
          </div>
        </div>
        <footer className="wf-foot">
          {err && <span className="wf-err">{err}</span>}
          {inline && !err && (cmds.length ? <span className="dim wf-cmds">{tr("wf.willRun")} {cmds.filter(Boolean).map((c) => <code key={c}>{c}</code>)}</span> : <span className="dim">{tr("wf.runsNothing")}</span>)}
          {!w && places?.length ? (
            <label className="wf-place">
              {tr("wf.placeLabel")}
              <select value={place} onChange={(e) => setPlace(Number(e.target.value))}>
                {places.map((p, i) => (
                  <option key={p.panel} value={i}>{p.label}</option>
                ))}
              </select>
            </label>
          ) : !w && (
            <select value={scope} onChange={(e) => setScope(e.target.value as "project" | "shared")}>
              <option value="project">{tr("wf.scopeProject")}</option>
              <option value="shared">{tr("wf.scopeShared")}</option>
            </select>
          )}
          <span className="wf-sp" />
          {w && <button className="danger" onClick={() => (send({ t: w.draft && w.version === 0 ? "workflow_discard" : w.draft ? "workflow_discard" : "workflow_delete", panel, id: w.id }), onClose())}>{tr(w.draft ? "wf.discard" : "common.delete")}</button>}
          <button onClick={() => onClose()}>{tr("common.cancel")}</button>
          <button className="primary" onClick={save}>{tr(w?.draft ? "wf.publish" : "wf.save")}</button>
        </footer>
      </>
  );
  if (inline) return <div className="wf-inline">{form}</div>;
  return createPortal(
    <div className="wf-ov" onPointerDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className="wf-ed" role="dialog" aria-label={name || tr("wf.new")}>
        <header className="wf-edhead">
          <Icon name="workflow" size={14} />
          <input className="wf-title" value={name} placeholder={tr("wf.namePh")} onChange={(e) => setName(e.target.value)} />
          {w?.draft ? <span className="task-tag">{tr("wf.draftBy", { who: w.draft.by })}</span> : w ? <span className="dim">v{w.version}</span> : null}
          <span className="wf-sp" />
          <button className="tc-x" onClick={() => onClose()} aria-label={tr("common.close")}>
            <Icon name="close" />
          </button>
        </header>
        {form}
      </div>
    </div>,
    document.body,
  );
}

const LEFT = 460;

/** Its content made small enough to be seen whole in the room it has (never bigger than it is). */
function FitBox({ children }: { children: React.ReactNode }) {
  const outer = useRef<HTMLDivElement>(null);
  const inner = useRef<HTMLDivElement>(null);
  const [k, setK] = useState(1);
  const [h, setH] = useState<number | undefined>(undefined);
  useLayoutEffect(() => {
    const o = outer.current, i = inner.current;
    if (!o || !i) return;
    const fit = () => {
      const s = Math.min(1, o.clientWidth / Math.max(1, i.scrollWidth), (window.innerHeight * 0.6) / Math.max(1, i.scrollHeight));
      setK(s);
      setH(Math.ceil(i.scrollHeight * s));
    };
    fit();
    const ro = new ResizeObserver(fit);
    ro.observe(o);
    ro.observe(i);
    return () => ro.disconnect();
  }, []);
  return (
    <div ref={outer} className="wf-fit" style={{ height: h }}>
      <div ref={inner} className="wf-fit-in" style={{ transform: `scale(${k})` }}>
        {children}
      </div>
    </div>
  );
}

const whoValue = (t: Spec) => (typeof t.assign !== "object" ? "" : "member" in t.assign ? "m:" + t.assign.member : "r:" + t.assign.role);
const whoAssign = (v: string): Spec["assign"] => (v.startsWith("m:") ? { member: v.slice(2) } : v.startsWith("r:") ? { role: v.slice(2) } : "anyone");

/** Who does a step, in words: anyone, @someone, or a role's name. */
export function whoWords(t: Spec, members: Member[], roles: Role[]) {
  const a = t.assign;
  return a && typeof a === "object" ? ("member" in a ? `@${members.find((m) => m.id === a.member)?.alias ?? "?"}` : tr("role.as", { name: roles.find((r) => r.id === a.role)?.name ?? "?" })) : tr("wf.anyone");
}

function who(t: Spec, members: Member[], roles: Role[]) {
  const base = whoWords(t, members, roles);
  return t.rel === "other" ? `${base} · ${tr("auto.rel.other")}` : t.rel === "same" ? `${base} · ${tr("auto.rel.same")}` : base;
}
