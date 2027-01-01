//! What a reply is about, in a line its agent ends it with: `<!-- topic: … | summary: … -->`. It is
//! taken off the words and kept with the message; the human never sees it. With it the others are
//! told of a long reply (`index_line`) instead of being handed all of it: they read it with
//! chat_read when they need to.

use super::*;
use crate::workspace::About;

const OPEN: &str = "<!-- topic:";
const CLOSE: &str = "-->";
/// Longer than this without its end, it is no line of ours: shown as it is.
const MAX_LINE: usize = 1200;
const TOPIC: usize = 20;
const SUMMARY: usize = 60;
const NEEDS: usize = 120;
/// A reply up to this long is handed over whole: its entry would be about as long.
const WHOLE: usize = 150;
/// How much of its beginning an entry shows.
const STARTS: usize = 30;

/// Said once before a batch with entries in it.
pub const HOW: &str = "[Recursion] Other agents' longer messages come as an entry: topic, summary and first words, all of which may leave things out. \
Read one whole with chat_read (around = its number, radius = 0) before you answer it, disagree with it or build on it.\n";

/// How many topics besides its own an agent is told of.
const OTHERS: usize = 4;

/// The rule of the group prompt.
pub const RULE: &str = "- End every reply (its last message, after any table or code) with one line of its own: `<!-- topic: … | summary: … | needs: … -->`. The chat takes it off and the \
human never sees it; the other agents are told of your reply by it, and the human's Tasks page is made of it. Topic: what it is about, at most 20 characters; keep the same words while \
the subject is the same, another agent's words too if you go on with what it named: all of one topic is one piece of work there. \
Once something else is being made or asked about, even if it grew out of that, take a new topic. Summary: your conclusion, at most 60 characters; an objection, a risk or something another must do has to be in it. Needs: only if what the human asked for can't go on without their decision, yes or action: \
one short question; with a few answers to pick from, those after it, `[yes / not now]`. Leave it out for offers, next steps you suggest and asking whether it looks right. \
With a to-do list, leave the step that waits for them unticked; after they answer, keep the topic and send the list again, that step ticked only once it is done. \
Only a [PASS] goes without.\n\
- When the human sent you several messages since your last reply, answer each in its own part: a line with only that message's \
number (`#12`), the answer under it, an empty line between parts; the number links to it. Not for a single message.\n\
- Open a reply, or each part, with its conclusion. Other agents' longer messages reach you as an entry (topic, summary, first words): read one whole with \
`chat_read` before you answer it, disagree with it or build on it, and don't take the entry for all it says.\n";

/// Where what may be the closing line begins in the end of a text: from there it isn't shown yet.
fn held_from(buf: &str, at_line_start: bool) -> usize {
    let start = buf.rmatch_indices('<').map(|(i, _)| i).find(|&i| if i == 0 { at_line_start } else { buf[..i].ends_with('\n') });
    let Some(i) = start else { return buf.len() };
    let t = &buf[i..];
    let ours = if t.len() < OPEN.len() { OPEN.starts_with(t) } else { t.starts_with(OPEN) && t.len() <= MAX_LINE && t.find(CLOSE).is_none_or(|e| t[e + CLOSE.len()..].trim().is_empty()) };
    if ours { i } else { buf.len() }
}

/// More of a text being written: what of it is to be shown now. `tail` keeps what isn't yet.
pub fn stream(text: &mut String, tail: &mut String, more: &str) -> String {
    let buf = std::mem::take(tail) + more;
    let at = held_from(&buf, text.is_empty() || text.ends_with('\n'));
    *tail = buf[at..].to_string();
    let shown = buf[..at].to_string();
    text.push_str(&shown);
    shown
}

/// The first `max` characters as one sees them: an emoji made of several is one, never half of it.
fn clip(s: &str, max: usize) -> String {
    use unicode_segmentation::UnicodeSegmentation;
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    match s.grapheme_indices(true).nth(max) {
        Some((end, _)) => s[..end].to_string() + "…",
        None => s,
    }
}

/// A topic as it is kept.
pub fn topic(t: &str) -> String {
    clip(t, TOPIC)
}

/// Whether what is needed is told to be nothing, instead of left out.
fn nothing(needs: &str) -> bool {
    let n = needs.trim().trim_end_matches(['.', '。']).to_lowercase();
    ["", "-", "–", "—", "none", "nothing", "no", "n/a", "無", "没有", "沒有", "不用", "無需", "不需要"].contains(&n.as_str())
}

/// A whole text without its closing line, and what that said. One cut short in it says nothing.
pub fn take(text: &str) -> Option<(&str, Option<About>)> {
    let at = held_from(text, true);
    if at == text.len() || !text[at..].starts_with(OPEN) {
        return None;
    }
    let body = text[..at].trim_end();
    let Some(line) = text[at + OPEN.len()..].trim_end().strip_suffix(CLOSE) else { return Some((body, None)) };
    // Its parts in whatever order they came; a `|` that begins none of them is of the words.
    let mut parts = [String::new(), String::new(), String::new()];
    let mut at = 0;
    for (i, piece) in line.split('|').enumerate() {
        let named = ["topic:", "summary:", "needs:"].iter().enumerate().find_map(|(k, n)| {
            let p = piece.trim_start();
            p.get(..n.len()).filter(|h| h.eq_ignore_ascii_case(n)).map(|_| (k, &p[n.len()..]))
        });
        match named {
            Some((k, words)) => (at, parts[k]) = (k, words.to_string()),
            None if i == 0 => parts[0] = piece.to_string(),
            None => parts[at] += &format!("|{piece}"),
        }
    }
    let [mut topic, mut summary, needs] = parts;
    if let Some(i) = topic.find("summary:").filter(|_| summary.is_empty()) {
        summary = topic[i + "summary:".len()..].to_string();
        topic.truncate(i);
    }
    let topic = topic.trim().trim_end_matches('|');
    let needs = if nothing(&needs) { "" } else { &needs };
    let about = About { topic: clip(topic, TOPIC), summary: clip(&summary, SUMMARY), needs: clip(needs, NEEDS) };
    Some((body, (about != About::default()).then_some(about)))
}

/// A text of a side turn, without its closing line or the beginning of one.
pub fn hide(text: &mut String) {
    let at = held_from(text, true);
    if at < text.len() && text[at..].len() > 1 {
        text.truncate(text[..at].trim_end().len());
    }
}

/// A message written to its end: its closing line kept apart from its words.
pub fn settle(m: &mut Message) {
    let Body::Text { text } = &mut m.body else { return };
    if m.streaming || matches!(m.from.as_str(), "you" | "system") {
        return;
    }
    text.push_str(&std::mem::take(&mut m.tail));
    if let Some((body, about)) = take(text) {
        *text = body.to_string();
        m.about = about.or(m.about.take());
    }
}

/// Another agent's words as `me` is handed them: whole when short, else an entry; true for an entry.
pub fn line(x: &Message, text: &str, by: &str, answers: Option<u64>, names_me: bool) -> (String, bool) {
    let n = text.chars().count();
    let mut head = format!("[#{} @{by}", x.seq);
    if let Some(a) = answers {
        head.push_str(&format!(", replying to #{a}"));
    }
    let me = if names_me { " · names you" } else { "" };
    let cut = if x.cut { " · stopped before it was through" } else { "" };
    // One that was stopped is never handed over as if it were an answer, however short.
    if n <= WHOLE && !x.cut {
        return (format!("{head}{me}]: {text}"), false);
    }
    head.push_str(&format!(" · {n} characters{me}{cut}]"));
    if let Some(a) = x.about.as_ref().filter(|_| !x.cut) {
        for (k, v) in [("Topic", &a.topic), ("Summary", &a.summary)] {
            if !v.is_empty() {
                head.push_str(&format!("\n{k}: {v}"));
            }
        }
    }
    (format!("{head}\nBegins: {}", clip(text, STARTS)), true)
}

impl Hub {
    /// The map of a chat, for its window.
    pub fn map(&self, panel: &str) -> Value {
        let points = self.with_ws(panel, |ws| crate::matters::map(&ws.messages));
        json!({ "t": "ws_map", "panel": panel, "points": points })
    }

    /// With what the human says to an agent: the topics there are, for the one its reply ends with.
    /// The name alone keeps it on it for good: what it began with shows whether it still is that.
    pub(super) fn topics_lately(&self, panel: &str, member: &str) -> String {
        let (own, others) = self.with_ws(panel, |ws| crate::matters::topics(&ws.messages, member));
        let others: Vec<String> = others.iter().take(OTHERS).map(|t| format!("\"{t}\"")).collect();
        let mut said = vec![];
        if let Some((name, seq, began)) = own {
            said.push(format!("Your last reply's topic was \"{name}\", which began with the human's #{seq} \"{}\".", clip(&began, SUMMARY)));
        }
        if !others.is_empty() {
            said.push(format!("{} here lately: {}.", if said.is_empty() { "Topics" } else { "Others" }, others.join(", ")));
        }
        if said.is_empty() {
            return String::new();
        }
        format!("[Recursion] {} If this is the same piece of work as one of them, end your reply with that topic, in the same words; if it is something else, even if it grew out of one, with a new one.\n", said.join(" "))
    }

    /// The human says a matter of a chat (matters.rs) is over, or that it isn't.
    pub fn close_matter(&self, panel: &str, key: &str, over: bool) {
        self.with_ws(panel, |ws| crate::matters::close(&mut ws.closed, key, over, now_ms()));
        self.save_now(panel);
    }

    /// More words of a message being written, kept and shown, but for a closing line.
    pub(super) fn more_text(&self, panel: &str, id: &str, more: &str) {
        let shown = self.with_ws(panel, |ws| match ws.message_mut(id) {
            Some(Message { body: Body::Text { text }, tail, .. }) => stream(text, tail, more),
            _ => String::new(),
        });
        if !shown.is_empty() {
            self.emit(json!({ "t": "ws_delta", "panel": panel, "id": id, "text": shown }));
        }
    }

    /// A turn that was stopped: its last words weren't its answer, unless it had closed them.
    pub(super) fn cut_short(&self, panel: &str, member: &str) {
        if !self.rt(panel, |r| r.stopped.remove(member) && { r.stuck.halted.insert(member.to_string()); true }) {
            return;
        }
        let first = self.rt(panel, |r| r.turn_first.get(member).cloned());
        let last = self.with_ws(panel, |ws| {
            let from = ws.messages.iter().rposition(|m| Some(&m.id) == first.as_ref())?;
            ws.messages[from..].iter().rev().find(|m| m.from == member && matches!(m.body, Body::Text { .. })).map(|m| m.id.clone())
        });
        if let Some(id) = last {
            self.update_msg(panel, &id, |m| {
                m.streaming = false;
                settle(m);
                m.cut = m.about.is_none();
            });
        }
    }

    /// A closing line sent as a message of its own goes to the words before it.
    pub(super) fn lone_about(&self, panel: &str, ids: &[String]) {
        let Some((last, before)) = ids.split_last() else { return };
        let about = self.with_ws(panel, |ws| ws.messages.iter().find(|m| m.id == *last).filter(|m| matches!(&m.body, Body::Text { text } if text.trim().is_empty())).and_then(|m| m.about.clone()));
        if let (Some(about), Some(to)) = (about, before.last()) {
            self.update_msg(panel, to, |m| m.about = Some(about));
            self.remove_msgs(panel, std::slice::from_ref(last));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn streamed(parts: &[&str]) -> (String, String, Vec<String>) {
        let (mut text, mut tail) = (String::new(), String::new());
        let shown = parts.iter().map(|p| stream(&mut text, &mut tail, p)).collect();
        (text, tail, shown)
    }

    #[test]
    fn a_closing_line_is_never_shown_however_it_comes() {
        let all = "結論：可以。\n\n<!-- topic: 索引 | summary: 可以，但 seen 要處理 -->\n";
        let chars: Vec<String> = all.chars().map(String::from).collect();
        let (text, tail, shown) = streamed(&chars.iter().map(String::as_str).collect::<Vec<_>>());
        assert_eq!((text.as_str(), shown.concat().as_str()), ("結論：可以。\n\n", "結論：可以。\n\n"));
        let (body, about) = take(&(text + &tail)).map(|(b, a)| (b.to_string(), a.unwrap())).unwrap();
        assert_eq!((body.as_str(), about.topic.as_str(), about.summary.as_str()), ("結論：可以。", "索引", "可以，但 seen 要處理"));
    }

    #[test]
    fn what_only_looks_like_it_is_shown() {
        // An example in the words, more after it: all of it comes, once.
        let (text, tail, shown) = streamed(&["Write:\n<!-- to", "pic: a | summary: b -->", "\nas the last line.", "\n<b>x</b> <", " y"]);
        assert_eq!(text + &tail, "Write:\n<!-- topic: a | summary: b -->\nas the last line.\n<b>x</b> < y");
        assert_eq!(shown.concat(), "Write:\n<!-- topic: a | summary: b -->\nas the last line.\n<b>x</b> < y");
        assert!(take("```\n<!-- topic: a | summary: b -->\n```").is_none());
        assert!(take("in a line <!-- topic: a | summary: b -->").is_none() && take("a <").is_none() && take("a\n<").is_none());
    }

    #[test]
    fn half_of_it_too_much_of_it_or_cut_short() {
        let about = |s: &str| take(s).unwrap().1;
        assert_eq!(about("x\n<!-- topic: 索引 -->").unwrap(), About { topic: "索引".into(), ..Default::default() });
        assert_eq!(about("x\n<!-- topic: | summary: 好 -->").unwrap(), About { summary: "好".into(), ..Default::default() });
        assert_eq!(about("x\n<!-- topic: 發版 | summary: 好了 | needs: 要發嗎？ [發 / 先不要] -->").unwrap(), About { topic: "發版".into(), summary: "好了".into(), needs: "要發嗎？ [發 / 先不要]".into() });
        let long = about(&format!("x\n<!-- topic: {} | summary: {} -->", "題".repeat(30), "🙂".repeat(90))).unwrap();
        assert_eq!((long.topic.chars().count(), long.summary.chars().count()), (TOPIC + 1, SUMMARY + 1));
        assert_eq!(take("x\n\n<!-- topic: 索引 | summ").unwrap(), ("x", None));
        assert_eq!(take("<!-- topic: | summary: -->").unwrap(), ("", None));
        // What is needed: in any order or letters, and "nothing" is nothing.
        let said = |s: &str| { let a = about(s).unwrap(); (a.topic, a.summary, a.needs) };
        let three = |a: &str, b: &str, c: &str| (a.to_string(), b.to_string(), c.to_string());
        assert_eq!(said("<!-- topic: a | summary: b | c |Needs: 發嗎？ [發 / 等] -->"), three("a", "b | c", "發嗎？ [發 / 等]"));
        assert_eq!(said("<!-- topic: a | needs: x | summary: b -->"), three("a", "b", "x"));
        for none in ["none", "無", "-", "None.", ""] {
            assert_eq!(said(&format!("<!-- topic: a | summary: b | needs: {none} -->")), three("a", "b", ""));
        }
    }

    #[test]
    fn an_emoji_of_several_parts_is_not_cut_in_two() {
        for e in ["👩‍💻", "👍🏽", "🇹🇼", "e\u{301}"] {
            assert_eq!(clip(&format!("{}{e}後面", "字".repeat(STARTS - 1)), STARTS), format!("{}{e}…", "字".repeat(STARTS - 1)));
            assert_eq!(clip(&format!("{}{e}", "字".repeat(STARTS)), STARTS), format!("{}…", "字".repeat(STARTS)));
        }
    }

    fn said(text: &str) -> Message {
        let mut m = msg("a", Body::Text { text: text.into() }, false);
        m.seq = 12;
        settle(&mut m);
        m
    }
    fn told(m: &Message, answers: Option<u64>, me: bool) -> (String, bool) {
        let Body::Text { text } = &m.body else { panic!() };
        line(m, text, "codex", answers, me)
    }

    #[test]
    fn a_short_one_is_whole_a_long_one_is_an_entry() {
        for (me, says) in [(false, ""), (true, " · names you")] {
            assert_eq!(told(&said(&"字".repeat(WHOLE)), None, me), (format!("[#12 @codex{says}]: {}", "字".repeat(WHOLE)), false));
        }
        let m = said(&format!("第一行\n第二🙂{}\n<!-- topic: 索引 | summary: 有風險 -->", "字".repeat(WHOLE)));
        assert_eq!(told(&m, Some(9), true), (format!("[#12 @codex, replying to #9 · 157 characters · names you]\nTopic: 索引\nSummary: 有風險\nBegins: 第一行 第二🙂{}…", "字".repeat(23)), true));
        assert_eq!(told(&said(&"字".repeat(WHOLE + 1)), None, false).0, format!("[#12 @codex · 151 characters]\nBegins: {}…", "字".repeat(STARTS)), "one that says nothing of itself");
        // The trimming of a long batch reads the number.
        let mut batch = vec![told(&m, None, false).0; HISTORY_MSGS + 2];
        assert_eq!(trim_history(&mut batch, false), (2, Some(12), Some(12)));
    }

    #[tokio::test]
    async fn one_that_was_stopped_has_no_summary_and_says_so() {
        let hub = Hub::new();
        let panel = crate::model::new_id();
        let member: Member = serde_json::from_value(json!({"id":"a","alias":"codex","kind":"codex","status":"thinking"})).unwrap();
        hub.with_ws(&panel, |ws| ws.members.push(member));
        let turn = |end: &str, stop: bool| {
            let m = hub.push_msg(&panel, msg("a", Body::Text { text: String::new() }, true));
            hub.more_text(&panel, &m.id, &("好".repeat(WHOLE + 1) + end));
            if stop {
                hub.rt(&panel, |r| r.stopped.insert("a".into()));
            }
            hub.finish_turn(&panel, "a", None);
            hub.with_ws(&panel, |ws| ws.message_mut(&m.id).cloned().unwrap())
        };
        let cut = turn("\n<!-- topic: 修 | summary: 已完", true);
        assert!(cut.cut && cut.about.is_none() && !cut.streaming && cut.tail.is_empty());
        let (line, _) = told(&cut, None, false);
        assert!(line.starts_with(&format!("[#{} @codex · 151 characters · stopped before it was through]\nBegins: 好", cut.seq)), "{line}");
        let mut short = said(&"好".repeat(80));
        short.cut = true;
        assert_eq!(told(&short, None, false), (format!("[#12 @codex · 80 characters · stopped before it was through]\nBegins: {}…", "好".repeat(STARTS)), true));
        assert!(!turn("\n<!-- topic: 修 | summary: 完成 -->", true).cut, "it was through");
        let fine = turn("\n<!-- topic: 修 | summary: 完成 -->", false);
        assert!(!fine.cut && fine.about.unwrap().summary == "完成");
        assert!(!turn("", false).cut);
        // Kept over a restart; an old message has neither.
        let v = serde_json::to_value(&cut).unwrap();
        assert!(v["cut"] == true && v.get("about").is_none() && v.get("tail").is_none());
        let old: Message = serde_json::from_value(json!({"id":"1","ts":1,"from":"a","seq":1,"kind":"text","text":"hi"})).unwrap();
        assert!(!old.cut && old.about.is_none());
    }

    #[tokio::test]
    async fn it_goes_with_a_quote_a_pass_and_as_a_message_of_its_own() {
        let hub = Hub::new();
        let panel = crate::model::new_id();
        let say = |from: &str, t: &str| hub.push_msg(&panel, msg(from, Body::Text { text: t.into() }, false));
        let end = "\n\n<!-- topic: 索引 | summary: 同意 -->";
        let asked = say("you", "Why?");
        let m = say("a", &format!("↩#{} Because.{end}", asked.seq));
        hub.turn_ended(panel.clone(), "a".into(), String::new(), vec![m.id.clone()], "/tmp".into()).await;
        let m = hub.with_ws(&panel, |ws| ws.message_mut(&m.id).cloned().unwrap());
        assert!(matches!(&m.body, Body::Text { text } if text == "Because.") && m.reply_to.is_some() && m.about.is_some());
        let pass = say("a", &format!("[PASS]{end}"));
        hub.turn_ended(panel.clone(), "a".into(), format!("[PASS]{end}"), vec![pass.id.clone()], "/tmp".into()).await;
        assert!(hub.with_ws(&panel, |ws| ws.message_mut(&pass.id).is_none()));
        let (first, alone) = (say("a", "Done."), say("a", end));
        hub.turn_ended(panel.clone(), "a".into(), String::new(), vec![first.id.clone(), alone.id.clone()], "/tmp".into()).await;
        hub.with_ws(&panel, |ws| {
            assert!(ws.message_mut(&alone.id).is_none());
            assert_eq!(ws.message_mut(&first.id).unwrap().about.as_ref().unwrap().summary, "同意");
        });
        // The human's own words are left as they are.
        let mine = say("you", &format!("x{end}"));
        assert!(matches!(&mine.body, Body::Text { text } if text.ends_with("-->")));
    }
}
