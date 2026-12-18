// An agent's ```openui block (OpenUI Lang, github.com/thesysdev/openui) drawn as our own
// components inside its reply: a choice, a comparison, a table. Only @openuidev/lang-core's parser
// is used (its React renderer needs React 19); what the human picks goes back as their reply.
import { lazy, Suspense, useMemo, useState } from "react";
import type { ChartIn, SeriesIn } from "./OuiCharts";
import { listClosed, reserveOwn } from "./chartData";
import { createStreamingParser } from "@openuidev/lang-core";
import { send, useWorkspace } from "./client";
import { t } from "./i18n";
import { Icon } from "./icons";

// ECharts loads only when a chart first shows.
const OuiChart = lazy(() => import("./OuiCharts"));

// The components an agent may use, as the parser's JSON schema: args map to props in this order.
const str = { type: "string" };
const list = (items: object = {}) => ({ type: "array", items });
const SCHEMA = {
  $defs: {
    Card: { type: "object", properties: { title: str, children: list() }, required: ["title"] },
    Text: { type: "object", properties: { text: str }, required: ["text"] },
    Choices: { type: "object", properties: { question: str, options: list(str) }, required: ["question", "options"] },
    Compare: { type: "object", properties: { title: str, options: list() }, required: ["options"] },
    Option: { type: "object", properties: { name: str, summary: str, pros: list(str), cons: list(str) }, required: ["name"] },
    Table: { type: "object", properties: { columns: list(str), rows: list(list()) }, required: ["columns", "rows"] },
    // What a multi-agent coding chat asks for most (issue #65).
    Steps: { type: "object", properties: { title: str, steps: list() }, required: ["steps"] },
    Step: { type: "object", properties: { name: str, status: str, owner: str, note: str }, required: ["name"] },
    Progress: { type: "object", properties: { label: str, value: { type: "number" }, max: { type: "number" } }, required: ["value"] },
    Callout: { type: "object", properties: { kind: str, text: str }, required: ["text"] },
    Bars: { type: "object", properties: { title: str, labels: list(str), values: list({ type: "number" }) }, required: ["labels", "values"] },
    Form: { type: "object", properties: { title: str, fields: list(), submit: str }, required: ["fields"] },
    Field: { type: "object", properties: { label: str, kind: str, options: list(str), placeholder: str }, required: ["label"] },
    Ask: { type: "object", properties: { title: str, questions: list() }, required: ["questions"] },
    Question: { type: "object", properties: { header: str, text: str, options: list(str), multi: { type: "boolean" } }, required: ["text", "options"] },
    Checks: { type: "object", properties: { title: str, items: list() }, required: ["items"] },
    Check: { type: "object", properties: { name: str, status: str, detail: str }, required: ["name"] },
    Diff: { type: "object", properties: { title: str, files: list() }, required: ["files"] },
    File: { type: "object", properties: { path: str, added: { type: "number" }, removed: { type: "number" }, note: str }, required: ["path"] },
    Tabs: { type: "object", properties: { tabs: list() }, required: ["tabs"] },
    Tab: { type: "object", properties: { name: str, children: list() }, required: ["name"] },
    Approve: { type: "object", properties: { title: str, text: str, approve: str, reject: str }, required: ["title"] },
    // Charts (plan #9): values that aren't numbers are missing, not 0; drawn by OuiCharts.tsx.
    Columns: { type: "object", properties: { title: str, labels: list(str), series: list(), stacked: { type: "boolean" } }, required: ["labels", "series"] },
    Line: { type: "object", properties: { title: str, labels: list(str), series: list(), smooth: { type: "boolean" } }, required: ["labels", "series"] },
    Series: { type: "object", properties: { name: str, values: list(), color: str }, required: ["name", "values"] },
    Pie: { type: "object", properties: { title: str, labels: list(str), values: list() }, required: ["labels", "values"] },
  },
};

type Node = { type: "element"; typeName: string; props: Record<string, unknown>; partial?: boolean };
const isNode = (x: unknown): x is Node => !!x && typeof x === "object" && (x as Node).type === "element";

type Log = NonNullable<ReturnType<typeof useWorkspace>>["messages"];

/** `readonly` (a recap): drawn as it was, nothing to click but the fold; `log`, the messages to read its answer from. */
export default function OpenUIBlock({ src, done, panel, msg, alias, readonly, log, whole }: { src: string; done: boolean; panel: string; msg: string; alias?: string; readonly?: boolean; log?: Log; whole?: string }) {
  // Charts' own palette colours, read from the whole message before any chart is coloured.
  useMemo(() => reserveOwn(msg, whole ?? src), [msg, whole, src]);
  const parsed = useMemo(() => {
    try {
      return createStreamingParser(SCHEMA, "Card").set(src, done);
    } catch {
      return null;
    }
  }, [src, done]);
  // Picked already: the human's reply to this message (it outlives a reload, a scroll away).
  const ws = useWorkspace(panel)?.messages;
  const messages = log ?? ws;
  const live = done && !readonly;
  // The human's replies to this message: steps they claimed (`✋ Claim: name`), and the answer, the
  // latest other one, should it have been answered more than once.
  const { answered, claims } = useMemo(() => {
    const said = (messages ?? []).filter((x) => x.from === "you" && x.reply_to?.msg === msg).map((r) => ("text" in r ? r.text.replace(/^\s*@\S+\s*/, "").trim() : ""));
    return { answered: said.filter((x) => !CLAIM.test(x)).at(-1) ?? null, claims: said.flatMap((x) => CLAIM.exec(x)?.[1]?.trim() ?? []) };
  }, [messages, msg]);
  const [clicked, setClicked] = useState<string | null>(null);
  const [claimedNow, setClaimedNow] = useState<string[]>([]);
  const claimed = [...claims, ...claimedNow];
  const picked = answered ?? clicked;
  // The card's name, quoted in the reply (rather than its OpenUI source).
  const root = parsed?.root as Node | undefined;
  const title = root && (typeof root.props.title === "string" ? root.props.title : typeof root.props.question === "string" ? root.props.question : "");
  const pick = (what: string) => {
    if (picked || !live) return;
    setClicked(what);
    send({ t: "ws_send", panel, text: `${alias ? `@${alias} ` : ""}${what}`, reply_to: msg, reply_quote: title || what });
  };
  const claim = (name: string) => {
    if (!live || claimed.includes(name)) return;
    setClaimedNow((x) => [...x, name]);
    send({ t: "ws_send", panel, text: `${alias ? `@${alias} ` : ""}✋ ${t("oui.claims")}：${name}`, reply_to: msg, reply_quote: name });
  };
  // Folded or not: open while it still wants something of the human (a pick, a send) or while it is
  // the last word; folded to its title and a summary line once they have said something after it. A click on the title decides for good (kept per card).
  // Keyed by the card's own text, not only its title: two untitled (or same-titled) cards in one
  // message fold apart.
  const foldKey = `${msg}:${hashSrc(src)}`;
  const [own, setOwn] = useState<boolean | null>(() => foldMemo()[foldKey] ?? null);
  const humanAfter = useMemo(() => {
    const i = messages?.findIndex((x) => x.id === msg) ?? -1;
    return i >= 0 && !!messages?.slice(i + 1).some((x) => x.from === "you");
  }, [messages, msg]);
  if (!parsed?.root) return <pre className="oui-raw">{src}</pre>;
  const r = parsed.root as Node;
  const wants = !done || (!picked && hasPick(r));
  // Only a card that takes room folds (a long table, steps, a form...); a choice or a line stays as it is.
  // In a recap every one starts folded.
  const big = weight(r) >= 4;
  const open = own ?? (readonly ? false : wants || !humanAfter);
  const toggle = () => {
    const m = foldMemo();
    m[foldKey] = !open;
    try {
      localStorage.setItem(FOLD_KEY, JSON.stringify(m));
    } catch {}
    setOwn(!open);
  };
  const draw = (x: unknown, key?: number): React.ReactNode => {
    if (Array.isArray(x)) return x.map((y, i) => draw(y, i));
    if (!isNode(x)) return typeof x === "string" ? x : null;
    const p = x.props;
    const strs = (v: unknown) => (Array.isArray(v) ? v.filter((s): s is string => typeof s === "string") : []);
    switch (x.typeName) {
      case "Card":
        return (
          <div key={key} className="oui-card">
            {typeof p.title === "string" && <div className="oui-title">{p.title}</div>}
            {draw(p.children)}
          </div>
        );
      case "Text":
        return <p key={key} className="oui-text">{String(p.text ?? "")}</p>;
      case "Choices":
        return (
          <div key={key} className="oui-choices">
            {typeof p.question === "string" && <div className="oui-q">{p.question}</div>}
            <div className="oui-btns">
              {strs(p.options).map((o) => (
                <button key={o} type="button" className={picked === o ? "on" : undefined} disabled={!live || (!!picked && picked !== o)} onClick={() => pick(o)}>
                  {o}
                </button>
              ))}
            </div>
          </div>
        );
      case "Compare":
        return (
          <div key={key} className="oui-card">
            {typeof p.title === "string" && <div className="oui-title">{p.title}</div>}
            <div className="oui-compare">{draw(p.options)}</div>
          </div>
        );
      case "Option": {
        const name = String(p.name ?? "");
        return (
          <div key={key} className={`oui-opt${picked === name ? " on" : ""}`}>
            <b>{name}</b>
            {typeof p.summary === "string" && <small>{p.summary}</small>}
            <ul>
              {strs(p.pros).map((s) => <li key={`+${s}`} className="pro">{s}</li>)}
              {strs(p.cons).map((s) => <li key={`-${s}`} className="con">{s}</li>)}
            </ul>
            <button type="button" disabled={!live || (!!picked && picked !== name)} onClick={() => pick(name)}>
              {picked === name ? `✓ ${t("oui.picked")}` : t("oui.pick")}
            </button>
          </div>
        );
      }
      case "Table":
        return (
          <table key={key} className="oui-table">
            <thead>
              <tr>{strs(p.columns).map((c) => <th key={c}>{c}</th>)}</tr>
            </thead>
            <tbody>
              {(Array.isArray(p.rows) ? p.rows : []).map((r, i) => (
                <tr key={i}>{(Array.isArray(r) ? r : []).map((c, j) => <td key={j}>{String(c ?? "")}</td>)}</tr>
              ))}
            </tbody>
          </table>
        );
      case "Steps": {
        const steps = (Array.isArray(p.steps) ? p.steps : []).filter(isNode);
        const n = steps.filter((x) => x.props.status === "done").length;
        return (
          <div key={key} className="oui-card">
            <div className="oui-head">
              {typeof p.title === "string" && <span className="oui-title">{p.title}</span>}
              <span className="oui-pill">{n} / {steps.length}</span>
            </div>
            <div className="oui-steps">{steps.map((x, i) => draw(x, i))}</div>
          </div>
        );
      }
      case "Step": {
        const st = ["done", "doing", "blocked"].includes(String(p.status)) ? String(p.status) : "todo";
        const name = String(p.name ?? "");
        // A step nobody has yet: the human may take it, which goes back as their reply. Its status class
        // is `st-todo`, not `todo`: a bare `todo` took the chat's to-do row style.
        const owner = claimed.includes(name) ? t("oui.you") : typeof p.owner === "string" ? p.owner : "";
        return (
          <div key={key} className={`oui-step st-${st}`}>
            <div className="oui-step-row">
              <span className="oui-step-name">{name}</span>
              {owner && <span className="oui-owner">{owner}</span>}
              {!owner && st === "todo" && live && (
                <button type="button" className="oui-claim" onClick={() => claim(name)}>
                  ✋ {t("oui.claim")}
                </button>
              )}
            </div>
            {typeof p.note === "string" && p.note && <small>{p.note}</small>}
          </div>
        );
      }
      case "Progress": {
        const max = typeof p.max === "number" && p.max > 0 ? p.max : 100;
        const v = typeof p.value === "number" ? Math.max(0, Math.min(max, p.value)) : 0;
        return (
          <div key={key} className="oui-progress">
            <div className="oui-progress-l">
              <span>{String(p.label ?? "")}</span>
              <span className="oui-dim">{max === 100 ? `${Math.round(v)}%` : `${v} / ${max}`}</span>
            </div>
            <div className="oui-bar"><i style={{ width: `${(v / max) * 100}%` }} /></div>
          </div>
        );
      }
      case "Callout": {
        const kind = ["warn", "error", "success"].includes(String(p.kind)) ? String(p.kind) : "info";
        return (
          <div key={key} className={`oui-callout ${kind}`}>
            <span className="oui-callout-mark">{{ info: "i", warn: "!", error: "×", success: "✓" }[kind]}</span>
            <span>{String(p.text ?? "")}</span>
          </div>
        );
      }
      case "Bars": {
        const labels = strs(p.labels);
        const values = (Array.isArray(p.values) ? p.values : []).map((v) => (typeof v === "number" ? v : 0));
        const top = Math.max(1, ...values);
        return (
          <div key={key} className="oui-bars">
            {typeof p.title === "string" && <div className="oui-title">{p.title}</div>}
            {labels.map((l, i) => (
              <div key={i} className="oui-bars-row">
                <span className="oui-bars-l">{l}</span>
                <span className="oui-bars-track"><i style={{ width: `${((values[i] ?? 0) / top) * 100}%` }} /></span>
                <span className="oui-dim">{values[i] ?? 0}</span>
              </div>
            ))}
          </div>
        );
      }
      case "Columns":
      case "Line":
      case "Pie": {
        const series: SeriesIn[] =
          x.typeName === "Pie"
            ? [{ name: typeof p.title === "string" ? p.title : "", values: Array.isArray(p.values) ? p.values : [] }]
            : kids(x, "series").map((y) => {
                const v = Array.isArray(y.props.values) ? y.props.values : [];
                // Cut off mid-list, its last number may be only half written (160 as 16): left out.
                // Only when the list itself wasn't closed (a cut in the colour after it leaves it whole).
                return { name: String(y.props.name ?? ""), values: y.partial && !listClosed(src, (y as { statementId?: string }).statementId, String(y.props.name ?? "")) ? v.slice(0, -1) : v, color: typeof y.props.color === "string" ? y.props.color : undefined };
              });
        // Its title shows in the card's head when it is the card itself; inside a card, above it.
        const chart: ChartIn = { kind: x.typeName, title: typeof p.title === "string" && x !== r ? p.title : undefined, labels: strs(p.labels), series, stacked: p.stacked === true, smooth: p.smooth === true };
        return (
          <Suspense key={key} fallback={<div className="oui-chart"><div className="oui-chart-box waiting" /></div>}>
            {/* The reply over but the block cut short: what came is drawn, and it says so. */}
            <OuiChart chart={chart} msg={msg} done={done} cut={done && (!!x.partial || kids(x, "series").some((y) => y.partial))} />
          </Suspense>
        );
      }
      case "Ask":
        return <OuiAsk key={key} title={typeof p.title === "string" ? p.title : ""} questions={(Array.isArray(p.questions) ? p.questions : []).filter(isNode)} done={live} answered={picked} onSubmit={pick} />;
      case "Checks": {
        const items = (Array.isArray(p.items) ? p.items : []).filter(isNode);
        const count = (st: string) => items.filter((x) => x.props.status === st).length;
        const fail = count("fail");
        return (
          <div key={key} className="oui-card">
            <div className="oui-head">
              {typeof p.title === "string" && <span className="oui-title">{p.title}</span>}
              <span className={`oui-pill${fail ? " fail" : ""}`}>{fail ? `${fail} ✗ · ` : ""}{count("pass")} ✓ / {items.length}</span>
            </div>
            <div className="oui-checks">{items.map((x, i) => draw(x, i))}</div>
          </div>
        );
      }
      case "Check": {
        const st = ["pass", "fail", "skip", "running"].includes(String(p.status)) ? String(p.status) : "running";
        return (
          <div key={key} className={`oui-check ${st}`}>
            <span className="oui-check-mark">{{ pass: "✓", fail: "✗", skip: "–", running: "" }[st]}</span>
            <span className="oui-check-name">{String(p.name ?? "")}</span>
            {typeof p.detail === "string" && p.detail && <small>{p.detail}</small>}
          </div>
        );
      }
      case "Diff": {
        const files = kids(x, "files");
        const { n, add, del } = diffSum(x);
        return (
          <div key={key} className="oui-card">
            <div className="oui-head">
              {typeof p.title === "string" && <span className="oui-title">{p.title}</span>}
              <span className="oui-pill">{t("oui.nFiles", { n })} · <span className="oui-add">+{add}</span> <span className="oui-del">−{del}</span></span>
            </div>
            <div className="oui-diff">
              {files.map((f, i) => {
                const a = num(f.props.added);
                const d = num(f.props.removed);
                const path = String(f.props.path ?? "");
                // Five blocks, as a code review shows them: how much of the change was added, how much taken out.
                const g = a + d ? Math.round((5 * a) / (a + d)) : 0;
                const r = a + d ? 5 - g : 0;
                return (
                  <div key={i} className="oui-diff-row">
                    <span className="oui-diff-path" title={path}>{path}</span>
                    <span className="oui-add">+{a}</span>
                    <span className="oui-del">−{d}</span>
                    <span className="oui-diff-blocks">{[...Array(5)].map((_, j) => <i key={j} className={j < g ? "add" : j < g + r ? "del" : ""} />)}</span>
                    {typeof f.props.note === "string" && f.props.note && <small>{f.props.note}</small>}
                  </div>
                );
              })}
            </div>
          </div>
        );
      }
      case "Tabs":
        return <OuiTabs key={key} tabs={kids(x, "tabs")} draw={(y) => draw(y)} />;
      case "Approve":
        return <OuiApprove key={key} title={String(p.title ?? "")} text={typeof p.text === "string" ? p.text : ""} yes={(typeof p.approve === "string" && p.approve) || t("oui.approve")} no={(typeof p.reject === "string" && p.reject) || t("oui.reject")} live={live} answered={picked} onSubmit={pick} />;
      case "Form":
        return <OuiForm key={key} title={typeof p.title === "string" ? p.title : ""} fields={(Array.isArray(p.fields) ? p.fields : []).filter(isNode)} submitLabel={typeof p.submit === "string" ? p.submit : ""} done={live} answered={picked} onSubmit={pick} />;
      default:
        return null;
    }
  };
  if (!big) return <div className="oui">{draw(r)}</div>;
  const head = title || kindName(r);
  const sum = summary(r, picked);
  return (
    <div className={`oui oui-fold${open ? " open" : ""}`}>
      {/* Long titles and answers are cut with an ellipsis; the whole text is in the tooltip, one answer a line.
          Open, the summary goes, as the card says it, except the counts of Checks and Steps, whose own count line gives way to it. */}
      <button type="button" className="oui-fold-head" aria-expanded={open} onClick={toggle} title={sum ? `${head}\n${sum.replace(/ · /g, "\n")}` : head}>
        <Icon name="expand" size={13} className="oui-chev" />
        <span className="oui-fold-title">{head}</span>
        {(!open || COUNTED.includes(r.typeName)) && <span className="oui-fold-sum">{sum}</span>}
      </button>
      {/* Folded, the body stays mounted (just hidden), so a half-filled Form or Ask keeps its text. */}
      <div className="oui-fold-body" hidden={!open}>{draw(r)}</div>
    </div>
  );
}

const FOLD_KEY = "recursion.oui.fold";
function foldMemo(): Record<string, boolean> {
  try {
    return JSON.parse(localStorage.getItem(FOLD_KEY) ?? "{}") ?? {};
  } catch {
    return {};
  }
}
const kids = (x: Node, k: string) => (Array.isArray(x.props[k]) ? (x.props[k] as unknown[]).filter(isNode) : []);
const PICKS = ["Choices", "Compare", "Ask", "Form", "Approve"];
/** Whether there is something to pick or send in it (a card, a tab may hold one among its children). */
function hasPick(x: Node): boolean {
  return PICKS.includes(x.typeName) || kids(x, "children").some(hasPick) || kids(x, "tabs").some(hasPick);
}
/** A step claimed by the human, as their reply says it: `✋ Claim: name`. */
const CLAIM = /^✋\s*[^:：]*[:：]\s*(.+)$/;
const num = (v: unknown) => (typeof v === "number" && v > 0 ? v : 0);
function diffSum(x: Node) {
  const f = kids(x, "files");
  return { n: f.length, add: f.reduce((s, y) => s + num(y.props.added), 0), del: f.reduce((s, y) => s + num(y.props.removed), 0) };
}
/** About how many lines a card takes: one that takes four or more folds. */
function weight(x: Node): number {
  const n = (k: string) => (Array.isArray(x.props[k]) ? (x.props[k] as unknown[]).length : 0);
  switch (x.typeName) {
    case "Card":
      return kids(x, "children").reduce((s, c) => s + weight(c), 0);
    case "Table":
    case "Form":
      return n(x.typeName === "Table" ? "rows" : "fields") + 1;
    case "Steps":
      return n("steps");
    case "Checks":
      return n("items");
    case "Bars":
      return n("labels");
    case "Columns":
    case "Line":
    case "Pie":
      return 6;
    case "Diff":
      return n("files");
    case "Compare":
    case "Ask":
    case "Tabs":
      return 4;
    default:
      return 1;
  }
}
/** A card without a title of its own, named by what it is. */
function kindName(x: Node) {
  if (x.typeName === "Progress" && typeof x.props.label === "string") return x.props.label;
  if (x.typeName === "Callout" && typeof x.props.text === "string") return x.props.text;
  return t(`oui.kind.${x.typeName}`);
}
/** The line a folded card keeps: what was sent, or how far it has got, or how much is in it. */
const COUNTED = ["Checks", "Steps", "Diff"];

/** A short stable hash of a card's source, to tell the cards of one message apart. */
function hashSrc(s: string): string {
  let h = 5381;
  for (let i = 0; i < s.length; i++) h = ((h << 5) + h + s.charCodeAt(i)) | 0;
  return (h >>> 0).toString(36);
}

function summary(x: Node, picked: string | null): string {
  if (picked && hasPick(x)) return `✓ ${t("oui.sent")}：${picked.split("\n").map((l) => l.trim()).filter(Boolean).join(" · ")}`;
  switch (x.typeName) {
    case "Checks": {
      const it = kids(x, "items");
      const n = (st: string) => it.filter((c) => c.props.status === st).length;
      return [n("fail") ? `${n("fail")} ✗` : "", `${n("pass")} ✓ / ${it.length}`, n("running") ? t("oui.nRunning", { n: n("running") }) : ""].filter(Boolean).join(" · ");
    }
    case "Steps": {
      const st = kids(x, "steps");
      return `${st.filter((s) => s.props.status === "done").length} / ${st.length}`;
    }
    case "Progress": {
      const max = typeof x.props.max === "number" && x.props.max > 0 ? x.props.max : 100;
      const v = typeof x.props.value === "number" ? x.props.value : 0;
      return max === 100 ? `${Math.round(v)}%` : `${v} / ${max}`;
    }
    case "Table":
      return t("oui.nRows", { n: Array.isArray(x.props.rows) ? x.props.rows.length : 0 });
    case "Compare":
      return t("oui.nOptions", { n: kids(x, "options").length });
    case "Choices":
      return t("oui.nOptions", { n: Array.isArray(x.props.options) ? x.props.options.length : 0 });
    case "Bars":
      return t("oui.nItems", { n: Array.isArray(x.props.labels) ? x.props.labels.length : 0 });
    case "Columns":
    case "Line": {
      const k = kids(x, "series");
      return [k.length > 1 ? t("oui.nSeries", { n: k.length }) : "", t("oui.nItems", { n: Array.isArray(x.props.labels) ? x.props.labels.length : 0 })].filter(Boolean).join(" · ");
    }
    case "Pie":
      return t("oui.nItems", { n: Array.isArray(x.props.labels) ? x.props.labels.length : 0 });
    case "Ask":
      return t("oui.nQuestions", { n: kids(x, "questions").length });
    case "Form":
      return t("oui.nFields", { n: kids(x, "fields").length });
    case "Diff": {
      const d = diffSum(x);
      return `${t("oui.nFiles", { n: d.n })} · +${d.add} −${d.del}`;
    }
    case "Tabs":
      return kids(x, "tabs").map((y) => String(y.props.name ?? "")).join(" · ");
    default:
      return "";
  }
}

/** A few fields and a send button: what was filled in goes back as the human's reply, a line each. */
function OuiForm({ title, fields, submitLabel, done, answered, onSubmit }: { title: string; fields: Node[]; submitLabel: string; done: boolean; answered: string | null; onSubmit: (text: string) => void }) {
  const [vals, setVals] = useState<Record<string, string>>({});
  const set = (k: string, v: string) => setVals((x) => ({ ...x, [k]: v }));
  // Sent already: the values as they went, read back from the reply.
  const sent = useMemo(() => readBack(answered), [answered]);
  const locked = !!answered || !done;
  return (
    <form
      className="oui-card oui-form"
      onSubmit={(e) => {
        e.preventDefault();
        if (locked) return;
        // An unticked lone checkbox says no, rather than nothing.
        const lone = (f: Node) => f.props.kind === "checkbox" && !(Array.isArray(f.props.options) && f.props.options.length);
        onSubmit(fields.map((f) => `${String(f.props.label)}: ${vals[String(f.props.label)] ?? (lone(f) ? t("oui.no") : "")}`).join("\n"));
      }}
    >
      {title && <div className="oui-title">{title}</div>}
      {fields.map((f, i) => {
        const label = String(f.props.label ?? "");
        const kind = String(f.props.kind ?? "text");
        const opts = Array.isArray(f.props.options) ? f.props.options.filter((o): o is string => typeof o === "string") : [];
        const v = answered ? (sent[label] ?? "") : (vals[label] ?? "");
        const ph = typeof f.props.placeholder === "string" ? f.props.placeholder : "";
        if (kind === "checkbox" && opts.length) {
          // Several to tick: they go back as one line, `label: a, b`.
          const cur = v ? v.split(/,\s*/) : [];
          return (
            <div key={i} className="oui-field">
              <span>{label}</span>
              <div className="oui-cbs">
                {opts.map((o) => (
                  <label key={o} className="oui-cb">
                    <input type="checkbox" checked={cur.includes(o)} disabled={locked} onChange={(e) => set(label, (e.target.checked ? [...cur, o] : cur.filter((y) => y !== o)).join(", "))} />
                    {o}
                  </label>
                ))}
              </div>
            </div>
          );
        }
        if (kind === "checkbox")
          return (
            <label key={i} className="oui-cb">
              <input type="checkbox" checked={v === t("oui.yes")} disabled={locked} onChange={(e) => set(label, e.target.checked ? t("oui.yes") : t("oui.no"))} />
              {label}
            </label>
          );
        return (
          <label key={i} className="oui-field">
            <span>{label}</span>
            {kind === "select" ? (
              <select value={v} disabled={locked} onChange={(e) => set(label, e.target.value)}>
                <option value="" disabled>{ph || "—"}</option>
                {opts.map((o) => <option key={o} value={o}>{o}</option>)}
              </select>
            ) : kind === "textarea" ? (
              <textarea value={v} disabled={locked} placeholder={ph} rows={3} onChange={(e) => set(label, e.target.value)} />
            ) : (
              <input type={kind === "number" ? "number" : kind === "date" ? "date" : "text"} value={v} disabled={locked} placeholder={ph} onChange={(e) => set(label, e.target.value)} />
            )}
          </label>
        );
      })}
      <div>
        <button type="submit" disabled={locked}>{answered ? `✓ ${t("oui.sent")}` : submitLabel || t("oui.send")}</button>
      </div>
    </form>
  );
}

/** Several questions at once, each with its options (one or several) and an "Other" to write in;
 *  the answers go back as one reply, `header: answer` a line each. Like Claude's AskUserQuestion. */
function OuiAsk({ title, questions, done, answered, onSubmit }: { title: string; questions: Node[]; done: boolean; answered: string | null; onSubmit: (text: string) => void }) {
  const [sel, setSel] = useState<Record<number, string[]>>({});
  const [other, setOther] = useState<Record<number, string>>({});
  const key = (q: Node, i: number) => (typeof q.props.header === "string" && q.props.header) || (typeof q.props.text === "string" ? q.props.text : `Q${i + 1}`);
  const sent = useMemo(() => readBack(answered), [answered]);
  const locked = !!answered || !done;
  const answerOf = (i: number) => [...(sel[i] ?? []), ...(other[i]?.trim() ? [other[i].trim()] : [])];
  const ready = questions.every((_, i) => answerOf(i).length > 0);
  return (
    <form
      className="oui-card oui-ask"
      onSubmit={(e) => {
        e.preventDefault();
        if (locked || !ready) return;
        onSubmit(questions.map((q, i) => `${key(q, i)}: ${answerOf(i).join(", ")}`).join("\n"));
      }}
    >
      {title && <div className="oui-title">{title}</div>}
      {questions.map((q, i) => {
        const opts = Array.isArray(q.props.options) ? q.props.options.filter((o): o is string => typeof o === "string") : [];
        const multi = q.props.multi === true;
        const was = answered ? (sent[key(q, i)] ?? "").split(/,\s*/) : null;
        const on = (o: string) => (was ? was.includes(o) : (sel[i] ?? []).includes(o));
        const toggle = (o: string) =>
          setSel((x) => {
            const cur = x[i] ?? [];
            return { ...x, [i]: multi ? (cur.includes(o) ? cur.filter((y) => y !== o) : [...cur, o]) : cur.includes(o) ? [] : [o] };
          });
        const otherSent = was?.filter((w: string) => w && !opts.includes(w)).join(", ");
        return (
          <div key={i} className="oui-q-block">
            <div className="oui-q-head">
              {typeof q.props.header === "string" && q.props.header && <span className="oui-pill">{q.props.header}</span>}
              <span>{String(q.props.text ?? "")}</span>
              {multi && <span className="oui-dim">{t("oui.multi")}</span>}
            </div>
            <div className="oui-btns">
              {opts.map((o) => (
                <button key={o} type="button" className={on(o) ? "on" : undefined} disabled={locked} onClick={() => toggle(o)}>
                  {o}
                </button>
              ))}
            </div>
            <input className="oui-other" value={was ? (otherSent ?? "") : (other[i] ?? "")} disabled={locked} placeholder={t("oui.other")} onChange={(e) => setOther((x) => ({ ...x, [i]: e.target.value }))} />
          </div>
        );
      })}
      <div>
        <button type="submit" disabled={locked || !ready}>{answered ? `✓ ${t("oui.sent")}` : t("oui.send")}</button>
      </div>
    </form>
  );
}

/** A form's or an ask's reply read back: `label: value` a line each (a value may hold a colon). */
function readBack(answered: string | null): Record<string, string> {
  const out: Record<string, string> = {};
  for (const l of (answered ?? "").split("\n")) {
    const i = l.indexOf(":");
    if (i > 0) out[l.slice(0, i).trim()] = l.slice(i + 1).trim();
  }
  return out;
}

/** Pages of a card, a tab each; every page stays drawn (only hidden), so a form on one keeps its text. */
function OuiTabs({ tabs, draw }: { tabs: Node[]; draw: (x: unknown) => React.ReactNode }) {
  const [at, setAt] = useState(0);
  return (
    <div className="oui-tabs">
      <div className="oui-tab-strip" role="tablist">
        {tabs.map((x, i) => (
          <button key={i} type="button" role="tab" aria-selected={i === at} className={i === at ? "on" : undefined} onClick={() => setAt(i)}>
            {String(x.props.name ?? "")}
          </button>
        ))}
      </div>
      {tabs.map((x, i) => (
        <div key={i} className="oui-tab-body" role="tabpanel" hidden={i !== at}>
          {draw(x.props.children)}
        </div>
      ))}
    </div>
  );
}

/** Go ahead or not: approve in a click; turning it down may say why. Back as `✓ Approve` or `✗ Reject：why`. */
function OuiApprove({ title, text, yes, no, live, answered, onSubmit }: { title: string; text: string; yes: string; no: string; live: boolean; answered: string | null; onSubmit: (text: string) => void }) {
  const [why, setWhy] = useState<string | null>(null);
  const was = answered?.startsWith("✓") ? "yes" : answered?.startsWith("✗") ? "no" : null;
  const locked = !!answered || !live;
  const reject = () => onSubmit(`✗ ${no}${why?.trim() ? `：${why.trim()}` : ""}`);
  return (
    <div className="oui-card oui-approve">
      {title && <div className="oui-title">{title}</div>}
      {text && <p className="oui-text">{text}</p>}
      {why !== null && !answered ? (
        <div className="oui-approve-why">
          <input className="oui-other" autoFocus value={why} placeholder={t("oui.reason")} onChange={(e) => setWhy(e.target.value)} onKeyDown={(e) => (e.key === "Enter" ? reject() : e.key === "Escape" ? setWhy(null) : undefined)} />
          <button type="button" onClick={reject}>✗ {no}</button>
          <button type="button" onClick={() => setWhy(null)}>{t("common.cancel")}</button>
        </div>
      ) : (
        <div className="oui-btns">
          <button type="button" className={was === "yes" ? "on" : undefined} disabled={locked && was !== "yes"} onClick={() => !locked && onSubmit(`✓ ${yes}`)}>
            ✓ {yes}
          </button>
          <button type="button" className={was === "no" ? "on" : undefined} disabled={locked && was !== "no"} onClick={() => !locked && setWhy("")}>
            ✗ {no}
          </button>
        </div>
      )}
      {was === "no" && answered && answered.includes("：") && <small className="oui-dim">{answered.slice(answered.indexOf("：") + 1)}</small>}
    </div>
  );
}
