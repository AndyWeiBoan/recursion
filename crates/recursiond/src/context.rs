//! What an agent has in its context now, as text, for the window to show: the system prompt, its
//! tools, what was sent to it with what the human doesn't see, the skills taken in, and what it
//! did. Read from the log its CLI keeps of the conversation, from the last compaction on.
//!
//! A log may be half a gigabyte, so it is looked through from its end, never read whole.

use crate::i18n::tr;
use crate::workspace::AgentKind;
use serde::Serialize;
use serde_json::Value;
use std::collections::HashSet;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// The most of one text in a piece: a longer one goes on in the next.
const PIECE: usize = 3000;
/// About how much text goes to the window at a time.
const PAGE: usize = 60_000;
/// How far before the last compaction the system prompt is looked for.
const BACK: u64 = 64 << 20;
/// The longest line read, and the most text kept of one context: far more than any model takes,
/// so only a broken log comes to it.
const LINE: u64 = 64 << 20;
const MOST: usize = 24 << 20;
/// The most read of the logs a Codex thread goes on from.
const CHAIN: u64 = 512 << 20;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Piece {
    /// system, tools, skills, hidden, sent, said, thought, call, result or summary; empty: the
    /// last one goes on.
    k: &'static str,
    /// Which tool, or what kind of hidden message.
    n: String,
    t: String,
}

pub struct Context {
    /// Another one: compacted, or begun again since, so what was read before doesn't count.
    mark: String,
    pieces: Vec<Piece>,
}

#[derive(Default)]
struct Out(Vec<Piece>, usize);

impl Out {
    fn put(&mut self, k: &'static str, n: &str, text: &str) {
        let mut rest = text.trim_matches('\n');
        if rest.trim().is_empty() || self.1 > MOST {
            return;
        }
        self.1 += rest.len();
        let (mut k, mut n) = (k, n);
        while !rest.is_empty() {
            let mut end = rest.len().min(PIECE);
            while !rest.is_char_boundary(end) {
                end -= 1;
            }
            // At the end of a line, if there is one not too far back.
            let (at, skip) = match rest[..end].rfind('\n').filter(|i| end < rest.len() && *i > PIECE / 2) {
                Some(i) => (i, 1),
                None => (end, 0),
            };
            self.0.push(Piece { k, n: n.into(), t: rest[..at].into() });
            rest = &rest[at + skip..];
            (k, n) = ("", "");
        }
    }
}

/// Where `needle` is last in the file, before `end` and not before `from`.
fn rfind(f: &mut File, needle: &str, from: u64, end: u64) -> std::io::Result<Option<u64>> {
    const BLOCK: u64 = 4 << 20;
    let finder = memchr::memmem::FinderRev::new(needle.as_bytes());
    let over = needle.len() as u64 - 1;
    let mut hi = end;
    let mut buf = Vec::new();
    while hi > from {
        let lo = hi.saturating_sub(BLOCK).max(from);
        let to = (hi + over).min(end);
        buf.resize((to - lo) as usize, 0);
        f.seek(SeekFrom::Start(lo))?;
        f.read_exact(&mut buf)?;
        if let Some(i) = finder.rfind(&buf) {
            return Ok(Some(lo + i as u64));
        }
        hi = lo;
    }
    Ok(None)
}

/// The last line with `needle` in it that `is` what is looked for: where it starts, and the line.
fn last_line(f: &mut File, needle: &str, from: u64, end: u64, is: impl Fn(&Value) -> bool) -> std::io::Result<Option<(u64, Value)>> {
    let mut hi = end;
    while let Some(at) = rfind(f, needle, from, hi)? {
        let start = rfind(f, "\n", 0, at)?.map_or(0, |i| i + 1);
        let mut one = None;
        lines(f, start, end, |v| {
            one = Some(v);
            false
        })?;
        if let Some(v) = one.filter(|_| at - start < LINE).filter(&is) {
            return Ok(Some((start, v)));
        }
        hi = start;
    }
    Ok(None)
}

/// Each line of a part of the file, one at a time, until `each` has enough; one still being
/// written is left out, and one too long to be a message.
fn lines(f: &mut File, from: u64, end: u64, mut each: impl FnMut(Value) -> bool) -> std::io::Result<()> {
    f.seek(SeekFrom::Start(from))?;
    let mut r = BufReader::new(f.take(end.saturating_sub(from)));
    let mut line = Vec::new();
    loop {
        line.clear();
        if (&mut r).take(LINE).read_until(b'\n', &mut line)? == 0 {
            return Ok(());
        }
        if line.len() as u64 == LINE && line.last() != Some(&b'\n') {
            // The rest of it, without keeping it.
            loop {
                line.clear();
                if (&mut r).take(1 << 20).read_until(b'\n', &mut line)? == 0 || line.last() == Some(&b'\n') {
                    break;
                }
            }
            continue;
        }
        if let Ok(v) = serde_json::from_slice(&line) {
            if !each(v) {
                return Ok(());
            }
        }
    }
}

/// A message's text, its pictures named.
fn text_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => {
            let one = |b: &Value| match b["type"].as_str().unwrap_or_default() {
                "image" | "input_image" => Some(tr!("context.picture").to_string()),
                "tool_reference" => b["tool_name"].as_str().map(str::to_string),
                _ => b["text"].as_str().or(b["content"].as_str()).map(str::to_string),
            };
            a.iter().filter_map(one).collect::<Vec<_>>().join("\n")
        }
        _ => String::new(),
    }
}

/// What a tool was asked: a command as it is, anything else as JSON with its lines apart.
fn asked(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Object(o) if o.len() <= 3 && o.get("command").is_some_and(Value::is_string) => o["command"].as_str().unwrap_or_default().into(),
        _ => serde_json::to_string_pretty(v).unwrap_or_default(),
    }
}

fn tool(v: &Value, out: &mut String) {
    for t in v["tools"].as_array().into_iter().flatten() {
        tool(t, out);
    }
    let Some(name) = v["name"].as_str().filter(|_| !v["tools"].is_array()) else { return };
    out.push_str(&format!("{name}\n{}\n", v["description"].as_str().unwrap_or_default().trim()));
    if let Some(s) = ["input_schema", "parameters", "inputSchema"].iter().map(|k| &v[*k]).find(|s| s.is_object()) {
        out.push_str(&format!("{s}\n"));
    }
    out.push('\n');
}

fn claude_line(v: &Value, out: &mut Out) {
    if v["isSidechain"] == true || v["isApiErrorMessage"] == true {
        return;
    }
    let content = &v["message"]["content"];
    match v["type"].as_str().unwrap_or_default() {
        "attachment" => {
            let a = &v["attachment"];
            let kind = a["type"].as_str().unwrap_or_default();
            let sent: Vec<String> = v["rendered"].as_array().into_iter().flatten().map(|r| text_of(&r["content"])).collect();
            let k = if kind.contains("skill") { "skills" } else { "hidden" };
            out.put(k, kind, &sent.join("\n"));
        }
        "user" => {
            let summary = v["isCompactSummary"] == true;
            if v["isVisibleInTranscriptOnly"] == true && !summary {
                return;
            }
            let k = |t: &str| match () {
                _ if summary => "summary",
                _ if t.starts_with("Base directory for this skill") => "skills",
                _ if v["isMeta"] == true => "hidden",
                _ => "sent",
            };
            if let Some(t) = content.as_str() {
                return out.put(k(t), "", t);
            }
            for b in content.as_array().into_iter().flatten() {
                match b["type"].as_str().unwrap_or_default() {
                    "tool_result" => out.put("result", "", &text_of(&b["content"])),
                    _ => {
                        let t = text_of(&Value::Array(vec![b.clone()]));
                        out.put(k(&t), "", &t);
                    }
                }
            }
        }
        "assistant" => {
            for b in content.as_array().into_iter().flatten() {
                match b["type"].as_str().unwrap_or_default() {
                    "text" => out.put("said", "", b["text"].as_str().unwrap_or_default()),
                    "thinking" => out.put("thought", "", b["thinking"].as_str().filter(|t| !t.trim().is_empty()).unwrap_or(&tr!("context.sealed"))),
                    "redacted_thinking" => out.put("thought", "", &tr!("context.sealed")),
                    "tool_use" => out.put("call", b["name"].as_str().unwrap_or_default(), &asked(&b["input"])),
                    _ => {}
                }
            }
        }
        _ => {}
    }
}

fn claude(path: &Path, end: u64) -> std::io::Result<Context> {
    let mut f = File::open(path)?;
    let cut = last_line(&mut f, "\"subtype\":\"compact_boundary\"", 0, end, |v| v["type"] == "system" && v["subtype"] == "compact_boundary" && v["isSidechain"] != true)?;
    let from = cut.as_ref().map_or(0, |c| c.0);
    let back = from.saturating_sub(BACK);
    let mut out = Out::default();

    // As it went out with the last request, or as the CLI noted it.
    let shape = last_line(&mut f, "\"type\":\"api-request-shape\"", back, end, |v| v["type"] == "api-request-shape" && v["shape"]["tools"].as_array().is_some_and(|t| !t.is_empty()))?;
    let mut system = shape.as_ref().map(|s| text_of(&s.1["shape"]["system"])).unwrap_or_default();
    if system.is_empty() {
        let snap = last_line(&mut f, "\"type\":\"prompt_snapshot\"", back, end, |v| v["attachment"]["type"] == "prompt_snapshot")?;
        let parts = snap.as_ref().and_then(|s| s.1["attachment"]["systemPrompt"].as_array()).cloned().unwrap_or_default();
        system = parts.iter().filter_map(Value::as_str).filter(|p| *p != "__SYSTEM_PROMPT_DYNAMIC_BOUNDARY__").collect::<Vec<_>>().join("\n\n");
    }
    out.put("system", "", if system.is_empty() { tr!("context.noSystem") } else { system }.as_ref());
    let mut tools = String::new();
    shape.iter().for_each(|s| tool(&s.1["shape"], &mut tools));
    out.put("tools", "", &tools);
    let mark = mark(path, from, &out);

    // A few messages from before a compaction stay as they were, after its summary.
    let kept: Vec<String> = cut.iter().flat_map(|c| c.1["compactMetadata"]["preservedMessages"]["uuids"].as_array().into_iter().flatten()).filter_map(|u| u.as_str().map(str::to_string)).collect();
    let mut before = Vec::new();
    let mut seen = HashSet::new();
    // (From the first of them that is near enough; they come one after the other.)
    for first in &kept {
        let Some((at, _)) = last_line(&mut f, &format!("\"uuid\":\"{first}\""), back, from, |v| v["uuid"] == first.as_str())? else { continue };
        let ids: HashSet<&str> = kept.iter().map(String::as_str).collect();
        lines(&mut f, at, from, |v| {
            if v["uuid"].as_str().is_some_and(|u| ids.contains(u) && seen.insert(u.to_string())) {
                before.push(v);
            }
            true
        })?;
        break;
    }
    lines(&mut f, from, end, |v| {
        if v["uuid"].as_str().is_some_and(|u| !seen.insert(u.to_string())) {
            return true;
        }
        claude_line(&v, &mut out);
        if v["isCompactSummary"] == true {
            before.drain(..).for_each(|b| claude_line(&b, &mut out));
        }
        true
    })?;
    Ok(Context { mark, pieces: out.0 })
}

/// Which conversation it is, and what was there from its start: another one means it is to be read anew.
fn mark(path: &Path, from: u64, out: &Out) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (path, from).hash(&mut h);
    out.0.iter().for_each(|p| p.t.hash(&mut h));
    format!("{:x}", h.finish())
}

fn codex_item(p: &Value, out: &mut Out) {
    match p["type"].as_str().unwrap_or_default() {
        "message" => {
            let parts: Vec<Value> = match &p["content"] {
                Value::Array(a) => a.clone(),
                other => vec![serde_json::json!({ "text": other })],
            };
            for b in parts {
                let t = text_of(&Value::Array(vec![b]));
                let k = match p["role"].as_str().unwrap_or_default() {
                    "assistant" => "said",
                    "system" => "system",
                    "developer" if t.starts_with("You are ") => "system",
                    _ if t.starts_with("<skill") => "skills",
                    "developer" => "hidden",
                    _ if t.starts_with("<image") || t.starts_with("</image") => "sent",
                    _ if t.starts_with('<') || t.starts_with("# AGENTS.md") => "hidden",
                    _ => "sent",
                };
                out.put(k, if t.starts_with("<skills_instructions") { "skill_listing" } else { "" }, &t);
            }
        }
        "additional_tools" => {
            let mut tools = String::new();
            tool(p, &mut tools);
            out.put("tools", "", &tools);
        }
        "reasoning" => {
            let t = text_of(&p["summary"]);
            out.put("thought", "", if t.trim().is_empty() { tr!("context.sealed") } else { t }.as_ref());
        }
        "function_call" => {
            let args = p["arguments"].as_str().unwrap_or_default();
            out.put("call", p["name"].as_str().unwrap_or_default(), &serde_json::from_str::<Value>(args).map_or(args.into(), |v| asked(&v)));
        }
        "custom_tool_call" => out.put("call", p["name"].as_str().unwrap_or_default(), &asked(&p["input"])),
        "local_shell_call" | "web_search_call" => out.put("call", p["type"].as_str().unwrap_or_default(), &asked(&p["action"])),
        "function_call_output" | "custom_tool_call_output" => {
            let o = &p["output"];
            out.put("result", "", &if o.is_object() { text_of(&o["content"]) } else { text_of(o) });
        }
        "compaction" | "compaction_summary" | "context_compaction" => out.put("summary", "", &tr!("context.sealed")),
        _ => {}
    }
}

/// The logs of a thread, one going on where another was left: the latest is asked for by the
/// thread's id, one before it by its own.
fn codex_log(all: &[PathBuf], id: &str, own: bool) -> Option<PathBuf> {
    let named = |p: &&PathBuf| p.file_stem().and_then(|n| n.to_str()).is_some_and(|n| if own { n.strip_suffix(id).is_some_and(|r| r.ends_with(['-', '_'])) } else { n.contains(id) });
    if id.is_empty() {
        return None;
    }
    all.iter().filter(named).max_by_key(|p| p.metadata().and_then(|m| m.modified()).ok()).cloned()
}

fn codex(path: &Path, end: u64, all: &[PathBuf]) -> std::io::Result<Context> {
    // Each log as text at once: kept as it is, an endless one with its pictures would fill the memory.
    let mut parts: Vec<Out> = Vec::new();
    let (mut at, mut upto, mut from) = (path.to_path_buf(), end, 0);
    let (mut base, mut told) = (String::new(), false);
    let (mut been, mut read) = (HashSet::new(), 0);
    while been.insert(at.clone()) {
        let mut f = File::open(&at)?;
        upto = upto.min(f.metadata()?.len());
        let cut = last_line(&mut f, "\"type\":\"compacted\"", 0, upto, |v| v["type"] == "compacted")?;
        from = cut.as_ref().map_or(0, |c| c.0);
        let mut head = Value::Null;
        lines(&mut f, 0, upto, |v| {
            head = v;
            false
        })?;
        if base.is_empty() {
            let b = &head["payload"]["base_instructions"];
            base = b["text"].as_str().or(b.as_str()).unwrap_or_default().trim().into();
        }
        let mut here = Out::default();
        // What it starts from is mostly there as a message too.
        let put = |i: &Value, here: &mut Out, told: &mut bool| {
            *told |= i["type"] == "message" && i["role"] == "developer" && text_of(&i["content"]).contains(&base);
            codex_item(i, here);
        };
        lines(&mut f, from, upto, |v| {
            match v["type"].as_str().unwrap_or_default() {
                // It puts something else in the place of all before it.
                "compacted" => {
                    here = Out::default();
                    match v["payload"]["replacement_history"].as_array() {
                        Some(h) => h.iter().for_each(|i| put(i, &mut here, &mut told)),
                        None => put(&serde_json::json!({ "type": "message", "role": "user", "content": v["payload"]["message"] }), &mut here, &mut told),
                    }
                }
                "response_item" => put(&v["payload"], &mut here, &mut told),
                _ => {}
            }
            true
        })?;
        read += upto - from;
        parts.push(here);
        let before = &head["payload"]["history_base"];
        let (Some(id), Some(to), None) = (before["thread_id"].as_str(), before["end_byte_offset"].as_u64(), cut) else { break };
        if read > CHAIN || parts.iter().map(|p| p.1).sum::<usize>() > MOST {
            break;
        }
        let Some(next) = codex_log(all, id, true).filter(|n| *n != at) else { break };
        (at, upto) = (next, to);
    }
    let mut out = Out::default();
    if !told {
        out.put("system", "", &base);
    }
    let mark = mark(path, from, &out);
    parts.into_iter().rev().for_each(|p| out.0.extend(p.0));
    Ok(Context { mark, pieces: out.0 })
}

fn codex_logs(home: &Path) -> Vec<PathBuf> {
    let under = |d: &Path| -> Vec<PathBuf> { std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).collect() };
    let days = under(&home.join("sessions")).into_iter().flat_map(|y| under(&y)).flat_map(|m| under(&m));
    days.flat_map(|d| under(&d)).filter(|p| p.extension().is_some_and(|e| e == "jsonl")).collect()
}

/// A log as it was when it was read: where, how long, and changed when.
type Stamp = (PathBuf, u64, Option<std::time::SystemTime>);

/// The ones read last, kept while their logs are as they were: scrolled through, one is asked
/// for again and again, and two may be looked at side by side.
static LAST: Mutex<Vec<(Stamp, Arc<Context>)>> = Mutex::new(Vec::new());

/// The context of conversation `id`, whose CLI keeps its things in `home`; none without a log.
pub fn read(kind: AgentKind, home: &Path, id: &str) -> Option<Arc<Context>> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return None;
    }
    let (path, all) = match kind {
        AgentKind::Claude => (std::fs::read_dir(home.join("projects")).ok()?.flatten().map(|d| d.path().join(format!("{id}.jsonl"))).find(|p| p.is_file())?, Vec::new()),
        AgentKind::Codex => {
            let all = codex_logs(home);
            (codex_log(&all, id, false)?, all)
        }
        AgentKind::Acp => return None,
    };
    let meta = path.metadata().ok()?;
    let len = meta.len();
    let stamp: Stamp = (path.clone(), len, meta.modified().ok());
    if let Some((_, c)) = LAST.lock().unwrap().iter().find(|l| l.0 == stamp) {
        return Some(c.clone());
    }
    let c = Arc::new(if kind == AgentKind::Codex { codex(&path, len, &all) } else { claude(&path, len) }.ok()?);
    let mut last = LAST.lock().unwrap();
    last.retain(|l| l.0 .0 != path);
    last.insert(0, (stamp, c.clone()));
    last.truncate(2);
    Some(c)
}

impl Context {
    /// The pieces from number `from` on, as many as go at a time; from the start if what was read
    /// before was another one.
    pub fn page(&self, from: usize, mark: Option<&str>) -> Value {
        // (Shorter than it was: gone back, so not what was read before either.)
        let from = if mark.is_some_and(|m| m != self.mark) || from > self.pieces.len() { 0 } else { from };
        let mut size = 0;
        let upto = self.pieces[from..].iter().take_while(|p| { let more = size < PAGE; size += p.t.len(); more }).count();
        serde_json::json!({ "mark": self.mark, "from": from, "total": self.pieces.len(), "pieces": &self.pieces[from..from + upto] })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn log(dir: &str, lines: &[Value]) -> PathBuf {
        let p = std::env::temp_dir().join(format!("recursion-context-{}-{dir}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        let f = p.join("log.jsonl");
        std::fs::write(&f, lines.iter().map(|l| format!("{l}\n")).collect::<String>()).unwrap();
        f
    }

    fn told(c: &Context) -> Vec<(&str, &str)> {
        c.pieces.iter().map(|p| (p.k, p.t.as_str())).collect()
    }

    #[test]
    fn claudes_is_what_is_left_after_the_last_compaction() {
        let user = |id: &str, t: &str| json!({ "type": "user", "uuid": id, "message": { "content": t } });
        let f = log("claude", &[
            user("1", "long gone"),
            json!({ "type": "assistant", "uuid": "2", "message": { "content": [{ "type": "text", "text": "kept" }] } }),
            // Someone's words about a compaction aren't one.
            user("3", "\"subtype\":\"compact_boundary\""),
            json!({ "type": "system", "subtype": "compact_boundary", "uuid": "b", "compactMetadata": { "preservedMessages": { "uuids": ["2"] } } }),
            json!({ "type": "attachment", "uuid": "4", "attachment": { "type": "date" }, "rendered": [{ "content": "today" }] }),
            json!({ "type": "user", "uuid": "5", "isCompactSummary": true, "isVisibleInTranscriptOnly": true, "message": { "content": "the summary" } }),
            json!({ "type": "attachment", "uuid": "6", "attachment": { "type": "invoked_skills" }, "rendered": [{ "content": "how to draw" }] }),
            json!({ "type": "api-request-shape", "shape": { "system": [{ "type": "text", "text": "You are" }], "tools": [{ "name": "Bash", "description": "Runs", "input_schema": {} }] } }),
            user("7", "[Recursion] a note\n[#1 human]: hi"),
            json!({ "type": "user", "uuid": "8", "isMeta": true, "message": { "content": "unseen" } }),
            json!({ "type": "assistant", "uuid": "9", "message": { "content": [{ "type": "thinking", "thinking": "" }, { "type": "tool_use", "name": "Bash", "input": { "command": "ls", "description": "List" } }] } }),
            json!({ "type": "user", "uuid": "10", "message": { "content": [{ "type": "tool_result", "content": [{ "type": "text", "text": "a.txt" }] }] } }),
            json!({ "type": "user", "uuid": "11", "isSidechain": true, "message": { "content": "a helper's" } }),
        ]);
        let c = claude(&f, f.metadata().unwrap().len()).unwrap();
        let sealed = tr!("context.sealed").to_string();
        assert_eq!(told(&c), [
            ("system", "You are"), ("tools", "Bash\nRuns\n{}"), ("hidden", "today"), ("summary", "the summary"), ("said", "kept"), ("skills", "how to draw"),
            ("sent", "[Recursion] a note\n[#1 human]: hi"), ("hidden", "unseen"), ("thought", &sealed), ("call", "ls"), ("result", "a.txt"),
        ]);
    }

    #[test]
    fn codexs_goes_back_through_the_logs_it_goes_on_from() {
        let said = |role: &str, t: &str| json!({ "type": "message", "role": role, "content": [{ "type": "input_text", "text": t }] });
        let item = |p: Value| json!({ "type": "response_item", "payload": p });
        let first = log("codex", &[
            json!({ "type": "session_meta", "payload": { "base_instructions": { "text": "You are Codex" } } }),
            item(said("user", "gone")),
            json!({ "type": "compacted", "payload": { "replacement_history": [said("developer", "You are Codex, here"), said("user", "stays")] } }),
            item(said("assistant", "yes")),
        ]);
        let to = first.metadata().unwrap().len();
        let d = first.parent().unwrap();
        std::fs::write(d.join("rollout-one.jsonl"), std::fs::read_to_string(&first).unwrap() + &format!("{}\n", item(said("user", "taken back")))).unwrap();
        let second = d.join("rollout-one_two.jsonl");
        std::fs::write(&second, format!("{}\n{}\n{}\n", json!({ "type": "session_meta", "payload": { "base_instructions": { "text": "You are Codex" }, "history_base": { "thread_id": "one", "end_byte_offset": to } } }), item(said("user", "<skill>draw</skill>")), item(json!({ "type": "function_call", "name": "shell", "arguments": "{\"command\":\"ls\"}" })))).unwrap();
        let all = vec![d.join("rollout-one.jsonl"), second.clone()];
        let c = codex(&second, second.metadata().unwrap().len(), &all).unwrap();
        assert_eq!(told(&c), [("system", "You are Codex, here"), ("sent", "stays"), ("said", "yes"), ("skills", "<skill>draw</skill>"), ("call", "ls")]);
    }

    #[test]
    fn a_long_one_comes_in_pages_and_from_the_start_after_a_compaction() {
        let mut out = Out::default();
        out.put("sent", "", &"寫\n".repeat(100_000));
        let n = out.0.len();
        assert!(n > 50 && out.0.iter().all(|p| p.t.len() <= PIECE) && out.0[1].k.is_empty());
        let c = Context { mark: "m".into(), pieces: out.0 };
        let (mut at, mut asks) = (0, 0);
        while at < n {
            let p = c.page(at, Some("m"));
            at += p["pieces"].as_array().unwrap().len();
            asks += 1;
        }
        assert!(at == n && asks > 3);
        assert_eq!(c.page(n, Some("m"))["pieces"], json!([]));
        assert_eq!(c.page(40, Some("old"))["from"], 0);
        assert_eq!(c.page(n + 1, Some("m"))["from"], 0, "it was gone back in");
    }

    #[test]
    fn another_conversation_that_begins_alike_is_another_one() {
        let of = |dir: &str| {
            let f = log(dir, &[json!({ "type": "user", "uuid": "1", "message": { "content": "hi" } })]);
            claude(&f, f.metadata().unwrap().len()).unwrap().mark
        };
        assert_ne!(of("alike-1"), of("alike-2"));
    }

    #[test]
    fn logs_that_go_on_from_each_other_are_read_once_and_a_half_line_is_left() {
        let go = |id: &str, from: &str| format!("{}\n{}\n", json!({ "type": "session_meta", "payload": { "history_base": { "thread_id": from, "end_byte_offset": 9999 } } }), json!({ "type": "response_item", "payload": { "type": "message", "role": "user", "content": [{ "text": id }] } }));
        let d = log("ring", &[]).parent().unwrap().to_path_buf();
        let (a, b) = (d.join("rollout-aa.jsonl"), d.join("rollout-bb.jsonl"));
        std::fs::write(&a, go("aa", "bb")).unwrap();
        std::fs::write(&b, go("bb", "aa") + "{\"type\":\"respon").unwrap();
        let c = codex(&b, b.metadata().unwrap().len(), &[a, b.clone()]).unwrap();
        assert_eq!(told(&c), [("sent", "aa"), ("sent", "bb")]);
        assert!(codex_log(&[b], "", true).is_none());
    }

    /// Look at a real one: RECURSION_CONTEXT=<home>:<id>, and the kind by RECURSION_CONTEXT_CODEX.
    #[test]
    #[ignore]
    fn a_real_one() {
        let of = std::env::var("RECURSION_CONTEXT").unwrap();
        let (home, id) = of.rsplit_once(':').unwrap();
        let t = std::time::Instant::now();
        let c = read(if std::env::var_os("RECURSION_CONTEXT_CODEX").is_some() { AgentKind::Codex } else { AgentKind::Claude }, Path::new(home), id).unwrap();
        println!("{:?}, {} pieces, {} letters", t.elapsed(), c.pieces.len(), c.pieces.iter().map(|p| p.t.chars().count()).sum::<usize>());
        for p in c.pieces.iter().filter(|p| !p.k.is_empty()).take(60) {
            println!("{:8} {:22} {}", p.k, p.n, p.t.chars().take(70).collect::<String>().replace('\n', " "));
        }
    }
}
