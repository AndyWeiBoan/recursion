// Light or dark: the human's choice from Settings › General (kept by the daemon), or the system's.
// It is <html data-theme>, which styles.css's tokens follow; terminals take their colors from here.
import { useSyncExternalStore } from "react";

export type ThemeChoice = "system" | "light" | "dark";
export type Theme = "light" | "dark";

const KEY = "recursion.theme";
const media = typeof matchMedia === "function" ? matchMedia("(prefers-color-scheme: light)") : null;
// Remembered locally too, so the first paint (before the daemon answers) is already right.
let choice: ThemeChoice = (() => {
  try {
    const v = localStorage.getItem(KEY);
    return v === "light" || v === "dark" ? v : "system";
  } catch {
    return "system";
  }
})();
const resolve = (): Theme => (choice === "system" ? (media?.matches ? "light" : "dark") : choice);
let theme = resolve();
const subs = new Set<() => void>();

function apply() {
  const next = resolve();
  document.documentElement.dataset.theme = next;
  if (next === theme) return subs.forEach((f) => f());
  theme = next;
  subs.forEach((f) => f());
}
document.documentElement.dataset.theme = theme;
media?.addEventListener("change", () => choice === "system" && apply());

/** Called with the daemon's saved choice (`null`/absent: follow the system). */
export function syncTheme(saved: string | null | undefined) {
  const next: ThemeChoice = saved === "light" || saved === "dark" ? saved : "system";
  if (next === choice) return;
  choice = next;
  try {
    localStorage.setItem(KEY, next);
  } catch {}
  apply();
}

/** The theme shown now. */
export const currentTheme = () => theme;
/** Called each time it changes (the choice or the system). */
export function onTheme(f: () => void) {
  subs.add(f);
  return () => void subs.delete(f);
}
export function useTheme(): { choice: ThemeChoice; theme: Theme } {
  const t = useSyncExternalStore(onTheme, () => theme);
  const c = useSyncExternalStore(onTheme, () => choice);
  return { choice: c, theme: t };
}
