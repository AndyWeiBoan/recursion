// Who does a task, picked from a list: anyone, a member, a role, or an agent on a model.
import { useEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { useModels } from "./client";
import { t as tr } from "./i18n";
import { Icon } from "./icons";
import type { Assign, Role } from "./rolesStore";
import type { Member } from "./types";

/** 誰做, picked from a list that stays usable however many members and roles there are: a filter
 *  on top, members, then roles by where they are (shared ones first), each with its duty. */
/** Who does a step: anyone, a member or a role, found by typing. `children` is the button's face
 *  instead of who it is now (a run's 改派). */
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

export function WhoPicker({ value, onPick, members, roles, children, title, run }: { value: string; onPick: (v: string) => void; members: Member[]; roles: Role[]; children?: React.ReactNode; title?: string; run?: boolean }) {
  const picks = usePicks();
  const btn = useRef<HTMLButtonElement>(null);
  const [at, setAt] = useState<{ left: number; top: number; up: boolean } | null>(null);
  const [q, setQ] = useState("");
  const [hi, setHi] = useState(0);
  const role = value.startsWith("r:") ? roles.find((r) => r.id === value.slice(2)) : undefined;
  // In a run "anyone" is an agent on the usual model.
  const anyone = run ? tr("run.pick.usual") : tr("auto.anyone");
  const label = !value ? anyone : value.startsWith("a:") ? pickWords(value.slice(2), picks) : value.startsWith("m:") ? `@${members.find((m) => m.id === value.slice(2))?.alias ?? "?"}` : role ? tr("role.as", { name: role.name }) : tr("role.gone");
  const words = q.trim().toLowerCase();
  const hit = (...xs: (string | undefined)[]) => !words || xs.some((x) => x?.toLowerCase().includes(words));
  type Opt = { v: string; text: string; sub?: string; head?: string };
  const opts: Opt[] = [];
  if (hit(anyone)) opts.push({ v: "", text: anyone });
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

export const whoValue = (t: { assign?: Assign }) => (typeof t.assign !== "object" ? "" : "member" in t.assign ? "m:" + t.assign.member : "agent" in t.assign ? "a:" + t.assign.agent : "r:" + t.assign.role);
export const whoAssign = (v: string): Assign => (v.startsWith("m:") ? { member: v.slice(2) } : v.startsWith("a:") ? { agent: v.slice(2) } : v.startsWith("r:") ? { role: v.slice(2) } : "anyone");
