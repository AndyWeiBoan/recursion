//! Looking through this computer's folders, for a window that isn't on it: a remote window's
//! folder picker can't use the system's own dialog (that shows the other computer's disk), so it
//! asks the daemon what is in a folder. Read-only: names only, never contents.

use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Serialize, Debug, PartialEq)]
pub struct Entry {
    pub name: String,
    pub path: String,
    /// A folder: whether it is a Git checkout (has `.git`). A file: false.
    pub is_git: bool,
    pub is_dir: bool,
}

#[derive(Serialize, Debug)]
pub struct Listing {
    pub home: String,
    pub path: String,
    pub parent: Option<String>,
    pub entries: Vec<Entry>,
}

/// `~` and `~/…` as the home folder; empty as the home folder.
fn expand(path: &str, home: &Path) -> PathBuf {
    let p = path.trim();
    if p.is_empty() || p == "~" {
        home.to_path_buf()
    } else if let Some(rest) = p.strip_prefix("~/") {
        home.join(rest)
    } else {
        PathBuf::from(p)
    }
}

/// What is in `path` (relative paths count from the home folder): its folders, and its files too
/// when `files`; dot-names only when `hidden`. Folders first, then by name, ignoring case.
pub fn list_in(path: &str, hidden: bool, files: bool, home: &Path) -> Result<Listing, String> {
    let mut at = expand(path, home);
    if at.is_relative() {
        at = home.join(at);
    }
    let at = at.canonicalize().map_err(|e| format!("{}: {e}", at.display()))?;
    if !at.is_dir() {
        return Err(format!("{} is not a folder", at.display()));
    }
    let mut entries = vec![];
    for e in std::fs::read_dir(&at).map_err(|e| format!("{}: {e}", at.display()))?.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if !hidden && name.starts_with('.') {
            continue;
        }
        let p = e.path();
        // Follows links: a link to a folder is a folder to go into.
        let is_dir = p.is_dir();
        if !is_dir && !files {
            continue;
        }
        entries.push(Entry { is_git: is_dir && p.join(".git").exists(), name, path: p.to_string_lossy().to_string(), is_dir });
    }
    entries.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    Ok(Listing { home: home.to_string_lossy().to_string(), parent: at.parent().map(|p| p.to_string_lossy().to_string()), path: at.to_string_lossy().to_string(), entries })
}

pub fn list(path: &str, hidden: bool, files: bool) -> Result<Listing, String> {
    list_in(path, hidden, files, &dirs::home_dir().unwrap_or_else(|| PathBuf::from("/")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_folders_marks_git_hides_dot_names_and_expands_home() {
        let base = std::env::temp_dir().join(format!("recursion-dirlist-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let h = base.canonicalize().unwrap();
        std::fs::create_dir_all(h.join("b-repo/.git")).unwrap();
        std::fs::create_dir_all(h.join("A-plain")).unwrap();
        std::fs::create_dir_all(h.join(".hidden")).unwrap();
        std::fs::write(h.join("note.txt"), "x").unwrap();

        let l = list_in("~", false, false, &h).unwrap();
        assert_eq!(l.path, h.to_string_lossy());
        assert_eq!(l.home, h.to_string_lossy());
        let names: Vec<_> = l.entries.iter().map(|e| (e.name.as_str(), e.is_git)).collect();
        assert_eq!(names, vec![("A-plain", false), ("b-repo", true)]);

        // Hidden ones and files only when asked; folders still first.
        let all = list_in("", true, true, &h).unwrap();
        let names: Vec<_> = all.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec![".hidden", "A-plain", "b-repo", "note.txt"]);

        // `~/x` and a relative path both land under home; the parent goes up.
        let sub = list_in("~/b-repo", false, false, &h).unwrap();
        assert_eq!(sub.path, h.join("b-repo").to_string_lossy());
        assert_eq!(sub.parent.as_deref(), Some(&*h.to_string_lossy()));
        assert_eq!(list_in("b-repo", false, false, &h).unwrap().path, sub.path);

        // Not there, or a file: an error, not a listing.
        assert!(list_in("~/nope", false, false, &h).is_err());
        assert!(list_in("~/note.txt", false, false, &h).unwrap_err().contains("not a folder"));
        let _ = std::fs::remove_dir_all(&base);
    }
}
