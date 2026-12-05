// 任務 › 角色: roles (roles.rs), a row each rising into its card like a workflow's. A role says
// who does a kind of step and what an agent holding it may do; the human writes it and, here or in
// an agent's settings, puts it on agents. Only the human: no agent widens what it or another may do.
import { useState } from "react";
import { send } from "./client";
import { t as tr } from "./i18n";
import { Icon } from "./icons";
import type { Member } from "./types";
import type { Files, Perms, Role } from "./workflows";

type Chat = { id: string; name: string; members: Member[] };
/** A role as the page shows it: the chat to save it from, and the chats it may be held in. */
export type RoleAt = { r: Role; panel: string; project: string; chats: Chat[]; usedIn?: { id: string; name: string; steps: string[] }[] };
export type Place = { panel: string; label: string; shared: boolean };

/** Recursion's tools by group, as the daemon groups them (roles.rs `group`). */
export const GROUPS: { k: keyof Perms; tools: string[]; later?: boolean }[] = [
  { k: "read", tools: ["chat_read", "doc_read", "doc_list", "knowledge_read", "knowledge_search", "workflow_list", "workflow_read", "poll_list", "poll_read"] },
  { k: "materials", tools: ["doc_write", "diagram_write", "recap_write", "file_share", "knowledge_write", "knowledge_delete"] },
  { k: "tasks", tools: ["task_plans", "task_read", "task_add", "task_write", "task_claim", "task_done", "task_fail", "task_release", "task_ignore", "poll_vote"] },
  { k: "workflows", tools: ["workflow_write"] },
  { k: "browser", tools: ["browse_open", "browse_click", "browse_fill", "browse_read", "browse_screenshot"] },
  { k: "manage", tools: [], later: true },
  { k: "talk", tools: [], later: true },
];

const base = (): Perms => ({ read: true, materials: true, tasks: true, workflows: true, browser: true, manage: false, talk: false, off: [], files: "agent" });
export const blankRole = (): Role => ({ id: "", name: "", duty: "", brief: "", prefer: "", pick: "quota", perms: base(), log: [], created: 0, updated: 0, scope: "project" });

/** Built-in starting points: copied into a new role, then the human's to change. */
export const TEMPLATES: { k: string; make: () => Role }[] = [
  { k: "reviewer", make: () => ({ ...blankRole(), name: tr("role.t.reviewer"), duty: tr("role.t.reviewerDuty"), brief: tr("role.t.reviewerBrief"), prefer: "codex", perms: { ...base(), workflows: false, files: "read_only" } }) },
  { k: "builder", make: () => ({ ...blankRole(), name: tr("role.t.builder"), duty: tr("role.t.builderDuty"), brief: tr("role.t.builderBrief"), pick: "order", perms: { ...base(), files: "read_write" } }) },
  { k: "writer", make: () => ({ ...blankRole(), name: tr("role.t.writer"), duty: tr("role.t.writerDuty"), brief: tr("role.t.writerBrief"), perms: { ...base(), browser: false } }) },
  { k: "master", make: () => ({ ...blankRole(), name: tr("role.t.master"), duty: tr("role.t.masterDuty"), brief: tr("role.t.masterBrief"), prefer: "claude", pick: "order", perms: { ...base(), files: "read_only" } }) },
];

/** Who holds it, across the chats it may be held in. */
export function holders(x: RoleAt) {
  return x.chats.flatMap((c) => c.members.filter((m) => m.roles?.includes(x.r.id)).map((m) => ({ chat: c, m })));
}

/** What it allows, in a few words. */
function PermTags({ p }: { p: Perms }) {
  return (
    <span className="rl-tags">
      {GROUPS.filter((g) => !g.later && !p[g.k]).map((g) => (
        <span key={g.k} className="rl-tag off">{tr(`role.g.${g.k}`)}</span>
      ))}
      {p.files !== "agent" && <span className={`rl-tag${p.files === "read_only" ? " ro" : ""}`}>{tr(`role.files.${p.files}`)}</span>}
      {GROUPS.every((g) => g.later || p[g.k]) && p.files === "agent" && !(p.off ?? []).length && <span className="dim">{tr("role.allTools")}</span>}
    </span>
  );
}

function logWords(what: string) {
  const [k, v, w] = what.split(":");
  if (what === "created") return tr("role.log.created");
  if (v === undefined) return tr(`role.log.${k}`);
  const onOff = (x: string) => tr(x === "on" ? "role.on" : "role.off");
  if (k === "tool") return `${v} → ${onOff(w)}`;
  if (k === "files") return `${tr("role.files")} → ${tr(`role.files.${v}`)}`;
  if (k === "pick") return `${tr("role.pick")} → ${tr(`role.pick.${v}`)}`;
  if (k === "scope") return `${tr("role.scope")} → ${tr(`role.scope.${v}`)}`;
  return `${tr(`role.g.${k}`)} → ${onOff(v)}`;
}

/** Changes to who holds a role, not saved yet: chat/member → holds. */
type Pending = Record<string, boolean>;
const key = (c: Chat, m: Member) => `${c.id}/${m.id}`;

/** Who holds it, as it will be once saved: each taken off with ×; ＋ picks more from a list of
 *  every chat's agents, with a filter (there may be many). */
function Holders({ x, id, pending, setPending }: { x: RoleAt; id: string; pending: Pending; setPending: (p: Pending) => void }) {
  const [adding, setAdding] = useState(false);
  const [q, setQ] = useState("");
  const holds = (c: Chat, m: Member) => pending[key(c, m)] ?? !!m.roles?.includes(id);
  const toggle = (c: Chat, m: Member) => {
    const next = { ...pending, [key(c, m)]: !holds(c, m) };
    if (next[key(c, m)] === !!m.roles?.includes(id)) delete next[key(c, m)];
    setPending(next);
  };
  const who = x.chats.flatMap((c) => c.members.filter((m) => holds(c, m)).map((m) => ({ chat: c, m })));
  const many = x.chats.length > 1;
  const words = q.trim().toLowerCase();
  const shown = x.chats.map((c) => ({ c, ms: c.members.filter((m) => !words || m.alias.toLowerCase().includes(words) || c.name.toLowerCase().includes(words)) })).filter((g) => g.ms.length);
  return (
    <div>
      <div className="rl-holders">
        {who.map(({ chat: c, m }) => (
          <span key={c.id + m.id} className="rl-who on">
            @{m.alias}
            {many && <span className="dim">· {c.name}</span>}
            <button type="button" className="rl-x" onClick={() => toggle(c, m)} aria-label={tr("role.unhold", { alias: m.alias })}>
              <Icon name="close" size={10} />
            </button>
          </span>
        ))}
        {!who.length && <span className="rl-warn">{tr("role.noHolder")}</span>}
        <button type="button" className="rl-who rl-add" onClick={() => setAdding((a) => !a)} aria-expanded={adding}>
          <Icon name="add" size={11} /> {tr("role.assign")}
        </button>
      </div>
      {adding && (
        <div className="rl-picker">
          <span className="tk-search">
            <Icon name="search" size={12} />
            <input autoFocus value={q} onChange={(e) => setQ(e.target.value)} placeholder={tr("role.findAgent")} onKeyDown={(e) => e.key === "Escape" && (e.stopPropagation(), setAdding(false))} />
          </span>
          <div className="rl-plist">
            {shown.map(({ c, ms }) => (
              <div key={c.id} className="rl-pchat">
                {many && <div className="rl-pname dim">{c.name}</div>}
                {ms.map((m) => {
                  const on = holds(c, m);
                  return (
                    <label key={m.id} className="rl-prow">
                      <input type="checkbox" checked={on} onChange={() => toggle(c, m)} />@{m.alias}
                      <span className="dim">{m.kind === "codex" ? "Codex" : "Claude"}{m.model ? ` · ${m.model}` : ""}</span>
                    </label>
                  );
                })}
              </div>
            ))}
            {!shown.length && <span className="dim">{x.chats.some((c) => c.members.length) ? tr("todo.searchNone") : tr("role.noChats")}</span>}
          </div>
        </div>
      )}
      <p className="rl-hint">{tr("role.holdersHint")}</p>
    </div>
  );
}

/** A role's row and, once picked, its card: written in place. `seed`: a new one, not saved yet. */
export function RoleCard({ x, home, places, onClose, onSaved, onOpenWorkflow }: { x: RoleAt; home: boolean; places?: Place[]; onClose: () => void; onSaved?: () => void; onOpenWorkflow?: (id: string) => void }) {
  const [r, setR] = useState<Role>(() => JSON.parse(JSON.stringify(x.r)));
  const [place, setPlace] = useState(() => (x.r.id ? "" : (places?.find((p) => p.shared)?.panel ?? places?.[0]?.panel ?? x.panel)));
  const [tools, setTools] = useState<string | null>(null);
  const isNew = !x.r.id;
  const [pending, setPending] = useState<Pending>({});
  const edited = JSON.stringify(r) !== JSON.stringify(x.r);
  const changed = edited || isNew || Object.keys(pending).length > 0;
  const set = (patch: Partial<Role>) => setR((o) => ({ ...o, ...patch }));
  const perm = (patch: Partial<Perms>) => setR((o) => ({ ...o, perms: { ...o.perms, ...patch } }));
  const off = r.perms.off ?? [];
  const who = holders(x);
  const shared = isNew ? !!places?.find((p) => p.panel === place)?.shared : r.scope === "shared";
  const save = () => {
    if (!r.name.trim()) return;
    if (edited || isNew) send({ t: "role_save", panel: isNew ? place : x.panel, role: r, scope: isNew ? (shared ? "shared" : "project") : r.scope });
    // Who holds it: each agent whose holding changed, with its other roles as they are.
    for (const c of x.chats)
      for (const m of c.members) {
        const on = pending[key(c, m)];
        if (on === undefined) continue;
        const rest = (m.roles ?? []).filter((id) => id !== x.r.id);
        send({ t: "ws_member_roles", panel: c.id, member: m.id, roles: on ? [...rest, x.r.id] : rest });
      }
    setPending({});
    onSaved?.();
    if (isNew) onClose();
  };
  const seg = <T extends string>(value: T, opts: T[], label: (v: T) => string, pick: (v: T) => void) => (
    <span className="tk-seg rl-seg">
      {opts.map((o) => (
        <button key={o} type="button" className={value === o ? "on" : ""} onClick={() => pick(o)}>{label(o)}</button>
      ))}
    </span>
  );
  return (
    <>
      <div className="tk-tr">
        <span className="tk-name">
          <span className="rl-chip">{r.name || tr("role.new")}</span>
          {isNew && <span className="tk-tag draft">{tr("tk.unsaved")}</span>}
          <span className="tk-cell dim">{x.r.duty}</span>
        </span>
        <span className="tk-cell">{who.length ? [...new Set(who.map((h) => "@" + h.m.alias))].join(" ") : isNew ? "" : <span className="rl-warn">{tr("role.noHolder")}</span>}</span>
        <span className="tk-cell">{!isNew && <PermTags p={x.r.perms} />}</span>
        <span className="tk-cell">{!isNew && tr(`role.pick.${x.r.pick}`)}</span>
        {home && <span className="tk-cell">{x.project}</span>}
        <span className="tk-acts" data-stop>
          <span className="tk-only-open">
            <button className="icon-btn" onClick={onClose} aria-label={tr("common.close")} title={tr("tk.backHint")}>
              <Icon name="close" size={14} />
            </button>
          </span>
        </span>
      </div>
      <div className="tk-card">
        <div className="tk-cbody rl-body">
          <div className="rl-grid">
            <label>{tr("role.name")}</label>
            <input value={r.name} onChange={(e) => set({ name: e.target.value })} placeholder={tr("role.namePh")} autoFocus={isNew} />
            <label>{tr("role.duty")}</label>
            <input value={r.duty} onChange={(e) => set({ duty: e.target.value })} placeholder={tr("role.dutyPh")} />
            <label>{tr("role.brief")}</label>
            <div>
              <textarea value={r.brief} onChange={(e) => set({ brief: e.target.value })} rows={4} placeholder={tr("role.briefPh")} />
              <p className="rl-hint">{tr("role.briefHint")}</p>
            </div>
            <label>{tr("role.pick")}</label>
            <div>
              {seg(r.pick, ["quota", "context", "order"] as Role["pick"][], (v) => tr(`role.pick.${v}`), (v) => set({ pick: v }))}
              <p className="rl-hint">{tr("role.pickHint")}</p>
            </div>
            <label>{tr("role.prefer")}</label>
            <div>
              {seg(r.prefer, ["", "claude", "codex"], (v) => (v ? (v === "claude" ? "Claude" : "Codex") : tr("role.prefer.any")), (v) => set({ prefer: v }))}
              <p className="rl-hint">{tr("role.preferHint")}</p>
            </div>
            <label>{tr("role.perms")}</label>
            <div>
              <p className="rl-lock">
                <Icon name="lock" size={12} /> {tr("role.lock")}
              </p>
              <div className="rl-perms">
                {GROUPS.map((g) => (
                  <div key={g.k} className={`rl-pg${g.later ? " later" : ""}${g.k === "manage" || g.k === "talk" ? " danger" : ""}`}>
                    <div className="rl-pgline">
                      <button type="button" role="switch" aria-checked={!!r.perms[g.k]} disabled={g.later} className={`rl-sw${r.perms[g.k] ? " on" : ""}`} onClick={() => perm({ [g.k]: !r.perms[g.k] } as Partial<Perms>)} />
                      <b>{tr(`role.g.${g.k}`)}</b>
                      <span className="dim">{tr(`role.gd.${g.k}`)}</span>
                      {g.later ? (
                        <span className="tk-tag">{tr("role.later")}</span>
                      ) : (
                        <button type="button" className="link-btn" onClick={() => setTools(tools === g.k ? null : g.k)} aria-expanded={tools === g.k}>
                          {tr("role.tools")} {g.tools.filter((t) => off.includes(t)).length ? `(${g.tools.filter((t) => !off.includes(t)).length}/${g.tools.length})` : ""}
                        </button>
                      )}
                    </div>
                    {tools === g.k && (
                      <div className="rl-tools">
                        {g.tools.map((t) => (
                          <label key={t}>
                            <input type="checkbox" disabled={!r.perms[g.k]} checked={!!r.perms[g.k] && !off.includes(t)} onChange={() => perm({ off: off.includes(t) ? off.filter((x) => x !== t) : [...off, t] })} />
                            <code>{t}</code>
                          </label>
                        ))}
                      </div>
                    )}
                  </div>
                ))}
                <div className="rl-pg">
                  <div className="rl-pgline">
                    <b className="rl-pad">{tr("role.files")}</b>
                    {seg(r.perms.files, ["agent", "read_only", "read_write"] as Files[], (v) => tr(`role.files.${v}`), (v) => perm({ files: v }))}
                  </div>
                  <p className="rl-hint rl-pad">{tr("role.filesHint")}</p>
                </div>
              </div>
            </div>
            <label>{isNew ? tr("role.where") : tr("role.scope")}</label>
            <div>
              {isNew && places ? (
                <select value={place} onChange={(e) => setPlace(e.target.value)}>
                  {places.map((p) => (
                    <option key={p.panel} value={p.panel}>{p.label}</option>
                  ))}
                </select>
              ) : (
                <>
                  {seg(r.scope, ["project", "shared"] as Role["scope"][], (v) => tr(`role.scope.${v}`), (v) => set({ scope: v }))}
                  <p className="rl-hint">{tr("role.scopeHint")}</p>
                </>
              )}
            </div>
            {!isNew && (
              <>
                <label>{tr("role.holders")}</label>
                <Holders x={x} id={r.id} pending={pending} setPending={setPending} />
                <label>{tr("role.usedIn")}</label>
                <div className="rl-used">
                  {(x.usedIn ?? []).map((u) => (
                    <button key={u.id} type="button" className="rl-wf" onClick={() => onOpenWorkflow?.(u.id)}>
                      <Icon name="workflow" size={12} /> {u.name} <span className="dim">{tr("role.usedSteps", { steps: u.steps.join(tr("common.listSep")) })}</span>
                    </button>
                  ))}
                  {!x.usedIn?.length && <span className="dim">{tr("role.usedNone")}</span>}
                </div>
                <label>{tr("role.log")}</label>
                <div className="rl-log">
                  {[...x.r.log].reverse().slice(0, 6).map((c, i) => (
                    <div key={i}>
                      <span className="mono dim">{new Date(c.at).toLocaleString()}</span> {c.what.map(logWords).join(tr("common.listSep"))}
                    </div>
                  ))}
                </div>
              </>
            )}
          </div>
          <div className="rl-foot">
            {!isNew && (
              <button className="tk-btn danger" onClick={() => confirm(tr("role.deleteConfirm", { name: x.r.name })) && (send({ t: "role_delete", panel: x.panel, id: x.r.id }), onClose())}>
                <Icon name="trash" size={12} /> {tr("common.delete")}
              </button>
            )}
            <span className="tk-sp" />
            {changed && !isNew && <button className="tk-btn" onClick={() => (setR(JSON.parse(JSON.stringify(x.r))), setPending({}))}>{tr("common.cancel")}</button>}
            <button className="tk-btn pri" disabled={!changed || !r.name.trim()} onClick={save}>{tr("scope.save")}</button>
          </div>
        </div>
      </div>
    </>
  );
}
