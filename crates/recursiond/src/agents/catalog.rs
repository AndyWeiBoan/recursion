//! The project's memory catalog, searched by `memory_search`: its decisions (those in force, each
//! with the ones it replaced), its recaps' chapters and to-dos, and the agents' notes, in one
//! search. Built from what is already kept (recaps, the Wiki's states, the notes), by program: no
//! model reads anything. Agents look up what bears on their work instead of being handed it all.

use super::decide::{chat_labels, current_items, place, retired};
use super::Hub;
use crate::decisions::{self, Item, Status};
use crate::recaps;
use serde_json::{json, Value};

/// At most this many of each kind found.
const FOUND: usize = 8;

pub fn tools() -> Value {
    json!([{
        "name": "memory_search",
        "description": "Search this project's memory: the decisions made in its chats (those in force, each with the earlier ones it replaced), \
its recaps' chapters (what happened, with message ranges) and to-dos, and what agents learned (notes and lessons). Give a few short \
keywords, any of which may match, in both languages and other ways of saying it (`發版 release macOS`); the glossary's other names \
count too. It covers what recaps put away: its first lines say from which message on the chat isn't in it yet, to be searched with \
chat_read. Before you change how something works, search what was decided about it, also by the names of the files you are about to change. Read the messages it points to with chat_read \
(another chat's in its recap, with knowledge_read) before you rely on the details.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "query": { "type": "string", "description": "Keywords, any of which may match" },
                "why": { "type": "string", "description": "What you are looking for it for, in a few words: shown to the human on the call" }
            },
            "required": ["query"]
        }
    }])
}

/// The one in force at the end of `i`'s chain of replacements (itself when none replaced it).
fn current<'a>(i: &'a Item, all: &'a [Item]) -> &'a Item {
    let mut at = i;
    let mut seen = vec![i.id.as_str()];
    while at.status == Status::Replaced {
        let Some(next) = at.by.as_ref().and_then(|b| all.iter().find(|x| &x.id == b)) else { break };
        if seen.contains(&next.id.as_str()) {
            break;
        }
        seen.push(&next.id);
        at = next;
    }
    at
}

/// Those `i` replaced, and those they replaced, newest first.
fn history<'a>(i: &Item, all: &'a [Item]) -> Vec<&'a Item> {
    let mut out: Vec<&Item> = Vec::new();
    let mut todo = vec![i.id.clone()];
    while let Some(id) = todo.pop() {
        for x in all.iter().filter(|x| x.status == Status::Replaced && x.by.as_deref() == Some(id.as_str())) {
            if !out.iter().any(|o| o.id == x.id) && x.id != i.id {
                out.push(x);
                todo.push(x.id.clone());
            }
        }
    }
    out.sort_by(|a, b| b.when.cmp(&a.when));
    out
}

impl Hub {
    pub fn memory_search(&self, chat: &str, member: &str, args: &Value) -> Result<String, String> {
        let query = args["query"].as_str().map(str::trim).filter(|q| !q.is_empty()).ok_or("give `query`: a few keywords")?;
        let Some(project) = self.wiki_project(chat) else { return Ok("This project has no memory yet: it is made from its chats' recaps and the agents' notes. Search this chat with chat_read(query=\"a few keywords\").".into()) };
        let found = search(&project, chat, member, query);
        Ok(match self.not_in_memory(chat) {
            Some(note) => format!("{note}\n\n{found}"),
            None => found,
        })
    }
}

impl Hub {
    /// From which message on this chat isn't in the memory yet (its first recap without a summary,
    /// or what no recap put away), how to look there, and what may change a decision. `None`
    /// when there is nothing after it.
    pub(super) fn not_in_memory(&self, chat: &str) -> Option<String> {
        let (refs, latest) = self.with_ws(chat, |ws| (ws.recaps.clone(), ws.messages.last().map(|m| m.seq)));
        let mut upto = 0;
        let mut rest = latest;
        for r in &refs {
            if !r.deleted && !recaps::index(&r.project).iter().any(|x| x.id == r.id && x.summarized()) {
                rest = rest.or(Some(r.to));
                break;
            }
            upto = r.to;
        }
        if rest? <= upto {
            return None;
        }
        let from = upto + 1;
        let reach = if upto == 0 { "Nothing of this chat is in the memory yet".into() } else { format!("The memory covers this chat up to #{upto}") };
        Some(format!(
            "{reach}: messages from #{from} on are not in it and may hold newer decisions. Search them too: chat_read(from={from}, query=\"a few keywords\"). \
Only a clear decision of the human's changes an earlier one; what an agent says, or a question of the human's, is a lead to check."
        ))
    }
}

/// What `memory_search` finds in `project`, for one in `chat`.
fn search(project: &str, chat: &str, member: &str, query: &str) -> String {
    let project = project.to_string();
    {
        let glossary = crate::memory::terms(&project);
        let names = chat_labels(&project);
        let mut out = vec![format!("memory_search: {query}")];

        // Decisions: those matching, each shown as the one in force at the end of its chain.
        let (marks, _) = decisions::marks(&project);
        let page = decisions::load(&project);
        let all: Vec<Item> = current_items(&project, &marks, page.as_ref());
        let live: Vec<&Item> = all.iter().filter(|i| !(retired(i) && i.status != Status::Replaced)).collect();
        let facts = super::decide::Facts::of(&project, &all);
        let docs: Vec<(String, String, u64)> = live.iter().map(|i| (i.words().to_string(), format!("{} {}", i.chapter, facts.files(i)), i.when)).collect();
        let mut shown: Vec<&Item> = Vec::new();
        for n in crate::memory::rank(query, &glossary, &docs) {
            let top = current(live[n], &all);
            if matches!(top.status, Status::NotDecision | Status::Out) || shown.iter().any(|s| s.id == top.id) {
                continue;
            }
            shown.push(top);
            if shown.len() >= FOUND {
                break;
            }
        }
        out.push("\n== Decisions in force (the human's; each with what it replaced)".into());
        if shown.is_empty() {
            out.push("(none)".into());
        }
        for d in &shown {
            let topic = if d.chapter.is_empty() { String::new() } else { format!(" [{}]", d.chapter) };
            let unsure = super::decide::unsure(d, &all, chat, &names);
            out.push(format!("- {} ({}){topic}{unsure}{}", d.words(), place(d, chat, &names), facts.say(d)));
            for h in history(d, &all) {
                let why = if h.why.is_empty() { String::new() } else { format!(" — {}", h.why) };
                out.push(format!("   replaced: {} ({}){why}", h.words(), place(h, chat, &names)));
            }
            for p in &d.partly {
                let Some(b) = all.iter().find(|x| x.id == p.by) else { continue };
                let why = if p.why.is_empty() { String::new() } else { format!(" — {}", p.why) };
                out.push(format!("   partly changed by: {} ({}){why}; the rest still holds", b.words(), place(b, chat, &names)));
            }
        }
        let now = crate::workspace::now_ms();
        let evs: Vec<decisions::Event> = shown.iter().map(|i| decisions::Event { time: now, kind: "found".into(), id: i.id.clone(), by: member.into(), v: i.version() }).collect();
        decisions::log(&project, chat, &evs);

        // Chapters, agents' own decisions, proposals never taken up, and to-dos of the recaps.
        let rs: Vec<recaps::Recap> = recaps::index(&project).into_iter().filter(|r| r.summarized()).collect();
        let mut chapters: Vec<(String, String, u64)> = Vec::new();
        let mut where_: Vec<String> = Vec::new();
        let mut other: Vec<(String, String, u64)> = Vec::new();
        for r in &rs {
            let chat_name = if r.chat == chat { String::new() } else { format!(" in chat \"{}\"", names.get(&r.chat).map(String::as_str).unwrap_or("?")) };
            for c in &r.draft.chapters {
                chapters.push((c.title.clone(), c.desc.clone(), c.to));
                where_.push(format!("- #{}–#{}{chat_name} {}: {}", c.from, c.to, c.title, c.desc.chars().take(160).collect::<String>()));
                for m in c.marks.iter().filter(|m| m.kind != "decision") {
                    let label = match m.kind.as_str() {
                        "todo" => "to-do",
                        "agent_decision" => "an agent's decision, not confirmed by the human",
                        _ => "proposal, not agreed",
                    };
                    let why = if m.why.is_empty() { String::new() } else { format!(" — why: {}", m.why) };
                    let files = if m.files.is_empty() { String::new() } else { format!(" [files: {}]", m.files.join(", ")) };
                    other.push((format!("{}{why}{files}", m.text), format!("{label}\u{1}#{}{chat_name}", m.at), m.at));
                }
            }
        }
        out.push("\n== Chapters of the recaps".into());
        let hits: Vec<usize> = crate::memory::rank(query, &glossary, &chapters).into_iter().take(FOUND).collect();
        if hits.is_empty() {
            out.push("(none)".into());
        }
        out.extend(hits.into_iter().map(|n| where_[n].clone()));
        let found: Vec<String> = crate::memory::rank(query, &glossary, &other)
            .into_iter()
            .take(FOUND)
            .map(|n| {
                let (label, at) = other[n].1.split_once('\u{1}').unwrap_or(("", ""));
                format!("- {label}: {} ({at})", other[n].0)
            })
            .collect();
        if !found.is_empty() {
            out.push("\n== Agents' decisions, proposals and to-dos (not the human's rules)".into());
            out.extend(found);
        }

        // What agents learned: a decision wins over a note.
        let lessons: Vec<crate::memory::Lesson> = crate::memory::lessons(&project).into_iter().filter(|l| l.off.is_empty()).collect();
        let ldocs: Vec<(String, String, u64)> = lessons.iter().map(|l| (l.when.clone(), format!("{} {}", l.tried, l.worked), l.updated)).collect();
        let lhits: Vec<usize> = crate::memory::rank(query, &glossary, &ldocs).into_iter().take(FOUND).collect();
        if !lhits.is_empty() {
            out.push("\n== What agents learned (a decision above wins over these)".into());
            for n in lhits {
                let l = &lessons[n];
                let ev = l.evidence.iter().map(|e| format!("#{e}")).collect::<Vec<_>>().join(", ");
                out.push(format!("- {} When: {} → {}{}", l.label(), l.when, l.worked.chars().take(200).collect::<String>(), if ev.is_empty() { String::new() } else { format!(" ({ev})") }));
            }
        }
        out.push("\nRead the messages it points to before relying on the details.".into());
        out.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decisions::Judged;

    fn item(id: &str, when: u64, status: Status, by: Option<&str>) -> Item {
        Item { id: id.into(), at: when, recap: 1, chat: "c".into(), when, text: id.into(), status, by: by.map(str::to_string), why: String::new(), judged: Judged::Llm, chapter: String::new(), important: false, rewritten: None, partly: Vec::new(), pending: None, history: Vec::new(), offer: None, checked: String::new() }
    }

    /// On a copy of real recaps: TMPDIR=<dir holding recursiond-test-recaps/<project>> SEARCH_PROJECT=<project> SEARCH_CHAT=<chat> SEARCH_Q=<keywords>
    #[test]
    #[ignore]
    fn search_a_copy() {
        let v = |k: &str| std::env::var(k).unwrap();
        println!("{}", search(&v("SEARCH_PROJECT"), &v("SEARCH_CHAT"), "test", &v("SEARCH_Q")));
    }

    #[test]
    fn a_found_decision_is_shown_as_the_one_now_in_force_with_its_history() {
        let all = vec![item("1.1", 1, Status::Replaced, Some("1.2")), item("1.2", 2, Status::Replaced, Some("1.3")), item("1.3", 3, Status::InForce, None)];
        assert_eq!(current(&all[0], &all).id, "1.3");
        assert_eq!(history(&all[2], &all).iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), vec!["1.2", "1.1"]);
        let cycle = vec![item("a", 1, Status::Replaced, Some("b")), item("b", 2, Status::Replaced, Some("a"))];
        assert!(["a", "b"].contains(&current(&cycle[0], &cycle).id.as_str()), "a cycle ends");
    }
}
