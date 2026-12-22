// Home › Dashboard › 錯誤: the mistakes the agents made (memory.rs events that are one: a task failed
// or sent back, a doubt, a 👎, a lesson's "it went wrong here"), by kind (大類 › 小類, named by the
// agents and sorted again on each 整理記憶), by time and by model; and whether a lesson stopped one
// from happening again.
import { Fragment, useEffect, useMemo, useState } from "react";
import { send, useHome } from "./client";
import { t } from "./i18n";
import { useMistakes, type Mistake, type MistakeLesson } from "./memoryStore";
import { Run } from "./Dashboard";

/** The kinds drawn in the charts; the rest are one "other". */
const SHOWN = 8;
/** Colours of the kinds most made, in the time chart; the rest grey. */
const HUES = ["var(--pk)", "var(--or)", "var(--bl)", "var(--tl)", "var(--warn)"];
const DAY = 86_400_000;
/** Fewer turns than this say too little for a rate. */
const MIN_TURNS = 10;
const per100 = (r: number) => (r >= 10 ? String(Math.round(r)) : r.toFixed(1));
const NONE = "\u0000";

const pct = (n: number) => `${Math.round(n * 100)}%`;
const when = (at: number) => {
  const d = new Date(at);
  return `${d.getMonth() + 1}/${d.getDate()} ${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
};
const groupName = (g: string) => (g === NONE ? t("mistake.unsorted") : g);
const modelOf = (m: Mistake) => m.model || t("mistake.noModel");

export function ErrorsReport({ days, session, tick, goTo }: { days: number; session: string | null; tick: number; goTo: (panel: string) => void }) {
  const data = useMistakes(session, tick);
  // Turns per model over the same time (usage.rs): mistakes per 100 turns, so the model that did the
  // most isn't the worst only for doing the most.
  const { report } = useHome();
  useEffect(() => send({ t: "usage_report", days, session, tz: -new Date().getTimezoneOffset() }), [days, session, tick]);
  const turns = useMemo(() => {
    const r = report && report.days === days && (report.session ?? null) === session ? report : null;
    return new Map((r?.models ?? []).filter((m) => !m.model.startsWith("?")).map((m) => [m.model, m.turns]));
  }, [report, days, session]);
  const [model, setModel] = useState("");
  const [by, setBy] = useState<"model" | "agent">("model");
  const [open, setOpen] = useState<string | null>(null);
  const [cat, setCat] = useState<string | null>(null);
  const [all, setAll] = useState(false);

  const view = useMemo(() => {
    if (!data) return null;
    const since = Date.now() - days * DAY;
    const inSpan = data.mistakes.filter((m) => m.at >= since);
    const models = [...new Set(inSpan.map(modelOf))].sort();
    const ms = inSpan.filter((m) => !model || modelOf(m) === model).sort((a, b) => b.at - a.at);
    const g = (m: Mistake) => m.group || NONE;
    // Kinds, most made first; the ones with no kind yet last, whatever their count.
    const count = new Map<string, number>();
    for (const m of ms) count.set(g(m), (count.get(g(m)) ?? 0) + 1);
    const groups = [...count.entries()].sort((a, b) => (a[0] === NONE ? 1 : b[0] === NONE ? -1 : b[1] - a[1]));
    const sorted = groups.filter(([k]) => k !== NONE);
    const top = sorted.slice(0, SHOWN).map(([k]) => k);
    const lessons = data.lessons.filter((l) => !l.off && l.group);
    // After a lesson: the same mistake (its 大類 › 小類) made again, not counting the one it was learned from.
    const again = lessons.map((l) => ({ l, n: ms.filter((m) => m.group === l.group && m.category === l.category && m.at > l.at && m.lesson !== l.id && m.project === l.project).length })).filter((x) => x.n > 0);
    return { ms, models, groups, sorted, top, lessons, again, unsorted: count.get(NONE) ?? 0 };
  }, [data, days, model]);

  if (!data || !view) return <div className="dash-empty dim">{t("dash.loading")}</div>;
  const { ms, models, groups, sorted, top, lessons, again, unsorted } = view;
  const max = Math.max(1, ...groups.map(([, n]) => n));
  const lessonsOf = (g: string, c?: string) => lessons.filter((l) => l.group === g && (c === undefined || l.category === c));
  const shownGroups = all ? groups : [...groups.filter(([k]) => k === NONE || top.includes(k))];
  const rest = sorted.length - top.length;
  // Only mistakes whose model was kept count here: "not kept" is no model. By mistakes per 100
  // turns where its turns are known (enough of them to say), else by how many.
  const byModel = [...new Set(ms.filter((m) => m.model).map((m) => m.model))].map((m) => {
    const n = ms.filter((x) => x.model === m).length;
    const tn = turns.get(m) ?? 0;
    return { m, n, tn, rate: tn >= MIN_TURNS ? (n / tn) * 100 : null };
  });
  const rated = byModel.filter((x) => x.rate !== null).sort((a, b) => b.rate! - a.rate!);
  const topModel = rated[0] ?? byModel.sort((a, b) => b.n - a.n)[0];
  const learned = ms.filter((m) => m.lesson).length;

  return (
    <>
      <div className="dash-head-sub">
        <select className="dash-select" value={model} onChange={(e) => setModel(e.target.value)}>
          <option value="">{t("mistake.allModels")}</option>
          {models.map((m) => (
            <option key={m} value={m}>{m}</option>
          ))}
        </select>
        {unsorted > 0 && <span className="dim err-note">{t("mistake.unsortedNote", { n: unsorted })}</span>}
      </div>
      {ms.length === 0 ? (
        <div className="dash-empty dim">{t("mistake.none")}</div>
      ) : (
        <>
          <div className="dash-kpis">
            <div className="dash-card">
              <span className="dim">{t("mistake.kpi.count")}</span>
              <b><Run n={ms.length} show={(n) => String(Math.round(n))} /></b>
              <span className="dim">{t("mistake.kpi.learned", { p: pct(learned / ms.length) })}</span>
            </div>
            <div className="dash-card">
              <span className="dim">{t("mistake.kpi.top")}</span>
              <b className="err-kpi-name">{sorted[0] ? sorted[0][0] : "—"}</b>
              <span className="dim">{sorted[0] ? t("mistake.kpi.times", { n: sorted[0][1], p: pct(sorted[0][1] / ms.length) }) : " "}</span>
            </div>
            <div className="dash-card">
              <span className="dim">{t("mistake.kpi.model")}</span>
              <b className="err-kpi-name">{topModel ? topModel.m : "—"}</b>
              <span className="dim">
                {!topModel ? " " : topModel.rate !== null ? t("mistake.kpi.rate", { r: per100(topModel.rate), n: topModel.n, t: topModel.tn }) : t("mistake.kpi.times", { n: topModel.n, p: pct(topModel.n / ms.length) })}
              </span>
            </div>
            <div className="dash-card" title={t("mistake.kpi.againHint")}>
              <span className="dim">{t("mistake.kpi.again")}</span>
              <b className={again.length ? "dash-warn" : ""}><Run n={again.reduce((a, x) => a + x.n, 0)} show={(n) => String(Math.round(n))} /></b>
              <span className="dim">{again.length ? t("mistake.kpi.againSub", { l: again.map((x) => x.l.label).join("、") }) : t("mistake.kpi.againNone")}</span>
            </div>
          </div>

          <div className="dash-card">
            <h3>
              {t("mistake.byKind")} <small>{t("mistake.clickKind")}</small>
            </h3>
            <div className="err-kinds">
              {shownGroups.map(([g, n], i) => {
                const ls = g === NONE ? [] : lessonsOf(g);
                const on = open === g;
                return (
                  <Fragment key={g}>
                    <button className={`err-kind${on ? " on" : ""}${g === NONE ? " none" : ""}`} style={{ "--i": i } as React.CSSProperties} onClick={() => (setOpen(on ? null : g), setCat(null))}>
                      <span className="err-kind-name"><span className="dim">{on ? "▾" : "▸"}</span> {groupName(g)}</span>
                      <span className="err-kind-bar"><i style={{ width: `${(n / max) * 100}%` }} /></span>
                      <span className="err-kind-n">{n}</span>
                      <span className="err-kind-ls">
                        {g === NONE ? null : ls.length ? ls.map((l) => <span key={l.id} className="dtool-pill" title={l.when}>{l.label}</span>) : <span className="dtool-pill err">{t("mistake.noLesson")}</span>}
                      </span>
                    </button>
                    {on && <KindDetail ms={ms.filter((m) => (m.group || NONE) === g)} lessons={g === NONE ? [] : ls} cat={cat} setCat={setCat} goTo={goTo} />}
                  </Fragment>
                );
              })}
              {rest > 0 && (
                <button className="err-more dim" onClick={() => setAll(!all)}>
                  {all ? t("mistake.fewer") : t("mistake.more", { n: rest })}
                </button>
              )}
            </div>
          </div>

          <div className="dash-row">
            <div className="dash-card dash-wide">
              <h3>{t(days === 1 ? "mistake.byHour" : "mistake.byDay")}</h3>
              <TimeChart ms={ms} days={days} top={top.slice(0, HUES.length)} />
            </div>
            <div className="dash-card dash-half">
              <h3>
                {t(by === "model" ? "mistake.byModel" : "mistake.byAgent")}
                <span className="dash-seg err-seg">
                  <button className={by === "model" ? "on" : ""} onClick={() => setBy("model")}>{t("mistake.model")}</button>
                  <button className={by === "agent" ? "on" : ""} onClick={() => setBy("agent")}>Agent</button>
                </span>
              </h3>
              <Heat ms={ms} top={top} by={by} turns={by === "model" ? turns : null} />
            </div>
          </div>
        </>
      )}
    </>
  );
}

/** A kind opened: its close kinds (小類), each a click away from every time it happened. */
function KindDetail({ ms, lessons, cat, setCat, goTo }: { ms: Mistake[]; lessons: MistakeLesson[]; cat: string | null; setCat: (c: string | null) => void; goTo: (panel: string) => void }) {
  const cats = new Map<string, Mistake[]>();
  for (const m of ms) cats.set(m.category, [...(cats.get(m.category) ?? []), m]);
  const rows = [...cats.entries()].sort((a, b) => b[1].length - a[1].length);
  const shown = cat === null ? (rows.length === 1 ? rows[0][1] : null) : cats.get(cat) ?? null;
  return (
    <div className="err-detail">
      {rows.length === 1 && rows[0][0] && <div className="err-one dim">{rows[0][0]}</div>}
      {rows.length > 1 && (
        <div className="err-cats">
          {rows.map(([c, list]) => {
            const ls = lessons.filter((l) => l.category === c);
            return (
              <button key={c} className={`err-cat${cat === c ? " on" : ""}`} onClick={() => setCat(cat === c ? null : c)}>
                <span>{c || t("mistake.noCategory")}</span>
                <b>{list.length}</b>
                {ls.map((l) => <span key={l.id} className="dtool-pill" title={l.when}>{l.label}</span>)}
              </button>
            );
          })}
        </div>
      )}
      {shown && (
        <table className="dash-table err-table">
          <thead>
            <tr>
              <th>{t("mistake.col.when")}</th>
              <th>{t("mistake.col.kind")}</th>
              <th>{t("mistake.col.who")}</th>
              <th>{t("mistake.col.lesson")}</th>
              <th>{t("mistake.col.what")}</th>
            </tr>
          </thead>
          <tbody>
            {shown.map((m) => {
              const l = lessons.find((x) => x.id === m.lesson);
              return (
                <tr key={m.id} className={m.chat_open ? "" : "off"} onClick={() => m.chat_open && goTo(m.chat)} title={m.chat_open ? m.chat_title : t("dash.closed")}>
                  <td className="mono dim">{when(m.at)}</td>
                  <td><span className="dtool-pill err">{t(`mem.kind.${m.kind}`)}</span></td>
                  <td>@{m.alias || "?"} <span className="dim">{modelOf(m)}</span></td>
                  <td>{l ? <span className="dtool-pill" title={l.when}>{l.label}</span> : m.lesson ? "✓" : <span className="dim">—</span>}</td>
                  <td className="err-what">
                    {m.text}
                    {m.msgs.length > 0 && <span className="dim"> · {m.msgs.map((n) => `#${n}`).join(" ")}</span>}
                    <span className="dim"> · {m.chat_title || m.project_name}</span>
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
      )}
    </div>
  );
}

/** Mistakes by day (or hour, over a day), stacked by kind: the most made in colour, the rest grey. */
function TimeChart({ ms, days, top }: { ms: Mistake[]; days: number; top: string[] }) {
  const W = 560, H = 170, L = 26, R = 6, T = 8, B = 20;
  const step = days === 1 ? 3_600_000 : DAY;
  const n = days === 1 ? 24 : days;
  const start = (() => {
    const d = new Date();
    if (days === 1) d.setMinutes(0, 0, 0);
    else d.setHours(0, 0, 0, 0);
    return d.getTime() - (n - 1) * step;
  })();
  const keys = [...top, "other"];
  const buckets = Array.from({ length: n }, (_, i) => ({ at: start + i * step, by: {} as Record<string, number> }));
  for (const m of ms) {
    const i = Math.floor((m.at - start) / step);
    if (i < 0 || i >= n) continue;
    const k = top.includes(m.group) ? m.group : "other";
    buckets[i].by[k] = (buckets[i].by[k] ?? 0) + 1;
  }
  const sums = buckets.map((b) => Object.values(b.by).reduce((a, x) => a + x, 0));
  const max = Math.max(1, ...sums);
  const bw = (W - L - R) / n;
  const y = (v: number) => T + (H - T - B) * (1 - v / max);
  const label = (at: number) => {
    const d = new Date(at);
    return days === 1 ? `${d.getHours()}:00` : `${d.getMonth() + 1}/${d.getDate()}`;
  };
  const every = Math.ceil(n / 10);
  const color = (k: string) => (k === "other" ? "var(--line-mid)" : HUES[top.indexOf(k)]);
  return (
    <>
      <svg viewBox={`0 0 ${W} ${H}`} width="100%" height={H} className="dash-chart">
        {[0, 0.5, 1].map((f) => (
          <g key={f}>
            <line x1={L} x2={W - R} y1={y(max * f)} y2={y(max * f)} className="grid" />
            <text x={L - 6} y={y(max * f) + 4} textAnchor="end">{Math.round(max * f * 10) / 10}</text>
          </g>
        ))}
        {buckets.map((b, i) => {
          let acc = 0;
          const x = L + i * bw + bw * 0.18;
          const w = bw * 0.64;
          return (
            <g key={b.at}>
              <g className="dash-bar" style={{ "--i": i } as React.CSSProperties}>
                {keys.map((k) => {
                  const v = b.by[k] ?? 0;
                  if (!v) return null;
                  const top_ = y(acc + v);
                  const h = y(acc) - top_;
                  acc += v;
                  return (
                    <rect key={k} x={x} y={top_} width={w} height={Math.max(0, h - 1)} rx={2} fill={color(k)}>
                      <title>{`${label(b.at)} · ${k === "other" ? t("mistake.other") : k} ${v}`}</title>
                    </rect>
                  );
                })}
              </g>
              {i % every === 0 && (
                <text x={x + w / 2} y={H - 5} textAnchor="middle">{label(b.at)}</text>
              )}
            </g>
          );
        })}
      </svg>
      <div className="dash-legend">
        {keys.map((k) => (
          <span key={k} style={{ "--c": color(k) } as React.CSSProperties}>
            {k === "other" ? t("mistake.other") : k}
          </span>
        ))}
      </div>
    </>
  );
}

/** Model (or agent) × kind: how many times, the deeper the more. */
function Heat({ ms, top, by, turns }: { ms: Mistake[]; top: string[]; by: "model" | "agent"; turns: Map<string, number> | null }) {
  const rowOf = (m: Mistake) => (by === "model" ? modelOf(m) : "@" + (m.alias || "?"));
  const cols = [...top, "other"];
  const colOf = (m: Mistake) => (top.includes(m.group) ? m.group : "other");
  const rows = [...new Set(ms.map(rowOf))];
  const cell = new Map<string, number>();
  for (const m of ms) {
    const k = rowOf(m) + "\u0001" + colOf(m);
    cell.set(k, (cell.get(k) ?? 0) + 1);
  }
  const total = (r: string) => ms.filter((m) => rowOf(m) === r).length;
  rows.sort((a, b) => total(b) - total(a));
  const used = cols.filter((c) => rows.some((r) => cell.get(r + "\u0001" + c)));
  const max = Math.max(1, ...cell.values());
  return (
    <table className="dash-table err-heat">
      <thead>
        <tr>
          <th />
          {used.map((c) => (
            <th key={c} title={c === "other" ? t("mistake.other") : c}>{c === "other" ? t("mistake.other") : c}</th>
          ))}
          <th className="n">{t("mistake.total")}</th>
          {turns && <th className="n" title={t("mistake.per100Hint")}>{t("mistake.per100")}</th>}
        </tr>
      </thead>
      <tbody>
        {rows.map((r) => (
          <tr key={r}>
            <td className="mono">{r}</td>
            {used.map((c) => {
              const v = cell.get(r + "\u0001" + c) ?? 0;
              return (
                <td key={c} className="n err-cell" style={{ background: v ? `color-mix(in srgb, var(--pk) ${Math.round(12 + (v / max) * 58)}%, transparent)` : undefined }}>
                  {v || ""}
                </td>
              );
            })}
            <td className="n">{total(r)}</td>
            {turns && (
              <td className="n" title={turns.get(r) ? t("mistake.turns", { t: turns.get(r)! }) : undefined}>
                {(turns.get(r) ?? 0) >= MIN_TURNS ? per100((total(r) / turns.get(r)!) * 100) : <span className="dim">—</span>}
              </td>
            )}
          </tr>
        ))}
      </tbody>
    </table>
  );
}
