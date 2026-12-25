//! The data folder's copy from before a change, and putting it back.

use std::io;
use std::path::{Path, PathBuf};

/// Not copied: large, and no daemon rewrites them (logins and the agents' own sessions, models,
/// pictures, repositories fetched), or of the moment.
const LEFT: [&str; 15] = ["accounts", "models", "images", "sources", "skills", "bin", "run", "backup", "daemon.json", "daemon.lock", "daemon.log", "update.json", "update.lock", "update.now", "update.later"];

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

/// `backup/<version>-<time>`; there under that name only once it is whole.
pub fn copy(home: &Path, version: &str) -> io::Result<PathBuf> {
    let dir = home.join("backup");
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
        if !LEFT.contains(&n.as_ref()) && !n.ends_with(".tmp") {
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

/// Each thing copied goes back; what the new daemon made of it is kept in `<copy>.new`. Cut short, it
/// can be done again.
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
    Ok(())
}

/// Kept: the two latest copies, and the daemon that runs with the one before it.
pub fn tidy(home: &Path, daemons: &[Option<PathBuf>]) {
    let dirs = |p: PathBuf| std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect::<Vec<_>>();
    let mut copies: Vec<PathBuf> = dirs(home.join("backup")).into_iter().filter(|p| !p.to_string_lossy().ends_with(".new")).collect();
    // By the time they begin with.
    copies.sort();
    for old in copies.iter().rev().skip(2) {
        let _ = gone(old);
        let mut new = old.as_os_str().to_owned();
        new.push(".new");
        let _ = gone(Path::new(&new));
    }
    for d in dirs(home.join("bin")) {
        let daemon = d.join("recursiond");
        if daemon.exists() && !daemons.iter().flatten().any(|k| *k == daemon) {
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
        std::fs::remove_file(home.join("workspaces/a.json")).unwrap();
        w("accounts/login", "since");
        // Twice, as after being cut short.
        for _ in 0..2 {
            back(&home, &copy).unwrap();
            assert_eq!((r("state.json"), r("workspaces/a.json"), r("workspaces/b.json")), ("old".into(), "old".into(), String::new()));
        }
        assert_eq!(r("accounts/login"), "since", "logins aren't gone back on");
        let aside = format!("backup/{}.new", copy.file_name().unwrap().to_string_lossy());
        assert_eq!((r(&format!("{aside}/state.json")), r(&format!("{aside}/workspaces/b.json"))), ("new".into(), "new".into()));
        std::fs::remove_dir_all(&home).unwrap();
    }
}
