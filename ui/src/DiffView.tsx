// What an agent changed in a turn (the daemon's changes.rs), looked over like VS Code's diff:
// each file before and after, side by side or in one column, the unchanged stretches folded with
// a few lines of code around each change. CodeMirror's merge view does the work.
import { useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { createPortal } from "react-dom";
import { EditorState, type Extension } from "@codemirror/state";
import { EditorView, lineNumbers } from "@codemirror/view";
import { MergeView, unifiedMergeView } from "@codemirror/merge";
import { syntaxHighlighting, defaultHighlightStyle, HighlightStyle } from "@codemirror/language";
import { tags } from "@lezer/highlight";
import { javascript } from "@codemirror/lang-javascript";
import { rust } from "@codemirror/lang-rust";
import { python } from "@codemirror/lang-python";
import { css } from "@codemirror/lang-css";
import { html } from "@codemirror/lang-html";
import { json } from "@codemirror/lang-json";
import { markdown } from "@codemirror/lang-markdown";
import { t } from "./i18n";
import { send } from "./client";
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
/** Files as git's last commit has them and as they are now, by `panel/path`. */
const gitSides = new Map<string, Side>();
export function onGitDiff(m: { panel: string; path: string; before: string; after: string }) {
  gitSides.set(`${m.panel}/${m.path}`, { path: m.path, before: m.before, after: m.after });
  changed();
}
/** The daemon's answer: a card's two sides. */
export function onChanges(m: { id: string; files: Side[] }) {
  sides.set(m.id, m.files);
  changed();
}

function lang(path: string): Extension {
  const e = path.split(".").pop()?.toLowerCase() ?? "";
  if (["ts", "tsx", "js", "jsx", "mjs", "cjs"].includes(e)) return javascript({ jsx: e.endsWith("x"), typescript: e.startsWith("t") });
  if (e === "rs") return rust();
  if (e === "py") return python();
  if (["css", "scss"].includes(e)) return css();
  if (["html", "htm", "vue", "svelte"].includes(e)) return html();
  if (e === "json") return json();
  if (["md", "mdx", "markdown"].includes(e)) return markdown();
  return [];
}

// Colors from the app's own (styles.css variables), so it follows the theme.
const look = EditorView.theme({
  "&": { backgroundColor: "var(--bg)", color: "var(--fg)", fontSize: "12.5px" },
  ".cm-content": { fontFamily: "var(--mono)" },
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

function Merge({ side, unified, fold }: { side: Side; unified: boolean; fold: boolean }) {
  const host = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const base: Extension[] = [lineNumbers(), lang(side.path), look, syntaxHighlighting(highlight), syntaxHighlighting(defaultHighlightStyle, { fallback: true }), EditorView.editable.of(false), EditorState.readOnly.of(true)];
    // A few lines around each change; what is the same between is folded, to open on a click.
    // The whole file, as VS Code shows it; folded to the changes and a few lines around them if asked.
    const collapse = fold ? { margin: 4, minSize: 6 } : undefined;
    let destroy: () => void;
    // Opened at the first change, in the middle of the view.
    const first = (v: EditorView, at: number | undefined) => at !== undefined && requestAnimationFrame(() => v.dispatch({ effects: EditorView.scrollIntoView(at, { y: "center" }) }));
    if (unified) {
      const v = new EditorView({ parent: host.current!, state: EditorState.create({ doc: side.after, extensions: [...base, unifiedMergeView({ original: side.before, mergeControls: false, collapseUnchanged: collapse })] }) });
      const a = side.after.split("\n"), b = side.before.split("\n");
      let i = 0;
      while (i < a.length && i < b.length && a[i] === b[i]) i++;
      first(v, i < a.length ? v.state.doc.line(Math.min(i + 1, v.state.doc.lines)).from : undefined);
      destroy = () => v.destroy();
    } else {
      const v = new MergeView({ parent: host.current!, a: { doc: side.before, extensions: base }, b: { doc: side.after, extensions: base }, collapseUnchanged: collapse, gutter: true, highlightChanges: true });
      first(v.b, v.chunks[0]?.fromB);
      destroy = () => v.destroy();
    }
    return () => destroy();
  }, [side, unified, fold]);
  return <div className="diff-cm" ref={host} />;
}

/** The floating diff window: one at a time, over everything, the chat usable under it. */
export function DiffView() {
  const o = useStore(() => open);
  const files = useStore(() => (open ? sides.get(open.id) : undefined));
  const [unified, setUnified] = useState(() => localStorage.getItem("recursion.diffUnified") === "1");
  // Against git's last commit (VS Code's working tree), or only what the turn changed.
  const [base, setBase] = useState<"git" | "turn">("git");
  const [fold, setFold] = useState(false);
  const close = () => ((open = null), changed());
  useEffect(() => {
    if (!o) return;
    const key = (e: KeyboardEvent) => e.key === "Escape" && close();
    addEventListener("keydown", key);
    return () => removeEventListener("keydown", key);
  }, [o]);
  const cur = useMemo(() => files?.find((f) => f.path === o?.file) ?? files?.[0], [files, o?.file]);
  const gitSide = useStore(() => (open && cur ? gitSides.get(`${open.panel}/${cur.path}`) : undefined));
  useEffect(() => {
    if (o && cur && base === "git") send({ t: "git_diff_read", panel: o.panel, path: cur.path });
  }, [o?.panel, cur?.path, base]); // eslint-disable-line react-hooks/exhaustive-deps
  const shown = base === "git" ? gitSide : cur;
  // A window floating over the app, moved by its title bar and sized by its corner: the chat
  // stays usable under it.
  const [pos, setPos] = useState<{ x: number; y: number } | null>(null);
  const drag = (e: React.PointerEvent) => {
    if ((e.target as HTMLElement).closest("button")) return;
    const box = (e.currentTarget.parentElement as HTMLElement).getBoundingClientRect();
    const dx = e.clientX - box.left;
    const dy = e.clientY - box.top;
    const move = (ev: PointerEvent) => setPos({ x: Math.max(0, Math.min(innerWidth - 120, ev.clientX - dx)), y: Math.max(0, Math.min(innerHeight - 40, ev.clientY - dy)) });
    const up = () => (removeEventListener("pointermove", move), removeEventListener("pointerup", up));
    addEventListener("pointermove", move);
    addEventListener("pointerup", up);
  };
  if (!o) return null;
  const pick = (file: string) => ((open = { ...o, file }), changed());
  const flip = () => {
    setUnified(!unified);
    try {
      localStorage.setItem("recursion.diffUnified", unified ? "0" : "1");
    } catch {}
  };
  return createPortal(
    <div className="diff-float" role="dialog" aria-label={t("diff.title")} style={pos ? { left: pos.x, top: pos.y, right: "auto", bottom: "auto" } : undefined}>
        <header className="diff-head" onPointerDown={drag}>
          <b>{t("diff.title")}</b>
          {cur && <code className="dim">{cur.path}</code>}
          <span className="diff-sp" />
          <span className="dash-seg" title={t("diff.baseHint")}>
            <button className={base === "git" ? "on" : ""} onClick={() => setBase("git")}>
              {t("diff.vsGit")}
            </button>
            <button className={base === "turn" ? "on" : ""} onClick={() => setBase("turn")}>
              {t("diff.vsTurn")}
            </button>
          </span>
          <button className={`diff-btn${fold ? " on" : ""}`} onClick={() => setFold(!fold)} title={t("diff.foldHint")}>
            {t("diff.fold")}
          </button>
          <span className="dash-seg">
            <button className={!unified ? "on" : ""} onClick={() => unified && flip()}>
              {t("diff.split")}
            </button>
            <button className={unified ? "on" : ""} onClick={() => !unified && flip()}>
              {t("diff.unified")}
            </button>
          </span>
          {cur && (
            <>
              <button className="diff-btn" onClick={() => send({ t: "editor_open", panel: o.panel, path: cur.path, line: firstChange(cur), editor: "vscode" })}>
                VS Code
              </button>
              <button className="diff-btn" onClick={() => send({ t: "editor_open", panel: o.panel, path: cur.path, line: firstChange(cur), editor: "nvim" })}>
                Neovim
              </button>
            </>
          )}
          <button className="modal-x" onClick={close} aria-label={t("common.close")}>
            <Icon name="close" />
          </button>
        </header>
        <div className="diff-body">
          {files && files.length > 1 && (
            <nav className="diff-files">
              {files.map((f) => (
                <button key={f.path} className={f.path === cur?.path ? "on" : ""} onClick={() => pick(f.path)} title={f.path}>
                  <span>{f.path.split("/").pop()}</span>
                  <small className="dim">{f.path.split("/").slice(0, -1).join("/")}</small>
                </button>
              ))}
            </nav>
          )}
          <div className="diff-main">{!files ? <p className="dim diff-wait">{t("common.loading")}</p> : cur ? shown ? <Merge key={`${cur.path}/${unified}/${base}/${fold}`} side={shown} unified={unified} fold={fold} /> : <p className="dim diff-wait">{t("common.loading")}</p> : null}</div>
        </div>
    </div>,
    document.body,
  );
}

/** The first line that differs, to open the file at. */
function firstChange(s: Side) {
  const a = s.before.split("\n");
  const b = s.after.split("\n");
  let i = 0;
  while (i < a.length && i < b.length && a[i] === b[i]) i++;
  return i + 1;
}

/** A turn's changes in the chat: each file's lines added and removed; a click opens the diff. */
export function ChangesCard({ panel, id, files }: { panel: string; id: string; files: ChangedFile[] }) {
  const add = files.reduce((n, f) => n + f.add, 0);
  const del = files.reduce((n, f) => n + f.del, 0);
  return (
    <div className="changes-card">
      <button className="changes-head" onClick={() => openDiff(panel, id)}>
        <Icon name="code" size={14} />
        <span>{t("diff.card", { n: files.length })}</span>
        <span className="dash-down">+{add}</span>
        <span className="dash-up">−{del}</span>
        <span className="changes-open">{t("diff.open")}</span>
      </button>
      {files.map((f) => (
        <button key={f.path} className="changes-file loc-tag" data-path={f.path} data-line={1} onClick={() => openDiff(panel, id, f.path)} title={t("diff.fileHint")}>
          <code>{f.path}</code>
          {f.new && <span className="changes-tag">{t("diff.new")}</span>}
          {f.gone && <span className="changes-tag">{t("diff.gone")}</span>}
          <span className="dash-down">+{f.add}</span>
          <span className="dash-up">−{f.del}</span>
        </button>
      ))}
    </div>
  );
}
