//! What is kept of the chats and beside them (Knowledge): recaps, a project's Wiki and its memory,
//! data sources, connections and notes; and what the daemon says of them (ui/src/recaps.ts,
//! decisions.ts, memoryStore.ts and knowledgeStore.ts). Each is asked for as something shows it,
//! and let go of once nothing does.

use crate::model::{list, read, Msg};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

/// At most this many characters in a summary, as the daemon checks.
pub const SUMMARY_MAX: usize = 100;

fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// A decision, a to-do… of a chapter; `rest`: what the daemon keeps with it, sent back as it came.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mark {
    pub kind: String,
    pub text: String,
    #[serde(skip_serializing_if = "is_zero")]
    pub at: u64,
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Chapter {
    pub title: String,
    pub desc: String,
    pub from: u64,
    pub to: u64,
    pub marks: Vec<Mark>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Term {
    pub name: String,
    pub desc: String,
    pub aliases: Vec<String>,
    /// `<chat>:<number>`.
    pub sources: Vec<String>,
}

/// What an agent writes of a stretch of a chat, for the human to change and save.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Draft {
    pub title: String,
    pub summary: String,
    pub chapters: Vec<Chapter>,
    pub glossary: Vec<Term>,
}

impl Draft {
    /// Whether it can be saved as it is.
    pub fn ready(&self) -> bool {
        let n = self.summary.trim().chars().count();
        !self.title.trim().is_empty() && n > 0 && n <= SUMMARY_MAX && self.chapters.iter().all(|c| !c.title.trim().is_empty())
    }
}

/// A stretch of a chat put away.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Recap {
    pub id: u64,
    pub project: String,
    pub chat: String,
    pub chat_label: String,
    pub from: u64,
    pub to: u64,
    pub count: u64,
    pub start: u64,
    pub end: u64,
    pub created: u64,
    pub by: String,
    pub opening: String,
    pub closing: String,
    pub hidden: bool,
    #[serde(flatten)]
    pub draft: Draft,
}

impl Recap {
    pub fn summed(&self) -> bool {
        !self.draft.chapters.is_empty()
    }

    pub fn name(&self) -> String {
        if self.draft.title.is_empty() { format!("#{}–#{}", self.from, self.to) } else { self.draft.title.clone() }
    }

    /// Whether these small letters are in it somewhere.
    pub fn has(&self, q: &str) -> bool {
        let d = &self.draft;
        let mut words = [&d.title, &d.summary, &self.opening, &self.closing].into_iter().chain(d.chapters.iter().map(|c| &c.title)).chain(d.glossary.iter().map(|t| &t.name));
        q.is_empty() || words.any(|w| w.to_lowercase().contains(q))
    }
}

/// What a chat keeps of a recap of its own.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct RecapRef {
    pub id: u64,
    pub from: u64,
    pub to: u64,
    pub deleted: bool,
}

/// Who writes a summary, on which model, for the how manieth time, and how much of it there is.
#[derive(Debug, Clone, Default)]
pub struct Writing {
    pub by: String,
    pub model: String,
    pub nth: u64,
    pub chars: u64,
}

/// The summary being written in a chat, then its draft or why there is none.
#[derive(Debug, Clone, Default)]
pub struct Making {
    pub id: u64,
    pub from: u64,
    pub to: u64,
    pub since: u64,
    pub by: String,
    pub writing: Option<Writing>,
    pub draft: Option<Draft>,
    /// The draft as it came: sent again as its chat is opened, it takes no change of the human's back.
    came: Option<Draft>,
    pub error: String,
    /// The draft is looked over.
    pub open: bool,
}

/// `other`: the one it may be in other words.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Pending {
    pub kind: String,
    pub why: String,
    pub other: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Partly {
    pub by: String,
    pub why: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Was {
    pub text: String,
    pub at: u64,
    pub until: u64,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Counts {
    pub found: u64,
    pub opened: u64,
    pub used: u64,
    pub doubts: u64,
    pub wrong: u64,
    pub fixed: u64,
}

/// A decision of the Wiki's; `status`: "in_force", "replaced", "not_decision", "out", or none while
/// it wasn't judged yet.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Decision {
    pub id: String,
    pub at: u64,
    pub recap: u64,
    pub recap_title: String,
    pub chat: String,
    pub chat_label: String,
    pub text: String,
    pub status: String,
    pub by: String,
    pub why: String,
    pub partly: Vec<Partly>,
    pub judged: String,
    pub important: bool,
    pub pending: Option<Pending>,
    pub history: Vec<Was>,
    pub offer: String,
    pub gone: bool,
    pub rewritten: bool,
    pub added: bool,
    pub stats: Option<Counts>,
    pub chapter: String,
}

impl Decision {
    /// In the Wiki's chapters: not one moved out, nor one the human says is no decision.
    pub fn listed(&self) -> bool {
        self.status != "out" && !(self.status == "not_decision" && self.judged == "human")
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Source {
    pub recap: u64,
    pub at: u64,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct WikiTerm {
    pub name: String,
    pub desc: String,
    pub aliases: Vec<String>,
    pub sources: Vec<Source>,
    pub recaps: Vec<u64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Sorting {
    pub time: u64,
    pub kind: String,
    pub out: u64,
    pub unsure: u64,
    pub replaced: u64,
    pub batch: String,
    pub undone: bool,
    pub tokens_in: u64,
    pub tokens_out: u64,
    pub secs: u64,
    pub skipped: u64,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Move {
    pub id: String,
    pub why: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Proposal {
    pub batch: String,
    pub moves: Vec<Move>,
}

/// A project's Wiki, as one of its chats has it.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Wiki {
    pub items: Vec<Decision>,
    pub upto: Option<u64>,
    pub stale: bool,
    pub sorted: bool,
    pub working: bool,
    pub chapters: Vec<String>,
    pub terms: Vec<WikiTerm>,
    pub sorted_recaps: Vec<u64>,
    pub week: Option<Counts>,
    pub log: Vec<Sorting>,
    pub unread: u64,
    pub proposal: Option<Proposal>,
    pub trouble: String,
}

/// The Wiki being sorted out: by what, since when, how far.
#[derive(Debug, Clone, Default)]
pub struct Run {
    pub model: String,
    pub since: u64,
    pub part: Option<f64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Lesson {
    pub id: String,
    pub num: u64,
    pub at: u64,
    pub updated: u64,
    pub by: String,
    pub when: String,
    pub tried: String,
    pub worked: String,
    pub evidence: Vec<u64>,
    /// Why it is turned off, if it is.
    pub off: String,
    pub events: Vec<String>,
    pub group: String,
    pub category: String,
    pub kind: String,
}

impl Lesson {
    pub fn is_note(&self) -> bool {
        self.kind == "note"
    }

    pub fn label(&self) -> String {
        format!("{}{}", if self.is_note() { "N" } else { "L" }, self.num)
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Happened {
    pub id: String,
    pub at: u64,
    pub alias: String,
    pub kind: String,
    pub text: String,
    pub outcome: String,
    pub model: String,
    pub lesson: String,
    pub group: String,
    pub category: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Memory {
    pub lessons: Vec<Lesson>,
    pub events: Vec<Happened>,
    pub terms: Vec<Term>,
}

/// `state`: "working", "done" or "failed".
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Tidy {
    pub state: String,
    pub report: String,
    pub error: String,
}

/// `kept`: a secret in the system's keyring; its value stays empty.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Field {
    pub key: String,
    pub label: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub value: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub kept: bool,
}

/// A data source ("source"), a connection ("conn"), a note, or one of the human's own fields.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Item {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub group: String,
    pub tags: Vec<String>,
    pub fields: Vec<Field>,
    pub body: String,
    pub version: u64,
    pub created: u64,
    pub updated: u64,
    pub by: String,
    pub verified: u64,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub archived: bool,
    #[serde(skip_serializing_if = "is_zero")]
    pub deleted: u64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub deleted_by: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub deleted_why: String,
}

impl Item {
    pub fn field(&self, key: &str) -> &str {
        self.fields.iter().find(|f| f.key == key).map_or("", |f| &f.value)
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Listed {
    pub key: String,
    pub project: String,
    pub project_name: String,
    pub group: String,
    pub recap: Recap,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct WikiRow {
    pub key: String,
    pub project: String,
    pub project_name: String,
    pub chat: String,
    pub group: String,
    pub in_force: u64,
    pub replaced: u64,
    pub built: u64,
    pub stale: bool,
    pub sorted: bool,
    pub working: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct MemoryRow {
    pub key: String,
    pub project: String,
    pub project_name: String,
    pub group: String,
    pub updated: u64,
    pub lessons: u64,
    pub notes: u64,
    pub events: u64,
}

/// Something of Knowledge's a chat was given by hand, at the version it was then.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Given {
    pub id: String,
    pub v: u64,
}

/// Where a recap came from: a chat "open", "closed" (`closed` opens it again) or "gone".
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Origin {
    pub state: String,
    pub name: String,
    pub closed: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Knowledge {
    pub items: Vec<Item>,
    pub recaps: Vec<Listed>,
    pub decisions: Vec<WikiRow>,
    pub memory: Vec<MemoryRow>,
    /// The groups each project's agents see.
    pub scopes: HashMap<String, Vec<String>>,
    pub refs: HashMap<String, Vec<Given>>,
    /// What agents may do without asking: "create", "update" and "delete", each "ask" or "auto".
    pub rules: BTreeMap<String, String>,
    pub chats: HashMap<String, Origin>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Meta {
    pub by: Option<String>,
    pub reason: String,
    pub approved: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Version {
    pub item: Item,
    pub changed: Vec<String>,
    pub meta: Meta,
}

/// An agent's change to an item, as it says it in the chat: `state` "pending", "approved",
/// "rejected" or "done"; with an `outcome` it is a line for the agents.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Change {
    pub action: String,
    pub by: String,
    pub item: String,
    pub name: String,
    pub reason: String,
    pub state: String,
    pub proposed: Option<Item>,
    pub from_v: u64,
    pub to_v: u64,
    pub changed: Vec<String>,
    pub outcome: String,
}

struct Kept<T> {
    got: Option<Rc<T>>,
    /// To be asked for (again); what there is is shown meanwhile.
    old: bool,
    used: bool,
}

/// Things asked for by a name while they are shown.
pub struct Shelf<T>(HashMap<String, Kept<T>>);

impl<T> Default for Shelf<T> {
    fn default() -> Self {
        Shelf(HashMap::new())
    }
}

impl<T> Shelf<T> {
    /// What there is under a name; `ask` where it has to be asked for.
    pub fn want(&mut self, name: &str, ask: impl FnOnce()) -> Option<Rc<T>> {
        if !self.0.contains_key(name) {
            self.0.insert(name.into(), Kept { got: None, old: true, used: true });
        }
        let k = self.0.get_mut(name)?;
        k.used = true;
        if std::mem::take(&mut k.old) {
            ask();
        }
        k.got.clone()
    }

    /// What is there now, asking for nothing.
    #[cfg(test)]
    pub fn there(&self, name: &str) -> Option<Rc<T>> {
        self.0.get(name)?.got.clone()
    }

    fn put(&mut self, name: &str, x: T) {
        if let Some(k) = self.0.get_mut(name) {
            k.got = Some(Rc::new(x));
        }
    }

    pub fn again(&mut self, of: impl Fn(&str) -> bool) {
        self.0.iter_mut().filter(|(n, _)| of(n)).for_each(|(_, k)| k.old = true);
    }

    /// Once a frame: what it didn't show goes.
    fn sweep(&mut self) {
        self.0.retain(|_, k| std::mem::take(&mut k.used));
    }
}

#[derive(Default)]
pub struct Books {
    /// The summary being written in each chat.
    pub making: HashMap<String, Making>,
    /// Chats whose recaps are all being summed up again: how many are, of how many.
    pub batches: HashMap<String, (u64, u64)>,
    /// The recaps of each chat's project, by the chat.
    pub recaps: Shelf<Vec<Recap>>,
    /// The messages of a recap: "<chat>/<id>", or "@<project>/<id>".
    pub messages: Shelf<Vec<Msg>>,
    /// "<project>/<chat>".
    pub wikis: Shelf<Wiki>,
    /// By project: its Wiki being sorted out, why that failed, and how many decisions the last
    /// undoing left as they were.
    pub runs: HashMap<String, Run>,
    pub failed: HashMap<String, String>,
    pub undone: HashMap<String, usize>,
    pub memories: Shelf<Memory>,
    pub tidies: HashMap<String, Tidy>,
    /// All of it, under "".
    pub knowledge: Shelf<Knowledge>,
    pub history: Shelf<Vec<Version>>,
    /// The item saved last, for the form that waits for it.
    pub saved: Option<Item>,
    /// A secret asked for: whose, and what it is, if the keyring has it.
    pub secret: Option<(String, Option<String>)>,
    /// A message looked for among a chat's recaps: the chat, and where it is.
    pub found: Option<(String, Option<(u64, u64)>)>,
}

impl Books {
    /// Everything shown is asked for again: the daemon was away.
    pub fn again(&mut self) {
        self.recaps.again(|_| true);
        self.messages.again(|_| true);
        self.wikis.again(|_| true);
        self.memories.again(|_| true);
        self.knowledge.again(|_| true);
        self.history.again(|_| true);
    }

    pub fn sweep(&mut self) {
        self.recaps.sweep();
        self.messages.sweep();
        self.wikis.sweep();
        self.memories.sweep();
        self.knowledge.sweep();
        self.history.sweep();
    }

    /// Takes in what is about these; false for anything else.
    pub fn apply(&mut self, kind: &str, m: &mut Value) -> bool {
        let text = |m: &Value, k: &str| m[k].as_str().unwrap_or_default().to_string();
        let (panel, project) = (text(m, "panel"), text(m, "project"));
        let id = m["id"].as_u64();
        match kind {
            "recap_pending" => match id {
                None => drop(self.making.remove(&panel)),
                Some(id) => {
                    let was = self.making.remove(&panel).filter(|x| x.id == id).unwrap_or_default();
                    let since = m["since"].as_u64().unwrap_or_else(crate::look::now);
                    self.making.insert(panel, Making { id, from: m["from"].as_u64().unwrap_or(0), to: m["to"].as_u64().unwrap_or(0), since, ..was });
                }
            },
            "recap_writing" => {
                if let Some(x) = self.making.get_mut(&panel) {
                    (x.writing, x.error) = (Some(Writing { by: text(m, "by"), model: text(m, "model"), nth: m["try"].as_u64().unwrap_or(1), chars: 0 }), String::new());
                    (x.draft, x.came) = (None, None);
                }
            }
            "recap_progress" => {
                if let Some(w) = self.making.get_mut(&panel).filter(|x| Some(x.id) == id).and_then(|x| x.writing.as_mut()) {
                    w.chars = m["chars"].as_u64().unwrap_or(0);
                }
            }
            "recap_draft" => {
                let draft: Draft = read(&mut m["draft"]);
                let x = self.making.entry(panel).or_default();
                if x.id != id.unwrap_or(0) {
                    *x = Making::default();
                }
                (x.id, x.from, x.to, x.by) = (id.unwrap_or(0), m["from"].as_u64().unwrap_or(0), m["to"].as_u64().unwrap_or(0), text(m, "by"));
                (x.writing, x.error) = (None, String::new());
                if x.came.as_ref() != Some(&draft) {
                    (x.draft, x.came) = (Some(draft.clone()), Some(draft));
                }
            }
            "recap_error" => {
                if let Some(x) = self.making.get_mut(&panel) {
                    (x.writing, x.error) = (None, text(m, "error"));
                }
            }
            "recap_batch" => {
                if m["end"] == true {
                    self.batches.remove(&panel);
                } else {
                    self.batches.insert(panel, (m["done"].as_u64().unwrap_or(0), m["total"].as_u64().unwrap_or(0)));
                }
            }
            "recap_changed" => {
                // Another chat of the project may be the one that shows it.
                self.recaps.again(|_| true);
                self.knowledge.again(|_| true);
            }
            "recap_index" => self.recaps.put(&panel, list(&mut m["recaps"])),
            "recap_messages" => self.messages.put(&format!("{panel}/{}", id.unwrap_or(0)), list(&mut m["messages"])),
            "recap_found" => self.found = Some((panel, id.zip(m["seq"].as_u64()))),
            "decisions" => {
                let name = format!("{project}/{}", text(m, "chat"));
                let w: Wiki = read(m);
                if !w.working {
                    self.runs.remove(&project);
                } else {
                    self.runs.entry(project.clone()).or_insert_with(|| Run { since: crate::look::now(), ..Run::default() });
                }
                self.wikis.put(&name, w);
            }
            "decisions_working" => {
                self.failed.remove(&project);
                self.runs.entry(project).or_insert_with(|| Run { since: crate::look::now(), ..Run::default() }).model = text(m, "model");
            }
            "decisions_progress" => self.runs.entry(project).or_insert_with(|| Run { since: crate::look::now(), ..Run::default() }).part = m["pct"].as_f64(),
            "decisions_error" => {
                self.runs.remove(&project);
                self.failed.insert(project, text(m, "error"));
            }
            "decisions_undone" => drop(self.undone.insert(project, m["left"].as_array().map_or(0, Vec::len))),
            "decisions_changed" | "decisions_doubts_changed" => {
                if kind == "decisions_changed" {
                    self.runs.remove(&project);
                }
                self.wikis.again(|n| n.split('/').next() == Some(&project));
                self.knowledge.again(|_| true);
            }
            "memory" => self.memories.put(&project, read(m)),
            "memory_changed" => {
                self.memories.again(|p| p == project);
                self.knowledge.again(|_| true);
            }
            "memory_tidy" => drop(self.tidies.insert(project, read(m))),
            "knowledge" => self.knowledge.put("", read(m)),
            "knowledge_changed" => {
                self.knowledge.again(|_| true);
                self.history.again(|_| true);
            }
            "knowledge_saved" => {
                self.saved = Some(read(&mut m["item"]));
                self.knowledge.again(|_| true);
            }
            "knowledge_history" => self.history.put(&text(m, "id"), list(&mut m["versions"])),
            "knowledge_secret" => self.secret = Some((format!("{}/{}", text(m, "id"), text(m, "key")), m["value"].as_str().map(str::to_string))),
            _ => return false,
        }
        true
    }

    pub fn sort(&mut self, project: &str, chat: &str) -> Value {
        self.failed.remove(project);
        self.undone.remove(project);
        self.runs.insert(project.into(), Run { since: crate::look::now(), ..Run::default() });
        json!({ "t": "decisions_sort", "project": project, "chat": chat })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(title: &str) -> Value {
        json!({ "title": title, "summary": "s", "chapters": [{ "title": "一", "from": 1, "to": 9, "marks": [{ "kind": "decision", "text": "x", "at": 3, "agreed_at": 4 }] }], "glossary": [] })
    }

    #[test]
    fn a_draft_sent_again_keeps_what_the_human_changed_of_it() {
        let mut b = Books::default();
        let say = |b: &mut Books, mut m: Value| {
            let t = m["t"].as_str().unwrap().to_string();
            assert!(b.apply(&t, &mut m));
        };
        say(&mut b, json!({ "t": "recap_pending", "panel": "p", "id": 3, "from": 1, "to": 9, "since": 5 }));
        say(&mut b, json!({ "t": "recap_writing", "panel": "p", "id": 3, "by": "claude", "try": 1 }));
        say(&mut b, json!({ "t": "recap_progress", "panel": "p", "id": 3, "chars": 70 }));
        assert_eq!(b.making["p"].writing.as_ref().unwrap().chars, 70);
        say(&mut b, json!({ "t": "recap_draft", "panel": "p", "id": 3, "from": 1, "to": 9, "by": "claude", "draft": draft("原本") }));
        b.making.get_mut("p").unwrap().draft.as_mut().unwrap().title = "改過".into();
        // Its chat is opened again.
        say(&mut b, json!({ "t": "recap_pending", "panel": "p", "id": 3, "from": 1, "to": 9, "since": 5 }));
        say(&mut b, json!({ "t": "recap_draft", "panel": "p", "id": 3, "from": 1, "to": 9, "by": "claude", "draft": draft("原本") }));
        assert_eq!(b.making["p"].draft.as_ref().unwrap().title, "改過");
        let back = serde_json::to_value(b.making["p"].draft.as_ref().unwrap()).unwrap();
        assert_eq!(back["chapters"][0]["marks"][0]["agreed_at"], 4, "what isn't known here goes back too");
        say(&mut b, json!({ "t": "recap_draft", "panel": "p", "id": 3, "from": 1, "to": 9, "by": "claude", "draft": draft("重寫") }));
        assert_eq!(b.making["p"].draft.as_ref().unwrap().title, "重寫");
        say(&mut b, json!({ "t": "recap_pending", "panel": "p", "id": null }));
        assert!(b.making.is_empty());
    }

    #[test]
    fn what_is_shown_is_asked_for_once_and_again_when_it_changed_and_goes_when_it_is_not() {
        let mut s: Shelf<u8> = Shelf::default();
        let mut n = 0;
        assert!(s.want("a", || n += 1).is_none());
        s.want("a", || n += 1);
        assert_eq!(n, 1);
        s.put("a", 7);
        s.put("b", 8);
        s.again(|k| k == "a");
        assert_eq!(s.want("a", || n += 1).as_deref(), Some(&7), "shown until the new one is here");
        assert_eq!(n, 2);
        assert!(s.there("b").is_none(), "nobody asked");
        s.sweep();
        assert!(s.there("a").is_some());
        s.sweep();
        assert!(s.there("a").is_none());
    }
}
