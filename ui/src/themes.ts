// The color themes to pick from in Settings › General: Recursion's own two (styles.css's tokens,
// as they are) and well-known ones (their published palettes, MIT-licensed). A theme names a few
// colors; the rest of styles.css's tokens are worked out from them (see `tokens`), and its
// terminal colors give the code highlighting too.
import type { ITheme } from "@xterm/xterm";

export interface ThemeDef {
  id: string;
  name: string;
  dark: boolean;
  /** The panel, the window around it, what sits on it (your messages, code), body text, quieter text. */
  bg: string;
  side: string;
  raised: string;
  fg: string;
  dim: string;
  /** Yours / your turn; done, failed, waiting, working. */
  accent: string;
  ok: string;
  err: string;
  warn: string;
  blue: string;
  term: ITheme;
  /** A look beyond its colors (styles.css, `:root[data-look]`): "claude" sets agents' replies
   *  in a serif without a bubble, yours in a soft rounded one, all in one centred column. */
  look?: "claude";
}

const ansi = (c: string[]) => {
  const k = ["black", "red", "green", "yellow", "blue", "magenta", "cyan", "white", "brightBlack", "brightRed", "brightGreen", "brightYellow", "brightBlue", "brightMagenta", "brightCyan", "brightWhite"] as const;
  return Object.fromEntries(k.map((n, i) => [n, c[i]])) as Partial<ITheme>;
};

export const THEMES: ThemeDef[] = [
  {
    id: "default-dark", name: "Default Dark", dark: true,
    bg: "#1d1e22", side: "#26272c", raised: "#2b2c32", fg: "#e8e8ea", dim: "#8d8f98",
    accent: "#e8714a", ok: "#4fae7a", err: "#e05a4f", warn: "#f6c177", blue: "#6ea3f0",
    term: { background: "#1d1e22", foreground: "#e6e6e8", cursor: "#e8714a", cursorAccent: "#1d1e22", selectionBackground: "#4a4b5599",
      ...ansi(["#26272c", "#ff6b6b", "#4ade80", "#f6c177", "#6aa6ff", "#c792ea", "#3fd6c3", "#d7d8dc", "#6b6d76", "#ff8787", "#86efac", "#ffd28a", "#93c0ff", "#dab3f5", "#7fe8da", "#ffffff"]) },
  },
  {
    id: "default-light", name: "Default Light", dark: false,
    bg: "#ffffff", side: "#f3f3f4", raised: "#f4f4f5", fg: "#18181b", dim: "#5b5c64",
    accent: "#c2501f", ok: "#1a7f4b", err: "#cc3439", warn: "#a15c00", blue: "#2f6fe4",
    term: { background: "#f7f7f8", foreground: "#18181b", cursor: "#c2501f", cursorAccent: "#f7f7f8", selectionBackground: "#2f6fe433",
      ...ansi(["#18181b", "#cf222e", "#116329", "#9a6700", "#0550ae", "#8250df", "#1b7c83", "#6e7781", "#57606a", "#a40e26", "#1a7f37", "#7d4e00", "#218bff", "#a475f9", "#3192aa", "#8c959f"]) },
  },
  {
    id: "tokyo-night", name: "Tokyo Night", dark: true,
    bg: "#1a1b26", side: "#16161e", raised: "#24283b", fg: "#c0caf5", dim: "#737aa2",
    accent: "#7aa2f7", ok: "#9ece6a", err: "#f7768e", warn: "#e0af68", blue: "#7aa2f7",
    term: { background: "#1a1b26", foreground: "#c0caf5", cursor: "#c0caf5", cursorAccent: "#1a1b26", selectionBackground: "#33467c",
      ...ansi(["#15161e", "#f7768e", "#9ece6a", "#e0af68", "#7aa2f7", "#bb9af7", "#7dcfff", "#a9b1d6", "#414868", "#f7768e", "#9ece6a", "#e0af68", "#7aa2f7", "#bb9af7", "#7dcfff", "#c0caf5"]) },
  },
  {
    id: "tokyo-night-day", name: "Tokyo Night Day", dark: false,
    bg: "#e1e2e7", side: "#d0d5e3", raised: "#c4c8da", fg: "#3760bf", dim: "#6172b0",
    accent: "#2e7de9", ok: "#587539", err: "#f52a65", warn: "#8c6c3e", blue: "#2e7de9",
    term: { background: "#e1e2e7", foreground: "#3760bf", cursor: "#3760bf", cursorAccent: "#e1e2e7", selectionBackground: "#b7c1e3",
      ...ansi(["#e9e9ed", "#f52a65", "#587539", "#8c6c3e", "#2e7de9", "#9854f1", "#007197", "#6172b0", "#a1a6c5", "#f52a65", "#587539", "#8c6c3e", "#2e7de9", "#9854f1", "#007197", "#3760bf"]) },
  },
  {
    id: "catppuccin-mocha", name: "Catppuccin Mocha", dark: true,
    bg: "#1e1e2e", side: "#181825", raised: "#313244", fg: "#cdd6f4", dim: "#a6adc8",
    accent: "#cba6f7", ok: "#a6e3a1", err: "#f38ba8", warn: "#f9e2af", blue: "#89b4fa",
    term: { background: "#1e1e2e", foreground: "#cdd6f4", cursor: "#f5e0dc", cursorAccent: "#1e1e2e", selectionBackground: "#585b70",
      ...ansi(["#45475a", "#f38ba8", "#a6e3a1", "#f9e2af", "#89b4fa", "#f5c2e7", "#94e2d5", "#bac2de", "#585b70", "#f38ba8", "#a6e3a1", "#f9e2af", "#89b4fa", "#f5c2e7", "#94e2d5", "#a6adc8"]) },
  },
  {
    id: "catppuccin-latte", name: "Catppuccin Latte", dark: false,
    bg: "#eff1f5", side: "#e6e9ef", raised: "#ccd0da", fg: "#4c4f69", dim: "#6c6f85",
    accent: "#8839ef", ok: "#40a02b", err: "#d20f39", warn: "#df8e1d", blue: "#1e66f5",
    term: { background: "#eff1f5", foreground: "#4c4f69", cursor: "#dc8a78", cursorAccent: "#eff1f5", selectionBackground: "#acb0be",
      ...ansi(["#5c5f77", "#d20f39", "#40a02b", "#df8e1d", "#1e66f5", "#ea76cb", "#179299", "#acb0be", "#6c6f85", "#d20f39", "#40a02b", "#df8e1d", "#1e66f5", "#ea76cb", "#179299", "#bcc0cc"]) },
  },
  {
    id: "nord", name: "Nord", dark: true,
    bg: "#2e3440", side: "#272c36", raised: "#3b4252", fg: "#eceff4", dim: "#a3abb9",
    accent: "#88c0d0", ok: "#a3be8c", err: "#bf616a", warn: "#ebcb8b", blue: "#81a1c1",
    term: { background: "#2e3440", foreground: "#d8dee9", cursor: "#d8dee9", cursorAccent: "#2e3440", selectionBackground: "#4c566a",
      ...ansi(["#3b4252", "#bf616a", "#a3be8c", "#ebcb8b", "#81a1c1", "#b48ead", "#88c0d0", "#e5e9f0", "#4c566a", "#bf616a", "#a3be8c", "#ebcb8b", "#81a1c1", "#b48ead", "#8fbcbb", "#eceff4"]) },
  },
  {
    id: "gruvbox-dark", name: "Gruvbox Dark", dark: true,
    bg: "#282828", side: "#1d2021", raised: "#3c3836", fg: "#ebdbb2", dim: "#a89984",
    accent: "#fe8019", ok: "#b8bb26", err: "#fb4934", warn: "#fabd2f", blue: "#83a598",
    term: { background: "#282828", foreground: "#ebdbb2", cursor: "#ebdbb2", cursorAccent: "#282828", selectionBackground: "#504945",
      ...ansi(["#282828", "#cc241d", "#98971a", "#d79921", "#458588", "#b16286", "#689d6a", "#a89984", "#928374", "#fb4934", "#b8bb26", "#fabd2f", "#83a598", "#d3869b", "#8ec07c", "#ebdbb2"]) },
  },
  {
    id: "dracula", name: "Dracula", dark: true,
    bg: "#282a36", side: "#21222c", raised: "#44475a", fg: "#f8f8f2", dim: "#a0a3b8",
    accent: "#bd93f9", ok: "#50fa7b", err: "#ff5555", warn: "#f1fa8c", blue: "#8be9fd",
    term: { background: "#282a36", foreground: "#f8f8f2", cursor: "#f8f8f2", cursorAccent: "#282a36", selectionBackground: "#44475a",
      ...ansi(["#21222c", "#ff5555", "#50fa7b", "#f1fa8c", "#bd93f9", "#ff79c6", "#8be9fd", "#f8f8f2", "#6272a4", "#ff6e6e", "#69ff94", "#ffffa5", "#d6acff", "#ff92df", "#a4ffff", "#ffffff"]) },
  },
  {
    id: "github-dark", name: "GitHub Dark", dark: true,
    bg: "#0d1117", side: "#010409", raised: "#21262d", fg: "#e6edf3", dim: "#9198a1",
    accent: "#4493f8", ok: "#3fb950", err: "#f85149", warn: "#d29922", blue: "#4493f8",
    term: { background: "#0d1117", foreground: "#e6edf3", cursor: "#4493f8", cursorAccent: "#0d1117", selectionBackground: "#264f78",
      ...ansi(["#484f58", "#ff7b72", "#3fb950", "#d29922", "#58a6ff", "#bc8cff", "#39c5cf", "#b1bac4", "#6e7681", "#ffa198", "#56d364", "#e3b341", "#79c0ff", "#d2a8ff", "#56d4dd", "#ffffff"]) },
  },
  {
    // Primer's dark_dimmed: the canvas, its inset, the overlay; its fg, accent and status colors.
    id: "github-dark-dimmed", name: "GitHub Dark Dimmed", dark: true,
    bg: "#22272e", side: "#1c2128", raised: "#2d333b", fg: "#adbac7", dim: "#768390",
    accent: "#539bf5", ok: "#57ab5a", err: "#e5534b", warn: "#c69026", blue: "#539bf5",
    term: { background: "#22272e", foreground: "#adbac7", cursor: "#539bf5", cursorAccent: "#22272e", selectionBackground: "#4184e466",
      ...ansi(["#545d68", "#f47067", "#57ab5a", "#c69026", "#539bf5", "#b083f0", "#39c5cf", "#909dab", "#636e7b", "#ff938a", "#6bc46d", "#daaa3f", "#6cb6ff", "#dcbdfb", "#56d4dd", "#cdd9e5"]) },
  },
  {
    id: "vscode-dark", name: "VS Code Dark", dark: true,
    bg: "#1f1f1f", side: "#181818", raised: "#2b2b2b", fg: "#cccccc", dim: "#9d9d9d",
    accent: "#0078d4", ok: "#2ea043", err: "#f85149", warn: "#cca700", blue: "#4daafc",
    term: { background: "#181818", foreground: "#cccccc", cursor: "#cccccc", cursorAccent: "#181818", selectionBackground: "#264f78",
      ...ansi(["#000000", "#cd3131", "#0dbc79", "#e5e510", "#2472c8", "#bc3fbc", "#11a8cd", "#e5e5e5", "#666666", "#f14c4c", "#23d18b", "#f5f543", "#3b8eea", "#d670d6", "#29b8db", "#e5e5e5"]) },
  },
  {
    id: "github-light", name: "GitHub Light", dark: false,
    bg: "#ffffff", side: "#f6f8fa", raised: "#eff2f5", fg: "#1f2328", dim: "#59636e",
    accent: "#0969da", ok: "#1a7f37", err: "#d1242f", warn: "#9a6700", blue: "#0969da",
    term: { background: "#f6f8fa", foreground: "#1f2328", cursor: "#0969da", cursorAccent: "#f6f8fa", selectionBackground: "#0969da33",
      ...ansi(["#24292f", "#cf222e", "#116329", "#4d2d00", "#0969da", "#8250df", "#1b7c83", "#6e7781", "#57606a", "#a40e26", "#1a7f37", "#633c01", "#218bff", "#a475f9", "#3192aa", "#8c959f"]) },
  },
  {
    id: "vscode-light", name: "VS Code Light", dark: false,
    bg: "#ffffff", side: "#f8f8f8", raised: "#f2f2f2", fg: "#3b3b3b", dim: "#616161",
    accent: "#005fb8", ok: "#2ea043", err: "#e51400", warn: "#bf8803", blue: "#005fb8",
    term: { background: "#f8f8f8", foreground: "#3b3b3b", cursor: "#005fb8", cursorAccent: "#f8f8f8", selectionBackground: "#add6ff",
      ...ansi(["#000000", "#cd3131", "#00bc00", "#949800", "#0451a5", "#bc05bc", "#0598bc", "#555555", "#666666", "#cd3131", "#14ce14", "#b5ba00", "#0451a5", "#bc05bc", "#0598bc", "#a5a5a5"]) },
  },
  {
    id: "solarized-light", name: "Solarized Light", dark: false,
    bg: "#fdf6e3", side: "#eee8d5", raised: "#eee8d5", fg: "#586e75", dim: "#839496",
    accent: "#268bd2", ok: "#859900", err: "#dc322f", warn: "#b58900", blue: "#268bd2",
    term: { background: "#fdf6e3", foreground: "#586e75", cursor: "#586e75", cursorAccent: "#fdf6e3", selectionBackground: "#eee8d5",
      ...ansi(["#073642", "#dc322f", "#859900", "#b58900", "#268bd2", "#d33682", "#2aa198", "#93a1a1", "#002b36", "#cb4b16", "#586e75", "#657b83", "#839496", "#6c71c4", "#93a1a1", "#073642"]) },
  },
  // Claude's desktop app: warm paper and charcoal, terracotta; and a plain white and grey.
  {
    id: "claude-light", name: "Claude Light", dark: false, look: "claude",
    bg: "#f5f4ee", side: "#efede5", raised: "#e8e5db", fg: "#2b2a27", dim: "#73706a",
    accent: "#c96442", ok: "#4c7a4e", err: "#b53b2e", warn: "#a66a22", blue: "#3d6fb4",
    term: { background: "#faf9f5", foreground: "#2b2a27", cursor: "#c96442", cursorAccent: "#faf9f5", selectionBackground: "#c9644233",
      ...ansi(["#2b2a27", "#b53b2e", "#4c7a4e", "#a66a22", "#3d6fb4", "#8a4f9e", "#2f7c78", "#73706a", "#a19d93", "#c9644a", "#5e8f60", "#b8762e", "#5683c4", "#9c62b0", "#3b8f8a", "#d6d2c4"]) },
  },
  {
    id: "claude-gray", name: "Claude White Grey", dark: false, look: "claude",
    bg: "#ffffff", side: "#f4f4f5", raised: "#efeff1", fg: "#1f1f22", dim: "#6b6b73",
    accent: "#c96442", ok: "#3f7a52", err: "#b53b2e", warn: "#a66a22", blue: "#3d6fb4",
    term: { background: "#fafafa", foreground: "#1f1f22", cursor: "#c96442", cursorAccent: "#fafafa", selectionBackground: "#c9644226",
      ...ansi(["#1f1f22", "#b53b2e", "#3f7a52", "#a66a22", "#3d6fb4", "#8a4f9e", "#2f7c78", "#6b6b73", "#9e9ea6", "#c9644a", "#4f8f62", "#b8762e", "#5683c4", "#9c62b0", "#3b8f8a", "#d4d4d8"]) },
  },
  {
    id: "claude-dark", name: "Claude Dark", dark: true, look: "claude",
    // As Claude's desktop app draws it: a near-black panel, a warm darker grey beside it.
    bg: "#191919", side: "#252220", raised: "#2b2b2a", fg: "#ece9e4", dim: "#9e9a94",
    accent: "#d97757", ok: "#8db78f", err: "#e0705f", warn: "#e0a55c", blue: "#8aaee0",
    term: { background: "#1f1e1d", foreground: "#edeae3", cursor: "#d97757", cursorAccent: "#1f1e1d", selectionBackground: "#d9775740",
      ...ansi(["#30302e", "#e0705f", "#8db78f", "#e0a55c", "#8aaee0", "#c49ad6", "#7cc2bd", "#d6d2c8", "#7a766f", "#f08a78", "#a6cfa8", "#efbd7c", "#a6c4ee", "#d4b2e4", "#9ad6d1", "#ffffff"]) },
  },
];

/** Themes that come as a dark and a light one: following the system, one or the other. */
export const FAMILIES = [
  { id: "default", name: "Default", dark: "default-dark", light: "default-light", sub: "Dark / Light" },
  { id: "claude", name: "Claude", dark: "claude-dark", light: "claude-light", sub: "Dark / Light" },
  { id: "tokyo-night", name: "Tokyo Night", dark: "tokyo-night", light: "tokyo-night-day", sub: "Night / Day" },
  { id: "catppuccin", name: "Catppuccin", dark: "catppuccin-mocha", light: "catppuccin-latte", sub: "Mocha / Latte" },
  { id: "github", name: "GitHub", dark: "github-dark", light: "github-light", sub: "Dark / Light" },
  { id: "vscode", name: "VS Code", dark: "vscode-dark", light: "vscode-light", sub: "Dark / Light" },
];

export const themeById = (id: string) => THEMES.find((t) => t.id === id);

// Relative luminance, for text on the accent: white on a dark one, the panel's color on a light one.
function lum(hex: string) {
  const n = parseInt(hex.slice(1, 7), 16);
  const c = [(n >> 16) & 255, (n >> 8) & 255, n & 255].map((v) => {
    const s = v / 255;
    return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
}

/** styles.css's tokens for a theme other than Recursion's own two (whose values are in
 *  styles.css as they are): mixes of its few colors. */
export function tokens(t: ThemeDef): Record<string, string> {
  const mix = (a: string, p: number, b = t.bg) => `color-mix(in srgb, ${a} ${p}%, ${b})`;
  const veil = (p: number) => `color-mix(in srgb, ${t.fg} ${p}%, transparent)`;
  const x = t.term;
  return {
    "--bg": t.bg,
    "--side": t.side,
    "--sidebar": t.side,
    "--bubble": t.side,
    "--raised": t.raised,
    "--sunken": t.dark ? mix("#000", 18) : mix("#fff", 55),
    "--deep": t.dark ? mix("#000", 32) : mix("#000", 6),
    "--menu": t.dark ? mix(t.fg, 5) : mix("#fff", 70),
    "--hover": veil(t.dark ? 7 : 5),
    "--sel": veil(t.dark ? 13 : 8),
    "--float": t.dark ? mix(t.fg, 14) : mix("#fff", 80),
    "--float-hover": t.dark ? mix(t.fg, 20) : mix(t.fg, 6, mix("#fff", 80)),
    "--line": veil(t.dark ? 11 : 9),
    "--line-mid": veil(t.dark ? 14 : 12),
    "--line-strong": veil(t.dark ? 20 : 16),
    "--line-bright": veil(t.dark ? 30 : 26),
    "--control": mix(t.fg, t.dark ? 26 : 18),
    "--fg": t.fg,
    "--fg-2": mix(t.fg, 85),
    "--dim": t.dim,
    "--dim-2": mix(t.dim, 80),
    "--faint": mix(t.fg, t.dark ? 35 : 38),
    "--on-accent": lum(t.accent) > 0.4 ? t.bg : "#ffffff",
    "--or": t.accent,
    "--or-soft": mix(t.accent, 80, t.fg),
    "--warn": t.warn,
    "--warn-soft": t.warn,
    "--ok": t.ok,
    "--ok-soft": t.ok,
    "--err": t.err,
    "--err-soft": t.err,
    "--blue": t.blue,
    "--doc": t.blue,
    "--tl": x.cyan ?? t.blue,
    "--bl": t.blue,
    "--pk": x.magenta ?? t.err,
    "--syn-kw": x.magenta ?? t.accent,
    "--syn-str": x.green ?? t.ok,
    "--syn-num": x.yellow ?? t.warn,
    "--syn-comment": t.dim,
    "--syn-title": x.blue ?? t.blue,
    "--syn-class": x.yellow ?? t.warn,
    "--syn-attr": x.cyan ?? t.blue,
    "--syn-tag": x.red ?? t.err,
    "--syn-meta": x.blue ?? t.blue,
    "--syn-del": x.red ?? t.err,
    "--shade": t.dark ? "1" : ".3",
  };
}
export const TOKEN_NAMES = Object.keys(tokens(THEMES[0]));
