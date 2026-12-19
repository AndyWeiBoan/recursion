// OpenUI's charts (issue #65, plan #9): Columns, Line and Pie, drawn with ECharts (only its bar,
// line and pie parts, loaded when a chart first shows). The data is taken as it is written: what
// isn't a number is missing, never 0; a pie that can't give true shares isn't drawn at all.
import { useEffect, useMemo, useRef, useState } from "react";
import * as echarts from "echarts/core";
import { BarChart, LineChart, PieChart } from "echarts/charts";
import { GridComponent, LegendComponent, TooltipComponent, AriaComponent } from "echarts/components";
import { SVGRenderer } from "echarts/renderers";
import { t } from "./i18n";
import { OWN, clashes, prepare, slotsFor, watchColours, type ChartIn, type Note } from "./chartData";
export type { ChartIn, SeriesIn } from "./chartData";

echarts.use([BarChart, LineChart, PieChart, GridComponent, LegendComponent, TooltipComponent, AriaComponent, SVGRenderer]);

/** The palette in use (light or dark, from the CSS tokens), the 8 slots and the ink for text and lines. */
function palette() {
  const cs = getComputedStyle(document.documentElement);
  const v = (k: string, d: string) => cs.getPropertyValue(k).trim() || d;
  return {
    slots: Array.from({ length: 8 }, (_, i) => v(`--chart-${i + 1}`, "#888")),
    fg: v("--fg", "#222"),
    dim: v("--dim", "#888"),
    line: v("--line-mid", "#ddd"),
    surface: v("--menu", v("--bg", "#fff")),
  };
}

/** Past 8 series a colour comes round again with a pattern: 9–16 striped bars / dashed lines,
 *  17–24 dotted. */
const DECALS = [undefined, { symbol: "rect", dashArrayX: [1, 0], dashArrayY: [2, 4], rotation: Math.PI / 4 }, { symbol: "circle", symbolSize: 0.6, dashArrayX: [[4, 4]], dashArrayY: [4, 4] }];
const LINES = ["solid", "dashed", "dotted"] as const;

function option(c: ChartIn, msg: string): { opt: echarts.EChartsCoreOption | null } {
  const d = prepare(c);
  if (d.refuse) return { opt: null };
  const p = palette();
  const owns = d.series.map((s) => (s.color && OWN.test(s.color) ? s.color : undefined));
  const names = c.kind === "Pie" ? [] : d.series.map((s) => s.name);
  const given = slotsFor(msg, names, owns);
  // A slot, or the colour a name was given (in this chart or another of the message): one way for
  // every kind of chart. A pie read the slot alone, -1 for a given colour: none (#9 review).
  const paint = (g: { slot: number; look: number; own?: string }) =>
    g.own ? { color: g.own.startsWith("chart-") ? p.slots[Number(g.own.slice(6)) - 1] : g.own, look: 0 } : { color: p.slots[g.slot], look: g.look };
  const colourAt = (i: number) => paint(given[i]);
  const text = { color: p.dim, fontFamily: "inherit", fontSize: 12 };
  const tooltip = { backgroundColor: p.surface, borderColor: p.line, textStyle: { color: p.fg, fontSize: 12 }, confine: true };
  const legend = { type: "scroll" as const, bottom: 0, textStyle: text, icon: "roundRect", itemWidth: 10, itemHeight: 10, pageTextStyle: text };
  const many = d.series.length > 1;
  if (c.kind === "Pie") {
    // Past 8 slices the smallest go together as "Other": a 9th hue is never made up.
    let rows = d.labels.map((l, i) => ({ name: l, value: d.series[0].values[i] as number }));
    if (rows.length > 8) {
      const sorted = [...rows].sort((a, b) => b.value - a.value);
      rows = [...sorted.slice(0, 7), { name: t("chart.other"), value: sorted.slice(7).reduce((a, r) => a + r.value, 0) }];
    }
    const total = rows.reduce((a, r) => a + r.value, 0);
    return {
      opt: {
        aria: { enabled: true },
        tooltip: { ...tooltip, trigger: "item", formatter: (x: { name: string; value: number; percent: number }) => `${esc(x.name)}<br/><b>${fmt(x.value)}</b> · ${x.percent}%` },
        legend: { ...legend, formatter: (name: string) => `${name}  ${Math.round(((rows.find((r) => r.name === name)?.value ?? 0) / total) * 1000) / 10}%` },
        series: [
          {
            type: "pie",
            radius: ["48%", "72%"],
            center: ["50%", "44%"],
            avoidLabelOverlap: true,
            label: { show: true, position: "center", formatter: () => fmt(total), color: p.fg, fontSize: 18, fontWeight: 600 },
            emphasis: { label: { show: true, formatter: (x: { name: string; percent: number }) => `${x.name}\n${x.percent}%`, fontSize: 14 } },
            itemStyle: { borderColor: p.surface, borderWidth: 2, borderRadius: 4 },
            data: (() => {
              // Coloured once the slices are final (the smallest put together as Other).
              const g = slotsFor(msg, rows.map((x) => x.name));
              return rows.map((r, i) => ({ ...r, itemStyle: { color: paint(g[i]).color } }));
            })(),
          },
        ],
      },
    };
  }
  const axis = { axisLine: { lineStyle: { color: p.line } }, axisTick: { show: false }, axisLabel: { ...text, hideOverlap: true }, splitLine: { lineStyle: { color: p.line, opacity: 0.6 } } };
  return {
    opt: {
      aria: { enabled: true },
      grid: { left: 8, right: 12, top: 12, bottom: many ? 34 : 8, containLabel: true },
      tooltip: { ...tooltip, trigger: "axis", axisPointer: { type: c.kind === "Line" ? "line" : "shadow", lineStyle: { color: p.line } }, valueFormatter: (v: number | null) => (v === null || v === undefined ? "—" : fmt(v)) },
      legend: many ? legend : undefined,
      xAxis: { type: "category", data: d.labels, ...axis, splitLine: { show: false }, axisLabel: { ...axis.axisLabel, interval: 0, rotate: d.labels.some((l) => l.length > 8) && d.labels.length > 4 ? 30 : 0, formatter: (l: string) => (l.length > 14 ? `${l.slice(0, 13)}…` : l) } },
      yAxis: { type: "value", ...axis, axisLine: { show: false } },
      series: d.series.map((s, i) => {
        const { color, look } = colourAt(i);
        if (c.kind === "Line")
          return { type: "line", name: s.name, data: s.values, smooth: !!c.smooth, connectNulls: false, showSymbol: s.values.length <= 24, symbolSize: 6, lineStyle: { width: 2, type: LINES[look], color }, itemStyle: { color } };
        return {
          type: "bar",
          name: s.name,
          stack: c.stacked ? "total" : undefined,
          barMaxWidth: 36,
          barGap: "12%",
          // Below zero the same colour, lighter: a loss is still that series.
          data: s.values.map((v) => (v !== null && v < 0 ? { value: v, itemStyle: { opacity: 0.55, borderRadius: [0, 0, 4, 4] } } : v)),
          itemStyle: { color, borderRadius: c.stacked ? 0 : [4, 4, 0, 0], decal: DECALS[look] ? { ...DECALS[look], color: p.surface } : undefined },
        };
      }),
    },
  };
}

/** An agent's text put into the tooltip's HTML: as text, never markup. */
const esc = (s: string) => s.replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`);
const fmt = (v: number) => (Math.abs(v) >= 1e6 ? `${Math.round(v / 1e5) / 10}M` : Math.abs(v) >= 1e4 ? `${Math.round(v / 100) / 10}k` : String(Math.round(v * 100) / 100));

/** A chart in a reply: the card's own title above, notes under; redrawn as the width or the theme
 *  changes; let go of when it leaves. Until the reply is written, a still outline. */
export default function OuiChart({ chart, msg, done, cut }: { chart: ChartIn; msg: string; done: boolean; cut?: boolean }) {
  const el = useRef<HTMLDivElement>(null);
  const key = JSON.stringify(chart);
  const [clash, setClash] = useState<string[][]>([]);
  // What is said under it, and whether it is drawn at all, are known from the data alone.
  // A pie cut short can't give true shares (its last number may be half written): not drawn.
  const { notes, refuse } = useMemo(() => (!done ? { notes: [], refuse: undefined } : cut && chart.kind === "Pie" ? { notes: [], refuse: "pieIncomplete" as const } : prepare(chart)), [key, done, cut]);
  useEffect(() => {
    if (!done || refuse || !el.current) return;
    const opt = option(chart, msg).opt;
    if (!opt) return;
    const names = chart.kind === "Pie" ? [] : chart.series.map((s) => s.name);
    const c = echarts.init(el.current, undefined, { renderer: "svg" });
    c.setOption(opt);
    setClash(clashes(msg, names));
    const redraw = () => {
      const o = option(chart, msg).opt;
      if (o) c.setOption(o, true);
      setClash(clashes(msg, names));
    };
    const ro = new ResizeObserver(() => c.resize());
    ro.observe(el.current);
    // Light or dark switched: the tokens change, the chart takes them.
    const mo = new MutationObserver(redraw);
    mo.observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme", "data-look"] });
    // A later chart of the message changed its colour table: drawn again to match.
    const unwatch = watchColours(msg, redraw);
    return () => (ro.disconnect(), mo.disconnect(), unwatch(), c.dispose());
  }, [key, msg, done, refuse]);
  return (
    <div className="oui-chart">
      {chart.title && <div className="oui-title">{chart.title}</div>}
      {refuse ? <div className="oui-chart-refuse">{t(`chart.${refuse}`)}</div> : <div ref={el} className={`oui-chart-box${done ? "" : " waiting"}`} />}
      {cut && <div className="oui-chart-note">{t("chart.cut")}</div>}
      {clash.map((g) => (
        <div key={g.join("\n")} className="oui-chart-note">{t("chart.clash", { names: g.join(" / ") })}</div>
      ))}
      {notes.map((n: Note) => (
        <div key={n.k} className="oui-chart-note">{n.k === "missing" ? t("chart.missing", { n: n.n }) : t("chart.uneven")}</div>
      ))}
    </div>
  );
}
