//! Putting a stretch of a chat away as a recap (#55): the chat side of recaps.rs. The human picks
//! where it ends, an agent writes the draft (`recap_write`), the human looks it over, and then the
//! messages leave the chat for good. Agents keep what they remember; each is told once, at its next
//! turn, what was put away and where to read it.

use super::threads::Start;
use super::{Hub, MemberStatus};
use crate::recaps::{self, Draft, Recap, RecapRef};
use crate::workspace::{now_ms, AgentKind, Body};
use crate::tr;
use serde_json::{json, Value};
use std::sync::Arc;

/// Tries a writer gets to hand in a draft that fits, told what to fix after each.
const WRITE_TRIES: usize = 3;
/// The model a Claude writer runs on, whatever the agent's own: the draft is a read and a summary.
const WRITER_MODEL: &str = "sonnet";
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
    /// The recap being made in a chat, kept with the chat (a draft costs minutes and money: it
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

    /// Start a recap of everything after the last one up to message `upto`.
    pub fn recap_start(&self, panel: &str, upto: u64, writer: Option<String>, compact: bool) -> Result<(u64, u64), String> {
        self.recap_quiet(panel)?;
        let (from, ok) = self.with_ws(panel, |ws| {
            let after = ws.recaps.last().map(|r| r.to + 1).unwrap_or(0);
            let from = ws.messages.iter().map(|m| m.seq).filter(|s| *s >= after).min().unwrap_or(after);
            (from, ws.messages.iter().any(|m| m.seq == upto && !m.streaming))
        });
        if !ok || upto < from {
            return Err(tr!("recap.err.where"));
        }
        let writer = writer.filter(|w| self.with_ws(panel, |ws| ws.members.iter().any(|m| m.id == *w)));
        self.making(panel, |p| *p = Some(Pending { from, to: upto, writer: writer.clone(), compact, since: crate::workspace::now_ms(), ..Default::default() }));
        self.emit(json!({ "t": "recap_pending", "panel": panel, "from": from, "to": upto, "writer": writer, "compact": compact, "since": crate::workspace::now_ms() }));
        Ok((from, upto))
    }

    /// The recap being made, if any: its range and who was asked to write it.
    pub fn recap_pending(&self, panel: &str) -> Option<(u64, u64, Option<String>)> {
        self.making(panel, |p| p.as_ref().map(|p| (p.from, p.to, p.writer.clone())))
    }

    /// A draft for the recap being made (an agent's `recap_write`): checked, kept, shown to the human.
    pub fn recap_draft(&self, panel: &str, by: &str, draft: Draft) -> Result<(), String> {
        let (from, to, _) = self.recap_pending(panel).ok_or_else(|| tr!("recap.err.none"))?;
        recaps::validate(&draft, panel, from, to)?;
        self.recap_sources_say(panel, &draft)?;
        self.making(panel, |p| {
            if let Some(p) = p.as_mut() {
                p.draft = Some(draft.clone());
                p.error = None;
            }
        });
        let alias = self.alias_of(panel, by).unwrap_or_default();
        self.emit(json!({ "t": "recap_draft", "panel": panel, "from": from, "to": to, "by": alias, "draft": draft }));
        Ok(())
    }

    /// Each glossary name is in the messages given as its sources (as written, any case): a
    /// source that doesn't mention it was made up. All that don't, in one error.
    fn recap_sources_say(&self, panel: &str, draft: &Draft) -> Result<(), String> {
        let bad = self.recap_unsaid(panel, draft);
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

    /// (term, source) pairs whose message doesn't contain the term's name.
    fn recap_unsaid(&self, panel: &str, draft: &Draft) -> Vec<(String, String)> {
        self.with_ws(panel, |ws| {
            let mut bad = Vec::new();
            for t in &draft.glossary {
                let name = t.name.to_lowercase();
                for src in &t.sources {
                    let seq = src.rsplit(':').next().and_then(|n| n.parse::<u64>().ok());
                    // The writer cites a side thread by the message it is about: what was said there counts too.
                    let says = seq.and_then(|n| ws.messages.iter().find(|m| m.seq == n)).is_some_and(|m| {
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

    /// The draft without the sources that don't name their term, and without terms left with none:
    /// what is kept of a writer's last try rather than nothing.
    fn recap_drop_unsaid(&self, panel: &str, mut draft: Draft) -> Draft {
        let bad = self.recap_unsaid(panel, &draft);
        for t in &mut draft.glossary {
            t.sources.retain(|s| !bad.iter().any(|(n, b)| n == &t.name && b == s));
        }
        draft.glossary.retain(|t| !t.sources.is_empty());
        draft
    }

    /// Start a recap and have its draft written: by `writer`, or else the agent that has the most
    /// of the chat in mind. It writes in a fork of its own conversation, so it remembers these
    /// messages and the chat's conversation is left as it was; it answers with the draft as JSON
    /// and is told what to fix until the draft fits.
    pub async fn recap_begin(self: &Arc<Self>, panel: &str, project: &str, upto: Option<u64>, writer: Option<String>, compact: bool, cwd: String) -> Result<(), String> {
        let task_panel = panel.to_string();
        // No message given: everything so far (the latest finished message).
        let upto = match upto {
            Some(n) => n,
            None => self.with_ws(panel, |ws| ws.messages.iter().rev().find(|m| !m.streaming).map(|m| m.seq)).ok_or_else(|| tr!("recap.err.where"))?,
        };
        // It starts afresh and reads the messages, so any agent will do: a Claude one first (on WRITER_MODEL).
        let writer = writer.or_else(|| self.with_ws(panel, |ws| ws.members.iter().max_by_key(|m| m.kind == AgentKind::Claude).map(|m| m.id.clone())));
        let writer = writer.ok_or_else(|| tr!("recap.err.noWriter"))?;
        self.recap_start(panel, upto, Some(writer), compact)?;
        self.making(panel, |p| {
            if let Some(p) = p.as_mut() {
                p.project = project.to_string();
            }
        });
        let hub = self.clone();
        let (panel, project) = (panel.to_string(), project.to_string());
        let task = tokio::spawn(async move {
            if let Err(e) = hub.recap_write_draft(&panel, &project, &cwd).await {
                let e = writer_error(&e);
                hub.making(&panel, |p| {
                    if let Some(p) = p.as_mut() {
                        p.error = Some(e.clone());
                    }
                });
                hub.emit(json!({ "t": "recap_error", "panel": panel, "error": e }));
            }
        });
        // Cancelling stops the writer (its process goes with the task), not just its answer.
        if let Some(old) = self.rt(&task_panel, |r| r.recap_task.replace(task.abort_handle())) {
            old.abort();
        }
        Ok(())
    }

    async fn recap_write_draft(self: &Arc<Self>, panel: &str, project: &str, cwd: &str) -> Result<(), String> {
        let (from, to, writer) = self.recap_pending(panel).ok_or_else(|| tr!("recap.err.none"))?;
        let mut m = writer.and_then(|w| self.with_ws(panel, |ws| ws.members.iter().find(|m| m.id == w).cloned())).ok_or_else(|| tr!("recap.err.noWriter"))?;
        if m.kind == AgentKind::Claude {
            m.model = Some(WRITER_MODEL.into());
        }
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
            ws.messages.iter().filter(|x| x.seq >= from && x.seq <= to && !x.streaming).flat_map(|x| said(x, &names).into_iter().chain(thread(x))).collect::<Vec<_>>().join("\n")
        });
        let mut known = recaps::known_terms(project);
        known.truncate(KNOWN_MAX);
        let mut ask = write_prompt(panel, from, to, &known, &transcript);
        let env = self.env().await;
        let dir = if std::path::Path::new(cwd).is_dir() { cwd.to_string() } else { dirs::home_dir().unwrap_or_default().to_string_lossy().to_string() };
        let mut fork: Option<String> = None;
        let mut last = String::new();
        for tryn in 1..=WRITE_TRIES {
            self.making(panel, |p| {
                if let Some(p) = p.as_mut().filter(|p| p.from == from && p.to == to) {
                    p.tries = tryn as u32;
                }
            });
            self.emit(json!({ "t": "recap_writing", "panel": panel, "by": m.alias, "try": tryn }));
            // A new conversation, not a fork of the writer's: its own memory would be read again at full price.
            let start = fork.as_deref().map_or(Start::Fresh, Start::Resume);
            let turn = async {
                match m.kind {
                    AgentKind::Claude => super::threads::claude_turn(&env, &self.accounts, &m, start, &dir, &ask).await,
                    AgentKind::Codex => super::threads::codex_turn(&env, &self.accounts, &m, start, &dir, &ask).await,
                }
            };
            let (text, sid) = tokio::time::timeout(WRITE_TIMEOUT, turn).await.map_err(|_| tr!("recap.err.timeout", min = WRITE_TIMEOUT.as_secs() / 60))??;
            fork = Some(sid);
            // Cancelled, or started again over another stretch, meanwhile.
            if self.recap_pending(panel).map(|(a, b, _)| (a, b)) != Some((from, to)) {
                return Ok(());
            }
            last = match parse_draft(&text) {
                Err(e) => format!("That was not the JSON object asked for ({e})."),
                Ok(mut d) => {
                    // What can be set right without asking again is: chapters with a gap or an overlap
                    // between them, a mark filed under the wrong
                    // chapter, and glossary sources that don't name their term (a try costs a
                    // minute and a re-read of everything).
                    recaps::settle_chapters(&mut d, from, to);
                    recaps::settle_marks(&mut d);
                    let d = self.recap_drop_unsaid(panel, d);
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

    /// A screen opening the chat (again): what it should show of the recap being made, which it
    /// may have missed while it was away.
    pub fn recap_resend(&self, panel: &str) {
        // None (a restart forgets it): a screen still showing one drops it.
        let Some(p) = self.making(panel, |p| p.clone()) else {
            self.emit(json!({ "t": "recap_pending", "panel": panel, "from": null, "to": null }));
            return;
        };
        self.emit(json!({ "t": "recap_pending", "panel": panel, "from": p.from, "to": p.to, "writer": p.writer, "compact": p.compact, "since": p.since }));
        let by = p.writer.as_deref().and_then(|w| self.alias_of(panel, w)).unwrap_or_default();
        if let Some(d) = &p.draft {
            self.emit(json!({ "t": "recap_draft", "panel": panel, "from": p.from, "to": p.to, "by": by, "draft": d }));
        } else if let Some(e) = &p.error {
            self.emit(json!({ "t": "recap_error", "panel": panel, "error": e }));
        } else if p.tries > 0 {
            self.emit(json!({ "t": "recap_writing", "panel": panel, "by": by, "try": p.tries }));
        }
    }

    pub fn recap_cancel(&self, panel: &str) {
        if let Some(task) = self.rt(panel, |r| r.recap_task.take()) {
            task.abort();
        }
        if self.making(panel, |p| p.take()).is_some() {
            self.emit(json!({ "t": "recap_pending", "panel": panel, "from": null, "to": null }));
        }
    }

    /// Put the messages away with the human's final draft: files first, then out of the chat.
    pub async fn recap_commit(self: &Arc<Self>, panel: &str, project: &str, chat_label: &str, draft: Draft, cwd: String) -> Result<RecapRef, String> {
        let pending = self.making(panel, |p| p.clone()).ok_or_else(|| tr!("recap.err.none"))?;
        let (from, to) = (pending.from, pending.to);
        recaps::validate(&draft, panel, from, to)?;
        self.recap_quiet(panel)?;
        let (msgs, names) = self.with_ws(panel, |ws| (ws.messages.iter().filter(|m| m.seq >= from && m.seq <= to).cloned().collect::<Vec<_>>(), ws.names()));
        let threads: Vec<crate::workspace::Thread> = self.with_ws(panel, |ws| ws.threads.iter().filter(|t| msgs.iter().any(|m| m.id == t.msg)).cloned().collect());
        if msgs.is_empty() {
            return Err(tr!("recap.err.where"));
        }
        let by = pending.draft.as_ref().and(pending.writer.as_deref()).and_then(|w| self.alias_of(panel, w)).unwrap_or_default();
        let id = recaps::index(project).iter().map(|r| r.id).max().unwrap_or(0) + 1;
        let recap = Recap {
            v: 1,
            id,
            kind: "recap".into(),
            project: project.into(),
            chat: panel.into(),
            chat_label: chat_label.into(),
            from,
            to,
            count: msgs.len(),
            start: msgs.first().map(|m| m.ts).unwrap_or(0),
            end: msgs.last().map(|m| m.ts).unwrap_or(0),
            created: now_ms(),
            by,
            draft,
        };
        recaps::store(&recap, &msgs, &threads, &names)?;
        let r = RecapRef { id, project: project.into(), from, to, title: recap.draft.title.clone() };
        self.with_ws(panel, |ws| {
            ws.messages.retain(|m| m.seq > to);
            ws.recaps.push(r.clone());
        });
        self.making(panel, |p| *p = None);
        self.mark_dirty(panel);
        self.emit(self.snapshot(panel));
        self.emit(json!({ "t": "recap_pending", "panel": panel, "from": null, "to": null }));
        if pending.compact {
            let ids: Vec<String> = self.with_ws(panel, |ws| ws.members.iter().filter(|m| m.cli_session_id.is_some()).map(|m| m.id.clone()).collect());
            for m in ids {
                if let Err(e) = self.compact(panel, &m, cwd.clone()).await {
                    tracing::warn!(panel, member = m, error = e, "compact after recap");
                }
            }
        }
        Ok(r)
    }

    /// The `recap_write` MCP tool: an agent hands in (or rewrites) the draft of the recap being made.
    pub fn recap_tool(&self, panel: &str, member: &str, args: &Value) -> Result<String, String> {
        let (from, to, _) = self.recap_pending(panel).ok_or_else(|| tr!("recap.err.none"))?;
        let draft: Draft = serde_json::from_value(args.clone()).map_err(|e| format!("not a draft: {e}"))?;
        self.recap_draft(panel, member, draft)?;
        Ok(format!("Draft for #{from}–#{to} handed in; the human looks it over before the messages are put away."))
    }

    /// What an agent hasn't been told yet about recaps of this chat, for the top of its next turn,
    /// and the last recap's id (to mark it told once the turn is delivered).
    pub(super) fn recap_news(&self, panel: &str, member: &str) -> Option<(String, u64)> {
        let (refs, told) = self.with_ws(panel, |ws| (ws.recaps.clone(), ws.recaps_told.get(member).copied().unwrap_or(0)));
        let new: Vec<&RecapRef> = refs.iter().filter(|r| r.id > told).collect();
        let last = new.last()?.id;
        let mut text = String::new();
        for r in new {
            let full = recaps::index(&r.project).into_iter().find(|x| x.id == r.id);
            text.push_str(&format!(
                "[Recursion] Messages #{}–#{} of this chat were put away as recap {} \"{}\": they are no longer in the chat and the human no longer sees them there. What you remember of them still holds. Read them with chat_read (their numbers work as before), or the file {}.\n",
                r.from,
                r.to,
                r.id,
                r.title,
                recaps::dir(&r.project).join(format!("{}.md", r.id)).display()
            ));
            if let Some(full) = full {
                text.push_str(&format!("Summary: {}\nChapters:\n", full.draft.summary));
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
        }
        Some((text, last))
    }

    /// Messages of this chat put away in its recaps, for `chat_read`: those that may fall in
    /// `from`–`to` (all of them with no range).
    pub(super) fn recap_messages(&self, panel: &str, range: Option<(u64, u64)>) -> Vec<crate::workspace::Message> {
        let refs = self.with_ws(panel, |ws| ws.recaps.clone());
        let mut out = Vec::new();
        for r in refs.iter().filter(|r| range.is_none_or(|(a, b)| r.to >= a && r.from <= b)) {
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

    #[tokio::test]
    async fn a_recap_puts_messages_away_and_they_still_read() {
        let hub = Hub::new();
        let panel = crate::model::new_id();
        let project = crate::model::new_id();
        let member: Member = serde_json::from_value(json!({"id":"a","alias":"claude","kind":"claude"})).unwrap();
        hub.with_ws(&panel, |ws| ws.members.push(member));
        for i in 1..=12 {
            let from = if i % 2 == 0 { "a" } else { "you" };
            hub.push_msg(&panel, msg(from, Body::Text { text: format!("第 {i} 則 Starlark") }, false));
        }

        assert!(hub.recap_start(&panel, 99, None, false).is_err(), "not a message");
        assert_eq!(hub.recap_start(&panel, 8, Some("a".into()), false).unwrap(), (1, 8));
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
        made_up.glossary[0].name = "第 6 則".into();
        made_up.glossary[0].sources = vec![format!("{panel}:5")];
        let e = hub.recap_draft(&panel, "a", made_up).unwrap_err();
        assert!(e.contains("\"第 6 則\" is not in"), "a source has to name it: {e}");
        let mut both = draft(8);
        both.glossary[0].name = "第 6 則".into();
        both.glossary[0].sources = vec![format!("{panel}:5"), format!("{panel}:6")];
        let kept = hub.recap_drop_unsaid(&panel, both);
        assert_eq!(kept.glossary[0].sources, vec![format!("{panel}:6")], "the last try keeps what holds");
        // A side thread on #6 counts as #6 for the glossary; it goes into the file under it.
        let six = hub.with_ws(&panel, |ws| ws.messages.iter().find(|m| m.seq == 6).unwrap().id.clone());
        let thread: crate::workspace::Thread = serde_json::from_value(json!({"id":"t1","num":1,"msg":six,"quote":"第 6 則","agent":"a","updated":0,
            "messages":[{"from":"you","text":"要不要學 Graphiti？","ts":0},{"from":"a","text":"先學它的資料模型","ts":0}]})).unwrap();
        hub.with_ws(&panel, |ws| ws.threads.push(thread));
        let mut via_thread = draft(8);
        via_thread.glossary.push(Term { name: "Graphiti".into(), desc: "時間軸知識圖譜".into(), sources: vec![format!("{panel}:6")] });
        hub.recap_draft(&panel, "a", via_thread).unwrap();
        hub.recap_draft(&panel, "a", draft(8)).unwrap();
        let r = hub.recap_commit(&panel, &project, "主聊天", draft(8), "/tmp".into()).await.unwrap();
        assert_eq!((r.from, r.to), (1, 8));

        // It can be referenced in a message: the agents are told what it is and how to read it.
        let r_ref = crate::workspace::OutputRef { kind: crate::workspace::RefKind::Recap, id: r.id.to_string(), item: None, title: String::new() };
        let (resolved, line) = hub.with_ws(&panel, |ws| (ws.resolve_ref(&r_ref), ws.ref_line(&r_ref)));
        assert_eq!(resolved.map(|x| x.title), Some("Starlark 討論".to_string()));
        assert!(line.contains("recap 1") && line.contains("#1–#8") && line.contains("chat_read"), "{line}");

        // Out of the chat, into the files.
        let left: Vec<u64> = hub.with_ws(&panel, |ws| ws.messages.iter().map(|m| m.seq).collect());
        assert_eq!(left, vec![9, 10, 11, 12]);
        let index = recaps::index(&project);
        assert_eq!((index.len(), index[0].count, index[0].by.as_str()), (1, 8, "claude"));
        let md = std::fs::read_to_string(recaps::dir(&project).join(format!("{}.md", r.id))).unwrap();
        assert!(md.contains("## 2. 決定（#5–#8）") && md.contains("### #6 @claude") && md.contains("第 6 則"), "{md}");
        assert!(md.contains("#### 討論串 #1（關於 #6）") && md.contains("- human · ") && md.contains("要不要學 Graphiti？"), "{md}");
        assert_eq!(recaps::messages(&project, r.id).unwrap().len(), 8);

        // chat_read reads them as before; the latest stay where they are.
        let read = |a: Value| hub.chat_tool(&panel, &a).unwrap();
        assert!(read(json!({"around": 3, "radius": 0})).starts_with("#3 human: 第 3 則"));
        assert_eq!(read(json!({"from": 6, "to": 10})).lines().count(), 5, "across the recap's end");
        assert_eq!(read(json!({"query": "第 1"})).lines().count(), 4, "1, 10, 11, 12");
        assert_eq!(read(json!({"last": 2})).lines().count(), 2);

        // Told once, at the next turn.
        let (news, last) = hub.recap_news(&panel, "a").unwrap();
        assert!(news.contains("#1–#8") && news.contains("Starlark 討論") && news.contains("[decision] 用 Starlark (#6)"), "{news}");
        hub.with_ws(&panel, |ws| ws.recaps_told.insert("a".into(), last));
        assert!(hub.recap_news(&panel, "a").is_none());

        // The next one starts where this one ended.
        assert_eq!(hub.recap_start(&panel, 10, None, false).unwrap(), (9, 10));
        hub.recap_cancel(&panel);
        assert!(hub.recap_pending(&panel).is_none());
        let _ = std::fs::remove_dir_all(recaps::dir(&project));
    }

    #[tokio::test]
    async fn a_recap_being_made_outlives_a_restart_and_holds_its_messages() {
        let hub = Hub::new();
        let panel = crate::model::new_id();
        let project = crate::model::new_id();
        for i in 1..=6 {
            hub.push_msg(&panel, msg("you", Body::Text { text: format!("第 {i} 則") }, false));
        }
        hub.recap_start(&panel, 4, None, false).unwrap();
        hub.making(&panel, |p| p.as_mut().unwrap().project = project.clone());

        // Going back to a message it takes would take it away under the writer.
        let third = hub.with_ws(&panel, |ws| ws.messages[2].id.clone());
        let e = hub.rewind(&panel, &third, "again".into(), "/tmp".into(), None, vec![], vec![]).await.unwrap_err();
        assert!(e.contains("#1") && e.contains("#4"), "{e}");

        // Saved with the chat: read back, a writer cut short says so; a written draft stays.
        let saved: crate::workspace::Workspace = serde_json::from_value(hub.with_ws(&panel, |ws| serde_json::to_value(&*ws).unwrap())).unwrap();
        let mut back = saved.clone();
        recaps::settle(&panel, &mut back);
        let m = back.recap_making.clone().unwrap();
        assert_eq!((m.from, m.to), (1, 4));
        assert!(m.error.is_some() && m.draft.is_none(), "cut short: {m:?}");
        let mut with_draft = saved.clone();
        with_draft.recap_making.as_mut().unwrap().draft = Some(Draft { title: "t".into(), summary: "s".into(), chapters: vec![], glossary: vec![] });
        recaps::settle(&panel, &mut with_draft);
        assert!(with_draft.recap_making.unwrap().error.is_none(), "a written draft is kept as it was");

        // Its files were written but the chat wasn't saved after: the messages leave on the way back.
        let r = Recap { v: 1, id: 1, kind: "recap".into(), project: project.clone(), chat: panel.clone(), chat_label: String::new(), from: 1, to: 4, count: 4, start: 0, end: 0, created: 0, by: String::new(), draft: Draft { title: "t".into(), summary: "s".into(), chapters: vec![], glossary: vec![] } };
        let msgs: Vec<_> = saved.messages.iter().filter(|m| m.seq <= 4).cloned().collect();
        recaps::store(&r, &msgs, &[], &Default::default()).unwrap();
        let mut half = saved.clone();
        recaps::settle(&panel, &mut half);
        assert!(half.recap_making.is_none());
        assert_eq!(half.messages.iter().map(|m| m.seq).collect::<Vec<_>>(), vec![5, 6]);
        assert_eq!(half.recaps.len(), 1);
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
}
