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
        // The mistakes, to sort into kinds (大類 › 小類): the kinds in use, and what is in none yet.
        let kinds = memory::categories(project);
        let unsorted = events.iter().filter(|e| memory::is_mistake(&e.kind) && e.group.is_empty()).count();
        if lessons.is_empty() && bare.is_empty() && kinds.is_empty() && unsorted == 0 {
            return Ok(tr!("memory.tidy.nothing"));
        }
        let ls = lessons
            .iter()
            .map(|l| format!("{}{}: when: {} | tried: {} | worked: {} | evidence: {:?}", l.label(), if l.off.is_empty() { String::new() } else { format!(" (off: {})", l.off) }, l.when, l.tried, l.worked, l.evidence))
            .collect::<Vec<_>>()
            .join("\n");
        let es = events
            .iter()
            .map(|e| {
                let kind = if !memory::is_mistake(&e.kind) { String::new() } else if e.group.is_empty() { " [mistake, no kind yet]".into() } else { format!(" [{}]", memory::category_name(&e.group, &e.category)) };
                format!("E-{} {} @{} {}{kind}: {} → {}", e.id, crate::recaps::clock(e.at), e.alias, e.kind, e.text, e.outcome.chars().take(200).collect::<String>())
            })
            .collect::<Vec<_>>()
            .join("\n");
        let ks = if kinds.is_empty() { "(none yet)".to_string() } else { kinds.iter().map(|(g, c, n)| format!("{} ({n})", memory::category_name(g, c))).collect::<Vec<_>>().join("\n") };
        let prompt = format!(
            "You tidy a software project's memory for its AI agents. Answer with only a JSON object, nothing around it:
{{\"off\": [{{\"id\": \"L<n>\", \"why\": \"…\"}}], \"merge\": [{{\"keep\": \"L<n>\", \"drop\": [\"L<n>\"], \"when\": \"…\", \"tried\": \"…\", \"worked\": \"…\"}}], \"aliases\": [{{\"name\": \"…\", \"aliases\": [\"…\"]}}], \"kinds\": [{{\"group\": \"…\", \"category\": \"…\", \"from\": [\"大類 › 小類\"], \"events\": [\"E-…\"]}}]}}

- off: lessons (in use) that the events below show no longer hold, or that are wrong. Only with a reason the events or the lessons \
themselves give; none is fine.
- merge: lessons in use that say the same thing: keep one, rewritten to hold all of them (when, tried, worked), the others dropped. \
None is fine.
- aliases: for the terms listed last, the same thing's names in the other language (中文 ↔ English: 咒語 ↔ Spells, 辯論 ↔ Debate) \
and other ways people write it. Only names you are sure mean the same thing in this project; skip a term with none.
- kinds: the kinds of mistake, sorted again. Each mistake (events marked [..]) has a broad kind (group, 大類) and a close one \
(category, 小類), a few words each. Keep the groups few (about 8 at most) and broad, so counting them says what goes wrong most; a \
category is one mistake that can happen again. List a kind here to rename or merge kinds in use into it (`from`: their names as \
shown, 大類 › 小類) and to put mistakes with no kind yet in it (`events`: their E- ids). Every mistake marked \"no kind yet\" goes in \
one. Kinds in use that are fine as they are need not be listed.
Keep the language each lesson is written in; name kinds in the language most lessons are in.

Lessons:
{ls}

Latest events (newest first):
{es}

Kinds of mistake in use (times):
{ks}

Terms without other names:
{}",
            bare.join(", ")
        );
        let w = self.decisions_writer(chat).await?;
        let run = Mutex::new(Run::default());
        let live = |id: &str| lessons.iter().any(|l| l.label() == id && l.off.is_empty());
        let plan: Value = self
            .decisions_turn(&w, &prompt, &run, 2000, &|_| {}, |v| {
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
                let names: Vec<String> = kinds.iter().map(|(g, c, _)| memory::category_name(g, c)).collect();
                for k in v["kinds"].as_array().into_iter().flatten() {
                    if k["group"].as_str().unwrap_or("").trim().is_empty() {
                        return Err("kinds: each needs a group".into());
                    }
                    for f in k["from"].as_array().into_iter().flatten().filter_map(|f| f.as_str()) {
                        if !names.iter().any(|n| n == f.trim()) {
                            return Err(format!("kinds: {f} isn't a kind in use (name them as listed)"));
                        }
                    }
                    for e in k["events"].as_array().into_iter().flatten().filter_map(|e| e.as_str()) {
                        if !events.iter().any(|x| memory::is_mistake(&x.kind) && x.id == e.trim().trim_start_matches("E-")) {
                            return Err(format!("kinds: {e} isn't a mistake listed"));
                        }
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
        let strs = |v: &Value| v.as_array().into_iter().flatten().filter_map(|x| x.as_str().map(|s| s.trim().to_string())).collect::<Vec<_>>();
        let sorts: Vec<memory::Sort> = plan["kinds"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|k| memory::Sort { group: k["group"].as_str().unwrap_or("").trim().into(), category: k["category"].as_str().unwrap_or("").trim().into(), from: strs(&k["from"]), events: strs(&k["events"]) })
            .collect();
        if !sorts.is_empty() {
            let moved = memory::resort(project, &sorts)?;
            if moved > 0 {
                said.push(tr!("memory.tidy.kinds", n = moved, k = memory::categories(project).iter().map(|(g, _, _)| g.clone()).collect::<std::collections::BTreeSet<_>>().len()));
            }
        }
        Ok(if said.is_empty() { tr!("memory.tidy.same") } else { said.join("\n") })
    }
}
