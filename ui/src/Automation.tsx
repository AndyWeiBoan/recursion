// Home's 自動化: across projects, what waits for the human, what runs by itself, every
// workflow; and the one switch that holds them all.
import { useEffect, useState } from "react";
import { onMessage, send } from "./client";
import { t as tr } from "./i18n";
import { Icon } from "./icons";
import type { Plan } from "./types";
import { openWorkflow } from "./workflows";

type Overview = {
  off: boolean;
  projects: {
    id: string;
    name: string;
    home: boolean;
    chats: string[];
    named: { id: string; name: string }[];
    workflows: { id: string; name: string; version: number; draft?: { by: string; why: string }; scope: string; chats: string[]; steps: number }[];
    runs: { panel: string; chat: string; plan: Plan }[];
  }[];
};

let last: Overview | null = null;

export function AutomationView() {
  const [o, setO] = useState<Overview | null>(last);
  useEffect(() => {
    const off = onMessage((m) => {
      if (m.t === "auto_overview") {
        last = m as unknown as Overview;
        setO(last);
      } else if (m.t === "ws_todos" || m.t === "workflows_changed") send({ t: "auto_overview" });
    });
    send({ t: "auto_overview" });
    return off;
  }, []);
  if (!o) return <div className="au-page dim">{tr("common.loading")}</div>;
  const go = (panel: string) => send({ t: "panel_focus", panel });
  const runs = o.projects.flatMap((p) => p.runs.map((r) => ({ ...r, project: p.name })));
  const waiting = runs.flatMap((r) => r.plan.items.filter((t) => t.state === "waiting").map((t) => ({ ...r, task: t })));
  const active = runs.filter((r) => r.plan.auto);
  return (
    <div className="au-page">
      <header className="au-head">
        <Icon name="workflow" size={18} />
        <h2>{tr("kind.automation")}</h2>
      </header>
      <p className="dim au-intro">{tr("au.flow")}</p>
      {(o.off || waiting.length > 0 || active.length > 0) && (
      <div className={`au-switch${o.off ? " off" : ""}`}>
        <span className="au-main">
          <b>{tr(o.off ? "au.switchOff" : "au.switchOn")}</b>
          <span className="au-sub">{tr(o.off ? "au.switchOffHint" : "au.switchOnHint")}</span>
        </span>
        <button className={`auto-btn${o.off ? "" : " warn"}`} onClick={() => send({ t: "auto_off", off: !o.off })}>
          <Icon name={o.off ? "auto" : "stop"} size={12} /> {tr(o.off ? "au.on" : "au.off")}
        </button>
      </div>
      )}
      {waiting.length > 0 && <section className="au-sec">
        <h3>
          {tr("au.waiting")} {waiting.length > 0 && <span className="au-count">{waiting.length}</span>}
        </h3>
        {waiting.map((w) => (
          <div key={w.task.id} className="au-row">
            <Icon name="ask" size={13} />
            <span className="au-main">
              <b>{w.task.text}</b>
              <span className="dim"> · {w.task.wait}</span>
              <span className="au-sub">{w.project} › {w.chat || tr("kind.workspace")} · {w.plan.name}</span>
            </span>
            <button className="task-hold" onClick={() => go(w.panel)}>{tr("au.goChat")}</button>
          </div>
        ))}
      </section>}

      <section className="au-sec">
        <h3>
          {tr("au.workflows")}
          <span className="wf-sp" />
          <NewWorkflow projects={o.projects} />
        </h3>
        {o.projects.every((p) => p.workflows.length === 0) && <p className="dim">{tr("au.nothing")}</p>}
        {o.projects
          .filter((p) => p.workflows.length > 0)
          .map((p) => (
            <div key={p.id} className="au-proj">
              <div className="au-projname">{p.home ? tr("au.homeShared") : p.name}</div>
              {p.workflows.map((w) => {
                // Edited in a chat of the project (the one it belongs to), else by the project itself.
                const chat = w.chats.find((c) => p.chats.includes(c)) ?? p.chats[0];
                // Run in a chat: the project's; a shared one, any project's.
                const where = (p.home ? o.projects : [p]).flatMap((q) => q.named.map((c) => ({ ...c, project: q.home ? "Home" : q.name })));
                return (
                  <div key={w.id} className="au-row">
                    <Icon name="workflow" size={13} />
                    <span className="au-main">
                      <b>{w.name}</b>
                      {w.draft ? <span className="task-tag">{tr("wf.draftBy", { who: w.draft.by })}</span> : <span className="dim"> · v{w.version}</span>}
                      <span className="dim"> · {tr("au.steps", { n: w.steps })}</span>
                    </span>
                    <button className="task-hold" onClick={() => openWorkflow({ panel: chat ?? p.id, id: w.id })}>{tr(w.draft ? "wf.openDraft" : "wf.edit")}</button>
                    {w.version > 0 && <RunIn id={w.id} chats={where} go={go} />}
                  </div>
                );
              })}
            </div>
          ))}
      </section>
      {active.length > 0 && <section className="au-sec">
        <h3>{tr("au.running")}</h3>
        {active.map((r) => {
          const done = r.plan.items.filter((t) => t.state === "done").length;
          return (
            <div key={r.plan.id} className="au-row">
              <Icon name={r.plan.auto?.paused ? "stop" : "auto"} size={13} />
              <span className="au-main">
                <b>{r.plan.name}</b>
                <span className="dim"> · {done}/{r.plan.items.length}</span>
                {r.plan.auto?.paused && <span className="auto-tag off">{tr("au.paused")}{r.plan.auto.why ? ` · ${r.plan.auto.why}` : ""}</span>}
                {!r.plan.auto?.paused && r.plan.auto?.why && <span className="dim"> · {r.plan.auto.why}</span>}
                <span className="au-sub">{r.project} › {r.chat || tr("kind.workspace")}</span>
              </span>
              <button className="auto-btn" onClick={() => send({ t: "plan_auto", panel: r.panel, list: r.plan.id, on: !!r.plan.auto?.paused })}>
                <Icon name={r.plan.auto?.paused ? "auto" : "stop"} size={12} /> {tr(r.plan.auto?.paused ? "auto.start" : "auto.pause")}
              </button>
              <button className="task-hold" onClick={() => go(r.panel)}>{tr("au.goChat")}</button>
            </div>
          );
        })}
      </section>}

    </div>
  );
}

/** A new workflow from Home: for which project (or shared by all), then the editor. */
function NewWorkflow({ projects }: { projects: Overview["projects"] }) {
  const [open, setOpen] = useState(false);
  return (
    <span className="wf-cardmenu au-new">
      <button className="link-btn" onClick={() => setOpen((o) => !o)}>
        <Icon name="add" size={12} /> {tr("wf.new")}
      </button>
      {open && (
        <span className="wf-menu">
          <span className="dim au-menuhead">{tr("au.newFor")}</span>
          {projects.map((p) => (
            <button key={p.id} onClick={() => (openWorkflow({ panel: p.chats[0] ?? p.id }), setOpen(false))}>
              {p.home ? tr("au.homeShared") : p.name}
            </button>
          ))}
        </span>
      )}
    </span>
  );
}

/** Running a workflow: in which chat (it makes a plan there). */
function RunIn({ id, chats, go }: { id: string; chats: { id: string; name: string; project: string }[]; go: (panel: string) => void }) {
  const [open, setOpen] = useState(false);
  if (!chats.length) return <span className="dim au-hint" title={tr("au.noChat")}>{tr("au.noChatShort")}</span>;
  const run = (panel: string) => (send({ t: "workflow_run", panel, id }), setOpen(false), go(panel));
  return (
    <span className="wf-cardmenu au-new">
      <button className="auto-btn" onClick={() => (chats.length === 1 ? run(chats[0].id) : setOpen((o) => !o))}>
        <Icon name="auto" size={12} /> {tr(chats.length === 1 ? "wf.run" : "au.runIn")}
      </button>
      {open && (
        <span className="wf-menu">
          {chats.map((c) => (
            <button key={c.id} onClick={() => run(c.id)}>
              {c.project} › {c.name || tr("kind.workspace")}
            </button>
          ))}
        </span>
      )}
    </span>
  );
}
