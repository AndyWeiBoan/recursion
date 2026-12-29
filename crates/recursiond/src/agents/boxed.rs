//! Holding an agent to the files it was given: its whole process, and all it starts, runs in the
//! system's own sandbox (`sandbox-exec` on macOS, bubblewrap on Linux), which refuses its writes
//! anywhere else in the project, whatever does the writing. What may be written is settled when it
//! starts; who holds what is `holds.rs`.

use std::collections::{HashMap, HashSet};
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

    /// As it is kept in a box's mark, for a Recursion started later.
    fn kept(&self) -> String {
        let (how, p) = match self {
            Hold::Only(p) => ("only", p),
            Hold::Rest(p) => ("rest", p),
        };
        std::iter::once(how).chain(p.iter().map(String::as_str)).collect::<Vec<_>>().join("\n")
    }

    /// (What can't be read may write anything.)
    fn read(kept: &str) -> Hold {
        let mut lines = kept.split('\n');
        match lines.next() {
            Some("only") => Hold::Only(lines.map(str::to_string).collect()),
            Some("rest") => Hold::Rest(lines.map(str::to_string).collect()),
            _ => Hold::Rest(vec![]),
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

/// The folder of the files that tell one agent's processes from all others' (`left`).
fn marks() -> PathBuf {
    let dir = if cfg!(test) { std::env::temp_dir().join("recursiond-test-box") } else { crate::home().join("run").join("box") };
    let _ = std::fs::create_dir_all(&dir);
    dir.canonicalize().unwrap_or(dir)
}

/// The marks made since Recursion was started: `earlier` is about the others. One is in here before
/// its file is written, so whoever sees the file and then looks here can't take it for an old one.
static MADE: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(vec![]);

pub fn mark(panel: &str, member: &str) -> PathBuf {
    let mark = marks().join(format!("{panel}-{member}"));
    MADE.lock().unwrap().push(mark.clone());
    mark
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
    let agent = std.get_envs().find(|(k, _)| *k == "SSH_AUTH_SOCK").map_or_else(|| std::env::var_os("SSH_AUTH_SOCK"), |(_, v)| v.map(Into::into)).map(PathBuf::from);
    let mut out = around(&project, hold, open, mark, agent.as_deref())?;
    out.arg(std.get_program()).args(std.get_args());
    for (k, v) in std.get_envs() {
        match v {
            Some(v) => out.env(k, v),
            None => out.env_remove(k),
        };
    }
    out.env(MARK, mark);
    if let Some(d) = std.get_current_dir() {
        out.current_dir(d);
    }
    Ok(out)
}

/// Tells an agent's processes on Linux (`left`); on macOS the sandbox itself does.
const MARK: &str = "RECURSION_BOX";

#[cfg(target_os = "macos")]
fn around(project: &Path, hold: &Hold, open: &[String], mark: &Path, _: Option<&Path>) -> Result<Command, String> {
    let file = mark.with_extension("sb");
    // (The mark last: where it is, there are its rules, or `left` could never tell.)
    std::fs::write(&file, rules(project, hold, open, mark)).map_err(|e| e.to_string())?;
    std::fs::write(mark, hold.kept()).map_err(|e| e.to_string())?;
    let mut c = Command::new("/usr/bin/sandbox-exec");
    c.arg("-f").arg(&file);
    Ok(c)
}

/// The sandbox's rules: of those that fit, the last counts.
#[cfg(any(target_os = "macos", test))]
fn rules(project: &Path, hold: &Hold, open: &[String], mark: &Path) -> String {
    let text = |p: &Path| format!("\"{}\"", p.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\""));
    let at = |p: &str| if p.is_empty() { project.to_path_buf() } else { project.join(p) };
    let mut r = format!("(version 1)\n(allow default)\n(deny file-read-data (literal {}))\n", text(mark));
    // Programs with rights of their own can't be started in a sandbox: these two only look.
    r.push_str("(allow process-exec (with no-sandbox) (literal \"/bin/ps\") (literal \"/usr/bin/top\"))\n");
    let still = |r: &mut String, dirs: Vec<PathBuf>| dirs.iter().for_each(|d| r.push_str(&format!("(deny file-write-unlink file-write-create (literal {}))\n", text(d))));
    still(&mut r, above(project, None));
    if !hold.free() {
        // Nor may it have someone outside do it: an app told to, a job left with the system, Docker.
        r.push_str("(deny appleevent-send)\n(deny job-creation)\n");
        let docker = [PathBuf::from("/var/run/docker.sock"), PathBuf::from("/private/var/run/docker.sock"), dirs::home_dir().unwrap_or_default().join(".docker/run/docker.sock")];
        docker.iter().for_each(|d| r.push_str(&format!("(deny network-outbound (literal {}))\n", text(d))));
    }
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
#[cfg(any(target_os = "macos", test))]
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
fn around(project: &Path, hold: &Hold, open: &[String], mark: &Path, agent: Option<&Path>) -> Result<Command, String> {
    std::fs::write(mark, hold.kept()).map_err(|e| e.to_string())?;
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
    // Nor may it have someone outside do it: the user's own services, Docker.
    if !hold.free() {
        let run = PathBuf::from(format!("/run/user/{}", unsafe { libc::getuid() }));
        if run.is_dir() {
            c.arg("--tmpfs").arg(&run);
            // But the keys the user's ssh uses may be there, with an agent that only signs.
            if let Some(a) = agent.filter(|a| a.starts_with(&run) && a.metadata().is_ok_and(|m| std::os::unix::fs::FileTypeExt::is_socket(&m.file_type()))) {
                c.arg("--bind-try").arg(a).arg(a); // (it may end just now)
            }
        }
        c.args(["--unsetenv", "DBUS_SESSION_BUS_ADDRESS"]);
        for s in ["/run/docker.sock", "/run/podman/podman.sock"].iter().filter(|s| Path::new(s).exists()) {
            c.args(["--ro-bind", "/dev/null", s]);
        }
    }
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
fn around(_: &Path, _: &Hold, _: &[String], _: &Path, _: Option<&Path>) -> Result<Command, String> {
    Err("no sandbox here".into())
}

/// A process as the system tells it. `pid` is given to another once it is gone, `id` isn't: on
/// macOS a number no process ever has again, on Linux when it started (one's with its `pid`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Proc {
    pub pid: i32,
    pub id: u64,
    pub parent: i32,
    /// The `id` of who started it, whoever has it since (macOS).
    pub from: Option<u64>,
    /// What the kernel tells two of one `pid` by (macOS).
    pub version: u32,
    /// The first of a box (Linux): the kernel ends all there is in the box before this one is gone.
    pub first: bool,
}

/// The processes one agent's box was started with, and those they started: noted as they come,
/// so one whose parent is gone since is still known. These, and no others, are ever ended.
#[derive(Default, Clone)]
pub struct Kin {
    /// Those there are: pid → id.
    now: HashMap<i32, u64>,
    /// All there ever were, where an `id` is never another's (macOS).
    ever: HashSet<u64>,
    /// The box's first was among them (Linux).
    first: bool,
    /// In no sandbox: on Linux it has no first.
    loose: bool,
    /// The one started couldn't be looked at: neither it nor what it started is known, so that all
    /// are gone can't be told from here.
    lost: bool,
}

impl Kin {
    pub fn lost() -> Kin {
        Kin { lost: true, ..Kin::default() }
    }

    pub fn is_lost(&self) -> bool {
        self.lost
    }

    pub fn loose(mut self) -> Kin {
        self.loose = true;
        self
    }

    /// Nothing more to note: all are gone, or (Linux) their first is known, and all go with it.
    pub fn settled(&self) -> bool {
        self.now.is_empty() || self.first
    }

    /// Those there are, as the human may look for them.
    fn names(&self) -> Vec<String> {
        self.now.keys().map(|p| format!("{} ({p})", name_of(*p))).collect()
    }

    /// The process Recursion itself just started. None if it is gone already, or can't be told.
    pub fn of(root: i32) -> Option<Kin> {
        // (Asked again where the system didn't say.)
        let p = (0..3).find_map(|_| look(root).ok())??;
        (p.pid > 1 && p.parent == std::process::id() as i32).then(|| Kin::with(p))
    }

    fn with(p: Proc) -> Kin {
        Kin { now: HashMap::from([(p.pid, p.id)]), ever: HashSet::from_iter(p.from.map(|_| p.id)), first: p.first, ..Kin::default() }
    }

    /// Whether none is there any more. On Linux that takes the box's first having been seen: with
    /// it gone all in the box is, whatever it did to hide; without, who knows what was in it.
    fn gone(&self, linux: bool) -> bool {
        !self.lost && self.now.is_empty() && (self.first || self.loose || !linux)
    }

    fn started(&self, p: &Proc) -> bool {
        match p.from {
            Some(from) => self.ever.contains(&from),
            None => self.now.get(&p.parent).is_some_and(|t| *t <= p.id),
        }
    }

    /// Notes what those known have started since, and forgets who is gone. `all`: every process
    /// there is, or it would take one it wasn't told of for gone.
    pub fn note(&mut self, all: &[Proc]) {
        self.now.retain(|pid, id| all.iter().any(|p| p.pid == *pid && p.id == *id));
        self.add(all);
    }

    /// Notes those of these that one known started.
    fn add(&mut self, all: &[Proc]) {
        loop {
            let more: Vec<Proc> = all.iter().filter(|p| p.pid > 1 && !self.now.contains_key(&p.pid) && self.started(p)).copied().collect();
            if more.is_empty() {
                return;
            }
            self.first |= more.iter().any(|p| p.first);
            self.now.extend(more.iter().map(|p| (p.pid, p.id)));
            self.ever.extend(more.iter().filter(|p| p.from.is_some()).map(|p| p.id));
        }
    }

    /// Ends those known, and what they start meanwhile. True only if all of them were looked for
    /// and none is there: not when one stays, nor when the system couldn't be asked.
    /// `with` gives the kin for a moment at a time, so whoever keeps it goes on knowing of it
    /// meanwhile; None from it: it is no more.
    pub async fn end(mut with: impl FnMut(&mut dyn FnMut(&mut Kin) -> bool) -> Option<bool>) -> bool {
        let mut none = 0;
        for _ in 0..60 {
            match with(&mut |kin| kin.end_step(&mut none)) {
                Some(false) => tokio::time::sleep(Duration::from_millis(30)).await,
                _ => return true,
            }
        }
        false
    }

    /// Whether none was there twice in a row; those that are, are ended.
    fn end_step(&mut self, none: &mut u32) -> bool {
        let Some(all) = all() else {
            *none = 0;
            return false;
        };
        self.note(&all);
        *none = if self.gone(cfg!(target_os = "linux")) { *none + 1 } else { 0 };
        if *none < 2 {
            self.now.iter().filter(|(&pid, _)| fenced(pid)).for_each(|(&pid, &id)| end_one(pid, id));
        }
        *none >= 2
    }
}

/// Tells of every process a known one starts, as it starts it: a shell that puts something in the
/// background and is gone at once would be missed by looking now and then, and with it whose that is.
#[cfg(target_os = "macos")]
pub struct Watch {
    queue: i32,
    on: HashMap<i32, u64>,
}

#[cfg(target_os = "macos")]
impl Watch {
    pub fn new() -> Option<Watch> {
        let queue = unsafe { libc::kqueue() };
        (queue >= 0).then(|| Watch { queue, on: HashMap::new() })
    }

    /// Follows all known, and notes what they have started so far.
    pub fn follow<'a>(&mut self, all: impl Iterator<Item = &'a mut Kin>) {
        let mut there = HashMap::new();
        for kin in all {
            let mut new: Vec<i32> = vec![];
            loop {
                new.extend(kin.now.iter().filter(|(p, id)| self.on.get(p) != Some(id) && !there.contains_key(*p)).map(|(p, _)| *p));
                there.extend(kin.now.iter().map(|(p, id)| (*p, *id)));
                if new.is_empty() {
                    break;
                }
                for p in std::mem::take(&mut new) {
                    let ev = libc::kevent { ident: p as usize, filter: libc::EVFILT_PROC, flags: libc::EV_ADD | libc::EV_CLEAR, fflags: libc::NOTE_FORK, data: 0, udata: std::ptr::null_mut() };
                    unsafe { libc::kevent(self.queue, &ev, 1, std::ptr::null_mut(), 0, std::ptr::null()) };
                    // Started before it was followed.
                    kin.add(&children(p));
                }
            }
        }
        self.on = there;
    }

    /// Those that started something, within this long.
    pub fn wait(&self, ms: i64) -> Vec<i32> {
        let mut out: [libc::kevent; 64] = unsafe { std::mem::zeroed() };
        let most = libc::timespec { tv_sec: 0, tv_nsec: ms * 1_000_000 };
        let n = unsafe { libc::kevent(self.queue, std::ptr::null(), 0, out.as_mut_ptr(), 64, &most) };
        out[..n.max(0) as usize].iter().map(|e| e.ident as i32).collect()
    }

    pub fn note(kin: &mut Kin, from: &[i32]) {
        for p in from.iter().filter(|p| kin.now.contains_key(p)).copied().collect::<Vec<_>>() {
            kin.add(&children(p));
        }
    }
}

#[cfg(target_os = "macos")]
impl Drop for Watch {
    fn drop(&mut self) {
        unsafe { libc::close(self.queue) };
    }
}

#[cfg(target_os = "macos")]
fn children(of: i32) -> Vec<Proc> {
    const PARENT: u32 = 6;
    let mut pids = [0i32; 1024];
    let n = unsafe { libc::proc_listpids(PARENT, of as u32, pids.as_mut_ptr().cast(), 4096) };
    pids[..(n.max(0) as usize / 4).min(1024)].iter().filter(|p| **p > 0).filter_map(|p| look(*p).ok()?).collect()
}

/// Whether one may be ended. In tests only those a test itself put here, whatever is thought of
/// the others: a mistake there once ended all the human's programs.
#[cfg(not(test))]
fn fenced(_: i32) -> bool {
    true
}
#[cfg(test)]
static FENCE: std::sync::Mutex<Vec<i32>> = std::sync::Mutex::new(vec![]);
#[cfg(test)]
fn fenced(pid: i32) -> bool {
    FENCE.lock().unwrap().contains(&pid)
}

/// Every process of this user. None if the system didn't say, or left some out. Read only.
#[cfg(target_os = "macos")]
pub fn all() -> Option<Vec<Proc>> {
    const UID: u32 = 4;
    let mut pids = vec![0i32; 32768];
    let size = (pids.len() * 4) as i32;
    let n = unsafe { libc::proc_listpids(UID, libc::getuid(), pids.as_mut_ptr().cast(), size) };
    // As much as fits: there may be more.
    if n <= 0 || n >= size {
        return None;
    }
    pids.truncate(n as usize / 4);
    whole(pids.into_iter().filter(|p| *p > 0).filter_map(|p| look(p).transpose()).collect())
}

/// Its number, that of who started it, and its version; Err if the system doesn't say.
#[cfg(target_os = "macos")]
fn look(pid: i32) -> Result<Option<Proc>, ()> {
    /// `proc_uniqidentifierinfo` (xnu, bsd/sys/proc_info_private.h).
    #[repr(C)]
    #[derive(Default)]
    struct Unique {
        uuid: [u8; 16],
        id: u64,
        from: u64,
        version: u32,
        from_version: u32,
        more: [u64; 2],
    }
    const UNIQUE: i32 = 17;
    let gone = || if std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) { Ok(None) } else { Err(()) };
    let mut u = Unique::default();
    let size = std::mem::size_of::<Unique>() as i32;
    if unsafe { libc::proc_pidinfo(pid, UNIQUE, 0, (&mut u as *mut Unique).cast(), size) } != size {
        return gone();
    }
    let mut b: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of_val(&b) as i32;
    if unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&mut b as *mut libc::proc_bsdinfo).cast(), size) } != size {
        return gone();
    }
    if u.id == 0 || b.pbi_pid as i32 != pid {
        return Err(());
    }
    Ok(Some(Proc { pid, id: u.id, parent: b.pbi_ppid as i32, from: Some(u.from), version: u.version, first: false }))
}

/// Ends the process that is `pid` and `id` both: the kernel itself looks that it is that one, so
/// one that got the number since isn't it. On a system that can't, nothing is ended.
#[cfg(target_os = "macos")]
fn end_one(pid: i32, id: u64) {
    /// `audit_token_t`: the 6th is the pid, the 8th its version.
    type Token = [u32; 8];
    let f = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"proc_signal_with_audittoken".as_ptr()) };
    if f.is_null() || pid <= 1 || pid == std::process::id() as i32 {
        return;
    }
    let Ok(Some(p)) = look(pid) else { return };
    if p.id != id {
        return;
    }
    let signal: extern "C" fn(*mut Token, i32) -> i32 = unsafe { std::mem::transmute(f) };
    let mut token: Token = [0, 0, 0, 0, 0, pid as u32, 0, p.version];
    signal(&mut token, libc::SIGKILL);
}

#[cfg(target_os = "linux")]
pub fn all() -> Option<Vec<Proc>> {
    let mut pids = vec![];
    for e in std::fs::read_dir("/proc").ok()? {
        pids.extend(e.ok()?.file_name().to_str().and_then(|n| n.parse::<i32>().ok()));
    }
    whole(pids.into_iter().filter_map(|p| look(p).transpose()).collect())
}

#[cfg(target_os = "linux")]
fn look(pid: i32) -> Result<Option<Proc>, ()> {
    let stat = match std::fs::read(format!("/proc/{pid}/stat")) {
        Ok(s) => String::from_utf8_lossy(&s).into_owned(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound || e.raw_os_error() == Some(libc::ESRCH) => return Ok(None),
        Err(_) => return Err(()),
    };
    // After the name, which may have anything in it: state, parent, … (20th of these) start.
    let rest: Vec<&str> = stat.rsplit_once(')').ok_or(())?.1.split_whitespace().collect();
    let n = |i: usize| rest.get(i).and_then(|v| v.parse::<u64>().ok()).ok_or(());
    // Ended, and only waits to be asked about.
    if matches!(rest.first(), Some(&"Z" | &"X")) {
        return Ok(None);
    }
    // Its pids, from ours in: in a box the first has a 1 there.
    let status = match std::fs::read(format!("/proc/{pid}/status")) {
        Ok(s) => String::from_utf8_lossy(&s).into_owned(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound || e.raw_os_error() == Some(libc::ESRCH) => return Ok(None),
        Err(_) => return Err(()),
    };
    let pids: Vec<&str> = status.lines().find_map(|l| l.strip_prefix("NSpid:")).ok_or(())?.split_whitespace().collect();
    Ok(Some(Proc { pid, id: n(19)?, parent: n(1)? as i32, from: None, version: 0, first: pids.len() == 2 && pids[1] == "1" }))
}

/// Ends the process that is `pid` and `id` both: held on to first, then looked at, so it can't
/// become another in between. On a kernel that can't (before 5.3), nothing is ended.
#[cfg(target_os = "linux")]
fn end_one(pid: i32, id: u64) {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    if pid <= 1 || pid == std::process::id() as i32 {
        return;
    }
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
    if fd < 0 {
        return;
    }
    let fd = unsafe { OwnedFd::from_raw_fd(fd as i32) };
    if matches!(look(pid), Ok(Some(p)) if p.id == id) {
        unsafe { libc::syscall(libc::SYS_pidfd_send_signal, fd.as_raw_fd(), libc::SIGKILL, std::ptr::null::<libc::siginfo_t>(), 0) };
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub fn all() -> Option<Vec<Proc>> {
    None
}
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn look(_: i32) -> Result<Option<Proc>, ()> {
    Err(())
}
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn end_one(_: i32, _: u64) {}

/// A list that has everyone, or none: each could be looked at, and we are in it ourselves.
fn whole(seen: Result<Vec<Proc>, ()>) -> Option<Vec<Proc>> {
    seen.ok().filter(|all| all.iter().any(|p| p.pid == std::process::id() as i32))
}

fn name_of(pid: i32) -> String {
    let ps = std::process::Command::new("ps").args(["-o", "comm=", "-p", &pid.to_string()]).stdin(std::process::Stdio::null()).output();
    let name = ps.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
    name.rsplit('/').next().filter(|n| !n.is_empty()).unwrap_or("?").to_string()
}

/// What is left of an agent's box, in words for the human. Never to end any by.
pub fn names(mark: &Path, kin: &Kin) -> Vec<String> {
    let mut all = kin.names();
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    all.extend(found(mark).1.into_iter().map(|p| format!("{} ({p})", name_of(p))));
    let _ = mark;
    // The sandbox itself says nothing to anyone.
    all.retain(|n| !n.starts_with("bwrap ("));
    all.sort();
    all.dedup();
    all.truncate(5);
    all
}

/// Boxes of a chat from before Recursion was last closed that something still runs in: what each may
/// write. The rest are forgotten. Err: the marks couldn't be read, so there may be some.
pub fn earlier(panel: &str) -> Result<Vec<(PathBuf, Hold)>, String> {
    earlier_but(&marks(), panel, |p| MADE.lock().unwrap().iter().any(|m| m == p))
}

/// (One at a time: a mark another forgets meanwhile would be one that can't be told. And never those
/// made since: one whose agent is just being started has nothing running in it yet. `made` is asked of
/// each as it is come upon: by a list from before, one made meanwhile would be forgotten.)
fn earlier_but(dir: &Path, panel: &str, made: impl Fn(&Path) -> bool) -> Result<Vec<(PathBuf, Hold)>, String> {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let mut out = vec![];
    let why = |e: std::io::Error| format!("{}: {e}", dir.display());
    for e in std::fs::read_dir(dir).map_err(why)? {
        let e = e.map_err(why)?;
        let p = e.path();
        if p.extension().is_some() || !e.file_name().to_string_lossy().starts_with(&format!("{panel}-")) || made(&p) {
            continue;
        }
        match left(&p) {
            Left::Nothing => forget(&p),
            _ => out.push((p.clone(), std::fs::read_to_string(&p).map_or(Hold::Rest(vec![]), |s| Hold::read(&s)))),
        }
    }
    Ok(out)
}

/// The files of a box that is no more.
pub fn forget(mark: &Path) {
    let _ = std::fs::remove_file(mark);
    let _ = std::fs::remove_file(mark.with_extension("sb"));
    let _ = std::fs::remove_dir_all(mark.with_extension("ssh"));
}

/// Whether something of an agent's box still runs, by what the system says of every process.
/// ONLY TO TELL: this was wrong once, and all the human's programs were ended for it. Whoever asks
/// may hold the files back and say so; nothing is ever ended on its word, so it gives no numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Left {
    Nothing,
    Something,
    CannotTell,
}

/// Of every process, whether it is one of the box's (None: it can't be told).
fn judge(each: impl Iterator<Item = Option<bool>>) -> Left {
    let mut all = Left::Nothing;
    for one in each {
        match one {
            Some(true) => return Left::Something,
            Some(false) => {}
            None => all = Left::CannotTell,
        }
    }
    all
}

#[cfg(target_os = "macos")]
pub fn left(mark: &Path) -> Left {
    found(mark).0
}

/// `left`, and which they are (only for `names`).
#[cfg(target_os = "macos")]
fn found(mark: &Path) -> (Left, Vec<i32>) {
    use std::ffi::{c_char, c_int, CString};
    use std::os::unix::ffi::OsStrExt;
    extern "C" {
        fn sandbox_check(pid: c_int, op: *const c_char, kind: c_int, ...) -> c_int;
    }
    const PATH: c_int = 1;
    let rules = mark.with_extension("sb");
    // Asked about a file that isn't there, the system says "no" for every process.
    if !mark.is_file() || !rules.is_file() {
        return (Left::CannotTell, vec![]);
    }
    let (Ok(own), Ok(beside)) = (CString::new(mark.as_os_str().as_bytes()), CString::new(rules.as_os_str().as_bytes())) else { return (Left::CannotTell, vec![]) };
    // None: neither yes nor no.
    let may = |pid: i32, p: &CString| match unsafe { sandbox_check(pid, c"file-read-data".as_ptr(), PATH, p.as_ptr()) } {
        0 => Some(true),
        1 => Some(false),
        _ => None,
    };
    // Recursion is in no box: an answer that says it is can't be relied on.
    let me = std::process::id() as i32;
    if may(me, &own) != Some(true) || may(me, &beside) != Some(true) {
        return (Left::CannotTell, vec![]);
    }
    let Some(all) = all() else { return (Left::CannotTell, vec![]) };
    let each: Vec<(i32, Option<bool>)> = all.iter().filter(|p| p.pid > 1).map(|p| (p.pid, match (may(p.pid, &own), may(p.pid, &beside)) {
        (Some(false), Some(true)) => Some(true),
        (Some(_), Some(_)) => Some(false),
        // Gone while it was asked about: it is no one's any more.
        _ => matches!(look(p.pid), Ok(None)).then_some(false),
    })).collect();
    (judge(each.iter().map(|e| e.1)), each.iter().filter(|e| e.1 == Some(true)).map(|e| e.0).collect())
}

/// Whether one we may not look into is surely another's, by its `status` (`Some(false)`: not our
/// box's): it is in no box (its pid is the only one it has), or it is another user's, which nothing in
/// a box of ours can become (bubblewrap lets nothing in it gain rights). One of our own user's in some
/// box: it can't be told whose.
#[cfg(any(target_os = "linux", test))]
fn anothers(status: &str, me: u32) -> Option<bool> {
    let of = |name: &str| status.lines().find_map(|l| l.strip_prefix(name)).map(|l| l.split_whitespace().collect::<Vec<_>>());
    let (user, pids) = (of("Uid:")?.first()?.parse::<u32>().ok()?, of("NSpid:")?.len());
    (pids == 1 || (pids > 1 && user != me)).then_some(false)
}

/// (One that wiped its environment isn't seen here: that all are gone is for `Kin::end` to say.)
#[cfg(target_os = "linux")]
pub fn left(mark: &Path) -> Left {
    found(mark).0
}

/// `left`, and which they are (only for `names`).
#[cfg(target_os = "linux")]
fn found(mark: &Path) -> (Left, Vec<i32>) {
    let own = format!("{MARK}={}", mark.display()).into_bytes();
    let Some(all) = all() else { return (Left::CannotTell, vec![]) };
    let each: Vec<(i32, Option<bool>)> = all.iter().map(|p| (p.pid, match std::fs::read(format!("/proc/{}/environ", p.pid)) {
        Ok(env) => Some(env.split(|b| *b == 0).any(|v| v == own)),
        Err(_) if matches!(look(p.pid), Ok(None)) => Some(false),
        // Not ours to read.
        Err(_) => std::fs::read_to_string(format!("/proc/{}/status", p.pid)).ok().and_then(|s| anothers(&s, unsafe { libc::getuid() })),
    })).collect();
    (judge(each.iter().map(|e| e.1)), each.iter().filter(|e| e.1 == Some(true)).map(|e| e.0).collect())
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub fn left(_: &Path) -> Left {
    Left::CannotTell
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
        for h in [only(&[]), only(&["a b", "c"]), rest(&[]), rest(&["a"]), only(&[""])] {
            assert_eq!(Hold::read(&h.kept()), h);
        }
        assert_eq!(Hold::read(""), rest(&[]));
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
                let must = ["RECURSION_BOX_MUST", "RECURSION_BOX_END"].iter().any(|v| std::env::var_os(v).is_some());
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
        forget(&p.mark());
        assert!(!p.mark().with_extension("ssh").exists());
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

    /// The user's own services are out of reach, the agent with their ssh keys isn't: it signs.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn the_ssh_agent_still_signs() {
        let Some(p) = here("agent") else { return };
        let run = PathBuf::from(format!("/run/user/{}", unsafe { libc::getuid() }));
        let has = |c: &str| std::process::Command::new("sh").args(["-c", &format!("command -v {c}")]).stdout(std::process::Stdio::null()).status().unwrap().success();
        if !run.is_dir() || !has("ssh-agent") {
            return eprintln!("not run: no {} or no ssh-agent", run.display());
        }
        let at = |n: &str| run.join(format!("rq-box-{n}-{}", std::process::id()));
        let (sock, other) = (at("agent"), at("other"));
        let _on = std::os::unix::net::UnixListener::bind(&other).unwrap();
        let mut agent = Command::new("ssh-agent").arg("-D").arg("-a").arg(&sock).stdout(std::process::Stdio::null()).kill_on_drop(true).spawn().unwrap();
        // The key itself is gone from the disk: only the agent has it.
        let key = "for i in $(seq 50); do test -S \"$SSH_AUTH_SOCK\" && break; sleep 0.1; done; ssh-keygen -q -t ed25519 -N '' -f k && ssh-add -q k && rm k";
        assert!(std::process::Command::new("sh").args(["-c", key]).current_dir(p.project()).env("SSH_AUTH_SOCK", &sock).status().unwrap().success());
        for h in [only(&[]), only(&["src"]), rest(&["src"]), rest(&[])] {
            let _ = std::fs::remove_file(p.project().join("target/m.sig"));
            let mut c = Command::new("/bin/sh");
            let shut = if h.free() { String::new() } else { format!(" && ! test -e '{}'", other.display()) };
            c.args(["-c", &format!("echo hi > target/m && ssh-keygen -q -Y sign -f k.pub -n t target/m && ssh-keygen -q -Y check-novalidate -n t -s target/m.sig < target/m{shut}")]);
            c.current_dir(p.project()).env("SSH_AUTH_SOCK", &sock);
            assert!(wrap(c, &p.project(), &h, &["target".into()], &p.mark()).unwrap().status().await.unwrap().success(), "{h:?}");
        }
        // Gone, it is no reason for an agent not to start.
        let _ = agent.kill().await;
        let _ = std::fs::remove_file(&sock);
        let mut c = Command::new("/bin/true");
        c.env("SSH_AUTH_SOCK", &sock);
        assert!(wrap(c, &p.project(), &only(&[]), &[], &p.mark()).unwrap().status().await.unwrap().success());
        let _ = std::fs::remove_file(other);
        forget(&p.mark());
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
    fn only_what_our_own_process_started_is_taken_for_its_kin() {
        // As on Linux: a pid and when it started.
        let p = |pid, parent, id| Proc { pid, parent, id, from: None, version: 0, first: false };
        let others = [p(1, 0, 1), p(20, 1, 5), p(21, 20, 6), p(99, 1, 49), p(500, 1, 90)];
        let with = |more: &[Proc]| [&others[..], more].concat();
        let mut kin = Kin::with(p(100, 20, 50));
        kin.note(&with(&[p(100, 20, 50), p(101, 100, 60), p(102, 101, 70)]));
        assert_eq!(kin.now, HashMap::from([(100, 50), (101, 60), (102, 70)]));
        // Its parent gone, it is still known; one that was never seen under us isn't.
        kin.note(&with(&[p(102, 1, 70), p(103, 1, 71)]));
        assert_eq!(kin.now, HashMap::from([(102, 70)]));
        // The number is another program's now: neither it nor what it starts is ours.
        kin.note(&with(&[p(102, 1, 95), p(104, 102, 96)]));
        assert!(kin.now.is_empty());
        kin.note(&others);
        assert!(kin.now.is_empty(), "with none known, none are");
        // Started before its parent: a number used again.
        let mut kin = Kin::with(p(100, 1, 50));
        kin.note(&[p(100, 1, 50), p(7, 100, 10)]);
        assert_eq!(kin.now, HashMap::from([(100, 50)]));
    }

    #[test]
    fn who_started_one_is_known_after_it_is_gone() {
        // As on macOS: numbers never used again, and who started it whoever has it since.
        let p = |pid, parent, id, from| Proc { pid, parent, id, from: Some(from), version: 0, first: false };
        let mut kin = Kin::with(p(100, 20, 50, 5));
        kin.note(&[p(20, 1, 5, 1), p(100, 20, 50, 5), p(101, 100, 60, 50)]);
        // 101 ended after it started 102, which was never seen under it.
        kin.note(&[p(20, 1, 5, 1), p(102, 1, 70, 60), p(21, 1, 71, 1)]);
        assert_eq!(kin.now, HashMap::from([(102, 70)]));
        // 100 is another's by now.
        kin.note(&[p(100, 1, 80, 1), p(103, 100, 81, 80)]);
        assert!(kin.now.is_empty());
    }

    #[test]
    fn what_cannot_be_told_is_never_taken_for_nothing() {
        assert_eq!(judge([Some(false), Some(false)].into_iter()), Left::Nothing);
        assert_eq!(judge([Some(false), None, Some(false)].into_iter()), Left::CannotTell);
        assert_eq!(judge([None, Some(true)].into_iter()), Left::Something);
        let p = |pid| Proc { pid, id: 1, parent: 1, from: None, version: 0, first: false };
        let me = p(std::process::id() as i32);
        assert!(whole(Ok(vec![p(5), me])).is_some());
        assert!(whole(Ok(vec![])).is_none() && whole(Ok(vec![p(5)])).is_none() && whole(Err(())).is_none());
    }

    #[test]
    fn a_box_is_empty_on_linux_only_once_its_first_was_seen_to_go() {
        let p = |pid, parent, id, first| Proc { pid, parent, id, from: None, version: 0, first };
        let mut kin = Kin::with(p(100, 20, 50, false));
        assert!(!kin.gone(true) && !kin.gone(false));
        kin.note(&[]);
        assert!(!kin.gone(true) && kin.gone(false), "never seen: can't be told");
        let mut kin = Kin::with(p(100, 20, 50, false));
        kin.note(&[p(100, 20, 50, false), p(101, 100, 51, true), p(102, 101, 52, false)]);
        // Who started it is gone, it isn't.
        kin.note(&[p(101, 1, 51, true)]);
        assert!(!kin.gone(true));
        kin.note(&[]);
        assert!(kin.gone(true));
    }

    #[test]
    fn one_not_ours_to_look_into_is_anothers_only_where_that_is_sure() {
        let of = |user: u32, pids: &str| anothers(&format!("Name:\tx\nUid:\t{user}\t0\t0\t0\nNSpid:\t{pids}\n"), 1000);
        assert_eq!((of(1000, "70"), of(0, "70"), of(0, "70\t1")), (Some(false), Some(false), Some(false)));
        assert_eq!((of(1000, "70\t1"), anothers("", 1000), anothers("Uid:\t0\n", 1000)), (None, None, None));
    }

    #[tokio::test]
    async fn a_box_is_known_to_a_recursion_started_later() {
        let Some(p) = here("later") else { return };
        let panel = format!("later{}", std::process::id());
        let (m, held) = (mark(&panel, "a"), only(&["src/cart"]));
        let mut c = Command::new("/bin/sh");
        c.args(["-c", "sleep 2"]).current_dir(p.project());
        // It ends by itself; nothing here ends it.
        let mut child = wrap(c, &p.project(), &held, &[], &m).unwrap().spawn().unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(earlier_but(&marks(), &panel, |_| false), Ok(vec![(m.clone(), held)]));
        assert!(names(&m, &Kin::default()).iter().any(|n| n.starts_with("sleep (")), "the human is told what to close");
        assert_eq!(earlier(&panel), Ok(vec![]), "one of this run's is no earlier one");
        child.wait().await.unwrap();
        tokio::time::sleep(Duration::from_millis(200)).await;
        // One of this run's that nothing runs in yet stays, and what it is to be started with.
        assert_eq!(earlier(&panel), Ok(vec![]));
        assert!(m.exists());
        // Two that look at once: neither takes what the other is through with for one it can't tell.
        let two: Vec<_> = (0..4).map(|_| std::thread::spawn({ let panel = panel.clone(); move || earlier_but(&marks(), &panel, |_| false) })).collect();
        two.into_iter().for_each(|t| assert_eq!(t.join().unwrap(), Ok(vec![])));
        assert!(!m.exists() && !m.with_extension("sb").exists());
    }

    #[test]
    fn one_made_while_the_earlier_are_looked_for_stays() {
        use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
        let panel = format!("meanwhile{}", std::process::id());
        let done = std::sync::Arc::new(AtomicBool::new(false));
        let looking: Vec<_> = (0..3).map(|_| std::thread::spawn({
            let (panel, done) = (panel.clone(), done.clone());
            move || while !done.load(Relaxed) {
                assert_eq!(earlier(&panel), Ok(vec![]));
            }
        })).collect();
        let since = std::time::Instant::now();
        let mut lost = 0;
        for i in 0.. {
            if since.elapsed() > Duration::from_millis(1500) {
                break;
            }
            // As `around` does, before anything runs in it.
            let m = mark(&panel, &i.to_string());
            std::fs::write(m.with_extension("sb"), "").unwrap();
            std::fs::write(&m, "only").unwrap();
            std::thread::sleep(Duration::from_millis(3));
            lost += (!m.exists() || !m.with_extension("sb").exists()) as u32;
            forget(&m);
        }
        done.store(true, Relaxed);
        looking.into_iter().for_each(|t| t.join().unwrap());
        assert_eq!(lost, 0);
    }

    #[test]
    fn marks_that_cannot_be_read_are_not_taken_for_none() {
        let dir = std::env::temp_dir().join(format!("rq-box-unread-{}", std::process::id()));
        assert!(earlier_but(&dir, "p", |_| false).unwrap_err().contains("rq-box-unread"), "not there");
        std::fs::write(&dir, "a file").unwrap();
        assert!(earlier_but(&dir, "p", |_| false).is_err(), "no folder");
        std::fs::remove_file(&dir).unwrap();
        std::fs::create_dir(&dir).unwrap();
        assert_eq!(earlier_but(&dir, "p", |_| false), Ok(vec![]));
        std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn one_that_could_not_be_looked_at_is_never_taken_for_gone() {
        let mut kin = Kin::lost();
        for loose in [false, true] {
            kin.loose = loose;
            kin.note(&[]);
            assert!(!kin.gone(true) && !kin.gone(false));
        }
    }

    #[test]
    fn while_a_file_is_anothers_nobody_outside_is_asked_to_write_it() {
        let r = |h: &Hold| rules(Path::new("/p"), h, &[], Path::new("/m"));
        for h in [only(&[]), only(&["a"]), rest(&["a"])] {
            assert!(!h.free() && ["(deny appleevent-send)", "(deny job-creation)", "docker.sock"].iter().all(|w| r(&h).contains(w)), "{h:?}");
        }
        assert!(rest(&[]).free() && !r(&rest(&[])).contains("docker.sock"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn with_no_mark_there_it_cannot_be_told() {
        assert_eq!(left(Path::new("/nowhere/mark")), Left::CannotTell);
    }

    /// (Ends nothing: what it starts stops by itself.)
    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn what_a_shell_that_is_gone_at_once_started_is_known() {
        let mut child = Command::new("/bin/sh").args(["-c", "sleep 0.3; for i in 1 2 3 4 5; do sh -c 'sleep 2 & sh -c \"sleep 2 & \"'; done; sleep 1"]).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).spawn().unwrap();
        let mut kin = Kin::of(child.id().unwrap() as i32).unwrap();
        let kin = tokio::task::spawn_blocking(move || {
            let (mut w, t) = (Watch::new().unwrap(), std::time::Instant::now());
            while t.elapsed() < Duration::from_millis(900) {
                w.follow(std::iter::once(&mut kin));
                let from = w.wait(100);
                Watch::note(&mut kin, &from);
            }
            kin.note(&all().unwrap());
            kin
        }).await.unwrap();
        // The first shell, what it waits with, and the ten it knows only by those that are gone.
        assert_eq!(kin.now.len(), 12, "{:?}", kin.names());
        child.wait().await.unwrap();
    }

    #[test]
    fn a_process_that_is_not_our_child_has_no_kin() {
        for pid in [0, 1, -1, std::process::id() as i32] {
            assert!(Kin::of(pid).is_none(), "{pid}");
        }
        #[cfg(unix)]
        assert!(Kin::of(unsafe { libc::getppid() }).is_none());
    }

    /// Whose own environment, as the system has it, holds `word`: told without `Kin` and `all`.
    #[cfg(target_os = "linux")]
    fn who_holds(word: &str) -> Vec<i32> {
        let mut pids: Vec<i32> = std::fs::read_dir("/proc")
            .unwrap()
            .filter_map(|d| d.ok()?.file_name().to_str()?.parse().ok())
            .filter(|pid: &i32| std::fs::read(format!("/proc/{pid}/environ")).is_ok_and(|e| e.split(|b| *b == 0).any(|v| v == word.as_bytes())))
            .collect();
        pids.sort();
        pids
    }

    /// Ends processes: run by itself, and only when asked for. `RECURSION_BOX_END=list` says which it
    /// would end, `=end` ends them.
    #[cfg(unix)]
    #[tokio::test]
    async fn what_an_agent_leaves_running_is_ended() {
        let how = std::env::var("RECURSION_BOX_END").unwrap_or_default();
        if how != "list" && how != "end" {
            eprintln!("not run: RECURSION_BOX_END isn't set");
            return;
        }
        let Some(p) = here("left") else { return };
        // Three that say who they are: the agent, one it left behind, and one that got away from
        // it (its own session, its parent gone). Each stops by itself after 20 s, whatever happens here.
        let pids = p.0.join("pids");
        let write = r#"$| = 1; open P, ">>$ENV{PIDS}"; print P "$$\n"; close P; $t = time; while (time - $t < 20) { open F, ">>src/cart/cart.js"; print F "late\n"; close F; select undef, undef, undef, 0.05 }"#;
        let sh = format!("echo $$ >> \"$PIDS\"; perl -e '{write}' & perl -MPOSIX -e 'fork and exit; setsid; {write}'; wait");
        let mut c = Command::new("/bin/sh");
        c.args(["-c", &sh]).current_dir(p.project()).env("PIDS", &pids).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        let mut other = Command::new("sleep").arg("60").kill_on_drop(true).spawn().unwrap();
        let mut child = wrap(c, &p.project(), &only(&["src/cart"]), &[], &p.mark()).unwrap().spawn().unwrap();
        let since = std::time::Instant::now();
        let mut kin = Kin::of(child.id().unwrap() as i32).unwrap();
        for _ in 0..12 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            kin.note(&all().unwrap());
        }
        let mut said: Vec<i32> = std::fs::read_to_string(&pids).unwrap().lines().map(|l| l.parse().unwrap()).collect();
        let mut found: Vec<i32> = kin.now.keys().copied().collect();
        (said.sort(), found.sort());
        println!("they say they are {said:?}; ours would end {found:?}; another's is {:?}", other.id());
        // Ours to end by what is known without `Kin`: what they said of themselves, or on Linux (where
        // they know themselves by their numbers inside) who has this very run's `PIDS`.
        #[cfg(target_os = "linux")]
        let (fence, right) = {
            let fence = who_holds(&format!("PIDS={}", pids.display()));
            let right = said.len() == 3 && kin.first && found.len() == 5 && found == fence;
            (fence, right)
        };
        #[cfg(not(target_os = "linux"))]
        let (fence, right) = (said.clone(), said.len() == 3 && found.len() >= 2 && found.iter().all(|p| said.contains(p)));
        println!("known without it: {fence:?}");
        let right = right && !fence.contains(&(other.id().unwrap() as i32)) && !fence.contains(&(std::process::id() as i32));
        let was = left(&p.mark());
        if how == "list" || !right {
            // Nothing is ended: they stop by themselves.
            let _ = child.wait().await;
            for _ in 0..100 {
                if left(&p.mark()) == Left::Nothing {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            assert!(right && was == Left::Something, "{was:?}");
            assert_eq!(left(&p.mark()), Left::Nothing);
            assert!(other.try_wait().unwrap().is_none(), "another's goes on");
            return;
        }
        *FENCE.lock().unwrap() = fence;
        assert_eq!(was, Left::Something);
        let ended = Kin::end(|f| Some(f(&mut kin))).await;
        let _ = child.wait().await;
        assert!(ended && found.iter().all(|&p| matches!(look(p), Ok(None))), "all it knew of are gone");
        // One it never saw under it is let be, and told of: the files aren't handed on.
        // (On Linux none can, and the numbers they know themselves by are others' out here.)
        let away: Vec<Proc> = if cfg!(target_os = "linux") { vec![] } else { said.iter().filter_map(|&p| look(p).ok()?).collect() };
        println!("got away from it: {}", away.len());
        assert_eq!(left(&p.mark()), if away.is_empty() { Left::Nothing } else { Left::Something });
        away.iter().filter(|p| fenced(p.pid)).for_each(|p| end_one(p.pid, p.id));
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(left(&p.mark()), Left::Nothing);
        let after = p.read("src/cart/cart.js");
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(after.contains("late") && p.read("src/cart/cart.js") == after, "it wrote, and nothing writes any more");
        assert!(since.elapsed() < Duration::from_secs(15), "ended, not stopped by themselves");
        assert!(other.try_wait().unwrap().is_none(), "another's goes on");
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
