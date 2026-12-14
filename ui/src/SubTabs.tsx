import { useEffect, useState } from "react";
import { send } from "./client";
import { closeChecked } from "./closing";
import { t } from "./i18n";
import { Icon } from "./icons";
import { describe, InlineEdit, PanelContextMenu, panelNumbers } from "./SessionTree";
import { startSort } from "./sortDrag";
import { leaves, type Session, type State, type TermInfo, type Window as Win } from "./types";
import { windowGroups } from "./windowGroups";
import { settingsBack, settingsCanBack, settingsCanForward, settingsForward, useSettingsNav } from "./SettingsWindow";

/** The sub-windows of the chat on screen (what it opened in windows of their own), as small tabs at
 * the start of the panel's own header: while the chat or one of them is on screen. */
// The window each project showed last: back from a sub-window to its chat, ← folds away instead of
// vanishing (the header it sat in is gone; the chat's plays it out).
const lastAct = new Map<string, string>();


export function SubTabs({ session, state, terms }: { session: Session; state: State; terms: Record<string, TermInfo> }) {
  const { owner, under } = windowGroups(session.windows, state.panels);
  const act = session.active_window ?? "";
  const head = owner.get(act) ?? (under.has(act) ? session.windows.find((x) => x.id === act) : undefined);
  const subs = head ? (under.get(head.id) ?? []) : [];
  const cameFrom = owner.get(lastAct.get(session.id) ?? "")?.id;
  const [leaving, setLeaving] = useState(() => !!head && act === head.id && cameFrom === head.id);
  // A right-click on one: its panel's menu ("move to a window of its own" makes it a window).
  const [menu, setMenu] = useState<{ id: string; x: number; y: number } | null>(null);
  const [renaming, setRenaming] = useState<string | null>(null);
  useEffect(() => {
    lastAct.set(session.id, act);
  }, [session.id, act]);
  useEffect(() => {
    if (!leaving) return;
    const id = window.setTimeout(() => setLeaving(false), 200);
    return () => clearTimeout(id);
  }, [leaving]);
  if (!subs.length) return null;
  const nth = panelNumbers(session, state.panels);
  const partsOf = (x: Win) =>
    leaves(x.root)
      .filter((id) => state.panels[id])
      .map((id) => ({ id, ...describe(state.panels[id], nth.get(id) ?? 1, session.docs ?? [], terms) }));
  return (
    <span className="subtabs" onPointerDown={(e) => e.stopPropagation()}>
      {menu && state.panels[menu.id] && <PanelContextMenu p={state.panels[menu.id]} at={menu} onRename={() => setRenaming(menu.id)} onClose={() => setMenu(null)} />}
      {subs.map((x) => {
        const p = partsOf(x);
        const first = p[0];
        if (!first) return null;
        return (
          <span
            key={x.id}
            data-window={x.id}
            className={`subtab${x.id === act ? " on" : ""}`}
            onClick={() => send({ t: "window_select", session: session.id, window: x.id })}
            onContextMenu={(e) => (e.preventDefault(), setMenu({ id: x.focus, x: e.clientX, y: e.clientY }))}
            // Dragged along the bar: the sub-windows' order (they keep their places among the session's windows).
            onPointerDown={(e) => {
              const bar = e.currentTarget.parentElement!;
              startSort(e, {
                item: e.currentTarget,
                axis: "x",
                items: () => [...bar.querySelectorAll<HTMLElement>(":scope > .subtab[data-window]")],
                onDrop: (to) => {
                  const order = subs.filter((y) => y !== x);
                  order.splice(to, 0, x);
                  const slots = subs.map((y) => session.windows.indexOf(y)).sort((a, b) => a - b);
                  order.forEach((y, i) => send({ t: "window_move", session: session.id, window: y.id, to: slots[i] }));
                },
              });
            }}
            title={p.map((q) => q.label).join(" · ")}
          >
            <span className={`tab-part ic-${first.cls}`}>
              <Icon name={first.icon} size={13} />
              {renaming === first.id ? (
                <InlineEdit value={first.label} onSave={(name) => send({ t: "panel_rename", panel: first.id, name })} onDone={() => setRenaming(null)} />
              ) : (
                <span className="tab-name">{first.label}</span>
              )}
              {p.length > 1 && <Icon name="splitRight" size={11} className="split-mark" />}
            </span>
            <button
              className="tab-x"
              title={t("window.close")}
              onClick={(e) => {
                e.stopPropagation();
                closeChecked(`window:${x.id}`, p.map((q) => q.id), () => send({ t: "window_close", session: session.id, window: x.id }));
              }}
            >
              <Icon name="close" size={12} />
            </button>
          </span>
        );
      })}
    </span>
  );
}

/** ‹ › at the top of the sidebar, at its right, as Claude's app has them: back and forward through
 *  what was on screen (chats, sub-windows, Home's pages, across projects); in the settings window,
 *  through its pages first. */
type Place = { session: string; window: string };
const backs: Place[] = [];
const fwds: Place[] = [];
let here: Place | null = null;
// A move made by ‹ or › itself: not a new step.
let moving: Place | null = null;
const same = (a: Place | null, b: Place | null) => !!a && !!b && a.session === b.session && a.window === b.window;

export function NavArrows({ session, state }: { session?: Session; state: State | null }) {
  useSettingsNav();
  const [, redraw] = useState(0);
  const now: Place | null = session?.active_window ? { session: session.id, window: session.active_window } : null;
  useEffect(() => {
    if (!now || same(now, here)) return;
    if (same(now, moving)) moving = null;
    else if (here) {
      backs.push(here);
      if (backs.length > 50) backs.shift();
      fwds.length = 0;
    }
    here = now;
    redraw((n) => n + 1);
  }, [now?.session, now?.window]);
  if (!session || !state) return <span className="side-nav-arrows" />;
  const alive = (p: Place) => state.sessions.some((x) => x.id === p.session && x.windows.some((w) => w.id === p.window));
  const shown = session.windows.find((x) => x.id === session.active_window);
  const url = shown ? state.panels[shown.focus]?.url : undefined;
  const settingsChat = url?.startsWith("settings:") ? url.slice(9) : null;
  const go = (p: Place) => {
    moving = p;
    if (p.session !== session.id) send({ t: "session_select", session: p.session });
    send({ t: "window_select", session: p.session, window: p.window });
  };
  const back = () => {
    if (settingsChat && settingsBack(settingsChat)) return;
    while (backs.length && !alive(backs[backs.length - 1])) backs.pop();
    const p = backs.pop();
    if (!p) return;
    if (here) fwds.unshift(here);
    here = p;
    go(p);
    redraw((n) => n + 1);
  };
  const forward = () => {
    if (settingsChat && settingsForward(settingsChat)) return;
    while (fwds.length && !alive(fwds[0])) fwds.shift();
    const p = fwds.shift();
    if (!p) return;
    if (here) backs.push(here);
    here = p;
    go(p);
    redraw((n) => n + 1);
  };
  const canBack = backs.some(alive) || (!!settingsChat && settingsCanBack(settingsChat));
  const canForward = fwds.some(alive) || (!!settingsChat && settingsCanForward(settingsChat));
  return (
    <span className="side-nav-arrows">
      <button type="button" disabled={!canBack} title={t("subtabs.backHint")} aria-label={t("subtabs.back")} onClick={back}>
        <Icon name="prev" size={20} />
      </button>
      <button type="button" disabled={!canForward} aria-label={t("subtabs.forward")} onClick={forward}>
        <Icon name="next" size={20} />
      </button>
    </span>
  );
}
