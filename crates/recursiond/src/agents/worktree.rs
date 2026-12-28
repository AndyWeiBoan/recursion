//! Project mode's git worktrees (agents/project.rs). A goal (a plan of the project agent's) works on
//! a branch of its own, `rq/goal-<plan>`, in a worktree of its own under `.recursion/worktrees/`,
//! started from where the project's folder is when its first task goes out. Each worker gets a
//! worktree of its own too, on `rq/task-<task>` from the goal's branch: it changes files there and
//! nowhere else, so two workers never write over each other. Handed in, its changes are committed
//! on its branch; passed, they are merged into the goal's branch (a conflict sends the task back).
//! Nothing reaches the human's own branch until they choose so (`ask_human`, then `run_approved`).
//! A project that isn't a git repository has no worktrees: its workers share its folder.

use std::path::{Path, PathBuf};
use std::process::Command;

fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git").arg("-C").arg(dir).args(args).env("GIT_TERMINAL_PROMPT", "0").output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        Err(format!("{}{}", String::from_utf8_lossy(&out.stderr).trim(), String::from_utf8_lossy(&out.stdout).trim()))
    }
}

/// The repository's top folder, when the project is in one.
pub fn repo_root(cwd: &str) -> Option<PathBuf> {
    git(Path::new(cwd), &["rev-parse", "--show-toplevel"]).ok().map(PathBuf::from)
}

fn base(root: &Path) -> PathBuf {
    root.join(".recursion").join("worktrees")
}

/// Keeps the worktrees out of the repository's status, once.
fn exclude(root: &Path) {
    let Ok(gitdir) = git(root, &["rev-parse", "--git-common-dir"]) else { return };
    let gd = if Path::new(&gitdir).is_absolute() { PathBuf::from(&gitdir) } else { root.join(&gitdir) };
    let file = gd.join("info").join("exclude");
    let had = std::fs::read_to_string(&file).unwrap_or_default();
    if !had.lines().any(|l| l.trim() == "/.recursion/worktrees/") {
        let _ = std::fs::create_dir_all(gd.join("info"));
        let _ = std::fs::write(&file, format!("{had}{}/.recursion/worktrees/\n", if had.is_empty() || had.ends_with('\n') { "" } else { "\n" }));
    }
}

pub fn goal_branch(plan: &str) -> String {
    format!("rq/goal-{plan}")
}

pub fn task_branch(task: &str) -> String {
    format!("rq/task-{task}")
}

/// Worktrees are made one at a time: a step's workers are added at once, and the first of them
/// makes the goal's branch the others would make too.
static MAKING: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The goal's worktree, made when it is first needed: its branch from the project's current HEAD.
pub fn goal_dir(cwd: &str, plan: &str) -> Result<Option<PathBuf>, String> {
    let _one = MAKING.lock().unwrap_or_else(|e| e.into_inner());
    goal_dir_held(cwd, plan)
}

fn goal_dir_held(cwd: &str, plan: &str) -> Result<Option<PathBuf>, String> {
    let Some(root) = repo_root(cwd) else { return Ok(None) };
    exclude(&root);
    let dir = base(&root).join(format!("goal-{plan}"));
    if dir.join(".git").exists() {
        return Ok(Some(dir));
    }
    std::fs::create_dir_all(base(&root)).map_err(|e| e.to_string())?;
    let br = goal_branch(plan);
    let exists = git(&root, &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{br}")]).is_ok();
    let d = dir.to_string_lossy().to_string();
    if exists {
        git(&root, &["worktree", "add", &d, &br])?;
    } else {
        git(&root, &["worktree", "add", "-b", &br, &d, "HEAD"])?;
    }
    Ok(Some(dir))
}

/// A worker's worktree for its task, on its own branch from the goal's.
pub fn task_dir(cwd: &str, plan: &str, task: &str) -> Result<Option<PathBuf>, String> {
    let _one = MAKING.lock().unwrap_or_else(|e| e.into_inner());
    let Some(goal) = goal_dir_held(cwd, plan)? else { return Ok(None) };
    let root = repo_root(cwd).ok_or("no repository")?;
    let dir = base(&root).join(format!("task-{task}"));
    if dir.join(".git").exists() {
        return Ok(Some(dir));
    }
    let br = task_branch(task);
    let d = dir.to_string_lossy().to_string();
    let _ = goal;
    if git(&root, &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{br}")]).is_ok() {
        git(&root, &["worktree", "add", &d, &br])?;
    } else {
        git(&root, &["worktree", "add", "-b", &br, &d, &goal_branch(plan)])?;
    }
    Ok(Some(dir))
}

/// Everything the worker changed, committed on its branch (nothing changed: nothing to commit).
pub fn commit_all(dir: &Path, message: &str) -> Result<Option<String>, String> {
    git(dir, &["add", "-A"])?;
    if git(dir, &["diff", "--cached", "--quiet"]).is_ok() {
        return Ok(None);
    }
    git(dir, &["-c", "user.name=Recursion worker", "-c", "user.email=worker@recursion.local", "commit", "-q", "-m", message])?;
    git(dir, &["rev-parse", "--short", "HEAD"]).map(Some)
}

/// What a task's branch changed against its goal's branch, by file.
pub fn diff_stat(root: &Path, plan: &str, task: &str) -> String {
    git(root, &["diff", "--stat", &format!("{}...{}", goal_branch(plan), task_branch(task))]).unwrap_or_default()
}

/// A passed task's branch merged into its goal's branch. A conflict is undone and said.
pub fn merge_task(cwd: &str, plan: &str, task: &str) -> Result<(), String> {
    let Some(goal) = goal_dir(cwd, plan)? else { return Ok(()) };
    match git(&goal, &["-c", "user.name=Recursion", "-c", "user.email=engine@recursion.local", "merge", "--no-ff", "--no-edit", &task_branch(task)]) {
        Ok(_) => Ok(()),
        Err(e) => {
            let _ = git(&goal, &["merge", "--abort"]);
            Err(e)
        }
    }
}

/// The worker's worktree taken away (its branch kept when not merged yet).
pub fn remove_task(cwd: &str, task: &str, merged: bool) {
    let Some(root) = repo_root(cwd) else { return };
    let dir = base(&root).join(format!("task-{task}"));
    if dir.exists() {
        let _ = git(&root, &["worktree", "remove", "--force", &dir.to_string_lossy()]);
    }
    if merged {
        let _ = git(&root, &["branch", "-D", &task_branch(task)]);
    }
}

/// An agent's own copy of the project in a chat that is in Parallel (agents/parallel.rs).
#[derive(Debug)]
pub struct Copy {
    /// The project's repository.
    pub root: PathBuf,
    /// The copy's top folder, and where in it the project is (the same, unless the project is a
    /// folder within its repository).
    pub top: PathBuf,
    pub dir: PathBuf,
    pub branch: String,
    /// Commits the project has that the copy hasn't.
    pub behind: u32,
}

/// Its branch and folder start so: nothing is ever committed by itself anywhere else.
const CHAT: &str = "chat-";
const CHAT_BRANCH: &str = "rq/chat-";

/// Whether the project can be copied: in a git repository that has a commit.
pub fn can_copy(cwd: &str) -> bool {
    git(Path::new(cwd), &["rev-parse", "--verify", "--quiet", "HEAD"]).is_ok()
}

/// An agent's copy, made when first needed from the project's HEAD: `key` names its folder,
/// `name` its branch. The same one after: `had` is the branch it has (or had: a folder thrown
/// away is made again from it). None: the project isn't in git, or has no commit yet.
pub fn chat_copy(cwd: &str, had: Option<String>, key: &str, name: &str) -> Result<Option<Copy>, String> {
    let _one = MAKING.lock().unwrap_or_else(|e| e.into_inner());
    if !can_copy(cwd) {
        return Ok(None);
    }
    let Some(root) = repo_root(cwd) else { return Ok(None) };
    exclude(&root);
    let top = base(&root).join(format!("{CHAT}{key}"));
    let own = had.filter(|b| b.starts_with(CHAT_BRANCH));
    let had = own.is_some();
    let mut branch = own.unwrap_or_else(|| {
        let plain: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' }).collect();
        format!("{CHAT_BRANCH}{}", plain.trim_matches('-'))
    });
    if !top.join(".git").exists() {
        std::fs::create_dir_all(base(&root)).map_err(|e| e.to_string())?;
        // One whose folder is gone is still on git's list.
        let _ = git(&root, &["worktree", "prune"]);
        let d = top.to_string_lossy().to_string();
        let there = |b: &str| git(&root, &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{b}")]).is_ok();
        // A chat copied from this one, in another folder of the repository, has its agents' names
        // and branches too, and git lets a branch be out in one place only: another is made from it.
        let out = git(&root, &["worktree", "list", "--porcelain"])?;
        if out.lines().any(|l| l.strip_prefix("branch refs/heads/") == Some(&branch)) {
            let free = (2..).map(|n| format!("{branch}-{n}")).find(|b| !there(b)).unwrap_or_default();
            let from = if had { branch.as_str() } else { "HEAD" };
            git(&root, &["worktree", "add", "-b", &free, &d, from])?;
            branch = free;
        } else if there(&branch) {
            git(&root, &["worktree", "add", &d, &branch])?;
        } else {
            git(&root, &["worktree", "add", "-b", &branch, &d, "HEAD"])?;
        }
    }
    let within = crate::changes::real(Path::new(cwd)).strip_prefix(crate::changes::real(&root)).map(Path::to_path_buf).unwrap_or_default();
    let dir = if within.as_os_str().is_empty() { top.clone() } else { top.join(within) };
    // The project's folder may hold nothing git tracks.
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let head = git(&root, &["rev-parse", "HEAD"])?;
    let behind = git(&top, &["rev-list", "--count", &format!("HEAD..{head}")]).ok().and_then(|n| n.parse().ok()).unwrap_or(0);
    Ok(Some(Copy { root, top, dir, branch, behind }))
}

/// Not committed by itself: what may be a secret, or too big to be meant.
const BIG: u64 = 20 << 20;
const MANY: usize = 2000;

fn secret(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    let sample = [".example", ".sample", ".template"].iter().any(|s| name.ends_with(s));
    !sample && (name == ".env" || name.starts_with(".env.") || name.ends_with(".pem") || name.ends_with(".p12") || name.ends_with(".key") || name.starts_with("id_rsa") || name.starts_with("id_ed25519") || name == "credentials.json" || name == ".netrc")
}

/// What an agent changed in its copy, committed on the copy's branch. Returns the files left out
/// (and still there, not committed). Only ever in a copy made here, on its own branch: anywhere
/// else, or in the middle of a merge, nothing is touched.
pub fn commit_copy(top: &Path, branch: &str, message: &str) -> Result<Vec<String>, String> {
    // One at a time: an agent's turn may end while the next one of its plan looks for its work.
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let ours = top.file_name().is_some_and(|n| n.to_string_lossy().starts_with(CHAT)) && top.parent().is_some_and(|p| p.ends_with(".recursion/worktrees")) && branch.starts_with(CHAT_BRANCH);
    if !ours || !top.join(".git").is_file() {
        return Err(format!("{} isn't a copy Recursion made", top.display()));
    }
    let on = git(top, &["symbolic-ref", "--quiet", "--short", "HEAD"]).unwrap_or_default();
    if on != branch {
        return Err(format!("it is on {} now, not {branch}", if on.is_empty() { "no branch" } else { &on }));
    }
    for busy in ["MERGE_HEAD", "CHERRY_PICK_HEAD", "REVERT_HEAD", "rebase-merge", "rebase-apply"] {
        let at = git(top, &["rev-parse", "--git-path", busy])?;
        if top.join(at).exists() {
            return Err("a merge or rebase isn't finished there".into());
        }
    }
    let out = Command::new("git").arg("-C").arg(top).args(["status", "--porcelain", "-z", "--no-renames", "--untracked-files=all"]).output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    let list = String::from_utf8_lossy(&out.stdout).to_string();
    let changed: Vec<(bool, &str)> = list.split('\0').filter(|l| l.len() > 3).map(|l| (l.as_bytes()[..2].iter().any(|c| b"?A".contains(c)), &l[3..])).collect();
    let new = changed.iter().filter(|(n, _)| *n).count();
    let (mut take, mut left) = (vec![], vec![]);
    for (fresh, path) in changed {
        // What the last commit has is the project's own; what is new since is looked at, added to
        // git by the agent or not.
        let size = std::fs::symlink_metadata(top.join(path)).map_or(0, |m| m.len());
        if fresh && (secret(path) || size > BIG || new > MANY) {
            left.push(path.to_string());
        } else {
            take.push(path);
        }
    }
    if take.is_empty() {
        return Ok(left);
    }
    // Named one by one, never `-A`; the names go in by a file, however many.
    let names = std::env::temp_dir().join(format!("recursion-add-{}", crate::model::new_id()));
    std::fs::write(&names, take.join("\0")).map_err(|e| e.to_string())?;
    let from = format!("--pathspec-from-file={}", names.display());
    // Something staged by the agent and left out here isn't committed either.
    let done = git(top, &["reset", "-q"]).and_then(|_| git(top, &["--literal-pathspecs", "add", "-A", &from, "--pathspec-file-nul"]));
    let _ = std::fs::remove_file(&names);
    done?;
    if git(top, &["diff", "--cached", "--quiet"]).is_err() {
        git(top, &["-c", "user.name=Recursion", "-c", "user.email=engine@recursion.local", "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null", "commit", "-q", "-m", message])?;
    }
    Ok(left)
}

/// How many files a copy's branch changed since it left the project's, and the branch.
pub fn copy_changes(top: &Path) -> Option<(usize, String)> {
    let branch = git(top, &["symbolic-ref", "--quiet", "--short", "HEAD"]).ok()?;
    let root = git(top, &["rev-parse", "--path-format=absolute", "--git-common-dir"]).ok().map(PathBuf::from)?.parent()?.to_path_buf();
    let head = git(&root, &["rev-parse", "HEAD"]).ok()?;
    let files = git(top, &["diff", "--name-only", &format!("{head}...HEAD")]).ok()?.lines().count();
    (files > 0).then_some((files, branch))
}

/// Commands only the human may let run (Claude refuses them to the project agent and its workers;
/// `run_approved` runs them once the human chose so on the task).
pub const GUARDED: &[&str] = &["git push", "git merge", "git tag", "git rebase", "git reset --hard", "gh release", "gh pr merge", "cargo publish", "npm publish", "pnpm publish", "scripts/release"];

pub fn guarded(cmd: &str) -> bool {
    let c = cmd.trim();
    GUARDED.iter().any(|g| c.starts_with(g) || c.contains(&format!("&& {g}")) || c.contains(&format!("; {g}")) || c.contains(&format!("./{g}")) || c.contains(&format!("bash {g}")))
}

/// Claude's `--disallowedTools` for them.
pub fn disallowed() -> String {
    GUARDED.iter().map(|g| format!("Bash({g}:*)")).collect::<Vec<_>>().join(",")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo() -> PathBuf {
        let d = std::env::temp_dir().join(format!("rq-wt-{}-{}", std::process::id(), crate::model::new_id()));
        std::fs::create_dir_all(&d).unwrap();
        git(&d, &["init", "-q", "-b", "main"]).unwrap();
        std::fs::write(d.join("a.txt"), "one\n").unwrap();
        git(&d, &["add", "-A"]).unwrap();
        git(&d, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "init"]).unwrap();
        d
    }

    #[test]
    fn each_worker_changes_its_own_copy_and_a_pass_reaches_the_goal_not_the_humans_branch() {
        let d = repo();
        let cwd = d.to_string_lossy().to_string();
        let a = task_dir(&cwd, "p", "t1").unwrap().unwrap();
        let b = task_dir(&cwd, "p", "t2").unwrap().unwrap();
        std::fs::write(a.join("a.txt"), "one\ntwo\n").unwrap();
        std::fs::write(b.join("b.txt"), "b\n").unwrap();
        assert_eq!(std::fs::read_to_string(d.join("a.txt")).unwrap(), "one\n", "the human's folder is untouched");
        assert!(commit_all(&a, "t1").unwrap().is_some());
        assert!(commit_all(&b, "t2").unwrap().is_some());
        merge_task(&cwd, "p", "t1").unwrap();
        merge_task(&cwd, "p", "t2").unwrap();
        let goal = goal_dir(&cwd, "p").unwrap().unwrap();
        assert_eq!(std::fs::read_to_string(goal.join("a.txt")).unwrap(), "one\ntwo\n");
        assert!(goal.join("b.txt").exists());
        assert_eq!(std::fs::read_to_string(d.join("a.txt")).unwrap(), "one\n", "main isn't merged into without the human");
        assert!(git(&d, &["status", "--porcelain"]).unwrap().is_empty(), "the worktrees stay out of the status");
        remove_task(&cwd, "t1", true);
        assert!(!a.exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn two_workers_changing_the_same_lines_conflict_and_the_second_is_undone() {
        let d = repo();
        let cwd = d.to_string_lossy().to_string();
        let a = task_dir(&cwd, "p", "x").unwrap().unwrap();
        let b = task_dir(&cwd, "p", "y").unwrap().unwrap();
        std::fs::write(a.join("a.txt"), "A\n").unwrap();
        std::fs::write(b.join("a.txt"), "B\n").unwrap();
        commit_all(&a, "x").unwrap();
        commit_all(&b, "y").unwrap();
        merge_task(&cwd, "p", "x").unwrap();
        assert!(merge_task(&cwd, "p", "y").is_err());
        let goal = goal_dir(&cwd, "p").unwrap().unwrap();
        assert_eq!(std::fs::read_to_string(goal.join("a.txt")).unwrap(), "A\n", "the conflict was undone");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn what_only_the_human_lets_run() {
        assert!(guarded("git push origin main"));
        assert!(guarded("cargo test && git push"));
        assert!(guarded("bash scripts/release.sh 1.2.32"));
        assert!(!guarded("git status"));
        assert!(!guarded("git commit -m x"));
    }
}
