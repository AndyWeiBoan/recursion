//! Putting a stretch of a chat away as a recap (#55): the chat side of recaps.rs. The human picks
//! where it ends, an agent writes the draft (`recap_write`), the human looks it over, and then the
//! messages leave the chat for good. Agents keep what they remember; each is told once, at its next
//! turn, what was put away and where to read it.

use super::{Hub, MemberStatus};
use crate::recaps::{self, Draft, Recap, RecapRef};
use crate::workspace::now_ms;
use crate::tr;
use serde_json::json;
use std::sync::Arc;

/// A recap being made: the messages it will take, and its draft once written.
#[derive(Debug, Clone, Default)]
pub(super) struct Pending {
    pub from: u64,
    pub to: u64,
    /// The member asked to write the draft.
    pub writer: Option<String>,
    /// Every agent compacts its own conversation afterwards.
    pub compact: bool,
    pub draft: Option<Draft>,
}

impl Hub {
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
        self.rt(panel, |r| r.recap = Some(Pending { from, to: upto, writer: writer.clone(), compact, draft: None }));
        self.emit(json!({ "t": "recap_pending", "panel": panel, "from": from, "to": upto, "writer": writer, "compact": compact }));
        Ok((from, upto))
    }

    /// The recap being made, if any: its range and who was asked to write it.
    pub fn recap_pending(&self, panel: &str) -> Option<(u64, u64, Option<String>)> {
        self.rt(panel, |r| r.recap.as_ref().map(|p| (p.from, p.to, p.writer.clone())))
    }

    /// A draft for the recap being made (an agent's `recap_write`): checked, kept, shown to the human.
    pub fn recap_draft(&self, panel: &str, by: &str, draft: Draft) -> Result<(), String> {
        let (from, to, _) = self.recap_pending(panel).ok_or_else(|| tr!("recap.err.none"))?;
        recaps::validate(&draft, panel, from, to)?;
        self.rt(panel, |r| {
            if let Some(p) = r.recap.as_mut() {
                p.draft = Some(draft.clone());
            }
        });
        let alias = self.alias_of(panel, by).unwrap_or_default();
        self.emit(json!({ "t": "recap_draft", "panel": panel, "from": from, "to": to, "by": alias, "draft": draft }));
        Ok(())
    }

    pub fn recap_cancel(&self, panel: &str) {
        if self.rt(panel, |r| r.recap.take()).is_some() {
            self.emit(json!({ "t": "recap_pending", "panel": panel, "from": null, "to": null }));
        }
    }

    /// Put the messages away with the human's final draft: files first, then out of the chat.
    pub async fn recap_commit(self: &Arc<Self>, panel: &str, project: &str, chat_label: &str, draft: Draft, cwd: String) -> Result<RecapRef, String> {
        let pending = self.rt(panel, |r| r.recap.clone()).ok_or_else(|| tr!("recap.err.none"))?;
        let (from, to) = (pending.from, pending.to);
        recaps::validate(&draft, panel, from, to)?;
        self.recap_quiet(panel)?;
        let (msgs, names) = self.with_ws(panel, |ws| (ws.messages.iter().filter(|m| m.seq >= from && m.seq <= to).cloned().collect::<Vec<_>>(), ws.names()));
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
        recaps::store(&recap, &msgs, &names)?;
        let r = RecapRef { id, project: project.into(), from, to, title: recap.draft.title.clone() };
        self.with_ws(panel, |ws| {
            ws.messages.retain(|m| m.seq > to);
            ws.recaps.push(r.clone());
        });
        self.rt(panel, |rt| rt.recap = None);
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
        hub.recap_draft(&panel, "a", draft(8)).unwrap();
        let r = hub.recap_commit(&panel, &project, "主聊天", draft(8), "/tmp".into()).await.unwrap();
        assert_eq!((r.from, r.to), (1, 8));

        // Out of the chat, into the files.
        let left: Vec<u64> = hub.with_ws(&panel, |ws| ws.messages.iter().map(|m| m.seq).collect());
        assert_eq!(left, vec![9, 10, 11, 12]);
        let index = recaps::index(&project);
        assert_eq!((index.len(), index[0].count, index[0].by.as_str()), (1, 8, "claude"));
        let md = std::fs::read_to_string(recaps::dir(&project).join(format!("{}.md", r.id))).unwrap();
        assert!(md.contains("## 2. 決定（#5–#8）") && md.contains("### #6 @claude") && md.contains("第 6 則"), "{md}");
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
}
