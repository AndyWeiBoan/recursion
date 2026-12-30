//! In a chat with a master, nobody stops unnoticed (`stuck_loop`, every ten seconds):
//! - one it asked shows no sign of life, or a plan that runs by itself waits for someone: the
//!   master is woken with why (`others_stuck`, `plans_wait`), once it is free itself;
//! - one it asked fails: what it is told says too what that one did last, and which files it
//!   changed (`left_behind`);
//! - the master itself stops: a card tells the human (`Body::MasterStopped`), who has it go on, or
//!   gives the chat to another agent (`master_again`).
//!
//! Nothing is stopped or handed out here by itself: a long thought looks just like a hang.

use super::{msg, Batch, Hub, Runtime};
use crate::i18n::tr;
use crate::workspace::{now_ms, Body, InquiryState, MemberStatus, Message, PermState, StopState, TaskState, Workspace};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

const MINUTE: u64 = 60_000;
/// No sign of life for this long: with nothing running, and with a command of its running.
const QUIET: u64 = 5 * MINUTE;
const QUIET_RUNNING: u64 = 15 * MINUTE;
/// How long a plan waits before the master hears: it may be over by itself in a moment. Longer while
/// others are at work: it may be them it waits for.
const WAITS: u64 = MINUTE;
const WAITS_BUSY: u64 = 5 * MINUTE;
/// An error older than this is no news (a chat of before opened again).
const NEWS: u64 = 10 * MINUTE;
/// What wakes a master the human has go on (`Body::Run`'s plan).
const AGAIN: &str = "ask:again";
/// In what one that takes over is told: from here on, what is lost with it if it never reads it.
const HANDED: &str = "\n\nHanded on to you with it:";
/// How many of its files are named.
const FILES: usize = 20;

/// What was told of already (`Runtime::stuck`).
#[derive(Default)]
pub(super) struct Told {
    /// What was asked → its agent's last sign of life when the master was told, and how often it was.
    quiet: HashMap<String, (u64, u32)>,
    /// Why a plan waits → since when, and whether the master was told.
    plans: HashMap<String, (u64, bool)>,
    /// Whose last turn was stopped, not over by itself: the human knows.
    pub(super) halted: HashSet<String>,
    /// Which silences the human had a card for (turn and last sign of life).
    cards: HashSet<String>,
}

/// The last a member did, and whether it is at it still.
fn last_did(ws: &Workspace, member: &str, since: u64) -> Option<(String, bool)> {
    ws.messages.iter().rev().take_while(|m| m.seq > since).filter(|m| m.from == member).find_map(|m| match &m.body {
        Body::Tool { name, summary, result, is_error, .. } => {
            let what: String = format!("{name} {summary}").trim().chars().take(200).collect();
            Some((format!("{what} ({})", if result.is_none() { "no result yet" } else if *is_error { "failed" } else { "done" }), result.is_none()))
        }
        _ => None,
    })
}

/// The human is asked something of its: it waits for them, and they see it.
fn asks_human(ws: &Workspace, member: &str) -> bool {
    ws.members.iter().any(|m| m.id == member && m.status == MemberStatus::WaitingPermission) || ws.messages.iter().rev().take(200).any(|m| m.from == member && matches!(&m.body, Body::Permission { state: PermState::Pending, .. }))
}

/// What a master is at: the number of the human's message it is about, and the number and time of
/// what set it going. That is the latest the human said to it (or to no one by name; what they said
/// to another isn't its work), or being told to go on, with what the card before was about: the
/// work stays the same however often it is handed on.
fn its_work(ws: &Workspace, master: &str) -> (u64, u64, u64) {
    let set = ws.messages.iter().rev().find(|m| match &m.body {
        Body::Run { plan, woke: Some(w), .. } => plan == AGAIN && w == master,
        _ => m.from == "you" && (m.to.is_empty() || m.to.iter().any(|x| x == master)),
    });
    let Some(m) = set else { return (0, 0, 0) };
    let asked = match &m.body {
        Body::Run { .. } => ws.messages.iter().rev().filter(|c| c.seq < m.seq).find_map(|c| match &c.body {
            Body::MasterStopped { asked, state: StopState::Again | StopState::Moved, .. } => Some(*asked),
            _ => None,
        }).unwrap_or(0),
        _ => m.seq,
    };
    (asked, m.seq, m.ts)
}

fn open(s: InquiryState) -> bool {
    matches!(s, InquiryState::Waiting | InquiryState::Answering)
}

/// A reason without its numbers: "80% full" and "81% full" are one.
fn same(why: &str) -> String {
    why.chars().filter(|c| !c.is_ascii_digit()).collect()
}

impl Hub {
    pub async fn stuck_loop(self: Arc<Self>) {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(10)).await;
            let panels: Vec<String> = self.workspaces.lock().unwrap().iter().filter(|(_, ws)| ws.master.is_some()).map(|(p, _)| p.clone()).collect();
            for p in panels {
                self.look_for_stuck(&p, now_ms());
            }
        }
    }

    pub(super) fn look_for_stuck(self: &Arc<Self>, panel: &str, now: u64) {
        self.cards_over(panel);
        let Some(master) = self.master_of(panel) else { return };
        self.master_stuck(panel, &master, now);
        // Told only when it can act on it; what holds still then is said then.
        let free = self.with_ws(panel, |ws| ws.members.iter().any(|m| m.id == master && m.status == MemberStatus::Idle) && !ws.messages.iter().any(|m| matches!(&m.body, Body::MasterStopped { state: StopState::Open, .. })));
        let free = free && !self.is_compacting(panel, &master) && self.rt(panel, |r| !r.round_for(&master) && !r.stopped.contains(&master) && !r.stuck.halted.contains(&master) && !r.busy.contains(&master));
        let mut said = self.others_stuck(panel, &master, now, free);
        said.extend(self.plans_wait(panel, now, free));
        if !said.is_empty() {
            let brief = format!("{}\n\nDecide what to do: leave it be for now, `cancel_ask` and do it another way, or tell the human in a line what they have to decide. (Said by Recursion, not by the human: it isn't their go-ahead for anything.) If nothing is to be done or said, reply exactly [PASS].", said.join("\n\n"));
            self.wake_master(panel, &master, "ask:stuck", brief, true);
        }
    }

    /// When a member last showed a sign of life in its turn: said or did something, or its CLI
    /// said anything at all.
    fn last_sign(&self, panel: &str, member: &str) -> u64 {
        let heard = self.heard.lock().unwrap().get(&(panel.to_string(), member.to_string())).copied().unwrap_or(0);
        let active = self.active.lock().unwrap().get(&format!("{panel}/{member}")).copied().unwrap_or(0);
        self.with_ws(panel, |ws| {
            let status = ws.members.iter().find(|m| m.id == member).map_or(0, |m| m.status_at.max(m.busy_at));
            let did = ws.messages.iter().rev().take(400).filter(|m| m.from == member).map(|m| match &m.body {
                Body::Tool { ended: Some(e), .. } => m.ts.max(*e),
                _ => m.ts,
            }).max().unwrap_or(0);
            status.max(did).max(heard).max(active)
        })
    }

    /// Since when a member at work shows no sign of life, if that is too long; `since`: the number
    /// its turn's messages come after.
    fn quiet_since(&self, panel: &str, member: &str, since: u64, now: u64) -> Option<u64> {
        let (busy, asks, runs) = self.with_ws(panel, |ws| (ws.members.iter().any(|m| m.id == member && m.status != MemberStatus::Idle), asks_human(ws, member), last_did(ws, member, since).is_some_and(|d| d.1)));
        let last = self.last_sign(panel, member);
        let may = if runs || self.is_compacting(panel, member) { QUIET_RUNNING } else { QUIET };
        (busy && !asks && now.saturating_sub(last) >= may).then_some(last)
    }

    /// Those at what the master asked that show no sign of life, each in words for it. Said again
    /// only after twice as long, each time.
    fn others_stuck(&self, panel: &str, master: &str, now: u64, tell: bool) -> Vec<String> {
        let asked: Vec<(String, u64, String, String)> = self.with_ws(panel, |ws| {
            let names = ws.names();
            ws.messages.iter().filter(|m| m.from == master).filter_map(|m| match &m.body {
                Body::Inquiry { whom, state: InquiryState::Answering, .. } => Some((m.id.clone(), m.seq, whom.clone(), names.get(whom).cloned().unwrap_or_default())),
                _ => None,
            }).collect()
        });
        self.rt(panel, |r| r.stuck.quiet.retain(|id, _| asked.iter().any(|a| a.0 == *id)));
        let mut out = vec![];
        for (id, num, whom, alias) in asked {
            let Some(last) = self.quiet_since(panel, &whom, num, now) else { continue };
            let quiet = now.saturating_sub(last);
            let times = self.rt(panel, |r| r.stuck.quiet.get(&id).filter(|t| t.0 == last).map_or(0, |t| t.1));
            let did = self.with_ws(panel, |ws| last_did(ws, &whom, num));
            let least = if did.as_ref().is_some_and(|d| d.1) { QUIET_RUNNING } else { QUIET };
            if !tell || quiet < least << times.min(8) {
                continue;
            }
            self.rt(panel, |r| r.stuck.quiet.insert(id, (last, times + 1)));
            let did = did.map_or("It hasn't used a tool for it yet.".to_string(), |d| format!("The last it did: {}.", d.0));
            out.push(format!("@{alias} has shown no sign of life for {} minutes at what you asked in #{num}. {did} It wasn't stopped: it may be at a long command or thought, or hang.", quiet / MINUTE));
        }
        out
    }

    /// Plans that run by themselves and can't go on, each with why, in words for the master.
    fn plans_wait(&self, panel: &str, now: u64, tell: bool) -> Vec<String> {
        let (whys, busy) = self.with_ws(panel, |ws| {
            let mut whys: Vec<(String, String)> = vec![];
            // (A swarm's leader hears of its plans by itself.)
            for l in ws.todo_lists.iter().filter(|_| ws.leads.is_empty()) {
                let Some(a) = l.auto.as_ref().filter(|a| !a.held) else { continue };
                // Paused by someone it waits for them; by itself it says why.
                let own = a.said.contains(&a.why);
                if a.paused && !own {
                    continue;
                }
                let mut say = |why: &str| whys.push((format!("{}\n{}", l.id, same(why)), format!("Plan #{} \"{}\" can't go on: {}", l.num, l.name, why.trim_start_matches("⚙ "))));
                a.said.iter().for_each(|w| say(w));
                // One that didn't get through by itself; what is the human's to allow has its own card.
                for t in l.items.iter().filter(|t| t.state == TaskState::Waiting && t.log.last().is_some_and(|e| e.what == "wait")) {
                    say(&format!("{}：{}", t.text, t.wait));
                }
            }
            (whys, ws.members.iter().any(|m| m.status != MemberStatus::Idle))
        });
        self.rt(panel, |r| {
            r.stuck.plans.retain(|k, _| whys.iter().any(|w| w.0 == *k));
            whys.into_iter().filter_map(|(k, why)| {
                let at = r.stuck.plans.entry(k).or_insert((now, false));
                let due = tell && !at.1 && now.saturating_sub(at.0) >= if busy { WAITS_BUSY } else { WAITS };
                at.1 |= due;
                due.then_some(why)
            }).collect()
        })
    }

    /// `hide`: when all it has to say is [PASS], the chat doesn't say so.
    fn wake_master(self: &Arc<Self>, panel: &str, member: &str, plan: &str, brief: String, hide: bool) {
        let m = self.push_msg(panel, msg("system", Body::Run { plan: plan.into(), task: None, text: String::new(), woke: Some(member.to_string()), brief }, false));
        self.rt(panel, |r: &mut Runtime| {
            if hide {
                r.reminding.insert(member.to_string());
            }
            r.queue.push(Batch { to: Some(HashSet::from([member.to_string()])), msgs: vec![(m.id, m.seq)], open: false, parallel: false, given: HashSet::new(), hold: None, ask: None });
        });
        self.pump_soon(panel);
    }

    /// What one that failed leaves behind, for who asked it: the last it did, and the files it
    /// changed since #`num`.
    pub(super) fn left_behind(&self, panel: &str, member: &str, num: u64) -> String {
        // Its turn may have ended without its changes being recorded: those are here still.
        let edits = self.rt(panel, |r| r.edits.get(member).cloned()).unwrap_or_default();
        let root = self.project_lookup.get().and_then(|f| f(panel)).map(|p| p.cwd).unwrap_or_default();
        let (did, mut files) = self.with_ws(panel, |ws| {
            let files: Vec<String> = ws.messages.iter().filter(|m| m.seq > num && m.from == member).filter_map(|m| match &m.body {
                Body::Changes { changed, .. } => Some(changed.iter().map(|c| c.path.clone()).collect::<Vec<_>>()),
                _ => None,
            }).flatten().collect();
            (last_did(ws, member, num), files)
        });
        files.extend(edits.iter().filter(|(p, was)| crate::changes::read(std::path::Path::new(p)) != **was).map(|(p, _)| p.strip_prefix(&root).map_or(p.as_str(), |x| x.trim_start_matches('/')).to_string()));
        files.sort();
        files.dedup();
        let mut out = String::new();
        if let Some((did, _)) = did {
            out.push_str(&format!("\nThe last it did: {did}."));
        }
        if files.is_empty() {
            out.push_str("\nNo file is known to have been changed by it (one its commands changed may be missing here).");
        } else {
            let more = files.len().saturating_sub(FILES);
            let more = if more > 0 { format!(" and {more} more") } else { String::new() };
            out.push_str(&format!("\nFiles it changed, maybe left half done: {}{more}. (Those its commands changed may be missing.) Look at them before anyone goes on.", files[..files.len().min(FILES)].join(", ")));
        }
        out
    }

    /// The master stopped with nothing said for it: a card for the human, once for each time.
    fn master_stuck(self: &Arc<Self>, panel: &str, master: &str, now: u64) {
        let (limited, coming, stopped) = self.rt(panel, |r| (r.limited.contains(master), r.round_for(master), r.stopped.contains(master) || r.stuck.halted.contains(master)));
        // (Its login over, one card says so for all agents of that account: this one may have none.)
        let account = self.with_ws(panel, |ws| ws.members.iter().find(|m| m.id == master).map(|m| self.accounts.resolve(m.kind, m.account.as_deref())));
        let (expired, cleared) = account.map_or((false, false), |a| self.accounts.check_expired(&a));
        if cleared {
            self.emit_accounts();
        }
        let (idle, wrong, said, seen) = self.with_ws(panel, |ws| {
            let m = ws.members.iter().find(|m| m.id == master);
            // An error after which it said and did nothing more.
            // (One of before the human had it go on is over; a login still missing isn't.)
            let again = ws.messages.iter().rev().find(|m| matches!(&m.body, Body::Run { plan, .. } if plan == AGAIN)).map_or(0, |m| m.seq);
            let wrong = ws.messages.iter().rev().filter(|m| m.from == master).take_while(|m| !matches!(m.body, Body::Text { .. } | Body::Tool { .. })).find_map(|m| match &m.body {
                Body::Error { text } if m.seq > again => Some((m.seq, m.ts, text.clone())),
                Body::Relogin { text, resolved: false, .. } => {
                    let set = its_work(ws, master);
                    Some((m.seq.max(set.1), m.ts.max(set.2), text.clone()))
                }
                _ => None,
            });
            let said = its_work(ws, master);
            (m.is_some_and(|m| m.status == MemberStatus::Idle), wrong, said, m.map_or(0, |m| m.seen))
        });
        let found = if !idle {
            let turn = self.rt(panel, |r| r.turns_started.get(master).copied().unwrap_or(0));
            // (What a command of its last turn does is no matter here: only those of this one.)
            let from = self.with_ws(panel, |ws| ws.messages.iter().rev().find(|m| m.from == master && m.turn).map_or(0, |m| m.seq.saturating_sub(1)));
            self.quiet_since(panel, master, from, now).filter(|last| self.rt(panel, |r| r.stuck.cards.insert(format!("{turn}:{last}")))).map(|last| (u64::MAX, tr!("master.why.quiet", n = now.saturating_sub(last) / MINUTE)))
        } else if coming || stopped {
            None
        } else if let Some((at, _, text)) = wrong.filter(|w| now.saturating_sub(w.1) < NEWS) {
            Some((at, text.chars().take(300).collect()))
        } else if (limited || expired) && said.1 > seen && now.saturating_sub(said.2) < NEWS {
            Some((said.1, if expired { tr!("master.why.login") } else { tr!("master.why.limited") }))
        } else {
            None
        };
        let Some((at, why)) = found else { return };
        // Told of already: a card came after it (one from before a restart counts).
        if self.with_ws(panel, |ws| ws.messages.iter().rev().take_while(|m| m.seq > at).any(|m| matches!(&m.body, Body::MasterStopped { who, .. } if who == master))) {
            return;
        }
        // One card at a time, the latest.
        self.end_cards(panel, |_, _| true, StopState::Over);
        let left = self.unfinished(panel, master);
        self.push_msg(panel, msg("system", Body::MasterStopped { who: master.to_string(), why, left, asked: said.0, state: StopState::Open }, false));
    }

    /// What is still open of a master's work, in words for the human ("" when nothing is known).
    fn unfinished(&self, panel: &str, master: &str) -> String {
        self.with_ws(panel, |ws| {
            let names = ws.names();
            // (A list of its from before it was handed this is about something else.)
            let since = its_work(ws, master).1;
            let mut out = vec![];
            if let Some(Body::Todo { todos, .. }) = ws.messages.iter().rev().find(|m| m.seq > since && m.from == master && matches!(m.body, Body::Todo { .. })).map(|m| &m.body) {
                let n = todos.iter().filter(|t| t.state != "done").count();
                if n > 0 {
                    out.push(tr!("master.left.steps", n = n));
                }
            }
            let at: Vec<String> = ws.messages.iter().filter(|m| m.from == master).filter_map(|m| match &m.body {
                Body::Inquiry { whom, state, .. } if open(*state) => names.get(whom).map(|n| format!("@{n}")),
                _ => None,
            }).collect();
            if !at.is_empty() {
                out.push(tr!("master.left.asked", who = at.join("、")));
            }
            out.join("；")
        })
    }

    fn end_cards(&self, panel: &str, which: impl Fn(&Workspace, &Message) -> bool, to: StopState) {
        let ids: Vec<String> = self.with_ws(panel, |ws| ws.messages.iter().rev().filter(|m| matches!(&m.body, Body::MasterStopped { state: StopState::Open, .. }) && which(ws, m)).map(|m| m.id.clone()).collect());
        for id in ids {
            self.update_msg(panel, &id, |m| {
                if let Body::MasterStopped { state, .. } = &mut m.body {
                    *state = to;
                }
            });
        }
    }

    /// Cards of a master that goes on after all, or is master no more, ask for nothing now.
    fn cards_over(&self, panel: &str) {
        let last: HashMap<String, u64> = self.with_ws(panel, |ws| ws.messages.iter().rev().filter_map(|m| match &m.body {
            Body::MasterStopped { who, state: StopState::Open, .. } => Some(who.clone()),
            _ => None,
        }).collect::<HashSet<_>>()).into_iter().map(|who| (who.clone(), self.last_sign(panel, &who))).collect();
        if last.is_empty() {
            return;
        }
        self.end_cards(panel, |ws, card| {
            let Body::MasterStopped { who, .. } = &card.body else { return false };
            let busy = ws.members.iter().any(|m| &m.id == who && m.status != MemberStatus::Idle);
            let spoke = ws.messages.iter().rev().take_while(|m| m.seq > card.seq).any(|m| &m.from == who && matches!(m.body, Body::Text { .. } | Body::Tool { .. }));
            ws.master.as_ref() != Some(who) || spoke || busy && last.get(who).is_some_and(|l| *l > card.ts)
        }, StopState::Over);
    }

    /// The human's answer to such a card: the master goes on (`None`), or `to` is the master now and
    /// goes on with what the one before had begun.
    pub async fn master_again(self: &Arc<Self>, panel: &str, card: &str, to: Option<&str>) -> Result<(), String> {
        let (who, why, num) = self.with_ws(panel, |ws| ws.messages.iter().find(|m| m.id == card).and_then(|m| match &m.body {
            Body::MasterStopped { who, why, asked, state: StopState::Open, .. } if ws.master.as_ref() == Some(who) => Some((who.clone(), why.clone(), *asked)),
            _ => None,
        })).ok_or_else(|| tr!("master.err.cardOver"))?;
        // In Parallel, or muted, there is none at work.
        if self.master_of(panel).as_ref() != Some(&who) {
            return Err(tr!("master.err.notNow"));
        }
        let to = to.filter(|x| *x != who);
        if let Some(x) = to {
            let may = self.with_ws(panel, |ws| ws.members.iter().any(|m| m.id == x && !m.muted && m.temp_run.is_none()));
            if !may {
                return Err(tr!("err.noAgent"));
            }
        }
        let alias = self.with_ws(panel, |ws| ws.names().remove(&who)).unwrap_or_default();
        let mut brief = match to {
            None => format!("Your last turn stopped before it was through: {why}\nThe human wants you to go on. Look first at how far you were (your list, what you changed, what others you asked said), then finish what they asked in #{num}. Don't begin anew what is done."),
            Some(_) => format!("You are this chat's master now: @{alias} was, and stopped before it was through: {why}\nTake over what the human asked in #{num}. Read it with chat_read, and what @{alias} did and was answered since; it may have left files half changed, so look at them first. Don't do again what is done.{}", self.asks_open(panel, &who, to.unwrap_or_default())),
        };
        self.end_cards(panel, |_, m| m.id == card, if to.is_some() { StopState::Moved } else { StopState::Again });
        // Stopped by the same once more, the human hears it once more.
        self.rt(panel, |r| r.stuck.cards.clear());
        if let Some(x) = to {
            self.set_master(panel, Some(x))?;
            brief.push_str(&self.take_over(panel, &who, x));
        }
        // Queued first: stopping the one that hangs frees the way for it.
        let stuck = self.with_ws(panel, |ws| ws.members.iter().any(|m| m.id == who && m.status != MemberStatus::Idle));
        self.wake_master(panel, to.unwrap_or(&who), AGAIN, brief, false);
        if stuck {
            self.interrupt(panel, &who).await;
        }
        Ok(())
    }

    /// What `old` had asked and isn't answered yet is `new`'s question from here on: the answer, and
    /// a wish for more files, come to it. What `new` itself was asked is its own to do now. Returned,
    /// for `new`: that, and what came back for `old` that it hasn't been given.
    fn take_over(&self, panel: &str, old: &str, new: &str) -> String {
        type Asked = (String, u64, String);
        let (asks, unread) = self.with_ws(panel, |ws| {
            let asks: Vec<Asked> = ws.messages.iter().filter(|m| m.from == old).filter_map(|m| match &m.body {
                Body::Inquiry { whom, state, .. } if open(*state) => Some((m.id.clone(), m.seq, whom.clone())),
                _ => None,
            }).collect();
            let seen = ws.members.iter().find(|m| m.id == old).map_or(0, |m| m.seen);
            let of: HashSet<String> = ws.messages.iter().filter(|m| matches!(m.body, Body::Inquiry { .. })).map(|m| format!("ask:{}", m.id)).collect();
            // (One told to take over that never began: what was handed on with it goes on too.)
            let unread: Vec<(String, String)> = ws.messages.iter().filter(|m| m.seq > seen).filter_map(|m| match &m.body {
                Body::Run { plan, woke: Some(w), brief, .. } if w == old && plan.starts_with("ask:") => Some((m.id.clone(), if of.contains(plan) {
                    format!("\n\nCame back before you took over, and nobody has read it yet:\n{brief}")
                } else {
                    brief.split_once(HANDED).map_or(String::new(), |(_, rest)| rest.to_string())
                })),
                _ => None,
            }).collect();
            (asks, unread)
        });
        let mut said = String::new();
        for (id, num, whom) in asks {
            if whom == new {
                self.take_back(panel, &id);
                said.push_str(&format!("\nWhat @{} was asked in #{num} is yours to do as master now: go on where that is; nobody waits for an answer to it.", self.alias_of(panel, &whom).unwrap_or_default()));
            } else {
                self.update_msg(panel, &id, |m| m.from = new.to_string());
            }
        }
        for (id, rest) in &unread {
            said.push_str(rest);
            self.update_msg(panel, id, |m| {
                if let Body::Run { woke, .. } = &mut m.body {
                    *woke = None;
                }
            });
        }
        self.rt(panel, |r| {
            r.answers_held.remove(old);
            r.queue.retain(|b| b.ask.is_some() || b.msgs.is_empty() || !b.msgs.iter().all(|(x, _)| unread.iter().any(|u| u.0 == *x)));
        });
        if said.is_empty() { said } else { format!("{HANDED}{said}") }
    }

    /// What `who` had asked and is still being answered, for who takes over.
    fn asks_open(&self, panel: &str, who: &str, but: &str) -> String {
        let at: Vec<String> = self.with_ws(panel, |ws| {
            let names = ws.names();
            ws.messages.iter().filter(|m| m.from == who).filter_map(|m| match &m.body {
                Body::Inquiry { whom, state, needs, .. } if open(*state) && whom != but => {
                    let needs = if needs.is_empty() { String::new() } else { format!(", waiting for you to say with `set_files` whether it may change {}", needs.join(", ")) };
                    Some(format!("@{} (#{}{needs})", names.get(whom)?, m.seq))
                }
                _ => None,
            }).collect()
        });
        if at.is_empty() { String::new() } else { format!("\nStill at what it asked: {}. Their answers come to you by themselves.", at.join(", ")) }
    }
}

#[cfg(test)]
#[path = "stuck_tests.rs"]
mod tests;
