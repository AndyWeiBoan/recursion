//! Home's chats each work in a folder of their own, `~/Recursion/<the chat's name>-<a code>/`, not
//! in the home folder itself: what an agent looks through and leaves behind stays in one place, and the
//! rest of the home folder is asked about like any folder outside a project. Chats from before
//! this have no folder of their own (`Panel::cwd`) and stay in the home folder: Claude finds a
//! conversation again by the folder it was had in.

use std::path::{Path, PathBuf};

/// The folders Home's chats' folders may be in: the one used, and the one used when that name is
/// taken by something else.
fn roots() -> [PathBuf; 2] {
    // Another Recursion (dev, tests) keeps its chats' folders with its own data.
    let base = std::env::var_os("RECURSION_HOME").map(PathBuf::from).or_else(dirs::home_dir).unwrap_or_default();
    [base.join("Recursion"), base.join("Recursion Chats")]
}

/// A new folder for the Home chat named `title`.
pub fn make(title: &str) -> Result<String, String> {
    let [root, other] = roots();
    // `~/recursion` may be a project of the human's (a checkout of this one, say).
    make_in(if root.join(".git").exists() { &other } else { &root }, title)
}

fn make_in(root: &Path, title: &str) -> Result<String, String> {
    let failed = |e: std::io::Error| crate::i18n::tr!("home.err.folder", path = root.display(), error = e);
    std::fs::create_dir_all(root).map_err(failed)?;
    let name = folder_name(title);
    loop {
        // A code of its own, not a number when the name is taken: a chat whose folder was deleted
        // may have it made again (`there`), and no other chat is to be in it by then. Claude, too,
        // keeps conversations by the folder's name with all but a-z and 0-9 left out.
        let dir = root.join(format!("{name}-{}", &crate::model::new_id()[..6]));
        match std::fs::create_dir(&dir) {
            Ok(()) => return Ok(dir.to_string_lossy().to_string()),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(failed(e)),
        }
    }
}

/// `title` as a folder's name on any system.
fn folder_name(title: &str) -> String {
    let safe: String = title.chars().map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { ' ' } else { c }).collect();
    let name: String = safe.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(40).collect();
    let name = name.trim_matches(|c: char| c == '.' || c == '…' || c.is_whitespace());
    if name.is_empty() { crate::i18n::t("home.folder") } else { name.to_string() }
}

/// The chat is gone for good: its own folder (`Panel::cwd`) goes too, if nothing was ever put in it.
pub fn drop_empty(own: Option<&str>) {
    if let Some(d) = own {
        let _ = std::fs::remove_dir(d);
    }
}

/// A Home chat's own folder, made again if it is gone. Where it can't be, nothing of the chat's is
/// to run: never in the home folder instead.
pub fn there(own: &str) -> Result<(), String> {
    std::fs::create_dir_all(own).map_err(|e| crate::i18n::tr!("home.err.gone", path = own, error = e))
}

/// What an agent of a Home chat with a folder of its own is told of where it is.
pub fn brief(cwd: &str, home: &str) -> String {
    format!("[Recursion] This chat belongs to no project. It works in a folder of its own, {cwd}: put the files you make there unless told otherwise. The human's home folder is {home}; their projects and files are under it. When they speak of one (\"~/code/app\", \"my app project\"), look there by its full path, not in this chat's folder.\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_named_after_its_chat_and_never_shared() {
        let root = std::env::temp_dir().join(format!("rq-homes-{}", crate::model::new_id()));
        let made = |t: &str| {
            let dir = make_in(&root, t).unwrap();
            assert_eq!(Path::new(&dir).parent(), Some(root.as_path()), "never out of the root");
            let name = Path::new(&dir).file_name().unwrap().to_string_lossy().to_string();
            let (name, code) = name.rsplit_once('-').unwrap();
            assert_eq!(code.len(), 6);
            name.to_string()
        };
        assert_eq!(made("比較 A/B: 哪個好？"), "比較 A B 哪個好？");
        assert_eq!(made("../../etc"), "etc");
        assert_eq!(made("..hidden…"), "hidden");
        assert!(!made(" / ").is_empty());
        assert_eq!(made(&"長".repeat(100)).chars().count(), 40);
        // One's folder deleted, another chat of the same name, and the first goes on.
        let a = make_in(&root, "hi").unwrap();
        std::fs::remove_dir(&a).unwrap();
        let b = make_in(&root, "hi").unwrap();
        there(&a).unwrap();
        assert_ne!(a, b);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_folder_that_is_gone_is_made_again_or_said_to_be_missing() {
        let root = std::env::temp_dir().join(format!("rq-homes-{}", crate::model::new_id()));
        let own = make_in(&root, "x").unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        there(&own).unwrap();
        assert!(Path::new(&own).is_dir());
        // Something else has its place.
        std::fs::remove_dir_all(&root).unwrap();
        std::fs::write(&root, "").unwrap();
        assert!(there(&own).unwrap_err().contains(&own));
        assert!(make_in(&root, "y").is_err());
        std::fs::remove_file(&root).unwrap();
    }
}
