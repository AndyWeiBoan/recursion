//! Who may write what of the project, turn by turn, in a chat with a master (master.rs). Settled
//! when a turn is handed over (`Runtime::release`), kept by the system's sandbox (boxed.rs):
//!
//! - asked by the master: only the files it was given (`ask_agent` `files`), or none: it reads;
//! - any other turn: all but what others hold; while another has "all but", it only reads.
//!
//! Two that could write one file never work at once: the later waits. All a turn needs it gets at
//! once and gives back when it ends, so no two can wait for each other. What an agent left running
//! in the background goes on when its files go to another, who is told of it: ending it took the
//! tests and servers of others with it.
//!
//! The master itself is in no sandbox: it is told what others are changing, and minds it.
//!
//! Other chats, the human and their editor aren't held to anything here.

use super::boxed::{self, Hold};
use super::{Body, Hub, Runtime};
use crate::workspace::{AgentKind, PermMode};
use std::collections::HashSet;
use std::path::Path;

/// What holds in a chat for the turns about to go out.
#[derive(Default)]
pub(super) struct Terms {
    /// Turns are held to files here at all.
    pub on: bool,
    pub master: String,
    /// Those that work in a copy of their own.
    pub apart: HashSet<String>,
    /// Those whose roles only read.
    pub ro: HashSet<String>,
    /// Those that can't be held to part of the project: all of it, or reading.
    pub whole: HashSet<String>,
    /// Messages that hand out a task: its agent has to write, so it waits rather than only read.
    pub tasks: HashSet<String>,
}

impl Runtime {
    /// What a member's next turn may write, or None: it has to wait. `held`: what others have, or
    /// an earlier one that waits is to get.
    pub(super) fn hold_for(&self, terms: &Terms, m: &str, wants: Option<&Hold>, task: bool, before: &[Hold]) -> Option<Hold> {
        let others: Vec<&Hold> = self.writes.iter().filter(|(x, _)| *x != m).map(|(_, h)| h).collect();
        if let Some(h) = wants {
            return (!others.iter().any(|o| o.meets(h)) && !before.iter().any(|o| o.meets(h))).then(|| h.clone());
        }
        if terms.ro.contains(m) {
            return Some(Hold::Only(vec![]));
        }
        let mut but = vec![];
        for o in &others {
            match o {
                Hold::Only(p) => but.extend(p.iter().cloned()),
                Hold::Rest(_) if task => return None,
                Hold::Rest(_) => return Some(Hold::Only(vec![])),
            }
        }
        if task && !but.is_empty() {
            return None;
        }
        // (Not the master: nothing holds it.)
        if !but.is_empty() && terms.whole.contains(m) && m != terms.master {
            return Some(Hold::Only(vec![]));
        }
        Some(Hold::Rest(boxed::tidy(but)))
    }
}

/// What the master is told of it: nothing but itself keeps it to that.
fn told_master(hold: &Hold) -> String {
    match hold {
        Hold::Rest(but) if but.is_empty() => "[Recursion] You may change any file of the project again.\n".into(),
        Hold::Rest(but) => format!("[Recursion] Others are changing {} now. Nothing stops you from writing there, so mind it yourself: leave those alone in this turn, and don't commit, stash or switch branches until they are through.\n", but.iter().map(|p| if p.is_empty() { "the whole project".into() } else { format!("`{p}`") }).collect::<Vec<_>>().join(", ")),
        Hold::Only(_) => "[Recursion] Another agent may change any file of the project now. Nothing stops you from writing there too, so mind it yourself: only read in this turn.\n".into(),
    }
}

/// What an agent is told of what it may write in the turn it is handed.
fn told(hold: &Hold, asked: bool) -> String {
    let list = |p: &[String]| p.iter().map(|p| if p.is_empty() { "the whole project".into() } else { format!("`{p}`") }).collect::<Vec<_>>().join(", ");
    let more = "If you find you need to change another file, call `request_files` with what and why, say in a line how far you are, and end your turn: you are woken when it is yours.";
    match hold {
        Hold::Only(p) if p.is_empty() && asked => format!("[Recursion] In this turn you only read: the system refuses any change to the project's files (what git ignores as build output aside). {more}\n"),
        Hold::Only(p) if p.is_empty() => format!("[Recursion] Another agent is changing files now, so in this turn you only read: the system refuses any change to the project's files. If the human wants a change of you, {}\n", more.replacen("If you find you need to change another file, ", "", 1)),
        Hold::Only(p) => format!("[Recursion] In this turn you may change only {} (and what git ignores as build output). The system refuses it anywhere else in the project, whatever does the writing: don't look for a way around. Don't commit or switch branches; the master sees to that. {more}\n", list(p)),
        Hold::Rest(but) if but.is_empty() => "[Recursion] You may change any file of the project again.\n".into(),
        Hold::Rest(but) => format!("[Recursion] Others are changing {} now: the system refuses your changes there in this turn. Don't commit, stash or switch branches until they are through.\n", list(but)),
    }
}

impl Hub {
    pub(super) fn terms(&self, panel: &str, cwd: &str) -> Terms {
        let Some(master) = self.master_of(panel) else { return Terms::default() };
        if self.unheld(panel, cwd).is_some() {
            return Terms::default();
        }
        let members = self.with_ws(panel, |ws| ws.members.clone());
        let queued: HashSet<String> = self.rt(panel, |r| r.queue.iter().flat_map(|b| b.msgs.iter().map(|m| m.0.clone())).collect());
        let ids = |f: &dyn Fn(&crate::workspace::Member) -> bool| members.iter().filter(|m| f(m)).map(|m| m.id.clone()).collect::<HashSet<_>>();
        Terms {
            on: true,
            master,
            apart: ids(&|m| self.member_dir(panel, &m.id).is_some()),
            ro: ids(&|m| self.files_ro(panel, &m.id)),
            whole: ids(&|m| !holdable(m.kind, m.mode)),
            tasks: self.with_ws(panel, |ws| ws.messages.iter().filter(|m| queued.contains(&m.id) && matches!(&m.body, Body::Run { plan, .. } if !plan.starts_with("ask:"))).map(|m| m.id.clone()).collect()),
        }
    }

    /// Why no agent of this chat is held to files, if so.
    pub(super) fn unheld(&self, panel: &str, cwd: &str) -> Option<String> {
        let _ = (panel, cwd);
        #[cfg(test)]
        return self.rt(panel, |r| if r.nowall_in_test { Some("no bwrap".into()) } else { (!r.held_in_test).then(|| "a test".into()) });
        #[cfg(not(test))]
        match Path::new(cwd).canonicalize() {
            Ok(p) => boxed::unable(&p),
            Err(e) => Some(e.to_string()),
        }
    }

    /// What a member's turn is held to, when it is.
    pub(super) fn hold_of(&self, panel: &str, member: &str) -> Option<Hold> {
        self.rt(panel, |r| r.writes.get(member).cloned())
    }

    /// What a member's process is to be kept to by a sandbox: nothing where it may write all, nor
    /// ever the master.
    pub(super) fn wall_of(&self, panel: &str, member: &str) -> Option<Hold> {
        self.hold_of(panel, member).filter(|h| !h.free() && self.master_of(panel).as_deref() != Some(member))
    }

    /// Why nothing keeps the agents of this chat to files, though its master would have them kept.
    pub(super) fn no_wall(&self, panel: &str) -> Option<String> {
        self.unheld(panel, &self.rt(panel, |r| r.cwd.clone())).filter(|why| !(cfg!(test) && why == "a test"))
    }

    /// What others left running that may still write where this one is to: their name and what it is.
    fn runs_on(&self, panel: &str, member: &str, hold: &Hold) -> Vec<String> {
        let procs: Vec<(String, Option<Hold>)> = self.procs.lock().unwrap().iter().filter(|((p, m), _)| p == panel && m != member).map(|((_, m), p)| (m.clone(), p.hold.clone())).collect();
        self.with_ws(panel, |ws| {
            ws.members.iter().filter(|m| m.id != member && !m.bg_tasks.is_empty()).filter(|m| {
                procs.iter().find(|p| p.0 == m.id).is_some_and(|p| p.1.as_ref().unwrap_or(&Hold::Rest(vec![])).meets(hold))
            }).flat_map(|m| m.bg_tasks.iter().take(5).map(|t| format!("@{}: {}", m.alias, t.description.chars().take(80).collect::<String>()))).collect()
        })
    }

    /// Said to an agent before its turn: what it may write, when that isn't what it was told last,
    /// and what others left running there.
    pub(super) fn hold_news(&self, panel: &str, member: &str) -> Option<String> {
        let master = self.master_of(panel);
        let asked = self.rt(panel, |r| r.bg.contains(member)) && master.as_deref() != Some(member);
        let Some(hold) = self.hold_of(panel, member) else {
            let why = self.no_wall(panel).filter(|_| asked && master.is_some());
            return why.map(|_| "[Recursion] Agents can't be held to files here, so nothing stops your changes: in this turn change no file but those you are told you may.\n".into()).or_else(|| self.hold_told(panel, member, asked, false));
        };
        let on = if hold == Hold::Only(vec![]) { vec![] } else { self.runs_on(panel, member, &hold) };
        let mut out = self.hold_told(panel, member, asked, master.as_deref() == Some(member)).unwrap_or_default();
        if !on.is_empty() {
            out.push_str(&format!("[Recursion] Left running in the background by others, and it may still write where you may: {}. If a file changes under you, look there first; don't end it without a word to whose it is.\n", on.join("; ")));
        }
        (!out.is_empty()).then_some(out)
    }

    fn hold_told(&self, panel: &str, member: &str, asked: bool, master: bool) -> Option<String> {
        // Its roles say that it only reads.
        if master && self.files_ro(panel, member) {
            return None;
        }
        self.rt(panel, |r| {
            let now = r.writes.get(member).cloned();
            let was = r.hold_told.get(member).cloned();
            // Told every time it is held to something (it may have forgotten), once that it isn't.
            let free = |h: &Option<Hold>| h.as_ref().is_none_or(|h| *h == Hold::Rest(vec![]));
            if free(&now) && free(&was) {
                return None;
            }
            match &now {
                Some(h) => r.hold_told.insert(member.to_string(), h.clone()),
                None => r.hold_told.remove(member),
            };
            let now = now.unwrap_or(Hold::Rest(vec![]));
            Some(if master { told_master(&now) } else { told(&now, asked) })
        })
    }

    /// Of the command an agent is started with, one that keeps it to what its turn may write; and
    /// what that is, if it is kept to anything.
    pub(super) async fn hold_in(&self, panel: &str, m: &crate::workspace::Member, cwd: &str, cmd: tokio::process::Command, path: &str) -> Result<(tokio::process::Command, Option<Hold>), String> {
        let Some(hold) = self.wall_of(panel, &m.id) else { return Ok((cmd, None)) };
        // (Codex outside full access keeps its commands in a sandbox of its own.)
        if cfg!(test) || !holdable(m.kind, m.mode) {
            return Ok((cmd, Some(hold)));
        }
        let project = Path::new(cwd).canonicalize().map_err(|e| e.to_string())?;
        // Folders it is given may be gone since.
        let paths = match &hold {
            Hold::Only(p) | Hold::Rest(p) => p.clone(),
        };
        for p in paths.iter().filter(|p| cfg!(target_os = "linux") && !project.join(p).exists()) {
            std::fs::create_dir_all(project.join(p)).map_err(|e| format!("{p}: {e}"))?;
        }
        let open = boxed::outputs(&project, path).await;
        let mut c = boxed::wrap(cmd, &project, &hold, &open, &boxed::mark(panel, &m.id))?;
        c.env("PATH", path);
        Ok((c, Some(hold)))
    }

    /// Says in what was asked why it doesn't start: whose turn has the files.
    pub(super) fn holds_shown(&self, panel: &str) {
        let waits: Vec<(String, Vec<String>)> = self.rt(panel, |r| {
            r.queue.iter().filter(|b| !b.open).filter_map(|b| {
                let h = b.hold.as_ref()?;
                let me = b.to.as_ref().and_then(|t| t.iter().next()).cloned().unwrap_or_default();
                let mut on: Vec<String> = r.writes.iter().filter(|(m, o)| **m != me && o.meets(h)).map(|(m, _)| m.clone()).collect();
                on.sort();
                Some((b.ask.clone()?, on))
            }).collect()
        });
        let changed: Vec<(String, Vec<String>)> = self.with_ws(panel, |ws| {
            ws.messages.iter().filter_map(|m| match &m.body {
                Body::Inquiry { waits: was, .. } => {
                    let now = waits.iter().find(|(id, _)| *id == m.id).map(|(_, on)| on.clone()).unwrap_or_default();
                    (*was != now).then(|| (m.id.clone(), now))
                }
                _ => None,
            }).collect()
        });
        for (id, now) in changed {
            self.update_msg(panel, &id, |m| {
                if let Body::Inquiry { waits, .. } = &mut m.body {
                    *waits = now;
                }
            });
        }
    }

    /// The agent's files are free again (its turn is over).
    pub(super) fn let_files_go(&self, panel: &str, member: &str) {
        self.rt(panel, |r| r.writes.remove(member));
    }

    /// Why an agent held to files can't use one of Recursion's tools: what Recursion itself would
    /// do for it isn't in its sandbox.
    pub fn not_while_held(&self, panel: &str, member: &str, tool: &str) -> Option<String> {
        const OUTSIDE: &[&str] = &["terminal_open", "task_run", "run_approved", "worker_start", "worker_stop"];
        if !OUTSIDE.contains(&tool) {
            return None;
        }
        // (Between its turns what it left running may still ask: it is held as it was started.)
        if self.master_of(panel).as_deref() == Some(member) {
            return None;
        }
        let hold = self.hold_of(panel, member).or_else(|| self.procs.lock().unwrap().get(&(panel.to_string(), member.to_string()))?.hold.clone())?;
        match hold {
            Hold::Rest(but) if but.is_empty() => None,
            Hold::Rest(but) => Some(format!("Not now: others are changing {}, and {tool} would run outside of what keeps you from those. Wait until they are through, or say in your answer what should be run.", but.iter().map(|p| format!("`{p}`")).collect::<Vec<_>>().join(", "))),
            Hold::Only(_) => Some(format!("Not in this turn: you are held to certain files, and {tool} would run outside of that. Say in your answer what should be run.")),
        }
    }
}

/// Whether an agent of this kind can be held to part of the project: Codex keeps its commands in a
/// sandbox of its own outside full access, and there is no second one inside a sandbox.
pub(super) fn holdable(kind: AgentKind, mode: PermMode) -> bool {
    kind != AgentKind::Codex || mode == PermMode::Auto
}
