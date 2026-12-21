// A sound an agent shared, played in the chat under its words: no card, the dotted wave of the
// chat box's recording (the same dots, gaps and inks) played back. The dots it has played are lit,
// the rest faint; the pointer over the wave half-lights where a click would go. Speed, save and the
// rest are in its right-click menu. One plays at a time; scrolled away or the chat left, it stops.
import { useEffect, useMemo, useRef, useState } from "react";
import { fileLink, fileUrl, openExternal, send } from "./client";
import { saveDownload } from "./clipboard";
import { t } from "./i18n";
import { fetchWhole, mediaOk, seekable } from "./media";
import { nameOf, type Picture } from "./pictures";
import { FloatMenu } from "./SessionTree";
import { addToChat, mediaPayload } from "./refs";

/** The tallest line; each line is 2px with a 2px gap, as many as fit the width. */
const TALL = 24;
const PITCH = 4;
const SPEEDS = [1, 1.5, 2, 0.5];
/** How finely a sound's loudness is read before it is drawn at the width it has. */
const FINE = 600;
/** The largest file whose wave is drawn, and the longest sound: 25 MB of a compressed file can be
 *  an hour, some 300 MB decoded (#9 review). */
const WAVE_MAX_BYTES = 12 * 1024 * 1024;
const WAVE_MAX_SECONDS = 15 * 60;

/** A file's size, from a one-byte Range answer, without reading it. */
async function sizeOf(panel: string, path: string): Promise<number | null> {
  const url = fileUrl(panel, path);
  if (!url) return null;
  const r = await fetch(url, { headers: { Range: "bytes=0-0" } }).catch(() => null);
  const total = Number(r?.headers.get("content-range")?.split("/")[1]);
  return r?.ok && Number.isFinite(total) ? total : null;
}

// Each file's loudness (a long recording isn't read whole to draw it: past WAVE_MAX_BYTES the wave
// stays a level line), worked out once (decoding is the costly part) and kept while the app runs.
const waves = new Map<string, Promise<number[] | null>>();
let decoding: Promise<void> = Promise.resolve();
async function waveOf(panel: string, path: string): Promise<number[] | null> {
  // Known by its size too: the same name made again (another out.mp3) is drawn again.
  const size = await sizeOf(panel, path);
  if (size === null || size > WAVE_MAX_BYTES) return null;
  const key = `${panel}/${path}/${size}`;
  let w = waves.get(key);
  if (!w) {
    w = (async () => {
      // One at a time: a chat of many sounds doesn't decode them all at once.
      const turn = decoding;
      let done = () => {};
      decoding = new Promise<void>((r) => (done = r));
      await turn;
      try {
        return await read();
      } finally {
        done();
      }
    })();
    async function read(): Promise<number[] | null> {
      const bytes = await fetchWhole(panel, path);
      if (!bytes) return null;
      // Decoded at 8 kHz: plenty for a wave, a sixth of the memory of 48 kHz.
      const ctx = new OfflineAudioContext(1, 1, 8000);
      const buf = await ctx.decodeAudioData(bytes).catch(() => null);
      if (!buf) return [];
      if (buf.duration > WAVE_MAX_SECONDS) return [];
      // Each stretch: its loudness (RMS), each channel's energy added up, not the samples (a sound
      // on one side, or the two out of phase, isn't a flat line; no mixed copy is made either).
      const len = buf.length;
      const step = Math.max(1, Math.floor(len / FINE));
      const chans = Array.from({ length: buf.numberOfChannels }, (_, c) => buf.getChannelData(c));
      return Array.from({ length: Math.min(FINE, len) }, (_, i) => {
        let sum = 0;
        const from = i * step, end = Math.min(len, from + step);
        for (const ch of chans) for (let k = from; k < end; k++) sum += ch[k] * ch[k];
        return Math.sqrt(sum / Math.max(1, (end - from) * chans.length));
      });
    }
    waves.set(key, w);
    // A read that failed (the daemon away a moment) isn't kept: asked again next time. A sound
    // that is too long or can't be decoded is kept as no wave ([]): not fetched again each scroll.
    void w.then((r) => r === null && waves.delete(key));
  }
  return w;
}

/** The loudness drawn as `n` lines: each the loudest of its share, smoothed with its neighbours (no
 *  comb of equal teeth), scaled to the loudest and lifted a little so a quiet stretch still shows. */
function linesOf(fine: number[], n: number): number[] {
  if (!fine.length || n < 1) return [];
  const raw = Array.from({ length: n }, (_, i) => {
    const from = Math.floor((i * fine.length) / n), to = Math.max(from + 1, Math.floor(((i + 1) * fine.length) / n));
    return Math.max(...fine.slice(from, to));
  });
  const smooth = raw.map((v, i) => 0.25 * (raw[i - 1] ?? v) + 0.5 * v + 0.25 * (raw[i + 1] ?? v));
  const top = Math.max(...smooth) || 1;
  return smooth.map((v) => Math.min(1, 0.08 + 0.92 * (v / top) ** 1.1));
}

/** The one playing now: another one starting pauses it. */
let current: HTMLAudioElement | null = null;

function AudioCard({ panel, a }: { panel: string; a: Picture }) {
  const row = useRef<HTMLDivElement>(null);
  const audio = useRef<HTMLAudioElement>(null);
  const [seen, setSeen] = useState(false);
  const [ok, setOk] = useState<boolean | null>(null);
  const [wave, setWave] = useState<number[] | null>(null);
  // As many lines as the width holds, redrawn as it changes.
  const [n, setN] = useState(0);
  const [playing, setPlaying] = useState(false);
  const [at, setAt] = useState(0);
  const [dur, setDur] = useState(0);
  const [hover, setHover] = useState(-1);
  const [speed, setSpeed] = useState(1);
  const [menu, setMenu] = useState<HTMLElement | null>(null);
  const [failed, setFailed] = useState(false);
  const name = nameOf(a);
  useEffect(() => void mediaOk().then(setOk), []);
  useEffect(() => {
    const el = row.current;
    if (!el) return;
    const io = new IntersectionObserver(([e]) => {
      if (e.isIntersecting) setSeen(true);
      else audio.current?.pause();
    }, { rootMargin: "200px" });
    io.observe(el);
    return () => io.disconnect();
  }, []);
  useEffect(() => {
    if (seen && ok) void waveOf(panel, a.path).then(setWave);
  }, [seen, ok, panel, a.path]);
  useEffect(() => {
    const el = row.current?.querySelector<HTMLElement>(".ac-wave");
    if (!el) return;
    const ro = new ResizeObserver(() => setN(Math.max(8, Math.floor((el.clientWidth + 2) / PITCH))));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
  useEffect(() => {
    if (audio.current) audio.current.playbackRate = speed;
  }, [speed]);
  const src = seen && ok ? fileUrl(panel, a.path) : null;
  const toggle = () => {
    const el = audio.current;
    if (!el) return;
    if (!el.paused) return el.pause();
    if (current && current !== el) current.pause();
    current = el;
    void el.play();
  };
  const fraction = (x: number) => {
    const r = row.current?.querySelector(".ac-wave")?.getBoundingClientRect();
    return r ? Math.max(0, Math.min(1, (x - r.left) / r.width)) : 0;
  };
  const scrub = (e: React.PointerEvent<HTMLDivElement>) => {
    // Only the main button: a right-click opens the menu, it doesn't move where it plays (#9 review).
    // A length not known (a webm recorded in a browser): nowhere to go.
    if (e.button !== 0 || !seekable(dur)) return;
    const line = e.currentTarget;
    const go = (x: number) => {
      const el = audio.current;
      if (el) el.currentTime = fraction(x) * dur;
    };
    go(e.clientX);
    line.setPointerCapture(e.pointerId);
    line.onpointermove = (m) => go(m.clientX);
    // Let go, or taken away (another window, a touch scroll): it no longer follows the pointer.
    line.onpointerup = line.onpointercancel = line.onlostpointercapture = () => (line.onpointermove = null);
  };
  // Until its wave is worked out, a level line of the smallest dots: the row's height is already set.
  const levels = useMemo(() => (wave?.length ? linesOf(wave, n) : Array<number>(n).fill(0)), [wave, n]);
  const lit = seekable(dur) ? (at / dur) * n : 0;
  const elsewhere = () => void fileLink(panel, a.path).then((url) => {
    if (url) void openExternal(url);
  });
  const save = async () => {
    const b = await fetchWhole(panel, a.path);
    if (b) await saveDownload(a.path.split("/").pop() || "audio", b);
  };
  const cantPlay = ok === false || failed;
  return (
    <div className="ac">
      <div ref={row} className="ac-row" onContextMenu={(e) => (e.preventDefault(), setMenu(anchorAt({ x: e.clientX, y: e.clientY })))}>
        <button type="button" className="ac-play" onClick={cantPlay ? elsewhere : toggle} aria-label={t(cantPlay ? "vc.open" : playing ? "vc.pause" : "vc.play")} title={cantPlay ? t(ok === false ? "vc.noPlayer" : "vc.cantPlay") : undefined}>
          {playing ? <svg viewBox="0 0 24 24"><path d="M7 5h3.5v14H7zM13.5 5H17v14h-3.5z" /></svg> : <svg viewBox="0 0 24 24" className="pl"><path d="M7 4.5v15l12-7.5z" /></svg>}
        </button>
        <span className="ac-name" title={a.path}>
          {name}
          {speed !== 1 && <span className="ac-speed">{` ${speed}×`}</span>}
        </span>
        <div
          className="ac-wave"
          onPointerDown={cantPlay ? undefined : scrub}
          onMouseMove={(e) => setHover(Math.round(fraction(e.clientX) * n))}
          onMouseLeave={() => setHover(-1)}
          role="slider"
          aria-label={t("vc.seek")}
          aria-valuemin={0}
          aria-valuemax={Math.round(dur)}
          aria-valuenow={Math.round(at)}
        >
          {levels.map((l, i) => (
            <i key={i} className={i < lit ? "on" : hover >= 0 && i < hover ? "ahead" : undefined} style={{ height: `${Math.max(2, Math.round(l * TALL))}px` }} />
          ))}
        </div>
        <span className="ac-time">{seekable(dur) ? `${clock(at)} / ${clock(dur)}` : clock(at)}</span>
        {src && (
          <audio
            ref={audio}
            src={src}
            preload="metadata"
            onPlay={() => setPlaying(true)}
            onPause={() => setPlaying(false)}
            onEnded={(e) => (e.currentTarget.currentTime = 0)}
            onTimeUpdate={(e) => setAt(e.currentTarget.currentTime)}
            onLoadedMetadata={(e) => setDur(e.currentTarget.duration || 0)}
            onDurationChange={(e) => setDur(e.currentTarget.duration || 0)}
            onError={() => setFailed(true)}
          />
        )}
      </div>
      {menu && (
        <FloatMenu anchor={menu} onClose={() => setMenu(null)}>
          <button onClick={() => (setMenu(null), addToChat(panel, mediaPayload(panel, a.path, nameOf(a))))}>{t("ref.add")}</button>
          {!cantPlay && <button onClick={() => (setMenu(null), setSpeed(SPEEDS[(SPEEDS.indexOf(speed) + 1) % SPEEDS.length]))}>{`${t("vc.speed")}：${SPEEDS[(SPEEDS.indexOf(speed) + 1) % SPEEDS.length]}×`}</button>}
          <button onClick={() => (setMenu(null), void save())}>{t("iw.save")}</button>
          <button onClick={() => (setMenu(null), send({ t: "file_open_window", panel, path: a.path }))}>{t("iw.window")}</button>
          <button onClick={() => (setMenu(null), elsewhere())}>{t("vc.open")}</button>
        </FloatMenu>
      )}
    </div>
  );
}

/** Where a right-click was, as an element the menu can sit by. */
function anchorAt(p: { x: number; y: number }): HTMLElement {
  const el = document.createElement("span");
  el.getBoundingClientRect = () => new DOMRect(p.x, p.y, 0, 0);
  el.contains = () => false;
  return el;
}

const clock = (s: number) => (Number.isFinite(s) ? `${Math.floor(s / 60)}:${String(Math.floor(s % 60)).padStart(2, "0")}` : "0:00");

export default function Audios({ panel, audios }: { panel: string; audios: Picture[] }) {
  return (
    <div className="acs">
      {audios.map((a) => (
        <AudioCard key={a.id} panel={panel} a={a} />
      ))}
    </div>
  );
}
