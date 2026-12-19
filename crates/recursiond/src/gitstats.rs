//! Home's Dashboard, "Project activity": each project's commits over a span (files and lines
//! changed, the agents' and the human's), and its git worktrees, with what can be let go of to free
//! the disk. Read from git each time it is asked for: what is in `.git` now is what counts, so a
//! squash or a rebase only leaves the commits that are still there.
//!
//! Letting a worktree go only removes its folder (`git worktree remove`, never forced): its branch
//! and every commit stay in the repo, and it can be checked out again.

use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;

/// A worktree idle this many days can be let go of.
pub const IDLE_DAYS: u64 = 7;
/// At most this many recent commits a project lists, and files each.
const COMMITS_MAX: usize = 40;
const FILES_MAX: usize = 30;
/// Ignored folders anything can build again: a worktree holding only these is safe to remove.
const REBUILT: &[&str] = &["node_modules", "target", "dist", "build", ".venv", "venv", "__pycache__", ".next", ".cache", ".turbo", ".pytest_cache", ".mypy_cache", "coverage", ".gradle", "out"];

fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git").arg("-C").arg(dir).args(args).env("GIT_OPTIONAL_LOCKS", "0").output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).to_string())
}

/// The repo a folder is in: its shared `.git` (the same for all its worktrees), and its main folder.
pub fn repo_of(dir: &Path) -> Option<(PathBuf, PathBuf)> {
    let common = git(dir, &["rev-parse", "--path-format=absolute", "--git-common-dir"])?;
    let common = PathBuf::from(common.trim());
    let main = if common.file_name().is_some_and(|n| n == ".git") { common.parent()?.to_path_buf() } else { common.clone() };
    Some((common, main))
}

/// The branch work lands on: origin's default, else main or master, else what is checked out.
fn trunk(main: &Path) -> String {
    if let Some(r) = git(main, &["symbolic-ref", "--quiet", "--short", "refs/remotes/origin/HEAD"]) {
        let r = r.trim().trim_start_matches("origin/").to_string();
        if git(main, &["rev-parse", "--verify", "--quiet", &r]).is_some() {
            return r;
        }
    }
    for b in ["main", "master"] {
        if git(main, &["rev-parse", "--verify", "--quiet", b]).is_some() {
            return b.into();
        }
    }
    "HEAD".into()
}

/// Whether `branch` is in `trunk` already: merged, or squashed into it (its changes, made into one
/// commit on where it started, are a patch the trunk already has).
fn landed(main: &Path, trunk: &str, branch: &str) -> bool {
    if git(main, &["merge-base", "--is-ancestor", branch, trunk]).is_some() {
        return true;
    }
    let Some(base) = git(main, &["merge-base", trunk, branch]) else { return false };
    let Some(tree) = git(main, &["rev-parse", &format!("{branch}^{{tree}}")]) else { return false };
    // A name of its own: the commit is only looked at, never kept on a branch.
    let Some(one) = git(main, &["-c", "user.name=Recursion", "-c", "user.email=recursion@localhost", "commit-tree", tree.trim(), "-p", base.trim(), "-m", "squash check"]) else { return false };
    git(main, &["cherry", trunk, one.trim()]).is_some_and(|c| c.trim_start().starts_with('-'))
}

/// Who made a commit: an agent when it says so (a Co-Authored-By of Claude or Codex, or an agent's name as author).
fn by_agent(author: &str, body: &str) -> bool {
    let b = body.to_lowercase();
    let a = author.to_lowercase();
    b.lines().any(|l| l.trim_start().starts_with("co-authored-by:") && (l.contains("claude") || l.contains("codex") || l.contains("anthropic") || l.contains("openai"))) || a.contains("claude") || a.contains("codex")
}

struct Commit {
    hash: String,
    at: u64,
    subject: String,
    agent: bool,
    files: Vec<(String, u64, u64)>,
}

/// `--max-age`, not `--since=@N`: git reads `@0` as no date and falls back to "now", so a `since` of 0 listed only commits made this very second.
/// The commits since `since` (ms) on the trunk and on branches not in it yet, each once.
fn commits(main: &Path, trunk: &str, since: u64) -> Vec<Commit> {
    let mut revs = vec![trunk.to_string()];
    let branches = git(main, &["for-each-ref", "--format=%(refname:short)", "refs/heads"]).unwrap_or_default();
    for b in branches.lines().map(str::trim).filter(|b| !b.is_empty() && *b != trunk) {
        if !landed(main, trunk, b) {
            revs.push(b.to_string());
        }
    }
    let mut args = vec!["log".to_string(), "--no-merges".into(), format!("--max-age={}", since / 1000), "--numstat".into(), "--format=%x1e%H%x1f%ct%x1f%an%x1f%s%x1f%b%x1f".into()];
    args.extend(revs);
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = git(main, &a).unwrap_or_default();
    out.split('\x1e')
        .filter(|c| !c.trim().is_empty())
        .filter_map(|c| {
            let f: Vec<&str> = c.splitn(6, '\x1f').collect();
            if f.len() < 6 {
                return None;
            }
            let files = f[5]
                .lines()
                .filter_map(|l| {
                    let mut p = l.splitn(3, '\t');
                    let (add, del, path) = (p.next()?, p.next()?, p.next()?);
                    // Binary files say "-": counted as a file, not as lines.
                    Some((path.to_string(), add.parse().unwrap_or(0), del.parse().unwrap_or(0)))
                })
                .collect();
            Some(Commit { hash: f[0].trim().into(), at: f[1].parse::<u64>().ok()? * 1000, subject: f[3].into(), agent: by_agent(f[2], f[4]), files })
        })
        .collect()
}

/// One worktree of a repo, as `git worktree list` says.
struct Tree {
    path: PathBuf,
    head: String,
    branch: Option<String>,
    locked: bool,
    main: bool,
}

fn trees(main: &Path) -> Vec<Tree> {
    let out = git(main, &["worktree", "list", "--porcelain"]).unwrap_or_default();
    let mut list = Vec::new();
    for (k, block) in out.split("\n\n").filter(|b| !b.trim().is_empty()).enumerate() {
        let mut t = Tree { path: PathBuf::new(), head: String::new(), branch: None, locked: false, main: k == 0 };
        for l in block.lines() {
            if let Some(p) = l.strip_prefix("worktree ") {
                t.path = PathBuf::from(p);
            } else if let Some(h) = l.strip_prefix("HEAD ") {
                t.head = h.into();
            } else if let Some(b) = l.strip_prefix("branch ") {
                t.branch = Some(b.trim_start_matches("refs/heads/").into());
            } else if l == "locked" || l.starts_with("locked ") {
                t.locked = true;
            }
        }
        list.push(t);
    }
    list
}

/// How many bytes a folder takes, not following links: `du` (fast), else counted here; kept ten
/// minutes, a build folder can hold a great many files.
fn size(dir: &Path) -> u64 {
    static SIZES: std::sync::Mutex<Option<HashMap<PathBuf, (std::time::Instant, u64)>>> = std::sync::Mutex::new(None);
    if let Some((at, n)) = SIZES.lock().unwrap().get_or_insert_with(HashMap::new).get(dir) {
        if at.elapsed() < std::time::Duration::from_secs(600) {
            return *n;
        }
    }
    let du = Command::new("du").arg("-sk").arg(dir).output().ok().filter(|o| !o.stdout.is_empty()).and_then(|o| String::from_utf8_lossy(&o.stdout).split_whitespace().next()?.parse::<u64>().ok()).map(|k| k * 1024);
    let n = du.unwrap_or_else(|| walk(dir));
    SIZES.lock().unwrap().get_or_insert_with(HashMap::new).insert(dir.to_path_buf(), (std::time::Instant::now(), n));
    n
}

fn walk(dir: &Path) -> u64 {
    let mut total = 0;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let Ok(m) = e.metadata() else { continue };
            if m.is_dir() && !m.file_type().is_symlink() {
                stack.push(e.path());
            } else if m.is_file() {
                total += m.len();
            }
        }
    }
    total
}

/// When a worktree was last worked in: its last commit, or the last move of its HEAD (a commit,
/// checkout or reset). Not its index: any `git status` run over all of them writes that.
fn last_used(t: &Tree) -> u64 {
    let commit = git(&t.path, &["log", "-1", "--format=%ct"]).and_then(|s| s.trim().parse::<u64>().ok()).unwrap_or(0) * 1000;
    let index = git(&t.path, &["rev-parse", "--path-format=absolute", "--git-path", "logs/HEAD"])
        .and_then(|p| std::fs::metadata(p.trim()).ok()?.modified().ok())
        .and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    commit.max(index)
}

/// Ignored files worth keeping: secrets and local data, which nothing builds again. Anything else
/// git ignores (build output, generated code, caches) goes with the folder.
fn worth_keeping(f: &str) -> bool {
    let name = f.rsplit('/').next().unwrap_or(f).to_lowercase();
    (name == ".env" || (name.starts_with(".env.") && !name.ends_with(".example") && !name.ends_with(".sample")))
        || [".pem", ".key", ".p12", ".pfx", ".sqlite", ".sqlite3", ".db"].iter().any(|e| name.ends_with(e))
        || name.starts_with("id_rsa")
        || name.starts_with("id_ed25519")
        || name.starts_with("credentials")
}

/// A worktree's state now: why it can't be let go of, if anything stops it (not there, locked,
/// in use, changes not committed, ignored files worth keeping), and its build output (ignored
/// folders anything builds again, like `target/`) with how big it is.
fn inspect(t: &Tree, in_use: &[String]) -> (Option<(String, String)>, Vec<PathBuf>) {
    if !t.path.exists() {
        return (Some(("gone".into(), String::new())), vec![]);
    }
    let status = git(&t.path, &["status", "--porcelain", "--ignored", "--untracked-files=normal"]).unwrap_or_default();
    let (mut changed, mut untracked, mut kept, mut build) = (0, 0, Vec::new(), Vec::new());
    for l in status.lines() {
        let f = l.get(3..).unwrap_or("").trim_end_matches('/');
        let rebuilt = REBUILT.iter().any(|r| f == *r || f.ends_with(&format!("/{r}")));
        match &l[..2.min(l.len())] {
            // A link to a shared node_modules is not work of its own.
            "??" if rebuilt && t.path.join(f).is_symlink() => {}
            "??" => untracked += 1,
            "!!" if rebuilt => build.push(t.path.join(f)),
            "!!" if worth_keeping(f) => kept.push(f.to_string()),
            "!!" => {}
            _ => changed += 1,
        }
    }
    let why = if t.locked {
        Some(("lock".into(), String::new()))
    } else if let Some(who) = in_use.iter().find(|u| Path::new(u).starts_with(&t.path)) {
        Some(("use".into(), who.clone()))
    } else if changed + untracked > 0 {
        Some(("dirty".into(), json!({ "changed": changed, "untracked": untracked }).to_string()))
    } else if !kept.is_empty() {
        kept.truncate(5);
        Some(("ignored".into(), kept.join(", ")))
    } else {
        None
    };
    (why, build)
}

fn blocked(t: &Tree, in_use: &[String]) -> Option<(String, String)> {
    inspect(t, in_use).0
}

/// Folders programs are working in now (Linux: each process's working folder), so a worktree a
/// dev server or a terminal is in counts as in use.
pub fn busy_dirs() -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir("/proc").into_iter().flatten().flatten().filter(|e| e.file_name().to_string_lossy().chars().all(|c| c.is_ascii_digit())).filter_map(|e| std::fs::read_link(e.path().join("cwd")).ok()).map(|p| p.to_string_lossy().to_string()).collect();
    out.sort();
    out.dedup();
    out
}

/// Remove a worktree's build output (ignored folders anything builds again): the worktree,
/// its branch and its work stay. Not while it is in use.
pub fn clean_build(repo: &str, path: &str, in_use: &[String]) -> Result<u64, String> {
    let t = trees(Path::new(repo)).into_iter().find(|t| t.path == Path::new(path)).ok_or_else(|| crate::tr!("wt.err.notFound"))?;
    if in_use.iter().any(|u| Path::new(u).starts_with(&t.path)) {
        return Err(crate::tr!("wt.err.use", why = ""));
    }
    let (_, build) = inspect(&t, &[]);
    // What another worktree links to (a shared node_modules) stays: it would break there.
    let shared: Vec<PathBuf> = trees(Path::new(repo))
        .iter()
        .filter(|o| o.path != t.path)
        .flat_map(|o| REBUILT.iter().filter_map(|r| std::fs::read_link(o.path.join(r)).ok()))
        .filter_map(|l| l.canonicalize().ok())
        .collect();
    let mut freed = 0;
    for d in build.iter().filter(|d| d.starts_with(&t.path) && !d.is_symlink() && !d.canonicalize().is_ok_and(|c| shared.contains(&c))) {
        freed += size(d);
        if d.is_dir() {
            std::fs::remove_dir_all(d).map_err(|e| e.to_string())?;
        }
    }
    Ok(freed)
}

/// One project as the tab shows it.
pub struct Project {
    pub id: String,
    pub name: String,
    pub cwd: String,
}

/// The tab: every project's numbers over the last `days` (`tz_min`: minutes east of UTC), and its
/// worktrees. Projects sharing a repo are shown once. `in_use`: folders a chat or terminal works in now.
pub fn report(projects: &[Project], in_use: &[String], now: u64, days: u64, tz_min: i64) -> Value {
    let since = now.saturating_sub(days * 86_400_000);
    let day = |at: u64| (at as i64 + tz_min * 60_000).div_euclid(86_400_000);
    let today = day(now);
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut out = Vec::new();
    for p in projects {
        let Some((common, main)) = repo_of(Path::new(&p.cwd)) else {
            out.push(json!({ "id": p.id, "name": p.name, "git": false }));
            continue;
        };
        if !seen.insert(common) {
            continue;
        }
        let trunk = trunk(&main);
        let cs = commits(&main, &trunk, since);
        let mut files: BTreeMap<String, (u64, u64, u64)> = BTreeMap::new();
        let mut daily: HashMap<i64, [u64; 5]> = HashMap::new();
        let (mut add, mut del, mut agent) = (0, 0, 0);
        for c in &cs {
            let d = daily.entry(day(c.at)).or_default();
            d[0] += 1;
            if c.agent {
                agent += 1;
                d[1] += 1;
            }
            for (f, a, r) in &c.files {
                add += a;
                del += r;
                d[2] += a;
                d[3] += r;
                d[4] += 1;
                let e = files.entry(f.clone()).or_default();
                e.0 += 1;
                e.1 += a;
                e.2 += r;
            }
        }
        let mut top: Vec<(&String, &(u64, u64, u64))> = files.iter().collect();
        top.sort_by_key(|(_, v)| std::cmp::Reverse((v.0, v.1 + v.2)));
        let trees: Vec<Value> = trees(&main)
            .into_iter()
            .filter(|t| !t.main)
            .map(|t| {
                let used = last_used(&t);
                let (stop, build) = inspect(&t, in_use);
                let build_bytes: u64 = build.iter().filter(|d| !d.is_symlink()).map(|d| size(d)).sum();
                let (state, why) = match stop {
                    Some(b) => b,
                    None if now.saturating_sub(used) < IDLE_DAYS * 86_400_000 => ("young".into(), String::new()),
                    None => ("free".into(), String::new()),
                };
                let bytes = if state == "gone" { 0 } else { size(&t.path) };
                json!({
                    "path": t.path, "branch": t.branch, "head": t.head.get(..8).unwrap_or(&t.head), "used": used, "bytes": bytes, "build": build_bytes,
                    "merged": t.branch.as_deref().map(|b| landed(&main, &trunk, b)), "state": state, "why": why,
                })
            })
            .collect();
        out.push(json!({
            "id": p.id, "name": p.name, "git": true, "repo": main, "trunk": trunk,
            "commits": cs.len(), "agent": agent, "files": files.len(), "add": add, "del": del,
            "daily": (0..days.min(30) as i64).rev().map(|b| daily.get(&(today - b)).copied().unwrap_or_default()).collect::<Vec<_>>(),
            "top": top.iter().take(8).map(|(f, v)| json!([f, v.0, v.1, v.2])).collect::<Vec<_>>(),
            "recent": cs.iter().take(COMMITS_MAX).map(|c| json!({
                "hash": c.hash.get(..8).unwrap_or(&c.hash), "at": c.at, "subject": c.subject, "agent": c.agent,
                "add": c.files.iter().map(|f| f.1).sum::<u64>(), "del": c.files.iter().map(|f| f.2).sum::<u64>(), "n": c.files.len(),
                "files": c.files.iter().take(FILES_MAX).map(|f| json!([f.0, f.1, f.2])).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
            "trees": trees,
        }));
    }
    json!({ "t": "git_report", "days": days, "projects": out })
}

/// Let a worktree go: checked again first (it must still be one of `repo`'s, not its main folder,
/// nothing stopping it); one with no branch gets one, so its commits stay; then its folder is
/// removed, never forced. Its branch stays.
pub fn release(repo: &str, path: &str, in_use: &[String]) -> Result<String, String> {
    let main = PathBuf::from(repo);
    let t = trees(&main).into_iter().find(|t| t.path == Path::new(path)).ok_or_else(|| crate::tr!("wt.err.notFound"))?;
    if t.main {
        return Err(crate::tr!("wt.err.main"));
    }
    if let Some((state, why)) = blocked(&t, in_use) {
        return Err(crate::tr!(&format!("wt.err.{state}"), why = why));
    }
    let branch = match &t.branch {
        Some(b) => b.clone(),
        None => {
            let b = format!("recursion/keep-{}", t.head.get(..8).unwrap_or(&t.head));
            git(&main, &["branch", &b, &t.head]).ok_or_else(|| crate::tr!("wt.err.branch"))?;
            b
        }
    };
    let out = Command::new("git").arg("-C").arg(&main).args(["worktree", "remove", path]).output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(branch)
}

/// Forget worktrees whose folder is gone.
pub fn prune(repo: &str) -> Result<(), String> {
    git(Path::new(repo), &["worktree", "prune"]).map(|_| ()).ok_or_else(|| "git worktree prune failed".into())
}

/// Mark a worktree as not to be touched (git's own lock), or unmark it.
pub fn lock(repo: &str, path: &str, on: bool) -> Result<(), String> {
    let args: Vec<&str> = if on { vec!["worktree", "lock", "--reason", "kept from the Dashboard", path] } else { vec!["worktree", "unlock", path] };
    git(Path::new(repo), &args).map(|_| ()).ok_or_else(|| format!("git worktree {} failed", if on { "lock" } else { "unlock" }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sh(dir: &Path, args: &[&str]) {
        let ok = Command::new("git").arg("-C").arg(dir).args(args).env("GIT_AUTHOR_NAME", "t").env("GIT_AUTHOR_EMAIL", "t@t").env("GIT_COMMITTER_NAME", "t").env("GIT_COMMITTER_EMAIL", "t@t").output().unwrap();
        assert!(ok.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&ok.stderr));
    }

    #[test]
    fn commits_are_counted_once_a_squashed_branch_not_again_and_a_worktree_goes_keeping_its_branch() {
        let root = std::env::temp_dir().join(format!("recursiond-gitstats-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let repo = root.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        sh(&repo, &["init", "-q", "-b", "main"]);
        std::fs::write(repo.join("a.txt"), "1\n").unwrap();
        sh(&repo, &["add", "."]);
        sh(&repo, &["commit", "-qm", "start"]);
        // Two commits on a branch, by an agent, then squashed into main.
        let wt = root.join("wt");
        sh(&repo, &["worktree", "add", "-q", "-b", "feat", wt.to_str().unwrap()]);
        std::fs::write(wt.join("b.txt"), "x\ny\n").unwrap();
        sh(&wt, &["add", "."]);
        sh(&wt, &["commit", "-qm", "b\n\nCo-Authored-By: Claude <noreply@anthropic.com>"]);
        std::fs::write(wt.join("c.txt"), "z\n").unwrap();
        sh(&wt, &["add", "."]);
        sh(&wt, &["commit", "-qm", "c"]);
        sh(&repo, &["merge", "-q", "--squash", "feat"]);
        sh(&repo, &["commit", "-qm", "feat squashed\n\nCo-Authored-By: Claude <noreply@anthropic.com>"]);

        let (_, main) = repo_of(&wt).unwrap();
        assert_eq!(main.canonicalize().unwrap(), repo.canonicalize().unwrap());
        assert!(landed(&main, "main", "feat"), "squashed counts as landed");
        let cs = commits(&main, "main", 0);
        assert_eq!(cs.iter().map(|c| c.subject.as_str()).collect::<Vec<_>>(), vec!["feat squashed", "start"]);
        assert!(cs[0].agent && !cs[1].agent);
        assert_eq!((cs[0].files.len(), cs[0].files.iter().map(|f| f.1).sum::<u64>()), (2, 3));

        // Untracked work stops it; a .env stops it; node_modules doesn't.
        std::fs::write(wt.join("new.txt"), "w").unwrap();
        assert_eq!(blocked(&trees(&main)[1], &[]).map(|b| b.0).as_deref(), Some("dirty"));
        std::fs::remove_file(wt.join("new.txt")).unwrap();
        std::fs::write(wt.join(".gitignore"), ".env\nnode_modules/\n").unwrap();
        sh(&wt, &["add", "."]);
        sh(&wt, &["commit", "-qm", "ignore"]);
        std::fs::create_dir_all(wt.join("node_modules")).unwrap();
        std::fs::write(wt.join("node_modules/x.js"), "x").unwrap();
        assert!(blocked(&trees(&main)[1], &[]).is_none());
        std::fs::write(wt.join(".env"), "SECRET=1").unwrap();
        assert_eq!(blocked(&trees(&main)[1], &[]).map(|b| b.0).as_deref(), Some("ignored"));
        std::fs::remove_file(wt.join(".env")).unwrap();
        // Build output is counted, and goes without the worktree going.
        let (_, build) = inspect(&trees(&main)[1], &[]);
        assert_eq!(build, vec![wt.join("node_modules")]);
        assert!(clean_build(main.to_str().unwrap(), trees(&main)[1].path.to_str().unwrap(), &[]).unwrap() > 0);
        assert!(!wt.join("node_modules").exists() && wt.exists());
        assert_eq!(blocked(&trees(&main)[1], &[wt.join("sub").to_string_lossy().to_string()]).map(|b| b.0).as_deref(), Some("use"));

        // Let go: the folder goes (node_modules with it), the branch stays.
        let kept = release(main.to_str().unwrap(), trees(&main)[1].path.to_str().unwrap(), &[]).unwrap();
        assert_eq!(kept, "feat");
        assert!(!wt.exists());
        assert!(git(&main, &["rev-parse", "--verify", "feat"]).is_some());
        let _ = std::fs::remove_dir_all(&root);
    }
}
