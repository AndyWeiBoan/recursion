// The news at the bottom of Home's Welcome. Change NEWS_ID when the notice changes.
import { useSyncExternalStore } from "react";
import { t } from "./i18n";
import type { IconName } from "./icons";

// Keep the original ID so a build version change doesn't show the same notice again.
const NEWS_ID = "0.1.35";

export const WHATS_NEW: { items: { icon: IconName; get title(): string; get hint(): string }[] } = {
  items: [
    { icon: "home", get title() { return t("news.home"); }, get hint() { return t("news.home.hint"); } },
    { icon: "welcome", get title() { return t("news.welcome"); }, get hint() { return t("news.welcome.hint"); } },
  ],
};

const KEY = "recursion.newsSeen";
const subs = new Set<() => void>();
let seen: string | null = (() => {
  try {
    return localStorage.getItem(KEY);
  } catch {
    return null;
  }
})();

/** This notice has not been looked at on this computer yet. */
export function useNews(): boolean {
  return useSyncExternalStore(
    (f) => (subs.add(f), () => subs.delete(f)),
    () => seen !== NEWS_ID,
  );
}

export function newsSeen() {
  if (seen === NEWS_ID) return;
  seen = NEWS_ID;
  try {
    localStorage.setItem(KEY, seen);
  } catch {}
  subs.forEach((f) => f());
}
