//! OpenUI Lang in agent messages. Only named, declarative components are interpreted.
use crate::{
    icons,
    look::{look, Look},
    markdown::{self, Block, Run},
    model::{Chat, Msg},
    view::Act,
};
use cpui::{Align, Color, Font, Path, Rect, Sizing, StrokeStyle, Theme, Ui};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use crate::sys::time::{Duration, Instant};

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
    /// Still being written: what isn't there yet is left out, not wrong.
    open: bool,
}
impl<'a> Parser<'a> {
    fn read(src: &'a str, open: bool) -> Option<Value> {
        if src.len() > 65536 {
            return None;
        }
        let mut p = Self {
            defs: HashMap::new(),
            left: 2048,
            bytes: 131072,
            open,
        };
        // A statement goes on over the lines that begin none.
        let mut starts = vec![];
        let mut at = 0;
        for line in src.split_inclusive('\n') {
            let name = line.split_once('=').map_or("", |x| x.0.trim());
            if !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_') {
                starts.push(at);
            } else if starts.is_empty() && !line.trim().is_empty() && !open {
                return None;
            }
            at += line.len();
        }
        starts.push(src.len());
        for w in starts.windows(2) {
            let (name, rhs) = src[w[0]..w[1]].split_once('=')?;
            if p.defs.insert(name.trim(), rhs.trim()).is_some() && !open {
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
        (self.open || s.trim().is_empty()).then_some(v)
    }
    fn group(&mut self, s: &mut &'a str, end: char, d: usize) -> Option<Vec<Value>> {
        let mut a = vec![];
        loop {
            *s = s.trim_start();
            if let Some(t) = s.strip_prefix(end) {
                *s = t;
                return Some(a);
            }
            if self.open && s.is_empty() {
                return Some(a);
            }
            let was = s.len();
            match self.expr(s, d + 1) {
                Some(v) => a.push(v),
                None if self.open && s.len() < was => {
                    // Not said yet: an argument keeps its place.
                    if end == ')' {
                        a.push(Value::Null);
                    }
                }
                None => return self.open.then_some(a),
            }
            *s = s.trim_start();
            if let Some(t) = s.strip_prefix(',') {
                *s = t
            } else if !s.starts_with(end) && !(self.open && s.is_empty()) {
                return self.open.then_some(a);
            }
        }
    }
    /// A text without its end yet.
    fn cut(s: &str) -> String {
        let mut s = s.lines().next().unwrap_or_default();
        // Not in the middle of an escape.
        for _ in 0..8 {
            if let Ok(t) = serde_json::from_str(&format!("{s}\"")) {
                return t;
            }
            s = match s.char_indices().next_back() {
                Some((i, _)) if i > 0 => &s[..i],
                _ => break,
            };
        }
        String::new()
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
            let v = match it.next()? {
                Ok(v) => v,
                Err(_) if self.open => {
                    let v = Self::cut(s);
                    *s = "";
                    return Some(Value::String(v));
                }
                Err(_) => return None,
            };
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
            if args.len() < min && !self.open {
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
    /// Sent, till the chat has it.
    pending: Option<Instant>,
    /// Opened or folded by a click.
    open: Option<bool>,
}

const PENDING: Duration = Duration::from_secs(10);

struct Card<'a> {
    kept: &'a mut Kept,
    l: Look,
    /// The theme of the chat round it: the card's own is black and white.
    th: Theme,
    edge: Color,
    /// What was answered.
    answer: Option<String>,
    claims: Vec<String>,
    quote: String,
    send: Option<(String, String)>,
    /// Still being written: nothing to press yet.
    writing: bool,
    /// Its head has the title.
    headed: bool,
}

fn kids(v: &Value, i: usize) -> &[Value] {
    list(&v["args"][i])
}

/// Whether there is something to pick or send in it.
fn wants(v: &Value) -> bool {
    match string(&v["kind"]) {
        "Choices" | "Compare" | "Ask" | "Form" | "Approve" => true,
        "Card" | "Tab" => kids(v, 1).iter().any(wants),
        "Tabs" => kids(v, 0).iter().any(wants),
        _ => false,
    }
}

/// About how many lines it takes: one of four or more folds.
fn weight(v: &Value) -> usize {
    match string(&v["kind"]) {
        "Card" => kids(v, 1).iter().map(weight).sum(),
        "Table" | "Form" => kids(v, 1).len() + 1,
        "Steps" | "Checks" | "Bars" | "Diff" => kids(v, 1).len(),
        "Columns" | "Line" | "Pie" => 6,
        "Compare" | "Ask" | "Tabs" => 4,
        _ => 1,
    }
}

/// The title it has, else what it is.
fn title(v: &Value) -> String {
    let own = match string(&v["kind"]) {
        "Table" | "Tabs" => "",
        "Callout" => string(&v["args"][1]),
        _ => string(&v["args"][0]),
    };
    if !own.is_empty() {
        return own.into();
    }
    match string(&v["kind"]) {
        "Card" => label("卡片", "Card"),
        "Choices" => label("選項", "Choices"),
        "Compare" => label("比較", "Comparison"),
        "Table" => label("表格", "Table"),
        "Steps" => label("步驟", "Steps"),
        "Bars" => label("圖表", "Chart"),
        "Form" => label("表單", "Form"),
        "Ask" => label("問題", "Questions"),
        "Checks" => label("檢查", "Checks"),
        "Diff" => label("變更", "Changes"),
        "Tabs" => label("分頁", "Tabs"),
        "Approve" => label("核准", "Approval"),
        "Columns" => label("直條圖", "Column chart"),
        "Line" => label("曲線圖", "Line chart"),
        "Pie" => label("圓餅圖", "Pie chart"),
        _ => "",
    }
    .into()
}

fn having(v: &Value, status: &str) -> usize {
    kids(v, 1).iter().filter(|x| x["args"][1] == status).count()
}

fn lines(v: &Value, i: usize) -> u64 {
    kids(v, 1).iter().filter_map(|f| f["args"][i].as_f64()).filter(|n| *n > 0.0).sum::<f64>() as u64
}

/// The line a folded card keeps: what was sent, how far it has got, or how much is in it.
fn summary(v: &Value, answer: Option<&str>) -> String {
    if let Some(a) = answer.filter(|_| wants(v)) {
        let a: Vec<&str> = a.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
        return format!("✓ {}", a.join(" · "));
    }
    let n = kids(v, 1).len();
    match string(&v["kind"]) {
        "Checks" => {
            let mut all = vec![format!("{} ✓ / {n}", having(v, "pass"))];
            match having(v, "fail") {
                0 => {}
                f => all.insert(0, format!("{f} ✗")),
            }
            all.join(" · ")
        }
        "Steps" => format!("{} / {n}", having(v, "done")),
        "Table" => format!("{n} {}", label("列", "rows")),
        "Compare" => format!("{n} {}", label("個選項", "options")),
        "Bars" | "Columns" | "Line" | "Pie" => format!("{n} {}", label("項", "items")),
        "Ask" => format!("{n} {}", label("個問題", "questions")),
        "Form" => format!("{n} {}", label("個欄位", "fields")),
        "Diff" => format!("{n} {} · +{} −{}", label("個檔案", "files"), lines(v, 1), lines(v, 2)),
        "Tabs" => kids(v, 0).iter().map(|t| string(&t["args"][0])).collect::<Vec<_>>().join(" · "),
        _ => String::new(),
    }
}

/// An answer's `label: value` lines, read back.
fn read_back<'a>(answer: &'a str, name: &str) -> &'a str {
    answer.lines().filter_map(|l| l.split_once(':')).find(|(k, _)| k.trim() == name.trim()).map_or("", |(_, v)| v.trim())
}

pub fn show(ui: &mut Ui<'_>, blocks: &[Block], size: f32, chat: &Chat, m: &Msg, panel: &str, acts: &mut Vec<Act>, kept: &mut Kept) -> Option<String> {
    if m.from == "you" || m.from == "system" {
        return markdown::show(ui, blocks, size);
    }
    let mut start = 0;
    let mut link = None;
    for (i, b) in blocks.iter().enumerate() {
        let Block::Code { lang, text } = b else { continue };
        let writing = m.streaming && i + 1 == blocks.len();
        let ours = lang.eq_ignore_ascii_case("openui");
        // Its first line half written may still turn out to be a card's.
        let maybe = writing && text.is_empty() && "openui".starts_with(&lang.to_lowercase());
        if !ours && !maybe {
            continue;
        }
        // A card grows as it is written; whole, it must be right all through, else its source shows.
        let root = match writing {
            true => Parser::read(text, true).map(std::rc::Rc::new),
            false => ui.local(("openui", panel, &m.id, i, text), || Parser::read(text, false).map(std::rc::Rc::new)),
        };
        if root.is_none() && !writing {
            continue;
        }
        if start < i {
            link = ui.key(("slice", start), |ui| markdown::show(ui, &blocks[start..i], size)).or(link)
        }
        start = i + 1;
        let Some(root) = root else {
            if ours {
                let l = look(ui);
                ui.key(("openui", i), |ui| {
                    ui.row().w_fill().h(44).px(14).gap(8).items_center().rounded(12).border(1, edge(l)).children(|ui| {
                        ui.spinner();
                        ui.text(label("正在準備卡片…", "Drawing a card…")).text_size(13).text_color(l.dim);
                    });
                });
            }
            continue;
        };
        // By its words too: of a card written anew, what was picked would be something else.
        let mut h = DefaultHasher::new();
        text.hash(&mut h);
        let at = if writing { format!("{panel}/{}/{i}/writing", m.id) } else { format!("{panel}/{}/{i}/{:x}", m.id, h.finish()) };
        let (mut answer, mut claims) = (None, vec![]);
        for r in chat.messages.iter().filter(|r| r.from == "you" && r.reply_to.as_ref().is_some_and(|q| q.msg == m.id)) {
            let t = r.text.trim();
            let t = if t.starts_with('@') { t.split_once(char::is_whitespace).map_or(t, |(_, x)| x.trim()) } else { t };
            match t.strip_prefix('✋').and_then(|x| x.split_once([':', '：'])) {
                Some((_, name)) => claims.push(name.trim().to_owned()),
                None => answer = Some(t.to_owned()),
            }
        }
        // What was sent stands for the answer till that is there.
        let sent = format!("{at}/sent");
        if answer.is_some() {
            kept.retain(|key, _| !key.strip_prefix(&at).is_some_and(|s| s.is_empty() || s.starts_with([':', '/'])));
        } else if let Some(t) = kept.get(&sent).and_then(|s| s.pending) {
            match PENDING.checked_sub(t.elapsed()) {
                Some(left) => {
                    ui.request_repaint_after(left);
                    answer = kept.get(&sent).map(|s| s.value.clone());
                }
                None => drop(kept.remove(&sent)),
            }
        }
        let l = look(ui);
        let quote = if matches!(string(&root["kind"]), "Table" | "Tabs" | "Callout") { String::new() } else { string(&root["args"][0]).into() };
        let mut card = Card { kept: &mut *kept, l, th: ui.theme(), edge: edge(l), answer, claims, quote, send: None, writing, headed: false };
        // The human went on: a card that asks for nothing more folds.
        let after = chat.messages.iter().rposition(|x| x.from == "you") > chat.messages.iter().position(|x| x.id == m.id);
        ui.key(("openui", panel, &m.id, i), |ui| {
            // Black and white, as thin as its lines.
            let mut t = ui.theme();
            (t.accent, t.accent_hover, t.accent_active, t.accent_foreground) = (t.foreground, t.foreground, t.foreground, t.background);
            (t.border, t.border_strong) = (card.edge, card.edge);
            (t.field, t.field_focus) = (Some(t.background.alpha(0.0)), Some(t.foreground.alpha(0.4)));
            (t.radius, t.font_size, t.control_height, t.disabled_opacity) = (8.0, 13.5, 34.0, 0.45);
            ui.with_theme(t, |ui| card.whole(ui, &root, &at, after));
        });
        if let Some((choice, quote)) = card.send {
            let alias = chat.members.iter().find(|a| a.id == m.from).map(|a| a.alias.as_str()).unwrap_or_default();
            if !choice.starts_with('✋') {
                kept.insert(sent, State { value: choice.clone(), pending: Some(Instant::now()), ..State::default() });
            }
            let text = if alias.is_empty() { choice.clone() } else { format!("@{alias} {choice}") };
            acts.push(Act::Send(
                json!({"t":"ws_send","panel":panel,"text":text,"reply_to":m.id,"reply_quote":if quote.is_empty(){choice}else{quote}}),
            ));
            ui.request_repaint();
        }
    }
    markdown::show(ui, &blocks[start..], size).or(link)
}

/// The colour of a card's lines (`--line-mid` in ui/src/themes.ts).
fn edge(l: Look) -> Color {
    l.line_strong.alpha(l.line_strong.a * 0.55)
}

/// A button of a line around its words; `on`: what was picked.
fn press(ui: &mut Ui<'_>, words: &str, name: &str, on: bool, can: bool) -> bool {
    let (t, mut b) = (ui.theme(), ui.theme());
    (b.surface, b.control_height, b.font_size) = (t.background.alpha(0.0), 32.0, 13.0);
    if on {
        (b.border_strong, b.surface, b.disabled_opacity) = (t.foreground, t.foreground.alpha(0.08), 1.0);
    }
    ui.with_theme(b, |ui| ui.button(words).outline().aria_label(name).disabled(!can).clicked())
}

fn heading(ui: &mut Ui<'_>, text: &str) {
    if !text.is_empty() {
        ui.text(text).font_semibold().text_size(14.5).w_fill().selectable();
    }
}

fn pill(ui: &mut Ui<'_>, text: &str, ink: Color, edge: Color) {
    ui.row().px(9).py(1).rounded_full().border(1, edge).children(|ui| drop(ui.text(text).text_size(12).text_color(ink)));
}

/// How full: a thin line.
fn bar(ui: &mut Ui<'_>, h: f32, part: f64, ground: Color, ink: Color) {
    ui.canvas(Sizing::FILL, h).paint(|p| {
        let (w, h) = p.size();
        p.rounded(Rect::new(0., 0., w, h), h / 2., ground);
        let to = w * part.clamp(0., 1.) as f32;
        if to > 0. {
            p.rounded(Rect::new(0., 0., to.max(h), h), h / 2., ink);
        }
    });
}

impl Card<'_> {
    fn live(&self) -> bool {
        self.answer.is_none() && !self.writing
    }

    fn picked(&self, what: &str) -> bool {
        self.answer.as_deref() == Some(what)
    }

    fn say(&mut self, what: String) {
        self.send = Some((what, self.quote.clone()));
    }

    /// The card with what frames it: one that takes room has a head to fold it by.
    fn whole(&mut self, ui: &mut Ui<'_>, v: &Value, at: &str, after: bool) {
        let (l, edge, fg) = (self.l, self.edge, self.th.foreground);
        let kind = string(&v["kind"]);
        if weight(v) < 4 {
            let framed = matches!(kind, "Card" | "Steps" | "Checks" | "Diff" | "Form" | "Approve" | "Bars" | "Progress");
            let c = ui.column().w_fill().gap(10);
            let c = if framed { c.px(14).py(12).rounded(12).border(1, edge) } else { c };
            c.children(|ui| {
                self.draw(ui, v, at);
                self.other(ui, v);
            });
            return;
        }
        let fold = format!("{at}#fold");
        let open = self.writing || self.kept.get(&fold).and_then(|s| s.open).unwrap_or(self.live() && wants(v) || !after);
        ui.column().w_fill().rounded(12).border(1, edge).children(|ui| {
            let (_, r) = ui.row().w_fill().h(42).px(14).rounded(11).gap(8).items_center().hover(|s| s.bg(fg.alpha(0.04))).children_with_response(|ui| {
                ui.icon(if open { icons::DROPDOWN } else { icons::EXPAND }).size(13).text_color(l.dim);
                let name = title(v);
                let sum = if open && !matches!(kind, "Checks" | "Steps" | "Diff") { String::new() } else { summary(v, self.answer.as_deref()) };
                let t = ui.text(&name).font_semibold().text_size(13.5).truncate();
                if sum.is_empty() {
                    t.w_fill();
                } else {
                    drop(t);
                    ui.text(sum).text_size(12.5).text_color(l.dim).text_align(Align::End).truncate().w_fill();
                }
            });
            if r.clicked() && !self.writing {
                self.kept.insert(fold, State { open: Some(!open), ..State::default() });
                ui.request_repaint();
            }
            if open {
                ui.column().w_fill().px(14).pt(2).pb(14).gap(if kind == "Card" { 14 } else { 10 }).children(|ui| {
                    self.headed = !matches!(kind, "Tabs" | "Table");
                    self.draw(ui, v, at);
                    self.other(ui, v);
                });
            }
        });
    }

    /// An answer in words of the human's own: none of what there was to pick shows it.
    fn other(&self, ui: &mut Ui<'_>, v: &Value) {
        fn shown(v: &Value, a: &str) -> bool {
            match string(&v["kind"]) {
                "Choices" => kids(v, 1).iter().any(|o| o == a),
                "Compare" => kids(v, 1).iter().any(|o| o["args"][0] == a),
                "Approve" => a.starts_with(['✓', '✗']),
                "Ask" | "Form" => a.contains(':'),
                "Card" | "Tab" => kids(v, 1).iter().any(|x| shown(x, a)),
                "Tabs" => kids(v, 0).iter().any(|x| shown(x, a)),
                _ => false,
            }
        }
        if let Some(a) = self.answer.as_deref().filter(|a| wants(v) && !shown(v, a)) {
            ui.text(format_args!("✓ {a}")).w_fill().text_size(13).text_color(self.l.dim).selectable();
        }
    }

    /// Its title at the left, how much of it is done at the right.
    fn head(&self, ui: &mut Ui<'_>, v: &Value, headed: bool, ink: Color) {
        if headed {
            return;
        }
        ui.row().w_fill().gap(10).items_center().children(|ui| {
            ui.row().w_fill().children(|ui| heading(ui, string(&v["args"][0])));
            pill(ui, &summary(v, None), ink, if ink == self.l.dim { self.edge } else { ink.alpha(0.5) });
        });
    }

    fn draw(&mut self, ui: &mut Ui<'_>, v: &Value, at: &str) {
        let kind = string(&v["kind"]);
        let a = &v["args"];
        let items = list(&a[1]);
        let (l, edge, fg) = (self.l, self.edge, self.th.foreground);
        let headed = std::mem::take(&mut self.headed);
        let name = if headed { "" } else { string(&a[0]) };
        let small = 13.0;
        match kind {
            "Text" => drop(ui.text(string(&a[0])).w_fill().text_size(14).line_height(22).text_color(l.fg2).selectable()),
            "Callout" => {
                let (mark, ink) = match string(&a[0]) {
                    "warn" => ("!", l.warn),
                    "error" => ("×", l.err),
                    "success" => ("✓", l.ok),
                    _ => ("i", l.dim),
                };
                ui.row().w_fill().gap(10).px(12).py(10).items_start().rounded(10).border(1, edge).children(|ui| {
                    ui.row().size(18, 18).center().rounded_full().border(1, ink).children(|ui| drop(ui.text(mark).text_size(11).font_bold().text_color(ink)));
                    ui.text(string(&a[1])).w_fill().text_size(small).line_height(19).selectable();
                });
            }
            "Card" | "Tab" => {
                heading(ui, name);
                for (i, n) in items.iter().enumerate() {
                    ui.key(i, |ui| self.draw(ui, n, &format!("{at}/{i}")));
                }
            }
            "Tabs" => self.tabs(ui, list(&a[0]), at),
            "Choices" => {
                if !name.is_empty() {
                    ui.text(name).w_fill().text_size(14.5).selectable();
                }
                ui.flow().w_fill().gap(6).children(|ui| {
                    for item in items {
                        let o = string(item);
                        let on = self.picked(o);
                        if press(ui, &if on { format!("✓ {o}") } else { o.into() }, o, on, self.live()) {
                            self.say(o.into());
                        }
                    }
                });
            }
            "Compare" => {
                heading(ui, name);
                // As many beside each other as there is room for.
                let fit = ((ui.available_width() + 8.0) / 208.0) as usize;
                ui.grid_cols(fit.clamp(1, items.len().max(1)) as u32).gap(8).children(|ui| {
                    for (i, n) in items.iter().enumerate() {
                        ui.key(i, |ui| self.option(ui, &n["args"]));
                    }
                });
            }
            "Table" => {
                let run = |x: &Value| {
                    let text = if x.is_null() { String::new() } else { x.as_str().map_or_else(|| x.to_string(), str::to_owned) };
                    vec![Run { text, ..Run::default() }]
                };
                let n = list(&a[0]).len().min(32);
                let rows = std::iter::once(&a[0]).chain(items).map(|r| (0..n).map(|j| run(&r[j])).collect()).collect();
                ui.with_theme(self.th, |ui| markdown::show(ui, &[Block::Table(rows)], 14.0));
            }
            "Steps" => {
                self.head(ui, v, headed, l.dim);
                ui.column().w_fill().children(|ui| {
                    for (i, n) in items.iter().enumerate() {
                        ui.key(i, |ui| self.step(ui, &n["args"], i + 1 == items.len()));
                    }
                });
            }
            "Checks" => {
                self.head(ui, v, headed, if having(v, "fail") > 0 { l.err } else { l.dim });
                ui.column().w_fill().children(|ui| {
                    for (i, n) in items.iter().enumerate() {
                        let f = &n["args"];
                        let (mark, ink, words) = match string(&f[1]) {
                            "pass" => ("✓", l.ok, fg),
                            "fail" => ("✗", l.err, l.err),
                            "skip" => ("–", l.dim, l.dim),
                            _ => ("", l.dim, fg),
                        };
                        ui.key(i, |ui| {
                            if i > 0 {
                                ui.column().w_fill().h(1).bg(edge).children(|_| {});
                            }
                            ui.row().w_fill().gap(8).py(6).items_start().children(|ui| {
                                ui.row().size(18, 19).center().children(|ui| if mark.is_empty() { drop(ui.icon(icons::BUSY).size(12).text_color(ink)) } else { drop(ui.text(mark).text_size(small).text_color(ink)) });
                                ui.column().w_fill().gap(1).children(|ui| {
                                    ui.text(string(&f[0])).w_fill().text_size(small).line_height(19).text_color(words);
                                    if !string(&f[2]).is_empty() {
                                        ui.text(string(&f[2])).w_fill().text_size(12).text_color(l.dim).selectable();
                                    }
                                });
                            });
                        });
                    }
                });
            }
            "Diff" => {
                self.head(ui, v, headed, l.dim);
                ui.column().w_fill().gap(6).children(|ui| {
                    for (i, n) in items.iter().enumerate() {
                        let f = &n["args"];
                        let n = |i: usize| f[i].as_f64().unwrap_or(0.0).max(0.0);
                        let (add, del) = (n(1), n(2));
                        let part = if add + del > 0.0 { (5.0 * add / (add + del)).round() as usize } else { 0 };
                        ui.key(i, |ui| {
                            ui.row().w_fill().gap(10).items_center().children(|ui| {
                                ui.text(string(&f[0])).w_fill().mono().text_size(12.5).truncate();
                                ui.text(format_args!("+{add}")).tabular_nums(true).text_size(12.5).text_color(l.ok);
                                ui.text(format_args!("−{del}")).tabular_nums(true).text_size(12.5).text_color(l.err);
                                ui.row().gap(2).children(|ui| {
                                    for j in 0..5 {
                                        let c = if add + del == 0.0 { edge } else if j < part { l.ok } else { l.err };
                                        ui.column().size(8, 8).rounded(2).bg(c).children(|_| {});
                                    }
                                });
                            });
                            if !string(&f[3]).is_empty() {
                                ui.text(string(&f[3])).w_fill().text_size(12).text_color(l.dim);
                            }
                        });
                    }
                });
            }
            "Progress" => {
                let max = a[2].as_f64().filter(|m| *m > 0.0).unwrap_or(100.0);
                let now = a[1].as_f64().unwrap_or(0.0).clamp(0.0, max);
                ui.column().w_fill().gap(6).children(|ui| {
                    ui.row().w_fill().children(|ui| {
                        ui.text(string(&a[0])).w_fill().text_size(small);
                        let said = if max == 100.0 { format!("{now:.0}%") } else { format!("{now} / {max}") };
                        ui.text(said).text_size(small).text_color(l.dim);
                    });
                    bar(ui, 4.0, now / max, edge, fg);
                });
            }
            "Bars" | "Columns" | "Line" | "Pie" => {
                heading(ui, name);
                // Not before its last number is whole.
                if self.writing && kind != "Bars" {
                    ui.row().w_fill().h(if kind == "Pie" { 210 } else { 230 }).center().rounded(10).bg(fg.alpha(0.05)).children(|ui| drop(ui.spinner()));
                } else {
                    chart(ui, kind, a, l, edge, &self.th);
                }
            }
            "Ask" | "Form" => {
                heading(ui, name);
                match self.answer.clone() {
                    Some(answer) => self.filled(ui, items, kind == "Ask", &answer),
                    None => {
                        if let Some(text) = form(ui, a, kind == "Ask", self.kept, at, l, edge, self.live()) {
                            self.say(text);
                        }
                    }
                }
            }
            "Approve" => self.approve(ui, a, name, at),
            _ => {}
        }
    }

    fn tabs(&mut self, ui: &mut Ui<'_>, tabs: &[Value], at: &str) {
        let (l, edge, fg) = (self.l, self.edge, self.th.foreground);
        let mut now = self.kept.get(at).map_or(0, |s| s.tab).min(tabs.len().saturating_sub(1));
        ui.column().w_fill().children(|ui| {
            ui.flow().w_fill().gap(2).children(|ui| {
                for (i, t) in tabs.iter().enumerate() {
                    ui.key(i, |ui| {
                        ui.column().children(|ui| {
                            let mut th = ui.theme();
                            th.foreground = if i == now { fg } else { l.dim };
                            (th.font_size, th.control_height, th.radius) = (13.0, 32.0, 6.0);
                            if ui.with_theme(th, |ui| ui.button(string(&t["args"][0])).ghost().clicked()) {
                                now = i;
                                self.kept.entry(at.into()).or_default().tab = i;
                                ui.request_repaint();
                            }
                            ui.column().w_fill().h(2).bg(if i == now { fg } else { fg.alpha(0.0) }).children(|_| {});
                        });
                    });
                }
            });
            ui.column().w_fill().h(1).bg(edge).children(|_| {});
        });
        if self.kept.get(at).is_some_and(|s| s.tab == 0) {
            self.kept.remove(at);
        }
        if let Some(tab) = tabs.get(now) {
            ui.key(("tab", now), |ui| {
                for (i, n) in kids(tab, 1).iter().enumerate() {
                    ui.key(i, |ui| self.draw(ui, n, &format!("{at}/{now}/{i}")));
                }
            });
        }
    }

    fn option(&mut self, ui: &mut Ui<'_>, f: &Value) {
        let l = self.l;
        let name = string(&f[0]);
        let on = self.picked(name);
        ui.column().w_fill().h_fill().gap(5).px(12).py(10).rounded(10).border(1, if on { self.th.foreground } else { self.edge }).children(|ui| {
            ui.text(name).w_fill().font_semibold().text_size(14);
            if !string(&f[1]).is_empty() {
                ui.text(string(&f[1])).w_fill().text_size(12.5).line_height(18).text_color(l.dim);
            }
            ui.column().w_fill().pt(3).pb(5).gap(3).children(|ui| {
                for (j, sign) in [(2, "+"), (3, "−")] {
                    for (i, t) in list(&f[j]).iter().enumerate() {
                        ui.key((j, i), |ui| {
                            ui.row().w_fill().items_start().children(|ui| {
                                ui.row().w(14).children(|ui| drop(ui.text(sign).text_size(12.5).line_height(18).text_color(l.dim)));
                                ui.text(string(t)).w_fill().text_size(12.5).line_height(18);
                            });
                        });
                    }
                }
            });
            ui.spacer();
            let words = if on { format!("✓ {}", label("已選", "Picked")) } else { label("選這個", "Pick").into() };
            if press(ui, &words, &format!("{} {name}", label("選擇", "Pick")), on, self.live()) {
                self.say(name.into());
            }
        });
    }

    /// One of a line of them: a dot, joined to the next.
    fn step(&mut self, ui: &mut Ui<'_>, f: &Value, last: bool) {
        let (l, edge, fg) = (self.l, self.edge, self.th.foreground);
        let (name, status) = (string(&f[0]), string(&f[1]));
        let todo = !matches!(status, "done" | "doing" | "blocked");
        let mine = self.claims.iter().any(|c| c == name) || ui.local("claim", || None::<Instant>).is_some_and(|t| t.elapsed() < PENDING);
        let owner = if mine { label("你", "you") } else { string(&f[2]) };
        ui.row().w_fill().gap(11).items_stretch().children(|ui| {
            ui.column().w(17).items_center().children(|ui| {
                let ink = match status {
                    "done" | "doing" => fg,
                    "blocked" => l.warn,
                    _ => l.dim,
                };
                // Round the one at work, a ring.
                let halo = if status == "doing" { fg.alpha(0.16) } else { fg.alpha(0.0) };
                ui.row().size(17, 17).mt(1).center().rounded_full().bg(halo).children(|ui| {
                    let dot = ui.row().size(11, 11).rounded_full().border(1.5, ink);
                    let dot = if status == "done" { dot.bg(fg) } else { dot };
                    dot.children(|_| {});
                });
                if !last {
                    ui.column().w(1).h_fill().bg(edge).children(|_| {});
                }
            });
            ui.column().w_fill().gap(1).pb(if last { 0 } else { 12 }).children(|ui| {
                ui.row().w_fill().min_h(19).gap(8).items_center().children(|ui| {
                    ui.text(name).w_fill().text_size(13.5).line_height(19).text_color(if todo { l.dim } else { fg });
                    if !owner.is_empty() {
                        ui.text(owner).text_size(12).text_color(l.dim);
                    } else if todo && !self.writing {
                        let mut t = ui.theme();
                        (t.surface, t.foreground, t.control_height_sm, t.font_size_sm) = (fg.alpha(0.0), l.dim, 22.0, 12.0);
                        if ui.with_theme(t, |ui| ui.button(label("✋ 認領", "✋ Claim")).outline().small().clicked()) {
                            ui.local_mut("claim", || None, |s| *s = Some(Instant::now()));
                            self.send = Some((format!("✋ {}：{name}", label("認領", "Claim")), name.into()));
                        }
                    }
                });
                if !string(&f[3]).is_empty() {
                    ui.text(string(&f[3])).w_fill().text_size(12).line_height(17).text_color(l.dim);
                }
            });
        });
    }

    /// A form sent already, with what went.
    fn filled(&self, ui: &mut Ui<'_>, items: &[Value], ask: bool, answer: &str) {
        for (i, n) in items.iter().enumerate() {
            let f = &n["args"];
            let name = Some(string(&f[0])).filter(|s| !s.is_empty()).unwrap_or(string(&f[1]));
            let was = read_back(answer, name);
            ui.key(i, |ui| {
                ui.column().w_fill().gap(if ask { 8 } else { 3 }).children(|ui| {
                    if !ask {
                        ui.text(name).text_size(13).text_color(self.l.dim);
                        ui.text(if was.is_empty() { "—" } else { was }).w_fill().text_size(13.5).selectable();
                        return;
                    }
                    question(ui, f, self.l, self.edge);
                    let picks: Vec<&str> = was.split(", ").collect();
                    ui.flow().w_fill().gap(6).children(|ui| {
                        for o in list(&f[2]).iter().map(string) {
                            press(ui, o, o, picks.contains(&o), false);
                        }
                    });
                    let own: Vec<&str> = picks.into_iter().filter(|p| !p.is_empty() && !list(&f[2]).iter().any(|o| o == p)).collect();
                    if !own.is_empty() {
                        ui.text(own.join(", ")).w_fill().text_size(13).selectable();
                    }
                });
            });
        }
        ui.text(format_args!("✓ {}", label("已送出", "Sent"))).text_size(13).text_color(self.l.dim);
    }

    fn approve(&mut self, ui: &mut Ui<'_>, a: &Value, name: &str, at: &str) {
        heading(ui, name);
        if !string(&a[1]).is_empty() {
            ui.text(string(&a[1])).w_fill().text_size(14).line_height(22).text_color(self.l.fg2).selectable();
        }
        let yes = a[2].as_str().filter(|s| !s.is_empty()).unwrap_or(label("批准", "Approve"));
        let no = a[3].as_str().filter(|s| !s.is_empty()).unwrap_or(label("退回", "Reject"));
        let mut state = self.kept.remove(at).unwrap_or_default();
        if state.reject && self.live() {
            ui.row().w_fill().gap(6).items_center().children(|ui| {
                let sent = ui.text_input(&mut state.value).aria_label(label("原因", "Reason")).placeholder(label("原因（選填）", "Why (optional)")).w_fill().submitted();
                if press(ui, &format!("✗ {no}"), no, false, true) || sent {
                    let why = state.value.trim();
                    self.say(if why.is_empty() { format!("✗ {no}") } else { format!("✗ {no}：{why}") });
                }
                if press(ui, label("取消", "Cancel"), label("取消", "Cancel"), false, true) {
                    state = State::default();
                }
            });
        } else {
            let was = self.answer.clone().unwrap_or_default();
            ui.flow().w_fill().gap(6).children(|ui| {
                if press(ui, &format!("✓ {yes}"), yes, was.starts_with('✓'), self.live()) {
                    self.say(format!("✓ {yes}"));
                }
                if press(ui, &format!("✗ {no}"), no, was.starts_with('✗'), self.live()) {
                    state.reject = true;
                }
            });
            if let Some((_, why)) = was.strip_prefix('✗').and_then(|w| w.split_once('：')) {
                ui.text(why).w_fill().text_size(12.5).text_color(self.l.dim).selectable();
            }
        }
        if state.reject {
            self.kept.insert(at.into(), state);
        }
    }
}

fn question(ui: &mut Ui<'_>, f: &Value, l: Look, edge: Color) {
    ui.flow().w_fill().gap(8).items_center().children(|ui| {
        if !string(&f[0]).is_empty() {
            pill(ui, string(&f[0]), l.dim, edge);
        }
        ui.text(string(&f[1])).text_size(14);
        if f[3] == true {
            ui.text(label("可複選", "pick any")).text_size(12).text_color(l.dim);
        }
    });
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

/// Several questions or fields at once; what they come to, once it is sent: a line each.
#[allow(clippy::too_many_arguments)]
fn form(ui: &mut Ui<'_>, args: &Value, ask: bool, kept: &mut Kept, at: &str, l: Look, edge: Color, live: bool) -> Option<String> {
    let mut lines = vec![];
    let mut ready = true;
    for (i, n) in list(&args[1]).iter().enumerate() {
        ui.key(("field", i), |ui| {
            let mut state = kept.remove(&format!("{at}:{i}")).unwrap_or_default();
            let f = &n["args"];
            let kind = string(&f[1]);
            let name = if ask && string(&f[0]).is_empty() { kind } else { string(&f[0]) };
            let opts = list(&f[2]);
            let mut answer = vec![];
            ui.column().w_fill().gap(if ask { 8 } else { 5 }).pb(if ask { 6 } else { 0 }).children(|ui| {
                let lone = !ask && kind == "checkbox" && opts.is_empty();
                if ask {
                    question(ui, f, l, edge);
                } else if !lone {
                    ui.text(name).w_fill().text_size(13).text_color(l.dim);
                }
                if ask {
                    let multi = f[3] == true;
                    ui.flow().w_fill().gap(6).children(|ui| {
                        for (j, o) in opts.iter().map(string).enumerate() {
                            let on = state.chosen.contains(&j);
                            if press(ui, o, o, on, live) {
                                if !multi {
                                    state.chosen.clear();
                                    state.value.clear();
                                }
                                match on {
                                    true => state.chosen.retain(|&x| x != j),
                                    false => state.chosen.push(j),
                                }
                                ui.request_repaint();
                            }
                        }
                    });
                    let other = ui.text_input(&mut state.value).aria_label(name).placeholder(label("其他：自己寫", "Other: write your own")).w_fill();
                    if other.disabled(!live).changed() && !multi && !state.value.trim().is_empty() {
                        state.chosen.clear();
                    }
                    answer.extend(state.chosen.iter().map(|&j| string(&opts[j]).to_owned()));
                } else if lone {
                    let mut on = state.value == "1";
                    ui.checkbox(&mut on, name).disabled(!live);
                    state.value = if on { "1" } else { "" }.into();
                    answer.push(if on { label("是", "yes") } else { label("否", "no") }.to_owned());
                } else if kind == "checkbox" {
                    ui.flow().w_fill().gap(14).children(|ui| {
                        for (j, o) in opts.iter().enumerate() {
                            let mut on = state.chosen.contains(&j);
                            if ui.checkbox(&mut on, string(o)).disabled(!live).changed() {
                                state.chosen.retain(|&x| x != j);
                                if on {
                                    state.chosen.push(j)
                                }
                            }
                        }
                    });
                    answer.extend(state.chosen.iter().map(|&j| string(&opts[j]).to_owned()));
                } else if kind == "select" {
                    let choices: Vec<_> = opts.iter().map(|o| (string(o).to_owned(), string(o).to_owned())).collect();
                    ui.select(&mut state.value, &choices).aria_label(name).w_fill().disabled(!live);
                } else {
                    let hint = if kind == "date" { "YYYY-MM-DD" } else { string(&f[3]) };
                    let field = ui.text_input(&mut state.value).aria_label(name).placeholder(hint).w_fill().disabled(!live);
                    if kind == "textarea" {
                        field.multiline(3);
                    }
                }
                if (ask || kind != "checkbox") && !state.value.trim().is_empty() {
                    let s = state.value.trim();
                    let wrong = match kind {
                        _ if ask => "",
                        "number" if !s.parse::<f64>().is_ok_and(f64::is_finite) => label("請輸入數字", "Enter a number"),
                        "date" if !valid_date(s) => label("請輸入有效日期 YYYY-MM-DD", "Enter a valid date YYYY-MM-DD"),
                        _ => "",
                    };
                    if !wrong.is_empty() {
                        ready = false;
                        ui.text(wrong).text_size(12).text_color(l.err);
                    }
                    answer.push(s.to_owned());
                }
            });
            ready &= !ask || !answer.is_empty();
            lines.push(format!("{name}: {}", answer.join(", ")));
            if !state.chosen.is_empty() || !state.value.is_empty() {
                kept.insert(format!("{at}:{i}"), state);
            }
        });
    }
    let submit = args[2].as_str().filter(|s| !ask && !s.is_empty()).unwrap_or(label("送出", "Send"));
    press(ui, submit, &format!("{submit}{}", if ask { label("回答", " answers") } else { "" }), false, live && ready && !lines.is_empty()).then(|| lines.join("\n"))
}

/// The charts' colours, in their order (`--chart-*` in ui/src/look-claude.css).
fn hue(dark: bool, i: usize) -> Color {
    const ON_DARK: [u32; 8] = [0x3987e5, 0xd95926, 0x199e70, 0xc98500, 0xd55181, 0x008300, 0x9085e9, 0xe66767];
    const ON_LIGHT: [u32; 8] = [0x2a78d6, 0xeb6834, 0x1baf7a, 0xeda100, 0xe87ba4, 0x008300, 0x6250d6, 0xe34948];
    Color::hex(if dark { ON_DARK } else { ON_LIGHT }[i % 8])
}

/// A number as short as it can be said.
fn short(v: f64) -> String {
    match v.abs() {
        a if a >= 1e6 => format!("{}M", (v / 1e5).round() / 10.0),
        a if a >= 1e4 => format!("{}k", (v / 100.0).round() / 10.0),
        _ => format!("{}", (v * 100.0).round() / 100.0),
    }
}

/// A round step that goes into a range about four times.
fn stride(range: f64) -> f64 {
    let (raw, mut ten) = (range / 4.0, 1.0);
    if raw > 0.0 {
        ten = 10f64.powf(raw.log10().floor());
    }
    [1.0, 2.0, 5.0, 10.0].into_iter().map(|m| m * ten).find(|s| *s >= raw * 0.999).unwrap_or(ten * 10.0)
}

/// What each colour is, in the middle under a chart.
fn legend(ui: &mut Ui<'_>, l: Look, all: impl Iterator<Item = (Color, String, bool)>) {
    ui.flow().w_fill().gap_x(14).gap_y(4).justify_center().children(|ui| {
        for (i, (c, name, lit)) in all.enumerate() {
            ui.key(i, |ui| {
                ui.row().gap(6).items_center().children(|ui| {
                    ui.column().size(10, 10).rounded(3).bg(c).children(|_| {});
                    let t = ui.text(name).text_size(12);
                    if !lit {
                        t.text_color(l.dim);
                    }
                });
            });
        }
    });
}

fn chart(ui: &mut Ui<'_>, kind: &str, a: &Value, l: Look, edge: Color, th: &Theme) {
    let labels = list(&a[1]);
    let n = labels.len();
    let (dark, fg) = (th.is_dark(), th.foreground);
    let refuse = |ui: &mut Ui<'_>, why: &str| {
        ui.row().w_fill().p(14).rounded(10).border(1, edge).border_dashed().children(|ui| drop(ui.text(why).w_fill().text_size(13).text_color(l.dim)));
    };
    let num = |v: &Value| v.as_f64().filter(|x| x.abs() <= 1e30);
    let data = &a[2];
    if n == 0 {
        return refuse(ui, label("沒有可畫的資料", "Nothing to draw"));
    }
    if kind == "Bars" {
        let top = (0..n).filter_map(|i| num(&data[i])).fold(0., |m: f64, v| m.max(v.abs())).max(f64::MIN_POSITIVE);
        let wide = labels.iter().map(|s| string(s).chars().map(|c| if c as u32 >= 0x2e80 { 13.0 } else { 7.8 }).sum::<f32>()).fold(48.0, f32::max).min(180.0);
        ui.column().w_fill().gap(8).children(|ui| {
            for (i, name) in labels.iter().enumerate() {
                ui.key(i, |ui| {
                    ui.row().w_fill().gap(10).items_center().children(|ui| {
                        ui.row().w(wide + 2.0).children(|ui| drop(ui.text(string(name)).text_size(13).truncate()));
                        let v = num(&data[i]);
                        ui.column().w_fill().children(|ui| bar(ui, 8.0, v.unwrap_or(0.0).abs() / top, edge, if v < Some(0.0) { l.err } else { fg }));
                        ui.text(v.map_or("—".into(), short)).tabular_nums(true).text_size(13).text_color(l.dim);
                    });
                });
            }
        });
        return;
    }
    let pointer = ui.pointer();
    let (big, plain) = (Font::ui(18.), Font::ui(11.));
    if kind == "Pie" {
        let values: Vec<Option<f64>> = (0..n).map(|i| num(&data[i])).collect();
        if values.iter().flatten().any(|v| *v < 0.0) {
            return refuse(ui, label("圓餅圖不能有負值，請改用直條圖", "A pie can't have negative values: a column chart shows them"));
        }
        let sum: f64 = values.iter().flatten().sum();
        if values.contains(&None) || sum <= 0.0 {
            return refuse(ui, label("資料不完整，無法算出正確比例，所以不畫", "Some values are missing, so the shares wouldn't be true: not drawn"));
        }
        let mut all: Vec<(String, f64)> = labels.iter().zip(&values).map(|(s, v)| (string(s).to_owned(), v.unwrap_or(0.0))).collect();
        // The smallest go together past eight: a ninth colour isn't made up.
        if all.len() > 8 {
            all.sort_by(|a, b| b.1.total_cmp(&a.1));
            let rest = all.drain(7..).map(|x| x.1).sum();
            all.push((label("其他", "Other").into(), rest));
        }
        let mut over = None;
        ui.canvas(Sizing::FILL, 180).track_pointer().paint(|p| {
            let (w, h) = p.size();
            let (x, y) = (w / 2., h / 2.);
            let out = x.min(y) - 4.;
            let band = out * 0.34;
            let rect = p.response().rect();
            let angle = pointer.and_then(|(px, py)| {
                let (dx, dy) = (px - rect.x - x, py - rect.y - y);
                let r = dx.hypot(dy);
                (r < out + 4. && r > out - band).then(|| (dy.atan2(dx) + std::f32::consts::FRAC_PI_2).rem_euclid(std::f32::consts::TAU))
            });
            let mut start = 0.;
            for (i, (_, v)) in all.iter().enumerate() {
                let end = start + std::f32::consts::TAU * (v / sum) as f32;
                let on = angle.is_some_and(|t| start <= t && t < end);
                if on {
                    over = Some(i);
                }
                // Apart by a hair.
                let r = out - band / 2.;
                let gap = if all.len() > 1 { (1. / r).min((end - start) / 4.) } else { 0. };
                let (from, to) = (start + gap - std::f32::consts::FRAC_PI_2, end - gap - std::f32::consts::FRAC_PI_2);
                if to > from {
                    let mut path = Path::new();
                    path.move_to(x + r * from.cos(), y + r * from.sin());
                    path.arc((x, y), r, from, to);
                    p.stroke_path(&path, StrokeStyle::new(if on { band + 5. } else { band }), hue(dark, i));
                }
                start = end;
            }
            let (main, sub) = match over.map(|i| &all[i]) {
                Some((name, v)) => (short(*v), name.clone()),
                None => (short(sum), String::new()),
            };
            let mw = p.measure(big, &main);
            p.text(big, (x - mw / 2., y - if sub.is_empty() { 11. } else { 18. }), main, fg);
            if !sub.is_empty() {
                let sub = if sub.chars().count() > 9 { sub.chars().take(8).chain(['…']).collect() } else { sub };
                let sw = p.measure(plain, &sub);
                p.text(plain, (x - sw / 2., y + 5.), sub, l.dim);
            }
        });
        let share = |v: f64| (v / sum * 1000.0).round() / 10.0;
        legend(ui, l, all.iter().enumerate().map(|(i, (name, v))| (hue(dark, i), format!("{name}  {}%", share(*v)), over == Some(i))));
        return;
    }
    let series = list(data);
    let k = series.len();
    if k == 0 || k * n > 8192 {
        return refuse(ui, label("沒有可畫的資料", "Nothing to draw"));
    }
    let line = kind == "Line";
    let stack = !line && a[3] == true;
    let value = |j: usize, i: usize| num(&series[j]["args"][1][i]);
    let (mut min, mut max) = (0f64, 0f64);
    for i in 0..n {
        let (mut lo, mut hi) = (0f64, 0f64);
        for v in (0..k).filter_map(|j| value(j, i)) {
            if stack {
                lo += v.min(0.);
                hi += v.max(0.)
            } else {
                lo = lo.min(v);
                hi = hi.max(v)
            }
        }
        min = min.min(lo);
        max = max.max(hi);
    }
    if min == max {
        max = 1.
    }
    // From one round number to another.
    let each = stride(max - min);
    let (min, max) = ((min / each).floor() * each, (max / each).ceil() * each);
    let ticks: Vec<f64> = (0..=((max - min) / each).round() as usize).map(|i| min + i as f64 * each).collect();
    let mut over = None;
    ui.canvas(Sizing::FILL, 230).track_pointer().paint(|p| {
        let (w, h) = p.size();
        let left = ticks.iter().map(|t| p.measure(plain, &short(*t))).fold(0., f32::max) + 10.;
        if w < left + 20. {
            return;
        }
        let step = (w - left - 4.) / n as f32;
        let x = |i: usize| left + step * (i as f32 + 0.5);
        let y = |v: f64| 10. + (h - 36.) * ((max - v) / (max - min)) as f32;
        let r = p.response();
        if r.hovered() {
            over = pointer.map(|at| (at.0 - r.rect().x - left) / step).filter(|t| *t >= 0. && *t < n as f32).map(|t| t as usize);
        }
        for &t in &ticks {
            let zero = t.abs() < each / 1e6;
            p.line((left, y(t)), (w, y(t)), 1., if zero { edge } else { edge.alpha(edge.a * 0.5) });
            let s = if zero { "0".into() } else { short(t) };
            p.text(plain, (left - 8. - p.measure(plain, &s), y(t) - 8.), s, l.dim);
        }
        if let Some(i) = over {
            match line {
                true => p.line((x(i), 10.), (x(i), h - 26.), 1., l.dim),
                false => p.rect(Rect::new(x(i) - step / 2., 10., step, h - 36.), fg.alpha(0.05)),
            }
        }
        // As many of the names as fit beside each other.
        let cut = |s: &str| if s.chars().count() > 14 { s.chars().take(13).chain(['…']).collect() } else { s.to_owned() };
        let names: Vec<String> = labels.iter().map(|s| cut(string(s))).collect();
        let widest = names.iter().map(|s| p.measure(plain, s)).fold(0., f32::max) + 10.;
        for i in (0..n).step_by((widest / step).ceil().max(1.) as usize) {
            let tw = p.measure(plain, &names[i]);
            p.text(plain, ((x(i) - tw / 2.).clamp(0., (w - tw).max(0.)), h - 20.), &names[i], l.dim);
        }
        let mut sums = vec![[0f64; 2]; n];
        for j in 0..k {
            let c = hue(dark, j);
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
                            p.stroke_path(&path, StrokeStyle::new(2.), c);
                        } else {
                            p.line((px, py), pt, 2., c);
                        }
                    }
                    if n <= 24 || over == Some(i) {
                        let r = if over == Some(i) { 4. } else { 3. };
                        p.rounded(Rect::new(pt.0 - r, pt.1 - r, 2. * r, 2. * r), r, c);
                    }
                    prev = Some(pt);
                } else {
                    let base = &mut sums[i][usize::from(v < 0.)];
                    let beside = if stack { 1. } else { k as f32 };
                    let bw = (step * 0.7 / beside).min(36.);
                    let gap = if beside > 1. { (bw * 0.12).min(3.) } else { 0. };
                    let left = x(i) - bw * beside / 2. + if stack { 0. } else { j as f32 * bw };
                    let (from, to) = (y(*base), y(*base + v));
                    let round = if stack { 0. } else { 4f32.min((bw - gap) / 2.).min((to - from).abs()) };
                    let round = if v < 0. { [0., 0., round, round] } else { [round, round, 0., 0.] };
                    // Below nothing the same colour, lighter.
                    p.rounded(Rect::new(left + gap / 2., from.min(to), bw - gap, (to - from).abs()), round, if v < 0. { c.alpha(0.55) } else { c });
                    if stack {
                        *base += v
                    }
                }
            }
        }
    });
    if k > 1 || over.is_some() {
        let at = over.map(|i| (Color::hex(0).alpha(0.0), string(&labels[i]).to_owned(), false));
        let all = (0..k).map(|j| {
            let mut name = string(&series[j]["args"][0]).to_owned();
            if let Some(i) = over {
                name += &format!("  {}", value(j, i).map_or("—".into(), short));
            }
            (hue(dark, j), name, over.is_some())
        });
        legend(ui, l, at.into_iter().chain(all));
    } else {
        // Its line is there already: nothing moves when it is pointed at.
        legend(ui, l, (0..k).map(|j| (hue(dark, j), string(&series[j]["args"][0]).to_owned(), false)));
    }
    let lost = (0..k).flat_map(|j| (0..n).map(move |i| (j, i))).filter(|&(j, i)| value(j, i).is_none()).count();
    if lost > 0 {
        ui.text(format_args!("{} {lost}", label("沒有數值、沒有畫出來的：", "Left out, having no value:"))).text_size(12).text_color(l.dim);
    }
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
            assert!(Parser::read(bad, false).is_none(), "{bad}");
        }
        assert!(Parser::read(&format!("root = Card(\"x\",[{}])", vec!["Text(\"t\")"; 1100].join(",")), false).is_none());
    }
    #[test]
    fn openui_preserves_missing_values() {
        let v = Parser::read("root = Line(\"測試\",[\"a\",\"b\",\"c\"],[s],false)\ns = Series(\"x\",[-2,null,0])", false).unwrap();
        assert_eq!(v["args"][2][0]["args"][1], json!([-2, null, 0]));
    }
    #[test]
    fn a_card_being_written_is_one_at_every_letter() {
        for (n, src) in include_str!("openui_cases.txt").trim().split("\n\n").enumerate() {
            let whole = Parser::read(src, false).unwrap();
            assert_eq!(Parser::read(src, true).as_ref(), Some(&whole));
            let mut there = false;
            for (i, _) in src.char_indices() {
                let now = Parser::read(&src[..i], true);
                assert!(now.is_some() || !there, "{n}: gone again at {}", &src[..i]);
                there = now.is_some();
                assert!(now.is_none_or(|v| v["kind"] == whole["kind"]));
            }
            assert!(there);
        }
        let text = |s: &str| Parser::read(&format!("root = Text(\"{s}"), true).unwrap()["args"][0].clone();
        assert_eq!((text("a\\"), text("a\\u4e"), text("字")), (json!("a"), json!("a"), json!("字")));
        // What a list has is what is known; an argument not known keeps its place.
        let v = Parser::read("root = Card(what,[a,b,Te\na = Text(\"x\")", true).unwrap();
        assert_eq!((&v["args"][0], list(&v["args"][1]).len()), (&Value::Null, 1));
        assert_eq!(Parser::read("root = a\na = root", true), None);
    }
    #[test]
    fn a_statement_goes_on_over_lines() {
        let v = Parser::read("root = Table([\"a\"],[\n  [\"x = 1\"],\n  [\"y\"]\n])\n", false).unwrap();
        assert_eq!(v["args"][1], json!([["x = 1"], ["y"]]));
    }
    #[test]
    fn a_chart_goes_by_round_numbers() {
        assert_eq!([7.0, 40.0, 0.9, 1.0].map(stride), [2.0, 10.0, 0.5, 0.5]);
        assert_eq!([1234567.0, 12345.0, 1.256].map(short), ["1.2M", "12.3k", "1.26"]);
    }
}
