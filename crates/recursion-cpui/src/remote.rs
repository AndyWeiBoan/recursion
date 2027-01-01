//! Another computer's Recursion, over SSH: its daemon reached through a forwarded port, in a window
//! of its own (`--remote <host>`). Its projects, chats, agents and terminals are that computer's; what
//! of its files is looked at here is fetched to this one first.

use base64::Engine;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, OnceLock};
use crate::sys::time::{Duration, Instant};

const PROTOCOL: &str = env!("PROTOCOL");

/// Where Recursion may be installed on the other computer, the app's own copy first; the AppImage's in
/// ~/.recursion/bin last (it is only refreshed when that app runs).
const FIND: &str = r#"for b in /Applications/Recursion.app/Contents/MacOS/recursiond "$HOME/Applications/Recursion.app/Contents/MacOS/recursiond" /usr/bin/recursiond /usr/lib/Recursion/recursiond "$HOME/.recursion/bin/recursiond"; do if [ -x "$b" ]; then echo "BIN $b"; break; fi; done
f="$HOME/.recursion/daemon.json"
if [ -f "$f" ]; then
  echo "INFO $(tr -d "\n" < "$f")"
  pid=$(tr -d "\n" < "$f" | sed -n "s/.*\"pid\": *\([0-9]*\).*/\1/p")
  if [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null; then
    if command -v ps >/dev/null 2>&1; then
      case "$(ps -p "$pid" -o comm= 2>/dev/null)" in *recursiond*) echo ALIVE;; esac
    else echo ALIVE; fi
  fi
fi"#;

/// Whether it can be a computer's name, and not something else to ssh.
pub fn named(host: &str) -> bool {
    !host.is_empty() && !host.starts_with('-') && !host.chars().any(|c| c.is_whitespace() || c.is_control())
}

fn ssh(host: &str, more: &[&str]) -> Command {
    let mut c = Command::new("ssh");
    // Never a password asked for where nobody can answer: keys, or an agent that has them.
    // What the person has it do on the way in by hand isn't for us.
    c.args(["-o", "BatchMode=yes", "-o", "ConnectTimeout=8", "-o", "RemoteCommand=none", "-o", "RequestTTY=no"]).args(more).args(["--", host]);
    c.stdin(Stdio::null());
    c
}

/// In a plain shell, whichever one the person has there.
fn plain(script: &str) -> String {
    format!("sh -c '{}'", script.replace('\'', r"'\''"))
}

/// What a failed ssh said, and what can be done about it.
fn wrong(host: &str, err: &str) -> String {
    let err = err.trim();
    let do_ = if err.contains("Host key verification failed") {
        tr!("還沒信任過這台：先在終端機跑一次 ssh {host}，確認後再試。")
    } else if err.contains("Permission denied") {
        tr!("金鑰進不去：先確認在終端機跑 ssh {host} 不用打密碼就能登入。")
    } else {
        return err.lines().last().unwrap_or(tr!("SSH 沒有說原因")).into();
    };
    // Its last words say it; what goes before is often a page long.
    format!("{do_}\n{}", err.lines().last().unwrap_or_default())
}

/// What the other computer has: the daemon's program, and the one that runs.
#[derive(Debug, Default)]
struct Found {
    bin: Option<String>,
    info: Option<Value>,
}

fn found(said: &str) -> Found {
    let (mut f, mut alive) = (Found::default(), false);
    // Others' lines may stand between: a shell there may greet.
    for l in said.lines() {
        if let Some(b) = l.strip_prefix("BIN ") {
            f.bin = Some(b.into());
        } else if let Some(j) = l.strip_prefix("INFO ") {
            f.info = serde_json::from_str(j).ok();
        } else if l == "ALIVE" {
            alive = true;
        }
    }
    f.info.take_if(|_| !alive);
    f
}

fn find(host: &str) -> Result<Found, String> {
    let out = ssh(host, &[]).arg(plain(FIND)).output().map_err(|e| format!("ssh: {e}"))?;
    if !out.status.success() {
        return Err(wrong(host, &String::from_utf8_lossy(&out.stderr)));
    }
    Ok(found(&String::from_utf8_lossy(&out.stdout)))
}

fn version(i: &Value) -> &str {
    i["version"].as_str().unwrap_or("?")
}

fn fits(i: &Value) -> bool {
    i["protocol"].to_string() == PROTOCOL
}

fn mismatch(i: &Value) -> String {
    tr!("那台的 Recursion（{}）跟這台的版本不相容，請更新其中一台", version(i))
}

/// One line of a test.
#[derive(Debug, Clone, PartialEq)]
pub struct Check {
    pub ok: bool,
    pub text: String,
}

/// Whether `host` can be joined, step by step. Nothing is changed there.
pub fn test(host: &str) -> Vec<Check> {
    if !named(host) {
        return vec![Check { ok: false, text: tr!("這不是主機的名字").into() }];
    }
    match find(host) {
        Err(e) => vec![Check { ok: false, text: tr!("SSH 連不上：{e}") }],
        Ok(f) => checks(&f),
    }
}

fn checks(f: &Found) -> Vec<Check> {
    let mut all = vec![Check { ok: true, text: tr!("SSH 連得上").into() }];
    let mut say = |ok, text: String| all.push(Check { ok, text });
    match (&f.info, &f.bin) {
        (Some(i), _) if !fits(i) => say(false, mismatch(i)),
        (Some(i), _) => say(true, tr!("Recursion 正在執行（{}）", version(i))),
        (None, Some(b)) => {
            say(true, tr!("已安裝 Recursion：{b}"));
            say(true, tr!("Recursion 沒在執行，連線時會幫你啟動").into());
        }
        (None, None) => say(false, tr!("那台沒找到 Recursion，請先安裝").into()),
    }
    all
}

/// The daemon on `host`, started there if none runs and it is ours to `start`.
fn daemon(host: &str, start: bool) -> Result<Value, String> {
    let f = find(host)?;
    if let Some(i) = f.info {
        return Ok(i);
    }
    if !start {
        return Err(tr!("那台的 Recursion 停了，等它重新啟動…").into());
    }
    let bin = f.bin.ok_or(tr!("那台沒找到 Recursion，請先安裝"))?;
    // In its login shell, so that its agents find what the person's PATH has (Homebrew, mise…).
    let start = format!(r#"mkdir -p "$HOME/.recursion"; nohup "${{SHELL:-sh}}" -lc "exec \"{bin}\"" < /dev/null >> "$HOME/.recursion/daemon.log" 2>&1 &"#);
    let out = ssh(host, &[]).arg(plain(&start)).output().map_err(|e| format!("ssh: {e}"))?;
    if !out.status.success() {
        return Err(wrong(host, &String::from_utf8_lossy(&out.stderr)));
    }
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(15) {
        crate::sys::thread::sleep(Duration::from_millis(400));
        if let Some(i) = find(host)?.info {
            return Ok(i);
        }
    }
    Err(tr!("那台的 Recursion 15 秒內沒有啟動，原因在那台的 ~/.recursion/daemon.log").into())
}

/// The tunnel, and its daemon as reached through it. Ends when this program does, however it does:
/// what runs there waits for words that then never come, and ssh ends with it.
struct Tunnel(Child, Value);

impl Drop for Tunnel {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn tunnel(host: &str, start: bool) -> Result<Tunnel, String> {
    let mut info = daemon(host, start)?;
    if !fits(&info) {
        return Err(mismatch(&info));
    }
    let port = std::net::TcpListener::bind("127.0.0.1:0").and_then(|l| l.local_addr()).map_err(|e| e.to_string())?.port();
    let to = format!("127.0.0.1:{port}:127.0.0.1:{}", info["port"]);
    // A line of its own: one shared with others (ControlMaster) would keep the port after us.
    let child = ssh(host, &["-S", "none", "-o", "ServerAliveInterval=10", "-o", "ServerAliveCountMax=3", "-L", &to])
        .arg("cat").stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|e| format!("ssh: {e}"))?;
    info["port"] = port.into();
    let mut t = Tunnel(child, info);
    let since = Instant::now();
    while !healthy(&t.1) {
        if since.elapsed() > Duration::from_secs(12) || t.0.try_wait().is_ok_and(|s| s.is_some()) {
            return Err(tr!("SSH 連上了，但那台的 Recursion 沒有回應").into());
        }
        crate::sys::thread::sleep(Duration::from_millis(150));
    }
    Ok(t)
}

fn healthy(i: &Value) -> bool {
    get(i, "/health", "", None, Duration::from_secs(5)).is_ok_and(|a| a.0 == 200)
}

/// In a browser: the daemon it was opened from is its other computer. Its address is the page's, but
/// for a page of its own (`?port=…&token=…`). The token is remembered and taken out of the address.
#[cfg(target_arch = "wasm32")]
pub fn page() -> String {
    const KEPT: &str = "recursion.token";
    let w = web_sys::window().unwrap();
    let (l, store) = (w.location(), w.local_storage().ok().flatten());
    let q = l.search().unwrap_or_default();
    let of = |k: &str| q.trim_start_matches('?').split('&').find_map(|p| p.strip_prefix(k)?.strip_prefix('=')).unwrap_or_default().to_string();
    let (port, mut token) = (of("port"), of("token"));
    let host = if port.is_empty() { l.host().unwrap_or_default() } else { format!("127.0.0.1:{port}") };
    if port.is_empty() {
        if token.is_empty() {
            token = store.and_then(|s| s.get_item(KEPT).ok().flatten()).unwrap_or_default();
        } else {
            let _ = store.map(|s| s.set_item(KEPT, &token));
            let _ = w.history().map(|h| h.replace_state_with_url(&wasm_bindgen::JsValue::NULL, "", Some(&l.pathname().unwrap_or_default())));
        }
    }
    let line = Line { daemon: Some(serde_json::json!({ "host": host, "token": token })), why: String::new() };
    let _ = FAR.set(Far { host: host.clone(), files: "/files".into(), line: Mutex::new(line), asked: Default::default() });
    host
}

/// Where something of the daemon is, its token in it: `http` or `ws`, as safe as the page is.
#[cfg(target_arch = "wasm32")]
pub fn address(kind: &str, path: &str, query: &str) -> String {
    let d = daemon_there().and_then(Result::ok).unwrap_or_default();
    let safe = web_sys::window().and_then(|w| w.location().protocol().ok()).is_some_and(|p| p == "https:");
    format!("{kind}{}://{}{path}?token={}{query}", if safe { "s" } else { "" }, d["host"].as_str().unwrap_or_default(), d["token"].as_str().unwrap_or_default())
}

/// Of a copy: its chat, and its path there.
#[cfg(target_arch = "wasm32")]
pub fn there(copy: &Path) -> Option<(String, String)> {
    let (chat, there) = parts(copy)?;
    Some((chat.file_name()?.to_string_lossy().into_owned(), there.to_string_lossy().into_owned()))
}

/// Where a player reads a copy's file: in an element of the page, which no history keeps.
#[cfg(target_arch = "wasm32")]
pub fn file(copy: &Path) -> Option<String> {
    let (panel, path) = there(copy)?;
    Some(address("http", "/file", &format!("&panel={}&path={}", escaped(&panel), escaped(&path))))
}

/// Where a file of the person's is sent, for a chat.
#[cfg(target_arch = "wasm32")]
pub fn upload(panel: &str, name: &str) -> String {
    address("http", "/file", &format!("&panel={}&name={}", escaped(panel), escaped(name)))
}

/// Where the one file of a ticket is, without the daemon's token.
#[cfg(target_arch = "wasm32")]
pub fn ticket(id: &str) -> String {
    let all = address("http", "/file", "");
    format!("{}?ticket={}", all.split('?').next().unwrap_or_default(), escaped(id))
}

/// As below, without holding the page.
#[cfg(target_arch = "wasm32")]
async fn fetched(path: &str, query: &str, from: u64) -> Option<(u16, Option<u64>, Vec<u8>)> {
    use wasm_bindgen::JsCast;
    use wasm_bindgen_futures::JsFuture;
    let o = web_sys::RequestInit::new();
    let h = web_sys::Headers::new().ok()?;
    h.set("Range", &format!("bytes={from}-")).ok()?;
    o.set_headers(&h);
    let r = JsFuture::from(web_sys::window()?.fetch_with_str_and_init(&address("http", path, query), &o)).await.ok()?;
    let r: web_sys::Response = r.dyn_into().ok()?;
    let whole = r.headers().get("content-range").ok().flatten().and_then(|c| c.rsplit('/').next()?.parse().ok());
    let body = JsFuture::from(r.array_buffer().ok()?).await.ok()?;
    Some((r.status(), whole, js_sys::Uint8Array::new(&body).to_vec()))
}

/// Has the file here, as it is there now.
#[cfg(target_arch = "wasm32")]
pub async fn came(path: &Path) -> Result<(), String> {
    let Some(far) = FAR.get() else { return Ok(()) };
    let Some((chat, there)) = parts(path) else { return Ok(()) };
    let query = format!("&panel={}&path={}", escaped(&chat.file_name().unwrap_or_default().to_string_lossy()), escaped(&there.to_string_lossy()));
    let mut all = vec![];
    let r = loop {
        match fetched("/file", &query, all.len() as u64).await {
            Some((200, _, b)) => {
                all = b;
                break Ok(());
            }
            Some((206, Some(n), b)) if !b.is_empty() => {
                all.extend(b);
                // No picture is larger, and of words the first are shown.
                if all.len() as u64 >= n || all.len() > 64 << 20 {
                    break Ok(());
                }
            }
            Some((416, Some(0), _)) => break Ok(()),
            Some(_) => break Err(tr!("檔案不在了：{path}", path = there.display())),
            None => break Err(tr!("還沒連上 {}", far.host)),
        }
    };
    if r.is_ok() {
        let _ = crate::sys::fs::write(path, all);
    }
    let mut a = far.asked.lock().unwrap();
    a.coming.remove(path);
    a.came.insert(path.into(), (Instant::now(), r.clone()));
    r
}

/// Its answer: the code, how large the whole is if it says, and the body. HTTP as plain as can be:
/// the other end is always our own daemon.
fn get(i: &Value, path: &str, query: &str, from: Option<u64>, wait: Duration) -> std::io::Result<(u16, Option<u64>, Vec<u8>)> {
    let bad = |what: &str| std::io::Error::other(what.to_string());
    let port = i["port"].as_u64().and_then(|p| u16::try_from(p).ok()).ok_or(bad("port"))?;
    let mut s = TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_secs(3))?;
    s.set_read_timeout(Some(wait))?;
    s.set_write_timeout(Some(wait))?;
    let range = from.map_or(String::new(), |n| format!("Range: bytes={n}-\r\n"));
    s.write_all(format!("GET {path}?token={}{query} HTTP/1.1\r\nHost: 127.0.0.1\r\n{range}Connection: close\r\n\r\n", i["token"].as_str().unwrap_or_default()).as_bytes())?;
    let mut all = Vec::new();
    s.read_to_end(&mut all)?;
    let end = all.windows(4).position(|w| w == b"\r\n\r\n").ok_or(bad("no answer"))?;
    let head = String::from_utf8_lossy(&all[..end]).to_ascii_lowercase();
    let of = |k: &str| head.lines().find_map(|l| l.strip_prefix(k)).map(str::trim);
    let code = head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).ok_or(bad("no answer"))?;
    let whole = of("content-range:").and_then(|r| r.rsplit('/').next()?.parse().ok());
    let body = all.split_off(end + 4);
    if of("content-length:").and_then(|n| n.parse().ok()).is_some_and(|n: usize| n != body.len()) {
        return Err(bad("cut off"));
    }
    Ok((code, whole, body))
}

/// The other computer, in a window that is of one.
struct Far {
    host: String,
    /// Where its files are kept to be looked at: `<chat>/<its path there>`.
    files: PathBuf,
    line: Mutex<Line>,
    asked: Mutex<Asked>,
}

#[derive(Default)]
struct Line {
    /// Its daemon through the tunnel, while there is one.
    daemon: Option<Value>,
    /// Why there isn't.
    why: String,
}

#[derive(Default)]
struct Asked {
    /// Files on their way, and those that came or failed, and when.
    coming: HashSet<PathBuf>,
    came: HashMap<PathBuf, (Instant, Result<(), String>)>,
}

static FAR: OnceLock<Far> = OnceLock::new();

/// Whether this window is another computer's.
pub fn on() -> bool {
    FAR.get().is_some()
}

/// The other computer's name.
#[cfg(target_arch = "wasm32")]
pub fn host() -> String {
    FAR.get().map_or(String::new(), |f| f.host.clone())
}

/// Its daemon through the tunnel, or why there is none.
pub fn daemon_there() -> Option<Result<Value, String>> {
    let l = FAR.get()?.line.lock().unwrap();
    Some(l.daemon.clone().ok_or_else(|| l.why.clone()))
}

/// A name as a folder's.
fn folder(host: &str) -> String {
    host.bytes().enumerate().map(|(i, b)| if b.is_ascii_alphanumeric() || b"-_@".contains(&b) || (b == b'.' && i > 0) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// The window's own folder: it looks at first as the Recursion here does.
fn settle(base: &Path, host: &str) -> std::io::Result<PathBuf> {
    let home = base.join("remotes").join(folder(host));
    let files = home.join("files");
    crate::sys::fs::create_dir_all(&files)?;
    #[cfg(unix)]
    crate::sys::fs::set_permissions(&home, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    let prefs = home.join("cpui.json");
    if !prefs.exists() {
        let of: Option<Value> = crate::sys::fs::read(base.join("cpui.json")).ok().and_then(|b| serde_json::from_slice(&b).ok());
        if let Some(Value::Object(mut p)) = of {
            p.retain(|k, _| ["theme", "font", "lang", "mono", "term_px", "term_dark", "side", "zoom"].contains(&k.as_str()));
            crate::sys::fs::write(&prefs, Value::Object(p).to_string())?;
        }
    }
    // Copies not looked at anew for a week go.
    let _ = crate::sys::thread::Builder::new().name("sweep".into()).spawn(move || sweep(&files, Duration::from_secs(7 * 24 * 3600)));
    Ok(home)
}

/// Takes what is older away from a folder of copies, and the folders left empty.
fn sweep(dir: &Path, old: Duration) {
    for e in crate::sys::fs::read_dir(dir).into_iter().flatten().flatten() {
        // Itself, not what a link leads to.
        let Ok(m) = e.path().symlink_metadata() else { continue };
        if m.is_dir() {
            sweep(&e.path(), old);
            let _ = crate::sys::fs::remove_dir(e.path());
        } else if m.modified().ok().and_then(|t| t.elapsed().ok()).is_some_and(|t| t > old) {
            let _ = crate::sys::fs::remove_file(e.path());
        }
    }
}

/// This window is `host`'s: its folder beside `base`'s data. The line is made in the background, and
/// again whenever it drops.
pub fn begin(base: &Path, host: &str) -> std::io::Result<PathBuf> {
    if !named(host) {
        return Err(std::io::Error::other(format!("not a host: {host}")));
    }
    let home = settle(base, host)?;
    let far = Far { host: host.into(), files: home.join("files"), line: Mutex::new(Line { daemon: None, why: tr!("正在連到 {host}…") }), asked: Default::default() };
    let far = FAR.get_or_init(|| far);
    crate::sys::thread::Builder::new().name("tunnel".into()).spawn(move || keep_line(far))?;
    Ok(home)
}

fn keep_line(far: &'static Far) {
    // One that was there and stopped may be changed for a newer one by its updater, which another
    // begun meanwhile would be in the way of: it has a while to come back by itself.
    const ITSELF: Duration = Duration::from_secs(40);
    let (mut wait, mut left) = (2, None::<Instant>);
    loop {
        match tunnel(&far.host, left.is_none_or(|t| t.elapsed() > ITSELF)) {
            Ok(mut t) => {
                *far.line.lock().unwrap() = Line { daemon: Some(t.1.clone()), why: String::new() };
                wait = 2;
                // Its daemon started anew is at another port; a computer that slept left a dead line.
                let mut silent = 0;
                while silent < 2 && t.0.try_wait().is_ok_and(|s| s.is_none()) {
                    crate::sys::thread::sleep(Duration::from_secs(3));
                    silent = if healthy(&t.1) { 0 } else { silent + 1 };
                }
                *far.line.lock().unwrap() = Line { daemon: None, why: tr!("跟 {} 的連線斷了，正在重連…", far.host) };
                left = Some(Instant::now());
            }
            Err(e) => {
                far.line.lock().unwrap().why = e;
                crate::sys::thread::sleep(Duration::from_secs(wait));
                wait = (wait * 2).min(15);
            }
        }
    }
}

/// Where a chat's files begin, of a project in `cwd`: there when this computer is the one, else where
/// their copies are.
pub fn root(panel: &str, cwd: &str) -> PathBuf {
    // Tests have a far computer beside chats that are here.
    match FAR.get().filter(|_| !cfg!(test) || panel.starts_with("far")) {
        Some(f) => at(&f.files.join(panel), cwd),
        None => cwd.into(),
    }
}

/// `path` as a chat says it, from its `root`.
pub fn at(root: &Path, path: &str) -> PathBuf {
    let Some((top, _)) = parts(root) else { return root.join(path) };
    let mut to = if path.starts_with('/') { top.clone() } else { root.to_path_buf() };
    for c in Path::new(path).components() {
        match c {
            Component::Normal(n) => to.push(n),
            // Never out of the chat's own.
            Component::ParentDir if to != top => drop(to.pop()),
            _ => {}
        }
    }
    to
}

/// Of a copy: its chat's folder, and its path there.
fn parts(copy: &Path) -> Option<(PathBuf, PathBuf)> {
    let files = &FAR.get()?.files;
    let mut rest = copy.strip_prefix(files).ok()?.components();
    let chat = rest.next()?;
    Some((files.join(chat), Path::new("/").join(rest.as_path())))
}

/// Whether it is a copy of the other computer's, and not a file of this one.
pub fn is_copy(path: &Path) -> bool {
    parts(path).is_some()
}

impl Far {
    /// Fetches a file, if it isn't as the copy is.
    fn fetch(&self, copy: &Path) -> Result<(), String> {
        let Some((chat, there)) = parts(copy) else { return Ok(()) };
        let Some(d) = self.line.lock().unwrap().daemon.clone() else {
            // An older copy will do meanwhile.
            return if copy.is_file() { Ok(()) } else { Err(tr!("還沒連上 {}", self.host)) };
        };
        let query = format!("&panel={}&path={}", escaped(&chat.file_name().unwrap_or_default().to_string_lossy()), escaped(&there.to_string_lossy()));
        let one = |from: u64| get(&d, "/file", &query, Some(from), Duration::from_secs(60)).map_err(|e| tr!("從 {} 讀不到檔案：{e}", self.host));
        let (code, whole, body) = one(0)?;
        let whole = match (code, whole) {
            (200, _) => body.len() as u64,
            (206, Some(n)) => n,
            // It has nothing in it.
            (416, Some(0)) => 0,
            _ => {
                let _ = crate::sys::fs::remove_file(copy);
                return Err(tr!("檔案不在了：{path}", path = there.display()));
            }
        };
        let body = if whole == 0 { vec![] } else { body };
        if same(copy, whole, &body) {
            return Ok(());
        }
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let dir = copy.parent().unwrap();
        // Kept apart until whole: two may fetch the same.
        let tmp = dir.join(format!(".{}-{}.part", crate::sys::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        let put = || -> Result<(), String> {
            let e = |e: std::io::Error| e.to_string();
            crate::sys::fs::create_dir_all(dir).map_err(e)?;
            let mut f = crate::sys::fs::File::create(&tmp).map_err(e)?;
            f.write_all(&body).map_err(e)?;
            let mut got = body.len() as u64;
            while got < whole {
                let (code, now, more) = one(got)?;
                if code != 206 || more.is_empty() || now != Some(whole) {
                    return Err(tr!("檔案在下載時變了，再試一次").into());
                }
                f.write_all(&more).map_err(e)?;
                got += more.len() as u64;
            }
            drop(f);
            crate::sys::fs::rename(&tmp, copy).map_err(e)
        };
        put().inspect_err(|_| drop(crate::sys::fs::remove_file(&tmp)))
    }
}

/// Whether the copy is as large, and begins and so likely goes on the same.
fn same(copy: &Path, whole: u64, begins: &[u8]) -> bool {
    let mut had = vec![0; begins.len()];
    copy.metadata().is_ok_and(|m| m.is_file() && m.len() == whole) && crate::sys::fs::File::open(copy).and_then(|mut f| f.read_exact(&mut had)).is_ok() && had == begins
}

fn escaped(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// Has the file here, as it is there now: waits for it, so never where the window is drawn. A file of
/// this computer is.
pub fn ready(path: &Path) -> Result<(), String> {
    let Some(far) = FAR.get().filter(|_| is_copy(path)) else { return Ok(()) };
    // Many ask at once for one just fetched.
    if let Some((at, r)) = far.asked.lock().unwrap().came.get(path) {
        if at.elapsed() < Duration::from_secs(3) {
            return r.clone();
        }
    }
    // A page can't wait: `came` has to have fetched it before.
    #[cfg(target_arch = "wasm32")]
    return if crate::sys::is_file(path) { Ok(()) } else { Err(tr!("還沒連上 {}", far.host)) };
    #[cfg(not(target_arch = "wasm32"))]
    {
        let r = far.fetch(path);
        far.asked.lock().unwrap().came.insert(path.into(), (Instant::now(), r.clone()));
        r
    }
}

/// The same without waiting: nothing yet while it is on its way, and `waker` once it came. Asked for
/// again when that was a while ago.
pub fn want(path: &Path, waker: cpui::Waker) -> Option<Result<(), String>> {
    let Some(far) = FAR.get().filter(|_| is_copy(path)) else { return Some(Ok(())) };
    let mut a = far.asked.lock().unwrap();
    let had = a.came.get(path).cloned();
    if had.as_ref().is_none_or(|(at, _)| at.elapsed() > Duration::from_secs(15)) && a.coming.insert(path.into()) {
        let path = path.to_path_buf();
        #[cfg(target_arch = "wasm32")]
        crate::sys::later(async move {
            let _ = came(&path).await;
            waker.wake();
        });
        #[cfg(not(target_arch = "wasm32"))]
        let _ = crate::sys::thread::Builder::new().name("fetch".into()).spawn(move || {
            let r = far.fetch(&path);
            let mut a = far.asked.lock().unwrap();
            a.coming.remove(&path);
            a.came.insert(path, (Instant::now(), r));
            drop(a);
            waker.wake();
        });
    }
    had.map(|c| c.1)
}

/// When a file was written, or its copy last came to a page, which isn't told.
#[cfg(not(target_arch = "wasm32"))]
pub type When = std::time::SystemTime;
#[cfg(target_arch = "wasm32")]
pub type When = Instant;

pub fn when(path: &Path) -> Option<When> {
    #[cfg(target_arch = "wasm32")]
    return FAR.get()?.asked.lock().unwrap().came.get(path).map(|c| c.0);
    #[cfg(not(target_arch = "wasm32"))]
    return path.metadata().and_then(|m| m.modified()).ok();
}

/// The names in ~/.ssh/config, without its patterns and where code is kept.
fn config(text: &str) -> Vec<String> {
    const CODE: [&str; 5] = ["github.com", "ssh.github.com", "gitlab.com", "bitbucket.org", "codeberg.org"];
    let mut all: Vec<String> = vec![];
    for l in text.lines() {
        let mut words = l.split(|c: char| c.is_whitespace() || c == '=').filter(|w| !w.is_empty());
        if words.next().is_some_and(|w| w.eq_ignore_ascii_case("host")) {
            for h in words.take_while(|w| !w.starts_with('#')).map(|w| w.trim_matches('"')).filter(|h| named(h) && !h.contains(['*', '?', '!']) && !CODE.contains(h)) {
                if !all.iter().any(|x| x == h) {
                    all.push(h.into());
                }
            }
        }
    }
    all
}

pub fn config_hosts() -> Vec<String> {
    std::env::home_dir().and_then(|h| crate::sys::fs::read_to_string(h.join(".ssh/config")).ok()).map_or(vec![], |t| config(&t))
}

/// The hosts kept, in the app's own list.
pub fn saved(base: &Path) -> Vec<String> {
    crate::sys::fs::read(base.join("remotes.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn save(base: &Path, hosts: &[String]) -> std::io::Result<()> {
    crate::view::keep(&base.join("remotes.json"), &serde_json::to_vec_pretty(hosts)?)
}

/// A picture of this computer, to be sent to the other one: only pictures can be.
pub fn picture(panel: &str, path: &Path) -> Option<Value> {
    let kind = path.extension()?.to_string_lossy().to_lowercase();
    let mime = match kind.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        _ => return None,
    };
    let b = crate::sys::fs::read(path).ok()?;
    Some(serde_json::json!({ "t": "image_paste", "panel": panel, "data": base64::engine::general_purpose::STANDARD.encode(b), "mime": mime }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn dir(name: &str) -> PathBuf {
        let d = crate::sys::temp_dir().join(format!("recursion-remote-{name}-{}", crate::sys::id()));
        let _ = crate::sys::fs::remove_dir_all(&d);
        crate::sys::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn names_of_hosts() {
        let text = "Host a b *.lan !c github.com\n  HostName x\nhost=d\nHost \"e\" a # f\nMatch host z\n";
        assert_eq!(config(text), ["a", "b", "d", "e"]);
        assert!(named("me@box") && named("ssh://me@box:22"));
        // Never something ssh would do for it.
        assert!(!named("-oProxyCommand=x") && !named("a b") && !named(""));
        assert_eq!((folder("me@a.b"), folder(".."), folder("a/b")), ("me@a.b".into(), "%2E.".into(), "a%2Fb".into()));
    }

    /// What is looked for there, by a shell as it is there.
    #[test]
    fn finds_what_is_there() {
        let home = dir("find");
        let look = || {
            let out = Command::new("sh").args(["-c", &plain(FIND)]).env("HOME", &home).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
            found(&format!("Welcome!\n{}", String::from_utf8_lossy(&out.stdout)))
        };
        let bin = home.join(".recursion/bin/recursiond");
        crate::sys::fs::create_dir_all(bin.parent().unwrap()).unwrap();
        // One installed here too would be found before it.
        let own = Path::new("/usr/bin/recursiond").exists() || Path::new("/Applications/Recursion.app").exists();
        if !own {
            assert!(look().bin.is_none());
            assert_eq!(checks(&look()).last().unwrap(), &Check { ok: false, text: "那台沒找到 Recursion，請先安裝".into() });
        }
        crate::sys::fs::copy("/bin/sleep", &bin).unwrap();
        let say = |pid: u32, protocol: &str| crate::sys::fs::write(home.join(".recursion/daemon.json"), format!("{{\n  \"pid\": {pid},\n  \"port\": 1,\n  \"version\": \"9.9\",\n  \"protocol\": {protocol}\n}}\n")).unwrap();
        // Another program has its number by now.
        say(crate::sys::id(), PROTOCOL);
        let f = look();
        assert!(f.info.is_none() && f.bin.is_some());
        assert!(checks(&f).iter().all(|c| c.ok), "it is started when joined");
        if !own {
            assert_eq!(f.bin.as_deref(), bin.to_str());
        }
        let mut runs = Command::new(&bin).arg("30").spawn().unwrap();
        say(runs.id(), PROTOCOL);
        let f = look();
        assert_eq!(f.info.as_ref().map(version), Some("9.9"));
        assert!(checks(&f).iter().all(|c| c.ok));
        say(runs.id(), "1");
        assert!(!checks(&look()).last().unwrap().ok);
        runs.kill().unwrap();
        runs.wait().unwrap();
        crate::sys::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn says_what_to_do() {
        assert!(wrong("x1", "@@@\nHost key verification failed.\r\n").contains("ssh x1"));
        assert!(wrong("x1", "me@x1: Permission denied (publickey).").contains("Permission denied"));
        assert_eq!(wrong("x1", "banner\nssh: connect to host x1 port 22: No route to host\n"), "ssh: connect to host x1 port 22: No route to host");
    }

    #[test]
    fn begins_as_the_one_here() {
        let base = dir("base");
        crate::sys::fs::write(base.join("cpui.json"), r#"{ "theme": "t", "zoom": 1.25, "folded": ["s"] }"#).unwrap();
        let home = settle(&base, "me@x1").unwrap();
        let has = || -> Value { serde_json::from_slice(&crate::sys::fs::read(home.join("cpui.json")).unwrap()).unwrap() };
        assert_eq!(has(), json!({ "theme": "t", "zoom": 1.25 }));
        // Its own from then on.
        crate::sys::fs::write(home.join("cpui.json"), "{}").unwrap();
        settle(&base, "me@x1").unwrap();
        assert_eq!(has(), json!({}));
        crate::sys::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn old_copies_go() {
        let d = dir("sweep");
        crate::sys::fs::create_dir_all(d.join("a/b")).unwrap();
        crate::sys::fs::write(d.join("a/b/old"), "").unwrap();
        sweep(&d, Duration::from_secs(60));
        assert!(d.join("a/b/old").exists());
        sweep(&d, Duration::ZERO);
        assert!(d.exists() && !d.join("a").exists());
        crate::sys::fs::remove_dir_all(d).unwrap();
    }

    /// A daemon's `/file`, as recursiond answers: at most 5 bytes a time.
    fn server(files: std::sync::Arc<Mutex<HashMap<String, Vec<u8>>>>) -> u16 {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        crate::sys::thread::spawn(move || {
            for mut s in l.incoming().flatten() {
                let mut b = [0; 2048];
                let n = s.read(&mut b).unwrap();
                let q = String::from_utf8_lossy(&b[..n]).into_owned();
                let path = q.split("&path=").nth(1).unwrap().split(' ').next().unwrap().to_string();
                let from: usize = q.split("bytes=").nth(1).unwrap().split('-').next().unwrap().parse().unwrap();
                let files = files.lock().unwrap();
                let (head, body) = match files.get(&path) {
                    None => ("404 Not Found\r\n".to_string(), &b"gone"[..]),
                    Some(f) if f.is_empty() => ("416 Range Not Satisfiable\r\nContent-Range: bytes */0\r\n".into(), &[][..]),
                    Some(f) => (format!("206 Partial Content\r\nContent-Range: bytes {from}-{}/{}\r\n", (from + 5).min(f.len()) - 1, f.len()), &f[from..(from + 5).min(f.len())]),
                };
                let _ = write!(s, "HTTP/1.1 {head}Content-Length: {}\r\n\r\n", body.len()).and_then(|_| s.write_all(body));
            }
        });
        port
    }

    /// Files of a chat of the other computer: whole, as they are there now, and never outside.
    #[test]
    fn files_come_over() {
        let home = dir("files");
        let there = std::sync::Arc::new(Mutex::new(HashMap::from([("/p%20q/a.txt".to_string(), b"hello, world".to_vec()), ("/p%20q/none".to_string(), vec![])])));
        let port = server(there.clone());
        let far = FAR.get_or_init(|| Far { host: "x1".into(), files: home.join("files"), line: Default::default(), asked: Default::default() });
        // Chats here are not touched by it.
        assert_eq!(at(&root("p", "/src"), "a"), Path::new("/src/a"));
        assert!(ready(Path::new("/nowhere")).is_ok());

        let root = root("far1", "/p q");
        let a = at(&root, "a.txt");
        assert_eq!(a, home.join("files/far1/p q/a.txt"));
        assert_eq!(at(&root, "/p q/b/../a.txt"), a);
        assert_eq!(at(&root, "../../../../x"), home.join("files/far1/x"));
        assert!(far.fetch(&a).unwrap_err().contains("x1"));

        far.line.lock().unwrap().daemon = Some(json!({ "port": port, "token": "t" }));
        ready(&a).unwrap();
        assert_eq!(crate::sys::fs::read(&a).unwrap(), b"hello, world");
        let when = || a.metadata().unwrap().modified().unwrap();
        let was = when();
        far.fetch(&a).unwrap();
        assert_eq!(when(), was, "not written again when it is the same");
        there.lock().unwrap().insert("/p%20q/a.txt".into(), b"hullo".to_vec());
        far.fetch(&a).unwrap();
        assert_eq!(crate::sys::fs::read(&a).unwrap(), b"hullo");
        let none = at(&root, "none");
        far.fetch(&none).unwrap();
        assert_eq!(none.metadata().unwrap().len(), 0);
        // Gone there, it is gone here.
        there.lock().unwrap().clear();
        assert!(far.fetch(&a).is_err() && !a.exists());
        assert!(crate::sys::fs::read_dir(home.join("files/far1/p q")).unwrap().flatten().all(|f| f.file_name() == "none"), "no part left");
        crate::sys::fs::remove_dir_all(home).unwrap();
    }

    /// With another computer at hand (FAR: its name to ssh, which has a Recursion for trials: a chat farp with
    /// docs/pic.png, docs/v.mp4, docs/t.csv in its project, CWD), from its start to a line that drops.
    #[test]
    #[ignore = "needs another computer"]
    fn joins_for_real() {
        use cpui_test::{Harness, Role, Setup};
        let host = std::env::var("FAR").unwrap();
        let all = test(&host);
        println!("{all:?}");
        assert!(all.iter().all(|c| c.ok));
        let base = dir("live");
        let home = begin(&base, &host).unwrap();
        let mut w = crate::view::Window::new(home.clone(), true);
        w.far = Some(host.clone());
        let mut h = Harness::with(Setup::new().size(1280, 820), w);
        let until = |h: &mut Harness<crate::view::Window>, what: &str, secs: u64, f: &dyn Fn(&Harness<crate::view::Window>) -> bool| {
            let t = Instant::now();
            while !f(h) {
                assert!(t.elapsed() < Duration::from_secs(secs), "{what}: {:?}", h.app.away);
                h.frame();
                crate::sys::thread::sleep(Duration::from_millis(5));
            }
            println!("{what}: {:.1} s", t.elapsed().as_secs_f32());
        };
        let picture = |h: &mut Harness<crate::view::Window>, name: &str| {
            if std::env::var_os("CPUI_UPDATE_SNAPSHOTS").is_some() {
                h.assert_snapshot(name);
            }
        };
        until(&mut h, "joined", 30, &|h| h.app.away.is_none());
        let p = "farp".to_string();
        until(&mut h, "its chats", 10, &|h| h.app.entry(&p).is_some());
        h.app.acts.push(crate::view::Act::Open(p.clone()));
        let copy = |name: &str| at(&root(&p, &std::env::var("CWD").unwrap()), name);
        for name in ["docs/pic.png", "docs/v.mp4"] {
            until(&mut h, name, 20, &|_| copy(name).is_file());
        }
        until(&mut h, "drawn", 5, &|h| h.all(Role::Label).iter().any(|e| e.name().is_some_and(|n| n.contains("from x1"))));
        let t = Instant::now();
        until(&mut h, "its pictures", 5, &|_| t.elapsed() > Duration::from_secs(2));
        picture(&mut h, "far-live");
        // A table read in the panel.
        h.app.materials = Some(crate::materials::Tab::All);
        until(&mut h, "its files", 5, &|h| h.find(Role::Label, "docs/t.csv").is_some());
        h.advance(Duration::from_millis(600));
        h.click(Role::Label, "docs/t.csv");
        until(&mut h, "its table", 10, &|h| h.all(Role::Label).iter().any(|e| e.name() == Some("Pie")));
        // The way is cut: made again by itself.
        let ports = || String::from_utf8_lossy(&Command::new("pgrep").args(["-f", "ssh .*-S none .*-L 127.0.0.1"]).output().unwrap().stdout).into_owned();
        for pid in ports().split_whitespace() {
            Command::new("kill").arg(pid).status().unwrap();
        }
        until(&mut h, "cut", 20, &|h| h.app.away.is_some());
        picture(&mut h, "far-live-cut");
        until(&mut h, "joined again", 30, &|h| h.app.away.is_none());
        // Its daemon begins again, elsewhere: found there.
        let again = r#"p=$(sed -n "s/.*\"pid\": *\([0-9]*\).*/\1/p" "$HOME/.recursion/daemon.json"); kill "$p"; sleep 1; nohup "$HOME/.recursion/bin/recursiond" < /dev/null > /dev/null 2>&1 &"#;
        assert!(ssh(&host, &[]).arg(plain(again)).status().unwrap().success());
        until(&mut h, "its daemon left", 20, &|h| h.app.away.is_some());
        until(&mut h, "and is back", 30, &|h| h.app.away.is_none());
        crate::sys::fs::remove_dir_all(base).unwrap();
    }
}
