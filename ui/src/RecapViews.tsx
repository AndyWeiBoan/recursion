// Recaps (#55) on screen: the dialog where a recap is made (the agent's draft, which the human
// can change before the messages are put away), the read-only view of a recap (its chapters on the
// left, the messages of the one picked on the right), and the list in the 產出 drawer.
import { lazy, Suspense, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { useSnapshot, useWorkspace } from "./client";
import { t as tr } from "./i18n";
import { Icon } from "./icons";
import { QuoteButton, startRefDrag } from "./refs";
import { cancelRecap, isForeign, clearChat, closeRecap, deleteRecap, hideRecap, listRecap, openRecap, restoreRecap, recapName, saveRecap, editDraft, summarizeRecap, summed, unask, useAsking, SUMMARY_MAX, useMaking, useRecapMessages, useRecaps, useViewing, type Making, type Recap, type RecapDraft } from "./recaps";
import { chatsOf, type Member, type Msg, type Workspace } from "./types";
import { openThreads } from "./threadsUI";
import { renderMarkdown, toolName } from "./WorkspaceView";
import { WikiCard } from "./WikiViews";
import { useDecisions } from "./decisions";
import { splitOpenUI } from "./openuiSplit";

const OpenUIBlock = lazy(() => import("./OpenUI"));

const day = (ts: number) => new Date(ts).toLocaleDateString([], { month: "numeric", day: "numeric" });
const clock = (ts: number) => new Date(ts).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
const span = (r: Recap) => (day(r.start) === day(r.end) ? `${day(r.start)} ${clock(r.start)}–${clock(r.end)}` : `${day(r.start)} – ${day(r.end)}`);
const who = (from: string, byId: Map<string, Member>) => (from === "you" ? tr("common.you") : "@" + (byId.get(from)?.alias ?? tr("agent.gone")));

/** Whether a recap can be made now: everyone idle and nothing waiting (as the daemon requires). */
export function recapBlocked(ws: Workspace | null): string | null {
  if (!ws) return null;
  const busy = ws.members.filter((m) => m.status !== "idle");
  if (busy.length) return tr("recap.busyHint", { who: busy.map((m) => "@" + m.alias).join(" ") });
  if (ws.round?.waiting?.length) return tr("recap.queuedHint");
  return null;
}

/** The last message a recap can end at: finished, and after the last recap. */
export const lastFinished = (ws: Workspace | null) => [...(ws?.messages ?? [])].reverse().find((m) => !m.streaming)?.seq;

/** "Put away #a–#b?" with OK and Cancel, no scrim: on OK it is done at once, its card in the Recaps tab, summed up
 *  right away if asked; then whether every agent compacts too. */
function RecapAsk({ panel }: { panel: string }) {
  const a = useAsking(panel);
  const ws = useWorkspace(panel);
  const [compact, setCompact] = useState(false);
  useEffect(() => setCompact(false), [a]);
  if (!a || !ws) return null;
  const to = a.upto ?? lastFinished(ws);
  // The chat's first kept message, fetched or not (a long chat comes with its latest only).
  const from = ws.first ?? ws.messages[0]?.seq;
  if (to === undefined || from === undefined) return null;
  const n = (ws.older ?? 0) + ws.messages.filter((m) => m.seq >= from && m.seq <= to).length;
  const ok = () => {
    unask(panel);
    clearChat(panel, to, a.summarize, a.summarize && compact);
    openThreads(panel, { filter: "recap", msg: null });
  };
  return (
    <div className="recap-ask" role="alertdialog" aria-label={tr("recap.ask", { from, to, n })} onKeyDown={(e) => e.key === "Escape" && unask(panel)}>
      <p>{tr(a.summarize ? "recap.askSum" : "recap.ask", { from, to, n })}</p>
      {a.summarize && (
        <label className="recap-ask-check">
          <input type="checkbox" checked={compact} onChange={(e) => setCompact(e.target.checked)} /> {tr("recap.askCompact")}
        </label>
      )}
      <div className="recap-actions">
        <button onClick={() => unask(panel)}>{tr("common.cancel")}</button>
        <button className="primary" autoFocus onClick={ok}>
          {tr("common.ok")}
        </button>
      </div>
    </div>
  );
}

/** Making a recap: who is writing it, then the draft to look over and change. */
/** How long ago `since` was, in minutes and seconds; it ticks. */
function useElapsed(since: number | undefined) {
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    if (!since) return;
    const t = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(t);
  }, [since]);
  if (!since) return "";
  const s = Math.max(0, Math.round((now - since) / 1000));
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
}

/** What the recap being made is doing, in a line. */
function makingText(m: Making) {
  if (m.draft) return tr("recap.chip.ready", { from: m.from, to: m.to });
  if (m.error) return tr("recap.chip.error");
  if (!m.writing) return tr("recap.make.starting");
  const who = m.writing.model ?? "@" + m.writing.by;
  if (m.writing.try > 1) return tr("recap.make.fixing", { who, n: m.writing.try });
  return m.writing.chars ? tr("recap.make.writing", { who, n: m.writing.chars.toLocaleString() }) : tr("recap.make.reading", { who, n: (m.to - m.from + 1).toLocaleString() });
}

/** How far the draft has come: a sweep while the writer reads, then what it has written against
 *  about what a draft of this many messages comes to (a guess; it stops short until it is in). */
function MakingProgress({ m, count }: { m: Making; count: number }) {
  if (m.draft || m.error) return null;
  const chars = m.writing?.chars ?? 0;
  const expect = Math.min(10000, Math.max(2500, 1500 + count * 2.5));
  const done = m.writing && m.writing.try > 1 ? 0 : Math.min(0.95, chars / expect);
  return (
    <div className={`recap-progress${done ? "" : " sweep"}`} role="progressbar" aria-valuemin={0} aria-valuemax={100} aria-valuenow={done ? Math.round(done * 100) : undefined}>
      <span style={done ? { width: `${done * 100}%` } : undefined} />
    </div>
  );
}

/** In the chat's head, after its agents, while a summary is written in the background: a quiet line of how it goes,
 *  then that the draft is ready (or why not), which opens it on its card; gone once it is saved or dropped. */
export function RecapStatus({ panel }: { panel: string }) {
  const m = useMaking(panel);
  const took = useElapsed(m && !m.draft && !m.error ? m.since : undefined);
  // A draft waits here until it is saved or dropped, opened or not.
  if (!m || (!m.hidden && !m.draft)) return null;
  const range = `#${m.from}–#${m.to}`;
  if (m.draft || m.error)
    return (
      <button className={`recap-status ${m.draft ? "ready" : "error"}`} onClick={() => (m.draft && openThreads(panel, { filter: "recap", msg: null }), hideRecap(panel, false))}>
        <Icon name="recap" size={13} /> {tr(m.draft ? "recap.notice.ready" : "recap.chip.error")} · <u>{tr(m.draft ? "recap.chip.look" : "recap.chip.open")}</u>
      </button>
    );
  const who = m.writing?.model ?? (m.writing ? "@" + m.writing.by : "");
  const chars = m.writing?.chars;
  return (
    <button className="recap-status" onClick={() => openThreads(panel, { filter: "recap", msg: null })} title={m.writing ? tr("recap.make.account", { who: "@" + m.writing.by }) : undefined}>
      <Icon name="busy" size={13} /> {tr("recap.notice.writing", { range, who })}
      {chars ? ` · ${tr("recap.notice.chars", { n: chars.toLocaleString() })}` : ""}
      {took && ` · ${took}`}
    </button>
  );
}

/** Write the draft in the background: the dialog goes, its card shows in the Recaps tab. */
function tuck(panel: string) {
  hideRecap(panel, true);
  openThreads(panel, { filter: "recap", msg: null });
}

/** Text of the draft that reads as text and is changed in place: a box only on hover and while typed in, as tall as
 *  what it holds. */
function Ed({ value, onChange, label, className = "" }: { value: string; onChange: (v: string) => void; label: string; className?: string }) {
  const ref = useRef<HTMLTextAreaElement>(null);
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${el.scrollHeight}px`;
  }, [value]);
  return <textarea ref={ref} rows={1} className={`ed ${className}`} value={value} aria-label={label} spellCheck={false} onChange={(e) => onChange(e.target.value.replace(/\n/g, " "))} />;
}

/** Chapters of a draft drawn at a time. */
const CHAPTERS_AT_ONCE = 4;

/** Whether a draft can be saved as it is. */
const savable = (d: RecapDraft) => {
  const n = [...d.summary.trim()].length;
  return d.title.trim() !== "" && n > 0 && n <= SUMMARY_MAX && d.chapters.every((c) => c.title.trim());
};

/** The draft, opened on its card: reads as a laid-out recap, any text changed in place (kept while it is closed and
 *  opened again); the card's buttons under it save or drop it. */
function DraftForm({ panel, m }: { panel: string; m: Making }) {
  const d = m.draft!;
  const n = [...d.summary.trim()].length;
  const edit = (f: (x: RecapDraft) => void) => editDraft(panel, f);
  // A long draft is drawn a few chapters at a time, more as it is scrolled to its end; its terms after the last.
  const [upto, setUpto] = useState(CHAPTERS_AT_ONCE);
  const more = useRef<HTMLDivElement>(null);
  const all = upto >= d.chapters.length;
  useEffect(() => {
    const el = more.current;
    if (!el || all) return;
    const io = new IntersectionObserver((es) => es.some((e) => e.isIntersecting) && setUpto((n) => n + CHAPTERS_AT_ONCE), { root: el.closest(".recap-card-draft"), rootMargin: "200px" });
    io.observe(el);
    return () => io.disconnect();
  }, [all, upto]);
  return (
    <div className="recap-form">
      <p className="dim recap-draft-by">{tr("recap.make.editHint", { who: m.by ? "@" + m.by : "" })}</p>
      <Ed className="ed-title" value={d.title} onChange={(v) => edit((x) => (x.title = v))} label={tr("recap.title")} />
      <div className="recap-draft-summary">
        <Ed value={d.summary} onChange={(v) => edit((x) => (x.summary = v))} label={tr("recap.summary")} />
        <span className={n > SUMMARY_MAX ? "recap-over" : "dim"}>{n}/{SUMMARY_MAX}</span>
      </div>
      <div className="recap-section">{tr("recap.chapters", { n: d.chapters.length })}</div>
      <ol className="recap-draft-chapters">
        {d.chapters.slice(0, upto).map((c, i) => (
          <li key={i}>
            <span className="rv-num">{i + 1}</span>
            <div>
              <div className="recap-draft-head">
                <Ed className="ed-ch" value={c.title} onChange={(v) => edit((x) => (x.chapters[i].title = v))} label={tr("recap.chapterTitle")} />
                <span className="rc-range dim">#{c.from}–#{c.to}</span>
              </div>
              <Ed className="ed-desc" value={c.desc} onChange={(v) => edit((x) => (x.chapters[i].desc = v))} label={tr("recap.chapterDesc")} />
              {!!c.marks?.length && (
                <ul className="recap-draft-marks">
                  {c.marks.map((mk, j) => (
                    <li key={j} className={`k-${mk.kind}`}>
                      <span className="recap-kind">{tr(mk.kind === "decision" ? "recap.decision" : mk.kind === "agent_decision" ? "recap.agentDecision" : mk.kind === "proposal" ? "recap.proposal" : "recap.todo")}</span>
                      <span>{mk.text}</span>
                      <button className="recap-x" onClick={() => edit((x) => x.chapters[i].marks!.splice(j, 1))} aria-label={tr("common.remove")}>
                        <Icon name="close" size={11} />
                      </button>
                    </li>
                  ))}
                </ul>
              )}
            </div>
          </li>
        ))}
      </ol>
      {!all && <div ref={more} className="dim recap-more">{tr("common.loading")}</div>}
      {all && d.glossary.length > 0 && (
        <>
          <div className="recap-section">{tr("recap.glossary", { n: d.glossary.length })}</div>
          <ul className="recap-draft-terms">
            {d.glossary.map((t, i) => (
              <li key={i}>
                <Ed className="ed-term" value={t.name} onChange={(v) => edit((x) => (x.glossary[i].name = v))} label={tr("recap.termName")} />
                <Ed className="ed-desc" value={t.desc} onChange={(v) => edit((x) => (x.glossary[i].desc = v))} label={tr("recap.termDesc")} />
                <button className="recap-x" onClick={() => edit((x) => x.glossary.splice(i, 1))} aria-label={tr("common.remove")}>
                  <Icon name="close" size={11} />
                </button>
              </li>
            ))}
          </ul>
        </>
      )}
    </div>
  );
}

export function RecapDialog({ panel }: { panel: string }) {
  const m = useMaking(panel);
  // A draft is looked over on its card, not here.
  if (!m || m.hidden || m.draft) return <RecapAsk panel={panel} />;
  return (
    <div className="modal-scrim">
      <div className="modal recap-make" role="dialog" aria-modal="true" aria-label={tr("recap.make.title", { from: m.from, to: m.to })}>
        <button className="modal-x" onClick={() => tuck(panel)} aria-label={tr("recap.make.hide")}>
          <Icon name="close" />
        </button>
        <h3>{tr("recap.make.title", { from: m.from, to: m.to })}</h3>
        <p className="dim recap-note">{tr(m.compact ? "recap.make.noteCompact" : "recap.make.note")}</p>
        {m.error ? (
          <div className="recap-wait">
            <p className="recap-error">{m.error}</p>
            <div className="recap-actions">
              <button onClick={() => cancelRecap(panel)}>{tr("common.cancel")}</button>
              <button className="primary" onClick={() => summarizeRecap(panel, m.id)}>{tr("recap.make.retry")}</button>
            </div>
          </div>
        ) : (
          <div className="recap-wait">
            <Icon name="busy" /> {m.writing?.by ? tr(m.writing.try > 1 ? "recap.make.fixing" : "recap.make.writing", { who: "@" + m.writing.by, n: m.writing.try }) : tr("recap.make.starting")}
            <div className="recap-actions">
              <button onClick={() => cancelRecap(panel)}>{tr("common.cancel")}</button>
              <button className="primary" onClick={() => tuck(panel)}>{tr("recap.make.hide")}</button>
            </div>
          </div>
        )}
      </div>
    </div>
  );
}

/** The messages to show, with runs of one agent's tool calls under one heading; permission asks left out (their tool call shows). */
function grouped(msgs: Msg[]) {
  const out: { m: Msg; more: Msg[] }[] = [];
  for (const m of msgs) {
    if (m.kind === "permission") continue;
    const last = out[out.length - 1];
    if (m.kind === "tool" && last && last.m.kind === "tool" && last.m.from === m.from) last.more.push(m);
    else out.push({ m, more: [] });
  }
  return out;
}

/** A chapter's description, its [N] message numbers as links to them; elsewhere they are left out. */
function withCites(desc: string, show: (seq: number) => void) {
  return desc.split(/(\[\d+\])/).map((part, k) => {
    const n = /^\[(\d+)\]$/.exec(part)?.[1];
    return n ? (
      <button key={k} className="rv-cite" onClick={(e) => (e.stopPropagation(), show(Number(n)))} title={`#${n}`}>
        #{n}
      </button>
    ) : (
      part
    );
  });
}

/** A description without its [N] message numbers, where they can't be followed (a tooltip). */
export const uncited = (desc: string) => desc.replace(/\s*\[\d+\]/g, "");

/** One message of a recap, read-only: who, when, and its words (a tool call or a card in a line); `more`, tool calls after it. */
function RecapMsg({ m, more, byId, lit, panel, log }: { m: Msg; more: Msg[]; byId: Map<string, Member>; lit: number[]; panel: string; log: Msg[] }) {
  const head = (
    <div className="rv-head">
      <b>#{m.seq}</b> {who(m.from, byId)} <span className="dim">{clock(m.ts)}</span>
    </div>
  );
  let body: React.ReactNode = null;
  if (m.kind === "text" && m.text.includes("```openui"))
    // Its cards as they were, folded, read-only: what the human answered is read from the recap's messages.
    body = splitOpenUI(m.text).map((x, i) =>
      x.ui !== undefined ? (
        <Suspense key={i} fallback={<pre className="oui-raw">{x.ui}</pre>}>
          <OpenUIBlock src={x.ui} done panel={panel} msg={m.id} readonly log={log} whole={"text" in m ? m.text : undefined} />
        </Suspense>
      ) : (
        <div key={i} className="md" dangerouslySetInnerHTML={{ __html: renderMarkdown(x.md ?? "", {}, false) }} />
      ),
    );
  else if (m.kind === "text") body = <div className="md" dangerouslySetInnerHTML={{ __html: renderMarkdown(m.text, {}, m.from === "you") }} />;
  else if (m.kind === "tool")
    body = [m, ...more].map((t) => (
      <div key={t.id} id={t === m ? undefined : `rv-${t.seq}`} className="rv-tool dim">
        › {t.kind === "tool" && `${toolName(t.name)} ${t.summary}`}
      </div>
    ));
  else if (m.kind === "doc") body = <div className="rv-tool"><Icon name="doc" size={12} /> {m.title}</div>;
  else if ("text" in m && typeof m.text === "string") body = <div className="rv-tool dim">{m.text}</div>;
  return (
    <div className={`rv-msg${m.from === "you" ? " you" : ""}${[m, ...more].some((x) => lit.includes(x.seq)) ? " lit" : ""}`} id={`rv-${m.seq}`}>
      {more.length ? (
        <div className="rv-head">
          <b>#{m.seq}–#{more[more.length - 1].seq}</b> {who(m.from, byId)} <span className="dim">{clock(m.ts)}</span>
        </div>
      ) : (
        head
      )}
      {body}
    </div>
  );
}

/** A recap, read-only: its summary, chapters and glossary on the left; the messages of the chapter
 *  picked (or all of them, or those matching a search) on the right. */
export function RecapViewer({ panel, byId }: { panel: string; byId: Map<string, Member> }) {
  const v = useViewing(panel);
  const ws = useWorkspace(panel);
  const recaps = useRecaps(panel, !!v, ws?.recaps?.length ?? 0);
  const msgs = useRecapMessages(panel, v?.id ?? null);
  const r = recaps?.find((x) => x.id === v?.id);
  const [chapter, setChapter] = useState<number | null>(null);
  const [query, setQuery] = useState("");
  const [lit, setLit] = useState<number[]>([]);
  const right = useRef<HTMLDivElement>(null);
  // Opened at a message (a link to it): its chapter, scrolled to it and lit.
  useEffect(() => {
    if (!r) return;
    const seq = v?.seq;
    const at = seq === undefined ? -1 : r.chapters.findIndex((c) => seq >= c.from && seq <= c.to);
    setChapter(at >= 0 ? at : null);
    setLit(seq === undefined ? [] : [seq]);
    setQuery("");
  }, [r?.id, v?.seq]);
  useEffect(() => {
    if (!lit.length || !msgs) return;
    requestAnimationFrame(() => document.getElementById(`rv-${lit[0]}`)?.scrollIntoView({ block: "center" }));
  }, [lit, msgs, chapter]);
  const shown = useMemo(() => {
    if (!msgs || !r) return [];
    const q = query.trim().toLowerCase();
    if (q) return msgs.filter((m) => ("text" in m && typeof m.text === "string" && m.text.toLowerCase().includes(q)) || (m.kind === "tool" && m.summary.toLowerCase().includes(q)));
    const c = chapter === null ? null : r.chapters[chapter];
    return c ? msgs.filter((m) => m.seq >= c.from && m.seq <= c.to) : msgs;
  }, [msgs, r, chapter, query]);
  // The chapters a search finds: in their own words, or holding a message it finds.
  const hits = useMemo(() => {
    if (!r) return [];
    const q = query.trim().toLowerCase();
    return r.chapters.flatMap((c, i) =>
      !q || [c.title, c.desc, ...(c.marks ?? []).map((m) => m.text)].some((x) => x.toLowerCase().includes(q)) || shown.some((m) => m.seq >= c.from && m.seq <= c.to) ? [i] : [],
    );
  }, [r, query, shown]);
  if (!v) return null;
  const go = (i: number | null, seqs: number[] = []) => (setQuery(""), setChapter(i), setLit(seqs), right.current?.scrollTo({ top: 0 }));
  const term = (sources: string[]) => {
    const seqs = sources.map((s) => Number(s.split(":").pop())).filter((n) => !Number.isNaN(n));
    const at = r?.chapters.findIndex((c) => seqs[0] >= c.from && seqs[0] <= c.to) ?? -1;
    go(at >= 0 ? at : null, seqs);
  };
  return (
    <div className="modal-scrim" onMouseDown={(e) => e.target === e.currentTarget && closeRecap(panel)}>
      <div className="modal recap-view" role="dialog" aria-modal="true" aria-label={r ? recapName(r) : tr("recap.name")}>
        <button className="modal-x" onClick={() => closeRecap(panel)} aria-label={tr("common.close")}>
          <Icon name="close" />
        </button>
        {!r ? (
          <p className="dim recap-wait">{recaps ? tr("recap.gone") : tr("common.loading")}</p>
        ) : (
          <div className="rv-cols">
            <aside className="rv-index">
              <h3>{recapName(r)}</h3>
              <p className="dim rv-meta">
                {span(r)} · #{r.from}–#{r.to} · {tr("recap.count", { n: r.count })}
                {r.by && ` · @${r.by}`}
              </p>
              {summed(r) ? (
                <p className="rv-summary">{r.summary}</p>
              ) : (
                <div className="rv-summary dim">
                  {tr("recap.notSummedView")}
                  {!isForeign(panel) && <SumUp panel={panel} r={r} />}
                </div>
              )}
              <input className="rv-search" value={query} onChange={(e) => setQuery(e.target.value)} placeholder={tr("recap.search")} spellCheck={false} />
              <div className="recap-section">{query ? tr("recap.chaptersFound", { n: hits.length, all: r.chapters.length }) : tr("recap.chapters", { n: r.chapters.length })}</div>
              <ol className="rv-chapters">
                {r.chapters.map((c, i) => !hits.includes(i) ? null : (
                  <li key={i} className={chapter === i && !query ? "on" : ""}>
                    <button onClick={() => go(i)}>
                      <span className="rv-num">{i + 1}</span>
                      <span className="rv-ctitle">{c.title}</span>
                      <span className="dim rv-cmeta">
                        #{c.from}–#{c.to}
                        {!!c.marks?.length && chapter !== i && ` · ${c.marks.length} ${tr("recap.marksShort")}`}
                      </span>
                    </button>
                    {chapter === i && !query && (
                      <div className="rv-cmore">
                        {c.desc && <p className="rv-cdesc">{withCites(c.desc, (n) => go(i, [n]))}</p>}
                        {c.marks?.map((mk, j) => (
                          <button key={j} className={`rv-mark ${mk.kind}`} onClick={() => go(i, [mk.at])}>
                            <span className="rv-kind">{tr(mk.kind === "decision" ? "recap.decision" : mk.kind === "agent_decision" ? "recap.agentDecision" : mk.kind === "proposal" ? "recap.proposal" : "recap.todo")}</span>
                            <span className="rv-mtext">{mk.text}</span>
                            <span className="dim rv-at">#{mk.at}</span>
                          </button>
                        ))}
                      </div>
                    )}
                  </li>
                ))}
              </ol>
              {r.glossary.length > 0 && (
                <>
                  <div className="recap-section">{tr("recap.glossary", { n: r.glossary.length })}</div>
                  <div className="rv-terms">
                    {r.glossary.map((t, i) => (
                      <button key={i} className="rv-term" onClick={() => term(t.sources)} title={t.desc}>
                        {t.name} <span className="dim">{t.sources.length}</span>
                      </button>
                    ))}
                  </div>
                </>
              )}
            </aside>
            <section className="rv-messages">
              <div className="rv-bar">
                <span className="rv-where">{query ? tr("recap.found", { n: shown.length }) : chapter === null ? tr("recap.all", { n: r.count }) : `${chapter + 1}. ${r.chapters[chapter].title}`}</span>
                {(chapter !== null || query) && (
                  <button onClick={() => go(null)} className="rv-all">
                    {tr("recap.showAll")}
                  </button>
                )}
              </div>
              <div className="rv-list" ref={right}>
                {!msgs ? <p className="dim">{tr("common.loading")}</p> : shown.length ? grouped(shown).map(({ m, more }) => <RecapMsg key={m.id} m={m} more={more} byId={byId} lit={lit} panel={panel} log={msgs} />) : <p className="dim">{tr("recap.none")}</p>}
              </div>
            </section>
          </div>
        )}
      </div>
    </div>
  );
}

/** Sum a recap up (again): an agent writes the draft in the background; one at a time per chat. */
function SumUp({ panel, r }: { panel: string; r: Recap }) {
  const making = useMaking(panel);
  const busy = !!making;
  return (
    <button disabled={busy} title={busy ? tr("recap.err.summing") : tr("recap.summarizeHint")} onClick={() => summarizeRecap(panel, r.id)}>
      {tr(summed(r) ? "recap.resummarize" : "recap.summarize")}
    </button>
  );
}

/** A recap card's tools, as icons at the end of its foot: read its messages, sum it up again, put it back into the chat
 *  (only the latest: the chat goes on from it), take it off the list (or back on), delete it for good (asked once more
 *  in place). While it is summed up, only reading. */
function CardTools({ panel, r, summing }: { panel: string; r: Recap; summing: boolean }) {
  const ws = useWorkspace(panel);
  const making = useMaking(panel);
  const latest = [...(ws?.recaps ?? [])].reverse().find((x) => !x.deleted)?.id === r.id;
  const mine = r.chat === panel;
  // Archived: off the list, its decisions in the Wiki; not before they are.
  const { inWiki } = useRecapSplit(panel, ws ?? ({} as Workspace));
  const sorted = inWiki(r);
  const [sure, setSure] = useState(false);
  useEffect(() => {
    if (!sure) return;
    const t = setTimeout(() => setSure(false), 4000);
    return () => clearTimeout(t);
  }, [sure]);
  const tool = (icon: Parameters<typeof Icon>[0]["name"], label: string, act: () => void, opt: { disabled?: boolean; hint?: string; cls?: string } = {}) => (
    <button className={`recap-tool${opt.cls ? " " + opt.cls : ""}`} disabled={opt.disabled} title={opt.hint ?? label} aria-label={label} onClick={act}>
      <Icon name={icon} size={15} />
    </button>
  );
  return (
    <span className="recap-tools">
      {tool("preview", tr(summed(r) ? "recap.open" : "recap.openRaw"), () => openRecap(panel, r.id))}
      {mine && !summing && (
        <>
          {summed(r) && tool("summarize", tr("recap.resummarize"), () => summarizeRecap(panel, r.id), { disabled: !!making, hint: making ? tr("recap.err.summing") : tr("recap.summarizeHint") })}
          {tool("rewind", tr("recap.restore"), () => restoreRecap(panel, r.id), { disabled: !latest, hint: tr(latest ? "recap.restoreHint" : "recap.err.notLast") })}
          {tool(r.hidden ? "unarchive" : "archive", tr(r.hidden ? "recap.relist" : "recap.unlist"), () => listRecap(panel, r.id, !r.hidden), { disabled: !r.hidden && !sorted, hint: r.hidden ? undefined : tr(sorted ? "recap.unlistHint" : "recap.unlistNotYet") })}
          {sure ? (
            <button className="recap-tool-sure" onClick={() => deleteRecap(panel, r.id)}>
              {tr("recap.deleteSure")}
            </button>
          ) : (
            tool("trash", tr("recap.delete"), () => setSure(true), { cls: "danger", hint: tr("recap.deleteHint") })
          )}
        </>
      )}
    </span>
  );
}

/** One recap's card: a head that folds it open (its draft while there is one, else its chapters), what it holds
 *  (summary and terms, or how it starts and ends), how a summary being written goes, and a foot with its dates and
 *  counts, the step it is waiting for, and its tools. All but the head line up with the title, past the fold. */
function RecapCard({ panel, r }: { panel: string; r: Recap }) {
  const making = useMaking(panel);
  const [open, setOpen] = useState(false);
  const mine = r.chat === panel;
  const name = recapName(r);
  const summing = making?.id === r.id && mine;
  const took = useElapsed(summing && !making?.draft && !making?.error ? making?.since : undefined);
  const drafting = summing && !!making?.draft;
  const expandable = drafting || summed(r);
  const expanded = drafting ? !making!.hidden : open;
  const toggle = () => (drafting ? hideRecap(panel, !making!.hidden) : setOpen((o) => !o));
  // As many as fit on one line, fading out at its end; all of them in the read-only view.
  const terms = r.glossary.slice(0, TERMS_SHOWN);
  return (
    <div className={`recap-card${mine ? " draggable" : ""}${r.hidden ? " unlisted" : ""}${drafting ? " drafted" : ""}`} onPointerDown={(e) => mine && startRefDrag(e, panel, { ref: { kind: "recap", id: String(r.id), title: name } }, name)}>
      <div className={`recap-card-head${expandable ? " foldable" : ""}`} onClick={(e) => expandable && !(e.target as HTMLElement).closest("button:not(.recap-fold)") && toggle()}>
        {expandable ? (
          <button className="recap-fold" aria-expanded={expanded} aria-label={tr(expanded ? "recap.fold" : "recap.unfold")}>
            <Icon name={expanded ? "dropdown" : "expand"} size={12} />
          </button>
        ) : (
          <span className="recap-fold" />
        )}
        <b title={name}>{name}</b>
        {mine && <QuoteButton panel={panel} p={{ ref: { kind: "recap", id: String(r.id), title: name } }} />}
      </div>
      <div className="recap-card-body">
        {summed(r) ? (
          <p className="recap-card-summary" title={r.summary}>{r.summary}</p>
        ) : (
          <div className="recap-card-ends dim">
            {r.opening && <p>「{r.opening}」</p>}
            {r.closing && r.closing !== r.opening && <p>⋯「{r.closing}」</p>}
          </div>
        )}
        {terms.length > 0 && (
          <div className="recap-card-terms">
            {terms.map((t, i) => (
              <span key={i} title={t.desc}>
                {t.name}
              </span>
            ))}
          </div>
        )}
        {open && !drafting && (
          <ol className="recap-card-chapters">
            {r.chapters.map((c, i) => (
              <li
                key={i}
                className={mine ? "draggable" : ""}
                onPointerDown={(e) => (e.stopPropagation(), mine && startRefDrag(e, panel, { ref: { kind: "recap", id: String(r.id), item: `${c.from}-${c.to}`, title: c.title } }, c.title))}
                onClick={() => openRecap(panel, r.id, c.from)}
                title={uncited(c.desc)}
              >
                <span className="rv-num">{i + 1}</span>
                <span className="rc-title">{c.title}</span>
                <span className="dim rc-range">#{c.from}–#{c.to}</span>
              </li>
            ))}
          </ol>
        )}
        {summing && making && !making.draft && (
          <>
            <p className="recap-card-making" title={making.writing ? tr("recap.make.account", { who: "@" + making.writing.by }) : undefined}>
              {makingText(making)}
              {took && <span className="dim"> · {took}</span>}
            </p>
            <MakingProgress m={making} count={r.count} />
          </>
        )}
        {drafting && !making!.hidden && (
          <div className="recap-card-draft" onPointerDown={(e) => e.stopPropagation()}>
            <DraftForm panel={panel} m={making!} />
          </div>
        )}
      </div>
      <div className="recap-card-foot" onPointerDown={(e) => e.stopPropagation()}>
        <span className="dim recap-card-meta">
          {span(r)} · {tr("recap.count", { n: r.count })}
          {summed(r) && ` · ${tr("recap.chapters", { n: r.chapters.length })}`}
          {!mine && r.chat_label && ` · ${r.chat_label}`}
          {!summed(r) && !summing && <span className="recap-unsummed"> · {tr("recap.notSummed")}</span>}
          {drafting && <span className="recap-unsummed"> · {tr("recap.notice.ready")}</span>}
        </span>
        {mine &&
          (summing ? (
            making?.draft ? (
              <>
                <button className="primary" disabled={!savable(making.draft)} title={tr(making.compact ? "recap.make.saveNoteCompact" : "recap.make.saveNote")} onClick={() => saveRecap(panel, making.id, making.draft!)}>
                  {tr("recap.make.commit")}
                </button>
                <button onClick={() => cancelRecap(panel)}>{tr("recap.discard")}</button>
              </>
            ) : (
              <>
                {making?.error && (
                  <button className="primary" onClick={() => hideRecap(panel, false)}>
                    {tr("recap.chip.open")}
                  </button>
                )}
                <button onClick={() => cancelRecap(panel)}>{tr("common.cancel")}</button>
              </>
            )
          ) : (
            !summed(r) && <SumUp panel={panel} r={r} />
          ))}
        <CardTools panel={panel} r={r} summing={summing} />
      </div>
    </div>
  );
}

/** Terms drawn on a card, at most (one line shows what fits). */
const TERMS_SHOWN = 12;

/** A chat's recaps split by the chat's Wiki: those it was sorted out from, and the rest (another
 *  chat's count as sorted: they are in that chat's Wiki). No Wiki yet: all are the rest. */
export function useRecapSplit(panel: string, ws: Workspace) {
  const recaps = useRecaps(panel, true, ws.recaps?.length ?? 0);
  // Its project: the one it is a chat of (not found by its own recaps: it may have none yet).
  const project = useProjectOf(panel) ?? ws.recaps?.find((r) => !r.deleted)?.project;
  const { view } = useDecisions(project, panel);
  const making = useMaking(panel);
  const wiki = !!view?.items.length;
  const inWiki = (r: Recap) => wiki && (r.chat !== panel || (!!view?.sorted_recaps.includes(r.id) && making?.id !== r.id));
  return { recaps, project, wiki, inWiki };
}

const byEnd = (a: Recap, b: Recap) => b.end - a.end;
const findIn = (r: Recap, q: string) => !q || [r.title, r.summary, r.opening ?? "", r.closing ?? "", ...r.chapters.map((c) => c.title), ...r.glossary.map((t) => t.name)].some((s) => s.toLowerCase().includes(q));

/** Materials' Recap chip: the chat's history in stretches, newest first; those archived (their
 *  decisions in the Wiki) folded away at the end. */
export function RecapPane({ panel, ws, query }: { panel: string; ws: Workspace; query: string }) {
  const recaps = useRecaps(panel, true, ws.recaps?.length ?? 0);
  const q = query.trim().toLowerCase();
  const found = (recaps ?? []).filter((r) => findIn(r, q)).sort(byEnd);
  // This chat's first, then the project's other chats' (only read here: their tools are theirs).
  const mine = found.filter((r) => r.chat === panel);
  const others = found.filter((r) => r.chat !== panel);
  return (
    <div className="recap-pane">
      {!recaps ? (
        <p className="dim td-empty">{tr("common.loading")}</p>
      ) : !found.length ? (
        <p className="dim td-empty">{tr(q ? "recap.noneFound" : "recap.empty")}</p>
      ) : (
        <>
          <div className="recap-section">
            {tr("recap.section.mine")} <span className="dim">{mine.length}</span>
          </div>
          {mine.length ? <RecapSection panel={panel} list={mine} /> : <p className="dim recap-section-none">{tr("recap.section.mineNone")}</p>}
          {others.length > 0 && (
            <>
              <div className="recap-section">
                {tr("recap.section.others")} <span className="dim">{others.length}</span>
                <span className="dim recap-section-ro">{tr("recap.section.readOnly")}</span>
              </div>
              <RecapSection panel={panel} list={others} />
            </>
          )}
        </>
      )}
    </div>
  );
}

/** A section's recaps: those listed, then its archived ones folded under them (in the section
 *  they belong to, not at the pane's end after the other chats'). */
function RecapSection({ panel, list }: { panel: string; list: Recap[] }) {
  const [open, setOpen] = useState(false);
  const archived = list.filter((r) => r.hidden);
  return (
    <>
      {list.filter((r) => !r.hidden).map((r) => <RecapCard key={r.id} panel={panel} r={r} />)}
      {archived.length > 0 && (
        <button className="recap-toggle" aria-expanded={open} onClick={() => setOpen((v) => !v)}>
          <Icon name={open ? "dropdown" : "expand"} size={12} /> {tr("recap.unlisted", { n: archived.length })}
        </button>
      )}
      {open && archived.map((r) => <RecapCard key={r.id} panel={panel} r={r} />)}
    </>
  );
}

/** The project a chat is of (its id). */
export function useProjectOf(panel: string): string | undefined {
  const { state } = useSnapshot();
  return state?.sessions.find((s) => chatsOf(s, state).some((c) => c.panel === panel))?.id;
}

/** Materials' Wiki chip: the chat's project's Wiki (a chat with no recap of its own yet still has
 *  its project's: it was "no Wiki yet" while the chip counted one). */
export function WikiPane({ panel, ws, project: of }: { panel: string; ws: Workspace; project?: string }) {
  const project = of ?? ws.recaps?.find((r) => !r.deleted)?.project;
  if (!project) return <p className="dim td-empty">{tr("wiki.none")}</p>;
  return (
    <div className="recap-pane">
      <WikiCard panel={panel} project={project} />
    </div>
  );
}
