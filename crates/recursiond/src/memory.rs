//! Memory beyond the human's decisions: what happened (events, written by Recursion) and what
//! the agents learned from it (lessons, written by the agents), per project; and how all of
//! Knowledge is searched.
//!
//! Search goes the way Claude Code finds things: no index and no word splitting. The agent gives
//! a few short keywords (both languages, other ways of saying it) and each is looked for as it
//! is written, any case; what matches more of them comes first, a match in the name before one in
//! the text. The project's glossary joins the two languages: a keyword that is a term's name or
//! one of its aliases (咒語 ↔ Spells) is looked for under all of its names.

use crate::recaps::Term;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

// ── Search ──

/// The keywords of a query: split on spaces and list commas, each once, any case.
pub fn keywords(query: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for k in query.split(|c: char| c.is_whitespace() || matches!(c, ',' | '，' | '、' | ';' | '；' | '|')) {
        let k = k.trim().trim_matches(|c: char| matches!(c, '"' | '\'' | '「' | '」' | '“' | '”')).to_lowercase();
        if !k.is_empty() && !out.contains(&k) {
            out.push(k);
        }
    }
    out
}

/// Each keyword with the other names the glossary gives it (a term it names, or one of its
/// aliases): looked for under any of them.
pub fn expand(keys: &[String], terms: &[Term]) -> Vec<Vec<String>> {
    keys.iter()
        .map(|k| {
            let mut names = vec![k.clone()];
            for t in terms {
                let all: Vec<String> = std::iter::once(&t.name).chain(t.aliases.iter()).map(|n| n.to_lowercase()).collect();
                if all.iter().any(|n| n == k) {
                    for n in all {
                        if !names.contains(&n) {
                            names.push(n);
                        }
                    }
                }
            }
            names
        })
        .collect()
}

/// How well one thing (its name, and its text, both lower case) matches the keyword groups:
/// 0 when none does. Each group found counts; found in the name counts more; the whole query
/// as written, found as it is, more again.
pub fn score(groups: &[Vec<String>], whole: &str, name: &str, text: &str) -> f64 {
    if groups.is_empty() {
        return 0.0;
    }
    let mut hit = 0usize;
    let mut in_name = 0usize;
    for g in groups {
        let n = g.iter().any(|k| name.contains(k.as_str()));
        if n || g.iter().any(|k| text.contains(k.as_str())) {
            hit += 1;
        }
        if n {
            in_name += 1;
        }
    }
    if hit == 0 {
        return 0.0;
    }
    let mut s = hit as f64 * 10.0 + in_name as f64 * 4.0;
    if hit == groups.len() {
        s += 5.0;
    }
    if groups.len() > 1 && !whole.is_empty() && (name.contains(whole) || text.contains(whole)) {
        s += 8.0;
    }
    s
}

/// Things to search: (name, text, newest-first tie breaker). The indices of those that match,
/// best first (a tie: the newer first).
pub fn rank(query: &str, terms: &[Term], docs: &[(String, String, u64)]) -> Vec<usize> {
    let keys = keywords(query);
    let groups = expand(&keys, terms);
    let whole = query.trim().to_lowercase();
    let mut hits: Vec<(f64, u64, usize)> = docs
        .iter()
        .enumerate()
        .filter_map(|(i, (n, t, at))| {
            let s = score(&groups, &whole, &n.to_lowercase(), &t.to_lowercase());
            (s > 0.0).then_some((s, *at, i))
        })
        .collect();
    hits.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap().then(b.1.cmp(&a.1)));
    hits.into_iter().map(|(_, _, i)| i).collect()
}

// ── Events and lessons ──

fn dir(project: &str) -> PathBuf {
    // Tests never touch the human's memory.
    #[cfg(test)]
    let base = std::env::temp_dir().join(format!("recursiond-test-memory-{}", std::process::id()));
    #[cfg(not(test))]
    let base = crate::home().join("memory");
    base.join(project)
}

fn lock() -> std::sync::MutexGuard<'static, ()> {
    static L: std::sync::Mutex<()> = std::sync::Mutex::new(());
    L.lock().unwrap_or_else(|e| e.into_inner())
}

/// Something that happened, as Recursion saw it (not what anyone thinks of it): a task done,
/// failed, sent back or passed; a message doubted, marked wrong or given a 👎.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Event {
    pub id: String,
    pub at: u64,
    pub chat: String,
    /// The member it is about.
    #[serde(default)]
    pub by: String,
    #[serde(default)]
    pub alias: String,
    /// task_done, task_failed, task_back, task_pass, doubt, thumbs_down; lesson (a mistake a lesson
/// was learned from, found any other way).
    pub kind: String,
    /// What it was about: the task's title, the message's start.
    pub text: String,
    /// What came of it, as said: a result, the reason sent back, the verdict.
    #[serde(default)]
    pub outcome: String,
    /// The messages it points at (chat numbers).
    #[serde(default)]
    pub msgs: Vec<u64>,
    /// The model the member ran on then (for the count of mistakes by model).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub model: String,
    /// The lesson learned from it (its id), if one was.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub lesson: String,
    /// What kind of mistake, broadly (大類) and closely (小類): named by the agent writing its
    /// lesson, sorted again (merged, renamed, filled in) each time the memory is tidied.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub group: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub category: String,
}

/// The kinds of event that are a mistake (counted in the mistake stats): the rest are things done.
pub const MISTAKES: &[&str] = &["task_failed", "task_back", "doubt", "thumbs_down", "lesson"];
pub fn is_mistake(kind: &str) -> bool {
    MISTAKES.contains(&kind)
}

/// What an agent learned. A lesson (L<n>): it went wrong first, then this worked; counted among the
/// mistakes. A note (N<n>, `kind` "note"): what works, found out or decided along the way (a rule
/// of the project, a fact of its machines), with no mistake behind it. Written by the agents and in
/// use at once; the human can turn one off or delete it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Lesson {
    pub id: String,
    /// Shown as L<n>, per project.
    pub num: u64,
    pub at: u64,
    pub updated: u64,
    pub chat: String,
    pub by: String,
    /// When it applies: what one is doing or seeing.
    pub when: String,
    /// What was tried first, and why it failed.
    pub tried: String,
    /// What worked, and how it was known to work.
    pub worked: String,
    /// The chat's messages it comes from.
    pub evidence: Vec<u64>,
    /// Turned off (by the human, or found wrong): why. Not given to the agents any more.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub off: String,
    /// The events it was learned from (their ids): what went wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub events: Vec<String>,
    /// The kind of mistake it is about, as its events (大類, 小類).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub group: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub category: String,
    /// "note" for a note; empty for a lesson.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub kind: String,
}

impl Lesson {
    pub fn is_note(&self) -> bool {
        self.kind == "note"
    }
    pub fn label(&self) -> String {
        format!("{}{}", if self.is_note() { "N" } else { "L" }, self.num)
    }
    pub fn text(&self) -> String {
        format!("{}\n{}\n{}", self.when, self.tried, self.worked)
    }
    pub fn for_agent(&self) -> String {
        if self.is_note() {
            let ev = self.evidence.iter().map(|n| format!("#{n}")).collect::<Vec<_>>().join(", ");
            return format!("# Note {} {}\nWhen: {}\nWhat: {}\nEvidence: {ev} (chat {})\n", self.label(), if self.off.is_empty() { String::new() } else { format!("(off: {})", self.off) }, self.when, self.worked, self.chat);
        }
        let ev = self.evidence.iter().map(|n| format!("#{n}")).collect::<Vec<_>>().join(", ");
        let from = if self.events.is_empty() { String::new() } else { format!("Learned from: {}\n", self.events.iter().map(|e| format!("E-{e}")).collect::<Vec<_>>().join(", ")) };
        let kind = if self.group.is_empty() { String::new() } else { format!("Kind of mistake: {}\n", category_name(&self.group, &self.category)) };
        format!(
            "# Lesson {} {}\nWhen: {}\nTried first: {}\nWhat worked: {}\nEvidence: {ev} (chat {})\n{from}{kind}",
            self.label(),
            if self.off.is_empty() { String::new() } else { format!("(off: {})", self.off) },
            self.when,
            self.tried,
            self.worked,
            self.chat
        )
    }
}

pub fn events(project: &str) -> Vec<Event> {
    let _g = lock();
    std::fs::read_to_string(dir(project).join("events.jsonl")).unwrap_or_default().lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

/// Kept as said; the same thing (kind and text and messages) at most once a minute. Its id, if kept.
pub fn record(project: &str, mut e: Event) -> Option<String> {
    if project.is_empty() {
        return None;
    }
    let had = events(project);
    if had.iter().rev().take(50).any(|x| x.kind == e.kind && x.text == e.text && x.msgs == e.msgs && e.at.saturating_sub(x.at) < 60_000) {
        return None;
    }
    let _g = lock();
    if e.id.is_empty() {
        e.id = crate::model::new_id();
    }
    let id = e.id.clone();
    let d = dir(project);
    let _ = std::fs::create_dir_all(&d);
    if let Ok(line) = serde_json::to_string(&e) {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(d.join("events.jsonl")) {
            let _ = writeln!(f, "{line}");
        }
    }
    Some(id)
}

/// Changes one event (by id, or `E-<id>`) in place. Whether there was one.
pub fn update_event(project: &str, id: &str, f: impl FnOnce(&mut Event)) -> bool {
    let id = id.trim().trim_start_matches("E-");
    let mut all = events(project);
    let Some(e) = all.iter_mut().find(|e| e.id == id) else { return false };
    f(e);
    let _g = lock();
    let d = dir(project);
    let body: String = all.iter().filter_map(|e| serde_json::to_string(e).ok()).map(|l| l + "\n").collect();
    let tmp = d.join("events.jsonl.tmp");
    std::fs::write(&tmp, body).is_ok() && std::fs::rename(&tmp, d.join("events.jsonl")).is_ok()
}

/// A lesson and the event it was learned from, each pointing at the other. With no event given
/// (or none by that id), one is kept for it: "it went wrong here", so every mistake a lesson was
/// learned from is counted among the events, however it was found. `ev`: the event to keep then.
pub fn link_lesson(project: &str, lesson: &str, event: Option<&str>, ev: Event) -> Result<String, String> {
    // The event is the kind of mistake its lesson says (when it says one).
    let (group, category) = lessons(project).into_iter().find(|l| l.id == lesson).map(|l| (l.group, l.category)).unwrap_or_default();
    let linked = event
        .filter(|e| {
            update_event(project, e, |x| {
                x.lesson = lesson.to_string();
                if !group.is_empty() {
                    (x.group, x.category) = (group.clone(), category.clone());
                }
            })
        })
        .map(|e| e.trim().trim_start_matches("E-").to_string());
    let id = match linked {
        Some(id) => id,
        None => record(project, Event { lesson: lesson.to_string(), group: if group.is_empty() { ev.group.clone() } else { group.clone() }, category: if group.is_empty() { ev.category.clone() } else { category.clone() }, ..ev }).ok_or("the event wasn't kept")?,
    };
    with_lessons(project, |all| {
        if let Some(l) = all.iter_mut().find(|l| l.id == lesson) {
            if !l.events.contains(&id) {
                l.events.push(id.clone());
            }
        }
        Ok(())
    })?;
    Ok(id)
}

/// Lessons written before events were kept for them get one each, when they were written.
pub fn link_old_lessons(project: &str) {
    for l in lessons(project).into_iter().filter(|l| l.events.is_empty() && !l.is_note()) {
        let ev = Event { at: l.at, chat: l.chat.clone(), alias: l.by.clone(), kind: "lesson".into(), text: l.when.clone(), outcome: l.worked.chars().take(1500).collect(), msgs: l.evidence.clone(), ..Default::default() };
        let _ = link_lesson(project, &l.id, None, ev);
    }
}

/// The kinds of mistake in use (大類, 小類) and how many times each happened, most first.
pub fn categories(project: &str) -> Vec<(String, String, usize)> {
    let mut out: Vec<(String, String, usize)> = Vec::new();
    for e in events(project).into_iter().filter(|e| is_mistake(&e.kind) && !e.group.is_empty()) {
        match out.iter_mut().find(|o| o.0 == e.group && o.1 == e.category) {
            Some(o) => o.2 += 1,
            None => out.push((e.group, e.category, 1)),
        }
    }
    out.sort_by(|a, b| b.2.cmp(&a.2).then(a.0.cmp(&b.0)).then(a.1.cmp(&b.1)));
    out
}

/// "大類 › 小類".
pub fn category_name(group: &str, category: &str) -> String {
    if category.is_empty() { group.to_string() } else { format!("{group} › {category}") }
}

/// A lesson's kind of mistake, and its events' with it.
pub fn set_category(project: &str, lesson: &str, group: &str, category: &str) -> Result<(), String> {
    let events = with_lessons(project, |all| {
        let l = find(all, lesson).ok_or_else(|| format!("no lesson {lesson}"))?;
        (l.group, l.category) = (group.to_string(), category.to_string());
        Ok(l.events.clone())
    })?;
    for e in events {
        update_event(project, &e, |x| (x.group, x.category) = (group.to_string(), category.to_string()));
    }
    Ok(())
}

/// One kind of mistake after a tidy: what it is called now, the kinds it takes in (by their
/// "大類 › 小類" names) and the events put in it.
#[derive(Debug, Clone, Default)]
pub struct Sort {
    pub group: String,
    pub category: String,
    pub from: Vec<String>,
    pub events: Vec<String>,
}

/// Sorts the mistakes again: each kind named in a `from` takes its new name, each event listed
/// goes in its kind, lessons with them. How many events changed kind.
pub fn resort(project: &str, sorts: &[Sort]) -> Result<usize, String> {
    let target = |g: &str, c: &str, id: &str| -> Option<&Sort> {
        let name = category_name(g, c);
        sorts.iter().find(|s| s.events.iter().any(|e| e.trim().trim_start_matches("E-") == id)).or_else(|| if g.is_empty() { None } else { sorts.iter().find(|s| s.from.iter().any(|f| f.trim() == name)) })
    };
    let mut all = events(project);
    let mut changed = 0;
    for e in all.iter_mut().filter(|e| is_mistake(&e.kind)) {
        if let Some(s) = target(&e.group, &e.category, &e.id) {
            if e.group != s.group || e.category != s.category {
                (e.group, e.category) = (s.group.clone(), s.category.clone());
                changed += 1;
            }
        }
    }
    if changed > 0 {
        let _g = lock();
        let d = dir(project);
        let body: String = all.iter().filter_map(|e| serde_json::to_string(e).ok()).map(|l| l + "\n").collect();
        let tmp = d.join("events.jsonl.tmp");
        std::fs::write(&tmp, body).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, d.join("events.jsonl")).map_err(|e| e.to_string())?;
    }
    // A lesson is the kind of its (first) event.
    let kinds: std::collections::HashMap<String, (String, String)> = all.iter().filter(|e| !e.group.is_empty()).map(|e| (e.id.clone(), (e.group.clone(), e.category.clone()))).collect();
    with_lessons(project, |ls| {
        for l in ls.iter_mut() {
            if let Some((g, c)) = l.events.iter().find_map(|e| kinds.get(e)) {
                (l.group, l.category) = (g.clone(), c.clone());
            }
        }
        Ok(())
    })?;
    Ok(changed)
}

pub fn lessons(project: &str) -> Vec<Lesson> {
    let _g = lock();
    std::fs::read(dir(project).join("lessons.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save_lessons(project: &str, all: &[Lesson]) -> Result<(), String> {
    let d = dir(project);
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    let tmp = d.join("lessons.json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(all).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, d.join("lessons.json")).map_err(|e| e.to_string())
}

/// Changes the project's lessons under one lock.
pub fn with_lessons<R>(project: &str, f: impl FnOnce(&mut Vec<Lesson>) -> Result<R, String>) -> Result<R, String> {
    let mut all = lessons(project);
    let _g = lock();
    let r = f(&mut all)?;
    save_lessons(project, &all)?;
    Ok(r)
}

/// Finds a lesson or note by id, L<n> or N<n> (they share the numbers).
pub fn find<'a>(all: &'a mut [Lesson], key: &str) -> Option<&'a mut Lesson> {
    let k = key.trim();
    let n = k.trim_start_matches(['L', 'l', 'N', 'n']).parse::<u64>().ok().filter(|_| k.starts_with(['L', 'l', 'N', 'n']));
    all.iter_mut().find(|l| l.id == k || Some(l.num) == n)
}

/// The project's lessons in use most like `about` (the chat's name and what was said lately),
/// at most `max`; when nothing matches, the newest.
#[cfg_attr(not(test), allow(dead_code))]
pub fn relevant(project: &str, about: &str, terms: &[Term], max: usize) -> Vec<Lesson> {
    let live: Vec<Lesson> = lessons(project).into_iter().filter(|l| l.off.is_empty()).collect();
    if live.len() <= max {
        return live;
    }
    let docs: Vec<(String, String, u64)> = live.iter().map(|l| (l.when.clone(), l.text(), l.updated)).collect();
    // Of what was said, the words long enough to tell something.
    let q: String = keywords(about).into_iter().filter(|k| k.chars().count() >= 2).take(40).collect::<Vec<_>>().join(" ");
    let mut picked: Vec<usize> = rank(&q, terms, &docs);
    for i in (0..live.len()).rev() {
        if !picked.contains(&i) {
            picked.push(i);
        }
    }
    let mut newest: Vec<usize> = (0..live.len()).collect();
    newest.sort_by_key(|&i| std::cmp::Reverse(live[i].updated));
    if picked.is_empty() {
        picked = newest;
    }
    // In their own order: the brief it goes into is sent again only when it changes, so the same
    // lessons ranked otherwise must not make it change.
    let mut out: Vec<Lesson> = picked.into_iter().take(max).map(|i| live[i].clone()).collect();
    out.sort_by_key(|l| l.num);
    out
}

/// The project's own 中英 table: other names for its terms, beyond what its recaps' glossaries
/// say (filled by tidying; the human may change it). As terms, for the search.
pub fn aliases(project: &str) -> Vec<Term> {
    let _g = lock();
    std::fs::read(dir(project).join("aliases.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn set_aliases(project: &str, all: &[Term]) -> Result<(), String> {
    let _g = lock();
    let d = dir(project);
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    std::fs::write(d.join("aliases.json"), serde_json::to_vec_pretty(all).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

/// The project's terms for the search: its recaps' glossaries and its own table, joined by name.
pub fn terms(project: &str) -> Vec<Term> {
    let mut out: Vec<Term> = Vec::new();
    for t in crate::recaps::index(project).into_iter().flat_map(|r| r.draft.glossary).chain(aliases(project)) {
        match out.iter_mut().find(|o| o.name.to_lowercase() == t.name.to_lowercase()) {
            Some(o) => crate::agents::recap::add_aliases(o, t.aliases),
            None => {
                let mut t = t;
                let a = std::mem::take(&mut t.aliases);
                crate::agents::recap::add_aliases(&mut t, a);
                out.push(t);
            }
        }
    }
    out
}

pub fn tools() -> serde_json::Value {
    serde_json::json!([{
        "name": "lesson_write",
        "description": "Keep what you learned for this project's agents, so the next one starts from it. Two kinds:\n\
- a lesson (the default): something went wrong first and then you found what makes it right: a fix that took several tries, an \
approach the human turned down for a reason, a tool or command that behaves other than expected. Counted among the mistakes.\n\
- a note (`kind` \"note\"): what works, found out along the way with nothing going wrong: a rule of the project, a fact of its \
machines or tools, how something is done here, a step that must come first. Give `when` and `worked` (what holds; no `tried`).\n\
Not for a decision of the human's (that is the Wiki's), nor for what anyone would know without this project. It is in use at once: \
the project's agents are told the memory changed and look it up by its `when` (write it with the words one would search for). \
Give `id` (L<n> or N<n>) to change one instead of adding a near copy.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "id": { "type": "string", "description": "L<n> or N<n> to change; omit to add one" },
                "kind": { "type": "string", "enum": ["lesson", "note"], "description": "lesson (default): went wrong, then this worked. note: what works, with no mistake behind it" },
                "when": { "type": "string", "description": "When it applies: what one is doing or seeing, in a line, with the words someone would search for" },
                "tried": { "type": "string", "description": "What was tried first, and why it failed (a lesson only)" },
                "worked": { "type": "string", "description": "What worked, and how you know it did (for a note: what holds)" },
                "evidence": { "type": "array", "items": { "type": "integer" }, "description": "This chat's message numbers it comes from" },
                "event": { "type": "string", "description": "The event it was learned from, if there is one (E-…, from knowledge_search kind event: a task sent back, a 👎, a doubt); omit and one is kept for it" },
                "group": { "type": "string", "description": "The broad kind of mistake (大類), a few words, e.g. 狀態沒清 / state left behind. Use one already in use (lesson_write's answer and knowledge_search kind lesson list them) when it is that kind; a new one only for a kind none of them is" },
                "category": { "type": "string", "description": "The close kind within it (小類), a few words, e.g. 強制停止後思考卡片沒清. Reuse one in use when it is the same mistake" },
                "off": { "type": "string", "description": "Turn the lesson off: why it no longer holds" }
            }
        }
    }])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn term(name: &str, aliases: &[&str]) -> Term {
        Term { name: name.into(), desc: String::new(), aliases: aliases.iter().map(|s| s.to_string()).collect(), sources: vec![] }
    }

    #[test]
    fn keywords_split_on_spaces_and_commas_and_come_once() {
        assert_eq!(keywords("推送 push，被擋、Push"), vec!["推送", "push", "被擋"]);
        assert_eq!(keywords("  "), Vec::<String>::new());
    }

    #[test]
    fn a_term_is_looked_for_under_all_its_names() {
        let t = [term("Spells", &["咒語"]), term("Debate", &["辯論"])];
        assert_eq!(expand(&["咒語".into()], &t), vec![vec!["咒語".to_string(), "spells".into()]]);
        let docs = vec![("Spell 清單".to_string(), "spells live in the library".to_string(), 1), ("無關".to_string(), "其他".to_string(), 2)];
        assert_eq!(rank("咒語", &t, &docs), vec![0]);
        assert!(rank("咒語", &[], &docs).is_empty(), "without the glossary the other language isn't found");
    }

    #[test]
    fn more_keywords_found_and_found_in_the_name_come_first() {
        let docs = vec![
            ("發版".to_string(), "push 被擋 by swarm".to_string(), 1),
            ("push 被擋".to_string(), "原因是 lead".to_string(), 0),
            ("別的".to_string(), "只有 push".to_string(), 5),
        ];
        assert_eq!(rank("push 被擋", &[], &docs), vec![1, 0, 2]);
        assert_eq!(rank("一個字也沒有", &[], &docs), Vec::<usize>::new());
    }

    #[test]
    fn events_are_kept_once_and_lessons_found_by_label() {
        let p = format!("t-{}", crate::model::new_id());
        let e = Event { at: 1_000, chat: "c".into(), kind: "task_back".into(), text: "改 UI".into(), outcome: "少了測試".into(), msgs: vec![3], ..Default::default() };
        record(&p, e.clone());
        record(&p, Event { at: 2_000, ..e.clone() });
        assert_eq!(events(&p).len(), 1, "the same thing within a minute is kept once");
        record(&p, Event { at: 200_000, ..e });
        assert_eq!(events(&p).len(), 2);
        with_lessons(&p, |all| {
            all.push(Lesson { id: "x".into(), num: 1, when: "發版時 push 被擋".into(), tried: "重試".into(), worked: "lead 解除後再推".into(), evidence: vec![3], ..Default::default() });
            Ok(())
        })
        .unwrap();
        let mut all = lessons(&p);
        assert_eq!(find(&mut all, "L1").map(|l| l.id.clone()), Some("x".into()));
        assert_eq!(relevant(&p, "push", &[], 5).len(), 1);
        let _ = std::fs::remove_dir_all(dir(&p));
    }

    #[test]
    fn a_note_shares_the_numbers_but_is_no_mistake() {
        let p = format!("t-{}", crate::model::new_id());
        with_lessons(&p, |all| {
            all.push(Lesson { id: "l".into(), num: 1, when: "push 被擋".into(), tried: "重試".into(), worked: "解除後再推".into(), evidence: vec![1], ..Default::default() });
            all.push(Lesson { id: "n".into(), num: 2, when: "跑 cargo".into(), worked: "先加 rustup 的 PATH".into(), evidence: vec![2], kind: "note".into(), ..Default::default() });
            Ok(())
        })
        .unwrap();
        let mut all = lessons(&p);
        assert_eq!(all[1].label(), "N2");
        assert!(all[1].for_agent().starts_with("# Note N2"));
        assert_eq!(find(&mut all, "N2").map(|l| l.id.clone()), Some("n".into()));
        assert_eq!(find(&mut all, "L2").map(|l| l.id.clone()), Some("n".into()), "one row of numbers");
        assert!(find(&mut all, "2").is_none());
        // Only the lesson is a mistake: old ones get an event, the note none.
        link_old_lessons(&p);
        assert_eq!(events(&p).len(), 1);
        assert_eq!(lessons(&p)[1].events.len(), 0);
        let _ = std::fs::remove_dir_all(dir(&p));
    }

    #[test]
    fn a_lesson_and_what_went_wrong_point_at_each_other() {
        let p = format!("t-{}", crate::model::new_id());
        let back = record(&p, Event { at: 1_000, kind: "task_back".into(), text: "改 UI".into(), ..Default::default() }).unwrap();
        with_lessons(&p, |all| {
            for (id, num, at) in [("a", 1, 10), ("b", 2, 20), ("old", 3, 5)] {
                all.push(Lesson { id: id.into(), num, at, when: format!("when {id}"), worked: "ok".into(), evidence: vec![num], ..Default::default() });
            }
            Ok(())
        })
        .unwrap();
        // Named: the event it came from is the one linked, none added.
        assert_eq!(link_lesson(&p, "a", Some(&format!("E-{back}")), Event::default()).unwrap(), back);
        // Not named: one is kept for it.
        let new = link_lesson(&p, "b", None, Event { at: 30, kind: "lesson".into(), text: "when b".into(), ..Default::default() }).unwrap();
        // Written before: one each, once.
        link_old_lessons(&p);
        link_old_lessons(&p);
        let ev = events(&p);
        assert_eq!(ev.len(), 3);
        assert_eq!(ev.iter().find(|e| e.id == back).unwrap().lesson, "a");
        assert_eq!(ev.iter().find(|e| e.id == new).unwrap().lesson, "b");
        let old = ev.iter().find(|e| e.lesson == "old").unwrap();
        assert_eq!((old.at, old.kind.as_str(), old.msgs.clone()), (5, "lesson", vec![3]));
        let ls = lessons(&p);
        assert!(ls.iter().all(|l| l.events.len() == 1));
        assert!(ls.iter().find(|l| l.id == "a").unwrap().for_agent().contains(&format!("E-{back}")));
        let _ = std::fs::remove_dir_all(dir(&p));
    }

    #[test]
    fn mistakes_are_counted_by_kind_and_sorted_again() {
        let p = format!("t-{}", crate::model::new_id());
        with_lessons(&p, |all| {
            all.push(Lesson { id: "l1".into(), num: 1, when: "強制停止".into(), group: "狀態沒清".into(), category: "思考卡片".into(), ..Default::default() });
            Ok(())
        })
        .unwrap();
        let e1 = link_lesson(&p, "l1", None, Event { at: 1, kind: "lesson".into(), text: "a".into(), ..Default::default() }).unwrap();
        assert_eq!(events(&p)[0].group, "狀態沒清", "the event is the kind its lesson says");
        let e2 = record(&p, Event { at: 100_000, kind: "thumbs_down".into(), text: "b".into(), group: "狀態未清除".into(), category: "串流".into(), ..Default::default() }).unwrap();
        let e3 = record(&p, Event { at: 200_000, kind: "doubt".into(), text: "c".into(), ..Default::default() }).unwrap();
        record(&p, Event { at: 300_000, kind: "task_done".into(), text: "d".into(), ..Default::default() });
        assert_eq!(categories(&p).len(), 2, "only mistakes with a kind are counted");
        // A tidy: the two names of one group made one, and the doubt with no kind put in it.
        let sorts = [Sort { group: "狀態沒清".into(), category: "串流".into(), from: vec!["狀態未清除 › 串流".into()], events: vec![format!("E-{e3}")] }];
        assert_eq!(resort(&p, &sorts).unwrap(), 2);
        let all = events(&p);
        assert!(all.iter().filter(|e| e.id == e2 || e.id == e3).all(|e| e.group == "狀態沒清" && e.category == "串流"));
        assert_eq!(all.iter().find(|e| e.id == e1).unwrap().category, "思考卡片", "a kind not named stays");
        assert_eq!(all.iter().find(|e| e.kind == "task_done").unwrap().group, "", "what went right is no mistake");
        assert_eq!(categories(&p), vec![("狀態沒清".to_string(), "串流".to_string(), 2), ("狀態沒清".to_string(), "思考卡片".to_string(), 1)]);
        // The lesson moved with its event.
        set_category(&p, "L1", "並發", "競態").unwrap();
        assert_eq!(lessons(&p)[0].group, "並發");
        assert_eq!(events(&p).iter().find(|e| e.id == e1).unwrap().category, "競態");
        let _ = std::fs::remove_dir_all(dir(&p));
    }

    // ── The evaluation: the old search against the new, on a made-up project. ──

    /// The search before: every space-split word must be in the text, newest first.
    fn old_rank(query: &str, docs: &[(String, String, u64)]) -> Vec<usize> {
        let words: Vec<String> = query.split_whitespace().map(|w| w.to_lowercase()).collect();
        let mut hits: Vec<usize> = (0..docs.len()).filter(|&i| {
            let t = format!("{} {}", docs[i].0, docs[i].1).to_lowercase();
            words.iter().all(|w| t.contains(w.as_str()))
        }).collect();
        hits.sort_by_key(|&i| std::cmp::Reverse(docs[i].2));
        hits
    }

    fn corpus() -> (Vec<(String, String, u64)>, Vec<Term>) {
        let d = |n: &str, t: &str, at: u64| (n.to_string(), t.to_string(), at);
        let docs = vec![
            d("Swarm lead 不能 push", "被當成 swarm 領隊時 --disallowedTools 擋下 git push 與 release；計畫結束後才解除", 10),
            d("發版流程", "scripts/release.sh 觸發 GitHub release.yml，建好後寫入 Release X 提交", 20),
            d("Spells", "spells live in the library; /Swarm and /Debate are built in", 30),
            d("Debate card", "a moderator leads, two sides take turns, then a vote", 40),
            d("聊天捲動", "Chrome 滾輪小幅往上會被拉回底部，以 Follow.reached 修正", 50),
            d("中文輸入法 Enter", "IME 選字時 keyCode 229，Enter 不送出", 60),
            d("Thread 即時顯示", "thread 回覆邊做邊回傳工具呼叫與文字", 70),
            d("Recap", "written when messages are put away: chapters, decision marks, glossary", 80),
            d("Worker 型號", "swarm worker 預設 Sonnet，可在設定改；resources 列出型號清單", 90),
            d("錯誤 E0382", "borrow of moved value：先 clone 或改用參考", 100),
            d("dev 環境", "pnpm dev:isolated 開獨立 daemon 與 ~/.recursion-dev", 110),
            d("知識搜尋", "knowledge_search 以空白拆詞，全部命中才算", 120),
            d("語音輸入", "SenseVoice 與 whisper.cpp 比較，離線轉文字", 130),
            d("Codex 帳號", "codex 用 gpt-6.2-sol，額度看 5h 視窗", 140),
            d("Materials drawer", "a chat's files, docs and tasks", 150),
            d("run_approved 卡住回合", "發版腳本等建置時，領隊的回合一直 thinking，停止鍵無效；改成背景執行", 160),
            d("過期：worker 一律 Sonnet", "舊做法：claude worker 寫死 sonnet（已被設定取代）", 5),
        ];
        let terms = vec![term("Spells", &["咒語"]), term("Debate", &["辯論"]), term("Recap", &["回顧"]), term("Swarm", &["領隊", "lead"]), term("Materials", &["素材"]), term("release", &["發版", "發佈"]), term("dev:isolated", &["dev 環境"])];
        (docs, terms)
    }

    /// (query, the right answer) — paraphrases, one or two Chinese characters, mixed languages,
    /// an error code, a path, a stale decision, a query with no answer (None).
    fn cases() -> Vec<(&'static str, Option<usize>)> {
        vec![
            ("push 被擋", Some(0)),
            ("為什麼 lead 不能推送 push", Some(0)),
            ("發版", Some(1)),
            ("release 怎麼跑", Some(1)),
            ("咒語", Some(2)),
            ("spells", Some(2)),
            ("辯論", Some(3)),
            ("debate 規則", Some(3)),
            ("捲動 拉回", Some(4)),
            ("滾輪 scroll", Some(4)),
            ("輸入法", Some(5)),
            ("IME enter", Some(5)),
            ("thread 即時", Some(6)),
            ("recap glossary", Some(7)),
            ("回顧", Some(7)),
            ("worker 型號 設定", Some(8)),
            ("E0382", Some(9)),
            ("moved value", Some(9)),
            ("dev:isolated", Some(10)),
            ("dev 環境 daemon", Some(10)),
            ("搜尋 拆詞", Some(11)),
            ("語音", Some(12)),
            ("whisper", Some(12)),
            ("素材", Some(14)),
            ("materials drawer", Some(14)),
            ("主持人 投票", Some(3)),
            ("停止鍵 沒用", Some(15)),
            ("上傳 被拒絕", Some(0)),
            ("agent 一直在想 停不下來", Some(15)),
            ("Kubernetes", None),
        ]
    }

    #[test]
    fn evaluation_old_and_new_search() {
        let (docs, terms) = corpus();
        let rows: [(&str, Box<dyn Fn(&str) -> Vec<usize>>); 3] = [
            ("old: every word, newest first", Box::new(|q| old_rank(q, &docs))),
            ("new: any keyword, ranked", Box::new(|q| rank(q, &[], &docs))),
            ("new + glossary", Box::new(|q| rank(q, &terms, &docs))),
        ];
        let mut out = vec![];
        for (name, f) in rows.iter() {
            let (mut at5, mut rr, mut zero, mut asked, mut stale) = (0, 0.0, 0, 0, 0);
            for (q, want) in cases() {
                let got = f(q);
                match want {
                    Some(w) => {
                        asked += 1;
                        if got.is_empty() {
                            zero += 1;
                        }
                        if let Some(p) = got.iter().position(|&i| i == w) {
                            if p < 5 {
                                at5 += 1;
                            }
                            rr += 1.0 / (p as f64 + 1.0);
                        }
                        if got.first() == Some(&16) {
                            stale += 1;
                        }
                        if !got.iter().take(5).any(|&i| i == w) {
                            println!("  {name}: missed \"{q}\" (got {:?})", got.iter().take(3).map(|&i| docs[i].0.as_str()).collect::<Vec<_>>());
                        }
                    }
                    None => {}
                }
            }
            out.push((name.to_string(), at5 as f64 / asked as f64, rr / asked as f64, zero, stale));
        }
        for (n, r5, mrr, zero, stale) in &out {
            println!("{n:32} Recall@5 {:5.1}%  MRR {:.3}  no result {zero}  stale first {stale}", r5 * 100.0, mrr);
        }
        assert!(out[2].1 >= out[0].1 && out[2].2 >= out[0].2, "the new search finds at least what the old one did");
        assert!(out[2].1 >= 0.85, "the new search with the glossary finds most: {:?}", out[2]);
    }
}
