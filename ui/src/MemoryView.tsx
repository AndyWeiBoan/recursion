// A project's memory, opened from its row on the Knowledge page: its lessons (turn off, delete),
// what happened lately, its terms with their other names, and 整理記憶 (tidy, only by hand).
import { useState } from "react";
import { t } from "./i18n";
import { Icon } from "./icons";
import { deleteLesson, isNote, lessonLabel, MISTAKES, setLessonOff, tidyMemory, useMemory, useTidy, type Lesson, type MemEvent } from "./memoryStore";
import { when } from "./Knowledge";
import { send } from "./client";

/** "大類 › 小類". */
const kindName = (x: { group?: string; category?: string }) => (x.group ? (x.category ? `${x.group} › ${x.category}` : x.group) : "");

/** The Dashboard, on its 錯誤 tab. */
function openMistakes() {
  send({ t: "home_page", kind: "dashboard" });
  try {
    const k = "recursion.dashboard";
    localStorage.setItem(k, JSON.stringify({ ...JSON.parse(localStorage.getItem(k) ?? "{}"), tab: "errors" }));
  } catch {}
  window.dispatchEvent(new CustomEvent("recursion:dash-tab", { detail: "errors" }));
}

/** The newest this many events are listed. */
const EVENTS_LISTED = 60;

export function MemoryView({ project }: { project: string }) {
  const m = useMemory(project);
  const tidy = useTidy(project);
  const [tab, setTab] = useState<"lessons" | "notes" | "events" | "terms">("lessons");
  if (!m) return <p className="dim">{t("common.loading")}</p>;
  const byId = new Map(m.lessons.map((l) => [l.id, l]));
  // The lessons (L) on their tab, the notes (N) on theirs: those in use, then those turned off.
  const shown = (notes: boolean) => m.lessons.filter((l) => isNote(l) === notes);
  const live = (notes: boolean) => shown(notes).filter((l) => !l.off);
  const bare = m.terms.filter((x) => !x.aliases?.length).length;
  // The last 30 days' mistakes, in a line, and the kind made most.
  const since = Date.now() - 30 * 86_400_000;
  const wrong = m.events.filter((e) => MISTAKES.includes(e.kind) && e.at >= since);
  const most = Object.entries(wrong.reduce<Record<string, number>>((a, e) => (e.group ? ((a[e.group] = (a[e.group] ?? 0) + 1), a) : a), {})).sort((a, b) => b[1] - a[1])[0];
  return (
    <div className="mem">
      <div className="mem-tidy">
        <button disabled={tidy?.state === "working"} onClick={() => tidyMemory(project)} title={t("mem.tidyHint")}>
          <Icon name={tidy?.state === "working" ? "busy" : "summarize"} size={14} /> {tidy?.state === "working" ? t("mem.tidying") : t("mem.tidy")}
        </button>
        {tidy?.state === "done" && <p className="mem-report">{tidy.report}</p>}
        {tidy?.state === "failed" && <p className="mem-report err">{tidy.error}</p>}
      </div>
      {wrong.length > 0 && (
        <p className="mem-errline">
          {most ? t("mem.errLine", { n: wrong.length, top: most[0] }) : t("mem.errLineNone", { n: wrong.length })}{" "}
          <button className="linkish" onClick={openMistakes}>{t("mem.errOpen")} →</button>
        </p>
      )}
      <div className="kn-dtabs" role="tablist">
        {(["lessons", "notes", "events", "terms"] as const).map((k) => (
          <button key={k} role="tab" aria-selected={tab === k} className={tab === k ? "on" : ""} onClick={() => setTab(k)}>
            {t(`mem.tab.${k}`)} <span className="dim">{k === "lessons" ? live(false).length : k === "notes" ? live(true).length : k === "events" ? m.events.length : m.terms.length}</span>
          </button>
        ))}
      </div>
      {(tab === "lessons" || tab === "notes") && (
        <>
          {!shown(tab === "notes").length && <p className="dim">{t(tab === "notes" ? "mem.noNotes" : "mem.noLessons")}</p>}
          {[...live(tab === "notes"), ...shown(tab === "notes").filter((l) => l.off)].map((l) => (
            <LessonCard key={l.id} project={project} l={l} from={m.events.filter((e) => l.events?.includes(e.id))} />
          ))}
        </>
      )}
      {tab === "events" && (
        <ul className="mem-events">
          {!m.events.length && <li className="dim">{t("mem.noEvents")}</li>}
          {m.events
            .slice(-EVENTS_LISTED)
            .reverse()
            .map((e) => (
              <li key={e.id}>
                <span className={`kn-tag mem-k-${e.kind}`}>{t(`mem.kind.${e.kind}`)}</span> <b>{e.text}</b>
                {e.outcome && <span className="dim"> → {e.outcome}</span>}
                {e.group && <span className="kn-tag mem-kind">{kindName(e)}</span>}
                {e.lesson && byId.has(e.lesson) && <span className="kn-tag mem-link" title={byId.get(e.lesson)!.when}>{t("mem.learned", { l: lessonLabel(byId.get(e.lesson)!) })}</span>}
                <span className="dim mem-when">
                  {e.alias ? `@${e.alias}${e.model ? ` (${e.model})` : ""} · ` : ""}
                  {when(e.at)}
                </span>
              </li>
            ))}
        </ul>
      )}
      {tab === "terms" && (
        <>
          {bare > 0 && <p className="dim">{t("mem.bareTerms", { n: bare })}</p>}
          <table className="mem-terms">
            <thead>
              <tr>
                <th>{t("mem.term")}</th>
                <th>{t("mem.aliases")}</th>
              </tr>
            </thead>
            <tbody>
              {m.terms.map((x) => (
                <tr key={x.name} title={x.desc}>
                  <td>{x.name}</td>
                  <td>{x.aliases?.length ? x.aliases.join(" · ") : <span className="dim">—</span>}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </>
      )}
    </div>
  );
}

function LessonCard({ project, l, from }: { project: string; l: Lesson; from: MemEvent[] }) {
  const [sure, setSure] = useState(false);
  return (
    <div className={`mem-lesson${l.off ? " off" : ""}`}>
      <div className="mem-lhead">
        <b>{lessonLabel(l)}</b> <span>{l.when}</span>
        {l.group && <span className="kn-tag mem-kind">{kindName(l)}</span>}
      </div>
      {isNote(l) ? (
        <p className="mem-note">{l.worked}</p>
      ) : (
        <dl>
          <dt>{t("mem.tried")}</dt>
          <dd>{l.tried}</dd>
          <dt>{t("mem.worked")}</dt>
          <dd>{l.worked}</dd>
        </dl>
      )}
      <p className="dim mem-when">
        {l.by ? `@${l.by} · ` : ""}
        {when(l.updated || l.at)}
        {l.evidence.length > 0 && ` · ${l.evidence.map((n) => `#${n}`).join(" ")}`}
        {l.off && ` · ${t("mem.offBecause", { why: l.off })}`}
      </p>
      {from.some((e) => e.kind !== "lesson") && (
        <p className="dim mem-when">
          {t("mem.from")}{" "}
          {from.filter((e) => e.kind !== "lesson").map((e) => `${t(`mem.kind.${e.kind}`)}「${e.text.slice(0, 40)}」`).join("、")}
        </p>
      )}
      <div className="mem-lfoot">
        {l.off ? (
          <button onClick={() => setLessonOff(project, l.id, "")}>
            <Icon name="unarchive" size={13} /> {t("mem.turnOn")}
          </button>
        ) : (
          <button onClick={() => setLessonOff(project, l.id, t("mem.offByHuman"))} title={t("mem.turnOffHint")}>
            <Icon name="archive" size={13} /> {t("mem.turnOff")}
          </button>
        )}
        <button className={sure ? "danger" : ""} onClick={() => (sure ? deleteLesson(project, l.id) : setSure(true))}>
          <Icon name="trash" size={13} /> {sure ? t("know.deleteSure") : t("know.delete")}
        </button>
      </div>
    </div>
  );
}
