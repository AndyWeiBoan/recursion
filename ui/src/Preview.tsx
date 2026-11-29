// A document or a file shown under its row in the drawer (ThreadDrawer): as it looks or as its
// source, as tall as it is up to half the drawer (a grip makes it taller), copied or saved
// from its bar. Nothing opens beside the chat: the widths stay as they are.
import { useEffect, useMemo, useRef, useState } from "react";
import { fetchDocHtml, fetchFile, toast, useDocHtml, useProjectFile } from "./client";
import { copyText, saveDownload } from "./clipboard";
import { isTablePath } from "./csv";
import { CsvTable } from "./Files";
import { t } from "./i18n";
import { Icon } from "./icons";
import { withBridge } from "./Layout";
import { renderMarkdown } from "./WorkspaceView";

export type PreviewItem = { kind: "doc" | "diagram"; doc: string; title: string } | { kind: "file"; path: string; title: string };

const base = (path: string) => path.split("/").pop() ?? path;
const isMarkdown = (path: string) => /\.(md|markdown)$/i.test(path);
/** Shown otherwise than as its text: a doc, a diagram, a table, Markdown. Plain text has no source to switch to. */
const hasSource = (item: PreviewItem) => item.kind !== "file" || isTablePath(item.path) || isMarkdown(item.path);
const textOf = (html: string) => new DOMParser().parseFromString(html, "text/html").body.innerText.trim();

/** What a copy takes: the text of what is shown, or its source. Undefined: nothing to copy (a picture). */
async function contentOf(panel: string, session: string, item: PreviewItem, raw: boolean): Promise<{ text?: string; bytes?: ArrayBuffer; name: string } | null> {
  if (item.kind !== "file") {
    const html = await fetchDocHtml(session, item.doc);
    if (html === null) return null;
    const name = `${item.title || item.doc}.${item.kind === "diagram" ? "svg" : "html"}`;
    return { text: raw || item.kind === "diagram" ? html : textOf(html), name };
  }
  const f = await fetchFile(panel, item.path);
  if (!f || f.error) return null;
  if (f.image) return { bytes: await (await fetch(f.image)).arrayBuffer(), name: base(item.path) };
  return { text: f.text ?? "", name: base(item.path) };
}

/** Copy what is shown (or its source), and say so. */
export async function copyPreview(panel: string, session: string, item: PreviewItem, raw = false) {
  const c = await contentOf(panel, session, item, raw);
  if (!c?.text) return toast(t("preview.nothingToCopy"));
  const ok = await copyText(c.text);
  toast(ok ? t("preview.copied") : t("path.copyFailed"), ok);
}

/** Save it as a file (a doc as its HTML, a file as it is), through the save dialog. */
export async function savePreview(panel: string, session: string, item: PreviewItem) {
  const c = await contentOf(panel, session, item, true);
  if (!c) return toast(t("preview.gone"));
  await saveDownload(c.name, c.bytes ?? (new TextEncoder().encode(c.text ?? "").buffer as ArrayBuffer));
}

export function Preview({ panel, session, item }: { panel: string; session: string; item: PreviewItem }) {
  const [raw, setRaw] = useState(false);
  // Dragged taller (or shorter) by its grip: that height, else its own up to half the drawer.
  const [height, setHeight] = useState<number | null>(null);
  const body = useRef<HTMLDivElement>(null);
  const grip = (e: React.PointerEvent) => {
    e.preventDefault();
    const y0 = e.clientY;
    const h0 = body.current?.getBoundingClientRect().height ?? 200;
    const move = (m: PointerEvent) => setHeight(Math.max(80, Math.round(h0 + m.clientY - y0)));
    const up = () => (window.removeEventListener("pointermove", move), window.removeEventListener("pointerup", up));
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
  };
  return (
    <div className="pv" onPointerDown={(e) => e.stopPropagation()}>
      <div className="pv-bar">
        {hasSource(item) && (
          <span className="pv-seg" role="radiogroup" aria-label={t("preview.view")}>
            <button type="button" role="radio" aria-checked={!raw} className={raw ? "" : "on"} onClick={() => setRaw(false)}>
              {t("preview.content")}
            </button>
            <button type="button" role="radio" aria-checked={raw} className={raw ? "on" : ""} onClick={() => setRaw(true)}>
              {t("preview.source")}
            </button>
          </span>
        )}
        <span className="pv-fill" />
        <button type="button" onClick={() => void copyPreview(panel, session, item, raw)} title={t(raw ? "preview.copySource" : "preview.copyContent")}>
          <Icon name="copy" size={13} /> {t("preview.copy")}
        </button>
        <button type="button" onClick={() => void savePreview(panel, session, item)} title={t("preview.saveHint")}>
          <Icon name="download" size={13} /> {t("preview.save")}
        </button>
      </div>
      <div ref={body} className={`pv-body${height ? " sized" : ""}`} style={height ? { height } : undefined}>
        {item.kind === "file" ? <FilePreview panel={panel} path={item.path} raw={raw} /> : <DocPreview session={session} item={item} raw={raw} fill={!!height} />}
      </div>
      <div className="pv-grip" onPointerDown={grip} onDoubleClick={() => setHeight(null)} title={t("preview.grip")} role="separator" aria-orientation="horizontal" />
    </div>
  );
}

/** A doc in its sandboxed page (as the doc panel shows it), as tall as the page says it is (until
 *  it says, as tall as the preview may be: a long one, the most, doesn't jump once it has). */
function DocPreview({ session, item, raw, fill }: { session: string; item: Extract<PreviewItem, { kind: "doc" | "diagram" }>; raw: boolean; fill: boolean }) {
  const html = useDocHtml(session, item.doc, 0);
  const frame = useRef<HTMLIFrameElement>(null);
  const [tall, setTall] = useState(0);
  const src = useMemo(() => (html && item.kind === "doc" ? withBridge(html) : null), [html, item.kind]);
  useEffect(() => {
    const onMessage = (e: MessageEvent) => {
      if (e.source !== frame.current?.contentWindow || e.data?.recursion !== 1 || e.data.action !== "height") return;
      setTall(Number(e.data.data) || 0);
    };
    window.addEventListener("message", onMessage);
    return () => window.removeEventListener("message", onMessage);
  }, []);
  if (html === undefined) return <p className="pv-note dim">{t("common.loading")}</p>;
  if (html === null) return <p className="pv-note">{t("preview.gone")}</p>;
  if (raw) return <pre className="pv-raw">{html}</pre>;
  if (item.kind === "diagram") return <img className="pv-image" src={`data:image/svg+xml;charset=utf-8,${encodeURIComponent(html)}`} alt={item.title} />;
  return <iframe ref={frame} className="pv-frame" title={item.title} srcDoc={src ?? ""} sandbox="allow-scripts allow-forms allow-modals" style={fill ? { height: "100%" } : { height: tall || Math.round(innerHeight / 2) }} />;
}

/** A project file: a table (CSV), Markdown laid out, a picture, or its text. */
function FilePreview({ panel, path, raw }: { panel: string; path: string; raw: boolean }) {
  const f = useProjectFile(panel, path, 0);
  if (f === undefined) return <p className="pv-note dim">{t("common.loading")}</p>;
  if (f.error) return <p className="pv-note">{f.error}</p>;
  if (f.image) return <img className="pv-image" src={f.image} alt={base(path)} />;
  const text = f.text ?? "";
  if (!raw && isTablePath(path)) return <CsvTable path={path} text={text} />;
  if (!raw && isMarkdown(path)) return <div className="pv-md md" dangerouslySetInnerHTML={{ __html: renderMarkdown(text, {}) }} />;
  return <pre className="pv-raw">{text}</pre>;
}
