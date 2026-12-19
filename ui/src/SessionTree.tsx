// Sidebar tree under each session: its windows, what each window holds, and how many agents each chat has.
import { overlay, viewerPath } from "./browsers";
import { askRecap } from "./recaps";
import { t } from "./i18n";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { accountName, requestAddAgent, requestChatSettings, send, useAllAccounts, useModels, useRoster, useSnapshot } from "./client";
import { Avatar, bgList, inBackground, isRunning, modelLabel, shownStatus, STATUS_LABEL } from "./WorkspaceView";
import { isHomePage, leaves, PERM_MODES, type Window as Win, type Doc, type Member, type Panel, type PanelKind, type Session, type State, type TermInfo } from "./types";
import { BrandMark, Icon, type IconName } from "./icons";
import { openAgentInfo } from "./AgentInfo";
import { effortsFor, openAgentSettings, saveAgent } from "./AgentSettings";
import { startSort } from "./sortDrag";
import { closeChecked } from "./closing";
import { kindGroups, windowGroups } from "./windowGroups";
import { setProjectView } from "./Project";

function k(n: number) {
  if (n >= 1e6) return `${+(n / 1e6).toFixed(n % 1e6 ? 1 : 0)}M`;
  if (n >= 1000) return `${Math.round(n / 1000)}K`;
  return String(n);
}

/** What it may do without asking, as an icon (its name and meaning on hover). */
function Mode({ m }: { m: Member }) {
  const p = PERM_MODES.find((x) => x.id === (m.mode ?? "edits"));
  return p ? (
    <span className="tree-mode" title={`${p.label}：${p.hint}`}>
      <Icon name={p.id} size={12} />
    </span>
  ) : null;
}

function ContextBar({ m }: { m: Member }) {
  const used = m.context_used ?? 0;
  const max = m.context_window ?? 0;
  const pct = max ? Math.min(1, used / max) : 0;
  const level = pct > 0.9 ? "hi" : pct > 0.7 ? "mid" : "lo";
  // Just compacted: an estimate ("約"), or not known yet (Codex doesn't say), until its next reply.
  const unknown = m.context_estimated && !used;
  const title = !max
    ? t("ctx.none")
    : unknown
      ? t("ctx.compacted")
      : t(m.context_estimated ? "ctx.estimated" : "ctx.title", { used: used.toLocaleString(), max: max.toLocaleString(), pct: Math.round(pct * 100) });
  return (
    <span className="ctx" title={title}>
      <span className="ctx-bar">
        <i className={`ctx-fill ${level}`} style={{ width: `${pct * 100}%` }} />
      </span>
      <span className="ctx-num">{!max ? "—" : unknown ? t("ctx.compactedShort") : `${m.context_estimated ? t("ctx.about") : ""}${k(used)}/${k(max)}`}</span>
    </span>
  );
}

/** How long a click on a name waits to see whether a second one makes it a double-click (a rename). */
export const DOUBLE_MS = 250;

function AgentRow({ m, panel }: { m: Member; panel: string }) {
  const acct = accountName(useAllAccounts(), m);
  const [menu, setMenu] = useState(false);
  const more = useRef<HTMLButtonElement>(null);
  const row = useRef<HTMLDivElement>(null);
  const [editing, setEditing] = useState(false);
  const status = shownStatus(m);
  const busy = status !== "idle";
  const bg = inBackground(m);
  const running = isRunning(m) && !bg;
  return (
    <div
      ref={row}
      className={`tree-agent st-${status}${busy ? " busy" : ""}`}
      // Right-click: the same menu as its ⋯ (at the row while it works and has none).
      onContextMenu={(e) => (e.preventDefault(), e.stopPropagation(), !editing && setMenu(true))}
      onClick={() => send({ t: "panel_focus", panel })}
      // Up or down among its chat's agents.
      onPointerDown={(e) => {
        const item = e.currentTarget;
        startSort(e, { item, axis: "y", items: () => [...item.parentElement!.querySelectorAll<HTMLElement>(":scope > .tree-agent")], onDrop: (to) => send({ t: "ws_move_agent", panel, member: m.id, to }) });
      }}
      title={bg ? bgList(m) : STATUS_LABEL[status]}
    >
      <Avatar m={m} size={16} running={running} bg={bg} title={bg ? bgList(m) : undefined} />
      <span className="tree-agent-main">
        <span className="tree-agent-name">
          {editing ? (
            <InlineEdit value={m.alias} prefix="@" onSave={(alias) => send({ t: "ws_rename_agent", panel, member: m.id, alias })} onDone={() => setEditing(false)} />
          ) : (
            <b onDoubleClick={(e) => (e.stopPropagation(), setEditing(true))} title={bg ? `${bgList(m)}\n\n${t("common.doubleClickRename")}` : t("common.doubleClickRename")}>
              @{m.alias}
            </b>
          )}
          {/* Working: its badge blinks. Between turns with background work running: a still ring,
              and how many. Waiting for the human says so: nothing moves then. */}
          {!editing && m.muted && (
            <span className="muted-tag" title={t("agent.mutedHint")}>
              <Icon name="muted" size={13} />
            </span>
          )}
          {!editing && m.temp_run && <span className="m-temp" title={t("run.tempHint")}>{t("run.tempTag")}</span>}
          {!editing && bg && <span className="bg-tag" title={bgList(m)}>{t("status.bgN", { n: m.bg_tasks!.length })}</span>}
          {!editing &&
            (m.status === "waiting_permission" ? (
              <span className="tree-agent-waiting" title={m.waiting_for ?? undefined}>
                {STATUS_LABEL.waiting_permission}
              </span>
            ) : (
              <span className="tree-agent-model" title={acct ? t("agent.account", { acct }) : undefined}>
                {modelLabel(m)}
                {acct && ` · ${acct}`}
              </span>
            ))}
          {!editing && <Mode m={m} />}
        </span>
        <ContextBar m={m} />
      </span>
      {!editing && busy && (
        <button
          className="tree-stop"
          aria-label={t("agent.stop", { alias: m.alias })}
          title={t("agent.stopHint", { alias: m.alias })}
          onClick={(e) => {
            e.stopPropagation();
            send({ t: "ws_stop_agent", panel, member: m.id });
          }}
        >
          <Icon name="stop" />
        </button>
      )}
      {/* Its menu, while it answers too: it can be muted then (it finishes that answer). */}
      {!editing && (
        <button
          ref={more}
          className="sess-more"
          aria-label={t("agent.menu", { alias: m.alias })}
          onClick={(e) => {
            e.stopPropagation();
            setMenu((v) => !v);
          }}
        >
          <Icon name="more" />
        </button>
      )}
      {menu && (
        <FloatMenu anchor={more.current ?? row.current} onClose={() => setMenu(false)}>
          <AgentMenuItems panel={panel} m={m} close={() => setMenu(false)} onRename={() => setEditing(true)} />
        </FloatMenu>
      )}
    </div>
  );
}

/** An agent's menu (its ⋯ in the sidebar, in the chat's box): info, settings, rename, compact,
 *  mute, effort, permissions, remove. */
export function AgentMenuItems({ panel, m, close, onRename }: { panel: string; m: Member; close: () => void; onRename?: () => void }) {
  return (
    <>
      <button onClick={() => (close(), openAgentInfo({ panel, member: m.id }))}>{t("info.open")}</button>
      <button onClick={() => (close(), openAgentSettings({ panel, member: m.id }))}>{t("agent.settings")}</button>
      {onRename && <button onClick={() => (close(), onRename())}>{t("common.rename")}</button>}
      <button disabled={!m.cli_session_id} title={t("agent.compactHint")} onClick={() => (close(), send({ t: "ws_compact", panel, member: m.id }))}>
        {t("agent.compact")}
      </button>
      <button title={m.muted ? undefined : t("agent.mutedHint")} onClick={() => (close(), send({ t: "ws_mute", panel, member: m.id, on: !m.muted }))}>
        {m.muted ? t("agent.unmute") : t("agent.mute")}
      </button>
      <div className="menu-sep" />
      {/* The built-in agent has no effort levels. */}
      {m.kind !== "acp" && <EffortMenu panel={panel} m={m} done={() => close()} />}
      <SubMenu label={t("perm.title")}>
        {PERM_MODES.map((p) => (
          <button key={p.id} className={`menu-check${(m.mode ?? "edits") === p.id ? " on" : ""}`} title={p.hint} onClick={() => (close(), saveAgent(panel, m, { mode: p.id }))}>
            <Icon name={p.id} size={13} /> {p.label}
          </button>
        ))}
      </SubMenu>
      <div className="menu-sep" />
      <button className="danger" onClick={() => (close(), send({ t: "ws_remove_agent", panel, member: m.id }))}>
        {t("agent.remove", { alias: m.alias })}
      </button>
    </>
  );
}

/** A chat's agents at hand: each one's row (its menu, stop, context), beside what opened it
 *  (`right`: the sidebar's count) or under it (the chat's own head). */
export function AgentsPop({ anchor, panel, members, side, onClose }: { anchor: HTMLElement; panel: string; members: Member[]; side: "right" | "below"; onClose: () => void }) {
  const close = useRef(onClose);
  close.current = onClose;
  useEffect(() => {
    const restore = overlay();
    // An agent's own menu (a .float-menu) opens from in here: a click in it isn't one away.
    const away = (e: Event) => {
      const el = e.target as HTMLElement;
      if (!el.closest?.(".agents-pop, .float-menu") && !anchor.contains(el)) close.current();
    };
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && (e.stopPropagation(), close.current());
    window.addEventListener("mousedown", away, true);
    window.addEventListener("keydown", onKey, true);
    return () => {
      window.removeEventListener("mousedown", away, true);
      window.removeEventListener("keydown", onKey, true);
      restore();
    };
  }, [anchor]);
  // Placed once from where it was opened, kept on screen; its agents' updates don't move it.
  const box = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const el = box.current!;
    const r = anchor.getBoundingClientRect();
    const x = side === "right" ? r.right + 8 : r.left, y = side === "right" ? r.top - 8 : r.bottom + 6;
    el.style.left = `${Math.max(8, Math.min(x, window.innerWidth - el.offsetWidth - 8))}px`;
    el.style.top = `${Math.max(8, Math.min(y, window.innerHeight - el.offsetHeight - 8))}px`;
  }, [anchor, side]);
  return createPortal(
    <div className="agents-pop" ref={box} onClick={(e) => e.stopPropagation()}>
      {members.map((m) => (
        <AgentRow key={m.id} m={m} panel={panel} />
      ))}
    </div>,
    document.body,
  );
}

/** How a chat's agent is doing, in words: nothing when idle. */
export function agentState(m: Member) {
  if (inBackground(m)) return t("status.bgN", { n: m.bg_tasks!.length });
  const st = shownStatus(m);
  return st === "idle" ? "" : STATUS_LABEL[st];
}

/** A chat's agents in the sidebar: how many, its color the busiest one's state (waiting for you,
 *  working, background work), a red dot when one's context is past 80%. A click lists them beside it. */
function AgentCount({ panel, members }: { panel: string; members: Member[] }) {
  const [open, setOpen] = useState(false);
  const el = useRef<HTMLButtonElement>(null);
  const waiting = members.some((m) => m.status === "waiting_permission");
  const working = members.some((m) => shownStatus(m) !== "idle" && !inBackground(m));
  const bg = members.some(inBackground);
  const full = members.some((m) => !!m.context_window && (m.context_used ?? 0) / m.context_window >= 0.8);
  const title = members
    .map((m) => {
      const pct = m.context_window ? Math.round(((m.context_used ?? 0) / m.context_window) * 100) : 0;
      return [`@${m.alias}`, modelLabel(m), agentState(m) || STATUS_LABEL.idle, pct >= 80 ? `${pct}%` : ""].filter(Boolean).join(" · ");
    })
    .join("\n");
  return (
    <>
      <button
        ref={el}
        className={`agent-count${waiting ? " wait" : working ? " work" : bg ? " bg" : ""}${open ? " on" : ""}`}
        title={title}
        aria-label={t("agent.countN", { n: members.length })}
        onPointerDown={(e) => e.stopPropagation()}
        onClick={(e) => (e.stopPropagation(), setOpen((v) => !v))}
      >
        {members.length}
        {full && <i className="agent-count-full" />}
      </button>
      {open && el.current && <AgentsPop anchor={el.current} panel={panel} members={members} side="right" onClose={() => setOpen(false)} />}
    </>
  );
}

/** Text field that replaces a name in place: Enter or leaving it saves, Esc cancels. */
export function InlineEdit({ value, prefix, onSave, onDone }: { value: string; prefix?: string; onSave: (v: string) => void; onDone: () => void }) {
  // Opening it can switch windows, and the terminal or chat box there grabs the focus a moment
  // later; that blur must not count as "done", so take the focus back while the edit is fresh.
  const opened = useRef(performance.now());
  const closed = useRef(false);
  const finish = (v: string | null) => {
    if (closed.current) return;
    closed.current = true;
    if (v !== null && v.trim() && v.trim() !== value) onSave(v.trim());
    onDone();
  };
  return (
    <span className="tree-edit-wrap" onClick={(e) => e.stopPropagation()} onDoubleClick={(e) => e.stopPropagation()}>
      {prefix}
      <input
        autoFocus
        className="tree-edit"
        defaultValue={value}
        onFocus={(e) => e.currentTarget.select()}
        onBlur={(e) => {
          if (closed.current) return;
          if (performance.now() - opened.current < 600) {
            const el = e.currentTarget;
            setTimeout(() => el.isConnected && el.focus());
            return;
          }
          finish(e.currentTarget.value);
        }}
        onKeyDown={(e) => {
          if (e.key === "Enter") finish(e.currentTarget.value);
          if (e.key === "Escape") finish(null);
        }}
      />
    </span>
  );
}

const ICON: Record<PanelKind, IconName> = { terminal: "terminal", workspace: "chat", browser: "browser", welcome: "welcome", dashboard: "usage", knowledge: "knowledge", automation: "todoList" };

function host(url: string) {
  try {
    return new URL(url).host || url;
  } catch {
    return url;
  }
}

/** Unnamed panels are numbered by kind across their session: Chat 1, Chat 2, Terminal 1… */
export function panelNumbers(session: Session, panels: State["panels"]) {
  const nth = new Map<string, number>();
  const seen: Record<string, number> = {};
  for (const w of session.windows)
    for (const id of leaves(w.root)) {
      const p = panels[id];
      if (p) nth.set(id, (seen[p.kind] = (seen[p.kind] ?? 0) + 1));
    }
  return nth;
}

/** Icon, name and detail of one panel, the same in the tree, the tabs and the panel's header.
 * `n`: its number among the session's panels of its kind, for the default name ("Chat 2"). */
export function describe(p: Panel, n: number, docs: Doc[], terms: Record<string, TermInfo>) {
  const named = (kind: string) => p.title || `${t(kind)} ${n}`;
  if (p.kind === "terminal") return { icon: ICON.terminal, cls: "terminal", label: named("kind.terminal"), detail: terms[p.id]?.fg ?? "shell" };
  if (p.kind === "workspace") return { icon: ICON.workspace, cls: "workspace", label: named("kind.workspace"), detail: "" };
  if (p.kind === "welcome") return { icon: ICON.welcome, cls: "home-page", label: t("kind.welcome"), detail: "" };
  if (p.kind === "dashboard") return { icon: ICON.dashboard, cls: "home-page", label: t("kind.dashboard"), detail: "" };
  if (p.kind === "knowledge") return { icon: ICON.knowledge, cls: "home-page", label: t("kind.knowledge"), detail: "" };
  if (p.kind === "automation") return { icon: ICON.automation, cls: "home-page", label: t("kind.automation"), detail: "" };
  if (p.url?.startsWith("settings:")) return { icon: "settings" as IconName, cls: "browser", label: p.title || t("sw.title"), detail: "" };
  if (p.url?.startsWith("doc:")) {
    const d = docs.find((x) => x.id === p.url!.slice(4));
    // Named after the document it shows (unless renamed): "Document 1" says nothing.
    if (d) return { icon: "doc" as IconName, cls: "browser", label: p.title || d.title, detail: "" };
    return { icon: "doc" as IconName, cls: "browser", label: named("kind.doc"), detail: t("common.deleted") };
  }
  const file = viewerPath(p.url);
  // Named after the file it shows (unless renamed), its folder beside: "File 1" says nothing.
  if (file !== null) {
    const cut = file.lastIndexOf("/");
    return { icon: "file" as IconName, cls: "browser", label: p.title || file.slice(cut + 1) || named("kind.file"), detail: cut > 0 ? file.slice(0, cut) : "" };
  }
  return { icon: ICON.browser, cls: "browser", label: named("kind.browser"), detail: p.url ? host(p.url) : t("browser.newTab") };
}

/** A ⋯ button's menu, drawn above everything at the button (not inside the scrolling sidebar,
 * which would cut it off near its bottom) and opening upward when there is no room below. */
export function FloatMenu({ anchor, onClose, children, className, stay }: { anchor: HTMLElement | null; onClose: () => void; children: React.ReactNode; className?: string; /** Stays open when the pointer leaves it (a pop-over to browse, not a menu). */ stay?: boolean }) {
  const close = useRef(onClose);
  close.current = onClose;
  useEffect(() => {
    const restore = overlay();
    const away = (e: Event) => {
      const el = e.target as HTMLElement;
      if (!el.closest?.(".float-menu") && !anchor?.contains(el)) close.current();
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") (e.stopPropagation(), close.current());
    };
    window.addEventListener("mousedown", away, true);
    window.addEventListener("keydown", onKey, true);
    window.addEventListener("blur", close.current);
    return () => {
      window.removeEventListener("mousedown", away, true);
      window.removeEventListener("keydown", onKey, true);
      window.removeEventListener("blur", close.current);
      restore();
    };
  }, [anchor]);
  if (!anchor) return null;
  const r = anchor.getBoundingClientRect();
  return createPortal(
    <div
      className={`menu float-menu${className ? ` ${className}` : ""}`}
      style={{ top: r.bottom + 4, right: window.innerWidth - r.right }}
      ref={(el) => {
        if (!el) return;
        if (r.bottom + 4 + el.offsetHeight > window.innerHeight - 8) el.style.top = `${Math.max(8, r.top - 4 - el.offsetHeight)}px`;
        // Wider than the room left of its button: keep it inside the window.
        if (el.getBoundingClientRect().left < 8) (el.style.right = "auto"), (el.style.left = "8px");
      }}
      onClick={(e) => e.stopPropagation()}
      onContextMenu={(e) => e.preventDefault()}
      onMouseLeave={() => !stay && close.current()}
    >
      {children}
    </div>,
    document.body,
  );
}

/** A panel's menu: the same from its ⋯, from a right-click on its sidebar row, and on its tab. */
function PanelMenuItems({ p, close, onRename }: { p: Panel; close: () => void; onRename: () => void }) {
  const members = useRoster(p.id)[p.id] ?? [];
  const agents = members.length;
  // Compacting all: the agents free and with a conversation; the busy ones are left as they are.
  const compactable = members.filter((m) => m.status === "idle" && m.cli_session_id);
  const working = members.filter((m) => m.status !== "idle");
  const busy = working.length ? t("recap.busyHint", { who: working.map((m) => "@" + m.alias).join(" ") }) : "";
  const { state } = useSnapshot();
  const session = state?.sessions.find((s) => s.windows.some((w) => leaves(w.root).includes(p.id)));
  const win = session?.windows.find((w) => leaves(w.root).includes(p.id));
  const inSplit = !!win && leaves(win.root).length > 1;
  const isSub = !!session && !!win && !inSplit && windowGroups(session.windows, state!.panels).owner.has(win.id);
  return (
    <>
      {p.kind === "workspace" && <button onClick={() => (close(), requestAddAgent(p.id))}>{t("agent.addToChat")}</button>}
      {p.kind === "workspace" && <button onClick={() => (close(), requestChatSettings(p.id))}>{t("scope.chat")}…</button>}
      {!isHomePage(p.kind) && <button onClick={() => (close(), onRename())}>{t("common.rename")}</button>}
      {/* Put the chat away so far as a recap (#55), with or without every agent compacting too:
          the chat comes to the front, where the dialog shows. */}
      {p.kind === "workspace" && (
        <>
          <div className="menu-sep" />
          <button disabled={!!busy} title={busy || t("recap.chatHint")} onClick={() => (close(), send({ t: "panel_focus", panel: p.id }), askRecap(p.id, undefined, false))}>
            {t("recap.chat")}
          </button>
          <button disabled={!compactable.length} title={t("chat.compactAllHint")} onClick={() => (close(), compactable.forEach((m) => send({ t: "ws_compact", panel: p.id, member: m.id })))}>
            {t("chat.compactAll")}
          </button>
          <button disabled={!agents || members.every((m) => m.muted)} title={t("agent.mutedHint")} onClick={() => (close(), send({ t: "ws_mute", panel: p.id, on: true }))}>
            {t("chat.muteAll")}
          </button>
          <button disabled={!members.some((m) => m.muted)} onClick={() => (close(), send({ t: "ws_mute", panel: p.id, on: false }))}>
            {t("chat.unmuteAll")}
          </button>
          <div className="menu-sep" />
        </>
      )}
      {/* Out of a split, or a chat's sub-window: a window of its own (never a sub-window: those are opened out of a chat). */}
      {(inSplit || isSub) && (
        <>
          <button onClick={() => (close(), send(inSplit ? { t: "panel_to_window", panel: p.id, window: null } : { t: "panel_detach", panel: p.id }))}>{t("panel.toWindow")}</button>
          <div className="menu-sep" />
        </>
      )}
      {/* They can come back from the recently closed list. */}
      {p.kind === "workspace" && (
        <button className="danger" disabled={!agents} onClick={() => (close(), send({ t: "ws_remove_all_agents", panel: p.id }))}>
          {t("chat.removeAll")}
        </button>
      )}
      <button className="danger" onClick={() => closeChecked(`panel:${p.id}`, [p.id], () => (close(), send({ t: "panel_close", panel: p.id })))}>
        {t("common.close")}
      </button>
    </>
  );
}

/** That menu where the pointer was right-clicked (above native browser panels too). */
export function PanelContextMenu({ p, at, onRename, onClose }: { p: Panel; at: { x: number; y: number }; onRename: () => void; onClose: () => void }) {
  const close = useRef(onClose);
  close.current = onClose;
  useEffect(() => {
    const restore = overlay();
    const away = (e: Event) => {
      if (!(e.target as HTMLElement).closest?.(".ctx-menu")) close.current();
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") (e.stopPropagation(), close.current());
    };
    window.addEventListener("mousedown", away, true);
    window.addEventListener("keydown", onKey, true);
    window.addEventListener("blur", close.current);
    return () => {
      window.removeEventListener("mousedown", away, true);
      window.removeEventListener("keydown", onKey, true);
      window.removeEventListener("blur", close.current);
      restore();
    };
  }, []);
  return createPortal(
    <div
      className="menu ctx-menu"
      role="menu"
      style={{ left: at.x, top: at.y }}
      ref={(el) => {
        if (!el) return;
        el.style.left = `${Math.max(8, Math.min(at.x, window.innerWidth - el.offsetWidth - 8))}px`;
        el.style.top = `${Math.max(8, Math.min(at.y, window.innerHeight - el.offsetHeight - 8))}px`;
      }}
      onClick={(e) => e.stopPropagation()}
      onContextMenu={(e) => e.preventDefault()}
    >
      <PanelMenuItems p={p} close={onClose} onRename={onRename} />
    </div>,
    document.body,
  );
}

function PanelRow({
  p,
  n,
  shown,
  docs,
  terms,
  members,
  onDrag,
  split,
}: {
  p: Panel;
  n: number;
  /** It is the panel on screen. */
  shown: boolean;
  docs: Doc[];
  terms: Record<string, TermInfo>;
  members: Member[];
  /** Pressed on its row: maybe the start of a drag (see SessionTree). */
  onDrag: (e: React.PointerEvent, item: HTMLElement) => void;
  /** The row stands for a split window it leads: marked with a small ◫. */
  split?: boolean;
}) {
  const d = describe(p, n, docs, terms);
  const [editing, setEditing] = useState(false);
  const [at, setAt] = useState<{ x: number; y: number } | null>(null);
  // A click on the name waits a moment: the first of a double-click (renaming) must not show it.
  const pending = useRef(0);
  const show = () => send({ t: "panel_focus", panel: p.id });
  return (
    <div className="tree-item">
      {at && <PanelContextMenu p={p} at={at} onRename={() => setEditing(true)} onClose={() => setAt(null)} />}
      <div
        className={`tree-row${shown ? " on" : ""}${members.length ? " has-agents" : ""}`}
        onPointerDown={(e) => !editing && onDrag(e, e.currentTarget.parentElement!)}
        onClick={(e) => {
          clearTimeout(pending.current);
          if (!isHomePage(p.kind) && (e.target as HTMLElement).closest(".tree-name")) pending.current = window.setTimeout(show, DOUBLE_MS);
          else show();
        }}
        onContextMenu={(e) => (e.preventDefault(), setAt({ x: e.clientX, y: e.clientY }))}
      >
        <span className="sess-fold-space tree-fold" />
        <span className={`tree-ic ic-${d.cls}`}><Icon name={d.icon} size={16} /></span>
        {editing ? (
          <InlineEdit value={d.label} onSave={(name) => send({ t: "panel_rename", panel: p.id, name })} onDone={() => setEditing(false)} />
        ) : (
          <span className="tree-label" title={`${d.label}${d.detail ? ` · ${d.detail}` : ""}（${t("common.doubleClickRename")}）`}>
            {/* The name only: a double-click on what follows it (" · bash") isn't one on the name. */}
            <span className="tree-name" onDoubleClick={(e) => (e.stopPropagation(), clearTimeout(pending.current), !isHomePage(p.kind) && setEditing(true))}>
              {d.label}
            </span>
            {d.detail && <span className="tree-detail"> · {d.detail}</span>}
            {split && <Icon name="splitRight" size={11} className="split-mark" />}
          </span>
        )}
        {!editing && members.length > 0 && <AgentCount panel={p.id} members={members} />}
        {!editing && (
          <RowMenu label={t("common.more")}>
            {(close) => <PanelMenuItems p={p} close={close} onRename={() => setEditing(true)} />}
          </RowMenu>
        )}
      </div>
    </div>
  );
}

/** A menu item that opens its own menu beside it, on hover or click (inside the menu, so moving
 *  into it doesn't close the menu). It opens upward when there is no room below. */
function SubMenu({ label, children }: { label: string; children: React.ReactNode }) {
  const [open, setOpen] = useState(false);
  return (
    <div className="submenu-wrap" onMouseEnter={() => setOpen(true)} onMouseLeave={() => setOpen(false)}>
      <button className={`submenu-btn${open ? " on" : ""}`} onClick={() => setOpen(true)} aria-expanded={open}>
        {label}
        <Icon name="expand" size={13} />
      </button>
      {open && (
        <div
          className="menu submenu"
          ref={(el) => {
            if (el && el.getBoundingClientRect().bottom > window.innerHeight - 8) el.classList.add("up");
          }}
        >
          {children}
        </div>
      )}
    </div>
  );
}

/** An agent's effort, from its menu: the levels its model takes, its default one marked. */
function EffortMenu({ panel, m, done }: { panel: string; m: Member; done: () => void }) {
  const list = useModels(m.kind);
  const { efforts, def } = effortsFor(m, list.models, m.model ?? "");
  if (!list.loading && !efforts.length) return null;
  const shown = m.effort || def;
  return (
    <SubMenu label={t("agent.effort")}>
      {list.loading && <span className="menu-label">{t("agent.modelsLoading", { kind: m.kind === "claude" ? "Claude" : "Codex" })}</span>}
      {efforts.map((e) => (
        // The default level picks "default": it follows the CLI if that changes.
        <button key={e} className={`menu-check effort-item${shown === e ? " on" : ""}`} onClick={() => (done(), saveAgent(panel, m, { effort: e === def ? null : e }))}>
          {e}
          {e === def && <span className="effort-def">{t("agent.defaultEffort")}</span>}
        </button>
      ))}
    </SubMenu>
  );
}

/** One window (a tab): its panels. The one on screen (of the session on screen: every session has an
 * active window) is lit as a whole. Windows have no names or menu here: their panels do. */
function WindowGroup({ on, top, chat, children }: { on: boolean; top?: boolean; chat?: boolean; children: React.ReactNode }) {
  return <div className={`tree-win${on ? " on" : ""}${top ? " tree-top" : ""}${chat ? "" : " no-chat"}`}>{children}</div>;
}

function loadSet(key: string): Set<string> {
  try {
    return new Set(JSON.parse(localStorage.getItem(key) ?? "[]"));
  } catch {
    return new Set();
  }
}

function saveToggled(key: string, id: string, add: boolean) {
  const set = loadSet(key);
  if (add) set.add(id);
  else set.delete(id);
  try {
    localStorage.setItem(key, JSON.stringify([...set]));
  } catch {}
}

const OPEN_KINDS_KEY = "recursion.openKinds";

/** A project's windows of one kind, once there are several: one row "Terminal" that folds them,
 * moved by dragging it, its ⋯ closing them all. Folded until opened; folded, it is lit while the
 * window on screen is in it. `id` is session:kind. */
/** The chats frozen while the project has a project agent: one group, folded at first. */
function FrozenGroup({ id, n, children }: { id: string; n: number; children: React.ReactNode }) {
  const key = `frozen:${id}`;
  const [open, setOpen] = useState(() => loadSet(OPEN_KINDS_KEY).has(key));
  const toggle = () => {
    saveToggled(OPEN_KINDS_KEY, key, !open);
    setOpen(!open);
  };
  return (
    <div className="tree-kind tree-top pm-frozen-group">
      <div className="tree-row tree-kind-head" role="button" aria-expanded={open} onClick={toggle}>
        <span className={`sess-fold tree-fold${open ? "" : " closed"}`}>
          <Icon name="expand" size={12} />
        </span>
        <span className="tree-ic"><Icon name="lock" size={14} /></span>
        <span className="tree-label">{t("pm.frozenGroup")}</span>
        <span className="tree-count">{n}</span>
      </div>
      {open && <div className="tree-kind-list">{children}</div>}
    </div>
  );
}

function KindGroup({ id, kind, wins, here, onDrag, children }: { id: string; kind: PanelKind; wins: Win[]; here: boolean; onDrag: (e: React.PointerEvent, item: HTMLElement) => void; children: React.ReactNode }) {
  const [open, setOpen] = useState(() => loadSet(OPEN_KINDS_KEY).has(id));
  const toggle = () => {
    saveToggled(OPEN_KINDS_KEY, id, !open);
    setOpen(!open);
  };
  const closeAll = () => {
    const panels = wins.flatMap((w) => leaves(w.root));
    closeChecked(`kind:${id}`, panels, () => wins.forEach((w) => send({ t: "window_close", session: id.slice(0, id.indexOf(":")), window: w.id })));
  };
  return (
    <div className={`tree-kind tree-top${here && !open ? " on" : ""}${kind === "workspace" ? "" : " no-chat"}`}>
      <div className="tree-row tree-kind-head" role="button" aria-expanded={open} onClick={toggle} onPointerDown={(e) => onDrag(e, e.currentTarget.parentElement!)}>
        <span className={`sess-fold tree-fold${open ? "" : " closed"}`}>
          <Icon name="expand" size={12} />
        </span>
        <span className={`tree-ic ic-${kind}`}>
          <Icon name={ICON[kind as keyof typeof ICON] ?? ICON.browser} size={16} />
        </span>
        <span className="tree-label">{t(`kind.${kind}`)}</span>
        <span onPointerDown={(e) => e.stopPropagation()} onClick={(e) => e.stopPropagation()}>
          <RowMenu label={t("common.more")}>
            {(close) => (
              <button onClick={() => (close(), closeAll())}>
                {t("tree.closeAll")}
              </button>
            )}
          </RowMenu>
        </span>
      </div>
      {open && <div className="tree-kind-list">{children}</div>}
    </div>
  );
}

/** "⋯" at the end of a row, opening the menu `children` draws (given a way to close it). */
function RowMenu({ label, children }: { label: string; children: (close: () => void) => React.ReactNode }) {
  const [open, setOpen] = useState(false);
  const more = useRef<HTMLButtonElement>(null);
  return (
    <span className="tree-menu-wrap">
      <button
        ref={more}
        className="sess-more tree-more"
        aria-label={label}
        onClick={(e) => {
          e.stopPropagation();
          setOpen((v) => !v);
        }}
        onDoubleClick={(e) => e.stopPropagation()}
      >
        <Icon name="more" />
      </button>
      {open && (
        <FloatMenu anchor={more.current} onClose={() => setOpen(false)}>
          {children(() => setOpen(false))}
        </FloatMenu>
      )}
    </span>
  );
}

/** Session → windows → panels (with their kind); a chat says how many agents it has. */
export function SessionTree({ session, state, terms, roster }: { session: Session; state: State; terms: Record<string, TermInfo>; roster: Record<string, Member[]> }) {
  const docs = session.docs ?? [];
  const nth = panelNumbers(session, state.panels);
  // Home's pages keep their places at the top, Welcome then the Dashboard: open, their window;
  // closed, a row that opens them again. They don't move.
  const pageOf = (w: Win) => {
    const kind = state.panels[w.focus]?.kind;
    return kind === "welcome" || kind === "dashboard" || kind === "knowledge" || kind === "automation" ? kind : null;
  };
  const pages = session.home ? (["welcome", "dashboard", "knowledge", "automation"] as const) : [];
  const all = session.windows.filter((w) => !session.home || !pageOf(w));
  // A window opened out of a chat (a doc, page, file or terminal) is that chat's sub-window: not listed.
  const { owner, under } = windowGroups(all, state.panels);
  const rest = all.filter((w) => !owner.has(w.id));
  const { kindOf, crowded } = kindGroups(rest, state.panels, under);
  // The rows at the top of the list, in order, each with the windows it stands for (a kind's group:
  // all of its; a chat: its own and its sub-windows'). They go up and down as one.
  const tops: Win[][] = [];
  for (const w of rest) {
    const kind = kindOf(w);
    if (kind && crowded.has(kind)) {
      if (rest.find((x) => kindOf(x) === kind) === w) tops.push(rest.filter((x) => kindOf(x) === kind));
    } else tops.push([w, ...(under.get(w.id) ?? [])]);
  }
  const topOf = (id: string) => tops.findIndex((ws) => ws.some((x) => x.id === id));
  // Project mode: which window is the project agent's chat, which chats are frozen, its workers.
  const agentChat = session.agent?.chat;
  const isChat = (w: Win) => leaves(w.root).some((id) => state.panels[id]?.kind === "workspace");
  const agentWin = agentChat ? rest.find((w) => leaves(w.root).includes(agentChat)) : undefined;
  const frozenWins = agentChat ? rest.filter((w) => w !== agentWin && isChat(w)) : [];
  const workers = agentChat ? (roster[agentChat] ?? []).filter((m) => m.temp_task) : [];
  const openWorker = (m: Member) => {
    if (!agentWin || !agentChat) return;
    send({ t: "session_select", session: session.id });
    send({ t: "window_select", session: session.id, window: agentWin.id });
    send({ t: "panel_focus", panel: agentChat });
    // Its plan is the one it was added for; the channel opens on its task.
    if (m.temp_run && m.temp_task) setProjectView(agentChat, { view: "channel", list: m.temp_run, task: m.temp_task });
  };
  const dragTop = (from: number) => (e: React.PointerEvent, item: HTMLElement) =>
    startSort(e, {
      item,
      axis: "y",
      items: () => [...item.parentElement!.querySelectorAll<HTMLElement>(":scope > .tree-top")],
      onDrop: (to) => {
        const order = [...tops];
        const [moved] = order.splice(from, 1);
        order.splice(to, 0, moved);
        // The whole order, Home's pages first; each window put at its place in turn.
        const ids = [...session.windows.filter((w) => !rest.includes(w) && !owner.has(w.id)), ...order.flat()].map((w) => w.id);
        for (const w of session.windows) if (!ids.includes(w.id)) ids.push(w.id);
        ids.forEach((id, i) => send({ t: "window_move", session: session.id, window: id, to: i }));
      },
    });
  return (
    <div className="tree">
      {/* Home's pages: a box of its own that scrolls once there are more of them, the projects below stay put. */}
      {pages.length > 0 && <div className="tree-homepages">
      {pages.map((kind) => {
        const w = session.windows.find((x) => pageOf(x) === kind);
        return w ? (
          windowRow(w)
        ) : (
          <button key={kind} className="tree-row tree-page-shortcut" onClick={() => send({ t: "home_page", kind })}>
            <span className="sess-fold-space tree-fold" />
            <span className="tree-ic ic-home-page"><Icon name={ICON[kind]} size={16} /></span>
            <span className="tree-label">{t(`kind.${kind}`)}</span>
          </button>
        );
      })}
      </div>}
      {!session.home && !rest.some((w) => leaves(w.root).some((id) => state.panels[id]?.kind === "workspace")) && (
        <button className="tree-row tree-new-chat" onClick={() => (send({ t: "session_select", session: session.id }), send({ t: "window_create", session: session.id, kind: "workspace" }))}>
          <Icon name="add" size={14} /> {t("side.newChat")}
        </button>
      )}
      {/* Project mode: the project agent's chat first, its workers under it; the frozen chats folded into one group. */}
      {agentWin && windowRow(agentWin)}
      {agentWin && workers.length > 0 && (
        <div className="pm-side-workers">
          {workers.map((m) => (
            <button key={m.id} className="tree-row pm-side-worker" onClick={() => openWorker(m)}>
              <span className={`pm-dot ${m.status === "idle" ? "" : "ok"}`} />
              <span className="tree-label">{m.alias}</span>
              <BrandMark kind={m.kind} size={12} />
            </button>
          ))}
        </div>
      )}
      {frozenWins.length > 0 && (
        <FrozenGroup id={session.id} n={frozenWins.length}>
          {frozenWins.map((w) => windowRow(w, true))}
        </FrozenGroup>
      )}
      {rest.filter((w) => w !== agentWin && !frozenWins.includes(w)).map((w) => {
        const kind = kindOf(w);
        if (!kind || !crowded.has(kind)) return windowRow(w);
        if (rest.find((x) => kindOf(x) === kind) !== w) return null;
        const wins = rest.filter((x) => kindOf(x) === kind);
        const here = session.id === state.active_session && wins.some((x) => x.id === session.active_window);
        return (
          <KindGroup key={`kind-${kind}`} id={`${session.id}:${kind}`} kind={kind} wins={wins} here={here} onDrag={dragTop(topOf(w.id))}>
            {wins.map((x) => windowRow(x, true))}
          </KindGroup>
        );
      })}
    </div>
  );

  function windowRow(w: Win, grouped = false) {
        const ids = leaves(w.root);
        const solo = ids.length === 1;
        const page = session.home && pageOf(w);
        const dragPanel = (id: string) => (e: React.PointerEvent, item: HTMLElement) => {
          // In a kind's group the rows aren't in the project's window order, so they don't move.
          if (page || grouped) return;
          if (solo) return dragTop(topOf(w.id))(e, item.closest<HTMLElement>(".tree-top")!);
          if (ids.some((x) => !state.panels[x])) return;
          startSort(e, {
            item,
            axis: "y",
            items: () => [...item.parentElement!.querySelectorAll<HTMLElement>(":scope > .tree-item")],
            onDrop: (to) => {
              const order = ids.filter((x) => x !== id);
              order.splice(to, 0, id);
              send({ t: "panel_order", window: w.id, panels: order });
            },
          });
        };
        // A chat's sub-windows (what was opened out of it in a window of its own) aren't listed here:
        // they ride in the bar under the tabs. With one on screen, the chat's row is lit.
        const sub = session.id === state.active_session && (under.get(w.id) ?? []).some((x) => x.id === session.active_window);
        const on = (session.id === state.active_session && w.id === session.active_window) || sub;
        const rows = ids
          .filter((id) => state.panels[id])
          .map((id) => (
            <PanelRow key={id} p={state.panels[id]} n={nth.get(id) ?? 1} shown={on && w.focus === id} docs={docs} terms={terms} members={roster[id] ?? []} onDrag={dragPanel(id)} />
          ));
        const chat = ids.some((id) => state.panels[id]?.kind === "workspace");
        if (page || solo) return (
          <WindowGroup key={w.id} on={on} top={!page && !grouped} chat={chat}>
            {rows}
          </WindowGroup>
        );
        // A split window: one row, its chat (else the panel in focus) with a small ◫; its panels are on
        // screen once it is, so they aren't listed.
        const live = ids.filter((id) => state.panels[id]);
        const lead = live.find((id) => state.panels[id].kind === "workspace") ?? (live.includes(w.focus) ? w.focus : live[0]);
        return (
          <WindowGroup key={w.id} on={on} top={!grouped} chat={chat}>
            {lead && <PanelRow key={lead} p={state.panels[lead]} n={nth.get(lead) ?? 1} shown={on} docs={docs} terms={terms} members={roster[lead] ?? []} split onDrag={grouped ? () => {} : (e, item) => dragTop(topOf(w.id))(e, item.closest<HTMLElement>(".tree-top")!)} />}
          </WindowGroup>
        );
  }
}
