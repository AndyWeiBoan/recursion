//! A project's Wiki: the decisions made in its chats, each with a state (in force, replaced by a
//! later one, moved out, or, the human says, not a decision after all) and a chapter (its subject).
//! It is a record of its own, `recaps/<project>/decisions/_wiki.json`: recaps bring decisions to
//! it, and one written again can add or reword some, but never takes any away. Only the human, and
//! the tidying they ask for (agents/decide.rs), move one out, and that can be undone.
//!
//! A decision has an id of its own, never changed nor used again; people and agents know it by its
//! message (`at`, its chat's). One message can hold several. `seen` says which decision each mark
//! of a recap went into, so a recap written again is only asked about the marks that are new.
//! Every change is kept, before and after, in `_wiki.log.jsonl`: what undoing one reads.
//!
//! (Before, the Wiki was worked out from the recaps each time: `_project.json`, with a decision
//! known by its recap and place in it. It is turned into this once, and left as it was.)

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
    /// Moved out by a tidying: used once, never agreed to, or said again by another (`by`).
    Out,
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
    /// Its own, for good (one from before the Wiki was kept: `<recap>.<place>`, as it was then).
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
    /// Why it isn't sure, until the human or a tidying settles it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending: Option<Pending>,
    /// Its earlier words, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub history: Vec<Was>,
    /// How a recap written again says it, when the human (or a checked doubt) has set it: shown
    /// for them to take or leave, never put in by itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offer: Option<String>,
    /// The version a tidying last read against its messages and kept.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub checked: String,
}

/// Words a decision had before.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Was {
    pub text: String,
    /// The message it was noted at then, and until when it had them (ms).
    pub at: u64,
    pub until: u64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Unsure {
    /// Its recap found no yes of the human's.
    NoYes,
    /// It may be `other` said again in other words.
    MaybeSame,
    /// A tidying couldn't tell from the messages.
    Unclear,
    /// What replaced it is itself out or unsure. Worked out as it is read (`pending_of`), not kept.
    ReplacerGone,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Pending {
    pub kind: Unsure,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub why: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub other: Option<String>,
}

impl Pending {
    pub fn of(kind: Unsure) -> Pending {
        Pending { kind, why: String::new(), other: None }
    }
}

/// Why `i` isn't sure, if it isn't: as noted on it, or because what replaced it is out or unsure.
/// (What the human set stands.)
pub fn pending_of(i: &Item, all: &[Item]) -> Option<Pending> {
    fn at(i: &Item, all: &[Item], deep: usize) -> Option<Pending> {
        if i.pending.is_some() || i.judged == Judged::Human {
            return i.pending.clone();
        }
        let by = i.by.as_ref().filter(|_| i.status == Status::Replaced && deep > 0)?;
        let holds = |b: &Item| match b.status {
            Status::NotDecision => false,
            // Out because another says the same: that one took its place.
            Status::Out => b.by.is_some(),
            _ => at(b, all, deep - 1).is_none(),
        };
        (!all.iter().find(|x| &x.id == by).is_some_and(holds)).then(|| Pending::of(Unsure::ReplacerGone))
    }
    at(i, all, 50)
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
        Item { id: m.id.clone(), at: m.at, recap: m.recap, chat: m.chat.clone(), when: m.when, text: m.text.clone(), status: Status::InForce, by: None, why: String::new(), judged: Judged::Llm, chapter: String::new(), important: false, rewritten: None, partly: Vec::new(), pending: m.unconfirmed.then(|| Pending::of(Unsure::NoYes)), history: Vec::new(), offer: None, checked: String::new() }
    }
    /// Its words as they stand: rewritten, else as its recap has them.
    pub fn words(&self) -> &str {
        self.rewritten.as_deref().unwrap_or(&self.text)
    }
    /// Which version it is: errors counted on one don't follow it once rewritten.
    pub fn version(&self) -> String {
        version_of(self.words())
    }
    /// Whether `v` is one of its versions, now or before.
    fn had_version(&self, v: &str) -> bool {
        v == self.version() || v == version_of(&self.text) || self.history.iter().any(|w| version_of(&w.text) == v)
    }
    /// Other words for it, the ones it had kept.
    fn reword(&mut self, text: String, now: u64) {
        self.history.push(Was { text: self.words().to_string(), at: self.at, until: now });
        self.text = text;
        self.rewritten = None;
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
    /// A tidying: moved out, marked unsure; its changes in `_wiki.log.jsonl`, and whether undone.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub out: usize,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub unsure: usize,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub batch: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub undone: bool,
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
    /// The marks of recaps taken in (`key`), each with the decision it went into.
    #[serde(default)]
    pub seen: BTreeMap<String, String>,
    /// What a tidying would move out, too many to do without asking the human.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal: Option<Proposal>,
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

/// One a tidying moves out: why, and the one that says the same if that is why.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Move {
    pub id: String,
    pub why: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    /// Its version when judged: reworded since, it stays.
    pub v: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Proposal {
    pub time: u64,
    pub batch: String,
    pub moves: Vec<Move>,
}

/// A decision as a recap marks it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Mark {
    pub id: String,
    pub at: u64,
    pub recap: u64,
    pub chat: String,
    pub when: u64,
    pub text: String,
    /// Its recap found no yes of the human's for it.
    pub unconfirmed: bool,
}

impl Mark {
    /// One of the Wiki's decisions as those who judge it are shown it.
    pub fn from(i: &Item) -> Mark {
        Mark { id: i.id.clone(), at: i.at, recap: i.recap, chat: i.chat.clone(), when: i.when, text: i.words().to_string(), unconfirmed: false }
    }
    /// What it is known by in `seen`: its message and words, whichever recap marks it.
    pub fn key(&self) -> String {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.text.hash(&mut h);
        format!("{}:{}:{:016x}", self.chat, self.at, h.finish())
    }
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

fn wiki_path(project: &str) -> PathBuf {
    ddir(project).join("_wiki.json")
}

/// The Wiki as it was before it was kept (`_project.json`), or the chats' own pages before that,
/// read together.
fn load_old(project: &str) -> Result<Option<Page>, String> {
    if let Ok(s) = std::fs::read_to_string(path(project)) {
        return serde_json::from_str(&s).map(Some).map_err(|e| format!("_project.json: {e}"));
    }
    let olds: Vec<(String, Page)> = per_chat(project, ".json").into_iter().filter_map(|(c, p)| Some((c, std::fs::read_to_string(p).ok().and_then(|s| serde_json::from_str::<Page>(&s).ok())?))).collect();
    if olds.is_empty() {
        return Ok(None);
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
    trim(&mut page.log);
    Ok(Some(page))
}

fn trim(log: &mut Vec<LogLine>) {
    if log.len() > 50 {
        log.drain(..log.len() - 50);
    }
}

/// The Wiki as it was, turned into one kept: each decision with its id, words, state and chapter,
/// and the corrections that were laid over them put in. No model reads anything.
fn converted(project: &str, old: Page) -> Page {
    let mut page = old;
    page.seen = page.items.iter().map(|i| (Mark::from(&Item { rewritten: None, ..i.clone() }).key(), i.id.clone())).collect();
    let unsure: std::collections::HashSet<String> = marks(project).0.iter().filter(|m| m.unconfirmed).map(Mark::key).collect();
    for i in page.items.iter_mut().filter(|i| !i.judged.settled()) {
        if unsure.contains(&Mark::from(&Item { rewritten: None, ..i.clone() }).key()) {
            i.pending = Some(Pending::of(Unsure::NoYes));
        }
    }
    apply_fixes(&mut page.items, &fixes(project));
    page
}

/// Turn the old Wiki into one kept, once: the folder is copied first, what is written is read back
/// and compared, and only then does it count. The old files stay as they were.
fn convert(project: &str) -> Result<Option<Page>, String> {
    let Some(old) = load_old(project)? else { return Ok(None) };
    let n = old.items.len();
    let page = converted(project, old.clone());
    // Every decision still there, as it was, but for what a correction on it says.
    let fixed: std::collections::HashSet<String> = fixes(project).into_iter().map(|f| f.id).collect();
    for i in &old.items {
        let same = page.items.iter().filter(|x| x.id == i.id).collect::<Vec<_>>();
        let ok = same.len() == 1 && (fixed.contains(&i.id) || (same[0].words(), same[0].status, &same[0].by, &same[0].chapter, same[0].judged, &same[0].partly) == (i.words(), i.status, &i.by, &i.chapter, i.judged, &i.partly));
        if !ok {
            return Err(format!("decision {} isn't the same once converted; the old Wiki is kept", i.id));
        }
    }
    let backup = recaps::dir(project).join("decisions-before-1.2.52");
    if !backup.exists() {
        let tmp = recaps::dir(project).join("decisions-before-1.2.52.tmp");
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
        for f in std::fs::read_dir(ddir(project)).map_err(|e| e.to_string())?.flatten().filter(|f| f.path().is_file()) {
            std::fs::copy(f.path(), tmp.join(f.file_name())).map_err(|e| e.to_string())?;
        }
        std::fs::rename(&tmp, &backup).map_err(|e| e.to_string())?;
    }
    let read: Page = serde_json::from_str(&serde_json::to_string(&page).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    if read != (Page { upto: 0, ..page.clone() }) {
        return Err("what was written doesn't read back the same; the old Wiki is kept".into());
    }
    write(project, &page)?;
    tracing::info!(project, before = n, decisions = page.items.len(), "the Wiki is now kept on its own");
    Ok(Some(page))
}

/// One at a time: a change reads the Wiki, makes it and writes it back.
static WIKI: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn read(project: &str) -> Result<Option<Page>, String> {
    match std::fs::read_to_string(wiki_path(project)) {
        Ok(s) => serde_json::from_str(&s).map(Some).map_err(|e| format!("the Wiki's file can't be read: {e}")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => convert(project),
        Err(e) => Err(format!("the Wiki's file can't be read: {e}")),
    }
}

/// The project's Wiki, if it has one. An error leaves the file as it is: nothing is written over it.
pub fn try_load(project: &str) -> Result<Option<Page>, String> {
    let _one = WIKI.lock().unwrap_or_else(|e| e.into_inner());
    read(project)
}

/// As `try_load`; when it can't be converted, the old one read as if it had been.
pub fn load(project: &str) -> Option<Page> {
    try_load(project).unwrap_or_else(|e| {
        tracing::warn!(project, error = e, "the Wiki");
        if wiki_path(project).exists() { None } else { load_old(project).ok().flatten().map(|p| converted(project, p)) }
    })
}

fn write(project: &str, page: &Page) -> Result<(), String> {
    let p = wiki_path(project);
    std::fs::create_dir_all(p.parent().unwrap()).map_err(|e| e.to_string())?;
    let tmp = p.with_extension("json.tmp");
    let text = serde_json::to_string_pretty(page).map_err(|e| e.to_string())?;
    use std::io::Write;
    std::fs::File::create(&tmp).and_then(|mut f| f.write_all(text.as_bytes()).and_then(|_| f.sync_all())).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &p).map_err(|e| e.to_string())
}

/// A change to one decision, a line of `_wiki.log.jsonl`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Change {
    pub time: u64,
    /// What did it: "new", "tidy", "human", "doubt", "thumb", "undo".
    pub op: String,
    /// Those made together, undone together.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub batch: String,
    pub id: String,
    pub before: Option<Item>,
    pub after: Option<Item>,
}

fn changes_path(project: &str) -> PathBuf {
    ddir(project).join("_wiki.log.jsonl")
}

pub fn changes(project: &str) -> Vec<Change> {
    std::fs::read_to_string(changes_path(project)).map(|s| s.lines().filter_map(|l| serde_json::from_str(l).ok()).collect()).unwrap_or_default()
}

/// Change the Wiki: as it is now, not as it was read a while ago. What changed is logged first
/// (cut short in between, the log has a change that isn't there, which undoing passes over).
pub fn update<T>(project: &str, op: &str, batch: &str, f: impl FnOnce(&mut Page) -> Result<T, String>) -> Result<T, String> {
    let _one = WIKI.lock().unwrap_or_else(|e| e.into_inner());
    let old = read(project)?;
    let mut page = old.clone().unwrap_or_default();
    let out = f(&mut page)?;
    page.items.sort_by(|a, b| (a.when, &a.chat, a.at).cmp(&(b.when, &b.chat, b.at)));
    page.chapters.retain(|c| page.items.iter().any(|i| &i.chapter == c));
    trim(&mut page.log);
    let had: std::collections::HashMap<&str, &Item> = old.iter().flat_map(|p| &p.items).map(|i| (i.id.as_str(), i)).collect();
    let time = crate::workspace::now_ms();
    let line = |id: &str, before: Option<&Item>, after: Option<&Item>| serde_json::to_string(&Change { time, op: op.into(), batch: batch.into(), id: id.into(), before: before.cloned(), after: after.cloned() }).map(|l| l + "\n").map_err(|e| e.to_string());
    let mut lines = String::new();
    for i in &page.items {
        let before = had.get(i.id.as_str()).copied();
        if before != Some(i) {
            lines.push_str(&line(&i.id, before, Some(i))?);
        }
    }
    for i in had.values().filter(|i| !page.items.iter().any(|x| x.id == i.id)) {
        lines.push_str(&line(&i.id, Some(i), None)?);
    }
    if !lines.is_empty() {
        std::fs::create_dir_all(ddir(project)).map_err(|e| e.to_string())?;
        use std::io::Write;
        std::fs::OpenOptions::new().create(true).append(true).open(changes_path(project)).and_then(|mut f| f.write_all(lines.as_bytes())).map_err(|e| e.to_string())?;
    }
    write(project, &page)?;
    Ok(out)
}

/// Put back what `batch` changed: each decision as it was before, but those changed again since,
/// which stay as they are and are given back.
pub fn undo(project: &str, batch: &str) -> Result<Vec<String>, String> {
    let done: Vec<Change> = changes(project).into_iter().filter(|c| !batch.is_empty() && c.batch == batch && c.op != "undo").collect();
    if done.is_empty() {
        return Err(crate::tr!("wiki.err.noBatch"));
    }
    let state = |i: &Item| (i.status, i.by.clone(), i.why.clone(), i.words().to_string(), i.judged, i.pending.clone(), i.partly.clone());
    update(project, "undo", batch, |page| {
        let mut left = Vec::new();
        for c in done.iter().rev() {
            let (Some(before), Some(after)) = (&c.before, &c.after) else { continue };
            let Some(i) = page.items.iter_mut().find(|i| i.id == c.id) else { continue };
            if state(i) == state(after) {
                *i = Item { chapter: i.chapter.clone(), important: i.important, recap: i.recap, offer: i.offer.clone(), ..before.clone() };
            } else if !left.contains(&c.id) && state(i) != state(before) {
                left.push(c.id.clone());
            }
        }
        for l in page.log.iter_mut().filter(|l| l.batch == batch) {
            l.undone = true;
        }
        if page.proposal.as_ref().is_some_and(|p| p.batch == batch) {
            page.proposal = None;
        }
        Ok(left)
    })
}

/// A new decision's id: never one there was.
pub fn new_id() -> String {
    format!("w{}", crate::model::new_id())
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
            r.draft.chapters.iter().flat_map(|c| &c.marks).filter(|m| m.kind == "decision").enumerate().map(|(k, m)| Mark { id: format!("{}.{}", r.id, k + 1), at: m.at, recap: r.id, chat: r.chat.clone(), when: when_in(r, m.at), text: m.text.clone(), unconfirmed: m.review == "unconfirmed" })
        })
        .collect();
    out.sort_by(|a, b| (a.when, &a.chat, a.at).cmp(&(b.when, &b.chat, b.at)));
    (out, reach)
}

/// The marks the Wiki hasn't taken in, each once.
pub fn fresh(page: Option<&Page>, marks: &[Mark]) -> Vec<Mark> {
    let mut had = std::collections::HashSet::new();
    marks.iter().filter(|m| page.is_none_or(|p| !p.seen.contains_key(&m.key())) && had.insert(m.key())).cloned().collect()
}

/// A mark is set against the decisions made at its message or within this many of it.
pub const NEAR: u64 = 6;

/// The decisions `m` may be, said again in other words: made about there, and not still marked
/// as they are by a recap (`marks`: then they stand for themselves).
pub fn near<'a>(page: &'a Page, marks: &[Mark], m: &Mark) -> Vec<&'a Item> {
    let standing: std::collections::HashSet<&String> = marks.iter().filter_map(|x| page.seen.get(&x.key())).collect();
    page.items.iter().filter(|i| i.chat == m.chat && i.at.abs_diff(m.at) <= NEAR && !standing.contains(&i.id)).collect()
}

/// What the Wiki needs now.
#[derive(Debug, PartialEq)]
pub enum Need {
    Nothing,
    /// These marks are to be taken in (none: the recaps only go further).
    New(Vec<Mark>),
}

/// `reach`: how far the summed-up recaps go now, in each chat. One with no decisions still moves
/// the page on (to nothing new to judge: `New` with none). Marks that went are nothing: what they
/// brought stays.
pub fn need(page: Option<&Page>, marks: &[Mark], reach: &Reach) -> Need {
    let new = fresh(page, marks);
    let further = page.is_some_and(|p| reach.iter().any(|(c, n)| *n > p.reach.get(c).copied().unwrap_or(0)));
    if new.is_empty() && !further { Need::Nothing } else { Need::New(new) }
}

/// One decision the agent says a later one replaced (ids already read back from its labels):
/// all of it, or only a part (`partial`: it still holds).
#[derive(Debug, Clone, Default)]
pub struct Verdict {
    pub id: String,
    pub by: String,
    pub why: String,
    pub partial: bool,
    /// Both say the same thing (looked for only when tidying).
    pub same: bool,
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

/// What a mark not taken in turned out to be.
#[derive(Debug, Clone, PartialEq)]
pub enum Is {
    /// A decision of its own, with the id it gets.
    New(String),
    /// Decision `.0` in other words, which say it at least as fully.
    Same(String),
    /// Decision `.0` in words that say less: it keeps its own.
    Less(String),
    /// Kept as one of its own (id `.0`), but it may be decision `.1`.
    Maybe(String, String),
}

/// Take marks in. One that is a decision there already gives it new words, the old ones kept;
/// where the human or a checked doubt set it, they are only offered. Nothing goes. Returns how
/// many decisions are new.
pub fn take_in(page: &mut Page, taken: &[(Mark, Is)], now: u64) -> usize {
    let mut added = 0;
    for (m, is) in taken {
        if page.seen.contains_key(&m.key()) {
            continue;
        }
        let id = match is {
            Is::Same(id) => {
                let Some(i) = page.items.iter_mut().find(|i| &i.id == id) else { continue };
                // A 👍's words were written from the answer for the human: a recap's don't matter to it.
                if i.words() != m.text && !i.id.starts_with("p.") {
                    if i.judged.settled() || i.rewritten.is_some() {
                        i.offer = Some(m.text.clone());
                    } else {
                        i.reword(m.text.clone(), now);
                        (i.at, i.when, i.recap) = (m.at, m.when, m.recap);
                    }
                }
                id.clone()
            }
            Is::Less(id) => {
                if !page.items.iter().any(|i| &i.id == id) {
                    continue;
                }
                id.clone()
            }
            Is::New(id) | Is::Maybe(id, _) => {
                if !page.items.iter().any(|i| &i.id == id) {
                    let mut i = Item { id: id.clone(), ..Item::of(m) };
                    if let Is::Maybe(_, other) = is {
                        i.pending = Some(Pending { other: Some(other.clone()), ..Pending::of(Unsure::MaybeSame) });
                    }
                    page.items.push(i);
                    added += 1;
                }
                id.clone()
            }
        };
        page.seen.insert(m.key(), id);
    }
    added
}

/// Whether `id` replaced by `by` would lead back to itself.
fn circles(items: &[Item], id: &str, by: &str) -> bool {
    let mut at = Some(by.to_string());
    for _ in 0..=items.len() {
        match at {
            None => return false,
            Some(x) if x == id => return true,
            Some(x) => at = items.iter().find(|i| i.id == x).and_then(|i| i.by.clone()),
        }
    }
    true
}

/// Put what the agent judged on the Wiki: what a later one replaced or changed in part, chapters
/// and importance. A decision set on evidence keeps its state; one not named keeps its own.
/// Returns how many were replaced.
pub fn apply(page: &mut Page, answer: &Answer) -> usize {
    let mut n = 0;
    for v in answer.items.iter().filter(|v| !v.same) {
        if !page.items.iter().any(|i| i.id == v.by) || circles(&page.items, &v.id, &v.by) {
            continue;
        }
        let lost = page.items.iter().find(|i| i.id == v.id).is_some_and(|i| pending_of(i, &page.items).is_some_and(|p| p.kind == Unsure::ReplacerGone));
        let Some(i) = page.items.iter_mut().find(|i| i.id == v.id && !i.judged.settled() && (i.status == Status::InForce || lost)) else { continue };
        if v.partial {
            if !i.partly.iter().any(|p| p.by == v.by) {
                i.partly.push(Partly { by: v.by.clone(), why: v.why.trim().into() });
            }
        } else {
            (i.status, i.by, i.why) = (Status::Replaced, Some(v.by.clone()), v.why.trim().into());
            i.partly.clear();
            n += 1;
        }
    }
    for (title, ids) in &answer.chapters {
        let title = title.trim();
        if title.is_empty() {
            continue;
        }
        if !page.chapters.iter().any(|c| c == title) {
            page.chapters.push(title.into());
        }
        for i in page.items.iter_mut().filter(|i| ids.contains(&i.id)) {
            i.chapter = title.into();
        }
    }
    for i in page.items.iter_mut().filter(|i| answer.judged_importance.contains(&i.id)) {
        i.important = answer.important.contains(&i.id);
    }
    n
}

/// Move these out; those set on evidence, or changed since they were judged, stay. Returns how many went.
pub fn move_out(page: &mut Page, moves: &[Move]) -> usize {
    let mut n = 0;
    for m in moves {
        if m.by.as_ref().is_some_and(|b| circles(&page.items, &m.id, b)) {
            continue;
        }
        let Some(i) = page.items.iter_mut().find(|i| i.id == m.id && !i.judged.settled() && i.status != Status::Out && i.version() == m.v) else { continue };
        (i.status, i.by, i.why, i.pending) = (Status::Out, m.by.clone(), m.why.trim().into(), None);
        n += 1;
    }
    n
}

/// More than a tenth of those in force at once is asked about first.
pub fn too_many(moves: usize, in_force: usize) -> bool {
    moves * 10 > in_force
}

/// What a tidying found, reading each decision against its messages.
#[derive(Debug, Clone, Default)]
pub struct Tidied {
    /// Read and kept: (id, its version).
    pub kept: Vec<(String, String)>,
    /// Can't tell: (id, its version, why).
    pub unclear: Vec<(String, String, String)>,
    /// Noted as maybe the same as another, and found not to be.
    pub apart: Vec<String>,
    pub moves: Vec<Move>,
}

/// Put a tidying on the Wiki, with what later ones replaced (`answer`). Too many to move out:
/// they are left for the human to say. Returns (replaced, moved out, unsure).
pub fn tidy(page: &mut Page, t: &Tidied, answer: &Answer, batch: &str, now: u64) -> (usize, usize, usize) {
    let in_force = page.items.iter().filter(|i| i.status == Status::InForce).count();
    for (id, v) in &t.kept {
        let lost = page.items.iter().find(|i| &i.id == id).is_some_and(|i| pending_of(i, &page.items).is_some_and(|p| p.kind == Unsure::ReplacerGone));
        let Some(i) = page.items.iter_mut().find(|i| &i.id == id && !i.judged.settled() && i.version() == *v) else { continue };
        i.checked = v.clone();
        i.pending = i.pending.take().filter(|p| p.kind == Unsure::MaybeSame);
        // What had replaced it is gone, and it was read as a decision that stands: it holds again.
        if lost {
            (i.status, i.by) = (Status::InForce, None);
            i.why.clear();
        }
    }
    for i in page.items.iter_mut().filter(|i| t.apart.contains(&i.id)) {
        i.pending = i.pending.take().filter(|p| p.kind != Unsure::MaybeSame);
    }
    let mut unsure = 0;
    for (id, v, why) in &t.unclear {
        let Some(i) = page.items.iter_mut().find(|i| &i.id == id && !i.judged.settled() && i.version() == *v) else { continue };
        i.pending = Some(Pending { why: why.trim().into(), ..Pending::of(Unsure::Unclear) });
        unsure += 1;
    }
    let replaced = apply(page, answer);
    let moves: Vec<Move> = t.moves.iter().filter(|m| page.items.iter().any(|i| i.id == m.id && !i.judged.settled() && i.status != Status::Out && i.version() == m.v)).cloned().collect();
    page.proposal = None;
    if too_many(moves.len(), in_force) {
        page.proposal = Some(Proposal { time: now, batch: batch.into(), moves });
        return (replaced, 0, unsure);
    }
    (replaced, move_out(page, &moves), unsure)
}

/// The human's answer to a proposal: `yes` go; the others they looked at stay, as theirs.
/// None at all: it is dropped, and nothing changes.
pub fn answer_proposal(page: &mut Page, yes: &[String]) -> usize {
    let Some(p) = page.proposal.take() else { return 0 };
    if yes.is_empty() {
        return 0;
    }
    let (go, stay): (Vec<Move>, Vec<Move>) = p.moves.into_iter().partition(|m| yes.contains(&m.id));
    for i in page.items.iter_mut().filter(|i| stay.iter().any(|m| m.id == i.id && m.v == i.version()) && !i.judged.settled()) {
        i.judged = Judged::Human;
        i.pending = None;
    }
    let n = move_out(page, &go);
    if let Some(l) = page.log.iter_mut().rev().find(|l| l.batch == p.batch) {
        l.out += n;
    }
    n
}

/// Set one decision's state by hand (`None`: back to the agent's judging, from the next tidying).
pub fn set(page: &mut Page, id: &str, status: Option<Status>, by: Option<String>) -> Result<(), String> {
    let by = by.filter(|_| status == Some(Status::Replaced));
    if let Some(b) = &by {
        if !page.items.iter().any(|i| &i.id == b) || circles(&page.items, id, b) {
            return Err("it can't be replaced by that one".into());
        }
    }
    let i = page.items.iter_mut().find(|i| i.id == id).ok_or("no such decision")?;
    match status {
        Some(s) => {
            i.status = s;
            i.by = by;
            i.why = String::new();
            i.judged = Judged::Human;
            i.pending = None;
        }
        None => {
            i.judged = Judged::Llm;
            i.checked.clear();
        }
    }
    Ok(())
}

/// The words a recap written again has for one the human set: taken, or left.
pub fn answer_offer(page: &mut Page, id: &str, take: bool, now: u64) -> Result<(), String> {
    let i = page.items.iter_mut().find(|i| i.id == id).ok_or("no such decision")?;
    if let Some(text) = i.offer.take().filter(|_| take) {
        i.reword(text, now);
    }
    Ok(())
}

/// A mark not taken in yet, shown among the decisions meanwhile, has this before its key as its id.
pub const WAITING: &str = "new:";

/// The id `id` has in the Wiki: one still waiting is taken in at once, as a decision of its own
/// (the human or a checked doubt has something to say of it).
pub fn adopt(page: &mut Page, marks: &[Mark], id: &str, now: u64) -> Result<String, String> {
    let Some(key) = id.strip_prefix(WAITING) else { return Ok(id.to_string()) };
    if let Some(id) = page.seen.get(key) {
        return Ok(id.clone());
    }
    let m = marks.iter().find(|m| m.key() == key).ok_or("no such decision")?;
    let id = new_id();
    take_in(page, &[(m.clone(), Is::New(id.clone()))], now);
    Ok(id)
}

/// A correction a checked doubt made, one line of `decisions/<chat>.fixes.jsonl`: put in the
/// Wiki as it is made (`fix`), and kept there as a record of what was found.
/// It is for the version of the decision it was made on.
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

/// Keep a correction and put it in the Wiki.
pub fn fix(project: &str, chat: &str, f: &Fix, op: &str) -> Result<(), String> {
    let marks = marks(project).0;
    let made = update(project, op, "", |page| {
        let f = Fix { id: adopt(page, &marks, &f.id, f.time)?, chat: chat.into(), ..f.clone() };
        let was = page.items.clone();
        apply_fixes(&mut page.items, std::slice::from_ref(&f));
        // One made on words it no longer has: said, not passed over as done.
        if matches!(f.kind.as_str(), "retire" | "rewrite") && was == page.items {
            return Err("the decision changed meanwhile".into());
        }
        Ok(f)
    })?;
    log_fix(project, chat, &made)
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
                    if let Some(was) = i.rewritten.take() {
                        i.history.push(Was { text: was, at: i.at, until: f.time });
                    }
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
                pending: None,
                history: Vec::new(),
                offer: None,
                checked: String::new(),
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
                pending: None,
                history: Vec::new(),
                offer: None,
                checked: String::new(),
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
        // Before the Wiki was kept, an id could come to mean another decision: not this one's then.
        for e in evs.iter().filter(|e| e.id == i.id && (e.v.is_empty() || i.had_version(&e.v))) {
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
        Mark { id: id.into(), at, recap: id.split('.').next().unwrap().parse().unwrap(), chat: "c".into(), when: at, text: text.into(), unconfirmed: false }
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
        Answer { items, ..Default::default() }
    }
    /// A Wiki with these taken in, each under its mark's id.
    fn wiki(marks: &[Mark]) -> Page {
        let mut p = Page { reach: r(1000), ..Default::default() };
        take_in(&mut p, &marks.iter().map(|m| (m.clone(), Is::New(m.id.clone()))).collect::<Vec<_>>(), 1);
        p
    }
    fn get<'a>(p: &'a Page, id: &str) -> &'a Item {
        p.items.iter().find(|i| i.id == id).unwrap()
    }
    fn mv(p: &Page, id: &str) -> Move {
        Move { id: id.into(), why: "once".into(), by: None, v: get(p, id).version() }
    }
    fn clean(project: &str) -> String {
        let project = format!("{project}-{}", std::process::id());
        let _ = std::fs::remove_dir_all(recaps::dir(&project));
        std::fs::create_dir_all(ddir(&project)).unwrap();
        project
    }

    #[test]
    fn a_recap_written_again_takes_nothing_away_and_only_new_marks_are_asked_about() {
        let had = [m("1.1", 3, "a"), m("1.2", 40, "b"), m("2.1", 120, "c")];
        let page = wiki(&had);
        assert_eq!(need(Some(&page), &had, &r(1000)), Need::Nothing);
        // Its places shift, one is left out, one is reworded, one is new.
        let again = [m("1.1", 5, "a, in other words"), m("1.2", 60, "d"), m("2.1", 120, "c")];
        let Need::New(new) = need(Some(&page), &again, &r(1000)) else { panic!() };
        assert_eq!(new.iter().map(|m| m.at).collect::<Vec<_>>(), vec![5, 60]);
        assert_eq!(near(&page, &again, &new[0]).iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), vec!["1.1"]);
        assert!(near(&page, &again, &new[1]).is_empty());
        let mut next = page.clone();
        assert_eq!(take_in(&mut next, &[(new[0].clone(), Is::Same("1.1".into())), (new[1].clone(), Is::New("w1".into()))], 9), 1);
        assert_eq!(next.items.len(), 4, "the one it left out stays");
        assert_eq!((get(&next, "1.1").words(), get(&next, "1.1").at, get(&next, "1.1").history[0].text.as_str()), ("a, in other words", 5, "a"));
        assert_eq!(need(Some(&next), &again, &r(1000)), Need::Nothing);
        // Said with less: known as that one, which keeps its words.
        let less = m("7.1", 4, "a, less");
        take_in(&mut next, &[(less.clone(), Is::Less("1.1".into()))], 10);
        assert_eq!((get(&next, "1.1").words(), get(&next, "1.1").history.len()), ("a, in other words", 1));
        assert!(fresh(Some(&next), &[less]).is_empty());
        // Its recaps deleted, or back as they were: nothing to do, nothing gone.
        assert_eq!(need(Some(&next), &[], &r(1)), Need::Nothing);
        assert_eq!(need(Some(&next), &had, &r(1000)), Need::Nothing);
        assert_eq!(need(Some(&next), &again, &r(2000)), Need::New(vec![]), "a recap with no decisions still moves it on");
    }

    #[test]
    fn one_still_marked_as_it_is_is_not_another_in_other_words() {
        let page = wiki(&[m("1.1", 10, "a")]);
        let now = [m("1.1", 10, "a"), m("1.2", 11, "b")];
        assert!(near(&page, &now, &now[1]).is_empty());
    }

    #[test]
    fn what_the_human_set_keeps_its_words_and_is_offered_the_new_ones() {
        let mut page = wiki(&[m("1.1", 3, "a"), m("1.2", 9, "b")]);
        set(&mut page, "1.1", Some(Status::NotDecision), None).unwrap();
        take_in(&mut page, &[(m("5.1", 3, "a2"), Is::Same("1.1".into()))], 5);
        let i = get(&page, "1.1");
        assert_eq!((i.words(), i.status, i.judged, i.offer.as_deref()), ("a", Status::NotDecision, Judged::Human, Some("a2")));
        answer_offer(&mut page, "1.1", true, 6).unwrap();
        let i = get(&page, "1.1");
        assert_eq!((i.words(), i.status, i.judged, i.offer.as_deref(), i.history.len()), ("a2", Status::NotDecision, Judged::Human, None, 1));
    }

    #[test]
    fn maybe_the_same_is_kept_apart_and_unsure() {
        let mut page = wiki(&[m("1.1", 3, "a")]);
        take_in(&mut page, &[(m("5.1", 4, "a?"), Is::Maybe("w1".into(), "1.1".into()))], 5);
        assert_eq!(page.items.len(), 2);
        let p = pending_of(get(&page, "w1"), &page.items).unwrap();
        assert_eq!((p.kind, p.other.as_deref()), (Unsure::MaybeSame, Some("1.1")));
    }

    #[test]
    fn a_replacer_that_goes_leaves_what_it_replaced_unsure_not_back_in_force() {
        let mut page = wiki(&[m("1.1", 3, "a"), m("2.1", 12, "b"), m("2.2", 20, "c")]);
        assert_eq!(apply(&mut page, &ans(vec![v("1.1", "2.1")])), 1);
        assert_eq!(pending_of(get(&page, "1.1"), &page.items), None);
        let out = mv(&page, "2.1");
        assert_eq!(move_out(&mut page, &[out]), 1);
        assert_eq!(get(&page, "1.1").status, Status::Replaced);
        assert_eq!(pending_of(get(&page, "1.1"), &page.items).unwrap().kind, Unsure::ReplacerGone);
        // Back: sure again. Out because another says the same: that one took its place.
        set(&mut page, "2.1", Some(Status::InForce), None).unwrap();
        assert_eq!(pending_of(get(&page, "1.1"), &page.items), None);
        let i = page.items.iter_mut().find(|i| i.id == "2.1").unwrap();
        (i.status, i.by, i.judged) = (Status::Out, Some("2.2".into()), Judged::Llm);
        assert_eq!(pending_of(get(&page, "1.1"), &page.items), None);
    }

    #[test]
    fn replacements_never_go_round_in_a_circle() {
        let mut page = wiki(&[m("1.1", 3, "a"), m("2.1", 12, "b"), m("2.2", 20, "c")]);
        apply(&mut page, &ans(vec![v("1.1", "2.1"), v("2.1", "2.2"), v("2.2", "1.1")]));
        assert_eq!(get(&page, "2.2").status, Status::InForce);
        assert!(set(&mut page, "2.2", Some(Status::Replaced), Some("1.1".into())).is_err());
        assert!(set(&mut page, "2.2", Some(Status::Replaced), Some("nope".into())).is_err());
    }

    #[test]
    fn one_changed_only_in_part_still_holds_and_keeps_what_changed_it() {
        let mut page = wiki(&[m("1.1", 3290, "a"), m("2.1", 6809, "b"), m("2.2", 6900, "c")]);
        let partial = |by: &str| Verdict { partial: true, why: "x".into(), ..v("1.1", by) };
        apply(&mut page, &ans(vec![partial("2.1")]));
        apply(&mut page, &ans(vec![partial("2.1"), partial("2.2")]));
        assert_eq!((get(&page, "1.1").status, get(&page, "1.1").partly.len()), (Status::InForce, 2));
        apply(&mut page, &ans(vec![v("1.1", "2.2")]));
        assert_eq!((get(&page, "1.1").status, get(&page, "1.1").partly.len()), (Status::Replaced, 0));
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
    fn a_tidying_moves_few_out_asks_about_many_and_leaves_the_humans() {
        let marks: Vec<Mark> = (1..=20).map(|n| m(&format!("1.{n}"), n * 10, &format!("d{n}"))).collect();
        let mut page = wiki(&marks);
        set(&mut page, "1.1", Some(Status::InForce), None).unwrap();
        let t = Tidied { moves: vec![mv(&page, "1.1"), mv(&page, "1.2"), mv(&page, "1.3")], unclear: vec![("1.4".into(), get(&page, "1.4").version(), "?".into())], kept: vec![("1.5".into(), get(&page, "1.5").version())], ..Default::default() };
        // Two of twenty (the human's stays): a tenth, done at once.
        let mut few = page.clone();
        assert_eq!(tidy(&mut few, &t, &Answer::default(), "b", 1), (0, 2, 1));
        assert_eq!((get(&few, "1.1").status, get(&few, "1.2").status, few.proposal.is_none()), (Status::InForce, Status::Out, true));
        assert_eq!(get(&few, "1.4").pending.as_ref().unwrap().kind, Unsure::Unclear);
        assert_eq!(get(&few, "1.5").checked, get(&few, "1.5").version());
        // Three: asked about; none has gone.
        let mut t = t;
        t.moves.push(mv(&page, "1.6"));
        let mut many = page.clone();
        assert_eq!(tidy(&mut many, &t, &Answer::default(), "b", 1), (0, 0, 1));
        assert_eq!((get(&many, "1.2").status, many.proposal.as_ref().unwrap().moves.len()), (Status::InForce, 3));
        let mut no = many.clone();
        assert_eq!((answer_proposal(&mut no, &[]), no.proposal.is_none(), get(&no, "1.2").judged), (0, true, Judged::Llm));
        assert_eq!(answer_proposal(&mut many, &["1.2".into(), "1.6".into()]), 2);
        assert_eq!((get(&many, "1.2").status, get(&many, "1.3").status, get(&many, "1.3").judged), (Status::Out, Status::InForce, Judged::Human));
        // Reworded since it was judged: it stays.
        let mut page2 = page.clone();
        let old = mv(&page2, "1.2");
        page2.items.iter_mut().find(|i| i.id == "1.2").unwrap().reword("else".into(), 2);
        assert_eq!(move_out(&mut page2, &[old]), 0);
    }

    #[test]
    fn a_tidying_is_undone_whole_but_for_what_was_changed_since() {
        let project = clean("wiki-undo");
        let marks: Vec<Mark> = (1..=30).map(|n| m(&format!("1.{n}"), n * 10, &format!("d{n}"))).collect();
        update(&project, "new", "", |p| Ok(*p = wiki(&marks))).unwrap();
        let before = load(&project).unwrap();
        let t = Tidied { moves: vec![mv(&before, "1.2"), mv(&before, "1.3")], unclear: vec![("1.4".into(), get(&before, "1.4").version(), "?".into())], ..Default::default() };
        let run = |p: &mut Page| Ok(tidy(p, &t, &ans(vec![v("1.5", "1.6")]), "b1", 1));
        assert_eq!(update(&project, "tidy", "b1", run).unwrap(), (1, 2, 1));
        assert!(undo(&project, "b1").unwrap().is_empty());
        assert_eq!(load(&project).unwrap().items, before.items);
        // Again, one put back by the human meanwhile: that one stays theirs.
        update(&project, "tidy", "b2", |p| Ok(tidy(p, &t, &Answer::default(), "b2", 1))).unwrap();
        update(&project, "human", "", |p| set(p, "1.2", Some(Status::NotDecision), None)).unwrap();
        assert_eq!(undo(&project, "b2").unwrap(), vec!["1.2".to_string()]);
        let now = load(&project).unwrap();
        assert_eq!((get(&now, "1.2").status, get(&now, "1.3").status), (Status::NotDecision, Status::InForce));
        assert!(undo(&project, "nope").is_err());
        let _ = std::fs::remove_dir_all(recaps::dir(&project));
    }

    /// The old Wiki's file, of these items.
    fn old_file(project: &str, items: &[Item]) -> String {
        let text = serde_json::json!({ "reach": { "c": 1000 }, "built": 1, "basis": "x", "items": items, "chapters": ["side"], "log": [] }).to_string();
        std::fs::write(path(project), &text).unwrap();
        text
    }

    #[test]
    fn the_old_wiki_is_turned_into_one_kept_once_and_left_as_it_was() {
        let project = clean("wiki-convert");
        let mut a = Item::of(&m("1.1", 3, "a"));
        (a.status, a.by, a.why, a.chapter) = (Status::Replaced, Some("2.1".into()), "changed".into(), "side".into());
        let mut b = Item::of(&m("2.1", 12, "b"));
        b.judged = Judged::Human;
        let text = old_file(&project, &[a.clone(), b.clone()]);
        let pin = Fix { time: 7, kind: "pin".into(), id: "p.20.1.0".into(), v: String::new(), text: "pinned".into(), chapter: String::new(), at: 20, quote: String::new(), why: String::new(), doubt: String::new(), chat: "c".into(), when: 20 };
        log_fix(&project, "c", &pin).unwrap();
        let page = load(&project).unwrap();
        assert_eq!(page.items.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), vec!["1.1", "2.1", "p.20.1.0"]);
        assert_eq!((get(&page, "1.1"), get(&page, "2.1")), (&a, &b));
        assert_eq!(need(Some(&page), &[m("1.1", 3, "a"), m("2.1", 12, "b")], &r(1000)), Need::Nothing, "what it had is not asked about again");
        assert_eq!(std::fs::read_to_string(path(&project)).unwrap(), text);
        assert!(recaps::dir(&project).join("decisions-before-1.2.52/_project.json").exists());
        // From now on it is the one kept, whatever becomes of the old file.
        old_file(&project, &[]);
        assert_eq!(load(&project).unwrap(), page);
        // Its own file cut short: nothing is read from it, and nothing written over it.
        std::fs::write(wiki_path(&project), "{\"built\": 1, \"it").unwrap();
        assert!(try_load(&project).is_err() && load(&project).is_none());
        assert!(update(&project, "human", "", |_| Ok(())).is_err());
        assert_eq!(std::fs::read_to_string(wiki_path(&project)).unwrap(), "{\"built\": 1, \"it");
        let _ = std::fs::remove_dir_all(recaps::dir(&project));
    }

    #[test]
    fn a_correction_is_put_in_for_good_on_the_words_it_was_made_on() {
        let project = clean("wiki-fix");
        update(&project, "new", "", |p| Ok(*p = wiki(&[m("1.1", 3, "a"), m("2.1", 12, "b")]))).unwrap();
        let v1 = get(&load(&project).unwrap(), "1.1").version();
        let f = |kind: &str, v: &str, text: &str, at: u64| Fix { time: 1, kind: kind.into(), id: "1.1".into(), v: v.into(), text: text.into(), chapter: String::new(), at, quote: "q".into(), why: "w".into(), doubt: "d".into(), chat: String::new(), when: at };
        fix(&project, "c", &f("rewrite", &v1, "a, clearer", 3), "doubt").unwrap();
        assert!(fix(&project, "c", &f("retire", &v1, "", 12), "doubt").is_err(), "not on words it no longer has");
        fix(&project, "c", &f("retire", &version_of("a, clearer"), "", 12), "doubt").unwrap();
        let page = load(&project).unwrap();
        let i = get(&page, "1.1");
        assert_eq!((i.words(), i.status, i.by.as_deref(), i.judged), ("a, clearer", Status::Replaced, Some("2.1"), Judged::Check));
        assert_eq!(fixes(&project).len(), 2);
        let _ = std::fs::remove_dir_all(recaps::dir(&project));
    }

    #[test]
    fn counts_follow_the_version_and_rank_keeps_the_important() {
        let mut page = wiki(&[m("1.1", 3, "a"), m("2.1", 12, "b")]);
        let v_old = page.items[0].version();
        let ev = |kind: &str, v: &str| Event { time: 10, kind: kind.into(), id: "1.1".into(), by: "x".into(), v: v.into() };
        // The last: from when "1.1" was another decision's id.
        let evs = vec![ev("found", &v_old), ev("opened", &v_old), ev("outdated", &v_old), ev("missed", &v_old), ev("opened", "00000000")];
        let c = counts(&page.items, &evs, &cite(&[(3, 50), (3, 60), (12, 70)]));
        assert_eq!((c["1.1"].found, c["1.1"].opened, c["1.1"].used, c["1.1"].doubts, c["1.1"].wrong, c["1.1"].missed), (1, 1, 2, 2, 1, 1));
        assert_eq!(c["1.1"].last, 60);
        // Rewritten: the error on the old words isn't its own any more; how often it was found is.
        page.items[0].reword("a, said clearer".into(), 20);
        let c = counts(&page.items, &evs, &[]);
        assert_eq!((c["1.1"].wrong, c["1.1"].found), (0, 1));
        // An important one seldom used still ranks over one used a little and long ago.
        let mut imp = page.items[1].clone();
        imp.important = true;
        let plain = page.items[0].clone();
        let day = 86_400_000;
        let used_long_ago = Counts { used: 2, last: 1, ..Default::default() };
        assert!(rank(&imp, &Counts::default(), 200 * day) > rank(&plain, &used_long_ago, 200 * day));
    }

    #[test]
    fn the_chats_own_pages_are_read_as_the_projects_until_it_has_one() {
        let project = clean("wiki-merge");
        let page = |upto: u64, i: Item| {
            let mut v = serde_json::json!({ "upto": upto, "built": 1, "basis": "x", "items": [i], "chapters": [] });
            v["items"][0].as_object_mut().unwrap().remove("chat");
            v.to_string()
        };
        std::fs::write(ddir(&project).join("chatA.json"), page(10, Item { status: Status::NotDecision, judged: Judged::Human, ..Item::of(&m("1.1", 3, "a")) })).unwrap();
        std::fs::write(ddir(&project).join("chatB.json"), page(7, Item::of(&m("2.1", 5, "b")))).unwrap();
        std::fs::write(ddir(&project).join("chatB.events.jsonl"), "{\"time\":1,\"kind\":\"found\",\"id\":\"2.1\"}\n").unwrap();
        let page = load(&project).unwrap();
        assert_eq!(page.reach, Reach::from([("chatA".to_string(), 10), ("chatB".to_string(), 7)]));
        assert_eq!(page.items.iter().map(|i| (i.id.as_str(), i.chat.as_str())).collect::<Vec<_>>(), vec![("1.1", "chatA"), ("2.1", "chatB")]);
        assert_eq!((page.items[0].status, page.items[0].judged), (Status::NotDecision, Judged::Human), "the human's state comes along");
        assert_eq!(events(&project).len(), 1);
        let _ = std::fs::remove_dir_all(recaps::dir(&project));
    }
}
