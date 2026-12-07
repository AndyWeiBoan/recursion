// Home › Dashboard › Project activity: all projects, then each one, then its commits (files and
// lines changed, by the agents and by the human), and its git worktrees, the idle ones to let go
// of to free the disk (their branches kept). Numbers from the daemon (gitstats.rs), read from git.
import { Fragment, useEffect, useState } from "react";
import { t } from "./i18n";
import { send, useHome, type GitProject, type GitTree } from "./client";
import { ago } from "./Usage";
import { ask } from "./ask";
import { Run } from "./Dashboard";
import { Icon } from "./icons";

const num = (n: number) => n.toLocaleString();
const gb = (b: number) => (b <= 0 ? "—" : b < 1e9 ? `${(b / 1e6).toFixed(0)} MB` : `${(b / 1e9).toFixed(1)} GB`);
type Metric = "commits" | "lines" | "files";

export function ProjectsReport({ days, session, tick, stamp, onAsk }: { days: number; session: string | null; tick: number; stamp: number; onAsk: () => void }) {
  const { git } = useHome();
  const [open, setOpen] = useState<string | null>(null);
  // Asked for again with each new span, on the refresh button, and every minute while it is on screen.
  useEffect(() => {
    const ask = () => (onAsk(), send({ t: "git_report", days, tz: -new Date().getTimezoneOffset() }));
    ask();
    const id = setInterval(ask, 60_000);
    return () => clearInterval(id);
  }, [days, tick]); // eslint-disable-line react-hooks/exhaustive-deps
  if (!git || git.days !== days) return <div className="dash-empty dim">{t("dash.loading")}</div>;
  const all = git.projects.filter((p) => !session || p.id === session);
  const repos = all.filter((p) => p.git);
  const sum = (f: (p: GitProject) => number) => repos.reduce((a, p) => a + f(p), 0);
  const trees = repos.flatMap((p) => p.trees ?? []);
  const free = trees.filter((x) => x.state === "free");
  const shown = session ? all[0]?.id : open;
  // After a worktree is let go of, locked or forgotten: the numbers again (asked after it, so answered after it).
  const again = () => send({ t: "git_report", days, tz: -new Date().getTimezoneOffset() });

  return (
    <Fragment key={stamp}>
      <div className="dash-kpis">
        <div className="dash-card">
          <span className="dim">{t("proj.commits")}</span>
          <b>
            <Run n={sum((p) => p.commits ?? 0)} show={(n) => num(Math.round(n))} />
          </b>
          <span className="dim">{t("proj.byWho", { agent: num(sum((p) => p.agent ?? 0)), you: num(sum((p) => (p.commits ?? 0) - (p.agent ?? 0))) })}</span>
        </div>
        <div className="dash-card">
          <span className="dim">{t("proj.files")}</span>
          <b>
            <Run n={sum((p) => p.files ?? 0)} show={(n) => num(Math.round(n))} />
          </b>
          <span className="dim">{t("proj.inProjects", { n: repos.length })}</span>
        </div>
        <div className="dash-card">
          <span className="dim">{t("proj.lines")}</span>
          <b className="dash-down">
            +<Run n={sum((p) => p.add ?? 0)} show={(n) => num(Math.round(n))} />
          </b>
          <span>
            <span className="dash-up">−{num(sum((p) => p.del ?? 0))}</span> <span className="dim">· {t("proj.net", { n: num(sum((p) => (p.add ?? 0) - (p.del ?? 0))) })}</span>
          </span>
        </div>
        <div className="dash-card">
          <span className="dim">{t("proj.trees")}</span>
          <b>{gb(trees.reduce((a, x) => a + x.bytes, 0))}</b>
          <span className={free.length ? "dash-down" : "dim"}>{t("proj.freeable", { size: gb(free.reduce((a, x) => a + x.bytes, 0)), n: free.length, of: trees.length })}</span>
        </div>
      </div>
      <div className="dash-card">
        <table className="dash-table dtool-table">
          <thead>
            <tr>
              <th>{t("proj.project")}</th>
              <th className="n">{t("proj.commits")}</th>
              <th className="n">{t("proj.agentShare")}</th>
              <th className="n">{t("proj.files")}</th>
              <th className="n">{t("proj.lines")}</th>
              <th className="n">{t("proj.trees")}</th>
            </tr>
          </thead>
          <tbody>
            {all.map((p, i) => (
              <Fragment key={p.id}>
                <tr className={`dtool-row${shown === p.id ? " on" : ""}${p.git ? "" : " off"}`} style={{ "--i": i } as React.CSSProperties} onClick={() => p.git && !session && setOpen(open === p.id ? null : p.id)}>
                  <td className="dash-name dtool-name">
                    {p.git && <span className="dim">{shown === p.id ? "▾" : "▸"}</span>} {p.name}
                    {p.trunk && <small className="dim"> ⎇ {p.trunk}</small>}
                  </td>
                  {p.git ? (
                    <>
                      <td className="n">{num(p.commits ?? 0)}</td>
                      <td className="n">{p.commits ? `${Math.round(((p.agent ?? 0) / p.commits) * 100)}%` : "—"}</td>
                      <td className="n">{num(p.files ?? 0)}</td>
                      <td className="n">
                        <span className="dash-down">+{num(p.add ?? 0)}</span> <span className="dash-up">−{num(p.del ?? 0)}</span>
                      </td>
                      <td className="n">
                        {p.trees?.length ? `${p.trees.length} · ${gb(p.trees.reduce((a, x) => a + x.bytes, 0))}` : "—"}
                      </td>
                    </>
                  ) : (
                    <td colSpan={5} className="dim">
                      {t("proj.noGit")}
                    </td>
                  )}
                </tr>
                {shown === p.id && p.git && (
                  <tr className="dtool-detail">
                    <td colSpan={6}>
                      <Project p={p} />
                    </td>
                  </tr>
                )}
              </Fragment>
            ))}
          </tbody>
        </table>
      </div>
      <div className="dash-card dproj">
        <Trees repos={repos} again={again} />
      </div>
      <p className="dim dtool-note">{t("proj.note")}</p>
    </Fragment>
  );
}

/** One project: each day, the files changed most, its latest commits. */
function Project({ p }: { p: GitProject }) {
  const [metric, setMetric] = useState<Metric>("commits");
  const [commit, setCommit] = useState<string | null>(null);
  const daily = p.daily ?? [];
  const parts = (d: number[]) => (metric === "commits" ? [d[1], d[0] - d[1]] : metric === "lines" ? [d[2], d[3]] : [d[4]]);
  const peak = Math.max(1, ...daily.map((d) => parts(d).reduce((a, b) => a + b, 0)));
  const colors = metric === "commits" ? ["var(--or)", "var(--bl)"] : metric === "lines" ? ["var(--ok)", "var(--pk)"] : ["var(--line-mid)"];
  const legend = metric === "commits" ? [t("proj.agent"), t("stats.who.you")] : metric === "lines" ? [t("proj.added"), t("proj.removed")] : [t("proj.files")];
  const max = Math.max(1, ...(p.recent ?? []).map((c) => c.add + c.del));
  return (
    <div className="dproj">
      <div className="dtool-grid">
        <div>
          <h4>
            {t("proj.daily")}
            <span className="dash-seg dproj-mini">
              {(["commits", "lines", "files"] as const).map((m) => (
                <button key={m} className={m === metric ? "on" : ""} onClick={() => setMetric(m)}>
                  {t(`proj.m.${m}`)}
                </button>
              ))}
            </span>
          </h4>
          <div className="dproj-chart">
            {daily.map((d, i) => (
              <i key={i} title={parts(d).join(" / ")}>
                {parts(d).map((v, k) => (
                  <i key={k} style={{ height: `${(v / peak) * 70}px`, background: colors[k] }} />
                ))}
              </i>
            ))}
          </div>
          <div className="dash-legend">
            {legend.map((l, k) => (
              <span key={l} style={{ "--c": colors[k] } as React.CSSProperties}>
                {l}
              </span>
            ))}
          </div>
        </div>
        <div>
          <h4>{t("proj.topFiles")}</h4>
          {(p.top ?? []).length === 0 && <div className="dim">—</div>}
          {(p.top ?? []).map(([f, n, a, r]) => (
            <div key={f} className="dproj-file">
              <code title={f}>{f}</code>
              <span className="dim">{t("proj.times", { n })}</span>
              <span>
                <span className="dash-down">+{num(a)}</span> <span className="dash-up">−{num(r)}</span>
              </span>
            </div>
          ))}
        </div>
      </div>
      <h4>{t("proj.recent")}</h4>
      {(p.recent ?? []).length === 0 ? (
        <div className="dim">{t("proj.noCommits")}</div>
      ) : (
        <table className="dash-table dproj-commits">
          <tbody>
            {(p.recent ?? []).map((c) => (
              <Fragment key={c.hash}>
                <tr onClick={() => setCommit(commit === c.hash ? null : c.hash)}>
                  <td className="dash-msg">
                    <code className="dim">{c.hash}</code> {c.subject}
                  </td>
                  <td>
                    <span className={`dproj-who${c.agent ? "" : " you"}`}>{c.agent ? t("proj.agent") : t("stats.who.you")}</span>
                  </td>
                  <td className="n">{t("proj.nFiles", { n: c.n })}</td>
                  <td className="n">
                    <span className="dash-down">+{num(c.add)}</span> <span className="dash-up">−{num(c.del)}</span>
                    <span className="dproj-lines" style={{ width: `${Math.max(6, ((c.add + c.del) / max) * 56)}px` }}>
                      <i style={{ flex: c.add || 0.01 }} />
                      <i style={{ flex: c.del || 0.01 }} />
                    </span>
                  </td>
                  <td className="n dim">{ago(c.at)}</td>
                </tr>
                {commit === c.hash &&
                  c.files.map(([f, a, r]) => (
                    <tr key={f} className="dproj-cfile">
                      <td colSpan={3}>
                        <code>{f}</code>
                      </td>
                      <td className="n">
                        <span className="dash-down">+{num(a)}</span> <span className="dash-up">−{num(r)}</span>
                      </td>
                      <td />
                    </tr>
                  ))}
                {commit === c.hash && c.n > c.files.length && (
                  <tr className="dproj-cfile">
                    <td colSpan={5} className="dim">
                      {t("proj.moreFiles", { n: c.n - c.files.length })}
                    </td>
                  </tr>
                )}
              </Fragment>
            ))}
          </tbody>
        </table>
      )}
    </div>
  );
}

/** Every project's worktrees, a section of their own: how big, when last used, and whether each can be let go of now (and why not). */
function Trees({ repos, again }: { repos: GitProject[]; again: () => void }) {
  // Every project's, the most recently used first; each with its repo and project to act on.
  const trees = repos.flatMap((p) => (p.trees ?? []).map((x) => ({ ...x, repo: p.repo ?? "", project: p.name }))).sort((a, b) => b.used - a.used);
  const free = trees.filter((x) => x.state === "free");
  const gone = [...new Set(trees.filter((x) => x.state === "gone").map((x) => x.repo))];
  type Row = (typeof trees)[number];
  const release = async (list: Row[]) => {
    const size = gb(list.reduce((a, x) => a + x.bytes, 0));
    const names = list.map((x) => `• ${x.path}  ⎇ ${x.branch ?? t("wt.newBranch")}`).join("\n");
    if (!(await ask(t("wt.releaseAsk", { n: list.length, size, names })))) return;
    list.forEach((x) => send({ t: "worktree_release", repo: x.repo, path: x.path }));
    again();
  };
  const cleanBuild = async (x: Row) => {
    if (!(await ask(t("wt.cleanAsk", { size: gb(x.build), path: x.path })))) return;
    send({ t: "worktree_clean_build", repo: x.repo, path: x.path });
    again();
  };
  const builds = trees.filter((x) => x.build > 0 && x.state !== "use" && x.state !== "gone");
  const cleanAll = async () => {
    if (!(await ask(t("wt.cleanAllAsk", { n: builds.length, size: gb(builds.reduce((a, x) => a + x.build, 0)) })))) return;
    builds.forEach((x) => send({ t: "worktree_clean_build", repo: x.repo, path: x.path }));
    again();
  };
  const why = (x: GitTree) => {
    if (x.state === "dirty") {
      try {
        const w = JSON.parse(x.why) as { changed: number; untracked: number };
        return t("wt.dirtyWhy", { changed: w.changed, untracked: w.untracked });
      } catch {
        return "";
      }
    }
    return x.why;
  };
  return (
    <>
      <h4 className="dproj-trees-h">
        {t("proj.trees")}
        {trees.length > 0 && <span className="dim">{t("wt.summary", { n: trees.length, size: gb(trees.reduce((a, x) => a + x.bytes, 0)), free: free.length, freeSize: gb(free.reduce((a, x) => a + x.bytes, 0)) })}</span>}
        {gone.length > 0 && (
          <button className="dproj-btn" onClick={() => (gone.forEach((repo) => send({ t: "worktree_prune", repo })), again())}>
            {t("wt.prune")}
          </button>
        )}
        <button className="dproj-btn" disabled={!builds.length} title={t("wt.cleanHint")} onClick={cleanAll}>
          {t("wt.cleanAll", { size: gb(builds.reduce((a, x) => a + x.build, 0)) })}
        </button>
        <button className="dproj-btn pri" disabled={!free.length} onClick={() => release(free)}>
          {t("wt.releaseAll")}
        </button>
      </h4>
      {trees.length === 0 ? (
        <div className="dim">{t("wt.none")}</div>
      ) : (
        <table className="dash-table dproj-trees">
          <thead>
            <tr>
              <th>{t("wt.folder")}</th>
              {repos.length > 1 && <th>{t("proj.project")}</th>}
              <th className="n">{t("wt.idle")}</th>
              <th className="n">{t("wt.size")}</th>
              <th className="n">{t("wt.build")}</th>
              <th>{t("wt.merged")}</th>
              <th>{t("wt.state")}</th>
              <th />
            </tr>
          </thead>
          <tbody>
            {trees.map((x) => (
              <tr key={x.path}>
                <td className="dash-name" title={x.path}>
                  <code>{x.path}</code>
                  <div className="dim">⎇ {x.branch ?? t("wt.detached", { head: x.head })}</div>
                </td>
                {repos.length > 1 && <td className="dim">{x.project}</td>}
                <td className="n">
                  {x.used ? new Date(x.used).toLocaleString([], { month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit" }) : "—"}
                  {x.used > 0 && <div className="dim">{ago(x.used)}</div>}
                </td>
                <td className="n">{gb(x.bytes)}</td>
                <td className="n">
                  {x.build > 0 ? gb(x.build) : "—"}
                  {x.build > 0 && x.state !== "use" && x.state !== "gone" && (
                    <div>
                      <button className="dproj-btn" title={t("wt.cleanHint")} onClick={() => cleanBuild(x)}>
                        {t("wt.clean")}
                      </button>
                    </div>
                  )}
                </td>
                <td className="dim">{x.merged === null ? "—" : x.merged ? t("wt.yes") : t("wt.no")}</td>
                <td>
                  <span className={`dtool-pill wt-${x.state}`}>{t(`wt.s.${x.state}`)}</span>
                  {why(x) && <div className="dim dtool-small">{why(x)}</div>}
                </td>
                <td className="n">
                  {x.state === "free" && (
                    <button className="dproj-btn" onClick={() => release([x])}>
                      {t("wt.release")}
                    </button>
                  )}{" "}
                  {x.state !== "gone" && (
                    <button className="dproj-btn" title={x.state === "lock" ? t("wt.unlockHint") : t("wt.lockHint")} onClick={() => (send({ t: "worktree_lock", repo: x.repo, path: x.path, on: x.state !== "lock" }), again())}>
                      {x.state === "lock" ? t("wt.unlock") : <Icon name="lock" size={13} />}
                    </button>
                  )}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </>
  );
}
