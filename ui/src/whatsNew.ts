// What this version brought, for the line at the bottom of Home's Welcome. Bump `version` with
// each release that has something to tell; the Welcome page then says "new" once (see `useNews`).
import { useSyncExternalStore } from "react";
import { t } from "./i18n";
import type { IconName } from "./icons";

export const WHATS_NEW: { version: string; items: { icon: IconName; get title(): string; get hint(): string }[] } = {
  version: "0.1.35",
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

/** This version's news has not been looked at on this computer yet. */
export function useNews(): boolean {
  return useSyncExternalStore(
    (f) => (subs.add(f), () => subs.delete(f)),
    () => seen !== WHATS_NEW.version,
  );
}

export function newsSeen() {
  if (seen === WHATS_NEW.version) return;
  seen = WHATS_NEW.version;
  try {
    localStorage.setItem(KEY, seen);
  } catch {}
  subs.forEach((f) => f());
}
