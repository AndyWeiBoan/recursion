//! Putting a stretch of a chat away as a recap (#55): the chat side of recaps.rs. The human picks
//! where it ends, an agent writes the draft (`recap_write`), the human looks it over, and then the
//! messages leave the chat for good. Agents keep what they remember; each is told once, at its next
//! turn, what was put away and where to read it.

use super::threads::Start;
use super::{AgentEnv, Hub, MemberStatus};
use crate::recaps::{self, Draft, RecapRef};
use crate::workspace::{now_ms, AgentKind, Body};
use crate::tr;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// Tries a writer gets to hand in a draft that fits, told what to fix after each.
pub(super) const WRITE_TRIES: usize = 3;
/// The model a Claude writer runs on, whatever the agent's own: the draft is a read and a summary.
/// Settings can pick another (`set_writer_model`).
const WRITER_MODEL: &str = "sonnet";
static WRITER: std::sync::RwLock<Option<String>> = std::sync::RwLock::new(None);
/// A model a writer may be set to run on: one the CLI offers ("opus", "claude-opus-5-5[1m]"), nothing that could
/// pass for an option.
/// A Codex model is kept as "codex:<model>"; a Claude one as it is.
pub fn writer_model_ok(m: &str) -> bool {
    let m = m.strip_prefix("codex:").unwrap_or(m);
    !m.is_empty() && m.len() <= 80 && !m.starts_with('-') && m.chars().all(|c| c.is_ascii_alphanumeric() || "-._[]".contains(c))
}

/// Which kind of agent writes, and on what model (None: the agent's own).
pub fn writer_pick() -> (AgentKind, Option<String>) {
    match WRITER.read().unwrap().clone() {
        Some(m) => match m.strip_prefix("codex:") {
            Some(c) => (AgentKind::Codex, Some(c.to_string())),
            None => (AgentKind::Claude, Some(m)),
        },
        None => (AgentKind::Claude, Some(WRITER_MODEL.into())),
    }
}

/// The human's pick of the writer's model (`None`: WRITER_MODEL).
pub fn set_writer_model(model: Option<&str>) {
    *WRITER.write().unwrap() = model.filter(|m| writer_model_ok(m)).map(str::to_string);
}

/// A model as shown while it writes: its family ("Sonnet"), else as named.
pub(super) fn model_name(id: &str) -> String {
    ["opus", "sonnet", "haiku", "fable"].iter().find(|f| id.contains(*f)).map(|f| f[..1].to_uppercase() + &f[1..]).unwrap_or_else(|| id.to_string())
}
pub(super) fn writer_model() -> String {
    writer_pick().1.filter(|_| writer_pick().0 == AgentKind::Claude).unwrap_or_else(|| WRITER_MODEL.into())
}
/// The most of one message the writer is handed; the rest is cut.
const SAID_MAX: usize = 800;
/// The most of one side-thread message the writer is handed.
const THREAD_SAID: usize = 1000;
/// At most this many of the project's glossary names are shown to the writer to reuse.
const KNOWN_MAX: usize = 200;

use crate::recaps::Making as Pending;

/// The writer's id when it isn't one of the chat's agents.
const WRITER_ID: &str = "recap-writer";

/// Longest a writer may take over one try before it is stopped.
pub(super) const WRITE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(600);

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
        // Still being written (an answer, or a run's step at work out of sight): said who, to wait
        // for. One whose writer isn't at work any more was cut short: it is done as it is.
        let working: Vec<String> = self.with_ws(panel, |ws| ws.members.iter().filter(|m| m.status != crate::workspace::MemberStatus::Idle).map(|m| m.id.clone()).collect());
        if let Some(m) = msgs.iter().find(|m| m.streaming && working.contains(&m.from)) {
            let who = names.get(&m.from).cloned().unwrap_or_default();
            return Err(if m.run.is_some() { tr!("recap.err.runWriting", who = who) } else { tr!("recap.err.writing", who = who) });
        }
        if !msgs.iter().any(|m| m.seq == to) {
            return Err(tr!("recap.err.where"));
        }
        let mut msgs = msgs;
        for m in msgs.iter_mut() {
            m.streaming = false;
        }
        let id = recaps::index(project).iter().map(|r| r.id).max().unwrap_or(0).max(self.with_ws(panel, |ws| ws.recaps.iter().map(|r| r.id).max().unwrap_or(0))) + 1;
        let recap = recaps::made(id, project, panel, label, from, to, &msgs);
        // Files, then out of the chat (saved right away), then the index: a restart in between
        // finds the recap in the chat and writes its index line then (recaps::settle).
        let kept: Vec<_> = threads.iter().filter(|t| t.status != crate::workspace::ThreadStatus::Replying).cloned().collect();
        recaps::store(&recap, &msgs, &kept, &names)?;
        let r = RecapRef { id, project: project.into(), from, to, title: String::new(), deleted: false };
        // Their side threads go with them (kept in the recap's files): not one still being answered.
        let gone: std::collections::HashSet<String> = threads.iter().filter(|t| t.status != crate::workspace::ThreadStatus::Replying).map(|t| t.id.clone()).collect();
        self.with_ws(panel, |ws| {
            ws.messages.retain(|m| m.seq > to);
            ws.threads.retain(|t| !gone.contains(&t.id));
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
    pub fn recap_draft(&self, panel: &str, by: &str, mut draft: Draft) -> Result<(), String> {
        let p = self.making(panel, |p| p.clone()).ok_or_else(|| tr!("recap.err.none"))?;
        let r = self.recap_ref(panel, p.id)?;
        // A draft an agent handed in itself has its decisions checked too (one written here already was: no change).
        // Messages that can't be read say nothing either way: the draft is left as it is.
        if let Ok(msgs) = recaps::messages(&r.project, r.id) {
            recaps::confirm_marks(&mut draft, &|n| msgs.iter().any(|m| m.seq == n && m.from == "you"));
            // What it points to from before its own stretch is in the chat's earlier recaps.
            let out: HashSet<u64> = draft.chapters.iter().flat_map(|c| &c.marks).flat_map(|m| m.proposed_at.into_iter().chain(m.replaces.iter().copied())).filter(|n| *n < r.from).collect();
            let before: Vec<RecapRef> = self.with_ws(panel, |ws| ws.recaps.iter().filter(|x| !x.deleted && out.iter().any(|n| (x.from..=x.to).contains(n))).cloned().collect());
            let earlier: Vec<crate::workspace::Message> = before.iter().filter_map(|x| recaps::messages(&x.project, x.id).ok()).flat_map(|all| all.iter().filter(|m| out.contains(&m.seq)).cloned().collect::<Vec<_>>()).collect();
            recaps::hold_facts(&mut draft, &msgs, &earlier);
            // No folder known: its chat closed while it was written here, from these same files.
            if let Some(cwd) = self.project_lookup.get().and_then(|f| f(panel)).map(|p| p.cwd) {
                files_known(&mut draft, &files_changed(&msgs, &cwd));
            }
        }
        recaps::validate(&draft, panel, p.from, p.to)?;
        self.recap_sources_say(panel, &r, &draft)?;
        self.making(panel, |p| {
            if let Some(p) = p.as_mut() {
                p.draft = Some(draft.clone());
                p.error = None;
            }
        });
        // Its chat closed meanwhile: no one to look it over, so it is saved as it is.
        if self.project_lookup.get().is_some_and(|f| f(panel).is_none()) {
            return self.recap_save(panel, p.id, draft);
        }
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
        let threads = self.recap_threads(panel, &r.project, r.id, &msgs);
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
                    own || threads.iter().filter(|t| t.msg == m.id).any(|t| t.quote.to_lowercase().contains(&name) || t.messages.iter().any(|x| x.text.to_lowercase().contains(&name)))
                });
                if !says {
                    bad.push((t.name.clone(), src.clone()));
                }
            }
        }
        bad
    }

    /// The draft without the sources that don't name their term, and without terms left with
    /// none; and its decisions without the human's yes made proposals (`recaps::confirm_marks`).
    fn recap_drop_unsaid(&self, panel: &str, r: &RecapRef, mut draft: Draft) -> Draft {
        let bad = self.recap_unsaid(panel, r, &draft);
        for t in &mut draft.glossary {
            t.sources.retain(|s| !bad.iter().any(|(n, b)| n == &t.name && b == s));
        }
        draft.glossary.retain(|t| !t.sources.is_empty());
        let Ok(msgs) = recaps::messages(&r.project, r.id) else { return draft };
        let human = |n: u64| msgs.iter().any(|m| m.seq == n && m.from == "you");
        let n = recaps::confirm_marks(&mut draft, &human);
        if n > 0 {
            tracing::info!(panel, recap = r.id, proposals = n, "decisions without the human's yes kept as proposals");
        }
        draft
    }

    /// Who writes a summary: `writer` if it is in the chat; else one of the kind picked in
    /// Settings from the chat, else on a logged-in account of that kind (a chat with no agents,
    /// or closed, can still be summed up); else whoever there is.
    pub(super) fn writer_for(&self, panel: &str, writer: Option<String>) -> Result<crate::workspace::Member, String> {
        let kind = writer_pick().0;
        let members = self.with_ws(panel, |ws| ws.members.clone());
        let account = |k: AgentKind| self.accounts.list().into_iter().find(|a| a.kind == k && a.logged_in && a.expired.is_none());
        let own = |k: AgentKind| {
            account(k).and_then(|a| serde_json::from_value::<crate::workspace::Member>(json!({ "id": WRITER_ID, "kind": k, "alias": "", "account": a.id })).ok())
        };
        writer
            .and_then(|w| members.iter().find(|m| m.id == w).cloned())
            .or_else(|| members.iter().find(|m| m.kind == kind).cloned())
            .or_else(|| own(kind))
            // An ACP agent can't write one (no fresh side conversation to ask in).
            .or_else(|| members.iter().find(|m| m.kind != AgentKind::Acp).cloned())
            .or_else(|| own(if kind == AgentKind::Claude { AgentKind::Codex } else { AgentKind::Claude }))
            .ok_or_else(|| tr!("recap.err.noWriter"))
    }

    /// A draft waiting to be looked over in a chat no one has open: saved as it is (the human
    /// reads it in Knowledge, and can have it written again).
    pub(super) fn recap_save_waiting(&self, panel: &str) {
        let Some(p) = self.making(panel, |p| p.clone()) else { return };
        if let Some(d) = p.draft {
            if let Err(e) = self.recap_save(panel, p.id, d) {
                tracing::warn!(panel, error = e, "save the waiting recap draft");
            }
        }
    }

    /// Have recap `id` summed up: an agent (a Claude one first, on WRITER_MODEL) reads its messages
    /// in a new conversation and answers with the draft as JSON, told what to fix until it fits.
    /// Written in the background; the human looks the draft over and saves it (`recap_save`).
    pub fn recap_summarize(self: &Arc<Self>, panel: &str, id: u64, writer: Option<String>, cwd: String) -> Result<(), String> {
        let r = self.recap_ref(panel, id)?;
        // One that failed may be tried again; one still being written may not.
        if self.making(panel, |p| p.as_ref().is_some_and(|p| p.error.is_none())) {
            return Err(tr!("recap.err.summing"));
        }
        let writer = self.writer_for(panel, writer)?.id;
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

    /// Sum every recap of the chat up again, oldest first, each saved as written (no looking
    /// over: there would be one draft after another), and the Wiki sorted out once at the end
    /// rather than after each. Stops at the first that fails; cancelling stops the rest.
    pub fn recap_summarize_all(self: &Arc<Self>, panel: &str, cwd: String) -> Result<(), String> {
        if self.making(panel, |p| p.as_ref().is_some_and(|p| p.error.is_none())) {
            return Err(tr!("recap.err.summing"));
        }
        let refs: Vec<RecapRef> = self.with_ws(panel, |ws| ws.recaps.iter().filter(|r| !r.deleted).cloned().collect());
        let Some(project) = refs.first().map(|r| r.project.clone()) else { return Err(tr!("recap.err.none")) };
        let writer = self.writer_for(panel, None)?.id;
        let (hub, p) = (self.clone(), panel.to_string());
        let task = tokio::spawn(async move {
            let total = refs.len();
            for (k, r) in refs.iter().enumerate() {
                hub.emit(json!({ "t": "recap_batch", "panel": p, "done": k, "total": total }));
                let since = now_ms();
                hub.making(&p, |m| *m = Some(Pending { id: r.id, from: r.from, to: r.to, project: r.project.clone(), writer: Some(writer.clone()), since, ..Default::default() }));
                hub.emit(json!({ "t": "recap_pending", "panel": p, "id": r.id, "from": r.from, "to": r.to, "writer": writer, "since": since }));
                if let Err(e) = hub.recap_write_draft(&p, r, &cwd).await {
                    let e = writer_error(&e);
                    hub.making(&p, |m| {
                        if let Some(m) = m.as_mut() {
                            m.error = Some(e.clone());
                        }
                    });
                    hub.emit(json!({ "t": "recap_error", "panel": p, "id": r.id, "error": e }));
                    break;
                }
                let Some(draft) = hub.making(&p, |m| m.as_ref().filter(|m| m.id == r.id).and_then(|m| m.draft.clone())) else { break };
                if let Err(e) = hub.recap_save(&p, r.id, draft) {
                    hub.emit(json!({ "t": "recap_error", "panel": p, "id": r.id, "error": e }));
                    break;
                }
            }
            hub.emit(json!({ "t": "recap_batch", "panel": p, "done": total, "total": total, "end": true }));
            hub.decisions_kick(&project, &p, false);
        });
        if let Some(old) = self.rt(panel, |rt| rt.recap_task.replace(task.abort_handle())) {
            old.abort();
        }
        Ok(())
    }

    /// Write recap `r`'s summary. A long stretch is written in parts, each by a writer that reads
    /// only that part (it can't put what came later into an earlier chapter), sharing the chapters
    /// between them; a last small turn titles and sums up the whole from the parts' chapters.
    async fn recap_write_draft(self: &Arc<Self>, panel: &str, r: &RecapRef, cwd: &str) -> Result<(), String> {
        let (from, to) = (r.from, r.to);
        let writer = self.recap_pending(panel).and_then(|(_, _, w)| w);
        let mut m = self.writer_for(panel, writer)?;
        match (m.kind, writer_pick()) {
            (AgentKind::Claude, _) => m.model = Some(writer_model()),
            (AgentKind::Codex, (AgentKind::Codex, Some(model))) => m.model = Some(model),
            _ => {}
        }
        // Shown while it writes: Sonnet, Opus, Haiku, or a Codex writer's own.
        let model = match m.kind {
            AgentKind::Claude => model_name(&writer_model()),
            AgentKind::Codex => m.model.clone().unwrap_or_else(|| "Codex".into()),
            AgentKind::Acp => return Err(tr!("recap.err.noWriter")),
        };
        let msgs = recaps::messages(&r.project, r.id)?;
        let threads = self.recap_threads(panel, &r.project, r.id, &msgs);
        let shown: Vec<&crate::workspace::Message> = msgs.iter().filter(|x| !x.streaming).collect();
        // Each message as the writer reads it, side threads under the message they are about.
        let names = self.with_ws(panel, |ws| ws.names());
        let mut place = crate::changes::Place::of(cwd);
        let files: Vec<Vec<String>> = shown.iter().map(|x| files_of(x, &mut place)).collect();
        let lines: Vec<String> = {
            let thread = |x: &crate::workspace::Message| {
                threads.iter().filter(|t| t.msg == x.id && !t.messages.is_empty()).map(|t| {
                    let said = t.messages.iter().filter(|m| m.from != "system").map(|m| {
                        let who = if m.from == "you" { "human".to_string() } else { format!("@{}", names.get(&m.from).cloned().unwrap_or_default()) };
                        format!("    {who}: {}", m.text.chars().take(THREAD_SAID).collect::<String>())
                    });
                    format!("  [side thread #{} on \"{}\"]\n{}", t.num, t.quote.chars().take(200).collect::<String>(), said.collect::<Vec<_>>().join("\n"))
                }).collect::<Vec<_>>()
            };
            shown.iter().zip(&files).map(|(x, f)| said(x, &names).into_iter().chain(files_line(x, f, &names)).chain(thread(x)).collect::<Vec<_>>().join("\n")).collect()
        };
        let mut known = recaps::known_terms(&r.project);
        known.truncate(KNOWN_MAX);
        let env = self.env().await;
        let dir = self.run_in(panel, cwd)?;
        self.making(panel, |p| {
            if let Some(p) = p.as_mut().filter(|p| p.id == r.id) {
                p.tries = 1;
                p.model = Some(model.clone());
            }
        });
        self.emit(json!({ "t": "recap_writing", "panel": panel, "id": r.id, "by": m.alias, "try": 1, "model": model }));

        let cuts = parts(&shown);
        let whole = cuts.len() == 1;
        // How far the answers have come, all parts together, a few times a second at most.
        let written: Vec<std::sync::atomic::AtomicUsize> = cuts.iter().map(|_| std::sync::atomic::AtomicUsize::new(0)).collect();
        let shown_at = std::sync::Mutex::new(std::time::Instant::now() - std::time::Duration::from_secs(1));
        let report = |i: usize, chars: usize| {
            written[i].store(chars, std::sync::atomic::Ordering::Relaxed);
            let mut at = shown_at.lock().unwrap();
            if at.elapsed() >= std::time::Duration::from_millis(300) {
                *at = std::time::Instant::now();
                let sum: usize = written.iter().map(|w| w.load(std::sync::atomic::Ordering::Relaxed)).sum();
                self.emit(json!({ "t": "recap_progress", "panel": panel, "id": r.id, "chars": sum }));
            }
        };
        let jobs = cuts.iter().enumerate().map(|(i, &(lo, hi))| {
            let a = if i == 0 { from } else { shown[lo].seq };
            let b = if i + 1 == cuts.len() { to } else { shown[hi].seq - 1 };
            let part = &shown[lo..hi];
            let cands = candidate_terms(part.iter().map(|x| *x));
            let common = cands.iter().filter(|(_, c)| *c >= 3).count();
            let job = Part {
                a,
                b,
                // Fewer than this many terms is sent back, but never more than the part holds.
                terms_min: (if whole { 15 } else { 5 }).min(common).min(part.len() / 20),
                transcript: lines[lo..hi].join("\n"),
                files: part.iter().zip(&files[lo..hi]).filter(|(_, f)| !f.is_empty()).map(|(x, f)| (x.seq, f.clone())).collect(),
                cands,
            };
            let (m, env, dir, known, report) = (&m, &env, &dir, &known, &report);
            async move { self.write_part(panel, r, m, env, dir, known, &job, whole, &|c| report(i, c)).await }
        });
        let answers = futures_util::future::join_all(jobs).await;
        let mut done = Vec::with_capacity(answers.len());
        for a in answers {
            match a {
                Ok(Some(d)) => done.push(d),
                Ok(None) => return Ok(()), // cancelled
                Err(e) => return Err(e),
            }
        }
        let mut draft = if whole {
            let mut d = done.pop().unwrap();
            d.glossary = merge_terms(std::mem::take(&mut d.glossary), &shown, GLOSSARY_MAX);
            d
        } else {
            let mut chapters = Vec::new();
            let mut terms = Vec::new();
            for d in done {
                chapters.extend(d.chapters);
                terms.extend(d.glossary);
            }
            // The parts' terms, the most talked about first; the last turn picks those worth keeping.
            let pool = merge_terms(terms, &shown, GLOSSARY_MAX * 2);
            match self.write_head(panel, r, &m, &env, &dir, &chapters, &pool).await? {
                Some(head) => {
                    let (title, summary) = (head.title, head.summary);
                    // The picked terms, described as things stand at the end of the stretch.
                    let mut glossary: Vec<recaps::Term> = head
                        .terms
                        .iter()
                        .filter_map(|n| {
                            let mut t = pool.iter().find(|t| t.name.to_lowercase() == n.name.to_lowercase()).cloned()?;
                            if !n.desc.trim().is_empty() {
                                t.desc = n.desc.trim().into();
                            }
                            add_aliases(&mut t, n.aliases.clone());
                            Some(t)
                        })
                        .collect();
                    glossary.dedup_by(|a, b| a.name == b.name);
                    glossary.truncate(GLOSSARY_MAX);
                    if glossary.len() < GLOSSARY_MAX / 3 {
                        glossary = pool.into_iter().take(GLOSSARY_MAX).collect();
                    }
                    Draft { title, summary, chapters, glossary }
                }
                None => return Ok(()),
            }
        };
        recaps::settle_chapters(&mut draft, from, to);
        recaps::settle_marks(&mut draft);
        let draft = self.recap_drop_unsaid(panel, r, draft);
        let draft = self.recap_hold_to_words(panel, r, &m, &env, &dir, &msgs, draft).await;
        tracing::info!(panel, parts = cuts.len(), chapters = draft.chapters.len(), terms = draft.glossary.len(), "recap draft written");
        self.recap_draft(panel, &m.id, draft).map_err(|e| tr!("recap.err.draft", why = e))
    }

    /// A second look at the draft's decisions, each held against the human's own message (and the
    /// proposal it answered): what the human didn't say is taken out, and one with nothing of the
    /// human's in it is kept as a proposal. A writer pulling an agent's details into "the human's
    /// decision" is the most common slip; one turn for all of them. It failing leaves the draft as it was.
    #[allow(clippy::too_many_arguments)]
    async fn recap_hold_to_words(&self, panel: &str, r: &RecapRef, m: &crate::workspace::Member, env: &AgentEnv, dir: &str, msgs: &[crate::workspace::Message], mut draft: Draft) -> Draft {
        // Only this check says so, also when it fails.
        draft.chapters.iter_mut().flat_map(|c| &mut c.marks).for_each(|m| m.own = false);
        let names = self.with_ws(panel, |ws| ws.names());
        let words = |n: u64| msgs.iter().find(|x| x.seq == n).and_then(|x| said(x, &names));
        let Some(ask) = hold_prompt(&draft, &words) else { return draft };
        let turn = async {
            match m.kind {
                AgentKind::Claude => super::threads::claude_turn(env, &self.accounts, m, Start::Fresh, dir, &ask, None).await,
                AgentKind::Codex => super::threads::codex_turn(env, &self.accounts, m, Start::Fresh, dir, &ask, None).await,
                AgentKind::Acp => Err(tr!("recap.err.noWriter")),
            }
        };
        match tokio::time::timeout(WRITE_TIMEOUT, turn).await {
            Ok(Ok((text, _))) => match hold_apply(&mut draft, &text) {
                Ok((trimmed, dropped)) => tracing::info!(panel, recap = r.id, trimmed, dropped, "recap decisions held to the human's words"),
                Err(e) => tracing::warn!(panel, recap = r.id, error = e, "recap decisions not held to the human's words"),
            },
            Ok(Err(e)) => tracing::warn!(panel, recap = r.id, error = e, "recap decisions not held to the human's words"),
            Err(_) => tracing::warn!(panel, recap = r.id, "recap decisions not held to the human's words: timed out"),
        }
        draft
    }

    /// One part's chapters and terms (with the title and summary when it is the whole), told what
    /// to fix until it fits. None: the summary was cancelled meanwhile.
    #[allow(clippy::too_many_arguments)]
    async fn write_part(&self, panel: &str, r: &RecapRef, m: &crate::workspace::Member, env: &AgentEnv, dir: &str, known: &[String], job: &Part, whole: bool, progress: &(dyn Fn(usize) + Send + Sync)) -> Result<Option<Draft>, String> {
        let mut ask = part_prompt(panel, r.from, r.to, job, whole, known);
        let mut fork: Option<String> = None;
        let mut last = String::new();
        for tryn in 1..=WRITE_TRIES {
            // A new conversation, not a fork of the writer's: its own memory would be read again at full price.
            let start = fork.as_deref().map_or(Start::Fresh, Start::Resume);
            let turn = async {
                match m.kind {
                    AgentKind::Claude => super::threads::claude_turn(env, &self.accounts, m, start, dir, &ask, Some(super::threads::Watch::Chars(progress))).await,
                    AgentKind::Codex => super::threads::codex_turn(env, &self.accounts, m, start, dir, &ask, None).await,
                    AgentKind::Acp => Err(tr!("recap.err.noWriter")),
                }
            };
            let (text, sid) = tokio::time::timeout(WRITE_TIMEOUT, turn).await.map_err(|_| tr!("recap.err.timeout", min = WRITE_TIMEOUT.as_secs() / 60))??;
            fork = Some(sid);
            if self.making(panel, |p| p.as_ref().map(|p| p.id)) != Some(r.id) {
                return Ok(None);
            }
            last = match parse_draft(&text) {
                Err(e) => format!("That was not the JSON object asked for ({e})."),
                Ok(mut d) => {
                    // What can be set right without asking again is: chapters with a gap or an
                    // overlap between them, a mark filed under the wrong chapter, and glossary
                    // sources that don't name their term (a try costs a minute and a re-read).
                    recaps::settle_chapters(&mut d, job.a, job.b);
                    recaps::settle_marks(&mut d);
                    files_known(&mut d, &job.files);
                    let d = self.recap_drop_unsaid(panel, r, d);
                    let fits = if whole { recaps::validate(&d, panel, job.a, job.b) } else { recaps::validate_part(&d, panel, job.a, job.b) };
                    match fits.and_then(|_| part_fits(&d, job)) {
                        Ok(()) => {
                            tracing::info!(panel, part = %format!("#{}–#{}", job.a, job.b), attempt = tryn, "recap part accepted");
                            return Ok(Some(d));
                        }
                        Err(e) => format!("The draft doesn't fit: {e}."),
                    }
                }
            };
            tracing::info!(panel, part = %format!("#{}–#{}", job.a, job.b), attempt = tryn, why = last, "recap part sent back");
            ask = format!("{last} Fix it and answer again with the whole JSON object only.");
        }
        Err(tr!("recap.err.draft", why = last))
    }

    /// The title, summary and glossary of a recap written in parts. None: cancelled.
    #[allow(clippy::too_many_arguments)]
    async fn write_head(&self, panel: &str, r: &RecapRef, m: &crate::workspace::Member, env: &AgentEnv, dir: &str, chapters: &[recaps::Chapter], pool: &[recaps::Term]) -> Result<Option<Head>, String> {
        let list = chapters
            .iter()
            .enumerate()
            .map(|(k, c)| format!("{}. #{}–#{} {}: {}", k + 1, c.from, c.to, c.title, c.desc))
            .collect::<Vec<_>>()
            .join("\n");
        let terms = pool.iter().map(|t| format!("{}: {}", t.name, t.desc)).collect::<Vec<_>>().join("\n");
        let mut ask = format!(
            "Messages #{}–#{} of a chat were put away as a recap, written in parts; its chapters and the terms the parts found are below. \
Answer with only a JSON object, nothing around it: {{\"title\": \"…\", \"summary\": \"…\", \
\"terms\": [{{\"name\": \"…\", \"desc\": \"…\", \"aliases\": [\"…\"]}}]}}. Write in the language the chapters are in.
- title: a few words for the whole. summary: at most {} characters: what happened and what came of it.
- terms: the {}–{} names from the list (as written there) most worth finding later: the ideas, features, parts of the code and designs \
the stretch is about, from all of it, not only its start; not everyday words (main, Home), nor the words on a button or a state shown on screen (永久刪除, 還沒總結). desc: one \
line, as things stand at the end of the stretch (\"#40 slow switching, fixed in 0.1.48\", not \"still slow\"). aliases: the same thing's \
names in the other language (中文 ↔ English: 咒語 ↔ Spells) and other ways people write it; [] when none.\n\nChapters:\n{list}\n\nTerms, the most \
talked about first:\n{terms}",
            r.from,
            r.to,
            recaps::SUMMARY_MAX,
            GLOSSARY_MAX / 2,
            GLOSSARY_MAX
        );
        let mut fork: Option<String> = None;
        let mut last = String::new();
        for _ in 1..=WRITE_TRIES {
            let start = fork.as_deref().map_or(Start::Fresh, Start::Resume);
            let (text, sid) = match m.kind {
                AgentKind::Claude => super::threads::claude_turn(env, &self.accounts, m, start, dir, &ask, None).await?,
                AgentKind::Codex => super::threads::codex_turn(env, &self.accounts, m, start, dir, &ask, None).await?,
                AgentKind::Acp => return Err(tr!("recap.err.noWriter")),
            };
            fork = Some(sid);
            if self.making(panel, |p| p.as_ref().map(|p| p.id)) != Some(r.id) {
                return Ok(None);
            }
            let head = text.find('{').zip(text.rfind('}')).and_then(|(a, b)| serde_json::from_str::<Head>(&text[a..=b]).ok());
            last = match head {
                Some(h) if !h.title.trim().is_empty() && (1..=recaps::SUMMARY_MAX).contains(&h.summary.trim().chars().count()) => return Ok(Some(h)),
                Some(h) => format!("title must not be empty and the summary 1–{} characters (it is {}).", recaps::SUMMARY_MAX, h.summary.trim().chars().count()),
                None => "That was not the JSON object asked for.".into(),
            };
            ask = format!("{last} Answer again with the JSON object only.");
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
        // The agent that wrote it, or the model, when no agent of the chat did.
        let by = self.making(panel, |p| p.as_ref().filter(|p| p.id == id).map(|p| (p.writer.clone(), p.model.clone()))).and_then(|(w, model)| w.and_then(|w| self.alias_of(panel, &w)).or(model)).unwrap_or_default();
        let saved = recaps::update(&r.project, id, |x| {
            x.draft = draft.clone();
            x.by = by;
        })?;
        let msgs = recaps::messages(&r.project, id)?;
        let threads = self.recap_threads(panel, &r.project, id, &msgs);
        let names = self.with_ws(panel, |ws| ws.names());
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
    /// A recap's side threads: put away with it, or (an older recap) still in the chat.
    fn recap_threads(&self, panel: &str, project: &str, id: u64, msgs: &[crate::workspace::Message]) -> Vec<crate::workspace::Thread> {
        let mut out = recaps::threads(project, id);
        let have: std::collections::HashSet<String> = out.iter().map(|t| t.id.clone()).collect();
        let left: Vec<_> = self.with_ws(panel, |ws| ws.threads.iter().filter(|t| !have.contains(&t.id) && msgs.iter().any(|m| m.id == t.msg)).cloned().collect());
        out.extend(left);
        out
    }

    pub fn recap_restore(&self, panel: &str, id: u64) -> Result<(), String> {
        let r = self.recap_ref(panel, id)?;
        if self.with_ws(panel, |ws| ws.recaps.iter().rev().find(|x| !x.deleted).map(|x| x.id)) != Some(id) {
            return Err(tr!("recap.err.notLast"));
        }
        if self.making(panel, |p| p.as_ref().is_some_and(|p| p.id == id)) {
            return Err(tr!("recap.err.summing"));
        }
        let msgs = recaps::messages(&r.project, id)?;
        let threads = recaps::threads(&r.project, id);
        self.with_ws(panel, |ws| {
            let have: std::collections::HashSet<u64> = ws.messages.iter().map(|m| m.seq).collect();
            ws.messages.extend(msgs.iter().filter(|m| !have.contains(&m.seq)).cloned());
            ws.messages.sort_by_key(|m| m.seq);
            // Their side threads back with them.
            let had: std::collections::HashSet<String> = ws.threads.iter().map(|t| t.id.clone()).collect();
            ws.threads.extend(threads.into_iter().filter(|t| !had.contains(&t.id)));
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
        let mut draft: Draft = serde_json::from_value(args.clone()).map_err(|e| format!("not a draft: {e}"))?;
        // Whose words a decision is in is found by the check against them, never said by an agent.
        // Nor are files kept that can't be checked.
        let folder = self.project_lookup.get().is_some_and(|f| f(panel).is_some());
        for m in draft.chapters.iter_mut().flat_map(|c| &mut c.marks) {
            m.own = false;
            if !folder {
                m.files.clear();
            }
        }
        self.recap_draft(panel, member, draft)?;
        Ok(format!("Draft for #{from}–#{to} handed in; the human looks it over before it is saved."))
    }

    /// What an agent hasn't been told yet about recaps of this chat, for the top of its next turn,
    /// and the last recap's id (to mark it told once the turn is delivered).
    pub(super) fn recap_news(&self, panel: &str, member: &str) -> Option<(String, u64)> {
        let (refs, told, seen) = self.with_ws(panel, |ws| (ws.recaps.clone(), ws.recaps_told.get(member).copied().unwrap_or(0), ws.members.iter().find(|m| m.id == member).map(|m| m.seen).unwrap_or(0)));
        let new: Vec<&RecapRef> = refs.iter().filter(|r| r.id > told && !r.deleted).collect();
        let last = new.last()?.id;
        let mut text = String::new();
        let mut newcomer = None;
        for r in new {
            // One who was there remembers them; one who joined after has only this summary. Its
            // last messages may not have reached it yet (sent between its turns): seeing the
            // first of them is being there.
            let was_there = seen >= r.from;
            text.push_str(&format!(
                "[Recursion] Messages #{}–#{} of this chat were put away as recap {}: they are no longer in the chat and the human no longer sees them there. {} Read them with chat_read (their numbers work as before), or the file {}.\n",
                r.from,
                r.to,
                r.id,
                if was_there { "What you remember of them still holds." } else { "You weren't here for them: below is a summary, not the messages. Before you rely on a decision in it, or say you have read it, read the messages it points to (#numbers) with chat_read." },
                recaps::dir(&r.project).join(format!("{}.md", r.id)).display()
            ));
            if !was_there {
                newcomer = Some(r.project.clone());
            }
            let Some(full) = recaps::index(&r.project).into_iter().find(|x| x.id == r.id).filter(|x| x.summarized()) else { continue };
            text.push_str(&format!("\"{}\": {}\nChapters:\n", full.draft.title, full.draft.summary));
            for c in &full.draft.chapters {
                // One who wasn't there gets the decisions once, those in force only (below).
                let marks: Vec<String> = c.marks.iter().filter(|m| was_there || m.kind != "decision").map(|m| format!("[{}] {} (#{})", if m.kind == "agent_decision" { "an agent's decision, not the human's" } else { m.kind.as_str() }, m.text, m.at)).collect();
                let marks = if marks.is_empty() { String::new() } else { format!(" — {}", marks.join("; ")) };
                text.push_str(&format!("- #{}–#{} {}: {}{marks}\n", c.from, c.to, c.title, c.desc));
            }
            if !full.draft.glossary.is_empty() {
                let terms: Vec<String> = full.draft.glossary.iter().map(|t| format!("{} ({})", t.name, t.desc)).collect();
                text.push_str(&format!("Glossary: {}\n", terms.join("; ")));
            }
        }
        if let Some(project) = newcomer {
            text.push_str(&super::decide::decisions_pointer(&project, panel));
        }
        Some((text, last))
    }

    /// Every recap of a chat, summed up (title, summary, chapters), for `chat_read` with recaps.
    pub fn recap_summaries(&self, panel: &str) -> Option<String> {
        let refs = self.with_ws(panel, |ws| ws.recaps.clone());
        let mut text = String::new();
        for r in refs.iter().filter(|r| !r.deleted) {
            text.push_str(&format!("Recap {} (#{}–#{}): {}\n", r.id, r.from, r.to, r.title));
            let Some(full) = recaps::index(&r.project).into_iter().find(|x| x.id == r.id).filter(|x| x.summarized()) else { continue };
            text.push_str(&format!("{}\n", full.draft.summary));
            for c in &full.draft.chapters {
                let marks: Vec<String> = c.marks.iter().map(|m| format!("[{}] {} (#{})", m.kind, m.text, m.at)).collect();
                let marks = if marks.is_empty() { String::new() } else { format!(" — {}", marks.join("; ")) };
                text.push_str(&format!("- #{}–#{} {}: {}{marks}\n", c.from, c.to, c.title, c.desc));
            }
        }
        // The Wiki: what was decided, as it stands now.
        if let Some(r) = refs.iter().find(|r| !r.deleted) {
            text.push_str(&super::decide::decisions_text(&r.project, panel, &|all| self.cited_all(&r.project, all)));
        }
        (!text.is_empty()).then_some(text)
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
                "chapters": { "type": "array", "items": { "type": "object" }, "description": "{title, desc, from, to, marks: [{kind: decision|agent_decision|proposal|todo, text, at, proposed_at?, agreed_at (a decision's: the human's yes)}]}, end to end" },
                "glossary": { "type": "array", "items": { "type": "object" }, "description": "{name, desc, aliases: [its names in the other language (中文 ↔ English) and other spellings], sources: [\"<chat>:<seq>\"]}" }
            },
            "required": ["title", "summary", "chapters"]
        }
    }])
}

/// What the last turn of a recap written in parts answers.
#[derive(serde::Deserialize)]
struct Head {
    title: String,
    summary: String,
    #[serde(default)]
    terms: Vec<Picked>,
}

/// A term kept, by name; its desc, as things stand at the end, if written.
#[derive(serde::Deserialize)]
struct Picked {
    name: String,
    #[serde(default)]
    desc: String,
    #[serde(default)]
    aliases: Vec<String>,
}

/// A part of a recap to be written: messages #a–#b and the names that come up most in it.
struct Part {
    a: u64,
    b: u64,
    terms_min: usize,
    transcript: String,
    /// The files its turns changed, by the message (the card) that says so.
    files: Vec<(u64, Vec<String>)>,
    cands: Vec<(String, usize)>,
}

/// Up to this many messages are written in one go; more are cut into parts of about PART_LEN.
const PART_MAX: usize = 400;
const PART_LEN: usize = 350;
/// At most this many parts.
const PARTS_MAX: usize = 10;
/// Suggested chapter length in messages.
const CHAPTER_LEN: usize = 200;
/// At most this many files of a turn are told to the writer (the most changed), and kept with a mark.
const FILES_SHOWN: usize = 25;
const MARK_FILES: usize = 5;
/// A file whose name is longer (bytes) isn't told.
const FILE_NAME_MAX: usize = 200;

/// Where a stretch is cut into parts, as index ranges into its messages: each cut before a message
/// of the human's near an even share, the one after the longest pause.
fn parts(ms: &[&crate::workspace::Message]) -> Vec<(usize, usize)> {
    let n = ms.len();
    if n <= PART_MAX {
        return vec![(0, n)];
    }
    let k = n.div_ceil(PART_LEN).min(PARTS_MAX);
    let mut cuts = vec![0];
    for j in 1..k {
        let at = j * n / k;
        let (lo, hi) = (at.saturating_sub(50).max(cuts[cuts.len() - 1] + 1), (at + 50).min(n - 1));
        let best = (lo..=hi).filter(|&i| ms[i].from == "you").max_by_key(|&i| ms[i].ts.saturating_sub(ms[i - 1].ts)).unwrap_or(at);
        cuts.push(best);
    }
    cuts.push(n);
    cuts.windows(2).filter(|w| w[1] > w[0]).map(|w| (w[0], w[1])).collect()
}

/// The names that come up in these messages, with in how many: words in backticks, issue numbers,
/// names with capitals, dashes, dots or underscores in them, and words in 「」. The most first.
fn candidate_terms<'a>(ms: impl Iterator<Item = &'a crate::workspace::Message>) -> Vec<(String, usize)> {
    use crate::workspace::Body;
    const PLAIN: &[&str] = &["The", "This", "That", "It", "If", "OK", "Ok", "I", "A", "An", "In", "On", "To", "And", "Or", "But", "So", "We", "You", "My", "No", "Yes", "Not", "For", "With", "Now", "Then", "When", "What", "Why", "How", "Do", "Is", "Are", "Can", "All"];
    let mut count: HashMap<String, usize> = HashMap::new();
    for m in ms {
        let Body::Text { text } = &m.body else { continue };
        let mut seen: HashSet<String> = HashSet::new();
        for (i, span) in text.split('`').enumerate() {
            let span = span.trim();
            if i % 2 == 1 && (2..=40).contains(&span.chars().count()) && is_name(span) {
                seen.insert(span.to_string());
            }
        }
        // A short name in 「」 (回顧, 封存); longer ones are labels and sentences.
        for q in text.split('「').skip(1) {
            if let Some(w) = q.split('」').next().filter(|w| (2..=6).contains(&w.chars().count()) && is_name(w) && !w.contains(['，', '。', '？'])) {
                seen.insert(w.to_string());
            }
        }
        let mut word = String::new();
        for c in text.chars().chain(std::iter::once(' ')) {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '#') {
                word.push(c);
                continue;
            }
            let w = word.trim_matches(|c: char| matches!(c, '.' | '-'));
            let issue = w.starts_with('#') && w.len() > 1 && w[1..].chars().all(|c| c.is_ascii_digit());
            let named = w.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
                && w.len() >= 3
                && !w.contains('#')
                && (w.chars().skip(1).any(|c| c.is_ascii_uppercase()) || w.chars().next().unwrap().is_ascii_uppercase() || w.contains(['_', '-', '.']))
                && !PLAIN.contains(&w);
            if issue || (named && is_name(w)) {
                seen.insert(w.to_string());
            }
            word.clear();
        }
        for w in seen {
            *count.entry(w).or_default() += 1;
        }
    }
    let mut v: Vec<(String, usize)> = count.into_iter().filter(|(_, c)| *c >= 2).collect();
    v.sort_by(|x, y| y.1.cmp(&x.1).then(x.0.cmp(&y.0)));
    v.truncate(40);
    v
}

/// Whether a word could name something worth a glossary entry: not a commit's hash, a path, a
/// command or a sentence.
fn is_name(w: &str) -> bool {
    let hash = w.len() >= 7 && w.chars().all(|c| c.is_ascii_hexdigit()) && w.chars().any(|c| c.is_ascii_digit());
    !hash && !w.contains(['/', ' ', '\n', '~', '$', '=']) && !w.starts_with(['-', '.'])
}

/// The parts' terms as one glossary: the same name once, its sources together; the most cited first.
fn merge_terms(terms: Vec<recaps::Term>, ms: &[&crate::workspace::Message], max: usize) -> Vec<recaps::Term> {
    let mut out: Vec<recaps::Term> = Vec::new();
    for t in terms.into_iter().filter(|t| is_name(&t.name)) {
        match out.iter_mut().find(|o| o.name.to_lowercase() == t.name.to_lowercase()) {
            Some(o) => {
                for s in t.sources {
                    if !o.sources.contains(&s) && o.sources.len() < 6 {
                        o.sources.push(s);
                    }
                }
                add_aliases(o, t.aliases);
            }
            None => {
                let mut t = t;
                let a = std::mem::take(&mut t.aliases);
                add_aliases(&mut t, a);
                out.push(t)
            }
        }
    }
    // The ones the stretch talks about most first, wherever in it they come.
    let texts: Vec<String> = ms.iter().filter_map(|m| if let Body::Text { text } = &m.body { Some(text.to_lowercase()) } else { None }).collect();
    let mut ranked: Vec<(usize, recaps::Term)> = out.into_iter().map(|t| (texts.iter().filter(|x| x.contains(&t.name.to_lowercase())).count(), t)).collect();
    ranked.sort_by_key(|(n, _)| std::cmp::Reverse(*n));
    ranked.into_iter().take(max).map(|(_, t)| t).collect()
}

/// A term's other names, each once, not the name itself, a few at most.
pub(crate) fn add_aliases(t: &mut recaps::Term, more: Vec<String>) {
    for a in more {
        let a = a.trim().to_string();
        let low = a.to_lowercase();
        if a.is_empty() || a.chars().count() > 40 || low == t.name.to_lowercase() || t.aliases.iter().any(|x| x.to_lowercase() == low) || t.aliases.len() >= 6 {
            continue;
        }
        t.aliases.push(a);
    }
}

/// The most terms a recap keeps.
const GLOSSARY_MAX: usize = 30;

/// The messages a chapter's desc cites, as [N].
fn cites(desc: &str) -> Vec<u64> {
    desc.split('[').skip(1).filter_map(|x| x.split(']').next()?.trim().parse().ok()).collect()
}

/// The versions (0.1.48) a text names.
fn versions(t: &str) -> Vec<String> {
    t.split(|c: char| !(c.is_ascii_digit() || c == '.'))
        .map(|w| w.trim_matches('.'))
        .filter(|w| w.split('.').count() == 3 && w.split('.').all(|p| !p.is_empty()))
        .map(String::from)
        .collect()
}

/// What messages #from–#to say, out of a part's transcript (each message starts a line "#N ").
fn chapter_text(transcript: &str, from: u64, to: u64) -> String {
    let mut inside = false;
    let mut out = String::new();
    for line in transcript.lines() {
        if let Some(n) = line.strip_prefix('#').and_then(|l| l.split(' ').next()).and_then(|n| n.parse::<u64>().ok()) {
            inside = (from..=to).contains(&n);
        }
        if inside {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// Check each chapter's citations and version numbers, and the part's glossary size.
fn part_fits(d: &Draft, job: &Part) -> Result<(), String> {
    // What a chapter tells, it tells with where in it each thing happens.
    for (k, c) in d.chapters.iter().enumerate() {
        let cited = cites(&c.desc);
        if cited.is_empty() {
            return Err(format!("chapter {} (#{}–#{}): its desc names no message: put the number of the message where each thing happens after it, as [N]", k + 1, c.from, c.to));
        }
        if let Some(n) = cited.iter().find(|n| !(c.from..=c.to).contains(*n)) {
            return Err(format!("chapter {} (#{}–#{}) tells of [{n}], which is not in it: tell each thing in the chapter its message falls in", k + 1, c.from, c.to));
        }
    }
    // A version in a chapter's title is one its own messages speak of.
    for (k, c) in d.chapters.iter().enumerate() {
        let said = chapter_text(&job.transcript, c.from, c.to);
        if let Some(v) = versions(&c.title).into_iter().find(|v| !said.contains(v.as_str())) {
            return Err(format!("chapter {} (#{}–#{}) names {v} in its title, which its messages don't mention: title it by what happens within it", k + 1, c.from, c.to));
        }
    }
    if d.glossary.len() < job.terms_min {
        return Err(format!("at least {} glossary terms (there are {}): pick from the names that come up most, listed above", job.terms_min, d.glossary.len()));
    }
    Ok(())
}

/// What the writer of a part (or of the whole) is asked: the rules, the names to reuse and those
/// that come up most, and the messages.
fn part_prompt(chat: &str, from: u64, to: u64, job: &Part, whole: bool, known: &[String]) -> String {
    let (a, b) = (job.a, job.b);
    let known = if known.is_empty() { String::new() } else { format!("\nNames this project already uses (reuse them when you mean the same thing): {}\n", known.join(", ")) };
    let cands = if job.cands.is_empty() { String::new() } else { format!("\nNames that come up most here, with in how many messages: {}\n", job.cands.iter().map(|(w, c)| format!("{w} ({c})")).collect::<Vec<_>>().join(", ")) };
    let what = if whole {
        format!("The human is putting messages #{from}–#{to} of this chat away as a recap: they leave the chat, and what you write here is what stays of them, for the human and the agents to find their way back. The messages are below.")
    } else {
        format!("The human is putting messages #{from}–#{to} of this chat away as a recap, written in parts. Yours is #{a}–#{b}: write its chapters and terms only, from these messages only. The messages are below.")
    };
    let shape = if whole {
        format!("{{\"title\": \"…\", \"summary\": \"…\", \"chapters\": [{{\"title\": \"…\", \"desc\": \"…\", \"from\": N, \"to\": N, \"marks\": [{{\"kind\": \"decision\", \"text\": \"…\", \"at\": N, \"proposed_at\": N, \"agreed_at\": N, \"why\": \"…\", \"before\": \"…\", \"replaces\": [N], \"files\": [\"…\"]}}]}}], \"glossary\": [{{\"name\": \"…\", \"desc\": \"…\", \"aliases\": [\"…\"], \"sources\": [\"{chat}:N\"]}}]}}")
    } else {
        format!("{{\"chapters\": [{{\"title\": \"…\", \"desc\": \"…\", \"from\": N, \"to\": N, \"marks\": [{{\"kind\": \"decision\", \"text\": \"…\", \"at\": N, \"proposed_at\": N, \"agreed_at\": N, \"why\": \"…\", \"before\": \"…\", \"replaces\": [N], \"files\": [\"…\"]}}]}}], \"glossary\": [{{\"name\": \"…\", \"desc\": \"…\", \"aliases\": [\"…\"], \"sources\": [\"{chat}:N\"]}}]}}")
    };
    let head = if whole { format!("- title: a few words for the whole stretch.\n- summary: at most {} characters: what happened and what came of it.\n", recaps::SUMMARY_MAX) } else { String::new() };
    let terms = if whole { "15–30" } else { "5–10" };
    format!(
        "{what}

Answer with only a JSON object, nothing around it:
{shape}

Rules:
- Write in the language the human writes in.
{head}- chapters: use as many as the material needs, in order and end to end: the first starts at #{a}, each starts right after the one before ends, the last ends \
at #{b}. One chapter per thing that happened, so the human can find each again; a chapter over about {len} messages usually holds \
several things: split it. title: what that one thing is, not a list of several. desc: one or two short sentences (about 60 \
characters in Chinese, 30 words in English), each thing it tells followed by the number of the message where it happens, as [N] \
(\"合併並發佈 0.1.48 [1646]\"); every [N] must be inside the chapter: a thing that happens in a later chapter is told there.
- A chapter tells only what happens within its own messages. Something settled later goes in the chapter where it is settled, not where \
it was first talked over.
- marks: what the human decided (\"decision\"), what an agent settled on its own (\"agent_decision\"), what was put forward but \
never taken up (\"proposal\"), and what was left to do (\"todo\"), inside its chapter. None is fine. A decision changes how the \
product or the work should be from then on, and someone picking up the work later must know it: a feature, a behaviour, a design or \
rule, and also \"remove X\", \"X becomes Y\", \"don't do X\". It is the human's: they asked for it or said yes to it. Every decision \
gives agreed_at: the human's own message that asks for it or says yes to it; when they asked for it outright, that request's own \
number; a short \"好\", \"改\", \"go\", \"照第二個做\" counts: it takes up the proposal it answers. at is the same number; when it \
takes up someone else's proposal, proposed_at: that proposal's message (an agent proposes at #20791, the human answers \"改\" at #20795: \
proposed_at 20791, agreed_at 20795, at 20795). proposed_at is only for a yes to what an agent \
brought up first. What the human asked for in their own words is theirs alone, without proposed_at, also when they say it answering an agent, when an agent then \
restated or worked it out, or when they said yes again later; one message that says yes to a proposal and adds a wish of its own is two decisions. Write a decision as ONLY what the human asked for or agreed to, in their terms: when they \
took up only part of a proposal, only that part; when they gave a direction and an agent worked out the specifics, the decision is the \
direction and the specifics are an \"agent_decision\" (at the agent's message that states them): a lasting design or rule an agent \
chose, or agents agreed among themselves, without the human's yes. When the human complains (\"太醜\", \"看不懂\") and a lasting change \
they asked for or accepted follows, the decision is only the change the complaint names (\"no toast after quoting\"); what replaced it, \
chosen by the agent, is an agent_decision. A \"proposal\" is put forward but neither agreed by the human nor carried out, at the message \
that put it forward; a decision without the human's message is checked and kept as a proposal. Not a mark of any kind: the human only \
asking (\"can we do X?\", \"should X?\", \"所以是 X？\") or only complaining with no yes to a change; reporting a bug or asking for it \
to be fixed, or asking for a one-time task (list X, fix the table, redo a mock), even when it was carried out; work that was only done, \
leaving no rule behind: a fix, a release, merging a branch or PR, closing an issue, a one-time choice between mocks, who is to do a piece \
of work, what to test with this time, a stopgap the human calls temporary (\"先應急\", \"這次先\"); an agent offering a one-time step \
(restart dev, release first) that nobody answered. A todo is at the message that asks for it. \
Every decision and agent_decision also says, when the messages do (never made up; left out when they don't): why, the reason given for it, \
one short sentence; before, how it was until then; replaces, the numbers of the messages where the earlier decisions it changes were made; files, those that carry it out, picked from the \"[files changed in …]\" \
lines after it, as written there, the ones that matter most first and at most five: a turn often does several things, so only the files you can tell are this decision's.
- glossary: about {terms} names worth finding later: ideas, features, parts of the code, branches, tools and designs talked over, \
first; issue numbers and versions only when much turned on them; not commit hashes, file paths, or the words on a button or a \
state shown on screen. A name \
that comes up in many messages belongs here. desc: one line; \
sources: messages that name it, as \"{chat}:N\". Use the exact words the messages use as the name (not a translation, not a phrase of \
your own): each source is checked to contain the name as you write it. aliases: the same thing's names in the other language \
(中文 ↔ English: 咒語 ↔ Spells, 辯論 ↔ Debate, 回顧 ↔ Recap) and other ways people write it; [] when it has none.
{known}{cands}
The messages (#N author: text; long ones cut, tool calls left out, so numbers skip; an indented [side thread #n] under a message is a side discussion of it, \
part of that message: cite the message's own number for it):
{transcript}",
        len = CHAPTER_LEN,
        transcript = job.transcript,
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

/// The files of the project an agent's turn changed, the most changed first; none when it is no card of changes.
fn files_of(m: &crate::workspace::Message, place: &mut crate::changes::Place) -> Vec<String> {
    let Body::Changes { changed, .. } = &m.body else { return vec![] };
    let mut all: Vec<&crate::changes::Changed> = changed.iter().collect();
    all.sort_by(|a, b| (b.add + b.del).cmp(&(a.add + a.del)).then(a.path.cmp(&b.path)));
    let mut had = HashSet::new();
    all.into_iter().filter_map(|c| place.named(&c.path)).filter(|f| f.len() <= FILE_NAME_MAX && !f.contains(char::is_control) && had.insert(f.clone())).take(FILES_SHOWN).collect()
}

/// Those of all of a stretch's turns, by the message (the card) that says so.
fn files_changed(msgs: &[crate::workspace::Message], cwd: &str) -> Vec<(u64, Vec<String>)> {
    let mut place = crate::changes::Place::of(cwd);
    msgs.iter().map(|m| (m.seq, files_of(m, &mut place))).filter(|(_, f)| !f.is_empty()).collect()
}

/// Those files, a line for the writer.
fn files_line(m: &crate::workspace::Message, files: &[String], names: &std::collections::HashMap<String, String>) -> Option<String> {
    let who = names.get(&m.from).map_or("agent", |n| n);
    (!files.is_empty()).then(|| format!("  [files changed in @{who}'s turn above: {}]", files.join(", ")))
}

/// Only files a turn from the mark on changed stay with it.
fn files_known(d: &mut Draft, files: &[(u64, Vec<String>)]) {
    for m in d.chapters.iter_mut().flat_map(|c| &mut c.marks) {
        let at = m.at;
        m.files.retain(|f| files.iter().any(|(seq, all)| *seq >= at && all.contains(f)));
        m.files.truncate(MARK_FILES);
    }
}

/// The ask of `recap_hold_to_words`: each decision of the draft, numbered, with the human's
/// message and the proposal it answered. None: no decisions.
fn hold_prompt(draft: &Draft, words: &dyn Fn(u64) -> Option<String>) -> Option<String> {
    let mut list = Vec::new();
    for (i, m) in draft.chapters.iter().flat_map(|c| &c.marks).filter(|m| m.kind == "decision").enumerate() {
        let proposal = m.proposed_at.and_then(words).map(|w| format!("\n  The proposal it answered: {w}")).unwrap_or_default();
        let human = m.agreed_at.and_then(words).unwrap_or_else(|| "(not found)".into());
        list.push(format!("{i}. {}\n  The human's message: {human}{proposal}", m.text));
    }
    if list.is_empty() {
        return None;
    }
    Some(format!(
        "A recap recorded these as decisions of the human (the project owner). Hold each against the human's own message and, if they \
were answering one, the proposal they answered. Keep in a decision ONLY what the human asked for or said yes to: when they said yes to \
a whole proposal (\"好\", \"go\", \"照這樣做\"), the proposal's content is theirs; when they asked in their own words, only those. \
Take out anything else (details, mechanisms, names an agent added). If nothing in it is the human's, keep is false: they only \
asked a question (\"怎麼分辨？\", \"可以做 X 嗎？\"), only complained (\"太醜\", \"看不懂\", \"不能 X 了\") without saying what they want \
instead, left it to an agent (\"你看要不要\"), or asked for a one-time fix. own is true when the human's message itself says what they want (in whatever few words), \
and false when it only says yes to what the proposal says. Write in the language the human writes in.

Answer with only a JSON object, nothing around it: {{\"decisions\": [{{\"i\": 0, \"keep\": true, \"own\": false, \"text\": \"…\"}}]}}, one for each.

{}",
        list.join("\n\n")
    ))
}

/// The answer to `hold_prompt` put into the draft: texts trimmed, those not kept made proposals
/// (at the proposal's message when it is in the chapter). Returns (trimmed, dropped).
fn hold_apply(draft: &mut Draft, text: &str) -> Result<(usize, usize), String> {
    #[derive(serde::Deserialize)]
    struct Held {
        i: usize,
        keep: bool,
        /// The human said it themselves: no one else proposed it.
        #[serde(default)]
        own: Value,
        #[serde(default)]
        text: String,
    }
    #[derive(serde::Deserialize)]
    struct Answer {
        decisions: Vec<Held>,
    }
    let (a, b) = (text.find('{').ok_or("no JSON object")?, text.rfind('}').ok_or("no JSON object")?);
    let answer: Answer = serde_json::from_str(&text[a..=b]).map_err(|e| e.to_string())?;
    let (mut trimmed, mut dropped, mut i) = (0, 0, 0);
    for c in &mut draft.chapters {
        let (from, to) = (c.from, c.to);
        for m in c.marks.iter_mut().filter(|m| m.kind == "decision") {
            if let Some(h) = answer.decisions.iter().find(|h| h.i == i) {
                if !h.keep {
                    m.kind = "proposal".into();
                    if let Some(p) = m.proposed_at.filter(|p| *p >= from && *p <= to) {
                        m.at = p;
                    }
                    dropped += 1;
                    i += 1;
                    continue;
                }
                m.own = h.own == true;
                if m.own {
                    m.proposed_at = None;
                }
                if !h.text.trim().is_empty() && h.text.trim() != m.text {
                    m.text = h.text.trim().into();
                    trimmed += 1;
                }
            }
            i += 1;
        }
    }
    Ok((trimmed, dropped))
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

    #[test]
    fn a_decision_keeps_only_files_told_and_who_brought_it_up() {
        let mark = |at, proposed_at, files: &[&str]| Mark { kind: "decision".into(), text: "x".into(), at, proposed_at, agreed_at: Some(at), files: files.iter().map(|f| f.to_string()).collect(), ..Default::default() };
        let mut d = Draft { title: String::new(), summary: String::new(), glossary: vec![], chapters: vec![Chapter { title: "t".into(), desc: String::new(), from: 1, to: 9, marks: vec![mark(2, Some(1), &["src/a.rs", "src/made-up.rs"]), mark(4, Some(3), &[])] }] };
        let card = |seq: u64, paths: &[&str]| -> crate::workspace::Message {
            let changed: Vec<Value> = paths.iter().map(|p| json!({ "path": p, "add": 1, "del": 0 })).collect();
            serde_json::from_value(json!({ "id": format!("m{seq}"), "ts": 1, "from": "a", "seq": seq, "streaming": false, "kind": "changes", "changes": "c", "changed": changed })).unwrap()
        };
        // Another project's file of the same name isn't this one's.
        assert_eq!(files_changed(&[card(3, &["/nowhere/p/src/a.rs", "/nowhere/other/src/b.rs"])], "/nowhere/p"), [(3, vec!["src/a.rs".to_string()])]);
        files_known(&mut d, &[(1, vec!["src/made-up.rs".into()]), (3, vec!["src/a.rs".into(), "src/b.rs".into()])]);
        assert_eq!(d.chapters[0].marks[0].files, ["src/a.rs"]);
        hold_apply(&mut d, r#"{"decisions":[{"i":0,"keep":true,"own":false,"text":"x"},{"i":1,"keep":true,"own":true,"text":"y"}]}"#).unwrap();
        let m = &d.chapters[0].marks;
        assert_eq!((m[0].proposed_at, m[1].proposed_at, m[1].text.as_str()), (Some(1), None, "y"), "their own words: no one else's proposal");
        assert_eq!((m[0].own, m[1].own), (false, true));
        // No answer, or one of another shape, doesn't make it the human's own; the rest of the answer counts.
        hold_apply(&mut d, r#"{"decisions":[{"i":0,"keep":true,"own":"yes","text":"z"},{"i":1,"keep":true}]}"#).unwrap();
        let m = &d.chapters[0].marks;
        assert_eq!((m[0].own, m[0].text.as_str(), m[1].own), (false, "z", false));
    }

    #[test]
    fn a_decision_is_held_to_the_humans_words() {
        let mark = |kind: &str, text: &str, at, proposed_at| Mark { kind: kind.into(), text: text.into(), at, proposed_at, agreed_at: Some(at), ..Default::default() };
        let mut d = Draft { title: "t".into(), summary: "s".into(), glossary: vec![], chapters: vec![Chapter { title: "c".into(), desc: String::new(), from: 1, to: 9, marks: vec![mark("decision", "引用後不跳 toast，改在檔名旁顯示計數", 4, None), mark("todo", "x", 5, None), mark("decision", "由 daemon 分配正反方", 7, Some(6))] }] };
        let words = |n: u64| Some(format!("#{n} human: …"));
        let ask = hold_prompt(&d, &words).unwrap();
        assert!(ask.contains("0. 引用後不跳 toast") && ask.contains("1. 由 daemon 分配正反方") && ask.contains("The proposal it answered: #6"));
        let got = hold_apply(&mut d, r#"{"decisions":[{"i":0,"keep":true,"text":"引用後不跳 toast"},{"i":1,"keep":false,"text":""}]}"#).unwrap();
        assert_eq!(got, (1, 1));
        let marks: Vec<(&str, &str, u64)> = d.chapters[0].marks.iter().map(|m| (m.kind.as_str(), m.text.as_str(), m.at)).collect();
        assert_eq!(marks, vec![("decision", "引用後不跳 toast", 4), ("todo", "x", 5), ("proposal", "由 daemon 分配正反方", 6)]);
        assert!(hold_prompt(&Draft { chapters: vec![], ..d.clone() }, &words).is_none());
    }

    fn chat(hub: &Hub, panel: &str, n: u64) {
        let member: Member = serde_json::from_value(json!({"id":"a","alias":"claude","kind":"claude"})).unwrap();
        hub.with_ws(panel, |ws| ws.members.push(member));
        for i in 1..=n {
            let from = if i % 2 == 0 { "a" } else { "you" };
            hub.push_msg(panel, msg(from, Body::Text { text: format!("第 {i} 則 Starlark") }, false));
        }
    }

    #[tokio::test]
    async fn a_chat_put_away_whole_is_not_empty_and_a_waiting_draft_is_saved_on_close() {
        let hub = Hub::new();
        let panel = crate::model::new_id();
        let project = crate::model::new_id();
        chat(&hub, &panel, 4);
        hub.recap_clear(&panel, &project, "", None, false, false, "/tmp".into()).await.unwrap();
        hub.with_ws(&panel, |ws| ws.members.clear());
        // No agents and no messages left, but a recap: kept among the closed, not deleted.
        assert!(!hub.chat_is_empty(&panel));
        let draft = Draft { title: "t".into(), summary: "s".into(), chapters: vec![Chapter { title: "c".into(), desc: String::new(), from: 1, to: 4, marks: vec![] }], glossary: vec![] };
        hub.making(&panel, |p| *p = Some(Pending { id: 1, from: 1, to: 4, project: project.clone(), draft: Some(draft), ..Default::default() }));
        hub.close_panel(&panel, false).await;
        assert!(hub.making(&panel, |p| p.is_none()));
        assert_eq!(recaps::index(&project)[0].draft.title, "t");
    }

    #[tokio::test]
    async fn what_was_put_away_can_still_be_answered() {
        let hub = Hub::new();
        let (panel, project) = (crate::model::new_id(), crate::model::new_id());
        chat(&hub, &panel, 12);
        let id = hub.with_ws(&panel, |ws| ws.messages.iter().find(|m| m.seq == 6).unwrap().id.clone());
        hub.recap_clear(&panel, &project, "主聊天", Some(8), false, false, "/tmp".into()).await.unwrap();
        hub.send(&panel, "發".into(), "/tmp".into(), None, Some(&id), Some("要發嗎？"), vec![], vec![], vec![], None, vec![], vec![], &[]).await.unwrap();
        let r = hub.with_ws(&panel, |ws| ws.messages.iter().rev().find(|m| m.from == "you").and_then(|m| m.reply_to.clone())).unwrap();
        assert_eq!((r.msg, r.quote.as_str()), (id, "要發嗎？"));
        assert!(r.text.contains("第 6 則"));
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
        assert!(hub.not_in_memory(&panel).unwrap().contains("from=1,"), "put away but not summed up: not in the memory yet");
        let (news, last) = hub.recap_news(&panel, "a").unwrap();
        assert!(news.contains("#1–#8") && news.contains("recap 1") && !news.contains("Chapters"), "{news}");
        hub.with_ws(&panel, |ws| ws.recaps_told.insert("a".into(), last));
        let line = hub.with_ws(&panel, |ws| ws.ref_line(&crate::workspace::OutputRef { kind: crate::workspace::RefKind::Recap, id: "1".into(), item: None, title: String::new(), rev: None, now: None }));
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
                Chapter { title: "決定".into(), desc: String::new(), from: 5, to, marks: vec![Mark { kind: "decision".into(), text: "用 Starlark".into(), at: 6, agreed_at: Some(6), ..Default::default() }] },
            ],
            glossary: vec![Term { name: "Starlark".into(), desc: "範本語言".into(), aliases: vec![], sources: vec![format!("{panel}:6")] }],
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
        // On entry the Wiki is only an index line (numbers and when), never its decisions or chapters.
        let guide = hub.entry_guide(&panel, "new", Some(12));
        assert!(!guide.contains("Starlark") && !guide.contains("Other"), "{guide}");
        assert!(guide.contains("up to #8") && guide.contains("from=9,"), "where the memory ends: {guide}");
        let index = hub.memory_index(&panel, &project).unwrap();
        assert!(index.starts_with("[Recursion] Memory index:") && index.contains("Wiki:") && index.contains("decisions (updated") && !index.contains("Starlark"), "{index}");
        assert!(hub.wiki_tool(&panel, "new", &json!({"chapter":"Other"})).unwrap().contains("Starlark"));
        // A term by its name, and the list; a search any of whose words may match.
        assert!(hub.wiki_tool(&panel, "new", &json!({"term":"starlark"})).unwrap().starts_with("# Term: Starlark"));
        assert!(hub.wiki_tool(&panel, "new", &json!({"term":"?"})).unwrap().contains("Starlark"));
        let any = hub.wiki_tool(&panel, "new", &json!({"query":"沒有這個字 Starlark"})).unwrap();
        assert!(!any.starts_with("No decision"), "{any}");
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
        let gone = hub.with_ws(&panel, |ws| ws.resolve_ref(&crate::workspace::OutputRef { kind: crate::workspace::RefKind::Recap, id: "1".into(), item: None, title: String::new(), rev: None, now: None }));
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

    fn text(seq: u64, from: &str, ts: u64, t: &str) -> crate::workspace::Message {
        let mut m = msg(from, Body::Text { text: t.into() }, false);
        m.seq = seq;
        m.ts = ts;
        m
    }

    #[test]
    fn a_long_stretch_is_cut_into_parts_at_the_humans_pauses() {
        let ms: Vec<_> = (1..=1000u64).map(|i| text(i, if i % 5 == 0 { "you" } else { "a" }, i * 1000 + if i == 340 { 5_000_000 } else { 0 }, "x")).collect();
        let refs: Vec<&crate::workspace::Message> = ms.iter().collect();
        let p = parts(&refs);
        assert_eq!(p.len(), 3, "{p:?}");
        assert_eq!((p[0].0, p[2].1), (0, 1000));
        assert!(p.windows(2).all(|w| w[0].1 == w[1].0));
        // The cut near a third goes before the human's message after the long pause (#340, index 339).
        assert_eq!(p[0].1, 339);
        assert!(p.iter().all(|&(a, _)| refs[a].from == "you" || a == 0) && p.iter().all(|&(a, b)| b > a));
        let short: Vec<&crate::workspace::Message> = ms[..300].iter().collect();
        assert_eq!(parts(&short), vec![(0, 300)]);
    }

    #[test]
    fn the_names_that_come_up_most_are_found() {
        let ms = [
            text(1, "you", 1, "看一下 `chat_read` 和 recap-ui，還有 #55"),
            text(2, "a", 2, "chat_read 讀得到。GPUI 不遷移，The end."),
            text(3, "a", 3, "`chat_read` 跟 recap-ui 都好了，#55 關掉；「回顧」也做了"),
            text(4, "you", 4, "「回顧」很好，GPUI 再說"),
        ];
        let c = candidate_terms(ms.iter());
        let get = |w: &str| c.iter().find(|(n, _)| n == w).map(|(_, n)| *n);
        assert_eq!(get("chat_read"), Some(3));
        assert_eq!((get("recap-ui"), get("#55"), get("GPUI"), get("回顧")), (Some(2), Some(2), Some(2), Some(2)));
        assert_eq!(get("The"), None);
    }

    #[test]
    fn a_version_in_a_title_is_one_its_messages_name() {
        assert_eq!(versions("0.1.44/0.1.45 發版與 #40"), vec!["0.1.44", "0.1.45"]);
        let t = "#10 human: 發 0.1.45\n#11 @a: 好\n  [side thread #1 on \"x\"]\n#20 @a: 0.1.46 發好了";
        assert_eq!(chapter_text(t, 10, 11).contains("0.1.45"), true);
        assert!(!chapter_text(t, 10, 11).contains("0.1.46"));
        let job = Part { a: 10, b: 20, terms_min: 0, transcript: t.into(), files: vec![], cands: vec![] };
        let ch = |from, to, t: &str| Chapter { title: t.into(), desc: format!("d [{from}]"), from, to, marks: vec![] };
        let ok = Draft { title: String::new(), summary: String::new(), chapters: vec![ch(10, 19, "0.1.45 發版"), ch(20, 20, "0.1.46")], glossary: vec![] };
        assert!(part_fits(&ok, &job).is_ok());
        let bad = Draft { chapters: vec![ch(10, 19, "0.1.44/0.1.45 發版"), ch(20, 20, "0.1.46")], ..ok.clone() };
        assert!(part_fits(&bad, &job).unwrap_err().contains("0.1.44"));
        // A desc that tells of a later chapter's message, or of none.
        let mut later = ok.clone();
        later.chapters[0].desc = "發 0.1.46 [20]".into();
        assert!(part_fits(&later, &job).unwrap_err().contains("[20]"));
        later.chapters[0].desc = "發 0.1.45".into();
        assert!(part_fits(&later, &job).unwrap_err().contains("names no message"));
        assert_eq!(cites("合併 [1611]、發 0.1.48 [1646]；#40"), vec![1611, 1646]);
    }

    #[test]
    fn the_parts_terms_come_together_once_each() {
        let t = |n: &str, s: &[&str]| Term { name: n.into(), desc: "d".into(), aliases: vec![], sources: s.iter().map(|x| x.to_string()).collect() };
        let ms = [text(1, "you", 1, "GPUI chat_read"), text(2, "a", 2, "chat_read"), text(3, "a", 3, "see c71c402")];
        let refs: Vec<&crate::workspace::Message> = ms.iter().collect();
        let g = merge_terms(vec![t("GPUI", &["c:1"]), t("chat_read", &["c:2", "c:3"]), t("gpui", &["c:9", "c:1"]), t("c71c402", &["c:3"])], &refs, 30);
        assert_eq!(g.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["chat_read", "GPUI"], "most talked about first, no hashes");
        let gpui = g.iter().find(|x| x.name == "GPUI").unwrap();
        assert_eq!(gpui.sources, vec!["c:1", "c:9"]);
    }

    #[test]
    fn the_writers_answer_is_read_even_in_a_code_block() {
        let d = parse_draft("Here it is:\n```json\n{\"title\":\"t\",\"summary\":\"s\",\"chapters\":[{\"title\":\"c\",\"from\":1,\"to\":2}]}\n```").unwrap();
        assert_eq!((d.title.as_str(), d.chapters[0].to), ("t", 2));
        assert!(parse_draft("no json here").is_err());
        let job = Part { a: 3, b: 9, terms_min: 0, transcript: "#3 human: hi".into(), files: vec![], cands: vec![("recap-ui".into(), 4)] };
        let p = part_prompt("chat1", 3, 9, &job, true, &["Starlark".into()]);
        assert!(p.contains("#3–#9") && p.contains("chat1:N") && p.contains("Starlark") && p.contains("#3 human: hi") && p.contains("recap-ui (4)"));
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

