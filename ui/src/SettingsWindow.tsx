// A chat's settings in a sub-window of its own (a `settings:<chat>` panel): the chat, each of its
// agents, its project and the extensions, one page each, picked at the left. Plain rows of a
// name and its value with a hairline between them; a change is saved as it is made (no Save).
import { useEffect, useState, useSyncExternalStore } from "react";
import { onReconnect, send, useModels, useSnapshot, useWorkspace } from "./client";
import { Avatar, KIND_NAME, modelLabel, useAddAgent } from "./WorkspaceView";
import { BrandMark } from "./icons";
import { accountLabel } from "./Setup";
import type { AgentKind } from "./types";
import { copyPath, fromHome } from "./clipboard";
import { effortsFor, Picker } from "./AgentSettings";
import { GuidePicker, LibraryPicker, McpPicker, fromLayer, useProjectOf } from "./ScopeSettings";
import { PickTabs, layered, type Overrides } from "./PickList";
import { openSettings } from "./Settings";
import { t } from "./i18n";
import { Icon, type IconName } from "./icons";
import { chatsOf, PERM_MODES, type ChatSettings, type Member, type PermMode } from "./types";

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
  const member = typeof page === "object" ? members.find((m) => m.id === page.member) : undefined;
  if (!ws) return <div className="sw-win" />;
  return (
    <div className="sw-win">
      {/* Which settings: as tabs over one centred card, like a new chat's card. */}
      <nav className="sw-tabs">
        <button className={on("chat") ? "on" : ""} onClick={() => setPage(chat, "chat")}>
          {t("sw.chat")}
        </button>
        {/* The agents: one tab, a list of them, each opening its own page (one level down). */}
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
        ) : page === "add" ? (
          <AddAgentPage chat={chat} />
        ) : page === "agents" || !member ? (
          <AgentsPage chat={chat} members={members} />
        ) : member ? (
          <AgentPage key={member.id} chat={chat} m={member} />
        ) : (
          <ChatPage chat={chat} />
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
    <>
      <div className="sw-card">
      <Row icon="chat" k={t("scope.chatName")}>
        <input className="sw-input" {...name} placeholder={t("kind.workspace")} onKeyDown={(e) => e.key === "Enter" && e.currentTarget.blur()} />
      </Row>
      <Row icon="usage" k={t("scope.usageLimit")}>
        <Picker value={limit === null ? "" : String(limit)} onChange={(v) => save({ usage_limit: v ? Number(v) : undefined })} options={LIMITS.map((p) => ({ value: p === null ? "" : String(p), label: p === null ? t("scope.noLimit") : `${p}%` }))} />
      </Row>
      <div className="sw-row sw-col">
        <span className="sw-k"><Icon name="note" size={17} /> {t("scope.rules")}</span>
        <textarea className="sw-text" rows={5} {...rules} placeholder={t("scope.rulesPlaceholder")} />
      </div>
      </div>
    </>
  );
}

/** The chat's agents: a row each (face, name, model, ›) opening its page; one more at the end. */
function AgentsPage({ chat, members }: { chat: string; members: Member[] }) {
  return (
    <div className="sw-card">
      {members.map((m) => (
        <button key={m.id} type="button" className="sw-row sw-go" onClick={() => setPage(chat, { member: m.id })}>
          <Avatar m={m} size={20} />
          <span className="sw-k">@{m.alias}</span>
          <span className="sw-v">{modelLabel(m)}</span>
          <Icon name="expand" size={14} />
        </button>
      ))}
      <button type="button" className="sw-row sw-go" onClick={() => setPage(chat, "add")}>
        <Icon name="add" size={17} />
        <span className="sw-k dim">{t("agent.addShort")}</span>
      </button>
    </div>
  );
}

/** One more agent, in the same rows as an agent's own page: the kind, its name, account, model and
 * permissions (and the chat it joins, when the project has more); back to the list once in. */
function AddAgentPage({ chat }: { chat: string }) {
  const f = useAddAgent(chat);
  const kinds: AgentKind[] = ["claude", "codex", "acp"];
  const modelOptions =
    f.kind === "acp"
      ? f.served?.models.length
        ? f.served.models.map((x) => ({ value: x.id, label: x.loaded ? `${x.id} · ${t("server.loaded")}` : x.id }))
        : [{ value: "", label: f.served?.loading ? t("server.asking") : t("server.noModels") }]
      : f.options.map((x) => ({ value: x.value, label: x.label, title: x.description }));
  const hint = PERM_MODES.find((p) => p.id === f.mode)?.hint;
  return (
    <>
      <div className="sw-card">
        <button type="button" className="sw-row sw-go sw-back" onClick={() => setPage(chat, "agents")}>
          <Icon name="prev" size={14} />
          <span className="sw-k dim">{t("agents.title")}</span>
        </button>
        {f.chats.length > 1 && (
          <Row icon="chat" k={t("agent.whichChat")}>
            <Picker value={f.target} onChange={f.changeTarget} options={f.chats.map((c) => ({ value: c.panel, label: c.label }))} />
          </Row>
        )}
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
          <Row icon="key" k={f.kind === "acp" ? t("server.one") : t("settings.accounts")}>
            <Picker value={f.pickedAccount?.id ?? ""} onChange={f.setAccount} options={f.accounts.map((a) => ({ value: a.id, label: accountLabel(a) + (!a.logged_in ? t(a.kind === "acp" ? "server.downParen" : "acct.notLoggedInParen") : a.expired ? t("acct.expiredParen") : "") }))} />
          </Row>
        ) : f.pickedAccount ? (
          <Row icon="key" k={t("settings.accounts")}>
            <span className="sw-v">{accountLabel(f.pickedAccount)}</span>
          </Row>
        ) : (
          <Row icon="key" k={t("settings.accounts")}>
            <span className="sw-v warn">{t("acct.noneOfKind", { name: KIND_NAME[f.kind] })}</span>
          </Row>
        )}
        <Row icon="skill" k={t("agent.model")}>
          <Picker value={f.kind === "acp" ? f.servedModel : f.model} onChange={f.setModel} options={modelOptions} />
        </Row>
        <Row icon={f.mode} k={t("perm.title")}>
          <Picker value={f.mode} warn={f.mode === "auto"} onChange={(v) => f.setMode(v as PermMode)} options={PERM_MODES.map((p) => ({ value: p.id, label: p.label, title: p.hint }))} />
        </Row>
        {f.mode === "auto" && hint && <div className="sw-hint warn">{hint}</div>}
        <div className="sw-row sw-foot">
          <span className="sw-k dim">{f.chats.length > 1 ? f.chats.find((c) => c.panel === f.target)?.label : ""}</span>
          <button type="button" className="sw-primary" disabled={!f.ready} onClick={() => f.submit(() => setPage(chat, "agents"))}>
            {t("agent.join", { alias: f.alias.trim() || "…" })}
          </button>
        </div>
      </div>
    </>
  );
}

function AgentPage({ chat, m }: { chat: string; m: Member }) {
  const list = useModels(m.kind);
  const model = m.model ?? "";
  const options = list.models.some((x) => x.value === model) ? list.models : [...list.models, { value: model, label: model || t("agent.defaultModel"), description: "", efforts: [] }];
  const { efforts, def } = effortsFor(m, options, model);
  const save = (patch: { model?: string | null; effort?: string | null; mode?: PermMode; prompt?: string; alias?: string }) =>
    send({ t: "ws_agent_settings", panel: chat, member: m.id, alias: m.alias, model: m.model ?? null, effort: m.effort ?? null, prompt: m.prompt ?? "", mode: m.mode ?? "edits", guides: m.guides ?? {}, mcp: m.mcp ?? {}, skills: m.skills ?? {}, rule_picks: m.rule_picks ?? {}, ...patch });
  const prompt = useDraft(m.prompt ?? "", (v) => save({ prompt: v }));
  const alias = useDraft(m.alias, (v) => v && save({ alias: v.replace(/^@/, "") }));
  return (
    <>
      <div className="sw-card">
        <button type="button" className="sw-row sw-go sw-back" onClick={() => setPage(chat, "agents")}>
          <Icon name="prev" size={14} />
          <span className="sw-k dim">{t("agents.title")}</span>
          <Avatar m={m} size={20} />
          <span className="sw-v">@{m.alias}</span>
        </button>
      <Row icon="user" k={t("agent.alias")}>
        <input className="sw-input" {...alias} spellCheck={false} onKeyDown={(e) => e.key === "Enter" && e.currentTarget.blur()} />
      </Row>
      <Row icon="skill" k={t("agent.model")}>
        <Picker
          value={model}
          onChange={(v) => {
            const next = options.find((x) => x.value === v)?.efforts ?? [];
            save({ model: v || null, ...(m.effort && !next.includes(m.effort) ? { effort: null } : {}) });
          }}
          options={options.map((x) => ({ value: x.value, label: x.label, title: x.description }))}
        />
      </Row>
      {efforts.length > 0 && (
        <Row icon="clock" k={t("agent.effort")}>
          <Picker value={m.effort || def || ""} onChange={(e) => save({ effort: e === def ? null : e })} options={efforts.map((e) => ({ value: e, label: e }))} />
        </Row>
      )}
      <Row icon={m.mode ?? "edits"} k={t("perm.title")}>
        <Picker value={m.mode ?? "edits"} onChange={(v) => save({ mode: v as PermMode })} options={PERM_MODES.map((p) => ({ value: p.id, label: p.label, title: p.hint }))} />
      </Row>
      <Row icon={m.muted ? "muted" : "unmuted"} k={t("agent.mute")}>
        <button type="button" role="switch" aria-checked={!!m.muted} className={`dlg-switch${m.muted ? " on" : ""}`} onClick={() => send({ t: "ws_mute", panel: chat, member: m.id, on: !m.muted })} />
      </Row>
      <div className="sw-row sw-col">
        <span className="sw-k"><Icon name="note" size={17} /> {t("agent.prompt")}</span>
        <textarea className="sw-text" rows={3} {...prompt} placeholder={t("agent.promptPlaceholder")} />
      </div>
      <div className="sw-row">
        <Icon name="close" size={17} />
        <button type="button" className="sw-k dim sw-link" onClick={() => (setPage(chat, "agents"), send({ t: "ws_remove_agent", panel: chat, member: m.id }))}>
          {t("agent.remove", { alias: m.alias })}
        </button>
      </div>
      </div>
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
    </>
  );
}

/** The chat's extensions: what its agents may use, on top of the project's (a switch each). */
function ExtPage({ chat }: { chat: string }) {
  const ws = useWorkspace(chat);
  const title = useSnapshot().state?.panels[chat]?.title;
  const cur: ChatSettings = ws?.settings ?? { name: "", rules: "" };
  const project = useProjectOf(chat);
  const [tab, setTab] = useState<"guides" | "mcp" | "skill" | "rule">("skill");
  const from = fromLayer();
  const save = (patch: Partial<ChatSettings>) => send({ t: "ws_settings", panel: chat, settings: { ...cur, name: title ?? cur.name, ...patch } });
  const own = (field: "guides" | "mcp" | "skills" | "rule_picks") => ({ base: field === "guides" ? project.guides : field === "mcp" ? project.mcp : field === "skills" ? project.skills : project.rules, from, own: cur[field] ?? {}, onOwn: (o: Overrides) => save({ [field]: o }) });
  return (
    <>
      <div className="sw-card">
      <div className="dlg-ext sw-ext">
        <PickTabs
          tabs={[
            { id: "skill", label: "Skills", n: layered(project.skills, [cur.skills]).length },
            { id: "mcp", label: "MCP", n: layered(project.mcp, [cur.mcp]).length },
            { id: "guides", label: t("scope.guidesTab"), n: project.found ? layered(project.guides, [cur.guides]).filter((p) => project.found!.some((f) => f.path === p)).length : undefined },
            { id: "rule", label: t("lib.rules"), n: layered(project.rules, [cur.rule_picks]).length },
          ]}
          on={tab}
          pick={setTab}
        />
        {tab === "guides" ? (
          <GuidePicker session={project.session?.id ?? ""} found={project.found} layer={own("guides")} />
        ) : tab === "mcp" ? (
          <McpPicker layer={own("mcp")} onManage={() => openSettings("mcp", "mcp")} />
        ) : tab === "skill" ? (
          <LibraryPicker key="skill" kind="skill" layer={own("skills")} onManage={() => openSettings("mcp", "skill")} />
        ) : (
          <LibraryPicker key="rule" kind="rule" layer={own("rule_picks")} onManage={() => openSettings("mcp", "rule")} />
        )}
      </div>
      </div>
    </>
  );
}

/** A chat of session `id` to anchor its settings window on: the one on screen, else the first. */
export function chatOfSession(state: ReturnType<typeof useSnapshot>["state"], id: string): string | null {
  const s = state?.sessions.find((x) => x.id === id);
  if (!s || !state) return null;
  const chats = chatsOf(s, state);
  return chats[0]?.panel ?? null;
}
