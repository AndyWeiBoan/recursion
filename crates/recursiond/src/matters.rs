//! The matters of a chat, for the Tasks page: one thing the human wants, from when it was asked for
//! until it is there and nothing of it waits for them. Every round (an agent's turn) on it is of it,
//! whoever's: they are told apart by the topic each reply ends with (agents/about.rs), which an
//! agent keeps while the subject is the same.

use crate::tasks::{asked, asks, cut, own_words, own_words_up_to, words};
use crate::workspace::{ArtifactKind, Body, MemberStatus, Message, Workspace};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};

/// How many of a chat's are told, and how many rounds of one: the latest.
const MOST: usize = 300;
const ROUNDS: usize = 40;
/// The time chart: so many of the last days something was done on, and no more stretches than this.
const DAYS: usize = 3;
const SPANS: usize = 600;
/// An agent that says and runs nothing for longer isn't at it.
const PAUSE: u64 = 20 * 60_000;
/// No single thing an agent runs takes longer than this.
const LONGEST: u64 = 48 * 3_600_000;
/// Two turns on one thing no further apart are drawn as one.
const NEAR: u64 = 12 * 60_000;
/// A chat's documents, the latest.
const DOCS: usize = 6;

/// What the human said that a round answers.
#[derive(Debug, Clone, PartialEq)]
struct Asked {
    seq: u64,
    text: String,
    /// The messages it answers.
    to: Vec<String>,
}

impl Asked {
    fn of(m: &Message) -> Asked {
        Asked { seq: m.seq, text: words(m).to_string(), to: m.reply_to.iter().chain(&m.replies).map(|r| r.msg.clone()).collect() }
    }
}

/// An agent's turn.
#[derive(Debug, Clone, Default)]
pub struct Round {
    from: String,
    /// Its first message (none: it said nothing yet), and all of its texts.
    first: String,
    texts: Vec<String>,
    seq: u64,
    /// Where its last words are.
    said: u64,
    /// Where its closing line is (0: none).
    closed: u64,
    at: u64,
    /// When it was at it, from and to.
    spans: Vec<(u64, u64)>,
    topic: String,
    summary: String,
    needs: String,
    /// Its last words end asking something, and no closing line since tells whether it waits (`needs`).
    asking: bool,
    /// Some of its words were cut off: it was stopped.
    cut: bool,
    /// Its list, what that is for, and its steps.
    list: String,
    title: String,
    steps: Vec<(String, String)>,
    asked: Option<Asked>,
    recap: Option<u64>,
}

/// The rounds in these messages, in the order they began.
pub fn rounds(all: &[Message], recap: Option<u64>) -> Vec<Round> {
    let mut out: Vec<Round> = vec![];
    // Where the last words of each are.
    let mut asks_at: Vec<Option<usize>> = vec![];
    let mut on: HashMap<&str, usize> = HashMap::new();
    for (i, m) in all.iter().enumerate() {
        if matches!(m.from.as_str(), "you" | "system") || m.run.is_some() || m.from_thread.is_some() {
            continue;
        }
        let at = match on.get(m.from.as_str()) {
            Some(&at) if !m.turn => at,
            _ => {
                let by = m.usage.as_ref().and_then(|u| u.trigger).and_then(|seq| all[..i].iter().rev().find(|x| x.seq == seq && x.from == "you"));
                let asked = by.or_else(|| asked(all, &m.from, i)).map(Asked::of);
                asks_at.push(None);
                out.push(Round { from: m.from.clone(), first: m.id.clone(), seq: m.seq, said: m.seq, asked, recap, ..Default::default() });
                on.insert(&m.from, out.len() - 1);
                out.len() - 1
            }
        };
        let r = &mut out[at];
        r.at = r.at.max(m.ts);
        // A time that can't be is no time it ran.
        let end = if let Body::Tool { ended: Some(e), .. } = m.body { e.max(m.ts) } else { m.ts };
        let end = if end - m.ts > LONGEST { m.ts } else { end };
        match r.spans.last_mut().filter(|s| m.ts <= s.1.saturating_add(PAUSE)) {
            Some(s) => s.1 = s.1.max(end),
            None => r.spans.push((m.ts, end)),
        }
        r.cut |= m.cut;
        if let Some(a) = &m.about {
            if !a.topic.is_empty() {
                r.topic = a.topic.clone();
            }
            if !a.summary.is_empty() {
                r.closed = m.seq;
            }
            (r.summary, r.needs) = (a.summary.clone(), a.needs.clone());
        }
        if matches!(m.body, Body::Text { .. }) {
            r.said = m.seq;
        }
        match &m.body {
            Body::Text { text } if !text.trim().is_empty() => {
                r.texts.push(m.id.clone());
                asks_at[at] = Some(i);
            }
            Body::Todo { title, todos, .. } if !todos.is_empty() => {
                (r.list, r.title) = (m.id.clone(), title.clone());
                r.steps = todos.iter().map(|t| (t.text.clone(), t.state.clone())).collect();
            }
            _ => {}
        }
    }
    for (r, i) in out.iter_mut().zip(asks_at) {
        r.asking = i.is_some_and(|i| all[i].seq > r.closed && !all[i].streaming && asking(words(&all[i])));
    }
    out
}

/// The topic of an agent's latest reply, with the number and words of what the human said that it
/// began with, and the others of the chat, the latest first. (What another said in Parallel, or the
/// human said to another there, it is not told of.)
pub fn topics(all: &[Message], who: &str) -> (Option<(String, u64, String)>, Vec<String>) {
    let apart: HashSet<&str> = all.iter().filter(|m| m.parallel && m.from != who && m.from != "you").map(|m| m.id.as_str()).collect();
    let not_its: HashSet<u64> = all.iter().filter(|m| m.parallel && m.from == "you" && !m.to.is_empty() && !m.to.iter().any(|t| t == who)).map(|m| m.seq).collect();
    let told = |r: &Round| !r.asked.as_ref().is_some_and(|a| not_its.contains(&a.seq)) && !apart.contains(r.first.as_str()) && !r.texts.iter().any(|t| apart.contains(t.as_str()));
    let all: Vec<Round> = rounds(all, None).into_iter().filter(|r| !r.topic.is_empty() && r.asked.is_some() && told(r)).collect();
    let own = all.iter().rev().find(|r| r.from == who).map(|r| key(&r.topic));
    let began = all.iter().find(|r| Some(key(&r.topic)) == own).and_then(|r| Some((r.topic.clone(), r.asked.as_ref()?)));
    let own_name = began.map(|(name, a)| (name, a.seq, own_words(&a.text).unwrap_or_else(|| a.text.split_whitespace().collect::<Vec<_>>().join(" "))));
    let mut seen: HashSet<String> = own.into_iter().collect();
    (own_name, all.iter().rev().filter(|r| seen.insert(key(&r.topic))).map(|r| r.topic.clone()).collect())
}

impl Round {
    /// It ended before it was through (stopped, Recursion closed, an error): one that is through
    /// closes with what it came to.
    fn broken_off(&self) -> bool {
        self.cut || self.summary.is_empty()
    }
}

/// Whether words end asking the human something: by a question, or by a card to answer.
fn asking(text: &str) -> bool {
    let card = text.rsplit_once("```openui").is_some_and(|(_, c)| ["Choices(", "Compare(", "Form(", "Ask(", "Approve("].iter().any(|k| c.contains(k)));
    card || crate::workspace::asks_human(text)
}

/// A topic as it is compared: its letters, not how they are spaced or written large.
fn key(topic: &str) -> String {
    topic.chars().filter(|c| !c.is_whitespace()).flat_map(char::to_lowercase).collect()
}

/// What is waited for, and what one may pick of: `要發版嗎？ [發 / 等下一批]`.
fn picks(needs: &str) -> (String, Vec<String>) {
    let whole = || (needs.trim().to_string(), vec![]);
    let Some((text, of)) = needs.trim().strip_suffix(']').and_then(|n| n.rsplit_once('[')) else { return whole() };
    let of: Vec<String> = of.split('/').map(|o| o.trim().to_string()).filter(|o| !o.is_empty()).collect();
    if text.trim().is_empty() || of.len() < 2 { whole() } else { (text.trim().to_string(), of) }
}

/// What the human said and what came of it, for the map of a chat: where one goes back to it by.
#[derive(Debug, Default, PartialEq, serde::Serialize)]
struct Point {
    id: String,
    seq: u64,
    ts: u64,
    text: String,
    topic: String,
    /// What the last answer to it came to.
    summary: String,
}

/// The map of what is still in a chat, in the order it was said. A word or two ("go on") is of what
/// it was answered on: its answer is that one's. What was said before the replies told their topics
/// isn't on it.
pub fn map(all: &[Message]) -> Value {
    let rounds = rounds(all, None);
    let mut on: HashMap<u64, Vec<&Round>> = HashMap::new();
    for r in &rounds {
        if let Some(a) = &r.asked {
            on.entry(a.seq).or_default().push(r);
        }
    }
    let mut out: Vec<Point> = vec![];
    // Of each: what its answers were on, where the last of them was closed, and whether it has any.
    let mut topics: Vec<Vec<&str>> = vec![];
    let mut closed: Vec<(u64, bool)> = vec![];
    let same = |a: &[&str], b: &[&str]| a.iter().any(|a| b.iter().any(|b| key(a) == key(b)));
    for m in all.iter().filter(|m| m.from == "you" && m.run.is_none() && m.from_thread.is_none() && matches!(m.body, Body::Text { .. })) {
        let answers = on.get(&m.seq).map_or(&[][..], |r| r);
        let names: Vec<&str> = answers.iter().map(|r| r.topic.as_str()).filter(|t| !t.is_empty()).collect();
        // The map shows it whole when it is pressed; one cut says so.
        let said = own_words_up_to(words(m), 601).map(|s| if s.chars().count() > 600 { s.chars().take(600).chain(['…']).collect() } else { s });
        let of = match topics.last() {
            Some(last) if said.is_none() && (names.is_empty() || last.is_empty() || same(last, &names)) => Some(topics.len() - 1),
            Some(_) if said.is_none() => topics.iter().rposition(|t| same(t, &names)),
            _ => None,
        };
        let at = of.unwrap_or_else(|| {
            let text = said.unwrap_or_else(|| words(m).split_whitespace().collect::<Vec<_>>().join(" "));
            out.push(Point { id: m.id.clone(), seq: m.seq, ts: m.ts, text, ..Default::default() });
            topics.push(vec![]);
            closed.push((0, false));
            out.len() - 1
        });
        if topics[at].is_empty() {
            topics[at] = names;
        }
        closed[at].1 |= !answers.is_empty();
        // The one through last is what it came to, whoever began first.
        for r in answers.iter().filter(|r| !r.summary.is_empty()) {
            if r.closed >= closed[at].0 {
                (out[at].summary, closed[at].0) = (r.summary.clone(), r.closed);
            }
        }
    }
    // Several call one thing by several names: the one it had goes on. One not answered by itself is
    // of what was answered next, or else of what was before.
    let mut was = String::new();
    for i in 0..out.len() {
        let names = topics[i..].iter().find(|t| !t.is_empty());
        if let Some(names) = names.filter(|n| !n.iter().any(|t| key(t) == key(&was))) {
            was = names[0].to_string();
        }
        out[i].topic = was.clone();
    }
    let first = topics.iter().position(|t| !t.is_empty()).unwrap_or(out.len());
    let unanswered = if first < out.len() { closed[..first].iter().rev().take_while(|c| !c.1).count() } else { 0 };
    out.drain(..first - unanswered);
    json!(out)
}

struct Matter {
    key: String,
    topic: String,
    /// Each with whether its agent is still at it.
    rounds: Vec<(Round, bool)>,
}

/// Puts each round to its matter. `going`: the places of those still at work.
fn sorted(rounds: Vec<Round>, going: &[usize]) -> Vec<Matter> {
    let mut out: Vec<Matter> = vec![];
    // By its topic, by what a list of it was for, by a message of it, and the last an agent was on.
    let mut by: HashMap<String, usize> = HashMap::new();
    let mut lists: HashMap<String, usize> = HashMap::new();
    let mut said: HashMap<String, usize> = HashMap::new();
    let mut last: HashMap<String, usize> = HashMap::new();
    // Those called by the human's words, by these: all that begin on them are on the same.
    let mut begun: HashMap<u64, usize> = HashMap::new();
    for (i, r) in rounds.into_iter().enumerate() {
        let (topic, title, going) = (key(&r.topic), key(&r.title), going.contains(&i));
        let found = if !topic.is_empty() {
            by.get(&topic).or_else(|| lists.get(&topic)).copied()
        } else {
            let named = by.get(&title).or_else(|| lists.get(&title)).copied().filter(|_| !title.is_empty());
            let answers = || r.asked.iter().flat_map(|a| &a.to).find_map(|id| said.get(id).copied());
            // One still at work tells its topic at its end: until then it goes on with what it was on.
            named.or_else(answers).or_else(|| last.get(&r.from).copied().filter(|_| going))
                .or_else(|| r.asked.as_ref().and_then(|a| begun.get(&a.seq)).copied().filter(|_| going))
        };
        let at = match found {
            Some(at) => at,
            None => {
                let name = [&r.topic, &r.title].into_iter().find(|n| !n.is_empty()).cloned();
                let own = name.is_none();
                let Some(name) = name.or_else(|| own_words(&r.asked.as_ref()?.text).filter(|_| going)) else { continue };
                if let Some(a) = r.asked.as_ref().filter(|_| own) {
                    begun.insert(a.seq, out.len());
                }
                out.push(Matter { key: key(&name), topic: name, rounds: vec![] });
                out.len() - 1
            }
        };
        if !topic.is_empty() {
            by.entry(topic).or_insert(at);
        }
        if !title.is_empty() {
            lists.entry(title).or_insert(at);
        }
        said.extend(r.texts.iter().map(|t| (t.clone(), at)));
        last.insert(r.from.clone(), at);
        out[at].rounds.push((r, going));
    }
    out
}

/// A chat's rounds, those put away before (`away`) too, and the places of those still at work.
fn every(ws: &Workspace, away: Vec<Round>) -> (Vec<Round>, Vec<usize>) {
    let mut all = away;
    all.extend(rounds(&ws.messages, None));
    // Who is at work: one that said nothing yet has a round all the same.
    let mut going = vec![];
    for m in ws.members.iter().filter(|m| m.temp_run.is_none()) {
        let waits = asks(&ws.messages, &m.id).next().is_some();
        if m.status == MemberStatus::Idle && !waits {
            continue;
        }
        let latest = all.iter().rposition(|r| r.from == m.id).filter(|&i| m.status == MemberStatus::Idle || all[i].at >= m.busy_at);
        going.push(latest.unwrap_or_else(|| {
            let asked = asked(&ws.messages, &m.id, ws.messages.len()).map(Asked::of);
            all.push(Round { from: m.id.clone(), at: m.busy_at, seq: u64::MAX, asked, ..Default::default() });
            all.len() - 1
        }));
    }
    (all, going)
}

/// A chat's matters, the latest first. `away`: the rounds put away before what it has.
pub fn told(ws: &Workspace, away: Vec<Round>) -> Vec<Value> {
    let (all, going) = every(ws, away);
    let heard = ws.messages.iter().rev().find(|m| m.from == "you" && matches!(m.body, Body::Text { .. })).map_or(0, |m| m.seq);
    let replies = ws.messages.iter().filter(|m| m.from == "you").flat_map(|m| m.reply_to.iter().chain(&m.replies)).map(|r| r.msg.clone());
    let answered: HashSet<String> = replies.chain(all.iter().flat_map(|r| &r.asked).flat_map(|a| a.to.clone())).collect();
    // The latest of the human's words each agent took up.
    let mut took: HashMap<String, u64> = HashMap::new();
    for (from, seq) in all.iter().filter_map(|r| Some((&r.from, r.asked.as_ref()?.seq))) {
        let latest = took.entry(from.clone()).or_default();
        *latest = seq.max(*latest);
    }
    let mut out: Vec<(u64, Value)> = sorted(all, &going).iter().map(|m| one(ws, m, heard, &answered, &took)).collect();
    out.sort_by(|a, b| b.0.cmp(&a.0));
    out.truncate(MOST);
    out.into_iter().map(|m| m.1).collect()
}

/// A matter, and when something was last done for it. `heard`: the human's last message; `answered`:
/// the messages they replied to; `took`: the latest of their words each agent took up.
/// `state`: `you` (it waits for the human), `doing`, `left` (nobody is on it, with steps left),
/// `cut` (the same, but its agent was broken off at it), `done`.
fn one(ws: &Workspace, m: &Matter, heard: u64, answered: &HashSet<String>, took: &HashMap<String, u64>) -> (u64, Value) {
    let latest = || m.rounds.iter().rev().map(|r| &r.0);
    let last = latest().next().expect("made with one");
    let at = latest().map(|r| r.at).max().unwrap_or(0);
    let live: Vec<&Round> = m.rounds.iter().filter(|r| r.1).map(|r| &r.0).collect();
    let mut permits: Vec<Message> = live.iter().flat_map(|r| asks(&ws.messages, &r.from)).map(|(_, m)| m.clone()).collect();
    for p in &mut permits {
        if let Body::Permission { detail, .. } = &mut p.body {
            cut(detail);
        }
    }
    // All that answered the same words may each wait for something. One without a closing line
    // waits until the human says anything.
    let same = |r: &&Round| r.asked.as_ref().map(|a| a.seq) == last.asked.as_ref().map(|a| a.seq);
    // Once the human went on with that agent it waits no more: it stands still, unless its list was
    // ticked through. (Woken by its background work, it asks in a later round than its list's.)
    let past = |r: &Round| took.get(&r.from).is_some_and(|t| *t > r.said);
    let ticked = |r: &Round| latest().find(|l| l.from == r.from && l.seq <= r.seq && !l.steps.is_empty() && l.asked.as_ref().map(|a| a.seq) == r.asked.as_ref().map(|a| a.seq)).is_some_and(|l| l.steps.iter().all(|s| s.1 == "done"));
    let open = || latest().take_while(same).filter(|r| !r.needs.is_empty() && !r.texts.iter().any(|t| answered.contains(t)));
    let needs = open().find(|r| !past(r)).or(Some(last).filter(|r| r.asking && r.recap.is_none() && r.seq > heard));
    let dropped = open().find(|r| past(r) && !ticked(r)).map_or_else(String::new, |r| picks(&r.needs).0);
    let list = latest().find(|r| !r.steps.is_empty());
    let step = list.and_then(|r| r.steps.iter().find(|s| s.1 == "doing").or(r.steps.iter().find(|s| s.1 != "done"))).map_or("", |s| &s.0);
    // Steps never ticked, but a later turn of its own agent closed it with nothing left to ask:
    // over, as far as it says, and nothing shows that all of it was done.
    let through = list.is_some_and(|l| l.from == last.from && l.seq < last.seq && !l.broken_off() && !last.broken_off() && last.needs.is_empty());
    let all = list.is_some_and(|l| l.steps.iter().all(|s| s.1 == "done"));
    let closed = ws.closed.get(&m.key).is_some_and(|c| *c >= at);
    let (text, of) = needs.map_or_else(Default::default, |r| picks(if r.needs.is_empty() { &r.summary } else { &r.needs }));
    let (state, now) = match () {
        _ if !permits.is_empty() => ("you", ""),
        _ if !live.is_empty() => ("doing", if live.iter().any(|r| !r.steps.is_empty()) { step } else { "" }),
        _ if closed => ("done", last.summary.as_str()),
        _ if needs.is_some() => ("you", text.as_str()),
        _ if !dropped.is_empty() => ("left", dropped.as_str()),
        _ if !step.is_empty() && !through => (if list.is_some_and(Round::broken_off) { "cut" } else { "left" }, step),
        _ if last.cut && list.is_none() => ("cut", ""),
        _ => ("done", last.summary.as_str()),
    };
    let mut from: Vec<&str> = vec![];
    for r in latest() {
        if !from.contains(&r.from.as_str()) {
            from.push(&r.from);
        }
    }
    let since = live.iter().filter_map(|r| ws.members.iter().find(|m| m.id == r.from)).map(|m| m.busy_at).filter(|b| *b > 0).min();
    let goal = m.rounds.iter().find_map(|r| r.0.asked.as_ref().filter(|a| own_words(&a.text).is_some()));
    let done = |r: &Round| r.steps.iter().filter(|s| s.1 == "done").count();
    let rounds: Vec<Value> = m.rounds.iter().rev().filter(|r| !r.0.first.is_empty()).take(ROUNDS).map(|(r, going)| json!({
        "from": r.from, "msg": if r.list.is_empty() { &r.first } else { &r.list }, "at": r.at, "recap": r.recap, "going": going,
        "title": r.title, "summary": r.summary, "done": done(r), "of": r.steps.len(),
        "asked": r.asked.as_ref().and_then(|a| own_words(&a.text)),
    })).collect();
    (at, json!({
        "key": m.key, "topic": m.topic, "state": state, "at": at, "since": since, "now": now, "from": from, "closed": closed,
        // Done, and something shows it: else it was only answered.
        "proof": state == "done" && (closed || all),
        "goal": goal.map(|a| json!({ "seq": a.seq, "text": a.text.chars().take(600).collect::<String>() })),
        "needs": needs.filter(|_| state == "you").map(|r| json!({ "text": text, "of": of, "from": r.from, "msg": r.texts.last() })),
        "last": latest().find_map(|r| Some(json!({ "from": r.from, "msg": r.texts.last()? }))),
        "permits": permits,
        "steps": list.map(|r| r.steps.iter().map(|s| json!({ "text": s.0, "state": s.1 })).collect::<Vec<_>>()).unwrap_or_default(),
        "done": list.map_or(0, done), "of": list.map_or(0, |r| r.steps.len()),
        "count": m.rounds.len(), "rounds": rounds,
    }))
}

/// When each agent of a chat was on which matter, the last days something was done on; and its
/// documents. `of`: the matter of which every turn is told too.
pub fn times(ws: &Workspace, away: Vec<Round>, of: Option<&str>) -> Value {
    let (all, going) = every(ws, away);
    let matters = sorted(all, &going);
    let mut spans: Vec<(u64, u64, &str, usize, bool)> = vec![];
    for (i, m) in matters.iter().enumerate() {
        for (r, going) in &m.rounds {
            let n = spans.len();
            spans.extend(r.spans.iter().map(|s| (s.0, s.1, r.from.as_str(), i, false)));
            // At it with nothing said for long, or nothing yet: since then, or since it began.
            if *going {
                let since = ws.members.iter().find(|m| m.id == r.from).map_or(r.at, |m| m.busy_at.max(1));
                match spans[n..].last_mut() {
                    Some(s) => s.4 = true,
                    None => spans.push((since, since, &r.from, i, true)),
                }
            }
        }
    }
    let now = crate::workspace::now_ms().saturating_add(LONGEST);
    spans.retain(|s| s.0 > 0 && s.1 <= now);
    spans.sort_by_key(|s| (s.0, s.1));
    let mut days: Vec<i64> = spans.iter().map(|s| crate::recaps::day(s.0)).collect();
    days.dedup();
    let from = days.iter().rev().nth(DAYS - 1).copied().unwrap_or(i64::MIN);
    // One that went on past midnight is of the day it ended on too.
    spans.retain(|s| s.4 || crate::recaps::day(s.1) >= from);
    // One after the other on the same: one stretch.
    let mut near: HashMap<&str, usize> = HashMap::new();
    let mut out: Vec<(u64, u64, &str, usize, bool)> = vec![];
    for s in spans {
        match near.get(s.2).map(|&i| &mut out[i]).filter(|l| l.3 == s.3 && s.0 <= l.1.saturating_add(NEAR)) {
            Some(l) => (l.1, l.4) = (l.1.max(s.1), l.4 | s.4),
            None => {
                near.insert(s.2, out.len());
                out.push(s);
            }
        }
    }
    out.drain(..out.len().saturating_sub(SPANS));
    let told: Vec<Value> = out.iter().map(|s| json!({ "at": s.0, "to": s.1, "from": s.2, "key": matters[s.3].key, "topic": matters[s.3].topic, "going": s.4 })).collect();
    let mut docs: Vec<_> = ws.artifacts.iter().filter(|a| !a.removed && matches!(a.kind, ArtifactKind::Doc | ArtifactKind::Diagram)).collect();
    docs.sort_by_key(|a| std::cmp::Reverse(a.updated));
    let docs: Vec<Value> = docs.iter().take(DOCS).map(|a| json!({ "id": a.target, "title": a.title, "by": a.by, "at": a.updated })).collect();
    let turns: Vec<Value> = of.and_then(|k| matters.iter().find(|m| m.key == k)).map_or_else(Vec::new, |m| m.rounds.iter().rev().map(|(r, going)| json!({
        "from": r.from, "msg": r.texts.last().unwrap_or(&r.first), "at": r.at, "recap": r.recap, "going": going,
        "took": r.spans.iter().map(|s| s.1 - s.0).sum::<u64>(), "title": r.title, "summary": r.summary,
        "steps": r.steps.iter().map(|s| json!({ "text": s.0, "state": s.1 })).collect::<Vec<_>>(),
        "asked": r.asked.as_ref().and_then(|a| own_words(&a.text)),
    })).collect());
    json!({ "spans": told, "docs": docs, "turns": turns })
}

/// The human says a matter is over, or that it isn't.
pub fn close(closed: &mut BTreeMap<String, u64>, key: &str, over: bool, now: u64) {
    if over {
        closed.insert(key.to_string(), now);
    } else {
        closed.remove(key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat(status: &str, v: Value) -> Workspace {
        let mut ws = Workspace::default();
        ws.members = serde_json::from_value(json!([{ "id": "a", "kind": "claude", "alias": "claude", "status": status, "busy_at": 90 }, { "id": "b", "kind": "codex", "alias": "codex" }])).unwrap();
        ws.messages = serde_json::from_value(v).unwrap();
        ws
    }
    fn you(seq: u64, text: &str) -> Value {
        json!({ "id": format!("y{seq}"), "seq": seq, "ts": seq, "from": "you", "kind": "text", "text": text })
    }
    fn reply(seq: u64, from: &str, text: &str, about: Value) -> Value {
        json!({ "id": format!("m{seq}"), "seq": seq, "ts": seq, "from": from, "turn": true, "kind": "text", "text": text, "about": about })
    }
    fn list(seq: u64, from: &str, title: &str, steps: &[(&str, &str)]) -> Value {
        json!({ "id": format!("l{seq}"), "seq": seq, "ts": seq, "from": from, "turn": true, "kind": "todo", "title": title, "todos": steps.iter().enumerate().map(|(i, s)| json!({ "id": i + 1, "text": s.0, "state": s.1 })).collect::<Vec<_>>() })
    }
    fn of<'a>(all: &'a [Value], topic: &str) -> &'a Value {
        all.iter().find(|m| m["topic"] == topic).unwrap_or_else(|| panic!("{topic}: {all:?}"))
    }

    #[test]
    fn the_map_has_what_the_human_said_with_what_came_of_it() {
        let about = |t: &str, s: &str| json!({ "topic": t, "summary": s });
        let at = |ws: &Workspace| map(&ws.messages).as_array().unwrap().iter().map(|p| format!("{} {} [{}] {}", p["seq"], p["text"].as_str().unwrap(), p["topic"].as_str().unwrap(), p["summary"].as_str().unwrap())).collect::<Vec<_>>();
        let ws = chat("idle", json!([
            you(1, "嗨"),
            reply(2, "a", "嗨", Value::Null),
            you(3, "> ↩#2\n\n@claude 把任務頁重新畫一次"),
            reply(4, "a", "畫好了", about("任務頁", "清單畫好")),
            reply(5, "b", "看過了", about("任務 頁", "沒有問題")),
            you(6, "好了沒？"),
            reply(7, "a", "好了", about("任務頁", "可以試了")),
            // Said one after the other, answered at once.
            you(8, "順便修登入的問題"),
            you(9, "還有登出的問題也是"),
            reply(10, "a", "修好了", about("登入", "都修好了")),
            // Its first name, or the one it had.
            you(11, "登入再測一次看看"),
            reply(12, "b", "過了", about("測試", "過了")),
            reply(13, "a", "過了", about("登入", "兩邊都過")),
            you(14, "再來要做什麼好？"),
        ]));
        assert_eq!(at(&ws), [
            "3 把任務頁重新畫一次 [任務頁] 可以試了", "8 順便修登入的問題 [登入] ",
            "9 還有登出的問題也是 [登入] 都修好了", "11 登入再測一次看看 [登入] 兩邊都過", "14 再來要做什麼好？ [登入] ",
        ]);
        assert!(at(&Workspace::default()).is_empty());
        // A word or two: of what it was answered on, or a thing of its own.
        let ws = chat("idle", json!([
            you(1, "把任務頁重新畫一次"), reply(2, "a", "畫好了", about("任務頁", "畫到一半")),
            you(3, "安裝包怎麼變大了"), reply(4, "a", "字型", about("安裝包", "多了字型")),
            you(5, "先弄"), reply(6, "a", "好了", about("任務頁", "畫好了")),
            you(7, "發"), reply(8, "a", "發了", about("發版", "2.1 發了")),
        ]));
        assert_eq!(at(&ws), ["1 把任務頁重新畫一次 [任務頁] 畫好了", "3 安裝包怎麼變大了 [安裝包] 多了字型", "7 發 [發版] 2.1 發了"]);
        // Nothing of a chat whose replies told no topic, nor of that part of one.
        let old = [you(1, "很久以前說的事"), reply(2, "a", "好", Value::Null), you(3, "很久以前的另一件")];
        assert!(at(&chat("idle", json!(old))).is_empty());
        let new = [you(4, "現在說的這件事"), reply(5, "a", "好", about("新的", "好了"))];
        assert_eq!(at(&chat("idle", json!([&old[..], &new].concat()))), ["3 很久以前的另一件 [新的] ", "4 現在說的這件事 [新的] 好了"]);
    }

    #[test]
    fn an_agent_is_told_the_topics_there_are_and_what_its_own_began_with() {
        let about = |t: &str| json!({ "topic": t, "summary": "好" });
        let ws = chat("idle", json!([
            you(1, "為什麼要等這麼久"), reply(2, "a", "查了", about("等待")),
            you(3, "順便看登入"), reply(4, "b", "好了", about("登入")),
            you(5, "背景怎麼有兩行"), reply(6, "a", "一行", about("等 待")), reply(7, "b", "對", about("任務頁")),
        ]));
        assert_eq!(topics(&ws.messages, "a"), (Some(("等待".into(), 1, "為什麼要等這麼久".into())), vec!["任務頁".into(), "登入".into()]));
        assert_eq!(topics(&ws.messages, "c"), (None, vec!["任務頁".into(), "等 待".into(), "登入".into()]));
        assert_eq!(topics(&[], "a"), (None, vec![]));
        // In Parallel each knows of its own only, were it on the same.
        let mut apart = ws;
        apart.messages.iter_mut().for_each(|m| m.parallel = true);
        assert_eq!(topics(&apart.messages, "b"), (Some(("任務頁".into(), 5, "背景怎麼有兩行".into())), vec!["登入".into()]));
        assert_eq!(topics(&apart.messages, "c"), (None, vec![]));
        // Said to one in Parallel, and answered in Normal: no other is shown the words.
        let mut mixed = chat("idle", json!([you(1, "只跟你說的事"), reply(2, "a", "好", about("私事")), you(3, "大家都看一下"), reply(4, "b", "好", about("私事"))]));
        (mixed.messages[0].parallel, mixed.messages[0].to) = (true, vec!["a".into()]);
        assert_eq!(topics(&mixed.messages, "b"), (Some(("私事".into(), 3, "大家都看一下".into())), vec![]));
        assert_eq!(topics(&mixed.messages, "a").0.unwrap().1, 1);
    }

    /// `MAP_IN=<a copy of a chat's file>`: what its map is.
    #[test]
    #[ignore = "shows a chat given to it"]
    fn the_map_of_a_chat() {
        let ws: Workspace = serde_json::from_slice(&std::fs::read(std::env::var("MAP_IN").unwrap()).unwrap()).unwrap();
        let t = std::time::Instant::now();
        let all = map(&ws.messages);
        println!("{} of {}, {:?}", all.as_array().unwrap().len(), ws.messages.len(), t.elapsed());
        for p in all.as_array().unwrap() {
            println!("{} [{}] {} → {}", p["seq"], p["topic"].as_str().unwrap(), p["text"].as_str().unwrap(), p["summary"].as_str().unwrap());
        }
    }

    #[test]
    fn rounds_of_one_topic_are_one_matter_whoever_did_them() {
        let mut end = reply(4, "a", "畫好了", json!({ "topic": "任務 頁", "summary": "清單畫好" }));
        end["turn"] = false.into();
        let mut login = list(6, "a", "登入", &[("重現", "done"), ("修", "todo")]);
        login["about"] = json!({ "topic": "登入", "summary": "重現了" });
        let ws = chat("idle", json!([
            you(1, "把任務頁重新畫一次"),
            reply(2, "b", "先看舊的", json!({ "topic": "任務頁", "summary": "舊的太亂" })),
            list(3, "a", "畫清單", &[("看", "done"), ("畫", "done")]),
            end,
            you(5, "順便修登入的問題"),
            login,
            // No topic: told by its list, which goes on with what an earlier one was for.
            list(7, "b", "畫清單", &[("檢查", "done")]),
        ]));
        let all = told(&ws, vec![]);
        assert_eq!(all.len(), 2);
        let page = of(&all, "任務頁");
        assert_eq!((&page["count"], &page["state"], &page["from"]), (&json!(3), &json!("done"), &json!(["b", "a"])));
        assert_eq!((&page["goal"]["text"], &page["goal"]["seq"], &page["of"]), (&json!("把任務頁重新畫一次"), &json!(1), &json!(1)));
        let login = of(&all, "登入");
        assert_eq!((&login["state"], &login["now"], &login["done"], &login["of"]), (&json!("left"), &json!("修"), &json!(1), &json!(2)));
    }

    #[test]
    fn what_was_broken_off_is_told_apart_from_what_is_left() {
        // Stopped with steps left: no closing line, whether or not it had said a word.
        let mut words = reply(4, "a", "我先看", Value::Null);
        (words["turn"], words["cut"]) = (false.into(), true.into());
        let base = vec![you(1, "修登入"), list(3, "a", "登入", &[("重現", "done"), ("修", "doing")])];
        for more in [vec![], vec![words]] {
            let all = told(&chat("idle", json!([base.clone(), more].concat())), vec![]);
            assert_eq!((&all[0]["state"], &all[0]["now"]), (&json!("cut"), &json!("修")));
        }
        // Asked about it since, it still is; at work again it is not, nor once that is through.
        let asked = [base.clone(), vec![you(5, "到哪了"), reply(6, "a", "停在修", json!({ "topic": "登入", "summary": "停在修" }))]].concat();
        assert_eq!(of(&told(&chat("idle", json!(asked)), vec![]), "登入")["state"], "cut");
        let mut again = list(95, "a", "登入", &[("修", "doing")]);
        assert_eq!(told(&chat("thinking", json!([base.clone(), vec![you(94, "繼續"), again.clone()]].concat())), vec![])[0]["state"], "doing");
        again["todos"][0]["state"] = "done".into();
        again["about"] = json!({ "topic": "登入", "summary": "修好了" });
        assert_eq!(of(&told(&chat("idle", json!([base, vec![you(94, "繼續"), again]].concat())), vec![]), "登入")["state"], "done");
    }

    #[test]
    fn what_waits_for_the_human_says_what_for() {
        let mut ws = chat("idle", json!([
            you(1, "素材要能另存新檔"),
            reply(2, "a", "做好了。", json!({ "topic": "另存新檔", "summary": "做好了", "needs": "要現在發版嗎？ [發 / 等下一批]" })),
            you(3, "先看別的東西吧"),
            reply(4, "b", "要用哪一種？", json!({ "topic": "看板" })),
            reply(5, "b", "看了，要順便改嗎？", json!({ "topic": "登入", "summary": "沒問題" })),
        ]));
        let all = told(&ws, vec![]);
        let save = of(&all, "另存新檔");
        assert_eq!((&save["state"], &save["now"], &save["needs"]["of"], &save["needs"]["msg"]), (&json!("you"), &json!("要現在發版嗎？"), &json!(["發", "等下一批"]), &json!("m2")));
        // A question without a closing line may wait; one whose line says nothing waits doesn't.
        assert_eq!((&of(&all, "看板")["state"], &of(&all, "登入")["state"]), (&json!("you"), &json!("done")));
        // Said over by the human; and a question that wasn't told as one is past once they went on.
        close(&mut ws.closed, "另存新檔", true, 9);
        ws.messages.push(serde_json::from_value(you(6, "好")).unwrap());
        let all = told(&ws, vec![]);
        assert_eq!((&of(&all, "另存新檔")["state"], &of(&all, "看板")["state"]), (&json!("done"), &json!("done")));
        // Another round on it: it is not over any more.
        ws.messages.push(serde_json::from_value(reply(20, "a", "x", json!({ "topic": "另存新檔", "summary": "改了", "needs": "發嗎？" }))).unwrap());
        assert_eq!(of(&told(&ws, vec![]), "另存新檔")["state"], "you");
    }

    #[test]
    fn a_question_after_all_was_done_is_past_once_the_human_went_on() {
        let ask = |seq| reply(seq, "a", "好了", json!({ "topic": "登入", "summary": "修好了", "needs": "畫面對嗎？" }));
        let state = |more: Vec<Value>, last: &str| {
            let base = vec![you(1, "修登入"), list(2, "a", "登入", &[("找", "done"), ("修", last)]), ask(3)];
            of(&told(&chat("idle", json!([base, more].concat())), vec![]), "登入")["state"].clone()
        };
        let other = || vec![you(4, "再來看看板"), reply(5, "a", "看了", json!({ "topic": "看板", "summary": "看了" }))];
        // Not before they went on; with a step that waited for them it stands still.
        assert_eq!((state(vec![], "done"), state(other(), "doing"), state(other(), "done")), (json!("you"), json!("left"), json!("done")));
        // They went on with another agent, not with the one that asked.
        let mut b = you(4, "你呢");
        b["to"] = json!(["b"]);
        assert_eq!(state(vec![b, reply(5, "b", "看了", json!({ "topic": "看板", "summary": "看了" }))], "done"), "you");
        // What they said before it asked, taken up only after: they haven't gone on.
        let mut late = reply(5, "a", "好了", json!({ "topic": "登入", "summary": "修好了", "needs": "畫面對嗎？" }));
        late["turn"] = false.into();
        let early = chat("idle", json!([you(1, "修登入"), list(2, "a", "登入", &[("修", "done")]), you(4, "再來看看板"), late, reply(6, "a", "看了", json!({ "topic": "看板", "summary": "看了" }))]));
        assert_eq!(of(&told(&early, vec![]), "登入")["state"], "you");
        // Nothing but a closing line: the same.
        let bare = chat("idle", json!([you(1, "修登入"), list(2, "a", "登入", &[("修", "done")]), reply(3, "a", "", json!({ "topic": "登入", "summary": "好了", "needs": "發嗎？" }))]));
        assert_eq!(of(&told(&bare, vec![]), "登入")["state"], "you");
        // Asked after its closing line, without another.
        let mut after = reply(4, "a", "要用哪一種？", Value::Null);
        after["turn"] = false.into();
        let after = chat("idle", json!([you(1, "修登入"), list(2, "a", "登入", &[("修", "done")]), reply(3, "a", "好了", json!({ "topic": "登入", "summary": "好了" })), after]));
        assert_eq!(of(&told(&after, vec![]), "登入")["state"], "you");
        // The step that waited is ticked in the list sent again.
        let mut end = list(5, "a", "登入", &[("找", "done"), ("修", "done")]);
        end["about"] = json!({ "topic": "登入", "summary": "發了" });
        assert_eq!(state(vec![you(4, "發"), end], "doing"), "done");
        // No list: nothing shows it was done.
        let none = chat("idle", json!([vec![you(1, "修登入"), ask(3)], other()].concat()));
        let all = told(&none, vec![]);
        assert_eq!((&of(&all, "登入")["state"], &of(&all, "登入")["now"]), (&json!("left"), &json!("畫面對嗎？")));
        // What was only answered is done with nothing to show for it.
        assert_eq!((&of(&all, "看板")["state"], &of(&all, "看板")["proof"]), (&json!("done"), &json!(false)));
    }

    #[test]
    fn steps_never_ticked_are_past_once_a_later_turn_closes_it() {
        let about = |s: &str, n: &str| json!({ "topic": "發版", "summary": s, "needs": n });
        let mut start = list(2, "a", "發版", &[("合併", "done"), ("打包", "doing")]);
        start["about"] = about("打包中", "");
        let at = |more: Vec<Value>| { let all = told(&chat("idle", json!([vec![you(1, "發一版新的"), start.clone()], more].concat())), vec![]); (all[0]["state"].clone(), all[0]["proof"].clone()) };
        assert_eq!(at(vec![]), (json!("left"), json!(false)));
        assert_eq!(at(vec![reply(5, "a", "發好了", about("發好了", ""))]), (json!("done"), json!(false)));
        // Another's word on it says nothing of its steps.
        assert_eq!(at(vec![reply(5, "b", "測試仍失敗", about("測試仍失敗", ""))]), (json!("left"), json!(false)));
        assert_eq!(at(vec![reply(5, "a", "發好了？", about("包好了", "上傳嗎？"))]).0, "you");
    }

    #[test]
    fn the_times_are_by_agent_and_matter_without_the_long_pauses() {
        let (min, day) = (60_000u64, 86_400_000u64);
        let t0 = 1_700_000_000_000;
        let at = |mut m: Value, ts: u64, turn: bool| { (m["ts"], m["turn"]) = (ts.into(), turn.into()); m };
        let about = |t: &str| json!({ "topic": t, "summary": "好" });
        let mut all = vec![at(you(1, "把任務頁重新畫一次"), t0 - 6 * day, false)];
        for d in (1..6).rev() {
            all.push(at(reply(10 - d, "b", "舊的", about("舊事")), t0 - d * day, true));
        }
        all.extend([
            at(reply(20, "a", "先看", Value::Null), t0, true),
            at(reply(21, "a", "看好了", about("任務頁")), t0 + 10 * min, false),
            at(reply(22, "a", "再畫", about("任務頁")), t0 + 15 * min, true),
            at(reply(23, "a", "等很久", Value::Null), t0 + 60 * min, true),
            at(reply(24, "a", "畫好了", about("任務頁")), t0 + 61 * min, false),
        ]);
        let mut ws = chat("idle", json!(all));
        ws.artifacts = serde_json::from_value(json!([{ "id": "x", "kind": "doc", "target": "d1", "title": "樣稿", "by": "a", "created": 1, "updated": 2 }, { "id": "y", "kind": "page", "target": "http://x", "title": "x", "by": "a", "created": 1, "updated": 3 }])).unwrap();
        let v = times(&ws, vec![], Some("任務頁"));
        let spans: Vec<(u64, u64, String)> = v["spans"].as_array().unwrap().iter().map(|s| (s["at"].as_u64().unwrap(), s["to"].as_u64().unwrap(), s["topic"].as_str().unwrap().into())).collect();
        let old = |d: u64| (t0 - d * day, t0 - d * day, "舊事".to_string());
        let own = |a: u64, b: u64| (t0 + a * min, t0 + b * min, "任務頁".to_string());
        assert_eq!(spans, [old(2), old(1), own(0, 15), own(60, 61)]);
        assert_eq!((v["turns"].as_array().unwrap().len(), &v["turns"][0]["summary"], &v["turns"][0]["took"]), (3, &json!("好"), &json!(min)));
        assert_eq!((v["docs"].as_array().unwrap().len(), &v["docs"][0]["id"]), (1, &json!("d1")));
        // An end that can't be, as in other units, is none; a stretch past midnight is of both days.
        let mut odd = vec![at(json!({ "id": "t", "seq": 1, "from": "a", "kind": "tool", "tool_use_id": "u", "name": "Bash", "summary": "", "ended": t0 * 1000 }), t0, true)];
        odd.push(at(reply(2, "b", "x", about("甲")), 0, true));
        odd.push(at(reply(3, "a", "x", about("乙")), t0 + min, false));
        let v = times(&chat("idle", json!(odd)), vec![], None);
        assert_eq!(v["spans"].as_array().unwrap().iter().map(|s| (s["at"].as_u64().unwrap(), s["to"].as_u64().unwrap())).collect::<Vec<_>>(), [(t0, t0 + min)]);
        // At work and nothing said yet: since it began.
        (ws.members[0].status, ws.members[0].busy_at) = (MemberStatus::Thinking, t0 + 90 * min);
        let v = times(&ws, vec![], None);
        let last = v["spans"].as_array().unwrap().last().unwrap();
        assert_eq!((&last["at"], &last["going"], v["turns"].as_array().unwrap().len()), (&json!(t0 + 90 * min), &json!(true), 0));
    }

    #[test]
    fn one_at_work_is_on_what_it_answers_until_it_says_otherwise() {
        let mut answer = you(95, "發");
        answer["reply_to"] = json!({ "msg": "m2", "from": "a", "text": "" });
        let base = [
            you(1, "素材要能另存新檔"),
            reply(2, "a", "好了", json!({ "topic": "另存新檔", "summary": "好了", "needs": "發嗎？" })),
            you(3, "再來看登入的問題"),
            reply(4, "a", "看了", json!({ "topic": "登入", "summary": "看了" })),
        ];
        // Nothing said yet: the message it was given answers one of the first matter.
        let ws = chat("thinking", json!([base.as_slice(), &[answer.clone()]].concat()));
        let all = told(&ws, vec![]);
        assert_eq!((&of(&all, "另存新檔")["state"], &of(&all, "登入")["state"]), (&json!("doing"), &json!("done")));
        // Its list tells the topic at its start.
        let mut going = list(96, "a", "修登入", &[("找", "doing")]);
        going["about"] = json!({ "topic": "登入" });
        let ws = chat("thinking", json!([base.as_slice(), &[answer, going]].concat()));
        let all = told(&ws, vec![]);
        assert_eq!((&of(&all, "登入")["state"], &of(&all, "登入")["now"]), (&json!("doing"), &json!("找")));
        assert_eq!(of(&all, "登入")["rounds"][0]["going"], true);
    }

    #[test]
    fn a_yes_it_waits_for_is_told_with_it() {
        let ws = chat("waiting_permission", json!([
            you(1, "把舊圖刪掉"),
            list(91, "a", "清舊圖", &[("刪", "doing")]),
            { "id": "p", "seq": 92, "ts": 92, "from": "a", "kind": "permission", "request_id": "r", "tool": "Bash", "summary": "rm", "detail": "rm old.png", "state": "pending" },
        ]));
        let all = told(&ws, vec![]);
        assert_eq!((&all[0]["state"], &all[0]["permits"][0]["request_id"]), (&json!("you"), &json!("r")));
    }

    #[test]
    fn picks_are_told_apart_from_words_in_brackets() {
        assert_eq!(picks("發嗎？ [發 / 先不要]"), ("發嗎？".into(), vec!["發".into(), "先不要".into()]));
        assert_eq!(picks("看 [這裡]"), ("看 [這裡]".into(), vec![]));
        assert_eq!(picks(" 選一個 "), ("選一個".into(), vec![]));
    }

    #[test]
    fn two_that_begin_on_the_same_words_are_on_one_matter() {
        let mut ws = chat("thinking", json!([you(1, "把登入頁的錯誤修好")]));
        ws.members[1].status = MemberStatus::Thinking;
        let all = told(&ws, vec![]);
        assert_eq!((all.len(), &all[0]["state"], &all[0]["count"]), (1, &json!("doing"), &json!(2)));
    }

    #[test]
    fn what_was_answered_no_longer_waits_whatever_the_answer_led_to() {
        let mut re = you(3, "發");
        re["reply_to"] = json!({ "msg": "m2", "from": "a", "text": "做好了。" });
        let ask = json!({ "topic": "另存新檔", "summary": "做好了", "needs": "要發版嗎？" });
        let mut ws = chat("idle", json!([you(1, "素材要能另存新檔"), reply(2, "a", "做好了。", ask)]));
        assert_eq!(of(&told(&ws, vec![]), "另存新檔")["state"], "you");
        ws.messages.push(serde_json::from_value(re).unwrap());
        ws.messages.push(serde_json::from_value(reply(4, "a", "發好了。", json!({ "topic": "發版", "summary": "發好了" }))).unwrap());
        assert_eq!(of(&told(&ws, vec![]), "另存新檔")["state"], "done");
        // The question put away as a recap: the same.
        let away = rounds(&ws.messages.drain(..2).collect::<Vec<_>>(), Some(1));
        assert_eq!(of(&told(&ws, away), "另存新檔")["state"], "done");
    }
}
