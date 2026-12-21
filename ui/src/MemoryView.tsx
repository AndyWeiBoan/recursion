// A project's memory, opened from its row on the Knowledge page: its lessons (turn off, delete),
// what happened lately, its terms with their other names, and 整理記憶 (tidy, only by hand).
import { useState } from "react";
import { t } from "./i18n";
import { Icon } from "./icons";
import { deleteLesson, lessonLabel, setLessonOff, tidyMemory, useMemory, useTidy, type Lesson } from "./memoryStore";
import { when } from "./Knowledge";

/** The newest this many events are listed. */
const EVENTS_LISTED = 60;

export function MemoryView({ project }: { project: string }) {
  const m = useMemory(project);
  const tidy = useTidy(project);
  const [tab, setTab] = useState<"lessons" | "events" | "terms">("lessons");
  if (!m) return <p className="dim">{t("common.loading")}</p>;
  const live = m.lessons.filter((l) => !l.off);
  const off = m.lessons.filter((l) => l.off);
  const bare = m.terms.filter((x) => !x.aliases?.length).length;
  return (
    <div className="mem">
      <div className="mem-tidy">
        <button disabled={tidy?.state === "working"} onClick={() => tidyMemory(project)} title={t("mem.tidyHint")}>
          <Icon name={tidy?.state === "working" ? "busy" : "summarize"} size={14} /> {tidy?.state === "working" ? t("mem.tidying") : t("mem.tidy")}
        </button>
        {tidy?.state === "done" && <p className="mem-report">{tidy.report}</p>}
        {tidy?.state === "failed" && <p className="mem-report err">{tidy.error}</p>}
      </div>
      <div className="kn-dtabs" role="tablist">
        {(["lessons", "events", "terms"] as const).map((k) => (
          <button key={k} role="tab" aria-selected={tab === k} className={tab === k ? "on" : ""} onClick={() => setTab(k)}>
            {t(`mem.tab.${k}`)} <span className="dim">{k === "lessons" ? live.length : k === "events" ? m.events.length : m.terms.length}</span>
          </button>
        ))}
      </div>
      {tab === "lessons" && (
        <>
          {!m.lessons.length && <p className="dim">{t("mem.noLessons")}</p>}
          {[...live, ...off].map((l) => (
            <LessonCard key={l.id} project={project} l={l} />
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
                <span className="dim mem-when">
                  {e.alias ? `@${e.alias} · ` : ""}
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

function LessonCard({ project, l }: { project: string; l: Lesson }) {
  const [sure, setSure] = useState(false);
  return (
    <div className={`mem-lesson${l.off ? " off" : ""}`}>
      <div className="mem-lhead">
        <b>{lessonLabel(l)}</b> <span>{l.when}</span>
      </div>
      <dl>
        <dt>{t("mem.tried")}</dt>
        <dd>{l.tried}</dd>
        <dt>{t("mem.worked")}</dt>
        <dd>{l.worked}</dd>
      </dl>
      <p className="dim mem-when">
        {l.by ? `@${l.by} · ` : ""}
        {when(l.updated || l.at)}
        {l.evidence.length > 0 && ` · ${l.evidence.map((n) => `#${n}`).join(" ")}`}
        {l.off && ` · ${t("mem.offBecause", { why: l.off })}`}
      </p>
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
