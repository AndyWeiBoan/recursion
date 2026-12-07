// What an agent changed in a turn (the daemon's changes.rs), looked over like VS Code's diff:
// each file before and after, side by side or in one column, the unchanged stretches folded with
// a few lines of code around each change. CodeMirror's merge view does the work.
import { useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { createPortal } from "react-dom";
import { EditorState, RangeSetBuilder, StateEffect, StateField, Text, type Extension } from "@codemirror/state";
import { Decoration, type DecorationSet, EditorView, drawSelection, lineNumbers } from "@codemirror/view";
import { Chunk, MergeView, getChunks, unifiedMergeView } from "@codemirror/merge";
import { syntaxHighlighting, defaultHighlightStyle, HighlightStyle, StreamLanguage } from "@codemirror/language";
import { tags } from "@lezer/highlight";
import { javascript } from "@codemirror/lang-javascript";
import { rust } from "@codemirror/lang-rust";
import { python } from "@codemirror/lang-python";
import { css } from "@codemirror/lang-css";
import { html } from "@codemirror/lang-html";
import { json } from "@codemirror/lang-json";
import { markdown } from "@codemirror/lang-markdown";
// Languages without a full parser of their own: CodeMirror 5's modes, for their colors.
import { csharp, java, kotlin, c, cpp, scala, dart, objectiveC } from "@codemirror/legacy-modes/mode/clike";
import { go } from "@codemirror/legacy-modes/mode/go";
import { shell } from "@codemirror/legacy-modes/mode/shell";
import { yaml } from "@codemirror/legacy-modes/mode/yaml";
import { toml } from "@codemirror/legacy-modes/mode/toml";
import { standardSQL } from "@codemirror/legacy-modes/mode/sql";
import { swift } from "@codemirror/legacy-modes/mode/swift";
import { ruby } from "@codemirror/legacy-modes/mode/ruby";
import { powerShell } from "@codemirror/legacy-modes/mode/powershell";
import { dockerFile } from "@codemirror/legacy-modes/mode/dockerfile";
import { xml } from "@codemirror/legacy-modes/mode/xml";
import { lua } from "@codemirror/legacy-modes/mode/lua";
import { t } from "./i18n";
import { diffHooks, getSnapshot, send, useWorkspace } from "./client";
import { NewThread, openThreadsFor, ThreadView } from "./ThreadDrawer";
import { quoteCode, useEditorSel } from "./editorSel";
import { copyText } from "./clipboard";
import { leaves } from "./types";
import { Icon } from "./icons";
import type { ChangedFile } from "./types";

type Side = { path: string; before: string; after: string };
type Open = { panel: string; id: string; file: string | null };

let open: Open | null = null;
const sides = new Map<string, Side[]>();
const subs = new Set<() => void>();
const changed = () => subs.forEach((f) => f());
const useStore = <T,>(get: () => T) => useSyncExternalStore((f) => (subs.add(f), () => subs.delete(f)), get);

/** Open a changes card's files, at `file` (else the first). */
export function openDiff(panel: string, id: string, file?: string) {
  open = { panel, id, file: file ?? null };
  if (!sides.has(id)) send({ t: "changes_read", panel, id });
  changed();
}
/** Files as git had them (at the last commit, or where their branch started) and as they are now,
 *  by `panel/path/base`; with what they were measured against. */
type GitSide = Side & { name?: string | null; at?: string | null };
const gitSides = new Map<string, GitSide>();
export function onGitDiff(m: { panel: string; path: string; base?: string; before: string; after: string; name?: string | null; at?: string | null }) {
  gitSides.set(`${m.panel}/${m.path}/${m.base ?? "head"}`, { path: m.path, before: m.before, after: m.after, name: m.name, at: m.at });
  changed();
}
/** A branch picked by hand to measure from, by panel (else the one the branch was made from). */
const startFor = new Map<string, string>();
/** A thread opened from the diff window: it shows there, not in the chat's drawer (true: taken). */
let awaitingThread: string | null = null;
let openedThread: { panel: string; id: string } | null = null;
export function diffThreadOpened(m: { panel: string; thread: string }) {
  if (awaitingThread !== m.panel || open?.panel !== m.panel) return false;
  awaitingThread = null;
  openedThread = { panel: m.panel, id: m.thread };
  changed();
  return true;
}
/** The daemon's answer: a card's two sides. */
export function onChanges(m: { id: string; files: Side[] }) {
  sides.set(m.id, m.files);
  changed();
}
Object.assign(diffHooks, { threadOpened: diffThreadOpened, changes: onChanges, gitDiff: onGitDiff });

const LEGACY: Record<string, Parameters<typeof StreamLanguage.define>[0]> = {
  cs: csharp, csx: csharp, java, kt: kotlin, kts: kotlin, c, h: c, cc: cpp, cpp, cxx: cpp, hpp: cpp, hh: cpp, scala, dart, m: objectiveC, mm: objectiveC,
  go, sh: shell, bash: shell, zsh: shell, yml: yaml, yaml, toml, sql: standardSQL, swift, rb: ruby, ps1: powerShell, psm1: powerShell, lua,
  xml, csproj: xml, props: xml, targets: xml, xaml: xml, svg: xml, plist: xml, resx: xml, config: xml,
};

function lang(path: string): Extension {
  const e = path.split(".").pop()?.toLowerCase() ?? "";
  if (["ts", "tsx", "js", "jsx", "mjs", "cjs"].includes(e)) return javascript({ jsx: e.endsWith("x"), typescript: e.startsWith("t") });
  if (e === "rs") return rust();
  if (e === "py") return python();
  if (["css", "scss"].includes(e)) return css();
  if (["html", "htm", "vue", "svelte"].includes(e)) return html();
  if (e === "json") return json();
  if (["md", "mdx", "markdown"].includes(e)) return markdown();
  const legacy = LEGACY[e] ?? (/^dockerfile/i.test(path.split("/").pop() ?? "") ? dockerFile : undefined);
  return legacy ? StreamLanguage.define(legacy) : [];
}

// Colors from the app's own (styles.css variables), so it follows the theme.
const look = EditorView.theme({
  "&": { backgroundColor: "var(--bg)", color: "var(--fg)", fontSize: "12.5px" },
  ".cm-content": { fontFamily: "var(--mono)", cursor: "text" },
  // What is selected (to quote): plain to see over the changes' own colors.
  ".cm-selectionBackground, &.cm-focused .cm-selectionBackground": { backgroundColor: "color-mix(in srgb, var(--bl) 38%, transparent) !important" },
  ".cm-selectionLayer": { zIndex: "1" },
  ".cm-gutters": { backgroundColor: "var(--bg)", color: "var(--dim)", border: "none" },
  ".cm-changedLine, .cm-insertedLine": { backgroundColor: "color-mix(in srgb, var(--ok) 13%, transparent)" },
  ".cm-deletedChunk, .cm-deletedLine": { backgroundColor: "color-mix(in srgb, var(--pk) 13%, transparent)" },
  ".cm-changedText": { background: "color-mix(in srgb, var(--ok) 35%, transparent)" },
  ".cm-deletedText": { background: "color-mix(in srgb, var(--pk) 35%, transparent)" },
  ".cm-collapsedLines": { backgroundColor: "var(--side)", color: "var(--dim)", fontFamily: "var(--sans)", fontSize: "12px" },
  ".cm-merge-a .cm-changedLine": { backgroundColor: "color-mix(in srgb, var(--pk) 13%, transparent)" },
  ".cm-merge-a .cm-changedText": { background: "color-mix(in srgb, var(--pk) 35%, transparent)" },
});
const highlight = HighlightStyle.define([
  { tag: [tags.keyword, tags.controlKeyword, tags.modifier], color: "var(--pk)" },
  { tag: [tags.string, tags.special(tags.string)], color: "var(--ok)" },
  { tag: [tags.comment], color: "var(--dim)", fontStyle: "italic" },
  { tag: [tags.number, tags.bool, tags.null], color: "var(--or)" },
  { tag: [tags.function(tags.variableName), tags.function(tags.propertyName)], color: "var(--bl)" },
  { tag: [tags.typeName, tags.className], color: "var(--warn)" },
]);

/** A side's horizontal scrollbar, kept at the bottom of the window (the code's own is at the end of
 *  the file, far down): it and the side's code move together. */
function hbar(editor: EditorView, bar: HTMLElement) {
  const inner = bar.firstElementChild as HTMLElement;
  const size = () => (inner.style.width = `${editor.scrollDOM.scrollWidth}px`);
  let from: "bar" | "code" | null = null;
  const onCode = () => from !== "bar" && ((from = "code"), (bar.scrollLeft = editor.scrollDOM.scrollLeft), requestAnimationFrame(() => (from = null)));
  const onBar = () => from !== "code" && ((from = "bar"), (editor.scrollDOM.scrollLeft = bar.scrollLeft), requestAnimationFrame(() => (from = null)));
  editor.scrollDOM.addEventListener("scroll", onCode);
  bar.addEventListener("scroll", onBar);
  const ro = new ResizeObserver(size);
  ro.observe(editor.contentDOM);
  size();
  return () => (ro.disconnect(), editor.scrollDOM.removeEventListener("scroll", onCode), bar.removeEventListener("scroll", onBar));
}

/** Lines selected on a side: "a" before, "b" after; their first and last line and text (null: none). */
type Picked = { side: "a" | "b"; from: number; to: number; text: string } | null;

/** Going from change to change in the file shown (the window's ‹ ›). */
type Nav = { prev: () => void; next: () => void };

/** The change ‹ › went to, marked on its lines (from, to: positions in that side's text). */
const setCurrent = StateEffect.define<{ from: number; to: number } | null>();
const currentChunk = StateField.define<DecorationSet>({
  create: () => Decoration.none,
  update(deco, tr) {
    for (const e of tr.effects) {
      if (!e.is(setCurrent)) continue;
      if (!e.value) return Decoration.none;
      const b = new RangeSetBuilder<Decoration>();
      const doc = tr.state.doc;
      for (let n = doc.lineAt(e.value.from).number, last = doc.lineAt(Math.min(e.value.to, doc.length)).number; n <= last; n++) b.add(doc.line(n).from, doc.line(n).from, Decoration.line({ class: "cm-current-chunk" }));
      return b.finish();
    }
    return deco.map(tr.changes);
  },
  provide: (f) => EditorView.decorations.from(f),
});

function Merge({ side, unified, fold, onPick, nav, onMenu, onAt }: { side: Side; unified: boolean; fold: boolean; onPick: (p: Picked) => void; nav: React.MutableRefObject<Nav | null>; onMenu: (x: number, y: number) => void; onAt: (i: number, n: number) => void }) {
  const host = useRef<HTMLDivElement>(null);
  const barA = useRef<HTMLDivElement>(null);
  const barB = useRef<HTMLDivElement>(null);
  useEffect(() => {
    // What is selected, to quote in the chat: the lines it touches, on which side.
    const picks = (which: "a" | "b") =>
      EditorView.updateListener.of((u) => {
        if (!u.selectionSet) return;
        const r = u.state.selection.main;
        if (r.empty) return onPick(null);
        const from = u.state.doc.lineAt(r.from), to = u.state.doc.lineAt(r.to);
        onPick({ side: which, from: from.number, to: to.number, text: u.state.doc.sliceString(from.from, to.to) });
      });
    const base: Extension[] = [currentChunk, lineNumbers(), drawSelection(), lang(side.path), look, syntaxHighlighting(highlight), syntaxHighlighting(defaultHighlightStyle, { fallback: true }), EditorView.editable.of(false), EditorState.readOnly.of(true)];
    // The whole file, as VS Code shows it; folded to the changes and a few lines around them if asked.
    const collapse = fold ? { margin: 4, minSize: 6 } : undefined;
    const undo: (() => void)[] = [];
    // Right-click: the lines selected, or the line clicked when it is outside them, to quote.
    const menuOn = (views: EditorView[]) => {
      const on = (e: MouseEvent) => {
        const v = views.find((x) => x.dom.contains(e.target as Node));
        if (!v) return;
        e.preventDefault();
        e.stopPropagation();
        const pos = v.posAtCoords({ x: e.clientX, y: e.clientY });
        const r = v.state.selection.main;
        if (pos !== null && (r.empty || pos < r.from || pos > r.to)) {
          const line = v.state.doc.lineAt(pos);
          v.dispatch({ selection: { anchor: line.from, head: line.to } });
        }
        onMenu(e.clientX, e.clientY);
      };
      host.current!.addEventListener("contextmenu", on);
      undo.push(() => host.current?.removeEventListener("contextmenu", on));
    };
    // ‹ › go change by change, round again past the last: the one gone to is marked on both sides
    // and counted (2 / 5), and shown in the middle of the view. The first is where it opens.
    const navOn = (b: EditorView, a: EditorView | null, chunks: () => readonly Chunk[]) => {
      let i = 0;
      const go = (to: number) => {
        const cs = chunks();
        if (!cs.length) return onAt(0, 0);
        i = ((to % cs.length) + cs.length) % cs.length;
        const c = cs[i];
        b.dispatch({ effects: [setCurrent.of({ from: c.fromB, to: Math.max(c.fromB, c.endB) }), EditorView.scrollIntoView(c.fromB, { y: "center" })] });
        // The two sides scroll as one: the after side's place is enough.
        a?.dispatch({ effects: setCurrent.of(c.fromA < c.toA ? { from: c.fromA, to: c.endA } : null) });
        onAt(i + 1, cs.length);
      };
      nav.current = { prev: () => go(i - 1), next: () => go(i + 1) };
      const raf = requestAnimationFrame(() => go(0));
      undo.push(() => (cancelAnimationFrame(raf), (nav.current = null)));
    };
    if (unified) {
      const v = new EditorView({ parent: host.current!, state: EditorState.create({ doc: side.after, extensions: [...base, picks("b"), unifiedMergeView({ original: side.before, mergeControls: false, collapseUnchanged: collapse })] }) });
      menuOn([v]);
      navOn(v, null, () => getChunks(v.state)?.chunks ?? []);
      undo.push(hbar(v, barB.current!), () => v.destroy());
    } else {
      const v = new MergeView({ parent: host.current!, a: { doc: side.before, extensions: [...base, picks("a")] }, b: { doc: side.after, extensions: [...base, picks("b")] }, collapseUnchanged: collapse, gutter: true, highlightChanges: true });
      menuOn([v.a, v.b]);
      navOn(v.b, v.a, () => v.chunks);
      undo.push(hbar(v.a, barA.current!), hbar(v.b, barB.current!), () => v.destroy());
    }
    return () => undo.forEach((f) => f());
  }, [side, unified, fold]);
  return (
    <>
      <div className={`diff-cm${unified ? " one" : ""}`} ref={host} />
      <div className={`diff-hbars${unified ? " one" : ""}`}>
        {!unified && (
          <div className="diff-hbar" ref={barA}>
            <div />
          </div>
        )}
        <div className="diff-hbar" ref={barB}>
          <div />
        </div>
      </div>
    </>
  );
}

/** Drag to set a width (px, or % of `of`): kept for next time under `key`. */
function useDragSize(key: string, start: number, min: number, max: number) {
  const [v, setV] = useState(() => {
    const n = Number(localStorage.getItem(key));
    return n >= min && n <= max ? n : start;
  });
  const drag = (e: React.PointerEvent, toValue: (x: number) => number) => {
    e.preventDefault();
    const move = (ev: PointerEvent) => setV(Math.max(min, Math.min(max, toValue(ev.clientX))));
    const up = (ev: PointerEvent) => {
      removeEventListener("pointermove", move);
      removeEventListener("pointerup", up);
      try {
        localStorage.setItem(key, String(Math.max(min, Math.min(max, toValue(ev.clientX)))));
      } catch {}
    };
    addEventListener("pointermove", move);
    addEventListener("pointerup", up);
  };
  return [v, drag] as const;
}

/** A menu where the code was right-clicked: Esc, a click elsewhere or leaving the app closes it. */
function CodeMenu({ at, onClose, children }: { at: { x: number; y: number }; onClose: () => void; children: React.ReactNode }) {
  const close = useRef(onClose);
  close.current = onClose;
  useEffect(() => {
    // Not the right button's own press: WebKit on Linux may send it after the menu has opened.
    const away = (e: MouseEvent) => e.button !== 2 && !(e.target as HTMLElement).closest?.(".ctx-menu") && close.current();
    // Before the window's own Esc, which would close it all.
    const key = (e: KeyboardEvent) => e.key === "Escape" && (e.stopPropagation(), close.current());
    const blur = () => close.current();
    addEventListener("mousedown", away, true);
    addEventListener("keydown", key, true);
    addEventListener("blur", blur);
    return () => (removeEventListener("mousedown", away, true), removeEventListener("keydown", key, true), removeEventListener("blur", blur));
  }, []);
  return createPortal(
    <div
      className="menu ctx-menu diff-menu"
      role="menu"
      style={{ left: at.x, top: at.y }}
      ref={(el) => {
        if (!el) return;
        el.style.left = `${Math.max(8, Math.min(at.x, innerWidth - el.offsetWidth - 8))}px`;
        el.style.top = `${Math.max(8, Math.min(at.y, innerHeight - el.offsetHeight - 8))}px`;
      }}
      onContextMenu={(e) => e.preventDefault()}
    >
      {children}
    </div>,
    document.body,
  );
}

/** The floating diff window: one at a time, over everything, the chat usable under it. */
export function DiffView() {
  const o = useStore(() => open);
  const files = useStore(() => (open ? sides.get(open.id) : undefined));
  const [unified, setUnified] = useState(() => localStorage.getItem("recursion.diffUnified") === "1");
  // Only what the turn changed; or against where the branch started (as a merge request shows it,
  // commits and all), or git's last commit (VS Code's working tree).
  const [base, setBase] = useState<"branch" | "git" | "turn">("turn");
  const [editing, setEditing] = useState(false);
  const [, bump] = useState(0);
  const [fold, setFold] = useState(false);
  // The list's width and where the two sides meet: dragged, and kept.
  const [sideW, dragSide] = useDragSize("recursion.diffSide", 300, 200, 560);
  const [split, dragSplit] = useDragSize("recursion.diffSplit", 50, 20, 80);
  const pane = useRef<HTMLDivElement>(null);
  const [picked, setPicked] = useState<Picked>(null);
  const nav = useRef<Nav | null>(null);
  // Which change ‹ › is on, of how many (0 of 0: none).
  const [at, setAt] = useState({ i: 0, n: 0 });
  // The right-click menu on the code: where it opened.
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null);
  // The same for a file in the list: its whole change.
  const [fileMenu, setFileMenu] = useState<{ x: number; y: number; file: Side } | null>(null);
  const cols = useRef<HTMLDivElement>(null);
  // A thread on picked lines, beside the diff: being written (its quote), or open.
  const [thread, setThread] = useState<{ kind: "new"; quote: string } | { kind: "thread"; id: string } | null>(null);
  const opened = useStore(() => openedThread);
  useEffect(() => {
    if (opened && o && opened.panel === o.panel) (setThread({ kind: "thread", id: opened.id }), (openedThread = null));
  }, [opened]); // eslint-disable-line react-hooks/exhaustive-deps
  const close = () => ((open = null), (awaitingThread = null), setThread(null), changed());
  useEffect(() => {
    if (!o) return;
    // Esc closes the thread first, then the window.
    const key = (e: KeyboardEvent) => e.key === "Escape" && (thread ? setThread(null) : close());
    addEventListener("keydown", key);
    return () => removeEventListener("keydown", key);
  }, [o, thread]);
  const ws = useWorkspace(o?.panel ?? "");
  // The chat message of this card: a thread hangs off it (and so shows in Materials, and at the card).
  const msg = ws?.messages.find((m) => m.kind === "changes" && m.changes === o?.id);
  const byId = useMemo(() => new Map((ws?.members ?? []).map((m) => [m.id, m])), [ws?.members]);
  // Whose turn it was, and its first message's number: "@codex #4271".
  const turnOf = useMemo(() => {
    if (!msg || !ws) return null;
    const i = ws.messages.findIndex((m) => m.id === msg.id);
    for (let j = i; j >= 0; j--) {
      const m = ws.messages[j];
      if (m.from === msg.from && m.turn && m.kind !== "changes") return `@${byId.get(msg.from)?.alias ?? "?"} #${m.seq}`;
    }
    return `@${byId.get(msg.from)?.alias ?? "?"}`;
  }, [msg, ws, byId]);
  const shownThread = thread?.kind === "thread" ? ws?.threads?.find((x) => x.id === thread.id) : undefined;
  const cur = useMemo(() => files?.find((f) => f.path === o?.file) ?? files?.[0], [files, o?.file]);
  const wire = base === "git" ? "head" : base === "branch" ? (o && startFor.get(o.panel)) || "branch" : null;
  const gitSide = useStore(() => (open && cur && wire ? gitSides.get(`${open.panel}/${cur.path}/${wire}`) : undefined));
  useEffect(() => {
    if (o && cur && wire) send({ t: "git_diff_read", panel: o.panel, path: cur.path, base: wire });
  }, [o?.panel, cur?.path, wire]); // eslint-disable-line react-hooks/exhaustive-deps
  const shown = wire ? gitSide : cur;
  const setStart = (b: string) => {
    if (!o) return;
    if (b.trim()) startFor.set(o.panel, b.trim());
    else startFor.delete(o.panel);
    setEditing(false);
    bump((n) => n + 1);
  };
  // This chat's project, whose chat boxes the quotes wait above; how many there are, shown here.
  const session = o ? getSnapshot().state?.sessions.find((x) => x.windows.some((w) => leaves(w.root).includes(o.panel)))?.id : undefined;
  const quoted = useEditorSel(session).filter((s) => !s.live).length;
  if (!o) return null;
  // Picked lines into the chat box of this chat's project, as a quote.
  const quote = (path: string, p: NonNullable<Picked>) => {
    if (!session) return;
    const ft = path.split(".").pop() ?? "";
    // The window stays open to quote more; each one waits above the chat box.
    quoteCode(session, { rel: p.side === "a" ? `${path} (${t("diff.before")})` : path, from: p.from, to: p.to, text: p.text, func: "", ft });
  };
  // A file's whole change, from the list: quoted as a patch, or a thread on it.
  const quoteFile = (f: Side) => {
    if (!session) return;
    const p = patchOf(f);
    quoteCode(session, { rel: `${f.path} (${t("diff.changes")})`, from: p.from, to: p.to, text: p.text, func: "", ft: "diff" });
  };
  const threadFile = (f: Side) => setThread({ kind: "new", quote: `${f.path} (${t("diff.changes")} · ${t("diff.vsTurn")})\n\`\`\`diff\n${patchOf(f).text}\n\`\`\`` });
  // Picked lines as a thread's quote: where they are, which side and against what, and the code.
  const startThread = (path: string, p: NonNullable<Picked>) => {
    const against = base === "turn" ? t("diff.vsTurn") : base === "git" ? "HEAD" : (gitSide?.name ?? t("diff.vsBranch")) + (gitSide?.at ? ` @ ${gitSide.at}` : "");
    const ft = path.split(".").pop() ?? "";
    const side = p.side === "a" ? t("diff.before") : t("diff.after");
    setThread({ kind: "new", quote: `${path}:${p.from}-${p.to} (${side} · ${against})\n\`\`\`${ft}\n${p.text}\n\`\`\`` });
    setPicked(null);
  };
  const pick = (file: string) => ((open = { ...o, file }), changed());
  const flip = () => {
    setUnified(!unified);
    try {
      localStorage.setItem("recursion.diffUnified", unified ? "0" : "1");
    } catch {}
  };
  // Laid out as the recap viewer is: a list on the left, what is picked on the right.
  const totals = files?.reduce((n, f) => {
    const c = countLines(f);
    return { add: n.add + c.add, del: n.del + c.del };
  }, { add: 0, del: 0 });
  return createPortal(
    <div className="modal-scrim" onMouseDown={(e) => e.target === e.currentTarget && close()}>
      <div className="modal recap-view diff-view" role="dialog" aria-modal="true" aria-label={t("diff.title")}>
        <button className="modal-x" onClick={close} aria-label={t("common.close")}>
          <Icon name="close" />
        </button>
        <div className="rv-cols diff-cols" ref={cols} style={{ gridTemplateColumns: `${sideW}px minmax(0, 1fr)${thread ? " 380px" : ""}`, "--diff-split": `${split}%` } as React.CSSProperties}>
          <div className="diff-grip side" style={{ left: sideW - 3 }} onPointerDown={(e) => dragSide(e, (x) => x - cols.current!.getBoundingClientRect().left)} />
          <aside className="rv-index">
            <h3>{t("diff.title")}</h3>
            {files && totals && (
              <p className="dim rv-meta">
                {t("diff.card", { n: files.length })} · <span className="dash-down">+{totals.add}</span> <span className="dash-up">−{totals.del}</span>
              </p>
            )}
            <div className="diff-opts">
              <span className="dash-seg" title={t("diff.baseHint")}>
                <button className={base === "turn" ? "on" : ""} onClick={() => setBase("turn")} title={turnOf ? t("diff.turnOf", { who: turnOf }) : undefined}>
                  {t("diff.vsTurn")}
                  {turnOf && <span className="diff-turn-of"> · {turnOf}</span>}
                </button>
                <button className={base === "branch" ? "on" : ""} onClick={() => setBase("branch")}>
                  {t("diff.vsBranch")}
                </button>
                <button className={base === "git" ? "on" : ""} onClick={() => setBase("git")}>
                  {t("diff.vsGit")}
                </button>
              </span>
              {base === "branch" && (
                <span className="diff-start dim">
                  {editing ? (
                    <input
                      autoFocus
                      defaultValue={(o && startFor.get(o.panel)) || gitSide?.name || ""}
                      placeholder={t("diff.startAuto")}
                      onKeyDown={(e) => {
                        if (e.key === "Enter") setStart(e.currentTarget.value);
                        if (e.key === "Escape") (e.stopPropagation(), setEditing(false));
                      }}
                      onBlur={(e) => setStart(e.currentTarget.value)}
                    />
                  ) : gitSide ? (
                    gitSide.name ? (
                      <>
                        {t("diff.startAt", { name: gitSide.name })}
                        {gitSide.at && <code> {gitSide.at}</code>}
                      </>
                    ) : (
                      t("diff.startNone")
                    )
                  ) : null}
                  {!editing && (
                    <button className="diff-start-edit" onClick={() => setEditing(true)} title={t("diff.startHint")}>
                      {t("diff.startEdit")}
                    </button>
                  )}
                </span>
              )}
              <span className="dash-seg">
                <button className={!unified ? "on" : ""} onClick={() => unified && flip()}>
                  {t("diff.split")}
                </button>
                <button className={unified ? "on" : ""} onClick={() => !unified && flip()}>
                  {t("diff.unified")}
                </button>
              </span>
              <label className="diff-fold" title={t("diff.foldHint")}>
                <input type="checkbox" checked={fold} onChange={() => setFold(!fold)} /> {t("diff.fold")}
              </label>
            </div>
            <div className="recap-section">{t("diff.files")}</div>
            <ol className="rv-chapters">
              {(files ?? []).map((f) => {
                const c = countLines(f);
                return (
                  <li key={f.path} className={f.path === cur?.path ? "on" : ""}>
                    <button className="diff-file" onClick={() => pick(f.path)} onContextMenu={(e) => (e.preventDefault(), e.stopPropagation(), setFileMenu({ x: e.clientX, y: e.clientY, file: f }))} title={f.path}>
                      <span className="diff-fname">
                        <b>{f.path.split("/").pop()}</b>
                        <span className="dim">{f.path.split("/").slice(0, -1).join("/") || "."}</span>
                      </span>
                      <span className="diff-n">
                        <span className="dash-down">+{c.add}</span> <span className="dash-up">−{c.del}</span>
                      </span>
                    </button>
                  </li>
                );
              })}
            </ol>
          </aside>
          <section className="diff-main">
            {cur && (
              <div className="rv-head diff-path">
                <b>{cur.path}</b>
                {quoted > 0 && (
                  <span key={quoted} className="diff-quoted" title={t("diff.quotedHint")}>
                    <Icon name="reply" size={12} /> {t("diff.quoted", { n: quoted })}
                  </span>
                )}
                {picked && <span className="dim diff-picked">{t("diff.picked", { from: picked.from, to: picked.to })}</span>}
                <span className="diff-nav">
                  <button className="icon-btn" onClick={() => nav.current?.prev()} title={t("diff.prev")} aria-label={t("diff.prev")}>
                    <Icon name="prev" size={15} />
                  </button>
                  <span className="diff-at dim">{at.n ? `${at.i} / ${at.n}` : t("diff.none")}</span>
                  <button className="icon-btn" onClick={() => nav.current?.next()} title={t("diff.next")} aria-label={t("diff.next")}>
                    <Icon name="next" size={15} />
                  </button>
                </span>
              </div>
            )}
            <div className="diff-pane" ref={pane}>
              {!unified && (
                <div
                  className="diff-grip split"
                  onPointerDown={(e) =>
                    dragSplit(e, (x) => {
                      const r = pane.current!.getBoundingClientRect();
                      return ((x - r.left) / r.width) * 100;
                    })
                  }
                />
              )}
              {!files ? <p className="dim diff-wait">{t("common.loading")}</p> : cur ? shown ? <Merge key={`${cur.path}/${unified}/${base}/${fold}`} side={shown} unified={unified} fold={fold} onPick={setPicked} nav={nav} onMenu={(x, y) => setMenu({ x, y })} onAt={(i, n) => setAt({ i, n })} /> : <p className="dim diff-wait">{t("common.loading")}</p> : null}
            </div>
          </section>
          {fileMenu && (
            <CodeMenu at={fileMenu} onClose={() => setFileMenu(null)}>
              <button onClick={() => (setFileMenu(null), quoteFile(fileMenu.file))} title={t("diff.quoteHint")}>
                {t("diff.quoteFile")}
              </button>
              {msg && <button onClick={() => (setFileMenu(null), threadFile(fileMenu.file))}>{t("diff.thread")}</button>}
              <div className="menu-sep" />
              <button onClick={() => (send({ t: "editor_open", panel: o.panel, path: fileMenu.file.path, line: firstChange(fileMenu.file), editor: "nvim" }), setFileMenu(null))}>{t("loc.nvim")}</button>
              <button onClick={() => (send({ t: "editor_open", panel: o.panel, path: fileMenu.file.path, line: firstChange(fileMenu.file), editor: "vscode" }), setFileMenu(null))}>{t("loc.vscode")}</button>
              <button onClick={() => (void copyText(fileMenu.file.path), setFileMenu(null))}>{t("diff.copyPath")}</button>
            </CodeMenu>
          )}
          {menu && cur && (
            <CodeMenu at={menu} onClose={() => setMenu(null)}>
              <button disabled={!picked} onClick={() => (setMenu(null), picked && quote(cur.path, picked))} title={t("diff.quoteHint")}>
                {picked ? t("diff.quote", { from: picked.from, to: picked.to }) : t("diff.quoteNone")}
                {picked?.side === "a" && <span className="dim"> · {t("diff.before")}</span>}
              </button>
              {msg && (
                <button disabled={!picked} onClick={() => (setMenu(null), picked && startThread(cur.path, picked))} title={t("diff.threadHint")}>
                  {t("diff.thread")}
                </button>
              )}
            </CodeMenu>
          )}
          {thread && msg && (
            <aside className="diff-thread">
              {thread.kind === "new" ? (
                <NewThread panel={o.panel} msg={msg.id} quote={thread.quote} who={byId.get(msg.from)} onBack={() => setThread(null)} onOpen={() => (awaitingThread = o.panel)} />
              ) : shownThread ? (
                <ThreadView panel={o.panel} t={shownThread} byId={byId} onBack={() => setThread(null)} onClose={() => setThread(null)} />
              ) : (
                <p className="dim diff-wait">{t("common.loading")}</p>
              )}
            </aside>
          )}
        </div>
      </div>
    </div>,
    document.body,
  );
}

/** Lines added and removed in a file's two sides (for the list; the card has the daemon's count). */
function countLines(s: Side) {
  const a = s.before ? s.before.split("\n") : [];
  const b = s.after ? s.after.split("\n") : [];
  const seen = new Map<string, number>();
  for (const l of a) seen.set(l, (seen.get(l) ?? 0) + 1);
  let add = 0;
  for (const l of b) {
    const n = seen.get(l) ?? 0;
    if (n > 0) seen.set(l, n - 1);
    else add++;
  }
  let del = 0;
  for (const n of seen.values()) del += n;
  return { add, del };
}

/** The first line that differs, to open the file at. */
/** A file's changes as a patch (`@@ -a,n +b,m @@`, the lines taken out and put in), to quote or
 *  discuss the whole of them; and the after side's first and last changed line. */
function patchOf(s: Side) {
  const a = Text.of(s.before.split("\n")), b = Text.of(s.after.split("\n"));
  const out: string[] = [];
  let first = 0, last = 0;
  for (const c of Chunk.build(a, b)) {
    const la = a.lineAt(c.fromA).number, lb = b.lineAt(c.fromB).number;
    const old = c.fromA < c.toA ? a.sliceString(c.fromA, c.endA).split("\n") : [];
    const now = c.fromB < c.toB ? b.sliceString(c.fromB, c.endB).split("\n") : [];
    out.push(`@@ -${la},${old.length} +${lb},${now.length} @@`, ...old.map((l) => `-${l}`), ...now.map((l) => `+${l}`));
    first ||= lb;
    last = lb + Math.max(now.length, 1) - 1;
  }
  return { text: out.join("\n"), from: first || 1, to: last || 1 };
}

function firstChange(s: Side) {
  const a = s.before.split("\n");
  const b = s.after.split("\n");
  let i = 0;
  while (i < a.length && i < b.length && a[i] === b[i]) i++;
  return i + 1;
}

/** A turn's changes in the chat: one button under its words, the files and lines it changed; it opens them all. */
/** Lines added and removed as five squares, the way GitHub shows a change's size at a glance. */
function Squares({ add, del }: { add: number; del: number }) {
  const total = add + del;
  const green = total ? Math.round((add / total) * 5) : 0;
  const red = total ? Math.min(5 - green, Math.round((del / total) * 5)) : 0;
  return (
    <span className="changes-sq" aria-hidden>
      {[0, 1, 2, 3, 4].map((i) => (
        <i key={i} className={i < green ? "add" : i < green + red ? "del" : ""} />
      ))}
    </span>
  );
}

export function ChangesCard({ panel, id, files, msg, threads = 0 }: { panel: string; id: string; files: ChangedFile[]; msg?: string; threads?: number }) {
  const add = files.reduce((n, f) => n + f.add, 0);
  const del = files.reduce((n, f) => n + f.del, 0);
  const names = files.map((f) => f.path.split("/").pop()).join("、");
  const card = (
    <button className="changes-btn" onClick={() => openDiff(panel, id)} title={`${t("diff.turnOpen")}\n${files.map((f) => f.path).join("\n")}`}>
      <Icon name="code" size={13} />
      <span>{t("diff.card", { n: files.length })}</span>
      <span className="changes-n">
        <span className="dash-down">+{add}</span> <span className="dash-up">−{del}</span>
      </span>
      <Squares add={add} del={del} />
      <span className="dim changes-names">{names}</span>
      <span className="changes-go">{t("diff.open")} ›</span>
    </button>
  );
  // Threads on its lines (opened from the diff window): to its list in Materials.
  if (!msg || threads === 0) return card;
  return (
    <div className="changes-row">
      {card}
      <button className="thread-btn has" title={t("thread.countHint", { n: threads })} onClick={() => openThreadsFor(panel, msg, threads, "")}>
        <Icon name="thread" size={13} /> {threads}
      </button>
    </div>
  );
}
