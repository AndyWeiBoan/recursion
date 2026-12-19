// What the chat's players share (VideoCard.tsx, AudioCard.tsx): whether this webview can play at
// all, and a file read whole from the daemon a piece at a time.
import { fileUrl } from "./client";

/** Whether the webview can play here at all (the desktop app asks once; a browser can). Without a
 *  GStreamer that can play (our AppImage), loading a <video> or <audio> crashed the whole page. */
let canPlay: Promise<boolean> | null = null;
export function mediaOk(): Promise<boolean> {
  if (!("__TAURI_INTERNALS__" in window)) return Promise.resolve(true);
  canPlay ??= import("@tauri-apps/api/core").then(({ invoke }) => invoke<boolean>("media_ok")).catch(() => false);
  return canPlay;
}

/** A chat's file a piece at a time (up to 4 MB each, as the daemon answers). */
export async function* piecesOf(panel: string, path: string): AsyncGenerator<ArrayBuffer> {
  const url = fileUrl(panel, path);
  if (!url) return;
  let at = 0;
  for (;;) {
    const r = await fetch(url, { headers: { Range: `bytes=${at}-` } });
    if (!r.ok) throw new Error(`${r.status}`);
    const b = await r.arrayBuffer();
    at += b.byteLength;
    if (b.byteLength) yield b;
    const total = Number(r.headers.get("content-range")?.split("/")[1] ?? at);
    if (!b.byteLength || at >= total) return;
  }
}

/** A chat's file whole, in the pieces of up to 4 MB the daemon answers with (to save it, or to
 *  draw a sound's wave). Null when it can't be read. */
export async function fetchWhole(panel: string, path: string): Promise<ArrayBuffer | null> {
  const url = fileUrl(panel, path);
  if (!url) return null;
  const parts: ArrayBuffer[] = [];
  let at = 0;
  for (;;) {
    const r = await fetch(url, { headers: { Range: `bytes=${at}-` } }).catch(() => null);
    if (!r?.ok) return null;
    const b = await r.arrayBuffer();
    parts.push(b);
    at += b.byteLength;
    const total = Number(r.headers.get("content-range")?.split("/")[1] ?? at);
    if (!b.byteLength || at >= total) break;
  }
  const all = new Uint8Array(at);
  let o = 0;
  for (const p of parts) all.set(new Uint8Array(p), o), (o += p.byteLength);
  return all.buffer;
}

/** A length one can seek in: known and finite (a webm recorded in a browser often says neither). */
export const seekable = (d: number) => Number.isFinite(d) && d > 0;
