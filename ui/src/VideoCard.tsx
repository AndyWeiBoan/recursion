// A video an agent shared, played in the chat under its words (plan #12): the webview's own player
// (play, seek, volume, full screen), with speed and replay beside it. Nothing plays by itself and
// nothing is fetched until it comes into view; out of view it pauses, and leaving the chat stops it
// (the element goes). Read a piece at a time from the daemon (`/file`, Range), never whole.
import { useEffect, useRef, useState } from "react";
import { fileLink, fileUrl, openExternal, send } from "./client";
import { saveDownload } from "./clipboard";
import { t } from "./i18n";
import { Icon } from "./icons";
import { nameOf, type Picture } from "./pictures";

const SPEEDS = [1, 1.5, 2, 0.5];

/** Whether the webview can play here at all (the desktop app asks once; a browser can). */
let canPlay: Promise<boolean> | null = null;
function mediaOk(): Promise<boolean> {
  if (!("__TAURI_INTERNALS__" in window)) return Promise.resolve(true);
  canPlay ??= import("@tauri-apps/api/core").then(({ invoke }) => invoke<boolean>("media_ok")).catch(() => false);
  return canPlay;
}

function VideoCard({ panel, v }: { panel: string; v: Picture }) {
  const box = useRef<HTMLDivElement>(null);
  const video = useRef<HTMLVideoElement>(null);
  const [seen, setSeen] = useState(false);
  const [failed, setFailed] = useState(false);
  // Without a GStreamer that can play (our AppImage), loading a <video> crashed the whole page.
  const [ok, setOk] = useState<boolean | null>(null);
  useEffect(() => void mediaOk().then(setOk), []);
  const [speed, setSpeed] = useState(1);
  const name = nameOf(v);
  const src = seen && ok ? fileUrl(panel, v.path) : null;
  useEffect(() => {
    const el = box.current;
    if (!el) return;
    const io = new IntersectionObserver(([e]) => {
      if (e.isIntersecting) setSeen(true);
      // Scrolled away: it stops talking.
      else if (video.current && !video.current.paused) video.current.pause();
    }, { rootMargin: "200px" });
    io.observe(el);
    return () => io.disconnect();
  }, []);
  useEffect(() => {
    if (video.current) video.current.playbackRate = speed;
  }, [speed, src]);
  const open = () => send({ t: "file_open_window", panel, path: v.path });
  // In the computer's browser, which plays more formats than the webview (on Linux, what its
  // GStreamer has).
  const elsewhere = () => void fileLink(panel, v.path).then((url) => {
    if (url) void openExternal(url);
  });
  const save = async () => {
    const url = fileUrl(panel, v.path);
    if (!url) return;
    // Pieces of up to 4 MB, as the player reads it, put together.
    const parts: ArrayBuffer[] = [];
    let at = 0;
    for (;;) {
      const r = await fetch(url, { headers: { Range: `bytes=${at}-` } });
      if (!r.ok) return;
      const b = await r.arrayBuffer();
      parts.push(b);
      at += b.byteLength;
      const total = Number(r.headers.get("content-range")?.split("/")[1] ?? at);
      if (!b.byteLength || at >= total) break;
    }
    const all = new Uint8Array(at);
    let o = 0;
    for (const p of parts) all.set(new Uint8Array(p), o), (o += p.byteLength);
    await saveDownload(v.path.split("/").pop() || "video.mp4", all.buffer);
  };
  return (
    <div ref={box} className="vc">
      {failed || ok === false ? (
        // The webview can't play it (a format it has no decoder for): it still opens elsewhere.
        <div className="vc-failed">
          <Icon name="play" size={18} />
          <span>{t(ok === false ? "vc.noPlayer" : "vc.cantPlay")}</span>
          <button type="button" onClick={elsewhere}>{t("vc.open")}</button>
        </div>
      ) : (
        <video ref={video} className="vc-video" src={src ?? undefined} controls preload="metadata" playsInline onError={() => src && setFailed(true)} />
      )}
      <div className="vc-bar">
        <span className="vc-name" title={v.path}>{name}</span>
        {!failed && ok !== false && (
          <>
            <button type="button" onClick={() => setSpeed(SPEEDS[(SPEEDS.indexOf(speed) + 1) % SPEEDS.length])} title={t("vc.speed")}>{`${speed}×`}</button>
            <button
              type="button"
              onClick={() => {
                const el = video.current;
                if (el) (el.currentTime = 0), void el.play();
              }}
              title={t("vc.replay")}
            >
              <Icon name="reload" size={13} />
            </button>
          </>
        )}
        <button type="button" onClick={() => void save()} title={t("iw.save")}><Icon name="download" size={13} /></button>
        <button type="button" onClick={open} title={t("iw.window")}><Icon name="open" size={13} /></button>
      </div>
    </div>
  );
}

export default function Videos({ panel, videos }: { panel: string; videos: Picture[] }) {
  return (
    <div className="vcs">
      {videos.map((v) => (
        <VideoCard key={v.id} panel={panel} v={v} />
      ))}
    </div>
  );
}
