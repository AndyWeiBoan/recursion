//! The human's 👍 / 👎 / ↻ under an agent's answer (a turn, named by its first message).
//!
//! 👍 says the answer is right: what it settles is put in the project's Wiki at once, as the
//! human's (a decisions::Fix "pin", which sorting the Wiki again doesn't touch), in a sentence or
//! three a model writes from it, each with words of the answer checked to be there. Taken back,
//! those entries go ("unpin").
//! 👎 says something in it is wrong: what the human says about it goes to that agent, quoting the
//! answer, and the answer is doubted (agents/doubt.rs), so a Wiki entry it led to is checked.
//! ↻ asks the same agent to answer again: a message of the human's, to it alone, quoting its
//! answer; the earlier one stays in the chat.
//! Nothing of this leaves the computer.

use super::Hub;
use crate::decisions::{self, Fix};
use crate::i18n::tr;
use crate::workspace::{now_ms, Body, Message, Rating};
use serde_json::json;
use std::sync::{Arc, Mutex};

/// How much of the answer the model reads to say what it settles.
const READ: usize = 6000;
/// At most this many entries from one answer.
const MOST: usize = 3;
/// Words copied from the answer must be at least this long to count.
const QUOTE_MIN: usize = 6;

impl Hub {
    /// The messages of the turn starting at `head`: its agent's, from there to its next turn.
    fn turn_of(&self, panel: &str, head: &str) -> Vec<Message> {
        self.with_ws(panel, |ws| {
            let Some(i) = ws.messages.iter().position(|m| m.id == head) else { return vec![] };
            let from = ws.messages[i].from.clone();
            let mut out = vec![ws.messages[i].clone()];
            for m in &ws.messages[i + 1..] {
                if m.from != from {
                    continue;
                }
                if m.turn || m.run.is_some() || (matches!(m.body, Body::Text { .. }) && m.from_thread.is_some()) {
                    break;
                }
                out.push(m.clone());
            }
            out
        })
    }

    fn set_rating(&self, panel: &str, msg: &str, f: impl FnOnce(&mut Option<Rating>)) {
        self.with_ws(panel, |ws| {
            let at = ws.ratings.iter().position(|r| r.msg == msg);
            let mut r = at.map(|i| ws.ratings.remove(i));
            f(&mut r);
            if let Some(r) = r {
                ws.ratings.push(r);
            }
        });
        self.mark_dirty(panel);
        self.emit(self.snapshot(panel));
    }

    /// 👍 (`Some(true)`), 👎 (`Some(false)`, with what is wrong), or neither (`None`).
    pub async fn rate(self: &Arc<Self>, panel: &str, msg: &str, up: Option<bool>, note: String, cwd: String) -> Result<(), String> {
        let turn = self.turn_of(panel, msg);
        let head = turn.first().ok_or_else(|| tr!("rate.err.gone"))?.clone();
        if head.from == "you" || head.from == "system" {
            return Err(tr!("rate.err.notAgent"));
        }
        if turn.iter().any(|m| m.streaming) {
            return Err(tr!("rate.err.busy"));
        }
        let was = self.with_ws(panel, |ws| ws.ratings.iter().find(|r| r.msg == msg).cloned());
        // Whatever it was, its Wiki entries go unless it stays 👍.
        if let Some(w) = was.as_ref().filter(|w| w.up && up != Some(true)) {
            self.unpin(panel, &w.ids);
        }
        match up {
            None => self.set_rating(panel, msg, |r| *r = None),
            Some(true) => {
                if was.as_ref().is_some_and(|w| w.up && w.state != "failed") {
                    return Ok(());
                }
                self.set_rating(panel, msg, |r| *r = Some(Rating { msg: msg.into(), up: true, note: String::new(), time: now_ms(), state: "working".into(), ids: vec![], error: None }));
                let (hub, panel, msg) = (self.clone(), panel.to_string(), msg.to_string());
                tokio::spawn(async move {
                    let done = hub.pin(&panel, &msg, &turn).await;
                    hub.set_rating(&panel, &msg, |r| {
                        // Taken back meanwhile: what it made goes too.
                        let Some(r) = r.as_mut().filter(|r| r.up) else {
                            if let Ok(ids) = &done {
                                hub.unpin(&panel, ids);
                            }
                            return;
                        };
                        match &done {
                            Ok(ids) => (r.state, r.ids, r.error) = ("done".into(), ids.clone(), None),
                            Err(e) => (r.state, r.error) = ("failed".into(), Some(e.clone())),
                        }
                    });
                });
            }
            Some(false) => {
                let note = note.trim().to_string();
                self.set_rating(panel, msg, |r| *r = Some(Rating { msg: msg.into(), up: false, note: note.clone(), time: now_ms(), state: String::new(), ids: vec![], error: None }));
                // Its words, for the doubt and the quote: the last of them (what it ended on).
                let said = turn.iter().rev().find(|m| matches!(m.body, Body::Text { .. })).cloned();
                if let Some(s) = &said {
                    if let Err(e) = self.doubt_mark(panel, &s.id, "", &note, None) {
                        tracing::warn!(panel, error = e, "doubting a 👎 answer");
                    }
                }
                if !note.is_empty() {
                    let alias = self.alias_of(panel, &head.from).unwrap_or_default();
                    let quoted = said.as_ref().map(|s| format!("> ↩#{} @{alias}\n\n", s.seq)).unwrap_or_default();
                    self.send(panel, format!("{quoted}@{alias} {note}"), cwd, None, None, None, vec![], vec![], vec![], None, vec![], vec![], &[]).await?;
                }
            }
        }
        Ok(())
    }

    /// Put what the answer settles in the Wiki, as the human's. Returns the entries made.
    async fn pin(&self, panel: &str, msg: &str, turn: &[Message]) -> Result<Vec<String>, String> {
        let project = self.wiki_project(panel).ok_or_else(|| tr!("rate.err.noWiki"))?;
        let texts: Vec<&Message> = turn.iter().filter(|m| matches!(m.body, Body::Text { .. })).collect();
        let words = |m: &Message| match &m.body {
            Body::Text { text } => text.clone(),
            _ => String::new(),
        };
        let all: String = texts.iter().map(|m| words(m)).collect::<Vec<_>>().join("\n\n");
        if all.trim().is_empty() {
            return Err(tr!("rate.err.noWords"));
        }
        // What it answered: the message before it that wasn't its own.
        let asked = self.with_ws(panel, |ws| {
            let i = ws.messages.iter().position(|m| m.id == msg)?;
            ws.messages[..i].iter().rev().find(|m| m.from != turn[0].from && m.from != "system" && matches!(m.body, Body::Text { .. })).map(|m| (m.seq, words(m)))
        });
        let read: String = all.chars().take(READ).collect();
        let prompt = format!(
            "The human of a chat marked an agent's answer as right (👍). Say what it settles: the decisions, rules or conclusions \
that should hold from now on in this project, so they go in the project's Wiki.

What it answered (#{aseq}): {atext}

The answer:
{read}

Answer with only a JSON object, nothing around it:
{{\"entries\": [{{\"text\": \"…\", \"quote\": \"…\"}}]}}

Rules:
- one to {MOST} entries, the ones that matter most; each one sentence that stands on its own (what, and its scope), in the language \
the answer is in. A finding with no rule in it (\"QAT is clean\") is still one entry: the conclusion.
- quote: words of the answer that say it, copied exactly (at least a few words); it is checked word for word.",
            aseq = asked.as_ref().map(|a| a.0).unwrap_or(0),
            atext = asked.as_ref().map(|a| a.1.chars().take(1500).collect::<String>()).unwrap_or_else(|| "(not found)".into()),
        );
        let squash = |s: &str| s.split_whitespace().collect::<String>();
        let w = self.decisions_writer(panel).await?;
        let run = Mutex::new(super::decide::Run::default());
        let entries: Vec<(String, String, u64)> = self
            .decisions_turn(&w, &prompt, &run, 300, &|_| {}, |v| {
                let list = v["entries"].as_array().ok_or("entries must be a list")?;
                let mut out = Vec::new();
                for e in list.iter().take(MOST) {
                    let text = e["text"].as_str().unwrap_or("").trim().to_string();
                    let quote = e["quote"].as_str().unwrap_or("").trim().to_string();
                    if text.is_empty() {
                        return Err("each entry needs its text".to_string());
                    }
                    if quote.chars().count() < QUOTE_MIN {
                        return Err("each entry's quote must copy words of the answer".to_string());
                    }
                    // The message of the answer that says it.
                    let at = texts.iter().find(|m| squash(&words(m)).contains(&squash(&quote))).map(|m| m.seq).ok_or_else(|| format!("the answer doesn't have the words \"{quote}\""))?;
                    out.push((text, quote, at));
                }
                if out.is_empty() {
                    return Err("give at least one entry".to_string());
                }
                Ok(out)
            })
            .await?;
        let time = now_ms();
        let when = turn[0].ts;
        let mut ids = Vec::new();
        for (k, (text, quote, at)) in entries.into_iter().enumerate() {
            let id = format!("p.{at}.{time}.{k}");
            let f = Fix { time, kind: "pin".into(), id: id.clone(), v: String::new(), text, chapter: String::new(), at, quote, why: String::new(), doubt: msg.into(), chat: panel.to_string(), when };
            decisions::fix(&project, panel, &f, "thumb")?;
            ids.push(id);
        }
        self.emit(json!({ "t": "decisions_changed", "project": project, "chat": panel }));
        Ok(ids)
    }

    /// Take a 👍's Wiki entries out again.
    fn unpin(&self, panel: &str, ids: &[String]) {
        if ids.is_empty() {
            return;
        }
        let Some(project) = self.wiki_project(panel) else { return };
        let time = now_ms();
        for id in ids {
            let f = Fix { time, kind: "unpin".into(), id: id.clone(), v: String::new(), text: String::new(), chapter: String::new(), at: 0, quote: String::new(), why: String::new(), doubt: String::new(), chat: panel.to_string(), when: 0 };
            if let Err(e) = decisions::fix(&project, panel, &f, "thumb") {
                tracing::warn!(panel, error = e, "taking a 👍 out of the Wiki");
            }
        }
        self.emit(json!({ "t": "decisions_changed", "project": project, "chat": panel }));
    }

    /// ↻: the same agent answers again; its earlier answer stays.
    pub async fn redo(self: &Arc<Self>, panel: &str, msg: &str, cwd: String) -> Result<(), String> {
        let turn = self.turn_of(panel, msg);
        let head = turn.first().ok_or_else(|| tr!("rate.err.gone"))?.clone();
        if head.from == "you" || head.from == "system" || head.run.is_some() {
            return Err(tr!("rate.err.notAgent"));
        }
        let busy = self.with_ws(panel, |ws| ws.members.iter().find(|m| m.id == head.from).map(|m| m.status != crate::workspace::MemberStatus::Idle));
        match busy {
            None => return Err(tr!("rate.err.gone")),
            Some(true) => return Err(tr!("rate.err.busy")),
            Some(false) => {}
        }
        let alias = self.alias_of(panel, &head.from).unwrap_or_default();
        // Quoting its answer (its first words): the agent sees which one, the chat ties the two together.
        let said = turn.iter().find(|m| matches!(m.body, Body::Text { .. }));
        let text = format!("@{alias} {}", tr!("rate.redoText"));
        self.send(panel, text, cwd, None, said.map(|m| m.id.as_str()), None, vec![], vec![], vec!["redo".into()], None, vec![], vec![], &[]).await
    }
}
