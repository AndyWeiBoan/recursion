//! Daemons: which one runs, what it is at, ending it, starting another.

use crate::{read, spawned, Job};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use tungstenite::{stream::MaybeTlsStream, Message, WebSocket};

/// As long as the app waits (PATIENCE in src-tauri/src/lib.rs): a computer short of memory is slow.
const PATIENCE: Duration = Duration::from_secs(30);

pub struct Found {
    pub pid: u32,
    pub version: String,
    pub protocol: u64,
    /// When it started, in ms.
    started: u64,
    port: u16,
    token: String,
}

pub struct Ran(pub Child);

fn told(home: &Path) -> Option<Found> {
    let v = read(&home.join("daemon.json"))?;
    let s = |k: &str| v[k].as_str().unwrap_or_default().to_string();
    Some(Found { pid: v["pid"].as_u64()? as u32, version: s("version"), protocol: v["protocol"].as_u64().unwrap_or(0), started: v["started"].as_u64().unwrap_or(0), port: v["port"].as_u64()? as u16, token: s("token") })
}

/// The daemon of this folder, when it runs.
pub fn running(home: &Path) -> Option<Found> {
    told(home).filter(|d| runs(d.pid))
}

fn exe(pid: u32) -> Option<PathBuf> {
    crate::windows::process(pid)?.exe
}

/// Whether process `pid` runs and is a recursiond: its number may have gone to another program.
pub fn runs(pid: u32) -> bool {
    if pid == 0 || pid == std::process::id() || unsafe { libc::kill(pid as i32, 0) } != 0 {
        return false;
    }
    match crate::windows::process(pid) {
        // Ended, and not yet asked after by who began it.
        Some(p) if p.dead => false,
        // A Mac doesn't say once its file is gone (an update took it away): there, and taken for one.
        Some(p) => p.exe.and_then(|e| Some(e.file_name()?.to_string_lossy().starts_with("recursiond"))).unwrap_or(true),
        None => false,
    }
}

pub fn answers(d: &Found) -> bool {
    let ask = || {
        let mut s = TcpStream::connect_timeout(&([127, 0, 0, 1], d.port).into(), Duration::from_secs(1)).ok()?;
        s.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
        s.write_all(format!("GET /health?token={} HTTP/1.0\r\nHost: localhost\r\n\r\n", d.token).as_bytes()).ok()?;
        let mut buf = [0; 128];
        let n = s.read(&mut buf).ok()?;
        Some(String::from_utf8_lossy(&buf[..n]).contains(" 200 "))
    };
    ask().unwrap_or(false)
}

fn ended(pid: u32, most: Duration) -> bool {
    let start = Instant::now();
    while runs(pid) {
        if start.elapsed() > most {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    true
}

/// Asked to end: its agents get up to 3 seconds each, at once, then it writes its state. By force only
/// when it hangs.
pub fn stop(pid: u32) -> bool {
    if !runs(pid) {
        return true;
    }
    unsafe { libc::kill(pid as i32, libc::SIGTERM) };
    if ended(pid, Duration::from_secs(15)) {
        return true;
    }
    unsafe { libc::kill(pid as i32, libc::SIGKILL) };
    ended(pid, Duration::from_secs(5))
}

pub type Line = Option<WebSocket<MaybeTlsStream<TcpStream>>>;

/// What would be cut off: a line for each chat with agents at work and each terminal with a program
/// running. None when the daemon doesn't say.
pub fn busy(d: &Found, line: &mut Line) -> Option<Vec<Value>> {
    let got = look(d, line);
    if got.is_none() {
        *line = None;
    }
    got
}

fn look(d: &Found, line: &mut Line) -> Option<Vec<Value>> {
    if line.is_none() {
        let s = TcpStream::connect_timeout(&([127, 0, 0, 1], d.port).into(), Duration::from_secs(2)).ok()?;
        s.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
        s.set_write_timeout(Some(Duration::from_secs(5))).ok()?;
        let url = format!("ws://127.0.0.1:{}/ws?token={}", d.port, d.token);
        let config = tungstenite::protocol::WebSocketConfig::default().max_message_size(None).max_frame_size(None);
        *line = Some(tungstenite::client::client_with_config(url, MaybeTlsStream::Plain(s), Some(config)).ok()?.0);
    }
    let ws = line.as_mut()?;
    // Its answer comes after all it had to say till now, so the state read last is the one there is.
    ws.send(Message::text(json!({ "t": "ws_roster" }).to_string())).ok()?;
    let start = Instant::now();
    loop {
        if start.elapsed() > PATIENCE {
            return None;
        }
        let Message::Text(t) = ws.read().ok()? else { continue };
        // Without reading the rest: a chat's messages can be many MB.
        if t.starts_with("{\"t\":\"state\"") || t.contains("\"t\":\"state\"") {
            STATE.with(|s| *s.borrow_mut() = serde_json::from_str(&t).unwrap_or_default());
        } else if t.contains("ws_roster") {
            let v: Value = serde_json::from_str(&t).ok()?;
            if v["t"] == "ws_roster" {
                return STATE.with(|s| at_work(&s.borrow(), &v));
            }
        }
    }
}

thread_local!(static STATE: std::cell::RefCell<Value> = const { std::cell::RefCell::new(Value::Null) });

/// Shells waiting for a command.
const SHELLS: [&str; 12] = ["bash", "zsh", "fish", "sh", "dash", "ksh", "tcsh", "csh", "nu", "elvish", "xonsh", "login"];

fn at_work(state: &Value, roster: &Value) -> Option<Vec<Value>> {
    let title = |p: &str| state["state"]["panels"][p]["title"].as_str().unwrap_or_default().to_string();
    let mut all = vec![];
    for (panel, members) in roster["panels"].as_object()? {
        let who: Vec<&str> = members
            .as_array()?
            .iter()
            .filter(|m| m["status"].as_str().is_none_or(|s| s != "idle") || m["bg_tasks"].as_array().is_some_and(|b| !b.is_empty()))
            .map(|m| m["alias"].as_str().unwrap_or("?"))
            .collect();
        if !who.is_empty() {
            all.push(json!({ "chat": title(panel), "who": who }));
        }
    }
    for (panel, t) in state["terms"].as_object().into_iter().flatten() {
        if let Some(fg) = t["fg"].as_str().filter(|f| t["alive"] == true && !SHELLS.contains(&f.trim_start_matches('-'))) {
            all.push(json!({ "terminal": title(panel), "runs": fg }));
        }
    }
    Some(all)
}

/// The programs a daemon starts, which it looks for beside itself.
const HELPERS: [&str; 3] = ["recursion-rules", "recursion-agent", "recursion-stt"];

/// Beside it, then renamed: the file of a program that runs can't be written to.
fn put(from: &Path, to: &Path) -> std::io::Result<()> {
    let meta = std::fs::metadata(from)?;
    if let Ok(m) = std::fs::metadata(to) {
        if m.len() == meta.len() && m.modified().ok() == meta.modified().ok() {
            return Ok(());
        }
    }
    let tmp = to.with_extension("new");
    std::fs::copy(from, &tmp)?;
    let f = std::fs::File::options().write(true).open(&tmp)?;
    f.set_modified(meta.modified()?)?;
    f.sync_all()?;
    std::fs::rename(&tmp, to)
}

fn put_all(daemon: &Path, beside: &Path, dir: &Path) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    for h in HELPERS {
        let from = beside.join(h);
        if from.exists() {
            put(&from, &dir.join(h))?;
        }
    }
    put(daemon, &dir.join("recursiond"))?;
    Ok(dir.join("recursiond"))
}

/// This release's daemon in the data folder, by its version: the app's own is replaced by the next
/// update, and is then not there to go back to.
pub fn place(job: &Job) -> Result<PathBuf, String> {
    let beside = job.daemon.parent().unwrap_or(Path::new("."));
    put_all(&job.daemon, beside, &job.home.join("bin").join(&job.version)).map_err(|e| format!("Couldn't put the new daemon in place: {e}"))
}

/// The program of the daemon that runs, to go back to. An update may have taken its file away: Linux
/// still has it while it runs.
pub fn keep(home: &Path, d: &Found) -> Option<PathBuf> {
    let from = exe(d.pid)?;
    let bin = home.join("bin");
    // In a folder of its version already.
    if from.exists() && from.parent().and_then(Path::parent) == Some(&bin) {
        return Some(from);
    }
    let name: String = d.version.chars().filter(|c| c.is_ascii_alphanumeric() || ".-+".contains(*c)).collect();
    let dir = bin.join(if name.trim_matches('.').is_empty() { "old".into() } else { name });
    let running = PathBuf::from(format!("/proc/{}/exe", d.pid));
    // Elsewhere its file may be the new release's already: one put there after it started isn't its.
    let put = std::fs::metadata(&from).map(|m| std::os::unix::fs::MetadataExt::ctime(&m) as u64 * 1000);
    let program = match put {
        _ if running.exists() => running,
        Ok(put) if put <= d.started => from.clone(),
        _ => return None,
    };
    let beside = from.parent()?;
    match put_all(&program, beside, &dir) {
        Ok(p) => Some(p),
        Err(e) => {
            eprintln!("The old daemon isn't kept: {e}");
            None
        }
    }
}

/// Whether it runs on this computer at all, and is the one meant, asked before anything is stopped.
/// In an empty folder: one that doesn't know the question would start there, and is ended.
pub fn tried(new: &Path, job: &Job) -> Result<(), String> {
    let dir = job.home.join("bin/.try");
    let _ = std::fs::create_dir_all(&dir);
    let mut cmd = Command::new(new);
    cmd.arg("--version").env("RECURSION_HOME", &dir).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut ran = spawned(cmd)?;
    let start = Instant::now();
    let done = loop {
        match ran.0.try_wait() {
            Ok(Some(s)) => break Some(s),
            _ if start.elapsed() > Duration::from_secs(10) => break None,
            _ => std::thread::sleep(Duration::from_millis(20)),
        }
    };
    if done.is_none() {
        let _ = ran.0.kill();
        let _ = ran.0.wait();
    }
    let (mut said, mut err) = (String::new(), String::new());
    if done.is_some() {
        let _ = ran.0.stdout.take().map(|mut o| o.read_to_string(&mut said));
        let _ = ran.0.stderr.take().map(|mut o| o.read_to_string(&mut err));
    }
    let _ = std::fs::remove_dir_all(&dir);
    let want = format!("recursiond {} protocol {}", job.version, job.protocol);
    match done {
        Some(s) if s.success() && said.trim() == want => Ok(()),
        Some(s) if !s.success() => Err(format!("The new daemon doesn't run here ({s}): {}", err.trim())),
        Some(_) => Err(format!("The new daemon is another than meant: {} instead of {want}", said.trim())),
        None => Err("The new daemon doesn't say which it is".into()),
    }
}

/// An AppImage's variables name its files, which go when it is let go of.
pub fn clean(cmd: &mut Command) {
    for key in ["APPDIR", "APPIMAGE", "ARGV0", "OWD"] {
        cmd.env_remove(key);
    }
    let dir = std::env::var("APPDIR").ok().filter(|d| !d.is_empty());
    for (key, value) in std::env::vars_os() {
        let value = value.to_string_lossy();
        let of_it = |p: &str| p.contains("/.mount_") || dir.as_ref().is_some_and(|d| p.contains(d.as_str()));
        if of_it(&value) {
            let rest: Vec<&str> = value.split(':').filter(|p| !p.is_empty() && !of_it(p)).collect();
            if rest.is_empty() {
                cmd.env_remove(&key);
            } else {
                cmd.env(&key, rest.join(":"));
            }
        }
    }
}

/// Starts a daemon and waits until it answers; `new`: the version it is to be. One that doesn't is
/// ended, and the end of what it wrote is the reason given.
pub fn start(home: &Path, daemon: &Path, new: Option<&Job>) -> Result<(), String> {
    let path = home.join("daemon.log");
    let log = std::fs::File::options().create(true).append(true).open(&path).map_err(|e| format!("daemon.log: {e}"))?;
    let from = log.metadata().map_or(0, |m| m.len());
    let mut cmd = Command::new(daemon);
    clean(&mut cmd);
    // The usual folder isn't said: a daemon told one takes itself for a test's.
    if std::env::home_dir().map(|h| h.join(".recursion")).as_deref() == Some(home) {
        cmd.env_remove("RECURSION_HOME");
    } else {
        cmd.env("RECURSION_HOME", home);
    }
    if let Some(h) = std::env::home_dir() {
        cmd.current_dir(h);
    }
    cmd.stdin(Stdio::null()).stdout(log.try_clone().map_err(|e| e.to_string())?).stderr(log);
    unsafe {
        use std::os::unix::process::CommandExt;
        cmd.pre_exec(|| {
            libc::setsid();
            // It outlives this one, which ignores it.
            libc::signal(libc::SIGHUP, libc::SIG_DFL);
            Ok(())
        });
    }
    let mut ran = spawned(cmd)?;
    let pid = ran.0.id();
    let begun = Instant::now();
    let mut up: Option<Instant> = None;
    let why = loop {
        std::thread::sleep(Duration::from_millis(100));
        if let Ok(Some(s)) = ran.0.try_wait() {
            break format!("The daemon ended at once ({s})");
        }
        let there = told(home).is_some_and(|d| d.pid == pid && new.is_none_or(|j| j.version == d.version && j.protocol == d.protocol) && answers(&d));
        match (there, up) {
            // It answers, and still does a little later: one that falls over what it reads does so soon.
            (true, Some(t)) if t.elapsed() > Duration::from_secs(2) => return Ok(()),
            (true, None) => up = Some(Instant::now()),
            (true, _) => {}
            (false, _) => up = None,
        }
        if begun.elapsed() > PATIENCE {
            break format!("The daemon didn't answer within {} seconds", PATIENCE.as_secs());
        }
    };
    unsafe { libc::kill(pid as i32, libc::SIGTERM) };
    let start = Instant::now();
    while !matches!(ran.0.try_wait(), Ok(Some(_))) {
        if start.elapsed() > Duration::from_secs(5) {
            let _ = ran.0.kill();
            let _ = ran.0.wait();
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let said = std::fs::read(&path).unwrap_or_default();
    let said = String::from_utf8_lossy(said.get(from as usize..).unwrap_or_default()).into_owned();
    let last: Vec<&str> = said.lines().rev().filter(|l| !l.trim().is_empty()).take(5).collect();
    Err(format!("{why}\n{}", last.into_iter().rev().collect::<Vec<_>>().join("\n")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_is_at_work() {
        let state = json!({ "state": { "panels": { "a": { "title": "dev" }, "b": { "title": "rest" }, "t": { "title": "server" } } },
            "terms": { "t": { "alive": true, "fg": "node" }, "u": { "alive": true, "fg": "zsh" }, "v": { "alive": false, "fg": "vim" } } });
        let roster = json!({ "panels": {
            "a": [{ "alias": "claude", "status": "thinking" }, { "alias": "codex", "status": "idle" }, { "alias": "third", "status": "idle", "bg_tasks": [{}] }],
            "b": [{ "alias": "claude", "status": "idle", "bg_tasks": [] }] } });
        assert_eq!(at_work(&state, &roster).unwrap(), [json!({ "chat": "dev", "who": ["claude", "third"] }), json!({ "terminal": "server", "runs": "node" })]);
        assert!(at_work(&state, &json!({})).is_none(), "not said: not idle");
    }
}
