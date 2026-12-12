import { useEffect, useState } from "react";
import { dirList, send, type DirEntry } from "./client";
import { t } from "./i18n";
import { Icon } from "./icons";
import { BUILT_DIRS, fileLook, folderLook } from "./fileIcons";

/** An icon from fileicons/, drawn in its colour (else the text's) through a mask. The url is quoted:
 *  a built app has the small icons inline as data: urls, with spaces and quotes in them. */
function Glyph({ look }: { look: { url: string; color?: string } }) {
  return <span className="ftree-img" style={{ WebkitMaskImage: `url("${look.url}")`, maskImage: `url("${look.url}")`, background: look.color ?? "currentColor" }} />;
}

/** A project's files as a tree, folders opening in place (read as they open). A file opens in the
 * chat's sub-window; ◫ opens it beside the chat instead. What each kind of file does
 * on a click comes later, one extension at a time. */
export function FileTree({ panel, root, done }: { panel: string; root: string; done: () => void }) {
  return (
    <div className="ftree">
      <div className="ftree-root" title={root}>
        <Glyph look={folderLook(true)} /> {root.slice(root.lastIndexOf("/") + 1) || root}
      </div>
      <Folder panel={panel} root={root} path={root} depth={0} done={done} />
    </div>
  );
}

function Folder({ panel, root, path, depth, done }: { panel: string; root: string; path: string; depth: number; done: () => void }) {
  const [entries, setEntries] = useState<DirEntry[] | null>(null);
  const [error, setError] = useState("");
  useEffect(() => {
    let live = true;
    dirList(path, { files: true }).then((r) => {
      if (!live) return;
      if (r === "old") setError(t("files.old"));
      else if ("error" in r) setError(r.error);
      else setEntries(r.entries);
    });
    return () => {
      live = false;
    };
  }, [path]);
  if (error) return <div className="ftree-note" style={{ paddingLeft: 8 + depth * 14 }}>{error}</div>;
  if (!entries) return <div className="ftree-note" style={{ paddingLeft: 8 + depth * 14 }}>{t("common.loading")}</div>;
  if (!entries.length) return <div className="ftree-note" style={{ paddingLeft: 8 + depth * 14 }}>{t("files.empty")}</div>;
  return (
    <>
      {entries.map((e) => (e.is_dir ? <Dir key={e.path} e={e} panel={panel} root={root} depth={depth} done={done} /> : <FileRow key={e.path} e={e} panel={panel} root={root} depth={depth} done={done} />))}
    </>
  );
}

function Dir({ e, panel, root, depth, done }: { e: DirEntry; panel: string; root: string; depth: number; done: () => void }) {
  const [open, setOpen] = useState(false);
  return (
    <>
      <div className={`ftree-row${BUILT_DIRS.has(e.name) ? " built" : ""}`} style={{ paddingLeft: 8 + depth * 14 }} onClick={() => setOpen(!open)} role="button" aria-expanded={open}>
        <span className={`sess-fold tree-fold${open ? "" : " closed"}`}>
          <Icon name="expand" size={11} />
        </span>
        <Glyph look={folderLook(open)} />
        <span className="ftree-name">{e.name}</span>
      </div>
      {open && <Folder panel={panel} root={root} path={e.path} depth={depth + 1} done={done} />}
    </>
  );
}

function FileRow({ e, panel, root, depth, done }: { e: DirEntry; panel: string; root: string; depth: number; done: () => void }) {
  const rel = e.path.startsWith(root + "/") ? e.path.slice(root.length + 1) : e.path;
  return (
    <div className="ftree-row" style={{ paddingLeft: 8 + depth * 14 + 15 }} onClick={() => (done(), send({ t: "file_open_window", panel, path: rel }))} title={rel}>
      <Glyph look={fileLook(e.name)} />
      <span className="ftree-name">{e.name}</span>
      <button className="ftree-win" title={t("files.beside")} onClick={(ev) => (ev.stopPropagation(), done(), send({ t: "file_open", panel, path: rel }))}>
        <Icon name="splitRight" size={12} />
      </button>
    </div>
  );
}
