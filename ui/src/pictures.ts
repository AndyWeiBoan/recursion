// The pictures an agent gave in one turn, for the chat's picture wall (ImageWall.tsx): ones it made
// (Codex's built-in image tool) and picture files it shared (file_share). Kept apart from the
// component, with no DOM, so it can be tested (scripts/pictures-test.mjs).

export type Picture = { id: string; path: string; title?: string; prompt?: string };

/** A file shown as a picture by its name. */
export const PICTURE = /\.(png|jpe?g|gif|webp|svg|ico)$/i;
/** A file played in the chat by its name (MP4 plays everywhere; WebM where the webview can). */
export const VIDEO = /\.(mp4|m4v|webm|mov|ogv)$/i;
/** A sound played in the chat by its name. */
export const AUDIO = /\.(mp3|m4a|aac|wav|ogg|oga|opus|flac)$/i;

type ToolLike = { id: string; kind: string; name?: string; detail?: string; summary?: string; result?: string | null; is_error?: boolean };

/** In the turn's order; one still being made, one that failed, a file that isn't a picture, are left out. */
export function picturesOf(turn: ToolLike[]): Picture[] {
  return sharedOf(turn, PICTURE, true);
}

/** The videos it shared in the turn, the same way (file_share of an .mp4 and the like). */
export function videosOf(turn: ToolLike[]): Picture[] {
  return sharedOf(turn, VIDEO, false);
}

/** The sounds it shared in the turn (file_share of an .mp3 and the like). */
export function audiosOf(turn: ToolLike[]): Picture[] {
  return sharedOf(turn, AUDIO, false);
}

function sharedOf(turn: ToolLike[], kind: RegExp, made: boolean): Picture[] {
  const out: Picture[] = [];
  for (const m of turn) {
    if (m.kind !== "tool" || m.is_error || m.result == null) continue;
    if (m.name === "ImageGeneration") {
      if (!made) continue;
      if (m.detail) out.push({ id: m.id, path: m.detail, prompt: m.summary || undefined });
    } else if (m.name && /(^|__|\.)file_share$/.test(m.name)) {
      let a: { path?: unknown; title?: unknown } = {};
      try {
        a = JSON.parse(m.detail ?? "");
      } catch {
        continue;
      }
      if (typeof a.path === "string" && kind.test(a.path)) out.push({ id: m.id, path: a.path, title: typeof a.title === "string" && a.title.trim() ? a.title : undefined });
    }
  }
  // The same file shared twice in a turn shows once, where it first came.
  return out.filter((p, i) => out.findIndex((q) => q.path === p.path) === i);
}

/** The name under a picture: its title, or its file name. */
export const nameOf = (p: Picture) => p.title ?? p.path.split("/").pop() ?? p.path;

/** Where the picture `id` is among those shown (`shown`, twins taken out of `all`); a twin, where
 *  the one kept in its place is. Kept by id, not index: a twin found later moves the others along
 *  (#9 review). */
export function openAt(id: string, shown: Picture[], all: Picture[], thumbs: Record<string, string>): number {
  const i = shown.findIndex((p) => p.id === id);
  if (i >= 0) return i;
  const twin = all.find((p) => p.id === id);
  const kept = twin ? shown.findIndex((p) => thumbs[p.id] && thumbs[p.id] === thumbs[twin.id]) : -1;
  return Math.max(0, kept);
}
