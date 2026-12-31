//! Rewind: start the chat again from one of the human's messages. Everything from that message
//! on is deleted and every agent's conversation goes back to before it (see `Back::plan`); then
//! the new text is sent in its place. Files the agents changed, and what they made (documents,
//! todos, polls), stay as they are.

use super::Hub;
use crate::i18n::tr;
use crate::workspace::{AgentKind, Back, MemberStatus, TurnMark};
use std::sync::Arc;

/// At most this many turns are remembered per agent; a rewind past them starts it afresh.
const MAX_TURNS: usize = 200;

impl Hub {
    /// Rewind to the human's message `target` and send `text` in its place, with what it asks for
    /// (Let me pick, a skill) as the composer had it. One rewind at a time per chat.
    #[allow(clippy::too_many_arguments)]
    pub async fn rewind(self: &Arc<Self>, panel: &str, target: &str, only: Option<&str>, text: String, cwd: String, reply_to: Option<&str>, files: Vec<String>, refs: Vec<crate::workspace::OutputRef>, asks: Vec<String>, skill: Option<String>, spells: Vec<crate::workspace::SpellUse>) -> Result<(), String> {
        if self.rt(panel, |r| std::mem::replace(&mut r.rewinding, true)) {
            return Err(tr!("chat.err.rewinding"));
        }
        let done = self.rewind_to(panel, target, &cwd).await;
        self.rt(panel, |r| r.rewinding = false);
        done?;
        self.send_to(panel, only, text, cwd, None, reply_to, None, files, refs, asks, skill, spells, vec![], &[]).await
    }

    pub(super) async fn rewind_to(self: &Arc<Self>, panel: &str, target: &str, cwd: &str) -> Result<(), String> {
        let seq_of = || self.with_ws(panel, |ws| ws.messages.iter().find(|m| m.id == target && m.from == "you").map(|m| m.seq));
        seq_of().ok_or_else(|| tr!("chat.err.rewindGone"))?;
        // Stop whatever runs and drop what waits, then let the answers wind down: nothing they
        // still write may land after the cut.
        self.inquiries_stopped(panel, None).await;
        self.interrupt_all(panel).await;
        self.rt(panel, |r| {
            r.pending.clear();
            r.busy.clear();
            r.writes.clear();
            r.more.clear();
            r.asking.clear();
            r.queue.clear();
            r.held.clear();
            r.turn_first.clear();
            r.turn_run.clear();
            r.turn_ask.clear();
            r.turn_asks.clear();
            r.answers_held.clear();
            r.turn_list.clear();
            r.bg_lists.clear();
            r.bg_new.clear();
            r.bg_over.clear();
            r.reminding.clear();
            r.master_told.clear();
            r.turn_start.clear();
            r.send_gen += 1;
        });
        self.emit_round(panel);
        for _ in 0..80 {
            if self.with_ws(panel, |ws| ws.members.iter().all(|m| m.status == MemberStatus::Idle)) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        let seq = seq_of().ok_or_else(|| tr!("chat.err.rewindGone"))?;
        // What the turns taken away used stays counted (the usage Dashboard).
        let gone: Vec<String> = self.with_ws(panel, |ws| {
            let spent: Vec<crate::workspace::Spent> = ws.messages.iter().filter(|m| m.seq >= seq).filter_map(|m| m.usage.clone().map(|usage| crate::workspace::Spent { ts: m.ts, from: m.from.clone(), usage })).collect();
            ws.spent.extend(spent);
            ws.messages.iter().filter(|m| m.seq >= seq).map(|m| m.id.clone()).collect()
        });
        self.remove_msgs(panel, &gone);
        self.mode_rewound(panel, seq);
        let members = self.with_ws(panel, |ws| ws.members.clone());
        for m in members {
            let marks = self.with_ws(panel, |ws| ws.turns.get(&m.id).cloned().unwrap_or_default());
            // Back to before its conversation began again: that summary tells of what is gone.
            let undone = self.with_ws(panel, |ws| ws.handovers.get(&m.id).is_some_and(|h| seq <= h.upto) && ws.handovers.remove(&m.id).is_some());
            let back = if undone { Back::Fresh } else { Back::plan(m.kind, &marks, seq) };
            if back == Back::Keep {
                continue;
            }
            // What it was told of the chat's mode may go with it: told again.
            self.with_ws(panel, |ws| ws.mode.told.remove(&m.id));
            // It starts again from where it goes back to.
            self.kill(panel, &m.id).await;
            self.with_ws(panel, |ws| match &back {
                Back::To { point, turns, .. } => {
                    ws.turns.entry(m.id.clone()).or_default().truncate(*turns);
                    ws.rewinds.insert(m.id.clone(), point.clone());
                }
                _ => {
                    ws.turns.remove(&m.id);
                    ws.rewinds.remove(&m.id);
                }
            });
            let fresh = back == Back::Fresh;
            if fresh {
                self.starts_over(panel, &m.id);
            }
            let seen = match back {
                Back::To { seen, .. } => seen,
                _ => 0,
            };
            self.update_member(panel, &m.id, |x| {
                x.seen = seen;
                if fresh {
                    x.cli_session_id = None;
                }
            });
        }
        self.rt(panel, |r| r.cwd = cwd.to_string());
        self.mark_dirty(panel);
        Ok(())
    }

    /// A turn was handed to an agent, having shown it messages up to `upto`. `point` is Codex's
    /// turn id; Claude's comes when the turn ends (`turn_point`).
    pub(crate) fn turn_started(&self, panel: &str, member: &str, _kind: AgentKind, upto: u64, point: Option<String>) {
        self.rt(panel, |r| *r.turns_started.entry(member.to_string()).or_default() += 1);
        self.with_ws(panel, |ws| {
            let marks = ws.turns.entry(member.to_string()).or_default();
            marks.push(TurnMark { upto, end: None, point });
            if marks.len() > MAX_TURNS {
                marks.remove(0);
            }
        });
        self.mark_dirty(panel);
    }

    /// Claude's last message in the turn: where a rewind to after this turn resumes. It also
    /// means Claude went on from its rewind point (if it owed one): only now is the rewind taken.
    /// A turn that died before writing anything leaves the rewind owed, so the next start goes
    /// back again instead of picking up the conversation from before the rewind.
    pub(crate) fn turn_point(&self, panel: &str, member: &str, uuid: String) {
        self.with_ws(panel, |ws| {
            if let Some(t) = ws.turns.get_mut(member).and_then(|v| v.last_mut()) {
                t.point = Some(uuid);
            }
            ws.rewinds.remove(member);
        });
        self.mark_dirty(panel);
    }

    /// Claude compacted its conversation: the messages before that can no longer be resumed at
    /// (`--resume-session-at` doesn't find them). A rewind to before it starts a new conversation.
    pub(crate) fn history_compacted(&self, panel: &str, member: &str) {
        self.with_ws(panel, |ws| {
            for t in ws.turns.get_mut(member).into_iter().flatten() {
                t.point = None;
            }
            // The summary may have lost where it works: in Parallel, told again.
            if ws.mode.told.get(member).is_some_and(|t| t.0) {
                ws.mode.told.remove(member);
            }
        });
        self.mark_dirty(panel);
    }

    /// Claude couldn't go back to its rewind point (the message is gone from its conversation):
    /// start it afresh instead, fed the chat from the start, and hand it what it is owed.
    pub(crate) fn rewind_unreachable(self: &Arc<Self>, panel: &str, member: &str, cwd: String) {
        if self.with_ws(panel, |ws| ws.rewinds.remove(member).is_none()) {
            return;
        }
        self.with_ws(panel, |ws| ws.turns.remove(member));
        self.starts_over(panel, member);
        self.update_member(panel, member, |m| {
            m.cli_session_id = None;
            m.seen = 0;
        });
        let alias = self.alias_of(panel, member).unwrap_or_default();
        self.system(panel, member, tr!("rewind.fresh", alias = alias), false);
        self.mark_dirty(panel);
        self.queue_round(panel, Some(vec![member.to_string()]), cwd, None);
    }

    /// The turn ended: it covers the chat up to here.
    pub(crate) fn turn_finished(&self, panel: &str, member: &str) {
        self.with_ws(panel, |ws| {
            let end = ws.next_seq;
            if let Some(t) = ws.turns.get_mut(member).and_then(|v| v.last_mut()).filter(|t| t.end.is_none()) {
                t.end = Some(end);
            }
        });
        // Its latest reply (not a [PASS]): new to the human if they haven't looked since.
        let said = self.with_ws(panel, |ws| {
            // Only this turn's: after what it was shown when the turn started.
            let from = ws.turns.get(member).and_then(|v| v.last()).map_or(0, |t| t.upto);
            ws.messages
                .iter()
                .rev()
                .take_while(|m| m.seq > from)
                .find(|m| m.from == member && matches!(&m.body, crate::workspace::Body::Text { text } if !text.trim_start().starts_with("[PASS]")))
                .map(|m| (m.seq, m.ts))
        });
        if let Some((seq, ts)) = said {
            self.update_member(panel, member, |m| {
                m.replied = seq;
                m.replied_at = ts;
            });
        }
        self.mark_dirty(panel);
    }

    /// Where Claude resumes after a rewind, until it has taken it.
    pub(crate) fn rewind_point(&self, panel: &str, member: &str) -> Option<String> {
        self.with_ws(panel, |ws| ws.rewinds.get(member).cloned())
    }

    /// Codex took its rewind, or couldn't: either way it is no longer owed.
    pub(crate) fn rewind_taken(&self, panel: &str, member: &str, failed: bool) {
        self.with_ws(panel, |ws| {
            ws.rewinds.remove(member);
            if failed {
                ws.turns.remove(member);
            }
        });
        if failed {
            self.starts_over(panel, member);
            self.update_member(panel, member, |m| m.seen = 0);
        }
        self.mark_dirty(panel);
    }
}
