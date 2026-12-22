// Home › Knowledge: every recap, data source, connection and note, in one table to sort, group
// and tidy up in bulk (ticks always shown), a drawer for one, and the forms to add and edit them.
// Groups are never made beforehand: move some rows into a name and it is there; empty, it is gone.
import { WikiViewer } from "./WikiViews";
import { Fragment, useEffect, useMemo, useRef, useState } from "react";
import { copyText } from "./clipboard";
import { send, toast, useSnapshot } from "./client";
import { t } from "./i18n";
import { Icon } from "./icons";
import {
  bodyLabel,
  choices,
  cleanGroup,
  fieldValue,
  groupsOf,
  within,
  isStale,
  KIND_ICON,
  KINDS,
  kindName,
  matches,
  rowsOf,
  takeFocus,
  template,
  useFocusKey,
  useHistory,
  useKnowledge,
  askSecret,
  usesOf,
  type KData,
  type KFieldType,
  type KField,
  type KItem,
  type KKind,
  type KRules,
  type KRow,
} from "./knowledgeStore";
import { ask } from "./ask";
import { openForeignRecap, restoreRecap, summarizeRecap, useMaking } from "./recaps";
import { WikiSummary } from "./WikiViews";
import { MemoryView } from "./MemoryView";
import { RecapViewer, uncited } from "./RecapViews";
import { FloatMenu } from "./SessionTree";
import { chatsOf } from "./types";
import { Modal, renderMarkdown } from "./WorkspaceView";

type Col = "name" | "kind" | "version" | "uses" | "updated" | "verified";
type GroupBy = "group" | "kind" | "none";

export function when(ms: number) {
  if (!ms) return "—";
  const d = Math.floor((Date.now() - ms) / 86400000);
  if (d < 1) {
    const h = Math.floor((Date.now() - ms) / 3600000);
    return h < 1 ? t("time.justNow") : t("time.hourAgo", { n: h });
  }
  return d < 30 ? t("time.dayAgo", { n: d }) : new Date(ms).toLocaleDateString();
}
const who = (by: string) => (by ? `@${by}` : t("know.you"));
const NO_GROUP = "\u0000";

export function KnowledgeView({ panel }: { panel: string }) {
  const d = useKnowledge();
  const rows = useMemo(() => (d ? rowsOf(d) : []), [d]);
  const groups = useMemo(() => groupsOf(rows), [rows]);
  const [q, setQ] = useState("");
  const [by, setBy] = useState<GroupBy>("group");
  // What is listed: what is in use, what was archived, or the trash.
  const [view, setView] = useState<"live" | "archived" | "trash">("live");
  const archived = view === "archived";
  const inView = (r: KRow) => (view === "trash" ? r.deleted > 0 : !r.deleted && (archived ? r.archived : !r.archived));
  const [rulesAt, setRulesAt] = useState<HTMLElement | null>(null);
  // One kind only (the chips under the bar, as in a chat's Materials), or all.
  const [kind, setKind] = useState<KRow["kind"] | "all">("all");
  const [sort, setSort] = useState<{ col: Col; up: boolean }>({
    col: "updated",
    up: false,
  });
  const [sel, setSel] = useState<Set<string>>(new Set());
  const [shut, setShut] = useState<Set<string>>(new Set());
  const [open, setOpen] = useState<string | null>(null);
  const [adding, setAdding] = useState<{ group: string } | null>(null);
  const [form, setForm] = useState<KItem | null>(null);
  const last = useRef<string | null>(null);
  const focus = useFocusKey();
  // Opened from a chat's card ("open in Home"): that row.
  useEffect(() => {
    if (focus && d) {
      const k = takeFocus();
      if (k) setOpen(k);
    }
  }, [focus, d]);

  const shown = useMemo(() => {
    const list = rows.filter((r) => inView(r) && (kind === "all" || r.kind === kind) && matches(r, q));
    const dir = sort.up ? 1 : -1;
    const val = (r: KRow): string | number => {
      switch (sort.col) {
        case "name":
          return r.name.toLowerCase();
        case "kind":
          return kindName(r.kind);
        case "version":
          return r.version;
        case "uses":
          return d ? usesOf(d, r) : 0;
        case "updated":
          return r.updated;
        case "verified":
          return r.verified;
      }
    };
    return list.sort((a, b) => Number(a.pending) - Number(b.pending) || (val(a) < val(b) ? -dir : val(a) > val(b) ? dir : 0));
  }, [rows, q, view, kind, sort, d]);

  // By group: a tree (BBU, then BBU/連線 under it), each row under its own group, a group's count
  // all that is in it; folding a group folds what is under it.
  const sections = useMemo(() => {
    if (by === "none") return [{ key: "", label: "", depth: 0, count: shown.length, rows: shown }];
    if (by === "kind") {
      const m = new Map<string, KRow[]>();
      for (const r of shown) m.set(r.kind, [...(m.get(r.kind) ?? []), r]);
      return [...m.keys()].sort().map((k) => ({ key: k, label: kindName(k as KRow["kind"]), depth: 0, count: m.get(k)!.length, rows: m.get(k)! }));
    }
    const out = groupsOf(shown).map((g) => ({
      key: g,
      label: g.split("/").pop()!,
      depth: g.split("/").length - 1,
      count: shown.filter((r) => within(r.group, g)).length,
      rows: shown.filter((r) => r.group === g),
    }));
    const loose = shown.filter((r) => !r.group);
    if (loose.length) out.push({ key: NO_GROUP, label: t("know.noGroup"), depth: 0, count: loose.length, rows: loose });
    return out;
  }, [shown, by]);
  // Folded, or inside a folded group.
  const hidden = (key: string) => [...shut].some((k) => k !== key && key !== NO_GROUP && by === "group" && within(key, k));
  const folded = (key: string) => shut.has(key) || hidden(key);
  const order = sections.flatMap((s) => (folded(s.key) ? [] : s.rows.map((r) => r.key)));
  const tick = (key: string, shift: boolean) => {
    setSel((prev) => {
      const next = new Set(prev);
      const on = !prev.has(key);
      const a = last.current ? order.indexOf(last.current) : -1;
      const b = order.indexOf(key);
      const span = shift && a >= 0 && b >= 0 ? order.slice(Math.min(a, b), Math.max(a, b) + 1) : [key];
      for (const k of span) on ? next.add(k) : next.delete(k);
      return next;
    });
    last.current = key;
  };
  const picked = [...sel].filter((k) => rows.some((r) => r.key === k));
  const moveTo = (ids: string[], group: string) => {
    send({ t: "knowledge_move", ids, group: cleanGroup(group) });
    setSel(new Set());
  };
  const openRow = rows.find((r) => r.key === open) ?? null;
  const sortBy = (col: Col) => setSort((s) => (s.col === col ? { col, up: !s.up } : { col, up: col === "name" || col === "kind" }));
  const Th = ({ col, children, className = "" }: { col: Col; children: React.ReactNode; className?: string }) => (
    <th className={className}>
      <button className={`kn-th${sort.col === col ? " on" : ""}`} onClick={() => sortBy(col)}>
        {children}
        {sort.col === col && <Icon name={sort.up ? "sortUp" : "dropdown"} size={12} />}
      </button>
    </th>
  );

  return (
    <div className={`kn${openRow && !form ? " with-drawer" : ""}`}>
      <div className="kn-head">
        <h1>
          <Icon name="knowledge" size={20} /> Knowledge
        </h1>
        <div className="kn-search">
          <Icon name="search" size={14} />
          <input value={q} onChange={(e) => setQ(e.target.value)} placeholder={t("know.search")} spellCheck={false} />
        </div>
        <label className="kn-by">
          {t("know.groupBy")}
          <select value={by} onChange={(e) => setBy(e.target.value as GroupBy)}>
            <option value="group">{t("know.by.group")}</option>
            <option value="none">{t("know.by.none")}</option>
          </select>
        </label>
        <button className={`kn-chip${archived ? " on" : ""}`} aria-pressed={archived} onClick={() => (setView(archived ? "live" : "archived"), setSel(new Set()))}>
          <Icon name="archive" size={13} /> {t("know.archived")}
        </button>
        <button className={`kn-chip${view === "trash" ? " on" : ""}`} aria-pressed={view === "trash"} onClick={() => (setView(view === "trash" ? "live" : "trash"), setSel(new Set()))}>
          <Icon name="trash" size={13} /> {t("know.trash")}
          {rows.some((r) => r.deleted) && <span className="dim">{rows.filter((r) => r.deleted).length}</span>}
        </button>
        <button className="kn-chip" title={t("know.rulesTitle")} onClick={(e) => setRulesAt(rulesAt ? null : e.currentTarget)}>
          <Icon name="agents" size={13} /> {t("know.rules")}
        </button>
        {rulesAt && d && <RulesMenu at={rulesAt} rules={d.rules} onClose={() => setRulesAt(null)} />}
        <button className="kn-add" onClick={() => setAdding({ group: "" })}>
          <Icon name="add" size={14} /> {t("know.add")}
        </button>
      </div>

      <div className="td-chips kn-kinds-bar" role="radiogroup" aria-label={t("know.col.kind")}>
        {(["all", ...KINDS] as (KRow["kind"] | "all")[]).map((k) => {
          const n = rows.filter((r) => inView(r) && (k === "all" || r.kind === k)).length;
          return (
            <button key={k} type="button" role="radio" aria-checked={kind === k} className={kind === k ? "on" : ""} onClick={() => (setKind(k), setSel(new Set()))}>
              {k !== "all" && <Icon name={KIND_ICON[k]} size={12} />}
              {k === "all" ? t("outputs.all") : kindName(k)}
              <span className="dim">{n}</span>
            </button>
          );
        })}
      </div>

      {picked.length > 0 && (
        <SelBar
          d={d}
          rows={rows.filter((r) => picked.includes(r.key))}
          groups={groups}
          archived={archived}
          trash={view === "trash"}
          onMove={(g) => moveTo(picked, g)}
          onClear={() => setSel(new Set())}
        />
      )}

      {!d ? (
        <p className="dim kn-empty">{t("common.loading")}</p>
      ) : !shown.length ? (
        <p className="dim kn-empty">{q ? t("know.noneFound") : view === "trash" ? t("know.noneTrash") : archived ? t("know.noneArchived") : t("know.empty")}</p>
      ) : (
        <div className="kn-scroll">
          <table className="kn-table">
            <thead>
              <tr>
                <th className="kn-ck">
                  <input
                    type="checkbox"
                    aria-label={t("know.selectAll")}
                    checked={order.length > 0 && order.every((k) => sel.has(k))}
                    onChange={(e) => setSel(e.target.checked ? new Set(order) : new Set())}
                  />
                </th>
                <Th col="name">{t("know.col.name")}</Th>
                <Th col="kind">{t("know.col.kind")}</Th>
                <th className="kn-c-tags">{t("know.col.tags")}</th>
                <Th col="version" className="kn-num kn-c-ver">
                  {t("know.col.version")}
                </Th>
                <Th col="uses" className="kn-num kn-c-ver">
                  {t("know.col.uses")}
                </Th>
                <Th col="updated">{t("know.col.updated")}</Th>
                <Th col="verified" className="kn-c-verified">
                  {t("know.col.verified")}
                </Th>
              </tr>
            </thead>
            <tbody>
              {sections.map((s) => (
                <Fragment key={s.key}>
                  {by !== "none" && !hidden(s.key) && (
                    <tr
                      className={`kn-group${s.key === NO_GROUP ? " loose" : ""}`}
                      onDragOver={(e) => by === "group" && e.dataTransfer.types.includes("x-know") && (e.preventDefault(), e.currentTarget.classList.add("drop"))}
                      onDragLeave={(e) => e.currentTarget.classList.remove("drop")}
                      onDrop={(e) => {
                        e.currentTarget.classList.remove("drop");
                        const ids = JSON.parse(e.dataTransfer.getData("x-know") || "[]") as string[];
                        if (ids.length) moveTo(ids, s.key === NO_GROUP ? "" : s.key);
                      }}
                    >
                      <td colSpan={8}>
                        <button className="kn-fold" style={{ paddingLeft: s.depth * 18 }} onClick={() => setShut((p) => (p.has(s.key) ? (p.delete(s.key), new Set(p)) : new Set(p.add(s.key))))}>
                          <Icon name={shut.has(s.key) ? "expand" : "dropdown"} size={13} />
                          {by === "kind" ? <Icon name={KIND_ICON[s.key as KRow["kind"]]} size={14} /> : s.key !== NO_GROUP && <Icon name="folder" size={14} />}
                          <b>{s.label}</b>
                          <span className="dim">{s.count}</span>
                        </button>
                        {by === "group" && !archived && (
                          <button
                            className="kn-group-add"
                            title={t("know.addHere")}
                            onClick={() =>
                              setAdding({
                                group: s.key === NO_GROUP ? "" : s.key,
                              })
                            }
                          >
                            <Icon name="add" size={13} />
                          </button>
                        )}
                      </td>
                    </tr>
                  )}
                  {!folded(s.key) &&
                    s.rows.map((r) => (
                      <tr
                        key={r.key}
                        className={`kn-row${open === r.key ? " open" : ""}${r.pending ? " pending" : ""}${sel.has(r.key) ? " sel" : ""}`}
                        draggable={!r.decisions && !r.memory}
                        onDragStart={(e) => e.dataTransfer.setData("x-know", JSON.stringify(sel.has(r.key) ? picked : [r.key]))}
                        onClick={(e) => !(e.target as HTMLElement).closest("input,button") && setOpen(r.key)}
                      >
                        <td className="kn-ck">
                          {!r.decisions && !r.memory && <input type="checkbox" checked={sel.has(r.key)} onClick={(e) => tick(r.key, e.shiftKey)} onChange={() => {}} aria-label={r.name} />}
                        </td>
                        <td className="kn-name" style={by !== "none" ? { paddingLeft: 8 + (s.depth + 1) * 18 } : undefined}>
                          <span>{r.name}</span>
                          {r.archived && <span className="kn-tag dim">{t("know.archivedTag")}</span>}
                          {r.decisions && (
                            <span className="kn-tag dim">
                              {r.decisions.working ? t("dec.working") : !r.decisions.sorted ? t("dec.unsorted") : r.decisions.stale ? t("dec.stale") : t("dec.counts", { n: r.decisions.in_force, m: r.decisions.replaced })}
                            </span>
                          )}
                          {r.memory && <span className="kn-tag dim">{t("mem.counts", { n: r.memory.lessons, k: r.memory.notes ?? 0, e: r.memory.events })}</span>}
                        </td>
                        <td className="kn-kind" title={r.item?.kind === "conn" ? fieldValue(r.item, "engine") : undefined}>
                          <Icon name={KIND_ICON[r.kind]} size={14} /> {kindName(r.kind)}
                          {r.item?.kind === "conn" && <span className="dim"> · {fieldValue(r.item, "engine")}</span>}
                        </td>
                        <td className="kn-c-tags">
                          <div className="kn-tags">
                            {isStale(r) && <span className="kn-tag warn">{t("know.stale")}</span>}
                            {r.tags.map((x) => (
                              <span key={x} className="kn-tag">
                                {x}
                              </span>
                            ))}
                          </div>
                        </td>
                        <td className="kn-num dim kn-c-ver">{r.kind === "recap" || r.kind === "decisions" || r.kind === "memory" ? "—" : `v${r.version}`}</td>
                        <td className="kn-num dim kn-c-ver">{d ? usesOf(d, r) || "—" : ""}</td>
                        <td className="kn-when">
                          {when(r.updated)} <span className="dim">· {r.kind === "recap" ? t("know.fromArchive") : r.kind === "decisions" ? t("dec.fromRecaps") : r.kind === "memory" ? t("mem.fromAgents") : who(r.by)}</span>
                        </td>
                        <td className={`kn-when kn-c-verified${isStale(r) ? " warn" : ""}`}>
                          {r.kind === "source" || r.kind === "conn" ? (
                            <button className="kn-verify" title={t("know.markVerified")} onClick={() => send({ t: "knowledge_verify", id: r.key })}>
                              {r.verified ? when(r.verified) : t("know.never")} <Icon name="verified" size={13} />
                            </button>
                          ) : (
                            <span className="dim">—</span>
                          )}
                        </td>
                      </tr>
                    ))}
                </Fragment>
              ))}
            </tbody>
          </table>
        </div>
      )}

      {openRow && d && !form && <Drawer d={d} row={openRow} panel={panel} onClose={() => setOpen(null)} onEdit={(it) => setForm(it)} />}
      {form && <ItemForm initial={form} groups={groups} onClose={() => setForm(null)} onSaved={(id) => (setForm(null), setOpen(id))} />}
      {adding && (
        <KindPicker
          onClose={() => setAdding(null)}
          onPick={(kind) => (
            setAdding(null),
            setForm({
              id: "",
              kind,
              name: "",
              group: adding.group,
              tags: [],
              fields: template(kind),
              body: "",
              version: 0,
              created: 0,
              updated: 0,
              by: "",
              verified: 0,
            })
          )}
        />
      )}
      <WikiViewer panel={panel} />
      <RecapViewer panel={panel} byId={new Map()} />
    </div>
  );
}

/** What can be done to the ticked rows at once. */
function SelBar({
  d,
  rows,
  groups,
  archived,
  trash,
  onMove,
  onClear,
}: {
  d: KData | null;
  rows: KRow[];
  groups: string[];
  archived: boolean;
  trash: boolean;
  onMove: (g: string) => void;
  onClear: () => void;
}) {
  const [menu, setMenu] = useState<HTMLElement | null>(null);
  const [name, setName] = useState("");
  const [sure, setSure] = useState(false);
  const ids = rows.map((r) => r.key);
  const used = d ? rows.reduce((n, r) => n + usesOf(d, r), 0) : 0;
  // Items go to the trash at once; a recap (or what is in the trash) goes for good, so asks twice.
  const forGood = trash || rows.some((r) => r.recap);
  useEffect(() => setSure(false), [ids.join()]);
  if (trash)
    return (
      <div className="kn-selbar">
        <b>{t("know.picked", { n: rows.length })}</b>
        <button onClick={() => (send({ t: "knowledge_restore", ids }), onClear())}>
          <Icon name="rewind" size={14} /> {t("know.restoreItem")}
        </button>
        <button className={sure ? "danger" : ""} onClick={() => (sure ? (send({ t: "knowledge_purge", ids }), onClear()) : setSure(true))}>
          <Icon name="trash" size={14} /> {sure ? t("know.purgeSure") : t("know.purge")}
        </button>
        <span className="kn-spacer" />
        <button onClick={onClear}>{t("common.cancel")}</button>
      </div>
    );
  return (
    <div className="kn-selbar">
      <b>{t("know.picked", { n: rows.length })}</b>
      <button onClick={(e) => setMenu(menu ? null : e.currentTarget)}>
        <Icon name="move" size={14} /> {t("know.moveTo")}
      </button>
      <button onClick={() => (send({ t: "knowledge_archive", ids, archived: !archived }), onClear())}>
        <Icon name={archived ? "unarchive" : "archive"} size={14} /> {t(archived ? "know.unarchive" : "know.archive")}
      </button>
      <button className={sure ? "danger" : ""} onClick={() => (sure || !forGood ? (send({ t: "knowledge_delete", ids }), onClear()) : setSure(true))}>
        <Icon name="trash" size={14} /> {sure ? (used ? t("know.deleteUsed", { n: used }) : t("know.deleteSure")) : t("know.delete")}
      </button>
      <span className="kn-spacer" />
      <button onClick={onClear}>{t("common.cancel")}</button>
      {menu && (
        <FloatMenu anchor={menu} onClose={() => setMenu(null)} className="kn-move">
          <form
            onSubmit={(e) => {
              e.preventDefault();
              if (cleanGroup(name)) (onMove(name), setMenu(null));
            }}
          >
            <input autoFocus value={name} onChange={(e) => setName(e.target.value)} placeholder={t("know.newGroup")} spellCheck={false} />
          </form>
          {groups
            .filter((g) => !name || g.toLowerCase().includes(name.toLowerCase()))
            .map((g) => (
              <button key={g} onClick={() => (onMove(g), setMenu(null))} style={{ paddingLeft: 10 + (g.split("/").length - 1) * 14 }}>
                <Icon name="folder" size={13} /> {g.split("/").pop()}
              </button>
            ))}
          {cleanGroup(name) && !groups.includes(cleanGroup(name)) && (
            <button onClick={() => (onMove(name), setMenu(null))}>
              <Icon name="add" size={13} /> {t("know.makeGroup", { name: cleanGroup(name) })}
            </button>
          )}
          <hr />
          <button onClick={() => (onMove(""), setMenu(null))}>
            <Icon name="close" size={13} /> {t("know.ungroup")}
          </button>
        </FloatMenu>
      )}
    </div>
  );
}

/** What agents may do without asking: each of add, change, delete is asked each time or done at once. */
function RulesMenu({ at, rules, onClose }: { at: HTMLElement; rules: KRules; onClose: () => void }) {
  const set = (k: keyof KRules, v: "auto" | "ask") => send({ t: "knowledge_rules", rules: { ...rules, [k]: v } });
  return (
    <FloatMenu anchor={at} onClose={onClose} className="kn-rules">
      <b>{t("know.rulesTitle")}</b>
      <p className="dim">{t("know.rulesAbout")}</p>
      {(["create", "update", "delete"] as (keyof KRules)[]).map((k) => (
        <div key={k} className="kn-rule">
          <span>{t(`know.rule.${k}`)}</span>
          <div className="kn-seg" role="radiogroup" aria-label={t(`know.rule.${k}`)}>
            {(["ask", "auto"] as const).map((v) => (
              <button key={v} role="radio" aria-checked={rules[k] === v} className={rules[k] === v ? "on" : ""} onClick={() => set(k, v)}>
                {t(`know.rule.${v}`)}
              </button>
            ))}
          </div>
        </div>
      ))}
      <p className="dim">{t("know.rulesLog")}</p>
    </FloatMenu>
  );
}

function KindPicker({ onPick, onClose }: { onPick: (k: KKind) => void; onClose: () => void }) {
  return (
    <Modal title={t("know.pickKind")} onClose={onClose}>
      <h3 className="kp-title">{t("know.pickKind")}</h3>
      <div className="kn-kinds">
        {(["source", "conn", "note", "custom"] as KKind[]).map((k) => (
          <button key={k} onClick={() => onPick(k)}>
            <Icon name={KIND_ICON[k]} size={20} />
            <b>{kindName(k)}</b>
            <span className="dim">{t(`know.kindHint.${k}`)}</span>
          </button>
        ))}
      </div>
      <p className="dim kn-note">{t("know.recapNote")}</p>
    </Modal>
  );
}

/** One row, read-only, beside the table: what it says, its history, what to do with it. */
function Drawer({ d, row, panel, onClose, onEdit }: { d: KData; row: KRow; panel: string; onClose: () => void; onEdit: (it: KItem) => void }) {
  const [tab, setTab] = useState<"view" | "history">("view");
  const [sure, setSure] = useState(false);
  const { state } = useSnapshot();
  useEffect(() => (setTab("view"), setSure(false)), [row.key]);
  // Opened by the human: counted on the Dashboard (stats.rs).
  useEffect(() => send({ t: "stats_view", kind: "know", name: row.key }), [row.key]);
  const uses = usesOf(d, row);
  const it = row.item;
  const r = row.recap;
  // The chat a recap came from, if it is still open somewhere.
  const chat = r && state ? state.sessions.flatMap((s) => chatsOf(s, state)).find((c) => c.panel === r.recap.chat) : undefined;
  // Else closed (to reopen) or deleted for good, as the daemon last said: asked again when it opens or closes.
  const src = r ? d.chats?.[r.recap.chat] : undefined;
  const srcState = chat ? "open" : src?.state === "open" ? undefined : src?.state;
  useEffect(() => {
    if (r) send({ t: "knowledge_list" });
  }, [r?.recap.chat, !!chat]); // eslint-disable-line react-hooks/exhaustive-deps
  const srcName = src?.name || r?.recap.chat_label || "";
  const making = useMaking(r?.recap.chat ?? "");
  const summing = !!r && making?.id === r.recap.id && !making.error;
  // Only a chat's latest recap goes back into it: the chat goes on from there.
  const latest = !!r && d.recaps.filter((x) => x.recap.chat === r.recap.chat).every((x) => x.recap.id <= r.recap.id);
  const restore = async () => {
    if (!r) return;
    const name = srcName || t("know.thatChat");
    if (srcState === "closed") {
      if (!src?.closed || !(await ask(t("know.reopenAsk", { name })))) return;
      send({ t: "closed_reopen", id: src.closed });
    } else if (!(await ask(t("know.restoreAsk", { name })))) return;
    restoreRecap(r.recap.chat, r.recap.id);
    send({ t: "panel_focus", panel: r.recap.chat });
  };
  return (
    <aside className="kn-drawer" aria-label={row.name}>
      <div className="kn-dhead">
        <Icon name={KIND_ICON[row.kind]} size={16} />
        <h2>{row.name}</h2>
        <button className="modal-x" onClick={onClose} aria-label={t("common.close")}>
          <Icon name="close" />
        </button>
      </div>
      <p className="dim kn-dmeta">
        {kindName(row.kind)}
        {row.group ? ` · ${row.group}` : ` · ${t("know.noGroup")}`}
        {it && ` · v${it.version} · ${who(it.by)} ${when(it.updated)}`}
        {uses > 0 && ` · ${t("know.usedBy", { n: uses })}`}
        {row.archived && ` · ${t("know.archivedTag")}`}
      </p>
      {it?.deleted ? (
        <p className="kn-deleted">
          <Icon name="trash" size={13} /> {t("know.deletedBy", { who: who(it.deleted_by ?? ""), when: when(it.deleted) })}
          {it.deleted_why && <span>「{it.deleted_why}」</span>}
          <span className="dim">{t("know.trashDays")}</span>
        </p>
      ) : null}
      {it && (
        <div className="kn-dtabs" role="tablist">
          <button role="tab" aria-selected={tab === "view"} className={tab === "view" ? "on" : ""} onClick={() => setTab("view")}>
            {t("know.tab.view")}
          </button>
          <button role="tab" aria-selected={tab === "history"} className={tab === "history" ? "on" : ""} onClick={() => setTab("history")}>
            {t("know.tab.history")}
          </button>
        </div>
      )}
      <div className="kn-dbody">
        {row.memory && <MemoryView project={row.memory.project} />}
        {row.decisions && <WikiSummary panel={panel} project={row.decisions.project} chat={row.decisions.chat} list={d.recaps.filter((x) => x.project === row.decisions!.project).map((x) => x.recap)} />}
        {it && tab === "view" && <ItemView it={it} />}
        {it && tab === "history" && <History it={it} />}
        {r && (
          <div className="kn-recap">
            {r.recap.summary ? <p>{r.recap.summary}</p> : <p className="dim">{summing ? t("know.summing") : t("know.notSummed")}</p>}
            <p className="dim">
              {r.project_name || "—"}
              {(srcName || srcState === "gone") && ` · ${srcState === "gone" ? t("know.chatGone") : srcState === "closed" ? t("know.chatClosed", { name: srcName }) : srcName}`}
              {` · #${r.recap.from}–#${r.recap.to} · ${t("recap.count", { n: r.recap.count })}`}
            </p>
            {r.recap.chapters.length > 0 && (
              <ol className="kn-chapters">
                {r.recap.chapters.map((c, i) => (
                  <li key={i}>
                    <button
                      onClick={() =>
                        openForeignRecap(
                          panel,
                          r.project,
                          d.recaps.filter((x) => x.project === r.project).map((x) => x.recap),
                          r.recap.id,
                          c.from,
                        )
                      }
                    >
                      <b>{c.title}</b>
                      {c.desc && <span className="dim">{uncited(c.desc)}</span>}
                    </button>
                  </li>
                ))}
              </ol>
            )}
            {r.recap.glossary.length > 0 && (
              <div className="kn-terms">
                {r.recap.glossary.map((g) => (
                  <span key={g.name} className="kn-tag" title={g.desc}>
                    {g.name}
                  </span>
                ))}
              </div>
            )}
          </div>
        )}
      </div>
      <div className="kn-dfoot">
        {it && (
          <button onClick={() => onEdit(structuredClone(it))}>
            <Icon name="edit" size={14} /> {t("know.edit")}
          </button>
        )}
        {it && (it.kind === "source" || it.kind === "conn") && (
          <button onClick={() => send({ t: "knowledge_verify", id: it.id })}>
            <Icon name="verified" size={14} /> {t("know.markVerified")}
          </button>
        )}
        {r && (
          <button
            onClick={() =>
              openForeignRecap(
                panel,
                r.project,
                d.recaps.filter((x) => x.project === r.project).map((x) => x.recap),
                r.recap.id,
              )
            }
          >
            <Icon name="preview" size={14} /> {t("know.readRecap")}
          </button>
        )}
        {r && srcState && srcState !== "gone" && !r.recap.chapters.length && (
          <button disabled={summing} onClick={() => summarizeRecap(r.recap.chat, r.recap.id)} title={t("know.summarizeHint")}>
            <Icon name="recap" size={14} /> {summing ? t("know.summing") : t("know.summarize")}
          </button>
        )}
        {r && srcState && srcState !== "gone" && latest && !summing && (
          <button onClick={restore} title={t("know.restoreHint")}>
            <Icon name="rewind" size={14} /> {t("know.restoreRecap")}
          </button>
        )}
        {r && chat && (
          <button onClick={() => send({ t: "panel_focus", panel: chat.panel })}>
            <Icon name="chat" size={14} /> {t("know.backToChat")}
          </button>
        )}
        <span className="kn-spacer" />
        {it?.deleted ? (
          <>
            <button onClick={() => send({ t: "knowledge_restore", ids: [it.id] })}>
              <Icon name="rewind" size={14} /> {t("know.restoreItem")}
            </button>
            <button className={sure ? "danger" : ""} onClick={() => (sure ? (send({ t: "knowledge_purge", ids: [it.id] }), onClose()) : setSure(true))}>
              <Icon name="trash" size={14} /> {sure ? t("know.purgeSure") : t("know.purge")}
            </button>
          </>
        ) : row.decisions || row.memory ? null : (
          <>
            <button
              onClick={() =>
                send({
                  t: "knowledge_archive",
                  ids: [row.key],
                  archived: !row.archived,
                })
              }
            >
              <Icon name={row.archived ? "unarchive" : "archive"} size={14} /> {t(row.archived ? "know.unarchive" : "know.archive")}
            </button>
            <button className={sure ? "danger" : ""} onClick={() => (sure || it ? (send({ t: "knowledge_delete", ids: [row.key] }), onClose()) : setSure(true))}>
              <Icon name="trash" size={14} /> {sure ? (uses ? t("know.deleteUsed", { n: uses }) : t("know.deleteSure")) : t("know.delete")}
            </button>
          </>
        )}
      </div>
    </aside>
  );
}

/** An item's fields as they read: secrets only as the link to the vault, never a value. */
/** A secret typed in, kept in the system keyring: hidden until asked for, here only (never to agents). */
function KeptSecret({ id, field }: { id: string; field: string }) {
  const [shown, setShown] = useState<string | null>(null);
  useEffect(() => setShown(null), [id, field]);
  const get = async () => {
    const v = await askSecret(id, field);
    if (v === null) toast(t("know.notInKeyring"));
    return v;
  };
  return (
    <span className="kn-secret kept">
      <Icon name="lock" size={13} />
      <span className="mono">{shown ?? "••••••••"}</span>
      <span className="dim">{t("know.inKeyring")}</span>
      <button onClick={async () => setShown(shown === null ? await get() : null)}>{shown === null ? t("know.show") : t("know.hide")}</button>
      <button
        onClick={async () => {
          const v = await get();
          if (v !== null && (await copyText(v))) toast(t("code.copied"), true);
        }}
      >
        {t("code.copy")}
      </button>
    </span>
  );
}

export function ItemView({ it, sections = false }: { it: KItem; sections?: boolean }) {
  const dl = (
    <dl>
      {it.fields
        .filter((f) => f.value.trim() || f.kept)
        .map((f) => (
          <Fragment key={f.key}>
            <dt>{f.label || f.key}</dt>
            <dd className={f.type === "code" || f.type === "multiline" ? "pre" : ""}>
              {f.kept ? (
                <KeptSecret id={it.id} field={f.key} />
              ) : f.type === "secret" ? (
                <span className="kn-secret">
                  <Icon name="lock" size={13} /> {t("know.inVault")} <span className="dim mono">{f.value}</span>
                </span>
              ) : f.type === "url" && /^https?:\/\//.test(f.value) ? (
                <a href={f.value} target="_blank" rel="noreferrer">
                  {f.value}
                </a>
              ) : (
                f.value
              )}
            </dd>
          </Fragment>
        ))}
    </dl>
  );
  // In a floating card (as a task's): a section each, labelled the same way; tags are in its meta line.
  if (sections) {
    const fence = "```";
    return (
      <>
        {it.fields.some((f) => f.value.trim() || f.kept) && (
          <section className="tc-sec kn-view">
            <span>{t("know.fields")}</span>
            {dl}
          </section>
        )}
        {it.body.trim() && (
          <section className="tc-sec">
            <span>{it.kind === "note" ? t("know.bodyShort") : bodyLabel(it.kind)}</span>
            <div className="md" dangerouslySetInnerHTML={{ __html: renderMarkdown(it.kind === "note" ? it.body : `${fence}\n${it.body}\n${fence}`, {}) }} />
          </section>
        )}
      </>
    );
  }
  return (
    <div className="kn-view">
      {dl}
      {it.tags.length > 0 && (
        <div className="kn-terms">
          {it.tags.map((x) => (
            <span key={x} className="kn-tag">
              <Icon name="tag" size={11} /> {x}
            </span>
          ))}
        </div>
      )}
      {it.body.trim() &&
        (it.kind === "note" ? (
          <div className="kn-md md" dangerouslySetInnerHTML={{ __html: renderMarkdown(it.body, {}) }} />
        ) : (
          <div className="kn-usage">
            <div className="kn-usage-head">
              <span className="dim">{bodyLabel(it.kind)}</span>
              <button onClick={async () => (await copyText(it.body)) && toast(t("code.copied"))}>
                <Icon name="copy" size={13} /> {t("code.copy")}
              </button>
            </div>
            <pre>{it.body}</pre>
          </div>
        ))}
    </div>
  );
}

/** An item's versions, newest first: who changed what, and going back to one (itself a new version). */
function History({ it }: { it: KItem }) {
  const vs = useHistory(it.id);
  const [pick, setPick] = useState<number | null>(null);
  if (!vs) return <p className="dim">{t("common.loading")}</p>;
  const list = [...vs].reverse();
  return (
    <ol className="kn-history">
      {list.map((v, i) => {
        const before = list[i + 1]?.item;
        return (
          <li key={v.item.version} className={pick === v.item.version ? "on" : ""}>
            <button onClick={() => setPick(pick === v.item.version ? null : v.item.version)}>
              <b>v{v.item.version}</b> <span>{who(v.meta?.by ?? v.item.by)}</span>
              {v.meta?.approved && <span className="kn-tag">{t("know.approvedByYou")}</span>}
              <span className="dim">{when(v.item.updated)}</span>
              {v.meta?.reason && <span className="kn-why">「{v.meta.reason}」</span>}
              <span className="dim kn-changed">{before ? v.changed.map((k) => it.fields.find((f) => f.key === k)?.label || t(`know.f.${k}`)).join("、") || "—" : t("know.created")}</span>
            </button>
            {pick === v.item.version && (
              <div className="kn-diff">
                {before &&
                  v.changed.map((k) => (
                    <div key={k}>
                      <span className="dim">{it.fields.find((f) => f.key === k)?.label || t(`know.f.${k}`)}</span>
                      <del>{diffValue(before, k)}</del>
                      <ins>{diffValue(v.item, k)}</ins>
                    </div>
                  ))}
                {v.item.version !== it.version && (
                  <button
                    onClick={() =>
                      send({
                        t: "knowledge_save",
                        item: {
                          ...v.item,
                          id: it.id,
                          version: it.version,
                          archived: it.archived,
                        },
                      })
                    }
                  >
                    <Icon name="rewind" size={13} /> {t("know.restore", { v: v.item.version })}
                  </button>
                )}
              </div>
            )}
          </li>
        );
      })}
    </ol>
  );
}
export function diffValue(it: KItem, key: string) {
  if (it.fields.find((x) => x.key === key)?.kept) return t("know.secretChanged");
  if (key === "name") return it.name;
  if (key === "group") return it.group || t("know.noGroup");
  if (key === "tags") return it.tags.join(", ");
  if (key === "body") return it.body;
  const f = it.fields.find((x) => x.key === key);
  return f?.type === "secret" ? (f.value ? t("know.inVault") : "") : (f?.value ?? "");
}

/** A secret field: typed in (to the system keyring) or a link into a vault. */
function SecretInput({ f, typed, onTyped, onLink }: { f: KField; typed: string | undefined; onTyped: (v: string | undefined) => void; onLink: (v: string) => void }) {
  const [mode, setMode] = useState<"typed" | "link">(f.value && !f.kept ? "link" : "typed");
  // Kept already and not being replaced: say so, and offer to change or clear it.
  const keptNow = f.kept && typed === undefined;
  const pick = (m: "typed" | "link") => {
    setMode(m);
    if (m === "link") onTyped(f.kept ? "" : undefined);
    else (onLink(""), onTyped(undefined));
  };
  return (
    <div className="kn-secret-input">
      <div className="kn-seg" role="radiogroup" aria-label={f.label}>
        {(["typed", "link"] as const).map((m) => (
          <button key={m} type="button" role="radio" aria-checked={mode === m} className={mode === m ? "on" : ""} onClick={() => pick(m)}>
            {t(m === "typed" ? "know.secretTyped" : "know.secretLink")}
          </button>
        ))}
      </div>
      {mode === "link" ? (
        <input className="mono" value={f.value} onChange={(e) => onLink(e.target.value)} placeholder={t("know.secretHint")} spellCheck={false} />
      ) : keptNow ? (
        <div className="kn-kept">
          <Icon name="lock" size={13} /> <span className="mono">••••••••</span> <span className="dim">{t("know.inKeyring")}</span>
          <button type="button" onClick={() => onTyped("")}>
            {t("know.secretClear")}
          </button>
          <button type="button" onClick={() => onTyped(" ")}>
            {t("know.secretChange")}
          </button>
        </div>
      ) : typed === "" && f.kept ? (
        <div className="kn-kept">
          <span className="dim">{t("know.secretWillClear")}</span>
          <button type="button" onClick={() => onTyped(undefined)}>
            {t("common.cancel")}
          </button>
        </div>
      ) : (
        <input
          type="password"
          autoComplete="new-password"
          value={(typed ?? "").trimStart()}
          onChange={(e) => onTyped(e.target.value || (f.kept ? " " : undefined))}
          placeholder={t("know.secretTypeHint")}
        />
      )}
      <span className="field-hint">{t(mode === "link" ? "know.secretNote" : "know.secretKeyringNote")}</span>
    </div>
  );
}

const TYPES: KFieldType[] = ["text", "multiline", "url", "code", "select", "date", "secret"];

/** Add or change an item: its kind's fields, fields of one's own, a group (or none), tags. */
export function ItemForm({
  initial,
  groups,
  onClose,
  onSaved,
  submit,
  title,
}: {
  initial: KItem;
  groups: string[];
  onClose: () => void;
  onSaved: (id: string) => void;
  submit?: (item: KItem, secrets: Record<string, string>) => void;
  title?: string;
}) {
  const [it, setIt] = useState<KItem>(initial);
  // Secrets typed in this time (field key → it; "" clears one kept), for the keyring, never the item.
  const [typed, setTyped] = useState<Record<string, string>>({});
  const [tags, setTags] = useState(initial.tags.join(", "));
  const [extra, setExtra] = useState<{ label: string; type: KFieldType }>({
    label: "",
    type: "text",
  });
  const waiting = useRef(false);
  const d = useKnowledge();
  // Saved: the drawer on it (a new one's id comes back with it).
  useEffect(() => {
    if (!waiting.current || !d) return;
    const found = initial.id ? d.items.find((x) => x.id === initial.id && x.version > initial.version) : d.items.filter((x) => x.name === it.name.trim()).sort((a, b) => b.created - a.created)[0];
    if (found) onSaved(found.id);
  }, [d]);
  const set = (key: string, value: string) =>
    setIt((p) => ({
      ...p,
      fields: p.fields.map((f) => (f.key === key ? { ...f, value } : f)),
    }));
  // Another engine: its fields, keeping what was typed in the ones they share.
  const engine = (e: string) =>
    setIt((p) => {
      const fresh = template("conn", e);
      const own = p.fields.filter((f) => f.key.startsWith("x_"));
      return {
        ...p,
        fields: [
          ...fresh.map((f) =>
            f.key === "engine"
              ? f
              : {
                  ...f,
                  value: p.fields.find((o) => o.key === f.key)?.value ?? "",
                },
          ),
          ...own,
        ],
      };
    });
  const addField = () => {
    if (!extra.label.trim()) return;
    setIt((p) => ({
      ...p,
      fields: [
        ...p.fields,
        {
          key: `x_${Date.now().toString(36)}`,
          label: extra.label.trim(),
          type: extra.type,
          value: "",
        },
      ],
    }));
    setExtra({ label: "", type: "text" });
  };
  const save = () => {
    if (!it.name.trim()) return toast(t("knowledge.err.noName"));
    // A secret takes where the vault keeps it, never the secret (the daemon refuses it too).
    const bad = it.fields.find((f) => f.type === "secret" && !typed[f.key] && f.value.trim() && !/^[a-z0-9+.-]+:\/\/\S+$/i.test(f.value.trim()));
    if (bad) return toast(t("knowledge.err.secret", { field: bad.label || bad.key }));
    const item = {
      ...it,
      group: cleanGroup(it.group),
      tags: tags
        .split(/[,，]/)
        .map((x) => x.trim())
        .filter(Boolean),
    };
    // " " only opened the box to change a kept one: nothing typed, nothing to change.
    const secrets = Object.fromEntries(Object.entries(typed).filter(([, v]) => v === "" || v.trim()));
    if (submit) return submit(item, secrets);
    waiting.current = true;
    send({ t: "knowledge_save", item, secrets });
  };
  return (
    <Modal title={title ?? (initial.id ? t("know.editTitle", { name: initial.name }) : t("know.newTitle", { kind: kindName(it.kind) }))} onClose={onClose} escape={false}>
      <form className="poll-form kn-form" onSubmit={(e) => (e.preventDefault(), save())}>
        <h3>
          <Icon name={KIND_ICON[it.kind]} size={16} /> {title ?? (initial.id ? t("know.editTitle", { name: initial.name }) : t("know.newTitle", { kind: kindName(it.kind) }))}
        </h3>
        <label className="field">
          <span>{t("know.col.name")}</span>
          <input autoFocus value={it.name} onChange={(e) => setIt({ ...it, name: e.target.value })} />
        </label>
        <div className="kn-form-row">
          <label className="field">
            <span>{t("know.groupOptional")}</span>
            <input value={it.group} onChange={(e) => setIt({ ...it, group: e.target.value })} list="kn-groups" placeholder={t("know.noGroup")} spellCheck={false} />
            <datalist id="kn-groups">
              {groups.map((g) => (
                <option key={g} value={g} />
              ))}
            </datalist>
          </label>
          <label className="field">
            <span>{t("know.col.tags")}</span>
            <input value={tags} onChange={(e) => setTags(e.target.value)} placeholder={t("know.tagsHint")} />
          </label>
        </div>
        {it.fields.map((f) => (
          <label key={f.key} className="field">
            <span>
              {f.type === "secret" && <Icon name="lock" size={12} />} {f.label || f.key}
              {f.key.startsWith("x_") && (
                <button
                  type="button"
                  className="kn-x"
                  onClick={() =>
                    setIt({
                      ...it,
                      fields: it.fields.filter((x) => x.key !== f.key),
                    })
                  }
                  aria-label={t("common.remove")}
                >
                  <Icon name="close" size={11} />
                </button>
              )}
            </span>
            {f.type === "select" ? (
              <select value={f.value} onChange={(e) => (f.key === "engine" ? engine(e.target.value) : set(f.key, e.target.value))}>
                {f.key !== "engine" && <option value="">—</option>}
                {choices(f.key).map((c) => (
                  <option key={c} value={c}>
                    {c === "other" ? t("know.other") : c}
                  </option>
                ))}
              </select>
            ) : f.type === "multiline" || f.type === "code" ? (
              <textarea className={f.type === "code" ? "mono" : ""} rows={3} value={f.value} onChange={(e) => set(f.key, e.target.value)} spellCheck={f.type !== "code"} />
            ) : f.type === "secret" ? (
              <SecretInput
                f={f}
                typed={typed[f.key]}
                onTyped={(v) =>
                  setTyped((p) => {
                    const n = { ...p };
                    if (v === undefined) delete n[f.key];
                    else n[f.key] = v;
                    return n;
                  })
                }
                onLink={(v) => set(f.key, v)}
              />
            ) : (
              <input type={f.type === "date" ? "date" : "text"} value={f.value} onChange={(e) => set(f.key, e.target.value)} spellCheck={false} />
            )}
          </label>
        ))}
        <div className="kn-addfield">
          <input
            value={extra.label}
            onChange={(e) => setExtra({ ...extra, label: e.target.value })}
            placeholder={t("know.fieldName")}
            onKeyDown={(e) => e.key === "Enter" && (e.preventDefault(), addField())}
          />
          <select value={extra.type} onChange={(e) => setExtra({ ...extra, type: e.target.value as KFieldType })}>
            {TYPES.map((x) => (
              <option key={x} value={x}>
                {t(`know.type.${x}`)}
              </option>
            ))}
          </select>
          <button type="button" onClick={addField}>
            <Icon name="add" size={13} /> {t("know.addField")}
          </button>
        </div>
        <label className="field">
          <span>{it.kind === "note" ? t("know.body.note") : bodyLabel(it.kind)}</span>
          <textarea
            className={it.kind === "note" ? "" : "mono"}
            rows={it.kind === "note" ? 10 : 4}
            value={it.body}
            onChange={(e) => setIt({ ...it, body: e.target.value })}
            spellCheck={it.kind === "note"}
          />
        </label>
        <div className="kn-form-foot">
          <button type="button" onClick={onClose}>
            {t("common.cancel")}
          </button>
          <button className="add-submit" type="submit">
            {t("scope.save")}
          </button>
        </div>
      </form>
    </Modal>
  );
}
