//! What an agent's commands changed (`sed -i`, a script, `git mv`): its CLI only tells of the
//! edits made with its own edit tools (`note_edit`, agents.rs), and many are made otherwise.
//!
//! Before a turn, what git finds changed in each worktree of the project's repo is kept as it is
//! (`Shot`); after it, git is asked again, and what differs was changed meanwhile: by the agent,
//! if the file was last written while one of its tools ran, and no other agent's command that ran
//! then has more to do with it. Not seen: files git ignores, and folders outside the repo.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Command;

/// At most this much text is kept of what was already changed before a turn.
const KEPT_MAX: usize = 64 << 20;
/// At most this many files a card has: more is a tool's doing, not to be read one by one.
const FILES_MAX: usize = 300;
/// A command is heard of a little before or after it runs.
const EARLY: u64 = 500;
const LATE: u64 = 1500;

fn git(dir: &Path, args: &[&str]) -> Option<Vec<u8>> {
    let out = Command::new("git").arg("-C").arg(dir).args(args).env("GIT_OPTIONAL_LOCKS", "0").output().ok()?;
    out.status.success().then_some(out.stdout)
}

/// A tool an agent ran: when, and what it was told.
#[derive(Clone)]
pub struct Ran {
    pub from: u64,
    pub to: u64,
    pub told: String,
    /// Where it runs unless told otherwise.
    pub dir: String,
}

struct Tree {
    head: String,
    /// Each file changed since the last commit or new, and its text (None: gone, or not text).
    dirty: HashMap<String, Option<String>>,
    /// Too much to keep all: what these were isn't known.
    unknown: BTreeSet<String>,
}

/// The project's worktrees as they were at a time.
pub struct Shot {
    at: u64,
    trees: HashMap<PathBuf, Tree>,
}

/// The worktrees of the repo `cwd` is in, each with its commit.
fn trees(cwd: &Path) -> Vec<(PathBuf, String)> {
    let out = git(cwd, &["worktree", "list", "--porcelain"]).unwrap_or_default();
    let mut all: Vec<(PathBuf, String)> = vec![];
    for l in String::from_utf8_lossy(&out).lines() {
        if let Some(p) = l.strip_prefix("worktree ") {
            all.push((p.into(), String::new()));
        } else if let (Some(h), Some(t)) = (l.strip_prefix("HEAD "), all.last_mut()) {
            t.1 = h.into();
        }
    }
    all.retain(|t| t.0.is_dir());
    all
}

/// What git finds changed or new in a worktree.
fn dirty(tree: &Path) -> Vec<String> {
    let out = git(tree, &["status", "--porcelain", "-z", "--no-renames", "--untracked-files=all", "--ignore-submodules"]).unwrap_or_default();
    // A repo of its own inside is named as a folder.
    out.split(|b| *b == 0).filter_map(|l| String::from_utf8(l.get(3..)?.to_vec()).ok()).filter(|p| !p.is_empty() && !p.ends_with('/')).collect()
}

/// `f` of each, several at once: a repo may have dozens of worktrees.
fn each<T: Sync, R: Send>(all: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let part = all.len().div_ceil(8).max(1);
    std::thread::scope(|s| {
        let hands: Vec<_> = all.chunks(part).map(|c| s.spawn(|| c.iter().map(&f).collect::<Vec<R>>())).collect();
        hands.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
    })
}

pub fn shot(cwd: &str, at: u64) -> Shot {
    let kept = std::sync::atomic::AtomicUsize::new(0);
    let all = trees(Path::new(cwd));
    let of = each(&all, |(tree, head)| {
        let mut t = Tree { head: head.clone(), dirty: HashMap::new(), unknown: BTreeSet::new() };
        for p in dirty(tree) {
            if kept.load(std::sync::atomic::Ordering::Relaxed) > KEPT_MAX {
                t.unknown.insert(p);
                continue;
            }
            let text = crate::changes::read(&tree.join(&p));
            kept.fetch_add(text.as_ref().map_or(0, String::len), std::sync::atomic::Ordering::Relaxed);
            t.dirty.insert(p, text);
        }
        t
    });
    Shot { at, trees: all.into_iter().map(|t| t.0).zip(of).collect() }
}

/// How much what was run has to do with a file: it names it, or the worktree it is in.
fn about(r: &Ran, tree: &Path, path: &str, trees: &[(PathBuf, String)]) -> u8 {
    // Whole names only: one may be part of another's, or of any word.
    let part = |c: char| c.is_alphanumeric() || c == '-' || c == '_' || c == '.';
    let name = path.rsplit('/').next().unwrap_or(path);
    if r.told.match_indices(name).any(|(i, m)| !r.told[..i].ends_with(part) && !r.told[i + m.len()..].starts_with(part)) {
        return 2;
    }
    // A worktree's folder may be named in a shorter way (`~/…`).
    let named = |t: &Path| {
        let n = t.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        !n.is_empty() && r.told.match_indices(&format!("/{n}")).any(|(i, m)| !r.told[i + m.len()..].starts_with(part))
    };
    let home = Path::new(&r.dir).starts_with(tree);
    (named(tree) || home && !trees.iter().any(|t| t.0 != tree && named(&t.0))) as u8
}

/// Whether a command names the project's folder itself, or climbs out of a worktree in it.
pub fn reaches(told: &str, root: &str) -> bool {
    let root = root.trim_end_matches('/');
    let short = dirs::home_dir().and_then(|h| Path::new(root).strip_prefix(h).ok().map(|p| format!("~/{}", p.display())));
    let named = |r: &str| told.match_indices(r).any(|(i, m)| !told[i + m.len()..].starts_with("/.recursion/worktrees/") && !told[i + m.len()..].starts_with(|c: char| c.is_alphanumeric() || c == '-' || c == '_'));
    !root.is_empty() && named(root) || short.is_some_and(|s| named(&s)) || told.contains("../..")
}

/// The files changed since `was` by who ran `mine`, each with its text of before; `others`: what
/// the other agents ran meanwhile.
pub fn since(was: &Shot, cwd: &str, mine: &[Ran], others: &[Ran]) -> BTreeMap<String, Option<String>> {
    if mine.is_empty() {
        return BTreeMap::new();
    }
    let now = trees(Path::new(cwd));
    let found = each(&now, |(tree, head)| {
        let old = was.trees.get(tree);
        let mut paths: BTreeSet<String> = dirty(tree).into_iter().collect();
        let mut base = old.map_or(head.clone(), |t| t.head.clone());
        if let Some(t) = old {
            paths.extend(t.dirty.keys().cloned());
        }
        if old.is_none_or(|t| t.head != *head) {
            // What was committed meanwhile, not what a pull or a checkout brought.
            let range = if old.is_some() { format!("{base}..{head}") } else { head.clone() };
            let out = git(tree, &["log", "--no-merges", "--no-renames", "--name-only", "--format=commit %H", &format!("--since=@{}", was.at / 1000), "-z", &range]).unwrap_or_default();
            let mut first = None;
            for l in String::from_utf8_lossy(&out).split(['\0', '\n']).filter(|l| !l.is_empty()) {
                match l.strip_prefix("commit ").filter(|h| h.len() >= 40 && h.bytes().all(|b| b.is_ascii_hexdigit())) {
                    Some(h) => first = Some(h.to_string()),
                    None => drop(paths.insert(l.into())),
                }
            }
            // A worktree made meanwhile began before its first commit of now.
            if let (None, Some(h)) = (old, first) {
                base = format!("{h}^");
            }
        }
        let mut out = vec![];
        for p in paths {
            let file = tree.join(&p);
            if old.is_some_and(|t| t.unknown.contains(&p)) {
                continue;
            }
            // When it was written, and when it was put there: moved or copied (`mv`, `cp -p`), it
            // keeps the time it was written.
            let times = std::fs::symlink_metadata(&file).ok().map(|m| [(m.mtime(), m.mtime_nsec()), (m.ctime(), m.ctime_nsec())].map(|(s, n)| (s * 1000 + n / 1_000_000).max(0) as u64));
            let near = |r: &&Ran| times.is_none_or(|t| t.iter().any(|w| (r.from.saturating_sub(EARLY)..=r.to + LATE).contains(w)));
            let rate = |all: &[Ran]| all.iter().filter(near).map(|r| about(r, tree, &p, &now)).max();
            // A file that is gone doesn't tell when: only by who had to do with it.
            let ok = match (rate(mine), rate(others)) {
                (Some(m), Some(o)) => m >= o,
                (Some(_), None) => true,
                (None, _) => false,
            };
            if !ok {
                continue;
            }
            let before = match old.and_then(|t| t.dirty.get(&p)) {
                Some(text) => text.clone(),
                None => git(tree, &["show", &format!("{base}:{p}")]).and_then(|b| String::from_utf8(b).ok()),
            };
            out.push((file.to_string_lossy().to_string(), before));
        }
        out
    });
    found.into_iter().flatten().filter(|(p, before)| crate::changes::read(Path::new(p)) != *before).take(FILES_MAX).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sh(dir: &Path, cmd: &str) {
        let ok = Command::new("bash").arg("-ec").arg(cmd).current_dir(dir).env("GIT_CONFIG_GLOBAL", "/dev/null").output().unwrap();
        assert!(ok.status.success(), "{cmd}: {}", String::from_utf8_lossy(&ok.stderr));
    }
    fn ran(told: &str, dir: &Path) -> Ran {
        Ran { from: crate::workspace::now_ms() - 200, to: crate::workspace::now_ms(), told: told.into(), dir: dir.to_string_lossy().to_string() }
    }
    fn repo(name: &str) -> PathBuf {
        let top = std::env::temp_dir().join(format!("recursiond-work-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&top);
        std::fs::create_dir_all(top.join("main")).unwrap();
        let top = top.canonicalize().unwrap();
        sh(&top.join("main"), "git init -q -b main; git config user.name t; git config user.email t@t; echo target > .gitignore; echo one > a; echo one > b; echo one > c; echo one > 'd é'; git add .; GIT_COMMITTER_DATE='2020-01-01T00:00:00Z' git commit -qm x; git worktree add -q ../side");
        top
    }
    /// The changes as (path from `top`, before).
    fn told(top: &Path, all: &BTreeMap<String, Option<String>>) -> Vec<(String, Option<String>)> {
        all.iter().map(|(p, b)| (Path::new(p).strip_prefix(top).unwrap().to_string_lossy().to_string(), b.clone())).collect()
    }
    fn one(p: &str, b: Option<&str>) -> (String, Option<String>) {
        (p.into(), b.map(String::from))
    }

    #[test]
    fn what_commands_changed_is_found_committed_or_not() {
        let top = repo("found");
        let main = top.join("main");
        // Changed before the turn, and left alone in it: not the turn's. `c` was, and is again.
        sh(&main, "echo mine >> b; echo two >> c; echo x > left");
        let s = shot(main.to_str().unwrap(), crate::workspace::now_ms());
        sh(&main, "sed -i.bak s/one/1/ a; rm a.bak; echo three >> c; rm 'd é'; mkdir target; echo x > target/x; printf '\\377\\376' > pic");
        sh(&top.join("side"), "echo side > a; echo new > n; git add .; git commit -qm y; echo more >> n");
        sh(&main, "git worktree add -q ../late; cd ../late; echo late > b; git commit -qam z");
        let all = since(&s, main.to_str().unwrap(), &[ran("python3 x.py", &main)], &[]);
        assert_eq!(told(&top, &all), [
            one("late/b", Some("one\n")),
            one("main/a", Some("one\n")),
            one("main/c", Some("one\ntwo\n")),
            one("main/d é", Some("one\n")),
            one("side/a", Some("one\n")),
            one("side/n", None),
        ]);
        // Nothing run, nothing changed by it: it was the human.
        assert!(since(&s, main.to_str().unwrap(), &[], &[]).is_empty());
        let _ = std::fs::remove_dir_all(&top);
    }

    #[test]
    fn what_a_pull_brings_and_what_was_written_at_another_time_is_not_the_agents() {
        let top = repo("pull");
        let main = top.join("main");
        sh(&top.join("side"), "echo theirs > a; GIT_COMMITTER_DATE='2020-01-02T00:00:00Z' git commit -qam old");
        let s = shot(main.to_str().unwrap(), crate::workspace::now_ms());
        sh(&main, "git merge -q --ff-only side; echo human > b");
        std::thread::sleep(std::time::Duration::from_millis(EARLY + 400));
        let from = crate::workspace::now_ms();
        // Moved, it keeps the time it was written: long before.
        sh(&main, "touch -t 202101010000 'd é'; mv 'd é' moved; echo agent > c");
        let all = since(&s, main.to_str().unwrap(), &[Ran { from, ..ran("make", &main) }], &[]);
        assert_eq!(told(&top, &all), [one("main/c", Some("one\n")), one("main/d é", Some("one\n")), one("main/moved", None)]);
        let _ = std::fs::remove_dir_all(&top);
    }

    #[test]
    fn of_two_at_work_a_file_is_whose_command_names_it_or_its_worktree() {
        let top = repo("two");
        let (main, side) = (top.join("main"), top.join("side"));
        let s = shot(main.to_str().unwrap(), crate::workspace::now_ms());
        sh(&main, "echo 2 > a; echo 2 > b");
        sh(&side, "echo 2 > c");
        let (a, b) = (ran("sed -i s/1/2/ a.rs a", &main), ran(&format!("cd {} && make", side.display()), &main));
        let cwd = main.to_str().unwrap();
        assert_eq!(told(&top, &since(&s, cwd, &[a.clone()], &[b.clone()])), [one("main/a", Some("one\n")), one("main/b", Some("one\n"))]);
        assert_eq!(told(&top, &since(&s, cwd, &[b], &[a])), [one("side/c", Some("one\n"))]);
        let _ = std::fs::remove_dir_all(&top);
    }

    /// How long it takes in a repo of one's own: `REPO=~/src/x cargo test work::tests::took -- --ignored --nocapture`.
    #[test]
    #[ignore = "a look at the time it takes"]
    fn took() {
        let cwd = std::env::var("REPO").unwrap();
        for _ in 0..3 {
            let t = std::time::Instant::now();
            let s = shot(&cwd, crate::workspace::now_ms());
            let before = t.elapsed();
            let t = std::time::Instant::now();
            let n = since(&s, &cwd, &[ran("make", Path::new(&cwd))], &[]).len();
            println!("{} worktrees: before {before:?}, after {:?}, {n} files", s.trees.len(), t.elapsed());
        }
    }

    #[test]
    fn a_folder_without_git_has_none() {
        let top = std::env::temp_dir().join(format!("recursiond-work-none-{}", std::process::id()));
        std::fs::create_dir_all(&top).unwrap();
        let s = shot(top.to_str().unwrap(), 0);
        std::fs::write(top.join("a"), "x").unwrap();
        assert!(since(&s, top.to_str().unwrap(), &[ran("x a", &top)], &[]).is_empty());
        let _ = std::fs::remove_dir_all(&top);
    }
}
