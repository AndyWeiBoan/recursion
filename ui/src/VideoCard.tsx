// A video an agent shared, played in the chat under its words (plan #12): the webview's own player
// (play, seek, volume, full screen), with speed and replay beside it. Nothing plays by itself and
// nothing is fetched until it comes into view; out of view it pauses, and leaving the chat stops it
// (the element goes). Read a piece at a time from the daemon (`/file`, Range), never whole.
import { useEffect, useRef, useState } from "react";
import { fileLink, fileUrl, openExternal, send } from "./client";
import { savePieces } from "./clipboard";
import { t } from "./i18n";
import { Icon } from "./icons";
import { nameOf, type Picture } from "./pictures";
import { mediaOk, piecesOf, seekable } from "./media";
import { FloatMenu } from "./SessionTree";
import { addToChat, mediaPayload } from "./refs";

const SPEEDS = [1, 1.5, 2, 0.5];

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
  // Written as it is read: a big video is never held whole (#9 review).
  const save = () => savePieces(v.path.split("/").pop() || "video.mp4", piecesOf(panel, v.path));
  const [playing, setPlaying] = useState(false);
  const [at, setAt] = useState(0);
  const [dur, setDur] = useState(0);
  const [muted, setMuted] = useState(false);
  const [menu, setMenu] = useState(false);
  const moreBtn = useRef<HTMLButtonElement>(null);
  const toggle = () => {
    const el = video.current;
    if (!el) return;
    if (el.paused) void el.play();
    else el.pause();
  };
  const seek = (to: number) => {
    const el = video.current;
    if (el && seekable(dur)) el.currentTime = Math.max(0, Math.min(dur, to));
  };
  // Pressed on the line, dragged along it: where it is let go.
  const scrub = (e: React.PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0 || !seekable(dur)) return;
    const line = e.currentTarget;
    const go = (x: number) => {
      const r = line.getBoundingClientRect();
      seek(((x - r.left) / r.width) * dur);
    };
    go(e.clientX);
    line.setPointerCapture(e.pointerId);
    line.onpointermove = (m) => go(m.clientX);
    line.onpointerup = line.onpointercancel = line.onlostpointercapture = () => (line.onpointermove = null);
  };
  const full = () => {
    const el = box.current?.querySelector<HTMLElement>(".vc-stage");
    if (!el) return;
    if (document.fullscreenElement) void document.exitFullscreen();
    else void el.requestFullscreen?.();
  };
  if (failed || ok === false)
    return (
      <div ref={box} className="vc">
        {/* The webview can't play it (no decoder, or no GStreamer at all): it still opens elsewhere. */}
        <div className="vc-failed">
          <Icon name="play" size={18} />
          <span>{t(ok === false ? "vc.noPlayer" : "vc.cantPlay")}</span>
          <button type="button" onClick={elsewhere}>{t("vc.open")}</button>
        </div>
        <div className="vc-cap" title={v.path}>{name}</div>
      </div>
    );
  return (
    <div ref={box} className="vc">
      <div
        className={`vc-stage${playing ? " playing" : ""}${menu ? " held" : ""}`}
        tabIndex={0}
        onKeyDown={(e) => {
          if (e.key === " " || e.key === "k") e.preventDefault(), toggle();
          else if (e.key === "ArrowLeft") e.preventDefault(), seek(at - 5);
          else if (e.key === "ArrowRight") e.preventDefault(), seek(at + 5);
          else if (e.key === "f") full();
        }}
      >
        <video
          ref={video}
          src={src ?? undefined}
          preload="metadata"
          playsInline
          onClick={toggle}
          onDoubleClick={full}
          onPlay={() => setPlaying(true)}
          onPause={() => setPlaying(false)}
          onTimeUpdate={(e) => setAt(e.currentTarget.currentTime)}
          onLoadedMetadata={(e) => setDur(e.currentTarget.duration || 0)}
          onDurationChange={(e) => setDur(e.currentTarget.duration || 0)}
          onVolumeChange={(e) => setMuted(e.currentTarget.muted)}
          onError={() => src && setFailed(true)}
        />
        {!playing && (
          <button type="button" className="vc-big" onClick={toggle} aria-label={t("vc.play")}>
            <svg viewBox="0 0 24 24"><path d="M7 4.5v15l12-7.5z" /></svg>
          </button>
        )}
        <button ref={moreBtn} type="button" className="vc-more" onClick={() => setMenu((m) => !m)} aria-label={t("vc.more")}>
          <Icon name="more" size={15} />
        </button>
        <div className="vc-ctl">
          <div className="vc-line" onPointerDown={scrub} role="slider" aria-valuemin={0} aria-valuemax={Math.round(dur)} aria-valuenow={Math.round(at)} aria-label={t("vc.seek")}>
            <i style={{ width: `${seekable(dur) ? (at / dur) * 100 : 0}%` }} />
          </div>
          <div className="vc-row">
            <button type="button" onClick={toggle} aria-label={t(playing ? "vc.pause" : "vc.play")}>
              {playing ? <svg viewBox="0 0 24 24"><path d="M7 5h3.5v14H7zM13.5 5H17v14h-3.5z" /></svg> : <svg viewBox="0 0 24 24"><path d="M7 4.5v15l12-7.5z" /></svg>}
            </button>
            <span className="vc-time">{seekable(dur) ? `${clock(at)} / ${clock(dur)}` : clock(at)}</span>
            <span className="vc-gap" />
            <button type="button" className="vc-speed" onClick={() => setSpeed(SPEEDS[(SPEEDS.indexOf(speed) + 1) % SPEEDS.length])} title={t("vc.speed")}>{`${speed}×`}</button>
            <button type="button" onClick={() => video.current && (video.current.muted = !video.current.muted)} aria-label={t(muted ? "vc.unmute" : "vc.mute")}>
              <Icon name={muted ? "muted" : "unmuted"} size={16} />
            </button>
            <button type="button" onClick={full} aria-label={t("vc.full")}>
              <svg viewBox="0 0 24 24" className="line"><path d="M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5" /></svg>
            </button>
          </div>
        </div>
      </div>
      <div className="vc-cap" title={v.path}>{name}</div>
      {menu && (
        <FloatMenu anchor={moreBtn.current} onClose={() => setMenu(false)}>
          <button onClick={() => (setMenu(false), addToChat(panel, mediaPayload(panel, v.path, nameOf(v))))}>{t("ref.add")}</button>
          <button onClick={() => (setMenu(false), void save())}>{t("iw.save")}</button>
          <button onClick={() => (setMenu(false), open())}>{t("iw.window")}</button>
          <button onClick={() => (setMenu(false), elsewhere())}>{t("vc.open")}</button>
        </FloatMenu>
      )}
    </div>
  );
}

const clock = (s: number) => (Number.isFinite(s) ? `${Math.floor(s / 60)}:${String(Math.floor(s % 60)).padStart(2, "0")}` : "0:00");

/** A video on its own (a file previewed in Materials or its own window): the webview's player,
 *  but only where it can play; elsewhere what the chat offers too (the browser, save). Loading a
 *  <video> where GStreamer can't play crashed the page, from here as much as from the chat. */
export function VideoPreview({ panel, path }: { panel: string; path: string }) {
  const [ok, setOk] = useState<boolean | null>(null);
  useEffect(() => void mediaOk().then(setOk), []);
  if (ok === null) return null;
  if (!ok)
    return (
      <div className="vc-failed pv-video-off">
        <span>{t("vc.noPlayer")}</span>
        <span className="vc-failed-acts">
          <button type="button" onClick={() => void fileLink(panel, path).then((u) => { if (u) void openExternal(u); })}>{t("vc.open")}</button>
          <button type="button" onClick={() => void savePieces(path.split("/").pop() || "video.mp4", piecesOf(panel, path))}>{t("iw.save")}</button>
        </span>
      </div>
    );
  return <video className="pv-video" src={fileUrl(panel, path) ?? undefined} controls preload="metadata" playsInline />;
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
