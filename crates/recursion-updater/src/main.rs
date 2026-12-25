//! `recursion-updater --home DIR --daemon FILE --version V --protocol N [--spare PID]`
//! `recursion-updater check|install …`: newer releases (fetch.rs)
//!
//! Nothing that runs is touched before the new daemon is in place and has shown that it runs here.
//! Then: agents are waited for (or `update.now` says not to), old windows closed (the app from before
//! CPUI would put its own daemon back), the old daemon ended, its data copied, the new one started.
//! If that one doesn't come up, the data and the old daemon are put back.
//!
//! How far it is stands in `update.json` in the data folder: the window shows it, and one that was cut
//! short (the computer went off) is taken up again from it.

mod data;
mod daemon;
mod fetch;
mod windows;

use daemon::{Found, Ran};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub struct Job {
    pub home: PathBuf,
    /// The daemon this release brought, its helpers beside it.
    pub daemon: PathBuf,
    pub version: String,
    pub protocol: u64,
    /// The window that asked: not one to close.
    pub spare: u32,
}

fn job() -> Option<Job> {
    let mut args = std::env::args().skip(1);
    let (mut home, mut daemon, mut version, mut protocol, mut spare) = (None, None, None, None, 0);
    while let Some(a) = args.next() {
        let v = args.next()?;
        match a.as_str() {
            "--home" => home = Some(PathBuf::from(v)),
            "--daemon" => daemon = Some(PathBuf::from(v)),
            "--version" => version = Some(v),
            "--protocol" => protocol = v.parse().ok(),
            "--spare" => spare = v.parse().ok()?,
            _ => return None,
        }
    }
    let version = version.filter(|v| !v.is_empty() && !v.contains(['/', '\\']) && !v.starts_with('.'))?;
    Some(Job { home: home?, daemon: daemon?, version, protocol: protocol?, spare })
}

/// What `update.json` says, written whole each time.
pub struct Tale {
    path: PathBuf,
    pub now: Value,
}

impl Tale {
    fn new(job: &Job, from: &str) -> Tale {
        Tale { path: job.home.join("update.json"), now: json!({ "pid": std::process::id(), "from": from, "to": job.version }) }
    }

    fn at(&mut self, phase: &str) {
        self.now["phase"] = json!(phase);
        println!("{phase}");
        self.write();
    }

    fn write(&self) {
        let tmp = self.path.with_extension("json.tmp");
        if let Err(e) = std::fs::write(&tmp, self.now.to_string()).and_then(|()| std::fs::rename(&tmp, &self.path)) {
            eprintln!("{}: {e}", self.path.display());
        }
    }

    fn end(&mut self, phase: &str, why: Option<String>) {
        if let Some(why) = &why {
            eprintln!("{why}");
        }
        self.now["error"] = json!(why);
        self.at(phase);
    }
}

pub fn read(path: &Path) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// Whether release `a` came before `b`.
pub fn older(a: &str, b: &str) -> bool {
    let parts = |v: &str| v.split(['.', '-', '+']).map_while(|p| p.parse::<u64>().ok()).collect::<Vec<_>>();
    parts(a) < parts(b)
}

/// `check` and `install`, and what they are told.
fn ask() -> Option<(String, fetch::Ask)> {
    let mut args = std::env::args().skip(1);
    let what = args.next().filter(|a| a == "check" || a == "install")?;
    let mut v = std::collections::HashMap::new();
    while let Some(k) = args.next() {
        v.insert(k, args.next()?);
    }
    let mut take = |k: &str| v.remove(k);
    Some((what, fetch::Ask { home: take("--home")?.into(), feed: take("--feed")?, key: take("--key")?, version: take("--version")?, kind: take("--kind")?, app: take("--app")?.into() }))
}

fn main() {
    if let Some((what, a)) = ask() {
        if let Err(e) = if what == "check" { fetch::check(&a) } else { fetch::install(&a) } {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return;
    }
    let Some(job) = job() else {
        eprintln!("recursion-updater --home DIR --daemon FILE --version V --protocol N [--spare PID]");
        std::process::exit(2);
    };
    // The window that began it may be closed, and the terminal it was begun from.
    unsafe {
        libc::setsid();
        libc::signal(libc::SIGHUP, libc::SIG_IGN);
    }
    if let Err(e) = std::fs::create_dir_all(&job.home) {
        eprintln!("{}: {e}", job.home.display());
        std::process::exit(1);
    }
    // One at a time; the system lets go of it however this ends.
    let lock = match std::fs::File::options().create(true).truncate(false).write(true).open(job.home.join("update.lock")) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("update.lock: {e}");
            std::process::exit(1);
        }
    };
    if matches!(lock.try_lock(), Err(std::fs::TryLockError::WouldBlock)) {
        return;
    }
    let ok = run(&job);
    drop(lock);
    std::process::exit(if ok { 0 } else { 1 });
}

fn run(job: &Job) -> bool {
    let before = read(&job.home.join("update.json"));
    for f in ["update.now", "update.later"] {
        let _ = std::fs::remove_file(job.home.join(f));
    }
    let last = read(&job.home.join("bin/current.json"));
    let said = |v: &Option<Value>, k: &str| v.as_ref().and_then(|v| v[k].as_str()).unwrap_or_default().to_string();

    // Cut short while putting the old data back, or it didn't all go: that first, or half of it would be read.
    if said(&before, "phase") == "restoring" || before.as_ref().is_some_and(|b| b["half"] == true) {
        let mut tale = Tale::new(job, &said(&before, "from"));
        for k in ["backup", "old"] {
            tale.now[k] = before.as_ref().unwrap()[k].clone();
        }
        return go_back(job, &mut tale, "Changing back was cut short".into());
    }

    let old = daemon::running(&job.home);
    let from = old.as_ref().map(|d| d.version.clone()).filter(|v| !v.is_empty()).unwrap_or_else(|| said(&last, "version"));
    let mut tale = Tale::new(job, &from);
    if let Some(d) = &old {
        if d.version == job.version && d.protocol == job.protocol && daemon::answers(d) {
            tale.end("done", None);
            return true;
        }
        if older(&job.version, &d.version) {
            tale.end("newer", None);
            return false;
        }
    }

    // The new one, where it stays when the app is updated again or its AppImage let go of.
    tale.at("preparing");
    let new = match daemon::place(job).and_then(|new| daemon::tried(&new, job).map(|()| new)) {
        Ok(new) => new,
        Err(e) => {
            tale.end("failed", Some(e));
            return false;
        }
    };
    let was = match &old {
        Some(d) => {
            if !wait(job, d, &mut tale) {
                tale.end("later", None);
                return false;
            }
            daemon::keep(&job.home, d)
        }
        // The one that last ran, or that a change cut short had stopped.
        None => [last.as_ref().map(|l| &l["path"]), before.as_ref().map(|b| &b["old"])].into_iter().flatten().filter_map(Value::as_str).map(PathBuf::from).find(|p| p.exists() && *p != new),
    };
    tale.now["old"] = json!(was);
    tale.now["busy"] = Value::Null;

    tale.at("closing");
    windows::close(&job.home, job.spare);
    // By its window, it may have been started again since.
    if let Err(pid) = halt(|| daemon::running(&job.home).map(|d| d.pid), daemon::stop) {
        tale.end("failed", Some(format!("The old daemon ({pid}) doesn't end")));
        return false;
    }

    // One cut short at this very change left a copy from before the new daemon wrote anything.
    let kept = before.as_ref().filter(|b| b["phase"] == "starting" && b["to"] == job.version.as_str()).and_then(|b| b["backup"].as_str()).map(PathBuf::from).filter(|p| p.exists());
    let backup = match kept {
        Some(b) => Ok(Some(b)),
        None if from == job.version || !job.home.join("state.json").exists() => Ok(None),
        None => {
            tale.at("copying");
            data::copy(&job.home, &from).map(Some)
        }
    };
    match backup {
        Ok(b) => tale.now["backup"] = json!(b),
        // No way back without it: the old one goes on.
        Err(e) => {
            let why = format!("Couldn't copy the data: {e}");
            return again(job, &mut tale, why);
        }
    }

    tale.at("starting");
    match daemon::start(&job.home, &new, Some(job)) {
        Ok(()) => {
            let now = json!({ "version": job.version, "protocol": job.protocol, "path": new });
            let _ = std::fs::write(job.home.join("bin/current.json"), now.to_string());
            tale.end("done", None);
            data::tidy(&job.home, &[Some(new), was]);
            true
        }
        Err(e) => go_back(job, &mut tale, e),
    }
}

/// Until no agent is at work and nothing runs in a terminal, or the human says now; false for later.
fn wait(job: &Job, d: &Found, tale: &mut Tale) -> bool {
    let mut quiet = 0;
    let mut line = None;
    let mut looked: Option<Instant> = None;
    loop {
        if job.home.join("update.now").exists() {
            let _ = std::fs::remove_file(job.home.join("update.now"));
            return true;
        }
        if job.home.join("update.later").exists() {
            let _ = std::fs::remove_file(job.home.join("update.later"));
            return false;
        }
        if looked.is_none_or(|t| t.elapsed() > Duration::from_secs(1)) {
            looked = Some(Instant::now());
            if !daemon::runs(d.pid) {
                return true;
            }
            let busy = daemon::busy(d, &mut line);
            // Twice in a row: an agent handing on to the next is idle for a moment.
            match &busy {
                Some(b) if b.is_empty() => {
                    quiet += 1;
                    if quiet >= 2 {
                        return true;
                    }
                }
                // One that doesn't say is not taken for idle.
                _ => quiet = 0,
            }
            if quiet == 0 {
                let busy = json!(busy);
                if tale.now["phase"] != "waiting" || tale.now["busy"] != busy {
                    tale.now["busy"] = busy;
                    tale.at("waiting");
                }
            }
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Ends the daemon, and any begun in its place meanwhile; the one that doesn't end, if one doesn't.
fn halt(mut running: impl FnMut() -> Option<u32>, mut stop: impl FnMut(u32) -> bool) -> Result<(), u32> {
    while let Some(pid) = running() {
        if !stop(pid) {
            return Err(pid);
        }
    }
    Ok(())
}

/// The old data and the old daemon, again.
fn go_back(job: &Job, tale: &mut Tale, why: String) -> bool {
    tale.at("restoring");
    // Never under a daemon that still writes: its data stays as it is.
    if let Err(pid) = halt(|| daemon::running(&job.home).map(|d| d.pid), daemon::stop) {
        let copy = tale.now["backup"].as_str().map_or(String::new(), |b| format!("\nThe data from before is in {b}"));
        tale.end("failed", Some(format!("{why}\nThe new daemon ({pid}) doesn't end, so nothing was put back{copy}")));
        return false;
    }
    if let Some(b) = tale.now["backup"].as_str().map(PathBuf::from) {
        if let Err(e) = data::back(&job.home, &b) {
            // The next start goes on with it.
            tale.now["half"] = json!(true);
            tale.end("failed", Some(format!("{why}\nThe data couldn't be put back either: {e}\nIt is in {}", b.display())));
            return false;
        }
    }
    again(job, tale, why)
}

/// Starts the old daemon again: what was to be done wasn't.
fn again(job: &Job, tale: &mut Tale, why: String) -> bool {
    let old = tale.now["old"].as_str().map(PathBuf::from);
    match old.map(|old| daemon::start(&job.home, &old, None)) {
        Some(Ok(())) => {
            // The window that asked may not speak with the old daemon: then the app it was before, too.
            let shut = daemon::running(&job.home).is_some_and(|d| d.protocol != job.protocol);
            let from = tale.now["from"].as_str().unwrap_or_default().to_string();
            let app = shut.then(|| fetch::app_back(&job.home, &from)).flatten();
            tale.now["app"] = json!(app);
            tale.end("restored", Some(why));
            if let Some(app) = app {
                windows::end(job.spare);
                fetch::open(&app);
            }
        }
        Some(Err(e)) => tale.end("failed", Some(format!("{why}\nNor did the old daemon start again: {e}"))),
        None => tale.end("failed", Some(format!("{why}\nThere is no old daemon to go back to"))),
    }
    false
}

/// A process of ours, ended when this is dropped unless let go of.
pub fn spawned(mut cmd: std::process::Command) -> Result<Ran, String> {
    cmd.spawn().map(Ran).map_err(|e| format!("{}: {e}", cmd.get_program().to_string_lossy()))
}

#[cfg(test)]
mod tests {
    use super::{halt, older};

    #[test]
    fn a_daemon_that_does_not_end_stops_the_change() {
        assert_eq!(halt(|| Some(7), |_| false), Err(7));
        // One begun again in between is ended too.
        let mut left = vec![9, 8];
        assert_eq!(halt(|| left.pop(), |_| true), Ok(()));
        assert!(left.is_empty());
    }

    #[test]
    fn releases_in_order() {
        assert!(older("1.2.9", "1.2.10"));
        assert!(older("1.2.56", "1.3.0"));
        assert!(!older("1.2.56", "1.2.56"));
        assert!(!older("2.0.0", "1.9.9"));
        assert!(older("", "1.0.0"), "one from before versions were said");
    }
}
