//! Who may write what of the project, turn by turn, in a chat with a master (master.rs). Settled
//! when a turn is handed over (`Runtime::release`), kept by the system's sandbox (boxed.rs):
//!
//! - asked by the master: only the files it was given (`ask_agent` `files`), or none: it reads;
//! - any other turn: all but what others hold; while another has "all but", it only reads.
//!
//! Two that could write one file never work at once: the later waits. All a turn needs it gets at
//! once and gives back when it ends, so no two can wait for each other. An agent's process outlives
//! its turn, and so may what it started: before files go to another, those that could write them are
//! ended and seen to be gone (`make_way`); where that can't be told, the files aren't handed over.
//!
//! Other chats, the human and their editor aren't held to anything here.

use super::boxed::{self, Hold, Kin, Left};
use super::{Body, Hub, Runtime};
use crate::i18n::tr;
use crate::workspace::{AgentKind, MemberStatus, PermMode};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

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

/// One process of an agent and all it started, from its start until all of it is known to be gone.
pub(super) struct Boxed {
    pub member: String,
    pub generation: u64,
    pub hold: Hold,
    pub mark: PathBuf,
    /// In a sandbox (Codex keeps its own outside full access, and one started before there was a
    /// master is in none).
    pub walled: bool,
    pub kin: Kin,
    /// Held by who is ending it. It stays known (`Boxes`) until it is seen to be gone.
    pub ending: Arc<tokio::sync::Mutex<()>>,
}

pub(super) type Boxes = Mutex<HashMap<String, Vec<Boxed>>>;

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
        if !but.is_empty() && terms.whole.contains(m) {
            return Some(Hold::Only(vec![]));
        }
        Some(Hold::Rest(boxed::tidy(but)))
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
        return (!self.rt(panel, |r| r.held_in_test)).then(|| "a test".into());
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

    /// Said to an agent before its turn, when it isn't what it was told last.
    pub(super) fn hold_news(&self, panel: &str, member: &str) -> Option<String> {
        let asked = self.rt(panel, |r| r.bg.contains(member)) && self.master_of(panel).as_deref() != Some(member);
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
            Some(told(&now.unwrap_or(Hold::Rest(vec![])), asked))
        })
    }

    /// Of the command an agent is started with, one that keeps it to what its turn may write.
    /// Whether it is in a sandbox, and its mark.
    pub(super) async fn hold_in(&self, panel: &str, m: &crate::workspace::Member, cwd: &str, cmd: tokio::process::Command, path: &str) -> Result<(tokio::process::Command, Option<(Hold, PathBuf, bool)>), String> {
        let Some(hold) = self.hold_of(panel, &m.id) else { return Ok((cmd, None)) };
        if cfg!(test) {
            return Ok((cmd, None));
        }
        let mark = boxed::mark(panel, &format!("{}-{}", m.id, super::mid()));
        if !holdable(m.kind, m.mode) {
            return Ok((cmd, Some((hold, mark, false))));
        }
        let project = Path::new(cwd).canonicalize().map_err(|e| e.to_string())?;
        // Folders it is given may be gone since.
        let paths = match &hold {
            Hold::Only(p) | Hold::Rest(p) => p.clone(),
        };
        for p in paths.iter().filter(|p| cfg!(target_os = "linux") && !project.join(p).exists()) {
            std::fs::create_dir_all(project.join(p)).map_err(|e| format!("{p}: {e}"))?;
        }
        let open = if hold == Hold::Rest(vec![]) { vec![] } else { boxed::outputs(&project, path).await };
        let mut c = boxed::wrap(cmd, &project, &hold, &open, &mark)?;
        c.env("PATH", path);
        Ok((c, Some((hold, mark, true))))
    }

    /// An agent's process was started: it, and what it starts, is watched from now.
    pub(super) fn boxed_started(self: &Arc<Self>, panel: &str, member: &str, generation: u64, pid: Option<u32>, held: Option<(Hold, PathBuf, bool)>) {
        // (With no master too: one may be set while it runs.)
        let (hold, mark, walled) = held.unwrap_or((Hold::Rest(vec![]), PathBuf::new(), false));
        // One that can't be looked at is kept as well: its files go to nobody until it is seen to be gone.
        let kin = pid.and_then(|p| Kin::of(p as i32)).unwrap_or_else(|| {
            tracing::warn!(panel, member, ?pid, "an agent's process can't be followed");
            Kin::lost()
        });
        let kin = if walled { kin } else { kin.loose() };
        self.boxes.lock().unwrap().entry(panel.to_string()).or_default().push(Boxed { member: member.to_string(), generation, hold, mark, walled, kin, ending: Default::default() });
        if !self.watching.swap(true, std::sync::atomic::Ordering::Relaxed) {
            let hub = self.clone();
            std::thread::spawn(move || hub.watch_kin());
        }
    }

    /// Notes what the agents' processes start, while there are any: one whose parent is gone since
    /// is still known then.
    fn watch_kin(self: Arc<Self>) {
        #[cfg(target_os = "macos")]
        let mut watch = boxed::Watch::new();
        let mut last = std::time::Instant::now();
        loop {
            let need = {
                let mut boxes = self.boxes.lock().unwrap();
                boxes.retain(|_, b| !b.is_empty());
                if boxes.is_empty() {
                    self.watching.store(false, std::sync::atomic::Ordering::Relaxed);
                    return;
                }
                #[cfg(target_os = "macos")]
                if let Some(w) = &mut watch {
                    w.follow(boxes.values_mut().flatten().map(|b| &mut b.kin));
                }
                boxes.values().flatten().any(|b| !b.kin.settled())
            };
            #[cfg(target_os = "macos")]
            if let Some(w) = &watch {
                let from = w.wait(300);
                self.boxes.lock().unwrap().values_mut().flatten().for_each(|b| boxed::Watch::note(&mut b.kin, &from));
            }
            #[cfg(not(target_os = "macos"))]
            std::thread::sleep(Duration::from_millis(300));
            if need && last.elapsed() >= Duration::from_millis(300) {
                last = std::time::Instant::now();
                self.note_all(None);
            }
        }
    }

    /// Notes what those of a chat (or of all) have started. The system is asked while no one else
    /// notes: by an older list one just noted would be taken for gone.
    fn note_all(&self, panel: Option<&str>) {
        let mut boxes = self.boxes.lock().unwrap();
        if let Some(all) = boxed::all() {
            boxes.iter_mut().filter(|(p, _)| panel.is_none_or(|x| x == *p)).flat_map(|(_, b)| b).for_each(|b| b.kin.note(&all));
        }
    }

    /// Before `hold` is `member`'s: every process that could still write there is ended, and seen to
    /// be gone. Where one isn't, or it can't be told, those files aren't handed over: a turn that was
    /// to have them doesn't start (Err), any other does without them.
    pub(super) async fn make_way(self: &Arc<Self>, panel: &str, member: &str, hold: Hold) -> Result<(), String> {
        let stuck = self.end_those(panel, member, &hold).await;
        let Some((why, _)) = stuck.first() else { return Ok(()) };
        let Hold::Rest(mut but) = hold else { return Err(why.clone()) };
        let mut less = None;
        for (_, h) in &stuck {
            match h {
                Hold::Only(p) => but.extend(p.iter().cloned()),
                Hold::Rest(_) => less = Some(Hold::Only(vec![])),
            }
        }
        let less = less.unwrap_or(Hold::Rest(boxed::tidy(but)));
        self.rt(panel, |r| {
            if let Some(h) = r.writes.get_mut(member) {
                *h = less;
            }
        });
        self.system(panel, "system", why.clone(), false);
        Ok(())
    }

    /// Those that couldn't be ended for `hold`: why, and what they may write.
    async fn end_those(self: &Arc<Self>, panel: &str, member: &str, hold: &Hold) -> Vec<(String, Hold)> {
        #[cfg(test)]
        if let Some((why, h)) = self.rt(panel, |r| r.stuck_in_test.clone()) {
            return if h.meets(hold) { vec![(why, h)] } else { vec![] };
        }
        // Those started before there was a master are in no box: watched from now, to be ended.
        // (One hand-over at a time: until it is watched, or gone, another wouldn't know of it.)
        let one = self.adopting.lock().await;
        let plain: Vec<(String, u64, Arc<tokio::sync::Mutex<tokio::process::Child>>)> = {
            let boxes = self.boxes.lock().unwrap();
            let known = |m: &str, g: u64| boxes.get(panel).into_iter().flatten().any(|b| b.member == m && b.generation == g);
            self.procs.lock().unwrap().iter().filter(|((p, m), x)| p == panel && m != member && !cfg!(test) && x.hold.is_none() && !known(m, x.generation)).map(|((_, m), x)| (m.clone(), x.generation, x.child.clone())).collect()
        };
        let fresh = !plain.is_empty();
        for (m, g, child) in plain {
            let pid = child.lock().await.id();
            self.boxed_started(panel, &m, g, pid, None);
        }
        if fresh {
            self.note_all(Some(panel));
        }
        drop(one);
        let meeting = || -> Vec<(String, u64, Hold)> { self.boxes.lock().unwrap().get(panel).into_iter().flatten().filter(|b| b.member != member && b.hold.meets(hold)).map(|b| (b.member.clone(), b.generation, b.hold.clone())).collect() };
        let mut stuck = vec![];
        // What was left running when Recursion was last closed: known only by its box, so told of, not ended.
        if *hold != Hold::Only(vec![]) {
            let p = panel.to_string();
            #[cfg(test)]
            let unread = self.rt(panel, |r| r.unread_in_test.clone());
            let found = tokio::task::spawn_blocking(move || {
                #[cfg(test)]
                if let Some(why) = unread {
                    return Err(why);
                }
                boxed::earlier(&p)
            }).await.unwrap_or_else(|e| Err(e.to_string()));
            // What can't be read may be of one that writes anywhere.
            let found = found.unwrap_or_else(|why| {
                stuck.push((tr!("master.left.unread", why = why), Hold::Rest(vec![])));
                vec![]
            });
            for (mark, theirs) in found {
                if theirs.meets(hold) {
                    let names = boxed::names(&mark, &Kin::default());
                    let what = if names.is_empty() { String::new() } else { tr!("master.left.what", what = names.join(", ")) };
                    stuck.push((tr!("master.left.before", what = what), theirs));
                }
            }
        }
        for (other, generation, theirs) in meeting() {
            // On its way out of a turn (stopped, or on by itself after background work): a while.
            for _ in 0..150 {
                if !self.with_ws(panel, |ws| ws.members.iter().any(|m| m.id == other && m.status != MemberStatus::Idle)) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            if let Err(why) = self.end_box(panel, &other, generation).await {
                stuck.push((why, theirs));
            }
        }
        stuck
    }

    /// Ends one process of an agent with all it started. Err: something is left, or may be. Two that
    /// want it ended come one after the other, and it is known of all the while: the second would
    /// otherwise take the files for free while the first is still at it.
    async fn end_box(self: &Arc<Self>, panel: &str, member: &str, generation: u64) -> Result<(), String> {
        let that = |b: &Boxed| b.member == member && b.generation == generation;
        let find = || self.boxes.lock().unwrap().get(panel).into_iter().flatten().find(|b| that(b)).map(|b| (b.ending.clone(), b.mark.clone(), b.walled, b.kin.is_lost()));
        let Some((ending, mark, walled, lost)) = find() else { return Ok(()) };
        let _one = ending.lock().await;
        // Ended by another meanwhile, and seen to be gone.
        if find().is_none() {
            return Ok(());
        }
        self.kill_that(panel, member, Some(generation)).await;
        // One that couldn't be followed: none of it is known, so none is ended here. Of a sandbox the
        // system can still say whether anyone is in it; of what runs in none, nobody can.
        let mut gone = if lost { walled } else { Kin::end(|f| self.boxes.lock().unwrap().get_mut(panel)?.iter_mut().find(|b| that(b)).map(|b| f(&mut b.kin))).await };
        // Linux: with the first of a box gone the kernel has ended all that was in it. On macOS one
        // may have got away before it was noted: the system is asked for those.
        if gone && walled && (lost || cfg!(target_os = "macos")) {
            let mark = mark.clone();
            gone = tokio::task::spawn_blocking(move || boxed::left(&mark)).await.is_ok_and(|l| l == Left::Nothing);
        }
        if gone {
            if walled {
                boxed::forget(&mark);
            }
            if let Some(of) = self.boxes.lock().unwrap().get_mut(panel) {
                of.retain(|b| !that(b));
            }
            return Ok(());
        }
        let kin = self.boxes.lock().unwrap().get(panel).into_iter().flatten().find(|b| that(b)).map(|b| b.kin.clone()).unwrap_or_default();
        let what = boxed::names(&mark, &kin);
        let alias = self.with_ws(panel, |ws| ws.names().remove(member)).unwrap_or_default();
        let what = if what.is_empty() { String::new() } else { tr!("master.left.what", what = what.join(", ")) };
        Err(if lost && !walled { tr!("master.left.lost", alias = alias) } else { tr!("master.left", alias = alias, what = what) })
    }

    /// An agent's own earlier processes, before it starts another: ended as far as they are known.
    /// What is left keeps nobody but those from its files who are given them later.
    pub(super) async fn clear_own(self: &Arc<Self>, panel: &str, member: &str) {
        let old: Vec<u64> = self.boxes.lock().unwrap().get(panel).into_iter().flatten().filter(|b| b.member == member).map(|b| b.generation).collect();
        for g in old {
            if let Err(e) = self.end_box(panel, member, g).await {
                tracing::warn!(panel, member, error = e, "an agent's earlier process left something running");
            }
        }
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
