// Settings > About, a row of its own: the speech model dictation uses (SenseVoice Small, ~240 MB,
// offline). It is fetched only when the human asks for it here; the 🎙 in a chat box brings them
// here the first time. Fetched, it can be taken off again.
import { useEffect, useRef, useState } from "react";
import { t } from "./i18n";

type St = { model: boolean; downloading: boolean; size: number };
async function call<T>(cmd: string): Promise<T> {
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<T>(cmd);
}
const mb = (n: number) => Math.round(n / 1e6);

// Brought here by the 🎙 (no model yet): the row breathes like the chat box does while recording,
// until the download is asked for (or a while has passed).
let pointed = false;
export function pointAtVoiceModel() {
  pointed = true;
}

export function VoiceModelSection() {
  const [st, setSt] = useState<St | null>(null);
  const [prog, setProg] = useState<{ got: number; total: number } | null>(null);
  const [err, setErr] = useState("");
  const [sure, setSure] = useState(false);
  const [lit, setLit] = useState(() => pointed);
  const row = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!lit) return;
    pointed = false;
    row.current?.scrollIntoView({ block: "center", behavior: "smooth" });
    const t = window.setTimeout(() => setLit(false), 12000);
    return () => window.clearTimeout(t);
  }, [lit]);
  const refresh = () => void call<St>("voice_state").then(setSt, (e) => setErr(String(e)));
  useEffect(() => {
    refresh();
    let off: (() => void) | undefined;
    void import("@tauri-apps/api/event").then(({ listen }) => listen<{ got: number; total: number }>("voice-download", (e) => setProg(e.payload)).then((f) => (off = f)));
    return () => off?.();
  }, []);
  const download = async () => {
    setLit(false);
    setErr("");
    setProg({ got: 0, total: st?.size ?? 0 });
    try {
      await call("voice_download");
    } catch (e) {
      setErr(String(e));
    }
    setProg(null);
    refresh();
  };
  const remove = async () => {
    setSure(false);
    try {
      await call("voice_delete");
    } catch (e) {
      setErr(String(e));
    }
    refresh();
  };
  if (!st) return null;
  const busy = !!prog || st.downloading;
  const pct = prog && prog.total ? Math.min(100, Math.round((prog.got / prog.total) * 100)) : null;
  return (
    <div ref={row} className={`set-restart set-voice${lit ? " lit" : ""}`}>
        <div>
          <b>{t("voice.model")}</b>
          <p className="dim">{st.model ? t("voice.modelReady") : busy ? t("voice.modelFetching") : t("voice.modelMissing", { mb: mb(st.size) })}</p>
          {busy && (
            <div className="update-prog">
              <div className={`update-track${pct === null ? " unknown" : ""}`} role="progressbar" aria-valuemin={0} aria-valuemax={100} aria-valuenow={pct ?? undefined}>
                <span style={{ width: `${pct ?? 100}%` }} />
              </div>
              <span className="dim update-num">{prog && prog.total ? `${pct}% · ${mb(prog.got)} / ${mb(prog.total)} MB` : ""}</span>
            </div>
          )}
          {err && <p className="err">{err}</p>}
        </div>
        {st.model ? (
          sure ? (
            <span className="set-voice-sure">
              <button onClick={() => setSure(false)}>{t("common.cancel")}</button>
              <button className="danger" onClick={() => void remove()}>{t("voice.delete")}</button>
            </span>
          ) : (
            <button onClick={() => setSure(true)}>{t("voice.delete")}</button>
          )
        ) : (
          <button className="primary" disabled={busy} onClick={() => void download()}>
            {busy ? t("voice.downloadingShort") : t("voice.download")}
          </button>
        )}
    </div>
  );
}
