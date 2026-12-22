// A chat's Materials › Knowledge: what its agents can look up, by kind (chips, as in Docs) and by
// where it comes from — the groups the project ticks (自動) and what was referenced by hand here.
// Read-only: cards say what an item says and which version; changing it is done in Home.
import { WikiViewer } from "./WikiViews";
import { Fragment, useEffect, useMemo, useState } from "react";
import { createPortal } from "react-dom";
import { overlay } from "./browsers";
import { useCardPlace } from "./TodoCard";
import { copyText } from "./clipboard";
import { send, toast, useSnapshot } from "./client";
import { t } from "./i18n";
import { Icon } from "./icons";
import { ItemView, when } from "./Knowledge";
import { bodyLabel, groupsOf, KIND_ICON, KINDS, kindName, matches, openInHome, rowsOf, seenBy, useHistory, useKnowledge, within, type KData, type KRow } from "./knowledgeStore";
import { openForeignRecap, openRecap } from "./recaps";
import { RecapPane, RecapViewer, useRecapSplit, WikiPane } from "./RecapViews";
import { chatsOf, type Member, type Workspace } from "./types";
import { Modal } from "./WorkspaceView";
import { QuoteButton, startRefDrag, type Payload } from "./refs";
import { openSessionSettings } from "./ScopeSettings";

/** How many of the project's own come first before "show all". */
const AUTO_SHOWN = 5;
type Chip = "all" | KRow["kind"];

export function KnowledgePane({ panel, ws, query, byId }: { panel: string; ws: Workspace; query: string; byId: Map<string, Member> }) {
  const d = useKnowledge();
  const { state } = useSnapshot();
  const project = state?.sessions.find((s) => chatsOf(s, state).some((c) => c.panel === panel));
  const [chip, setChip] = useState<Chip>("all");
  const [all, setAll] = useState(false);
  const [picking, setPicking] = useState(false);
  const [card, setCard] = useState<string | null>(null);
  // The Wiki chip counts the chat's own Wiki too.
  const split = useRecapSplit(panel, ws);
  // Referenced groups folded away (open at first).
  const [shut, setShut] = useState<Set<string>>(new Set());
  const fold = (id: string) => setShut((p) => (p.has(id) ? (p.delete(id), new Set(p)) : new Set(p.add(id))));
  const rows = useMemo(() => (d ? rowsOf(d) : []), [d]);
  const seen = useMemo(() => (d && project ? seenBy(d, rows, project.id, panel) : null), [d, rows, project?.id, panel]);
  if (!d || !seen || !project) return <p className="dim td-empty">{t("common.loading")}</p>;
  // This project's own recaps have their cards (and what is done to them) under 回顧.
  const own = (r: KRow) => r.recap?.project === project.id || r.decisions?.project === project.id || r.memory?.project === project.id;
  const pick = (list: KRow[]) => list.filter((r) => (chip === "all" || r.kind === chip) && matches(r, query) && !((chip === "recap" || chip === "decisions" || chip === "memory") && own(r))).sort((a, b) => b.updated - a.updated);
  const auto = pick(seen.auto);
  const manual = pick(seen.manual);
  const n = (k: Chip) => [...seen.auto, ...seen.manual].filter((r) => k === "all" || r.kind === k).length;
  // A recap of this chat (recap numbers are the project's: another chat of it has its own ones).
  const here = (r: KRow) => !!r.recap && own(r) && (ws?.recaps ?? []).some((x) => x.id === r.recap!.recap.id);
  const open = (r: KRow) => {
    if (here(r)) return openRecap(panel, r.recap!.recap.id);
    if (r.recap)
      return openForeignRecap(
        `${panel}#k`,
        r.recap.project,
        d.recaps.filter((x) => x.project === r.recap!.project).map((x) => x.recap),
        r.recap.recap.id,
      );
    setCard(r.key);
  };
  const refOf = (r: KRow) => seen.refs.find((x) => x.id === r.key);
  // Into the box (dragged, or its ↳ button): this chat's own recaps as recaps (chat_read reads them), the rest as Knowledge.
  const payload = (r: KRow): Payload => ({ ref: r.recap && here(r) ? { kind: "recap", id: String(r.recap.recap.id), title: r.name } : { kind: "knowledge", id: r.key, title: r.name } });
  const groupPayload = (id: string): Payload => ({ ref: { kind: "knowledge", id, title: id.slice(2) } });
  const row = (r: KRow, manualRow: boolean, depth = 0) => {
    const ref = refOf(r);
    const newer = !!ref && !!r.item && ref.v > 0 && ref.v < r.version;
    return (
      <div
        key={r.key}
        className={`kp-row${r.archived ? " archived" : ""}${depth ? " nested" : ""}`}
        style={depth ? ({ "--depth": depth } as React.CSSProperties) : undefined}
        onPointerDown={(e) => startRefDrag(e, panel, payload(r), r.name)}
      >
        <button className="kp-open" onClick={() => open(r)}>
          <Icon name={KIND_ICON[r.kind]} size={14} />
          <span className="kp-name">{r.name}</span>
          {newer && <span className="kn-tag warn">{t("know.updatedTag")}</span>}
          {r.archived && <span className="kn-tag dim">{t("know.archivedTag")}</span>}
          <span className="dim kp-meta">
            {r.group || t("know.noGroup")}
            {r.item && ` · v${r.version}`}
          </span>
        </button>
        <QuoteButton panel={panel} p={payload(r)} />
        {manualRow && ref && (
          <button className="kp-x" title={t("know.unref")} aria-label={t("know.unref")} onClick={() => send({ t: "knowledge_refs", panel, remove: [ref.id] })}>
            <Icon name="close" size={12} />
          </button>
        )}
      </div>
    );
  };
  // What a referenced group holds, as the table shows it: its own items, then each group inside
  // it (foldable) with theirs, one level in each time.
  const tree = (group: string, list: KRow[], depth: number): React.ReactNode => {
    const subs = [...new Set(list.filter((r) => r.group !== group).map((r) => r.group.slice(group.length + 1).split("/")[0]))].sort((a, b) => a.localeCompare(b));
    return (
      <>
        {list.filter((r) => r.group === group).map((r) => row(r, true, depth))}
        {subs.map((sub) => {
          const g = `${group}/${sub}`;
          const key = `sub:${g}`;
          return (
            <Fragment key={g}>
              <div className="kp-row kp-sub" style={{ "--depth": depth } as React.CSSProperties}>
                <button className="kp-open" aria-expanded={!shut.has(key)} onClick={() => fold(key)}>
                  <Icon name={shut.has(key) ? "expand" : "dropdown"} size={12} />
                  <Icon name="folder" size={14} />
                  <span className="kp-name">{sub}</span>
                  <span className="dim kp-meta">{list.filter((r) => within(r.group, g)).length}</span>
                </button>
              </div>
              {!shut.has(key) &&
                tree(
                  g,
                  list.filter((r) => within(r.group, g)),
                  depth + 1,
                )}
            </Fragment>
          );
        })}
      </>
    );
  };
  const groupRefs = seen.refs.filter((r) => r.id.startsWith("g:"));
  const scopeNames = seen.scope.map((s) => s || t("know.noGroup")).join("、");
  return (
    <div className="kp">
      <div className="td-chips" role="radiogroup" aria-label={t("know.tab")}>
        {(["all", ...KINDS] as Chip[]).map((k) => (
          <button key={k} type="button" role="radio" aria-checked={chip === k} className={chip === k ? "on" : ""} onClick={() => setChip(k)}>
            {k === "all" ? t("outputs.all") : kindName(k)}
            <span className="dim">{k === "recap" ? Math.max(n(k), ws.recaps?.length ?? 0) : k === "decisions" ? Math.max(n(k), split.wiki ? 1 : 0) : n(k)}</span>
          </button>
        ))}
      </div>
      {chip === "recap" && <RecapPane panel={panel} ws={ws} query={query} />}
      {chip === "decisions" && <WikiPane panel={panel} ws={ws} project={project.id} />}
      <div className="kp-section">
        <span>
          {t("know.auto")} <span className="dim">· {scopeNames || "—"}</span>
        </span>
        <button className="kp-link" title={t("know.scopeHint")} onClick={() => openSessionSettings(project.id, "knowledge")}>
          <Icon name="settings" size={12} />
        </button>
      </div>
      {auto.length ? (all ? auto : auto.slice(0, AUTO_SHOWN)).map((r) => row(r, false)) : <p className="dim kp-none">{t("know.autoNone")}</p>}
      {auto.length > AUTO_SHOWN && (
        <button className="recap-toggle" onClick={() => setAll((v) => !v)}>
          <Icon name={all ? "dropdown" : "expand"} size={12} /> {all ? t("tool.hide") : t("know.seeAll", { n: auto.length })}
        </button>
      )}
      <div className="kp-section">
        <span>{t("know.manual")}</span>
        <button className="kp-add" onClick={() => setPicking(true)}>
          <Icon name="add" size={12} /> {t("know.ref")}
        </button>
      </div>
      {groupRefs.map((g) => {
        const name = g.id.slice(2);
        const under = manual.filter((r) => within(r.group, name) && !refOf(r));
        // Already in the project's own groups: listed under 自動, nothing more to show here.
        const auto = seen.scope.some((sc) => sc && within(name, sc));
        return (
          <Fragment key={g.id}>
            <div className="kp-row" onPointerDown={(e) => startRefDrag(e, panel, groupPayload(g.id), name)}>
              <button className="kp-open" aria-expanded={!shut.has(g.id)} disabled={auto} onClick={() => fold(g.id)}>
                <Icon name={auto ? "folder" : shut.has(g.id) ? "expand" : "dropdown"} size={auto ? 14 : 12} />
                {!auto && <Icon name="folder" size={14} />}
                <span className="kp-name">{name}</span>
                <span className="dim kp-meta">{auto ? t("know.alreadyAuto") : `${t("know.wholeGroup")} · ${under.length}`}</span>
              </button>
              <QuoteButton panel={panel} p={groupPayload(g.id)} />
              <button className="kp-x" title={t("know.unref")} aria-label={t("know.unref")} onClick={() => send({ t: "knowledge_refs", panel, remove: [g.id] })}>
                <Icon name="close" size={12} />
              </button>
            </div>
            {!auto && !shut.has(g.id) && tree(name, under, 1)}
          </Fragment>
        );
      })}
      {manual.filter((r) => refOf(r) || !groupRefs.some((g) => within(r.group, g.id.slice(2)))).map((r) => row(r, true))}
      {!manual.length && !groupRefs.length && <p className="dim kp-none">{t("know.manualNone")}</p>}
      {picking && <RefPicker d={d} rows={rows} panel={panel} have={seen.refs.map((r) => r.id)} scope={seen.scope} onClose={() => setPicking(false)} />}
      {card && <Card d={d} row={rows.find((r) => r.key === card)!} panel={panel} onClose={() => setCard(null)} />}
      <WikiViewer panel={`${panel}#k`} />
      <RecapViewer panel={`${panel}#k`} byId={byId} />
    </div>
  );
}

/** Reference items, recaps or whole groups in this chat (a group brings what is put in it later too). */
function RefPicker({ d, rows, panel, have, scope, onClose }: { d: KData; rows: KRow[]; panel: string; have: string[]; scope: string[]; onClose: () => void }) {
  const [q, setQ] = useState("");
  const [sel, setSel] = useState<Set<string>>(new Set());
  const live = rows.filter((r) => !r.archived && !r.deleted && matches(r, q));
  const groups = groupsOf(live);
  const flip = (id: string) => setSel((p) => (p.has(id) ? (p.delete(id), new Set(p)) : new Set(p.add(id))));
  const loose = live.filter((r) => !r.group);
  const inScope = (g: string) => scope.some((s) => (s ? within(g, s) : !g));
  // Why one can't be ticked (it is already seen here), or null: referenced, seen by the project's
  // own groups, or inside a group referenced (or being referenced now).
  const taken = (id: string, group: string): string | null => {
    if (have.includes(id)) return t("know.alreadyRef");
    if (inScope(group)) return t("know.alreadyAuto");
    const parent = [...have, ...sel].find((x) => x.startsWith("g:") && x !== id && within(group, x.slice(2)));
    return parent ? t("know.inGroup", { name: parent.slice(2) }) : null;
  };
  const tick = (id: string, group: string, depth: number, body: React.ReactNode, extra: React.ReactNode, cls = "") => {
    const why = taken(id, group);
    return (
      <label className={`kp-pick${cls}${why ? " taken" : ""}`} style={{ paddingLeft: 10 + depth * 16 }}>
        <input type="checkbox" checked={!why && sel.has(id)} disabled={!!why} onChange={() => flip(id)} />
        {body}
        <span className="dim">{why ?? extra}</span>
      </label>
    );
  };
  return (
    <Modal title={t("know.refTitle")} onClose={onClose}>
      <h3 className="kp-title">{t("know.refTitle")}</h3>
      <input className="kp-search" autoFocus value={q} onChange={(e) => setQ(e.target.value)} placeholder={t("know.search")} spellCheck={false} />
      <div className="kp-picklist">
        {groups.map((g) => {
          const depth = g.split("/").length - 1;
          const gid = `g:${g}`;
          // A group picked (or already seen whole) stands for what is in it: its items aren't listed.
          const whole = !!taken(gid, g) || sel.has(gid);
          return (
            <div key={g}>
              {tick(
                gid,
                g,
                depth,
                <>
                  <Icon name="folder" size={13} /> <b>{g.split("/").pop()}</b>
                </>,
                t("know.wholeGroupN", { n: rows.filter((r) => !r.deleted && within(r.group, g)).length }),
                " group",
              )}
              {!whole &&
                live
                  .filter((r) => r.group === g)
                  .map((r) => (
                    <Fragment key={r.key}>
                      {tick(
                        r.key,
                        r.group,
                        depth + 1,
                        <>
                          <Icon name={KIND_ICON[r.kind]} size={13} /> {r.name}
                        </>,
                        kindName(r.kind),
                      )}
                    </Fragment>
                  ))}
            </div>
          );
        })}
        {loose.length > 0 && <div className="kp-pick-head dim">{t("know.noGroup")}</div>}
        {loose.map((r) => (
          <Fragment key={r.key}>
            {tick(
              r.key,
              "",
              0,
              <>
                <Icon name={KIND_ICON[r.kind]} size={13} /> {r.name}
              </>,
              kindName(r.kind),
            )}
          </Fragment>
        ))}
      </div>
      <div className="kn-form-foot">
        <button onClick={onClose}>{t("common.cancel")}</button>
        <button
          className="add-submit"
          disabled={!sel.size}
          onClick={() => {
            const v = (id: string) => d.items.find((x) => x.id === id)?.version ?? 0;
            send({
              t: "knowledge_refs",
              panel,
              add: [...sel].map((id) => ({ id, v: v(id) })),
            });
            onClose();
          }}
        >
          {t("know.refN", { n: sel.size })}
        </button>
      </div>
    </Modal>
  );
}

/** An item, read-only: which version this chat saw, and what changed since. */
function Card({ d, row, panel, onClose }: { d: KData; row: KRow | undefined; panel: string; onClose: () => void }) {
  const ref = row ? (d.refs[panel] ?? []).find((x) => x.id === row.key) : undefined;
  const it = row?.item;
  const vs = useHistory(it && ref && ref.v < it.version ? it.id : null);
  const [diff, setDiff] = useState(false);
  // A card like a task's: floating, moved by its title bar, resized by its corner, both remembered.
  const { place, drag, resize } = useCardPlace("recursion.knowledgeCard");
  useEffect(() => overlay(), []);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && !e.isComposing && (e.stopPropagation(), onClose());
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, []);
  if (!row || !it) return null;
  const newer = !!ref && ref.v > 0 && ref.v < it.version;
  const seenV = vs?.find((v) => v.item.version === ref?.v)?.item;
  const byWho = it.by ? `@${it.by}` : t("know.you");
  return createPortal(
    <div className="todo-card kp-card" style={{ left: place.x, top: place.y, width: place.w, height: place.h }} role="dialog" aria-label={row.name}>
      <header className="tc-head" onPointerDown={drag}>
        <Icon name={KIND_ICON[row.kind]} size={14} />
        <span className="tc-title" title={row.name}>
          {row.name}
        </span>
        {it.body.trim() && it.kind !== "note" && (
          <button onClick={async () => toast((await copyText(it.body)) ? t("code.copied") : t("code.copyFailed"))} title={bodyLabel(it.kind)}>
            {t("know.copyUsage")}
          </button>
        )}
        <button onClick={() => (openInHome(it.id), onClose())}>{t("know.openInHome")}</button>
        {ref && <button onClick={() => (send({ t: "knowledge_refs", panel, remove: [ref.id] }), onClose())}>{t("know.unref")}</button>}
        <button className="tc-x" onClick={onClose} aria-label={t("common.close")} title={t("common.close") + "（Esc）"}>
          <Icon name="close" />
        </button>
      </header>
      <div className="tc-meta">
        <span className="tc-pill s-todo">v{it.version}</span>
        <span>{kindName(row.kind)}</span>
        <span>· {row.group || t("know.noGroup")}</span>
        <span>
          · {byWho} {when(it.updated)}
        </span>
        {it.tags.map((x) => (
          <span key={x} className="task-tag">
            {x}
          </span>
        ))}
      </div>
      <div className="tc-body">
        {newer && (
          <section className="tc-sec">
            <div className="kp-newer">
              {t("know.updatedBy", { who: byWho, from: ref!.v, to: it.version })}{" "}
              <button className="kp-link" onClick={() => setDiff((v) => !v)}>
                {t("know.seeChanges")}
              </button>{" "}
              <button className="kp-link" onClick={() => send({ t: "knowledge_refs", panel, add: [{ id: it.id, v: it.version }] })}>
                {t("know.gotIt")}
              </button>
            </div>
            {diff && seenV && (
              <div className="kn-diff">
                {it.fields
                  .filter((f) => seenV.fields.find((x) => x.key === f.key)?.value !== f.value)
                  .map((f) => (
                    <div key={f.key}>
                      <span className="dim">{f.label}</span>
                      <del>{f.type === "secret" ? "•••" : (seenV.fields.find((x) => x.key === f.key)?.value ?? "")}</del>
                      <ins>{f.type === "secret" ? "•••" : f.value}</ins>
                    </div>
                  ))}
                {seenV.body !== it.body && (
                  <div>
                    <span className="dim">{t("know.bodyShort")}</span>
                    <del>{seenV.body}</del>
                    <ins>{it.body}</ins>
                  </div>
                )}
              </div>
            )}
          </section>
        )}
        <ItemView it={it} sections />
      </div>
      <div className="tc-grip" onPointerDown={resize} aria-hidden />
    </div>,
    document.body,
  );
}
