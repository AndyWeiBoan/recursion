// What the window asks of the browser for files (src/page.rs): sending the person's own to the daemon,
// saving and opening those of a chat, reading pictures, and playing sounds and videos.

/** Sends a file dropped or picked (its made-up path, of CPUI's files.js): the daemon's answer. */
export async function send(url, path, most) {
  const file = globalThis.cpuiFiles?.get(path);
  globalThis.cpuiFiles?.delete(path);
  if (!file) throw new Error('gone');
  if (file.size > most) throw 413;
  const r = await fetch(url, { method: 'POST', body: file, headers: { 'Content-Type': 'application/octet-stream' } });
  if (r.status === 413) throw 413;
  const text = await r.text();
  if (!r.ok) throw new Error(text || String(r.status));
  return text;
}

/** An empty tab, opened while the click still allows it; null if the browser wouldn't. */
export function tab() {
  const t = open('about:blank', '_blank');
  if (t) t.opener = null;
  return t;
}

/** Shows a file in that tab, or shuts it when there is none. */
export function show(t, url) {
  if (url) t.location.replace(url);
  else t.close();
}

/** Downloads what an address answers as an attachment. In a frame: were it not one, this page stays. */
export function save(url) {
  const f = document.createElement('iframe');
  f.style.display = 'none';
  f.src = url;
  document.body.append(f);
  setTimeout(() => f.remove(), 60000);
}

/** Downloads what is here already. */
export function keep(name, bytes) {
  const a = document.createElement('a');
  a.href = URL.createObjectURL(new Blob([bytes], { type: 'application/octet-stream' }));
  a.download = name;
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 60000);
}

export async function copy(png) {
  await navigator.clipboard.write([new ClipboardItem({ 'image/png': new Blob([png], { type: 'image/png' }) })]);
}

// A few at a time, so that many pictures aren't all held whole at once.
const lanes = [Promise.resolve(), Promise.resolve(), Promise.resolve()];
let lane = 0;

/** A picture's pixels (RGBA), no larger than wanted: a square cut out of its middle, or all of it within `w` by `h`.
 *  As an image a drawing (SVG) runs nothing and fetches nothing, and its words have the computer's fonts. */
export function picture(bytes, type, square, w, h, grow) {
  const i = lane++ % lanes.length;
  const made = lanes[i].then(() => read(bytes, type, square, w, h, grow));
  lanes[i] = made.catch(() => {});
  return made;
}

async function read(bytes, type, square, w, h, grow) {
  const url = URL.createObjectURL(new Blob([bytes], { type }));
  try {
    const image = new Image();
    image.src = url;
    await image.decode();
    const [iw, ih] = [image.naturalWidth || 300, image.naturalHeight || 150];
    const k = (square ? Math.max : Math.min)(w / iw, h / ih);
    const by = grow ? k : Math.min(k, 1);
    const [sw, sh] = [iw * by, ih * by].map((x) => Math.max(1, Math.round(x)));
    const [cw, ch] = square ? [Math.min(sw, w), Math.min(sh, h)] : [sw, sh];
    const canvas = new OffscreenCanvas(cw, ch);
    const c = canvas.getContext('2d', { willReadFrequently: true });
    c.imageSmoothingQuality = 'high';
    c.drawImage(image, Math.floor((cw - sw) / 2), Math.floor((ch - sh) / 2), sw, sh);
    return [cw, ch, c.getImageData(0, 0, cw, ch).data];
  } finally {
    URL.revokeObjectURL(url);
  }
}

/** How many seconds a sound is; 0 if it doesn't say. */
export function length(url) {
  return new Promise((done, no) => {
    const a = new Audio();
    a.preload = 'metadata';
    const end = (f, x) => { a.onloadedmetadata = a.onerror = null; a.removeAttribute('src'); a.load(); f(x); };
    a.onloadedmetadata = () => end(done, Number.isFinite(a.duration) ? a.duration : 0);
    a.onerror = () => end(no, new Error('no sound'));
    a.src = url;
  });
}

/** How loud a sound is along its length, in `n` steps or a few more. */
export async function wave(bytes, n) {
  // Few samples are plenty to draw.
  const sound = await new OfflineAudioContext(1, 1, 8000).decodeAudioData(bytes.buffer);
  const all = Array.from({ length: sound.numberOfChannels }, (_, i) => sound.getChannelData(i));
  const step = Math.max(1, Math.floor(sound.length / n));
  const out = new Float32Array(Math.floor(sound.length / step));
  for (let i = 0; i < out.length; i++) {
    let sum = 0;
    for (const c of all) for (let j = i * step; j < (i + 1) * step; j++) sum += c[j] * c[j];
    out[i] = Math.sqrt(sum / (step * all.length));
  }
  return out;
}

// As many pixels as a video's picture has at most: each is read out of the browser, and drawn here.
const MOST = 1280 * 720;

/** Plays a sound (`w` 0) or a video. `say([at, length, playing, ended, failed], [w, h, pixels] or undefined)`
 *  is told how it goes, never from within a call. */
export class Player {
  constructor(url, w, h, from, say) {
    this.say = say;
    this.from = from;
    this.failed = false;
    const v = this.v = document.createElement(w ? 'video' : 'audio');
    v.crossOrigin = 'anonymous';
    v.preload = 'auto';
    v.playsInline = true;
    if (w) {
      this.canvas = document.createElement('canvas');
      this.size(w, h);
    }
    v.addEventListener('loadedmetadata', () => { if (this.from > 0 && this.from < v.duration) v.currentTime = this.from; this.from = 0; this.news(); });
    for (const t of ['durationchange', 'timeupdate', 'play', 'pause', 'ended']) v.addEventListener(t, () => this.news());
    for (const t of ['loadeddata', 'seeked']) v.addEventListener(t, () => this.news(true));
    v.addEventListener('error', () => this.fail());
    v.src = url;
    this.follow();
  }

  /** While it plays: each picture as it comes, or of a sound where it is ten times a second. */
  follow() {
    if (!this.canvas) {
      this.timer = setInterval(() => { if (!this.v.paused) this.news(); }, 100);
    } else if (this.v.requestVideoFrameCallback) {
      const next = () => { if (this.v) { this.news(true); this.v.requestVideoFrameCallback(next); } };
      this.v.requestVideoFrameCallback(next);
    } else {
      this.timer = setInterval(() => { if (!this.v.paused) this.news(true); }, 40);
    }
  }

  fail() {
    if (!this.v) return;
    this.failed = true;
    this.news();
  }

  news(picture) {
    const v = this.v;
    if (!v) return;
    const at = this.from || v.currentTime;
    this.say([at, Number.isFinite(v.duration) ? v.duration : 0, !v.paused && !v.ended && !this.failed, v.ended, this.failed], picture ? this.draw() : undefined);
  }

  /** What it shows now, black beside a picture of another shape. */
  draw() {
    const { v, canvas } = this;
    if (!canvas || v.readyState < 2 || !v.videoWidth) return undefined;
    const { width: w, height: h } = canvas;
    const c = this.c ??= canvas.getContext('2d', { willReadFrequently: true });
    const k = Math.min(w / v.videoWidth, h / v.videoHeight);
    const [dw, dh] = [v.videoWidth * k, v.videoHeight * k];
    c.fillStyle = '#000';
    c.fillRect(0, 0, w, h);
    c.drawImage(v, (w - dw) / 2, (h - dh) / 2, dw, dh);
    return [w, h, c.getImageData(0, 0, w, h).data];
  }

  size(w, h) {
    const k = Math.min(1, Math.sqrt(MOST / (w * h)));
    [this.canvas.width, this.canvas.height] = [Math.max(2, Math.round(w * k)), Math.max(2, Math.round(h * k))];
  }

  play(on) {
    if (!on) return this.v.pause();
    this.v.play().catch((e) => {
      // Stopped or let go of before it began is no failure; nor is a browser that wants another click.
      if (e.name === 'NotSupportedError') this.fail();
      else if (this.v) this.news();
    });
  }

  go(to) {
    // Not before it knows how long it is.
    if (this.v.readyState < 1) this.from = to;
    else this.v.currentTime = to;
  }

  speed(x) { this.v.defaultPlaybackRate = this.v.playbackRate = x; }

  mute(on) { this.v.muted = on; }

  resize(w, h) {
    if (!this.canvas) return;
    this.size(w, h);
    setTimeout(() => this.news(true));
  }

  end() {
    const v = this.v;
    this.v = null;
    clearInterval(this.timer);
    v.pause();
    // Else it goes on loading.
    v.removeAttribute('src');
    v.load();
  }
}
