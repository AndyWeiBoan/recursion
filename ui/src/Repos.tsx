// Settings › Extensions › Repos: Git repos taken in, each sorted into what Recursion uses (Skills,
// rules, MCP servers, roles, Knowledge) by the daemon's rules (reposcan.rs). The human ticks per
// file, per kind, per repo or all of them, looks a file over, and applies: what is ticked is
// taken in, what was and isn't any more is let go of.
import { useEffect, useMemo, useState } from "react";
import { t } from "./i18n";
import { send, useLibrary, useLibraryText, useRepoResult, useRepoScan, type RepoPiece } from "./client";
import { ask } from "./ask";

type Kind = RepoPiece["kind"];
const KINDS: Kind[] = ["skill", "instr", "rule", "mcp", "role", "know"];
const COLOR: Record<Kind, string> = { skill: "var(--or)", instr: "var(--warn)", rule: "var(--ok)", mcp: "var(--pk)", role: "var(--dim)", know: "var(--bl)" };
/** How many of a group show before "more". */
const SHOWN = 6;
/** Roles belong to a project: taken in from its roles page (not here, yet). */
const usable = (p: RepoPiece) => p.kind !== "role";

/** Every repo's ticks: by repo, by path (what isn't here is as it was: taken or not). */
type Ticks = Record<string, Record<string, boolean>>;

export function ReposPane() {
  const lib = useLibrary("skill");
  const repos = useMemo(() => Object.entries(lib?.repos ?? {}).sort((a, b) => b[1].at - a[1].at), [lib?.repos]);
  const result = useRepoResult();
  const [url, setUrl] = useState("");
  const [asked, setAsked] = useState<number | null>(null);
  const [open, setOpen] = useState<Record<string, boolean>>({});
  const [ticks, setTicks] = useState<Ticks>({});
  const [index, setIndex] = useState<Record<string, Record<string, boolean>>>({});
  const [scans, setScans] = useState<Record<string, RepoPiece[]>>({});
  // Repos being applied: each is through when its sorting comes back.
  const [applying, setApplying] = useState<string[]>([]);
  const busy = asked !== null && (result?.n ?? 0) <= asked;
  // A repo just added: opened.
  useEffect(() => {
    if (asked !== null && !busy && result?.repo) {
      setOpen((o) => ({ ...o, [result.repo!]: true }));
      setUrl("");
      setAsked(null);
    }
  }, [busy, asked, result?.repo]);

  const on = (repo: string, p: RepoPiece) => ticks[repo]?.[p.path] ?? p.taken;
  const put = (repo: string, ps: RepoPiece[], v: boolean) => setTicks((x) => ({ ...x, [repo]: { ...x[repo], ...Object.fromEntries(ps.filter(usable).map((p) => [p.path, v])) } }));
  // Ticking something the safety check found dangerous: asked once more, naming it.
  const set = async (repo: string, ps: RepoPiece[], v: boolean) => {
    const risky = v ? ps.filter((p) => usable(p) && p.risk === "high" && !on(repo, p)) : [];
    if (risky.length && !(await ask(t("repos.riskAsk", { n: risky.length, names: risky.slice(0, 5).map((p) => `• ${p.name}`).join("\n") })))) return;
    put(repo, ps, v);
  };
  const all = Object.entries(scans).flatMap(([r, ps]) => ps.filter(usable).map((p) => [r, p] as const));
  const ticked = all.filter(([r, p]) => on(r, p)).length;
  const changes = all.filter(([r, p]) => on(r, p) !== p.taken);
  // Instructions are taken in as rules.
  const willHave = (k: Kind) => all.filter(([r, p]) => (p.kind === k || (k === "rule" && p.kind === "instr")) && on(r, p)).length;

  const apply = async () => {
    const drops = changes.filter(([, p]) => p.taken).length;
    if (drops && !(await ask(t("repos.dropAsk", { n: drops })))) return;
    for (const [repo, ps] of Object.entries(scans)) {
      const picks = ps.filter(usable).filter((p) => on(repo, p) !== p.taken).map((p) => ({ path: p.path, on: on(repo, p) }));
      const groups = [...new Set(ps.filter((p) => p.group && on(repo, p)).map((p) => p.group!))].filter((g) => index[repo]?.[g] ?? true);
      if (picks.length || groups.length) {
        send({ t: "library_repo_apply", repo, picks, index: groups });
        setApplying((a) => [...a, repo]);
      }
    }
  };

  return (
    <div className="repos">
      <p className="dim repos-intro">{t("repos.intro")}</p>
      <form className="repos-add" onSubmit={(e) => (e.preventDefault(), url.trim() && !busy && (setAsked(result?.n ?? 0), send({ t: "library_repo_add", url: url.trim() })))}>
        <input value={url} onChange={(e) => setUrl(e.target.value)} placeholder="https://github.com/owner/repo" spellCheck={false} disabled={busy} />
        <button className="primary" disabled={!url.trim() || busy}>
          {t(busy ? "repo.downloading" : "repos.add")}
        </button>
      </form>
      {asked === null && result?.error && result.did === "add" && <span className="field-hint warn">{result.error}</span>}
      {repos.length === 0 ? (
        <p className="dim">{t("repos.none")}</p>
      ) : (
        <>
          <div className="repos-head">
            <label>
              <input
                type="checkbox"
                checked={all.length > 0 && ticked === all.length}
                ref={(e) => e && (e.indeterminate = ticked > 0 && ticked < all.length)}
                onChange={(e) => {
                  const v = e.target.checked;
                  // Asked once for all repos' dangerous ones, not once a repo.
                  const risky = v ? Object.entries(scans).flatMap(([r, ps]) => ps.filter((p) => usable(p) && p.risk === "high" && !on(r, p))) : [];
                  void (async () => {
                    if (risky.length && !(await ask(t("repos.riskAsk", { n: risky.length, names: risky.slice(0, 5).map((p) => `• ${p.name}`).join("\n") })))) return;
                    Object.entries(scans).forEach(([r, ps]) => put(r, ps, v));
                  })();
                }}
              />{" "}
              {t("repos.all")}
            </label>
            <span className="sp" />
            <span className="dim">{t("repos.ticked", { n: ticked, of: all.length })}</span>
            <button className="repos-ghost" onClick={() => setOpen(Object.fromEntries(repos.map(([k]) => [k, !repos.every(([r]) => open[r])])))}>
              {repos.every(([r]) => open[r]) ? t("repos.collapseAll") : t("repos.expandAll")}
            </button>
          </div>
          <div className="repos-list">
            {repos.map(([key, r]) => (
              <Repo
                key={key}
                repo={key}
                sub={`${r.sha.slice(0, 7)} · ${new Date(r.at).toLocaleDateString()}${r.branch ? ` · ⎇ ${r.branch}` : ""}`}
                open={!!open[key]}
                toggle={() => setOpen((o) => ({ ...o, [key]: !o[key] }))}
                on={(p) => on(key, p)}
                set={(ps, v) => set(key, ps, v)}
                index={index[key] ?? {}}
                setIndex={(g, v) => setIndex((x) => ({ ...x, [key]: { ...x[key], [g]: v } }))}
                scanned={(ps) => {
                  setScans((x) => (x[key] === ps ? x : { ...x, [key]: ps }));
                  // Applied: its ticks are what it has now.
                  if (applying.includes(key)) {
                    setApplying((a) => a.filter((r) => r !== key));
                    setTicks((x) => ({ ...x, [key]: {} }));
                  }
                }}
              />
            ))}
          </div>
          <div className="repos-foot">
            <span>
              {t("repos.after")}{" "}
              {(["skill", "rule", "mcp", "know"] as Kind[]).map((k) => (
                <b key={k} style={{ color: COLOR[k] }}>
                  {t(`repos.k.${k}`)} {willHave(k)}
                </b>
              ))}
            </span>
            <span className="sp" />
            <button disabled={!changes.length || applying.length > 0} onClick={() => setTicks({})}>
              {t("repos.undo")}
            </button>
            <button className="primary" disabled={!changes.length || applying.length > 0} onClick={apply}>
              {applying.length ? t("repos.applying") : changes.length ? t("repos.apply", { n: changes.length }) : t("repos.applied0")}
            </button>
          </div>
          <Rules />
        </>
      )}
    </div>
  );
}

function Repo({ repo, sub, open, toggle, on, set, index, setIndex, scanned }: {
  repo: string;
  sub: string;
  open: boolean;
  toggle: () => void;
  on: (p: RepoPiece) => boolean;
  set: (ps: RepoPiece[], v: boolean) => void;
  index: Record<string, boolean>;
  setIndex: (g: string, v: boolean) => void;
  scanned: (ps: RepoPiece[]) => void;
}) {
  const [again, setAgain] = useState(0);
  const scan = useRepoScan(repo, again);
  const pieces = scan?.pieces;
  useEffect(() => {
    if (pieces) scanned(pieces);
  }, [pieces]); // eslint-disable-line react-hooks/exhaustive-deps
  const [cur, setCur] = useState<string | null>(null);
  const [more, setMore] = useState<Record<string, boolean>>({});
  const ps = (pieces ?? []).filter(usable);
  const n = ps.filter(on).length;
  const counts = KINDS.map((k) => [k, (pieces ?? []).filter((p) => p.kind === k).length] as const).filter(([, c]) => c > 0);
  const risks = (["high", "mid"] as const).map((l) => [l, (pieces ?? []).filter((p) => p.risk === l).length] as const).filter(([, c]) => c > 0);
  const remove = async () => {
    if (await ask(t("repos.removeAsk", { repo }))) send({ t: "library_repo_remove", repo });
  };
  const curPiece = pieces?.find((p) => p.path === cur) ?? pieces?.find(usable);
  return (
    <div className={`repos-repo${open ? " open" : ""}`}>
      <div className="repos-row" onClick={toggle}>
        <input
          type="checkbox"
          checked={ps.length > 0 && n === ps.length}
          ref={(e) => e && (e.indeterminate = n > 0 && n < ps.length)}
          onClick={(e) => e.stopPropagation()}
          onChange={(e) => set(ps, e.target.checked)}
          disabled={!ps.length}
        />
        <span className="repos-tw">▶</span>
        <div>
          <div className="repos-name">{repo}</div>
          <div className="dim repos-sub">{sub}</div>
        </div>
        <div className="repos-counts">
          {pieces === undefined ? (
            <span className="dim">{t("repos.scanning")}</span>
          ) : counts.length === 0 ? (
            <span className="dim">{t("repos.nothing")}</span>
          ) : (
            counts.map(([k, c]) => (
              <i key={k} style={{ color: COLOR[k] }}>
                {t(`repos.k.${k}`)} {c}
              </i>
            ))
          )}
          <div className="dim repos-sub">
            {risks.map(([l, c]) => (
              <span key={l} className={`repos-risk ${l}`}>
                {t(`repos.risk.${l}`)} {c}
              </span>
            ))}
            {t("repos.ticked", { n, of: ps.length })}
          </div>
        </div>
      </div>
      {open && pieces && (
        <div className="repos-inner">
          <div>
            {pieces.length === 0 && <p className="dim">{t("repos.nothingHint")}</p>}
            {KINDS.map((k) => {
              const of = pieces.filter((p) => p.kind === k);
              if (!of.length) return null;
              // Knowledge in collections, each its own block; the rest together.
              const blocks = k === "know" ? Object.entries(of.reduce<Record<string, RepoPiece[]>>((a, p) => ((a[p.group ?? ""] ??= []).push(p), a), {})) : [["", of] as [string, RepoPiece[]]];
              return blocks.map(([g, list]) => {
                const id = `${k}/${g}`;
                const shown = more[id] ? list : list.slice(0, SHOWN);
                const c = list.filter(usable);
                const cn = c.filter(on).length;
                return (
                  <div key={id} className="repos-cat">
                    <div className="repos-cath">
                      <span className="repos-dot" style={{ background: COLOR[k] }} />
                      <input type="checkbox" disabled={!c.length} checked={c.length > 0 && cn === c.length} ref={(e) => e && (e.indeterminate = cn > 0 && cn < c.length)} onChange={(e) => set(c, e.target.checked)} />
                      {t(`repos.k.${k}`)}
                      {g && <span className="dim"> · {t("repos.collection", { name: g, n: list.length })}</span>}
                      <span className="repos-why dim">{k === "role" ? t("repos.roleLater") : k === "instr" ? t("repos.instrHint") : !list[0].sure ? t("repos.guess") : ""}</span>
                    </div>
                    {shown.map((p) => (
                      <div key={p.path} className={`repos-it${curPiece?.path === p.path ? " cur" : ""}`} onClick={() => setCur(p.path)} title={t(`repos.why.${p.why}`)}>
                        <input type="checkbox" checked={on(p)} disabled={!usable(p)} onClick={(e) => e.stopPropagation()} onChange={(e) => set([p], e.target.checked)} />
                        <span>
                          {p.name}
                          <span className="dim repos-path">{p.path}</span>
                          {p.taken && <span className="repos-in">{t("repos.in")}</span>}
                          {p.risk && p.risk !== "low" && <span className={`repos-risk ${p.risk}`}>{t(`repos.risk.${p.risk}`)}</span>}
                          {p.deps && p.deps.length > 0 && <span className="repos-deps" title={p.deps.join(", ")}>{t("repos.deps")}</span>}
                        </span>
                      </div>
                    ))}
                    {list.length > shown.length && (
                      <div className="repos-more dim" onClick={() => setMore((m) => ({ ...m, [id]: true }))}>
                        {t("repos.more", { n: list.length - shown.length })}
                      </div>
                    )}
                    {g && (
                      <label className="repos-index dim">
                        <input type="checkbox" checked={index[g] ?? true} onChange={(e) => setIndex(g, e.target.checked)} /> {t("repos.index", { n: list.length })}
                      </label>
                    )}
                  </div>
                );
              });
            })}
            <div className="repos-actions">
              <button className="repos-ghost" onClick={() => setAgain((n) => n + 1)} title={t("repos.rescanHint")}>
                ↻ {t("repos.rescan")}
              </button>
              <button className="repos-ghost danger" onClick={remove}>
                {t("repos.remove")}
              </button>
            </div>
          </div>
          {curPiece && scan && <Preview root={scan.root} p={curPiece} />}
        </div>
      )}
    </div>
  );
}

function Preview({ root, p }: { root: string; p: RepoPiece }) {
  const file = `${root}/${p.path.split("#")[0]}`;
  const md = /\.(md|mdc)$/i.test(file);
  const text = useLibraryText(p.kind === "skill" && !md ? "skill" : "rule", null, p.kind === "skill" && !md ? file : md ? file : null);
  return (
    <div className="repos-pv">
      <div>
        <b>{p.name}</b>
        <div className="dim repos-path">{p.path}</div>
      </div>
      <div className="dim">
        <span style={{ color: COLOR[p.kind] }}>{t(`repos.k.${p.kind}`)}</span> · {t(`repos.why.${p.why}`)}
        {!p.sure && ` · ${t("repos.guess")}`}
      </div>
      {p.description && <div>{p.description}</div>}
      {p.findings && p.findings.length > 0 ? (
        <div className="repos-findings">
          <b>{t("repos.audit")}</b>
          {p.findings.map((f, i) => (
            <div key={i} className={`repos-finding ${f.level}`}>
              <span className={`repos-risk ${f.level}`}>{t(`repos.risk.${f.level}`)}</span> {t(`audit.${f.rule}`)}
              <div className="dim repos-path">
                {f.file}
                {f.line > 0 && `:${f.line}`}
              </div>
              {f.text && <code>{f.text}</code>}
            </div>
          ))}
        </div>
      ) : (
        <div className="dim">✓ {t("repos.auditClean")}</div>
      )}
      {p.deps && p.deps.length > 0 && <div className="dim">{t("repos.depsHint", { files: p.deps.join("、") })}</div>}
      {(md || p.kind === "skill") && <pre>{text ?? "…"}</pre>}
    </div>
  );
}

function Rules() {
  const [open, setOpen] = useState(false);
  return (
    <div className="repos-rules">
      <button className="repos-ghost" onClick={() => setOpen(!open)}>
        {open ? "▾" : "▸"} {t("repos.rulesTitle")}
      </button>
      {open && (
        <ul className="dim">
          {(["skill", "command", "subagent", "instrFile", "ruleFile", "cursorRule", "mcpJson", "collection", "frontmatter", "docsFolder", "skipped"] as const).map((w) => (
            <li key={w}>{t(`repos.rule.${w}`)}</li>
          ))}
        </ul>
      )}
    </div>
  );
}
