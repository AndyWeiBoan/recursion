// The color theme: the human's choice from Settings › General (kept by the daemon), a theme or a
// family that follows the system (themes.ts). <html data-theme> says light or dark; a theme
// other than Recursion's own two also sets styles.css's tokens on <html>. Terminals take their
// colors from here, the dark theme's when the human wants them dark always.
import { useSyncExternalStore } from "react";
import { FAMILIES, THEMES, themeById, tokens, TOKEN_NAMES, type ThemeDef } from "./themes";

export type Theme = "light" | "dark";

const KEY = "recursion.theme";
const TERM_KEY = "recursion.termDark";
const media = typeof matchMedia === "function" ? matchMedia("(prefers-color-scheme: light)") : null;
const read = (k: string) => {
  try {
    return localStorage.getItem(k);
  } catch {
    return null;
  }
};
const write = (k: string, v: string) => {
  try {
    localStorage.setItem(k, v);
  } catch {}
};

/** What the daemon keeps: a family ("fam:<id>", following the system) or a theme's id. Absent
 *  is Recursion's own following the system; "light" / "dark" are from before there were themes. */
export function normalize(saved: string | null | undefined): string {
  if (!saved) return "fam:default";
  if (saved === "light") return "default-light";
  if (saved === "dark") return "default-dark";
  if (saved.startsWith("fam:") ? FAMILIES.some((f) => `fam:${f.id}` === saved) : themeById(saved)) return saved;
  return "fam:default";
}
// Remembered locally too, so the first paint (before the daemon answers) is already right.
let choice = normalize(read(KEY));
let termDark = read(TERM_KEY) === "1";
const systemDark = () => !media?.matches;

/** The theme shown now. */
function resolve(): ThemeDef {
  if (choice.startsWith("fam:")) {
    const f = FAMILIES.find((x) => `fam:${x.id}` === choice) ?? FAMILIES[0];
    return themeById(systemDark() ? f.dark : f.light)!;
  }
  return themeById(choice) ?? THEMES[0];
}
/** The dark one that goes with the choice: the family's, the theme itself, or Recursion's. */
function darkOf(): ThemeDef {
  if (choice.startsWith("fam:")) return themeById((FAMILIES.find((x) => `fam:${x.id}` === choice) ?? FAMILIES[0]).dark)!;
  const t = themeById(choice);
  return t?.dark ? t : THEMES[0];
}

let shown = resolve();
const subs = new Set<() => void>();

function apply() {
  shown = resolve();
  const root = document.documentElement;
  root.dataset.theme = shown.dark ? "dark" : "light";
  // A look beyond the colors (styles.css's `:root[data-look]`), for the themes that have one.
  // The layout is one for every theme now (the Claude-style one); a theme only picks colors.
  root.dataset.look = shown.look ?? "claude";
  // Recursion's own are styles.css's values; any other sets every token.
  const own = shown.id === "default-dark" || shown.id === "default-light";
  const set = own ? null : tokens(shown);
  for (const n of TOKEN_NAMES) if (set) root.style.setProperty(n, set[n]);
  else root.style.removeProperty(n);
  subs.forEach((f) => f());
}
apply();
media?.addEventListener("change", () => choice.startsWith("fam:") && apply());

/** Called with the daemon's saved choice. */
export function syncTheme(saved: string | null | undefined) {
  const next = normalize(saved);
  if (next === choice) return;
  choice = next;
  write(KEY, next);
  apply();
}

/** Terminals dark whatever the theme (the dark theme that goes with it), or the theme's own. */
export function setTermDark(on: boolean) {
  termDark = on;
  write(TERM_KEY, on ? "1" : "0");
  subs.forEach((f) => f());
}

/** The theme shown now, light or dark. */
export const currentTheme = (): Theme => (shown.dark ? "dark" : "light");
/** What a terminal shows: the theme's colors, or the dark theme's (see setTermDark). */
export const terminalColors = () => (termDark && !shown.dark ? darkOf() : shown).term;
/** Called each time any of it changes (the choice, the system, the terminals' setting). */
export function onTheme(f: () => void) {
  subs.add(f);
  return () => void subs.delete(f);
}
export function useTheme(): { choice: string; shown: ThemeDef; termDark: boolean } {
  const c = useSyncExternalStore(onTheme, () => choice);
  const s = useSyncExternalStore(onTheme, () => shown);
  const d = useSyncExternalStore(onTheme, () => termDark);
  return { choice: c, shown: s, termDark: d };
}
