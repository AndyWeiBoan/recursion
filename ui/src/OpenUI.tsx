// An agent's ```openui block (OpenUI Lang, github.com/thesysdev/openui) drawn as our own
// components inside its reply: a choice, a comparison, a table. Only @openuidev/lang-core's parser
// is used (its React renderer needs React 19); what the human picks goes back as their reply.
import { useMemo, useState } from "react";
import { createStreamingParser } from "@openuidev/lang-core";
import { send, useWorkspace } from "./client";
import { t } from "./i18n";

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
  },
};

type Node = { type: "element"; typeName: string; props: Record<string, unknown>; partial?: boolean };
const isNode = (x: unknown): x is Node => !!x && typeof x === "object" && (x as Node).type === "element";

export default function OpenUIBlock({ src, done, panel, msg, alias }: { src: string; done: boolean; panel: string; msg: string; alias?: string }) {
  const parsed = useMemo(() => {
    try {
      return createStreamingParser(SCHEMA, "Card").set(src, done);
    } catch {
      return null;
    }
  }, [src, done]);
  // Picked already: the human's reply to this message (it outlives a reload, a scroll away).
  const messages = useWorkspace(panel)?.messages;
  const answered = useMemo(() => {
    // The latest, should it have been answered more than once.
    const r = messages?.findLast((x) => x.from === "you" && x.reply_to?.msg === msg);
    return r && "text" in r ? r.text.replace(/^\s*@\S+\s*/, "").trim() : null;
  }, [messages, msg]);
  const [clicked, setClicked] = useState<string | null>(null);
  const picked = answered ?? clicked;
  // The card's name, quoted in the reply (rather than its OpenUI source).
  const root = parsed?.root as Node | undefined;
  const title = root && (typeof root.props.title === "string" ? root.props.title : typeof root.props.question === "string" ? root.props.question : "");
  const pick = (what: string) => {
    if (picked) return;
    setClicked(what);
    send({ t: "ws_send", panel, text: `${alias ? `@${alias} ` : ""}${what}`, reply_to: msg, reply_quote: title || what });
  };
  if (!parsed?.root) return <pre className="oui-raw">{src}</pre>;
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
                <button key={o} type="button" className={picked === o ? "on" : undefined} disabled={!done || (!!picked && picked !== o)} onClick={() => pick(o)}>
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
            <button type="button" disabled={!done || (!!picked && picked !== name)} onClick={() => pick(name)}>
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
        return (
          <div key={key} className={`oui-step ${st}`}>
            <div className="oui-step-row">
              <span className="oui-step-name">{String(p.name ?? "")}</span>
              {typeof p.owner === "string" && p.owner && <span className="oui-owner">{p.owner}</span>}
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
      case "Ask":
        return <OuiAsk key={key} title={typeof p.title === "string" ? p.title : ""} questions={(Array.isArray(p.questions) ? p.questions : []).filter(isNode)} done={done} answered={picked} onSubmit={pick} />;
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
      case "Form":
        return <OuiForm key={key} title={typeof p.title === "string" ? p.title : ""} fields={(Array.isArray(p.fields) ? p.fields : []).filter(isNode)} submitLabel={typeof p.submit === "string" ? p.submit : ""} done={done} answered={picked} onSubmit={pick} />;
      default:
        return null;
    }
  };
  return <div className="oui">{draw(parsed.root)}</div>;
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
        onSubmit(fields.map((f) => `${String(f.props.label)}: ${vals[String(f.props.label)] ?? ""}`).join("\n"));
      }}
    >
      {title && <div className="oui-title">{title}</div>}
      {fields.map((f, i) => {
        const label = String(f.props.label ?? "");
        const kind = String(f.props.kind ?? "text");
        const opts = Array.isArray(f.props.options) ? f.props.options.filter((o): o is string => typeof o === "string") : [];
        const v = answered ? (sent[label] ?? "") : (vals[label] ?? "");
        const ph = typeof f.props.placeholder === "string" ? f.props.placeholder : "";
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
              <input type={kind === "number" ? "number" : "text"} value={v} disabled={locked} placeholder={ph} onChange={(e) => set(label, e.target.value)} />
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
