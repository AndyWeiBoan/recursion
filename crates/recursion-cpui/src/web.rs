//! Documents in the window: what an agent wrote, drawn by Blitz (../recursion-doc) in a process of its
//! own, begun with the first and ended with the last. Here its pictures are shown, and the hand and
//! the keyboard passed on. Pages of the net are the system's browser's, and what Blitz can't draw of
//! a document is a press away there.

use crate::icons;
use crate::look::{look, tool, Look};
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

/// The program that draws them: beside this one, or where its own code is built.
fn program() -> Option<&'static PathBuf> {
    static AT: std::sync::LazyLock<Option<PathBuf>> = std::sync::LazyLock::new(|| {
        let me = std::env::current_exe().ok()?;
        let dev = Path::new(env!("CARGO_MANIFEST_DIR")).join("../recursion-doc/target/debug/recursion-doc");
        me.ancestors().skip(1).take(2).map(|d| d.join("recursion-doc")).chain(cfg!(debug_assertions).then_some(dev)).find(|p| p.is_file())
    });
    AT.as_ref()
}

/// Whether a document has nothing in it that is known not to be drawn here: the net, another page
/// or a drawing in it, a question its script waits for, a file to save, `:has()` in its styles.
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
        && !has(&[":has(", "<canvas", "getcontext(", "<iframe", "<video", "<audio", "<select multiple", "<object", "<embed", "new worker(", "createobjecturl", "new blob(", "dispatchevent(", "observer(", "domparser", "createrange(", "showpopover", " popover", " download", ".download", "intl.", "tolocaledatestring", "tolocaletimestring", "indexeddb", "contenteditable", "designmode", "type=\"range", "type=\"date", "type=\"color", "type=\"file", "type=range", "type=date", "type=color", "type=file"])
}

/// Whether documents can be shown here at all.
pub fn there() -> bool {
    program().is_some()
}

struct Engine {
    child: std::process::Child,
    to: Sender<String>,
    from: Receiver<(Value, Vec<u8>)>,
}

impl Engine {
    fn begin(waker: Waker) -> std::io::Result<Engine> {
        use std::process::{Command, Stdio};
        let at = program().ok_or(std::io::ErrorKind::NotFound)?;
        let mut child = Command::new(at).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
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
        // It holds nothing but what it draws.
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
    /// The document's edition it shows.
    rev: u64,
    /// The size and scale asked for, and when.
    size: (i32, i32, f32),
    asked: Option<Instant>,
    /// Its picture, as much of it as came.
    px: Vec<u8>,
    wide: (u32, u32),
    fresh: bool,
    picture: Option<Bitmap>,
    title: String,
    /// It can't be drawn at all; some of it isn't.
    failed: bool,
    lacks: bool,
    /// What the pointer is over: a link, or text.
    over: String,
    options: Option<Options>,
    /// What its script tells (`alert`).
    asks: Option<String>,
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
        if let Some(e) = &self.engine {
            e.tell(m);
        }
    }

    /// Whether pages are being drawn at all.
    #[cfg(test)]
    pub fn runs(&self) -> bool {
        self.engine.is_some()
    }
}

/// An address of the net's.
pub fn on_net(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://")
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
            if let Some(d) = self.web.docs.get_mut(&id) {
                (d.gone, d.html) = (html.is_none(), html);
            }
        }
    }

    /// What the pages said since the last frame.
    pub fn web_news(&mut self, ui: &mut Ui<'_>) {
        let all: Vec<_> = self.web.engine.iter().flat_map(|e| e.from.try_iter()).collect();
        for (m, bytes) in all {
            if m["t"] == "end" {
                // It can be begun anew by the button of each page.
                self.web.engine = None;
                self.web.pages.values_mut().for_each(|p| p.failed = true);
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
                "info" => p.title = text("title"),
                "cant" => p.failed = true,
                "hurt" => p.lacks = true,
                "field" => {
                    let n = |k: &str| m[k].as_f64().unwrap_or(0.0) as f32;
                    p.field = m["h"].is_number().then(|| Rect::new(n("x"), n("y"), n("w"), n("h")));
                }
                "over" => p.over = text("what"),
                "asks" => p.asks = Some(text("text")),
                "options" => {
                    let n = |k: &str| m[k].as_f64().unwrap_or(0.0) as f32 / p.size.2;
                    let all = m["all"].as_array().into_iter().flatten().map(|o| (o["name"].as_str().unwrap_or_default().into(), o["group"] == true, o["on"] == true, o["now"] == true)).collect();
                    p.options = Some(Options { at: Rect::new(n("x"), n("y"), n("w"), n("h")), all });
                }
                "link" => {
                    let url = text("url");
                    if on_net(&url) {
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

    /// Once all is drawn: a page out of sight stands still, and one that was beside a chat is let go.
    pub fn web_rest(&mut self) {
        let mut gone = Vec::new();
        for (key, p) in &mut self.web.pages {
            let seen = std::mem::take(&mut p.seen);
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

    /// The document, in all of its place; over it, if some of it can't be drawn here, where it can.
    fn sheet(&mut self, ui: &mut Ui<'_>, name: &str, panel: &str, project: &str, id: &str, l: Look) {
        let doc = self.model.projects.iter().find(|p| p.id == project).and_then(|p| p.docs.iter().find(|d| d.id == id));
        let rev = doc.map_or(1, |d| d.rev.max(1));
        let pic = doc.is_some_and(|d| d.kind == "diagram");
        // Another edition may do better.
        if self.web.pages.get(name).is_some_and(|p| p.failed && p.rev != rev) {
            self.web.close(name);
        }
        let failed = self.web.pages.get(name).is_some_and(|p| p.failed);
        if failed || !there() {
            if let Some(p) = self.web.pages.get_mut(name) {
                p.seen = true;
            }
            ui.column().fill().center().gap(12).px(20).children(|ui| {
                ui.text(tr!("這份文件在這裡畫不出來。")).text_size(13).text_color(l.dim);
                ui.row().gap(8).children(|ui| {
                    if ui.button(tr!("用瀏覽器打開")).small().primary().clicked() {
                        self.acts.push(Act::DocOutside { panel: panel.into(), id: id.into() });
                    }
                    if failed && ui.button(tr!("再試一次")).small().ghost().clicked() {
                        self.web.close(name);
                    }
                });
            });
            return;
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
        let what = t.filter(|_| there != Some(rev)).and_then(|t| t.html.clone());
        if what.is_none() && there.is_none() {
            ui.column().fill().center().children(|ui| drop(ui.spinner()));
            return;
        }
        let what = what.map(|h| if pic { format!("<!doctype html><style>body{{margin:16px}}svg{{max-width:100%;height:auto}}</style>{h}") } else { h });
        if self.web.pages.get(name).is_some_and(|p| p.lacks) {
            ui.row().w_fill().px(12).py(6).gap(10).items_center().bg(l.raised).children(|ui| {
                ui.text(tr!("這份文件有些部分在這裡畫不出來。")).text_size(12.5).text_color(l.dim).truncate();
                ui.spacer();
                if ui.button(tr!("用瀏覽器打開")).small().ghost().clicked() {
                    self.acts.push(Act::DocOutside { panel: panel.into(), id: id.into() });
                }
            });
            ui.column().w_fill().h(1).bg(l.line).children(|_| {});
        }
        let scale = ui.scale_factor();
        if let Some(p) = self.web.pages.get_mut(name).filter(|p| p.fresh) {
            p.fresh = false;
            p.picture = Bitmap::from_rgba(p.wide.0, p.wide.1, p.px.as_slice());
        }
        let picture = self.web.pages.get(name).and_then(|p| p.picture.clone());
        let label = self.web.pages.get(name).map(|p| p.title.clone()).filter(|t| !t.is_empty()).unwrap_or(tr!("文件").into());
        let making = std::cell::RefCell::new(String::new());
        let mut area: Option<Response> = None;
        // Blitz says where it is written in, and draws what is being made there itself.
        let caret = self.web.pages.get(name).and_then(|p| p.field.map(|f| (f.x + 2.0, f.y + f.h / 2.0)).or(p.was)).unwrap_or((20.0, 20.0));
        // The window's own ground until there is something to see.
        let paper = if picture.is_some() { cpui::Color::hex(0xffffff) } else { ui.theme().background };
        ui.key("page", |ui| ui.stack().fill().bg(paper).overflow_hidden().children(|ui| {
            if let Some(b) = &picture {
                let (w, h) = b.size();
                ui.column().fill().overflow_hidden().children(|ui| drop(ui.image(b).size(w as f32 / scale, h as f32 / scale)));
            }
            area = Some(ui.canvas(Sizing::FILL, Sizing::FILL).aria_role(cpui::accesskit::Role::WebView).aria_label(&label).ime().keys(&crate::term::KEYS).track_pointer().paint(|p| {
                let Some(ime) = p.ime() else { return };
                *making.borrow_mut() = ime.preedit().to_string();
                p.ime_caret(Rect::new(caret.0, caret.1 - 9.0, 1.0, 18.0));
            }));
        }));
        let Some(r) = area else { return };
        let at = r.rect();
        let size = ((at.w * scale).round() as i32, (at.h * scale).round() as i32, scale);
        // Not laid out yet: looked at all the same.
        if let Some(p) = self.web.pages.get_mut(name) {
            p.seen = true;
        }
        if size.0 < 16 || size.1 < 16 {
            ui.request_repaint();
            return;
        }
        if self.web.engine.is_none() {
            match Engine::begin(ui.waker()) {
                Ok(e) => self.web.engine = Some(e),
                Err(e) => {
                    eprintln!("recursion-doc: {e}");
                    self.web.pages.entry(name.into()).or_default().failed = true;
                    return;
                }
            }
            // Those there were are gone with the last.
            self.web.pages.retain(|_, p| p.failed);
        }
        let web = &mut self.web;
        if let Some(h) = &what {
            let p = web.pages.entry(name.into()).or_default();
            if p.id == 0 {
                web.next += 1;
                p.id = web.next;
            }
            (p.rev, p.size, p.shown, p.focused, p.lacks) = (rev, size, true, false, !plain(h));
            let id = p.id;
            web.tell(id, json!({ "t": "open", "w": size.0, "h": size.1, "scale": scale, "html": h }));
        }
        let Some(mut p) = web.pages.remove(name) else { return };
        p.seen = true;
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
        if making != p.making {
            web.tell(p.id, json!({ "t": "compose", "text": making }));
            p.making = making;
        }
        if r.focused() && p.asks.is_none() {
            p.typing(ui, web);
            self.in_term = true;
        }
        self.page_menu(ui, &r, &mut p, project, id);
        p.choose(ui, &self.web, (at.x, at.y), l);
        p.asked(ui, at, l);
        self.web.pages.insert(name.into(), p);
    }

    /// The other button's: about what was selected in it.
    fn page_menu(&mut self, ui: &mut Ui<'_>, r: &Response, p: &mut Page, project: &str, id: &str) {
        ui.context_menu(r).over_text().children(|ui| {
            if let Some((quote, image)) = &p.pick {
                if ui.menu_item(if *image { tr!("回覆這張圖片") } else { tr!("引用回覆") }).icon(icons::REPLY).clicked() {
                    self.acts.push(Act::QuoteDoc { project: project.into(), id: id.into(), text: quote.clone() });
                }
                if !image && ui.menu_item(tr!("複製選取的字")).icon(icons::COPY).clicked() {
                    ui.copy_text(quote);
                }
                ui.menu_separator();
            }
            if ui.menu_item(tr!("重新載入")).icon(icons::RELOAD).clicked() {
                p.rev = 0;
            }
        });
    }

    /// A window that isn't a chat's nor a terminal's: a document; or an address or a file, which open
    /// in the system's.
    pub fn browser(&mut self, ui: &mut Ui<'_>, panel: &str) {
        let l = look(ui);
        let Some(c) = self.entry(panel).cloned() else { return };
        let project = self.project_of(panel).map(|p| p.id.clone()).unwrap_or_default();
        if let Some(id) = c.doc() {
            return ui.key(panel, |ui| self.sheet(ui, panel, panel, &project, id, l));
        }
        let path = crate::model::path(&c.url);
        ui.column().fill().center().gap(12).px(20).children(|ui| {
            ui.text(path.unwrap_or(if c.url.is_empty() { tr!("這個分頁沒有網址。") } else { &c.url })).text_size(13).text_color(l.dim).truncate();
            match path {
                Some(path) if ui.button(tr!("用系統的程式打開")).small().clicked() => self.acts.push(Act::File { panel: panel.into(), path: path.into() }),
                None if on_net(&c.url) && ui.button(tr!("用瀏覽器打開")).small().clicked() => crate::chat::open_with_system(&c.url),
                _ => {}
            }
        });
    }

    /// A document beside its chat, where the list of them was.
    pub fn doc_here(&mut self, ui: &mut Ui<'_>, panel: &str, id: &str, l: Look) {
        let Some(p) = self.project_of(panel) else { return };
        let project = p.id.clone();
        let title = p.docs.iter().find(|d| d.id == id).map_or(tr!("文件").into(), |d| d.title.clone());
        ui.row().w_fill().h(37).px(8).gap(4).items_center().children(|ui| {
            if tool(ui, icons::BACK.at(15.0), tr!("回到素材清單"), false).clicked() {
                self.mat.doc = None;
            }
            ui.text(&title).text_size(13).font_semibold().truncate();
            ui.spacer();
            if tool(ui, icons::OPEN.at(14.0), tr!("在新視窗打開"), false).clicked() {
                self.acts.push(Act::DocWindow { panel: panel.into(), id: id.into() });
            }
            if tool(ui, icons::BROWSER.at(14.0), tr!("用系統瀏覽器打開"), false).clicked() {
                self.acts.push(Act::DocOutside { panel: panel.into(), id: id.into() });
            }
            if tool(ui, icons::CLOSE, tr!("關閉素材"), false).clicked() {
                self.materials = None;
                self.mat.doc = None;
            }
        });
        ui.column().w_fill().h(1).bg(l.line).children(|_| {});
        let name = format!("beside:{id}");
        ui.key(&name, |ui| self.sheet(ui, &name, panel, &project, id, l));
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
                    if edits && s.key == KeyCode::Char('x') {
                        web.tell(self.id, json!({ "t": "edit", "what": "Cut" }));
                    }
                }
            }
        }
    }

    /// What its script tells, over it.
    fn asked(&mut self, ui: &mut Ui<'_>, at: Rect, l: Look) {
        let Some(text) = &self.asks else { return };
        let w = (at.w - 32.0).clamp(160.0, 340.0);
        let mut done = false;
        ui.overlay(Place::At(at.x + (at.w - w) / 2.0, at.y + (at.h / 3.0 - 60.0).max(12.0))).w(w).p(16).gap(12).bg(l.menu).border(1, l.line_strong).rounded(12).shadow(18, 6, cpui::Color::hex(0).alpha(0.35)).children(|ui| {
            ui.scroll().w_fill().max_h(220).children(|ui| drop(ui.text(text).text_size(13.5).selectable()));
            ui.row().w_fill().justify_end().children(|ui| done = ui.button(tr!("好")).primary().small().clicked());
        });
        if done {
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
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("{what}: {:?}", h.app.web.pages.iter().map(|(k, p)| (k, p.failed, p.lacks, p.wide, p.size)).collect::<Vec<_>>());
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
        assert_eq!(sent(&h, "doc_action")[0], json!({ "t": "doc_action", "session": "s", "doc": "d1", "action": "reply", "data": "{\n  \"db\": \"a注音二二1\"\n}" }));
        // Its script tells.
        h.click_at(on(60.0, 235.0));
        until(&mut h, "told", &|w| w.web.pages[HERE].asks.as_deref() == Some("存好了"));
        h.frame();
        look_at(&h, "web-asks");
        h.click(Role::Button, "好");
        assert!(h.app.web.pages[HERE].asks.is_none() && !h.app.web.pages[HERE].lacks);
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
        // What breaks in it is told over it, and it stays.
        let shows = |h: &Harness<Window>, name: &str| h.find(Role::Button, name).is_some();
        assert!(!shows(&h, "用瀏覽器打開"));
        h.click_at(on(60.0, 385.0));
        until(&mut h, "said to lack", &|w| w.web.pages[HERE].lacks);
        rest(&mut h);
        look_at(&h, "doc-blitz-lacks");
        assert!(shows(&h, "用瀏覽器打開") && dot(&h.app, HERE, 300, 300) == [0, 200, 0]);
        h.scroll_at(on(200.0, 400.0), 0.0, 400.0);
        rest(&mut h);
        look_at(&h, "doc-blitz-scrolled");
        // So does one whose script breaks at once; one that is whole has nothing over it.
        h.app.model.apply(state("", 2));
        asked(&mut h, 2);
        h.app.model.apply(json!({ "t": "doc", "session": "s", "doc": "d1", "html": "<body style='background:rgb(0,0,200)'><script>new Nope()</script>" }));
        until(&mut h, "drawn all the same", &|w| w.web.pages[HERE].lacks && dot(w, HERE, 100, 300) == [0, 0, 200]);
        h.app.model.apply(state("", 3));
        asked(&mut h, 3);
        h.app.model.apply(json!({ "t": "doc", "session": "s", "doc": "d1", "html": "<body style='background:rgb(0,200,0)'>" }));
        until(&mut h, "whole", &|w| !w.web.pages[HERE].lacks && dot(w, HERE, 100, 300) == [0, 200, 0]);
        h.frame();
        assert!(!shows(&h, "用瀏覽器打開"));
        // What draws them ended: begun again.
        let _ = h.app.web.engine.as_mut().unwrap().child.kill();
        until(&mut h, "ended", &|w| w.web.pages.get(HERE).is_some_and(|p| p.failed));
        h.frame();
        look_at(&h, "doc-failed");
        assert!(shows(&h, "用瀏覽器打開"));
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
        ] {
            assert_eq!(plain(html), is, "{html}");
        }
    }

    #[test]
    fn a_page_of_the_net_is_the_browsers() {
        let Some(mut h) = window() else { return };
        // A chat's settings have no window here; a page under its chat has a tab there.
        assert!(h.app.entry("s").is_none());
        h.app.model.apply(state("https://example.com/a", 1));
        assert_eq!((h.app.head("b"), h.app.title_of("b")), ("p", "example.com"));
        h.app.open("b");
        h.settle();
        assert!(h.find(Role::Button, "用瀏覽器打開").is_some() && h.find(Role::Label, "https://example.com/a").is_some());
        assert!(sent(&h, "ws_attach").is_empty() && !h.app.web.runs(), "no chat, and nothing drawn");
        look_at(&h, "web-away");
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
