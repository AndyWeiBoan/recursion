import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { GripHorizontal, Presentation, X } from "lucide-react";
import { send, canvasRequest, pasteImage, toast } from "./client";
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
      let retried = false;
      while (s.latest) {
        const current = s.latest;
        const png = current.svg
          ? (await raster(current.svg)).split(",")[1]
          : "";
        if (s.latest !== current) continue;
        let result;
        try {
          result = await canvasRequest(panel, {
            rev: s.rev,
            items: current.items,
            png,
          });
        } catch (e) {
          // Changed elsewhere (another window, a board reset under it): this drawing is the one
          // on screen, so it goes over that once, said, rather than every save failing from then on.
          if (retried || !String(e).includes("changed elsewhere")) throw e;
          retried = true;
          s.rev = (await canvasRequest(panel)).rev;
          toast(t("canvas.overwrote"));
          continue;
        }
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

// Where the floating board sits and how big it is, per chat, kept between runs.
type Rect = { x: number; y: number; w: number; h: number };
const MIN_W = 360,
  MIN_H = 240;
function fitRect(r: Rect): Rect {
  const w = Math.max(MIN_W, Math.min(r.w, innerWidth - 16)),
    h = Math.max(MIN_H, Math.min(r.h, innerHeight - 16));
  return {
    w,
    h,
    x: Math.max(8, Math.min(r.x, innerWidth - w - 8)),
    y: Math.max(8, Math.min(r.y, innerHeight - h - 8)),
  };
}
function loadRect(panel: string): Rect {
  try {
    const r = JSON.parse(localStorage.getItem("chat-canvas-rect:" + panel) ?? "");
    if ([r.x, r.y, r.w, r.h].every(Number.isFinite)) return fitRect(r);
  } catch {}
  const w = Math.min(760, innerWidth - 48),
    h = Math.min(480, innerHeight - 220);
  return fitRect({ x: innerWidth - w - 32, y: innerHeight - h - 180, w, h });
}

type State = { count: number; busy: boolean; error?: string };
const initial = { count: 0, busy: true };
export function useChatCanvas(
  panel: string,
  attach: (path: string) => void,
  agents: string[],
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
  const [target, setTarget] = useState("");
  const [sent, setSent] = useState(false);
  useEffect(() => {
    if (!sent) return;
    const timer = setTimeout(() => setSent(false), 1600);
    return () => clearTimeout(timer);
  }, [sent]);
  const [full, setFull] = useState(false);
  const [rect, setRect] = useState(() => loadRect(panel));
  const [moving, setMoving] = useState(false);
  const card = useRef<HTMLDivElement>(null);
  useEffect(() => {
    try {
      localStorage.setItem("chat-canvas-rect:" + panel, JSON.stringify(rect));
    } catch {}
  }, [panel, rect]);
  useEffect(() => {
    const keep = () => setRect((r) => fitRect(r));
    window.addEventListener("resize", keep);
    return () => window.removeEventListener("resize", keep);
  }, []);
  // Dragged by its handle; resized from its corner (the iframe would swallow the pointer, so it
  // is let through while either goes on).
  const drag = (e: React.PointerEvent, how: "move" | "size") => {
    if (e.button !== 0 || full) return;
    e.preventDefault();
    const start = { px: e.clientX, py: e.clientY, ...rect };
    setMoving(true);
    const onMove = (m: PointerEvent) => {
      const dx = m.clientX - start.px,
        dy = m.clientY - start.py;
      setRect(
        fitRect(
          how === "move"
            ? { ...start, x: start.x + dx, y: start.y + dy }
            : { ...start, w: start.w + dx, h: start.h + dy },
        ),
      );
    };
    const onUp = () => {
      setMoving(false);
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
    };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
  };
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
  const canSend =
    open &&
    state.count > 0 &&
    !state.busy &&
    !state.error &&
    !sent &&
    (target ? agents.includes(target) : agents.length > 0);
  const boardSend = useRef<(() => void) | null>(null);
  boardSend.current = canSend
    ? () => {
        boardSend.current = null;
        send({
          t: "ws_send",
          panel,
          text: (target ? "@" + target + " " : "") + t("canvas.ask"),
        });
        setSent(true);
      }
    : null;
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
    agents,
    target,
    everyone: t("welcome.everyone", { n: agents.length }),
    toLabel: t("canvas.to"),
    canSend,
    sent,
    // Said on the send button, also when it can't send: why not.
    sendLabel: canSend || sent
      ? (sent ? t("canvas.sent") : t("canvas.send")) +
        " · " +
        (target ? "@" + target : t("welcome.everyone", { n: agents.length }))
      : state.error
        ? t("canvas.notSaved")
        : state.busy
          ? t("canvas.waitSave")
          : !state.count
            ? t("canvas.empty")
            : t("canvas.noAgent"),
    retryLabel: t("canvas.retry"),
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
  }, [dark, full, state, lang, canSend, sent, target, agents.join(" ")]);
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
        else if (canvas === "target") setTarget(String(e.data.target ?? ""));
        else if (loaded && canvas === "retry") {
          if (!session.latest || session.pending) return;
          session.error = undefined;
          setState((old) => ({ ...old, busy: true, error: undefined }));
          await save(panel, session, session.latest);
          if (alive)
            setState((old) => ({
              ...old,
              busy: !!session.pending,
              error: session.error,
            }));
        }
        else if (loaded && canvas === "send") {
          if (!session.pending && !session.error && !job) boardSend.current?.();
        } else if (loaded && canvas === "save") {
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
    board:
      open &&
      createPortal(
        <div
          ref={card}
          className={`chat-canvas${full ? " expanded" : ""}${moving ? " moving" : ""}`}
          style={full ? undefined : { left: rect.x, top: rect.y, width: rect.w, height: rect.h }}
        >
          <div className="canvas-handle" onPointerDown={(e) => drag(e, "move")} onDoubleClick={() => setFull((v) => !v)}>
            <GripHorizontal size={14} />
            <button
              className="canvas-close"
              aria-label={t("canvas.close")}
              title={t("canvas.close")}
              onPointerDown={(e) => e.stopPropagation()}
              onClick={close}
            >
              <X size={14} />
            </button>
          </div>
          <iframe
            ref={frame}
            srcDoc={editor}
            sandbox="allow-scripts"
            title={t("canvas.title")}
          />
          {!full && <div className="canvas-size" onPointerDown={(e) => drag(e, "size")} />}
        </div>,
        document.body,
      ),
  };
}
