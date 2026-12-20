// The sidebar's mode: chat mode (only chats, by day) or project mode (the projects), remembered.
import { useSyncExternalStore } from "react";

const MODE_KEY = "recursion.sidebarMode";
const subs = new Set<() => void>();
let mode: "chat" | "project" = (() => {
  try {
    return localStorage.getItem(MODE_KEY) === "chat" ? "chat" : "project";
  } catch {
    return "project";
  }
})();
export const useSidebarMode = () => useSyncExternalStore((f) => (subs.add(f), () => subs.delete(f)), () => mode);
export function switchSidebarMode() {
  mode = mode === "chat" ? "project" : "chat";
  try {
    localStorage.setItem(MODE_KEY, mode);
  } catch {}
  subs.forEach((f) => f());
}
