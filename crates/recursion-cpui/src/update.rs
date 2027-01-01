//! That the daemon is the one this release brought. When none runs, or an older one,
//! `recursion-updater` (crates/recursion-updater) is begun, which changes it; what that says of itself
//! in `update.json` is shown here. A window with no daemon beside it (a dev one) joins what there is.

use crate::daemon::Event;
use crate::look::look;
use crate::view::{Act, Window};
use cpui::{Ui, Waker};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender};
use crate::sys::time::{Duration, Instant};

pub const RELEASE: &str = env!("RELEASE");
const FEED: &str = env!("FEED");
const KEY: &str = env!("KEY");
const PROTOCOL: &str = env!("PROTOCOL");

/// How the change of daemons stands, when there is something to say.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Note {
    pub phase: String,
    pub from: String,
    pub to: String,
    pub error: String,
    /// What would be cut off; None: the daemon doesn't say.
    pub busy: Option<Vec<String>>,
    /// Its updater runs.
    pub going: bool,
    /// A daemon runs that this window can't speak with, or none.
    pub shut: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Say {
    Now,
    Later,
    Again,
    Seen,
}

#[derive(Clone)]
struct Bundled {
    daemon: PathBuf,
    updater: PathBuf,
}

/// This program's file, as it was at the start: once a package has put another in its place, Linux
/// gives its name with " (deleted)" after it.
fn exe() -> Option<&'static Path> {
    static AT: std::sync::LazyLock<Option<PathBuf>> = std::sync::LazyLock::new(|| std::env::current_exe().ok());
    AT.as_deref()
}

fn bundled() -> Option<Bundled> {
    // Another computer's daemon is its own to keep.
    if crate::remote::on() {
        return None;
    }
    let beside = |name: &str, var: &str| {
        let p = std::env::var_os(var).map(PathBuf::from).or_else(|| Some(exe()?.parent()?.join(name)))?;
        p.exists().then_some(p)
    };
    Some(Bundled { daemon: beside("recursiond", "RECURSION_DAEMON")?, updater: beside("recursion-updater", "RECURSION_UPDATER")? })
}

/// Whether this is a whole Recursion, with its own daemon, and not a window beside one.
pub fn whole() -> bool {
    bundled().is_some()
}

fn read(p: PathBuf) -> Option<Value> {
    serde_json::from_slice(&crate::sys::fs::read(p).ok()?).ok()
}

/// Whether process `pid` is a recursiond: after one died its number may be another program's.
fn is_daemon(pid: i32) -> bool {
    #[cfg(target_arch = "wasm32")]
    return false;
    #[cfg(not(target_arch = "wasm32"))]
    let of = |p: &Path| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("recursiond"));
    // One that ended, and wasn't asked after yet, has no file.
    #[cfg(target_os = "linux")]
    return crate::sys::fs::read_link(format!("/proc/{pid}/exe")).is_ok_and(|p| of(&p));
    #[cfg(target_os = "macos")]
    {
        let mut buf = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
        // SAFETY: writes at most the size told.
        let n = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
        // It isn't said once its file is gone (an update took it away): taken for one.
        n <= 0 || of(Path::new(std::ffi::OsStr::new(&*String::from_utf8_lossy(&buf[..n as usize]))))
    }
}

/// The daemon that runs: its release and what it speaks.
fn runs(home: &Path) -> Option<(String, String)> {
    let v = read(home.join("daemon.json"))?;
    let pid = v["pid"].as_i64().filter(|p| *p > 0)?;
    // SAFETY: signal 0 only asks whether the process is there.
    #[cfg(target_arch = "wasm32")]
    return None;
    #[cfg(not(target_arch = "wasm32"))]
    (unsafe { libc::kill(pid as i32, 0) } == 0 && is_daemon(pid as i32)).then(|| (v["version"].as_str().unwrap_or_default().into(), v["protocol"].as_u64().unwrap_or(0).to_string()))
}

/// Whether this window can speak with the daemon there is; one that isn't its own to keep is joined
/// whatever it is.
pub fn speaks(home: &Path) -> bool {
    bundled().is_none() || runs(home).is_none_or(|(_, p)| p == PROTOCOL)
}

fn older(a: &str, b: &str) -> bool {
    let parts = |v: &str| v.split(['.', '-', '+']).map_while(|p| p.parse::<u64>().ok()).collect::<Vec<_>>();
    parts(a) < parts(b)
}

fn note(home: &Path, going: bool, shut: bool) -> Note {
    let v = read(home.join("update.json")).unwrap_or_default();
    let s = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let busy = v["busy"].as_array().map(|all| {
        all.iter()
            .map(|b| match b["who"].as_array() {
                Some(who) => tr!("{}：{} 在工作", s(&b["chat"]), who.iter().map(|w| format!("@{}", s(w))).collect::<Vec<_>>().join(tr!("、"))),
                None => tr!("終端 {}：{} 在跑", s(&b["terminal"]), s(&b["runs"])),
            })
            .collect()
    });
    Note { phase: s(&v["phase"]), from: s(&v["from"]), to: s(&v["to"]), error: s(&v["error"]), busy, going, shut }
}

/// Whether an updater is at work: it holds this for as long as it runs.
fn at_work(home: &Path) -> bool {
    crate::sys::fs::File::options().write(true).open(home.join("update.lock")).is_ok_and(|f| matches!(f.try_lock(), Err(crate::sys::fs::TryLockError::WouldBlock)))
}

/// Run from the data folder: an AppImage's files go when its window closes.
fn placed(home: &Path, b: &Bundled) -> std::io::Result<PathBuf> {
    // One at a time: two would write the same file.
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let bin = home.join("bin");
    crate::sys::fs::create_dir_all(&bin)?;
    let (to, tmp) = (bin.join("recursion-updater"), bin.join("recursion-updater.new"));
    crate::sys::fs::copy(&b.updater, &tmp)?;
    crate::sys::fs::rename(&tmp, &to)?;
    Ok(to)
}

fn begin(home: &Path, b: &Bundled) -> std::io::Result<std::process::Child> {
    let to = placed(home, b)?;
    let log = crate::sys::fs::File::options().create(true).append(true).open(home.join("update.log"))?;
    std::process::Command::new(to)
        .arg("--home")
        .arg(home)
        .arg("--daemon")
        .arg(&b.daemon)
        .args(["--version", RELEASE, "--protocol", PROTOCOL, "--spare", &crate::sys::id().to_string()])
        .stdin(std::process::Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log)
        .spawn()
}

/// Looks after it on a thread of its own, for as long as the window is there.
pub fn watch(home: PathBuf, tx: Sender<Event>, say: Receiver<Say>, waker: Waker) {
    let Some(b) = bundled() else { return };
    let _ = crate::sys::thread::Builder::new().name("update".into()).spawn(move || {
        let mut child: Option<std::process::Child> = None;
        let mut last = None;
        let mut begun: Option<Instant> = None;
        // How the last try of this window's ended is not tried again by itself.
        let mut tried = false;
        let mut seen = false;
        loop {
            if let Some(c) = &mut child {
                if matches!(c.try_wait(), Ok(Some(_))) {
                    child = None;
                }
            }
            let going = child.is_some() || at_work(&home);
            let there = runs(&home);
            let shut = there.as_ref().is_none_or(|(_, p)| p != PROTOCOL);
            // This window was put back: the newer one's daemon didn't start.
            let put_back = || {
                let n = note(&home, false, false);
                (n.phase == "restored" && older(RELEASE, &n.to)).then_some(n)
            };
            let now = match &there {
                Some((v, p)) if v == RELEASE && p == PROTOCOL && !going && !seen => put_back(),
                Some((v, p)) if v == RELEASE && p == PROTOCOL => going.then(|| note(&home, true, false)).filter(|n| !matches!(n.phase.as_str(), "done" | "preparing" | "")),
                Some((v, _)) if older(RELEASE, v) => shut.then(|| Note { phase: "newer".into(), from: v.clone(), shut, ..Note::default() }),
                _ if going => Some(note(&home, true, shut)),
                _ => {
                    let n = note(&home, false, shut);
                    let to = read(home.join("update.json")).is_some_and(|v| v["to"] == RELEASE);
                    let bad = to && matches!(n.phase.as_str(), "restored" | "failed");
                    // With no daemon at all there is nothing to lose by it.
                    let hold = (there.is_some() && bad) || (tried && (bad || n.phase == "later"));
                    if !hold && begun.is_none_or(|t| t.elapsed() > Duration::from_secs(5)) {
                        begun = Some(Instant::now());
                        tried = true;
                        match begin(&home, &b) {
                            Ok(c) => child = Some(c),
                            Err(e) => {
                                let _ = tx.send(Event::Update(Some(Note { phase: "failed".into(), error: tr!("recursion-updater：{e}"), shut, ..Note::default() })));
                            }
                        }
                        continue;
                    }
                    // Put off, and the old one will do meanwhile: nothing more to say.
                    hold.then_some(n).filter(|n| shut || (n.phase != "later" && !seen))
                }
            };
            if last.as_ref() != Some(&now) {
                last = Some(now.clone());
                if tx.send(Event::Update(now)).is_err() {
                    return;
                }
                waker.wake();
            }
            match say.recv_timeout(Duration::from_millis(if going { 300 } else { 1500 })) {
                Ok(Say::Now) => drop(crate::sys::fs::write(home.join("update.now"), "")),
                Ok(Say::Later) => drop(crate::sys::fs::write(home.join("update.later"), "")),
                Ok(Say::Seen) => {
                    seen = true;
                    if there.as_ref().is_some_and(|(v, _)| v == RELEASE) {
                        let _ = crate::sys::fs::remove_file(home.join("update.json"));
                    }
                }
                Ok(Say::Again) => {
                    let _ = crate::sys::fs::remove_file(home.join("update.json"));
                    (tried, begun, seen) = (false, None, false);
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
            }
        }
    });
}

/// How this window was installed, and where: what a newer release is put in place of. None for one
/// built from source.
fn installed() -> Option<(&'static str, PathBuf)> {
    bundled()?;
    if let Some(p) = std::env::var_os("APPIMAGE").map(PathBuf::from).filter(|p| p.is_file()) {
        return Some(("appimage", p));
    }
    let exe = exe()?;
    if let Some(app) = exe.ancestors().find(|p| p.extension().is_some_and(|e| e == "app")) {
        return Some(("app", app.into()));
    }
    // Said by the package (scripts/pack-cpui.sh).
    let kind = crate::sys::fs::read_to_string(exe.parent()?.join("../lib/recursion/package")).ok()?;
    ["deb", "rpm"].into_iter().find(|k| *k == kind.trim()).map(|k| (k, exe.into()))
}

/// Whether there is a newer release, and how getting it goes.
#[derive(Clone, Default, PartialEq, Debug)]
pub enum Fresh {
    #[default]
    Unasked,
    Checking,
    Latest,
    There(String),
    /// Downloading, `got` of `total` bytes; `placing` once it is here.
    Coming { version: String, got: u64, total: Option<u64>, placing: bool },
    /// In place: the window is to open again as it.
    Placed,
    Failed { why: String, version: Option<String> },
}

#[derive(Clone, Default)]
pub struct Releases {
    state: std::sync::Arc<std::sync::Mutex<Fresh>>,
    /// Told of this one, and put off.
    pub hushed: Option<String>,
    /// The new window is opened: this one goes.
    left: bool,
    began: bool,
}

const EVERY: Duration = Duration::from_secs(6 * 60 * 60);

impl Releases {
    pub fn now(&self) -> Fresh {
        self.state.lock().unwrap().clone()
    }

    #[cfg(test)]
    pub fn set(&self, f: Fresh) {
        *self.state.lock().unwrap() = f;
    }

    /// Asked for at the start, then every few hours. What goes wrong then is not told: Settings does.
    fn begin(&mut self, home: &Path, waker: &Waker) {
        if std::mem::replace(&mut self.began, true) || installed().is_none() {
            return;
        }
        let (me, home, waker) = (self.clone(), home.to_path_buf(), waker.clone());
        let _ = crate::sys::thread::Builder::new().name("releases".into()).spawn(move || loop {
            me.check(&home, &waker, true);
            crate::sys::thread::sleep(EVERY);
        });
    }

    pub fn check(&self, home: &Path, waker: &Waker, quiet: bool) {
        {
            let mut s = self.state.lock().unwrap();
            if matches!(*s, Fresh::Checking | Fresh::Coming { .. } | Fresh::Placed) {
                return;
            }
            *s = Fresh::Checking;
        }
        waker.wake();
        let mut found = None;
        let r = ask("check", home, |v| found = v["version"].as_str().map(str::to_string));
        *self.state.lock().unwrap() = match (r, found) {
            (Ok(()), Some(v)) => Fresh::There(v),
            (Ok(()), None) => Fresh::Latest,
            (Err(_), _) if quiet => Fresh::Unasked,
            (Err(why), _) => Fresh::Failed { why, version: None },
        };
        waker.wake();
    }

    fn get(&self, home: &Path, version: String, waker: &Waker) {
        let (state, home, waker) = (self.state.clone(), home.to_path_buf(), waker.clone());
        *state.lock().unwrap() = Fresh::Coming { version: version.clone(), got: 0, total: None, placing: false };
        let _ = crate::sys::thread::Builder::new().name("releases".into()).spawn(move || {
            let mut done = false;
            let r = ask("install", &home, |v| {
                done |= v["done"].is_string();
                let mut s = state.lock().unwrap();
                if let Fresh::Coming { got, total, placing, .. } = &mut *s {
                    *placing |= v["placing"] == true;
                    if let Some(n) = v["got"].as_u64() {
                        (*got, *total) = (n, v["total"].as_u64());
                    }
                }
                waker.wake();
            });
            *state.lock().unwrap() = match r {
                Ok(()) if done => Fresh::Placed,
                Ok(()) => Fresh::Failed { why: tr!("recursion-updater 沒有說完").into(), version: Some(version) },
                Err(why) => Fresh::Failed { why, version: Some(version) },
            };
            waker.wake();
        });
    }
}

/// `recursion-updater check|install`: each line it says, then its end.
fn ask(what: &str, home: &Path, mut line: impl FnMut(Value)) -> Result<(), String> {
    use std::io::{BufRead, Read};
    let (kind, app) = installed().ok_or(tr!("這個版本是從原始碼編譯的，不會自己更新"))?;
    let program = placed(home, &bundled().ok_or("recursion-updater")?).map_err(|e| tr!("recursion-updater：{e}"))?;
    let mut c = std::process::Command::new(program)
        .args([what, "--feed", FEED, "--key", KEY, "--version", RELEASE, "--kind", kind, "--home"])
        .arg(home)
        .arg("--app")
        .arg(app)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| tr!("recursion-updater：{e}"))?;
    for l in std::io::BufReader::new(c.stdout.take().unwrap()).lines().map_while(Result::ok) {
        if let Ok(v) = serde_json::from_str(&l) {
            line(v);
        }
    }
    let mut err = String::new();
    let _ = c.stderr.take().unwrap().read_to_string(&mut err);
    match c.wait() {
        Ok(s) if s.success() => Ok(()),
        Ok(s) if err.trim().is_empty() => Err(s.to_string()),
        Ok(_) => Err(err.trim().into()),
        Err(e) => Err(e.to_string()),
    }
}

/// This window's program again, as it now is on disk.
fn again() -> std::io::Result<()> {
    begun(&std::env::args_os().skip(1).filter(|_| !cfg!(target_os = "macos")).collect::<Vec<_>>())
}

/// Another window of this program, of the Recursion on `host`.
pub fn window_of(host: &str) -> std::io::Result<()> {
    let live = std::env::args_os().skip(1).filter(|a| a == "--live");
    begun(&live.chain(["--remote".into(), host.into()]).collect::<Vec<_>>())
}

fn begun(args: &[std::ffi::OsString]) -> std::io::Result<()> {
    use std::process::{Command, Stdio};
    let mut c = match installed() {
        // Told its folder by a variable, it is to be told again: what `open` starts isn't.
        Some(("app", app)) if std::env::var_os("RECURSION_HOME").is_some() => Command::new(app.join("Contents/MacOS/recursion-cpui")),
        Some(("app", app)) => {
            let mut c = Command::new("/usr/bin/open");
            c.arg("-n").arg(app);
            if !args.is_empty() {
                c.arg("--args");
            }
            c
        }
        Some((_, app)) => Command::new(app),
        None => Command::new(exe().ok_or(std::io::Error::other("no program"))?),
    };
    if std::env::var_os("APPIMAGE").is_some() {
        // The new one says its own.
        for k in ["APPDIR", "APPIMAGE", "ARGV0", "OWD"] {
            c.env_remove(k);
        }
    }
    let mut c = c.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    // Not left behind as a dead one when it ends before this window.
    let _ = crate::sys::thread::Builder::new().name("beside".into()).spawn(move || c.wait());
    Ok(())
}

impl Window {
    /// Each frame: asks for newer releases when it is time, opens again once one is in place, and says
    /// that there is one.
    pub fn releases(&mut self, ui: &mut Ui<'_>) {
        if !self.home.as_os_str().is_empty() {
            self.fresh.begin(&self.home, &ui.waker());
        }
        match self.fresh.now() {
            // What is drawn is kept first.
            Fresh::Placed if !self.fresh.left && !self.boards_rest() => ui.request_repaint_after(Duration::from_millis(50)),
            // Once: a frame may still come before the window is gone.
            Fresh::Placed if !std::mem::replace(&mut self.fresh.left, true) => {
                if let Err(e) = again() {
                    self.fresh.left = false;
                    self.leaving = None;
                    *self.fresh.state.lock().unwrap() = Fresh::Failed { why: tr!("新版裝好了，但沒有自己重開（{e}）。請關掉再打開 Recursion。"), version: None };
                } else {
                    ui.quit();
                }
            }
            Fresh::There(v) if self.update.is_none() && self.fresh.hushed.as_ref() != Some(&v) && !ui.is_dialog_open("settings") => {
                let l = look(ui);
                ui.column().absolute().top(52).right(16).w(300).p(14).gap(10).rounded(12).bg(l.menu).border(1, l.line_strong).children(|ui| {
                    ui.text(tr!("新版 {v} 可以更新了")).text_size(14).font_semibold();
                    ui.row().gap(8).children(|ui| {
                        if ui.button(tr!("查看")).primary().small().clicked() {
                            self.fresh.hushed = Some(v.clone());
                            self.acts.push(Act::Settings(crate::settings::Page::About));
                        }
                        if ui.button(tr!("稍後")).small().clicked() {
                            self.fresh.hushed = Some(v.clone());
                        }
                    });
                });
            }
            _ => {}
        }
    }

    /// Settings › 軟體資訊.
    pub fn release_box(&mut self, ui: &mut Ui<'_>) {
        let l = look(ui);
        let now = self.fresh.now();
        let mb = |n: u64| format!("{:.1}", n as f64 / 1048576.0);
        let line = match &now {
            Fresh::Unasked => tr!("檢查有沒有新版本").into(),
            Fresh::Checking => tr!("檢查中…").into(),
            Fresh::Latest => tr!("已經是最新版本").into(),
            Fresh::There(v) => tr!("新版 {v} 可以更新了"),
            Fresh::Coming { version, placing: true, .. } => tr!("{version} 下載好了，正在安裝，完成後會自動重新開啟"),
            Fresh::Coming { version, .. } => tr!("正在下載 {version}，完成後會自動重開"),
            Fresh::Placed => tr!("正在重新開啟…").into(),
            Fresh::Failed { why, .. } if why.starts_with(tr!("新版裝好了")) => why.clone(),
            Fresh::Failed { why, .. } => tr!("檢查或更新失敗，稍後再試\n{why}"),
        };
        ui.row().w_fill().px(16).py(14).gap(16).items_center().rounded(10).border(1, l.line).children(|ui| {
            ui.column().w_fill().gap(6).children(|ui| {
                ui.text(tr!("軟體更新")).text_size(13).font_semibold();
                crate::settings::hint(ui, l, &line);
                if let Fresh::Coming { got, total, placing, .. } = &now {
                    let part = if *placing { Some(1.0) } else { total.filter(|t| *t > 0).map(|t| (*got as f64 / t as f64).min(1.0)) };
                    ui.progress(part);
                    if !placing {
                        let of = total.map_or(String::new(), |t| format!(" / {}", mb(t)));
                        ui.text(format!("{}{of} MB", mb(*got))).mono().text_size(12).text_color(l.dim);
                    }
                }
            });
            match &now {
                Fresh::There(v) | Fresh::Failed { version: Some(v), .. } => {
                    if ui.button(tr!("更新並重開")).primary().small().clicked() {
                        self.fresh.get(&self.home, v.clone(), &ui.waker());
                    }
                }
                Fresh::Coming { .. } | Fresh::Placed => {}
                _ => {
                    if crate::settings::small(ui, tr!("檢查更新"), now != Fresh::Checking) {
                        let (me, home, waker) = (self.fresh.clone(), self.home.clone(), ui.waker());
                        let _ = crate::sys::thread::Builder::new().name("releases".into()).spawn(move || me.check(&home, &waker, false));
                    }
                }
            }
        });
    }

    /// Over the window's upper right corner: what the change of daemons is at, and what can be said to it.
    pub fn update_card(&mut self, ui: &mut Ui<'_>) {
        let Some(n) = self.update.clone() else { return };
        let l = look(ui);
        let title = match n.phase.as_str() {
            "waiting" => tr!("新版 {RELEASE} 準備好了"),
            "closing" | "copying" | "starting" => tr!("正在換成 {RELEASE}…"),
            "restoring" => tr!("{RELEASE} 開不起來，正在換回 {}…", n.from),
            "restored" => tr!("沒有換成 {}，已經換回 {}", if n.to.is_empty() { RELEASE } else { &n.to }, n.from),
            "failed" => tr!("沒有換成 {RELEASE}"),
            "later" => tr!("還沒換成 {RELEASE}"),
            "newer" => tr!("這個視窗是舊版").into(),
            _ => tr!("正在準備 {RELEASE}…"),
        };
        let line = match n.phase.as_str() {
            "waiting" if n.busy.is_none() => tr!("問不到有誰在工作。可以現在換，正在做的會中斷。"),
            "waiting" => tr!("這些做完就會自動換上。現在換的話，它們會中斷，已經寫好的內容會留著："),
            "closing" => tr!("正在關閉舊視窗和舊的背景程式"),
            "copying" => tr!("正在備份資料"),
            "starting" => tr!("正在啟動新的背景程式"),
            "restored" => tr!("資料和原來一樣，可以繼續用。"),
            "failed" if !n.shut => tr!("原來的背景程式還在跑，可以繼續用。"),
            "later" => tr!("這個視窗要換好才能用。"),
            "newer" => tr!("背景程式已經更新，請關掉這個視窗，再重新打開 Recursion。"),
            _ => "",
        };
        let mut say = None;
        ui.column().absolute().top(52).right(16).w(360).p(14).gap(8).rounded(12).bg(l.menu).border(1, l.line_strong).children(|ui| {
            ui.text(title).text_size(14).font_semibold();
            if !line.is_empty() {
                ui.text(line).text_size(12.5).text_color(l.dim);
            }
            let busy = n.busy.as_deref().filter(|_| n.phase == "waiting").unwrap_or_default();
            for b in busy.iter().take(5) {
                ui.text(b.as_str()).text_size(12.5).text_color(l.fg2).truncate();
            }
            if busy.len() > 5 {
                ui.text(tr!("還有 {} 個", busy.len() - 5)).text_size(12.5).text_color(l.dim);
            }
            if !n.error.is_empty() {
                ui.text(n.error.as_str()).text_size(11.5).text_color(l.dim).selectable();
            }
            let mut button = |ui: &mut Ui<'_>, name: &str, main: bool, what: Say| {
                let b = ui.button(name).small();
                if (if main { b.primary() } else { b }).clicked() {
                    say = Some(what);
                }
            };
            match n.phase.as_str() {
                "waiting" => {
                    ui.row().gap(8).children(|ui| {
                        button(ui, tr!("現在換"), true, Say::Now);
                        button(ui, tr!("稍後"), false, Say::Later);
                    });
                }
                "restored" | "failed" | "later" if !n.going => {
                    ui.row().gap(8).children(|ui| {
                        // Not by the window put back: the newer one is asked for in Settings.
                        if !older(RELEASE, &n.to) {
                            button(ui, if n.phase == "later" { tr!("繼續更新") } else { tr!("再試一次") }, true, Say::Again);
                        }
                        if !n.shut {
                            button(ui, tr!("知道了"), false, Say::Seen);
                        }
                    });
                }
                _ => {}
            }
        });
        if let Some(s) = say {
            self.acts.push(Act::Update(s));
        }
    }
}

#[cfg(test)]
mod tests {
    /// After it died, a daemon's number may be another program's (this one's).
    #[test]
    fn another_program_is_no_daemon() {
        assert!(!super::is_daemon(crate::sys::id() as i32));
    }
}
