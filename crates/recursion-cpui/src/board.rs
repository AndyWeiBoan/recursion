//! A chat's whiteboard, drawn on with the hand or by an agent: the app's (ui/src/ChatCanvas.tsx and
//! ui/src/canvasEditor.html) made with CPUI, on a card over the chat that is dragged by its handle
//! and resized from its corner. The daemon keeps it (crates/recursiond/src/canvas.rs).

use crate::icons;
use crate::look::{look, tool, Icon};
use crate::scene::{self, At, Bounds, Item, Items, Kind, Marks, View};
use crate::view::{Act, Window};
use base64::Engine;
use cpui::{Align, App, Color, CursorIcon, Key, Place, Rect, Response, Shortcut, Side, Sizing, Ui, Waker};
use serde_json::{json, Value};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use crate::sys::time::{Duration, Instant};

const HANDLE: f32 = 16.0;
const LEAST: (f32, f32) = (360.0, 240.0);
/// Kept once the hand rests this long.
const REST: Duration = Duration::from_millis(250);
/// The daemon is given up on after this.
const LATE: Duration = Duration::from_secs(12);
const HINT: Duration = Duration::from_millis(3200);

fn modes() -> [(&'static str, Icon, &'static str); 6] {
    [
    (tr!("選取"), icons::BOARD_MOUSE_POINTER2, ""),
    (tr!("矩形"), icons::BOARD_SQUARE, tr!("拖出矩形，或點一下建立。雙擊輸入文字。")),
    (tr!("連線"), icons::BOARD_MOVE_UP_RIGHT, tr!("拖藍點到另一個藍點。點圖塊內部起拉則自動選邊。")),
    (tr!("直線"), icons::MINUS, tr!("拖動畫直線，按住 Shift 可固定角度。")),
    (tr!("畫筆"), icons::BOARD_PENCIL, tr!("按住拖動畫筆，可連續畫。按 Esc 回到選取。")),
    (tr!("平移"), icons::BOARD_HAND, tr!("拖曳平移，滾輪縮放。點下方百分比顯示全部。")),
]
}
const SELECT: usize = 0;
const BOX: usize = 1;
const LINK: usize = 2;
const LINE: usize = 3;
const PEN: usize = 4;
const PAN: usize = 5;

/// Fonts to draw pictures of boards with: the window's.
pub static FONTS: std::sync::LazyLock<std::sync::Mutex<cpui::FontSet>> = std::sync::LazyLock::new(Default::default);

/// The board's own colours, as the editor has them.
struct Ink {
    paper: Color,
    surface: Color,
    line: Color,
    text: Color,
    dim: Color,
    hi: Color,
    tint: Color,
    shadow: Color,
}

fn ink(light: bool) -> Ink {
    let h = Color::hex;
    let paper = scene::paper(light);
    if light {
        Ink { paper, surface: h(0xffffff), line: h(0xdedee5), text: h(0x22232a), dim: h(0x696b75), hi: h(0x5b46c8), tint: h(0xeeeaff), shadow: h(0x252646).alpha(0.08) }
    } else {
        Ink { paper, surface: h(0x303134), line: h(0x3d3e41), text: h(0xf0efed), dim: h(0xa5a4a3), hi: h(0xc1b7ff), tint: h(0x433e5c), shadow: h(0).alpha(0.27) }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Pull {
    Pan,
    Link(Option<u8>),
    Label,
    Size,
    Move,
    Select,
    Box,
    Line,
    Pen,
}

/// What the hand holds, from its press on.
struct Drag {
    pull: Pull,
    /// The thing pressed on, or begun.
    id: String,
    before: Items,
    chosen: Vec<String>,
    view: View,
    /// Where it was pressed, on the board and on the screen; where it is now.
    from: At,
    at: (f32, f32),
    now: At,
    to: Option<(String, Option<u8>)>,
    middle: bool,
}

/// What was asked of the daemon.
enum Ask {
    Load,
    /// A save, of the edition then.
    Save(u64, Items),
    /// What it is now: it was changed elsewhere.
    Again,
    Draw(Items),
}

enum Want {
    Save(u64),
    Draw { ticket: String, items: Items },
    Box,
}

struct Editing {
    /// The thing whose words they are; none: the whole board as JSON.
    id: Option<String>,
    text: String,
    warn: &'static str,
}

/// A chat's board while it is open, or being kept.
pub struct Sheet {
    items: Items,
    loaded: bool,
    fitted: bool,
    size: (f32, f32),
    /// Where its paper is in the window, as last drawn.
    origin: (f32, f32),
    view: View,
    chosen: Vec<String>,
    mode: usize,
    color: usize,
    curve: bool,
    drag: Option<Drag>,
    space: bool,
    /// Pressed over the paper, its bars too: they leave the keys to it.
    held: bool,
    tap: Option<(String, Instant, (f32, f32))>,
    undo: Vec<Items>,
    redo: Vec<Items>,
    folded: bool,
    hint: Option<(String, Instant)>,
    editing: Option<Editing>,
    target: String,
    sent: Option<Instant>,
    /// The daemon's edition, this one's, and the last of this one's that is kept.
    rev: u64,
    now: u64,
    kept: u64,
    changed: Instant,
    ask: Option<(String, Ask, Instant)>,
    /// A picture is being made, for what.
    making: bool,
    drawing: bool,
    /// How often in a row it was changed elsewhere just as it was to be kept.
    again: u8,
    error: bool,
    /// As last had from the daemon or kept with it: what was changed here, and there, is seen by it.
    base: Items,
    /// Another's edition, to be put together with this one's once the hand is off it.
    theirs: Option<(u64, Items)>,
    /// There is a file of what couldn't be kept as a window closed (`unkept`).
    pub draft: bool,
    /// In a browser: the last of this one's whose draft was written, or tried.
    written: u64,
    pictures: (Sender<(Want, Option<Vec<u8>>)>, Receiver<(Want, Option<Vec<u8>>)>),
}

impl Default for Sheet {
    fn default() -> Sheet {
        Sheet {
            items: vec![],
            loaded: false,
            fitted: false,
            size: (0.0, 0.0),
            origin: (0.0, 0.0),
            view: View { k: 1.0, x: 0.0, y: 0.0 },
            chosen: vec![],
            mode: SELECT,
            color: 0,
            curve: false,
            drag: None,
            held: false,
            space: false,
            tap: None,
            undo: vec![],
            redo: vec![],
            folded: false,
            hint: None,
            editing: None,
            target: String::new(),
            sent: None,
            rev: 0,
            now: 0,
            kept: 0,
            changed: Instant::now(),
            ask: None,
            making: false,
            drawing: false,
            again: 0,
            error: false,
            base: vec![],
            theirs: None,
            draft: false,
            written: 0,
            pictures: channel(),
        }
    }
}

/// What a board can begin with, by name.
fn templates() -> [(&'static str, fn() -> Vec<Item>); 6] {
    [(tr!("看板"), kanban), (tr!("流程圖"), flow), (tr!("系統架構"), system), (tr!("心智圖"), mind), (tr!("時程"), plan), (tr!("四象限"), quarters)]
}

/// The inks by name.
const VIOLET: usize = 0;
const GRAY: usize = 1;
const GREEN: usize = 2;
const ORANGE: usize = 3;
const BLUE: usize = 4;

fn block((x, y, w, h): (f64, f64, f64, f64), text: &str, color: usize) -> Item {
    Item { x, y, w, h, text: Some(text.into()), ..Item::new(new_id(), Kind::Box, scene::INKS[color].into()) }
}

/// An arrow from a side of one to a side of the other.
fn join((a, start): (&Item, u8), (b, end): (&Item, u8), text: &str, curve: bool) -> Item {
    Item { from: a.id.clone(), to: b.id.clone(), start: Some(start), end: Some(end), curve, text: Some(text.into()), color: a.color.clone(), ..Item::new(new_id(), Kind::Link, a.color.clone()) }
}

/// A named field, moved as one; what stands on it is moved by itself.
fn field(all: &mut Vec<Item>, (x, y, w, h): (f64, f64, f64, f64), name: &str, color: usize) {
    let group = Some(new_id());
    all.push(Item { group: group.clone(), ..block((x, y, w, h), "", color) });
    all.push(Item { group, ..block((x + 12.0, y + 12.0, w - 24.0, 40.0), name, color) });
}

fn kanban() -> Vec<Item> {
    let mut all = vec![];
    let cards: [(&str, usize, &[&str]); 4] = [
        (tr!("待辦"), GRAY, &[tr!("整理需求"), tr!("畫草稿"), tr!("找測試的人")]),
        (tr!("處理中"), BLUE, &[tr!("登入頁"), tr!("通知")]),
        (tr!("等確認"), ORANGE, &[tr!("新首頁")]),
        (tr!("完成"), GREEN, &[tr!("專案設定"), tr!("資料表")]),
    ];
    for (i, (name, color, _)) in cards.iter().enumerate() {
        field(&mut all, (i as f64 * 224.0, 0.0, 204.0, 332.0), name, *color);
    }
    for (i, (_, color, of)) in cards.iter().enumerate() {
        all.extend(of.iter().enumerate().map(|(j, t)| block((i as f64 * 224.0 + 12.0, 68.0 + j as f64 * 76.0, 180.0, 62.0), t, *color)));
    }
    all
}

fn flow() -> Vec<Item> {
    let start = block((0.0, 60.0, 120.0, 60.0), tr!("開始"), GREEN);
    let form = block((190.0, 50.0, 160.0, 80.0), tr!("填資料"), BLUE);
    let check = block((430.0, 50.0, 160.0, 80.0), tr!("資料對嗎？"), VIOLET);
    let save = block((680.0, 50.0, 150.0, 80.0), tr!("存檔"), BLUE);
    let end = block((900.0, 60.0, 120.0, 60.0), tr!("結束"), GREEN);
    let fix = block((430.0, 220.0, 160.0, 70.0), tr!("提示哪裡錯"), ORANGE);
    let links = [join((&start, 1), (&form, 3), "", false), join((&form, 1), (&check, 3), "", false), join((&check, 1), (&save, 3), tr!("對"), false), join((&save, 1), (&end, 3), "", false), join((&check, 2), (&fix, 0), tr!("不對"), false), join((&fix, 3), (&form, 2), tr!("再填一次"), true)];
    [start, form, check, save, end, fix].into_iter().chain(links).collect()
}

fn system() -> Vec<Item> {
    let user = block((0.0, 110.0, 140.0, 76.0), tr!("使用者"), VIOLET);
    let web = block((230.0, 110.0, 140.0, 76.0), tr!("網頁前端"), BLUE);
    let api = block((460.0, 110.0, 140.0, 76.0), "API", BLUE);
    let data = block((710.0, 0.0, 150.0, 76.0), tr!("資料庫"), GREEN);
    let cache = block((710.0, 110.0, 150.0, 76.0), tr!("快取"), ORANGE);
    let work = block((710.0, 220.0, 150.0, 76.0), tr!("背景工作"), GRAY);
    let links = [join((&user, 1), (&web, 3), "", false), join((&web, 1), (&api, 3), "", false), join((&api, 1), (&data, 3), "", true), join((&api, 1), (&cache, 3), "", false), join((&api, 1), (&work, 3), "", true)];
    [user, web, api, data, cache, work].into_iter().chain(links).collect()
}

fn mind() -> Vec<Item> {
    let middle = block((330.0, 130.0, 180.0, 90.0), tr!("主題"), GRAY);
    let mut all = vec![];
    for (i, (name, color)) in [(tr!("目標"), BLUE), (tr!("對象"), GREEN), (tr!("期限"), VIOLET), (tr!("預算"), GRAY), (tr!("風險"), ORANGE), (tr!("下一步"), BLUE)].into_iter().enumerate() {
        let right = i % 2 == 0;
        let to = block((if right { 640.0 } else { 40.0 }, (i / 2) as f64 * 140.0, 160.0, 70.0), name, color);
        let mut line = join((&middle, if right { 1 } else { 3 }), (&to, if right { 3 } else { 1 }), "", i / 2 != 1);
        line.color.clone_from(&to.color);
        all.extend([to, line]);
    }
    all.push(middle);
    all
}

fn plan() -> Vec<Item> {
    let mut all: Vec<Item> = (0..4).map(|i| block((150.0 + i as f64 * 180.0, 0.0, 170.0, 44.0), &tr!("第 {} 週", i + 1), GRAY)).collect();
    for (i, (name, color, from, long)) in [(tr!("設計"), VIOLET, 0.0, 1.5), (tr!("開發"), BLUE, 1.0, 2.0), (tr!("測試"), ORANGE, 2.0, 1.5), (tr!("上線"), GREEN, 3.5, 0.5)].into_iter().enumerate() {
        let y = 64.0 + i as f64 * 66.0;
        all.push(block((0.0, y, 130.0, 50.0), name, color));
        all.push(block((150.0 + from * 180.0, y, long * 180.0 - 10.0, 50.0), "", color));
    }
    all
}

fn quarters() -> Vec<Item> {
    let mut all = vec![];
    let of = [(tr!("重要又急：馬上做"), ORANGE, tr!("修好登入")), (tr!("重要不急：排時間"), BLUE, tr!("補測試")), (tr!("急但不重要：交給別人"), GREEN, tr!("回覆詢問")), (tr!("不重要也不急：先不做"), GRAY, tr!("換圖示"))];
    let at = |i: usize| ((i % 2) as f64 * 340.0, (i / 2) as f64 * 220.0);
    for (i, (name, color, _)) in of.iter().enumerate() {
        field(&mut all, (at(i).0, at(i).1, 324.0, 204.0), name, *color);
    }
    all.extend(of.iter().enumerate().map(|(i, (_, color, card))| block((at(i).0 + 12.0, at(i).1 + 68.0, 144.0, 56.0), card, *color)));
    all
}

/// A name for a new thing.
fn new_id() -> String {
    use std::hash::{BuildHasher, Hasher};
    let some = || std::collections::hash_map::RandomState::new().build_hasher().finish();
    format!("n{}{}", some() >> 32, some() >> 32)
}

/// A board as a picture, up to 2000 dots a side (`scene` in the editor).
struct Picture {
    items: Items,
    view: View,
    size: (f32, f32),
    light: bool,
}

impl App for Picture {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        ui.canvas(self.size.0, self.size.1).paint(|p| {
            p.rect(Rect::new(0.0, 0.0, self.size.0, self.size.1), scene::paper(self.light));
            scene::paint(p, &self.items, &self.view, self.light, &Marks::default());
        });
    }
}

fn picture(items: Items, light: bool) -> Option<Vec<u8>> {
    let b = scene::extent(&items)?.grown(24.0);
    let (w, h) = (b.r - b.x, b.b - b.y);
    let k = (2000.0 / w.max(h)).min(2.0);
    let size = ((w * k).ceil() as f32, (h * k).ceil() as f32);
    let mut to = cpui::Offscreen::with_fonts(size.0, size.1, 1.0, &FONTS.lock().unwrap().clone()).ok()?;
    let mut all = Picture { items, view: View { k, x: -b.x * k, y: -b.y * k }, size, light };
    cpui::Context::new(cpui::Theme::light()).frame(&mut to, &mut all);
    let s = to.snapshot();
    let rgba: Vec<u8> = s.pixels.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8, 255]).collect();
    let b = cpui::Bitmap::from_rgba(s.width, s.height, rgba)?;
    Some(cpui::ClipboardImage::from_bitmap(&b)?.into_png())
}

impl Sheet {
    fn busy(&self) -> bool {
        self.now != self.kept && !self.error || self.drawing || self.making
    }

    fn one(&self) -> Option<&Arc<Item>> {
        scene::get(&self.items, self.chosen.first()?)
    }

    fn is_chosen(&self, id: &str) -> bool {
        self.chosen.iter().any(|c| c == id)
    }

    /// These, and all that go with them.
    fn choose(&mut self, ids: &[String]) {
        let groups: Vec<String> = self.items.iter().filter(|i| ids.contains(&i.id)).filter_map(|i| i.group.clone()).collect();
        self.chosen = self.items.iter().filter(|i| ids.contains(&i.id) || i.group.as_ref().is_some_and(|g| groups.contains(g))).map(|i| i.id.clone()).collect();
    }

    fn say(&mut self, what: impl Into<String>) {
        self.hint = Some((what.into(), Instant::now()));
    }

    /// What was before is remembered, and what is now is kept.
    fn record(&mut self, before: Items) {
        if before != self.items {
            self.undo.push(before);
            if self.undo.len() > 80 {
                self.undo.remove(0);
            }
            self.redo.clear();
            self.fresh();
        }
    }

    fn fresh(&mut self) {
        self.now += 1;
        (self.changed, self.error, self.again) = (Instant::now(), false, 0);
    }

    /// This one's changes and those made elsewhere, on one board.
    fn join(&mut self, base: &Items, rev: u64, theirs: Items) {
        self.items = scene::merge(base, &self.items, &theirs, new_id);
        // What was before had none of the other's.
        (self.undo, self.redo) = Default::default();
        let items = &self.items;
        self.chosen.retain(|c| scene::get(items, c).is_some());
        self.now += 1;
        if scene::write(&self.items) == scene::write(&theirs) {
            self.kept = self.now;
        }
        (self.rev, self.base, self.changed) = (rev, theirs, Instant::now());
    }

    fn write_words(&mut self, id: &str, text: &str) {
        let text = text.trim().to_string();
        self.change(|s| {
            if let Some(i) = s.items.iter_mut().find(|i| i.id == id).filter(|i| i.words() != text) {
                i.touch().text = Some(text);
            }
        });
    }

    fn change(&mut self, f: impl FnOnce(&mut Sheet)) {
        let before = self.items.clone();
        f(self);
        self.record(before);
    }

    fn back(&mut self, redo: bool) {
        if self.drag.is_some() {
            return;
        }
        let (from, to) = if redo { (&mut self.redo, &mut self.undo) } else { (&mut self.undo, &mut self.redo) };
        if let Some(i) = from.pop() {
            to.push(std::mem::replace(&mut self.items, i));
            self.chosen.clear();
            self.fresh();
        }
    }

    fn drop_drag(&mut self) {
        if let Some(d) = self.drag.take() {
            self.items = d.before;
            self.chosen.clear();
        }
    }

    fn zoom(&mut self, k: f64, at: (f32, f32)) {
        if self.drag.is_none() {
            let (k, v) = (k.clamp(0.15, 4.0), self.view);
            let to = |p: f32, o: f64| p as f64 - (p as f64 - o) * k / v.k;
            self.view = View { k, x: to(at.0, v.x), y: to(at.1, v.y) };
        }
    }

    fn fit(&mut self) {
        self.view = View { k: 1.0, x: 0.0, y: 0.0 };
        if let Some(b) = scene::bounds(&self.items) {
            let (w, h) = (self.size.0 as f64, self.size.1 as f64);
            let k = ((w - 94.0) / (b.r - b.x).max(1.0)).min((h - 132.0) / (b.b - b.y).max(1.0)).clamp(0.05, 1.25);
            self.view = View { k, x: (w - (b.x + b.r) * k) / 2.0, y: (h - (b.y + b.b) * k) / 2.0 + 6.0 };
        }
    }

    fn paint_chosen(&mut self, color: usize) {
        self.color = color;
        let ids = self.chosen.clone();
        self.change(|s| s.items.iter_mut().filter(|i| ids.contains(&i.id)).for_each(|i| i.touch().color = scene::INKS[color].into()));
    }

    fn group(&mut self) {
        if !self.can_group() {
            return;
        }
        let (ids, g) = (self.chosen.clone(), new_id());
        self.change(|s| s.items.iter_mut().filter(|i| i.kind != Kind::Link && ids.contains(&i.id)).for_each(|i| i.touch().group = Some(g.clone())));
        self.say(tr!("已群組，拖動任一成員即可一起移動"));
    }

    fn can_group(&self) -> bool {
        let of: Vec<_> = self.items.iter().filter(|i| i.kind != Kind::Link && self.is_chosen(&i.id)).map(|i| &i.group).collect();
        of.len() > 1 && !(of[0].is_some() && of.iter().all(|g| *g == of[0]))
    }

    fn ungroup(&mut self) {
        let ids = std::mem::take(&mut self.chosen);
        self.change(|s| s.items.iter_mut().filter(|i| i.group.is_some() && ids.contains(&i.id)).for_each(|i| i.touch().group = None));
        self.say(tr!("已解除群組"));
    }

    fn bend(&mut self) {
        let links: Vec<String> = self.items.iter().filter(|i| i.kind == Kind::Link && self.is_chosen(&i.id)).map(|i| i.id.clone()).collect();
        let on = !links.first().and_then(|i| scene::get(&self.items, i)).map_or(self.curve, |i| i.curve);
        self.curve = on;
        self.change(|s| s.items.iter_mut().filter(|i| links.contains(&i.id)).for_each(|i| i.touch().curve = on));
        self.say(match (links.is_empty(), on) {
            (false, true) => tr!("已切換為曲線"),
            (false, false) => tr!("已切換為直線"),
            (true, true) => tr!("下一條連線為曲線"),
            (true, false) => tr!("下一條連線為直線"),
        });
    }

    fn delete(&mut self) {
        let ids = std::mem::take(&mut self.chosen);
        self.change(|s| s.items.retain(|i| ![&i.id, &i.from, &i.to].iter().any(|x| ids.contains(x))));
    }

    fn clear(&mut self) {
        self.change(|s| s.items.clear());
        self.chosen.clear();
        self.mode = SELECT;
        self.fit();
        self.say(tr!("已清空，可按 ↶ 復原"));
    }

    /// A template, put at the right of what there is: nothing goes.
    fn put(&mut self, mut all: Vec<Item>) {
        if let Some(b) = scene::bounds(&self.items) {
            let new: Items = all.iter().cloned().map(Arc::new).collect();
            let to = scene::bounds(&new).map_or((0.0, 0.0), |n| (b.r + 120.0 - n.x, b.y - n.y));
            for i in &mut all {
                (i.x, i.y) = (i.x + to.0, i.y + to.1);
                i.points.iter_mut().for_each(|p| *p = (p.0 + to.0, p.1 + to.1));
            }
        }
        self.change(|s| s.items.extend(all.into_iter().map(Arc::new)));
        self.chosen.clear();
        self.mode = SELECT;
        self.fit();
    }

    fn edit(&mut self, id: &str) {
        if let Some(i) = scene::get(&self.items, id).filter(|i| i.kind != Kind::Pen) {
            self.editing = Some(Editing { id: Some(id.into()), text: i.words().into(), warn: "" });
        }
    }

    /// The thing under a point: what is on top first; and the side, if it is one of its points to
    /// draw lines from, or its corner.
    fn touched(&self, p: At) -> Option<(String, Option<u8>, bool)> {
        let k = self.view.k;
        if matches!(self.mode, SELECT | LINK) {
            for i in self.items.iter().rev().filter(|i| i.kind == Kind::Box) {
                let side = i.w.min(i.h) * k;
                if side < 28.0 && self.mode == SELECT && !self.is_chosen(&i.id) {
                    continue;
                }
                for s in 0..4 {
                    let q = i.port(s);
                    if (p.0 - q.0).hypot(p.1 - q.1) <= (side * 0.2).min(10.0) / k {
                        return Some((i.id.clone(), Some(s), false));
                    }
                }
            }
        }
        let near = (14.0 / k).max(9.0) / 2.0;
        let on = |i: &Item| {
            let label = scene::label(&self.items, i, None).is_some_and(|((x, y), w, h, s)| (p.0 - x).abs() <= w * s / 2.0 && (p.1 - y).abs() <= h * s / 2.0);
            label
                || match i.kind {
                    Kind::Box => Bounds { x: i.x, y: i.y, r: i.x + i.w, b: i.y + i.h }.has(p),
                    Kind::Link => scene::link(&self.items, i).is_some_and(|r| scene::away(&r.points, p) <= near),
                    _ => scene::away(&i.points, p) <= near,
                }
        };
        // Its corner may stick out of it.
        if let Some(i) = self.one().filter(|i| i.kind == Kind::Box && self.chosen.len() == 1 && i.group.is_none()) {
            if (p.0 - i.x - i.w).abs() * k <= 8.0 && (p.1 - i.y - i.h).abs() * k <= 8.0 {
                return Some((i.id.clone(), None, true));
            }
        }
        let top = |link: bool| self.items.iter().rev().filter(move |i| (i.kind == Kind::Link) == link);
        top(false).chain(top(true)).find(|i| on(i)).map(|i| (i.id.clone(), None, false))
    }

    fn press(&mut self, at: (f32, f32), shift: bool, middle: bool) {
        if self.drag.is_some() || self.drawing || !self.loaded {
            return;
        }
        let (from, before) = (scene::round(self.view.off(at)), self.items.clone());
        let hit = self.touched(from);
        let (mut pull, mut id) = (Pull::Pan, hit.as_ref().map_or(String::new(), |h| h.0.clone()));
        if !middle && !self.space && self.mode != PAN {
            let port = hit.as_ref().and_then(|h| h.1);
            if port.is_some() || self.mode == LINK {
                if port.is_none() {
                    match scene::under(&self.items, from) {
                        Some(i) => id = i.id.clone(),
                        None => return self.say(tr!("從矩形邊上的藍點開始拖曳")),
                    }
                }
                self.chosen.clear();
                pull = Pull::Link(port);
            } else if self.mode == SELECT {
                if let Some((id, _, corner)) = &hit {
                    if shift {
                        let mut ids = self.chosen.clone();
                        if self.is_chosen(id) {
                            let g = scene::get(&self.items, id).and_then(|i| i.group.clone());
                            ids.retain(|x| x != id && (g.is_none() || scene::get(&self.items, x).is_none_or(|i| i.group != g)));
                        } else {
                            ids.push(id.clone());
                        }
                        return self.choose(&ids);
                    }
                    if !self.is_chosen(id) {
                        self.choose(std::slice::from_ref(id));
                    }
                    let link = scene::get(&self.items, id).is_some_and(|i| i.kind == Kind::Link);
                    pull = if link { Pull::Label } else if *corner { Pull::Size } else { Pull::Move };
                } else {
                    if !shift {
                        self.chosen.clear();
                    }
                    pull = Pull::Select;
                }
            } else {
                let kind;
                (pull, kind) = match self.mode {
                    BOX => (Pull::Box, Kind::Box),
                    LINE => (Pull::Line, Kind::Line),
                    _ => (Pull::Pen, Kind::Pen),
                };
                let mut i = Item::new(new_id(), kind, scene::INKS[self.color].into());
                match kind {
                    Kind::Box => (i.x, i.y, i.w, i.h) = (from.0, from.1, 1.0, 1.0),
                    _ => i.points = vec![from, from],
                }
                id = i.id.clone();
                self.items.push(Arc::new(i));
                self.chosen = vec![id.clone()];
            }
        }
        self.drag = Some(Drag { pull, id, before, chosen: self.chosen.clone(), view: self.view, from, at, now: from, to: None, middle });
    }

    fn pull(&mut self, at: (f32, f32), shift: bool) {
        let Some(mut d) = self.drag.take() else { return };
        let mut p = scene::round(self.view.off(at));
        let (dx, dy) = (p.0 - d.from.0, p.1 - d.from.1);
        d.now = p;
        match d.pull {
            Pull::Pan => self.view = View { x: d.view.x + (at.0 - d.at.0) as f64, y: d.view.y + (at.1 - d.at.1) as f64, ..self.view },
            Pull::Label => {}
            Pull::Move => {
                for (i, was) in self.items.iter_mut().zip(&d.before).filter(|(_, w)| w.kind != Kind::Link && d.chosen.contains(&w.id)) {
                    if (dx, dy) == (0.0, 0.0) {
                        *i = was.clone();
                        continue;
                    }
                    let i = i.touch();
                    if was.kind == Kind::Box {
                        (i.x, i.y) = scene::round((was.x + dx, was.y + dy));
                    } else {
                        i.points = was.points.iter().map(|q| scene::round((q.0 + dx, q.1 + dy))).collect();
                    }
                }
            }
            Pull::Size => {
                let was = scene::get(&d.before, &d.id).cloned();
                if let (Some(i), Some(was)) = (self.items.iter_mut().find(|i| i.id == d.id), was.filter(|_| (dx, dy) != (0.0, 0.0))) {
                    let i = i.touch();
                    (i.w, i.h) = scene::round(((was.w + dx).max(50.0), (was.h + dy).max(32.0)));
                }
            }
            Pull::Select => {
                let frame = Bounds::of([d.from, p]).unwrap();
                let mut ids = d.chosen.clone();
                ids.extend(self.items.iter().filter(|i| i.kind != Kind::Link && scene::bounds_of(i).is_some_and(|b| frame.holds(&b))).map(|i| i.id.clone()));
                self.choose(&ids);
            }
            Pull::Link(_) => (d.to, d.now) = scene::snap(&self.items, p, &d.id, self.view.k),
            Pull::Box => {
                let i = self.items.last_mut().unwrap().touch();
                (i.x, i.y) = (p.0.min(d.from.0), p.1.min(d.from.1));
                (i.w, i.h) = scene::round((dx.abs(), dy.abs()));
            }
            Pull::Line => {
                if shift {
                    let eighth = std::f64::consts::FRAC_PI_4;
                    let (t, r) = ((dy.atan2(dx) / eighth).round() * eighth, dx.hypot(dy));
                    p = scene::round((d.from.0 + t.cos() * r, d.from.1 + t.sin() * r));
                }
                self.items.last_mut().unwrap().touch().points[1] = p;
            }
            Pull::Pen => {
                let points = &mut self.items.last_mut().unwrap().touch().points;
                if points.last() != Some(&p) {
                    points.push(p);
                }
            }
        }
        self.drag = Some(d);
    }

    fn release(&mut self, at: (f32, f32)) {
        let Some(d) = self.drag.take() else { return };
        self.space = false;
        let still = (at.0 - d.at.0).hypot(at.1 - d.at.1) < 5.0;
        match d.pull {
            Pull::Pan => return,
            Pull::Link(start) => {
                match d.to.filter(|t| t.0 != d.id) {
                    Some((to, end)) => {
                        let i = Item { from: d.id, to, start, end, curve: self.curve, ..Item::new(new_id(), Kind::Link, scene::INKS[self.color].into()) };
                        self.chosen = vec![i.id.clone()];
                        self.items.push(Arc::new(i));
                        self.mode = SELECT;
                    }
                    None => self.say(tr!("放開時請對準另一個矩形")),
                }
                return self.record(d.before);
            }
            Pull::Box => {
                let i = self.items.last_mut().unwrap().touch();
                if i.w < 10.0 && i.h < 10.0 {
                    (i.x, i.y, i.w, i.h) = (i.x - 78.0, i.y - 36.0, 156.0, 72.0);
                }
                (i.w, i.h) = (i.w.max(50.0), i.h.max(32.0));
                self.mode = SELECT;
            }
            Pull::Line => self.mode = SELECT,
            Pull::Pen => self.chosen.clear(),
            _ => {}
        }
        self.record(d.before);
        if still && matches!(d.pull, Pull::Move | Pull::Label) && self.chosen.len() <= 1 {
            let again = self.tap.take().is_some_and(|(id, t, q)| id == d.id && t.elapsed() < Duration::from_millis(480) && (q.0 - at.0).hypot(q.1 - at.1) < 8.0);
            if again { self.edit(&d.id) } else { self.tap = Some((d.id, Instant::now(), at)) }
        } else {
            self.tap = None;
        }
    }

    fn keys(&mut self, ui: &mut Ui<'_>, r: &Response) {
        if self.drawing {
            return;
        }
        if ui.key_pressed_on(r, Key::Escape) {
            self.drop_drag();
            self.chosen.clear();
            (self.mode, self.space) = (SELECT, false);
        }
        if self.drag.is_some() {
            return;
        }
        if ui.shortcut_pressed(Shortcut::command('g').shift()) {
            self.ungroup();
        } else if ui.shortcut_pressed(Shortcut::command('g')) {
            self.group();
        }
        if ui.shortcut_pressed(Shortcut::command('z').shift()) {
            self.back(true);
        } else if ui.shortcut_pressed(Shortcut::command('z')) {
            self.back(false);
        }
        // Held or not isn't told: it stays until the next pull.
        self.space |= ui.key_pressed_on(r, Key::Space);
        if ui.key_pressed_on(r, Key::Backspace) || ui.key_pressed_on(r, Key::Delete) {
            self.delete();
        }
        if ui.key_pressed_on(r, Key::Enter) && self.chosen.len() == 1 {
            let id = self.chosen[0].clone();
            self.edit(&id);
        }
    }

    fn make(&mut self, want: Want, items: Items, light: bool, waker: Waker) {
        let to = self.pictures.0.clone();
        if !matches!(want, Want::Box) {
            self.making = true;
        }
        crate::sys::thread::spawn(move || {
            let png = picture(items, light);
            let _ = to.send((want, png));
            waker.wake();
        });
    }

    fn ask(&mut self, acts: &mut Vec<Act>, panel: &str, ask: Ask, mut m: Value) {
        let name = format!("board:{panel}#{}", new_id());
        (m["t"], m["panel"], m["request"]) = (json!("canvas"), json!(panel), json!(name));
        acts.push(Act::Quiet(m));
        self.ask = Some((name, ask, Instant::now()));
    }

    /// The daemon's answer to what was asked last.
    fn answered(&mut self, acts: &mut Vec<Act>, panel: &str, data: &Value) -> Option<String> {
        let (_, ask, _) = self.ask.take()?;
        let error = data["error"].as_str().map(str::to_string);
        let rev = data["rev"].as_u64().unwrap_or(0);
        match ask {
            Ask::Load => match scene::read(&data["items"]).filter(|_| error.is_none()) {
                Some(items) => {
                    self.base = items.clone();
                    (self.items, self.rev, self.loaded, self.error) = (items, rev, true, false);
                }
                None => {
                    self.error = true;
                    return Some(error.unwrap_or(tr!("無法載入白板").into()));
                }
            },
            Ask::Save(now, items) => match error {
                None => (self.rev, self.kept, self.again, self.base) = (rev, now, 0, items),
                Some(e) if e.contains("changed elsewhere") && self.again < 5 => {
                    self.again += 1;
                    self.ask(acts, panel, Ask::Again, json!({}));
                }
                Some(e) => {
                    self.error = true;
                    return Some(e);
                }
            },
            Ask::Again => match scene::read(&data["items"]).filter(|_| error.is_none()) {
                Some(items) => self.theirs = Some((rev, items)),
                None => {
                    self.error = true;
                    return Some(error.unwrap_or(tr!("無法載入白板").into()));
                }
            },
            Ask::Draw(items) => {
                self.drawing = false;
                match error {
                    None => {
                        self.base = items.clone();
                        self.undo.push(std::mem::replace(&mut self.items, items));
                        self.redo.clear();
                        self.chosen.clear();
                        (self.rev, self.mode) = (rev, SELECT);
                        self.fit();
                    }
                    Some(e) => return Some(e),
                }
            }
        }
        None
    }
}

/// Where what is drawn on a chat's board waits, when its window closes before the daemon has it.
fn unkept(at: &std::path::Path, panel: &str) -> std::path::PathBuf {
    at.join(format!("{panel}.json"))
}

/// Writes down what of a board isn't kept with the daemon yet.
fn put_by(at: &std::path::Path, panel: &str, s: &Sheet) -> std::io::Result<()> {
    let to = unkept(at, panel);
    crate::sys::fs::create_dir_all(to.parent().unwrap())?;
    crate::view::keep(&to, json!({ "base": scene::write(&s.base), "items": scene::write(&s.items) }).to_string().as_bytes())
}

/// Kept within the window.
fn fit([x, y, w, h]: [f32; 4], (tw, th): (f32, f32)) -> [f32; 4] {
    let (w, h) = (w.min(tw - 16.0).max(LEAST.0), h.min(th - 16.0).max(LEAST.1));
    [x.min(tw - w - 8.0).max(8.0), y.min(th - h - 8.0).max(8.0), w, h]
}

/// A small button on the board, `on`: chosen.
fn knob(ui: &mut Ui<'_>, k: &Ink, icon: Icon, tip: &str, size: (f32, f32), on: bool, can: bool) -> bool {
    knob_of(ui, k, icon, tip, size, on, can).clicked()
}

fn knob_of(ui: &mut Ui<'_>, k: &Ink, icon: Icon, tip: &str, (w, h): (f32, f32), on: bool, can: bool) -> Response {
    let mut t = ui.theme();
    t.foreground = if on { k.hi } else { k.dim };
    t.font_size_sm = 15.0;
    t.control_height_sm = h;
    let row = ui.row().size(w, h).center().rounded(8).when(on, |r| r.bg(k.tint));
    row.children(|ui| ui.with_theme(t, |ui| ui.button(tip).icon(icon).icon_only().small().ghost().disabled(!can).tooltip(tip).response()))
}

/// A template to pick: drawn small, over its name.
fn sample(ui: &mut Ui<'_>, k: &Ink, light: bool, name: &str, make: fn() -> Vec<Item>) -> bool {
    const SIZE: (f32, f32) = (96.0, 62.0);
    let (_, r) = ui.column().w(112).p(8).gap(6).items_center().rounded(8).hover(|h| h.bg(k.line.alpha(0.6))).children_with_response(|ui| {
        ui.canvas(SIZE.0, SIZE.1).aria_role(cpui::accesskit::Role::Button).aria_label(name).pointer_events_none().paint(|p| {
            let items: Items = make().into_iter().map(Arc::new).collect();
            p.rounded(Rect::new(0.0, 0.0, SIZE.0, SIZE.1), 6.0, k.paper);
            let Some(b) = scene::bounds(&items) else { return };
            let k = ((SIZE.0 as f64 - 12.0) / (b.r - b.x)).min((SIZE.1 as f64 - 12.0) / (b.b - b.y));
            let view = View { k, x: (SIZE.0 as f64 - (b.x + b.r) * k) / 2.0, y: (SIZE.1 as f64 - (b.y + b.b) * k) / 2.0 };
            // By its shapes: words and edges are too fine to see.
            for i in &items {
                let c = scene::tone(&i.color, light);
                if let Some(r) = scene::link(&items, i) {
                    r.points.windows(2).for_each(|w| p.line(view.on(w[0]), view.on(w[1]), 1.0, c));
                } else {
                    let at = view.on((i.x, i.y));
                    let field = i.group.is_some() && i.words().is_empty();
                    p.rounded(Rect::new(at.0, at.1, (i.w * k) as f32, (i.h * k) as f32), 2.0, c.alpha(if field { 0.16 } else { 0.62 }));
                }
            }
        });
        ui.text(name).text_size(12).text_color(k.text);
    });
    r.clicked()
}

fn bar<'a>(ui: &mut Ui<'a>, k: &Ink, f: impl FnOnce(&mut Ui<'a>)) {
    ui.row().p(4).gap(2).items_center().bg(k.surface).border(1, k.line).rounded(12).shadow(13, 3, k.shadow).children(f);
}

impl Window {
    /// What the daemon said of boards, and what there is still to tell it.
    pub fn board_news(&mut self, ui: &mut Ui<'_>) {
        let light = !ui.theme().is_dark();
        for m in std::mem::take(&mut self.model.boards) {
            if m["t"] == "canvas_draw" {
                self.board_job(ui, &m, light);
                continue;
            }
            let Some(name) = m["request"].as_str() else { continue };
            for (panel, s) in &mut self.sheets {
                if s.ask.as_ref().is_some_and(|a| a.0 == name) {
                    let begun = s.loaded;
                    if let Some(e) = s.answered(&mut self.acts, panel, &m["data"]) {
                        ui.toast(e).key("board");
                    }
                    if s.loaded && !begun {
                        let file = crate::sys::fs::read(unkept(&self.boards_at, panel)).ok().filter(|_| !self.boards_at.as_os_str().is_empty());
                        let file = file.and_then(|b| serde_json::from_slice::<Value>(&b).ok());
                        if let Some((base, mine)) = file.and_then(|f| Some((scene::read(&f["base"])?, scene::read(&f["items"])?))) {
                            let theirs = std::mem::replace(&mut s.items, mine);
                            s.join(&base, s.rev, theirs);
                            s.draft = true;
                            ui.toast(tr!("上次關窗時還沒存好的白板內容，已補回來")).key("board");
                        } else {
                            s.draft = false;
                        }
                    }
                    if s.draft && s.loaded && s.now == s.kept {
                        s.draft = false;
                        let _ = crate::sys::fs::remove_file(unkept(&self.boards_at, panel));
                    }
                }
            }
        }
        for (panel, s) in &mut self.sheets {
            while let Ok((want, png)) = s.pictures.1.try_recv() {
                let png = png.map(|p| base64::engine::general_purpose::STANDARD.encode(p));
                match want {
                    // It comes back as a file let in to the chat, which goes into its box.
                    Want::Box => {
                        if let Some(p) = png {
                            self.acts.push(Act::Send(json!({ "t": "image_paste", "panel": panel, "data": p, "mime": "image/png" })));
                        }
                    }
                    Want::Save(now) => {
                        s.making = false;
                        // Only if nothing else is new by then: else that is drawn.
                        if now == s.now {
                            let save = json!({ "rev": s.rev, "items": scene::write(&s.items), "png": png.unwrap_or_default() });
                            s.ask(&mut self.acts, panel, Ask::Save(now, s.items.clone()), json!({ "save": save }));
                        }
                    }
                    Want::Draw { ticket, items } => {
                        s.making = false;
                        let save = json!({ "rev": s.rev, "items": scene::write(&items), "png": png.unwrap_or_default() });
                        s.ask(&mut self.acts, panel, Ask::Draw(items), json!({ "save": save, "ticket": ticket }));
                    }
                }
            }
            if s.drag.is_none() && s.editing.is_none() {
                if let Some((rev, theirs)) = s.theirs.take() {
                    let base = s.base.clone();
                    s.join(&base, rev, theirs);
                    ui.toast(tr!("白板在別處也改過，兩邊的內容已合在一起")).key("board");
                }
            }
            // A page goes without asking: what isn't kept yet is written down as it is drawn.
            if crate::sys::WEB && s.loaded && s.drag.is_none() && !self.boards_at.as_os_str().is_empty() {
                if s.now == s.kept {
                    if std::mem::take(&mut s.draft) {
                        let _ = crate::sys::fs::remove_file(unkept(&self.boards_at, panel));
                    }
                } else if s.written != s.now {
                    s.written = s.now;
                    match put_by(&self.boards_at, panel, s) {
                        Ok(()) => s.draft = true,
                        Err(e) => drop(ui.toast(tr!("瀏覽器存不下這塊白板的草稿（{e}）。等它顯示已儲存，再關掉或重新整理這一頁。")).key("board")),
                    }
                }
            }
            if let Some((_, ask, since)) = &s.ask {
                let left = LATE.saturating_sub(since.elapsed());
                if left.is_zero() {
                    s.drawing &= !matches!(ask, Ask::Draw(_));
                    (s.ask, s.error) = (None, true);
                    ui.toast(tr!("白板：Recursion 沒有回應")).key("board");
                } else {
                    ui.request_repaint_after(left);
                }
                continue;
            }
            if !s.loaded && !s.error && self.away.is_none() {
                s.ask(&mut self.acts, panel, Ask::Load, json!({}));
            } else if s.loaded && s.now != s.kept && !s.error && !s.making && !s.drawing && s.drag.is_none() && s.theirs.is_none() {
                let left = REST.saturating_sub(s.changed.elapsed());
                if !left.is_zero() {
                    ui.request_repaint_after(left);
                } else if s.items.is_empty() {
                    let save = json!({ "rev": s.rev, "items": [], "png": "" });
                    s.ask(&mut self.acts, panel, Ask::Save(s.now, vec![]), json!({ "save": save }));
                } else {
                    s.make(Want::Save(s.now), s.items.clone(), light, ui.waker());
                }
            }
        }
        // One that is shut goes once all of it is kept; one that can't be is there with its button.
        let open = &self.boards;
        self.sheets.retain(|p, s| open.contains(p) || s.draft || s.loaded && (s.busy() || s.now != s.kept));
    }

    /// Whether nothing drawn is lost if the window goes now. What is on its way to the daemon has a
    /// little time to get there; what doesn't is written to a file, and taken from there next time.
    pub fn boards_rest(&mut self) -> bool {
        for s in self.sheets.values_mut() {
            if let Some(Editing { id: Some(id), text, .. }) = s.editing.take_if(|e| e.id.is_some()) {
                s.write_words(&id, &text);
            }
        }
        let left: Vec<_> = self.sheets.iter().filter(|(_, s)| s.loaded && s.now != s.kept).collect();
        if left.is_empty() || self.boards_at.as_os_str().is_empty() {
            return true;
        }
        let since = *self.leaving.get_or_insert_with(Instant::now);
        if self.away.is_none() && since.elapsed() < Duration::from_secs(3) && left.iter().all(|(_, s)| !s.error) {
            return false;
        }
        let bad = left.iter().find_map(|(p, s)| put_by(&self.boards_at, p, s).err());
        // Kept after all, its file goes.
        self.sheets.values_mut().filter(|s| s.loaded && s.now != s.kept).for_each(|s| s.draft = true);
        // Said once; closed again, it is let go.
        match bad.filter(|_| !std::mem::replace(&mut self.warned, true)) {
            Some(e) => {
                self.leaving = None;
                self.acts.push(Act::Say(tr!("白板還沒存好（{e}）。再關一次就會放棄沒存的內容。")));
                false
            }
            None => true,
        }
    }

    /// The boards a window before this one couldn't get kept: they are now.
    pub fn boards_left(&mut self) {
        for f in crate::sys::files_in(&self.boards_at) {
            if let Some(panel) = f.file_stem().filter(|_| f.extension().is_some_and(|e| e == "json")) {
                self.sheets.entry(panel.to_string_lossy().into()).or_default().draft = true;
            }
        }
    }

    /// An agent asked to draw.
    fn board_job(&mut self, ui: &mut Ui<'_>, m: &Value, light: bool) {
        let panel = m["panel"].as_str().unwrap_or_default();
        // Only the one looked at draws; another window may have it open.
        if !self.boards.contains(panel) || self.open.as_deref() != Some(panel) {
            return;
        }
        let s = self.sheets.entry(panel.into()).or_default();
        let ready = s.loaded && !s.busy() && !s.error && s.ask.is_none() && s.drag.is_none() && s.editing.is_none() && m["rev"] == s.rev;
        let done = if ready { scene::append(&s.items, &m["items"], new_id) } else { Err("Board busy or outdated. Reopen the board and try again.".into()) };
        match done {
            Ok(items) => {
                s.drawing = true;
                s.make(Want::Draw { ticket: m["ticket"].as_str().unwrap_or_default().into(), items: items.clone() }, items, light, ui.waker());
            }
            Err(e) => self.acts.push(Act::Quiet(json!({ "t": "canvas", "panel": panel, "request": "", "ticket": m["ticket"], "error": e }))),
        }
    }

    /// Where a chat's board is, not over the whole window.
    fn board_place(&self, panel: &str, whole: (f32, f32)) -> [f32; 4] {
        let kept = self.prefs.boards.get(panel).copied().unwrap_or_else(|| {
            let (w, h) = ((whole.0 - 48.0).min(760.0), (whole.1 - 220.0).min(480.0));
            [whole.0 - w - 32.0, whole.1 - h - 180.0, w, h]
        });
        fit(kept, whole)
    }

    pub fn board(&mut self, ui: &mut Ui<'_>, panel: &str) {
        if !self.boards.contains(panel) {
            return;
        }
        let (l, whole, light) = (look(ui), ui.window_size(), !ui.theme().is_dark());
        let (full, k) = (self.board_full, ink(light));
        let [x, y, w, h] = if full { [0.0, 0.0, whole.0, whole.1] } else { self.board_place(panel, whole) };
        let mut shut = false;
        let (mut moved, mut sized) = (None, None);
        let mut s = self.sheets.remove(panel).unwrap_or_default();
        ui.key(("board", panel), |ui| {
            // Its shadow is outside what is cut to its round corners.
            let card = if full { ui.overlay(Place::Fill) } else { ui.overlay(Place::At(x, y)).w(w).h(h) };
            let card = card.bg(k.paper);
            let card = if full { card } else { card.rounded(14).shadow(40, 12, Color::hex(0).alpha(0.35)) };
            card.children(|ui| {
                let inner = ui.column().fill().overflow_hidden();
                let inner = if full { inner } else { inner.rounded(14).border(1, l.line) };
                inner.children(|ui| {
                    ui.stack().w_fill().h(HANDLE).bg(l.side).children(|ui| {
                        let grip = ui.canvas(Sizing::FILL, Sizing::FILL).aria_label(tr!("拖動白板")).paint(|p| {
                            let (w, h) = p.size();
                            for i in 0..6 {
                                let at = ((w / 2.0).round() - 5.0 + (i % 3) as f32 * 4.0, (h / 2.0).round() - 2.0 + (i / 3) as f32 * 4.0);
                                p.rect(Rect::new(at.0, at.1, 1.5, 1.5), l.dim);
                            }
                        });
                        if grip.hovered() || grip.pressed() {
                            ui.set_cursor(if grip.pressed() { CursorIcon::Grabbing } else { CursorIcon::Grab });
                        }
                        if grip.clicks() == 2 && grip.clicked() {
                            self.board_full = !full;
                        }
                        moved = Some(grip);
                        ui.row().fill().justify_end().items_center().pr(4).children(|ui| {
                            let mut th = ui.theme();
                            th.control_height_sm = HANDLE;
                            ui.with_theme(th, |ui| shut = tool(ui, icons::CLOSE.at(13.0), tr!("關閉白板"), false).clicked());
                        });
                    });
                    self.board_deck(ui, panel, &mut s, &k, light);
                    ui.stack().fill().children(|ui| {
                        self.board_paper(ui, &mut s, &k, light);
                        if !full {
                            ui.column().fill().justify_end().items_end().children(|ui| sized = Some(ui.canvas(12, 12).aria_label(tr!("白板的大小")).paint(|_| {})));
                        }
                    });
                });
            });
        });
        board_words(ui, &mut s);
        self.sheets.insert(panel.into(), s);
        if shut {
            self.boards.remove(panel);
            self.board_full = false;
        }
        let (Some(grip), Some(at)) = (moved, ui.pointer()) else { return };
        let corner = sized.filter(|c| c.hovered() || c.pressed());
        if corner.is_some() {
            ui.set_cursor(CursorIcon::ResizeNwse);
        }
        let held = if full { None } else if grip.pressed() { Some(false) } else { corner.filter(|c| c.pressed()).map(|_| true) };
        match (held, self.board_held) {
            (Some(size), Some((from, was))) => {
                let (dx, dy) = (at.0 - from.0, at.1 - from.1);
                let [x, y, w, h] = was;
                if (dx, dy) != (0.0, 0.0) {
                    let to = if size { [x, y, w + dx, h + dy] } else { [x + dx, y + dy, w, h] };
                    self.prefs.boards.insert(panel.into(), fit(to, whole));
                }
            }
            (Some(_), None) => self.board_held = Some((at, [x, y, w, h])),
            (None, _) => self.board_held = None,
        }
    }

    /// Its name, how it is kept, and where it can go.
    fn board_deck(&mut self, ui: &mut Ui<'_>, panel: &str, s: &mut Sheet, k: &Ink, light: bool) {
        let old = |id: &str| self.model.accounts.iter().flatten().any(|a| a.id == id && a.expired.is_some());
        let agents: Vec<String> = self.model.chats.get(panel).into_iter().flat_map(|c| &c.members).filter(|m| !m.passing() && !m.muted && !old(&m.account)).map(|m| m.alias.clone()).collect();
        let everyone = tr!("everyone（{} 位）", agents.len());
        let to = if s.target.is_empty() { everyone.clone() } else { format!("@{}", s.target) };
        ui.row().w_fill().h(33).pt(4).pl(17).pr(12).gap(5).items_center().children(|ui| {
            ui.text(tr!("白板")).text_size(13).font_semibold().text_color(k.text);
            let words = if !s.loaded && !s.error { "" } else if s.error { tr!("尚未儲存，點這裡重試") } else if s.busy() { tr!("儲存中…") } else { tr!("已儲存") };
            if s.error {
                let (_, r) = ui.row().ml(4).children_with_response(|ui| drop(ui.text(words).text_size(11).text_color(Color::hex(0xef806e))));
                if r.clicked() {
                    (s.error, s.again) = (false, 0);
                }
            } else {
                ui.row().ml(4).children(|ui| drop(ui.text(words).text_size(11).text_color(k.dim)));
            }
            ui.row().w_fill().children(|_| {});
            let idle = !s.drawing && s.loaded;
            let by = knob_of(ui, k, icons::BOARD_TEMPLATE, tr!("範本"), (31.0, 29.0), false, idle);
            ui.popover(&by).side(Side::Bottom).align(Align::End).w(364).children(|ui| {
                ui.flow().w(344).m(-2).children(|ui| {
                    for (name, make) in templates() {
                        if ui.key(name, |ui| sample(ui, k, light, name, make)) {
                            s.put(make());
                            ui.close_popover();
                        }
                    }
                });
            });
            if knob(ui, k, icons::BOARD_BRUSH_CLEANING, tr!("清空畫布"), (31.0, 29.0), false, idle && !s.items.is_empty()) {
                s.clear();
            }
            if knob(ui, k, icons::BOARD_FILE_BRACES, tr!("白板資料"), (31.0, 29.0), false, idle) {
                s.editing = Some(Editing { id: None, text: scene::write(&s.items).to_string(), warn: "" });
            }
            ui.column().w(1).h(15).mx(3).bg(k.line).children(|_| {});
            if knob(ui, k, icons::BOARD_IMAGE_DOWN, tr!("輸出 PNG 到輸入框"), (31.0, 29.0), false, !s.items.is_empty()) {
                s.make(Want::Box, s.items.clone(), light, ui.waker());
            }
            let (_, r) = ui.row().h(29).pl(10).pr(8).gap(5).max_w(160).items_center().border(1, k.line).rounded(8).hover(|h| h.bg(k.line.alpha(0.5))).children_with_response(|ui| {
                ui.text(&to).text_size(12).text_color(k.text).truncate();
                ui.icon(icons::DROPDOWN).size(12).text_color(k.dim);
            });
            ui.popover(&r).side(Side::Bottom).align(Align::End).w(168).children(|ui| {
                ui.column().w_fill().m(-8).children(|ui| {
                    for (who, name) in std::iter::once((String::new(), everyone.clone())).chain(agents.iter().map(|a| (a.clone(), format!("@{a}")))) {
                        let row = ui.menu_item(&name);
                        let row = if who == s.target { row.icon(icons::CHECK) } else { row };
                        if row.clicked() {
                            s.target = who;
                            ui.close_popover();
                        }
                    }
                });
            });
            let sent = s.sent.is_some_and(|t| t.elapsed() < Duration::from_millis(1600));
            if let Some(t) = s.sent.filter(|_| sent) {
                ui.request_repaint_after(Duration::from_millis(1600).saturating_sub(t.elapsed()));
            }
            let there = if s.target.is_empty() { !agents.is_empty() } else { agents.contains(&s.target) };
            let can = s.loaded && !s.items.is_empty() && !s.busy() && !s.error && there && !sent;
            let tip = match () {
                _ if can => tr!("送出白板 · {to}"),
                _ if sent => tr!("已送出 · {to}"),
                _ if s.error => tr!("還沒存好：點「尚未儲存」重試").into(),
                _ if s.busy() => tr!("儲存中，存好就能送").into(),
                _ if s.items.is_empty() => tr!("先畫點東西再送").into(),
                _ => tr!("這裡沒有可以送的 agent").into(),
            };
            if knob(ui, k, if sent { icons::CHECK } else { icons::BOARD_SEND }, &tip, (31.0, 29.0), true, can) {
                let who = if s.target.is_empty() { String::new() } else { format!("@{} ", s.target) };
                self.acts.push(Act::Send(json!({ "t": "ws_send", "panel": panel, "text": tr!("{who}請用 canvas_read 查看這個聊天目前的白板。") })));
                s.sent = Some(Instant::now());
            }
            let full = self.board_full;
            if knob(ui, k, if full { icons::ZOOM_OUT } else { icons::ZOOM_IN }, if full { tr!("縮回") } else { tr!("全螢幕") }, (31.0, 29.0), false, true) {
                self.board_full = !full;
            }
        });
    }

    /// Where it is drawn on.
    fn board_paper(&mut self, ui: &mut Ui<'_>, s: &mut Sheet, k: &Ink, light: bool) {
        let shift = ui.input().shift;
        // The hand's place now, not that of the frame before, so that a line keeps up with it.
        let origin = s.origin;
        let (pointer, down) = (ui.pointer().map(|p| (p.0 - origin.0, p.1 - origin.1)), ui.input().down);
        if let Some(at) = pointer.filter(|_| s.drag.is_some()) {
            s.pull(at, shift);
        }
        // What is being drawn is on a small sheet of its own, so that only that is drawn anew.
        let live = s.drag.as_ref().map(|d| d.pull).filter(|p| matches!(p, Pull::Pen | Pull::Line | Pull::Box | Pull::Link(_) | Pull::Select));
        let new = matches!(live, Some(Pull::Pen | Pull::Line | Pull::Box)) as usize;
        let many = s.items.len() - new;
        let v = s.view;
        let marks = Marks {
            chosen: s.chosen.iter().cloned().collect(),
            to: s.drag.as_ref().and_then(|d| d.to.clone()),
            ports: matches!(s.mode, SELECT | LINK).then_some(s.mode == LINK || matches!(live, Some(Pull::Link(_)))),
            frame: (s.chosen.len() > 1).then(|| scene::bounds(s.items.iter().filter(|i| s.is_chosen(&i.id))).map(|b| b.grown(11.0 / v.k))).flatten(),
        };
        let r = ui.canvas(Sizing::FILL, Sizing::FILL).aria_label(tr!("畫布")).keys(&[Key::Escape, Key::Space, Key::Backspace, Key::Delete, Key::Enter]).track_pointer().paint(|p| {
            scene::dots(p, &v, light);
            if s.loaded {
                scene::paint(p, &s.items[..many], &v, light, &marks);
            }
        });
        s.size = (r.rect().w, r.rect().h);
        s.origin = (r.rect().x, r.rect().y);
        if s.loaded && !s.fitted && s.size.0 > 16.0 {
            s.fitted = true;
            s.fit();
            ui.request_repaint();
        }
        if live == Some(Pull::Pen) {
            let i = &s.items[many];
            let color = scene::tone(&i.color, light);
            ui.stack().fill().overflow_hidden().children(|ui| {
                for (n, (at, places, of)) in scene::parts(&i.points, &v).into_iter().enumerate() {
                    ui.key(n, |ui| ui.column().fill().pl(at.x).pt(at.y).children(|ui| {
                        ui.canvas(at.w, at.h).pointer_events_none().paint(|p| scene::paint_part(p, &places, of, v.k, color));
                    }));
                }
            });
        } else if let (Some(pull), Some(d)) = (live, &s.drag) {
            let around = match pull {
                Pull::Link(_) | Pull::Select => Bounds::of([d.from, d.now]),
                _ => scene::bounds(&s.items[many..]),
            };
            // A curve goes out of its way: as far as its handles.
            let room = if matches!(pull, Pull::Link(_)) { 200.0 } else { 8.0 };
            if let Some(b) = around.map(|b| b.grown(room)) {
                let ((x, y), (e, f)) = (v.on((b.x, b.y)), v.on((b.r, b.b)));
                let (x, y) = (x.floor().max(0.0), y.floor().max(0.0));
                let (w, h) = (e.ceil().min(s.size.0) - x, f.ceil().min(s.size.1) - y);
                if w > 0.0 && h > 0.0 {
                    let near = v.moved(x as f64, y as f64);
                    ui.column().fill().overflow_hidden().children(|ui| {
                        ui.column().w(w).h(h).ml(x).mt(y).children(|ui| {
                            ui.canvas(w, h).pointer_events_none().paint(|p| match pull {
                                Pull::Link(side) => scene::stretching(p, &s.items, (&d.id, side), (d.now, d.to.as_ref().and_then(|t| t.1)), s.curve, scene::tone(scene::INKS[s.color], light), &near),
                                Pull::Select => scene::frame(p, &Bounds::of([d.from, d.now]).unwrap(), &near, true),
                                _ => scene::paint(p, &s.items[many..], &near, light, &Marks::default()),
                            });
                        });
                    });
                }
            }
        }
        let i = ui.input();
        let (pressed, middle, middle_down, scroll) = (i.pressed, i.middle_pressed, i.middle_down, i.scroll);
        if let Some(at) = pointer {
            if pressed && (r.pressed() || r.clicked()) || middle && r.hovered() {
                s.press(at, shift, middle);
                ui.focus(&r);
                ui.request_repaint();
            }
            if s.drag.as_ref().is_some_and(|d| if d.middle { !middle_down } else { !down }) {
                s.release(at);
                ui.request_repaint();
            }
            if r.hovered() {
                if scroll != 0.0 {
                    s.zoom(s.view.k * (-scroll as f64 * 0.002).exp(), at);
                    ui.request_repaint();
                }
                let over = if s.mode == SELECT && s.drag.is_none() { s.touched(s.view.off(at)) } else { None };
                ui.set_cursor(match (s.mode, over) {
                    _ if s.space || s.mode == PAN => if s.drag.is_some() { CursorIcon::Grabbing } else { CursorIcon::Grab },
                    (SELECT, Some((_, Some(_), _))) => CursorIcon::Crosshair,
                    (SELECT, Some((_, _, true))) => CursorIcon::ResizeNwse,
                    (SELECT, Some(_)) => CursorIcon::Move,
                    (SELECT, None) => CursorIcon::Default,
                    _ => CursorIcon::Crosshair,
                });
            }
        }
        if let Some(p) = ui.pinch_on(&r) {
            let at = (p.center.0 - s.origin.0, p.center.1 - s.origin.1);
            s.zoom(s.view.k * p.factor as f64, at);
            ui.request_repaint();
        }
        if self.board_full && s.editing.is_none() && (ui.key_pressed_on(&r, Key::Escape) || ui.key_pressed(Key::Escape)) {
            self.board_full = false;
        }
        if r.focused() && s.editing.is_none() {
            let was = (s.now, s.mode, s.chosen.len());
            s.keys(ui, &r);
            if was != (s.now, s.mode, s.chosen.len()) {
                ui.request_repaint();
            }
        }
        if s.loaded {
            s.tools(ui, k, light);
        }
        let i = ui.input();
        let (on, off) = (i.pressed, i.released);
        s.held |= on && pointer.is_some_and(|(x, y)| x >= 0.0 && y >= 0.0 && x < s.size.0 && y < s.size.1);
        if off && std::mem::take(&mut s.held) && s.editing.is_none() && !r.focused() {
            ui.focus(&r);
        }
    }
}

impl Sheet {
    /// The bars over it.
    fn tools(&mut self, ui: &mut Ui<'_>, k: &Ink, light: bool) {
        let idle = !self.drawing;
        ui.column().fill().pt(9).items_center().children(|ui| {
            bar(ui, k, |ui| {
                for (i, (name, icon, hint)) in modes().into_iter().enumerate() {
                    if self.folded && self.mode != i {
                        continue;
                    }
                    let mut bright = Ink { ..*k };
                    bright.dim = k.text;
                    if knob(ui, &bright, icon, name, (34.0, 33.0), self.mode == i, idle) {
                        if std::mem::take(&mut self.folded) {
                            continue;
                        }
                        self.mode = i;
                        self.chosen.clear();
                        if !hint.is_empty() {
                            self.say(hint);
                        }
                    }
                }
                if !self.folded {
                    ui.column().w(1).h(15).mx(3).bg(k.line).children(|_| {});
                    if knob(ui, k, icons::BOARD_UNDO2, tr!("復原（Ctrl+Z）"), (34.0, 33.0), false, idle && !self.undo.is_empty()) {
                        self.back(false);
                    }
                    if knob(ui, k, icons::BOARD_REDO2, tr!("重做（Ctrl+Shift+Z）"), (34.0, 33.0), false, idle && !self.redo.is_empty()) {
                        self.back(true);
                    }
                }
                let (icon, tip) = if self.folded { (icons::NEXT, tr!("展開工具列")) } else { (icons::PREV, tr!("收合工具列")) };
                if knob(ui, k, icon.at(12.0), tip, (23.0, 33.0), false, true) {
                    self.folded = !self.folded;
                }
            });
        });
        let links = self.items.iter().find(|i| i.kind == Kind::Link && self.is_chosen(&i.id)).map(|i| i.curve);
        if !self.chosen.is_empty() || (BOX..=PEN).contains(&self.mode) {
            ui.column().fill().justify_end().pl(12).pb(12).children(|ui| {
                bar(ui, k, |ui| {
                    ui.row().gap(5).px(4).items_center().children(|ui| {
                        let now = self.one().map_or(scene::INKS[self.color].to_string(), |i| i.color.clone());
                        for (i, c) in scene::INKS.into_iter().enumerate() {
                            let ring = if now == c { k.dim } else { k.surface };
                            let (_, r) = ui.row().size(20, 20).center().rounded_full().border(1, ring).children_with_response(|ui| ui.row().size(14, 14).rounded_full().bg(Color::hex(u32::from_str_radix(&c[1..], 16).unwrap())).children(|_| {}));
                            if r.clicked() && idle {
                                self.paint_chosen(i);
                            }
                        }
                    });
                    if self.can_group() && knob(ui, k, icons::BOARD_GROUP, tr!("群組（Ctrl+G）"), (31.0, 31.0), false, idle) {
                        self.group();
                    }
                    if self.items.iter().any(|i| i.group.is_some() && self.is_chosen(&i.id)) && knob(ui, k, icons::BOARD_UNGROUP, tr!("解組（Ctrl+Shift+G）"), (31.0, 31.0), false, idle) {
                        self.ungroup();
                    }
                    if links.is_some() || self.mode == LINK {
                        let icon = if links.unwrap_or(self.curve) { icons::BOARD_ARROW_UP_RIGHT } else { icons::BOARD_SPLINE };
                        if knob(ui, k, icon, tr!("切換選取的箭頭，或設定下一條連線"), (31.0, 31.0), false, idle) {
                            self.bend();
                        }
                    }
                    if !self.chosen.is_empty() && knob(ui, k, icons::TRASH, tr!("刪除"), (31.0, 31.0), false, idle) {
                        self.delete();
                    }
                });
            });
        }
        ui.column().fill().justify_end().items_end().pr(12).pb(12).children(|ui| {
            ui.row().p(2).items_center().bg(k.surface).border(1, k.line).rounded(12).shadow(13, 3, k.shadow).children(|ui| {
                let middle = (self.size.0 / 2.0, self.size.1 / 2.0);
                if knob(ui, k, icons::MINUS.at(14.0), tr!("縮小"), (31.0, 25.0), false, true) {
                    self.zoom(self.view.k / 1.2, middle);
                }
                let mut t = ui.theme();
                (t.foreground, t.font_size_sm, t.control_height_sm) = (k.dim, 12.0, 25.0);
                if ui.with_theme(t, |ui| ui.button(format_args!("{:.0}%", self.view.k * 100.0)).small().ghost().aria_label(tr!("顯示全部")).clicked()) {
                    self.fit();
                }
                if knob(ui, k, icons::ADD.at(14.0), tr!("放大"), (31.0, 25.0), false, true) {
                    self.zoom(self.view.k * 1.2, middle);
                }
            });
        });
        if let Some((words, since)) = &self.hint {
            let left = HINT.saturating_sub(since.elapsed());
            if left.is_zero() {
                self.hint = None;
            } else {
                ui.request_repaint_after(left);
                ui.column().fill().justify_end().items_center().pb(56).children(|ui| {
                    ui.row().px(11).py(6).rounded(9).bg(k.surface).shadow(10, 2, k.shadow).children(|ui| drop(ui.text(words).text_size(12).text_color(k.text)));
                });
            }
        }
        let _ = light;
    }
}

/// The words of a thing, or the whole board as JSON, written in a box of their own.
fn board_words(ui: &mut Ui<'_>, s: &mut Sheet) {
    let Some(mut e) = s.editing.take() else { return };
    if !ui.is_dialog_open("board-words") {
        ui.open_dialog("board-words");
    }
    let kind = e.id.as_ref().and_then(|i| scene::get(&s.items, i)).map(|i| i.kind);
    let (title, note, yes, rows) = match (&e.id, kind) {
        (None, _) => (tr!("白板 JSON · 複製備份或貼上載入"), "", tr!("載入"), 10),
        (_, Some(Kind::Box)) => (tr!("圖塊文字"), tr!("Ctrl + Enter 儲存"), tr!("套用"), 3),
        _ => (tr!("線條標籤"), tr!("清空文字可移除標籤"), tr!("套用"), 3),
    };
    let dim = look(ui).dim;
    let (mut done, mut save) = (false, false);
    ui.dialog("board-words").title(title).children(|ui| {
        // The input takes it for a new line, and is given back what it had.
        let had = e.text.clone();
        ui.text_input(&mut e.text).multiline(rows).w_fill().autofocus();
        if ui.input().shortcuts.contains(&Shortcut::command(Key::Enter)) {
            (save, e.text) = (true, had);
        }
        if !e.warn.is_empty() {
            ui.text(e.warn).text_size(12.5).text_color(Color::hex(0xe67979));
        }
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            ui.text(note).text_size(12).text_color(dim);
            ui.row().w_fill().children(|_| {});
            done = ui.button(tr!("取消")).ghost().clicked();
            save |= ui.button(yes).primary().clicked();
        });
    });
    if save {
        match &e.id {
            Some(id) => {
                s.write_words(id, &e.text);
                done = true;
            }
            None => match serde_json::from_str(&e.text).ok().and_then(|v| scene::read(&v)) {
                Some(items) => {
                    s.change(|s| s.items = items);
                    s.chosen.clear();
                    s.mode = SELECT;
                    s.fit();
                    done = true;
                }
                None => e.warn = tr!("物件格式或連線端點有誤"),
            },
        }
    }
    if done || ui.dialog_dismissed("board-words") {
        ui.close_dialog("board-words");
    } else {
        s.editing = Some(e);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cpui_test::{Harness, Role, Setup};

    fn window() -> Harness<Window> {
        let mut w = Window::new(std::path::PathBuf::new(), true);
        w.model.apply(json!({ "t": "state", "state": { "panels": { "p": { "kind": "workspace", "title": "dev" } }, "sessions": [{ "id": "s", "name": "Recursion", "windows": [{ "id": "w", "root": { "panel": "p" } }] }] } }));
        w.model.apply(json!({ "t": "ws_state", "panel": "p", "ws": { "members": [{ "id": "a", "alias": "claude", "status": "idle" }], "messages": [] } }));
        (w.away, w.open, w.tabs) = (None, Some("p".into()), vec!["p".into()]);
        let mut fonts = cpui_test::fonts();
        fonts.ui.insert(0, cpui::FontSpec::Name("PingFang TC".into()));
        *FONTS.lock().unwrap() = fonts.clone();
        let theme = crate::look::theme(crate::look::palette("default-dark").unwrap());
        crate::look::LOW.store(true, std::sync::atomic::Ordering::Relaxed);
        Harness::with(Setup::new().size(1100, 700).scale(2.0).fonts(fonts).theme(theme), w)
    }

    /// Answers what boards ask, as the daemon does (crates/recursiond/src/canvas.rs).
    struct Kept {
        rev: u64,
        items: Value,
        png: String,
        read: usize,
    }

    impl Kept {
        fn new(rev: u64, items: Value) -> Kept {
            Kept { rev, items, png: String::new(), read: 0 }
        }

        fn answer(&mut self, h: &mut Harness<Window>) {
            let new: Vec<Value> = h.app.sent.borrow()[self.read..].to_vec();
            self.read += new.len();
            for m in new.iter().filter(|m| m["t"] == "canvas" && m["error"].is_null()) {
                let data = match &m["save"] {
                    Value::Null => json!({ "items": self.items, "rev": self.rev }),
                    s if s["rev"] != self.rev => json!({ "error": "Canvas changed elsewhere. Copy your JSON before reopening." }),
                    s => {
                        // What an agent draws comes after all there was, unchanged.
                        let (old, new) = (self.items.as_array().unwrap(), s["items"].as_array().unwrap());
                        assert!(m["ticket"].is_null() || new.len() > old.len() && new.starts_with(old), "{old:?} {new:?}");
                        (self.rev, self.items, self.png) = (self.rev + 1, s["items"].clone(), s["png"].as_str().unwrap().into());
                        json!({ "rev": self.rev })
                    }
                };
                h.app.model.apply(json!({ "t": "canvas", "request": m["request"], "data": data }));
            }
        }

        fn until(&mut self, h: &mut Harness<Window>, what: &str, f: &dyn Fn(&Kept, &Window) -> bool) {
            for _ in 0..1000 {
                h.frame();
                self.answer(h);
                if f(self, &h.app) {
                    return;
                }
                crate::sys::thread::sleep(Duration::from_millis(5));
            }
            panic!("{what}: rev {} {}", self.rev, self.items);
        }

        fn still(&mut self, h: &mut Harness<Window>) {
            self.until(h, "kept", &|_, w| w.sheets.values().all(|s| s.loaded && !s.busy() && s.now == s.kept && s.ask.is_none()));
        }

        fn many(&self) -> usize {
            self.items.as_array().unwrap().len()
        }
    }

    fn start() -> Value {
        json!([{ "id": "a", "kind": "box", "x": 0, "y": 0, "w": 160, "h": 80, "text": "開始", "color": "#2563eb" }])
    }

    fn open(kept: &mut Kept) -> Harness<Window> {
        let mut h = window();
        h.click(Role::Button, "白板");
        kept.still(&mut h);
        h.frame();
        h
    }

    fn sheet(h: &Harness<Window>) -> &Sheet {
        &h.app.sheets["p"]
    }

    /// Where a place of the board is in the window.
    fn on(h: &Harness<Window>, x: f64, y: f64) -> (f32, f32) {
        let (s, p) = (sheet(h), sheet(h).view.on((x, y)));
        (p.0 + s.origin.0, p.1 + s.origin.1)
    }

    fn drag(h: &mut Harness<Window>, from: (f32, f32), to: (f32, f32)) {
        h.press_at(from);
        h.move_to(((from.0 + to.0) / 2.0, (from.1 + to.1) / 2.0));
        h.move_to(to);
        h.release_at(to);
        h.frame();
    }

    /// The pictures are not in the repository.
    fn look_at(h: &Harness<Window>, name: &str) {
        if std::env::var_os("CPUI_UPDATE_SNAPSHOTS").is_some() {
            h.assert_snapshot(name);
        }
    }

    fn sent(h: &Harness<Window>, t: &str) -> Vec<Value> {
        h.app.sent.borrow().iter().filter(|m| m["t"] == t).cloned().collect()
    }

    fn shown(png: &str) -> cpui::Bitmap {
        cpui::Bitmap::from_png(&base64::engine::general_purpose::STANDARD.decode(png).unwrap()).unwrap()
    }

    #[test]
    fn it_is_drawn_on_taken_back_and_kept() {
        let mut kept = Kept::new(3, start());
        let mut h = open(&mut kept);
        assert_eq!((kept.rev, sheet(&h).items.len()), (3, 1));
        look_at(&h, "board");
        // A box by hand, from corner to corner; written in after a double click.
        h.click(Role::Button, "矩形");
        let from = on(&h, -100.0, 120.0);
        drag(&mut h, from, (from.0 + 125.0, from.1 + 75.0));
        assert_eq!(sheet(&h).mode, SELECT);
        kept.still(&mut h);
        assert_eq!((kept.rev, kept.many()), (4, 2));
        assert!(shown(&kept.png).size().0 > 400);
        h.click_at((from.0 + 40.0, from.1 + 40.0));
        h.click_at((from.0 + 40.0, from.1 + 40.0));
        h.advance(Duration::from_millis(400));
        h.type_text("登入");
        h.advance(Duration::from_millis(400));
        look_at(&h, "board-words");
        h.shortcut(Shortcut::command(Key::Enter));
        h.advance(Duration::from_millis(400));
        kept.still(&mut h);
        assert_eq!(kept.items[1]["text"], "登入");
        // A line from one's side to the other's.
        let (a, b) = (on(&h, 160.0, 40.0), sheet(&h).items[1].port(1));
        let b = on(&h, b.0, b.1);
        drag(&mut h, a, (b.0 + 3.0, b.1 + 3.0));
        kept.still(&mut h);
        assert_eq!((&kept.items[2]["kind"], &kept.items[2]["start"], &kept.items[2]["end"], &kept.items[2]["to"]), (&json!("link"), &json!(1), &json!(1), &kept.items[1]["id"]));
        h.click(Role::Button, "切換選取的箭頭，或設定下一條連線");
        assert!(sheet(&h).items[2].curve);
        // By the pen, more than one.
        h.click(Role::Button, "畫筆");
        for y in [440.0, 470.0] {
            h.press_at((600.0, y));
            (0..60).for_each(|i| drop(h.move_to((600.0 + i as f32 * 5.0, y + (i as f32 / 5.0).sin() * 10.0))));
            if y == 470.0 {
                look_at(&h, "board-pen");
            }
            h.release_at((900.0, y));
        }
        kept.still(&mut h);
        assert_eq!(kept.many(), 5);
        assert_eq!(kept.items[4]["points"].as_array().unwrap().len(), 62);
        // As it is on the sheet of its own, so it is after.
        h.key(Key::Escape);
        h.frame();
        assert_eq!(sheet(&h).mode, SELECT);
        look_at(&h, "board-drawn");
        // Back and forth, by the keys.
        h.shortcut(Shortcut::command('z'));
        h.shortcut(Shortcut::command('z'));
        kept.still(&mut h);
        assert_eq!(kept.many(), 3);
        h.shortcut(Shortcut::command('z').shift());
        kept.still(&mut h);
        assert_eq!(kept.many(), 4);
        // What a box goes, its line goes with it.
        h.click_at(on(&h, 80.0, 10.0));
        h.key(Key::Delete);
        kept.still(&mut h);
        assert_eq!((kept.many(), &kept.items[0]["text"]), (2, &json!("登入")));
        // Read again, it is the same to the letter.
        assert_eq!(scene::write(&scene::read(&kept.items).unwrap()), kept.items);
    }

    #[test]
    fn things_are_chosen_moved_sized_and_grouped() {
        let two = json!([{ "id": "a", "kind": "box", "x": 0, "y": 0, "w": 160, "h": 80, "text": "a", "color": "#2563eb", "mine": 1 }, { "id": "b", "kind": "box", "x": 300, "y": 0, "w": 160, "h": 80, "text": "b", "color": "#b5a6ff" }, { "id": "c", "kind": "line", "points": [{ "x": 0, "y": 200 }, { "x": 460, "y": 200.5 }], "color": "#b5a6ff" }]);
        let mut kept = Kept::new(0, two);
        let mut h = open(&mut kept);
        // All by a frame around them; a group moves as one, and what is kept of others stays.
        let (from, to) = (on(&h, -20.0, -30.0), on(&h, 480.0, 100.0));
        h.press_at(from);
        h.move_to(to);
        h.frame();
        look_at(&h, "board-frame");
        h.release_at(to);
        h.frame();
        assert_eq!(sheet(&h).chosen, ["a", "b"]);
        h.shortcut(Shortcut::command('g'));
        h.key(Key::Escape);
        let k = sheet(&h).view.k;
        let at = on(&h, 80.0, 12.0);
        drag(&mut h, at, (at.0 + 50.0, at.1 + 25.0));
        kept.still(&mut h);
        assert_eq!((kept.items[0]["x"].as_f64().unwrap() * k).round(), 50.0);
        assert_eq!(kept.items[1]["x"].as_f64().unwrap() - kept.items[0]["x"].as_f64().unwrap(), 300.0);
        assert_eq!(kept.items[2]["points"], json!([{ "x": 0, "y": 200 }, { "x": 460, "y": 200.5 }]));
        h.shortcut(Shortcut::command('g').shift());
        // One by its corner.
        let i = sheet(&h).items[1].clone();
        h.click_at(on(&h, i.x + 80.0, i.y + 12.0));
        assert_eq!(sheet(&h).chosen, ["b"]);
        let at = on(&h, i.x + i.w, i.y + i.h);
        drag(&mut h, at, (at.0 + 30.0, at.1 + 30.0));
        assert!(sheet(&h).items[1].w > i.w + 20.0 && sheet(&h).items[1].x == i.x);
        // The wheel looks closer, the hand moves it all, and that is no change to keep.
        kept.still(&mut h);
        let rev = kept.rev;
        h.scroll_at((700.0, 300.0), 0.0, -120.0);
        h.frame();
        assert!(sheet(&h).view.k > k);
        h.click(Role::Button, "平移");
        let v = sheet(&h).view;
        drag(&mut h, (700.0, 300.0), (640.0, 280.0));
        assert_eq!((sheet(&h).view.x - v.x, sheet(&h).view.y - v.y), (-60.0, -20.0));
        kept.still(&mut h);
        assert_eq!(kept.rev, rev);
        // Its words, in a line of its own.
        h.key(Key::Escape);
        h.click(Role::Button, "顯示全部");
        h.frame();
        let at = on(&h, 100.0, 200.0);
        h.click_at(at);
        h.key(Key::Enter);
        h.advance(Duration::from_millis(400));
        h.type_text("線");
        h.click(Role::Button, "套用");
        h.advance(Duration::from_millis(400));
        kept.still(&mut h);
        assert_eq!(kept.items[2]["text"], "線");
        look_at(&h, "board-chosen");
    }

    #[test]
    fn it_is_sent_drawn_on_by_agents_and_never_lost() {
        let mut kept = Kept::new(3, start());
        let mut h = open(&mut kept);
        h.click(Role::Button, "送出白板 · everyone（1 位）");
        h.frame();
        assert_eq!(sent(&h, "ws_send"), [json!({ "t": "ws_send", "panel": "p", "text": "請用 canvas_read 查看這個聊天目前的白板。" })]);
        h.click(Role::Button, "輸出 PNG 到輸入框");
        kept.until(&mut h, "a picture", &|_, w| w.sent.borrow().iter().any(|m| m["t"] == "image_paste"));
        assert!(shown(sent(&h, "image_paste")[0]["data"].as_str().unwrap()).size().0 > 300);
        // An agent's drawing: kept with its ticket, then shown.
        let draw = |rev: u64, ticket: &str, items: Value| json!({ "t": "canvas_draw", "ticket": ticket, "panel": "p", "rev": rev, "alias": "claude", "items": items });
        let two = json!([{ "id": 1, "kind": "box", "x": 0, "y": 0, "w": 160, "h": 80, "text": "Agent", "color": "#16a34a" }, { "id": 2, "kind": "box", "x": 300.123456, "y": 0 }, { "id": 3, "kind": "link", "from": 1, "to": 2, "text": "接著" }, { "id": 4, "kind": "pen", "points": [[0, 100], [50, 120], [90, 100]] }]);
        h.app.model.apply(draw(3, "t1", two));
        kept.until(&mut h, "drawn on", &|k, w| k.rev == 4 && w.sheets["p"].items.len() == 5);
        assert_eq!((kept.many(), &kept.items[1]["y"]), (5, &json!(152)));
        kept.still(&mut h);
        h.frame();
        look_at(&h, "board-agent");
        // From an older board, or not to be read: refused.
        for (rev, ticket, items) in [(3, "t2", json!([])), (4, "t3", json!([{ "id": 1, "kind": "box" }]))] {
            h.app.model.apply(draw(rev, ticket, items));
            h.frame();
            h.frame();
            assert!(sent(&h, "canvas").iter().any(|m| m["ticket"] == ticket && m["error"].is_string()));
        }
        // Changed elsewhere, a box moved and one more made: that stays, with what is drawn here.
        kept.rev += 5;
        kept.items[0]["x"] = json!(-20);
        kept.items.as_array_mut().unwrap().push(json!({ "id": "z", "kind": "box", "x": 0, "y": 900, "w": 160, "h": 80, "text": "別處", "color": "#16a34a" }));
        h.click(Role::Button, "直線");
        drag(&mut h, (400.0, 300.0), (450.0, 340.0));
        kept.still(&mut h);
        assert_eq!((kept.rev, kept.many(), &kept.items[0]["x"]), (10, 7, &json!(-20)));
        assert!(kept.items.as_array().unwrap().iter().any(|i| i["id"] == "z"));
        // Shut right after a line: let go of only once that is kept.
        h.click(Role::Button, "直線");
        drag(&mut h, (400.0, 340.0), (450.0, 380.0));
        h.click(Role::Button, "關閉白板");
        kept.until(&mut h, "gone", &|_, w| w.sheets.is_empty());
        assert_eq!((kept.rev, kept.many()), (11, 8));
        // Opened again, it is what is kept; emptied, it has no picture.
        h.click(Role::Button, "白板");
        kept.still(&mut h);
        assert_eq!(sheet(&h).items.len(), 8);
        h.click(Role::Button, "清空畫布");
        kept.still(&mut h);
        assert_eq!((kept.many(), kept.png.as_str()), (0, ""));
        h.advance(Duration::from_millis(400));
    }

    #[test]
    fn a_template_is_put_beside_what_there_is() {
        let mut kept = Kept::new(3, start());
        let mut h = open(&mut kept);
        let mut many = 1;
        for (i, (name, make)) in templates().into_iter().enumerate() {
            let all = make();
            // The daemon takes them, and any other window can read them.
            let new: Items = all.iter().cloned().map(Arc::new).collect();
            assert_eq!(scene::read(&scene::write(&new)).unwrap().len(), all.len(), "{name}");
            h.click(Role::Button, "範本");
            h.advance(Duration::from_millis(400));
            if i == 0 {
                look_at(&h, "board-templates");
            }
            let was = scene::bounds(&sheet(&h).items).unwrap();
            h.click(Role::Button, name);
            h.advance(Duration::from_millis(400));
            assert!(h.find(Role::Button, "時程").is_none(), "shut");
            let s = sheet(&h);
            assert_eq!(s.items.len(), many + all.len(), "{name}");
            assert!(scene::bounds(&s.items[many..]).unwrap().x > was.r && s.items[0].id == "a", "{name}");
            many += all.len();
            kept.still(&mut h);
            assert_eq!(kept.many(), many);
        }
        // Taken back like anything else; each on an empty board.
        h.click(Role::Button, "復原（Ctrl+Z）");
        assert_eq!(sheet(&h).items.len(), many - quarters().len());
        for (i, (name, _)) in templates().into_iter().enumerate() {
            h.click(Role::Button, "清空畫布");
            h.click(Role::Button, "範本");
            h.advance(Duration::from_millis(400));
            h.click(Role::Button, name);
            h.advance(Duration::from_secs(4));
            look_at(&h, &format!("board-template-{i}"));
        }
        kept.still(&mut h);
    }

    #[test]
    fn a_window_closed_at_once_loses_no_line() {
        let home = crate::sys::temp_dir().join(format!("cpui-board-{}", crate::sys::id()));
        crate::sys::fs::create_dir_all(&home).unwrap();
        let mut kept = Kept::new(3, start());
        let mut h = open(&mut kept);
        let line = |h: &mut Harness<Window>, y: f32| {
            h.click(Role::Button, "直線");
            drag(h, (400.0, y), (450.0, y + 40.0));
        };
        h.app.boards_at = home.clone();
        // The daemon answers: gone once it has it.
        line(&mut h, 300.0);
        assert!(!h.app.boards_rest(), "not yet kept");
        h.app.closing = true;
        h.frame();
        assert!(h.app.closing, "waits");
        kept.until(&mut h, "kept", &|k, _| k.many() == 2);
        h.frame();
        h.app.closing = false;
        assert!(h.app.boards_rest() && !unkept(&home, "p").exists());
        // It doesn't: from the file, with what was drawn elsewhere meanwhile.
        line(&mut h, 360.0);
        h.app.away = Some("gone".into());
        h.app.leaving = None;
        assert!(h.app.boards_rest() && unkept(&home, "p").exists());
        kept.rev += 1;
        kept.items.as_array_mut().unwrap().push(json!({ "id": "z", "kind": "box", "x": 0, "y": 900, "w": 160, "h": 80, "text": "別處", "color": "#16a34a" }));
        let mut h = window();
        kept.read = 0;
        h.app.boards_at = home.clone();
        h.app.boards_left();
        kept.until(&mut h, "kept, unopened", &|k, w| k.many() == 4 && w.sheets.is_empty());
        assert!(!unkept(&home, "p").exists());
        crate::sys::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn two_boards_of_one_are_put_together() {
        let b = |id: &str, x: i32, text: &str| json!({ "id": id, "kind": "box", "x": x, "y": 0, "w": 160, "h": 80, "text": text, "color": "#2563eb" });
        let read = |v: Vec<Value>| scene::read(&json!(v)).unwrap();
        let base = read(vec![b("a", 0, "a"), b("b", 0, "b"), b("c", 0, "c"), b("d", 0, "d"), b("e", 0, "e")]);
        let link = json!({ "id": "l", "kind": "link", "from": "a", "to": "e", "color": "#2563eb" });
        // Here: a moved, b and e taken away, c written on, one new. There: b moved, c written on, d
        // taken away, a line to e.
        let mine = read(vec![b("a", 9, "a"), b("c", 0, "mine"), b("d", 0, "d"), b("n", 0, "n")]);
        let theirs = read(vec![b("a", 0, "a"), b("b", 9, "b"), b("c", 0, "theirs"), b("e", 0, "e"), link]);
        let all = scene::merge(&base, &mine, &theirs, || "copy".into());
        let all: Vec<_> = all.iter().map(|i| (i.id.as_str(), i.x as i32, i.words())).collect();
        assert_eq!(all, [("a", 9, "a"), ("b", 9, "b"), ("c", 0, "theirs"), ("l", 0, ""), ("n", 0, "n"), ("copy", 24, "mine"), ("e", 0, "e")]);
    }

    #[test]
    fn its_card_is_moved_sized_and_made_whole() {
        let mut kept = Kept::new(3, start());
        let mut h = open(&mut kept);
        let at = h.get(Role::Image, "拖動白板").rect();
        h.drag_at((at.x + 100.0, at.y + 8.0), (at.x + 60.0, at.y + 38.0));
        assert_eq!(h.app.prefs.boards["p"], [268.0, 70.0, 760.0, 480.0]);
        h.drag_at((1024.0, 546.0), (904.0, 486.0));
        assert_eq!(h.app.prefs.boards["p"], [268.0, 70.0, 640.0, 420.0]);
        h.double_click(Role::Image, "拖動白板");
        h.frame();
        h.frame();
        assert_eq!(sheet(&h).size.0, 1100.0);
        look_at(&h, "board-full");
        h.click(Role::Button, "縮回");
        assert!(!h.app.board_full);
        h.click(Role::Button, "全螢幕");
        h.frame();
        h.key(Key::Escape);
        assert!(!h.app.board_full);
        // One that isn't answered says so, and is asked again.
        h.app.sheets.get_mut("p").unwrap().ask = Some(("x".into(), Ask::Again, Instant::now() - LATE));
        h.frame();
        assert!(sheet(&h).error);
    }

    #[test]
    fn a_drawing_is_asked_of_one_agent_with_the_board_open() {
        let mut h = window();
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

    #[test]
    #[ignore = "measures"]
    fn how_fast_a_pen_is() {
        let strokes = |n: usize| -> Value { (0..n).map(|i| json!({ "id": format!("s{i}"), "kind": "pen", "color": "#b5a6ff", "points": (0..200).map(|j| json!({ "x": j * 3, "y": (i * 7 % 300) as f64 + (j as f64 / 9.0).sin() * 20.0 })).collect::<Vec<_>>() })).collect() };
        for n in [0, 20, 200] {
            let mut kept = Kept::new(1, strokes(n));
            let mut h = open(&mut kept);
            h.click(Role::Button, "畫筆");
            h.press_at((400.0, 300.0));
            let mut all = vec![];
            for i in 0..240 {
                let t = Instant::now();
                h.move_to((400.0 + i as f32 * 1.6, 300.0 + (i as f32 / 12.0).sin() * 60.0));
                all.push(t.elapsed().as_secs_f64() * 1000.0);
            }
            h.release_at((784.0, 300.0));
            eprintln!("   first {:.1?}", &all[..4]);
            all.sort_by(f64::total_cmp);
            kept.still(&mut h);
            let t = Instant::now();
            (0..50).for_each(|_| drop(h.frame()));
            let idle = t.elapsed().as_secs_f64() * 20.0;
            let t = Instant::now();
            h.click(Role::Button, "平移");
            h.press_at((400.0, 300.0));
            (0..50).for_each(|i| drop(h.move_to((400.0 + i as f32, 300.0))));
            let pan = t.elapsed().as_secs_f64() * 20.0;
            h.release_at((450.0, 300.0));
            eprintln!("   nothing new {idle:.1} ms, all moved {pan:.1} ms");
            let t = Instant::now();
            let png = picture(h.app.sheets["p"].items.clone(), false).unwrap().len();
            eprintln!("{n} lines: a move {:.1} ms, worst {:.1}; its picture {:.0} ms, {} KB", all[120], all[239], t.elapsed().as_secs_f64() * 1000.0, png / 1024);
        }
    }

    /// Drawn on by hand and by an agent, with a daemon of its own (and a stand-in for the agent).
    #[test]
    #[ignore = "needs a daemon"]
    fn boards_for_real() {
        let home = std::env::var("JOIN").unwrap();
        assert!(home.contains("scratch"), "never one in use");
        let p = std::env::var("PANEL").unwrap();
        let fonts = cpui_test::fonts();
        *FONTS.lock().unwrap() = fonts.clone();
        let theme = crate::look::theme(crate::look::palette("default-dark").unwrap());
        let mut h = Harness::with(Setup::new().size(1100, 700).scale(2.0).fonts(fonts).theme(theme), Window::new(home.clone().into(), true));
        let kept = || -> Value { crate::sys::fs::read_dir(std::path::Path::new(&home).join("canvases")).into_iter().flatten().flatten().find_map(|f| serde_json::from_slice(&crate::sys::fs::read(f.path()).ok()?).ok()).unwrap_or_default() };
        fn until(h: &mut Harness<Window>, what: &str, is: &dyn Fn(&Window) -> bool) {
            let since = Instant::now();
            while !is(&h.app) {
                assert!(since.elapsed() < Duration::from_secs(15), "never: {what}");
                h.frame();
                crate::sys::thread::sleep(Duration::from_millis(5));
            }
        }
        until(&mut h, "projects", &|w| w.open.is_some());
        h.app.open(&p);
        until(&mut h, "chat open", &|w| w.model.chats.contains_key(&p));
        h.app.boards.insert(p.clone());
        until(&mut h, "board", &|w| w.sheets.get(&p).is_some_and(|s| s.loaded && s.fitted));
        h.frame();
        h.click(Role::Button, "矩形");
        drag(&mut h, (400.0, 350.0), (480.0, 420.0));
        until(&mut h, "kept", &|_| kept()["items"].as_array().is_some_and(|i| i.len() == 1));
        let spell = crate::model::Spell { name: "draw".into(), ..Default::default() };
        h.app.drafts.insert(p.clone(), crate::view::Draft { text: "登入流程".into(), spells: vec![spell], ..Default::default() });
        h.frame();
        h.click(Role::Button, "送出");
        until(&mut h, "drawn on", &|w| w.model.chats[&p].messages.iter().any(|m| m.text.contains("DREW")));
        let said = h.app.model.chats[&p].messages.iter().find(|m| m.text.contains("DREW")).unwrap().text.clone();
        assert!(said.contains("Saved 3 editable objects"), "{said}");
        assert_eq!(kept()["items"].as_array().unwrap().len(), 4);
        until(&mut h, "seen", &|w| w.sheets[&p].items.len() == 4 && w.sheets[&p].ask.is_none());
        h.advance(Duration::from_millis(400));
        look_at(&h, "board-real");
        if let Ok(to) = std::env::var("PNG") {
            crate::sys::fs::write(to, base64::engine::general_purpose::STANDARD.decode(kept()["png"].as_str().unwrap_or_default()).unwrap()).unwrap();
        }
    }
}
