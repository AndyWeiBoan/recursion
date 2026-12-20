// A chat's settings in a sub-window of its own (a `settings:<chat>` panel): the chat, its agents,
// its project and the extensions, a tab each over one card. Plain rows of a name and its value with
// a hairline between them; what has more to it (a choice, an agent, a list) folds out under its row
// rather than opening a page; a change is saved as it is made (no Save).
import { createContext, Fragment, useContext, useEffect, useState, useSyncExternalStore } from "react";
import { onReconnect, send, useModels, useSnapshot, useWorkspace } from "./client";
import { Avatar, KIND_NAME, modelLabel, useAddAgent } from "./WorkspaceView";
import { appointTaken, openRevoke, useAppointReq } from "./Project";
import { BrandMark } from "./icons";
import { accountLabel } from "./Setup";
import type { AgentKind } from "./types";
import { copyPath, fromHome } from "./clipboard";
import { effortsFor } from "./AgentSettings";
import { GuidePicker, LibraryPicker, McpPicker, fromLayer, useProjectOf } from "./ScopeSettings";
import { layered, type Overrides } from "./PickList";
import { openSettings } from "./Settings";
import { FloatMenu } from "./SessionTree";
import { t } from "./i18n";
import { Icon, type IconName } from "./icons";
import { chatsOf, leaves, PERM_MODES, type ChatSettings, type Member, type PermMode, type ProjectLimits, type Session } from "./types";

/** What the window shows: the chat, its agents, one of them (by id), adding one, its project, or the extensions. */
export type SettingsPage = "chat" | "agents" | "add" | "project" | "ext" | { member: string };

// The page to open on, set by whoever opens the window (the agent's ⚙, the project's menu…).
const pages = new Map<string, SettingsPage>();
const subs = new Set<() => void>();
const pageOf = (chat: string) => pages.get(chat) ?? "chat";
// Each chat's way through its settings pages, for ‹ and › (as Claude's app goes back and forward).
const back = new Map<string, SettingsPage[]>();
const fwd = new Map<string, SettingsPage[]>();
let version = 0;
function setPage(chat: string, p: SettingsPage, push = true) {
  const cur = pages.get(chat);
  if (push && cur !== undefined && JSON.stringify(cur) !== JSON.stringify(p)) {
    back.set(chat, [...(back.get(chat) ?? []), cur]);
    fwd.set(chat, []);
  }
  pages.set(chat, p);
  version++;
  subs.forEach((f) => f());
}
/** One page back in chat `chat`'s settings; false when it is on the first one. */
export function settingsBack(chat: string) {
  const b = back.get(chat) ?? [];
  if (!b.length) return false;
  fwd.set(chat, [pages.get(chat) ?? "chat", ...(fwd.get(chat) ?? [])]);
  back.set(chat, b.slice(0, -1));
  setPage(chat, b[b.length - 1], false);
  return true;
}
/** One page forward again; false when there is none. */
export function settingsForward(chat: string) {
  const f = fwd.get(chat) ?? [];
  if (!f.length) return false;
  back.set(chat, [...(back.get(chat) ?? []), pages.get(chat) ?? "chat"]);
  fwd.set(chat, f.slice(1));
  setPage(chat, f[0], false);
  return true;
}
export const settingsCanForward = (chat: string) => (fwd.get(chat) ?? []).length > 0;
export const settingsCanBack = (chat: string) => (back.get(chat) ?? []).length > 0;
export function useSettingsNav() {
  return useSyncExternalStore(
    (f) => (subs.add(f), () => subs.delete(f)),
    () => version,
  );
}

/** Open chat `chat`'s settings window (or bring it to the front) on page `page`. */
export function openSettingsWindow(chat: string, page: SettingsPage = "chat") {
  back.set(chat, []);
  fwd.set(chat, []);
  setPage(chat, page, false);
  send({ t: "settings_open_window", panel: chat });
}

const LIMITS: (number | null)[] = [null, 50, 70, 80, 90];

// Esc folds up the innermost open row (a choice inside an agent before the agent), one press each.
const escStack: (() => void)[] = [];
let escOn = false;
function useEscClose(open: boolean, close: () => void) {
  useEffect(() => {
    if (!open) return;
    if (!escOn) {
      escOn = true;
      window.addEventListener(
        "keydown",
        (e) => {
          if (e.key !== "Escape" || !escStack.length) return;
          const at = e.target as HTMLElement | null;
          if (at && at !== document.body && !at.closest?.(".sw-win")) return;
          e.preventDefault();
          e.stopPropagation();
          escStack[escStack.length - 1]();
        },
        true,
      );
    }
    const f = () => close();
    escStack.push(f);
    return () => {
      const i = escStack.lastIndexOf(f);
      if (i >= 0) escStack.splice(i, 1);
    };
  }, [open]);
}

/** Rows that fold out below themselves, one at a time in a scope (opening one folds the other). */
const FoldCtx = createContext<{ open: string | null; toggle: (k: string) => void; close: () => void }>({ open: null, toggle: () => {}, close: () => {} });
function FoldScope({ children }: { children: React.ReactNode }) {
  const [open, setOpen] = useState<string | null>(null);
  useEscClose(open !== null, () => setOpen(null));
  return <FoldCtx.Provider value={{ open, toggle: (k) => setOpen((o) => (o === k ? null : k)), close: () => setOpen(null) }}>{children}</FoldCtx.Provider>;
}

/** A row that opens what is under it in place (no page to go to, no way back to find). */
function Fold({ id, icon, k, value, dim, children }: { id: string; icon: IconName | React.ReactNode; k: string; value?: React.ReactNode; dim?: boolean; children: React.ReactNode }) {
  const f = useContext(FoldCtx);
  const on = f.open === id;
  return (
    <>
      <button type="button" className={`sw-row sw-go${on ? " sw-open sw-folded" : ""}`} aria-expanded={on} onClick={() => f.toggle(id)}>
        {typeof icon === "string" ? <Icon name={icon as IconName} size={17} /> : icon}
        <span className={`sw-k${dim ? " dim" : ""}`}>{k}</span>
        {value !== undefined && <span className="sw-v" title={typeof value === "string" ? value : undefined}>{value}</span>}
        <Icon name="expand" size={14} className="sw-chev" />
      </button>
      {on && <div className="sw-fold sw-folded">{children}</div>}
    </>
  );
}

/** One of a few: the row shows the one picked; folded out, a line each (its note under it), a tick
 *  at the picked one; picking folds it up again. */
function Choose({ id, icon, k, value, options, onChange, hint }: { id: string; icon: IconName; k: string; value: string; options: { value: string; label: string; title?: string }[]; onChange: (v: string) => void; hint?: React.ReactNode }) {
  const f = useContext(FoldCtx);
  const cur = options.find((o) => o.value === value);
  return (
    <Fold id={id} icon={icon} k={k} value={cur?.label ?? value}>
      <div role="radiogroup" aria-label={k}>
        {options.map((o) => (
          <button key={o.value} type="button" role="radio" aria-checked={o.value === value} className={`sw-opt${o.value === value ? " on" : ""}`} onClick={() => (onChange(o.value), f.close())}>
            <Icon name="check" size={14} />
            <span className="sw-opt-l">
              {o.label}
              {o.title && <small>{o.title}</small>}
            </span>
          </button>
        ))}
      </div>
      {hint && <div className="sw-fold-hint">{hint}</div>}
    </Fold>
  );
}

/** One of many (a model): the row shows the one picked; a click drops a menu of them under it. */
function Drop({ icon, k, value, options, onChange, notes, warn }: { icon: IconName; k: string; value: string; options: { value: string; label: string; title?: string }[]; onChange: (v: string) => void; /** Each one's note under it, not only on hover. */ notes?: boolean; /** The one picked asks for care: a mark by it, its note on hover. */ warn?: string }) {
  const [at, setAt] = useState<HTMLElement | null>(null);
  const cur = options.find((o) => o.value === value);
  return (
    <>
      <button type="button" className={`sw-row sw-go sw-drop${at ? " sw-open" : ""}`} aria-haspopup="listbox" aria-expanded={!!at} onClick={(e) => setAt(at ? null : (e.currentTarget.querySelector<HTMLElement>(".sw-drop-at") ?? e.currentTarget))}>
        <Icon name={icon} size={17} />
        <span className="sw-k">{k}</span>
        <span className={`sw-v sw-drop-at${warn ? " sw-warn" : ""}`} title={warn}>
          {warn && <Icon name="warn" size={13} />}
          {cur?.label ?? value}
        </span>
        <Icon name="expand" size={14} className="sw-chev" />
      </button>
      {at && (
        <FloatMenu anchor={at} onClose={() => setAt(null)} className="sw-drop-menu" stay>
          {options.map((o) => (
            <button key={o.value} type="button" role="option" aria-selected={o.value === value} className={`menu-check${o.value === value ? " on" : ""}${notes ? " sw-drop-noted" : ""}`} title={(!notes && o.title) || undefined} onClick={() => (setAt(null), onChange(o.value))}>
              {o.label}
              {notes && o.title && <small>{o.title}</small>}
            </button>
          ))}
        </FloatMenu>
      )}
    </>
  );
}

export function SettingsWindow({ chat }: { chat: string }) {
  const page = useSyncExternalStore(
    (f) => (subs.add(f), () => subs.delete(f)),
    () => pageOf(chat),
  );
  const ws = useWorkspace(chat);
  // Its chat's state, asked for here too: opened again after a reload, the window may be the only
  // thing showing that chat (it stayed blank, waiting for the chat's own view to ask).
  useEffect(() => {
    send({ t: "ws_attach", panel: chat });
    const off = onReconnect(() => send({ t: "ws_attach", panel: chat }));
    return () => {
      off();
    };
  }, [chat]);
  const members = (ws?.members ?? []).filter((m) => !m.temp_run);
  const project = useProjectOf(chat);
  const on = (p: SettingsPage) => page === p;
  if (!ws) return <div className="sw-win" />;
  return (
    <div className="sw-win">
      {/* Which settings: as tabs over one centred card, like a new chat's card. */}
      <nav className="sw-tabs">
        <button className={on("chat") ? "on" : ""} onClick={() => setPage(chat, "chat")}>
          {t("sw.chat")}
        </button>
        {/* The agents: one tab, a row each that folds out its settings (and one to add one). */}
        <button className={page === "agents" || page === "add" || typeof page === "object" ? "on" : ""} onClick={() => setPage(chat, "agents")}>
          {t("agents.title")}
        </button>
        <button className={on("project") ? "on" : ""} onClick={() => setPage(chat, "project")}>
          {t("sw.project")}
        </button>
        <button className={on("ext") ? "on" : ""} onClick={() => setPage(chat, "ext")}>
          {t("ext.short")}
        </button>
      </nav>
      <div className="sw-main">
        {page === "chat" ? (
          <ChatPage chat={chat} />
        ) : page === "project" ? (
          project.session ? <ProjectPage key={project.session.id} id={project.session.id} /> : null
        ) : page === "ext" ? (
          <ExtPage chat={chat} />
        ) : (
          <AgentsPage chat={chat} members={members} page={page} />
        )}
      </div>
    </div>
  );
}

/** One row: its name at the left, its value (or control) at the right. */
function Row({ k, icon, children, dim }: { k: string; icon: IconName; children?: React.ReactNode; dim?: boolean }) {
  return (
    <div className="sw-row">
      <Icon name={icon} size={17} />
      <span className={`sw-k${dim ? " dim" : ""}`}>{k}</span>
      {children}
    </div>
  );
}

/** A text kept as typed and saved when it is left (blur), as Claude's settings do. */
function useDraft(value: string, save: (v: string) => void) {
  const [v, setV] = useState(value);
  useEffect(() => setV(value), [value]);
  return { value: v, onChange: (e: { target: { value: string } }) => setV(e.target.value), onBlur: () => v.trim() !== value.trim() && save(v.trim()) };
}

function ChatPage({ chat }: { chat: string }) {
  const ws = useWorkspace(chat);
  const title = useSnapshot().state?.panels[chat]?.title;
  const cur: ChatSettings = ws?.settings ?? { name: "", rules: "" };
  const save = (patch: Partial<ChatSettings>) => send({ t: "ws_settings", panel: chat, settings: { ...cur, name: title ?? cur.name, ...patch } });
  const name = useDraft(title ?? cur.name, (v) => save({ name: v }));
  const rules = useDraft(cur.rules, (v) => save({ rules: v }));
  const limit = cur.usage_limit ?? null;
  return (
    <div className="sw-card">
      <FoldScope>
        <Row icon="chat" k={t("scope.chatName")}>
          <input className="sw-input" {...name} placeholder={t("kind.workspace")} onKeyDown={(e) => e.key === "Enter" && e.currentTarget.blur()} />
        </Row>
        <Choose
          id="limit"
          icon="usage"
          k={t("scope.usageLimit")}
          value={limit === null ? "" : String(limit)}
          onChange={(v) => save({ usage_limit: v ? Number(v) : undefined })}
          options={LIMITS.map((p) => ({ value: p === null ? "" : String(p), label: p === null ? t("scope.noLimit") : `${p}%` }))}
          hint={t("scope.usageHint")}
        />
        <div className="sw-row sw-col">
          <span className="sw-k"><Icon name="note" size={17} /> {t("scope.rules")}</span>
          <textarea className="sw-text" rows={5} {...rules} placeholder={t("scope.rulesPlaceholder")} />
        </div>
      </FoldScope>
    </div>
  );
}

/** The chat's agents: a row each (face, name, model) that folds out its settings right under it,
 *  one at a time; the last row folds out a new one's. Which is open is the window's page, so the
 *  agent's ⚙ opens on its own, and ‹ › go through them. */
function AgentsPage({ chat, members, page }: { chat: string; members: Member[]; page: SettingsPage }) {
  const open = page === "add" ? "add" : typeof page === "object" ? page.member : null;
  useEscClose(open !== null, () => setPage(chat, "agents"));
  return (
    <div className="sw-card">
      {members.map((m) => {
        const on = open === m.id;
        return (
          <Fragment key={m.id}>
            <button type="button" className={`sw-row sw-go${on ? " sw-open" : ""}`} aria-expanded={on} onClick={() => setPage(chat, on ? "agents" : { member: m.id })}>
              <Avatar m={m} size={20} />
              <span className="sw-k">@{m.alias}</span>
              <span className="sw-v">
                {modelLabel(m)}
                {m.muted ? ` · ${t("agent.mute")}` : ""}
              </span>
              <Icon name="expand" size={14} className="sw-chev" />
            </button>
            {on && (
              <div className="sw-nest">
                <FoldScope>
                  <AgentBody key={m.id} chat={chat} m={m} />
                </FoldScope>
              </div>
            )}
          </Fragment>
        );
      })}
      <button type="button" className={`sw-row sw-go${open === "add" ? " sw-open" : ""}`} aria-expanded={open === "add"} onClick={() => setPage(chat, open === "add" ? "agents" : "add")}>
        <Icon name="add" size={17} />
        <span className="sw-k dim">{t("agent.addShort")}</span>
        <Icon name="expand" size={14} className="sw-chev" />
      </button>
      {open === "add" && (
        <div className="sw-nest">
          <FoldScope>
            <AddAgentBody chat={chat} />
          </FoldScope>
        </div>
      )}
    </div>
  );
}

/** One more agent, in the same rows as an agent's own: the kind, its name, account, model and
 *  permissions (and the chat it joins, when the project has more). */
function AddAgentBody({ chat }: { chat: string }) {
  const f = useAddAgent(chat);
  const kinds: AgentKind[] = ["claude", "codex", "acp"];
  const modelOptions =
    f.kind === "acp"
      ? f.served?.models.length
        ? f.served.models.map((x) => ({ value: x.id, label: x.loaded ? `${x.id} · ${t("server.loaded")}` : x.id }))
        : [{ value: "", label: f.served?.loading ? t("server.asking") : t("server.noModels") }]
      : f.options.map((x) => ({ value: x.value, label: x.label, title: x.description }));
  const hint = PERM_MODES.find((p) => p.id === f.mode)?.hint;
  const acctLabel = (a: (typeof f.accounts)[number]) => accountLabel(a) + (!a.logged_in ? t(a.kind === "acp" ? "server.downParen" : "acct.notLoggedInParen") : a.expired ? t("acct.expiredParen") : "");
  return (
    <>
      {f.chats.length > 1 && <Choose id="which" icon="chat" k={t("agent.whichChat")} value={f.target} onChange={f.changeTarget} options={f.chats.map((c) => ({ value: c.panel, label: c.label }))} />}
      <Row icon="agents" k={t("agent.kind")}>
        <span className="sw-seg" role="radiogroup" aria-label={t("agent.kind")}>
          {kinds.map((k) => (
            <button key={k} type="button" role="radio" aria-checked={f.kind === k} className={f.kind === k ? "on" : ""} disabled={!f.usable(k)} title={f.usable(k) ? undefined : t("agent.noAccountOfKind", { name: KIND_NAME[k] })} onClick={() => f.changeKind(k)}>
              <BrandMark kind={k} size={14} /> {KIND_NAME[k]}
            </button>
          ))}
        </span>
      </Row>
      <Row icon="user" k={t("agent.alias")}>
        <input className="sw-input" value={f.alias} spellCheck={false} autoComplete="off" onChange={(e) => (f.setAlias(e.target.value.replace(/^@/, "")), f.setTouched(true))} />
      </Row>
      {(f.accounts.length > 1 || f.kind === "acp") && f.accounts.length > 0 ? (
        <Choose id="acct" icon="key" k={f.kind === "acp" ? t("server.one") : t("settings.accounts")} value={f.pickedAccount?.id ?? ""} onChange={f.setAccount} options={f.accounts.map((a) => ({ value: a.id, label: acctLabel(a) }))} />
      ) : f.pickedAccount ? (
        <Row icon="key" k={t("settings.accounts")}>
          <span className="sw-v">{accountLabel(f.pickedAccount)}</span>
        </Row>
      ) : (
        <Row icon="key" k={t("settings.accounts")}>
          <span className="sw-v warn">{t("acct.noneOfKind", { name: KIND_NAME[f.kind] })}</span>
        </Row>
      )}
      <Drop icon="skill" k={t("agent.model")} value={f.kind === "acp" ? f.servedModel : f.model} onChange={f.setModel} options={modelOptions} />
      <Drop icon={f.mode} k={t("perm.title")} value={f.mode} onChange={(v) => f.setMode(v as PermMode)} options={PERM_MODES.map((p) => ({ value: p.id, label: p.label, title: p.hint }))} notes warn={f.mode === "auto" ? hint : undefined} />
      <div className="sw-row sw-foot">
        {/* The chat is named in its own row above; repeated here a long name ran into the buttons. */}
        <span className="sw-k" />
        <button type="button" className="sw-quiet" onClick={() => setPage(chat, "agents")}>
          {t("common.cancel")}
        </button>
        <button type="button" className="sw-primary" disabled={!f.ready} onClick={() => f.submit(() => setPage(chat, "agents"))}>
          {t("agent.join", { alias: f.alias.trim() || "…" })}
        </button>
      </div>
    </>
  );
}

/** An agent's settings, folded out under its row. */
function AgentBody({ chat, m }: { chat: string; m: Member }) {
  const list = useModels(m.kind);
  const model = m.model ?? "";
  const options = list.models.some((x) => x.value === model) ? list.models : [...list.models, { value: model, label: model || t("agent.defaultModel"), description: "", efforts: [] }];
  const { efforts, def } = effortsFor(m, options, model);
  const save = (patch: { model?: string | null; effort?: string | null; mode?: PermMode; prompt?: string; alias?: string } & Partial<Pick<Member, "guides" | "mcp" | "skills" | "rule_picks">>) =>
    send({ t: "ws_agent_settings", panel: chat, member: m.id, alias: m.alias, model: m.model ?? null, effort: m.effort ?? null, prompt: m.prompt ?? "", mode: m.mode ?? "edits", guides: m.guides ?? {}, mcp: m.mcp ?? {}, skills: m.skills ?? {}, rule_picks: m.rule_picks ?? {}, ...patch });
  const prompt = useDraft(m.prompt ?? "", (v) => save({ prompt: v }));
  const alias = useDraft(m.alias, (v) => v && save({ alias: v.replace(/^@/, "") }));
  const mode = m.mode ?? "edits";
  const f = useContext(FoldCtx);
  return (
    <>
      <Row icon="user" k={t("agent.alias")}>
        <input className="sw-input" {...alias} spellCheck={false} onKeyDown={(e) => e.key === "Enter" && e.currentTarget.blur()} />
      </Row>
      <Drop
        icon="skill"
        k={t("agent.model")}
        value={model}
        onChange={(v) => {
          const next = options.find((x) => x.value === v)?.efforts ?? [];
          save({ model: v || null, ...(m.effort && !next.includes(m.effort) ? { effort: null } : {}) });
        }}
        options={options.map((x) => ({ value: x.value, label: x.label, title: x.description }))}
      />
      {efforts.length > 0 && <Drop icon="clock" k={t("agent.effort")} value={m.effort || def || ""} onChange={(e) => save({ effort: e === def ? null : e })} options={efforts.map((e) => ({ value: e, label: e }))} />}
      <Drop icon={mode} k={t("perm.title")} value={mode} onChange={(v) => save({ mode: v as PermMode })} options={PERM_MODES.map((p) => ({ value: p.id, label: p.label, title: p.hint }))} notes warn={mode === "auto" ? PERM_MODES.find((p) => p.id === "auto")?.hint : undefined} />
      <Row icon={m.muted ? "muted" : "unmuted"} k={t("agent.mute")}>
        <button type="button" role="switch" aria-checked={!!m.muted} className={`dlg-switch${m.muted ? " on" : ""}`} onClick={() => send({ t: "ws_mute", panel: chat, member: m.id, on: !m.muted })} />
      </Row>
      <AgentExt chat={chat} m={m} save={save} />
      <div className="sw-row sw-col">
        <span className="sw-k"><Icon name="note" size={17} /> {t("agent.prompt")}</span>
        <textarea className="sw-text" rows={3} {...prompt} placeholder={t("agent.promptPlaceholder")} />
      </div>
      <Fold id="rm" icon="close" k={t("agent.remove", { alias: m.alias })} dim>
        <div className="sw-confirm">
          <span className="f1">{t("agent.removeAsk", { alias: m.alias })}</span>
          <button type="button" className="sw-quiet" onClick={() => f.close()}>
            {t("common.cancel")}
          </button>
          <button type="button" className="sw-primary" onClick={() => (setPage(chat, "agents"), send({ t: "ws_remove_agent", panel: chat, member: m.id }))}>
            {t("agent.removeShort")}
          </button>
        </div>
      </Fold>
    </>
  );
}

function ProjectPage({ id }: { id: string }) {
  const s = useSnapshot().state?.sessions.find((x) => x.id === id);
  const save = (prompt: string) => s && send({ t: "session_settings", session: id, cwd: s.cwd, defaults: {}, mcp: s.mcp ?? [], skills: s.skills ?? [], rules: s.rules ?? [], prompt });
  const name = useDraft(s?.name ?? "", (v) => v && send({ t: "session_rename", session: id, name: v }));
  const prompt = useDraft(s?.prompt ?? "", save);
  if (!s) return null;
  return (
    <>
      <div className="sw-card">
      <Row icon="folder" k={t("sw.name")}>
        <input className="sw-input" {...name} onKeyDown={(e) => e.key === "Enter" && e.currentTarget.blur()} />
      </Row>
      <Row icon="copy" k={t("path.folder")}>
        <button type="button" className="sw-value" title={t("path.copy")} onClick={() => void copyPath(s.cwd)}>
          {fromHome(s.cwd) ?? s.cwd}
        </button>
      </Row>
      <div className="sw-row sw-col">
        <span className="sw-k"><Icon name="note" size={17} /> {t("scope.prompt")}</span>
        <textarea className="sw-text" rows={6} {...prompt} placeholder={t("scope.promptPlaceholder")} />
      </div>
      </div>
      {!s.home && <ProjectAgentCard s={s} />}
    </>
  );
}

/** Project mode, as the mock has it: who the project agent is (appoint, another, take back) and how
 *  many workers its tasks may have at once. A row each, folding out in place; a change holds at once. */
function ProjectAgentCard({ s }: { s: Session }) {
  const agentWs = useWorkspace(s.agent?.chat ?? "");
  // The appointing rows, folded out under the agent's row (asked for from elsewhere too).
  const [form, setForm] = useState<{ swap: boolean } | null>(null);
  const req = useAppointReq();
  useEffect(() => {
    if (req?.session !== s.id) return;
    setForm({ swap: req.swap });
    appointTaken();
  }, [req, s.id]);
  const lim: ProjectLimits = { workers: 5, per_goal: 2, quota_left: 10, kinds: [], ...(s.limits ?? {}) };
  const setLim = (patch: Partial<ProjectLimits>) => send({ t: "project_limits_set", session: s.id, limits: { ...lim, ...patch } });
  const agent = s.agent ? agentWs?.members.find((m) => m.id === s.agent!.member) : undefined;
  const nums = (vals: number[], unit: string) => vals.map((n) => ({ value: String(n), label: `${n}${unit}` }));
  const who: [string, string][] = [["claude", "Claude"], ["codex", "Codex"], ["script", t("pm.script")]];
  const on = (k: string) => !lim.kinds?.length || lim.kinds.includes(k);
  const flip = (k: string) => {
    const cur = who.map(([x]) => x).filter(on);
    const next = cur.includes(k) ? cur.filter((x) => x !== k) : [...cur, k];
    setLim({ kinds: next.length === who.length ? [] : next });
  };
  return (
    <>
      <div className="sw-h">{t("pm.set.title")}<span className="sw-newb">{t("pm.new")}</span></div>
      <div className="sw-card">
        <FoldScope>
          {s.agent ? (
            <Fold id="pm-agent" icon="agents" k={t("pm.set.agent")} value={agent ? <><BrandMark kind={agent.kind} size={14} /> {agent.kind === "codex" ? "Codex" : "Claude"} <span className="dim">{agent.model ?? ""}</span></> : t("pm.none")}>
              <AgentActs onSwap={() => setForm({ swap: true })} onClear={() => openRevoke(s.id)} />
            </Fold>
          ) : (
            <button type="button" className={`sw-row sw-go${form ? " sw-open" : ""}`} aria-expanded={!!form} onClick={() => setForm(form ? null : { swap: false })}>
              <Icon name="agents" size={17} />
              <span className="sw-k">{t("pm.set.agent")}</span>
              <span className="sw-v">{t("pm.none")}</span>
              <Icon name="expand" size={14} className="sw-chev" />
            </button>
          )}
          {form && (
            <div className="sw-nest">
              <FoldScope>
                <AppointBody s={s} swap={form.swap} done={() => setForm(null)} />
              </FoldScope>
            </div>
          )}
          {agent && <Drop icon={agent.mode ?? "edits"} k={t("pm.set.agentMode")} value={agent.mode ?? "edits"} onChange={(v) => send({ t: "ws_set_mode", panel: s.agent!.chat, member: agent.id, mode: v as PermMode })} options={PERM_MODES.map((p) => ({ value: p.id, label: p.label, title: p.hint }))} notes warn={agent.mode === "auto" ? PERM_MODES.find((p) => p.id === "auto")?.hint : undefined} />}
          <Drop icon={lim.worker_mode ?? agent?.mode ?? "edits"} k={t("pm.set.workerMode")} value={lim.worker_mode ?? ""} onChange={(v) => setLim({ worker_mode: (v || null) as PermMode | null })} options={[{ value: "", label: t("pm.set.likeAgent"), title: t("pm.set.likeAgentHint") }, ...PERM_MODES.map((p) => ({ value: p.id, label: p.label, title: p.hint }))]} notes warn={lim.worker_mode === "auto" ? PERM_MODES.find((p) => p.id === "auto")?.hint : undefined} />
          <Choose id="pm-workers" icon="workflow" k={t("pm.set.workers")} value={String(lim.workers)} options={nums([1, 2, 3, 4, 5, 6, 8], t("pm.unitN"))} onChange={(v) => setLim({ workers: Number(v) })} />
          <Choose id="pm-goal" icon="splitRight" k={t("pm.set.perGoal")} value={String(lim.per_goal)} options={nums([1, 2, 3, 4], t("pm.unitN"))} onChange={(v) => setLim({ per_goal: Number(v) })} />
          <Choose id="pm-quota" icon="usage" k={t("pm.set.quota")} value={String(lim.quota_left)} options={nums([0, 5, 10, 20, 30], "%")} onChange={(v) => setLim({ quota_left: Number(v) })} />
          <Fold id="pm-kinds" icon="check" k={t("pm.set.kinds")} value={who.filter(([k]) => on(k)).map(([, l]) => l).join(t("common.listSep")) || t("pm.none")}>
            {who.map(([k, l]) => (
              <button key={k} type="button" role="checkbox" aria-checked={on(k)} className={`sw-opt${on(k) ? " on" : ""}`} onClick={() => flip(k)}>
                <Icon name="check" size={14} />
                <span className="sw-opt-l">{l}</span>
              </button>
            ))}
          </Fold>
        </FoldScope>
      </div>
      <div className="sw-hint">{t("pm.set.hint")}</div>
    </>
  );
}

/** The project agent's row folded out: another in its place, or take it back. */
function AgentActs({ onSwap, onClear }: { onSwap: () => void; onClear: () => void }) {
  const f = useContext(FoldCtx);
  return (
    <>
      <button type="button" className="sw-opt" onClick={() => (f.close(), onSwap())}><span className="sw-opt-l">{t("pm.set.swap")}</span></button>
      <button type="button" className="sw-opt" onClick={() => (f.close(), onClear())}><span className="sw-opt-l danger">{t("pm.set.clear")}</span></button>
    </>
  );
}

/** Appointing the project agent: the rows adding an agent has (its kind, account, model), what
 *  happens in a line, and the same buttons. */
function AppointBody({ s, swap, done }: { s: Session; swap: boolean; done: () => void }) {
  const { state } = useSnapshot();
  const chats = state ? s.windows.flatMap((w) => leaves(w.root)).filter((p) => state.panels[p]?.kind === "workspace" && !state.panels[p]?.task) : [];
  const f = useAddAgent(s.agent?.chat ?? chats[0] ?? "");
  const kinds: AgentKind[] = ["claude", "codex"];
  useEffect(() => {
    if (f.kind === "acp") f.changeKind(f.usable("claude") ? "claude" : "codex");
  }, [f.kind]);
  const others = chats.filter((c) => c !== s.agent?.chat).length;
  const acctLabel = (a: (typeof f.accounts)[number]) => accountLabel(a) + (!a.logged_in ? t("acct.notLoggedInParen") : a.expired ? t("acct.expiredParen") : "");
  return (
    <>
      <Row icon="agents" k={t("agent.kind")}>
        <span className="sw-seg" role="radiogroup" aria-label={t("agent.kind")}>
          {kinds.map((k) => (
            <button key={k} type="button" role="radio" aria-checked={f.kind === k} className={f.kind === k ? "on" : ""} disabled={!f.usable(k)} title={f.usable(k) ? undefined : t("agent.noAccountOfKind", { name: KIND_NAME[k] })} onClick={() => f.changeKind(k)}>
              <BrandMark kind={k} size={14} /> {KIND_NAME[k]}
            </button>
          ))}
        </span>
      </Row>
      {f.accounts.length > 1 ? (
        <Choose id="pm-acct" icon="key" k={t("settings.accounts")} value={f.pickedAccount?.id ?? ""} onChange={f.setAccount} options={f.accounts.map((a) => ({ value: a.id, label: acctLabel(a) }))} />
      ) : (
        <Row icon="key" k={t("settings.accounts")}>
          {f.pickedAccount ? <span className="sw-v">{accountLabel(f.pickedAccount)}</span> : <span className="sw-v warn">{t("acct.noneOfKind", { name: KIND_NAME[f.kind] })}</span>}
        </Row>
      )}
      <Drop icon="skill" k={t("agent.model")} value={f.model} onChange={f.setModel} options={f.options.map((x) => ({ value: x.value, label: x.label, title: x.description }))} />
      <div className="sw-hint">{swap ? t("pm.appoint.swapNote") : t("pm.appoint.note", { n: others })}</div>
      <div className="sw-row sw-foot">
        <span className="sw-k" />
        <button type="button" className="sw-quiet" onClick={done}>
          {t("common.cancel")}
        </button>
        <button
          type="button"
          className="sw-primary"
          disabled={!f.pickedAccount}
          onClick={() => {
            if (swap) send({ t: "project_agent_clear", session: s.id });
            send({ t: "project_agent_set", session: s.id, kind: f.kind, model: f.model || null, account: f.pickedAccount?.id ?? null });
            done();
          }}
        >
          {t(swap ? "pm.set.swap" : "pm.assign")}
        </button>
      </div>
    </>
  );
}

/** One agent's extensions, on top of the chat's (and so the project's): the same rows as the
 *  Extensions page, folding out the same lists. */
function AgentExt({ chat, m, save }: { chat: string; m: Member; save: (patch: Partial<Pick<Member, "guides" | "mcp" | "skills" | "rule_picks">>) => void }) {
  const ws = useWorkspace(chat);
  const cs = ws?.settings;
  const project = useProjectOf(chat);
  const base = { guides: layered(project.guides, [cs?.guides]), mcp: layered(project.mcp, [cs?.mcp]), skills: layered(project.skills, [cs?.skills]), rule_picks: layered(project.rules, [cs?.rule_picks]) };
  const own = (field: "guides" | "mcp" | "skills" | "rule_picks") => ({ base: base[field], from: fromLayer(cs?.[field]), own: m[field] ?? {}, onOwn: (o: Overrides) => save({ [field]: o }) });
  const n = (k: number | undefined) => (k === undefined ? undefined : t("ext.nOn", { n: k }));
  return (
    <>
      <Fold id="skill" icon="skill" k="Skills" value={n(layered(base.skills, [m.skills]).length)}>
        <div className="sw-ext sw-ext-fold">
          <LibraryPicker key="skill" kind="skill" layer={own("skills")} onManage={() => openSettings("mcp", "skill")} />
        </div>
      </Fold>
      <Fold id="mcp" icon="plug" k="MCP" value={n(layered(base.mcp, [m.mcp]).length)}>
        <div className="sw-ext sw-ext-fold">
          <McpPicker layer={own("mcp")} onManage={() => openSettings("mcp", "mcp")} />
        </div>
      </Fold>
      <Fold id="guides" icon="doc" k={t("scope.guidesTab")} value={n(project.found ? layered(base.guides, [m.guides]).filter((p) => project.found!.some((f) => f.path === p)).length : undefined)}>
        <div className="sw-ext sw-ext-fold">
          <GuidePicker session={project.session?.id ?? ""} found={project.found} layer={own("guides")} />
        </div>
      </Fold>
      <Fold id="rule" icon="flag" k={t("lib.rules")} value={n(layered(base.rule_picks, [m.rule_picks]).length)}>
        <div className="sw-ext sw-ext-fold">
          <LibraryPicker key="rule" kind="rule" layer={own("rule_picks")} onManage={() => openSettings("mcp", "rule")} />
        </div>
      </Fold>
    </>
  );
}

/** The chat's extensions: what its agents may use, on top of the project's. A row per kind with how
 *  many are on, folding out its list (a switch each) in place. */
function ExtPage({ chat }: { chat: string }) {
  const ws = useWorkspace(chat);
  const title = useSnapshot().state?.panels[chat]?.title;
  const cur: ChatSettings = ws?.settings ?? { name: "", rules: "" };
  const project = useProjectOf(chat);
  const from = fromLayer();
  const save = (patch: Partial<ChatSettings>) => send({ t: "ws_settings", panel: chat, settings: { ...cur, name: title ?? cur.name, ...patch } });
  const own = (field: "guides" | "mcp" | "skills" | "rule_picks") => ({ base: field === "guides" ? project.guides : field === "mcp" ? project.mcp : field === "skills" ? project.skills : project.rules, from, own: cur[field] ?? {}, onOwn: (o: Overrides) => save({ [field]: o }) });
  const n = (k: number | undefined) => (k === undefined ? undefined : t("ext.nOn", { n: k }));
  return (
    <div className="sw-card">
      <FoldScope>
        <Fold id="skill" icon="skill" k="Skills" value={n(layered(project.skills, [cur.skills]).length)}>
          <div className="sw-ext sw-ext-fold">
            <LibraryPicker key="skill" kind="skill" layer={own("skills")} onManage={() => openSettings("mcp", "skill")} />
          </div>
        </Fold>
        <Fold id="mcp" icon="plug" k="MCP" value={n(layered(project.mcp, [cur.mcp]).length)}>
          <div className="sw-ext sw-ext-fold">
            <McpPicker layer={own("mcp")} onManage={() => openSettings("mcp", "mcp")} />
          </div>
        </Fold>
        <Fold id="guides" icon="doc" k={t("scope.guidesTab")} value={n(project.found ? layered(project.guides, [cur.guides]).filter((p) => project.found!.some((f) => f.path === p)).length : undefined)}>
          <div className="sw-ext sw-ext-fold">
            <GuidePicker session={project.session?.id ?? ""} found={project.found} layer={own("guides")} />
          </div>
        </Fold>
        <Fold id="rule" icon="flag" k={t("lib.rules")} value={n(layered(project.rules, [cur.rule_picks]).length)}>
          <div className="sw-ext sw-ext-fold">
            <LibraryPicker key="rule" kind="rule" layer={own("rule_picks")} onManage={() => openSettings("mcp", "rule")} />
          </div>
        </Fold>
      </FoldScope>
    </div>
  );
}

/** A chat of session `id` to anchor its settings window on: the one on screen, else the first. */
export function chatOfSession(state: ReturnType<typeof useSnapshot>["state"], id: string): string | null {
  const s = state?.sessions.find((x) => x.id === id);
  if (!s || !state) return null;
  const chats = chatsOf(s, state);
  return chats[0]?.panel ?? null;
}
