//! Documents for the window, drawn by Blitz: told what to do and telling what it did as JSON on stdin
//! and stdout, a line each, a picture's bytes after its line. A script of a document that breaks is
//! told (`hurt`) and the document stays; one that can't be drawn at all is let go (`cant`), and the
//! window offers the system's browser for either.
//!
//! Nothing is fetched: what a document has from the net isn't there.

use anyrender::{ImageRenderer, PaintScene};
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::{Document, DocumentConfig, FontContext, UserAgentStylesheet};
use blitz_traits::events::*;
use blitz_traits::navigation::{NavigationOptions, NavigationProvider};
use blitz_traits::net::{Bytes, NetHandler, NetProvider, Request};
use blitz_traits::shell::{ClipboardError, ColorScheme, ShellProvider, Viewport};
use blitz_traits::time::Timestamp;
use blitz_vibey_script::ScriptDocument;
use keyboard_types::{Code, Key, Location, Modifiers};
use peniko::{color::palette::css::WHITE, kurbo::{Affine, Rect}, Color, Fill};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Pictures are no closer together than this: 30 a second; under the hand as many as a screen shows, 120.
const APART: Duration = Duration::from_millis(33);
const QUICK: Duration = Duration::from_millis(8);
/// A script that goes on longer in one loop is stopped, and its document let go.
const ROUNDS: u64 = 20_000_000;

fn say(m: Value) {
    let mut out = std::io::stdout().lock();
    // The window is gone, and with it any reason to go on.
    if writeln!(out, "{m}").and_then(|_| out.flush()).is_err() {
        std::process::exit(0);
    }
}

/// What a document asks of the world around it.
struct Around {
    id: u64,
    redraw: Mutex<bool>,
}

impl ShellProvider for Around {
    fn request_redraw(&self) {
        *self.redraw.lock().unwrap() = true;
    }
    fn set_window_title(&self, title: String) {
        say(json!({ "t": "info", "id": self.id, "title": title, "url": "", "loading": false }));
    }
    fn set_clipboard_text(&self, text: String) -> Result<(), ClipboardError> {
        say(json!({ "t": "said", "id": self.id, "what": { "action": "copy", "data": text } }));
        Ok(())
    }
}

impl NavigationProvider for Around {
    fn navigate_to(&self, o: NavigationOptions) {
        // A document stays what it is: its links open elsewhere, and its forms are its scripts' own.
        if o.method == blitz_traits::net::Method::GET && matches!(o.url.scheme(), "http" | "https") {
            say(json!({ "t": "link", "id": self.id, "url": o.url.as_str() }));
        }
    }
}

/// Only what is in the document itself.
struct Within;

impl NetProvider for Within {
    fn fetch(&self, _: usize, r: Request, to: Box<dyn NetHandler>) {
        let url = r.url.to_string();
        let data = data_url::DataUrl::process(&url).ok().and_then(|d| d.decode_to_vec().ok());
        match data {
            Some((bytes, _)) => to.bytes(url, Bytes::from(bytes)),
            None => to.error(url, "not in the document".into()),
        }
    }
}

/// The word around a place of a text: letters of one kind, those of Han and kana apart from others.
fn word(text: &str, at: usize) -> (usize, usize) {
    let kind = |c: char| match c {
        '\u{3041}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' | '\u{20000}'..='\u{3ffff}' => 2,
        _ if c.is_alphanumeric() || c == '_' => 1,
        _ => 0,
    };
    let (before, after) = text.split_at(at);
    let is = match (after.chars().next().map_or(0, kind), before.chars().next_back().map_or(0, kind)) {
        (0, k) => k,
        (k, _) => k,
    };
    if is == 0 {
        return (at, after.chars().next().map_or(at, |c| at + c.len_utf8()));
    }
    let start = before.char_indices().rev().take_while(|(_, c)| kind(*c) == is).last().map_or(at, |(i, _)| i);
    (start, after.char_indices().find(|(_, c)| kind(*c) != is).map_or(text.len(), |(i, _)| at + i))
}

#[test]
fn a_word_is_letters_of_a_kind() {
    let of = |at| word("用 second_word，好的ok", at);
    assert_eq!([of(0), of(6), of(15), of(18), of(24)], [(0, 3), (4, 15), (4, 15), (18, 24), (24, 26)]);
    assert_eq!(word("a.", 2), (2, 2));
}

/// The bar down a page's side, Blitz having none for the page itself: where its thumb begins and how
/// long it is, in a place `tall` that shows as much of a page that goes on for `more`.
fn thumb(tall: f64, more: f64, down: f64, least: f64) -> (f64, f64) {
    let long = (tall * tall / (tall + more)).max(least).min(tall);
    ((down / more).clamp(0.0, 1.0) * (tall - long), long)
}

/// How far down the page is with its thumb begun at `y`.
fn down_at(tall: f64, more: f64, y: f64, least: f64) -> f64 {
    let play = tall - thumb(tall, more, 0.0, least).1;
    if play > 0.0 { (y / play).clamp(0.0, 1.0) * more } else { 0.0 }
}

/// What is to be sent of a picture that is the last one moved up by `up` lines: the lines that came
/// in, the side where the bar is, and what stands still on the page or changed. Nothing where that is
/// most of it.
fn moved(last: &[u8], next: &[u8], w: usize, h: usize, up: isize, side: usize) -> Option<Vec<[usize; 4]>> {
    let (row, by) = (w * 4, up.unsigned_abs());
    if by * 2 > h {
        return None;
    }
    let (from, to) = if up > 0 { (0, h - by) } else { (by, h) };
    let keep = (w - side) * 4;
    let mut parts = vec![[0, if up > 0 { h - by } else { 0 }, w, by]];
    if side > 0 {
        parts.push([w - side, from, side, to - from]);
    }
    let (mut run, mut sent) = (None::<(usize, usize)>, by);
    for y in from..to {
        let was = (y as isize + up) as usize * row;
        if last[was..was + keep] == next[y * row..y * row + keep] {
            continue;
        }
        sent += 1;
        if sent * 2 > h {
            return None;
        }
        run = match run {
            // A few lines alike between two that aren't go along.
            Some((a, b)) if y - b < 16 => Some((a, y + 1)),
            Some((a, b)) => {
                parts.push([0, a, w - side, b - a]);
                Some((y, y + 1))
            }
            None => Some((y, y + 1)),
        };
    }
    if let Some((a, b)) = run {
        parts.push([0, a, w - side, b - a]);
    }
    Some(parts)
}

#[test]
fn only_what_came_in_is_sent_of_a_picture_that_moved() {
    let (w, h) = (20usize, 100usize);
    // A line that stands still at the top, a bar at the side, the rest moves.
    let page = |down: usize| -> Vec<u8> {
        (0..h).flat_map(|y| (0..w).flat_map(move |x| {
            let v = if x >= 18 { (y / 9 + down) as u8 } else if y < 3 { 200 } else { ((y + down) * 7 % 251) as u8 };
            [v, x as u8, 0, 255]
        })).collect()
    };
    for (a, b) in [(40, 50), (50, 40), (10, 11)] {
        let (last, next, up) = (page(a), page(b), b as isize - a as isize);
        let parts = moved(&last, &next, w, h, up, 2).unwrap();
        assert!(parts.iter().map(|p| p[2] * p[3]).sum::<usize>() < w * h / 2, "{parts:?}");
        let mut seen = vec![0; last.len()];
        for y in 0..h as isize {
            if (0..h as isize).contains(&(y + up)) {
                let (to, from) = (y as usize * w * 4, (y + up) as usize * w * 4);
                seen[to..to + w * 4].copy_from_slice(&last[from..from + w * 4]);
            }
        }
        for [x, y, pw, ph] in parts {
            for y in y..y + ph {
                let (a, b) = ((y * w + x) * 4, (y * w + x + pw) * 4);
                seen[a..b].copy_from_slice(&next[a..b]);
            }
        }
        assert!(seen == next, "{up}");
    }
    assert!(moved(&page(0), &page(80), w, h, 80, 2).is_none());
}

#[test]
fn the_thumb_is_where_the_page_is() {
    assert_eq!(thumb(500.0, 500.0, 0.0, 32.0), (0.0, 250.0));
    assert_eq!(thumb(500.0, 500.0, 500.0, 32.0), (250.0, 250.0));
    // A very long page's can still be taken hold of, and goes all the way.
    assert_eq!(thumb(500.0, 99_500.0, 99_500.0, 32.0), (468.0, 32.0));
    for y in [0.0, 100.0, 468.0] {
        assert!((thumb(500.0, 99_500.0, down_at(500.0, 99_500.0, y, 32.0), 32.0).0 - y).abs() < 0.001);
    }
    assert_eq!(down_at(500.0, 500.0, 900.0, 32.0), 500.0);
}

struct Page {
    /// How far down it was when last drawn, in dots.
    drawn: f64,
    /// The part of a dot it was scrolled by and hasn't moved yet.
    over_by: (f64, f64),
    doc: ScriptDocument,
    around: Arc<Around>,
    born: Instant,
    drawer: VelloCpuImageRenderer,
    /// The last picture sent, and room for the next.
    last: Vec<u8>,
    next: Vec<u8>,
    size: (u32, u32),
    scale: f32,
    zoom: f32,
    /// The last picture was taken in: another may go.
    ready: bool,
    sent: Instant,
    heard: Instant,
    dirty: bool,
    /// The bar is held, so far below its thumb's top; the hand is on it.
    held: Option<f64>,
    on_bar: bool,
    shown: bool,
    loaded: bool,
    /// That something of it doesn't work is told once.
    hurt: bool,
    /// It may have lists of choices, and which of them is open.
    selects: bool,
    list: Option<usize>,
    /// The field it is written in, on what is seen of it.
    field: Option<[f32; 4]>,
    buttons: MouseEventButtons,
    mods: Modifiers,
    at: (f64, f64),
    over: &'static str,
    /// The last press of the main button, and which of quick ones it was.
    press: (Instant, (f64, f64), u32),
}

fn mods(n: u64) -> Modifiers {
    let mut m = Modifiers::empty();
    m.set(Modifiers::SHIFT, n & 1 != 0);
    m.set(Modifiers::CONTROL, n & 4 != 0);
    m.set(Modifiers::ALT, n & 8 != 0);
    m.set(Modifiers::META, n & 1 << 28 != 0);
    m
}

/// A key by its name in GDK, as the window tells them.
fn key(name: &str) -> Option<Key> {
    use keyboard_types::NamedKey::*;
    if name.chars().count() == 1 {
        return Some(Key::Character(name.into()));
    }
    Some(Key::Named(match name {
        "space" => return Some(Key::Character(" ".into())),
        "Left" => ArrowLeft,
        "Right" => ArrowRight,
        "Up" => ArrowUp,
        "Down" => ArrowDown,
        "BackSpace" => Backspace,
        "Return" => Enter,
        "Tab" | "ISO_Left_Tab" => Tab,
        "Page_Up" => PageUp,
        "Page_Down" => PageDown,
        "Delete" => Delete,
        "Insert" => Insert,
        "Home" => Home,
        "End" => End,
        "Escape" => Escape,
        _ => return None,
    }))
}

/// Where on the keyboard it is, for scripts that ask.
fn code(k: &Key) -> Code {
    match k {
        Key::Character(c) if c == " " => Code::Space,
        Key::Character(c) => {
            let c = c.to_ascii_uppercase();
            let name = if c.starts_with(|c: char| c.is_ascii_digit()) { format!("Digit{c}") } else { format!("Key{c}") };
            name.parse().unwrap_or(Code::Unidentified)
        }
        k => k.to_string().parse().unwrap_or(Code::Unidentified),
    }
}

impl Page {
    fn open(id: u64, m: &Value, fonts: &FontContext) -> Result<Page, String> {
        let n = |k: &str| m[k].as_f64().unwrap_or(0.0);
        let size = ((n("w") as u32).clamp(16, 8192), (n("h") as u32).clamp(16, 8192));
        let scale = n("scale").clamp(0.5, 8.0) as f32;
        let around = Arc::new(Around { id, redraw: Mutex::new(true) });
        // As browsers have it, and Blitz not yet.
        let more = UserAgentStylesheet::parse("button,input:is([type=submit],[type=reset],[type=button],[type=checkbox],[type=radio],[type=search]){box-sizing:border-box}dialog[data-modal]{position:fixed;inset:0;margin:auto;height:fit-content;box-shadow:0 0 0 100vmax rgba(0,0,0,.1)}\
            select{display:inline-block;position:relative;box-sizing:border-box;padding:2px 22px 2px 6px;border:1px solid #8f8f9d;border-radius:4px;background:#fff;color:#000;font-size:13.333px;vertical-align:middle;white-space:nowrap;cursor:default}\
            select::after{content:\"\";position:absolute;right:8px;top:50%;margin-top:-4px;width:5px;height:5px;border:solid currentColor;border-width:0 1.5px 1.5px 0;transform:rotate(45deg)}\
            select optgroup{display:block}select option{display:block;height:0;min-height:0;padding:0;overflow:hidden;visibility:hidden}select option[data-rq-on]{height:auto;visibility:visible}");
        let config = DocumentConfig {
            ua_stylesheets: vec![UserAgentStylesheet::default_sheet(), more],
            viewport: Some(Viewport::new(size.0, size.1, scale, ColorScheme::Light)),
            net_provider: Some(Arc::new(Within)),
            navigation_provider: Some(around.clone()),
            shell_provider: Some(around.clone()),
            font_ctx: Some(fonts.clone()),
            ..Default::default()
        };
        let mut doc = ScriptDocument::from_html(m["html"].as_str().unwrap_or_default(), config).without_timer_thread();
        doc.runtime_limits_mut().set_loop_iteration_limit(ROUNDS);
        doc.eval(include_str!("before.js"));
        if let Some(e) = doc.take_js_errors().first() {
            return Err(e.clone());
        }
        let mut p = Page { drawn: 0.0, over_by: (0.0, 0.0), doc, around, born: Instant::now(), drawer: VelloCpuImageRenderer::new(size.0, size.1), last: vec![], next: vec![], size, scale, zoom: 1.0, ready: true, sent: Instant::now() - APART, heard: Instant::now() - APART, dirty: true, held: None, on_bar: false, shown: true, loaded: false, hurt: false, selects: false, list: None, field: None, buttons: MouseEventButtons::None, mods: Modifiers::empty(), at: (0.0, 0.0), over: "", press: (Instant::now(), (-99.0, 0.0), 0) };
        // Laid out before its scripts, which ask how big things are.
        p.settle();
        p.selects = m["html"].as_str().is_some_and(|h| h.to_ascii_lowercase().contains("select"));
        p.doc.execute_scripts();
        p.choices();
        p.settle();
        p.broken();
        let title = p.doc.inner().find_title_node().map(|t| t.text_content()).unwrap_or_default();
        p.around.set_window_title(title);
        Ok(p)
    }

    fn now(&self) -> Timestamp {
        Timestamp::from_duration(self.born.elapsed())
    }

    fn settle(&mut self) {
        let now = self.now();
        self.doc.resolve_and_settle(now, None);
    }

    fn errors(&mut self) -> Option<String> {
        let all = self.doc.take_js_errors();
        for e in &all {
            eprintln!("recursion-doc: {}: {e}", self.around.id);
        }
        all.into_iter().next()
    }

    /// Something of it doesn't work: told once.
    fn broken(&mut self) {
        if let Some(e) = self.errors().filter(|_| !self.hurt) {
            self.hurt = true;
            say(json!({ "t": "hurt", "id": self.around.id, "why": e }));
        }
    }

    /// Each list of choices shows the one chosen, those written since too.
    fn choices(&mut self) {
        if self.selects {
            self.doc.eval("__selects()");
        }
    }

    /// The list of choices that was pressed, if one was: the window is to show them.
    fn list(&mut self) {
        let c = self.coords();
        let which = {
            let doc = self.doc.inner();
            let mut n = doc.hit(c.client_x, c.client_y).map(|h| h.node_id);
            while let Some(i) = n.filter(|i| doc.get_node(*i).and_then(|n| n.element_data()).is_none_or(|e| &*e.name.local != "select")) {
                n = doc.get_node(i).and_then(|n| n.parent);
            }
            n.and_then(|n| doc.query_selector_all("select").ok()?.iter().position(|s| *s == n))
        };
        if let Some(i) = which {
            self.list = Some(i);
            self.doc.eval(&format!("__options({i})"));
        }
    }

    fn nth_select(&self, i: usize) -> Option<blitz_dom::NodeId> {
        self.doc.inner().query_selector_all("select").ok()?.get(i).copied()
    }

    /// What its scripts said, and what became of it since.
    fn told(&mut self) {
        for m in self.doc.take_messages() {
            let Ok(m) = serde_json::from_str::<Value>(&m) else { continue };
            match m["action"].as_str() {
                Some("alert") => say(json!({ "t": "asks", "id": self.around.id, "kind": "alert", "text": m["data"] })),
                Some("open") => say(json!({ "t": "link", "id": self.around.id, "url": m["data"] })),
                Some("click") => self.press(),
                Some("make") => self.doc.eval(m["data"].as_str().unwrap_or_default()),
                Some("options") => {
                    let Some(n) = self.list.and_then(|i| self.nth_select(i)) else { continue };
                    let doc = self.doc.inner();
                    let (k, s) = ((self.scale * self.zoom) as f64, doc.viewport_scroll());
                    if let Some(n) = doc.get_node(n) {
                        let (at, l) = (n.absolute_position(0.0, 0.0), n.final_layout());
                        say(json!({ "t": "options", "id": self.around.id, "x": (at.x as f64 - s.x) * k, "y": (at.y as f64 - s.y) * k, "w": l.size.width as f64 * k, "h": l.size.height as f64 * k, "all": m["all"] }));
                    }
                }
                Some("chosen") => {
                    let value = m["data"].as_str().unwrap_or_default().to_string();
                    if let Some(n) = m["n"].as_u64().and_then(|i| self.nth_select(i as usize)) {
                        for data in [DomEventData::Input(BlitzInputEvent { value: value.clone() }), DomEventData::Change(BlitzInputEvent { value })] {
                            let now = self.now();
                            self.doc.dispatch_dom_event(DomEvent::new(n, data, EventDispatchSource::Script, now));
                        }
                    }
                }
                Some("title") => self.around.set_window_title(m["data"].as_str().unwrap_or_default().into()),
                _ => say(json!({ "t": "said", "id": self.around.id, "what": m })),
            }
        }
        self.broken();
        if std::mem::take(&mut *self.around.redraw.lock().unwrap()) {
            self.dirty = true;
        }
    }

    /// Has the page's `on…=""` attributes heard, those written since too.
    fn wire(&mut self) {
        self.doc.eval("__wire()");
        self.told();
    }

    /// What a script clicked is clicked, with all that comes of it.
    fn press(&mut self) {
        let what = |p: &Page| p.doc.inner().query_selector("[data-rq-click]").ok().flatten();
        while let Some(n) = what(self) {
            self.doc.eval("document.querySelector('[data-rq-click]').removeAttribute('data-rq-click')");
            if what(self) == Some(n) {
                return;
            }
            let data = self.doc.inner().get_node(n).map(|n| n.synthetic_click_event(Modifiers::empty()));
            if let Some(data) = data {
                let now = self.now();
                self.doc.dispatch_dom_event(DomEvent::new(n, data, EventDispatchSource::Script, now));
            }
        }
    }

    fn coords(&self) -> PointerCoords {
        let k = (self.scale * self.zoom) as f64;
        let s = self.doc.inner().viewport_scroll();
        let (x, y) = (self.at.0 / k, self.at.1 / k);
        PointerCoords { screen_x: x as f32, screen_y: y as f32, client_x: x as f32, client_y: y as f32, page_x: (x + s.x) as f32, page_y: (y + s.y) as f32 }
    }

    fn hear(&mut self, e: UiEventData) {
        let now = self.now();
        self.doc.handle_ui_event(UiEvent::new(e, now));
        self.heard = Instant::now();
        self.dirty = true;
    }

    fn pointer(&self, button: MouseEventButton) -> BlitzPointerEvent {
        BlitzPointerEvent { id: BlitzPointerId::MOUSE, is_primary: true, coords: self.coords(), button, buttons: self.buttons, mods: self.mods, details: PointerDetails::default(), element: Default::default(), active_pointers: Default::default() }
    }

    /// How much of the page is out of sight, in its own measure; nothing where it all fits, or it is
    /// not to be scrolled.
    fn more(&self) -> Option<f64> {
        let doc = self.doc.inner();
        let root = doc.try_root_element()?;
        let tall = (root.final_layout().size.height).max(root.scroll_height()) as f64;
        let more = tall - self.size.1 as f64 / (self.scale * self.zoom) as f64;
        (more > 0.5).then_some(more)
    }

    /// The bar is the hand's, not the page's. Whether it was.
    fn bar(&mut self, k: &str, main: bool) -> bool {
        let (wide, tall, s) = (self.size.0 as f64, self.size.1 as f64, self.scale as f64);
        let Some(more) = self.more() else {
            self.held = None;
            return false;
        };
        let k1 = (self.scale * self.zoom) as f64;
        let now = self.doc.inner().viewport_scroll().y;
        let least = 32.0 * s;
        let (top, long) = thumb(tall, more, now, least);
        let on = k != "leave" && self.at.0 >= wide - 14.0 * s && self.at.0 < wide;
        if on != self.on_bar && self.held.is_none() {
            (self.on_bar, self.dirty) = (on, true);
        }
        match k {
            "down" if main && on => {
                let y = self.at.1 - top;
                // Beside the thumb, it comes to the hand.
                self.held = Some(if (0.0..long).contains(&y) { y } else { long / 2.0 });
            }
            "up" if main && self.held.take().is_some() => {
                (self.on_bar, self.dirty) = (on, true);
                return true;
            }
            _ => {}
        }
        let Some(hold) = self.held else { return on && k == "move" && !self.buttons.contains(MouseEventButton::Main.into()) };
        let to = down_at(tall, more, self.at.1 - hold, least);
        // In whole dots, or the letters are drawn anew between them.
        let to = (to * k1).round() / k1;
        // It counts as a wheel does: up is more.
        self.doc.inner_mut().scroll_viewport_by(0.0, now - to);
        (self.heard, self.dirty) = (Instant::now(), true);
        true
    }

    fn mouse(&mut self, m: &Value) {
        let n = |k: &str| m[k].as_f64().unwrap_or(0.0);
        (self.at, self.mods) = ((n("x"), n("y")), mods(n("mods") as u64));
        if self.bar(m["k"].as_str().unwrap_or_default(), !matches!(n("b") as u32, 2 | 3)) {
            return;
        }
        let button = match n("b") as u32 {
            3 => MouseEventButton::Secondary,
            2 => MouseEventButton::Auxiliary,
            _ => MouseEventButton::Main,
        };
        match m["k"].as_str().unwrap_or_default() {
            "move" => self.hear(UiEventData::PointerMove(self.pointer(MouseEventButton::default()))),
            "down" => {
                if button == MouseEventButton::Secondary {
                    self.pick();
                }
                // Where it is now, before it is pressed.
                self.hear(UiEventData::PointerMove(self.pointer(MouseEventButton::default())));
                self.buttons |= button.into();
                self.hear(UiEventData::PointerDown(self.pointer(button)));
                if button == MouseEventButton::Main {
                    let (when, (x, y), times) = self.press;
                    let again = when.elapsed() < Duration::from_millis(400) && (x - self.at.0).abs() + (y - self.at.1).abs() < 6.0;
                    self.press = (Instant::now(), self.at, if again { times + 1 } else { 1 });
                    self.take();
                    self.list();
                }
            }
            "up" => {
                self.buttons.remove(button.into());
                self.hear(UiEventData::PointerUp(self.pointer(button)));
            }
            "leave" => self.hear(UiEventData::PointerLeave(self.pointer(MouseEventButton::default()))),
            // The window counts 40 to a step, down and right first. In whole dots, what is over goes
            // with the next: between them the letters are drawn anew, and all of it is sent.
            "scroll" => {
                let k = (self.scale * self.zoom) as f64;
                let mut whole = |d: f64, over: &mut f64| {
                    let dots = d * 40.0 * k + *over;
                    *over = dots - dots.round();
                    dots.round() / k
                };
                let (dx, dy) = (whole(n("dx"), &mut self.over_by.0), whole(n("dy"), &mut self.over_by.1));
                if (dx, dy) != (0.0, 0.0) {
                    self.hear(UiEventData::Wheel(BlitzWheelEvent { delta: BlitzWheelDelta::Pixels(-dx, -dy), phase: BlitzWheelPhase::Moved, source: BlitzWheelSource::Unknown, coords: self.coords(), buttons: self.buttons, mods: self.mods, element: Default::default() }));
                }
            }
            _ => {}
        }
    }

    /// The other button on selected words or a picture: the window offers to answer exactly that.
    fn pick(&mut self) {
        let c = self.coords();
        let doc = self.doc.inner();
        let text = doc.get_selected_text().map(|t| t.trim().to_string()).unwrap_or_default();
        let image = doc.hit(c.client_x, c.client_y).and_then(|h| doc.get_node(h.node_id)).and_then(|n| n.element_data()).filter(|e| &*e.name.local == "img").map(|e| {
            let of = |k: &str| e.attrs().iter().find(|a| &*a.name.local == k).map(|a| a.value.to_string()).unwrap_or_default();
            json!({ "alt": of("alt"), "src": of("src").chars().take(200).collect::<String>() })
        });
        if !text.is_empty() || image.is_some() {
            say(json!({ "t": "said", "id": self.around.id, "what": { "action": "pick", "text": text, "image": image.filter(|_| text.is_empty()) } }));
        }
    }

    /// Two quick presses select a word, three the whole paragraph; Blitz has it in fields only.
    fn take(&mut self) {
        let (c, times) = (self.coords(), self.press.2);
        let mut doc = self.doc.inner_mut();
        let field = |n: &blitz_dom::Node| n.element_data().is_some_and(|e| matches!(&*e.name.local, "input" | "textarea"));
        if times < 2 || doc.hit(c.client_x, c.client_y).and_then(|h| doc.get_node(h.node_id)).is_none_or(field) {
            return;
        }
        let Some((n, at)) = doc.find_text_position(c.client_x, c.client_y) else { return };
        let Some(range) = doc.get_node(n).and_then(|n| n.element_data()?.inline_layout_data.as_ref()).map(|l| if times == 2 { word(&l.text, at) } else { (0, l.text.len()) }) else { return };
        doc.set_text_selection(n, range.0, n, range.1);
    }

    fn key(&mut self, name: &str, with: u64) {
        let Some(key) = key(name) else { return };
        let modifiers = mods(with);
        let text = match &key {
            Key::Character(c) if !modifiers.intersects(Modifiers::CONTROL | Modifiers::ALT | Modifiers::META) => Some(c.as_str().into()),
            _ => None,
        };
        let e = |state, text| BlitzKeyEvent { code: code(&key), key: key.clone(), modifiers, location: Location::Standard, is_auto_repeating: false, is_composing: false, state, text };
        self.hear(UiEventData::KeyDown(e(KeyState::Pressed, text)));
        // On a Mac Blitz leaves this key to the command the system makes of it, and there is no system here.
        #[cfg(target_os = "macos")]
        if key == Key::Named(keyboard_types::NamedKey::Backspace) {
            let what = if modifiers.contains(Modifiers::META) { "deleteToBeginningOfLine:" } else if modifiers.contains(Modifiers::ALT) { "deleteWordBackward:" } else { "deleteBackward:" };
            self.hear(UiEventData::AppleStandardKeybinding(what.into()));
        }
        self.hear(UiEventData::KeyUp(e(KeyState::Released, None)));
    }

    fn act(&mut self, m: &Value) {
        match m["t"].as_str().unwrap_or_default() {
            "size" => {
                let n = |k: &str| m[k].as_f64().unwrap_or(0.0);
                self.size = ((n("w") as u32).clamp(16, 8192), (n("h") as u32).clamp(16, 8192));
                self.scale = n("scale").clamp(0.5, 8.0) as f32;
                self.drawer.resize(self.size.0, self.size.1);
                self.last.clear();
                self.view();
            }
            "zoom" => {
                self.zoom = m["to"].as_f64().unwrap_or(1.0).clamp(0.25, 5.0) as f32;
                self.view();
            }
            "got" => self.ready = true,
            "show" => {
                self.shown = m["on"] == true;
                self.dirty = true;
            }
            "mouse" => {
                if m["k"] == "down" || m["k"] == "up" {
                    self.wire();
                }
                self.mouse(m);
            }
            "key" => {
                self.wire();
                self.key(m["key"].as_str().unwrap_or_default(), m["mods"].as_u64().unwrap_or(0));
            }
            "focus" => self.hear(if m["on"] == true { UiEventData::WindowFocus } else { UiEventData::WindowBlur }),
            "text" => {
                let t = m["text"].as_str().unwrap_or_default().to_string();
                // Pasted words may have lines; what an input method puts in is one piece.
                self.hear(if m["paste"] == true { UiEventData::Paste(t) } else { UiEventData::Ime(BlitzImeEvent::Commit(t)) });
            }
            "compose" => {
                let t = m["text"].as_str().unwrap_or_default().to_string();
                let at = t.len();
                self.hear(UiEventData::Ime(BlitzImeEvent::Preedit(t, Some((at, at)).filter(|_| at > 0))));
            }
            "choose" => {
                if let (Some(i), Some(at)) = (self.list.take(), m["at"].as_u64()) {
                    self.wire();
                    self.doc.eval(&format!("__choose({i},{at})"));
                    self.told();
                    (self.heard, self.dirty) = (Instant::now(), true);
                }
            }
            "edit" if m["what"] == "Cut" => self.key("x", if cfg!(target_os = "macos") { 1 << 28 } else { 4 }),
            "copy" => {
                if let Some(t) = self.doc.inner().get_selected_text() {
                    let _ = self.around.set_clipboard_text(t);
                }
            }
            _ => {}
        }
    }

    fn view(&mut self) {
        let mut v = Viewport::new(self.size.0, self.size.1, self.scale, ColorScheme::Light);
        v.set_zoom(self.zoom);
        self.doc.inner_mut().set_viewport(v);
        self.dirty = true;
    }

    fn apart(&self) -> Duration {
        if self.heard.elapsed() < Duration::from_millis(200) { QUICK } else { APART }
    }

    /// How long it may rest, if nothing is said to it: none, until something is.
    fn rest(&self) -> Option<Duration> {
        if !self.shown {
            return None;
        }
        let doc = self.doc.inner();
        let timer = self.doc.next_timer_deadline().map(|t| t.saturating_duration_since(self.doc.clock_now()));
        let wake = doc.needs_wakeup_at().map(|t| t.saturating_duration_since(self.now()));
        let moves = doc.is_animating() || doc.has_pending_events() || self.dirty;
        let frame = (moves && self.ready).then(|| self.apart().saturating_sub(self.sent.elapsed()));
        [timer, wake, frame].into_iter().flatten().min()
    }

    fn turn(&mut self) {
        if !self.shown {
            return self.told();
        }
        if self.doc.poll(None) {
            self.dirty = true;
        }
        self.told();
        let moves = self.dirty || self.doc.inner().is_animating() || self.doc.inner().has_pending_events() || self.doc.inner().needs_wakeup_at().is_some_and(|t| t <= self.now());
        if !moves || !self.ready || self.sent.elapsed() < self.apart() {
            return;
        }
        self.sent = Instant::now();
        self.choices();
        self.settle();
        self.dirty = false;
        self.told();
        self.draw();
        let doc = self.doc.inner();
        let field = doc.get_focussed_node_id().and_then(|n| doc.get_node(n)).filter(|n| n.element_data().is_some_and(|e| e.text_input_data().is_some())).map(|n| {
            let (at, s, l) = (n.absolute_position(0.0, 0.0), doc.viewport_scroll(), n.final_layout());
            [at.x - s.x as f32, at.y - s.y as f32, l.size.width, l.size.height]
        });
        let over = match doc.get_cursor().map(|c| c.name()) {
            Some("pointer") => "link",
            Some("text") => "text",
            _ => "",
        };
        drop(doc);
        if over != self.over {
            self.over = over;
            say(json!({ "t": "over", "id": self.around.id, "what": over }));
        }
        if field != self.field {
            self.field = field;
            let [x, y, w, h] = field.unwrap_or_default();
            say(json!({ "t": "field", "id": self.around.id, "x": x, "y": y, "w": w, "h": field.map(|_| h) }));
        }
    }

    /// Sends what of its picture is new.
    fn draw(&mut self) {
        let (w, h) = self.size;
        let bar = self.more().map(|more| {
            let s = self.scale as f64;
            let (top, long) = thumb(h as f64, more, self.doc.inner().viewport_scroll().y, 32.0 * s);
            let thick = if self.on_bar || self.held.is_some() { 9.0 } else { 6.0 } * s;
            // Seen on a light page and on a dark one.
            let color = Color::from_rgba8(128, 128, 128, if self.held.is_some() { 230 } else if self.on_bar { 190 } else { 130 });
            (Rect::new(w as f64 - 2.0 * s - thick, top + 2.0 * s, w as f64 - 2.0 * s, top + long - 2.0 * s).to_rounded_rect(thick / 2.0), color)
        });
        self.drawer.reset();
        let now = self.doc.inner().viewport_scroll().y * (self.scale * self.zoom) as f64;
        let by = now - std::mem::replace(&mut self.drawn, now);
        let side = if bar.is_some() { ((14.0 * self.scale) as usize).min(w as usize) } else { 0 };
        {
        let doc = &mut *self.doc.inner_mut();
        self.drawer.render_to_vec(
            |s| {
                s.fill(Fill::NonZero, Affine::IDENTITY, WHITE, None, &Rect::new(0.0, 0.0, w as f64, h as f64), anyrender::AntiAliasing::Enabled);
                blitz_paint::paint_scene(s, doc, 1.0, w, h, 0, 0);
                if let Some((at, color)) = &bar {
                    s.fill(Fill::NonZero, Affine::IDENTITY, *color, None, at, anyrender::AntiAliasing::Enabled);
                }
            },
            &mut self.next,
        );
        }
        let row = w as usize * 4;
        let whole = self.last.len() != self.next.len();
        // Scrolled, most of it is what was there, higher or lower: only the rest is sent.
        if !whole && parts_known() && by.abs() >= 1.0 && (by - by.round()).abs() < 0.01 {
            if let Some(parts) = moved(&self.last, &self.next, w as usize, h as usize, by.round() as isize, side) {
                return self.send(&parts, by.round() as isize);
            }
        }
        let (mut top, mut end, mut left, mut right) = (0, h as usize, 0, w as usize);
        if !whole {
            (top, end, left, right) = (usize::MAX, 0, usize::MAX, 0);
            for (y, (a, b)) in self.last.chunks_exact(row).zip(self.next.chunks_exact(row)).enumerate() {
                if a != b {
                    let one = a.iter().zip(b).position(|(a, b)| a != b).unwrap_or(0) / 4;
                    let two = a.iter().zip(b).rposition(|(a, b)| a != b).unwrap_or(0) / 4 + 1;
                    (top, end, left, right) = (top.min(y), y + 1, left.min(one), right.max(two));
                }
            }
        }
        if end == 0 {
            return;
        }
        self.send(&[[left, top, right - left, end - top]], 0);
    }

    /// These parts of the new picture, one after the other; the window first moves what it has up by
    /// so many lines.
    fn send(&mut self, parts: &[[usize; 4]], up: isize) {
        let ((w, h), row) = (self.size, self.size.0 as usize * 4);
        let mut bytes = Vec::with_capacity(parts.iter().map(|p| p[2] * p[3] * 4).sum());
        for [x, y, pw, ph] in parts {
            for line in self.next.chunks_exact(row).skip(*y).take(*ph) {
                bytes.extend_from_slice(&line[x * 4..(x + pw) * 4]);
            }
        }
        std::mem::swap(&mut self.last, &mut self.next);
        self.ready = false;
        let mut out = std::io::stdout().lock();
        let head = json!({ "t": "frame", "id": self.around.id, "w": w, "h": h, "up": up, "parts": parts, "len": bytes.len(), "x": parts[0][0], "y": parts[0][1], "dw": parts[0][2], "dh": parts[0][3] });
        if writeln!(out, "{head}").and_then(|_| out.write_all(&bytes)).and_then(|_| out.flush()).is_err() {
            std::process::exit(0);
        }
        drop(out);
        if !std::mem::replace(&mut self.loaded, true) {
            say(json!({ "t": "loaded", "id": self.around.id }));
        }
    }
}

/// Whether the window takes a picture in parts. One from before an update, still open, starts the
/// new program and knows of one part alone.
fn parts_known() -> bool {
    static KNOWN: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| std::env::var_os("RECURSION_DOC_PARTS").is_some());
    *KNOWN
}

/// What goes wrong in one document takes only that one with it.
fn safely<T>(f: impl FnOnce() -> T) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(f)).map_err(|e| {
        let why = e.downcast_ref::<String>().cloned().or(e.downcast_ref::<&str>().map(|s| s.to_string()));
        why.unwrap_or("it stopped".into())
    })
}

fn main() {
    let (tx, rx) = channel::<Value>();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            if let Ok(m) = serde_json::from_str(&line) {
                if tx.send(m).is_err() {
                    return;
                }
            }
        }
        // The window is gone.
        std::process::exit(0);
    });
    say(json!({ "t": "here" }));
    // Read once, for all of them.
    let fonts = FontContext::default();
    let mut pages: HashMap<u64, Page> = HashMap::new();
    loop {
        let first = match pages.values().filter_map(Page::rest).min() {
            Some(d) => rx.recv_timeout(d),
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        let first = match first {
            Ok(m) => Some(m),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        let mut bad = Vec::new();
        for m in first.into_iter().chain(rx.try_iter()) {
            let id = m["id"].as_u64().unwrap_or(0);
            match m["t"].as_str().unwrap_or_default() {
                "open" => {
                    pages.remove(&id);
                    match safely(|| Page::open(id, &m, &fonts)).and_then(|p| p) {
                        Ok(p) => drop(pages.insert(id, p)),
                        Err(e) => bad.push((id, e)),
                    }
                }
                "close" => drop(pages.remove(&id)),
                _ => {
                    if let Some(p) = pages.get_mut(&id) {
                        if let Err(e) = safely(|| p.act(&m)) {
                            bad.push((id, e));
                        }
                    }
                }
            }
        }
        for (id, p) in &mut pages {
            if !bad.iter().any(|b| b.0 == *id) {
                if let Err(e) = safely(|| p.turn()) {
                    bad.push((*id, e));
                }
            }
        }
        for (id, why) in bad {
            // What it was in the middle of may not let go of it in order.
            if let Some(p) = pages.remove(&id) {
                let _ = safely(|| drop(p));
            }
            say(json!({ "t": "cant", "id": id, "why": why }));
        }
    }
}
