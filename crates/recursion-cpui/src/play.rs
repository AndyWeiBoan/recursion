//! Plays a video or a sound with the system's GStreamer, as the app's WebKit does, but with no page:
//! its pictures come here to be drawn, its sound goes out by itself. Looked for only when something
//! is to be played, so the window runs (and is built) where there is none.

use cpui::Waker;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::path::Path;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use crate::sys::time::{Duration, Instant};

type Ptr = *mut c_void;

macro_rules! gst {
    ($($name:ident: fn($($a:ty),*) $(-> $r:ty)?;)*) => {
        /// Of GStreamer, what is used here.
        #[allow(non_snake_case)]
        struct Gst { $($name: unsafe extern "C" fn($($a),*) $(-> $r)?,)* }
        impl Gst {
            #[cfg(target_os = "linux")]
            fn find() -> Option<Gst> {
                let open = |name: &CStr| unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_GLOBAL) };
                let (core, app) = (open(c"libgstreamer-1.0.so.0"), open(c"libgstapp-1.0.so.0"));
                if core.is_null() || app.is_null() {
                    return None;
                }
                // Of these two, or what they are linked with (GObject).
                let get = |name: &str| {
                    let name = CString::new(name).unwrap();
                    let at = [core, app].into_iter().map(|lib| unsafe { libc::dlsym(lib, name.as_ptr()) }).find(|p| !p.is_null());
                    if at.is_none() { eprintln!("GStreamer without {name:?}"); }
                    at
                };
                // Each by its declaration in GStreamer 1.x's headers, which stays as it is.
                let g = Gst { $($name: unsafe { std::mem::transmute::<Ptr, unsafe extern "C" fn($($a),*) $(-> $r)?>(get(stringify!($name))?) },)* };
                (unsafe { (g.gst_init_check)(std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) } != 0).then_some(g)
            }
        }
    };
}

gst! {
    gst_init_check: fn(Ptr, Ptr, Ptr) -> c_int;
    gst_parse_launch: fn(*const c_char, *mut Ptr) -> Ptr;
    g_clear_error: fn(*mut Ptr);
    gst_util_set_object_arg: fn(Ptr, *const c_char, *const c_char);
    gst_filename_to_uri: fn(*const c_char, *mut Ptr) -> *mut c_char;
    g_free: fn(Ptr);
    gst_bin_get_by_name: fn(Ptr, *const c_char) -> Ptr;
    gst_object_unref: fn(Ptr);
    gst_element_set_state: fn(Ptr, c_int) -> c_int;
    gst_element_get_state: fn(Ptr, *mut c_int, *mut c_int, u64) -> c_int;
    gst_element_get_bus: fn(Ptr) -> Ptr;
    gst_bus_timed_pop_filtered: fn(Ptr, u64, c_int) -> Ptr;
    gst_message_get_structure: fn(Ptr) -> Ptr;
    gst_mini_object_unref: fn(Ptr);
    gst_element_query_position: fn(Ptr, c_int, *mut i64) -> c_int;
    gst_element_query_duration: fn(Ptr, c_int, *mut i64) -> c_int;
    gst_element_seek: fn(Ptr, f64, c_int, c_int, c_int, i64, c_int, i64) -> c_int;
    gst_app_sink_try_pull_sample: fn(Ptr, u64) -> Ptr;
    gst_app_sink_try_pull_preroll: fn(Ptr, u64) -> Ptr;
    gst_sample_get_buffer: fn(Ptr) -> Ptr;
    gst_sample_get_caps: fn(Ptr) -> Ptr;
    gst_caps_get_structure: fn(Ptr, u32) -> Ptr;
    gst_structure_get_int: fn(Ptr, *const c_char, *mut c_int) -> c_int;
    gst_buffer_get_size: fn(Ptr) -> usize;
    gst_buffer_extract: fn(Ptr, usize, Ptr, usize) -> usize;
}

fn gst() -> Option<&'static Gst> {
    static FOUND: OnceLock<Option<Gst>> = OnceLock::new();
    #[cfg(target_os = "linux")]
    return FOUND.get_or_init(Gst::find).as_ref();
    #[cfg(not(target_os = "linux"))]
    return FOUND.get_or_init(|| None).as_ref();
}

const NULL: c_int = 1;
const PAUSED: c_int = 3;
const PLAYING: c_int = 4;
const TIME: c_int = 3;
const MS: u64 = 1_000_000;
/// GST_MESSAGE_EOS and GST_MESSAGE_ERROR.
const ENDED: c_int = 1;
const FAILED: c_int = 2;

/// A pipeline there is, taken down with it.
struct Line {
    g: &'static Gst,
    all: Ptr,
    bus: Ptr,
}

impl Line {
    fn new(g: &'static Gst, what: &str) -> Option<Line> {
        let what = CString::new(what).ok()?;
        let mut error = std::ptr::null_mut();
        unsafe {
            let all = (g.gst_parse_launch)(what.as_ptr(), &mut error);
            // It may come with an error and be a part of what was asked.
            if !error.is_null() {
                (g.g_clear_error)(&mut error);
                if !all.is_null() {
                    (g.gst_object_unref)(all);
                }
                return None;
            }
            (!all.is_null()).then(|| Line { g, all, bus: (g.gst_element_get_bus)(all) })
        }
    }

    fn part(&self, name: &CStr) -> Option<Part> {
        let at = unsafe { (self.g.gst_bin_get_by_name)(self.all, name.as_ptr()) };
        // Made only if there is one: made for nothing, it would be let go of too.
        (!at.is_null()).then(|| Part(self.g, at))
    }

    fn state(&self, to: c_int) {
        unsafe { (self.g.gst_element_set_state)(self.all, to) };
    }

    /// Once it has what it needs to go on, or can't: false.
    fn ready(&self) -> bool {
        // GST_STATE_CHANGE_SUCCESS, or NO_PREROLL.
        matches!(unsafe { (self.g.gst_element_get_state)(self.all, std::ptr::null_mut(), std::ptr::null_mut(), 10_000 * MS) }, 1 | 3)
    }

    fn time(&self, of: unsafe extern "C" fn(Ptr, c_int, *mut i64) -> c_int) -> Option<f64> {
        let mut t = -1;
        (unsafe { of(self.all, TIME, &mut t) } != 0 && t >= 0).then_some(t as f64 / 1e9)
    }

    fn go(&self, to: f64, speed: f64) {
        // Flushing, and to the very picture.
        unsafe { (self.g.gst_element_seek)(self.all, speed, TIME, 1 | 2, 1, (to.max(0.0) * 1e9) as i64, 0, -1) };
    }

    /// Whether it came to its end (`Ok`) or failed, if either.
    fn news(&self) -> Option<Result<(), ()>> {
        unsafe {
            let m = (self.g.gst_bus_timed_pop_filtered)(self.bus, 0, ENDED | FAILED);
            if m.is_null() {
                return None;
            }
            // Only an error says more.
            let ended = (self.g.gst_message_get_structure)(m).is_null();
            (self.g.gst_mini_object_unref)(m);
            Some(if ended { Ok(()) } else { Err(()) })
        }
    }
}

impl Drop for Line {
    fn drop(&mut self) {
        self.state(NULL);
        unsafe {
            (self.g.gst_object_unref)(self.bus);
            (self.g.gst_object_unref)(self.all);
        }
    }
}

struct Part(&'static Gst, Ptr);

impl Part {
    fn set(&self, name: &str, value: &str) {
        let (Ok(n), Ok(v)) = (CString::new(name), CString::new(value)) else { return };
        unsafe { (self.0.gst_util_set_object_arg)(self.1, n.as_ptr(), v.as_ptr()) };
    }

    /// The next picture, or stretch of sound; `still`: the one it waits at.
    fn pull(&self, wait: Duration, still: bool) -> Option<Sample> {
        let of = if still { self.0.gst_app_sink_try_pull_preroll } else { self.0.gst_app_sink_try_pull_sample };
        let s = unsafe { of(self.1, wait.as_nanos() as u64) };
        (!s.is_null()).then(|| Sample(self.0, s))
    }

}

impl Drop for Part {
    fn drop(&mut self) {
        unsafe { (self.0.gst_object_unref)(self.1) };
    }
}

struct Sample(&'static Gst, Ptr);

impl Sample {
    fn bytes(&self) -> Vec<u8> {
        unsafe {
            let b = (self.0.gst_sample_get_buffer)(self.1);
            if b.is_null() {
                return vec![];
            }
            let mut to = vec![0; (self.0.gst_buffer_get_size)(b)];
            let n = (self.0.gst_buffer_extract)(b, 0, to.as_mut_ptr().cast(), to.len());
            to.truncate(n);
            to
        }
    }

    fn size(&self) -> (u32, u32) {
        let (mut w, mut h) = (0, 0);
        unsafe {
            let c = (self.0.gst_sample_get_caps)(self.1);
            if !c.is_null() {
                let s = (self.0.gst_caps_get_structure)(c, 0);
                (self.0.gst_structure_get_int)(s, c"width".as_ptr(), &mut w);
                (self.0.gst_structure_get_int)(s, c"height".as_ptr(), &mut h);
            }
        }
        (w.max(0) as u32, h.max(0) as u32)
    }
}

impl Drop for Sample {
    fn drop(&mut self) {
        unsafe { (self.0.gst_mini_object_unref)(self.1) };
    }
}

fn uri(g: &Gst, path: &Path) -> Option<String> {
    let path = CString::new(path.to_str()?).ok()?;
    let mut error = std::ptr::null_mut();
    unsafe {
        let s = (g.gst_filename_to_uri)(path.as_ptr(), &mut error);
        if s.is_null() {
            (g.g_clear_error)(&mut error);
            return None;
        }
        let out = CStr::from_ptr(s).to_str().ok().map(str::to_string);
        (g.g_free)(s.cast());
        out
    }
}

/// What it does now, for whoever draws it.
#[derive(Default)]
pub struct Now {
    pub at: f64,
    /// How long it is, once known.
    pub len: f64,
    pub playing: bool,
    pub ended: bool,
    /// It can't be played: there is nothing here to play with, or not this.
    pub failed: Option<&'static str>,
    /// The picture to show, if there is a new one: its size, and its pixels.
    pub picture: Option<(u32, u32, Vec<u8>)>,
}

pub enum Do {
    Play(bool),
    Go(f64),
    Speed(f64),
    Mute(bool),
    /// Its pictures in another size, in the screen's points.
    Size(u32, u32),
}

#[cfg(target_arch = "wasm32")]
pub use crate::page::Player;

/// Something being played. It stops when this goes.
#[cfg(not(target_arch = "wasm32"))]
pub struct Player {
    to: Sender<Do>,
    pub now: Arc<Mutex<Now>>,
}

pub fn no_player() -> &'static str {
    tr!("這台電腦沒有可以播放的 GStreamer")
}
pub fn cannot() -> &'static str {
    tr!("這裡無法播放這個格式")
}

#[cfg(not(target_arch = "wasm32"))]
impl Player {
    /// Of a file, waiting at `from` seconds; `size`: with pictures, so large.
    pub fn new(path: &Path, size: Option<(u32, u32)>, from: f64, waker: Waker) -> Player {
        let (to, rx) = channel();
        let now = Arc::new(Mutex::new(Now { at: from, ..Now::default() }));
        let (path, seen) = (path.to_path_buf(), now.clone());
        let _ = crate::sys::thread::Builder::new().name("player".into()).spawn(move || {
            if let Err(why) = crate::remote::ready(&path).map_err(|_| cannot()).and_then(|_| play(&path, size, from, &seen, &rx, &waker)) {
                let mut n = seen.lock().unwrap();
                (n.failed, n.playing) = (Some(why), false);
            }
            waker.wake();
        });
        Player { to, now }
    }

    pub fn tell(&self, what: Do) {
        let _ = self.to.send(what);
    }
}

fn caps((w, h): (u32, u32)) -> String {
    format!("video/x-raw,format=RGBA,width={w},height={h},pixel-aspect-ratio=1/1")
}

fn play(path: &Path, size: Option<(u32, u32)>, from: f64, now: &Mutex<Now>, rx: &Receiver<Do>, waker: &Waker) -> Result<(), &'static str> {
    let g = gst().ok_or(no_player())?;
    let uri = uri(g, path).ok_or(cannot())?;
    // Pictures (1), sound (2), its loudness made here (16). Black beside a picture of another shape.
    let video = size.map(|s| format!("flags=0x13 video-sink=\"videoconvertscale add-borders=true ! capsfilter name=size caps={} ! appsink name=out max-buffers=2\"", caps(s)));
    let what = format!("playbin name=all {}", video.as_deref().unwrap_or("flags=0x12"));
    // Faster or slower, a voice stays as high as it was.
    let line = Line::new(g, &format!("{what} audio-filter=scaletempo")).or_else(|| Line::new(g, &what)).ok_or(cannot())?;
    // By name it finds what is within; the playbin is all there is.
    let all = std::mem::ManuallyDrop::new(Part(g, line.all));
    all.set("uri", &uri);
    line.state(PAUSED);
    if !line.ready() {
        return Err(cannot());
    }
    // In it only once it knows there are pictures.
    let (out, wide) = (line.part(c"out"), line.part(c"size"));
    let len = line.time(g.gst_element_query_duration).unwrap_or(0.0);
    let (mut playing, mut speed) = (false, 1.0);
    let soon = |ms| Some(Instant::now() + Duration::from_millis(ms));
    // Standing still, a picture is waited for until then.
    let mut due = soon(2000);
    if from > 0.0 && from < len {
        line.go(from, speed);
    }
    {
        let mut n = now.lock().unwrap();
        n.len = len;
    }
    waker.wake();
    let show = |s: Sample| {
        let ((w, h), px) = (s.size(), s.bytes());
        if px.len() == w as usize * h as usize * 4 {
            now.lock().unwrap().picture = Some((w, h, px));
        }
    };
    let (mut told, mut kept) = (Instant::now(), None);
    loop {
        // While it stands still nothing is done until something is asked.
        let first = if let Some(d) = kept.take() {
            Ok(d)
        } else if playing || due.is_some() {
            rx.try_recv().map_err(|e| e == std::sync::mpsc::TryRecvError::Disconnected)
        } else {
            rx.recv().map_err(|_| true)
        };
        let mut asked = match first {
            Ok(d) => Some(d),
            Err(true) => return Ok(()),
            Err(false) => None,
        };
        // Of many places on the way, the last.
        let mut place = None;
        while let Some(d) = asked {
            match d {
                Do::Play(on) => {
                    let mut n = now.lock().unwrap();
                    if on && n.ended {
                        place = Some(0.0);
                    }
                    (playing, n.playing, n.ended) = (on, on, false);
                    drop(n);
                    if on && place.is_some() {
                        line.go(place.take().unwrap_or(0.0), speed);
                    }
                    line.state(if on { PLAYING } else { PAUSED });
                    due = soon(200);
                }
                Do::Go(to) => place = Some(to),
                Do::Speed(to) => {
                    speed = to;
                    place = place.or(line.time(g.gst_element_query_position));
                }
                Do::Mute(on) => all.set("mute", if on { "true" } else { "false" }),
                Do::Size(w, h) => {
                    if let Some(p) = &wide {
                        p.set("caps", &caps((w, h)));
                        // Standing still, it is drawn again only when it goes there again.
                        if !playing {
                            place = place.or(line.time(g.gst_element_query_position));
                        }
                    }
                }
            }
            asked = rx.try_recv().ok();
        }
        if let Some(to) = place {
            line.go(to, speed);
            let mut n = now.lock().unwrap();
            (n.at, n.ended) = (to, false);
            drop(n);
            due = soon(2000);
        }
        let mut new = false;
        match &out {
            Some(o) => {
                if let Some(s) = o.pull(Duration::from_millis(if playing { 100 } else { 40 }), !playing) {
                    show(s);
                    (new, due) = (true, None);
                } else if due.is_some_and(|t| t < Instant::now()) {
                    due = None;
                }
            }
            None if playing => match rx.recv_timeout(Duration::from_millis(50)) {
                Ok(d) => {
                    kept = Some(d);
                }
                Err(RecvTimeoutError::Timeout) => new = told.elapsed() > Duration::from_millis(90),
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            },
            None => (new, due) = (true, None),
        }
        if let Some(what) = line.news() {
            what.map_err(|_| cannot())?;
            line.state(PAUSED);
            playing = false;
            let mut n = now.lock().unwrap();
            (n.playing, n.ended, n.at) = (false, true, n.len);
            new = true;
        } else if let Some(at) = line.time(g.gst_element_query_position) {
            now.lock().unwrap().at = at;
        }
        if new {
            told = Instant::now();
            waker.wake();
        }
    }
}

/// The longest sound whose loudness is worked out.
pub const LONG: f64 = 15.0 * 60.0;
/// How finely it is read.
pub const FINE: usize = 600;

/// How long a sound is, and how loud along it (waveOf in ui/src/AudioCard.tsx; not of a long one).
#[cfg(not(target_arch = "wasm32"))]
pub fn wave(path: &Path) -> Option<(f64, Vec<f32>)> {
    let g = gst()?;
    // Few samples are plenty to draw.
    let line = Line::new(g, "uridecodebin name=from ! audioconvert ! audioresample ! audio/x-raw,format=S16LE,rate=8000,channels=2 ! appsink name=out sync=false max-buffers=8")?;
    line.part(c"from")?.set("uri", &uri(g, path)?);
    let out = line.part(c"out")?;
    line.state(PAUSED);
    if !line.ready() {
        return None;
    }
    let len = line.time(g.gst_element_query_duration)?;
    if !(0.05..=LONG).contains(&len) {
        return Some((len, vec![]));
    }
    line.state(PLAYING);
    let step = ((len * 16000.0) as usize / FINE).max(1);
    let (mut all, mut sum, mut n) = (Vec::with_capacity(FINE + 1), 0.0f64, 0);
    while let Some(s) = out.pull(Duration::from_secs(5), false) {
        for b in s.bytes().as_chunks::<2>().0 {
            let v = i16::from_le_bytes(*b) as f64 / 32768.0;
            (sum, n) = (sum + v * v, n + 1);
            if n == step {
                all.push((sum / n as f64).sqrt() as f32);
                (sum, n) = (0.0, 0);
            }
        }
    }
    Some((len, all))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn made(name: &str) -> std::path::PathBuf {
        std::path::PathBuf::from(std::env::var("MEDIA").expect("a folder with test43.mp4 and tone.mp3")).join(name)
    }

    fn quiet() -> Waker {
        Waker::new(|| {})
    }

    fn until(p: &Player, what: &str, f: impl Fn(&mut Now) -> bool) {
        let since = Instant::now();
        while !f(&mut p.now.lock().unwrap()) {
            assert!(since.elapsed() < Duration::from_secs(8), "never: {what}");
            crate::sys::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    #[ignore = "needs GStreamer and files"]
    fn plays_for_real() {
        // Used wrongly, GStreamer ends the test.
        std::env::set_var("G_DEBUG", "fatal-criticals");
        let p = Player::new(&made("test43.mp4"), Some((320, 180)), 0.0, quiet());
        p.tell(Do::Mute(true));
        let taken = std::cell::RefCell::new(None);
        until(&p, "its first picture", |n| { *taken.borrow_mut() = n.picture.take(); assert_eq!(n.failed, None); taken.borrow().is_some() });
        let (w, h, px) = taken.take().unwrap();
        assert_eq!((w, h), (320, 180));
        // Black beside a picture of 4 by 3; something in it.
        assert_eq!(px[90 * 320 * 4..][..4], [0, 0, 0, 255]);
        assert!(px[90 * 320 * 4 + 160 * 4..][..3].iter().any(|&c| c > 20));
        assert!((p.now.lock().unwrap().len - 4.0).abs() < 0.2);
        p.tell(Do::Play(true));
        until(&p, "going", |n| n.at > 0.3 && n.picture.take().is_some());
        p.tell(Do::Play(false));
        p.tell(Do::Size(640, 360));
        until(&p, "larger, standing still", |n| n.picture.take().is_some_and(|x| x.0 == 640));
        p.tell(Do::Go(3.5));
        until(&p, "further on", |n| (n.at - 3.5).abs() < 0.1 && n.picture.take().is_some());
        p.tell(Do::Speed(2.0));
        p.tell(Do::Play(true));
        until(&p, "its end", |n| n.ended);
        p.tell(Do::Play(true));
        until(&p, "from the start again", |n| !n.ended && n.at > 0.1 && n.at < 2.0);

        let p = Player::new(&made("tone.mp3"), None, 0.0, quiet());
        until(&p, "how long", |n| (n.len - 3.0).abs() < 0.2);
        p.tell(Do::Mute(true));
        p.tell(Do::Play(true));
        until(&p, "going", |n| n.at > 0.2);
        let w = wave(&made("tone.mp3")).unwrap().1;
        assert!((590..620).contains(&w.len()), "{}", w.len());
        assert!(w.iter().cloned().fold(0.0, f32::max) > 2.0 * w[10]);

        let p = Player::new(&made("none.mp4"), Some((320, 180)), 0.0, quiet());
        until(&p, "it says it can't", |n| n.failed == Some(cannot()));
    }
}
