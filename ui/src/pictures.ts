// The pictures an agent gave in one turn, for the chat's picture wall (ImageWall.tsx): ones it made
// (Codex's built-in image tool) and picture files it shared (file_share). Kept apart from the
// component, with no DOM, so it can be tested (scripts/pictures-test.mjs).

export type Picture = { id: string; path: string; title?: string; prompt?: string };

/** A file shown as a picture by its name. */
export const PICTURE = /\.(png|jpe?g|gif|webp|svg|ico)$/i;

type ToolLike = { id: string; kind: string; name?: string; detail?: string; summary?: string; result?: string | null; is_error?: boolean };

/** In the turn's order; one still being made, one that failed, a file that isn't a picture, are left out. */
export function picturesOf(turn: ToolLike[]): Picture[] {
  const out: Picture[] = [];
  for (const m of turn) {
    if (m.kind !== "tool" || m.is_error || m.result == null) continue;
    if (m.name === "ImageGeneration") {
      if (m.detail) out.push({ id: m.id, path: m.detail, prompt: m.summary || undefined });
    } else if (m.name && /(^|__|\.)file_share$/.test(m.name)) {
      let a: { path?: unknown; title?: unknown } = {};
      try {
        a = JSON.parse(m.detail ?? "");
      } catch {
        continue;
      }
      if (typeof a.path === "string" && PICTURE.test(a.path)) out.push({ id: m.id, path: a.path, title: typeof a.title === "string" && a.title.trim() ? a.title : undefined });
    }
  }
  // The same file shared twice in a turn shows once, where it first came.
  return out.filter((p, i) => out.findIndex((q) => q.path === p.path) === i);
}

/** The name under a picture: its title, or its file name. */
export const nameOf = (p: Picture) => p.title ?? p.path.split("/").pop() ?? p.path;
