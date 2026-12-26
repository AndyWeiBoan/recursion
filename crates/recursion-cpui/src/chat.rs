//! The log: what was said, by whom, and what can be done with it.

use crate::icons;
use crate::look::{avatar, clock, color_of, look, tool};
use crate::markdown::{self, Block};
use crate::media::{self, Media, Share};
use crate::model::{named_model, Chat, Member, Msg, Poll, Waiting};
use crate::view::{Act, Selected, Window};
use cpui::{Place, Rect, Response, Ui};
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

/// What a button asked for, by the daemon's word for it.
pub fn asked(a: &str) -> (crate::look::Icon, &str) {
    match a {
        "doc" => (icons::DOC, tr!("寫成文件")),
        "todo" => (icons::TODO, tr!("排成待辦")),
        "workflow" => (icons::WORKFLOW, tr!("做成 workflow")),
        "pick" => (icons::POLL, tr!("讓我選")),
        "show" => (icons::IMAGE, tr!("畫給我看")),
        _ => (icons::ASKS, a),
    }
}

/// Messages whose Markdown is kept read: those in view and around.
const READ: usize = 300;
/// How wide the log's column is at most, and how far in an agent's words begin.
pub const WIDE: u32 = 780;
const IN: u32 = 38;

/// How many of a turn's tool calls show when they are opened: the latest.
const TOOLS_SHOWN: usize = 5;

/// What turns while an agent is at work: one thing of its turn, always.
#[derive(Clone, Copy, PartialEq)]
enum Turning {
    Tool,
    Thought,
    Name,
    /// It waits for the human.
    Nothing,
}

fn took(ms: u64) -> String {
    match ms / 1000 {
        s @ 0..10 if ms % 1000 >= 50 => format!("{:.1}s", s as f64 + (ms % 1000) as f64 / 1000.0),
        s @ 0..60 => format!("{s}s"),
        s @ 60..3600 => format!("{}m {}s", s / 60, s % 60),
        s => format!("{}h {}m", s / 3600, s / 60 % 60),
    }
}

/// A line of the log.
#[derive(Debug, PartialEq)]
pub enum Row {
    /// Whose turn it is, over one that begins with no words.
    Name(usize),
    /// A message in words, by its place; `head`: with its author's name above.
    Text { at: usize, head: bool },
    /// What its agent thought in a turn, right under its name, and the turn's tool calls.
    Think { at: usize, calls: Vec<usize> },
    /// What they shared: pictures, sounds, videos.
    Media { at: usize, all: Vec<Share> },
    /// What its agent means to do in a turn.
    Todo(usize),
    /// An answer asked for again: only this line of it, until opened.
    Earlier(usize),
    /// The human asked for one again.
    Redo(usize),
    /// A turn's tool calls, folded into one line under its words.
    Tools(Vec<usize>),
    /// The subagents a turn sent out.
    Subs(Vec<usize>),
    /// What can be done with an agent's turn, below it: with its last words.
    End(usize),
    /// An agent asks whether it may.
    Ask(usize),
    Poll(usize),
    Doc(usize),
    Note(usize),
    /// An agent's change to Knowledge, or its wish to.
    Change(usize),
    /// Where the last stretch put away was, before this message: which of the chat's recaps.
    Away { at: usize, recap: usize },
}

impl Row {
    /// The message it is of, and which of that one's rows.
    fn at(&self) -> (usize, u8) {
        match self {
            Row::Text { at, .. } | Row::Note(at) | Row::Ask(at) | Row::Poll(at) | Row::Doc(at) | Row::Change(at) => (*at, 0),
            Row::Tools(calls) | Row::Subs(calls) => (calls[0], 0),
            Row::Name(at) => (*at, 1),
            Row::Think { at, .. } => (*at, 0),
            Row::Todo(at) | Row::Earlier(at) | Row::Redo(at) => (*at, 4),
            Row::End(at) => (*at, 2),
            Row::Media { at, .. } => (*at, 3),
            Row::Away { at, .. } => (*at, 5),
        }
    }
}

/// The log's lines, out of a chat's messages; `more`: there are earlier ones, not fetched yet;
/// `unfolded`: with the earlier answers opened; those `waiting` are by the box, not here yet.
/// An agent's turn stands together though others speak in between (Transcript in
/// ui/src/WorkspaceView.tsx): its words, its tool calls on a line, then its cards.
pub fn rows(messages: &[Msg], more: bool, unfolded: &HashSet<String>, waiting: &[Waiting]) -> Vec<Row> {
    const OWN: [&str; 8] = ["text", "tool", "doc", "permission", "error", "changes", "todo", "think"];
    let mut turns: Vec<Vec<usize>> = Vec::new();
    let mut open: HashMap<&str, usize> = HashMap::new();
    let mut asks = Vec::new();
    // Tools the chat was cut in the middle of wait for the rest of theirs: their line would become
    // another once it comes, and the list lose its place by it.
    let mut cut = Vec::new();
    for (i, m) in messages.iter().enumerate().filter(|(_, m)| m.run.is_none() && !waiting.iter().any(|w| w.msgs.contains(&m.id))) {
        if m.from == "you" || m.from == "system" || !OWN.contains(&m.kind.as_str()) {
            turns.push(vec![i]);
            continue;
        }
        // Whoever is asked now is asked at the end, not up in a turn out of sight.
        if m.kind == "permission" && m.state == "pending" {
            asks.push(Row::Ask(i));
            continue;
        }
        match open.get(m.from.as_str()) {
            Some(&t) if (!m.turn || m.kind == "changes") && !(m.kind == "text" && m.from_thread.is_some()) => turns[t].push(i),
            was => {
                if more && was.is_none() && !m.turn {
                    cut.push(turns.len());
                }
                open.insert(&m.from, turns.len());
                turns.push(vec![i]);
            }
        }
    }
    // Asked for again, by a message that quotes some of it.
    let again: HashSet<&str> = messages.iter().filter(|m| redo(m)).filter_map(|m| Some(m.reply_to.as_ref()?.msg.as_str())).collect();
    let mut out = Vec::new();
    let all = turns.len();
    for (n, t) in turns.into_iter().enumerate() {
        let m = &messages[t[0]];
        if m.from == "you" || m.from == "system" || !OWN.contains(&m.kind.as_str()) {
            match m.kind.as_str() {
                "text" if m.text.is_empty() && m.files.is_empty() && m.spells.is_empty() && m.asks.is_empty() && m.skill.is_none() => {}
                "text" if redo(m) => out.push(Row::Redo(t[0])),
                "text" => out.push(Row::Text { at: t[0], head: true }),
                "poll" => out.push(Row::Poll(t[0])),
                // How it ended is for the agents: its card shows it.
                "knowledge" if m.change.as_ref().is_some_and(|c| !c.outcome.is_empty()) => {}
                "knowledge" if m.change.is_some() => out.push(Row::Change(t[0])),
                _ => out.push(Row::Note(t[0])),
            }
            continue;
        }
        if t.iter().any(|&i| again.contains(messages[i].id.as_str())) && !unfolded.contains(&earlier(m)) {
            out.push(Row::Earlier(t[0]));
            continue;
        }
        let of = |kind: &str| t.iter().copied().filter(|&i| messages[i].kind == kind).collect::<Vec<_>>();
        let words: Vec<usize> = of("text").into_iter().filter(|&i| !messages[i].text.is_empty() || messages[i].streaming).collect();
        let calls = of("tool");
        let plans: Vec<usize> = of("todo").into_iter().filter(|&i| !messages[i].todos.is_empty()).collect();
        let cards: Vec<Row> = t.iter().filter_map(|&i| match messages[i].kind.as_str() {
            "permission" => Some(Row::Ask(i)),
            // Written anew in the same turn, it is one document: the card of its latest writing.
            "doc" => (!t.iter().any(|&j| j > i && messages[j].kind == "doc" && messages[j].doc == messages[i].doc)).then_some(Row::Doc(i)),
            "error" => Some(Row::Note(i)),
            _ => None,
        }).collect();
        let thought = of("think").into_iter().find(|&i| messages[i].steps.iter().any(|s| !s.text.trim().is_empty()));
        if words.is_empty() && (calls.is_empty() && thought.is_none() && cards.is_empty() && plans.is_empty() || all > 1 && cut.contains(&n)) {
            continue;
        }
        if words.is_empty() || thought.is_some() {
            out.push(Row::Name(t[0]));
        }
        out.extend(thought.map(|at| Row::Think { at, calls: calls.clone() }));
        out.extend(words.iter().enumerate().map(|(k, &at)| Row::Text { at, head: k == 0 && thought.is_none() }));
        let all = media::shared(calls.iter().map(|&i| &messages[i]));
        if !all.is_empty() {
            out.push(Row::Media { at: calls[0], all });
        }
        out.extend(plans.into_iter().map(Row::Todo));
        let (subs, calls): (Vec<usize>, Vec<usize>) = calls.into_iter().partition(|&i| messages[i].sub.is_some());
        if !subs.is_empty() {
            out.push(Row::Subs(subs));
        }
        if !calls.is_empty() {
            out.push(Row::Tools(calls));
        }
        out.extend(cards);
        if let Some(&last) = words.last() {
            out.push(Row::End(last));
        }
    }
    out.extend(asks);
    out
}

/// The line that says where the last stretch put away was; not while what is before it isn't fetched.
fn put_away(lines: &mut Vec<Row>, chat: &Chat) {
    let Some((recap, r)) = chat.recaps.iter().enumerate().max_by_key(|(_, r)| r.to) else { return };
    let at = chat.messages.iter().position(|m| m.seq > r.to).unwrap_or(chat.messages.len());
    if at == 0 && chat.older > 0 {
        return;
    }
    let before = lines.iter().position(|l| l.at().0 >= at).unwrap_or(lines.len());
    lines.insert(before, Row::Away { at, recap });
}

fn redo(m: &Msg) -> bool {
    m.from == "you" && m.asks.iter().any(|a| a == "redo")
}

/// What an earlier answer that is opened is kept as, among what is unfolded.
fn earlier(m: &Msg) -> String {
    format!("earlier {}", m.id)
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
        // With the window split, what is selected is in the one in use.
        let used = self.open.as_deref() == Some(panel);
        if self.lines.get(panel).is_none_or(|l| l.0 != chat.rev) {
            let mut lines = rows(&chat.messages, chat.older > 0, &self.unfolded, &chat.waiting);
            put_away(&mut lines, chat);
            self.lines.insert(panel.into(), (chat.rev, lines));
        }
        if self.read.len() > READ {
            self.read.clear();
        }
        let root = self.root_of(panel);
        let (lines, read, unfolded, acts, shown) = (&self.lines[panel].1, &mut self.read, &mut self.unfolded, &mut self.acts, &mut self.media);
        let (books, chip, cards) = (&mut self.model.books, &mut self.know.chip, &mut self.cards);
        // Each agent's latest turn is marked, by where its name is.
        let mut newest: HashMap<&str, usize> = HashMap::new();
        // Of these, the row that ends it: shown once it is done.
        let mut last: HashMap<&str, usize> = HashMap::new();
        for r in lines {
            match r {
                Row::Text { at, head: true } | Row::Name(at) => drop(newest.insert(&chat.messages[*at].from, *at)),
                Row::End(at) => drop(last.insert(&chat.messages[*at].from, *at)),
                _ => {}
            }
        }
        let at_work = |from: &str| chat.members.iter().any(|m| m.id == from && !m.idle());
        // Where the turn of each at work begins, and what turns there: the tool it runs, else what
        // it thought, else its name.
        let turning: HashMap<&str, (usize, Turning)> = chat.members.iter().filter(|m| !m.idle()).map(|who| {
            let (mut began, mut on) = (0, if who.waits() { Turning::Nothing } else { Turning::Name });
            for (i, m) in chat.messages.iter().enumerate().rev().filter(|(_, m)| m.from == who.id && m.run.is_none()) {
                on = match on {
                    Turning::Name | Turning::Thought if m.kind == "tool" && m.under_way() => Turning::Tool,
                    Turning::Name if m.steps.iter().any(|s| !s.text.trim().is_empty()) => Turning::Thought,
                    on => on,
                };
                if m.turn {
                    began = i;
                    break;
                }
            }
            (who.id.as_str(), (began, on))
        }).collect();
        let turns_on = |at: usize, on: Turning| turning.get(chat.messages[at].from.as_str()).is_some_and(|t| at >= t.0 && t.1 == on);
        // A press of the other button: what is selected then is what its menu is about.
        if used && ui.input().secondary {
            self.menu_quote = self.selected.take().map(|s| (s.msg, s.text));
            self.hushed = ui.selected_text().map(|(t, ..)| t.trim().to_string());
        }
        let picked = self.menu_quote.clone();
        let accounts = self.model.accounts.as_deref().unwrap_or_default();
        let logins: HashMap<&str, String> = chat.members.iter().filter_map(|m| {
            let a = accounts.iter().find(|a| a.id == m.account && a.kind == m.kind).or(accounts.iter().find(|a| a.kind == m.kind && a.id == format!("{}-default", m.kind)))?;
            Some((m.id.as_str(), if a.name.is_empty() { a.email.clone() } else { a.name.clone() }))
        }).collect();
        let cut = self.rewinding.as_ref().filter(|r| r.0 == panel).and_then(|r| chat.messages.iter().position(|m| m.id == r.1));
        // Where each message drawn is, for whose words are selected.
        let mut places: Vec<(usize, Rect)> = Vec::new();
        let mut link = None;
        let mut opened = false;
        // Its own place for each chat: one goes back to where it was read.
        let logins = &logins;
        let covered = self.materials.map(|_| self.mat.left());
        let (top, away) = ui.key(panel, |ui| ui.column().fill().children(|ui| {
            // The turn the pointer is on, by its first line.
            let over = ui.local("turn", || None::<usize>);
            let mut on = None;
            let at = ui.pointer();
            let log = ui.list(lines.len()).fill().estimated_row_height(90).stick_to_end().row_key(|i| {
                let (at, part) = lines[i].at();
                (chat.messages.get(at).map_or("", |m| m.id.as_str()), part)
            });
            let log = log.show(|ui, i| {
                let doomed = cut.is_some_and(|c| lines[i].at().0 >= c);
                let first = doomed && (i == 0 || cut.is_some_and(|c| lines[i - 1].at().0 < c));
                let (_, row) = ui.column().w_fill().children_with_response(|ui| {
                if first {
                    ui.column().w_fill().px(20).pt(10).gap(6).items_center().children(|ui| {
                        ui.column().w_fill().max_w(WIDE).h(1).bg(l.err.alpha(0.7)).children(|_| {});
                        ui.text(tr!("送出後，從這裡開始的訊息都會被刪除")).text_size(12).text_color(l.err);
                    });
                }
                ui.row().w_fill().px(20).justify_center().opacity(if doomed { 0.35 } else { 1.0 }).when(i + 1 == lines.len(), |r| r.pb(56)).children(|ui| {
                    ui.column().w_fill().max_w(WIDE).children(|ui| match &lines[i] {
                        Row::Name(at) => {
                            let m = &chat.messages[*at];
                            Say { chat, m, read, acts, panel, media: shown, root: &root, cards, over: over == Some(*at), logins }.named(ui, newest.get(m.from.as_str()) == Some(at), turns_on(*at, Turning::Name));
                        }
                        Row::Text { at, head } => {
                            let m = &chat.messages[*at];
                            let mut say = Say { chat, m, read, acts, panel, media: shown, root: &root, cards, over: over == Some(*at), logins };
                            let (clicked, r) = if m.from == "you" { say.mine(ui) } else { say.theirs(ui, *head, newest.get(m.from.as_str()) == Some(at), turns_on(*at, Turning::Name)) };
                            link = link.take().or(clicked);
                            places.push((*at, r.rect()));
                            let quote = picked.as_ref().filter(|p| p.0 == m.id).map_or("", |p| &p.1);
                            ui.context_menu(&r).over_text().children(|ui| menu(ui, acts, chat, m, quote, panel));
                        }
                        Row::End(at) => {
                            let m = &chat.messages[*at];
                            // Its room is kept while it works: all above it would jump.
                            if m.streaming || at_work(&m.from) && last.get(m.from.as_str()) == Some(at) {
                                ui.column().h(34).children(|_| {});
                            } else {
                                Say { chat, m, read, acts, panel, media: shown, root: &root, cards, over: false, logins }.actions(ui);
                            }
                        }
                        Row::Think { at, calls } => ui.column().w_fill().pl(IN - 8).children(|ui| {
                            let calls: Vec<&Msg> = calls.iter().map(|i| &chat.messages[*i]).collect();
                            let m = &chat.messages[*at];
                            let going = turning.get(m.from.as_str()).is_some_and(|t| *at >= t.0);
                            thought(ui, m, &calls, going, turns_on(*at, Turning::Thought), unfolded);
                        }),
                        Row::Media { all, .. } => ui.column().w_fill().pl(IN).pt(6).children(|ui| shown.show(ui, acts, all, panel, &root)),
                        Row::Todo(at) => {
                            let m = &chat.messages[*at];
                            // The last it wrote in a turn still going.
                            let live = at_work(&m.from) && chat.messages.iter().rev().find(|x| x.from == m.from && (x.kind == "todo" || x.turn)).is_some_and(|x| x.id == m.id);
                            ui.column().w_fill().pl(IN).pt(4).children(|ui| plan(ui, m, live, unfolded));
                        }
                        Row::Earlier(at) => ui.column().w_fill().pl(IN - 8).pt(14).children(|ui| {
                            let m = &chat.messages[*at];
                            let mut th = ui.theme();
                            th.foreground = l.dim;
                            if ui.with_theme(th, |ui| ui.button(tr!("@{} · 先前的回答 · 已重答", chat.name(&m.from))).icon(icons::RELOAD.at(12.0)).small().ghost().clicked()) {
                                unfolded.insert(earlier(m));
                                opened = true;
                            }
                        }),
                        Row::Redo(at) => ui.row().w_fill().pt(10).gap(6).justify_end().items_center().children(|ui| {
                            let m = &chat.messages[*at];
                            let who = m.to.first().or(m.reply_to.as_ref().map(|r| &r.from));
                            ui.icon(icons::RELOAD).size(12).text_color(l.dim);
                            ui.text(tr!("已請 @{} 重新回答", who.map_or("agent".into(), |w| chat.name(w)))).text_size(12.5).text_color(l.dim);
                        }),
                        Row::Tools(calls) => ui.column().w_fill().pl(IN - 8).py(3).children(|ui| {
                            let going = turning.get(chat.messages[calls[0]].from.as_str()).is_some_and(|t| calls[0] >= t.0);
                            let calls: Vec<&Msg> = calls.iter().map(|i| &chat.messages[*i]).collect();
                            tools(ui, &calls, going, unfolded)
                        }),
                        Row::Subs(all) => ui.column().w_fill().pl(IN - 8).py(3).children(|ui| {
                            let who = chat.members.iter().find(|m| m.id == chat.messages[all[0]].from);
                            let going = turning.get(chat.messages[all[0]].from.as_str()).is_some_and(|t| all[0] >= t.0);
                            // One in the background goes on after its turn.
                            let alive = going || who.is_some_and(|w| !w.bg_tasks.is_empty());
                            let all: Vec<&Msg> = all.iter().map(|i| &chat.messages[*i]).collect();
                            subs(ui, chat, &all, alive, unfolded)
                        }),
                        Row::Ask(at) => ui.column().w_fill().pl(IN).py(6).children(|ui| ask(ui, acts, chat, &chat.messages[*at])),
                        Row::Poll(at) => ui.column().w_fill().pl(IN).py(8).children(|ui| match chat.polls.iter().find(|p| p.id == chat.messages[*at].poll) {
                            Some(p) => poll(ui, acts, chat, p, panel),
                            None => drop(ui.text(tr!("這場投票不在了")).text_size(12.5).text_color(l.dim)),
                        }),
                        Row::Doc(at) => ui.column().w_fill().pl(IN).py(6).children(|ui| {
                            let m = &chat.messages[*at];
                            let card = ui.row().max_w(460).px(12).py(9).gap(10).items_center().rounded(10).border(1, l.line).bg(l.raised);
                            let (_, r) = card.hover(|s| s.border(1, l.line_strong)).children_with_response(|ui| {
                                ui.icon(icons::DOC).size(16).text_color(l.dim);
                                ui.column().w_fill().children(|ui| {
                                    ui.text(&m.title).text_size(13.5).font_semibold().truncate();
                                    ui.text(tr!("@{} 的文件{}", chat.name(&m.from), if crate::web::there() { "" } else { tr!(" · 用瀏覽器打開") })).text_size(11.5).text_color(l.dim);
                                });
                            });
                            ui.context_menu(&r).over_text().children(|ui| menu(ui, acts, chat, m, "", panel));
                            if r.clicked() {
                                acts.push(Act::Doc { panel: panel.into(), id: m.doc.clone() });
                            }
                        }),
                        Row::Change(at) => ui.column().w_fill().pl(IN).py(6).children(|ui| {
                            let m = &chat.messages[*at];
                            if let Some(c) = &m.change {
                                crate::know::change(ui, l, acts, books, m, c, panel, unfolded);
                            }
                        }),
                        Row::Away { recap, .. } => ui.row().w_fill().py(8).gap(6).items_center().justify_center().children(|ui| {
                            let r = &chat.recaps[*recap];
                            ui.icon(if r.deleted { icons::TRASH } else { icons::RECAP }).size(13).text_color(l.dim);
                            let words = if r.deleted { tr!("封存的聊天訊息 #{}–#{} 已永久刪除", r.from, r.to) } else { tr!("聊天訊息已封存 #{}–#{}", r.from, r.to) };
                            ui.text(words).text_size(12.5).text_color(l.dim);
                            if !r.deleted && ui.button(tr!("打開")).ghost().small().clicked() {
                                acts.push(Act::Recap { panel: panel.into(), id: r.id, at: None });
                            }
                            if chat.recaps.len() > 1 {
                                ui.text(tr!("還有 {} 份更早的", chat.recaps.len() - 1)).text_size(12.5).text_color(l.dim);
                                if ui.button(tr!("全部")).ghost().small().clicked() {
                                    *chip = "recap".into();
                                    acts.push(Act::Materials(crate::materials::Tab::Know));
                                }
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
                let r = row.rect();
                if at.is_some_and(|(x, y)| (r.x..r.right()).contains(&x) && (r.y..r.bottom()).contains(&y)) {
                    on = lines[..=i].iter().rev().find_map(|r| match r {
                        Row::Name(at) | Row::Text { at, head: true } => Some(*at),
                        _ => None,
                    });
                }
            });
            // Not of what lies under the box, or under the materials.
            let r = log.rect();
            let on = on.filter(|_| at.is_some_and(|(x, y)| (r.y..r.bottom()).contains(&y) && covered.is_none_or(|left| x < left)));
            if on != over {
                ui.local_mut("turn", || None, |o| *o = on);
                ui.request_repaint();
            }
            let away = !ui.is_scrolled_to_end(&log);
            // Over the log, taking none of its room.
            if away {
                let row = ui.row().w_fill().absolute().left(0).bottom(10).justify_center();
                if row.children(|ui| ui.button(tr!("回到最新")).icon(icons::DOWN).small().clicked()) {
                    ui.scroll_to_end(&log);
                }
            }
            #[cfg(test)]
            if let Some(m) = ui.scroll_metrics(&log) {
                self.at = (m.offset, m.max_offset());
            }
            (ui.top_row(&log).0, away)
        }));
        if opened {
            // Its lines are worked out again.
            self.lines.remove(panel);
            ui.request_repaint();
        }
        if let Some(url) = link {
            // Only the web's: a message must not open whatever program a link names.
            if url.starts_with("https://") || url.starts_with("http://") {
                self.acts.push(Act::Page(url));
            }
        }
        if used {
            self.beside_selected(ui, panel, &places);
        }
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
        // Those the other menu was opened on have it, not this one too.
        if self.hushed.is_some() && self.hushed != now.as_ref().map(|n| n.0.clone()) {
            self.hushed = None;
        }
        match now.filter(|(t, ..)| !t.is_empty() && self.hushed.is_none()) {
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
        let at = Place::At(s.at.0.min(w - s.menu.w.max(160.0) - 10.0), (s.at.1 + 6.0).min(h - 90.0));
        let key = ui.input().text == "r" && ui.selected_text().is_some();
        let mut done = false;
        let (_, menu) = ui.overlay(at).p(5).gap(1).min_w(160).bg(l.menu).border(1, l.line_strong).rounded(12).shadow(18, 6, cpui::Color::hex(0).alpha(0.35)).children_with_response(|ui| {
            for (icon, name, hint) in [(icons::REPLY, tr!("引用回覆"), "R"), (icons::THREAD, tr!("討論這段"), "")] {
                ui.key(name, |ui| {
                    // An agent's words alone have a conversation to go back to.
                    if hint.is_empty() && m.from == "you" {
                        return;
                    }
                    let (_, r) = ui.row().w_fill().h(32).px(10).gap(8).items_center().rounded(8).hover(|s| s.bg(l.sel)).children_with_response(|ui| {
                        ui.icon(icon).size(14).text_color(l.dim);
                        ui.text(name).text_size(13.5).truncate();
                        ui.spacer();
                        ui.text(hint).text_size(11).text_color(l.dim);
                    });
                    if r.clicked() || (key && !hint.is_empty()) {
                        done = true;
                        self.acts.push(match hint {
                            "" => Act::Discuss { panel: panel.into(), msg: s.msg.clone(), quote: s.text.clone() },
                            _ => Act::Quote { panel: panel.into(), seq: m.seq, who: said_by(chat, m), text: s.text.clone(), doubt: false },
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
    media: &'a mut Media,
    root: &'a std::path::Path,
    cards: &'a mut crate::openui::Kept,
    /// The pointer is on this turn, wherever in it: what ran it is told.
    over: bool,
    /// Whose login each agent has.
    logins: &'a HashMap<&'a str, String>,
}

impl Say<'_> {
    fn words(&mut self, ui: &mut Ui<'_>, size: f32) -> Option<String> {
        let m = self.m;
        let mut h = DefaultHasher::new();
        m.text.hash(&mut h);
        let who = self.chat.names(look(ui).accent);
        format!("{who:?}").hash(&mut h);
        let h = h.finish();
        let blocks = match self.read.get(&m.id) {
            Some((was, b)) if *was == h => b.clone(),
            _ => {
                let mut b = markdown::parse(&m.text);
                markdown::name(&mut b, &who);
                let b = Rc::new(b);
                self.read.insert(m.id.clone(), (h, b.clone()));
                b
            }
        };
        let link = crate::openui::show(ui, &blocks, size, self.chat, m, self.panel, self.acts, self.cards);
        let l = look(ui);
        self.with_it(ui);
        for (i, t) in m.translations.iter().enumerate() {
            ui.key(("translated", i), |ui| {
                ui.row().w_fill().gap(10).items_stretch().children(|ui| {
                    ui.column().w(2).bg(l.accent.alpha(0.6)).rounded_full().children(|_| {});
                    let text = if t.failed { tr!("翻譯失敗") } else if t.text.is_empty() { tr!("翻譯中…") } else { &t.text };
                    ui.text(text).text_size(14).line_height(22).text_color(l.fg2).selectable().w_fill();
                });
            });
        }
        link
    }

    /// What went with the words: what was asked for by a button, spells, a Skill, files.
    fn with_it(&mut self, ui: &mut Ui<'_>) {
        let m = self.m;
        if m.files.is_empty() && m.spells.is_empty() && m.asks.is_empty() && m.skill.is_none() {
            return;
        }
        let l = look(ui);
        let chip = |ui: &mut Ui<'_>, icon: crate::look::Icon, name: &str, tip: &str| {
            ui.key((name, "chip"), |ui| {
                let (_, r) = ui.row().h(24).px(8).gap(4).items_center().rounded(12).border(1, l.accent.alpha(0.33)).bg(l.accent.alpha(0.08)).children_with_response(|ui| {
                    ui.icon(icon).size(12).text_color(l.accent);
                    ui.text(format_args!("→ {name}")).text_size(12).text_color(l.accent);
                });
                ui.tooltip(&r, tip);
            });
        };
        ui.flow().gap(6).items_center().children(|ui| {
            for a in &m.asks {
                if a != "redo" {
                    let (icon, name) = asked(a);
                    chip(ui, icon, name, name);
                }
            }
            for s in &m.spells {
                chip(ui, icons::ASKS, &s.name, &s.prompt);
            }
            if let Some(s) = &m.skill {
                chip(ui, icons::SKILL, &tr!("用 {s}"), tr!("請 agent 用這個 Skill 回答"));
            }
            for f in &m.files {
                ui.key(f, |ui| {
                    if media::kind_of(f) == Some(media::Kind::Picture) {
                        let (shown, pressed) = self.media.chip(ui, f, self.root, (70.0, 44.0));
                        if pressed {
                            self.acts.push(Act::Picture { panel: self.panel.into(), path: f.clone() });
                        }
                        if shown {
                            return;
                        }
                    }
                    let name = f.rsplit(['/', '\\']).next().unwrap_or(f);
                    if ui.button(name).icon(icons::ATTACH).ghost().small().tooltip(f).clicked() {
                        self.acts.push(Act::File { panel: self.panel.into(), path: f.clone() });
                    }
                });
            }
        });
    }

    /// The human's: a bubble on the right.
    fn mine(&mut self, ui: &mut Ui<'_>) -> (Option<String>, Response) {
        let l = look(ui);
        let most = ui.available_width() * 0.78;
        ui.column().w_fill().pt(22).pb(6).gap(2).items_end().children_with_response(|ui| {
            let over = ui.local("over", || false);
            // A table takes the room it is given and asks for none, so its bubble is given it.
            let table = Some(&self.m.text).filter(|t| t.contains('|')).and_then(|t| crate::markdown::table_width(&crate::markdown::parse(t), 13.5));
            let bubble = ui.column().max_w(most);
            let bubble = if let Some(w) = table { bubble.w((w + 31.0).min(most)) } else { bubble };
            let link = bubble.px(15).py(11).gap(6).rounded(16).bg(l.bubble).children(|ui| self.words(ui, 13.5));
            let (_, r) = ui.row().h(28).gap(4).items_center().opacity(if over { 1.0 } else { 0.0 }).children_with_response(|ui| {
                ui.text(format_args!("#{} · {}", self.m.seq, clock(self.m.ts))).text_size(11.5).text_color(l.dim);
                if tool(ui, icons::COPY.at(15.0), tr!("複製文字"), false).clicked() {
                    ui.copy_text(&self.m.text);
                    self.acts.push(Act::Say(tr!("已複製").into()));
                }
            });
            // Seen while the pointer is on the message's own lines.
            let at = ui.pointer();
            let row = r.rect();
            ui.local_mut("over", || false, |o| *o = at.is_some_and(|(_, y)| y <= row.bottom() && y >= row.y - 60.0));
            link
        })
    }

    /// Over an agent's turn: its face and name, and while the pointer is there what ran it, and when.
    fn title(&mut self, ui: &mut Ui<'_>, newest: bool, turns: bool) {
        let (l, m, over) = (look(ui), self.m, self.over);
        let who = self.chat.members.iter().find(|x| x.id == m.from);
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
                if turns {
                    ui.spinner().size(12);
                }
                if over {
                    ui.text(self.about(who)).text_size(12).text_color(l.dim).truncate();
                }
            });
        });
    }

    /// What ran a turn, when, for how long, and what it took.
    fn about(&self, who: Option<&Member>) -> String {
        let (m, none) = (self.m, crate::model::Spent::default());
        // Kept with the first of its turn, which may be a thought or a tool.
        let i = self.chat.messages.iter().rposition(|x| x.id == m.id).unwrap_or(0);
        let mut turn = self.chat.messages[..=i].iter().rev().filter(|x| x.from == m.from);
        let u = turn.find(|x| x.turn || x.usage.is_some()).and_then(|x| x.usage.as_ref()).unwrap_or(&none);
        // The one it ran on: the agent may have another by now.
        let model = u.model.as_deref().map(named_model).or(who.map(|w| w.model_name())).unwrap_or_default();
        let began = u.started.unwrap_or(m.ts);
        let took = u.ended.map(|e| took(e.saturating_sub(began)));
        let tokens = (u.input + u.output > 0).then(|| format!("{} tokens", crate::dash::tokens(u.input + u.output)));
        let cost = u.cost_usd.map(|c| if c < 0.01 { "<$0.01".into() } else { format!("${c:.2}") });
        let all = [Some(format!("#{}", m.seq)), Some(model), self.logins.get(m.from.as_str()).cloned(), Some(clock(began)), took, tokens, cost];
        all.into_iter().flatten().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ")
    }

    fn named(&mut self, ui: &mut Ui<'_>, newest: bool, turns: bool) {
        ui.column().w_fill().pt(22).pb(2).children(|ui| self.title(ui, newest, turns));
    }

    fn theirs(&mut self, ui: &mut Ui<'_>, head: bool, newest: bool, turns: bool) -> (Option<String>, Response) {
        ui.column().w_fill().pt(if head { 22 } else { 6 }).children_with_response(|ui| {
            if head {
                self.title(ui, newest, turns);
            }
            ui.column().w_fill().pl(IN).pt(if head { 5 } else { 0 }).gap(9).children(|ui| self.words(ui, 15.0))
        })
    }

    fn actions(&mut self, ui: &mut Ui<'_>) {
        let (m, panel) = (self.m, self.panel);
        let rated = self.chat.ratings.iter().find(|r| r.msg == m.id).map(|r| r.up);
        ui.row().w_fill().pl(IN - 8).pt(6).gap(2).children(|ui| {
            if tool(ui, icons::COPY.at(15.0), tr!("複製文字"), false).clicked() {
                ui.copy_text(&m.text);
                self.acts.push(Act::Say(tr!("已複製").into()));
            }
            for (icon, tip, up) in [(icons::THUMB_UP.at(15.0), tr!("說得對：記進 Wiki"), true), (icons::THUMB_DOWN.at(15.0), tr!("有地方不對"), false)] {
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
            if tool(ui, icons::RELOAD.at(15.0), tr!("重新回答"), false).clicked() {
                self.acts.push(Act::Send(json!({ "t": "msg_redo", "panel": panel, "msg": m.id })));
            }
            if tool(ui, icons::TRANSLATE.at(15.0), tr!("翻譯"), false).clicked() && m.translations.is_empty() {
                self.acts.push(Act::Send(json!({ "t": "ws_translate", "panel": panel, "msg": m.id, "quote": m.text })));
            }
        });
    }
}

/// Whose words, as a quote of them says it.
pub fn said_by(chat: &Chat, m: &Msg) -> String {
    match m.kind.as_str() {
        "doc" => tr!("文件「{}」", m.title),
        _ if m.from == "you" => tr!("你").into(),
        _ => format!("@{}", chat.name(&m.from)),
    }
}

/// What a message's menu offers (MessageMenu in ui/src/WorkspaceView.tsx); `quote`: the words of it
/// that were selected.
fn menu(ui: &mut Ui<'_>, acts: &mut Vec<Act>, chat: &Chat, m: &Msg, quote: &str, panel: &str) {
    let (theirs, words) = (m.from != "you", m.kind == "text");
    let answer = |text: &str, doubt| Act::Quote { panel: panel.into(), seq: m.seq, who: said_by(chat, m), text: text.into(), doubt };
    if ui.menu_item(tr!("引用回覆")).icon(icons::REPLY).clicked() {
        acts.push(answer("", false));
    }
    if !quote.is_empty() && ui.menu_item(tr!("引用選取的這段")).icon(icons::REPLY).clicked() {
        acts.push(answer(quote, false));
    }
    if m.kind == "doc" && ui.menu_item(tr!("在新視窗打開")).icon(icons::OPEN).clicked() {
        acts.push(Act::DocWindow { panel: panel.into(), id: m.doc.clone() });
    }
    if m.kind == "doc" && ui.menu_item(tr!("用系統瀏覽器打開")).icon(icons::BROWSER).clicked() {
        acts.push(Act::DocOutside { panel: panel.into(), id: m.doc.clone() });
    }
    if !theirs && ui.menu_item(tr!("從這則重新開始（Rewind）")).icon(icons::REWIND).clicked() {
        acts.push(Act::Rewind(Some((panel.into(), m.id.clone()))));
    }
    if theirs && words && !m.streaming {
        if chat.doubts.iter().any(|d| d.msg == m.id && d.ask.is_empty() && d.state != "checking") {
            if ui.menu_item(tr!("取消疑慮")).icon(icons::FLAG).clicked() {
                acts.push(Act::Send(json!({ "t": "doubt_clear", "panel": panel, "msg": m.id })));
            }
        } else if ui.menu_item(if quote.is_empty() { tr!("標記有疑慮") } else { tr!("對選取的部分標記疑慮") }).icon(icons::FLAG).clicked() {
            acts.push(answer(quote, true));
        }
        let whole = chat.threads.iter().filter(|t| t.msg == m.id && t.whole && !t.removed).max_by_key(|t| t.updated);
        if ui.menu_item(if whole.is_some() { tr!("打開整則的討論串") } else { tr!("討論整則") }).icon(icons::THREAD).clicked() {
            acts.push(match whole {
                Some(t) => Act::Thread(t.id.clone()),
                None => Act::Discuss { panel: panel.into(), msg: m.id.clone(), quote: String::new() },
            });
        }
        if !quote.is_empty() && ui.menu_item(tr!("討論選取的這段")).icon(icons::THREAD).clicked() {
            acts.push(Act::Discuss { panel: panel.into(), msg: m.id.clone(), quote: quote.into() });
        }
    }
    if words && ui.menu_item(if quote.is_empty() { tr!("複製整則") } else { tr!("複製選取的字") }).icon(icons::COPY).clicked() {
        ui.copy_text(if quote.is_empty() { &m.text } else { quote });
        acts.push(Act::Say(tr!("已複製").into()));
    }
    if m.streaming {
        return;
    }
    ui.menu_separator();
    // Not under an agent's hands.
    let busy: Vec<String> = chat.members.iter().filter(|m| !m.idle()).map(|m| format!("@{}", m.alias)).collect();
    if !busy.is_empty() {
        ui.menu_item(tr!("封存到這裡（等 {} 做完）", busy.join(" "))).icon(icons::RECAP).disabled(true);
    } else if ui.menu_item(tr!("封存到這裡")).icon(icons::RECAP).clicked() {
        acts.push(Act::Archive { panel: panel.into(), upto: Some(m.seq) });
    }
}

/// An agent's to-do list (TodoPlan in ui/src/WorkspaceView.tsx): while it works the step it is on
/// and the next two, the rest behind its first line; afterwards only that line.
fn plan(ui: &mut Ui<'_>, m: &Msg, live: bool, unfolded: &mut HashSet<String>) {
    let (l, ink) = (look(ui), ui.theme().foreground);
    let open = unfolded.contains(&m.id);
    let done = m.todos.iter().filter(|t| t.state == "done").count();
    let stopped = if !live && done < m.todos.len() { tr!(" · 已停止") } else { "" };
    let mut th = ui.theme();
    th.foreground = l.dim;
    let head = tr!("待辦 {done} / {}{stopped}", m.todos.len());
    let icon = if open { icons::DROPDOWN } else { icons::EXPAND };
    let clicked = ui.row().ml(-8).children(|ui| ui.with_theme(th, |ui| ui.button(head).icon(icon).small().ghost().clicked()));
    if clicked {
        if open {
            unfolded.remove(&m.id);
        } else {
            unfolded.insert(m.id.clone());
        }
    }
    // An agent may skip ahead, leaving earlier ones not done.
    let first = m.todos.iter().position(|t| t.state == "doing").or(m.todos.iter().position(|t| t.state != "done"));
    let shown = match first {
        _ if open => 0..m.todos.len(),
        Some(i) if live => i..(i + 3).min(m.todos.len()),
        _ => 0..0,
    };
    for i in shown {
        let t = &m.todos[i];
        ui.key(i, |ui| ui.row().w_fill().pl(18).py(1).gap(9).children(|ui| {
            let color = match t.state.as_str() { "doing" => ink, "done" => l.faint, _ => l.dim };
            let (doing, over) = (t.state == "doing" && live, t.state == "done");
            ui.row().h(20).items_center().children(|ui| {
                ui.canvas(10, 10).pointer_events_none().paint(|p| {
                let mut line = cpui::Path::new();
                if over {
                    line.move_to(0.8, 5.4);
                    line.line_to(3.6, 8.0);
                    line.line_to(9.2, 2.2);
                } else {
                    line.arc((5.0, 5.0), 4.3, 0.0, std::f32::consts::TAU);
                }
                p.stroke_path(&line, cpui::StrokeStyle::new(if over { 1.5 } else { 1.0 }), color);
                // The one it is on is marked and stays still: what runs turns, once in a message.
                if doing {
                    p.rounded(cpui::Rect::new(2.75, 2.75, 4.5, 4.5), 2.25, color);
                }
            }); });
            ui.rich_text::<()>(|x| {
                let run = x.text(&t.text);
                if over { run.line_through(); }
            }).text_size(13).line_height(20).text_color(color).w_fill();
        }));
    }
}

/// `busy`: their agent is at work; one that was stopped leaves calls with no end.
fn tools(ui: &mut Ui<'_>, calls: &[&Msg], busy: bool, unfolded: &mut HashSet<String>) {
    let l = look(ui);
    let id = &calls[0].id;
    let open = unfolded.contains(id);
    let now = calls.iter().position(|c| busy && c.under_way());
    let running = now.is_some();
    let failed = calls.iter().filter(|c| c.is_error).count();
    let label = match (now, failed) {
        // Which, and what for.
        (Some(i), _) => {
            let c = calls[i];
            let said = c.detail.split_once("\n\n").filter(|_| c.name == "Bash").map_or(c.summary.as_str(), |d| d.0);
            let line = said.lines().next().unwrap_or("").trim();
            let short: String = line.chars().take(48).collect();
            let more = if short.len() < line.len() { "…" } else { "" };
            format!("{}{}{short}{more}{}", c.name, if short.is_empty() { "" } else { " · " }, if calls.len() > 1 { tr!(" · 第 {} 個", i + 1) } else { String::new() })
        }
        (None, 0) => tr!("跑了 {} 個工具", calls.len()),
        (None, n) => tr!("跑了 {} 個工具（{n} 個失敗）", calls.len()),
    };
    let icon = if open { icons::DROPDOWN } else { icons::EXPAND };
    let mut th = ui.theme();
    th.foreground = l.dim;
    let clicked = ui.with_theme(th, |ui| ui.button(label).ghost().small().icon(icon).busy(running).clicked());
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
    // The latest few, a line each; the rest, and what one was given and gave, when asked for.
    let every = format!("all:{id}");
    let hidden = if unfolded.contains(&every) { 0 } else { calls.len().saturating_sub(TOOLS_SHOWN) };
    let small = |ui: &mut Ui<'_>, words: String| {
        let mut th = ui.theme();
        th.foreground = l.dim;
        ui.with_theme(th, |ui| ui.button(words).ghost().small().clicked())
    };
    ui.column().w_fill().pl(8).pt(2).children(|ui| {
        if hidden > 0 && small(ui, tr!("顯示前面 {hidden} 個（共 {} 個）", calls.len())) {
            unfolded.insert(every.clone());
        }
        for c in &calls[hidden..] {
            ui.key(&c.id, |ui| call(ui, c, busy, unfolded));
        }
        if small(ui, tr!("收起").into()) {
            unfolded.remove(id);
            unfolded.remove(&every);
        }
    });
}

/// How a subagent stands: what it waits for the human for comes before all else.
#[derive(Clone, Copy, PartialEq)]
enum Stands {
    Asks,
    Runs,
    Failed,
    Done,
    /// Cut off with its agent.
    Stopped,
}

fn stands(chat: &Chat, m: &Msg, alive: bool) -> Stands {
    let Some(s) = &m.sub else { return Stands::Done };
    let pending = |id: &str| chat.messages.iter().rev().any(|p| p.kind == "permission" && p.request_id == id && p.state == "pending");
    // Of a chat of before `done` was told: its call came back.
    let over = s.done || m.result.as_ref().is_some_and(|r| !r.starts_with("Async agent launched"));
    match over {
        true if m.is_error => Stands::Failed,
        true => Stands::Done,
        false if s.calls.iter().any(|c| c.ended.is_none() && c.ask.as_deref().is_some_and(pending)) => Stands::Asks,
        false if alive => Stands::Runs,
        false => Stands::Stopped,
    }
}

/// The subagents of a turn, a line each: what for, how it stands and what it does now. A click opens
/// what it was told, its latest calls and what it told back. Of several, one line says how all stand,
/// folded too.
fn subs(ui: &mut Ui<'_>, chat: &Chat, all: &[&Msg], alive: bool, unfolded: &mut HashSet<String>) {
    let (l, ink) = (look(ui), ui.theme().foreground);
    let how: Vec<Stands> = all.iter().map(|m| stands(chat, m, alive)).collect();
    let shut = format!("subs:{}", all[0].id);
    if all.len() > 1 {
        let folded = unfolded.contains(&shut);
        let (_, r) = ui.row().w_fill().h(26).px(6).gap(8).items_center().rounded(6).hover(|s| s.bg(l.lit(0.5))).children_with_response(|ui| {
            ui.icon(if folded { icons::EXPAND } else { icons::DROPDOWN }).size(12).text_color(l.dim);
            ui.text(tr!("{} 個 subagent", all.len())).text_size(13).text_color(ink);
            let count = |s| how.iter().filter(|h| **h == s).count();
            for (n, words, color) in [
                (count(Stands::Asks), tr!("{} 個等你", count(Stands::Asks)), l.warn),
                (count(Stands::Failed), tr!("{} 個失敗", count(Stands::Failed)), l.err),
                (count(Stands::Runs), tr!("{} 個進行中", count(Stands::Runs)), l.dim),
                (count(Stands::Done), tr!("{} 個完成", count(Stands::Done)), l.dim),
                (count(Stands::Stopped), tr!("{} 個已停止", count(Stands::Stopped)), l.dim),
            ] {
                if n > 0 {
                    ui.text(words).text_size(12.5).text_color(color);
                }
            }
        });
        if r.clicked() {
            flip(unfolded, &shut);
        }
        if folded {
            return;
        }
    }
    ui.column().w_fill().pl(if all.len() > 1 { 14 } else { 0 }).children(|ui| {
        for (m, how) in all.iter().zip(how) {
            ui.key(&m.id, |ui| sub(ui, m, how, unfolded));
        }
    });
}

fn flip(unfolded: &mut HashSet<String>, key: &str) {
    if !unfolded.remove(key) {
        unfolded.insert(key.into());
    }
}

fn sub(ui: &mut Ui<'_>, m: &Msg, how: Stands, unfolded: &mut HashSet<String>) {
    let (l, ink) = (look(ui), ui.theme().foreground);
    let Some(s) = &m.sub else { return };
    let key = format!("sub:{}", m.id);
    let open = unfolded.contains(&key);
    let (_, r) = ui.row().w_fill().h(28).px(6).gap(8).items_center().rounded(6).hover(|s| s.bg(l.lit(0.5))).children_with_response(|ui| {
        ui.icon(if open { icons::DROPDOWN } else { icons::EXPAND }).size(12).text_color(l.dim);
        match how {
            Stands::Runs => drop(ui.spinner().size(11)),
            _ => {
                let color = match how { Stands::Asks => l.warn, Stands::Failed => l.err, Stands::Done => l.ok, _ => l.faint };
                ui.row().w(11).justify_center().children(|ui| ui.column().size(8, 8).rounded(4).bg(color).children(|_| {}));
            }
        }
        let name = m.summary.lines().next().filter(|n| !n.trim().is_empty()).unwrap_or(&m.name);
        ui.text(name).text_size(13).text_color(ink).truncate();
        ui.spacer();
        let used = (s.tools > 0).then(|| tr!("{} 個工具", s.tools));
        let ran = s.ended.or(m.ended).map(|e| took(e.saturating_sub(m.ts)));
        let (words, color) = match how {
            Stands::Asks => (tr!("等你同意").to_string(), l.warn),
            Stands::Failed => (tr!("失敗").to_string(), l.err),
            Stands::Stopped => (tr!("已停止").to_string(), l.dim),
            Stands::Runs => (s.calls.last().map_or_else(|| tr!("執行中…").to_string(), |c| {
                let what: String = c.summary.chars().take(40).collect();
                format!("{} {what}", c.name)
            }), l.dim),
            Stands::Done => ([used, ran].into_iter().flatten().collect::<Vec<_>>().join(" · "), l.dim),
        };
        ui.text(words).text_size(12.5).text_color(color).truncate();
    });
    if r.clicked() {
        flip(unfolded, &key);
    }
    if !open {
        return;
    }
    let small = |ui: &mut Ui<'_>, words: String, icon| {
        let mut th = ui.theme();
        th.foreground = l.dim;
        ui.with_theme(th, |ui| {
            let b = ui.button(words).ghost().small();
            match icon { Some(i) => b.icon(i), None => b }.clicked()
        })
    };
    ui.row().w_fill().pl(11).pb(6).gap(8).children(|ui| {
        ui.column().w(1).h_fill().bg(l.line).children(|_| {});
        ui.column().w_fill().children(|ui| {
            if !m.detail.trim().is_empty() {
                let told = format!("told:{}", m.id);
                let shown = unfolded.contains(&told);
                if small(ui, tr!("交代了什麼").into(), Some(if shown { icons::DROPDOWN } else { icons::EXPAND })) {
                    flip(unfolded, &told);
                }
                if shown {
                    ui.scroll().w_fill().max_h(220).children(|ui| ui.column().w_fill().px(8).pb(6).children(|ui| drop(ui.text(m.detail.trim()).text_size(12.5).line_height(19).text_color(l.dim).selectable().w_fill())));
                }
            }
            let every = format!("all:{}", m.id);
            let hidden = if unfolded.contains(&every) { 0 } else { s.calls.len().saturating_sub(TOOLS_SHOWN) };
            if hidden > 0 && small(ui, tr!("顯示前面 {hidden} 個（共 {} 個）", s.calls.len()), None) {
                unfolded.insert(every);
            }
            for c in &s.calls[hidden..] {
                ui.key(&c.id, |ui| {
                    ui.row().w_fill().h(24).px(8).gap(8).items_center().children(|ui| {
                        ui.text(&c.name).text_size(12.5).font_semibold().text_color(if c.is_error { l.err } else { ink });
                        ui.text(&c.summary).text_size(12.5).text_color(l.dim).truncate();
                        ui.spacer();
                        let ran = c.ended.map_or(if how == Stands::Runs || how == Stands::Asks { "…".into() } else { "—".into() }, |e| took(e.saturating_sub(c.ts)));
                        ui.text(ran).mono().text_size(11.5).text_color(l.dim2);
                    });
                    if c.is_error && !c.result.is_empty() {
                        ui.row().w_fill().px(8).pb(4).children(|ui| drop(ui.text(c.result.lines().next().unwrap_or("")).mono().text_size(12).text_color(l.err).truncate()));
                    }
                });
            }
            if s.calls.is_empty() && s.tools > 0 {
                ui.row().px(8).py(3).children(|ui| drop(ui.text(tr!("用了 {} 個工具，沒有留下明細", s.tools)).text_size(12.5).text_color(l.dim)));
            }
            // What it says on its way is no report yet.
            let over = matches!(how, Stands::Done | Stands::Failed);
            let said = [s.report.trim(), m.result.as_deref().unwrap_or("").trim()].into_iter().find(|t| !t.is_empty() && !t.starts_with("Async agent launched"));
            if let Some(said) = said.filter(|_| over) {
                ui.column().w_fill().px(8).pt(5).gap(2).children(|ui| {
                    ui.text(tr!("回報")).text_size(12.5).font_semibold().text_color(ink);
                    ui.scroll().w_fill().max_h(260).children(|ui| drop(ui.text(said).text_size(13).line_height(20).text_color(ink).selectable().w_fill()));
                });
            }
        });
    });
}

/// A tool call on a line: when it began, for how long it ran, and what it was. A click opens what
/// it was given and what came back; one that failed says why at once.
fn call(ui: &mut Ui<'_>, c: &Msg, busy: bool, unfolded: &mut HashSet<String>) {
    let (l, ink) = (look(ui), ui.theme().foreground);
    let key = format!("one:{}", c.id);
    let open = unfolded.contains(&key);
    let result = c.result.as_deref().map(str::trim).filter(|r| !r.is_empty());
    let (_, r) = ui.row().w_fill().h(26).px(6).gap(8).items_center().rounded(6).hover(|s| s.bg(l.lit(0.5))).children_with_response(|ui| {
        ui.icon(if open { icons::DROPDOWN } else { icons::EXPAND }).size(12).text_color(l.dim);
        ui.text(format_args!("{}:{:02}", clock(c.ts), c.ts / 1000 % 60)).mono().text_size(11.5).text_color(l.dim2);
        let ran = c.ended.map(|e| took(e.saturating_sub(c.ts))).unwrap_or(if busy && c.under_way() { "…".into() } else { "—".into() });
        ui.text(ran).mono().text_size(11.5).text_color(l.dim2);
        ui.text(&c.name).text_size(12.5).font_semibold().text_color(if c.is_error { l.err } else { ink });
        ui.text(c.summary.lines().next().unwrap_or("")).text_size(12.5).text_color(l.dim).truncate();
    });
    if r.clicked() {
        if open {
            unfolded.remove(&key);
        } else {
            unfolded.insert(key);
        }
    }
    if !open {
        if let Some(why) = result.filter(|_| c.is_error) {
            ui.row().w_fill().pl(26).pb(4).children(|ui| drop(ui.text(why.lines().next().unwrap_or("")).mono().text_size(12).text_color(l.err).truncate()));
        }
        return;
    }
    ui.column().w_fill().pl(26).pt(2).pb(8).children(|ui| ui.column().w_fill().border(1, l.line).rounded(8).px(10).py(7).gap(7).children(|ui| {
        if !c.detail.is_empty() {
            ui.text(&c.detail).mono().text_size(12).text_color(l.dim).selectable().line_clamp(12);
        }
        match result {
            Some(r) => drop(ui.text(r).mono().text_size(12).text_color(if c.is_error { l.err } else { ink }).selectable().line_clamp(12)),
            None => drop(ui.text(if busy && c.under_way() { tr!("執行中…") } else { tr!("沒有輸出") }).text_size(12).text_color(l.dim)),
        }
    }));
}

/// What an agent thought in its turn, in a line under its name (ThinkLine in
/// ui/src/WorkspaceView.tsx): while the turn goes on, the newest of it; then how much and for how
/// long. A click opens all of it, each stretch with the tool call that came after.
fn thought(ui: &mut Ui<'_>, m: &Msg, calls: &[&Msg], going: bool, turns: bool, unfolded: &mut HashSet<String>) {
    let l = look(ui);
    let open = unfolded.contains(&m.id);
    let steps: Vec<_> = m.steps.iter().filter(|s| !s.text.trim().is_empty()).collect();
    let live = m.live && going;
    let head = if live {
        tr!("思考中…").to_string()
    } else {
        let ms = steps.iter().map(|s| s.end.unwrap_or(s.start).saturating_sub(s.start)).sum::<u64>();
        tr!("想了 {} 段 · {}", steps.len(), took(ms.max(1000) / 1000 * 1000))
    };
    let mut th = ui.theme();
    th.foreground = l.dim;
    let clicked = ui.row().w_fill().gap(2).items_center().children(|ui| {
        let b = ui.with_theme(th, |ui| ui.button(head).ghost().small().icon(if open { icons::DROPDOWN } else { icons::EXPAND }).busy(turns).clicked());
        if going && !open {
            let last = steps.last().and_then(|s| s.text.trim().rsplit("\n\n").next()).unwrap_or("");
            let line = last.replace("**", "").replace('`', "").split_whitespace().collect::<Vec<_>>().join(" ");
            ui.text(line).text_size(12.5).italic().text_color(l.dim).truncate();
        }
        b
    });
    if clicked {
        if open {
            unfolded.remove(&m.id);
        } else {
            unfolded.insert(m.id.clone());
        }
    }
    if !open {
        return;
    }
    ui.row().w_fill().pl(14).pt(2).pb(4).gap(12).children(|ui| {
        ui.column().w(2).h_fill().bg(l.line).children(|_| {});
        ui.scroll().w_fill().max_h(260).children(|ui| ui.column().w_fill().gap(10).children(|ui| {
            for (i, s) in steps.iter().enumerate() {
                ui.key(i, |ui| ui.column().w_fill().gap(3).children(|ui| {
                    ui.text(s.text.trim().replace("**", "")).text_size(13).line_height(20).italic().text_color(l.dim).selectable().w_fill();
                    let until = steps.get(i + 1).map_or(u64::MAX, |n| n.start);
                    if let Some(c) = calls.iter().find(|c| c.ts >= s.end.unwrap_or(s.start) && c.ts < until) {
                        ui.text(format_args!("→ {} {}", c.name, c.summary.lines().next().unwrap_or(""))).text_size(12).text_color(l.dim2).truncate();
                    }
                }));
            }
        }));
    });
}

/// May it? Answered here, or said how it was answered.
fn ask(ui: &mut Ui<'_>, acts: &mut Vec<Act>, chat: &Chat, m: &Msg) {
    let l = look(ui);
    let done = match m.state.as_str() {
        "allowed" => Some(tr!("已允許")),
        "always_allowed" => Some(tr!("已允許（以後不再詢問）")),
        "denied" => Some(tr!("已拒絕")),
        _ => None,
    };
    ui.column().w_fill().px(14).py(10).gap(8).rounded(10).border(1, if done.is_none() { l.warn.alpha(0.6) } else { l.line }).children(|ui| {
        ui.row().w_fill().gap(8).children(|ui| {
            ui.icon(icons::KEY).size(15).text_color(if done.is_none() { l.warn } else { l.dim });
            ui.text(tr!("@{} 想要使用 {}", chat.name(&m.from), m.tool)).text_size(13.5).font_semibold();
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
                for (name, decision) in [(tr!("允許"), "allow"), (tr!("以後都允許"), "always"), (tr!("拒絕"), "deny")] {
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
            ui.text(tr!("投票 #{}", p.num)).text_size(12).text_color(l.dim);
            ui.spacer();
            let agents = p.votes.iter().filter(|v| v.voter != "you").count();
            match open {
                true => ui.text(tr!("{agents}/{} 個 agent 已投", p.voters.len())),
                false => ui.text(tr!("已結束")),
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
                            ui.text(tr!("{} 票", votes.len())).text_size(12.5).text_color(l.dim);
                        }
                    });
                    for v in votes.iter().filter(|_| !open) {
                        ui.key(&v.voter, |ui| drop(ui.text(tr!("@{}：{}", chat.name(&v.voter), v.reason)).text_size(12.5).text_color(l.dim)));
                    }
                });
                if open && r.clicked() {
                    acts.push(Act::Send(json!({ "t": "poll_vote", "panel": panel, "poll": p.id, "option": i })));
                }
            });
        }
        if open && ui.button(tr!("結束投票")).ghost().small().clicked() {
            acts.push(Act::Send(json!({ "t": "poll_close", "panel": panel, "poll": p.id })));
        }
    });
}
