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
      default:
        return null;
    }
  };
  return <div className="oui">{draw(parsed.root)}</div>;
}
