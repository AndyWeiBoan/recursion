// What the human last selected in a Neovim in one of Recursion's terminals (the daemon's
// nvimsel.rs), by project: shown above that project's chat boxes, to send along or set aside.
import { useSyncExternalStore } from "react";

export type EditorSel = { rel: string; from: number; to: number; text: string; func: string; ft: string; at: number };

const bySession = new Map<string, EditorSel>();
const subs = new Set<() => void>();
const changed = () => subs.forEach((f) => f());

export function onEditorSelection(m: { session: string; rel: string; from: number; to: number; text: string; func: string; ft?: string }) {
  if (!m.text) return;
  bySession.set(m.session, { rel: m.rel, from: m.from, to: m.to, text: m.text, func: m.func, ft: m.ft ?? "", at: Date.now() });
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
export const selWhere = (s: EditorSel) => `${s.rel}:${s.from === s.to ? s.from : `${s.from}–${s.to}`}${s.func ? ` · ${s.func}()` : ""}`;

/** The selection as it goes with a message: where, then the code. */
export function selBlock(s: EditorSel) {
  const fence = s.text.includes("```") ? "~~~~" : "```";
  return `> 📎 ${selWhere(s)}\n\n${fence}${s.ft}\n${s.text}\n${fence}`;
}
