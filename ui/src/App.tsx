import { useEffect, useMemo, useRef, useState } from "react";
import { NavArrows } from "./SubTabs";
import { t } from "./i18n";
import { getSnapshot, isMac, send, useAccounts, useRoster, useSnapshot, useToast } from "./client";
import { KindPicker, type PickRequest } from "./KindPicker";
import { LayoutView, useDragWidth } from "./Layout";
import { closePicker, pickerOpen, registerPicker, requestKind } from "./picker";
import { pruneTerminals } from "./terminals";
import { LocMenu } from "./LocMenu";
import { DiffView } from "./DiffView";
import { TodoCardLayer } from "./TodoCard";
import { WorkflowEditorLayer } from "./Workflows";
import { AgentInfoLayer } from "./AgentInfo";
import { AgentSettingsLayer } from "./AgentSettings";
import { Collapse } from "./Collapse";
import { startSort } from "./sortDrag";
import { listenZoomKeys, restoreZoom, zoom } from "./zoom";
import { listenForDrops } from "./drop";
import { overlay, pruneBrowsers, viewerPath, zoomBrowser } from "./browsers";
import { startTabDrag, usePanelDrag } from "./panelDrag";
import { describe, DOUBLE_MS, FloatMenu, InlineEdit, PanelContextMenu, panelNumbers, SessionTree } from "./SessionTree";
import { ago, openSettings, SettingsModal } from "./Settings";
import { openSessionExtensions, openSessionSettings, SessionSettingsModal } from "./ScopeSettings";
import { UsagePanel } from "./Usage";
import { UpdateNotice } from "./Update";
import { Onboarding, SetupTerminal } from "./Setup";
import { closeThreads, useZoomed } from "./threadsUI";
import { chatsOf, isHomePage, leaves, type Closed, type PanelKind, type Session, type State, type TermInfo, type Window as Win } from "./types";
import { BrandMark, Icon } from "./icons";
import { closeChecked } from "./closing";
import { AgentsPanel } from "./AgentsPanel";
import { countText, useUnseen } from "./WorkspaceView";
import { copyPath, fromHome } from "./clipboard";
import { openProject } from "./openProject";
import { kindGroups, windowGroups } from "./windowGroups";
import { useNews } from "./whatsNew";
import { WindowLights } from "./WindowLights";
import { openAssign, openRevoke, pendingAsks, ProjectDialogs, setProjectLookups, switchSidebarMode, useSidebarMode } from "./Project";
import { getWorkspace, rosterNow, useHome, useWorkspace } from "./client";

const VIM_LIKE = new Set(["nvim", "vim", "vi", "view", "nvim-qt"]);

function activeOf(state: State | null) {
  const session = state?.sessions.find((s) => s.id === state.active_session) ?? state?.sessions[0];
  const window = session?.windows.find((w) => w.id === session.active_window) ?? session?.windows[0];
  return { session, window };
}

const newSession = openProject;

/** Move focus to the nearest panel in a direction, by on-screen geometry. */
function focusNeighbor(dir: "h" | "j" | "k" | "l") {
  const { window } = activeOf(getSnapshot().state);
  if (!window) return;
  const cur = document.querySelector<HTMLElement>(`[data-panel="${window.focus}"]`);
  if (!cur) return;
  const a = cur.getBoundingClientRect();
  let best: { id: string; score: number } | null = null;
  document.querySelectorAll<HTMLElement>("[data-panel]").forEach((el) => {
    const id = el.dataset.panel!;
    if (id === window.focus) return;
    const b = el.getBoundingClientRect();
    const ok =
      dir === "h" ? b.right <= a.left + 2 : dir === "l" ? b.left >= a.right - 2 : dir === "k" ? b.bottom <= a.top + 2 : b.top >= a.bottom - 2;
    if (!ok) return;
    const horizontal = dir === "h" || dir === "l";
    const gap = horizontal ? Math.abs((dir === "h" ? a.left - b.right : b.left - a.right)) : Math.abs(dir === "k" ? a.top - b.bottom : b.top - a.bottom);
    const overlap = horizontal
      ? Math.max(0, Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top))
      : Math.max(0, Math.min(a.right, b.right) - Math.max(a.left, b.left));
    const score = gap * 10 - overlap;
    if (!best || score < best.score) best = { id, score };
  });
  if (best) send({ t: "panel_focus", panel: (best as { id: string }).id });
}

function useShortcuts(toggleSidebar: () => void) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (pickerOpen()) return;
      const { state, terms } = getSnapshot();
      const { session, window } = activeOf(state);
      const k = e.key.toLowerCase();
      const mod = isMac ? e.metaKey && !e.ctrlKey : e.ctrlKey && e.shiftKey;
      const stop = () => {
        e.preventDefault();
        e.stopPropagation();
      };

      // Ctrl+H/J/K/L: move between panels, unless nvim/vim is in front of the focused terminal.
      if (e.ctrlKey && !e.metaKey && !e.altKey && !e.shiftKey && ["h", "j", "k", "l"].includes(k)) {
        const panel = window && state?.panels[window.focus];
        const fg = panel?.kind === "terminal" ? terms[panel.id]?.fg ?? "" : "";
        if (VIM_LIKE.has(fg)) return;
        stop();
        focusNeighbor(k as "h" | "j" | "k" | "l");
        return;
      }
      // ⌘= ⌘- ⌘0 / Ctrl+= Ctrl+- Ctrl+0: zoom the whole app, like a browser (and ghostty on Linux).
      // By the character as well as the key's place: other layouts (and typed-in keys) have other codes.
      const zoomStep = ["=", "+"].includes(e.key) || ["Equal", "NumpadAdd"].includes(e.code) ? 1 : ["-", "_"].includes(e.key) || ["Minus", "NumpadSubtract"].includes(e.code) ? -1 : e.key === "0" || e.code === "Digit0" || e.code === "Numpad0" ? 0 : null;
      if ((isMac ? e.metaKey : e.ctrlKey) && !e.altKey && zoomStep !== null) {
        stop();
        zoom(zoomStep as -1 | 0 | 1);
        return;
      }
      // ⌘, / Ctrl+,: settings (no Shift on Linux, like most apps).
      if (e.code === "Comma" && (isMac ? e.metaKey : e.ctrlKey) && !e.altKey && !e.shiftKey) {
        stop();
        openSettings();
        return;
      }
      if (!mod) return;
      if (k === "n" && (isMac ? e.shiftKey : true)) {
        stop();
        newSession();
        return;
      }
      if (k === "b") {
        stop();
        toggleSidebar();
        return;
      }
      if (!session) return;
      if (k === "t") {
        stop();
        newWindow(session, state!, null);
      } else if (k === "d" && window) {
        stop();
        const down = isMac ? e.shiftKey : e.altKey;
        const panel = window.focus;
        requestKind(down ? t("panel.splitDown") : t("panel.splitRight"), null, (kind) => send({ t: "panel_split", panel, dir: down ? "column" : "row", kind }));
      } else if (k === "w" && window) {
        stop();
        const panel = window.focus;
        closeChecked(`panel:${panel}`, [panel], () => send({ t: "panel_close", panel }));
      } else if (/^Digit[1-9]$/.test(e.code)) {
        // By the tabs' order: a chat's sub-windows aren't tabs.
        const { owner } = windowGroups(session.windows, state!.panels);
        const w = session.windows.filter((x) => !owner.has(x.id))[Number(e.code.slice(5)) - 1];
        if (w) {
          stop();
          send({ t: "window_select", session: session.id, window: w.id });
        }
      } else if (e.code === "BracketLeft" || e.code === "BracketRight") {
        stop();
        const i = session.windows.findIndex((w) => w.id === window?.id);
        const n = session.windows.length;
        const next = session.windows[(i + (e.code === "BracketRight" ? 1 : n - 1)) % n];
        if (next) send({ t: "window_select", session: session.id, window: next.id });
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [toggleSidebar]);
}

/** Sidebar width: dragged on its right edge, double-click there to reset, remembered. */
// At least room for the corner (lights, toggle, recently closed, ‹ ›) and the mode switch beside it.
const useSidebarWidth = () => useDragWidth({ key: "recursion.sidebarWidth", initial: 280, min: 272, max: 480, edge: "right" });

export default function App() {
  const { state, terms, status, error } = useSnapshot();
  const appRef = useRef<HTMLDivElement>(null);
  const [pick, setPick] = useState<PickRequest | null>(null);
  useEffect(() => registerPicker(setPick), []);
  useEffect(restoreZoom, []);
  useEffect(() => void listenZoomKeys(zoomBrowser), []);
  useEffect(() => void listenForDrops(), []);
  // Nothing moves while the app is out of sight (see .brand in styles.css).
  useEffect(() => {
    const hidden = () => document.body.classList.toggle("page-hidden", document.hidden);
    hidden();
    document.addEventListener("visibilitychange", hidden);
    return () => document.removeEventListener("visibilitychange", hidden);
  }, []);
  // The webview's own menu (Back, Forward, Reload) means nothing here: keep it only where it
  // helps, on text being edited or selected (and in terminals, which have their own handling).
  useEffect(() => {
    const own = (e: MouseEvent) => {
      const el = e.target as HTMLElement;
      if (el.closest?.("input, textarea, [contenteditable=''], [contenteditable='true'], .xterm") || String(document.getSelection() ?? "")) return;
      e.preventDefault();
    };
    document.addEventListener("contextmenu", own);
    return () => document.removeEventListener("contextmenu", own);
  }, []);
  const toggleSidebar = useMemo(() => () => slideSidebar(appRef.current), []);
  useShortcuts(toggleSidebar);
  const side = useSidebarWidth();
  // By hand too: React setting className would drop the sidebar's classes (see slideSidebar).
  useEffect(() => void appRef.current?.classList.toggle("side-resizing", side.dragging), [side.dragging]);
  const { session, window } = activeOf(state);

  useEffect(() => {
    if (!state) return;
    const alive = new Set(Object.values(state.panels).filter((p) => p.kind === "terminal").map((p) => p.id));
    pruneTerminals(alive);
    pruneBrowsers(new Set(Object.values(state.panels).filter((p) => p.kind === "browser" && !p.url?.startsWith("doc:") && !p.url?.startsWith("settings:") && viewerPath(p.url) === null).map((p) => p.id)));
  }, [state]);
  useEffect(() => (pick ? overlay() : undefined), [pick]);
  // A drawer's chat was closed or turned into something else: drop the zoom with it.
  // A version with news: Home's Welcome shows once, the first time the app connects.
  const news = useNews();
  const shownNews = useRef(false);
  useEffect(() => {
    if (!news || shownNews.current || status !== "open" || !state?.sessions.some((s) => s.home)) return;
    shownNews.current = true;
    send({ t: "home_page", kind: "welcome" });
  }, [news, status, state]);
  const zoomed = useZoomed();
  useEffect(() => {
    if (zoomed && state && state.panels[zoomed]?.kind !== "workspace") closeThreads(zoomed);
  }, [state, zoomed]);

  return (
    <div
      ref={appRef}
      className="app"
      style={{ "--side-w": `${side.width}px` } as React.CSSProperties}
    >
      <LocMenu />
      <ProjectDialogs />
      <DiffView />
      <div className="corner" data-tauri-drag-region>
        <WindowLights />
        <button className="icon-btn" title={`${t("side.title")}（${isMac ? "⌘B" : "Ctrl+Shift+B"}）`} onClick={toggleSidebar} aria-label={t("side.toggle")}>
          <Icon name="sidebar" size={18} />
        </button>
        {/* Recently closed beside the toggle; the mode's switch is at the sidebar's top right. */}
        <ClosedButton />
        {/* ‹ › beside the toggle, as Claude's app has them. */}
        <span className="corner-nav">
          <NavArrows session={state?.sessions.find((x) => x.id === state.active_session)} state={state} />
        </span>
      </div>
      <div className="side-slot">
        <Sidebar state={state} terms={terms} />
      </div>
      <div className="side-resize" onPointerDown={side.onPointerDown} onDoubleClick={side.reset} title={t("side.resize")} role="separator" aria-orientation="vertical" />
      <main className="main">
        {session && window ? (
          <>
            <Tabs session={session} state={state!} terms={terms} />
            {/* No status bar: the one thing it said that matters, the daemon being gone, says so here. */}
            {status !== "open" && <div className="conn-lost">{t("conn.lost")}</div>}
            <LayoutView key={window.id} ctx={{ window, panels: state!.panels, terms, cwd: session.cwd, session: session.id, docs: session.docs ?? [] }} />
          </>
        ) : session ? (
          <EmptyProject session={session} />
        ) : (
          <Empty status={status} error={error} hasState={!!state} />
        )}
      </main>
      {pick && <KindPicker req={pick} close={closePicker} />}
      <Toast />
      <TodoCardLayer />
      <WorkflowEditorLayer />
      <AgentInfoLayer />
      <AgentSettingsLayer />
      <UpdateNotice />
      <Onboarding />
      <SetupTerminal />
    </div>
  );
}

/** Show or hide the sidebar by its class alone, not React state: a re-render of the whole app (a
 *  long chat and all) would hold the slide back. The chat takes the freed or needed width only once
 *  the sidebar has slid, so its one reflow doesn't land on the slide either. */
let sideTimer = 0;
function slideSidebar(app: HTMLElement | null) {
  if (!app) return;
  const hide = !app.classList.contains("no-sidebar");
  app.classList.toggle("no-sidebar", hide);
  app.querySelector(".side-slot")?.setAttribute("aria-hidden", String(hide));
  clearTimeout(sideTimer);
  sideTimer = window.setTimeout(() => app.classList.toggle("side-gone", hide), matchMedia("(prefers-reduced-motion: reduce)").matches ? 0 : 230);
}

const COLLAPSED_KEY = "recursion.collapsedSessions";

function loadCollapsed(): Set<string> {
  try {
    return new Set(JSON.parse(localStorage.getItem(COLLAPSED_KEY) ?? "[]"));
  } catch {
    return new Set();
  }
}

function Sidebar({ state, terms }: { state: State | null; terms: Record<string, TermInfo> }) {
  // A project is a folder: one flat list, no groups.
  const groups: [string, Session[]][] = [["", state?.sessions ?? []]];
  const [editing, setEditing] = useState<string | null>(null);
  // A click on a project's name, waiting to see whether it is the first of a double-click.
  const nameClick = useRef(0);
  const [menu, setMenu] = useState<string | null>(null);
  const [menuAt, setMenuAt] = useState<HTMLElement | null>(null);
  const [collapsed, setCollapsed] = useState<Set<string>>(loadCollapsed);
  // Chat mode: only chats, no projects (Home's chats by day); project mode: the projects.
  const mode = useSidebarMode();
  const toggle = (id: string) =>
    setCollapsed((prev) => {
      const next = new Set(prev);
      if (!next.delete(id)) next.add(id);
      try {
        localStorage.setItem(COLLAPSED_KEY, JSON.stringify([...next]));
      } catch {}
      return next;
    });
  const projects = (state?.sessions ?? []).filter((s) => !s.home && s.windows.length > 0).map((s) => s.id);
  const allFolded = projects.length > 0 && projects.every((id) => collapsed.has(id));
  // The 專案 heading's fold: every project shut, or every one open again.
  const foldAll = () =>
    setCollapsed((prev) => {
      const next = new Set(prev);
      for (const id of projects) allFolded ? next.delete(id) : next.add(id);
      try {
        localStorage.setItem(COLLAPSED_KEY, JSON.stringify([...next]));
      } catch {}
      return next;
    });
  const chats = useMemo(() => Object.fromEntries((state?.sessions ?? []).map((s) => [s.id, chatsOf(s, state!)])), [state]);
  // Home, shown as the sidebar's Welcome row: its chats fold under it.
  const home = state?.sessions.find((s) => s.home);
  const homeChats = home ? (chats[home.id]?.length ?? 0) : 0;
  const [homeMenu, setHomeMenu] = useState<HTMLElement | null>(null);
  // The Home page on screen, lit in the nav like the chat on screen is in the list.
  const homeWin = home && state?.active_session === home.id ? home.windows.find((w) => w.id === home.active_window) : undefined;
  const pageOn = homeWin && leaves(homeWin.root).length === 1 ? state?.panels[homeWin.focus]?.kind : undefined;
  const roster = useRoster(
    Object.values(chats)
      .flat()
      .map((c) => c.panel)
      .sort()
      .join(","),
  );

  const accounts = useAccounts();
  const loggedOut = accounts.filter((a) => !a.logged_in && !a.id.endsWith("-default")).length;
  return (
    <aside className="sidebar">
      {/* Its top: chat or project mode at the right, as Claude's app has its switch. */}
      <div className="side-top" data-tauri-drag-region>
        <ModeSwitch />
      </div>
      {/* The Claude look's top of the sidebar: where to go, as Claude's app lists it (Home's tree is hidden there). */}
      <div className="side-nav">
        {/* Welcome is Home: ⋯ starts a chat there, and its chats fold under it (› only when it has some). */}
        {home ? (
          <div className={`side-home${homeMenu ? " menu-on" : ""}${pageOn === "welcome" ? " on" : ""}`}>
            <button className="side-home-row" onClick={() => send({ t: "home_page", kind: "welcome" })}>
              <Icon name="welcome" size={15} /> {t("kind.welcome")}
              {homeChats > 0 && mode === "project" && (
                <span
                  className={`sess-fold side-home-fold${collapsed.has(home.id) ? " closed" : ""}`}
                  role="button"
                  aria-expanded={!collapsed.has(home.id)}
                  onClick={(e) => (e.stopPropagation(), toggle(home.id))}
                >
                  <Icon name="expand" size={12} />
                </span>
              )}
            </button>
            <button className="sess-more side-home-more" aria-label={t("common.more")} onClick={(e) => setHomeMenu(homeMenu ? null : e.currentTarget)}>
              <Icon name="more" size={15} />
            </button>
            {homeMenu && (
              <FloatMenu anchor={homeMenu} onClose={() => setHomeMenu(null)}>
                <button onClick={() => (setHomeMenu(null), send({ t: "session_select", session: home.id }), send({ t: "window_create", session: home.id, kind: "workspace" }))}>
                  {t("side.newChat")}
                </button>
              </FloatMenu>
            )}
          </div>
        ) : (
          <button onClick={() => send({ t: "home_page", kind: "welcome" })}>
            <Icon name="welcome" size={15} /> {t("kind.welcome")}
          </button>
        )}
        {home && state && homeChats > 0 && mode === "project" && (
          <Collapse open={!collapsed.has(home.id)}>
            <SessionTree session={home} state={state} terms={terms} roster={roster} />
          </Collapse>
        )}
        <button className={pageOn === "dashboard" ? "on" : undefined} onClick={() => send({ t: "home_page", kind: "dashboard" })}>
          <Icon name="usage" size={15} /> {t("kind.dashboard")}
        </button>
        <button className={pageOn === "knowledge" ? "on" : undefined} onClick={() => send({ t: "home_page", kind: "knowledge" })}>
          <Icon name="knowledge" size={15} /> {t("kind.knowledge")}
        </button>
        <button className={pageOn === "automation" ? "on" : undefined} onClick={() => send({ t: "home_page", kind: "automation" })}>
          <Icon name="todoList" size={15} /> {t("kind.automation")}
        </button>
        {/* Under a line: open (or start) a project (chat mode has no projects). */}
        {mode === "project" && <div className="side-nav-sep" role="separator" />}
        {mode === "project" && <button onClick={newSession} title={`${t("session.new")}（${isMac ? "⌘⇧N" : "Ctrl+Shift+N"}）`}>
          <Icon name="folderAdd" size={15} /> {t("side.newProject")}
        </button>}
      </div>
      {mode === "chat" && home && state && <ChatModeList home={home} state={state} />}
      <nav className="sessions" hidden={mode === "chat"}>
        <div className="side-proj-h">{t("side.projects")}</div>
        {groups.map(([group, list]) => (
          <div key={group} className="group">
            {(mode === "chat" ? list.filter((s) => s.home) : list).map((s) => {
              const on = s.id === state?.active_session;
              const edit = editing === s.id;
              // A project with an agent is one row, not folded open: it opens the agent's chat (the
              // chats from before are in its summary's 舊聊天 tab, the workers in its Worker tab).
              const flat = !s.home && !!s.agent && mode === "project";
              const hasChildren = !flat && (s.home || s.windows.length > 0);
              const block = (
                <div key={s.id} className={`sess-block${s.home ? " home" : ""}`}>
                  <div
                    // Lit when it is on screen and nothing of it shows below; open, the row of what is on screen is lit instead.
                    className={`sess${on ? " cur" : ""}${on && (flat || collapsed.has(s.id) || !s.windows.length) ? " on" : ""}${flat ? " flat" : ""}`}
                    onClick={(e) => {
                      // On the name, a moment's wait: the first click of a double-click (a rename) must do nothing.
                      const act = () => (flat ? (send({ t: "session_select", session: s.id }), send({ t: "panel_focus", panel: s.agent!.chat })) : hasChildren ? toggle(s.id) : send({ t: "session_select", session: s.id }));
                      clearTimeout(nameClick.current);
                      if (!s.home && (e.target as HTMLElement).closest(".sess-name")) nameClick.current = window.setTimeout(act, DOUBLE_MS);
                      else act();
                    }}
                    // Right-click: the same menu as its ⋯.
                    onContextMenu={(e) => {
                      e.preventDefault();
                      setMenuAt(e.currentTarget.querySelector<HTMLElement>(".sess-more"));
                      setMenu(s.id);
                    }}
                    // Dragged up or down: the project, with what is open in it, to another place.
                    onPointerDown={(e) => {
                      const item = e.currentTarget.closest<HTMLElement>(".sess-block")!;
                      // Home stays first.
                      if (!edit && !s.home) startSort(e, { item, axis: "y", items: () => [...item.parentElement!.querySelectorAll<HTMLElement>(":scope > .sess-block")], onDrop: (to) => send({ t: "session_move", session: s.id, to }) });
                    }}
                  >
                    {hasChildren ? (
                      <button
                        className={`sess-fold${collapsed.has(s.id) ? " closed" : ""}`}
                        aria-label={collapsed.has(s.id) ? t("common.expand") : t("common.collapse")}
                        aria-expanded={!collapsed.has(s.id)}
                        onClick={(e) => (e.stopPropagation(), toggle(s.id))}
                      >
                        <Icon name="expand" size={12} />
                      </button>
                    ) : (
                      <span className="sess-fold-space" />
                    )}
                    <span className="sess-ic"><Icon name={s.home ? "home" : "folder"} size={16} /></span>
                    {edit ? (
                      <input
                        autoFocus
                        className="sess-edit"
                        defaultValue={s.name}
                        onClick={(e) => e.stopPropagation()}
                        onBlur={(e) => {
                          const v = e.target.value.trim();
                          if (v) send({ t: "session_rename", session: s.id, name: v });
                          setEditing(null);
                        }}
                        onKeyDown={(e) => {
                          if (e.key === "Enter") (e.target as HTMLInputElement).blur();
                          if (e.key === "Escape") setEditing(null);
                        }}
                      />
                    ) : (
                      <span className="sess-name" onDoubleClick={() => !s.home && (clearTimeout(nameClick.current), setEditing(s.id))} title={s.home ? t("home.hint") : s.cwd}>
                        {s.name}
                      </span>
                    )}
                    {flat && <FlatWaits chat={s.agent!.chat} />}
                    {/* The Claude look: a new chat in this project, on a hover, by its ⋯. */}
                    {!s.home && !flat && (
                      <button
                        className="sess-new-chat"
                        onClick={(e) => (e.stopPropagation(), send({ t: "session_select", session: s.id }), send({ t: "window_create", session: s.id, kind: "workspace" }))}
                        title={t("side.newChat")}
                        aria-label={t("side.newChat")}
                      >
                        <Icon name="add" size={14} />
                      </button>
                    )}
                    <button
                      className={`sess-more${menu === s.id ? " on" : ""}`}
                      onClick={(e) => {
                        e.stopPropagation();
                        setMenuAt(e.currentTarget);
                        setMenu(menu === s.id ? null : s.id);
                      }}
                      aria-label={t("common.more")}
                    >
                      <Icon name="more" />
                    </button>
                    {menu === s.id && (
                      <FloatMenu anchor={menuAt} onClose={() => setMenu(null)}>
                        <button
                          onClick={(e) => {
                            const anchor = e.currentTarget.getBoundingClientRect();
                            setMenu(null);
                            requestKind(t("window.new"), anchor, (kind) => {
                              send({ t: "session_select", session: s.id });
                              send({ t: "window_create", session: s.id, kind });
                            });
                          }}
                        >
                          {t("window.new")}…
                        </button>
                        {s.home ? (
                          <>
                            <button onClick={() => (setMenu(null), send({ t: "home_page", kind: "welcome" }))}>{t("kind.welcome")}</button>
                            <button onClick={() => (setMenu(null), send({ t: "home_page", kind: "dashboard" }))}>{t("kind.dashboard")}</button>
                            <button onClick={() => (setMenu(null), send({ t: "home_page", kind: "knowledge" }))}>{t("kind.knowledge")}</button>
                            <button onClick={() => (setMenu(null), send({ t: "home_page", kind: "automation" }))}>{t("kind.automation")}</button>
                          </>
                        ) : (
                          <>
                            {s.agent ? (
                              <>
                                <button onClick={() => (setMenu(null), send({ t: "panel_focus", panel: s.agent!.chat }))}>{t("pm.openAgent")}</button>
                                <button onClick={() => (setMenu(null), openRevoke(s.id))}>{t("pm.set.clear")}</button>
                              </>
                            ) : (
                              <button onClick={() => (setMenu(null), openAssign(s.id))}>{t("pm.assignMenu")}</button>
                            )}
                            <button onClick={() => (setMenu(null), setEditing(s.id))}>{t("common.rename")}</button>
                            <button onClick={() => (setMenu(null), openSessionSettings(s.id))}>{t("scope.sessionMenu")}</button>
                            <button onClick={() => (setMenu(null), openSessionExtensions(s.id))}>{t("ext.open")}</button>
                            <button onClick={() => (setMenu(null), void copyPath(s.cwd))} title={s.cwd}>
                              {t("path.copyAbs")}
                            </button>
                            <button disabled={!fromHome(s.cwd)} onClick={() => (setMenu(null), void copyPath(fromHome(s.cwd)!))} title={fromHome(s.cwd) ?? t("path.notHome")}>
                              {t("path.copyHome")}
                            </button>
                            <button onClick={() => (setMenu(null), send({ t: "session_close", session: s.id }))} title={t("session.closeHint")}>
                              {t("session.close")}
                            </button>
                          </>
                        )}
                      </FloatMenu>
                    )}
                  </div>
                  {state && !flat && (
                    <Collapse open={!collapsed.has(s.id)}>
                      <SessionTree session={s} state={state} terms={terms} roster={roster} />
                    </Collapse>
                  )}
                </div>
              );
              if (!s.home || mode === "chat") return block;
              // Right under Home, at its level: open a folder as a project.
              return [
                block,
                <div key="projects-head" className="projects-head">
                  <button
                    className="projects-head-fold"
                    onClick={foldAll}
                    disabled={!projects.length}
                    aria-expanded={!allFolded}
                    title={allFolded ? t("side.expandAll") : t("side.collapseAll")}
                  >
                    <span className={`sess-fold${allFolded ? " closed" : ""}`}>
                      <Icon name="expand" size={12} />
                    </span>
                    <span>{t("side.projects")}</span>
                  </button>
                  <button className="projects-head-add" onClick={newSession} aria-label={t("session.new")} title={`${t("session.new")}（${isMac ? "⌘⇧N" : "Ctrl+Shift+N"}）`}>
                    <Icon name="folderAdd" size={14} />
                  </button>
                </div>,
              ];
            })}
          </div>
        ))}
      </nav>
      <div className="side-foot">
        {state && <AgentsPanel state={state} chats={chats} roster={roster} />}
        <UsagePanel />
        <button className="side-accounts" onClick={() => openSettings()} title={`${t("settings.title")}（${isMac ? "⌘," : "Ctrl+,"}）`}>
          <Icon name="settings" size={14} /> {t("settings.title")}
          {loggedOut > 0 && <span className="side-warn" title={t("acct.loggedOutCount", { n: loggedOut })}>●</span>}
        </button>
      </div>
      <SettingsModal />
      <SessionSettingsModal />
    </aside>
  );
}

/** What was closed, to open again or delete for good. */
/** What was closed, to open again or delete for good: an icon at the right end of the tab bar
 * (one for the whole app), its count on it, the list in a menu under it. */
/** Agents removed from a chat, in the closed list: back into it with a click, while it is open. */
function ClosedAgents({ c, onOpen, confirm, setConfirm }: { c: Extract<Closed, { kind: "agents" }>; onOpen: () => void; confirm: string | null; setConfirm: (id: string | null) => void }) {
  const { state } = useSnapshot();
  const chat = state?.sessions.flatMap((s) => chatsOf(s, state)).find((x) => x.panel === c.panel);
  const where = chat ? chat.label : t("closed.chatClosed", { name: c.chat_name || t("kind.workspace") });
  return (
    <div className={`closed-row${chat ? "" : " off"}`}>
      <button className="closed-open" disabled={!chat} onClick={() => (onOpen(), send({ t: "closed_reopen", id: c.id }))} title={chat ? t("closed.reopen") : t("closed.err.chatClosed")}>
        <span className="closed-ic closed-faces">
          {c.members.map((m) => (
            <BrandMark key={m.id} kind={m.kind} size={15} />
          ))}
        </span>
        <span className="closed-main">
          <b>{c.members.map((m) => `@${m.alias}`).join(t("common.listSep"))}</b>
          <span className="dim">
            {where} · {ago(c.at)}
          </span>
        </span>
      </button>
      {confirm === c.id ? (
        <button className="danger closed-del" onClick={() => (setConfirm(null), send({ t: "closed_delete", id: c.id }))}>
          {t("closed.confirmDelete")}
        </button>
      ) : (
        <button className="closed-del" onClick={() => setConfirm(c.id)} title={t("closed.delete")} aria-label={t("closed.delete")}>
          <Icon name="close" />
        </button>
      )}
    </div>
  );
}

function ClosedButton() {
  const { state } = useSnapshot();
  const closed = state?.closed ?? [];
  const [at, setAt] = useState<HTMLElement | null>(null);
  const [confirm, setConfirm] = useState<string | null>(null);
  // Closed since the list was last opened: orange, like a chat's new materials.
  const unseen = useUnseen("recursion.seen.closed", state ? closed.map((c) => c.id) : null, !!at);
  if (!state) return null;
  const close = () => (setAt(null), setConfirm(null));
  return (
    <>
      <button className={`icon-btn closed-btn${at ? " on" : ""}`} onClick={(e) => (at ? close() : setAt(e.currentTarget))} title={t("closed.title")} aria-label={t("closed.title")} aria-expanded={!!at}>
        <Icon name="recent" />
        {closed.length > 0 && (
          <span className={`closed-n${unseen ? " new" : ""}`} title={unseen ? t("closed.new", { n: unseen }) : undefined}>{countText(closed.length)}</span>
        )}
      </button>
      {at && (
        <FloatMenu anchor={at} onClose={close}>
          <div className="closed-menu">
            <div className="menu-label">{t(closed.length ? "closed.hint" : "closed.empty")}</div>
            {[...closed].reverse().map((c) => {
              if (c.kind === "agents") return <ClosedAgents key={c.id} c={c} onOpen={close} confirm={confirm} setConfirm={setConfirm} />;
              const name = c.kind === "session" ? c.session.name : c.panel.title || t("kind.workspace");
              const where = c.kind === "session" ? c.session.cwd.replace(/^\/(Users|home)\/[^/]+/, "~") : c.session_name;
              return (
                <div key={c.id} className="closed-row">
                  <button className="closed-open" onClick={() => (close(), send({ t: "closed_reopen", id: c.id }))} title={t("closed.reopen")}>
                    <span className="closed-ic"><Icon name={c.kind === "session" ? "folder" : "chat"} size={14} /></span>
                    <span className="closed-main">
                      <b>{name}</b>
                      <span className="dim">
                        {where} · {ago(c.at)}
                      </span>
                    </span>
                  </button>
                  {confirm === c.id ? (
                    <button className="danger closed-del" onClick={() => (setConfirm(null), send({ t: "closed_delete", id: c.id }))}>
                      {t("closed.confirmDelete")}
                    </button>
                  ) : (
                    <button className="closed-del" onClick={() => setConfirm(c.id)} title={t("closed.delete")} aria-label={t("closed.delete")}>
                      <Icon name="close" />
                    </button>
                  )}
                </div>
              );
            })}
          </div>
        </FloatMenu>
      )}
    </>
  );
}

/** The windows of the session on screen, each told by what it holds: its panels' icons and names
 * (as in the sidebar). Ctrl/⌘+1…9 still go by position. */
function Tabs({ session, state, terms }: { session: Session; state: State; terms: Record<string, TermInfo> }) {
  const drag = usePanelDrag();
  const over = drag?.target?.kind === "window" ? drag.target.window : null;
  const nth = panelNumbers(session, state.panels);
  // A right-click on a panel in a tab opens its menu; "rename" edits its name right there.
  const [menu, setMenu] = useState<{ id: string; x: number; y: number } | null>(null);
  const [renaming, setRenaming] = useState<string | null>(null);
  // One tab a group: a chat's window, with the windows opened out of it.
  const { owner, under } = windowGroups(session.windows, state.panels);
  const heads = session.windows.filter((w) => !owner.has(w.id));
  // Three or more terminals (or pages) on their own: one tab, the one on screen named, a menu for the rest.
  const { kindOf, crowded } = kindGroups(heads, state.panels, under);
  const [kindMenu, setKindMenu] = useState<{ kind: PanelKind; at: HTMLElement } | null>(null);
  const [groupMenu, setGroupMenu] = useState<{ win: string; at: HTMLElement } | null>(null);
  const kindWins = (k: PanelKind) => heads.filter((x) => kindOf(x) === k);
  // A chat's sub-windows (opened out of it in a window of their own) aren't tabs up here: they sit at
  // the start of the panel's header (SubTabs); the chat's tab is lit while one of them is on screen.
  const act = session.active_window ?? "";
  const actWin = session.windows.find((x) => x.id === act);
  const subHead = owner.get(act) ?? (under.has(act) ? actWin : undefined);
  // Home's pages (Welcome, Dashboard, Knowledge, Tasks) aren't tabs: the sidebar's rows switch between them.
  const homePage = (x: Win) => !!session.home && leaves(x.root).length === 1 && (isHomePage(state.panels[x.focus]?.kind) || state.panels[x.focus]?.kind === "automation");
  const onPage = !!actWin && homePage(actWin);
  // On one of them, no tabs at all (Home's chats are under Welcome in the sidebar).
  const shown = onPage ? [] : heads.filter((x) => !homePage(x));
  const folded = (x: Win) => crowded.has(kindOf(x) as PanelKind);
  const plain = shown.filter((x) => !folded(x));
  const groupWin = groupMenu ? shown.find((x) => x.id === groupMenu.win) : undefined;
  const partsOf = (x: Win) =>
    leaves(x.root)
      .filter((id) => state.panels[id])
      .map((id) => ({ id, win: x.id, ...describe(state.panels[id], nth.get(id) ?? 1, session.docs ?? [], terms) }));
  return (
    <>
    <div className={`tabs${onPage ? " on-page" : ""}`} data-tauri-drag-region>
      {menu && state.panels[menu.id] && (
        <PanelContextMenu p={state.panels[menu.id]} at={menu} onRename={() => setRenaming(menu.id)} onClose={() => setMenu(null)} />
      )}
      {kindMenu && (
        <FloatMenu anchor={kindMenu.at} onClose={() => setKindMenu(null)}>
          {kindWins(kindMenu.kind).map((x) => {
            const id = x.focus;
            const d = describe(state.panels[id], nth.get(id) ?? 1, session.docs ?? [], terms);
            return (
              <button key={x.id} className={`menu-check${x.id === session.active_window ? " on" : ""}`} onClick={() => (setKindMenu(null), send({ t: "window_select", session: session.id, window: x.id }))}>
                <Icon name={d.icon} size={14} /> {d.label}
                {d.detail && <span className="tab-kind-detail"> · {d.detail}</span>}
              </button>
            );
          })}
        </FloatMenu>
      )}
      {groupMenu && groupWin && (
        <FloatMenu anchor={groupMenu.at} onClose={() => setGroupMenu(null)}>
          {leaves(groupWin.root)
            .filter((id) => state.panels[id])
            .map((id) => {
              const d = describe(state.panels[id], nth.get(id) ?? 1, session.docs ?? [], terms);
              const here = groupWin.id === session.active_window && groupWin.focus === id;
              return (
                <button key={id} className={`menu-check${here ? " on" : ""}`} onClick={() => (setGroupMenu(null), send({ t: "panel_focus", panel: id }))}>
                  <Icon name={d.icon} size={14} /> {d.label}
                  {d.detail && <span className="tab-kind-detail"> · {d.detail}</span>}
                </button>
              );
            })}
        </FloatMenu>
      )}
      {shown.map((w, i) => {
        const k = kindOf(w);
        if (k && folded(w)) {
          const wins = kindWins(k);
          if (wins[0] !== w) return null;
          const cur = wins.find((x) => x.id === session.active_window);
          const d = describe(state.panels[(cur ?? w).focus], nth.get((cur ?? w).focus) ?? 1, session.docs ?? [], terms);
          return (
            <div key={`kind-${k}`} className={`tab tab-kind${cur ? " on" : ""}`} onClick={(e) => setKindMenu({ kind: k, at: e.currentTarget })} title={wins.map((x) => describe(state.panels[x.focus], nth.get(x.focus) ?? 1, session.docs ?? [], terms).label).join(" · ")}>
              <span className={`tab-part ic-${d.cls}`}>
                <Icon name={d.icon} size={14} />
                <span className="tab-name">{cur ? d.label : t(`kind.${k}`)}</span>
              </span>
              <Icon name="expand" size={12} />
              <button
                className="tab-x"
                title={t("tree.closeAll")}
                onClick={(e) => {
                  e.stopPropagation();
                  closeChecked(`kind:${session.id}:${k}`, wins.flatMap((x) => leaves(x.root)), () => wins.forEach((x) => send({ t: "window_close", session: session.id, window: x.id })));
                }}
              >
                <Icon name="close" size={14} />
              </button>
            </div>
          );
        }
        const parts = partsOf(w);
        const lit = w.id === act || subHead?.id === w.id;
        return (
          <div
            key={w.id}
            data-window={w.id}
            className={`tab${lit ? " on" : ""}${under.has(w.id) ? " has-subs" : ""}${over === w.id ? " drop" : ""}`}
            onClick={() => send({ t: "window_select", session: session.id, window: w.id })}
            // Along the bar: the window to another place. Down into the layout (another window's
            // tab): its panels join the window on screen.
            onPointerDown={(e) => {
              // Home's pages keep their places, first.
              if (session.home && isHomePage(state.panels[w.focus]?.kind)) return;
              const bar = e.currentTarget.parentElement!;
              const down = { button: 0, clientX: e.clientX, clientY: e.clientY, target: e.target } as unknown as React.PointerEvent;
              const into = w.id !== session.active_window ? session.active_window : null;
              startSort(e, {
                item: e.currentTarget,
                axis: "x",
                items: () => [...bar.querySelectorAll<HTMLElement>(":scope > .tab[data-window]")],
                // `to` counts tabs; the session's order also has the windows riding in them.
                onDrop: (to) => send({ t: "window_move", session: session.id, window: w.id, to: session.windows.indexOf(plain[to] ?? w) }),
                away: (ev) => {
                  if (!into || ev.clientY < bar.getBoundingClientRect().bottom + 24) return false;
                  startTabDrag(down, parts.map((p) => p.id), into, parts.map((p) => p.label).join(" · "));
                  return true;
                },
              });
            }}
            title={`${parts.map((p) => p.label).join(" · ")}（${isMac ? "⌘" : "Ctrl+"}${i + 1}）`}
          >
            {parts.length > 1 ? (
              // A split window: its chat (else the panel in focus), a small ◫; ⌄ a menu of its panels.
              <>
                {(() => {
                  const lead = parts.find((p) => p.cls === "workspace") ?? parts.find((p) => p.id === w.focus) ?? parts[0];
                  return (
                    <span className={`tab-part ic-${lead.cls}`}>
                      <Icon name={lead.icon} size={14} />
                      <span className="tab-name">{lead.label}</span>
                    </span>
                  );
                })()}
                <span
                  className="tab-kind-n tab-group-open"
                  onClick={(e) => (e.stopPropagation(), setGroupMenu({ win: w.id, at: e.currentTarget }))}
                  title={t("tree.cells", { n: parts.length })}
                >
                  <Icon name="splitRight" size={12} />
                  <Icon name="expand" size={12} />
                </span>
              </>
            ) : (
              parts.map((p) => (
                <span key={p.id} className={`tab-part ic-${p.cls}`} onContextMenu={(e) => (e.preventDefault(), e.stopPropagation(), setMenu({ id: p.id, x: e.clientX, y: e.clientY }))}>
                  <Icon name={p.icon} size={14} />
                  {renaming === p.id ? (
                    <InlineEdit value={p.label} onSave={(name) => send({ t: "panel_rename", panel: p.id, name })} onDone={() => setRenaming(null)} />
                  ) : (
                    <span className="tab-name">{p.label}</span>
                  )}
                </span>
              ))
            )}
            <button
              className="tab-x"
              title={t("window.close")}
              onClick={(e) => {
                e.stopPropagation();
                closeChecked(`window:${w.id}`, parts.map((p) => p.id), () => send({ t: "window_close", session: session.id, window: w.id }));
              }}
            >
              <Icon name="close" size={14} />
            </button>
          </div>
        );
      })}
      {!onPage && (
        <button
          className="icon-btn"
          title={`${t("window.new")}（${isMac ? "⌘T" : "Ctrl+Shift+T"}）`}
          onClick={(e) => newWindow(session, state, e.currentTarget.getBoundingClientRect())}
        >
          <Icon name="add" />
        </button>
      )}
      {drag && !drag.solo && <div className={`tab tab-ghost${drag.target?.kind === "new" ? " drop" : ""}`}><Icon name="add" size={14} /> {t("panel.ownWindow")}</div>}
      <div className="tabs-fill" data-tauri-drag-region />
      <span id="tab-tools" />
      <ClosedButton />
    </div>
    </>
  );
}


/** A project with nothing open in it (its last window was closed): open something here. */
function EmptyProject({ session }: { session: Session }) {
  const open = (kind: PanelKind) => send({ t: "window_create", session: session.id, kind });
  return (
    <div className="empty">
      <div className="tabs" data-tauri-drag-region>
        <div className="tabs-fill" data-tauri-drag-region />
        <ClosedButton />
      </div>
      <div className="empty-body">
        <div className="ws-glyph"><Icon name="terminal" size={40} /></div>
        <h1>{t("empty.projectTitle", { name: session.name })}</h1>
        <div className="empty-kinds">
          {session.home && (
            <>
              <button onClick={() => open("welcome")}>{t("kind.welcome")}</button>
              <button onClick={() => open("dashboard")}>{t("kind.dashboard")}</button>
              <button onClick={() => open("knowledge")}>{t("kind.knowledge")}</button>
              <button onClick={() => open("automation")}>{t("kind.automation")}</button>
            </>
          )}
          <button className="primary" onClick={() => open("workspace")}>{t("kind.workspace")}</button>
          <button onClick={() => open("terminal")}>{t("kind.terminal")}</button>
          <button onClick={() => open("browser")}>{t("kind.browser")}</button>
        </div>
      </div>
    </div>
  );
}

function Empty({ status, error, hasState }: { status: string; error: string | null; hasState: boolean }) {
  return (
    <div className="empty">
      <div className="tabs" data-tauri-drag-region>
        <div className="tabs-fill" data-tauri-drag-region />
        <ClosedButton />
      </div>
      <div className="empty-body">
        {!hasState ? (
          <>
            <div className="ws-glyph"><Icon name="terminal" size={40} /></div>
            <p>{status === "error" ? error : t("conn.connecting")}</p>
          </>
        ) : (
          <>
            <div className="ws-glyph"><Icon name="terminal" size={40} /></div>
            <h1>{t("empty.title")}</h1>
            <p className="dim">{t("empty.hint")}</p>
            <button className="primary" onClick={newSession}>
              {t("empty.open")}
            </button>
          </>
        )}
      </div>
    </div>
  );
}

function Toast() {
  const t = useToast();
  if (!t) return null;
  return (
    <div className={`toast${t.ok ? " ok" : ""}`} role="status" key={t.id}>
      {t.text}
    </div>
  );
}

/** ＋ / ⌘T: a new window of the project's, or, with a chat on screen, one of that chat's sub-windows. */
function newWindow(session: Session, state: State, anchor: DOMRect | null) {
  const win = session.windows.find((w) => w.id === session.active_window);
  const head = win && (windowGroups(session.windows, state.panels).owner.get(win.id) ?? win);
  const chat = head && leaves(head.root).find((id) => state.panels[id]?.kind === "workspace");
  requestKind(
    t("window.new"),
    anchor,
    (kind) => send({ t: "window_create", session: session.id, kind }),
    chat ? (kind) => send({ t: "window_create", session: session.id, kind, from: chat }) : undefined,
  );
}

// What the project dialogs read of other chats: who has been in them, what the agent's plans still have.
setProjectLookups(rosterNow, (s) => (getWorkspace(s.agent?.chat ?? "")?.todo_lists ?? []).flatMap((l) => l.items).filter((x) => !x.archived && x.state !== "done" && !(x.state === "failed" && x.ignored)).length);

/** A project with an agent: how many things wait for the human there (● N), none when nothing does. */
function FlatWaits({ chat }: { chat: string }) {
  useEffect(() => send({ t: "ws_attach", panel: chat }), [chat]);
  const n = pendingAsks(useWorkspace(chat));
  return n > 0 ? <span className="sess-waits"><span className="pmx-sd a" />{n}</span> : null;
}

/** The sidebar's top right: chat mode (only chats) or project mode (the projects), one of two. */
function ModeSwitch() {
  const mode = useSidebarMode();
  const item = (m: "chat" | "project", icon: "chat" | "folder") => (
    <button
      role="radio"
      aria-checked={mode === m}
      className={mode === m ? "on" : ""}
      onClick={() => mode !== m && switchSidebarMode()}
      title={t(m === "chat" ? "mode.toChat" : "mode.toProject")}
      aria-label={t(m === "chat" ? "mode.chat" : "mode.project")}
    >
      <Icon name={icon} size={15} />
    </button>
  );
  return (
    <div className="side-mode" role="radiogroup" aria-label={t("mode.switch")}>
      {item("chat", "chat")}
      {item("project", "folder")}
    </div>
  );
}

/** Chat mode's list: Home's chats, the latest first, under 今天 / 昨天 / 過去 7 天 / 更早. */
function ChatModeList({ home, state }: { home: Session; state: State }) {
  const recent = useHome().recent;
  useEffect(() => send({ t: "recent_chats" }), []);
  const ts = new Map((recent ?? []).map((r) => [r.panel, r.ts]));
  const chats = chatsOf(home, state).sort((a, b) => (ts.get(b.panel) ?? 0) - (ts.get(a.panel) ?? 0));
  const day0 = new Date();
  day0.setHours(0, 0, 0, 0);
  const bucket = (x?: number) => (!x ? "older" : x >= day0.getTime() ? "today" : x >= day0.getTime() - 86_400_000 ? "yesterday" : x >= day0.getTime() - 7 * 86_400_000 ? "week" : "older");
  const shown = home.id === state.active_session ? home.windows.find((w) => w.id === home.active_window)?.focus : undefined;
  let last = "";
  return (
    <nav className="sessions chat-mode">
      {chats.map((c) => {
        const b = bucket(ts.get(c.panel));
        const head = b !== last ? <div key={`h-${b}`} className="chat-mode-h">{t(`mode.day.${b}`)}</div> : null;
        last = b;
        const win = home.windows.find((w) => leaves(w.root).includes(c.panel));
        return [
          head,
          <button key={c.panel} className={`chat-mode-it${shown === c.panel ? " on" : ""}`} onClick={() => (send({ t: "session_select", session: home.id }), win && send({ t: "window_select", session: home.id, window: win.id }), send({ t: "panel_focus", panel: c.panel }))}>
            {state.panels[c.panel]?.title || c.label}
          </button>,
        ];
      })}
    </nav>
  );
}
