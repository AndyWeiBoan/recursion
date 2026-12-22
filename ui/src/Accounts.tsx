// Accounts window: every login of each CLI, who it is, how much of its limits is used, and a way
// to add one or log in again (the CLI's own login runs in a setup terminal, see Setup.tsx).
import { t } from "./i18n";
import { useEffect, useState } from "react";
import { detectLogins, send, testServer, useAllAccounts as useAccounts, useModels, useSnapshot, type ServerTest } from "./client";
import { ModelRefresh } from "./ModelRefresh";
import { setRecapModel } from "./recaps";
import { accountDetail, accountLabel, accountTag, AddAccountChoices, KINDS, sameLogin } from "./Setup";
import type { Account, AgentKind } from "./types";
import { Icon } from "./icons";

const WINDOWS: [string, string][] = [
  ["five_hour", "usage.5h.long"],
  ["seven_day", "usage.7d.long"],
];

function Usage({ a }: { a: Account }) {
  const shown = WINDOWS.filter(([k]) => a.usage[k] !== undefined);
  if (!shown.length) return null;
  return (
    <span className="acct-usage">
      {shown.map(([k, key]) => {
        const label = t(key);
        const v = Math.min(1, a.usage[k]);
        return (
          <span key={k} className="acct-meter" title={t("usage.meter", { label, pct: Math.round(v * 100) })}>
            <span className="dim">{label}</span>
            <span className="ctx-bar">
              <i className={`ctx-fill ${v > 0.9 ? "hi" : v > 0.7 ? "mid" : "lo"}`} style={{ width: `${v * 100}%` }} />
            </span>
            <span className="ctx-num">{Math.round(v * 100)}%</span>
          </span>
        );
      })}
    </span>
  );
}

function Row({ a, all, same, onLogin }: { a: Account; all: Account[]; same?: Account; onLogin: () => void }) {
  const [editing, setEditing] = useState(false);
  const [confirm, setConfirm] = useState(false);
  return (
    <div className="acct-row">
      {a.logged_in && a.expired ? (
        <span className="acct-dot-key" title={t(a.expired.why === "usage" ? "acct.expiredWhy.usage" : "acct.expiredWhy.agent", { time: new Date(a.expired.at).toLocaleString() })}>
          <Icon name="key" />
        </span>
      ) : (
        <span className={`acct-dot${a.logged_in ? " on" : ""}`} title={a.logged_in ? t("acct.loggedIn") : t("acct.notLoggedIn")} />
      )}
      <div className="acct-main">
        <div className="acct-name">
          {editing ? (
            <input
              autoFocus
              className="tree-edit"
              defaultValue={a.name}
              onBlur={(e) => (send({ t: "account_rename", account: a.id, name: e.currentTarget.value }), setEditing(false))}
              onKeyDown={(e) => {
                if (e.key === "Enter") e.currentTarget.blur();
                if (e.key === "Escape") setEditing(false);
              }}
            />
          ) : (
            <b onDoubleClick={() => setEditing(true)} title={t("common.doubleClickRename")}>
              {accountLabel(a)}
            </b>
          )}
          {/* Which login it is: the CLI's own always says so; one of Recursion's when another has its name. */}
          {(a.id === `${a.kind}-default` || accountTag(a, all)) && <span className="acct-tag">{a.id === `${a.kind}-default` ? t("acct.cliDefault") : accountTag(a, all)}</span>}
        </div>
        <span className="acct-who">
          {!a.logged_in ? t("acct.notLoggedIn") : a.expired ? <b className="acct-expired">{t("acct.expired")}</b> : accountDetail(a) || t("acct.loggedIn")}
        </span>
        {same && <span className="acct-same">{accountLabel(same) === accountLabel(a) ? t("acct.sameAsTwin") : t("acct.sameAs", { name: accountLabel(same) })}</span>}
        <Usage a={a} />
        {a.logged_in && a.expired && Object.keys(a.usage).length > 0 && <span className="usage-none">{t("usage.stale")}</span>}
      </div>
      <div className="acct-acts">
        <button className={a.logged_in && a.expired ? "primary" : undefined} onClick={onLogin}>
          {a.logged_in ? t("acct.relogin") : t("acct.login")}
        </button>
        {confirm ? (
          <button className="danger" onClick={() => (send({ t: "account_remove", account: a.id }), detectLogins())} onMouseLeave={() => setConfirm(false)}>
            {t("common.confirmDelete")}
          </button>
        ) : (
          <button className="danger" onClick={() => setConfirm(true)} title={a.id.endsWith("-default") ? t("acct.removeKeepsLogin") : undefined}>
            {t("acct.remove")}
          </button>
        )}
      </div>
    </div>
  );
}

/** A local model server: where it is, whether it answers, and how many models it has. */
function ServerRow({ a, onEdit }: { a: Account; onEdit: () => void }) {
  const [confirm, setConfirm] = useState(false);
  return (
    <div className="acct-row">
      <span className={`acct-dot${a.logged_in ? " on" : ""}`} title={a.logged_in ? t("server.up") : t("server.down")} />
      <div className="acct-main">
        <div className="acct-name">
          <b>{a.name}</b>
        </div>
        <span className="acct-who server-url">{a.url}</span>
        <span className={`acct-who${a.error ? " server-err" : ""}`}>{a.logged_in ? t("server.nModels", { n: a.models ?? 0 }) : a.error ?? t("server.down")}</span>
      </div>
      <div className="acct-acts">
        <button onClick={() => send({ t: "accounts_refresh" })}>{t("server.check")}</button>
        <button onClick={onEdit}>{t("server.edit")}</button>
        {confirm ? (
          <button className="danger" onClick={() => send({ t: "account_remove", account: a.id })} onMouseLeave={() => setConfirm(false)}>
            {t("common.confirmDelete")}
          </button>
        ) : (
          <button className="danger" onClick={() => setConfirm(true)}>
            {t("acct.remove")}
          </button>
        )}
      </div>
    </div>
  );
}

/** Add a server, or change one: tried before it is kept. An empty key field keeps the saved key. */
function ServerForm({ a, onDone }: { a?: Account; onDone: () => void }) {
  const [name, setName] = useState(a?.name ?? "");
  const [url, setUrl] = useState(a?.url ?? "http://localhost:11434/v1");
  const [key, setKey] = useState("");
  const [test, setTest] = useState<ServerTest | "testing" | null>(null);
  const run = async () => {
    setTest("testing");
    setTest(await testServer(url, key || null, a?.id ?? null));
  };
  return (
    <form
      className="server-form"
      onSubmit={(e) => {
        e.preventDefault();
        if (!name.trim() || !url.trim()) return;
        send({ t: "server_save", account: a?.id ?? null, name, url, key: key ? key : a ? null : "" });
        onDone();
      }}
    >
      <label className="field">
        <span className="field-label">{t("server.name")}</span>
        <div className="input-wrap">
          <input value={name} onChange={(e) => setName(e.target.value)} placeholder={t("server.namePh")} autoFocus spellCheck={false} autoComplete="off" />
        </div>
      </label>
      <label className="field">
        <span className="field-label">{t("server.url")}</span>
        <div className="input-wrap">
          <input value={url} onChange={(e) => (setUrl(e.target.value), setTest(null))} spellCheck={false} autoComplete="off" />
        </div>
        <span className="field-hint">{t("server.urlHint")}</span>
      </label>
      <label className="field">
        <span className="field-label">{t("server.key")}</span>
        <div className="input-wrap">
          <input type="password" value={key} onChange={(e) => (setKey(e.target.value), setTest(null))} placeholder={a ? t("server.keyKeep") : t("server.keyNone")} autoComplete="off" />
        </div>
        <span className="field-hint">{t("server.keyHint")}</span>
      </label>
      <div className="server-test">
        <button type="button" onClick={run} disabled={test === "testing" || !url.trim()}>
          {t("server.test")}
        </button>
        {test === "testing" ? (
          <span className="dim">{t("server.testing")}</span>
        ) : test?.ok ? (
          <span className="server-ok">
            <Icon name="check" size={12} /> {t("server.nModels", { n: test.models?.length ?? 0 })}
          </span>
        ) : test ? (
          <span className="server-err">{test.error}</span>
        ) : null}
      </div>
      <div className="server-btns">
        <button type="button" onClick={onDone}>
          {t("common.cancel")}
        </button>
        <button type="submit" className="primary" disabled={!name.trim() || !url.trim()}>
          {t("server.save")}
        </button>
      </div>
    </form>
  );
}

/** The accounts page of the settings. */
/** The model archived chats are summed up on: any the Claude or the Codex CLI offers (Sonnet unless
 *  picked). A Codex one is kept as "codex:<model>": a Codex agent of the chat writes then. */
function RecapModel() {
  const { state } = useSnapshot();
  const claude = useModels("claude");
  const codex = useModels("codex");
  const saved = state?.recap_model ?? "";
  // The CLI's own default is no pick here: unpicked is Sonnet. One picked that the CLI no longer lists still shows.
  const opts = [...claude.models.filter((x) => x.value).map((x) => ({ value: x.value, label: x.label, description: x.description, group: "Claude" })), ...codex.models.filter((x) => x.value).map((x) => ({ value: `codex:${x.value}`, label: x.label, description: x.description, group: "ChatGPT" }))];
  const options = !saved || opts.some((x) => x.value === saved) ? opts : [...opts, { value: saved, label: saved.replace(/^codex:/, ""), description: "", group: saved.startsWith("codex:") ? "ChatGPT" : "Claude" }];
  const error = claude.error || codex.error;
  return (
    <label className="field acct-recap">
      <span className="field-label-row">
        <span className="field-label">{t("settings.recapModel")}</span>
        <ModelRefresh kind="claude" also="codex" />
      </span>
      <div className="select-wrap">
        <select value={saved} onChange={(e) => setRecapModel(e.target.value || null)}>
          <option value="">{t("settings.recapSonnet")}</option>
          {(["Claude", "ChatGPT"] as const).map((g) => (
            <optgroup key={g} label={g}>
              {options.filter((x) => x.group === g).map((x) => (
                <option key={x.value} value={x.value} title={x.description}>
                  {x.label}
                </option>
              ))}
            </optgroup>
          ))}
        </select>
        <span className="chev" aria-hidden="true">
          <Icon name="dropdown" size={14} />
        </span>
      </div>
      <span className="field-hint">{error ? error : t("settings.recapModelHint")}</span>
    </label>
  );
}

/** Older recap decisions checked against their messages in the background: on unless turned off. */
function MemoryReview() {
  const { state } = useSnapshot();
  const on = !state?.memory_review_off;
  return (
    <label className="field">
      <span className="field-label-row">
        <input type="checkbox" checked={on} onChange={() => send({ t: "set_memory_review", off: on })} />
        <span className="field-label">{t("settings.memoryReview")}</span>
      </span>
      <span className="field-hint">{t("settings.memoryReviewHint")}</span>
    </label>
  );
}

/** The model a swarm's workers of one kind run on when its leader names only the kind ("claude",
 *  "codex"): any its CLI offers. Unpicked: Sonnet, or Codex's own default. */
function WorkerModel({ kind }: { kind: "claude" | "codex" }) {
  const { state } = useSnapshot();
  const list = useModels(kind);
  const saved = (kind === "claude" ? state?.worker_claude_model : state?.worker_codex_model) ?? "";
  const opts = list.models.filter((x) => x.value);
  // One picked that the CLI no longer lists still shows.
  const options = !saved || opts.some((x) => x.value === saved) ? opts : [...opts, { value: saved, label: saved, description: "" }];
  return (
    <label className="field acct-recap">
      <span className="field-label-row">
        <span className="field-label">{t(kind === "claude" ? "settings.workerClaude" : "settings.workerCodex")}</span>
        <ModelRefresh kind={kind} />
      </span>
      <div className="select-wrap">
        <select value={saved} onChange={(e) => send({ t: "set_worker_model", kind, model: e.target.value || null })}>
          <option value="">{t(kind === "claude" ? "settings.workerSonnet" : "settings.workerCodexDefault")}</option>
          {options.map((x) => (
            <option key={x.value} value={x.value} title={x.description}>
              {x.label}
            </option>
          ))}
        </select>
        <span className="chev" aria-hidden="true">
          <Icon name="dropdown" size={14} />
        </span>
      </div>
      {kind === "codex" && <span className="field-hint">{list.error || t("settings.workerHint")}</span>}
    </label>
  );
}

export function AccountsPane() {
  const accounts = useAccounts();
  const [adding, setAdding] = useState<AgentKind | null>(null);
  // A server being added ("new") or changed (its id).
  const [server, setServer] = useState<string | null>(null);
  const servers = accounts.filter((a) => a.kind === "acp" && a.url);
  const login = (id: string) => send({ t: "account_login", account: id });
  useEffect(() => (send({ t: "accounts_refresh" }), detectLogins()), []);
  return (
    <div className="acct">
      <p className="acct-hint">{t("acct.hint")}</p>
      {KINDS.map(({ kind, name }) => (
        <section key={kind} className="acct-group">
          <h3>{name}</h3>
          {accounts
            .filter((a) => a.kind === kind)
            .map((a) => (
              <Row key={a.id} a={a} all={accounts} same={sameLogin(a, accounts)} onLogin={() => login(a.id)} />
            ))}
          {adding === kind ? (
            <AddAccountChoices kind={kind} />
          ) : (
            <button className="acct-new" onClick={() => setAdding(kind)}>
              {t("acct.add", { name })}
            </button>
          )}
        </section>
      ))}
      <section className="acct-group">
        <h3>{t("server.group")}</h3>
        <p className="acct-hint">{t("server.groupHint")}</p>
        {servers.map((a) => (server === a.id ? <ServerForm key={a.id} a={a} onDone={() => setServer(null)} /> : <ServerRow key={a.id} a={a} onEdit={() => setServer(a.id)} />))}
        {server === "new" ? (
          <ServerForm onDone={() => setServer(null)} />
        ) : (
          <button className="acct-new" onClick={() => setServer("new")}>
            {t("server.add")}
          </button>
        )}
      </section>
      <section className="acct-group">
        <h3>{t("settings.recapGroup")}</h3>
        <RecapModel />
        <MemoryReview />
      </section>
      <section className="acct-group">
        <h3>{t("settings.workerGroup")}</h3>
        <WorkerModel kind="claude" />
        <WorkerModel kind="codex" />
      </section>
    </div>
  );
}
