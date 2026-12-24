//! Recursion desktop client. All state lives in `recursiond`; this app only makes sure the
//! daemon is running and hands its address to the web UI, which talks to it directly.

mod browser;
mod remote;
mod voice;

use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Must match `recursiond::PROTOCOL`.
const PROTOCOL: u32 = 31;

#[derive(Serialize, Deserialize, Clone)]
struct DaemonInfo {
    port: u16,
    token: String,
    #[serde(default)]
    protocol: u32,
    #[serde(default)]
    version: String,
    #[serde(default)]
    pid: u32,
    /// When the daemon started (ms since epoch); 0 from daemons older than this field.
    #[serde(default)]
    started: u64,
    /// The app a dev daemon stops with (`--parent`); 0 for a daemon that outlives the app.
    #[serde(default)]
    parent: u32,
}

/// A dev app (debug build, or a RECURSION_HOME test profile) starts a daemon that stops when
/// the app does, agents and all: test daemons left running piled up (#53). A release daemon
/// outlives the app on purpose.
fn dev() -> bool {
    cfg!(debug_assertions) || std::env::var_os("RECURSION_HOME").is_some()
}

/// Whether to keep using this daemon. A dev app keeps only the one it started itself (the
/// UI reloading asks again), and replaces any other: left over from an earlier run or build.
fn reusable(info: &DaemonInfo) -> bool {
    current(info) && (!dev() || info.parent == std::process::id())
}

/// An update preserves the packaged binary's mtime, so a daemon from the old release can have
/// started after that timestamp. Check the release version as well as detecting same-version rebuilds.
fn current(info: &DaemonInfo) -> bool {
    if info.protocol != PROTOCOL || info.version != env!("CARGO_PKG_VERSION") {
        return false;
    }
    let built = std::fs::metadata(daemon_binary())
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64);
    built.is_none_or(|b| b <= info.started)
}

#[cfg(test)]
mod tests {
    use super::{current, DaemonInfo, PROTOCOL};

    #[test]
    fn newer_start_time_does_not_keep_a_daemon_from_an_older_release() {
        let mut daemon = DaemonInfo {
            port: 0,
            token: String::new(),
            protocol: PROTOCOL,
            version: "0.0.0".into(),
            pid: 0,
            started: u64::MAX,
            parent: 0,
        };
        assert!(!current(&daemon));

        daemon.version = env!("CARGO_PKG_VERSION").into();
        assert!(current(&daemon));
    }
}

fn home() -> PathBuf {
    if let Ok(dir) = std::env::var("RECURSION_HOME") {
        return PathBuf::from(dir);
    }
    dirs::home_dir().expect("no home dir").join(".recursion")
}

fn read_discovery() -> Option<DaemonInfo> {
    let raw = std::fs::read(home().join("daemon.json")).ok()?;
    serde_json::from_slice(&raw).ok()
}

fn healthy(info: &DaemonInfo) -> bool {
    let Ok(mut s) = TcpStream::connect_timeout(&([127, 0, 0, 1], info.port).into(), Duration::from_millis(400)) else {
        return false;
    };
    let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
    let req = format!("GET /health?token={} HTTP/1.0\r\nHost: localhost\r\n\r\n", info.token);
    if s.write_all(req.as_bytes()).is_err() {
        return false;
    }
    let mut buf = [0u8; 128];
    let n = s.read(&mut buf).unwrap_or(0);
    String::from_utf8_lossy(&buf[..n]).contains(" 200 ")
}

fn daemon_binary() -> PathBuf {
    let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf()));
    if let Some(dir) = exe_dir {
        let p = dir.join("recursiond");
        if p.exists() {
            if std::env::var_os("APPIMAGE").is_some() {
                return out_of_appimage(&p).unwrap_or(p);
            }
            return p;
        }
    }
    PathBuf::from("recursiond")
}

/// An AppImage's files go away when the app quits (it is mounted only while running), and the
/// daemon must outlive the app: run a copy in ~/.recursion/bin instead. The copy keeps the
/// original's time, so `current` still sees an upgrade.
fn out_of_appimage(inside: &std::path::Path) -> std::io::Result<PathBuf> {
    let meta = std::fs::metadata(inside)?;
    let copy = home().join("bin").join("recursiond");
    if let Ok(m) = std::fs::metadata(&copy) {
        if m.len() == meta.len() && m.modified().ok() == meta.modified().ok() {
            return Ok(copy);
        }
    }
    std::fs::create_dir_all(copy.parent().unwrap())?;
    // Beside it, then renamed over it: the running daemon's binary can't be written to.
    let tmp = copy.with_extension("new");
    std::fs::copy(inside, &tmp)?;
    std::fs::File::options().write(true).open(&tmp)?.set_modified(meta.modified()?)?;
    std::fs::rename(&tmp, &copy)?;
    // The rules program goes beside it: the daemon runs the one next to itself.
    let rules = inside.with_file_name("recursion-rules");
    if rules.exists() {
        let to = copy.with_file_name("recursion-rules");
        let tmp = to.with_extension("new");
        if std::fs::copy(&rules, &tmp).is_ok() {
            let _ = std::fs::rename(&tmp, &to);
        }
    }
    Ok(copy)
}

fn spawn_daemon() -> std::io::Result<()> {
    std::fs::create_dir_all(home())?;
    let log = std::fs::OpenOptions::new().create(true).append(true).open(home().join("daemon.log"))?;
    let mut cmd = std::process::Command::new(daemon_binary());
    if dev() {
        cmd.arg("--parent").arg(std::process::id().to_string());
    }
    cmd.stdin(std::process::Stdio::null()).stdout(log.try_clone()?).stderr(log);
    if let Some(appdir) = std::env::var_os("APPDIR") {
        undo_appimage_env(&mut cmd, &appdir.to_string_lossy());
    }
    #[cfg(unix)]
    unsafe {
        use std::os::unix::process::CommandExt;
        // New session: the daemon must outlive this app (that is the whole point of detach). A dev
        // one still stops with it: it watches for being orphaned (`--parent`).
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    cmd.spawn().map(|_| ())
}

/// Folders of an AppImage that isn't this one, in PATH-like variables we were started with (a dev
/// build started from a terminal of the AppImage, or an AppImage after an update, inheriting the
/// last one's): this WebKit would look for its GStreamer plugins there, find none, and crash on the
/// first video (MediaPlayerPrivateGStreamer::createAudioSink). Our own AppImage's are kept.
#[cfg(target_os = "linux")]
fn drop_stale_mounts() {
    let own = std::env::var("APPDIR").ok();
    for (key, value) in std::env::vars_os() {
        let value = value.to_string_lossy().to_string();
        if !value.contains("/.mount_") {
            continue;
        }
        let stale = |p: &str| p.contains("/.mount_") && !own.as_deref().is_some_and(|d| p.starts_with(d));
        let kept: Vec<&str> = value.split(':').filter(|p| !p.is_empty() && !stale(p)).collect();
        // SAFETY: first thing in run, before Tauri or GTK start any thread.
        unsafe {
            if kept.is_empty() {
                std::env::remove_var(&key);
            } else {
                std::env::set_var(&key, kept.join(":"));
            }
        }
    }
}

/// Where `steady_gst_plugins` points GStreamer: a link of ours that always has the same path.
#[cfg(target_os = "linux")]
fn gst_link() -> Option<PathBuf> {
    dirs::cache_dir().map(|d| d.join("recursion").join("gst-plugins"))
}

/// GStreamer keeps what it found in its plugins in a registry, by each plugin's path. An AppImage
/// is mounted somewhere new on every start (/tmp/.mount_XXXX), so every start it loaded all of its
/// hundred plugins again, each in a process of its own: the first video or sound waited some 30 s
/// (and the computer's own registry was rewritten each time). Its plugins are reached through a
/// link that keeps its path, with a registry of our own: after the first start, nothing to load.
#[cfg(target_os = "linux")]
fn steady_gst_plugins() {
    let Ok(appdir) = std::env::var("APPDIR") else { return };
    let plugins = format!("{appdir}/usr/lib/gstreamer-1.0");
    let Some(link) = gst_link() else { return };
    let Some(cache) = link.parent() else { return };
    if !std::path::Path::new(&plugins).is_dir() || std::fs::create_dir_all(cache).is_err() {
        return;
    }
    // Made aside and moved over: an old link is replaced in one step.
    let tmp = cache.join(format!("gst-plugins.{}", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    if std::os::unix::fs::symlink(&plugins, &tmp).and_then(|_| std::fs::rename(&tmp, &link)).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return;
    }
    let link = link.to_string_lossy().to_string();
    // SAFETY: first thing in run, before Tauri or GTK start any thread.
    unsafe {
        for key in ["GST_PLUGIN_SYSTEM_PATH_1_0", "GST_PLUGIN_PATH_1_0"] {
            if let Ok(v) = std::env::var(key) {
                std::env::set_var(key, v.split(':').map(|d| if d.trim_end_matches('/') == plugins { link.as_str() } else { d }).collect::<Vec<_>>().join(":"));
            }
        }
        std::env::set_var("GST_REGISTRY_1_0", cache.join("gst-registry.bin"));
    }
}

/// Whether this webview can play a video without its web process aborting: WebKitGTK asserts it
/// finds an audio sink (GStreamer's autoaudiosink) the moment a `<video>` loads. An AppImage
/// built without its GStreamer plugins points GStreamer at a folder of its own that doesn't exist:
/// there a video crashed the whole page. Then the chat offers the browser instead.
#[tauri::command]
fn media_ok() -> bool {
    #[cfg(target_os = "linux")]
    {
        let named = std::env::var("GST_PLUGIN_SYSTEM_PATH_1_0").or_else(|_| std::env::var("GST_PLUGIN_SYSTEM_PATH")).ok();
        let dirs: Vec<String> = match named {
            Some(v) => v.split(':').filter(|d| !d.is_empty()).map(str::to_string).collect(),
            // GStreamer's own default, where distributions put it.
            None => ["/usr/lib64/gstreamer-1.0", "/usr/lib/gstreamer-1.0", "/usr/lib/x86_64-linux-gnu/gstreamer-1.0", "/usr/lib/aarch64-linux-gnu/gstreamer-1.0"].map(String::from).to_vec(),
        };
        let has = |lib: &str| dirs.iter().any(|d| std::path::Path::new(d).join(lib).exists());
        // An AppImage plays with the GStreamer it carries (bundleMediaFramework): its plugin path
        // is its own, so the same check holds; an older one without plugins still says no.
        // And something to play sound out of: WebKit's assert is about an audio sink, and
        // autoaudiosink alone finds none without one of these (an AppImage packed short of it).
        has("libgstautodetect.so") && has("libgstplayback.so") && ["libgstpulseaudio.so", "libgstpipewire.so", "libgstalsa.so"].iter().any(|l| has(l))
    }
    #[cfg(not(target_os = "linux"))]
    true
}

/// An AppImage starts us with its own PATH, LD_LIBRARY_PATH, PYTHONHOME… pointing inside it,
/// and in a folder inside it. The daemon's terminals and agents must get the person's own
/// environment (and not keep the AppImage mounted): drop what points inside, start from home.
fn undo_appimage_env(cmd: &mut std::process::Command, appdir: &str) {
    for key in ["APPDIR", "APPIMAGE", "ARGV0", "OWD", "GTK_THEME", "QT_QUICK_FLICKABLE_WHEEL_DECELERATION", "PYTHONDONTWRITEBYTECODE", "GST_REGISTRY_1_0"] {
        cmd.env_remove(key);
    }
    // The link to its GStreamer plugins (steady_gst_plugins) is the AppImage's as much as its folder.
    #[cfg(target_os = "linux")]
    let link = gst_link().map(|l| l.to_string_lossy().to_string()).unwrap_or_else(|| appdir.to_string());
    #[cfg(not(target_os = "linux"))]
    let link = appdir.to_string();
    for (key, value) in std::env::vars_os() {
        let value = value.to_string_lossy();
        if !value.contains(appdir) && !value.contains("/.mount_") && !value.contains(&link) {
            continue;
        }
        // Ours, and any other AppImage's mount (an older Recursion's, inherited).
        let kept: Vec<&str> = value.split(':').filter(|p| !p.is_empty() && !p.contains(appdir) && !p.contains("/.mount_") && !p.contains(&link)).collect();
        if kept.is_empty() {
            cmd.env_remove(&key);
        } else {
            cmd.env(&key, kept.join(":"));
        }
    }
    if let Some(home) = dirs::home_dir() {
        cmd.current_dir(home);
    }
    // The AppImage runtime also hands us a handle on its mount and a pipe it watches: while
    // anyone holds them it stays mounted. The daemon needs nothing of ours but stdio.
    #[cfg(target_os = "linux")]
    for fd in std::fs::read_dir("/proc/self/fd").into_iter().flatten().flatten() {
        if let Ok(n @ 3..) = fd.file_name().to_string_lossy().parse::<i32>() {
            unsafe {
                libc::fcntl(n, libc::F_SETFD, libc::fcntl(n, libc::F_GETFD) | libc::FD_CLOEXEC);
            }
        }
    }
}

/// GTK 3 draws the window's shadow with the CPU (cairo), again on every frame the page
/// changes: with it, one animated dot on the page kept half a core busy.
#[cfg(target_os = "linux")]
fn no_window_shadow() {
    use gtk::prelude::CssProviderExt;
    let css = gtk::CssProvider::new();
    let Some(screen) = gtk::gdk::Screen::default() else { return };
    if css.load_from_data(b"decoration, decoration:backdrop { box-shadow: none; }").is_ok() {
        gtk::StyleContext::add_provider_for_screen(&screen, &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    }
}

/// The daemon to talk to, started (or replaced when outdated) if need be. Runs on a worker
/// thread: it can wait several seconds, and the main thread must keep answering the window
/// system meanwhile (on macOS a blocked main thread bounces in the Dock and ignores Quit).
#[tauri::command]
async fn daemon_info() -> Result<DaemonInfo, String> {
    tauri::async_runtime::spawn_blocking(find_or_start_daemon).await.map_err(|e| e.to_string())?
}

/// How long a daemon that runs but doesn't answer is waited for: a computer short of memory
/// answers late, and one taken for gone after half a second got a second daemon beside it, both
/// writing the same files.
const PATIENCE: Duration = Duration::from_secs(30);

/// Whether the daemon's process is there still (its number may have gone to another program).
fn runs(pid: u32) -> bool {
    #[cfg(unix)]
    {
        if pid == 0 || unsafe { libc::kill(pid as i32, 0) } != 0 {
            return false;
        }
        #[cfg(target_os = "linux")]
        let exe = std::fs::read_link(format!("/proc/{pid}/exe")).ok();
        #[cfg(target_os = "macos")]
        let exe = {
            let mut buf = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
            let n = unsafe { libc::proc_pidpath(pid as i32, buf.as_mut_ptr().cast(), buf.len() as u32) };
            (n > 0).then(|| PathBuf::from(String::from_utf8_lossy(&buf[..n as usize]).into_owned()))
        };
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        let exe: Option<PathBuf> = None;
        exe.and_then(|p| p.file_name().map(|n| n.to_string_lossy().starts_with("recursiond"))).unwrap_or(true)
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        false
    }
}

/// Waits until process `pid` has ended, `most` at most: whether it has.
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

/// Asks the daemon to stop, and waits until it has: its agents get up to 3 seconds each (in
/// parallel), then it writes its state, which the next one reads. One that hangs is ended.
#[cfg(unix)]
fn stop_daemon(pid: u32) {
    if !runs(pid) {
        return;
    }
    unsafe { libc::kill(pid as i32, libc::SIGTERM) };
    if !ended(pid, Duration::from_secs(15)) {
        unsafe { libc::kill(pid as i32, libc::SIGKILL) };
        ended(pid, Duration::from_secs(3));
    }
}
#[cfg(not(unix))]
fn stop_daemon(_: u32) {}

fn find_or_start_daemon() -> Result<DaemonInfo, String> {
    // One at a time: a page that lost its connection asks again every few seconds, each window for itself.
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let start = Instant::now();
    while let Some(info) = read_discovery() {
        if !reusable(&info) {
            // Outdated daemon (app upgraded, or its binary rebuilt), or in dev one this app didn't
            // start: stop it; layout is persisted, so nothing is lost but running shells.
            stop_daemon(info.pid);
            break;
        }
        if healthy(&info) {
            return Ok(info);
        }
        if !runs(info.pid) {
            break;
        }
        if start.elapsed() > PATIENCE {
            stop_daemon(info.pid);
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    spawn_daemon().map_err(|e| format!("Couldn't start recursiond: {e}"))?;
    let start = Instant::now();
    while start.elapsed() < PATIENCE {
        std::thread::sleep(Duration::from_millis(150));
        if let Some(info) = read_discovery().filter(reusable).filter(healthy) {
            return Ok(info);
        }
    }
    Err(format!("recursiond did not start within {} seconds; see {}", PATIENCE.as_secs(), home().join("daemon.log").display()))
}

/// Linux under a tiling compositor (niri, Hyprland, sway…): the window has no title bar of the
/// system's, so the UI draws its own close / minimize / maximize, where macOS puts its lights.
#[tauri::command]
fn bare_window() -> bool {
    const TILING: [&str; 10] = ["niri", "hyprland", "sway", "river", "i3", "qtile", "dwl", "bspwm", "xmonad", "awesome"];
    cfg!(target_os = "linux")
        && ["XDG_CURRENT_DESKTOP", "XDG_SESSION_DESKTOP", "DESKTOP_SESSION"]
            .iter()
            .filter_map(|k| std::env::var(k).ok())
            .any(|v| v.to_lowercase().split(':').any(|d| TILING.contains(&d)))
}

/// Has the WebView free what the page no longer uses (ui/src/pageMemory.ts says when). Left to
/// itself it held on to it for hours, some 340 MB of 720 in one look.
#[tauri::command]
fn page_gc(window: tauri::WebviewWindow) {
    #[cfg(target_os = "macos")]
    let _ = window.with_webview(|p| {
        use objc2::{msg_send, runtime::AnyObject, sel};
        // No public call does this: only when this macOS has it.
        // SAFETY: the pointer is the window's WKWebView, on the main thread; the selector is asked for first.
        unsafe {
            let view: &AnyObject = &*p.inner().cast();
            let conf: *mut AnyObject = msg_send![view, configuration];
            let pool: *mut AnyObject = msg_send![conf, processPool];
            let gc = sel!(_garbageCollectJavaScriptObjectsForTesting);
            let has: bool = msg_send![pool, respondsToSelector: gc];
            if has {
                let _: () = msg_send![pool, _garbageCollectJavaScriptObjectsForTesting];
            }
        }
    });
    // WebKitGTK offers no such call.
    #[cfg(not(target_os = "macos"))]
    let _ = window;
}

/// Dev builds only: `RECURSION_TOUR=<project folder>` makes the UI play the scripted walkthrough
/// (ui/src/devtour.ts) used to record the how-to video.
#[tauri::command]
fn dev_tour() -> Option<String> {
    if cfg!(debug_assertions) {
        std::env::var("RECURSION_TOUR").ok()
    } else {
        None
    }
}

/// Writes a file a doc page downloaded (an exported diagram, say) to the path the human picked.
/// The bytes are the raw request body; the path comes percent-encoded in the `path` header.
#[tauri::command]
async fn save_bytes(request: tauri::ipc::Request<'_>) -> Result<(), String> {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err("expected raw bytes".into());
    };
    let path = percent_decode(request.headers().get("path").and_then(|v| v.to_str().ok()).ok_or("missing path")?)?;
    // `append`: a piece after the ones before (a big file saved as it is read, never held whole).
    let append = request.headers().get("append").is_some();
    // `remove`: what was written of a file whose saving failed, taken away.
    if request.headers().get("remove").is_some() {
        return std::fs::remove_file(path).map_err(|e| e.to_string());
    }
    // Off the main thread: a big export must not freeze the window.
    let bytes = bytes.clone();
    tauri::async_runtime::spawn_blocking(move || {
        if append {
            use std::io::Write;
            std::fs::OpenOptions::new().append(true).open(path)?.write_all(&bytes)
        } else {
            std::fs::write(path, bytes)
        }
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

/// Undoes `encodeURIComponent`.
fn percent_decode(s: &str) -> Result<String, String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let hex = std::str::from_utf8(&b[i + 1..i + 3]).map_err(|e| e.to_string())?;
            out.push(u8::from_str_radix(hex, 16).map_err(|e| e.to_string())?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|e| e.to_string())
}

/// A newer release found by `update_check`, kept for `update_install`.
#[derive(Default)]
struct PendingUpdate(std::sync::Mutex<Option<tauri_plugin_updater::Update>>);

/// The version of a newer published release, if any. The background check ignores errors
/// (offline, no build for this platform); Settings shows them.
#[tauri::command]
async fn update_check(app: tauri::AppHandle, pending: tauri::State<'_, PendingUpdate>) -> Result<Option<String>, String> {
    use tauri_plugin_updater::UpdaterExt;
    // Built from source (target/release/recursion-app): the bundler leaves that binary marked as an
    // AppImage, so the updater would write the downloaded AppImage over it (it did, and left it
    // unable to start). Only a real AppImage (its runtime sets APPIMAGE), a deb or an rpm updates itself.
    #[cfg(target_os = "linux")]
    {
        use tauri::utils::{config::BundleType, platform::bundle_type};
        let packaged = match bundle_type() {
            Some(BundleType::Deb | BundleType::Rpm) => true,
            Some(BundleType::AppImage) => std::env::var_os("APPIMAGE").is_some(),
            _ => false,
        };
        if !packaged {
            return Err("This copy was built from source and doesn't update itself: pull and build again, or install the AppImage, deb or rpm from the releases page".into());
        }
    }
    // A request that never answers (a connection the Mac's sleep left half open) would leave
    // Settings on 「檢查中…」 for good: give up after 30 s, then it can be asked again.
    let mut found = app.updater_builder().timeout(Duration::from_secs(30)).build().map_err(|e| e.to_string())?.check().await.map_err(|e| e.to_string())?;
    // That limit is for the check; the download may take longer on a slow line.
    if let Some(u) = found.as_mut() {
        u.timeout = None;
    }
    let version = found.as_ref().map(|u| u.version.clone());
    *pending.0.lock().unwrap() = found;
    Ok(version)
}

/// Downloads and installs the release `update_check` found, then restarts into it. The daemon
/// keeps running during installation; the new app replaces it when it sees the older version.
#[tauri::command]
async fn update_install(app: tauri::AppHandle, pending: tauri::State<'_, PendingUpdate>) -> Result<(), String> {
    let update = pending.0.lock().unwrap().take().ok_or("no update")?;
    // How far the download is, for the progress bar: bytes so far and in all (when the server says),
    // at most every 100 ms; then that it is being put in place.
    use tauri::Emitter;
    let mut got: u64 = 0;
    let mut last = Instant::now() - Duration::from_secs(1);
    let a = app.clone();
    let b = app.clone();
    update
        .download_and_install(
            move |chunk, total| {
                got += chunk as u64;
                if last.elapsed() >= Duration::from_millis(100) || total.is_some_and(|t| got >= t) {
                    last = Instant::now();
                    let _ = a.emit("update_progress", serde_json::json!({ "got": got, "total": total }));
                }
            },
            move || {
                let _ = b.emit("update_progress", serde_json::json!({ "installing": true }));
            },
        )
        .await
        .map_err(|e| e.to_string())?;
    // The AppImage written in place of the old one must still be runnable, or the restart opens nothing.
    #[cfg(target_os = "linux")]
    if let Some(path) = std::env::var_os("APPIMAGE") {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755));
    }
    app.restart();
}

/// macOS shows the accent picker (h → ĥ) when a key is held, so holding j/k in vim inside a
/// terminal panel popped a menu instead of repeating. Make holding repeat, as Terminal.app does.
/// `registerDefaults` sits below the user's own settings, so anyone who set
/// `defaults write dev.recursion.app ApplePressAndHoldEnabled -bool true` keeps the picker.
fn hold_key_repeats() {
    #[cfg(target_os = "macos")]
    {
        use objc2::runtime::AnyObject;
        use objc2_foundation::{NSDictionary, NSNumber, NSString, NSUserDefaults};
        let key = NSString::from_str("ApplePressAndHoldEnabled");
        let off: objc2::rc::Retained<AnyObject> = NSNumber::new_bool(false).into();
        let defaults: objc2::rc::Retained<NSDictionary<NSString, AnyObject>> =
            NSDictionary::from_retained_objects(&[&*key], &[off]);
        unsafe { NSUserDefaults::standardUserDefaults().registerDefaults(&defaults) };
    }
}

/// macOS: Zoom In / Zoom Out / Actual Size at the top of the View menu. Their shortcuts zoom the
/// page of the browser panel being typed in, or else the app (the UI does either, see `zoom_key`).
fn zoom_menu<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> tauri::Result<()> {
    #[cfg(target_os = "macos")]
    {
        use tauri::menu::{Menu, MenuItem, MenuItemKind, PredefinedMenuItem};
        use tauri::Manager;
        let menu = Menu::default(app)?;
        let view = menu.items()?.into_iter().find_map(|i| match i {
            MenuItemKind::Submenu(s) if s.text().is_ok_and(|t| t == "View") => Some(s),
            _ => None,
        });
        if let Some(view) = view {
            let zoom_in = MenuItem::with_id(app, "zoom_in", "Zoom In", true, Some("CmdOrCtrl+="))?;
            let zoom_out = MenuItem::with_id(app, "zoom_out", "Zoom Out", true, Some("CmdOrCtrl+-"))?;
            let reset = MenuItem::with_id(app, "zoom_reset", "Actual Size", true, Some("CmdOrCtrl+0"))?;
            view.prepend_items(&[&zoom_in, &zoom_out, &reset, &PredefinedMenuItem::separator(app)?])?;
        }
        app.set_menu(menu)?;
        app.on_menu_event(|app, ev| {
            let step = match ev.id().as_ref() {
                "zoom_in" => 1,
                "zoom_out" => -1,
                "zoom_reset" => 0,
                _ => return,
            };
            let open: Vec<String> = app.webviews().keys().filter_map(|l| l.strip_prefix("browser-").map(str::to_string)).collect();
            let panel = app.get_window("main").and_then(|w| w.ns_window().ok()).and_then(|w| browser::mac_focus::focused(w as usize, &open));
            browser::zoom_key(app, panel, step);
        });
    }
    let _ = app;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(target_os = "linux")]
    drop_stale_mounts();
    #[cfg(target_os = "linux")]
    steady_gst_plugins();
    hold_key_repeats();
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(PendingUpdate::default())
        .manage(remote::Tunnels::default())
        .invoke_handler(tauri::generate_handler![
            daemon_info,
            dev_tour,
            bare_window,
            page_gc,
            save_bytes,
            update_check,
            update_install,
            remote::remote_list,
            remote::remote_save,
            remote::remote_test,
            remote::remote_connect,
            browser::browser_show,
            browser::browser_bounds,
            browser::browser_hide,
            browser::browser_close,
            browser::browser_navigate,
            browser::browser_go,
            browser::browser_ensure,
            browser::browser_agent,
            browser::browser_zoom,
            voice::voice_state,
            voice::voice_download,
            voice::voice_delete,
            voice::voice_start,
            voice::voice_stop,
            voice::voice_cancel,
            media_ok
        ])
        .setup(|app| {
            #[cfg(target_os = "linux")]
            no_window_shadow();
            zoom_menu(app.handle())?;
            Ok(())
        })
        // macOS: closing the window keeps the app in the Dock, and clicking the Dock icon brings
        // the window back. Quitting the app on close looked like "it won't open" to people.
        .on_window_event(|window, event| {
            if cfg!(target_os = "macos") && window.label() == "main" {
                if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("error while running Recursion")
        .run(|app, event| {
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen { .. } = event {
                use tauri::Manager;
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.show();
                    let _ = w.set_focus();
                }
            }
            if let tauri::RunEvent::Exit = event {
                remote::close_all(app);
            }
            let _ = (app, event);
        });
}
