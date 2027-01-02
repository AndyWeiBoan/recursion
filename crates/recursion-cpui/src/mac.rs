//! WebKit's pages on the Mac: its own views, laid over the window where the pages have their place.
//! They are drawn, scrolled and written in by the system; what the window paints over one (a menu, a
//! dialog) is cut out of it, with a picture of the page under it. What is said and told is as with
//! ../recursion-web, which draws them elsewhere.

use base64::Engine;
use block2::{DynBlock, RcBlock};
use cpui::{Key, KeyCode, Mods, Shortcut, Waker};
use dispatch2::{DispatchQueue, DispatchTime};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, NSObject, NSObjectProtocol, ProtocolObject, Sel};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly, Message};
use objc2_app_kit::{NSApplication, NSBackingStoreType, NSEvent, NSEventModifierFlags, NSEventType, NSImage, NSMenu, NSMenuItem, NSOpenPanel, NSView, NSWindow, NSWindowStyleMask};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_core_graphics::{CGBitmapContextCreate, CGColorSpace, CGContext, CGMutablePath};
use objc2_foundation::{ns_string, NSArray, NSDictionary, NSError, NSHTTPURLResponse, NSKeyValueObservingOptions, NSNumber, NSObjectNSKeyValueObserverRegistration, NSPoint, NSProcessInfo, NSRect, NSSize, NSString, NSURLRequest, NSURLResponse, NSURL};
use objc2_quartz_core::{kCAFillRuleEvenOdd, CAShapeLayer};
use objc2_web_kit::*;
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc::{channel, Sender};
use std::time::{Duration, Instant};

const BRIDGE: &str = include_str!("../../recursion-web/src/bridge.html");
const AROUND: &str = include_str!("../../recursion-web/src/around.html");
const LEAVING: &str = include_str!("../../recursion-web/src/leaving.js");
const BACK: &str = include_str!("../../recursion-web/src/back.js");
const PAGE: &str = include_str!("../../recursion-web/src/agent_page.js");
/// How long a page that is still coming is held back.
const SOON: u64 = 300;
/// Screenshots are at most this many dots wide.
const SHOT: f64 = 1280.0;
/// The daemon waits 75 s for a step.
const LONGEST: Duration = Duration::from_secs(60);
const WATCHED: [&str; 5] = ["title", "URL", "loading", "canGoBack", "canGoForward"];

/// Where a page is to be, in the window's dots.
#[derive(Clone, PartialEq)]
struct Spot {
    at: [f64; 4],
    /// What is to be seen of it, and what is painted over that: x, y, width, height, radius.
    clip: [f64; 4],
    holes: Vec<[f64; 5]>,
    scale: f64,
}

enum Answer {
    Alert(RcBlock<dyn Fn()>),
    Yes(RcBlock<dyn Fn(Bool)>),
    Words(RcBlock<dyn Fn(*mut NSString)>),
}

impl Answer {
    fn give(self, yes: bool, words: &str) {
        match self {
            Answer::Alert(b) => b.call(()),
            Answer::Yes(b) => b.call((Bool::new(yes),)),
            Answer::Words(b) => {
                let words = yes.then(|| NSString::from_str(words));
                b.call((words.as_ref().map_or(std::ptr::null_mut(), |w| Retained::as_ptr(w) as *mut _),));
            }
        }
    }
}

struct Page {
    id: u64,
    holder: Retained<Holder>,
    view: Retained<Sheet>,
    eye: Retained<Eye>,
    doc: bool,
    opened: Value,
    spot: RefCell<Option<Spot>>,
    /// Nothing worth seeing is drawn yet.
    blank: Cell<bool>,
    /// All of it is painted over: its picture stands for it.
    veiled: Cell<bool>,
    shown: Cell<bool>,
    typed: Cell<bool>,
    keyed: Cell<bool>,
    posted: Cell<bool>,
    sends: Cell<bool>,
    busy: Cell<u32>,
    error: RefCell<Option<String>>,
    asked: RefCell<Vec<String>>,
    asks: RefCell<Option<Answer>>,
    /// What the other button was pressed on in a document.
    pick: RefCell<String>,
}

struct Asleep {
    opened: Value,
    state: Option<Retained<AnyObject>>,
    url: String,
    kept: String,
}

struct Kit {
    pages: HashMap<u64, Rc<Page>>,
    asleep: HashMap<u64, Asleep>,
    /// What documents keep goes with the window; what sites do stays, unless this is a try.
    docs: Retained<WKWebsiteDataStore>,
    sites: Retained<WKWebsiteDataStore>,
    /// Downloads outlive the page they came of.
    common: Retained<Eye>,
    saving: HashMap<usize, (Retained<WKDownload>, PathBuf)>,
    popups: Vec<Retained<NSWindow>>,
}

thread_local! {
    static KIT: RefCell<Option<Kit>> = const { RefCell::new(None) };
    static OUT: RefCell<Option<(Sender<(Value, Vec<u8>)>, Waker)>> = const { RefCell::new(None) };
}

fn say_with(m: Value, bytes: Vec<u8>) {
    OUT.with(|o| {
        if let Some((to, waker)) = &*o.borrow() {
            if to.send((m, bytes)).is_ok() {
                waker.wake();
            }
        }
    });
}

fn say(m: Value) {
    say_with(m, vec![]);
}

fn page(id: u64) -> Option<Rc<Page>> {
    KIT.with(|k| k.borrow().as_ref()?.pages.get(&id).cloned())
}

fn kit<T>(f: impl FnOnce(&mut Kit) -> T) -> Option<T> {
    KIT.with(|k| k.borrow_mut().as_mut().map(f))
}

/// What is only ever touched on the main thread, and run there.
struct Main<T>(T);
// SAFETY: made on the main thread, and taken out again there alone (`later`).
unsafe impl<T> Send for Main<T> {}

/// On the main thread, once what goes on there now is through and `ms` have passed.
fn later(ms: u64, f: impl FnOnce() + 'static) {
    let f = Main(f);
    let run = move || {
        let f = f;
        (f.0)()
    };
    if ms == 0 {
        DispatchQueue::main().exec_async(run);
    } else if let Ok(at) = DispatchTime::try_from(Duration::from_millis(ms)) {
        let _ = DispatchQueue::main().after(at, run);
    }
}

/// The window's own view: winit's, which AccessKit makes one of its own of.
fn window_view(mtm: MainThreadMarker) -> Option<Retained<NSView>> {
    NSApplication::sharedApplication(mtm).windows().iter().filter_map(|w| w.contentView()).find(|v| v.class().name().to_string_lossy().contains("WinitView"))
}

fn text(s: Option<Retained<NSString>>) -> String {
    s.map(|s| s.to_string()).unwrap_or_default()
}

fn url_of(v: &WKWebView) -> String {
    // SAFETY: a plain property.
    unsafe { v.URL() }.and_then(|u| u.absoluteString()).map(|s| s.to_string()).unwrap_or_default()
}

/// The bridge first in its <head>, a doctype before it kept.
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
    AROUND.replace("SRC", &json!(bridged(html)).to_string().replace("</", "<\\/").replace("<!--", "<\\!--"))
}

/// Sites that know Safari alone would turn it away: it is Safari's engine, as old as the system is, and
/// what it says is what they take it to be able to do.
fn like_safari() -> String {
    let v = NSProcessInfo::processInfo().operatingSystemVersion();
    // They have gone by the same number since macOS 26.
    let major = if v.majorVersion < 26 { v.majorVersion + 3 } else { v.majorVersion };
    format!("Version/{major}.{} Safari/605.1.15", v.minorVersion)
}

/// A name in the Downloads folder that isn't taken.
fn room(name: &str) -> PathBuf {
    let name = std::path::Path::new(name).file_name().and_then(|n| n.to_str()).filter(|n| !n.starts_with('.')).unwrap_or("download");
    let dir = PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join("Downloads");
    let (stem, end) = name.rsplit_once('.').map_or((name, String::new()), |(a, b)| (a, format!(".{b}")));
    (0..).map(|n| dir.join(if n == 0 { name.to_string() } else { format!("{stem} ({n}){end}") })).find(|p| !p.exists()).expect("some name is free")
}

/// A key's shortcut, as the window has them.
fn shortcut(e: &NSEvent) -> Option<Shortcut> {
    let f = e.modifierFlags();
    let has = |m| f.contains(m);
    let mods = Mods { cmd: has(NSEventModifierFlags::Command), ctrl: has(NSEventModifierFlags::Control), alt: has(NSEventModifierFlags::Option), shift: has(NSEventModifierFlags::Shift) };
    let c = text(e.charactersIgnoringModifiers()).chars().next()?;
    let key = match c {
        '\t' | '\u{19}' => KeyCode::Named(Key::Tab),
        '\r' => KeyCode::Named(Key::Enter),
        '\u{1b}' => KeyCode::Named(Key::Escape),
        '\u{f700}' => KeyCode::Named(Key::Up),
        '\u{f701}' => KeyCode::Named(Key::Down),
        '\u{f702}' => KeyCode::Named(Key::Left),
        '\u{f703}' => KeyCode::Named(Key::Right),
        c => KeyCode::Char(c.to_ascii_lowercase()),
    };
    Some(Shortcut { mods, key })
}

struct Whose {
    id: u64,
    /// Where nothing of the page is, in its own points: a press there is the window's.
    holes: RefCell<Vec<CGRect>>,
}

define_class!(
    /// What a page's view is in: as large as its place, and not there where something is over it.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Whose]
    struct Holder;

    impl Holder {
        #[unsafe(method(isFlipped))]
        fn flipped(&self) -> bool {
            true
        }

        #[unsafe(method_id(hitTest:))]
        fn hit(&self, at: NSPoint) -> Option<Retained<NSView>> {
            self.pressed_at(at)
        }

        /// The window's shortcuts stay the window's; those of editing have no menu here to come from.
        #[unsafe(method(performKeyEquivalent:))]
        fn key(&self, e: &NSEvent) -> bool {
            self.shortcut(e)
        }
    }
);

/// A key pressed in a page that is the window's: pressed there, and let go.
fn hand_over(e: &NSEvent, mtm: MainThreadMarker) {
    let Some(v) = window_view(mtm) else { return };
    v.keyDown(e);
    let chars = e.characters().unwrap_or_default();
    let up = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
        NSEventType::KeyUp,
        e.locationInWindow(),
        NSEventModifierFlags::empty(),
        e.timestamp(),
        e.windowNumber(),
        None,
        &chars,
        &e.charactersIgnoringModifiers().unwrap_or_default(),
        false,
        e.keyCode(),
    );
    if let Some(up) = up {
        v.keyUp(&up);
    }
}

define_class!(
    #[unsafe(super(WKWebView))]
    #[thread_kind = MainThreadOnly]
    #[ivars = u64]
    struct Sheet;

    impl Sheet {
        #[unsafe(method(becomeFirstResponder))]
        fn begins(&self) -> bool {
            // SAFETY: the view's own.
            let is: bool = unsafe { msg_send![super(self), becomeFirstResponder] };
            if is {
                say(json!({ "t": "focused", "id": *self.ivars() }));
            }
            is
        }

        #[unsafe(method(keyDown:))]
        fn key(&self, e: &NSEvent) {
            if let Some(p) = page(*self.ivars()) {
                let c = text(e.charactersIgnoringModifiers()).chars().next().unwrap_or('\0');
                // Not the arrows and the like.
                if p.doc || !('\u{f700}'..='\u{f8ff}').contains(&c) && !matches!(c, '\t' | '\u{1b}' | ' ') {
                    p.typed.set(true);
                }
                p.keyed.set(true);
            }
            // SAFETY: the view's own.
            unsafe { msg_send![super(self), keyDown: e] }
        }

        #[unsafe(method(mouseDown:))]
        fn press(&self, e: &NSEvent) {
            if let Some(p) = page(*self.ivars()) {
                if p.doc {
                    p.typed.set(true);
                }
                // Something is open over it, which a press beside it closes: the window's to know.
                if p.spot.borrow().as_ref().is_some_and(|s| !s.holes.is_empty()) {
                    if let Some(v) = window_view(self.mtm()) {
                        v.mouseDown(e);
                        v.mouseUp(e);
                    }
                }
            }
            // SAFETY: the view's own.
            unsafe { msg_send![super(self), mouseDown: e] }
        }

        /// A document has nowhere to go back to, and is loaded again by the window.
        #[unsafe(method(willOpenMenu:withEvent:))]
        fn menu(&self, menu: &NSMenu, e: &NSEvent) {
            // SAFETY: the view's own.
            unsafe { msg_send![super(self), willOpenMenu: menu, withEvent: e] }
            let Some(p) = page(*self.ivars()).filter(|p| p.doc) else { return };
            for i in menu.itemArray().iter() {
                // SAFETY: a plain property.
                let name: Option<Retained<NSString>> = unsafe { msg_send![&i, identifier] };
                if ["Reload", "GoBack", "GoForward"].iter().any(|w| text(name.clone()).ends_with(w)) {
                    menu.removeItem(&i);
                }
            }
            menu.addItem(&item(tr!("重新載入"), sel!(again:), &p.eye));
        }
    }
);

fn item(title: impl std::fmt::Display, act: Sel, eye: &Eye) -> Retained<NSMenuItem> {
    let i = NSMenuItem::new(eye.mtm());
    i.setTitle(&NSString::from_str(&title.to_string()));
    // SAFETY: `eye` has a method of each name given here; the page, which holds it, outlives its menu.
    unsafe {
        i.setAction(Some(act));
        i.setTarget(Some(eye));
    }
    i
}

define_class!(
    /// Who a page tells what goes on in it.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = u64]
    struct Eye;

    unsafe impl NSObjectProtocol for Eye {}

    impl Eye {
        #[unsafe(method(observeValueForKeyPath:ofObject:change:context:))]
        fn seen(&self, _: Option<&NSString>, _: Option<&AnyObject>, _: Option<&NSDictionary>, _: *mut std::ffi::c_void) {
            if let Some(p) = page(*self.ivars()) {
                p.info();
            }
        }

        #[unsafe(method(again:))]
        fn again(&self, _: Option<&AnyObject>) {
            say(json!({ "t": "menu", "id": *self.ivars(), "what": "again" }));
        }

        #[unsafe(method(quote:))]
        fn quote(&self, _: Option<&AnyObject>) {
            say(json!({ "t": "menu", "id": *self.ivars(), "what": "quote" }));
        }

        #[unsafe(method(take:))]
        fn take(&self, _: Option<&AnyObject>) {
            if let Some(p) = page(*self.ivars()) {
                say(json!({ "t": "said", "id": p.id, "what": { "action": "copy", "data": *p.pick.borrow() } }));
            }
        }
    }

    unsafe impl WKScriptMessageHandler for Eye {
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn told(&self, _: &WKUserContentController, m: &WKScriptMessage) {
            // SAFETY: a plain property.
            let body = unsafe { m.body() };
            let Some(m) = body.downcast_ref::<NSString>().and_then(|s| serde_json::from_str::<Value>(&s.to_string()).ok()) else { return };
            let id = *self.ivars();
            if m["action"] == "download" {
                let to = room(m["name"].as_str().unwrap_or_default());
                let data = base64::engine::general_purpose::STANDARD.decode(m["data"].as_str().unwrap_or_default()).unwrap_or_default();
                return say(match std::fs::write(&to, data) {
                    Ok(()) => json!({ "t": "saved", "id": id, "path": to.to_string_lossy() }),
                    Err(e) => json!({ "t": "saved", "id": id, "error": e.to_string() }),
                });
            }
            let Some(p) = page(id) else { return };
            let picked = m["action"] == "pick";
            if picked {
                *p.pick.borrow_mut() = m["text"].as_str().unwrap_or_default().into();
            }
            let image = m["image"].is_object();
            say(json!({ "t": "said", "id": id, "what": m }));
            if picked {
                // Not from within the page's own call.
                later(0, move || {
                    let menu = NSMenu::new(p.eye.mtm());
                    menu.addItem(&item(if image { tr!("回覆這張圖片") } else { tr!("引用回覆") }, sel!(quote:), &p.eye));
                    if !image {
                        menu.addItem(&item(tr!("複製選取的字"), sel!(take:), &p.eye));
                    }
                    menu.addItem(&NSMenuItem::separatorItem(p.eye.mtm()));
                    menu.addItem(&item(tr!("重新載入"), sel!(again:), &p.eye));
                    menu.popUpMenuPositioningItem_atLocation_inView(None, NSEvent::mouseLocation(), None);
                });
            }
        }
    }

    unsafe impl WKNavigationDelegate for Eye {
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn may_go(&self, _: &WKWebView, a: &WKNavigationAction, done: &DynBlock<dyn Fn(WKNavigationActionPolicy)>) {
            done.call((self.goes(a),));
        }

        #[unsafe(method(webView:decidePolicyForNavigationResponse:decisionHandler:))]
        fn may_show(&self, _: &WKWebView, r: &WKNavigationResponse, done: &DynBlock<dyn Fn(WKNavigationResponsePolicy)>) {
            // SAFETY: plain properties.
            let (can, answer) = unsafe { (r.canShowMIMEType(), r.response()) };
            let attached = answer.downcast_ref::<NSHTTPURLResponse>().and_then(|h| h.valueForHTTPHeaderField(ns_string!("Content-Disposition"))).is_some_and(|d| d.to_string().trim_start().to_ascii_lowercase().starts_with("attachment"));
            let doc = page(*self.ivars()).is_some_and(|p| p.doc);
            done.call((if (!can || attached) && !doc { WKNavigationResponsePolicy::Download } else { WKNavigationResponsePolicy::Allow },));
        }

        #[unsafe(method(webView:navigationAction:didBecomeDownload:))]
        fn action_saves(&self, _: &WKWebView, _: &WKNavigationAction, d: &WKDownload) {
            saves(d);
        }

        #[unsafe(method(webView:navigationResponse:didBecomeDownload:))]
        fn response_saves(&self, _: &WKWebView, _: &WKNavigationResponse, d: &WKDownload) {
            saves(d);
        }

        #[unsafe(method(webView:didCommitNavigation:))]
        fn commits(&self, _: &WKWebView, _: Option<&WKNavigation>) {
            let Some(p) = page(*self.ivars()) else { return };
            p.typed.set(false);
            p.posted.set(p.sends.replace(false));
            // Shown once it is all there, or soon after it began.
            later(SOON, move || p.unveil());
        }

        #[unsafe(method(webView:didFinishNavigation:))]
        fn finishes(&self, v: &WKWebView, _: Option<&WKNavigation>) {
            let Some(p) = page(*self.ivars()) else {
                // SAFETY: a plain property.
                if let (Some(w), Some(t)) = (v.window(), unsafe { v.title() }) {
                    w.setTitle(&t);
                }
                return;
            };
            p.unveil();
            say(json!({ "t": "loaded", "id": p.id }));
        }

        #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
        fn fails(&self, _: &WKWebView, _: Option<&WKNavigation>, e: &NSError) {
            self.failed(e);
        }

        #[unsafe(method(webView:didFailNavigation:withError:))]
        fn fails_late(&self, _: &WKWebView, _: Option<&WKNavigation>, e: &NSError) {
            self.failed(e);
        }

        #[unsafe(method(webViewWebContentProcessDidTerminate:))]
        fn gone(&self, _: &WKWebView) {
            say(json!({ "t": "failed", "id": *self.ivars(), "url": "", "why": "gone" }));
        }
    }

    unsafe impl WKUIDelegate for Eye {
        #[unsafe(method_id(webView:createWebViewWithConfiguration:forNavigationAction:windowFeatures:))]
        fn opens(&self, v: &WKWebView, conf: &WKWebViewConfiguration, a: &WKNavigationAction, f: &WKWindowFeatures) -> Option<Retained<WKWebView>> {
            // SAFETY: plain properties.
            let (by_link, request) = unsafe { (a.navigationType() == WKNavigationType::LinkActivated, a.request()) };
            let url = request.URL().and_then(|u| u.absoluteString()).map(|u| u.to_string()).unwrap_or_default();
            match page(*self.ivars()) {
                Some(p) if p.doc => {
                    if crate::web::on_net(&url) {
                        say(json!({ "t": "link", "id": p.id, "url": url }));
                    }
                    None
                }
                Some(_) if by_link => {
                    // SAFETY: the page itself goes there.
                    unsafe { v.loadRequest(&request) };
                    None
                }
                // One a script opens tells its opener how it went ("Sign in with…"): a real one.
                _ => Some(popup(conf, f, self.mtm())),
            }
        }

        #[unsafe(method(webViewDidClose:))]
        fn closes(&self, v: &WKWebView) {
            if *self.ivars() == 0 {
                if let Some(w) = v.window() {
                    w.close();
                }
            }
        }

        #[unsafe(method(webView:runJavaScriptAlertPanelWithMessage:initiatedByFrame:completionHandler:))]
        fn alerts(&self, _: &WKWebView, m: &NSString, _: &WKFrameInfo, done: &DynBlock<dyn Fn()>) {
            self.asks("alert", m, None, Answer::Alert(done.copy()));
        }

        #[unsafe(method(webView:runJavaScriptConfirmPanelWithMessage:initiatedByFrame:completionHandler:))]
        fn confirms(&self, _: &WKWebView, m: &NSString, _: &WKFrameInfo, done: &DynBlock<dyn Fn(Bool)>) {
            self.asks("confirm", m, None, Answer::Yes(done.copy()));
        }

        #[unsafe(method(webView:runJavaScriptTextInputPanelWithPrompt:defaultText:initiatedByFrame:completionHandler:))]
        fn prompts(&self, _: &WKWebView, m: &NSString, had: Option<&NSString>, _: &WKFrameInfo, done: &DynBlock<dyn Fn(*mut NSString)>) {
            self.asks("prompt", m, had, Answer::Words(done.copy()));
        }

        #[unsafe(method(webView:requestMediaCapturePermissionForOrigin:initiatedByFrame:type:decisionHandler:))]
        fn listens(&self, _: &WKWebView, _: &WKSecurityOrigin, _: &WKFrameInfo, _: WKMediaCaptureType, done: &DynBlock<dyn Fn(WKPermissionDecision)>) {
            done.call((WKPermissionDecision::Deny,));
        }

        #[unsafe(method(webView:runOpenPanelWithParameters:initiatedByFrame:completionHandler:))]
        fn takes(&self, _: &WKWebView, how: &WKOpenPanelParameters, _: &WKFrameInfo, done: &DynBlock<dyn Fn(*mut NSArray<NSURL>)>) {
            let panel = NSOpenPanel::openPanel(self.mtm());
            // SAFETY: plain properties.
            unsafe {
                panel.setAllowsMultipleSelection(how.allowsMultipleSelection());
                panel.setCanChooseDirectories(how.allowsDirectories());
            }
            let (done, of) = (done.copy(), panel.clone());
            panel.beginWithCompletionHandler(&RcBlock::new(move |r| {
                let urls = (r == objc2_app_kit::NSModalResponseOK).then(|| of.URLs());
                done.call((urls.as_ref().map_or(std::ptr::null_mut(), |u| Retained::as_ptr(u) as *mut _),));
            }));
        }
    }

    unsafe impl WKDownloadDelegate for Eye {
        #[unsafe(method(download:decideDestinationUsingResponse:suggestedFilename:completionHandler:))]
        fn whereto(&self, d: &WKDownload, _: &NSURLResponse, name: &NSString, done: &DynBlock<dyn Fn(*mut NSURL)>) {
            let to = room(&name.to_string());
            let url = NSURL::fileURLWithPath(&NSString::from_str(&to.to_string_lossy()));
            kit(|k| {
                if let Some(s) = k.saving.get_mut(&(d as *const _ as usize)) {
                    s.1 = to;
                }
            });
            done.call((Retained::as_ptr(&url) as *mut _,));
        }

        #[unsafe(method(downloadDidFinish:))]
        fn saved(&self, d: &WKDownload) {
            if let Some((_, to)) = kit(|k| k.saving.remove(&(d as *const _ as usize))).flatten() {
                say(json!({ "t": "saved", "path": to.to_string_lossy() }));
            }
        }

        #[unsafe(method(download:didFailWithError:resumeData:))]
        fn lost(&self, d: &WKDownload, e: &NSError, _: Option<&objc2_foundation::NSData>) {
            kit(|k| k.saving.remove(&(d as *const _ as usize)));
            say(json!({ "t": "saved", "error": e.localizedDescription().to_string() }));
        }
    }
);

fn saves(d: &WKDownload) {
    kit(|k| {
        // SAFETY: the delegate is held by the kit, as the download is until it ends.
        unsafe { d.setDelegate(Some(ProtocolObject::from_ref(&*k.common))) };
        k.saving.insert(d as *const _ as usize, (d.retain(), PathBuf::new()));
    });
}

impl Eye {
    fn new(id: u64, mtm: MainThreadMarker) -> Retained<Eye> {
        let e = Eye::alloc(mtm).set_ivars(id);
        // SAFETY: NSObject's own.
        unsafe { msg_send![super(e), init] }
    }

    fn goes(&self, a: &WKNavigationAction) -> WKNavigationActionPolicy {
        let Some(p) = page(*self.ivars()) else { return WKNavigationActionPolicy::Allow };
        // SAFETY: plain properties.
        let (request, main, kind) = unsafe { (a.request(), a.targetFrame().is_none_or(|f| f.isMainFrame()), a.navigationType()) };
        let url = request.URL().and_then(|u| u.absoluteString()).map(|u| u.to_string()).unwrap_or_default();
        if main {
            p.sends.set(request.HTTPMethod().is_some_and(|m| m.to_string() != "GET"));
        }
        let own = url.is_empty() || url.starts_with("about:");
        let web = crate::web::on_net(&url);
        if p.doc && !own {
            // A document stays what it is: its links open elsewhere.
            if web && kind == WKNavigationType::LinkActivated {
                say(json!({ "t": "link", "id": p.id, "url": url }));
            }
            return WKNavigationActionPolicy::Cancel;
        }
        if !p.doc && !own && !web && !["blob:", "data:", "file:"].iter().any(|s| url.starts_with(s)) {
            return WKNavigationActionPolicy::Cancel;
        }
        // SAFETY: as above.
        if !p.doc && unsafe { a.shouldPerformDownload() } {
            return WKNavigationActionPolicy::Download;
        }
        WKNavigationActionPolicy::Allow
    }

    fn failed(&self, e: &NSError) {
        // One given up for another, or that became a download, is no failure.
        if e.code() == -999 || (e.code() == 102 && e.domain().to_string() == "WebKitErrorDomain") {
            return;
        }
        let Some(p) = page(*self.ivars()) else { return };
        let why = e.localizedDescription().to_string();
        let url = e.userInfo().objectForKey(ns_string!("NSErrorFailingURLStringKey")).and_then(|u| u.downcast_ref::<NSString>().map(|u| u.to_string())).unwrap_or_default();
        *p.error.borrow_mut() = Some(why.clone());
        say(json!({ "t": "failed", "id": p.id, "url": url, "why": why }));
    }

    fn asks(&self, kind: &str, m: &NSString, had: Option<&NSString>, answer: Answer) {
        let Some(p) = page(*self.ivars()) else { return answer.give(false, "") };
        if p.busy.get() > 0 && !p.shown.get() {
            // An agent's step, and nobody looks: no is the answer that does nothing.
            p.asked.borrow_mut().push(m.to_string());
            return answer.give(false, "");
        }
        say(json!({ "t": "asks", "id": p.id, "kind": kind, "text": m.to_string(), "had": had.map(|h| h.to_string()) }));
        if let Some(old) = p.asks.replace(Some(answer)) {
            old.give(false, "");
        }
    }
}

/// A window of the system's for what a page's script opens, closed with it.
fn popup(conf: &WKWebViewConfiguration, f: &WKWindowFeatures, mtm: MainThreadMarker) -> Retained<WKWebView> {
    // SAFETY: plain properties.
    let (w, h) = unsafe { (f.width().map(|n| n.doubleValue()), f.height().map(|n| n.doubleValue())) };
    let size = NSSize::new(w.filter(|w| *w > 100.0).unwrap_or(520.0), h.filter(|h| *h > 100.0).unwrap_or(680.0));
    let all = NSRect::new(NSPoint::new(0.0, 0.0), size);
    let style = NSWindowStyleMask::Titled | NSWindowStyleMask::Closable | NSWindowStyleMask::Resizable;
    // SAFETY: a window made as AppKit asks, held here until it is closed (`popups`).
    let window = unsafe {
        let w = NSWindow::initWithContentRect_styleMask_backing_defer(NSWindow::alloc(mtm), all, style, NSBackingStoreType::Buffered, false);
        w.setReleasedWhenClosed(false);
        w
    };
    window.setTitle(ns_string!("Recursion"));
    let holder = Holder::new(0, all, mtm);
    // SAFETY: with the configuration WebKit gave, as it asks.
    let view = unsafe { WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), all, conf) };
    view.setAutoresizingMask(objc2_app_kit::NSAutoresizingMaskOptions::ViewWidthSizable | objc2_app_kit::NSAutoresizingMaskOptions::ViewHeightSizable);
    kit(|k| {
        k.popups.retain(|w| w.isVisible());
        k.popups.push(window.clone());
        // SAFETY: `common` is held as long as the kit.
        unsafe {
            view.setUIDelegate(Some(ProtocolObject::from_ref(&*k.common)));
            view.setNavigationDelegate(Some(ProtocolObject::from_ref(&*k.common)));
        }
    });
    holder.addSubview(&view);
    window.setContentView(Some(&holder));
    window.center();
    window.makeKeyAndOrderFront(None);
    window.makeFirstResponder(Some(&view));
    view
}

impl Holder {
    fn pressed_at(&self, at: NSPoint) -> Option<Retained<NSView>> {
        let o = self.frame().origin;
        let (x, y) = (at.x - o.x, at.y - o.y);
        let within = |r: &CGRect| x >= r.origin.x && x < r.origin.x + r.size.width && y >= r.origin.y && y < r.origin.y + r.size.height;
        if self.ivars().holes.borrow().iter().any(within) || self.alphaValue() == 0.0 {
            return None;
        }
        // SAFETY: NSView's own.
        unsafe { msg_send![super(self), hitTest: at] }
    }

    fn shortcut(&self, e: &NSEvent) -> bool {
        let Some(window) = self.window() else { return false };
        let mine = window.firstResponder().is_some_and(|r| r.downcast_ref::<NSView>().is_some_and(|v| v.isDescendantOf(self)));
        if !mine {
            return false;
        }
        if let Some(s) = shortcut(e) {
            let edit = match s.key {
                KeyCode::Char(c) if s.mods.cmd && !s.mods.ctrl && !s.mods.alt => match (c, s.mods.shift) {
                    ('c', false) => Some(sel!(copy:)),
                    ('x', false) => Some(sel!(cut:)),
                    ('v', _) => Some(sel!(paste:)),
                    ('a', false) => Some(sel!(selectAll:)),
                    ('z', false) => Some(sel!(undo:)),
                    ('z', true) => Some(sel!(redo:)),
                    _ => None,
                },
                _ => None,
            };
            if let Some(what) = edit {
                if what != sel!(copy:) && what != sel!(selectAll:) {
                    if let Some(p) = page(self.ivars().id) {
                        p.typed.set(true);
                        p.keyed.set(true);
                    }
                }
                // SAFETY: an action of those who are written in, to who has the keyboard.
                return window.firstResponder().is_some_and(|r| unsafe { r.tryToPerform_with(what, None) });
            }
            if self.ivars().id != 0 && crate::term::own(s) {
                hand_over(e, self.mtm());
                return true;
            }
        }
        // SAFETY: NSView's own.
        unsafe { msg_send![super(self), performKeyEquivalent: e] }
    }

    fn new(id: u64, at: NSRect, mtm: MainThreadMarker) -> Retained<Holder> {
        let h = Holder::alloc(mtm).set_ivars(Whose { id, holes: RefCell::default() });
        // SAFETY: NSView's own.
        let h: Retained<Holder> = unsafe { msg_send![super(h), initWithFrame: at] };
        h.setWantsLayer(true);
        h
    }
}

fn rect(r: [f64; 4]) -> CGRect {
    CGRect::new(CGPoint::new(r[0], r[1]), CGSize::new(r[2].max(0.0), r[3].max(0.0)))
}

/// What is left of `a` without `b`.
fn without(a: [f64; 4], b: [f64; 4]) -> Vec<[f64; 4]> {
    let (ax, ay, ar, ab) = (a[0], a[1], a[0] + a[2], a[1] + a[3]);
    let (bx, by, br, bb) = (b[0].max(ax), b[1].max(ay), (b[0] + b[2]).min(ar), (b[1] + b[3]).min(ab));
    if bx >= br || by >= bb {
        return vec![a];
    }
    [[ax, ay, a[2], by - ay], [ax, bb, a[2], ab - bb], [ax, by, bx - ax, bb - by], [br, by, ar - br, bb - by]].into_iter().filter(|r| r[2] > 0.0 && r[3] > 0.0).collect()
}

impl Page {
    fn info(&self) {
        let v = &self.view;
        // SAFETY: plain properties.
        unsafe {
            say(json!({ "t": "info", "id": self.id, "title": text(v.title()), "url": url_of(v), "loading": v.isLoading(), "back": v.canGoBack(), "on": v.canGoForward() }));
        }
    }

    fn unveil(&self) {
        if self.blank.replace(false) {
            self.holder.setAlphaValue(1.0);
        }
    }

    fn may_sleep(&self, pressed: bool) -> bool {
        let used = if pressed { self.keyed.get() } else { self.typed.get() };
        !self.shown.get() && self.busy.get() == 0 && !(self.doc && used) && (pressed || !self.posted.get()) && !self.sends.get() && self.asks.borrow().is_none()
    }

    /// Puts it where it is to be, less what is painted over it; nowhere, out of sight.
    fn put(self: &Rc<Page>, to: Option<Spot>) {
        if *self.spot.borrow() == to {
            return;
        }
        let was = self.spot.replace(to.clone());
        let Some(s) = to else {
            self.veiled.set(false);
            return self.rest();
        };
        let mtm = self.holder.mtm();
        let deep = self.holder.window().map_or(1.0, |w| w.backingScaleFactor());
        let at = s.at.map(|n| n / deep);
        if was.as_ref().is_none_or(|w| w.at != s.at) || self.holder.frame().origin.x < 0.0 {
            self.holder.setFrame(rect(at));
            self.view.setFrame(rect([0.0, 0.0, at[2], at[3]]));
        }
        if was.as_ref().is_none_or(|w| w.scale != s.scale) {
            // SAFETY: a plain property.
            unsafe { self.view.setPageZoom((s.scale / deep).clamp(0.1, 8.0)) };
        }
        let own = |r: [f64; 4]| [r[0] / deep - at[0], r[1] / deep - at[1], r[2] / deep, r[3] / deep];
        let all = [0.0, 0.0, at[2], at[3]];
        let clip = own(s.clip);
        let holes: Vec<([f64; 4], f64)> = s.holes.iter().map(|h| (own([h[0], h[1], h[2], h[3]]), h[4] / deep)).collect();
        // Nothing to speak of is left.
        let mut left = vec![clip];
        for (h, _) in &holes {
            left = left.into_iter().flat_map(|r| without(r, *h)).collect();
        }
        let area = |r: &[f64; 4]| r[2] * r[3];
        let veiled = left.iter().map(area).sum::<f64>() < area(&clip) * 0.02;
        let outside = without(all, clip);
        *self.holder.ivars().holes.borrow_mut() = if veiled { vec![rect(all)] } else { outside.iter().copied().chain(holes.iter().map(|h| h.0)).map(rect).collect() };
        let layer = self.holder.layer();
        if let Some(layer) = &layer {
            if veiled || (holes.is_empty() && outside.is_empty()) {
                // SAFETY: a plain property.
                unsafe { layer.setMask(None) };
            } else {
                let path = CGMutablePath::new();
                // SAFETY: a path of our own, added to with sound rectangles.
                unsafe { CGMutablePath::add_rect(Some(&path), std::ptr::null(), rect(clip)) };
                let mut had: Vec<[f64; 4]> = Vec::new();
                for (h, radius) in &holes {
                    // What lies in two of them would be filled again: each takes its own part.
                    let mut parts = vec![*h];
                    for b in &had {
                        parts = parts.into_iter().flat_map(|r| without(r, *b)).collect();
                    }
                    // Not beyond what is seen of it, for the same reason.
                    let within = outside.iter().all(|o| without(*h, *o) == [*h]);
                    if parts == [*h] && within {
                        let r = radius.min(h[2] / 2.0).min(h[3] / 2.0).max(0.0);
                        // SAFETY: as above, the radius no more than half of either side.
                        unsafe { CGMutablePath::add_rounded_rect(Some(&path), std::ptr::null(), rect(*h), r, r) };
                    } else {
                        for o in &outside {
                            parts = parts.into_iter().flat_map(|r| without(r, *o)).collect();
                        }
                        for r in parts {
                            // SAFETY: as above.
                            unsafe { CGMutablePath::add_rect(Some(&path), std::ptr::null(), rect(r)) };
                        }
                    }
                    had.push(*h);
                }
                let m = CAShapeLayer::new();
                m.setFrame(rect(all));
                m.setPath(Some(&path));
                // SAFETY: a constant of the system's; the mask is in no other tree.
                unsafe {
                    m.setFillRule(kCAFillRuleEvenOdd);
                    layer.setMask(Some(&m));
                }
            }
        }
        let _ = mtm;
        // A picture of it under what is painted: seen through what is see-through, and round corners.
        let had = was.is_some_and(|w| !w.holes.is_empty());
        self.veiled.set(veiled);
        if !veiled {
            self.holder.setHidden(false);
        }
        if (!holes.is_empty() && !had) || (veiled && !self.holder.isHidden()) {
            let p = self.clone();
            self.picture(None, move |shot| {
                if let Some((w, h, px)) = shot {
                    say_with(json!({ "t": "frame", "id": p.id, "w": w, "h": h, "x": 0, "y": 0, "dw": w, "dh": h, "len": px.len() }), px);
                }
                // One frame of the window's for the picture to be there.
                later(30, move || {
                    if p.veiled.get() {
                        p.holder.setHidden(true);
                    }
                });
            });
        }
    }

    /// Out of the window's sight: hidden, or, while an agent does something in it, beside the window,
    /// where its timers go on.
    fn rest(&self) {
        if self.spot.borrow().is_some() {
            return;
        }
        let busy = self.busy.get() > 0;
        let size = self.holder.frame().size;
        if let Some(l) = self.holder.layer().filter(|_| busy) {
            // SAFETY: a plain property.
            unsafe { l.setMask(None) };
        }
        self.holder.setFrame(rect([-size.width - 200.0, 0.0, size.width, size.height]));
        self.holder.setHidden(!busy);
    }

    /// What it looks like: its dots, red first, `wide` points of the screen's or as wide as it is.
    fn picture(&self, wide: Option<f64>, done: impl FnOnce(Option<(usize, usize, Vec<u8>)>) + 'static) {
        let size = self.view.frame().size;
        if size.width < 2.0 || size.height < 2.0 {
            return done(None);
        }
        let deep = self.holder.window().map_or(1.0, |w| w.backingScaleFactor());
        let wide = wide.map_or(size.width, |w| w.min(size.width));
        let (w, h) = ((wide * deep).round() as usize, (size.height * wide / size.width * deep).round() as usize);
        // SAFETY: made and used on the main thread.
        let conf = unsafe { WKSnapshotConfiguration::new(self.holder.mtm()) };
        // SAFETY: a plain property.
        unsafe { conf.setSnapshotWidth(Some(&NSNumber::new_f64(wide))) };
        let done = Cell::new(Some(done));
        let block = RcBlock::new(move |img: *mut NSImage, _: *mut NSError| {
            // SAFETY: a picture, or null.
            let px = unsafe { img.as_ref() }.and_then(|i| dots(i, w, h));
            if let Some(done) = done.take() {
                done(px.map(|px| (w, h, px)));
            }
        });
        // SAFETY: a plain call, on the main thread.
        unsafe { self.view.takeSnapshotWithConfiguration_completionHandler(Some(&conf), &block) };
    }

    fn script(&self, js: &str, done: impl FnOnce(Option<String>) + 'static) {
        let done = Cell::new(Some(done));
        let block = RcBlock::new(move |r: *mut AnyObject, _: *mut NSError| {
            // SAFETY: what the script came to, or null.
            let r = unsafe { r.as_ref() }.and_then(|r| r.downcast_ref::<NSString>()).map(|s| s.to_string());
            if let Some(done) = done.take() {
                done(r);
            }
        });
        // SAFETY: a plain call, on the main thread.
        unsafe { self.view.evaluateJavaScript_completionHandler(&NSString::from_str(js), Some(&block)) };
    }

    fn focused(&self) -> bool {
        let first = self.holder.window().and_then(|w| w.firstResponder());
        first.is_some_and(|r| r.downcast_ref::<NSView>().is_some_and(|v| v.isDescendantOf(&self.holder)))
    }

    /// Gives the keyboard to the page, or back to the window.
    fn focus(&self, on: bool) {
        let Some(w) = self.holder.window() else { return };
        if on && !self.focused() {
            w.makeFirstResponder(Some(&self.view));
        } else if !on && self.focused() {
            let ground = w.contentView();
            w.makeFirstResponder(ground.as_deref().map(|v| v as &objc2_app_kit::NSResponder));
        }
    }

    fn close(&self) {
        if let Some(a) = self.asks.take() {
            a.give(false, "");
        }
        self.focus(false);
        let v = &self.view;
        // SAFETY: what `open` put there, taken away again.
        unsafe {
            for k in WATCHED {
                v.removeObserver_forKeyPath(&self.eye, &NSString::from_str(k));
            }
            v.setNavigationDelegate(None);
            v.setUIDelegate(None);
            v.stopLoading();
            if self.doc {
                v.configuration().userContentController().removeAllScriptMessageHandlers();
            }
        }
        self.holder.removeFromSuperview();
    }
}

/// A picture's dots, red first, as the window wants them.
fn dots(img: &NSImage, w: usize, h: usize) -> Option<Vec<u8>> {
    let all = rect([0.0, 0.0, w as f64, h as f64]);
    // SAFETY: no rectangle proposed, nothing hinted.
    let cg = unsafe { img.CGImageForProposedRect_context_hints(std::ptr::null_mut(), None, None) }?;
    // SAFETY: a constant of the system's.
    let space = CGColorSpace::with_name(Some(unsafe { objc2_core_graphics::kCGColorSpaceSRGB }))?;
    let mut px = vec![255u8; w * h * 4];
    // SAFETY: room for `h` rows of `w` dots of 4 bytes, longer there than the context is; 5 is
    // kCGImageAlphaNoneSkipLast.
    let c = unsafe { CGBitmapContextCreate(px.as_mut_ptr().cast(), w, h, 8, w * 4, Some(&space), 5) }?;
    CGContext::draw_image(Some(&c), all, Some(&cg));
    drop(c);
    px.chunks_exact_mut(4).for_each(|p| p[3] = 255);
    Some(px)
}

pub struct Pages(());

impl Pages {
    /// `keep`: what sites keep (signed in where) stays for the next time.
    pub fn begin(to: Sender<(Value, Vec<u8>)>, waker: Waker, keep: bool) -> Option<Pages> {
        let mtm = MainThreadMarker::new()?;
        window_view(mtm)?;
        // SAFETY: plain calls, on the main thread.
        let (docs, sites) = unsafe { (WKWebsiteDataStore::nonPersistentDataStore(mtm), if keep { WKWebsiteDataStore::defaultDataStore(mtm) } else { WKWebsiteDataStore::nonPersistentDataStore(mtm) }) };
        OUT.with(|o| *o.borrow_mut() = Some((to, waker)));
        KIT.with(|k| *k.borrow_mut() = Some(Kit { pages: HashMap::new(), asleep: HashMap::new(), docs, sites, common: Eye::new(0, mtm), saving: HashMap::new(), popups: vec![] }));
        Some(Pages(()))
    }

    pub fn tell(&self, m: &Value) {
        act(m);
    }
}

impl Drop for Pages {
    fn drop(&mut self) {
        // The last page's going is no reason to give up what is being saved, or a window it opened.
        let k = KIT.with(|k| k.borrow_mut().take());
        if let Some(k) = k {
            k.pages.values().for_each(|p| p.close());
            k.popups.iter().filter(|w| w.isVisible()).for_each(|w| w.close());
        }
        OUT.with(|o| *o.borrow_mut() = None);
    }
}

/// Whether something goes on that no page has to be there for.
pub fn at_work() -> bool {
    kit(|k| !k.saving.is_empty() || k.popups.iter().any(|w| w.isVisible())).unwrap_or(false)
}

fn open(id: u64, m: &Value, was: Option<&Asleep>) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let Some(ground) = window_view(mtm) else { return };
    let doc = m["html"].is_string();
    let eye = Eye::new(id, mtm);
    let n = |k: &str| m[k].as_f64().unwrap_or(1.0);
    let deep = ground.window().map_or(1.0, |w| w.backingScaleFactor());
    // One nobody looks at is as large as told, in points.
    let by = if m["hidden"] == true { 1.0 } else { deep };
    let (w, h) = (n("w") / by, n("h") / by);
    let all = rect([0.0, 0.0, w, h]);
    // SAFETY: WebKit's objects, made and used on the main thread as it asks; what it calls back is held
    // by the page, and taken from it again in `close`.
    let (holder, view) = unsafe {
        let conf = WKWebViewConfiguration::new(mtm);
        let Some(store) = kit(|k| if doc { k.docs.clone() } else { k.sites.clone() }) else { return };
        conf.setWebsiteDataStore(&store);
        // Films of a page's start as it asks, as the app from before had it.
        conf.setMediaTypesRequiringUserActionForPlayback(WKAudiovisualMediaTypes::None);
        conf.setApplicationNameForUserAgent(Some(&NSString::from_str(&like_safari())));
        let content = conf.userContentController();
        if doc {
            content.addScriptMessageHandler_name(ProtocolObject::from_ref(&*eye), ns_string!("recursion"));
        }
        if let Some(w) = was.filter(|w| !w.kept.is_empty()) {
            let kept = w.kept.replace('\u{2028}', "\\u2028").replace('\u{2029}', "\\u2029");
            // Before its own scripts look for it; those of a page gone to since find their own.
            let first = format!("(() => {{ try {{ const [of, all] = {kept}; if (location.origin === of && !sessionStorage.length) for (const [k, v] of all) sessionStorage.setItem(k, v); }} catch {{}} }})()");
            for (js, when) in [(first, WKUserScriptInjectionTime::AtDocumentStart), (BACK.replace("KEPT", &kept), WKUserScriptInjectionTime::AtDocumentEnd)] {
                content.addUserScript(&WKUserScript::initWithSource_injectionTime_forMainFrameOnly(WKUserScript::alloc(mtm), &NSString::from_str(&js), when, true));
            }
        }
        let holder = Holder::new(id, rect([-w - 200.0, 0.0, w, h]), mtm);
        let view = Sheet::alloc(mtm).set_ivars(id);
        let view: Retained<Sheet> = msg_send![super(view), initWithFrame: all, configuration: &*conf];
        view.setNavigationDelegate(Some(ProtocolObject::from_ref(&*eye)));
        view.setUIDelegate(Some(ProtocolObject::from_ref(&*eye)));
        view.setAllowsBackForwardNavigationGestures(!doc);
        view.setAllowsMagnification(true);
        for k in WATCHED {
            view.addObserver_forKeyPath_options_context(&eye, &NSString::from_str(k), NSKeyValueObservingOptions::New, std::ptr::null_mut());
        }
        (holder, view)
    };
    holder.addSubview(&view);
    holder.setAlphaValue(0.0);
    ground.addSubview(&holder);
    let page = Rc::new(Page { id, holder, view, eye, doc, opened: m.clone(), spot: RefCell::new(None), blank: Cell::new(true), veiled: Cell::new(false), shown: Cell::new(m["hidden"] != true), typed: Cell::new(false), keyed: Cell::new(false), posted: Cell::new(false), sends: Cell::new(false), busy: Cell::new(0), error: RefCell::default(), asked: RefCell::default(), asks: RefCell::default(), pick: RefCell::default() });
    kit(|k| k.pages.insert(id, page.clone()));
    if doc {
        // SAFETY: a plain call.
        unsafe { page.view.loadHTMLString_baseURL(&NSString::from_str(&around(m["html"].as_str().unwrap_or_default())), None) };
        return;
    }
    match was {
        // SAFETY: what such a view gave, of its history; there where it was (`nap`).
        Some(Asleep { state: Some(s), .. }) => unsafe { page.view.setInteractionState(Some(s)) },
        Some(w) if !w.url.is_empty() => load(&page, &w.url),
        _ => load(&page, m["url"].as_str().unwrap_or("about:blank")),
    }
}

fn load(p: &Page, url: &str) {
    let Some(to) = NSURL::URLWithString(&NSString::from_str(url)) else {
        let why = tr!("這不是一個網址").to_string();
        *p.error.borrow_mut() = Some(why.clone());
        return say(json!({ "t": "failed", "id": p.id, "url": url, "why": why }));
    };
    // SAFETY: plain calls; a file may be read, and what is beside it.
    unsafe {
        if let Some(beside) = to.URLByDeletingLastPathComponent().filter(|_| url.starts_with("file:")) {
            p.view.loadFileURL_allowingReadAccessToURL(&to, &beside);
        } else {
            p.view.loadRequest(&NSURLRequest::requestWithURL(&to));
        }
    }
}

/// Has a page let go of, unless it does something or would lose something (as in ../recursion-web).
fn nap(p: Rc<Page>, pressed: bool) {
    let id = p.id;
    let stays = move || say(json!({ "t": "stays", "id": id }));
    if !p.may_sleep(pressed) {
        return stays();
    }
    // Its scripts may hang: then it stays, as it never answers.
    let done = Rc::new(Cell::new(false));
    let late = done.clone();
    later(2000, move || {
        if !late.replace(true) {
            stays();
        }
    });
    let ask = format!("[...document.querySelectorAll('video,audio')].some((m) => !m.paused && !m.muted && m.volume > 0) ? 'stay' : {LEAVING}").replace("TYPED", &p.typed.get().to_string()).replace("PRESSED", &pressed.to_string());
    let q = p.clone();
    p.script(&ask, move |r| {
        let kept = r.unwrap_or_default();
        if done.get() {
            return;
        }
        if kept == "stay" || !q.may_sleep(pressed) {
            done.set(true);
            return stays();
        }
        // The window has no picture of it yet: it was a view until now.
        let p = q.clone();
        q.picture(None, move |shot| {
            if done.replace(true) {
                return;
            }
            if !p.may_sleep(pressed) || !page(id).is_some_and(|now| Rc::ptr_eq(&now, &p)) {
                return stays();
            }
            if let Some((w, h, px)) = shot {
                say_with(json!({ "t": "frame", "id": id, "w": w, "h": h, "x": 0, "y": 0, "dw": w, "dh": h, "len": px.len() }), px);
            }
            // SAFETY: a plain property, of macOS 12 on.
            let state = unsafe { (!p.doc && p.view.respondsToSelector(sel!(interactionState))).then(|| p.view.interactionState()).flatten() };
            let one = Asleep { opened: p.opened.clone(), state, url: url_of(&p.view), kept: Some(kept).filter(|t| t.starts_with('[')).unwrap_or_default() };
            kit(|k| {
                k.asleep.insert(id, one);
                k.pages.remove(&id)
            });
            p.close();
            say(json!({ "t": "asleep", "id": id }));
        });
    });
}

fn act(m: &Value) {
    let id = m["id"].as_u64().unwrap_or(0);
    let what = m["t"].as_str().unwrap_or_default();
    if what == "open" {
        let old = kit(|k| {
            k.asleep.remove(&id);
            k.pages.remove(&id)
        });
        if let Some(p) = old.flatten() {
            p.close();
        }
        return open(id, m, None);
    }
    if let Some(mut w) = kit(|k| k.asleep.remove(&id)).flatten() {
        if what == "close" {
            return;
        }
        // It wakes to be seen or to go somewhere.
        if what == "go" || what == "agent" || (what == "show" && m["on"] == true) {
            let unseen = what == "agent";
            if unseen && w.opened["hidden"] != true {
                (w.opened["w"], w.opened["h"]) = (1280.into(), 800.into());
            }
            w.opened["hidden"] = unseen.into();
            open(id, &w.opened, Some(&w));
        } else {
            kit(|k| k.asleep.insert(id, w));
            return;
        }
    }
    let Some(p) = page(id) else { return };
    match what {
        "close" => {
            kit(|k| k.pages.remove(&id));
            p.close();
        }
        "place" => {
            let four = |v: &Value| std::array::from_fn(|i| v[i].as_f64().unwrap_or(0.0));
            p.put(m["at"].is_array().then(|| Spot { at: four(&m["at"]), clip: four(&m["clip"]), scale: m["scale"].as_f64().unwrap_or(1.0), holes: m["holes"].as_array().into_iter().flatten().map(|h| std::array::from_fn(|i| h[i].as_f64().unwrap_or(0.0))).collect() }));
        }
        "show" => p.shown.set(m["on"] == true),
        "focus" => p.focus(m["on"] == true),
        "nap" => nap(p, m["pressed"] == true),
        // To be drawn on: the window has no picture of it while it is a view.
        "shot" => p.clone().picture(None, move |shot| {
            if let Some((w, h, px)) = shot {
                say_with(json!({ "t": "frame", "id": id, "w": w, "h": h, "x": 0, "y": 0, "dw": w, "dh": h, "len": px.len(), "shot": true }), px);
            } else {
                say(json!({ "t": "noshot", "id": id }));
            }
        }),
        "agent" => step(p, m),
        "answer" => {
            if let Some(a) = p.asks.take() {
                a.give(m["yes"] == true, m["text"].as_str().unwrap_or_default());
            }
        }
        // SAFETY: plain calls.
        "go" => unsafe {
            match m["to"].as_str().unwrap_or_default() {
                "back" => drop(p.view.goBack()),
                "on" => drop(p.view.goForward()),
                "again" => drop(p.view.reload()),
                "stop" => p.view.stopLoading(),
                url => load(&p, url),
            }
        },
        _ => {}
    }
}

// --- What an agent does in a page (../recursion-web/src/agent.rs): each step waits on a thread of its
// own, and asks the page on the main one.

/// `f` with the page, on the main thread; it answers through what it is given.
fn on_page<T: Send + 'static>(id: u64, f: impl FnOnce(&Rc<Page>, Sender<T>) + Send + 'static) -> Result<T, String> {
    let (tx, rx) = channel();
    DispatchQueue::main().exec_async(move || {
        if let Some(p) = page(id) {
            f(&p, tx);
        }
    });
    rx.recv_timeout(Duration::from_secs(25)).map_err(|_| "The page went away, or its scripts don't answer".to_string())
}

fn ask(id: u64, op: &str, args: &Value) -> Result<Value, String> {
    let body = format!("const op = {};\nconst args = {};\n{PAGE}", json!(op), args);
    let out: String = on_page(id, move |p, tx: Sender<Result<String, String>>| {
        let done = RcBlock::new(move |r: *mut AnyObject, e: *mut NSError| {
            // SAFETY: what the script came to, or an error; either may be null.
            let (r, e) = unsafe { (r.as_ref(), e.as_ref()) };
            let _ = tx.send(match (r.and_then(|r| r.downcast_ref::<NSString>()), e) {
                (Some(s), _) => Ok(s.to_string()),
                (_, Some(e)) => Err(format!("Script error in the page: {}", e.localizedDescription())),
                _ => Err("The page returned nothing".into()),
            });
        });
        let none = NSDictionary::<NSString, AnyObject>::new();
        // SAFETY: a plain call, on the main thread; in a world the page's scripts don't see.
        unsafe { p.view.callAsyncJavaScript_arguments_inFrame_inContentWorld_completionHandler(&NSString::from_str(&body), Some(&none), None, &WKContentWorld::defaultClientWorld(p.holder.mtm()), Some(&done)) };
    })??;
    let out: Value = serde_json::from_str(&out).map_err(|e| format!("Couldn't read what the page returned: {e}"))?;
    match out["error"].as_str() {
        Some(e) => Err(e.into()),
        None => Ok(out),
    }
}

fn state(id: u64) -> Result<(bool, String), String> {
    // SAFETY: a plain property.
    on_page(id, |p, tx| drop(tx.send((unsafe { p.view.isLoading() }, url_of(&p.view)))))
}

fn pause(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

/// Until the page has loaded (or 20 s): WebKit's own flag, then the document's.
fn settle(id: u64) {
    let end = Instant::now() + Duration::from_secs(20);
    pause(250);
    while Instant::now() < end {
        if state(id).is_ok_and(|s| !s.0) && ask(id, "info", &json!({})).is_ok_and(|i| i["ready"] == "complete") {
            return;
        }
        pause(150);
    }
}

fn run(id: u64, op: &str, args: &Value) -> Result<Value, String> {
    match op {
        "open" => {
            let url = args["url"].as_str().ok_or("Missing url")?.to_string();
            let to = url.clone();
            // Already there, or on its way there.
            on_page(id, move |p, tx| {
                if url_of(&p.view) != to {
                    p.error.take();
                    load(p, &to);
                }
                let _ = tx.send(());
            })?;
            settle(id);
            if let Some(e) = on_page(id, |p, tx| drop(tx.send(p.error.take())))? {
                return Err(format!("Could not load {url}: {e}. The page was not opened."));
            }
            ask(id, "read", &json!({}))
        }
        "read" => {
            // One just woken is still coming.
            if state(id)?.0 {
                settle(id);
            }
            ask(id, "read", args)
        }
        "click" | "fill" => {
            let before = state(id)?.1;
            let mut quiet = args.clone();
            quiet["defer"] = false.into();
            if op == "fill" {
                on_page(id, |p, tx| {
                    p.typed.set(true);
                    let _ = tx.send(());
                })?;
            }
            let mut r = ask(id, op, &quiet)?;
            let what = if op == "click" { Some("click") } else { (args["submit"] == true).then_some("submit") };
            if let Some(what) = what {
                pause(150);
                // Its own call, and not waited for: it may go elsewhere halfway, and never answer.
                let to = json!({ "ref": args["ref"], "what": what });
                std::thread::spawn(move || ask(id, "act", &to));
            }
            // A click may start a navigation, and a single-page site only changes the address after
            // fetching: watched for up to 2 s.
            let mut moved = false;
            for _ in 0..13 {
                pause(150);
                let (loading, now) = state(id)?;
                if loading || now != before {
                    moved = true;
                    break;
                }
            }
            if moved {
                settle(id);
                // Such a site changes the title a little after the address.
                let old = r["title"].clone();
                for _ in 0..5 {
                    if let Ok(i) = ask(id, "info", &json!({})) {
                        (r["url"], r["title"], r["navigated"]) = (i["url"].clone(), i["title"].clone(), true.into());
                        if i["title"] != old {
                            break;
                        }
                    }
                    pause(150);
                }
            }
            Ok(r)
        }
        "screenshot" => {
            if state(id)?.0 {
                settle(id);
            }
            let shot = on_page(id, |p, tx| {
                let deep = p.holder.window().map_or(1.0, |w| w.backingScaleFactor());
                p.picture(Some(SHOT / deep), move |s| drop(tx.send(s)));
            })?;
            let (w, h, px) = shot.ok_or("The view is empty")?;
            let mut png = Vec::new();
            let img = image::RgbaImage::from_raw(w as u32, h as u32, px).ok_or("Unexpected screenshot format")?;
            image::DynamicImage::from(img).to_rgb8().write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).map_err(|e| e.to_string())?;
            let mut r = json!({ "png": base64::engine::general_purpose::STANDARD.encode(png), "width": w, "height": h });
            if let Ok(i) = ask(id, "info", &json!({})) {
                (r["url"], r["title"]) = (i["url"].clone(), i["title"].clone());
            }
            Ok(r)
        }
        other => Err(format!("Unknown browser action: {other}")),
    }
}

fn step(p: Rc<Page>, m: &Value) {
    let (id, req, op, args) = (p.id, m["req"].clone(), m["op"].as_str().unwrap_or_default().to_string(), m["args"].clone());
    p.busy.set(p.busy.get() + 1);
    p.asked.borrow_mut().clear();
    p.rest();
    std::thread::spawn(move || {
        let (tx, rx) = channel();
        std::thread::spawn(move || tx.send(run(id, &op, &args)));
        let r = rx.recv_timeout(LONGEST).unwrap_or_else(|_| Err("The browser did not answer within 60 seconds".into()));
        DispatchQueue::main().exec_async(move || {
            let mut asked = vec![];
            if let Some(p) = page(id) {
                p.busy.set(p.busy.get().saturating_sub(1));
                p.rest();
                asked = p.asked.take();
            }
            say(match r {
                Ok(mut r) => {
                    if let (Some(did), false) = (r["did"].as_str().map(str::to_string), asked.is_empty()) {
                        r["did"] = format!("{did}; the page asked {asked:?}, and as the human wasn't looking at it the answer was no").into();
                    }
                    json!({ "t": "did", "req": req, "ok": true, "result": r })
                }
                Err(e) => json!({ "t": "did", "req": req, "ok": false, "error": e }),
            });
        });
    });
}
