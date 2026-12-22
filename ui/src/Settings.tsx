// Settings window (⌘, / Ctrl+,): pages on the left, the page on the right.
import { useState, useSyncExternalStore } from "react";
import { AccountsPane } from "./Accounts";
import { isMac, send, useDaemonInfo, useSnapshot } from "./client";
import { languages, pick, t } from "./i18n";
import { normalize, setTermDark, useTheme } from "./theme";
import { FAMILIES, THEMES, themeById, type ThemeDef } from "./themes";
import { FloatMenu } from "./SessionTree";
import { canZoom, useZoom, zoom } from "./zoom";
import { currentFonts, setFonts, TERM_SIZES, useFonts } from "./appearance";
import { Modal } from "./WorkspaceView";
import { UpdateSection, useAppVersion } from "./Update";
import { McpPane } from "./Mcp";
import { ReposPane } from "./Repos";
import { LibraryPane } from "./Library";
import { PickTabs } from "./PickList";
import { Icon, type IconName } from "./icons";
import { RemotePane } from "./Remote";
import { SpellsPane } from "./Spells";
import { VoiceModelSection } from "./VoicePane";

export type SettingsPage = "general" | "agents" | "accounts" | "mcp" | "spells" | "remote" | "keys" | "about";
const PAGES: { id: SettingsPage; label: string; icon: IconName }[] = [
  { id: "general", get label() { return t("settings.general"); }, icon: "settings" },
  { id: "agents", get label() { return t("settings.agents"); }, icon: "agents" },
  { id: "accounts", get label() { return t("settings.accounts"); }, icon: "user" },
  { id: "mcp", get label() { return t("settings.mcp"); }, icon: "plug" },
  { id: "spells", get label() { return t("settings.spells"); }, icon: "asks" },
  { id: "remote", get label() { return t("settings.remote"); }, icon: "conn" },
  { id: "keys", get label() { return t("settings.keys"); }, icon: "keyboard" },
  { id: "about", get label() { return t("settings.about"); }, icon: "info" },
];

// Open/closed lives outside React so the sidebar button and the keyboard shortcut share it.
let open: SettingsPage | null = null;
const subs = new Set<() => void>();
/** The Resources page's tab. */
export type ResourceTab = "repos" | "mcp" | "skill" | "rule";
let resTab: ResourceTab = "repos";
export function openSettings(page: SettingsPage = "general", tab?: ResourceTab) {
  open = page;
  if (tab) resTab = tab;
  subs.forEach((f) => f());
}

/** Git repos taken in, MCP servers, Skills and rules for the agents: one page, a tab each. */
function Resources() {
  // Outside React like the page, so "manage…" in a project's settings can open it on a tab.
  const tab = useSyncExternalStore(
    (f) => (subs.add(f), () => subs.delete(f)),
    () => resTab,
  );
  const pick = (k: ResourceTab) => ((resTab = k), subs.forEach((f) => f()));
  return (
    <>
      <PickTabs
        tabs={[
          { id: "repos", label: "Repos" },
          { id: "mcp", label: "MCP" },
          { id: "skill", label: "Skills" },
          { id: "rule", label: t("lib.rules") },
        ]}
        on={tab}
        pick={pick}
      />
      <div className="res-tab">{tab === "repos" ? <ReposPane /> : tab === "mcp" ? <McpPane /> : <LibraryPane key={tab} kind={tab} />}</div>
    </>
  );
}
function closeSettings() {
  open = null;
  subs.forEach((f) => f());
}
export function useSettingsOpen() {
  return useSyncExternalStore(
    (f) => (subs.add(f), () => subs.delete(f)),
    () => open,
  );
}

const mod = isMac ? "⌘" : "Ctrl+Shift+";
// Groups and descriptions are i18n keys.
const KEYS: { group: string; rows: [string, string][] }[] = [
  {
    group: "keys.layout",
    rows: [
      [isMac ? "⌘⇧N" : "Ctrl+Shift+N", "keys.newSession"],
      [`${mod}T`, "window.new"],
      [`${mod}D`, "panel.splitRight"],
      [isMac ? "⌘⇧D" : "Ctrl+Shift+Alt+D", "panel.splitDown"],
      [`${mod}W`, "keys.closePanel"],
      [`${mod}1–9`, "keys.gotoWindow"],
      [`${mod}[  ${mod}]`, "keys.prevNextWindow"],
      [`${mod}B`, "side.toggle"],
      ["Ctrl+H/J/K/L", "keys.movePanels"],
      [isMac ? "⌘C  ⌘V" : "Ctrl+Shift+C  Ctrl+Shift+V", "keys.termCopyPaste"],
      [isMac ? "⌘," : "Ctrl+,", "settings.title"],
      [isMac ? "⌘=  ⌘-  ⌘0" : "Ctrl+=  Ctrl+-  Ctrl+0", "keys.zoom"],
    ],
  },
  {
    group: "kind.workspace",
    rows: [
      ["Enter", "keys.send"],
      ["Shift+Enter", "keys.newline"],
      ["@", "keys.mention"],
      ["Esc", "keys.stopAgents"],
      ["keys.rightClick", "keys.rightClickWhat"],
      ["keys.select", "keys.selectWhat"],
    ],
  },
  {
    group: "keys.picker",
    rows: [
      ["T / G / B", "keys.pickerKinds"],
      ["↑ ↓  Enter", "keys.pickerMove"],
      ["Esc", "common.cancel"],
    ],
  },
];

function Keys() {
  return (
    <div className="set-keys">
      {KEYS.map((g) => (
        <section key={g.group}>
          <h3>{t(g.group)}</h3>
          <table>
            <tbody>
              {g.rows.map(([k, what]) => (
                <tr key={k + what}>
                  <td>
                    {k.split("  ").map((part) => (
                      <kbd key={part}>{part}</kbd>
                    ))}
                  </td>
                  <td>{t(what)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </section>
      ))}
    </div>
  );
}

export function ago(ms: number) {
  const m = Math.floor((Date.now() - ms) / 60000);
  if (m < 1) return t("time.justNow");
  if (m < 60) return t("time.minAgo", { n: m });
  const h = Math.floor(m / 60);
  return h < 24 ? t("time.hourAgo", { n: h }) : t("time.dayAgo", { n: Math.floor(h / 24) });
}

/** Agents' own tools, a list per kind, all on unless turned off here (the daemon's agenttools.rs). */
const AGENT_TOOLS: { kind: string; tools: { id: string; name: string; key: string }[] }[] = [
  {
    kind: "Codex",
    tools: [
      { id: "codex.update_plan", name: "update_plan", key: "agentTools.codexPlan" },
      { id: "codex.reasoning", name: "reasoning summary", key: "agentTools.codexReasoning" },
    ],
  },
  { kind: "Claude · Gemini · ACP", tools: [{ id: "recursion.todo_update", name: "todo_update", key: "agentTools.todo" }] },
  { kind: "Claude", tools: [{ id: "claude.thinking", name: "thinking", key: "agentTools.claudeThinking" }] },
];

function AgentTools() {
  const { state } = useSnapshot();
  const off = state?.tools_off ?? [];
  const flip = (id: string) => send({ t: "set_tools_off", off: off.includes(id) ? off.filter((x) => x !== id) : [...off, id] });
  return (
    <div className="set-general">
      <p className="field-hint">{t("agentTools.hint")}</p>
      {AGENT_TOOLS.map((g) => (
        <div key={g.kind} className="field">
          <span className="field-label">{g.kind}</span>
          {g.tools.map((x) => {
            const on = !off.includes(x.id);
            return (
              <div key={x.id} className="set-tool-row">
                <div>
                  <code>{x.name}</code>
                  <span className="field-hint">{t(x.key)}</span>
                </div>
                <button type="button" role="switch" aria-checked={on} aria-label={x.name} className={`dlg-switch${on ? " on" : ""}`} onClick={() => flip(x.id)} />
              </div>
            );
          })}
        </div>
      ))}
    </div>
  );
}

/** General settings: the language, and light or dark. */
function General() {
  const { state } = useSnapshot();
  const saved = state?.lang ?? null;
  const { shown, termDark } = useTheme();
  const fonts = useFonts();
  return (
    <div className="set-general">
      <label className="field">
        <span className="field-label">{t("settings.language")}</span>
        <div className="select-wrap">
          <select value={saved ?? ""} onChange={(e) => send({ t: "set_lang", lang: e.target.value || null })}>
            <option value="">{t("settings.languageSystem", { name: languages.find((l) => l.code === pick(navigator.languages))?.name ?? "" })}</option>
            {languages.map((l) => (
              <option key={l.code} value={l.code}>
                {l.name}
              </option>
            ))}
          </select>
          <span className="chev" aria-hidden="true">
            <Icon name="dropdown" size={14} />
          </span>
        </div>
        <span className="field-hint">{t("settings.languageHint")}</span>
      </label>
      <ThemePick />
      <div className="field">
        <span className="field-label">{t("settings.terminal")}</span>
        <div className="seg" role="radiogroup" aria-label={t("settings.terminal")}>
          {([false, true] as const).map((v) => (
            <button key={String(v)} type="button" role="radio" aria-checked={termDark === v} className={termDark === v ? "on" : ""} onClick={() => setTermDark(v)}>
              {t(v ? "settings.termDark" : "settings.termTheme")}
            </button>
          ))}
        </div>
        <span className="field-hint">{shown.dark ? t("settings.termHintDark") : t(termDark ? "settings.termHintAlways" : "settings.termHintTheme")}</span>
      </div>
      <Zoom />
      <FontPick label={t("settings.fontSans")} hint={t("settings.fontSansHint")} value={fonts.sans} presets={SANS_FONTS} sample={t("settings.fontSample")} onChange={(sans) => setFonts({ sans })} />
      <FontPick label={t("settings.fontMono")} hint={t("settings.fontMonoHint")} value={fonts.mono} presets={MONO_FONTS} sample="const x = 42; // 中文 0Oo1lI" mono onChange={(mono) => setFonts({ mono })} />
      <div className="field">
        <span className="field-label">{t("settings.termSize")}</span>
        <Stepper value={`${fonts.term}px`} down={fonts.term > TERM_SIZES.min ? () => setFonts({ term: currentFonts().term - 1 }) : undefined} up={fonts.term < TERM_SIZES.max ? () => setFonts({ term: currentFonts().term + 1 }) : undefined} reset={fonts.term !== TERM_SIZES.base ? () => setFonts({ term: TERM_SIZES.base }) : undefined} />
        <span className="field-hint">{t("settings.termSizeHint")}</span>
      </div>
    </div>
  );
}

// A few common ones to pick from; any other installed one can be typed in.
const SANS_FONTS = ["Inter", "Noto Sans TC", "PingFang TC", "Source Han Sans TC", "Roboto", "Ubuntu"];
const MONO_FONTS = ["JetBrains Mono", "SF Mono", "Menlo", "Fira Code", "Cascadia Code", "Hack", "Iosevka", "Noto Sans Mono CJK TC"];

/** − value + (and back to the default when it isn't). */
function Stepper({ value, down, up, reset }: { value: string; down?: () => void; up?: () => void; reset?: () => void }) {
  return (
    <div className="stepper">
      <button type="button" onClick={down} disabled={!down} aria-label="−">
        −
      </button>
      <span>{value}</span>
      <button type="button" onClick={up} disabled={!up} aria-label="+">
        +
      </button>
      {reset && (
        <button type="button" className="stepper-reset" onClick={reset}>
          {t("layer.reset")}
        </button>
      )}
    </div>
  );
}

/** The whole app's zoom, the same steps as Ctrl/⌘ = - 0. */
function Zoom() {
  const level = useZoom();
  if (!canZoom)
    return (
      <div className="field">
        <span className="field-label">{t("settings.zoom")}</span>
        <span className="field-hint">{t("settings.zoomBrowser")}</span>
      </div>
    );
  return (
    <div className="field">
      <span className="field-label">{t("settings.zoom")}</span>
      <Stepper value={`${Math.round(level * 100)}%`} down={level > 0.5 ? () => zoom(-1, true) : undefined} up={level < 2 ? () => zoom(1, true) : undefined} reset={level !== 1 ? () => zoom(0, true) : undefined} />
      <span className="field-hint">{t(isMac ? "settings.zoomHintMac" : "settings.zoomHint")}</span>
    </div>
  );
}

/** A font: the built-in one, a common one, or any other by name; shown in itself below. */
function FontPick({ label, hint, value, presets, sample, mono, onChange }: { label: string; hint: string; value: string; presets: string[]; sample: string; mono?: boolean; onChange: (v: string) => void }) {
  const [own, setOwn] = useState(() => !!value && !presets.includes(value));
  const fallback = mono ? "var(--mono)" : "var(--sans)";
  return (
    <div className="field">
      <span className="field-label">{label}</span>
      <div className="font-pick">
        <div className="select-wrap">
          <select
            value={own ? "\u0000own" : value}
            onChange={(e) => {
              const v = e.target.value;
              if (v === "\u0000own") return setOwn(true);
              setOwn(false);
              onChange(v);
            }}
          >
            <option value="">{t("settings.fontDefault")}</option>
            {presets.map((f) => (
              <option key={f} value={f}>
                {f}
              </option>
            ))}
            <option value={"\u0000own"}>{t("settings.fontOwn")}</option>
          </select>
          <span className="chev" aria-hidden="true">
            <Icon name="dropdown" size={14} />
          </span>
        </div>
        {own && <input value={value} onChange={(e) => onChange(e.target.value)} placeholder={t("settings.fontOwnPlaceholder")} spellCheck={false} autoFocus />}
      </div>
      <span className="font-sample" style={{ fontFamily: value.trim() ? `"${value.trim().replace(/["\\]/g, "")}", ${fallback}` : fallback }}>
        {sample}
      </span>
      <span className="field-hint">{hint}</span>
    </div>
  );
}

function About() {
  const info = useDaemonInfo();
  const app = useAppVersion();
  const [confirm, setConfirm] = useState(false);
  const desktop = "__TAURI_INTERNALS__" in window;
  if (!info) return <p className="dim">{t("common.loading")}</p>;
  const rows: [string, string][] = [
    [t("about.version"), t("about.versionValue", { version: app ?? info.version, protocol: info.protocol })],
    [t("about.daemon"), t("about.daemonValue", { pid: info.pid, ago: ago(info.started) })],
    [t("about.home"), info.home],
    [t("about.exe"), info.exe ?? "—"],
  ];
  return (
    <div className="set-about">
      <table>
        <tbody>
          {rows.map(([k, v]) => (
            <tr key={k}>
              <th>{k}</th>
              <td>{v}</td>
            </tr>
          ))}
        </tbody>
      </table>
      <UpdateSection />
      {desktop && <VoiceModelSection />}
      {desktop && (
        <div className="set-restart">
          <div>
            <b>{t("about.restart")}</b>
            <p className="dim">{t("about.restartHint")}</p>
          </div>
          {confirm ? (
            <button className="danger" onClick={() => (send({ t: "daemon_restart" }), closeSettings())} onMouseLeave={() => setConfirm(false)}>
              {t("about.confirmRestart")}
            </button>
          ) : (
            <button onClick={() => setConfirm(true)}>{t("about.restartButton")}</button>
          )}
        </div>
      )}
    </div>
  );
}

export function SettingsModal() {
  const page = useSettingsOpen();
  if (!page) return null;
  const title = PAGES.find((p) => p.id === page)!.label;
  return (
    <Modal title={t("settings.title")} onClose={closeSettings}>
      <div className="settings">
        <nav className="set-nav">
          <h2>{t("settings.title")}</h2>
          {PAGES.map((p) => (
            <button key={p.id} className={p.id === page ? "on" : ""} onClick={() => openSettings(p.id)}>
              <Icon name={p.icon} size={15} />
              {p.label}
            </button>
          ))}
        </nav>
        <div className="set-page">
          <h2>{title}</h2>
          {page === "general" && <General />}
          {page === "agents" && <AgentTools />}
          {page === "accounts" && <AccountsPane />}
          {page === "mcp" && <Resources />}
          {page === "spells" && <SpellsPane />}
          {page === "remote" && <RemotePane />}
          {page === "keys" && <Keys />}
          {page === "about" && <About />}
        </div>
      </div>
    </Modal>
  );
}

/** A theme in small: the sidebar, a message, a button in its accent, a terminal line. */
function ThemeThumb({ th, half }: { th: ThemeDef; half?: "left" | "right" }) {
  const x = th.term;
  const body = (
    <>
      <rect width="64" height="40" rx="5" fill={th.bg} />
      <rect width="16" height="40" rx="5" fill={th.side} />
      <rect x="11" width="5" height="40" fill={th.side} />
      <rect x="3" y="5" width="9" height="2.5" rx="1" fill={th.fg} opacity=".55" />
      <rect x="3" y="10" width="7" height="2.5" rx="1" fill={th.fg} opacity=".35" />
      <rect x="21" y="5" width="26" height="7" rx="3" fill={th.raised} />
      <rect x="24" y="7.6" width="18" height="1.8" rx=".9" fill={th.fg} opacity=".7" />
      <rect x="46" y="16" width="13" height="6" rx="3" fill={th.accent} />
      <rect x="21" y="27" width="38" height="9" rx="2" fill={x.background} stroke={th.fg} strokeOpacity=".12" />
      <rect x="24" y="30.5" width="12" height="1.8" rx=".9" fill={x.blue} />
      <rect x="38" y="30.5" width="9" height="1.8" rx=".9" fill={x.foreground} opacity=".7" />
    </>
  );
  if (!half) return body;
  return <g clipPath={`url(#theme-${half})`}>{body}</g>;
}
/** One theme, or a family's two side by side (dark on the left). */
function Thumb({ id }: { id: string }) {
  const f = FAMILIES.find((x) => `fam:${x.id}` === id);
  const one = themeById(id);
  return (
    <svg className="theme-th" viewBox="0 0 64 40" width="64" height="40" aria-hidden="true">
      {f ? (
        <>
          <defs>
            <clipPath id="theme-left">
              <rect width="32" height="40" />
            </clipPath>
            <clipPath id="theme-right">
              <rect x="32" width="32" height="40" />
            </clipPath>
          </defs>
          <ThemeThumb th={themeById(f.dark)!} half="left" />
          <ThemeThumb th={themeById(f.light)!} half="right" />
          <line x1="32" y1="0" x2="32" y2="40" stroke="#888" strokeOpacity=".4" />
        </>
      ) : (
        one && <ThemeThumb th={one} />
      )}
    </svg>
  );
}

/** The color theme: a family following the system, or one theme always. */
function ThemePick() {
  const { state } = useSnapshot();
  const { shown } = useTheme();
  const choice = normalize(state?.theme);
  const [at, setAt] = useState<HTMLElement | null>(null);
  const fam = FAMILIES.find((x) => `fam:${x.id}` === choice);
  const pick = (id: string) => (send({ t: "set_theme", theme: id === "fam:default" ? null : id }), setAt(null));
  const row = (id: string, name: string, sub?: string) => (
    <button key={id} type="button" className={`theme-opt${choice === id ? " on" : ""}`} onClick={() => pick(id)}>
      <Thumb id={id} />
      <span className="theme-nm">
        <b>{name}</b>
        {sub && <i>{sub}</i>}
      </span>
      {choice === id && <Icon name="check" size={14} />}
    </button>
  );
  return (
    <div className="field">
      <span className="field-label">{t("settings.theme")}</span>
      <button type="button" className="theme-cur" onClick={(e) => (at ? setAt(null) : setAt(e.currentTarget))} aria-expanded={!!at}>
        <Thumb id={choice} />
        <span className="theme-nm">
          <b>{fam ? fam.name : shown.name}</b>
          <i>{fam ? t("settings.themeFollowNow", { name: shown.name }) : t(shown.dark ? "settings.themeAlwaysDark" : "settings.themeAlwaysLight")}</i>
        </span>
        <Icon name="dropdown" size={14} />
      </button>
      {at && (
        <FloatMenu anchor={at} onClose={() => setAt(null)} className="theme-pop">
          <div className="theme-grp">{t("settings.themeSystem")}</div>
          {FAMILIES.map((f) => row(`fam:${f.id}`, f.name, f.sub))}
          <div className="theme-grp">{t("settings.themeDark")}</div>
          {THEMES.filter((x) => x.dark).map((x) => row(x.id, x.name))}
          <div className="theme-grp">{t("settings.themeLight")}</div>
          {THEMES.filter((x) => !x.dark).map((x) => row(x.id, x.name))}
        </FloatMenu>
      )}
      <span className="field-hint">
        {fam ? t("settings.themeFollowHint", { dark: themeById(fam.dark)!.name, light: themeById(fam.light)!.name }) : t("settings.themeFixed")}
      </span>
    </div>
  );
}
