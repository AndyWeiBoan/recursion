//! Recaps (#55): a stretch of a chat put away for good. Its messages leave the chat and go to
//! `~/.recursion/recaps/<project>/`, and a short account of them stays: a summary, chapters (in
//! order, end to end) and a glossary. Kept per project, not per chat, so that a project's
//! knowledge can later be read across its chats.
//!
//! - `index.jsonl`: one recap a line (what the chat, the Materials list and later Knowledge read).
//! - `<id>.md`: the words of the messages, for agents to grep and read.
//! - `<id>.jsonl.zst`: the messages whole, one a line, for the read-only view and `chat_read`.
//! - `<id>.threads.json`: the side threads on them, out of the chat with them (none: no file).

use crate::workspace::{Body, Message, Thread};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

/// At most this many characters in a summary.
pub const SUMMARY_MAX: usize = 100;

/// A value as it is, or nothing when it is of another shape (null, a list for a text).
fn lax<'de, D: serde::Deserializer<'de>, T: serde::de::DeserializeOwned + Default>(d: D) -> Result<T, D::Error> {
    Ok(serde_json::from_value(serde_json::Value::deserialize(d)?).unwrap_or_default())
}

/// The items of a list that are of the right shape.
fn lax_list<'de, D: serde::Deserializer<'de>, T: serde::de::DeserializeOwned>(d: D) -> Result<Vec<T>, D::Error> {
    let serde_json::Value::Array(all) = serde_json::Value::deserialize(d)? else { return Ok(vec![]) };
    Ok(all.into_iter().filter_map(|v| serde_json::from_value(v).ok()).collect())
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Mark {
    /// "decision" (the human's), "agent_decision" (a way of doing it an agent chose, never said yes
    /// to by the human), "todo", or "proposal": put forward and never taken up by the human, so not
    /// a rule (a decision without the human's yes becomes one, see `confirm_marks`).
    pub kind: String,
    pub text: String,
    /// The message where it was decided or asked for: a decision's is the human's yes.
    pub at: u64,
    /// The proposal a decision took up, when someone else put it forward (「改」 at #20795 takes up #20791).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposed_at: Option<u64>,
    /// The human's message that asked for it or said yes to it. Recaps written before there was
    /// one don't have it: see `review`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agreed_at: Option<u64>,
    /// The human said it in their own words, as the check against them found (`hold_apply`). Not
    /// set: they only said yes, or nobody knows.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub own: bool,
    /// Why, as it was said, and how it was before; the messages of the earlier decisions it changes.
    /// A model writes these: one of another shape is left out, and the rest of the draft stands.
    #[serde(default, deserialize_with = "lax", skip_serializing_if = "String::is_empty")]
    pub why: String,
    #[serde(default, deserialize_with = "lax", skip_serializing_if = "String::is_empty")]
    pub before: String,
    #[serde(default, deserialize_with = "lax_list", skip_serializing_if = "Vec::is_empty")]
    pub replaces: Vec<u64>,
    /// The files that carry it out, from the project's folder.
    #[serde(default, deserialize_with = "lax_list", skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    /// How a decision of an older recap was checked against its messages (`memory_review`):
    /// "unconfirmed" (an agent's message, not looked at yet), "agreed", "question", "once",
    /// "unanswered". Empty: written with `agreed_at`, or not looked at.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub review: String,
    /// The kind it had before a check changed it, to put it back.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub was: String,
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
    /// The same thing's other names: in the other language (咒語 ↔ Spells) and other spellings
    /// people use. A search for any of them finds what names the term.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    /// `<chat id>:<seq>`, each inside the recap.
    #[serde(default)]
    pub sources: Vec<String>,
}

/// What an agent writes (and the human may change) before the messages are put away.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Draft {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub chapters: Vec<Chapter>,
    #[serde(default)]
    pub glossary: Vec<Term>,
}

/// A recap being made in a chat: the messages it will take, and its draft once written. Saved
/// with the chat, so a restart keeps a written draft (a draft cut short says so; see `settle`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Making {
    /// The recap being summed up.
    #[serde(default)]
    pub id: u64,
    pub from: u64,
    pub to: u64,
    /// The project it goes into.
    #[serde(default)]
    pub project: String,
    /// The member asked to write the draft.
    #[serde(default)]
    pub writer: Option<String>,
    /// The model it writes on, as shown ("Sonnet").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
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

/// A chat read back from disk: finish what a restart cut short.
/// - A recap whose messages left the chat but whose index line wasn't written: written now, from its file.
/// - A summary whose writer was still at work: it is gone with the old daemon; the human is told and can retry.
pub fn settle(chat: &str, ws: &mut crate::workspace::Workspace) {
    for r in ws.recaps.iter().filter(|r| !r.deleted) {
        if index(&r.project).iter().any(|x| x.id == r.id) {
            continue;
        }
        if let Ok(msgs) = messages(&r.project, r.id) {
            let line = made(r.id, &r.project, chat, "", r.from, r.to, &msgs);
            let _ = append(&line);
        }
    }
    if let Some(m) = ws.recap_making.as_mut().filter(|m| m.draft.is_none() && m.error.is_none()) {
        m.error = Some(crate::tr!("recap.err.interrupted"));
    }
}

/// A new recap of `msgs` (#from–#to), not summed up yet.
pub fn made(id: u64, project: &str, chat: &str, label: &str, from: u64, to: u64, msgs: &[Message]) -> Recap {
    let words = |m: Option<&Message>| {
        m.map(|m| match &m.body {
            Body::Text { text } => text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(OPENING).collect(),
            _ => String::new(),
        })
        .unwrap_or_default()
    };
    let said = |rev: bool| {
        let text = |m: &&Message| matches!(m.body, Body::Text { .. });
        if rev { words(msgs.iter().rev().find(text)) } else { words(msgs.iter().find(text)) }
    };
    Recap {
        v: 1,
        id,
        kind: "recap".into(),
        project: project.into(),
        chat: chat.into(),
        chat_label: label.into(),
        from,
        to,
        count: msgs.len(),
        start: msgs.first().map(|m| m.ts).unwrap_or(0),
        end: msgs.last().map(|m| m.ts).unwrap_or(0),
        created: crate::workspace::now_ms(),
        by: String::new(),
        opening: said(false),
        closing: said(true),
        hidden: false,
        group: None,
        draft: Draft::default(),
    }
}

/// How much of a recap's first and last messages its card shows.
const OPENING: usize = 80;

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
    /// The alias of the agent that wrote its summary.
    #[serde(default)]
    pub by: String,
    /// How its first and last messages begin: what tells one recap from another before it has a summary.
    #[serde(default)]
    pub opening: String,
    #[serde(default)]
    pub closing: String,
    /// Taken off the list by the human: its messages are still there to read.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// Its group in Knowledge, once moved ("" is none); until then its project's (knowledge.rs).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// Its summary, chapters and glossary: empty until one is written (a recap is made at once,
    /// summed up later if the human asks).
    #[serde(flatten)]
    pub draft: Draft,
}

impl Recap {
    pub fn summarized(&self) -> bool {
        !self.draft.chapters.is_empty()
    }
}

/// What a chat keeps of a recap of its own: enough to send `chat_read` and the view to the files.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RecapRef {
    pub id: u64,
    pub project: String,
    pub from: u64,
    pub to: u64,
    pub title: String,
    /// Deleted for good with its messages: links into it say so rather than lead nowhere.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub deleted: bool,
}

pub fn dir(project: &str) -> PathBuf {
    // Tests write theirs out of the way, never into the human's recaps.
    if cfg!(test) {
        return std::env::temp_dir().join("recursiond-test-recaps").join(project);
    }
    crate::home().join("recaps").join(project)
}

/// Where a recap's messages are, whole.
pub fn file(project: &str, id: u64) -> PathBuf {
    dir(project).join(format!("{id}.jsonl.zst"))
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

/// A decision stands only on the human's word: one whose `agreed_at` is missing or isn't the
/// human's message (`human` says which are) is a proposal, at the message that put it forward.
/// One without `agreed_at` made at the human's own message (they asked for it outright) has it there.
/// Free: no model reads anything. Returns how many were turned into proposals.
pub fn confirm_marks(d: &mut Draft, human: &dyn Fn(u64) -> bool) -> usize {
    let mut n = 0;
    for c in &mut d.chapters {
        for m in c.marks.iter_mut().filter(|m| m.kind == "decision") {
            if m.agreed_at.is_none() && human(m.at) {
                m.agreed_at = Some(m.at);
            }
            match m.agreed_at {
                Some(a) if human(a) => m.at = a,
                _ => {
                    m.kind = "proposal".into();
                    // Still in its chapter: a proposal from an earlier stretch stays at the message given.
                    if let Some(p) = m.proposed_at.filter(|p| *p >= c.from && *p <= c.to) {
                        m.at = p;
                    }
                    n += 1;
                }
            }
        }
    }
    n
}

/// What a draft says of its marks besides their words, held to the messages: a proposal is an
/// agent's message from before the yes, and what a mark changes was said before it. `earlier`: the
/// messages put away before the draft's own that it points to.
pub fn hold_facts(d: &mut Draft, msgs: &[Message], earlier: &[Message]) {
    let said = |n: u64| earlier.iter().chain(msgs).find(|m| m.seq == n && matches!(m.body, Body::Text { .. } | Body::Doc { .. }));
    for m in d.chapters.iter_mut().flat_map(|c| &mut c.marks) {
        let by = m.agreed_at.unwrap_or(m.at);
        m.proposed_at = m.proposed_at.filter(|p| *p < by && said(*p).is_some_and(|x| x.from != "you" && x.from != "system"));
        let at = m.at;
        m.replaces.retain(|n| *n < at && said(*n).is_some());
        m.replaces.sort_unstable();
        m.replaces.dedup();
    }
}

/// Recaps written before a decision named the human's yes get one now, free: a decision made at
/// the human's own message has it there; one at an agent's message is "unconfirmed" until it is
/// looked at (`memory_review`). Nothing else changes, so it can be undone. Returns how many changed.
pub fn migrate(project: &str) -> usize {
    let mut all = index(project);
    let mut n = 0;
    for r in all.iter_mut() {
        let old = |m: &Mark| m.kind == "decision" && m.agreed_at.is_none() && m.review.is_empty();
        if !r.draft.chapters.iter().flat_map(|c| &c.marks).any(old) {
            continue;
        }
        let Ok(msgs) = messages(project, r.id) else { continue };
        for m in r.draft.chapters.iter_mut().flat_map(|c| c.marks.iter_mut()).filter(|m| old(m)) {
            if msgs.iter().any(|x| x.seq == m.at && x.from == "you") {
                m.agreed_at = Some(m.at);
            } else {
                m.review = "unconfirmed".into();
            }
            n += 1;
        }
    }
    if n > 0 {
        if let Err(e) = save_index(project, &all) {
            tracing::warn!(project, "recap migrate: {e}");
            return 0;
        }
        tracing::info!(project, marks = n, "recap decisions given the human's yes");
    }
    n
}

/// `migrate` for every project with recaps: once at start.
pub fn migrate_all() {
    let Ok(dirs) = std::fs::read_dir(crate::home().join("recaps")) else { return };
    for d in dirs.flatten() {
        if let Some(p) = d.file_name().to_str() {
            migrate(p);
        }
    }
}

/// Whether one part of a draft written in parts fits its messages `from`–`to`: its chapters and
/// terms, as `validate`, without a title or summary of its own.
pub fn validate_part(d: &Draft, chat: &str, from: u64, to: u64) -> Result<(), String> {
    let whole = Draft { title: "-".into(), summary: "-".into(), chapters: d.chapters.clone(), glossary: d.glossary.clone() };
    validate(&whole, chat, from, to)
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
    if d.chapters.is_empty() {
        return Err("at least one chapter".into());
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
            if !["decision", "agent_decision", "todo", "proposal"].contains(&m.kind.as_str()) {
                return Err(format!("chapter {k}: a mark is \"decision\", \"agent_decision\", \"proposal\" or \"todo\", not \"{}\"", m.kind));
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

/// Write a recap's files: its messages whole, and their words for agents. Its index line is
/// written apart (`append`), once the chat no longer holds the messages.
pub fn store(r: &Recap, msgs: &[Message], threads: &[Thread], names: &HashMap<String, String>) -> Result<(), String> {
    let d = dir(&r.project);
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    let mut lines = Vec::with_capacity(msgs.len());
    for m in msgs {
        lines.push(serde_json::to_string(m).map_err(|e| e.to_string())?);
    }
    let packed = zstd::encode_all(lines.join("\n").as_bytes(), 9).map_err(|e| e.to_string())?;
    write(&d.join(format!("{}.jsonl.zst", r.id)), &packed)?;
    if !threads.is_empty() {
        write(&d.join(format!("{}.threads.json", r.id)), &serde_json::to_vec(threads).map_err(|e| e.to_string())?)?;
    }
    forget(&r.project, r.id);
    write_md(r, msgs, threads, names)
}

/// (Re)write a recap's words for agents: by chapter once it has a summary.
pub fn write_md(r: &Recap, msgs: &[Message], threads: &[Thread], names: &HashMap<String, String>) -> Result<(), String> {
    write(&dir(&r.project).join(format!("{}.md", r.id)), markdown(r, msgs, threads, names).as_bytes())
}

/// Add a recap to its project's index.
pub fn append(r: &Recap) -> Result<(), String> {
    let mut all = index(&r.project);
    all.retain(|x| x.id != r.id);
    all.push(r.clone());
    save_index(&r.project, &all)
}

/// Change one recap in its project's index; the recap as it is now.
pub fn update(project: &str, id: u64, f: impl FnOnce(&mut Recap)) -> Result<Recap, String> {
    let mut all = index(project);
    let r = all.iter_mut().find(|r| r.id == id).ok_or_else(|| crate::tr!("recap.err.gone"))?;
    f(r);
    let r = r.clone();
    save_index(project, &all)?;
    Ok(r)
}

/// Delete a recap for good: its files and its index line.
pub fn remove(project: &str, id: u64) -> Result<(), String> {
    let mut all = index(project);
    all.retain(|r| r.id != id);
    save_index(project, &all)?;
    for ext in ["md", "jsonl.zst", "threads.json"] {
        let _ = std::fs::remove_file(dir(project).join(format!("{id}.{ext}")));
    }
    forget(project, id);
    Ok(())
}

fn save_index(project: &str, all: &[Recap]) -> Result<(), String> {
    let mut text = String::new();
    for r in all {
        text.push_str(&serde_json::to_string(r).map_err(|e| e.to_string())?);
        text.push('\n');
    }
    std::fs::create_dir_all(dir(project)).map_err(|e| e.to_string())?;
    write(&dir(project).join("index.jsonl"), text.as_bytes())
}

fn write(path: &std::path::Path, bytes: &[u8]) -> Result<(), String> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes).and_then(|_| std::fs::rename(&tmp, path)).map_err(|e| format!("{}: {e}", path.display()))
}

/// A recap's messages, read back (the last few are kept in memory).
type Cache = Mutex<Vec<((String, u64), Arc<Vec<Message>>)>>;
fn cache() -> &'static Cache {
    static CACHE: OnceLock<Cache> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

fn forget(project: &str, id: u64) {
    cache().lock().unwrap().retain(|((p, i), _)| !(p == project && *i == id));
}

/// The side threads put away with a recap's messages (older recaps left them in the chat: none here).
pub fn threads(project: &str, id: u64) -> Vec<Thread> {
    std::fs::read(dir(project).join(format!("{id}.threads.json"))).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// A recap's messages from its file, not kept in memory.
pub fn read(project: &str, id: u64) -> Result<Vec<Message>, String> {
    let raw = std::fs::read(file(project, id)).map_err(|e| format!("recap {id}: {e}"))?;
    let text = zstd::decode_all(&raw[..]).map_err(|e| format!("recap {id}: {e}"))?;
    Ok(String::from_utf8_lossy(&text).lines().filter_map(|l| serde_json::from_str(l).ok()).collect())
}

pub fn messages(project: &str, id: u64) -> Result<Arc<Vec<Message>>, String> {
    let cache = cache();
    let key = (project.to_string(), id);
    if let Some((_, m)) = cache.lock().unwrap().iter().find(|(k, _)| *k == key) {
        return Ok(m.clone());
    }
    let msgs = Arc::new(read(project, id)?);
    let mut c = cache.lock().unwrap();
    c.insert(0, (key, msgs.clone()));
    c.truncate(4);
    Ok(msgs)
}

/// The words of a recap's messages, by chapter: what an agent greps. Tool calls are one line; a
/// side thread goes under the message it is about, as it was when the recap was made.
pub fn markdown(r: &Recap, msgs: &[Message], threads: &[Thread], names: &HashMap<String, String>) -> String {
    let who = |m: &Message| if m.from == "you" { "human".to_string() } else if m.from == "system" { "system".to_string() } else { format!("@{}", names.get(&m.from).cloned().unwrap_or_else(|| "agent".into())) };
    let title = if r.draft.title.is_empty() { "（還沒總結）" } else { r.draft.title.as_str() };
    let mut out = format!("# 回顧 {}：{title}\n{} · #{}–#{} · {}–{}\n\n{}\n", r.id, r.chat_label, r.from, r.to, clock(r.start), clock(r.end), r.draft.summary);
    // Not summed up yet: the whole stretch as one.
    let whole = [Chapter { title: "全部".into(), desc: String::new(), from: r.from, to: r.to, marks: vec![] }];
    let chapters = if r.draft.chapters.is_empty() { &whole[..] } else { &r.draft.chapters[..] };
    for (i, c) in chapters.iter().enumerate() {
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

/// Which day it is here, counted from 1970.
pub fn day(ms: u64) -> i64 {
    let secs = (ms / 1000) as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: localtime_r only writes into the struct it is given.
    unsafe { libc::localtime_r(&secs, &mut tm) };
    (secs as i64 + tm.tm_gmtoff as i64).div_euclid(86_400)
}

/// `12/03 21:44` in local time, as the chat shows it.
pub fn clock(ms: u64) -> String {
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
    fn what_a_draft_says_of_a_mark_is_held_to_the_messages() {
        // Of another shape: that field is left out, the draft stands.
        let m: Mark = serde_json::from_str(r#"{"kind":"decision","text":"x","at":15,"agreed_at":15,"why":null,"before":["a"],"replaces":["3",13,13,3,1,12,19,15],"files":["src/a.rs",1],"proposed_at":13}"#).unwrap();
        assert_eq!((m.why.as_str(), m.before.as_str(), m.files.len()), ("", "", 1));
        let msg = |seq: u64, from: &str| -> Message { serde_json::from_value(serde_json::json!({ "id": format!("m{seq}"), "ts": 1, "from": from, "seq": seq, "streaming": false, "kind": "text", "text": "x" })).unwrap() };
        let msgs = [msg(11, "you"), msg(13, "a"), msg(15, "you"), msg(19, "a")];
        let before = [msg(3, "a"), msg(4, "you")];
        let held = |proposed_at| {
            let mut d = Draft { title: String::new(), summary: String::new(), glossary: vec![], chapters: vec![Chapter { title: "t".into(), desc: String::new(), from: 11, to: 19, marks: vec![Mark { proposed_at: Some(proposed_at), ..m.clone() }] }] };
            hold_facts(&mut d, &msgs, &before);
            d.chapters.remove(0).marks.remove(0)
        };
        assert_eq!(held(13).replaces, [3, 13], "messages there are, from before it, each once");
        // An agent's earlier message; not the human's, one that isn't there, or a later one.
        assert_eq!([13, 3, 4, 11, 12, 1, 19].map(|p| held(p).proposed_at), [Some(13), Some(3), None, None, None, None, None]);
    }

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
        assert!(validate(&draft(vec![]), "c", 1, 50).is_err(), "at least one chapter");
        let mut many = draft((1..=50).map(|i| ch(i, i)).collect());
        settle_chapters(&mut many, 1, 50);
        assert!(validate(&many, "c", 1, 50).is_ok());
        assert_eq!(many.chapters.len(), 50);
    }

    #[test]
    fn a_mark_filed_under_the_wrong_chapter_moves() {
        let mut d = draft(vec![ch(1, 4), ch(5, 9)]);
        d.chapters[0].marks = vec![Mark { kind: "decision".into(), text: "a".into(), at: 7, ..Default::default() }, Mark { kind: "todo".into(), text: "b".into(), at: 2, ..Default::default() }];
        settle_marks(&mut d);
        assert_eq!(d.chapters[0].marks.iter().map(|m| m.at).collect::<Vec<_>>(), vec![2]);
        assert_eq!(d.chapters[1].marks.iter().map(|m| m.at).collect::<Vec<_>>(), vec![7]);
        assert!(validate(&d, "c", 1, 9).is_ok());
    }

    #[test]
    fn old_decisions_get_the_humans_yes_or_are_unconfirmed() {
        let project = "migrate-test";
        let _ = std::fs::remove_dir_all(dir(project));
        let msg = |seq: u64, from: &str| -> Message { serde_json::from_value(serde_json::json!({"id": seq.to_string(), "ts": seq, "from": from, "seq": seq, "kind": "text", "text": "x"})).unwrap() };
        let msgs = vec![msg(1, "a1"), msg(2, "you"), msg(3, "a1")];
        let mut r = made(1, project, "c", "", 1, 3, &msgs);
        let mark = |kind: &str, at| Mark { kind: kind.into(), text: "d".into(), at, ..Default::default() };
        r.draft = draft(vec![ch(1, 3)]);
        r.draft.chapters[0].marks = vec![mark("decision", 2), mark("decision", 3), mark("todo", 1)];
        store(&r, &msgs, &[], &HashMap::new()).unwrap();
        append(&r).unwrap();
        assert_eq!(migrate(project), 2);
        let got = &index(project)[0].draft.chapters[0].marks;
        assert_eq!((got[0].kind.as_str(), got[0].agreed_at, got[0].review.as_str()), ("decision", Some(2), ""));
        assert_eq!((got[1].kind.as_str(), got[1].agreed_at, got[1].review.as_str()), ("decision", None, "unconfirmed"));
        assert_eq!(got[2].review, "", "a todo is left alone");
        assert_eq!(migrate(project), 0, "once");
        let _ = std::fs::remove_dir_all(dir(project));
    }

    /// On a copy of real recaps: TMPDIR=<dir holding recursiond-test-recaps/<project>> MIGRATE_PROJECT=<project>.
    #[test]
    #[ignore]
    fn migrate_a_copy() {
        let project = std::env::var("MIGRATE_PROJECT").unwrap();
        let n = migrate(&project);
        let marks: Vec<Mark> = index(&project).into_iter().flat_map(|r| r.draft.chapters).flat_map(|c| c.marks).filter(|m| m.kind == "decision").collect();
        let agreed = marks.iter().filter(|m| m.agreed_at.is_some()).count();
        let unconfirmed = marks.iter().filter(|m| m.review == "unconfirmed").count();
        println!("migrated {n}: decisions {} agreed {agreed} unconfirmed {unconfirmed}", marks.len());
    }

    #[test]
    fn a_decision_needs_the_humans_yes() {
        let mut d = draft(vec![ch(1, 9)]);
        let mark = |at, proposed_at, agreed_at| Mark { kind: "decision".into(), text: "x".into(), at, proposed_at, agreed_at, ..Default::default() };
        d.chapters[0].marks = vec![mark(3, Some(2), Some(3)), mark(5, Some(4), Some(4)), mark(7, Some(6), None), mark(8, None, Some(9))];
        let human = |n: u64| n == 3 || n == 9;
        assert_eq!(confirm_marks(&mut d, &human), 2);
        let got: Vec<(&str, u64)> = d.chapters[0].marks.iter().map(|m| (m.kind.as_str(), m.at)).collect();
        // #4 is an agent's: its "yes" is no yes. A decision moves to the human's message.
        assert_eq!(got, vec![("decision", 3), ("proposal", 4), ("proposal", 6), ("decision", 9)]);
        // Asked for outright at the human's own message, with no agreed_at given: that is the yes.
        let mut d = draft(vec![ch(1, 9)]);
        d.chapters[0].marks = vec![mark(3, None, None), mark(4, None, None)];
        assert_eq!(confirm_marks(&mut d, &human), 1);
        assert_eq!((d.chapters[0].marks[0].kind.as_str(), d.chapters[0].marks[0].agreed_at), ("decision", Some(3)));
    }

    #[test]
    fn summary_marks_and_sources_are_checked() {
        let mut d = draft(vec![ch(1, 9)]);
        d.summary = "字".repeat(SUMMARY_MAX);
        assert!(validate(&d, "c", 1, 9).is_ok(), "100 characters, not bytes");
        d.summary.push('字');
        assert!(validate(&d, "c", 1, 9).unwrap_err().contains("101"));
        d.summary = "ok".into();
        d.chapters[0].marks = vec![Mark { kind: "decision".into(), text: "用 Starlark".into(), at: 12, ..Default::default() }];
        assert!(validate(&d, "c", 1, 9).unwrap_err().contains("outside"));
        d.chapters[0].marks = vec![Mark { kind: "idea".into(), text: "x".into(), at: 3, ..Default::default() }];
        assert!(validate(&d, "c", 1, 9).is_err());
        d.chapters[0].marks.clear();
        d.glossary = vec![Term { name: "Starlark".into(), desc: String::new(), aliases: vec![], sources: vec!["c:3".into()] }];
        assert!(validate(&d, "c", 1, 9).is_ok());
        d.glossary[0].sources = vec!["other:3".into()];
        assert!(validate(&d, "c", 1, 9).is_err(), "another chat");
        d.glossary[0].sources = vec!["c:30".into()];
        assert!(validate(&d, "c", 1, 9).is_err(), "outside the recap");
    }
}
