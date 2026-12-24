//! The log: what was said, by whom, and what can be done with it.

use crate::icons;
use crate::look::{avatar, clock, color_of, look, tool};
use crate::markdown::{self, Block};
use crate::model::{Chat, Msg, Poll};
use crate::view::{Act, Selected, Window};
use cpui::{Place, Rect, Response, Ui};
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

/// Messages whose Markdown is kept read: those in view and around.
const READ: usize = 300;
/// How wide the log's column is at most, and how far in an agent's words begin.
pub const WIDE: u32 = 780;
const IN: u32 = 38;

/// A line of the log.
#[derive(Debug, PartialEq)]
pub enum Row {
    /// A message in words, by its place; `head`: with its author's name above; `end`: the last an
    /// agent said before someone else spoke, with what can be done with it below.
    Text { at: usize, head: bool, end: bool },
    /// Tool calls one after another, folded into one line: those of the first one's agent.
    Tools { from: usize, to: usize },
    /// An agent asks whether it may.
    Ask(usize),
    Poll(usize),
    Doc(usize),
    Note(usize),
}

/// The log's lines, out of a chat's messages; `more`: there are earlier ones, not fetched yet.
pub fn rows(messages: &[Msg], more: bool) -> Vec<Row> {
    let mut out = Vec::new();
    let mut last = "";
    for (i, m) in messages.iter().enumerate().filter(|(_, m)| m.run.is_none()) {
        match m.kind.as_str() {
            "text" if m.text.is_empty() && !m.streaming => continue,
            "text" => out.push(Row::Text { at: i, head: m.turn || m.from != last || m.from == "you", end: false }),
            "tool" => {
                // Agents at work at once take turns: each has one line of them.
                let own = out.iter_mut().rev().take_while(|r| matches!(r, Row::Tools { .. })).find_map(|r| match r {
                    Row::Tools { from, to } if messages[*from].from == m.from => Some(to),
                    _ => None,
                });
                match own {
                    Some(to) => *to = i,
                    None => out.push(Row::Tools { from: i, to: i }),
                }
                continue;
            }
            "think" | "todo" | "changes" => continue,
            "permission" => out.push(Row::Ask(i)),
            "poll" => out.push(Row::Poll(i)),
            "doc" => out.push(Row::Doc(i)),
            _ => out.push(Row::Note(i)),
        }
        last = &m.from;
    }
    // Tools the chat was cut in the middle of wait for the rest of theirs: their line would become
    // another once it comes, and the list lose its place by it.
    if more && out.len() > 1 && matches!(out[0], Row::Tools { .. }) {
        out.remove(0);
    }
    let mut after = "";
    for r in out.iter_mut().rev() {
        match r {
            Row::Text { at, head, end } => {
                let m = &messages[*at];
                *end = m.from != "you" && m.from != after && !m.streaming;
                // Above its first words another turn of the same agent ends.
                after = if *head { "" } else { &m.from };
            }
            Row::Tools { from, .. } => after = &messages[*from].from,
            _ => {}
        }
    }
    out
}

/// Opens a file or address with what the system opens it with.
pub fn open_with_system(what: &str) {
    let with = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    if let Ok(mut child) = std::process::Command::new(with).arg(what).spawn() {
        std::thread::spawn(move || child.wait());
    }
}

impl Window {
    pub fn log(&mut self, ui: &mut Ui<'_>, panel: &str) {
        let l = look(ui);
        let chat = &self.model.chats[panel];
        if (self.lines.0.as_str(), self.lines.1) != (panel, chat.rev) {
            self.lines = (panel.into(), chat.rev, rows(&chat.messages, chat.older > 0));
        }
        if self.read.len() > READ {
            self.read.clear();
        }
        let (lines, read, unfolded, acts) = (&self.lines.2, &mut self.read, &mut self.unfolded, &mut self.acts);
        // The last words of each agent are marked: its latest.
        let mut newest: HashMap<&str, usize> = HashMap::new();
        for r in lines {
            if let Row::Text { at, head: true, .. } = r {
                newest.insert(&chat.messages[*at].from, *at);
            }
        }
        // Where each message drawn is, for whose words are selected.
        let mut places: Vec<(usize, Rect)> = Vec::new();
        let mut link = None;
        // Its own place for each chat: one goes back to where it was read.
        let (top, away) = ui.key(panel, |ui| ui.column().fill().children(|ui| {
            let log = ui.list(lines.len()).fill().estimated_row_height(90).stick_to_end().row_key(|i| match &lines[i] {
                Row::Text { at, .. } | Row::Note(at) | Row::Ask(at) | Row::Poll(at) | Row::Doc(at) => &chat.messages[*at].id,
                Row::Tools { from, .. } => &chat.messages[*from].id,
            });
            let log = log.show(|ui, i| {
                ui.row().w_fill().px(20).justify_center().when(i + 1 == lines.len(), |r| r.pb(28)).children(|ui| {
                    ui.column().w_fill().max_w(WIDE).children(|ui| match &lines[i] {
                        Row::Text { at, head, end } => {
                            let m = &chat.messages[*at];
                            let mut say = Say { chat, m, read, acts, panel };
                            let (clicked, r) = if m.from == "you" { say.mine(ui) } else { say.theirs(ui, *head, *end, newest.get(m.from.as_str()) == Some(at)) };
                            link = link.take().or(clicked);
                            places.push((*at, r.rect()));
                        }
                        Row::Tools { from, to } => ui.column().w_fill().pl(IN - 8).py(3).children(|ui| {
                            // Under another's words it is said whose they are.
                            let above = i.checked_sub(1).map(|i| match &lines[i] {
                                Row::Text { at, .. } | Row::Note(at) | Row::Ask(at) | Row::Poll(at) | Row::Doc(at) => *at,
                                Row::Tools { from, .. } => *from,
                            });
                            let own = &chat.messages[*from].from;
                            let who = above.filter(|a| chat.messages[*a].from != *own).map(|_| chat.name(own));
                            tools(ui, &chat.messages[*from..=*to], who, unfolded)
                        }),
                        Row::Ask(at) => ui.column().w_fill().pl(IN).py(6).children(|ui| ask(ui, acts, chat, &chat.messages[*at])),
                        Row::Poll(at) => ui.column().w_fill().pl(IN).py(8).children(|ui| match chat.polls.iter().find(|p| p.id == chat.messages[*at].poll) {
                            Some(p) => poll(ui, acts, chat, p, panel),
                            None => drop(ui.text("這場投票不在了").text_size(12.5).text_color(l.dim)),
                        }),
                        Row::Doc(at) => ui.column().w_fill().pl(IN).py(6).children(|ui| {
                            let m = &chat.messages[*at];
                            let card = ui.row().max_w(460).px(12).py(9).gap(10).items_center().rounded(10).border(1, l.line).bg(l.raised);
                            let (_, r) = card.hover(|s| s.border(1, l.line_strong)).children_with_response(|ui| {
                                ui.icon(icons::DOC).size(16).text_color(l.dim);
                                ui.column().w_fill().children(|ui| {
                                    ui.text(&m.title).text_size(13.5).font_semibold().truncate();
                                    ui.text(format_args!("@{} 的文件 · 用瀏覽器打開", chat.name(&m.from))).text_size(11.5).text_color(l.dim);
                                });
                            });
                            if r.clicked() {
                                acts.push(Act::Doc { panel: panel.into(), id: m.doc.clone() });
                            }
                        }),
                        Row::Note(at) => {
                            let m = &chat.messages[*at];
                            let what = [&m.text, &m.title, &m.summary].into_iter().find(|t| !t.is_empty()).map_or(m.kind.as_str(), |t| t);
                            let color = if m.kind == "error" { l.err } else { l.dim2 };
                            ui.row().w_fill().pl(IN).py(4).children(|ui| match m.from.as_str() {
                                "system" | "" => drop(ui.text(what).text_size(12).text_color(color).line_clamp(3)),
                                from => drop(ui.text(format_args!("@{} · {what}", chat.name(from))).text_size(12).text_color(color).line_clamp(3)),
                            });
                        }
                    });
                });
            });
            let away = !ui.is_scrolled_to_end(&log);
            // Over the log, taking none of its room.
            if away {
                let row = ui.row().w_fill().absolute().left(0).bottom(10).justify_center();
                if row.children(|ui| ui.button("回到最新").icon(icons::DOWN).small().clicked()) {
                    ui.scroll_to_end(&log);
                }
            }
            #[cfg(test)]
            if let Some(m) = ui.scroll_metrics(&log) {
                self.at = (m.offset, m.max_offset());
            }
            (ui.top_row(&log).0, away)
        }));
        if let Some(url) = link {
            // Only the web's: a message must not open whatever program a link names.
            if url.starts_with("https://") || url.starts_with("http://") {
                open_with_system(&url);
            }
        }
        self.beside_selected(ui, panel, &places);
        // Near the first line: those before it, their place kept by `row_key`.
        if away && top < 20 {
            if let Some(ask) = self.model.ask_older(panel) {
                self.send(ask);
            }
        }
    }

    /// The menu beside the words selected: quote them, or talk about them aside.
    fn beside_selected(&mut self, ui: &mut Ui<'_>, panel: &str, places: &[(usize, Rect)]) {
        let chat = &self.model.chats[panel];
        let now = ui.selected_text().map(|(text, from, to)| (text.trim().to_string(), from, to));
        let held = ui.input().down;
        let on_menu = self.selected.as_ref().is_some_and(|s| ui.input().pointer.is_some_and(|(x, y)| (s.menu.x..s.menu.x + s.menu.w).contains(&x) && (s.menu.y..s.menu.bottom()).contains(&y)));
        match now.filter(|(t, ..)| !t.is_empty()) {
            Some((text, from, to)) if !held && !on_menu => {
                // Whose it is: the message it begins in.
                let msg = places.iter().find(|(_, r)| r.y - 2.0 <= from.1 && from.1 <= r.bottom()).map(|(at, _)| chat.messages[*at].id.clone());
                self.selected = msg.map(|msg| Selected { msg, text, at: to, menu: Rect::default() });
            }
            _ if on_menu => {}
            // Still being dragged: no menu in the way.
            Some(_) => self.selected = None,
            // The press on the menu itself lets go of the words.
            None if held || ui.input().released => {}
            None => self.selected = None,
        }
        let Some(s) = self.selected.clone() else { return };
        let Some(m) = chat.messages.iter().find(|m| m.id == s.msg) else { return };
        if held && !on_menu && ui.selected_text().is_some() {
            return;
        }
        let l = look(ui);
        let (w, h) = ui.window_size();
        let at = Place::At(s.at.0.min(w - 170.0), (s.at.1 + 6.0).min(h - 90.0));
        let key = ui.input().text == "r" && ui.selected_text().is_some();
        let mut done = false;
        let (_, menu) = ui.overlay(at).p(5).gap(1).w(160).bg(l.menu).border(1, l.line_strong).rounded(12).shadow(18, 6, cpui::Color::hex(0).alpha(0.35)).children_with_response(|ui| {
            for (icon, name, hint) in [(icons::REPLY, "引用回覆", "R"), (icons::THREAD, "討論這段", "")] {
                ui.key(name, |ui| {
                    // An agent's words alone have a conversation to go back to.
                    if hint.is_empty() && m.from == "you" {
                        return;
                    }
                    let (_, r) = ui.row().w_fill().h(32).px(10).gap(8).items_center().rounded(8).hover(|s| s.bg(l.sel)).children_with_response(|ui| {
                        ui.icon(icon).size(14).text_color(l.dim);
                        ui.text(name).text_size(13.5);
                        ui.spacer();
                        ui.text(hint).text_size(11).text_color(l.dim);
                    });
                    if r.clicked() || (key && !hint.is_empty()) {
                        done = true;
                        self.acts.push(match hint {
                            "" => Act::Discuss { panel: panel.into(), msg: s.msg.clone(), quote: s.text.clone() },
                            _ => Act::Quote { panel: panel.into(), seq: m.seq, who: chat.name(&m.from).into(), text: s.text.clone() },
                        });
                    }
                });
            }
        });
        match &mut self.selected {
            Some(s) if !done => s.menu = menu.rect(),
            s => *s = None,
        }
    }
}

/// One message being drawn.
struct Say<'a> {
    chat: &'a Chat,
    m: &'a Msg,
    read: &'a mut HashMap<String, (u64, Rc<Vec<Block>>)>,
    acts: &'a mut Vec<Act>,
    panel: &'a str,
}

impl Say<'_> {
    fn words(&mut self, ui: &mut Ui<'_>, size: f32) -> Option<String> {
        let m = self.m;
        let mut h = DefaultHasher::new();
        m.text.hash(&mut h);
        let h = h.finish();
        let blocks = match self.read.get(&m.id) {
            Some((was, b)) if *was == h => b.clone(),
            _ => {
                let b = Rc::new(markdown::parse(&m.text));
                self.read.insert(m.id.clone(), (h, b.clone()));
                b
            }
        };
        let link = markdown::show(ui, &blocks, size);
        let l = look(ui);
        for f in &m.files {
            ui.key(f, |ui| {
                let name = f.rsplit(['/', '\\']).next().unwrap_or(f);
                if ui.button(name).icon(icons::ATTACH).ghost().small().tooltip(f).clicked() {
                    self.acts.push(Act::File { panel: self.panel.into(), path: f.clone() });
                }
            });
        }
        for (i, t) in m.translations.iter().enumerate() {
            ui.key(i, |ui| {
                ui.row().w_fill().gap(10).items_stretch().children(|ui| {
                    ui.column().w(2).bg(l.accent.alpha(0.6)).rounded_full().children(|_| {});
                    let text = if t.failed { "翻譯失敗" } else if t.text.is_empty() { "翻譯中…" } else { &t.text };
                    ui.text(text).text_size(14).line_height(22).text_color(l.fg2).selectable().w_fill();
                });
            });
        }
        link
    }

    /// The human's: a bubble on the right.
    fn mine(&mut self, ui: &mut Ui<'_>) -> (Option<String>, Response) {
        let l = look(ui);
        let most = ui.available_width() * 0.78;
        ui.column().w_fill().pt(22).pb(6).gap(2).items_end().children_with_response(|ui| {
            let over = ui.local("over", || false);
            let link = ui.column().max_w(most).px(15).py(11).gap(6).rounded(16).bg(l.bubble).children(|ui| self.words(ui, 13.5));
            let (_, r) = ui.row().h(28).gap(4).items_center().opacity(if over { 1.0 } else { 0.0 }).children_with_response(|ui| {
                ui.text(format_args!("#{} · {}", self.m.seq, clock(self.m.ts))).text_size(11.5).text_color(l.dim);
                if tool(ui, icons::COPY.at(15.0), "複製文字", false).clicked() {
                    ui.copy_text(&self.m.text);
                    self.acts.push(Act::Say("已複製".into()));
                }
            });
            // Seen while the pointer is on the message's own lines.
            let at = ui.pointer();
            let row = r.rect();
            ui.local_mut("over", || false, |o| *o = at.is_some_and(|(_, y)| y <= row.bottom() && y >= row.y - 60.0));
            link
        })
    }

    fn theirs(&mut self, ui: &mut Ui<'_>, head: bool, end: bool, newest: bool) -> (Option<String>, Response) {
        let (l, m) = (look(ui), self.m);
        ui.column().w_fill().pt(if head { 22 } else { 6 }).children_with_response(|ui| {
            let over = ui.local("over", || false);
            let who = self.chat.members.iter().find(|x| x.id == m.from);
            if head {
                let color = color_of(&m.from);
                ui.row().w_fill().h(24).gap(12).items_center().children(|ui| {
                    ui.row().w(IN - 12).pl(2).children(|ui| avatar(ui, who.map_or("acp", |w| &w.kind), 22));
                    ui.row().gap(7).items_center().children(|ui| {
                        ui.text(format_args!("@{}", self.chat.name(&m.from))).text_size(13).font_semibold().text_color(color);
                        if newest {
                            ui.stack().size(12, 12).children(|ui| {
                                ui.column().size(12, 12).rounded_full().bg(color.alpha(0.16)).children(|_| {});
                                ui.column().size(6, 6).rounded_full().bg(color).self_center().justify_self_center().children(|_| {});
                            });
                        }
                        if m.streaming {
                            ui.spinner();
                        }
                        ui.text(format_args!("#{} · {} · {}", m.seq, who.map_or("", |w| w.runs()), clock(m.ts))).text_size(12).text_color(if over { l.dim } else { l.dim.alpha(0.0) });
                    });
                });
            }
            let link = ui.column().w_fill().pl(IN).pt(if head { 5 } else { 0 }).gap(9).children(|ui| self.words(ui, 15.0));
            if end {
                self.actions(ui);
            }
            link
        })
        .also(ui, |ui, r| {
            let now = r.hovered();
            ui.local_mut("over", || false, |o| *o = now);
        })
    }

    fn actions(&mut self, ui: &mut Ui<'_>) {
        let (m, panel) = (self.m, self.panel);
        let rated = self.chat.ratings.iter().find(|r| r.msg == m.id).map(|r| r.up);
        ui.row().w_fill().pl(IN - 8).pt(6).gap(2).children(|ui| {
            if tool(ui, icons::COPY.at(15.0), "複製文字", false).clicked() {
                ui.copy_text(&m.text);
                self.acts.push(Act::Say("已複製".into()));
            }
            for (icon, tip, up) in [(icons::THUMB_UP.at(15.0), "說得對：記進 Wiki", true), (icons::THUMB_DOWN.at(15.0), "有地方不對", false)] {
                let on = rated == Some(up);
                if ui.key(tip, |ui| tool(ui, icon, tip, on)).clicked() {
                    let mut say = json!({ "t": "msg_rate", "panel": panel, "msg": m.id });
                    // Clicked again, it is taken back.
                    if !on {
                        say["up"] = up.into();
                    }
                    self.acts.push(Act::Send(say));
                }
            }
            if tool(ui, icons::RELOAD.at(15.0), "重新回答", false).clicked() {
                self.acts.push(Act::Send(json!({ "t": "msg_redo", "panel": panel, "msg": m.id })));
            }
            if tool(ui, icons::TRANSLATE.at(15.0), "翻譯", false).clicked() && m.translations.is_empty() {
                self.acts.push(Act::Send(json!({ "t": "ws_translate", "panel": panel, "msg": m.id, "quote": m.text })));
            }
        });
    }
}

trait Also: Sized {
    fn also(self, ui: &mut Ui<'_>, f: impl FnOnce(&mut Ui<'_>, &Response)) -> Self;
}
impl<T> Also for (T, Response) {
    fn also(self, ui: &mut Ui<'_>, f: impl FnOnce(&mut Ui<'_>, &Response)) -> Self {
        f(ui, &self.1);
        self
    }
}

/// `among`: the messages from the first call to the last; what isn't shown of an agent's turn (its
/// thoughts, its steps) can stand between.
fn tools(ui: &mut Ui<'_>, among: &[Msg], who: Option<&str>, unfolded: &mut HashSet<String>) {
    let l = look(ui);
    let calls: Vec<&Msg> = among.iter().filter(|m| m.kind == "tool" && m.from == among[0].from).collect();
    let id = &calls[0].id;
    let open = unfolded.contains(id);
    let running = calls.iter().any(|c| c.result.is_none() && c.ended.is_none());
    let failed = calls.iter().filter(|c| c.is_error).count();
    let label = match failed {
        0 => format!("{} {} 個工具", if running { "正在跑" } else { "跑了" }, calls.len()),
        n => format!("跑了 {} 個工具，{n} 個失敗", calls.len()),
    };
    let label = who.map_or(label.clone(), |w| format!("@{w} {label}"));
    let icon = if open { icons::DROPDOWN } else { icons::EXPAND };
    let mut th = ui.theme();
    th.foreground = l.dim;
    let clicked = ui.with_theme(th, |ui| ui.button(label).ghost().small().icon(icon).loading(running).clicked());
    if clicked {
        if open {
            unfolded.remove(id);
        } else {
            unfolded.insert(id.clone());
        }
    }
    if !open {
        return;
    }
    ui.column().w_fill().pl(8).pt(4).gap(6).children(|ui| {
        for c in calls {
            ui.key(&c.id, |ui| {
                ui.column().w_fill().border(1, l.line).rounded(8).px(10).py(6).gap(4).children(|ui| {
                    ui.row().w_fill().gap(8).children(|ui| {
                        ui.text(&c.name).text_size(12.5).font_semibold();
                        ui.text(&c.summary).text_size(12.5).text_color(l.dim).truncate();
                    });
                    if let Some(r) = c.result.as_deref().filter(|r| !r.is_empty()) {
                        let t = ui.text(r).mono().text_size(12).selectable().line_clamp(12);
                        if c.is_error {
                            t.text_color(l.err);
                        }
                    }
                });
            });
        }
    });
}

/// May it? Answered here, or said how it was answered.
fn ask(ui: &mut Ui<'_>, acts: &mut Vec<Act>, chat: &Chat, m: &Msg) {
    let l = look(ui);
    let done = match m.state.as_str() {
        "allowed" => Some("已允許"),
        "always_allowed" => Some("已允許（以後不再詢問）"),
        "denied" => Some("已拒絕"),
        _ => None,
    };
    ui.column().w_fill().px(14).py(10).gap(8).rounded(10).border(1, if done.is_none() { l.warn.alpha(0.6) } else { l.line }).children(|ui| {
        ui.row().w_fill().gap(8).children(|ui| {
            ui.icon(icons::KEY).size(15).text_color(if done.is_none() { l.warn } else { l.dim });
            ui.text(format_args!("@{} 想要使用 {}", chat.name(&m.from), m.tool)).text_size(13.5).font_semibold();
            if let Some(d) = done {
                ui.spacer();
                ui.text(d).text_size(12.5).text_color(l.dim);
            }
        });
        // The whole of what it would do, so a yes is to what was seen.
        let what = if m.detail.is_empty() { &m.summary } else { &m.detail };
        if done.is_none() {
            ui.scroll().w_fill().max_h(260).children(|ui| drop(ui.text(what).mono().text_size(12.5).selectable()));
            ui.row().gap(8).children(|ui| {
                for (name, decision) in [("允許", "allow"), ("以後都允許", "always"), ("拒絕", "deny")] {
                    let b = ui.button(name).small();
                    if (if decision == "allow" { b.primary() } else { b }).clicked() {
                        acts.push(Act::Send(json!({ "t": "ws_perm", "request_id": m.request_id, "decision": decision })));
                    }
                }
            });
        } else {
            ui.text(&m.summary).mono().text_size(12).text_color(l.dim).truncate();
        }
    });
}

/// A poll: its options to vote for while it is open, and how it went once it isn't.
pub fn poll(ui: &mut Ui<'_>, acts: &mut Vec<Act>, chat: &Chat, p: &Poll, panel: &str) {
    let l = look(ui);
    let open = p.status == "open";
    ui.column().w_fill().p(14).gap(8).rounded(12).border(1, l.line).bg(l.raised).children(|ui| {
        ui.row().w_fill().gap(8).children(|ui| {
            ui.text(format_args!("投票 #{}", p.num)).text_size(12).text_color(l.dim);
            ui.spacer();
            let agents = p.votes.iter().filter(|v| v.voter != "you").count();
            match open {
                true => ui.text(format_args!("{agents}/{} 個 agent 已投", p.voters.len())),
                false => ui.text("已結束"),
            }
            .text_size(12)
            .text_color(l.dim);
        });
        ui.text(&p.question).text_size(15).font_semibold();
        if !p.description.is_empty() {
            ui.text(&p.description).text_size(13).text_color(l.fg2);
        }
        let mine = p.votes.iter().find(|v| v.voter == "you").map(|v| v.option);
        for (i, o) in p.options.iter().enumerate() {
            ui.key(i, |ui| {
                let votes: Vec<_> = p.votes.iter().filter(|v| v.option == i).collect();
                let edge = if mine == Some(i) { l.accent } else { l.line };
                let (_, r) = ui.column().w_fill().px(12).py(8).gap(3).rounded(8).border(1, edge).when(open, |c| c.hover(|s| s.bg(l.lit(0.5)))).children_with_response(|ui| {
                    ui.row().w_fill().gap(8).children(|ui| {
                        ui.text((b'A' + i as u8) as char).text_size(12.5).font_bold().text_color(l.dim);
                        ui.text(o).text_size(13.5).w_fill();
                        // Who chose what is told once all have.
                        if !open {
                            ui.text(format_args!("{} 票", votes.len())).text_size(12.5).text_color(l.dim);
                        }
                    });
                    for v in votes.iter().filter(|_| !open) {
                        ui.key(&v.voter, |ui| drop(ui.text(format_args!("@{}：{}", chat.name(&v.voter), v.reason)).text_size(12.5).text_color(l.dim)));
                    }
                });
                if open && r.clicked() {
                    acts.push(Act::Send(json!({ "t": "poll_vote", "panel": panel, "poll": p.id, "option": i })));
                }
            });
        }
        if open && ui.button("結束投票").ghost().small().clicked() {
            acts.push(Act::Send(json!({ "t": "poll_close", "panel": panel, "poll": p.id })));
        }
    });
}
