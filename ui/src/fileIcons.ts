// A file's or folder's icon: Tabler's outline icons (MIT, see fileicons/LICENSE), line drawings in
// the same hand as the app's own (Lucide), the languages' known marks, tinted in their colours. Only
// the ones we use, kept in fileicons/.
// Keep the rendered masks inline. WebKit can reuse a cached SVG response for Vite's
// module import at the same path, rejecting the module because it has an image MIME type.
const SVGS = import.meta.glob<string>("./fileicons/*.svg", { eager: true, query: "?raw", import: "default" });
const URLS = Object.fromEntries(
  Object.entries(SVGS).map(([path, svg]) => [path, `data:image/svg+xml,${encodeURIComponent(svg)}`]),
);
const url = (name: string) => URLS[`./fileicons/${name}.svg`] ?? URLS["./fileicons/file.svg"];

type Look = { url: string; color?: string };
const look = (name: string, color?: string): Look => ({ url: url(name), color });

const BY_EXT: Record<string, [string, string?]> = {};
const set = (exts: string, icon: string, color?: string) => exts.split(" ").forEach((e) => (BY_EXT[e] = [icon, color]));
set("js mjs cjs", "brand-javascript", "#e5b72f");
set("ts mts cts", "brand-typescript", "#3178c6");
set("jsx tsx", "brand-react", "#3fb6d8");
set("py pyi", "brand-python", "#3776ab");
set("rs", "brand-rust", "#c4693c");
set("go", "brand-golang", "#00add8");
set("java", "coffee", "#b07219");
set("kt kts", "brand-kotlin", "#a97bff");
set("swift", "brand-swift", "#f05138");
set("c h", "letter-c", "#6e8fbf");
set("cc cpp cxx hpp hh", "brand-cpp", "#f34b7d");
set("cs", "brand-c-sharp", "#68217a");
set("rb", "diamond", "#cc342d");
set("php", "brand-php", "#777bb4");
set("lua", "moon", "#3b5bdb");
set("html htm", "brand-html5", "#e34c26");
set("css", "brand-css3", "#2965f1");
set("scss sass less", "brand-sass", "#cd6799");
set("vue", "brand-vue", "#41b883");
set("svelte", "brand-svelte", "#ff3e00");
set("json jsonc json5", "braces", "#cbae2e");
set("yml yaml toml ini conf cfg", "file-settings", "#a0794d");
set("xml plist", "file-code", "#e37933");
set("md mdx markdown", "markdown", "#519aba");
set("txt log", "file-text");
set("pdf", "file-type-pdf", "#d93025");
set("sh bash zsh fish ps1 bat", "terminal-2", "#4caf50");
set("svg", "file-type-svg", "#e5a00d");
set("png jpg jpeg gif webp bmp ico avif heic", "photo", "#a074c4");
set("mp4 mov mkv webm avi", "movie", "#e44d6f");
set("mp3 wav flac ogg m4a", "music", "#e8a33d");
set("csv tsv xls xlsx", "table", "#217346");
set("zip tar gz tgz bz2 xz 7z rar", "file-zip", "#b58900");
set("lock", "lock");
set("pem key crt", "key", "#c9a227");

const BY_NAME: Record<string, [string, string?]> = {
  dockerfile: ["brand-docker", "#2496ed"],
  "docker-compose.yml": ["brand-docker", "#2496ed"],
  makefile: ["settings"],
  ".gitignore": ["brand-git", "#f05032"],
  ".gitattributes": ["brand-git", "#f05032"],
  license: ["license", "#c9a227"],
  "license.md": ["license", "#c9a227"],
  "package.json": ["brand-nodejs", "#5fa04e"],
  "package-lock.json": ["brand-nodejs", "#5fa04e"],
  ".env": ["key", "#c9a227"],
};

export function fileLook(name: string): Look {
  const lower = name.toLowerCase();
  const dot = lower.lastIndexOf(".");
  const hit = BY_NAME[lower] ?? (lower.startsWith(".env") ? BY_NAME[".env"] : undefined) ?? (dot >= 0 ? BY_EXT[lower.slice(dot + 1)] : undefined);
  return hit ? look(hit[0], hit[1]) : look("file");
}

export function folderLook(open: boolean): Look {
  return look(open ? "folder-open" : "folder");
}

/** Folders that hold what a build or an install made: shown dimmed. */
export const BUILT_DIRS = new Set(["node_modules", "dist", "build", "target", "out", ".next", "__pycache__", ".venv", "venv", "coverage"]);
