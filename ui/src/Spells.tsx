// Spells: prompts the human keeps and casts on a message (the composer's menu, or /name), said to
// the agents after it. Shared by every chat; kept by the daemon (state.json), managed in Settings.
import { useState } from "react";
import { send, useSnapshot } from "./client";
import { t } from "./i18n";
import { Icon } from "./icons";
import type { Spell, SpellUse } from "./types";

const NONE: Spell[] = [];
export function useSpells(): Spell[] {
  return useSnapshot().state?.spells ?? NONE;
}
const save = (spells: Spell[]) => send({ t: "set_spells", spells });
/** A spell as cast on a message: what it says now (a later change doesn't touch messages sent). */
export const castOf = (s: Spell): SpellUse => ({ name: s.name, prompt: s.prompt });

/** A spell on a message (or, with `onRemove`, in the composer). */
export function SpellChip({ s, onRemove }: { s: SpellUse; onRemove?: () => void }) {
  return (
    <span className="ask-chip" title={t("spell.cast", { prompt: s.prompt })}>
      <Icon name="asks" size={12} />→ {s.name}
      {onRemove && (
        <button onClick={onRemove} aria-label={t("spell.remove", { name: s.name })}>
          <Icon name="close" />
        </button>
      )}
    </span>
  );
}

/** Settings › Spells: the list, each to edit or delete, dragged into order; a new one at the end. */
export function SpellsPane() {
  const spells = useSpells();
  const [editing, setEditing] = useState<string | null>(null); // a spell's id, or "new"
  const [drag, setDrag] = useState<number | null>(null);
  const move = (from: number, to: number) => {
    if (from === to) return;
    const l = [...spells];
    const [x] = l.splice(from, 1);
    l.splice(to, 0, x);
    save(l);
  };
  return (
    <div className="spells">
      <div className="spells-sub">{t("spell.sub")}</div>
      {spells.length === 0 && editing !== "new" && <div className="spells-empty">{t("spell.empty")}</div>}
      {spells.map((s, i) =>
        editing === s.id ? (
          <SpellEdit key={s.id} s={s} others={spells.filter((x) => x.id !== s.id)} onDone={(v) => (v && save(spells.map((x) => (x.id === s.id ? v : x))), setEditing(null))} />
        ) : (
          <div
            key={s.id}
            className={`spell-row${drag === i ? " dragging" : ""}`}
            draggable
            onDragStart={(e) => (setDrag(i), e.dataTransfer.setData("text/plain", s.id), (e.dataTransfer.effectAllowed = "move"))}
            onDragOver={(e) => (e.preventDefault(), (e.dataTransfer.dropEffect = "move"))}
            onDrop={(e) => (e.preventDefault(), drag != null && move(drag, i), setDrag(null))}
            onDragEnd={() => setDrag(null)}
          >
            <span className="spell-grip" title={t("spell.drag")}><Icon name="grip" size={14} /></span>
            <span className={`spell-name${s.hidden ? " off" : ""}`}>/{s.name}</span>
            <span className="spell-prompt" title={s.action ? undefined : s.prompt}>
              {s.hidden && <em className="spell-hidden">{t("spell.hidden")}</em>}
              {s.action === "debate" ? t("spell.debateNote") : s.prompt}
            </span>
            <button className="tk-btn" onClick={() => setEditing(s.id)}>{t("spell.edit")}</button>
            <button className="tk-btn" onClick={() => save(spells.map((x) => (x.id === s.id ? { ...x, hidden: !x.hidden } : x)))}>{t(s.hidden ? "spell.unhide" : "spell.hide")}</button>
            {/* A spell that does something of its own (Debate) can be hidden, not deleted. */}
            {!s.action && <button className="tk-btn danger" onClick={() => confirm(t("spell.confirmDelete", { name: s.name })) && save(spells.filter((x) => x.id !== s.id))}>{t("spell.delete")}</button>}
          </div>
        ),
      )}
      {editing === "new" ? (
        <SpellEdit s={{ id: "", name: "", prompt: "" }} others={spells} onDone={(v) => (v && save([...spells, { ...v, id: Math.random().toString(36).slice(2, 10) }]), setEditing(null))} />
      ) : (
        <button className="tk-btn spells-add" onClick={() => setEditing("new")}><Icon name="add" size={13} /> {t("spell.add")}</button>
      )}
    </div>
  );
}

function SpellEdit({ s, others, onDone }: { s: Spell; others: Spell[]; onDone: (v: Spell | null) => void }) {
  const [name, setName] = useState(s.name);
  const [prompt, setPrompt] = useState(s.prompt);
  const n = name.trim().replace(/^\//, "");
  const bad = !n || /\s/.test(n) ? t("spell.badName") : others.some((x) => x.name.toLowerCase() === n.toLowerCase()) ? t("spell.dupName") : "";
  const ok = !bad && (!!s.action || !!prompt.trim());
  return (
    <form className="spell-edit" onSubmit={(e) => (e.preventDefault(), ok && onDone({ ...s, name: n, prompt: s.action ? s.prompt : prompt.trim() }))} onKeyDown={(e) => e.key === "Escape" && (e.stopPropagation(), onDone(null))}>
      <label>{t("spell.name")}</label>
      <input autoFocus value={name} onChange={(e) => setName(e.target.value)} spellCheck={false} />
      {name && bad && <div className="spell-err">{bad}</div>}
      {s.action === "debate" ? (
        <div className="spells-sub">{t("spell.debateNote")}</div>
      ) : (
        <>
          <label>{t("spell.prompt")}</label>
          <textarea value={prompt} onChange={(e) => setPrompt(e.target.value)} rows={5} />
        </>
      )}
      <div className="spell-acts">
        <button type="button" className="tk-btn" onClick={() => onDone(null)}>{t("spell.cancel")}</button>
        <button type="submit" className="tk-btn pri" disabled={!ok}>{t("spell.save")}</button>
      </div>
    </form>
  );
}
