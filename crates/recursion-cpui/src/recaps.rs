//! Recaps: a chat put away up to a message, its card in Materials, the draft of its summary looked
//! over on it, and the read-only view of its messages (ui/src/RecapViews.tsx).

use crate::quote;
use crate::books::{Books, Chapter, Draft, Making, Mark, Recap, SUMMARY_MAX};
use crate::icons;
use crate::look::{clock, date, look, now, tool, tool_if, Look};
use crate::markdown::{self, Block};
use crate::model::{Chat, Msg};
use crate::view::{Act, Window};
use cpui::{Color, Ui};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use crate::sys::time::Duration;

/// Whose recaps the view reads: a chat's own, or, from Knowledge, those of any project.
#[derive(Debug, Clone, PartialEq)]
pub enum Of {
    Chat(String),
    Project(String),
}

/// The read-only view of a recap.
pub struct Reading {
    of: Of,
    id: u64,
    /// A message to begin at, until its chapter is known.
    at: Option<u64>,
    chapter: Option<usize>,
    query: String,
    lit: Vec<u64>,
    /// To be scrolled to, once it is there.
    go: bool,
    /// The messages shown, a run of one's tool calls together, and what of the recap they are.
    rows: Vec<Vec<usize>>,
    shown: Option<(usize, Option<usize>, String)>,
    read: HashMap<usize, Rc<Vec<Block>>>,
}

/// A chat to be put away, up to a message or as far as it goes.
#[derive(Debug, Clone)]
pub struct Asking {
    pub panel: String,
    pub upto: Option<u64>,
    pub shown: bool,
}

#[derive(Default)]
pub struct State {
    pub reading: Option<Reading>,
    pub asking: Option<Asking>,
    /// The cards unfolded.
    open: HashSet<u64>,
    /// Those archived, of this chat's and of the others'.
    archived: [bool; 2],
}

/// The day and time from the first message to the last.
fn span(r: &Recap) -> String {
    let ((m, d, ..), (n, e, ..)) = (date(r.start), date(r.end));
    if (m, d) == (n, e) { format!("{m}/{d} {}–{}", clock(r.start), clock(r.end)) } else { format!("{m}/{d} – {n}/{e}") }
}

pub fn elapsed(since: u64) -> String {
    let s = now().saturating_sub(since) / 1000;
    format!("{}:{:02}", s / 60, s % 60)
}

/// What a chapter's mark is, and its colour.
fn kind_of(m: &Mark, l: Look) -> (&'static str, Color) {
    match m.kind.as_str() {
        "decision" => (tr!("決定"), l.ok),
        "agent_decision" => (tr!("agent 決定（未經你確認）"), l.ok),
        "proposal" => (tr!("提議"), l.ok),
        _ => (tr!("待辦"), l.accent),
    }
}

/// What is known of a decision besides its words, in a line: who it came from, why, what it changed, its files.
fn facts(m: &Mark) -> String {
    let said = |k: &str| m.rest.get(k).and_then(Value::as_str).filter(|s| !s.is_empty());
    let num = |k: &str| m.rest.get(k).and_then(Value::as_u64);
    let list = |k: &str, f: &dyn Fn(&Value) -> Option<String>| m.rest.get(k).and_then(Value::as_array).map(|a| a.iter().filter_map(f).collect::<Vec<_>>().join("、")).filter(|s| !s.is_empty());
    let mut out = vec![];
    if m.kind == "decision" {
        // Neither known: nothing is said of who brought it up.
        match (num("proposed_at"), num("agreed_at")) {
            _ if m.rest.get("own").and_then(Value::as_bool) == Some(true) => out.push(tr!("你提的").to_string()),
            (Some(p), Some(a)) if p != a => out.push(tr!("agent 在 #{} 提議，你同意", p)),
            _ => {}
        }
    }
    out.extend(said("why").map(|w| tr!("為什麼：{}", w.trim_end_matches('。'))));
    out.extend(list("replaces", &|n| n.as_u64().map(|n| format!("#{n}"))).map(|n| tr!("取代 {}", n)));
    // Their names are enough here; the agents are told the whole path.
    out.extend(list("files", &|f| f.as_str().map(|f| f.rsplit('/').next().unwrap_or(f).to_string())).map(|f| tr!("檔案：{}", f)));
    out.join(" · ")
}

/// A chapter's words without the numbers of messages in them, where those lead nowhere.
pub fn uncited(desc: &str) -> String {
    pieces(desc).into_iter().filter_map(|(t, n)| n.is_none().then_some(t.trim_end())).collect()
}

/// A text in pieces: its words, and the messages it names (`[12]`).
fn pieces(desc: &str) -> Vec<(&str, Option<u64>)> {
    let (mut out, mut rest) = (Vec::new(), desc);
    let mut from = 0;
    while let Some(i) = rest[from..].find('[').map(|i| i + from) {
        let end = rest[i..].find(']').map(|e| e + i);
        match end.and_then(|e| Some((e, rest[i + 1..e].parse::<u64>().ok()?))) {
            Some((e, n)) => {
                if i > 0 {
                    out.push((&rest[..i], None));
                }
                out.push((&rest[i..=e], Some(n)));
                (rest, from) = (&rest[e + 1..], 0);
            }
            None => from = i + 1,
        }
    }
    if !rest.is_empty() {
        out.push((rest, None));
    }
    out
}

/// The message at the start of what is shown a term was read from: `<chat>:<number>`.
fn numbers(sources: &[String]) -> Vec<u64> {
    sources.iter().filter_map(|s| s.rsplit(':').next()?.parse().ok()).collect()
}

/// A small word with a line around it.
pub fn tag(ui: &mut Ui<'_>, text: &str, ink: Color, edge: Color) -> cpui::Response {
    ui.row().px(8).py(1).rounded_full().border(1, edge).children_with_response(|ui| drop(ui.text(text).text_size(11.5).text_color(ink).truncate())).1
}

/// A line that names what is under it.
pub fn section(ui: &mut Ui<'_>, l: Look, name: &str, n: usize) {
    ui.row().w_fill().pt(8).gap(6).items_center().children(|ui| {
        ui.text(name).text_size(12).font_semibold().text_color(l.dim);
        ui.text(n).text_size(12).text_color(l.dim);
    });
}

pub fn none(ui: &mut Ui<'_>, l: Look, text: &str) {
    ui.column().w_fill().py(20).px(8).items_center().children(|ui| drop(ui.text(text).text_size(12.5).text_color(l.dim)));
}

pub fn meter(ui: &mut Ui<'_>, l: Look, part: f32) {
    let w = ui.available_width();
    ui.row().w_fill().h(4).rounded_full().bg(l.sel).children(|ui| ui.column().w(w * part.clamp(0.0, 1.0)).h(4).rounded_full().bg(l.accent).children(|_| {}));
}

/// What a summary being written is at, in a line.
fn at_what(m: &Making) -> String {
    let Some(w) = &m.writing else { return tr!("準備中…").into() };
    let who = if w.model.is_empty() { format!("@{}", w.by) } else { w.model.clone() };
    match w {
        w if w.nth > 1 => tr!("{who} 正在修正草稿（第 {} 次）…", w.nth),
        w if w.chars > 0 => tr!("{who} 正在寫草稿 · 已寫 {} 字", crate::dash::num(w.chars as i64)),
        _ => tr!("{who} 正在讀 {} 則…", crate::dash::num((m.to - m.from.min(m.to) + 1) as i64)),
    }
}

/// How far it is, by about what a draft of this many messages comes to; it stops short until it is in.
fn part_of(m: &Making, count: u64) -> f32 {
    let chars = m.writing.as_ref().filter(|w| w.nth <= 1).map_or(0, |w| w.chars) as f32;
    (chars / (1500.0 + count as f32 * 2.5).clamp(2500.0, 10_000.0)).clamp(0.03, 0.95)
}

/// The first number and how many messages a chat put away up to `to` gives a recap.
pub fn stretch(chat: &Chat, upto: Option<u64>) -> Option<(u64, u64, usize)> {
    let to = upto.or_else(|| chat.messages.iter().rev().find(|m| !m.streaming).map(|m| m.seq))?;
    let from = chat.first.or(chat.messages.first().map(|m| m.seq))?;
    (to >= from).then(|| (from, to, chat.older + chat.messages.iter().filter(|m| m.seq >= from && m.seq <= to).count()))
}

/// Words of a draft that are changed in place: a box only while written in.
fn ed(ui: &mut Ui<'_>, l: Look, text: &mut String, size: f32, ink: Color, label: &str) {
    let mut th = ui.theme().with_font_size(size);
    th.foreground = ink;
    ui.column().w_fill().px(6).py(2).ml(-6).rounded(6).border(1, l.line.alpha(0.0)).hover(|s| s.border(1, l.line)).focus_within(|s| s.border(1, l.line_strong)).children(|ui| {
        ui.with_theme(th, |ui| drop(ui.text_input(text).unframed().w_fill().multiline(1).max_rows(12).aria_label(label)));
    });
    if text.contains('\n') {
        *text = text.replace('\n', " ");
    }
}

fn mark(ui: &mut Ui<'_>, l: Look, m: &Mark) {
    let (name, ink) = kind_of(m, l);
    ui.row().px(6).py(1).rounded(4).bg(ink.alpha(0.14)).children(|ui| drop(ui.text(name).text_size(10.5).font_semibold().text_color(ink)));
}

/// The draft, laid out as the recap will be, all its words to be changed.
fn draft(ui: &mut Ui<'_>, l: Look, by: &str, d: &mut Draft) {
    let ink = ui.theme().foreground;
    ui.column().w_fill().gap(5).children(|ui| {
        ui.text(tr!("{} 寫的草稿。點任何文字就能直接改，按 × 可以刪掉決定、待辦或名詞。", if by.is_empty() { "agent".into() } else { format!("@{by}") })).text_size(12).text_color(l.dim);
        ui.key("title", |ui| ed(ui, l, &mut d.title, 18.0, ink, tr!("標題")));
        ui.key("summary", |ui| ed(ui, l, &mut d.summary, 14.0, ink, tr!("摘要")));
        let n = d.summary.trim().chars().count();
        ui.row().w_fill().justify_end().children(|ui| drop(ui.text(format_args!("{n}/{SUMMARY_MAX}")).mono().text_size(11).text_color(if n > SUMMARY_MAX { l.err } else { l.dim })));
        section(ui, l, tr!("章節"), d.chapters.len());
        for (i, c) in d.chapters.iter_mut().enumerate() {
            ui.key(("chapter", i), |ui| {
                ui.column().w_fill().h(1).bg(l.line).children(|_| {});
                ui.row().w_fill().py(6).gap(10).items_start().children(|ui| {
                    ui.row().w(18).pt(5).justify_end().children(|ui| drop(ui.text(i + 1).mono().text_size(11.5).text_color(l.dim)));
                    ui.column().w_fill().gap(3).children(|ui| {
                        ui.key("name", |ui| ed(ui, l, &mut c.title, 13.5, ink, tr!("章節標題")));
                        ui.key("desc", |ui| ed(ui, l, &mut c.desc, 12.5, l.dim, tr!("章節說明")));
                        ui.text(format_args!("#{}–#{}", c.from, c.to)).mono().text_size(11).text_color(l.dim2);
                        let mut gone = None;
                        for (j, m) in c.marks.iter().enumerate() {
                            ui.key(("mark", j), |ui| {
                                ui.row().w_fill().gap(8).items_start().children(|ui| {
                                    mark(ui, l, m);
                                    ui.text(&m.text).text_size(12.5).line_height(19).w_fill();
                                    if tool(ui, icons::CLOSE.at(12.0), tr!("拿掉"), false).clicked() {
                                        gone = Some(j);
                                    }
                                });
                            });
                        }
                        if let Some(j) = gone {
                            c.marks.remove(j);
                        }
                    });
                });
            });
        }
        if !d.glossary.is_empty() {
            section(ui, l, tr!("名詞"), d.glossary.len());
        }
        let mut gone = None;
        for (i, t) in d.glossary.iter_mut().enumerate() {
            ui.key(("term", i), |ui| {
                ui.row().w_fill().gap(14).items_start().children(|ui| {
                    ui.column().w(110).children(|ui| ed(ui, l, &mut t.name, 12.5, ink, tr!("名詞")));
                    ui.column().w_fill().children(|ui| ed(ui, l, &mut t.desc, 12.5, l.dim, tr!("說明")));
                    if tool(ui, icons::CLOSE.at(12.0), tr!("拿掉"), false).clicked() {
                        gone = Some(i);
                    }
                });
            });
        }
        if let Some(i) = gone {
            d.glossary.remove(i);
        }
    });
}

/// The messages that a search finds, or those of a chapter, or all; tool calls of one in a row together.
fn rows(all: &[Msg], c: Option<&Chapter>, query: &str) -> Vec<Vec<usize>> {
    let q = query.trim().to_lowercase();
    let mut out: Vec<Vec<usize>> = Vec::new();
    for (i, m) in all.iter().enumerate().filter(|(_, m)| m.kind != "permission") {
        let in_it = if q.is_empty() { c.is_none_or(|c| m.seq >= c.from && m.seq <= c.to) } else { m.text.to_lowercase().contains(&q) || m.summary.to_lowercase().contains(&q) };
        if !in_it {
            continue;
        }
        match out.last_mut() {
            Some(l) if m.kind == "tool" && all[l[0]].kind == "tool" && all[l[0]].from == m.from => l.push(i),
            _ => out.push(vec![i]),
        }
    }
    out
}

impl Window {
    /// The recaps of a chat's project.
    pub fn recaps_of(&mut self, panel: &str) -> Option<Rc<Vec<Recap>>> {
        let acts = &mut self.acts;
        self.model.books.recaps.want(panel, || acts.push(Act::Quiet(json!({ "t": "recap_index", "panel": panel }))))
    }

    /// Opens a recap to read, at a message of it if one is given.
    pub fn read_recap(&mut self, ui: &mut Ui<'_>, of: Of, id: u64, at: Option<u64>) {
        self.recaps.reading = Some(Reading { of, id, at, chapter: None, query: String::new(), lit: vec![], go: false, rows: vec![], shown: None, read: HashMap::new() });
        ui.open_dialog("recap");
        ui.request_repaint();
    }

    /// Whether a chat is to be put away, up to where.
    pub fn archive_dialog(&mut self, ui: &mut Ui<'_>) {
        let Some(a) = self.recaps.asking.clone() else { return };
        let Some(chat) = self.model.chats.get(&a.panel) else { return };
        if !a.shown {
            ui.open_dialog("archive");
            self.recaps.asking = Some(Asking { shown: true, ..a.clone() });
            ui.request_repaint();
            return;
        }
        let busy: Vec<String> = chat.members.iter().filter(|m| !m.idle()).map(|m| format!("@{}", m.alias)).collect();
        let (title, text) = match stretch(chat, a.upto) {
            None => (tr!("沒有可以封存的訊息").to_string(), tr!("上一段回顧之後還沒有新的訊息。").to_string()),
            Some(_) if !busy.is_empty() => (tr!("現在還不能封存").into(), tr!("要等 {} 做完才能封存。", busy.join(" "))),
            Some((from, to, n)) => (tr!("封存 #{from}–#{to}（{n} 則）？"), tr!("訊息會從聊天移到回顧卡片，之後可以在卡片上總結。agent 的記憶不動，只會收到通知。").into()),
        };
        let can = busy.is_empty();
        let to = stretch(chat, a.upto).filter(|_| can).map(|s| s.1);
        if ui.alert_dialog("archive", &title).description(&text).cancel(tr!("取消")).confirm(if to.is_some() { tr!("封存") } else { tr!("知道了") }).confirmed() {
            if let Some(to) = to {
                self.acts.push(Act::Send(json!({ "t": "recap_clear", "panel": a.panel, "upto": to, "summarize": false, "compact": false })));
                self.know.chip = "recap".into();
                self.acts.push(Act::Materials(crate::materials::Tab::Know));
            }
        }
        if !ui.is_dialog_open("archive") {
            self.recaps.asking = None;
        }
    }

    /// In the bar, while a summary of this chat is written: how it goes, then that it is there.
    pub fn recap_status(&mut self, ui: &mut Ui<'_>, panel: &str) {
        let l = look(ui);
        let Some(m) = self.model.books.making.get_mut(panel) else { return };
        let range = format!("#{}–#{}", m.from, m.to);
        let (icon, words, ink) = if m.draft.is_some() {
            (icons::RECAP, tr!("總結草稿好了 · 看草稿").to_string(), l.accent)
        } else if !m.error.is_empty() {
            (icons::RECAP, tr!("總結沒寫成 · 打開").into(), l.err)
        } else {
            ui.request_repaint_after(Duration::from_secs(1));
            let w = m.writing.as_ref();
            let who = w.map_or(String::new(), |w| if w.model.is_empty() { format!("@{} ", w.by) } else { format!("{} ", w.model) });
            let chars = w.filter(|w| w.chars > 0).map_or(String::new(), |w| tr!(" · 已寫 {} 字", crate::dash::num(w.chars as i64)));
            (icons::BUSY, tr!("{who}正在總結 {range}{chars} · {}", elapsed(m.since)), l.dim)
        };
        let (_, r) = ui.row().h(24).px(7).gap(6).items_center().rounded(6).hover(|s| s.bg(l.lit(0.6))).children_with_response(|ui| {
            ui.icon(icon).size(13).text_color(ink);
            ui.text(&words).text_size(12).text_color(ink).truncate();
        });
        if r.clicked() {
            m.open = true;
            self.know.chip = "recap".into();
            self.acts.push(Act::Materials(crate::materials::Tab::Know));
        }
    }

    /// Materials' recaps: this chat's, then those of the project's other chats, only to read.
    pub fn recap_pane(&mut self, ui: &mut Ui<'_>, panel: &str, chat: &Chat, q: &str) {
        let l = look(ui);
        let Some(all) = self.recaps_of(panel) else { return none(ui, l, tr!("載入中…")) };
        let q = q.trim().to_lowercase();
        let mut found: Vec<&Recap> = all.iter().filter(|r| r.has(&q)).collect();
        found.sort_by_key(|r| std::cmp::Reverse(r.end));
        if found.is_empty() {
            return none(ui, l, if q.is_empty() { tr!("還沒有回顧。在訊息上按右鍵「封存到這裡」，把告一段落的對話封存成回顧卡片。") } else { tr!("沒有符合的回顧") });
        }
        let (mine, others): (Vec<&Recap>, Vec<&Recap>) = found.into_iter().partition(|r| r.chat == panel);
        let project = self.project_of(panel).map(|p| p.id.clone()).unwrap_or_default();
        let sorted = self.wiki_of(&project, panel).filter(|w| !w.items.is_empty()).map(|w| w.sorted_recaps.clone()).unwrap_or_default();
        for (k, (name, list)) in [(tr!("這個 chat"), mine), (tr!("其他 chat · 唯讀"), others)].into_iter().enumerate() {
            if k == 1 && list.is_empty() {
                continue;
            }
            section(ui, l, name, list.len());
            if list.is_empty() {
                ui.text(tr!("這個 chat 還沒有回顧。")).text_size(12.5).text_color(l.dim);
            }
            let (away, there): (Vec<&Recap>, Vec<&Recap>) = list.into_iter().partition(|r| r.hidden);
            for r in there {
                ui.key(("recap", r.id), |ui| self.recap_card(ui, l, panel, chat, r, sorted.contains(&r.id)));
            }
            if !away.is_empty() {
                let open = self.recaps.archived[k];
                if ui.key(("archived", k), |ui| ui.button(tr!("已封存 · {}", away.len())).icon(if open { icons::DROPDOWN } else { icons::EXPAND }).ghost().small().clicked()) {
                    self.recaps.archived[k] = !open;
                }
                if open {
                    for r in away {
                        ui.key(("recap", r.id), |ui| ui.column().w_fill().opacity(0.6).children(|ui| self.recap_card(ui, l, panel, chat, r, sorted.contains(&r.id))));
                    }
                }
            }
        }
    }

    fn recap_card(&mut self, ui: &mut Ui<'_>, l: Look, panel: &str, chat: &Chat, r: &Recap, sorted: bool) {
        let mine = r.chat == panel;
        let mut making = if mine && self.model.books.making.get(panel).is_some_and(|m| m.id == r.id) { self.model.books.making.remove(panel) } else { None };
        // One is written at a time.
        let busy = making.is_some() || self.model.books.making.contains_key(panel) || self.model.books.batches.contains_key(panel);
        let drafting = making.as_ref().is_some_and(|m| m.draft.is_some());
        let folds = drafting || r.summed();
        let open = if let Some(m) = making.as_ref().filter(|_| drafting) { m.open } else { self.recaps.open.contains(&r.id) };
        let mut gone = false;
        ui.column().w_fill().px(12).pt(10).rounded(10).border(1, l.line).bg(l.raised).children(|ui| {
            let over = quote::over(ui);
            let (_, head) = ui.row().w_fill().gap(6).items_center().children_with_response(|ui| {
                quote::grip(ui, over && mine, -12.0);
                ui.row().w(12).children(|ui| {
                    if folds {
                        ui.icon(if open { icons::DROPDOWN } else { icons::EXPAND }).size(12).text_color(l.dim);
                    }
                });
                ui.text(r.name()).text_size(13.5).font_semibold().truncate();
            });
            // This chat's own: `chat_read` reads no other's.
            quote::set_over(ui, over, &head);
            if mine {
                quote::drag(ui, &head, panel, &quote::of("recap", r.id, &r.name()), &r.name());
            }
            if head.clicked() && folds {
                match making.as_mut().filter(|_| drafting) {
                    Some(m) => m.open = !open,
                    None if open => drop(self.recaps.open.remove(&r.id)),
                    None => drop(self.recaps.open.insert(r.id)),
                }
            }
            ui.column().w_fill().pl(18).pt(4).gap(6).children(|ui| {
                if r.summed() {
                    let t = ui.text(&r.draft.summary).text_size(13).line_height(20).w_fill();
                    drop(if open { t } else { t.line_clamp(2) });
                } else {
                    for (k, t) in [&r.opening, &r.closing].into_iter().enumerate().filter(|(k, t)| !t.is_empty() && (*k == 0 || **t != r.opening)) {
                        ui.key(("end", k), |ui| drop(ui.text(tr!("{}「{t}」", if k == 0 { "" } else { "⋯" })).text_size(12).text_color(l.dim).truncate()));
                    }
                }
                if !r.draft.glossary.is_empty() {
                    ui.row().w_fill().gap(4).overflow_hidden().children(|ui| {
                        for (i, t) in r.draft.glossary.iter().take(5).enumerate() {
                            ui.key(("term", i), |ui| {
                                tag(ui, &t.name, l.dim, l.line);
                            });
                        }
                    });
                }
                if open && !drafting {
                    for (i, c) in r.draft.chapters.iter().enumerate() {
                        ui.key(("chapter", i), |ui| {
                            let over = quote::over(ui);
                            let (_, hit) = ui.row().w_fill().px(6).py(4).gap(8).rounded(6).hover(|s| s.bg(l.lit(0.6))).children_with_response(|ui| {
                                quote::grip(ui, over && mine, -5.0);
                                ui.text(i + 1).mono().text_size(11.5).text_color(l.dim);
                                ui.text(&c.title).text_size(12.5).w_fill();
                                ui.text(format_args!("#{}–#{}", c.from, c.to)).mono().text_size(11).text_color(l.dim);
                            });
                            quote::set_over(ui, over, &hit);
                            if mine {
                                quote::drag(ui, &hit, panel, &quote::part("recap", r.id, format_args!("{}-{}", c.from, c.to), &c.title), &c.title);
                            }
                            if hit.clicked() {
                                self.read_recap(ui, Of::Chat(panel.into()), r.id, Some(c.from));
                            }
                        });
                    }
                }
                if let Some(m) = &mut making {
                    if let Some(d) = m.draft.as_mut().filter(|_| m.open) {
                        ui.column().w_fill().h(1).bg(l.line).children(|_| {});
                        ui.key("draft", |ui| draft(ui, l, &m.by, d));
                    } else if !m.error.is_empty() {
                        ui.text(&m.error).text_size(12.5).text_color(l.err).w_fill();
                    } else if m.draft.is_none() {
                        ui.request_repaint_after(Duration::from_secs(1));
                        ui.text(format_args!("{} · {}", at_what(m), elapsed(m.since))).text_size(12.5);
                        meter(ui, l, part_of(m, r.count));
                    }
                }
            });
            ui.row().w_fill().pl(18).pt(6).children(|ui| {
                let mut about = tr!("{} · {} 則", span(r), r.count);
                if r.summed() {
                    about.push_str(&tr!(" · {} 章", r.draft.chapters.len()));
                }
                if !mine && !r.chat_label.is_empty() {
                    about.push_str(&format!(" · {}", r.chat_label));
                }
                let waits = if drafting { tr!("總結草稿好了") } else if !r.summed() && making.is_none() { tr!("還沒總結") } else { "" };
                ui.row().w_fill().min_w(0).gap(6).overflow_hidden().children(|ui| {
                    ui.text(&about).text_size(11.5).text_color(l.dim).truncate();
                    if !waits.is_empty() {
                        ui.text(waits).text_size(11.5).text_color(l.accent);
                    }
                });
            });
            ui.column().w_fill().pl(18).pt(8).children(|ui| ui.column().w_fill().h(1).bg(l.line).children(|_| {}));
            ui.row().w_fill().pl(18).py(6).gap(4).items_center().children(|ui| {
                ui.spacer();
                if !mine {
                    if tool(ui, icons::PREVIEW.at(15.0), tr!("看章節和原文"), false).clicked() {
                        self.read_recap(ui, Of::Chat(panel.into()), r.id, None);
                    }
                    return;
                }
                quote::button(ui, &mut self.acts, panel, quote::of("recap", r.id, &r.name()));
                if let Some(m) = &making {
                    if let Some(d) = &m.draft {
                        if ui.button(tr!("存檔")).primary().small().disabled(!d.ready()).clicked() {
                            self.acts.push(Act::Send(json!({ "t": "recap_save", "panel": panel, "id": r.id, "draft": d })));
                        }
                    } else if !m.error.is_empty() && ui.button(tr!("重新寫")).primary().small().clicked() {
                        self.acts.push(Act::Send(json!({ "t": "recap_summarize", "panel": panel, "id": r.id })));
                    }
                    if ui.button(if drafting { tr!("捨棄草稿") } else { tr!("取消") }).outline().small().clicked() {
                        self.acts.push(Act::Send(json!({ "t": "recap_cancel", "panel": panel })));
                        gone = true;
                    }
                } else if !r.summed() && ui.button(tr!("總結")).outline().small().disabled(busy).clicked() {
                    self.acts.push(Act::Send(json!({ "t": "recap_summarize", "panel": panel, "id": r.id })));
                }
                if tool(ui, icons::PREVIEW.at(15.0), if r.summed() { tr!("看章節和原文") } else { tr!("看原文") }, false).clicked() {
                    self.read_recap(ui, Of::Chat(panel.into()), r.id, None);
                }
                if making.is_some() {
                    return;
                }
                if r.summed() && tool_if(ui, icons::SUMMARIZE.at(15.0), if busy { tr!("正在寫一份總結，等它寫完或先取消") } else { tr!("重新總結") }, false, !busy).clicked() {
                    self.acts.push(Act::Send(json!({ "t": "recap_summarize", "panel": panel, "id": r.id })));
                }
                let latest = chat.recaps.iter().rev().find(|x| !x.deleted).is_some_and(|x| x.id == r.id);
                if tool_if(ui, icons::REWIND.at(15.0), if latest { tr!("還原到聊天：卡片會拿掉，總結也一起拿掉") } else { tr!("只能還原最新的一張回顧") }, false, latest).clicked() {
                    self.acts.push(Act::Send(json!({ "t": "recap_restore", "panel": panel, "id": r.id })));
                }
                let (icon, tip) = match (r.hidden, sorted) {
                    (true, _) => (icons::UNARCHIVE, tr!("放回清單")),
                    (_, true) => (icons::ARCHIVE, tr!("封存：從列表移除，它的決定已在 Wiki")),
                    _ => (icons::ARCHIVE, tr!("它的決定還沒整理進 Wiki，整理完才能封存")),
                };
                if tool_if(ui, icon.at(15.0), tip, false, r.hidden || sorted).clicked() {
                    self.acts.push(Act::Send(json!({ "t": "recap_hide", "panel": panel, "id": r.id, "hidden": !r.hidden })));
                }
                if tool(ui, icons::TRASH.at(15.0), tr!("永久刪除"), false).clicked() {
                    self.acts.push(Act::Sure {
                        title: tr!("永久刪除「{}」？", r.name()),
                        text: tr!("連原文一起刪掉，不能復原。").into(),
                        yes: tr!("刪除").into(),
                        then: json!({ "t": "recap_delete", "panel": panel, "id": r.id }),
                    });
                }
            });
        });
        if let Some(m) = making.filter(|_| !gone) {
            self.model.books.making.insert(panel.into(), m);
        }
    }

    /// The name of who wrote a message of a recap.
    fn writer(&self, chat: &str, from: &str) -> String {
        match from {
            "you" => tr!("你").into(),
            "system" => tr!("系統").into(),
            _ => {
                let known = self.model.chats.get(chat).and_then(|c| c.members.iter().find(|m| m.id == from).map(|m| &m.alias).or_else(|| c.former.get(from)));
                let known = known.or_else(|| self.model.roster.get(chat)?.iter().find(|m| m.id == from).map(|m| &m.alias));
                format!("@{}", known.map_or("agent", |a| a))
            }
        }
    }

    /// A recap to read: its chapters and terms at the left, the messages of the one picked at the right.
    pub fn recap_reader(&mut self, ui: &mut Ui<'_>) {
        let Some(mut v) = self.recaps.reading.take() else { return };
        let l = look(ui);
        let list = match &v.of {
            Of::Chat(p) => self.recaps_of(p).map(|all| all.iter().find(|r| r.id == v.id).cloned()),
            Of::Project(p) => self.knowledge().map(|k| k.recaps.iter().find(|r| r.project == *p && r.recap.id == v.id).map(|r| r.recap.clone())),
        };
        let (name, ask) = match &v.of {
            Of::Chat(p) => (p.clone(), json!({ "t": "recap_messages", "panel": p, "id": v.id })),
            Of::Project(p) => (format!("@{p}"), json!({ "t": "knowledge_recap_messages", "panel": format!("@{p}"), "project": p, "id": v.id })),
        };
        let Books { messages, .. } = &mut self.model.books;
        let acts = &mut self.acts;
        let msgs = messages.want(&format!("{name}/{}", v.id), || acts.push(Act::Quiet(ask)));
        ui.dialog("recap").pane(1100.0, 760.0).children(|ui| match list {
            None => none(ui, l, tr!("載入中…")),
            Some(None) => drop(ui.column().fill().center().gap(12).children(|ui| {
                ui.text(tr!("找不到這段回顧")).text_size(13).text_color(l.dim);
                if ui.button(tr!("關閉")).small().outline().clicked() {
                    ui.close_dialog("recap");
                }
            })),
            Some(Some(r)) => {
                if let Some(at) = v.at.take() {
                    v.chapter = r.draft.chapters.iter().position(|c| at >= c.from && at <= c.to);
                    (v.lit, v.go) = (vec![at], true);
                }
                // Said outright: a table wider than there is room for would widen it.
                let side = ui.available_width() - 331.0;
                ui.row().fill().items_stretch().children(|ui| {
                    ui.scroll().w(330).h_fill().px(18).py(20).gap(6).children(|ui| self.index_of(ui, l, &mut v, &r, msgs.as_deref()));
                    ui.column().w(1).h_fill().bg(l.line).children(|_| {});
                    ui.column().w(side).h_fill().overflow_hidden().children(|ui| self.messages_of(ui, l, &mut v, &r, msgs.as_deref()));
                });
            }
        });
        if ui.is_dialog_open("recap") && self.recaps.reading.is_none() {
            self.recaps.reading = Some(v);
        }
    }

    fn index_of(&mut self, ui: &mut Ui<'_>, l: Look, v: &mut Reading, r: &Recap, msgs: Option<&Vec<Msg>>) {
        ui.text(r.name()).text_size(16).font_bold().w_fill();
        let by = if r.by.is_empty() { String::new() } else { format!(" · @{}", r.by) };
        ui.text(tr!("{} · #{}–#{} · {} 則{by}", span(r), r.from, r.to, r.count)).text_size(11.5).text_color(l.dim).w_fill();
        ui.column().w_fill().px(10).py(8).gap(8).rounded(8).bg(l.lit(0.4)).children(|ui| {
            if r.summed() {
                return drop(ui.text(&r.draft.summary).text_size(13).line_height(20).w_fill());
            }
            ui.text(tr!("這段還沒總結：右邊是全部原文。")).text_size(13).text_color(l.dim).w_fill();
            if let Of::Chat(p) = &v.of {
                let busy = self.model.books.making.contains_key(p);
                if r.chat == *p && ui.button(tr!("總結")).outline().small().disabled(busy).clicked() {
                    self.acts.push(Act::Send(json!({ "t": "recap_summarize", "panel": p, "id": r.id })));
                }
            }
        });
        ui.text_input(&mut v.query).placeholder(tr!("搜尋這段對話")).small().w_fill();
        let q = v.query.trim().to_lowercase();
        // A search finds a chapter by its own words, or by a message in it.
        let hit = |c: &Chapter| {
            q.is_empty() || [&c.title, &c.desc].into_iter().chain(c.marks.iter().map(|m| &m.text)).any(|t| t.to_lowercase().contains(&q)) || msgs.is_some_and(|all| v.rows.iter().any(|x| all.get(x[0]).is_some_and(|m| m.seq >= c.from && m.seq <= c.to)))
        };
        let there: Vec<usize> = r.draft.chapters.iter().enumerate().filter(|(_, c)| hit(c)).map(|(i, _)| i).collect();
        section(ui, l, tr!("章節"), there.len());
        let mut go: Option<(Option<usize>, Vec<u64>)> = None;
        for i in there {
            let c = &r.draft.chapters[i];
            ui.key(("chapter", i), |ui| {
                let on = v.chapter == Some(i) && q.is_empty();
                ui.column().w_fill().rounded(8).when(on, |c| c.bg(l.sel)).children(|ui| {
                    let (_, r) = ui.row().w_fill().px(8).py(7).gap(8).items_start().rounded(8).when(!on, |r| r.hover(|s| s.bg(l.lit(0.5)))).children_with_response(|ui| {
                        ui.row().w(18).pt(2).justify_end().children(|ui| drop(ui.text(i + 1).mono().text_size(11.5).text_color(l.dim)));
                        ui.column().w_fill().gap(1).children(|ui| {
                            ui.text(&c.title).text_size(13).font_semibold().w_fill();
                            let marks = if c.marks.is_empty() || on { String::new() } else { tr!(" · {} 個重點", c.marks.len()) };
                            ui.text(format_args!("#{}–#{}{marks}", c.from, c.to)).text_size(11).text_color(l.dim);
                        });
                    });
                    if r.clicked() {
                        go = Some((Some(i), vec![]));
                    }
                    if !on {
                        return;
                    }
                    ui.column().w_fill().pl(34).pr(10).pb(10).gap(4).children(|ui| {
                        if !c.desc.is_empty() {
                            let cited = ui.rich_text::<u64>(|x| {
                                for (t, n) in pieces(&c.desc) {
                                    match n {
                                        Some(n) => drop(x.link(format_args!("#{n}"), n)),
                                        None => drop(x.text(t)),
                                    }
                                }
                            });
                            if let Some(n) = cited.text_size(12.5).line_height(19).text_color(l.dim).w_fill().clicked_key() {
                                go = Some((Some(i), vec![n]));
                            }
                        }
                        for (j, m) in c.marks.iter().enumerate() {
                            ui.key(("mark", j), |ui| {
                                let (_, r) = ui.row().w_fill().px(6).py(4).ml(-6).gap(8).items_start().rounded(6).hover(|s| s.bg(l.lit(0.9))).children_with_response(|ui| {
                                    mark(ui, l, m);
                                    let more = facts(m);
                                    ui.column().w_fill().gap(1).children(|ui| {
                                        ui.text(&m.text).text_size(12.5).line_height(18).w_fill();
                                        if !more.is_empty() {
                                            ui.text(&more).text_size(11.5).line_height(17).text_color(l.dim).w_fill();
                                        }
                                    });
                                    ui.text(format_args!("#{}", m.at)).mono().text_size(11).text_color(l.dim);
                                });
                                if r.clicked() {
                                    go = Some((Some(i), vec![m.at]));
                                }
                            });
                        }
                    });
                });
            });
        }
        if !r.draft.glossary.is_empty() {
            section(ui, l, tr!("名詞"), r.draft.glossary.len());
            ui.flow().w_fill().gap(5).children(|ui| {
                for (i, t) in r.draft.glossary.iter().enumerate() {
                    ui.key(("term", i), |ui| {
                        let (_, hit) = ui.row().px(8).py(2).gap(5).rounded(6).border(1, l.line).bg(l.raised).hover(|s| s.border(1, l.line_strong)).children_with_response(|ui| {
                            ui.text(&t.name).text_size(12);
                            ui.text(t.sources.len()).text_size(12).text_color(l.dim);
                        });
                        if hit.clicked() {
                            let at = numbers(&t.sources);
                            go = Some((at.first().and_then(|n| r.draft.chapters.iter().position(|c| n >= &c.from && n <= &c.to)), at));
                        }
                    });
                }
            });
        }
        if let Some((chapter, lit)) = go {
            (v.chapter, v.lit, v.go) = (chapter, lit, true);
            v.query.clear();
        }
    }

    fn messages_of(&mut self, ui: &mut Ui<'_>, l: Look, v: &mut Reading, r: &Recap, msgs: Option<&Vec<Msg>>) {
        let chapter = v.chapter.and_then(|i| r.draft.chapters.get(i));
        if let Some(all) = msgs {
            let want = (all.len(), v.chapter, v.query.trim().to_string());
            if v.shown.as_ref() != Some(&want) {
                v.rows = rows(all, chapter, &v.query);
                v.shown = Some(want);
            }
        }
        let searching = !v.query.trim().is_empty();
        ui.row().w_fill().h(48).pl(18).pr(12).gap(8).items_center().children(|ui| {
            let what = match (searching, v.chapter, chapter) {
                (true, ..) => tr!("找到 {} 則", v.rows.iter().map(Vec::len).sum::<usize>()),
                (_, Some(i), Some(c)) => format!("{}. {}", i + 1, c.title),
                _ => tr!("全部 {} 則", r.count),
            };
            ui.text(what).text_size(13).font_semibold().truncate();
            ui.spacer();
            if (searching || v.chapter.is_some()) && ui.button(tr!("看全部對話")).outline().small().clicked() {
                (v.chapter, v.query, v.lit) = (None, String::new(), vec![]);
            }
            if tool(ui, icons::CLOSE, tr!("關閉回顧"), false).clicked() {
                ui.close_dialog("recap");
            }
        });
        ui.column().w_fill().h(1).bg(l.line).children(|_| {});
        let Some(all) = msgs else {
            none(ui, l, tr!("載入中…"));
            return;
        };
        if v.rows.is_empty() {
            return none(ui, l, tr!("沒有訊息"));
        }
        if v.read.len() > 200 {
            v.read.clear();
        }
        let mut link = None;
        // A table takes what room its column has: that must not be as much as the table wants.
        let most = ui.available_width() - 32.0;
        ui.key((v.chapter, searching), |ui| {
            let (rows, read, lit) = (&v.rows, &mut v.read, &v.lit);
            let log = ui.list(rows.len()).fill().estimated_row_height(90).row_key(|i| all[rows[i][0]].seq).show(|ui, i| {
                let m = &all[rows[i][0]];
                let on = rows[i].iter().any(|k| lit.contains(&all[*k].seq));
                let mine = m.from == "you";
                ui.column().w_fill().px(16).py(4).children(|ui| {
                    ui.column().w_fill().max_w(most).px(10).py(8).gap(4).rounded(10).border(1, if on { l.accent } else { l.accent.alpha(0.0) }).when(mine, |c| c.bg(l.bubble)).children(|ui| {
                        ui.row().gap(8).items_center().children(|ui| {
                            let last = all[*rows[i].last().unwrap_or(&0)].seq;
                            let n = if last > m.seq { format!("#{}–#{last}", m.seq) } else { format!("#{}", m.seq) };
                            ui.text(n).mono().text_size(11.5).font_semibold();
                            ui.text(self.writer(&r.chat, &m.from)).text_size(11.5).text_color(l.dim);
                            ui.text(clock(m.ts)).text_size(11.5).text_color(l.dim);
                        });
                        if m.kind == "tool" {
                            for (j, k) in rows[i].iter().enumerate() {
                                ui.key(j, |ui| drop(ui.text(format_args!("› {} {}", all[*k].name, all[*k].summary)).mono().text_size(12).text_color(l.dim).truncate()));
                            }
                        } else if m.kind == "text" {
                            let blocks = read.entry(rows[i][0]).or_insert_with(|| Rc::new(markdown::parse(&m.text))).clone();
                            link = link.take().or(markdown::show(ui, &blocks, 13.5));
                        } else {
                            let what = [&m.title, &m.text, &m.summary].into_iter().find(|t| !t.is_empty()).map_or(m.kind.as_str(), |t| t);
                            ui.text(what).text_size(12.5).text_color(l.dim).line_clamp(4);
                        }
                    });
                });
            });
            if v.go {
                v.go = false;
                let to = lit.first().and_then(|n| rows.iter().position(|x| x.iter().any(|k| all[*k].seq >= *n))).unwrap_or(0);
                ui.set_top_row(&log, to, if to > 0 { -40.0 } else { 0.0 });
            }
        });
        if let Some(url) = link.filter(|u| u.starts_with("https://") || u.starts_with("http://")) {
            self.acts.push(Act::Page(url));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_decision_says_who_why_and_which_files() {
        let m = |v: Value| facts(&serde_json::from_value(v).unwrap());
        assert_eq!(m(json!({ "kind": "decision", "text": "x", "at": 9, "proposed_at": 7, "agreed_at": 9, "why": "比較好找。", "replaces": [3, 4], "files": ["a/b.rs", "c.rs"] })), "agent 在 #7 提議，你同意 · 為什麼：比較好找 · 取代 #3、#4 · 檔案：b.rs、c.rs");
        assert_eq!(m(json!({ "kind": "decision", "text": "x", "at": 9, "agreed_at": 9, "own": true })), "你提的");
        assert_eq!(m(json!({ "kind": "decision", "text": "x", "at": 9, "agreed_at": 9 })), "", "who brought it up isn't known");
        assert_eq!(m(json!({ "kind": "todo", "text": "x", "at": 9 })), "");
    }

    #[test]
    fn a_chapters_words_name_their_messages() {
        assert_eq!(pieces("改成 X [12]，又 [a] 好"), [("改成 X ", None), ("[12]", Some(12)), ("，又 [a] 好", None)]);
        assert_eq!(uncited("改成 X [12]，好 [3]"), "改成 X，好");
        assert_eq!(numbers(&["p:4".into(), "x".into()]), [4]);
    }

    #[test]
    fn the_messages_of_a_chapter_or_of_a_search_with_tool_calls_together() {
        let m = |seq: u64, kind: &str, text: &str| Msg { seq, kind: kind.into(), from: "a".into(), text: text.into(), ..Msg::default() };
        let all = [m(1, "text", "一"), m(2, "tool", ""), m(3, "permission", ""), m(4, "tool", ""), m(5, "text", "Two")];
        assert_eq!(rows(&all, None, ""), [vec![0], vec![1, 3], vec![4]]);
        assert_eq!(rows(&all, Some(&Chapter { from: 4, to: 5, ..Chapter::default() }), ""), [vec![3], vec![4]]);
        assert_eq!(rows(&all, Some(&Chapter { from: 1, to: 1, ..Chapter::default() }), "two"), [vec![4]], "a search looks everywhere");
    }
}
