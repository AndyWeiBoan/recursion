// xterm.js instances live outside React so switching windows never loses a terminal.
import { Terminal } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import "@xterm/xterm/css/xterm.css";
import { isMac, onReconnect, onTerm, send } from "./client";
import { copyText, pasteText } from "./clipboard";
import { onTheme, terminalColors } from "./theme";
import { currentFonts, onFonts, termFamily } from "./appearance";

interface Entry {
  term: Terminal;
  fit: FitAddon;
  el: HTMLDivElement;
  attached: boolean;
  exited: boolean;
  /** Stops listening for its output. Left listening, a closed terminal was held on to, its whole
   *  scrollback with it: some 20 MB each, for good. */
  off: () => void;
  onExitChange?: (exited: boolean) => void;
}

const entries = new Map<string, Entry>();

// The theme's terminal colors (themes.ts), or the dark theme's when terminals are dark always.
const colors = () => terminalColors();
onTheme(() =>
  entries.forEach((e) => {
    e.term.options.theme = colors();
    e.el.style.background = colors().background ?? "";
  }),
);
// A font or size chosen in Settings › General: each terminal takes it and fits its new cells.
onFonts(() =>
  entries.forEach((e, id) => {
    e.term.options.fontFamily = termFamily();
    e.term.options.fontSize = currentFonts().term;
    if (e.el.isConnected) fitTerminal(id);
  }),
);

// A font that finished loading after a terminal measured its cells (with a fallback's wider
// letters) left the text spaced out, a gap after each letter: measure again, with the new
// font. A changed family is what makes xterm measure; the same family with a space appended is one.
const remeasure = () =>
  entries.forEach((e, id) => {
    const fam = termFamily();
    e.term.options.fontFamily = e.term.options.fontFamily === fam ? `${fam} ` : fam;
    if (e.el.isConnected) fitTerminal(id);
  });
document.fonts?.addEventListener?.("loadingdone", remeasure);
void document.fonts?.ready.then(remeasure);

function attach(id: string, e: Entry) {
  e.attached = true;
  send({ t: "term_attach", panel: id, cols: e.term.cols, rows: e.term.rows });
}

onReconnect(() => {
  entries.forEach((e, id) => e.attached && attach(id, e));
});

export function getTerminal(id: string): Entry {
  let e = entries.get(id);
  if (e) return e;
  const el = document.createElement("div");
  el.className = "xterm-host";
  const term = new Terminal({
    fontFamily: termFamily(),
    fontSize: currentFonts().term,
    lineHeight: 1.15,
    cursorBlink: true,
    allowProposedApi: true,
    scrollback: 10000,
    macOptionIsMeta: true,
    theme: colors(),
  });
  const fit = new FitAddon();
  term.loadAddon(fit);
  term.open(el);
  // The box around the cells too, so a terminal darker than the panel has no light rim.
  el.style.background = colors().background ?? "";
  const entry: Entry = { term, fit, el, attached: false, exited: false, off: () => {} };
  e = entry;
  // Ctrl+Shift+C / Ctrl+Shift+V copy and paste, as in other Linux terminals (Ctrl+C stays ^C).
  // On macOS ⌘C / ⌘V already work through the Edit menu.
  term.attachCustomKeyEventHandler((ev) => {
    if (isMac || !ev.ctrlKey || !ev.shiftKey || ev.altKey || ev.metaKey) return true;
    const k = ev.key.toLowerCase();
    if (k !== "c" && k !== "v") return true;
    ev.preventDefault();
    if (ev.type !== "keydown") return false;
    if (k === "c") {
      if (term.hasSelection()) void copyText(term.getSelection());
    } else {
      void pasteText().then((t) => t && term.paste(t));
    }
    return false;
  });
  term.onData((data) => send({ t: "term_input", panel: id, data }));
  term.onResize(({ cols, rows }) => entry.attached && send({ t: "term_resize", panel: id, cols, rows }));
  entry.off = onTerm(id, {
    onReplay(data) {
      term.reset();
      if (data.length) term.write(data);
      setExited(entry, false);
    },
    onOutput(data) {
      term.write(data);
    },
    onExit() {
      setExited(entry, true);
    },
  });
  entries.set(id, entry);
  return entry;
}

function setExited(e: Entry, v: boolean) {
  e.exited = v;
  e.onExitChange?.(v);
}

/** Mount into a host element, fit, and attach to the daemon on first show. */
export function mountTerminal(id: string, host: HTMLElement) {
  const e = getTerminal(id);
  host.appendChild(e.el);
  requestAnimationFrame(() => {
    try {
      e.fit.fit();
    } catch {}
    if (!e.attached) attach(id, e);
  });
  return e;
}

const fitTimers = new Map<string, number>();

/** Fit once the host settles, so dragging a split doesn't make the terminal redraw every frame. */
export function fitTerminal(id: string) {
  clearTimeout(fitTimers.get(id));
  fitTimers.set(
    id,
    window.setTimeout(() => {
      fitTimers.delete(id);
      const e = entries.get(id);
      if (!e || !e.el.isConnected) return;
      try {
        e.fit.fit();
      } catch {}
    }, 100),
  );
}

/** Dropped files: their paths pasted in, quoted for the shell where needed, like other terminals
 * do. Pasted, not typed: nvim in normal mode would run typed text as commands. */
export function typePaths(id: string, paths: string[]) {
  const e = entries.get(id);
  if (!e) return;
  const quote = (p: string) => (/^[\w@%+=:,./~-]+$/.test(p) ? p : `'${p.replace(/'/g, `'\\''`)}'`);
  e.term.paste(paths.map(quote).join(" ") + " ");
  e.term.focus();
}

export function focusTerminal(id: string) {
  entries.get(id)?.term.focus();
}

export function restartTerminal(id: string) {
  const e = entries.get(id);
  if (e) send({ t: "term_restart", panel: id, cols: e.term.cols, rows: e.term.rows });
}

/** Drop one terminal (a closed setup terminal). */
export function disposeTerminal(id: string) {
  const e = entries.get(id);
  if (!e) return;
  e.off();
  e.term.dispose();
  e.el.remove();
  entries.delete(id);
  clearTimeout(fitTimers.get(id));
  fitTimers.delete(id);
}

/** Drop terminals whose panels no longer exist. Setup terminals belong to no panel. */
export function pruneTerminals(alive: Set<string>) {
  for (const id of [...entries.keys()]) if (!alive.has(id) && !id.startsWith("setup-")) disposeTerminal(id);
}
