//! Tidying a project's memory, only when the human asks (Knowledge › 整理記憶): a writer reads
//! its lessons against what happened, turns off the ones that no longer hold, folds near copies
//! together, and fills the 中英 table of its terms. What it changed is said back.

use super::decide::Run;
use super::Hub;
use crate::i18n::tr;
use crate::memory;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

/// At most this many of the latest events go to the writer.
const EVENTS_READ: usize = 200;
/// At most this many terms without other names are given to fill.
const TERMS_READ: usize = 200;

impl Hub {
    /// Tidies `project`'s memory with a writer of `chat`'s (any chat of it). Said as
    /// `memory_tidy` events: working, then done (with what changed) or failed.
    pub async fn memory_tidy(self: &Arc<Self>, project: &str, chat: &str) {
        self.emit(json!({ "t": "memory_tidy", "project": project, "state": "working" }));
        match self.memory_tidy_run(project, chat).await {
            Ok(report) => self.emit(json!({ "t": "memory_tidy", "project": project, "state": "done", "report": report })),
            Err(e) => self.emit(json!({ "t": "memory_tidy", "project": project, "state": "failed", "error": e })),
        }
        self.emit(json!({ "t": "memory_changed", "project": project }));
    }

    async fn memory_tidy_run(self: &Arc<Self>, project: &str, chat: &str) -> Result<String, String> {
        let lessons = memory::lessons(project);
        let events: Vec<memory::Event> = memory::events(project).into_iter().rev().take(EVENTS_READ).collect();
        let terms = memory::terms(project);
        let bare: Vec<&str> = terms.iter().filter(|t| t.aliases.is_empty()).map(|t| t.name.as_str()).take(TERMS_READ).collect();
        if lessons.is_empty() && bare.is_empty() {
            return Ok(tr!("memory.tidy.nothing"));
        }
        let ls = lessons
            .iter()
            .map(|l| format!("{}{}: when: {} | tried: {} | worked: {} | evidence: {:?}", l.label(), if l.off.is_empty() { String::new() } else { format!(" (off: {})", l.off) }, l.when, l.tried, l.worked, l.evidence))
            .collect::<Vec<_>>()
            .join("\n");
        let es = events.iter().map(|e| format!("{} @{} {}: {} → {}", crate::recaps::clock(e.at), e.alias, e.kind, e.text, e.outcome.chars().take(200).collect::<String>())).collect::<Vec<_>>().join("\n");
        let prompt = format!(
            "You tidy a software project's memory for its AI agents. Answer with only a JSON object, nothing around it:
{{\"off\": [{{\"id\": \"L<n>\", \"why\": \"…\"}}], \"merge\": [{{\"keep\": \"L<n>\", \"drop\": [\"L<n>\"], \"when\": \"…\", \"tried\": \"…\", \"worked\": \"…\"}}], \"aliases\": [{{\"name\": \"…\", \"aliases\": [\"…\"]}}]}}

- off: lessons (in use) that the events below show no longer hold, or that are wrong. Only with a reason the events or the lessons \
themselves give; none is fine.
- merge: lessons in use that say the same thing: keep one, rewritten to hold all of them (when, tried, worked), the others dropped. \
None is fine.
- aliases: for the terms listed last, the same thing's names in the other language (中文 ↔ English: 咒語 ↔ Spells, 辯論 ↔ Debate) \
and other ways people write it. Only names you are sure mean the same thing in this project; skip a term with none.
Keep the language each lesson is written in.

Lessons:
{ls}

Latest events (newest first):
{es}

Terms without other names:
{}",
            bare.join(", ")
        );
        let w = self.decisions_writer(chat).await?;
        let run = Mutex::new(Run::default());
        let live = |id: &str| lessons.iter().any(|l| l.label() == id && l.off.is_empty());
        let plan: Value = self
            .decisions_turn(&w, &prompt, &run, 800, &|_| {}, |v| {
                for o in v["off"].as_array().into_iter().flatten() {
                    let id = o["id"].as_str().unwrap_or("");
                    if !live(id) {
                        return Err(format!("off: {id} isn't a lesson in use"));
                    }
                    if o["why"].as_str().unwrap_or("").trim().is_empty() {
                        return Err(format!("off: say why for {id}"));
                    }
                }
                for m in v["merge"].as_array().into_iter().flatten() {
                    let keep = m["keep"].as_str().unwrap_or("");
                    let drop: Vec<&str> = m["drop"].as_array().into_iter().flatten().filter_map(|d| d.as_str()).collect();
                    if !live(keep) || drop.is_empty() || drop.iter().any(|d| !live(d) || *d == keep) {
                        return Err(format!("merge: keep {keep} and drop {drop:?} must be other lessons in use"));
                    }
                    if ["when", "tried", "worked"].iter().any(|k| m[*k].as_str().unwrap_or("").trim().is_empty()) {
                        return Err(format!("merge into {keep}: give when, tried and worked"));
                    }
                }
                Ok(v.clone())
            })
            .await?;
        let mut said = Vec::new();
        let (off, merge) = (plan["off"].as_array().cloned().unwrap_or_default(), plan["merge"].as_array().cloned().unwrap_or_default());
        if !off.is_empty() || !merge.is_empty() {
            let now = crate::workspace::now_ms();
            memory::with_lessons(project, |all| {
                for o in &off {
                    if let Some(l) = memory::find(all, o["id"].as_str().unwrap_or("")) {
                        l.off = format!("{} ({})", o["why"].as_str().unwrap_or("").trim(), tr!("memory.tidy.by"));
                        l.updated = now;
                        said.push(tr!("memory.tidy.off", id = l.label(), why = o["why"].as_str().unwrap_or("").trim()));
                    }
                }
                for m in &merge {
                    let keep = m["keep"].as_str().unwrap_or("").to_string();
                    let drop: Vec<String> = m["drop"].as_array().into_iter().flatten().filter_map(|d| d.as_str().map(String::from)).collect();
                    let mut ev: Vec<u64> = Vec::new();
                    for d in &drop {
                        if let Some(l) = memory::find(all, d) {
                            ev.extend(l.evidence.iter().copied());
                            l.off = tr!("memory.tidy.mergedInto", id = keep);
                            l.updated = now;
                        }
                    }
                    if let Some(l) = memory::find(all, &keep) {
                        l.when = m["when"].as_str().unwrap_or("").trim().into();
                        l.tried = m["tried"].as_str().unwrap_or("").trim().into();
                        l.worked = m["worked"].as_str().unwrap_or("").trim().into();
                        for n in ev {
                            if !l.evidence.contains(&n) {
                                l.evidence.push(n);
                            }
                        }
                        l.updated = now;
                    }
                    said.push(tr!("memory.tidy.merged", ids = drop.join(", "), id = keep));
                }
                Ok(())
            })?;
        }
        // The 中英 table: only for terms the project has, added to what it says.
        let mut table = memory::aliases(project);
        let mut filled = 0;
        for a in plan["aliases"].as_array().into_iter().flatten() {
            let name = a["name"].as_str().unwrap_or("").trim();
            let Some(t) = terms.iter().find(|t| t.name.eq_ignore_ascii_case(name)) else { continue };
            let more: Vec<String> = a["aliases"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect();
            if more.is_empty() {
                continue;
            }
            let row = match table.iter_mut().position(|r| r.name.eq_ignore_ascii_case(&t.name)) {
                Some(i) => &mut table[i],
                None => {
                    table.push(crate::recaps::Term { name: t.name.clone(), desc: String::new(), aliases: vec![], sources: vec![] });
                    table.last_mut().unwrap()
                }
            };
            let before = row.aliases.len();
            super::recap::add_aliases(row, more);
            if row.aliases.len() > before {
                filled += 1;
            }
        }
        if filled > 0 {
            memory::set_aliases(project, &table)?;
            said.push(tr!("memory.tidy.aliases", n = filled));
        }
        Ok(if said.is_empty() { tr!("memory.tidy.same") } else { said.join("\n") })
    }
}
