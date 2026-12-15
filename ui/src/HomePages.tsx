// Home's Welcome: ask something (each question starts a chat of its own in Home), go back to a
// recent chat, open a project, see what this version brought. The Dashboard is in Dashboard.tsx.
import { useEffect, useMemo, useRef, useState } from "react";
import { version as buildVersion } from "../../package.json";
import { t } from "./i18n";
import { askFromHome, send, useAccounts, useHome, useSnapshot } from "./client";
import { BrandMark, Icon } from "./icons";
import { openSettings } from "./Settings";
import { useAppVersion } from "./Update";
import { WHATS_NEW, newsSeen, useNews } from "./whatsNew";
import { openProject } from "./openProject";
import { leaves, type Account, type AgentKind } from "./types";
import { FloatMenu } from "./SessionTree";
import { RingFace } from "./RingFace";

const PICKS_KEY = "recursion.welcomeOff";

/** Accounts left out of the next question (ticked off on the Welcome page), per computer. */
function loadOff(): Set<string> {
  try {
    return new Set(JSON.parse(localStorage.getItem(PICKS_KEY) ?? "[]"));
  } catch {
    return new Set();
  }
}

/** One agent per logged-in account: "claude", "codex", "claude2" for a second Claude account… */
function agentsOf(accounts: Account[]) {
  const n: Record<string, number> = {};
  return accounts
    .filter((a) => a.logged_in && (a.kind === "claude" || a.kind === "codex"))
    .map((a) => {
      n[a.kind] = (n[a.kind] ?? 0) + 1;
      return { account: a, kind: a.kind as AgentKind, alias: n[a.kind] === 1 ? a.kind : `${a.kind}${n[a.kind]}` };
    });
}

function ago(ms: number) {
  const m = Math.floor((Date.now() - ms) / 60000);
  if (m < 1) return t("time.justNow");
  if (m < 60) return t("time.minAgo", { n: m });
  const h = Math.floor(m / 60);
  return h < 24 ? t("time.hourAgo", { n: h }) : t("time.dayAgo", { n: Math.floor(h / 24) });
}

export function WelcomeView({ focused }: { focused: boolean }) {
  const accounts = useAccounts();
  const agents = useMemo(() => agentsOf(accounts), [accounts]);
  const [off, setOff] = useState(loadOff);
  const picked = agents.filter((a) => !off.has(a.account.id));
  const [text, setText] = useState("");
  // Pictures pasted into the box: they go with the question (shown small, each removable).
  const [images, setImages] = useState<{ data: string; mime: string; url: string }[]>([]);
  const onPaste = (e: React.ClipboardEvent) => {
    const files = [...e.clipboardData.items].filter((i) => i.kind === "file" && i.type.startsWith("image/")).map((i) => i.getAsFile()).filter((f): f is File => !!f);
    if (!files.length) return;
    e.preventDefault();
    for (const f of files) {
      const r = new FileReader();
      r.onload = () => {
        const url = String(r.result);
        setImages((x) => [...x, { data: url.split(",")[1] ?? "", mime: f.type, url }]);
      };
      r.readAsDataURL(f);
    }
  };
  // One id per question: sending it again (after the line dropped) finds the chat it made.
  // (randomUUID is only on https / localhost pages: not at another computer's plain address.)
  const rid = useMemo(() => (crypto.randomUUID ? crypto.randomUUID() : Array.from(crypto.getRandomValues(new Uint8Array(16)), (b) => b.toString(16).padStart(2, "0")).join("")), [text, images]);
  const { sending, sent, recent } = useHome();
  const { state } = useSnapshot();
  const box = useRef<HTMLTextAreaElement>(null);
  const version = useAppVersion() ?? buildVersion;
  const news = useNews();
  // Seen once it has been on screen: the "new" goes away the next time.
  useEffect(() => {
    if (!news) return;
    const id = setTimeout(newsSeen, 4000);
    return () => clearTimeout(id);
  }, [news]);
  // The chats last talked in: asked for again when chats come and go, each time the page comes
  // back into focus, and every half minute while it is open (they go on talking meanwhile).
  const chatsKey = state ? Object.values(state.panels).filter((p) => p.kind === "workspace").map((p) => p.id).sort().join(",") : "";
  useEffect(() => {
    send({ t: "recent_chats" });
  }, [chatsKey, focused]);
  useEffect(() => {
    const id = setInterval(() => send({ t: "recent_chats" }), 30_000);
    return () => clearInterval(id);
  }, []);
  // Went through: the box is cleared for the next one. A failure leaves the question there.
  const lastSent = useRef(sent);
  useEffect(() => {
    if (sent !== lastSent.current) (setText(""), setImages([]));
    lastSent.current = sent;
  }, [sent]);
  useEffect(() => {
    if (focused) box.current?.focus();
  }, [focused]);

  const toggle = (id: string) =>
    setOff((prev) => {
      const next = new Set(prev);
      if (!next.delete(id)) next.add(id);
      try {
        localStorage.setItem(PICKS_KEY, JSON.stringify([...next]));
      } catch {}
      return next;
    });
  const to = !picked.length ? t("welcome.pickOne") : picked.length === agents.length ? t("welcome.everyone", { n: picked.length }) : picked.map((a) => `@${a.alias}`).join(" ");
  const ready = (!!text.trim() || images.length > 0) && picked.length > 0 && !sending;
  const ask = () => ready && askFromHome(text.trim(), picked.map((a) => ({ kind: a.kind, alias: a.alias, account: a.account.id })), rid, images.map(({ data, mime }) => ({ data, mime })));
  const where = (panel: string) => {
    const s = state?.sessions.find((x) => x.windows.some((w) => leaves(w.root).includes(panel)));
    return s ? (s.home ? "Home" : s.name) : "";
  };
  const [pickAt, setPickAt] = useState<HTMLElement | null>(null);
  const agentList = agents.length ? (
    <>
      {agents.map((a) => {
              const on = !off.has(a.account.id);
              const used = a.account.usage.five_hour;
              return (
                <button key={a.account.id} className={`welcome-agent${on ? " on" : ""}`} aria-pressed={on} onClick={() => toggle(a.account.id)} title={a.account.email ?? a.account.name}>
                  {/* Its mark in a ring of the account's 5-hour use, as in the chat's agents menu. */}
                  <RingFace pct={used} title={used !== undefined ? t("usage.meter", { label: t("usage.5h.long"), pct: Math.round(used * 100) }) : undefined}>
                    <BrandMark kind={a.kind as "claude" | "codex"} size={20} />
                  </RingFace>
                  <span className="welcome-who">
                    <b>@{a.alias}</b>
                    {a.account.name && <small>{a.account.name}</small>}
                  </span>
                  <span className="welcome-tick">{on && <Icon name="check" size={10} />}</span>
                </button>
              );
            })}
    </>
  ) : (
    <button className="welcome-agent add" onClick={() => openSettings("accounts")}>
              <Icon name="user" size={14} /> {t("welcome.noAccounts")}
            </button>
  );
  const examples = [t("welcome.example1"), t("welcome.example2"), t("welcome.example3")];

  return (
    <div className="welcome">
      <div className="welcome-inner">
        <h1>{t("welcome.title")}</h1>
        <p className="welcome-sub">{t("welcome.sub")}</p>
        <div className={`welcome-box${sending ? " busy" : ""}`}>
          <textarea
            ref={box}
            value={text}
            rows={2}
            placeholder={t("welcome.placeholder")}
            onChange={(e) => setText(e.target.value)}
            onPaste={onPaste}
            onKeyDown={(e) => {
              if (e.nativeEvent.isComposing || e.keyCode === 229) return; // IME still composing
              if (e.key === "Enter" && !e.shiftKey) (e.preventDefault(), ask());
            }}
          />
          {images.length > 0 && (
            <div className="welcome-images">
              {images.map((im, i) => (
                <span key={i} className="welcome-image">
                  <img src={im.url} alt="" />
                  <button onClick={() => setImages((x) => x.filter((_, j) => j !== i))} title={t("common.remove")} aria-label={t("common.remove")}>
                    <Icon name="close" size={11} />
                  </button>
                </span>
              ))}
            </div>
          )}
          <div className="welcome-box-bar">
            <button className={`welcome-to${picked.length ? "" : " none"}${pickAt ? " on" : ""}`} onClick={(e) => setPickAt(pickAt ? null : e.currentTarget)}>
              <span className="welcome-faces">
                {picked.map((a) => (
                  <BrandMark key={a.account.id} kind={a.kind as "claude" | "codex"} size={16} />
                ))}
              </span>
              {to}
              <Icon name="dropdown" size={12} />
            </button>
            <button className="welcome-send" disabled={!ready} onClick={ask} title={t("welcome.send")} aria-label={t("welcome.send")}>
              <Icon name={sending ? "busy" : "up"} size={15} />
            </button>
          </div>
        </div>
        {/* Who it goes to, a row under the box; the Claude look hides it for the menu on the box's "everyone (2)". */}
        <div className="welcome-agents">{agentList}</div>
        {pickAt && (
          <FloatMenu anchor={pickAt} onClose={() => setPickAt(null)} className="welcome-pick" stay>
            {agentList}
          </FloatMenu>
        )}

        <div className="welcome-head">
          <h2>{recent?.length ? t("welcome.recent") : t("welcome.try")}</h2>
          <button className="welcome-link" onClick={openProject}>
            <Icon name="folder" size={13} /> {t("session.new")} <span className="mono dim">⌘⇧N</span>
          </button>
        </div>
        {recent?.length ? (
          <div className="welcome-cards">
            {recent.map((c) => (
              <button key={c.panel} className="welcome-card" onClick={() => send({ t: "panel_focus", panel: c.panel })}>
                <b>
                  <Icon name="chat" size={14} className="ic-workspace" />
                  <span>{state?.panels[c.panel]?.title || t("kind.workspace")}</span>
                </b>
                <span className="welcome-where">{where(c.panel)}</span>
                <span className="welcome-last">
                  {c.who ? `@${c.who}：` : ""}
                  {c.text}
                </span>
                <span className="welcome-card-foot">
                  <span className="welcome-faces">
                    {c.members.map((m) => (
                      <BrandMark key={m.alias} kind={m.kind as "claude" | "codex"} size={16} />
                    ))}
                  </span>
                  <span>{ago(c.ts)}</span>
                </span>
              </button>
            ))}
          </div>
        ) : (
          <div className="welcome-examples">
            {examples.map((x) => (
              <button key={x} onClick={() => (setText(x), box.current?.focus())}>
                <Icon name="chat" size={15} className="ic-workspace" />
                {x}
              </button>
            ))}
          </div>
        )}

        <div className={`welcome-news${news ? " fresh" : ""}`}>
          <span className="welcome-ver">{version}</span>
          <span className="welcome-news-items">
            {WHATS_NEW.items.map((n) => (
              <span key={n.title} title={n.hint}>
                <Icon name={n.icon} size={13} /> {n.title}
              </span>
            ))}
          </span>
        </div>
      </div>
    </div>
  );
}
