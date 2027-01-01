//! What agents share in the chat: pictures side by side, sounds with their wave, videos to play
//! (ui/src/ImageWall.tsx, AudioCard.tsx, VideoCard.tsx). Pictures are read here and kept no larger
//! than they are drawn; a video is decoded only while it plays, and what is out of sight let go of.

use crate::icons;
use crate::look::{look, Icon};
use crate::model::Msg;
use crate::play::{self, Do, Player};
use crate::remote;
use crate::view::{Act, Window};
use cpui::{Bitmap, ClipboardImage, Color, CursorIcon, FileDialog, FillRule, Gradient, Key, Painter, Path as Line, Place, Rect, Response, Sizing, Ui, Waker};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use crate::sys::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Picture,
    Sound,
    Video,
}

/// A file shown by its name (ui/src/pictures.ts).
pub fn kind_of(path: &str) -> Option<Kind> {
    let kind = path.rsplit_once('.')?.1.to_lowercase();
    Some(match kind.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "ico" => Kind::Picture,
        "mp4" | "m4v" | "webm" | "mov" | "ogv" => Kind::Video,
        "mp3" | "m4a" | "aac" | "wav" | "ogg" | "oga" | "opus" | "flac" => Kind::Sound,
        _ => return None,
    })
}

/// Whether a file is a picture by its name, also of a kind that can't be shown here.
pub fn is_picture(path: &str) -> bool {
    let kind = path.rsplit_once('.').map(|x| x.1.to_lowercase()).unwrap_or_default();
    kind_of(path) == Some(Kind::Picture) || ["bmp", "avif", "heic", "tif", "tiff"].contains(&kind.as_str())
}

#[derive(Debug, Clone, PartialEq)]
pub struct Share {
    pub id: String,
    pub path: String,
    pub title: String,
    /// What a picture was made of.
    pub prompt: String,
    pub kind: Kind,
}

impl Share {
    pub fn of(id: &str, path: &str) -> Option<Share> {
        Some(Share { id: id.into(), path: path.into(), title: String::new(), prompt: String::new(), kind: kind_of(path)? })
    }

    pub fn name(&self) -> &str {
        if self.title.is_empty() { self.path.rsplit(['/', '\\']).next().unwrap_or(&self.path) } else { &self.title }
    }
}

/// What a turn's tool calls shared, in its order; what failed or isn't done is left out, and a file
/// shared twice is there once.
pub fn shared<'a>(calls: impl Iterator<Item = &'a Msg>) -> Vec<Share> {
    let mut out: Vec<Share> = Vec::new();
    for m in calls.filter(|m| !m.is_error && m.result.is_some()) {
        let one = if m.name == "ImageGeneration" {
            Share::of(&m.id, &m.detail).filter(|s| s.kind == Kind::Picture).map(|s| Share { prompt: m.summary.clone(), ..s })
        } else if m.name.strip_suffix("file_share").is_some_and(|b| b.is_empty() || b.ends_with("__") || b.ends_with('.')) {
            let said: serde_json::Value = serde_json::from_str(&m.detail).unwrap_or_default();
            said["path"].as_str().and_then(|p| Share::of(&m.id, p)).map(|s| Share { title: said["title"].as_str().unwrap_or("").trim().into(), ..s })
        } else {
            None
        };
        out.extend(one.filter(|s| out.iter().all(|o| o.path != s.path)));
    }
    out
}

/// How a picture is wanted: a square cut out of its middle, or all of it within these.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Want {
    Square(u32),
    Within(u32, u32),
}

/// Larger than any screen: past it a picture is made smaller, to be looked at whole.
const WHOLE: Want = Want::Within(4096, 4096);

enum Job {
    Picture(PathBuf, Want),
    Wave(PathBuf),
}

enum Done {
    /// The picture, and what its file is known by.
    Picture(PathBuf, Want, Option<(Bitmap, u64)>),
    Wave(PathBuf, Option<(f64, Vec<f32>)>),
}

struct Pic {
    seen: u64,
    /// Nothing: not read yet; in it nothing: it can't be.
    got: Option<Option<(Bitmap, u64)>>,
}

/// A video or sound on the page.
struct Play {
    seen: u64,
    player: Option<Player>,
    /// The last picture there was.
    picture: Option<Bitmap>,
    asked: bool,
    at: f64,
    len: f64,
    playing: bool,
    ended: bool,
    failed: Option<&'static str>,
    muted: bool,
    speed: usize,
    size: (u32, u32),
    /// When it was last told something, or played.
    touched: Instant,
    /// Where it is drawn; its buttons show while the pointer is over it.
    area: Rect,
    /// A sound's loudness along its length.
    wave: Option<Vec<f32>>,
}

const SPEEDS: [f64; 4] = [1.0, 1.5, 2.0, 0.5];
/// How long one that stands still keeps its decoder.
const REST: Duration = Duration::from_secs(4);
/// How much of the pictures out of sight is kept.
const KEPT: usize = 24 << 20;

/// A picture looked at whole, of those shared with it.
struct Open {
    panel: String,
    root: PathBuf,
    all: Vec<Share>,
    at: usize,
    zoom: f32,
    pan: (f32, f32),
    from: Option<((f32, f32), (f32, f32))>,
    /// Where it is shown, as last drawn.
    area: Rect,
}

impl Open {
    /// What is at `about`, told from the middle of the stage, stays there.
    fn closer(&mut self, to: f32, about: (f32, f32)) {
        let to = to.clamp(0.25, 8.0);
        let by = to / self.zoom;
        self.zoom = to;
        self.pan = if to <= 1.0 { (0.0, 0.0) } else { (about.0 - (about.0 - self.pan.0) * by, about.1 - (about.1 - self.pan.1) * by) };
    }
}

pub struct Media {
    turn: u64,
    pics: HashMap<(PathBuf, Want), Pic>,
    plays: HashMap<String, Play>,
    to: Option<Sender<Job>>,
    back: (Sender<Done>, Receiver<Done>),
    open: Option<Open>,
    /// The video that has all of the window.
    full: Option<(String, PathBuf)>,
    /// What a place to save it is asked for.
    saving: Option<PathBuf>,
}

impl Default for Media {
    fn default() -> Media {
        Media { turn: 0, pics: HashMap::new(), plays: HashMap::new(), to: None, back: channel(), open: None, full: None, saving: None }
    }
}

/// Reads a picture, no larger than wanted.
#[cfg(not(target_arch = "wasm32"))]
fn read(path: &Path, want: Want) -> Option<(Bitmap, u64)> {
    use image::ImageDecoder;
    let bytes = crate::sys::len(path).filter(|n| *n <= 64 << 20).and_then(|_| crate::sys::fs::read(path).ok())?;
    let svg = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg"));
    // How large it is to be, of one so large.
    let size = |w: f64, h: f64, grow: bool| {
        let k = match want {
            Want::Square(s) => (s as f64 / w).max(s as f64 / h),
            Want::Within(x, y) => (x as f64 / w).min(y as f64 / h),
        };
        let k = if grow { k } else { k.min(1.0) };
        ((w * k).round().max(1.0) as u32, (h * k).round().max(1.0) as u32)
    };
    let mut img = if svg { drawn(&bytes, |w, h| size(w, h, want != WHOLE))? } else {
        let mut r = image::ImageReader::new(std::io::Cursor::new(&bytes)).with_guessed_format().ok()?;
        let mut limits = image::Limits::default();
        limits.max_alloc = Some(256 << 20);
        r.limits(limits);
        let mut d = r.into_decoder().ok()?;
        let turned = d.orientation().ok();
        let mut i = image::DynamicImage::from_decoder(d).ok()?;
        turned.into_iter().for_each(|t| i.apply_orientation(t));
        let (w, h) = size(i.width() as f64, i.height() as f64, false);
        if (w, h) == (i.width(), i.height()) { i.into_rgba8() } else { i.thumbnail_exact(w, h).into_rgba8() }
    };
    if let Want::Square(s) = want {
        let (w, h) = img.dimensions();
        let (cw, ch) = (w.min(s), h.min(s));
        img = image::imageops::crop_imm(&img, (w - cw) / 2, (h - ch) / 2, cw, ch).to_image();
    }
    let (w, h) = img.dimensions();
    // By the whole file: two may look the same as small as this, or in their middle.
    let mut hash = DefaultHasher::new();
    bytes.hash(&mut hash);
    Some((Bitmap::from_rgba(w, h, img.into_raw())?, hash.finish()))
}

/// An SVG's, by itself: nothing it names is fetched or read.
#[cfg(not(target_arch = "wasm32"))]
fn drawn(bytes: &[u8], size: impl Fn(f64, f64) -> (u32, u32)) -> Option<image::RgbaImage> {
    use resvg::{tiny_skia, usvg};
    let mut o = usvg::Options::default();
    o.image_href_resolver.resolve_string = Box::new(|_, _| None);
    // The computer's fonts are looked through only for one with words.
    if bytes.windows(5).any(|w| w == b"<text") {
        o.fontdb_mut().load_system_fonts();
        o.font_family = "sans-serif".into();
    }
    let tree = usvg::Tree::from_data(bytes, &o).ok()?;
    let s = tree.size();
    let (w, h) = size(s.width() as f64, s.height() as f64);
    let mut to = tiny_skia::Pixmap::new(w, h)?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(w as f32 / s.width(), h as f32 / s.height()), &mut to.as_mut());
    let px = to.pixels().iter().flat_map(|p| { let c = p.demultiply(); [c.red(), c.green(), c.blue(), c.alpha()] }).collect();
    image::RgbaImage::from_raw(w, h, px)
}

fn clock(s: f64) -> String {
    format!("{}:{:02}", s as u64 / 60, s as u64 % 60)
}

/// A button that is painted: its name, its size, and how, given whether the pointer is on it.
fn button(ui: &mut Ui<'_>, name: &str, (w, h): (f32, f32), f: impl FnOnce(&mut Painter<'_>, bool)) -> Response {
    ui.key(name, |ui| {
        let over = ui.local("over", || false);
        let r = ui.canvas(w, h).aria_role(cpui::accesskit::Role::Button).aria_label(name).paint(|p| f(p, over));
        let now = r.hovered();
        ui.local_mut("over", || false, |o| *o = now);
        if now {
            ui.set_cursor(CursorIcon::Pointer);
        }
        ui.tooltip(&r, name);
        r
    })
}

/// The same with an icon, light on what is dark.
fn glass(ui: &mut Ui<'_>, name: &str, icon: Icon, size: f32, ground: f32) -> Response {
    let mut r = None;
    ui.key((name, "icon"), |ui| {
        let over = ui.local("lit", || false);
        let c = if ground > 0.0 { Color::hex(0x141416).alpha(ground + if over { 0.15 } else { 0.0 }) } else { Color::hex(0xffffff).alpha(if over { 0.14 } else { 0.0 }) };
        ui.stack().size(size, size).rounded(8).bg(c).children(|ui| {
            ui.row().fill().center().children(|ui| drop(ui.icon(icon).size(size * 0.52).text_color(Color::hex(0xf2f2f2))));
            // Over its icon, which would take the clicks.
            r = Some(button(ui, name, (size, size), |_, _| {}));
        });
        let now = r.as_ref().is_some_and(|r| r.hovered());
        ui.local_mut("lit", || false, |o| *o = now);
    });
    r.unwrap()
}

/// The sign to play, or to stop, in the middle.
fn sign(p: &mut Painter<'_>, playing: bool, size: f32, color: Color) {
    let (w, h) = p.size();
    let (k, x, y) = (size / 24.0, (w - size) / 2.0, (h - size) / 2.0);
    if playing {
        for left in [7.0, 13.5] {
            p.rect(Rect::new(x + left * k, y + 5.0 * k, 3.5 * k, 14.0 * k), color);
        }
    } else {
        let mut l = Line::new();
        l.move_to(x + 7.0 * k, y + 4.5 * k);
        l.line_to(x + 19.0 * k, y + 12.0 * k);
        l.line_to(x + 7.0 * k, y + 19.5 * k);
        l.close();
        p.fill_path(&l, FillRule::NonZero, color);
    }
}

impl Media {
    /// What couldn't be had while the line was down is tried again.
    pub fn again(&mut self) {
        self.pics.retain(|_, p| !matches!(p.got, Some(None)));
        self.plays.retain(|_, p| p.failed.is_none());
    }

    fn job(&mut self, waker: Waker, job: Job) {
        let back = self.back.0.clone();
        #[cfg(target_arch = "wasm32")]
        {
            crate::sys::later(async move {
                let _ = back.send(match job {
                    Job::Picture(p, want) => {
                        let (square, size) = match want {
                            Want::Square(s) => (true, (s, s)),
                            Want::Within(w, h) => (false, (w, h)),
                        };
                        let got = crate::page::read(&p, square, size, want == WHOLE).await;
                        Done::Picture(p, want, got)
                    }
                    Job::Wave(p) => { let got = crate::page::loudness(&p).await; Done::Wave(p, got) }
                });
                waker.wake();
            });
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
        let to = self.to.get_or_insert_with(|| {
            let (to, jobs) = channel();
            // One at a time: many pictures aren't all held whole at once.
            let _ = crate::sys::thread::Builder::new().name("media".into()).spawn(move || {
                for j in jobs {
                    let done = match j {
                        Job::Picture(p, want) => { let got = remote::ready(&p).ok().and_then(|_| read(&p, want)); Done::Picture(p, want, got) }
                        Job::Wave(p) => { let got = remote::ready(&p).ok().and_then(|_| play::wave(&p)); Done::Wave(p, got) }
                    };
                    if back.send(done).is_err() {
                        return;
                    }
                    waker.wake();
                }
            });
            to
        });
        let _ = to.send(job);
        }
    }

    /// The picture as wanted: nothing while it is read, in it nothing if it can't be.
    fn picture(&mut self, ui: &Ui<'_>, path: &Path, want: Want) -> Option<Option<(Bitmap, u64)>> {
        let key = (path.to_path_buf(), want);
        if let Some(p) = self.pics.get_mut(&key) {
            p.seen = self.turn;
            return p.got.clone();
        }
        self.job(ui.waker(), Job::Picture(key.0.clone(), want));
        self.pics.insert(key, Pic { seen: self.turn, got: None });
        None
    }

    /// Before the window is drawn: what was read, and the keys of what is over it.
    pub fn news(&mut self, ui: &mut Ui<'_>) {
        self.turn += 1;
        while let Ok(d) = self.back.1.try_recv() {
            match d {
                Done::Picture(path, want, got) => {
                    if let Some(p) = self.pics.get_mut(&(path, want)) {
                        p.got = Some(got);
                    }
                }
                Done::Wave(path, got) => {
                    let (len, wave) = got.unwrap_or_default();
                    for p in self.plays.iter_mut().filter(|(k, _)| k.ends_with(&*path.to_string_lossy())).map(|(_, p)| p) {
                        (p.len, p.wave) = (p.len.max(len), Some(wave.clone()));
                    }
                }
            }
        }
        if self.full.is_some() && ui.take_key(Key::Escape) {
            self.full = None;
            ui.set_fullscreen(false);
        }
        if let Some(o) = &mut self.open {
            let n = o.all.len();
            let step = if ui.take_key(Key::Left) { n - 1 } else if ui.take_key(Key::Right) { 1 } else { 0 };
            if step % n.max(1) != 0 {
                (o.at, o.zoom, o.pan) = ((o.at + step) % n, 1.0, (0.0, 0.0));
            }
            for c in ui.input().text.chars() {
                o.closer(match c { '+' | '=' => o.zoom * 1.25, '-' => o.zoom / 1.25, '0' => 1.0, _ => o.zoom }, (0.0, 0.0));
            }
            if ui.take_key(Key::Escape) {
                self.open = None;
            }
        }
    }

    /// After it: what is out of sight stops, and is let go of.
    pub fn rest(&mut self, ui: &mut Ui<'_>) {
        let turn = self.turn;
        for p in self.plays.values_mut() {
            if p.player.is_none() {
                continue;
            }
            let shown = |p: &Play| p.picture.is_some() || p.failed.is_some() || p.wave.is_some();
            if p.seen != turn {
                // What it had got to is kept; left before its first picture, it is asked for it again.
                p.news();
                p.asked = shown(p);
                (p.player, p.playing) = (None, false);
            } else if p.playing {
                p.touched = Instant::now();
            } else if shown(p) && p.touched.elapsed() > REST {
                p.player = None;
            } else {
                ui.request_repaint_after(REST);
            }
        }
        let bytes = |b: &Bitmap| b.rgba().len();
        let mut far: Vec<(u64, usize)> = self.pics.values().filter(|p| p.seen != turn).map(|p| (p.seen, p.got.iter().flatten().map(|g| bytes(&g.0)).sum())).collect();
        far.sort_by(|a, b| b.cmp(a));
        let mut sum = 0;
        let oldest = far.iter().find(|(_, n)| { sum += n; sum > KEPT }).map(|f| f.0);
        // One looked at whole goes at once.
        self.pics.retain(|(_, want), p| p.seen == turn || *want != WHOLE && oldest.is_none_or(|o| p.seen > o));
        let mut far: Vec<u64> = self.plays.values().filter(|p| p.seen != turn && p.picture.is_some()).map(|p| p.seen).collect();
        far.sort_unstable();
        if far.len() > 12 {
            let oldest = far[far.len() - 12];
            // Where it was is kept.
            for p in self.plays.values_mut().filter(|p| p.seen < oldest) {
                (p.picture, p.asked) = (None, false);
            }
        }
    }

    /// Everything of a turn: pictures, then sounds, then videos.
    pub fn show(&mut self, ui: &mut Ui<'_>, acts: &mut Vec<Act>, all: &[Share], panel: &str, root: &Path) {
        let of = |k: Kind| all.iter().filter(move |s| s.kind == k);
        ui.column().w_fill().gap(6).children(|ui| {
            let pics: Vec<&Share> = of(Kind::Picture).collect();
            if !pics.is_empty() {
                self.wall(ui, acts, &pics, panel, root);
            }
            for s in of(Kind::Sound) {
                ui.key(&s.id, |ui| self.sound(ui, acts, s, panel, root));
            }
            for s in of(Kind::Video) {
                ui.key(&s.id, |ui| self.video(ui, acts, s, panel, root));
            }
        });
    }

    fn wall(&mut self, ui: &mut Ui<'_>, acts: &mut Vec<Act>, pics: &[&Share], panel: &str, root: &Path) {
        let (l, k) = (look(ui), ui.scale_factor());
        let one = pics.len() == 1;
        let px = |x: f32| (x * k).round() as u32;
        let (w, h) = if one { (ui.available_width().min(360.0), 270.0) } else { (128.0, 128.0) };
        let want = if one { Want::Within(px(360.0), px(270.0)) } else { Want::Square(px(128.0)) };
        let got: Vec<_> = pics.iter().map(|p| self.picture(ui, &remote::at(root, &p.path), want)).collect();
        let mark = |i: usize| got[i].as_ref().and_then(|g| g.as_ref()).map(|g| g.1);
        // The same picture by two names is there once.
        let shown: Vec<usize> = (0..pics.len()).filter(|&i| mark(i).is_none_or(|m| (0..i).all(|j| mark(j) != Some(m)))).collect();
        ui.flow().w_fill().gap(6).children(|ui| {
            for (n, &i) in shown.iter().enumerate() {
                let p = pics[i];
                ui.key(&p.id, |ui| {
                    let (_, r) = ui.stack().size(w, h).rounded(10).overflow_hidden().bg(l.raised).border(1, l.line).hover(|s| s.border(1, l.dim)).children_with_response(|ui| {
                        ui.column().fill().center().p(1).children(|ui| match &got[i] {
                            Some(Some((b, _))) => {
                                let (bw, bh) = b.size();
                                ui.image(b).alt(p.name()).size(bw as f32 / k, bh as f32 / k);
                            }
                            // Gone, or no picture it can read: its name, and it still opens.
                            Some(None) => ui.column().px(8).gap(6).items_center().children(|ui| {
                                ui.icon(icons::IMAGE).size(18).text_color(l.dim);
                                ui.text(p.name()).text_size(11.5).text_color(l.dim).line_clamp(3);
                            }),
                            None => {}
                        });
                    });
                    if r.hovered() {
                        ui.set_cursor(CursorIcon::Pointer);
                    }
                    if r.clicked() {
                        self.look_at(shown.iter().map(|&i| pics[i].clone()).collect(), n, panel, root);
                    }
                    ui.context_menu(&r).children(|ui| self.menu(ui, acts, p, panel, root));
                });
            }
        });
    }

    /// None is looked at whole.
    pub fn still(&self) -> bool {
        self.open.is_none() && self.full.is_none()
    }

    pub fn look_at(&mut self, all: Vec<Share>, at: usize, panel: &str, root: &Path) {
        self.open = Some(Open { panel: panel.into(), root: root.into(), all, at, zoom: 1.0, pan: (0.0, 0.0), from: None, area: Rect::default() });
    }

    /// A picture the human sends or sent, small (in `within`) among what goes with the words: whether it can be shown, and was pressed.
    pub fn chip(&mut self, ui: &mut Ui<'_>, path: &str, root: &Path, within: (f32, f32)) -> (bool, bool) {
        let (l, k) = (look(ui), ui.scale_factor());
        let b = self.picture(ui, &remote::at(root, path), Want::Within((within.0 * k) as u32, (within.1 * k) as u32));
        let Some(Some((b, _))) = b else {
            if b.is_none() {
                ui.row().size(within.1, within.1).rounded(7).bg(l.raised).children(|_| {});
            }
            return (b.is_none(), false);
        };
        let (w, h) = b.size();
        let (_, r) = ui.row().rounded(7).p(2).border(1, l.line_strong).hover(|s| s.border(1, l.dim)).children_with_response(|ui| drop(ui.image(&b).alt(path).size(w as f32 / k, h as f32 / k)));
        if r.hovered() {
            ui.set_cursor(CursorIcon::Pointer);
        }
        (true, r.clicked())
    }

    /// One picture as wide as there is room for; a click looks at it closer.
    pub fn whole(&mut self, ui: &mut Ui<'_>, s: &Share, panel: &str, root: &Path) {
        let (l, k, room) = (look(ui), ui.scale_factor(), ui.available_width());
        // In steps: the panel made wider would have it made anew at each point.
        let want = Want::Within(((room * k / 64.0).ceil() * 64.0) as u32, 4096);
        match self.picture(ui, &remote::at(root, &s.path), want) {
            None => ui.row().w_fill().h(120).center().children(|ui| drop(ui.spinner())),
            Some(None) => drop(ui.text(tr!("這張圖打不開。")).text_size(13).text_color(l.dim)),
            Some(Some((b, _))) => {
                let (w, h) = (b.size().0 as f32 / k, b.size().1 as f32 / k);
                let by = (room / w).min(1.0);
                // A picture by itself takes no clicks.
                let (_, r) = ui.row().hover(|s| s).children_with_response(|ui| drop(ui.image(&b).alt(s.name()).size(w * by, h * by)));
                if r.hovered() {
                    ui.set_cursor(CursorIcon::Pointer);
                }
                if r.clicked() {
                    self.look_at(vec![s.clone()], 0, panel, root);
                }
            }
        }
    }

    fn menu(&mut self, ui: &mut Ui<'_>, acts: &mut Vec<Act>, s: &Share, panel: &str, root: &Path) {
        if ui.menu_item(tr!("引用到對話")).icon(icons::QUOTE).clicked() {
            acts.push(Act::Attach { panel: panel.into(), path: s.path.clone() });
        }
        if ui.menu_item(tr!("另存新檔")).icon(icons::DOWNLOAD).clicked() {
            self.save(ui, remote::at(root, &s.path));
        }
        if ui.menu_item(tr!("用系統的程式打開")).icon(icons::OPEN).clicked() {
            acts.push(Act::File { panel: panel.into(), path: s.path.clone() });
        }
    }

    /// Asks where a copy of it is to be put.
    pub fn save(&mut self, ui: &mut Ui<'_>, from: PathBuf) {
        // A browser asks by itself, or puts it where it puts all.
        if !crate::sys::WEB {
            ui.show_file_dialog("media-save", FileDialog::save_file().file_name(from.file_name().map_or("file".into(), |n| n.to_string_lossy().to_string())));
        }
        self.saving = Some(from);
    }

    /// In a browser: what is to be downloaded.
    #[cfg(target_arch = "wasm32")]
    pub fn to_save(&mut self) -> Option<PathBuf> {
        self.saving.take()
    }

    fn play_of(&mut self, id: &str, path: &Path) -> &mut Play {
        let turn = self.turn;
        // By its file too, which its wave is told by.
        let p = self.plays.entry(format!("{id}\n{}", path.display())).or_insert_with(|| Play {
            seen: turn, player: None, picture: None, asked: false, at: 0.0, len: 0.0, playing: false, ended: false, failed: None, muted: false,
            speed: 0, size: (0, 0), touched: Instant::now(), area: Rect::default(), wave: None,
        });
        p.seen = turn;
        p.news();
        p
    }

    /// The others stop when one begins.
    fn alone(&mut self, but: &str) {
        for (_, p) in self.plays.iter_mut().filter(|(k, p)| p.playing && k.split('\n').next() != Some(but)) {
            p.go(Do::Play(false));
        }
    }

    fn video(&mut self, ui: &mut Ui<'_>, acts: &mut Vec<Act>, s: &Share, panel: &str, root: &Path) {
        let l = look(ui);
        let path = remote::at(root, &s.path);
        let w = ui.available_width().min(480.0);
        let whole = self.full.as_ref().is_some_and(|f| f.0 == s.id);
        ui.column().w(w).gap(6).children(|ui| {
            let failed = self.play_of(&s.id, &path).failed;
            if let Some(why) = failed {
                ui.column().size(w, w * 9.0 / 16.0).rounded(14).bg(l.raised).border(1, l.line).center().gap(8).children(|ui| {
                    ui.text(why).text_size(12.5).text_color(l.dim);
                    if ui.button(tr!("用系統的程式打開")).small().clicked() {
                        acts.push(Act::File { panel: panel.into(), path: s.path.clone() });
                    }
                });
            } else if whole {
                ui.column().size(w, w * 9.0 / 16.0).rounded(14).bg(Color::hex(0)).children(|_| {});
            } else {
                self.stage(ui, Some((acts, s, panel, root)), &s.id, &path, (w, w * 9.0 / 16.0), false);
            }
            ui.row().w_fill().px(2).children(|ui| drop(ui.text(s.name()).text_size(12.5).text_color(l.dim).truncate()));
        });
    }

    /// Where a video plays, with its buttons over it.
    fn stage(&mut self, ui: &mut Ui<'_>, more: Option<(&mut Vec<Act>, &Share, &str, &Path)>, id: &str, path: &Path, (w, h): (f32, f32), full: bool) {
        let k = ui.scale_factor();
        // Even, as decoders like them.
        let size = ((w * k / 2.0).round() as u32 * 2, (h * k / 2.0).round() as u32 * 2);
        let waker = ui.waker();
        let begins = {
            let p = self.play_of(id, path);
            if p.size != size {
                p.size = size;
                if let Some(q) = &p.player {
                    q.tell(Do::Size(size.0, size.1));
                }
            }
            // Its first picture, and how long it is.
            if !p.asked {
                p.asked = true;
                p.wake(path, &waker);
            }
            let over = ui.pointer().is_some_and(|(x, y)| (p.area.x..p.area.x + p.area.w).contains(&x) && (p.area.y..p.area.bottom()).contains(&y));
            let mut act: Option<Do> = None;
            let (mut wants_full, mut wants_menu) = (false, None);
            let box_ = ui.stack().size(w, h).bg(Color::hex(0)).overflow_hidden();
            let box_ = if full { box_ } else { box_.rounded(14).border(1, Color::hex(0x808080).alpha(0.3)) };
            let (_, area) = box_.children_with_response(|ui| {
                if let Some(b) = &p.picture {
                    ui.image(b).size(w, h);
                }
                let r = ui.canvas(Sizing::FILL, Sizing::FILL).aria_label(tr!("影片")).keys(&[Key::Space, Key::Left, Key::Right]).paint(|_| {});
                if r.clicked() {
                    if r.clicks() == 2 {
                        wants_full = true;
                    }
                    act = Some(Do::Play(!p.playing));
                }
                if ui.key_pressed_on(&r, Key::Space) {
                    act = Some(Do::Play(!p.playing));
                }
                for (key, by) in [(Key::Left, -5.0), (Key::Right, 5.0)] {
                    if ui.key_pressed_on(&r, key) {
                        act = Some(Do::Go((p.at + by).clamp(0.0, p.len)));
                    }
                }
                if !p.playing {
                    ui.column().fill().center().children(|ui| {
                        if button(ui, tr!("播放"), (54.0, 54.0), |p, over| {
                            p.rounded(Rect::new(0.0, 0.0, 54.0, 54.0), 27.0, Color::hex(0x141416).alpha(if over { 0.7 } else { 0.55 }));
                            sign(p, false, 24.0, Color::hex(0xffffff));
                        }).clicked() {
                            act = Some(Do::Play(true));
                        }
                    });
                }
                if !(over || full) {
                    return;
                }
                if more.is_some() {
                    ui.column().fill().items_end().p(8).children(|ui| wants_menu = Some(glass(ui, tr!("更多"), icons::MORE, 30.0, 0.45)));
                }
                ui.column().fill().justify_end().children(|ui| {
                    ui.column().w_fill().px(12).pt(26).pb(8).bg_gradient(Gradient::linear(180.0, Color::hex(0).alpha(0.0), Color::hex(0).alpha(0.62))).children(|ui| {
                        let done = if p.len > 0.0 { (p.at / p.len).clamp(0.0, 1.0) as f32 } else { 0.0 };
                        let line = ui.canvas(Sizing::FILL, 14).aria_label(tr!("播放進度")).track_pointer().paint(|p| {
                            let (w, _) = p.size();
                            p.rounded(Rect::new(0.0, 5.5, w, 3.0), 1.5, Color::hex(0xffffff).alpha(0.28));
                            p.rounded(Rect::new(0.0, 5.5, w * done, 3.0), 1.5, Color::hex(0xffffff));
                            p.rounded(Rect::new((w * done - 5.5).clamp(0.0, (w - 11.0).max(0.0)), 1.5, 11.0, 11.0), 5.5, Color::hex(0xffffff));
                        });
                        if let Some((x, _)) = ui.pointer().filter(|_| line.pressed() && p.len > 0.0) {
                            let to = ((x - line.rect().x) / line.rect().w.max(1.0)).clamp(0.0, 1.0) as f64 * p.len;
                            if (to - p.at).abs() > 0.02 {
                                act = Some(Do::Go(to));
                            }
                        }
                        ui.row().w_fill().h(24).gap(12).items_center().children(|ui| {
                            let playing = p.playing;
                            if button(ui, if playing { tr!("暫停") } else { tr!("繼續播放") }, (24.0, 24.0), |p, _| sign(p, playing, 19.0, Color::hex(0xffffff))).clicked() {
                                act = Some(Do::Play(!playing));
                            }
                            ui.text(format_args!("{} / {}", clock(p.at), clock(p.len))).text_size(12).text_color(Color::hex(0xffffff).alpha(0.9));
                            ui.spacer();
                            let speed = format!("{}×", SPEEDS[p.speed]);
                            if button(ui, tr!("播放速度"), (30.0, 24.0), |p, _| {
                                let f = cpui::Font::new(cpui::FontKind::Ui, 12.0);
                                let w = p.measure(f, &speed);
                                p.text(f, ((30.0 - w) / 2.0, 3.0), &speed, Color::hex(0xffffff));
                            }).clicked() {
                                p.speed = (p.speed + 1) % SPEEDS.len();
                                act = Some(Do::Speed(SPEEDS[p.speed]));
                            }
                            if glass(ui, if p.muted { tr!("取消靜音") } else { tr!("靜音") }, if p.muted { icons::MUTED } else { icons::UNMUTED }, 24.0, 0.0).clicked() {
                                p.muted = !p.muted;
                                act = Some(Do::Mute(p.muted));
                            }
                            wants_full |= glass(ui, if full { tr!("離開全螢幕（Esc）") } else { tr!("全螢幕（雙擊）") }, if full { icons::ZOOM_OUT } else { icons::ZOOM_IN }, 24.0, 0.0).clicked();
                        });
                    });
                });
            });
            p.area = area.rect();
            // The buttons come and go with the pointer.
            if area.hovered() != over {
                ui.request_repaint();
            }
            let begins = matches!(act, Some(Do::Play(true)));
            if let Some(a) = act {
                p.wake(path, &waker);
                p.go(a);
            }
            if let (Some(r), Some((acts, s, panel, root))) = (wants_menu, more) {
                ui.dropdown_menu(&r).children(|ui| self.menu(ui, acts, s, panel, root));
            }
            if wants_full {
                self.full = if full { None } else { Some((id.into(), path.into())) };
                ui.set_fullscreen(!full);
            }
            begins
        };
        if begins {
            self.alone(id);
        }
    }

    /// Its wave is its way along: what was played is lit, and a click goes there.
    fn sound(&mut self, ui: &mut Ui<'_>, acts: &mut Vec<Act>, s: &Share, panel: &str, root: &Path) {
        let l = look(ui);
        let ink = ui.theme().foreground;
        let path = remote::at(root, &s.path);
        let waker = ui.waker();
        if !std::mem::replace(&mut self.play_of(&s.id, &path).asked, true) {
            self.job(waker.clone(), Job::Wave(path.clone()));
        }
        let p = self.play_of(&s.id, &path);
        let mut act = None;
        let w = ui.available_width().min(520.0);
        let (_, r) = ui.row().w(w).h(40).gap(12).items_center().children_with_response(|ui| {
            let (playing, failed) = (p.playing, p.failed);
            let name = if failed.is_some() { tr!("用系統的程式打開") } else if playing { tr!("暫停") } else { tr!("播放") };
            if button(ui, name, (30.0, 30.0), |p, over| {
                p.rounded(Rect::new(0.0, 0.0, 30.0, 30.0), 15.0, ink.alpha(if over { 0.2 } else { 0.12 }));
                sign(p, playing, 14.0, ink);
            }).clicked() {
                match failed {
                    Some(_) => acts.push(Act::File { panel: panel.into(), path: s.path.clone() }),
                    None => act = Some(Do::Play(!playing)),
                }
            }
            ui.column().max_w(w * 0.4).children(|ui| {
                let speed = if p.speed == 0 { String::new() } else { format!(" {}×", SPEEDS[p.speed]) };
                ui.text(format_args!("{}{speed}", s.name())).text_size(13).truncate();
            });
            let done = if p.len > 0.0 { p.at / p.len } else { 0.0 };
            let over = ui.pointer();
            let (wave, was) = (p.wave.as_deref().unwrap_or(&[]), ui.local("line", Rect::default));
            let r = ui.canvas(Sizing::FILL, 26).aria_label(tr!("播放進度")).track_pointer().paint(|p| {
                let (w, h) = p.size();
                let n = ((w + 2.0) / 4.0).floor().max(8.0) as usize;
                let to = over.filter(|&(x, y)| x >= was.x && x < was.x + was.w && y >= was.y && y < was.bottom()).map(|o| (o.0 - was.x) / 4.0);
                for (i, v) in lines(wave, n).into_iter().enumerate() {
                    let tall = (v * 24.0).round().max(2.0);
                    let lit = if (i as f64) < done * n as f64 { 0.85 } else if to.is_some_and(|t| (i as f32) < t) { 0.45 } else { 0.24 };
                    p.rounded(Rect::new(i as f32 * 4.0, (h - tall) / 2.0, 2.0, tall), 1.0, ink.alpha(lit));
                }
            });
            let line = r.rect();
            ui.local_mut("line", Rect::default, |b| *b = line);
            if let Some((x, _)) = ui.pointer().filter(|_| r.pressed() && p.len > 0.0 && failed.is_none()) {
                let to = ((x - line.x) / line.w.max(1.0)).clamp(0.0, 1.0) as f64 * p.len;
                if (to - p.at).abs() > 0.02 {
                    act = Some(Do::Go(to));
                }
            }
            ui.text(format_args!("{} / {}", clock(p.at), clock(p.len))).text_size(12.5).text_color(l.dim);
        });
        let begins = matches!(act, Some(Do::Play(true)));
        if let Some(a) = act {
            p.wake(&path, &waker);
            p.go(a);
        }
        if begins {
            self.alone(&s.id);
        }
        ui.context_menu(&r).children(|ui| {
            let p = self.play_of(&s.id, &path);
            let next = (p.speed + 1) % SPEEDS.len();
            if p.failed.is_none() && ui.menu_item(tr!("播放速度：{}×", SPEEDS[next])).clicked() {
                p.speed = next;
                p.go(Do::Speed(SPEEDS[next]));
            }
            self.menu(ui, acts, s, panel, root);
        });
    }
}

/// The loudness drawn as `n` lines (linesOf in ui/src/AudioCard.tsx): each the loudest of its share,
/// smoothed with those beside it, and lifted so that a quiet stretch still shows.
fn lines(fine: &[f32], n: usize) -> Vec<f32> {
    if fine.is_empty() {
        return vec![0.0; n];
    }
    let raw: Vec<f32> = (0..n).map(|i| {
        let from = i * fine.len() / n;
        let to = ((i + 1) * fine.len() / n).max(from + 1).min(fine.len());
        fine[from.min(to - 1)..to].iter().copied().fold(0.0, f32::max)
    }).collect();
    let smooth: Vec<f32> = (0..n).map(|i| 0.25 * raw[i.saturating_sub(1)] + 0.5 * raw[i] + 0.25 * raw[(i + 1).min(n - 1)]).collect();
    let top = Some(smooth.iter().copied().fold(0.0, f32::max)).filter(|t| *t > 0.0).unwrap_or(1.0);
    smooth.iter().map(|v| (0.08 + 0.92 * (v / top).powf(1.1)).min(1.0)).collect()
}

impl Play {
    /// What its player says.
    fn news(&mut self) {
        let Some(p) = &self.player else { return };
        let mut n = p.now.lock().unwrap();
        if let Some((w, h, px)) = n.picture.take() {
            self.picture = Bitmap::from_rgba(w, h, px);
        }
        if n.len > 0.0 {
            self.len = n.len;
        }
        (self.at, self.playing, self.ended) = (n.at, n.playing, n.ended);
        if n.failed.is_some() {
            self.failed = n.failed;
        }
    }

    /// Something to play it with, where it was.
    fn wake(&mut self, path: &Path, waker: &Waker) {
        self.touched = Instant::now();
        if self.player.is_some() {
            return;
        }
        let from = if self.ended { 0.0 } else { self.at };
        let p = Player::new(path, Some(self.size).filter(|s| s.0 > 0), from, waker.clone());
        if self.muted {
            p.tell(Do::Mute(true));
        }
        if self.speed != 0 {
            p.tell(Do::Speed(SPEEDS[self.speed]));
        }
        self.player = Some(p);
    }

    fn go(&mut self, what: Do) {
        self.touched = Instant::now();
        match &what {
            Do::Play(on) => self.playing = *on,
            Do::Go(to) => self.at = *to,
            _ => {}
        }
        if let Some(p) = &self.player {
            // Until it says otherwise itself.
            let mut n = p.now.lock().unwrap();
            (n.playing, n.at) = (self.playing, self.at);
            drop(n);
            p.tell(what);
        }
    }
}

impl Window {
    /// What is over all else: a picture looked at whole, a video in all of the window.
    pub fn media_over(&mut self, ui: &mut Ui<'_>) {
        #[cfg(target_arch = "wasm32")]
        self.page_news(ui);
        if let Some(to) = ui.file_dialog_result("media-save").and_then(|p| p.first().cloned()) {
            if let Some(from) = self.media.saving.take().filter(|f| *f != to) {
                let far = self.far.is_some();
                self.soon(ui.waker(), far, move || {
                    let done = remote::ready(&from).and_then(|_| crate::sys::fs::copy(&from, &to).map_err(|e| e.to_string()));
                    Some(Act::Say(match done {
                        Ok(_) => tr!("已存到 {}", to.display()),
                        Err(e) => tr!("存不了：{e}"),
                    }))
                });
            }
        }
        let size = ui.window_size();
        if let Some((id, path)) = self.media.full.clone() {
            // Its place in the chat may be scrolled away, or closed.
            ui.overlay(Place::Fill).bg(Color::hex(0)).children(|ui| self.media.stage(ui, None, &id, &path, size, true));
        }
        self.viewer(ui);
        self.media.rest(ui);
    }

    fn viewer(&mut self, ui: &mut Ui<'_>) {
        let Some(mut o) = self.media.open.take() else { return };
        let k = ui.scale_factor();
        let s = o.all[o.at].clone();
        let path = remote::at(&o.root, &s.path);
        let got = self.media.picture(ui, &path, WHOLE);
        let (many, mut shut, mut zoom, mut about) = (o.all.len() > 1, false, o.zoom, (0.0, 0.0));
        // Its name begins after the window's own buttons.
        let left = self.lights_width(ui).max(12.0);
        let white = Color::hex(0xf2f2f2);
        ui.overlay(Place::Fill).bg(Color::hex(0).alpha(0.9)).children(|ui| {
            ui.row().w_fill().h(46).pl(left).pr(12).gap(2).items_center().children(|ui| {
                ui.text(s.name()).text_size(13).text_color(white).truncate();
                if many {
                    ui.text(tr!("　{} / {}", o.at + 1, o.all.len())).text_size(13).text_color(white.alpha(0.6));
                }
                ui.spacer();
                if glass(ui, tr!("複製圖片"), icons::COPY, 30.0, 0.0).clicked() {
                    if let Some(i) = got.as_ref().and_then(|g| g.as_ref()).and_then(|g| ClipboardImage::from_bitmap(&g.0)) {
                        #[cfg(target_arch = "wasm32")]
                        crate::page::copy_image(&i, ui.waker());
                        #[cfg(not(target_arch = "wasm32"))]
                        {
                            ui.copy_image(i);
                            self.acts.push(Act::Say(tr!("已複製圖片").into()));
                        }
                    }
                }
                if glass(ui, tr!("另存新檔"), icons::DOWNLOAD, 30.0, 0.0).clicked() {
                    self.media.save(ui, path.clone());
                }
                if glass(ui, tr!("用系統的程式打開"), icons::OPEN, 30.0, 0.0).clicked() {
                    self.acts.push(Act::File { panel: o.panel.clone(), path: s.path.clone() });
                }
                shut |= glass(ui, tr!("關閉（Esc）"), icons::CLOSE, 30.0, 0.0).clicked();
            });
            let mut stage = None;
            ui.stack().fill().overflow_hidden().children(|ui| {
                let area = o.area;
                let mut shown = None;
                match &got {
                    Some(Some((b, _))) => {
                        let (bw, bh) = (b.size().0 as f32 / k, b.size().1 as f32 / k);
                        // All of it, and no larger than a point for each of its own.
                        let fit = ((area.w - 96.0) / bw).min(area.h / bh).min(k).max(0.01) * o.zoom;
                        let size = (bw * fit, bh * fit);
                        let at = ((area.w - size.0) / 2.0 + o.pan.0, (area.h - size.1) / 2.0 + o.pan.1);
                        shown = Some((at, size));
                        if area.w > 0.0 {
                            ui.column().absolute().left(at.0).top(at.1).children(|ui| drop(ui.image(b).alt(s.name()).size(size.0, size.1)));
                        }
                    }
                    Some(None) => ui.column().fill().center().children(|ui| drop(ui.text(tr!("無法顯示這張圖片")).text_size(13).text_color(white.alpha(0.75)))),
                    None => ui.column().fill().center().children(|ui| drop(ui.spinner())),
                }
                // Over the picture, which would take the wheel and the hand.
                let r = ui.canvas(Sizing::FILL, Sizing::FILL).aria_label(tr!("圖片")).keys(&[Key::Escape, Key::Left, Key::Right]).track_pointer().paint(|_| {});
                if r.rect() != area {
                    o.area = r.rect();
                    ui.request_repaint();
                }
                // A click beside it closes it.
                shut |= r.clicked() && o.zoom <= 1.0 && shown.zip(ui.pointer()).is_some_and(|((at, size), (x, y))| {
                    let (x, y) = (x - area.x - at.0, y - area.y - at.1);
                    x < 0.0 || y < 0.0 || x > size.0 || y > size.1
                });
                if many {
                    for (name, icon, by, right) in [(tr!("上一張（←）"), icons::PREV, o.all.len() - 1, false), (tr!("下一張（→）"), icons::NEXT, 1, true)] {
                        let side = ui.column().fill().justify_center().px(12);
                        let side = if right { side.items_end() } else { side };
                        side.children(|ui| {
                            if glass(ui, name, icon, 38.0, 0.4).clicked() {
                                (o.at, zoom, o.pan) = ((o.at + by) % o.all.len(), 1.0, (0.0, 0.0));
                            }
                        });
                    }
                }
                ui.column().fill().justify_end().items_center().pb(14).children(|ui| ui.row().p(3).gap(2).items_center().rounded(11).bg(Color::hex(0x141416).alpha(0.72)).border(1, white.alpha(0.14)).children(|ui| {
                    if glass(ui, tr!("縮小（−）"), icons::MINUS, 30.0, 0.0).clicked() {
                        zoom /= 1.25;
                    }
                    let now = format!("{:.0}%", o.zoom * 100.0);
                    if button(ui, tr!("符合視窗（0）"), (48.0, 30.0), |p, _| {
                        let f = cpui::Font::new(cpui::FontKind::Ui, 12.0);
                        let w = p.measure(f, &now);
                        p.text(f, ((48.0 - w) / 2.0, 6.0), &now, white);
                    }).clicked() {
                        zoom = 1.0;
                    }
                    if glass(ui, tr!("放大（+）"), icons::ADD, 30.0, 0.0).clicked() {
                        zoom *= 1.25;
                    }
                }));
                stage = Some(r);
            });
            if !s.prompt.is_empty() {
                ui.column().w_fill().px(16).pt(8).pb(14).items_center().children(|ui| drop(ui.text(&s.prompt).text_size(12.5).text_color(white.alpha(0.7)).line_clamp(3)));
            }
            let Some(r) = stage else { return };
            // The keys are its own, not the box to write in's.
            if !r.focused() {
                ui.focus(&r);
            }
            let i = ui.input();
            let middle = |(x, y): (f32, f32)| (x - o.area.x - o.area.w / 2.0, y - o.area.y - o.area.h / 2.0);
            // By how far, as a trackpad tells it in many small steps.
            if i.scroll != 0.0 && r.hovered() {
                zoom *= (-i.scroll * 0.002).exp();
                about = ui.pointer().map_or(about, middle);
            }
            if let Some(p) = ui.pinch_on(&r) {
                zoom *= p.factor;
                about = (p.center.0 - o.area.w / 2.0, p.center.1 - o.area.h / 2.0);
            }
            let i = ui.input();
            // Held, it is moved about.
            let (pointer, down) = (ui.pointer(), i.down);
            match (pointer, o.from) {
                (Some(p), Some((at, pan))) if down => o.pan = (pan.0 + p.0 - at.0, pan.1 + p.1 - at.1),
                (Some(p), None) if r.pressed() && o.zoom > 1.0 => o.from = Some((p, o.pan)),
                (_, Some(_)) => o.from = None,
                _ => {}
            }
            if o.zoom > 1.0 && r.hovered() {
                ui.set_cursor(if o.from.is_some() { CursorIcon::Grabbing } else { CursorIcon::Grab });
            }
        });
        if zoom != o.zoom {
            o.closer(zoom, about);
            ui.request_repaint();
        }
        if !shut {
            self.media.open = Some(o);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cpui_test::{Harness, Role, Setup};
    use serde_json::{json, Value};

    fn call(id: &str, seq: u64, path: &str, title: &str) -> Value {
        json!({ "id": id, "seq": seq, "from": "a", "turn": false, "kind": "tool", "name": "mcp__recursion__file_share", "summary": path, "detail": json!({ "path": path, "title": title }).to_string(), "result": "Shared", "ended": 1 })
    }

    fn window(cwd: &str, messages: Vec<Value>) -> Harness<Window> {
        let mut w = Window::new(PathBuf::new(), true);
        w.model.apply(json!({ "t": "state", "state": { "panels": { "p": { "kind": "workspace", "title": "dev" } }, "sessions": [{ "id": "s", "name": "Recursion", "cwd": cwd, "windows": [{ "id": "w", "root": { "panel": "p" } }] }] } }));
        w.model.apply(json!({ "t": "ws_state", "panel": "p", "ws": { "members": [{ "id": "a", "alias": "claude", "kind": "claude", "status": "idle" }], "messages": messages } }));
        (w.away, w.open, w.tabs) = (None, Some("p".into()), vec!["p".into()]);
        let mut fonts = cpui_test::fonts();
        fonts.ui.insert(0, cpui::FontSpec::Name("PingFang TC".into()));
        crate::look::LOW.store(true, std::sync::atomic::Ordering::Relaxed);
        Harness::with(Setup::new().size(1100, 1000).scale(2.0).fonts(fonts).theme(crate::look::theme(crate::look::palette("default-dark").unwrap())), w)
    }

    fn until(h: &mut Harness<Window>, what: &str, is: impl Fn(&mut Media) -> bool) {
        let since = Instant::now();
        loop {
            h.frame();
            if is(&mut h.app.media) {
                return;
            }
            assert!(since.elapsed() < Duration::from_secs(8), "never: {what}");
            crate::sys::thread::sleep(Duration::from_millis(8));
        }
    }

    fn look_at(h: &Harness<Window>, name: &str) {
        if std::env::var_os("CPUI_UPDATE_SNAPSHOTS").is_some() {
            h.assert_snapshot(name);
        }
    }

    #[test]
    fn what_a_turn_shared_is_known_by_its_calls() {
        let read = |v: Vec<Value>| v.into_iter().map(|m| serde_json::from_value::<Msg>(m).unwrap()).collect::<Vec<_>>();
        let mut failed = call("4", 4, "no.png", "");
        failed["is_error"] = true.into();
        let mut under_way = call("5", 5, "later.png", "");
        under_way["result"] = Value::Null;
        let made = json!({ "id": "6", "kind": "tool", "name": "ImageGeneration", "detail": "/x/fox.PNG", "summary": "a fox", "result": "" });
        let of = read(vec![call("1", 1, "a/b.png", "B"), call("2", 2, "c.mp4", ""), call("3", 3, "a/b.png", "again"), failed, under_way, made, call("7", 7, "notes.md", ""), call("8", 8, "s.mp3", "")]);
        let all = shared(of.iter());
        assert_eq!(all.iter().map(|s| (s.name(), s.kind)).collect::<Vec<_>>(), [("B", Kind::Picture), ("c.mp4", Kind::Video), ("fox.PNG", Kind::Picture), ("s.mp3", Kind::Sound)]);
        assert_eq!(all[2].prompt, "a fox");
    }

    #[test]
    fn a_sounds_lines_are_as_many_as_fit() {
        assert_eq!(lines(&[], 3), [0.0; 3]);
        let l = lines(&[0.1, 0.9, 0.2, 0.0], 10);
        assert!(l.len() == 10 && l.iter().all(|v| (0.08..=1.0).contains(v)) && l[3] > l[9]);
    }

    #[test]
    fn only_a_copy_is_there_once() {
        let dir = crate::sys::temp_dir().join(format!("cpui-media-{}", crate::sys::id()));
        crate::sys::fs::create_dir_all(&dir).unwrap();
        // Alike in their middle, but not at one end; and a copy of the first.
        for (name, end) in [("a.png", 0u8), ("b.png", 255), ("copy.png", 0)] {
            image::RgbImage::from_fn(600, 256, |x, _| image::Rgb([if x < 60 { end } else { 128 }; 3])).save(dir.join(name)).unwrap();
        }
        let said = json!({ "id": "t", "seq": 1, "from": "a", "turn": true, "kind": "text", "text": "三張" });
        let mut h = window(dir.to_str().unwrap(), vec![said, call("1", 2, "a.png", ""), call("2", 3, "b.png", ""), call("3", 4, "copy.png", "")]);
        until(&mut h, "all read", |m| m.pics.len() == 3 && m.pics.values().all(|p| p.got.is_some()));
        h.frame();
        let there = |h: &Harness<Window>, name: &str| h.all(Role::Image).iter().any(|i| i.name() == Some(name));
        assert!(there(&h, "a.png") && there(&h, "b.png") && !there(&h, "copy.png"));
        crate::sys::fs::remove_dir_all(dir).unwrap();
    }

    /// A chat left at once, before its video has a picture: nothing goes on for it; back, it is there.
    #[test]
    #[ignore = "needs GStreamer and files"]
    fn left_at_once_for_real() {
        let said = json!({ "id": "t", "seq": 2, "from": "a", "turn": true, "kind": "text", "text": "影片" });
        let mut h = window(&std::env::var("MEDIA").unwrap(), vec![said, call("1", 3, "lighthouse-22619.mp4", "")]);
        h.frame();
        assert!(h.app.media.plays.values().all(|p| p.player.is_some() && p.picture.is_none()));
        h.app.open = None;
        h.frame();
        h.frame();
        assert!(h.app.media.plays.values().all(|p| p.player.is_none()));
        // Its thread ends as well.
        let players = || crate::sys::fs::read_dir("/proc/self/task").unwrap().flatten().filter(|t| crate::sys::fs::read_to_string(t.path().join("comm")).is_ok_and(|c| c.trim() == "player")).count();
        let since = Instant::now();
        while players() > 0 {
            assert!(since.elapsed() < Duration::from_secs(8), "still {}", players());
            crate::sys::thread::sleep(Duration::from_millis(20));
        }
        h.app.open = Some("p".into());
        until(&mut h, "its first picture", |m| m.plays.values().any(|p| p.picture.is_some()));
    }

    #[test]
    fn a_picture_looked_at_whole_is_made_larger_and_smaller_where_the_pointer_is() {
        let dir = crate::sys::temp_dir().join(format!("rq-look-{}", crate::sys::id()));
        crate::sys::fs::create_dir_all(&dir).unwrap();
        image::RgbImage::from_fn(600, 400, |x, y| image::Rgb([x as u8, y as u8, 120])).save(dir.join("a.png")).unwrap();
        let mut h = window(&dir.to_string_lossy(), vec![call("1", 1, "a.png", "一張圖")]);
        let s = Share::of("1", "a.png").unwrap();
        h.app.media.look_at(vec![s], 0, "p", &dir);
        until(&mut h, "it whole", |m| m.pics.iter().any(|(k, p)| k.1 == WHOLE && p.got.is_some()));
        h.advance(Duration::from_millis(300));
        let zoom = |h: &Harness<Window>| h.app.media.open.as_ref().map(|o| o.zoom).unwrap();
        // In the middle of it, not beside it.
        h.scroll_at((550.0, 520.0), 0.0, -120.0);
        h.advance(Duration::from_millis(100));
        assert!(zoom(&h) > 1.1, "{}", zoom(&h));
        let rect = |h: &Harness<Window>| h.get(Role::Image, "a.png").rect();
        // What is under the pointer stays there.
        let (was, at) = (rect(&h), (650.0, 600.0));
        h.scroll_at(at, 0.0, -300.0);
        h.advance(Duration::from_millis(100));
        let now = rect(&h);
        assert!(now.w > was.w * 1.7);
        for (a, b) in [((at.0 - was.x) / was.w, (at.0 - now.x) / now.w), ((at.1 - was.y) / was.h, (at.1 - now.y) / now.h)] {
            assert!((a - b).abs() < 0.01, "{a} {b}");
        }
        // Held, it is moved about.
        h.drag_at((550.0, 500.0), (600.0, 530.0));
        h.advance(Duration::from_millis(100));
        let then = rect(&h);
        assert!((then.x - now.x - 50.0).abs() < 1.5 && (then.y - now.y - 30.0).abs() < 1.5, "{now:?} {then:?}");
        if std::env::var_os("CPUI_UPDATE_SNAPSHOTS").is_some() {
            h.assert_snapshot("look-closer");
        }
        h.click(Role::Button, "符合視窗（0）");
        h.click(Role::Button, "縮小（−）");
        assert!((zoom(&h) - 0.8).abs() < 0.01);
        h.click(Role::Button, "放大（+）");
        h.type_text("0");
        assert_eq!(zoom(&h), 1.0);
        // On it nothing closes; beside it, all does.
        h.click_at((550.0, 520.0));
        assert!(h.app.media.open.is_some());
        if std::env::var_os("CPUI_UPDATE_SNAPSHOTS").is_some() {
            h.assert_snapshot("look-whole");
        }
        h.click_at((60.0, 200.0));
        assert!(h.app.media.open.is_none());
        crate::sys::fs::remove_dir_all(&dir).ok();
    }

    /// Pictures, a sound and a video in a chat, looked at and played, with files of `MEDIA`.
    #[test]
    #[ignore = "needs GStreamer and files"]
    fn media_for_real() {
        std::env::set_var("G_DEBUG", "fatal-criticals");
        let cwd = std::env::var("MEDIA").unwrap();
        let first = json!({ "id": "q", "seq": 1, "from": "you", "kind": "text", "text": "@claude 給我圖片預覽", "spells": [{ "name": "Image", "prompt": "Make me a picture" }], "asks": ["show"], "skill": "dataviz", "files": ["chart.svg", "notes.md"] });
        let words = |id: &str, seq: u64, turn: bool, text: &str| json!({ "id": id, "seq": seq, "from": "a", "turn": turn, "kind": "text", "text": text });
        let pics = vec![first.clone(), words("t", 2, true, "這是三張預覽圖。"), call("1", 3, "lighthouse-preview-1.png", "燈塔夜航 預覽 1"), call("2", 4, "lighthouse-preview-2.png", ""), call("3", 5, "chart.svg", "圖"), call("4", 6, "gone.png", "不在的")];
        let mut h = window(&cwd, pics);
        until(&mut h, "pictures", |m| m.pics.len() == 5 && m.pics.values().all(|p| p.got.is_some()));
        assert_eq!(h.app.media.pics.values().filter(|p| p.got == Some(None)).count(), 1);
        h.frame();
        look_at(&h, "media-pictures");
        // One looked at whole; on to the next, closer, and away.
        let at = h.get(Role::Image, "燈塔夜航 預覽 1").rect();
        h.click_at((at.x + 60.0, at.y + 60.0));
        until(&mut h, "it whole", |m| m.pics.iter().any(|(k, p)| k.1 == WHOLE && p.got.is_some()));
        h.frame();
        h.advance(Duration::from_millis(300));
        look_at(&h, "media-viewer");
        h.key(Key::Right);
        assert_eq!(h.app.media.open.as_ref().unwrap().at, 1);
        h.click(Role::Button, "放大（+）");
        h.type_text("+");
        let zoom = h.app.media.open.as_ref().unwrap().zoom;
        assert!((zoom - 1.5625).abs() < 0.01, "{zoom}");
        h.key(Key::Escape);
        h.frame();
        h.frame();
        assert!(h.app.media.open.is_none() && h.app.media.pics.keys().all(|k| k.1 != WHOLE));

        let played = vec![first, words("t", 2, true, "影片和聲音。"), call("1", 3, "lighthouse-22619.mp4", "燈塔夜航"), call("2", 4, "tone.mp3", "一個音")];
        let mut h = window(&cwd, played);
        until(&mut h, "its first picture, and the wave", |m| m.plays.len() == 2 && m.plays.values().all(|p| p.picture.is_some() || p.wave.is_some()));
        h.frame();
        look_at(&h, "media-video");
        let area = h.app.media.plays.iter().find(|p| p.0.contains("mp4")).unwrap().1.area;
        let middle = (area.x + area.w / 2.0, area.y + 60.0);
        h.move_to(middle);
        h.frame();
        h.click(Role::Button, "靜音");
        h.click_at(middle);
        let video = |m: &Media| m.plays.iter().find(|p| p.0.contains("mp4")).map(|p| (p.1.playing, p.1.at)).unwrap();
        until(&mut h, "playing", |m| video(m).0 && video(m).1 > 1.0);
        look_at(&h, "media-playing");
        // Not a double click.
        h.advance(Duration::from_secs(1));
        h.click_at(middle);
        until(&mut h, "still", |m| !video(m).0);
        h.click(Role::Button, "全螢幕（雙擊）");
        until(&mut h, "all of the window", |m| m.plays.values().any(|p| p.picture.as_ref().is_some_and(|b| b.size() == (2200, 2000))));
        look_at(&h, "media-full");
        h.key(Key::Escape);
        assert!(h.app.media.full.is_none());
        h.advance(Duration::from_secs(1));
        // Away from the chat nothing goes on, and nothing is held to play it with.
        h.click_at(middle);
        h.frame();
        h.app.open = None;
        h.frame();
        h.frame();
        assert!(h.app.media.plays.values().all(|p| !p.playing && p.player.is_none()));
    }

    /// Prints what playing one costs.
    #[test]
    #[ignore = "measures"]
    fn what_a_video_costs() {
        let used = || { let mut u: libc::rusage = unsafe { std::mem::zeroed() }; unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut u) }; (u.ru_utime.tv_sec + u.ru_stime.tv_sec) as f64 + (u.ru_utime.tv_usec + u.ru_stime.tv_usec) as f64 / 1e6 };
        let held = || crate::sys::fs::read_to_string("/proc/self/smaps_rollup").unwrap().lines().find(|l| l.starts_with("Pss:")).unwrap().split_whitespace().nth(1).unwrap().parse::<u64>().unwrap() / 1024;
        let said = json!({ "id": "t", "seq": 2, "from": "a", "turn": true, "kind": "text", "text": "影片" });
        let mut h = window(&std::env::var("MEDIA").unwrap(), vec![said.clone()]);
        h.frame();
        let before = held();
        h.app.model.apply(json!({ "t": "ws_state", "panel": "p", "ws": { "members": [{ "id": "a", "alias": "claude", "kind": "claude", "status": "idle" }], "messages": [said, call("1", 3, "lighthouse-22619.mp4", "")] } }));
        until(&mut h, "its first picture", |m| m.plays.values().any(|p| p.picture.is_some()));
        println!("COST before {before} MB, its first picture {} MB", held());
        h.click(Role::Button, "播放");
        let (t, c, mut n) = (Instant::now(), used(), 0);
        while t.elapsed() < Duration::from_secs(4) {
            let new = h.app.media.plays.values().any(|p| p.player.as_ref().is_some_and(|p| p.now.lock().unwrap().picture.is_some()));
            if new { h.frame(); n += 1; } else { crate::sys::thread::sleep(Duration::from_millis(2)); }
        }
        let s = t.elapsed().as_secs_f64();
        println!("COST playing: {:.0} frames/s, {:.0} % of a core, {} MB", n as f64 / s, (used() - c) / s * 100.0, held());
        h.app.open = None;
        h.frame();
        h.frame();
        crate::sys::thread::sleep(Duration::from_millis(500));
        println!("COST after {} MB", held());
    }
}
