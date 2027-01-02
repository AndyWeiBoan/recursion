//! Pages in the window: a document an agent wrote, a browser's. A document is drawn by Blitz
//! (../recursion-doc), at a small part of the memory; a browser's page, and a document Blitz can't do,
//! by the WebKit the computer has (../recursion-web). Each is a process of its own, begun with its first
//! page and ended with its last; here their pictures are shown, and the hand and the keyboard passed on.
//! On the Mac WebKit's pages are views of the system's over the window instead (mac.rs), told the same.
//! WebKit's pages take much memory: `MOST` of them are awake at once, those not looked at asleep.

use crate::icons;
use crate::look::{look, tool, tool_if, Look};
use crate::settings::step;
use crate::view::{Act, Window};
use cpui::{Bitmap, Key, KeyCode, Place, Rect, Response, Sizing, Typed, Ui, Waker};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use crate::sys::time::{Duration, Instant};

/// A chosen size is told to the page this long after the last one it hasn't answered to.
const HOLD: Duration = Duration::from_millis(400);

/// So many of WebKit's pages are awake at once, in the whole window.
const MOST: usize = if crate::sys::WEB { 12 } else { 3 };
/// One that wouldn't sleep is asked again after this.
const AGAIN: Duration = Duration::from_secs(8);
/// A step of an agent's waits this long for its page to have room.
const PATIENCE: Duration = Duration::from_secs(50);
/// How large a page is that an agent opens where nobody looks.
const UNSEEN: (i32, i32, f32) = (1280, 800, 1.0);

/// One of the programs that draw: beside this one, or where its own code is built.
pub fn beside(name: &str) -> Option<PathBuf> {
    let me = std::env::current_exe().ok()?;
    let dev = ["..", "../../tools"].map(|d| Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("{d}/{name}/target/debug/{name}")));
    // A test is a folder further down.
    me.ancestors().skip(1).take(2).map(|d| d.join(name)).chain(dev.into_iter().filter(|_| cfg!(debug_assertions))).find(|p| p.is_file())
}

/// Blitz's, which draws documents.
fn light_program() -> Option<&'static PathBuf> {
    static AT: std::sync::LazyLock<Option<PathBuf>> = std::sync::LazyLock::new(|| beside("recursion-doc"));
    AT.as_ref()
}

/// WebKit's. It is there where WebKit itself may be missing.
fn program() -> Option<&'static PathBuf> {
    static AT: std::sync::LazyLock<Option<PathBuf>> = std::sync::LazyLock::new(|| beside("recursion-web").filter(|_| cfg!(target_os = "linux")));
    AT.as_ref()
}

/// Whether a document has nothing in it that is known to be WebKit's alone: the net, another page
/// or a drawing in it, a question its script waits for, a file to save, `:has()` in its styles, things
/// that move, or that stay as the rest is scrolled: Blitz draws those over what is around their box.
fn plain(html: &str) -> bool {
    let low = html.to_ascii_lowercase();
    let has = |all: &[&str]| all.iter().any(|w| low.contains(w));
    let from_net = low.match_indices("http").any(|(i, _)| {
        let before = low[..i].trim_end_matches(['"', '\'', '(', ' ']);
        ["src=", "url", "@import", "import", "from", "fetch", "srcset="].iter().any(|w| before.ends_with(w))
    }) || low.split("<link").skip(1).any(|l| l.split('>').next().is_some_and(|l| l.contains("stylesheet") && l.contains("http")));
    let asks = |w: &str| low.match_indices(w).any(|(i, _)| !low[..i].ends_with("send") && !low[..i].ends_with(|c: char| c.is_ascii_alphanumeric()));
    // What only comes in, once, does with Blitz.
    let moves = low.contains("@keyframes") && low.contains("infinite");
    let pinned = low.match_indices("sticky").any(|(i, _)| low[..i].trim_end_matches("-webkit-").trim_end().strip_suffix(':').is_some_and(|b| b.trim_end().ends_with("position")));
    !from_net
        && !moves
        && !pinned
        && !asks("confirm(")
        && !asks("prompt(")
        && !has(&[":has(", "requestanimationframe", ".animate(", "<canvas", "getcontext(", "<iframe", "<video", "<audio", "<select multiple", "<object", "<embed", "new worker(", "createobjecturl", "new blob(", "dispatchevent(", "observer(", "domparser", "createrange(", "showpopover", " popover", " download", ".download", "intl.", "tolocaledatestring", "tolocaletimestring", "indexeddb", "contenteditable", "designmode", "type=\"range", "type=\"date", "type=\"color", "type=\"file", "type=range", "type=date", "type=color", "type=file"])
}

/// Whether documents can be shown here at all.
pub fn there() -> bool {
    light_program().is_some() || kit() || crate::sys::WEB
}

/// Whether WebKit's pages are views over the window, which the system draws and works by itself. A
/// test has no window for them.
const OVER: bool = cfg!(any(all(target_os = "macos", not(test)), target_arch = "wasm32"));

/// Whether pages of the net can be, once WebKit is there.
pub fn kit() -> bool {
    !crate::sys::WEB && (OVER || program().is_some())
}

struct Engine {
    by: By,
    from: Receiver<(Value, Vec<u8>)>,
}

/// Who draws: a program beside this one, or the system in this one.
enum By {
    Program(std::process::Child, Sender<String>),
    #[cfg(all(target_os = "macos", not(test)))]
    Here(crate::mac::Pages),
    /// Frames over the page (web/sheets.js), documents only.
    #[cfg(target_arch = "wasm32")]
    Sheets,
}

#[cfg(target_arch = "wasm32")]
mod sheets {
    use wasm_bindgen::prelude::*;
    #[wasm_bindgen(module = "/web/sheets.js")]
    extern "C" {
        pub fn begin(say: &Closure<dyn FnMut(String)>);
        pub fn tell(m: &str);
        pub fn outside(html: &str);
    }
}

/// Opens a document in a tab of its own.
#[cfg(target_arch = "wasm32")]
pub fn outside(html: &str) {
    sheets::outside(&bridged(html));
}

/// The bridge first in its <head>, a doctype before it kept.
#[cfg(target_arch = "wasm32")]
fn bridged(html: &str) -> String {
    let low = html.to_ascii_lowercase();
    let end = |from: usize| low[from..].find('>').map(|i| from + i + 1);
    let at = low.find("<head").filter(|i| !low[i + 5..].starts_with(|c: char| c.is_ascii_alphanumeric())).and_then(end).or_else(|| low.trim_start().starts_with("<!doctype").then(|| end(0)).flatten()).unwrap_or(0);
    format!("{}{}{}", &html[..at], include_str!("../../recursion-web/src/bridge.html"), &html[at..])
}

impl Engine {
    fn begin(light: bool, home: &Path, waker: Waker) -> std::io::Result<Engine> {
        use std::process::{Command, Stdio};
        #[cfg(all(target_os = "macos", not(test)))]
        if !light {
            let (tx, from) = channel();
            let pages = crate::mac::Pages::begin(tx, waker, !home.as_os_str().is_empty()).ok_or(std::io::ErrorKind::NotFound)?;
            return Ok(Engine { by: By::Here(pages), from });
        }
        #[cfg(target_arch = "wasm32")]
        {
            let (tx, from) = channel();
            let say = wasm_bindgen::closure::Closure::new(move |m: String| {
                if let Ok(m) = serde_json::from_str(&m) {
                    let _ = tx.send((m, vec![]));
                    waker.wake();
                }
            });
            sheets::begin(&say);
            say.forget();
            return Ok(Engine { by: By::Sheets, from });
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
        let at = if light { light_program() } else { program() }.ok_or(std::io::ErrorKind::NotFound)?;
        let mut child = Command::new(at).args(Some(home.join("cpui-web")).filter(|_| !light && !home.as_os_str().is_empty())).stdin(Stdio::piped()).stdout(Stdio::piped()).env("RECURSION_DOC_PARTS", "1").spawn()?;
        let (mut stdin, stdout) = (child.stdin.take().expect("piped"), child.stdout.take().expect("piped"));
        let (to, lines) = channel::<String>();
        crate::sys::thread::spawn(move || {
            for l in lines {
                if stdin.write_all(l.as_bytes()).is_err() {
                    return;
                }
            }
        });
        // Pictures come through it, of 20 MB and more: with the usual room of 64 KB the two programs
        // wake each other hundreds of times for one.
        #[cfg(target_os = "linux")]
        // SAFETY: only asks for room in a pipe that is ours; refused, it stays as it is.
        unsafe {
            use std::os::fd::AsRawFd;
            libc::fcntl(stdout.as_raw_fd(), libc::F_SETPIPE_SZ, 1 << 20);
        }
        let (tx, from) = channel();
        crate::sys::thread::spawn(move || {
            let mut out = std::io::BufReader::with_capacity(1 << 20, stdout);
            let mut line = String::new();
            while out.read_line(&mut line).is_ok_and(|n| n > 0) {
                let Ok(m) = serde_json::from_str::<Value>(&line) else { break };
                line.clear();
                let mut bytes = vec![0; m["len"].as_u64().unwrap_or(0) as usize];
                if out.read_exact(&mut bytes).is_err() || tx.send((m, bytes)).is_err() {
                    break;
                }
                waker.wake();
            }
            let _ = tx.send((json!({ "t": "end" }), vec![]));
            waker.wake();
        });
        Ok(Engine { by: By::Program(child, to), from })
        }
    }

    fn tell(&self, m: Value) {
        match &self.by {
            By::Program(_, to) => drop(to.send(format!("{m}\n"))),
            #[cfg(all(target_os = "macos", not(test)))]
            By::Here(pages) => pages.tell(&m),
            #[cfg(target_arch = "wasm32")]
            By::Sheets => {
                let mut m = m;
                if m["t"] == "open" {
                    m["html"] = bridged(m["html"].as_str().unwrap_or_default()).into();
                    m["quote"] = tr!("引用回覆").into();
                }
                sheets::tell(&m.to_string());
            }
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        // It holds nothing but what it draws; what its pages keep is on disk.
        #[allow(irrefutable_let_patterns)] // But for the Mac.
        if let By::Program(child, _) = &mut self.by {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[cfg(test)]
impl Engine {
    fn child(&self) -> &std::process::Child {
        let By::Program(c, _) = &self.by;
        c
    }

    fn end(&mut self) -> std::io::Result<()> {
        let By::Program(c, _) = &mut self.by;
        c.kill()
    }
}

impl Engine {
    /// It is there no more; why, if it said so by a number.
    fn code(&mut self) -> Option<i32> {
        match &mut self.by {
            By::Program(child, _) => child.wait().ok()?.code(),
            #[cfg(all(target_os = "macos", not(test)))]
            By::Here(_) => None,
            #[cfg(target_arch = "wasm32")]
            By::Sheets => None,
        }
    }
}

/// Another page's choices, to be drawn here: a `<select>`'s.
struct Options {
    at: Rect,
    all: Vec<(String, bool, bool, bool)>,
}

#[derive(Default)]
struct Page {
    glide: Glide,
    id: u64,
    /// The document's edition it shows; its window's address as last seen, and as last told to the
    /// daemon.
    rev: u64,
    of: String,
    told: String,
    /// The size and scale asked for, and when.
    size: (i32, i32, f32),
    asked: Option<Instant>,
    /// Its picture, as much of it as came.
    px: Vec<u8>,
    wide: (u32, u32),
    fresh: bool,
    picture: Option<Bitmap>,
    title: String,
    url: String,
    loading: bool,
    back: bool,
    on: bool,
    /// It can't be drawn at all, and why; some of it isn't.
    failed: Option<String>,
    lacks: bool,
    /// A hand was at it: it isn't changed for another by itself.
    used: bool,
    /// WebKit let go of it but for its last picture; is asked to; wouldn't, at the first asking or
    /// at the second, and when.
    asleep: bool,
    napping: Option<Instant>,
    stays: u8,
    stayed: Option<Instant>,
    looked: Option<Instant>,
    /// Steps an agent has going in it.
    steps: u32,
    /// How much of its size it is drawn at.
    part: f32,
    /// What the pointer is over: a link, or text.
    over: String,
    options: Option<Options>,
    /// What its script asks and waits for: how (alert, confirm, prompt, leave), its words, the answer.
    asks: Option<(String, String, String)>,
    /// What the other button was pressed on in a document: words, or a picture.
    pick: Option<(String, bool)>,
    held: bool,
    was: Option<(f32, f32)>,
    /// Where the words it is being written in are, if that is known; and what an input method is
    /// making for it.
    field: Option<Rect>,
    making: String,
    inside: bool,
    focused: bool,
    focus: bool,
    seen: bool,
    shown: bool,
    /// Where it is over the window this frame, and as it was last told (`OVER`).
    place: Option<Value>,
    placed: Option<Value>,
}

/// A document's text: which edition was asked for, and what came.
#[derive(Default)]
struct Text {
    rev: u64,
    html: Option<String>,
    gone: bool,
}

/// Something an agent does in its browser (`browse_req` of the daemon's).
struct Step {
    id: Value,
    panel: String,
    op: String,
    args: Value,
    since: Instant,
}

/// Whether WebKit is there: known once it was to be begun.
#[derive(Default, Clone, PartialEq)]
pub enum Kit {
    #[default]
    There,
    Missing,
    Coming,
    Failed(String),
}

#[derive(Default)]
pub struct Web {
    /// WebKit's, and Blitz's.
    engine: Option<Engine>,
    light: Option<Engine>,
    pub kit: Kit,
    /// Asked about once; an answer of no holds for as long as the window is open.
    offered: bool,
    /// Documents Blitz can't do, in this edition.
    cant: HashMap<String, u64>,
    next: u64,
    pages: HashMap<String, Page>,
    docs: HashMap<String, Text>,
    /// Pages to be drawn on once their picture is there, and from which panel.
    marks: HashMap<String, (String, u64)>,
    /// Documents asked for to be opened in the system's browser.
    pub outside: HashSet<String>,
    /// Documents asked for to be saved, and by what name.
    pub saving: HashMap<String, String>,
    /// The address the window asked for is to be at once it is there.
    pub bound: Option<String>,
    /// Each browser's address as written: its text, whether it has the keyboard, whether it is to.
    bars: HashMap<String, (String, bool, bool)>,
    waiting: VecDeque<Step>,
    going: Vec<(Value, String)>,
}

/// Whether Blitz draws it: its number is odd then.
fn light(id: u64) -> bool {
    id % 2 == 1
}

impl Web {
    /// The daemon went: what was asked of it is asked again.
    pub fn lost(&mut self) {
        self.docs.retain(|_, d| d.html.is_some());
        self.outside.clear();
        self.saving.clear();
        self.waiting.clear();
    }

    /// Pages of windows that are no more go; those beside a chat go once they aren't looked at.
    pub fn keep(&mut self, is: impl Fn(&str) -> bool) {
        self.bars.retain(|k, _| is(k));
        let gone: Vec<String> = self.pages.keys().filter(|k| !k.starts_with("beside:") && !is(k)).cloned().collect();
        gone.iter().for_each(|k| self.close(k));
    }

    fn close(&mut self, key: &str) {
        if let Some(p) = self.pages.remove(key) {
            self.tell(p.id, json!({ "t": "close" }));
        }
    }

    fn tell(&self, id: u64, mut m: Value) {
        m["id"] = id.into();
        if let Some(e) = if light(id) { &self.light } else { &self.engine } {
            e.tell(m);
        }
    }

    /// Whether there is room for one more of WebKit's pages to be awake, or for `name`, which is; if
    /// not, one is asked to sleep: the one not looked at for longest, and last those written in.
    /// None: none can.
    fn room(&mut self, name: &str) -> Option<bool> {
        let awake = |p: &Page| p.id != 0 && !light(p.id) && !p.asleep && p.failed.is_none();
        if self.pages.iter().filter(|(k, p)| *k != name && awake(p)).count() < MOST {
            return Some(true);
        }
        if self.pages.iter().any(|(k, p)| k != name && awake(p) && p.napping.is_some_and(|t| t.elapsed() < AGAIN)) {
            return Some(false);
        }
        let may = |p: &Page| awake(p) && !p.shown && !p.seen && p.steps == 0 && (p.stays < 2 || p.stayed.is_none_or(|t| t.elapsed() > AGAIN));
        let next = self.pages.iter_mut().filter(|(k, p)| *k != name && may(p)).min_by_key(|(_, p)| (p.stays.min(1), p.looked));
        let (id, pressed) = next.map(|(_, p)| {
            p.napping = Some(Instant::now());
            (p.id, p.stays > 0)
        })?;
        self.tell(id, json!({ "t": "nap", "pressed": pressed }));
        Some(false)
    }

    /// Who draws a page, once it is there: WebKit (false) or Blitz; and whether it is asleep.
    pub fn by(&self, name: &str) -> Option<(bool, bool)> {
        self.pages.get(name).filter(|p| p.id != 0).map(|p| (light(p.id), p.asleep))
    }

    /// An agent's step: taken once its page has room.
    pub fn step(&mut self, m: &Value) {
        let s = |k: &str| m[k].as_str().unwrap_or_default().to_string();
        self.waiting.push_back(Step { id: m["id"].clone(), panel: s("panel"), op: s("op"), args: m["args"].clone(), since: Instant::now() });
    }

    /// Whether pages are being drawn at all.
    #[cfg(test)]
    pub fn runs(&self) -> bool {
        self.engine.is_some() || self.light.is_some()
    }
}

/// What is typed as an address: a scheme of a page's stays, http for this computer, https for
/// hosts, else it is searched for.
pub fn address(input: &str) -> String {
    let s = input.trim();
    let low = s.to_lowercase();
    if ["http://", "https://", "file://", "about:"].iter().any(|p| low.starts_with(p)) {
        return s.into();
    }
    if s.starts_with('/') {
        return format!("file://{s}");
    }
    let host = low.split(['/', '?', '#']).next().unwrap_or("");
    let (name, port) = host.rsplit_once(':').filter(|(_, p)| !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit())).map_or((host, false), |(n, _)| (n, true));
    if ["localhost", "127.0.0.1", "[::1]", "0.0.0.0"].contains(&name) {
        return format!("http://{s}");
    }
    let end = name.rsplit_once('.').is_some_and(|(a, b)| !a.is_empty() && b.len() >= 2 && b.bytes().all(|c| c.is_ascii_lowercase()));
    if !s.contains(char::is_whitespace) && (end || (port && name.contains('.'))) {
        return format!("https://{s}");
    }
    let mut q = String::new();
    for b in s.bytes() {
        match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => q.push(b as char),
            _ => q.push_str(&format!("%{b:02X}")),
        }
    }
    format!("https://duckduckgo.com/?q={q}")
}

thread_local! {
    static ASKED: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// An address pressed where the window isn't at hand: gone to in its next frame.
pub fn visit(url: &str) {
    ASKED.with(|a| a.borrow_mut().push(url.into()));
}

/// An address of the net's.
pub fn on_net(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://")
}

/// A key by its name in GDK, and its modifiers' mask; none: it types text, which comes by itself.
fn key(s: cpui::Shortcut) -> Option<(String, u32)> {
    let m = s.mods;
    let mut mods = m.shift as u32 | (m.ctrl as u32) << 2 | (m.alt as u32) << 3 | (m.cmd as u32) << 28;
    let name = match s.key {
        KeyCode::Char(c) if m.ctrl || m.alt || m.cmd => if m.shift { c.to_ascii_uppercase() } else { c }.to_string(),
        KeyCode::Char(_) => return None,
        KeyCode::Named(k) => match k {
            Key::Space if m.ctrl => "space",
            Key::Space => return None,
            Key::WordLeft | Key::WordRight => {
                mods |= 4;
                if k == Key::WordLeft { "Left" } else { "Right" }
            }
            Key::Backspace => "BackSpace",
            Key::Delete => "Delete",
            Key::Insert => "Insert",
            Key::Left => "Left",
            Key::Right => "Right",
            Key::Up => "Up",
            Key::Down => "Down",
            Key::Home => "Home",
            Key::End => "End",
            Key::Enter => "Return",
            Key::Tab if m.shift => "ISO_Left_Tab",
            Key::Tab => "Tab",
            Key::Escape => "Escape",
            Key::PageUp => "Page_Up",
            Key::PageDown => "Page_Down",
            Key::F1 => "F1",
            Key::F2 => "F2",
            Key::F3 => "F3",
            Key::F4 => "F4",
            Key::F5 => "F5",
            Key::F6 => "F6",
            Key::F7 => "F7",
            Key::F8 => "F8",
            Key::F9 => "F9",
            Key::F10 => "F10",
            Key::F11 => "F11",
            Key::F12 => "F12",
            _ => return None,
        }
        .into(),
    };
    Some((name, mods))
}

/// What a page is of.
#[derive(Clone, Copy)]
enum Of<'a> {
    Doc { project: &'a str, id: &'a str },
    /// A browser's, at this address.
    Web(&'a str),
}

/// How wide a page is drawn, for one to be looked at as on something else; as wide as it is here.
const WIDTHS: [(&str, u16); 4] = [("", 0), ("phone", 390), ("tablet", 820), ("desktop", 1280)];

impl Window {
    /// Texts of documents the daemon sent.
    pub fn take_docs(&mut self, ui: &mut Ui<'_>) {
        for (id, html) in std::mem::take(&mut self.model.docs) {
            if self.web.outside.remove(&id) {
                match &html {
                    Some(h) => {
                        if let Err(e) = self.show_doc(&id, h) {
                            ui.toast(tr!("打不開文件：{e}"));
                        }
                    }
                    None => drop(ui.toast(tr!("這份文件已經不存在。"))),
                }
            }
            if let Some(name) = self.web.saving.remove(&id) {
                match html.as_ref().map(|h| self.doc_file(&id, &name, h)) {
                    Some(Ok(file)) => self.media.save(ui, file),
                    Some(Err(e)) => drop(ui.toast(tr!("存不了：{e}"))),
                    None => drop(ui.toast(tr!("這份文件已經不存在。"))),
                }
            }
            if let Some(name) = self.mat.waits.remove(&id) {
                match html.as_ref().map(|h| self.doc_file(&id, &name, h)) {
                    Some(Ok(file)) => self.mat.saving.push(file),
                    _ => self.mat.unsaved.push(name),
                }
            }
            if let Some(d) = self.web.docs.get_mut(&id) {
                (d.gone, d.html) = (html.is_none(), html);
            }
        }
    }

    /// What the pages said since the last frame.
    pub fn web_news(&mut self, ui: &mut Ui<'_>) {
        let mut shots = Vec::new();
        let all: Vec<_> = [(false, &self.web.engine), (true, &self.web.light)].into_iter().filter_map(|(l, e)| Some((l, e.as_ref()?))).flat_map(|(l, e)| e.from.try_iter().map(move |m| (l, m)).collect::<Vec<_>>()).collect();
        for (by, (m, bytes)) in all {
            if m["t"] == "end" {
                self.ended(ui, by);
                continue;
            }
            if m["t"] == "saved" {
                match (m["path"].as_str(), m["error"].as_str()) {
                    (Some(path), _) => ui.toast(tr!("已存到 {path}")),
                    (_, e) => ui.toast(tr!("存不了檔案：{}", e.unwrap_or_default())),
                };
                continue;
            }
            if m["t"] == "did" {
                if let Some(i) = self.web.going.iter().position(|(id, _)| *id == m["req"]) {
                    let (id, name) = self.web.going.remove(i);
                    if let Some(p) = self.web.pages.get_mut(&name) {
                        (p.steps, p.looked) = (p.steps.saturating_sub(1), Some(Instant::now()));
                    }
                    self.acts.push(Act::Quiet(json!({ "t": "browse_result", "id": id, "ok": m["ok"], "result": m["result"], "error": m["error"] })));
                }
                continue;
            }
            let id = m["id"].as_u64().unwrap_or(0);
            if m["t"] == "noshot" {
                self.web.marks.retain(|k, _| self.web.pages.get(k).is_none_or(|p| p.id != id));
                self.acts.push(Act::Say(tr!("這一頁拍不下來，請再按一次「標示」").into()));
                continue;
            }
            let Some((name, p)) = self.web.pages.iter_mut().find(|(_, p)| p.id == id) else { continue };
            let text = |k: &str| m[k].as_str().unwrap_or_default().to_string();
            let num = |k: &str| m[k].as_u64().unwrap_or(0) as usize;
            match m["t"].as_str().unwrap_or_default() {
                "frame" => {
                    let (w, h) = (num("w"), num("h"));
                    // WebKit's is one part, a document's may be several.
                    let parts: Vec<[usize; 4]> = serde_json::from_value(m["parts"].clone()).unwrap_or_else(|_| vec![[num("x"), num("y"), num("dw"), num("dh")]]);
                    let up = m["up"].as_i64().unwrap_or(0) as isize;
                    if p.wide != (w as u32, h as u32) {
                        p.wide = (w as u32, h as u32);
                        p.px = vec![255; w * h * 4];
                    }
                    if parts == [[0, 0, w, h]] && bytes.len() == p.px.len() {
                        p.px = bytes;
                    } else if up.unsigned_abs() <= h && parts.iter().all(|[x, y, pw, ph]| x + pw <= w && y + ph <= h) && bytes.len() == parts.iter().map(|q| q[2] * q[3] * 4).sum::<usize>() {
                        let (by, end) = (up.unsigned_abs() * w * 4, p.px.len());
                        if up > 0 {
                            p.px.copy_within(by.., 0);
                        } else if up < 0 {
                            p.px.copy_within(..end - by, by);
                        }
                        let mut rest = &bytes[..];
                        for [x, y, pw, ph] in parts {
                            for i in 0..ph {
                                let (line, more) = rest.split_at(pw * 4);
                                let at = ((y + i) * w + x) * 4;
                                p.px[at..at + line.len()].copy_from_slice(line);
                                rest = more;
                            }
                        }
                    }
                    p.fresh = true;
                    if m["shot"] == true {
                        shots.push(name.clone());
                    }
                    self.web.tell(id, json!({ "t": "got" }));
                }
                "info" => {
                    (p.title, p.url, p.loading, p.back, p.on) = (text("title"), text("url"), m["loading"] == true, m["back"] == true, m["on"] == true);
                    if p.loading {
                        p.failed = None;
                    }
                    // Where one ended up is where it opens next time.
                    if !p.loading && p.rev == 0 && p.url != p.told && (on_net(&p.url) || p.url.starts_with("file://")) {
                        p.told = p.url.clone();
                        self.acts.push(Act::Quiet(json!({ "t": "panel_url", "panel": name, "url": p.url })));
                    }
                }
                "failed" => {
                    let (url, why) = (text("url"), text("why"));
                    p.failed = Some(if why == "gone" { tr!("這個網頁當掉了").into() } else { tr!("打不開 {url}\n{why}") });
                }
                "asleep" => (p.asleep, p.napping, p.stays, p.placed) = (true, None, 0, None),
                "stays" => (p.napping, p.stays, p.stayed) = (None, (p.stays + 1).min(2), Some(Instant::now())),
                "cant" => {
                    let name = name.clone();
                    self.cant(&name);
                    ui.request_repaint();
                }
                // WebKit does it, unless what was done in it would be lost.
                "hurt" if !p.used && self.web.kit == Kit::There && kit() => {
                    let name = name.clone();
                    self.cant(&name);
                    ui.request_repaint();
                }
                "hurt" => p.lacks = true,
                "field" => {
                    let n = |k: &str| m[k].as_f64().unwrap_or(0.0) as f32;
                    p.field = m["h"].is_number().then(|| Rect::new(n("x"), n("y"), n("w"), n("h")));
                }
                "over" => p.over = text("what"),
                // Pressed there, past the window.
                "focused" => p.focus = true,
                "menu" if m["what"] == "again" => p.rev = 0,
                "menu" => {
                    let (doc, pick) = (name.rsplit(':').next().unwrap_or_default().to_string(), p.pick.clone());
                    let of = self.doc_of_panel(&doc);
                    if let (Some((project, id)), Some((text, _))) = (of, pick) {
                        self.acts.push(Act::QuoteDoc { project, id, text });
                    }
                }
                "asks" => p.asks = Some((text("kind"), text("text"), text("had"))),
                "options" => {
                    // It says where in the picture's dots.
                    let n = |k: &str| m[k].as_f64().unwrap_or(0.0) as f32 * p.part / p.size.2;
                    let all = m["all"].as_array().into_iter().flatten().map(|o| (o["name"].as_str().unwrap_or_default().into(), o["group"] == true, o["on"] == true, o["now"] == true)).collect();
                    p.options = Some(Options { at: Rect::new(n("x"), n("y"), n("w"), n("h")), all });
                }
                "link" => {
                    self.acts.push(Act::Page(text("url")));
                }
                "said" => {
                    let (what, data) = (&m["what"], m["what"]["data"].as_str().unwrap_or_default());
                    match what["action"].as_str().unwrap_or_default() {
                        act @ ("reply" | "prompt") => {
                            let doc = name.rsplit(':').next().unwrap_or_default().to_string();
                            if let Some((s, d)) = self.doc_of_panel(&doc) {
                                self.acts.push(Act::Send(json!({ "t": "doc_action", "session": s, "doc": d, "action": act, "data": data })));
                            }
                        }
                        "copy" => ui.copy_text(data),
                        "pick" => {
                            let i = &what["image"];
                            let part = |k: &str| i[k].as_str().filter(|s| !s.is_empty());
                            p.pick = Some(match i.is_object() {
                                true => (format!("[image{}{}]", part("alt").map(|a| format!(": {a}")).unwrap_or_default(), part("src").map(|s| format!(" ({s})")).unwrap_or_default()), true),
                                false => (what["text"].as_str().unwrap_or_default().into(), false),
                            });
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        for name in shots {
            self.mark_page(&name, ui.scale_factor());
        }
    }

    /// The button that has a document drawn on. Not where a browser draws it: that gives no picture.
    pub fn mark_button(&mut self, ui: &mut Ui<'_>, name: &str, panel: &str, id: &str, words: bool) {
        // One as it was when it was drawn on is only looked at.
        if crate::sys::WEB || id.contains('@') {
            return;
        }
        let on = self.markup.on.contains_key(&crate::markup::page_key(name, panel));
        let can = on || self.web.pages.get(name).is_some_and(|p| p.id != 0 && !p.loading && p.failed.is_none() && !p.asleep && (p.picture.is_some() || OVER));
        let tip = tr!("在這一頁上畫記號，再寄給 agent");
        let hit = if words {
            ui.button(tr!("標示")).icon(icons::BOARD_PENCIL).small().ghost().disabled(!can || on).tooltip(tip).clicked()
        } else {
            tool_if(ui, icons::BOARD_PENCIL.at(14.0), tip, on, can).clicked()
        };
        if !hit || on {
            return;
        }
        let Some(p) = self.web.pages.get(name) else { return };
        self.web.marks.insert(name.into(), (panel.into(), p.rev));
        // The system's own view has to be asked for its picture.
        if OVER && !light(p.id) {
            self.web.tell(p.id, json!({ "t": "shot" }));
        } else {
            self.mark_page(name, ui.scale_factor());
        }
        ui.request_repaint();
    }

    /// The page stands still from here on, to be drawn on.
    fn mark_page(&mut self, name: &str, scale: f32) {
        let Some((panel, asked)) = self.web.marks.remove(name) else { return };
        let key = crate::markup::page_key(name, &panel);
        let Some((project, doc)) = self.doc_of_panel(name.rsplit(':').next().unwrap_or(name)) else { return };
        let Some(p) = self.web.pages.get(name) else { return };
        let (rev, picture) = (p.rev, Bitmap::from_rgba(p.wide.0, p.wide.1, p.px.as_slice()));
        // Another edition came while its picture was taken: that may be of either.
        let html = self.web.docs.get(&doc).filter(|t| t.rev == rev && rev == asked).and_then(|t| t.html.clone());
        let (Some(picture), Some(html)) = (picture.filter(|b| b.size().0 > 16), html) else {
            return self.acts.push(Act::Say(tr!("這份文件剛好在更新，請再按一次「標示」").into()));
        };
        // One in a window of its own goes to the chat it is of.
        let to = if self.model.chats.contains_key(&panel) {
            panel
        } else {
            let own = self.model.projects.iter().find(|p| p.id == project).and_then(|p| p.docs.iter().find(|d| d.id == doc)?.chat.clone());
            match own.filter(|c| self.entry(c).is_some()) {
                Some(c) => c,
                None => return self.acts.push(Act::Say(tr!("寫這份文件的聊天已經不在了，沒有地方可以寄").into())),
            }
        };
        let mut s = crate::markup::Sheet::new(&key, &to, (&project, &doc), rev, &html, picture, scale);
        s.of = self.rewinding.as_ref().filter(|r| r.0 == to).map(|r| r.1.clone());
        self.markup.on.insert(key, s);
    }

    /// The project and the document of a page: a document's own, or a browser's panel, which has it
    /// from its address.
    fn doc_of_panel(&self, name: &str) -> Option<(String, String)> {
        let own = self.model.projects.iter().find_map(|p| p.chats.iter().find(|c| c.panel == name).and_then(|c| Some((p.id.clone(), c.doc()?.to_string()))));
        own.or_else(|| self.model.projects.iter().find(|p| p.docs.iter().any(|d| d.id == name)).map(|p| (p.id.clone(), name.into())))
    }

    /// One of the programs that draw ended.
    fn ended(&mut self, ui: &mut Ui<'_>, by: bool) {
        if by {
            // What it was drawing is WebKit's from here on, where there is one.
            self.web.light = None;
            for name in self.web.pages.iter().filter(|(_, p)| light(p.id)).map(|(k, _)| k.clone()).collect::<Vec<_>>() {
                if kit() && self.web.kit == Kit::There {
                    self.cant(&name);
                } else if let Some(p) = self.web.pages.get_mut(&name) {
                    p.failed = Some(tr!("這份文件在這裡畫不出來。").into());
                }
            }
            return ui.request_repaint();
        }
        // What starts a program says so where a library of it isn't there: WebKit.
        let missing = self.web.engine.take().is_some_and(|mut e| e.code() == Some(127));
        for (id, _) in std::mem::take(&mut self.web.going) {
            self.acts.push(refuse(&id, "The browser went away before answering; try again."));
        }
        if missing {
            self.web.kit = Kit::Missing;
            self.web.pages.retain(|_, p| light(p.id));
            self.webkit_offer(ui, false);
            return ui.request_repaint();
        }
        // It can be begun anew by the button of each page.
        for p in self.web.pages.values_mut().filter(|p| !light(p.id)) {
            (p.failed, p.steps) = (Some(tr!("畫網頁的程式停了").into()), 0);
        }
    }

    /// Whether to put WebKit there, asked by the first page that needs it, or by a button.
    fn webkit_offer(&mut self, ui: &mut Ui<'_>, again: bool) {
        if !std::mem::replace(&mut self.web.offered, true) || again {
            ui.open_dialog("webkit");
        }
    }

    /// The box that asks, and how it goes.
    pub fn webkit_dialog(&mut self, ui: &mut Ui<'_>) {
        let l = look(ui);
        let mut go = false;
        ui.dialog("webkit").title(tr!("安裝 WebKit？")).children(|ui| {
            match &self.web.kit {
                Kit::Failed(why) => {
                    ui.text(tr!("沒有裝成。")).text_size(13.5);
                    ui.text(why).text_size(12.5).text_color(l.dim).selectable();
                }
                Kit::Coming => drop(ui.text(tr!("正在安裝，要一兩分鐘。裝好會自己打開網頁，可以先關掉這個視窗。")).text_size(13.5)),
                _ => {
                    ui.text(tr!("在 Recursion 裡看網站，還有會動的文件，要用系統的 WebKit，這台電腦還沒有。")).text_size(13.5);
                    ui.text(tr!("按安裝會用系統的套件工具下載，電腦會問你密碼。先不裝也可以，網站會改用你的瀏覽器打開。")).text_size(12.5).text_color(l.dim);
                }
            }
            let by_hand = installer().map(|i| format!("sudo {}", i.0));
            if let (Kit::Failed(_), Ok(line)) = (&self.web.kit, &by_hand) {
                ui.text(tr!("也可以在終端機自己裝：")).text_size(12.5).text_color(l.dim);
                ui.text(line).mono().text_size(12.5).selectable();
            }
            ui.row().w_fill().gap(8).justify_end().items_center().children(|ui| {
                if self.web.kit == Kit::Coming {
                    ui.spinner();
                    ui.spacer();
                }
                if ui.button(if self.web.kit == Kit::Coming { tr!("關閉") } else { tr!("先不用") }).ghost().clicked() {
                    ui.close_dialog("webkit");
                }
                if self.web.kit != Kit::Coming {
                    go = ui.button(if matches!(self.web.kit, Kit::Failed(_)) { tr!("再試一次") } else { tr!("安裝") }).primary().clicked();
                }
            });
        });
        if go {
            self.web.kit = Kit::Coming;
            self.soon(ui.waker(), true, || Some(Act::WebKit(install())));
        }
    }

    /// How putting it there went.
    pub fn webkit_done(&mut self, ui: &mut Ui<'_>, r: Result<(), String>) {
        match r {
            Ok(()) => {
                self.web.kit = Kit::There;
                self.web.cant.clear();
                ui.close_dialog("webkit");
                ui.toast(tr!("WebKit 裝好了"));
                // Documents Blitz draws as far as it can are begun anew.
                for name in self.web.pages.iter().filter(|(_, p)| p.lacks).map(|(k, _)| k.clone()).collect::<Vec<_>>() {
                    self.web.close(&name);
                }
            }
            Err(why) => {
                self.web.kit = Kit::Failed(why);
                ui.open_dialog("webkit");
            }
        }
    }

    /// Which document a page shows.
    fn doc_of(&self, name: &str) -> Option<String> {
        name.strip_prefix("beside:").or_else(|| self.entry(name)?.doc()).map(str::to_string)
    }

    /// Blitz can't do it: WebKit is to.
    fn cant(&mut self, name: &str) {
        if !kit() || self.web.kit != Kit::There {
            if let Some(p) = self.web.pages.get_mut(name) {
                p.failed = Some(tr!("這份文件在這裡畫不出來。").into());
            }
            return;
        }
        if let (Some(id), Some(p)) = (self.doc_of(name), self.web.pages.get(name)) {
            self.web.cant.insert(id, p.rev);
        }
        self.web.close(name);
    }

    /// Who draws a document from here on, whatever is in it: chosen by hand.
    pub fn doc_by(&mut self, ui: &mut Ui<'_>, id: &str, webkit: bool) {
        if webkit && self.web.kit != Kit::There {
            return self.webkit_offer(ui, true);
        }
        self.web.cant.remove(id);
        self.prefs.doc_by.insert(id.into(), webkit);
        let theirs: Vec<String> = self.web.pages.keys().filter(|k| self.doc_of(k).as_deref() == Some(id)).cloned().collect();
        theirs.iter().for_each(|k| self.web.close(k));
    }

    /// One of the two that draw, begun if it isn't; false: it can't be.
    fn begun(&mut self, ui: &Ui<'_>, by: bool) -> Result<(), String> {
        if if by { self.web.light.is_some() } else { self.web.engine.is_some() } {
            return Ok(());
        }
        let e = Engine::begin(by, &self.home, ui.waker()).map_err(|e| e.to_string())?;
        *(if by { &mut self.web.light } else { &mut self.web.engine }) = Some(e);
        // Those there were are gone with the last.
        self.web.pages.retain(|_, p| p.failed.is_some() || light(p.id) != by);
        Ok(())
    }

    /// What agents are to do in their browsers, as their pages have room: seen or not, a page is there.
    pub fn web_steps(&mut self, ui: &mut Ui<'_>) {
        for m in std::mem::take(&mut self.model.steps) {
            self.web.step(&m);
        }
        for _ in 0..self.web.waiting.len() {
            let Some(s) = self.web.waiting.pop_front() else { break };
            let no = match self.web.kit {
                _ if !kit() => Some("This Recursion has no browser of its own here."),
                Kit::There => None,
                _ => Some("Pages need WebKit, which isn't installed on this computer. The human was asked whether to install it: tell them, and try again once they did."),
            };
            if let Some(why) = no {
                self.acts.push(refuse(&s.id, why));
                if self.web.kit != Kit::There {
                    self.webkit_offer(ui, false);
                }
                continue;
            }
            match self.web.room(&s.panel) {
                Some(true) => {}
                None if s.since.elapsed() > PATIENCE => {
                    self.acts.push(refuse(&s.id, "Three pages are in use already, the most there can be. Ask the human to close one."));
                    continue;
                }
                _ => {
                    ui.request_repaint_after(Duration::from_millis(300));
                    self.web.waiting.push_back(s);
                    continue;
                }
            }
            if let Err(e) = self.begun(ui, false) {
                self.acts.push(refuse(&s.id, &e));
                continue;
            }
            let web = &mut self.web;
            // One that failed is begun anew.
            if web.pages.get(&s.panel).is_some_and(|p| p.failed.is_some() && s.op == "open") {
                web.close(&s.panel);
            }
            if !web.pages.contains_key(&s.panel) {
                let url = s.args["url"].as_str().unwrap_or("about:blank");
                web.next += 1;
                let id = web.next * 2;
                web.pages.insert(s.panel.clone(), Page { id, size: UNSEEN, of: url.into(), told: url.into(), url: url.into(), loading: true, ..Default::default() });
                web.tell(id, json!({ "t": "open", "hidden": true, "w": UNSEEN.0, "h": UNSEEN.1, "scale": UNSEEN.2, "url": url }));
            }
            let Some(p) = web.pages.get_mut(&s.panel) else { continue };
            // Its step wakes it.
            (p.asleep, p.steps, p.looked) = (false, p.steps + 1, Some(Instant::now()));
            let id = p.id;
            web.tell(id, json!({ "t": "agent", "req": s.id, "op": s.op, "args": s.args }));
            web.going.push((s.id, s.panel));
        }
    }

    /// Once all is drawn: a page out of sight stands still, and one that was beside a chat is let go.
    pub fn web_rest(&mut self) {
        self.acts.extend(ASKED.with(std::cell::RefCell::take).into_iter().map(Act::Page));
        let mut gone = Vec::new();
        for (key, p) in &mut self.web.pages {
            let seen = std::mem::take(&mut p.seen);
            if !seen && key.starts_with("beside:") {
                gone.push(key.clone());
            } else if seen != p.shown && !p.asleep {
                (p.shown, p.looked) = (seen, Some(Instant::now()));
                if let Some(e) = if light(p.id) { &self.web.light } else { &self.web.engine } {
                    e.tell(json!({ "t": "show", "id": p.id, "on": seen }));
                }
            }
            // Over the window it is only where it was given a place this frame.
            let place = p.place.take();
            if OVER && !light(p.id) && place != p.placed {
                if let Some(e) = &self.web.engine {
                    let mut m = place.clone().unwrap_or_else(|| json!({}));
                    (m["t"], m["id"]) = ("place".into(), p.id.into());
                    e.tell(m);
                }
                p.placed = place;
            }
        }
        gone.iter().for_each(|k| self.web.close(k));
        #[cfg(all(target_os = "macos", not(test)))]
        let busy = crate::mac::at_work();
        #[cfg(not(all(target_os = "macos", not(test))))]
        let busy = false;
        if !busy && self.web.pages.values().all(|p| light(p.id)) && self.web.going.is_empty() {
            self.web.engine = None;
        }
        if !self.web.pages.values().any(|p| light(p.id)) {
            self.web.light = None;
        }
        let shown: HashSet<&str> = self.web.pages.keys().map(|k| k.rsplit(':').next().unwrap_or(k)).collect();
        let open: HashSet<&str> = self.model.projects.iter().flat_map(|p| &p.chats).filter_map(|c| c.doc()).collect();
        let beside: Vec<&str> = std::iter::once((&self.mat, self.materials)).chain(self.panes.values().map(|p| (&p.mat, p.materials))).filter(|(m, t)| t.is_some() || m.there).filter_map(|(m, _)| m.doc()).collect();
        self.web.docs.retain(|id, _| beside.contains(&id.as_str()) || shown.contains(id.as_str()) || open.contains(id.as_str()));
    }

    /// The page, in all of its place.
    fn sheet(&mut self, ui: &mut Ui<'_>, name: &str, panel: &str, of: Of<'_>, l: Look) {
        let key = crate::markup::page_key(name, panel);
        if self.markup.on.contains_key(&key) {
            // Kept as it is under it: where it was scrolled to is where it goes on.
            if let Some(p) = self.web.pages.get_mut(name) {
                p.seen = true;
            }
            return ui.key("marking", |ui| self.marking(ui, &key, l));
        }
        let doc = matches!(of, Of::Doc { .. });
        // Where else it can be seen.
        let outside = |me: &mut Window| match of {
            Of::Doc { id, .. } => me.acts.push(Act::DocOutside { panel: panel.into(), id: id.into() }),
            Of::Web(url) => crate::chat::open_with_system(url),
        };
        if let Of::Web(url) = of {
            // Another address may do better.
            if self.web.pages.get(name).is_some_and(|p| p.failed.is_some() && p.of != url) {
                self.web.close(name);
            }
        }
        // What it is to show.
        let (mut what, mut rev) = (None, 0);
        if let Of::Doc { project, id } = of {
            // `abc@2`: `abc` as it was when it was drawn on.
            let own = id.split('@').next().unwrap_or(id);
            let doc = self.model.projects.iter().find(|p| p.id == project).and_then(|p| p.docs.iter().find(|d| d.id == own));
            rev = if own == id { doc.map_or(1, |d| d.rev.max(1)) } else { 1 };
            let pic = doc.is_some_and(|d| d.kind == "diagram");
            // Another edition may do better.
            if self.web.pages.get(name).is_some_and(|p| p.failed.is_some() && p.rev != rev) {
                self.web.close(name);
            }
            if self.web.docs.get(id).is_none_or(|t| t.rev != rev) && self.away.is_none() {
                self.acts.push(Act::Quiet(json!({ "t": "doc_get", "session": project, "doc": id })));
                // The edition before is shown until this one is here.
                self.web.docs.insert(id.into(), Text { rev, html: None, gone: false });
            }
            let t = self.web.docs.get(id);
            if t.is_some_and(|t| t.gone) {
                ui.column().fill().center().children(|ui| drop(ui.text(tr!("這份文件已經不存在。")).text_size(13).text_color(l.dim)));
                return;
            }
            let there = self.web.pages.get(name).map(|p| p.rev);
            what = t.filter(|_| there != Some(rev)).and_then(|t| t.html.clone());
            if what.is_none() && there.is_none() {
                ui.column().fill().center().children(|ui| drop(ui.spinner()));
                return;
            }
            what = what.map(|h| if pic { format!("<!doctype html><style>body{{margin:16px}}svg{{max-width:100%;height:auto}}</style>{h}") } else { h });
        }
        let failed = self.web.pages.get(name).and_then(|p| p.failed.clone());
        // Nothing here draws it.
        let none = if doc { !there() } else { !kit() || self.web.kit != Kit::There };
        if failed.is_some() || none {
            if let Some(p) = self.web.pages.get_mut(name) {
                p.seen = true;
            }
            let why = failed.clone().unwrap_or_else(|| match of {
                Of::Web(url) if on_net(url) => url.into(),
                Of::Web(_) => tr!("這個視窗沒有內建瀏覽器").into(),
                Of::Doc { .. } => tr!("這份文件在這裡畫不出來。").into(),
            });
            ui.column().fill().center().gap(12).px(20).children(|ui| {
                ui.text(why).text_size(13).text_color(l.dim);
                ui.row().gap(8).children(|ui| {
                    if failed.is_some() && ui.button(tr!("再試一次")).small().primary().clicked() {
                        self.web.close(name);
                    }
                    if none && kit() {
                        match self.web.kit {
                            Kit::Coming => drop(ui.button(tr!("正在安裝 WebKit…")).small().disabled(true)),
                            _ if ui.button(tr!("安裝 WebKit，在這裡看")).small().primary().clicked() => self.webkit_offer(ui, true),
                            _ => {}
                        }
                    }
                    if (doc || matches!(of, Of::Web(u) if on_net(u))) && ui.button(tr!("用外部瀏覽器打開")).small().ghost().clicked() {
                        outside(self);
                    }
                });
            });
            return;
        }
        // Who is to draw it: as it is drawn, or for one that is new, by what is in it.
        let there_by = self.web.pages.get(name).filter(|p| p.id != 0).map(|p| light(p.id));
        let new = self.web.pages.get(name).is_none_or(|p| p.rev != rev && what.is_some());
        let mut lacks = false;
        let by = match (&what, of) {
            _ if !new => there_by == Some(true),
            (Some(h), Of::Doc { id, .. }) if light_program().is_some() => {
                let theirs = self.web.cant.get(id) == Some(&rev) || self.prefs.doc_by.get(id).copied().unwrap_or_else(|| !plain(h));
                let can = kit() && self.web.kit == Kit::There;
                lacks = !can && !plain(h);
                !(theirs && can)
            }
            _ => false,
        };
        if new && there_by.is_some_and(|b| b != by) {
            self.web.close(name);
        }
        // WebKit's take turns.
        if !by && (new || self.web.pages.get(name).is_some_and(|p| p.asleep)) {
            let room = self.web.room(name);
            if room != Some(true) {
                ui.request_repaint_after(Duration::from_millis(200));
                if room.is_none() {
                    ui.column().fill().center().gap(12).px(20).children(|ui| {
                        ui.text(tr!("已經有三個網頁在用。關掉其中一個，這個就會打開。")).text_size(13).text_color(l.dim);
                        if ui.button(tr!("用外部瀏覽器打開")).small().ghost().clicked() {
                            outside(self);
                        }
                    });
                } else if self.web.pages.get(name).is_none_or(|p| p.picture.is_none()) {
                    ui.column().fill().center().children(|ui| drop(ui.spinner()));
                }
                if room.is_none() || self.web.pages.get(name).is_none_or(|p| p.picture.is_none()) {
                    return;
                }
            } else if let Some(p) = self.web.pages.get_mut(name) {
                p.asleep = false;
            }
        }
        if self.web.pages.get(name).is_some_and(|p| p.lacks) {
            ui.row().w_fill().px(12).py(6).gap(6).items_center().bg(l.raised).children(|ui| {
                ui.text(tr!("這份文件有些部分在這裡畫不出來。")).text_size(12.5).text_color(l.dim).truncate();
                ui.spacer();
                if let (true, Of::Doc { id, .. }) = (kit(), of) {
                    if ui.button(if self.web.kit == Kit::There { tr!("改用 WebKit") } else { tr!("安裝 WebKit") }).small().ghost().clicked() {
                        self.acts.push(Act::DocBy { id: id.into(), webkit: true });
                    }
                }
                if ui.button(tr!("用外部瀏覽器打開")).small().ghost().clicked() {
                    outside(self);
                }
            });
            ui.column().w_fill().h(1).bg(l.line).children(|_| {});
        }
        let scale = ui.scale_factor();
        let key = if let Of::Doc { id, .. } = of { id } else { name };
        let as_wide = self.prefs.web_wide.get(key).copied().unwrap_or(0) as f32;
        let zoom = self.prefs.web_zoom.get(name).copied().unwrap_or(1.0);
        if let Some(p) = self.web.pages.get_mut(name).filter(|p| p.fresh) {
            p.fresh = false;
            p.picture = Bitmap::from_rgba(p.wide.0, p.wide.1, p.px.as_slice());
        }
        let picture = self.web.pages.get(name).and_then(|p| p.picture.clone());
        let label = self.web.pages.get(name).map(|p| p.title.clone()).filter(|t| !t.is_empty()).unwrap_or(if doc { tr!("文件") } else { tr!("網頁") }.into());
        let making = std::cell::RefCell::new(String::new());
        let mut area: Option<Response> = None;
        // Blitz says where it is written in, and draws what is being made there itself; of WebKit's it
        // isn't known: where it was clicked.
        let part = self.web.pages.get(name).map_or(1.0, |p| p.part);
        let caret = self.web.pages.get(name).and_then(|p| p.field.map(|f| ((f.x + 2.0) * part, (f.y + f.h / 2.0) * part)).or(p.was)).unwrap_or((20.0, 20.0));
        // The window's own ground until there is something to see.
        let ground = ui.theme().background;
        let paper = if picture.is_some() { cpui::Color::hex(0xffffff) } else { ground };
        // One to be seen as on a phone stands in the middle.
        let slim = as_wide > 0.0 && as_wide < ui.available_width();
        let line = l.line_strong;
        ui.key("page", |ui| ui.row().fill().justify_center().when(slim, |r| r.bg(l.raised)).children(|ui| {
            let sheet = ui.stack();
            let sheet = if slim { sheet.w(as_wide).h(Sizing::FILL) } else { sheet.fill() };
            sheet.bg(paper).overflow_hidden().children(|ui| {
                if let Some(b) = &picture {
                    let (w, h) = b.size();
                    ui.column().fill().overflow_hidden().children(|ui| drop(ui.image(b).size(w as f32 / scale, h as f32 / scale)));
                }
                area = Some(ui.canvas(Sizing::FILL, Sizing::FILL).aria_role(cpui::accesskit::Role::WebView).aria_label(&label).ime().keys(&crate::term::KEYS).track_pointer().paint(|p| {
                    let Some(ime) = p.ime() else { return };
                    let (x, y) = caret;
                    if by {
                        *making.borrow_mut() = ime.preedit().to_string();
                        return p.ime_caret(Rect::new(x, y - 9.0, 1.0, 18.0));
                    }
                    let font = cpui::Font::new(cpui::FontKind::Ui, 14.0);
                    let w = p.measure(font, ime.preedit());
                    if !ime.preedit().is_empty() {
                        p.rounded(Rect::new(x - 4.0, y - 12.0, w + 8.0, 24.0), 5.0, line);
                        p.rounded(Rect::new(x - 3.0, y - 11.0, w + 6.0, 22.0), 4.0, cpui::Color::hex(0xffffff));
                        p.text(font, (x, y - 9.0), ime.preedit(), cpui::Color::hex(0x202020));
                    }
                    p.ime_caret(Rect::new(x + w, y - 9.0, 1.0, 18.0));
                }));
            });
        }));
        let Some(r) = area else { return };
        let at = r.rect();
        // One wider than its place is drawn smaller.
        let part = zoom * if as_wide > at.w && at.w > 0.0 { at.w / as_wide } else { 1.0 };
        let size = ((at.w * scale).round() as i32, (at.h * scale).round() as i32, scale * part);
        // Not laid out yet: looked at all the same.
        if let Some(p) = self.web.pages.get_mut(name) {
            p.seen = true;
        }
        if size.0 < 16 || size.1 < 16 {
            ui.request_repaint();
            return;
        }
        if self.web.pages.get(name).is_some_and(|p| p.asleep) {
            return;
        }
        if let Err(e) = self.begun(ui, by) {
            self.web.pages.entry(name.into()).or_default().failed = Some(tr!("打不開畫網頁的程式：{e}"));
            return;
        }
        let web = &mut self.web;
        if web.pages.get(name).is_none_or(|p| p.rev != rev && what.is_some()) {
            let mut open = json!({ "t": "open", "w": size.0, "h": size.1, "scale": size.2 });
            match (&what, of) {
                (Some(h), _) => open["html"] = h.as_str().into(),
                (None, Of::Web(url)) => open["url"] = url.into(),
                _ => return,
            }
            let p = web.pages.entry(name.into()).or_default();
            if p.id == 0 {
                web.next += 1;
                p.id = web.next * 2 + by as u64;
            }
            (p.rev, p.size, p.shown, p.loading, p.focused) = (rev, size, true, true, false);
            (p.lacks, p.used, p.asleep, p.looked, p.placed) = (lacks, false, false, Some(Instant::now()), None);
            if let Of::Web(url) = of {
                (p.of, p.told, p.url, p.focus) = (url.into(), url.into(), url.into(), true);
            }
            let id = p.id;
            web.tell(id, open);
        }
        let Some(mut p) = web.pages.remove(name) else { return };
        (p.seen, p.part, p.stays) = (true, part, 0);
        // Told to go elsewhere: by its bar, or by an agent.
        if let Of::Web(url) = of {
            if p.of != url {
                (p.of, p.told) = (url.into(), url.into());
                if p.url != url && p.steps == 0 {
                    web.tell(p.id, json!({ "t": "go", "to": url }));
                }
            }
        }
        let over = OVER && !by;
        if over {
            // The system's view goes there, and leaves out what is painted over it.
            let (clip, covers) = ui.covers(&r);
            let dots = |a: Rect| [a.x * scale, a.y * scale, a.w * scale, a.h * scale];
            let holes: Vec<[f32; 5]> = covers.iter().map(|c| {
                let [x, y, w, h] = dots(c.rect);
                [x, y, w, h, c.radius * scale]
            }).collect();
            p.size = size;
            p.place = Some(json!({ "at": dots(at), "clip": dots(clip), "holes": holes, "scale": size.2 }));
        } else if p.size != size {
            // One size at a time: an edge being dragged has many.
            let ready = p.wide == (p.size.0 as u32, p.size.1 as u32) || p.asked.is_none_or(|t| t.elapsed() > HOLD);
            if ready {
                (p.size, p.asked) = (size, Some(Instant::now()));
                web.tell(p.id, json!({ "t": "size", "w": size.0, "h": size.1, "scale": size.2 }));
            } else {
                ui.request_repaint_after(HOLD);
            }
        }
        if std::mem::take(&mut p.focus) && !r.focused() {
            ui.focus(&r);
        }
        if r.focused() != p.focused {
            p.focused = r.focused();
            web.tell(p.id, json!({ "t": "focus", "on": p.focused }));
        }
        if !over {
            p.hand(ui, web, &r, scale);
        }
        let making = making.into_inner();
        if by && making != p.making {
            web.tell(p.id, json!({ "t": "compose", "text": making }));
            p.making = making;
        }
        if r.focused() && p.asks.is_none() {
            if !over {
                p.typing(ui, web);
            }
            self.in_term = true;
        }
        if !over {
            self.page_menu(ui, &r, &mut p, of);
        }
        p.choose(ui, &self.web, (at.x, at.y), l);
        p.asked(ui, &self.web, at, l);
        self.web.pages.insert(name.into(), p);
    }

    /// The other button's: about what was selected in a document, or the page's own.
    fn page_menu(&mut self, ui: &mut Ui<'_>, r: &Response, p: &mut Page, of: Of<'_>) {
        ui.context_menu(r).over_text().children(|ui| {
            match of {
                Of::Doc { project, id } => if let Some((quote, image)) = &p.pick {
                    if ui.menu_item(if *image { tr!("回覆這張圖片") } else { tr!("引用回覆") }).icon(icons::REPLY).clicked() {
                        self.acts.push(Act::QuoteDoc { project: project.into(), id: id.into(), text: quote.clone() });
                    }
                    if !image && ui.menu_item(tr!("複製選取的字")).icon(icons::COPY).clicked() {
                        ui.copy_text(quote);
                    }
                    ui.menu_separator();
                }
                Of::Web(_) => {
                    if ui.menu_item(tr!("上一頁")).icon(icons::BACK).disabled(!p.back).clicked() {
                        self.web.tell(p.id, json!({ "t": "go", "to": "back" }));
                    }
                    if ui.menu_item(tr!("下一頁")).icon(icons::NEXT).disabled(!p.on).clicked() {
                        self.web.tell(p.id, json!({ "t": "go", "to": "on" }));
                    }
                    if ui.menu_item(tr!("複製選取的字")).icon(icons::COPY).clicked() {
                        self.web.tell(p.id, json!({ "t": "copy" }));
                    }
                }
            }
            if ui.menu_item(tr!("重新載入")).icon(icons::RELOAD).clicked() {
                match of {
                    // Its page is around the document, which is no address to load again.
                    Of::Doc { .. } => p.rev = 0,
                    Of::Web(_) => self.web.tell(p.id, json!({ "t": "go", "to": "again" })),
                }
            }
        });
    }

    /// Who draws a document or a page, by a mark at its head; pressed, the other does.
    pub fn mark(&mut self, ui: &mut Ui<'_>, name: &str, id: Option<&str>) {
        let Some((by, asleep)) = self.web.by(name) else {
            tool_if(ui, if id.is_some() { icons::DOC } else { icons::COMPASS }.at(14.0), tr!("還沒打開"), false, false);
            return;
        };
        let icon = if by { icons::ZAP } else { icons::COMPASS };
        let mut tip: String = if by { "Blitz".into() } else { "WebKit".into() };
        if asleep {
            tip += tr!(" · 休眠中，點頁面就會醒來");
        } else if let (Some(id), Some(p)) = (id, self.web.pages.get(name)) {
            tip += match self.prefs.doc_by.get(id) {
                Some(_) => tr!(" · 你選的"),
                None if by && p.lacks => tr!(" · 有些部分畫不出來"),
                None if by => tr!(" · 這份很簡單，比較省記憶體"),
                None if self.web.cant.contains_key(id) => tr!(" · Blitz 畫不出這份"),
                None => tr!(" · 這份有動畫或網路上的東西"),
            };
            tip += if by { tr!("。點一下改用 WebKit") } else { tr!("。點一下改用 Blitz") };
        } else {
            tip += tr!(" · 網站都用它");
        }
        let can = id.is_some() && !asleep && (light_program().is_some() || by) && (kit() || !by);
        let r = if can { tool(ui, icon.at(14.0), &tip, false) } else { tool_if(ui, icon.at(14.0), &tip, false, !asleep) };
        if let (true, true, Some(id)) = (can, r.clicked(), id) {
            self.acts.push(Act::DocBy { id: id.into(), webkit: by });
        }
    }

    /// How wide a page is to be drawn, as on a phone or on a desk; `of`: a document, or a browser's
    /// panel.
    pub fn widths(&mut self, ui: &mut Ui<'_>, of: &str) {
        let now = self.prefs.web_wide.get(of).copied().unwrap_or(0);
        let name = |k: &str| match k {
            "phone" => (icons::PHONE, tr!("手機寬度")),
            "tablet" => (icons::TABLET, tr!("平板寬度")),
            "desktop" => (icons::MONITOR, tr!("桌面寬度")),
            _ => (icons::EXPAND, tr!("跟著面板")),
        };
        let (icon, _) = WIDTHS.iter().find(|w| w.1 == now && now != 0).map_or((icons::MONITOR, ""), |w| name(w.0));
        let r = tool(ui, icon.at(14.0), tr!("用多寬來看"), now != 0);
        ui.popover(&r).w(240).children(|ui| {
            for (k, w) in WIDTHS {
                let (icon, text) = name(k);
                let text = if w == 0 { text.to_string() } else { format!("{text} · {w}") };
                if ui.menu_item(text).icon(icon).checked(w == now).clicked() {
                    if w == 0 {
                        self.prefs.web_wide.remove(of);
                    } else {
                        self.prefs.web_wide.insert(of.into(), w);
                    }
                    ui.close_popover();
                }
            }
        });
    }

    /// A window that isn't a chat's nor a terminal's: a browser's bar and its page; a document; or a
    /// file, which opens in the system's.
    pub fn browser(&mut self, ui: &mut Ui<'_>, panel: &str) {
        let l = look(ui);
        let Some(c) = self.entry(panel).cloned() else { return };
        let project = self.project_of(panel).map(|p| p.id.clone()).unwrap_or_default();
        if let Some(id) = c.doc() {
            return ui.key(panel, |ui| {
                ui.row().w_fill().h(37).px(8).gap(4).items_center().children(|ui| {
                    self.mark(ui, panel, Some(id));
                    ui.text(&c.title).text_size(13).text_color(l.dim).truncate();
                    ui.spacer();
                    self.mark_button(ui, panel, panel, id, true);
                    self.widths(ui, id);
                    if tool(ui, icons::BROWSER.at(14.0), tr!("用外部瀏覽器打開"), false).clicked() {
                        self.acts.push(Act::DocOutside { panel: panel.into(), id: id.into() });
                    }
                });
                ui.column().w_fill().h(1).bg(l.line).children(|_| {});
                self.sheet(ui, panel, panel, Of::Doc { project: &project, id }, l);
            });
        }
        if let Some(path) = crate::model::path(&c.url) {
            ui.column().fill().center().gap(12).px(20).children(|ui| {
                ui.text(path).text_size(13).text_color(l.dim).truncate();
                if ui.button(tr!("用系統的程式打開")).small().clicked() {
                    self.acts.push(Act::File { panel: panel.into(), path: path.into() });
                }
            });
            return;
        }
        if !kit() {
            return self.sheet(ui, panel, panel, Of::Web(&c.url), l);
        }
        let none = c.url.is_empty();
        // Its bar is written in before there is a page.
        let (id, back, on, loading, url) = self.web.pages.get(panel).map_or((0, false, false, false, c.url.clone()), |p| (p.id, p.back, p.on, p.loading && p.failed.is_none(), if p.failed.is_some() { c.url.clone() } else { p.url.clone() }));
        let mut bar = self.web.bars.remove(panel).unwrap_or_else(|| (url.clone(), false, none));
        let mut go = None;
        ui.key(panel, |ui| {
            ui.row().w_fill().h(37).px(8).gap(4).items_center().children(|ui| {
                if !none {
                    self.mark(ui, panel, None);
                }
                for (icon, tip, can, to) in [(icons::BACK, tr!("上一頁"), back, "back"), (icons::FORWARD, tr!("下一頁"), on, "on"), (if loading { icons::CLOSE } else { icons::RELOAD }, if loading { tr!("停止載入") } else { tr!("重新載入") }, !none, if loading { "stop" } else { "again" })] {
                    if tool_if(ui, icon.at(14.0), tip, false, can).clicked() {
                        go = Some(to);
                    }
                }
                let r = ui.key("address", |ui| {
                    let i = ui.text_input(&mut bar.0).placeholder(tr!("輸入網址或搜尋，例如 localhost:5173")).small().w_fill();
                    if std::mem::take(&mut bar.2) { i.autofocus().response() } else { i.response() }
                });
                if r.focused() && !bar.1 {
                    let all = 0..bar.0.len();
                    ui.select_text(&r, all);
                }
                bar.1 = r.focused();
                if !bar.1 && !r.submitted() && !url.is_empty() {
                    bar.0 = url.clone();
                }
                if r.submitted() && !bar.0.trim().is_empty() {
                    let next = address(&bar.0);
                    bar.0 = next.clone();
                    if next == url && id != 0 {
                        go = Some("again");
                    } else {
                        self.acts.push(Act::Send(json!({ "t": "panel_url", "panel": panel, "url": next })));
                    }
                    if let Some(p) = self.web.pages.get_mut(panel) {
                        p.focus = true;
                    }
                }
                if none {
                    return;
                }
                let zoom = self.prefs.web_zoom.get(panel).copied().unwrap_or(1.0);
                let mut to = zoom;
                if tool(ui, icons::MINUS.at(14.0), tr!("縮小網頁"), false).clicked() {
                    to = step(zoom, false);
                }
                if ui.button(format_args!("{:.0}%", zoom * 100.0)).ghost().small().clicked() {
                    to = 1.0;
                }
                if tool(ui, icons::ADD.at(14.0), tr!("放大網頁"), false).clicked() {
                    to = step(zoom, true);
                }
                if to == 1.0 {
                    self.prefs.web_zoom.remove(panel);
                } else if to != zoom {
                    self.prefs.web_zoom.insert(panel.into(), to);
                }
                self.widths(ui, panel);
                if tool_if(ui, icons::BROWSER.at(14.0), tr!("用外部瀏覽器打開"), false, on_net(&url)).clicked() {
                    crate::chat::open_with_system(&url);
                }
            });
            ui.column().w_fill().h(1).bg(l.line).children(|_| {});
            if let Some(to) = go {
                if self.web.pages.get(panel).is_some_and(|p| p.failed.is_some()) {
                    self.web.close(panel);
                } else {
                    self.web.tell(id, json!({ "t": "go", "to": to }));
                }
            }
            if none {
                ui.column().fill().center().children(|ui| drop(ui.text(tr!("輸入網址開始瀏覽。")).text_size(13).text_color(l.dim)));
            } else {
                self.sheet(ui, panel, panel, Of::Web(&c.url), l);
            }
        });
        self.web.bars.insert(panel.into(), bar);
    }

    /// An address, in a browser of its project's: the one at it already, or a new one.
    pub fn go_page(&mut self, ui: &mut Ui<'_>, url: &str) {
        if !on_net(url) {
            return;
        }
        // A sub-window of the chat it is opened from.
        let from = self.open.as_ref().map(|o| if self.is_chat(self.base(o)) { self.base(o) } else { self.head(o) }.to_string());
        let Some((session, from)) = from.and_then(|f| Some((self.project_of(&f)?.id.clone(), f))).filter(|_| kit() && self.away.is_none() && !(self.web.offered && self.web.kit != Kit::There)) else {
            return crate::chat::open_with_system(url);
        };
        let there = self.model.projects.iter().filter(|p| p.id == session).flat_map(|p| &p.chats).find(|c| c.url == url || self.web.pages.get(&c.panel).is_some_and(|p| p.rev == 0 && p.url == url)).map(|c| c.panel.clone());
        if let Some(p) = there {
            return self.open(&p);
        }
        self.web.bound = Some(url.into());
        let under = self.is_chat(&from).then_some(from);
        self.acts.push(Act::Create(session, "browser", under));
        ui.request_repaint();
    }

    /// A document in its card of the materials.
    pub fn doc_here(&mut self, ui: &mut Ui<'_>, panel: &str, id: &str, l: Look) {
        let Some(project) = self.project_of(panel).map(|p| p.id.clone()) else { return };
        let name = format!("beside:{id}");
        ui.key(&name, |ui| self.sheet(ui, &name, panel, Of::Doc { project: &project, id }, l));
    }
}

fn refuse(id: &Value, why: &str) -> Act {
    Act::Quiet(json!({ "t": "browse_result", "id": id, "ok": false, "error": why }))
}

/// How this system puts WebKit there: the line, as one would write it, and its words; or why it
/// can't be done from here.
fn installer() -> Result<(&'static str, &'static [&'static str]), String> {
    let has = |p: &str| std::env::var_os("PATH").is_some_and(|all| std::env::split_paths(&all).any(|d| d.join(p).is_file()));
    // One whose system is put together elsewhere takes nothing new while it runs.
    if Path::new("/run/ostree-booted").exists() {
        return Err(tr!("這個系統不能直接加裝套件，請用它自己的方式裝 WebKitGTK 4.1，再重開電腦。").into());
    }
    Ok(match () {
        // Its list of packages may be old, or not there.
        _ if has("apt-get") => ("apt-get install libwebkit2gtk-4.1-0", &["sh", "-c", "apt-get update; exec apt-get install -y libwebkit2gtk-4.1-0"]),
        _ if has("dnf") => ("dnf install webkit2gtk4.1", &["dnf", "install", "-y", "webkit2gtk4.1"]),
        _ if has("zypper") => ("zypper install libwebkit2gtk-4_1-0", &["zypper", "--non-interactive", "install", "libwebkit2gtk-4_1-0"]),
        _ if has("pacman") => ("pacman -S webkit2gtk-4.1", &["pacman", "-S", "--noconfirm", "--needed", "webkit2gtk-4.1"]),
        _ => return Err(tr!("不知道這個系統怎麼裝，請自己裝 WebKitGTK 4.1。").into()),
    })
}

fn install() -> Result<(), String> {
    let (_, words) = installer()?;
    let out = std::process::Command::new("pkexec").args(words).stdin(std::process::Stdio::null()).output().map_err(|e| tr!("沒辦法跟系統要權限（pkexec）：{e}"))?;
    match out.status.code() {
        Some(0) => Ok(()),
        // pkexec's own: turned away, or no one there to ask.
        Some(126) => Err(tr!("沒有輸入密碼，所以沒裝。").into()),
        _ => {
            let said = String::from_utf8_lossy(&out.stderr);
            let last: Vec<&str> = said.lines().rev().filter(|l| !l.trim().is_empty()).take(3).collect();
            Err(last.into_iter().rev().collect::<Vec<_>>().join("\n"))
        }
    }
}

/// A document goes on as a chat does: a wheel's notch eases over a moment, a trackpad's swipe goes on
/// after the fingers lift. (WebKit's pages do so themselves.)
#[derive(Default)]
struct Glide {
    /// What of a wheel's notches is still to go.
    left: (f32, f32),
    /// Points a second, of the fingers and after them.
    speed: (f32, f32),
    flung: bool,
    last: Option<Instant>,
}

impl Glide {
    /// What to scroll by in this frame, of what came in it and what goes on.
    fn step(&mut self, dx: f32, dy: f32, notches: bool, stop: bool, lifted: bool, now: Instant) -> (f32, f32) {
        let dt = self.last.replace(now).map_or(1.0 / 120.0, |t| now.duration_since(t).as_secs_f32());
        // Nothing went on, so the time since says nothing.
        let dt = if dt > 0.1 { 1.0 / 120.0 } else { dt.max(0.001) };
        if stop {
            (self.left, self.speed, self.flung) = Default::default();
        }
        let came = dx != 0.0 || dy != 0.0;
        if notches && came {
            (self.speed, self.flung) = Default::default();
            self.left = (self.left.0 + dx, self.left.1 + dy);
        }
        if self.left != (0.0, 0.0) {
            let part = 1.0 - (-dt / 0.045).exp();
            let one = |left: &mut f32| {
                let by = if left.abs() < 1.0 { *left } else { *left * part };
                *left -= by;
                by
            };
            return (one(&mut self.left.0), one(&mut self.left.1));
        }
        if came {
            // Of the last few frames, the newest most.
            let part = 1.0 - (-dt / 0.03).exp();
            self.speed = (self.speed.0 + (dx / dt - self.speed.0) * part, self.speed.1 + (dy / dt - self.speed.1) * part);
            self.flung = lifted;
            return (dx, dy);
        }
        if lifted {
            self.flung = true;
        }
        // Fingers that rest lose their speed soon, a page let go of slowly.
        let keep = if self.flung { 0.996f32.powf(dt * 1000.0) } else { (-dt / 0.03).exp() };
        self.speed = (self.speed.0 * keep, self.speed.1 * keep);
        if self.speed.0.hypot(self.speed.1) < 50.0 {
            (self.speed, self.flung) = Default::default();
        }
        if self.flung { (self.speed.0 * dt, self.speed.1 * dt) } else { (0.0, 0.0) }
    }

    fn goes(&self) -> bool {
        self.left != (0.0, 0.0) || self.speed != (0.0, 0.0)
    }
}

impl Page {
    fn hand(&mut self, ui: &mut Ui<'_>, web: &Web, r: &Response, scale: f32) {
        let i = ui.input();
        let (pressed, second, shift, ctrl, scroll, side) = (i.pressed, i.secondary, i.shift, i.command, i.scroll, i.scroll_x);
        let (began, ended, notches) = (i.scroll_began, i.scroll_ended, i.scroll_notches);
        let Some(q) = i.pointer.map(|q| (q.0 - r.rect().x, q.1 - r.rect().y)) else {
            // Gone out of the window: it doesn't go on when the pointer is back.
            self.glide = Glide::default();
            return;
        };
        let mods = shift as u32 | (ctrl as u32) << 2;
        let say = |k: &str, b: u32, more: Value| {
            let mut m = json!({ "t": "mouse", "k": k, "b": b, "x": q.0 * scale, "y": q.1 * scale, "mods": mods });
            if let (Some(m), Value::Object(o)) = (m.as_object_mut(), more) {
                m.extend(o);
            }
            web.tell(self.id, m);
        };
        let over = r.hovered();
        if over {
            ui.set_cursor(match self.over.as_str() {
                "link" => cpui::CursorIcon::Pointer,
                "text" => cpui::CursorIcon::Text,
                _ => cpui::CursorIcon::Default,
            });
        }
        if (over || self.held) && self.was != Some(q) {
            say("move", 0, Value::Null);
            self.was = Some(q);
        } else if self.inside && !over && !self.held {
            say("leave", 0, Value::Null);
        }
        self.inside = over;
        // A list of choices, or a question, takes the press itself.
        if self.options.is_none() && self.asks.is_none() {
            if pressed && r.pressed() && !self.held {
                (self.held, self.used) = (true, true);
                self.pick = None;
                say("down", 1, Value::Null);
            }
            if second && over {
                self.pick = None;
                say("down", 3, Value::Null);
                say("up", 3, Value::Null);
            }
        }
        if self.held && !r.pressed() {
            self.held = false;
            say("up", 1, Value::Null);
        }
        let (mut dx, mut dy) = if over { (side, scroll) } else { (0.0, 0.0) };
        if light(self.id) {
            let now = Instant::now();
            (dx, dy) = self.glide.step(dx, dy, notches, began || pressed, ended && over, now);
            if self.glide.goes() {
                ui.request_repaint();
            }
        }
        if dx != 0.0 || dy != 0.0 {
            // A step of the wheel's is 40 of the page's.
            say("scroll", 0, json!({ "dx": dx / 40.0, "dy": dy / 40.0 }));
        }
    }

    fn typing(&mut self, ui: &mut Ui<'_>, web: &Web) {
        let typed = ui.input().typed.clone();
        // The test's hands put in text alone.
        #[cfg(test)]
        let typed = if typed.is_empty() { vec![Typed::Text(ui.input().text.clone())] } else { typed };
        for t in typed {
            match t {
                // A letter is a key to the page, so that it can listen for it; words of an input
                // method are put in as they are.
                Typed::Text(t) if t.len() == 1 && !t.starts_with(char::is_control) => {
                    let name = if t == " " { "space" } else { &t };
                    web.tell(self.id, json!({ "t": "key", "key": name, "mods": t.starts_with(|c: char| c.is_ascii_uppercase()) as u32 }));
                }
                Typed::Text(t) => {
                    if !t.is_empty() {
                        web.tell(self.id, json!({ "t": "text", "text": t }));
                    }
                }
                Typed::Key(s) => {
                    let edits = if cfg!(target_os = "macos") { s.mods.cmd } else { s.mods.ctrl };
                    if edits && s.key == KeyCode::Char('v') {
                        // The clipboard is the window's to read.
                        if let Some(text) = ui.clipboard_text() {
                            web.tell(self.id, json!({ "t": "text", "text": text, "paste": true }));
                        }
                        continue;
                    }
                    if crate::term::own(s) {
                        continue;
                    }
                    let Some((mut name, mods)) = key(s) else { continue };
                    if edits && s.key == KeyCode::Char('x') {
                        // Copied as the document's bridge does it, and then taken out.
                        name = "c".into();
                    }
                    web.tell(self.id, json!({ "t": "key", "key": name, "mods": mods }));
                    if edits && matches!(s.key, KeyCode::Char('c' | 'x')) {
                        // A document's bridge copies by itself.
                        if self.rev == 0 {
                            web.tell(self.id, json!({ "t": "copy" }));
                        }
                        if s.key == KeyCode::Char('x') {
                            web.tell(self.id, json!({ "t": "edit", "what": "Cut" }));
                        }
                    }
                }
            }
        }
    }

    /// What its script asks, over it.
    fn asked(&mut self, ui: &mut Ui<'_>, web: &Web, at: Rect, l: Look) {
        let Some((kind, text, answer)) = &mut self.asks else { return };
        let w = (at.w - 32.0).clamp(160.0, 340.0);
        let mut done = None;
        ui.overlay(Place::At(at.x + (at.w - w) / 2.0, at.y + (at.h / 3.0 - 60.0).max(12.0))).w(w).p(16).gap(12).bg(l.menu).border(1, l.line_strong).rounded(12).shadow(18, 6, cpui::Color::hex(0).alpha(0.35)).children(|ui| {
            let words = if kind == "leave" { tr!("離開這個網頁？寫到一半的東西可能不會留下來。") } else { text.as_str() };
            ui.scroll().w_fill().max_h(220).children(|ui| drop(ui.text(words).text_size(13.5).selectable()));
            let enter = kind == "prompt" && ui.text_input(answer).small().w_fill().autofocus().submitted();
            ui.row().w_fill().gap(8).justify_end().children(|ui| {
                if kind != "alert" && ui.button(tr!("取消")).ghost().small().clicked() {
                    done = Some(false);
                }
                if ui.button(tr!("好")).primary().small().clicked() || enter {
                    done = Some(true);
                }
            });
        });
        if let Some(yes) = done {
            web.tell(self.id, json!({ "t": "answer", "yes": yes, "text": answer }));
            (self.asks, self.focus) = (None, true);
            ui.request_repaint();
        }
    }

    /// The choices of a `<select>`, under it.
    fn choose(&mut self, ui: &mut Ui<'_>, web: &Web, from: (f32, f32), l: Look) {
        let Some(o) = &self.options else { return };
        let at = Rect::new(from.0 + o.at.x, from.1 + o.at.y, o.at.w, o.at.h);
        let th = ui.theme();
        let mut done = None;
        let (_, list) = ui.overlay(Place::Below(at)).w(o.at.w.max(140.0)).p(5).bg(l.menu).border(1, l.line_strong).rounded(10).shadow(18, 6, cpui::Color::hex(0).alpha(0.35)).children_with_response(|ui| {
            ui.scroll().w_fill().max_h(300).children(|ui| {
                for (i, (name, group, can, now)) in o.all.iter().enumerate() {
                    ui.key(i, |ui| {
                        let row = ui.row().w_fill().px(9).h(28).items_center().rounded(7).when(*now, |r| r.bg(l.sel));
                        let row = if *can && !group { row.hover(|s| s.bg(l.sel)) } else { row };
                        let (_, r) = row.children_with_response(|ui| drop(ui.text(name).text_size(13).text_color(if *can && !group { th.foreground } else { l.dim })));
                        if r.clicked() && *can && !group {
                            done = Some(Some(i));
                        }
                    });
                }
            });
        });
        let i = ui.input();
        let off = i.pressed && i.pointer.is_some_and(|(x, y)| {
            let a = list.rect();
            !((a.x..a.x + a.w).contains(&x) && (a.y..a.bottom()).contains(&y))
        });
        if off || i.keys.contains(&Key::Escape) || !self.focused && !i.down {
            done = done.or(Some(None));
        }
        if let Some(which) = done {
            self.options = None;
            web.tell(self.id, json!({ "t": "choose", "at": which }));
            ui.request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_notch_eases_and_a_swipe_goes_on() {
        let (mut g, mut at) = (Glide::default(), Instant::now());
        let mut step = |g: &mut Glide, dy: f32, notches: bool, stop: bool, lifted: bool| {
            at += Duration::from_micros(8333);
            g.step(0.0, dy, notches, stop, lifted, at).1
        };
        let first = step(&mut g, 60.0, true, false, false);
        let all = first + (0..60).map(|_| step(&mut g, 0.0, false, false, false)).sum::<f32>();
        assert!(first < 20.0 && (all - 60.0).abs() < 0.01 && !g.goes(), "{first} {all}");
        // Fingers: as they go, and on once they lift, until pressed.
        assert_eq!((0..20).map(|_| step(&mut g, 10.0, false, false, false)).sum::<f32>(), 200.0);
        let on: Vec<f32> = (0..20).map(|i| step(&mut g, 0.0, false, false, i == 0)).collect();
        assert!(on[0] > 8.0 && on.windows(2).all(|w| w[1] < w[0]) && g.goes(), "{on:?}");
        assert_eq!(step(&mut g, 0.0, false, true, false), 0.0);
        assert!(!g.goes());
        // Resting before they lift, it stays.
        (0..20).for_each(|_| drop(step(&mut g, 10.0, false, false, false)));
        (0..30).for_each(|_| assert_eq!(step(&mut g, 0.0, false, false, false), 0.0));
        assert_eq!(step(&mut g, 0.0, false, false, true), 0.0);
    }

    #[test]
    fn what_is_typed_is_an_address_or_searched_for() {
        for (typed, to) in [
            ("localhost:5173", "http://localhost:5173"),
            ("127.0.0.1/a", "http://127.0.0.1/a"),
            ("example.com", "https://example.com"),
            ("example.com:8080/a?b", "https://example.com:8080/a?b"),
            ("HTTP://a.b", "HTTP://a.b"),
            ("/tmp/a.html", "file:///tmp/a.html"),
            ("rust 語言", "https://duckduckgo.com/?q=rust%20%E8%AA%9E%E8%A8%80"),
            ("rust", "https://duckduckgo.com/?q=rust"),
            ("javascript:alert(1)", "https://duckduckgo.com/?q=javascript%3Aalert%281%29"),
        ] {
            assert_eq!(address(typed), to);
        }
    }

    use cpui_test::{Harness, Role, Setup};

    const DOC: &str = r#"<!doctype html><title>T</title><style>body{margin:0;font:16px sans-serif}*{box-sizing:border-box}button,input,select,a,p{position:absolute;left:20px;height:30px;width:200px;margin:0}</style>
<button style="top:20px" onclick="recursion.reply({db:i.value+s.value+n})">送出</button><input id="i" style="top:60px"><select id="s" style="top:100px" onchange="n+=event.target.value+s.selectedIndex"><option>一<option>二<option value=3>三</select>
<p style="top:140px">second word</p><button style="top:180px" onclick="document.body.style.background='rgb(0,200,0)'">green</button><button style="top:220px" onclick="alert('存好了')">tell</button><script>let n=''</script>"#;

    fn state(url: &str, rev: u64) -> Value {
        json!({ "t": "state", "state": {
            "panels": { "p": { "kind": "workspace", "title": "dev" }, "b": { "kind": "browser", "url": url, "from": "p" }, "s": { "kind": "browser", "url": "settings:p" } },
            "sessions": [{ "id": "s", "name": "Recursion", "docs": [{ "id": "d1", "title": "選資料庫", "kind": "html", "author": "claude", "rev": rev, "chat": "p" }],
                "windows": [{ "id": "w", "root": { "panel": "p" } }, { "id": "x", "root": { "panel": "b" } }, { "id": "y", "root": { "panel": "s" } }] }] } })
    }

    /// A window with a document in its chat; none where Blitz's program isn't there to be begun.
    fn window() -> Option<Harness<Window>> {
        if !there() {
            eprintln!("no recursion-doc: `cargo build` in it first");
            return None;
        }
        let mut w = Window::new(PathBuf::new(), true);
        w.model.apply(state("", 1));
        w.model.apply(json!({ "t": "ws_state", "panel": "p", "ws": { "members": [{ "id": "a", "alias": "claude", "status": "idle" }], "messages": [{ "id": "m", "seq": 7, "from": "a", "kind": "doc", "doc": "d1", "title": "選資料庫" }], "artifacts": [{ "id": "o", "kind": "doc", "target": "d1", "title": "選資料庫", "by": "a" }] } }));
        w.away = None;
        w.open = Some("p".into());
        w.tabs = vec!["p".into()];
        let mut fonts = cpui_test::fonts();
        fonts.ui.insert(0, cpui::FontSpec::Name("PingFang TC".into()));
        let theme = crate::look::theme(crate::look::palette("default-dark").unwrap());
        crate::look::LOW.store(true, std::sync::atomic::Ordering::Relaxed);
        Some(Harness::with(Setup::new().size(1100, 700).scale(2.0).fonts(fonts).theme(theme), w))
    }

    /// A picture to look at, compared with none: a port, a caret and a page still being drawn differ
    /// each time.
    fn look_at(h: &Harness<Window>, name: &str) {
        if std::env::var_os("CPUI_UPDATE_SNAPSHOTS").is_some() {
            h.assert_snapshot(name);
        }
    }

    fn until(h: &mut Harness<Window>, what: &str, f: &dyn Fn(&Window) -> bool) {
        for _ in 0..1500 {
            h.frame();
            if f(&h.app) {
                return;
            }
            crate::sys::thread::sleep(Duration::from_millis(5));
        }
        panic!("{what}: {:?}", h.app.web.pages.iter().map(|(k, p)| (k, p.id, &p.url, &p.failed, p.lacks, p.asleep, p.wide, p.size)).collect::<Vec<_>>());
    }

    /// The color of the page's picture at a place of it.
    fn dot(w: &Window, page: &str, x: usize, y: usize) -> [u8; 3] {
        let p = &w.web.pages[page];
        let at = (y * 2 * p.wide.0 as usize + x * 2) * 4;
        p.px.get(at..at + 3).map_or([0; 3], |c| [c[0], c[1], c[2]])
    }

    fn sent(h: &Harness<Window>, t: &str) -> Vec<Value> {
        h.app.sent.borrow().iter().filter(|m| m["t"] == t).cloned().collect()
    }

    #[test]
    fn a_document_is_read_and_answered_beside_its_chat() {
        let Some(mut h) = window() else { return };
        // The card in the chat opens it.
        h.app.acts.push(Act::Doc { panel: "p".into(), id: "d1".into() });
        until(&mut h, "asked for", &|w| w.sent.borrow().iter().any(|m| *m == json!({ "t": "doc_get", "session": "s", "doc": "d1" })));
        h.app.model.apply(json!({ "t": "doc", "session": "s", "doc": "d1", "html": DOC }));
        const HERE: &str = "beside:d1";
        until(&mut h, "drawn", &|w| w.web.pages.get(HERE).is_some_and(|p| p.picture.is_some()));
        assert_eq!(sent(&h, "doc_get").len(), 1);
        crate::sys::thread::sleep(Duration::from_millis(200));
        // The panel has slid in.
        h.advance(Duration::from_millis(400));
        let at = h.only(Role::WebView).rect();
        let on = |x: f32, y: f32| (at.x + x, at.y + y);
        h.click_at(on(60.0, 75.0));
        until(&mut h, "the keyboard", &|w| w.web.pages[HERE].focused);
        crate::sys::thread::sleep(Duration::from_millis(200));
        h.type_text("a");
        h.type_text("注音");
        h.click_at(on(60.0, 115.0));
        until(&mut h, "choices", &|w| w.web.pages[HERE].options.is_some());
        h.frame();
        look_at(&h, "web-select");
        h.click_at({
            let r = h.app.web.pages[HERE].options.as_ref().unwrap().at;
            on(r.x + 30.0, r.y + r.h + 4.0 + 5.0 + 28.0 + 14.0)
        });
        assert!(h.app.web.pages[HERE].options.is_none());
        crate::sys::thread::sleep(Duration::from_millis(100));
        h.click_at(on(60.0, 35.0));
        until(&mut h, "an answer", &|w| w.sent.borrow().iter().any(|m| m["t"] == "doc_action"));
        assert_eq!(sent(&h, "doc_action")[0], json!({ "t": "doc_action", "session": "s", "doc": "d1", "action": "reply", "data": "{\n  \"db\": \"a注音二二1\"\n}" }));
        // Its script tells.
        h.click_at(on(60.0, 235.0));
        until(&mut h, "told", &|w| w.web.pages[HERE].asks.as_ref().is_some_and(|a| a.1 == "存好了"));
        h.frame();
        look_at(&h, "web-asks");
        h.click(Role::Button, "好");
        assert!(h.app.web.pages[HERE].asks.is_none() && !h.app.web.pages[HERE].lacks);
        // Words of it are quoted in the chat.
        h.click_at(on(30.0, 150.0));
        h.click_at(on(30.0, 150.0));
        h.secondary_click_at(on(30.0, 150.0));
        until(&mut h, "words picked", &|w| w.web.pages[HERE].pick.is_some());
        crate::sys::thread::sleep(Duration::from_millis(150));
        h.advance(Duration::from_millis(300));
        h.advance(Duration::from_millis(300));
        look_at(&h, "web-doc");
        h.click(Role::MenuItem, "引用回覆");
        assert_eq!(h.app.drafts["p"].text, "> ↩#7 文件「選資料庫」\n> second\n");
        // Written anew, it is asked for again and drawn over the last.
        h.app.model.apply(state("", 2));
        until(&mut h, "asked again", &|w| w.sent.borrow().iter().filter(|m| m["t"] == "doc_get").count() == 2);
        h.app.model.apply(json!({ "t": "doc", "session": "s", "doc": "d1", "html": "<body style='background:rgb(0,0,200)'>" }));
        until(&mut h, "its new edition", &|w| dot(w, HERE, 100, 300) == [0, 0, 200]);
        // With the panel closed nothing of it is left running.
        h.click(Role::Button, "關閉素材");
        h.advance(Duration::from_millis(400));
        assert!(!h.app.web.runs() && h.app.web.docs.is_empty());
    }

    /// One that is Blitz's: what it is answered with, by the hand, the keyboard and an input method.
    const PLAIN: &str = r#"<!doctype html><title>T</title><style>body{margin:0;font:16px sans-serif;height:3000px}*{box-sizing:border-box}.at{position:absolute;left:20px;height:30px;width:200px;margin:0}input:checked+b{background:#0c0}</style>
<form onsubmit="event.preventDefault();recursion.reply({name:i.value,note:t.value,on:c.checked,pick:document.querySelector('input[name=r]:checked')?.value})">
<input class=at id=i style="top:20px"><textarea class=at id=t style="top:60px;height:60px"></textarea>
<label class=at style="top:130px"><input type=checkbox id=c><b> 勾選</b></label><label class=at style="top:170px"><input type=radio name=r value=a> 甲</label><label class=at style="top:210px"><input type=radio name=r value=b> 乙</label>
<button class=at style="top:250px">送出</button></form>
<p class=at style="top:290px">second word</p><button class=at style="top:330px" onclick="document.body.style.background='rgb(0,200,0)'">green</button>
<button class=at style="top:370px" onclick="nope.x()">broken</button><a class=at href="https://example.com/a" style="top:410px">link</a>
<script>setTimeout(()=>{document.title='later'},50)</script>"#;

    #[test]
    fn a_page_stands_still_while_it_is_drawn_on() {
        const HERE: &str = "beside:d1";
        let Some(mut h) = window() else { return };
        *crate::board::FONTS.lock().unwrap() = cpui_test::fonts();
        h.settle();
        h.app.materials = Some(crate::materials::Tab::Docs);
        h.app.mat.show(crate::materials::Thing::Doc("d1".into()));
        until(&mut h, "asked for", &|w| w.sent.borrow().iter().any(|m| m["t"] == "doc_get"));
        h.app.model.apply(json!({ "t": "doc", "session": "s", "doc": "d1", "html": "<body style='background:rgb(0,200,0)'>" }));
        until(&mut h, "drawn", &|w| w.web.pages.get(HERE).is_some_and(|p| p.picture.is_some() && !p.loading) && dot(w, HERE, 100, 300) == [0, 200, 0]);
        h.advance(Duration::from_millis(400));
        h.click(Role::Button, "在這一頁上畫記號，再寄給 agent");
        h.settle();
        let r = h.find(Role::Image, "標示層").expect("it stands still").rect();
        // Written anew meanwhile, it stays what is being drawn on.
        h.app.model.apply(state("", 2));
        h.settle();
        h.press_at((r.x + 40.0, r.y + 100.0));
        h.move_to((r.x + 80.0, r.y + 100.0));
        h.move_to((r.x + 140.0, r.y + 100.0));
        h.release_at((r.x + 140.0, r.y + 100.0));
        h.settle();
        look_at(&h, "web-markup");
        let begun = Instant::now();
        h.click(Role::Button, "完成");
        eprintln!("put together in {:?}", begun.elapsed());
        let m = sent(&h, "doc_mark").pop().expect("sent");
        assert_eq!((&m["rev"], &m["html"]), (&json!(1), &json!("<body style='background:rgb(0,200,0)'>")));
        use base64::Engine;
        let png = base64::engine::general_purpose::STANDARD.decode(m["data"].as_str().unwrap()).unwrap();
        let p = image::load_from_memory(&png).unwrap().to_rgb8();
        // Shown a little smaller, for the bar to be under it; sent as large as it was.
        let k = p.width() as f32 / r.w;
        assert!(k > 2.0);
        assert_eq!((p.get_pixel((90.0 * k) as u32, (100.0 * k) as u32).0, p.get_pixel(180, 300).0), ([0xe0, 0x31, 0x31], [0, 200, 0]));
        // Then the page goes on, as it is now.
        until(&mut h, "asked for anew", &|w| w.sent.borrow().iter().filter(|m| m["t"] == "doc_get").count() == 2);
    }

    #[test]
    fn in_a_window_of_its_own_it_is_drawn_on_for_the_chat_it_is_of() {
        let Some(mut h) = window() else { return };
        h.app.model.apply(state("doc:d1", 1));
        h.app.acts.push(Act::DocWindow { panel: "p".into(), id: "d1".into() });
        until(&mut h, "asked for", &|w| w.sent.borrow().iter().any(|m| m["t"] == "doc_get"));
        h.app.model.apply(json!({ "t": "doc", "session": "s", "doc": "d1", "html": "<body style='background:rgb(0,200,0)'>" }));
        until(&mut h, "drawn", &|w| w.web.pages.get("b").is_some_and(|p| p.picture.is_some() && !p.loading));
        h.advance(Duration::from_millis(400));
        h.click(Role::Button, "標示");
        h.settle();
        look_at(&h, "web-markup-window");
        // The bar is there, all of it, however high the page is.
        for name in ["畫筆", "箭頭", "文字", "橡皮擦", "復原", "取消", "完成"] {
            let b = h.find(Role::Button, name).unwrap_or_else(|| panic!("no {name}")).rect();
            assert!(b.y > 500.0 && b.y + b.h <= 700.0, "{name} {b:?}");
        }
        let r = h.find(Role::Image, "標示層").unwrap().rect();
        assert!(r.y + r.h <= 665.0, "{r:?}");
        h.press_at((r.x + 40.0, r.y + 100.0));
        h.move_to((r.x + 140.0, r.y + 100.0));
        h.release_at((r.x + 140.0, r.y + 100.0));
        h.settle();
        h.click(Role::Button, "完成");
        h.settle();
        assert_eq!(sent(&h, "doc_mark")[0]["panel"], json!("p"));
        assert_eq!(h.app.open.as_deref(), Some("p"));
    }

    #[test]
    fn words_in_a_document_are_picked_copied_and_cut_by_keys() {
        let Some(mut h) = window() else { return };
        const HERE: &str = "beside:d1";
        h.app.acts.push(Act::Doc { panel: "p".into(), id: "d1".into() });
        until(&mut h, "asked for", &|w| w.sent.borrow().iter().any(|m| m["t"] == "doc_get"));
        h.app.model.apply(json!({ "t": "doc", "session": "s", "doc": "d1", "html": PLAIN }));
        until(&mut h, "drawn", &|w| w.web.pages.get(HERE).is_some_and(|p| p.picture.is_some() && p.title == "later"));
        h.advance(Duration::from_millis(400));
        let at = h.only(Role::WebView).rect();
        h.click_at((at.x + 60.0, at.y + 35.0));
        until(&mut h, "the field", &|w| w.web.pages[HERE].field.is_some());
        h.type_text("a");
        h.type_text("b");
        // Until it is copied: what is on the clipboard then.
        fn press(h: &mut Harness<Window>, key: &str) -> Option<String> {
            let mut got = h.shortcut(crate::view::shortcut(key)).clipboard;
            for _ in 0..60 {
                got = got.or(h.frame().clipboard);
                crate::sys::thread::sleep(Duration::from_millis(5));
            }
            got
        }
        assert_eq!(press(&mut h, "mod-c"), None, "nothing is picked");
        press(&mut h, "mod-a");
        assert_eq!(press(&mut h, "mod-c").as_deref(), Some("ab"));
        assert_eq!(press(&mut h, "mod-x").as_deref(), Some("ab"));
        h.type_text("c");
        h.click_at((at.x + 60.0, at.y + 265.0));
        until(&mut h, "an answer", &|w| w.sent.borrow().iter().any(|m| m["t"] == "doc_action"));
        assert_eq!(serde_json::from_str::<Value>(sent(&h, "doc_action")[0]["data"].as_str().unwrap()).unwrap()["name"], "c", "taken out");
    }

    #[test]
    fn a_plain_document_is_drawn_by_blitz_and_answered() {
        let Some(mut h) = window() else { return };
        const HERE: &str = "beside:d1";
        h.app.acts.push(Act::Doc { panel: "p".into(), id: "d1".into() });
        let asked = |h: &mut Harness<Window>, n: usize| until(h, "asked for", &|w| w.sent.borrow().iter().filter(|m| m["t"] == "doc_get").count() == n);
        asked(&mut h, 1);
        h.app.model.apply(json!({ "t": "doc", "session": "s", "doc": "d1", "html": PLAIN }));
        let t = Instant::now();
        until(&mut h, "drawn", &|w| w.web.pages.get(HERE).is_some_and(|p| p.picture.is_some()));
        eprintln!("first picture after {} ms", t.elapsed().as_millis());
        until(&mut h, "its timer", &|w| w.web.pages[HERE].title == "later");
        let rest = |h: &mut Harness<Window>| {
            for _ in 0..30 {
                h.frame();
                crate::sys::thread::sleep(Duration::from_millis(5));
            }
        };
        // The panel has slid in.
        h.advance(Duration::from_millis(400));
        let at = h.only(Role::WebView).rect();
        let on = |x: f32, y: f32| (at.x + x, at.y + y);
        h.click_at(on(60.0, 35.0));
        until(&mut h, "the field", &|w| w.web.pages[HERE].field.is_some());
        h.type_text("a");
        h.type_text("b");
        h.type_text("注音");
        h.key(Key::Backspace);
        h.key(Key::Tab);
        rest(&mut h);
        h.type_text("第一行");
        h.key(Key::Enter);
        h.type_text("二");
        for y in [145.0, 185.0, 225.0] {
            h.click_at(on(28.0, y));
            rest(&mut h);
        }
        look_at(&h, "doc-blitz");
        let l = (30..100).any(|x| dot(&h.app, HERE, x, 145) == [0, 204, 0]);
        assert!(l, "its styles follow");
        h.click_at(on(60.0, 265.0));
        until(&mut h, "an answer", &|w| w.sent.borrow().iter().any(|m| m["t"] == "doc_action"));
        assert_eq!(serde_json::from_str::<Value>(sent(&h, "doc_action")[0]["data"].as_str().unwrap()).unwrap(), json!({ "name": "ab注", "note": "第一行\n二", "on": true, "pick": "b" }));
        h.click_at(on(60.0, 345.0));
        until(&mut h, "green", &|w| dot(w, HERE, 300, 300) == [0, 200, 0]);
        // Words of it are quoted in the chat.
        h.click_at(on(30.0, 300.0));
        h.click_at(on(30.0, 300.0));
        h.secondary_click_at(on(30.0, 300.0));
        until(&mut h, "words picked", &|w| w.web.pages[HERE].pick.is_some());
        h.advance(Duration::from_millis(300));
        h.advance(Duration::from_millis(300));
        look_at(&h, "doc-blitz-menu");
        h.click(Role::MenuItem, "引用回覆");
        assert_eq!(h.app.drafts["p"].text, "> ↩#7 文件「選資料庫」\n> second\n");
        // What breaks in it once it is used is told over it, and it stays.
        let shows = |h: &Harness<Window>, name: &str| h.find(Role::Button, name).is_some();
        assert!(!shows(&h, "用外部瀏覽器打開"));
        h.click_at(on(60.0, 385.0));
        until(&mut h, "said to lack", &|w| w.web.pages[HERE].lacks);
        rest(&mut h);
        look_at(&h, "doc-blitz-lacks");
        assert!(shows(&h, "用外部瀏覽器打開") && dot(&h.app, HERE, 300, 300) == [0, 200, 0]);
        h.scroll_at(on(200.0, 400.0), 0.0, 400.0);
        rest(&mut h);
        look_at(&h, "doc-blitz-scrolled");
        if !kit() {
            return eprintln!("no recursion-web: `cargo build` in it first");
        }
        // By WebKit, as chosen by hand; and back.
        let mark = |h: &mut Harness<Window>, by: &str| {
            h.advance(Duration::from_millis(300));
            let b = h.all(Role::Button).into_iter().find(|b| b.name().is_some_and(|n| n.starts_with(by))).unwrap().center();
            h.click_at(b);
        };
        h.click(Role::Button, "改用 WebKit");
        until(&mut h, "WebKit's", &|w| w.web.engine.is_some() && w.web.light.is_none() && w.web.pages.get(HERE).is_some_and(|p| p.picture.is_some()));
        look_at(&h, "doc-webkit");
        mark(&mut h, "WebKit");
        until(&mut h, "Blitz's", &|w| w.web.light.is_some() && w.web.engine.is_none() && w.web.pages.get(HERE).is_some_and(|p| p.picture.is_some()));
        h.app.prefs.doc_by.clear();
        // One it can't do goes to WebKit by itself; so does what it was drawing when it ends.
        h.app.model.apply(state("", 2));
        asked(&mut h, 2);
        h.app.model.apply(json!({ "t": "doc", "session": "s", "doc": "d1", "html": "<body style='background:rgb(0,0,200)'><script>new Nope()</script>" }));
        until(&mut h, "given to WebKit", &|w| w.web.engine.is_some() && w.web.pages.contains_key(HERE) && dot(w, HERE, 100, 300) == [0, 0, 200]);
        h.app.model.apply(state("", 3));
        asked(&mut h, 3);
        h.app.model.apply(json!({ "t": "doc", "session": "s", "doc": "d1", "html": "<body style='background:rgb(0,200,0)'>" }));
        until(&mut h, "Blitz's again", &|w| w.web.light.is_some() && w.web.pages.contains_key(HERE) && dot(w, HERE, 100, 300) == [0, 200, 0]);
        let _ = h.app.web.light.as_mut().unwrap().end();
        until(&mut h, "WebKit after it ended", &|w| w.web.light.is_none() && w.web.engine.is_some() && w.web.pages.contains_key(HERE) && dot(w, HERE, 100, 300) == [0, 200, 0]);
        // That ends too: said, with ways on.
        let _ = h.app.web.engine.as_mut().unwrap().end();
        until(&mut h, "ended", &|w| w.web.pages.get(HERE).is_some_and(|p| p.failed.is_some()));
        h.frame();
        look_at(&h, "doc-failed");
        h.click(Role::Button, "再試一次");
        until(&mut h, "again", &|w| w.web.pages.contains_key(HERE) && dot(w, HERE, 100, 300) == [0, 200, 0]);
    }

    #[test]
    fn what_needs_a_browser_is_known_by_its_words() {
        for (html, is) in [
            ("<p>https://a.b <a href='https://a.b'>x</a><script>recursion.sendPrompt('x')</script>", true),
            ("<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>", true),
            ("<script src=\"https://cdn.a/b.js\"></script>", false),
            ("<link href='https://a.b/c.css' rel='stylesheet'>", false),
            ("<style>@import url('https://a.b/c.css')</style>", false),
            ("<img alt=x src='https://a.b/c.png'>", false),
            ("<canvas></canvas>", false),
            ("<script>if (confirm('?')) go()</script>", false),
            ("<select><option>a</select>", true),
            ("<style>label:has(input:checked) { color: red }</style>", false),
            ("<style>@keyframes in { from { opacity: 0 } } .a { animation: in .3s both }</style>", true),
            ("<style>@keyframes turn { to { rotate: 1turn } } .a { animation: turn 1s linear infinite }</style>", false),
            ("<script>requestAnimationFrame(draw)</script>", false),
            ("<style>th{position:sticky;left:0}</style>", false),
            ("<style>th { position : -webkit-sticky }</style>", false),
            ("<p>a position that is sticky: sticky notes</p>", true),
        ] {
            assert_eq!(plain(html), is, "{html}");
        }
    }

    /// As Google's pages: one fades into the next, which WebKit can't do without the graphics card
    /// (its process ends).
    #[test]
    fn a_page_that_fades_into_the_next_stays() {
        let Some(mut h) = window().filter(|_| kit()) else { return };
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let root = format!("http://{}/", server.local_addr().unwrap());
        crate::sys::thread::spawn(move || {
            for s in server.incoming() {
                let Ok(mut s) = s else { return };
                let mut line = String::new();
                let _ = std::io::BufReader::new(&s).read_line(&mut line);
                let (color, on) = if line.contains("/two") { ("rgb(200,0,0)", "document.startViewTransition?.(()=>document.body.style.background='rgb(0,0,200)')??(document.body.style.background='rgb(0,0,200)')") } else { ("rgb(0,200,0)", "document.adoptedStyleSheets=[];location.href='/two'") };
                let body = format!("<!doctype html><style>@view-transition{{navigation:auto}}</style><body style='margin:0;background:{color}'><button onclick=\"{on}\" style='position:absolute;left:0;top:0;width:90px;height:90px'></button>");
                let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            }
        });
        h.app.model.apply(state(&root, 1));
        h.app.open("b");
        until(&mut h, "one", &|w| w.web.pages.contains_key("b") && dot(w, "b", 300, 100) == [0, 200, 0] && !w.web.pages["b"].loading);
        let at = h.only(Role::WebView).rect();
        for (what, color) in [("the next", [200, 0, 0]), ("changed in place", [0, 0, 200])] {
            h.click_at((at.x + 40.0, at.y + 40.0));
            until(&mut h, what, &|w| dot(w, "b", 300, 100) == color);
            h.advance(Duration::from_secs(1));
        }
    }

    #[test]
    fn a_browser_goes_where_its_bar_says_and_back() {
        let Some(mut h) = window().filter(|_| kit()) else { return };
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let root = format!("http://{}", server.local_addr().unwrap());
        crate::sys::thread::spawn(move || {
            for s in server.incoming() {
                let Ok(mut s) = s else { return };
                let mut line = String::new();
                let _ = std::io::BufReader::new(&s).read_line(&mut line);
                let color = if line.contains("/two") { "rgb(200,0,0)" } else { "rgb(0,200,0)" };
                let body = format!("<!doctype html><title>頁</title><body style='margin:0;height:4000px;background:linear-gradient({color} 1000px,rgb(0,0,200) 1000px)'><a href='/two' target=_blank style='position:absolute;left:0;top:0;width:90px;height:90px'></a>");
                let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            }
        });
        // A chat's settings have no window here; a browser under its chat has a tab there.
        assert!(h.app.entry("s").is_none());
        assert_eq!((h.app.head("b"), h.app.title_of("b")), ("p", "瀏覽器"));
        h.app.open("b");
        h.settle();
        assert!(sent(&h, "ws_attach").is_empty(), "no chat");
        look_at(&h, "web-empty");
        h.type_text(&root["http://".len()..]);
        h.key(Key::Enter);
        assert_eq!(sent(&h, "panel_url"), [json!({ "t": "panel_url", "panel": "b", "url": root })]);
        h.app.model.apply(state(&root, 1));
        until(&mut h, "one", &|w| w.web.pages.contains_key("b") && dot(w, "b", 300, 100) == [0, 200, 0] && !w.web.pages["b"].loading);
        assert!(h.app.title_of("b").starts_with("127.0.0.1:"));
        // Where it ended up is kept, and doesn't send it anywhere again.
        let last = sent(&h, "panel_url").last().unwrap()["url"].as_str().unwrap().to_string();
        assert_eq!(last, format!("{root}/"));
        h.app.model.apply(state(&last, 1));
        let at = h.only(Role::WebView).rect();
        h.click_at((at.x + 40.0, at.y + 40.0));
        until(&mut h, "two", &|w| dot(w, "b", 300, 100) == [200, 0, 0] && w.web.pages["b"].back && !w.web.pages["b"].loading);
        h.app.model.apply(state(&format!("{root}/two"), 1));
        h.frame();
        look_at(&h, "web-browser");
        h.scroll_at((at.x + 200.0, at.y + 200.0), 0.0, 900.0);
        until(&mut h, "scrolled", &|w| dot(w, "b", 300, 200) == [0, 0, 200]);
        // Below the window's own.
        let back = h.all(Role::Button).into_iter().filter(|b| b.name() == Some("上一頁")).map(|b| b.center()).max_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
        h.click_at(back);
        until(&mut h, "back", &|w| dot(w, "b", 300, 100) == [0, 200, 0] && w.web.pages["b"].on);
        h.click(Role::Button, "放大網頁");
        until(&mut h, "larger", &|w| w.web.pages["b"].part > 1.0);
        // Out of sight it stands still, and is as it was when looked at again.
        h.app.open("p");
        h.frame();
        h.frame();
        assert!(!h.app.web.pages["b"].shown && !h.app.web.pages["b"].asleep);
        h.app.open("b");
        h.frame();
        assert!(dot(&h.app, "b", 300, 100) == [0, 200, 0], "its picture at once");
        // Nothing there: said, with a way to try again.
        h.app.model.apply(state("http://127.0.0.1:9/", 1));
        until(&mut h, "refused", &|w| w.web.pages["b"].failed.is_some());
        h.frame();
        look_at(&h, "web-failed");
        h.app.model.apply(json!({ "t": "state", "state": { "panels": { "p": { "kind": "workspace", "title": "dev" } }, "sessions": [{ "id": "s", "windows": [{ "id": "w", "root": { "panel": "p" } }] }] } }));
        h.app.follow();
        h.frame();
        assert!(!h.app.web.runs() && h.app.open.as_deref() == Some("p"));
    }

    /// Pages of the net, each a color, with a field to write in.
    fn site() -> String {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let root = format!("http://{}", server.local_addr().unwrap());
        crate::sys::thread::spawn(move || {
            for s in server.incoming() {
                let Ok(mut s) = s else { return };
                let mut line = String::new();
                let _ = std::io::BufReader::new(&s).read_line(&mut line);
                let path = line.split_whitespace().nth(1).unwrap_or("/").to_string();
                let green = path.bytes().last().map_or(0, |b| (b % 8) as usize * 25);
                let body = format!("<!doctype html><title>頁{path}</title><body style='margin:0;height:4000px;background:rgb(0,{green},0)'><input aria-label=名字 style='position:absolute;left:0;top:0;width:200px;height:40px'><a href='/next1' style='position:absolute;left:0;top:60px'>下一頁</a><button style='position:absolute;left:0;top:100px' onclick=\"document.title=confirm('刪掉？')?'yes':'no'\">刪除</button>");
                let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            }
        });
        root
    }

    fn many(root: &str, n: usize) -> Value {
        let mut s = state("", 1);
        for i in 0..n {
            s["state"]["panels"][format!("b{i}")] = json!({ "kind": "browser", "url": format!("{root}/{i}"), "from": "p" });
            s["state"]["sessions"][0]["windows"].as_array_mut().unwrap().push(json!({ "id": format!("w{i}"), "root": { "panel": format!("b{i}") } }));
        }
        s
    }

    /// WebKit's own processes, one to each page awake.
    fn alive(w: &Window) -> usize {
        let engine = w.web.engine.as_ref().map_or(0, |e| e.child().id());
        let all = crate::sys::fs::read_to_string(format!("/proc/{engine}/task/{engine}/children")).unwrap_or_default();
        all.split_whitespace().filter(|p| crate::sys::fs::read_to_string(format!("/proc/{p}/comm")).is_ok_and(|c| c.starts_with("WebKitWeb"))).count()
    }

    #[test]
    fn three_pages_are_awake_and_those_written_in_sleep_last() {
        let Some(mut h) = window().filter(|_| kit()) else { return };
        let root = site();
        h.app.model.apply(many(&root, 5));
        let see = |h: &mut Harness<Window>, i: usize| {
            let name = format!("b{i}");
            let there = h.app.web.pages.iter().filter(|(k, p)| **k != name && p.id != 0 && !p.asleep).count();
            h.app.open(&name);
            until(h, &name, &|w| w.web.pages.get(&name).is_some_and(|p| !p.asleep && !p.loading && p.picture.is_some()) && dot(w, &name, 400, 300)[1] == (b'0' + i as u8) % 8 * 25);
            // Its last picture is there before it is.
            until(h, "awake", &|w| alive(w) == (there + 1).min(3) && !w.web.pages[&name].loading);
        };
        see(&mut h, 0);
        let at = h.only(Role::WebView).rect();
        h.click_at((at.x + 50.0, at.y + 20.0));
        until(&mut h, "the keyboard", &|w| w.web.pages["b0"].focused);
        crate::sys::thread::sleep(Duration::from_millis(200));
        h.type_text("寫一半");
        see(&mut h, 1);
        see(&mut h, 2);
        assert_eq!(alive(&h.app), 3);
        // The first is left alone: it has words in it.
        see(&mut h, 3);
        let asleep = |w: &Window| (0..5).filter(|i| w.web.pages.get(&format!("b{i}")).is_some_and(|p| p.asleep)).collect::<Vec<_>>();
        assert_eq!((asleep(&h.app), alive(&h.app)), (vec![1], 3));
        look_at(&h, "web-three");
        see(&mut h, 1);
        assert_eq!((asleep(&h.app), alive(&h.app)), (vec![2], 3));
        // An agent's turn at two of them: the one that was written in is all that is left.
        for i in [1, 3] {
            h.app.web.pages.get_mut(&format!("b{i}")).unwrap().steps = 1;
        }
        h.app.open("p");
        h.frame();
        see(&mut h, 4);
        assert_eq!((asleep(&h.app), alive(&h.app)), (vec![0, 2], 3));
        for i in [1, 3] {
            h.app.web.pages.get_mut(&format!("b{i}")).unwrap().steps = 0;
        }
        // Its words are there again.
        see(&mut h, 0);
        h.app.model.steps.push(json!({ "t": "browse_req", "id": 7, "panel": "b0", "op": "read", "args": {} }));
        until(&mut h, "read", &|w| w.sent.borrow().iter().any(|m| m["t"] == "browse_result"));
        let said = sent(&h, "browse_result")[0].clone();
        assert!(said["result"]["text"].as_str().is_some_and(|t| t.contains("寫一半")), "{said}");
    }

    #[test]
    fn an_agent_uses_its_browser_where_nobody_looks() {
        let Some(mut h) = window().filter(|_| kit()) else { return };
        let root = site();
        h.app.model.apply(state(&format!("{root}/1"), 1));
        let mut n = 0;
        let mut ask = |h: &mut Harness<Window>, op: &str, args: Value| {
            n += 1;
            h.app.model.steps.push(json!({ "t": "browse_req", "id": n, "panel": "b", "op": op, "args": args }));
            until(h, op, &|w| w.sent.borrow().iter().any(|m| m["t"] == "browse_result" && m["id"] == n));
            sent(h, "browse_result").into_iter().find(|m| m["id"] == n).unwrap()
        };
        let r = ask(&mut h, "open", json!({ "url": format!("{root}/1") }));
        let text = r["result"]["text"].as_str().unwrap().to_string();
        assert!(r["ok"] == true && text.contains("[#1 input text: 名字]") && text.contains("[#2 link: 下一頁") && text.contains("[#3 button: 刪除]"), "{r}");
        assert!(h.app.open.as_deref() == Some("p") && !h.app.web.pages["b"].shown, "the human is where they were");
        let r = ask(&mut h, "fill", json!({ "ref": 1, "value": "安迪" }));
        assert!(r["result"]["did"].as_str().unwrap().contains("安迪"), "{r}");
        // What it asks is answered no.
        let r = ask(&mut h, "click", json!({ "ref": 3 }));
        assert!(r["ok"] == true && r["result"]["did"].as_str().unwrap().contains("刪掉"), "{r}");
        let r = ask(&mut h, "screenshot", json!({}));
        assert!(r["result"]["png"].as_str().unwrap().len() > 1000 && r["result"]["width"] == 1280 && r["result"]["title"] == "no", "{}", r["result"]["title"]);
        let r = ask(&mut h, "click", json!({ "ref": 2 }));
        assert!(r["result"]["navigated"] == true && r["result"]["url"] == format!("{root}/next1"), "{r}");
        // Looked at, it is the same page.
        h.app.open("b");
        until(&mut h, "seen", &|w| w.web.pages["b"].picture.is_some() && dot(w, "b", 400, 300) == [0, 25, 0]);
        assert_eq!(h.app.web.pages["b"].url, format!("{root}/next1"));
        look_at(&h, "web-agent");
        let r = ask(&mut h, "open", json!({ "url": "http://127.0.0.1:9/" }));
        assert!(r["ok"] == false && r["error"].as_str().unwrap().contains("Could not load"), "{r}");
    }

    #[test]
    fn without_webkit_it_is_offered_once() {
        let Some(mut h) = window().filter(|_| kit()) else { return };
        // Begun, it ended for want of a library.
        let gone = |h: &mut Harness<Window>| {
            let child = std::process::Command::new("sh").args(["-c", "exit 127"]).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().unwrap();
            let (to, _) = channel();
            let (tx, from) = channel();
            tx.send((json!({ "t": "end" }), vec![])).unwrap();
            h.app.web.engine = Some(Engine { by: By::Program(child, to), from });
        };
        h.app.model.apply(state("https://example.com/a", 1));
        gone(&mut h);
        h.app.open("b");
        until(&mut h, "missing", &|w| w.web.kit == Kit::Missing);
        h.advance(Duration::from_millis(400));
        look_at(&h, "web-offer");
        h.click(Role::Button, "先不用");
        h.advance(Duration::from_millis(400));
        assert!(h.find(Role::Button, "安裝 WebKit，在這裡看").is_some() && h.all(Role::Button).iter().any(|b| b.name() == Some("用外部瀏覽器打開")));
        look_at(&h, "web-none");
        // An agent is told, and the human isn't asked again.
        h.app.model.steps.push(json!({ "t": "browse_req", "id": 1, "panel": "b", "op": "open", "args": { "url": "https://example.com" } }));
        until(&mut h, "told", &|w| w.sent.borrow().iter().any(|m| m["t"] == "browse_result" && m["ok"] == false));
        h.advance(Duration::from_millis(400));
        assert!(h.find(Role::Button, "先不用").is_none());
        // By its button it is.
        h.click(Role::Button, "安裝 WebKit，在這裡看");
        h.advance(Duration::from_millis(400));
        assert!(h.find(Role::Button, "先不用").is_some());
        h.app.acts.push(Act::WebKit(Err("沒有輸入密碼，所以沒裝。".into())));
        h.frame();
        h.advance(Duration::from_millis(400));
        look_at(&h, "web-offer-failed");
        h.app.acts.push(Act::WebKit(Ok(())));
        h.frame();
        h.advance(Duration::from_millis(400));
        assert!(h.app.web.kit == Kit::There && h.find(Role::Button, "先不用").is_none());
    }

    #[test]
    fn a_link_opens_beside_its_chat() {
        let Some(mut h) = window().filter(|_| kit()) else { return };
        h.app.acts.push(Act::Page("https://example.com/a".into()));
        h.frame();
        h.frame();
        assert_eq!(sent(&h, "window_create"), [json!({ "t": "window_create", "session": "s", "kind": "browser", "from": "p" })]);
        let mut s = state("", 1);
        s["state"]["panels"]["n"] = json!({ "kind": "browser", "from": "p" });
        s["state"]["sessions"][0]["windows"].as_array_mut().unwrap().push(json!({ "id": "n", "root": { "panel": "n" } }));
        h.app.model.apply(s);
        h.app.follow();
        h.frame();
        assert_eq!((sent(&h, "panel_url")[0].clone(), h.app.open.as_deref()), (json!({ "t": "panel_url", "panel": "n", "url": "https://example.com/a" }), Some("n")));
    }

    #[test]
    fn a_document_has_a_window_of_its_own() {
        let Some(mut h) = window() else { return };
        h.app.model.apply(state("doc:d1", 1));
        assert_eq!(h.app.title_of("b"), "選資料庫");
        // Its window is there already: gone to.
        h.app.acts.push(Act::DocWindow { panel: "p".into(), id: "d1".into() });
        h.frame();
        assert_eq!(h.app.open.as_deref(), Some("b"));
        h.frame();
        h.app.model.apply(json!({ "t": "doc", "session": "s", "doc": "d1", "html": DOC }));
        until(&mut h, "drawn", &|w| w.web.pages.get("b").is_some_and(|p| p.picture.is_some()));
        assert!(h.only(Role::WebView).rect().w > 700.0);
    }
}
