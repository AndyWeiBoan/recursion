//! A chat's Wiki: every decision its recaps marked, each with a state (in force, or replaced by a
//! later one; or, the human says, not a decision after all) and a chapter (its subject). The recaps
//! hold what was decided; this holds only the states, kept beside them in
//! `recaps/<project>/decisions/<chat>.json`. An agent (agents/decide.rs) works them out: for the
//! new decisions only when the recaps grew by a stretch at the end, all of them again when an
//! earlier recap changed or went. A state the human set stays as they set it.
//!
//! A decision is known by its recap and its place among that recap's decisions (`3.12`), not by
//! its message: one message can hold several.

use crate::recaps;
use serde::{Deserialize, Serialize};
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
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Item {
    /// `<recap>.<its place among the recap's decisions>`.
    pub id: String,
    /// The message it was decided at, and the recap that marked it.
    pub at: u64,
    pub recap: u64,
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
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Page {
    /// Sorted out up to this message: the end of the chat's last recap then.
    pub upto: u64,
    pub built: u64,
    /// What the recaps' decisions were when sorted out (see `basis`): another now, it is out of date.
    pub basis: String,
    pub items: Vec<Item>,
    /// The chapters' titles, in the order they are read.
    #[serde(default)]
    pub chapters: Vec<String>,
    #[serde(default)]
    pub log: Vec<LogLine>,
}

/// A decision as a recap marks it.
#[derive(Debug, Clone, PartialEq)]
pub struct Mark {
    pub id: String,
    pub at: u64,
    pub recap: u64,
    pub text: String,
}

fn path(project: &str, chat: &str) -> PathBuf {
    recaps::dir(project).join("decisions").join(format!("{chat}.json"))
}

/// The page, if there is one in this shape (one from before decisions had ids reads as none).
pub fn load(project: &str, chat: &str) -> Option<Page> {
    std::fs::read_to_string(path(project, chat)).ok().and_then(|s| serde_json::from_str(&s).ok())
}

pub fn save(project: &str, chat: &str, page: &Page) -> Result<(), String> {
    let p = path(project, chat);
    std::fs::create_dir_all(p.parent().unwrap()).map_err(|e| e.to_string())?;
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(page).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &p).map_err(|e| e.to_string())
}

/// The decisions the chat's summed-up recaps mark, in the order they were made, and how far those recaps go.
pub fn marks(project: &str, chat: &str) -> (Vec<Mark>, u64) {
    let rs: Vec<recaps::Recap> = recaps::index(project).into_iter().filter(|r| r.chat == chat && r.summarized()).collect();
    let upto = rs.iter().map(|r| r.to).max().unwrap_or(0);
    let mut out: Vec<Mark> = rs
        .iter()
        .flat_map(|r| {
            r.draft.chapters.iter().flat_map(|c| &c.marks).filter(|m| m.kind == "decision").enumerate().map(|(k, m)| Mark { id: format!("{}.{}", r.id, k + 1), at: m.at, recap: r.id, text: m.text.clone() })
        })
        .collect();
    out.sort_by_key(|m| m.at);
    (out, upto)
}

/// What the marks are, in a few characters: it changes when any is added, dropped or reworded.
pub fn basis(marks: &[Mark]) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for m in marks {
        (&m.id, m.at, &m.text).hash(&mut h);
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

/// `upto`: how far the summed-up recaps go now. One with no decisions still moves the page on
/// (to nothing new to judge: `New` with none).
pub fn need(page: Option<&Page>, marks: &[Mark], upto: u64) -> Need {
    let Some(page) = page else { return if marks.is_empty() { Need::Nothing } else { Need::All } };
    if page.basis == basis(marks) {
        return if upto > page.upto { Need::New(Vec::new()) } else { Need::Nothing };
    }
    let gone = page.items.iter().any(|i| !marks.iter().any(|m| same(m, i)));
    let new: Vec<Mark> = marks.iter().filter(|m| !page.items.iter().any(|i| same(m, i))).cloned().collect();
    if gone || new.iter().any(|m| m.at <= page.upto) {
        Need::All
    } else {
        Need::New(new)
    }
}

/// One decision the agent says a later one replaced (ids already read back from its labels).
#[derive(Debug, Clone)]
pub struct Verdict {
    pub id: String,
    pub by: String,
    pub why: String,
}

/// All a sorting out came to: what no longer holds, and the chapter of each decision it judged.
#[derive(Debug, Clone, Default)]
pub struct Answer {
    pub items: Vec<Verdict>,
    /// (chapter title, ids), in the order they are read.
    pub chapters: Vec<(String, Vec<String>)>,
}

/// Verdicts checked against the order things happened in: only a decision made after another
/// replaces it, and both must be among those listed (`known`: id → message). All that is wrong,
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
pub fn apply(old: Option<&Page>, marks: &[Mark], upto: u64, asked: &[String], answer: &Answer, kind: &str, now: u64) -> Page {
    let chapter_of = |id: &str| answer.chapters.iter().find(|(_, ids)| ids.iter().any(|x| x == id)).map(|(t, _)| t.trim().to_string()).filter(|t| !t.is_empty());
    let mut items = Vec::with_capacity(marks.len());
    for m in marks {
        let before = old.and_then(|p| p.items.iter().find(|i| same(m, i)));
        let mut item = match before {
            Some(b) if b.judged == Judged::Human => b.clone(),
            _ if asked.contains(&m.id) => {
                let v = answer.items.iter().find(|v| v.id == m.id);
                Item {
                    id: m.id.clone(),
                    at: m.at,
                    recap: m.recap,
                    text: m.text.clone(),
                    status: if v.is_some() { Status::Replaced } else { Status::InForce },
                    by: v.map(|v| v.by.clone()),
                    why: v.map(|v| v.why.trim().to_string()).unwrap_or_default(),
                    judged: Judged::Llm,
                    chapter: before.map(|b| b.chapter.clone()).unwrap_or_default(),
                }
            }
            Some(b) => b.clone(),
            None => Item { id: m.id.clone(), at: m.at, recap: m.recap, text: m.text.clone(), status: Status::InForce, by: None, why: String::new(), judged: Judged::Llm, chapter: String::new() },
        };
        item.recap = m.recap;
        item.at = m.at;
        if let Some(c) = chapter_of(&m.id) {
            item.chapter = c;
        }
        items.push(item);
    }
    // A replaced one whose replacer is gone (its recap was deleted) holds again, until judged again.
    let ids: Vec<String> = items.iter().map(|i| i.id.clone()).collect();
    for i in items.iter_mut().filter(|i| i.judged == Judged::Llm && i.status == Status::Replaced) {
        if !i.by.as_ref().is_some_and(|b| ids.contains(b)) {
            i.status = Status::InForce;
            i.by = None;
            i.why.clear();
        }
    }
    let had = |i: &Item| old.is_some_and(|p| p.items.iter().any(|o| o.id == i.id && o.text == i.text));
    let added = items.iter().filter(|i| !had(i)).count();
    let replaced = items.iter().filter(|i| i.status == Status::Replaced && !old.is_some_and(|p| p.items.iter().any(|o| o.id == i.id && o.status == Status::Replaced))).count();
    let mut log = old.map(|p| p.log.clone()).unwrap_or_default();
    log.push(LogLine { time: now, kind: kind.into(), added, replaced, model: String::new(), tokens_in: 0, tokens_out: 0, cost_usd: None, secs: 0 });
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
    Page { upto, built: now, basis: basis(marks), items, chapters, log }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn m(id: &str, at: u64, text: &str) -> Mark {
        Mark { id: id.into(), at, recap: id.split('.').next().unwrap().parse().unwrap(), text: text.into() }
    }
    fn v(id: &str, by: &str) -> Verdict {
        Verdict { id: id.into(), by: by.into(), why: String::new() }
    }
    fn ans(items: Vec<Verdict>) -> Answer {
        Answer { items, chapters: vec![] }
    }
    fn ids(ms: &[Mark]) -> Vec<String> {
        ms.iter().map(|m| m.id.clone()).collect()
    }

    #[test]
    fn a_stretch_at_the_end_is_new_anything_else_is_all_again() {
        let marks = vec![m("1.1", 3, "a"), m("2.1", 12, "b")];
        assert_eq!(need(None, &marks, 20), Need::All, "never sorted out");
        let page = apply(None, &marks, 20, &ids(&marks), &ans(vec![]), "all", 1);
        assert_eq!(need(Some(&page), &marks, 20), Need::Nothing);
        let grown = vec![m("1.1", 3, "a"), m("2.1", 12, "b"), m("3.1", 25, "c")];
        assert_eq!(need(Some(&page), &grown, 30), Need::New(vec![m("3.1", 25, "c")]));
        assert_eq!(need(Some(&page), &marks, 40), Need::New(vec![]), "a recap with no decisions still moves it on");
        // Recap 1 summed up again: one more decision, inside what was sorted out.
        let redone = vec![m("1.1", 3, "a"), m("1.2", 7, "a2"), m("2.1", 12, "b")];
        assert_eq!(need(Some(&page), &redone, 20), Need::All);
        // Reworded, or its recap deleted.
        assert_eq!(need(Some(&page), &[m("1.1", 3, "a!"), m("2.1", 12, "b")], 20), Need::All);
        assert_eq!(need(Some(&page), &[m("2.1", 12, "b")], 20), Need::All);
    }

    #[test]
    fn two_decisions_at_one_message_are_judged_apart() {
        // #2131 holds two: the browser one is replaced, the other isn't.
        let marks = vec![m("1.1", 2131, "瀏覽器加一般模式"), m("1.2", 2131, "ask_write 開放改標題"), m("2.1", 2290, "不做內建瀏覽器")];
        let page = apply(None, &marks, 3000, &ids(&marks), &ans(vec![v("1.1", "2.1")]), "all", 1);
        assert_eq!(page.items.iter().map(|i| i.status).collect::<Vec<_>>(), vec![Status::Replaced, Status::InForce, Status::InForce]);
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
        let mut page = apply(None, &marks, 30, &all, &ans(vec![v("1.1", "2.1")]), "all", 1);
        assert_eq!(page.items[0].status, Status::Replaced);
        set(&mut page, "2.1", Some(Status::NotDecision), None).unwrap();
        // Sorted out again: the agent says nothing of #12, the human's state stays.
        let again = apply(Some(&page), &marks, 30, &all, &ans(vec![]), "all", 2);
        assert_eq!(again.items[1].status, Status::NotDecision);
        assert_eq!(again.items[1].judged, Judged::Human);
        assert_eq!(again.items[0].status, Status::InForce);
        // Recap 2 deleted: 1.1 was replaced by 2.1, which is gone, so it holds again.
        let left = apply(Some(&page), &marks[..1], 10, &[], &ans(vec![]), "all", 2);
        assert_eq!(left.items[0].status, Status::InForce);
    }

    #[test]
    fn chapters_keep_their_order_and_a_new_one_joins_its_own() {
        let marks = vec![m("1.1", 3, "a"), m("2.1", 12, "b"), m("2.2", 20, "c")];
        let a = Answer { items: vec![v("1.1", "2.1")], chapters: vec![("側欄".into(), vec!["1.1".into(), "2.1".into()]), ("發版".into(), vec!["2.2".into()])] };
        let page = apply(None, &marks, 30, &ids(&marks), &a, "all", 1);
        assert_eq!(page.chapters, vec!["側欄", "發版"]);
        assert_eq!(page.items.iter().map(|i| i.chapter.as_str()).collect::<Vec<_>>(), vec!["側欄", "側欄", "發版"]);
        let grown = vec![m("1.1", 3, "a"), m("2.1", 12, "b"), m("2.2", 20, "c"), m("3.1", 31, "d")];
        let b = Answer { items: vec![v("2.2", "3.1")], chapters: vec![("發版".into(), vec!["3.1".into()])] };
        let next = apply(Some(&page), &grown, 40, &["2.2".into(), "3.1".into()], &b, "new", 2);
        assert_eq!(next.items[1].chapter, "側欄");
        assert_eq!(next.items[3].chapter, "發版");
        assert_eq!(next.items[2].status, Status::Replaced);
        assert_eq!(next.chapters, vec!["側欄", "發版"]);
    }
}
