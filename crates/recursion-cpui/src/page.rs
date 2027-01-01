//! What a browser does for files (web/page.js): the person's own are sent to the daemon, those of a
//! chat downloaded or opened in a tab, pictures read and sounds and videos played by the browser.
//!
//! What is asked here is answered later, without the window waiting: [`News`] is read once a frame.

use crate::play::{cannot, Do, Now};
use crate::remote;
use crate::view::{Act, Window};
use cpui::{Bitmap, ClipboardImage, Ui, Waker};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use wasm_bindgen::prelude::*;

#[wasm_bindgen(module = "/web/page.js")]
extern "C" {
    #[wasm_bindgen(catch)]
    async fn send(url: &str, path: &str, most: f64) -> Result<JsValue, JsValue>;
    fn tab() -> JsValue;
    fn show(tab: &JsValue, url: Option<String>);
    fn save(url: &str);
    fn keep(name: &str, bytes: &[u8]);
    #[wasm_bindgen(catch)]
    async fn copy(png: Vec<u8>) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch)]
    async fn picture(bytes: js_sys::Uint8Array, kind: &str, square: bool, w: u32, h: u32, grow: bool) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch)]
    async fn length(url: &str) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch)]
    async fn wave(bytes: js_sys::Uint8Array, n: u32) -> Result<JsValue, JsValue>;

    #[wasm_bindgen(js_name = Player)]
    type Playing;
    #[wasm_bindgen(constructor, js_class = "Player")]
    fn new(url: &str, w: u32, h: u32, from: f64, say: &Closure<dyn FnMut(js_sys::Array, JsValue)>) -> Playing;
    #[wasm_bindgen(method, js_class = "Player")]
    fn play(this: &Playing, on: bool);
    #[wasm_bindgen(method, js_class = "Player")]
    fn go(this: &Playing, to: f64);
    #[wasm_bindgen(method, js_class = "Player")]
    fn speed(this: &Playing, by: f64);
    #[wasm_bindgen(method, js_class = "Player")]
    fn mute(this: &Playing, on: bool);
    #[wasm_bindgen(method, js_class = "Player")]
    fn resize(this: &Playing, w: u32, h: u32);
    #[wasm_bindgen(method, js_class = "Player")]
    fn end(this: &Playing);
}

/// The most the daemon takes in one file (`MAX_UPLOAD` in recursiond's files.rs).
const MOST: f64 = 200.0 * 1024.0 * 1024.0;

enum News {
    /// Files of the person's the daemon has now, as it says so of others; none: it hasn't.
    Came { panel: String, id: u64, paths: Vec<String> },
    Say(String),
}

/// A file a ticket was asked for, and the tab it is to be shown in; none: it is to be saved.
struct Asked {
    panel: String,
    path: String,
    tab: Option<JsValue>,
}

thread_local! {
    static NEWS: RefCell<Vec<News>> = const { RefCell::new(Vec::new()) };
    static ASKED: RefCell<Vec<Asked>> = const { RefCell::new(Vec::new()) };
    /// What the next file sent up is called (`view::Letter`).
    static SENT: std::cell::Cell<u64> = const { std::cell::Cell::new(1) };
}

fn tell(n: News) {
    NEWS.with_borrow_mut(|all| all.push(n));
}

fn named(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// `[w, h, pixels]` of page.js.
fn pixels(v: &JsValue) -> Option<(u32, u32, Vec<u8>)> {
    let a: &js_sys::Array = v.dyn_ref()?;
    let px: js_sys::Uint8ClampedArray = a.get(2).dyn_into().ok()?;
    Some((a.get(0).as_f64()? as u32, a.get(1).as_f64()? as u32, px.to_vec()))
}

/// The bytes of a file of a chat's, as it is now: not kept beside what is made of them.
async fn bytes(path: &Path) -> Option<Vec<u8>> {
    remote::came(path).await.ok()?;
    let b = crate::sys::fs::read(path).ok();
    let _ = crate::sys::fs::remove_file(path);
    b
}

/// A picture as `media::read` has it: the browser reads more kinds, and off the page's own thread.
pub async fn read(path: &Path, square: bool, (w, h): (u32, u32), whole: bool) -> Option<(Bitmap, u64)> {
    let b = bytes(path).await?;
    let mut hash = DefaultHasher::new();
    b.hash(&mut hash);
    let svg = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg"));
    // The others it knows by what is in them.
    let kind = if svg { "image/svg+xml" } else { "" };
    let made = picture(js_sys::Uint8Array::from(&b[..]), kind, square, w, h, svg && !whole).await.ok()?;
    let (w, h, px) = pixels(&made)?;
    Some((Bitmap::from_rgba(w, h, px)?, hash.finish()))
}

/// As `play::wave`: how long a sound is, and how loud along it unless that is long.
pub async fn loudness(path: &Path) -> Option<(f64, Vec<f32>)> {
    let len = length(&remote::file(path)?).await.ok()?.as_f64()?;
    if !(0.05..=crate::play::LONG).contains(&len) {
        return Some((len, vec![]));
    }
    let b = bytes(path).await?;
    let all = wave(js_sys::Uint8Array::from(&b[..]), crate::play::FINE as u32).await.ok();
    Some((len, all.and_then(|a| a.dyn_into::<js_sys::Float32Array>().ok()).map_or(vec![], |a| a.to_vec())))
}

/// Something being played, as `play::Player` is where there is no browser. It stops when this goes.
pub struct Player {
    it: Playing,
    pub now: Arc<Mutex<Now>>,
    /// Called by `it` until it ends.
    _say: Closure<dyn FnMut(js_sys::Array, JsValue)>,
}

impl Player {
    pub fn new(path: &Path, size: Option<(u32, u32)>, from: f64, waker: Waker) -> Player {
        let now = Arc::new(Mutex::new(Now { at: from, ..Now::default() }));
        let seen = now.clone();
        let say = Closure::<dyn FnMut(js_sys::Array, JsValue)>::new(move |how: js_sys::Array, picture: JsValue| {
            let mut n = seen.lock().unwrap();
            let number = |i| how.get(i).as_f64().unwrap_or(0.0);
            (n.at, n.len) = (number(0), number(1));
            (n.playing, n.ended) = (how.get(2).is_truthy(), how.get(3).is_truthy());
            if how.get(4).is_truthy() {
                n.failed = Some(cannot());
            }
            if let Some(p) = pixels(&picture) {
                n.picture = Some(p);
            }
            drop(n);
            waker.wake();
        });
        let (w, h) = size.unwrap_or_default();
        Player { it: Playing::new(&remote::file(path).unwrap_or_default(), w, h, from, &say), now, _say: say }
    }

    pub fn tell(&self, what: Do) {
        match what {
            Do::Play(on) => self.it.play(on),
            Do::Go(to) => self.it.go(to),
            Do::Speed(by) => self.it.speed(by),
            Do::Mute(on) => self.it.mute(on),
            Do::Size(w, h) => self.it.resize(w, h),
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.it.end();
    }
}

/// Puts a picture on the clipboard, which a browser does only where the page came safely (https, or this computer).
pub fn copy_image(image: &ClipboardImage, waker: Waker) {
    let png = image.png().to_vec();
    crate::sys::later(async move {
        tell(News::Say(match copy(png).await {
            Ok(_) => tr!("已複製圖片").into(),
            Err(_) => tr!("瀏覽器不讓這個網頁複製圖片：用另存新檔").into(),
        }));
        waker.wake();
    });
}

impl Window {
    /// Files of the person's own computer, by the names they have in the page: sent to the daemon,
    /// which lets them in to the chat. What is written meanwhile waits for them, as for others.
    pub fn send_files(&mut self, waker: Waker, panel: &str, files: Vec<PathBuf>) {
        if self.away.is_some() {
            return self.acts.push(Act::Say(tr!("還沒連上 {}", remote::host())));
        }
        let to = crate::cards::real(panel).to_string();
        for f in files {
            self.letting.entry(panel.into()).or_default().push_back(1);
            let id = SENT.replace(SENT.get() + 1);
            self.letters.entry(to.clone()).or_default().push_back(crate::view::Letter { to: panel.into(), id, came: None });
            let (to, panel, waker, name) = (to.clone(), panel.to_string(), waker.clone(), named(&f));
            crate::sys::later(async move {
                let url = remote::upload(&to, &name);
                let paths = match send(&url, &f.to_string_lossy(), MOST).await {
                    Ok(said) => said.as_string().and_then(|s| serde_json::from_str::<Value>(&s).ok()).map_or(Value::Null, |v| v["paths"].clone()),
                    Err(e) => {
                        tell(News::Say(if e.as_f64() == Some(413.0) { tr!("「{name}」太大了，一個檔案最多 200 MB") } else {
                            let why = e.dyn_ref::<js_sys::Error>().map_or(String::new(), |e| String::from(e.message()));
                            tr!("「{name}」傳不上去：{why}")
                        }));
                        Value::Null
                    }
                };
                tell(News::Came { panel, id, paths: serde_json::from_value(paths).unwrap_or_default() });
                waker.wake();
            });
        }
    }

    /// Downloads a file, or shows it in a tab of its own: by a ticket for it alone, as the daemon's
    /// token would stay in the browser's history.
    pub fn take_out(&mut self, file: PathBuf, shown: bool) {
        let Some((panel, path)) = remote::there(&file) else {
            // Made here: a document's text.
            if let Ok(b) = crate::sys::fs::read(&file) {
                keep(&named(&file), &b);
                let _ = crate::sys::fs::remove_file(&file);
            }
            return;
        };
        if self.away.is_some() {
            return self.acts.push(Act::Say(tr!("還沒連上 {}", remote::host())));
        }
        // Now, by the click: once the ticket came a browser may take it for an advertisement.
        let tab = shown.then(tab).filter(|t| !t.is_null());
        ASKED.with_borrow_mut(|all| all.push(Asked { panel: panel.clone(), path: path.clone(), tab }));
        self.acts.push(Act::Send(json!({ "t": "file_ticket", "panel": panel, "path": path })));
    }

    /// The ticket asked for.
    pub fn ticket(&mut self, m: &Value) {
        let of = |a: &Asked| m["panel"] == a.panel && m["path"] == a.path;
        let Some(a) = ASKED.with_borrow_mut(|all| all.iter().position(of).map(|i| all.remove(i))) else { return };
        let url = m["ticket"].as_str().map(remote::ticket);
        if url.is_none() {
            self.acts.push(Act::Say(tr!("檔案不在了：{path}", path = a.path)));
        }
        match (a.tab, url) {
            (Some(t), url) => show(&t, url),
            (None, Some(url)) => save(&format!("{url}&save=1")),
            (None, None) => {}
        }
    }

    /// What was answered since the last frame.
    pub fn page_news(&mut self, ui: &mut Ui<'_>) {
        if self.away.is_some() {
            // No ticket comes any more.
            for a in ASKED.take() {
                a.tab.iter().for_each(|t| show(t, None));
            }
        }
        for n in NEWS.take() {
            // What waited for a file goes in the next one.
            ui.request_repaint();
            match n {
                News::Came { panel, id, paths } => self.came(panel, id, paths),
                News::Say(what) => self.acts.push(Act::Say(what)),
            }
        }
        if let Some(from) = self.media.to_save() {
            self.take_out(from, false);
        }
    }
}
