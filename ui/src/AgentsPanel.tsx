// The sidebar's Agents list: every agent of every chat, grouped by what it is doing — waiting for
// the human first, then working, then idle — so one that is stuck in a folded project is still in
// sight. Working ones sit still under their heading, idle ones with a reply the human hasn't seen say so.
// The three groups always show, empty or not, so a change of state moves an agent and nothing
// else. It folds like Usage below it, remembered.
import { useEffect, useState } from "react";
import { send } from "./client";
import { t } from "./i18n";
import { Collapse } from "./Collapse";
import { Icon } from "./icons";
import { markSeen, seenBaseline, useSeen } from "./seen";
import { ago } from "./Usage";
import type { Chat, Member, State } from "./types";
import { Avatar, bgList, inBackground, isRunning, shownStatus } from "./WorkspaceView";

type Entry = { m: Member; panel: string; where: string };

const KEY = "recursion.agentsOpen";
const loadOpen = () => {
  try {
    return localStorage.getItem(KEY) !== "0";
  } catch {
    return true;
  }
};

export function AgentsPanel({ state, chats, roster }: { state: State; chats: Record<string, Chat[]>; roster: Record<string, Member[]> }) {
  const seen = useSeen();
  const [open, setOpen] = useState(loadOpen);
  // Keeps the idle agents' "3 分鐘前" current.
  const [, tick] = useState(0);
  useEffect(() => {
    if (!open) return;
    const id = window.setInterval(() => tick((n) => n + 1), 30000);
    return () => window.clearInterval(id);
  }, [open]);
  const toggle = () =>
    setOpen((v) => {
      try {
        localStorage.setItem(KEY, v ? "0" : "1");
      } catch {}
      return !v;
    });
  const all: Entry[] = state.sessions.flatMap((s) =>
    (chats[s.id] ?? []).flatMap((c) => (roster[c.panel] ?? []).map((m) => ({ m, panel: c.panel, where: `${s.name} › ${c.label}` }))),
  ).filter((e) => !(e.m.temp_run && shownStatus(e.m) === "idle")); // a run's idle temporary agent is about to leave
  // Replies from before this list first saw a chat aren't news.
  useEffect(() => {
    for (const e of all) seenBaseline(e.panel, e.m.replied ?? 0);
  }, [all.length]);
  if (!all.length) return null;

  // The latest first in each group: since it began to wait or to work, since it last replied.
  // These change only when a turn starts or ends, so streaming text doesn't move anyone.
  const latest = (key: (m: Member) => number | undefined) => (a: Entry, b: Entry) => (key(b.m) ?? 0) - (key(a.m) ?? 0);
  const waiting = all.filter((e) => e.m.status === "waiting_permission").sort(latest((m) => m.status_at));
  const running = all.filter((e) => isRunning(e.m)).sort(latest((m) => m.status_at));
  const idle = all.filter((e) => shownStatus(e.m) === "idle").sort(latest((m) => m.replied_at));
  const go = (e: Entry) => {
    send({ t: "panel_focus", panel: e.panel });
    markSeen(e.panel, e.m.replied ?? 0);
  };
  const row = (e: Entry, kind: "wait" | "run" | "idle") => {
    const fresh = kind === "idle" && (e.m.replied ?? 0) > (seen[e.panel] ?? Infinity);
    const bg = inBackground(e.m);
    return (
      <button key={`${e.panel}/${e.m.id}`} className="agents-row" onClick={() => go(e)} title={bg ? `@${e.m.alias} · ${e.where}\n\n${bgList(e.m)}` : `@${e.m.alias} · ${e.where}`}>
        <Avatar m={e.m} size={16} bg={bg} />
        <span className="agents-who">
          <b>
            @{e.m.alias}
            {e.m.temp_run && <span className="m-temp" title={t("run.tempHint")}>{t("run.tempTag")}</span>}
          </b>
          <span>{kind === "wait" && e.m.waiting_for ? `${e.where} · ${e.m.waiting_for}` : e.where}</span>
        </span>
        {kind === "wait" && <span className="agents-tag wait">{t("agents.approve")}</span>}
        {bg && <span className="bg-tag">{t("status.bgN", { n: e.m.bg_tasks!.length })}</span>}
        {kind === "wait" && !!e.m.status_at && <Elapsed since={e.m.status_at} />}
        {kind === "run" && !!(e.m.busy_at || e.m.status_at) && <Elapsed since={e.m.busy_at || e.m.status_at!} />}
        {kind === "idle" && !!e.m.replied_at && (
          <span className="agents-ago" title={new Date(e.m.replied_at).toLocaleString()}>
            {ago(e.m.replied_at)}
          </span>
        )}
        {fresh && <span className="agents-dot" title={t("agents.new")} />}
      </button>
    );
  };
  const group = (title: string, list: Entry[], kind: "wait" | "run" | "idle") => (
    <div className={`agents-grp ${kind}${list.length ? "" : " empty"}`}>
      <div className="agents-grp-head">
        {title}
        <span className="dim">{list.length}</span>
      </div>
      {list.map((e) => row(e, kind))}
    </div>
  );
  return (
    <section className="agents" aria-label={t("agents.title")}>
      <button className="agents-head" onClick={toggle} aria-expanded={open} title={open ? t("agents.collapse") : t("agents.expand")}>
        <Icon name="agents" size={14} /> {t("agents.title")}
        <span className="dim">{all.length}</span>
      </button>
      <Collapse open={open} className="agents-fold">
        <div className="agents-list">
          {group(t("agents.waiting"), waiting, "wait")}
          {group(t("agents.running"), running, "run")}
          {group(t("agents.idle"), idle, "idle")}
        </div>
      </Collapse>
    </section>
  );
}

/** How long an agent has been working, or waiting for approval: 0:42, 12:05, 1:03:20. Ticks each second. */
function Elapsed({ since }: { since: number }) {
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    const id = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(id);
  }, []);
  const s = Math.max(0, Math.floor((now - since) / 1000));
  const h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60), sec = String(s % 60).padStart(2, "0");
  return (
    <span className="agents-ago agents-elapsed" title={t("agents.since", { time: new Date(since).toLocaleTimeString() })}>
      {h ? `${h}:${String(m).padStart(2, "0")}:${sec}` : `${m}:${sec}`}
    </span>
  );
}
