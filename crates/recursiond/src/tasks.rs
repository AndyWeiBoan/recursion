//! The Tasks page: what every agent at work is on, what the to-do lists of every chat had done, and
//! one turn with all it took.

use crate::matters::{self, Round};
use crate::recaps::{self, RecapRef};
use crate::workspace::{Body, Member, MemberStatus, Message, PermState, Workspace};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

/// How much is sent of what a tool was given and gave: the page shows a dozen lines of it.
const CUT: usize = 2000;
/// How many of what is done are listed, the latest.
const MOST: usize = 3000;

/// A list with something done.
#[derive(Debug, Clone, PartialEq)]
struct Done {
    msg: String,
    /// Its name; of one without, what the human asked for.
    text: String,
    from: String,
    at: u64,
    took: u64,
    /// How many of its steps are done, and of how many.
    done: usize,
    of: usize,
    recap: Option<u64>,
}

/// The lists of these messages that had something done. One that only has again what the turn
/// before had done is not told.
fn done(messages: &[Message], recap: Option<u64>) -> Vec<Done> {
    let mut last: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut out = Vec::new();
    for (i, m) in messages.iter().enumerate() {
        let Body::Todo { title, todos, .. } = &m.body else { continue };
        let was = last.remove(m.from.as_str()).unwrap_or_default();
        let ticked: Vec<_> = todos.iter().filter(|t| t.state == "done").collect();
        if let Some(new) = ticked.iter().rfind(|t| !was.contains(&t.text.as_str())) {
            let spans = || ticked.iter().flat_map(|t| &t.spans);
            let at = spans().map(|s| s.1.max(s.0)).max().unwrap_or(m.ts);
            let took = spans().map(|s| s.1.saturating_sub(s.0)).sum();
            let text = if title.is_empty() { asked(messages, &m.from, i).and_then(|a| own_words(words(a))).unwrap_or_else(|| new.text.clone()) } else { title.clone() };
            out.push(Done { msg: m.id.clone(), text, from: m.from.clone(), at, took, done: ticked.len(), of: todos.len(), recap });
        }
        last.insert(&m.from, ticked.iter().map(|t| t.text.as_str()).collect());
    }
    out
}

/// The human's words to call a list by: not what they quote, nor whom they say it to. None if they
/// say too little ("go on").
pub fn own_words(text: &str) -> Option<String> {
    own_words_up_to(text, 100)
}

pub fn own_words_up_to(text: &str, most: usize) -> Option<String> {
    let own = text.lines().filter(|l| !l.trim_start().starts_with('>')).flat_map(str::split_whitespace);
    let all: Vec<&str> = own.filter(|w| !w.starts_with("↩#") && !w.starts_with('@')).collect();
    let all = all.join(" ");
    (all.chars().count() >= 5).then(|| all.chars().take(most).collect())
}

/// Where an agent's turn that has this message (none: its latest) begins and ends in `all`.
fn turn(all: &[Message], who: &str, msg: &str) -> Option<(usize, usize)> {
    let own = |i: &usize| all[*i].from == who;
    let at = if msg.is_empty() { (0..all.len()).rev().find(own)? } else { all.iter().position(|m| m.id == msg)? };
    let from = (0..=at).rev().filter(own).find(|&i| all[i].turn).unwrap_or(at);
    let to = (at + 1..all.len()).filter(own).find(|&i| all[i].turn).unwrap_or(all.len());
    Some((from, to))
}

/// The human's words a turn answers.
pub fn asked<'a>(all: &'a [Message], who: &str, from: usize) -> Option<&'a Message> {
    all[..from].iter().rev().find(|m| m.from == "you" && matches!(m.body, Body::Text { .. }) && (m.to.is_empty() || m.to.iter().any(|t| t == who)))
}

pub fn words(m: &Message) -> &str {
    if let Body::Text { text } = &m.body { text } else { "" }
}

/// What an agent may not do without a yes that hasn't come: its own, or a subagent's of its.
pub fn asks<'a>(all: &'a [Message], who: &'a str) -> impl Iterator<Item = (usize, &'a Message)> {
    all.iter().enumerate().filter(move |(_, m)| m.from == who && matches!(m.body, Body::Permission { state: PermState::Pending, .. }))
}

/// Whether an agent is at rest, with nothing the human was asked for it: a subagent may ask once
/// the turn that sent it out is over.
fn at_rest(ws: &Workspace, m: &Member) -> bool {
    m.status == MemberStatus::Idle && asks(&ws.messages, &m.id).next().is_none()
}

/// What those at work in a chat are on.
fn runs(ws: &Workspace) -> Vec<Value> {
    let at_work = |m: &&Member| !at_rest(ws, m);
    ws.members.iter().enumerate().filter(|(_, m)| at_work(m)).map(|(n, m)| {
        let (from, to) = turn(&ws.messages, &m.id, "").filter(|&(from, _)| ws.messages[from].ts >= m.busy_at).unwrap_or((ws.messages.len(), ws.messages.len()));
        let list = ws.messages[from..to].iter().rev().find_map(|x| match &x.body {
            Body::Todo { title, todos, .. } if x.from == m.id && !todos.is_empty() => Some((x, todos, title)),
            _ => None,
        });
        let on = list.and_then(|(_, t, _)| t.iter().position(|s| s.state == "doing").or(t.iter().position(|s| s.state != "done")));
        json!({
            "n": n, "from": m.id, "since": m.busy_at,
            "status": if asks(&ws.messages, &m.id).next().is_some() { MemberStatus::WaitingPermission } else { m.status },
            "msg": list.map_or("", |l| &l.0.id), "step": on,
            "title": list.map_or("", |l| l.2),
            "text": on.and_then(|i| Some(&list?.1[i].text)),
            "done": list.map_or(0, |l| l.1.iter().filter(|s| s.state == "done").count()), "of": list.map_or(0, |l| l.1.len()),
            "asked": asked(&ws.messages, &m.id, from).map(|a| words(a).chars().take(120).collect::<String>()),
        })
    }).collect()
}

/// Those at rest in a chat: when each ran last and what for, and by which message to ask for that turn.
fn rests(ws: &Workspace, done: &[Done]) -> Vec<Value> {
    let at_rest = |m: &Member| at_rest(ws, m) && m.temp_run.is_none();
    ws.members.iter().enumerate().filter(|(_, m)| at_rest(m)).map(|(n, m)| {
        let told = |text: &str, at: u64, msg: &str, recap: Option<u64>| json!({ "n": n, "from": m.id, "status": "idle", "text": text, "at": at, "msg": msg, "recap": recap });
        if let Some(last) = ws.messages.iter().rposition(|x| x.from == m.id) {
            let last = &ws.messages[last];
            let (from, to) = turn(&ws.messages, &m.id, &last.id).unwrap_or_default();
            let named = ws.messages[from..to].iter().rev().find_map(|x| if let Body::Todo { title, .. } = &x.body { Some(title.clone()).filter(|t| x.from == m.id && !t.is_empty()) } else { None });
            let text = named.or_else(|| own_words(words(asked(&ws.messages, &m.id, from)?))).unwrap_or_default();
            return told(&text, last.ts, &last.id, None);
        }
        // All it said was put away.
        match done.iter().filter(|d| d.from == m.id).max_by_key(|d| d.at) {
            Some(d) => told(&d.text, d.at, &d.msg, d.recap),
            None => told("", if m.busy_at > 0 { m.status_at } else { 0 }, "", None),
        }
    }).collect()
}

/// What is known of a chat, by what it was read from.
struct Read {
    runs: Vec<Value>,
    rest: Vec<Value>,
    done: Vec<Done>,
    names: Value,
    matters: Vec<Value>,
    days: Days,
}

fn read(ws: &Workspace) -> Read {
    let former = ws.former.iter().map(|(id, f)| (id.clone(), json!({ "alias": f.alias, "kind": f.kind, "gone": true })));
    let names = former.chain(ws.members.iter().map(|m| (m.id.clone(), json!({ "alias": m.alias, "kind": m.kind, "model": m.model.as_ref().or(m.running_model.as_ref()) })))).collect::<serde_json::Map<_, _>>();
    let (mut all, mut away) = (vec![], vec![]);
    for (d, r, _) in ws.recaps.iter().filter(|r| !r.deleted).map(put_away) {
        all.extend(d);
        away.extend(r);
    }
    all.extend(done(&ws.messages, None));
    // One still worked on is not over: it is told by its agent.
    let runs = runs(ws);
    all.retain(|d| d.recap.is_some() || !runs.iter().any(|r| r["msg"] == d.msg));
    Read { runs, rest: rests(ws, &all), done: all, names: names.into(), matters: matters::told(ws, away), days: days(ws) }
}

/// How often agents replied, by the day it was here, counted from 1970.
type Days = BTreeMap<i64, u32>;

fn replied(messages: &[Message]) -> Days {
    let mut days = Days::new();
    for m in messages.iter().filter(|m| !matches!(m.from.as_str(), "you" | "system") && matches!(&m.body, Body::Text { text } if !text.trim().is_empty())) {
        *days.entry(recaps::day(m.ts)).or_default() += 1;
    }
    days
}

/// What a stretch put away had done, its rounds and its replies.
type Away = (Vec<Done>, Vec<Round>, Days);

/// A stretch put away doesn't change, so it is read once.
fn put_away(r: &RecapRef) -> Away {
    static KEPT: OnceLock<Mutex<HashMap<(String, u64), Away>>> = OnceLock::new();
    let (kept, key) = (KEPT.get_or_init(Default::default), (r.project.clone(), r.id));
    if let Some(d) = kept.lock().unwrap().get(&key) {
        return d.clone();
    }
    let Ok(all) = recaps::messages(&r.project, r.id) else { return Default::default() };
    let d = (done(&all, Some(r.id)), matters::rounds(&all, Some(r.id)), replied(&all));
    kept.lock().unwrap().insert(key, d.clone());
    d
}

/// A chat no one looks at is not kept in memory for this: its file is read when it has changed.
fn from_file(panel: &str) -> Value {
    static KEPT: OnceLock<Mutex<HashMap<String, (Option<SystemTime>, Value)>>> = OnceLock::new();
    let kept = KEPT.get_or_init(Default::default);
    let when = std::fs::metadata(Workspace::path(panel)).and_then(|m| m.modified()).ok();
    if let Some((w, v)) = kept.lock().unwrap().get(panel) {
        if *w == when {
            return v.clone();
        }
    }
    let v = told(panel, read(&Workspace::load(panel)));
    kept.lock().unwrap().insert(panel.into(), (when, v.clone()));
    v
}

/// A closed chat's replies: it doesn't change, so its file is read once.
fn closed_days(panel: &str) -> Days {
    static KEPT: OnceLock<Mutex<HashMap<String, (Option<SystemTime>, Days)>>> = OnceLock::new();
    let kept = KEPT.get_or_init(Default::default);
    let when = std::fs::metadata(Workspace::path(panel)).and_then(|m| m.modified()).ok();
    if let Some((_, d)) = kept.lock().unwrap().get(panel).filter(|k| k.0 == when) {
        return d.clone();
    }
    let days = if when.is_some() { days(&Workspace::load(panel)) } else { Days::new() };
    kept.lock().unwrap().insert(panel.into(), (when, days.clone()));
    days
}

/// A chat's replies, those put away too.
fn days(ws: &Workspace) -> Days {
    let mut days = replied(&ws.messages);
    for (day, n) in ws.recaps.iter().filter(|r| !r.deleted).flat_map(|r| put_away(r).2) {
        *days.entry(day).or_default() += n;
    }
    days
}

fn told(panel: &str, r: Read) -> Value {
    let done: Vec<Value> = r.done.iter().map(|d| json!({ "msg": d.msg, "text": d.text, "from": d.from, "at": d.at, "took": d.took, "done": d.done, "of": d.of, "recap": d.recap })).collect();
    json!({ "panel": panel, "names": r.names, "runs": r.runs, "rest": r.rest, "done": done, "matters": r.matters, "days": r.days.iter().collect::<Vec<_>>() })
}

/// Marks an answer by what is in it; only the mark if the page has it already.
fn marked(mut v: Value, have: &str) -> Value {
    let mut h = DefaultHasher::new();
    v.to_string().hash(&mut h);
    let mark = format!("{:x}", h.finish());
    if mark == have {
        return json!({ "t": v["t"], "mark": mark, "same": true });
    }
    v["mark"] = mark.into();
    v
}

/// Every chat's; `gone`: the closed ones, each with its project, whose replies count in its days;
/// `open`: looks in one that is in memory.
pub fn report(panels: &[String], gone: &[(String, String)], have: &str, open: impl Fn(&str, &mut dyn FnMut(&Workspace)) -> bool) -> Value {
    let mut chats: Vec<Value> = panels.iter().map(|p| {
        let mut out = None;
        open(p, &mut |ws| out = Some(told(p, read(ws))));
        out.unwrap_or_else(|| from_file(p))
    }).collect();
    // Of too many, the latest.
    let mut at: Vec<u64> = chats.iter().flat_map(|c| c["done"].as_array().into_iter().flatten()).filter_map(|d| d["at"].as_u64()).collect();
    if at.len() > MOST {
        at.sort_unstable_by(|a, b| b.cmp(a));
        let least = at[MOST - 1];
        chats.iter_mut().filter_map(|c| c["done"].as_array_mut()).for_each(|d| d.retain(|d| d["at"].as_u64() >= Some(least)));
    }
    let mut past: BTreeMap<&str, Days> = BTreeMap::new();
    for (panel, project) in gone {
        let days = past.entry(project).or_default();
        for (day, n) in closed_days(panel) {
            *days.entry(day).or_default() += n;
        }
    }
    let past: Vec<Value> = past.iter().filter(|(_, d)| !d.is_empty()).map(|(p, d)| json!({ "project": p, "days": d.iter().collect::<Vec<_>>() })).collect();
    marked(json!({ "t": "tasks", "chats": chats, "gone": past }), have)
}

/// When the agents of these chats were on what (matters.rs `times`); `of`: a chat's matter, of which
/// every turn is told.
pub fn times(panels: &[String], of: Option<(String, String)>, have: &str, open: impl Fn(&str, &mut dyn FnMut(&Workspace)) -> bool) -> Value {
    let chats: Vec<Value> = panels.iter().map(|p| {
        let key = of.as_ref().filter(|o| o.0 == *p).map(|o| o.1.as_str());
        let tell = |ws: &Workspace| {
            let away = ws.recaps.iter().filter(|r| !r.deleted).flat_map(|r| put_away(r).1).collect();
            matters::times(ws, away, key)
        };
        let mut out = Value::Null;
        if !open(p, &mut |ws| out = tell(ws)) {
            out = cold(p, key.unwrap_or_default(), &tell);
        }
        out["panel"] = p.as_str().into();
        out
    }).collect();
    let of = of.map(|o| json!({ "panel": o.0, "key": o.1 }));
    marked(json!({ "t": "task_times", "chats": chats, "of": of }), have)
}

/// What is told of a chat no one has open: kept while its file doesn't change.
fn cold(panel: &str, of: &str, tell: &dyn Fn(&Workspace) -> Value) -> Value {
    type Kept = HashMap<(String, String), (Option<SystemTime>, Value)>;
    static KEPT: OnceLock<Mutex<Kept>> = OnceLock::new();
    let kept = KEPT.get_or_init(Default::default);
    let when = std::fs::metadata(Workspace::path(panel)).and_then(|m| m.modified()).ok();
    let key = (panel.to_string(), of.to_string());
    if let Some((_, v)) = kept.lock().unwrap().get(&key).filter(|k| k.0 == when) {
        return v.clone();
    }
    let v = tell(&Workspace::load(panel));
    let mut kept = kept.lock().unwrap();
    // Of many matters looked at one after the other, only the chats themselves stay.
    if kept.len() > 200 {
        kept.retain(|k, _| k.1.is_empty());
    }
    kept.insert(key, (when, v.clone()));
    v
}

pub fn cut(s: &mut String) {
    if let Some((at, _)) = s.char_indices().nth(CUT) {
        s.truncate(at);
        s.push_str("\n…");
    }
}

/// A turn, and what the human asked for it: its words, thoughts, tools and list.
/// `since`: when its agent began what it is on, for its latest: it may have said nothing yet.
pub fn one(all: &[Message], who: &str, msg: &str, since: u64) -> Value {
    let here = turn(all, who, msg).filter(|&(from, _)| !msg.is_empty() || all[from].ts >= since);
    let (from, to) = match here {
        Some(at) => at,
        None if msg.is_empty() => (all.len(), all.len()),
        None => return json!({}),
    };
    let mut out: Vec<Message> = all[from..to].iter().filter(|m| m.from == who && matches!(m.body, Body::Text { .. } | Body::Tool { .. } | Body::Think { .. } | Body::Todo { .. } | Body::Permission { .. })).cloned().collect();
    // What still waits for a yes, whichever turn it was asked in.
    out.extend(asks(all, who).filter(|(i, _)| !(from..to).contains(i)).map(|(_, m)| m.clone()));
    for m in &mut out {
        if let Body::Tool { detail, result, .. } = &mut m.body {
            cut(detail);
            result.iter_mut().for_each(cut);
        }
    }
    let asked = asked(all, who, from).map(|m| json!({ "seq": m.seq, "ts": m.ts, "text": words(m) }));
    json!({ "messages": out, "asked": asked })
}

/// The turn asked for, out of a chat or a stretch of it put away.
pub fn detail(mut found: Value, panel: &str, who: &str, msg: &str, have: &str) -> Value {
    (found["t"], found["panel"], found["from"], found["msg"]) = ("task_turn".into(), panel.into(), who.into(), msg.into());
    let mut v = marked(found, have);
    (v["panel"], v["from"], v["msg"]) = (panel.into(), who.into(), msg.into());
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msgs(v: Value) -> Vec<Message> {
        serde_json::from_value(v).unwrap()
    }

    fn step(text: &str, state: &str, spans: Value) -> Value {
        json!({ "text": text, "state": state, "id": 1, "spans": spans })
    }

    #[test]
    fn a_list_is_told_once_by_its_name_or_by_what_was_asked() {
        let said = |id: &str, text: &str| json!({ "id": id, "ts": 1, "from": "you", "kind": "text", "text": text });
        let list = |id: &str, title: &str, todos: Value| json!({ "id": id, "ts": 50, "from": "a", "turn": true, "kind": "todo", "title": title, "todos": todos });
        let all = msgs(json!([
            said("q", "> ↩#3\n> 舊的\n@a 把任務頁 重畫"),
            list("1", "", json!([step("讀", "done", json!([[10, 15], [20, 26]])), step("寫", "doing", json!([[26, 0]]))])),
            list("2", "", json!([step("讀", "done", json!([]))])),
            said("p", "好"),
            list("3", "", json!([step("讀", "done", json!([])), step("寫", "done", json!([[50, 60]]))])),
            list("4", "畫圖", json!([step("畫", "done", json!([[70, 80]])), step("看", "done", json!([[80, 95]]))])),
            list("5", "還沒", json!([step("想", "todo", json!([]))])),
        ]));
        let got: Vec<_> = done(&all, None).into_iter().map(|d| (d.msg, d.text, d.at, d.took, d.done, d.of)).collect();
        let is = |msg: &str, text: &str, at, took, done, of| (msg.to_string(), text.to_string(), at, took, done, of);
        // The second has only again what the first had done; "好" is no name.
        assert_eq!(got, [is("1", "把任務頁 重畫", 26, 11, 1, 2), is("3", "寫", 60, 10, 2, 2), is("4", "畫圖", 95, 25, 2, 2)]);
    }

    #[test]
    fn replies_are_counted_by_the_day() {
        let (day, t0) = (86_400_000u64, 1_700_000_000_000u64);
        let text = |id: u32, from: &str, ts: u64, text: &str| json!({ "id": id.to_string(), "ts": ts, "from": from, "kind": "text", "text": text });
        let days = replied(&msgs(json!([text(1, "you", t0, "go"), text(2, "a", t0 + 1, "ok"), text(3, "b", t0 + 2, "done"), text(4, "a", t0 + 3, " "), text(5, "system", t0 + 4, "x"), text(6, "a", t0 + 2 * day, "more")])));
        let first = recaps::day(t0);
        assert_eq!(days.into_iter().collect::<Vec<_>>(), [(first, 2), (first + 2, 1)]);
    }

    #[test]
    fn a_turn_is_its_agents_own_with_the_words_it_answers() {
        let text = |id: &str, from: &str, turn: bool, to: Value| json!({ "id": id, "ts": 1, "from": from, "turn": turn, "to": to, "kind": "text", "text": id });
        let long = "字".repeat(CUT + 5);
        let all = msgs(json!([
            text("q1", "you", false, json!([])),
            text("a1", "a", true, json!([])),
            text("b1", "b", true, json!([])),
            { "id": "a2", "ts": 2, "from": "a", "kind": "tool", "tool_use_id": "x", "name": "Bash", "summary": "", "result": long },
            text("q2", "you", false, json!(["b"])),
            text("a3", "a", true, json!([])),
        ]));
        let ids = |v: &Value| v["messages"].as_array().unwrap().iter().map(|m| m["id"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        let first = one(&all, "a", "a2", 0);
        assert_eq!(ids(&first), ["a1", "a2"]);
        assert_eq!(first["messages"][1]["result"].as_str().unwrap().chars().count(), CUT + 2);
        let last = one(&all, "a", "", 0);
        // The later words weren't for it.
        assert_eq!((ids(&last), &last["asked"]["text"]), (vec!["a3".to_string()], &json!("q1")));
        let whole = detail(last.clone(), "p", "a", "", "");
        let again = detail(last, "p", "a", "", whole["mark"].as_str().unwrap());
        assert!(again["same"] == true && again["messages"].is_null() && again["panel"] == "p");
    }

    #[test]
    fn an_agent_that_said_nothing_yet_has_only_the_words_it_was_given() {
        let all = msgs(json!([{ "id": "old", "ts": 1, "from": "a", "turn": true, "kind": "text", "text": "以前" }, { "id": "q", "ts": 5, "from": "you", "kind": "text", "text": "做" }]));
        let v = one(&all, "a", "", 6);
        assert_eq!((v["messages"].as_array().unwrap().len(), &v["asked"]["text"]), (0, &json!("做")));
    }

    #[test]
    fn who_is_at_work_is_on_the_step_of_the_turn_it_is_in() {
        let mut ws = Workspace::default();
        ws.members = serde_json::from_value(json!([
            { "id": "a", "kind": "claude", "alias": "claude", "status": "thinking", "busy_at": 30 },
            { "id": "b", "kind": "codex", "alias": "codex", "status": "thinking", "busy_at": 90 },
            { "id": "c", "kind": "codex", "alias": "idle" },
        ])).unwrap();
        ws.messages = msgs(json!([
            { "id": "q", "ts": 20, "from": "you", "kind": "text", "text": "做" },
            { "id": "l", "ts": 40, "from": "a", "turn": true, "kind": "todo", "todos": [step("讀", "done", json!([[40, 41]])), step("寫", "doing", json!([[41, 0]]))] },
            { "id": "old", "ts": 40, "from": "b", "turn": true, "kind": "todo", "todos": [step("以前的", "doing", json!([]))] },
        ]));
        let r = runs(&ws);
        assert_eq!(r.len(), 2);
        assert_eq!((&r[0]["text"], &r[0]["done"], &r[0]["of"], &r[0]["asked"]), (&json!("寫"), &json!(1), &json!(2), &json!("做")));
        let got = read(&ws);
        assert_eq!((got.rest.len(), &got.rest[0]["from"], &got.rest[0]["at"]), (1, &json!("c"), &json!(0)), "one that never ran");
        ws.messages.push(msgs(json!([{ "id": "c1", "ts": 95, "from": "c", "turn": true, "kind": "text", "text": "好了" }])).remove(0));
        ws.messages[0].body = Body::Text { text: "把圖換掉吧".into() };
        assert_eq!(read(&ws).rest[0], json!({ "n": 2, "from": "c", "status": "idle", "text": "把圖換掉吧", "at": 95, "msg": "c1", "recap": null }));
        let past = got.done;
        assert!(past.is_empty(), "what is still worked on is not in the history: {past:?}");
        assert!(r[1]["text"].is_null() && r[1]["msg"] == "", "its last turn's list is over");
    }

    #[test]
    fn what_waits_for_a_yes_is_told_whichever_turn_it_is_of() {
        let mut ws = Workspace::default();
        ws.members = serde_json::from_value(json!([{ "id": "a", "kind": "claude", "alias": "claude", "busy_at": 30 }])).unwrap();
        let ask = |id: &str, ts: u64, state: &str| json!({ "id": id, "ts": ts, "from": "a", "kind": "permission", "request_id": id, "tool": "Bash", "summary": "ls", "detail": "ls", "state": state });
        ws.messages = msgs(json!([
            { "id": "q", "ts": 20, "from": "you", "kind": "text", "text": "做" },
            { "id": "t", "ts": 40, "from": "a", "turn": true, "kind": "text", "text": "好了" },
            ask("p1", 50, "pending"),
        ]));
        let ids = |v: &Value| v["messages"].as_array().unwrap().iter().map(|m| m["id"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        // Its turn is over, a subagent of it still asks.
        let got = read(&ws);
        assert_eq!((&got.runs[0]["status"], got.rest.len()), (&json!("waiting_permission"), 0));
        assert_eq!(ids(&one(&ws.messages, "a", "", 30)), ["t", "p1"]);
        // It was at rest when that was asked: it began just now.
        assert_eq!(ids(&one(&ws.messages, "a", "", 51)), ["p1"]);
        // On its next turn, with another it asks for there.
        ws.messages.extend(msgs(json!([{ "id": "n", "ts": 60, "from": "a", "turn": true, "kind": "text", "text": "再來" }, ask("p2", 61, "pending")])));
        ws.members[0].status = MemberStatus::Thinking;
        assert_eq!(ids(&one(&ws.messages, "a", "", 60)), ["n", "p2", "p1"]);
        assert_eq!(runs(&ws)[0]["status"], "waiting_permission");
        for m in &mut ws.messages {
            if let Body::Permission { state, .. } = &mut m.body {
                *state = PermState::Allowed;
            }
        }
        assert_eq!(runs(&ws)[0]["status"], "thinking");
        ws.members[0].status = MemberStatus::Idle;
        assert_eq!((runs(&ws).len(), read(&ws).rest.len()), (0, 1));
    }
}
