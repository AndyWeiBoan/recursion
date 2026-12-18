// Dictation into the chat box (the 🎙 in its toolbar): the desktop app records and turns the speech
// into text offline (src-tauri/src/voice.rs, tools/recursion-stt). One recording at a time, for
// the chat it was started in: the text goes into that chat's draft, even if another is open by
// then, and is never sent by itself.
import { useSyncExternalStore } from "react";
import { flushSync } from "react-dom";

export type VoicePhase =
  | { s: "idle" }
  | { s: "ask"; panel: string; size: number } // the model isn't here yet: fetch it?
  | { s: "downloading"; panel: string; got: number; total: number }
  | { s: "starting"; panel: string }
  // levels: the latest, oldest first, for the wave; said: settled at a pause, guess: the rest so far
  | { s: "recording"; panel: string; since: number; level: number; levels: number[]; rec: number; said: string; guess: string }
  | { s: "transcribing"; panel: string; said: string; guess: string }
  | { s: "error"; panel: string; error: string };

export const voiceAvailable = "__TAURI_INTERNALS__" in window;

let phase: VoicePhase = { s: "idle" };
const subs = new Set<() => void>();
function set(p: VoicePhase) {
  phase = p;
  subs.forEach((f) => f());
}
export function useVoice(): VoicePhase {
  return useSyncExternalStore(
    (f) => (subs.add(f), () => subs.delete(f)),
    () => phase,
  );
}

async function call<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<T>(cmd, args);
}

// The text for each chat, taken by its box (or kept until one opens).
const takers = new Map<string, (text: string) => void>();
const waiting = new Map<string, string[]>();
export function takeVoice(panel: string, take: (text: string) => void) {
  takers.set(panel, take);
  for (const t of waiting.get(panel) ?? []) take(t);
  waiting.delete(panel);
  return () => {
    if (takers.get(panel) === take) takers.delete(panel);
  };
}
function deliver(panel: string, text: string) {
  const take = takers.get(panel);
  if (take) take(text);
  else waiting.set(panel, [...(waiting.get(panel) ?? []), text]);
}

/** How many of the latest levels the wave keeps (one each 100 ms). */
export const WAVE_BARS = 96;

let unlisten: (() => void)[] = [];
async function listenAll() {
  if (unlisten.length) return;
  const { listen } = await import("@tauri-apps/api/event");
  unlisten = [
    await listen<number>("voice-level", (e) => {
      if (phase.s !== "recording") return;
      const level = e.payload / 1000;
      set({ ...phase, level, levels: [...phase.levels.slice(-(WAVE_BARS - 1)), level] });
    }),
    // The words as they are said: the box shows them before the recording stops.
    await listen<{ rec: number; said: string; guess: string }>("voice-text", (e) => {
      if (phase.s !== "recording" || e.payload.rec !== phase.rec) return;
      set({ ...phase, said: e.payload.said, guess: e.payload.guess });
    }),
    await listen<{ got: number; total: number }>("voice-download", (e) => phase.s === "downloading" && set({ ...phase, ...e.payload })),
  ];
}

/** The 🎙: start, or stop and transcribe; in another chat while recording, nothing. */
export async function voiceToggle(panel: string) {
  if (phase.s === "recording") return phase.panel === panel ? void voiceStop() : undefined;
  if (phase.s !== "idle" && phase.s !== "error" && phase.s !== "ask") return;
  await listenAll();
  try {
    const st = await call<{ model: boolean; size: number; downloading: boolean }>("voice_state");
    // No model yet: fetching it is the human's choice, in Settings > About (~240 MB).
    if (!st.model) {
      set({ s: "idle" });
      (await import("./VoicePane")).pointAtVoiceModel();
      return (await import("./Settings")).openSettings("about");
    }
    set({ s: "starting", panel });
    const rec = await call<number>("voice_start");
    set({ s: "recording", panel, since: Date.now(), level: 0, levels: [], rec, said: "", guess: "" });
  } catch (e) {
    set({ s: "error", panel, error: String(e) });
  }
}

/** Yes to fetching the model; recording starts once it's here. */
export async function voiceDownload() {
  if (phase.s !== "ask") return;
  const panel = phase.panel;
  set({ s: "downloading", panel, got: 0, total: phase.size });
  try {
    await call("voice_download");
    set({ s: "idle" });
    await voiceToggle(panel);
  } catch (e) {
    set({ s: "error", panel, error: String(e) });
  }
}

export async function voiceStop() {
  if (phase.s !== "recording") return;
  const panel = phase.panel;
  // What it showed stays until the whole text comes in its place.
  const shown = phase.said + phase.guess;
  set({ s: "transcribing", panel, said: phase.said, guess: phase.guess });
  try {
    const text = (await call<string>("voice_stop")).trim();
    // In the same render as the words shown go: the box never shows the draft without them between.
    if (text) flushSync(() => deliver(panel, text));
    set({ s: "idle" });
  } catch (e) {
    // Reading the end failed: what was shown while recording is kept in the draft, not lost with it.
    if (shown.trim()) flushSync(() => deliver(panel, shown.trim()));
    set({ s: "error", panel, error: String(e) });
  }
}

/** Esc while recording, ✕, or no to the download: nothing is kept. */
export function voiceCancel() {
  if (phase.s === "recording" || phase.s === "starting") void call("voice_cancel").catch(() => {});
  if (phase.s !== "downloading" && phase.s !== "transcribing") set({ s: "idle" });
}
