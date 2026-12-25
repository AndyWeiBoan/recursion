//! Pages in the window: a document an agent wrote, a browser's. A document is drawn by Blitz
//! (../recursion-doc), at a small part of the memory; a browser's page, and a document Blitz can't do,
//! by WebKit (src/bin/recursion-web.rs). Each is a process of its own, begun with its first page and
//! ended with its last; here their pictures are shown, and the hand and the keyboard passed on.

use crate::icons;
use crate::look::{look, tool, tool_if, Look};
use crate::settings::step;
use crate::view::{Act, Window};
use cpui::{Bitmap, Key, KeyCode, Place, Rect, Response, Sizing, Typed, Ui, Waker};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

/// A chosen size is told to the page this long after the last one it hasn't answered to.
const HOLD: Duration = Duration::from_millis(400);

/// The program that draws them, beside this one.
fn program() -> Option<&'static PathBuf> {
    static AT: std::sync::LazyLock<Option<PathBuf>> = std::sync::LazyLock::new(|| {
        let me = std::env::current_exe().ok()?;
        // A test is a folder further down.
        me.ancestors().skip(1).take(2).map(|d| d.join("recursion-web")).find(|p| p.is_file())
    });
    AT.as_ref()
}

/// The one that draws documents: beside this one, or where its own code is built.
fn light_program() -> Option<&'static PathBuf> {
    static AT: std::sync::LazyLock<Option<PathBuf>> = std::sync::LazyLock::new(|| {
        let me = std::env::current_exe().ok()?;
        let dev = Path::new(env!("CARGO_MANIFEST_DIR")).join("../recursion-doc/target/debug/recursion-doc");
        me.ancestors().skip(1).take(2).map(|d| d.join("recursion-doc")).chain(cfg!(debug_assertions).then_some(dev)).find(|p| p.is_file())
    });
    AT.as_ref()
}

/// Whether a document has nothing in it that is known to be WebKit's alone: the net, another page
/// or a drawing in it, a list of choices, a question its script waits for, a file to save, `:has()` in its styles.
fn plain(html: &str) -> bool {
    let low = html.to_ascii_lowercase();
    let has = |all: &[&str]| all.iter().any(|w| low.contains(w));
    let from_net = low.match_indices("http").any(|(i, _)| {
        let before = low[..i].trim_end_matches(['"', '\'', '(', ' ']);
        ["src=", "url", "@import", "import", "from", "fetch", "srcset="].iter().any(|w| before.ends_with(w))
    }) || low.split("<link").skip(1).any(|l| l.split('>').next().is_some_and(|l| l.contains("stylesheet") && l.contains("http")));
    let asks = |w: &str| low.match_indices(w).any(|(i, _)| !low[..i].ends_with("send") && !low[..i].ends_with(|c: char| c.is_ascii_alphanumeric()));
    !from_net
        && !asks("confirm(")
        && !asks("prompt(")
        && !has(&[":has(", "<canvas", "getcontext(", "<iframe", "<video", "<audio", "<select", "<object", "<embed", "new worker(", "createobjecturl", "new blob(", "dispatchevent(", "observer(", "domparser", "createrange(", "showpopover", " popover", " download", ".download", "intl.", "tolocaledatestring", "tolocaletimestring", "localstorage", "sessionstorage", "indexeddb", "contenteditable", "designmode", "type=\"range", "type=\"date", "type=\"color", "type=\"file", "type=range", "type=date", "type=color", "type=file"])
}

/// Whether pages can be shown here at all: only on Linux so far.
pub fn there() -> bool {
    cfg!(target_os = "linux") && program().is_some()
}

struct Engine {
    child: std::process::Child,
    to: Sender<String>,
    from: Receiver<(Value, Vec<u8>)>,
}

impl Engine {
    fn begin(light: bool, home: &Path, waker: Waker) -> std::io::Result<Engine> {
        use std::process::{Command, Stdio};
        let at = if light { light_program() } else { program() }.ok_or(std::io::ErrorKind::NotFound)?;
        let mut child = Command::new(at).args(Some(home.join("cpui-web")).filter(|_| !home.as_os_str().is_empty())).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
        let (mut stdin, stdout) = (child.stdin.take().expect("piped"), child.stdout.take().expect("piped"));
        let (to, lines) = channel::<String>();
        std::thread::spawn(move || {
            for l in lines {
                if stdin.write_all(l.as_bytes()).is_err() {
                    return;
                }
            }
        });
        let (tx, from) = channel();
        std::thread::spawn(move || {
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
        Ok(Engine { child, to, from })
    }

    fn tell(&self, m: Value) {
        let _ = self.to.send(format!("{m}\n"));
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        // It holds nothing but what it draws; its data is on disk.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Another page's choices, to be drawn here: a `<select>`'s.
struct Options {
    at: Rect,
    all: Vec<(String, bool, bool, bool)>,
}

#[derive(Default)]
struct Page {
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
    failed: Option<String>,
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
    zoom: f32,
}

/// A document's text: which edition was asked for, and what came.
#[derive(Default)]
struct Text {
    rev: u64,
    html: Option<String>,
    gone: bool,
}

#[derive(Default)]
pub struct Web {
    /// WebKit's, and Blitz's.
    engine: Option<Engine>,
    light: Option<Engine>,
    /// Documents Blitz can't do, in this edition.
    cant: HashMap<String, u64>,
    next: u64,
    pages: HashMap<String, Page>,
    docs: HashMap<String, Text>,
    /// Documents asked for to be opened in the system's browser.
    pub outside: HashSet<String>,
    /// The address an agent's browser was asked to be opened at: shown once it is there.
    pub page_of: Option<String>,
}

impl Web {
    /// The daemon went: what was asked of it is asked again.
    pub fn lost(&mut self) {
        self.docs.retain(|_, d| d.html.is_some());
        self.outside.clear();
    }

    /// Pages of windows that are no more go; those beside a chat go once they aren't looked at.
    pub fn keep(&mut self, is: impl Fn(&str) -> bool) {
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

    /// Whether pages are being drawn at all.
    #[cfg(test)]
    pub fn runs(&self) -> bool {
        self.engine.is_some() || self.light.is_some()
    }
}

/// Whether Blitz draws it: its number is odd then.
fn light(id: u64) -> bool {
    id % 2 == 1
}

/// What is typed as an address: a scheme of a page's stays, http for this computer, https for
/// hosts, else it is searched for (normalizeUrl in ui/src/browsers.ts).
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

/// A key by its name in GDK, and its modifiers' mask; none: it types text, which comes by itself.
fn key(s: cpui::Shortcut) -> Option<(String, u32)> {
    let m = s.mods;
    let mut mods = m.shift as u32 | (m.ctrl as u32) << 2 | (m.alt as u32) << 3;
    let name = match s.key {
        KeyCode::Char(c) if m.ctrl || m.alt => if m.shift { c.to_ascii_uppercase() } else { c }.to_string(),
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

impl Window {
    /// Texts of documents the daemon sent.
    pub fn take_docs(&mut self, ui: &mut Ui<'_>) {
        for (id, html) in std::mem::take(&mut self.model.docs) {
            if self.web.outside.remove(&id) {
                match &html {
                    Some(h) => {
                        if let Err(e) = self.show_doc(&id, h) {
                            ui.toast(format_args!("打不開文件：{e}"));
                        }
                    }
                    None => drop(ui.toast("這份文件已經不存在。")),
                }
            }
            if let Some(d) = self.web.docs.get_mut(&id) {
                (d.gone, d.html) = (html.is_none(), html);
            }
        }
        // The agent's browser is at its page.
        if let Some(url) = &self.web.page_of {
            let at = self.model.projects.iter().flat_map(|p| &p.chats).find(|c| c.url == *url).map(|c| c.panel.clone());
            if let Some(p) = at {
                self.web.page_of = None;
                self.open(&p);
            }
        }
    }

    /// What the pages said since the last frame.
    pub fn web_news(&mut self, ui: &mut Ui<'_>) {
        let all: Vec<_> = [(false, &self.web.engine), (true, &self.web.light)].into_iter().filter_map(|(l, e)| Some((l, e.as_ref()?))).flat_map(|(l, e)| e.from.try_iter().map(move |m| (l, m)).collect::<Vec<_>>()).collect();
        for (by, (m, bytes)) in all {
            if m["t"] == "end" && by {
                // What it was drawing is WebKit's from here on.
                self.web.light = None;
                let theirs: Vec<String> = self.web.pages.iter().filter(|(_, p)| light(p.id)).map(|(k, _)| k.clone()).collect();
                theirs.iter().for_each(|k| self.cant(k));
                ui.request_repaint();
                continue;
            }
            if m["t"] == "end" {
                // It can be begun anew by the button of each page.
                self.web.engine = None;
                for p in self.web.pages.values_mut().filter(|p| !light(p.id)) {
                    p.failed = Some("畫網頁的程式停了".into());
                }
                continue;
            }
            if m["t"] == "saved" {
                match (m["path"].as_str(), m["error"].as_str()) {
                    (Some(path), _) => ui.toast(format_args!("已存到 {path}")),
                    (_, e) => ui.toast(format_args!("存不了檔案：{}", e.unwrap_or_default())),
                };
                continue;
            }
            let id = m["id"].as_u64().unwrap_or(0);
            let Some((name, p)) = self.web.pages.iter_mut().find(|(_, p)| p.id == id) else { continue };
            let text = |k: &str| m[k].as_str().unwrap_or_default().to_string();
            let num = |k: &str| m[k].as_u64().unwrap_or(0) as usize;
            match m["t"].as_str().unwrap_or_default() {
                "frame" => {
                    let (w, h, x, y, dw, dh) = (num("w"), num("h"), num("x"), num("y"), num("dw"), num("dh"));
                    if p.wide != (w as u32, h as u32) {
                        p.wide = (w as u32, h as u32);
                        p.px = vec![255; w * h * 4];
                    }
                    if x + dw <= w && y + dh <= h && bytes.len() == dw * dh * 4 && dw > 0 {
                        for (i, line) in bytes.chunks_exact(dw * 4).enumerate() {
                            let at = ((y + i) * w + x) * 4;
                            p.px[at..at + line.len()].copy_from_slice(line);
                        }
                    }
                    p.fresh = true;
                    self.web.tell(id, json!({ "t": "got" }));
                }
                "info" => {
                    (p.title, p.url, p.loading, p.back, p.on) = (text("title"), text("url"), m["loading"] == true, m["back"] == true, m["on"] == true);
                    if p.loading {
                        p.failed = None;
                    }
                    // Where one ended up is where it opens next time.
                    let panel = name.clone();
                    if !p.loading && p.rev == 0 && p.url != p.told && ["http://", "https://", "file://"].iter().any(|s| p.url.starts_with(s)) {
                        p.told = p.url.clone();
                        self.acts.push(Act::Quiet(json!({ "t": "panel_url", "panel": panel, "url": p.url })));
                    }
                }
                "failed" => {
                    let (url, why) = (text("url"), text("why"));
                    p.failed = Some(if why == "gone" { "這個網頁當掉了".into() } else { format!("打不開 {url}\n{why}") });
                }
                "cant" => {
                    let name = name.clone();
                    self.cant(&name);
                    ui.request_repaint();
                }
                "hurt" => drop(ui.toast("這份文件有個功能 Blitz 跑不動。按右鍵可以改用 WebKit 畫。")),
                "field" => {
                    let n = |k: &str| m[k].as_f64().unwrap_or(0.0) as f32;
                    p.field = m["h"].is_number().then(|| Rect::new(n("x"), n("y"), n("w"), n("h")));
                }
                "over" => p.over = text("what"),
                "asks" => p.asks = Some((text("kind"), text("text"), text("had"))),
                "options" => {
                    let n = |k: &str| m[k].as_f64().unwrap_or(0.0) as f32 / p.size.2;
                    let all = m["all"].as_array().into_iter().flatten().map(|o| (o["name"].as_str().unwrap_or_default().into(), o["group"] == true, o["on"] == true, o["now"] == true)).collect();
                    p.options = Some(Options { at: Rect::new(n("x"), n("y"), n("w"), n("h")), all });
                }
                "link" => {
                    let url = text("url");
                    if url.starts_with("http://") || url.starts_with("https://") {
                        crate::chat::open_with_system(&url);
                    }
                }
                "said" => {
                    let (what, data) = (&m["what"], m["what"]["data"].as_str().unwrap_or_default());
                    match what["action"].as_str().unwrap_or_default() {
                        act @ ("reply" | "prompt") => {
                            let doc = name.rsplit(':').next().unwrap_or_default();
                            let of = self.model.projects.iter().find(|p| p.docs.iter().any(|d| d.id == doc)).map(|p| p.id.clone());
                            // A browser's panel has its document from its address.
                            let own = self.model.projects.iter().find_map(|p| p.chats.iter().find(|c| c.panel == *name).and_then(|c| Some((p.id.clone(), c.doc()?.to_string()))));
                            if let Some((s, d)) = own.or(of.map(|s| (s, doc.into()))) {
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
    }

    /// Which document a page shows.
    fn doc_of(&self, name: &str) -> Option<String> {
        name.strip_prefix("beside:").or_else(|| self.entry(name)?.doc()).map(str::to_string)
    }

    /// Blitz can't do it: WebKit is to.
    fn cant(&mut self, name: &str) {
        if let (Some(id), Some(p)) = (self.doc_of(name), self.web.pages.get(name)) {
            self.web.cant.insert(id, p.rev);
        }
        self.web.close(name);
    }

    /// Once all is drawn: a page out of sight stands still, and one that was beside a chat is let go.
    pub fn web_rest(&mut self) {
        let mut gone = Vec::new();
        for (key, p) in &mut self.web.pages {
            let seen = std::mem::take(&mut p.seen);
            if !seen && key.starts_with("beside:") {
                gone.push(key.clone());
            } else if seen != p.shown {
                p.shown = seen;
                if let Some(e) = if light(p.id) { &self.web.light } else { &self.web.engine } {
                    e.tell(json!({ "t": "show", "id": p.id, "on": seen }));
                }
            }
        }
        gone.iter().for_each(|k| self.web.close(k));
        if self.web.pages.values().all(|p| light(p.id)) {
            self.web.engine = None;
        }
        if !self.web.pages.values().any(|p| light(p.id)) {
            self.web.light = None;
        }
        let shown: HashSet<&str> = self.web.pages.keys().map(|k| k.rsplit(':').next().unwrap_or(k)).collect();
        let open: HashSet<&str> = self.model.projects.iter().flat_map(|p| &p.chats).filter_map(|c| c.doc()).collect();
        let beside = self.mat.doc.as_ref().filter(|_| self.materials.is_some());
        self.web.docs.retain(|id, _| beside == Some(id) || shown.contains(id.as_str()) || open.contains(id.as_str()));
    }

    /// The page, in all of its place.
    fn sheet(&mut self, ui: &mut Ui<'_>, name: &str, of: Of<'_>, l: Look) {
        let note = |ui: &mut Ui<'_>, text: &str, again: bool| {
            let mut yes = false;
            ui.column().fill().center().gap(10).px(20).children(|ui| {
                ui.text(text).text_size(13).text_color(l.dim);
                yes = again && ui.button("重新載入").small().clicked();
            });
            yes
        };
        if !there() && !(matches!(of, Of::Doc { .. }) && light_program().is_some()) {
            note(ui, "這個視窗沒有內建瀏覽器", false);
            return;
        }
        if let Some(why) = self.web.pages.get(name).and_then(|p| p.failed.clone()) {
            if note(ui, &why, true) {
                self.web.close(name);
            } else if let Some(p) = self.web.pages.get_mut(name) {
                p.seen = true;
            }
            // Another address may do better.
            let elsewhere = matches!(of, Of::Web(url) if self.web.pages.get(name).is_some_and(|p| p.of != url));
            if elsewhere {
                self.web.close(name);
                ui.request_repaint();
            }
            return;
        }
        // What it is to show.
        let (what, rev) = match of {
            Of::Doc { project, id } => {
                let doc = self.model.projects.iter().find(|p| p.id == project).and_then(|p| p.docs.iter().find(|d| d.id == id));
                let rev = doc.map_or(1, |d| d.rev.max(1));
                if self.web.docs.get(id).is_none_or(|t| t.rev != rev) {
                    if self.away.is_none() {
                        self.acts.push(Act::Quiet(json!({ "t": "doc_get", "session": project, "doc": id })));
                        // The edition before is shown until this one is here.
                        self.web.docs.insert(id.into(), Text { rev, html: None, gone: false });
                    }
                }
                let t = self.web.docs.get(id);
                if t.is_some_and(|t| t.gone) {
                    note(ui, "這份文件已經不存在。", false);
                    return;
                }
                let there = self.web.pages.get(name).map(|p| p.rev);
                let html = t.filter(|_| there != Some(rev)).and_then(|t| t.html.clone());
                if html.is_none() && there.is_none() {
                    ui.column().fill().center().children(|ui| drop(ui.spinner()));
                    return;
                }
                let pic = doc.is_some_and(|d| d.kind == "diagram");
                let html = html.map(|h| if pic { format!("<!doctype html><style>body{{margin:16px}}svg{{max-width:100%;height:auto}}</style>{h}") } else { h });
                (html, rev)
            }
            Of::Web(_) => (None, 0),
        };
        let scale = ui.scale_factor();
        let zoom = self.prefs.web_zoom.get(name).copied().unwrap_or(1.0);
        if let Some(p) = self.web.pages.get_mut(name).filter(|p| p.fresh) {
            p.fresh = false;
            p.picture = Bitmap::from_rgba(p.wide.0, p.wide.1, p.px.as_slice());
        }
        let picture = self.web.pages.get(name).and_then(|p| p.picture.clone());
        let label = self.web.pages.get(name).map(|p| p.title.clone()).filter(|t| !t.is_empty()).unwrap_or("網頁".into());
        let of_blitz = self.web.pages.get(name).is_some_and(|p| light(p.id));
        let making = std::cell::RefCell::new(String::new());
        let l_line = l.line_strong;
        let mut area: Option<Response> = None;
        // Blitz says where it is written in, and draws what is being made there itself.
        let caret = self.web.pages.get(name).and_then(|p| p.field.map(|f| ((f.x + 2.0) * p.zoom, (f.y + f.h / 2.0) * p.zoom)).or(p.was)).unwrap_or((20.0, 20.0));
        // The window's own ground until there is something to see.
        let paper = if picture.is_some() { cpui::Color::hex(0xffffff) } else { ui.theme().background };
        ui.stack().fill().bg(paper).overflow_hidden().children(|ui| {
            if let Some(b) = &picture {
                let (w, h) = b.size();
                ui.column().fill().overflow_hidden().children(|ui| drop(ui.image(b).size(w as f32 / scale, h as f32 / scale)));
            }
            area = Some(ui.canvas(Sizing::FILL, Sizing::FILL).aria_role(cpui::accesskit::Role::WebView).aria_label(&label).ime().keys(&crate::term::KEYS).track_pointer().paint(|p| {
                let Some(ime) = p.ime() else { return };
                // Where its caret is isn't known here: where it was clicked.
                let (x, y) = caret;
                if of_blitz {
                    *making.borrow_mut() = ime.preedit().to_string();
                    return p.ime_caret(Rect::new(x, y - 9.0, 1.0, 18.0));
                }
                let font = cpui::Font::new(cpui::FontKind::Ui, 14.0);
                let w = p.measure(font, ime.preedit());
                if !ime.preedit().is_empty() {
                    p.rounded(Rect::new(x - 4.0, y - 12.0, w + 8.0, 24.0), 5.0, l_line);
                    p.rounded(Rect::new(x - 3.0, y - 11.0, w + 6.0, 22.0), 4.0, cpui::Color::hex(0xffffff));
                    p.text(font, (x, y - 9.0), ime.preedit(), cpui::Color::hex(0x202020));
                }
                p.ime_caret(Rect::new(x + w, y - 9.0, 1.0, 18.0));
            }));
        });
        let Some(r) = area else { return };
        let at = r.rect();
        let size = ((at.w * scale).round() as i32, (at.h * scale).round() as i32, scale);
        if size.0 < 16 || size.1 < 16 {
            ui.request_repaint();
            return;
        }
        // Who is to draw it: as it is drawn, or for one that is new, by what is in it.
        let new = self.web.pages.get(name).is_none_or(|p| p.rev != rev && what.is_some());
        let by = match (&what, of) {
            _ if !new => of_blitz,
            (Some(h), Of::Doc { id, .. }) => light_program().is_some() && self.web.cant.get(id) != Some(&rev) && self.prefs.doc_by.get(id).map_or_else(|| plain(h), |webkit| !webkit),
            _ => false,
        };
        if new && self.web.pages.contains_key(name) && of_blitz != by {
            self.web.close(name);
        }
        if if by { self.web.light.is_none() } else { self.web.engine.is_none() } {
            match Engine::begin(by, &self.home, ui.waker()) {
                Ok(e) if by => self.web.light = Some(e),
                Ok(e) => self.web.engine = Some(e),
                Err(e) => {
                    self.web.pages.entry(name.into()).or_default().failed = Some(format!("打不開畫網頁的程式：{e}"));
                    return;
                }
            }
            // Those there were are gone with the last.
            self.web.pages.retain(|_, p| p.failed.is_some() || light(p.id) != by);
        }
        let web = &mut self.web;
        let new = web.pages.get(name).is_none_or(|p| p.rev != rev && what.is_some());
        if new {
            let mut open = json!({ "t": "open", "w": size.0, "h": size.1, "scale": scale });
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
            (p.rev, p.size, p.shown, p.loading, p.zoom, p.focused) = (rev, size, true, true, 1.0, false);
            if let Of::Web(url) = of {
                (p.of, p.told, p.url, p.focus) = (url.into(), url.into(), url.into(), true);
            }
            let id = p.id;
            web.tell(id, open);
        }
        let Some(mut p) = web.pages.remove(name) else { return };
        p.seen = true;
        // Told to go elsewhere: by its bar, or by an agent.
        if let Of::Web(url) = of {
            if p.of != url {
                (p.of, p.told) = (url.into(), url.into());
                if p.url != url {
                    web.tell(p.id, json!({ "t": "go", "to": url }));
                }
            }
        }
        if p.zoom != zoom {
            p.zoom = zoom;
            web.tell(p.id, json!({ "t": "zoom", "to": zoom }));
        }
        if p.size != size {
            // One size at a time: an edge being dragged has many.
            let ready = p.wide == (p.size.0 as u32, p.size.1 as u32) || p.asked.is_none_or(|t| t.elapsed() > HOLD);
            if ready {
                (p.size, p.asked) = (size, Some(Instant::now()));
                web.tell(p.id, json!({ "t": "size", "w": size.0, "h": size.1, "scale": scale }));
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
        p.hand(ui, web, &r, scale);
        let making = making.into_inner();
        if light(p.id) && making != p.making {
            web.tell(p.id, json!({ "t": "compose", "text": making }));
            p.making = making;
        }
        if r.focused() && p.asks.is_none() {
            p.typing(ui, web);
            self.in_term = true;
        }
        self.page_menu(ui, &r, &mut p, of);
        p.choose(ui, &self.web, (at.x, at.y), l);
        p.asked(ui, &self.web, at, l);
        self.web.pages.insert(name.into(), p);
    }

    /// The other button's: about what was selected in a document, or the page's own.
    fn page_menu(&mut self, ui: &mut Ui<'_>, r: &Response, p: &mut Page, of: Of<'_>) {
        let mut acts = Vec::new();
        ui.context_menu(r).over_text().children(|ui| {
            match of {
                Of::Doc { project, id } => {
                    if let Some((quote, image)) = &p.pick {
                        if ui.menu_item(if *image { "回覆這張圖片" } else { "引用回覆" }).icon(icons::REPLY).clicked() {
                            acts.push(Act::QuoteDoc { project: project.into(), id: id.into(), text: quote.clone() });
                        }
                        if !image && ui.menu_item("複製選取的字").icon(icons::COPY).clicked() {
                            ui.copy_text(quote);
                        }
                        ui.menu_separator();
                    }
                }
                Of::Web(_) => {
                    if ui.menu_item("上一頁").icon(icons::BACK).disabled(!p.back).clicked() {
                        self.web.tell(p.id, json!({ "t": "go", "to": "back" }));
                    }
                    if ui.menu_item("下一頁").icon(icons::NEXT).disabled(!p.on).clicked() {
                        self.web.tell(p.id, json!({ "t": "go", "to": "on" }));
                    }
                    if ui.menu_item("複製選取的字").icon(icons::COPY).clicked() {
                        self.web.tell(p.id, json!({ "t": "copy" }));
                    }
                }
            }
            if let Of::Doc { id, .. } = of {
                let by = light(p.id);
                if ui.menu_item(if by { "改用 WebKit 畫" } else { "改用 Blitz 畫" }).icon(icons::BROWSER).clicked() {
                    acts.push(Act::DocBy { id: id.into(), webkit: by });
                }
            }
            if ui.menu_item("重新載入").icon(icons::RELOAD).clicked() {
                match of {
                    // Its page is around the document, which is no address to load again.
                    Of::Doc { .. } => p.rev = 0,
                    Of::Web(_) => self.web.tell(p.id, json!({ "t": "go", "to": "again" })),
                }
            }
        });
        self.acts.extend(acts);
    }

    /// A browser's window: its bar and its page, or a document alone (BrowserBody and DocBody in
    /// ui/src/Layout.tsx).
    pub fn browser(&mut self, ui: &mut Ui<'_>, panel: &str) {
        let l = look(ui);
        let Some(c) = self.entry(panel).cloned() else { return };
        let project = self.project_of(panel).map(|p| p.id.clone()).unwrap_or_default();
        if let Some(id) = c.doc() {
            return ui.key(panel, |ui| self.sheet(ui, panel, Of::Doc { project: &project, id }, l));
        }
        if let Some(path) = crate::model::path(&c.url) {
            ui.column().fill().center().gap(10).children(|ui| {
                ui.text(path).text_size(13).text_color(l.dim);
                if ui.button("用系統的程式打開").small().clicked() {
                    self.acts.push(Act::File { panel: panel.into(), path: path.into() });
                }
            });
            return;
        }
        let none = c.url.is_empty();
        // Its bar is written in before there is a page.
        let (id, back, on, loading, url) = self.web.pages.get(panel).map_or((0, false, false, false, c.url.clone()), |p| (p.id, p.back, p.on, p.loading && p.failed.is_none(), if p.failed.is_some() { c.url.clone() } else { p.url.clone() }));
        let mut bar = self.web_bars.remove(panel).unwrap_or_else(|| (url.clone(), false, none));
        let mut go = None;
        ui.key(panel, |ui| {
            ui.row().w_fill().h(37).px(8).gap(4).items_center().children(|ui| {
                for (icon, tip, can, to) in [(icons::BACK, "上一頁", back, "back"), (icons::FORWARD, "下一頁", on, "on"), (if loading { icons::CLOSE } else { icons::RELOAD }, "重新載入", !none, if loading { "stop" } else { "again" })] {
                    if tool_if(ui, icon.at(14.0), tip, false, can).clicked() {
                        go = Some(to);
                    }
                }
                let r = ui.key("address", |ui| {
                    let i = ui.text_input(&mut bar.0).placeholder("輸入網址或搜尋，例如 localhost:5173").small().w_fill();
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
                if none || !there() {
                    return;
                }
                let zoom = self.prefs.web_zoom.get(panel).copied().unwrap_or(1.0);
                let mut to = zoom;
                if tool(ui, icons::MINUS.at(14.0), "縮小網頁", false).clicked() {
                    to = step(zoom, false);
                }
                if ui.button(format_args!("{:.0}%", zoom * 100.0)).ghost().small().tooltip("恢復 100%").clicked() {
                    to = 1.0;
                }
                if tool(ui, icons::ADD.at(14.0), "放大網頁", false).clicked() {
                    to = step(zoom, true);
                }
                if to == 1.0 {
                    self.prefs.web_zoom.remove(panel);
                } else if to != zoom {
                    self.prefs.web_zoom.insert(panel.into(), to);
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
                ui.column().fill().center().children(|ui| drop(ui.text("輸入網址開始瀏覽。").text_size(13).text_color(l.dim)));
            } else {
                self.sheet(ui, panel, Of::Web(&c.url), l);
            }
        });
        self.web_bars.insert(panel.into(), bar);
    }

    /// Who draws a document from here on, whatever is in it: chosen by hand.
    pub fn doc_by(&mut self, id: &str, webkit: bool) {
        self.web.cant.remove(id);
        self.prefs.doc_by.insert(id.into(), webkit);
        let theirs: Vec<String> = self.web.pages.keys().filter(|k| self.doc_of(k).as_deref() == Some(id)).cloned().collect();
        theirs.iter().for_each(|k| self.web.close(k));
    }

    /// A document beside its chat, where the list of them was.
    pub fn doc_here(&mut self, ui: &mut Ui<'_>, panel: &str, id: &str, l: Look) {
        let Some(p) = self.project_of(panel) else { return };
        let project = p.id.clone();
        let title = p.docs.iter().find(|d| d.id == id).map_or("文件".into(), |d| d.title.clone());
        ui.row().w_fill().h(37).px(8).gap(4).items_center().children(|ui| {
            if tool(ui, icons::BACK.at(15.0), "回到素材清單", false).clicked() {
                self.mat.doc = None;
            }
            ui.text(&title).text_size(13).font_semibold().truncate();
            ui.spacer();
            // Told while it is being tried.
            if let Some(p) = self.web.pages.get(&format!("beside:{id}")) {
                let by = light(p.id);
                if ui.button(if by { "Blitz" } else { "WebKit" }).ghost().small().tooltip(if by { "由 Blitz 畫。點一下改用 WebKit" } else { "由 WebKit 畫。點一下改用 Blitz" }).clicked() {
                    self.acts.push(Act::DocBy { id: id.into(), webkit: by });
                }
            }
            if tool(ui, icons::OPEN.at(14.0), "在新視窗打開", false).clicked() {
                self.acts.push(Act::DocWindow { panel: panel.into(), id: id.into() });
            }
            if tool(ui, icons::BROWSER.at(14.0), "用系統瀏覽器打開", false).clicked() {
                self.acts.push(Act::DocOutside { panel: panel.into(), id: id.into() });
            }
            if tool(ui, icons::CLOSE, "關閉素材", false).clicked() {
                self.materials = None;
                self.mat.doc = None;
            }
        });
        ui.column().w_fill().h(1).bg(l.line).children(|_| {});
        let name = format!("beside:{id}");
        ui.key(&name, |ui| self.sheet(ui, &name, Of::Doc { project: &project, id }, l));
    }
}

impl Page {
    fn hand(&mut self, ui: &mut Ui<'_>, web: &Web, r: &Response, scale: f32) {
        let i = ui.input();
        let (pressed, second, shift, ctrl, scroll, side) = (i.pressed, i.secondary, i.shift, i.command, i.scroll, i.scroll_x);
        let Some(q) = i.pointer.map(|q| (q.0 - r.rect().x, q.1 - r.rect().y)) else { return };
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
                self.held = true;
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
        if over && (scroll != 0.0 || side != 0.0) {
            // A step of the wheel's is 40 of the page's.
            say("scroll", 0, json!({ "dx": side / 40.0, "dy": scroll / 40.0 }));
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
            let words = if kind == "leave" { "離開這個網頁？寫到一半的東西可能不會留下來。" } else { text.as_str() };
            ui.scroll().w_fill().max_h(220).children(|ui| drop(ui.text(words).text_size(13.5).selectable()));
            let enter = kind == "prompt" && ui.text_input(answer).small().w_fill().autofocus().submitted();
            ui.row().w_fill().gap(8).justify_end().children(|ui| {
                if kind != "alert" && ui.button("取消").ghost().small().clicked() {
                    done = Some(false);
                }
                if ui.button("好").primary().small().clicked() || enter {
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

    /// A document's bridge is the app's own (DOC_BRIDGE), kept here as it is there.
    #[test]
    fn the_bridge_is_the_apps() {
        let Ok(app) = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ui/src/Layout.tsx")) else { return };
        let theirs = app.split_once("const DOC_BRIDGE = `").unwrap().1.split_once("`;").unwrap().0;
        assert_eq!(include_str!("bin/bridge.html").trim_end(), theirs.replace("\\\\", "\\"));
    }

    use cpui_test::{Harness, Role, Setup};

    const DOC: &str = r#"<!doctype html><title>T</title><style>body{margin:0;font:16px sans-serif}*{box-sizing:border-box}button,input,select,a,p{position:absolute;left:20px;height:30px;width:200px;margin:0}</style>
<button style="top:20px" onclick="recursion.reply({db:i.value+s.value})">送出</button><input id="i" style="top:60px"><select id="s" style="top:100px"><option>一<option>二<option>三</select>
<p style="top:140px">second word</p><button style="top:180px" onclick="document.body.style.background='rgb(0,200,0)'">green</button><button style="top:220px" onclick="recursion.reply(prompt('名字','d'))">ask</button>"#;

    fn state(url: &str, rev: u64) -> Value {
        json!({ "t": "state", "state": {
            "panels": { "p": { "kind": "workspace", "title": "dev" }, "b": { "kind": "browser", "url": url, "from": "p" }, "s": { "kind": "browser", "url": "settings:p" } },
            "sessions": [{ "id": "s", "name": "Recursion", "docs": [{ "id": "d1", "title": "選資料庫", "kind": "html", "author": "claude", "rev": rev, "chat": "p" }],
                "windows": [{ "id": "w", "root": { "panel": "p" } }, { "id": "x", "root": { "panel": "b" } }, { "id": "y", "root": { "panel": "s" } }] }] } })
    }

    /// A window with a document in its chat; none where WebKit's program isn't there to be begun.
    fn window() -> Option<Harness<Window>> {
        if !there() {
            eprintln!("no recursion-web: `cargo build` first");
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
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("{what}: {:?}", h.app.web.pages.iter().map(|(k, p)| (k, &p.url, &p.failed, p.wide, p.size)).collect::<Vec<_>>());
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
        until(&mut h, "drawn", &|w| w.web.pages.get(HERE).is_some_and(|p| p.picture.is_some() && !p.loading));
        assert_eq!(sent(&h, "doc_get").len(), 1);
        std::thread::sleep(Duration::from_millis(200));
        let at = h.only(Role::WebView).rect();
        let on = |x: f32, y: f32| (at.x + x, at.y + y);
        h.click_at(on(60.0, 75.0));
        until(&mut h, "the keyboard", &|w| w.web.pages[HERE].focused);
        std::thread::sleep(Duration::from_millis(200));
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
        std::thread::sleep(Duration::from_millis(100));
        h.click_at(on(60.0, 35.0));
        until(&mut h, "an answer", &|w| w.sent.borrow().iter().any(|m| m["t"] == "doc_action"));
        assert_eq!(sent(&h, "doc_action")[0], json!({ "t": "doc_action", "session": "s", "doc": "d1", "action": "reply", "data": "{\n  \"db\": \"a注音二\"\n}" }));
        // Its script asks, and goes on with the answer.
        h.click_at(on(60.0, 235.0));
        until(&mut h, "a question", &|w| w.web.pages[HERE].asks.is_some());
        h.frame();
        look_at(&h, "web-asks");
        h.type_text("!");
        h.click(Role::Button, "好");
        until(&mut h, "its answer", &|w| w.sent.borrow().iter().filter(|m| m["t"] == "doc_action").count() == 2);
        let said = sent(&h, "doc_action")[1]["data"].as_str().unwrap().to_string();
        assert!(["d!", "!d"].contains(&said.as_str()), "{said}");
        // Words of it are quoted in the chat.
        h.click_at(on(30.0, 150.0));
        h.click_at(on(30.0, 150.0));
        h.secondary_click_at(on(30.0, 150.0));
        until(&mut h, "words picked", &|w| w.web.pages[HERE].pick.is_some());
        std::thread::sleep(Duration::from_millis(150));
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
        h.frame();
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
    fn a_plain_document_is_drawn_by_blitz_and_answered() {
        if light_program().is_none() {
            return eprintln!("no recursion-doc: `cargo build` in it first");
        }
        let Some(mut h) = window() else { return };
        const HERE: &str = "beside:d1";
        h.app.acts.push(Act::Doc { panel: "p".into(), id: "d1".into() });
        let asked = |h: &mut Harness<Window>, n: usize| until(h, "asked for", &|w| w.sent.borrow().iter().filter(|m| m["t"] == "doc_get").count() == n);
        asked(&mut h, 1);
        h.app.model.apply(json!({ "t": "doc", "session": "s", "doc": "d1", "html": PLAIN }));
        let t = Instant::now();
        until(&mut h, "drawn", &|w| w.web.pages.get(HERE).is_some_and(|p| p.picture.is_some()));
        eprintln!("first picture after {} ms", t.elapsed().as_millis());
        assert!(h.app.web.engine.is_none() && light(h.app.web.pages[HERE].id));
        until(&mut h, "its timer", &|w| w.web.pages[HERE].title == "later");
        let rest = |h: &mut Harness<Window>| {
            for _ in 0..30 {
                h.frame();
                std::thread::sleep(Duration::from_millis(5));
            }
        };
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
        // What breaks in it once it is used is told, and it stays.
        h.click_at(on(60.0, 385.0));
        rest(&mut h);
        assert!(h.app.web.pages[HERE].id % 2 == 1);
        h.scroll_at(on(200.0, 400.0), 0.0, 400.0);
        rest(&mut h);
        look_at(&h, "doc-blitz-scrolled");
        // By WebKit, as chosen by hand; and back.
        h.click(Role::Button, "Blitz");
        until(&mut h, "WebKit's", &|w| w.web.engine.is_some() && w.web.light.is_none() && w.web.pages.get(HERE).is_some_and(|p| p.picture.is_some()));
        h.click(Role::Button, "WebKit");
        until(&mut h, "Blitz's", &|w| w.web.light.is_some() && w.web.engine.is_none() && w.web.pages.get(HERE).is_some_and(|p| p.picture.is_some()));
        // One it can't do goes to WebKit by itself; so does what it was drawing when it ends.
        h.app.model.apply(state("", 2));
        asked(&mut h, 2);
        h.app.model.apply(json!({ "t": "doc", "session": "s", "doc": "d1", "html": "<body style='background:rgb(0,0,200)'><script>new Nope()</script>" }));
        until(&mut h, "given to WebKit", &|w| w.web.engine.is_some() && dot(w, HERE, 100, 300) == [0, 0, 200]);
        h.app.model.apply(state("", 3));
        asked(&mut h, 3);
        h.app.model.apply(json!({ "t": "doc", "session": "s", "doc": "d1", "html": "<body style='background:rgb(0,200,0)'>" }));
        until(&mut h, "Blitz's again", &|w| w.web.light.is_some() && dot(w, HERE, 100, 300) == [0, 200, 0]);
        let _ = h.app.web.light.as_mut().unwrap().child.kill();
        until(&mut h, "WebKit after it ended", &|w| w.web.light.is_none() && w.web.engine.is_some() && dot(w, HERE, 100, 300) == [0, 200, 0]);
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
            ("<select><option>a</select>", false),
            ("<style>label:has(input:checked) { color: red }</style>", false),
        ] {
            assert_eq!(plain(html), is, "{html}");
        }
    }

    /// As Google's pages: one fades into the next, which WebKit can't do without the graphics card
    /// (its process ends).
    #[test]
    fn a_page_that_fades_into_the_next_stays() {
        let Some(mut h) = window() else { return };
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let root = format!("http://{}/", server.local_addr().unwrap());
        std::thread::spawn(move || {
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
        let Some(mut h) = window() else { return };
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let root = format!("http://{}", server.local_addr().unwrap());
        std::thread::spawn(move || {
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
        until(&mut h, "larger", &|w| w.web.pages["b"].zoom > 1.0);
        // Out of sight it stands still, and is as it was when looked at again.
        h.app.open("p");
        h.frame();
        assert!(!h.app.web.pages["b"].shown && h.app.web.runs());
        // Asleep before long, its process gone; seen again it is where it was.
        let engine = h.app.web.engine.as_ref().unwrap().child.id();
        let alive = move || std::fs::read_to_string(format!("/proc/{engine}/task/{engine}/children")).unwrap().split_whitespace().filter(|p| std::fs::read_to_string(format!("/proc/{p}/comm")).is_ok_and(|c| c.starts_with("WebKitWeb"))).count();
        assert_eq!(alive(), 1);
        until(&mut h, "asleep", &|_| alive() == 0);
        h.app.open("b");
        h.frame();
        assert!(h.app.web.pages["b"].shown && dot(&h.app, "b", 300, 100) == [0, 200, 0], "its picture at once");
        until(&mut h, "awake", &|w| alive() == 1 && w.web.pages["b"].on && !w.web.pages["b"].loading);
        for _ in 0..60 {
            h.frame();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(dot(&h.app, "b", 300, 100), [0, 200, 0]);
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

    #[test]
    fn a_page_that_ends_can_be_begun_again() {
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
        let _ = h.app.web.engine.as_mut().unwrap().child.kill();
        until(&mut h, "ended", &|w| w.web.pages["b"].failed.is_some());
        h.frame();
        h.click(Role::Button, "重新載入");
        until(&mut h, "again", &|w| w.web.pages.get("b").is_some_and(|p| p.picture.is_some() && p.failed.is_none()));
    }
}
