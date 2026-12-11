// Settings → 遠端主機: other computers' Recursion over SSH. Each host is tested (SSH gets in,
// Recursion is installed, its daemon runs) and opened in a window of its own; the app does the
// SSH (src-tauri/src/remote.rs), so this page is the desktop app's only.
import { useEffect, useState } from "react";
import { t } from "./i18n";
import { Icon } from "./icons";

type Check = { step: "ssh" | "installed" | "daemon" | "stopped" | "protocol"; ok: boolean; detail: string };

async function call<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<T>(cmd, args);
}

/** The host this window shows, when it is another computer's Recursion. */
export const remoteHost = new URLSearchParams(location.search).get("remote");

export function RemotePane() {
  const [saved, setSaved] = useState<string[]>([]);
  const [config, setConfig] = useState<string[]>([]);
  const [host, setHost] = useState("");
  const [suggest, setSuggest] = useState(false);
  const [hi, setHi] = useState(0);
  const [checks, setChecks] = useState<Record<string, Check[] | "testing">>({});
  const [connecting, setConnecting] = useState<string | null>(null);
  const [error, setError] = useState<Record<string, string>>({});

  useEffect(() => {
    call<{ saved: string[]; config: string[] }>("remote_list").then((r) => (setSaved(r.saved), setConfig(r.config)));
  }, []);

  if (!("__TAURI_INTERNALS__" in window)) return <p className="dim">{t("remote.desktopOnly")}</p>;

  const save = (list: string[]) => (setSaved(list), call("remote_save", { hosts: list }));
  const add = (h: string) => {
    h = h.trim();
    if (h && !saved.includes(h)) save([...saved, h]);
    setHost("");
  };
  const test = async (h: string) => {
    setChecks((c) => ({ ...c, [h]: "testing" }));
    const r = await call<Check[]>("remote_test", { host: h });
    setChecks((c) => ({ ...c, [h]: r }));
  };
  const connect = async (h: string) => {
    setConnecting(h);
    setError((e) => ({ ...e, [h]: "" }));
    try {
      await call("remote_connect", { host: h });
    } catch (e) {
      setError((x) => ({ ...x, [h]: String(e) }));
    }
    setConnecting(null);
  };
  const picks = config.filter((h) => !saved.includes(h));
  // The input's own list: what is typed anywhere in the name, any case (the system's datalist
  // only matches the start, and showed a few rows with the rest out of sight).
  const q = host.trim().toLowerCase();
  const matches = picks.filter((h) => h.toLowerCase().includes(q));
  const open = suggest && matches.length > 0 && !(matches.length === 1 && matches[0] === host.trim());

  return (
    <div className="remote">
      <p className="dim">{t("remote.intro")}</p>
      <form className="repos-add remote-add" onSubmit={(e) => (e.preventDefault(), add(open && matches[hi] ? matches[hi] : host), setSuggest(false))}>
        <input
          value={host}
          onChange={(e) => (setHost(e.target.value), setSuggest(true), setHi(0))}
          onFocus={() => setSuggest(true)}
          onBlur={() => setTimeout(() => setSuggest(false), 120)}
          onKeyDown={(e) => {
            if (!open) return;
            if (e.key === "ArrowDown") (e.preventDefault(), setHi((i) => Math.min(i + 1, matches.length - 1)));
            else if (e.key === "ArrowUp") (e.preventDefault(), setHi((i) => Math.max(i - 1, 0)));
            else if (e.key === "Escape") (e.stopPropagation(), setSuggest(false));
          }}
          placeholder={t("remote.placeholder")}
          spellCheck={false}
          role="combobox"
          aria-expanded={open}
          aria-controls="remote-suggest"
        />
        {open && (
          <ul className="remote-suggest" id="remote-suggest" role="listbox">
            {matches.map((h, i) => (
              <li key={h} role="option" aria-selected={i === hi} className={i === hi ? "on" : ""} onMouseDown={(e) => (e.preventDefault(), add(h), setSuggest(false))} onMouseEnter={() => setHi(i)}>
                {h}
              </li>
            ))}
          </ul>
        )}
        <button className="primary" disabled={!host.trim()}>
          {t("remote.add")}
        </button>
      </form>
      {picks.length > 0 && (
        <div className="remote-picks">
          <span className="dim">{t("remote.fromConfig")}</span>
          {picks.map((h) => (
            <button key={h} className="repos-ghost" onClick={() => add(h)}>
              <Icon name="add" size={12} /> {h}
            </button>
          ))}
        </div>
      )}
      {saved.length === 0 ? (
        <p className="dim">{t("remote.none")}</p>
      ) : (
        saved.map((h) => {
          const c = checks[h];
          return (
            <div key={h} className="remote-host">
              <div className="remote-row">
                <Icon name="conn" size={15} />
                <b>{h}</b>
                <span className="remote-acts">
                  <button className="repos-ghost" disabled={c === "testing"} onClick={() => test(h)}>
                    {t(c === "testing" ? "remote.testing" : "remote.test")}
                  </button>
                  <button className="primary" disabled={connecting !== null} onClick={() => connect(h)}>
                    {t(connecting === h ? "remote.connecting" : "remote.connect")}
                  </button>
                  <button className="repos-ghost danger" title={t("remote.remove")} onClick={() => save(saved.filter((x) => x !== h))}>
                    <Icon name="trash" size={13} />
                  </button>
                </span>
              </div>
              {Array.isArray(c) && c.length > 0 && (
                <ul className="remote-checks">
                  {c.map((x) => (
                    <li key={x.step} className={x.ok ? "ok" : "bad"}>
                      <Icon name={x.ok ? "check" : "warn"} size={13} />
                      <span>{t(`remote.check.${x.step}${x.ok ? "" : "Bad"}`, { detail: x.detail })}</span>
                      {!x.ok && x.step === "ssh" && <code>{x.detail}</code>}
                    </li>
                  ))}
                </ul>
              )}
              {error[h] && <span className="field-hint warn">{error[h]}</span>}
            </div>
          );
        })
      )}
    </div>
  );
}
