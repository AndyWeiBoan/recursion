// A folder (or files) picker for another computer's window: the system's own dialog shows this
// computer's disk, so this one asks the daemon on the other computer what is in each folder
// (`dir_list`). A daemon too old to say gets a typed path instead.
import { useEffect, useRef, useState } from "react";
import { createRoot } from "react-dom/client";
import { dirList, daemonHostName, type DirListing } from "./client";
import { t } from "./i18n";
import { Icon } from "./icons";

const lastKey = (host: string) => `recursion.folderBrowser.last.${host}`;
const recall = (host: string) => {
  try {
    return localStorage.getItem(lastKey(host)) ?? "";
  } catch {
    return "";
  }
};
const remember = (host: string, path: string) => {
  try {
    localStorage.setItem(lastKey(host), path);
  } catch {
    /* private window: start from home next time */
  }
};

/** Pick a folder (or, with `files`, files) on the computer this window shows. Resolves to the
 *  chosen paths, or null when cancelled. */
export function browseFolder(opts: { title: string; files?: boolean }): Promise<string[] | null> {
  const host = daemonHostName() ?? "";
  const el = document.createElement("div");
  document.body.appendChild(el);
  const root = createRoot(el);
  return new Promise((resolve) => {
    const done = (r: string[] | null) => {
      root.unmount();
      el.remove();
      resolve(r);
    };
    root.render(<FolderBrowser host={host} title={opts.title} files={!!opts.files} onDone={done} />);
  });
}

function FolderBrowser({ host, title, files, onDone }: { host: string; title: string; files: boolean; onDone: (r: string[] | null) => void }) {
  const [listing, setListing] = useState<DirListing | null>(null);
  const [path, setPath] = useState("");
  const [error, setError] = useState("");
  const [old, setOld] = useState(false);
  const [busy, setBusy] = useState(false);
  const [hidden, setHidden] = useState(false);
  const [picked, setPicked] = useState<string[]>([]);
  const listRef = useRef<HTMLDivElement>(null);
  const pathRef = useRef<HTMLInputElement>(null);
  // A long path: its end (the folder you are in) is the part to see.
  useEffect(() => {
    const el = pathRef.current;
    if (el && document.activeElement !== el) el.scrollLeft = el.scrollWidth;
  }, [listing]);

  const go = async (p: string, showHidden = hidden) => {
    setBusy(true);
    const r = await dirList(p, { hidden: showHidden, files });
    setBusy(false);
    if (r === "old") return setOld(true);
    if ("error" in r) return setError(r.error);
    setError("");
    setListing(r);
    setPath(r.path);
    setPicked([]);
    listRef.current?.scrollTo(0, 0);
  };

  useEffect(() => {
    void go(recall(host)).then(() => undefined);
    // A remembered folder that is gone: start from home instead.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  useEffect(() => {
    if (error && !listing) void go("");
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [error]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !e.isComposing) (e.stopPropagation(), onDone(null));
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [onDone]);

  const choose = (paths: string[]) => {
    if (!paths.length) return;
    if (listing) remember(host, listing.path);
    onDone(paths);
  };
  const where = host || t("fb.thisComputer");

  return (
    <div className="modal-scrim lib-confirm-scrim" onMouseDown={(e) => e.target === e.currentTarget && onDone(null)}>
      <div className="modal lib-confirm-box fb-box" role="dialog" aria-modal="true" aria-label={title}>
        <div className="poll-form lib-confirm fb">
          <h3>
            {title} <span className="fb-host">{t("fb.on", { host: where })}</span>
          </h3>
          {old ? (
            <>
              <span className="field-hint warn">{t("fb.old", { host: where })}</span>
              <form className="lib-folder-pick" onSubmit={(e) => (e.preventDefault(), choose([path.trim()].filter(Boolean)))}>
                <input value={path} onChange={(e) => setPath(e.target.value)} placeholder={t("folder.prompt")} spellCheck={false} autoFocus />
                <button type="submit" disabled={!path.trim()}>
                  {t("fb.choose")}
                </button>
              </form>
            </>
          ) : (
            <>
              <form className="fb-bar" onSubmit={(e) => (e.preventDefault(), void go(path))}>
                <button type="button" className="icon-btn" onClick={() => void go("~")} title={t("fb.home")} aria-label={t("fb.home")}>
                  <Icon name="home" size={14} />
                </button>
                <button type="button" className="icon-btn" disabled={!listing?.parent} onClick={() => listing?.parent && void go(listing.parent)} title={t("fb.up")} aria-label={t("fb.up")}>
                  <Icon name="up" size={14} />
                </button>
                <input ref={pathRef} value={path} onChange={(e) => setPath(e.target.value)} spellCheck={false} aria-label={t("fb.path")} />
              </form>
              {error && <span className="field-hint warn">{error}</span>}
              <div className="fb-list" ref={listRef} aria-busy={busy}>
                {listing && !listing.entries.length && <p className="dim fb-empty">{t(files ? "fb.emptyFiles" : "fb.empty")}</p>}
                {listing?.entries.map((e) => (
                  <button
                    type="button"
                    key={e.path}
                    className={`fb-row${picked.includes(e.path) ? " on" : ""}`}
                    title={e.path}
                    onClick={() => (e.is_dir ? void go(e.path) : setPicked((p) => (p.includes(e.path) ? p.filter((x) => x !== e.path) : [...p, e.path])))}
                  >
                    <Icon name={e.is_dir ? "folder" : "file"} size={14} />
                    <span className="fb-name">{e.name}</span>
                    {e.is_git && <span className="tk-tag">git</span>}
                  </button>
                ))}
              </div>
              <label className="dim fb-hidden">
                <input type="checkbox" checked={hidden} onChange={(e) => (setHidden(e.target.checked), void go(listing?.path ?? path, e.target.checked))} /> {t("fb.hidden")}
              </label>
              <div className="mcp-form-foot">
                <button type="button" onClick={() => onDone(null)}>
                  {t("common.cancel")}
                </button>
                {files ? (
                  <button type="button" className="primary" disabled={!picked.length} onClick={() => choose(picked)}>
                    {t("fb.chooseFiles", { n: picked.length })}
                  </button>
                ) : (
                  <button type="button" className="primary" disabled={!listing} onClick={() => listing && choose([listing.path])}>
                    {t("fb.choose")}
                  </button>
                )}
              </div>
            </>
          )}
        </div>
      </div>
    </div>
  );
}
