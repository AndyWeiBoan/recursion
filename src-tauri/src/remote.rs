//! Another computer's Recursion, over SSH: its daemon reached through a forwarded port, in a
//! window of its own. Everything (projects, chats, agents, terminals) is that computer's; this
//! app only opens the tunnel and shows the UI, as it does for the local daemon.

use super::{healthy, home, undo_appimage_env, DaemonInfo, PROTOCOL};
use serde::Serialize;
use std::collections::HashMap;
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};

/// The tunnels open, by the window they serve: closing the window closes its tunnel.
#[derive(Default)]
pub struct Tunnels(Mutex<HashMap<String, Child>>);

/// Where Recursion may be installed on the other computer, the app's own copy first; the
/// AppImage's copy in ~/.recursion/bin last (it is only refreshed when that app runs).
const FIND: &str = r#"for b in /Applications/Recursion.app/Contents/MacOS/recursiond "$HOME/Applications/Recursion.app/Contents/MacOS/recursiond" /usr/bin/recursiond /usr/lib/Recursion/recursiond "$HOME/.recursion/bin/recursiond"; do if [ -x "$b" ]; then echo "BIN $b"; break; fi; done
f="$HOME/.recursion/daemon.json"
if [ -f "$f" ]; then
  echo "INFO $(tr -d '\n' < "$f")"
  pid=$(sed -n 's/.*"pid": *\([0-9]*\).*/\1/p' "$f" | head -1)
  if [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null; then echo ALIVE; fi
fi"#;

fn ssh(host: &str) -> Command {
    let mut cmd = Command::new("ssh");
    // Never a password prompt nobody can answer: keys (or an agent) only.
    cmd.args(["-o", "BatchMode=yes", "-o", "ConnectTimeout=8", host]);
    if let Some(appdir) = std::env::var_os("APPDIR") {
        undo_appimage_env(&mut cmd, &appdir.to_string_lossy());
    }
    cmd.stdin(Stdio::null());
    cmd
}

/// What the other computer has: Recursion's daemon binary, and the daemon running there.
struct Found {
    bin: Option<String>,
    info: Option<DaemonInfo>,
    alive: bool,
}

fn look(host: &str) -> Result<Found, String> {
    let out = ssh(host).arg(FIND).output().map_err(|e| format!("ssh: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if err.is_empty() { format!("ssh exited with {}", out.status) } else { err });
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut f = Found { bin: None, info: None, alive: false };
    for line in text.lines() {
        if let Some(b) = line.strip_prefix("BIN ") {
            f.bin = Some(b.to_string());
        } else if let Some(j) = line.strip_prefix("INFO ") {
            f.info = serde_json::from_str(j).ok();
        } else if line == "ALIVE" {
            f.alive = true;
        }
    }
    Ok(f)
}

/// Hosts named in ~/.ssh/config (no patterns), to pick from.
fn config_hosts() -> Vec<String> {
    let Some(path) = dirs::home_dir().map(|h| h.join(".ssh").join("config")) else { return vec![] };
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let mut out: Vec<String> = vec![];
    for line in text.lines() {
        let mut words = line.split_whitespace();
        if !words.next().is_some_and(|w| w.eq_ignore_ascii_case("host")) {
            continue;
        }
        for h in words {
            if !h.contains(['*', '?', '!']) && !out.iter().any(|x| x == h) {
                out.push(h.to_string());
            }
        }
    }
    out
}

fn saved_path() -> std::path::PathBuf {
    home().join("remotes.json")
}

#[derive(Serialize)]
pub struct Remotes {
    saved: Vec<String>,
    config: Vec<String>,
}

#[tauri::command]
pub fn remote_list() -> Remotes {
    let saved = std::fs::read(saved_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    Remotes { saved, config: config_hosts() }
}

#[tauri::command]
pub fn remote_save(hosts: Vec<String>) -> Result<(), String> {
    let _ = std::fs::create_dir_all(home());
    std::fs::write(saved_path(), serde_json::to_vec_pretty(&hosts).unwrap()).map_err(|e| e.to_string())
}

/// One line of a connection test: which check, passed or not, and what was found.
#[derive(Serialize)]
pub struct Check {
    step: &'static str,
    ok: bool,
    detail: String,
}

/// Checks `host` without changing anything there: SSH gets in, Recursion is installed, its
/// daemon runs (if not, connecting starts it) and speaks this app's protocol.
#[tauri::command]
pub async fn remote_test(host: String) -> Vec<Check> {
    tauri::async_runtime::spawn_blocking(move || {
        let f = match look(&host) {
            Ok(f) => f,
            Err(e) => return vec![Check { step: "ssh", ok: false, detail: e }],
        };
        let mut out = vec![Check { step: "ssh", ok: true, detail: String::new() }];
        out.push(Check { step: "installed", ok: f.bin.is_some(), detail: f.bin.clone().unwrap_or_default() });
        let running = f.info.as_ref().filter(|_| f.alive);
        out.push(match running {
            Some(i) if i.protocol != PROTOCOL => Check { step: "protocol", ok: false, detail: i.version.clone() },
            Some(i) => Check { step: "daemon", ok: true, detail: i.version.clone() },
            None => Check { step: "stopped", ok: f.bin.is_some(), detail: String::new() },
        });
        out
    })
    .await
    .unwrap_or_default()
}

/// The daemon on `host`, started there if it isn't running.
fn remote_daemon(host: &str) -> Result<DaemonInfo, String> {
    let f = look(host)?;
    if let Some(i) = f.info.clone().filter(|_| f.alive) {
        return Ok(i);
    }
    let bin = f.bin.ok_or("Recursion isn't installed there")?;
    // In its login shell, so its agents find what the person's PATH has (Homebrew, mise…).
    let start = format!(r#"mkdir -p "$HOME/.recursion"; nohup "$SHELL" -lc 'exec "$0"' '{bin}' < /dev/null >> "$HOME/.recursion/daemon.log" 2>&1 &"#);
    let st = ssh(host).arg(start).status().map_err(|e| format!("ssh: {e}"))?;
    if !st.success() {
        return Err(format!("couldn't start recursiond there ({st})"));
    }
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(12) {
        std::thread::sleep(Duration::from_millis(600));
        let f = look(host)?;
        if let Some(i) = f.info.filter(|i| f.alive && i.pid != 0) {
            return Ok(i);
        }
    }
    Err("recursiond didn't start there within 12 seconds (see ~/.recursion/daemon.log there)".into())
}

/// Opens `host`'s Recursion in a new window: its daemon (started if need be), through a
/// forwarded port on this computer.
#[tauri::command]
pub async fn remote_connect(app: tauri::AppHandle, host: String) -> Result<(), String> {
    let h = host.clone();
    let (child, port, info) = tauri::async_runtime::spawn_blocking(move || -> Result<(Child, u16, DaemonInfo), String> {
        let info = remote_daemon(&h)?;
        if info.protocol != PROTOCOL {
            return Err(format!("its Recursion ({}) doesn't match this one: update one of them", info.version));
        }
        let port = std::net::TcpListener::bind("127.0.0.1:0").and_then(|l| l.local_addr()).map_err(|e| e.to_string())?.port();
        let mut child = ssh(&h)
            .args(["-N", "-o", "ExitOnForwardFailure=yes", "-o", "ServerAliveInterval=15", "-L", &format!("{port}:127.0.0.1:{}", info.port)])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("ssh: {e}"))?;
        let local = DaemonInfo { port, ..info.clone() };
        let t = Instant::now();
        while !healthy(&local) {
            if t.elapsed() > Duration::from_secs(10) || child.try_wait().ok().flatten().is_some() {
                let _ = child.kill();
                return Err("the tunnel didn't come up".into());
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        Ok((child, port, info))
    })
    .await
    .map_err(|e| e.to_string())??;

    let label = format!("remote-{}", host.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect::<String>());
    // Already open: its old tunnel goes, the window is shown again on the new one.
    if let Some(w) = app.get_webview_window(&label) {
        let _ = w.destroy();
    }
    let q = format!("index.html?port={port}&token={}&remote={}", info.token, enc(&host));
    let win = WebviewWindowBuilder::new(&app, &label, WebviewUrl::App(q.into()))
        .title(format!("Recursion — {host}"))
        .inner_size(1280.0, 840.0)
        .build()
        .map_err(|e| e.to_string())?;
    app.state::<Tunnels>().0.lock().unwrap().insert(label.clone(), child);
    let a = app.clone();
    win.on_window_event(move |e| {
        if let tauri::WindowEvent::Destroyed = e {
            if let Some(mut c) = a.state::<Tunnels>().0.lock().unwrap().remove(&label) {
                let _ = c.kill();
                let _ = c.wait();
            }
        }
    });
    Ok(())
}

fn enc(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~@".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// The app quitting: every tunnel goes with it.
pub fn close_all(app: &tauri::AppHandle) {
    for (_, mut c) in app.state::<Tunnels>().0.lock().unwrap().drain() {
        let _ = c.kill();
    }
}
