//! Words looked for in a chat by its human, those put away in its recaps too: the window is given
//! where they are and a little of what is around them, not the messages.
use super::Hub;
use crate::recaps::{self, RecapRef};
use crate::workspace::{Body, Message};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::borrow::Cow;
use std::io::BufRead;

/// The latest of them are told, however many there are.
const TOLD: usize = 500;
/// How much of a message is shown, and how much of that before the words.
const SHOWN: usize = 160;
const LEAD: usize = 24;

#[derive(Debug, Serialize)]
struct Hit {
    id: String,
    seq: u64,
    ts: u64,
    from: String,
    kind: &'static str,
    text: String,
    /// The recap it is put away in.
    #[serde(skip_serializing_if = "Option::is_none")]
    recap: Option<u64>,
}

/// What of a message put away is looked at: the rest of it isn't read in.
#[derive(Deserialize)]
struct Line<'a> {
    #[serde(borrow)]
    id: Cow<'a, str>,
    #[serde(default)]
    seq: u64,
    ts: u64,
    #[serde(borrow)]
    from: Cow<'a, str>,
    #[serde(borrow)]
    kind: Cow<'a, str>,
    #[serde(default, borrow)]
    text: Cow<'a, str>,
    #[serde(default, borrow)]
    title: Cow<'a, str>,
    #[serde(default, borrow)]
    name: Cow<'a, str>,
    #[serde(default, borrow)]
    summary: Cow<'a, str>,
}

/// One character for one, so that a place in it is a place in the words.
fn low(s: &str) -> String {
    s.chars().map(|c| c.to_lowercase().next().unwrap_or(c)).collect()
}

struct Query {
    /// All of these are in it.
    words: Vec<String>,
    /// Only the message of this number.
    num: Option<u64>,
    who: Option<String>,
    tools: bool,
}

impl Query {
    fn new(q: &str, who: Option<String>, tools: bool) -> Query {
        let num = q.trim().strip_prefix('#').and_then(|n| n.parse().ok());
        let words = if num.is_some() { vec![] } else { q.split_whitespace().map(low).collect() };
        Query { words, num, who, tools }
    }

    fn empty(&self) -> bool {
        self.words.is_empty() && self.num.is_none()
    }

    /// Whether one of this kind, from this one, is looked in at all.
    fn of(&self, seq: u64, from: &str, tool: bool) -> bool {
        self.num.is_none_or(|n| n == seq) && self.who.as_deref().is_none_or(|w| w == from) && (!tool || self.tools || self.num.is_some())
    }

    /// The piece of the words that shows what was found in them, if all of it is there.
    fn piece(&self, text: &str) -> Option<String> {
        let l = low(text);
        let mut first = usize::MAX;
        for w in &self.words {
            first = first.min(l.find(w.as_str())?);
        }
        let at = if first == usize::MAX { 0 } else { l[..first].chars().count() };
        let from = at.saturating_sub(LEAD);
        let mut rest = text.chars().skip(from);
        let piece: String = rest.by_ref().take(SHOWN).collect();
        let piece = piece.split_whitespace().collect::<Vec<_>>().join(" ");
        Some(format!("{}{piece}{}", if from > 0 { "…" } else { "" }, if rest.next().is_some() { "…" } else { "" }))
    }
}

/// Found among those still in the chat.
fn live(q: &Query, m: &Message) -> Option<Hit> {
    if m.run.is_some() || m.streaming {
        return None;
    }
    let (kind, text) = match &m.body {
        Body::Text { text } => ("text", Cow::Borrowed(text.as_str())),
        Body::Doc { title, .. } => ("doc", Cow::Borrowed(title.as_str())),
        Body::Tool { name, summary, .. } if q.of(m.seq, &m.from, true) => ("tool", Cow::Owned(format!("{name} {summary}"))),
        _ => return None,
    };
    if !q.of(m.seq, &m.from, kind == "tool") {
        return None;
    }
    Some(Hit { id: m.id.clone(), seq: m.seq, ts: m.ts, from: m.from.clone(), kind, text: q.piece(&text)?, recap: None })
}

/// Found in one line of those put away.
fn stored(q: &Query, line: &str, recap: u64) -> Option<Hit> {
    let m: Line = serde_json::from_str(line).ok()?;
    let (kind, text) = match m.kind.as_ref() {
        "text" => ("text", m.text),
        "doc" => ("doc", m.title),
        "tool" => ("tool", Cow::Owned(format!("{} {}", m.name, m.summary))),
        _ => return None,
    };
    if !q.of(m.seq, &m.from, kind == "tool") {
        return None;
    }
    Some(Hit { id: m.id.into(), seq: m.seq, ts: m.ts, from: m.from.into(), kind, text: q.piece(&text)?, recap: Some(recap) })
}

/// Those of a recap, read through once and not kept: a long one is tens of MB.
fn put_away(q: &Query, r: &RecapRef) -> std::io::Result<Vec<Hit>> {
    let file = std::fs::File::open(recaps::dir(&r.project).join(format!("{}.jsonl.zst", r.id)))?;
    let mut from = std::io::BufReader::with_capacity(1 << 16, zstd::Decoder::new(file)?);
    let (mut line, mut out) = (String::new(), Vec::new());
    loop {
        line.clear();
        if from.read_line(&mut line)? == 0 {
            return Ok(out);
        }
        // Most of it is tool calls and their answers: passed over without being read.
        if q.num.is_some() || q.tools || !line.contains("\"kind\":\"tool\"") {
            out.extend(stored(q, &line, r.id));
        }
    }
}

impl Hub {
    /// Where words are in a chat, in the order they were said. Reads files: not for a task that
    /// others wait for.
    pub fn find(&self, panel: &str, query: &str, who: Option<String>, tools: bool) -> Value {
        let q = Query::new(query, who.clone(), tools);
        let (mut hits, mut n) = (Vec::new(), 0);
        if !q.empty() {
            let (now, refs) = self.with_ws(panel, |ws| (ws.messages.iter().filter_map(|m| live(&q, m)).collect::<Vec<_>>(), ws.recaps.clone()));
            let mut parts = vec![now];
            let mut refs: Vec<_> = refs.into_iter().filter(|r| !r.deleted && q.num.is_none_or(|n| (r.from..=r.to).contains(&n))).collect();
            refs.sort_by_key(|r| std::cmp::Reverse(r.to));
            for r in &refs {
                parts.push(put_away(&q, r).unwrap_or_else(|e| {
                    tracing::warn!(panel, recap = r.id, error = %e, "recap unreadable");
                    vec![]
                }));
            }
            n = parts.iter().map(Vec::len).sum();
            hits = parts.into_iter().rev().flatten().collect();
            hits.drain(..n.saturating_sub(TOLD));
        }
        json!({ "t": "ws_found", "panel": panel, "query": query, "who": who, "tools": tools, "n": n, "hits": hits })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::msg;

    #[test]
    fn what_an_agent_said_last_may_be_an_answer_to_another() {
        let (hub, panel) = (Hub::new(), crate::model::new_id());
        let text = |t: &str| Body::Text { text: t.into() };
        let at = |who: &str, body: Body, ts: u64| {
            let mut m = msg(who, body, false);
            m.ts = ts;
            hub.push_msg(&panel, m).id
        };
        let asked: Body = serde_json::from_value(json!({ "kind": "inquiry", "whom": "b", "text": "看一下", "state": "answered", "answer": "看過了", "ended": 90 })).unwrap();
        let (q, a) = (at("a", asked, 1), at("a", text("好"), 2));
        at("b", text("先說的"), 3);
        at("b", text(" "), 99);
        assert_eq!((hub.latest_reply(&panel, "b"), hub.latest_reply(&panel, "a"), hub.latest_reply(&panel, "c")), (Some(q), Some(a), None));
    }

    #[test]
    fn words_are_found_in_the_chat_and_in_what_was_put_away() {
        let hub = Hub::new();
        let panel = crate::model::new_id();
        let project = format!("find-{panel}");
        let tool = |s: &str| Body::Tool { tool_use_id: "t".into(), name: "Bash".into(), summary: s.into(), detail: String::new(), result: Some("白板".into()), is_error: false, size: None, sub: None, ended: None };
        let text = |t: &str| Body::Text { text: t.into() };
        let mut old = [msg("you", text("舊的 Whiteboard 白板"), false), msg("a", tool("draw 白板"), false)];
        for (i, m) in old.iter_mut().enumerate() {
            m.seq = i as u64 + 1;
        }
        std::fs::create_dir_all(recaps::dir(&project)).unwrap();
        let lines: String = old.iter().map(|m| serde_json::to_string(m).unwrap() + "\n").collect();
        std::fs::write(recaps::dir(&project).join("7.jsonl.zst"), zstd::encode_all(lines.as_bytes(), 0).unwrap()).unwrap();
        hub.with_ws(&panel, |ws| {
            ws.recaps.push(RecapRef { id: 7, project: project.clone(), from: 1, to: 2, title: String::new(), deleted: false });
            ws.next_seq = 3;
        });
        let long = format!("{}\nWHITEBOARD\n  的白板{}", "前".repeat(200), "後".repeat(200));
        let (a, b) = (hub.push_msg(&panel, msg("a", text(&long), false)).seq, hub.push_msg(&panel, msg("a", tool("ls 白板"), false)).seq);
        let find = |q: &str, who: Option<&str>, tools: bool| {
            let v = hub.find(&panel, q, who.map(Into::into), tools);
            let seqs: Vec<u64> = v["hits"].as_array().unwrap().iter().map(|h| h["seq"].as_u64().unwrap()).collect();
            assert_eq!(v["n"], seqs.len());
            (seqs, v)
        };
        let (seqs, v) = find("白板 whiteboard", None, false);
        assert_eq!(seqs, [1, a], "in the order they were said");
        assert_eq!((&v["hits"][0]["recap"], v["hits"][1].get("recap")), (&json!(7), None));
        let shown = v["hits"][1]["text"].as_str().unwrap();
        assert!(shown.starts_with("…前") && shown.contains("前 WHITEBOARD 的白板後") && shown.ends_with("後…"), "{shown}");
        assert_eq!(find("白板", None, true).0, [1, 2, a, b], "with the tool calls, not what they answered");
        assert_eq!(find("白板", Some("you"), true).0, [1]);
        assert_eq!((find("#2", None, false).0, find(&format!("#{a}"), None, false).0), (vec![2], vec![a]));
        assert!(find("沒有這個", None, true).0.is_empty() && find("  ", None, true).0.is_empty());
        for _ in 0..TOLD {
            hub.push_msg(&panel, msg("a", text("白板"), false));
        }
        let v = hub.find(&panel, "白板", None, false);
        assert_eq!((v["n"].as_u64(), v["hits"].as_array().unwrap().len()), (Some(TOLD as u64 + 2), TOLD));
        assert_eq!(v["hits"][0]["seq"], b + 1, "the latest of them");
        let _ = std::fs::remove_dir_all(recaps::dir(&project));
    }

    /// `FIND_IN=<a data folder's workspace file> FIND_RECAPS=<its recaps>`: how long it takes there.
    #[test]
    #[ignore = "measures a chat given to it"]
    fn how_long_it_takes() {
        let dir = std::path::PathBuf::from(std::env::var("FIND_RECAPS").unwrap());
        let rss = || std::fs::read_to_string("/proc/self/status").unwrap().lines().filter(|l| l.starts_with("VmHWM") || l.starts_with("VmRSS")).map(|l| l.split_whitespace().nth(1).unwrap().parse::<u64>().unwrap() / 1024).collect::<Vec<_>>();
        let project = dir.file_name().unwrap().to_string_lossy().to_string();
        std::fs::create_dir_all(recaps::dir("x").parent().unwrap()).unwrap();
        let _ = std::os::unix::fs::symlink(&dir, recaps::dir(&project));
        let hub = Hub::new();
        let panel = crate::model::new_id();
        let ws: crate::workspace::Workspace = serde_json::from_slice(&std::fs::read(std::env::var("FIND_IN").unwrap()).unwrap()).unwrap();
        println!("{} messages, {} recaps", ws.messages.len(), ws.recaps.len());
        hub.with_ws(&panel, |w| *w = ws);
        println!("before: {:?} MB", rss());
        for (q, tools) in [("搜尋", false), ("搜尋", true), ("a", true), ("沒有這個字吧", false), ("#30931", false)] {
            let t = std::time::Instant::now();
            let refs = hub.with_ws(&panel, |ws| ws.messages.iter().filter_map(|m| live(&Query::new(q, None, tools), m)).count());
            let held = t.elapsed();
            let t = std::time::Instant::now();
            let v = hub.find(&panel, q, None, tools);
            println!("{q} {tools}: {} found ({refs} in the chat), {:?}, of it {held:?} with the lock, {} KB, {:?} MB", v["n"], t.elapsed(), v.to_string().len() / 1024, rss());
        }
    }
}
