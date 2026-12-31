//! Holding an agent to the files it was given: its whole process, and all it starts, runs in the
//! system's own sandbox (`sandbox-exec` on macOS, bubblewrap on Linux), which refuses its writes
//! anywhere else in the project, whatever does the writing. What may be written is settled when it
//! starts; who holds what is `holds.rs`.
//!
//! It is there against mistakes, not against an agent that looks for a way around: all else of the
//! system (the user's services, their keyring, Docker) is as it is outside. Kept from those, `gh`
//! asked the human for passwords and ssh didn't run.

#[cfg(target_os = "linux")]
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::process::Command;

/// What an agent may write of its project. Paths are from the project's folder, `/` between
/// their parts; "" is all of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Hold {
    /// Only these; with none it only reads.
    Only(Vec<String>),
    /// Everything but these, which others hold.
    Rest(Vec<String>),
}

fn within(a: &str, b: &str) -> bool {
    b.is_empty() || a == b || a.strip_prefix(b).is_some_and(|r| r.starts_with('/'))
}

fn overlap(a: &str, b: &str) -> bool {
    within(a, b) || within(b, a)
}

impl Hold {
    /// Whether two can write one same file.
    pub fn meets(&self, other: &Hold) -> bool {
        match (self, other) {
            (Hold::Only(a), Hold::Only(b)) => a.iter().any(|x| b.iter().any(|y| overlap(x, y))),
            (Hold::Only(a), Hold::Rest(but)) | (Hold::Rest(but), Hold::Only(a)) => a.iter().any(|x| !but.iter().any(|b| within(x, b))),
            (Hold::Rest(_), Hold::Rest(_)) => true,
        }
    }

    /// Whether nothing is kept from it.
    pub fn free(&self) -> bool {
        matches!(self, Hold::Rest(but) if but.is_empty())
    }

    /// Whether all of `path` may be written.
    pub fn has(&self, path: &str) -> bool {
        match self {
            Hold::Only(a) => a.iter().any(|x| within(path, x)),
            Hold::Rest(but) => !but.iter().any(|b| overlap(path, b)),
        }
    }
}

/// What an agent calls a file or folder of the project, as a path of ours: its true name (a link
/// followed, the case it has on disk). A folder not there yet is made, for the sandbox to open.
/// On Linux a file is its whole folder: there a single file can't be replaced, only written over,
/// and editors replace.
pub fn path_of(project: &Path, said: &str) -> Result<String, String> {
    let project = project.canonicalize().map_err(|e| e.to_string())?;
    let mut s = said.trim();
    let folder = s.ends_with('/') || s.ends_with("/*");
    while let Some(r) = s.strip_suffix("/**").or_else(|| s.strip_suffix("/*")).or_else(|| s.strip_suffix('/')) {
        s = r;
    }
    if matches!(s, "" | "." | "*" | "**") && !said.trim().is_empty() && !said.trim().starts_with('/') {
        return Ok(String::new());
    }
    let bad = |why: &str| Err(format!("`{said}`: {why}. Name a folder or file of the project, from its folder: `src/cart/`."));
    if s.is_empty() || s.contains(['*', '?', '\0', '\n', '"', '\\']) {
        return bad("not a path");
    }
    let full = project.join(s);
    if full.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
        return bad("`..` isn't taken");
    }
    // The nearest part of it that is there, by its true name, and what is to come after.
    let (mut there, mut rest) = (full.clone(), vec![]);
    while !there.exists() {
        // A link to nowhere would be followed once it leads somewhere.
        let Some(name) = there.file_name().filter(|_| there.symlink_metadata().is_err()) else { return bad("not a path") };
        rest.insert(0, name.to_os_string());
        there.pop();
    }
    let mut full = there.canonicalize().map_err(|e| e.to_string())?;
    if !full.starts_with(&project) {
        return bad("outside the project");
    }
    full.extend(&rest);
    let own = full.strip_prefix(&project).unwrap_or(Path::new(""));
    if own.components().next().is_some_and(|c| c.as_os_str() == ".git" || c.as_os_str() == ".recursion") {
        return bad("not one to hand out");
    }
    let is_file = full.is_file() || !full.exists() && !folder && full.extension().is_some();
    let dir = if is_file { full.parent().unwrap_or(&project).to_path_buf() } else { full.clone() };
    std::fs::create_dir_all(&dir).map_err(|e| format!("`{said}`: {e}"))?;
    let full = if is_file && cfg!(target_os = "linux") { dir } else { full };
    full.strip_prefix(&project).ok().and_then(|p| p.to_str()).map(str::to_string).ok_or_else(|| format!("`{said}`: not a path"))
}

/// The folder an agent is given for what was said, where that is a single file and so more than was
/// said (Linux: `path_of`).
pub fn widened(project: &Path, said: &str) -> Option<String> {
    let got = path_of(project, said).ok().filter(|_| cfg!(target_os = "linux"))?;
    let full = project.join(said.trim());
    let file = full.is_file() || !full.exists() && !said.trim().ends_with(['/', '*']) && full.extension().is_some();
    file.then_some(got)
}

/// Those that aren't inside another of them, each once.
pub fn tidy(mut paths: Vec<String>) -> Vec<String> {
    paths.sort();
    paths.dedup();
    let all = paths.clone();
    paths.retain(|p| !all.iter().any(|o| o != p && within(p, o)));
    paths
}

/// Folders builds and tests write in, when git ignores them: nobody's work is in them, so everyone
/// may write there, and an agent that only reads can still run the tests.
const OUTPUT: &[&str] = &["target", "dist", "build", "out", "coverage", ".next", ".nuxt", ".turbo", ".cache", ".vite", ".gradle", ".pytest_cache", ".mypy_cache", ".ruff_cache", "__pycache__", "node_modules/.cache", "node_modules/.vite", "node_modules/.vite-temp"];

pub async fn outputs(project: &Path, path: &str) -> Vec<String> {
    let run = Command::new("git").args(["ls-files", "-o", "-i", "--exclude-standard", "--directory", "-z"]).current_dir(project).env("PATH", path).kill_on_drop(true).stdin(std::process::Stdio::null()).output();
    let Ok(Ok(out)) = tokio::time::timeout(Duration::from_secs(5), run).await else { return vec![] };
    let mut found = vec![];
    for dir in String::from_utf8_lossy(&out.stdout).split('\0').filter_map(|d| d.strip_suffix('/')) {
        for o in OUTPUT {
            let p = match o.strip_prefix("node_modules/") {
                Some(sub) if within(dir, "node_modules") || dir.ends_with("/node_modules") => format!("{dir}/{sub}"),
                None if dir == *o || dir.ends_with(&format!("/{o}")) => dir.to_string(),
                _ => continue,
            };
            // A link would open what it leads to.
            if project.join(&p).symlink_metadata().is_ok_and(|m| m.is_dir()) && project.join(&p).canonicalize().is_ok_and(|c| c.starts_with(project)) {
                found.push(p);
            }
        }
    }
    found.truncate(200);
    found
}

/// Why agents can't be held to files here, if they can't: looked at once (again only while it can't).
pub fn unable(project: &Path) -> Option<String> {
    let keeps = |d: &Path| d.canonicalize().is_ok_and(|d| d.starts_with(project));
    if dirs::home_dir().is_some_and(|h| keeps(&h)) || keeps(&crate::home()) {
        return Some("the chat's folder has the agents' own files in it".into());
    }
    static ABLE: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    if ABLE.get().is_some() {
        return None;
    }
    let (bin, args): (&str, &[&str]) = if cfg!(target_os = "macos") {
        ("/usr/bin/sandbox-exec", &["-p", "(version 1)(allow default)", "/usr/bin/true"])
    } else if cfg!(target_os = "linux") {
        ("bwrap", &["--dev-bind", "/", "/", "--unshare-pid", "--proc", "/proc", "true"])
    } else {
        return Some("this system has no sandbox Recursion can use".into());
    };
    match std::process::Command::new(bin).args(args).stdin(std::process::Stdio::null()).output() {
        Ok(o) if o.status.success() => {
            let _ = ABLE.set(());
            None
        }
        Ok(o) => Some(format!("{bin}: {}", String::from_utf8_lossy(&o.stderr).trim().chars().take(200).collect::<String>())),
        Err(_) if cfg!(target_os = "linux") => Some("bubblewrap (`bwrap`) isn't installed".into()),
        Err(e) => Some(format!("{bin}: {e}")),
    }
}

/// Where the files an agent's sandbox is started with are: one place for each agent, written over
/// when it is started again.
pub fn mark(panel: &str, member: &str) -> PathBuf {
    let dir = if cfg!(test) { std::env::temp_dir().join("recursiond-test-box") } else { crate::home().join("run").join("box") };
    let _ = std::fs::create_dir_all(&dir);
    dir.canonicalize().unwrap_or(dir).join(format!("{panel}-{member}"))
}

/// The folders above `path`, up to and with `top` (or all the way): renaming one would give what
/// is in it another path.
fn above(path: &Path, top: Option<&Path>) -> Vec<PathBuf> {
    path.ancestors().skip(1).take_while(|a| a.parent().is_some() && top.is_none_or(|t| a.starts_with(t))).map(Path::to_path_buf).collect()
}

/// Of the command, one that runs it held to `hold`.
pub fn wrap(cmd: Command, project: &Path, hold: &Hold, open: &[String], mark: &Path) -> Result<Command, String> {
    let project = project.canonicalize().map_err(|e| e.to_string())?;
    let std = cmd.as_std();
    let mut out = around(&project, hold, open, mark)?;
    out.arg(std.get_program()).args(std.get_args());
    for (k, v) in std.get_envs() {
        match v {
            Some(v) => out.env(k, v),
            None => out.env_remove(k),
        };
    }
    if let Some(d) = std.get_current_dir() {
        out.current_dir(d);
    }
    Ok(out)
}

#[cfg(target_os = "macos")]
fn around(project: &Path, hold: &Hold, open: &[String], mark: &Path) -> Result<Command, String> {
    let file = mark.with_extension("sb");
    std::fs::write(&file, rules(project, hold, open)).map_err(|e| e.to_string())?;
    let mut c = Command::new("/usr/bin/sandbox-exec");
    c.arg("-f").arg(&file);
    Ok(c)
}

/// The sandbox's rules: of those that fit, the last counts.
#[cfg(target_os = "macos")]
fn rules(project: &Path, hold: &Hold, open: &[String]) -> String {
    let text = |p: &Path| format!("\"{}\"", p.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\""));
    let at = |p: &str| if p.is_empty() { project.to_path_buf() } else { project.join(p) };
    let mut r = "(version 1)\n(allow default)\n".to_string();
    // Programs with rights of their own can't be started in a sandbox: these two only look.
    r.push_str("(allow process-exec (with no-sandbox) (literal \"/bin/ps\") (literal \"/usr/bin/top\"))\n");
    let still = |r: &mut String, dirs: Vec<PathBuf>| dirs.iter().for_each(|d| r.push_str(&format!("(deny file-write-unlink file-write-create (literal {}))\n", text(d))));
    still(&mut r, above(project, None));
    match hold {
        Hold::Only(mine) => {
            r.push_str(&format!("(deny file-write* (subpath {}))\n", text(project)));
            for p in mine {
                let p = at(p);
                if p.is_file() || !p.exists() {
                    // Editors write beside it first, then put that in its place.
                    let (dir, name) = (p.parent().unwrap_or(project), p.file_name().unwrap_or_default().to_string_lossy().to_string());
                    let (dir, name) = (plain(&dir.to_string_lossy()), plain(&name));
                    r.push_str(&format!("(allow file-write* (literal {}) (regex #\"^{dir}/{name}\\.tmp\\.[^/]*$\") (regex #\"^{dir}/\\.![0-9]+!{name}$\"))\n", text(&p)));
                } else {
                    r.push_str(&format!("(allow file-write* (subpath {}))\n", text(&p)));
                }
            }
        }
        Hold::Rest(but) => {
            for p in but {
                still(&mut r, above(&at(p), Some(project)));
                r.push_str(&format!("(deny file-write* (subpath {}))\n", text(&at(p))));
            }
        }
    }
    open.iter().for_each(|o| r.push_str(&format!("(allow file-write* (subpath {}))\n", text(&at(o)))));
    r
}

/// Words as a regular expression that means just them.
#[cfg(target_os = "macos")]
fn plain(s: &str) -> String {
    s.chars().flat_map(|c| if c.is_ascii() && !c.is_ascii_alphanumeric() && !matches!(c, '/' | '_' | '-' | ' ') { vec!['[', c, ']'] } else { vec![c] }).collect::<String>().replace("[^]", "\\^")
}

/// The files an ssh config says to read as well (`Include`), as written there.
#[cfg(any(target_os = "linux", test))]
fn includes(config: &str) -> Vec<String> {
    let mut out = vec![];
    for line in config.lines().map(str::trim) {
        let Some((word, rest)) = line.split_once(|c: char| c.is_whitespace() || c == '=') else { continue };
        if !word.eq_ignore_ascii_case("include") {
            continue;
        }
        let mut rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '=');
        while !rest.is_empty() && !rest.starts_with('#') {
            let (one, then) = match rest.chars().next().filter(|c| matches!(c, '"' | '\'')) {
                Some(q) => rest[1..].split_once(q).unwrap_or((&rest[1..], "")),
                None => rest.split_once(char::is_whitespace).unwrap_or((rest, "")),
            };
            out.push(one.to_string());
            rest = then.trim_start();
        }
    }
    out
}

/// The files `pattern` fits, as ssh itself finds them.
#[cfg(target_os = "linux")]
fn fitting(pattern: &Path) -> Vec<PathBuf> {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    let Ok(p) = std::ffi::CString::new(pattern.as_os_str().as_bytes()) else { return vec![] };
    unsafe {
        let mut g: libc::glob_t = std::mem::zeroed();
        let found = libc::glob(p.as_ptr(), 0, None, &mut g) == 0;
        let n = if found { g.gl_pathc as usize } else { 0 };
        let out = (0..n).map(|i| std::ffi::OsString::from_vec(std::ffi::CStr::from_ptr(*g.gl_pathv.add(i)).to_bytes().to_vec()).into()).collect();
        libc::globfree(&mut g);
        out
    }
}

/// How much of ssh's config is looked through as an agent starts: no one's is near it, and an
/// `Include` that takes in a folder of something else must not hold the start up.
#[cfg(target_os = "linux")]
const SSH_FILES: usize = 200;
#[cfg(target_os = "linux")]
const SSH_BYTES: u64 = 1 << 20;

/// The ssh config files that are root's and that ssh reads only if they are root's or the user's
/// own, with what is in them: all but `/etc/ssh/ssh_config` itself. In the sandbox root's files are
/// `nobody`'s, so ssh would refuse them, and with them to run at all.
#[cfg(target_os = "linux")]
fn ssh_configs() -> Vec<(PathBuf, Vec<u8>)> {
    let home = dirs::home_dir().unwrap_or_default();
    ssh_configs_of(vec![(PathBuf::from("/etc/ssh/ssh_config"), PathBuf::from("/etc/ssh")), (home.join(".ssh/config"), home.join(".ssh"))], &home, 0)
}

/// Those of `whose`, from these files on (each with the folder its `Include`s are from).
#[cfg(target_os = "linux")]
fn ssh_configs_of(from: Vec<(PathBuf, PathBuf)>, home: &Path, whose: u32) -> Vec<(PathBuf, Vec<u8>)> {
    use std::io::Read;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let mut todo = std::collections::VecDeque::from(from);
    let (mut seen, mut out, mut room) = (HashSet::new(), vec![], SSH_BYTES);
    while let Some((file, base)) = todo.pop_front() {
        // (Where it really is: the one a link leads to is what gets covered.)
        let Ok(real) = file.canonicalize() else { continue };
        if seen.contains(&real) {
            continue;
        }
        if seen.len() == SSH_FILES {
            tracing::warn!("more than {SSH_FILES} ssh configs: the rest are left as they are");
            break;
        }
        seen.insert(real.clone());
        // (Not held up by a pipe, nor by a device: only what is a file is read.)
        let Ok(f) = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(&real) else { continue };
        let Some(is) = f.metadata().ok().filter(|m| m.is_file()) else { continue };
        let mut text = vec![];
        if f.take(room + 1).read_to_end(&mut text).is_err() {
            continue;
        }
        if text.len() as u64 > room {
            tracing::warn!("{}: too much for an ssh config: left as it is", real.display());
            continue;
        }
        room -= text.len() as u64;
        for i in includes(&String::from_utf8_lossy(&text)) {
            let at = i.strip_prefix("~/").map_or_else(|| base.join(&i), |i| home.join(i));
            todo.extend(fitting(&at).into_iter().take(SSH_FILES).map(|f| (f, base.clone())));
        }
        // Another user's stays refused, as outside; so does one that others may write.
        if is.uid() == whose && is.mode() & 0o022 == 0 && real != Path::new("/etc/ssh/ssh_config") {
            out.push((real, text));
        }
    }
    out
}

#[cfg(target_os = "linux")]
fn around(project: &Path, hold: &Hold, open: &[String], mark: &Path) -> Result<Command, String> {
    let at = |p: &str| if p.is_empty() { project.to_path_buf() } else { project.join(p) };
    let mut c = Command::new("bwrap");
    c.args(["--dev-bind", "/", "/"]);
    // Mounted on itself, a folder can't be renamed from in there.
    let mut mount = |how: &str, p: &Path| drop(c.arg(how).arg(p).arg(p));
    above(project, None).iter().rev().for_each(|d| mount("--bind", d));
    match hold {
        Hold::Only(mine) => {
            mount("--ro-bind", project);
            mine.iter().for_each(|p| mount("--bind", &at(p)));
        }
        Hold::Rest(but) => {
            mount("--bind", project);
            for p in but {
                above(&at(p), Some(project)).iter().rev().filter(|d| *d != project).for_each(|d| mount("--bind", d));
            }
            but.iter().for_each(|p| mount("--ro-bind", &at(p)));
        }
    }
    open.iter().for_each(|o| mount("--bind", &at(o)));
    // Copies, which are the user's own, over root's ssh configs (`ssh_configs`). One that can't be
    // copied is left as it is: no reason not to start the agent.
    let copies = mark.with_extension("ssh");
    for (i, (real, text)) in ssh_configs().into_iter().enumerate() {
        let copy = copies.join(i.to_string());
        match std::fs::create_dir_all(&copies).and_then(|_| std::fs::write(&copy, text)) {
            Ok(()) => drop(c.arg("--ro-bind").arg(copy).arg(real)),
            Err(e) => tracing::warn!("{}: {e}", real.display()),
        }
    }
    // All it starts ends with it.
    c.args(["--unshare-pid", "--proc", "/proc", "--"]);
    Ok(c)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn around(_: &Path, _: &Hold, _: &[String], _: &Path) -> Result<Command, String> {
    Err("no sandbox here".into())
}

/// What was started in the sandbox that is `pid` (bubblewrap), held on to: ended with it, or it
/// would go on without it. None of it is looked for by number once `pid` is gone.
#[cfg(target_os = "linux")]
pub fn inside(pid: i32) -> Vec<(i32, std::os::fd::OwnedFd)> {
    if std::fs::read_to_string(format!("/proc/{pid}/comm")).is_ok_and(|c| c.trim() != "bwrap") {
        return vec![];
    }
    children(pid)
}

/// Asks the agent in there (and what lost its parent to the sandbox's first process) to end by
/// itself. The first process takes no signal but the one that ends it. False: nobody to ask.
#[cfg(target_os = "linux")]
pub fn ask(those: &[(i32, std::os::fd::OwnedFd)]) -> bool {
    let all: Vec<_> = those.iter().flat_map(|(pid, _)| children(*pid)).collect();
    all.iter().for_each(|(_, fd)| signal(fd, libc::SIGTERM));
    !all.is_empty()
}

#[cfg(target_os = "linux")]
fn signal(fd: &std::os::fd::OwnedFd, sig: i32) {
    use std::os::fd::AsRawFd;
    unsafe { libc::syscall(libc::SYS_pidfd_send_signal, fd.as_raw_fd(), sig, std::ptr::null::<libc::siginfo_t>(), 0) };
}

#[cfg(target_os = "linux")]
fn children(pid: i32) -> Vec<(i32, std::os::fd::OwnedFd)> {
    use std::os::fd::{FromRawFd, OwnedFd};
    let stat = |p: &str| std::fs::read(format!("/proc/{p}/stat")).map(|s| String::from_utf8_lossy(&s).into_owned()).unwrap_or_default();
    // After the name, which may have anything in it: state, parent.
    let parent = |p: &str| stat(p).rsplit_once(')').and_then(|(_, r)| r.split_whitespace().nth(1)?.parse::<i32>().ok());
    let Ok(all) = std::fs::read_dir("/proc") else { return vec![] };
    all.filter_map(|e| {
        let name = e.ok()?.file_name().to_str()?.to_string();
        let n: i32 = name.parse().ok()?;
        if parent(&name) != Some(pid) {
            return None;
        }
        let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, n, 0) };
        let fd = (fd >= 0).then(|| unsafe { OwnedFd::from_raw_fd(fd as i32) })?;
        // (Looked at again: the number can't have become another's in between.)
        (parent(&name) == Some(pid)).then_some((n, fd))
    }).collect()
}

/// Ends those: the kernel ends all else that is in the sandbox with its first.
#[cfg(target_os = "linux")]
pub fn end(those: Vec<(i32, std::os::fd::OwnedFd)>) {
    those.iter().for_each(|(_, fd)| signal(fd, libc::SIGKILL));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn only(p: &[&str]) -> Hold {
        Hold::Only(p.iter().map(|s| s.to_string()).collect())
    }
    fn rest(p: &[&str]) -> Hold {
        Hold::Rest(p.iter().map(|s| s.to_string()).collect())
    }

    #[test]
    fn two_that_can_write_one_file_meet() {
        assert!(only(&["src"]).meets(&only(&["src/cart"])) && only(&["src/cart"]).meets(&only(&["src"])));
        assert!(!only(&["src/cart"]).meets(&only(&["src/cart2", "src/api"])) && !only(&[]).meets(&only(&["src"])));
        assert!(only(&[""]).meets(&only(&["a"])));
        assert!(rest(&[]).meets(&only(&["a"])) && !rest(&["a"]).meets(&only(&["a/b"])) && rest(&["a/b"]).meets(&only(&["a"])));
        assert!(rest(&["a"]).meets(&rest(&["b"])) && !rest(&[]).meets(&only(&[])));
        assert!(rest(&["a/b"]).has("a/c") && !rest(&["a/b"]).has("a") && !rest(&["a/b"]).has("a/b/c"));
        assert_eq!(tidy(vec!["b/c".into(), "a".into(), "b".into(), "a".into(), "b2".into()]), ["a", "b", "b2"]);
    }

    struct Place(PathBuf);
    impl Place {
        fn new(name: &str) -> Place {
            let top = std::env::temp_dir().canonicalize().unwrap().join(format!("rq-box {name}+{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&top);
            for d in ["p/src/cart", "p/lib", "p/target"] {
                std::fs::create_dir_all(top.join(d)).unwrap();
            }
            for f in ["src/cart/cart.js", "src/price.js", "lib/a.js", "target/o"] {
                std::fs::write(top.join("p").join(f), "keep").unwrap();
            }
            Place(top)
        }
        fn project(&self) -> PathBuf {
            self.0.join("p")
        }
        fn read(&self, f: &str) -> String {
            std::fs::read_to_string(self.project().join(f)).unwrap_or("gone".into())
        }
        async fn run(&self, hold: &Hold, sh: &str) -> bool {
            let mut c = Command::new("/bin/sh");
            c.args(["-c", sh]).current_dir(self.project());
            let mut c = wrap(c, &self.project(), hold, &["target".into()], &self.mark()).unwrap();
            c.stderr(std::process::Stdio::null()).stdout(std::process::Stdio::null()).status().await.unwrap().success()
        }
        fn mark(&self) -> PathBuf {
            mark("t", &self.0.file_name().unwrap().to_string_lossy())
        }
    }
    impl Drop for Place {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn here(name: &str) -> Option<Place> {
        let p = Place::new(name);
        match unable(&p.project()) {
            None => Some(p),
            // A machine that can't (a build box without bubblewrap) says so, and fails where the
            // sandbox is what is to be tested.
            Some(why) => {
                eprintln!("not run: {why}");
                let must = std::env::var_os("RECURSION_BOX_MUST").is_some();
                assert!(!must && !cfg!(target_os = "macos"), "{why}");
                None
            }
        }
    }

    #[tokio::test]
    async fn an_agent_writes_what_it_holds_and_nothing_else() {
        let Some(p) = here("only") else { return };
        let cart = only(&["src/cart"]);
        for ok in ["echo a >> src/cart/cart.js", "echo n > src/cart/n && mv src/cart/n src/cart/cart.js", "mkdir src/cart/d && rm -r src/cart/d", "cat src/price.js lib/a.js", "echo o > target/x", "echo t > \"$(mktemp)\""] {
            assert!(p.run(&cart, ok).await, "{ok}");
        }
        assert_eq!(p.read("src/cart/cart.js"), "n\n");
        let top = p.0.display().to_string();
        for no in [
            "echo x >> src/price.js".to_string(),
            "echo x > new.js".into(),
            "rm -f src/price.js".into(),
            "mv src/price.js src/cart/".into(),
            "ln -s ../price.js src/cart/s && echo x > src/cart/s".into(),
            "ln src/price.js src/cart/h && echo x > src/cart/h".into(),
            "mv src s2".into(),
            format!("mv '{top}/p' '{top}/p2'"),
            format!("mv '{top}' '{top}2' && echo x > '{top}2/p/src/price.js'; mv '{top}2' '{top}'"),
        ] {
            p.run(&cart, &no).await;
            assert_eq!((p.read("src/price.js"), p.read("lib/a.js"), p.project().join("new.js").exists()), ("keep".into(), "keep".into(), false), "{no}");
        }
        assert!(!p.run(&only(&[]), "echo x > src/cart/cart.js").await && p.run(&only(&[]), "cat src/cart/cart.js && echo > target/y").await);
        assert!(p.run(&only(&[""]), "echo x > new.js").await);
    }

    #[test]
    fn what_an_ssh_config_includes_is_found() {
        assert_eq!(includes("Include 'a b' c"), ["a b", "c"]);
        let c = "# Include no\nHost x\n  include a.conf \"b c/*.conf\" ~/d # not this\nInclude=/e\nInclude = /f\nIncluded no\nInclude\n";
        assert_eq!(includes(c), ["a.conf", "b c/*.conf", "~/d", "/e", "/f"]);
    }

    /// ssh refuses a config that is neither root's nor the user's, and in there root's are nobody's:
    /// no agent of a chat with a master could reach GitHub (2.1.12).
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn ssh_runs_as_it_does_outside() {
        let Some(p) = here("ssh") else { return };
        let ssh = "ssh -G github.com > target/";
        if !std::process::Command::new("sh").args(["-c", &format!("{ssh}out")]).current_dir(p.project()).status().unwrap().success() {
            return eprintln!("not run: no ssh that works here");
        }
        for h in [only(&[]), only(&["src"]), rest(&["src"]), rest(&[])] {
            assert!(p.run(&h, &format!("{ssh}in 2> target/err")).await, "{h:?}: {}", p.read("target/err"));
            assert_eq!(p.read("target/in"), p.read("target/out"), "{h:?}");
        }
        assert!(ssh_configs().is_empty() || p.mark().with_extension("ssh").is_dir());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn ssh_configs_are_looked_through_only_so_far() {
        use std::os::unix::fs::PermissionsExt;
        let p = Place::new("sshconf");
        let me = unsafe { libc::getuid() };
        let of = |main: &str| {
            std::fs::write(p.0.join("main"), main).unwrap();
            ssh_configs_of(vec![(p.0.join("main"), p.0.clone())], &p.0, me).into_iter().map(|(f, _)| f.strip_prefix(&p.0).unwrap().display().to_string()).collect::<Vec<_>>()
        };
        // Round in a circle, through a link, into a pipe.
        std::fs::write(p.0.join("a"), "Include main a l").unwrap();
        std::fs::write(p.0.join("real"), "Host x").unwrap();
        std::os::unix::fs::symlink("real", p.0.join("l")).unwrap();
        assert!(std::process::Command::new("mkfifo").arg(p.0.join("pipe")).status().unwrap().success());
        assert_eq!(of("Include a pipe gone"), ["main", "a", "real"]);
        // One others may write is refused outside too.
        std::fs::set_permissions(p.0.join("real"), std::fs::Permissions::from_mode(0o666)).unwrap();
        assert_eq!(of("Include a"), ["main", "a"]);
        // One too big is passed over, the next still read; all of a big folder isn't.
        std::fs::write(p.0.join("big"), vec![b'#'; SSH_BYTES as usize + 1]).unwrap();
        assert_eq!(of("Include big a"), ["main", "a"]);
        std::fs::create_dir(p.0.join("many")).unwrap();
        (0..SSH_FILES + 50).for_each(|i| std::fs::write(p.0.join(format!("many/{i}")), "").unwrap());
        assert_eq!(of("Include many/*").len(), SSH_FILES);
    }

    /// All but the project is as outside: the user's services, and with them their keyring.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn what_isnt_the_projects_is_as_outside() {
        let Some(p) = here("outside") else { return };
        let look = "{ echo \"$DBUS_SESSION_BUS_ADDRESS\"; ls /run/user/$(id -u) | sort; ls -d /run/docker.sock; }";
        assert!(std::process::Command::new("sh").args(["-c", &format!("{look} > target/out 2>&1; true")]).current_dir(p.project()).status().unwrap().success());
        for h in [only(&[]), only(&["src"]), rest(&["src"])] {
            assert!(p.run(&h, &format!("{look} > target/in 2>&1; true")).await, "{h:?}");
            assert_eq!(p.read("target/in"), p.read("target/out"), "{h:?}");
        }
    }

    /// (Ends only what is in the sandbox it starts itself.)
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn what_is_in_a_sandbox_ends_with_it() {
        let Some(p) = here("end") else { return };
        let mut c = Command::new("/bin/sh");
        c.args(["-c", "(while true; do date +%N > target/beat; sleep 0.05; done) & sleep 20"]).current_dir(p.project());
        let mut child = wrap(c, &p.project(), &only(&[]), &["target".into()], &p.mark()).unwrap().kill_on_drop(true).spawn().unwrap();
        tokio::time::sleep(Duration::from_millis(400)).await;
        let those = inside(child.id().unwrap() as i32);
        assert_eq!(those.len(), 1);
        child.kill().await.unwrap();
        end(those);
        tokio::time::sleep(Duration::from_millis(200)).await;
        let last = p.read("target/beat");
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(last != "gone" && p.read("target/beat") == last);
        assert!(inside(std::process::id() as i32).is_empty(), "what is no sandbox is let be");
        // Asked, it has the time to wind up, as outside of one.
        let mut c = Command::new("/bin/bash");
        c.args(["-c", "trap 'sleep 0.3; echo saved > target/saved; exit' TERM; echo > target/up; while true; do sleep 0.05; done"]).current_dir(p.project());
        let mut child = wrap(c, &p.project(), &only(&[]), &["target".into()], &p.mark()).unwrap().kill_on_drop(true).spawn().unwrap();
        for _ in 0..100 {
            if p.read("target/up") != "gone" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(ask(&inside(child.id().unwrap() as i32)));
        assert!(tokio::time::timeout(Duration::from_secs(5), child.wait()).await.is_ok());
        assert_eq!(p.read("target/saved").trim(), "saved");
    }

    #[tokio::test]
    async fn the_rest_is_all_but_what_others_hold() {
        let Some(p) = here("rest") else { return };
        let but = rest(&["src/cart"]);
        assert!(p.run(&but, "echo a > src/price.js && echo a > new.js && mkdir src/x && mv lib lib2 && mv lib2 lib").await);
        for no in ["echo x > src/cart/cart.js", "rm -rf src/cart", "mv src/cart c2", "mv src s2 && echo x > s2/cart/cart.js"] {
            assert!(!p.run(&but, no).await, "{no}");
            assert_eq!(p.read("src/cart/cart.js"), "keep", "{no}");
        }
        assert!(p.run(&rest(&[]), "echo a > src/cart/cart.js").await);
    }

    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn a_single_file_can_be_replaced_as_editors_do() {
        let Some(p) = here("file (1)") else { return };
        let one = only(&["src/price.js", "src/new[1].js"]);
        assert!(p.run(&one, "echo t > src/price.js.tmp.12.ab && mv src/price.js.tmp.12.ab src/price.js && sed -i '' s/t/u/ src/price.js && echo n > 'src/new[1].js'").await);
        assert_eq!(p.read("src/price.js"), "u\n");
        assert!(!p.run(&one, "echo x > src/pricexjs.tmp.1").await && !p.run(&one, "echo x > src/other.js").await);
    }

    #[test]
    fn what_agents_call_a_place_is_one_path_of_the_project() {
        let p = Place::new("names");
        let of = |s: &str| path_of(&p.project(), s);
        for (said, is) in [("src/cart/", "src/cart"), ("./src/cart", "src/cart"), ("src/cart/**", "src/cart"), (".", ""), ("src/new/", "src/new"), ("src/deep/er", "src/deep/er")] {
            assert_eq!(of(said).unwrap(), is, "{said}");
        }
        assert_eq!(of(&p.project().join("lib").display().to_string()).unwrap(), "lib");
        assert_eq!(of("src/price.js").unwrap(), if cfg!(target_os = "linux") { "src" } else { "src/price.js" });
        assert!(p.project().join("src/new").is_dir());
        for no in ["", "/", "/etc", "../x", "src/../../x", "*.js", ".git", ".git/hooks", ".recursion"] {
            assert!(of(no).is_err(), "{no}");
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/etc", p.project().join("out")).unwrap();
            std::os::unix::fs::symlink("src", p.project().join("s")).unwrap();
            assert!(of("out").is_err() && of("s").unwrap() == "src");
        }
    }
}
