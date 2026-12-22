//! A project's Wiki: every decision its chats' recaps marked, each with a state (in force, or
//! replaced by a later one, in the same chat or another; or, the human says, not a decision after
//! all) and a chapter (its subject). The recaps hold what was decided; this holds only the states,
//! kept beside them in `recaps/<project>/decisions/_project.json`. An agent (agents/decide.rs)
//! works them out: for the new decisions only when a chat's recaps grew by a stretch at the end,
//! all of them again when an earlier recap changed or went. A state the human set stays as they set it.
//!
//! A decision is known by its recap and its place among that recap's decisions (`3.12`), not by
//! its message: one message can hold several. Recap numbers are the project's, so this is one
//! across its chats; its message (`at`) is its chat's, and `when` orders decisions across chats.
//! (Each chat had a Wiki of its own before, `<chat>.json`: read into the project's until it is
//! sorted out again. Corrections and events stay in files per chat, read together.)

use crate::recaps;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    InForce,
    /// A later decision changed, reversed or took its place (`by`).
    Replaced,
    /// Marked as one in its recap, but leaves no rule behind; only the human says so.
    NotDecision,
}

impl Status {
    pub fn parse(s: &str) -> Option<Status> {
        serde_json::from_value(serde_json::Value::String(s.into())).ok()
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Judged {
    Llm,
    Human,
    /// Settled by checking a doubt the human raised against the messages (doubts below): kept
    /// through later sortings like the human's own.
    Check,
}

impl Judged {
    /// Set on evidence (by the human, or a checked doubt), not guessed: a sorting out leaves it.
    pub fn settled(self) -> bool {
        self != Judged::Llm
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Item {
    /// `<recap>.<its place among the recap's decisions>`.
    pub id: String,
    /// The message it was decided at, and the recap that marked it.
    pub at: u64,
    pub recap: u64,
    /// Its chat (whose message `at` is), and about when it was decided (ms): the order across chats.
    #[serde(default)]
    pub chat: String,
    #[serde(default)]
    pub when: u64,
    pub text: String,
    pub status: Status,
    /// Replaced: the decision (its id) that replaced it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    /// Why, in a sentence.
    #[serde(default)]
    pub why: String,
    pub judged: Judged,
    /// Its chapter (a subject).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub chapter: String,
    /// Losing it would cost much (data lost, wider permissions, broken compatibility, how the
    /// product is built): given to an agent as it joins, however seldom it is used.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub important: bool,
    /// Its words as a checked doubt rewrote them (clearer); the recap keeps its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rewritten: Option<String>,
    /// Later decisions that changed a part of it: it still holds, the rest as it says.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub partly: Vec<Partly>,
}

/// A later decision that changed only part of one (`Item::partly`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Partly {
    pub by: String,
    #[serde(default)]
    pub why: String,
}

impl Item {
    /// One its recap marks, as it is before it is judged: in force.
    pub fn of(m: &Mark) -> Item {
        Item { id: m.id.clone(), at: m.at, recap: m.recap, chat: m.chat.clone(), when: m.when, text: m.text.clone(), status: Status::InForce, by: None, why: String::new(), judged: Judged::Llm, chapter: String::new(), important: false, rewritten: None, partly: Vec::new() }
    }
    /// Its words as they stand: rewritten, else as its recap has them.
    pub fn words(&self) -> &str {
        self.rewritten.as_deref().unwrap_or(&self.text)
    }
    /// Which version it is: errors counted on one don't follow it once rewritten.
    pub fn version(&self) -> String {
        version_of(self.words())
    }
}

/// A version mark for a decision's words.
pub fn version_of(words: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    words.hash(&mut h);
    format!("{:08x}", h.finish() as u32)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LogLine {
    pub time: u64,
    /// "all" or "new".
    pub kind: String,
    pub added: usize,
    pub replaced: usize,
    /// What it took: the model, tokens read and written (all turns; none from a Codex writer), how long.
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub tokens_in: u64,
    #[serde(default)]
    pub tokens_out: u64,
    #[serde(default)]
    pub cost_usd: Option<f64>,
    #[serde(default)]
    pub secs: u64,
    /// Turns of the sweep across chapters that failed and were left out: some changed decisions
    /// may not be marked (said under the Wiki, not only in the daemon's log).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub skipped: usize,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Page {
    /// A chat's own Wiki (before the project's): sorted out up to this message.
    #[serde(default, skip_serializing)]
    pub upto: u64,
    /// Sorted out up to, in each chat: the end of its last recap then.
    #[serde(default)]
    pub reach: BTreeMap<String, u64>,
    pub built: u64,
    /// What the recaps' decisions were when sorted out (see `basis`): another now, it is out of date.
    pub basis: String,
    pub items: Vec<Item>,
    /// The chapters' titles, in the order they are read.
    #[serde(default)]
    pub chapters: Vec<String>,
    /// Decisions a checked doubt found missing: not in any recap, sourced at the message it
    /// was settled at (`id` "m.<message>").
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub added: Vec<Item>,
    #[serde(default)]
    pub log: Vec<LogLine>,
}

/// A decision as a recap marks it.
#[derive(Debug, Clone, PartialEq)]
pub struct Mark {
    pub id: String,
    pub at: u64,
    pub recap: u64,
    pub chat: String,
    pub when: u64,
    pub text: String,
}

fn ddir(project: &str) -> PathBuf {
    recaps::dir(project).join("decisions")
}

fn path(project: &str) -> PathBuf {
    ddir(project).join("_project.json")
}

/// The files of the decisions folder named `<chat><ext>` (not the project's own), with their chat.
fn per_chat(project: &str, ext: &str) -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = std::fs::read_dir(ddir(project))
        .map(|d| {
            d.flatten()
                .filter_map(|e| {
                    let name = e.file_name().to_string_lossy().to_string();
                    let chat = name.strip_suffix(ext)?;
                    (!chat.is_empty() && !chat.starts_with('_') && !chat.contains('.')).then(|| (chat.to_string(), e.path()))
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

/// The project's page, if there is one in this shape (one from before decisions had ids reads as
/// none). None yet: the chats' own pages read together, to be sorted out again as one.
pub fn load(project: &str) -> Option<Page> {
    if let Some(p) = std::fs::read_to_string(path(project)).ok().and_then(|s| serde_json::from_str(&s).ok()) {
        return Some(p);
    }
    let olds: Vec<(String, Page)> = per_chat(project, ".json").into_iter().filter_map(|(c, p)| Some((c, std::fs::read_to_string(p).ok().and_then(|s| serde_json::from_str::<Page>(&s).ok())?))).collect();
    if olds.is_empty() {
        return None;
    }
    let mut page = Page::default();
    for (chat, old) in olds {
        page.reach.insert(chat.clone(), old.upto);
        page.built = page.built.max(old.built);
        page.items.extend(old.items.into_iter().map(|i| Item { chat: chat.clone(), ..i }));
        page.added.extend(old.added.into_iter().map(|i| Item { chat: chat.clone(), ..i }));
        for c in old.chapters {
            if !page.chapters.contains(&c) {
                page.chapters.push(c);
            }
        }
        page.log.extend(old.log);
    }
    page.log.sort_by_key(|l| l.time);
    if page.log.len() > 50 {
        page.log.drain(..page.log.len() - 50);
    }
    // Never sorted out as one: all of it again (see `need`).
    page.basis = String::new();
    Some(page)
}

pub fn save(project: &str, page: &Page) -> Result<(), String> {
    let p = path(project);
    std::fs::create_dir_all(p.parent().unwrap()).map_err(|e| e.to_string())?;
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(page).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &p).map_err(|e| e.to_string())
}

/// About when message `at` of a recap was written: its first and last messages' times, spread
/// over the messages between (a chat's recaps don't overlap, so it keeps their order).
fn when_in(r: &recaps::Recap, at: u64) -> u64 {
    let span = r.to.saturating_sub(r.from).max(1);
    let k = at.clamp(r.from, r.to.max(r.from)) - r.from;
    r.start + (r.end.saturating_sub(r.start) as u128 * k as u128 / span as u128) as u64
}

/// How far each chat's summed-up recaps go.
pub type Reach = BTreeMap<String, u64>;

/// The decisions the project's summed-up recaps mark, in the order they were made, and how far
/// those recaps go in each chat.
pub fn marks(project: &str) -> (Vec<Mark>, Reach) {
    let rs: Vec<recaps::Recap> = recaps::index(project).into_iter().filter(|r| r.summarized()).collect();
    let mut reach = Reach::new();
    for r in &rs {
        let e = reach.entry(r.chat.clone()).or_insert(0);
        *e = (*e).max(r.to);
    }
    let mut out: Vec<Mark> = rs
        .iter()
        .flat_map(|r| {
            r.draft.chapters.iter().flat_map(|c| &c.marks).filter(|m| m.kind == "decision").enumerate().map(|(k, m)| Mark { id: format!("{}.{}", r.id, k + 1), at: m.at, recap: r.id, chat: r.chat.clone(), when: when_in(r, m.at), text: m.text.clone() })
        })
        .collect();
    out.sort_by(|a, b| (a.when, &a.chat, a.at).cmp(&(b.when, &b.chat, b.at)));
    (out, reach)
}

/// The decisions (by id, as `marks` numbers them) whose recap could not find the human's yes for
/// them: made at an agent's message before decisions named one (`recaps::migrate`). Shown and
/// searched as unconfirmed, not given to an agent as the human's.
pub fn unconfirmed(project: &str) -> std::collections::HashSet<String> {
    recaps::index(project)
        .into_iter()
        .filter(|r| r.summarized())
        .flat_map(|r| {
            let id = r.id;
            r.draft.chapters.iter().flat_map(|c| &c.marks).filter(|m| m.kind == "decision").enumerate().filter(|(_, m)| m.review == "unconfirmed").map(move |(k, _)| format!("{id}.{}", k + 1)).collect::<Vec<_>>()
        })
        .collect()
}

/// What the marks are, in a few characters: it changes when any is added, dropped or reworded.
pub fn basis(marks: &[Mark]) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for m in marks {
        (&m.id, &m.chat, m.at, &m.text).hash(&mut h);
    }
    format!("{:016x}", h.finish())
}

fn same(m: &Mark, i: &Item) -> bool {
    m.id == i.id && m.text == i.text
}

/// What sorting the page out needs now.
#[derive(Debug, PartialEq)]
pub enum Need {
    Nothing,
    /// The recaps grew by a stretch after the page: only these are new.
    New(Vec<Mark>),
    /// Never sorted out, or an earlier recap changed or went: every decision again.
    All,
}

/// `reach`: how far the summed-up recaps go now, in each chat. One with no decisions still moves
/// the page on (to nothing new to judge: `New` with none). A page never sorted out as one (the
/// chats' own read together, or one given back to the agent's judging) is all again.
pub fn need(page: Option<&Page>, marks: &[Mark], reach: &Reach) -> Need {
    let Some(page) = page else { return if marks.is_empty() { Need::Nothing } else { Need::All } };
    if page.basis.is_empty() && !marks.is_empty() {
        return Need::All;
    }
    let had = |chat: &str| page.reach.get(chat).copied().unwrap_or(0);
    if page.basis == basis(marks) {
        return if reach.iter().any(|(c, n)| *n > had(c)) { Need::New(Vec::new()) } else { Need::Nothing };
    }
    let gone = page.items.iter().any(|i| !marks.iter().any(|m| same(m, i)));
    let new: Vec<Mark> = marks.iter().filter(|m| !page.items.iter().any(|i| same(m, i))).cloned().collect();
    if gone || new.iter().any(|m| m.at <= had(&m.chat)) {
        Need::All
    } else {
        Need::New(new)
    }
}

/// One decision the agent says a later one replaced (ids already read back from its labels):
/// all of it, or only a part (`partial`: it still holds).
#[derive(Debug, Clone, Default)]
pub struct Verdict {
    pub id: String,
    pub by: String,
    pub why: String,
    pub partial: bool,
}

/// All a sorting out came to: what no longer holds, the chapter of each decision it judged, and
/// which of those it judged (`judged_importance`) are important.
#[derive(Debug, Clone, Default)]
pub struct Answer {
    pub items: Vec<Verdict>,
    /// (chapter title, ids), in the order they are read.
    pub chapters: Vec<(String, Vec<String>)>,
    pub important: Vec<String>,
    pub judged_importance: Vec<String>,
}

/// Verdicts checked against the order things happened in: only a decision made after another
/// replaces it, and both must be among those listed (`known`: id → when it was made). All that is wrong,
/// in one error to send back (in the labels the agent was shown, by `label`).
pub fn check(verdicts: &[Verdict], known: &[(String, u64)], label: &dyn Fn(&str) -> String) -> Result<(), String> {
    let at = |id: &str| known.iter().find(|(k, _)| k == id).map(|(_, a)| *a);
    let mut bad = Vec::new();
    for v in verdicts {
        match (at(&v.id), at(&v.by)) {
            (None, _) => bad.push(format!("{} is not one of the decisions listed", label(&v.id))),
            (_, None) => bad.push(format!("{}: replaced by {}, which is not one of the decisions listed", label(&v.id), label(&v.by))),
            (Some(a), Some(b)) if b <= a => bad.push(format!("{}: replaced by {}, which wasn't made after it: only a later decision replaces one", label(&v.id), label(&v.by))),
            _ => {}
        }
    }
    if bad.is_empty() {
        Ok(())
    } else {
        Err(bad.join("; "))
    }
}

/// The page sorted out: `marks` as they are now; those `asked` about in force unless a verdict
/// says a later one replaced them, the rest as they were (`old`); the human's own as they set
/// them; each with the chapter the answer gave it, else the one it had.
pub fn apply(old: Option<&Page>, marks: &[Mark], reach: &Reach, asked: &[String], answer: &Answer, kind: &str, now: u64) -> Page {
    let important = |id: &str| answer.important.iter().any(|x| x == id);
    let chapter_of = |id: &str| answer.chapters.iter().find(|(_, ids)| ids.iter().any(|x| x == id)).map(|(t, _)| t.trim().to_string()).filter(|t| !t.is_empty());
    let mut items = Vec::with_capacity(marks.len());
    for m in marks {
        let before = old.and_then(|p| p.items.iter().find(|i| same(m, i)));
        let mut item = match before {
            Some(b) if b.judged.settled() => b.clone(),
            _ if asked.contains(&m.id) => {
                let v = answer.items.iter().find(|v| v.id == m.id && !v.partial);
                let partly = answer.items.iter().filter(|p| p.id == m.id && p.partial && v.is_none()).map(|p| Partly { by: p.by.clone(), why: p.why.trim().to_string() }).collect();
                Item {
                    id: m.id.clone(),
                    at: m.at,
                    recap: m.recap,
                    chat: m.chat.clone(),
                    when: m.when,
                    text: m.text.clone(),
                    status: if v.is_some() { Status::Replaced } else { Status::InForce },
                    by: v.map(|v| v.by.clone()),
                    why: v.map(|v| v.why.trim().to_string()).unwrap_or_default(),
                    judged: Judged::Llm,
                    chapter: before.map(|b| b.chapter.clone()).unwrap_or_default(),
                    important: before.is_some_and(|b| b.important),
                    rewritten: before.and_then(|b| b.rewritten.clone()),
                    partly,
                }
            }
            Some(b) => b.clone(),
            None => Item::of(m),
        };
        // Importance as the answer gave it, on a run that judged it; else as it was.
        if answer.judged_importance.iter().any(|x| x == &m.id) {
            item.important = important(&m.id);
        }
        item.recap = m.recap;
        item.at = m.at;
        item.chat = m.chat.clone();
        item.when = m.when;
        if let Some(c) = chapter_of(&m.id) {
            item.chapter = c;
        }
        items.push(item);
    }
    // A replaced one whose replacer is gone (its recap was deleted) holds again, until judged again.
    let ids: Vec<String> = items.iter().map(|i| i.id.clone()).collect();
    for i in items.iter_mut().filter(|i| !i.judged.settled() && i.status == Status::Replaced && i.by.is_some()) {
        if !i.by.as_ref().is_some_and(|b| ids.contains(b)) {
            i.status = Status::InForce;
            i.by = None;
            i.why.clear();
        }
    }
    for i in items.iter_mut() {
        i.partly.retain(|p| ids.contains(&p.by));
    }
    let had = |i: &Item| old.is_some_and(|p| p.items.iter().any(|o| o.id == i.id && o.text == i.text));
    let added = items.iter().filter(|i| !had(i)).count();
    let replaced = items.iter().filter(|i| i.status == Status::Replaced && !old.is_some_and(|p| p.items.iter().any(|o| o.id == i.id && o.status == Status::Replaced))).count();
    let mut log = old.map(|p| p.log.clone()).unwrap_or_default();
    log.push(LogLine { time: now, kind: kind.into(), added, replaced, model: String::new(), tokens_in: 0, tokens_out: 0, cost_usd: None, secs: 0, skipped: 0 });
    if log.len() > 50 {
        log.drain(..log.len() - 50);
    }
    // Chapters in the answer's order (a run on all) or as they were with the new ones after; those left empty go.
    let mut chapters: Vec<String> = if kind == "all" { Vec::new() } else { old.map(|p| p.chapters.clone()).unwrap_or_default() };
    for (t, _) in &answer.chapters {
        let t = t.trim().to_string();
        if !t.is_empty() && !chapters.contains(&t) {
            chapters.push(t);
        }
    }
    chapters.retain(|c| items.iter().any(|i| &i.chapter == c));
    let added = old.map(|p| p.added.clone()).unwrap_or_default();
    Page { upto: 0, reach: reach.clone(), built: now, basis: basis(marks), items, chapters, added, log }
}

/// Set one decision's state by hand (`None`: back to the agent's judging, from the next sorting).
pub fn set(page: &mut Page, id: &str, status: Option<Status>, by: Option<String>) -> Result<(), String> {
    let i = page.items.iter_mut().find(|i| i.id == id).ok_or("no such decision")?;
    match status {
        Some(s) => {
            i.status = s;
            i.by = by.filter(|_| s == Status::Replaced);
            i.why = String::new();
            i.judged = Judged::Human;
        }
        None => {
            i.judged = Judged::Llm;
            // Judged again on the next sorting out of all.
            page.basis = String::new();
        }
    }
    Ok(())
}

/// A correction a checked doubt made, one line of `decisions/<chat>.fixes.jsonl`: laid over the
/// decisions as they are worked out (`apply_fixes`), so sorting the Wiki out again never loses it.
/// It holds for the version of the decision it was made on; once that decision's words change
/// (its recap summed up again), it no longer applies, and the doubt can be raised again.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Fix {
    pub time: u64,
    /// "retire", "rewrite" or "add"; "pin" / "unpin" from the human's 👍 (agents/rate.rs).
    pub kind: String,
    /// The decision (retire, rewrite), or the one added ("m.<message>.<time>").
    pub id: String,
    /// Its version when fixed (retire, rewrite).
    #[serde(default)]
    pub v: String,
    /// Rewrite, add: the words. Add: its chapter.
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub chapter: String,
    /// The message that settles it: changed it (retire), says it (add, rewrite).
    pub at: u64,
    /// Words of that message, as it has them: what was checked to be there.
    pub quote: String,
    /// What was found, in a sentence; the doubted message.
    #[serde(default)]
    pub why: String,
    #[serde(default)]
    pub doubt: String,
    /// The chat of the message `at` (from its file's name), and about when that was (ms; 0: unknown).
    #[serde(default, skip_serializing)]
    pub chat: String,
    #[serde(default)]
    pub when: u64,
}

fn fixes_path(project: &str, chat: &str) -> PathBuf {
    ddir(project).join(format!("{chat}.fixes.jsonl"))
}

/// Keep a correction: appended, so one made while the Wiki is sorted out is never written over.
pub fn log_fix(project: &str, chat: &str, fix: &Fix) -> Result<(), String> {
    let p = fixes_path(project, chat);
    std::fs::create_dir_all(p.parent().unwrap()).map_err(|e| e.to_string())?;
    let line = serde_json::to_string(fix).map_err(|e| e.to_string())? + "\n";
    use std::io::Write;
    std::fs::OpenOptions::new().create(true).append(true).open(&p).and_then(|mut f| f.write_all(line.as_bytes())).map_err(|e| e.to_string())
}

/// Every chat's corrections, in the order they were made.
pub fn fixes(project: &str) -> Vec<Fix> {
    let mut out: Vec<Fix> = per_chat(project, ".fixes.jsonl")
        .into_iter()
        .flat_map(|(chat, p)| std::fs::read_to_string(p).map(|s| s.lines().filter_map(|l| serde_json::from_str::<Fix>(l).ok()).map(|f| Fix { chat: chat.clone(), ..f }).collect::<Vec<_>>()).unwrap_or_default())
        .collect();
    out.sort_by_key(|f| f.time);
    out
}

/// The corrections laid over the decisions, in the order they were made: each only on the
/// version it was made on (a rewrite makes a new one, which later fixes are on).
pub fn apply_fixes(items: &mut Vec<Item>, fixes: &[Fix]) {
    for f in fixes {
        match f.kind.as_str() {
            "retire" | "rewrite" => {
                let by = items.iter().filter(|i| i.at == f.at && i.chat == f.chat).map(|i| i.id.clone()).collect::<Vec<_>>();
                let Some(i) = items.iter_mut().find(|i| i.id == f.id && i.version() == f.v) else { continue };
                if f.kind == "retire" {
                    i.status = Status::Replaced;
                    // Replaced by the decision made at that message, if there is just one.
                    i.by = (by.len() == 1).then(|| by[0].clone());
                    i.why = format!("#{}: {}", f.at, f.why);
                    i.judged = Judged::Check;
                } else {
                    i.rewritten = Some(f.text.clone());
                }
            }
            // The human's 👍 on an agent's answer (agents/rate.rs): what it settles, kept as theirs.
            "pin" if !items.iter().any(|i| i.id == f.id) => items.push(Item {
                id: f.id.clone(),
                at: f.at,
                recap: 0,
                chat: f.chat.clone(),
                when: if f.when > 0 { f.when } else { f.time },
                text: f.text.clone(),
                status: Status::InForce,
                by: None,
                why: String::new(),
                judged: Judged::Human,
                chapter: f.chapter.clone(),
                important: false,
                rewritten: None,
                partly: Vec::new(),
            }),
            // That 👍 taken back.
            "unpin" => items.retain(|i| i.id != f.id),
            "add" if !items.iter().any(|i| i.id == f.id) => items.push(Item {
                id: f.id.clone(),
                at: f.at,
                recap: 0,
                chat: f.chat.clone(),
                when: if f.when > 0 { f.when } else { f.time },
                text: f.text.clone(),
                status: Status::InForce,
                by: None,
                why: String::new(),
                judged: Judged::Check,
                chapter: f.chapter.clone(),
                important: false,
                rewritten: None,
                partly: Vec::new(),
            }),
            _ => {}
        }
    }
    items.sort_by(|a, b| (a.when, &a.chat, a.at).cmp(&(b.when, &b.chat, b.at)));
}

/// What happened to a decision, one line of `decisions/<chat>.events.jsonl`: found by `wiki_read`,
/// its message opened with `chat_read`, or a doubt the human raised settled about it. (Being
/// handed to an agent isn't counted: that it was there doesn't say it was any use. Being used is
/// read from the agents' messages that cite it: see `cited`.)
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Event {
    pub time: u64,
    /// "found", "opened", or a doubt's verdict: "supported", "misused", "missed", "outdated",
    /// "unclear", "missing", "unverified".
    pub kind: String,
    pub id: String,
    /// The member (found, opened), or the doubted message's id.
    #[serde(default)]
    pub by: String,
    /// The decision's version then (see `Item::version`).
    #[serde(default)]
    pub v: String,
}

fn events_path(project: &str, chat: &str) -> PathBuf {
    ddir(project).join(format!("{chat}.events.jsonl"))
}

pub fn log(project: &str, chat: &str, events: &[Event]) {
    if events.is_empty() {
        return;
    }
    let p = events_path(project, chat);
    let _ = std::fs::create_dir_all(p.parent().unwrap());
    let lines: String = events.iter().filter_map(|e| serde_json::to_string(e).ok()).map(|l| l + "\n").collect();
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
        let _ = f.write_all(lines.as_bytes());
    }
}

/// Every chat's events, in the order they happened.
pub fn events(project: &str) -> Vec<Event> {
    let mut out: Vec<Event> = per_chat(project, ".events.jsonl").into_iter().flat_map(|(_, p)| std::fs::read_to_string(p).map(|s| s.lines().filter_map(|l| serde_json::from_str::<Event>(l).ok()).collect::<Vec<_>>()).unwrap_or_default()).collect();
    out.sort_by_key(|e| e.time);
    out
}

/// What a decision went through, counted.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct Counts {
    /// Found by `wiki_read`, its message opened, cited in an agent's message.
    pub found: u32,
    pub opened: u32,
    pub used: u32,
    /// Doubts raised about a message it was in, and what checking them found; errors only those
    /// against its present version (an error on words since rewritten isn't its own).
    pub doubts: u32,
    pub wrong: u32,
    pub missed: u32,
    pub misused: u32,
    /// When it was last found, opened or used (ms).
    pub last: u64,
}

/// Looking a decision up again within this long counts once (ms).
const LOOK_AGAIN: u64 = 10 * 60_000;

/// Each decision's counts: from its events, and from the agents' messages citing it (`cited`:
/// (the chat, message number cited, when)).
pub fn counts(items: &[Item], evs: &[Event], cited: &[(String, u64, u64)]) -> std::collections::HashMap<String, Counts> {
    let mut out: std::collections::HashMap<String, Counts> = std::collections::HashMap::new();
    for i in items {
        let c = out.entry(i.id.clone()).or_default();
        let v = i.version();
        // Looking the same one up again within a while is the same look.
        let mut seen: Vec<(&str, &str, u64)> = Vec::new();
        for e in evs.iter().filter(|e| e.id == i.id) {
            if matches!(e.kind.as_str(), "found" | "opened") {
                if seen.iter().any(|(k, b, t)| *k == e.kind && *b == e.by && e.time.saturating_sub(*t) < LOOK_AGAIN) {
                    continue;
                }
                seen.push((&e.kind, &e.by, e.time));
            }
            match e.kind.as_str() {
                "found" => c.found += 1,
                "opened" => c.opened += 1,
                k => {
                    c.doubts += 1;
                    let now = e.v.is_empty() || e.v == v;
                    match k {
                        "outdated" | "unclear" if now => c.wrong += 1,
                        "missed" => c.missed += 1,
                        "misused" => c.misused += 1,
                        _ => {}
                    }
                }
            }
            if matches!(e.kind.as_str(), "found" | "opened") {
                c.last = c.last.max(e.time);
            }
        }
        // Cited by its message's number: its use, unless that message holds others too (which one is not known).
        let alone = items.iter().filter(|x| x.at == i.at && x.chat == i.chat).count() == 1;
        for (_, _, t) in cited.iter().filter(|(c, at, _)| alone && *at == i.at && *c == i.chat) {
            c.used += 1;
            c.last = c.last.max(*t);
        }
    }
    out
}

/// How much a decision is worth handing an agent as it joins: important ones first, then by
/// use, fading 30 days (times how much it was used) after it was last used.
pub fn rank(i: &Item, c: &Counts, now: u64) -> f64 {
    let strength = 1.0 + c.found as f64 * 0.5 + c.opened as f64 + c.used as f64 * 2.0 + c.missed as f64 * 3.0;
    let days = if c.last == 0 { 60.0 } else { (now.saturating_sub(c.last)) as f64 / 86_400_000.0 };
    let fresh = (-days / (30.0 * strength)).exp();
    let base = if i.important { 10.0 } else { 3.0 } + strength.ln();
    let floor = if i.important { 0.6 } else { 0.3 };
    base * (floor + (1.0 - floor) * fresh)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_thumbs_up_is_the_humans_until_taken_back() {
        let fix = |kind: &str, id: &str, time: u64| Fix { time, kind: kind.into(), id: id.into(), v: String::new(), text: "Guests are kept 30 days".into(), chapter: String::new(), at: 7, quote: String::new(), why: String::new(), doubt: String::new(), chat: "c".into(), when: 5 };
        let mut items = Vec::new();
        apply_fixes(&mut items, &[fix("pin", "p.7.1.0", 1)]);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].judged, Judged::Human);
        assert_eq!(items[0].status, Status::InForce);
        assert_eq!(items[0].recap, 0);
        let mut items = Vec::new();
        apply_fixes(&mut items, &[fix("pin", "p.7.1.0", 1), fix("unpin", "p.7.1.0", 2)]);
        assert!(items.is_empty());
    }

    fn m(id: &str, at: u64, text: &str) -> Mark {
        Mark { id: id.into(), at, recap: id.split('.').next().unwrap().parse().unwrap(), chat: "c".into(), when: at, text: text.into() }
    }
    /// How far chat "c" goes.
    fn r(n: u64) -> Reach {
        Reach::from([("c".to_string(), n)])
    }
    fn cite(xs: &[(u64, u64)]) -> Vec<(String, u64, u64)> {
        xs.iter().map(|(a, t)| ("c".to_string(), *a, *t)).collect()
    }
    fn v(id: &str, by: &str) -> Verdict {
        Verdict { id: id.into(), by: by.into(), ..Default::default() }
    }
    fn ans(items: Vec<Verdict>) -> Answer {
        Answer { items, chapters: vec![], ..Default::default() }
    }
    fn ids(ms: &[Mark]) -> Vec<String> {
        ms.iter().map(|m| m.id.clone()).collect()
    }

    #[test]
    fn a_stretch_at_the_end_is_new_anything_else_is_all_again() {
        let marks = vec![m("1.1", 3, "a"), m("2.1", 12, "b")];
        assert_eq!(need(None, &marks, &r(20)), Need::All, "never sorted out");
        let page = apply(None, &marks, &r(20), &ids(&marks), &ans(vec![]), "all", 1);
        assert_eq!(need(Some(&page), &marks, &r(20)), Need::Nothing);
        let grown = vec![m("1.1", 3, "a"), m("2.1", 12, "b"), m("3.1", 25, "c")];
        assert_eq!(need(Some(&page), &grown, &r(30)), Need::New(vec![m("3.1", 25, "c")]));
        assert_eq!(need(Some(&page), &marks, &r(40)), Need::New(vec![]), "a recap with no decisions still moves it on");
        // Recap 1 summed up again: one more decision, inside what was sorted out.
        let redone = vec![m("1.1", 3, "a"), m("1.2", 7, "a2"), m("2.1", 12, "b")];
        assert_eq!(need(Some(&page), &redone, &r(20)), Need::All);
        // Reworded, or its recap deleted.
        assert_eq!(need(Some(&page), &[m("1.1", 3, "a!"), m("2.1", 12, "b")], &r(20)), Need::All);
        assert_eq!(need(Some(&page), &[m("2.1", 12, "b")], &r(20)), Need::All);
    }

    #[test]
    fn two_decisions_at_one_message_are_judged_apart() {
        // #2131 holds two: the browser one is replaced, the other isn't.
        let marks = vec![m("1.1", 2131, "瀏覽器加一般模式"), m("1.2", 2131, "ask_write 開放改標題"), m("2.1", 2290, "不做內建瀏覽器")];
        let page = apply(None, &marks, &r(3000), &ids(&marks), &ans(vec![v("1.1", "2.1")]), "all", 1);
        assert_eq!(page.items.iter().map(|i| i.status).collect::<Vec<_>>(), vec![Status::Replaced, Status::InForce, Status::InForce]);
    }

    #[test]
    fn one_changed_only_in_part_still_holds() {
        // 1.1 split writing and big chapters cut; 2.1 only lifts the cap on chapters.
        let marks = vec![m("1.1", 3290, "分段寫總結，章節過大要拆"), m("2.1", 6809, "不限章節數"), m("2.2", 6900, "總結改一次寫完")];
        let partial = Verdict { partial: true, why: "只改章數".into(), ..v("1.1", "2.1") };
        let page = apply(None, &marks, &r(7000), &ids(&marks), &ans(vec![partial.clone()]), "all", 1);
        assert_eq!((page.items[0].status, page.items[0].partly.len()), (Status::InForce, 1));
        // Replaced whole by a later one too: replaced, the part no longer said.
        let page = apply(None, &marks, &r(7000), &ids(&marks), &ans(vec![partial, v("1.1", "2.2")]), "all", 1);
        assert_eq!((page.items[0].status, page.items[0].by.as_deref(), page.items[0].partly.len()), (Status::Replaced, Some("2.2"), 0));
    }

    #[test]
    fn only_a_later_decision_replaces_one() {
        let known: Vec<(String, u64)> = vec![("1.1".into(), 3), ("1.2".into(), 3), ("2.1".into(), 12)];
        let l = |s: &str| s.to_string();
        assert!(check(&[v("1.1", "2.1")], &known, &l).is_ok());
        assert!(check(&[v("2.1", "1.1")], &known, &l).unwrap_err().contains("wasn't made after"));
        assert!(check(&[v("1.1", "1.2")], &known, &l).is_err(), "the same message: not after");
        assert!(check(&[v("1.1", "9.9")], &known, &l).unwrap_err().contains("not one of"));
    }

    #[test]
    fn the_humans_states_stay_and_a_lost_replacer_puts_one_back() {
        let marks = vec![m("1.1", 3, "a"), m("2.1", 12, "b"), m("2.2", 20, "c")];
        let all = ids(&marks);
        let mut page = apply(None, &marks, &r(30), &all, &ans(vec![v("1.1", "2.1")]), "all", 1);
        assert_eq!(page.items[0].status, Status::Replaced);
        set(&mut page, "2.1", Some(Status::NotDecision), None).unwrap();
        // Sorted out again: the agent says nothing of #12, the human's state stays.
        let again = apply(Some(&page), &marks, &r(30), &all, &ans(vec![]), "all", 2);
        assert_eq!(again.items[1].status, Status::NotDecision);
        assert_eq!(again.items[1].judged, Judged::Human);
        assert_eq!(again.items[0].status, Status::InForce);
        // Recap 2 deleted: 1.1 was replaced by 2.1, which is gone, so it holds again.
        let left = apply(Some(&page), &marks[..1], &r(10), &[], &ans(vec![]), "all", 2);
        assert_eq!(left.items[0].status, Status::InForce);
    }

    #[test]
    fn chapters_keep_their_order_and_a_new_one_joins_its_own() {
        let marks = vec![m("1.1", 3, "a"), m("2.1", 12, "b"), m("2.2", 20, "c")];
        let a = Answer { items: vec![v("1.1", "2.1")], chapters: vec![("側欄".into(), vec!["1.1".into(), "2.1".into()]), ("發版".into(), vec!["2.2".into()])], ..Default::default() };
        let page = apply(None, &marks, &r(30), &ids(&marks), &a, "all", 1);
        assert_eq!(page.chapters, vec!["側欄", "發版"]);
        assert_eq!(page.items.iter().map(|i| i.chapter.as_str()).collect::<Vec<_>>(), vec!["側欄", "側欄", "發版"]);
        let grown = vec![m("1.1", 3, "a"), m("2.1", 12, "b"), m("2.2", 20, "c"), m("3.1", 31, "d")];
        let b = Answer { items: vec![v("2.2", "3.1")], chapters: vec![("發版".into(), vec!["3.1".into()])], ..Default::default() };
        let next = apply(Some(&page), &grown, &r(40), &["2.2".into(), "3.1".into()], &b, "new", 2);
        assert_eq!(next.items[1].chapter, "側欄");
        assert_eq!(next.items[3].chapter, "發版");
        assert_eq!(next.items[2].status, Status::Replaced);
        assert_eq!(next.chapters, vec!["側欄", "發版"]);
    }

    #[test]
    fn counts_follow_the_version_and_rank_keeps_the_important() {
        let marks = vec![m("1.1", 3, "a"), m("2.1", 12, "b")];
        let mut page = apply(None, &marks, &r(20), &ids(&marks), &ans(vec![]), "all", 1);
        let v_old = page.items[0].version();
        let ev = |kind: &str, v: &str| Event { time: 10, kind: kind.into(), id: "1.1".into(), by: "x".into(), v: v.into() };
        let evs = vec![ev("found", &v_old), ev("opened", &v_old), ev("outdated", &v_old), ev("missed", &v_old)];
        let c = counts(&page.items, &evs, &cite(&[(3, 50), (3, 60), (12, 70)]));
        assert_eq!((c["1.1"].found, c["1.1"].opened, c["1.1"].used, c["1.1"].doubts, c["1.1"].wrong, c["1.1"].missed), (1, 1, 2, 2, 1, 1));
        assert_eq!(c["1.1"].last, 60);
        // Rewritten: the error on the old words isn't its own any more.
        page.items[0].rewritten = Some("a, said clearer".into());
        assert_eq!(counts(&page.items, &evs, &[])["1.1"].wrong, 0);
        // An important one seldom used still ranks over one used a little and long ago.
        let mut imp = page.items[1].clone();
        imp.important = true;
        let plain = page.items[0].clone();
        let day = 86_400_000;
        let used_long_ago = Counts { used: 2, last: 1, ..Default::default() };
        assert!(rank(&imp, &Counts::default(), 200 * day) > rank(&plain, &used_long_ago, 200 * day));
    }

    #[test]
    fn corrections_hold_for_the_words_they_were_made_on() {
        let marks = vec![m("1.1", 3, "a"), m("2.1", 12, "b"), m("2.2", 12, "c")];
        let page = apply(None, &marks, &r(20), &ids(&marks), &ans(vec![]), "all", 1);
        let fix = |kind: &str, id: &str, v: &str, text: &str, at: u64| Fix { time: 1, kind: kind.into(), id: id.into(), v: v.into(), text: text.into(), chapter: String::new(), at, quote: "q".into(), why: "w".into(), doubt: "d".into(), chat: "c".into(), when: at };
        let v1 = page.items[0].version();
        let fixes = vec![fix("rewrite", "1.1", &v1, "a, clearer", 3), fix("retire", "1.1", &version_of("a, clearer"), "", 15), fix("add", "m.18.1", "", "new rule", 18)];
        let mut items = page.items.clone();
        apply_fixes(&mut items, &fixes);
        assert_eq!(items[0].words(), "a, clearer");
        assert_eq!((items[0].status, items[0].judged), (Status::Replaced, Judged::Check), "the retire was on the rewritten words");
        assert_eq!(items.last().map(|i| (i.id.as_str(), i.at)), Some(("m.18.1", 18)));
        // Its recap summed up again with other words: the corrections no longer apply.
        let mut redone = apply(None, &[m("1.1", 3, "a!"), m("2.1", 12, "b"), m("2.2", 12, "c")], &r(20), &["1.1".into(), "2.1".into(), "2.2".into()], &ans(vec![]), "all", 2).items;
        apply_fixes(&mut redone, &fixes[..2]);
        assert_eq!((redone[0].words(), redone[0].status), ("a!", Status::InForce));
        // Two at one message: citing #12 isn't counted to either.
        let c = counts(&page.items, &[], &cite(&[(12, 5), (3, 6)]));
        assert_eq!((c["2.1"].used, c["2.2"].used, c["1.1"].used), (0, 0, 1));
    }

    #[test]
    fn a_later_decision_in_another_chat_replaces_one() {
        let mut marks = vec![m("1.1", 900, "a"), m("2.1", 5, "b")];
        // Chat "d"'s #5 was made after chat "c"'s #900.
        marks[1].chat = "d".into();
        marks[1].when = 1000;
        let reach = Reach::from([("c".to_string(), 950), ("d".to_string(), 10)]);
        let known: Vec<(String, u64)> = marks.iter().map(|m| (m.id.clone(), m.when)).collect();
        assert!(check(&[v("1.1", "2.1")], &known, &|s: &str| s.to_string()).is_ok());
        let page = apply(None, &marks, &reach, &ids(&marks), &ans(vec![v("1.1", "2.1")]), "all", 1);
        assert_eq!((page.items[0].status, page.items[1].chat.as_str()), (Status::Replaced, "d"));
        assert_eq!(need(Some(&page), &marks, &reach), Need::Nothing);
        // Chat "d" goes on: only its new stretch; a page never sorted out as one is all again.
        assert_eq!(need(Some(&page), &marks, &Reach::from([("c".to_string(), 950), ("d".to_string(), 30)])), Need::New(vec![]));
        assert_eq!(need(Some(&Page { basis: String::new(), ..page.clone() }), &marks, &reach), Need::All);
    }

    #[test]
    fn the_chats_own_pages_are_read_as_the_projects_until_it_has_one() {
        let project = format!("wiki-merge-{}", std::process::id());
        let _ = std::fs::remove_dir_all(recaps::dir(&project));
        std::fs::create_dir_all(ddir(&project)).unwrap();
        let mut a = apply(None, &[m("1.1", 3, "a")], &r(10), &["1.1".into()], &ans(vec![]), "all", 1);
        set(&mut a, "1.1", Some(Status::NotDecision), None).unwrap();
        a.upto = 10;
        let b = Page { upto: 7, items: vec![Item::of(&m("2.1", 5, "b"))], chapters: vec!["發版".into()], ..Default::default() };
        // As a chat's own page was written: `upto`, no `reach`, items without their chat.
        let old = |p: &Page| {
            let mut v = serde_json::to_value(p).unwrap();
            v["upto"] = p.upto.into();
            v.as_object_mut().unwrap().remove("reach");
            for i in v["items"].as_array_mut().unwrap() {
                i.as_object_mut().unwrap().remove("chat");
            }
            v.to_string()
        };
        std::fs::write(ddir(&project).join("chatA.json"), old(&a)).unwrap();
        std::fs::write(ddir(&project).join("chatB.json"), old(&b)).unwrap();
        std::fs::write(ddir(&project).join("chatB.events.jsonl"), "{\"time\":1,\"kind\":\"found\",\"id\":\"2.1\"}\n").unwrap();
        let page = load(&project).unwrap();
        assert_eq!(page.reach, Reach::from([("chatA".to_string(), 10), ("chatB".to_string(), 7)]));
        assert_eq!(page.items.iter().map(|i| (i.id.as_str(), i.chat.as_str())).collect::<Vec<_>>(), vec![("1.1", "chatA"), ("2.1", "chatB")]);
        assert_eq!((page.items[0].status, page.items[0].judged), (Status::NotDecision, Judged::Human), "the human's state comes along");
        assert_eq!(page.chapters, vec!["發版"]);
        assert_eq!(need(Some(&page), &[m("1.1", 3, "a")], &r(10)), Need::All, "sorted out again as one");
        assert_eq!(events(&project).len(), 1);
        // Once the project's is saved, it is the one read.
        save(&project, &Page { basis: "x".into(), ..Default::default() }).unwrap();
        assert_eq!(load(&project).unwrap().basis, "x");
        let _ = std::fs::remove_dir_all(recaps::dir(&project));
    }
}
