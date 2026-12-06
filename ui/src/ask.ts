// A yes-or-no question that waits for the answer. In the app, window.confirm doesn't block (Tauri
// answers it later, as a promise, so whatever came after went on at once): asked through the
// dialog plugin instead, and only a yes goes on.
const isTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

export async function ask(message: string): Promise<boolean> {
  if (!isTauri) return window.confirm(message);
  const { ask: dialog } = await import("@tauri-apps/plugin-dialog");
  return dialog(message, { title: "Recursion", kind: "warning" });
}
