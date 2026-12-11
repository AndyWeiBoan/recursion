// Settings › Resources › Skills and rules: Recursion's own copies (the library), and what
// was found on this computer to copy in. An import is a copy, said so before it is made: the two
// part ways after it, and an original that changed since shows so, to be imported again.
import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { overlay } from "./browsers";
import { remoteHostOf, send, toast, useFolderResult, useLibrary, useLibraryParts, useLibraryText, useRepoResult, useWroteResult, type LibraryFound, type LibraryItem, type LibraryKind, type SkillRepo } from "./client";
import { FloatMenu } from "./SessionTree";
import { t } from "./i18n";
import { Icon } from "./icons";
import { PickList } from "./PickList";
import { useCardPlace } from "./TodoCard";
import { renderMarkdown } from "./WorkspaceView";

const home = (p: string) => p.replace(/^\/(Users|home)\/[^/]+/, "~");
const VENDOR: Record<LibraryFound["vendor"], string> = { claude: "Claude", codex: "Codex", cursor: "Cursor", git: "Git", folder: "" };
const short = (sha?: string) => (sha ?? "").slice(0, 7);
const ASK = "recursion.importNoAsk";

/** One Skill's or rule's text, rendered, in a card moved and resized like a todo's. */
export function LibraryCard({ kind, name, path, onClose }: { kind: LibraryKind; name: string | null; path: string | null; onClose: () => void }) {
  const text = useLibraryText(kind, name, path);
  const { place, drag, resize } = useCardPlace("recursion.libraryCard");
  useEffect(() => overlay(), []);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !e.isComposing) (e.stopPropagation(), onClose());
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [onClose]);
  return createPortal(
    <div className="todo-card" style={{ left: place.x, top: place.y, width: place.w, height: place.h }} role="dialog" aria-label={name ?? path ?? ""}>
      <header className="tc-head" onPointerDown={drag}>
        <span className="tc-title guide-title">{name ?? home(path ?? "")}</span>
        <button type="button" className="tc-x" onClick={onClose} aria-label={t("common.close")} title={t("common.close") + "（Esc）"}>
          <Icon name="close" />
        </button>
      </header>
      <div className="tc-body md" dangerouslySetInnerHTML={{ __html: text === undefined ? "" : renderMarkdown(text, {}) }} />
      <div className="tc-grip" onPointerDown={resize} aria-hidden />
    </div>,
    document.body,
  );
}

/** The library of one kind, and what can be copied into it. */
export function LibraryPane({ kind }: { kind: LibraryKind }) {
  const [again, setAgain] = useState(0);
  const lib = useLibrary(kind, again);
  const [picked, setPicked] = useState<string[]>([]);
  const [asking, setAsking] = useState<string[] | null>(null);
  const [preview, setPreview] = useState<{ name: string | null; path: string | null } | null>(null);
  const [confirm, setConfirm] = useState<string | null>(null);
  const [updating, setUpdating] = useState<LibraryItem[] | null>(null);
  const [adding, setAdding] = useState(false);
  const [menu, setMenu] = useState(false);
  const addBtn = useRef<HTMLButtonElement>(null);
  const [fromFolder, setFromFolder] = useState(false);
  // Writing one of Recursion's own: a new one (""), or editing that one.
  const [writing, setWriting] = useState<string | null>(null);
  const noun = kind === "skill" ? "Skills" : t("lib.rules");
  const items = lib?.items ?? [];
  const found = lib?.found ?? [];
  const repos = lib?.repos ?? {};
  const hasRepos = kind === "skill" && Object.keys(repos).length > 0;
  // Imported from a repo whose download moved on: updated (copied again), each or all at once.
  const newer = items.filter((i) => i.repo && i.changed);
  const pickedNewer = newer.filter((i) => picked.includes(i.from));
  const pickedImport = picked.filter((p) => !pickedNewer.some((i) => i.from === p));
  const importNow = (paths: string[]) => {
    send({ t: "library_import", kind, paths });
    setPicked((p) => p.filter((x) => !paths.includes(x)));
  };
  const ask = (paths: string[]) => {
    let skip = false;
    try {
      skip = localStorage.getItem(ASK) === "1";
    } catch {}
    if (skip) importNow(paths);
    else setAsking(paths);
  };
  return (
    <div className="acct lib">
      <section className="acct-group">
        <h3>{t("lib.mine", { noun })}</h3>
        <div className="lib-box">
          {!lib ? (
            <p className="dim lib-none">{t("common.loading")}</p>
          ) : !items.length ? (
            <p className="dim lib-none">{t("lib.none", { noun })}</p>
          ) : (
            items.map((i) => (
              <div key={i.name} className="lib-row">
                <span className="lib-main">
                  <b>{i.name}</b>
                  <span className="dim">{i.description || "—"}</span>
                </span>
                <span className="lib-meta">
                  {i.changed && <span className="acct-tag changed">{t(i.repo ? "lib.newer" : "mcp.changed")}</span>}
                  {i.missing && <span className="acct-tag">{t("lib.missing")}</span>}
                  {i.paths && i.paths.length > 0 && <span className="acct-tag" title={i.paths.join(", ")}>{t("lib.scoped")}</span>}
                  {i.repo && <span className="acct-tag">Git</span>}
                  {i.own ? (
                    <span className="acct-tag" title={i.from ? t("lib.ownFrom", { path: home(i.from) }) : undefined}>
                      {t("lib.own")}
                    </span>
                  ) : (
                    <span className="dim" title={i.repo ? `${repos[i.repo]?.url ?? i.repo} @ ${short(i.sha)}` : i.from}>
                      {i.repo ?? home(i.from)}
                    </span>
                  )}
                  <button onClick={() => setPreview({ name: i.name, path: null })}>{t("lib.preview")}</button>
                  {i.own && <button onClick={() => setWriting(i.name)}>{t("lib.edit")}</button>}
                  {i.changed && (i.repo ? <button className="primary" onClick={() => setUpdating([i])}>{t("lib.update")}</button> : <button onClick={() => ask([i.from])}>{t("lib.reimport")}</button>)}
                  {confirm === i.name ? (
                    <button className="danger" onClick={() => (setConfirm(null), send({ t: "library_remove", kind, name: i.name }))} onMouseLeave={() => setConfirm(null)}>
                      {t("common.confirmDelete")}
                    </button>
                  ) : (
                    <button onClick={() => setConfirm(i.name)}>{t("lib.remove")}</button>
                  )}
                </span>
              </div>
            ))
          )}
        </div>
      </section>
      <section className="acct-group">
        <h3>
          {t(hasRepos ? "lib.foundAll" : "lib.found")}
          <span className="lib-head-btns">
            {hasRepos && <RepoCheck newer={newer} onUpdate={() => setUpdating(newer)} />}
            <button ref={addBtn} className="lib-rescan" onClick={() => setMenu((m) => !m)} aria-expanded={menu}>
              {t("lib.add")}
            </button>
            {menu && (
              <FloatMenu anchor={addBtn.current} onClose={() => setMenu(false)} className="lib-add-menu">
                <button onClick={() => (setMenu(false), setFromFolder(true))}>
                  {t("lib.fromFolder")}
                  <span>{t("lib.fromFolderHint", { noun })}</span>
                </button>
                {kind === "skill" && (
                  <button onClick={() => (setMenu(false), setAdding(true))}>
                    {t("lib.fromGit")}
                    <span>{t("lib.fromGitHint")}</span>
                  </button>
                )}
                <button onClick={() => (setMenu(false), setWriting(""))}>
                  {t("lib.write")}
                  <span>{t(kind === "skill" ? "lib.writeHintSkill" : "lib.writeHintRule")}</span>
                </button>
              </FloatMenu>
            )}
            <button className="lib-rescan" onClick={() => setAgain((n) => n + 1)}>
              {t("lib.rescan")}
            </button>
          </span>
        </h3>
        <PickList
          items={found.map((f) => ({
            id: f.path,
            label: f.name,
            meta: (
              <>
                {f.state !== "new" && <span className={`acct-tag ${f.state === "same" ? "" : "changed"}`}>{t(f.state === "same" ? "mcp.imported" : "mcp.changed")}</span>}
                <span className="acct-tag">{VENDOR[f.vendor]}</span>
                {f.repo ? <span title={repos[f.repo]?.url}>{f.repo}</span> : <span title={f.path}>{home(f.path).replace(/\/[^/]+$/, "")}</span>}
              </>
            ),
          }))}
          picked={picked}
          onChange={setPicked}
          onOpen={(path) => setPreview({ name: null, path })}
          search={t("lib.search", { noun })}
          empty={t("lib.foundNone", { noun })}
          action={
            <>
              {pickedNewer.length > 0 && (
                <button type="button" className="picks-action primary-ish" onClick={() => setUpdating(pickedNewer)}>
                  {t("lib.updateN", { n: pickedNewer.length })}
                </button>
              )}
              <button type="button" className="picks-action primary-ish" disabled={!pickedImport.length} onClick={() => ask(pickedImport)}>
                {t("lib.import", { n: pickedImport.length })}
              </button>
            </>
          }
        />
        <p className="acct-hint">{t(kind === "skill" ? "lib.skillHint" : "lib.ruleHint")}</p>
      </section>
      {asking && <ImportConfirm kind={kind} paths={asking} found={found} repos={repos} onCancel={() => setAsking(null)} onOk={() => (importNow(asking), setAsking(null))} />}
      {updating && <UpdateConfirm items={updating} repos={repos} onCancel={() => setUpdating(null)} onOk={() => (importNow(updating.map((i) => i.from)), setUpdating(null))} />}
      {adding && <RepoDialog repos={repos} onClose={() => setAdding(false)} />}
      {fromFolder && <FolderDialog kind={kind} onClose={() => setFromFolder(false)} />}
      {writing !== null && <WriteDialog kind={kind} name={writing || null} taken={items.map((i) => i.name)} onClose={() => setWriting(null)} />}
      {preview && <LibraryCard kind={kind} name={preview.name} path={preview.path} onClose={() => setPreview(null)} />}
    </div>
  );
}

/** A dialog over the settings (which leave Esc to it while it is up, see Modal). */
function Layer({ label, onCancel, children }: { label: string; onCancel: () => void; children: React.ReactNode }) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !e.isComposing) (e.stopPropagation(), onCancel());
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [onCancel]);
  return createPortal(
    <div className="modal-scrim lib-confirm-scrim" onMouseDown={(e) => e.target === e.currentTarget && onCancel()}>
      <div className="modal lib-confirm-box" role="dialog" aria-modal="true" aria-label={label}>
        <div className="poll-form lib-confirm">{children}</div>
      </div>
    </div>,
    document.body,
  );
}

/** Before a copy is made: what is copied, and that it parts ways with the original after (one
 *  from a Git repo: the version downloaded, until the repo is checked and it is updated). */
function ImportConfirm({ kind, paths, found, repos, onCancel, onOk }: { kind: LibraryKind; paths: string[]; found: LibraryFound[]; repos: Record<string, SkillRepo>; onCancel: () => void; onOk: () => void }) {
  const [quiet, setQuiet] = useState(false);
  const noun = kind === "skill" ? "Skills" : t("lib.rules");
  const title = t("lib.importTitle", { n: paths.length, noun });
  const repoOf = (p: string) => found.find((f) => f.path === p)?.repo;
  const git = paths.map(repoOf).filter((r): r is string => !!r);
  return (
    <Layer label={title} onCancel={onCancel}>
      <h3>{title}</h3>
      <div className="lib-paths">
        {paths.map((p) => {
          const r = repoOf(p);
          return <div key={p}>{r ? `${r} › ${found.find((f) => f.path === p)?.name} @ ${short(repos[r]?.sha)}` : home(p)}</div>;
        })}
      </div>
      <ul>
        <li>{t("lib.copy1")}</li>
        <li>{t("lib.copy2")}</li>
        <li>{t("lib.copy3")}</li>
        {git.length > 0 && <li>{t("lib.gitCopy", { sha: [...new Set(git.map((r) => short(repos[r]?.sha)))].join("、") })}</li>}
      </ul>
      <label className="lib-quiet">
        <input type="checkbox" checked={quiet} onChange={(e) => setQuiet(e.target.checked)} /> {t("lib.noAsk")}
      </label>
      <div className="mcp-form-foot">
        <button type="button" onClick={onCancel}>
          {t("common.cancel")}
        </button>
        <button
          type="button"
          className="primary"
          onClick={() => {
            if (quiet)
              try {
                localStorage.setItem(ASK, "1");
              } catch {}
            onOk();
          }}
        >
          {t("lib.copyOk")}
        </button>
      </div>
    </Layer>
  );
}

/** Before Skills from a repo are copied again: each from the version it has to the one downloaded. */
function UpdateConfirm({ items, repos, onCancel, onOk }: { items: LibraryItem[]; repos: Record<string, SkillRepo>; onCancel: () => void; onOk: () => void }) {
  const title = t("lib.updateTitle", { n: items.length });
  return (
    <Layer label={title} onCancel={onCancel}>
      <h3>{title}</h3>
      <div className="lib-paths">
        {items.map((i) => (
          <div key={i.name}>
            {i.name} · {i.repo} {short(i.sha)}
            {short(repos[i.repo ?? ""]?.sha) !== short(i.sha) && ` → ${short(repos[i.repo ?? ""]?.sha)}`}
          </div>
        ))}
      </div>
      <ul>
        <li>{t("lib.update1")}</li>
        <li>{t("lib.update2")}</li>
      </ul>
      <div className="mcp-form-foot">
        <button type="button" onClick={onCancel}>
          {t("common.cancel")}
        </button>
        <button type="button" className="primary" onClick={onOk}>
          {t("lib.update")}
        </button>
      </div>
    </Layer>
  );
}

/** Once there are repos: ask them what's new (downloading what moved on), then update what
 *  was imported from them. */
function RepoCheck({ newer, onUpdate }: { newer: LibraryItem[]; onUpdate: () => void }) {
  const result = useRepoResult();
  const [asked, setAsked] = useState<number | null>(null);
  const checking = asked !== null && (result?.n ?? 0) <= asked;
  const done = asked !== null && !checking;
  useEffect(() => {
    if (done && result?.did === "check" && result.error) toast(result.error);
  }, [done, result]);
  if (newer.length && !checking)
    return (
      <button className="lib-rescan primary-ish" onClick={onUpdate}>
        {t("lib.updateAll", { n: newer.length })}
      </button>
    );
  return (
    <button className="lib-rescan" disabled={checking} onClick={() => (setAsked(result?.n ?? 0), send({ t: "library_repo_check" }))}>
      {t(checking ? "lib.checking" : done ? "lib.gitLatest" : "lib.checkGit")}
    </button>
  );
}

/** The repos Skills come from: each with the version downloaded, to remove; and one more to add. */
function RepoDialog({ repos, onClose }: { repos: Record<string, SkillRepo>; onClose: () => void }) {
  const result = useRepoResult();
  const [url, setUrl] = useState("");
  const [branch, setBranch] = useState("");
  const [asked, setAsked] = useState<number | null>(null);
  const [confirm, setConfirm] = useState<string | null>(null);
  const busy = asked !== null && (result?.n ?? 0) <= asked;
  const answer = asked !== null && !busy && result?.did === "add" ? result : null;
  useEffect(() => {
    if (answer && !answer.error) onClose();
  }, [answer, onClose]);
  const add = () => {
    if (!url.trim() || busy) return;
    setAsked(result?.n ?? 0);
    send({ t: "library_repo_add", url: url.trim(), branch: branch.trim() || undefined });
  };
  const list = Object.entries(repos);
  return (
    <Layer label={t("repo.title")} onCancel={() => !busy && onClose()}>
      <h3>{t("repo.title")}</h3>
      {list.length > 0 && (
        <>
          <span className="repo-sub">{t("repo.added")}</span>
          <div className="repo-list">
            {list.map(([key, r]) => (
              <div key={key} className="repo-row">
                <b title={r.url}>{key}</b>
                {r.branch && <span className="acct-tag">{r.branch}</span>}
                <span className="dim">
                  {short(r.sha)} · {new Date(r.at).toLocaleDateString()}
                </span>
                <span className="sp" />
                {confirm === key ? (
                  <button className="danger" onClick={() => (setConfirm(null), send({ t: "library_repo_remove", repo: key }))} onMouseLeave={() => setConfirm(null)} title={t("repo.removeHint")}>
                    {t("common.confirmDelete")}
                  </button>
                ) : (
                  <button onClick={() => setConfirm(key)} title={t("repo.removeHint")}>
                    {t("repo.remove")}
                  </button>
                )}
              </div>
            ))}
          </div>
          <span className="repo-sub">{t("repo.more")}</span>
        </>
      )}
      <form className="repo-form" onSubmit={(e) => (e.preventDefault(), add())}>
        <label className="field">
          <span>{t("repo.url")}</span>
          <input autoFocus value={url} onChange={(e) => setUrl(e.target.value)} placeholder="https://github.com/owner/repo" spellCheck={false} disabled={busy} />
        </label>
        <label className="field">
          <span>{t("repo.branch")}</span>
          <input value={branch} onChange={(e) => setBranch(e.target.value)} placeholder={t("repo.branchDefault")} spellCheck={false} disabled={busy} />
        </label>
      </form>
      <span className="field-hint">{t("repo.hint")}</span>
      {answer?.error && <span className="field-hint warn">{answer.error}</span>}
      <div className="mcp-form-foot">
        <button type="button" onClick={onClose} disabled={busy}>
          {t(list.length ? "common.close" : "common.cancel")}
        </button>
        <button type="button" className="primary" disabled={!url.trim() || busy} onClick={add}>
          {t(busy ? "repo.downloading" : "repo.download")}
        </button>
      </div>
    </Layer>
  );
}

/** Copy once from a folder the human picks: what it holds, to tick and import as Recursion's own. */
function FolderDialog({ kind, onClose }: { kind: LibraryKind; onClose: () => void }) {
  const result = useFolderResult();
  const [path, setPath] = useState("");
  const [asked, setAsked] = useState<number | null>(null);
  const [ticked, setTicked] = useState<string[]>([]);
  const noun = kind === "skill" ? "Skills" : t("lib.rules");
  const busy = asked !== null && (result?.n ?? 0) <= asked;
  const answer = asked !== null && !busy ? result : null;
  const found = answer?.found ?? null;
  useEffect(() => setTicked(found?.map((f) => f.path) ?? []), [found]);
  const look = (p: string) => {
    if (!p.trim()) return;
    setPath(p);
    setAsked(result?.n ?? 0);
    send({ t: "library_folder", kind, path: p.trim() });
  };
  const choose = async () => {
    // Another computer's window: its folders, not this computer's.
    if (remoteHostOf()) {
      const { browseFolder } = await import("./FolderBrowser");
      const p = (await browseFolder({ title: t("lib.fromFolder") }))?.[0];
      if (p) look(p);
      return;
    }
    const { open } = await import("@tauri-apps/plugin-dialog");
    const p = await open({ directory: true, title: t("lib.fromFolder") });
    if (typeof p === "string") look(p);
  };
  // The choose button: the system's dialog in the app, the remote folder browser in another computer's window.
  const isTauri = "__TAURI_INTERNALS__" in window || !!remoteHostOf();
  const title = t("lib.folderTitle", { noun });
  return (
    <Layer label={title} onCancel={onClose}>
      <h3>{title}</h3>
      <form className="lib-folder-pick" onSubmit={(e) => (e.preventDefault(), look(path))}>
        <input value={path} onChange={(e) => setPath(e.target.value)} placeholder="~/my-skills" spellCheck={false} autoFocus={!isTauri} />
        {isTauri && (
          <button type="button" onClick={() => void choose()}>
            {t("lib.chooseFolder")}
          </button>
        )}
        <button type="submit" disabled={!path.trim() || busy}>
          {t(busy ? "lib.reading" : "lib.read")}
        </button>
      </form>
      {answer?.error && <span className="field-hint warn">{answer.error}</span>}
      {found && !found.length && <span className="field-hint">{t("lib.folderNone", { noun })}</span>}
      {found && found.length > 0 && (
        <div className="lib-folder-list">
          {found.map((f) => (
            <label key={f.path}>
              <input type="checkbox" checked={ticked.includes(f.path)} onChange={(e) => setTicked((x) => (e.target.checked ? [...x, f.path] : x.filter((p) => p !== f.path)))} />
              <b>{f.name}</b>
              <span className="dim" title={f.description}>
                {f.description || "—"}
              </span>
            </label>
          ))}
        </div>
      )}
      <ul>
        <li>{t("lib.folderCopy1")}</li>
        <li>{t("lib.folderCopy2")}</li>
      </ul>
      <div className="mcp-form-foot">
        <button type="button" onClick={onClose}>
          {t("common.cancel")}
        </button>
        <button type="button" className="primary" disabled={!ticked.length} onClick={() => (send({ t: "library_import", kind, paths: ticked, own: true }), onClose())}>
          {t("lib.import", { n: ticked.length })}
        </button>
      </div>
    </Layer>
  );
}

/** Write one of Recursion's own: a new one, or edit `name`. A Skill is its SKILL.md (name and
 *  description up top, the rest below), a rule its .md. */
function WriteDialog({ kind, name, taken, onClose }: { kind: LibraryKind; name: string | null; taken: string[]; onClose: () => void }) {
  const parts = useLibraryParts(kind, name);
  const result = useWroteResult();
  const [nm, setNm] = useState(name ?? "");
  const [desc, setDesc] = useState("");
  const [body, setBody] = useState("");
  const [asked, setAsked] = useState<number | null>(null);
  const loaded = useRef(false);
  useEffect(() => {
    if (parts && !loaded.current) {
      loaded.current = true;
      setDesc(parts.description);
      setBody(parts.body);
    }
  }, [parts]);
  const busy = asked !== null && (result?.n ?? 0) <= asked;
  const answer = asked !== null && !busy ? result : null;
  useEffect(() => {
    if (answer && !answer.error) onClose();
  }, [answer, onClose]);
  const clean = nm.trim();
  const bad = !/^[a-z0-9][a-z0-9-]{0,63}$/.test(clean);
  const clash = !name && taken.includes(clean);
  const save = () => {
    if (bad || clash || busy || !body.trim()) return;
    setAsked(result?.n ?? 0);
    send({ t: "library_write", kind, name: clean, description: desc, body, new: !name });
  };
  const title = name ? t("lib.editTitle", { name }) : t(kind === "skill" ? "lib.writeSkill" : "lib.writeRule");
  return (
    <Layer label={title} onCancel={() => !busy && onClose()}>
      <h3>{title}</h3>
      <div className="lib-write">
        <div className="lib-write-top">
          <label className="field">
            <span>{t("lib.name")}</span>
            <input value={nm} onChange={(e) => setNm(e.target.value.toLowerCase())} disabled={!!name} spellCheck={false} autoFocus={!name} placeholder="commit-style" />
          </label>
          <label className="field">
            <span>{t(kind === "skill" ? "lib.descSkill" : "lib.descRule")}</span>
            <input value={desc} onChange={(e) => setDesc(e.target.value)} autoFocus={!!name} />
          </label>
        </div>
        <label className="field">
          <span>{t("lib.body")}</span>
          <textarea value={body} onChange={(e) => setBody(e.target.value)} rows={10} spellCheck={false} />
        </label>
        <span className={`field-hint${clean && (bad || clash) ? " warn" : ""}`}>
          {clean && bad ? t("lib.badName") : clash ? t("lib.nameTaken", { name: clean }) : t(kind === "skill" ? "lib.writeSkillHint" : "lib.writeRuleHint")}
        </span>
        {answer?.error && <span className="field-hint warn">{answer.error}</span>}
      </div>
      <div className="mcp-form-foot">
        <button type="button" onClick={onClose} disabled={busy}>
          {t("common.cancel")}
        </button>
        <button type="button" className="primary" disabled={bad || clash || busy || !body.trim() || (!!name && !parts)} onClick={save}>
          {t(name ? "scope.save" : "lib.create")}
        </button>
      </div>
    </Layer>
  );
}
