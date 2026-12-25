//! The data folder's copy from before a change, and putting it back.

use std::io;
use std::path::{Path, PathBuf};

/// Where the copies are: a folder of ours alone, as `backup` may be the human's own.
const COPIES: &str = "update-backups";

/// Not copied: large, and no daemon rewrites them (logins and the agents' own sessions, models,
/// pictures, repositories fetched), of the
/// moment, the window's own, or a backup.
const LEFT: [&str; 19] = ["accounts", "models", "images", "sources", "skills", "bin", "run", "backup", COPIES, "cpui.json", "cpui-docs", "daemon.json", "daemon.lock", "daemon.log", "update.json", "update.log", "update.lock", "update.now", "update.later"];

fn left(name: &str) -> bool {
    LEFT.contains(&name) || name.ends_with(".tmp")
}

/// When a copy was made, by its name: none for what isn't one of ours.
fn made(name: &str) -> Option<u64> {
    let (at, version) = name.strip_suffix(".new").unwrap_or(name).split_once('-')?;
    (!version.is_empty() && at.len() >= 10 && at.bytes().all(|b| b.is_ascii_digit())).then(|| at.parse().ok())?
}

pub fn copy_all(from: &Path, to: &Path) -> io::Result<()> {
    let meta = std::fs::symlink_metadata(from)?;
    if meta.is_symlink() {
        std::os::unix::fs::symlink(std::fs::read_link(from)?, to)
    } else if meta.is_dir() {
        std::fs::create_dir_all(to)?;
        for e in std::fs::read_dir(from)? {
            let e = e?;
            copy_all(&e.path(), &to.join(e.file_name()))?;
        }
        std::fs::set_permissions(to, meta.permissions())
    } else if meta.is_file() {
        // On btrfs, XFS and APFS this shares the blocks: at once, and no room taken.
        std::fs::copy(from, to).map(|_| ())
    } else {
        Ok(()) // A socket or a pipe.
    }
}

fn gone(p: &Path) -> io::Result<()> {
    match std::fs::symlink_metadata(p) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
        Ok(m) if m.is_dir() => std::fs::remove_dir_all(p),
        Ok(_) => std::fs::remove_file(p),
    }
}

/// `update-backups/<time>-<version>`; there under that name only once it is whole.
pub fn copy(home: &Path, version: &str) -> io::Result<PathBuf> {
    let dir = home.join(COPIES);
    std::fs::create_dir_all(&dir)?;
    let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let name = if version.is_empty() { "old" } else { version };
    let to = dir.join(format!("{at}-{name}"));
    let part = dir.join(".part");
    gone(&part)?;
    std::fs::create_dir(&part)?;
    let mut copied = Ok(());
    for e in std::fs::read_dir(home)? {
        let e = e?;
        let n = e.file_name();
        let n = n.to_string_lossy();
        if !left(&n) {
            copied = copy_all(&e.path(), &part.join(&*n));
            if copied.is_err() {
                break;
            }
        }
    }
    if let Err(e) = copied {
        let _ = gone(&part);
        return Err(e);
    }
    std::fs::rename(&part, &to)?;
    Ok(to)
}

/// Each thing copied goes back; what the new daemon made of it, and what it made besides, is kept in
/// `<copy>.new`. Cut short, it can be done again.
pub fn back(home: &Path, copy: &Path) -> io::Result<()> {
    let mut aside = copy.as_os_str().to_owned();
    aside.push(".new");
    let aside = PathBuf::from(aside);
    std::fs::create_dir_all(&aside)?;
    for e in std::fs::read_dir(copy)? {
        let e = e?;
        let (there, kept) = (home.join(e.file_name()), aside.join(e.file_name()));
        let tmp = home.join(format!("{}.back.tmp", e.file_name().to_string_lossy()));
        gone(&tmp)?;
        copy_all(&e.path(), &tmp)?;
        if std::fs::symlink_metadata(&kept).is_ok() {
            gone(&there)?; // The old one already, put back before this was cut short.
        } else if std::fs::symlink_metadata(&there).is_ok() {
            std::fs::rename(&there, &kept)?;
        }
        std::fs::rename(&tmp, &there)?;
    }
    // What wasn't there before: the old daemon would read it.
    for e in std::fs::read_dir(home)? {
        let e = e?;
        let (name, kind) = (e.file_name(), e.file_type()?);
        let text = name.to_string_lossy();
        let whole = kind.is_dir() || kind.is_file() || kind.is_symlink();
        if left(&text) || !whole || std::fs::symlink_metadata(copy.join(&name)).is_ok() {
            continue;
        }
        let kept = std::iter::once(aside.join(&name)).chain((2..).map(|n| aside.join(format!("{text}.{n}")))).find(|p| std::fs::symlink_metadata(p).is_err());
        std::fs::rename(e.path(), kept.expect("numbers don't end"))?;
    }
    Ok(())
}

/// Kept: the two latest copies, and the daemon that runs with the one before it.
pub fn tidy(home: &Path, daemons: &[Option<PathBuf>]) {
    // Only what is named as ours are: anything else there is someone's.
    let dirs = |p: PathBuf| std::fs::read_dir(p).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).filter_map(|e| Some((e.file_name().into_string().ok()?, e.path()))).collect::<Vec<_>>();
    let mut copies: Vec<_> = dirs(home.join(COPIES)).into_iter().filter(|(n, _)| !n.ends_with(".new")).filter_map(|(n, p)| Some((made(&n)?, p))).collect();
    copies.sort();
    for (_, old) in copies.iter().rev().skip(2) {
        let mut new = old.as_os_str().to_owned();
        new.push(".new");
        let _ = gone(Path::new(&new));
        let _ = gone(old);
    }
    for (name, d) in dirs(home.join("bin")) {
        let daemon = d.join("recursiond");
        if name.starts_with(|c: char| c.is_ascii_digit()) && daemon.exists() && !daemons.iter().flatten().any(|k| *k == daemon) {
            let _ = gone(&d);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_there_comes_back() {
        let home = std::env::current_exe().unwrap().parent().unwrap().join(format!("data-{}", std::process::id()));
        let w = |p: &str, t: &str| {
            let p = home.join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, t).unwrap();
        };
        let r = |p: &str| std::fs::read_to_string(home.join(p)).unwrap_or_default();
        w("state.json", "old");
        w("workspaces/a.json", "old");
        w("accounts/login", "secret");
        w("daemon.json", "{}");
        let copy = copy(&home, "1.0.0").unwrap();
        assert!(!copy.join("accounts").exists() && !copy.join("daemon.json").exists());
        w("state.json", "new");
        w("workspaces/b.json", "new");
        w("made-since.json", "new");
        w("made-since/a", "new");
        w("cpui.json", "the window's");
        w("backup/mine/a", "mine");
        std::fs::remove_file(home.join("workspaces/a.json")).unwrap();
        w("accounts/login", "since");
        // Twice, as after being cut short.
        for _ in 0..2 {
            back(&home, &copy).unwrap();
            assert!(!home.join("made-since.json").exists() && !home.join("made-since").exists(), "the old daemon doesn't know it");
            assert_eq!((r("cpui.json"), r("backup/mine/a")), ("the window's".into(), "mine".into()));
            assert_eq!((r("state.json"), r("workspaces/a.json"), r("workspaces/b.json")), ("old".into(), "old".into(), String::new()));
        }
        assert_eq!(r("accounts/login"), "since", "logins aren't gone back on");
        let aside = format!("{COPIES}/{}.new", copy.file_name().unwrap().to_string_lossy());
        assert_eq!((r(&format!("{aside}/state.json")), r(&format!("{aside}/workspaces/b.json"))), ("new".into(), "new".into()));
        assert_eq!((r(&format!("{aside}/made-since.json")), r(&format!("{aside}/made-since/a"))), ("new".into(), "new".into()), "but it isn't lost");
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn only_copies_of_ours_are_tidied_away() {
        let home = std::env::current_exe().unwrap().parent().unwrap().join(format!("tidy-{}", std::process::id()));
        let mine = ["backup/a/x", "backup/b/x", "backup/c/x", "backup/1700000001-mine/x", "update-backups/before the holidays/x", "update-backups/2026-12-01/x", "bin/mine/recursiond", "bin/1.0.3/recursiond"];
        let ours = ["update-backups/1700000003-1.0.2/x", "update-backups/1700000003-1.0.2.new/x", "update-backups/1700000002-1.0.1/x"];
        let old = ["update-backups/1700000001-1.0.0/x", "update-backups/1700000001-1.0.0.new/x", "bin/1.0.0/recursiond"];
        for f in mine.iter().chain(&ours).chain(&old) {
            let p = home.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "").unwrap();
        }
        tidy(&home, &[Some(home.join("bin/1.0.3/recursiond"))]);
        for f in mine.iter().chain(&ours) {
            assert!(home.join(f).exists(), "{f} is kept");
        }
        for f in old {
            assert!(!home.join(f).exists(), "{f} goes");
        }
        std::fs::remove_dir_all(&home).unwrap();
    }
}
