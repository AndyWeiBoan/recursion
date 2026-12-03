// One look for every "what may the agents use" list: a filter, how many are ticked, five rows in
// sight (the rest scroll), a tick per row and, where there is something to read, a preview.
// Used for a project's guidance files and MCP servers; Rules, Skills and roles will use it too.
// Below the project (a chat, an agent) a row follows the layer above unless that layer changed it:
// then it says so, and can go back (`layer`). Above the agents (a project, a chat) a row can fold
// out who of the layer below has it and why (`below`): this layer decides for all of them, but
// one that set the row itself keeps its own, unless the human says otherwise when changing it.
import { useState } from "react";
import { t } from "./i18n";
import { Icon } from "./icons";

export type PickItem = {
  id: string;
  /** Shown as `dir/` dimmed and the name bright when it is a path. */
  label: string;
  /** On the right: lines, a status… */
  meta?: React.ReactNode;
  /** Before the name: a status dot… */
  lead?: React.ReactNode;
};

/** A layer's own changes to the one above: on or off by id; what isn't named follows above. */
export type Overrides = Record<string, boolean>;

/** `base` with each layer's changes applied, nearest last (as the daemon does). */
export function layered(base: string[], layers: (Overrides | undefined)[]): string[] {
  let out = [...base];
  for (const l of layers)
    for (const [id, on] of Object.entries(l ?? {})) {
      if (on && !out.includes(id)) out.push(id);
      if (!on) out = out.filter((x) => x !== id);
    }
  return out;
}

/** Below the top layer: what the layer above gives (`base`), where each of those comes from,
 *  and this layer's own changes. */
export type Layer = {
  base: string[];
  from: (id: string) => string;
  own: Overrides;
  onOwn: (o: Overrides) => void;
};

/** The layer below this one (a project's chats, a chat's agents): each follows this layer, but
 *  for the rows it set itself. */
export type Below = {
  members: { key: string; name: string; mark?: React.ReactNode; own: Overrides }[];
  /** "all agents", "2/3 agents"… */
  count: (n: number, total: number) => string;
  /** Who is told: "@claude", "Chat 2"… joined. */
  noun: string;
  /** The reminder's "change them too": these members' own setting of `id` goes. */
  clear: (id: string, keys: string[]) => void;
  /** A tick in a folded-out row: on or off just for that member, or (null) following this layer. */
  set: (key: string, id: string, on: boolean | null) => void;
};

/** `action`: a button for the list's own page (e.g. managing MCP servers), beside the filter.
 *  Always the same height, empty or not, so switching tabs doesn't move what is below.
 *  With `layer`, what is on comes from it, and `picked` / `onChange` are not used. */
export function PickList({ items, picked = [], onChange, onOpen, search, empty, action, layer, below }: { items: PickItem[]; picked?: string[]; onChange?: (p: string[]) => void; onOpen?: (id: string) => void; search: string; empty: React.ReactNode; action?: React.ReactNode; layer?: Layer; below?: Below }) {
  const [q, setQ] = useState("");
  const [open, setOpen] = useState<Set<string>>(new Set());
  // A change that some of the layer below set otherwise: asked about under its row.
  const [asking, setAsking] = useState<{ id: string; on: boolean } | null>(null);
  const folds = !!below?.members.length;
  if (!items.length)
    return (
      <div className="picks picks-none">
        <span>{empty}</span>
        {action}
      </div>
    );
  const shown = items.filter((f) => f.label.toLowerCase().includes(q.trim().toLowerCase()));
  const isOn = (id: string) => (layer ? (layer.own[id] ?? layer.base.includes(id)) : picked.includes(id));
  const toggle = (id: string, on: boolean) => {
    if (!layer) return onChange?.(on ? [...picked.filter((p) => p !== id), id] : picked.filter((p) => p !== id));
    // Back to what the layer above says is following it again.
    const { [id]: _, ...rest } = layer.own;
    layer.onOwn(on === layer.base.includes(id) ? rest : { ...rest, [id]: on });
  };
  // 全選／全不選: every row in sight (the filter narrows it). A layer below a project keeps only
  // what differs from the one above as its own; the layer below keeps what it set itself.
  const all = (on: boolean) => {
    const ids = shown.map((f) => f.id);
    if (!layer) return onChange?.(on ? [...picked.filter((p) => !ids.includes(p)), ...ids] : picked.filter((p) => !ids.includes(p)));
    const own = { ...layer.own };
    for (const id of ids) {
      if (on === layer.base.includes(id)) delete own[id];
      else own[id] = on;
    }
    layer.onOwn(own);
  };
  const reset = (id: string) => {
    const { [id]: _, ...rest } = layer!.own;
    layer!.onOwn(rest);
  };
  // Members below that set `id` themselves, otherwise than `on`.
  const odd = (id: string, on: boolean) => (below?.members ?? []).filter((m) => m.own[id] !== undefined && m.own[id] !== on);
  const tick = (id: string, on: boolean) => {
    if (odd(id, on).length) {
      setAsking({ id, on });
      setOpen((s) => new Set(s).add(id));
    } else toggle(id, on);
  };
  const fold = (id: string) =>
    setOpen((s) => {
      const n = new Set(s);
      if (!n.delete(id)) n.add(id);
      return n;
    });
  return (
    <div className="picks">
      <div className="picks-tools">
        <label className="picks-search">
          <Icon name="search" size={14} />
          <input value={q} onChange={(e) => setQ(e.target.value)} placeholder={search} spellCheck={false} />
        </label>
        <span className="dim">{t("pick.picked", { n: items.filter((f) => isOn(f.id)).length })}</span>
        {(layer || onChange) && items.length > 1 && (
          <span className="picks-bulk">
            <button type="button" onClick={() => all(true)} disabled={!shown.length || shown.every((f) => isOn(f.id))} title={t(q.trim() ? "pick.allShownHint" : "pick.allHint")}>
              {t("pick.all")}
            </button>
            <button type="button" onClick={() => all(false)} disabled={!shown.some((f) => isOn(f.id))} title={t(q.trim() ? "pick.noneShownHint" : "pick.noneHint")}>
              {t("pick.none")}
            </button>
          </span>
        )}
        {action}
      </div>
      <div className="picks-list" role="list">
        {shown.map((f) => {
          const on = isOn(f.id);
          const own = !!layer && f.id in layer.own;
          const cut = f.label.lastIndexOf("/") + 1;
          const has = (below?.members ?? []).filter((m) => m.own[f.id] ?? on);
          const total = below?.members.length ?? 0;
          const ask = asking?.id === f.id ? asking : null;
          return (
            <div key={f.id} className="pick-item" role="listitem">
            <div className={`pick-row${on ? " on" : ""}${layer && !own ? " inherited" : ""}${folds ? " folds" : ""}`}>
              {folds && (
                <button type="button" className={`pick-fold${open.has(f.id) ? " open" : ""}`} onClick={() => fold(f.id)} aria-expanded={open.has(f.id)} aria-label={t("layer.who")}>
                  <Icon name="expand" size={12} />
                </button>
              )}
              <input type="checkbox" checked={on} onChange={(e) => tick(f.id, e.target.checked)} aria-label={f.label} />
              <span className="pick-name">
                {f.lead}
                {onOpen ? (
                  <button type="button" onClick={() => onOpen(f.id)} title={t("pick.preview", { name: f.label })}>
                    <span className="dim">{f.label.slice(0, cut)}</span>
                    <b>{f.label.slice(cut)}</b>
                  </button>
                ) : (
                  <b>{f.label}</b>
                )}
              </span>
              <span className="dim pick-meta">
                {layer &&
                  (own ? (
                    <>
                      <span className="pick-src own">{t("layer.own")}</span>
                      <button type="button" className="pick-reset" onClick={() => reset(f.id)}>
                        {t("layer.reset")}
                      </button>
                    </>
                  ) : (
                    <span className="pick-src">{layer.from(f.id)}</span>
                  ))}
                {folds ? (
                  <span className={`pick-count${has.length && has.length < total ? " some" : ""}`}>{below!.count(has.length, total)}</span>
                ) : (
                  f.meta
                )}
              </span>
              {onOpen ? (
                <button type="button" className="pick-eye" onClick={() => onOpen(f.id)} aria-label={t("pick.preview", { name: f.label })}>
                  <Icon name="preview" size={14} />
                </button>
              ) : (
                <span />
              )}
            </div>
            {ask && (
              <div className="pick-ask">
                {(() => {
                  // At most three names, then how many in all: the list below has every one.
                  const names = odd(f.id, ask.on).map((m) => m.name);
                  const who = names.slice(0, 3).join(t("common.listSep")) + (names.length > 3 ? t("layer.andMore", { n: names.length, noun: below!.noun }) : "");
                  return <span title={names.join(t("common.listSep"))}>{t(ask.on ? "layer.askOn" : "layer.askOff", { name: f.label, who })}</span>;
                })()}
                <span className="pick-ask-acts">
                  <button type="button" className="primary" onClick={() => (toggle(f.id, ask.on), setAsking(null))}>
                    {t("layer.onlyOthers", { noun: below!.noun })}
                  </button>
                  <button
                    type="button"
                    onClick={() => {
                      toggle(f.id, ask.on);
                      below!.clear(f.id, odd(f.id, ask.on).map((m) => m.key));
                      setAsking(null);
                    }}
                  >
                    {t("layer.allToo")}
                  </button>
                  <button type="button" className="ghost" onClick={() => setAsking(null)}>
                    {t("common.cancel")}
                  </button>
                </span>
              </div>
            )}
            {folds && open.has(f.id) && (
              <div className="pick-who">
                {below!.members.map((m) => {
                  const mine = m.own[f.id];
                  const yes = mine ?? on;
                  return (
                    <div key={m.key} className={`pick-who-row${yes ? " yes" : ""}`}>
                      {/* Ticked the way this layer has it: following again; otherwise just for it. */}
                      <input type="checkbox" checked={yes} onChange={(e) => below!.set(m.key, f.id, e.target.checked === on ? null : e.target.checked)} aria-label={`${m.name} ${f.label}`} />
                      <span className="pick-who-mark">{m.mark}</span>
                      <span>
                        {m.name} <span className={`pick-why${mine !== undefined ? " own" : ""}`}>{mine === undefined ? t("layer.follows") : t(mine ? "layer.ownOn" : "layer.ownOff")}</span>
                      </span>
                      {mine !== undefined ? (
                        <button type="button" className="pick-reset" onClick={() => below!.set(m.key, f.id, null)}>
                          {t("layer.reset")}
                        </button>
                      ) : (
                        <span />
                      )}
                    </div>
                  );
                })}
              </div>
            )}
            </div>
          );
        })}
        {shown.length === 0 && <div className="picks-empty">{t("pick.noMatch")}</div>}
      </div>
    </div>
  );
}

/** Tabs over such lists, each with its count.
 *  `sub`: the second level, under a first one. */
export function PickTabs<K extends string>({ tabs, on, pick, sub }: { tabs: { id: K; label: string; n?: React.ReactNode }[]; on: K; pick: (k: K) => void; sub?: boolean }) {
  return (
    <div className={`pick-tabs${sub ? " sub" : ""}`} role="tablist">
      {tabs.map((x) => (
        <button key={x.id} type="button" role="tab" aria-selected={on === x.id} className={on === x.id ? "on" : ""} onClick={() => pick(x.id)}>
          {x.label}
          {x.n !== undefined && <span className="dim">{x.n}</span>}
        </button>
      ))}
    </div>
  );
}
