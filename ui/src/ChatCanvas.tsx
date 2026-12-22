import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { Presentation } from "lucide-react";
import { canvasRequest, pasteImage, toast } from "./client";
import { useTheme } from "./theme";
import { t, useLang } from "./i18n";
import editor from "./canvasEditor.html?raw";
import "./chatCanvas.css";

// A single queue per panel survives composer remounts. Only the newest pending edit
// needs rasterizing. Wait for a committed revision before letting an agent read.
type Scene = { items: unknown[]; svg: string };
type Session = {
  rev: number;
  latest?: Scene;
  pending?: Promise<void>;
  error?: string;
};
const sessions = new Map<string, Session>();
// Panels whose board changed since it was last sent: the composer's send button sends it then.
const unsent = new Set<string>();
const opened = new Set<string>();

async function raster(svg: string) {
  const image = new Image();
  image.src = "data:image/svg+xml;charset=utf-8," + encodeURIComponent(svg);
  await image.decode();
  const c = document.createElement("canvas");
  c.width = image.naturalWidth;
  c.height = image.naturalHeight;
  if (!c.width || !c.height || c.width > 2001 || c.height > 2001)
    throw Error("Invalid board size");
  c.getContext("2d")!.drawImage(image, 0, 0);
  return c.toDataURL("image/png");
}

function save(panel: string, s: Session, scene: Scene) {
  s.latest = scene;
  if (!s.pending)
    s.pending = (async () => {
      while (s.latest) {
        const current = s.latest;
        const png = current.svg
          ? (await raster(current.svg)).split(",")[1]
          : "";
        if (s.latest !== current) continue;
        const result = await canvasRequest(panel, {
          rev: s.rev,
          items: current.items,
          png,
        });
        s.rev = result.rev;
        s.error = undefined;
        if (s.latest === current) s.latest = undefined;
      }
    })()
      .catch((e) => {
        s.error = String(e);
        toast(s.error);
      })
      .finally(() => {
        s.pending = undefined;
        if (!s.latest && sessions.get(panel) === s) sessions.delete(panel);
      });
  sessions.set(panel, s);
  return s.pending;
}

type State = { count: number; busy: boolean; error?: string };
const initial = { count: 0, busy: true };
export function useChatCanvas(
  panel: string,
  attach: (path: string) => void,
) {
  const storageKey = "chat-canvas-open:" + panel;
  const [open, setVisible] = useState(
    () => sessionStorage.getItem(storageKey) === "1",
  );
  const setOpen = (value: boolean) => {
    if (value) sessionStorage.setItem(storageKey, "1");
    else sessionStorage.removeItem(storageKey);
    setVisible(value);
  };
  const [changed, setChanged] = useState(() => unsent.has(panel));
  const markUnsent = (value: boolean) => {
    if (value) unsent.add(panel);
    else unsent.delete(panel);
    setChanged(value);
  };
  const [full, setFull] = useState(false);
  const [state, setState] = useState<State>(initial);
  const frame = useRef<HTMLIFrameElement>(null);
  const dark = useTheme().shown.dark;
  const latest = useRef(attach);
  latest.current = attach;
  const close = () => {
    setOpen(false);
    setFull(false);
    setState(initial);
  };
  // Sent along with the next message when the board is open, drawn on, and changed since.
  const pending = open && state.count > 0 && !state.error && changed;
  const lang = useLang();
  const strings = useMemo(
    () => ({
      title: t("canvas.title"),
      ...Object.fromEntries(
        [
          "demo",
          "clear",
          "data",
          "png",
          "full",
          "group",
          "ungroup",
          "del",
          "undo",
          "redo",
          "fold",
          "minus",
          "fit",
          "plus",
          "cancel",
          "select",
          "selectHint",
          "rectangle",
          "rectangleHint",
          "connect",
          "connectHint",
          "line",
          "lineHint",
          "pen",
          "penHint",
          "pan",
          "panHint",
          "selected",
          "object",
          "objects",
          "curved",
          "straight",
          "nextCurved",
          "nextStraight",
          "expand",
          "style",
          "drag",
          "drop",
          "boxLabel",
          "lineLabel",
          "saveHint",
          "removeHint",
          "apply",
          "grouped",
          "ungrouped",
          "cleared",
          "user",
          "askDemo",
          "buildDemo",
          "reviewDemo",
          "json",
          "load",
          "invalid",
          "restore",
          "duplicate",
          "bounds",
        ].map((key) => [key, t("canvas.editor." + key)]),
      ),
    }),
    [lang],
  );
  const view = {
    lang,
    strings,
    type: "view",
    light: !dark,
    full,
    status: state.error
      ? t("canvas.dirty")
      : state.busy
        ? t("canvas.saving")
        : t("canvas.saved"),
    error: !!state.error,
  };
  const currentView = useRef(view);
  currentView.current = view;
  useEffect(() => {
    frame.current?.contentWindow?.postMessage(currentView.current, "*");
  }, [dark, full, state, lang]);
  useLayoutEffect(() => {
    if (!open) return;
    let alive = true;
    const session: Session = sessions.get(panel) ?? { rev: 0 };
    let loaded = false;
    let job: { ticket: string; rev: number } | undefined;
    const rejectDraw = (ticket: string, error: string) =>
      void canvasRequest(panel, undefined, ticket, error).catch(() => {});
    const startDraw = (event: Event) => {
      const d = (event as CustomEvent).detail;
      if (d.panel !== panel || !frame.current?.offsetWidth) return;
      if (
        !loaded ||
        session.pending ||
        session.error ||
        session.rev !== d.rev ||
        job
      ) {
        rejectDraw(
          d.ticket,
          "Board busy or outdated. Reopen the board and try again.",
        );
        return;
      }
      job = { ticket: d.ticket, rev: d.rev };
      frame.current.contentWindow?.postMessage(
        { type: "draw", ticket: d.ticket, items: d.items },
        "*",
      );
    };
    window.addEventListener("recursion-canvas-draw", startDraw);
    const onMessage = async (e: MessageEvent) => {
      if (
        !frame.current ||
        e.source !== frame.current.contentWindow ||
        !e.data?.canvas
      )
        return;
      const { canvas, items, svg } = e.data;
      try {
        if (canvas === "candidate" && job && job.ticket === e.data.ticket) {
          const { ticket, rev } = job;
          let sent = false;
          try {
            if (e.data.error || session.pending || session.rev !== rev)
              throw Error(e.data.error || "Board changed");
            setState((old) => ({ ...old, busy: true }));
            const png = (await raster(svg)).split(",")[1];
            if (!alive) return;
            sent = true;
            const data = await canvasRequest(
              panel,
              { rev, items, png },
              ticket,
            );
            if (!alive) return;
            session.rev = data.rev;
            frame.current.contentWindow?.postMessage(
              { type: "commit", ticket, items },
              "*",
            );
            setState({ count: items.length, busy: false });
          } catch (err) {
            if (!sent) rejectDraw(ticket, String(err));
            if (alive) {
              frame.current.contentWindow?.postMessage(
                { type: "cancel", ticket },
                "*",
              );
              setState((old) => ({ ...old, busy: !!session.pending }));
              toast(String(err));
            }
          } finally {
            job = undefined;
          }
        } else if (canvas === "ready") {
          await session.pending;
          const data = session.latest ?? (await canvasRequest(panel));
          if (!alive) return;
          if ("rev" in data) session.rev = data.rev;
          loaded = true;
          // A board already drawn on goes with the first message after it is opened.
          if (!opened.has(panel)) {
            opened.add(panel);
            if (data.items?.length) markUnsent(true);
          }
          frame.current?.contentWindow?.postMessage(
            { ...currentView.current, type: "load", items: data.items },
            "*",
          );
          setState({
            count: data.items?.length ?? 0,
            busy: false,
            error: session.error,
          });
        } else if (loaded && canvas === "expand") setFull((v) => !v);
        else if (loaded && canvas === "save") {
          markUnsent(true);
          setState({ count: items.length, busy: true });
          await save(panel, session, { items, svg });
          if (alive)
            setState((old) => ({
              ...old,
              busy: !!session.pending,
              error: session.error,
            }));
        } else if (loaded && canvas === "png") {
          setState((old) => ({ ...old, busy: true }));
          const data = await raster(svg);
          const bytes = Uint8Array.from(atob(data.split(",")[1]), (c) =>
            c.charCodeAt(0),
          );
          const path = await pasteImage(
            panel,
            new Blob([bytes], { type: "image/png" }),
          );
          if (!path) throw Error("PNG export failed");
          if (alive) {
            latest.current(path);
            setState((old) => ({ ...old, busy: !!session.pending }));
          }
        } else if (canvas === "invalid") throw Error(t("canvas.error"));
      } catch (e) {
        if (alive) {
          setState((old) => ({ ...old, busy: false, error: String(e) }));
          toast(String(e));
        }
      }
    };
    window.addEventListener("message", onMessage);
    return () => {
      alive = false;
      window.removeEventListener("recursion-canvas-draw", startDraw);
      if (job) rejectDraw(job.ticket, "Board closed");
      window.removeEventListener("message", onMessage);
    };
  }, [panel, open]);
  return {
    openBoard: () => setOpen(true),
    pending,
    // What a message says to have its agents read the board; the board counts as sent.
    ask: () => {
      markUnsent(false);
      return t("canvas.ask");
    },

    toggle: (
      <button
        className={`cmp-tool${open ? " on" : ""}`}
        data-canvas-toggle
        aria-pressed={open}
        aria-label={t("canvas.title")}
        title={t("canvas.title")}
        onMouseDown={(e) => e.preventDefault()}
        onClick={() => (open ? close() : setOpen(true))}
      >
        <Presentation size={17} />
      </button>
    ),
    board: open && (
      <div className={`chat-canvas${full ? " expanded" : ""}`}>
        <iframe
          ref={frame}
          srcDoc={editor}
          sandbox="allow-scripts"
          title={t("canvas.title")}
        />
      </div>
    ),
  };
}
