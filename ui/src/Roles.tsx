// 任務 › 角色: roles (roles.rs), a row each rising into its card like a workflow's. A role says
// who does a kind of step and what an agent holding it may do; the human writes it and, here or in
// an agent's settings, puts it on agents. Only the human: no agent widens what it or another may do.
// Its card: what the role is on the left (brief, tools, files), who uses it and where on the right.
import { useState } from "react";
import { send, useLibrary } from "./client";
import { useKnowledge } from "./knowledge";
import { t as tr } from "./i18n";
import { Icon } from "./icons";
import type { Member } from "./types";
import { Avatar } from "./WorkspaceView";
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
  { k: "master", make: () => ({ ...blankRole(), name: tr("role.t.master"), duty: tr("role.t.masterDuty"), brief: tr("role.t.masterBrief"), prefer: "claude", pick: "order", perms: base() }) },
];

/** Who holds it, across the chats it may be held in. */
export function holders(x: RoleAt) {
  return x.chats.flatMap((c) => c.members.filter((m) => m.roles?.includes(x.r.id)).map((m) => ({ chat: c, m })));
}

function logWords(what: string) {
  const [k, v, w] = what.split(":");
  if (what === "created") return tr("role.log.created");
  if (v === undefined) return tr(`role.log.${k}`);
  const onOff = (x: string) => tr(x === "on" ? "role.on" : "role.off");
  if (k === "tool") return `${v} → ${onOff(w)}`;
  if (k === "files") return `${tr("role.files")} → ${tr(`role.fs.${v}`)}`;
  if (k === "skill") return `Skill ${v} → ${onOff(w)}`;
  if (k === "knowledge") return `Knowledge → ${onOff(w)}`;
  if (k === "pick") return `${tr("role.pick")} → ${tr(`role.pick.${v}`)}`;
  if (k === "scope") return `${tr("role.scope")} → ${tr(`role.scope.${v}`)}`;
  return `${tr(`role.g.${k}`)} → ${onOff(v)}`;
}

/** Changes to who holds a role, not saved yet: chat/member → holds. */
type Pending = Record<string, boolean>;
const key = (c: Chat, m: Member) => `${c.id}/${m.id}`;

/** What an agent holding it carries the whole time: standing instructions, Skills (added to its
 *  own, whatever its settings say), Knowledge items it is pointed to. */
function Carries({ r, set }: { r: Role; set: (p: Partial<Role>) => void }) {
  const lib = useLibrary("skill");
  const k = useKnowledge();
  const [q, setQ] = useState("");
  const [picking, setPicking] = useState<"skill" | "knowledge" | null>(null);
  const skills = r.skills ?? [];
  const know = r.knowledge ?? [];
  const items = k?.items ?? [];
  const toggle = (list: string[], v: string) => (list.includes(v) ? list.filter((x) => x !== v) : [...list, v]);
  const words = q.trim().toLowerCase();
  const choices =
    picking === "skill"
      ? (lib?.items ?? []).filter((i) => !words || i.name.toLowerCase().includes(words) || (i.description ?? "").toLowerCase().includes(words)).map((i) => ({ v: i.name, text: i.name, sub: i.description ?? "", on: skills.includes(i.name) }))
      : items.filter((i) => !words || i.name.toLowerCase().includes(words) || i.group.toLowerCase().includes(words)).map((i) => ({ v: i.id, text: i.name, sub: [tr(`know.kind.${i.kind}`), i.group].filter(Boolean).join(" · "), on: know.includes(i.id) }));
  const pick = (v: string) => (picking === "skill" ? set({ skills: toggle(skills, v) }) : set({ knowledge: toggle(know, v) }));
  return (
    <div className="rl-sec">
      <div className="rl-lab">
        {tr("role.carries")}
        <span className="rl-hint">{tr("role.carriesHint")}</span>
      </div>
      <div className="rl-carry">
        <div className="rl-crow">
          <span className="rl-cname">{tr("role.instructions")}</span>
          <textarea className="rl-in" rows={3} value={r.instructions ?? ""} onChange={(e) => set({ instructions: e.target.value })} placeholder={tr("role.instructionsPh")} />
        </div>
        <div className="rl-crow">
          <span className="rl-cname">Skills</span>
          <span className="rl-chips">
            {skills.map((s) => (
              <span key={s} className="rl-cchip">
                {s}
                <button type="button" onClick={() => set({ skills: skills.filter((x) => x !== s) })} aria-label={tr("common.delete")}>
                  <Icon name="close" size={9} />
                </button>
              </span>
            ))}
            <button type="button" className="rl-add" onClick={() => (setQ(""), setPicking(picking === "skill" ? null : "skill"))}>＋ Skill</button>
          </span>
        </div>
        <div className="rl-crow">
          <span className="rl-cname">{tr("role.knowledge")}</span>
          <span className="rl-chips">
            {know.map((id) => (
              <span key={id} className="rl-cchip">
                {items.find((i) => i.id === id)?.name ?? tr("role.gone")}
                <button type="button" onClick={() => set({ knowledge: know.filter((x) => x !== id) })} aria-label={tr("common.delete")}>
                  <Icon name="close" size={9} />
                </button>
              </span>
            ))}
            <button type="button" className="rl-add" onClick={() => (setQ(""), setPicking(picking === "knowledge" ? null : "knowledge"))}>＋ {tr("role.knowledge")}</button>
          </span>
        </div>
        {picking && (
          <div className="rl-picker">
            <input className="rl-in" autoFocus value={q} onChange={(e) => setQ(e.target.value)} placeholder={tr(picking === "skill" ? "role.findSkill" : "role.findKnowledge")} onKeyDown={(e) => e.key === "Escape" && (e.stopPropagation(), setPicking(null))} />
            <div className="rl-plist2">
              {choices.map((c) => (
                <label key={c.v} className="rl-prow2">
                  <input type="checkbox" checked={c.on} onChange={() => pick(c.v)} />
                  <span>{c.text}</span>
                  {c.sub && <span className="dim rl-csub">{c.sub}</span>}
                </label>
              ))}
              {!choices.length && <p className="dim rl-small">{tr(picking === "skill" ? "role.noSkills" : "role.noKnowledge")}</p>}
            </div>
          </div>
        )}
      </div>
    </div>
  );
}

/** The table's row of a role (hidden once its card is open: the card has its own head). */
function RoleRow({ x }: { x: RoleAt }) {
  const who = holders(x);
  const f = x.r.perms.files;
  return (
    <div className="tk-tr">
      <span className="tk-name">
        <b>{x.r.name}</b>
        {x.r.scope === "shared" && <span className="tk-tag">{tr("role.scope.shared")}</span>}
      </span>
      <span className="tk-cell dim">{x.r.duty}</span>
      <span className="rl-faces">
        {who.slice(0, 5).map(({ chat, m }) => (
          <span key={chat.id + m.id} title={`@${m.alias} · ${chat.name}`}>
            <Avatar m={m} size={18} />
          </span>
        ))}
        {who.length > 5 && <span className="dim">+{who.length - 5}</span>}
        {!who.length && <span className="rl-warn">{tr("role.noHolder")}</span>}
      </span>
      <span className={`rl-fs${f === "read_only" ? " ro" : ""}`}>{tr(`role.fs.${f}`)}</span>
      <span className="dim rl-chev">›</span>
    </div>
  );
}

/** A role's row and, once picked, its card: written in place. A new one (no id) is a card only. */
export function RoleCard({ x, places, onClose, onSaved, onOpenWorkflow }: { x: RoleAt; home?: boolean; places?: Place[]; onClose: () => void; onSaved?: () => void; onOpenWorkflow?: (id: string) => void }) {
  const [r, setR] = useState<Role>(() => JSON.parse(JSON.stringify(x.r)));
  const [place, setPlace] = useState(() => (x.r.id ? "" : (places?.find((p) => p.shared)?.panel ?? places?.[0]?.panel ?? x.panel)));
  const [tools, setTools] = useState<string | null>(null);
  const [pending, setPending] = useState<Pending>({});
  const [adding, setAdding] = useState(false);
  const [q, setQ] = useState("");
  const isNew = !x.r.id;
  const edited = JSON.stringify(r) !== JSON.stringify(x.r);
  const changed = edited || Object.keys(pending).length > 0;
  const set = (patch: Partial<Role>) => setR((o) => ({ ...o, ...patch }));
  const perm = (patch: Partial<Perms>) => setR((o) => ({ ...o, perms: { ...o.perms, ...patch } }));
  const off = r.perms.off ?? [];
  const shared = isNew ? !!places?.find((p) => p.panel === place)?.shared : r.scope === "shared";
  const holds = (c: Chat, m: Member) => pending[key(c, m)] ?? !!m.roles?.includes(x.r.id);
  const toggle = (c: Chat, m: Member) => {
    const next = { ...pending, [key(c, m)]: !holds(c, m) };
    if (next[key(c, m)] === !!m.roles?.includes(x.r.id)) delete next[key(c, m)];
    setPending(next);
  };
  const who = x.chats.flatMap((c) => c.members.filter((m) => holds(c, m)).map((m) => ({ chat: c, m })));
  const many = x.chats.length > 1;
  const words = q.trim().toLowerCase();
  const pickable = x.chats.map((c) => ({ c, ms: c.members.filter((m) => !words || m.alias.toLowerCase().includes(words) || c.name.toLowerCase().includes(words)) })).filter((g) => g.ms.length);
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
  const cancel = () => (isNew ? onClose() : (setR(JSON.parse(JSON.stringify(x.r))), setPending({})));
  const used = (x.usedIn ?? []).map((u) => `${u.name} · ${tr("role.usedSteps", { steps: u.steps.join(tr("common.listSep")) })}`);
  return (
    <>
      {!isNew && <RoleRow x={x} />}
      <div className="tk-card rl-card">
        <div className="rl-ch">
          <input className="rl-title" value={r.name} onChange={(e) => set({ name: e.target.value })} placeholder={tr("role.namePh")} autoFocus={isNew} aria-label={tr("role.name")} />
          {isNew && places ? (
            <select className="rl-select" value={place} onChange={(e) => setPlace(e.target.value)} aria-label={tr("role.where")}>
              {places.map((p) => (
                <option key={p.panel} value={p.panel}>{p.label}</option>
              ))}
            </select>
          ) : (
            <button type="button" className="rl-scope" onClick={() => set({ scope: r.scope === "shared" ? "project" : "shared" })} title={tr("role.scopeHint")}>
              {tr(`role.scope.${r.scope}`)} <Icon name="dropdown" size={10} />
            </button>
          )}
          <span className="tk-sp" />
          <button className="icon-btn" onClick={onClose} aria-label={tr("common.close")} title={tr("tk.backHint")}>
            <Icon name="close" size={14} />
          </button>
        </div>
        <div className="rl-cb">
          <div className="rl-main">
            <div className="rl-sec">
              <div className="rl-lab">{tr("role.duty")}</div>
              <input className="rl-in" value={r.duty} onChange={(e) => set({ duty: e.target.value })} placeholder={tr("role.dutyPh")} />
            </div>
            <div className="rl-sec">
              <div className="rl-lab">
                {tr("role.brief")}
                <span className="rl-hint">{tr("role.briefHint")}</span>
              </div>
              <textarea className="rl-in" value={r.brief} onChange={(e) => set({ brief: e.target.value })} rows={3} placeholder={tr("role.briefPh")} />
            </div>
            <Carries r={r} set={set} />
            <div className="rl-sec">
              <div className="rl-lab">
                {tr("role.perms")}
                <span className="rl-hint">🔒 {tr("role.onlyYou")}</span>
              </div>
              <div className="rl-plist">
                {GROUPS.filter((g) => !g.later).map((g) => {
                  const on = !!r.perms[g.k];
                  const n = g.tools.filter((t) => !off.includes(t)).length;
                  return (
                    <div key={g.k}>
                      <div className={`rl-prow${on ? " on" : ""}`} role="checkbox" aria-checked={on} tabIndex={0} onClick={() => perm({ [g.k]: !on } as Partial<Perms>)} onKeyDown={(e) => e.key === " " && (e.preventDefault(), perm({ [g.k]: !on } as Partial<Perms>))}>
                        <span className="rl-ck">{on && <Icon name="check" size={10} />}</span>
                        <span className="rl-pn">{tr(`role.g.${g.k}`)}</span>
                        <span className="rl-pd">{tr(`role.gd.${g.k}`)}</span>
                        <button type="button" className="rl-more" onClick={(e) => (e.stopPropagation(), setTools(tools === g.k ? null : g.k))} aria-expanded={tools === g.k}>
                          {tr("role.nTools", { n: on ? n : g.tools.length })} {tools === g.k ? "⌄" : "›"}
                        </button>
                      </div>
                      {tools === g.k && (
                        <div className="rl-sub">
                          {g.tools.map((t) => (
                            <button key={t} type="button" disabled={!on} className={`rl-tool${!on || off.includes(t) ? " off" : ""}`} onClick={() => perm({ off: off.includes(t) ? off.filter((x) => x !== t) : [...off, t] })}>
                              {t}
                            </button>
                          ))}
                        </div>
                      )}
                    </div>
                  );
                })}
                <div className="rl-later">{tr("role.laterLine")}</div>
              </div>
            </div>
            <div className="rl-sec">
              <div className="rl-lab">{tr("role.files")}</div>
              <span className="tk-seg rl-seg">
                {(["agent", "read_only", "read_write"] as Files[]).map((v) => (
                  <button key={v} type="button" className={r.perms.files === v ? "on" : ""} onClick={() => perm({ files: v })}>{tr(`role.files.${v}`)}</button>
                ))}
              </span>
              <p className="rl-fdesc">{tr(`role.fd.${r.perms.files}`)}</p>
              {r.perms.files === "read_only" && used.length > 0 && <p className="rl-fwarn">⚠ {tr("role.fwarn", { steps: used.join("、") })}</p>}
            </div>
            <div className="rl-sec">
              <div className="rl-lab">{tr("role.handOut")}</div>
              <div className="rl-picks">
                <label>
                  {tr("role.pick")}
                  <select className="rl-select" value={r.pick} onChange={(e) => set({ pick: e.target.value as Role["pick"] })}>
                    {(["quota", "context", "order"] as Role["pick"][]).map((v) => (
                      <option key={v} value={v}>{tr(`role.pick.${v}`)}</option>
                    ))}
                  </select>
                </label>
                <label>
                  {tr("role.prefer")}
                  <select className="rl-select" value={r.prefer} onChange={(e) => set({ prefer: e.target.value })}>
                    <option value="">{tr("role.prefer.any")}</option>
                    <option value="claude">Claude</option>
                    <option value="codex">Codex</option>
                  </select>
                </label>
              </div>
            </div>
          </div>
          <div className="rl-aside">
            {!isNew && (
              <>
                <div className="rl-sec">
                  <div className="rl-lab">
                    {tr("role.holders")}
                    <span className="rl-hint">{who.length}</span>
                  </div>
                  {who.map(({ chat: c, m }) => (
                    <div key={c.id + m.id} className="rl-wrow">
                      <Avatar m={m} size={18} />@{m.alias}
                      {many && <small>{c.name}</small>}
                      <button type="button" className="rl-x" onClick={() => toggle(c, m)} aria-label={tr("role.unhold", { alias: m.alias })}>
                        <Icon name="close" size={10} />
                      </button>
                    </div>
                  ))}
                  {!who.length && <p className="rl-warn">{tr("role.noHolder")}</p>}
                  <button type="button" className="rl-add" onClick={() => setAdding((a) => !a)} aria-expanded={adding}>
                    ＋ {tr("role.assign")}
                  </button>
                  {adding && (
                    <div className="rl-picker">
                      <input className="rl-in" autoFocus value={q} onChange={(e) => setQ(e.target.value)} placeholder={tr("role.findAgent")} onKeyDown={(e) => e.key === "Escape" && (e.stopPropagation(), setAdding(false))} />
                      <div className="rl-plist2">
                        {pickable.map(({ c, ms }) => (
                          <div key={c.id}>
                            {many && <div className="rl-pname">{c.name}</div>}
                            {ms.map((m) => (
                              <label key={m.id} className="rl-prow2">
                                <input type="checkbox" checked={holds(c, m)} onChange={() => toggle(c, m)} />
                                <Avatar m={m} size={16} />@{m.alias}
                              </label>
                            ))}
                          </div>
                        ))}
                        {!pickable.length && <p className="dim">{x.chats.some((c) => c.members.length) ? tr("todo.searchNone") : tr("role.noChats")}</p>}
                      </div>
                    </div>
                  )}
                </div>
                <div className="rl-sec">
                  <div className="rl-lab">{tr("role.usedIn")}</div>
                  {(x.usedIn ?? []).map((u) => (
                    <button key={u.id} type="button" className="rl-used" onClick={() => onOpenWorkflow?.(u.id)}>
                      <span>{u.name}</span>
                      <small>{tr("role.usedSteps", { steps: u.steps.join(tr("common.listSep")) })}</small>
                    </button>
                  ))}
                  {!x.usedIn?.length && <p className="dim rl-small">{tr("role.usedNone")}</p>}
                </div>
                <div className="rl-sec">
                  <div className="rl-lab">{tr("role.log")}</div>
                  <div className="rl-log">
                    {[...x.r.log].reverse().slice(0, 6).map((c, i) => (
                      <div key={i}>
                        <time>{new Date(c.at).toLocaleString(undefined, { month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit" })}</time>
                        <span>{c.what.map(logWords).join(tr("common.listSep"))}</span>
                      </div>
                    ))}
                  </div>
                </div>
              </>
            )}
            {isNew && <p className="dim rl-small">{tr("role.newAside")}</p>}
          </div>
        </div>
        <div className="rl-cf">
          {!isNew && (
            <button className="rl-del" onClick={() => confirm(tr("role.deleteConfirm", { name: x.r.name })) && (send({ t: "role_delete", panel: x.panel, id: x.r.id }), onClose())}>
              {tr("common.delete")}
            </button>
          )}
          <span className="tk-sp" />
          {changed && <span className="rl-dirty">{tr("role.dirty")}</span>}
          {(changed || isNew) && <button className="tk-btn" onClick={cancel}>{tr("common.cancel")}</button>}
          <button className="tk-btn pri" disabled={!(changed || isNew) || !r.name.trim()} onClick={save}>{tr("scope.save")}</button>
        </div>
      </div>
    </>
  );
}
