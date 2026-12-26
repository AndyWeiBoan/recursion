//! Pages for the window, drawn by WebKit out of sight: a process of its own, so a page that goes
//! wrong takes nothing with it and a window that shows none pays nothing. It is told what to do in
//! JSON on stdin, a line each, and answers on stdout; a picture's bytes follow its line.
//!
//! A page is drawn at the size it has on screen in pixels, enlarged by the screen's scale: GTK gives
//! windows out of sight no scale of their own.

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("recursion-web: only on Linux so far");
    std::process::exit(2);
}

#[cfg(target_os = "linux")]
fn main() {
    linux::main()
}

#[cfg(target_os = "linux")]
mod agent;

#[cfg(target_os = "linux")]
mod linux {
    use gtk::prelude::*;
    use gtk::{cairo, gdk, glib};
    use serde_json::{json, Value};
    use std::cell::{OnceCell, Cell, RefCell};
    use std::collections::HashMap;
    use std::io::{BufRead, Write};
    use std::rc::Rc;
    use std::time::{Duration, Instant};
    use webkit2gtk::{
        CookieManagerExt, DownloadExt, HardwareAccelerationPolicy, LoadEvent, NavigationPolicyDecision, NavigationPolicyDecisionExt, NavigationType, OptionMenu, OptionMenuExt, PolicyDecisionExt, PolicyDecisionType, ResponsePolicyDecisionExt, ScriptDialog, ScriptDialogType, SettingsExt, URIRequestExt, UserContentInjectedFrames, UserContentManager, UserScript, UserScriptInjectionTime, UserContentManagerExt, WebContext, WebContextExt, WebView, WebViewExt, WebsiteDataManager,
    };

    const SLOW: Duration = Duration::from_millis(100);
    const CALM: Duration = Duration::from_secs(3);
    /// Room for a picture is let go of when none came for this long.
    const REST: Duration = Duration::from_secs(2);
    /// Pictures are no closer together than this: 30 a second.
    const APART: Duration = Duration::from_millis(33);
    /// How long a page that is still coming is held back.
    const SOON: Duration = Duration::from_millis(300);
    /// What is under a page, blue first: no page's own.
    const UNDER: [u8; 3] = [253, 2, 251];
    const BRIDGE: &str = include_str!("bridge.html");
    /// Around a document: its own page in a sandbox, as the app has it (DocBody in
    /// ui/src/Layout.tsx), whose messages are passed on.
    const AROUND: &str = r#"<!doctype html><meta charset="utf-8"><style>html,body{margin:0;height:100%;overflow:hidden;background:#fff}iframe{border:0;width:100%;height:100%;display:block}</style>
<iframe id="f" sandbox="allow-scripts allow-forms allow-modals"></iframe><script>
const say = (m) => webkit.messageHandlers.recursion.postMessage(JSON.stringify(m));
addEventListener("message", (e) => {
  const f = document.getElementById("f"), d = e.data;
  if (e.source !== f.contentWindow || !d || d.recursion !== 1) return;
  if (d.action === "download" && d.data instanceof ArrayBuffer) {
    const r = new FileReader();
    r.onload = () => say({ action: "download", name: String(d.name), data: String(r.result).split(",")[1] || "" });
    return r.readAsDataURL(new Blob([d.data]));
  }
  say({ action: String(d.action), data: typeof d.data === "string" ? d.data : null, x: d.x, y: d.y, text: d.text, image: d.image });
});
document.getElementById("f").srcdoc = SRC;
</script>"#;

    pub struct Page {
        window: gtk::OffscreenWindow,
        pub view: WebView,
        /// What of it is newer than the last picture sent.
        dirty: Cell<Option<(i32, i32, i32, i32)>>,
        /// The last picture was taken in: another may go.
        ready: Cell<bool>,
        sent: Cell<Instant>,
        waiting: Cell<bool>,
        shown: Cell<bool>,
        /// Nothing worth seeing is drawn yet: what is there is black, or blank.
        blank: Cell<bool>,
        size: Cell<(i32, i32)>,
        /// Dots of the picture to one of GTK's: WebKit draws for the screen it finds, however small
        /// its window, and what it draws is taken as it is.
        deep: Cell<i32>,
        scale: Cell<f64>,
        zoom: Cell<f64>,
        menu: RefCell<Option<OptionMenu>>,
        asks: RefCell<Option<ScriptDialog>>,
        held: Cell<u32>,
        /// The last picture sent, to find what really changed: WebKit says "all of it" for a caret.
        last: RefCell<Vec<u8>>,
        spare: Cell<Option<cairo::ImageSurface>>,
        kept: Cell<Instant>,
        resting: Cell<bool>,
        /// Little of it was new in the last picture; when a hand was last at it.
        small: Cell<bool>,
        doc: bool,
        opened: RefCell<Value>,
        /// Something was written in it since it was loaded; it came of something sent, which going
        /// there again would send once more.
        typed: Cell<bool>,
        posted: Cell<bool>,
        sends: Cell<bool>,
        /// A document's keys were pressed: what they wrote is nowhere to be had from here.
        keyed: Cell<bool>,
        touched: Cell<Instant>,
        /// Steps an agent has going in it; why its last page didn't come; what it asked with nobody
        /// there to answer.
        pub busy: Cell<u32>,
        pub error: RefCell<Option<String>>,
        pub asked: RefCell<Vec<String>>,
    }

    type Pages = Rc<RefCell<HashMap<u64, Rc<Page>>>>;

    /// A page no one looks at: what it takes to be as it was, and nothing drawn or run. The window
    /// still has the last picture of it, seen until it is there again.
    struct Asleep {
        /// What it was opened with, its size as told since.
        opened: Value,
        zoom: f64,
        /// Where it had been and is, how far down, and what was in its fields.
        state: Option<webkit2gtk::WebViewSessionState>,
        url: String,
        /// What it kept for as long as it is open (`sessionStorage`), whose, and what its fields held.
        kept: String,
    }

    thread_local! {
        static ASLEEP: RefCell<HashMap<u64, Asleep>> = RefCell::default();
    }

    /// What a page kept and what its fields hold, or that it is to stay: written in where that can't be
    /// put back, or, not pressed for room, written in at all.
    const LEAVING: &str = "(() => {
        const all = [...document.querySelectorAll('*')], at = document.activeElement;
        const fields = [...document.querySelectorAll('input,textarea,select')];
        const plain = (e) => !/^(hidden|button|submit|reset|image)$/.test(e.type);
        const words = (e) => /^(textarea|input)$/i.test(e.tagName) && plain(e) && !/^(checkbox|radio|range|color)$/.test(e.type) && e.getClientRects().length && e.value;
        if (TYPED) {
            if ((at && at.tagName === 'IFRAME') || all.some((e) => e.shadowRoot || (e.isContentEditable && e.textContent.trim())) || fields.some((e) => e.type === 'file' && e.files.length)) return 'stay';
            if (!PRESSED && fields.some(words)) return 'stay';
        }
        let kept = [];
        try { kept = Object.entries(sessionStorage); } catch {}
        const held = TYPED ? fields.map((e, i) => [i, e.tagName + e.type + e.name, /^(checkbox|radio)$/.test(e.type) ? e.checked : e.value]).filter((_, i) => plain(fields[i]) && fields[i].type !== 'file') : [];
        return JSON.stringify([location.origin, kept, location.href, held, scrollY]);
    })()";

    /// Puts back what `LEAVING` found, once the fields are there; a page that makes them itself may
    /// take a while.
    const BACK: &str = "(() => {
        const [, , href, held, down] = KEPT;
        if (!(held.length || down) || location.href !== href) return;
        let moved = false;
        for (const t of ['wheel', 'mousedown', 'keydown']) addEventListener(t, () => moved = true, { once: true, capture: true });
        let left = held, tries = 0;
        const put = () => {
            const fields = document.querySelectorAll('input,textarea,select');
            left = left.filter(([i, what, value]) => {
                const e = fields[i];
                if (!e || e.tagName + e.type + e.name !== what) return true;
                const key = typeof value === 'boolean' ? 'checked' : 'value';
                if (e[key] === value) return false;
                const own = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(e), key);
                own && own.set ? own.set.call(e, value) : (e[key] = value);
                for (const t of ['input', 'change']) e.dispatchEvent(new Event(t, { bubbles: true }));
                return false;
            });
            // Long enough by now, and no hand at it since.
            const back = down && !moved && Math.abs(scrollY - down) > 2;
            if (back) scrollTo({ top: down, behavior: 'instant' });
            if ((left.length || (back && Math.abs(scrollY - down) > 2)) && tries++ < 20) setTimeout(put, 250);
        };
        put();
    })()";

    /// Has a page let go of, unless it does something or would lose something; `pressed`: there is no
    /// other to do it, and what can be put back is.
    fn nap(id: u64, pressed: bool, pages: &Pages) {
        let stays = move || say(json!({ "t": "stays", "id": id }));
        let Some(p) = pages.borrow().get(&id).cloned() else { return };
        if !p.may_sleep(pressed) {
            return stays();
        }
        let (v, pages) = (p.view.clone(), pages.clone());
        // Its scripts may hang: then it stays, as it never answers.
        let done = Rc::new(Cell::new(false));
        let late = done.clone();
        glib::timeout_add_local_once(Duration::from_secs(2), move || {
            if !late.replace(true) {
                stays();
            }
        });
        let ask = LEAVING.replace("TYPED", if p.typed.get() { "true" } else { "false" }).replace("PRESSED", if pressed { "true" } else { "false" });
        v.evaluate_javascript(&ask, None, None, gtk::gio::Cancellable::NONE, move |r| {
            if done.replace(true) {
                return;
            }
            let kept = r.map(|v| v.to_string()).unwrap_or_default();
            if kept == "stay" || !p.may_sleep(pressed) || !pages.borrow().get(&id).is_some_and(|now| Rc::ptr_eq(now, &p)) {
                return stays();
            }
            let kept = Some(kept).filter(|t| t.starts_with('[')).unwrap_or_default();
            let state = if p.doc { None } else { p.view.session_state() };
            let url = p.view.uri().map(|u| u.to_string()).unwrap_or_default();
            let one = Asleep { opened: p.opened.borrow().clone(), zoom: p.zoom.get(), state, url, kept };
            ASLEEP.with(|a| a.borrow_mut().insert(id, one));
            pages.borrow_mut().remove(&id);
            // SAFETY: nothing holds it but what goes with it.
            unsafe { p.window.destroy() };
            say(json!({ "t": "asleep", "id": id }));
        });
    }

    pub fn say(m: Value) {
        let mut out = std::io::stdout().lock();
        // The window is gone, and with it any reason to go on.
        if writeln!(out, "{m}").and_then(|_| out.flush()).is_err() {
            std::process::exit(0);
        }
    }

    /// The bridge first in its <head>, a doctype before it kept (withBridge in ui/src/Layout.tsx).
    fn bridged(html: &str) -> String {
        let low = html.to_ascii_lowercase();
        let after = |tag: &str| {
            let at = low.find(tag)?;
            let next = low.as_bytes().get(at + tag.len())?;
            (*next == b'>' || next.is_ascii_whitespace()).then(|| low[at..].find('>').map(|e| at + e + 1))?
        };
        let at = after("<head").or_else(|| after("<!doctype").filter(|_| low.trim_start().starts_with("<!doctype"))).unwrap_or(0);
        format!("{}{BRIDGE}{}", &html[..at], &html[at..])
    }

    fn around(html: &str) -> String {
        AROUND.replace("SRC", &quoted(&bridged(html)))
    }

    /// In a script: nothing of it may end that.
    fn quoted(text: &str) -> String {
        json!(text).to_string().replace("</", "<\\/").replace("<!--", "<\\!--")
    }

    /// JSON as it is, in a script that is not in a page.
    fn quoted_json(text: &str) -> String {
        text.replace('\u{2028}', "\\u2028").replace('\u{2029}', "\\u2029")
    }

    /// A new file in the Downloads folder, under a name not taken.
    fn room(name: &str) -> std::io::Result<(std::fs::File, std::path::PathBuf)> {
        let name = std::path::Path::new(name).file_name().and_then(|n| n.to_str()).filter(|n| !n.starts_with('.')).unwrap_or("download");
        let dir = glib::user_special_dir(glib::UserDirectory::Downloads).unwrap_or_else(glib::home_dir);
        let (stem, end) = name.rsplit_once('.').map_or((name, String::new()), |(a, b)| (a, format!(".{b}")));
        for n in 0..1000 {
            let to = dir.join(if n == 0 { name.to_string() } else { format!("{stem} ({n}){end}") });
            match std::fs::OpenOptions::new().write(true).create_new(true).open(&to) {
                Ok(f) => return Ok((f, to)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
            }
        }
        Err(std::io::ErrorKind::AlreadyExists.into())
    }

    fn save(name: &str, data: &[u8]) -> std::io::Result<String> {
        let (mut file, to) = room(name)?;
        file.write_all(data)?;
        Ok(to.to_string_lossy().into_owned())
    }

    /// What a page has to be kept rather than shown goes to the same folder.
    fn downloads(web: &WebContext) {
        web.connect_download_started(|_, d| {
            d.set_allow_overwrite(true);
            let to = Rc::new(RefCell::new(std::path::PathBuf::new()));
            let at = to.clone();
            d.connect_decide_destination(move |d, name| {
                match room(name) {
                    Ok((_, path)) => {
                        d.set_destination(&gtk::gio::File::for_path(&path).uri());
                        *at.borrow_mut() = path;
                    }
                    Err(e) => {
                        say(json!({ "t": "saved", "error": e.to_string() }));
                        d.cancel();
                    }
                }
                true
            });
            let (at, failed) = (to.clone(), Rc::new(Cell::new(false)));
            let bad = failed.clone();
            d.connect_failed(move |_, e| {
                bad.set(true);
                // Half of it, or nothing at all.
                if !to.borrow().as_os_str().is_empty() {
                    let _ = std::fs::remove_file(&*to.borrow());
                    say(json!({ "t": "saved", "error": e.message() }));
                }
            });
            d.connect_finished(move |_| {
                if !failed.get() {
                    say(json!({ "t": "saved", "path": at.borrow().to_string_lossy() }));
                }
            });
        });
    }

    fn told(id: u64, m: &str) {
        let Ok(m) = serde_json::from_str::<Value>(m) else { return };
        if m["action"] == "download" {
            let data = glib::base64_decode(m["data"].as_str().unwrap_or_default());
            return match save(m["name"].as_str().unwrap_or_default(), &data) {
                Ok(path) => say(json!({ "t": "saved", "id": id, "path": path })),
                Err(e) => say(json!({ "t": "saved", "id": id, "error": e.to_string() })),
            };
        }
        say(json!({ "t": "said", "id": id, "what": m }));
    }

    impl Page {
        /// No one looks at it, and it plays nothing, asks nothing, and has nothing to lose.
        fn may_sleep(&self, pressed: bool) -> bool {
            let used = if pressed { self.keyed.get() } else { self.typed.get() };
            !self.shown.get() && self.busy.get() == 0 && !(self.doc && used) && (pressed || !self.posted.get()) && !self.sends.get() && self.asks.borrow().is_none() && !self.view.is_playing_audio()
        }

        /// Sends what is new of it, once the last was taken in and not too soon after it.
        fn draw(self: &Rc<Page>, id: u64) {
            if !self.ready.get() || self.waiting.get() || !self.shown.get() || self.blank.get() || self.dirty.get().is_none() {
                return;
            }
            let left = self.apart().saturating_sub(self.sent.get().elapsed());
            if !left.is_zero() {
                self.waiting.set(true);
                let page = self.clone();
                glib::timeout_add_local_once(left, move || {
                    page.waiting.set(false);
                    page.draw(id);
                });
                return;
            }
            let (w, h) = self.size.get();
            let Some((x0, y0, x1, y1)) = self.dirty.take() else { return };
            let (x0, y0, x1, y1) = (x0.clamp(0, w), y0.clamp(0, h), x1.clamp(0, w), y1.clamp(0, h));
            let (dw, dh) = (x1 - x0, y1 - y0);
            if dw <= 0 || dh <= 0 {
                return;
            }
            // The same picture is drawn on again while there is one after another: room for it
            // costs more than the drawing.
            let spare = self.spare.take().filter(|i| (i.width(), i.height()) == (dw, dh));
            let Some(mut img) = spare.or_else(|| cairo::ImageSurface::create(cairo::Format::Rgb24, dw, dh).ok()) else { return };
            {
                let Ok(cr) = cairo::Context::new(&img) else { return };
                // Under the first one: what is still seen of it isn't drawn yet.
                if self.last.borrow().is_empty() {
                    cr.set_source_rgb(UNDER[2] as f64 / 255.0, UNDER[1] as f64 / 255.0, UNDER[0] as f64 / 255.0);
                    let _ = cr.paint();
                }
                cr.translate(-x0 as f64, -y0 as f64);
                let deep = self.deep.get() as f64;
                cr.scale(deep, deep);
                self.view.draw(&cr);
            }
            img.flush();
            let row = img.stride() as usize;
            let Ok(data) = img.data() else { return };
            // Not drawn on yet to its edges: the page's own picture follows, and is sent then.
            let under = |x: i32, y: i32| data[y as usize * row + x as usize * 4..][..3] == UNDER;
            if under(0, 0) || under(dw - 1, 0) || under(0, dh - 1) || under(dw - 1, dh - 1) {
                self.dirty.set(Some((x0, y0, x1, y1)));
                return;
            }
            // Against what the window has of it.
            let mut last = self.last.borrow_mut();
            let all = w as usize * 4;
            let whole = last.len() != all * h as usize;
            if whole {
                if (dw, dh) != (w, h) {
                    drop((last, data));
                    self.dirty.set(Some((0, 0, w, h)));
                    return self.draw(id);
                }
                *last = vec![0; all * h as usize];
            }
            let (mut top, mut end, mut left, mut right, mut parts) = (usize::MAX, 0, usize::MAX, 0, 0);
            for (y, line) in data.chunks_exact(row).take(dh as usize).enumerate() {
                let line = &line[..dw as usize * 4];
                let at = (y0 as usize + y) * all + x0 as usize * 4;
                let had = &mut last[at..at + line.len()];
                if whole || had != line {
                    let a = if whole { 0 } else { had.iter().zip(line).position(|(a, b)| a != b).unwrap_or(0) / 4 };
                    let b = if whole { dw as usize } else { had.iter().zip(line).rposition(|(a, b)| a != b).unwrap_or(0) / 4 + 1 };
                    (top, end, left, right) = (top.min(y), y + 1, left.min(a), right.max(b));
                    parts += b - a;
                    had.copy_from_slice(line);
                }
            }
            if end == 0 {
                drop(data);
                return self.keep(img);
            }
            let (x0, y0, dw, dh) = (x0 as usize + left, y0 as usize + top, right - left, end - top);
            let mut bytes = Vec::with_capacity(dw * dh * 4);
            for line in data.chunks_exact(row).take(end).skip(top) {
                for p in line[left * 4..right * 4].chunks_exact(4) {
                    let p = u32::from_ne_bytes([p[0], p[1], p[2], p[3]]);
                    bytes.extend([(p >> 16) as u8, (p >> 8) as u8, p as u8, 255]);
                }
            }
            drop(data);
            self.keep(img);
            self.small.set(parts * 20 < w as usize * h as usize);
            self.ready.set(false);
            self.sent.set(Instant::now());
            let mut out = std::io::stdout().lock();
            let head = json!({ "t": "frame", "id": id, "w": w, "h": h, "x": x0, "y": y0, "dw": dw, "dh": dh, "len": bytes.len() });
            if writeln!(out, "{head}").and_then(|_| out.write_all(&bytes)).and_then(|_| out.flush()).is_err() {
                std::process::exit(0);
            }
        }

        /// A small thing that moves by itself, no hand at the page: an ornament, for which every
        /// picture of the page is made anew. A film is larger, and goes on as it is.
        fn apart(&self) -> Duration {
            if self.small.get() && self.touched.get().elapsed() > CALM { SLOW } else { APART }
        }

        /// For the next picture, unless none comes soon.
        fn keep(self: &Rc<Page>, img: cairo::ImageSurface) {
            self.spare.set(Some(img));
            self.kept.set(Instant::now());
            if !self.resting.replace(true) {
                let page = Rc::downgrade(self);
                glib::timeout_add_local(REST, move || {
                    let Some(p) = page.upgrade() else { return glib::ControlFlow::Break };
                    if p.kept.get().elapsed() < REST {
                        return glib::ControlFlow::Continue;
                    }
                    p.spare.set(None);
                    p.resting.set(false);
                    glib::ControlFlow::Break
                });
            }
        }

        /// Whether it is drawn, for as long as an agent does something in it out of sight: hidden,
        /// its timers sleep and no picture can be taken of it.
        pub fn stir(&self, on: bool) {
            self.busy.set(if on { self.busy.get() + 1 } else { self.busy.get() - 1 });
            self.touched.set(Instant::now());
            if !self.shown.get() {
                self.view.set_visible(self.busy.get() > 0);
            }
        }

        pub fn write_in(&self) {
            self.typed.set(true);
        }

        /// There is something to see: with the next picture GTK makes of it.
        fn unveil(&self) {
            if self.blank.replace(false) {
                self.last.borrow_mut().clear();
                // What was drawn until now isn't sent, what comes next is.
                self.dirty.set(None);
                self.view.queue_draw();
            }
        }

        fn resize(&self, m: &Value) {
            for k in ["w", "h", "scale"] {
                self.opened.borrow_mut()[k] = m[k].clone();
            }
            let n = |k: &str| m[k].as_f64().unwrap_or(0.0);
            let scale = n("scale").clamp(0.5, 8.0);
            let to = ((n("w") as i32).clamp(16, 8192), (n("h") as i32).clamp(16, 8192));
            if scale != self.scale.get() {
                self.scale.set(scale);
                self.larger();
            }
            if to != self.size.get() {
                self.size.set(to);
                self.last.borrow_mut().clear();
                let deep = self.deep.get();
                let (w, h) = ((to.0 + deep - 1) / deep, (to.1 + deep - 1) / deep);
                self.view.set_size_request(w, h);
                self.window.set_default_size(w, h);
                self.window.resize(w, h);
                self.dirty.set(None);
                self.view.queue_draw();
            }
        }

        fn larger(&self) {
            self.view.set_zoom_level(self.scale.get() * self.zoom.get() / self.deep.get() as f64);
        }

        fn info(&self, id: u64) {
            say(json!({ "t": "info", "id": id, "title": self.view.title().map(|t| t.to_string()), "url": self.view.uri().map(|t| t.to_string()), "loading": self.view.is_loading(), "back": self.view.can_go_back(), "on": self.view.can_go_forward() }));
        }

        /// An event of the hand's, put together by hand: there is no window of the system's for one
        /// to come from.
        fn event(&self, kind: gdk::EventType, fill: impl FnOnce(*mut gdk::ffi::GdkEvent, *mut gdk::ffi::GdkWindow)) {
            let Some(window) = self.view.window() else { return };
            let mut e = gdk::Event::new(kind);
            use glib::translate::{ToGlibPtr, ToGlibPtrMut};
            let raw: *mut gdk::ffi::GdkEvent = e.to_glib_none_mut().0;
            // SAFETY: an event of `kind`, whose fields `fill` sets are that kind's; the window is
            // given a reference, which the event lets go of.
            unsafe {
                let w: *mut gdk::ffi::GdkWindow = window.to_glib_full();
                (*raw).any.window = w;
                fill(raw, w);
                if let Some(seat) = gdk::Display::default().and_then(|d| d.default_seat()) {
                    let from = if matches!(kind, gdk::EventType::KeyPress | gdk::EventType::KeyRelease) { seat.keyboard() } else { seat.pointer() };
                    if let Some(d) = from {
                        gdk::ffi::gdk_event_set_device(raw, d.to_glib_none().0);
                    }
                }
            }
            self.view.event(&e);
        }

        fn mouse(&self, m: &Value) {
            let n = |k: &str| m[k].as_f64().unwrap_or(0.0);
            let deep = self.deep.get() as f64;
            let (x, y, b) = (n("x") / deep, n("y") / deep, n("b") as u32);
            let mods = n("mods") as u32;
            let mask = |b: u32| match b {
                1 => gdk::ffi::GDK_BUTTON1_MASK,
                2 => gdk::ffi::GDK_BUTTON2_MASK,
                3 => gdk::ffi::GDK_BUTTON3_MASK,
                _ => 0,
            };
            let state = mods | self.held.get();
            let time = (glib::monotonic_time() / 1000) as u32;
            match m["k"].as_str().unwrap_or_default() {
                "move" => self.event(gdk::EventType::MotionNotify, |e, _| unsafe {
                    let e = &mut (*e).motion;
                    (e.x, e.y, e.x_root, e.y_root, e.state, e.time) = (x, y, x, y, state, time);
                }),
                k @ ("down" | "up") => {
                    let down = k == "down";
                    self.event(if down { gdk::EventType::ButtonPress } else { gdk::EventType::ButtonRelease }, |e, _| unsafe {
                        let e = &mut (*e).button;
                        (e.x, e.y, e.x_root, e.y_root, e.state, e.time, e.button) = (x, y, x, y, state, time, b);
                    });
                    self.held.set(if down { self.held.get() | mask(b) } else { self.held.get() & !mask(b) });
                }
                "scroll" => self.event(gdk::EventType::Scroll, |e, _| unsafe {
                    let e = &mut (*e).scroll;
                    (e.x, e.y, e.x_root, e.y_root, e.state, e.time) = (x, y, x, y, state, time);
                    (e.direction, e.delta_x, e.delta_y) = (gdk::ffi::GDK_SCROLL_SMOOTH, n("dx"), n("dy"));
                }),
                "leave" => self.event(gdk::EventType::LeaveNotify, |e, _| unsafe {
                    let e = &mut (*e).crossing;
                    (e.x, e.y, e.state, e.time) = (-1.0, -1.0, state, time);
                }),
                _ => {}
            }
        }

        fn key(&self, m: &Value) {
            let mods = m["mods"].as_u64().unwrap_or(0) as u32;
            let name = m["key"].as_str().unwrap_or_default();
            let one = name.chars().next().filter(|c| c.len_utf8() == name.len());
            // SAFETY: `name` ends in a zero, and the keymap's list is freed as it asks.
            let (val, code) = unsafe {
                let c = std::ffi::CString::new(name).unwrap_or_default();
                let val = one.map_or_else(|| gdk::ffi::gdk_keyval_from_name(c.as_ptr()), |c| gdk::ffi::gdk_unicode_to_keyval(c as u32));
                let (mut keys, mut n) = (std::ptr::null_mut(), 0);
                let map = gdk::ffi::gdk_keymap_get_for_display(gdk::ffi::gdk_display_get_default());
                let mut code = 0;
                if gdk::ffi::gdk_keymap_get_entries_for_keyval(map, val, &mut keys, &mut n) != 0 {
                    code = if n > 0 { (*keys).keycode as u16 } else { 0 };
                    glib::ffi::g_free(keys as *mut _);
                }
                (val, code)
            };
            if val == 0 || val == 0xff_ffff {
                return;
            }
            for kind in [gdk::EventType::KeyPress, gdk::EventType::KeyRelease] {
                self.event(kind, |e, _| unsafe {
                    let e = &mut (*e).key;
                    (e.keyval, e.hardware_keycode, e.state, e.time) = (val, code, mods, (glib::monotonic_time() / 1000) as u32);
                });
            }
        }

        fn focus(&self, on: bool) {
            if on {
                self.view.grab_focus();
            }
            for w in [self.window.upcast_ref::<gtk::Widget>(), self.view.upcast_ref()] {
                let Some(window) = w.window() else { continue };
                let mut e = gdk::Event::new(gdk::EventType::FocusChange);
                use glib::translate::{ToGlibPtr, ToGlibPtrMut};
                // SAFETY: a focus event, its window given a reference of its own.
                unsafe {
                    let raw: *mut gdk::ffi::GdkEvent = e.to_glib_none_mut().0;
                    (*raw).focus_change.window = window.to_glib_full();
                    (*raw).focus_change.in_ = on as i16;
                }
                w.event(&e);
            }
        }
    }

    /// Pages don't fade into one another (Google's do): drawn without the graphics card, WebKit's
    /// process ends at the first (`FrameRenderer::graphicsLayerFactory`), and it has no setting for
    /// it. They change at once instead, as where a browser hasn't it. Said again before a page is
    /// left: it may have set its own sheets since.
    const NO_FADES: &str = "(() => {
        delete Document.prototype.startViewTransition;
        delete Element.prototype.startViewTransition;
        const none = new CSSStyleSheet();
        none.replaceSync('@view-transition { navigation: none }');
        const last = () => {
            const all = document.adoptedStyleSheets;
            if (all[all.length - 1] !== none) document.adoptedStyleSheets = [...all].filter((s) => s !== none).concat(none);
        };
        last();
        addEventListener('beforeunload', last);
    })()";

    fn open(id: u64, m: &Value, pages: &Pages, web: &WebContext, docs: &OnceCell<WebContext>, was: Option<&Asleep>) {
        let html = m["html"].as_str().map(around);
        let content = UserContentManager::new();
        content.add_script(&UserScript::new(NO_FADES, UserContentInjectedFrames::AllFrames, UserScriptInjectionTime::Start, &[], &[]));
        if let Some(w) = was.filter(|w| !w.kept.is_empty()) {
            // Before its own scripts look for it; those of a page gone to since find their own.
            let back = format!("(() => {{ try {{ const [of, all] = {}; if (location.origin === of && !sessionStorage.length) for (const [k, v] of all) sessionStorage.setItem(k, v); }} catch {{}} }})()", quoted_json(&w.kept));
            content.add_script(&UserScript::new(&back, UserContentInjectedFrames::TopFrame, UserScriptInjectionTime::Start, &[], &[]));
            content.add_script(&UserScript::new(&BACK.replace("KEPT", &quoted_json(&w.kept)), UserContentInjectedFrames::TopFrame, UserScriptInjectionTime::End, &[], &[]));
        }
        if html.is_some() {
            content.connect_script_message_received(Some("recursion"), move |_, r| told(id, &r.js_value().map(|v| v.to_string()).unwrap_or_default()));
            content.register_script_message_handler("recursion");
        }
        let view = WebView::builder().web_context(if html.is_some() { docs.get_or_init(|| context(&WebsiteDataManager::new_ephemeral())) } else { web }).user_content_manager(&content).build();
        if let Some(s) = WebViewExt::settings(&view) {
            s.set_hardware_acceleration_policy(HardwareAccelerationPolicy::Never);
            s.set_enable_developer_extras(false);
            // There is no window of the system's for it to fill.
            s.set_enable_fullscreen(false);
        }
        let window = gtk::OffscreenWindow::new();
        window.add(&view);
        let deep = Cell::new(view.scale_factor().max(1));
        let page = Rc::new(Page { deep, window, view, dirty: Cell::new(None), ready: Cell::new(true), sent: Cell::new(Instant::now() - APART), waiting: Cell::new(false), shown: Cell::new(m["hidden"] != true), blank: Cell::new(true), size: Cell::new((0, 0)), scale: Cell::new(0.0), zoom: Cell::new(1.0), menu: RefCell::new(None), asks: RefCell::new(None), held: Cell::new(0), last: RefCell::default(), spare: Cell::new(None), kept: Cell::new(Instant::now()), resting: Cell::new(false), small: Cell::new(false), touched: Cell::new(Instant::now()), doc: html.is_some(), opened: RefCell::new(m.clone()), typed: Cell::new(false), posted: Cell::new(false), sends: Cell::new(false), keyed: Cell::new(false), busy: Cell::new(0), error: RefCell::default(), asked: RefCell::default() });
        if let Some(w) = was {
            page.zoom.set(w.zoom);
        }
        page.resize(m);
        page.window.set_app_paintable(true);
        let weak = Rc::downgrade(&page);
        page.window.connect_draw(move |_, cr| {
            // What is new is all GTK is asked for: it is drawn once, straight into the picture sent
            // (`draw`), and never into this window, which no one sees.
            if let (Some(p), Ok((x0, y0, x1, y1))) = (weak.upgrade(), cr.clip_extents()) {
                let k = p.deep.get();
                let (x0, y0, x1, y1) = (x0.floor() as i32 * k, y0.floor() as i32 * k, x1.ceil() as i32 * k, y1.ceil() as i32 * k);
                let d = p.dirty.get().map_or((x0, y0, x1, y1), |d| (d.0.min(x0), d.1.min(y0), d.2.max(x1), d.3.max(y1)));
                p.dirty.set(Some(d));
                p.draw(id);
            }
            glib::Propagation::Stop
        });
        page.window.show_all();
        page.view.set_visible(page.shown.get());
        let v = &page.view;
        let tell = move |weak: &std::rc::Weak<Page>| weak.upgrade().map(|p| p.info(id));
        for what in ["title", "uri", "is-loading"] {
            let weak = Rc::downgrade(&page);
            v.connect_notify_local(Some(what), move |_, _| {
                tell(&weak);
            });
        }
        let weak = Rc::downgrade(&page);
        v.connect_load_changed(move |_, e| {
            if let Some(p) = weak.upgrade().filter(|_| e == LoadEvent::Committed) {
                p.typed.set(false);
                p.posted.set(p.sends.replace(false));
            }
            // A page is shown once it is all there, or soon after it began.
            if let Some(p) = weak.upgrade().filter(|p| p.blank.get()) {
                match e {
                    LoadEvent::Finished => p.unveil(),
                    LoadEvent::Committed => drop(glib::timeout_add_local_once(SOON, move || p.unveil())),
                    _ => {}
                }
            }
            if e == LoadEvent::Finished {
                say(json!({ "t": "loaded", "id": id }));
            }
        });
        let weak = Rc::downgrade(&page);
        v.connect_load_failed(move |_, _, url, e| {
            // One given up for another is no failure.
            if !e.matches(webkit2gtk::NetworkError::Cancelled) && !e.matches(webkit2gtk::PolicyError::FrameLoadInterruptedByPolicyChange) {
                if let Some(p) = weak.upgrade() {
                    *p.error.borrow_mut() = Some(e.message().to_string());
                }
                say(json!({ "t": "failed", "id": id, "url": url, "why": e.message() }));
            }
            true
        });
        v.connect_web_process_terminated(move |_, _| say(json!({ "t": "failed", "id": id, "url": "", "why": "gone" })));
        v.connect_context_menu(|_, _, _, _| true);
        v.connect_mouse_target_changed(move |_, hit, _| {
            use webkit2gtk::HitTestResultExt;
            let c = if hit.context_is_link() { "link" } else if hit.context_is_editable() || hit.context_is_selection() { "text" } else { "" };
            say(json!({ "t": "over", "id": id, "what": c }));
        });
        let weak = Rc::downgrade(&page);
        v.connect_show_option_menu(move |_, menu, _, at| {
            let Some(p) = weak.upgrade() else { return false };
            let k = p.deep.get();
            let all: Vec<Value> = (0..menu.n_items()).filter_map(|i| menu.item(i)).map(|mut i| json!({ "name": i.label().map(|l| l.to_string()), "group": i.is_group_label(), "on": i.is_enabled(), "now": i.is_selected() })).collect();
            say(json!({ "t": "options", "id": id, "x": at.x() * k, "y": at.y() * k, "w": at.width() * k, "h": at.height() * k, "all": all }));
            *p.menu.borrow_mut() = Some(menu.clone());
            true
        });
        // Asked in the window: WebKit's own box is out of the hand's reach, and the page waits for it.
        let weak = Rc::downgrade(&page);
        v.connect_script_dialog(move |_, d| {
            let Some(p) = weak.upgrade() else { return false };
            let kind = match d.dialog_type() {
                ScriptDialogType::Alert => "alert",
                ScriptDialogType::Prompt => "prompt",
                ScriptDialogType::BeforeUnloadConfirm => "leave",
                _ => "confirm",
            };
            if p.busy.get() > 0 && !p.shown.get() {
                // An agent's step, and nobody looks: no is the answer that does nothing.
                if kind != "leave" {
                    p.asked.borrow_mut().push(d.message().map(|t| t.to_string()).unwrap_or_default());
                }
                if matches!(d.dialog_type(), ScriptDialogType::Confirm | ScriptDialogType::BeforeUnloadConfirm) {
                    d.confirm_set_confirmed(kind == "leave");
                }
                return true;
            }
            let text = if kind == "prompt" { d.prompt_get_default_text() } else { None };
            say(json!({ "t": "asks", "id": id, "kind": kind, "text": d.message().map(|t| t.to_string()), "had": text.map(|t| t.to_string()) }));
            *p.asks.borrow_mut() = Some(d.clone());
            true
        });
        v.connect_authenticate(|_, r| {
            webkit2gtk::AuthenticationRequestExt::cancel(r);
            true
        });
        // A window of its own: in the same one, where the page is a browser's.
        v.connect_create(move |v, a| {
            // One a script opens tells its opener how it went ("Sign in with…"): a real one.
            if html_free(v) && a.clone().navigation_type() != NavigationType::LinkClicked {
                return Some(popup(v).upcast());
            }
            let url = a.clone().request().and_then(|r| r.uri());
            match url {
                Some(u) if html_free(v) => v.load_uri(&u),
                Some(u) => say(json!({ "t": "link", "id": id, "url": u.as_str() })),
                None => {}
            }
            None
        });
        let doc = html.is_some();
        let weak = Rc::downgrade(&page);
        v.connect_decide_policy(move |_, d, kind| {
            let nav = d.downcast_ref::<NavigationPolicyDecision>();
            if let (PolicyDecisionType::NavigationAction, Some(p), Some(mut a)) = (kind, weak.upgrade(), nav.and_then(|n| n.navigation_action())) {
                // Sent on from there, it is a page like any other.
                match a.request().and_then(|r| r.http_method()) {
                    Some(m) if m != "GET" => p.sends.set(true),
                    _ if a.is_redirect() => p.sends.set(false),
                    _ => {}
                }
            }
            let url = nav.and_then(|n| n.navigation_action()).and_then(|a| a.request()).and_then(|r| r.uri()).map(|u| u.to_string()).unwrap_or_default();
            if kind == PolicyDecisionType::Response {
                let r = d.downcast_ref::<webkit2gtk::ResponsePolicyDecision>();
                if r.is_some_and(|r| !r.is_mime_type_supported()) && !doc {
                    d.download();
                    return true;
                }
                return false;
            }
            let own = url.is_empty() || url.starts_with("about:");
            let web = url.starts_with("http://") || url.starts_with("https://");
            if doc && !own {
                // A document stays what it is: its links open elsewhere.
                d.ignore();
                let by_hand = nav.and_then(|n| n.navigation_action()).is_some_and(|a| a.is_user_gesture());
                if web && by_hand {
                    say(json!({ "t": "link", "id": id, "url": url }));
                }
                return true;
            }
            if !doc && !own && !web && !["blob:", "data:", "file:"].iter().any(|s| url.starts_with(s)) {
                d.ignore();
                return true;
            }
            false
        });
        match html {
            Some(h) => {
                v.load_html(&h, None);
            }
            None => {
                let there = was.and_then(|w| w.state.as_ref()).and_then(|state| {
                    v.restore_session_state(state);
                    webkit2gtk::BackForwardListExt::current_item(&v.back_forward_list()?)
                });
                match (there, was) {
                    (Some(i), _) => v.go_to_back_forward_list_item(&i),
                    (None, Some(w)) if !w.url.is_empty() => v.load_uri(&w.url),
                    _ => v.load_uri(m["url"].as_str().unwrap_or("about:blank")),
                }
            }
        }
        pages.borrow_mut().insert(id, page);
    }

    /// A window of the system's for what a page's script opens, closed with it.
    fn popup(of: &WebView) -> WebView {
        let view = WebView::builder().related_view(of).build();
        if let Some(s) = WebViewExt::settings(&view) {
            s.set_hardware_acceleration_policy(HardwareAccelerationPolicy::Never);
            s.set_enable_fullscreen(false);
        }
        if let Some(c) = view.user_content_manager() {
            c.add_script(&UserScript::new(NO_FADES, UserContentInjectedFrames::AllFrames, UserScriptInjectionTime::Start, &[], &[]));
        }
        let window = gtk::Window::new(gtk::WindowType::Toplevel);
        window.set_title("Recursion");
        window.set_default_size(520, 680);
        window.add(&view);
        view.connect_ready_to_show(|v| {
            if let (Some(w), Some(p)) = (v.toplevel().and_then(|t| t.downcast::<gtk::Window>().ok()), v.window_properties()) {
                use webkit2gtk::WindowPropertiesExt;
                let g = p.geometry();
                if g.width() > 100 && g.height() > 100 {
                    w.resize(g.width(), g.height());
                }
                w.show_all();
                w.present();
            }
        });
        view.connect_title_notify(|v| {
            if let (Some(w), Some(t)) = (v.toplevel().and_then(|t| t.downcast::<gtk::Window>().ok()), v.title()) {
                w.set_title(&t);
            }
        });
        let weak = window.downgrade();
        view.connect_close(move |_| {
            if let Some(w) = weak.upgrade() {
                w.close();
            }
        });
        view
    }

    /// A browser's page, which goes where it likes; a document has no address.
    fn html_free(v: &WebView) -> bool {
        v.uri().is_some_and(|u| !u.starts_with("about:"))
    }

    fn act(m: &Value, pages: &Pages, web: &WebContext, docs: &OnceCell<WebContext>) {
        let id = m["id"].as_u64().unwrap_or(0);
        let what = m["t"].as_str().unwrap_or_default();
        if what == "open" {
            if let Some(p) = pages.borrow_mut().remove(&id) {
                // SAFETY: nothing holds it but what goes with it.
                unsafe { p.window.destroy() };
            }
            ASLEEP.with(|a| a.borrow_mut().remove(&id));
            return open(id, m, pages, web, docs, None);
        }
        // Asleep it takes in what it is to be, and wakes to be seen or to go somewhere.
        if let Some(mut w) = ASLEEP.with(|a| a.borrow_mut().remove(&id)) {
            match what {
                "close" => return,
                "size" => {
                    for k in ["w", "h", "scale"] {
                        w.opened[k] = m[k].clone();
                    }
                }
                "zoom" => w.zoom = m["to"].as_f64().unwrap_or(1.0).clamp(0.25, 5.0),
                _ => {}
            }
            if what == "go" || what == "agent" || (what == "show" && m["on"] == true) {
                w.opened["hidden"] = (what == "agent").into();
                open(id, &w.opened.clone(), pages, web, docs, Some(&w));
            } else {
                ASLEEP.with(|a| a.borrow_mut().insert(id, w));
                return;
            }
            if what == "show" {
                return;
            }
        }
        let Some(p) = pages.borrow().get(&id).cloned() else { return };
        if what != "got" && p.touched.replace(Instant::now()).elapsed() > CALM && p.waiting.replace(false) {
            // It doesn't wait out the longer rest.
            p.draw(id);
        }
        match what {
            "close" => {
                pages.borrow_mut().remove(&id);
                // SAFETY: as above.
                unsafe { p.window.destroy() };
            }
            "size" => p.resize(m),
            "got" => {
                p.ready.set(true);
                p.draw(id);
            }
            "show" => {
                // Out of sight it stands still.
                let on = m["on"] == true;
                p.shown.set(on);
                p.view.set_visible(on || p.busy.get() > 0);
                if on {
                    // By GTK, once it has its place again: nothing can be drawn of it before.
                    p.dirty.set(None);
                    p.view.queue_draw();
                } else {
                    p.touched.set(Instant::now());
                }
            }
            "nap" => nap(id, m["pressed"] == true, pages),
            "agent" => crate::agent::step(p, m),
            "mouse" => {
                // A document is only as it was opened when it wakes.
                if p.doc && m["k"] != "move" {
                    p.typed.set(true);
                }
                p.mouse(m);
            }
            "key" => {
                // A letter, or in a document whatever may have changed it.
                p.keyed.set(true);
                if p.doc || m["key"].as_str().is_some_and(|k| k.chars().count() == 1 || k == "BackSpace") && m["mods"].as_u64().unwrap_or(0) & 12 == 0 {
                    p.typed.set(true);
                }
                p.key(m);
            }
            "focus" => p.focus(m["on"] == true),
            "text" => {
                p.typed.set(true);
                p.keyed.set(true);
                p.view.execute_editing_command_with_argument("InsertText", m["text"].as_str().unwrap_or_default());
            }
            "edit" => {
                p.typed.set(true);
                p.view.execute_editing_command(m["what"].as_str().unwrap_or_default());
            }
            "zoom" => {
                p.zoom.set(m["to"].as_f64().unwrap_or(1.0).clamp(0.25, 5.0));
                p.larger();
            }
            "copy" => p.view.evaluate_javascript("String(getSelection())", None, None, gtk::gio::Cancellable::NONE, move |r| {
                if let Some(text) = r.ok().map(|v| v.to_string()).filter(|t| !t.is_empty()) {
                    say(json!({ "t": "said", "id": id, "what": { "action": "copy", "data": text } }));
                }
            }),
            "choose" => {
                if let Some(menu) = p.menu.take() {
                    if let Some(i) = m["at"].as_u64() {
                        menu.activate_item(i as u32);
                    }
                    menu.close();
                }
            }
            "answer" => {
                if let Some(d) = p.asks.take() {
                    match d.dialog_type() {
                        ScriptDialogType::Alert => {}
                        ScriptDialogType::Prompt => {
                            if let Some(t) = m["text"].as_str().filter(|_| m["yes"] == true) {
                                d.prompt_set_text(t);
                            }
                        }
                        _ => d.confirm_set_confirmed(m["yes"] == true),
                    }
                    d.close();
                }
            }
            "go" => match m["to"].as_str().unwrap_or_default() {
                "back" => p.view.go_back(),
                "on" => p.view.go_forward(),
                "again" => p.view.reload(),
                "stop" => p.view.stop_loading(),
                url => p.view.load_uri(url),
            },
            _ => {}
        }
    }

    extern "C" {
        fn mallopt(what: std::ffi::c_int, to: std::ffi::c_int) -> std::ffi::c_int;
    }

    /// A page past this many MB lets go of what it can make again (pictures, scripts read, garbage);
    /// it is never ended for it.
    const ENOUGH: u32 = 300;

    fn context(data: &WebsiteDataManager) -> WebContext {
        let mut m = webkit2gtk::MemoryPressureSettings::new();
        m.set_memory_limit(ENOUGH);
        m.set_poll_interval(5.0);
        WebContext::builder().website_data_manager(data).memory_pressure_settings(&m).build()
    }

    pub fn main() {
        // No scale but the one told, no input method but the window's, and what is said on stdout is
        // for the window alone.
        std::env::set_var("GDK_SCALE", "1");
        std::env::set_var("GDK_DPI_SCALE", "1");
        std::env::set_var("GTK_IM_MODULE", "gtk-im-context-simple");
        if let Err(e) = gtk::init() {
            eprintln!("recursion-web: {e}");
            std::process::exit(1);
        }
        // Under X11, GTK asks where the pointer is in a window that is no window of X's, and by itself
        // ends the program for the answer.
        // SAFETY: after `init`; never taken back.
        unsafe { gdk::ffi::gdk_error_trap_push() };
        let kept = std::env::args().nth(1).unwrap_or_default();
        // What GTK and the pictures leave behind goes back to the system at once.
        // SAFETY: one of the allocator's settings, before there is a second thread.
        unsafe { mallopt(-3, 1 << 20) };
        let docs = Rc::new(OnceCell::new());
        let web = if kept.is_empty() {
            context(&WebsiteDataManager::new_ephemeral())
        } else {
            let web = context(&WebsiteDataManager::builder().base_data_directory(format!("{kept}/data")).base_cache_directory(format!("{kept}/cache")).build());
            if let Some(c) = web.cookie_manager() {
                c.set_persistent_storage(&format!("{kept}/data/cookies.sqlite"), webkit2gtk::CookiePersistentStorage::Sqlite);
            }
            web
        };
        downloads(&web);
        let pages: Pages = Default::default();
        #[allow(deprecated)] // One channel is no reason for a crate more.
        let (tx, rx) = glib::MainContext::channel::<Option<Value>>(glib::Priority::DEFAULT);
        std::thread::spawn(move || {
            for line in std::io::stdin().lock().lines().map_while(Result::ok) {
                if let Ok(m) = serde_json::from_str(&line) {
                    let _ = tx.send(Some(m));
                }
            }
            let _ = tx.send(None);
        });
        rx.attach(None, move |m| {
            match m {
                Some(m) => act(&m, &pages, &web, &docs),
                // The window is gone.
                None => gtk::main_quit(),
            }
            glib::ControlFlow::Continue
        });
        say(json!({ "t": "here" }));
        gtk::main();
    }
}
