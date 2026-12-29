import { useChatCanvas } from "./ChatCanvas";
// Group-chat panel. Chat layout: your messages on the right, agents on the left with avatar + name.
import { WikiViewer } from "./WikiViews";
import { SwarmCard, SwarmNote, swarmPlans, swarmTurns, TaskChatView } from "./Swarm";
import { openTasks, Reassign, StuckActions, stuckStep, WaitActs } from "./TasksPage";
import { leftUndone } from "./Todos";
import { runWorkflow, startDebate } from "./Workflows";
import { useWorkflows } from "./workflowStore";
import { retiredSpell, WORKFLOWS } from "./retired";
import { ChatSettingsForm } from "./ScopeSettings";
import { openSettings } from "./Settings";
import { castOf, SpellChip, useSpells } from "./Spells";
import { AgentMenuItems, AgentsPop, agentState, FloatMenu } from "./SessionTree";
import { accountLabel, accountTag } from "./Setup";
import { FileChip, FilePicker, isImagePath } from "./Files";
import { audiosOf, picturesOf, videosOf } from "./pictures";
import { fadeIn, forget, onGrown, revealing, still } from "./fade";
import { useDragWidth } from "./Layout";
import { useTheme } from "./theme";
import { openAgentSettings } from "./AgentSettings";
import { openSettingsWindow } from "./SettingsWindow";
import { BrandMark, Icon, type IconName } from "./icons";
import { RingFace } from "./RingFace";
import { apply, codeBlock, continueList, inCodeBlock, prefix, wrap, type Edit } from "./format";
import { t as tr } from "./i18n";
import { copyText, readClipboardImage } from "./clipboard";
import DOMPurify from "dompurify";
import hljs from "highlight.js/lib/common";
import { Marked } from "marked";
import { markedHighlight } from "marked-highlight";
import { Fragment, lazy, memo, Suspense, useEffect, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { createPortal } from "react-dom";
import { overlay } from "./browsers";
import { KnowledgeChangeView } from "./KnowledgeChange";
import { openThreadsFor, openWholeThread, previewInDrawer, showInChat, ThreadDrawer } from "./ThreadDrawer";
import { outcome, PollCard, PollForm } from "./Polls";
import { closeThreads, openRun, openThreads, useThreadsUI } from "./threadsUI";
import { onGoTo, onReveal } from "./reveal";
import { ModelRefresh } from "./ModelRefresh";
import { accountName, isMac, onChatRequest, requestChatSettings, onUnqueued, toast, onReconnect, openExternal, grantComputerFiles, pasteImage, send, useAccounts, useAllAccounts, useChatSkills, useModels, useServerModels, useRoster, useSelect, useSnapshot, useWorkspace, getWorkspace, loadOlder, useOlder } from "./client";
import { askRecap, openRecap, recapOf, type RecapRef } from "./recaps";
import { dropEditorSel, selWhere, toCodeSel, useEditorSel } from "./editorSel";
import { ChangesCard, openDiff } from "./DiffView";
import { RecapDialog, RecapStatus, RecapViewer, recapBlocked } from "./RecapViews";
import { takeDrops } from "./drop";
import { addToChat, mediaPayload, RefChip, takeRefs } from "./refs";
import { chatsOf, leaves, PERM_MODES, type Account, type AgentDefaults, type AgentKind, type Ask, type Bilingual, type ChatMode, type ChatSkill, type CodeSel, type PermMode, type DocVia, type Member, type Msg, type OutputRef, type Plan, type Poll, type Task, type Round, type Thread, type TurnUsage, type Workspace, type Rating, type SpellUse } from "./types";
import { TurnActions } from "./TurnActions";
import { markSeen } from "./seen";
import { Follow, following } from "./follow";
import { piecesOf, useShownTranslation } from "./bilingual";
import { splitOpenUI } from "./openuiSplit";
import { liveParts } from "./liveParts";
import { takeVoice, useVoice, WAVE_BARS, voiceAvailable, voiceCancel, voiceDownload, voiceStop, voiceToggle } from "./voice";
const OpenUIBlock = lazy(() => import("./OpenUI"));
const ImageWall = lazy(() => import("./ImageWall"));
const Videos = lazy(() => import("./VideoCard"));
const Audios = lazy(() => import("./AudioCard"));

/** Following the end, the share of the way left gone each frame (see `glideTo`). */
const GLIDE = 0.2;


/** What of a message changes what is drawn as it comes in (the chat sent again whole comes as new
 *  objects with the same words: not a change). */
const drawnAs = (m: Msg) =>
  `${m.streaming}|${"text" in m ? m.text.length : ""}|${m.kind === "tool" ? `${m.result?.length ?? -1}|${m.sub?.tools ?? ""}` : ""}|${"state" in m ? m.state : ""}`;

// Code blocks get colours: the fence's language when it names one, otherwise a confident guess.
// Its own instance: the shared `marked` would stack the extension on every hot reload.
const marked = new Marked(
  markedHighlight({
    langPrefix: "hljs language-",
    highlight(code, lang) {
      const name = lang.split(/[\s{]/)[0];
      if (name && hljs.getLanguage(name)) return hljs.highlight(code, { language: name, ignoreIllegals: true }).value;
      // A weak guess colours plain text (diagrams, logs) at random: leave those plain.
      const guess = hljs.highlightAuto(code);
      return guess.relevance >= 5 ? guess.value : hljs.highlight(code, { language: "plaintext" }).value;
    },
  }),
  { gfm: true, breaks: false },
);

// One listener for every rendered code block's copy button (chat, threads, …); once, even when
// a dev reload runs this module again.
const w = window as { __codeCopy?: boolean };
if (!w.__codeCopy) {
  w.__codeCopy = true;
  document.addEventListener("click", (e) => {
    const btn = (e.target as HTMLElement).closest?.(".code-copy");
    const pre = btn?.parentElement?.querySelector("pre");
    if (!btn || !pre) return;
    e.preventDefault();
    e.stopPropagation();
    void copyText(pre.textContent ?? "").then((ok) => {
      if (!ok) return toast(tr("code.copyFailed"));
      toast(tr("code.copied"), true);
      btn.classList.add("done");
      btn.textContent = tr("code.copiedShort");
      setTimeout(() => {
        btn.classList.remove("done");
        btn.textContent = tr("code.copy");
      }, 1500);
    });
  });
}

/** A reply being written, with the table it ends in (still being written) held back: a line saying
 *  so in its place (HELD), the table drawn whole once something follows it or the reply is done. Drawn
 *  as it came, a table laid its columns out anew on every row: it jumped and shook. */
function holdTable(text: string): string {
  if (/\n[ \t]*\n\s*$/.test(text)) return text;
  const lines = text.split("\n");
  let end = lines.length - 1;
  while (end >= 0 && !lines[end].trim()) end--;
  if (end < 0 || !/^\s*\|/.test(lines[end])) return text;
  let start = end;
  while (start > 0 && /^\s*\|/.test(lines[start - 1])) start--;
  const before = lines.slice(0, start);
  // A `|` line in a code block isn't a table.
  if (before.filter((l) => /^\s*(```|~~~)/.test(l)).length % 2) return text;
  return before.join("\n") + "\n\n" + HELD;
}
/** Where a held table is: said after the rest, out of the words revealed (counted among them, the
 *  table's first words took its place and showed before the rest of it). */
const HELD = "\uE000held";
const heldHtml = (html: string) => html.replace(/<p>\uE000held<\/p>/, () => `<p class="md-held">${tr("table.writing")}</p>`);

/** HTML that grows as an agent writes it: each new version changes only the nodes that differ,
 *  so what was already drawn stays the same elements. Set whole (innerHTML), every code block was
 *  a new scroll box on every few words, and the WebView flashed it. */
function morph(to: Node, from: Node, skip = 0) {
  const have = Array.from(to.childNodes).slice(skip);
  const want = Array.from(from.childNodes);
  want.forEach((y, i) => {
    const x = have[i];
    if (!x) return to.appendChild(y);
    if (x.isEqualNode(y)) return;
    if (x.nodeType === Node.TEXT_NODE && y.nodeType === Node.TEXT_NODE) return void (x.nodeValue = y.nodeValue);
    if (x instanceof Element && y instanceof Element && x.nodeName === y.nodeName) {
      for (const { name } of Array.from(x.attributes)) if (!y.hasAttribute(name)) x.removeAttribute(name);
      for (const { name, value } of Array.from(y.attributes)) if (x.getAttribute(name) !== value) x.setAttribute(name, value);
      return morph(x, y);
    }
    to.replaceChild(y, x);
  });
  for (const x of have.slice(want.length)) to.removeChild(x);
}

const LiveHtml = memo(function LiveHtml({ html, className, done = "" }: { html: string; className: string; /** The blocks before, finished: not looked at again. */ done?: string }) {
  const ref = useRef<HTMLDivElement>(null);
  const was = useRef({ done: "", n: 0 });
  useLayoutEffect(() => {
    if (!ref.current) return;
    const t = document.createElement("template");
    if (done !== was.current.done) {
      t.innerHTML = done;
      const n = t.content.childNodes.length;
      t.innerHTML = done + html;
      morph(ref.current, t.content);
      was.current = { done, n };
    } else {
      t.innerHTML = html;
      morph(ref.current, t.content, was.current.n);
    }
  }, [html, done]);
  return <div ref={ref} className={className} />;
});

/** What `LiveHtml` draws of a reply being written: its finished blocks rendered once each. */
function liveProps(text: string, aliases: Record<string, string>): { html: string; done: string } {
  const [done, last] = liveParts(text.replace(/^\s*↩\s*#\d+\s*/, ""));
  return { done: done.map((x) => renderMarkdown(x, aliases, false, true)).join(""), html: heldHtml(renderUncached(holdTable(last), aliases, false, true)) };
}
const withCaret = (x: { html: string; done: string }) => ({ ...x, html: x.html + '<span class="caret"></span>' });
/** Markdown still being written (a thread's reply). */
export const LiveMd = ({ text }: { text: string }) => <LiveHtml className="md" {...liveProps(text, {})} />;

/** What of the selection is in `el` (a message): all of it, or the part inside when it starts or
 *  ends beyond (a line selected to its end ends in what follows). */
function quoteIn(el: HTMLElement): string {
  const sel = window.getSelection();
  if (!sel || sel.isCollapsed || !sel.rangeCount) return "";
  const r = sel.getRangeAt(0);
  if (!r.intersectsNode(el)) return "";
  const c = document.createRange();
  c.selectNodeContents(el);
  if (el.contains(r.startContainer)) c.setStart(r.startContainer, r.startOffset);
  if (el.contains(r.endContainer)) c.setEnd(r.endContainer, r.endOffset);
  return c.toString().trim();
}

/** Each chat's message box as left: what was typed and attached, until it is sent. */
const drafts = new Map<string, { text: string; files?: string[] }>();

/** Each chat's drawer, open or not, as last drawn: opening or closing it draws the chat afresh
 *  (the other panels hide), so what it was before has to outlive that. */
const drawerWas = new Map<string, boolean>();

/** The drawer stays mounted until it slides out. The chat resizes only on mount and unmount. */
function useSlide(panel: string, open: boolean) {
  const was = useRef(drawerWas.has(panel) ? drawerWas.get(panel)! : open).current;
  drawerWas.set(panel, open);
  // Closing: still drawn, where it was, until it has slid out. Opening: drawn away first.
  const [mounted, setMounted] = useState(open || was);
  const [away, setAway] = useState(!was);
  const still = () => matchMedia("(prefers-reduced-motion: reduce)").matches;
  useEffect(() => {
    if (open) setMounted(true);
    else if (still()) return setMounted(false);
    // The slide is the change between two frames: the one it is drawn in, then this.
    let b = 0;
    const a = requestAnimationFrame(() => (b = requestAnimationFrame(() => setAway(!open))));
    // Out of sight (nothing to slide), it still goes.
    const gone = open ? 0 : window.setTimeout(() => setMounted(false), 600);
    return () => (cancelAnimationFrame(a), cancelAnimationFrame(b), clearTimeout(gone));
  }, [open]);
  const onEnd = (e: React.TransitionEvent) => {
    if (e.target === e.currentTarget && e.propertyName === "transform" && !open) setMounted(false);
  };
  return { mounted, away, onEnd };
}

/** A count in a small round badge: past 99 it is "99+". */
export const countText = (n: number) => (n > 99 ? "99+" : String(n));

/** How many of `list` (ids: a chat's materials, what was closed) the human hasn't seen: seen is
 *  what was listed while its list was `open`. Kept on this computer under `key`; met for the
 *  first time, all of it counts as seen. */
export function useUnseen(key: string, list: string[] | null, open: boolean) {
  // null: not loaded yet (not "empty": that would make all of it new once it is).
  const ids = list ?? [];
  const [seen, setSeen] = useState<Set<string> | null>(() => {
    try {
      const v = localStorage.getItem(key);
      return v ? new Set(JSON.parse(v) as string[]) : null;
    } catch {
      return null;
    }
  });
  const all = ids.join("\n");
  useEffect(() => {
    if (!list || (seen && !open)) return;
    const next = new Set(ids);
    if (seen && [...next].every((id) => seen.has(id))) return;
    setSeen(next);
    try {
      localStorage.setItem(key, JSON.stringify([...next]));
    } catch {}
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [all, open, key, !list]);
  return seen ? ids.filter((id) => !seen.has(id)).length : 0;
}

const AVATAR_COLORS = ["#e8714a", "#3fb8a8", "#6a8cff", "#c792ea", "#e0a83a", "#4ab36b", "#e05d8c", "#4aa3d9"];
export function colorFor(id: string) {
  let h = 0;
  for (const c of id) h = (h * 31 + c.charCodeAt(0)) >>> 0;
  return AVATAR_COLORS[h % AVATAR_COLORS.length];
}

/** Markdown → sanitized HTML, with @alias mentions highlighted (outside tags and code) in the
 * colour of that agent's name. `mentions`: alias (lower case) → colour. */
// Rendering is the costly part of drawing a message (parse, sanitize, highlight); the same text
// always gives the same HTML.
const rendered = new Map<string, string>();
const RENDERED_MAX = 3000;
/** Characters kept in it, text and HTML together (two bytes each at worst). */
const RENDERED_CHARS = 8_000_000;
let renderedChars = 0;

/** `breaks`: a single newline is a line break too (what the human typed, Shift+Enter and all);
 *  otherwise Markdown's own rule, a blank line between paragraphs (what agents write). */
/** `quotes`: a quote's `> ↩#12` line links to message 12. Only where a click on it is handled
 *  (the chat's log); elsewhere it stays text. */
export function renderMarkdown(text: string, mentions: Record<string, string>, breaks = false, quotes = false): string {
  const key = (breaks ? "b" : "") + (quotes ? "q" : "") + Object.entries(mentions).flat().join(" ") + "\0" + text;
  let html = rendered.get(key);
  if (html === undefined) {
    html = renderUncached(text, mentions, breaks, quotes);
    rendered.set(key, html);
    renderedChars += key.length + html.length;
    for (const [k, h] of rendered) {
      if (rendered.size <= RENDERED_MAX && renderedChars <= RENDERED_CHARS) break;
      rendered.delete(k);
      renderedChars -= k.length + h.length;
    }
  }
  return html;
}

/** A paragraph of nothing but pictures (each maybe a link), and runs of them, as one row of tiles
 *  (`md-pics`) when there are two or more. */
const PIC = String.raw`(?:<a [^>]*>)?<img [^>]*>(?:</a>)?`;
const PIC_P = new RegExp(String.raw`<p>\s*(?:${PIC}\s*(?:<br>\s*)?)+</p>`, "g");
function picRows(html: string): string {
  return html.replace(new RegExp(String.raw`(?:${PIC_P.source}\s*)+`, "g"), (run) => {
    const pics = run.match(new RegExp(PIC, "g")) ?? [];
    return pics.length < 2 ? run : `<p class="md-pics">${pics.join("")}</p>\n`;
  });
}

function renderUncached(text: string, mentions: Record<string, string>, breaks: boolean, quotes: boolean): string {
  // A quote's `> ↩#12 @who` line, outside code: a link to message 12 (the log's click handler goes there).
  // And a quote ends at the first line that isn't one: the answer typed right under it is not
  // part of it (Markdown would carry the quote on until an empty line).
  if (quotes)
    text = outsideCode(text, (t) =>
      // An answer to several: the number of each on a line of its own, over its part.
      t.replace(/^ {0,3}\*{0,2}#(\d+)\*{0,2}[ \t]*$/gm, (_, n) => `\n[↩ #${n}](#msg-${n})\n`).replace(/^(\s*>\s*)↩#(\d+)([^\n]*)$/gm, (_, q, n, rest) => `${q}[↩ #${n}${rest.replace(/[[\]]/g, "")}](#msg-${n})`).replace(/^(\s*>.*)\n(?=[ \t]*[^\s>])/gm, "$1\n\n"),
    );
  let html = DOMPurify.sanitize(marked.parse(text, { async: false, breaks }) as string);
  if (quotes) html = html.replace(/<a href="#msg-(\d+)">/g, '<a class="quote-src" href="#msg-$1">');
  // Pictures written in the text (`![](https://…)`, one under another or a line each): side by side
  // in tiles, as shared ones are (ImageWall), not a column of full-width pictures.
  html = picRows(html);
  // A place in the code (`ui/src/App.tsx:206`, `lib.rs:40-58`): a tag to open in an editor (LocMenu).
  html = html.replace(/(?<!<pre>)<code>([\w@.\/-]+\.[A-Za-z0-9]{1,10}):(\d+)(?:[-–](\d+))?<\/code>/g, (_, path: string, a: string, b?: string) =>
    `<code class="loc-tag" data-path="${path}" data-line="${a}" title="${tr("loc.hint")}">${path}:${a}${b ? `–${b}` : ""}</code>`,
  );
  // Table cells by length, so the columns share the room sensibly: a short one (`2 筆（12:23）`, `🔴 bug`) stays
  // on one line; a name in code (`Higgs.Report.Workbench.Website`) wraps only after its dots; a long one keeps
  // room for a few words, not a character a line.
  html = html.replace(/<td([^>]*)>([\s\S]*?)<\/td>/g, (all, attrs: string, inner: string) => {
    const plain = inner.replace(/<[^>]+>/g, "").replace(/&[a-z#0-9]+;/gi, "x");
    if (plain.length <= 14) return `<td${attrs} class="short">${inner}</td>`;
    if (/^\s*<code>[^<]*<\/code>\s*$/.test(inner) && plain.length <= 48) {
      // Breaks only in the name: not in `</code>` (its `/` took one, and the tag showed as `code>`).
      return `<td${attrs} class="ident">${inner.replace(/(<code>)([^<]*)(<\/code>)/, (_, a: string, name: string, b: string) => a + name.replace(/([./:_-])(?=\S)/g, "$1<wbr>") + b)}</td>`;
    }
    return plain.length > 60 ? `<td${attrs} class="long">${inner}</td>` : all;
  });
  // Every code block gets a copy button (handled by the click listener below).
  html = html.replace(/<pre>/g, `<div class="code-wrap"><button class="code-copy" type="button" title="${tr("code.copy")}">${tr("code.copy")}</button><pre>`).replace(/<\/pre>/g, "</pre></div>");
  if (Object.keys(mentions).length) {
    const known = new Set(Object.keys(mentions).concat(["all", "全部", "所有人"]));
    let inCode = 0;
    html = html
      .split(/(<[^>]+>)/)
      .map((part) => {
        if (part.startsWith("<")) {
          if (/^<(code|pre)\b|^<a class="quote-src"/i.test(part)) inCode++;
          else if (/^<\/(code|pre)>/i.test(part) || (inCode && /^<\/a>/i.test(part))) inCode = Math.max(0, inCode - 1);
          return part;
        }
        if (inCode) return part;
        return part.replace(/(^|[^\w.])@([\w\-一-鿿]+)/g, (m, pre, name) => (known.has(name.toLowerCase()) ? `${pre}<span class="mention"${mentions[name.toLowerCase()] ? ` style="--mc:${mentions[name.toLowerCase()]}"` : ""}>@${name}</span>` : m));
      })
      .join("");
  }
  return html;
}

export const KIND_NAME: Record<AgentKind, string> = { claude: "Claude", codex: "Codex", get acp() { return tr("agent.local"); } };

export const STATUS_LABEL: Record<Member["status"], string> = {
  get idle() { return tr("status.idle"); },
  get starting() { return tr("status.starting"); },
  get thinking() { return tr("status.thinking"); },
  get waiting_permission() { return tr("status.waitingPermission"); },
  get compacting() { return tr("status.compacting"); },
};

function time(ts: number) {
  const d = new Date(ts);
  return [d.getHours(), d.getMinutes(), d.getSeconds()].map((part) => String(part).padStart(2, "0")).join(":");
}

/** To the millisecond: when a turn began. */
function timeMs(ts: number) {
  return `${time(ts)}.${String(new Date(ts).getMilliseconds()).padStart(3, "0")}`;
}

/** How long, as people say it: "20s", "1m 22s". */
function took(ms: number) {
  const s = Math.max(0, Math.round(ms / 1000));
  return ms < 1000 ? "<1s" : s < 60 ? `${s}s` : `${Math.floor(s / 60)}m ${s % 60}s`;
}

function tokens(n: number) {
  return n < 1000 ? String(n) : n < 1e6 ? `${(n / 1000).toFixed(n < 1e4 ? 1 : 0)}k` : `${(n / 1e6).toFixed(1)}M`;
}

function UsageTag({ u }: { u: TurnUsage }) {
  const cost = u.cost_usd === undefined ? "" : u.cost_usd < 0.01 ? " · <$0.01" : ` · $${u.cost_usd.toFixed(2)}`;
  const detail =
    tr("usage.turn", { input: u.input.toLocaleString(), cached: u.cached.toLocaleString(), output: u.output.toLocaleString() }) +
    (u.cost_usd === undefined ? "" : tr("usage.turnCost", { cost: u.cost_usd.toFixed(4) }));
  return (
    <span className="usage" title={detail}>
      {tokens(u.input + u.output)} tokens
      {cost}
    </span>
  );
}

/** What a doc page sent back, as a card: field → value when it is a JSON object, text otherwise. */
function DocSubmission({ via, panel }: { via: DocVia; panel: string }) {
  let fields: [string, string][] | null = null;
  try {
    const v = JSON.parse(via.data);
    if (v && typeof v === "object" && !Array.isArray(v))
      fields = Object.entries(v).map(([k, x]) => [k, Array.isArray(x) ? x.join("、") : typeof x === "object" && x !== null ? JSON.stringify(x) : String(x)]);
  } catch {}
  return (
    <div className="doc-sub">
      <button className="doc-sub-head" onClick={() => previewInDrawer(panel, { doc: via.doc })} title={tr("doc.previewHere")}>
        <span className="m-doc-ic" aria-hidden="true">
          <Icon name="doc" />
        </span>
        <span>
          {tr("doc.sentFromBefore")}<b>「{via.title}」</b>{tr("doc.sentFromAfter")}
        </span>
      </button>
      {fields ? (
        <dl className="doc-sub-fields">
          {fields.map(([k, v]) => (
            <div key={k}>
              <dt>{k}</dt>
              <dd>{v}</dd>
            </div>
          ))}
        </dl>
      ) : (
        <div className="doc-sub-text">{via.data}</div>
      )}
    </div>
  );
}

// The same empty list each time, so the memoized log sees nothing changed.
const NO_THREADS: Thread[] = [];
const NO_POLLS: Poll[] = [];
const NO_RECAPS: RecapRef[] = [];
const NO_RATINGS: Rating[] = [];

export function WorkspaceView({ panel, focused }: { panel: string; focused: boolean }) {
  // A sub-window of a chat: a swarm plan's window.
  const of = useSelect((s) => s.state?.panels[panel]);
  if (of?.task && of.from) return <TaskChatView panel={panel} chat={of.from} r={of.task} />;
  return <ChatView panel={panel} focused={focused} />;
}

const NO_COUNTS = new Map<string, number>();
const NO_DEBATES = new Map<string, Plan>();
const NO_RESULTS = new Map<string, Msg[]>();
const NO_RUNLINES = new Map<string, { plan: Plan; what: "start" | "need" | "end"; words: number }[]>();

/** Project mode: a task's chat drawn as a chat (its worker's words, tools and permission asks, the
 * card's events among them), out of the agent chat `panel` where they were said. Read only. */
export function TaskTranscript({ panel, ws, messages }: { panel: string; ws: Workspace; messages: Msg[] }) {
  const byId = useMemo(() => {
    const gone = Object.entries(ws.former ?? {}).map(([id, f]): [string, Member] => [id, { id, kind: f.kind, alias: f.alias, cost_usd: 0, status: "idle", usage: {} }]);
    return new Map([...gone, ...ws.members.map((m): [string, Member] => [m.id, m])]);
  }, [ws.members, ws.former]);
  return <Transcript panel={panel} messages={messages} byId={byId} threadCounts={NO_COUNTS} threads={NO_THREADS} polls={NO_POLLS} recaps={NO_RECAPS} debates={NO_DEBATES} results={NO_RESULTS} runLines={NO_RUNLINES} ratings={NO_RATINGS} />;
}

function ChatView({ panel, focused }: { panel: string; focused: boolean }) {
  const ws = useWorkspace(panel);
  useEffect(() => {
    send({ t: "ws_attach", panel });
    const off = onReconnect(() => send({ t: "ws_attach", panel }));
    return () => {
      off();
    };
  }, [panel]);

  const members = ws?.members ?? [];
  // The Claude look keeps a new chat's card up until the first word is said, so several agents can be picked.
  const claudeLook = useTheme().shown.look === "claude";
  // A chat whose messages were all archived is not new: it shows where they went.
  const fresh = !(ws?.messages ?? []).some((m) => m.kind !== "system") && !(ws?.recaps ?? []).length;
  // Agents that left stay findable by id, so their old messages, votes and threads keep their names.
  const byId = useMemo(() => {
    const gone = Object.entries(ws?.former ?? {}).map(([id, f]): [string, Member] => [id, { id, kind: f.kind, alias: f.alias, cost_usd: 0, status: "idle", usage: {} }]);
    return new Map([...gone, ...members.map((m): [string, Member] => [m.id, m])]);
  }, [members, ws?.former]);
  const busy = members.filter((m) => shownStatus(m) !== "idle");
  // On screen (only the window shown is drawn) and the app in front: what is here has been seen.
  const newest = ws?.messages.length ? ws.messages[ws.messages.length - 1].seq : 0;
  useEffect(() => {
    if (!newest) return;
    const mark = () => !document.hidden && markSeen(panel, newest);
    mark();
    document.addEventListener("visibilitychange", mark);
    return () => document.removeEventListener("visibilitychange", mark);
  }, [panel, newest]);
  const ui = useThreadsUI(panel);
  const slide = useSlide(panel, ui.open);
  const threadCounts = useMemo(() => {
    const c = new Map<string, number>();
    for (const t of ws?.threads ?? []) if (!t.removed) c.set(t.msg, (c.get(t.msg) ?? 0) + 1);
    return c;
  }, [ws?.threads]);

  // A workflow run (a debate is one) lives in Materials › 執行: its card, its ⚙ lines, what its
  // agents said on each task. The chat keeps a line where it started, and one where it last moved
  // when it waits for the human or has ended; and what its agents said to the human (tagged).
  const debates = useMemo(() => new Map((ws?.todo_lists ?? []).filter((p) => p.from).map((p) => [p.id, p])), [ws?.todo_lists]);
  // A swarm (`/Swarm @x`) works in the background: its workers' words, the engine's lines and what its
  // leader said on the turns the engine woke it for are in the plan's window, not in the chat. A plan
  // shows in the chat where it last moved only when it waits for the human or is done.
  const swarms = useMemo(() => new Map(swarmPlans(ws).map((p) => [p.id, p])), [ws?.todo_lists, ws?.leads]);
  const agentChat = swarms.size > 0;
  // The swarm's workers, there now or gone: whoever was handed one of its tasks (the leader aside).
  const workerIds = useMemo(() => {
    const ids = new Set<string>();
    if (!agentChat) return ids;
    // Only workers added for a task: an agent of the chat that took one (a leader before) still speaks here.
    const own = new Set((ws?.members ?? []).filter((m) => !m.temp_task && !m.temp_run).map((m) => m.id));
    for (const m of ws?.members ?? []) if (m.temp_task) ids.add(m.id);
    for (const t of [...swarms.values()].flatMap((l) => l.items)) for (const e of t.log ?? []) if (e.what === "claim" && !own.has(e.by)) ids.add(e.by);
    return ids;
  }, [agentChat, ws?.members, swarms, ws?.leads]);
  const turns = useMemo(() => swarmTurns(ws), [ws?.messages, ws?.todo_lists, ws?.leads]);
  const { chat, results, runLines } = useMemo(() => {
    const first = new Map<string, string>();
    const latest = new Map<string, string>();
    const results = new Map<string, Msg[]>();
    const words = new Map<string, number>();
    const debatePolls = new Set((ws?.polls ?? []).filter((p) => p.task && debates.has(p.task.plan)).map((p) => p.id));
    // Where each swarm plan's card is: its latest ⚙ line (none yet: its first task's message).
    const swarmAt = new Map<string, string>();
    for (const m of ws?.messages ?? []) {
      if (m.kind === "run" && swarms.has(m.plan)) swarmAt.set(m.id, m.plan);
      if (m.kind === "run" && debates.has(m.plan)) {
        if (!first.has(m.plan)) first.set(m.plan, m.id);
        latest.set(m.plan, m.id);
      }
      const p = m.run && debates.get(m.run.plan);
      if (p && m.kind === "text") words.set(p.id, (words.get(p.id) ?? 0) + 1);
      if (p && m.run!.task === p.items[p.items.length - 1]?.id && (m.kind === "text" || m.kind === "doc")) results.set(p.id, [...(results.get(p.id) ?? []), m]);
    }
    // Which lines each ⚙ message stands for (none: it stays out).
    const runLines = new Map<string, { plan: Plan; what: "start" | "need" | "end"; words: number }[]>();
    for (const [id, p] of debates) {
      const lines: [string | undefined, "start" | "need" | "end"][] = [[first.get(id), "start"]];
      if (needsYou(p)) lines.push([latest.get(id), "need"]);
      else if (!p.auto) lines.push([latest.get(id), "end"]);
      for (const [at, what] of lines) if (at) runLines.set(at, [...(runLines.get(at) ?? []), { plan: p, what, words: words.get(id) ?? 0 }]);
    }
    // The human's messages waiting for busy agents: by the box, not in the chat, till they go out.
    const queued = new Set((ws?.round?.waiting ?? []).flatMap((w) => w.msgs));
    // A plan's card stays on its latest line that is in the chat: one still waiting for a busy
    // worker is out of it till it goes, and the card would go with it.
    const lastOf = new Map<string, string>();
    // And where it began: its card stays there, its progress updated in place (it never moves).
    const firstOf = new Map<string, string>();
    for (const [id, plan] of swarmAt) if (!queued.has(id)) (lastOf.set(plan, id), firstOf.has(plan) || firstOf.set(plan, id));
    // A to-do tool's call that began a turn is left out: the turn begins with what comes next of
    // its agent's (else it would run on in the turn before).
    const carry = new Set<string>();
    const chat = (ws?.messages ?? []).flatMap((m) => {
      if (m.kind === "tool" && (m.name === "TodoWrite" || /(^|__|\.)todo_update$/.test(m.name))) {
        if (m.turn) carry.add(m.from);
        return [];
      }
      if (carry.has(m.from)) {
        carry.delete(m.from);
        if (!m.turn) m = { ...m, turn: true };
      }
      return [m];
    }).filter((m) => {
      if (queued.has(m.id)) return false;
      // A swarm plan's ⚙ lines: only its latest stays, drawn as the plan's card.
      if (m.kind === "run" && swarms.has(m.plan)) return lastOf.get(m.plan) === m.id || firstOf.get(m.plan) === m.id;
      // What its workers said on its tasks is on the card's rows; a permission one asks stays: it waits for you.
      if (m.run && swarms.has(m.run.plan)) return false;
      if (agentChat && workerIds.has(m.from) && m.kind !== "permission") return false;
      if (turns.lead.has(m.id) && !turns.report.has(m.id)) return false;
      // Said to the human on a run's task (not a debater's speech): in the chat too.
      if (m.run) return !debates.has(m.run.plan) || (!!m.run.ask && m.kind === "text" && !debates.get(m.run.plan)!.from?.debate);
      if (m.kind === "run" && debates.has(m.plan)) return runLines.has(m.id);
      if ((m.kind === "poll" || m.kind === "poll_closed") && debatePolls.has(m.poll)) return false;
      return true;
    });
    return { chat, results, runLines };
  }, [ws?.messages, ws?.polls, ws?.round?.waiting, debates, swarms, agentChat, workerIds, turns]);

  if (!ws) return <div className="ws"><div className="ws-log" /></div>;

  return (
    <div className="ws-shell">
      <div className="ws">
        <ChatBar panel={panel} />
        {(members.length === 0 && ws.messages.length === 0) || (claudeLook && fresh) ? (
          <div className="ws-log ws-center">
            <AddAgent panel={panel} big />
            <NewChatCard panel={panel} />
          </div>
        ) : (
          <div className="ws-main">
            <Transcript panel={panel} messages={chat} byId={byId} threadCounts={threadCounts} threads={ws.threads ?? NO_THREADS} polls={ws.polls ?? NO_POLLS} waiting={ws.round?.waiting} recaps={ws.recaps ?? NO_RECAPS} debates={debates} results={results} runLines={runLines} ratings={ws.ratings ?? NO_RATINGS} />
          </div>
        )}
        <Composer key={panel} panel={panel} members={members} messages={ws.messages} disabled={members.length === 0} busy={busy.length > 0} working={busy} focused={focused && !ui.open} round={ws.round} mode={ws.mode} />
      </div>
      {slide.mounted && <ThreadDrawer panel={panel} ws={ws} byId={byId} ui={ui} away={slide.away} onSlid={slide.onEnd} />}
      <RecapDialog panel={panel} />
      <WikiViewer panel={panel} />
      <RecapViewer panel={panel} byId={byId} />
    </div>
  );
}

/** The model an agent runs, short: the one picked, else what its CLI reported running (its
 * default), without the maker's prefix and date ("claude-opus-4-1-20250805" → "opus-4-1"). The
 * mark beside it already says whose. */
export function modelLabel(m: Member) {
  // A worker a run added: what it runs ("sonnet" picked runs "claude-sonnet-5-5").
  const raw = (m.temp_task || m.temp_run ? m.running_model ?? m.model : m.model ?? m.running_model);
  return raw ? raw.replace(/^claude-/, "").replace(/-\d{8}$/, "").replace(/\[1m\]$/, "") : tr("agent.defaultModelShort");
}

/** An agent: its maker's mark (Claude's, or OpenAI's for Codex). Its @name says which one. */
/** `running`: it is working on this (its badge wears a ring; see BrandMark). */
/** `running` blinks it in the sidebar (a ring elsewhere); `bg`, a ring that stays still: its turn is
 *  over, background work it started still runs. */
export function Avatar({ m, size = 26, running = false, bg = false, title }: { m?: Member; size?: number; running?: boolean; bg?: boolean; title?: string }) {
  return <span className="avatar" style={{ width: size, height: size }} title={title}>{m ? <BrandMark kind={m.kind} size={size} running={running} className={bg ? "bg" : undefined} /> : "?"}</span>;
}

/** A ring round its face by how full its context is: yellow from half, red from 80%. */
const ctxRing = (m: Member) => {
  const p = m.context_window ? (m.context_used ?? 0) / m.context_window : 0;
  return p >= 0.8 ? " ctx-hi" : p >= 0.5 ? " ctx-mid" : "";
};

/** Its status as shown: between turns with background work still running, it isn't done, so it
 *  shows as at work (it wakes itself when that work finishes). */
export const shownStatus = (m: Member): Member["status"] => (m.status === "idle" && m.bg_tasks?.length ? "thinking" : m.status);

/** Between turns, with background work it started still running. */
export const inBackground = (m?: Member) => !!m && m.status === "idle" && !!m.bg_tasks?.length;

/** What its background work is, one line each, for a tooltip. */
export const bgList = (m: Member) => [tr("status.background"), ...(m.bg_tasks ?? []).map((b) => `· ${b.description || b.kind}`)].join("\n");

/** Working: answering, starting up or compacting (not waiting for the human, not idle). */
export const isRunning = (m?: Member) => {
  const st = m && shownStatus(m);
  return st === "thinking" || st === "starting" || st === "compacting";
};

/** Centered dialog over the whole app. Closes on ✕, Esc, or a click outside. */
/** `escape: false` keeps Esc for what is inside (a terminal), and a click outside does not close it. */
export function Modal({ title, onClose, children, escape = true }: { title: string; onClose: () => void; children: React.ReactNode; escape?: boolean }) {
  const close = useRef(onClose);
  close.current = onClose;
  const esc = useRef(escape);
  esc.current = escape;
  useEffect(() => {
    const restore = overlay(); // native browser panels would draw on top of it
    const onKey = (e: KeyboardEvent) => {
      // A card floating above it (a todo's, a guidance file's) or an import's confirmation takes Esc first.
      if (e.key === "Escape" && esc.current && !document.querySelector(".todo-card, .lib-confirm-scrim")) {
        e.stopPropagation();
        close.current();
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => {
      window.removeEventListener("keydown", onKey, true);
      restore();
    };
  }, []);
  return createPortal(
    <div className="modal-scrim" onMouseDown={(e) => escape && e.target === e.currentTarget && onClose()}>
      <div className="modal" role="dialog" aria-modal="true" aria-label={title}>
        <button className="modal-x" onClick={onClose} aria-label={tr("common.close")} title={tr("common.close") + "（Esc）"}>
          <Icon name="close" />
        </button>
        {children}
      </div>
    </div>,
    document.body,
  );
}

/** The account an agent runs under, if that account needs logging in again. */
function expiredAccount(m: Member, accounts: Account[]) {
  const a = accounts.find((x) => x.id === (m.account ?? `${m.kind}-default`));
  return a?.expired ? a : undefined;
}

/** The chat's part of its panel header: who is in it, add an agent, the 產出 drawer, what it cost. */
/** The chat's line in its panel's header: 素材 (with how many, and whether there's news), beside the panel's own buttons. */
export function ChatHead({ panel }: { panel: string }) {
  const ws = useWorkspace(panel);
  if (!ws) return <span className="title" />;
  return (
    <span className="title chat-head">
      <RecapStatus panel={panel} />
    </span>
  );
}

/** In the chat's panel header (or the tab bar), left of its split buttons: 素材, an icon only. */
export function ChatHeadButtons({ panel }: { panel: string }) {
  const ws = useWorkspace(panel);
  if (!ws) return null;
  return (
    <MaterialsButton panel={panel} ws={ws} />
  );
}

/** Materials (素材): opens the drawer of what the chat made; a dot when some are new or a run waits. */
function MaterialsButton({ panel, ws }: { panel: string; ws: Workspace }) {
  const ui = useThreadsUI(panel);
  // What the drawer lists that the human hasn't opened it to see yet (their own pictures aside).
  const listed = [ws.threads, (ws.artifacts ?? []).filter((a) => a.kind !== "page"), ws.polls].flatMap((l) => (l ?? []).filter((x) => !x.removed).map((x) => x.id));
  const unseen = useUnseen(`recursion.seen.${panel}`, listed, ui.open);
  // Runs waiting for the human (debates and workflows' runs): said on the button, and a click goes
  // to them (辯論 when a debate waits, else 任務).
  const waiting = (ws.todo_lists ?? []).filter((l) => l.from && needsYou(l));
  const needing = waiting.length;
  const where = waiting.some((l) => l.from?.debate) ? ("debate" as const) : ("todo" as const);
  // Open on 素材 (the drawer shows 檔案 or 素材, one at a time).
  const mine = ui.open && ui.view.kind !== "files";
  return (
    <button
      className={`head-btn${mine ? " on" : ""}`}
      onClick={() => (mine ? closeThreads(panel) : openThreads(panel, { view: { kind: "list" }, msg: null, query: "", ...(needing ? { filter: where } : {}) }))}
      title={tr("outputs.title") + " · " + tr("outputs.buttonHint")}
      aria-label={tr("outputs.title")}
    >
      <Icon name="outputs" size={15} />
      {(unseen > 0 || needing > 0) && <span className={`head-dot${needing ? " warn" : ""}`} title={needing ? tr("run.needCount", { n: needing }) : tr("outputs.new", { n: unseen })} />}
    </button>
  );
}

/** How full an agent's context is (0–1), when known. */
function ctxOf(m: Member): number | undefined {
  const used = m.context_used ?? 0;
  const max = m.context_window ?? 0;
  return !max || (m.context_estimated && !used) ? undefined : Math.min(1, used / max);
}

/** "Context 37%" under an agent's name ("~" while it is an estimate after compacting). */
function ctxText(m: Member): string {
  const p = ctxOf(m);
  return p === undefined ? modelLabel(m) : `Context ${m.context_estimated ? "~" : ""}${Math.round(p * 100)}%`;
}

/** The chat's agents, a row of their own under its header: each one's name and what it's doing
 *  (a click: its card), then how many, add one, and the chat's settings. */
function ChatBar({ panel }: { panel: string }) {
  const ws = useWorkspace(panel);
  const accounts = useAccounts();
  const [setting, setSetting] = useState<false | "settings" | "extensions">(false);
  // One agent's card (its chip), or all of them, under what opened it.
  const [pop, setPop] = useState<{ member: string | null; el: HTMLElement } | null>(null);
  const members = ws?.members ?? [];
  // The empty chat shows the big form instead; otherwise "add" must always be reachable,
  // including when every agent was removed from a chat that has history.
  const empty = !ws || (members.length === 0 && ws.messages.length === 0);
  // Asked from the sidebar: an empty chat already shows the add-agent form, so a second one must
  // not be left waiting to pop up once the first agent is in.
  const emptyNow = useRef(empty);
  emptyNow.current = empty;
  // Its settings and extensions open in its settings window (a sub-window), not a dialog.
  // Adding one: the settings window's page for it (where its "+ Agent" goes), not a dialog.
  useEffect(() => onChatRequest(panel, (what) => (what === "addAgent" ? !emptyNow.current && openSettingsWindow(panel, "add") : openSettingsWindow(panel, what === "extensions" ? "ext" : "chat"))), [panel]);
  const settings = setting && (
    <Modal title={tr("scope.chat")} onClose={() => setSetting(false)}>
      <ChatSettingsForm panel={panel} start={setting || "settings"} onDone={() => setSetting(false)} />
    </Modal>
  );
  // The Claude look adds an agent from a short menu (the kind; the rest as last time), the full form a step further.
  const [quick, setQuick] = useState<HTMLElement | null>(null);
  const addAgent = (e: React.MouseEvent<HTMLElement>) => (document.documentElement.dataset.look === "claude" ? setQuick(quick ? null : e.currentTarget) : openSettingsWindow(panel, "add"));
  // The full form is a page of the chat's settings window, not a dialog of its own.
  const quickMenu = quick && <QuickAdd panel={panel} members={members} anchor={quick} onClose={() => setQuick(null)} onMore={() => (setQuick(null), openSettingsWindow(panel, "add"))} />;
  const addForm = null;
  if (empty)
    return (
      <div className="chat-bar empty">
        <button className="chat-btn chat-quick-add" onClick={addAgent}>
          <Icon name="add" size={13} /> {tr("agent.addShort")}
        </button>
        {quickMenu}
        {addForm}
        {settings}
      </div>
    );
  return (
    <div className="chat-bar">
      <span className="chat-faces">
        {members.map((m) => {
          const gone = expiredAccount(m, accounts);
          return gone ? (
            <button
              key={m.id}
              className="chat-face expired"
              title={tr("acct.expiredMember", { alias: m.alias, name: gone.name })}
              onClick={() => send({ t: "account_login", account: gone.id })}
            >
              <Avatar m={m} size={18} />
              <span className="chat-face-key" aria-hidden="true">
                <Icon name="key" />
              </span>
            </button>
          ) : (
            // Its name and what it's doing; a click shows its card (model, account, context, background work, its menu).
            <button
              key={m.id}
              className={`chat-chip st-${shownStatus(m)}${ctxRing(m)}${m.muted ? " muted" : ""}${pop?.member === m.id ? " on" : ""}`}
              title={`@${m.alias} · ${modelLabel(m)}${m.context_window ? ` · context ${Math.round(((m.context_used ?? 0) / m.context_window) * 100)}%` : ""}${agentState(m) ? ` · ${agentState(m)}` : ""}${m.muted ? `\n${tr("agent.mutedHint")}` : ""}`}
              onClick={(e) => setPop(pop?.member === m.id ? null : { member: m.id, el: e.currentTarget })}
            >
              <Avatar m={m} size={18} />
              <span className="chat-chip-name">@{m.alias}</span>
              {/* A speaker after its name, a click mutes or unmutes it. Muted: it says nothing in the chat and
                  doesn't answer an @ (its workflow tasks go on). */}
              <span
                role="button"
                className="chat-chip-mute"
                title={m.muted ? `${tr("agent.unmute")}（${tr("agent.mutedHint")}）` : tr("agent.mute")}
                aria-label={m.muted ? tr("agent.unmute") : tr("agent.mute")}
                onClick={(e) => (e.stopPropagation(), send({ t: "ws_mute", panel, member: m.id, on: !m.muted }))}
              >
                <Icon name={m.muted ? "muted" : "unmuted"} size={12} />
              </span>
              {agentState(m) && <span className={`chat-chip-st${inBackground(m) ? " bg" : ""}`}>{agentState(m)}</span>}
            </button>
          );
        })}
      </span>
      <span className="chat-bar-acts">
        <button className="chat-btn" onClick={addAgent}>
          <Icon name="add" size={13} /> {tr("agent.addShort")}
        </button>
        <button className={`chat-btn${ws.settings?.rules ? " has-rules" : ""}`} onClick={() => openSettingsWindow(panel)}>
          <Icon name="settings" size={13} /> {tr("chat.settingsShort")}
        </button>
      </span>
      {pop && <AgentsPop anchor={pop.el} panel={panel} members={pop.member ? members.filter((m) => m.id === pop.member) : members} side="below" onClose={() => setPop(null)} />}
      {quickMenu}
      {addForm}
      {settings}
    </div>
  );
}

/** The Claude look's "who is here" in the box, by the send button: faces and "everyone (2) ⌄";
 *  its menu lists the agents (a click: its card, the speaker: mute), adds one, opens the chat's
 *  settings. It stands in for the row of chips under the box. */
function MembersPill({ panel, members }: { panel: string; members: Member[] }) {
  const [menu, setMenu] = useState<HTMLElement | null>(null);
  // One agent's own menu (model, effort, permissions, mute, remove…), beside its row.
  const [agentMenu, setAgentMenu] = useState<{ el: HTMLElement; member: string } | null>(null);
  const [adding, setAdding] = useState<HTMLElement | null>(null);
  const shown = members.filter((m) => !m.temp_run);
  const pill = useRef<HTMLButtonElement>(null);
  const opened = agentMenu && shown.find((m) => m.id === agentMenu.member);

  return (
    <>
      <button ref={pill} className={`cmp-members${menu ? " on" : ""}`} onMouseDown={(e) => e.preventDefault()} onClick={(e) => setMenu(menu ? null : e.currentTarget)} title={tr("agents.title")}>
        <span className="welcome-faces">
          {shown.slice(0, 3).map((m) => (
            <BrandMark key={m.id} kind={m.kind} size={16} />
          ))}
        </span>
        {shown.length ? tr("welcome.everyone", { n: shown.length }) : tr("agent.addShort")}
        <Icon name="dropdown" size={12} />
      </button>
      {/* Both menus stay when the pointer leaves: it goes from one to the other (Esc or a click away closes). */}
      {menu && (
        <FloatMenu anchor={menu} onClose={() => (setMenu(null), setAgentMenu(null))} className="members-menu" stay>
          {shown.map((m) => {
            const busy = shownStatus(m) !== "idle";
            const more = (e: React.MouseEvent<HTMLElement>) => (e.stopPropagation(), setAgentMenu(agentMenu?.member === m.id ? null : { el: e.currentTarget.closest(".members-row") as HTMLElement, member: m.id }));
            return (
              <div key={m.id} role="button" className={`members-row${busy ? " busy" : ""}${m.muted ? " muted" : ""}${agentMenu?.member === m.id ? " on" : ""}`} onClick={() => (setMenu(null), openAgentSettings({ panel, member: m.id }))} onContextMenu={(e) => (e.preventDefault(), more(e))}>
                {/* Its face in a ring of how full its context is; a click on it: its settings. */}
                <RingFace pct={ctxOf(m)} size={34} title={tr("agent.settings")} onClick={(e) => (e.stopPropagation(), setMenu(null), openAgentSettings({ panel, member: m.id }))}>
                  <Avatar m={m} size={24} />
                </RingFace>
                <span className="members-who" title={`@${m.alias} · ${modelLabel(m)}`}>
                  <b>@{m.alias}</b>
                  <small>{busy ? agentState(m) : ctxText(m)}</small>
                </span>
                {/* Compact its conversation (shown on hover; not while it works or before it has one). */}
                <button className="members-btn members-compact" disabled={busy || !m.cli_session_id} title={tr("agent.compactHint")} aria-label={tr("agent.compact")} onClick={(e) => (e.stopPropagation(), send({ t: "ws_compact", panel, member: m.id }))}>
                  <Icon name="zoomOut" size={15} />
                </button>
                {/* Working: stop just this one (Esc stops them all); resting: mute it. */}
                {busy ? (
                  <button className="members-btn members-stop" title={tr("agent.stopHint", { alias: m.alias })} aria-label={tr("agent.stop", { alias: m.alias })} onClick={(e) => (e.stopPropagation(), send({ t: "ws_stop_agent", panel, member: m.id }))}>
                    <Icon name="stop" size={12} />
                  </button>
                ) : (
                  <button className={`members-btn${m.muted ? " on" : ""}`} title={m.muted ? tr("agent.unmute") : `${tr("agent.mute")}（${tr("agent.mutedHint")}）`} aria-label={m.muted ? tr("agent.unmute") : tr("agent.mute")} onClick={(e) => (e.stopPropagation(), send({ t: "ws_mute", panel, member: m.id, on: !m.muted }))}>
                    <Icon name={m.muted ? "muted" : "unmuted"} size={15} />
                  </button>
                )}
                {/* Out of the chat in one click, the menu staying open for the next one. */}
                <button className="members-btn" title={tr("agent.remove", { alias: m.alias })} aria-label={tr("agent.remove", { alias: m.alias })} onClick={(e) => (e.stopPropagation(), setAgentMenu(null), send({ t: "ws_remove_agent", panel, member: m.id }))}>
                  <Icon name="close" size={15} />
                </button>
              </div>
            );
          })}
          {shown.length > 0 && <div className="menu-sep" />}
          <button onClick={() => (setMenu(null), setAdding(pill.current))}>
            <Icon name="add" size={14} /> {tr("agent.addShort")}
          </button>
          <button onClick={() => (setMenu(null), requestChatSettings(panel))}>
            <Icon name="settings" size={14} /> {tr("chat.settingsShort")}
          </button>
        </FloatMenu>
      )}
      {menu && opened && (
        <FloatMenu anchor={agentMenu!.el} onClose={() => setAgentMenu(null)} className="members-agent-menu" stay>
          <AgentMenuItems panel={panel} m={opened} close={() => setAgentMenu(null)} />
        </FloatMenu>
      )}
      {adding && <QuickAdd panel={panel} members={members} anchor={adding} stay onClose={() => setAdding(null)} onMore={() => (setAdding(null), openSettingsWindow(panel, "add"))} />}
    </>
  );
}

/** The Claude look's new chat: one small card, as Claude's app starts a session: the chat's name
 *  to type, then who to bring in (a click, the rest as last time). Its model and permissions are on
 *  the agent's chip once it is in; the full form is under "More options…". */
function NewChatCard({ panel }: { panel: string }) {
  const { state } = useSnapshot();
  const [pick, setPick] = useState<HTMLElement | null>(null);
  const ws = useWorkspace(panel);
  const members = (ws?.members ?? []).filter((m) => !m.temp_run);
  const title = state?.panels[panel]?.title ?? "";
  return (
    <div className="new-chat-card">
      <label className="ncc-row">
        <Icon name="chat" size={15} />
        <input
          defaultValue={title}
          placeholder={tr("chat.namePlaceholder")}
          onBlur={(e) => {
            const v = e.target.value.trim();
            if (v && v !== title) send({ t: "panel_rename", panel, name: v });
          }}
          onKeyDown={(e) => {
            if (e.nativeEvent.isComposing || e.keyCode === 229) return;
            if (e.key === "Enter") (e.preventDefault(), e.currentTarget.blur());
          }}
        />
      </label>
      {/* Who is in: one chip each (✕ takes it out), then ＋ for one more; none yet: "Choose agents ⌄". */}
      <div className="ncc-row ncc-agents">
        <Icon name="agents" size={15} />
        {members.map((m) => (
          <span key={m.id} className="ncc-chip">
            <Avatar m={m} size={16} /> @{m.alias}
            <button onClick={() => send({ t: "ws_remove_agent", panel, member: m.id })} title={tr("common.remove")} aria-label={tr("common.remove")}>
              <Icon name="close" size={11} />
            </button>
          </span>
        ))}
        <button className={`ncc-pick${pick ? " on" : ""}${members.length ? " more" : ""}`} onClick={(e) => setPick(pick ? null : e.currentTarget)} title={tr("agent.addShort")}>
          {members.length ? <Icon name="add" size={14} /> : <>{tr("chat.pickAgent")} <Icon name="dropdown" size={13} /></>}
        </button>
      </div>
      {pick && <QuickAdd panel={panel} members={members} anchor={pick} stay onClose={() => setPick(null)} onMore={() => (setPick(null), openSettingsWindow(panel, "add"))} />}
    </div>
  );
}

/** Add an agent in one click: pick Claude, Codex or a local model; its name, account, model and
 *  permissions are as last time (changed after from its chip). "More options…" opens the form. */
function QuickAdd({ panel, members, anchor, stay, onClose, onMore }: { panel: string; members: Member[]; anchor: HTMLElement; /** Stays open to add more. */ stay?: boolean; onClose: () => void; onMore: () => void }) {
  const accounts = useAllAccounts();
  const d = lastAgent();
  const add = (kind: AgentKind) => {
    const account = accounts.find((a) => a.kind === kind && a.logged_in) ?? accounts.find((a) => a.kind === kind);
    if (!account) return;
    const base = kind === "acp" ? "local" : kind;
    const taken = members.map((m) => m.alias.toLowerCase());
    let alias = base;
    for (let i = 2; taken.includes(alias); i++) alias = base + i;
    const model = (kind === "claude" ? d.claude_model : kind === "codex" ? d.codex_model : undefined) ?? null;
    send({ t: "ws_add_agent", panel, kind, alias, model, account: account.id, mode: d.mode ?? "edits" });
    if (!stay) onClose();
  };
  return (
    <FloatMenu anchor={anchor} onClose={onClose} className="quick-add">
      {(["claude", "codex"] as AgentKind[]).map((k) => {
        const has = accounts.some((a) => a.kind === k);
        return (
          <button key={k} disabled={!has} onClick={() => add(k)} title={has ? undefined : tr("agent.noAccountOfKind", { name: KIND_NAME[k] })}>
            <BrandMark kind={k} size={16} /> {KIND_NAME[k]}
          </button>
        );
      })}
      {/* A local model needs its server's model picked: the form. */}
      <button onClick={onMore}>
        <Icon name="more" size={15} /> {tr("agent.moreOptions")}
      </button>
    </FloatMenu>
  );
}

const KIND_INFO: Record<AgentKind, { vendor: string; hint: string }> = {
  claude: { vendor: "Anthropic", get hint() { return tr("agent.kindHint", { cli: "claude" }); } },
  codex: { vendor: "OpenAI", get hint() { return tr("agent.kindHint", { cli: "codex" }); } },
  // Recursion's built-in agent on a local model server (an account, set up in Settings).
  acp: { vendor: "MLX · Ollama", get hint() { return tr("agent.localHint"); } },
};

// The add-agent form starts from what was picked the last time (kind, model per kind, mode).
const LAST_AGENT = "recursion.lastAgent";
function lastAgent(): AgentDefaults {
  try {
    return JSON.parse(localStorage.getItem(LAST_AGENT) ?? "{}") ?? {};
  } catch {
    return {};
  }
}
function rememberAgent(kind: AgentKind, model: string, mode: PermMode) {
  const d = { ...lastAgent(), kind, mode, [kind === "claude" ? "claude_model" : "codex_model"]: model || undefined };
  try {
    localStorage.setItem(LAST_AGENT, JSON.stringify(d));
  } catch {}
}

/** What adding an agent takes (the kind, its name, account, model and permissions, and the chat it
 * joins), kept as it is picked; `submit` adds it. The form below and the settings window's page share it. */
export function useAddAgent(panel: string) {
  // Any chat of this session can be the target; the one it was opened from is the default.
  const { state } = useSnapshot();
  const [defaults] = useState(lastAgent);
  const defaultModel = (k: AgentKind) => (k === "claude" ? defaults.claude_model : defaults.codex_model) ?? "";
  const [kind, setKind] = useState<AgentKind>(defaults.kind ?? "claude");
  const chats = useMemo(() => {
    const s = state?.sessions.find((x) => x.windows.some((w) => leaves(w.root).includes(panel)));
    return s && state ? chatsOf(s, state) : [];
  }, [state, panel]);
  const [target, setTarget] = useState(panel);
  const roster = useRoster(chats.map((c) => c.panel).join(","));
  const free = (kind: string, chat = target) => {
    // The built-in agent goes by @local, not the protocol it speaks.
    const base = kind === "acp" ? "local" : kind;
    const taken = (roster[chat] ?? []).map((m) => m.alias.toLowerCase());
    if (!taken.includes(base)) return base;
    for (let i = 2; ; i++) if (!taken.includes(base + i)) return base + i;
  };
  const [alias, setAlias] = useState(free(kind));
  const [touched, setTouched] = useState(false);
  // The member list may arrive after the form opens: keep the suggested alias free of clashes.
  const takenKey = (roster[target] ?? []).map((m) => m.alias).join(",");
  useEffect(() => {
    if (!touched) setAlias(free(kind));
  }, [takenKey]);
  const [model, setModel] = useState(defaultModel(kind));
  const [mode, setMode] = useState<PermMode>(defaults.mode ?? "edits");
  const allAccounts = useAllAccounts();
  const accounts = allAccounts.filter((a) => a.kind === kind && (kind !== "acp" || !!a.url));
  // A kind with no account in Recursion can't be added: its card is greyed out, and the form
  // starts on the other kind if that one has an account.
  const usable = (k: AgentKind) => allAccounts.some((a) => a.kind === k && (k !== "acp" || !!a.url));
  useEffect(() => {
    const other = (["claude", "codex", "acp"] as AgentKind[]).find(usable);
    if (allAccounts.length && !usable(kind) && other) {
      setKind(other);
      setModel(other === "acp" ? "" : defaultModel(other));
      if (!touched) setAlias(free(other));
    }
  }, [allAccounts.length]);
  const [account, setAccount] = useState("");
  const pickedAccount = accounts.find((a) => a.id === account) ?? accounts.find((a) => a.logged_in) ?? accounts[0];
  const list = useModels(kind);
  // A local server's own models: asked of the server picked.
  const served = useServerModels(kind === "acp" ? pickedAccount?.id ?? null : null);
  const servedModel = model || served?.models.find((m) => m.loaded)?.id || served?.models[0]?.id || "";
  const options = list.models.length ? list.models : [{ value: "", label: tr("agent.defaultModel"), description: "" }];
  const picked = options.find((m) => m.value === model);
  const submit = (onDone?: () => void) => {
      if (!pickedAccount) return;
      if (kind === "acp") {
        if (!servedModel) return;
        send({ t: "ws_add_agent", panel: target, kind, alias, model: servedModel, account: pickedAccount.id, mode });
        if (target !== panel) send({ t: "panel_focus", panel: target });
        onDone?.();
        return;
      }
      send({ t: "ws_add_agent", panel: target, kind, alias, model: model || null, account: pickedAccount.id, mode });
      rememberAgent(kind, model, mode);
      if (target !== panel) send({ t: "panel_focus", panel: target });
      onDone?.();
  };
  const changeKind = (k: AgentKind) => {
    setKind(k);
    setModel(k === "acp" ? "" : defaultModel(k));
    setAccount("");
    if (!touched) setAlias(free(k));
  };
  const changeTarget = (c: string) => {
    setTarget(c);
    if (!touched) setAlias(free(kind, c));
  };
  const ready = !!alias.trim() && !!pickedAccount && !(kind === "acp" && !servedModel);
  return { state, chats, target, changeTarget, roster, kind, changeKind, usable, alias, setAlias, setTouched, model, setModel, mode, setMode, accounts, account, setAccount, pickedAccount, list, served, servedModel, options, picked, submit, ready };
}

export function AddAgent({ panel, big, embedded, onDone }: { panel: string; big?: boolean; /** In the settings window: under its tabs, no title of its own. */ embedded?: boolean; onDone?: () => void }) {
  const { state, chats, target, changeTarget, roster, kind, changeKind, usable, alias, setAlias, setTouched, model, setModel, mode, setMode, accounts, pickedAccount, setAccount, list, served, servedModel, options, picked, submit } = useAddAgent(panel);
  const id = `${panel}${big ? "-big" : "-pop"}`;
  return (
    <form
      className={`add-card${big ? " big" : ""}${embedded ? " embedded" : ""}`}
      onSubmit={(e) => {
        e.preventDefault();
        submit(onDone);
      }}
    >
      {!embedded && <div className="add-head">
        {/* The new chat's own page: its name first, to type over, then who to bring in. */}
        {big && (
          <input
            className="add-chat-name"
            defaultValue={state?.panels[panel]?.title ?? ""}
            placeholder={tr("chat.namePlaceholder")}
            aria-label={tr("chat.namePlaceholder")}
            onBlur={(e) => {
              const v = e.target.value.trim();
              if (v && v !== state?.panels[panel]?.title) send({ t: "panel_rename", panel, name: v });
            }}
            onKeyDown={(e) => {
              if (e.nativeEvent.isComposing || e.keyCode === 229) return;
              if (e.key === "Enter") (e.preventDefault(), e.currentTarget.blur());
            }}
          />
        )}
        <h3>{big ? tr("chat.noMembers") : tr("agent.new")}</h3>
        {big && <p>{tr("chat.noMembersHint")}</p>}
      </div>}
      {chats.length > 1 && !big && (
        <div className="field">
          <label htmlFor={`chat-${id}`}>{tr("agent.whichChat")}</label>
          <div className="select-wrap">
            <select
              id={`chat-${id}`}
              value={target}
              onChange={(e) => changeTarget(e.target.value)}
            >
              {chats.map((c) => (
                <option key={c.panel} value={c.panel}>
                  {c.label}
                  {(roster[c.panel] ?? []).length ? `：${roster[c.panel].map((m) => `@${m.alias}`).join(" ")}` : tr("chat.nobodyYet")}
                </option>
              ))}
            </select>
            <span className="chev" aria-hidden="true">
              <Icon name="dropdown" size={14} />
            </span>
          </div>
        </div>
      )}
      <div className="kind-cards" role="radiogroup" aria-label={tr("agent.kind")}>
        {(["claude", "codex", "acp"] as AgentKind[]).map((k) => (
          <button
            key={k}
            type="button"
            role="radio"
            aria-checked={kind === k}
            className={`kind-card${kind === k ? " on" : ""}`}
            disabled={!usable(k)}
            title={usable(k) ? undefined : tr("agent.noAccountOfKind", { name: KIND_NAME[k] })}
            onClick={() => changeKind(k)}
          >
            <BrandMark kind={k} size={30} />
            <span className="kind-text">
              <b>{KIND_NAME[k]}</b>
              <span>{usable(k) ? KIND_INFO[k].vendor : tr("agent.noAccount")}</span>
            </span>
            <span className="kind-check" aria-hidden="true">
              <Icon name="check" />
            </span>
          </button>
        ))}
      </div>
      <div className="field">
        <label htmlFor={`alias-${id}`}>{tr("agent.alias")}</label>
        <div className="input-wrap">
          <span className="at">@</span>
          <input
            id={`alias-${id}`}
            value={alias}
            onChange={(e) => (setAlias(e.target.value), setTouched(true))}
            spellCheck={false}
            autoComplete="off"
            autoFocus={!big}
          />
        </div>
      </div>
      {kind !== "acp" && accounts.length === 0 && (
        <div className="field">
          <span className="field-hint warn">
            {tr("acct.noneOfKind", { name: kind === "claude" ? "Claude" : "Codex" })}{" "}
            <button type="button" className="link" onClick={() => openSettings("accounts")}>
              {tr("acct.addOne")}
            </button>
          </span>
        </div>
      )}
      {(accounts.length > 1 || (kind === "acp" && accounts.length > 0)) && (
        <div className="field">
          <label htmlFor={`account-${id}`}>{kind === "acp" ? tr("server.one") : tr("settings.accounts")}</label>
          <div className="select-wrap">
            <select id={`account-${id}`} value={pickedAccount?.id ?? ""} onChange={(e) => setAccount(e.target.value)}>
              {accounts.map((a) => (
                <option key={a.id} value={a.id}>
                  {accountLabel(a)}
                  {a.email && a.email !== accountLabel(a) ? ` · ${a.email}` : ""}
                  {accountTag(a, accounts) && ` · ${accountTag(a, accounts)}`}
                  {!a.logged_in ? tr(a.kind === "acp" ? "server.downParen" : "acct.notLoggedInParen") : a.expired ? tr("acct.expiredParen") : ""}
                </option>
              ))}
            </select>
            <span className="chev" aria-hidden="true">
              <Icon name="dropdown" size={14} />
            </span>
          </div>
          {pickedAccount && !pickedAccount.logged_in && kind !== "acp" && <span className="field-hint warn">{tr("acct.loginFirst")}</span>}
          {pickedAccount?.logged_in && pickedAccount.expired && <span className="field-hint warn">{tr("acct.expired")}</span>}
        </div>
      )}
      {kind === "acp" ? (
        <div className="field">
          <label htmlFor={`model-${id}`}>{tr("agent.model")}</label>
          <div className="select-wrap">
            <select id={`model-${id}`} value={servedModel} onChange={(e) => setModel(e.target.value)} disabled={!served?.models.length}>
              {!served?.models.length && <option value="">{served?.loading ? tr("server.asking") : tr("server.noModels")}</option>}
              {served?.models.map((m) => (
                <option key={m.id} value={m.id}>
                  {m.id}
                  {m.loaded ? ` · ${tr("server.loaded")}` : m.size ? ` · ${(m.size / 1e9).toFixed(0)} GB` : ""}
                </option>
              ))}
            </select>
            <span className="chev" aria-hidden="true">
              <Icon name="dropdown" size={14} />
            </span>
          </div>
          <span className={`field-hint${served?.error ? " warn" : ""}`}>
            {served?.error ?? (served?.models.find((m) => m.id === servedModel)?.loaded === false ? tr("server.notLoaded") : tr("server.readOnly"))}
          </span>
        </div>
      ) : (
      <div className="field">
        <div className="field-label-row">
          <label htmlFor={`model-${id}`}>{tr("agent.model")}</label>
          <ModelRefresh kind={kind} />
        </div>
        <div className="select-wrap">
          <select id={`model-${id}`} value={model} onChange={(e) => setModel(e.target.value)}>
            {options.map((m) => (
              <option key={m.value} value={m.value} title={m.description}>
                {m.label}
              </option>
            ))}
          </select>
          <span className="chev" aria-hidden="true">
            <Icon name="dropdown" size={14} />
          </span>
        </div>
        <span className="field-hint">
          {list.loading ? tr("agent.modelsLoading", { kind: KIND_NAME[kind] }) : list.error ? tr("agent.modelsError", { error: list.error }) : picked?.description}
        </span>
      </div>
      )}
      <div className="field">
        <span className="field-label" id={`mode-${id}`}>
          {tr("perm.title")}
        </span>
        <div className="mode-seg" role="radiogroup" aria-labelledby={`mode-${id}`}>
          {PERM_MODES.map((p) => (
            <button key={p.id} type="button" role="radio" aria-checked={mode === p.id} className={`${mode === p.id ? "on" : ""} m-${p.id}`} onClick={() => setMode(p.id)}>
              <Icon name={p.id} size={13} /> {p.label}
            </button>
          ))}
        </div>
        <span className={`field-hint${mode === "auto" ? " warn" : ""}`}>{PERM_MODES.find((p) => p.id === mode)?.hint}</span>
      </div>
      <button className="add-submit" type="submit" disabled={!alias.trim() || !pickedAccount || (kind === "acp" && !servedModel)}>
        {tr("agent.join", { alias: alias.trim() || "…" })}
      </button>
      <p className="add-hint">{KIND_INFO[kind].hint}</p>
    </form>
  );
}

/** Code selected in the editor, sent with a message: a tag; open, its lines. */
function SelTag({ sel }: { sel: CodeSel }) {
  const [open, setOpen] = useState(false);
  const n = sel.to - sel.from + 1;
  return (
    <div className={`sel-tag${open ? " open" : ""}`}>
      <button className="loc-tag" data-path={sel.file} data-line={sel.from} onClick={() => setOpen(!open)} title={`${open ? tr("editorSel.hide") : tr("editorSel.show")} · ${tr("loc.hint")}`}>
        <Icon name="code" size={13} />
        <b>{selWhere(sel)}</b>
        <span className="dim">{tr("editorSel.n", { n })}</span>
        <Icon name={open ? "dropdown" : "expand"} size={12} />
      </button>
      {open && <pre>{sel.text}</pre>}
    </div>
  );
}

/** What can be asked of the agents from the composer's menu (said to them with the message). */
const ASKS: { id: Ask; icon: IconName; label: string; hint: string }[] = [
  { id: "doc", icon: "doc", get label() { return tr("ask.doc"); }, get hint() { return tr("ask.docHint"); } },
  { id: "todo", icon: "todo", get label() { return tr("ask.todo"); }, get hint() { return tr("ask.todoHint"); } },
  { id: "workflow", icon: "workflow", get label() { return tr("ask.workflow"); }, get hint() { return tr("ask.workflowHint"); } },
  // Answered in the chat as an OpenUI card: options to pick from, or how something will look.
  { id: "pick", icon: "poll", get label() { return tr("ask.pick"); }, get hint() { return tr("ask.pickHint"); } },
  { id: "show", icon: "preview", get label() { return tr("ask.show"); }, get hint() { return tr("ask.showHint"); } },
];
// A plan is one kind or the other: asking for one takes the other back.
const OTHER_PLAN: Partial<Record<Ask, Ask>> = { todo: "workflow", workflow: "todo" };

/** One of them on a message (or, with `onRemove`, in the composer). */
/** The Skill picked for a message, in the composer (removable) and on the sent bubble. */
function SkillChip({ name, onRemove }: { name: string; onRemove?: () => void }) {
  return (
    <span className="ask-chip" title={tr("skill.button")}>
      <Icon name="skill" size={12} />→ {tr("skill.chip", { name })}
      {onRemove && (
        <button onClick={onRemove} aria-label={tr("skill.remove", { name })}>
          <Icon name="close" />
        </button>
      )}
    </span>
  );
}

function AskChip({ a, onRemove }: { a: Ask; onRemove?: () => void }) {
  const it = ASKS.find((x) => x.id === a);
  if (!it) return null;
  return (
    <span className="ask-chip" title={it.hint}>
      <Icon name={it.icon} size={12} />→ {it.label}
      {onRemove && (
        <button onClick={onRemove} aria-label={tr("ask.remove", { what: it.label })}>
          <Icon name="close" />
        </button>
      )}
    </span>
  );
}

/** The message a reply answers, quoted at the top of the reply's bubble; click to go to it. */
function ReplyQuote({ panel, r, byId }: { panel: string; r: NonNullable<Msg["reply_to"]>; byId: Map<string, Member> }) {
  // A reply to a document's card: the daemon quotes it for the agents as [document "title", id …].
  const doc = /^\[document "(.*)", id [\w-]+\]$/.exec(r.text)?.[1];
  return (
    <button className="reply-quote" onClick={() => showInChat(r.msg, panel)} title={tr("reply.jumpToOriginal")}>
      <span className="reply-who">{authorName(r.from, byId)}</span>
      <span className="reply-text">
        {doc ? (
          <>
            <Icon name="doc" size={12} /> {doc}
            {r.quote && <q>{excerpt(r.quote)}</q>}
          </>
        ) : r.quote ? (
          <q>{excerpt(r.quote)}</q>
        ) : (
          // An OpenUI card's source isn't for reading: its title stands for it.
          excerpt(r.text.replace(/```openui[^\n]*\n([\s\S]*?)(```|$)/g, (_, body: string) => /\("([^"]*)"/.exec(body)?.[1] ?? "").trim() || r.text)
        )}
      </span>
    </button>
  );
}

/** A member's to-do card in its turn still going: the last one it wrote, with no turn of its
 *  after it. */
function liveTodo(messages: Msg[], member: Member): (Msg & { kind: "todo" }) | null {
  if (member.status === "idle") return null;
  for (let i = messages.length - 1; i >= 0; i--) {
    const m = messages[i];
    if (m.from !== member.id) continue;
    if (m.kind === "todo") return m;
    if (m.turn) return null;
  }
  return null;
}

/** The step it is on, and which of how many. */
function todoNow(m: Msg & { kind: "todo" }) {
  const i = m.todos.findIndex((t) => t.state === "doing");
  return i < 0 ? null : { text: m.todos[i].text, n: i + 1, of: m.todos.length };
}

/** What an agent means to do in its turn (its to-do list, ticked off as it goes). While it works:
 *  the step it is on and the next two; the rest, done ones too, behind "To-do d / n". When the
 *  turn is over, only that line (stopped, if it ended with steps left). */
function TodoPlan({ panel, m }: { panel: string; m: Msg & { kind: "todo" } }) {
  const ws = useWorkspace(panel);
  const who = ws?.members.find((x) => x.id === m.from);
  const live = !!ws && !!who && liveTodo(ws.messages, who)?.id === m.id;
  const [open, setOpen] = useState(false);
  const done = m.todos.filter((t) => t.state === "done").length;
  const stopped = !live && done < m.todos.length;
  // From the step it is on (an agent may skip ahead, leaving earlier ones not done), else the
  // first not done.
  const doing = m.todos.findIndex((t) => t.state === "doing");
  const first = doing >= 0 ? doing : m.todos.findIndex((t) => t.state !== "done");
  const shown = open ? m.todos : live && first >= 0 ? m.todos.slice(first, first + 3) : [];
  return (
    <div className={`m-todo${live ? " live" : ""}`}>
      <button className="m-todo-head" onClick={() => setOpen((v) => !v)} aria-expanded={open}>
        <span className="tool-ic"><Icon name={open ? "dropdown" : "expand"} size={12} /></span>
        {tr("todo.head", { done, n: m.todos.length })}
        {stopped && <span className="dim"> · {tr("todo.stopped")}</span>}
      </button>
      {shown.map((t, i) => (
        <div key={i} className={`m-todo-step st-${t.state}`}>
          <span className="m-todo-mark" />
          {t.text}
        </div>
      ))}
    </div>
  );
}

/** Its words without markdown's marks, on one line. */
function plainLine(s: string) {
  return s.replace(/\*\*|__|`/g, "").replace(/\s+/g, " ").trim();
}

/** What an agent thought in its turn, as one line under its name. While it thinks: the newest
 *  paragraph of its summary, the line refreshed as it comes. Between stretches, while the turn
 *  goes on: the last one, dimmed. Once the turn is over: how many stretches and how long. A
 *  click opens them all, each with the tool call that came after it. */
function ThinkLine({ panel, m, tools }: { panel: string; m: Msg & { kind: "think" }; tools: ToolMsg[] }) {
  const ws = useWorkspace(panel);
  const who = ws?.members.find((x) => x.id === m.from);
  const [open, setOpen] = useState(false);
  const steps = m.steps.filter((s) => s.text.trim());
  if (!steps.length) return null;
  // Its turn still going: no newer turn of its after this card.
  const going = !!ws && !!who && who.status !== "idle" && (() => {
    for (let i = ws.messages.length - 1; i >= 0; i--) {
      const x = ws.messages[i];
      if (x.from !== m.from) continue;
      if (x.id === m.id) return true;
      if (x.turn) return false;
    }
    return false;
  })();
  const live = !!m.live && going;
  const paras = steps[steps.length - 1].text.split(/\n\s*\n/).map(plainLine).filter(Boolean);
  const now = paras[paras.length - 1] ?? "";
  const secs = Math.max(1, Math.round(steps.reduce((n, s) => n + ((s.end ?? Date.now()) - s.start), 0) / 1000));
  // The tool call that came after each stretch (before the next one began).
  const after = (i: number) => {
    const s = steps[i];
    const until = steps[i + 1]?.start ?? Infinity;
    return tools.find((t) => t.ts >= (s.end ?? s.start) && t.ts < until);
  };
  return (
    <div className={`m-think${live ? " live" : ""}${open ? " open" : ""}`}>
      <button className="m-think-head" onClick={() => setOpen((v) => !v)} aria-expanded={open}>
        <span className="tool-ic"><Icon name={open ? "dropdown" : "expand"} size={12} /></span>
        {live ? (
          <span className="m-think-now">{tr("think.now")}</span>
        ) : (
          <span>{tr("think.done", { n: steps.length, s: secs })}</span>
        )}
        {!open && (live || going) && now && <span className="m-think-text">{now}</span>}
      </button>
      {open && (
        <div className="m-think-steps">
          {steps.map((s, i) => {
            const t = after(i);
            return (
              <div key={s.start} className="m-think-step">
                <div className="md" dangerouslySetInnerHTML={{ __html: renderMarkdown(s.text, {}) }} />
                {t && (
                  <div className="m-think-then">
                    → <b>{toolName(t.name)}</b> {t.summary && <span className="m-tool-sum">{t.summary}</span>}
                  </div>
                )}
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}

/** The parts of a message the human had translated, each under it: what was picked, its
 *  translation (or that it is being made, or why it failed), and ✕ to take it away. */
function Translations({ panel, m }: { panel: string; m: Msg }) {
  if (!m.translations?.length) return null;
  return (
    <div className="m-trans-list">
      {m.translations.map((x) => (
        <div key={x.quote} className={`m-trans${x.failed ? " failed" : ""}`}>
          <Icon name="translate" size={12} />
          <div className="m-trans-body">
            {x.quote.length < (m.kind === "text" ? m.text.trim().length : Infinity) && <div className="m-trans-quote">{x.quote}</div>}
            {x.text ? (
              <div className="md" dangerouslySetInnerHTML={{ __html: renderMarkdown(x.text, {}) }} />
            ) : (
              <span className="m-trans-making">{tr("translate.making")}</span>
            )}
          </div>
          {x.failed && (
            <button className="m-trans-btn" onClick={() => send({ t: "ws_translate", panel, msg: m.id, quote: x.quote })} title={tr("translate.retry")}>
              <Icon name="reload" size={12} />
            </button>
          )}
          <button className="m-trans-btn" onClick={() => send({ t: "ws_untranslate", panel, msg: m.id, quote: x.quote })} title={tr("translate.remove")} aria-label={tr("translate.remove")}>
            <Icon name="close" size={12} />
          </button>
        </div>
      ))}
    </div>
  );
}

/** Everyone still working, on one line above the chat box (so scrolling up never hides it),
 *  grouped by what they are doing; one with a to-do list says the step it is on instead. */
function BusyLine({ busy, messages }: { busy: Member[]; messages: Msg[] }) {
  if (!busy.length) return null;
  const now = new Map(busy.flatMap((b) => {
    const todo = !inBackground(b) && liveTodo(messages, b);
    const step = todo && todoNow(todo);
    return step ? [[b.id, step] as const] : [];
  }));
  const rest = busy.filter((b) => !now.has(b.id));
  return (
    <div className="ws-busy-row">
      <span className="ws-busy-faces">
        {busy.map((b) => (
          <Avatar key={b.id} m={b} size={18} bg={inBackground(b)} />
        ))}
      </span>
      <span className="ws-busy">
        {[...now].map(([id, step], i) => (
          <span key={id} className="ws-busy-now">
            {i > 0 && " · "}
            {tr("todo.busy", { who: `@${busy.find((b) => b.id === id)!.alias}`, step: step.text, n: step.n, of: step.of })}
          </span>
        ))}
        {[...new Set(rest.filter((b) => !inBackground(b)).map(shownStatus))].map((st, i) => (
          <span key={st}>
            {(i > 0 || now.size > 0) && " · "}
            {rest
              .filter((b) => !inBackground(b) && shownStatus(b) === st)
              .map((b) => `@${b.alias}`)
              .join(tr("common.listSep"))}{" "}
            {STATUS_LABEL[st]}…
          </span>
        ))}
        {/* Background work is one group like the others; what each runs is in its tooltip. */}
        {busy.some(inBackground) && (
          <span title={busy.filter(inBackground).map((b) => `@${b.alias}\n${(b.bg_tasks ?? []).map((t) => `· ${t.description || t.kind}`).join("\n")}`).join("\n\n")}>
            {busy.some((o) => !inBackground(o)) && " · "}
            {busy
              .filter(inBackground)
              .map((b) => `@${b.alias}`)
              .join(tr("common.listSep"))}{" "}
            {tr("status.background")}…
          </span>
        )}
      </span>
      <span className="dim">{tr("chat.escStops")}</span>
    </div>
  );
}

/** Whether a document is a diagram (the chat card says so). */
function useIsDiagram(doc: string | null) {
  const { state } = useSnapshot();
  return !!doc && !!state?.sessions.some((s) => s.docs?.some((d) => d.id === doc && d.kind === "diagram"));
}

// Quotes on their way into a chat's box (from the menus, or a document's page), the selected
// part or the whole message: the composer writes each one in at its caret, so one message can
// answer several. Outside React: the menus give them, the composer takes them.
type QuoteAsk = { msg: string; quote: string; doubt?: boolean };
const quoteTakers = new Map<string, (q: QuoteAsk) => void>();
const quoteWaiting = new Map<string, QuoteAsk[]>();
function quoteInBox(panel: string, msg: string, quote = "", doubt = false) {
  const take = quoteTakers.get(panel);
  if (take) take({ msg, quote, doubt });
  else quoteWaiting.set(panel, [...(quoteWaiting.get(panel) ?? []), { msg, quote, doubt }]);
}
function takeQuotes(panel: string, take: (q: QuoteAsk) => void) {
  quoteTakers.set(panel, take);
  for (const q of quoteWaiting.get(panel) ?? []) take(q);
  quoteWaiting.delete(panel);
  return () => {
    if (quoteTakers.get(panel) === take) quoteTakers.delete(panel);
  };
}
/** Answer a part of a chat's document (picked in its page): the part quoted in that chat's box,
 *  under the document's card. False when the chat has no card for it. */
export function replyToDocPart(panel: string, messages: Msg[], doc: string, quote: string) {
  const card = [...messages].reverse().find((m) => m.kind === "doc" && m.doc === doc);
  if (!card) return false;
  quoteInBox(panel, card.id, quote);
  return true;
}
/** A message quoted in the box, as Markdown: `> ↩#12 @who` (the daemon reads the number), then
 *  the words picked in it, cut short. The whole message: just that line, a label; the number is
 *  enough for the agents to know which, and a long message copied in would bury the answer. */
const QUOTE_MAX = 300;
function quoteBlock(m: Msg, quote: string, byId: Map<string, Member>): string {
  const head = m.kind === "doc" ? `↩#${m.seq} ${tr("quote.doc", { title: m.title })}` : `↩#${m.seq} ${authorName(m.from, byId)}`;
  const words = clip(quote.trim(), QUOTE_MAX);
  return [head, ...(words ? words.split("\n") : [])].map((l) => (l.trim() ? `> ${l}` : ">")).join("\n");
}
/** A picture, video or sound, by its name. */
const isMediaPath = (p: string) => /\.(png|jpe?g|gif|webp|svg|avif|bmp|heic|mp4|webm|mov|m4v|mp3|m4a|wav|ogg|oga|opus|flac|aac)$/i.test(p);
/** A draft without its quoted lines: an @name in a quote is not the human calling them. */
const withoutQuotes = (text: string) => outsideCode(text, (t) => t.split("\n").filter((l) => !/^\s*>/.test(l)).join("\n"));
const clip = (t: string, n: number) => (t.length > n ? t.slice(0, n - 1) + "…" : t);
/** The messages a draft quotes (its `> ↩#12` lines), by number. */
const quotedSeqs = (text: string) => [...text.replace(/```[\s\S]*?(?:```|$)/g, "").matchAll(/^\s*>\s*↩#(\d+)/gm)].map((x) => Number(x[1]));
/** `f` on the text outside its ``` blocks, the blocks kept as they are. */
function outsideCode(text: string, f: (t: string) => string): string {
  return text
    .split(/(```[\s\S]*?(?:```|$))/)
    .map((part, i) => (i % 2 ? part : f(part)))
    .join("");
}

// Rewind mode: the human's message the chat will start again from, per chat. Nothing is deleted
// until the new text is sent.
let rewinding: Record<string, string | null> = {};
const rewindSubs = new Set<() => void>();
function setRewinding(panel: string, msg: string | null) {
  rewinding = { ...rewinding, [panel]: msg };
  rewindSubs.forEach((f) => f());
}
function useRewinding(panel: string) {
  return useSyncExternalStore(
    (f) => (rewindSubs.add(f), () => rewindSubs.delete(f)),
    () => rewinding[panel] ?? null,
  );
}

/** Who wrote a message, as shown above a reply. */
const authorName = (from: string, byId: Map<string, Member>) => (from === "you" ? tr("common.you") : "@" + (byId.get(from)?.alias ?? tr("agent.gone")));
/** One line of a message's text for a reply preview. */
const excerpt = (text: string) => text.replace(/[#>*_`|\-]+/g, " ").replace(/\s+/g, " ").trim();

type CtxMenu = { x: number; y: number; msg: Msg; threadable: boolean; quote: string };

/** How many of a chat's latest blocks (a message, or an agent's whole turn) are drawn, and drawn more at a time scrolling up. */
const SHOWN = 60;
/** How many earlier messages are fetched at a time, scrolled up past those the chat came with. */
const OLDER_BATCH = 300;

// Memoized: a change elsewhere in the chat (Materials, a todo list) doesn't redraw the whole log.
/** A debate, as one card: where it is, who is speaking or what it waits for, each speech a click
 *  away, and 終止. Its speeches are its steps' results (each speaker's task_done). */
/** The debates folded on this device (their plan ids). */
function foldedDebates(): Set<string> {
  try {
    return new Set(JSON.parse(localStorage.getItem("recursion.debateFolded") ?? "[]") as string[]);
  } catch {
    return new Set();
  }
}

/** "1h 4m", "3m 20s", "45s". */
/** How long a run took (or has taken so far), by the clock: from when it started to its end, or
 *  the last thing that happened on it (a human's pass counts: waiting for them is part of it).
 *  The chat's line and the card both show this one figure. */
function runTook(plan: Plan, running: boolean) {
  const from = plan.auto?.started ?? plan.created;
  const last = Math.max(0, ...plan.items.flatMap((t) => (t.log ?? []).map((e) => e.at)));
  const to = running ? Date.now() : plan.ended?.at ?? (last || Date.now());
  return to > from ? to - from : 0;
}

function dur(ms: number) {
  const sec = Math.max(0, Math.round(ms / 1000));
  if (sec >= 3600) return `${Math.floor(sec / 3600)}h ${Math.floor((sec % 3600) / 60)}m`;
  return sec >= 60 ? `${Math.floor(sec / 60)}m ${sec % 60}s` : `${sec}s`;
}
/** "1.2M", "45k", "800". */
function kTok(n: number) {
  return n >= 1e6 ? `${(n / 1e6).toFixed(1)}M` : n >= 1e3 ? `${Math.round(n / 1e3)}k` : `${n}`;
}

/** Ends a run now: its steps left are skipped (it counts as failed), and the agents on its steps stop. */
export function endRun(panel: string, plan: Plan) {
  const working = plan.items.filter((t) => t.state === "doing" && t.worker && t.worker !== "you").map((t) => t.worker!);
  send({ t: "plan_end", panel, list: plan.id });
  for (const member of new Set(working)) send({ t: "ws_stop_agent", panel, member });
}

/** Whether a run waits for the human: paused, its next step nobody can take, or a task waiting. */
export function needsYou(p: Plan) {
  return !!p.auto && (!!p.auto.paused || !!stuckStep(p) || p.items.some((t) => t.state === "waiting"));
}

/** A run's words, by task: what its agents said and did on each (the task's thread). */
function runThreads(messages: Msg[] | undefined, plan: string) {
  const by = new Map<string, Msg[]>();
  for (const m of messages ?? []) if (m.run?.plan === plan && (m.kind === "text" || m.kind === "tool")) by.set(m.run.task, [...(by.get(m.run.task) ?? []), m]);
  return by;
}

/** A workflow run (a debate is one), in Materials › 執行: its steps, who is on them, how long and
 *  how much; pause, stop, again; each step a click away from its result and what was said on it;
 *  a task waiting for the human answered right there. `focus`: asked for from the chat's line. */
export function RunCard({ panel, plan, byId, aliases, result, focus, defaultFolded }: { panel: string; plan: Plan; byId: Map<string, Member>; aliases: Record<string, string>; result?: Msg[]; focus?: { task?: string; at: number }; defaultFolded?: boolean }) {
  const [open, setOpen] = useState<string | null>(focus?.task ?? null);
  const [all, setAll] = useState(false);
  // Folded to its head (title, bar, totals) by a click on it; remembered per run on this device.
  const [folded, setFolded] = useState(() => foldedDebates().has(plan.id) || !!defaultFolded);
  const fold = () => {
    const f = foldedDebates();
    if (folded) f.delete(plan.id);
    else f.add(plan.id);
    try {
      localStorage.setItem("recursion.debateFolded", JSON.stringify([...f].slice(-200)));
    } catch {}
    setFolded(!folded);
  };
  // Asked for from the chat: unfolded, all its steps, that task open.
  useEffect(() => {
    if (!focus) return;
    setFolded(false);
    setAll(true);
    if (focus.task) setOpen(focus.task);
  }, [focus?.at]);
  const ws = useWorkspace(panel);
  const threads = useMemo(() => runThreads(ws?.messages, plan.id), [ws?.messages, plan.id]);
  const wfs = useWorkflows(panel);
  const d = plan.from?.debate;
  const items = plan.items;
  // Through: done or failed. What a run left undone when it was stopped is marked done (skipped)
  // but was never done: it doesn't count, and shows dim.
  const done = items.filter((t) => (t.state === "done" && !leftUndone(plan, t)) || t.state === "failed").length;
  const running = !!plan.auto;
  const paused = !!plan.auto?.paused;
  const failed = items.some((t) => t.state === "failed" && !t.ignored);
  const status = running ? (paused ? tr("debate.st.paused") : tr("debate.st.running")) : (plan.ended && !plan.ended.ok) || (!d && failed) ? tr("debate.st.stopped") : tr("debate.st.done");
  const who = (t: Task) => {
    const id = t.worker ?? t.done_by ?? (typeof t.assign === "object" && "member" in t.assign ? t.assign.member : undefined);
    // A step Recursion runs itself (the vote) has nobody's name on it.
    return id && byId.has(id) ? "@" + byId.get(id)!.alias : "";
  };
  const mark = (t: Task) => (t.skipped ? "–" : t.state === "done" ? "✓" : t.state === "failed" ? "✕" : t.state === "doing" || t.state === "waiting" ? "●" : "○");
  // Asked on the card itself (a click, then 確定終止 within a few seconds): a confirm box may be
  // refused where the page is shown (a webview), and would answer no without asking.
  const [sure, setSure] = useState(false);
  useEffect(() => {
    if (!sure) return;
    const t = setTimeout(() => setSure(false), 4000);
    return () => clearTimeout(t);
  }, [sure]);
  const stop = () => {
    if (!sure) return setSure(true);
    setSure(false);
    endRun(panel, plan);
  };
  // Again: a debate with its topic and models; a workflow as it is now.
  const w = !d ? wfs?.find((x) => x.id === plan.from?.workflow) : undefined;
  const again = !WORKFLOWS ? undefined : d ? () => startDebate(panel, { topic: d.topic, models: d.picks?.length ? d.picks : undefined, modPick: d.mod_pick }) : w ? () => runWorkflow(panel, w) : undefined;
  // While it runs, the steps done long ago fold behind a line; what is on now always shows.
  const now = items.findIndex((t) => t.state !== "done" && t.state !== "failed");
  const shown = all || !running || now < 0 ? items : items.filter((_, i) => i >= now - 2);
  // When each step began and ended: its claim (or the step before's end), its done or fail.
  const span = new Map<string, { from: number; to?: number }>();
  {
    let prev = plan.auto?.started ?? plan.created;
    for (const t of items) {
      const from = t.log?.find((e) => e.what === "claim")?.at ?? prev;
      const to = [...(t.log ?? [])].reverse().find((e) => e.what === "done" || e.what === "fail")?.at;
      span.set(t.id, { from, to });
      if (to) prev = to;
    }
  }
  const total = items.reduce((a, t) => (t.spent ? { tok: a.tok + t.spent.input + t.spent.output, cached: a.cached + (t.spent.cached ?? 0), usd: a.usd + t.spent.cost_usd } : a), { tok: 0, cached: 0, usd: 0 });
  const agents = d ? new Set([d.moderator, ...d.debaters].filter(Boolean)).size : new Set(items.map((t) => t.done_by ?? t.worker).filter((w) => w && w !== "you" && w !== "auto")).size;
  const busy = new Set(items.filter((t) => t.state === "doing" && t.worker).map((t) => t.worker)).size;
  const stats = [
    agents ? tr("debate.stat.agents", { n: agents }) : "",
    running && !d ? tr("run.stat.atOnce", { n: busy, max: plan.from?.max_agents ?? 3 }) : "",
    dur(runTook(plan, running)),
    total.tok ? tr("tk.tokens", { n: kTok(total.tok) }) + (total.cached > 0 ? tr("tk.cachedPart", { n: kTok(total.cached) }) : "") : "",
    total.usd >= 0.005 ? `$${total.usd.toFixed(2)}` : "",
  ].filter(Boolean).join(" · ");
  const stepStat = (t: Task) => {
    const s = span.get(t.id)!;
    const ms = s.to ? s.to - s.from : t.state === "doing" ? Date.now() - s.from : 0;
    const tok = t.spent ? t.spent.input + t.spent.output : 0;
    return [ms > 0 ? dur(ms) : "", tok ? kTok(tok) : ""].filter(Boolean).join(" · ");
  };
  const members = [...byId.values()];
  return (
    <div className={`debate-card${folded ? " folded" : ""}${needsYou(plan) ? " needs" : ""}`} id={`run-${plan.id}`}>
      <div className="debate-head">
        <button className="debate-fold" onClick={fold} aria-expanded={!folded} title={tr(folded ? "debate.unfold" : "debate.fold")}>
          <span className="debate-chev" aria-hidden="true"><Icon name="dropdown" size={12} /></span>
          <Icon name={d ? "poll" : "workflow"} size={14} />
          <b>{d ? tr("debate.cardTitle", { topic: d.topic }) : plan.name}</b>
        </button>
        <span className={`debate-st${running && !paused ? " on" : ""}`}>{status}</span>
        <span className="debate-sp" />
        <span className="dim">{done}/{items.length}</span>
        {/* Paused, it can't be started again while Workflow and Debate are hidden (only stopped). */}
        {running && (WORKFLOWS || !paused) && (
          <button className="debate-again" onClick={() => send({ t: "plan_auto", panel, list: plan.id, on: paused })} title={tr(paused ? "auto.startHint" : "auto.pauseHint")} aria-label={tr(paused ? "auto.start" : "auto.pause")}>
            <Icon name={paused ? "play" : "pause"} size={13} />
          </button>
        )}
        {running && (
          <button className={`debate-again debate-end${sure ? " sure" : ""}`} onClick={stop} title={tr(d ? "debate.stopAsk" : "run.stopAsk")} aria-label={tr("debate.stop")}>
            {sure ? tr("debate.stopSure") : <Icon name="stop" size={12} />}
          </button>
        )}
        {!running && again && (
          <button className="debate-again" onClick={again} title={tr("debate.again")} aria-label={tr("debate.again")}>
            <Icon name="rewind" size={13} />
          </button>
        )}
      </div>
      <div className="debate-bar"><span style={{ width: `${(done / Math.max(1, items.length)) * 100}%` }} /></div>
      {stats && <div className="debate-stats">{stats}</div>}
      {/* Stuck: said, and what to do about it, even folded. */}
      {stuckStep(plan) && (
        <div className="debate-stuck">
          <StuckActions panel={panel} l={plan} members={members} roles={[]} />
        </div>
      )}
      {!folded && <>
      {running && plan.auto?.why && <div className="debate-why">{plan.auto.why.replace(/^⚙\s*/, "")}</div>}
      {!running && plan.ended && !plan.ended.ok && <div className="debate-why">{plan.ended.why}</div>}
      <div className="debate-steps">
        {shown.length < items.length && (
          <button className="debate-more" onClick={() => setAll(true)}>
            {tr("debate.earlier", { n: items.length - shown.length })}
          </button>
        )}
        {shown.map((t) => {
          const text = t.state === "failed" ? t.error : t.result;
          const said = threads.get(t.id) ?? [];
          const words = said.filter((m) => m.kind === "text").length;
          const isOpen = open === t.id;
          return (
            <div key={t.id} className={`debate-step st-${t.state}${t.skipped ? " skipped" : ""}${leftUndone(plan, t) ? " undone" : ""}${isOpen ? " open" : ""}`}>
              <button className="debate-line" disabled={!text && !said.length} onClick={() => setOpen(isOpen ? null : t.id)} aria-expanded={isOpen}>
                <span className="debate-mark">{mark(t)}</span>
                <span className="debate-who">{who(t)}</span>
                <span className="debate-text">{t.text}</span>
                {text && !isOpen ? <span className="debate-peek">{text.replace(/\s+/g, " ")}</span> : <span className="debate-sp" />}
                {words > 0 && (
                  <span className="debate-num" title={tr("run.said", { n: words })}>
                    <Icon name="thread" size={11} /> {words}
                  </span>
                )}
                {(() => { const st = stepStat(t); return st ? <span className="debate-num">{st}</span> : null; })()}
              </button>
              {t.state === "waiting" && (
                <div className="debate-wait">
                  <span className="debate-wait-why">{t.wait || tr("task.state.waiting")}</span>
                  <span className="debate-wait-acts">
                    <WaitActs panel={panel} list={plan.id} t={t} />
                    <Reassign panel={panel} list={plan.id} t={t} members={members.filter((m) => !m.temp_run)} roles={[]} run={!d} />
                    <button className="tk-btn tk-waitbtn" onClick={() => addToChat(panel, { ref: { kind: "todo", id: plan.id, item: t.id, title: t.text } })} title={tr("run.replyHint")}>
                      {tr("run.reply")}
                    </button>
                  </span>
                </div>
              )}
              {isOpen && (
                <div className="debate-body">
                  {text && <div className="md" dangerouslySetInnerHTML={{ __html: renderMarkdown(text, aliases, false, true) }} />}
                  {said.length > 0 && (
                    <div className="run-thread">
                      {said.map((m) =>
                        m.kind === "text" ? (
                          <div key={m.id} className="run-said" data-msg={m.id}>
                            <div className="run-said-head">
                              <b style={{ color: colorFor(m.from) }}>@{byId.get(m.from)?.alias ?? "agent"}</b>
                              <span className="dim">{new Date(m.ts).toTimeString().slice(0, 5)}</span>
                            </div>
                            <div className="md" dangerouslySetInnerHTML={{ __html: renderMarkdown(m.text, aliases, false, true) }} />
                          </div>
                        ) : m.kind === "tool" ? (
                          <div key={m.id} className="run-tool dim" title={m.summary}>
                            {toolName(m.name)} · {m.summary}
                          </div>
                        ) : null,
                      )}
                    </div>
                  )}
                </div>
              )}
            </div>
          );
        })}
      </div>
      {!!result?.length && (
        <div className="debate-result">
          {result.map((r) =>
            r.kind === "doc" ? (
              // Each its message: a right-click gives a document's (or the text's) own menu.
              <button key={r.id} className="m-doc debate-doc" data-msg={r.id} onClick={() => previewInDrawer(panel, { doc: r.doc })} title={tr("doc.previewHere")}>
                <span className="m-doc-ic" aria-hidden="true">
                  <Icon name="doc" size={15} />
                </span>
                <span className="m-doc-text">
                  <b>{r.title}</b>
                  <span>{tr("kind.doc")} · {tr("doc.clickToOpen")}</span>
                </span>
              </button>
            ) : r.kind === "text" ? (
              <div key={r.id} className="md" data-msg={r.id} dangerouslySetInnerHTML={{ __html: renderMarkdown(r.text, aliases, false, true) }} />
            ) : null,
          )}
        </div>
      )}
      {d?.temp && running && <div className="dim debate-foot">{tr("debate.tempNote", { who: "@" + (byId.get(d.moderator)?.alias ?? "agent") })}</div>}
      </>}
    </div>
  );
}

/** The workflow a run is of (none for a debate: those have a place of their own). */
const wfOf = (plan: Plan) => (plan.from?.debate ? undefined : plan.from?.workflow);

/** A run's line in the chat: it started, it waits for the human, or it ended; 打開 shows it in
 *  Materials › 執行. The card itself lives there, out of the conversation. */
function RunLine({ panel, plan, what, result, words }: { panel: string; plan: Plan; what: "start" | "need" | "end"; result?: Msg[]; words: number }) {
  const d = plan.from?.debate;
  const name = d ? tr("debate.cardTitle", { topic: d.topic }) : plan.name;
  const stuck = stuckStep(plan) ?? plan.items.find((t) => t.state === "waiting");
  const failed = (plan.ended && !plan.ended.ok) || (!d && plan.items.some((t) => t.state === "failed" && !t.ignored));
  const ms = what === "end" ? runTook(plan, false) : 0;
  const took = ms > 0 ? dur(ms) : "";
  const why = (s?: string) => (s ?? "").replace(/^⚙\s*/, "");
  const text =
    what === "start"
      ? tr(d ? "run.line.startDebate" : "run.line.start", { name, n: plan.items.length })
      : what === "need"
        ? plan.auto?.paused
          ? tr("run.line.paused", { name, why: why(plan.auto.why) || tr("debate.st.paused") })
          : tr("run.line.need", { name, task: stuck?.text ?? "", why: stuck?.wait || why(plan.auto?.why) })
        : tr(failed ? "run.line.failed" : "run.line.done", { name });
  const docs = (result ?? []).filter((r): r is Extract<Msg, { kind: "doc" }> => r.kind === "doc");
  return (
    <div className={`run-line ${what}${what === "end" && failed ? " failed" : ""}`}>
      <span className="run-line-ic" aria-hidden="true">
        <Icon name={what === "start" ? "play" : what === "need" ? "warn" : failed ? "close" : "check"} size={12} />
      </span>
      <span className="run-line-text" title={text}>{text}</span>
      {took && <span className="dim run-line-meta">{took}</span>}
      {what === "end" && words > 0 && (
        <span className="dim run-line-meta" title={tr("run.said", { n: words })}>
          <Icon name="thread" size={11} /> {words}
        </span>
      )}
      {docs.map((r) => (
        <button key={r.id} className="run-line-doc" data-msg={r.id} onClick={() => previewInDrawer(panel, { doc: r.doc })} title={tr("doc.previewHere")}>
          <Icon name="doc" size={12} /> {r.title}
        </button>
      ))}
      {/* Its card is in Workflow or 辯論, hidden for now: nowhere to open it in. */}
      {WORKFLOWS && (
        <button className="run-line-open" onClick={() => openRun(panel, plan.id, what === "need" ? stuck?.id : undefined, wfOf(plan))}>
          {tr("run.line.open")}
        </button>
      )}
    </div>
  );
}

const Transcript = memo(function Transcript({
  panel,
  messages,
  byId,
  threadCounts,
  threads,
  polls,
  waiting,
  recaps,
  debates,
  results,
  runLines,
  ratings,
}: {
  panel: string;
  ratings: Rating[];
  debates: Map<string, Plan>;
  results: Map<string, Msg[]>;
  runLines: Map<string, { plan: Plan; what: "start" | "need" | "end"; words: number }[]>;
  messages: Msg[];
  byId: Map<string, Member>;
  threadCounts: Map<string, number>;
  threads: Thread[];
  polls: Poll[];
  waiting?: Round["waiting"];
  recaps: RecapRef[];
}) {
  // Where the last stretch archived was: one line, before the first message after it (or at the
  // end); the earlier ones are counted on it, all of them a click away (Materials' recaps).
  const putAway = useMemo(() => {
    const at = new Map<number, RecapRef[]>();
    const last = recaps.reduce<RecapRef | null>((a, r) => (a && a.to > r.to ? a : r), null);
    for (const r of last ? [last] : []) {
      const i = messages.findIndex((m) => m.seq > r.to);
      const k = i < 0 ? messages.length : i;
      at.set(k, [...(at.get(k) ?? []), r]);
    }
    return at;
  }, [recaps, messages]);
  const notes = (i: number) =>
    (putAway.get(i) ?? []).map((r) => (
      <div key={`recap-${r.id}`} className="m-sys recap-note">
        {r.deleted ? (
          <>
            <Icon name="trash" size={12} /> {tr("recap.noteDeleted", { from: r.from, to: r.to })}
          </>
        ) : (
          <>
            <Icon name="recap" size={12} /> {tr("recap.note", { from: r.from, to: r.to })}
            {" · "}
            <button onClick={() => openRecap(panel, r.id)}>{tr("recap.noteOpen")}</button>
          </>
        )}
        {recaps.length > 1 && (
          <span className="recap-earlier">
            {tr("recap.noteEarlier", { n: recaps.length - 1 })}{" · "}
            <button onClick={() => openThreads(panel, { filter: "recap", view: { kind: "list" }, msg: null, query: "" })}>{tr("recap.noteAll")}</button>
          </span>
        )}
      </div>
    ));
  const queued = useMemo(() => new Set((waiting ?? []).flatMap((w) => w.msgs)), [waiting]);
  const cut = useRewinding(panel);
  const pollById = useMemo(() => new Map(polls.map((p) => [p.id, p])), [polls]);
  const box = useRef<HTMLDivElement>(null);
  // Following the newest message while the view is at the bottom. Scrolled up, it stays put
  // (several agents writing at once would otherwise keep dragging it down) and a button jumps
  // back, counting what came in meanwhile.
  const [away, setAway] = useState<number | null>(null); // messages.length when it left the bottom
  // A slide given up (cut short) takes where the view really is, as a scroll would (`settle`, below).
  const settle = useRef<(el: HTMLElement) => void>(() => {});
  const [follow] = useState(() => new Follow(() => box.current && settle.current(box.current)));
  useEffect(() => {
    following.set(panel, follow);
    return () => (following.get(panel) === follow && following.delete(panel), follow.dispose());
  }, [follow, panel]);
  // A press or touch in the log let go anywhere (the scrollbar dragged out of it, say).
  useEffect(() => {
    const up = () => follow.hold(false);
    const ev = ["pointerup", "pointercancel", "touchend", "touchcancel"];
    for (const e of ev) window.addEventListener(e, up);
    return () => ev.forEach((e) => window.removeEventListener(e, up));
  }, [follow]);
  // @names in messages, in the colour of each agent's name.
  const aliases = useMemo(() => Object.fromEntries([...byId.values()].map((m) => [m.alias.toLowerCase(), colorFor(m.id)])), [byId]);
  const last = messages[messages.length - 1];

  // Sending brings you back to the latest message, even after reading history. The composer says
  // so as it sends (`following`); this catches what is sent from elsewhere (a form, a choice).
  const sent = useRef(messages.length);
  if (messages.length !== sent.current) {
    if (messages.length > sent.current && last?.from === "you") follow.sent();
    sent.current = messages.length;
  }
  // Room under the last message (.log-room, a fixed height), a new message coming in under the others.
  const room = useRef<HTMLDivElement>(null);
  // Agents' turns begun after the log opened fade in as they come (not the ones there already).
  const [openedAt] = useState(() => Date.now());
  // Where the log puts the view itself, marked so its scroll event isn't taken for the human's.
  const scrollTo = (el: HTMLElement, top: number) => {
    el.scrollTop = top;
    follow.mark(el.scrollTop);
  };
  // Following the end as a reply grows: a line or a few at a time, put there at once, the whole
  // view jumped up a line several times a second, and with two agents writing at once, twice as
  // often (measured: 25–60px a step, 5 a second): it hurt to watch. Now the view glides after the
  // end each frame while words are being revealed (fade.ts grows a reply between renders) and a
  // moment after; a big step (opening, a long block) still goes at once.
  const glide = useRef(0);
  const glideUntil = useRef(0);
  // Where the glide last put the view. A redraw of the reply being written pulls the view back a
  // line in WebKit for a moment, inside the render (measured: a line, on every delta, with no
  // code setting it); following the end at once hid that, gliding showed it: the reply trembled.
  // Following, the view is put back there at once.
  const placed = useRef<number | null>(null);
  // Following with several agents writing: what one above adds pushed the replies under it down, and
  // the glide brought them back up, over and over: they shook. Only what the last turn adds is
  // glided after; what is added above it is made up for at once, before it is drawn. (`at`: how far
  // down the log's content the last turn begins, whatever the scroll.)
  const foot = useRef<{ row: Element; at: number } | null>(null);
  // Made up for at once, what is above the last turn stepped up a line at a time. Each row there is
  // drawn where it was (`lag` px down) and slides the way left as the glide does; nothing under moves.
  // Each its own: with two replies growing over the last, the upper one has further to go.
  // (`translate`, not `transform`: a turn's entrance keeps hold of that one.)
  const upper = useRef(new Map<HTMLElement, { at: number; lag: number }>());
  const setLag = (row: HTMLElement, lag: number) => {
    const to = lag ? `0 ${lag}px` : "";
    if (row.style.translate !== to) row.style.translate = to;
  };
  const dropLag = () => {
    for (const [row, r] of upper.current) if (r.lag) setLag(row, (r.lag = 0));
  };
  const holdFoot = (el: HTMLElement) => {
    const at = (row: Element) => row.getBoundingClientRect().top + el.scrollTop;
    const was = foot.current, rows = upper.current;
    const end = room.current?.previousElementSibling;
    // A turn's wrapper has no box of its own (display: contents): its first row.
    const row = end?.classList.contains("turn") ? end.firstElementChild : end;
    const following = follow.stick && !follow.jumping;
    const d = following && was?.row.isConnected ? at(was.row) - was.at : 0;
    if (d >= 1) scrollTo(el, el.scrollTop + d);
    foot.current = row ? { row, at: at(row) } : null;
    if (!following || was?.row !== row) dropLag();
    // Another turn begun last, a big step (a long block): at once.
    const slide = d >= 1 && was?.row === row && d <= el.clientHeight / 2 && !still();
    const next: typeof rows = new Map();
    const top = el.getBoundingClientRect().top - el.clientHeight / 2;
    const up = (r: Element | null | undefined): boolean => {
      for (; r; r = r.previousElementSibling) {
        if (r.classList.contains("turn")) {
          if (!up(r.lastElementChild)) return false;
          continue;
        }
        const old = rows.get(r as HTMLElement);
        let lag = old?.lag ?? 0;
        const now = at(r) - lag;
        if (now - el.scrollTop + r.clientHeight < top) return false;
        if (old && d >= 1) lag = slide ? Math.max(0, Math.round(lag + d - (now - old.at))) : 0;
        next.set(r as HTMLElement, { at: now, lag });
      }
      return true;
    };
    if (following) up(end?.previousElementSibling);
    for (const [r, o] of rows) if (o.lag && !next.has(r)) setLag(r, 0);
    for (const [r, n] of next) setLag(r, n.lag);
    upper.current = next;
    if (slide) glideTo(el);
  };
  const glideTo = (el: HTMLElement) => {
    glideUntil.current = performance.now() + 300;
    if (glide.current) return;
    const step = () => {
      const left = el.scrollHeight - el.clientHeight - el.scrollTop;
      let sliding = false;
      if (!follow.stick || follow.jumping) dropLag();
      else
        for (const [row, r] of upper.current) {
          if (!r.lag) continue;
          setLag(row, (r.lag = Math.max(0, r.lag - Math.max(1, Math.ceil(r.lag * GLIDE)))));
          if (r.lag) sliding = true;
        }
      if (!follow.stick || follow.jumping || (left < 1 && !sliding && performance.now() > glideUntil.current && !revealing())) return void (glide.current = 0);
      // A share of the way left each frame: a line in ~150ms, slowing as it gets there.
      if (left >= 1) scrollTo(el, el.scrollTop + Math.max(1, Math.ceil(left * GLIDE)));
      placed.current = el.scrollTop;
      glide.current = requestAnimationFrame(step);
    };
    glide.current = requestAnimationFrame(step);
  };
  useEffect(() => () => cancelAnimationFrame(glide.current), []);
  // `resized`: the view itself changed height (the composer growing a line as the human types): its
  // end is put back at once. Gliding there, the log fell a line behind and slid after it on every line.
  const followBottom = (resized = false) => {
    const el = box.current;
    if (!el) return;
    const back = placed.current;
    if (!follow.stick || follow.jumping) placed.current = null;
    else if (back !== null && el.scrollTop < back - 0.5 && back <= el.scrollHeight - el.clientHeight + 0.5) scrollTo(el, back);
    if (!resized) holdFoot(el);
    const to = follow.layout(el);
    if (to?.smooth) el.scrollTo({ top: to.top, behavior: "smooth" });
    else if (to && (resized || to.top < el.scrollTop || to.top - el.scrollTop > el.clientHeight / 2 || still())) el.scrollTop = to.top;
    else if (follow.stick && !follow.jumping && !still()) glideTo(el);
  };
  // Scrolled up, what the human reads stays where it is on screen while things above it change
  // size: a message growing or shrinking, a card folding, an image loading. Browsers' own scroll
  // anchoring doesn't do it here (WebKit has none, and Chrome's doesn't hold in this flex column),
  // so the log does it: it remembers what is on the reading line and how far down the view it was,
  // and puts it back there after every change.
  // (`top`: the scroll then, for when that row is gone, drawn anew.)
  // (`text`: its words, to find it again when the message is drawn anew around it: React keeps the
  // elements by place, so words put in above leave another paragraph in the one held.)
  const pin = useRef<{ row: Element; y: number; top: number; text: string } | null>(null);
  // The message whose row is on the reading line (a third down the view: about where the eyes
  // are), as an index in `messages`; -1 when none. Turns that start above it are held (below).
  const readAt = useRef(-1);
  const takePin = () => {
    const el = box.current;
    if (!el) return;
    const top = el.getBoundingClientRect().top;
    readAt.current = -1;
    pin.current = null;
    // The log's rows as laid out: a turn's wrapper has no box of its own (display: contents), its rows do.
    const rows: Element[] = [];
    const walk = (p: Element) => {
      for (const c of p.children) (c.classList.contains("turn") ? walk(c) : rows.push(c));
    };
    walk(el);
    // The reading line's row (the lower one when it falls between two), and in it the paragraph,
    // list or block on the line: held where it is. Not the first row starting in view: the answer
    // being read growing at its end moved that one down, and holding it threw the view up (by what
    // the answer grew), measured. Found by halving (rows go down the log in order): measuring every
    // row on every render and scroll was most of a long chat's time.
    const line = top + el.clientHeight / 3;
    let lo = 0, hi = rows.length;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if (rows[mid].getBoundingClientRect().bottom <= line) lo = mid + 1;
      else hi = mid;
    }
    for (const row of rows.slice(lo)) {
      const r = row.getBoundingClientRect();
      if (r.height === 0 || r.bottom <= line || row === room.current) continue;
      const id = (row as HTMLElement).dataset?.msg ?? row.querySelector("[data-msg]")?.getAttribute("data-msg");
      if (id) readAt.current = indexOfRef.current.get(headOfRef.current.get(id) ?? id) ?? -1;
      const block = [...row.querySelectorAll(".md > *")].find((b) => b.getBoundingClientRect().bottom > line);
      const at = block ?? row;
      pin.current = { row: at, y: at.getBoundingClientRect().top - top, top: el.scrollTop, text: at.textContent?.slice(0, 120) ?? "" };
      return;
    }
  };
  // A message to bring into view once drawn (after "↑ updates" lets held turns go).
  const goto = useRef<string | null>(null);
  const gotoNow = () => {
    const el = box.current, id = goto.current;
    if (!el || !id) return false;
    goto.current = null;
    // A tool call folded into its turn's line has no element of its own: its turn, then.
    const row = el.querySelector(`[data-msg="${CSS.escape(id)}"]`) ?? el.querySelector(`[data-msg="${CSS.escape(headOfRef.current.get(id) ?? id)}"]`);
    if (!row) return false;
    follow.goTo();
    scrollTo(el, el.scrollTop + row.getBoundingClientRect().top - el.getBoundingClientRect().top - 16);
    return true;
  };
  const keepPin = () => {
    const el = box.current, p = pin.current;
    // At the bottom the end is followed instead; sliding down or drawing earlier messages, those
    // place the view themselves.
    if (!el || !p || follow.stick || follow.jumping || anchor.current) return;
    if (!p.row.isConnected || (p.text && p.row.textContent?.slice(0, 120) !== p.text)) {
      const again = p.text && [...el.querySelectorAll(".md > *")].find((b) => b.textContent?.slice(0, 120) === p.text);
      if (again) p.row = again;
      else if (!p.row.isConnected) return void (Math.abs(el.scrollTop - p.top) >= 1 && scrollTo(el, p.top));
    }
    const d = p.row.getBoundingClientRect().top - el.getBoundingClientRect().top - p.y;
    if (Math.abs(d) >= 1) scrollTo(el, el.scrollTop + d);
  };
  // Watch the viewport as well: the composer can change its height without rendering Transcript.
  // And what changes height with no render: an image, a chart, a font loading. (Not a
  // ResizeObserver on every row: in WebKit its callbacks raced the following of the end and threw
  // the view up, measured. A load is told once, after its layout.)
  useLayoutEffect(() => {
    const el = box.current;
    if (!el) return;
    const observer = new ResizeObserver(() => followBottom(true));
    observer.observe(el);
    const loaded = () => requestAnimationFrame(() => (keepPin(), followBottom(), takePin()));
    el.addEventListener("load", loaded, true);
    document.fonts?.addEventListener("loadingdone", loaded);
    return () => (observer.disconnect(), el.removeEventListener("load", loaded, true), document.fonts?.removeEventListener("loadingdone", loaded));
  }, [follow]);
  useLayoutEffect(() => {
    if (!gotoNow()) keepPin();
    followBottom();
    if (follow.stick && away !== null) setAway(null);
    takePin();
    released.current.clear();
    look(true);
  });
  // A reply above grows between renders too, as its words are revealed: what is read is put back in
  // the same frame. (Left till the next render, it went down a line and back, over and over: it shook.)
  const grown = () => {
    keepPin();
    if (box.current && follow.stick) holdFoot(box.current);
  };
  const keep = useRef(grown);
  keep.current = grown;
  useEffect(() => onGrown(() => keep.current()), []);
  // What the human has seen and what not, by where messages are on screen: new messages under the
  // view (counted on "↓"), and at the bottom, what an agent wrote above it (its turn begun before
  // others' messages: "↑", problem G). Only what came after the log opened.
  const seen = useRef(new Set<string>());
  const wasMsg = useRef<Map<string, string> | null>(null);
  const [above, setAbove] = useState<Map<string, string[]>>(() => new Map());
  const [unseen, setUnseen] = useState(0);
  const look = (changed: boolean) => {
    const el = box.current;
    if (!el) return;
    const v = el.getBoundingClientRect();
    const where = (id: string) => el.querySelector(`[data-msg="${CSS.escape(id)}"]`) ?? el.querySelector(`[data-msg="${CSS.escape(headOfRef.current.get(id) ?? id)}"]`);
    const counts = (m: Msg) => m.from !== "you" && m.from !== "system" && m.kind !== "permission";
    const shown = messages.slice(from);
    let next = above;
    // Changed: a message written on, or one added into a turn (a new turn starts at the end, in
    // view). Not the chat's messages coming in all at once (opening it).
    if (changed && wasMsg.current?.size && messages.length - wasMsg.current.size < 20) {
      const was = wasMsg.current;
      for (const m of shown) {
        if (was.get(m.id) === drawnAs(m) || (!was.has(m.id) && !inTurn.has(m.id)) || !counts(m) || !follow.stick) continue;
        const r = where(m.id)?.getBoundingClientRect();
        if (r && r.bottom < v.top) {
          if (next === above) next = new Map(above);
          const ids = next.get(m.from) ?? [];
          if (!ids.includes(m.id)) next.set(m.from, [...ids, m.id]);
        }
      }
    }
    if (changed) wasMsg.current = new Map(messages.map((m) => [m.id, drawnAs(m)]));
    // Off the list once on screen (or gone).
    for (const [agent, ids] of next) {
      const still = ids.filter((id) => {
        const r = where(id)?.getBoundingClientRect();
        return r && r.bottom < v.top;
      });
      if (still.length !== ids.length) {
        if (next === above) next = new Map(above);
        if (still.length) next.set(agent, still);
        else next.delete(agent);
      }
    }
    if (next !== above) setAbove(next);
    let n = 0;
    if (away !== null)
      for (const m of messages.slice(away)) {
        if (!counts(m) || seen.current.has(m.id)) continue;
        const r = where(m.id)?.getBoundingClientRect();
        if (r && r.top < v.bottom) seen.current.add(m.id);
        else n++;
      }
    if (n !== unseen) setUnseen(n);
  };
  // Going to a message on screen (Materials, a thread, a hint): no longer following, so the end
  // growing doesn't pull the view back down.
  const goTo = (id: string) => {
    goto.current = id;
    release((n) => n + 1);
  };
  useEffect(
    () =>
      onGoTo((target) => {
        const el = box.current;
        if (!el?.contains(target)) return;
        follow.goTo();
      }),
    [follow],
  );
  const toLatest = () => {
    const el = box.current;
    if (!el) return;
    follow.toLatest();
    setAway(null);
    el.scrollTo({ top: el.scrollHeight, behavior: "smooth" });
  };

  const [menu, setMenu] = useState<CtxMenu | null>(null);
  const [permAt, setPermAt] = useState(0);
  // One block per agent turn, even when other agents' messages land in between: its words in
  // one bubble, its tool calls as one line under it, then cards (documents, approvals, errors).
  const { turns, inTurn } = useMemo(() => {
    const turns = new Map<string, Msg[]>();
    const inTurn = new Set<string>();
    const open = new Map<string, string>();
    const own = new Set(["text", "tool", "doc", "permission", "error", "changes", "todo", "think"]);
    for (const m of messages) {
      if (m.from === "you" || m.from === "system" || !own.has(m.kind)) continue;
      // A debate's speech stands alone, and ends what its agent was saying before.
      if (m.run) {
        open.delete(m.from);
        continue;
      }
      const cur = open.get(m.from);
      // A changes card is its turn's last word, even one an older version kept as starting a turn.
      if ((m.turn && !(m.kind === "changes" && cur)) || !cur || (m.kind === "text" && m.from_thread)) {
        open.set(m.from, m.id);
        turns.set(m.id, [m]);
      } else {
        turns.get(cur)!.push(m);
        inTurn.add(m.id);
      }
    }
    return { turns, inTurn };
  }, [messages]);
  // Each agent's latest answer (its actions always shown), the answer each message belongs to, and
  // the answers asked again (↻: the human's message quoting one, `asks` "redo").
  const { latestOf, redone } = useMemo(() => {
    const latestOf = new Map<string, string>();
    const headOf = new Map<string, string>();
    for (const [head, list] of turns) {
      latestOf.set(list[0].from, head);
      for (const x of list) headOf.set(x.id, head);
    }
    const redone = new Map<string, Msg>();
    for (const x of messages)
      if (x.from === "you" && x.asks?.includes("redo") && x.reply_to) {
        const head = headOf.get(x.reply_to.msg);
        if (head) redone.set(head, x);
      }
    return { latestOf, redone };
  }, [turns, messages]);
  // Where each message is, and the turn each folded one is in (read when the reading line is found).
  const headOfRef = useRef(new Map<string, string>());
  const indexOfRef = useRef(new Map<string, number>());
  useMemo(() => {
    const h = new Map<string, string>();
    for (const [head, list] of turns) for (const x of list) h.set(x.id, head);
    headOfRef.current = h;
    indexOfRef.current = new Map(messages.map((m, i) => [m.id, i]));
  }, [turns, messages]);
  // Reading scrolled up, an agent's turn that starts above the turn being read is drawn as it was
  // (a snapshot): what its agent adds meanwhile (a turn others' messages have since landed under)
  // would grow it above what is read. It is held until the reader is back at the bottom, clicks
  // "↑ updates", or the turn comes down to the reading line. The data is all kept: only the drawing
  // waits. Its permissions and questions don't: they show over the composer (`asks`).
  const held = useRef(new Map<string, Msg[]>());
  const [, release] = useState(0);
  const releaseAll = () => (held.current.clear(), (readAt.current = -1), release((n) => n + 1));
  // One agent's held turns let go, drawn as they are now, and the view at the first thing added:
  // the others stay held. Taken again from there (a new snapshot) if they are still above.
  const released = useRef(new Set<string>());
  const releaseOf = (agent: string, first: string) => {
    for (const [head, f] of freeze) if (f.agent === agent) (held.current.delete(head), released.current.add(head));
    goto.current = first;
    release((n) => n + 1);
  };
  if (follow.stick || readAt.current < 0) held.current.clear();
  const freeze = useMemo(() => {
    const frozen = new Map<string, { agent: string; snapshotIds: string[]; pending: string[]; asks: string[] }>();
    return frozen;
  }, []);
  freeze.clear();
  const turnOf = (head: string, i: number) => {
    const t = turns.get(head);
    if (!t) return t;
    if (follow.stick || readAt.current < 0 || i >= readAt.current || released.current.has(head)) {
      held.current.delete(head);
      return t;
    }
    let snap = held.current.get(head);
    if (!snap) held.current.set(head, (snap = t));
    if (snap === t) return t;
    // What the human did to it shows at once (a translation asked for): the pin keeps the place.
    const now = new Map(t.map((x) => [x.id, x]));
    const shown = snap.map((x) => {
      const c = now.get(x.id);
      return c && c.translations !== x.translations ? { ...x, translations: c.translations } : x;
    });
    const was = new Map(snap.map((x) => [x.id, x]));
    freeze.set(head, {
      agent: t[0].from,
      snapshotIds: snap.map((x) => x.id),
      pending: t.filter((x) => !was.has(x.id) || drawnAs(was.get(x.id)!) !== drawnAs(x)).map((x) => x.id),
      asks: t.filter((x) => x.kind === "permission" && x.state === "pending").map((x) => x.id),
    });
    return shown;
  };
  const ratingOf = useMemo(() => new Map(ratings.map((r) => [r.msg, r])), [ratings]);
  const [shownEarlier, setShownEarlier] = useState<Set<string>>(() => new Set());
  // Only the latest messages are drawn (a long chat drew them all: switching to it, every bit of a
  // streamed reply and every change of the log's width laid out all of them, #40). Scrolled near
  // the top, earlier ones are drawn too, the view kept where it was. At the bottom it follows the
  // end; scrolled up it stays put. `start` null: follow the end.
  // Kept as the message it starts at, so earlier ones fetched from the daemon (put before the
  // rest) leave it where it was.
  const [startId, setStartId] = useState<string | null>(null);
  const start = startId === null ? null : Math.max(0, messages.findIndex((m) => m.id === startId));
  const setStart = (i: number | null) => setStartId(i === null || !messages.length ? null : messages[Math.min(i, messages.length - 1)].id);
  // Never between an agent's turn and the messages folded into it.
  const align = (i: number) => {
    let j = Math.max(0, Math.min(i, messages.length));
    while (j > 0 && inTurn.has(messages[j]?.id)) j--;
    return j;
  };
  // SHOWN counts what is drawn, not messages: one agent turn can fold dozens of tool calls into one
  // block, and 60 messages of that could be shorter than the view.
  const back = (i: number, n: number) => {
    let j = Math.min(i, messages.length);
    for (let c = 0; j > 0 && c < n; ) if (!inTurn.has(messages[--j].id)) c++;
    return align(j);
  };
  const from = start === null ? back(messages.length, SHOWN) : align(start);
  const anchor = useRef<{ height: number; top: number } | null>(null);
  // Not sent with the chat yet (a long chat comes with its latest only): fetched, then drawn.
  const older = useOlder(panel);
  const fetching = useRef(false);
  const wantEarlier = useRef<"up" | "asked" | null>(null);
  const [, fetched] = useState(0);
  const earlier = () => {
    const el = box.current;
    if (from === 0 && older > 0 && !fetching.current) {
      fetching.current = true;
      const up = !!el && !follow.reached(el);
      void loadOlder(panel, { limit: OLDER_BATCH }).then(() => {
        fetching.current = false;
        wantEarlier.current = up ? "up" : "asked";
        fetched((n) => n + 1);
      });
    }
    if (!el || from === 0 || anchor.current) return;
    anchor.current = { height: el.scrollHeight, top: el.scrollTop };
    follow.stick = false;
    setStart(back(from, SHOWN));
  };
  useEffect(() => {
    const want = wantEarlier.current;
    if (!want || from === 0) return;
    wantEarlier.current = null;
    // Scrolled up for them, and back at the bottom before they came: there only the latest are
    // drawn, and these would have stayed drawn above them, more each time.
    if (want === "up" && box.current && follow.reached(box.current)) return;
    earlier();
  });
  // What was drawn above pushes the view down by its height: take it back (WebKit doesn't).
  useLayoutEffect(() => {
    const el = box.current, a = anchor.current;
    if (!el || !a) return;
    scrollTo(el, a.top + el.scrollHeight - a.height);
    anchor.current = null;
  }, [from]);
  settle.current = (el) => {
    const bottom = follow.reached(el);
    follow.stick = bottom;
    if (bottom) setAway(null);
    else if (away === null) setAway(messages.length);
    // Back at the bottom it follows the end again (drawing only the latest); up, it stays put.
    if (bottom && start !== null) setStart(null);
    else if (!bottom && start === null) setStart(from);
    // Not at the bottom: there, following the end draws only the latest again, and if those are
    // shorter than 400px above the view, drawing earlier ones and dropping them would take turns
    // without end, the log flickering between the two. (Not while sliding down either: putting
    // the view back after drawing them would cut the slide short.)
    if (el.scrollTop < 400 && !bottom) earlier();
  };
  // Jumping to a message not drawn yet: draw back to a little before it.
  const latest = useRef({ messages, from });
  latest.current = { messages, from };
  useEffect(
    () =>
      onReveal((msg) => {
        const i = latest.current.messages.findIndex((m) => m.id === msg);
        if (i < 0 || i >= latest.current.from) return false;
        follow.stick = false;
        setStart(align(i - 10));
        return true;
      }),
    [inTurn],
  );
  // Text selected inside one agent reply → a "discuss this" button next to it.
  const [pick, setPick] = useState<{ x: number; y: number; msg: string; quote: string } | null>(null);
  const readSelection = (at?: { x: number; y: number }) => {
    const sel = window.getSelection();
    const bubbleOf = (n: Node | null) => (n instanceof Element ? n : n?.parentElement)?.closest<HTMLElement>("[data-threadable]") ?? null;
    // A whole line (dragged past its end, or a triple-click) ends outside the bubble: it is
    // still that bubble's text, cut to it.
    const b = sel && !sel.isCollapsed ? (bubbleOf(sel.anchorNode) ?? bubbleOf(sel.focusNode)) : null;
    const quote = b ? quoteIn(b) : "";
    if (!b || !box.current?.contains(b) || !quote) return setPick(null);
    // Mouse: just under where the button was let go. Keyboard: under the end the caret moved to.
    let p = at && { x: at.x + 4, y: at.y + 16 };
    if (!p) {
      const end = document.createRange();
      end.setStart(sel!.focusNode!, sel!.focusOffset);
      const r = end.getBoundingClientRect();
      const all = sel!.getRangeAt(0).getBoundingClientRect();
      p = r.height ? { x: r.left, y: r.bottom + 6 } : { x: all.left, y: all.bottom + 6 };
    }
    setPick({ ...p, msg: b.dataset.msg!, quote });
  };
  useEffect(() => {
    const onChange = () => {
      if (window.getSelection()?.isCollapsed) setPick(null);
    };
    document.addEventListener("selectionchange", onChange);
    return () => document.removeEventListener("selectionchange", onChange);
  }, []);
  // R with words picked in a reply: quote them in the box (a key away from picking the next part).
  useEffect(() => {
    if (!pick) return;
    const onKey = (e: KeyboardEvent) => {
      const t = e.target instanceof Element ? e.target : null;
      if (e.key.toLowerCase() !== "r" || e.metaKey || e.ctrlKey || e.altKey || t?.closest("input, textarea, [contenteditable]")) return;
      e.preventDefault();
      quoteInBox(panel, pick.msg, pick.quote);
      window.getSelection()?.removeAllRanges();
      setPick(null);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [pick, panel]);

  const view = (m: Msg, i: number) => {
    // A run's lines, in a wrapper that names its message: a right-click offers to quote a debate.
    if (m.kind === "run" && debates.has(m.plan))
      return (
        <div key={m.id} data-msg={m.id}>
          {(runLines.get(m.id) ?? []).map((l) => (
            <RunLine key={l.what} panel={panel} plan={l.plan} what={l.what} words={l.words} result={l.what === "end" ? results.get(m.plan) : undefined} />
          ))}
        </div>
      );
    // Said to the human on a run's task: where it comes from, a click from it in Materials.
    if (m.run && debates.has(m.run.plan)) {
      const p = debates.get(m.run.plan)!;
      const task = p.items.find((t) => t.id === m.run!.task);
      return (
        <div key={m.id} className="run-ask">
          <MessageView panel={panel} m={m} who={byId.get(m.from)} byId={byId} first aliases={aliases} threads={threadCounts.get(m.id) ?? 0} />
          {/* Where it was asked: a link while Workflow shows, else only said. */}
          {WORKFLOWS ? (
            <button className="run-ask-from" onClick={() => openRun(panel, p.id, m.run!.task, wfOf(p))} title={tr("run.line.open")}>
              <Icon name="workflow" size={11} /> {p.name}{task ? ` › ${task.text}` : ""}
            </button>
          ) : (
            <span className="run-ask-from">
              <Icon name="workflow" size={11} /> {p.name}{task ? ` › ${task.text}` : ""}
            </span>
          )}
        </div>
      );
    }
    const turn = turnOf(m.id, i);
    if (turn) {
      const texts = turn.filter((x) => x.kind === "text");
      // A subagent's card stands on its own, its report one click away, not inside the tool calls' line.
      const agent = (x: Msg) => x.kind === "tool" && (!!x.sub || x.name === "Agent");
      const tools = turn.filter((x) => x.kind === "tool" && !agent(x));
      const agents = turn.filter(agent);
      // What the turn changed: one button right under its words, before the tool calls.
      const changes = turn.filter((x) => x.kind === "changes");
      // What it means to do: under its words, above the tool calls (the plan, then what it ran).
      const todos = turn.filter((x) => x.kind === "todo");
      // What it thought: one line right under its name, whatever it said or ran first.
      const thinks = turn.filter((x) => x.kind === "think" && x.steps.some((s) => s.text.trim()));
      const rest = turn.filter((x) => x.kind !== "text" && x.kind !== "tool" && x.kind !== "changes" && x.kind !== "todo" && x.kind !== "think");
      // Its tool calls and what they changed: one folded line under its words.
      const blocks: { m: Msg; parts?: Msg[]; group?: Msg[]; changes?: Msg[] }[] = [
        ...thinks.map((x) => ({ m: x, group: turn.filter((t) => t.kind === "tool") })),
        ...(texts.length ? [{ m: texts[0], parts: texts }] : []),
        ...todos.map((x) => ({ m: x })),
        ...(tools.length || changes.length ? [{ m: tools[0] ?? changes[0], group: tools, changes }] : []),
        ...agents.map((x) => ({ m: x })),
        ...rest.map((x) => ({ m: x })),
      ];
      // Pictures, sounds and videos go under its words: after the thinking line, which comes first.
      const mediaAt = Math.min(thinks.length, blocks.length - 1);
      const pictures = picturesOf(tools);
      const videos = videosOf(tools);
      const audios = audiosOf(tools);
      const who = byId.get(m.from);
      // Answered again: the earlier answer folds to a line, opened with a click.
      if (redone.has(m.id) && !shownEarlier.has(m.id))
        return (
          <div key={m.id} className="row agent turn-earlier" data-msg={m.id}>
            <span className="avatar-space" />
            <div className="agent-col">
              <button className="turn-earlier-btn" onClick={() => setShownEarlier((s) => new Set(s).add(m.id))}>
                <Icon name="reload" size={12} /> @{who?.alias ?? "agent"} · {tr("act.earlier")} <Icon name="next" size={12} />
              </button>
            </div>
          </div>
        );
      // Its actions once it is done: not while it writes, works or waits for a permission.
      const latest = latestOf.get(m.from) === m.id;
      const working = turn.some((x) => x.streaming || (x.kind === "permission" && x.state === "pending")) || (latest && !!who && who.status !== "idle");
      // Kept while it works, only hidden: its coming and going changed the height of all above it.
      const showActions = !!who && turn.some((x) => x.kind === "text" || x.kind === "tool" || x.kind === "changes" || x.kind === "doc" || x.kind === "error");
      return (
        <div key={m.id} className={`turn${m.ts > openedAt ? " fresh" : ""}${latest ? " latest" : ""}`}>
          {blocks.map((b, k) => (
            <Fragment key={b.m.id}>
              <MessageView panel={panel} m={b.m} who={who} byId={byId} first={k === 0} head={turn[0]} aliases={aliases} threads={threadCounts.get(b.m.id) ?? 0} parts={b.parts} partThreads={threadCounts} group={b.group} changes={b.changes} />
              {/* The pictures it made or shared: right under its words (or first, with no words). */}
              {k === mediaAt && pictures.length > 0 && (
                <div className="row agent iw-row">
                  <span className="avatar-space" />
                  <Suspense fallback={null}>
                    <ImageWall panel={panel} pictures={pictures} />
                  </Suspense>
                </div>
              )}
              {k === mediaAt && audios.length > 0 && (
                <div className="row agent iw-row">
                  <span className="avatar-space" />
                  <Suspense fallback={null}>
                    <Audios panel={panel} audios={audios} />
                  </Suspense>
                </div>
              )}
              {k === mediaAt && videos.length > 0 && (
                <div className="row agent iw-row">
                  <span className="avatar-space" />
                  <Suspense fallback={null}>
                    <Videos panel={panel} videos={videos} />
                  </Suspense>
                </div>
              )}
            </Fragment>
          ))}
          {showActions && (
            <div className="row agent turn-actions-row" style={working ? { visibility: "hidden" } : undefined} aria-hidden={working || undefined}>
              <span className="avatar-space" />
              <TurnActions panel={panel} turn={turn} who={who} rating={ratingOf.get(m.id)} latest={latest && !redone.has(m.id)} />
            </div>
          )}
        </div>
      );
    }
    // ↻: the human asked an agent to answer again; a line, not a bubble.
    if (m.from === "you" && m.asks?.includes("redo")) {
      const to = byId.get(m.to?.[0] ?? "") ?? (m.reply_to ? byId.get(m.reply_to.from) : undefined);
      return (
        <div key={m.id} className="redo-line" data-msg={m.id}>
          <Icon name="reload" size={12} /> {tr("act.redoLine", { alias: to?.alias ?? "agent" })}
        </div>
      );
    }
    const prev = messages[i - 1];
    const first = !prev || prev.from !== m.from || prev.kind === "system" || prev.kind === "guard" || !!m.turn;
    return (
      <MessageView key={m.id} panel={panel} m={m} who={byId.get(m.from)} byId={byId} first={first} aliases={aliases} threads={threadCounts.get(m.id) ?? 0} poll={m.kind === "poll" || m.kind === "poll_closed" ? pollById.get(m.poll) : undefined} queued={queued.has(m.id)} />
    );
  };
  return (
    <div className="ws-log-wrap">
    <div
      className="ws-log"
      ref={box}
      // What a hover shows (a reply's model, time, number) follows the pointer moving, not the log
      // scrolling under a still pointer: new messages coming made those fade in and out (a flicker).
      onMouseMove={(e) => hovered(e.target as HTMLElement)}
      onMouseLeave={() => hovered(null)}
      onMouseUp={(e) => {
        const at = { x: e.clientX, y: e.clientY };
        setTimeout(() => readSelection(at));
      }}
      onKeyUp={(e) => e.shiftKey && readSelection()}
      // Right-click a message: reply to it, discuss it (whole or the selected part), copy.
      onContextMenu={(e) => {
        const el = (e.target as HTMLElement).closest<HTMLElement>("[data-msg]");
        if (!el || (e.target as HTMLElement).closest("a, input, textarea, .loc-tag")) return;
        const msg = messages.find((x) => x.id === el.dataset.msg);
        if (!msg || (msg.kind !== "text" && msg.kind !== "doc" && !(msg.kind === "run" && planCardOf(panel, msg)))) return;
        e.preventDefault();
        const quote = msg.kind === "text" ? quoteIn(el) : "";
        setPick(null);
        setMenu({ x: e.clientX, y: e.clientY, msg, threadable: el.dataset.threadable !== undefined, quote });
      }}
      onWheel={(e) => follow.input(e.deltaY < 0)}
      onTouchStart={() => follow.hold(true)}
      onKeyDown={(e) => follow.input(["ArrowUp", "PageUp", "Home"].includes(e.key) || (e.key === " " && e.shiftKey))}
      onPointerDown={() => follow.hold(true)}
      onScroll={(e) => {
        const el = e.currentTarget;
        if (follow.scrolled(el)) settle.current(el);
        else followBottom();
        takePin();
        look(false);
        setPick(null);
        setMenu(null);
      }}
      onClick={(e) => {
        const a = (e.target as HTMLElement).closest("a");
        const n = /^#msg-(\d+)$/.exec(a?.getAttribute("href") ?? "")?.[1];
        if (n) {
          e.preventDefault();
          const to = messages.find((x) => x.seq === Number(n));
          const first = messages[0]?.seq ?? Infinity;
          if (to) showInChat(to.id);
          else if (older > 0 && Number(n) < first && !recapOf(getWorkspace(panel)?.recaps, Number(n))) {
            // Kept in the chat but not fetched yet: fetched back to it, then shown.
            void loadOlder(panel, { from: Number(n) }).then(() => {
              const m = getWorkspace(panel)?.messages.find((x) => x.seq === Number(n));
              if (m) requestAnimationFrame(() => showInChat(m.id, panel));
            });
          } else {
            // Put away in a recap: its read-only view, at that message.
            const r = recapOf(getWorkspace(panel)?.recaps, Number(n));
            if (r) openRecap(panel, r.id, Number(n));
          }
          return;
        }
        if (a?.href) {
          e.preventDefault();
          openExternal(a.href);
        }
      }}
    >
      {(from > 0 || older > 0) && (
        <button className="log-earlier" onClick={earlier}>
          {tr("chat.earlier", { n: from + older })}
        </button>
      )}
      {messages.slice(from).map((m, k) => {
        const i = from + k;
        if (inTurn.has(m.id)) return null;
        // Keyed by the message, not by where it is in the slice: only the last SHOWN are drawn, so each
        // new message moves the slice on by one, and position keys had React rebuild every message
        // on screen (a flash on every send and every reply).
        return (
          <Fragment key={m.id}>
            {notes(i)}
            {/* Rewinding: this message and everything after it fade (see .rewind-cut). */}
            {m.id === cut && <div className="rewind-cut">{tr("rewind.cut")}</div>}
            {view(m, i)}
          </Fragment>
        );
      })}
      {notes(messages.length)}
      <div className="log-room" ref={room} aria-hidden />
      {pick &&
        createPortal(
          <div
            className="menu sel-actions"
            role="menu"
            style={{ left: pick.x, top: pick.y }}
            ref={(el) => {
              // Keep it fully on screen: its width is only known once it is drawn.
              if (!el) return;
              const w = el.offsetWidth, h = el.offsetHeight;
              el.style.left = `${Math.max(8, Math.min(pick.x, window.innerWidth - w - 8))}px`;
              el.style.top = `${Math.min(pick.y, window.innerHeight - h - 8)}px`;
            }}
            onMouseDown={(e) => e.preventDefault()}
          >
            {/* Answered in the chat, the agents told exactly which words of which message. */}
            <button
              role="menuitem"
              onClick={() => {
                quoteInBox(panel, pick.msg, pick.quote);
                window.getSelection()?.removeAllRanges();
                setPick(null);
              }}
            >
              <Icon name="reply" size={14} /> {tr("menu.replyThis")} <kbd>R</kbd>
            </button>
            {/* Translating is the 文A button under the answer now, the whole of it sentence by sentence;
                translations made here before still show under their messages. */}
            <button
              role="menuitem"
              className="sel-discuss"
              onClick={() => {
                openThreadsFor(panel, pick.msg, 0, pick.quote);
                window.getSelection()?.removeAllRanges();
                setPick(null);
              }}
            >
              <Icon name="thread" size={14} /> {tr("menu.discussThis")}
            </button>
          </div>,
          document.body,
        )}
      {menu && <MessageMenu panel={panel} menu={menu} threads={threads} onClose={() => setMenu(null)} />}
    </div>
      {(() => {
        // "↑ @codex: 3 updates above", one per agent: its held turns with more than they show, or
        // (at the bottom) what it wrote above the view. A click shows that agent's alone and goes
        // to the first of it, the others still held.
        const ups = new Map<string, { n: number; first: string; held: boolean }>();
        for (const f of freeze.values()) {
          if (!f.pending.length) continue;
          const u = ups.get(f.agent) ?? { n: 0, first: f.pending[0], held: true };
          ups.set(f.agent, { ...u, n: u.n + f.pending.length });
        }
        for (const [agent, ids] of above) if (!ups.has(agent)) ups.set(agent, { n: ids.length, first: ids[0], held: false });
        if (!ups.size) return null;
        return (
          <div className="to-updates-list">
            {[...ups].map(([agent, u]) => (
              <button key={agent} className="to-updates" onClick={() => (u.held ? releaseOf(agent, u.first) : goTo(u.first))}>
                <Icon name="up" size={14} /> {tr("chat.updates", { who: "@" + (byId.get(agent)?.alias ?? "agent"), n: u.n })}
              </button>
            ))}
          </div>
        );
      })()}
      {(() => {
        // Permissions and questions in held turns: over the composer at once, one at a time.
        const asks = [...freeze.values()].flatMap((f) => f.asks).map((id) => messages.find((x) => x.id === id)).filter((x): x is Msg => !!x);
        if (!asks.length) return null;
        const at = asks[Math.min(permAt, asks.length - 1)];
        return (
          <div className="perm-bar">
            <MessageView panel={panel} m={at} who={byId.get(at.from)} byId={byId} first aliases={aliases} threads={0} />
            <div className="perm-bar-acts">
              {asks.length > 1 && (
                <button className="link-btn" onClick={() => setPermAt((k) => (k + 1) % asks.length)}>
                  {tr("chat.permMore", { n: asks.length - 1 })}
                </button>
              )}
              <button className="link-btn" onClick={() => (releaseAll(), showInChat(at.id, panel))}>
                {tr("chat.permGo")}
              </button>
            </div>
          </div>
        );
      })()}
      {away !== null && (
        <button className="to-latest" onClick={() => (releaseAll(), toLatest())}>
          <Icon name="down" size={14} /> {unseen ? tr("chat.newMessages", { n: unseen }) : tr("chat.toLatest")}
        </button>
      )}
    </div>
  );
});

/** The plan a run message shows as a card (a debate's, a swarm's), to quote it by. */
function planCardOf(panel: string, m: Msg) {
  if (m.kind !== "run") return undefined;
  const ws = getWorkspace(panel);
  return debateOf(panel, m) ?? swarmPlans(ws).find((p) => p.id === m.plan);
}

/** The debate a run message is about, if it is one: its plan in this chat. */
function debateOf(panel: string, m: Msg) {
  if (m.kind !== "run") return undefined;
  const p = (getWorkspace(panel)?.todo_lists ?? []).find((l) => l.id === m.plan);
  return p?.from?.debate ? p : undefined;
}

function MessageMenu({ panel, menu, threads, onClose }: { panel: string; menu: CtxMenu; threads: Thread[]; onClose: () => void }) {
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
  const m = menu.msg;
  // A debate's or a swarm's card: quoted as its plan.
  const debate = planCardOf(panel, m);
  const text = m.kind === "text" ? m.text : "";
  const hasWhole = threads.some((t) => t.msg === m.id && t.whole);
  const act = (f: () => void) => () => (f(), onClose());
  // Put the chat away up to here (#55): only when everyone is idle and nothing waits.
  const ws = useWorkspace(panel);
  const blocked = recapBlocked(ws);
  const doubted = ws?.doubts?.some((d) => d.msg === m.id && !d.ask && d.state !== "checking");
  return createPortal(
    <div
      className="menu ctx-menu"
      role="menu"
      style={{ left: menu.x, top: menu.y }}
      ref={(el) => {
        // Keep it fully on screen: its size is only known once it is drawn.
        if (!el) return;
        el.style.left = `${Math.max(8, Math.min(menu.x, window.innerWidth - el.offsetWidth - 8))}px`;
        el.style.top = `${Math.max(8, Math.min(menu.y, window.innerHeight - el.offsetHeight - 8))}px`;
      }}
      onContextMenu={(e) => e.preventDefault()}
    >
      {/* A debate's card: into the chat box as a reference to its plan (the agents can read it whole). */}
      {debate ? (
        <button role="menuitem" onClick={act(() => addToChat(panel, { ref: { kind: "todo", id: debate.id, title: debate.name } }))}>
          <Icon name="quote" size={14} /> {tr("ref.add")}
        </button>
      ) : (
      <>
      <button role="menuitem" onClick={act(() => quoteInBox(panel, m.id))}>
        <Icon name="reply" size={14} /> {tr("menu.reply")}
      </button>
      {menu.quote && (
        <button role="menuitem" onClick={act(() => (quoteInBox(panel, m.id, menu.quote), window.getSelection()?.removeAllRanges()))}>
          <Icon name="reply" size={14} /> {tr("menu.replySelection")}
        </button>
      )}
      {m.kind === "doc" && (
        <>
          <button role="menuitem" onClick={act(() => send({ t: "doc_open", panel, doc: m.doc }))}>
            <Icon name="doc" size={14} /> {tr("menu.openBeside")}
          </button>
          <button role="menuitem" onClick={act(() => send({ t: "doc_open_window", panel, doc: m.doc }))}>
            <Icon name="open" size={14} /> {tr("menu.openWindow")}
          </button>
        </>
      )}
      {m.from === "you" && (
        <button role="menuitem" onClick={act(() => setRewinding(panel, m.id))}>
          <Icon name="rewind" size={14} /> {tr("menu.rewind")}
        </button>
      )}
      {m.from !== "you" && m.kind === "text" && !m.streaming && (
        doubted ? (
          <button role="menuitem" onClick={act(() => send({ t: "doubt_clear", panel, msg: m.id }))}>
            <Icon name="flag" size={14} /> {tr("menu.undoubt")}
          </button>
        ) : (
          <button role="menuitem" onClick={act(() => (quoteInBox(panel, m.id, menu.quote ?? "", true), window.getSelection()?.removeAllRanges()))} title={tr("menu.doubtHint")}>
            <Icon name="flag" size={14} /> {menu.quote ? tr("menu.doubtSelection") : tr("menu.doubt")}
          </button>
        )
      )}
      {menu.threadable && (
        <button role="menuitem" onClick={act(() => openWholeThread(panel, m.id, threads))}>
          <Icon name="thread" size={14} /> {hasWhole ? tr("menu.openWholeThread") : tr("menu.discussWhole")}
        </button>
      )}
      {menu.threadable && menu.quote && (
        <button role="menuitem" onClick={act(() => (openThreadsFor(panel, m.id, 0, menu.quote), window.getSelection()?.removeAllRanges()))}>
          <Icon name="thread" size={14} /> {tr("menu.discussSelection")}
        </button>
      )}
      {/* A document's card has no text of its own to copy. */}
      {m.kind !== "doc" && (
        <button role="menuitem" onClick={act(() => void copyText(menu.quote || text))}>
          <Icon name="copy" size={14} /> {menu.quote ? tr("menu.copySelection") : tr("menu.copyWhole")}
        </button>
      )}
      </>
      )}
      {!m.streaming && (
        <>
          <div className="menu-sep" />
          <button role="menuitem" disabled={!!blocked} title={blocked ?? tr("recap.menuHint")} onClick={act(() => askRecap(panel, m.seq, false))}>
            <Icon name="recap" size={14} /> {tr("recap.menu")}
          </button>
        </>
      )}
    </div>,
    document.body,
  );
}

// A turn's parts come in a new array every time the chat changes; it is the same turn if its
// messages are the same objects (an unchanged message keeps its object).
function sameProps<P extends object>(a: P, b: P) {
  for (const k in a) {
    const x = a[k] as unknown, y = b[k] as unknown;
    if (x === y) continue;
    if (!Array.isArray(x) || !Array.isArray(y) || x.length !== y.length || x.some((v, i) => v !== y[i])) return false;
  }
  return true;
}

/** A ⚙ line of a plan: the swarm plan's note when it is one of the swarm's (the chat keeps only its latest), else the line. */
function SwarmAt({ panel, plan, line }: { panel: string; plan: string; line: Msg & { kind: "run" } }) {
  const ws = useWorkspace(panel);
  const p = useMemo(() => swarmPlans(ws).find((x) => x.id === plan), [ws?.todo_lists, ws?.leads, plan]);
  // Its first line in the chat is its card (progress, updated in place); its latest asks for the human when it must.
  // Its first and latest lines that are in the chat (one waiting for a busy worker isn't yet), as the chat keeps them.
  const queued = new Set((ws?.round?.waiting ?? []).flatMap((w) => w.msgs));
  const first = ws?.messages.find((m) => m.kind === "run" && m.plan === plan && !queued.has(m.id))?.id;
  const last = ws?.messages.findLast((m) => m.kind === "run" && m.plan === plan && !queued.has(m.id))?.id;
  // The card on its first line, what it asks on its latest: each once.
  if (ws && p) return line.id === first || line.id === last ? <div className="sw-at" data-msg={line.id}>{line.id === first && <SwarmCard panel={panel} ws={ws} plan={p} />}{line.id === last && <SwarmNote panel={panel} ws={ws} plan={p} />}</div> : null;
  if (!line.text) return null;
  return <div className={`m-sys m-run${line.woke ? " woke" : ""}`} title={line.brief || undefined}>{line.text}</div>;
}

const MessageView = memo(function MessageView({
  panel,
  m,
  who,
  byId,
  first,
  aliases,
  threads,
  group,
  poll,
  parts,
  partThreads,
  head,
  queued,
  changes,
}: {
  panel: string;
  m: Msg;
  who?: Member;
  byId: Map<string, Member>;
  first: boolean;
  aliases: Record<string, string>;
  /** Threads opened on this message. */
  threads: number;
  /** For the first of several tool calls in a row: all of them, shown as one line. */
  group?: Msg[];
  /** For a poll message: the poll. */
  poll?: Poll;
  /** An agent's whole turn in one bubble: its text messages, each a part of it. */
  parts?: Msg[];
  /** Threads per message, for the parts. */
  partThreads?: Map<string, number>;
  /** The turn's first message: the header shows its time and usage. */
  head?: Msg;
  /** A human message still waiting for busy agents. */
  queued?: boolean;
  /** With `group`, a turn's whole summary line: the changes its edits made. */
  changes?: Msg[];
}) {
  const accounts = useAllAccounts();

  if (m.kind === "knowledge") return <KnowledgeChangeView panel={panel} msg={m.id} c={m.change} />;
  if (m.kind === "poll") return poll ? <div className="row poll-row" data-msg={m.id}><PollCard panel={panel} p={poll} byId={byId} /></div> : null;
  if (m.kind === "poll_closed")
    return poll ? (
      <button className="m-sys m-poll-closed" onClick={() => showInChat(poll.msg)} title={tr("poll.jumpToCard")}>
        <Icon name="poll" size={14} /> {tr("poll.endedLine", { num: poll.num, outcome: outcome(poll) })}
      </button>
    ) : null;

  if (m.from === "you" && m.kind === "text") {
    const to = m.to?.length ? m.to.map((id) => "@" + (byId.get(id)?.alias ?? "?")).join(" ") : tr("outputs.all");
    return (
      <div className="row you">
        <div className="bubble-col">
          {m.via ? (
            <DocSubmission via={m.via} panel={panel} />
          ) : (
            <div className="bubble you" data-msg={m.id}>
              {m.reply_to && <ReplyQuote panel={panel} r={m.reply_to} byId={byId} />}
              {m.text && <div className="md" dangerouslySetInnerHTML={{ __html: renderMarkdown(m.text, aliases, true, true) }} />}
              <DoubtResults panel={panel} msg={m.id} question />
              <Translations panel={panel} m={m} />
              {[...(m.sel ? [m.sel] : []), ...(m.sels ?? [])].map((s, i) => (
                <SelTag key={i} sel={s} />
              ))}
              {!!(m.files?.length || m.refs?.length || m.asks?.length || m.spells?.length || m.skill) && (
                <div className="bubble-files">
                  {m.asks?.map((a) => (
                    <AskChip key={a} a={a} />
                  ))}
                  {m.spells?.map((x) => (
                    <SpellChip key={x.name} s={x} />
                  ))}
                  {m.skill && <SkillChip name={m.skill} />}
                  {/* A picture opens under its row in Materials, beside the chat, not in a tab of its own. */}
                  {m.files?.map((f) => (
                    <FileChip key={f} panel={panel} path={f} onOpen={isImagePath(f) ? () => previewInDrawer(panel, { preview: `img:${m.id}/${f}` }) : undefined} onQuote={() => addToChat(panel, mediaPayload(panel, f))} />
                  ))}
                  {m.refs?.map((r) => (
                    <RefChip key={`${r.kind}/${r.id}/${r.item ?? ""}`} panel={panel} r={r} />
                  ))}
                </div>
              )}
            </div>
          )}
          <div className="meta">
            <span className="message-number">#{m.seq}</span>{" · "}
            {queued ? (
              <>
                <span className="queued">{tr("queue.queued")}</span>
                {/* Not sent yet: it can come back to the box to be changed or dropped. */}
                <button className="unqueue" onClick={() => send({ t: "ws_unqueue", panel, msg: m.id })} title={tr("queue.unqueueHint")}>
                  {tr("queue.unqueue")}
                </button>
              </>
            ) : (
              <MessageDelivery panel={panel} msg={m.id} to={to} ts={m.ts} />
            )}
          </div>
        </div>
      </div>
    );
  }
  if (m.kind === "system") return <div className="m-sys">{m.text}</div>;
  if (m.kind === "changes" && !changes) return <ChangesCard panel={panel} id={m.changes} files={m.changed} msg={m.id} threads={threads} />;
  if (m.kind === "run") {
    // A swarm plan's latest line: the plan's card in its place.
    if (m.plan && !m.plan.startsWith("wf:")) return <SwarmAt panel={panel} plan={m.plan} line={m} />;
    if (!m.text) return null;
    const wf = m.plan.startsWith("wf:") ? m.plan.slice(3) : null;
    return (
      <div className={`m-sys m-run${m.woke ? " woke" : ""}`} title={m.brief || undefined}>
        {m.text}
        {wf && WORKFLOWS && (
          <button className="link-btn" onClick={() => openTasks({ workflow: wf, edit: true })}>
            {" "}{tr("wf.openDraft")}
          </button>
        )}
      </div>
    );
  }
  if (m.kind === "relogin") {
    return (
      <div className={`m-guard m-relogin${m.resolved ? " done" : ""}`}>
        <span>
          <Icon name="key" size={14} /> {tr("acct.needsRelogin", { name: m.name })}
          <span className="dim">{m.resolved ? "　" + tr("acct.reloggedIn") : `　${m.text.slice(0, 120)}`}</span>
        </span>
        {!m.resolved && (
          <span className="acts">
            <button onClick={() => send({ t: "account_login", account: m.account })}>{tr("acct.relogin")}</button>
          </span>
        )}
      </div>
    );
  }

  if (m.kind === "guard") {
    return (
      <div className={`m-guard${m.resolved ? " done" : ""}`}>
        <span><Icon name="warn" size={14} /> {m.text}</span>
        {!m.resolved && (
          <span className="acts">
            <button onClick={() => send({ t: "ws_stop", panel })}>{tr("common.stop")}</button>
          </span>
        )}
      </div>
    );
  }

  const diagram = useIsDiagram(m.kind === "doc" ? m.doc : null);
  const account = first && who ? accountName(accounts, who) : null;
  let body: React.ReactNode;
  switch (m.kind) {
    case "text":
      body = (
        <div className="bubble agent">
          {(parts ?? [m]).map((p) =>
            p.kind !== "text" ? null : <TextPart key={p.id} panel={panel} m={p} who={who} byId={byId} aliases={aliases} showNumber threads={partThreads?.get(p.id) ?? (p.id === m.id ? threads : 0)} />,
          )}
        </div>
      );
      break;
    case "todo":
      body = <TodoPlan panel={panel} m={m} />;
      break;
    case "think":
      body = <ThinkLine panel={panel} m={m} tools={(group ?? []) as ToolMsg[]} />;
      break;
    case "tool":
    case "changes":
      body = changes ? <TurnTools panel={panel} tools={group as ToolMsg[]} changes={changes as ChangesMsg[]} threads={partThreads} /> : group && group.length > 1 ? <ToolGroup tools={group} /> : <ToolView m={m} />;
      break;
    case "permission":
      body = (
        <div className={`m-perm st-${m.state}`}>
          <div className="m-perm-head">
            {tr("perm.wantsBefore")}<b>{m.tool}</b>{tr("perm.wantsAfter")}
          </div>
          <code className="m-perm-sum">{m.summary || m.tool}</code>
          {m.detail && m.detail !== m.summary && (
            <details>
              <summary>{tr("perm.details")}</summary>
              <pre>{m.detail}</pre>
            </details>
          )}
          {m.state === "pending" ? (
            <div className="m-perm-acts">
              <button className="yes" onClick={() => send({ t: "ws_perm", request_id: m.request_id, decision: "allow" })}>
                {tr("perm.allow")}
              </button>
              <button onClick={() => send({ t: "ws_perm", request_id: m.request_id, decision: "always" })}>{tr("perm.always")}</button>
              <button className="no" onClick={() => send({ t: "ws_perm", request_id: m.request_id, decision: "deny" })}>
                {tr("perm.deny")}
              </button>
            </div>
          ) : (
            <div className="m-perm-state">
              <Icon name={m.state === "denied" ? "close" : "check"} size={13} /> {m.state === "allowed" ? tr("perm.allowed") : m.state === "always_allowed" ? tr("perm.alwaysAllowed") : tr("perm.denied")}
            </div>
          )}
        </div>
      );
      break;
    case "doc":
      body = (
        <button
          className="m-doc"
          data-msg={m.id}
          onClick={() => previewInDrawer(panel, { doc: m.doc })}
          title={tr("doc.previewHere")}
        >
          <span className="m-doc-ic" aria-hidden="true">
            <Icon name={diagram ? "diagram" : "doc"} size={15} />
          </span>
          <span className="m-doc-text">
            <b>{m.title}</b>
            <span>
              {m.updated ? tr(diagram ? "doc.updatedDiagram" : "doc.updated") : tr(diagram ? "kind.diagram" : "kind.doc")} · {tr("doc.clickToOpen")}
            </span>
          </span>
        </button>
      );
      break;
    case "error":
      body = (
        <div className="m-err">
          <div className="md" dangerouslySetInnerHTML={{ __html: renderMarkdown(m.text, {}) }} />
        </div>
      );
      break;
  }
  return (
    <div className={`row agent${first ? " first" : ""}`}>
      {first ? <Avatar m={who} /> : <span className="avatar-space" />}
      <div className="agent-col">
        {first && (
          <div className="name">
            <b style={{ color: who ? colorFor(who.id) : undefined }}>@{who?.alias ?? "agent"}</b>
            <span>{[who && modelLabel(who), account].filter(Boolean).join(" · ")}</span>
            <TurnTime m={head ?? m} />
            {(head ?? m).usage && <UsageTag u={(head ?? m).usage!} />}
          </div>
        )}
        {body}
        <Translations panel={panel} m={m} />
      </div>
    </div>
  );
}, sameProps);

/** One text message inside an agent's turn bubble: right-click, threads and quotes work per part. */
/** A message with its translation (its 文A button): laid out as it is, each paragraph, heading or
 *  list item followed by a dim line of its sentences' translations, in order. A bar while it is
 *  being made; nothing under a part already in the language. */
function bilingualHtml(text: string, bi: Bilingual | undefined, aliases: Record<string, string>): string {
  const got = new Map((bi?.src ?? []).map((s, i) => [s, bi?.dst[i]]));
  const under = (sentences: string[]) => {
    const dst = sentences.map((s) => got.get(s));
    if (dst.some((d) => d === undefined)) return bi?.error ? "" : '<div class="m-bi making"></div>';
    if (dst.every((d, i) => d!.trim() === sentences[i].trim())) return "";
    const joined = dst.map((d) => d!.trim()).reduce((a, d) => (!a ? d : /[\u3000-\u9fff\uff00-\uffef]$/.test(a) || /^[\u3000-\u9fff\uff00-\uffef]/.test(d) ? a + d : `${a} ${d}`), "");
    return `<div class="m-bi">${renderMarkdown(joined, aliases, false, false)}</div>`;
  };
  const html = piecesOf(text)
    .map((p) => {
      if ("raw" in p) return renderMarkdown(p.raw, aliases, false, true);
      if (p.kind === "h") return renderMarkdown(`${"#".repeat(p.depth)} ${p.sentences[0] ?? ""}`, aliases, false, true) + under(p.sentences);
      if (p.kind === "p") return renderMarkdown(p.text, aliases, false, true) + under(p.sentences);
      const items = p.items.map((it) => `<li>${renderMarkdown(it.text, aliases, false, true)}${under(it.sentences)}</li>`).join("");
      return p.ordered ? `<ol start="${p.start}">${items}</ol>` : `<ul>${items}</ul>`;
    })
    .join("");
  return bi?.error ? `${html}<div class="m-bi-err">${DOMPurify.sanitize(bi.error)}</div>` : html;
}

function TextPart({ panel, m, who, byId, aliases, showNumber, threads }: { panel: string; m: Extract<Msg, { kind: "text" }>; who?: Member; byId: Map<string, Member>; aliases: Record<string, string>; showNumber: boolean; threads: number }) {
  const lang = useShownTranslation(m.id);
  const part = useRef<HTMLDivElement>(null);
  // Its new words fade in as they come; after every render, as the HTML is drawn anew.
  useLayoutEffect(() => fadeIn(part.current, m.id, m.streaming));
  // While it is being written it never gets shorter: a table laying its columns out again as words
  // come made it a line shorter, then taller, and the log following its end shook with it. Let go
  // when the reply is done.
  // Held by a ResizeObserver: the HTML is patched in place as words come, between renders.
  useLayoutEffect(() => {
    const el = part.current;
    if (!el || !m.streaming) return;
    let tallest = el.offsetHeight;
    el.style.minHeight = `${tallest}px`;
    const ro = new ResizeObserver(() => {
      if (el.offsetHeight > tallest) el.style.minHeight = `${(tallest = el.offsetHeight)}px`;
    });
    ro.observe(el);
    return () => (ro.disconnect(), void (el.style.minHeight = ""));
  }, [m.streaming]);
  // Gone from the view (the chat left mid-reply): its fade let go. A moment later, and only if it
  // is still this drawing's: drawn again elsewhere (a remount) it goes on, nothing played twice.
  useEffect(() => {
    const el = part.current;
    return () => void setTimeout(() => forget(m.id, el));
  }, [m.id]);
  return (
    <div ref={part} className="bubble-part" data-msg={m.id} data-threadable={!m.streaming && who ? "" : undefined}>
      {showNumber && (
        <div className="message-number part-number" title={time(m.ts)}>
          #{m.seq}
          <span className="part-time"> · {time(m.ts)}</span>
        </div>
      )}
      {m.from_thread && (
        <button className="from-thread" onClick={() => openThreads(panel, { view: { kind: "thread", id: m.from_thread!.thread }, msg: null })}>
          <Icon name="bring" size={13} /> {tr("thread.conclusionOf", { num: m.from_thread.num })}
        </button>
      )}
      {m.reply_to && <ReplyQuote panel={panel} r={m.reply_to} byId={byId} />}
      {/* While it streams, a reply's opening `↩#12` isn't turned into the quote yet: hide it. */}
      {lang && !m.streaming ? (
        <div className="md md-bi" dangerouslySetInnerHTML={{ __html: bilingualHtml(m.text, m.bilingual?.find((b) => b.to === lang), aliases) }} />
      ) : m.text.includes("```openui") ? (
        // OpenUI blocks drawn as components between the markdown around them.
        splitOpenUI(m.streaming ? m.text.replace(/^\s*↩\s*#\d+\s*/, "") : m.text).map((x, i, all) =>
          x.ui !== undefined ? (
            <Suspense key={i} fallback={<pre className="oui-raw">{x.ui}</pre>}>
              <OpenUIBlock src={x.ui} done={!!x.done || !m.streaming} panel={panel} msg={m.id} alias={who?.alias} whole={m.text} />
            </Suspense>
          ) : (
            <LiveHtml key={i} className="md" {...(m.streaming && i === all.length - 1 ? liveProps(x.md ?? "", aliases) : { html: renderMarkdown(x.md ?? "", aliases, false, true) })} />
          ),
        )
      ) : (
        <LiveHtml className="md" {...(m.streaming ? withCaret(liveProps(m.text, aliases)) : { html: renderMarkdown(m.text, aliases, false, true) })} />
      )}
      {!m.streaming && who && threads > 0 && (
        <button
          className="thread-btn has"
          title={tr("thread.countHint", { n: threads })}
          // Keep the text selection: it becomes the quote.
          onMouseDown={(e) => e.preventDefault()}
          onClick={(e) => {
            const sel = window.getSelection();
            const bubble = e.currentTarget.parentElement!;
            const quote = sel && !sel.isCollapsed && bubble.contains(sel.anchorNode) ? sel.toString().trim() : "";
            openThreadsFor(panel, m.id, threads, quote);
          }}
        >
          <Icon name="thread" size={13} /> {threads}
        </button>
      )}
      {!m.streaming && who && <DoubtResults panel={panel} msg={m.id} />}
    </div>
  );
}

function MessageDelivery({ panel, msg, to, ts }: { panel: string; msg: string; to: string; ts: number }) {
  const marked = useWorkspace(panel)?.doubts?.some((d) => d.ask === msg && !d.thread);
  return <>{!marked && `→ ${to} · `}{time(ts)}</>;
}

/** Findings belong to the questions that raised them. Older checks can still open their thread. */
function DoubtResults({ panel, msg, question = false }: { panel: string; msg: string; question?: boolean }) {
  const doubts = useWorkspace(panel)?.doubts?.filter((d) => question ? d.ask === msg : !d.ask && d.msg === msg);
  if (!doubts?.length) return null;
  return doubts.map((d) => {
    const label = d.state === "pending" ? tr("doubt.pending") : d.state === "checking" ? tr("doubt.checkingShort") : d.state === "failed" ? tr("doubt.failed", { why: d.error ?? "" }) : tr(`doubt.v.${d.verdict}`);
    const cls = `doubt-flag ${d.state}${d.verdict ? " " + d.verdict : ""}`;
    const badge = <><Icon name={d.state === "checking" ? "busy" : "flag"} size={13} /> {label}</>;
    if (d.report) {
      return (
        <details className="doubt-result" key={d.msg}>
          <summary className={cls}>{badge}</summary>
          <div className="md" dangerouslySetInnerHTML={{ __html: renderMarkdown(d.report, {}) }} />
        </details>
      );
    }
    if (d.thread) {
      const id = d.thread;
      return <button key={d.msg} className={cls} onClick={() => openThreads(panel, { view: { kind: "thread", id }, msg: null })}>{badge}</button>;
    }
    return <span key={d.msg} className={cls} title={d.state === "pending" ? tr("doubt.pendingHint") : undefined}>{badge}</span>;
  });
}

type ToolMsg = Extract<Msg, { kind: "tool" }>;

/** Tools that change a file: theirs is a change to look over (DiffView). */
const EDITS = new Set(["Edit", "Write", "MultiEdit", "NotebookEdit"]);
/** The change an edit made, in its turn's record: the floating diff, at that file. Until the turn ends there is none yet. */
function showEdit(el: HTMLElement, m: ToolMsg) {
  const panel = el.closest<HTMLElement>("[data-panel]")?.dataset.panel;
  const msgs = panel ? getWorkspace(panel)?.messages ?? [] : [];
  const path = m.summary.split(/\s/)[0];
  const at = msgs.findIndex((x) => x.id === m.id);
  const card = msgs.slice(at + 1).find((x): x is Extract<Msg, { kind: "changes" }> => x.kind === "changes" && x.from === m.from && x.changed.some((f) => f.path === path || f.path.endsWith(`/${path}`) || path.endsWith(f.path)));
  // None: its turn is still going (the record is made when it ends, though it may have said things
  // since), or the record is gone. The turn's state says which; what it said after doesn't.
  const st = getWorkspace(panel ?? "")?.members.find((x) => x.id === m.from)?.status;
  const busy = !!st && st !== "idle";
  const later = msgs.slice(at + 1).some((x) => x.from === m.from && x.kind === "text");
  if (!panel || !card) return toast(tr(busy || !later ? "diff.notYet" : "diff.gone"));
  const f = card.changed.find((f) => f.path === path || f.path.endsWith(`/${path}`) || path.endsWith(f.path));
  openDiff(panel, card.changes, f?.path);
}

/** A tool's name as shown. Chats saved before 0.1.77 have an emoji in front of Recursion's own
 *  tools (💬 Read the chat); the app's icons are Lucide's now, so it goes. */
export const toolName = (name: string) => name.replace(/^(?:📐|💬|📚|🌐|⌨|📄|📊|☑)\uFE0F?\s+/u, "");

/** The row and the part the pointer is over, marked `.hov` (shown as a hover would be): set as
 *  the pointer moves, left as they are while the log scrolls under it. */
const hov: { row: Element | null; part: Element | null } = { row: null, part: null };
function hovered(el: HTMLElement | null) {
  const row = el?.closest(".row.agent") ?? null;
  const part = el?.closest(".bubble-part") ?? null;
  if (row !== hov.row) (hov.row?.classList.remove("hov"), row?.classList.add("hov"), (hov.row = row));
  if (part !== hov.part) (hov.part?.classList.remove("hov"), part?.classList.add("hov"), (hov.part = part));
}

/** The line for the tool call under way, while the calls are folded: no command, path or content
 *  flashing by (each call replaces the last in a moment). What a command is for, when the agent
 *  said (Claude's Bash description, the detail's first paragraph); else the tool's name alone.
 *  Opened, every call shows all of it. */
function calmOf(m: ToolMsg): string {
  if (m.name !== "Bash") return "";
  const [said, rest] = m.detail.split(/\n\n/, 2);
  return rest !== undefined ? said.trim().split("\n")[0] : "";
}

function ToolView({ m, timed }: { m: Msg; timed?: boolean }) {
  const [open, setOpen] = useState(false);
  if (m.kind !== "tool") return null;
  if (m.sub || m.name === "Agent") return <SubagentView m={m} />;
  const firstLine = (m.result ?? "").split("\n").find((l) => l.trim()) ?? "";
  return (
    <div className={`m-tool${m.is_error ? " err" : ""}${timed ? " timed" : ""}`}>
      <button className="m-tool-head" onClick={() => setOpen((v) => !v)} title={tr("tool.clickToExpand")}>
        <span className="tool-ic"><Icon name={open ? "dropdown" : "expand"} size={12} /></span>
        {timed && <span className="tool-when">{time(m.ts)}</span>}
        {timed && <span className={`tool-took${m.ended && m.ended - m.ts >= 10000 ? " slow" : ""}`}>{m.ended ? took(m.ended - m.ts) : m.result == null ? "…" : "—"}</span>}
        <b>{toolName(m.name)}</b>
        {m.summary && <span className="m-tool-sum">{m.summary}</span>}
      </button>
      {EDITS.has(m.name) && m.summary && (
        <button className="m-tool-diff" onClick={(e) => showEdit(e.currentTarget, m)} title={tr("diff.toolHint")}>
          <Icon name="code" size={12} /> {tr("diff.toolOpen")}
        </button>
      )}
      {/* In a turn's list: open, what it was given and what came back, in that order; shut, one line (a failure says why). */}
      {(timed ? !open && m.is_error : true) && <div className="m-tool-res"><Icon name="result" size={12} /> {m.result == null ? tr("tool.running") : firstLine || tr("tool.noOutput")}</div>}
      {open && (
        <div className="m-tool-detail">
          {m.detail && <pre>{m.detail}</pre>}
          {m.result ? <pre className="res">{m.result}</pre> : timed && <div className="m-tool-res"><Icon name="result" size={12} /> {m.result == null ? tr("tool.running") : tr("tool.noOutput")}</div>}
        </div>
      )}
    </div>
  );
}

/** A subagent's card: what it was asked, how many tools it used, and its report folded away. */
function SubagentView({ m }: { m: ToolMsg }) {
  const [open, setOpen] = useState(false);
  const sub = m.sub;
  const working = m.result == null && !sub?.done;
  // A foreground Claude subagent's hand-back comes as the Agent call's result, not as its own lines.
  const report = sub?.report?.trim() || m.result?.trim();
  return (
    <div className={`m-tool m-sub${m.is_error ? " err" : ""}`}>
      <button className="m-tool-head" onClick={() => setOpen((v) => !v)} aria-expanded={open} title={tr(open ? "common.collapse" : "sub.expand")}>
        <span className="tool-ic"><Icon name={open ? "dropdown" : "expand"} size={12} /></span>
        {working && <Icon name="busy" size={12} />}
        <b>{m.name}</b>
        {m.summary && <span className="m-tool-sum">{m.summary}</span>}
        <span className="m-tools-n">
          {[sub?.tools ? tr("sub.tools", { n: sub.tools }) : "", working ? tr("sub.working") : report ? tr("sub.reported") : ""].filter(Boolean).join(" · ")}
        </span>
      </button>
      {open && (
        <div className="m-tool-detail">
          {report ? <div className="md m-sub-report" dangerouslySetInnerHTML={{ __html: renderMarkdown(report, {}, true) }} /> : <span className="dim">{tr(working ? "sub.noReportYet" : "sub.noReport")}</span>}
          {m.detail && (
            <details>
              <summary>{tr("sub.asked")}</summary>
              <pre>{m.detail}</pre>
            </details>
          )}
        </div>
      )}
    </div>
  );
}

/** Several tool calls in a row, as one line: what's running now, or how many and which. Click to list them. */
/** How many of a turn's tool calls show when it is opened, the latest; the rest one click away. */
const TOOLS_SHOWN = 5;

type ChangesMsg = Extract<Msg, { kind: "changes" }>;

/** When the turn began (to the ms) and how long it took; its end in the tooltip. */
function TurnTime({ m }: { m: Msg }) {
  const start = m.usage?.started ?? m.ts;
  const end = m.usage?.ended;
  return (
    <span className="turn-time" title={end ? tr("turn.timeHint", { start: timeMs(start), end: timeMs(end) }) : undefined}>
      {timeMs(start)}
      {end ? ` · ${took(end - start)}` : ""}
    </span>
  );
}

/** A turn's tool calls and changes as one folded line: "› 跑了 23 個工具（1 個失敗） · 改了 3 個檔案 +15 −15 看完整 diff ↗".
 *  Open, each call on a line of its own: when it began, how long it ran, what it was. */
function TurnTools({ panel, tools, changes, threads }: { panel: string; tools: ToolMsg[]; changes: ChangesMsg[]; threads?: Map<string, number> }) {
  const [view, setView] = useState<"shut" | "some" | "all">("shut");
  const open = view !== "shut";
  const running = tools.find((t) => t.result == null);
  const failed = tools.filter((t) => t.is_error).length;
  const files = changes.flatMap((c) => c.changed);
  const add = files.reduce((n, f) => n + f.add, 0), del = files.reduce((n, f) => n + f.del, 0);
  const last = changes[changes.length - 1];
  const n = last ? threads?.get(last.id) ?? 0 : 0;
  return (
    <div className={`m-tools turn-tools${failed ? " err" : ""}${running ? " live" : ""}`}>
      <div className="turn-sum">
        <button className="m-tool-head" onClick={() => tools.length && setView(open ? "shut" : "some")} aria-expanded={open} title={tools.length ? (open ? tr("common.collapse") : tr("tool.expandEach")) : undefined}>
          {tools.length > 0 && <span className="tool-ic"><Icon name={open ? "dropdown" : "expand"} size={12} /></span>}
          {running && !open ? (
            <>
              <Icon name="busy" size={12} />
              <b>{toolName(running.name)}</b>
              {calmOf(running) && <span className="m-tool-sum">{calmOf(running)}</span>}
              <span className="m-tools-n">{tr("tool.nth", { n: tools.indexOf(running) + 1 })}</span>
            </>
          ) : tools.length > 0 ? (
            <span className="m-tools-sum">
              {tr("tool.ran", { n: tools.length })}
              {failed > 0 && <span className="m-tools-fail">{tr("tool.ranFailed", { n: failed })}</span>}
            </span>
          ) : null}
        </button>
        {last && (
          <span className="turn-changes">
            {tools.length > 0 && <span className="dim">·</span>}
            <span>{tr("diff.card", { n: files.length })}</span>
            <span className="dash-down">+{add}</span>
            <span className="dash-up">−{del}</span>
            <button className="turn-diff" onClick={() => openDiff(panel, last.changes)} title={files.map((f) => f.path).join("\n")}>
              {tr("diff.openAll")} ↗
            </button>
            {n > 0 && (
              <button className="thread-btn has" title={tr("thread.countHint", { n })} onClick={() => openThreadsFor(panel, last.id, n, "")}>
                <Icon name="thread" size={13} /> {n}
              </button>
            )}
          </span>
        )}
      </div>
      {open && (
        <div className="m-tools-list">
          {view === "some" && tools.length > TOOLS_SHOWN && (
            <button className="m-tools-more" onClick={() => setView("all")}>
              {tr("tool.showAll", { n: tools.length - TOOLS_SHOWN, all: tools.length })}
            </button>
          )}
          {(view === "all" ? tools : tools.slice(-TOOLS_SHOWN)).map((t) => (
            <ToolView key={t.id} m={t} timed />
          ))}
          <button className="m-tools-more" onClick={() => setView("shut")}>
            {tr("tool.hide")}
          </button>
        </div>
      )}
    </div>
  );
}

export function ToolGroup({ tools }: { tools: Msg[] }) {
  // Shut (one line), open (the latest TOOLS_SHOWN), or all of them.
  const [view, setView] = useState<"shut" | "some" | "all">("shut");
  const open = view !== "shut";
  const ts = tools as ToolMsg[];
  const running = ts.find((t) => t.result == null);
  const failed = ts.filter((t) => t.is_error).length;
  const counts = new Map<string, number>();
  for (const t of ts) counts.set(toolName(t.name), (counts.get(toolName(t.name)) ?? 0) + 1);
  const names = [...counts].map(([n, c]) => (c > 1 ? `${n} ×${c}` : n)).join("、");
  return (
    <div className={`m-tools${failed ? " err" : ""}${running ? " live" : ""}`}>
      <button className="m-tool-head" onClick={() => setView(open ? "shut" : "some")} aria-expanded={open} title={open ? tr("common.collapse") : tr("tool.expandEach")}>
        <span className="tool-ic"><Icon name={open ? "dropdown" : "expand"} size={12} /></span>
        {running && !open ? (
          <>
            <Icon name="busy" size={12} />
            <b>{toolName(running.name)}</b>
            {calmOf(running) && <span className="m-tool-sum">{calmOf(running)}</span>}
            <span className="m-tools-n">{tr("tool.nth", { n: ts.indexOf(running) + 1 })}</span>
          </>
        ) : (
          <span className="m-tools-sum">
            {tr("tool.used", { n: ts.length, names })}
            {failed > 0 && <span className="m-tools-fail">　{tr("tool.failed", { n: failed })}</span>}
          </span>
        )}
      </button>
      {open && (
        <div className="m-tools-list">
          {view === "some" && ts.length > TOOLS_SHOWN && (
            <button className="m-tools-more" onClick={() => setView("all")}>
              {tr("tool.showAll", { n: ts.length - TOOLS_SHOWN, all: ts.length })}
            </button>
          )}
          {(view === "all" ? ts : ts.slice(-TOOLS_SHOWN)).map((t) => (
            <ToolView key={t.id} m={t} />
          ))}
          <button className="m-tools-more" onClick={() => setView("shut")}>
            {tr("tool.hide")}
          </button>
        </div>
      )}
    </div>
  );
}

/** The Skill picker, like the 📎 one: search by name or description, one line each, Enter or click
 *  picks. Lists what this message's recipients have, and who among them has it when not all do. */
function SkillPicker({ panel, to, picked, onPick, onClose }: { panel: string; to: Member[]; picked: string | null; onPick: (name: string) => void; onClose: (escaped?: boolean) => void }) {
  const skills = useChatSkills(panel, true);
  const [q, setQ] = useState("");
  const [sel, setSel] = useState(0);
  const list = useRef<HTMLDivElement>(null);
  const shown = useMemo(() => {
    const words = q.trim().toLowerCase().split(/\s+/).filter(Boolean);
    return (skills ?? [])
      .filter((s) => s.members.some((id) => to.some((m) => m.id === id)))
      .map((s) => {
        const name = s.name.toLowerCase(), desc = (s.description ?? "").toLowerCase();
        // Every word must be in the name or the description; hits in the name count more.
        let score = 0;
        for (const w of words) {
          if (name.startsWith(w)) score += 30;
          else if (name.includes(w)) score += 20;
          else if (desc.includes(w)) score += 1;
          else return null;
        }
        return { s, score };
      })
      .filter((x): x is { s: ChatSkill; score: number } => !!x)
      .sort((a, b) => b.score - a.score || a.s.name.localeCompare(b.s.name))
      .map((x) => x.s);
  }, [skills, q, to]);
  useEffect(() => setSel(0), [q]);
  useEffect(() => {
    list.current?.querySelector(".on")?.scrollIntoView({ block: "nearest" });
  }, [sel]);
  return (
    <div className="fp" onMouseDown={(e) => e.stopPropagation()}>
      <input
        autoFocus
        value={q}
        placeholder={tr("skill.search")}
        spellCheck={false}
        onChange={(e) => setQ(e.target.value)}
        onBlur={() => onClose()}
        onKeyDown={(e) => {
          if ((e.nativeEvent.isComposing || e.keyCode === 229)) return;
          if (e.key === "ArrowDown") return e.preventDefault(), setSel((s) => Math.min(s + 1, shown.length - 1));
          if (e.key === "ArrowUp") return e.preventDefault(), setSel((s) => Math.max(s - 1, 0));
          if (e.key === "Enter" && shown[sel]) return e.preventDefault(), onPick(shown[sel].name);
          if (e.key === "Escape") return e.preventDefault(), e.stopPropagation(), onClose(true);
        }}
      />
      <div className="fp-list" ref={list} role="listbox">
        {skills === undefined && <div className="fp-empty">{tr("skill.loading")}</div>}
        {skills !== undefined && shown.length === 0 && <div className="fp-empty">{q.trim() ? tr("skill.noMatch") : tr("skill.none")}</div>}
        {shown.map((s, i) => {
          const have = to.filter((m) => s.members.includes(m.id));
          return (
            <button
              key={s.name}
              role="option"
              aria-selected={i === sel}
              className={`sp-row${i === sel ? " on" : ""}${picked === s.name ? " picked" : ""}`}
              title={s.description}
              onMouseDown={(e) => (e.preventDefault(), onPick(s.name))}
              onMouseEnter={() => setSel(i)}
            >
              <b>{s.name}</b>
              <span className="sp-desc">{s.description}</span>
              {have.length < to.length && <em className="sp-only">{tr("skill.only", { who: have.map((m) => "@" + m.alias).join("、") })}</em>}
            </button>
          );
        })}
      </div>
    </div>
  );
}

/** The asks picker, in the Skill picker's own panel: search, one line each, ↑↓ and Enter pick.
 *  A doc, a todo list or a workflow toggle on the message; Debate starts one from what's typed. */
/** A prompt's first sentence, for a one-line hint (the whole one is its tooltip). */
const firstSentence = (p: string) => {
  const m = /^[\s\S]*?[.。!?！？](?=\s|$)/.exec(p.trim());
  return (m ? m[0] : p).replace(/\s+/g, " ").slice(0, 90);
};

/** How many times each spell (by id) was sent from this device, for the menu's most used. */
const SPELL_USES = "recursion.spellUses";
const spellUses = (): Record<string, number> => {
  try { return JSON.parse(localStorage.getItem(SPELL_USES) ?? "{}") ?? {}; } catch { return {}; }
};
const spellUsed = (ids: string[]) => {
  if (!ids.length) return;
  const n = spellUses();
  for (const id of ids) n[id] = (n[id] ?? 0) + 1;
  try { localStorage.setItem(SPELL_USES, JSON.stringify(n)); } catch { /* private window */ }
};
/** Unsearched, the menu shows this many: the most used, then the rest behind "more". */
const SPELL_TOP = 5;

function AskPicker({ cast, onPick, onClose }: { cast: SpellUse[]; onPick: (id: string) => void; onClose: (escaped?: boolean) => void }) {
  const [q, setQ] = useState("");
  const [sel, setSel] = useState(0);
  const [more, setMore] = useState(false);
  const spells = useSpells();
  const uses = useMemo(spellUses, []);
  // Everything in the menu is a spell, the human's to change (Settings › Spells); the asks of
  // older messages still show on them. The most used first (a stable sort: ties keep their order).
  const listed = spells.filter((x) => !x.hidden && !retiredSpell(x)).map((x, i) => ({ x, i, n: uses[x.id] ?? 0 }));
  listed.sort((a, b) => b.n - a.n || a.i - b.i);
  type Row = { id: string; label: string; hint: string; full?: string; cmd: string; on?: boolean };
  const all: Row[] = listed.map(({ x }) => ({ id: "spell:" + x.id, label: x.name, hint: x.action === "debate" ? tr("spell.debateNote") : x.action === "swarm" ? tr("spell.swarmNote") : firstSentence(x.prompt), full: x.prompt, cmd: "/" + x.name, on: cast.some((c) => c.name === x.name) }));
  const manage: Row = { id: "spells:manage", label: tr("spell.manage"), hint: "", cmd: "" };
  const words = q.trim().toLowerCase().replace(/^\//, "").split(/\s+/).filter(Boolean);
  const rest = all.length - SPELL_TOP;
  const shown: Row[] = words.length
    ? [...all, manage].filter((x) => words.every((w) => `${x.cmd} ${x.id} ${x.label} ${x.hint}`.toLowerCase().includes(w)))
    : more || rest <= 0
      ? [...all, manage]
      : [...all.slice(0, SPELL_TOP), { id: "spells:more", label: tr("spell.more", { n: rest }), hint: "", cmd: "" }, manage];
  useEffect(() => setSel(0), [q]);
  const pick = (id: string) => (id === "spells:more" ? setMore(true) : onPick(id));
  return (
    <div className="fp" onMouseDown={(e) => e.stopPropagation()}>
      <input
        autoFocus
        value={q}
        placeholder={tr("ask.search")}
        spellCheck={false}
        onChange={(e) => setQ(e.target.value)}
        onBlur={() => onClose()}
        onKeyDown={(e) => {
          if ((e.nativeEvent.isComposing || e.keyCode === 229)) return;
          if (e.key === "ArrowDown") return e.preventDefault(), setSel((s) => Math.min(s + 1, shown.length - 1));
          if (e.key === "ArrowUp") return e.preventDefault(), setSel((s) => Math.max(s - 1, 0));
          if (e.key === "Enter" && shown[sel]) return e.preventDefault(), pick(shown[sel].id);
          if (e.key === "Escape") return e.preventDefault(), e.stopPropagation(), onClose(true);
        }}
      />
      <div className="fp-list" role="listbox">
        {shown.length === 0 && <div className="fp-empty">{tr("ask.noMatch")}</div>}
        {shown.map((x, i) => (
          <button
            key={x.id}
            role="option"
            aria-selected={i === sel}
            className={`sp-row${i === sel ? " on" : ""}${x.on ? " picked" : ""}${x.id === "spells:manage" || x.id === "spells:more" ? " sp-manage" : ""}`}
            title={x.full || x.hint}
            onMouseDown={(e) => (e.preventDefault(), pick(x.id))}
            onMouseEnter={() => setSel(i)}
          >
            <b>{x.label}</b>
            <span className="sp-desc">{x.hint}</span>
            <em className="sp-only">{x.cmd}</em>
          </button>
        ))}
      </div>
    </div>
  );
}

/** Under way in this chat's box, above its toolbar: fetching the model, turning speech into text,
 *  or what went wrong. Recording itself fills the box with its wave (VoiceWave). */
function VoiceStrip() {
  const v = useVoice();
  if (v.s === "idle") return null;
  const mb = (n: number) => Math.round(n / 1e6);
  return (
    <div className={`cmp-voice ${v.s}`} role="status">
      {v.s === "ask" && (
        <>
          <span>{tr("voice.ask", { mb: mb(v.size) })}</span>
          <button className="cmp-voice-btn primary" onClick={() => void voiceDownload()}>{tr("voice.download")}</button>
          <button className="cmp-voice-btn" onClick={voiceCancel}>{tr("voice.cancel")}</button>
        </>
      )}
      {v.s === "downloading" && (
        <>
          <span>{tr("voice.downloading", { got: mb(v.got), total: mb(v.total) })}</span>
          <progress max={v.total || 1} value={v.got} />
        </>
      )}
      {v.s === "starting" && <span>{tr("voice.starting")}</span>}
      {v.s === "transcribing" && <span>{tr("voice.transcribing")}</span>}
      {v.s === "error" && (
        <>
          <span className="err">{tr("voice.error", { error: v.error })}</span>
          <button className="cmp-voice-btn" onClick={voiceCancel}>✕</button>
        </>
      )}
    </div>
  );
}
/** While recording, in the toolbar's row like the Claude app (the text and the box stay just as
 *  they are; the tools fade out, the border breathes): the time, a dotted line that rises with the
 *  voice, the 🎙 beside ↑ turned into ■ to stop and write it in (Enter does too, Esc throws it away). */
function VoiceWave({ since, levels, busy }: { since: number; levels: number[]; busy?: boolean }) {
  const [, tick] = useState(0);
  useEffect(() => {
    const t = window.setInterval(() => tick((n) => n + 1), 500);
    return () => window.clearInterval(t);
  }, []);
  const bars = [...Array(Math.max(0, WAVE_BARS - levels.length)).fill(0), ...levels].slice(-WAVE_BARS);
  return (
    <div className="cmp-wave" role="status" aria-label={tr("voice.recording")}>
      <span className="cmp-wave-time">{since ? fmtSecs(Math.floor((Date.now() - since) / 1000)) : "0:00"}</span>
      {busy && <span className="cmp-wave-busy">{tr("voice.transcribing")}</span>}
      <span className={`cmp-wave-bars${busy ? " busy" : ""}`} aria-hidden>
        {bars.map((l, i) => (
          <i key={i} style={{ height: `${Math.max(2, Math.round(Math.sqrt(Math.min(1, l * 3)) * 24))}px` }} />
        ))}
      </span>
    </div>
  );
}
const fmtSecs = (s: number) => `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;

/** The words being said put into the draft at `at`, with a space before or after them only
 *  between Latin words (as the finished text goes in, takeVoice). */
function livePiece(text: string, at: number, said: string, guess: string) {
  const before = text.slice(0, at), after = text.slice(at);
  const all = said + guess;
  const gap = (a?: string, b?: string) => (a && b && /[\w.,!?]/.test(a) && /\w/.test(b) ? " " : "");
  return { before, after, said, guess, lead: gap(before.slice(-1), all[0]), trail: gap(all.slice(-1), after[0]) };
}

function Composer({
  panel,
  members,
  messages,
  disabled,
  busy,
  working,
  focused,
  round,
  mode,
}: {
  panel: string;
  members: Member[];
  messages: Msg[];
  disabled: boolean;
  busy: boolean;
  /** Agents still answering, for the line above the box. */
  working: Member[];
  focused: boolean;
  round?: Round;
  mode?: ChatMode;
}) {
  // What is typed so far outlives the box: opening the drawer (or anything that remounts it)
  // must not lose it.
  const [text, setTextNow] = useState(() => drafts.get(panel)?.text ?? "");
  const setText: typeof setTextNow = (v) =>
    setTextNow((old) => {
      const next = typeof v === "function" ? v(old) : v;
      drafts.set(panel, { ...drafts.get(panel), text: next });
      return next;
    });
  const [sel, setSel] = useState(0);
  const [caret, setCaret] = useState(0);
  // Where the caret was last in the box: picking words in the chat moves the page's selection
  // away from it, and a quote still goes where the human left off.
  const caretAt = useRef(0);
  caretAt.current = caret;
  const [menuOff, setMenuOff] = useState(false);
  const ref = useRef<HTMLTextAreaElement>(null);
  // When the human last told the daemon they are typing (at most every half second).
  const typedAt = useRef(0);
  // Every message in it, for the quotes written into the box (who wrote what, by number).
  const byIdRef = useRef(new Map<string, Member>());
  byIdRef.current = new Map(members.map((x) => [x.id, x]));
  const messagesRef = useRef(messages);
  const membersRef = useRef(members);
  membersRef.current = members;
  messagesRef.current = messages;
  const [big, setBig] = useState(false);
  const [polling, setPolling] = useState(false);
  // Project files this message references (📎), and whether the picker is open.
  const [files, setFilesNow] = useState<string[]>(() => drafts.get(panel)?.files ?? []);
  const setFiles: typeof setFilesNow = (v) =>
    setFilesNow((old) => {
      const next = typeof v === "function" ? v(old) : v;
      drafts.set(panel, { text: drafts.get(panel)?.text ?? "", files: next });
      return next;
    });
  const accounts = useAccounts();
  const canvas = useChatCanvas(panel, (path) => setFiles((old) => [...old, path]),
    members.filter((m) => !m.temp_task && !m.temp_run && !m.muted && !expiredAccount(m, accounts)).map((m) => m.alias));
  const [picking, setPicking] = useState(false);
  // Files dragged in from the file manager are attached like ones picked from the computer.
  useEffect(() => {
    if (disabled) return;
    return takeDrops(panel, (paths) => {
      void grantComputerFiles(panel, paths).then((ok) => setFiles((f) => [...f, ...ok.filter((p) => !f.includes(p))]));
      ref.current?.focus();
    });
  }, [panel, disabled]);
  // Things from the 產出 drawer this message points at (dragged in, or added with ↳).
  const [refs, setRefs] = useState<OutputRef[]>([]);
  // Messages quoted in the box as doubts (their numbers).
  const [doubts, setDoubts] = useState<number[]>([]);
  // Asked of the agents from the composer's menu: a document, the todo list.
  const [asks, setAsks] = useState<Ask[]>([]);
  const [cast, setCast] = useState<SpellUse[]>([]);
  // The formatting tools shown over the text (the A in the row below), kept between sessions.
  const [fmtOn, setFmtOn] = useState(() => { try { return localStorage.getItem("cmp-fmt") === "1"; } catch { return false; } });
  useEffect(() => { try { localStorage.setItem("cmp-fmt", fmtOn ? "1" : "0"); } catch { /* private window */ } }, [fmtOn]);
  const spellList = useSpells();
  const [asking, setAsking] = useState(false);
  // A Skill the agents are to use for this message (#49).
  const [skill, setSkill] = useState<string | null>(null);
  const [skillPicking, setSkillPicking] = useState(false);
  const sameRef = (a: OutputRef, b: OutputRef) => a.kind === b.kind && a.id === b.id && a.item === b.item;
  useEffect(() => {
    if (disabled) return;
    return takeRefs(panel, (p) => {
      if ("image" in p) setFiles((f) => (f.includes(p.image) ? f : [...f, p.image]));
      else setRefs((r) => (r.some((x) => sameRef(x, p.ref)) ? r : [...r, p.ref]));
      ref.current?.focus();
    });
  }, [panel, disabled]);
  // A queued message taken back: in the box again, before what was being written, with what it
  // carried (files, references, asks, Skill, the message it answered).
  useEffect(
    () =>
      onUnqueued(panel, (m) => {
        if (m.kind !== "text") return;
        // Written in its agent's card (Parallel), it names nobody: here it has to.
        const own = membersRef.current.filter((x) => m.to?.includes(x.id)).map((x) => `@${x.alias}`);
        const said = m.parallel && own.length && !own.some((n) => m.text.includes(n)) ? `${own.join(" ")} ${m.text}` : m.text;
        setText((t) => (t.trim() ? `${said}\n${t}` : said));
        setFiles((f) => [...new Set([...(m.files ?? []), ...f])]);
        setRefs((r) => [...(m.refs ?? []).filter((x) => !r.some((y) => sameRef(x, y))), ...r]);
        setAsks((a) => [...new Set([...(m.asks ?? []), ...a])]);
        setCast((c) => [...(m.spells ?? []).filter((x) => !c.some((y) => y.name === x.name)), ...c]);
        if (m.skill) setSkill((s) => s ?? m.skill!);
        ref.current?.focus();
      }),
    [panel],
  );
  // A quote from the menus: written in at the caret on lines of its own, the caret on the line
  // right under it for the answer.
  useEffect(
    () =>
      takeQuotes(panel, ({ msg, quote, doubt }) => {
        const m = messagesRef.current.find((x) => x.id === msg);
        if (!m || (m.kind !== "text" && m.kind !== "doc")) return;
        // A doubt: quoted like an answer, what is written under it is the question about it.
        if (doubt) setDoubts((d) => (d.includes(m.seq) ? d : [...d, m.seq]));
        setText((t) => {
          const at = Math.min(caretAt.current, t.length);
          const before = t.slice(0, at), after = t.slice(at);
          const lead = !before || before.endsWith("\n\n") ? "" : before.endsWith("\n") ? "\n" : "\n\n";
          const block = lead + quoteBlock(m, quote, byIdRef.current) + "\n";
          const pos = before.length + block.length;
          caretAt.current = pos;
          requestAnimationFrame(() => {
            const box = ref.current;
            if (!box) return;
            box.focus();
            box.setSelectionRange(pos, pos);
            setCaret(pos);
          });
          return before + block + after;
        });
      }),
    [panel],
  );
  // Dictation (🎙): what was said goes in at the caret, a space apart from English words around it.
  const voice = useVoice();
  const voiceHere = voice.s !== "idle" && voice.panel === panel;
  // From the press until the text is in, one state on screen (a line coming and going above the
  // toolbar for "starting" and "transcribing" made the box jump).
  const voiceLive = voiceHere && (voice.s === "starting" || voice.s === "recording" || voice.s === "transcribing");
  // The words being said, in the box where they will go (at the caret), before the recording stops:
  // what a pause settled as it is, the rest dim until it is. The box can't be typed in meanwhile.
  const said = voiceHere && (voice.s === "recording" || voice.s === "transcribing") ? { said: voice.said, guess: voice.guess } : null;
  const live = said && (said.said || said.guess) ? livePiece(text, Math.min(caretAt.current, text.length), said.said, said.guess) : null;
  const shown = live ? live.before + live.lead + live.said + live.guess + live.trail + live.after : text;
  useEffect(
    () =>
      takeVoice(panel, (said) => {
        setText((t) => {
          const at = Math.min(caretAt.current, t.length);
          const before = t.slice(0, at), after = t.slice(at);
          const gap = (a?: string, b?: string) => (a && b && /[\w.,!?]/.test(a) && /\w/.test(b) ? " " : "");
          const piece = gap(before.slice(-1), said[0]) + said + gap(said.slice(-1), after[0]);
          const pos = before.length + piece.length;
          caretAt.current = pos;
          requestAnimationFrame(() => {
            const box = ref.current;
            if (!box) return;
            box.focus();
            box.setSelectionRange(pos, pos);
            setCaret(pos);
          });
          return before + piece + after;
        });
      }),
    [panel],
  );
  // Rewind mode: the box holds the target's text; cancelling brings back the draft from before
  // the first Rewind, however many times the target changed since.
  const rewindId = useRewinding(panel);
  const rewindAt = rewindId ? messages.findIndex((m) => m.id === rewindId) : -1;
  const draft = useRef<{ text: string; files: string[]; refs: OutputRef[]; asks: Ask[]; cast: SpellUse[]; skill: string | null } | null>(null);
  const shownRewind = useRef<string | null>(null);
  const fill = (t: string) => {
    setText(t);
    requestAnimationFrame(() => {
      const el = ref.current;
      if (!el) return;
      el.focus();
      el.selectionStart = el.selectionEnd = t.length;
      setCaret(t.length);
    });
  };
  const leaveRewind = (restore: boolean) => {
    const d = draft.current;
    draft.current = shownRewind.current = null;
    setRewinding(panel, null);
    if (restore && d) {
      setFiles(d.files);
      setRefs(d.refs);
      setAsks(d.asks);
      setCast(d.cast);
      setSkill(d.skill);
      fill(d.text);
    }
  };
  useEffect(() => {
    if (!rewindId || rewindId === shownRewind.current) return;
    const m = messages[rewindAt];
    if (!m || m.kind !== "text") return;
    if (!shownRewind.current) draft.current = { text, files, refs, asks, cast, skill };
    shownRewind.current = rewindId;
    setHist(null);
    setFiles(m.files ?? []);
    setRefs(m.refs ?? []);
    // What it asked for (Let me pick, a skill) comes back with it, and goes again unless taken off.
    setAsks((m.asks ?? []).filter((a) => a !== "redo"));
    setCast(m.spells ?? []);
    setSkill(m.skill ?? null);
    fill(m.text);
  }, [rewindId]);
  // The target went away meanwhile (rewound elsewhere, say).
  useEffect(() => {
    if (rewindId && rewindAt < 0 && shownRewind.current) {
      toast(tr("chat.err.rewindGone"));
      leaveRewind(true);
    }
  }, [rewindId, rewindAt]);
  const doomed = rewindAt < 0 ? 0 : messages.slice(rewindAt + 1).filter((m) => m.kind === "text").length;
  // ↑ / ↓ in an empty box walk through what the human sent in this chat, newest first.
  const sent = useMemo(() => {
    const out: string[] = [];
    for (const m of messages) if (m.from === "you" && m.kind === "text" && m.text.trim() && out[out.length - 1] !== m.text) out.push(m.text);
    return out;
  }, [messages]);
  const [hist, setHist] = useState<number | null>(null);
  const recall = (i: number | null) => {
    setHist(i);
    const t = i === null ? "" : sent[i];
    setText(t);
    requestAnimationFrame(() => {
      const el = ref.current;
      if (el) el.selectionStart = el.selectionEnd = t.length;
      setCaret(t.length);
    });
  };
  useEffect(() => {
    if (focused && !disabled) ref.current?.focus();
  }, [focused, disabled]);
  // The box grows with the text (up to 200px). Dragging its top edge sets a height of its own
  // instead; double-clicking the edge goes back to growing.
  const AUTO = 200;
  const tall = useDragWidth({ key: "recursion.composerHeight", initial: AUTO, min: 60, max: 900, edge: "top", from: () => ref.current?.offsetHeight ?? AUTO });
  const fixed = tall.width !== AUTO || tall.dragging;
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    // Quoting several messages wants room: up to half the window then. ⤢ makes it that tall.
    const most = quotedSeqs(text).length ? Math.max(AUTO, window.innerHeight * 0.5) : AUTO;
    let h = big ? Math.round(window.innerHeight * 0.55) : tall.width;
    // The chat's log above, at its end: kept there here, before the frame is drawn. Left to its
    // ResizeObserver, WebKit drew the log a line short first and then slid it down: it shook on every line.
    const log = el.closest(".ws")?.querySelector<HTMLElement>(".ws-log");
    const atEnd = !!log && log.scrollHeight - log.clientHeight - log.scrollTop < 2;
    if (!big && !fixed) {
      // Keep the chat viewport from growing temporarily while measuring the textarea.
      const row = el.parentElement!;
      row.style.minHeight = `${row.offsetHeight}px`;
      el.style.height = "auto";
      h = Math.min(el.scrollHeight + 2, most);
      row.style.minHeight = "";
    }
    el.style.height = h + "px";
    el.style.overflowY = el.scrollHeight > h ? "auto" : "hidden";
    if (log && atEnd) log.scrollTop = log.scrollHeight;
  }, [shown, tall.width, fixed, big]);
  const mirror = useRef<HTMLDivElement>(null);
  // After the box took its height (just above).
  useLayoutEffect(() => {
    const box = ref.current, m = mirror.current;
    if (!live || !box || !m) return;
    // Laid out as the box is, over it: the same font, padding and size, scrolled with it.
    const cs = getComputedStyle(box);
    for (const k of ["font", "lineHeight", "letterSpacing", "paddingTop", "paddingRight", "paddingBottom", "paddingLeft", "borderTopWidth", "borderRightWidth", "borderBottomWidth", "borderLeftWidth", "boxSizing", "textIndent", "wordSpacing", "tabSize"] as const) m.style[k] = cs[k];
    m.style.left = `${box.offsetLeft}px`;
    m.style.top = `${box.offsetTop}px`;
    m.style.width = `${box.offsetWidth}px`;
    m.style.height = `${box.offsetHeight}px`;
    m.scrollTop = box.scrollTop = box.scrollHeight;
    fadeIn(m, `voice:${panel}`, true);
  });
  // The recording over: its words' fade let go.
  useEffect(() => {
    if (!live) forget(`voice:${panel}`);
  }, [!live, panel]);

  // @mention autocomplete for the word under the caret. A run's temporary agents only answer
  // their run, never the chat, so they aren't offered here.
  const token = /(^|\s)@([\w\-一-鿿]*)$/.exec(text.slice(0, caret));
  const options = token
    ? [...members.filter((m) => !m.temp_run).map((m) => ({ alias: m.alias, label: modelLabel(m), m })), { alias: "all", label: tr("mention.all"), m: undefined }].filter((o) =>
        o.alias.toLowerCase().startsWith(token[2].toLowerCase()),
      )
    : [];
  const showMenu = options.length > 0 && !disabled && !menuOff;

  const pick = (alias: string) => {
    if (!token) return;
    const start = caret - token[2].length - 1;
    const next = text.slice(0, start) + "@" + alias + " " + text.slice(caret);
    setText(next);
    const pos = start + alias.length + 2;
    requestAnimationFrame(() => {
      ref.current?.setSelectionRange(pos, pos);
      setCaret(pos);
    });
    setSel(0);
  };
  // Formatting: the toolbar and Ctrl/⌘ shortcuts write Markdown around the selection.
  const fmt = (make: (t: string, a: number, b: number) => Edit) => {
    const el = ref.current;
    if (!el || disabled) return;
    apply(el, make(el.value, el.selectionStart, el.selectionEnd));
  };
  const TOOLS: { key: string; make: (t: string, a: number, b: number) => Edit; kbd?: string }[] = [
    { key: "fmt.bold", make: (t, a, b) => wrap(t, a, b, "**"), kbd: "B" },
    { key: "fmt.italic", make: (t, a, b) => wrap(t, a, b, "*"), kbd: "I" },
    { key: "fmt.strike", make: (t, a, b) => wrap(t, a, b, "~~") },
    { key: "fmt.code", make: (t, a, b) => wrap(t, a, b, "`"), kbd: "E" },
    { key: "fmt.codeBlock", make: codeBlock },
    { key: "fmt.bullets", make: (t, a, b) => prefix(t, a, b, "bullet") },
    { key: "fmt.numbers", make: (t, a, b) => prefix(t, a, b, "number") },
  ];
  // What is selected in a Neovim of this project: goes along with what is sent, unless set aside.
  const { state: snap } = useSnapshot();
  const session = snap?.sessions.find((x) => x.windows.some((w) => leaves(w.root).includes(panel)))?.id;
  const edSel = useEditorSel(session);
  // A debate on what was typed: its words the topic, its @named the debaters.
  const debateOn = (said: string) => {
    const named = [...said.matchAll(/(?:^|\s)@([\p{L}\p{N}_.-]+)/gu)].map((x) => x[1].replace(/\.+$/, "").toLowerCase());
    const picks = members.filter((m) => named.includes(m.alias.toLowerCase())).map((m) => m.id);
    const topic = said.replace(/(^|\s)@[\p{L}\p{N}_.-]+/gu, " ").replace(/\s+/g, " ").trim();
    startDebate(panel, { topic, picks });
    setText("");
    setCaret(0);
  };
  const submit = () => {
    if ((!text.trim() && !files.length && !refs.length && !edSel.length) || disabled) return;
    // `/辯論 題目`: a debate on it, the @named debating (asked to confirm, then it starts).
    const deb = /^\/(?:辯論|debate)(?:\s+([\s\S]*))?$/i.exec(text.trim());
    if (deb && WORKFLOWS && !rewindId) return debateOn(deb[1] ?? "");
    // `/name` at the start casts that spell (each one there, before the words).
    let said = text;
    const spells = [...cast];
    for (let m; (m = /^\s*\/(\S+)(?:\s+|$)/.exec(said)); ) {
      const sp = spellList.find((x) => !retiredSpell(x) && x.name.toLowerCase() === m![1].toLowerCase());
      if (!sp) break;
      // The Debate spell, under whatever name: a debate on the rest.
      if (sp.action === "debate") return rewindId ? undefined : (spellUsed([sp.id]), debateOn(said.slice(m[0].length)));
      if (!spells.some((x) => x.name === sp.name)) spells.push(castOf(sp));
      said = said.slice(m[0].length);
    }
    if (!said.trim() && !files.length && !refs.length && !edSel.length) return;
    // The Swarm spell, under whatever name: the one agent @named leads it; none or several, not sent.
    let swarm: string | undefined;
    if (spells.some((c) => spellList.find((x) => x.name === c.name)?.action === "swarm")) {
      const named = [...said.matchAll(/(?:^|\s)@([\p{L}\p{N}_.-]+)/gu)].map((x) => x[1].replace(/\.+$/, "").toLowerCase());
      const leads = members.filter((m) => !m.temp_task && !m.temp_run && named.includes(m.alias.toLowerCase()));
      if (leads.length !== 1) return toast(tr("spell.swarmOne"));
      swarm = leads[0].id;
    }
    spellUsed(spells.map((c) => spellList.find((x) => x.name === c.name)?.id).filter((id): id is string => !!id));
    const drawing = spells.some((s) => s.name.toLowerCase() === "draw");
    if (drawing) {
      const available = members.filter((m) => !m.temp_task && !m.temp_run && !m.muted && !expiredAccount(m, accounts));
      const artist = named.length ? available.find((m) => m.alias.toLowerCase() === named[0])
        : available.find((m) => shownStatus(m) === "idle") ?? available[0];
      if (swarm || !artist || new Set(named).size > 1 || !said.replace(/^\s*@\S+/, "").trim()) return toast(tr("canvas.one"));
      if (!named.length) said = "@" + artist.alias + " " + said;
    }
    const text_ = said;
    if (rewindId) {
      send({ t: "ws_rewind", panel, msg: rewindId, text: text_, files, refs, asks, skill: skill ?? undefined, spells });
      leaveRewind(false);
    } else {
      // Only the doubts still quoted in what is sent.
      const quoted = quotedSeqs(text_);
      const still = doubts.filter((n) => quoted.includes(n));
      following.get(panel)?.sent();
      send({ t: "ws_send", panel, text: text_, files, refs, asks, skill: skill ?? undefined, spells, sel: edSel.length ? toCodeSel(edSel[0]) : undefined, sels: edSel.slice(1).map(toCodeSel), doubts: still.length ? still : undefined, swarm });
    }
    if (drawing) canvas.openBoard();
    setDoubts([]);
    if (edSel.length && session) dropEditorSel(session);
    setText("");
    setBig(false);
    setHist(null);
    setFiles([]);
    setRefs([]);
    setAsks([]);
    setCast([]);
    setSkill(null);
    setCaret(0);
  };
  const alias = (id: string) => "@" + (members.find((x) => x.id === id)?.alias ?? "?");
  // Who this would go to (as the daemon reads @mentions: none, or @all, means everyone) and
  // whose account needs logging in again: they would be skipped.
  const named = [...withoutQuotes(text).replace(/```[\s\S]*?```|`[^`]*`/g, "").matchAll(/(?:^|[^\p{L}\p{N}])@([\p{L}\p{N}_.-]+)/gu)].map((x) => x[1].replace(/\.+$/, "").toLowerCase());
  // With no @, a draft that quotes goes to whoever wrote what it quotes (as the daemon decides).
  // And whoever made a picture, video or sound it quotes (as the daemon decides, media_owners).
  const arts = getWorkspace(panel)?.artifacts ?? [];
  const owners = [
    ...refs.filter((r) => r.kind === "file").map((r) => arts.find((a) => a.id === r.id && isMediaPath(a.target))?.by),
    ...files.filter(isMediaPath).map((f) => arts.find((a) => a.target === f)?.by ?? [...messages].reverse().find((x) => x.from !== "you" && (x as { files?: string[] }).files?.includes(f))?.from),
  ];
  // In Parallel this box is for everyone, whatever it quotes.
  const quotedAuthors = named.length || mode?.parallel ? [] : [...new Set([...quotedSeqs(text).map((n) => messages.find((x) => x.seq === n)?.from), ...owners])].filter((id): id is string => !!id && members.some((x) => x.id === id));
  const everyone = !quotedAuthors.length && (!named.length || named.some((n) => n === "all" || n === "全部" || n === "所有人"));
  const to = members.filter((m) => everyone || named.includes(m.alias.toLowerCase()) || quotedAuthors.includes(m.id));
  const skipped = to.filter((m) => expiredAccount(m, accounts));
  // Only the human's own messages wait by the box: Recursion's wakes for a busy worker (a swarm's
  // answer on its task) go out by themselves and aren't the human's to take back.
  const mine = (round?.waiting ?? []).map((w) => ({ ...w, msgs: w.msgs.filter((id) => messages.find((x) => x.id === id)?.from === "you") })).filter((w) => w.msgs.length > 0);
  return (
    <div className="ws-input">
      {mode?.parallel && (
        <div className="parallel-line">
          <span>{tr(mode.shared ? "parallel.lineShared" : "parallel.line")}</span>
          <button className="tk-btn" onClick={() => send({ t: "ws_parallel", panel, on: false })}>{tr("parallel.toNormal")}</button>
        </div>
      )}
      <BusyLine busy={working} messages={messages} />
      {skipped.length > 0 && (text.trim() || files.length || refs.length) ? (
        <div className={`queue-bar expired-bar${mine.length ? " stacked" : ""}`}>
          <span className="queue-list"><Icon name="key" size={13} /> {tr("acct.expiredSend", { who: skipped.map((m) => "@" + m.alias).join("、") })}</span>
          <button onClick={() => send({ t: "account_login", account: expiredAccount(skipped[0], accounts)!.id })}>{tr("acct.relogin")}</button>
        </div>
      ) : null}
      {mine.length > 0 && (
        // What waits, by the box and out of the chat: it goes in when an agent takes it. Till then
        // each can come back to the box (to be changed or dropped), or all go now, interrupting.
        <div className="queue-bar">
          {Object.values(
            mine.reduce<Record<string, { on: string[]; msgs: string[] }>>((g, w) => {
              const k = [...w.on].sort().join(",");
              (g[k] ??= { on: w.on, msgs: [] }).msgs.push(...w.msgs);
              return g;
            }, {}),
          ).map((w, i) => (
            <div key={i} className="queue-group">
              <div className="queue-head">
                <span className="queue-who"><Icon name="clock" size={12} /> {tr("queue.waiting", { n: w.msgs.length, who: w.on.map(alias).join("、") })}</span>
              </div>
              {w.msgs.map((id, j) => {
                const m = messages.find((x) => x.id === id);
                const said = m?.kind === "text" ? m.text.replace(/\s+/g, " ").trim() : "";
                return (
                  <div key={id} className="queue-msg">
                    <span className="queue-text" title={m?.kind === "text" ? m.text : undefined}>{said || (m?.files?.length ? m.files.join(", ") : "…")}</span>
                    <button className="tk-btn" onClick={() => send({ t: "ws_unqueue", panel, msg: id })} title={tr("queue.unqueueHint")}>
                      {tr("queue.unqueue")}
                    </button>
                    {/* Interrupting sends everything waiting: once, on the first line. */}
                    {i === 0 && j === 0 ? (
                      <button className="tk-btn" onClick={() => send({ t: "ws_send_now", panel })} title={tr("queue.sendNowHint")}>
                        {tr("queue.sendNow")}
                      </button>
                    ) : (
                      <span className="queue-pad" aria-hidden />
                    )}
                  </div>
                );
              })}
            </div>
          ))}
        </div>
      )}
      {rewindAt >= 0 && (
        <div className="reply-bar rewind-bar">
          <span className="reply-ref">
            <span className="reply-who"><Icon name="rewind" size={13} /> {tr("rewind.title")}</span>
            <span className="reply-text">{tr("rewind.detail", { n: doomed })}</span>
          </span>
          <button className="reply-x" onClick={() => leaveRewind(true)} aria-label={tr("rewind.cancel")} title={tr("rewind.cancel") + "（Esc）"}>
            <Icon name="close" />
          </button>
        </div>
      )}
      {quotedAuthors.length > 0 && quotedAuthors.length < members.length && (
        <div className="quote-to" title={tr("quote.toHint")}>
          → {quotedAuthors.map((id) => "@" + (members.find((x) => x.id === id)?.alias ?? "?")).join(" ")}
        </div>
      )}
      {showMenu && (
        <div className="mention-menu" role="listbox">
          {options.map((o, i) => (
            <button key={o.alias} className={i === Math.min(sel, options.length - 1) ? "on" : ""} onMouseDown={(e) => (e.preventDefault(), pick(o.alias))}>
              {o.m ? <Avatar m={o.m} size={18} /> : <span className="avatar all">＊</span>}@{o.alias}
              <span className="dim">{o.label}</span>
            </button>
          ))}
        </div>
      )}
      {polling && (
        <Modal title={tr("poll.start")} onClose={() => setPolling(false)}>
          <PollForm panel={panel} onDone={() => setPolling(false)} />
        </Modal>
      )}
      <div className={`cmp-box${disabled ? " off" : ""}${tall.dragging ? " resizing" : ""}${voiceLive ? " recording" : ""}`}>
        {canvas.board}
        <div className="cmp-resize" onPointerDown={tall.onPointerDown} onDoubleClick={tall.reset} title={tr("composer.resize")} role="separator" aria-orientation="horizontal" />
      {/* The formatting tools, over the text, while the A below is on. */}
      {fmtOn && (
      <div className="cmp-fmt" role="toolbar" aria-label={tr("fmt.toolbar")}>
        {TOOLS.map((tool) => (
          <button
            key={tool.key}
            className="cmp-tool"
            disabled={disabled}
            // Keep the text selected: the click must not take the focus.
            onMouseDown={(e) => e.preventDefault()}
            onClick={() => fmt(tool.make)}
            title={tr(tool.key) + (tool.kbd ? `（${isMac ? "⌘" : "Ctrl+"}${tool.kbd}）` : "")}
            aria-label={tr(tool.key)}
          >
            <Icon name={tool.key.slice(4) as IconName} />
          </button>
        ))}
      </div>
      )}
      {voiceHere && (voice.s === "ask" || voice.s === "downloading" || voice.s === "error") && <VoiceStrip />}
      <div className="cmp-bar">
        <span className="cmp-sep" />
        <button className={`cmp-tool${fmtOn ? " on" : ""}`} onMouseDown={(e) => e.preventDefault()} onClick={() => setFmtOn((v) => !v)} disabled={disabled} title={tr("fmt.toolbar")} aria-label={tr("fmt.toolbar")} aria-pressed={fmtOn}>
          <Icon name="format" />
        </button>
        <button className={`cmp-tool${picking ? " on" : ""}`} onMouseDown={(e) => e.preventDefault()} onClick={() => (setPicking((v) => !v), setSkillPicking(false), setAsking(false))} disabled={disabled} title={tr("file.attach")} aria-label={tr("file.attach")}>
          <Icon name="attach" />
        </button>
        {voiceAvailable && (
          <button
            className={`cmp-tool cmp-mic${voiceLive ? " on rec" : ""}`}
            onMouseDown={(e) => e.preventDefault()}
            onClick={() => void voiceToggle(panel)}
            disabled={disabled || (voice.s === "recording" && !voiceHere)}
            title={tr(voiceHere && voice.s === "recording" ? "voice.stop" : "voice.start")}
            aria-label={tr(voiceHere && voice.s === "recording" ? "voice.stop" : "voice.start")}
            aria-pressed={voiceHere && voice.s === "recording"}
          >
            {/* Beside ↑, like the Claude app: the same place starts and stops it. */}
            {voiceLive ? <Icon name="stop" size={13} /> : <Icon name="mic" />}
          </button>
        )}
        <button className="cmp-tool" onClick={() => setPolling(true)} disabled={disabled} title={tr("poll.buttonHint")} aria-label={tr("poll.start")}>
          <Icon name="poll" />
        </button>
        <button className={`cmp-tool${asking || asks.length || cast.length ? " on" : ""}`} onMouseDown={(e) => e.preventDefault()} onClick={() => (setAsking((v) => !v), setPicking(false), setSkillPicking(false))} disabled={disabled} title={tr("ask.button")} aria-label={tr("ask.button")} aria-expanded={asking}>
          <Icon name="asks" />
        </button>
        <button className={`cmp-tool${skillPicking || skill ? " on" : ""}`} onMouseDown={(e) => e.preventDefault()} onClick={() => (setSkillPicking((v) => !v), setPicking(false), setAsking(false))} disabled={disabled} title={tr("skill.button")} aria-label={tr("skill.button")} aria-expanded={skillPicking}>
          <Icon name="skill" />
        </button>
        {canvas.toggle}
        <button className={`cmp-tool cmp-big${big ? " on" : ""}`} onMouseDown={(e) => e.preventDefault()} onClick={() => (setBig((v) => !v), ref.current?.focus())} title={tr(big ? "composer.small" : "composer.big")} aria-label={tr(big ? "composer.small" : "composer.big")} aria-pressed={big}>
          <Icon name={big ? "zoomOut" : "zoomIn"} />
        </button>
      </div>
      {asking && (
        <AskPicker
          cast={cast}
          onPick={(pick) => {
            setAsking(false);
            if (pick === "debate") return debateOn(text.replace(/^\/(?:辯論|debate)\s*/i, ""));
            if (pick === "spells:manage") return openSettings("spells");
            if (pick.startsWith("spell:")) {
              const sp = spellList.find((x) => "spell:" + x.id === pick);
              if (sp?.action === "debate") return spellUsed([sp.id]), debateOn(text.replace(/^\/\S+\s*/, ""));
              if (sp) setCast((c) => (c.some((x) => x.name === sp.name) ? c.filter((x) => x.name !== sp.name) : [...c, castOf(sp)]));
              return ref.current?.focus();
            }
            const id = pick as Ask;
            setAsks((x) => (x.includes(id) ? x.filter((y) => y !== id) : [...x.filter((y) => y !== OTHER_PLAN[id]), id]));
            ref.current?.focus();
          }}
          onClose={(escaped) => (setAsking(false), escaped && ref.current?.focus())}
        />
      )}
      {skillPicking && (
        <SkillPicker
          panel={panel}
          to={to}
          picked={skill}
          onPick={(name) => {
            setSkill(skill === name ? null : name);
            setSkillPicking(false);
            ref.current?.focus();
          }}
          onClose={(escaped) => (setSkillPicking(false), escaped && ref.current?.focus())}
        />
      )}
      {picking && (
        <FilePicker
          panel={panel}
          onPick={(path) => {
            setFiles((f) => (f.includes(path) ? f : [...f, path]));
            setPicking(false);
            ref.current?.focus();
          }}
          onClose={(escaped) => (setPicking(false), escaped && ref.current?.focus())}
        />
      )}
      {session &&
        edSel.map((s) => (
          <div key={s.at} className="cmp-editor-sel" title={s.text.slice(0, 600)}>
            <Icon name="code" size={13} />
            <span>{tr("editorSel.from")}</span>
            <b>{selWhere(s)}</b>
            <span className="dim">{tr("editorSel.lines", { n: s.to - s.from + 1 })}</span>
            <button onClick={() => dropEditorSel(session, s.at)} aria-label={tr("editorSel.drop")} title={tr("editorSel.drop")}>
              <Icon name="close" size={12} />
            </button>
          </div>
        ))}
      {files.length + refs.length + asks.length + cast.length + doubts.length > 0 || skill ? (
        <div className="cmp-files">
          {doubts.map((n) => (
            <span key={n} className="file-chip doubt-chip" title={tr("doubt.chipHint")}>
              <Icon name="flag" size={13} /> {tr("doubt.chip", { n })}
              <button className="file-chip-x" onClick={() => setDoubts((d) => d.filter((x) => x !== n))} aria-label={tr("doubt.chipRemove")}>
                <Icon name="close" />
              </button>
            </span>
          ))}
          {asks.map((a) => (
            <AskChip key={a} a={a} onRemove={() => setAsks((x) => x.filter((y) => y !== a))} />
          ))}
          {cast.map((x) => (
            <SpellChip key={x.name} s={x} onRemove={() => setCast((c) => c.filter((y) => y.name !== x.name))} />
          ))}
          {skill && <SkillChip name={skill} onRemove={() => setSkill(null)} />}
          {files.map((f) => (
            <FileChip key={f} panel={panel} path={f} onRemove={() => setFiles((x) => x.filter((y) => y !== f))} />
          ))}
          {refs.map((r) => (
            <RefChip key={`${r.kind}/${r.id}/${r.item ?? ""}`} panel={panel} r={r} onRemove={() => setRefs((x) => x.filter((y) => !sameRef(y, r)))} />
          ))}
        </div>
      ) : null}
      {voiceLive && <VoiceWave since={voice.s === "recording" ? voice.since : 0} levels={voice.s === "recording" ? voice.levels : []} busy={voice.s === "transcribing"} />}
      <div className="cmp-row">
      {live && (
        <div ref={mirror} className="cmp-mirror" aria-hidden>
          {live.before + live.lead}
          <span data-fade className="said">{live.said}</span>
          <span data-fade className="guess">{live.guess}</span>
          {live.trail + live.after}
        </div>
      )}
      <textarea
        ref={ref}
        rows={1}
        value={shown}
        readOnly={!!live}
        aria-busy={!!live || undefined}
        disabled={disabled}
        placeholder={disabled ? tr("composer.addAgentFirst") : tr(mode?.parallel ? "composer.toAll" : "composer.placeholder")}
        onChange={(e) => {
          setHist(null);
          // Typing: what was just sent waits for this one (the daemon sends at once otherwise).
          if (e.target.value.trim() && Date.now() - typedAt.current > 500) (typedAt.current = Date.now(), send({ t: "ws_typing", panel }));
          setText(e.target.value);
          setCaret(e.target.selectionStart ?? e.target.value.length);
          setSel(0);
          setMenuOff(false);
        }}
        // While words are being said into it, where they go stays put (a click in the box doesn't move them).
        onSelect={(e) => !live && setCaret(e.currentTarget.selectionStart ?? 0)}
        onPaste={(e) => {
          // Pictures on the clipboard (a screenshot, an image copied from a page) are attached.
          if (disabled) return;
          const attach = (f: File) => void pasteImage(panel, f).then((p) => p && setFiles((x) => (x.includes(p) ? x : [...x, p])));
          const ok = (f: File | null): f is File => !!f && /^image\/(png|jpeg|gif|webp)$/.test(f.type);
          const pics = [...e.clipboardData.files, ...[...e.clipboardData.items].filter((i) => i.kind === "file").map((i) => i.getAsFile())].filter(ok);
          const text = e.clipboardData.getData("text/plain");
          if (pics.length) {
            if (!text) e.preventDefault();
            new Set(pics).forEach(attach);
          } else if (!text) {
            // The webview left the picture out (⌘V of a screenshot on macOS): read it ourselves.
            e.preventDefault();
            void readClipboardImage().then((f) => f && attach(f));
          }
        }}
        onKeyDown={(e) => {
          if (e.nativeEvent.isComposing || e.keyCode === 229) return; // IME (注音、拼音) still composing
          if (e.key === "Escape" && voiceHere && (voice.s === "recording" || voice.s === "ask" || voice.s === "error")) return e.preventDefault(), voiceCancel();
          if (e.key === "Enter" && voiceHere && voice.s === "recording" && !e.shiftKey) return e.preventDefault(), void voiceStop();
          if (showMenu) {
            if (e.key === "ArrowDown") return e.preventDefault(), setSel((s) => (s + 1) % options.length);
            if (e.key === "ArrowUp") return e.preventDefault(), setSel((s) => (s + options.length - 1) % options.length);
            if (e.key === "Tab" || e.key === "Enter") return e.preventDefault(), pick(options[Math.min(sel, options.length - 1)].alias);
            if (e.key === "Escape") return e.preventDefault(), setMenuOff(true);
          }
          const el = e.currentTarget;
          const mod = isMac ? e.metaKey && !e.ctrlKey : e.ctrlKey && !e.metaKey;
          if (mod && !e.shiftKey && !e.altKey) {
            const tool = TOOLS.find((x) => x.kbd && x.kbd.toLowerCase() === e.key.toLowerCase());
            if (tool) return e.preventDefault(), fmt(tool.make);
          }
          const collapsed = el.selectionStart === el.selectionEnd;
          const plain = !e.shiftKey && !e.altKey && !e.metaKey && !e.ctrlKey;
          // Backspace at the very start takes off the last attachment (a pasted picture, say).
          if (plain && collapsed && e.key === "Backspace" && el.selectionStart === 0 && refs.length) {
            return e.preventDefault(), setRefs((x) => x.slice(0, -1));
          }
          if (plain && collapsed && e.key === "Backspace" && el.selectionStart === 0 && files.length) {
            return e.preventDefault(), setFiles((x) => x.slice(0, -1));
          }
          if (plain && collapsed && e.key === "ArrowUp" && sent.length && (hist !== null || !el.value)) {
            // From an empty box, or while already walking back; a draft never gets replaced.
            const next = hist === null ? sent.length - 1 : Math.max(0, hist - 1);
            if (hist === null || !el.value.slice(0, el.selectionStart).includes("\n")) return e.preventDefault(), recall(next);
          }
          if (plain && collapsed && e.key === "ArrowDown" && hist !== null && !el.value.slice(el.selectionStart).includes("\n")) {
            return e.preventDefault(), recall(hist + 1 < sent.length ? hist + 1 : null);
          }
          // Inside a ``` block, Enter and Tab write code instead of sending / leaving the box.
          if (collapsed && inCodeBlock(el.value, el.selectionStart)) {
            if (e.key === "Tab" && !e.shiftKey) return e.preventDefault(), fmt((_, a, b) => ({ from: a, to: b, insert: "  ", selStart: a + 2, selEnd: a + 2 }));
            if (e.key === "Enter") return;
          }
          if (e.key === "Enter" && !e.shiftKey) {
            e.preventDefault();
            // On a list line Enter starts the next item (or ends the list on an empty one).
            const next = collapsed ? continueList(el.value, el.selectionStart) : null;
            if (next) apply(el, next);
            else submit();
          } else if (e.key === "Escape" && rewindId) {
            e.preventDefault();
            leaveRewind(true);
          } else if (e.key === "Escape" && busy) {
            e.preventDefault();
            send({ t: "ws_stop", panel });
          }
        }}
      />
      {/* Stopping lives on each agent in the sidebar (and Esc stops all); sending while they work queues. */}
      <MembersPill panel={panel} members={members} />
      <button className="send-btn" onClick={submit} disabled={disabled || (!text.trim() && !files.length && !refs.length)} title={busy ? tr("composer.sendQueued") : tr("composer.send")}>
        <Icon name="up" />
      </button>
      </div>
      </div>
    </div>
  );
}
