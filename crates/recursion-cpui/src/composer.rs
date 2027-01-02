//! The box to write in: the words, who they go to, and what goes with them.

use crate::chat::WIDE;
use crate::icons;
use crate::look::{avatar, beside, lasts, look, now, tool, tool_if, Icon, Look};
use crate::model::{Chat, Member, Spell};
use crate::settings;
use crate::view::{Act, Draft, Window};
use cpui::{Align, FileDialog, Key, LineCap, Path, Place, Response, Side, StrokeStyle, Ui};
use base64::Engine;
use serde_json::{json, Value};
use std::collections::HashMap;

/// The names offered while one is written after an @.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Mention {
    /// Sent with no agent here to hear it: said by the box till there is one.
    need: bool,
    /// The byte the @ is at, up to the caret.
    at: std::ops::Range<usize>,
    pub names: Vec<String>,
    pick: usize,
    /// Escaped from, at this place: not offered again there.
    not: Option<usize>,
    /// The box takes the keyboard in the next frame.
    pub focus: bool,
    /// The list of who is here shows what kinds can be added.
    adding: bool,
    /// And its caret goes here; the end, if not said.
    caret: Option<usize>,
    /// Where the caret was, with nothing selected.
    stood: Option<usize>,
    /// Going back through what was sent: the chat, how many back, and the words as they were put in
    /// the box; changed, they are a draft of their own.
    past: Option<(String, usize, String)>,
}

impl Mention {
    /// The box takes the keyboard, its caret there.
    pub fn point(&mut self, at: usize) {
        (self.focus, self.caret) = (true, Some(at));
    }
}

/// An agent's mark in a thin ring that fills as its context does.
pub fn face(ui: &mut Ui<'_>, m: &Member) {
    let (used, fg) = (m.context(), ui.theme().foreground);
    ui.stack().size(34, 34).center().children(|ui| {
        ui.canvas(34, 34).pointer_events_none().paint(|p| {
            p.circle((17.0, 17.0), 15.9, 1.8, fg.alpha(0.14));
            if let Some(used) = used.filter(|u| *u > 0.0) {
                let (top, turn) = (-std::f32::consts::FRAC_PI_2, std::f32::consts::TAU);
                let mut path = Path::new();
                path.arc((17.0, 17.0), 15.0, top, top + turn * used.min(0.9999));
                p.stroke_path(&path, StrokeStyle::new(1.8).cap(LineCap::Round), fg);
            }
        });
        avatar(ui, &m.kind, 24);
    });
}

/// A line of the list of who is here. Not a menu's item, which would close the list when what can be
/// added is to take its place.
fn line(ui: &mut Ui<'_>, l: Look, icon: Icon, name: &str) -> Response {
    let (_, r) = ui.row().w_fill().h(32).px(8).gap(9).items_center().rounded(7).hover(|s| s.bg(l.sel)).children_with_response(|ui| {
        ui.row().w(16).center().children(|ui| drop(ui.icon(icon.at(15.0)).size(15)));
        ui.text(name).text_size(13.5);
    });
    r
}

/// Where the @ of the name being written at `caret` is.
fn naming(text: &str, caret: usize) -> Option<usize> {
    let before = text.get(..caret)?;
    let at = before.rfind('@')?;
    let start = !before[..at].chars().next_back().is_some_and(char::is_alphanumeric);
    let name = before[at + 1..].chars().all(|c| c.is_alphanumeric() || "_-.".contains(c));
    (start && name).then_some(at)
}

/// A text with a mark around what is selected of it, or taken off again; and what to select then.
fn mark(text: &str, sel: std::ops::Range<usize>, with: &str) -> (std::ops::Range<usize>, String, std::ops::Range<usize>) {
    let n = with.len();
    if text[..sel.start].ends_with(with) && text[sel.end..].starts_with(with) {
        return (sel.start - n..sel.end + n, text[sel.clone()].into(), sel.start - n..sel.end - n);
    }
    let new = format!("{with}{}{with}", &text[sel.clone()]);
    (sel.clone(), new, sel.start + n..sel.end + n)
}

/// The lines selected made a list, or no longer.
fn listed(text: &str, sel: std::ops::Range<usize>, numbers: bool) -> (std::ops::Range<usize>, String) {
    let from = text[..sel.start].rfind('\n').map_or(0, |i| i + 1);
    let to = text[sel.end..].find('\n').map_or(text.len(), |i| sel.end + i);
    let mark = |i: usize| if numbers { format!("{}. ", i + 1) } else { "- ".into() };
    let lines: Vec<&str> = text[from..to].split('\n').collect();
    let all = lines.iter().enumerate().all(|(i, l)| l.starts_with(&mark(i)));
    let new: Vec<String> = lines.iter().enumerate().map(|(i, l)| if all { l[mark(i).len()..].into() } else { mark(i) + l }).collect();
    (from..to, new.join("\n"))
}

/// What is sent of a draft.
pub fn message(panel: &str, d: &Draft) -> Value {
    let mut m = json!({ "t": "ws_send", "panel": panel, "text": d.text.trim() });
    if !d.files.is_empty() {
        m["files"] = json!(d.files);
    }
    if !d.spells.is_empty() {
        m["spells"] = d.spells.iter().map(|s| json!({ "name": s.name, "prompt": s.prompt })).collect();
    }
    if let Some(s) = &d.skill {
        m["skill"] = json!(s);
    }
    if !d.refs.is_empty() {
        m["refs"] = json!(d.refs);
    }
    if !d.asks.is_empty() {
        m["asks"] = json!(d.asks);
    }
    // Only the doubts still quoted in what is sent.
    let doubts: Vec<u64> = d.doubts.iter().copied().filter(|n| d.text.lines().any(|l| l.trim_start().strip_prefix('>').and_then(|l| l.trim_start().strip_prefix("↩#")).is_some_and(|l| l.split(|c: char| !c.is_ascii_digit()).next() == Some(&n.to_string())))).collect();
    if !doubts.is_empty() {
        m["doubts"] = json!(doubts);
    }
    m
}

pub fn picture(panel: &str, png: &[u8]) -> Value {
    json!({ "t": "image_paste", "panel": panel, "data": base64::engine::general_purpose::STANDARD.encode(png), "mime": "image/png" })
}

/// Who a drawing is asked of: the one named, else one at rest; none if there is nothing to draw, or
/// more than one is named.
fn artist(chat: &Chat, text: &str) -> Option<String> {
    let names = crate::model::named(text);
    let said = text.trim_start();
    let rest = said.strip_prefix('@').map_or(said, |r| r.split_once(char::is_whitespace).map_or("", |r| r.1));
    if names.iter().any(|n| *n != names[0]) || rest.trim().is_empty() {
        return None;
    }
    let mut there = chat.members.iter().filter(|m| !m.passing() && !m.muted);
    match names.first() {
        Some(n) => there.find(|m| m.alias.eq_ignore_ascii_case(n)),
        None => there.clone().find(|m| m.idle()).or_else(|| there.next()),
    }
    .map(|m| m.alias.clone())
}

/// The human's messages their agents haven't taken yet: each can come back to the box, or all go now.
pub fn queue(ui: &mut Ui<'_>, acts: &mut Vec<Act>, l: Look, chat: &Chat, panel: &str) {
    // Those that wait for the same agents stand together.
    let mut all: Vec<(Vec<&str>, Vec<&crate::model::Msg>)> = Vec::new();
    for w in &chat.waiting {
        let msgs = chat.messages.iter().filter(|m| m.from == "you" && w.msgs.contains(&m.id));
        let mut on: Vec<&str> = w.on.iter().map(String::as_str).collect();
        on.sort();
        match all.iter_mut().find(|a| a.0 == on) {
            Some(a) => a.1.extend(msgs),
            None => all.push((on, msgs.collect())),
        }
    }
    all.retain(|a| !a.1.is_empty());
    if all.is_empty() {
        return;
    }
    ui.scroll().w_fill().max_h(170).rounded(12).border(1, l.line).bg(l.raised).px(10).py(6).gap(2).children(|ui| {
        for (i, (on, msgs)) in all.iter().enumerate() {
            let who: Vec<String> = on.iter().map(|m| format!("@{}", chat.name(m))).collect();
            ui.row().h(22).gap(6).items_center().children(|ui| {
                ui.icon(icons::CLOCK).size(12).text_color(l.dim);
                ui.text(tr!("{} 則排隊中，等 {}", msgs.len(), who.join(tr!("、")))).text_size(12).text_color(l.dim);
            });
            for (j, m) in msgs.iter().enumerate() {
                ui.key(&m.id, |ui| {
                    ui.row().w_fill().h(28).pl(18).gap(4).items_center().children(|ui| {
                        let said = if m.text.trim().is_empty() { m.files.join(", ") } else { m.text.split_whitespace().collect::<Vec<_>>().join(" ") };
                        ui.row().w_fill().children(|ui| drop(ui.text(said).text_size(13).truncate()));
                        // Said to all in Parallel, another agent may have it already.
                        let given = chat.waiting.iter().any(|w| w.given.contains(&m.id));
                        if !given && ui.button(tr!("撤回")).ghost().small().clicked() {
                            acts.push(Act::Send(json!({ "t": "ws_unqueue", "panel": panel, "msg": m.id })));
                        }
                        // It sends all that waits: once.
                        if (i, j) == (0, 0) && ui.button(tr!("打斷並送出")).ghost().small().clicked() {
                            acts.push(Act::Send(json!({ "t": "ws_send_now", "panel": panel })));
                        }
                    });
                });
            }
        }
    });
}

/// What the agent of a card is on, over its box, and what it has in the background.
pub fn line_of(ui: &mut Ui<'_>, acts: &mut Vec<Act>, l: Look, chat: &Chat, panel: &str) {
    let (all, back) = (chat.doing(), chat.background());
    let (busy, ink) = (chat.active, ui.theme().foreground);
    if all.is_empty() && back.is_empty() {
        return;
    }
    ui.row().w_fill().h(24).pl(6).gap(8).items_center().children(|ui| {
        if busy {
            ui.spinner().size(12);
        }
        ui.row().w_fill().gap(6).items_center().children(|ui| {
            if let Some((_, what, step)) = all.first() {
                ui.text(what).text_size(12.5).text_color(if *step { ink } else { l.dim }).truncate();
            }
            if let Some((_, what, since)) = back.first() {
                in_background(ui, l, if all.is_empty() { "" } else { "· " }, (what, *since), None);
            }
        });
        if busy && tool(ui, icons::STOP.at(12.0).lit(), tr!("停止它"), false).clicked() {
            acts.push(Act::Send(json!({ "t": "ws_stop", "panel": panel })));
        }
    });
}

/// What an agent has in the background, for how long, and `end` after it. All but the name are one
/// text that keeps the room it needs: beside a long name all of a row would be made narrower.
fn in_background(ui: &mut Ui<'_>, l: Look, before: &str, (what, since): (&str, u64), end: Option<&str>) {
    ui.text(format_args!("{before}{what}")).text_size(12.5).text_color(l.dim).truncate();
    let mut rest = String::new();
    if since > 0 {
        ui.request_repaint_after(crate::sys::time::Duration::from_secs(1));
        rest = format!("· {}", lasts(now().saturating_sub(since)));
    }
    if let Some(end) = end {
        rest = format!("{rest} · {end}").trim_start().into();
    }
    if !rest.is_empty() {
        let room: f32 = rest.chars().map(|c| if c.is_ascii() { 7.5 } else { 12.5 }).sum();
        ui.row().min_w(room).children(|ui| drop(ui.text(rest).text_size(12.5).tabular_nums(true).text_color(l.dim)));
    }
}

/// Who is still at work, over the box: scrolling up never hides it. One with something in the
/// background has a line of its own, with what it is on; the others are on one together. What the
/// master asked another for is said where it asked it ([`Chat::asked_of`]).
fn busy_line(ui: &mut Ui<'_>, l: Look, chat: &Chat) {
    let (all, back) = (chat.doing(), chat.background());
    let (ground, ink) = (ui.theme().background, ui.theme().foreground);
    let rest: Vec<(Vec<&Member>, &str, bool)> = all.iter().map(|(who, what, step)| {
        (who.iter().copied().filter(|m| !back.iter().any(|b| b.0.id == m.id) && !chat.asked_of(m)).collect::<Vec<_>>(), what.as_str(), *step)
    }).filter(|x| !x.0.is_empty()).collect();
    for (i, (m, what, since)) in back.iter().enumerate() {
        ui.key(("background", &m.id), |ui| ui.row().w_fill().h(24).px(2).gap(8).items_center().children(|ui| {
            ui.row().size(20, 20).center().children(|ui| avatar(ui, &m.kind, 18));
            let on = all.iter().find(|x| x.0.iter().any(|w| w.id == m.id));
            if let Some((_, what, step)) = on {
                ui.text(format_args!("@{} {what}", m.alias)).text_size(12.5).text_color(if *step { ink } else { l.dim }).truncate();
            }
            let before = if on.is_some() { "· ".to_string() } else { format!("@{} ", m.alias) };
            let stops = i + 1 == back.len() && rest.is_empty() && !all.is_empty();
            in_background(ui, l, &before, (what, *since), stops.then(|| tr!("esc 全部停止")));
        }));
    }
    if rest.is_empty() {
        return;
    }
    ui.row().w_fill().h(24).px(2).gap(8).items_center().children(|ui| {
        ui.row().children(|ui| {
            for (i, m) in rest.iter().flat_map(|x| &x.0).enumerate() {
                ui.key(&m.id, |ui| ui.row().size(20, 20).ml(if i > 0 { -5 } else { 0 }).center().rounded_full().bg(ground).children(|ui| avatar(ui, &m.kind, 18)));
            }
        });
        for (i, (who, what, step)) in rest.iter().enumerate() {
            ui.key(i, |ui| {
                let names: Vec<String> = who.iter().map(|m| format!("@{}", m.alias)).collect();
                let dot = if i > 0 { "· " } else { "" };
                ui.text(format_args!("{dot}{} {what}", names.join(tr!("、")))).text_size(12.5).text_color(if *step { ink } else { l.dim }).truncate();
            });
        }
        ui.text(tr!("esc 全部停止")).text_size(12.5).text_color(l.dim);
    });
}

impl Window {
    /// Files dropped on a box: the daemon lets them in to its chat, and says so.
    pub fn take_files(&mut self, ui: &Ui<'_>, panel: &str, files: Vec<std::path::PathBuf>) {
        if self.far.is_some() {
            self.take_over(ui.waker(), panel, files);
        } else {
            let paths: Vec<_> = files.iter().map(|p| p.to_string_lossy()).collect();
            self.acts.push(Act::Send(json!({ "t": "files_grant", "panel": panel, "paths": paths })));
        }
    }

    /// Whether files dropped are for `panel`, and not for what is beside it or, a login, over it.
    pub fn takes_files(&self, panel: &str) -> bool {
        self.setup.as_ref().map(|s| s.0.as_str()).or(self.files_to.as_deref()).is_none_or(|p| p == panel)
    }

    pub fn composer(&mut self, ui: &mut Ui<'_>, panel: &str) {
        let l = look(ui);
        let away = self.away.is_some();
        let mine = self.takes_files(panel);
        let to_card = self.files_over.take().is_some();
        // Dropped on the window, wherever (of a divided one, on its part): the daemon lets them in to the chat and says so.
        if !std::mem::take(&mut self.dropped) && mine && !ui.dropped_files().is_empty() {
            let files = ui.dropped_files().to_vec();
            self.take_files(ui, panel, files);
        }
        let mut draft = self.drafts.remove(panel).unwrap_or_default();
        // Out of the model while the box is drawn: its parts change the window.
        let Some(chat) = self.model.chats.remove(panel) else { return };
        // Enter sends, Shift+Enter starts a line; while a word is being composed (注音) Enter is
        // the input method's and doesn't come here.
        let composing = !ui.input().preedit.is_empty();
        let speaking = self.speaking(panel);
        let mut chosen = None;
        if !self.mention.names.is_empty() && !composing {
            let n = self.mention.names.len();
            if ui.take_key(Key::Down) {
                self.mention.pick = (self.mention.pick + 1) % n;
            }
            if ui.take_key(Key::Up) {
                self.mention.pick = (self.mention.pick + n - 1) % n;
            }
            if ui.take_key(Key::Tab) || (!ui.input().shift && ui.take_key(Key::Enter)) {
                chosen = Some(self.mention.pick);
            }
            if ui.take_key(Key::Escape) {
                self.mention.not = Some(self.mention.at.start);
            }
        }
        if self.typing && !composing && self.mention.names.is_empty() {
            self.step_back(ui, panel, &chat, &mut draft.text);
        }
        // Where it begins again from; gone from the chat meanwhile, there is nothing to go back to.
        let back = self.rewinding.as_ref().filter(|r| r.0 == panel).map(|r| chat.messages.iter().position(|m| m.id == r.1));
        if back == Some(None) {
            self.acts.push(Act::Rewind(None));
        }
        let back = back.flatten();
        let enter = ui.input().keys.contains(&Key::Enter) && !ui.input().shift && !composing;
        let mut go = false;
        let most = (ui.window_size().1 * 0.6).max(160.0);
        let tall = if self.tall { most } else { self.prefs.box_high.min(most) };
        // Under one card or two it is as wide as they are.
        let (side, wide) = crate::cards::under(&chat, ui.available_width()).map_or((20.0, WIDE as f32), |w| (crate::cards::EDGE, w));
        ui.column().w_fill().px(side).pb(18).items_center().children(|ui| {
            ui.column().w_fill().max_w(wide).gap(6).children(|ui| {
                // In Parallel each card says it of its own.
                if !chat.mode.parallel {
                    busy_line(ui, l, &chat);
                    queue(ui, &mut self.acts, l, &chat, panel);
                }
                crate::stuck::over_box(ui, &mut self.acts, l, panel, &chat, &mut self.sent_back);
                if let Some(at) = back {
                    let n = chat.messages[at + 1..].iter().filter(|m| m.kind == "text").count();
                    ui.row().w_fill().h(30).px(10).gap(8).items_center().rounded(8).border(1, l.err.alpha(0.5)).children(|ui| {
                        ui.icon(icons::REWIND).size(13).text_color(l.err);
                        ui.text(tr!("從這則訊息重新開始")).text_size(12.5).font_semibold();
                        ui.text(tr!("這則和之後的 {n} 則訊息會被刪除 · 檔案變更不會復原")).text_size(12).text_color(l.dim).truncate();
                        ui.spacer();
                        if tool(ui, icons::CLOSE, tr!("取消 rewind（Esc）"), false).clicked() {
                            self.acts.push(Act::Rewind(None));
                        }
                    });
                }
                if chat.members.is_empty() && chat.begun() {
                    ui.row().w_fill().min_h(40).px(14).gap(10).items_center().rounded(12).border(1, l.line_strong.alpha(l.line_strong.a * 0.6)).children(|ui| {
                        ui.icon(icons::AGENTS).size(16).text_color(l.warn);
                        ui.text(tr!("現在沒有 agent，要加入 agent 才能送出。")).text_size(13.5).w_fill();
                    });
                }
                let (to, all) = chat.to(&draft.text);
                // (To its master as to everyone: what is by the box says so.)
                let usual = to.len() == 1 && chat.chief().is_some_and(|c| c.id == to[0].id);
                if !all && !usual && !draft.text.trim().is_empty() {
                    let who: Vec<String> = to.iter().map(|m| format!("@{}", m.alias)).collect();
                    ui.row().px(4).children(|ui| drop(ui.text(format_args!("→ {}", who.join(" "))).text_size(12).text_color(l.dim)));
                }
                let edge = l.line_strong;
                // In the dark the box shows by its ground alone until it is written in.
                let rest = if speaking { self.breath(ui.theme().foreground) } else { edge.alpha(if ui.theme().is_dark() { 0.0 } else { 0.7 }) };
                // In the gap over the box: dragged, how high it is; pressed twice, as its lines again.
                let handle = ui.row().w_fill().h(6).my(-6).children(|ui| ui.canvas(cpui::Sizing::FILL, 6).aria_role(cpui::accesskit::Role::Splitter).aria_label(tr!("輸入框的高度")).paint(|_| {}));
                if handle.hovered() || handle.pressed() {
                    ui.set_cursor(cpui::CursorIcon::ResizeVertical);
                }
                let mut high = 0.0;
                // Something of this chat on its way: the box says where it goes.
                let coming = crate::quote::coming(ui, panel, mine && !to_card);
                // Typed in as well: files from outside leave the keyboard where it is.
                let (rest, edge) = if coming { (l.accent, l.accent) } else { (rest, edge) };
                let (lists, whole) = ui.column().w_fill().bg(l.field).rounded(16).border(1, rest).focus_within(|s| s.border(1, edge)).px(8).pt(9).pb(7).gap(4).children_with_response(|ui| {
                    let mut format = None;
                    if self.formats {
                        ui.row().w_fill().px(4).gap(1).children(|ui| {
                            for f in [(icons::BOLD, tr!("粗體"), "**"), (icons::ITALIC, tr!("斜體"), "*"), (icons::STRIKE, tr!("刪除線"), "~~"), (icons::CODE, tr!("程式碼"), "`"), (icons::CODE_BLOCK, tr!("程式碼區塊"), "```"), (icons::BULLETS, tr!("清單"), "-"), (icons::NUMBERS, tr!("編號清單"), "1.")] {
                                if ui.key(f.1, |ui| tool(ui, f.0, f.1, false)).clicked() {
                                    format = Some(f.2);
                                }
                            }
                        });
                        ui.column().w_fill().h(1).bg(l.line).children(|_| {});
                    }
                    self.with_it(ui, panel, &mut draft, l);
                    // As the line above says; not the one that ends a word of an input method. Before
                    // the box, which would let go of the keyboard with it.
                    if self.typing && !composing && back.is_some() && ui.take_key(Key::Escape) {
                        self.acts.push(Act::Rewind(None));
                    }
                    if self.typing && !composing && !away && chat.members.iter().any(|m| !m.idle()) && ui.take_key(Key::Escape) {
                        self.acts.push(Act::Send(json!({ "t": "ws_stop", "panel": panel })));
                    }
                    let input = ui.row().w_fill().px(7).children(|ui| {
                        if speaking {
                            return self.spoken(ui, &draft.text, tall, l);
                        }
                        let mut th = ui.theme().with_font_size(15);
                        th.muted_foreground = l.dim2;
                        ui.with_theme(th, |ui| {
                            let input = ui.text_input(&mut draft.text).placeholder(if chat.mode.parallel { tr!("廣播給所有 agent（@ 誰就只給誰）").to_string() } else if let Some(m) = chat.chief() { tr!("傳訊息（沒有 @ 就給 @{}；Enter 送出，Shift+Enter 換行）", m.alias) } else { tr!("傳訊息（沒有 @ 就問全部 agent；Enter 送出，Shift+Enter 換行）").to_string() }).unframed().w_fill();
                            // Of several chats on screen, the one in use.
                            let input = if self.open.as_deref() == Some(panel) { input.autofocus() } else { input };
                            if tall > 0.0 { input.multiline(1).h(tall).response() } else { input.multiline(1).max_rows(10).response() }
                        })
                    });
                    if !speaking && std::mem::take(&mut self.mention.focus) {
                        ui.focus(&input);
                        let to = self.mention.caret.take().unwrap_or(draft.text.len());
                        ui.select_text(&input, to..to);
                    }
                    high = input.rect().h;
                    self.typing = input.focused();
                    if self.typing {
                        self.mention.stood = ui.text_selection(&input).map(|s| s.range()).filter(|r| r.is_empty()).map(|r| r.start);
                    }
                    // A picture on the clipboard: the daemon keeps it, and it comes back as a file of the chat's.
                    if input.pasted() && !away {
                        if let Some(png) = ui.clipboard_image().map(|i| i.into_png()) {
                            self.acts.push(Act::Send(picture(panel, &png)));
                        }
                    }
                    if enter && input.changed() {
                        if let Some(at) = ui.text_selection(&input).map(|s| s.range().start).filter(|&at| at > 0 && draft.text.as_bytes().get(at - 1) == Some(&b'\n')) {
                            draft.text.remove(at - 1);
                            go = true;
                        }
                    }
                    self.offer(ui, &input, &chat, &draft.text);
                    if let Some(f) = format {
                        reformat(ui, &input, &draft.text, f);
                    }
                    let lists = ui.row().w_fill().h(32).gap(1).items_center().children(|ui| {
                        let lists = if speaking {
                            let here = self.open.as_deref() == Some(panel) && !ui.is_dialog_open("settings");
                            self.wave(ui, l, here);
                            None
                        } else {
                            // What there is no room for goes, the buttons done without most easily first.
                            let (modes, w) = (self.has_modes(panel, &chat), handle.rect().w);
                            let faces = if w < 320.0 { 1 } else { 4 };
                            let beside = 130.0 + 12.0 * chat.members.len().clamp(1, faces) as f32 + if chat.mode.parallel { 112.0 } else if modes { 46.0 } else { 0.0 };
                            let lists = self.tools(ui, panel, &draft, ((w - beside) / 33.0).max(0.0) as usize);
                            if modes {
                                ui.column().w(1).h(18).mx(if w < 320.0 { 1 } else { 6 }).bg(l.line_strong).children(|_| {});
                                self.mode_switch(ui, panel, &chat);
                            }
                            ui.spacer();
                            if chat.members.is_empty() && (self.mention.need || draft.ready()) {
                                ui.text(tr!("要加入 agent 才能送出")).text_size(12.5).text_color(if self.mention.need { l.accent } else { l.dim }).truncate();
                            }
                            self.members(ui, panel, &chat, &draft.text, faces, l);
                            let at = self.mention.stood.filter(|_| self.open.as_deref() == Some(panel)).unwrap_or(draft.text.len());
                            if w - beside >= 99.0 {
                                self.microphone(ui, panel, at);
                            }
                            Some(lists)
                        };
                        ui.row().w(4).children(|_| {});
                        let empty = speaking || chat.members.is_empty() || !draft.ready() && self.files_coming(panel) == 0 && self.marking_for(panel).1 == 0;
                        let mut th = ui.theme();
                        (th.radius, th.control_height_sm, th.font_size_sm) = (16.0, 32.0, 14.0);
                        ui.with_theme(th, |ui| {
                            if chat.active && empty && !speaking {
                                if ui.button(tr!("停止")).icon(icons::STOP).icon_only().small().tooltip(tr!("停止所有 agent")).clicked() {
                                    self.acts.push(Act::Send(json!({ "t": "ws_stop", "panel": panel })));
                                }
                            } else {
                                let send = ui.button(tr!("送出")).icon(icons::UP).icon_only().small();
                                go |= if empty { send.disabled(true).tooltip(tr!("送出（Enter）")).clicked() } else { send.primary().disabled(away).tooltip(tr!("送出（Enter）")).clicked() };
                            }
                        });
                        lists
                    });
                    if let Some(i) = chosen {
                        self.write_name(ui, &input, i);
                    }
                    lists
                });
                let mut target = ui.drop_target::<crate::quote::Carried>(&whole);
                if target.payload().is_some_and(|c| c.panel == panel) {
                    if let Some(c) = target.drop() {
                        self.acts.push(Act::Quoted { panel: c.panel, what: c.what });
                    }
                }
                if handle.double_clicked() {
                    (self.prefs.box_high, self.tall) = (0.0, false);
                } else if let (true, false, Some((_, y))) = (handle.pressed(), ui.input().pressed, ui.pointer()) {
                    let to = (whole.rect().y + high - y - 3.0).clamp(40.0, most).round();
                    // Pressed and not moved, it stays as it was.
                    if (to - high).abs() > if self.prefs.box_high > 0.0 { 1.0 } else { 4.0 } {
                        (self.prefs.box_high, self.tall) = (to, false);
                        ui.request_repaint();
                    }
                }
                if let Some(lists) = lists {
                    self.lists(ui, lists, &whole, panel, &mut draft, l);
                }
                // Its edges are the box too.
                self.mention.focus |= whole.clicked();
                if !self.mention.names.is_empty() {
                    if let Some(name) = self.names(ui, &whole, &chat, l) {
                        let new = format!("@{name} ");
                        let at = std::mem::take(&mut self.mention).at;
                        self.mention.caret = Some(at.start + new.len());
                        self.mention.focus = true;
                        draft.text.replace_range(at, &new);
                        ui.request_repaint();
                    }
                }
            });
        });
        let mut go = go;
        if chat.members.is_empty() {
            if std::mem::take(&mut go) && !away {
                // The words stay; where one is added is there.
                self.mention.need = true;
                if self.materials != Some(crate::materials::Tab::Set) {
                    self.acts.push(Act::ChatSettings(panel.into()));
                }
            }
        } else {
            self.mention.need = false;
        }
        let drawing = go && draft.spells.iter().any(|s| s.name.eq_ignore_ascii_case("draw"));
        if drawing {
            // One agent draws, on the board that is open.
            match artist(&chat, &draft.text) {
                Some(who) if !away => {
                    if crate::model::named(&draft.text).is_empty() {
                        draft.text = format!("@{who} {}", draft.text.trim_start());
                    }
                    self.boards.insert(panel.into());
                }
                Some(_) => {}
                None => (go, _) = (false, self.acts.push(Act::Say(tr!("請描述要畫的內容，並指定一位可用的 Agent").into()))),
            }
        }
        // A page being drawn on goes too, as it is now.
        if go && !away && self.marking_for(panel).0 > 0 {
            self.drafts.insert(panel.into(), draft);
            go = self.marked_for(panel);
            draft = self.drafts.remove(panel).unwrap_or_default();
        }
        if go && !away && (draft.ready() || self.files_coming(panel) > 0) {
            let mut from = None;
            if back.is_some() {
                from = self.rewinding.take().map(|r| r.1);
                self.held = None;
            }
            self.send_draft(panel, std::mem::take(&mut draft), from, &chat);
            // Set up and begun: the room is the chat's.
            if !chat.begun() && self.materials == Some(crate::materials::Tab::Set) {
                self.materials = None;
            }
        }
        self.drafts.insert(panel.into(), draft);
        self.model.chats.insert(panel.into(), chat);
    }

    /// Up in an empty box: what was sent last, and before that with each more; Down goes the other way.
    /// Never over a draft, and within a text of several lines the arrows go through them first.
    fn step_back(&mut self, ui: &mut Ui<'_>, panel: &str, chat: &Chat, text: &mut String) {
        self.mention.past.take_if(|(p, _, t)| p != panel || t != text);
        let now = self.mention.past.as_ref().map(|p| p.1);
        let i = ui.input();
        if i.shift || !(i.keys.contains(&Key::Up) || i.keys.contains(&Key::Down)) || (now.is_none() && !text.is_empty()) {
            return;
        }
        let Some(caret) = self.mention.stood.filter(|c| text.is_char_boundary(*c)).or(text.is_empty().then_some(0)) else { return };
        let mut sent: Vec<&str> = chat.messages.iter().filter(|m| m.from == "you" && m.kind == "text" && !m.text.trim().is_empty()).map(|m| m.text.as_str()).collect();
        sent.dedup();
        let to = if !text[..caret].contains('\n') && !sent.is_empty() && ui.take_key(Key::Up) {
            Some(now.map_or(0, |n| n + 1).min(sent.len() - 1))
        } else if let Some(n) = now.filter(|_| !text[caret..].contains('\n') && ui.take_key(Key::Down)) {
            n.checked_sub(1)
        } else {
            return;
        };
        *text = to.and_then(|n| sent.iter().rev().nth(n)).map_or(String::new(), |s| s.to_string());
        self.mention.past = to.map(|n| (panel.into(), n, text.clone()));
        (self.mention.focus, self.mention.caret) = (true, None);
    }

    /// What goes with the words: files, spells, a Skill. Each is taken off by a click.
    pub fn with_it(&mut self, ui: &mut Ui<'_>, panel: &str, d: &mut Draft, l: Look) {
        let marking = self.marking_for(panel).1;
        if d.files.is_empty() && d.spells.is_empty() && d.skill.is_none() && d.refs.is_empty() && d.asks.is_empty() && marking == 0 {
            return;
        }
        let root = self.root_of(panel);
        let (mut gone, mut seek) = (Vec::new(), false);
        ui.flow().w_fill().px(6).gap(6).children(|ui| {
            let media = &mut self.media;
            let markup = &self.markup;
            let mut again = None;
            // A picture is seen, not named; its cross always there, as nothing else says it can go.
            let mut picture = |ui: &mut Ui<'_>, f: &str| {
                ui.key(("picture", f), |ui| {
                    let mut off = false;
                    let shown = ui.stack().children(|ui| {
                        let (shown, pressed) = media.chip(ui, f, &root, (120.0, 60.0));
                        let drawn = markup.can_again(f);
                        if pressed && drawn {
                            again = Some(f.to_string());
                        } else if pressed {
                            media.look_at(crate::media::Share::of(f, f).into_iter().collect(), 0, panel, &root);
                        }
                        if shown {
                            let name = f.rsplit('/').next().unwrap_or(f);
                            let ink = ui.theme().foreground;
                            let (_, r) = ui.row().absolute().top(4).right(4).size(18, 18).center().rounded_full().bg(l.raised).border(1, l.line_strong).hover(|s| s.bg(l.sel)).children_with_response(|ui| drop(ui.icon(icons::CLOSE).size(10).text_color(ink)));
                            ui.tooltip(&r, tr!("拿掉「{name}」"));
                            off = r.clicked();
                            if drawn {
                                let (_, r) = ui.row().absolute().top(4).right(26).size(18, 18).center().rounded_full().bg(l.raised).border(1, l.line_strong).hover(|s| s.bg(l.sel)).children_with_response(|ui| drop(ui.icon(icons::EDIT).size(10).text_color(ink)));
                                ui.tooltip(&r, tr!("再改標示"));
                                if r.clicked() {
                                    again = Some(f.to_string());
                                }
                            }
                        }
                        shown
                    });
                    (shown, off)
                })
            };
            let chip = |ui: &mut Ui<'_>, icon: Icon, name: &str| {
                ui.key(name, |ui| {
                    let (_, r) = ui.row().h(26).px(8).gap(6).items_center().rounded(8).bg(l.lit(0.6)).hover(|s| s.bg(l.sel)).children_with_response(|ui| {
                        ui.icon(icon).size(12).text_color(l.dim);
                        ui.text(if name.starts_with('/') { name.rsplit('/').next().unwrap_or(name) } else { name }).text_size(12.5);
                        ui.icon(icons::CLOSE).size(11).text_color(l.dim);
                    });
                    r.clicked()
                })
            };
            d.files.retain(|f| {
                if crate::media::kind_of(f) == Some(crate::media::Kind::Picture) {
                    if let (true, off) = picture(ui, f) {
                        if off {
                            gone.push(f.clone());
                        }
                        return !off;
                    }
                }
                let stays = !chip(ui, icons::ATTACH, f);
                if !stays {
                    gone.push(f.clone());
                }
                stays
            });
            crate::markup::untie(d);
            // Drawn on an edition that is no longer the latest.
            for r in d.refs.iter().filter(|r| !r["rev"].is_null()) {
                let now = self.model.projects.iter().flat_map(|p| &p.docs).find(|d| r["id"] == d.id.as_str()).map(|d| d.rev);
                if let (Some(was), Some(now)) = (r["rev"].as_u64(), now) {
                    if was != now {
                        ui.text(tr!("這張圖是第 {was} 版，現在是第 {now} 版")).text_size(12).text_color(l.warn);
                    }
                }
            }
            d.refs.retain(|r| !r["rev"].is_null() || !chip(ui, icons::QUOTE, r["title"].as_str().filter(|t| !t.is_empty()).or(r["id"].as_str()).unwrap_or("?")));
            d.asks.retain(|a| {
                let (icon, name) = crate::chat::asked(a);
                !chip(ui, icon, name)
            });
            d.spells.retain(|s| !chip(ui, icons::ASKS, &s.name));
            if d.skill.as_ref().is_some_and(|s| chip(ui, icons::SKILL, s)) {
                d.skill = None;
            }
            if marking > 0 {
                seek = ui.button(tr!("有 {marking} 頁還在標示，送出時會一起寄")).icon(icons::BOARD_PENCIL).ghost().small().clicked();
            }
            if let Some(path) = again.filter(|p| !gone.contains(p)) {
                self.acts.push(Act::MarkAgain(path));
            }
        });
        gone.iter().for_each(|p| self.unmark(panel, p));
        if seek {
            self.acts.push(Act::MarkSeek(panel.into()));
        }
    }

    /// The buttons under the words, as many as there is room for; of these, the two that open a list over the box.
    fn tools(&mut self, ui: &mut Ui<'_>, panel: &str, d: &Draft, room: usize) -> (Response, Option<Response>) {
        if (room > 5 || self.formats) && tool(ui, icons::FORMAT, tr!("格式"), self.formats).clicked() {
            self.formats = !self.formats;
        }
        if room > 0 {
            let clip = tool(ui, icons::ATTACH, tr!("引用檔案（也可以把檔案拖進來）"), false);
            if crate::sys::WEB {
                // The one with the browser may not be the one the daemon is on.
                let host = self.far.clone().unwrap_or_default();
                ui.dropdown_menu(&clip).children(|ui| {
                    if ui.menu_item(tr!("這台裝置的檔案")).icon(icons::ATTACH).clicked() {
                        ui.show_file_dialog(("files", panel), FileDialog::open_files());
                    }
                    if ui.menu_item(tr!("{host} 上的檔案")).icon(icons::FOLDER).clicked() {
                        self.pick(ui, crate::browse::For::Files(panel.into()));
                    }
                });
            } else if clip.clicked() {
                if self.far.is_some() {
                    self.pick(ui, crate::browse::For::Files(panel.into()));
                } else {
                    ui.show_file_dialog(("files", panel), FileDialog::open_files().title(tr!("選擇檔案")));
                }
            }
        }
        if let Some(files) = ui.file_dialog_result(("files", panel)).map(|p| p.to_vec()).filter(|p| !p.is_empty()) {
            self.take_files(ui, panel, files);
        }
        if room > 4 && tool(ui, icons::POLL, tr!("發起投票：每個 agent 選一個並附理由"), false).clicked() {
            self.acts.push(Act::PollForm);
        }
        let ask = tool(ui, icons::ASKS, tr!("請 agent 寫成文件，或排成待辦、流程"), !d.spells.is_empty());
        if ask.clicked() {
            self.search.clear();
        }
        let skill = (room > 1).then(|| tool(ui, icons::SKILL, tr!("請 agent 用某個 Skill 回答"), d.skill.is_some()));
        if skill.as_ref().is_some_and(|s| s.clicked()) {
            self.search.clear();
            self.acts.push(Act::Send(json!({ "t": "ws_skills", "panel": panel })));
        }
        let open = self.boards.contains(panel);
        if (room > 3 || open) && tool(ui, icons::BOARD.thick(17.0), tr!("白板"), open).clicked() {
            if !self.boards.remove(panel) {
                self.boards.insert(panel.into());
                self.board_full = false;
            }
        }
        let (icon, tip) = if self.tall { (icons::ZOOM_OUT, tr!("收回輸入框")) } else { (icons::ZOOM_IN, tr!("放大輸入框")) };
        // The first to go where there is no room for all: the box is made higher by its edge too.
        if (room > 6 || self.tall) && tool(ui, icon, tip, self.tall).clicked() {
            self.tall = !self.tall;
            self.mention.focus = true;
        }
        (ask, skill)
    }

    fn lists(&mut self, ui: &mut Ui<'_>, (ask, skill): (Response, Option<Response>), whole: &Response, panel: &str, d: &mut Draft, l: Look) {
        // A debate or a swarm needs more than a prompt: not from here yet.
        let spells: Vec<Spell> = self.model.spells.iter().filter(|s| s.action.is_empty() && !s.hidden && !s.retired()).cloned().collect();
        if let Some(s) = pick(ui, &ask, whole, &mut self.search, &spells, Some(&self.model.spell_uses), tr!("搜尋指令…"), tr!("沒有符合的指令"), l) {
            match d.spells.iter().position(|x| x.name == s.name) {
                Some(i) => drop(d.spells.remove(i)),
                None => d.spells.push(s),
            }
            self.mention.focus = true;
        }
        let none = vec![];
        let skills = self.model.skills.get(panel).unwrap_or(&none);
        let Some(skill) = skill else { return };
        if let Some(s) = pick(ui, &skill, whole, &mut self.search, skills, None, tr!("搜尋 Skill…"), tr!("這些 agent 沒有可用的 Skill"), l) {
            d.skill = Some(s.name);
            self.mention.focus = true;
        }
    }

    /// Who hears it, and what can be done with each.
    fn members(&mut self, ui: &mut Ui<'_>, panel: &str, chat: &Chat, text: &str, faces: usize, l: Look) {
        let (to, all) = chat.to(text);
        let none = chat.members.is_empty();
        let (_, r) = ui.row().h(28).px(8).gap(6).mr(4).items_center().rounded(8).hover(|s| s.bg(l.lit(0.6))).children_with_response(|ui| {
            if none {
                ui.icon(icons::ADD.at(14.0)).size(14).text_color(l.dim);
            }
            ui.row().mr(-2).children(|ui| {
                for (i, m) in to.iter().take(faces).enumerate() {
                    // Each set apart from the one it lies on by a rim of the box's ground.
                    ui.key(&m.id, |ui| ui.row().size(20, 20).ml(if i > 0 { -8 } else { -2 }).center().rounded_full().bg(l.field).children(|ui| avatar(ui, &m.kind, 16)));
                }
            });
            let who = match (chat.members.len(), all) {
                (0, _) => "Agent".into(),
                (1, true) => format!("@{}", chat.members[0].alias),
                (n, true) => tr!("everyone（{n} 位）"),
                _ if to.len() == 1 && chat.chief().is_some_and(|c| c.id == to[0].id) => format!("@{}（master）", to[0].alias),
                _ => to.iter().map(|m| format!("@{}", m.alias)).collect::<Vec<_>>().join(" "),
            };
            beside(ui, |ui| drop(ui.text(who).text_size(12.5).text_color(l.dim).truncate()));
            if !none {
                ui.icon(icons::DROPDOWN).size(12).text_color(l.dim);
            }
        });
        let mut open = false;
        ui.popover(&r).side(Side::Top).align(Align::End).w(296).children(|ui| {
            open = true;
            if self.mention.adding || none {
                return self.quick_add(ui, panel);
            }
            ui.column().w_fill().m(-6).gap(0).children(|ui| {
                for m in &chat.members {
                    ui.key(&m.id, |ui| self.member(ui, panel, m, (chat.members.len() > 1).then_some(chat.master.as_ref() == Some(&m.id)), l));
                }
            });
            {
                ui.column().w_fill().h(1).bg(l.line).children(|_| {});
            }
            ui.column().w_fill().mx(-8).mb(-8).children(|ui| {
                self.mention.adding = line(ui, l, icons::ADD, "Agent").clicked();
                if line(ui, l, icons::SETTINGS, tr!("聊天設定")).clicked() {
                    ui.close_popover();
                    self.acts.push(Act::ChatSettings(panel.into()));
                }
            });
        });
        if !open {
            self.mention.adding = false;
        }
    }

    /// One of the chat's agents in their list: how full its context is round its face, what it is at,
    /// and what is done to it most.
    /// `master`: whether it is the chat's, where there are others.
    fn member(&mut self, ui: &mut Ui<'_>, panel: &str, m: &Member, master: Option<bool>, l: Look) {
        let over = ui.local("over", || false);
        let fg = if m.muted { l.dim } else { ui.theme().foreground };
        let busy = !m.idle() || !m.bg_tasks.is_empty();
        let row = ui.row().w_fill().min_h(48).pl(6).pr(2).gap(8).items_center().rounded(7);
        let mut to_latest = false;
        let (used, r) = row.hover(|s| s.bg(l.lit(0.6))).children_with_response(|ui| {
            face(ui, m);
            ui.column().w_fill().children(|ui| {
                ui.text(format_args!("@{}", m.alias)).text_size(14).font_semibold().text_color(fg).truncate();
                let what = match m.state().as_str() {
                    "" => m.context().map_or_else(|| self.model_name(m), |c| format!("Context {:.0}%", c * 100.0)),
                    s => s.into(),
                };
                let what = if master == Some(true) { format!("Master · {what}") } else { what };
                ui.text(what).text_size(11.5).text_color(l.dim).truncate();
            });
            let mut used = false;
            let mut act = |acts: &mut Vec<Act>, done: bool, what: Value| {
                if done {
                    used = true;
                    acts.push(Act::Send(what));
                }
            };
            let can = !busy && !m.cli_session_id.is_empty();
            if over || busy {
                let r = tool_if(ui, icons::ZOOM_OUT.at(15.0), tr!("壓縮它的記憶"), false, can);
                act(&mut self.acts, r.clicked(), json!({ "t": "ws_compact", "panel": panel, "member": m.id }));
            }
            // After the one that comes with the pointer: these stay where they are.
            if tool(ui, icons::LATEST.at(15.0), tr!("到它最新的回覆"), false).clicked() {
                to_latest = true;
            }
            if let Some(is) = master {
                let r = tool(ui, icons::FLAG.at(15.0), if is { tr!("取消 master") } else { tr!("設為 master：沒有 @ 的訊息只給它，由它找其他 agent") }, is);
                act(&mut self.acts, r.clicked(), json!({ "t": "ws_master", "panel": panel, "member": (!is).then_some(&m.id) }));
            }
            if busy {
                let r = tool(ui, icons::STOP.at(12.0).lit(), tr!("停止它"), false);
                act(&mut self.acts, r.clicked(), json!({ "t": "ws_stop_agent", "panel": panel, "member": m.id }));
            } else {
                let (icon, tip) = if m.muted { (icons::MUTED.at(15.0), tr!("解除靜音")) } else { (icons::UNMUTED.at(15.0), tr!("靜音")) };
                let r = tool(ui, icon, tip, m.muted);
                act(&mut self.acts, r.clicked(), json!({ "t": "ws_mute", "panel": panel, "member": m.id, "on": !m.muted }));
            }
            used
        });
        let now = ui.pointer().is_some_and(|(x, y)| r.rect().contains(x, y));
        if now != over {
            ui.request_repaint();
        }
        ui.local_mut("over", || false, |o| *o = now);
        if to_latest {
            ui.close_popover();
            self.acts.push(Act::Latest { panel: panel.into(), member: m.id.clone() });
        } else if r.clicked() && !used {
            ui.close_popover();
            self.acts.push(Act::AgentSettings(panel.into(), Some(m.id.clone())));
        }
        ui.context_menu(&r).children(|ui| self.member_menu(ui, panel, m));
    }

    /// The rest of what is done to an agent.
    pub fn member_menu(&mut self, ui: &mut Ui<'_>, panel: &str, m: &Member) {
        if ui.menu_item(tr!("設定…")).clicked() {
            self.acts.push(Act::AgentSettings(panel.into(), Some(m.id.clone())));
        }
        if ui.menu_item(tr!("重新命名")).clicked() {
            self.acts.push(Act::RenameAgent { panel: panel.into(), id: m.id.clone(), name: m.alias.clone() });
        }
        if ui.menu_item(tr!("壓縮它的記憶")).disabled(!m.idle() || m.cli_session_id.is_empty()).clicked() {
            self.acts.push(Act::Send(json!({ "t": "ws_compact", "panel": panel, "member": m.id })));
        }
        if ui.menu_item(if m.muted { tr!("解除靜音") } else { tr!("靜音") }).clicked() {
            self.acts.push(Act::Send(json!({ "t": "ws_mute", "panel": panel, "member": m.id, "on": !m.muted })));
        }
        if let Some(is) = self.model.chats.get(panel).filter(|c| c.members.len() > 1).map(|c| c.master.as_ref() == Some(&m.id)) {
            if ui.menu_item("Master").checked(is).clicked() {
                self.acts.push(Act::Send(json!({ "t": "ws_master", "panel": panel, "member": (!is).then_some(&m.id) })));
            }
        }
        ui.menu_separator();
        let efforts = self.model.offers.get(&m.kind).and_then(|o| o.iter().find(|o| o.value == m.model)).map_or(vec![], |o| o.efforts.clone());
        if !efforts.is_empty() {
            ui.submenu(tr!("思考程度")).children(|ui| {
                for (value, name) in std::iter::once(("", tr!("預設"))).chain(efforts.iter().map(|e| (e.as_str(), e.as_str()))) {
                    if ui.menu_item(name).checked(value == m.effort).clicked() {
                        self.save_agent(panel, m, json!({ "effort": if value.is_empty() { Value::Null } else { json!(value) } }));
                    }
                }
            });
        }
        ui.submenu(tr!("權限")).children(|ui| {
            for (mode, name, _) in settings::modes() {
                if ui.menu_item(name).checked(mode == if m.mode.is_empty() { "edits" } else { &m.mode }).clicked() {
                    self.save_agent(panel, m, json!({ "mode": mode }));
                }
            }
        });
        ui.menu_separator();
        if ui.menu_item(tr!("移除 @{}", m.alias)).danger().clicked() {
            self.acts.push(Act::Send(json!({ "t": "ws_remove_agent", "panel": panel, "member": m.id })));
        }
    }

    /// Which kind to add, as the last of its kind was; it stays open to add more.
    pub fn quick_add(&mut self, ui: &mut Ui<'_>, panel: &str) {
        let l = look(ui);
        ui.column().w_fill().m(-8).children(|ui| {
            ui.row().px(8).pt(2).pb(4).children(|ui| drop(ui.text(tr!("按一下就加一個，可以連著加")).text_size(12).text_color(l.dim)));
            for (kind, name) in [("claude", "Claude"), ("codex", "Codex"), ("acp", tr!("本機模型"))] {
                let of: Vec<_> = self.model.accounts.iter().flatten().filter(|a| a.kind == kind && (kind != "acp" || !a.url.is_empty())).cloned().collect();
                // A local model is there only with a server of them.
                if kind == "acp" && of.is_empty() {
                    continue;
                }
                let on = of.iter().any(|a| a.logged_in);
                ui.key(kind, |ui| {
                    let (_, r) = ui.row().w_fill().min_h(46).px(8).gap(10).items_center().rounded(7).hover(|s| s.bg(l.sel)).children_with_response(|ui| {
                        avatar(ui, kind, 22);
                        ui.column().w_fill().gap(1).children(|ui| {
                            ui.text(name).text_size(14);
                            let what = if kind == "acp" { if on { tr!("選伺服器上的模型").to_string() } else { tr!("伺服器連不上").into() } } else if on { self.quick_says(kind) } else { tr!("還沒登入").into() };
                            ui.text(what).text_size(12).text_color(if on { l.dim } else { l.warn }).truncate();
                        });
                        if !on && kind != "acp" {
                            ui.text(tr!("登入")).text_size(12.5).text_color(l.accent);
                        }
                    });
                    if !r.clicked() {
                        return;
                    }
                    if kind == "acp" {
                        ui.close_popover();
                        self.acts.push(Act::AgentSettings(panel.into(), None));
                    } else if on {
                        self.acts.extend(self.quick(panel, kind).map(Act::Send));
                    } else {
                        ui.close_popover();
                        self.acts.push(Act::Send(match of.first() {
                            Some(a) => json!({ "t": "account_login", "account": a.id }),
                            None => json!({ "t": "account_create", "kind": kind }),
                        }));
                    }
                });
            }
            ui.column().w_fill().h(1).my(3).bg(l.line).children(|_| {});
            if line(ui, l, icons::MORE, tr!("自己選帳號、模型、權限…")).clicked() {
                ui.close_popover();
                self.acts.push(Act::AgentSettings(panel.into(), None));
            }
        });
    }

    /// Looks whether a name is being written, for the list of them.
    fn offer(&mut self, ui: &mut Ui<'_>, input: &Response, chat: &Chat, text: &str) {
        let caret = ui.text_selection(input).filter(|s| s.range().is_empty() && input.focused()).map(|s| s.caret.min(text.len()));
        let at = caret.and_then(|c| Some((naming(text, c)?, c)));
        let m = &mut self.mention;
        if m.not != at.map(|a| a.0) {
            m.not = None;
        }
        let names = match at.filter(|_| m.not.is_none()) {
            Some((from, to)) => {
                let part = text[from + 1..to].to_lowercase();
                m.at = from..to;
                chat.members.iter().map(|m| m.alias.clone()).chain((chat.members.len() > 1).then(|| "all".into())).filter(|n: &String| n.to_lowercase().starts_with(&part)).collect()
            }
            None => vec![],
        };
        if names != m.names {
            (m.names, m.pick) = (names, 0);
            ui.request_repaint();
        }
    }

    fn write_name(&mut self, ui: &mut Ui<'_>, input: &Response, i: usize) {
        if let Some(name) = self.mention.names.get(i) {
            ui.replace_text(input, self.mention.at.clone(), &format!("@{name} "));
            ui.focus(input);
        }
        self.mention.names.clear();
    }

    fn names(&mut self, ui: &mut Ui<'_>, whole: &Response, chat: &Chat, l: Look) -> Option<String> {
        let at = Place::Anchored { anchor: whole.rect(), side: Side::Top, align: Align::Start };
        let mut clicked = None;
        ui.overlay_for(whole, at).w(whole.rect().w.min(320.0)).p(4).bg(l.field).border(1, l.line).rounded(10).shadow(18, 6, cpui::Color::hex(0).alpha(0.35)).children(|ui| {
            for (i, name) in self.mention.names.iter().enumerate() {
                ui.key(name, |ui| {
                    let m = chat.members.iter().find(|m| m.alias == *name);
                    let row = ui.row().w_fill().h(30).px(8).gap(9).items_center().rounded(7).when(i == self.mention.pick, |r| r.bg(l.sel));
                    let (_, r) = row.hover(|s| s.bg(l.sel)).children_with_response(|ui| {
                        match m {
                            Some(m) => avatar(ui, &m.kind, 18),
                            None => ui.row().size(18, 18).rounded_full().bg(l.line_strong).center().children(|ui| drop(ui.text(tr!("＊")).text_size(10).font_bold().text_color(cpui::Color::hex(0xffffff)))),
                        }
                        // On one line however long: its row is as high as one.
                        ui.text(format_args!("@{name}")).text_size(12.5).truncate();
                        ui.spacer();
                        ui.text(m.map_or(tr!("所有 agent").to_string(), |m| m.model_name())).text_size(11).text_color(l.dim).truncate();
                    });
                    if r.clicked() {
                        clicked = Some(i);
                    }
                });
            }
        });
        clicked.map(|i| self.mention.names[i].clone())
    }
}

fn reformat(ui: &mut Ui<'_>, input: &Response, text: &str, how: &str) {
    let Some(sel) = ui.text_selection(input).map(|s| s.range()).filter(|r| text.get(r.clone()).is_some()) else { return };
    let (range, new, select) = match how {
        "-" | "1." => {
            let (range, new) = listed(text, sel, how == "1.");
            let end = range.start + new.len();
            (range, new, end..end)
        }
        "```" => {
            let new = format!("```\n{}\n```", &text[sel.clone()]);
            let select = sel.start + 4..sel.end + 4;
            (sel, new, select)
        }
        _ => mark(text, sel, how),
    };
    ui.replace_text(input, range, &new);
    ui.select_text(input, select);
    ui.focus(input);
}

/// What a prompt is about: its first sentence.
fn gist(what: &str) -> &str {
    let line = what.trim_start().lines().next().unwrap_or_default();
    let end = line.char_indices().find(|&(i, c)| "。！？".contains(c) || (".!?".contains(c) && line[i + 1..].starts_with(' ')));
    end.map_or(line, |(i, c)| &line[..i + c.len_utf8()])
}

/// How many of the spells are shown before one looks for another.
const TOP: usize = 5;

/// A list to search over the box, as wide as it, of names and what each is; the one chosen. With
/// `uses`, the most used come first, and only the first few until more are asked for.
#[allow(clippy::too_many_arguments)]
fn pick(ui: &mut Ui<'_>, by: &Response, whole: &Response, search: &mut String, of: &[Spell], uses: Option<&HashMap<String, usize>>, hint: &str, none: &str, l: Look) -> Option<Spell> {
    let mut th = ui.theme();
    (th.surface, th.spacing) = (l.field, 4.0);
    ui.with_theme(th, |ui| ui.popover(by).by(whole).side(Side::Top).align(Align::Start).w(whole.rect().w).children(|ui| {
        ui.text_input(search).placeholder(hint).w_fill().autofocus();
        let part = search.to_lowercase();
        let mut found: Vec<&Spell> = of.iter().filter(|s| s.name.to_lowercase().contains(&part) || s.description.to_lowercase().contains(&part)).collect();
        if let Some(uses) = uses {
            found.sort_by_key(|s| std::cmp::Reverse(uses.get(&s.name).copied().unwrap_or(0)));
        }
        // Forgotten as the list closes.
        let (all, mut more) = (ui.local("all", || false), false);
        let left = if uses.is_none() || all || !part.is_empty() { 0 } else { found.len().saturating_sub(TOP) };
        found.truncate(found.len() - left);
        if found.is_empty() {
            ui.row().px(8).py(6).children(|ui| drop(ui.text(none).text_size(12.5).text_color(l.dim)));
        }
        let mut chosen = None;
        ui.scroll().w_fill().max_h(280).children(|ui| {
            for s in found {
                ui.key(&s.name, |ui| {
                    let (_, r) = ui.row().w_fill().h(29).px(6).gap(8).items_center().rounded(7).hover(|x| x.bg(l.sel)).children_with_response(|ui| {
                        ui.text(&s.name).text_size(13).font_semibold();
                        let what = s.what();
                        ui.text(gist(what)).text_size(12).text_color(l.dim).truncate();
                    });
                    if r.clicked() {
                        chosen = Some(s.clone());
                        ui.close_popover();
                    }
                });
            }
            more = left > 0 && ui.button(tr!("更多指令（{left}）…")).small().ghost().clicked();
        });
        if more {
            ui.local_mut("all", || false, |a| *a = true);
        }
        chosen
    }))?
}

