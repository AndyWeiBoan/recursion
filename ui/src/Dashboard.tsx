// Home's Dashboard: what the agents used over the last day, week or month, across every chat
// (closed ones too), and which questions it went on. Numbers from the daemon (usage.rs).
import { useEffect, useRef, useState } from "react";
import { t } from "./i18n";
import { getWorkspace, send, useAccounts, useHome, useSnapshot, type UsageReport, type Why } from "./client";
import { BrandMark, Icon } from "./icons";
import { ago, label, level, resetIn, UsageRefresh } from "./Usage";
import { showInChat } from "./ThreadDrawer";
import { sameLogin } from "./Setup";
import { ToolsReport } from "./DashboardTools";
import { ProjectsReport } from "./DashboardProjects";
import { ErrorsReport } from "./DashboardErrors";

const SPANS = [1, 7, 30] as const;
const KEY = "recursion.dashboard";
const COLORS = { claude: "var(--or)", codex: "var(--tl)", other: "var(--bl)" } as const;

function tokens(n: number) {
  return n < 1000 ? String(n) : n < 1e6 ? `${(n / 1000).toFixed(n < 1e4 ? 1 : 0)}k` : `${(n / 1e6).toFixed(1)}M`;
}
const money = (n: number) => (n < 0.01 && n > 0 ? "<$0.01" : `$${n.toFixed(2)}`);
const pct = (n: number | null | undefined) => (n === null || n === undefined ? "—" : `${Math.round(n * 100)}%`);

const still = () => window.matchMedia?.("(prefers-reduced-motion: reduce)").matches ?? false;

/** A number that runs up to its value when it first shows, and on to each new one after. */
function useRun(to: number, ms = 800) {
  const [v, setV] = useState(() => (still() ? to : 0));
  const at = useRef(v);
  useEffect(() => {
    const from = at.current;
    if (from === to || still()) return void setV((at.current = to));
    const start = performance.now();
    let id = requestAnimationFrame(function step(now) {
      const k = Math.min(1, (now - start) / ms);
      at.current = from + (to - from) * (1 - (1 - k) ** 3);
      setV(at.current);
      if (k < 1) id = requestAnimationFrame(step);
    });
    return () => cancelAnimationFrame(id);
  }, [to, ms]);
  return v;
}

export function Run({ n, show }: { n: number; show: (n: number) => string }) {
  return <>{show(useRun(n))}</>;
}

/** Cost, or what to say when part of it has no price. */
function cost(s: { cost: number; unpriced: number; tokens?: number }) {
  if (s.cost > 0) return money(s.cost);
  return s.unpriced > 0 ? t("dash.subscription") : "—";
}

/** A by-model row's name: turns from before the model was kept say which kind of agent ran them ("?claude"). */
function modelName(model: string) {
  if (!model.startsWith("?")) return model;
  const agent = { claude: "Claude", codex: "Codex" }[model.slice(1)];
  return agent ? t("dash.unknownModel", { agent }) : t("dash.unknownModel.any");
}

type Pick = { days: number; session: string | null; tab: "usage" | "tools" | "project" | "errors"; runs: "all" | "only" | "none" };
function load(): Pick {
  try {
    const v = JSON.parse(localStorage.getItem(KEY) ?? "{}");
    return { days: SPANS.includes(v.days) ? v.days : 7, session: v.session ?? null, tab: ["tools", "project", "errors"].includes(v.tab) ? v.tab : "usage", runs: ["only", "none"].includes(v.runs) ? v.runs : "all" };
  } catch {
    return { days: 7, session: null, tab: "usage", runs: "all" };
  }
}

/** Open a chat, and (when given) bring one of its messages into view once it is on screen. */
function goTo(panel: string, msg?: string) {
  send({ t: "panel_focus", panel });
  if (!msg) return;
  const until = Date.now() + 5000;
  const look = () => {
    // A long chat comes with its latest messages only: an earlier one is fetched (given the chat).
    if (showInChat(msg, getWorkspace(panel)?.older ? panel : undefined)) return;
    if (Date.now() < until) setTimeout(look, 100);
  };
  look();
}

export function DashboardView() {
  const [{ days, session, tab, runs }, setPick] = useState(load);
  const pick = (p: Partial<Pick>) =>
    setPick((prev) => {
      const next = { ...prev, ...p };
      try {
        localStorage.setItem(KEY, JSON.stringify(next));
      } catch {}
      return next;
    });
  const { report, stats, git } = useHome();
  // Asked for from elsewhere (Knowledge › 記憶's line): a tab.
  useEffect(() => {
    const on = (e: Event) => pick({ tab: (e as CustomEvent<Pick["tab"]>).detail });
    window.addEventListener("recursion:dash-tab", on);
    return () => window.removeEventListener("recursion:dash-tab", on);
  }, []); // eslint-disable-line react-hooks/exhaustive-deps
  const { state } = useSnapshot();
  // Asked for again at once by the button; it turns while any ask is out, the minute's too (a moment at least, to be seen).
  const [tick, setTick] = useState(0);
  const [spin, setSpin] = useState(0);
  // When the tab's numbers last came in: each time, its numbers run up and its bars grow again.
  const [at, setAt] = useState<Record<string, number>>({});
  useEffect(() => setAt((a) => ({ ...a, usage: Date.now() })), [report]);
  useEffect(() => setAt((a) => ({ ...a, tools: Date.now() })), [stats]);
  useEffect(() => setAt((a) => ({ ...a, project: Date.now() })), [git]);
  useEffect(() => {
    if (!spin) return;
    const id = window.setTimeout(() => setSpin(0), Math.max(0, spin + 600 - Date.now()));
    return () => window.clearTimeout(id);
  }, [report, stats, git]); // eslint-disable-line react-hooks/exhaustive-deps
  // Asked for again with each new pick, and every minute while it is on screen.
  useEffect(() => {
    if (tab !== "usage") return;
    const ask = () => (setSpin(Date.now()), send({ t: "usage_report", days, session, tz: -new Date().getTimezoneOffset() }));
    ask();
    const id = setInterval(ask, 60_000);
    return () => clearInterval(id);
  }, [days, session, tab, tick]);
  const r = report && report.days === days && (report.session ?? null) === session ? report : null;

  return (
    <div className="dash">
      <div className="dash-head">
        <h1>{t("kind.dashboard")}</h1>
        <span className="dash-seg">
          {SPANS.map((d) => (
            <button key={d} className={d === days ? "on" : ""} onClick={() => pick({ days: d })}>
              {t(`dash.span${d}`)}
            </button>
          ))}
        </span>
        <select className="dash-select" value={session ?? ""} onChange={(e) => pick({ session: e.target.value || null })}>
          <option value="">{t("dash.allPlaces")}</option>
          {state?.sessions.map((s) => (
            <option key={s.id} value={s.id}>
              {s.name}
            </option>
          ))}
        </select>
        {tab === "tools" && (
          <select className="dash-select" value={runs} onChange={(e) => pick({ runs: e.target.value as Pick["runs"] })}>
            <option value="all">{t("stats.runs.all")}</option>
            <option value="only">{t("stats.runs.only")}</option>
            <option value="none">{t("stats.runs.none")}</option>
          </select>
        )}
        <button className={`usage-refresh${spin ? " spinning" : ""}`} onClick={() => setTick((n) => n + 1)} title={t("dash.refresh")} aria-label={t("dash.refresh")}>
          <Icon name="reload" size={14} />
        </button>
        {tab !== "errors" && at[tab] && { usage: report, tools: stats, project: git }[tab] && (
          <span key={at[tab]} className="dash-at dim">{t("dash.updated", { time: new Date(at[tab]).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", second: "2-digit" }) })}</span>
        )}
        <span className="dash-note">{t("dash.local")}</span>
      </div>
      <div className="dtool-tabs" role="tablist">
        {(["usage", "tools", "project", "errors"] as const).map((k) => (
          <button key={k} role="tab" aria-selected={tab === k} className={tab === k ? "on" : ""} onClick={() => pick({ tab: k })}>
            {t(`dash.tab.${k}`)}
          </button>
        ))}
      </div>
      {tab === "errors" ? (
        <ErrorsReport days={days} session={session} tick={tick} goTo={goTo} />
      ) : tab === "project" ? (
        <ProjectsReport days={days} session={session} tick={tick} stamp={at.project ?? 0} onAsk={() => setSpin(Date.now())} />
      ) : tab === "tools" ? (
        <ToolsReport days={days} session={session} runs={runs} tick={tick} stamp={at.tools ?? 0} onAsk={() => setSpin(Date.now())} goTo={goTo} />
      ) : !r ? (
        <div className="dash-empty dim">{t("dash.loading")}</div>
      ) : r.total.turns === 0 ? (
        <div className="dashboard-empty">
          <Icon name="usage" size={30} />
          <b>{t("dashboard.emptyTitle")}</b>
          <span>{t("dashboard.emptyHint")}</span>
        </div>
      ) : (
        <Report key={at.usage} r={r} />
      )}
    </div>
  );
}

function Delta({ now, before, points }: { now: number | null; before: number | null; points?: boolean }) {
  if (now === null || before === null || before === 0) return <span className="dim">{t("dash.noBefore")}</span>;
  const d = points ? (now - before) * 100 : ((now - before) / before) * 100;
  const up = d >= 0;
  return (
    <span className={up === !points ? "dash-up" : "dash-down"}>
      {up ? "▲" : "▼"} {points ? t("dash.points", { n: Math.abs(Math.round(d)) }) : `${Math.abs(Math.round(d))}%`}
      <span className="dim"> {t("dash.vsBefore")}</span>
    </span>
  );
}

function Report({ r }: { r: UsageReport }) {
  const s = r.total;
  return (
    <>
      <div className="dash-kpis">
        <div className="dash-card">
          <span className="dim">{t("dash.tokens")}</span>
          <b><Run n={s.tokens} show={(n) => tokens(Math.round(n))} /></b>
          <Delta now={s.tokens} before={r.prev.tokens} />
        </div>
        <div className="dash-card">
          <span className="dim">{t("dash.cost")}</span>
          <b>{s.cost > 0 ? <Run n={s.cost} show={money} /> : money(s.cost)}</b>
          <span className="dim">{s.unpriced > 0 ? t("dash.unpriced", { n: tokens(s.unpriced) }) : " "}</span>
        </div>
        <div className="dash-card">
          <span className="dim">{t("dash.cache")}</span>
          <b className={s.cache_rate !== null && s.cache_rate < 0.6 ? "dash-warn" : ""}>{s.cache_rate === null ? pct(null) : <Run n={s.cache_rate} show={pct} />}</b>
          <Delta now={s.cache_rate} before={r.prev.cache_rate} points />
        </div>
        <div className="dash-card">
          <span className="dim">{t("dash.perMsg")}</span>
          <b>{r.per_msg === null ? "—" : <Run n={r.per_msg} show={(n) => tokens(Math.round(n))} />}</b>
          <span className="dim">{t("dash.asked", { n: r.asked, turns: s.turns })}</span>
        </div>
      </div>
      <div className="dash-row">
        <div className="dash-card dash-wide">
          <h3>
            {t(r.bucket === "hour" ? "dash.byHour" : "dash.byDay")}
          </h3>
          <Chart r={r} />
        </div>
        <Quotas />
      </div>
      <div className="dash-card">
        <h3>
          {t("dash.byChat")} <small>{t("dash.clickChat")}</small>
        </h3>
        <table className="dash-table">
          <thead>
            <tr>
              <th>{t("kind.workspace")}</th>
              <th>{t("dash.place")}</th>
              <th className="n">tokens</th>
              <th className="n">{t("dash.costCol")}</th>
              <th className="n">{t("dash.askedCol")}</th>
              <th className="n">{t("dash.perMsgCol")}</th>
              <th className="n">Cache</th>
              <th>{t("dash.context")}</th>
              <th>{t("dash.why")}</th>
            </tr>
          </thead>
          <tbody>
            {r.chats.slice(0, 12).map((c) => (
              <tr key={c.panel} className={c.open ? "" : "off"} onClick={() => c.open && goTo(c.panel)} title={c.open ? undefined : t("dash.closed")}>
                <td className="dash-name">{c.title || t("kind.workspace")}</td>
                <td className="dim">{c.place || "Home"}</td>
                <td className="n">{tokens(c.sum.tokens)}</td>
                <td className="n">{cost(c.sum)}</td>
                <td className="n">{c.asked}</td>
                <td className="n">{c.per_msg === null ? "—" : tokens(c.per_msg)}</td>
                <td className={`n${c.sum.cache_rate !== null && c.sum.cache_rate < 0.5 ? " dash-bad" : ""}`}>{pct(c.sum.cache_rate)}</td>
                <td>
                  {c.context === null ? (
                    <span className="dim">—</span>
                  ) : (
                    <span className="dash-ctx">
                      <span className="ctx-bar">
                        <i className={`ctx-fill ${level(c.context)}`} style={{ width: `${Math.min(1, c.context) * 100}%` }} />
                      </span>
                      <span className="mono">{pct(c.context)}</span>
                    </span>
                  )}
                </td>
                <td>{c.why.map((w) => <Tag key={w} k={w} />)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      <div className="dash-row">
        <div className="dash-card dash-half">
          <h3>{t("dash.byModel")}</h3>
          <table className="dash-table">
            <thead>
              <tr>
                <th>{t("dash.model")}</th>
                <th className="n">{t("dash.turns")}</th>
                <th className="n" title={t("dash.avgTokens.hint")}>{t("dash.avgIn")}</th>
                <th className="n" title={t("dash.avgTokens.hint")}>{t("dash.avgOut")}</th>
                <th className="n" title={t("dash.noTime.hint")}>{t("dash.avgTime")}</th>
                <th className="n">{t("dash.perTurn")}</th>
              </tr>
            </thead>
            <tbody>
              {r.models.map((m) => (
                <tr key={m.model}>
                  <td className={m.model.startsWith("?") ? "dim" : "mono"} title={m.model.startsWith("?") ? t("dash.unknownModel.hint") : undefined}>
                    {modelName(m.model)}
                  </td>
                  <td className="n">{m.turns}</td>
                  <td className="n">{tokens(m.avg_in)}</td>
                  <td className="n">{tokens(m.avg_out)}</td>
                  {m.avg_ms === null ? (
                    <td className="n dim" title={t("dash.noTime.hint")}>
                      —
                    </td>
                  ) : (
                    <td className="n">{`${Math.round(m.avg_ms / 1000)}s`}</td>
                  )}
                  {m.cost_per_turn === null ? (
                    <td className="n dim" title={t("dash.noPrice.hint")}>
                      {t("dash.subscription")}
                    </td>
                  ) : m.priced < m.turns ? (
                    <td className="n" title={t("dash.somePriced.hint", { n: m.priced, turns: m.turns })}>
                      {money(m.cost_per_turn)} <span className="dim">{t("dash.somePriced")}</span>
                    </td>
                  ) : (
                    <td className="n">{money(m.cost_per_turn)}</td>
                  )}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
        <div className="dash-card dash-half">
          <h3>
            {t("dash.top")} <small>{t("dash.clickMsg")}</small>
          </h3>
          <table className="dash-table">
            <thead>
              <tr>
                <th>{t("dash.msg")}</th>
                <th>{t("dash.to")}</th>
                <th className="n">tokens</th>
                <th>{t("dash.why")}</th>
              </tr>
            </thead>
            <tbody>
              {r.top.map((m) => (
                <tr key={m.msg} className={m.open ? "" : "off"} onClick={() => m.open && goTo(m.panel, m.msg)} title={`${m.title || t("kind.workspace")} · ${m.place || "Home"}`}>
                  <td className="dash-msg">{m.text}</td>
                  <td>{m.to.length ? m.to.map((a) => `@${a}`).join(" ") : "everyone"}</td>
                  <td className="n">
                    {tokens(m.tokens)}
                    <span className="dim"> · {m.turns}</span>
                  </td>
                  <td className="dash-why">{m.why.map((w) => <Tag key={w.k} k={w.k} n={w.n} />)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </div>
    </>
  );
}

function Tag({ k, n }: { k: Why; n?: number }) {
  return (
    <span className={`dash-tag dash-tag-${k}`} title={t(`dash.why.${k}.hint`)}>
      {t(`dash.why.${k}`)}
      {n ? ` ×${n}` : ""}
    </span>
  );
}

/** Stacked bars by agent kind, with the span's average as a dashed line. */
function Chart({ r }: { r: UsageReport }) {
  const W = 560, H = 170, L = 38, R = 6, T = 8, B = 20;
  const sums = r.series.map((b) => (b.by.claude ?? 0) + (b.by.codex ?? 0) + (b.by.other ?? 0));
  const max = Math.max(1, ...sums);
  const bw = (W - L - R) / Math.max(1, r.series.length);
  const y = (v: number) => T + (H - T - B) * (1 - v / max);
  const avg = sums.reduce((a, b) => a + b, 0) / Math.max(1, sums.length);
  const label = (at: number) => {
    const d = new Date(at);
    return r.bucket === "hour" ? `${d.getHours()}:00` : `${d.getMonth() + 1}/${d.getDate()}`;
  };
  const every = Math.ceil(r.series.length / 10);
  return (
    <>
      <svg viewBox={`0 0 ${W} ${H}`} width="100%" height={H} className="dash-chart">
        {[0, 0.5, 1].map((f) => (
          <g key={f}>
            <line x1={L} x2={W - R} y1={y(max * f)} y2={y(max * f)} className="grid" />
            <text x={L - 6} y={y(max * f) + 4} textAnchor="end">{tokens(Math.round(max * f))}</text>
          </g>
        ))}
        {r.series.map((b, i) => {
          let acc = 0;
          const x = L + i * bw + bw * 0.18;
          const w = bw * 0.64;
          return (
            <g key={b.at}>
              <g className="dash-bar" style={{ "--i": i } as React.CSSProperties}>
              {(["claude", "codex", "other"] as const).map((k) => {
                const v = b.by[k] ?? 0;
                if (!v) return null;
                const top = y(acc + v);
                const h = y(acc) - top;
                acc += v;
                return <rect key={k} x={x} y={top} width={w} height={Math.max(0, h - 1)} rx={2} fill={COLORS[k]}><title>{`${label(b.at)} · ${k} ${tokens(v)}`}</title></rect>;
              })}
              </g>
              {i % every === 0 && (
                <text x={x + w / 2} y={H - 5} textAnchor="middle">{label(b.at)}</text>
              )}
            </g>
          );
        })}
        <line x1={L} x2={W - R} y1={y(avg)} y2={y(avg)} className="avg" />
      </svg>
      <div className="dash-legend">
        <span style={{ "--c": COLORS.claude } as React.CSSProperties}>Claude</span>
        <span style={{ "--c": COLORS.codex } as React.CSSProperties}>Codex</span>
        <span className="avg">{t("dash.average")}</span>
      </div>
    </>
  );
}

/** Each account's 5-hour and weekly limits, as the sidebar has them, in full. */
function Quotas() {
  const accounts = useAccounts().filter((a) => a.logged_in);
  // Keeps "updated 3 minutes ago" current.
  const [, tick] = useState(0);
  useEffect(() => {
    const id = window.setInterval(() => tick((n) => n + 1), 30000);
    return () => window.clearInterval(id);
  }, []);
  return (
    <div className="dash-card dash-quota">
      <h3>
        {t("dash.quota")}
        <UsageRefresh />
      </h3>
      {/* One per login: two accounts logged in as the same one have the same limits. */}
      {accounts.filter((a, i) => !accounts.slice(0, i).some((b) => sameLogin(a, [b]))).map((a) => (
        <div key={a.id} className="dash-acct">
          <span className="dash-acct-name">
            <BrandMark kind={a.kind} size={14} /> {label(a)}
            {accounts.some((b) => sameLogin(a, [b])) && <span className="usage-at">{t("acct.sharedLogin", { n: accounts.filter((b) => b.id === a.id || sameLogin(a, [b])).length })}</span>}
            {a.usage_at > 0 && (
              <span className="usage-at" title={new Date(a.usage_at).toLocaleString()}>
                {t("usage.updated", { when: ago(a.usage_at) })}
              </span>
            )}
          </span>
          {(["five_hour", "seven_day"] as const).filter((k) => a.usage[k] !== undefined).map((k) => {
            const v = Math.min(1, a.usage[k]);
            const when = resetIn(a.resets?.[k]);
            // Read before the window reset: the number is from the window before, not this one.
            const old = !when && !!a.resets?.[k];
            return (
              <span key={k} className={`dash-q${old ? " old" : ""}`} title={old ? t("usage.resetSince") : undefined}>
                <span className="dim">{t(k === "five_hour" ? "usage.5h" : "usage.7d")}</span>
                <span className="ctx-bar">
                  {/* Fills again from empty each time the numbers are read. */}
                  <i key={a.usage_at} className={`ctx-fill ${level(v)}`} style={{ width: `${v * 100}%` }} />
                </span>
                <span className="mono">{Math.round(v * 100)}%</span>
                <span className="dim">{when ? t("usage.resetsIn", { when }) : old ? t("usage.wasReset") : ""}</span>
              </span>
            );
          })}
          {Object.keys(a.usage).length === 0 && <span className="dim">{t("usage.unavailable")}</span>}
        </div>
      ))}
      {!accounts.length && <span className="dim">{t("welcome.noAccounts")}</span>}
    </div>
  );
}
