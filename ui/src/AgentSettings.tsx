// One agent's settings, from its ⋯ menu: its name, model, effort, its own rules, what it may do
// without asking, and its changes to the chat's instructions files and MCP servers — for this
// agent in this chat only. A new model, effort or mode restarts its CLI
// before its next turn (the conversation is resumed), so they can change while it answers.
import { useState, useSyncExternalStore } from "react";
import { send, useModels, useWorkspace, type ModelOption } from "./client";
import { ModelRefresh } from "./ModelRefresh";
import { GuidePicker, LibraryPicker, McpPicker, fromLayer, useProjectOf } from "./ScopeSettings";
import { openSettings } from "./Settings";
import { t } from "./i18n";
import { Icon } from "./icons";
import { PickTabs, layered, type Overrides } from "./PickList";
import { PERM_MODES, type Member, type PermMode } from "./types";
import { Avatar, Modal, isRunning } from "./WorkspaceView";
import { useRoles } from "./workflowStore";
import { openSettingsWindow } from "./SettingsWindow";

/** `part`: its settings (who it is, how it works) or its extensions (files, MCP, Skills, Rules). */
type Open = { panel: string; member: string; part?: "settings" | "extensions" };

// Claude doesn't say which effort is a model's default; an agent running it with none picked does
// (its `running_effort`), so what one agent showed is remembered for the others.
const DEFAULTS = "recursion.defaultEffort";
function learned(): Record<string, string> {
  try {
    return JSON.parse(localStorage.getItem(DEFAULTS) ?? "{}") ?? {};
  } catch {
    return {};
  }
}
function learn(key: string, effort: string) {
  const all = learned();
  if (all[key] === effort) return;
  try {
    localStorage.setItem(DEFAULTS, JSON.stringify({ ...all, [key]: effort }));
  } catch {}
}
let open: Open | null = null;
const subs = new Set<() => void>();
export function openAgentSettings(o: Open | null) {
  // In the chat's settings window now (its agent's page, or the extensions).
  if (o) return openSettingsWindow(o.panel, o.part === "extensions" ? "ext" : { member: o.member });
  open = o;
  subs.forEach((f) => f());
}

/** The efforts `model` takes (for agent `m`), and which of them it runs when none is picked. */
export function effortsFor(m: Member, models: ModelOption[], model: string) {
  const picked = models.find((x) => x.value === model);
  const key = (v: string) => `${m.kind}:${v}`;
  if (!m.effort && m.running_effort) learn(key(m.model ?? ""), m.running_effort);
  const def = (model === (m.model ?? "") && !m.effort && m.running_effort) || picked?.default_effort || learned()[key(model)] || null;
  return { efforts: picked?.efforts ?? [], def };
}

/** An agent's settings sent with `patch` changed and the rest as they are (from its menu). */
export function saveAgent(panel: string, m: Member, patch: { effort?: string | null; mode?: PermMode }) {
  send({ t: "ws_agent_settings", panel, member: m.id, alias: m.alias, model: m.model ?? null, effort: m.effort ?? null, prompt: m.prompt ?? "", mode: m.mode ?? "edits", guides: m.guides ?? {}, mcp: m.mcp ?? {}, skills: m.skills ?? {}, rule_picks: m.rule_picks ?? {}, ...patch });
}

/** The open dialog, if any. Mounted once, at the top of the app. */
export function AgentSettingsLayer() {
  const o = useSyncExternalStore(
    (f) => (subs.add(f), () => subs.delete(f)),
    () => open,
  );
  const ws = useWorkspace(o?.panel ?? "");
  const m = o && ws?.members.find((x) => x.id === o.member);
  if (!o || !m) return null;
  return (
    <Modal title={t("agent.settingsTitle", { alias: m.alias })} onClose={() => openAgentSettings(null)}>
      <AgentForm key={`${o.panel}/${m.id}`} panel={o.panel} m={m} start={o.part ?? "settings"} onDone={() => openAgentSettings(null)} />
    </Modal>
  );
}

function AgentForm({ panel, m, start, onDone }: { panel: string; m: Member; start: "settings" | "extensions"; onDone: () => void }) {
  // Two views of one form (one save): its settings, short enough to see at once, and its extensions.
  const [part, setPart] = useState(start);
  const [alias, setAlias] = useState(m.alias);
  const [model, setModel] = useState(m.model ?? "");
  const [effort, setEffort] = useState(m.effort ?? "");
  const [prompt, setPrompt] = useState(m.prompt ?? "");
  const [mode, setMode] = useState<PermMode>(m.mode ?? "edits");
  const [uses, setUses] = useState<"guides" | "mcp" | "skill" | "rule">("guides");
  const [skills, setSkills] = useState<Overrides>(m.skills ?? {});
  const [rulePicks, setRulePicks] = useState<Overrides>(m.rule_picks ?? {});
  const [guides, setGuides] = useState<Overrides>(m.guides ?? {});
  const [mcp, setMcp] = useState<Overrides>(m.mcp ?? {});
  // Its roles in this chat (roles.rs): which steps it may be given, and what it may use.
  const allRoles = useRoles(panel);
  const [roles, setRoles] = useState<string[]>(m.roles ?? []);
  const rolesChanged = JSON.stringify(roles) !== JSON.stringify(m.roles ?? []);
  // What its chat gives it: the project's, as the chat changed them.
  const chat = useWorkspace(panel)?.settings;
  const project = useProjectOf(panel);
  const guideBase = layered(project.guides, [chat?.guides]);
  const mcpBase = layered(project.mcp, [chat?.mcp]);
  const skillBase = layered(project.skills, [chat?.skills]);
  const ruleBase = layered(project.rules, [chat?.rule_picks]);
  const list = useModels(m.kind);
  // The model it runs may not be in the CLI's menu (a full id typed elsewhere): still offered.
  const options = list.models.some((x) => x.value === model) ? list.models : [...list.models, { value: model, label: model || t("agent.defaultModel"), description: "", efforts: [] }];
  const { efforts, def } = effortsFor(m, options, model);
  // The level "default" is for the picked model: no separate choice, that level says so.
  const shownEffort = effort || def;
  const pickModel = (v: string) => {
    setModel(v);
    const next = options.find((x) => x.value === v)?.efforts ?? [];
    if (effort && !next.includes(effort)) setEffort("");
  };
  const restarts = (model || null) !== (m.model ?? null) || (effort || null) !== (m.effort ?? null) || mode !== (m.mode ?? "edits");
  const same = (a: Overrides, b?: Overrides) => JSON.stringify(Object.entries(a).sort()) === JSON.stringify(Object.entries(b ?? {}).sort());
  const changed = rolesChanged || restarts || alias.trim() !== m.alias || prompt.trim() !== (m.prompt ?? "") || !same(guides, m.guides) || !same(mcp, m.mcp) || !same(skills, m.skills) || !same(rulePicks, m.rule_picks);
  const busy = isRunning(m) || m.status === "waiting_permission";
  const extSummary = [
    [layered(skillBase, [skills]).length, "Skills"],
    [layered(mcpBase, [mcp]).length, "MCP"],
    [layered(ruleBase, [rulePicks]).length, t("lib.rules")],
  ]
    .filter(([n]) => n)
    .map(([n, l]) => `${n} ${l}`)
    .join(" · ");
  const id = `agent-${m.id}`;
  return (
    <form
      className="add-card agent-form"
      onSubmit={(e) => {
        e.preventDefault();
        send({ t: "ws_agent_settings", panel, member: m.id, alias: alias.trim(), model: model || null, effort: effort || null, prompt: prompt.trim(), mode, guides, mcp, skills, rule_picks: rulePicks });
        if (rolesChanged) send({ t: "ws_member_roles", panel, member: m.id, roles });
        onDone();
      }}
    >
      {/* Its face and name at the top: the name is edited right there. */}
      <div className="dlg-head">
        <Avatar m={m} size={32} />
        <div className="dlg-title">
          {part === "settings" ? (
            <span className="dlg-name">
              @<input value={alias} onChange={(e) => setAlias(e.target.value)} spellCheck={false} autoComplete="off" aria-label={t("agent.alias")} size={Math.max(4, [...alias].length + 1)} />
            </span>
          ) : (
            <span className="dlg-name">{t("ext.title", { name: "@" + alias })}</span>
          )}
          <span className="dlg-sub">{t("agent.settingsScope")}</span>
        </div>
      </div>
      {part === "settings" ? (
        <>
          <div className="dlg-group">
            <div className="dlg-row">
              <span className="dlg-k">{t("agent.model")}</span>
              <ModelRefresh kind={m.kind} />
              <Picker value={model} onChange={pickModel} options={options.map((x) => ({ value: x.value, label: x.label, title: x.description }))} />
            </div>
            <div className="dlg-row">
              <span className="dlg-k">
                {t("agent.effort")}
                <small>{list.loading ? t("agent.modelsLoading", { kind: m.kind === "claude" ? "Claude" : "Codex" }) : !efforts.length ? t("agent.effortNone") : def ? t(`agent.effortHint.${m.kind}`) : t("agent.effortDefaultUnknown")}</small>
              </span>
              {efforts.length > 0 && (
                // Picking the default level picks "default": it follows the CLI if that changes.
                <Picker value={shownEffort ?? ""} onChange={(e) => setEffort(e === def ? "" : e)} options={efforts.map((e) => ({ value: e, label: e === def ? `${e}（${t("agent.defaultEffort")}）` : e }))} />
              )}
            </div>
            <div className="dlg-row">
              <span className="dlg-k">
                {t("perm.title")}
                <small className={mode === "auto" ? "warn" : undefined}>{PERM_MODES.find((p) => p.id === mode)?.hint}</small>
              </span>
              <Picker value={mode} onChange={(v) => setMode(v as PermMode)} warn={mode === "auto"} options={PERM_MODES.map((p) => ({ value: p.id, label: p.label, title: p.hint }))} />
            </div>
            <div className="dlg-row dlg-row-wrap">
              <span className="dlg-k">
                {t("role.mine")}
                {(() => {
                  // What its roles add on top of its own Skills (they stay on whatever is ticked in its extensions).
                  const carried = [...new Set(allRoles.filter((r) => roles.includes(r.id)).flatMap((r) => r.skills ?? []))];
                  return <small>{carried.length > 0 ? t("role.fromRoles", { skills: carried.join("、") }) : t("role.mineHint")}</small>;
                })()}
              </span>
              <span className="rl-mine">
                {allRoles.map((r) => {
                  const on = roles.includes(r.id);
                  return (
                    <button key={r.id} type="button" className={`rl-who${on ? " on" : ""}`} title={r.duty} onClick={() => setRoles(on ? roles.filter((x) => x !== r.id) : [...roles, r.id])}>
                      {on && <Icon name="check" size={11} />}
                      {r.name}
                    </button>
                  );
                })}
                {!allRoles.length && <span className="dim">{t("role.mineNone")}</span>}
              </span>
            </div>
            <div className="dlg-row">
              <span className="dlg-k">
                {t("agent.mute")}
                <small>{t("agent.mutedHint")}</small>
              </span>
              {/* At once, like the speaker in the chat: not part of what Save sends. */}
              <button type="button" role="switch" aria-checked={!!m.muted} className={`dlg-switch${m.muted ? " on" : ""}`} onClick={() => send({ t: "ws_mute", panel, member: m.id, on: !m.muted })} />
            </div>
          </div>
          <label className="dlg-label" htmlFor={`prompt-${id}`}>
            {t("agent.prompt")} · <span>{t("agent.promptHint")}</span>
          </label>
          <textarea id={`prompt-${id}`} className="dlg-text" value={prompt} onChange={(e) => setPrompt(e.target.value)} rows={3} placeholder={t("agent.promptPlaceholder")} />
        </>
      ) : (
        <div className="dlg-ext">
          <PickTabs
            tabs={[
              { id: "guides", label: t("scope.guidesTab"), n: project.found ? layered(guideBase, [guides]).filter((p) => project.found!.some((f) => f.path === p)).length : undefined },
              { id: "mcp", label: "MCP", n: layered(mcpBase, [mcp]).length },
              { id: "skill", label: "Skills", n: layered(skillBase, [skills]).length },
              { id: "rule", label: t("lib.rules"), n: layered(ruleBase, [rulePicks]).length },
            ]}
            on={uses}
            pick={setUses}
          />
          {uses === "guides" ? (
            <GuidePicker session={project.session?.id ?? ""} found={project.found} layer={{ base: guideBase, from: fromLayer(chat?.guides), own: guides, onOwn: setGuides }} />
          ) : uses === "mcp" ? (
            <McpPicker layer={{ base: mcpBase, from: fromLayer(chat?.mcp), own: mcp, onOwn: setMcp }} onManage={() => (onDone(), openSettings("mcp", "mcp"))} />
          ) : uses === "skill" ? (
            <LibraryPicker key="skill" kind="skill" layer={{ base: skillBase, from: fromLayer(chat?.skills), own: skills, onOwn: setSkills }} onManage={() => (onDone(), openSettings("mcp", "skill"))} />
          ) : (
            <LibraryPicker key="rule" kind="rule" layer={{ base: ruleBase, from: fromLayer(chat?.rule_picks), own: rulePicks, onOwn: setRulePicks }} onManage={() => (onDone(), openSettings("mcp", "rule"))} />
          )}
        </div>
      )}
      {busy && restarts && <p className="agent-form-note">{t("agent.settingsBusy")}</p>}
      <div className="mcp-form-foot">
        {/* The other view, and what is in its extensions at a glance. */}
        <button type="button" className="dlg-switch-view" onClick={() => setPart(part === "settings" ? "extensions" : "settings")}>
          {part === "settings" ? (
            <>
              <Icon name="plug" size={14} /> {t("ext.short")}
              <span className="dim">{extSummary}</span>
              <Icon name="expand" size={13} />
            </>
          ) : (
            <>
              <Icon name="prev" size={13} /> {t("ext.back")}
            </>
          )}
        </button>
        <button type="button" onClick={onDone}>
          {t("common.cancel")}
        </button>
        <button className="primary" type="submit" disabled={!changed || !alias.trim()}>
          {t("scope.save")}
        </button>
      </div>
    </form>
  );
}

/** A setting's value at the right of its row, as Claude's settings show it: the value and ⌄, a
 *  native list on a click. */
export function Picker({ value, onChange, options, warn }: { value: string; onChange: (v: string) => void; options: { value: string; label: string; title?: string }[]; warn?: boolean }) {
  return (
    <span className={`dlg-pick${warn ? " warn" : ""}`}>
      <select value={value} onChange={(e) => onChange(e.target.value)}>
        {options.map((o) => (
          <option key={o.value} value={o.value} title={o.title}>
            {o.label}
          </option>
        ))}
      </select>
      <Icon name="dropdown" size={13} />
    </span>
  );
}
