//! Keeping a conversation small enough for a local model: every request carries the whole of it,
//! and a long one is slow (the Mac reads it all again), takes the server's memory, and the model
//! follows its instructions less. Two steps, as Claude Code and Codex do:
//! - [`trim`]: before the last few turns, tool output is cut to its first line and the model's
//!   reasoning dropped (they are most of the size, and of no use later);
//! - [`compact`]: past a size, the turns before the last few become a summary written by a call
//!   of its own; the group's first message (who the agent is, how the chat works) stays as it was.
//!
//! The history is handled as JSON, as rig saves it, so it doesn't hang on rig's types.

use crate::web::Llm;
use rig_agent::agent::AgentBuilder;
use rig_core::message::Message;
use rig_core::providers::openai::OpenAIConfig;
use serde_json::{json, Value};

/// Turns kept whole, after [`trim`] and [`compact`].
pub const KEEP_TURNS: usize = 2;
/// Tool output kept, in characters, in the turns before those.
const OLD_TOOL_CHARS: usize = 300;

/// About how many tokens the history takes: a token is about four letters, or one CJK character.
pub fn tokens(history: &[Message]) -> u64 {
    let v = serde_json::to_value(history).unwrap_or_default();
    let mut n = 0u64;
    walk_text(&v, &mut |s| {
        let (mut ascii, mut wide) = (0u64, 0u64);
        for c in s.chars() {
            if c.is_ascii() {
                ascii += 1;
            } else {
                wide += 1;
            }
        }
        n += ascii.div_ceil(4) + wide;
    });
    n
}

fn walk_text(v: &Value, f: &mut impl FnMut(&str)) {
    match v {
        Value::String(s) => f(s),
        Value::Array(a) => a.iter().for_each(|x| walk_text(x, f)),
        Value::Object(o) => o.iter().filter(|(k, _)| !matches!(k.as_str(), "native" | "id" | "call" | "fingerprint")).for_each(|(_, x)| walk_text(x, f)),
        _ => {}
    }
}

/// Where each turn starts: a message from the person (text), not a tool's answer.
fn turn_starts(msgs: &[Value]) -> Vec<usize> {
    msgs.iter()
        .enumerate()
        .filter(|(_, m)| m["role"] == "user" && m["content"].as_array().is_some_and(|c| c.iter().any(|x| x["type"] == "text")))
        .map(|(i, _)| i)
        .collect()
}

/// Cuts tool output and drops reasoning before the last `keep` turns. Returns whether it changed anything.
pub fn trim(history: &mut Vec<Message>, keep: usize) -> bool {
    let Ok(Value::Array(mut msgs)) = serde_json::to_value(&*history) else { return false };
    let starts = turn_starts(&msgs);
    let Some(&until) = starts.len().checked_sub(keep).and_then(|i| starts.get(i)) else { return false };
    let mut changed = false;
    for m in &mut msgs[..until] {
        let Some(items) = m["content"].as_array_mut() else { continue };
        // Reasoning goes, unless it is all there is.
        if items.len() > 1 && items.iter().any(|x| x["type"] == "reasoning") {
            items.retain(|x| x["type"] != "reasoning");
            changed = true;
        }
        for item in items.iter_mut().filter(|x| x["type"] == "toolresult") {
            for part in item["content"].as_array_mut().into_iter().flatten() {
                let Some(text) = part["text"].as_str() else { continue };
                let n = text.chars().count();
                // Cut once only: the same bytes every turn keep the server's cache.
                if n > OLD_TOOL_CHARS + 80 && !text.contains("[older tool output cut:") {
                    let head: String = text.chars().take(OLD_TOOL_CHARS).collect();
                    part["text"] = json!(format!("{head}\n… [older tool output cut: {n} characters in all; run the tool again if you need it]"));
                    changed = true;
                }
            }
        }
    }
    if changed {
        if let Ok(h) = serde_json::from_value(Value::Array(msgs)) {
            *history = h;
        }
    }
    changed
}

/// The turns before the last `keep` as a summary; the group's first message stays. None when
/// there is too little to compact.
pub async fn compact(llm: &Llm, history: &[Message], keep: usize) -> Result<Option<Vec<Message>>, String> {
    let Ok(Value::Array(msgs)) = serde_json::to_value(history) else { return Ok(None) };
    let starts = turn_starts(&msgs);
    // The first turn's first message is the group prompt: kept as it is.
    let Some(&until) = starts.len().checked_sub(keep).and_then(|i| starts.get(i)) else { return Ok(None) };
    if until <= 1 {
        return Ok(None);
    }
    let old = &msgs[1..until];
    let summary = summarize(llm, &transcript(old)).await?;
    let mut out = vec![msgs[0].clone()];
    out.push(json!({ "role": "user", "content": [{ "type": "text", "text": format!("[Summary of the earlier conversation, compacted]\n{summary}") }] }));
    out.push(json!({ "role": "assistant", "content": [{ "type": "text", "text": "Noted: I have the summary of our earlier conversation." }] }));
    out.extend(msgs[until..].iter().cloned());
    serde_json::from_value(Value::Array(out)).map(Some).map_err(|e| e.to_string())
}

/// The messages as plain text for the summarizer: who said what, the tools called and the start of what they gave.
fn transcript(msgs: &[Value]) -> String {
    let mut t = String::new();
    for m in msgs {
        let who = if m["role"] == "assistant" { "Agent" } else { "Chat" };
        for x in m["content"].as_array().into_iter().flatten() {
            match x["type"].as_str() {
                Some("text") => t.push_str(&format!("{who}: {}\n", x["text"].as_str().unwrap_or(""))),
                Some("toolcall") => t.push_str(&format!("Agent called {}({})\n", x["function"]["name"].as_str().unwrap_or("?"), x["function"]["arguments"])),
                Some("toolresult") => {
                    let body: String = x["content"].as_array().into_iter().flatten().filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join("\n");
                    t.push_str(&format!("Tool result: {}\n", body.chars().take(600).collect::<String>()));
                }
                _ => {}
            }
        }
    }
    t
}

async fn summarize(llm: &Llm, transcript: &str) -> Result<String, String> {
    let client = OpenAIConfig::new(if llm.key.is_empty() { "none".to_string() } else { llm.key.clone() }).with_base_url(llm.base.clone()).client();
    let agent = AgentBuilder::new(client.chat(llm.model.clone())).build();
    let prompt = format!(
        "Below is the earlier part of a group chat in which you are the agent. Write a summary for yourself to carry on from.\n---\n{transcript}\n---\n\n\
Write the summary:\n\
- What the person asked for, and what was decided or done (files changed, commands run and their outcome).\n\
- Facts found that are still needed, with their sources (file paths, URLs).\n\
- What is still open or was promised.\n\
Only what the conversation says; no new facts. Keep names, paths, numbers and URLs exact. At most 400 words, in the conversation's language."
    );
    agent.prompt(prompt).await.map(|r| r.output()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(v: Value) -> Vec<Message> {
        serde_json::from_value(v).unwrap()
    }

    fn sample() -> Vec<Message> {
        let big = "x".repeat(5000);
        h(json!([
            { "role": "user", "content": [{ "type": "text", "text": "You are @local." }] },
            { "role": "assistant", "content": [{ "type": "reasoning", "text": "thinking a lot" }, { "type": "toolcall", "id": { "provider": "c1" }, "function": { "name": "read", "arguments": { "path": "a" } } }] },
            { "role": "user", "content": [{ "type": "toolresult", "call": { "provider": "c1" }, "name": "read", "content": [{ "type": "text", "text": big }] }] },
            { "role": "assistant", "content": [{ "type": "text", "text": "done 1" }] },
            { "role": "user", "content": [{ "type": "text", "text": "second" }] },
            { "role": "assistant", "content": [{ "type": "text", "text": "done 2" }] },
            { "role": "user", "content": [{ "type": "text", "text": "third" }] },
            { "role": "assistant", "content": [{ "type": "text", "text": "done 3" }] },
        ]))
    }

    #[test]
    fn old_tool_output_and_reasoning_are_cut() {
        let mut hist = sample();
        let before = tokens(&hist);
        assert!(trim(&mut hist, 2));
        let v = serde_json::to_value(&hist).unwrap();
        let text = v[2]["content"][0]["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("older tool output cut: 5000 characters"), "{text}");
        assert_eq!(v[1]["content"].as_array().unwrap().len(), 1, "reasoning dropped, the call kept");
        assert!(tokens(&hist) < before / 5);
        assert!(!trim(&mut hist, 2), "nothing more to cut");
    }

    #[test]
    fn the_last_turns_stay_whole() {
        let mut hist = sample();
        trim(&mut hist, 3);
        let v = serde_json::to_value(&hist).unwrap();
        assert!(v[2]["content"][0]["content"][0]["text"].as_str().unwrap().len() == 5000);
    }

    #[test]
    fn a_transcript_says_who_did_what() {
        let v = serde_json::to_value(sample()).unwrap();
        let t = transcript(&v.as_array().unwrap()[1..4]);
        assert!(t.contains("Agent called read({\"path\":\"a\"})"), "{t}");
        assert!(t.contains("Tool result: xxx") && t.contains("Agent: done 1"), "{t}");
    }

    #[test]
    fn tokens_count_cjk_as_one_each() {
        let hist = h(json!([{ "role": "user", "content": [{ "type": "text", "text": "台股abcd" }] }]));
        assert!(tokens(&hist) >= 3);
    }
}
