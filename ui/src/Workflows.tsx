// Workflows in a chat: the ones that belong to it (made here, or set to run here) first in its
// Tasks, any of the project's to start, a card run with one, and the editor where the human
// writes one, saves a version, or publishes an agent's draft.
import { useEffect, useMemo, useState } from "react";
import { createPortal } from "react-dom";
import { send, useWorkspace } from "./client";
import { t as tr } from "./i18n";
import { Icon } from "./icons";
import type { Member, Plan } from "./types";
import { openWorkflow, useEditing, useWorkflows, type Check, type Place, type Spec, type Workflow } from "./workflows";

const runs = (lists: Plan[], id: string) => lists.filter((l) => l.from?.workflow === id);

/** At the top of a chat's Tasks: its workflows, and starting any other. */
export function ChatWorkflows({ panel }: { panel: string }) {
  const all = useWorkflows(panel);
  const ws = useWorkspace(panel);
  const [more, setMore] = useState(false);
  if (!all || !ws) return null;
  const lists = ws.todo_lists ?? [];
  const mine = all.filter((w) => w.chats.includes(panel) || w.draft?.chat === panel);
  const others = all.filter((w) => !mine.includes(w) && w.version > 0);
  return (
    <div className="wf-chat">
      {mine.length > 0 && <div className="wf-head">{tr("wf.inChat")}</div>}
      {mine.map((w) => {
        const r = runs(lists, w.id);
        const last = r[r.length - 1];
        return (
          <div key={w.id} className="wf-row">
            <Icon name="workflow" size={13} />
            <button className="wf-name" onClick={() => openWorkflow({ panel, id: w.id })} title={tr("wf.edit")}>
              {w.name}
            </button>
            {w.draft ? <span className="task-tag">{tr("wf.draft")}</span> : <span className="dim">v{w.version}</span>}
            {last && <span className="dim wf-last">{tr("wf.runs", { n: r.length })}</span>}
            <span className="wf-sp" />
            {w.draft ? (
              <button className="task-hold" onClick={() => openWorkflow({ panel, id: w.id })}>{tr("wf.openDraft")}</button>
            ) : (
              <button className="auto-btn" onClick={() => send({ t: "workflow_run", panel, id: w.id })} title={tr("wf.runHint")}>
                <Icon name="auto" size={12} /> {tr("wf.run")}
              </button>
            )}
          </div>
        );
      })}
      <div className="wf-row wf-start">
        <button className="link-btn" onClick={() => setMore((m) => !m)} aria-expanded={more}>
          <Icon name={more ? "dropdown" : "expand"} size={11} /> {tr("wf.startOther")}
        </button>
        <span className="wf-sp" />
        <button className="link-btn" onClick={() => openWorkflow({ panel })}>
          <Icon name="add" size={12} /> {tr("wf.new")}
        </button>
      </div>
      {more && (
        <div className="wf-more">
          {others.length === 0 && <p className="dim">{tr("wf.none")}</p>}
          {others.map((w) => (
            <div key={w.id} className="wf-row">
              <button className="wf-name" onClick={() => openWorkflow({ panel, id: w.id })}>{w.name}</button>
              <span className="dim">{w.scope === "shared" ? tr("wf.shared") : `v${w.version}`}</span>
              <span className="wf-sp" />
              <button className="auto-btn" onClick={() => (send({ t: "workflow_run", panel, id: w.id }), setMore(false))}>
                <Icon name="auto" size={12} /> {tr("wf.run")}
              </button>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}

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
  return e ? <WorkflowEditor key={`${e.panel}/${e.id ?? "new"}`} panel={e.panel} id={e.id} seed={e.seed} places={e.places} /> : null;
}

function WorkflowEditor({ panel, id, seed, places }: { panel: string; id?: string; seed?: { name: string; steps: Spec[][] }; places?: Place[] }) {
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
    const onKey = (k: KeyboardEvent) => k.key === "Escape" && openWorkflow(null);
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
  const members: Member[] = ws?.members ?? [];
  const set = (si: number, ti: number, patch: Partial<Spec>) => setSteps((s) => s.map((st, a) => (a !== si ? st : st.map((t, b) => (b !== ti ? t : { ...t, ...patch })))));
  const filled = steps.map((s) => s.filter((t) => t.text.trim())).filter((s) => s.length);
  const cmds = filled.flat().flatMap((t) => (t.checks ?? []).filter((c): c is Extract<Check, { kind: "cmd" }> => c.kind === "cmd").map((c) => c.cmd));
  const save = () => {
    if (!name.trim()) return setErr(tr("wf.err.noName"));
    if (!filled.length) return setErr(tr("wf.err.empty"));
    if (w?.draft) send({ t: "workflow_publish", panel, id: w.id, edited: { name, note, steps: filled } });
    else if (!w && places?.length) send({ t: "workflow_save", panel: places[place].panel, scope: places[place].shared ? "shared" : "project", name, note, steps: filled });
    else send({ t: "workflow_save", panel, id: w?.id, scope, name, note, steps: filled });
    openWorkflow(null);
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
                <small>{who(t, members)}</small>
              </div>
            ))}
          </div>
        </div>
      )),
    [filled, members],
  );
  return createPortal(
    <div className="wf-ov" onPointerDown={(e) => e.target === e.currentTarget && openWorkflow(null)}>
      <div className="wf-ed" role="dialog" aria-label={name || tr("wf.new")}>
        <header className="wf-edhead">
          <Icon name="workflow" size={14} />
          <input className="wf-title" value={name} placeholder={tr("wf.namePh")} onChange={(e) => setName(e.target.value)} />
          {w?.draft ? <span className="task-tag">{tr("wf.draftBy", { who: w.draft.by })}</span> : w ? <span className="dim">v{w.version}</span> : null}
          <span className="wf-sp" />
          <button className="tc-x" onClick={() => openWorkflow(null)} aria-label={tr("common.close")}>
            <Icon name="close" />
          </button>
        </header>
        {w?.draft?.why && <div className="wf-why">{tr("wf.draftWhy", { why: w.draft.why })}</div>}
        <div className="wf-body">
          <div className="wf-steps">
            <input className="wf-note" value={note} placeholder={tr("wf.notePh")} onChange={(e) => setNote(e.target.value)} />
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
                        <select value={typeof t.assign === "object" && "member" in t.assign ? t.assign.member : ""} onChange={(e) => set(si, ti, { assign: e.target.value ? { member: e.target.value } : "anyone" })} title={tr("wf.who")}>
                          <option value="">{tr("auto.anyone")}</option>
                          {members.map((m) => (
                            <option key={m.id} value={m.id}>@{m.alias}</option>
                          ))}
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
          <div className="wf-graph">
            <div className="dim">{tr("wf.preview")}</div>
            {graph}
            {cmds.length > 0 && <p className="dim wf-hint">{tr("wf.cmdHint", { n: cmds.length })}</p>}
          </div>
        </div>
        <footer className="wf-foot">
          {err && <span className="wf-err">{err}</span>}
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
          {w && <button className="danger" onClick={() => (send({ t: w.draft && w.version === 0 ? "workflow_discard" : w.draft ? "workflow_discard" : "workflow_delete", panel, id: w.id }), openWorkflow(null))}>{tr(w.draft ? "wf.discard" : "common.delete")}</button>}
          <button onClick={() => openWorkflow(null)}>{tr("common.cancel")}</button>
          <button className="primary" onClick={save}>{tr(w?.draft ? "wf.publish" : "wf.save")}</button>
        </footer>
      </div>
    </div>,
    document.body,
  );
}

function who(t: Spec, members: Member[]) {
  const a = t.assign;
  const base = a && typeof a === "object" && "member" in a ? `@${members.find((m) => m.id === a.member)?.alias ?? "?"}` : tr("wf.anyone");
  return t.rel === "other" ? `${base} · ${tr("auto.rel.other")}` : t.rel === "same" ? `${base} · ${tr("auto.rel.same")}` : base;
}
