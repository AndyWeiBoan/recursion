//! OpenUI Lang in agent messages. Only named, declarative components are interpreted.
use crate::{
    look::look,
    markdown::{self, Block},
    model::{Chat, Msg},
    view::Act,
};
use cpui::{Color, FillRule, Font, Path, Rect, Sizing, StrokeStyle, Ui};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::Instant;

fn string(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
fn list(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn label<'a>(zh: &'a str, en: &'a str) -> &'a str {
    if crate::i18n::code() == "en" {
        en
    } else {
        zh
    }
}

// Resolve references lazily. Limit expanded work too (including repeated references).
struct Parser<'a> {
    defs: HashMap<&'a str, &'a str>,
    left: usize,
    bytes: usize,
}
impl<'a> Parser<'a> {
    fn parse(src: &'a str) -> Option<Value> {
        if src.len() > 65536 {
            return None;
        }
        let mut p = Self {
            defs: HashMap::new(),
            left: 2048,
            bytes: 131072,
        };
        for line in src.lines().map(str::trim).filter(|s| !s.is_empty()) {
            let (name, rhs) = line.split_once('=')?;
            if p.defs.insert(name.trim(), rhs.trim()).is_some() {
                return None;
            }
        }
        let root = p.named("root", 0)?;
        root["kind"].is_string().then_some(root)
    }
    fn named(&mut self, id: &str, d: usize) -> Option<Value> {
        let mut s = *self.defs.get(id)?;
        self.bytes = self.bytes.checked_sub(s.len())?;
        let v = self.expr(&mut s, d)?;
        s.trim().is_empty().then_some(v)
    }
    fn group(&mut self, s: &mut &'a str, end: char, d: usize) -> Option<Vec<Value>> {
        let mut a = vec![];
        loop {
            *s = s.trim_start();
            if let Some(t) = s.strip_prefix(end) {
                *s = t;
                return Some(a);
            }
            a.push(self.expr(s, d + 1)?);
            *s = s.trim_start();
            if let Some(t) = s.strip_prefix(',') {
                *s = t
            } else if !s.starts_with(end) {
                return None;
            }
        }
    }
    fn expr(&mut self, s: &mut &'a str, d: usize) -> Option<Value> {
        if d > 24 {
            return None;
        }
        self.left = self.left.checked_sub(1)?;
        *s = s.trim_start();
        if let Some(t) = s.strip_prefix('[') {
            *s = t;
            return Some(Value::Array(self.group(s, ']', d)?));
        }
        if s.starts_with('"') {
            let mut it = serde_json::Deserializer::from_str(s).into_iter::<String>();
            let v = it.next()?.ok()?;
            *s = &s[it.byte_offset()..];
            return Some(Value::String(v));
        }
        let n = s.find(|c: char| c.is_whitespace() || "(),[]".contains(c)).unwrap_or(s.len());
        if n == 0 {
            return None;
        }
        let id = &s[..n];
        *s = s[n..].trim_start();
        if let Some(t) = s.strip_prefix('(') {
            *s = t;
            let args = self.group(s, ')', d)?;
            let min = match id {
                "Text" | "Tabs" | "Field" | "Step" | "Option" | "Check" => 1,
                "Card" | "Choices" | "Compare" | "Table" | "Steps" | "Callout" | "Form" | "Ask" | "Checks" | "Diff" | "Tab"
                | "Series" | "Progress" => 2,
                "Bars" | "Columns" | "Line" | "Pie" | "Question" | "File" => 3,
                "Approve" => 1,
                _ => return None,
            };
            if args.len() < min {
                return None;
            }
            return Some(json!({"kind":id,"args":args}));
        }
        match id {
            "true" | "false" | "null" => serde_json::from_str(id).ok(),
            _ if id.starts_with(|c: char| c.is_ascii_digit() || c == '-') => serde_json::from_str(id).ok(),
            _ => self.named(id, d + 1),
        }
    }
}

/// What is picked and typed in a card, not sent yet: kept by the window, as a card scrolled out of
/// sight isn't drawn, and what `Ui::local` holds is let go of then.
pub type Kept = HashMap<String, State>;

#[derive(Default)]
pub struct State {
    value: String,
    chosen: Vec<usize>,
    tab: usize,
    reject: bool,
    pending: Option<Instant>,
}
struct Card<'a> {
    kept: &'a mut Kept,
    answer: Option<&'a str>,
    claims: Vec<&'a str>,
    quote: String,
    send: Option<(String, String)>,
}
pub fn show(ui: &mut Ui<'_>, blocks: &[Block], size: f32, chat: &Chat, m: &Msg, panel: &str, acts: &mut Vec<Act>, kept: &mut Kept) -> Option<String> {
    if m.streaming || m.from == "you" || m.from == "system" {
        return markdown::show(ui, blocks, size);
    }
    let mut start = 0;
    let mut link = None;
    for (i, b) in blocks.iter().enumerate() {
        let Block::Code { lang, text } = b else { continue };
        if !lang.eq_ignore_ascii_case("openui") {
            continue;
        }
        let key = ("openui", panel, &m.id, i, text);
        let Some(root) = ui.local(key, || Parser::parse(text).map(std::rc::Rc::new)) else {
            continue;
        };
        if start < i {
            link = ui.key(("slice", start), |ui| markdown::show(ui, &blocks[start..i], size)).or(link)
        }
        start = i + 1;
        let mut card = Card {
            kept: &mut *kept,
            answer: None,
            claims: vec![],
            quote: string(&root["args"][0]).into(),
            send: None,
        };
        for r in chat
            .messages
            .iter()
            .filter(|r| r.from == "you" && r.reply_to.as_ref().is_some_and(|q| q.msg == m.id))
        {
            let t = r.text.trim();
            let t = if t.starts_with('@') {
                t.split_once(char::is_whitespace).map_or(t, |(_, x)| x.trim())
            } else {
                t
            };
            if let Some((_, name)) = t.strip_prefix('✋').and_then(|x| x.split_once([':', '：'])) {
                card.claims.push(name.trim())
            } else {
                card.answer = Some(t)
            }
        }
        ui.key(key, |ui| {
            let l = look(ui);
            ui.column()
                .w_fill()
                .gap(9)
                .p(12)
                .rounded(12)
                .border(1, l.line)
                .bg(l.raised)
                .children(|ui| {
                    // By its words too: of a card written anew, what was picked would be something else.
                    let mut h = DefaultHasher::new();
                    text.hash(&mut h);
                    let at = format!("{panel}/{}/{i}/{:x}", m.id, h.finish());
                    if card.answer.is_some() {
                        card.kept.retain(|key, _| !key.strip_prefix(&at).is_some_and(|s| s.is_empty() || s.starts_with([':', '/'])));
                    }
                    card.draw(ui, &root, &at);
                    if let Some(a) = card.answer {
                        ui.text(format!("✓ {a}")).w_fill().text_color(l.ok).selectable();
                    }
                });
        });
        if let Some((choice, quote)) = card.send {
            let alias = chat
                .members
                .iter()
                .find(|a| a.id == m.from)
                .map(|a| a.alias.as_str())
                .unwrap_or_default();
            let text = if alias.is_empty() {
                choice.clone()
            } else {
                format!("@{alias} {choice}")
            };
            acts.push(Act::Send(
                json!({"t":"ws_send","panel":panel,"text":text,"reply_to":m.id,"reply_quote":if quote.is_empty(){choice}else{quote}}),
            ));
            ui.request_repaint();
        }
    }
    markdown::show(ui, &blocks[start..], size).or(link)
}
impl Card<'_> {
    fn draw(&mut self, ui: &mut Ui<'_>, v: &Value, at: &str) {
        let kind = string(&v["kind"]);
        let a = &v["args"];
        let title = string(&a[0]);
        let items = list(&a[1]);
        let l = look(ui);
        let mut state = self.kept.remove(at).unwrap_or_default();
        let locked = self.answer.is_some() || state.pending.is_some_and(|t| t.elapsed().as_secs() < 10);
        let mut pick = None;
        if !title.is_empty() && !matches!(kind, "Text" | "Callout") {
            ui.text(title).font_semibold().text_size(15).w_fill();
        }
        match kind {
            "Text" => {
                ui.text(title).w_fill().selectable();
            }
            "Callout" => {
                let ink = match title {
                    "warn" => l.warn,
                    "error" => l.err,
                    "success" => l.ok,
                    _ => l.accent,
                };
                ui.column().w_fill().p(8).rounded(6).bg(ink.alpha(0.12)).children(|ui| {
                    ui.text(string(&a[1])).w_fill().selectable().text_color(ink);
                });
            }
            "Card" | "Tab" => {
                for (i, n) in items.iter().enumerate() {
                    ui.key(i, |ui| self.draw(ui, n, &format!("{at}/{i}")));
                }
            }
            "Tabs" => {
                let tabs = list(&a[0]);
                ui.flow().w_fill().gap(5).children(|ui| {
                    for (i, t) in tabs.iter().enumerate() {
                        let b = ui.button(string(&t["args"][0])).small();
                        if (if state.tab == i { b.primary() } else { b.outline() }).clicked() {
                            state.tab = i;
                            ui.request_repaint();
                        }
                    }
                });
                if let Some(tab) = tabs.get(state.tab) {
                    ui.key(("tab", state.tab), |ui| {
                        for (i, n) in list(&tab["args"][1]).iter().enumerate() {
                            ui.key(i, |ui| self.draw(ui, n, &format!("{at}/{}/{i}", state.tab)));
                        }
                    });
                }
            }
            "Choices" => ui.flow().w_fill().gap(6).children(|ui| {
                for item in items {
                    let name = string(item);
                    if ui.button(name).outline().disabled(locked).clicked() {
                        pick = Some(name.to_owned())
                    }
                }
            }),
            "Compare" | "Checks" | "Steps" | "Diff" => {
                for (i, n) in items.iter().enumerate() {
                    ui.key(i, |ui| {
                        let f = &n["args"];
                        let name = string(&f[0]);
                        let status = string(&f[1]);
                        ui.column()
                            .w_fill()
                            .gap(4)
                            .p(8)
                            .rounded(7)
                            .border(1, l.line)
                            .children(|ui| match kind {
                                "Compare" => {
                                    ui.text(name).font_semibold();
                                    ui.text(status).w_fill();
                                    for (j, sign, c) in [(2, "+", l.ok), (3, "−", l.err)] {
                                        for t in list(&f[j]) {
                                            ui.text(format!("{sign} {}", string(t))).text_color(c).w_fill();
                                        }
                                    }
                                    if ui.button(format!("{} {name}", label("選擇", "Pick"))).disabled(locked).clicked() {
                                        pick = Some(name.into())
                                    }
                                }
                                "Diff" => {
                                    ui.text(format!("{name}   +{}   −{}   {}", f[1], f[2], string(&f[3])))
                                        .w_fill()
                                        .selectable();
                                }
                                _ => {
                                    let claimed = self.claims.contains(&name)
                                        || ui.local("claim", || None::<Instant>).is_some_and(|t| t.elapsed().as_secs() < 10);
                                    let owner = if claimed {
                                        label("你", "You")
                                    } else if kind == "Steps" {
                                        string(&f[2])
                                    } else {
                                        ""
                                    };
                                    let c = match status {
                                        "pass" | "done" => l.ok,
                                        "blocked" | "fail" => l.err,
                                        "running" | "doing" => l.accent,
                                        _ => l.dim,
                                    };
                                    ui.text(format!("{status}   {name}   {owner}")).text_color(c).w_fill();
                                    let note = string(&f[if kind == "Steps" { 3 } else { 2 }]);
                                    if !note.is_empty() {
                                        ui.text(note).text_color(l.dim).w_fill();
                                    }
                                    if kind == "Steps"
                                        && owner.is_empty()
                                        && status == "todo"
                                        && ui.button(label("✋ 認領", "✋ Claim")).small().clicked()
                                    {
                                        ui.local_mut("claim", || None, |s| *s = Some(Instant::now()));
                                        self.send = Some((format!("✋ {}：{name}", label("認領", "Claim")), name.into()));
                                    }
                                }
                            });
                    });
                }
            }
            "Table" => {
                let cols = list(&a[0]);
                for (i, row) in std::iter::once(&a[0]).chain(items).enumerate() {
                    ui.row()
                        .w_fill()
                        .gap(6)
                        .p(5)
                        .bg(if i % 2 == 0 { l.field } else { l.raised })
                        .children(|ui| {
                            for j in 0..cols.len().min(32) {
                                let x = &row[j];
                                let s = if x.is_null() {
                                    String::new()
                                } else {
                                    x.as_str().map(str::to_owned).unwrap_or_else(|| x.to_string())
                                };
                                ui.text(s).w_fill().selectable();
                            }
                        });
                }
            }
            "Progress" => {
                let max = a[2].as_f64().unwrap_or(100.);
                let ratio = if max > 0.0 {
                    (a[1].as_f64().unwrap_or_default() / max).clamp(0., 1.) as f32
                } else {
                    0.
                };
                ui.text(format!("{} / {}", a[1], max)).text_color(l.dim);
                ui.canvas(Sizing::FILL, 6).paint(|p| {
                    let (w, h) = p.size();
                    p.rect(Rect::new(0., 0., w, h), l.line);
                    p.rect(Rect::new(0., 0., w * ratio, h), l.accent);
                });
            }
            "Bars" | "Columns" | "Line" | "Pie" => chart(ui, kind, a),
            "Ask" | "Form" if !locked => {
                pick = form(ui, a, kind == "Ask", self.kept, at);
            }
            "Approve" => {
                ui.text(string(&a[1])).w_fill();
                if !locked {
                    let yes = a[2].as_str().unwrap_or(label("核准", "Approve"));
                    let no = a[3].as_str().unwrap_or(label("拒絕", "Reject"));
                    if state.reject {
                        ui.text_input(&mut state.value)
                            .aria_label(label("原因", "Reason"))
                            .placeholder(label("原因", "Reason"))
                            .w_fill();
                        if ui.button(no).clicked() {
                            pick = Some(if state.value.trim().is_empty() {
                                format!("✗ {no}")
                            } else {
                                format!("✗ {no}：{}", state.value.trim())
                            })
                        }
                        if ui.button(label("取消", "Cancel")).ghost().clicked() {
                            state.reject = false;
                        }
                    } else {
                        ui.flow().w_fill().gap(6).children(|ui| {
                            if ui.button(yes).primary().clicked() {
                                pick = Some(format!("✓ {yes}"))
                            }
                            if ui.button(no).outline().clicked() {
                                state.reject = true;
                            }
                        });
                    }
                }
            }
            _ => {}
        }
        if let Some(choice) = pick {
            state.pending = Some(Instant::now());
            self.send = Some((choice, self.quote.clone()));
        }
        if state.tab != 0 || state.reject || !state.value.is_empty() || state.pending.is_some() {
            self.kept.insert(at.into(), state);
        }
    }
}
fn valid_date(s: &str) -> bool {
    if s.len() != 10 || !s.is_ascii() {
        return false;
    }
    let mut parts = s.split('-');
    let mut next = |n: usize| {
        parts
            .next()
            .filter(|x| x.len() == n && x.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|x| x.parse::<u32>().ok())
    };
    let (Some(y), Some(m), Some(d)) = (next(4), next(2), next(2)) else {
        return false;
    };
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    y > 0
        && d >= 1
        && d <= match m {
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            4 | 6 | 9 | 11 => 30,
            2 => 28 + u32::from(leap),
            _ => 0,
        }
}

fn form(ui: &mut Ui<'_>, args: &Value, ask: bool, kept: &mut Kept, at: &str) -> Option<String> {
    let mut lines = vec![];
    let mut ready = true;
    for (i, n) in list(&args[1]).iter().enumerate() {
        ui.key(("field", i), |ui| {
            let mut state = kept.remove(&format!("{at}:{i}")).unwrap_or_default();
            let f = &n["args"];
            let kind = string(&f[1]);
            let mut name = string(&f[0]);
            if ask && name.is_empty() {
                name = kind;
            }
            let opts = list(&f[2]);
            let mut answer = vec![];
            ui.text(if ask { kind } else { name }).w_fill().font_semibold();
            if ask || kind == "checkbox" {
                if !ask && opts.is_empty() {
                    let mut on = state.value == "1";
                    ui.checkbox(&mut on, name);
                    state.value = if on { "1" } else { "" }.into();
                    answer.push(if on { label("是", "Yes") } else { label("否", "No") }.to_owned());
                } else {
                    let multi = !ask || f[3] == true;
                    for (j, opt) in opts.iter().enumerate() {
                        let mut on = state.chosen.contains(&j);
                        if ui.checkbox(&mut on, string(opt)).changed() {
                            if !multi {
                                state.chosen.clear();
                                state.value.clear();
                            }
                            state.chosen.retain(|&x| x != j);
                            if on {
                                state.chosen.push(j)
                            }
                        }
                    }
                    if ask
                        && ui
                            .text_input(&mut state.value)
                            .aria_label(name)
                            .placeholder(label("其他", "Other"))
                            .w_fill()
                            .changed()
                        && !multi
                        && !state.value.trim().is_empty()
                    {
                        state.chosen.clear();
                    }
                    for &j in &state.chosen {
                        answer.push(string(&opts[j]).to_owned());
                    }
                }
            } else if kind == "select" {
                let choices: Vec<_> = opts.iter().map(|o| (string(o).to_owned(), string(o).to_owned())).collect();
                ui.select(&mut state.value, &choices).aria_label(name).w(210);
            } else {
                let field = ui
                    .text_input(&mut state.value)
                    .aria_label(name)
                    .placeholder(if kind == "date" { "YYYY-MM-DD" } else { string(&f[3]) })
                    .w_fill();
                if kind == "textarea" {
                    field.multiline(3);
                }
            }
            if (ask || kind != "checkbox") && !state.value.trim().is_empty() {
                let s = state.value.trim();
                if !ask && kind == "number" && !s.parse::<f64>().is_ok_and(f64::is_finite) {
                    ready = false;
                    ui.text(label("請輸入數字", "Enter a number"));
                }
                if !ask && kind == "date" && !valid_date(s) {
                    ready = false;
                    ui.text(label("請輸入有效日期 YYYY-MM-DD", "Enter a valid date YYYY-MM-DD"));
                }
                answer.push(s.to_owned());
            }
            ready &= !ask || !answer.is_empty();
            lines.push(format!("{name}: {}", answer.join(", ")));
            if !state.chosen.is_empty() || !state.value.is_empty() {
                kept.insert(format!("{at}:{i}"), state);
            }
        });
    }
    let submit = args[2].as_str().unwrap_or(label("送出回答", "Submit answers"));
    ui.button(submit)
        .primary()
        .disabled(!ready || lines.is_empty())
        .clicked()
        .then(|| lines.join("\n"))
}
fn chart(ui: &mut Ui<'_>, kind: &str, a: &Value) {
    let l = look(ui);
    let labels = list(&a[1]);
    let n = labels.len();
    if n == 0 {
        return;
    }
    let colors = [l.accent, l.ok, l.warn, Color::hex(0x9c85ee), Color::hex(0x54a6eb), l.err];
    let color = |i: usize| colors[i % colors.len()];
    let num = |v: &Value| v.as_f64().filter(|x| x.abs() <= 1e30);
    let data = &a[2];
    let pointer = ui.pointer();
    if kind == "Pie" {
        let sum: f64 = (0..n).filter_map(|i| num(&data[i])).filter(|&v| v > 0.).sum();
        if sum <= 0. {
            return;
        }
        let mut over = None;
        ui.canvas(Sizing::FILL, 154).track_pointer().paint(|p| {
            let (w, h) = p.size();
            let (x, y) = (w / 2., h / 2.);
            let r = x.min(y);
            let rect = p.response().rect();
            let angle = pointer.and_then(|(px, py)| {
                let (dx, dy) = (px - rect.x - x, py - rect.y - y);
                (dx.hypot(dy) < r).then(|| dy.atan2(dx).rem_euclid(std::f32::consts::TAU))
            });
            let mut start = 0.;
            for i in 0..n {
                let Some(v) = num(&data[i]).filter(|&v| v > 0.) else { continue };
                let end = start + std::f32::consts::TAU * (v / sum) as f32;
                let active = angle.is_some_and(|t| start <= t && t < end);
                if active {
                    over = Some(i)
                }
                let mut path = Path::new();
                path.move_to(x, y);
                path.arc((x, y), r * if active { 1. } else { 0.94 }, start, end);
                path.close();
                p.fill_path(&path, FillRule::NonZero, color(i));
                start = end;
            }
        });
        ui.flow().gap(8).w_fill().children(|ui| {
            for i in 0..n {
                if let Some(v) = num(&data[i]).filter(|&v| v >= 0.) {
                    let t = ui
                        .text(format!("{}  {v} ({:.1}%)", string(&labels[i]), 100. * v / sum))
                        .text_color(color(i));
                    if over == Some(i) {
                        t.font_semibold();
                    }
                }
            }
        });
        return;
    }
    if kind == "Bars" {
        let max = list(data)
            .iter()
            .filter_map(num)
            .map(f64::abs)
            .fold(0., f64::max)
            .max(f64::MIN_POSITIVE);
        for i in 0..n {
            if let Some(v) = num(&data[i]) {
                ui.text(format!("{}   {v}", string(&labels[i]))).w_fill();
                ui.canvas(Sizing::FILL, 7).paint(|p| {
                    let (w, h) = p.size();
                    p.rect(Rect::new(0., 0., w, h), l.line);
                    p.rect(
                        Rect::new(0., 0., w * (v.abs() / max) as f32, h),
                        if v < 0. { l.err } else { l.accent },
                    );
                });
            }
        }
        return;
    }
    let series = list(data);
    let k = series.len();
    if k == 0 || k * n > 8192 {
        return;
    }
    let line = kind == "Line";
    let stack = !line && a[3] == true;
    let value = |j: usize, i: usize| num(&series[j]["args"][1][i]);
    let (mut min, mut max) = (0f64, 0f64);
    for i in 0..n {
        let (mut lo, mut hi) = (0f64, 0f64);
        for j in 0..k {
            if let Some(v) = value(j, i) {
                if stack {
                    lo += v.min(0.);
                    hi += v.max(0.)
                } else {
                    lo = lo.min(v);
                    hi = hi.max(v)
                }
            }
        }
        min = min.min(lo);
        max = max.max(hi);
    }
    if min == max {
        max = 1.
    }
    let mut over = None;
    ui.canvas(Sizing::FILL, 168).track_pointer().paint(|p| {
        let (w, h) = p.size();
        if w < 55. {
            return;
        }
        let step = (w - 48.) / n as f32;
        let x = |i: usize| 44. + step * (i as f32 + 0.5);
        let y = |v: f64| 6. + (h - 30.) * ((max - v) / (max - min)) as f32;
        let font = Font::ui(10.);
        let r = p.response();
        if r.hovered() {
            over = pointer
                .map(|at| (at.0 - r.rect().x - 44.) / step)
                .filter(|t| *t >= 0. && *t < n as f32)
                .map(|t| t as usize);
        }
        for v in [min, 0., max] {
            p.line((42., y(v)), (w, y(v)), 1., l.line);
            p.text(font, (0., y(v) - 6.), format!("{v:.1}"), l.dim);
        }
        for i in 0..n {
            if over == Some(i) {
                p.line((x(i), 4.), (x(i), h - 22.), 1., l.dim);
            }
            if i % n.div_ceil(((w - 48.) / 56.).max(1.) as usize) == 0 {
                let s = string(&labels[i]);
                p.text(font, (x(i) - p.measure(font, s) / 2., h - 17.), s, l.dim);
            }
        }
        let mut sums = vec![[0f64; 2]; n];
        for j in 0..k {
            let mut prev = None;
            for i in 0..n {
                let Some(v) = value(j, i) else {
                    prev = None;
                    continue;
                };
                if line {
                    let pt = (x(i), y(v));
                    if let Some((px, py)) = prev {
                        if a[3] == true {
                            let mut path = Path::new();
                            let mid = (px + pt.0) / 2.;
                            path.move_to(px, py).cubic_to(mid, py, mid, pt.1, pt.0, pt.1);
                            p.stroke_path(&path, StrokeStyle::new(2.), color(j));
                        } else {
                            p.line((px, py), pt, 2., color(j));
                        }
                    }
                    p.circle(pt, if over == Some(i) { 3. } else { 1.5 }, 2., color(j));
                    prev = Some(pt);
                } else {
                    let base = &mut sums[i][usize::from(v < 0.)];
                    let width = step * 0.76 / if stack { 1. } else { k as f32 };
                    let left = x(i) - 0.38 * step + if stack { 0. } else { j as f32 * width };
                    let (top, bottom) = (y(*base), y(*base + v));
                    p.rect(Rect::new(left, top.min(bottom), width, (bottom - top).abs()), color(j));
                    if stack {
                        *base += v
                    }
                }
            }
        }
    });
    ui.flow().w_fill().gap(8).children(|ui| {
        if let Some(i) = over {
            ui.text(string(&labels[i]));
        }
        for j in 0..k {
            let s = string(&series[j]["args"][0]);
            let extra = over.and_then(|i| value(j, i)).map_or(String::new(), |v| format!(" {v}"));
            ui.text(format!("● {s}{extra}")).text_color(color(j));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn openui_dates() {
        assert!(valid_date("2024-02-29"));
        assert!(!valid_date("2025-02-29"));
        assert!(!valid_date("2024-04-31"));
    }
    #[test]
    fn malformed_or_recursive_openui_is_plain_code() {
        for bad in [
            "root = a\na = root",
            "root = Missing()",
            "root = Card(\"x\",[oops])",
            "root = Text(\"x\"",
            "root = Text(\"x\") trailing",
            "root = Text(\"x\")\nroot = Text(\"y\")",
        ] {
            assert!(Parser::parse(bad).is_none(), "{bad}");
        }
        assert!(Parser::parse(&format!("root = Card(\"x\",[{}])", vec!["Text(\"t\")"; 1100].join(","))).is_none());
    }
    #[test]
    fn openui_preserves_missing_values() {
        let v = Parser::parse("root = Line(\"測試\",[\"a\",\"b\",\"c\"],[s],false)\ns = Series(\"x\",[-2,null,0])").unwrap();
        assert_eq!(v["args"][2][0]["args"][1], json!([-2, null, 0]));
    }
}
