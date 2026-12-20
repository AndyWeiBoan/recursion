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
