// 產出 drawer on the right of a chat panel: one searchable list of its threads, documents and pages
// → one thread (its quote, talk, reply box), or the document / page opened in its panel.
import { WORKFLOWS } from "./retired";
import { openSwarm } from "./Swarm";
import { FileTree } from "./FileTree";
import { useKept } from "./kept";
import { useDragWidth } from "./Layout";
import { KnowledgePane } from "./KnowledgePane";
import { t as tr } from "./i18n";
import { useEffect, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { createPortal } from "react-dom";
import { getWorkspace, loadOlder, send, useSelect, useSnapshot } from "./client";
import { copyText } from "./clipboard";
import { overlay } from "./browsers";
import { closeThreads, drawerOpen, openThreads, setThreadSearch, setThreadView, toggleZoom, unzoom, useZoomed, type ArtifactFilter, type ThreadsUI } from "./threadsUI";
import { Avatar, colorFor, needsYou, RunCard, renderMarkdown, ToolGroup } from "./WorkspaceView";
import { PollRow, PollView } from "./Polls";
import { ImageThumb, isImagePath } from "./Files";
import { TodoPane } from "./Todos";
import { addToChat, QuoteButton, startRefDrag, type Payload } from "./refs";
import { copyPreview, Preview, savePreview, type PreviewItem } from "./Preview";
import { FloatMenu } from "./SessionTree";
import { Collapse } from "./Collapse";
import { chatsOf, leaves, type Artifact, type Member, type Plan, type Poll, type Msg, type Thread, type ThreadTool, type Workspace } from "./types";
import { Icon } from "./icons";
import { findInRecaps } from "./recaps";
import { goingTo, revealInChat } from "./reveal";

const STATUS: Record<Thread["status"], string> = {
  get replying() { return tr("thread.replying"); },
  get waiting() { return tr("thread.waiting"); },
  get brought() { return tr("thread.brought"); },
};

function time(ts: number) {
  const d = new Date(ts);
  return `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
}

/** Every character of `needle` appears in `hay`, in order. */
function fuzzy(needle: string, hay: string) {
  let i = 0;
  for (const c of hay) if (c === needle[i] && ++i === needle.length) return true;
  return needle.length === 0;
}

/** `#3` → thread number, `@claude` → agent, anything else → fuzzy over kind (整則/片段), quote, talk and agent. */
function matches(t: Thread, query: string, alias: string) {
  return query
    .toLowerCase()
    .split(/\s+/)
    .filter(Boolean)
    .every((tok) => {
      if (/^#\d+$/.test(tok)) return t.num === Number(tok.slice(1));
      if (tok.startsWith("@")) return alias.toLowerCase().includes(tok.slice(1));
      return fuzzy(tok, `${t.whole ? tr("thread.whole") : tr("thread.part")} ${t.quote} ${t.messages.map((m) => m.text).join(" ")} ${alias}`.toLowerCase());
    });
}

/** Scroll the main chat to a message and flash it: false when no chat on screen has it. One the
 *  chat hasn't drawn (it draws only its latest) is drawn first. */
export function showInChat(msg: string, panel?: string, reveal = true): boolean {
  const found = document.querySelector<HTMLElement>(`[data-msg="${msg}"]`);
  if (!found) {
    if (reveal && revealInChat(msg)) {
      // Drawing back to it can take more than a frame (hundreds of messages fetched at once).
      const look = (frames: number) =>
        requestAnimationFrame(() => (frames > 0 && !document.querySelector(`[data-msg="${msg}"]`) ? look(frames - 1) : showInChat(msg, panel, false)));
      look(30);
      return true;
    }
    if (!panel) return false;
    // Kept in the chat but not fetched yet (a long chat comes with its latest only): fetched, then
    // shown; not there either, put away in a recap, which opens there (or says it is gone).
    if (reveal && getWorkspace(panel)?.older) {
      void loadOlder(panel, { around: msg }).then(() => {
        if (getWorkspace(panel)?.messages.some((m) => m.id === msg)) requestAnimationFrame(() => showInChat(msg, panel, true));
        else findInRecaps(panel, msg);
      });
      return true;
    }
    findInRecaps(panel, msg);
    return true;
  }
  // A message alone in its bubble: the bubble rings, not its text edge to edge.
  const bubble = found.classList.contains("bubble-part") ? found.closest<HTMLElement>(".bubble") : null;
  const el = bubble && bubble.querySelectorAll(".bubble-part").length === 1 ? bubble : found;
  goingTo(el);
  el.scrollIntoView({ block: "center", behavior: "smooth" });
  el.classList.remove("flash");
  void el.offsetWidth;
  el.classList.add("flash");
  return true;
}

/** ⤢ in the drawer's head when the chat shares its window with splits: the chat and its drawer
 *  take the whole window (the splits hidden, not closed), or give it back. */
function ZoomButton({ panel }: { panel: string }) {
  const { state } = useSnapshot();
  const zoomed = useZoomed() === panel;
  const split = !!state?.sessions.some((s) => s.windows.some((w) => leaves(w.root).length > 1 && leaves(w.root).includes(panel)));
  if (!split && !zoomed) return null;
  const label = tr(zoomed ? "outputs.unzoom" : "outputs.zoom");
  return (
    <button className="td-x td-zoom" onClick={() => toggleZoom(panel)} aria-label={label} title={label}>
      <Icon name={zoomed ? "zoomOut" : "zoomIn"} />
    </button>
  );
}

/** The project's folder as a tree, in the drawer in place of 素材 (one or the other). */
function FilesView({ panel }: { panel: string }) {
  const { state } = useSnapshot();
  const root = state?.sessions.find((s) => s.windows.some((w) => leaves(w.root).includes(panel)))?.cwd;
  return (
    <>
      <header className="td-head">
        <button className="td-title" onClick={() => closeThreads(panel)} title={tr("files.close")}>
          <b>{tr("files.title")}</b>
        </button>
        <ZoomButton panel={panel} />
      </header>
      <div className="td-body ftree-body">{root ? <FileTree panel={panel} root={root} done={() => {}} /> : null}</div>
    </>
  );
}

/** `away`: off to the right, sliding in or out (see useSlide in WorkspaceView); `onSlid` when it has. */
export function ThreadDrawer({ panel, ws, byId, ui, away, onSlid }: { panel: string; ws: Workspace; byId: Map<string, Member>; ui: ThreadsUI; away?: boolean; onSlid?: (e: React.TransitionEvent) => void }) {
  const threads = ws.threads ?? [];
  const root = useRef<HTMLElement>(null);
  const preview = useActivePreview(panel);
  const back = () => (ui.view.kind === "list" || ui.view.kind === "files" ? closeThreads(panel) : setThreadView(panel, { kind: "list" }));
  const size = useDragWidth({ key: "recursion.drawerWidth", initial: 380, min: 280, max: 760, edge: "left" });
  return (
    <aside
      className={`thread-drawer${size.dragging ? " resizing" : ""}${away ? " away" : ""}`}
      onTransitionEnd={onSlid}
      style={{ "--td-w": `${size.width}px` } as React.CSSProperties}
      ref={root}
      onKeyDown={(e) => {
        if (e.key === "Escape") {
          e.stopPropagation();
          if (ui.view.kind === "list" && preview) setActivePreview(panel, null);
          else back();
        }
      }}
    >
      <div className="td-resize" onPointerDown={size.onPointerDown} onDoubleClick={size.reset} title={tr("outputs.resize")} role="separator" aria-orientation="vertical" />
      {ui.view.kind === "list" && <OutputList panel={panel} ws={ws} byId={byId} ui={ui} />}
      {ui.view.kind === "files" && <FilesView panel={panel} />}
      {ui.view.kind === "new" && <NewThread panel={panel} msg={ui.view.msg} quote={ui.view.quote} who={byId.get(ws.messages.find((m) => m.id === (ui.view as { msg: string }).msg)?.from ?? "")} />}
      {ui.view.kind === "poll" &&
        (() => {
          const id = ui.view.id;
          const p = (ws.polls ?? []).find((x) => x.id === id);
          return p ? <PollView panel={panel} p={p} byId={byId} /> : <div className="td-empty">{tr("poll.notFound")}</div>;
        })()}
      {ui.view.kind === "thread" &&
        (() => {
          const id = ui.view.id;
          const t = threads.find((x) => x.id === id);
          return t ? <ThreadView panel={panel} t={t} byId={byId} /> : <div className="td-empty">{tr("thread.notFound")}</div>;
        })()}
    </aside>
  );
}

const KINDS: { id: ArtifactFilter; label: string }[] = [
  { id: "all", get label() { return tr("outputs.all"); } },
  { id: "thread", get label() { return tr("outputs.threads"); } },
  { id: "doc", get label() { return tr("outputs.docs"); } },
  // Diagrams are among the Docs. A chat's debates have this place; its workflows' runs are under
  // their workflows, in 任務.
  { id: "debate", get label() { return tr("outputs.debates"); } },
  // The chat's todo list took the place of pages the agents opened (nearly always empty).
  { id: "todo", get label() { return tr("todo.title"); } },
  { id: "poll", get label() { return tr("outputs.polls"); } },
  { id: "recap", get label() { return tr("know.tab"); } },
];
/** Within Docs: files (the agents' pages among them) and pictures, or one of the two. */
type DocsOf = "all" | "file" | "image";
/** What a file is, on its row: the agents' pages say so, other files by their extension. */
const fileTag = (path: string) => (path.includes(".") ? path.slice(path.lastIndexOf(".") + 1).toUpperCase() : tr("kind.file"));
const ICON = { thread: "thread", doc: "doc", diagram: "diagram", page: "page", file: "file" } as const;
const KIND_WORD = {
  get doc() { return tr("kind.doc"); },
  get page() { return tr("kind.page"); },
  get diagram() { return tr("kind.diagram"); },
  get file() { return tr("kind.file"); },
};

/** `@claude` → agent, `#n` → threads only, anything else → fuzzy over the title, address and kind. */
function artifactMatches(a: Artifact, query: string, alias: string) {
  return query
    .toLowerCase()
    .split(/\s+/)
    .filter(Boolean)
    .every((tok) => {
      if (/^#\d+$/.test(tok)) return false;
      if (tok.startsWith("@")) return alias.toLowerCase().includes(tok.slice(1));
      return fuzzy(tok, `${KIND_WORD[a.kind]} ${a.title} ${a.target} ${alias}`.toLowerCase());
    });
}

function host(url: string) {
  try {
    return new URL(url).host;
  } catch {
    return url;
  }
}

type Item = { kind: "thread"; at: number; t: Thread } | { kind: Artifact["kind"]; at: number; a: Artifact } | { kind: "poll"; at: number; p: Poll } | { kind: "image" | "attached"; at: number; path: string; msg: string };

/** A row's key in the list, and for picking. */
function itemKey(it: Item) {
  return it.kind === "thread" ? it.t.id : it.kind === "poll" ? it.p.id : "path" in it ? `img:${it.msg}/${it.path}` : it.a.id;
}

/** What a row puts in the message box, quoted; files attached to messages have none. */
function payloadOf(it: Item): Payload | null {
  if (it.kind === "thread") return { ref: { kind: "thread", id: it.t.id, title: it.t.quote } };
  if (it.kind === "poll") return { ref: { kind: "poll", id: it.p.id, title: it.p.question } };
  if (it.kind === "image") return { image: it.path };
  if ("path" in it) return null;
  return { ref: { kind: it.a.kind, id: it.a.id, title: it.a.title || tr("doc.untitled") } };
}

/** The id 從清單移除 takes. A picture or file attached to a message stays in the message. */
function removeId(it: Item) {
  return it.kind === "thread" ? it.t.id : it.kind === "poll" ? it.p.id : "path" in it ? `file:${it.msg}/${it.path}` : it.a.id;
}

/** `#n` → poll number, `@x` → nobody (polls have no author), else fuzzy over 投票, question, options. */
function pollMatches(p: Poll, query: string) {
  return query
    .toLowerCase()
    .split(/\s+/)
    .filter(Boolean)
    .every((tok) => {
      if (/^#\d+$/.test(tok)) return p.num === Number(tok.slice(1));
      if (tok.startsWith("@")) return false;
      return fuzzy(tok, `${tr("outputs.polls")} ${p.question} ${p.options.join(" ")}`.toLowerCase());
    });
}

/** The drawer's list: threads, documents and pages of this chat, newest first. */
function OutputList({ panel, ws, byId, ui }: { panel: string; ws: Workspace; byId: Map<string, Member>; ui: ThreadsUI }) {
  const activePreview = useActivePreview(panel);
  const [lastPreview, setLastPreview] = useState(activePreview);
  const selectedPreview = activePreview ?? lastPreview;
  useLayoutEffect(() => {
    if (activePreview !== null) setLastPreview(activePreview);
  }, [activePreview]);
  const list = useRef<HTMLDivElement>(null);
  const previousScroll = useRef(0);
  // Things taken off the list stay in the chat, just not here.
  const threads = useMemo(() => (ws.threads ?? []).filter((t) => !t.removed), [ws.threads]);
  const artifacts = useMemo(() => (ws.artifacts ?? []).filter((a) => !a.removed && a.kind !== "page"), [ws.artifacts]);
  const polls = useMemo(() => (ws.polls ?? []).filter((p) => !p.removed), [ws.polls]);
  // Pictures and other files the human attached to messages in this chat.
  const gone = useMemo(() => new Set(ws.files_removed ?? []), [ws.files_removed]);
  const attachedOf = (image: boolean) => ws.messages.flatMap((m) => (m.from === "you" ? (m.files ?? []).filter((f) => isImagePath(f) === image && !gone.has(`${m.id}/${f}`)).map((path) => ({ path, msg: m.id, at: m.ts })) : []));
  const images = useMemo(() => attachedOf(true), [ws.messages, gone]);
  const attached = useMemo(() => attachedOf(false), [ws.messages, gone]);
  const anchor = ui.msg ? ws.messages.find((m) => m.id === ui.msg) : undefined;
  // A message's 💬 badge asks for its threads only. Pictures are among the Docs now.
  const filter = anchor ? "thread" : ui.filter === "image" ? "doc" : ui.filter === "debate" && !WORKFLOWS ? "all" : ui.filter;
  const [docsOf, setDocsOf] = useKept<DocsOf>(`docs.of.${panel}`, "all");
  // In the Docs tab, whether this kind is shown (its chip, or all of them).
  const inDocs = (k: string) => filter === "doc" && (k === "image" ? docsOf !== "file" : (k === "doc" || k === "diagram" || k === "file") && docsOf !== "image");
  const docs = artifacts.filter((a) => a.kind === "doc" || a.kind === "diagram");
  // Its debates: those going first (the ones waiting for the human before them), then the newest.
  const debates = useMemo(() => {
    const rank = (l: Plan) => (needsYou(l) ? 0 : l.auto ? 1 : 2);
    return (ws.todo_lists ?? []).filter((l) => l.from?.debate).sort((a, b) => rank(a) - rank(b) || b.created - a.created);
  }, [ws.todo_lists]);
  const needing = debates.filter(needsYou).length;
  // Its workflows' runs waiting for the human: said on 任務, where they are.
  const runsNeeding = (ws.todo_lists ?? []).filter((l) => l.from && !l.from.debate && needsYou(l)).length;
  const aliases = useMemo(() => Object.fromEntries([...byId.values()].map((m) => [m.alias.toLowerCase(), colorFor(m.id)])), [byId]);
  const files = artifacts.filter((a) => a.kind === "file");
  const nFiles = files.length + attached.length;
  // Each task's workers' artifacts, by the task they were on; the rest are the agent chat's own.
  const byTask = useMemo(() => {
    const tasks = (ws.todo_lists ?? []).flatMap((l) => l.items.map((task) => ({ l, task, by: new Set([task.worker, task.done_by, ...(task.log ?? []).filter((e) => e.what === "claim").map((e) => e.by)].filter(Boolean)) })));
    if (!tasks.some((x) => x.task.ver)) return [];
    const groups: { key: string; title: string; list?: string; task?: string; items: typeof artifacts }[] = [];
    for (const a of artifacts) {
      const t = tasks.find((x) => x.task.ver && x.by.has(a.by));
      const key = t ? t.task.id : "_agent";
      let g = groups.find((x) => x.key === key);
      if (!g) groups.push((g = { key, title: t ? t.task.text : tr("pm.matAgent"), list: t?.l.id, task: t?.task.id, items: [] }));
      g.items.push(a);
    }
    return groups;
  }, [ws.todo_lists, artifacts]);
  const count = (k: ArtifactFilter) =>
    k === "all"
      ? threads.length + artifacts.length + polls.length + images.length + attached.length
      : k === "thread"
        ? threads.length
        : k === "poll"
          ? polls.length
          : k === "image"
            ? images.length
            : k === "todo"
              ? (ws.todo_lists ?? []).length
              : k === "debate"
                ? debates.length
              : k === "recap"
                ? (ws.recaps ?? []).length
              : k === "task"
                ? byTask.reduce((n, g) => n + g.items.length, 0)
              : k === "doc"
                ? docs.length + nFiles + images.length
                : artifacts.filter((a) => a.kind === k).length;
  const shown = useMemo(() => {
    const items: Item[] = [];
    if (filter === "all" || filter === "thread")
      for (const t of threads) if ((!ui.msg || t.msg === ui.msg) && matches(t, ui.query, byId.get(t.agent)?.alias ?? "")) items.push({ kind: "thread", at: t.updated, t });
    if (!anchor)
      for (const a of artifacts)
        if ((filter === "all" || inDocs(a.kind)) && artifactMatches(a, ui.query, byId.get(a.by)?.alias ?? "")) items.push({ kind: a.kind, at: a.updated, a });
    if (!anchor && (filter === "all" || filter === "poll"))
      for (const p of polls) if (pollMatches(p, ui.query)) items.push({ kind: "poll", at: p.closed ?? p.created, p });
    if (!anchor && (filter === "all" || inDocs("image")))
      for (const im of images) if (imageMatches(im.path, ui.query)) items.push({ kind: "image", ...im });
    if (!anchor && (filter === "all" || inDocs("file")))
      for (const f of attached) if (imageMatches(f.path, ui.query)) items.push({ kind: "attached", ...f });
    return items.sort((x, y) => y.at - x.at);
  }, [threads, artifacts, polls, images, attached, filter, docsOf, anchor, ui.msg, ui.query, byId]);
  // Picking several at once (like a photo library): 選取, or ⌘/Ctrl-click a row; Shift-click picks a run.
  const [picking, setPicking] = useState(false);
  const [picked, setPicked] = useState<Set<string>>(() => new Set());
  const lastPicked = useRef<string | null>(null);
  const keys = shown.map(itemKey);
  const endPicking = () => {
    setPicking(false);
    setPicked(new Set());
    lastPicked.current = null;
  };
  useEffect(endPicking, [filter, docsOf, anchor?.id]);
  // Only what is still on the list stays picked (a search narrowed it, something was taken off).
  const pickedShown = keys.filter((k) => picked.has(k));
  const allPicked = keys.length > 0 && pickedShown.length === keys.length;
  const pick = (k: string, run: boolean) => {
    setPicking(true);
    setPicked((was) => {
      const next = new Set(was);
      const from = run && lastPicked.current ? keys.indexOf(lastPicked.current) : -1;
      if (from >= 0) for (const x of keys.slice(Math.min(from, keys.indexOf(k)), Math.max(from, keys.indexOf(k)) + 1)) next.add(x);
      else if (next.has(k)) next.delete(k);
      else next.add(k);
      return next;
    });
    lastPicked.current = k;
  };
  useEffect(() => {
    if (!picking) return;
    const esc = (e: KeyboardEvent) => e.key === "Escape" && endPicking();
    window.addEventListener("keydown", esc);
    return () => window.removeEventListener("keydown", esc);
  }, [picking]);
  const pickedItems = shown.filter((it) => picked.has(itemKey(it)));
  const quotable = pickedItems.flatMap((it) => (payloadOf(it) ? [payloadOf(it)!] : []));
  const removable = pickedItems.flatMap((it) => (removeId(it) ? [removeId(it)!] : []));
  // In picking, a row is a checkbox: its own buttons and dragging wait; outside it, ⌘/Ctrl or Shift starts picking.
  const rowPick = (k: string) => ({
    onPointerDownCapture: (e: React.PointerEvent) => {
      if (picking || e.metaKey || e.ctrlKey || e.shiftKey) e.stopPropagation();
    },
    onClickCapture: (e: React.MouseEvent) => {
      if (!picking && !e.metaKey && !e.ctrlKey && !(e.shiftKey && lastPicked.current)) return;
      e.preventDefault();
      e.stopPropagation();
      pick(k, e.shiftKey);
    },
  });
  const pinned = activePreview !== null && shown.some((item) =>
    "a" in item ? item.a.id === activePreview : "path" in item && `img:${item.msg}/${item.path}` === activePreview,
  );
  // A document open in the list: the tabs, the search, the chips still work, and close it first.
  const unpin = () => pinned && setActivePreview(panel, null);
  // 選取: in the search box, or in Docs at the end of its kind chips (after 圖片).
  const pickStart = !picking && shown.length > 0 && (
    <button className="td-pick-start" onClick={() => (unpin(), setPicking(true))} title={tr("outputs.pickHint")}>
      {tr("outputs.pick")}
    </button>
  );
  useLayoutEffect(() => {
    const el = list.current;
    if (!el) return;
    el.scrollTop = pinned ? 0 : previousScroll.current;
  }, [pinned]);
  useLayoutEffect(() => {
    const el = list.current;
    const origin = previewOrigins.get(panel);
    previewOrigins.delete(panel);
    if (!el || !origin || matchMedia("(prefers-reduced-motion: reduce)").matches) return;
    const row = findPreviewRow(el, origin.id);
    if (!row?.getClientRects().length) return;
    const delta = origin.top - row.getBoundingClientRect().top;
    if (Math.abs(delta) < 1) return;
    if (!pinned) el.classList.add("preview-returning");
    row.dataset.previewMoving = "";
    const motion = row.animate(
      [{ transform: `translateY(${delta}px)` }, { transform: "translateY(0)" }],
      { duration: 220, easing: "cubic-bezier(.2, .8, .2, 1)" },
    );
    const finish = () => {
      el.classList.remove("preview-returning");
      delete row.dataset.previewMoving;
    };
    motion.onfinish = finish;
    return () => {
      motion.cancel();
      finish();
    };
  }, [activePreview, panel, pinned]);
  const empty = {
    all: tr("outputs.emptyAll"),
    thread: tr("outputs.emptyThreads"),
    doc: docsOf === "image" ? tr("outputs.emptyImages") : tr("outputs.emptyFiles"),
    debate: tr("debate.empty"),
    todo: tr("todo.empty"),
    poll: tr("outputs.emptyPolls"),
    image: tr("outputs.emptyImages"),
    recap: tr("recap.empty"),
    task: tr("pm.matNone"),
  }[filter];
  return (
    <>
      <header className="td-head">
        {/* Its title closes it (the drawer has no ✕ of its own). */}
        <button className="td-title" onClick={() => (setActivePreview(panel, null), closeThreads(panel))} title={tr("outputs.close")}>
          <b>{tr("outputs.title")}</b>
          <span className="dim">{count("all")}</span>
        </button>
        <ZoomButton panel={panel} />
      </header>
      {!anchor && (
        <Tabs filter={filter} count={count} badge={(k) => (k === "debate" ? needing : k === "todo" ? runsNeeding : 0)} pick={(id) => (unpin(), setThreadSearch(panel, { filter: id }))} />
      )}
      {filter === "task" ? (
        <div className="td-list">
          {byTask.map((g) => (
            <div key={g.key}>
              {g.list && g.task ? (
                <button className="pmx-mg" onClick={() => openSwarm(panel, g.list!, g.task!)} title={tr("pm.toChannel")}>{g.title}<Icon name="expand" size={12} /></button>
              ) : (
                <div className="pmx-mg">{g.title}</div>
              )}
              {g.items.map((a) => <ArtifactRow key={a.id} panel={panel} a={a} who={byId.get(a.by)} selected={selectedPreview === a.id} />)}
            </div>
          ))}
          {!byTask.length && <div className="td-empty">{tr("pm.matNone")}</div>}
        </div>
      ) : filter === "recap" ? (
        <>
          <div className="td-search">
            <input autoFocus value={ui.query} onChange={(e) => setThreadSearch(panel, { query: e.target.value })} placeholder={tr("know.searchHere")} spellCheck={false} />
          </div>
          <KnowledgePane panel={panel} ws={ws} query={ui.query} byId={byId} />
        </>
      ) : filter === "debate" ? (
        <RunList panel={panel} runs={debates} byId={byId} aliases={aliases} focus={ui.run} />
      ) : filter === "todo" ? (
        <>
          <div className="td-search">
            <input autoFocus value={ui.query} onChange={(e) => setThreadSearch(panel, { query: e.target.value })} placeholder={tr("todo.search")} spellCheck={false} />
          </div>
          <TodoPane panel={panel} query={ui.query} run={ui.run?.workflow ? ui.run : undefined} />
        </>
      ) : (
      <>
      <div className="td-search">
        {anchor && (
          <span className="td-chip" title={tr("outputs.anchorHint")}>
            {tr("outputs.anchor", { time: time(anchor.ts), alias: byId.get(anchor.from)?.alias ?? "?" })}
            <button onClick={() => setThreadSearch(panel, { msg: null })} aria-label={tr("outputs.clearFilter")}>
              <Icon name="close" />
            </button>
          </span>
        )}
        <input
          autoFocus
          value={ui.query}
          onChange={(e) => (unpin(), setThreadSearch(panel, { query: e.target.value }))}
          placeholder={anchor ? tr("outputs.searchThese") : tr("outputs.search")}
          spellCheck={false}
        />
        {filter !== "doc" && pickStart}
      </div>
      {picking && (
        <div className="td-pickbar">
          <b>{tr("outputs.picked", { n: pickedShown.length })}</b>
          <button onClick={() => setPicked(allPicked ? new Set() : new Set(keys))}>{tr(allPicked ? "outputs.pickNone" : "outputs.pickAll")}</button>
          <button className="td-pick-done" onClick={endPicking}>
            {tr("outputs.pickDone")}
          </button>
        </div>
      )}
      {/* Docs holds the documents and the pictures: a chip each, with how many. */}
      {filter === "doc" && (
        <div className="td-chips" role="radiogroup" aria-label={tr("outputs.docs")}>
          {(
            [
              ["all", tr("outputs.all"), docs.length + nFiles + images.length],
              ["file", tr("outputs.chipFiles"), docs.length + nFiles],
              ["image", tr("outputs.images"), images.length],
            ] as [DocsOf, string, number][]
          ).map(([id, label, n]) => (
            <button key={id} type="button" role="radio" aria-checked={docsOf === id} className={docsOf === id ? "on" : ""} onClick={() => (unpin(), setDocsOf(id))}>
              {label}
              <span className="dim">{n}</span>
            </button>
          ))}
          {pickStart}
        </div>
      )}
      <div ref={list} data-materials-panel={panel} className={`td-list${pinned ? " previewing" : ""}${picking ? " picking" : ""}`} onScroll={(e) => {
        if (!pinned) previousScroll.current = e.currentTarget.scrollTop;
      }}>
        {shown.map((it) => (
          <div key={itemKey(it)} className={`td-pickable${picked.has(itemKey(it)) ? " picked" : ""}`} {...rowPick(itemKey(it))}>
          {picking && <span className="td-check" aria-hidden />}
          {it.kind === "thread" ? (
            <ThreadRow key={it.t.id} panel={panel} t={it.t} byId={byId} />
          ) : it.kind === "poll" ? (
            <PollRow key={it.p.id} panel={panel} p={it.p} />
          ) : "path" in it ? (
            <ImageRow key={`${it.msg}/${it.path}`} panel={panel} path={it.path} msg={it.msg} at={it.at} file={it.kind === "attached"} selected={selectedPreview === `img:${it.msg}/${it.path}`} />
          ) : (
            <ArtifactRow key={it.a.id} panel={panel} a={it.a} who={byId.get(it.a.by)} selected={selectedPreview === it.a.id} />
          )}
          </div>
        ))}
        {shown.length === 0 && <div className="td-empty">{count("all") > 0 && ui.query ? tr("outputs.noMatch") : empty}</div>}
      </div>
      {picking && (
        <div className="td-pickacts">
          <button disabled={!quotable.length} onClick={() => (quotable.forEach((p) => addToChat(panel, p)), endPicking())}>
            <Icon name="quote" size={13} /> {tr("outputs.pickQuote", { n: quotable.length })}
          </button>
          <button
            disabled={!removable.length}
            onClick={() => (removable.forEach((id) => send({ t: "output_remove", panel, id })), endPicking())}
          >
            {tr("outputs.pickRemove", { n: removable.length })}
          </button>
        </div>
      )}
      </>
      )}
      {anchor && (
        <button className="td-new" onClick={() => setThreadView(panel, { kind: "new", msg: anchor.id, quote: "" })}>
          {tr("thread.newForReply")}
        </button>
      )}
    </>
  );
}

function ThreadRow({ panel, t, byId }: { panel: string; t: Thread; byId: Map<string, Member> }) {
  const who = byId.get(t.agent);
  // What the human asked about the quote: says what the thread is about better than the quote alone.
  const ask = t.messages.find((m) => m.from === "you")?.text.replace(/\s+/g, " ").trim();
  const ref: Payload = { ref: { kind: "thread", id: t.id, title: t.quote } };
  // Opens under its row, as a doc does: its messages and a box to answer in.
  const pv = usePreviewOpen(panel, t.id);
  // Down to the bottom of the list it is in, its reply box at the bottom (as the thread opened on
  // its own is): a fixed height left the rest of the list empty under it. Not shorter than 320px.
  const inline = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const el = inline.current;
    if (!pv.open || !el) return;
    let list: HTMLElement | null = el.parentElement;
    while (list && !/(auto|scroll)/.test(getComputedStyle(list).overflowY)) list = list.parentElement;
    if (!list) return;
    const fit = () => {
      const room = list.getBoundingClientRect().bottom - el.getBoundingClientRect().top - 8;
      el.style.height = `${Math.max(320, Math.round(room))}px`;
    };
    fit();
    const ro = new ResizeObserver(fit);
    ro.observe(list);
    return () => ro.disconnect();
  }, [pv.open]);
  return (
    <div className={`td-item${pv.open ? " open" : ""}`} data-preview-id={t.id}>
    <div className={`td-row st-${t.status}`} onPointerDown={(e) => startRefDrag(e, panel, ref, `#${t.num}「${t.quote.slice(0, 30)}」`)}>
      <button className="td-open" onClick={pv.toggle} aria-expanded={pv.open}>
        <span className="td-num">
          <span className="td-icon"><Icon name={ICON.thread} size={14} /></span>#{t.num}
        </span>
        <span className="td-main">
          <span className="td-quote">
            <Kind whole={!!t.whole} />「{t.quote.replace(/\s+/g, " ")}」
          </span>
          {ask && (
            <span className="td-ask" title={ask}>
              <b>{tr("thread.youAsked")}</b>
              {ask}
            </span>
          )}
          <span className="td-meta">
            @{who?.alias ?? tr("agent.gone")} · {tr("thread.messages", { n: t.messages.filter((m) => m.from !== "system").length })} · <i className="td-dot" />
            {STATUS[t.status]}
          </span>
        </span>
      </button>
      <button className="td-goto" onClick={() => showInChat(t.msg, panel)} title={tr("thread.findOriginal")} aria-label={tr("thread.originalOf", { num: t.num })}>
        <Icon name="find" />
      </button>
      <QuoteButton panel={panel} p={ref} />
      <RemoveButton panel={panel} id={t.id} name={tr("thread.name", { num: t.num })} />
    </div>
    <Collapse open={pv.open}>
      <div className="td-thread-inline" ref={inline}>
        <ThreadView panel={panel} t={t} byId={byId} inline />
      </div>
    </Collapse>
    </div>
  );
}

/** Takes an item off the 產出 list; the chat keeps showing it. */
export function RemoveButton({ panel, id, name }: { panel: string; id: string; name: string }) {
  return (
    <button className="td-goto td-remove" onClick={() => send({ t: "output_remove", panel, id })} title={tr("outputs.remove")} aria-label={tr("outputs.removeNamed", { name })}>
      <Icon name="close" />
    </button>
  );
}

/** Materials › 辯論: the chat's debates, each its card; asked for from the chat's line about one,
 *  scrolled to it (its task open). */
function RunList({ panel, runs, byId, aliases, focus }: { panel: string; runs: Plan[]; byId: Map<string, Member>; aliases: Record<string, string>; focus?: ThreadsUI["run"] }) {
  useEffect(() => {
    if (!focus) return;
    // After the card unfolds to that task.
    const t = setTimeout(() => {
      const card = document.getElementById(`run-${focus.plan}`);
      const step = focus.task ? card?.querySelector(".debate-step.open") : null;
      (step ?? card)?.scrollIntoView({ block: step ? "center" : "start", behavior: "smooth" });
    }, 60);
    return () => clearTimeout(t);
  }, [focus?.at]);
  if (!runs.length) return <div className="td-empty">{tr("debate.empty")}</div>;
  return (
    <div className="td-debates">
      {runs.map((l) => (
        <RunCard key={l.id} panel={panel} plan={l} byId={byId} aliases={aliases} focus={focus?.plan === l.id ? focus : undefined} />
      ))}
    </div>
  );
}

/** The kind tabs. Those that don't fit the drawer's width go in a ⋯ menu at the end. */
function Tabs({ filter, count, badge, pick }: { filter: ArtifactFilter; count: (k: ArtifactFilter) => number; badge?: (k: ArtifactFilter) => number; pick: (k: ArtifactFilter) => void }) {
  const row = useRef<HTMLDivElement>(null);
  const [hidden, setHidden] = useState<ArtifactFilter[]>([]);
  const [open, setOpen] = useState(false);
  useEffect(() => {
    const el = row.current;
    if (!el) return;
    const measure = () => {
      const room = el.clientWidth - 44; // the ⋯ button
      const tabs = [...el.querySelectorAll<HTMLButtonElement>("[data-tab]")];
      const all = tabs.every((b) => b.offsetLeft + b.offsetWidth <= el.clientWidth);
      const out = all ? [] : tabs.filter((b) => b.offsetLeft + b.offsetWidth > room).map((b) => b.dataset.tab as ArtifactFilter);
      setHidden((h) => (h.join() === out.join() ? h : out));
    };
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
  useEffect(() => {
    if (!open) return;
    const close = () => setOpen(false);
    window.addEventListener("pointerdown", close);
    return () => window.removeEventListener("pointerdown", close);
  }, [open]);
  const label = (k: (typeof KINDS)[number]) => (
    <>
      {k.label}
      {/* Waiting for the human: how many, marked; else how many there are. */}
      {badge?.(k.id) ? <span className="td-badge" title={tr("run.needCount", { n: badge(k.id) })}>{badge(k.id)}</span> : k.id !== "all" && count(k.id) > 0 && <span className="dim"> {count(k.id)}</span>}
    </>
  );
  const picked = hidden.includes(filter) ? KINDS.find((k) => k.id === filter) : undefined;
  return (
    <div className="td-tabs-wrap">
      <div className="td-tabs" role="tablist" ref={row}>
        {KINDS.filter((k) => (WORKFLOWS || k.id !== "debate") && (k.id !== "task" || count("task") > 0)).map((k) => (
          <button key={k.id} data-tab={k.id} role="tab" aria-selected={filter === k.id} className={filter === k.id ? "on" : ""} style={hidden.includes(k.id) ? { visibility: "hidden" } : undefined} tabIndex={hidden.includes(k.id) ? -1 : 0} onClick={() => pick(k.id)}>
            {label(k)}
          </button>
        ))}
      </div>
      {hidden.length > 0 && (
        <div className="td-more" onPointerDown={(e) => e.stopPropagation()}>
          <button className={picked ? "on" : ""} onClick={() => setOpen((o) => !o)} title={tr("outputs.moreTabs")} aria-label={tr("outputs.moreTabs")} aria-expanded={open}>
            {picked ? picked.label : <Icon name="more" size={14} />} <Icon name="dropdown" size={12} />
          </button>
          {open && (
            <div className="td-more-menu" role="menu">
              {KINDS.filter((k) => hidden.includes(k.id)).map((k) => (
                <button key={k.id} role="menuitem" className={filter === k.id ? "on" : ""} onClick={() => (pick(k.id), setOpen(false))}>
                  {label(k)}
                </button>
              ))}
            </div>
          )}
        </div>
      )}
    </div>
  );
}

/** Fuzzy over 圖片 and the file name. */
function imageMatches(path: string, query: string) {
  const hay = `${tr("outputs.images")} ${path.split("/").pop()}`.toLowerCase();
  return query
    .toLowerCase()
    .split(/\s+/)
    .filter(Boolean)
    .every((tok) => !tok.startsWith("@") && !/^#\d+$/.test(tok) && fuzzy(tok, hay));
}

/** A picture (or, `file`, another file) the human attached to a message. */
function ImageRow({ panel, path, msg, at, file, selected }: { panel: string; path: string; msg: string; at: number; file?: boolean; selected: boolean }) {
  const name = path.split("/").pop() ?? path;
  const id = `img:${msg}/${path}`;
  const pv = usePreviewOpen(panel, id);
  const [menu, setMenu] = useState<HTMLElement | null>(null);
  const item: PreviewItem = { kind: "file", path, title: name };
  return (
    <div className={`td-item${pv.open ? " open" : ""}`} data-preview-id={id} data-preview-selected={selected || undefined}>
    <div className="td-row" onPointerDown={(e) => !file && startRefDrag(e, panel, { image: path }, name)} onContextMenu={(e) => (e.preventDefault(), setMenu(e.currentTarget))}>
      <button className="td-open td-image" onClick={pv.toggle} aria-expanded={pv.open} title={tr("preview.toggle")}>
        {file ? (
          <span className="td-num">
            <span className="td-icon"><Icon name="file" size={14} /></span>
          </span>
        ) : (
          <ImageThumb panel={panel} path={path} size={30} />
        )}
        <span className="td-main">
          <span className="td-quote">{path.split("/").pop()}</span>
          <span className="td-meta">
            <span className="td-tag">{file ? fileTag(path) : tr("outputs.image")}</span>
            {tr("common.you")} · {time(at)}
          </span>
        </span>
      </button>
      {!file && <QuoteButton panel={panel} p={{ image: path }} />}
      <button className="td-goto" onClick={() => showInChat(msg, panel)} title={tr("outputs.findMessage")} aria-label={tr("outputs.findMessage")}>
        <Icon name="open" />
      </button>
      <RemoveButton panel={panel} id={`file:${msg}/${path}`} name={name} />
      {menu && (
        <RowMenu
          at={menu}
          onClose={() => setMenu(null)}
          open={pv.open}
          toggle={pv.toggle}
          beside={() => (send({ t: "file_open", panel, path }), unzoom())}
          window={() => send({ t: "file_open_window", panel, path })}
          copy={() => void copyPreview(panel, "", item)}
          save={() => void savePreview(panel, "", item)}
          quote={file ? undefined : () => addToChat(panel, { image: path })}
          remove={() => send({ t: "output_remove", panel, id: `file:${msg}/${path}` })}
        />
      )}
    </div>
    <Collapse open={pv.open}>
      <Preview panel={panel} session="" item={item} onClose={pv.toggle} />
    </Collapse>
    </div>
  );
}

function ArtifactRow({ panel, a, who, selected }: { panel: string; a: Artifact; who?: Member; selected: boolean }) {
  const title = a.title || (a.kind === "page" ? host(a.target) : tr("doc.untitled"));
  const ref: Payload = { ref: { kind: a.kind, id: a.id, title } };
  const session = useSessionOf(panel);
  // A doc, a diagram or a file shows under its row; a page is the agent's browser, opened there.
  const item: PreviewItem | null = a.kind === "file" ? { kind: "file", path: a.target, title } : a.kind === "doc" || a.kind === "diagram" ? { kind: a.kind, doc: a.target, title } : null;
  const pv = usePreviewOpen(panel, a.id);
  const [menu, setMenu] = useState<HTMLElement | null>(null);
  // The drawer hides the chat's splits, where it opens: show them again, and keep the list.
  const beside = () => (send({ t: "artifact_open", panel, artifact: a.id }), unzoom());
  const inWindow = item && (() => send(item.kind === "file" ? { t: "file_open_window", panel, path: item.path } : { t: "doc_open_window", panel, doc: item.doc }));
  return (
    <div className={`td-item${pv.open && item ? " open" : ""}`} data-preview-id={a.id} data-preview-selected={selected || undefined} data-artifact={a.id} data-target={a.target}>
    <div className="td-row" onPointerDown={(e) => startRefDrag(e, panel, ref, title)} onContextMenu={(e) => (e.preventDefault(), setMenu(e.currentTarget))}>
      <button
        className="td-open"
        onClick={item ? pv.toggle : beside}
        aria-expanded={item ? pv.open : undefined}
        title={a.kind === "page" ? tr("outputs.openPage", { alias: who?.alias ?? "agent", url: a.target }) : tr("preview.toggle")}
      >
        <span className="td-num">
          <span className="td-icon"><Icon name={ICON[a.kind]} size={14} /></span>
        </span>
        <span className="td-main">
          <span className="td-quote">{title}</span>
          <span className="td-meta">
            {a.kind !== "page" && <span className="td-tag">{a.kind === "doc" ? tr("outputs.tagPage") : a.kind === "file" ? fileTag(a.target) : KIND_WORD[a.kind]}</span>}
            @{who?.alias ?? tr("agent.gone")} · {a.kind === "page" ? `${host(a.target)} · ` : ""}
            {time(a.updated)}
          </span>
        </span>
      </button>
      {inWindow && (
        <button className="td-goto" onClick={inWindow} title={tr("menu.openWindow")} aria-label={tr("menu.openWindow")}>
          <Icon name="open" />
        </button>
      )}
      <QuoteButton panel={panel} p={ref} />
      <RemoveButton panel={panel} id={a.id} name={title} />
      {menu && (
        <RowMenu
          at={menu}
          onClose={() => setMenu(null)}
          open={item ? pv.open : undefined}
          toggle={pv.toggle}
          beside={beside}
          window={inWindow ?? undefined}
          copy={item ? () => void copyPreview(panel, session, item) : undefined}
          save={item ? () => void savePreview(panel, session, item) : undefined}
          quote={() => addToChat(panel, ref)}
          remove={() => send({ t: "output_remove", panel, id: a.id })}
        />
      )}
    </div>
    {/* Opened and shut with the sidebar's slide (Collapse), at its pace. */}
    {item && (
      <Collapse open={pv.open}>
        <Preview panel={panel} session={session} item={item} onClose={pv.toggle} />
      </Collapse>
    )}
    </div>
  );
}

/** The pinned preview for each chat survives layout changes. */
const previews = new Map<string, string>();
const previewOrigins = new Map<string, { id: string; top: number }>();
const previewSubs = new Set<() => void>();
const subscribePreview = (listener: () => void) => {
  previewSubs.add(listener);
  return () => { previewSubs.delete(listener); };
};

function useActivePreview(panel: string) {
  return useSyncExternalStore(subscribePreview, () => previews.get(panel) ?? null);
}

function findPreviewRow(list: HTMLElement, id: string) {
  return list.querySelector<HTMLElement>(`[data-preview-id="${CSS.escape(id)}"]`);
}

function setActivePreview(panel: string, id: string | null) {
  const previous = previews.get(panel) ?? null;
  if (previous === id) return;
  previewOrigins.delete(panel);
  const moving = id ?? previous;
  const list = document.querySelector<HTMLElement>(`[data-materials-panel="${CSS.escape(panel)}"]`);
  const row = list && moving !== null ? findPreviewRow(list, moving) : null;
  if (row?.getClientRects().length && moving !== null) {
    previewOrigins.set(panel, { id: moving, top: row.getBoundingClientRect().top });
  }
  if (id === null) previews.delete(panel);
  else previews.set(panel, id);
  previewSubs.forEach((listener) => listener());
}

/** Open a preview under its Materials row from a document card, a message reference, or a
 *  picture in a message (`preview`: its row's id, `img:<message>/<path>`). */
export function previewInDrawer(panel: string, ref: { doc: string } | { artifact: string } | { preview: string }) {
  const row = "doc" in ref ? `[data-target="${CSS.escape(ref.doc)}"]` : "artifact" in ref ? `[data-artifact="${CSS.escape(ref.artifact)}"]` : `[data-preview-id="${CSS.escape(ref.preview)}"]`;
  const find = () => document.querySelector<HTMLElement>(`[data-panel="${CSS.escape(panel)}"] .thread-drawer .td-item${row}`);
  const open = (el: HTMLElement) => (el.classList.remove("finding"), el.querySelector<HTMLElement>(".td-open")?.click());
  // Not opened at once: the list scrolls to its row first, so it is seen where it is among the
  // others, and opens once the scrolling has stopped (and the row has been in sight a moment).
  const show = (el: HTMLElement) => {
    if (el.classList.contains("open")) return;
    const list = el.closest<HTMLElement>(".td-list");
    // Another one open: its rows are hidden, so that one is closed first.
    if (!el.getClientRects().length && previews.has(panel)) {
      setActivePreview(panel, null);
      return requestAnimationFrame(() => (el.isConnected ? show(el) : undefined));
    }
    if (!list || matchMedia("(prefers-reduced-motion: reduce)").matches) return open(el);
    el.scrollIntoView({ block: "nearest", behavior: "smooth" });
    el.classList.add("finding");
    const t0 = performance.now();
    let last = -1;
    let still = 0;
    const settle = () => {
      if (!el.isConnected) return;
      still = list.scrollTop === last ? still + 1 : 0;
      last = list.scrollTop;
      const waited = performance.now() - t0;
      if ((still >= 4 && waited > 350) || waited > 1500) return open(el);
      requestAnimationFrame(settle);
    };
    requestAnimationFrame(settle);
  };
  // Not listed (another tab, a search, a thread shown): the whole list again. Just opened, the
  // drawer draws its rows in a moment: looked for a few frames more.
  const el = drawerOpen(panel) ? find() : null;
  if (el) return show(el);
  openThreads(panel, { view: { kind: "list" }, query: "", msg: null, filter: "all" });
  let tries = 30;
  const look = () => {
    const again = find();
    if (again) return show(again);
    if (--tries > 0) requestAnimationFrame(look);
  };
  requestAnimationFrame(look);
}
function usePreviewOpen(panel: string, id: string) {
  const open = useActivePreview(panel) === id;
  return { open, toggle: () => setActivePreview(panel, open ? null : id) };
}

/** The session a chat is in, for its docs. */
function useSessionOf(panel: string) {
  // Only the id: a row doesn't redraw with every change elsewhere in the app (an agent typing).
  return useSelect(({ state }) => (state && state.sessions.find((s) => chatsOf(s, state).some((c) => c.panel === panel))?.id) ?? "");
}

/** A row's right-click menu: what its buttons do, and more. Absent ones aren't there. */
function RowMenu(p: { at: HTMLElement; onClose: () => void; open?: boolean; toggle: () => void; beside: () => void; window?: () => void; copy?: () => void; save?: () => void; quote?: () => void; remove?: () => void }) {
  const go = (f: () => void) => () => (p.onClose(), f());
  return (
    <FloatMenu anchor={p.at} onClose={p.onClose} className="td-row-menu">
      {p.open !== undefined && (
        <button onClick={go(p.toggle)}>
          <Icon name="preview" size={14} /> {tr(p.open ? "preview.hide" : "preview.show")}
        </button>
      )}
      <button onClick={go(p.beside)}>
        <Icon name="doc" size={14} /> {tr("menu.openBeside")}
      </button>
      {p.window && (
        <button onClick={go(p.window)}>
          <Icon name="open" size={14} /> {tr("menu.openWindow")}
        </button>
      )}
      {(p.copy || p.save) && <hr />}
      {p.copy && (
        <button onClick={go(p.copy)}>
          <Icon name="copy" size={14} /> {tr("preview.copyContent")}
        </button>
      )}
      {p.save && (
        <button onClick={go(p.save)}>
          <Icon name="download" size={14} /> {tr("preview.save")}…
        </button>
      )}
      {(p.quote || p.remove) && <hr />}
      {p.quote && (
        <button onClick={go(p.quote)}>
          <Icon name="quote" size={14} /> {tr("ref.add")}
        </button>
      )}
      {p.remove && (
        <button className="danger" onClick={go(p.remove)}>
          <Icon name="close" size={14} /> {tr("outputs.remove")}
        </button>
      )}
    </FloatMenu>
  );
}

/** Whether a thread is about the whole reply or a selected part of it. */
function Kind({ whole }: { whole: boolean }) {
  return (
    <span className={`td-kind ${whole ? "whole" : "part"}`} title={whole ? tr("thread.wholeHint") : tr("thread.partHint")}>
      {whole ? tr("thread.whole") : tr("thread.part")}
    </span>
  );
}

function Quote({ panel, text, msg, whole }: { panel: string; text: string; msg: string; whole: boolean }) {
  return (
    <>
      <span className="td-quote-label">
        <Kind whole={whole} />
      </span>
      <button className="td-quote-block" onClick={() => showInChat(msg, panel)} title={tr("thread.showInChat")}>
        {text}
      </button>
    </>
  );
}

function Composer({ placeholder, onSend, disabled, value, onChange, onEscape, focusKey }: { placeholder: string; onSend: (text: string) => void; disabled?: boolean; value?: string; onChange?: (text: string) => void; onEscape?: () => void; focusKey?: unknown }) {
  // Uncontrolled unless the thread view drives it (rewind fills the box).
  const [own, setOwn] = useState("");
  const text = value ?? own;
  const setText = onChange ?? setOwn;
  const box = useRef<HTMLTextAreaElement>(null);
  // A new `focusKey` (a rewind picked its message) puts the caret at the end of the filled box.
  useEffect(() => {
    const el = box.current;
    if (!el || focusKey == null) return;
    el.focus();
    el.selectionStart = el.selectionEnd = el.value.length;
  }, [focusKey]);
  const submit = () => {
    if (!text.trim() || disabled) return;
    onSend(text.trim());
    setText("");
  };
  return (
    <div className="td-compose">
      <textarea
        ref={box}
        autoFocus
        value={text}
        rows={3}
        placeholder={placeholder}
        onChange={(e) => setText(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter" && !e.shiftKey && !(e.nativeEvent.isComposing || e.keyCode === 229)) {
            e.preventDefault();
            submit();
          } else if (e.key === "Escape" && onEscape) {
            e.preventDefault();
            e.stopPropagation();
            onEscape();
          }
        }}
      />
      <button className="td-send" onClick={submit} disabled={disabled || !text.trim()} aria-label={tr("keys.send")}>
        <Icon name="up" />
      </button>
    </div>
  );
}

/** A new thread on a message (`quote`: the part picked, else the whole). Elsewhere than the drawer
 *  (the diff window), `onBack` replaces going back to its list and `onOpen` hears it was sent. */
export function NewThread({ panel, msg, quote, who, onBack, onOpen }: { panel: string; msg: string; quote: string; who?: Member; onBack?: () => void; onOpen?: () => void }) {
  const [sent, setSent] = useState(false);
  return (
    <>
      <header className="td-head">
        <button className="td-back" onClick={onBack ?? (() => setThreadView(panel, { kind: "list" }))}>
          <Icon name="back" size={14} /> {tr("common.back")}
        </button>
        <b>{tr("thread.new")}</b>
      </header>
      <div className="td-body">
        <p className="td-hint">{tr("thread.newHint", { alias: who?.alias ?? "agent" })}</p>
        {quote ? <Quote panel={panel} text={quote} msg={msg} whole={false} /> : <span className="td-quote-label"><Kind whole /></span>}
      </div>
      <Composer
        placeholder={sent ? tr("thread.opening") : tr("thread.askPlaceholder", { alias: who?.alias ?? "agent" })}
        disabled={sent}
        onSend={(text) => {
          setSent(true);
          onOpen?.();
          send({ t: "thread_open", panel, msg, quote, text });
        }}
      />
    </>
  );
}

/** A thread reply's tools as the main chat draws them: one line, opened to each call. */
function ThreadTools({ tools, from }: { tools?: ThreadTool[]; from: string }) {
  if (!tools?.length) return null;
  const ms = tools.map((x, i) => ({ id: x.id || `t${i}`, ts: x.ts, from, seq: 0, streaming: x.result == null, kind: "tool", tool_use_id: x.id, name: x.name, summary: x.summary, detail: x.detail, result: x.result ?? null, is_error: x.is_error, ended: x.ended }) as Msg);
  return <ToolGroup tools={ms} />;
}

/** One thread: its quote, talk and reply box. Elsewhere than the drawer, `onBack` / `onClose` replace its own. */
export function ThreadView({ panel, t, byId, onBack, onClose, inline }: { panel: string; t: Thread; byId: Map<string, Member>; onBack?: () => void; onClose?: () => void; /** Under its row in the list: no header of its own. */ inline?: boolean }) {
  const who = byId.get(t.agent);
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (box.current) box.current.scrollTop = box.current.scrollHeight;
  }, [t.messages.length, t.status, t.live?.text.length, t.live?.tools.length]);
  const busy = t.status === "replying";
  const [text, setText] = useState("");
  const [menu, setMenu] = useState<{ x: number; y: number; i: number; quote: string } | null>(null);
  // Rewind mode: the box holds the target's text; cancelling brings back the draft from before
  // the first Rewind, however many times the target changed since. Nothing is deleted until sent.
  const [rewindAt, setRewindAt] = useState<number | null>(null);
  const draft = useRef<string | null>(null);
  const startRewind = (i: number) => {
    if (draft.current === null) draft.current = text;
    setRewindAt(i);
    setText(t.messages[i].text);
  };
  const leaveRewind = (restore: boolean) => {
    if (restore && draft.current !== null) setText(draft.current);
    draft.current = null;
    setRewindAt(null);
  };
  // The target went away meanwhile (the thread changed under us).
  const target = rewindAt === null ? undefined : t.messages[rewindAt];
  useEffect(() => {
    if (rewindAt !== null && target?.from !== "you") leaveRewind(true);
  }, [rewindAt, target?.from]);
  // Quote: a message (or its picked part) as a Markdown quote at the top of the box, the caret after.
  const [quoted, setQuoted] = useState(0);
  const quoteIt = (i: number, part: string) => {
    const q = (part || t.messages[i].text).split("\n").map((l) => `> ${l}`).join("\n");
    setText((cur) => `${q}\n\n${cur}`);
    setQuoted((n) => n + 1);
  };
  const doomed = rewindAt === null ? 0 : t.messages.slice(rewindAt + 1).filter((m) => m.from !== "system").length;
  const onMenu = (e: React.MouseEvent, i: number) => {
    e.preventDefault();
    const sel = window.getSelection();
    const el = e.currentTarget as HTMLElement;
    const quote = sel && !sel.isCollapsed && el.contains(sel.anchorNode) ? sel.toString().trim() : "";
    setMenu({ x: e.clientX, y: e.clientY, i, quote });
  };
  return (
    <>
      {!inline && <header className="td-head">
        <button className="td-back" onClick={onBack ?? (() => setThreadView(panel, { kind: "list" }))}>
          <Icon name="back" size={14} /> {tr("common.back")}
        </button>
        <b>#{t.num}</b>
        <span className="dim">
          @{who?.alias ?? tr("agent.gone")} · {STATUS[t.status]}
        </span>
        <button className="td-x" onClick={onClose ?? (() => closeThreads(panel))} aria-label={tr("thread.close")} title={tr("drawer.closeHint")}>
          <Icon name="close" />
        </button>
      </header>}
      <div className="td-body" ref={box}>
        {!inline && <Quote panel={panel} text={t.quote} msg={t.msg} whole={!!t.whole} />}
        {t.messages.map((m, i) => {
          const cut = i === rewindAt ? <div key="rewind-cut" className="rewind-cut">{tr("rewind.cut")}</div> : null;
          const faded = rewindAt !== null && i >= rewindAt ? " rewound" : "";
          const el =
            m.from === "system" ? (
              <div key={i} className={`td-sys${faded}`}>
                {m.text}
              </div>
            ) : m.from === "memory" ? (
              <div key={i} className={`td-msg agent memory${faded}`}>
                <span className="td-who">
                  <Icon name="wiki" size={14} /> {tr("doubt.who")} · {time(m.ts)}
                </span>
                <div className="md" dangerouslySetInnerHTML={{ __html: renderMarkdown(m.text, {}) }} />
              </div>
            ) : m.from === "you" ? (
              <div key={i} className={`td-msg you${faded}`} onContextMenu={(e) => onMenu(e, i)}>
                {m.text}
              </div>
            ) : (
              <div key={i} className={`td-msg agent${faded}`} onContextMenu={(e) => onMenu(e, i)}>
                <span className="td-who">
                  <Avatar m={byId.get(m.from)} size={16} /> @{byId.get(m.from)?.alias ?? "agent"} · {time(m.ts)}
                </span>
                <div className="md" dangerouslySetInnerHTML={{ __html: renderMarkdown(m.text, {}) }} />
                <ThreadTools tools={m.tools} from={m.from} />
              </div>
            );
          return cut ? [cut, el] : el;
        })}
        {busy && (t.live?.text || t.live?.tools.length) ? (
          // The reply as it is written: its words so far, the tools it is using under them.
          <div className="td-msg agent live">
            <span className="td-who">
              <Avatar m={who} size={16} /> @{who?.alias ?? "agent"} <Icon name="busy" size={12} />
            </span>
            {t.live.text && <div className="md" dangerouslySetInnerHTML={{ __html: renderMarkdown(t.live.text, {}) }} />}
            <ThreadTools tools={t.live.tools} from={t.agent} />
          </div>
        ) : busy ? (
          <div className="td-sys">
            <Icon name="busy" size={13} /> {tr("thread.agentReplying", { alias: who?.alias ?? "agent" })}
          </div>
        ) : null}
      </div>
      {rewindAt !== null && (
        <div className="reply-bar rewind-bar td-rewind">
          <span className="reply-ref">
            <span className="reply-who"><Icon name="rewind" size={13} /> {tr("rewind.title")}</span>
            <span className="reply-text">{tr("rewind.threadDetail", { n: doomed })}</span>
          </span>
          <button className="reply-x" onClick={() => leaveRewind(true)} aria-label={tr("rewind.cancel")} title={tr("rewind.cancel") + "（Esc）"}>
            <Icon name="close" />
          </button>
        </div>
      )}
      <Composer
        placeholder={busy ? tr("thread.waitAgent") : tr("thread.replyPlaceholder", { alias: who?.alias ?? "agent" })}
        disabled={busy}
        value={text}
        onChange={setText}
        onEscape={rewindAt !== null ? () => leaveRewind(true) : undefined}
        focusKey={rewindAt ?? (quoted ? `q${quoted}` : null)}
        onSend={(msg) => {
          if (rewindAt !== null) {
            send({ t: "thread_rewind", panel, thread: t.id, at: rewindAt, text: msg });
            leaveRewind(false);
          } else send({ t: "thread_send", panel, thread: t.id, text: msg });
        }}
      />
      <div className="td-foot">
        <button className="td-bring" disabled={busy || !t.fork} onClick={() => send({ t: "thread_bring", panel, thread: t.id })} title={tr("thread.bringHint")}>
          <Icon name="bring" size={14} /> {tr("thread.bring")}
        </button>
      </div>
      {menu && (
        <ThreadMenu
          menu={menu}
          canRewind={t.messages[menu.i]?.from === "you" && !busy}
          onRewind={() => startRewind(menu.i)}
          onQuote={rewindAt === null ? () => quoteIt(menu.i, menu.quote) : undefined}
          onCopy={() => void copyText(menu.quote || t.messages[menu.i]?.text || "")}
          onClose={() => setMenu(null)}
        />
      )}
    </>
  );
}

/** Right-click on a thread message: quote or copy it (or the selected part), or rewind from the human's own. */
function ThreadMenu({ menu, canRewind, onRewind, onQuote, onCopy, onClose }: { menu: { x: number; y: number; quote: string }; canRewind: boolean; onRewind: () => void; onQuote?: () => void; onCopy: () => void; onClose: () => void }) {
  const close = useRef(onClose);
  close.current = onClose;
  useEffect(() => {
    const restore = overlay(); // native browser panels would draw on top of it
    const away = (e: Event) => {
      if (!(e.target as HTMLElement).closest?.(".ctx-menu")) close.current();
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        close.current();
      }
    };
    window.addEventListener("mousedown", away, true);
    window.addEventListener("keydown", onKey, true);
    window.addEventListener("blur", close.current);
    return () => {
      window.removeEventListener("mousedown", away, true);
      window.removeEventListener("keydown", onKey, true);
      window.removeEventListener("blur", close.current);
      restore();
    };
  }, []);
  const act = (f: () => void) => () => (f(), onClose());
  return createPortal(
    <div
      className="menu ctx-menu"
      role="menu"
      style={{ left: menu.x, top: menu.y }}
      ref={(el) => {
        if (!el) return;
        el.style.left = `${Math.max(8, Math.min(menu.x, window.innerWidth - el.offsetWidth - 8))}px`;
        el.style.top = `${Math.max(8, Math.min(menu.y, window.innerHeight - el.offsetHeight - 8))}px`;
      }}
      onContextMenu={(e) => e.preventDefault()}
    >
      {canRewind && (
        <button role="menuitem" onClick={act(onRewind)}>
          <Icon name="rewind" size={14} /> {tr("menu.rewind")}
        </button>
      )}
      {onQuote && (
        <button role="menuitem" onClick={act(onQuote)}>
          <Icon name="reply" size={14} /> {menu.quote ? tr("menu.replySelection") : tr("menu.reply")}
        </button>
      )}
      <button role="menuitem" onClick={act(onCopy)}>
        <Icon name="copy" size={14} /> {menu.quote ? tr("menu.copySelection") : tr("menu.copyWhole")}
      </button>
    </div>,
    document.body,
  );
}

/** Double-click on a reply: its whole-message thread if there is one, else start one. */
export function openWholeThread(panel: string, msg: string, threads: Thread[]) {
  const t = threads.filter((x) => x.msg === msg && x.whole).sort((a, b) => b.updated - a.updated)[0];
  if (t) openThreads(panel, { view: { kind: "thread", id: t.id }, msg: null, query: "" });
  else openThreads(panel, { view: { kind: "new", msg, quote: "" }, msg });
}

/** Open the drawer from a message's 💬: its threads if it has some, else a new one. */
export function openThreadsFor(panel: string, msg: string, count: number, selection: string) {
  if (count > 0 && !selection) openThreads(panel, { view: { kind: "list" }, msg, query: "" });
  else openThreads(panel, { view: { kind: "new", msg, quote: selection }, msg });
}
