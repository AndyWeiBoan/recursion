import type { IconName } from "./icons";

/** A file's icon and colour by its name, the colours the languages are known by (as on GitHub and
 * in VS Code). Unknown kinds: a plain file. */
const BY_EXT: Record<string, [IconName, string]> = {};
const set = (exts: string, icon: IconName, color: string) => exts.split(" ").forEach((e) => (BY_EXT[e] = [icon, color]));
set("js mjs cjs jsx", "fileCode", "#e5c04a");
set("ts mts cts tsx", "fileCode", "#3178c6");
set("py pyi", "fileCode", "#3776ab");
set("rs", "fileCode", "#dea584");
set("go", "fileCode", "#00add8");
set("java kt kts", "fileCode", "#b07219");
set("swift", "fileCode", "#f05138");
set("c h", "fileCode", "#6e8fbf");
set("cc cpp cxx hpp hh", "fileCode", "#f34b7d");
set("cs", "fileCode", "#178600");
set("rb", "fileCode", "#cc342d");
set("php", "fileCode", "#777bb4");
set("lua", "fileCode", "#000080");
set("html htm", "fileCode", "#e34c26");
set("css scss sass less", "fileCode", "#663399");
set("vue", "fileCode", "#41b883");
set("svelte", "fileCode", "#ff3e00");
set("json jsonc json5", "fileData", "#cbcb41");
set("yml yaml", "fileConfig", "#cb171e");
set("toml ini conf cfg", "fileConfig", "#9c4221");
set("xml plist", "fileData", "#e37933");
set("md mdx markdown", "doc", "#519aba");
set("txt log", "doc", "#8a8a8a");
set("pdf", "doc", "#d93025");
set("sh bash zsh fish ps1 bat", "fileShell", "#89e051");
set("png jpg jpeg gif webp bmp ico svg avif heic", "fileImage", "#a074c4");
set("mp4 mov mkv webm avi", "fileVideo", "#e44d6f");
set("mp3 wav flac ogg m4a", "fileAudio", "#e8a33d");
set("csv tsv xls xlsx", "fileSheet", "#217346");
set("zip tar gz tgz bz2 xz 7z rar", "fileArchive", "#b58900");
set("lock", "fileLock", "#8a8a8a");
set("pem key crt", "fileKey", "#c9a227");

const BY_NAME: Record<string, [IconName, string]> = {
  dockerfile: ["fileConfig", "#2496ed"],
  makefile: ["fileShell", "#6d8086"],
  ".env": ["fileKey", "#c9a227"],
  ".gitignore": ["fileConfig", "#f05032"],
  license: ["doc", "#d4a017"],
};

export function fileIcon(name: string): { icon: IconName; color?: string } {
  const lower = name.toLowerCase();
  const whole = BY_NAME[lower] ?? (lower.startsWith(".env") ? BY_NAME[".env"] : undefined);
  if (whole) return { icon: whole[0], color: whole[1] };
  const dot = lower.lastIndexOf(".");
  const hit = dot > 0 ? BY_EXT[lower.slice(dot + 1)] : undefined;
  return hit ? { icon: hit[0], color: hit[1] } : { icon: "file" };
}

/** Folders that hold what a build or an install made: shown dimmed. */
export const BUILT_DIRS = new Set(["node_modules", "dist", "build", "target", "out", ".next", "__pycache__", ".venv", "venv", "coverage"]);
