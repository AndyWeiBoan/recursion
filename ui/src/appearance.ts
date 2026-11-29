// Fonts, from Settings › General: the interface's, the fixed-width one (code, paths, terminals),
// and terminals' size. Kept on this computer only (what fonts there are differs from one to
// the next), like the zoom (zoom.ts). An empty font is the built-in stack in styles.css.
import { useSyncExternalStore } from "react";

export interface Fonts {
  sans: string;
  mono: string;
  /** Terminals' text size, px. */
  term: number;
}
export const SANS = '-apple-system, BlinkMacSystemFont, "PingFang TC", "Noto Sans TC", "Segoe UI", sans-serif';
export const MONO = '"JetBrains Mono", "SF Mono", Menlo, "Noto Sans Mono CJK TC", monospace';
// Terminals also try the Nerd Fonts, for prompts drawn with their symbols.
const TERM_MONO = '"JetBrains Mono", "SF Mono", Menlo, "Symbols Nerd Font Mono", "JetBrainsMono Nerd Font Mono", "Hack Nerd Font Mono", "MesloLGS Nerd Font Mono", "FiraCode Nerd Font Mono", "Noto Sans Mono CJK TC", monospace';
export const TERM_SIZES = { min: 9, max: 24, base: 13 };

const KEY = "recursion.fonts";
let fonts: Fonts = (() => {
  try {
    const v = JSON.parse(localStorage.getItem(KEY) ?? "{}");
    return { sans: String(v.sans ?? ""), mono: String(v.mono ?? ""), term: Number(v.term) || TERM_SIZES.base };
  } catch {
    return { sans: "", mono: "", term: TERM_SIZES.base };
  }
})();
const subs = new Set<() => void>();

// A name as CSS takes it: quoted, without what would end the quote.
const quote = (name: string) => `"${name.replace(/["\\]/g, "")}"`;
/** The stack with the chosen font first (the built-in ones stay behind it, for what it lacks). */
const stack = (name: string, rest: string) => (name.trim() ? `${quote(name.trim())}, ${rest}` : rest);
export const termFamily = () => stack(fonts.mono, TERM_MONO);

function apply() {
  const s = document.documentElement.style;
  s.setProperty("--sans", stack(fonts.sans, SANS));
  s.setProperty("--mono", stack(fonts.mono, MONO));
}
apply();

export const currentFonts = () => fonts;
export function setFonts(next: Partial<Fonts>) {
  fonts = { ...fonts, ...next };
  fonts.term = Math.max(TERM_SIZES.min, Math.min(TERM_SIZES.max, Math.round(fonts.term)));
  try {
    localStorage.setItem(KEY, JSON.stringify(fonts));
  } catch {}
  apply();
  subs.forEach((f) => f());
}
export function onFonts(f: () => void) {
  subs.add(f);
  return () => void subs.delete(f);
}
export const useFonts = () => useSyncExternalStore(onFonts, () => fonts);
