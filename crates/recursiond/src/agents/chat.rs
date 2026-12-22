//! The `chat_read` MCP tool: an agent reads this chat's messages again, by number, around one,
//! the latest, or by who wrote them or a word in them. What a turn left out (a long history, an
//! agent joining late) is still there to look up, without being handed all of it every time.

use super::Hub;
use crate::workspace::{Body, Message};
use serde_json::{json, Value};

/// The most messages one call returns.
const MAX_MSGS: usize = 100;
/// A message's text is cut here, unless it is the only one asked for.
const MAX_TEXT: usize = 2000;
/// The most characters one call returns, all messages together (characters, not bytes: Chinese
/// would otherwise stop at a third of it).
const MAX_TOTAL: usize = 60_000;
/// `around` reads this many on each side unless told otherwise.
const RADIUS: u64 = 10;

pub fn tools() -> Value {
    json!([{
        "name": "chat_read",
        "description": "Read this chat's messages again, as you were handed them: by number (`from`/`to`), around one (`around`, \
with `radius` on each side; radius 0 reads that one whole), or the latest (`last`). Narrow with `who` (an @alias, or \"human\") \
and `query` (words in it). With nothing given: the latest 30. Tool calls come as one line each; a long message is cut, read it \
alone with around=N, radius=0. Use it when a turn says earlier messages were omitted, or to find what was said before.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "from": { "type": "integer", "description": "First message number" },
                "to": { "type": "integer", "description": "Last message number (default: from + 99)" },
                "around": { "type": "integer", "description": "A message number to read around" },
                "radius": { "type": "integer", "description": "With `around`: how many on each side (default 10)" },
                "last": { "type": "integer", "description": "The latest N messages" },
                "who": { "type": "string", "description": "Only this author: @alias, or \"human\"" },
                "query": { "type": "string", "description": "Only messages containing these words (any case)" },
                "chat": { "type": "string", "description": "An agent of a workflow run: another chat (id) its run may read, instead of this one" },
                "chats": { "type": "boolean", "description": "An agent of a workflow run: list the other chats its run may read (id, name, project)" },
                "recaps": { "type": "boolean", "description": "The recaps (summaries of messages put away) of this chat, or of `chat`, instead of messages" },
                "why": { "type": "string", "description": "What you are looking for, in a few words: shown to the human on the call" }
            }
        }
    }])
}

impl Hub {
    /// The `chat_read` MCP tool.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn chat_tool(&self, panel: &str, args: &Value) -> Result<String, String> {
        self.chat_read_seen(panel, args).map(|(text, _)| text)
    }

    /// `chat_read`, and the numbers of the messages it gave back whole or in part.
    pub fn chat_read_seen(&self, panel: &str, args: &Value) -> Result<(String, Vec<u64>), String> {
        let (live, names, put_away) = self.with_ws(panel, |ws| (ws.messages.clone(), ws.names(), ws.recaps.last().map(|r| r.to)));
        let num = |k: &str| args[k].as_u64();
        // Messages put away in recaps read as before, from their files, when the call may reach
        // them: `Some(range)` to read them (`None`: all of them).
        let reach: Option<Option<(u64, u64)>> = match put_away {
            None => None,
            Some(_) if args["query"].is_string() || args["who"].is_string() => Some(None),
            Some(end) => {
                if let Some(at) = num("around") {
                    let r = num("radius").unwrap_or(RADIUS);
                    (at.saturating_sub(r) <= end).then_some(Some((at.saturating_sub(r), at.saturating_add(r))))
                } else if let Some(from) = num("from") {
                    (from <= end).then_some(Some((from, num("to").unwrap_or(from.saturating_add(MAX_MSGS as u64 - 1)))))
                } else {
                    (num("last").unwrap_or(30) as usize > live.len()).then_some(None)
                }
            }
        };
        let msgs = match reach {
            Some(range) => {
                let mut all = self.recap_messages(panel, range);
                all.extend(live);
                all
            }
            None => live,
        };
        let who = args["who"].as_str().map(|w| w.trim().trim_start_matches('@').to_lowercase()).filter(|w| !w.is_empty());
        let query = args["query"].as_str().map(|q| q.trim().to_lowercase()).filter(|q| !q.is_empty());
        let by = |m: &Message| match who.as_deref() {
            None => true,
            Some("human" | "you") => m.from == "you",
            Some(w) => names.get(&m.from).is_some_and(|a| a.to_lowercase() == w),
        };
        let has = |m: &Message| query.as_ref().is_none_or(|q| searchable(m).to_lowercase().contains(q));
        let picked: Vec<&Message> = msgs.iter().filter(|m| !m.streaming && !matches!(m.body, Body::Think { .. }) && by(m) && has(m)).collect();

        // The range: by number, around one, or the latest.
        let (mut shown, more): (Vec<&Message>, Option<String>) = if let Some(at) = num("around") {
            let r = num("radius").unwrap_or(RADIUS);
            let all: Vec<&Message> = picked.into_iter().filter(|m| m.seq.saturating_add(r) >= at && m.seq <= at.saturating_add(r)).collect();
            let more = (all.len() > MAX_MSGS).then(|| format!("(more up to #{}: continue with from={})", at.saturating_add(r), all[MAX_MSGS].seq));
            (all.into_iter().take(MAX_MSGS).collect(), more)
        } else if let Some(from) = num("from") {
            let to = num("to").unwrap_or(from.saturating_add(MAX_MSGS as u64 - 1));
            let all: Vec<&Message> = picked.into_iter().filter(|m| m.seq >= from && m.seq <= to).collect();
            let more = (all.len() > MAX_MSGS).then(|| format!("(more up to #{to}: continue with from={})", all[MAX_MSGS].seq));
            (all.into_iter().take(MAX_MSGS).collect(), more)
        } else {
            let n = num("last").unwrap_or(30) as usize;
            let start = picked.len().saturating_sub(n.min(MAX_MSGS));
            (picked[start..].to_vec(), None)
        };
        shown.truncate(MAX_MSGS);
        if shown.is_empty() {
            return Ok(("No messages match.".into(), Vec::new()));
        }
        let mut seen = Vec::new();
        let whole = shown.len() == 1;
        let mut out = String::new();
        let mut used = 0;
        for (i, m) in shown.iter().enumerate() {
            let line = describe(m, &names, whole);
            let n = line.chars().count();
            if used + n > MAX_TOTAL {
                if i > 0 {
                    out.push_str(&format!("(stopped at #{}: too much for one call; continue with from={})\n", m.seq, m.seq));
                    return Ok((out, seen));
                }
                // One message bigger than a call: as much of it as fits, never nothing.
                let kept: String = line.chars().take(MAX_TOTAL).collect();
                out.push_str(&format!("{kept}… ({} more characters not shown)\n", n - MAX_TOTAL));
                used = MAX_TOTAL;
                continue;
            }
            used += n;
            seen.push(m.seq);
            out.push_str(&line);
            out.push('\n');
        }
        if let Some(more) = more {
            out.push_str(&more);
        }
        Ok((out.trim_end().to_string(), seen))
    }
}

/// What a query looks in: the words of a message, a tool call's summary, a document's title.
fn searchable(m: &Message) -> String {
    match &m.body {
        Body::Text { text } | Body::System { text } | Body::Error { text } => text.clone(),
        Body::Tool { name, summary, .. } => format!("{name} {summary}"),
        Body::Doc { title, .. } => title.clone(),
        _ => String::new(),
    }
}

/// One message as the tool returns it: `#12 @who: …`, a tool call on one line.
pub(super) fn describe(m: &Message, names: &std::collections::HashMap<String, String>, whole: bool) -> String {
    let who = if m.from == "you" { "human".to_string() } else { format!("@{}", names.get(&m.from).cloned().unwrap_or_else(|| "agent".into())) };
    let cut = |t: &str| {
        let n = t.chars().count();
        if whole || n <= MAX_TEXT {
            t.to_string()
        } else {
            format!("{}… ({} more characters: read it alone with around={}, radius=0)", t.chars().take(MAX_TEXT).collect::<String>(), n - MAX_TEXT, m.seq)
        }
    };
    let one = |t: &str| {
        let line = t.lines().next().unwrap_or("").trim();
        if line.chars().count() > 120 { format!("{}…", line.chars().take(120).collect::<String>()) } else { line.to_string() }
    };
    match &m.body {
        Body::Text { text } => {
            let to = if m.from == "you" && !m.to.is_empty() { format!(" → {}", m.to.iter().map(|t| format!("@{}", names.get(t).cloned().unwrap_or_default())).collect::<Vec<_>>().join(" ")) } else { String::new() };
            format!("#{} {who}{to}: {}", m.seq, cut(text))
        }
        Body::Tool { name, summary, result, is_error, .. } => {
            let res = result.as_deref().map(|r| format!(" → {}{}", if *is_error { "error: " } else { "" }, one(r))).unwrap_or_default();
            format!("#{} {who} [tool] {name} {}{res}", m.seq, one(summary))
        }
        Body::Doc { doc, title, updated } => format!("#{} {who} [document{}] \"{title}\" (id {doc})", m.seq, if *updated { " updated" } else { "" }),
        Body::System { text } => format!("#{} [system] {}", m.seq, one(text)),
        Body::Error { text } => format!("#{} {who} [error] {}", m.seq, one(text)),
        Body::Poll { .. } | Body::PollClosed { .. } => format!("#{} [poll]", m.seq),
        Body::Knowledge { change } => format!("#{} {}", m.seq, change.for_agent()),
        _ => format!("#{} {who} [other]", m.seq),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::msg;

    #[test]
    fn reads_by_number_around_latest_and_by_who_or_words() {
        let hub = Hub::new();
        let panel = crate::model::new_id();
        let member: crate::workspace::Member = serde_json::from_value(json!({"id":"a","alias":"claude","kind":"claude"})).unwrap();
        hub.with_ws(&panel, |ws| ws.members.push(member));
        for i in 1..=40 {
            let from = if i % 2 == 0 { "a" } else { "you" };
            hub.push_msg(&panel, msg(from, Body::Text { text: format!("message {i}") }, false));
        }
        hub.push_msg(&panel, msg("a", Body::Tool { ended: None, tool_use_id: "t".into(), name: "Bash".into(), summary: "cargo test".into(), detail: String::new(), result: Some("ok\nlots more".into()), is_error: false, size: None, sub: None }, false));
        hub.push_msg(&panel, msg("a", Body::Text { text: "x".repeat(3000) }, false));

        let read = |a: Value| hub.chat_tool(&panel, &a).unwrap();
        let r = read(json!({"from": 3, "to": 5}));
        assert_eq!(r, "#3 human: message 3\n#4 @claude: message 4\n#5 human: message 5");
        assert_eq!(read(json!({"around": 10, "radius": 1})).lines().count(), 3);
        assert!(read(json!({"last": 2})).starts_with("#41 @claude [tool] Bash cargo test → ok"), "a tool call on one line");
        let long = read(json!({"last": 1, "who": "@claude", "query": "xxx"}));
        assert_eq!(long.len(), "#42 @claude: ".len() + 3000, "the only one asked for comes whole");
        assert!(read(json!({"last": 3})).contains("(1000 more characters: read it alone with around=42, radius=0)"));
        assert_eq!(read(json!({"who": "human", "query": "message 1"})).lines().count(), 6, "1, 11, 13, 15, 17, 19");
        assert_eq!(read(json!({"query": "nothing like it"})), "No messages match.");
        let page = read(json!({"from": 1, "to": 500}));
        assert_eq!(page.lines().count(), 42, "everything there is, up to 100");
        assert_eq!(read(json!({"around": u64::MAX, "radius": u64::MAX})).lines().count(), 42, "huge numbers don't overflow");
        assert_eq!(read(json!({"from": u64::MAX})), "No messages match.");

        // One message bigger than a whole call still comes, cut; Chinese counts by characters.
        let big = hub.push_msg(&panel, msg("you", Body::Text { text: "字".repeat(MAX_TOTAL + 500) }, false));
        let r = read(json!({"around": big.seq, "radius": 0}));
        assert!(r.starts_with(&format!("#{} human: 字", big.seq)) && r.ends_with("more characters not shown)"), "{}", &r[..80]);
        let zh: Vec<_> = (0..30).map(|_| hub.push_msg(&panel, msg("a", Body::Text { text: "長".repeat(1900) }, false)).seq).collect();
        assert_eq!(read(json!({"from": zh[0]})).lines().count(), 30, "30 × 1,900 characters fit in 60,000 characters");
    }
}
