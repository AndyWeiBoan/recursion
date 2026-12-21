// The pictures of one agent turn, under its words (plan #13): one shows larger, several side by
// side in square tiles that wrap. Only thumbnails, asked for as they come into view; the picture
// itself is read when it is opened. The boxes have their size before anything loads, so nothing
// below moves as they fill in.
import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { send, toast, useProjectFile, useThumb } from "./client";
import { copyPath, saveDownload } from "./clipboard";
import { t } from "./i18n";
import { Icon } from "./icons";
import { nameOf, openAt, type Picture } from "./pictures";
import { addToChat, mediaPayload } from "./refs";
import { FloatMenu } from "./SessionTree";

/** Whether `el` is in view (a little before, so it is there by the time it is). */
function useSeen<T extends Element>(): [React.RefObject<T>, boolean] {
  const ref = useRef<T>(null);
  const [seen, setSeen] = useState(false);
  useEffect(() => {
    if (seen || !ref.current) return;
    const io = new IntersectionObserver((es) => es.some((e) => e.isIntersecting) && setSeen(true), { rootMargin: "300px" });
    io.observe(ref.current);
    return () => io.disconnect();
  }, [seen]);
  return [ref, seen];
}

function Tile({ panel, p, big, onOpen, onThumb, hidden }: { panel: string; p: Picture; big: boolean; onOpen: () => void; onThumb: (id: string, thumb: string) => void; hidden: boolean }) {
  const [ref, seen] = useSeen<HTMLButtonElement>();
  const thumb = useThumb(panel, p.path, seen, big ? 512 : 256);
  // Right-click: into the chat box, as a reference.
  const [menu, setMenu] = useState(false);
  useEffect(() => {
    if (thumb) onThumb(p.id, thumb);
  }, [thumb]);
  if (hidden) return null;
  const name = nameOf(p);
  return (
    <>
    {menu && (
      <FloatMenu anchor={ref.current} onClose={() => setMenu(false)}>
        <button onClick={() => (setMenu(false), addToChat(panel, mediaPayload(panel, p.path, name)))}>{t("ref.add")}</button>
      </FloatMenu>
    )}
    <button ref={ref} type="button" className={`iw-tile${big ? " big" : ""}${thumb === undefined ? " loading" : ""}`} onClick={onOpen} onContextMenu={(e) => (e.preventDefault(), setMenu(true))} title={p.prompt ? `${name}\n${p.prompt}` : name}>
      {thumb ? (
        <img src={thumb} alt={name} draggable={false} />
      ) : thumb === null ? (
        // Gone, not a picture it can read, or too big to make small: the name, and it still opens.
        <span className="iw-missing">
          <Icon name="image" size={18} />
          <span>{name}</span>
        </span>
      ) : null}
    </button>
    </>
  );
}

export default function ImageWall({ panel, pictures: all }: { panel: string; pictures: Picture[] }) {
  // The picture open, by its id: a twin found later moves the others along, and an index then
  // pointed at another picture (#9 review).
  const [openId, setOpenId] = useState<string | null>(null);
  const back = useRef<HTMLElement | null>(null);
  // The same picture twice (Codex makes one, copies it into the project and shares the copy): two
  // paths, one picture. Known by their thumbnails being the same; the first one is kept.
  const [thumbs, setThumbs] = useState<Record<string, string>>({});
  const onThumb = (id: string, t: string) => setThumbs((m) => (m[id] === t ? m : { ...m, [id]: t }));
  const twice = new Set(all.filter((p, i) => thumbs[p.id] && all.slice(0, i).some((q) => thumbs[q.id] === thumbs[p.id])).map((p) => p.id));
  const pictures = all.filter((p) => !twice.has(p.id));
  if (!pictures.length) return null;
  // Sized by how many came, not how many are left: going from small to large tiles once a twin is
  // found asked for other thumbnails, and the twin had to be found again (a flicker, #9 review).
  const one = all.length === 1;
  return (
    <div className={`iw${one ? " one" : ""}`}>
      {/* Every tile stays mounted (a hidden one still says its thumbnail): the order is the turn's. */}
      {all.map((p) => (
        <Tile
          key={p.id}
          panel={panel}
          p={p}
          big={one}
          hidden={twice.has(p.id)}
          onThumb={onThumb}
          onOpen={() => {
            back.current = document.activeElement as HTMLElement | null;
            setOpenId(p.id);
          }}
        />
      ))}
      {openId !== null && (
        <Viewer
          panel={panel}
          pictures={pictures}
          at={openAt(openId, pictures, all, thumbs)}
          go={(i) => setOpenId(pictures[i]?.id ?? null)}
          close={() => {
            setOpenId(null);
            // Back where it was: the tile it was opened from (the chat isn't scrolled by it).
            back.current?.focus({ preventScroll: true });
          }}
        />
      )}
    </div>
  );
}

/** One picture whole, over everything: ← → through the turn's pictures, wheel or + − to zoom, drag
 *  to move it when zoomed, Esc to close. Copy, save and open in its own window. */
function Viewer({ panel, pictures, at, go, close }: { panel: string; pictures: Picture[]; at: number; go: (i: number) => void; close: () => void }) {
  const p = pictures[at];
  const f = useProjectFile(panel, p.path, 0);
  const [zoom, setZoom] = useState(1);
  const [pan, setPan] = useState({ x: 0, y: 0 });
  const drag = useRef<{ x: number; y: number; px: number; py: number } | null>(null);
  const many = pictures.length > 1;
  const zoomTo = (z: number) => {
    const n = Math.min(8, Math.max(1, Math.round(z * 100) / 100));
    setZoom(n);
    if (n === 1) setPan({ x: 0, y: 0 });
  };
  useEffect(() => (setZoom(1), setPan({ x: 0, y: 0})), [at]);
  useEffect(() => {
    // Taken before the chat's own keys: Esc here closes the picture, it doesn't stop an agent.
    const key = (e: KeyboardEvent) => {
      const k = e.key;
      const mine = k === "Escape" || k === "ArrowLeft" || k === "ArrowRight" || k === "+" || k === "=" || k === "-" || k === "0";
      if (!mine) return;
      e.preventDefault();
      e.stopPropagation();
      if (k === "Escape") close();
      else if (k === "ArrowLeft" && many) go((at - 1 + pictures.length) % pictures.length);
      else if (k === "ArrowRight" && many) go((at + 1) % pictures.length);
      else if (k === "+" || k === "=") zoomTo(zoom * 1.25);
      else if (k === "-") zoomTo(zoom / 1.25);
      else zoomTo(1);
    };
    window.addEventListener("keydown", key, true);
    return () => window.removeEventListener("keydown", key, true);
  });
  const name = nameOf(p);
  const bytes = async () => (f?.image ? await (await fetch(f.image)).arrayBuffer() : null);
  const copy = async () => {
    const b = await bytes();
    try {
      if (!b || typeof ClipboardItem === "undefined") throw new Error("no image clipboard");
      const type = f?.image?.slice(5, f.image.indexOf(";")) || "image/png";
      await navigator.clipboard.write([new ClipboardItem({ [type]: new Blob([b], { type }) })]);
      toast(t("iw.copied"), true);
    } catch {
      // The webview can't put a picture on the clipboard: its path instead, and say so.
      await copyPath(p.path);
      toast(t("iw.copiedPath"), true);
    }
  };
  const save = async () => {
    const b = await bytes();
    if (b) await saveDownload(p.path.split("/").pop() || "image.png", b);
  };
  return createPortal(
    <div className="iw-viewer" role="dialog" aria-label={name} onClick={(e) => e.target === e.currentTarget && close()}>
      <div className="iw-bar">
        <span className="iw-name" title={p.path}>
          {name}
          {many && <span className="iw-count">{`${at + 1} / ${pictures.length}`}</span>}
        </span>
        <button type="button" onClick={() => zoomTo(zoom / 1.25)} title={t("iw.zoomOut")}><Icon name="zoomOut" size={15} /></button>
        <button type="button" className="iw-zoom" onClick={() => zoomTo(1)} title={t("iw.fit")}>{Math.round(zoom * 100)}%</button>
        <button type="button" onClick={() => zoomTo(zoom * 1.25)} title={t("iw.zoomIn")}><Icon name="zoomIn" size={15} /></button>
        <button type="button" onClick={() => void copy()} title={t("iw.copy")}><Icon name="copy" size={15} /></button>
        <button type="button" onClick={() => void save()} title={t("iw.save")}><Icon name="download" size={15} /></button>
        <button type="button" onClick={() => send({ t: "file_open_window", panel, path: p.path })} title={t("iw.window")}><Icon name="open" size={15} /></button>
        <button type="button" onClick={close} title={t("iw.close")}><Icon name="close" size={15} /></button>
      </div>
      <div
        className={`iw-stage${zoom > 1 ? " zoomed" : ""}`}
        onClick={(e) => e.target === e.currentTarget && close()}
        onWheel={(e) => zoomTo(zoom * (e.deltaY < 0 ? 1.1 : 1 / 1.1))}
        onPointerDown={(e) => {
          if (zoom === 1 || e.button !== 0) return;
          drag.current = { x: e.clientX, y: e.clientY, px: pan.x, py: pan.y };
          e.currentTarget.setPointerCapture(e.pointerId);
        }}
        onPointerMove={(e) => drag.current && setPan({ x: drag.current.px + e.clientX - drag.current.x, y: drag.current.py + e.clientY - drag.current.y })}
        onPointerUp={() => (drag.current = null)}
      >
        {f?.image ? (
          <img src={f.image} alt={name} draggable={false} style={{ transform: `translate(${pan.x}px, ${pan.y}px) scale(${zoom})` }} />
        ) : f ? (
          <div className="iw-error">{f.error || t("iw.cantShow")}</div>
        ) : (
          <div className="iw-wait" />
        )}
        {many && (
          <>
            <button type="button" className="iw-nav prev" onClick={() => go((at - 1 + pictures.length) % pictures.length)} title={t("iw.prev")}><Icon name="prev" size={18} /></button>
            <button type="button" className="iw-nav next" onClick={() => go((at + 1) % pictures.length)} title={t("iw.next")}><Icon name="next" size={18} /></button>
          </>
        )}
      </div>
      {p.prompt && <div className="iw-prompt">{p.prompt}</div>}
    </div>,
    document.body,
  );
}
