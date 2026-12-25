//! Pages in the window: a document an agent wrote, a browser's. WebKit draws them in a process of its
//! own (src/bin/recursion-web.rs), begun with the first page and ended with the last; here its
//! pictures are shown, and the hand and the keyboard passed on to it.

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

/// How long a board's page is kept out of sight: one made ready and not opened, one shut.
const SOON: Duration = Duration::from_secs(30);
const AFTER: Duration = Duration::from_secs(180);

/// The program that draws them, beside this one.
fn program() -> Option<&'static PathBuf> {
    static AT: std::sync::LazyLock<Option<PathBuf>> = std::sync::LazyLock::new(|| {
        let me = std::env::current_exe().ok()?;
        // A test is a folder further down.
        me.ancestors().skip(1).take(2).map(|d| d.join("recursion-web")).find(|p| p.is_file())
    });
    AT.as_ref()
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
    fn begin(home: &Path, waker: Waker) -> std::io::Result<Engine> {
        use std::process::{Command, Stdio};
        let at = program().ok_or(std::io::ErrorKind::NotFound)?;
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
    /// It keeps something still: not to be let go of. And how it was last told it looks.
    busy: bool,
    host: Value,
    /// Out of sight, it is kept until then.
    until: Option<Instant>,
    /// What the other button was pressed on in a document: words, or a picture.
    pick: Option<(String, bool)>,
    held: bool,
    was: Option<(f32, f32)>,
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
    engine: Option<Engine>,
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
        let gone: Vec<String> = self.pages.keys().filter(|k| !k.starts_with("beside:") && !is(k.strip_prefix("board:").unwrap_or(k))).cloned().collect();
        gone.iter().for_each(|k| self.close(k));
    }

    fn close(&mut self, key: &str) {
        if let (Some(p), Some(e)) = (self.pages.remove(key), &self.engine) {
            e.tell(json!({ "t": "close", "id": p.id }));
        }
    }

    fn tell(&self, id: u64, mut m: Value) {
        m["id"] = id.into();
        if let Some(e) = &self.engine {
            e.tell(m);
        }
    }

    /// Something for a page's own script.
    pub fn say(&self, name: &str, what: Value) {
        if let Some(p) = self.pages.get(name) {
            self.tell(p.id, json!({ "t": "say", "what": what }));
        }
    }

    /// Whether pages are being drawn at all.
    #[cfg(test)]
    pub fn runs(&self) -> bool {
        self.engine.is_some()
    }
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
pub enum Of<'a> {
    /// A chat's whiteboard.
    Board,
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
        let Some(e) = &self.web.engine else { return };
        let all: Vec<_> = e.from.try_iter().collect();
        let mut boards = Vec::new();
        for (m, bytes) in all {
            if m["t"] == "end" {
                // It can be begun anew by the button of each page.
                self.web.engine = None;
                for p in self.web.pages.values_mut() {
                    p.failed = Some("畫網頁的程式停了".into());
                }
                return;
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
                        "board" if what["what"] == "busy" => p.busy = what["busy"] == true,
                        "board" => boards.push((name.clone(), what.clone())),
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
        for (name, m) in boards {
            self.board_said(ui, &name, &m);
        }
    }

    /// Once all is drawn: a page out of sight stands still, and one that was beside a chat is let go.
    pub fn web_rest(&mut self, ui: &mut Ui<'_>) {
        let mut gone = Vec::new();
        for (key, p) in &mut self.web.pages {
            let seen = std::mem::take(&mut p.seen);
            let shut = key.strip_prefix("board:").is_some_and(|b| !self.boards.contains(b));
            if !seen && p.busy && p.failed.is_none() {
                // What was drawn last is still being kept.
                continue;
            }
            if seen {
                p.until = None;
            } else if shut && p.failed.is_none() {
                // Its last picture is there at once when it is opened again.
                let until = *p.until.get_or_insert_with(|| Instant::now() + AFTER);
                let left = until.saturating_duration_since(Instant::now());
                if !left.is_zero() {
                    ui.request_repaint_after(left);
                    // One being made ready is drawn first.
                    if p.shown && p.picture.is_none() && !p.fresh {
                        continue;
                    }
                }
                if left.is_zero() {
                    gone.push(key.clone());
                    continue;
                }
            } else if !seen && shut {
                gone.push(key.clone());
                continue;
            }
            if !seen && key.starts_with("beside:") {
                gone.push(key.clone());
            } else if seen != p.shown {
                p.shown = seen;
                if let Some(e) = &self.web.engine {
                    e.tell(json!({ "t": "show", "id": p.id, "on": seen }));
                }
            }
        }
        gone.iter().for_each(|k| self.web.close(k));
        if self.web.pages.is_empty() {
            self.web.engine = None;
        }
        let shown: HashSet<&str> = self.web.pages.keys().map(|k| k.rsplit(':').next().unwrap_or(k)).collect();
        let open: HashSet<&str> = self.model.projects.iter().flat_map(|p| &p.chats).filter_map(|c| c.doc()).collect();
        let beside = self.mat.doc.as_ref().filter(|_| self.materials.is_some());
        self.web.docs.retain(|id, _| beside == Some(id) || shown.contains(id.as_str()) || open.contains(id.as_str()));
    }

    /// The program that draws pages runs, or what went wrong is said on the page.
    fn web_begun(&mut self, ui: &Ui<'_>, name: &str) -> bool {
        if self.web.engine.is_none() {
            match Engine::begin(&self.home, ui.waker()) {
                Ok(e) => self.web.engine = Some(e),
                Err(e) => {
                    self.web.pages.entry(name.into()).or_default().failed = Some(format!("打不開畫網頁的程式：{e}"));
                    return false;
                }
            }
            // Those there were are gone with the last.
            self.web.pages.retain(|_, p| p.failed.is_some());
        }
        true
    }

    /// The page of a board, begun if there is none; out of sight it is kept for a while.
    pub fn board_page(&mut self, ui: &mut Ui<'_>, name: &str, (w, h): (f32, f32)) {
        if let Some(p) = self.web.pages.get_mut(name) {
            if let Some(t) = &mut p.until {
                *t = (*t).max(Instant::now() + SOON);
            }
            return;
        }
        let scale = ui.scale_factor();
        let size = ((w * scale).round() as i32, (h * scale).round() as i32, scale);
        if size.0 < 16 || size.1 < 16 || !self.web_begun(ui, name) {
            return;
        }
        let host = self.board_host(ui, name);
        self.web.next += 1;
        let id = self.web.next;
        self.web.tell(id, json!({ "t": "open", "w": size.0, "h": size.1, "scale": scale, "board": true, "host": host }));
        self.web.pages.insert(name.into(), Page { id, rev: 1, size, shown: true, loading: true, zoom: 1.0, host, until: Some(Instant::now() + SOON), ..Default::default() });
    }

    /// The page, in all of its place.
    pub fn sheet(&mut self, ui: &mut Ui<'_>, name: &str, of: Of<'_>, l: Look) {
        let note = |ui: &mut Ui<'_>, text: &str, again: bool| {
            let mut yes = false;
            ui.column().fill().center().gap(10).px(20).children(|ui| {
                ui.text(text).text_size(13).text_color(l.dim);
                yes = again && ui.button("重新載入").small().clicked();
            });
            yes
        };
        if !there() {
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
            Of::Board => (None, 1),
        };
        let scale = ui.scale_factor();
        let zoom = self.prefs.web_zoom.get(name).copied().unwrap_or(1.0);
        if let Some(p) = self.web.pages.get_mut(name).filter(|p| p.fresh) {
            p.fresh = false;
            p.picture = Bitmap::from_rgba(p.wide.0, p.wide.1, p.px.as_slice());
        }
        let picture = self.web.pages.get(name).and_then(|p| p.picture.clone());
        let label = self.web.pages.get(name).map(|p| p.title.clone()).filter(|t| !t.is_empty()).unwrap_or("網頁".into());
        let l_line = l.line_strong;
        let mut area: Option<Response> = None;
        let caret = self.web.pages.get(name).and_then(|p| p.was).unwrap_or((20.0, 20.0));
        // The window's own ground until there is something to see.
        let paper = if matches!(of, Of::Board) { crate::board::paper(ui) } else if picture.is_some() { cpui::Color::hex(0xffffff) } else { ui.theme().background };
        ui.stack().fill().bg(paper).overflow_hidden().children(|ui| {
            if let Some(b) = &picture {
                let (w, h) = b.size();
                ui.column().fill().overflow_hidden().children(|ui| drop(ui.image(b).size(w as f32 / scale, h as f32 / scale)));
            }
            area = Some(ui.canvas(Sizing::FILL, Sizing::FILL).aria_role(cpui::accesskit::Role::WebView).aria_label(&label).ime().keys(&crate::term::KEYS).track_pointer().paint(|p| {
                let Some(ime) = p.ime() else { return };
                // Where its caret is isn't known here: where it was clicked.
                let (x, y) = caret;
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
        if matches!(of, Of::Board) {
            self.board_page(ui, name, (at.w, at.h));
        }
        if !self.web_begun(ui, name) {
            return;
        }
        let web = &mut self.web;
        let new = !matches!(of, Of::Board) && web.pages.get(name).is_none_or(|p| p.rev != rev && what.is_some());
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
                p.id = web.next;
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
        if p.until.take().is_some() && p.picture.is_some() {
            // Drawn on elsewhere since, perhaps.
            web.tell(p.id, json!({ "t": "say", "what": { "type": "again" } }));
        }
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
        if r.focused() && p.asks.is_none() {
            p.typing(ui, web);
            self.in_term = true;
        }
        if matches!(of, Of::Board) {
            let host = self.board_host(ui, name);
            if p.host != host && !p.loading {
                p.host = host.clone();
                self.web.tell(p.id, json!({ "t": "say", "what": { "type": "host", "host": host } }));
            }
        } else {
            self.page_menu(ui, &r, &mut p, of);
        }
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
                Of::Board => {}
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
            if ui.menu_item("重新載入").icon(icons::RELOAD).clicked() {
                match of {
                    // Its page is around the document, which is no address to load again.
                    Of::Doc { .. } => p.rev = 0,
                    _ => self.web.tell(p.id, json!({ "t": "go", "to": "again" })),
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
                            web.tell(self.id, json!({ "t": "text", "text": text }));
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
        h.app.open("b");
        h.frame();
        assert!(h.app.web.pages["b"].shown);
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

    /// Answers what boards ask, as the daemon does (crates/recursiond/src/canvas.rs).
    struct Kept {
        rev: u64,
        items: Value,
        png: String,
        read: usize,
    }

    impl Kept {
        fn answer(&mut self, h: &mut Harness<Window>) {
            let new: Vec<Value> = h.app.sent.borrow()[self.read..].to_vec();
            self.read += new.len();
            for m in new.iter().filter(|m| m["t"] == "canvas" && m["error"].is_null()) {
                let data = match &m["save"] {
                    Value::Null => json!({ "items": self.items, "rev": self.rev }),
                    s if s["rev"] != self.rev => json!({ "error": "Canvas changed elsewhere. Copy your JSON before reopening." }),
                    s => {
                        (self.rev, self.items, self.png) = (self.rev + 1, s["items"].clone(), s["png"].as_str().unwrap_or_default().into());
                        json!({ "rev": self.rev })
                    }
                };
                h.app.model.apply(json!({ "t": "canvas", "request": m["request"], "data": data }));
            }
        }

        fn until(&mut self, h: &mut Harness<Window>, what: &str, f: &dyn Fn(&Kept, &Window) -> bool) {
            for _ in 0..1500 {
                h.frame();
                self.answer(h);
                if f(self, &h.app) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            panic!("{what}: rev {} {}, busy {:?}", self.rev, self.items, h.app.web.pages.values().map(|p| (p.busy, p.loading, p.size)).collect::<Vec<_>>());
        }
    }

    #[test]
    fn a_whiteboard_is_drawn_on_kept_and_sent() {
        let Some(mut h) = window() else { return };
        const HERE: &str = "board:p";
        let mut kept = Kept { rev: 3, items: json!([{ "id": "a", "kind": "box", "x": 0, "y": 0, "w": 160, "h": 80, "text": "開始", "color": "#2563eb" }]), png: String::new(), read: 0 };
        h.click(Role::Button, "白板");
        kept.until(&mut h, "loaded", &|_, w| w.web.pages.get(HERE).is_some_and(|p| p.picture.is_some() && !p.loading && !p.host.is_null()));
        for _ in 0..80 {
            h.frame();
            kept.answer(&mut h);
            std::thread::sleep(Duration::from_millis(5));
        }
        look_at(&h, "board");
        assert_eq!(kept.rev, 3);
        // A box by hand: its tool, then from corner to corner.
        h.click_at((581.0, 119.0));
        h.press_at((400.0, 350.0));
        h.move_to((440.0, 390.0));
        h.move_to((480.0, 420.0));
        h.release_at((480.0, 420.0));
        kept.until(&mut h, "a box", &|k, w| k.rev > 3 && !w.web.pages[HERE].busy);
        look_at(&h, "board-box");
        assert_eq!(kept.items.as_array().unwrap().len(), 2, "{}", kept.items);
        assert!(kept.png.starts_with("iVBOR"), "{:.20}", kept.png);
        // Taken back, by the key.
        let rev = kept.rev;
        h.shortcut(cpui::Shortcut::command('z'));
        kept.until(&mut h, "undone", &|k, w| k.rev > rev && !w.web.pages[HERE].busy);
        assert_eq!(kept.items.as_array().unwrap().len(), 1);
        // Sent to all.
        h.click_at((1004.0, 74.0));
        kept.until(&mut h, "sent", &|_, w| w.sent.borrow().iter().any(|m| m["t"] == "ws_send"));
        assert_eq!(sent(&h, "ws_send"), [json!({ "t": "ws_send", "panel": "p", "text": "請用 canvas_read 查看這個聊天目前的白板。" })]);
        // Its picture for the box.
        h.click_at((827.0, 74.0));
        kept.until(&mut h, "a picture", &|_, w| w.sent.borrow().iter().any(|m| m["t"] == "image_paste"));
        assert!(sent(&h, "image_paste")[0]["data"].as_str().unwrap().starts_with("iVBOR"));
        // Drawn on by an agent: kept with its ticket, then shown.
        let rev = kept.rev;
        let draw = |rev: u64, ticket: &str| json!({ "t": "canvas_draw", "ticket": ticket, "panel": "p", "rev": rev, "alias": "claude", "items": [{ "id": "z", "kind": "box", "x": 0, "y": 0, "w": 160, "h": 80, "text": "Agent", "color": "#16a34a" }] });
        h.app.model.apply(draw(rev, "t1"));
        kept.until(&mut h, "drawn on", &|k, _| k.rev > rev);
        assert_eq!(kept.items.as_array().unwrap().len(), 2);
        assert!(sent(&h, "canvas").iter().any(|m| m["ticket"] == "t1" && m["save"]["rev"] == rev));
        // From an older board: refused.
        h.app.model.apply(draw(rev, "t2"));
        kept.until(&mut h, "refused", &|_, w| w.sent.borrow().iter().any(|m| m["ticket"] == "t2" && m["error"].is_string()));
        // Changed elsewhere: this one's drawing goes over it, once, and that is said.
        kept.rev += 5;
        let rev = kept.rev;
        for _ in 0..60 {
            h.frame();
            std::thread::sleep(Duration::from_millis(5));
        }
        look_at(&h, "board-drawn");
        h.click_at((581.0, 119.0));
        h.press_at((340.0, 420.0));
        h.move_to((380.0, 440.0));
        h.release_at((420.0, 480.0));
        kept.until(&mut h, "over it", &|k, w| k.rev == rev + 1 && !w.web.pages[HERE].busy);
        assert_eq!(kept.items.as_array().unwrap().len(), 3);
        // Moved by its handle, sized from its corner, over the whole window and back.
        let at = h.get(Role::Image, "拖動白板").rect();
        h.drag_at((at.x + 100.0, at.y + 8.0), (at.x + 60.0, at.y + 38.0));
        assert_eq!(h.app.prefs.boards["p"], [268.0, 70.0, 760.0, 480.0]);
        h.drag_at((1024.0, 546.0), (904.0, 486.0));
        assert_eq!(h.app.prefs.boards["p"], [268.0, 70.0, 640.0, 420.0]);
        kept.until(&mut h, "its size", &|_, w| w.web.pages[HERE].wide.0 == 1280);
        for _ in 0..60 {
            h.frame();
            std::thread::sleep(Duration::from_millis(5));
        }
        look_at(&h, "board-moved");
        h.double_click(Role::Image, "拖動白板");
        assert!(h.app.board_full);
        kept.until(&mut h, "whole", &|_, w| w.web.pages[HERE].wide.0 == 2200);
        for _ in 0..60 {
            h.frame();
            std::thread::sleep(Duration::from_millis(5));
        }
        look_at(&h, "board-full");
        // Its own keys: once the hand has been on it.
        h.click_at((800.0, 500.0));
        h.key(Key::Escape);
        kept.until(&mut h, "small again", &|_, w| !w.board_full);
        // Shut right after a stroke: let go of only once that is kept.
        let (rev, many) = (kept.rev, kept.items.as_array().unwrap().len());
        kept.until(&mut h, "its size", &|_, w| w.web.pages[HERE].wide.0 == 1280);
        h.shortcut(cpui::Shortcut::command('z'));
        kept.until(&mut h, "at work", &|k, w| w.web.pages[HERE].busy || k.rev > rev);
        h.click(Role::Button, "關閉白板");
        kept.until(&mut h, "kept", &|_, w| !w.web.pages[HERE].busy && !w.web.pages[HERE].shown);
        assert_eq!((kept.rev, kept.items.as_array().unwrap().len()), (rev + 1, many - 1));
        // Opened again: there at once, and what was drawn elsewhere since comes.
        kept.rev += 1;
        kept.items = json!([{ "id": "n", "kind": "box", "x": 0, "y": 0, "w": 400, "h": 200, "text": "", "color": "#ff0000" }]);
        h.click(Role::Button, "白板");
        h.frame();
        assert!(h.app.web.pages[HERE].picture.is_some() && !h.app.web.pages[HERE].loading);
        kept.until(&mut h, "the new one", &|_, w| dot(w, HERE, 320, 210) == [255, 230, 230]);
        look_at(&h, "board-again");
        // Shut for good.
        h.click(Role::Button, "關閉白板");
        h.frame();
        assert!(h.app.web.runs());
        h.app.web.pages.get_mut(HERE).unwrap().until = Some(Instant::now());
        h.frame();
        h.frame();
        assert!(!h.app.web.runs());
    }

    /// Black, blank and half drawn pages were seen while one opened.
    #[test]
    fn a_board_is_seen_only_once_it_is_drawn() {
        let Some(mut h) = window() else { return };
        const HERE: &str = "board:p";
        let mut kept = Kept { rev: 0, items: json!([]), png: String::new(), read: 0 };
        // Made ready as the hand comes near.
        let began = Instant::now();
        h.hover(Role::Button, "白板");
        h.frame();
        assert!(h.app.web.pages.contains_key(HERE) && !h.app.boards.contains("p"));
        kept.until(&mut h, "ready", &|_, w| w.web.pages[HERE].fresh);
        eprintln!("a board is ready in {:?}", began.elapsed());
        h.click(Role::Button, "白板");
        h.frame();
        assert!(h.app.web.pages[HERE].picture.is_some());
        // Whatever is seen of it, now and over the whole window, is its own ground at its edges.
        for full in [false, true, false] {
            h.app.board_full = full;
            for _ in 0..80 {
                h.frame();
                kept.answer(&mut h);
                let p = &h.app.web.pages[HERE];
                let n = p.px.len();
                assert_eq!([&p.px[..3], &p.px[n - 4..n - 1]], [[252, 252, 255]; 2], "{:?}", p.wide);
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        // Not opened, it isn't kept for long.
        h.app.boards.clear();
        h.frame();
        h.app.web.pages.get_mut(HERE).unwrap().until = Some(Instant::now());
        h.hover(Role::Button, "素材：討論串、文件、任務、投票");
        h.frame();
        assert!(!h.app.web.runs());
    }

    #[test]
    fn a_drawing_is_asked_of_one_agent_with_the_board_open() {
        let Some(mut h) = window() else { return };
        let draft = |text: &str| crate::view::Draft { text: text.into(), spells: vec![crate::model::Spell { name: "draw".into(), ..Default::default() }], ..Default::default() };
        h.app.drafts.insert("p".into(), draft("@claude "));
        h.frame();
        h.click(Role::Button, "送出");
        assert!(sent(&h, "ws_send").is_empty() && !h.app.boards.contains("p"));
        h.app.drafts.insert("p".into(), draft("登入流程"));
        h.frame();
        h.click(Role::Button, "送出");
        h.frame();
        assert_eq!(sent(&h, "ws_send")[0]["text"], "@claude 登入流程");
        assert!(h.app.boards.contains("p"));
    }

    /// Drawn on by hand and by an agent, with a daemon of its own (and a stand-in for the agent).
    #[test]
    #[ignore = "needs a daemon"]
    fn boards_for_real() {
        let home = std::env::var("JOIN").unwrap();
        assert!(home.contains("scratch"), "never one in use");
        let p = std::env::var("PANEL").unwrap();
        let here = format!("board:{p}");
        let theme = crate::look::theme(crate::look::palette("default-dark").unwrap());
        let mut h = Harness::with(Setup::new().size(1100, 700).scale(2.0).fonts(cpui_test::fonts()).theme(theme), Window::new(home.clone().into(), true));
        let kept = || -> Value { std::fs::read_dir(Path::new(&home).join("canvases")).into_iter().flatten().flatten().find_map(|f| serde_json::from_slice(&std::fs::read(f.path()).ok()?).ok()).unwrap_or_default() };
        until(&mut h, "projects", &|w| w.open.is_some());
        h.app.open(&p);
        until(&mut h, "chat open", &|w| w.model.chats.contains_key(&p));
        h.app.boards.insert(p.clone());
        until(&mut h, "board", &|w| w.web.pages.get(&here).is_some_and(|b| b.picture.is_some() && !b.host.is_null()));
        let later = |h: &mut Harness<Window>| {
            for _ in 0..100 {
                h.frame();
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        later(&mut h);
        h.click_at((581.0, 119.0));
        h.press_at((400.0, 350.0));
        h.move_to((440.0, 390.0));
        h.release_at((480.0, 420.0));
        until(&mut h, "kept", &|_| kept()["items"].as_array().is_some_and(|i| i.len() == 1));
        later(&mut h);
        let spell = crate::model::Spell { name: "draw".into(), ..Default::default() };
        h.app.drafts.insert(p.clone(), crate::view::Draft { text: "登入流程".into(), spells: vec![spell], ..Default::default() });
        h.frame();
        h.click(Role::Button, "送出");
        until(&mut h, "drawn on", &|w| w.model.chats[&p].messages.iter().any(|m| m.text.contains("DREW")));
        let said = h.app.model.chats[&p].messages.iter().find(|m| m.text.contains("DREW")).unwrap().text.clone();
        assert!(said.contains("Saved 3 editable objects"), "{said}");
        assert_eq!(kept()["items"].as_array().unwrap().len(), 4);
        later(&mut h);
        look_at(&h, "board-real");
    }
}
