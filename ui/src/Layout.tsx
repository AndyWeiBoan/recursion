import { RenderBoundary } from "./RenderBoundary";
import { TasksPage } from "./TasksPage";
import { SettingsWindow } from "./SettingsWindow";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { openThreads } from "./threadsUI";
import { FileBody } from "./Files";
import { DiagramView } from "./Diagram";
import { t } from "./i18n";
import { copyText, saveDownload } from "./clipboard";
import { send, useSnapshot } from "./client";
import { requestKind } from "./picker";
import { ChatHead, ChatHeadButtons, WorkspaceView } from "./WorkspaceView";
import { zoomLevel } from "./zoom";
import { browserGo, hideBrowser, moveBrowser, nativeBrowser, normalizeUrl, onBrowserEvent, showBrowser, useBrowserZoom, viewerPath, zoomBrowser } from "./browsers";
import { useDocHtml } from "./client";
import { focusTerminal, fitTerminal, mountTerminal, restartTerminal, typePaths } from "./terminals";
import { takeDrops, useDropOver } from "./drop";
import { useZoomed } from "./threadsUI";
import { movable, PanelDragLayer, startPanelDrag, useDraggedPanel } from "./panelDrag";
import { leaves, type Doc, type Node, type Panel, type TermInfo, type Window } from "./types";
import { Icon } from "./icons";
import { WelcomeView } from "./HomePages";
import { KnowledgeView } from "./Knowledge";
import { DashboardView } from "./Dashboard";
import { describe, InlineEdit, PanelContextMenu, panelNumbers } from "./SessionTree";
import { closeChecked } from "./closing";
import { DocPickMenu } from "./Preview";
import { SubTabs } from "./SubTabs";
import { windowGroups } from "./windowGroups";

interface Ctx {
  window: Window;
  panels: Record<string, Panel>;
  terms: Record<string, TermInfo>;
  cwd: string;
  session: string;
  docs: Doc[];
}

export function LayoutView({ ctx }: { ctx: Ctx }) {
  // While a chat's thread drawer is open, that chat fills the window; the other panels are only
  // hidden (terminals keep running) and come back exactly as they were when the drawer closes.
  const zoomed = useZoomed();
  const zoom = zoomed && leaves(ctx.window.root).includes(zoomed) ? ctx.panels[zoomed] : undefined;
  return (
    <div className="layout">
      {zoom ? <PanelView panel={zoom} ctx={ctx} /> : <NodeView node={ctx.window.root} ctx={ctx} />}
      <PanelDragLayer root={ctx.window.root} />
    </div>
  );
}

function NodeView({ node, ctx }: { node: Node; ctx: Ctx }) {
  if (node.type === "leaf") {
    const p = ctx.panels[node.panel];
    return p ? <PanelView panel={p} ctx={ctx} /> : null;
  }
  return <SplitView node={node} ctx={ctx} />;
}

/** A see-through cover over the whole window for the length of a drag, so documents (iframes) and
 *  terminals underneath can't take the pointer. Their own styles stay untouched: WebKitGTK stops
 *  touchpad scrolling in an iframe whose pointer-events were switched off and back on. */
export function shield(cursor: string) {
  const d = document.createElement("div");
  d.className = "drag-shield";
  d.style.cursor = cursor;
  document.body.appendChild(d);
  return () => d.remove();
}

/** From a press until a while after its release, no text on the page gets selected: in WebKit (the
 *  Mac app) a press on the sidebar starts a selection that the drag carries into the chat, and the
 *  mouseup after the pointerup applies it, so the press's mousedown is cancelled and the page stays
 *  unselectable until that mouseup has gone by. `clear` also drops whatever got selected anyway. */
export function holdSelection() {
  const stop = (ev: Event) => ev.preventDefault();
  window.addEventListener("mousedown", stop, true);
  window.addEventListener("selectstart", stop, true);
  document.body.classList.add("no-select");
  return (clear: boolean) => {
    window.removeEventListener("mousedown", stop, true);
    window.removeEventListener("selectstart", stop, true);
    setTimeout(() => {
      document.body.classList.remove("no-select");
      if (clear) window.getSelection()?.removeAllRanges();
    }, 0);
  };
}

/**
 * A size the user drags by one edge of the element: `right` / `left` drag a width (the
 * sidebar grows to the right, a drawer to the left), `top` a height that grows upwards (the
 * chat box). Double-click the handle to reset; remembered across launches.
 */
export function useDragWidth({ key, initial, min, max, edge, from }: { key: string; initial: number; min: number; max: number; edge: "left" | "right" | "top"; from?: () => number }) {
  const clamp = (w: number) => Math.round(Math.min(max, Math.max(min, w)));
  const [width, setWidth] = useState(() => {
    try {
      return clamp(Number(localStorage.getItem(key)) || initial);
    } catch {
      return initial;
    }
  });
  const [dragging, setDragging] = useState(false);
  const save = (w: number) => {
    try {
      localStorage.setItem(key, String(w));
    } catch {}
  };
  const onPointerDown = (e: React.PointerEvent<HTMLElement>) => {
    e.preventDefault();
    const el = e.currentTarget;
    el.setPointerCapture(e.pointerId);
    const sign = edge === "right" ? 1 : -1;
    const vertical = edge === "top";
    const start = vertical ? e.clientY : e.clientX;
    // Start from what is on screen (a box that grew with its text), not the remembered size.
    const base = from ? clamp(from()) : width;
    let last = base;
    setWidth(base);
    setDragging(true);
    const unshield = shield(vertical ? "row-resize" : "col-resize");
    const move = (ev: PointerEvent) => {
      last = clamp(base + sign * ((vertical ? ev.clientY : ev.clientX) - start));
      setWidth(last);
    };
    let done = false;
    const up = () => {
      if (done) return;
      done = true;
      el.removeEventListener("pointermove", move);
      for (const t of ["pointerup", "pointercancel", "lostpointercapture"]) el.removeEventListener(t, up);
      window.removeEventListener("blur", up);
      setDragging(false);
      unshield();
      save(last);
    };
    el.addEventListener("pointermove", move);
    for (const t of ["pointerup", "pointercancel", "lostpointercapture"]) el.addEventListener(t, up);
    window.addEventListener("blur", up);
  };
  const reset = () => (setWidth(initial), save(initial));
  return { width, dragging, onPointerDown, reset };
}

function SplitView({ node, ctx }: { node: Extract<Node, { type: "split" }>; ctx: Ctx }) {
  const ref = useRef<HTMLDivElement>(null);
  const [local, setLocal] = useState<number[] | null>(null);
  const sizes = local ?? node.sizes;
  useEffect(() => setLocal(null), [node.sizes.join(",")]);

  const startDrag = (i: number) => (ev: React.PointerEvent) => {
    ev.preventDefault();
    const box = ref.current!.getBoundingClientRect();
    const total = node.dir === "row" ? box.width : box.height;
    const start = node.dir === "row" ? ev.clientX : ev.clientY;
    const base = [...sizes];
    let latest = base;
    const move = (e: PointerEvent) => {
      const delta = ((node.dir === "row" ? e.clientX : e.clientY) - start) / total;
      const min = 0.06;
      const pair = base[i] + base[i + 1];
      const a = Math.min(Math.max(base[i] + delta, min), pair - min);
      latest = base.map((s, k) => (k === i ? a : k === i + 1 ? pair - a : s));
      setLocal(latest);
    };
    // The divider keeps the pointer until it is let go, wherever that happens; any way the drag can
    // end must end it, or the panels stay unclickable (they ignore the mouse while dragging).
    const el = ev.currentTarget as HTMLElement;
    el.setPointerCapture(ev.pointerId);
    let done = false;
    const up = () => {
      if (done) return;
      done = true;
      el.removeEventListener("pointermove", move);
      for (const t of ["pointerup", "pointercancel", "lostpointercapture"]) el.removeEventListener(t, up);
      window.removeEventListener("blur", up);
      document.body.classList.remove("dragging", "dragging-row", "dragging-col");
      unshield();
      send({ t: "layout_resize", window: ctx.window.id, split: node.id, sizes: latest });
    };
    document.body.classList.add("dragging", node.dir === "row" ? "dragging-row" : "dragging-col");
    const unshield = shield(node.dir === "row" ? "col-resize" : "row-resize");
    el.addEventListener("pointermove", move);
    for (const t of ["pointerup", "pointercancel", "lostpointercapture"]) el.addEventListener(t, up);
    window.addEventListener("blur", up);
  };

  return (
    <div ref={ref} className={`split split-${node.dir}`}>
      {node.children.map((child, i) => (
        <div key={child.type === "leaf" ? child.panel : child.id} className="split-cell-wrap" style={{ flexGrow: sizes[i], flexBasis: 0 }}>
          <div className="split-cell">
            <NodeView node={child} ctx={ctx} />
          </div>
          {i < node.children.length - 1 && (
            <div className={`divider divider-${node.dir}`} onPointerDown={startDrag(i)} role="separator" aria-orientation={node.dir === "row" ? "vertical" : "horizontal"} />
          )}
        </div>
      ))}
    </div>
  );
}

/** The top-edge panel the window's tabs sit over: its chat's, else its first. */
function tabsHost(root: Node, panels: Record<string, Panel>): string {
  const all = leaves(root);
  return all.find((id) => panels[id]?.kind === "workspace" && atTop(root, id)) ?? all[0];
}

/** Whether a panel touches its window's top edge: under a column split only the first child does. */
function atTop(n: Node, id: string): boolean {
  if (n.type === "leaf") return n.panel === id;
  const kids = n.dir === "column" ? n.children.slice(0, 1) : n.children;
  return kids.some((c) => atTop(c, id));
}

function PanelView({ panel, ctx }: { panel: Panel; ctx: Ctx }) {
  const focused = ctx.window.focus === panel.id;
  const dropOver = useDropOver();
  const zoomed = !!useZoomed();
  const solo = leaves(ctx.window.root).length < 2;
  const lifted = useDraggedPanel() === panel.id;
  const info = ctx.terms[panel.id];
  // A right-click on the header: the panel's menu (as on its tab and its sidebar row).
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null);
  const [renaming, setRenaming] = useState(false);
  const focus = () => {
    if (!focused) send({ t: "panel_focus", panel: panel.id });
  };
  const docId = panel.kind === "browser" && panel.url?.startsWith("doc:") ? panel.url.slice(4) : null;
  // A chat's settings window (settings:<chat>).
  const settingsOf = panel.kind === "browser" && panel.url?.startsWith("settings:") ? panel.url.slice(9) : null;
  const doc = docId ? ctx.docs.find((d) => d.id === docId) : undefined;
  // A document, diagram or file shown here came from a chat: a way back to that chat's 產出.
  const { state } = useSnapshot();
  const session = state?.sessions.find((s) => s.id === ctx.session);
  const can = movable(zoomed, solo, session?.windows.length ?? 1);
  // Its icon and name, as in the sidebar and the tabs.
  const me = describe(panel, (session && state ? panelNumbers(session, state.panels).get(panel.id) : undefined) ?? 1, ctx.docs, ctx.terms);
  const file = panel.kind === "browser" ? viewerPath(panel.url) : null;
  const viewer = panel.kind === "browser" && (docId || file !== null || !!settingsOf);
  // A chat's sub-window, alone in its window: the tab before it names it, ← goes back to the chat,
  // its × closes it; the header keeps only the splits.
  const isSub = !!(session && state && solo && windowGroups(session.windows, state.panels).owner.has(ctx.window.id));
  const sourceChat = useMemo(() => {
    if (!viewer || !state) return null;
    if (doc?.chat && state.panels[doc.chat]) return doc.chat;
    const win = state.sessions.flatMap((s) => s.windows).find((w) => leaves(w.root).includes(panel.id));
    return win ? leaves(win.root).find((p) => state.panels[p]?.kind === "workspace") ?? null : null;
  }, [viewer, state, doc?.chat, panel.id]);
  const title =
    panel.kind === "terminal"
      ? info?.fg ?? "shell"
      : docId
        ? doc
          ? `${doc.title} · @${doc.author}`
          : t("doc.gone")
        : file !== null
          ? file
          : panel.kind === "browser"
          ? panel.url || t("browser.newTab")
          : panel.kind === "welcome" || panel.kind === "dashboard" || panel.kind === "knowledge" || panel.kind === "automation"
            ? me.label
            : "";

  const acts = (
    <>
    {panel.kind === "workspace" && (
      <span className="head-acts">
        <ChatHeadButtons panel={panel.id} />
      </span>
    )}
    <span className="tools">
      <button
        title={t("panel.splitRight") + "（⌘D）"}
        onClick={(e) => requestKind(t("panel.splitRight"), e.currentTarget.getBoundingClientRect(), (kind) => send({ t: "panel_split", panel: panel.id, dir: "row", kind }))}
      >
        <Icon name="splitRight" />
      </button>
      <button
        title={t("panel.splitDown") + "（⌘⇧D）"}
        onClick={(e) => requestKind(t("panel.splitDown"), e.currentTarget.getBoundingClientRect(), (kind) => send({ t: "panel_split", panel: panel.id, dir: "column", kind }))}
      >
        <Icon name="splitDown" />
      </button>
      {!isSub && <button title={t("common.close") + "（⌘W）"} onClick={() => closeChecked(`panel:${panel.id}`, [panel.id], () => send({ t: "panel_close", panel: panel.id }))}><Icon name="close" size={18} /></button>}
    </span>
    </>
  );
  // A panel along the window's top edge keeps no header: its buttons go up into the tab bar's row,
  // over its own column. The tabs (and a chat's sub-windows) sit over one column: the chat's, so they
  // go with it when panels swap sides; with no chat on top, the first column's.
  const top = atTop(ctx.window.root, panel.id);
  const first = tabsHost(ctx.window.root, ctx.panels) === panel.id;
  const [slot, setSlot] = useState<HTMLElement | null>(null);
  useLayoutEffect(() => setSlot(document.getElementById("tab-tools")), []);
  const toTabs = first ? slot : null;
  const ref = useRef<HTMLElement>(null);
  // Where the tabs go: over this panel's column. Measured after every render (panels swapped or
  // resized move it without changing its size) and on resizes.
  const placeTabs = () => {
    const el = ref.current;
    const main = el?.closest(".main");
    if (!first || !el || !(main instanceof HTMLElement)) return;
    // By layout offsets, not the on-screen box: a panel that was just swapped glides into place
    // under a transform, and its box would still say where it came from.
    let left = 0;
    for (let n: HTMLElement | null = el; n && n !== main; n = n.offsetParent as HTMLElement | null) left += n.offsetLeft;
    main.dataset.tabsHost = panel.id;
    main.style.setProperty("--tabs-cut", `${Math.max(0, main.clientWidth - left - el.offsetWidth)}px`);
    main.style.setProperty("--tabs-start", `${Math.max(0, left)}px`);
  };
  useLayoutEffect(placeTabs);
  useLayoutEffect(() => {
    const el = ref.current;
    const main = el?.closest(".main");
    if (!first || !el || !(main instanceof HTMLElement)) return;
    const ro = new ResizeObserver(placeTabs);
    ro.observe(el);
    ro.observe(main);
    return () => {
      ro.disconnect();
      // Only the panel that set them clears them: when the tabs move to another panel (panels swapped),
      // that one may already have set its own.
      if (main.dataset.tabsHost !== panel.id) return;
      delete main.dataset.tabsHost;
      main.style.removeProperty("--tabs-cut");
      main.style.removeProperty("--tabs-start");
    };
  }, [first, panel.id]);
  return (
    <section ref={ref} className={`panel${focused ? " focused" : ""}${top ? " tools-up" : ""}${can ? " movable" : ""}${lifted ? " lifted" : ""}`} data-panel={panel.id} data-bare={(top && ["workspace", "terminal", "welcome", "dashboard", "knowledge", "automation"].includes(panel.kind)) || (top && !!settingsOf) || undefined} onMouseDown={focus}>
      <header
        className="panel-head"
        onContextMenu={(e) => (e.preventDefault(), setMenu({ x: e.clientX, y: e.clientY }))}
        onPointerDown={(e) =>
          startPanelDrag(e, panel.id, solo, can)
        }
      >
        {/* The chat's sub-windows, in the header of the panel the tabs sit over. */}
        {session && state && first && <SubTabs session={session} state={state} terms={ctx.terms} />}
        {/* The tab names a window's only panel already; split, each says which it is. */}
        {!solo && (
          <span className={`kind tab-part ic-${me.cls}`} onDoubleClick={() => setRenaming(true)} title={t("common.doubleClickRename")}>
            <Icon name={me.icon} size={14} />
            {renaming ? <InlineEdit value={me.label} onSave={(name) => send({ t: "panel_rename", panel: panel.id, name })} onDone={() => setRenaming(false)} /> : me.label}
          </span>
        )}
        {panel.kind === "workspace" ? <ChatHead panel={panel.id} /> : <span className="title">{isSub ? "" : title}</span>}
        {sourceChat && !isSub && (
          <button
            className="chat-outputs"
            onClick={() => {
              send({ t: "panel_focus", panel: sourceChat });
              openThreads(sourceChat, { view: { kind: "list" }, msg: null });
            }}
            title={t("outputs.backHint")}
          >
            <Icon name="outputs" size={14} /> {t("outputs.title")}
          </button>
        )}
        {/* ＋ and 素材, then the splits and ×: in the tab bar while the panel is the focused one. */}
        {toTabs ? createPortal(<span className={`tab-tools${can ? " movable" : ""}`} onPointerDown={(e) => startPanelDrag(e, panel.id, solo, can)}>{acts}</span>, toTabs) : top ? null : acts}
        {menu && <PanelContextMenu p={panel} at={menu} onRename={() => setRenaming(true)} onClose={() => setMenu(null)} />}
      </header>
      {/* Its strip of the tab row: the buttons at its right, and the rest a handle to drag the panel elsewhere. */}
      {top && !first && (
        <div className={`tab-tools up${can ? " movable" : ""}`} onPointerDown={(e) => startPanelDrag(e, panel.id, solo, can)}>
          {acts}
        </div>
      )}
      <div className="panel-body">
        <RenderBoundary key={panel.id} panel>
        {dropOver === panel.id && <div className="drop-over">{t(panel.kind === "terminal" ? "drop.paste" : "drop.attach")}</div>}
        {panel.kind === "terminal" && <TerminalBody id={panel.id} focused={focused} />}
        {panel.kind === "workspace" && <WorkspaceView panel={panel.id} focused={focused} />}
        {panel.kind === "welcome" && <WelcomeView focused={focused} />}
        {panel.kind === "dashboard" && <DashboardView />}
        {panel.kind === "knowledge" && <KnowledgeView panel={panel.id} />}
        {panel.kind === "automation" && <TasksPage />}
        {file !== null ? (
          <FileBody panel={panel.id} path={file} />
        ) : settingsOf ? (
          <SettingsWindow chat={settingsOf} />
        ) : docId ? (
          <DocBody session={ctx.session} doc={docId} rev={doc?.rev ?? 0} diagram={doc?.kind === "diagram"} title={doc?.title ?? ""} chat={sourceChat} />
        ) : (
          panel.kind === "browser" && <BrowserBody panel={panel} />
        )}
        </RenderBoundary>
      </div>
    </section>
  );
}

function TerminalBody({ id, focused }: { id: string; focused: boolean }) {
  const host = useRef<HTMLDivElement>(null);
  const [exited, setExited] = useState(false);
  useLayoutEffect(() => {
    const e = mountTerminal(id, host.current!);
    setExited(e.exited);
    e.onExitChange = setExited;
    const ro = new ResizeObserver(() => fitTerminal(id));
    ro.observe(host.current!);
    const undrop = takeDrops(id, (paths) => typePaths(id, paths));
    return () => {
      undrop();
      ro.disconnect();
      e.onExitChange = undefined;
      e.el.remove();
    };
  }, [id]);
  useEffect(() => {
    if (focused) focusTerminal(id);
  }, [focused, id]);
  return (
    <div className="term-wrap">
      <div ref={host} className="term" />
      {exited && (
        <div className="term-exited">
          <span>{t("term.exited")}</span>
          <button onClick={() => restartTerminal(id)}>{t("term.restart")}</button>
        </div>
      )}
    </div>
  );
}

/** Gives a doc page `recursion.reply(data)` and `recursion.sendPrompt(text)`; both reach us via postMessage. */
const DOC_BRIDGE = `<script>(function () {
  function post(action, data) {
    if (typeof data !== "string") { try { data = JSON.stringify(data, null, 2); } catch (e) { data = String(data); } }
    parent.postMessage({ recursion: 1, action: action, data: data }, "*");
  }
  window.recursion = { reply: function (d) { post("reply", d); }, sendPrompt: function (t) { post("prompt", t); } };
  // The sandbox can't save files or reach the clipboard: hand both to the app.
  function save(a) {
    fetch(a.href).then(function (r) { return r.arrayBuffer(); }).then(function (buf) {
      parent.postMessage({ recursion: 1, action: "download", name: a.download || "download", data: buf }, "*", [buf]);
    });
  }
  var click = HTMLAnchorElement.prototype.click;
  HTMLAnchorElement.prototype.click = function () { if (this.hasAttribute("download")) return save(this); return click.call(this); };
  document.addEventListener("click", function (e) {
    var a = e.target && e.target.closest && e.target.closest("a[download]");
    if (a) { e.preventDefault(); save(a); }
  }, true);
  var copy = function (t) { parent.postMessage({ recursion: 1, action: "copy", data: String(t) }, "*"); return Promise.resolve(); };
  // ⌘C / Ctrl+C on selected words: the sandboxed page's own copy can come to nothing, so the app
  // copies them. The macOS menu's Copy fires "copy" with no keydown; the keydown covers a page
  // where the copy command never runs. Either one, once.
  var copiedAt = 0, copiedText = "";
  function copySelection() {
    var el = document.activeElement, text = "";
    if (el && (el.tagName === "TEXTAREA" || el.tagName === "INPUT") && typeof el.selectionStart === "number") text = String(el.value || "").slice(el.selectionStart, el.selectionEnd);
    else text = String(getSelection() || "");
    if (!text || (text === copiedText && Date.now() - copiedAt < 300)) return;
    copiedAt = Date.now();
    copiedText = text;
    copy(text);
  }
  document.addEventListener("copy", copySelection, true);
  document.addEventListener("keydown", function (e) {
    if ((e.metaKey || e.ctrlKey) && !e.shiftKey && !e.altKey && (e.key === "c" || e.key === "C")) copySelection();
  }, true);
  // Right-click on selected words or on a picture: the app offers to answer exactly that.
  document.addEventListener("contextmenu", function (e) {
    var text = String(getSelection() || "").trim();
    var img = !text && e.target && e.target.closest ? e.target.closest("img") : null;
    if (!text && !img) return;
    e.preventDefault();
    var image = img ? { alt: img.alt || img.title || "", src: String(img.currentSrc || img.src || "").slice(0, 200) } : null;
    parent.postMessage({ recursion: 1, action: "pick", x: e.clientX, y: e.clientY, text: text, image: image }, "*");
  }, true);
  document.addEventListener("mousedown", function (e) { if (e.button === 0) post("unpick", ""); }, true);
  // How tall it is, for a preview that grows to fit it (the drawer's): the page's own height.
  function tall() { post("height", String(Math.ceil(document.documentElement.scrollHeight))); }
  addEventListener("load", tall);
  if (typeof ResizeObserver === "function") addEventListener("DOMContentLoaded", function () { new ResizeObserver(tall).observe(document.documentElement); });
  try {
    if (navigator.clipboard) navigator.clipboard.writeText = copy;
    else Object.defineProperty(navigator, "clipboard", { value: { writeText: copy } });
  } catch (e) {}
})();</script>`;

/** What a doc page asked of the app through its bridge, wherever the page is shown (its own
 *  window, or a preview in the 產出 drawer): an answer or prompt to the chat in the human's name,
 *  a copy, a download. */
export function docAction(session: string, doc: string, d: { action?: string; data?: unknown; name?: unknown }) {
  if ((d.action === "reply" || d.action === "prompt") && typeof d.data === "string") send({ t: "doc_action", session, doc, action: d.action, data: d.data });
  else if (d.action === "copy" && typeof d.data === "string") void copyText(d.data);
  else if (d.action === "download" && d.data instanceof ArrayBuffer) void saveDownload(String(d.name), d.data);
}

/** Put the bridge first thing in <head>, keeping a leading doctype (standards mode) intact. */
export function withBridge(html: string) {
  const head = /<head[^>]*>/i.exec(html);
  if (head) return html.slice(0, head.index + head[0].length) + DOC_BRIDGE + html.slice(head.index + head[0].length);
  const doctype = /^\s*<!doctype[^>]*>/i.exec(html);
  if (doctype) return doctype[0] + DOC_BRIDGE + html.slice(doctype[0].length);
  return DOC_BRIDGE + html;
}

/** A session doc: agent-written HTML in a sandboxed iframe. No `allow-same-origin`, so its scripts
 *  run in an opaque origin and can't reach this page, the daemon token or Tauri; all they can do
 *  is post a message, which goes to the chat in the human's name, labelled with the doc. */
function DocBody({ session, doc, rev, diagram, title, chat }: { session: string; doc: string; rev: number; diagram: boolean; title: string; chat: string | null }) {
  const html = useDocHtml(session, doc, rev);
  const frame = useRef<HTMLIFrameElement>(null);
  const src = useMemo(() => (html ? withBridge(html) : html), [html]);
  useEffect(() => {
    const onMessage = (e: MessageEvent) => {
      if (e.source !== frame.current?.contentWindow || e.data?.recursion !== 1) return;
      docAction(session, doc, e.data);
    };
    window.addEventListener("message", onMessage);
    return () => window.removeEventListener("message", onMessage);
  }, [session, doc]);
  if (src === null) return <div className="br-empty"><p>{t("doc.goneLong")}</p></div>;
  if (src === undefined) return <div className="br-empty"><p className="dim">{t("common.loading")}</p></div>;
  // A diagram's file is our own SVG: shown directly, not in a sandboxed page.
  if (diagram && html) return <DiagramView svg={html} title={title} />;
  return (
    <>
      <iframe ref={frame} className="doc-frame" title={doc} srcDoc={src} sandbox="allow-scripts allow-forms allow-modals" />
      <DocPickMenu frame={frame} chat={chat} doc={doc} />
    </>
  );
}

/** The page's own zoom, apart from the app's: − 100% ＋ (the number goes back to 100%). */
function PageZoom({ panel }: { panel: string }) {
  const level = useBrowserZoom(panel);
  return (
    <span className="br-zoom">
      <button type="button" title={t("browser.zoomOut")} aria-label={t("browser.zoomOut")} onClick={() => zoomBrowser(panel, -1)}>
        <Icon name="minus" />
      </button>
      <button type="button" className="br-zoom-pct" title={t("browser.zoomReset")} onClick={() => zoomBrowser(panel, 0)}>
        {Math.round(level * 100)}%
      </button>
      <button type="button" title={t("browser.zoomIn")} aria-label={t("browser.zoomIn")} onClick={() => zoomBrowser(panel, 1)}>
        <Icon name="add" />
      </button>
    </span>
  );
}

function BrowserBody({ panel }: { panel: Panel }) {
  const url = panel.url ?? "";
  const [input, setInput] = useState(url);
  const [title, setTitle] = useState("");
  const [loading, setLoading] = useState(false);
  const host = useRef<HTMLDivElement>(null);
  useEffect(() => setInput(url), [url]);

  useEffect(
    () =>
      onBrowserEvent(panel.id, (e) => {
        if (e.title !== null) setTitle(e.title);
        if (e.loading !== null) setLoading(e.loading);
        if (e.url) setInput(e.url);
        // Remember where the user ended up (link clicks, redirects) so reopening lands there.
        if (e.loading === false && e.url && e.url !== panel.url) send({ t: "panel_url", panel: panel.id, url: e.url });
      }),
    [panel.id, panel.url],
  );

  // Keep the native webview glued to our placeholder box; it can move without resizing
  // (sidebar toggle, sibling split dragged), so poll the rect each frame instead of observing size.
  const showRef = useRef<() => void>(() => {});
  const urlRef = useRef(url);
  urlRef.current = url;
  useLayoutEffect(() => {
    if (!nativeBrowser || !url) return;
    const el = host.current!;
    let last = "";
    let raf = 0;
    const rect = () => {
      const r = el.getBoundingClientRect();
      return { x: Math.round(r.left), y: Math.round(r.top), w: Math.round(r.width), h: Math.round(r.height) };
    };
    // The app's zoom is part of where it goes: the same box in page pixels moves when it changes.
    const keyOf = (b: ReturnType<typeof rect>) => JSON.stringify(b) + zoomLevel();
    const show = () => {
      const b = rect();
      last = keyOf(b);
      showBrowser(panel.id, urlRef.current, b, show);
    };
    const tick = () => {
      const b = rect();
      const key = keyOf(b);
      if (key !== last) {
        last = key;
        moveBrowser(panel.id, b);
      }
      raf = requestAnimationFrame(tick);
    };
    showRef.current = show;
    show();
    raf = requestAnimationFrame(tick);
    return () => {
      cancelAnimationFrame(raf);
      showRef.current = () => {};
      hideBrowser(panel.id);
    };
  }, [panel.id, !!url]);
  // A new URL (typed, or recorded after a link click) reuses the same webview.
  const shown = useRef(url);
  useEffect(() => {
    if (shown.current === url) return;
    shown.current = url;
    showRef.current();
  }, [url]);

  const go = (e: React.FormEvent) => {
    e.preventDefault();
    if (!input.trim()) return;
    const next = normalizeUrl(input);
    setInput(next);
    if (next === url) browserGo(panel.id, "reload");
    else send({ t: "panel_url", panel: panel.id, url: next });
  };

  return (
    <div className="br">
      <form className="br-bar" onSubmit={go}>
        <button type="button" title={t("browser.back")} disabled={!url} onClick={() => browserGo(panel.id, "back")}>
          <Icon name="back" />
        </button>
        <button type="button" title={t("browser.forward")} disabled={!url} onClick={() => browserGo(panel.id, "forward")}>
          →
        </button>
        <button type="button" title={t("browser.reload")} disabled={!url} onClick={() => browserGo(panel.id, "reload")}>
          <Icon name={loading ? "close" : "reload"} size={14} />
        </button>
        <input
          value={input}
          onChange={(e) => setInput(e.target.value)}
          onFocus={(e) => e.currentTarget.select()}
          placeholder={t("browser.addressPlaceholder")}
          spellCheck={false}
          title={title}
        />
        {nativeBrowser && url && <PageZoom panel={panel.id} />}
      </form>
      <div ref={host} className="br-view">
        {!url ? (
          <div className="br-empty">
            <p>{t("browser.empty")}</p>
          </div>
        ) : (
          !nativeBrowser && (
            <div className="br-empty">
              <p>{t("browser.desktopOnly")}</p>
              <p className="dim">{url}</p>
            </div>
          )
        )}
      </div>
    </div>
  );
}
