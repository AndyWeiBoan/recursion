// What the human last selected in a Neovim in one of Recursion's terminals (the daemon's
// nvimsel.rs), by project: shown above that project's chat boxes, to send along or set aside.
import { useSyncExternalStore } from "react";
import type { CodeSel } from "./types";

export type EditorSel = { rel: string; from: number; to: number; text: string; func: string; ft: string; at: number };

const bySession = new Map<string, EditorSel>();
const subs = new Set<() => void>();
const changed = () => subs.forEach((f) => f());

export function onEditorSelection(m: { session: string; rel: string; from: number; to: number; text: string; func: string; ft?: string }) {
  if (!m.text) return;
  bySession.set(m.session, { rel: m.rel, from: m.from, to: m.to, text: m.text, func: m.func, ft: m.ft ?? "", at: Date.now() });
  changed();
}

/** Lines picked elsewhere (the diff window) to quote: shown in the project's chat boxes like a Neovim selection. */
export function quoteCode(session: string, sel: Omit<EditorSel, "at">) {
  bySession.set(session, { ...sel, at: Date.now() });
  changed();
}

/** Set aside (✕) or sent: gone until something new is selected. */
export function dropEditorSel(session: string) {
  if (bySession.delete(session)) changed();
}

export function useEditorSel(session: string | undefined) {
  return useSyncExternalStore(
    (f) => (subs.add(f), () => subs.delete(f)),
    () => (session ? bySession.get(session) : undefined),
  );
}

/** Where it is, as the chip and the message say it: "ui/src/App.tsx:206–214 · App()". */
export const selWhere = (s: { rel?: string; file?: string; from: number; to: number; func?: string }) => `${s.rel ?? s.file}:${s.from === s.to ? s.from : `${s.from}–${s.to}`}${s.func ? ` · ${s.func}()` : ""}`;

/** The selection as it goes with a message (its own field: a tag in the chat, the whole to the agents). */
export const toCodeSel = (s: EditorSel): CodeSel => ({ file: s.rel, from: s.from, to: s.to, func: s.func, ft: s.ft, text: s.text });
