//! What is on a whiteboard, and how it is drawn: in the window, and into the picture agents look at.
//! Kept as the app keeps it, so either can open what the other drew.

use cpui::{Color, FillRule, Font, FontKind, FontWeight, LineCap, LineJoin, Painter, Path, Rect, StrokeStyle};
use serde_json::{json, Map, Value};
use std::collections::HashSet;
use std::sync::Arc;

pub type At = (f64, f64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Box,
    Link,
    Line,
    Pen,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub id: String,
    pub kind: Kind,
    pub color: String,
    pub text: Option<String>,
    pub group: Option<String>,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub points: Vec<At>,
    pub from: String,
    pub to: String,
    /// Which side of a box it is on: top, right, bottom, left; none: the nearest.
    pub start: Option<u8>,
    pub end: Option<u8>,
    pub curve: bool,
    /// As it came, where what is known of it here says it otherwise: what an agent draws is only
    /// taken if all there was before is sent back unchanged.
    pub came: Option<Box<str>>,
}

pub type Items = Vec<Arc<Item>>;

/// Two places after the point are finer than any screen.
pub fn round((x, y): At) -> At {
    ((x * 100.0).round() / 100.0, (y * 100.0).round() / 100.0)
}

fn num(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < 1e15 { json!(n as i64) } else { json!(n) }
}

fn at(v: &Value) -> Option<At> {
    Some((v["x"].as_f64()?, v["y"].as_f64()?))
}

impl Item {
    pub fn new(id: String, kind: Kind, color: String) -> Item {
        let text = (kind == Kind::Box).then(String::new);
        Item { id, kind, color, text, group: None, x: 0.0, y: 0.0, w: 0.0, h: 0.0, points: vec![], from: String::new(), to: String::new(), start: None, end: None, curve: false, came: None }
    }

    fn read(v: &Value) -> Option<Item> {
        let text = |k: &str| v[k].as_str().map(str::to_string);
        let kind = match v["kind"].as_str()? {
            "box" => Kind::Box,
            "link" => Kind::Link,
            "line" => Kind::Line,
            "pen" => Kind::Pen,
            _ => return None,
        };
        let color = text("color").filter(|c| c.len() == 7 && c.starts_with('#') && c[1..].bytes().all(|b| b.is_ascii_hexdigit()))?;
        let mut i = Item::new(text("id").filter(|i| !i.is_empty())?, kind, color);
        if !v["text"].is_null() {
            i.text = Some(text("text")?);
        }
        i.group = text("group");
        match kind {
            Kind::Box => {
                ((i.x, i.y), i.w, i.h) = (at(v)?, v["w"].as_f64()?, v["h"].as_f64()?);
                if i.w < 30.0 || i.h < 20.0 || !v["text"].is_string() {
                    return None;
                }
            }
            Kind::Line | Kind::Pen => {
                i.points = v["points"].as_array()?.iter().map(at).collect::<Option<_>>()?;
                if i.points.len() < 2 {
                    return None;
                }
            }
            Kind::Link => {
                (i.from, i.to, i.curve) = (text("from")?, text("to")?, v["curve"] == true);
                for (k, side) in [("start", &mut i.start), ("end", &mut i.end)] {
                    if !v[k].is_null() {
                        *side = Some(v[k].as_u64().filter(|s| *s < 4)? as u8);
                    }
                }
            }
        }
        if i.said() != *v {
            i.came = Some(v.to_string().into());
        }
        Some(i)
    }

    /// Changed: it is no longer what came.
    pub fn touch(self: &mut Arc<Item>) -> &mut Item {
        let i = Arc::make_mut(self);
        i.came = None;
        i
    }

    fn said(&self) -> Value {
        let mut m = Map::new();
        let kind = match self.kind {
            Kind::Box => "box",
            Kind::Link => "link",
            Kind::Line => "line",
            Kind::Pen => "pen",
        };
        m.insert("id".into(), json!(self.id));
        m.insert("kind".into(), json!(kind));
        m.insert("color".into(), json!(self.color));
        for (k, v) in [("text", &self.text), ("group", &self.group)] {
            if let Some(v) = v {
                m.insert(k.into(), json!(v));
            }
        }
        match self.kind {
            Kind::Box => {
                for (k, v) in [("x", self.x), ("y", self.y), ("w", self.w), ("h", self.h)] {
                    m.insert(k.into(), num(v));
                }
            }
            Kind::Link => {
                m.insert("from".into(), json!(self.from));
                m.insert("to".into(), json!(self.to));
                m.insert("curve".into(), json!(self.curve));
                for (k, v) in [("start", self.start), ("end", self.end)] {
                    if let Some(v) = v {
                        m.insert(k.into(), json!(v));
                    }
                }
            }
            Kind::Line | Kind::Pen => {
                m.insert("points".into(), self.points.iter().map(|p| json!({ "x": num(p.0), "y": num(p.1) })).collect());
            }
        }
        Value::Object(m)
    }

    pub fn words(&self) -> &str {
        self.text.as_deref().unwrap_or_default()
    }

    fn rect(&self) -> Bounds {
        Bounds { x: self.x, y: self.y, r: self.x + self.w, b: self.y + self.h }
    }

    fn center(&self) -> At {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }

    pub fn port(&self, side: u8) -> At {
        let (x, y) = SIDES[side as usize & 3];
        (self.x + self.w * (x + 1.0) / 2.0, self.y + self.h * (y + 1.0) / 2.0)
    }

    /// Where a line from its middle to `p` leaves it.
    fn edge(&self, p: At) -> At {
        let c = self.center();
        let (dx, dy) = (p.0 - c.0, p.1 - c.1);
        let k = (dx.abs() * 2.0 / self.w).max(dy.abs() * 2.0 / self.h);
        let k = if k == 0.0 { 1.0 } else { k };
        (c.0 + dx / k, c.1 + dy / k)
    }
}

const SIDES: [At; 4] = [(0.0, -1.0), (1.0, 0.0), (0.0, 1.0), (-1.0, 0.0)];

pub fn get<'a>(items: &'a [Arc<Item>], id: &str) -> Option<&'a Arc<Item>> {
    items.iter().find(|i| i.id == id)
}

/// Things of a board; none if any of them isn't right.
pub fn read(v: &Value) -> Option<Items> {
    let all = v.as_array().filter(|a| a.len() <= 3000)?.iter().map(|v| Item::read(v).map(Arc::new)).collect::<Option<Items>>()?;
    let ids: HashSet<&str> = all.iter().map(|i| i.id.as_str()).collect();
    let boxes: HashSet<&str> = all.iter().filter(|i| i.kind == Kind::Box).map(|i| i.id.as_str()).collect();
    let right = ids.len() == all.len() && all.iter().all(|i| i.kind != Kind::Link || i.from != i.to && boxes.contains(i.from.as_str()) && boxes.contains(i.to.as_str()));
    right.then_some(all)
}

pub fn write(items: &[Arc<Item>]) -> Value {
    items.iter().map(|i| i.came.as_deref().and_then(|c| serde_json::from_str(c).ok()).unwrap_or_else(|| i.said())).collect()
}

/// Two boards that both came of `base`, as one: what either added, changed or took away. A thing both
/// changed is there as each has it, `mine` as one of its own beside it.
pub fn merge(base: &[Arc<Item>], mine: &[Arc<Item>], theirs: &[Arc<Item>], mut id: impl FnMut() -> String) -> Items {
    fn by(items: &[Arc<Item>]) -> std::collections::HashMap<&str, (&Arc<Item>, Value)> {
        items.iter().map(|i| (i.id.as_str(), (i, write(std::slice::from_ref(i))))).collect()
    }
    let (was, here, there) = (by(base), by(mine), by(theirs));
    let mut out = Items::new();
    let mut both = Items::new();
    for t in theirs {
        let k = t.id.as_str();
        let (b, new) = (was.get(k).map(|b| &b.1), &there[k].1);
        match here.get(k) {
            Some((_, m)) if m == new || Some(m) == b => out.push(t.clone()),
            Some((m, _)) if Some(new) == b => out.push((*m).clone()),
            Some((m, _)) => {
                out.push(t.clone());
                let mut m = (*m).clone();
                let i = m.touch();
                i.id = id();
                if i.kind == Kind::Box {
                    (i.x, i.y) = (i.x + 24.0, i.y + 24.0);
                }
                i.points.iter_mut().for_each(|p| *p = (p.0 + 24.0, p.1 + 24.0));
                both.push(m);
            }
            None if Some(new) == b => {}
            None => out.push(t.clone()),
        }
    }
    out.extend(mine.iter().filter(|m| !there.contains_key(m.id.as_str()) && was.get(m.id.as_str()).map(|b| &b.1) != Some(&here[m.id.as_str()].1)).cloned());
    out.extend(both);
    // A line one drew to a box the other took away keeps the box.
    let mut has: HashSet<String> = out.iter().map(|i| i.id.clone()).collect();
    for end in out.iter().filter(|i| i.kind == Kind::Link).flat_map(|i| [i.from.clone(), i.to.clone()]).collect::<Vec<_>>() {
        if has.insert(end.clone()) {
            out.extend([&there, &here, &was].iter().find_map(|m| m.get(end.as_str())).map(|b| b.0.clone()));
        }
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bounds {
    pub x: f64,
    pub y: f64,
    pub r: f64,
    pub b: f64,
}

impl Bounds {
    pub fn of(points: impl IntoIterator<Item = At>) -> Option<Bounds> {
        points.into_iter().fold(None, |b, (x, y)| {
            let b = b.unwrap_or(Bounds { x, y, r: x, b: y });
            Some(Bounds { x: b.x.min(x), y: b.y.min(y), r: b.r.max(x), b: b.b.max(y) })
        })
    }

    pub fn grown(self, by: f64) -> Bounds {
        Bounds { x: self.x - by, y: self.y - by, r: self.r + by, b: self.b + by }
    }

    pub fn has(&self, p: At) -> bool {
        (self.x..=self.r).contains(&p.0) && (self.y..=self.b).contains(&p.1)
    }

    pub fn holds(&self, b: &Bounds) -> bool {
        b.x >= self.x && b.y >= self.y && b.r <= self.r && b.b <= self.b
    }
}

/// Around boxes and lines; what joins boxes has no place of its own.
pub fn bounds<'a>(items: impl IntoIterator<Item = &'a Arc<Item>>) -> Option<Bounds> {
    Bounds::of(items.into_iter().flat_map(|i| {
        let r = i.rect();
        let corners = if i.kind == Kind::Box { vec![(r.x, r.y), (r.r, r.b)] } else { vec![] };
        corners.into_iter().chain(i.points.iter().copied())
    }))
}

/// How a line from box to box runs: along these points, a curve by its two handles.
pub struct Route {
    pub points: Vec<At>,
    bend: Option<(At, At)>,
}

/// linkPath in the editor.
pub fn route(a: At, b: At, start: Option<u8>, end: Option<u8>, bent: bool) -> Route {
    if !bent {
        return Route { points: vec![a, b], bend: None };
    }
    let far = (b.0 - a.0).hypot(b.1 - a.1);
    let len = (far * 0.43).clamp(35.0, 180.0);
    let sign = |n: f64| if n == 0.0 { 0.0 } else { n.signum() };
    let handle = |p: At, q: At, side: Option<u8>| {
        let (dx, mut dy) = side.map_or((sign(q.0 - p.0), 0.0), |s| SIDES[s as usize & 3]);
        if dx == 0.0 && dy == 0.0 {
            dy = sign(q.1 - p.1);
        }
        (p.0 + dx * len, p.1 + dy * len)
    };
    let (mut u, mut v) = (handle(a, b, start), handle(b, a, end));
    let along = |h: At, p: At| ((h.0 - p.0) * (b.1 - a.1) - (h.1 - p.1) * (b.0 - a.0)).abs() < 0.01;
    if along(u, a) && along(v, b) {
        let off = (far * 0.24).min(64.0);
        if (a.0 - b.0).abs() > (a.1 - b.1).abs() {
            (u.1, v.1) = (u.1 - off, v.1 - off);
        } else {
            (u.0, v.0) = (u.0 + off, v.0 + off);
        }
    }
    let points = (0..=24)
        .map(|i| {
            let t = i as f64 / 24.0;
            let s = 1.0 - t;
            let k = [s * s * s, 3.0 * s * s * t, 3.0 * s * t * t, t * t * t];
            (k[0] * a.0 + k[1] * u.0 + k[2] * v.0 + k[3] * b.0, k[0] * a.1 + k[1] * u.1 + k[2] * v.1 + k[3] * b.1)
        })
        .collect();
    Route { points, bend: Some((u, v)) }
}

pub fn link(items: &[Arc<Item>], i: &Item) -> Option<Route> {
    let (a, b) = (get(items, &i.from)?, get(items, &i.to)?);
    let from = i.start.map_or_else(|| a.edge(b.center()), |s| a.port(s));
    let to = i.end.map_or_else(|| b.edge(a.center()), |s| b.port(s));
    Some(route(from, to, i.start, i.end, i.curve))
}

/// How far `p` is from a line.
pub fn away(points: &[At], p: At) -> f64 {
    points.windows(2).fold(f64::INFINITY, |d, w| {
        let ((ax, ay), (bx, by)) = (w[0], w[1]);
        let (dx, dy) = (bx - ax, by - ay);
        let l = dx * dx + dy * dy;
        let t = if l == 0.0 { 0.0 } else { (((p.0 - ax) * dx + (p.1 - ay) * dy) / l).clamp(0.0, 1.0) };
        d.min((p.0 - ax - t * dx).hypot(p.1 - ay - t * dy))
    })
}

/// How long a line is, and where its middle is.
fn middle(points: &[At]) -> (f64, At) {
    let step = |w: &[At]| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1);
    let all: f64 = points.windows(2).map(step).sum();
    let mut left = all / 2.0;
    for w in points.windows(2) {
        let l = step(w);
        if l >= left && l > 0.0 {
            let t = left / l;
            return (all, (w[0].0 + (w[1].0 - w[0].0) * t, w[0].1 + (w[1].1 - w[0].1) * t));
        }
        left -= l;
    }
    (all, points[0])
}

/// How wide words are, near enough, in heights of their own.
fn wide(line: &str) -> f64 {
    line.chars().map(|c| if c as u32 > 255 { 1.0 } else { 0.62 }).sum()
}

/// A label's middle, its lines' width as `measured`, and how much smaller it is drawn to fit.
pub fn label(items: &[Arc<Item>], i: &Item, measured: Option<f64>) -> Option<(At, f64, f64, f64)> {
    if i.words().is_empty() || !matches!(i.kind, Kind::Line | Kind::Link) {
        return None;
    }
    let (long, mid) = if i.kind == Kind::Link { middle(&link(items, i)?.points) } else { middle(&i.points) };
    let w = measured.unwrap_or_else(|| i.words().split('\n').map(wide).fold(0.0, f64::max) * 14.0);
    let k = (long * 0.76).max(55.0) / (w + 14.0);
    Some((mid, w + 14.0, i.words().split('\n').count() as f64 * 19.0 + 6.0, k.min(1.0)))
}

/// Around all there is to see, for the picture of it.
pub fn extent(items: &[Arc<Item>]) -> Option<Bounds> {
    let mut all = Vec::new();
    for i in items {
        match i.kind {
            Kind::Box => all.extend([(i.x, i.y), (i.x + i.w, i.y + i.h + 4.0)]),
            Kind::Link => all.extend(link(items, i).into_iter().flat_map(|r| r.points)),
            _ => all.extend(&i.points),
        }
        if let Some(((x, y), w, h, k)) = label(items, i, None) {
            all.extend([(x - w * k / 2.0, y - h * k / 2.0), (x + w * k / 2.0, y + h * k / 2.0)]);
        }
    }
    Bounds::of(all)
}

pub const INKS: [&str; 5] = ["#b5a6ff", "#c3cbd8", "#70d6ba", "#ffb187", "#82c5ff"];
const LIGHT: [&str; 5] = ["#6444c6", "#3d4859", "#08745e", "#ab4b19", "#1267b4"];

/// An ink as it is on this ground: the board's own have one for each; another's is moved toward
/// white or black until it can be seen. What is kept stays (`tone` in the editor).
pub fn tone(c: &str, light: bool) -> Color {
    let hex = |c: &str| u32::from_str_radix(c.get(1..).unwrap_or(""), 16).unwrap_or(0x9087ed);
    if let Some(i) = INKS.iter().position(|k| *k == c) {
        return Color::hex(hex(if light { LIGHT[i] } else { c }));
    }
    let n = hex(c);
    if LIGHT.contains(&c) {
        return Color::hex(n);
    }
    let lum = |v: [f64; 3]| {
        let f = |n: f64| if n / 255.0 <= 0.04045 { n / 255.0 / 12.92 } else { ((n / 255.0 + 0.055) / 1.055).powf(2.4) };
        0.2126 * f(v[0]) + 0.7152 * f(v[1]) + 0.0722 * f(v[2])
    };
    let split = |n: u32| [(n >> 16 & 255) as f64, (n >> 8 & 255) as f64, (n & 255) as f64];
    let (back, mut v) = (lum(split(if light { 0xffffff } else { 0x242529 })), split(n));
    for _ in 0..20 {
        let l = lum(v);
        if (l.max(back) + 0.05) / (l.min(back) + 0.05) >= 3.0 {
            break;
        }
        v = v.map(|n| (n + (if light { 0.0 } else { 255.0 } - n) * 0.12).round());
    }
    Color::hex((v[0] as u32) << 16 | (v[1] as u32) << 8 | v[2] as u32)
}

/// The ground boards are on.
pub fn paper(light: bool) -> Color {
    Color::hex(if light { 0xfcfcff } else { 0x1e1f21 })
}

fn inside(light: bool) -> Color {
    Color::hex(if light { 0xffffff } else { 0x242529 })
}

/// From the board's own places to those on the screen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    pub k: f64,
    pub x: f64,
    pub y: f64,
}

impl View {
    pub fn on(&self, p: At) -> (f32, f32) {
        ((p.0 * self.k + self.x) as f32, (p.1 * self.k + self.y) as f32)
    }

    pub fn off(&self, p: (f32, f32)) -> At {
        ((p.0 as f64 - self.x) / self.k, (p.1 as f64 - self.y) / self.k)
    }

    pub fn moved(self, dx: f64, dy: f64) -> View {
        View { x: self.x - dx, y: self.y - dy, ..self }
    }
}

/// What is chosen, and what the hand is over.
#[derive(Default)]
pub struct Marks {
    pub chosen: HashSet<String>,
    /// A box a line would end at, and the side.
    pub to: Option<(String, Option<u8>)>,
    /// Boxes show the points to draw lines from: all, or only those big enough or chosen.
    pub ports: Option<bool>,
    /// A frame around these, with its ground.
    pub frame: Option<Bounds>,
}

pub fn dots(p: &mut Painter<'_>, v: &View, light: bool) {
    let ink = Color::hex(if light { 0xdbdce4 } else { 0x393b40 });
    let mut gap = 22.0 * v.k;
    // From afar every other one: thousands of them are but a grey ground.
    while gap < 14.0 {
        gap *= 2.0;
    }
    let (w, h) = p.size();
    let from = |o: f64| o.rem_euclid(gap) - gap;
    let mut y = from(v.y);
    while y < h as f64 + 1.0 {
        let mut x = from(v.x);
        while x < w as f64 + 1.0 {
            p.rounded(Rect::new(x as f32 - 0.85, y as f32 - 0.85, 1.7, 1.7), 0.85, ink);
            x += gap;
        }
        y += gap;
    }
}

fn stroke(p: &mut Painter<'_>, path: &Path, w: f32, color: Color) {
    p.stroke_path(path, StrokeStyle::new(w).cap(LineCap::Round).join(LineJoin::Round), color);
}

/// A line's places on the screen, those too near one another to tell apart left out.
fn places(points: &[At], v: &View) -> Vec<(f32, f32)> {
    let mut all = vec![v.on(points[0])];
    for q in &points[1..points.len() - 1] {
        let (q, last) = (v.on(*q), all[all.len() - 1]);
        if (q.0 - last.0).hypot(q.1 - last.1) > 0.7 {
            all.push(q);
        }
    }
    all.push(v.on(points[points.len() - 1]));
    all
}

fn trace(points: &[At], v: &View) -> Path {
    let mut path = Path::default();
    for (i, q) in points.iter().enumerate() {
        let q = v.on(*q);
        if i == 0 { path.move_to(q.0, q.1) } else { path.line_to(q.0, q.1) };
    }
    path
}

/// The stretches `of` a line a hand drew, which has no corners: it goes through their middles, each
/// place a handle.
fn part(all: &[(f32, f32)], of: std::ops::Range<usize>) -> Path {
    let mid = |i: usize| ((all[i - 1].0 + all[i].0) / 2.0, (all[i - 1].1 + all[i].1) / 2.0);
    let mut path = Path::default();
    let from = if of.start < 2 { all[0] } else { mid(of.start - 1) };
    path.move_to(from.0, from.1);
    for i in of {
        let (c, to) = (all[i - 1], if i + 1 == all.len() { all[i] } else { mid(i) });
        path.quad_to(c.0, c.1, to.0, to.1);
    }
    path
}

/// How many stretches of a line being drawn are drawn anew with each move of the hand.
const PART: usize = 16;

/// How wide a pen's line is.
pub const PEN: f32 = 2.7;

/// A line being drawn, in parts with their places: all but the last stay as they are.
pub fn parts(points: &[At], v: &View, wide: f32) -> Vec<(Rect, Vec<(f32, f32)>, std::ops::Range<usize>)> {
    let all = places(points, v);
    let room = wide * v.k as f32 + 2.0;
    (1..all.len())
        .step_by(PART)
        .map(|a| {
            let b = (a + PART).min(all.len());
            // The one after too: whether a stretch is the last tells where it ends.
            let own = a.saturating_sub(2)..(b + 1).min(all.len());
            let r = Bounds::of(all[own.clone()].iter().map(|p| (p.0 as f64, p.1 as f64))).unwrap();
            let r = Rect::new((r.x as f32 - room).floor(), (r.y as f32 - room).floor(), (r.r - r.x) as f32 + room * 2.0 + 2.0, (r.b - r.y) as f32 + room * 2.0 + 2.0);
            (r, all[own.clone()].iter().map(|p| (p.0 - r.x, p.1 - r.y)).collect(), a - own.start..b - own.start)
        })
        .collect()
}

pub fn paint_part(p: &mut Painter<'_>, all: &[(f32, f32)], of: std::ops::Range<usize>, wide: f32, color: Color) {
    stroke(p, &part(all, of), wide, color);
}

fn along(p: &mut Painter<'_>, r: &Route, v: &View, color: Color, active: bool) {
    let (a, b) = (r.points[0], *r.points.last().unwrap());
    let path = match r.bend {
        None => trace(&r.points, v),
        Some((h, g)) => {
            let ((ax, ay), (hx, hy), (gx, gy), (bx, by)) = (v.on(a), v.on(h), v.on(g), v.on(b));
            let mut path = Path::default();
            path.move_to(ax, ay).cubic_to(hx, hy, gx, gy, bx, by);
            path
        }
    };
    if active {
        stroke(p, &path, 8.0 * v.k as f32, Color::hex(0xa9c4ff));
    }
    stroke(p, &path, 1.9 * v.k as f32, color);
    let back = r.bend.map_or(a, |(_, g)| g);
    let t = (b.1 - back.1).atan2(b.0 - back.0);
    let mut head = Path::default();
    for (i, (x, y)) in [(0.0, 0.0), (-13.0, -6.0), (-13.0, 6.0)].into_iter().enumerate() {
        let q = v.on((b.0 + x * t.cos() - y * t.sin(), b.1 + x * t.sin() + y * t.cos()));
        if i == 0 { head.move_to(q.0, q.1) } else { head.line_to(q.0, q.1) };
    }
    head.close();
    p.fill_path(&head, FillRule::NonZero, color);
}

fn font(size: f64) -> Font {
    Font::new(FontKind::Ui, size as f32).weight(FontWeight::SEMIBOLD)
}

/// Words with their middle at `x`, on the line `y`.
fn centered(p: &mut Painter<'_>, words: &str, size: f64, (x, y): (f32, f32), color: Color) {
    let f = font(size);
    let w = p.measure(f, words);
    // A font's line begins about its height above its foot.
    let up = if crate::look::LOW.load(std::sync::atomic::Ordering::Relaxed) { 0.78 } else { 0.64 };
    p.text(f, (x - w / 2.0, y - size as f32 * up), words, color);
}

/// Everything but the ground; those out of sight are left out.
pub fn paint(p: &mut Painter<'_>, items: &[Arc<Item>], v: &View, light: bool, m: &Marks) {
    let (w, h) = p.size();
    let seen = |b: Bounds| {
        let ((x, y), (r, e)) = (v.on((b.x - 9.0, b.y - 9.0)), v.on((b.r + 9.0, b.b + 9.0)));
        x < w && y < h && r > 0.0 && e > 0.0
    };
    let k = v.k as f32;
    for i in items.iter().filter(|i| i.kind == Kind::Link).chain(items.iter().filter(|i| i.kind != Kind::Link)) {
        let (active, c) = (m.chosen.contains(&i.id), tone(&i.color, light));
        match i.kind {
            Kind::Box if seen(i.rect()) => {
                let (x, y) = v.on((i.x, i.y));
                let (bw, bh, r) = (i.w as f32 * k, i.h as f32 * k, 12.0 * k);
                p.rounded(Rect::new(x, y + 4.0 * k, bw, bh), r, Color::hex(0x213361).alpha(0.04));
                let edge = if active { 2.4 } else { 1.45 } * k;
                p.rounded(Rect::new(x - edge / 2.0, y - edge / 2.0, bw + edge, bh + edge), r + edge / 2.0, c);
                let tint = if m.to.as_ref().is_some_and(|t| t.0 == i.id) { 0.24 } else { 0.095 };
                p.rounded(Rect::new(x + edge / 2.0, y + edge / 2.0, (bw - edge).max(0.0), (bh - edge).max(0.0)), (r - edge / 2.0).max(0.0), inside(light).mix(c, tint));
                let lines: Vec<&str> = i.words().split('\n').collect();
                let n = lines.len() as f64;
                let size = 18f64.min((i.h - 10.0) / (n * 1.35)).min((i.w - 16.0) / lines.iter().map(|l| wide(l)).fold(1.0, f64::max)).max(1.0);
                if size * v.k >= 2.0 {
                    for (j, l) in lines.iter().enumerate().filter(|(_, l)| !l.is_empty()) {
                        let at = v.on((i.x + i.w / 2.0, i.y + i.h / 2.0 + (j as f64 - (n - 1.0) / 2.0) * size * 1.3));
                        centered(p, l, size * v.k, at, c);
                    }
                }
                if active && m.chosen.len() == 1 && i.group.is_none() && m.ports.is_some() {
                    p.rounded(Rect::new(x + bw - 7.5, y + bh - 7.5, 15.0, 15.0), 3.5, Color::hex(0xffffff));
                    p.rounded(Rect::new(x + bw - 6.5, y + bh - 6.5, 13.0, 13.0), 2.5, c);
                }
            }
            Kind::Link => {
                if let Some(r) = link(items, i).filter(|r| Bounds::of(r.points.iter().copied()).is_some_and(&seen)) {
                    along(p, &r, v, c, active);
                }
            }
            Kind::Line | Kind::Pen if Bounds::of(i.points.iter().copied()).is_some_and(&seen) => {
                // In short parts, so that where little is drawn anew most of a line isn't.
                let all = if i.kind == Kind::Pen { places(&i.points, v) } else { vec![] };
                let paths: Vec<Path> = if all.is_empty() { vec![trace(&i.points, v)] } else { (1..all.len()).step_by(PART).map(|a| part(&all, a..(a + PART).min(all.len()))).collect() };
                if active {
                    paths.iter().for_each(|path| stroke(p, path, 8.0 * k, Color::hex(0xa9c4ff)));
                }
                paths.iter().for_each(|path| stroke(p, path, 2.7 * k, c));
            }
            _ => {}
        }
        let measured = (!i.words().is_empty() && i.kind != Kind::Box).then(|| i.words().split('\n').map(|l| p.measure(font(14.0), l)).fold(0.0, f32::max) as f64);
        if let Some((mid, lw, lh, s)) = measured.and_then(|w| label(items, i, Some(w))) {
            let ((x, y), s) = (v.on(mid), s * v.k);
            let (lw, lh) = ((lw * s) as f32, (lh * s) as f32);
            if active {
                p.rounded(Rect::new(x - lw / 2.0 - 0.5, y - lh / 2.0 - 0.5, lw + 1.0, lh + 1.0), 6.5 * s as f32, c);
            }
            p.rounded(Rect::new(x - lw / 2.0 + 0.5, y - lh / 2.0 + 0.5, lw - 1.0, lh - 1.0), 5.5 * s as f32, paper(light));
            let n = i.words().split('\n').count() as f64;
            for (j, l) in i.words().split('\n').enumerate() {
                centered(p, l, 14.0 * s, (x, y + ((j as f64 - (n - 1.0) / 2.0) * 19.0 * s) as f32), c);
            }
        }
    }
    if let Some(b) = m.frame {
        frame(p, &b, v, false);
    }
    let Some(all) = m.ports else { return };
    for i in items.iter().filter(|i| i.kind == Kind::Box && seen(i.rect())) {
        let side = i.w.min(i.h) as f32 * k;
        if side < 28.0 && !all && !m.chosen.contains(&i.id) {
            continue;
        }
        let c = tone(&i.color, light);
        for s in 0..4 {
            let hot = m.to.as_ref().is_some_and(|t| t.0 == i.id && t.1 == Some(s));
            let (at, r) = (v.on(i.port(s)), if hot { 6.0 } else { (side * 0.14).min(3.15) });
            let disc = |p: &mut Painter<'_>, r: f32, c: Color| p.rounded(Rect::new(at.0 - r, at.1 - r, r * 2.0, r * 2.0), r, c);
            disc(p, r + 0.7, c);
            if !hot && r > 0.7 {
                disc(p, r - 0.7, inside(light));
            }
        }
    }
}

/// A frame of dashes; `ground`: around what the hand is choosing.
pub fn frame(p: &mut Painter<'_>, b: &Bounds, v: &View, ground: bool) {
    let ((x, y), (r, e)) = (v.on((b.x, b.y)), v.on((b.r, b.b)));
    let blue = Color::hex(0x7a9cff);
    if ground {
        p.rect(Rect::new(x, y, r - x, e - y), Color::hex(0x285bff).alpha(0.08));
    }
    let mut path = Path::default();
    path.move_to(x, y).line_to(r, y).line_to(r, e).line_to(x, e).close();
    p.stroke_path(&path, StrokeStyle::new(1.4).dash(&[5.0, 5.0], 0.0), blue);
}

/// A line on its way from a box to the hand.
pub fn stretching(p: &mut Painter<'_>, items: &[Arc<Item>], from: (&str, Option<u8>), to: (At, Option<u8>), curve: bool, ink: Color, v: &View) {
    if let Some(a) = get(items, from.0) {
        let start = from.1.map_or_else(|| a.edge(to.0), |s| a.port(s));
        along(p, &route(start, to.0, from.1, to.1, curve), v, ink, false);
    }
}

/// The nearest point of a box to draw a line to, or the box `p` is in.
pub fn snap(items: &[Arc<Item>], p: At, skip: &str, k: f64) -> (Option<(String, Option<u8>)>, At) {
    let mut best = (16.0 / k, None);
    for i in items.iter().filter(|i| i.kind == Kind::Box && i.id != skip) {
        for s in 0..4 {
            let q = i.port(s);
            let d = (p.0 - q.0).hypot(p.1 - q.1);
            if d < best.0 {
                best = (d, Some(((i.id.clone(), Some(s)), q)));
            }
        }
    }
    match best.1 {
        Some((to, q)) => (Some(to), q),
        None => (under(items, p).filter(|i| i.id != skip).map(|i| (i.id.clone(), None)), p),
    }
}

/// The box `p` is in, the one on top.
pub fn under(items: &[Arc<Item>], p: At) -> Option<&Arc<Item>> {
    items.iter().rev().find(|i| i.kind == Kind::Box && i.rect().has(p))
}

pub fn bounds_of(i: &Arc<Item>) -> Option<Bounds> {
    bounds([i])
}

/// What an agent drew, with names of its own and below what is there (appendDrawing).
pub fn append(items: &[Arc<Item>], raw: &Value, mut id: impl FnMut() -> String) -> Result<Items, String> {
    let raw = raw.as_array().ok_or(tr!("物件格式或連線端點有誤"))?;
    let mut ids = std::collections::HashMap::new();
    for r in raw {
        if ids.insert(r["id"].to_string(), id()).is_some() {
            return Err(tr!("物件編號重複").into());
        }
    }
    let or = |v: &Value, d: Value| if v.is_null() { d } else { v.clone() };
    let add: Value = raw
        .iter()
        .map(|r| {
            let mut m = json!({ "id": ids[&r["id"].to_string()], "kind": r["kind"], "color": or(&r["color"], json!("#9087ed")) });
            match r["kind"].as_str().unwrap_or_default() {
                "box" => {
                    for (k, d) in [("x", Value::Null), ("y", Value::Null), ("w", json!(156)), ("h", json!(72)), ("text", json!(""))] {
                        m[k] = or(&r[k], d);
                    }
                }
                "link" => {
                    for k in ["from", "to"] {
                        m[k] = json!(ids.get(&r[k].to_string()));
                    }
                    (m["text"], m["curve"]) = (or(&r["text"], json!("")), json!(r["curve"] == true));
                    for k in ["start", "end"] {
                        if !r[k].is_null() {
                            m[k] = r[k].clone();
                        }
                    }
                }
                _ => m["points"] = r["points"].as_array().into_iter().flatten().map(|p| if p.is_array() { json!({ "x": p[0], "y": p[1] }) } else { json!({ "x": p["x"], "y": p["y"] }) }).collect(),
            }
            m
        })
        .collect();
    let mut add = read(&add).filter(|a| items.len() + a.len() <= 3000).ok_or(tr!("物件格式或連線端點有誤"))?;
    let new = bounds(&add).ok_or(tr!("物件格式或連線端點有誤"))?;
    if [new.x, new.y, new.r, new.b].iter().any(|n| n.abs() > 100_000.0) {
        return Err(tr!("超出白板範圍").into());
    }
    let (dx, dy) = bounds(items).map_or((0.0, 0.0), |old| (old.x - new.x, old.b + 72.0 - new.y));
    for i in &mut add {
        let i = i.touch();
        (i.x, i.y) = if i.kind == Kind::Box { round((i.x + dx, i.y + dy)) } else { (0.0, 0.0) };
        i.points.iter_mut().for_each(|p| *p = round((p.0 + dx, p.1 + dy)));
    }
    Ok(items.iter().cloned().chain(add).collect())
}
