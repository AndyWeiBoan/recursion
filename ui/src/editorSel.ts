// What the human last selected in a Neovim in one of Recursion's terminals (the daemon's
// nvimsel.rs), by project: shown above that project's chat boxes, to send along or set aside.
import { useSyncExternalStore } from "react";
import type { CodeSel } from "./types";

/** `live`: Neovim's own selection, followed as it changes (one at a time); the others were quoted. */
export type EditorSel = { rel: string; from: number; to: number; text: string; func: string; ft: string; at: number; live?: boolean };

const NONE: EditorSel[] = [];
const bySession = new Map<string, EditorSel[]>();
const subs = new Set<() => void>();
const changed = () => subs.forEach((f) => f());

export function onEditorSelection(m: { session: string; rel: string; from: number; to: number; text: string; func: string; ft?: string }) {
  if (!m.text) return;
  const kept = (bySession.get(m.session) ?? NONE).filter((s) => !s.live);
  bySession.set(m.session, [...kept, { rel: m.rel, from: m.from, to: m.to, text: m.text, func: m.func, ft: m.ft ?? "", at: Date.now(), live: true }]);
  changed();
}

/** Lines picked elsewhere (the diff window) to quote: shown in the project's chat boxes like a
 *  Neovim selection, one more each time (the same lines again only once). Returns how many there are. */
export function quoteCode(session: string, sel: Omit<EditorSel, "at" | "live">) {
  const list = (bySession.get(session) ?? NONE).filter((s) => !(s.rel === sel.rel && s.from === sel.from && s.to === sel.to));
  bySession.set(session, [...list, { ...sel, at: Date.now() }]);
  changed();
  return list.length + 1;
}

/** Set aside (✕, the one at `at`) or sent (all): gone until something new is selected. */
export function dropEditorSel(session: string, at?: number) {
  const list = bySession.get(session);
  if (!list) return;
  const left = at === undefined ? [] : list.filter((s) => s.at !== at);
  if (left.length) bySession.set(session, left);
  else bySession.delete(session);
  changed();
}

export function useEditorSel(session: string | undefined) {
  return useSyncExternalStore(
    (f) => (subs.add(f), () => subs.delete(f)),
    () => (session ? bySession.get(session) ?? NONE : NONE),
  );
}

/** Where it is, as the chip and the message say it: "ui/src/App.tsx:206–214 · App()". */
export const selWhere = (s: { rel?: string; file?: string; from: number; to: number; func?: string }) => `${s.rel ?? s.file}:${s.from === s.to ? s.from : `${s.from}–${s.to}`}${s.func ? ` · ${s.func}()` : ""}`;

/** The selection as it goes with a message (its own field: a tag in the chat, the whole to the agents). */
export const toCodeSel = (s: EditorSel): CodeSel => ({ file: s.rel, from: s.from, to: s.to, func: s.func, ft: s.ft, text: s.text });
