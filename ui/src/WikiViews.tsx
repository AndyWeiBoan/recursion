// A chat's Wiki on screen: its decisions in force (decisions.ts) by chapter, each with how it came
// to be (the decisions it replaced, recap by recap), and the terms of its recaps. A card pinned
// atop the chat's recaps, and a view like a recap's: the chapters on the left, the decisions of
// the one picked on the right.
import { useEffect, useMemo, useState, useSyncExternalStore } from "react";
import { t as tr } from "./i18n";
import { Icon } from "./icons";
import { FloatMenu } from "./SessionTree";
import { QuoteButton, startRefDrag } from "./refs";
import { openForeignRecap, openRecap, summarizeAll, useBatch, useMaking, useRecaps, type Recap } from "./recaps";
import { ask } from "./ask";
import { answerOffer, answerProposal, mss, rankDecisions, setDecision, sortDecisions, tokens, undoTidy, useDecisions, type Decision, type DecisionLog, type Decisions, type DecisionStatus } from "./decisions";

/** The Wiki open in a page: whose, at which chapter; `list` the recaps to open its messages in, when not the chat's own. */
type Viewing = { project: string; chat: string; chapter?: string; list?: Recap[] };
const viewing = new Map<string, Viewing>();
const subs = new Set<() => void>();
const changed = () => subs.forEach((f) => f());
const subscribe = (f: () => void) => (subs.add(f), () => subs.delete(f));
export function openWiki(panel: string, v: Viewing) {
  viewing.set(panel, v);
  changed();
}
export function closeWiki(panel: string) {
  viewing.delete(panel);
  changed();
}
const useWikiViewing = (panel: string) => useSyncExternalStore(subscribe, () => viewing.get(panel));

const when = (ms: number) => new Date(ms).toLocaleString([], { month: "numeric", day: "numeric", hour: "2-digit", minute: "2-digit" });

/** The last sorting out: when, what it read and wrote, how long it took. */
function lastRun(l: DecisionLog | undefined) {
  if (!l) return "";
  const used = l.tokens_in || l.tokens_out ? tr("dec.lastTokens", { n: tokens((l.tokens_in ?? 0) + (l.tokens_out ?? 0)), in: tokens(l.tokens_in ?? 0), out: tokens(l.tokens_out ?? 0) }) : tr("dec.lastNoTokens");
  return tr("dec.last", { when: when(l.time), used, t: mss(l.secs ?? 0) }) + (l.skipped ? " · " + tr("dec.lastSkipped", { n: l.skipped }) : "");
}

/** What the last tidying did, and the way back from it. */
function LastTidy({ view, project, chat, left }: { view: Decisions; project: string; chat: string; left?: number }) {
  const l = [...view.log].reverse().find((x) => x.kind === "tidy");
  if (!l || !l.batch) return null;
  if (l.undone) return <span className="dim dec-last">{tr("wiki.tidy.undone")}{left ? ` · ${tr("wiki.tidy.left", { n: left })}` : ""}</span>;
  return (
    <span className="dim dec-last wiki-tidied">
      {tr("wiki.tidy.did", { when: when(l.time), out: l.out ?? 0, replaced: l.replaced, unsure: l.unsure ?? 0 })}
      <button onClick={async () => (await ask(tr("wiki.tidy.undoAsk"))) && undoTidy(project, chat, l.batch!)}>{tr("wiki.tidy.undo")}</button>
    </span>
  );
}

/** What a tidying would move out, for the human to go through: ticked ones go. */
function Proposed({ view, here, onAnswer, show }: { view: Decisions; here: string; onAnswer: (ids: string[]) => void; show: (d: Decision) => void }) {
  const p = view.proposal!;
  const moves = p.moves.flatMap((m) => ((d) => (d ? [{ ...m, d }] : []))(view.items.find((x) => x.id === m.id)));
  const [off, setOff] = useState<Set<string>>(new Set());
  useEffect(() => setOff(new Set()), [p.batch]);
  const flip = (id: string) => setOff((s) => (s.has(id) ? (s.delete(id), new Set(s)) : new Set(s.add(id))));
  const go = moves.filter((m) => !off.has(m.id)).map((m) => m.id);
  return (
    <div className="wiki-proposal">
      <p>{tr("wiki.proposal.ask", { n: moves.length })}</p>
      <ol>
        {moves.map((m) => (
          <li key={m.id}>
            <label>
              <input type="checkbox" checked={!off.has(m.id)} onChange={() => flip(m.id)} />
              <span>
                {m.d.text}
                <span className="wiki-maybe">{m.why}</span>
              </span>
            </label>
            <button className="dec-at" onClick={() => show(m.d)} title={tr("dec.openMsg")}>
              {placeOf(m.d, here)}
            </button>
          </li>
        ))}
      </ol>
      <div className="wiki-proposal-acts">
        <button className="primary" disabled={!go.length} onClick={() => onAnswer(go)}>
          {tr("wiki.proposal.go", { n: go.length })}
        </button>
        <button onClick={() => onAnswer([])}>{tr("wiki.proposal.none")}</button>
        <span className="dim">{tr("wiki.proposal.hint")}</span>
      </div>
    </div>
  );
}

/** Why a decision isn't sure, in words. */
function pendingText(d: Decision, items: Decision[], here: string) {
  const p = d.pending;
  if (!p) return "";
  const other = items.find((x) => x.id === p.other);
  return tr(`wiki.pending.${p.kind}`, { n: other ? placeOf(other, here) : "?" }) + (p.why ? `：${p.why}` : "");
}

/** While it is sorted out: a bar for how far the answer has come (none yet: it is still reading). */
function Progress({ progress, elapsed, model }: { progress: number | null; elapsed: string; model?: string }) {
  return (
    <div className="dec-progress">
      <div className={`dec-bar${progress === null ? " reading" : ""}`}>
        <span style={progress === null ? undefined : { width: `${Math.round(progress * 100)}%` }} />
      </div>
      <span className="dim">
        {progress === null ? tr("dec.reading", { model: model || "LLM" }) : tr("dec.writing", { model: model || "LLM", p: Math.round(progress * 100) })} · {elapsed}
      </span>
    </div>
  );
}

/** "Other": decisions in force under no chapter. */
const OTHER = "\u0000";

/** The chapters in their order, each with its decisions in force (and those under none, last). */
/** Every decision is listed, one the agent thinks was replaced too (marked so), but those a
 *  tidying moved out and those the human says aren't decisions: each has a list of its own. */
const listed = (d: Decision) => d.status !== "out" && !(d.status === "not_decision" && d.judged === "human");

/** Its items come in the order they were made, across the project's chats. */
function chaptersOf(view: Decisions) {
  const live = view.items.filter(listed);
  const titles = [...view.chapters.filter((c) => live.some((d) => d.chapter === c)), ...(live.some((d) => !d.chapter || !view.chapters.includes(d.chapter)) ? [OTHER] : [])];
  return titles.map((title) => ({ title, items: live.filter((d) => (title === OTHER ? !d.chapter || !view.chapters.includes(d.chapter) : d.chapter === title)) }));
}

/** What a decision replaced, and what those replaced, oldest first: how it came to be. */
function historyOf(items: Decision[], id: string): Decision[] {
  const out: Decision[] = [];
  const walk = (n: string) => {
    for (const d of items.filter((x) => x.status === "replaced" && x.by === n)) {
      walk(d.id);
      out.push(d);
    }
  };
  walk(id);
  const order = new Map(items.map((d, i) => [d.id, i]));
  return out.sort((a, b) => (order.get(a.id) ?? 0) - (order.get(b.id) ?? 0));
}

/** Where a decision was made, as a chat sees it: "#12" there, its chat too elsewhere. */
const placeOf = (d: Decision, here: string) => (d.chat === here || !d.chat ? `#${d.at}` : `${d.chat_label || "?"} #${d.at}`);
/** The chats the project's Wiki comes from. */
const chatCount = (view: Decisions) => new Set(view.items.map((d) => d.chat)).size;

const chapterName = (c: string) => (c === OTHER ? tr("wiki.other") : c);

/** Pinned atop a chat's recaps: how many decisions hold in how many chapters, its terms; unfolded, the chapters. */
export function WikiCard({ panel, project }: { panel: string; project: string }) {
  const { view, working, elapsed, progress, model } = useDecisions(project, panel);
  const [open, setOpen] = useState(false);
  const [menu, setMenu] = useState<HTMLElement | null>(null);
  const making = useMaking(panel);
  const batch = useBatch(panel);
  const recaps = useRecaps(panel, true, 0);
  if (!view || !view.items.length) return null;
  const redoAll = async () => {
    setMenu(null);
    if (await ask(tr("recap.redoAllAsk", { n: (recaps ?? []).filter((r) => r.chat === panel).length }))) summarizeAll(panel);
  };
  const chapters = chaptersOf(view);
  const n = view.items.filter(listed).length;
  const maybe = view.items.filter((d) => d.status === "replaced").length;
  const ref = { ref: { kind: "wiki" as const, id: panel, title: tr("wiki.name") } };
  const show = (chapter?: string) => openWiki(panel, { project, chat: panel, chapter });
  return (
    <div className="recap-card wiki-card draggable" onPointerDown={(e) => startRefDrag(e, panel, ref, tr("wiki.name"))}>
      <div className="recap-card-head foldable" onClick={(e) => !(e.target as HTMLElement).closest("button:not(.recap-fold)") && setOpen((o) => !o)}>
        <button className="recap-fold" aria-expanded={open} aria-label={tr(open ? "recap.fold" : "recap.unfold")}>
          <Icon name={open ? "dropdown" : "expand"} size={12} />
        </button>
        <span className="wiki-pin" title={tr("wiki.pinned")}>
          <Icon name="pin" size={13} />
        </span>
        <b>{tr("wiki.name")}</b>
        <QuoteButton panel={panel} p={ref} />
        <span className="wiki-acts" onPointerDown={(e) => e.stopPropagation()}>
          <button className="dec-icon dec-redo" disabled={working} title={view.sorted ? tr("dec.sortAgainHint") : tr("dec.sortHint")} aria-label={tr("dec.sortAgain")} onClick={() => sortDecisions(project, panel)}>
            <Icon name="reload" size={14} />
          </button>
          <button className="dec-icon dec-redo" aria-label={tr("dec.menu")} onClick={(e) => setMenu(e.currentTarget)}>
            <Icon name="more" size={14} />
          </button>
          <button className="dec-icon" title={tr("wiki.open")} aria-label={tr("wiki.open")} onClick={() => show()}>
            <Icon name="next" size={14} />
          </button>
        </span>
        {menu && (
          <FloatMenu anchor={menu} onClose={() => setMenu(null)}>
            <button role="menuitem" disabled={!!batch || (!!making && !making.error)} onClick={redoAll} title={tr("recap.redoAllHint")}>
              <Icon name="reload" size={14} /> {tr("recap.redoAll")}
            </button>
          </FloatMenu>
        )}
      </div>
      <div className="recap-card-body">
        <p className="recap-card-summary">
          {tr("wiki.summary", { n, c: chapters.filter((c) => c.title !== OTHER).length })}
          {maybe > 0 && <span className="dim"> · {tr("wiki.maybeCount", { n: maybe })}</span>}
          {chatCount(view) > 1 && <span className="dim"> · {tr("wiki.scope", { n: chatCount(view) })}</span>}
          <span className="dim"> · {working ? "" : !view.sorted ? tr("dec.unsorted") : view.stale ? tr("dec.stale") : tr("dec.upto", { n: view.upto ?? 0 })}</span>
        </p>
        {view.terms.length > 0 && (
          <div className="recap-card-terms">
            {view.terms.slice(0, 12).map((t) => (
              <span key={t.name} title={t.desc}>
                {t.name}
              </span>
            ))}
          </div>
        )}
        {open && (
          <ol className="recap-card-chapters">
            {chapters.map((c, i) => (
              <li
                key={c.title}
                className="draggable"
                onPointerDown={(e) => (e.stopPropagation(), c.title !== OTHER && startRefDrag(e, panel, { ref: { ...ref.ref, item: c.title, title: c.title } }, c.title))}
                onClick={() => show(c.title)}
              >
                <span className="rv-num">{i + 1}</span>
                <span className="rc-title">{chapterName(c.title)}</span>
                <span className="dim rc-range">{c.items.length}</span>
              </li>
            ))}
          </ol>
        )}
        {view.week && (view.week.found + view.week.opened + view.week.used + view.week.doubts > 0) && (
          <p className="dim dec-last">{tr("wiki.week", { looked: view.week.found + view.week.opened, used: view.week.used, doubts: view.week.doubts, fixed: view.week.fixed })}</p>
        )}
        {!!view.proposal && !working && (
          <p className="dec-last">
            <button className="wiki-ask" onClick={() => show()}>{tr("wiki.proposal.wait", { n: view.proposal.moves.length })}</button>
          </p>
        )}
        {batch && <p className="dim dec-last">{tr("recap.redoing", { done: batch.done + 1, total: batch.total })}</p>}
        {working ? <Progress progress={progress} elapsed={elapsed} model={model} /> : view.log.length > 0 && <p className="dim dec-last">{lastRun(view.log[view.log.length - 1])}</p>}
      </div>
    </div>
  );
}

/** For Knowledge's drawer: the chapters, and the way into the Wiki. */
export function WikiSummary({ panel, project, chat, list }: { panel: string; project: string; chat: string; list: Recap[] }) {
  const { view, working, elapsed, progress, model } = useDecisions(project, chat);
  if (!view) return <p className="dim">{tr("common.loading")}</p>;
  const chapters = chaptersOf(view);
  const show = (chapter?: string) => openWiki(panel, { project, chat, chapter, list });
  return (
    <div className="kn-recap wiki-summary">
      <p>
        {tr("wiki.summary", { n: view.items.filter(listed).length, c: chapters.filter((c) => c.title !== OTHER).length })}
        <span className="dim"> · {!view.sorted ? tr("dec.unsorted") : view.stale ? tr("dec.stale") : tr("dec.upto", { n: view.upto ?? 0 })}</span>
      </p>
      {working ? <Progress progress={progress} elapsed={elapsed} model={model} /> : view.log.length > 0 && <p className="dim dec-last">{lastRun(view.log[view.log.length - 1])}</p>}
      <ol className="kn-chapters">
        {chapters.map((c) => (
          <li key={c.title}>
            <button onClick={() => show(c.title)}>
              <b>{chapterName(c.title)}</b>
              <span className="dim">{tr("wiki.count", { n: c.items.length })}</span>
            </button>
          </li>
        ))}
      </ol>
      <div className="wiki-summary-acts">
        <button onClick={() => show()}>
          <Icon name="wiki" size={14} /> {tr("wiki.open")}
        </button>
        <button disabled={working} onClick={() => sortDecisions(project, chat)} title={tr("dec.sortAgainHint")}>
          <Icon name="reload" size={14} /> {view.sorted ? tr("dec.sortAgain") : tr("dec.sort")}
        </button>
      </div>
    </div>
  );
}

/** The Wiki's view: chapters and terms on the left; on the right the decisions of the chapter
 *  picked, each unfolding into how it came to be, or the term picked and where it comes up. */
export function WikiViewer({ panel }: { panel: string }) {
  const v = useWikiViewing(panel);
  const { view, working, elapsed, progress, model, error, left } = useDecisions(v?.project, v?.chat);
  const [pick, setPick] = useState<{ chapter: string } | { term: string } | { set: true } | { out: true } | { ask: true } | null>(null);
  const [query, setQuery] = useState("");
  const [unfolded, setUnfolded] = useState<Set<string>>(new Set());
  const [menu, setMenu] = useState<{ el: HTMLElement; d: Decision } | null>(null);
  // Only the decisions made in the chat it was opened from.
  const [onlyHere, setOnlyHere] = useState(false);
  const here = v?.chat ?? "";
  const mixed = !!view && view.items.some((d) => d.chat !== here);
  const seen = useMemo(() => (view && onlyHere && mixed ? { ...view, items: view.items.filter((d) => d.chat === here) } : view), [view, onlyHere, mixed, here]);
  const chapters = useMemo(() => (seen ? chaptersOf(seen) : []), [seen]);
  useEffect(() => {
    if (!v) return;
    setQuery("");
    setUnfolded(new Set());
    setPick(v.chapter ? { chapter: v.chapter } : null);
  }, [v?.project, v?.chat, v?.chapter]);
  // Nothing picked: the first chapter.
  const asking = !!view?.proposal && (pick ? "ask" in pick : true);
  const chapter = asking ? null : pick && "chapter" in pick ? pick.chapter : (!pick || "ask" in pick) && chapters.length ? chapters[0].title : null;
  const q = query.trim().toLowerCase();
  const found = useMemo(() => {
    if (!seen || !q) return [];
    const at = seen.items.filter((d) => listed(d) && String(d.at) === q.replace(/^#/, ""));
    return at.length ? at : rankDecisions(seen.items.filter(listed), q, seen.terms);
  }, [seen, q]);
  if (!v) return null;
  const close = () => closeWiki(panel);
  const show = (recap: number, at: number) => (v.list ? openForeignRecap(panel, v.project, v.list, recap, at) : openRecap(panel, recap, at));
  const items = view?.items ?? [];
  const byHuman = (seen?.items ?? []).filter((d) => d.judged === "human" && d.status === "not_decision");
  const out = (seen?.items ?? []).filter((d) => d.status === "out");
  const term = view && pick && "term" in pick ? view.terms.find((t) => t.name === pick.term) : undefined;
  const shown = q ? found : chapter !== null ? (chapters.find((c) => c.title === chapter)?.items ?? []) : pick && "set" in pick ? byHuman : pick && "out" in pick ? out : [];
  const set = (d: Decision, s: DecisionStatus | null) => (setDecision(v.project, v.chat, d.id, s, s === "replaced" ? d.by : null), setMenu(null));
  const fold = (id: string) => setUnfolded((u) => (u.has(id) ? (u.delete(id), new Set(u)) : new Set(u.add(id))));
  return (
    <div className="modal-scrim" onMouseDown={(e) => e.target === e.currentTarget && close()}>
      <div className="modal recap-view wiki-view" role="dialog" aria-modal="true" aria-label={tr("wiki.name")}>
        <button className="modal-x" onClick={close} aria-label={tr("common.close")}>
          <Icon name="close" />
        </button>
        {!view ? (
          <p className="dim recap-wait">{tr("common.loading")}</p>
        ) : (
          <div className="rv-cols">
            <aside className="rv-index">
              <h3>
                <Icon name="wiki" size={16} /> {tr("wiki.name")}
              </h3>
              <p className="dim rv-meta">{!view.sorted ? tr("dec.unsortedLong") : view.stale ? tr("dec.staleLong", { n: view.upto ?? 0 }) : tr("dec.uptoShort", { n: view.upto ?? 0 })}</p>
              <div className="wiki-run">
                {working ? <Progress progress={progress} elapsed={elapsed} model={model} /> : view.log.length > 0 && <span className="dim dec-last">{lastRun(view.log[view.log.length - 1])}</span>}
                <button className="dec-sort" disabled={working} onClick={() => sortDecisions(v.project, v.chat)} title={tr("dec.sortAgainHint")}>
                  <Icon name="reload" size={13} /> {view.sorted ? tr("dec.sortAgain") : tr("dec.sort")}
                </button>
              </div>
              {!working && <LastTidy view={view} project={v.project} chat={v.chat} left={left} />}
              {!working && (view.unread ?? 0) >= 20 && <span className="dim dec-last">{tr("wiki.tidy.unread", { n: view.unread ?? 0 })}</span>}
              {error && <p className="dec-error">{tr("dec.error", { why: error })}</p>}
              {view.trouble && <p className="dec-error">{tr("wiki.trouble", { why: view.trouble })}</p>}
              {mixed && (
                <label className="wiki-only">
                  <input type="checkbox" checked={onlyHere} onChange={(e) => setOnlyHere(e.target.checked)} /> {tr("wiki.onlyHere")}
                  <span className="dim"> · {tr("wiki.scope", { n: chatCount(view) })}</span>
                </label>
              )}
              <input className="rv-search" value={query} onChange={(e) => setQuery(e.target.value)} placeholder={tr("wiki.search")} spellCheck={false} />
              <div className="recap-section">{tr("wiki.chapters", { n: chapters.length })}</div>
              <ol className="rv-chapters">
                {view.proposal && (
                  <li className={asking && !q ? "on" : ""}>
                    <button onClick={() => (setQuery(""), setPick({ ask: true }))}>
                      <span className="rv-num">?</span>
                      <span className="rv-ctitle">{tr("wiki.proposal.title")}</span>
                      <span className="dim rv-cmeta">{tr("wiki.count", { n: view.proposal.moves.length })}</span>
                    </button>
                  </li>
                )}
                {chapters.map((c, i) => (
                  <li key={c.title} className={chapter === c.title && !q ? "on" : ""}>
                    <button onClick={() => (setQuery(""), setPick({ chapter: c.title }))}>
                      <span className="rv-num">{i + 1}</span>
                      <span className="rv-ctitle">{chapterName(c.title)}</span>
                      <span className="dim rv-cmeta">{tr("wiki.count", { n: c.items.length })}</span>
                    </button>
                  </li>
                ))}
                {out.length > 0 && (
                  <li className={pick && "out" in pick && !q ? "on" : ""}>
                    <button onClick={() => (setQuery(""), setPick({ out: true }))}>
                      <span className="rv-num">·</span>
                      <span className="rv-ctitle dim">{tr("wiki.out")}</span>
                      <span className="dim rv-cmeta">{tr("wiki.count", { n: out.length })}</span>
                    </button>
                  </li>
                )}
                {byHuman.length > 0 && (
                  <li className={pick && "set" in pick && !q ? "on" : ""}>
                    <button onClick={() => (setQuery(""), setPick({ set: true }))}>
                      <span className="rv-num">·</span>
                      <span className="rv-ctitle dim">{tr("wiki.notDecisions")}</span>
                      <span className="dim rv-cmeta">{tr("wiki.count", { n: byHuman.length })}</span>
                    </button>
                  </li>
                )}
              </ol>
              {view.terms.length > 0 && (
                <>
                  <div className="recap-section">{tr("recap.glossary", { n: view.terms.length })}</div>
                  <div className="rv-terms">
                    {view.terms.map((t) => (
                      <button key={t.name} className={`rv-term${term?.name === t.name ? " on" : ""}`} onClick={() => (setQuery(""), setPick({ term: t.name }))} title={t.desc}>
                        {t.name} <span className="dim">{t.sources.length}</span>
                      </button>
                    ))}
                  </div>
                </>
              )}
            </aside>
            <section className="rv-messages">
              <div className="rv-bar">
                <span className="rv-where">{q ? tr("wiki.found", { n: found.length }) : term ? term.name : asking ? tr("wiki.proposal.title") : chapter !== null ? chapterName(chapter) : tr(pick && "out" in pick ? "wiki.out" : "wiki.notDecisions")}</span>
              </div>
              <div className="rv-list wiki-list">
                {term && !q ? (
                  <div className="wiki-term">
                    {!!term.aliases?.length && <p className="dim">{tr("wiki.aliases", { names: term.aliases.join("、") })}</p>}
                    <p>{term.desc}</p>
                    <p className="dim">{tr("wiki.termIn", { n: term.recaps.length })}</p>
                    <div className="wiki-term-at">
                      {term.sources.map((x) => (
                        <button key={`${x.recap}-${x.at}`} className="dec-at" onClick={() => show(x.recap, x.at)}>
                          #{x.at}
                        </button>
                      ))}
                    </div>
                  </div>
                ) : asking && !q ? (
                  <Proposed view={view} here={here} show={(d) => show(d.recap, d.at)} onAnswer={(ids) => (answerProposal(v.project, v.chat, ids), setPick(null))} />
                ) : !shown.length ? (
                  <p className="dim">{tr("dec.none")}</p>
                ) : (
                  <ol className="wiki-decisions">
                    {shown.map((d) => {
                      const past = historyOf(items, d.id);
                      const isOpen = unfolded.has(d.id);
                      const was = d.history ?? [];
                      const more = past.length + was.length > 0;
                      return (
                        <li key={d.id} className={`${isOpen ? "open" : ""}${d.status === "replaced" ? " maybe" : ""}`}>
                          <div className="wiki-dec">
                            <button className="td-open wiki-fold" aria-expanded={more ? isOpen : undefined} disabled={!more} onClick={() => fold(d.id)}>
                              <span>{d.text}</span>
                              {d.status === "replaced" && d.judged === "check" ? (
                                <span className="wiki-maybe retired">
                                  {tr("wiki.retired")}
                                  {d.why && `：${d.why}`}
                                </span>
                              ) : (
                                d.status === "replaced" && d.by && (
                                  <span className="wiki-maybe">
                                    {tr("wiki.maybe", { n: ((b) => (b ? placeOf(b, here) : "?"))(items.find((x) => x.id === d.by)) })}
                                    {d.why && `：${d.why}`}
                                  </span>
                                )
                              )}
                              {d.status === "out" && (
                                <span className="wiki-maybe">
                                  {d.by && `${tr("wiki.sameAs", { n: ((b) => (b ? placeOf(b, here) : "?"))(items.find((x) => x.id === d.by)) })}：`}
                                  {d.why}
                                </span>
                              )}
                              {d.pending && <span className="wiki-maybe">{pendingText(d, items, here)}</span>}
                              {d.status !== "replaced" &&
                                (d.partly ?? []).map((p) => (
                                  <span key={p.by} className="wiki-maybe partly">
                                    {tr("wiki.partly", { n: ((b) => (b ? placeOf(b, here) : "?"))(items.find((x) => x.id === p.by)) })}
                                    {p.why && `：${p.why}`}
                                  </span>
                                ))}
                              <span className="dim wiki-dec-meta">
                                {d.chat !== here && d.chat_label ? `${d.chat_label} · ` : ""}
                                {d.recap_title ? `${d.recap_title} · ` : ""}#{d.at}
                                {d.gone && ` · ${tr("wiki.gone")}`}
                                {was.length > 0 && ` · ${tr("wiki.reworded", { n: was.length })}`}
                                {past.length > 0 && ` · ${tr("wiki.changes", { n: past.length })}`}
                                {d.judged === "human" && ` · ${tr("dec.byHuman")}`}
                                {d.important && ` · ${tr("wiki.important")}`}
                                {d.rewritten && ` · ${tr("wiki.rewritten")}`}
                                {d.added && ` · ${tr("wiki.added")}`}
                                {d.stats && d.stats.found + d.stats.opened + d.stats.used + d.stats.doubts > 0 && ` · ${tr("wiki.stats", { looked: d.stats.found + d.stats.opened, used: d.stats.used, doubts: d.stats.doubts, wrong: d.stats.wrong })}`}
                              </span>
                            </button>
                            {d.status === "out" && (
                              <button className="wiki-back" onClick={() => set(d, "in_force")}>
                                {tr("wiki.putBack")}
                              </button>
                            )}
                            {d.pending && (
                              <button className="wiki-back" onClick={() => set(d, "in_force")}>
                                {tr("wiki.confirm")}
                              </button>
                            )}
                            <button className="dec-at" disabled={d.gone} onClick={() => show(d.recap, d.at)} title={tr(d.gone ? "wiki.gone" : "dec.openMsg")}>
                              {placeOf(d, here)}
                            </button>
                            <button className="dec-more" aria-label={tr("dec.menu")} onClick={(e) => setMenu({ el: e.currentTarget, d })}>
                              <Icon name="more" size={14} />
                            </button>
                          </div>
                          {d.offer && (
                            <div className="wiki-offer">
                              <span className="dim">{tr("wiki.offer")}</span> {d.offer}
                              <button onClick={() => answerOffer(v.project, v.chat, d.id, true)}>{tr("wiki.offerTake")}</button>
                              <button onClick={() => answerOffer(v.project, v.chat, d.id, false)}>{tr("wiki.offerLeave")}</button>
                            </div>
                          )}
                          {isOpen && (
                            <ol className="wiki-history">
                              {past.map((p) => (
                                <li key={p.id}>
                                  <span className="wiki-when">
                                    {p.recap_title} · <button onClick={() => show(p.recap, p.at)}>{placeOf(p, here)}</button>
                                  </span>
                                  <span className="wiki-was">{p.text}</span>
                                  {p.why && <span className="dim wiki-why">→ {p.why}</span>}
                                </li>
                              ))}
                              {was.map((w, k) => (
                                <li key={`w${k}`}>
                                  <span className="wiki-when">
                                    {tr("wiki.saidBefore", { when: when(w.until) })} · #{w.at}
                                  </span>
                                  <span className="wiki-was">{w.text}</span>
                                </li>
                              ))}
                              <li className="now">
                                <span className="wiki-when">
                                  {d.recap_title} · <button onClick={() => show(d.recap, d.at)}>{placeOf(d, here)}</button> · {tr("wiki.now")}
                                </span>
                                <span className="wiki-was">{d.text}</span>
                              </li>
                            </ol>
                          )}
                        </li>
                      );
                    })}
                  </ol>
                )}
              </div>
            </section>
          </div>
        )}
        {menu && (
          <FloatMenu anchor={menu.el} onClose={() => setMenu(null)}>
            <button role="menuitem" onClick={() => set(menu.d, "in_force")}>{tr("dec.set.in_force")}</button>
            <button role="menuitem" onClick={() => set(menu.d, "not_decision")}>{tr("dec.set.not_decision")}</button>
            {menu.d.judged === "human" && <button role="menuitem" onClick={() => set(menu.d, null)}>{tr("dec.set.llm")}</button>}
          </FloatMenu>
        )}
      </div>
    </div>
  );
}

