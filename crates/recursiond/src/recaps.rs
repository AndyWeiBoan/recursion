//! Recaps (#55): a stretch of a chat put away for good. Its messages leave the chat and go to
//! `~/.recursion/recaps/<project>/`, and a short account of them stays: a summary, chapters (in
//! order, end to end) and a glossary. Kept per project, not per chat, so that a project's
//! knowledge can later be read across its chats.
//!
//! - `index.jsonl`: one recap a line (what the chat, the Materials list and later Knowledge read).
//! - `<id>.md`: the words of the messages, for agents to grep and read.
//! - `<id>.jsonl.zst`: the messages whole, one a line, for the read-only view and `chat_read`.

use crate::workspace::{Body, Message, Thread};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

/// At most this many characters in a summary.
pub const SUMMARY_MAX: usize = 100;
/// At most this many chapters in a recap.
pub const CHAPTERS_MAX: usize = 20;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Mark {
    /// "decision" or "todo".
    pub kind: String,
    pub text: String,
    /// The message where it was decided or asked for.
    pub at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Chapter {
    pub title: String,
    #[serde(default)]
    pub desc: String,
    pub from: u64,
    pub to: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub marks: Vec<Mark>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Term {
    pub name: String,
    #[serde(default)]
    pub desc: String,
    /// `<chat id>:<seq>`, each inside the recap.
    #[serde(default)]
    pub sources: Vec<String>,
}

/// What an agent writes (and the human may change) before the messages are put away.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Draft {
    pub title: String,
    pub summary: String,
    pub chapters: Vec<Chapter>,
    #[serde(default)]
    pub glossary: Vec<Term>,
}

/// A recap being made in a chat: the messages it will take, and its draft once written. Saved
/// with the chat, so a restart keeps a written draft (a draft cut short says so; see `settle`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Making {
    pub from: u64,
    pub to: u64,
    /// The project it goes into.
    #[serde(default)]
    pub project: String,
    /// The member asked to write the draft.
    #[serde(default)]
    pub writer: Option<String>,
    /// Every agent compacts its own conversation afterwards.
    #[serde(default)]
    pub compact: bool,
    #[serde(default)]
    pub draft: Option<Draft>,
    /// Why no draft came.
    #[serde(default)]
    pub error: Option<String>,
    /// Which try the writer is on (0 before it starts), and since when the recap is being made.
    #[serde(default)]
    pub tries: u32,
    #[serde(default)]
    pub since: u64,
}

/// A chat read back from disk with a recap still being made: finish what a restart cut short.
/// - Its files and index line were written but the chat wasn't saved after: the messages leave now.
/// - Its writer was still at work: it is gone with the old daemon; the human is told and can retry.
pub fn settle(chat: &str, ws: &mut crate::workspace::Workspace) {
    let Some(m) = ws.recap_making.clone() else { return };
    if !m.project.is_empty() {
        let done = index(&m.project).into_iter().find(|r| r.chat == chat && r.from == m.from && r.to == m.to);
        if let Some(r) = done.filter(|r| !ws.recaps.iter().any(|x| x.id == r.id)) {
            ws.messages.retain(|x| x.seq > r.to);
            ws.recaps.push(RecapRef { id: r.id, project: r.project.clone(), from: r.from, to: r.to, title: r.draft.title.clone() });
            ws.recap_making = None;
            return;
        }
    }
    if m.draft.is_none() && m.error.is_none() {
        ws.recap_making.as_mut().unwrap().error = Some(crate::tr!("recap.err.interrupted"));
    }
}

/// One line of `index.jsonl`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Recap {
    pub v: u32,
    pub id: u64,
    /// "recap"; other kinds of knowledge (imported files) later take the same shape.
    pub kind: String,
    pub project: String,
    pub chat: String,
    #[serde(default)]
    pub chat_label: String,
    pub from: u64,
    pub to: u64,
    pub count: usize,
    /// When its first and last message were written, and when it was made (ms).
    pub start: u64,
    pub end: u64,
    pub created: u64,
    /// The alias of the agent that wrote it.
    #[serde(default)]
    pub by: String,
    #[serde(flatten)]
    pub draft: Draft,
}

/// What a chat keeps of a recap of its own: enough to send `chat_read` and the view to the files.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RecapRef {
    pub id: u64,
    pub project: String,
    pub from: u64,
    pub to: u64,
    pub title: String,
}

pub fn dir(project: &str) -> PathBuf {
    // Tests write theirs out of the way, never into the human's recaps.
    if cfg!(test) {
        return std::env::temp_dir().join("recursiond-test-recaps").join(project);
    }
    crate::home().join("recaps").join(project)
}

/// A project's recaps, oldest first.
pub fn index(project: &str) -> Vec<Recap> {
    std::fs::read_to_string(dir(project).join("index.jsonl"))
        .map(|s| s.lines().filter_map(|l| serde_json::from_str(l).ok()).collect())
        .unwrap_or_default()
}

/// The glossary names a project already uses: a new recap should call the same things the same.
pub fn known_terms(project: &str) -> Vec<String> {
    let mut names: Vec<String> = index(project).into_iter().flat_map(|r| r.draft.glossary.into_iter().map(|t| t.name)).collect();
    names.sort();
    names.dedup();
    names
}

/// Chapters end to end over `from`–`to`, as the writer meant them: in order, each running up to
/// where the next starts (a gap or an overlap goes to the earlier one), the first from `from`, the
/// last to `to`. Chapters left empty by that are dropped.
pub fn settle_chapters(d: &mut Draft, from: u64, to: u64) {
    // One starting past the end can't be anywhere in it.
    d.chapters.retain(|c| c.from <= to);
    d.chapters.sort_by_key(|c| c.from);
    d.chapters.dedup_by(|b, a| b.from == a.from);
    for i in 1..d.chapters.len() {
        d.chapters[i - 1].to = d.chapters[i].from.saturating_sub(1);
    }
    if let Some(c) = d.chapters.first_mut() {
        c.from = from;
    }
    if let Some(c) = d.chapters.last_mut() {
        c.to = to;
    }
    d.chapters.retain(|c| c.from <= c.to);
}

/// Each decision or to-do under the chapter its message is in (writers sometimes file one a
/// chapter early or late). Marks outside every chapter stay put, for `validate` to catch.
pub fn settle_marks(d: &mut Draft) {
    let marks: Vec<Mark> = d.chapters.iter_mut().flat_map(|c| std::mem::take(&mut c.marks)).collect();
    let mut stray = Vec::new();
    for m in marks {
        match d.chapters.iter_mut().find(|c| m.at >= c.from && m.at <= c.to) {
            Some(c) => c.marks.push(m),
            None => stray.push(m),
        }
    }
    if let Some(c) = d.chapters.first_mut() {
        c.marks.extend(stray);
    }
}

/// Whether a draft fits the messages `from`–`to` of `chat`. The error says what to fix.
pub fn validate(d: &Draft, chat: &str, from: u64, to: u64) -> Result<(), String> {
    if d.title.trim().is_empty() {
        return Err("title is empty".into());
    }
    let n = d.summary.trim().chars().count();
    if n == 0 || n > SUMMARY_MAX {
        return Err(format!("summary must be 1–{SUMMARY_MAX} characters (it is {n})"));
    }
    if d.chapters.is_empty() || d.chapters.len() > CHAPTERS_MAX {
        return Err(format!("1–{CHAPTERS_MAX} chapters (there are {})", d.chapters.len()));
    }
    let mut next = from;
    for (i, c) in d.chapters.iter().enumerate() {
        let k = i + 1;
        if c.title.trim().is_empty() {
            return Err(format!("chapter {k} has no title"));
        }
        if c.from != next || c.to < c.from {
            return Err(format!("chapter {k} must start at #{next} (it is #{}–#{}): chapters run end to end over #{from}–#{to}", c.from, c.to));
        }
        for m in &c.marks {
            if m.kind != "decision" && m.kind != "todo" {
                return Err(format!("chapter {k}: a mark is \"decision\" or \"todo\", not \"{}\"", m.kind));
            }
            if m.at < c.from || m.at > c.to {
                return Err(format!("chapter {k}: mark \"{}\" is at #{}, outside #{}–#{}", m.text, m.at, c.from, c.to));
            }
        }
        next = c.to + 1;
    }
    if next != to + 1 {
        return Err(format!("the last chapter must end at #{to}"));
    }
    for t in &d.glossary {
        if t.name.trim().is_empty() {
            return Err("a glossary term has no name".into());
        }
        for s in &t.sources {
            let seq = s.strip_prefix(&format!("{chat}:")).and_then(|n| n.parse::<u64>().ok());
            if !seq.is_some_and(|n| (from..=to).contains(&n)) {
                return Err(format!("glossary \"{}\": source \"{s}\" must be \"{chat}:<number>\" within #{from}–#{to}", t.name));
            }
        }
    }
    Ok(())
}

/// Write a recap's files and add it to the index. `names`: member id → alias.
pub fn store(r: &Recap, msgs: &[Message], threads: &[Thread], names: &HashMap<String, String>) -> Result<(), String> {
    let d = dir(&r.project);
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    let mut lines = Vec::with_capacity(msgs.len());
    for m in msgs {
        lines.push(serde_json::to_string(m).map_err(|e| e.to_string())?);
    }
    let packed = zstd::encode_all(lines.join("\n").as_bytes(), 9).map_err(|e| e.to_string())?;
    write(&d.join(format!("{}.jsonl.zst", r.id)), &packed)?;
    write(&d.join(format!("{}.md", r.id)), markdown(r, msgs, threads, names).as_bytes())?;
    // Last: a recap is in the index only once its messages are safe.
    let mut index = std::fs::read_to_string(d.join("index.jsonl")).unwrap_or_default();
    index.push_str(&serde_json::to_string(r).map_err(|e| e.to_string())?);
    index.push('\n');
    write(&d.join("index.jsonl"), index.as_bytes())
}

fn write(path: &std::path::Path, bytes: &[u8]) -> Result<(), String> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes).and_then(|_| std::fs::rename(&tmp, path)).map_err(|e| format!("{}: {e}", path.display()))
}

/// A recap's messages, read back (the last few are kept in memory).
pub fn messages(project: &str, id: u64) -> Result<Arc<Vec<Message>>, String> {
    static CACHE: OnceLock<Mutex<Vec<((String, u64), Arc<Vec<Message>>)>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    let key = (project.to_string(), id);
    if let Some((_, m)) = cache.lock().unwrap().iter().find(|(k, _)| *k == key) {
        return Ok(m.clone());
    }
    let raw = std::fs::read(dir(project).join(format!("{id}.jsonl.zst"))).map_err(|e| format!("recap {id}: {e}"))?;
    let text = zstd::decode_all(&raw[..]).map_err(|e| format!("recap {id}: {e}"))?;
    let msgs: Vec<Message> = String::from_utf8_lossy(&text).lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    let msgs = Arc::new(msgs);
    let mut c = cache.lock().unwrap();
    c.insert(0, (key, msgs.clone()));
    c.truncate(4);
    Ok(msgs)
}

/// The words of a recap's messages, by chapter: what an agent greps. Tool calls are one line; a
/// side thread goes under the message it is about, as it was when the recap was made.
pub fn markdown(r: &Recap, msgs: &[Message], threads: &[Thread], names: &HashMap<String, String>) -> String {
    let who = |m: &Message| if m.from == "you" { "human".to_string() } else if m.from == "system" { "system".to_string() } else { format!("@{}", names.get(&m.from).cloned().unwrap_or_else(|| "agent".into())) };
    let mut out = format!("# 回顧 {}：{}\n{} · #{}–#{} · {}–{}\n\n{}\n", r.id, r.draft.title, r.chat_label, r.from, r.to, clock(r.start), clock(r.end), r.draft.summary);
    for (i, c) in r.draft.chapters.iter().enumerate() {
        out.push_str(&format!("\n## {}. {}（#{}–#{}）\n", i + 1, c.title, c.from, c.to));
        if !c.desc.is_empty() {
            out.push_str(&format!("{}\n", c.desc));
        }
        for m in msgs.iter().filter(|m| m.seq >= c.from && m.seq <= c.to) {
            let line = match &m.body {
                Body::Text { text } | Body::System { text } | Body::Error { text } => Some(text.trim().to_string()),
                Body::Tool { name, summary, .. } => Some(format!("[tool] {name}: {}", summary.lines().next().unwrap_or(""))),
                Body::Doc { doc, title, .. } => Some(format!("[document \"{title}\" (id {doc})]")),
                _ => None,
            };
            if let Some(line) = line.filter(|l| !l.is_empty()) {
                out.push_str(&format!("\n### #{} {} · {}\n{line}\n", m.seq, who(m), clock(m.ts)));
            }
            for t in threads.iter().filter(|t| t.msg == m.id && !t.messages.is_empty()) {
                out.push_str(&format!("\n#### 討論串 #{}（關於 #{}）\n> {}\n", t.num, m.seq, t.quote.lines().next().unwrap_or("")));
                for x in t.messages.iter().filter(|x| x.from != "system") {
                    let by = if x.from == "you" { "human".to_string() } else { format!("@{}", names.get(&x.from).cloned().unwrap_or_else(|| "agent".into())) };
                    out.push_str(&format!("- {by} · {}: {}\n", clock(x.ts), x.text.trim().replace('\n', "\n  ")));
                }
            }
        }
    }
    if !r.draft.glossary.is_empty() {
        out.push_str("\n## Glossary\n");
        for t in &r.draft.glossary {
            out.push_str(&format!("- **{}**: {} ({})\n", t.name, t.desc, t.sources.join(", ")));
        }
    }
    out
}

/// `12/03 21:44` in local time, as the chat shows it.
fn clock(ms: u64) -> String {
    let secs = (ms / 1000) as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: localtime_r only writes into the struct it is given.
    if unsafe { libc::localtime_r(&secs, &mut tm) }.is_null() {
        return String::new();
    }
    format!("{:02}/{:02} {:02}:{:02}", tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min)
}

#[cfg(test)]
mod tests {

    #[test]
    fn chapters_settle_end_to_end() {
        let ch = |from, to| Chapter { title: "t".into(), desc: String::new(), from, to, marks: vec![] };
        let mut d = Draft { title: "t".into(), summary: "s".into(), chapters: vec![ch(596, 660), ch(3, 575), ch(661, 700)], glossary: vec![] };
        settle_chapters(&mut d, 1, 690);
        assert_eq!(d.chapters.iter().map(|c| (c.from, c.to)).collect::<Vec<_>>(), vec![(1, 595), (596, 660), (661, 690)]);
        let mut past = Draft { title: "t".into(), summary: "s".into(), chapters: vec![ch(1, 50), ch(800, 900)], glossary: vec![] };
        settle_chapters(&mut past, 1, 690);
        assert_eq!(past.chapters.iter().map(|c| (c.from, c.to)).collect::<Vec<_>>(), vec![(1, 690)], "one past the end goes");
    }

    use super::*;

    fn ch(from: u64, to: u64) -> Chapter {
        Chapter { title: "t".into(), desc: String::new(), from, to, marks: vec![] }
    }
    fn draft(chapters: Vec<Chapter>) -> Draft {
        Draft { title: "x".into(), summary: "做了一些事".into(), chapters, glossary: vec![] }
    }

    #[test]
    fn chapters_run_end_to_end_over_the_range() {
        assert!(validate(&draft(vec![ch(10, 14), ch(15, 20)]), "c", 10, 20).is_ok());
        assert!(validate(&draft(vec![ch(10, 14), ch(16, 20)]), "c", 10, 20).unwrap_err().contains("start at #15"), "no gap");
        assert!(validate(&draft(vec![ch(10, 15), ch(15, 20)]), "c", 10, 20).is_err(), "no overlap");
        assert!(validate(&draft(vec![ch(10, 18)]), "c", 10, 20).unwrap_err().contains("end at #20"));
        assert!(validate(&draft(vec![ch(11, 20)]), "c", 10, 20).is_err(), "from the start");
        assert!(validate(&draft((0..21).map(|i| ch(i, i)).collect()), "c", 0, 20).unwrap_err().contains("1–20"));
    }

    #[test]
    fn a_mark_filed_under_the_wrong_chapter_moves() {
        let mut d = draft(vec![ch(1, 4), ch(5, 9)]);
        d.chapters[0].marks = vec![Mark { kind: "decision".into(), text: "a".into(), at: 7 }, Mark { kind: "todo".into(), text: "b".into(), at: 2 }];
        settle_marks(&mut d);
        assert_eq!(d.chapters[0].marks.iter().map(|m| m.at).collect::<Vec<_>>(), vec![2]);
        assert_eq!(d.chapters[1].marks.iter().map(|m| m.at).collect::<Vec<_>>(), vec![7]);
        assert!(validate(&d, "c", 1, 9).is_ok());
    }

    #[test]
    fn summary_marks_and_sources_are_checked() {
        let mut d = draft(vec![ch(1, 9)]);
        d.summary = "字".repeat(SUMMARY_MAX);
        assert!(validate(&d, "c", 1, 9).is_ok(), "100 characters, not bytes");
        d.summary.push('字');
        assert!(validate(&d, "c", 1, 9).unwrap_err().contains("101"));
        d.summary = "ok".into();
        d.chapters[0].marks = vec![Mark { kind: "decision".into(), text: "用 Starlark".into(), at: 12 }];
        assert!(validate(&d, "c", 1, 9).unwrap_err().contains("outside"));
        d.chapters[0].marks = vec![Mark { kind: "idea".into(), text: "x".into(), at: 3 }];
        assert!(validate(&d, "c", 1, 9).is_err());
        d.chapters[0].marks.clear();
        d.glossary = vec![Term { name: "Starlark".into(), desc: String::new(), sources: vec!["c:3".into()] }];
        assert!(validate(&d, "c", 1, 9).is_ok());
        d.glossary[0].sources = vec!["other:3".into()];
        assert!(validate(&d, "c", 1, 9).is_err(), "another chat");
        d.glossary[0].sources = vec!["c:30".into()];
        assert!(validate(&d, "c", 1, 9).is_err(), "outside the recap");
    }
}
