// Home › Dashboard › Tools & data: how often each command, MCP tool, skill and Knowledge item was
// used, how often it failed and why, and about how much context it took. Numbers from the daemon (stats.rs).
import { Fragment, useEffect, useState } from "react";
import { t } from "./i18n";
import { send, useHome, type StatsKind, type StatsRow } from "./client";
import { ago } from "./Usage";
import { Run } from "./Dashboard";

const KINDS: StatsKind[] = ["cli", "mcp", "skill", "know"];
/** Below this success rate a row is marked. */
const LOW = 0.8;

const num = (n: number) => n.toLocaleString();
const tok = (n: number) => (n <= 0 ? "—" : `≈ ${n < 1000 ? n : n < 1e6 ? `${(n / 1000).toFixed(n < 1e4 ? 1 : 0)}k` : `${(n / 1e6).toFixed(1)}M`}`);
const rate = (r: number | null) => (r === null ? "—" : `${Math.round(r * 100)}%`);
/** How often an item was looked at: read by an agent, or opened by the human. */
const looked = (r: StatsRow) => r.calls + r.views;
const top = (cats: Record<string, number>) => Object.entries(cats).sort((a, b) => b[1] - a[1])[0];

/** The columns of each kind's table after its name: header and cell. */
const COLS: Record<StatsKind, { h: string; v: (r: StatsRow) => React.ReactNode; n?: boolean }[]> = {
  cli: [
    { h: "stats.runs", v: (r) => num(r.calls), n: true },
    { h: "stats.fails", v: (r) => <span className={r.fails ? "dash-up" : ""}>{num(r.fails)}</span>, n: true },
    { h: "stats.rate", v: (r) => <Rate r={r.rate} />, n: true },
    { h: "stats.tok", v: (r) => tok(r.tok), n: true },
    { h: "stats.topErr", v: (r) => <TopErr r={r} /> },
  ],
  mcp: [
    { h: "stats.calls", v: (r) => num(r.calls), n: true },
    { h: "stats.fails", v: (r) => <span className={r.fails ? "dash-up" : ""}>{num(r.fails)}</span>, n: true },
    { h: "stats.rate", v: (r) => <Rate r={r.rate} />, n: true },
    { h: "stats.tok", v: (r) => tok(r.tok), n: true },
    { h: "stats.topErr", v: (r) => <TopErr r={r} /> },
  ],
  skill: [
    { h: "stats.loads", v: (r) => num(r.calls), n: true },
    { h: "stats.looked", v: (r) => num(r.views), n: true },
    { h: "stats.refs", v: (r) => num(r.refs), n: true },
    { h: "stats.tok", v: (r) => tok(r.tok), n: true },
    { h: "stats.last", v: (r) => (r.last ? ago(r.last) : "—") },
  ],
  know: [
    { h: "stats.refs", v: (r) => num(r.refs), n: true },
    { h: "stats.looked", v: (r) => num(looked(r)), n: true },
    { h: "stats.hits", v: (r) => num(r.hits), n: true },
    { h: "stats.tok", v: (r) => tok(r.tok), n: true },
    { h: "stats.last", v: (r) => (r.last ? ago(r.last) : "—") },
  ],
};

function Rate({ r }: { r: number | null }) {
  return <span className={r !== null && r < LOW ? "dash-up" : ""}>{rate(r)}</span>;
}
function TopErr({ r }: { r: StatsRow }) {
  const c = top(r.cats);
  return c ? <span className="dtool-pill err">{t(`stats.cat.${c[0]}`)}（{c[1]}）</span> : <span className="dim">—</span>;
}

export function ToolsReport({ days, session, runs, tick, stamp, onAsk, goTo }: { days: number; session: string | null; runs: string; tick: number; stamp: number; onAsk: () => void; goTo: (panel: string, msg?: string) => void }) {
  const { stats } = useHome();
  const [kind, setKind] = useState<StatsKind>("cli");
  const [open, setOpen] = useState<string | null>(null);
  const [q, setQ] = useState("");
  // Asked for again with each new pick, on the refresh button, and every minute while it is on screen.
  useEffect(() => {
    const ask = () => (onAsk(), send({ t: "stats_report", days, session, tz: -new Date().getTimezoneOffset(), runs }));
    ask();
    const id = setInterval(ask, 60_000);
    return () => clearInterval(id);
  }, [days, session, runs, tick]); // eslint-disable-line react-hooks/exhaustive-deps
  const r = stats && stats.days === days && (stats.session ?? null) === session && stats.runs === runs ? stats : null;
  if (!r) return <div className="dash-empty dim">{t("dash.loading")}</div>;

  const sum = (k: StatsKind, f: (x: StatsRow) => number) => r.kinds[k].reduce((a, x) => a + f(x), 0);
  const kpi = (k: StatsKind) => {
    const calls = sum(k, (x) => x.calls);
    const fails = sum(k, (x) => x.fails);
    const counted = calls - sum(k, (x) => x.refused);
    const tokens = sum(k, (x) => x.tok);
    if (k === "cli" || k === "mcp")
      return { big: calls, sub: counted > 0 ? t("stats.kpiRate", { rate: rate((counted - fails) / counted), fails: num(fails) }) : "—", low: counted > 0 && (counted - fails) / counted < LOW, tokens };
    if (k === "skill") return { big: calls, sub: t("stats.kpiSkill", { n: r.kinds.skill.length }), low: false, tokens };
    return { big: sum(k, looked), sub: t("stats.kpiKnow", { n: r.kinds.know.filter((x) => x.refs > 0).length }), low: false, tokens };
  };
  const rows = r.kinds[kind].filter((x) => !q || `${x.srv}/${x.name}`.toLowerCase().includes(q.toLowerCase()));
  const max = Math.max(1, ...rows.map((x) => x.calls + x.views + x.refs));

  // A new answer: shown afresh (numbers run up, rows come in, bars grow), what is picked and open kept.
  return (
    <Fragment key={stamp}>
      <div className="dash-kpis">
        {KINDS.map((k) => {
          const v = kpi(k);
          return (
            <button key={k} className={`dash-card dtool-kpi${k === kind ? " on" : ""}`} onClick={() => (setKind(k), setOpen(null))}>
              <span className="dim">{t(`stats.kpi.${k}`)}</span>
              <b>
                <Run n={v.big} show={(n) => num(Math.round(n))} />
              </b>
              <span className={v.low ? "dash-up" : "dim"}>{v.sub}</span>
              <span className="dim">{tok(v.tokens)} token</span>
            </button>
          );
        })}
      </div>
      <div className="dash-card">
        <div className="dtool-head">
          <span className="dash-seg">
            {KINDS.map((k) => (
              <button key={k} className={k === kind ? "on" : ""} onClick={() => (setKind(k), setOpen(null))}>
                {t(`stats.kind.${k}`)}
              </button>
            ))}
          </span>
          <input className="dash-select" placeholder={t("stats.filter")} value={q} onChange={(e) => setQ(e.target.value)} />
        </div>
        {rows.length === 0 ? (
          <div className="dash-empty dim">{t("stats.none")}</div>
        ) : (
          <table className="dash-table dtool-table">
            <thead>
              <tr>
                <th>{t(`stats.name.${kind}`)}</th>
                {COLS[kind].map((c) => (
                  <th key={c.h} className={c.n ? "n" : ""}>
                    {t(c.h)}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {rows.map((x, i) => (
                <Fragment key={x.key}>
                  <tr className={`dtool-row${open === x.key ? " on" : ""}`} style={{ "--i": i } as React.CSSProperties} onClick={() => setOpen(open === x.key ? null : x.key)}>
                    <td className="dash-name dtool-name">
                      <span className="dim">{open === x.key ? "▾" : "▸"}</span> {x.name}
                      {x.srv && <small className="dim"> {x.srv}</small>}
                      <i className="dtool-bar" style={{ width: `${Math.round(((x.calls + x.views + x.refs) / max) * 48)}px` }} />
                    </td>
                    {COLS[kind].map((c) => (
                      <td key={c.h} className={c.n ? "n" : ""}>
                        {c.v(x)}
                      </td>
                    ))}
                  </tr>
                  {open === x.key && (
                    <tr className="dtool-detail">
                      <td colSpan={COLS[kind].length + 1}>
                        <Detail x={x} kind={kind} goTo={goTo} />
                      </td>
                    </tr>
                  )}
                </Fragment>
              ))}
            </tbody>
          </table>
        )}
      </div>
      <p className="dim dtool-note">{t("stats.note")}</p>
    </Fragment>
  );
}

function Detail({ x, kind, goTo }: { x: StatsRow; kind: StatsKind; goTo: (panel: string, msg?: string) => void }) {
  const cats = Object.entries(x.cats).sort((a, b) => b[1] - a[1]);
  const peak = Math.max(1, ...x.daily.map((d) => d[0]));
  const whoMax = Math.max(1, ...x.who.map((w) => w[1]));
  const errs = kind === "cli" || kind === "mcp";
  return (
    <div className="dtool-grid">
      <div>
        {errs && (
          <>
            <h4>{t("stats.cats")}</h4>
            {cats.length === 0 ? (
              <div className="dim">{t("stats.noFails")}</div>
            ) : (
              cats.map(([c, n]) => (
                <div key={c} className="dtool-cat">
                  <span>{t(`stats.cat.${c}`)}</span>
                  <i className="err" style={{ width: `${(n / cats[0][1]) * 120}px` }} />
                  <b>{n}</b>
                </div>
              ))
            )}
            {x.refused > 0 && <div className="dim dtool-small">{t("stats.refused", { n: x.refused })}</div>}
            {x.errs.length > 0 && (
              <>
                <h4>{t("stats.recentErrs")}</h4>
                {x.errs.map((e, i) => (
                  <div key={i} className="dtool-log">
                    <code>{e.err || "—"}</code>
                    <span className="dim">
                      {e.who === "run" ? t("stats.who.run") : e.who} · {ago(e.at)}
                      {e.chat && (
                        <a href="#" onClick={(ev) => (ev.preventDefault(), goTo(e.chat, e.msg || undefined))}>
                          {e.chat_title || t("kind.workspace")} ↗
                        </a>
                      )}
                    </span>
                  </div>
                ))}
              </>
            )}
          </>
        )}
        {kind === "know" && (
          <>
            <h4>{t("stats.lookedBy")}</h4>
            <div className="dtool-split">
              <i style={{ flex: x.views || 0.0001 }} className="you" />
              <i style={{ flex: x.calls || 0.0001 }} />
            </div>
            <div className="dim dtool-small">{t("stats.lookedSplit", { you: x.views, agents: x.calls })}</div>
          </>
        )}
        {kind === "skill" && <div className="dim dtool-small">{t("stats.skillHint")}</div>}
      </div>
      <div>
        <h4>{t("stats.daily")}</h4>
        <div className="dtool-spark">
          {x.daily.map(([n, f], i) => (
            <i key={i} title={`${n}${f ? ` · ${t("stats.fails")} ${f}` : ""}`} style={{ height: `${Math.max(2, (n / peak) * 40)}px` }}>
              {f > 0 && <i className="err" style={{ height: `${(f / n) * 100}%` }} />}
            </i>
          ))}
        </div>
        <h4>{t("stats.who")}</h4>
        {x.who.map(([w, n]) => (
          <div key={w} className="dtool-cat">
            <span>{w === "you" ? t("stats.who.you") : w === "run" ? t("stats.who.run") : w}</span>
            <i style={{ width: `${(n / whoMax) * 120}px` }} />
            <b>{n}</b>
          </div>
        ))}
      </div>
    </div>
  );
}
