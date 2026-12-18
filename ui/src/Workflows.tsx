// Workflows: a card run with one, and the form where the human writes one, saves a version, or
// publishes an agent's draft (in its card on the 任務 page, or over a chat).
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { isMac, onMessage, send, useAccounts, useModels, useSnapshot, useWorkspace } from "./client";
import { ask } from "./ask";
import { t as tr } from "./i18n";
import { Icon } from "./icons";
import { chatsOf, PERM_MODES, type Branch, type Cond, type Goto, type Member, type PermMode, type Plan } from "./types";
import { accountLabel } from "./Setup";
import { openTasks } from "./TasksPage";
import { useKnowledge } from "./knowledgeStore";
import { useDismiss } from "./dismiss";
import { openWorkflow, useEditing, useRoles, useWorkflows, varsWanted, type Check, type Place, type Role, type Sources, type Spec, type Workflow } from "./workflowStore";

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
            <button key={w.id} onClick={() => (runWorkflow(panel, w, { list, item }), setOpen(false))}>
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
  return (
    <>
      {e && <WorkflowForm key={`${e.panel}/${e.id ?? "new"}`} panel={e.panel} id={e.id} seed={e.seed} places={e.places} onClose={() => openWorkflow(null)} />}
      <RunVarsLayer />
      <RunDebateLayer />
      <RunTweakLayer />
    </>
  );
}

/** Runs a workflow in a chat. Its steps use variables nothing in it sets: asked for first. */
type Asking = { panel: string; w: Workflow; card?: { list: string; item: string }; names: string[] };
let asking: Asking | null = null;
const askSubs = new Set<() => void>();
export function runWorkflow(panel: string, w: Workflow, card?: { list: string; item: string }) {
  if (w.kind === "debate") return startDebate(panel, { w, card });
  const names = varsWanted(w.steps);
  if (!names.length) return send({ t: "workflow_run", panel, id: w.id, card });
  asking = { panel, w, card, names };
  askSubs.forEach((f) => f());
}

function RunVarsLayer() {
  const [, tick] = useState(0);
  useEffect(() => {
    const f = () => tick((n) => n + 1);
    askSubs.add(f);
    return () => void askSubs.delete(f);
  }, []);
  const a = asking;
  const [vals, setVals] = useState<Record<string, string>>({});
  useEffect(() => setVals({}), [a]);
  if (!a) return null;
  const close = () => ((asking = null), tick((n) => n + 1));
  const go = () => {
    const vars = Object.fromEntries(Object.entries(vals).map(([k, v]) => [k, v.trim()]).filter(([, v]) => v));
    send({ t: "workflow_run", panel: a.panel, id: a.w.id, card: a.card, vars });
    close();
  };
  return createPortal(
    <div className="wf-ov" onPointerDown={(e) => e.target === e.currentTarget && close()}>
      <div className="wf-vars" role="dialog" aria-label={tr("wf.vars.title", { name: a.w.name })} onKeyDown={(e) => e.key === "Escape" && close()}>
        <h3>{tr("wf.vars.title", { name: a.w.name })}</h3>
        {a.names.map((n, i) => (
          <label key={n}>
            <span className="mono">{n}</span>
            <input className="in" autoFocus={i === 0} value={vals[n] ?? ""} onChange={(e) => setVals({ ...vals, [n]: e.target.value })} onKeyDown={(e) => e.key === "Enter" && go()} />
          </label>
        ))}
        <p className="dim">{tr("wf.vars.hint")}</p>
        <footer>
          <button onClick={close}>{tr("common.cancel")}</button>
          <button className="primary" onClick={go}>
            <Icon name="play" size={12} /> {tr("wf.run")}
          </button>
        </footer>
      </div>
    </div>,
    document.body,
  );
}

/** ⚙ 調整後執行: a run with changes, for it only unless kept in the workflow. */
type Tweaking = { panel: string; w: Workflow; card?: { list: string; item: string } };
let tweaking: Tweaking | null = null;
let tweaks = 0;
export function tweakWorkflow(panel: string, w: Workflow, card?: { list: string; item: string }) {
  // A debate's own form is its changes already.
  if (w.kind === "debate") return startDebate(panel, { w, card });
  tweaking = { panel, w, card };
  tweaks++;
  askSubs.forEach((f) => f());
}

function RunTweakLayer() {
  const [, tick] = useState(0);
  useEffect(() => {
    const f = () => tick((n) => n + 1);
    askSubs.add(f);
    return () => void askSubs.delete(f);
  }, []);
  const a = tweaking;
  return a ? <TweakDialog key={tweaks} a={a} close={() => ((tweaking = null), tick((n) => n + 1))} /> : null;
}

/** "=" in a step's pick: each of its tasks as the workflow says. */
const KEEP = "=";

function TweakDialog({ a, close }: { a: Tweaking; close: () => void }) {
  const w = a.w;
  const ws = useWorkspace(a.panel);
  const members: Member[] = ws?.members ?? [];
  const roles = useRoles(a.panel);
  const accounts = useAccounts();
  // A step's pick, to start with: the model its tasks name when they agree; else each as it is.
  const [picks, setPicks] = useState<string[]>(() =>
    w.steps.map((s) => {
      const named = s.filter((t) => !t.script).map((t) => (typeof t.assign === "object" && "agent" in t.assign ? t.assign.agent : null));
      return named.length && named.every((x) => x !== null && x === named[0]) ? named[0]! : KEEP;
    }),
  );
  const [max, setMax] = useState(w.max_agents ?? 3);
  const [mode, setMode] = useState<PermMode | "">(w.mode ?? "");
  const [sources, setSources] = useState<Sources>(w.sources ?? {});
  const [acct, setAcct] = useState<Record<string, string>>(w.accounts ?? {});
  const [save, setSave] = useState(false);
  const names = varsWanted(w.steps);
  const [vals, setVals] = useState<Record<string, string>>({});
  // The chat's own agents' mode, what "as the chat" comes to: theirs when they agree.
  const own = members.filter((m) => !m.temp_run && m.kind !== "acp").map((m) => m.mode);
  const chatMode = own.length && own.every((m) => m === own[0]) ? own[0] : "edits";
  const kinds = (["claude", "codex"] as const).filter((k) => accounts.filter((x) => x.kind === k).length > 1);
  const go = () => {
    const steps = w.steps.map((s, i) => s.map((t) => (t.script || picks[i] === KEEP ? t : { ...t, assign: { agent: picks[i] } })));
    const vars = Object.fromEntries(Object.entries(vals).map(([k, v]) => [k, v.trim()]).filter(([, v]) => v));
    const accountsSet = Object.fromEntries(Object.entries(acct).filter(([, v]) => v));
    send({ t: "workflow_run", panel: a.panel, id: w.id, card: a.card, vars, tweak: { steps, max_agents: max, sources, mode: mode || undefined, accounts: accountsSet, save } });
    close();
  };
  return createPortal(
    <div className="wf-ov" onPointerDown={(e) => e.target === e.currentTarget && close()}>
      <div className="wf-vars wf-tweak" role="dialog" aria-label={tr("wf.tweak.title", { name: w.name })} onKeyDown={(e) => (e.key === "Escape" ? close() : e.key === "Enter" && (e.metaKey || e.ctrlKey) && (e.preventDefault(), go()))}>
        <h3>{tr("wf.tweak.title", { name: w.name })}</h3>
        <div className="wf-tweak-steps">
          <div className="wf-tweak-row head dim">
            <span>{tr("wf.tweak.step")}</span>
            <span>{tr("wf.tweak.who")}</span>
          </div>
          {w.steps.map((s, i) => {
            const script = s.every((t) => t.script);
            return (
              <div key={i} className="wf-tweak-row">
                <span className="wf-tweak-name" title={s.map((t) => t.text).join("\n")}>
                  <b>{i + 1}</b> {s[0]?.text}
                  {s.length > 1 && <span className="dim"> ×{s.length}</span>}
                </span>
                {script ? (
                  <span className="dim">{tr("wf.script")}</span>
                ) : (
                  <StepPick value={picks[i]} keep={whoWords(s.find((t) => !t.script) ?? s[0], members, roles)} onChange={(v) => setPicks(picks.map((x, k) => (k === i ? v : x)))} />
                )}
              </div>
            );
          })}
        </div>
        {kinds.map((k) => (
          <label key={k} className="wf-tweak-line">
            <span>{tr("wf.tweak.account", { kind: k === "codex" ? "ChatGPT" : "Claude" })}</span>
            <span className="select-wrap">
              <select value={acct[k] ?? ""} onChange={(e) => setAcct({ ...acct, [k]: e.target.value })}>
                <option value="">{tr("wf.tweak.usualAccount")}</option>
                {accounts.filter((x) => x.kind === k).map((x) => (
                  <option key={x.id} value={x.id}>{accountLabel(x)}</option>
                ))}
              </select>
              <span className="chev" aria-hidden="true"><Icon name="dropdown" size={12} /></span>
            </span>
          </label>
        ))}
        <label className="wf-tweak-line">
          <span>{tr("wf.maxAgents")}</span>
          <input className="in wf-num" type="number" min={1} max={20} value={max} onChange={(e) => setMax(Math.min(20, Math.max(1, Number(e.target.value) || 1)))} />
        </label>
        <label className="wf-tweak-line">
          <span>{tr("wf.tweak.mode")}</span>
          <span className="select-wrap">
            <select value={mode} onChange={(e) => setMode(e.target.value as PermMode | "")}>
              <option value="">{tr("wf.tweak.modeChat", { mode: PERM_MODES.find((m) => m.id === chatMode)?.label ?? "" })}</option>
              {PERM_MODES.map((m) => (
                <option key={m.id} value={m.id}>{m.label}</option>
              ))}
            </select>
            <span className="chev" aria-hidden="true"><Icon name="dropdown" size={12} /></span>
          </span>
        </label>
        <SourcesPick value={sources} onChange={setSources} />
        {names.map((n) => (
          <label key={n} className="wf-tweak-line">
            <span className="mono">{n}</span>
            <input className="in" value={vals[n] ?? ""} onChange={(e) => setVals({ ...vals, [n]: e.target.value })} />
          </label>
        ))}
        <label className="wf-tweak-save">
          <input type="checkbox" checked={save} onChange={(e) => setSave(e.target.checked)} />
          <span>{tr("wf.tweak.save")}</span>
          <span className="dim">{tr(save ? "wf.tweak.saveHint" : "wf.tweak.onceHint")}</span>
        </label>
        <footer>
          <button onClick={close}>{tr("common.cancel")}</button>
          <button className="primary" onClick={go}>
            <Icon name="play" size={12} /> {tr("wf.run")} <kbd className="wf-kbd">{isMac ? "⌘" : "Ctrl"}↵</kbd>
          </button>
        </footer>
      </div>
    </div>,
    document.body,
  );
}

/** A step's agents in a run started with changes: as the workflow says, or a model for all of them. */
function StepPick({ value, keep, onChange }: { value: string; keep: string; onChange: (v: string) => void }) {
  const picks = usePicks();
  const opts = value === KEEP || picks.some((p) => p.value === value) ? picks : [...picks, { value, label: value.replace(/^codex:/, ""), group: value.startsWith("codex:") ? "ChatGPT" : "Claude" }];
  return (
    <span className="select-wrap wf-pick">
      <select value={value} onChange={(e) => onChange(e.target.value)}>
        <option value={KEEP}>{tr("wf.tweak.keep", { who: keep })}</option>
        <option value="">{tr("run.pick.usual")}</option>
        {(["Claude", "ChatGPT"] as const).map((g) => (
          <optgroup key={g} label={g}>
            {opts.filter((o) => o.group === g).map((o) => (
              <option key={o.value} value={o.value}>{o.label}</option>
            ))}
          </optgroup>
        ))}
      </select>
      <span className="chev" aria-hidden="true"><Icon name="dropdown" size={12} /></span>
    </span>
  );
}

/** A debate about to start: from a debate workflow's 執行, or `/辯論 題目` in the chat (no
 *  workflow named: the project's first debate, made if there is none). `picks`: the debaters @named.
 *  `models` / `modPick`: a debate held again, with the models it had. */
type Debating = { panel: string; w?: Workflow; card?: { list: string; item: string }; topic?: string; picks?: string[]; models?: string[]; modPick?: string };
let debating: Debating | null = null;
let debates = 0;
export function startDebate(panel: string, d: Omit<Debating, "panel">) {
  debating = { panel, ...d };
  debates++;
  askSubs.forEach((f) => f());
}

/** Starting a debate: its topic, who debates, who moderates (opens it, writes the options, records it). */
function RunDebateLayer() {
  const [, tick] = useState(0);
  useEffect(() => {
    const f = () => tick((n) => n + 1);
    askSubs.add(f);
    return () => void askSubs.delete(f);
  }, []);
  const a = debating;
  return a ? <DebateDialog key={debates} a={a} close={() => ((debating = null), tick((n) => n + 1))} /> : null;
}

function DebateDialog({ a, close }: { a: Debating; close: () => void }) {
  const wfs = useWorkflows(a.panel);
  const w = a?.w ?? wfs?.find((x) => x.kind === "debate");
  const ws = useWorkspace(a.panel);
  const members: Member[] = ws?.members ?? [];
  const [topic, setTopic] = useState("");
  // Its debaters and moderator join for it, knowing nothing of the chat: a model each.
  const [picks, setPicks] = useState<string[]>([]);
  const [modPick, setModPick] = useState("");
  const [err, setErr] = useState("");
  useEffect(() => {
    setTopic(a.topic ?? "");
    // To start with: the models of the @named agents (none named: the chat's own), two at least.
    const named = a.picks?.length ? members.filter((m) => a.picks!.includes(m.id)) : members.filter((m) => !m.temp_run);
    const models = named.filter((m) => m.kind !== "acp").map((m) => (m.kind === "codex" ? `codex:${m.model ?? ""}` : m.model ?? ""));
    if (a.models && a.models.length >= 2) setPicks(a.models.slice(0, 6));
    else setPicks(models.length >= 2 ? models.slice(0, 6) : [...models, "", ""].slice(0, 2));
    setModPick(a.modPick ?? "");
    setErr("");
  }, [a, members.length]);
  const go = () => {
    if (!topic.trim()) return setErr(tr("debate.err.topic"));
    if (picks.length < 2) return setErr(tr("debate.err.debaters"));
    send({ t: "workflow_run", panel: a.panel, id: w?.id ?? "", card: a.card, debate: { topic: topic.trim(), debaters: [], moderator: "", picks, mod_pick: modPick } });
    close();
  };
  return createPortal(
    <div className="wf-ov" onPointerDown={(e) => e.target === e.currentTarget && close()}>
      <div className="wf-vars wf-debate-run" role="dialog" aria-label={tr("debate.runTitle", { name: w?.name ?? tr("wf.kind.debate") })} onKeyDown={(e) => e.key === "Escape" && close()}>
        <h3>{tr("debate.runTitle", { name: w?.name ?? tr("wf.kind.debate") })}</h3>
        <label>
          <span>{tr("debate.topic")}</span>
          <textarea className="in" rows={2} autoFocus value={topic} placeholder={tr("debate.topicPh")} onChange={(e) => setTopic(e.target.value)} onKeyDown={(e) => e.key === "Enter" && (e.metaKey || e.ctrlKey) && !(e.nativeEvent.isComposing || e.keyCode === 229) && (e.preventDefault(), go())} />
        </label>
        <div className="wf-debaters">
          <span>{tr("debate.debaters")}</span>
          {picks.map((p, i) => (
            <div key={i} className="wf-debater">
              <span className="dim">{tr("debate.debaterN", { n: i + 1 })}</span>
              <PickSelect value={p} onChange={(v) => setPicks(picks.map((x, k) => (k === i ? v : x)))} />
              {picks.length > 2 && (
                <button className="link-btn" onClick={() => setPicks(picks.filter((_, k) => k !== i))} aria-label={tr("common.delete")}>
                  <Icon name="close" size={11} />
                </button>
              )}
            </div>
          ))}
          {picks.length < 6 && (
            <button className="link-btn" onClick={() => setPicks([...picks, picks[picks.length - 1] ?? ""])}>
              <Icon name="add" size={11} /> {tr("debate.addDebater")}
            </button>
          )}
        </div>
        <div className="wf-debater">
          <span>{tr("debate.moderator")}</span>
          <PickSelect value={modPick} onChange={setModPick} />
        </div>
        <p className="dim">{tr("debate.runHintFresh", { n: w?.rounds ?? 3 })}</p>
        {err && <p className="wf-err">{err}</p>}
        <footer>
          <button onClick={close}>{tr("common.cancel")}</button>
          <button className="primary" onClick={go}>
            <Icon name="play" size={12} /> {tr("debate.start")} <kbd className="wf-kbd">{isMac ? "⌘" : "Ctrl"}↵</kbd>
          </button>
        </footer>
      </div>
    </div>,
    document.body,
  );
}

/** Writing a workflow: its name, what it is for, its steps (who does each, how each is checked).
 *  Over the chat (`inline` off), or in its card on the 任務 page. */
/** `roles`: the roles its steps may name, when not its chat's project's (Home: every project's). */
export function WorkflowForm({ panel, id, seed, places, onClose, inline, roles: given }: { panel: string; id?: string; seed?: { name: string; steps: Spec[][] }; places?: Place[]; onClose: () => void; inline?: boolean; roles?: Role[] }) {
  const all = useWorkflows(panel);
  const ws = useWorkspace(panel);
  const w: Workflow | undefined = id ? all?.find((x) => x.id === id) : undefined;
  const source = w?.draft ?? (w ? { name: w.name, note: w.note, steps: w.steps } : { name: seed?.name ?? "", note: "", steps: seed?.steps ?? [[blank()]] });
  const [name, setName] = useState(source.name);
  const [note, setNote] = useState(source.note);
  const [steps, setSteps] = useState<Spec[][]>(() => JSON.parse(JSON.stringify(source.steps)));
  const [timeout, setTimeout_] = useState<number>(w?.timeout_m ?? 0);
  // Its kind: a normal one is steps; a debate is its rounds, its topic and debaters given each run.
  const [kind, setKind] = useState(w?.kind ?? "");
  const [rounds, setRounds] = useState(w?.rounds ?? 3);
  // Its runs' own agents: how many at once, and the chats they may read (they know nothing else).
  const [maxAgents, setMaxAgents] = useState(w?.max_agents ?? 3);
  const [sources, setSources] = useState<Sources>(() => w?.sources ?? {});
  const debate = kind === "debate";
  const [scope, setScope] = useState<"project" | "shared">("project");
  const [place, setPlace] = useState(0);
  const [open, setOpen] = useState<string | null>(null);
  const [err, setErr] = useState("");
  // What it was opened on: the workflow may arrive after the editor opened, or the list it came
  // from was behind (saved elsewhere since). A newer one is taken in unless it was written on.
  const stamp = (x?: Workflow) => (x ? `${x.version}/${x.draft?.at ?? 0}/${x.updated}` : "");
  const was = useRef({ stamp: stamp(w), json: JSON.stringify({ name: source.name, note: source.note, steps: source.steps }) });
  useEffect(() => {
    if (!w || stamp(w) === was.current.stamp) return;
    const s = w.draft ?? w;
    const edited = was.current.stamp !== "" && JSON.stringify({ name, note, steps }) !== was.current.json;
    was.current = { stamp: stamp(w), json: edited ? was.current.json : JSON.stringify({ name: s.name, note: s.note, steps: s.steps }) };
    if (edited) return;
    setName(s.name);
    setNote(s.note);
    setSteps(JSON.parse(JSON.stringify(s.steps)));
    setTimeout_(w.timeout_m ?? 0);
    setMaxAgents(w.max_agents ?? 3);
    setSources(w.sources ?? {});
  }, [w]);
  useEffect(() => {
    if (inline) return;
    const onKey = (k: KeyboardEvent) => k.key === "Escape" && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
  const members: Member[] = ws?.members ?? [];
  const projectRoles = useRoles(!w && places?.length ? places[place]?.panel ?? panel : panel);
  // A project's role in a shared workflow: its steps go to that role where that project runs it.
  const roles = given ?? projectRoles;
  const set = (si: number, ti: number, patch: Partial<Spec>) => setSteps((s) => s.map((st, a) => (a !== si ? st : st.map((t, b) => (b !== ti ? t : { ...t, ...patch })))));
  // Written on since it opened: leaving for a role's settings asks first.
  const dirty = JSON.stringify({ name, note, steps }) !== was.current.json;
  const filled = steps.map((s) => s.filter((t) => t.text.trim())).filter((s) => s.length);
  const cmds = filled.flat().flatMap((t) => [...(t.checks ?? []).filter((c): c is Extract<Check, { kind: "cmd" }> => c.kind === "cmd").map((c) => c.cmd), ...(t.script?.kind === "cmd" ? [t.script.cmd] : [])]);
  const save = () => {
    if (!name.trim()) return setErr(tr("wf.err.noName"));
    if (debate) {
      const to = !w && places?.length ? { panel: places[place].panel, scope: places[place].shared ? "shared" : "project" } : { panel, scope };
      send({ t: "workflow_save", ...to, id: w?.id, name, note, steps: [], kind: "debate", rounds });
      return onClose();
    }
    if (!filled.length) return setErr(tr("wf.err.empty"));
    const timeout_m = timeout || undefined;
    const run = { max_agents: maxAgents, sources };
    if (w?.draft) send({ t: "workflow_publish", panel, id: w.id, edited: { name, note, steps: filled, timeout_m, ...run } });
    else if (!w && places?.length) send({ t: "workflow_save", panel: places[place].panel, scope: places[place].shared ? "shared" : "project", name, note, steps: filled, timeout_m, ...run });
    else send({ t: "workflow_save", panel, id: w?.id, scope, name, note, steps: filled, timeout_m, ...run });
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
              <div key={k} className={`wf-node${t.detach ? " dash" : ""}${t.gate ? " gate" : ""}`}>
                {t.gate && <Icon name="lock" size={10} />} {t.text.replace("{卡片}", "").trim() || "…"}
                <small>{t.script ? tr("wf.script") : who(t, members, roles)}</small>
                {(t.branches ?? []).map((b, k) => (
                  <small key={k} className="wf-backmark">{branchMark(b)}</small>
                ))}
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
        {!w && (
          <div className="wf-kind">
            <span className="wf-seg">
              {(["", "debate"] as const).map((k) => (
                <button key={k} className={kind === k ? "on" : ""} onClick={() => setKind(k)}>
                  {tr(k ? "wf.kind.debate" : "wf.kind.normal")}
                </button>
              ))}
            </span>
            <span className="dim">{tr(debate ? "wf.kind.debateHint" : "wf.kind.normalHint")}</span>
          </div>
        )}
        {debate ? (
          <div className="wf-debate">
            {!inline && <input className="wf-note" value={note} placeholder={tr("wf.notePh")} onChange={(e) => setNote(e.target.value)} />}
            <label className="wf-row">
              {tr("debate.rounds")}
              <select value={rounds} onChange={(e) => setRounds(Number(e.target.value))}>
                {[1, 2, 3, 4, 5].map((n) => (
                  <option key={n} value={n}>{n}</option>
                ))}
              </select>
            </label>
            <p className="dim wf-hint">{tr("debate.formHint", { n: rounds })}</p>
          </div>
        ) : (
        <div className="wf-body" ref={body} style={{ gridTemplateColumns: `min(${left}px, calc(100% - 247px)) 7px minmax(240px, 1fr)` }}>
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
                        <WhoPicker
                          value={t.script ? "s:" : whoValue(t)}
                          onPick={(v) => set(si, ti, v === "s:" ? { script: t.script ?? { kind: "cmd", cmd: "" }, assign: "anyone", rel: "any", branches: (t.branches ?? []).filter((b) => b.when.kind !== "outcome" && b.when.kind !== "rule") } : { script: undefined, var: undefined, file: undefined, assign: whoAssign(v), branches: (t.branches ?? []).filter((b) => b.when.kind !== "empty" && b.when.kind !== "contains") })}
                          members={members}
                          roles={roles}
                          script
                          run
                        />
                        {/* A role's step: its role's settings a click away (Home › 任務 › 角色). */}
                        {typeof t.assign === "object" && "role" in t.assign && roles.some((r) => r.id === (t.assign as { role: string }).role) && (
                          <button className="wf-gate" onClick={() => void (dirty ? ask(tr("wf.leaveUnsaved")) : Promise.resolve(true)).then((ok) => ok && (onClose(), openTasks({ role: (t.assign as { role: string }).role })))} title={tr("wf.roleSettings")} aria-label={tr("wf.roleSettings")}>
                            <Icon name="settings" size={12} />
                          </button>
                        )}
                        <button className={`wf-gate${t.gate ? " on" : ""}`} onClick={() => set(si, ti, { gate: !t.gate })} title={tr(t.gate ? "wf.gateOn" : "wf.gateOff")} aria-pressed={!!t.gate}>
                          <Icon name="lock" size={12} />
                        </button>
                        <button className="link-btn" onClick={() => setOpen(isOpen ? null : key)} aria-expanded={isOpen}>
                          {tr("wf.more")}
                        </button>
                        <button className="link-btn" onClick={() => setSteps((x) => x.map((st, a) => (a === si ? st.filter((_, b) => b !== ti) : st)).filter((st) => st.length))} aria-label={tr("common.delete")}>
                          <Icon name="close" size={12} />
                        </button>
                      </div>
                      {isOpen && (
                        <div className="wf-detail">
                          <div className="wf-sec">① {tr("wf.sec.do")}</div>
                          {t.script ? (
                            <>
                              <div className="wf-row">
                                {tr("wf.script")}
                                <span className="wf-script">
                                  <span className="wf-seg">
                                    {(["cmd", "star"] as const).map((k) => (
                                      <button key={k} className={t.script!.kind === k ? "on" : ""} onClick={() => t.script!.kind !== k && set(si, ti, { script: k === "cmd" ? { kind: "cmd", cmd: "" } : { kind: "star", code: "" } })}>
                                        {tr(k === "cmd" ? "wf.scriptCmd" : "wf.scriptStar")}
                                      </button>
                                    ))}
                                  </span>
                                  <textarea
                                    className="mono"
                                    rows={4}
                                    spellCheck={false}
                                    value={t.script.kind === "cmd" ? t.script.cmd : t.script.code}
                                    placeholder={tr(t.script.kind === "cmd" ? "wf.scriptPh" : "wf.starPh")}
                                    onChange={(e) => set(si, ti, { script: t.script!.kind === "cmd" ? { kind: "cmd", cmd: e.target.value } : { kind: "star", code: e.target.value } })}
                                  />
                                  <span>
                                    {t.script.kind === "cmd" ? <TryCheck panel={panel} cmd={t.script.cmd} /> : <TryRule panel={panel} code={t.script.code} workflow={id} script />}
                                    <span className="dim"> {tr(t.script.kind === "cmd" ? "wf.scriptHint" : "wf.starHint")}</span>
                                  </span>
                                </span>
                              </div>
                            </>
                          ) : (
                            <>
                          <label>
                            {tr("task.part.goal")}
                            <textarea rows={2} value={t.goal ?? ""} onChange={(e) => set(si, ti, { goal: e.target.value })} />
                          </label>
                          <label>
                            {tr("task.part.note")}
                            <textarea rows={2} value={t.how ?? ""} onChange={(e) => set(si, ti, { how: e.target.value })} />
                          </label>
                          <label>
                            {tr("task.part.refs")}
                            <textarea rows={2} value={t.refs ?? ""} onChange={(e) => set(si, ti, { refs: e.target.value })} placeholder={tr("wf.refsPh")} />
                          </label>
                          <div className="wf-row">
                            Knowledge
                            <KnowledgePick value={t.knowledge ?? []} onChange={(v) => set(si, ti, { knowledge: v.length ? v : undefined })} />
                          </div>
                            </>
                          )}
                          <div className="wf-sec">② {tr("wf.sec.give")}</div>
                          {t.script && (
                            <>
                              <div className="wf-row">
                                {tr("wf.var")}
                                <span className="wf-var">
                                  <input className="mono" value={t.var ?? ""} placeholder={tr("wf.varPh")} onChange={(e) => set(si, ti, { var: e.target.value.replace(/[^A-Za-z0-9_-]/g, "") || undefined })} />
                                  <span className="dim">{t.var ? tr("wf.varHint", { name: `{${t.var}}` }) : tr("wf.varNone")}</span>
                                </span>
                              </div>
                              <div className="wf-row">
                                {tr("wf.file")}
                                <span className="wf-var">
                                  <input className="mono" value={t.file ?? ""} placeholder={tr("wf.filePh")} onChange={(e) => set(si, ti, { file: e.target.value.trim() || undefined })} />
                                  <span className="dim">{t.file ? tr("wf.fileHint") : tr("wf.fileNone")}</span>
                                </span>
                              </div>
                            </>
                          )}
                          <div className="wf-row">
                            {tr(t.script ? "wf.outputsScript" : "wf.outputs")}
                            <Outputs value={(t.outputs ?? []).filter((o) => o !== t.file)} onChange={(v) => set(si, ti, { outputs: v.length ? v : undefined })} />
                          </div>
                          {!t.script && (
                            <>
                              <div className="wf-sec">③ {tr("wf.sec.pass")} <span className="dim">{tr("wf.sec.passHint")}</span></div>
                          <div className="wf-row">
                            {tr("wf.checks")}
                            <span className="wf-checks">
                              {(t.checks ?? []).map((c, ci) => {
                                const put = (x: Check) => set(si, ti, { checks: (t.checks ?? []).map((y, i) => (i !== ci ? y : x)) });
                                const drop = (
                                  <button className="link-btn" onClick={() => set(si, ti, { checks: (t.checks ?? []).filter((_, i) => i !== ci) })} aria-label={tr("common.delete")}>
                                    <Icon name="close" size={11} />
                                  </button>
                                );
                                if (c.kind === "rule")
                                  return (
                                    <span key={ci} className="wf-check wf-check-prompt">
                                      <span className="dim">{tr("wf.checkRule")}</span>
                                      <textarea className="mono" rows={3} value={c.code} onChange={(e) => put({ ...c, code: e.target.value })} placeholder={tr("wf.rulePh")} spellCheck={false} />
                                      <TryRule panel={panel} code={c.code} workflow={id} />
                                      {drop}
                                    </span>
                                  );
                                return c.kind === "prompt" ? (
                                  <span key={ci} className="wf-check wf-check-prompt">
                                    <span className="dim">{tr("wf.checkPrompt")}</span>
                                    <textarea rows={2} value={c.text} onChange={(e) => put({ ...c, text: e.target.value })} placeholder={tr("wf.checkPromptPh")} />
                                    {drop}
                                  </span>
                                ) : (
                                  <span key={ci} className="wf-check">
                                    <span className="dim">{tr(c.kind === "cmd" ? "wf.checkCmd" : "wf.checkFile")}</span>
                                    <input className="mono" value={c.kind === "cmd" ? c.cmd : c.path} onChange={(e) => put(c.kind === "cmd" ? { ...c, cmd: e.target.value } : { kind: "file", path: e.target.value })} />
                                    {c.kind === "cmd" && <TryCheck panel={panel} cmd={c.cmd} />}
                                    {drop}
                                  </span>
                                );
                              })}
                              <span>
                                <button className="link-btn" onClick={() => set(si, ti, { checks: [...(t.checks ?? []), { kind: "prompt", text: "" }] })}>＋ {tr("wf.checkPrompt")}</button>{" "}
                                <button className="link-btn" onClick={() => set(si, ti, { checks: [...(t.checks ?? []), { kind: "cmd", cmd: "" }] })}>＋ {tr("wf.checkCmd")}</button>{" "}
                                <button className="link-btn" onClick={() => set(si, ti, { checks: [...(t.checks ?? []), { kind: "rule", code: "" }] })} title={tr("wf.ruleHint")}>＋ {tr("wf.checkRule")}</button>
                              </span>
                            </span>
                          </div>
                            </>
                          )}
                          <div className="wf-sec">{t.script ? "③" : "④"} {tr("wf.sec.then")} <span className="dim">{tr("wf.sec.thenHint")}</span></div>
                          <div className="wf-row">
                            {tr("wf.branches")}
                            <BranchKind value={t.branches ?? []} onChange={(b) => set(si, ti, { branches: b.length ? b : undefined })} script={!!t.script} here={si} count={steps.length} />
                          </div>
                          <details className="wf-adv">
                            <summary>{tr("wf.sec.more")}</summary>
                          {si > 0 && !t.script && (
                            <div className="wf-row">
                              {tr("auto.rel")}
                              <span className="wf-var">
                                <span className="wf-seg">
                                  {(["any", "same", "other"] as const).map((r) => (
                                    <button key={r} className={(t.rel ?? "any") === r ? "on" : ""} onClick={() => set(si, ti, { rel: r, rel_to: r === "any" ? undefined : t.rel_to })}>
                                      {tr(`auto.rel.${r}`)}
                                    </button>
                                  ))}
                                </span>
                                {/* Which step it is tied to: the one before, or any earlier one. */}
                                {(t.rel ?? "any") !== "any" && si > 1 && (
                                  <select value={t.rel_to ?? si - 1} onChange={(e) => set(si, ti, { rel_to: Number(e.target.value) === si - 1 ? undefined : Number(e.target.value) })}>
                                    {Array.from({ length: si }, (_, n) => (
                                      <option key={n} value={n}>{tr(t.rel === "same" ? "wf.relSameAs" : "wf.relNotOf", { n: n + 1 })}</option>
                                    ))}
                                  </select>
                                )}
                              </span>
                            </div>
                          )}
                          <label>
                            {tr("wf.stepTimeout")}
                            <select value={t.timeout_m ?? 0} onChange={(e) => set(si, ti, { timeout_m: Number(e.target.value) || undefined })}>
                              <option value={0}>{t.script ? tr("wf.scriptTimeout") : timeout ? tr("wf.timeoutSame", { t: minutes(timeout) }) : tr("wf.timeoutNone")}</option>
                              {LIMITS.map((m) => (
                                <option key={m} value={m}>{minutes(m)}</option>
                              ))}
                            </select>
                          </label>
                          <label className="wf-inline">
                            <input type="checkbox" checked={!!t.detach} onChange={(e) => set(si, ti, { detach: e.target.checked })} /> {tr("wf.detach")}
                          </label>
                          </details>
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
            <div className="wf-rules">
              <span>{tr("wf.timeoutLabel")}</span>
              <select value={timeout} onChange={(e) => setTimeout_(Number(e.target.value))}>
                <option value={0}>{tr("wf.timeoutNone")}</option>
                {LIMITS.map((m) => (
                  <option key={m} value={m}>{minutes(m)}</option>
                ))}
              </select>
              <span className="dim">{tr(timeout ? "wf.timeoutHint" : "wf.timeoutOffHint")}</span>
            </div>
            <RunAgents steps={filled} max={maxAgents} setMax={setMaxAgents} plans={ws?.todo_lists ?? []} id={w?.id} />
            <SourcesPick value={sources} onChange={setSources} />
            <p className="dim wf-hint">{tr("wf.cardHint")}</p>
          </div>
          <div className="wf-split" onPointerDown={split} onDoubleClick={() => setLeft(LEFT)} role="separator" aria-orientation="vertical" title={tr("wf.splitHint")} />
          <div className="wf-graph">
            <div className="dim">{tr("wf.preview")}</div>
            <FitBox>{graph}</FitBox>
            {cmds.length > 0 && <p className="dim wf-hint">{tr("wf.cmdHint", { n: cmds.length })}</p>}
          </div>
        </div>
        )}
        <footer className="wf-foot">
          {err && <span className="wf-err">{err}</span>}
          {inline && !err && !debate && (cmds.length ? <span className="dim wf-cmds">{tr("wf.willRun")} {cmds.filter(Boolean).map((c) => <code key={c}>{c}</code>)}</span> : <span className="dim">{tr("wf.runsNothing")}</span>)}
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
          {w && (
            <button
              className="danger"
              onClick={() =>
                // Deleting the whole workflow is asked first; dropping a draft isn't.
                void (w.draft ? Promise.resolve(true) : ask(tr("tk.deleteConfirm", { name: w.name }))).then((ok) => ok && (send({ t: w.draft ? "workflow_discard" : "workflow_delete", panel, id: w.id }), onClose()))
              }
            >
              {tr(w.draft ? "wf.discard" : "common.delete")}
            </button>
          )}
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

/** A task's time limits on offer, in minutes. */
const LIMITS = [15, 30, 60, 120, 240];
export const minutes = (m: number) => (m % 60 ? tr("wf.mins", { n: m }) : tr("wf.hrs", { n: m / 60 }));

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

/** ▶ beside a rule: runs it now on the workflow's latest run (its folder, its last result), or on
 *  nothing when it hasn't run, to show it parses and comes out as meant. */
function TryRule({ panel, code, workflow, script }: { panel: string; code: string; workflow?: string; script?: boolean }) {
  const [res, setRes] = useState<{ ok: boolean; out: string; onRun: boolean } | "running" | null>(null);
  useEffect(() => setRes(null), [code]);
  useEffect(() => {
    if (res !== "running") return;
    return onMessage((m) => m.t === "rule_tried" && m.panel === panel && m.code === code && setRes({ ok: !!m.ok, out: String(m.out ?? ""), onRun: !!m.on_run }));
  }, [res, panel, code]);
  return (
    <>
      <button className="link-btn" disabled={!code.trim() || res === "running"} onClick={() => (setRes("running"), send({ t: "rule_try", panel, code, workflow, script }))} title={tr("wf.ruleTryHint")}>
        {res === "running" ? "…" : `▶ ${tr("wf.try")}`}
      </button>
      {res && res !== "running" && (
        <span className={`wf-tried${res.ok ? " ok" : " bad"}`}>
          {res.ok ? `✓ ${tr("wf.tryOk")}` : `✕ ${tr("wf.tryBad")}`} <span className="dim">{tr(res.onRun ? "wf.ruleOnRun" : "wf.ruleOnNothing")}</span>
          {res.out && <pre>{res.out}</pre>}
        </span>
      )}
    </>
  );
}

/** ▶ beside a check command: runs it once in the project's folder now, and says how it went
 *  (a typo shows before the workflow is saved, not after its runs fail). */
function TryCheck({ panel, cmd }: { panel: string; cmd: string }) {
  const [res, setRes] = useState<{ ok: boolean; out: string } | "running" | null>(null);
  useEffect(() => setRes(null), [cmd]);
  useEffect(() => {
    if (res !== "running") return;
    return onMessage((m) => m.t === "check_tried" && m.panel === panel && m.cmd === cmd && setRes({ ok: !!m.ok, out: String(m.out ?? "") }));
  }, [res, panel, cmd]);
  return (
    <>
      <button className="link-btn" disabled={!cmd.trim() || res === "running"} onClick={() => (setRes("running"), send({ t: "check_try", panel, cmd }))} title={tr("wf.tryHint")}>
        {res === "running" ? "…" : `▶ ${tr("wf.try")}`}
      </button>
      {res && res !== "running" && (
        <span className={`wf-tried${res.ok ? " ok" : " bad"}`} title={res.out}>
          {res.ok ? `✓ ${tr("wf.tryOk")}` : `✕ ${tr("wf.tryBad")}`}
          <pre>{res.out}</pre>
        </span>
      )}
    </>
  );
}

/** The files a step makes, by name in its run's folder: added with Enter, taken off with ×. */
function Outputs({ value, onChange }: { value: string[]; onChange: (v: string[]) => void }) {
  const [draft, setDraft] = useState("");
  const add = () => {
    const v = draft.trim();
    if (v && !v.startsWith("/") && !v.includes("..") && !value.includes(v)) onChange([...value, v]);
    setDraft("");
  };
  return (
    <span className="wf-know">
      <span className="wf-know-chips">
        {value.map((f) => (
          <span key={f} className="wf-know-chip mono">
            {f}
            <button type="button" onClick={() => onChange(value.filter((x) => x !== f))} aria-label={tr("common.delete")}>
              <Icon name="close" size={9} />
            </button>
          </span>
        ))}
        <input className="wf-out-in mono" value={draft} onChange={(e) => setDraft(e.target.value)} onKeyDown={(e) => e.key === "Enter" && (e.preventDefault(), add())} onBlur={add} placeholder={tr("wf.outputsPh")} />
      </span>
      <span className="dim wf-out-hint">{tr("wf.outputsHint")}</span>
    </span>
  );
}

/** A step's data sources: Knowledge items, whichever role or agent does it. Picked ones as chips,
 *  ＋ opens the list with a filter. */
function KnowledgePick({ value, onChange }: { value: string[]; onChange: (v: string[]) => void }) {
  const k = useKnowledge();
  const [open, setOpen] = useState(false);
  const ref = useDismiss<HTMLSpanElement>(open, () => setOpen(false));
  const [q, setQ] = useState("");
  const items = k?.items ?? [];
  const words = q.trim().toLowerCase();
  const shown = items.filter((i) => !words || i.name.toLowerCase().includes(words) || i.group.toLowerCase().includes(words));
  return (
    <span className="wf-know">
      <span className="wf-know-chips">
        {value.map((id) => (
          <span key={id} className="wf-know-chip">
            {items.find((i) => i.id === id)?.name ?? tr("wf.knowGone")}
            <button type="button" onClick={() => onChange(value.filter((x) => x !== id))} aria-label={tr("common.delete")}>
              <Icon name="close" size={9} />
            </button>
          </span>
        ))}
        <button type="button" className="link-btn" data-opens onClick={() => (setQ(""), setOpen((o) => !o))} aria-expanded={open}>＋ {tr("wf.addKnowledge")}</button>
      </span>
      {open && (
        <span className="wf-know-pop" ref={ref}>
          <input autoFocus value={q} onChange={(e) => setQ(e.target.value)} placeholder={tr("wf.findKnowledge")} onKeyDown={(e) => e.key === "Escape" && (e.stopPropagation(), setOpen(false))} />
          <span className="wf-know-list">
            {shown.map((i) => (
              <label key={i.id}>
                <input type="checkbox" checked={value.includes(i.id)} onChange={() => onChange(value.includes(i.id) ? value.filter((x) => x !== i.id) : [...value, i.id])} />
                <span>{i.name}</span>
                <span className="dim">{[tr(`know.kind.${i.kind}`), i.group].filter(Boolean).join(" · ")}</span>
              </label>
            ))}
            {!shown.length && <span className="dim">{items.length ? tr("todo.searchNone") : tr("wf.noKnowledge")}</span>}
          </span>
        </span>
      )}
    </span>
  );
}

/** 誰做, picked from a list that stays usable however many members and roles there are: a filter
 *  on top, members, then roles by where they are (shared ones first), each with its duty. */
/** Who does a step: anyone, a member or a role, found by typing. `children` is the button's face
 *  instead of who it is now (a run's 改派). */
/** `script`: a workflow's step may also be a script, done by Recursion itself (value "s:"). */
/** The models a run's agent may be on, Claude's then Codex's ("codex:<m>"), each with its label;
 *  the first, "", is the usual one (the summary's model). */
export function usePicks() {
  const claude = useModels("claude");
  const codex = useModels("codex");
  return useMemo(
    () => [
      { value: "", label: tr("run.pick.usual"), group: "" },
      ...claude.models.filter((x) => x.value).map((x) => ({ value: x.value, label: x.label, group: "Claude" })),
      ...codex.models.filter((x) => x.value).map((x) => ({ value: `codex:${x.value}`, label: x.label, group: "ChatGPT" })),
    ],
    [claude.models, codex.models],
  );
}

/** A pick, for people: its label when the list has it, else the model's own name. */
export function pickWords(pick: string, picks: { value: string; label: string }[]) {
  return picks.find((p) => p.value === pick)?.label ?? (pick.replace(/^codex:/, "") || tr("run.pick.usual"));
}

/** A model to run an agent on, as a select: the usual one first, then Claude's and Codex's. */
export function PickSelect({ value, onChange, title }: { value: string; onChange: (v: string) => void; title?: string }) {
  const picks = usePicks();
  const opts = picks.some((p) => p.value === value) ? picks : [...picks, { value, label: value.replace(/^codex:/, ""), group: value.startsWith("codex:") ? "ChatGPT" : "Claude" }];
  return (
    <span className="select-wrap wf-pick">
      <select value={value} onChange={(e) => onChange(e.target.value)} title={title}>
        <option value="">{tr("run.pick.usual")}</option>
        {(["Claude", "ChatGPT"] as const).map((g) => (
          <optgroup key={g} label={g}>
            {opts.filter((o) => o.group === g).map((o) => (
              <option key={o.value} value={o.value}>{o.label}</option>
            ))}
          </optgroup>
        ))}
      </select>
      <span className="chev" aria-hidden="true"><Icon name="dropdown" size={12} /></span>
    </span>
  );
}

export function WhoPicker({ value, onPick, members, roles, children, title, script, run }: { value: string; onPick: (v: string) => void; members: Member[]; roles: Role[]; children?: React.ReactNode; title?: string; script?: boolean; run?: boolean }) {
  const picks = usePicks();
  const btn = useRef<HTMLButtonElement>(null);
  const [at, setAt] = useState<{ left: number; top: number; up: boolean } | null>(null);
  const [q, setQ] = useState("");
  const [hi, setHi] = useState(0);
  const role = value.startsWith("r:") ? roles.find((r) => r.id === value.slice(2)) : undefined;
  // In a run "anyone" is an agent on the usual model.
  const anyone = run ? tr("run.pick.usual") : tr("auto.anyone");
  const label = !value ? anyone : value === "s:" ? tr("wf.script") : value.startsWith("a:") ? pickWords(value.slice(2), picks) : value.startsWith("m:") ? `@${members.find((m) => m.id === value.slice(2))?.alias ?? "?"}` : role ? tr("role.as", { name: role.name }) : tr("role.gone");
  const words = q.trim().toLowerCase();
  const hit = (...xs: (string | undefined)[]) => !words || xs.some((x) => x?.toLowerCase().includes(words));
  type Opt = { v: string; text: string; sub?: string; head?: string };
  const opts: Opt[] = [];
  if (hit(anyone)) opts.push({ v: "", text: anyone });
  if (script && hit(tr("wf.script"))) opts.push({ v: "s:", text: tr("wf.script"), sub: tr("wf.scriptSub") });
  // A run's steps go to agents added for it, on a model; another plan's to the chat's own.
  if (run) picks.filter((p) => p.value && hit(p.label, p.value)).forEach((p, i) => opts.push({ v: "a:" + p.value, text: p.label, sub: p.group, head: i === 0 ? tr("run.pick.head") : undefined }));
  else members.filter((m) => hit(m.alias)).forEach((m, i) => opts.push({ v: "m:" + m.id, text: "@" + m.alias, head: i === 0 ? tr("role.members") : undefined }));
  const places = [...new Set(roles.map((r) => r.where ?? ""))].sort((a, b) => (a ? 1 : 0) - (b ? 1 : 0) || a.localeCompare(b));
  for (const p of places)
    roles
      .filter((r) => (r.where ?? "") === p && hit(r.name, r.duty, r.where))
      .forEach((r, i) => opts.push({ v: "r:" + r.id, text: r.name, sub: r.duty, head: i === 0 ? (p ? `${tr("role.title")} · ${p}` : `${tr("role.title")} · ${tr("role.scope.shared")}`) : undefined }));
  const open = () => {
    const r = btn.current!.getBoundingClientRect();
    const up = r.bottom + 320 > window.innerHeight && r.top > 320;
    setQ("");
    setHi(Math.max(0, opts.findIndex((o) => o.v === value)));
    setAt({ left: Math.min(r.left, window.innerWidth - 300), top: up ? r.top - 4 : r.bottom + 4, up });
  };
  const pick = (v: string) => (onPick(v), setAt(null), btn.current?.focus());
  useEffect(() => {
    if (!at) return;
    const away = (e: PointerEvent) => !(e.target as HTMLElement).closest(".wf-who-pop, .wf-who") && setAt(null);
    window.addEventListener("pointerdown", away, true);
    return () => window.removeEventListener("pointerdown", away, true);
  }, [at]);
  return (
    <>
      <button ref={btn} type="button" className={`wf-who${children ? " wf-who-face" : ""}`} onClick={(e) => (e.stopPropagation(), at ? setAt(null) : open())} title={title ?? (role?.duty || tr("wf.who"))} aria-haspopup="listbox" aria-expanded={!!at}>
        {children ?? (
          <>
            <span>{label}</span>
            <Icon name="dropdown" size={11} />
          </>
        )}
      </button>
      {at &&
        createPortal(
          <div className="wf-who-pop" style={{ left: at.left, ...(at.up ? { bottom: window.innerHeight - at.top } : { top: at.top }) }} role="listbox">
            <input
              autoFocus
              value={q}
              placeholder={tr("role.findWho")}
              onChange={(e) => (setQ(e.target.value), setHi(0))}
              onBlur={(e) => e.relatedTarget && !e.currentTarget.parentElement?.contains(e.relatedTarget as Node) && setAt(null)}
              onKeyDown={(e) => {
                if (e.key === "Escape") (e.stopPropagation(), setAt(null), btn.current?.focus());
                else if (e.key === "ArrowDown") (e.preventDefault(), setHi((h) => Math.min(opts.length - 1, h + 1)));
                else if (e.key === "ArrowUp") (e.preventDefault(), setHi((h) => Math.max(0, h - 1)));
                else if (e.key === "Enter" && opts[hi]) (e.preventDefault(), pick(opts[hi].v));
              }}
            />
            <div className="wf-who-list">
              {opts.map((o, i) => (
                <div key={o.v || "anyone"}>
                  {o.head && <div className="wf-who-head">{o.head}</div>}
                  <button type="button" role="option" aria-selected={o.v === value} className={`${o.v === value ? "on" : ""}${i === hi ? " hi" : ""}`} onMouseEnter={() => setHi(i)} onClick={() => pick(o.v)}>
                    <span>{o.text}</span>
                    {o.sub && <span className="dim">{o.sub}</span>}
                    {o.v === value && <Icon name="check" size={12} />}
                  </button>
                </div>
              ))}
              {!opts.length && <p className="dim">{tr("todo.searchNone")}</p>}
              {!roles.length && !words && <p className="dim">{tr("role.noneYet")}</p>}
            </div>
          </div>,
          document.body,
        )}
    </>
  );
}

/** How many agents a workflow's runs add, from its steps: each kind of agent (a model, a role,
 *  plain) as many as one step needs at once (a review's not being whoever did the step before),
 *  and how many at once at most; what its last runs here took, on average. */
export function agentsNeeded(steps: Spec[][]) {
  const kindOf = (t: Spec) => (typeof t.assign === "object" ? JSON.stringify(t.assign) : "");
  const agentsIn = (s: Spec[] | undefined) => (s ?? []).filter((t) => !t.script);
  const need = new Map<string, number>();
  let peak = 0;
  steps.forEach((s, i) => {
    const here = agentsIn(s);
    peak = Math.max(peak, here.length);
    for (const k of new Set(here.map(kindOf))) {
      const n = here.filter((t) => kindOf(t) === k).length;
      const review = here.some((t) => kindOf(t) === k && t.rel === "other") ? agentsIn(steps[i - 1]).filter((t) => kindOf(t) === k).length : 0;
      need.set(k, Math.max(need.get(k) ?? 0, n + review));
    }
  });
  return { total: [...need.values()].reduce((a, b) => a + b, 0), peak };
}

function RunAgents({ steps, max, setMax, plans, id }: { steps: Spec[][]; max: number; setMax: (n: number) => void; plans: Plan[]; id?: string }) {
  const { total, peak } = agentsNeeded(steps);
  // What its runs here took: the last five finished ones, on average.
  const past = plans.filter((l) => id && l.from?.workflow === id && !l.auto && l.items.some((t) => t.spent)).slice(-5);
  const avg = past.length
    ? past.map((l) => l.items.reduce((a, t) => ({ usd: a.usd + (t.spent?.cost_usd ?? 0), ms: Math.max(a.ms, (t.log ?? []).reduce((m, e) => Math.max(m, e.at), 0)) }), { usd: 0, ms: 0 })).map((x, k) => ({ usd: x.usd, ms: x.ms - (past[k].auto?.started ?? past[k].created) })).reduce((a, x) => ({ usd: a.usd + x.usd / past.length, ms: a.ms + x.ms / past.length }), { usd: 0, ms: 0 })
    : null;
  const mins = avg ? Math.max(1, Math.round(avg.ms / 60000)) : 0;
  return (
    <div className="wf-rules wf-agents">
      <span>{tr("wf.maxAgents")}</span>
      <select value={max} onChange={(e) => setMax(Number(e.target.value))}>
        {[1, 2, 3, 4, 5, 6, 8, 10].map((n) => (
          <option key={n} value={n}>{n}</option>
        ))}
      </select>
      <span className="dim">
        {total > 0 && tr("wf.agentsNeeded", { total, peak: Math.min(peak, max) })}
        {total > 0 && peak > max && " " + tr("wf.agentsQueue")}
        {avg && " · " + tr("wf.pastRuns", { n: past.length, usd: avg.usd >= 0.005 ? `$${avg.usd.toFixed(2)}` : "$0", mins })}
      </span>
    </div>
  );
}

/** The chats a run's agents may read: none (the default), every one, or those picked. */
function SourcesPick({ value, onChange }: { value: Sources; onChange: (v: Sources) => void }) {
  const { state } = useSnapshot();
  const [q, setQ] = useState("");
  const mode = value.any ? "any" : value.chats?.length ? "some" : "none";
  const [picking, setPicking] = useState(mode === "some");
  const all = useMemo(() => (state?.sessions ?? []).flatMap((s) => chatsOf(s, state!).map((c) => ({ ...c, project: s.name }))), [state]);
  const picked = new Set(value.chats ?? []);
  const words = q.trim().toLowerCase();
  const shown = all.filter((c) => !words || `${c.label} ${c.project}`.toLowerCase().includes(words));
  const toggle = (id: string) => onChange({ chats: picked.has(id) ? [...picked].filter((x) => x !== id) : [...picked, id] });
  const shownMode = picking ? "some" : mode;
  return (
    <div className="wf-sources">
      <div className="wf-rules">
        <span>{tr("wf.sources")}</span>
        <span className="wf-seg">
          {(["none", "any", "some"] as const).map((m) => (
            <button key={m} className={shownMode === m ? "on" : ""} onClick={() => (setPicking(m === "some"), m === "none" ? onChange({}) : m === "any" ? onChange({ any: true }) : onChange({ chats: [...picked] }))}>
              {tr(`wf.sources.${m}`)}
            </button>
          ))}
        </span>
        <span className="dim">{tr(`wf.sources.${shownMode}Hint`, { n: picked.size })}</span>
      </div>
      {shownMode === "some" && (
        <div className="wf-chats">
          {all.length > 8 && <input className="in" value={q} placeholder={tr("wf.sources.find")} onChange={(e) => setQ(e.target.value)} />}
          <div className="wf-chat-list">
            {shown.map((c) => (
              <label key={c.panel} className="wf-src">
                <input type="checkbox" checked={picked.has(c.panel)} onChange={() => toggle(c.panel)} />
                <span>{c.label}</span>
                <span className="dim">{c.project}</span>
              </label>
            ))}
          </div>
        </div>
      )}
    </div>
  );
}

export const whoValue = (t: { assign?: Spec["assign"] }) => (typeof t.assign !== "object" ? "" : "member" in t.assign ? "m:" + t.assign.member : "agent" in t.assign ? "a:" + t.assign.agent : "r:" + t.assign.role);
export const whoAssign = (v: string): Spec["assign"] => (v.startsWith("m:") ? { member: v.slice(2) } : v.startsWith("a:") ? { agent: v.slice(2) } : v.startsWith("r:") ? { role: v.slice(2) } : "anyone");

/** Who does a step, in words: anyone, @someone, or a role's name. */
export function whoWords(t: Spec, members: Member[], roles: Role[]) {
  const a = t.assign;
  return a && typeof a === "object" ? ("member" in a ? `@${members.find((m) => m.id === a.member)?.alias ?? "?"}` : "agent" in a ? a.agent.replace(/^codex:/, "Codex ") || tr("run.pick.usual") : tr("role.as", { name: roles.find((r) => r.id === a.role)?.name ?? "?" })) : tr("wf.anyone");
}

function who(t: Spec, members: Member[], roles: Role[]) {
  const base = whoWords(t, members, roles);
  return t.rel === "other" ? `${base} · ${tr("auto.rel.other")}` : t.rel === "same" ? `${base} · ${tr("auto.rel.same")}` : base;
}

/** A branch on the graph, short: "空的 → ✓". */
function branchMark(b: Branch) {
  return `↪ ${condWords(b.when)} → ${gotoWords(b.to)}`;
}

function condWords(c: Cond) {
  return c.kind === "outcome" ? `「${c.name || "…"}」` : c.kind === "contains" ? tr("wf.br.containsShort", { text: c.text || "…" }) : c.kind === "rule" ? tr("wf.br.ruleShort") : tr(`wf.br.when.${c.kind}`);
}

function gotoWords(g: Goto) {
  return g.kind === "step" ? tr("wf.stepN", { n: g.n + 1 }) : tr(`wf.br.to.${g.kind}`);
}

/** Where a step's run goes when something holds, the first that does; else "其他" (if set), else on
 *  to the next step (a failure waits for the human). An agent's step is judged one way: by its
 *  agent (it picks an outcome) or by rules (Starlark on what it made), not both. A script's success
 *  comes first: what it printed is looked at only once it succeeded. Going back has a most-times. */
function Branches({ value, onChange, script, here, count }: { value: Branch[]; onChange: (v: Branch[]) => void; script: boolean; here: number; count: number }) {
  const [mode, setMode] = useState<"agent" | "rule">(() => (value.some((b) => b.when.kind === "rule") ? "rule" : "agent"));
  const judged: Cond["kind"] = script ? "empty" : mode === "rule" ? "rule" : "outcome";
  const conds: Cond["kind"][] = script ? ["empty", "contains", "failed", "else"] : [judged, "failed", "else"];
  const blankCond = (k: Cond["kind"]): Cond => (k === "outcome" ? { kind: "outcome", name: "" } : k === "contains" ? { kind: "contains", text: "" } : k === "rule" ? { kind: "rule", code: "" } : ({ kind: k } as Cond));
  const put = (k: number, b: Partial<Branch>) => onChange(value.map((x, i) => (i === k ? { ...x, ...b } : x)));
  const goto = (v: string): Goto => (v.startsWith("s") ? { kind: "step", n: Number(v.slice(1)) } : { kind: v as "done" | "fail" | "wait" });
  const gotoValue = (g: Goto) => (g.kind === "step" ? `s${g.n}` : g.kind);
  const add = () => onChange([...value, { when: blankCond(judged), to: { kind: "done" } }]);
  // Switching how it is judged drops the other way's branches (they can't both decide).
  const switchMode = async (m: "agent" | "rule") => {
    if (m === mode) return;
    const other = m === "rule" ? "outcome" : "rule";
    if (value.some((b) => b.when.kind === other) && !(await ask(tr("wf.br.modeAsk")))) return;
    setMode(m);
    onChange(value.filter((b) => b.when.kind !== other));
  };
  return (
    <span className="wf-branches">
      {!script && (
        <span className="wf-seg">
          {(["agent", "rule"] as const).map((m) => (
            <button key={m} className={mode === m ? "on" : ""} onClick={() => switchMode(m)} title={tr(`wf.br.mode.${m}Hint`)}>
              {tr(`wf.br.mode.${m}`)}
            </button>
          ))}
        </span>
      )}
      <span className="dim wf-br-def">{tr(script ? "wf.br.defaultScript" : "wf.br.defaultAgent")}</span>
      {value.map((b, k) => {
        const back = b.to.kind === "step" && b.to.n <= here;
        return (
          <span key={k} className={`wf-br${b.when.kind === "rule" ? " wf-br-rule" : ""}`}>
            <select value={b.when.kind} onChange={(e) => put(k, { when: blankCond(e.target.value as Cond["kind"]) })}>
              {conds.map((c) => (
                <option key={c} value={c}>{tr(`wf.br.when.${c}`)}</option>
              ))}
            </select>
            {b.when.kind === "outcome" && <input value={b.when.name} placeholder={tr("wf.br.outcomePh")} onChange={(e) => put(k, { when: { kind: "outcome", name: e.target.value } })} />}
            {b.when.kind === "contains" && <input className="mono" value={b.when.text} placeholder={tr("wf.br.containsPh")} onChange={(e) => put(k, { when: { kind: "contains", text: e.target.value } })} />}
            {b.when.kind === "rule" && <textarea className="mono" rows={2} spellCheck={false} value={b.when.code} placeholder={tr("wf.br.rulePh")} onChange={(e) => put(k, { when: { kind: "rule", code: e.target.value } })} />}
            →
            <select value={gotoValue(b.to)} onChange={(e) => put(k, { to: goto(e.target.value), max: undefined })}>
              {Array.from({ length: count }, (_, n) => (
                <option key={n} value={`s${n}`}>{tr("wf.stepN", { n: n + 1 })}</option>
              ))}
              <option value="done">{tr("wf.br.to.done")}</option>
              <option value="fail">{tr("wf.br.to.fail")}</option>
              <option value="wait">{tr("wf.br.to.wait")}</option>
            </select>
            {back && (
              <span className="wf-br-max" title={tr("wf.br.maxHint")}>
                {tr("wf.br.max")}
                <select value={b.max ?? 3} onChange={(e) => put(k, { max: Number(e.target.value) === 3 ? undefined : Number(e.target.value) })}>
                  {[1, 2, 3, 5, 10].map((n) => (
                    <option key={n} value={n}>{n}</option>
                  ))}
                </select>
                {tr("wf.br.times")}
              </span>
            )}
            <button className="link-btn wf-br-x" onClick={() => onChange(value.filter((_, i) => i !== k))} aria-label={tr("common.delete")}>
              <Icon name="close" size={11} />
            </button>
          </span>
        );
      })}
      <span>
        <button className="link-btn" onClick={add}>＋ {tr("wf.br.add")}</button>
        {!script && <span className="dim"> {tr(mode === "rule" ? "wf.br.ruleHint" : "wf.br.outcomeHint")}</span>}
      </span>
    </span>
  );
}

/** Where a branch goes, picked: a step, the end (done or failed), or the human. */
function GotoPick({ value, onChange, count }: { value: Goto; onChange: (g: Goto) => void; count: number }) {
  return (
    <select value={value.kind === "step" ? `s${value.n}` : value.kind} onChange={(e) => onChange(e.target.value.startsWith("s") ? { kind: "step", n: Number(e.target.value.slice(1)) } : { kind: e.target.value as "done" | "fail" | "wait" })}>
      {Array.from({ length: count }, (_, n) => (
        <option key={n} value={`s${n}`}>{tr("wf.stepN", { n: n + 1 })}</option>
      ))}
      <option value="done">{tr("wf.br.to.done")}</option>
      <option value="fail">{tr("wf.br.to.fail")}</option>
      <option value="wait">{tr("wf.br.to.wait")}</option>
    </select>
  );
}

type Kind = "next" | "review" | "cond" | "quiet" | "custom";

/** What a step's branches are, read back: one of the usual shapes, or written by hand. */
function kindOf(b: Branch[], script: boolean, here: number): Kind {
  if (!b.length) return "next";
  const [x, y] = b;
  if (!script && b.length === 1 && x.when.kind === "outcome" && x.to.kind === "step" && x.to.n <= here) return "review";
  if (!script && b.length === 2 && x.when.kind === "rule" && y.when.kind === "else") return "cond";
  if (script && b.length === 2 && x.when.kind === "contains" && y.when.kind === "else") return "cond";
  if (script && b.length === 1 && x.when.kind === "empty" && x.to.kind === "done") return "quiet";
  return "custom";
}

/** Where a step goes once it is through, by kind: on to the next (most steps), a review that can
 *  send it back, a condition (a rule, or what a script printed) with an otherwise, a script that
 *  ends the run when it finds nothing; or branches written by hand. */
function BranchKind({ value, onChange, script, here, count }: { value: Branch[]; onChange: (v: Branch[]) => void; script: boolean; here: number; count: number }) {
  const [custom, setCustom] = useState(false);
  const found = kindOf(value, script, here);
  const kind: Kind = custom ? "custom" : found;
  const kinds: Kind[] = script ? ["next", "quiet", "cond", "custom"] : ["next", ...(here > 0 ? (["review"] as Kind[]) : []), "cond", "custom"];
  const pick = async (k: Kind) => {
    if (k === "custom" || k === kind) return setCustom(k === "custom");
    if (value.length && found === "custom" && !(await ask(tr("wf.kind.replaceAsk")))) return;
    setCustom(false);
    if (k === "next") onChange([]);
    if (k === "review") onChange([{ when: { kind: "outcome", name: tr("wf.backOutcome") }, to: { kind: "step", n: Math.max(0, here - 1) } }]);
    if (k === "quiet") onChange([{ when: { kind: "empty" }, to: { kind: "done" } }]);
    if (k === "cond") onChange([{ when: script ? { kind: "contains", text: "" } : { kind: "rule", code: "" }, to: { kind: "done" } }, { when: { kind: "else" }, to: { kind: "fail" } }]);
  };
  const put = (k: number, b: Partial<Branch>) => onChange(value.map((x, i) => (i === k ? { ...x, ...b } : x)));
  return (
    <span className="wf-branches">
      <span className="wf-seg">
        {kinds.map((k) => (
          <button key={k} className={kind === k ? "on" : ""} onClick={() => pick(k)} title={tr(`wf.kind.${k}Hint`)}>
            {tr(`wf.kind.${k}`)}
          </button>
        ))}
      </span>
      {kind === "next" && <span className="dim wf-br-def">{tr(script ? "wf.kind.nextScript" : "wf.kind.nextAgent")}</span>}
      {kind === "quiet" && <span className="dim wf-br-def">{tr("wf.kind.quietSays")}</span>}
      {kind === "review" && value[0].to.kind === "step" && (
        <span className="wf-br">
          {tr("wf.kind.reviewBack")}
          <select value={value[0].to.n} onChange={(e) => put(0, { to: { kind: "step", n: Number(e.target.value) } })}>
            {Array.from({ length: here + 1 }, (_, n) => (
              <option key={n} value={n}>{tr("wf.stepN", { n: n + 1 })}</option>
            ))}
          </select>
          <span className="wf-br-max">
            {tr("wf.br.max")}
            <select value={value[0].max ?? 3} onChange={(e) => put(0, { max: Number(e.target.value) === 3 ? undefined : Number(e.target.value) })}>
              {[1, 2, 3, 5, 10].map((n) => (
                <option key={n} value={n}>{n}</option>
              ))}
            </select>
            {tr("wf.br.times")}
          </span>
          <span className="dim wf-br-def">{tr("wf.kind.reviewSays", { name: value[0].when.kind === "outcome" ? value[0].when.name : "" })}</span>
        </span>
      )}
      {kind === "cond" && (
        <>
          <span className="wf-br wf-br-rule">
            {script ? (
              <>
                {tr("wf.kind.condPrints")}
                <input className="mono" value={value[0].when.kind === "contains" ? value[0].when.text : ""} placeholder={tr("wf.br.containsPh")} onChange={(e) => put(0, { when: { kind: "contains", text: e.target.value } })} />
              </>
            ) : (
              <>
                {tr("wf.kind.condRule")}
                <textarea className="mono" rows={2} spellCheck={false} value={value[0].when.kind === "rule" ? value[0].when.code : ""} placeholder={tr("wf.br.rulePh")} onChange={(e) => put(0, { when: { kind: "rule", code: e.target.value } })} />
              </>
            )}
            → <GotoPick value={value[0].to} onChange={(to) => put(0, { to, max: undefined })} count={count} />
          </span>
          <span className="wf-br">
            {tr("wf.kind.condElse")} → <GotoPick value={value[1].to} onChange={(to) => put(1, { to, max: undefined })} count={count} />
          </span>
        </>
      )}
      {kind === "custom" && <Branches value={value} onChange={onChange} script={script} here={here} count={count} />}
    </span>
  );
}
