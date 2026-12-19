// A document or a file shown under its row in the drawer (ThreadDrawer): as it looks or as its
// source, as tall as the space below its row allows (a grip changes that), copied or saved
// from its bar. Nothing opens beside the chat: the widths stay as they are.
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { fetchDocHtml, fetchFile, getWorkspace, send, toast, useDocHtml, useProjectFile } from "./client";
import { AUDIO, VIDEO } from "./pictures";
import Audios from "./AudioCard";
import { VideoPreview } from "./VideoCard";
import { copyText, saveDownload } from "./clipboard";
import { isTablePath } from "./csv";
import { CsvTable } from "./Files";
import { t } from "./i18n";
import { Icon } from "./icons";
import { docAction, withBridge } from "./Layout";
import { renderMarkdown, replyToDocPart } from "./WorkspaceView";
import { prepareSource } from "./sourcePreview";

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

export function Preview({ panel, session, item, onClose }: { panel: string; session: string; item: PreviewItem; onClose: () => void }) {
  const [raw, setRaw] = useState(false);
  const [height, setHeight] = useState<number | null>(null);
  const root = useRef<HTMLDivElement>(null);
  const body = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const preview = root.current;
    const content = body.current;
    const item = preview?.closest<HTMLElement>(".td-item");
    const row = item?.querySelector<HTMLElement>(":scope > .td-row");
    const list = item?.closest<HTMLElement>(".td-list");
    if (!preview || !content || !item || !row || !list) return;

    const chrome = preview.offsetHeight - content.offsetHeight
      + parseFloat(getComputedStyle(preview).marginTop) + parseFloat(getComputedStyle(preview).marginBottom);
    const inset = parseFloat(getComputedStyle(list).paddingTop);
    const fit = () => {
      const room = list.clientHeight - row.offsetHeight - chrome - 2 * inset;
      preview.style.setProperty("--pv-space", `${Math.max(0, Math.floor(room))}px`);
    };
    fit();
    const resize = new ResizeObserver(fit);
    resize.observe(list);
    return () => resize.disconnect();
  }, []);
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
    <div ref={root} className="pv" onPointerDown={(e) => e.stopPropagation()}>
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
        <button type="button" onClick={onClose} aria-label={t("preview.hide")} title={t("preview.hide")}>
          <Icon name="close" size={13} />
        </button>
      </div>
      <div ref={body} className={`pv-body${height ? " sized" : ""}`} style={height ? { height } : undefined}>
        {item.kind === "file" ? <FilePreview panel={panel} path={item.path} raw={raw} /> : <DocPreview panel={panel} session={session} item={item} raw={raw} fill={!!height} />}
      </div>
      <div className="pv-grip" onPointerDown={grip} onDoubleClick={() => setHeight(null)} title={t("preview.grip")} role="separator" aria-orientation="horizontal" />
    </div>
  );
}

/** A doc in its sandboxed page, with scrolling inside the frame once it reaches the available height. */
function DocPreview({ panel, session, item, raw, fill }: { panel: string; session: string; item: Extract<PreviewItem, { kind: "doc" | "diagram" }>; raw: boolean; fill: boolean }) {
  const html = useDocHtml(session, item.doc, 0);
  const frame = useRef<HTMLIFrameElement>(null);
  const [tall, setTall] = useState<number | "viewport">(0);
  const src = useMemo(() => (html && item.kind === "doc" ? withBridge(html) : null), [html, item.kind]);
  useEffect(() => {
    const onMessage = (e: MessageEvent) => {
      if (e.source !== frame.current?.contentWindow || e.data?.recursion !== 1) return;
      // A form's answer, a prompt, a copy or a download: as in the doc's own window (they used to
      // be dropped here, so a form filled in the drawer sent nothing).
      if (e.data.action !== "height") return docAction(session, item.doc, e.data);
      const measured = Number(e.data.data);
      if (!Number.isFinite(measured) || measured < 1) return;
      // A viewport-height layout can report the 1px probe itself. Keep that layout at the
      // available height so it also follows drawer and window resizes.
      setTall((previous) => previous === "viewport" || (previous === 0 && measured <= 2) ? "viewport" : measured);
    };
    window.addEventListener("message", onMessage);
    return () => window.removeEventListener("message", onMessage);
  }, [session, item.doc]);
  if (html === undefined) return <p className="pv-note dim">{t("common.loading")}</p>;
  if (html === null) return <p className="pv-note">{t("preview.gone")}</p>;
  if (raw) return <SourcePreview text={html} name={item.kind === "diagram" ? "diagram.svg" : "document.html"} />;
  if (item.kind === "diagram") return <img className="pv-image" src={`data:image/svg+xml;charset=utf-8,${encodeURIComponent(html)}`} alt={item.title} />;
  const frameHeight = fill ? "100%" : tall === "viewport" ? "var(--pv-space, 50vh)" : tall || 1;
  return (
    <>
      <iframe ref={frame} className="pv-frame" title={item.title} srcDoc={src ?? ""} sandbox="allow-scripts allow-forms allow-modals" style={{ height: frameHeight }} />
      <DocPickMenu frame={frame} chat={panel} doc={item.doc} />
    </>
  );
}

/** Right-click on selected words or a picture in a document's page (its bridge posts "pick"): a
 *  menu to answer exactly that in the chat the document belongs to, or to copy the words. */
export function DocPickMenu({ frame, chat, doc }: { frame: React.RefObject<HTMLIFrameElement | null>; chat: string | null; doc: string }) {
  const [pick, setPick] = useState<{ x: number; y: number; text: string; quote: string; image: boolean } | null>(null);
  useEffect(() => {
    const onMessage = (e: MessageEvent) => {
      if (!frame.current || e.source !== frame.current.contentWindow || e.data?.recursion !== 1) return;
      if (e.data.action === "unpick") return setPick(null);
      if (e.data.action !== "pick") return;
      const r = frame.current.getBoundingClientRect();
      const im = e.data.image as { alt: string; src: string } | null;
      const text = String(e.data.text ?? "");
      const quote = im ? `[image${im.alt ? `: ${im.alt}` : ""}${im.src ? ` (${im.src})` : ""}]` : text;
      if (quote) setPick({ x: r.left + Number(e.data.x), y: r.top + Number(e.data.y), text, quote, image: !!im });
    };
    window.addEventListener("message", onMessage);
    return () => window.removeEventListener("message", onMessage);
  }, [frame]);
  useEffect(() => {
    if (!pick) return;
    const close = () => setPick(null);
    const onDown = (e: MouseEvent) => !(e.target as HTMLElement).closest?.(".doc-pick") && close();
    document.addEventListener("mousedown", onDown, true);
    window.addEventListener("blur", close);
    document.addEventListener("scroll", close, true);
    return () => {
      document.removeEventListener("mousedown", onDown, true);
      window.removeEventListener("blur", close);
      document.removeEventListener("scroll", close, true);
    };
  }, [pick]);
  return (
    <>
      {pick &&
        createPortal(
          <div
            className="menu sel-actions doc-pick"
            role="menu"
            style={{ left: pick.x, top: pick.y }}
            ref={(el) => {
              // Keep it fully on screen: its size is only known once it is drawn.
              if (!el) return;
              el.style.left = `${Math.max(8, Math.min(pick.x, window.innerWidth - el.offsetWidth - 8))}px`;
              el.style.top = `${Math.max(8, Math.min(pick.y, window.innerHeight - el.offsetHeight - 8))}px`;
            }}
          >
            {chat && (
              <button
                role="menuitem"
                onClick={() => {
                  if (!replyToDocPart(chat, getWorkspace(chat)?.messages ?? [], doc, pick.quote)) toast(t("doc.noCard"));
                  else send({ t: "panel_focus", panel: chat });
                  setPick(null);
                }}
              >
                <Icon name="reply" size={14} /> {t(pick.image ? "menu.replyImage" : "menu.replyThis")}
              </button>
            )}
            {pick.text && (
              <button role="menuitem" onClick={() => (void copyText(pick.text), setPick(null))}>
                <Icon name="copy" size={14} /> {t("menu.copySelection")}
              </button>
            )}
          </div>,
          document.body,
        )}
    </>
  );
}

/** A project file: a video played, a table (CSV), Markdown laid out, a picture, or its text. */
function FilePreview({ panel, path, raw }: { panel: string; path: string; raw: boolean }) {
  // A video is played from the daemon a piece at a time, never read whole as text.
  if (VIDEO.test(path)) return <VideoPreview panel={panel} path={path} />;
  // A sound: the chat's player (its wave, the same check that it can play), not its bytes as text.
  if (AUDIO.test(path)) return <div className="pv-audio"><Audios panel={panel} audios={[{ id: path, path }]} /></div>;
  return <FileContentPreview panel={panel} path={path} raw={raw} />;
}

function FileContentPreview({ panel, path, raw }: { panel: string; path: string; raw: boolean }) {
  const f = useProjectFile(panel, path, 0);
  if (f === undefined) return <p className="pv-note dim">{t("common.loading")}</p>;
  if (f.error) return <p className="pv-note">{f.error}</p>;
  if (f.image) return <img className="pv-image" src={f.image} alt={base(path)} />;
  const text = f.text ?? "";
  if (!raw && isTablePath(path)) return <CsvTable path={path} text={text} />;
  if (!raw && isMarkdown(path)) return <div className="pv-md md" dangerouslySetInnerHTML={{ __html: renderMarkdown(text, {}) }} />;
  return <SourcePreview text={text} name={path} />;
}

function SourcePreview({ text, name }: { text: string; name: string }) {
  const input = useMemo(() => ({ text, name }), [text, name]);
  const [result, setResult] = useState<{ input: typeof input; source: Awaited<ReturnType<typeof prepareSource>> }>();
  useEffect(() => {
    let active = true;
    void prepareSource(input.text, input.name).then((source) => {
      if (active) setResult({ input, source });
    });
    return () => { active = false; };
  }, [input]);
  const source = result?.input === input ? result.source : { text };
  return (
    <pre className="pv-raw">
      {source.html === undefined ? <code>{source.text}</code> : <code className="hljs" dangerouslySetInnerHTML={{ __html: source.html }} />}
    </pre>
  );
}
