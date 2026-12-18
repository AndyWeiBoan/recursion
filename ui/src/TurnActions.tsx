// Under an agent's answer (a turn): copy · 👍 · 👎 · ↻ (agents/rate.rs). 👍 puts what it settles
// in the Wiki; 👎 tells the agent what is wrong and doubts the answer; ↻ asks it to answer again.
import { useEffect, useRef, useState } from "react";
import { copyText } from "./clipboard";
import { send, getWorkspace } from "./client";
import { t } from "./i18n";
import { Icon } from "./icons";
import type { Member, Msg, Rating } from "./types";
import { openWiki } from "./WikiViews";
import { sentencesToTranslate, showTranslation, useShownTranslation, type Lang } from "./bilingual";

export function TurnActions({ panel, turn, who, rating, latest }: { panel: string; turn: Msg[]; who?: Member; rating?: Rating; latest: boolean }) {
  const head = turn[0];
  const words = turn.flatMap((m) => (m.kind === "text" ? [m.text] : [])).join("\n\n").trim();
  const failed = turn.some((m) => m.kind === "error");
  const changed = turn.flatMap((m) => (m.kind === "changes" ? m.changed : [])).length;
  // A debate's or workflow's step: answering it again would upset the run.
  const inRun = !!head.run;
  const [copied, setCopied] = useState(false);
  const [asking, setAsking] = useState(false);
  const [note, setNote] = useState("");
  const [confirm, setConfirm] = useState(false);
  const timer = useRef<number>();
  useEffect(() => () => window.clearTimeout(timer.current), []);
  const up = rating?.up === true;
  const down = rating?.up === false;
  const copy = () =>
    void copyText(words).then((ok) => {
      if (!ok) return;
      setCopied(true);
      window.clearTimeout(timer.current);
      timer.current = window.setTimeout(() => setCopied(false), 2000);
    });
  const rate = (v: boolean | undefined, n = "") => send({ t: "msg_rate", panel, msg: head.id, up: v, note: n || undefined });
  const onDown = () => {
    if (down) return rate(undefined);
    setAsking(true);
  };
  const sendDown = () => {
    rate(false, note.trim());
    setAsking(false);
    setNote("");
  };
  const redo = () => (changed > 0 ? setConfirm(true) : send({ t: "msg_redo", panel, msg: head.id }));
  const project = getWorkspace(panel)?.recaps?.find((x) => !x.deleted)?.project;
  // 文A: the answer's words sentence by sentence, each with its translation under it. Hovered, 中 and
  // EN slide out to pick the language; a plain click shows (or hides) it in the one picked last.
  const texts = turn.filter((m): m is Extract<Msg, { kind: "text" }> => m.kind === "text" && !m.streaming && !!m.text.trim());
  const showing = useShownTranslation(texts[0]?.id ?? "");
  const making = !!showing && texts.some((m) => m.bilingual?.some((b) => b.to === showing && b.making));
  const failedTr = !!showing && texts.some((m) => m.bilingual?.some((b) => b.to === showing && b.error));
  const translate = (lang: Lang) => {
    for (const m of texts) {
      const sentences = sentencesToTranslate(m.text);
      if (sentences.length) send({ t: "ws_translate_sentences", panel, msg: m.id, to: lang, sentences });
    }
    showTranslation(texts.map((m) => m.id), lang);
  };
  const hide = () => showTranslation(texts.map((m) => m.id), null);
  // Shown on the latest answer, on one rated, or while something of it is open; else on hover.
  const shown = latest || !!rating || asking || confirm || copied;
  return (
    <div className={`turn-actions${shown ? "" : " ghost"}`}>
      <div className="ta-bar">
        {words && (
          <button className={`ta-b${copied ? " on" : ""}`} onClick={copy} title={copied ? t("act.copied") : t("act.copy")} aria-label={t("act.copy")}>
            <Icon name={copied ? "check" : "copy"} size={15} />
          </button>
        )}
        {!failed && (
          <>
            <button className={`ta-b up${up ? " on" : ""}`} onClick={() => rate(up ? undefined : true)} title={up ? t("act.upOn") : t("act.up")} aria-label={t("act.up")} aria-pressed={up}>
              <Icon name="thumbUp" size={15} />
            </button>
            <button className={`ta-b down${down ? " on" : ""}`} onClick={onDown} title={down ? t("act.downOn") : t("act.down")} aria-label={t("act.down")} aria-pressed={down}>
              <Icon name="thumbDown" size={15} />
            </button>
          </>
        )}
        {!inRun && who && (
          failed ? (
            <button className="ta-b ta-retry" onClick={redo} title={t("act.retry")}>
              <Icon name="reload" size={15} /> {t("act.retry")}
            </button>
          ) : (
            <button className="ta-b" onClick={redo} title={t("act.redo")} aria-label={t("act.redo")}>
              <Icon name="reload" size={15} />
            </button>
          )
        )}
        {texts.length > 0 && !turn.some((m) => m.streaming) && (
          <span className={`ta-tr${showing ? " on" : ""}`}>
            <span className={`ta-b ta-tr-ic${making ? " busy" : ""}${failedTr ? " bad" : ""}`} title={t("act.translate")} aria-hidden>
              <Icon name="translate" size={15} />
            </span>
            <span className="ta-tr-langs">
              <button className={showing === "zh-TW" ? "on" : undefined} aria-pressed={showing === "zh-TW"} onClick={() => (showing === "zh-TW" ? hide() : translate("zh-TW"))} title={showing === "zh-TW" ? t("act.translateHide") : t("act.translateZh")}>中</button>
              <button className={showing === "en" ? "on" : undefined} aria-pressed={showing === "en"} onClick={() => (showing === "en" ? hide() : translate("en"))} title={showing === "en" ? t("act.translateHide") : t("act.translateEn")}>EN</button>
            </span>
          </span>
        )}
        {up && rating?.state === "working" && <span className="ta-chip dim">{t("act.pinning")}</span>}
        {up && rating?.state === "done" && (
          <span className="ta-chip ok">
            <Icon name="check" size={12} /> {t("act.inWiki")}
            {project && (
              <>
                {" · "}
                <button className="ta-link" onClick={() => openWiki(panel, { project, chat: panel })}>{t("act.see")}</button>
              </>
            )}
          </span>
        )}
        {up && rating?.state === "failed" && (
          <span className="ta-chip bad" title={rating.error}>
            {t("act.pinFailed", { error: rating.error ?? "" })}
          </span>
        )}
      </div>
      {confirm && (
        <div className="ta-pop">
          <b>{t("act.redoConfirm", { n: changed })}</b>
          <span className="dim">{t("act.redoConfirmHint", { alias: who?.alias ?? "" })}</span>
          <div className="ta-pop-btns">
            <button onClick={() => setConfirm(false)}>{t("act.cancel")}</button>
            <button className="primary" onClick={() => (setConfirm(false), send({ t: "msg_redo", panel, msg: head.id }))}>{t("act.redoGo")}</button>
          </div>
        </div>
      )}
      {asking && (
        <div className="ta-ask">
          <div className="ta-ask-box">
            <input
              autoFocus
              value={note}
              placeholder={t("act.downAsk")}
              onChange={(e) => setNote(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter" && !(e.nativeEvent.isComposing || e.keyCode === 229)) sendDown();
                if (e.key === "Escape") setAsking(false);
              }}
            />
            <button className="ta-cancel" onClick={() => setAsking(false)}>{t("act.cancel")}</button>
            <button className="ta-send" onClick={sendDown} aria-label={t("act.downSend")}>
              <Icon name="up" size={14} />
            </button>
          </div>
          <span className="ta-local">{t("act.local")}</span>
        </div>
      )}
    </div>
  );
}
