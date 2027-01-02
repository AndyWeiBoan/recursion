//! The log: what was said, by whom, and what can be done with it.

use crate::cards::real;
use crate::icons;
use crate::look::{avatar, clock, color_of, look, tool};
use crate::markdown::{self, Block};
use crate::media::{self, Media, Share};
use crate::plan::{keeps_list, step_at, step_of, Plan};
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
const READ: usize = 600;
/// How wide the log's column is at most, and how far in an agent's words begin.
pub const WIDE: u32 = 780;
pub const IN: u32 = 38;

/// How many of a turn's tool calls show when they are opened: the latest.
pub const TOOLS_SHOWN: usize = 5;

/// What turns while an agent is at work: one thing of its turn, always.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Turning {
    Tool,
    Thought,
    Name,
    /// It waits for the human.
    Nothing,
}

pub fn took(ms: u64) -> String {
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
    Think { at: usize, calls: Vec<usize>, plans: Vec<usize> },
    /// What they shared: pictures, sounds, videos.
    Media { at: usize, all: Vec<Share> },
    /// What its agent means to do in a turn, with the turn's calls and thoughts, which stand under
    /// the step they were for (plan.rs).
    Todo { at: usize, calls: Vec<usize>, thoughts: Vec<usize> },
    /// An answer asked for again: only this line of it, until opened.
    Earlier(usize),
    /// What the master asked another agent, with all it did for it folded in.
    Asked(usize),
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
    /// The master stopped: it goes on, or another takes over.
    Stopped(usize),
    Poll(usize),
    Doc(usize),
    Note(usize),
    /// An agent's change to Knowledge, or its wish to.
    Change(usize),
    /// What the turn changed in the project.
    Changed(usize),
    /// Where the last stretch put away was, before this message: which of the chat's recaps.
    Away { at: usize, recap: usize },
    /// Where the chat went into Parallel (`on`) or came back, before this message.
    Mode { at: usize, on: bool },
}

impl Row {
    /// The message it is of, and which of that one's rows.
    fn at(&self) -> (usize, u8) {
        match self {
            Row::Text { at, .. } | Row::Note(at) | Row::Ask(at) | Row::Stopped(at) | Row::Poll(at) | Row::Doc(at) | Row::Change(at) | Row::Changed(at) | Row::Asked(at) => (*at, 0),
            Row::Tools(calls) | Row::Subs(calls) => (calls[0], 0),
            Row::Name(at) => (*at, 1),
            Row::Think { at, .. } => (*at, 0),
            Row::Todo { at, .. } | Row::Earlier(at) | Row::Redo(at) => (*at, 4),
            Row::End(at) => (*at, 2),
            Row::Media { at, .. } => (*at, 3),
            Row::Away { at, .. } => (*at, 5),
            Row::Mode { at, on } => (*at, 6 + *on as u8),
        }
    }
}

/// Whether a message is the human's, or something that happened to the chat: an agent woken after it
/// begins a reply of its own. Woken again with none in between (what it left running came in, or the
/// answers it waited for), it goes on with the reply it had.
pub fn breaks(m: &Msg) -> bool {
    m.from == "you" || m.from == "system" && !(m.kind == "run" && m.text.is_empty())
}

/// Whether a reply of `who` ends at a message: it broke it, or it is what that one did for the
/// master, which stands with what it was asked. (Said while others are at work, it is by the box and
/// ends nothing yet.)
fn ends(messages: &[Msg], m: &Msg, who: &str, waiting: &[Waiting]) -> bool {
    breaks(m) && !waiting.iter().any(|w| w.msgs.contains(&m.id)) || m.from == who && m.run.is_none() && m.ask.as_ref().is_some_and(|a| !messages.iter().any(|x| x.id == *a && x.kind == "todo"))
}

/// Where the reply a turn is of begins, by where the turn does.
fn reply_of(messages: &[Msg], turn: usize, waiting: &[Waiting]) -> usize {
    let who = &messages[turn].from;
    messages[..turn].iter().enumerate().rev().take_while(|(_, m)| !ends(messages, m, who, waiting)).filter(|(_, m)| m.turn && m.from == *who && m.run.is_none()).last().map_or(turn, |(i, _)| i)
}

/// What each turn of a reply took, by any message of its first turn.
pub fn spent<'a>(messages: &'a [Msg], id: &str, waiting: &[Waiting]) -> Vec<&'a crate::model::Spent> {
    let Some(i) = messages.iter().rposition(|x| x.id == id) else { return vec![] };
    let who = messages[i].from.as_str();
    // Kept with the first of its turn, which may be a thought or a tool.
    let first = messages[..=i].iter().rev().filter(|x| x.from == who).find(|x| x.turn || x.usage.is_some()).and_then(|x| x.usage.as_ref());
    // Woken again it went on in the same reply.
    let more = messages[i + 1..].iter().take_while(|x| !ends(messages, x, who, waiting)).filter(|x| x.from == who && x.turn && x.run.is_none()).filter_map(|x| x.usage.as_ref());
    first.into_iter().chain(more).collect()
}

/// The log's lines, out of a chat's messages; `more`: there are earlier ones, not fetched yet;
/// `unfolded`: with the earlier answers opened; those `waiting` are by the box, not here yet.
/// An agent's turn stands together though others speak in between:
/// its words, its tool calls on a line, then its cards.
pub fn rows(messages: &[Msg], more: bool, unfolded: &HashSet<String>, waiting: &[Waiting]) -> Vec<Row> {
    const OWN: [&str; 9] = ["text", "tool", "doc", "permission", "error", "changes", "todo", "think", "inquiry"];
    let mut turns: Vec<Vec<usize>> = Vec::new();
    let mut open: HashMap<&str, usize> = HashMap::new();
    let listed: HashSet<&str> = messages.iter().filter(|m| m.kind == "todo").map(|m| m.id.as_str()).collect();
    // The latest that ends a reply: a turn after it begins another.
    let mut broke = None;
    // Woken to go on with their replies, and where each did.
    let mut woken: HashSet<&str> = HashSet::new();
    let mut again_at: HashSet<usize> = HashSet::new();
    // What was said of each since its latest words: the lines of the chat's own.
    let mut notes: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut asks = Vec::new();
    let mut answering: HashSet<&str> = HashSet::new();
    // Tools the chat was cut in the middle of wait for the rest of theirs: their line would become
    // another once it comes, and the list lose its place by it.
    let mut cut = Vec::new();
    for (i, m) in messages.iter().enumerate().filter(|(_, m)| m.run.is_none() && (m.kind == "inquiry" || !waiting.iter().any(|w| w.msgs.contains(&m.id)))) {
        if breaks(m) {
            broke = Some(i);
        }
        let joins = |open: &HashMap<&str, usize>, turns: &[Vec<usize>]| open.get(m.from.as_str()).is_some_and(|&t| broke.is_none_or(|b| b < turns[t][0]));
        // What only keeps the list its agent goes on with.
        if m.ask.as_ref().is_some_and(|a| listed.contains(a.as_str())) && (!m.turn || joins(&open, &turns)) {
            if m.turn {
                woken.insert(&m.from);
            }
            continue;
        }
        // Under what the master asked; what it shares in that turn stands by itself.
        if m.ask.is_some() {
            open.remove(m.from.as_str());
            answering.insert(&m.from);
            continue;
        }
        if m.from == "you" || m.from == "system" || !OWN.contains(&m.kind.as_str()) {
            if m.kind == "system" && m.from != "system" {
                notes.entry(&m.from).or_default().push(turns.len());
            }
            turns.push(vec![i]);
            continue;
        }
        // Whoever is asked now is asked at the end, not up in a turn out of sight.
        if m.kind == "permission" && m.state == "pending" {
            asks.push(Row::Ask(i));
            continue;
        }
        match open.get(m.from.as_str()) {
            Some(&t) if (!m.turn || m.kind == "changes" || joins(&open, &turns)) && !(m.kind == "text" && m.from_thread.is_some()) => {
                // Woken: what was said of it meanwhile stands before what it says to that.
                if woken.remove(m.from.as_str()) || m.turn && m.kind != "changes" {
                    again_at.insert(i);
                    for n in notes.remove(m.from.as_str()).unwrap_or_default() {
                        let said = std::mem::take(&mut turns[n]);
                        turns[t].extend(said);
                    }
                    // What it did since is all here, whatever is missing of what was before.
                    cut.retain(|c| *c != t);
                }
                notes.remove(m.from.as_str());
                turns[t].push(i);
            }
            was => {
                if more && was.is_none() && !m.turn && !answering.contains(m.from.as_str()) {
                    cut.push(turns.len());
                }
                open.insert(&m.from, turns.len());
                notes.remove(m.from.as_str());
                turns.push(vec![i]);
            }
        }
    }
    // Asked for again, by a message that quotes some of it.
    let again: HashSet<&str> = messages.iter().filter(|m| redo(m)).filter_map(|m| Some(m.reply_to.as_ref()?.msg.as_str())).collect();
    let mut out = Vec::new();
    let all = turns.len();
    for (n, t) in turns.into_iter().enumerate().filter(|(_, t)| !t.is_empty()) {
        let m = &messages[t[0]];
        if m.from == "you" || m.from == "system" || !OWN.contains(&m.kind.as_str()) {
            match m.kind.as_str() {
                "text" if m.text.is_empty() && m.files.is_empty() && m.spells.is_empty() && m.asks.is_empty() && m.skill.is_none() => {}
                "text" if redo(m) => out.push(Row::Redo(t[0])),
                "text" => out.push(Row::Text { at: t[0], head: true }),
                "poll" => out.push(Row::Poll(t[0])),
                "master_stopped" => out.push(Row::Stopped(t[0])),
                // How it ended is for the agents: its card shows it.
                "knowledge" if m.change.as_ref().is_some_and(|c| !c.outcome.is_empty()) => {}
                "knowledge" if m.change.is_some() => out.push(Row::Change(t[0])),
                // It woke an agent, which says the rest.
                "run" if m.text.is_empty() => {}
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
        let plans: Vec<usize> = of("todo").into_iter().filter(|&i| !messages[i].todos.is_empty() || messages[i].split.is_some()).collect();
        let cards: Vec<Row> = t.iter().filter_map(|&i| match messages[i].kind.as_str() {
            "permission" => Some(Row::Ask(i)),
            "inquiry" => Some(Row::Asked(i)),
            // Written anew in the same turn, it is one document: the card of its latest writing.
            "doc" => (!t.iter().any(|&j| j > i && messages[j].kind == "doc" && messages[j].doc == messages[i].doc)).then_some(Row::Doc(i)),
            "error" => Some(Row::Note(i)),
            "changes" if !messages[i].changed.is_empty() => Some(Row::Changed(i)),
            _ => None,
        }).collect();
        // What is under a step isn't told again beside the list.
        let apart = |ts: u64| !plans.iter().any(|&p| step_at(&messages[p].todos, ts).is_some());
        let told = plans.iter().any(|&p| messages[p].todos.iter().any(|t| t.id != 0));
        let minds: Vec<usize> = of("think").into_iter().filter(|&i| messages[i].steps.iter().any(|s| !s.text.trim().is_empty())).collect();
        // Each time it went to work: what it thought, then its words.
        let mut goes: Vec<Vec<usize>> = Vec::new();
        for &i in &t {
            if goes.is_empty() || again_at.contains(&i) {
                goes.push(vec![]);
            }
            goes.last_mut().unwrap().push(i);
        }
        let thought = |go: &[usize]| go.iter().copied().find(|i| minds.contains(i)).filter(|&i| messages[i].steps.iter().any(|s| !s.text.trim().is_empty() && apart(s.start)));
        let first = thought(&goes[0]);
        if words.is_empty() && (calls.is_empty() && goes.iter().all(|g| thought(g).is_none()) && cards.is_empty() && plans.is_empty() || all > 1 && plans.is_empty() && cut.contains(&n)) {
            continue;
        }
        // Its name is over its first words, unless something else comes before those.
        let mut named = first.is_none() && goes[0].iter().any(|i| words.contains(i));
        if !named {
            out.push(Row::Name(t[0]));
        }
        for go in &goes {
            let calls = || go.iter().copied().filter(|i| calls.contains(i)).collect();
            out.extend(thought(go).map(|at| Row::Think { at, calls: calls(), plans: plans.clone() }));
            for &at in go {
                if words.contains(&at) {
                    out.push(Row::Text { at, head: std::mem::take(&mut named) });
                } else if messages[at].kind == "system" {
                    out.push(Row::Note(at));
                }
            }
        }
        let all = media::shared(calls.iter().map(|&i| &messages[i]));
        if !all.is_empty() {
            out.push(Row::Media { at: calls[0], all });
        }
        let lists: Vec<Row> = plans.iter().map(|&at| Row::Todo { at, calls: calls.clone(), thoughts: minds.clone() }).collect();
        let took: Vec<&Msg> = calls.iter().map(|&i| &messages[i]).filter(|c| !keeps_list(c)).collect();
        let calls: Vec<usize> = calls.into_iter().filter(|&i| !plans.iter().any(|&p| step_of(&messages[p].todos, &took, &messages[i]).is_some()) && !(told && !messages[i].is_error && keeps_list(&messages[i]))).collect();
        let (subs, calls): (Vec<usize>, Vec<usize>) = calls.into_iter().partition(|&i| messages[i].is_sub());
        if !subs.is_empty() {
            out.push(Row::Subs(subs));
        }
        if !calls.is_empty() {
            out.push(Row::Tools(calls));
        }
        // Last: what was done before there was a list stays over it.
        out.extend(lists);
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

/// The line a message is on: its own, or the one its turn's tool calls are folded into.
fn row_of(lines: &[Row], messages: &[Msg], id: &str) -> Option<usize> {
    let i = messages.iter().position(|m| m.id == id)?;
    let own = lines.iter().position(|r| matches!(r, Row::Text { at, .. } | Row::Doc(at) | Row::Note(at) | Row::Asked(at) if *at == i));
    let held = || lines.iter().position(|r| matches!(r, Row::Tools(c) | Row::Subs(c) | Row::Todo { calls: c, .. } if c.contains(&i)));
    // A document written again in its turn has one card, of its latest writing.
    let card = || lines.iter().position(|r| matches!(r, Row::Doc(at) if messages[*at].doc == messages[i].doc && *at > i && !messages[i].doc.is_empty()));
    own.or_else(held).or_else(card)
}

/// The lines that say where the chat was in Parallel, now that it is one conversation again. One
/// in which nothing was said has none, and two with nothing said between them are one.
fn modes(lines: &mut Vec<Row>, chat: &Chat) {
    let all = &chat.messages;
    let said = |from: u64, to: u64| all.iter().any(|m| m.kind != "system" && (from..=to).contains(&m.seq));
    let mut spans: Vec<(u64, u64)> = Vec::new();
    for &(from, to) in chat.mode.past.iter().filter(|p| said(p.0, p.1)) {
        match spans.last_mut() {
            Some(last) if !said(last.1 + 1, from.saturating_sub(1)) => last.1 = to,
            _ => spans.push((from, to)),
        }
    }
    for (seq, on) in spans.into_iter().flat_map(|(from, to)| [(from, true), (to + 1, false)]) {
        let at = all.iter().position(|m| m.seq >= seq).unwrap_or(all.len());
        // Begun before what is fetched: said once that is.
        if at == 0 && chat.older > 0 {
            continue;
        }
        // Between two turns, never in the middle of one.
        let begins = |l: &Row| match l {
            Row::Text { head, .. } => *head,
            Row::Note(i) => ["system", "you", ""].contains(&all[*i].from.as_str()),
            Row::Name(_) | Row::Redo(_) | Row::Earlier(_) | Row::Poll(_) | Row::Change(_) | Row::Stopped(_) => true,
            _ => false,
        };
        let before = lines.iter().position(|l| begins(l) && l.at().0 >= at).unwrap_or(lines.len());
        lines.insert(before, Row::Mode { at, on });
    }
}

fn redo(m: &Msg) -> bool {
    m.from == "you" && m.asks.iter().any(|a| a == "redo")
}

/// What an earlier answer that is opened is kept as, among what is unfolded.
fn earlier(m: &Msg) -> String {
    format!("earlier {}", m.id)
}

/// Opens a file or address with what the system opens it with.
#[cfg(target_arch = "wasm32")]
pub fn open_with_system(what: &str) {
    if crate::web::on_net(what) || what.starts_with("mailto:") {
        let _ = web_sys::window().map(|w| w.open_with_url_and_target_and_features(what, "_blank", "noopener"));
    }
}

/// Opens a file or address with what the system opens it with.
#[cfg(not(target_arch = "wasm32"))]
pub fn open_with_system(what: &str) {
    let with = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    if let Ok(mut child) = std::process::Command::new(with).arg(what).spawn() {
        crate::sys::thread::spawn(move || child.wait());
    }
}

/// Of each agent at work, where its turn begins and what sort of row turns; and that row, by the
/// message it is of.
pub(crate) fn turns<'a>(chat: &'a Chat, lines: &[Row]) -> (HashMap<&'a str, (usize, Turning)>, HashMap<&'a str, usize>) {
    // Where the turn of each at work begins, and what turns there: the tool it runs, else what
    // it thought, else its name. One that has said nothing yet since it went to work has no turn
    // here: its last one is over.
    let turning: HashMap<&str, (usize, Turning)> = chat.members.iter().filter(|m| !m.idle()).filter_map(|who| {
        let (mut began, mut listed, mut on) = (0, false, if who.waits() { Turning::Nothing } else { Turning::Name });
        for (i, m) in chat.messages.iter().enumerate().rev().filter(|(_, m)| m.from == who.id && m.run.is_none()) {
            // At work for another agent: that turns on what it was asked, and nothing of its own here.
            if m.ask.is_some() {
                if m.turn {
                    return None;
                }
                continue;
            }
            on = match on {
                Turning::Name | Turning::Thought if m.kind == "tool" && m.under_way() => Turning::Tool,
                Turning::Name if m.steps.iter().any(|s| !s.text.trim().is_empty()) => Turning::Thought,
                on => on,
            };
            if m.kind == "todo" && m.todos.iter().any(|t| t.state == "doing") {
                listed = true;
            }
            if m.turn {
                if m.ts < who.busy_at {
                    return None;
                }
                began = reply_of(&chat.messages, i, &chat.waiting);
                break;
            }
        }
        // The step it is on turns, and nothing else.
        if listed {
            on = Turning::Nothing;
        }
        Some((who.id.as_str(), (began, on)))
    }).collect();
    // What turns is the last of its kind: with others' words between, a turn has several names,
    // and all of them turning at once don't say which is the one it is on.
    let mut turner: HashMap<&str, usize> = HashMap::new();
    for r in lines {
        let (at, on) = match r {
            Row::Text { at, head: true } | Row::Name(at) => (*at, Turning::Name),
            Row::Think { at, .. } => (*at, Turning::Thought),
            Row::Tools(calls) if calls.iter().any(|c| chat.messages[*c].under_way()) => (calls[0], Turning::Tool),
            _ => continue,
        };
        let from = chat.messages[at].from.as_str();
        if turning.get(from).is_some_and(|t| at >= t.0 && t.1 == on) {
            turner.insert(from, at);
        }
    }
    (turning, turner)
}

impl Window {
    pub fn log(&mut self, ui: &mut Ui<'_>, panel: &str) {
        let l = look(ui);
        self.let_go_found(panel, self.at_end.get(panel).copied().unwrap_or(false));
        self.find_line(panel);
        let chat = &self.model.chats[panel];
        // With the window split, what is selected is in the one in use.
        let card = crate::cards::whose(panel).is_some();
        let used = if card { self.card.as_deref() == Some(panel) } else { self.open.as_deref() == Some(panel) };
        // A card says whose it is at its top: nothing stands in from its edge under a name.
        let (into, edge) = if card { (8, 8) } else { (IN, 20) };
        if self.lines.get(panel).is_none_or(|l| l.0 != chat.rev) {
            let mut lines = rows(&chat.messages, chat.older > 0, &self.unfolded, &chat.waiting);
            put_away(&mut lines, chat);
            if !card {
                modes(&mut lines, chat);
            }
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
        let (turning, turner) = turns(chat, lines);
        let at_work = |from: &str| turning.contains_key(from);
        let turns_on = |at: usize, on: Turning| {
            let from = chat.messages[at].from.as_str();
            turner.get(from) == Some(&at) && turning[from].1 == on
        };
        // A press of the other button: what is selected then is what its menu is about.
        if used && ui.input().secondary {
            self.menu_quote = self.selected.take().map(|s| (s.msg, s.text));
            self.hushed = ui.selected_text().map(|(t, ..)| t.trim().to_string());
            self.hush = true;
        }
        let picked = self.menu_quote.clone();
        let accounts = self.model.accounts.as_deref().unwrap_or_default();
        let logins: HashMap<&str, String> = chat.members.iter().filter_map(|m| {
            let a = accounts.iter().find(|a| a.id == m.account && a.kind == m.kind).or(accounts.iter().find(|a| a.kind == m.kind && a.id == format!("{}-default", m.kind)))?;
            Some((m.id.as_str(), if a.name.is_empty() { a.email.clone() } else { a.name.clone() }))
        }).collect();
        let cut = self.rewinding.as_ref().filter(|r| real(&r.0) == real(panel)).and_then(|r| {
            // From another card it may not be in this one; what comes after it is.
            let from = self.model.chats.get(real(panel)).and_then(|c| c.messages.iter().find(|m| m.id == r.1))?.seq;
            chat.messages.iter().position(|m| m.seq >= from)
        });
        // Where each message drawn is, for whose words are selected.
        let mut places: Vec<(usize, Rect)> = Vec::new();
        let mut link = None;
        let mut opened = false;
        // Something was just folded or unfolded: what was clicked stays where it is, the end isn't kept to.
        let folds = unfolded.clone();
        let held = self.kept.as_ref().is_some_and(|h| h.0 == panel);
        // Its own place for each chat: one goes back to where it was read.
        let logins = &logins;
        // What is looked for: the words, whose, and the one gone to.
        let found = self.model.found.as_ref().filter(|f| self.materials == Some(crate::materials::Tab::Find) && f.panel == real(panel) && (card || used));
        let sought = found.map(|f| (crate::find::words(&f.want.query), f.want.who.clone())).filter(|s| !s.0.is_empty());
        let gone_to = found.and_then(|f| f.hits.get(self.find.at?)).filter(|h| h.recap.is_none());
        let (bg, fg) = (ui.theme().background, ui.theme().foreground);
        let marks = |m: &Msg| {
            let (words, _) = sought.as_ref().filter(|s| s.1.as_ref().is_none_or(|w| *w == m.from))?;
            Some((words.as_slice(), crate::find::ink(l, bg, fg, gone_to.is_some_and(|h| h.id == m.id))))
        };
        // Of the map, the one gone to, till one reads on.
        let mapped = self.materials == Some(crate::materials::Tab::Map);
        let gone_by = self.mat.map.gone.as_ref().filter(|_| mapped).map(|g| g.id.as_str());
        let ringed = gone_by.and_then(|id| row_of(lines, &chat.messages, id));
        let lit = gone_to.and_then(|h| row_of(lines, &chat.messages, &h.id));
        let jump = self.find.jump.clone().filter(|j| j.panel == panel);
        let to = jump.as_ref().and_then(|j| row_of(lines, &chat.messages, &j.id));
        let mut landed: Option<Rect> = None;
        let covered = self.materials.map(|_| self.mat.left());
        // A message to go to: its first line.
        let go = self.go.take_if(|g| g.0 == panel).and_then(|g| {
            let at = chat.messages.iter().position(|m| m.seq == g.1)?;
            lines.iter().position(|r| r.at().0 == at)
        });
        let (top, away, short) = ui.key(panel, |ui| ui.column().fill().children(|ui| {
            // The turn the pointer is on, by its first line.
            let over = ui.local("turn", || None::<usize>);
            let mut on = None;
            let at = ui.pointer();
            // Where each line begins, for the map.
            let (mut begins, mut gone_in_sight) = (vec![], None);
            let log = ui.list(lines.len()).fill().estimated_row_height(90);
            let log = if held { log } else { log.stick_to_end() };
            let log = log.row_key(|i| {
                let (at, part) = lines[i].at();
                (chat.messages.get(at).map_or("", |m| m.id.as_str()), part)
            });
            let log = log.show(|ui, i| {
                let doomed = cut.is_some_and(|c| lines[i].at().0 >= c);
                let first = doomed && (i == 0 || cut.is_some_and(|c| lines[i - 1].at().0 < c));
                let (_, row) = ui.column().w_fill().children_with_response(|ui| {
                if first {
                    ui.column().w_fill().px(edge).pt(10).gap(6).items_center().children(|ui| {
                        ui.column().w_fill().max_w(WIDE).h(1).bg(l.err.alpha(0.7)).children(|_| {});
                        ui.text(tr!("送出後，從這裡開始的訊息都會被刪除")).text_size(12).text_color(l.err);
                    });
                }
                ui.column().w_fill().px(edge).items_center().when(lit == Some(i), |r| r.bg(l.lit(0.28))).opacity(if doomed { 0.35 } else { 1.0 }).when(i + 1 == lines.len(), |r| r.pb(if card { 24 } else { 56 })).children(|ui| {
                    ui.column().w_fill().max_w(WIDE).children(|ui| match &lines[i] {
                        Row::Name(at) => {
                            let m = &chat.messages[*at];
                            let numbered = lines[i + 1..].iter().take(2).any(|r| matches!(r, Row::Text { head: false, .. }));
                            Say { chat, m, read, acts, panel, card, media: shown, root: &root, cards, over: over == Some(*at), logins, numbered, marks: marks(m) }.named(ui, newest.get(m.from.as_str()) == Some(at), turns_on(*at, Turning::Name));
                        }
                        Row::Text { at, head } => {
                            let m = &chat.messages[*at];
                            // Said in several goes, or under a thought: the number over the turn isn't this one's.
                            let numbered = m.from != "you" && (!head || matches!(lines.get(i + 1), Some(Row::Text { head: false, .. })));
                            let mut say = Say { chat, m, read, acts, panel, card, media: shown, root: &root, cards, over: over == Some(*at), logins, numbered, marks: marks(m) };
                            let (clicked, r) = if m.from == "you" { say.mine(ui, ringed == Some(i)) } else { say.theirs(ui, *head, newest.get(m.from.as_str()) == Some(at), turns_on(*at, Turning::Name)) };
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
                                Say { chat, m, read, acts, panel, card, media: shown, root: &root, cards, over: false, logins, numbered: false, marks: marks(m) }.actions(ui);
                            }
                        }
                        Row::Think { at, calls, plans } => ui.column().w_fill().pl(into - 8).children(|ui| {
                            let calls: Vec<&Msg> = calls.iter().map(|i| &chat.messages[*i]).collect();
                            let m = &chat.messages[*at];
                            let going = turning.get(m.from.as_str()).is_some_and(|t| *at >= t.0);
                            let apart = |ts| !plans.iter().any(|&p| step_at(&chat.messages[p].todos, ts).is_some());
                            thought(ui, m, &calls, going, turns_on(*at, Turning::Thought), unfolded, apart);
                        }),
                        Row::Media { all, .. } => ui.column().w_fill().pl(into).pt(6).children(|ui| shown.show(ui, acts, all, panel, &root)),
                        Row::Todo { at, calls, thoughts } => {
                            let m = &chat.messages[*at];
                            // The last it wrote in a turn still going.
                            let live = at_work(&m.from) && chat.messages.iter().rev().find(|x| x.from == m.from && (x.kind == "todo" || x.turn)).is_some_and(|x| x.id == m.id) || chat.goes_on(m);
                            let plan = Plan { chat, m, calls: calls.iter().map(|&i| &chat.messages[i]).filter(|c| !keeps_list(c)).collect(), thoughts: thoughts.iter().map(|&i| &chat.messages[i]).collect(), live, panel };
                            ui.column().w_fill().pl(into).pt(4).children(|ui| plan.show(ui, acts, unfolded));
                        }
                        Row::Earlier(at) => ui.column().w_fill().pl(into - 8).pt(14).children(|ui| {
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
                        Row::Tools(calls) => ui.column().w_fill().pl(into - 8).py(3).children(|ui| {
                            let going = turning.get(chat.messages[calls[0]].from.as_str()).is_some_and(|t| calls[0] >= t.0);
                            let turns = turns_on(calls[0], Turning::Tool);
                            let calls: Vec<&Msg> = calls.iter().map(|i| &chat.messages[*i]).collect();
                            tools(ui, &calls, going, turns, unfolded)
                        }),
                        Row::Subs(all) => ui.column().w_fill().pl(into - 8).py(3).children(|ui| {
                            let who = chat.members.iter().find(|m| m.id == chat.messages[all[0]].from);
                            let going = turning.get(chat.messages[all[0]].from.as_str()).is_some_and(|t| all[0] >= t.0);
                            // One in the background goes on after its turn.
                            let alive = going || who.is_some_and(|w| !w.bg_tasks.is_empty());
                            let all: Vec<&Msg> = all.iter().map(|i| &chat.messages[*i]).collect();
                            subs(ui, chat, &all, alive, unfolded)
                        }),
                        Row::Asked(at) => ui.column().w_fill().pl(into - 8).py(3).children(|ui| inquiry(ui, acts, chat, &chat.messages[*at], panel, unfolded)),
                        Row::Ask(at) => ui.column().w_fill().pl(into).py(6).children(|ui| ask(ui, acts, chat, &chat.messages[*at])),
                        Row::Stopped(at) => ui.column().w_fill().pl(into).py(6).children(|ui| stopped(ui, acts, chat, &chat.messages[*at], panel)),
                        Row::Poll(at) => ui.column().w_fill().pl(into).py(8).children(|ui| match chat.polls.iter().find(|p| p.id == chat.messages[*at].poll) {
                            Some(p) => poll(ui, acts, chat, p, panel),
                            None => drop(ui.text(tr!("這場投票不在了")).text_size(12.5).text_color(l.dim)),
                        }),
                        Row::Doc(at) => ui.column().w_fill().pl(into).py(6).children(|ui| {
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
                        Row::Changed(at) => crate::changes::row(ui, acts, &chat.messages[*at], panel, into),
                        Row::Change(at) => ui.column().w_fill().pl(into).py(6).children(|ui| {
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
                        Row::Mode { on, .. } => ui.row().w_fill().pt(18).pb(4).gap(12).items_center().children(|ui| {
                            ui.column().w_fill().h(1).bg(l.line).children(|_| {});
                            ui.text(if *on { tr!("進入 Parallel") } else { tr!("回到 Normal") }).text_size(12).text_color(l.dim);
                            ui.column().w_fill().h(1).bg(l.line).children(|_| {});
                        }),
                        Row::Note(at) => {
                            let m = &chat.messages[*at];
                            let what = [&m.text, &m.title, &m.summary].into_iter().find(|t| !t.is_empty()).map_or(m.kind.as_str(), |t| t);
                            let color = if m.kind == "error" { l.err } else { l.dim2 };
                            ui.row().w_fill().pl(into).py(4).children(|ui| match m.from.as_str() {
                                from if ["system", ""].contains(&from) || what.starts_with(&format!("@{}", chat.name(from))) || card => drop(ui.text(what).text_size(12).text_color(color).line_clamp(3)),
                                from => drop(ui.text(format_args!("@{} · {what}", chat.name(from))).text_size(12).text_color(color).line_clamp(3)),
                            });
                        }
                    });
                });
                });
                let r = row.rect();
                if mapped && r.h > 0.0 {
                    begins.push((i, r.y));
                    if ringed == Some(i) {
                        gone_in_sight = Some(r);
                    }
                }
                if to == Some(i) {
                    landed = Some(r);
                }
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
            if let Some((j, row)) = jump.as_ref().zip(to) {
                self.kept = Some((panel.into(), 0));
                let there = landed.is_some_and(|at| (at.y - r.y).abs() < 1.0);
                match (j.drawn, landed.filter(|r| r.h > 0.0), ui.scroll_metrics(&log)) {
                    // By its row alone, which holds whatever the lines over it come to measure: nothing
                    // is seen to move. At the end of the chat it stays lower.
                    (n, ..) if j.top => {
                        ui.set_top_row(&log, row, 0);
                        let n = n.map_or(0, |n| n + 1);
                        let over = n > 2 && (there || ui.is_scrolled_to_end(&log)) || n > 30;
                        self.find.jump = (!over).then(|| crate::find::Jump { drawn: Some(n), ..j.clone() });
                    }
                    (Some(2..), Some(at), Some(m)) => {
                        // Its words a third down: in a long one they may be far below its beginning.
                        let part = sought.as_ref().zip(chat.messages.iter().find(|x| x.id == j.id)).map_or(0.0, |(s, x)| {
                            let text = crate::find::low(&x.text);
                            let first = s.0.iter().filter_map(|w| crate::find::places(&text, w).next()).min().unwrap_or(0);
                            first as f32 / text.len().max(1) as f32
                        });
                        let view = log.rect();
                        let to = (m.offset + at.y + at.h * part - view.y - view.h * 0.3).clamp(0.0, m.max_offset());
                        ui.set_scroll_offset(&log, to);
                        // The lines over it are measured only now, and move it: until it stands still.
                        let still = (to - m.offset).abs() < 2.0 || j.drawn > Some(30);
                        self.find.jump = (!still).then(|| crate::find::Jump { drawn: j.drawn.map(|n| n + 1), ..j.clone() });
                    }
                    // Moved out of sight by that: from its place again.
                    (Some(n @ 3..=30), None, _) if n % 3 == 0 => {
                        ui.set_top_row(&log, row, 0);
                        self.find.jump = Some(crate::find::Jump { drawn: Some(n + 1), ..j.clone() });
                    }
                    (None, ..) => {
                        ui.set_top_row(&log, row, 0);
                        self.find.jump = Some(crate::find::Jump { drawn: Some(0), ..j.clone() });
                    }
                    (n, ..) => self.find.jump = Some(crate::find::Jump { drawn: n.map(|n| n.saturating_add(1)), ..j.clone() }).filter(|_| n < Some(60)),
                }
                ui.request_repaint();
            } else if jump.as_ref().is_some_and(|j| j.drawn.is_none()) && !chat.loading_older {
                // Not among the lines made just now: `find_line` sees to it.
                ui.request_repaint();
            } else if let Some(i) = go {
                ui.scroll_to_row(&log, i);
            }
            let away = !ui.is_scrolled_to_end(&log);
            // In Parallel, the card of the one gone to tells it; else, or while it is nowhere, the one in use.
            let gone = self.mat.map.gone.as_ref();
            let tells = match gone.map(|g| g.card.as_deref()) {
                Some(Some(k)) if card => k == panel,
                Some(None) if card && self.find.jump.is_some() => false,
                _ => !card || used,
            };
            if mapped && tells {
                // What is read: where one gone to is put, or a little under it; at the end, the last.
                let line = r.y + r.h * 0.4;
                let i = if away { begins.iter().rfind(|b| b.1 <= line).or(begins.first()).map(|b| b.0) } else { lines.len().checked_sub(1) };
                let seq = i.and_then(|i| chat.messages.get(lines[i].at().0)).map(|m| m.seq);
                let there = gone_in_sight.is_some_and(|g| g.y < r.bottom() && g.bottom() > r.y);
                if self.mat.map.reads(seq, there || self.find.jump.is_some()) {
                    ui.request_repaint();
                }
            }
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
            // One too short to be scrolled has all it has on screen.
            (ui.top_row(&log).0, away, card && ui.scroll_metrics(&log).is_some_and(|m| m.max_offset() <= 0.0))
        }));
        if self.at_end.get(panel) != Some(&!away) {
            self.at_end.insert(panel.into(), !away);
        }
        if self.unfolded.symmetric_difference(&folds).any(|k| !k.starts_with("hold:")) {
            self.kept = Some((panel.into(), 0));
            ui.request_repaint();
        } else if let Some(h) = self.kept.as_mut().filter(|h| h.0 == panel) {
            // Until the end is come back to: not told right after the click, before the lines are laid out.
            h.1 = if away { 3 } else { h.1 + 1 };
            if !away && h.1 > 3 {
                self.kept = None;
            } else if !away {
                ui.request_repaint();
            }
        }
        if opened {
            // Its lines are worked out again.
            self.lines.remove(panel);
            ui.request_repaint();
        }
        if let Some(n) = link.as_ref().and_then(|u| u.strip_prefix(markdown::TO)?.parse().ok()) {
            self.go = Some((panel.into(), n));
            ui.request_repaint();
        } else if let Some(url) = link {
            // Only the web's: a message must not open whatever program a link names.
            if url.starts_with("https://") || url.starts_with("http://") {
                self.acts.push(Act::Page(url));
            }
        }
        if used {
            self.beside_selected(ui, panel, &places);
        }
        // Near the first line: those before it, their place kept by `row_key`.
        if away && top < 20 || short {
            if let Some(ask) = self.model.ask_older(real(panel)) {
                self.send(ask);
            }
        }
    }

    /// The latest reply of an agent to go to, once it is known which.
    fn find_latest(&mut self, panel: &str) {
        let Some((_, who, asked)) = self.find.latest.clone().filter(|l| l.0 == panel) else { return };
        if self.model.chats[panel].loading_older {
            return;
        }
        // The daemon says first, where there are earlier messages: a card made before those here may
        // have been answered after them.
        if !asked {
            if let Some(mut ask) = self.model.ask_older(panel) {
                ask["last_of"] = json!(who);
                self.find.fetched = Some(panel.into());
                self.find.latest = Some((panel.into(), who, true));
                self.send(ask);
                return;
            }
        }
        let chat = &self.model.chats[panel];
        if let Some(m) = chat.latest(&who) {
            if m.kind == "inquiry" {
                self.unfolded.insert(format!("ask:{}", m.id));
            }
            self.find.jump = Some(crate::find::Jump { panel: panel.into(), id: m.id.clone(), seq: m.seq, top: true, own: true, drawn: None });
        } else {
            self.acts.push(Act::Say(tr!("@{} 在這個聊天裡還沒有回覆", chat.name(&who))));
        }
        self.find.latest = None;
    }

    /// The message searched for that is gone to: fetched, and unfolded, if it isn't there.
    pub fn find_line(&mut self, panel: &str) {
        self.find_latest(panel);
        let Some(j) = self.find.jump.clone().filter(|j| j.panel == panel && j.drawn.is_none()) else { return };
        let chat = &self.model.chats[panel];
        let Some(i) = chat.messages.iter().position(|m| m.id == j.id) else {
            if chat.loading_older {
                return;
            }
            match self.model.ask_from(panel, j.seq).filter(|a| a["before"].as_u64() > Some(j.seq)) {
                Some(ask) => {
                    self.find.fetched = Some(panel.into());
                    self.send(ask);
                }
                None => {
                    self.find.jump = None;
                    self.acts.push(Act::Say(tr!("這則訊息已經不在聊天裡了").into()));
                }
            }
            return;
        };
        // In an answer that was asked for again: that one is opened.
        let Some((_, lines)) = self.lines.get(panel).filter(|l| l.0 == chat.rev) else { return };
        if row_of(lines, &chat.messages, &j.id).is_some() {
            return;
        }
        let from = &chat.messages[i].from;
        let folded = lines.iter().filter_map(|r| match r {
            Row::Earlier(at) if *at <= i && chat.messages[*at].from == *from => Some(*at),
            _ => None,
        }).max();
        match folded {
            Some(at) => {
                self.unfolded.insert(earlier(&chat.messages[at]));
                self.lines.remove(panel);
            }
            // Cut in the middle, its turn isn't shown (`rows`): what is before it is fetched first.
            None if chat.older > 0 && !chat.messages[..=i].iter().any(|m| m.turn && m.from == *from) => {
                if let Some(ask) = self.model.ask_older(panel) {
                    self.find.fetched = Some(panel.into());
                    self.send(ask);
                }
            }
            None => {
                self.find.jump = None;
                self.acts.push(Act::Say(tr!("這則訊息在聊天裡沒有顯示").into()));
            }
        }
    }

    /// The menu beside the words selected: quote them, or talk about them aside.
    fn beside_selected(&mut self, ui: &mut Ui<'_>, panel: &str, places: &[(usize, Rect)]) {
        let chat = &self.model.chats[panel];
        let now = ui.selected_text().map(|(text, from, to)| (text.trim().to_string(), from, to));
        #[cfg(test)]
        {
            self.picked = now.as_ref().map(|n| n.0.clone()).unwrap_or_default();
        }
        let held = ui.input().down;
        let on_menu = self.selected.as_ref().is_some_and(|s| ui.input().pointer.is_some_and(|(x, y)| (s.menu.x..s.menu.x + s.menu.w).contains(&x) && (s.menu.y..s.menu.bottom()).contains(&y)));
        // Those the other menu was opened on have it, not this one too. On a Mac the press itself
        // selects the word under it, which is there a frame later.
        if self.hush && !ui.input().secondary {
            self.hush = false;
            self.hushed = now.as_ref().map(|n| n.0.clone());
        }
        if self.hushed.is_some() && self.hushed != now.as_ref().map(|n| n.0.clone()) {
            self.hushed = None;
        }
        match now.filter(|(t, ..)| !t.is_empty() && self.hushed.is_none()) {
            Some((text, from, to)) if !held && !on_menu => {
                // Whose it is: the message it begins in. Words of the materials are no message's.
                let beside = self.materials.is_some() && from.0 >= self.mat.left();
                let msg = places.iter().filter(|_| !beside).find(|(_, r)| r.y - 2.0 <= from.1 && from.1 <= r.bottom()).map(|(at, _)| chat.messages[*at].id.clone());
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
    /// In its agent's card: whose it is needn't be said.
    card: bool,
    media: &'a mut Media,
    root: &'a std::path::Path,
    cards: &'a mut crate::openui::Kept,
    /// The pointer is on this turn, wherever in it: what ran it is told.
    over: bool,
    /// Whose login each agent has.
    logins: &'a HashMap<&'a str, String>,
    /// The words looked for, and what marks them here.
    marks: Option<(&'a [Vec<char>], (cpui::Color, Option<cpui::Color>))>,
    /// Each of the turn's texts has its own number over it, so the line over the turn has none.
    numbered: bool,
}

impl Say<'_> {
    fn words(&mut self, ui: &mut Ui<'_>, size: f32) -> Option<String> {
        let m = self.m;
        let mut h = DefaultHasher::new();
        // In one conversation again, whom it was for alone in Parallel is named.
        let said = if self.card { (&m.text).into() } else { self.chat.said(m) };
        said.hash(&mut h);
        let who = self.chat.names(look(ui).accent);
        // An agent's: what it answers, where that is still in the chat.
        let first = self.chat.messages.first().map_or(0, |x| x.seq);
        let agents = m.from != "you";
        let answers = m.reply_to.as_ref().filter(|_| agents).and_then(|r| self.chat.messages.iter().rfind(|x| x.id == r.msg)).map(|x| x.seq);
        (first, answers).hash(&mut h);
        format!("{who:?}{:?}", self.marks).hash(&mut h);
        let h = h.finish();
        // What was said to all is in each card, where other names are known.
        let id = if self.card { format!("{}/{}", self.panel, m.id) } else { m.id.clone() };
        let blocks = match self.read.get(&id) {
            Some((was, b)) if *was == h => b.clone(),
            _ => {
                let mut b = if agents {
                    let text = answers.map(|n| format!("#{n}\n")).unwrap_or_default() + &m.text;
                    markdown::parse(&markdown::parts(&text, |n| n >= first && n < m.seq))
                } else {
                    markdown::parse(&said)
                };
                markdown::name(&mut b, &who);
                if let Some((words, ink)) = self.marks {
                    // Not in those that have but some of them: they weren't found.
                    let text = crate::find::low(&m.text);
                    if words.iter().all(|w| crate::find::places(&text, w).next().is_some()) {
                        markdown::mark(&mut b, words, ink);
                    }
                }
                let b = Rc::new(b);
                self.read.insert(id, (h, b.clone()));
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
        let chip = |ui: &mut Ui<'_>, icon: crate::look::Icon, name: &str| {
            ui.key((name, "chip"), |ui| {
                ui.row().h(24).px(8).gap(4).items_center().rounded(12).border(1, l.accent.alpha(0.33)).bg(l.accent.alpha(0.08)).children(|ui| {
                    ui.icon(icon).size(12).text_color(l.accent);
                    ui.text(format_args!("→ {name}")).text_size(12).text_color(l.accent);
                });
            });
        };
        ui.flow().gap(6).items_center().children(|ui| {
            for a in &m.asks {
                if a != "redo" {
                    let (icon, name) = asked(a);
                    chip(ui, icon, name);
                }
            }
            for s in &m.spells {
                chip(ui, icons::ASKS, &s.name);
            }
            if let Some(s) = &m.skill {
                chip(ui, icons::SKILL, &tr!("用 {s}"));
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
                    if ui.button(name).icon(icons::ATTACH).ghost().small().clicked() {
                        self.acts.push(Act::File { panel: self.panel.into(), path: f.clone() });
                    }
                });
            }
            // Documents drawn on: each as it was then, once.
            let mut told = std::collections::HashSet::new();
            for r in &m.refs {
                let (Some(id), Some(n)) = (r["id"].as_str(), r["rev"].as_u64()) else { continue };
                if told.insert((id, n)) {
                    let b = ui.button(tr!("第 {n} 版")).icon(icons::DOC).ghost().small().tooltip(tr!("打開你標示時的樣子：{}", r["title"].as_str().unwrap_or_default()));
                    if b.clicked() {
                        self.acts.push(Act::Doc { panel: self.panel.into(), id: format!("{id}@{n}") });
                    }
                }
            }
        });
    }

    /// The human's: a bubble on the right.
    fn mine(&mut self, ui: &mut Ui<'_>, gone_to: bool) -> (Option<String>, Response) {
        let l = look(ui);
        let most = ui.available_width() * 0.78;
        let said = if self.card { (&self.m.text).into() } else { self.chat.said(self.m) };
        ui.column().w_fill().pt(if self.card { 14 } else { 22 }).pr(if self.card { 6 } else { 0 }).pb(if self.card { 0 } else { 6 }).gap(2).items_end().children_with_response(|ui| {
            let over = ui.local("over", || false);
            // A table, or code, takes the room it is given and asks for none, so its bubble is given it.
            let wide = Some(&said).filter(|t| t.contains('|') || t.contains("```") || t.contains("~~~") || t.contains("    ")).and_then(|t| crate::markdown::full_width(&crate::markdown::parse(t), 13.5));
            let bubble = ui.column().max_w(most);
            let bubble = if let Some(w) = wide { bubble.w((w + 31.0).min(most)) } else { bubble };
            let link = bubble.px(15).py(11).gap(6).rounded(16).when(gone_to, |b| b.border(1.5, l.accent)).bg(if self.card { l.lit(0.65) } else { l.bubble }).children(|ui| self.words(ui, 13.5));
            let (_, r) = ui.row().h(if self.card { 24 } else { 28 }).gap(4).items_center().opacity(if over { 1.0 } else { 0.0 }).children_with_response(|ui| {
                ui.text(format_args!("#{} · {}", self.m.seq, clock(self.m.ts))).text_size(11.5).text_color(l.dim);
                if tool(ui, icons::COPY.at(15.0), tr!("複製文字"), false).clicked() {
                    ui.copy_text(&said);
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
                if newest && !turns {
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
        // All of it, not the wait between.
        let all = spent(&self.chat.messages, &m.id, &self.chat.waiting);
        let u = all.first().copied().unwrap_or(&none);
        // The one it ran on: the agent may have another by now.
        let model = u.model.as_deref().map(named_model).or(who.map(|w| w.model_name())).unwrap_or_default();
        let began = u.started.unwrap_or(m.ts);
        let took = u.ended.map(|_| took(all.iter().filter_map(|u| Some(u.ended?.saturating_sub(u.started?))).sum()));
        let used = all.iter().map(|u| u.input + u.output).sum::<u64>();
        let tokens = (used > 0).then(|| format!("{} tokens", crate::dash::tokens(used)));
        let cost = all.iter().filter_map(|u| u.cost_usd).reduce(|a, b| a + b).map(|c| if c < 0.01 { "<$0.01".into() } else { format!("${c:.2}") });
        let all = [(!self.numbered).then(|| format!("#{}", m.seq)), Some(model), self.logins.get(m.from.as_str()).cloned(), Some(clock(began)), took, tokens, cost];
        all.into_iter().flatten().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ")
    }

    fn named(&mut self, ui: &mut Ui<'_>, newest: bool, turns: bool) {
        if self.card {
            return self.number(ui, 4);
        }
        ui.column().w_fill().pt(22).pb(2).children(|ui| self.title(ui, newest, turns));
    }

    /// In a card, over a turn: its number, and while the pointer is there what ran it, and when.
    fn number(&mut self, ui: &mut Ui<'_>, over: u32) {
        let l = look(ui);
        let who = self.chat.members.iter().find(|x| x.id == self.m.from);
        let about = self.over.then(|| self.about(who)).filter(|_| !self.numbered || self.m.kind != "text");
        let words = about.unwrap_or_else(|| if self.m.kind == "text" { format!("#{}", self.m.seq) } else { String::new() });
        ui.row().w_fill().pl(8).pt(over).children(|ui| drop(ui.text(words).text_size(11.5).line_height(16).text_color(l.dim).truncate()));
    }

    fn theirs(&mut self, ui: &mut Ui<'_>, head: bool, newest: bool, turns: bool) -> (Option<String>, Response) {
        let l = look(ui);
        if self.card {
            return ui.column().w_fill().children_with_response(|ui| {
                self.numbered &= !head;
                self.number(ui, if head { 4 } else { 6 });
                ui.column().w_fill().pl(8).pr(4).pt(3).gap(9).children(|ui| self.words(ui, 14.0))
            });
        }
        ui.column().w_fill().pt(if head { 22 } else { 6 }).children_with_response(|ui| {
            if head {
                self.title(ui, newest, turns);
            }
            ui.column().w_fill().pl(IN).pt(if head { 5 } else { 0 }).gap(9).children(|ui| {
                if self.numbered {
                    ui.column().w_fill().mb(-6).children(|ui| drop(ui.text(format_args!("#{}", self.m.seq)).text_size(11.5).text_color(l.dim)));
                }
                self.words(ui, 15.0)
            })
        })
    }

    fn actions(&mut self, ui: &mut Ui<'_>) {
        let (m, panel) = (self.m, self.panel);
        let rated = self.chat.ratings.iter().find(|r| r.msg == m.id).map(|r| r.up);
        ui.row().w_fill().pl(if self.card { 0 } else { IN - 8 }).pt(6).gap(2).children(|ui| {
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

/// What a message's menu offers; `quote`: the words of it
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

/// `busy`: their agent is at work; one that was stopped leaves calls with no end.
fn tools(ui: &mut Ui<'_>, calls: &[&Msg], busy: bool, turns: bool, unfolded: &mut HashSet<String>) {
    let l = look(ui);
    let id = &calls[0].id;
    let open = unfolded.contains(id);
    let now = calls.iter().position(|c| busy && c.under_way());
    let failed = calls.iter().filter(|c| c.failed()).count();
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
    let clicked = ui.with_theme(th, |ui| ui.button(label).ghost().small().icon(icon).busy(turns).clicked());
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
        if hidden > 0 && small(ui, tr!("顯示前面 {} 個（共 {} 個）", hidden, calls.len())) {
            unfolded.insert(every.clone());
        }
        for c in &calls[hidden..] {
            ui.key(&c.id, |ui| call(ui, c, busy, false, unfolded));
        }
        if small(ui, tr!("收起").into()) {
            unfolded.remove(id);
            unfolded.remove(&every);
        }
    });
}

/// How a subagent stands: what it waits for the human for comes before all else.
#[derive(Clone, Copy, PartialEq)]
pub enum Stands {
    Asks,
    Runs,
    Failed,
    Done,
    /// Cut off with its agent.
    Stopped,
}

pub fn stands(chat: &Chat, m: &Msg, alive: bool) -> Stands {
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

/// The latest few of a list, or all of it: `words` turns to the other.
pub fn more(ui: &mut Ui<'_>, words: String, every: &str, unfolded: &mut HashSet<String>) {
    let mut th = ui.theme();
    th.foreground = look(ui).dim;
    if ui.with_theme(th, |ui| ui.button(words).ghost().small().clicked()) {
        flip(unfolded, every);
    }
}

/// Of `keys` one is open at a time: the one opened since they were `before`.
pub fn one_open(unfolded: &mut HashSet<String>, keys: &[String], before: &[bool]) {
    if let Some(new) = keys.iter().zip(before).find(|(k, was)| !**was && unfolded.contains(*k)).map(|(k, _)| k) {
        for k in keys.iter().filter(|k| *k != new) {
            unfolded.remove(k);
        }
    }
}

/// The subagents of a turn, or of a step of it, a line each: what for, how it stands and what it does
/// now. Of several, one line says how all stand, folded too; of many, those to look at first show. A
/// click opens one, and shuts the one that was.
pub fn subs(ui: &mut Ui<'_>, chat: &Chat, all: &[&Msg], alive: bool, unfolded: &mut HashSet<String>) {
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
                    ui.text(words).text_size(12.5).text_color(color).truncate();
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
    let keys: Vec<String> = all.iter().map(|m| format!("sub:{}", m.id)).collect();
    let before: Vec<bool> = keys.iter().map(|k| unfolded.contains(k)).collect();
    let every = format!("all:{shut}");
    let whole = unfolded.contains(&every);
    let mut shown: Vec<usize> = (0..all.len()).collect();
    if all.len() > TOOLS_SHOWN && !whole {
        shown.sort_by_key(|&i| match how[i] {
            _ if before[i] => 0,
            Stands::Asks => 1,
            Stands::Failed => 2,
            Stands::Runs => 3,
            _ => 4,
        });
        shown.truncate(TOOLS_SHOWN);
    }
    ui.column().w_fill().pl(if all.len() > 1 { 14 } else { 0 }).children(|ui| {
        if all.len() > TOOLS_SHOWN {
            more(ui, if whole { tr!("只看 {TOOLS_SHOWN} 個") } else { tr!("顯示全部 {} 個", all.len()) }, &every, unfolded);
        }
        for i in shown {
            ui.key(&all[i].id, |ui| sub(ui, all[i], how[i], unfolded));
        }
    });
    one_open(unfolded, &keys, &before);
    if how.contains(&Stands::Runs) {
        ui.request_repaint_after(crate::sys::time::Duration::from_secs(1));
    }
}

pub fn flip(unfolded: &mut HashSet<String>, key: &str) {
    if !unfolded.remove(key) {
        unfolded.insert(key.into());
    }
}

/// What a subagent is called: Codex's go by their path.
pub fn sub_name(m: &Msg) -> &str {
    let name = m.summary.lines().next().filter(|n| !n.trim().is_empty()).unwrap_or(&m.name);
    name.strip_prefix("/root/").unwrap_or(name)
}

/// What a subagent told back, without what Claude Code puts before it for the agent.
pub fn report(said: &str) -> String {
    match said.strip_prefix("[Subagent hand-back]").and_then(|s| s.split_once("The report follows:\n")) {
        Some((_, r)) => r.lines().map(|l| l.strip_prefix("  ").unwrap_or(l)).collect::<Vec<_>>().join("\n"),
        None => said.into(),
    }
}

/// One subagent: opened, what it told back; what it was told and what it ran are a line each until asked for.
fn sub(ui: &mut Ui<'_>, m: &Msg, how: Stands, unfolded: &mut HashSet<String>) {
    let (l, ink) = (look(ui), ui.theme().foreground);
    let Some(s) = &m.sub else { return };
    let key = format!("sub:{}", m.id);
    let open = unfolded.contains(&key);
    let (_, r) = ui.row().w_fill().h(28).px(6).gap(8).items_center().rounded(6).hover(|s| s.bg(l.lit(0.5))).children_with_response(|ui| {
        ui.icon(if open { icons::DROPDOWN } else { icons::EXPAND }).size(12).text_color(l.dim);
        let (word, color) = match how {
            Stands::Asks => (tr!("等你同意"), l.warn),
            Stands::Failed => (tr!("失敗"), l.err),
            Stands::Stopped => (tr!("已停止"), l.dim),
            Stands::Runs => (tr!("執行中"), l.fg2),
            Stands::Done => (tr!("完成"), l.dim),
        };
        ui.icon(icons::ROBOT).size(15).text_color(color);
        ui.text(sub_name(m)).text_size(13).text_color(ink).truncate();
        let now = s.calls.last().filter(|_| matches!(how, Stands::Asks | Stands::Runs)).map(|c| format!("{} {}", c.name, c.summary.lines().next().unwrap_or("")));
        ui.text(now.unwrap_or_default()).text_size(12).text_color(l.dim2).truncate().w_fill();
        let end = s.ended.or(m.ended).or((how == Stands::Runs).then(crate::look::now));
        let ran = end.map(|e| format!(" · {}", took(e.saturating_sub(m.ts) / 1000 * 1000)));
        ui.text(format!("{word}{}", ran.unwrap_or_default())).text_size(12).text_color(if how == Stands::Runs { l.dim } else { color });
    });
    if r.clicked() {
        flip(unfolded, &key);
    }
    if !open {
        return;
    }
    // A line that opens what it names.
    let line = |ui: &mut Ui<'_>, words: String, key: &str, unfolded: &mut HashSet<String>| {
        let shown = unfolded.contains(key);
        let mut th = ui.theme();
        th.foreground = l.dim;
        if ui.with_theme(th, |ui| ui.button(words).ghost().small().icon(if shown { icons::DROPDOWN } else { icons::EXPAND }).clicked()) {
            flip(unfolded, key);
        }
        shown
    };
    ui.row().w_fill().pl(11).pb(6).gap(8).children(|ui| {
        ui.column().w(1).h_fill().bg(l.line).children(|_| {});
        ui.column().w_fill().children(|ui| {
            if !m.detail.trim().is_empty() && line(ui, tr!("交代了什麼").into(), &format!("told:{}", m.id), unfolded) {
                ui.scroll().w_fill().max_h(220).children(|ui| ui.column().w_fill().px(8).pb(6).children(|ui| drop(ui.text(m.detail.trim()).text_size(12.5).line_height(19).text_color(l.dim).selectable().w_fill())));
            }
            let used = s.calls.len().max(s.tools as usize);
            let n = s.calls.iter().filter(|c| c.is_error).count();
            let words = if n > 0 { tr!("跑了 {} 個工具（{n} 個失敗）", used) } else { tr!("跑了 {} 個工具", used) };
            if used > 0 && line(ui, words, &format!("ran:{}", m.id), unfolded) {
                ran(ui, m, how, unfolded);
            }
            // What it says on its way is no report yet.
            let over = matches!(how, Stands::Done | Stands::Failed);
            let said = [s.report.trim(), m.result.as_deref().unwrap_or("").trim()].into_iter().find(|t| !t.is_empty() && !t.starts_with("Async agent launched"));
            ui.column().w_fill().px(8).pt(5).gap(2).children(|ui| match said.filter(|_| over) {
                Some(said) => {
                    ui.text(tr!("回報")).text_size(12.5).font_semibold().text_color(ink);
                    ui.scroll().w_fill().max_h(260).children(|ui| ui.column().w_fill().children(|ui| drop(markdown::show(ui, &markdown::parse(&report(said)), 13.0))));
                }
                None => drop(ui.text(if over || how == Stands::Stopped { tr!("沒有回報") } else { tr!("還沒回報") }).text_size(12.5).text_color(l.dim)),
            });
        });
    });
}

/// What the master asked another agent: a line that says how it stands; opened, what it asked, what
/// that one did and what it answered.
fn inquiry(ui: &mut Ui<'_>, acts: &mut Vec<Act>, chat: &Chat, m: &Msg, panel: &str, unfolded: &mut HashSet<String>) {
    let (l, ink) = (look(ui), ui.theme().foreground);
    let key = format!("ask:{}", m.id);
    let open = unfolded.contains(&key);
    let places = |p: &[String]| p.iter().map(|p| if p.is_empty() { tr!("整個專案").to_string() } else { p.clone() }).collect::<Vec<_>>().join(tr!("、"));
    let (word, color, going) = match m.state.as_str() {
        "waiting" if !m.needs.is_empty() => (tr!("想多改 {}", places(&m.needs)), l.fg2, true),
        "waiting" if !m.waits.is_empty() => (tr!("等 {} 改完", m.waits.iter().map(|w| format!("@{}", chat.name(w))).collect::<Vec<_>>().join(tr!("、"))), l.dim, true),
        "waiting" => (tr!("排隊中").to_string(), l.dim, true),
        "answering" => (tr!("回答中").to_string(), l.fg2, true),
        "answered" => (tr!("已回答").to_string(), l.dim, false),
        "cancelled" => (tr!("已取消").to_string(), l.dim, false),
        _ => (tr!("沒有回答").to_string(), l.err, false),
    };
    // Answered, what it began for it may still run.
    let behind = if going { None } else { chat.behind(m) };
    let (word, color) = if behind.is_some() { (tr!("背景執行中").to_string(), l.fg2) } else { (word, color) };
    let mut stop = false;
    let (_, r) = ui.row().w_fill().h(30).px(6).gap(8).items_center().rounded(6).hover(|s| s.bg(l.lit(0.5))).children_with_response(|ui| {
        ui.icon(if open { icons::DROPDOWN } else { icons::EXPAND }).size(12).text_color(l.dim);
        ui.text(format_args!("@{} → @{}", chat.name(&m.from), chat.name(&m.whom))).text_size(13).text_color(ink);
        ui.text(m.text.lines().find(|t| !t.trim().is_empty()).unwrap_or("")).text_size(12.5).text_color(l.dim2).truncate().w_fill();
        if !m.may.is_empty() {
            ui.text(tr!("可改 {}", places(&m.may))).text_size(12).text_color(l.dim).truncate();
        }
        let (from, end) = match behind {
            Some(since) => (since, (since > 0).then(crate::look::now)),
            None => (m.ts, m.ended.or((m.state == "answering").then(crate::look::now))),
        };
        let took = end.map(|e| format!(" · {}", took(e.saturating_sub(from) / 1000 * 1000))).unwrap_or_default();
        if m.state == "answering" || behind.is_some() {
            ui.spinner().size(12);
        }
        ui.text(format!("{word}{took}")).text_size(12).text_color(color);
        stop = going && ui.button(tr!("停止")).ghost().small().clicked();
    });
    if stop {
        acts.push(Act::Send(json!({ "t": "ws_ask_cancel", "panel": panel, "msg": m.id })));
    } else if r.clicked() {
        flip(unfolded, &key);
    }
    if m.state == "answering" || behind.is_some() {
        ui.request_repaint_after(crate::sys::time::Duration::from_secs(1));
    }
    if !open {
        return;
    }
    ui.row().w_fill().pl(11).pb(6).gap(8).children(|ui| {
        ui.column().w(1).h_fill().bg(l.line).children(|_| {});
        ui.column().w_fill().px(8).pt(4).gap(4).children(|ui| {
            let part = |ui: &mut Ui<'_>, name: &str, id: &str, text: &str| {
                ui.text(name).text_size(12.5).font_semibold().text_color(ink);
                ui.key(id, |ui| ui.scroll().w_fill().max_h(320).children(|ui| ui.column().w_fill().children(|ui| drop(markdown::show(ui, &markdown::parse(text), 13.0)))));
            };
            part(ui, tr!("問了什麼"), "asked", &m.text);
            if !m.may.is_empty() {
                part(ui, tr!("可以改哪裡"), "may", &places(&m.may));
            }
            if !m.needs.is_empty() {
                part(ui, tr!("還想改哪裡"), "needs", &format!("{}\n\n{}", places(&m.needs), m.why));
            }
            let did: Vec<&Msg> = chat.messages.iter().filter(|x| x.ask.as_ref() == Some(&m.id)).collect();
            let calls: Vec<&Msg> = did.iter().copied().filter(|x| x.kind == "tool").collect();
            if !calls.is_empty() {
                ui.column().w_fill().ml(-8).children(|ui| tools(ui, &calls, going, false, unfolded));
            }
            // Till it is through, what it has said so far.
            let so_far = || did.iter().filter(|x| x.kind == "text" && !x.text.trim().is_empty()).map(|x| x.text.trim()).collect::<Vec<_>>().join("\n\n");
            let said = if m.answer.is_empty() { so_far() } else { m.answer.clone() };
            if !said.is_empty() {
                part(ui, if m.state == "failed" { tr!("為什麼沒有回答") } else { tr!("回答") }, "answer", &said);
            }
        });
    });
}

/// What a subagent ran, the latest few first.
fn ran(ui: &mut Ui<'_>, m: &Msg, how: Stands, unfolded: &mut HashSet<String>) {
    let (l, ink) = (look(ui), ui.theme().foreground);
    let Some(s) = &m.sub else { return };
    let (every, n) = (format!("all:{}", m.id), s.calls.len());
    let whole = unfolded.contains(&every);
    if n > TOOLS_SHOWN {
        more(ui, if whole { tr!("只看最後 {TOOLS_SHOWN} 個") } else { tr!("顯示前面 {} 個（共 {} 個）", n - TOOLS_SHOWN, n) }, &every, unfolded);
    }
    for c in &s.calls[if whole { 0 } else { n.saturating_sub(TOOLS_SHOWN) }..] {
        ui.key(&c.id, |ui| {
            ui.row().w_fill().h(24).px(8).gap(8).items_center().children(|ui| {
                ui.text(&c.name).text_size(12.5).font_semibold().text_color(if c.is_error { l.err } else { ink });
                ui.text(&c.summary).text_size(12.5).text_color(l.dim).truncate().w_fill();
                let ran = c.ended.map_or(if how == Stands::Runs || how == Stands::Asks { "…".into() } else { "—".into() }, |e| took(e.saturating_sub(c.ts)));
                ui.text(ran).text_size(12).text_color(l.dim2);
            });
            if c.is_error && !c.result.is_empty() {
                ui.row().w_fill().px(8).pb(4).children(|ui| drop(ui.text(c.result.lines().next().unwrap_or("")).mono().text_size(12).text_color(l.err).truncate()));
            }
        });
    }
    if s.calls.is_empty() {
        ui.row().px(8).py(3).children(|ui| drop(ui.text(tr!("用了 {} 個工具，沒有留下明細", s.tools)).text_size(12.5).text_color(l.dim)));
    }
}

/// A tool call on a line: when it began, for how long it ran, and what it was. A click opens what
/// it was given and what came back; one that failed says why at once. Under a step (`step`) what it was comes
/// first.
pub fn call(ui: &mut Ui<'_>, c: &Msg, busy: bool, step: bool, unfolded: &mut HashSet<String>) {
    let (l, ink) = (look(ui), ui.theme().foreground);
    let key = format!("one:{}", c.id);
    let open = unfolded.contains(&key);
    let result = c.result.as_deref().map(str::trim).filter(|r| !r.is_empty());
    let began = format!("{}:{:02}", clock(c.ts), c.ts / 1000 % 60);
    let (held, failed) = (c.held_back(), c.failed());
    let (_, r) = ui.row().w_fill().h(26).px(6).gap(8).items_center().rounded(6).hover(|s| s.bg(l.lit(0.5))).children_with_response(|ui| {
        ui.icon(if open { icons::DROPDOWN } else { icons::EXPAND }).size(12).text_color(l.dim);
        let ran = if held { tr!("沒有執行").into() } else { c.ended.map(|e| took(e.saturating_sub(c.ts))).unwrap_or(if busy && c.under_way() { "…".into() } else { "—".into() }) };
        if !step {
            ui.text(&began).mono().text_size(11.5).text_color(l.dim2);
            ui.text(&ran).mono().text_size(11.5).text_color(l.dim2);
        }
        ui.text(&c.name).text_size(12.5).font_semibold().text_color(if failed { l.err } else if held { l.dim } else { ink });
        ui.text(c.summary.lines().next().unwrap_or("")).text_size(12.5).text_color(l.dim).truncate().w_fill();
        if step {
            ui.text(&ran).text_size(12).text_color(l.dim2);
        }
    });
    if r.clicked() {
        if open {
            unfolded.remove(&key);
        } else {
            unfolded.insert(key);
        }
    }
    if !open {
        if let Some(why) = result.filter(|_| failed) {
            ui.row().w_fill().pl(26).pb(4).children(|ui| drop(ui.text(why.lines().next().unwrap_or("")).mono().text_size(12).text_color(l.err).truncate()));
        }
        return;
    }
    ui.column().w_fill().pl(26).pt(2).pb(8).children(|ui| ui.column().w_fill().border(1, l.line).rounded(8).px(10).py(7).gap(7).children(|ui| {
        if !c.detail.is_empty() {
            ui.text(&c.detail).mono().text_size(12).text_color(l.dim).selectable().line_clamp(12);
        }
        match result {
            Some(r) => drop(ui.text(r).mono().text_size(12).text_color(if failed { l.err } else { ink }).selectable().line_clamp(12)),
            None => drop(ui.text(if busy && c.under_way() { tr!("執行中…") } else { tr!("沒有輸出") }).text_size(12).text_color(l.dim)),
        }
    }));
}

/// What an agent thought in its turn, in a line under its name:
/// while the turn goes on, the newest of it; then how much and for how
/// long. A click opens all of it, each stretch with the tool call that came after.
fn thought(ui: &mut Ui<'_>, m: &Msg, calls: &[&Msg], going: bool, turns: bool, unfolded: &mut HashSet<String>, apart: impl Fn(u64) -> bool) {
    let l = look(ui);
    let open = unfolded.contains(&m.id);
    let steps: Vec<_> = m.steps.iter().filter(|s| !s.text.trim().is_empty() && apart(s.start)).collect();
    let live = m.live && going && steps.iter().any(|s| s.end.is_none());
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

/// What an agent asks to do, and the answers there are; true once one is given.
pub fn decide(ui: &mut Ui<'_>, acts: &mut Vec<Act>, m: &Msg) -> bool {
    let mut given = false;
    // The whole of what it would do, so a yes is to what was seen.
    let what = if m.detail.is_empty() { &m.summary } else { &m.detail };
    ui.scroll().w_fill().max_h(260).children(|ui| drop(ui.text(what).mono().text_size(12.5).selectable()));
    ui.row().gap(8).children(|ui| {
        for (name, decision) in [(tr!("允許"), "allow"), (tr!("以後都允許"), "always"), (tr!("拒絕"), "deny")] {
            let b = ui.button(name).small();
            if (if decision == "allow" { b.primary() } else { b }).clicked() {
                acts.push(Act::Send(json!({ "t": "ws_perm", "request_id": m.request_id, "decision": decision })));
                given = true;
            }
        }
    });
    given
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
        if done.is_none() {
            decide(ui, acts, m);
        } else {
            ui.text(&m.summary).mono().text_size(12).text_color(l.dim).truncate();
        }
    });
}

/// The chat's master stopped before it was through: why, what is still open, and who goes on.
fn stopped(ui: &mut Ui<'_>, acts: &mut Vec<Act>, chat: &Chat, m: &Msg, panel: &str) {
    let l = look(ui);
    let done = match m.state.as_str() {
        "again" => Some(tr!("已請它繼續")),
        "moved" => Some(tr!("已換人接手")),
        "over" => Some(tr!("已不需要處理")),
        _ => None,
    };
    ui.column().w_fill().px(14).py(10).gap(8).rounded(10).border(1, if done.is_none() { l.warn.alpha(0.6) } else { l.line }).children(|ui| {
        ui.row().w_fill().gap(8).children(|ui| {
            ui.text(tr!("master @{} 停下來了", chat.name(&m.who))).text_size(13.5).font_semibold();
            if let Some(d) = done {
                ui.spacer();
                ui.text(d).text_size(12.5).text_color(l.dim);
            }
        });
        ui.text(&m.why).text_size(12.5).text_color(if done.is_none() { l.fg2 } else { l.dim }).w_fill().line_clamp(if done.is_none() { 4 } else { 1 });
        if done.is_some() {
            return;
        }
        if !m.left.is_empty() {
            ui.text(&m.left).text_size(12.5).text_color(l.fg2);
        }
        let mut send = |member: Option<&str>| acts.push(Act::Send(json!({ "t": "ws_master_again", "panel": panel, "msg": m.id, "member": member })));
        ui.row().w_fill().gap(8).flex_wrap().children(|ui| {
            if ui.button(tr!("讓它繼續")).primary().small().clicked() {
                send(None);
            }
            for x in chat.members.iter().filter(|x| x.id != m.who && !x.muted && x.temp_run.is_null() && x.temp_task.is_null()) {
                if ui.key(&x.id, |ui| ui.button(tr!("換 @{} 接手", x.alias)).small().clicked()) {
                    send(Some(&x.id));
                }
            }
        });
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
