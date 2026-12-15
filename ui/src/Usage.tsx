// Sidebar footer: each account's 5-hour and weekly limits. Folds to one line; remembers which.
import { t, useLang } from "./i18n";
import { useEffect, useRef, useState } from "react";
import { send, useAccounts } from "./client";
import { openSettings } from "./Settings";
import type { Account } from "./types";
import { Collapse } from "./Collapse";
import { BrandMark, Icon } from "./icons";
import { sameLogin } from "./Setup";

const KEY = "recursion.usageOpen";
const WINDOWS: [string, string][] = [
  ["five_hour", "usage.5h"],
  ["seven_day", "usage.7d"],
];
const KIND = { claude: "Claude", codex: "Codex", acp: "ACP" };

export const level = (v: number) => (v > 0.9 ? "hi" : v > 0.7 ? "mid" : "lo");

/** How long until a window resets ("2 小時"), from a reset time in seconds. */
export function resetIn(at?: number) {
  if (!at) return "";
  const m = Math.round((at * 1000 - Date.now()) / 60000);
  if (m <= 0) return "";
  if (m < 60) return t("time.min", { n: m });
  const h = Math.round(m / 60);
  return h < 48 ? t("time.hour", { n: h }) : t("time.day", { n: Math.round(h / 24) });
}

/** When a window resets, for the usage panel: "38 分後" / "4 小時 12 分後" within a day, else "週五 14:00".
 *  Past it (numbers not read again since): "已重置". */
export function resetWhen(at: number | undefined, lang: string) {
  if (!at) return "";
  const m = Math.round((at * 1000 - Date.now()) / 60000);
  if (m <= 0) return t("usage.resetDone");
  if (m < 60) return t("usage.inM", { m });
  if (m < 24 * 60) return t("usage.inHm", { h: Math.floor(m / 60), m: m % 60 });
  return new Date(at * 1000).toLocaleString(lang, { weekday: "short", hour: "2-digit", minute: "2-digit", hour12: false });
}

/** A ring filled to `v` (0..1), its percent in the middle. */
function Ring({ v, size = 38 }: { v: number; size?: number }) {
  const r = size / 2 - 3;
  const c = 2 * Math.PI * r;
  return (
    <span className={`usage-ring ${level(v)}`} style={{ width: size, height: size }}>
      <svg width={size} height={size} viewBox={`0 0 ${size} ${size}`}>
        <circle cx={size / 2} cy={size / 2} r={r} className="usage-ring-track" />
        <circle cx={size / 2} cy={size / 2} r={r} className="usage-ring-fill" strokeDasharray={`${c * v} ${c}`} />
      </svg>
      <span className="usage-ring-num">{Math.round(v * 100)}%</span>
    </span>
  );
}

/** "3 分鐘前": when an account's numbers were last read. */
export function ago(ms: number) {
  const m = Math.floor((Date.now() - ms) / 60000);
  if (m < 1) return t("time.justNow");
  if (m < 60) return t("time.minAgo", { n: m });
  const h = Math.floor(m / 60);
  return h < 24 ? t("time.hourAgo", { n: h }) : t("time.dayAgo", { n: Math.floor(h / 24) });
}

/** "Claude · name": one login can be on both Claude and Codex, so the name alone is not enough. */
export const label = (a: Account) => `${KIND[a.kind]} · ${a.name || a.email || ""}`;
const hasData = (a: Account) => WINDOWS.some(([k]) => a.usage[k] !== undefined);

export function UsagePanel() {
  const all = useAccounts();
  const lang = useLang();
  // One block per login: limits are per login, not per agent, and two accounts logged in as the
  // same one would show the same numbers twice.
  const shown = [...all].sort((a, b) => (a.kind === b.kind ? 0 : a.kind === "claude" ? -1 : 1)).filter((a, i, list) => !list.slice(0, i).some((b) => sameLogin(a, [b])));
  const twins = (a: Account) => all.filter((b) => b.id === a.id || sameLogin(a, [b])).length;
  const [open, setOpen] = useState(() => {
    try {
      return localStorage.getItem(KEY) !== "0";
    } catch {
      return true;
    }
  });
  // Opening it asks the providers for fresh numbers (the daemon also polls every 5 minutes).
  useEffect(() => {
    if (open) send({ t: "accounts_refresh" });
  }, [open]);
  // Keeps "updated 3 minutes ago" current.
  const [, tick] = useState(0);
  useEffect(() => {
    if (!open) return;
    const id = window.setInterval(() => tick((n) => n + 1), 30000);
    return () => window.clearInterval(id);
  }, [open]);
  if (!shown.length) return null;
  const toggle = () =>
    setOpen((v) => {
      try {
        localStorage.setItem(KEY, v ? "0" : "1");
      } catch {}
      return !v;
    });
  return (
    <div className={`usage-panel${open ? " open" : ""}`}>
      <div className="usage-top">
        <button className="usage-head" onClick={toggle} aria-expanded={open} title={open ? t("usage.collapse") : t("usage.expand")}>
          <Icon name="usage" size={14} /> {t("usage.title")}
        </button>
        {open && <UsageRefresh />}
      </div>
      <Collapse open={open}>
        <div className="usage-accts">
          {shown.map((a) => (
            <button key={a.id} className="usage-acct" onClick={() => openSettings("accounts")} title={t("usage.openAccounts", { who: a.email ?? t("acct.notLoggedIn") })}>
              <span className="usage-name">
                <BrandMark kind={a.kind} size={12} />
                <span className="usage-label">{label(a)}</span>
                {/* Only when the numbers are old: fresh ones need no "updated just now" line. */}
                {a.usage_at > 0 && Date.now() - a.usage_at > 60 * 60000 && (
                  <span className="usage-old" title={t("usage.updated", { when: new Date(a.usage_at).toLocaleString() })}>
                    {ago(a.usage_at)}
                  </span>
                )}
              </span>
              {a.email && a.email !== a.name && <span className="usage-email">{a.email}</span>}
              {twins(a) > 1 && <span className="usage-email">{t("acct.sharedLogin", { n: twins(a) })}</span>}
              {!hasData(a) && <span className="usage-none">{a.logged_in ? t("usage.unavailable") : t("acct.notLoggedIn")}</span>}
              {hasData(a) && a.logged_in && a.expired && <span className="usage-none"><Icon name="key" size={12} /> {t("usage.stale")}</span>}
              {hasData(a) && <UsageMeters a={a} lang={lang} />}
            </button>
          ))}
        </div>
      </Collapse>
    </div>
  );
}

/** The 5-hour window as a bar, the week as a ring, and when each resets under the bar. */
function UsageMeters({ a, lang }: { a: Account; lang: string }) {
  const five = a.usage.five_hour;
  const week = a.usage.seven_day;
  const when = (k: string) => resetWhen(a.resets?.[k], lang);
  const resets = [five !== undefined && when("five_hour") && `${t("usage.5h")} ${when("five_hour")}`, week !== undefined && when("seven_day") && `${t("usage.7d")} ${when("seven_day")}`].filter(Boolean).join(" · ");
  const full = (k: string) => (a.resets?.[k] ? new Date(a.resets[k] * 1000).toLocaleString(lang) : "");
  return (
    <span className="usage-meters">
      <span className="usage-left">
        {five !== undefined && (
          <>
            <span className="usage-row">
              <span className="usage-win">{t("usage.5h")}</span>
              <span className={`usage-num ${level(Math.min(1, five))}`}>{Math.round(Math.min(1, five) * 100)}%</span>
            </span>
            <span className="ctx-bar">
              <i className={`ctx-fill ${level(Math.min(1, five))}`} style={{ width: `${Math.min(1, five) * 100}%` }} />
            </span>
          </>
        )}
        {resets && (
          <span className="usage-reset" title={[full("five_hour") && `${t("usage.5h")} ${full("five_hour")}`, full("seven_day") && `${t("usage.7d")} ${full("seven_day")}`].filter(Boolean).join("\n")}>
            {resets}
          </span>
        )}
      </span>
      {week !== undefined && (
        <span className="usage-week" title={t("usage.7d")}>
          <Ring v={Math.min(1, week)} />
        </span>
      )}
    </span>
  );
}

/** ↻ asks every account again; it spins until new numbers arrive (or gives up after a while). */
export function UsageRefresh() {
  const all = useAccounts();
  const [refreshing, setRefreshing] = useState(false);
  const timer = useRef<number>();
  // Turns at least once, so a quick answer still shows the press was taken.
  const since = useRef(0);
  useEffect(() => {
    window.clearTimeout(timer.current);
    timer.current = window.setTimeout(() => setRefreshing(false), Math.max(0, since.current + 800 - Date.now()));
  }, [all]);
  useEffect(() => () => window.clearTimeout(timer.current), []);
  const refresh = () => {
    send({ t: "accounts_refresh" });
    since.current = Date.now();
    setRefreshing(true);
    window.clearTimeout(timer.current);
    timer.current = window.setTimeout(() => setRefreshing(false), 15000);
  };
  return (
    <button className={`usage-refresh${refreshing ? " spinning" : ""}`} onClick={refresh} title={t("usage.refresh")} aria-label={t("usage.refresh")}>
      <Icon name="reload" size={14} />
    </button>
  );
}
