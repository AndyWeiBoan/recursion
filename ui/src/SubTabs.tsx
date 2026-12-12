import { useEffect, useState } from "react";
import { send } from "./client";
import { closeChecked } from "./closing";
import { t } from "./i18n";
import { Icon } from "./icons";
import { describe, panelNumbers } from "./SessionTree";
import { leaves, type Session, type State, type TermInfo, type Window as Win } from "./types";
import { windowGroups } from "./windowGroups";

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
  // ← opens up only coming into the group, not from one of its sub-windows to another.
  const [entering] = useState(() => !!head && act !== head.id && cameFrom !== head.id);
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
  // Looking at one of them: a way back to the chat (the sub-windows stay open).
  const away = act !== head!.id;
  return (
    <span className="subtabs" onPointerDown={(e) => e.stopPropagation()}>
      {(away || leaving) && (
        <span className={`subtab subtab-back${away ? (entering ? " entering" : "") : " leaving"}`} onClick={() => send({ t: "window_select", session: session.id, window: head!.id })} title={t("subtabs.backHint")}>
          <Icon name="back" size={13} />
          {t("subtabs.back")}
        </span>
      )}
      {subs.map((x) => {
        const p = partsOf(x);
        const first = p[0];
        if (!first) return null;
        return (
          <span key={x.id} className={`subtab${x.id === act ? " on" : ""}`} onClick={() => send({ t: "window_select", session: session.id, window: x.id })} title={p.map((q) => q.label).join(" · ")}>
            <span className={`tab-part ic-${first.cls}`}>
              <Icon name={first.icon} size={13} />
              <span className="tab-name">{first.label}</span>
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
