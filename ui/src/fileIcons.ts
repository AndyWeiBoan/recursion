// A file's or folder's icon as VS Code shows it: the Material Icon Theme's (MIT, see fileicons/LICENSE),
// only the ones we use, kept in fileicons/.
const URLS = import.meta.glob("./fileicons/*.svg", { eager: true, query: "?url", import: "default" }) as Record<string, string>;
const url = (name: string) => URLS[`./fileicons/${name}.svg`] ?? URLS["./fileicons/file.svg"];

const BY_EXT: Record<string, string> = {};
const set = (exts: string, icon: string) => exts.split(" ").forEach((e) => (BY_EXT[e] = icon));
set("js mjs cjs", "javascript");
set("ts mts cts", "typescript");
set("jsx", "react");
set("tsx", "react_ts");
set("py pyi", "python");
set("rs", "rust");
set("go", "go");
set("java", "java");
set("kt kts", "kotlin");
set("swift", "swift");
set("c", "c");
set("h", "h");
set("cc cpp cxx", "cpp");
set("hpp hh", "hpp");
set("cs", "csharp");
set("rb", "ruby");
set("php", "php");
set("lua", "lua");
set("html htm", "html");
set("css", "css");
set("scss sass", "sass");
set("less", "less");
set("vue", "vue");
set("svelte", "svelte");
set("json jsonc json5", "json");
set("yml yaml", "yaml");
set("toml", "toml");
set("ini conf cfg", "settings");
set("xml plist", "xml");
set("md mdx markdown", "markdown");
set("txt", "document");
set("log", "log");
set("pdf", "pdf");
set("sh bash zsh fish ps1 bat", "console");
set("svg", "svg");
set("png jpg jpeg gif webp bmp ico avif heic", "image");
set("mp4 mov mkv webm avi", "video");
set("mp3 wav flac ogg m4a", "audio");
set("csv tsv xls xlsx", "table");
set("zip tar gz tgz bz2 xz 7z rar", "zip");
set("lock", "lock");
set("pem key crt", "key");

const BY_NAME: Record<string, string> = {
  dockerfile: "docker",
  "docker-compose.yml": "docker",
  makefile: "makefile",
  ".gitignore": "git",
  ".gitattributes": "git",
  license: "license",
  "license.md": "license",
  "package.json": "nodejs",
  "package-lock.json": "nodejs",
};

export function fileIconUrl(name: string): string {
  const lower = name.toLowerCase();
  if (BY_NAME[lower]) return url(BY_NAME[lower]);
  if (lower.startsWith(".env")) return url("key");
  const dot = lower.lastIndexOf(".");
  return url((dot > 0 && BY_EXT[lower.slice(dot + 1)]) || "file");
}

const FOLDERS: Record<string, string> = {
  src: "src", source: "src", lib: "lib", dist: "dist", build: "dist", out: "dist", target: "dist",
  node_modules: "node", docs: "docs", doc: "docs", scripts: "scripts", script: "scripts", bin: "scripts",
  test: "test", tests: "test", __tests__: "test", spec: "test", ".git": "git", ".github": "github",
  config: "config", ".config": "config", images: "images", img: "images", assets: "images",
  public: "public", static: "public", ui: "ui", components: "ui", crates: "rust",
};

export function folderIconUrl(name: string, open: boolean): string {
  const f = FOLDERS[name.toLowerCase()];
  return url(f ? `folder-${f}${open ? "-open" : ""}` : open ? "folder-open" : "folder");
}

/** Folders that hold what a build or an install made: shown dimmed. */
export const BUILT_DIRS = new Set(["node_modules", "dist", "build", "target", "out", ".next", "__pycache__", ".venv", "venv", "coverage"]);
