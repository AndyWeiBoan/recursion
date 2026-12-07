//! What a file was before, for the diff window: at git's last commit, or where its branch started.
//!
//! An agent that commits as it goes leaves nothing against HEAD, so "what this branch changed" is
//! measured from the point it left the branch it was made from: commits and uncommitted edits both
//! show, however many commits come. git keeps no record of that branch, but the branch's reflog
//! does ("branch: Created from origin/master"); else the repo's default branch stands in.
//! git runs in the file's own folder, so a worktree nested in the project is its own repo.

use std::path::{Path, PathBuf};
use std::process::Command;

fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git").arg("-C").arg(dir).args(args).env("GIT_OPTIONAL_LOCKS", "0").output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).to_string())
}
fn line(dir: &Path, args: &[&str]) -> Option<String> {
    git(dir, args).map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/** The nearest folder of `file` that is there (it may be deleted, and its folder too), and the rest of its path from there. */
fn split(file: &Path) -> (PathBuf, String) {
    let mut dir = file.parent().map(Path::to_path_buf).unwrap_or_default();
    while !dir.is_dir() {
        match dir.parent() {
            Some(p) => dir = p.to_path_buf(),
            None => break,
        }
    }
    let rest = file.strip_prefix(&dir).map(|p| p.to_string_lossy().replace('\\', "/")).unwrap_or_default();
    (dir, rest)
}

/** The branch the checkout at `dir` was made from: its reflog's first entry, else the default branch. */
pub fn start_branch(dir: &Path) -> Option<String> {
    let cur = line(dir, &["symbolic-ref", "--short", "-q", "HEAD"]);
    let ok = |b: &str| Some(b) != cur.as_deref() && line(dir, &["rev-parse", "--verify", "-q", &format!("{b}^{{commit}}")]).is_some();
    if let Some(cur) = &cur {
        let from = git(dir, &["reflog", "show", "--format=%gs", &format!("refs/heads/{cur}")]).and_then(|log| {
            log.lines().last().and_then(|l| l.strip_prefix("branch: Created from ")).map(str::trim).map(str::to_string)
        });
        // "HEAD" or a bare commit says nothing about a branch.
        if let Some(b) = from.filter(|b| b != "HEAD" && !b.chars().all(|c| c.is_ascii_hexdigit()) && ok(b)) {
            return Some(b);
        }
    }
    let def = line(dir, &["rev-parse", "--abbrev-ref", "-q", "origin/HEAD"]).filter(|b| b != "origin/HEAD");
    def.into_iter().chain(["origin/main", "origin/master", "main", "master"].map(String::from)).find(|b| ok(b))
}

/** What a file was, by `base`: "head" for the last commit, "branch" for where its branch started,
 *  else that branch's or commit's own start. Its text ("" for a file new since) and what it was
 *  measured against: the branch's name, and the commit (short). */
pub fn before(file: &Path, base: &str) -> (String, Option<String>, Option<String>) {
    let (dir, rest) = split(file);
    let (name, rev) = match base {
        "head" => (None, Some("HEAD".to_string())),
        b => {
            let name = if b == "branch" { start_branch(&dir) } else { Some(b.to_string()) };
            let rev = name.as_deref().and_then(|n| line(&dir, &["merge-base", "HEAD", n]));
            (name, rev)
        }
    };
    let Some(rev) = rev else { return (String::new(), name, None) };
    let text = git(&dir, &["show", &format!("{rev}:./{rest}")]).unwrap_or_default();
    let short = line(&dir, &["rev-parse", "--short", &rev]);
    (text, name, short)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sh(dir: &Path, args: &[&str]) {
        let ok = Command::new("git").arg("-C").arg(dir).args(args).env("GIT_AUTHOR_NAME", "t").env("GIT_AUTHOR_EMAIL", "t@t").env("GIT_COMMITTER_NAME", "t").env("GIT_COMMITTER_EMAIL", "t@t").output().unwrap();
        assert!(ok.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&ok.stderr));
    }

    #[test]
    fn a_branch_is_measured_from_where_it_left_main_however_many_commits_and_in_a_nested_worktree() {
        let root = std::env::temp_dir().join(format!("recursiond-gitbase-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        sh(&root, &["init", "-q", "-b", "main"]);
        std::fs::write(root.join("a.txt"), "one\n").unwrap();
        sh(&root, &["add", "."]);
        sh(&root, &["commit", "-qm", "start"]);
        // A worktree inside the project, on a branch made from main.
        let wt = root.join(".worktrees/feat");
        sh(&root, &["worktree", "add", "-q", "-b", "feat", wt.to_str().unwrap(), "main"]);
        std::fs::write(wt.join("a.txt"), "two\n").unwrap();
        sh(&wt, &["commit", "-qam", "two"]);
        std::fs::write(wt.join("a.txt"), "three\n").unwrap();
        // main moves on after: not counted.
        std::fs::write(root.join("a.txt"), "main\n").unwrap();
        sh(&root, &["commit", "-qam", "main"]);

        assert_eq!(start_branch(&wt).as_deref(), Some("main"));
        let (text, name, at) = before(&wt.join("a.txt"), "branch");
        assert_eq!((text.as_str(), name.as_deref()), ("one\n", Some("main")));
        assert!(at.is_some());
        // Against the last commit: what is not committed yet.
        assert_eq!(before(&wt.join("a.txt"), "head").0, "two\n");
        // A file new on the branch, or gone with its folder: nothing before / its old text.
        assert_eq!(before(&wt.join("new/b.txt"), "branch").0, "");
        std::fs::remove_file(wt.join("a.txt")).unwrap();
        assert_eq!(before(&wt.join("a.txt"), "branch").0, "one\n");
        // A branch named by hand.
        assert_eq!(before(&root.join("a.txt"), "feat").1.as_deref(), Some("feat"));
        let _ = std::fs::remove_dir_all(&root);
    }
}
