//! Putting a stretch of a chat away as a recap (#55): the chat side of recaps.rs. The human picks
//! where it ends, an agent writes the draft (`recap_write`), the human looks it over, and then the
//! messages leave the chat for good. Agents keep what they remember; each is told once, at its next
//! turn, what was put away and where to read it.

use super::threads::Start;
use super::{Hub, MemberStatus};
use crate::recaps::{self, Draft, RecapRef};
use crate::workspace::{now_ms, AgentKind, Body};
use crate::tr;
use serde_json::{json, Value};
use std::sync::Arc;

/// Tries a writer gets to hand in a draft that fits, told what to fix after each.
const WRITE_TRIES: usize = 3;
/// The model a Claude writer runs on, whatever the agent's own: the draft is a read and a summary.
/// Settings can pick another (`set_writer_model`).
const WRITER_MODEL: &str = "sonnet";
static WRITER: std::sync::RwLock<Option<String>> = std::sync::RwLock::new(None);
/// A model a writer may be set to run on: one the CLI offers ("opus", "claude-opus-5-5[1m]"), nothing that could
/// pass for an option.
pub fn writer_model_ok(m: &str) -> bool {
    !m.is_empty() && m.len() <= 80 && !m.starts_with('-') && m.chars().all(|c| c.is_ascii_alphanumeric() || "-._[]".contains(c))
}

/// The human's pick of the writer's model (`None`: WRITER_MODEL).
pub fn set_writer_model(model: Option<&str>) {
    *WRITER.write().unwrap() = model.filter(|m| writer_model_ok(m)).map(str::to_string);
}

/// A model as shown while it writes: its family ("Sonnet"), else as named.
fn model_name(id: &str) -> String {
    ["opus", "sonnet", "haiku", "fable"].iter().find(|f| id.contains(*f)).map(|f| f[..1].to_uppercase() + &f[1..]).unwrap_or_else(|| id.to_string())
}
fn writer_model() -> String {
    WRITER.read().unwrap().clone().unwrap_or_else(|| WRITER_MODEL.into())
}
/// The most of one message the writer is handed; the rest is cut.
const SAID_MAX: usize = 800;
/// The most of one side-thread message the writer is handed.
const THREAD_SAID: usize = 1000;
/// At most this many of the project's glossary names are shown to the writer to reuse.
const KNOWN_MAX: usize = 200;

use crate::recaps::Making as Pending;

/// Longest a writer may take over one try before it is stopped.
const WRITE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(600);

/// A writer's failure as the human should read it: the usual causes said plainly, the rest as is.
fn writer_error(e: &str) -> String {
    let l = e.to_lowercase();
    if l.contains("429") || l.contains("rate limit") || l.contains("usage limit") || l.contains("limit reached") {
        tr!("recap.err.limited")
    } else if l.contains("prompt is too long") || l.contains("too long") || l.contains("context length") || l.contains("context window") {
        tr!("recap.err.tooLong")
    } else if l.contains("401") || l.contains("authentication") || l.contains("not logged in") || l.contains("/login") {
        tr!("recap.err.login")
    } else {
        e.to_string()
    }
}

impl Hub {
    /// The summary being written in a chat, kept with the chat (a draft costs minutes and money: it
    /// must outlive a restart of the daemon).
    pub(super) fn making<R>(&self, panel: &str, f: impl FnOnce(&mut Option<Pending>) -> R) -> R {
        let (r, changed) = self.with_ws(panel, |ws| {
            let before = ws.recap_making.clone();
            let r = f(&mut ws.recap_making);
            (r, before != ws.recap_making)
        });
        if changed {
            self.mark_dirty(panel);
        }
        r
    }

    /// Whether everyone is idle and nothing waits: a recap can't take messages still in play.
    fn recap_quiet(&self, panel: &str) -> Result<(), String> {
        let busy: Vec<String> = self.with_ws(panel, |ws| ws.members.iter().filter(|m| m.status != MemberStatus::Idle).map(|m| format!("@{}", m.alias)).collect());
        if !busy.is_empty() {
            return Err(tr!("recap.err.busy", who = busy.join(" ")));
        }
        if self.rt(panel, |r| !r.busy.is_empty() || !r.queue.is_empty()) {
            return Err(tr!("recap.err.queued"));
        }
        Ok(())
    }

    /// The chat's recap `id`, as the chat keeps it.
    fn recap_ref(&self, panel: &str, id: u64) -> Result<RecapRef, String> {
        self.with_ws(panel, |ws| ws.recaps.iter().find(|r| r.id == id && !r.deleted).cloned()).ok_or_else(|| tr!("recap.err.gone"))
    }

    /// Put the chat away up to message `upto` (everything so far without one), at once: its
    /// messages go to a recap with no summary yet, and leave the chat. With `compact`, every
    /// agent then compacts its own conversation too.
    pub async fn recap_clear(self: &Arc<Self>, panel: &str, project: &str, label: &str, upto: Option<u64>, summarize: bool, compact: bool, cwd: String) -> Result<RecapRef, String> {
        self.recap_quiet(panel)?;
        if self.making(panel, |p| p.is_some()) {
            return Err(tr!("recap.err.summing"));
        }
        let (from, to, msgs, threads, names) = self.with_ws(panel, |ws| {
            let after = ws.recaps.last().map(|r| r.to + 1).unwrap_or(0);
            let to = upto.or_else(|| ws.messages.iter().rev().find(|m| !m.streaming).map(|m| m.seq));
            let msgs: Vec<_> = ws.messages.iter().filter(|m| m.seq >= after && to.is_some_and(|t| m.seq <= t)).cloned().collect();
            let threads: Vec<_> = ws.threads.iter().filter(|t| msgs.iter().any(|m| m.id == t.msg)).cloned().collect();
            (msgs.first().map(|m| m.seq), to, msgs, threads, ws.names())
        });
        let (Some(from), Some(to)) = (from, to) else { return Err(tr!("recap.err.where")) };
        if msgs.iter().any(|m| m.streaming) || !msgs.iter().any(|m| m.seq == to) {
            return Err(tr!("recap.err.where"));
        }
        let id = recaps::index(project).iter().map(|r| r.id).max().unwrap_or(0).max(self.with_ws(panel, |ws| ws.recaps.iter().map(|r| r.id).max().unwrap_or(0))) + 1;
        let recap = recaps::made(id, project, panel, label, from, to, &msgs);
        // Files, then out of the chat (saved right away), then the index: a restart in between
        // finds the recap in the chat and writes its index line then (recaps::settle).
        recaps::store(&recap, &msgs, &threads, &names)?;
        let r = RecapRef { id, project: project.into(), from, to, title: String::new(), deleted: false };
        self.with_ws(panel, |ws| {
            ws.messages.retain(|m| m.seq > to);
            ws.recaps.push(r.clone());
            ws.save(panel);
        });
        recaps::append(&recap)?;
        self.emit(self.snapshot(panel));
        self.emit(json!({ "t": "recap_changed", "panel": panel }));
        // Put away and summed up in one go: the writer starts on it now, while the agents compact.
        if summarize {
            if let Err(e) = self.recap_summarize(panel, id, None, cwd.clone()) {
                tracing::warn!(panel, error = e, "summarize after recap");
            }
        }
        if compact {
            let ids: Vec<String> = self.with_ws(panel, |ws| ws.members.iter().filter(|m| m.cli_session_id.is_some()).map(|m| m.id.clone()).collect());
            for m in ids {
                if let Err(e) = self.compact(panel, &m, cwd.clone()).await {
                    tracing::warn!(panel, member = m, error = e, "compact after recap");
                }
            }
        }
        Ok(r)
    }

    /// The summary being written, if any: its recap's range and who writes it.
    pub fn recap_pending(&self, panel: &str) -> Option<(u64, u64, Option<String>)> {
        self.making(panel, |p| p.as_ref().map(|p| (p.from, p.to, p.writer.clone())))
    }

    /// A draft for the summary being written (the writer's answer, or `recap_write`): checked,
    /// kept, shown to the human.
    pub fn recap_draft(&self, panel: &str, by: &str, draft: Draft) -> Result<(), String> {
        let p = self.making(panel, |p| p.clone()).ok_or_else(|| tr!("recap.err.none"))?;
        recaps::validate(&draft, panel, p.from, p.to)?;
        let r = self.recap_ref(panel, p.id)?;
        self.recap_sources_say(panel, &r, &draft)?;
        self.making(panel, |p| {
            if let Some(p) = p.as_mut() {
                p.draft = Some(draft.clone());
                p.error = None;
            }
        });
        let alias = self.alias_of(panel, by).unwrap_or_default();
        self.emit(json!({ "t": "recap_draft", "panel": panel, "id": p.id, "from": p.from, "to": p.to, "by": alias, "draft": draft }));
        Ok(())
    }

    /// Each glossary name is in the messages given as its sources (as written, any case): a
    /// source that doesn't mention it was made up. All that don't, in one error.
    fn recap_sources_say(&self, panel: &str, r: &RecapRef, draft: &Draft) -> Result<(), String> {
        let bad = self.recap_unsaid(panel, r, draft);
        if bad.is_empty() {
            return Ok(());
        }
        let list: Vec<String> = bad.iter().take(12).map(|(t, src)| format!("\"{t}\" is not in {src}")).collect();
        Err(format!(
            "these glossary sources don't contain the name as written: {}{}. Name each term with the exact words the messages use, and give only messages that contain them",
            list.join("; "),
            if bad.len() > 12 { format!(" (and {} more)", bad.len() - 12) } else { String::new() }
        ))
    }

    /// (term, source) pairs whose message (in the recap's file) doesn't contain the term's name.
    fn recap_unsaid(&self, panel: &str, r: &RecapRef, draft: &Draft) -> Vec<(String, String)> {
        let msgs = recaps::messages(&r.project, r.id).unwrap_or_default();
        self.with_ws(panel, |ws| {
            let mut bad = Vec::new();
            for t in &draft.glossary {
                let name = t.name.to_lowercase();
                for src in &t.sources {
                    let seq = src.rsplit(':').next().and_then(|n| n.parse::<u64>().ok());
                    // The writer cites a side thread by the message it is about: what was said there counts too.
                    let says = seq.and_then(|n| msgs.iter().find(|m| m.seq == n)).is_some_and(|m| {
                        let own = match &m.body {
                            Body::Text { text } => text.to_lowercase().contains(&name),
                            Body::Tool { summary, .. } => summary.to_lowercase().contains(&name),
                            Body::Doc { title, .. } => title.to_lowercase().contains(&name),
                            _ => false,
                        };
                        own || ws.threads.iter().filter(|t| t.msg == m.id).any(|t| t.quote.to_lowercase().contains(&name) || t.messages.iter().any(|x| x.text.to_lowercase().contains(&name)))
                    });
                    if !says {
                        bad.push((t.name.clone(), src.clone()));
                    }
                }
            }
            bad
        })
    }

    /// The draft without the sources that don't name their term, and without terms left with none.
    fn recap_drop_unsaid(&self, panel: &str, r: &RecapRef, mut draft: Draft) -> Draft {
        let bad = self.recap_unsaid(panel, r, &draft);
        for t in &mut draft.glossary {
            t.sources.retain(|s| !bad.iter().any(|(n, b)| n == &t.name && b == s));
        }
        draft.glossary.retain(|t| !t.sources.is_empty());
        draft
    }

    /// Have recap `id` summed up: an agent (a Claude one first, on WRITER_MODEL) reads its messages
    /// in a new conversation and answers with the draft as JSON, told what to fix until it fits.
    /// Written in the background; the human looks the draft over and saves it (`recap_save`).
    pub fn recap_summarize(self: &Arc<Self>, panel: &str, id: u64, writer: Option<String>, cwd: String) -> Result<(), String> {
        let r = self.recap_ref(panel, id)?;
        if self.making(panel, |p| p.is_some()) {
            return Err(tr!("recap.err.summing"));
        }
        let writer = writer
            .filter(|w| self.with_ws(panel, |ws| ws.members.iter().any(|m| m.id == *w)))
            .or_else(|| self.with_ws(panel, |ws| ws.members.iter().max_by_key(|m| m.kind == AgentKind::Claude).map(|m| m.id.clone())))
            .ok_or_else(|| tr!("recap.err.noWriter"))?;
        let since = now_ms();
        self.making(panel, |p| *p = Some(Pending { id, from: r.from, to: r.to, project: r.project.clone(), writer: Some(writer.clone()), since, ..Default::default() }));
        self.emit(json!({ "t": "recap_pending", "panel": panel, "id": id, "from": r.from, "to": r.to, "writer": writer, "since": since }));
        let hub = self.clone();
        let p = panel.to_string();
        let task = tokio::spawn(async move {
            if let Err(e) = hub.recap_write_draft(&p, &r, &cwd).await {
                let e = writer_error(&e);
                hub.making(&p, |m| {
                    if let Some(m) = m.as_mut() {
                        m.error = Some(e.clone());
                    }
                });
                hub.emit(json!({ "t": "recap_error", "panel": p, "id": id, "error": e }));
            }
        });
        // Cancelling stops the writer (its process goes with the task), not just its answer.
        if let Some(old) = self.rt(panel, |rt| rt.recap_task.replace(task.abort_handle())) {
            old.abort();
        }
        Ok(())
    }

    async fn recap_write_draft(self: &Arc<Self>, panel: &str, r: &RecapRef, cwd: &str) -> Result<(), String> {
        let (from, to) = (r.from, r.to);
        let writer = self.recap_pending(panel).and_then(|(_, _, w)| w);
        let mut m = writer.and_then(|w| self.with_ws(panel, |ws| ws.members.iter().find(|m| m.id == w).cloned())).ok_or_else(|| tr!("recap.err.noWriter"))?;
        if m.kind == AgentKind::Claude {
            m.model = Some(writer_model());
        }
        // Shown while it writes: Sonnet, Opus, Haiku, or a Codex writer's own.
        let model = match m.kind {
            AgentKind::Claude => model_name(&writer_model()),
            AgentKind::Codex => m.model.clone().unwrap_or_else(|| "Codex".into()),
        };
        let msgs = recaps::messages(&r.project, r.id)?;
        let transcript = self.with_ws(panel, |ws| {
            let names = ws.names();
            // Side threads go in under the message they are about: what was said there is part of the stretch.
            let thread = |x: &crate::workspace::Message| {
                ws.threads.iter().filter(|t| t.msg == x.id && !t.messages.is_empty()).map(|t| {
                    let said = t.messages.iter().filter(|m| m.from != "system").map(|m| {
                        let who = if m.from == "you" { "human".to_string() } else { format!("@{}", names.get(&m.from).cloned().unwrap_or_default()) };
                        format!("    {who}: {}", m.text.chars().take(THREAD_SAID).collect::<String>())
                    });
                    format!("  [side thread #{} on \"{}\"]\n{}", t.num, t.quote.chars().take(200).collect::<String>(), said.collect::<Vec<_>>().join("\n"))
                }).collect::<Vec<_>>()
            };
            msgs.iter().filter(|x| !x.streaming).flat_map(|x| said(x, &names).into_iter().chain(thread(x))).collect::<Vec<_>>().join("\n")
        });
        let mut known = recaps::known_terms(&r.project);
        known.truncate(KNOWN_MAX);
        let mut ask = write_prompt(panel, from, to, &known, &transcript);
        let env = self.env().await;
        let dir = if std::path::Path::new(cwd).is_dir() { cwd.to_string() } else { dirs::home_dir().unwrap_or_default().to_string_lossy().to_string() };
        let mut fork: Option<String> = None;
        let mut last = String::new();
        for tryn in 1..=WRITE_TRIES {
            self.making(panel, |p| {
                if let Some(p) = p.as_mut().filter(|p| p.id == r.id) {
                    p.tries = tryn as u32;
                }
            });
            self.making(panel, |p| {
                if let Some(p) = p.as_mut().filter(|p| p.id == r.id) {
                    p.model = Some(model.clone());
                }
            });
            self.emit(json!({ "t": "recap_writing", "panel": panel, "id": r.id, "by": m.alias, "try": tryn, "model": model }));
            // How far the answer has come, a few times a second at most.
            let said = std::sync::Mutex::new(std::time::Instant::now() - std::time::Duration::from_secs(1));
            let progress = |n: usize| {
                let mut at = said.lock().unwrap();
                if at.elapsed() >= std::time::Duration::from_millis(300) {
                    *at = std::time::Instant::now();
                    self.emit(json!({ "t": "recap_progress", "panel": panel, "id": r.id, "chars": n }));
                }
            };
            // A new conversation, not a fork of the writer's: its own memory would be read again at full price.
            let start = fork.as_deref().map_or(Start::Fresh, Start::Resume);
            let turn = async {
                match m.kind {
                    AgentKind::Claude => super::threads::claude_turn(&env, &self.accounts, &m, start, &dir, &ask, Some(&progress)).await,
                    AgentKind::Codex => super::threads::codex_turn(&env, &self.accounts, &m, start, &dir, &ask).await,
                }
            };
            let (text, sid) = tokio::time::timeout(WRITE_TIMEOUT, turn).await.map_err(|_| tr!("recap.err.timeout", min = WRITE_TIMEOUT.as_secs() / 60))??;
            fork = Some(sid);
            // Cancelled meanwhile.
            if self.making(panel, |p| p.as_ref().map(|p| p.id)) != Some(r.id) {
                return Ok(());
            }
            last = match parse_draft(&text) {
                Err(e) => format!("That was not the JSON object asked for ({e})."),
                Ok(mut d) => {
                    // What can be set right without asking again is: chapters with a gap or an
                    // overlap between them, a mark filed under the wrong chapter, and glossary
                    // sources that don't name their term (a try costs a minute and a re-read).
                    recaps::settle_chapters(&mut d, from, to);
                    recaps::settle_marks(&mut d);
                    let d = self.recap_drop_unsaid(panel, r, d);
                    match self.recap_draft(panel, &m.id, d) {
                        Ok(()) => {
                            tracing::info!(panel, attempt = tryn, "recap draft accepted");
                            return Ok(());
                        }
                        Err(e) => format!("The draft doesn't fit: {e}."),
                    }
                }
            };
            tracing::info!(panel, attempt = tryn, why = last, "recap draft sent back");
            ask = format!("{last} Fix it and answer again with the whole JSON object only.");
        }
        Err(tr!("recap.err.draft", why = last))
    }

    /// A screen opening the chat (again): what it should show of the summary being written, which
    /// it may have missed while it was away.
    pub fn recap_resend(&self, panel: &str) {
        let Some(p) = self.making(panel, |p| p.clone()) else {
            self.emit(json!({ "t": "recap_pending", "panel": panel, "id": null, "from": null, "to": null }));
            return;
        };
        self.emit(json!({ "t": "recap_pending", "panel": panel, "id": p.id, "from": p.from, "to": p.to, "writer": p.writer, "since": p.since }));
        let by = p.writer.as_deref().and_then(|w| self.alias_of(panel, w)).unwrap_or_default();
        if let Some(d) = &p.draft {
            self.emit(json!({ "t": "recap_draft", "panel": panel, "id": p.id, "from": p.from, "to": p.to, "by": by, "draft": d }));
        } else if let Some(e) = &p.error {
            self.emit(json!({ "t": "recap_error", "panel": panel, "id": p.id, "error": e }));
        } else if p.tries > 0 {
            self.emit(json!({ "t": "recap_writing", "panel": panel, "id": p.id, "by": by, "try": p.tries, "model": p.model }));
        }
    }

    /// Stop the summary being written (its writer too) and drop its draft.
    pub fn recap_cancel(&self, panel: &str) {
        if let Some(task) = self.rt(panel, |r| r.recap_task.take()) {
            task.abort();
        }
        if self.making(panel, |p| p.take()).is_some() {
            self.emit(json!({ "t": "recap_pending", "panel": panel, "id": null, "from": null, "to": null }));
        }
    }

    /// Save the human's final draft as recap `id`'s summary (replacing any it had).
    pub fn recap_save(&self, panel: &str, id: u64, draft: Draft) -> Result<(), String> {
        let r = self.recap_ref(panel, id)?;
        recaps::validate(&draft, panel, r.from, r.to)?;
        let by = self.making(panel, |p| p.as_ref().filter(|p| p.id == id).and_then(|p| p.writer.clone())).and_then(|w| self.alias_of(panel, &w)).unwrap_or_default();
        let saved = recaps::update(&r.project, id, |x| {
            x.draft = draft.clone();
            x.by = by;
        })?;
        let msgs = recaps::messages(&r.project, id)?;
        let (threads, names) = self.with_ws(panel, |ws| (ws.threads.iter().filter(|t| msgs.iter().any(|m| m.id == t.msg)).cloned().collect::<Vec<_>>(), ws.names()));
        recaps::write_md(&saved, &msgs, &threads, &names)?;
        self.with_ws(panel, |ws| {
            if let Some(x) = ws.recaps.iter_mut().find(|x| x.id == id) {
                x.title = draft.title.clone();
            }
        });
        self.making(panel, |p| {
            if p.as_ref().is_some_and(|p| p.id == id) {
                *p = None;
            }
        });
        self.mark_dirty(panel);
        self.emit(self.snapshot(panel));
        self.emit(json!({ "t": "recap_pending", "panel": panel, "id": null, "from": null, "to": null }));
        self.emit(json!({ "t": "recap_changed", "panel": panel }));
        Ok(())
    }

    /// Take recap `id` off the list (`hidden`), or put it back: its messages stay readable.
    pub fn recap_hide(&self, panel: &str, id: u64, hidden: bool) -> Result<(), String> {
        let r = self.recap_ref(panel, id)?;
        recaps::update(&r.project, id, |x| x.hidden = hidden)?;
        self.emit(json!({ "t": "recap_changed", "panel": panel }));
        Ok(())
    }

    /// Delete recap `id` for good, messages and all. The chat keeps a mark of it, so that links
    /// into it and `chat_read` say it was deleted.
    pub fn recap_delete(&self, panel: &str, id: u64) -> Result<(), String> {
        let r = self.recap_ref(panel, id)?;
        if self.making(panel, |p| p.as_ref().is_some_and(|p| p.id == id)) {
            self.recap_cancel(panel);
        }
        recaps::remove(&r.project, id)?;
        self.with_ws(panel, |ws| {
            if let Some(x) = ws.recaps.iter_mut().find(|x| x.id == id) {
                x.deleted = true;
            }
        });
        self.mark_dirty(panel);
        self.emit(self.snapshot(panel));
        self.emit(json!({ "t": "recap_changed", "panel": panel }));
        Ok(())
    }

    /// Put recap `id` back into the chat, messages and all, and drop the card. Only the latest one
    /// still kept: the chat goes on from it, so restoring an earlier one would leave a hole.
    pub fn recap_restore(&self, panel: &str, id: u64) -> Result<(), String> {
        let r = self.recap_ref(panel, id)?;
        if self.with_ws(panel, |ws| ws.recaps.iter().rev().find(|x| !x.deleted).map(|x| x.id)) != Some(id) {
            return Err(tr!("recap.err.notLast"));
        }
        if self.making(panel, |p| p.as_ref().is_some_and(|p| p.id == id)) {
            return Err(tr!("recap.err.summing"));
        }
        let msgs = recaps::messages(&r.project, id)?;
        self.with_ws(panel, |ws| {
            let have: std::collections::HashSet<u64> = ws.messages.iter().map(|m| m.seq).collect();
            ws.messages.extend(msgs.iter().filter(|m| !have.contains(&m.seq)).cloned());
            ws.messages.sort_by_key(|m| m.seq);
            ws.recaps.retain(|x| x.id != id);
            ws.save(panel);
        });
        recaps::remove(&r.project, id)?;
        self.emit(self.snapshot(panel));
        self.emit(json!({ "t": "recap_changed", "panel": panel }));
        Ok(())
    }

    /// The `recap_write` MCP tool: an agent hands in (or rewrites) the draft of the summary being written.
    pub fn recap_tool(&self, panel: &str, member: &str, args: &Value) -> Result<String, String> {
        let (from, to, _) = self.recap_pending(panel).ok_or_else(|| tr!("recap.err.none"))?;
        let draft: Draft = serde_json::from_value(args.clone()).map_err(|e| format!("not a draft: {e}"))?;
        self.recap_draft(panel, member, draft)?;
        Ok(format!("Draft for #{from}–#{to} handed in; the human looks it over before it is saved."))
    }

    /// What an agent hasn't been told yet about recaps of this chat, for the top of its next turn,
    /// and the last recap's id (to mark it told once the turn is delivered).
    pub(super) fn recap_news(&self, panel: &str, member: &str) -> Option<(String, u64)> {
        let (refs, told) = self.with_ws(panel, |ws| (ws.recaps.clone(), ws.recaps_told.get(member).copied().unwrap_or(0)));
        let new: Vec<&RecapRef> = refs.iter().filter(|r| r.id > told && !r.deleted).collect();
        let last = new.last()?.id;
        let mut text = String::new();
        for r in new {
            text.push_str(&format!(
                "[Recursion] Messages #{}–#{} of this chat were put away as recap {}: they are no longer in the chat and the human no longer sees them there. What you remember of them still holds. Read them with chat_read (their numbers work as before), or the file {}.\n",
                r.from,
                r.to,
                r.id,
                recaps::dir(&r.project).join(format!("{}.md", r.id)).display()
            ));
            let Some(full) = recaps::index(&r.project).into_iter().find(|x| x.id == r.id).filter(|x| x.summarized()) else { continue };
            text.push_str(&format!("\"{}\": {}\nChapters:\n", full.draft.title, full.draft.summary));
            for c in &full.draft.chapters {
                let marks: Vec<String> = c.marks.iter().map(|m| format!("[{}] {} (#{})", m.kind, m.text, m.at)).collect();
                let marks = if marks.is_empty() { String::new() } else { format!(" — {}", marks.join("; ")) };
                text.push_str(&format!("- #{}–#{} {}: {}{marks}\n", c.from, c.to, c.title, c.desc));
            }
            if !full.draft.glossary.is_empty() {
                let terms: Vec<String> = full.draft.glossary.iter().map(|t| format!("{} ({})", t.name, t.desc)).collect();
                text.push_str(&format!("Glossary: {}\n", terms.join("; ")));
            }
        }
        Some((text, last))
    }

    /// Messages of this chat put away in its recaps, for `chat_read`: those that may fall in
    /// `from`–`to` (all of them with no range).
    pub(super) fn recap_messages(&self, panel: &str, range: Option<(u64, u64)>) -> Vec<crate::workspace::Message> {
        let refs = self.with_ws(panel, |ws| ws.recaps.clone());
        let mut out = Vec::new();
        for r in refs.iter().filter(|r| !r.deleted && range.is_none_or(|(a, b)| r.to >= a && r.from <= b)) {
            match recaps::messages(&r.project, r.id) {
                Ok(msgs) => out.extend(msgs.iter().cloned()),
                Err(e) => tracing::warn!(panel, recap = r.id, error = e, "recap unreadable"),
            }
        }
        out
    }
}

/// The `recap_write` MCP tool.
pub fn tools() -> Value {
    json!([{
        "name": "recap_write",
        "description": "Hand in the draft of the recap being made of this chat (only while the human is making one): the same JSON \
the human's request describes. It is checked (chapters end to end over the range, summary at most 100 characters, every glossary \
source a message that names it); the error says what to fix.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "title": { "type": "string" },
                "summary": { "type": "string", "description": "At most 100 characters" },
                "chapters": { "type": "array", "items": { "type": "object" }, "description": "{title, desc, from, to, marks: [{kind: decision|todo, text, at}]}, end to end" },
                "glossary": { "type": "array", "items": { "type": "object" }, "description": "{name, desc, sources: [\"<chat>:<seq>\"]}" }
            },
            "required": ["title", "summary", "chapters"]
        }
    }])
}

/// What the writer is asked: the rules, the names to reuse, and the messages.
fn write_prompt(chat: &str, from: u64, to: u64, known: &[String], transcript: &str) -> String {
    let known = if known.is_empty() { String::new() } else { format!("\nNames this project already uses (reuse them when you mean the same thing): {}\n", known.join(", ")) };
    format!(
        "The human is putting messages #{from}–#{to} of this chat away as a recap: they leave the chat, and what you write here is what \
stays of them, for the human and the agents to find their way back. The messages are below.

Answer with only a JSON object, nothing around it:
{{\"title\": \"…\", \"summary\": \"…\", \"chapters\": [{{\"title\": \"…\", \"desc\": \"…\", \"from\": N, \"to\": N, \"marks\": [{{\"kind\": \"decision\", \"text\": \"…\", \"at\": N}}]}}], \"glossary\": [{{\"name\": \"…\", \"desc\": \"…\", \"sources\": [\"{chat}:N\"]}}]}}

Rules:
- Write in the language the human writes in.
- title: a few words for the whole stretch.
- summary: at most {max} characters: what happened and what came of it.
- chapters: 1–{chapters}, in order and end to end: the first starts at #{from}, each starts right after the one before ends, the last ends \
at #{to}. One chapter per thing that happened, so the human can find each again: a long stretch with many topics wants many \
chapters (a few hundred messages often hold 10 or more); merge small ones rather than go over {chapters}. desc: one or two sentences.
- marks: only what was decided (\"decision\") and what was left to do (\"todo\"), each at the message where it was decided or asked \
for, inside its chapter. None is fine.
- glossary: every name worth finding later (a long stretch usually has 10–30): ideas, features, parts of the code, tools and designs talked over, first; issue numbers and \
versions only when much turned on them. desc: one line; sources: messages that name it, as \"{chat}:N\". Use the exact words the messages use as the name (not a translation, not a phrase of your own): each \
source is checked to contain the name as you write it.
{known}
The messages (#N author: text; long ones cut, tool calls left out, so numbers skip; an indented [side thread #n] under a message is a side discussion of it, \
part of that message: cite the message's own number for it):
{transcript}",
        max = recaps::SUMMARY_MAX,
        chapters = recaps::CHAPTERS_MAX,
    )
}

/// A message as the writer reads it: who said what, cut at SAID_MAX; tool calls, permission asks
/// and the like left out, the words carry what happened.
fn said(m: &crate::workspace::Message, names: &std::collections::HashMap<String, String>) -> Option<String> {
    use crate::workspace::Body;
    let who = if m.from == "you" { "human".to_string() } else { format!("@{}", names.get(&m.from).cloned().unwrap_or_else(|| "agent".into())) };
    match &m.body {
        Body::Text { text } => {
            let n = text.chars().count();
            let text = if n > SAID_MAX { format!("{}… ({} more)", text.chars().take(SAID_MAX).collect::<String>(), n - SAID_MAX) } else { text.clone() };
            Some(format!("#{} {who}: {text}", m.seq))
        }
        Body::Doc { title, .. } => Some(format!("#{} {who} [document] \"{title}\"", m.seq)),
        _ => None,
    }
}

/// The JSON object in the writer's answer (it may come in a code block).
fn parse_draft(text: &str) -> Result<Draft, String> {
    let (a, b) = (text.find('{').ok_or("no JSON object")?, text.rfind('}').ok_or("no JSON object")?);
    serde_json::from_str(&text[a..=b]).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::msg;
    use crate::recaps::{Chapter, Mark, Term};
    use crate::workspace::{Body, Member};
    use serde_json::Value;

    fn chat(hub: &Hub, panel: &str, n: u64) {
        let member: Member = serde_json::from_value(json!({"id":"a","alias":"claude","kind":"claude"})).unwrap();
        hub.with_ws(panel, |ws| ws.members.push(member));
        for i in 1..=n {
            let from = if i % 2 == 0 { "a" } else { "you" };
            hub.push_msg(panel, msg(from, Body::Text { text: format!("第 {i} 則 Starlark") }, false));
        }
    }

    #[tokio::test]
    async fn a_chat_is_put_away_at_once_summed_up_later_and_can_go_for_good() {
        let hub = Hub::new();
        let panel = crate::model::new_id();
        let project = crate::model::new_id();
        chat(&hub, &panel, 12);

        // At once, no summary: out of the chat, into the files, on the list.
        assert!(hub.recap_clear(&panel, &project, "主聊天", Some(99), false, false, "/tmp".into()).await.is_err(), "not a message");
        let r = hub.recap_clear(&panel, &project, "主聊天", Some(8), false, false, "/tmp".into()).await.unwrap();
        assert_eq!((r.from, r.to, r.title.as_str()), (1, 8, ""));
        assert_eq!(hub.with_ws(&panel, |ws| ws.messages.iter().map(|m| m.seq).collect::<Vec<_>>()), vec![9, 10, 11, 12]);
        let x = recaps::index(&project).remove(0);
        assert!(!x.summarized());
        assert_eq!((x.count, x.opening.as_str(), x.closing.as_str()), (8, "第 1 則 Starlark", "第 8 則 Starlark"));
        let md = std::fs::read_to_string(recaps::dir(&project).join("1.md")).unwrap();
        assert!(md.contains("（還沒總結）") && md.contains("## 1. 全部（#1–#8）") && md.contains("### #6 @claude"), "{md}");

        // chat_read reads them as before; agents are told, with what is known so far.
        let read = |a: Value| hub.chat_tool(&panel, &a).unwrap();
        assert!(read(json!({"around": 3, "radius": 0})).starts_with("#3 human: 第 3 則"));
        assert_eq!(read(json!({"from": 6, "to": 10})).lines().count(), 5, "across the recap's end");
        let (news, last) = hub.recap_news(&panel, "a").unwrap();
        assert!(news.contains("#1–#8") && news.contains("recap 1") && !news.contains("Chapters"), "{news}");
        hub.with_ws(&panel, |ws| ws.recaps_told.insert("a".into(), last));
        let line = hub.with_ws(&panel, |ws| ws.ref_line(&crate::workspace::OutputRef { kind: crate::workspace::RefKind::Recap, id: "1".into(), item: None, title: String::new() }));
        assert!(line.contains("#1–#8") && line.contains("chat_read"), "{line}");

        // Summed up later: the draft is checked against the recap's own messages (and their threads).
        assert!(hub.recap_draft(&panel, "a", Draft::default()).is_err(), "nothing being written");
        hub.making(&panel, |p| *p = Some(Pending { id: 1, from: 1, to: 8, project: project.clone(), writer: Some("a".into()), ..Default::default() }));
        assert!(hub.recap_summarize(&panel, 1, None, "/tmp".into()).is_err(), "one at a time");
        let draft = |to: u64| Draft {
            title: "Starlark 討論".into(),
            summary: "決定第一版就用 Starlark。".into(),
            chapters: vec![
                Chapter { title: "問題".into(), desc: "要不要用".into(), from: 1, to: 4, marks: vec![] },
                Chapter { title: "決定".into(), desc: String::new(), from: 5, to, marks: vec![Mark { kind: "decision".into(), text: "用 Starlark".into(), at: 6 }] },
            ],
            glossary: vec![Term { name: "Starlark".into(), desc: "範本語言".into(), sources: vec![format!("{panel}:6")] }],
        };
        assert!(hub.recap_draft(&panel, "a", draft(7)).is_err(), "must cover up to #8");
        let mut made_up = draft(8);
        made_up.glossary[0].name = "Graphiti".into();
        assert!(hub.recap_draft(&panel, "a", made_up.clone()).unwrap_err().contains("\"Graphiti\" is not in"));
        let six = recaps::messages(&project, 1).unwrap().iter().find(|m| m.seq == 6).unwrap().id.clone();
        let thread: crate::workspace::Thread = serde_json::from_value(json!({"id":"t1","num":1,"msg":six,"quote":"第 6 則","agent":"a","updated":0,
            "messages":[{"from":"you","text":"要不要學 Graphiti？","ts":0},{"from":"a","text":"先學它的資料模型","ts":0}]})).unwrap();
        hub.with_ws(&panel, |ws| ws.threads.push(thread));
        hub.recap_draft(&panel, "a", made_up).unwrap();
        hub.recap_save(&panel, 1, draft(8)).unwrap();
        assert!(hub.making(&panel, |p| p.is_none()));
        let x = recaps::index(&project).remove(0);
        assert!(x.summarized() && x.draft.title == "Starlark 討論" && x.by == "claude");
        assert_eq!(hub.with_ws(&panel, |ws| ws.recaps[0].title.clone()), "Starlark 討論");
        let md = std::fs::read_to_string(recaps::dir(&project).join("1.md")).unwrap();
        assert!(md.contains("## 2. 決定（#5–#8）") && md.contains("#### 討論串 #1（關於 #6）") && md.contains("要不要學 Graphiti？"), "{md}");
        // Summed up again: the new one replaces it.
        let mut again = draft(8);
        again.title = "第二版".into();
        hub.recap_save(&panel, 1, again).unwrap();
        assert_eq!(recaps::index(&project).len(), 1);
        assert_eq!(recaps::index(&project)[0].draft.title, "第二版");

        // Off the list, and back; the messages read all along.
        hub.recap_hide(&panel, 1, true).unwrap();
        assert!(recaps::index(&project)[0].hidden);
        assert!(read(json!({"around": 3, "radius": 0})).starts_with("#3 human"));
        hub.recap_hide(&panel, 1, false).unwrap();

        // The next one starts where this one ended.
        let r2 = hub.recap_clear(&panel, &project, "主聊天", None, false, false, "/tmp".into()).await.unwrap();
        assert_eq!((r2.id, r2.from, r2.to), (2, 9, 12));

        // Gone for good: files, index line; links and chat_read know it was deleted.
        hub.recap_delete(&panel, 1).unwrap();
        assert!(!recaps::dir(&project).join("1.jsonl.zst").exists());
        assert_eq!(recaps::index(&project).iter().map(|x| x.id).collect::<Vec<_>>(), vec![2]);
        assert!(hub.with_ws(&panel, |ws| ws.recaps[0].deleted));
        assert!(read(json!({"around": 3, "radius": 0})).contains("No messages"), "deleted");
        let gone = hub.with_ws(&panel, |ws| ws.resolve_ref(&crate::workspace::OutputRef { kind: crate::workspace::RefKind::Recap, id: "1".into(), item: None, title: String::new() }));
        assert!(gone.is_none());
        assert!(hub.recap_summarize(&panel, 1, None, "/tmp".into()).is_err());
        let _ = std::fs::remove_dir_all(recaps::dir(&project));
    }

    #[tokio::test]
    async fn what_a_restart_cut_short_is_finished_or_said() {
        let hub = Hub::new();
        let panel = crate::model::new_id();
        let project = crate::model::new_id();
        chat(&hub, &panel, 6);
        hub.recap_clear(&panel, &project, "", Some(4), false, false, "/tmp".into()).await.unwrap();

        // The chat was saved without the messages but the index line never written: written on the way back.
        std::fs::remove_file(recaps::dir(&project).join("index.jsonl")).unwrap();
        let mut back: crate::workspace::Workspace = serde_json::from_value(hub.with_ws(&panel, |ws| serde_json::to_value(&*ws).unwrap())).unwrap();
        recaps::settle(&panel, &mut back);
        let x = recaps::index(&project);
        assert_eq!((x.len(), x[0].from, x[0].to, x[0].count), (1, 1, 4, 4));

        // A summary being written when the daemon went: said so, to be written again; a written draft stays.
        back.recap_making = Some(Pending { id: 1, from: 1, to: 4, project: project.clone(), ..Default::default() });
        let mut cut = back.clone();
        recaps::settle(&panel, &mut cut);
        assert!(cut.recap_making.unwrap().error.is_some());
        let mut kept = back.clone();
        kept.recap_making.as_mut().unwrap().draft = Some(Draft::default());
        recaps::settle(&panel, &mut kept);
        assert!(kept.recap_making.unwrap().error.is_none());
        let _ = std::fs::remove_dir_all(recaps::dir(&project));
    }

    #[test]
    fn a_writers_failure_is_said_plainly() {
        assert_eq!(writer_error("API Error: 429 Too Many Requests"), tr!("recap.err.limited"));
        assert_eq!(writer_error("Prompt is too long"), tr!("recap.err.tooLong"));
        assert_eq!(writer_error("Invalid API key · Please run /login"), tr!("recap.err.login"));
        assert_eq!(writer_error("something else"), "something else");
    }

    #[test]
    fn the_writers_answer_is_read_even_in_a_code_block() {
        let d = parse_draft("Here it is:\n```json\n{\"title\":\"t\",\"summary\":\"s\",\"chapters\":[{\"title\":\"c\",\"from\":1,\"to\":2}]}\n```").unwrap();
        assert_eq!((d.title.as_str(), d.chapters[0].to), ("t", 2));
        assert!(parse_draft("no json here").is_err());
        let p = write_prompt("chat1", 3, 9, &["Starlark".into()], "#3 human: hi");
        assert!(p.contains("#3–#9") && p.contains("chat1:N") && p.contains("Starlark") && p.contains("#3 human: hi"));
    }

    #[tokio::test]
    async fn only_the_latest_recap_goes_back_into_the_chat() {
        let hub = Hub::new();
        let panel = crate::model::new_id();
        let project = crate::model::new_id();
        chat(&hub, &panel, 10);
        let a = hub.recap_clear(&panel, &project, "", Some(4), false, false, "/tmp".into()).await.unwrap();
        let b = hub.recap_clear(&panel, &project, "", Some(8), false, false, "/tmp".into()).await.unwrap();
        assert!(hub.recap_restore(&panel, a.id).is_err(), "a later one is still put away");
        hub.recap_restore(&panel, b.id).unwrap();
        hub.recap_restore(&panel, a.id).unwrap();
        assert_eq!(hub.with_ws(&panel, |ws| ws.messages.iter().map(|m| m.seq).collect::<Vec<_>>()), (1..=10).collect::<Vec<_>>());
        assert!(hub.with_ws(&panel, |ws| ws.recaps.is_empty()));
        assert!(recaps::index(&project).is_empty());
    }
}
