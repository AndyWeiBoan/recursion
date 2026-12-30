//! How a chat's agents work together, set for the whole chat (`Workspace::mode`):
//!
//! - Normal: one conversation. What anyone says is told to all, and a message to several waits
//!   until all of them are free.
//! - Parallel: each agent has its own. What is said to one isn't told to the others (they can
//!   look it up with chat_read), and a message to all goes to each as soon as that one is free.
//!   In a git repository each works in its own copy of the project (worktree.rs `chat_copy`).
//!
//! A message keeps the mode it was said in (`Message::parallel`), and so does the turn that
//! answers it: whom it is told to, and the folder it is worked on in, always agree, also when the
//! chat was switched while it waited or was answered.

use super::{msg, worktree, Batch, Hub, Runtime};
use crate::i18n::tr;
use crate::workspace::{Body, Member, MemberStatus, Message, Mode, TaskState, Workspace};
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;

/// Where an agent's next turn works.
pub(super) struct Place {
    pub dir: String,
    pub parallel: bool,
    /// Its own copy of the project.
    pub copy: Option<worktree::Copy>,
}

/// Whether an agent is told of a message: anything said in Normal, and in Parallel what is for it.
pub(super) fn told(ws: &Workspace, x: &Message, me: &str) -> bool {
    if !x.parallel {
        return true;
    }
    match &x.body {
        Body::Text { .. } if x.from == "you" => x.to.is_empty() || x.to.iter().any(|t| t == me),
        Body::Text { .. } => x.from == me,
        Body::Poll { poll } | Body::PollClosed { poll } => ws.polls.iter().any(|p| p.id == *poll && p.voters.iter().any(|v| v == me)),
        Body::Run { woke, .. } => woke.as_deref() == Some(me),
        Body::Inquiry { whom, .. } => whom == me,
        // What the human decided on its proposal.
        Body::Knowledge { change } => change.outcome && ws.members.iter().any(|m| m.id == me && m.alias == change.by),
        _ => false,
    }
}

impl Runtime {
    /// A batch goes out. Those of its messages that other agents still wait for (Parallel) have
    /// gone to someone now.
    pub(super) fn let_go(&mut self, b: Batch) {
        for (id, _) in b.msgs {
            for o in self.queue.iter_mut().filter(|o| o.msgs.iter().any(|(x, _)| *x == id)) {
                o.given.insert(id.clone());
            }
            if !self.released.contains(&id) {
                self.released.push(id);
            }
        }
    }

    /// In Parallel, what waits for each agent (its own card says so); `given`: those of it some
    /// other agent has already, which can't be taken back.
    pub(super) fn cards(&self) -> Vec<Value> {
        self.queue
            .iter()
            .filter(|b| b.parallel && !b.msgs.is_empty())
            .filter_map(|b| b.to.as_ref()?.iter().next().filter(|m| self.busy.contains(*m)).map(|m| json!({ "on": m, "msgs": b.msgs.iter().map(|(id, _)| id).collect::<Vec<_>>(), "given": b.msgs.iter().map(|(id, _)| id).filter(|id| self.queue.iter().any(|o| o.given.contains(*id))).collect::<Vec<_>>() })))
            .collect()
    }

    /// "Interrupt and send now" for one agent: what waits for it alone goes as one, and it drops
    /// its lock for it. False when nothing does.
    fn force_one(&mut self, member: &str) -> bool {
        let mine = |b: &Batch| b.parallel && b.to.as_ref().is_some_and(|t| t.contains(member));
        let Some(first) = self.queue.iter().position(mine) else { return false };
        let mut i = first + 1;
        while i < self.queue.len() {
            if mine(&self.queue[i]) {
                let b = self.queue.remove(i);
                self.queue[first].given.extend(b.given);
                self.queue[first].msgs.extend(b.msgs);
            } else {
                i += 1;
            }
        }
        self.queue[first].open = false;
        self.busy.remove(member);
        self.writes.remove(member);
        true
    }
}

impl Hub {
    pub fn is_parallel(&self, panel: &str) -> bool {
        self.with_ws(panel, |ws| ws.mode.parallel)
    }

    /// The project's folder of a chat (`cwd` when it isn't known).
    pub(super) fn home(&self, panel: &str, cwd: &str) -> String {
        self.project_lookup.get().and_then(|f| f(panel)).map(|p| p.cwd).filter(|c| !c.is_empty()).unwrap_or_else(|| cwd.to_string())
    }

    /// The folder an agent's tools work from: its own copy of the project, or `cwd`.
    pub fn work_dir(&self, panel: &str, member: &str, cwd: &str) -> String {
        self.member_dir(panel, member).unwrap_or_else(|| cwd.to_string())
    }

    /// The human switches the chat's mode. No one answering is interrupted, and what was said
    /// stays: each agent hears of it with its next message (`mode_news`).
    pub fn set_parallel(self: &Arc<Self>, panel: &str, on: bool, cwd: &str) -> Result<(), String> {
        if self.frozen(panel) {
            return Err(tr!("project.err.frozen"));
        }
        let shared = on && !worktree::can_copy(cwd);
        let changed = self.with_ws(panel, |ws| {
            if ws.mode.parallel == on {
                return false;
            }
            ws.mode.parallel = on;
            if on {
                ws.mode.from = ws.next_seq + 1;
                ws.mode.shared = shared;
            } else if ws.next_seq >= ws.mode.from {
                let past = (ws.mode.from, ws.next_seq);
                ws.mode.past.push(past);
            }
            true
        });
        if changed {
            self.mark_dirty(panel);
            self.emit_mode(panel);
            if !on {
                self.tell_copies(panel);
            }
        }
        Ok(())
    }

    fn emit_mode(&self, panel: &str) {
        let mode = self.with_ws(panel, |ws| ws.mode.clone());
        self.emit(json!({ "t": "ws_mode", "panel": panel, "mode": mode }));
    }

    /// Back in Normal: the human is told where each agent's work is, as no one merges it for them.
    fn tell_copies(self: &Arc<Self>, panel: &str) {
        let members = self.with_ws(panel, |ws| ws.members.iter().filter(|m| m.copy.is_some()).cloned().collect::<Vec<_>>());
        let (hub, panel) = (self.clone(), panel.to_string());
        std::thread::spawn(move || {
            for m in members {
                let Some(copy) = &m.copy else { continue };
                if let Some((files, branch)) = worktree::copy_changes(Path::new(&copy.dir)) {
                    let key = if m.status == MemberStatus::Idle { "parallel.kept" } else { "parallel.keptBusy" };
                    hub.system(&panel, &m.id, tr!(key, alias = m.alias, files = files, branch = branch), false);
                }
            }
        });
    }

    /// Whether what `from` says now is said in Parallel: an agent's as the turn it is in, all
    /// else as the chat is.
    pub(super) fn said_in_parallel(&self, panel: &str, from: &str) -> bool {
        let (now, busy) = self.with_ws(panel, |ws| (ws.mode.parallel, ws.members.iter().any(|m| m.id == from && m.status != MemberStatus::Idle)));
        busy.then(|| self.rt(panel, |r| r.turn_parallel.get(from).copied())).flatten().unwrap_or(now)
    }

    /// Of the messages that go out now, those that are moved to the end of the chat for it: the
    /// ones said in Normal. One said in Parallel keeps its number, the same for every agent
    /// whenever each gets it; one still waiting behind a moved one moves with it, for an agent
    /// is handed all up to the first that waits for it.
    pub(super) fn to_the_end(&self, panel: &str, ids: &[String]) -> Vec<String> {
        let mut go: Vec<String> = self.with_ws(panel, |ws| ids.iter().filter(|id| !ws.messages.iter().any(|m| m.id == **id && m.parallel)).cloned().collect());
        if go.is_empty() {
            return go;
        }
        let (behind, given) = self.rt(panel, |r| {
            let waits = r.queue.iter().filter(|b| b.parallel);
            (waits.clone().flat_map(|b| b.msgs.iter().map(|(id, _)| id.clone())).collect::<Vec<_>>(), waits.clone().any(|b| !b.given.is_empty()))
        });
        // An agent has one of those already: nothing moves past it.
        if given {
            return vec![];
        }
        for id in behind {
            if !go.contains(&id) {
                go.push(id);
            }
        }
        go
    }

    /// Messages got new numbers: the agents still waiting for them wait for those.
    pub(super) fn renumbered(&self, panel: &str, moved: &[Message]) {
        self.rt(panel, |r| {
            for (id, seq) in r.queue.iter_mut().flat_map(|b| b.msgs.iter_mut()) {
                if let Some(m) = moved.iter().find(|m| m.id == *id) {
                    *seq = m.seq;
                }
            }
        });
    }

    /// Agents that get a message only now, having said more since it was sent: in their own
    /// cards it comes after that.
    pub(super) fn came_late(&self, panel: &str, ids: &[String], members: &[String]) {
        let late: Vec<(String, String, u64)> = self.with_ws(panel, |ws| {
            let mut out = vec![];
            for x in ws.messages.iter().filter(|x| x.parallel && ids.contains(&x.id)) {
                for m in members.iter().filter(|m| told(ws, x, m) && !x.after.contains_key(*m)) {
                    if let Some(last) = ws.messages.iter().rev().take_while(|y| y.seq > x.seq).find(|y| y.from == **m) {
                        out.push((x.id.clone(), m.clone(), last.seq));
                    }
                }
            }
            out
        });
        for (id, member, seq) in late {
            self.update_msg(panel, &id, |m| { m.after.insert(member, seq); });
        }
    }

    /// "Interrupt and send now" from one agent's card: only it is interrupted.
    pub async fn send_now_to(self: &Arc<Self>, panel: &str, member: &str, cwd: String) {
        if !self.rt(panel, |r| r.force_one(member)) {
            return;
        }
        if self.with_ws(panel, |ws| ws.members.iter().any(|m| m.id == member && m.status != MemberStatus::Idle)) {
            self.interrupt(panel, member).await;
        }
        self.pump(panel, &cwd).await;
    }

    /// Where the turn about to be handed to an agent works: its own copy of the project when what
    /// it answers was said in Parallel, made when first needed and the same one ever after; for a
    /// plan's tasks too. A step of a workflow's run works in the project (its files go from one
    /// step to the next, and are checked there), unless it has a copy of its own.
    pub(super) async fn place(&self, panel: &str, m: &Member, cwd: &str) -> Result<Place, String> {
        let home = self.home(panel, cwd);
        let now = self.is_parallel(panel);
        let (parallel, woken) = self.rt(panel, |r| {
            r.copies.remove(&m.id);
            (r.turn_parallel.get(&m.id).copied().unwrap_or(now), r.bg.contains(&m.id))
        });
        if let Some(dir) = self.member_dir(panel, &m.id) {
            return Ok(Place { dir, parallel, copy: None });
        }
        if !parallel || (woken && self.woken_by(panel, &m.id).is_some_and(|(_, run)| run)) || m.temp_run.is_some() || self.project_role(panel, &m.id) != super::project::Role::None {
            crate::gate::fence(panel, &m.id, None);
            return Ok(Place { dir: home, parallel, copy: None });
        }
        let (had, at, name) = (m.copy.clone(), home.clone(), format!("{}-{}", m.alias, short(&m.id)));
        let key = format!("{}-{}", short(panel), short(&m.id));
        let made = tokio::task::spawn_blocking(move || worktree::chat_copy(&at, had.map(|c| c.branch), &key, &name)).await.map_err(|e| e.to_string())?;
        let copy = made.map_err(|e| tr!("parallel.err.copy", error = e))?;
        let shared = copy.is_none();
        if self.with_ws(panel, |ws| ws.mode.parallel && std::mem::replace(&mut ws.mode.shared, shared) != shared) {
            self.emit_mode(panel);
        }
        let Some(copy) = copy else {
            crate::gate::fence(panel, &m.id, None);
            return Ok(Place { dir: home, parallel, copy: None });
        };
        let kept = crate::workspace::Copy { dir: copy.top.to_string_lossy().to_string(), branch: copy.branch.clone() };
        if m.copy.as_ref() != Some(&kept) {
            self.update_member(panel, &m.id, |x| x.copy = Some(kept));
        }
        let dir = copy.dir.to_string_lossy().to_string();
        self.rt(panel, |r| r.copies.insert(m.id.clone(), dir.clone()));
        crate::gate::fence(panel, &m.id, Some((&copy.root, &copy.top)));
        Ok(Place { dir, parallel, copy: Some(copy) })
    }

    /// The plan whose task woke an agent last, and whether that is a workflow's run.
    fn woken_by(&self, panel: &str, member: &str) -> Option<(String, bool)> {
        self.with_ws(panel, |ws| {
            let plan = ws.messages.iter().rev().find_map(|m| match &m.body {
                Body::Run { plan, woke: Some(w), .. } if w == member => Some(plan.clone()),
                _ => None,
            })?;
            let run = ws.todo_lists.iter().any(|l| l.id == plan && l.from.is_some());
            Some((plan, run))
        })
    }

    /// What an agent has to know of where a plan's task it is woken for is worked on: a workflow's
    /// step is in the project; and what others did for the plan is in their copies, not in its own.
    pub(super) async fn plan_news(&self, panel: &str, m: &Member, place: &Place) -> Option<String> {
        if !place.parallel || !self.rt(panel, |r| r.bg.contains(&m.id)) {
            return None;
        }
        let (plan, run) = self.woken_by(panel, &m.id)?;
        if run {
            m.copy.as_ref()?;
            return Some(format!("[Recursion] This is a step of a workflow: for this turn you work in the project's own folder, `{}`, not in your copy, as its files go from one step to the next. What the human asks you in your card is in your copy again.\n", place.dir));
        }
        place.copy.as_ref()?;
        let dirs: Vec<(String, String, crate::workspace::Copy)> = self.with_ws(panel, |ws| {
            let done: Vec<&String> = ws.todo_lists.iter().filter(|l| l.id == plan).flat_map(|l| &l.items).filter(|t| t.state == TaskState::Done).filter_map(|t| t.worker.as_ref()).collect();
            ws.members.iter().filter(|x| x.id != m.id && done.contains(&&x.id)).filter_map(|x| Some((x.id.clone(), x.alias.clone(), x.copy.clone()?))).collect()
        });
        // One that said its task is done may still be in that turn: what it changed is committed
        // now, not once it ends (what is left out then is said then).
        let on: Vec<String> = self.rt(panel, |r| dirs.iter().filter(|d| r.copies.contains_key(&d.0)).map(|d| d.0.clone()).collect());
        let look = move || {
            let of = |(id, who, copy): (String, String, crate::workspace::Copy)| {
                let dir = Path::new(&copy.dir);
                if on.contains(&id) {
                    let _ = worktree::commit_copy(dir, &copy.branch, &format!("@{who} (Recursion, a task done)"));
                }
                worktree::copy_changes(dir).map(|(_, b)| format!("@{who}: `{b}`"))
            };
            dirs.into_iter().filter_map(of).collect::<Vec<_>>()
        };
        let found = tokio::task::spawn_blocking(look).await.unwrap_or_default();
        (!found.is_empty()).then(|| format!("[Recursion] Others who did tasks of this plan worked in copies of their own; what they changed is on their branches and not in your copy: {}. See it with `git diff HEAD...<branch>`; bring into your copy what your task builds on (`git diff HEAD...<branch> | git apply`).\n", found.join(", ")))
    }

    /// What an agent has to be told of the mode before its next turn, and what it then knows
    /// (`Mode::told`). Nothing when that is so already.
    pub(super) fn mode_news(&self, panel: &str, member: &str, place: &Place) -> Option<(String, (bool, u64))> {
        let mode = self.with_ws(panel, |ws| ws.mode.clone());
        let (was, upto) = mode.told.get(member).copied().unwrap_or_default();
        let home = self.home(panel, &place.dir);
        if place.parallel {
            if was {
                return None;
            }
            let mut text = String::from(
                "[Recursion] This chat is in Parallel now: you and the human talk by yourselves, each agent in its own card. What the human says to another agent only, and what the other agents say or make, is not told to you; look it up with chat_read (or doc_read) if you need it. Don't wait for the others, and don't expect them to have read you.\n",
            );
            match &place.copy {
                Some(c) => {
                    text.push_str(&format!(
                        "[Recursion] You work in your own copy of the project now, a git worktree: `{}`, on its branch `{}`. Read and change files there only, not in `{home}` (the human's) nor in another agent's copy: paths you know from before are now under the copy. It holds what is committed: changes not committed in the project, and what git doesn't track (node_modules, build output, .env files), are not in it. Recursion commits what you changed to that branch when your turn ends, so you need not. Nobody merges it for you: the human decides.\n",
                        place.dir, c.branch
                    ));
                    if c.behind > 0 {
                        text.push_str(&format!("[Recursion] The copy is the one you had before; the project has {} commit(s) since that it doesn't.\n", c.behind));
                    }
                }
                None => text.push_str(&format!("[Recursion] The other agents change files in the same folder at the same time (`{}`): keep to the files your request is about.\n", place.dir)),
            }
            return Some((text, (true, upto)));
        }
        let last = mode.past.last().map_or(upto, |p| p.1.max(upto));
        let missed = self.missed_in(panel, member, &mode, upto);
        if !was && missed.is_empty() {
            return None;
        }
        let mut text = String::new();
        if was {
            text.push_str("[Recursion] Back to Normal: one conversation again, what anyone says is told to all.\n");
            let copy = self.with_ws(panel, |ws| ws.members.iter().find(|m| m.id == member).and_then(|m| m.copy.clone()));
            if let Some(c) = copy {
                text.push_str(&format!("[Recursion] You work in the project's own folder again: `{home}`. What you changed in your copy is not in it: it is on the branch `{}` (in `{}`), not merged; the human decides whether to use it.\n", c.branch, c.dir));
            }
        }
        if !missed.is_empty() {
            let list = missed.iter().map(|(a, b)| if a == b { format!("#{a}") } else { format!("#{a} to #{b}") }).collect::<Vec<_>>().join(", ");
            text.push_str(&format!("[Recursion] {list} {} in Parallel and holds things you were not told; read it with chat_read when you need it.\n", if missed.len() == 1 { "was" } else { "were" }));
        }
        Some((text, (false, last)))
    }

    /// The Parallel stretches past message `upto` with something in them the agent wasn't told.
    fn missed_in(&self, panel: &str, member: &str, mode: &Mode, upto: u64) -> Vec<(u64, u64)> {
        self.with_ws(panel, |ws| {
            // Put away in a recap: not looked through again.
            let away = ws.recaps.last().map_or(0, |r| r.to);
            mode.past
                .iter()
                .map(|(a, b)| ((*a).max(upto + 1), *b))
                .filter(|(a, b)| a <= b)
                .filter(|(a, b)| *a <= away || ws.messages.iter().any(|x| (*a..=*b).contains(&x.seq) && x.parallel && x.from != member && matches!(x.body, Body::Text { .. } | Body::Doc { .. }) && !told(ws, x, member)))
                .collect()
        })
    }

    /// A turn in its own copy is over: what it changed there is committed to the copy's branch
    /// (Codex's sandbox can't). What looks like it shouldn't be is left, and said.
    pub(super) async fn keep_copy(&self, panel: &str, member: &str) {
        if self.rt(panel, |r| !r.copies.contains_key(member)) {
            return;
        }
        let Some((alias, copy)) = self.with_ws(panel, |ws| ws.members.iter().find(|m| m.id == member).and_then(|m| Some((m.alias.clone(), m.copy.clone()?)))) else { return };
        self.commit_what(panel, member, &alias, &copy).await;
    }

    /// An agent out of the chat, its process stopped: what it was in the middle of changing in its
    /// copy is kept as at the end of a turn, and the chat says on which branch its work is.
    pub(super) async fn copy_left(&self, panel: &str, m: &Member) {
        let Some(copy) = &m.copy else { return };
        crate::gate::fence(panel, &m.id, None);
        if self.rt(panel, |r| r.copies.remove(&m.id)).is_some() {
            self.commit_what(panel, &m.id, &m.alias, copy).await;
        }
        let dir = copy.dir.clone();
        if let Ok(Some((files, branch))) = tokio::task::spawn_blocking(move || worktree::copy_changes(Path::new(&dir))).await {
            self.system(panel, &m.id, tr!("parallel.kept", alias = m.alias, files = files, branch = branch), false);
        }
    }

    async fn commit_what(&self, panel: &str, member: &str, alias: &str, copy: &crate::workspace::Copy) {
        let seq = self.last_seq(panel);
        let said = format!("@{alias} (Recursion, up to #{seq})");
        let (dir, branch) = (copy.dir.clone(), copy.branch.clone());
        let done = tokio::task::spawn_blocking(move || worktree::commit_copy(Path::new(&dir), &branch, &said)).await.unwrap_or_else(|e| Err(e.to_string()));
        match done {
            Ok(left) if !left.is_empty() => {
                let more = if left.len() > 5 { format!(" +{}", left.len() - 5) } else { String::new() };
                self.system(panel, member, tr!("parallel.left", files = format!("{}{more}", left.iter().take(5).cloned().collect::<Vec<_>>().join("、")), dir = copy.dir), false);
            }
            Ok(_) => {}
            Err(e) => self.system(panel, member, tr!("parallel.err.commit", error = e, dir = copy.dir), true),
        }
    }

    /// Files an agent with its own copy changed outside it, in the project: said in its card.
    /// `sure`: it was told to; else only that they changed while its commands ran.
    pub(super) fn strayed<'a>(&self, panel: &str, member: &str, files: impl Iterator<Item = &'a String>, sure: bool) {
        let Some(own) = self.rt(panel, |r| r.copies.get(member).cloned()) else { return };
        let real = |p: &str| crate::changes::real(Path::new(p));
        let Some(root) = worktree::repo_root(&self.home(panel, &own)).map(|r| real(&r.to_string_lossy())) else { return };
        let own = real(&own);
        let top = self.with_ws(panel, |ws| ws.members.iter().find(|m| m.id == member).and_then(|m| m.copy.clone())).map_or(own, |c| real(&c.dir));
        let out: Vec<String> = files.map(|f| real(f)).filter(|f| !f.starts_with(&top)).filter_map(|f| f.strip_prefix(&root).ok().map(|p| p.to_string_lossy().to_string())).collect();
        if !out.is_empty() {
            let more = if out.len() > 5 { format!(" +{}", out.len() - 5) } else { String::new() };
            let list = format!("{}{more}", out[..out.len().min(5)].join("、"));
            let text = tr!(if sure { "parallel.strayed" } else { "parallel.maybe" }, files = list);
            self.push_msg(panel, msg(member, if sure { Body::Error { text } } else { Body::System { text } }, false));
        }
    }

    /// The chat went back to before message `seq` (rewind.rs): the stretches with it.
    pub(super) fn mode_rewound(&self, panel: &str, seq: u64) {
        self.with_ws(panel, |ws| {
            ws.mode.past.retain_mut(|p| {
                p.1 = p.1.min(seq.saturating_sub(1));
                p.0 <= p.1
            });
            ws.mode.from = ws.mode.from.min(seq);
        });
        self.emit_mode(panel);
    }
}

fn short(id: &str) -> &str {
    id.get(..8).unwrap_or(id)
}

#[cfg(test)]
pub(in crate::agents) mod tests {
    use super::*;
    use crate::agents::{mid, Proc};
    use std::collections::HashMap;
    use std::process::Command;
    use tokio::io::{AsyncBufReadExt, BufReader, Lines};
    use tokio::process::ChildStdout;

    /// A chat whose agents take what they are handed and say nothing by themselves.
    pub(in crate::agents) struct Chat {
        pub(in crate::agents) hub: Arc<Hub>,
        pub(in crate::agents) p: String,
        heard: HashMap<String, Lines<BufReader<ChildStdout>>>,
    }

    impl Chat {
        pub(in crate::agents) fn new(names: &[&str]) -> Chat {
            let (hub, p) = (Hub::new(), crate::model::new_id());
            let mut heard = HashMap::new();
            for n in names {
                let m: Member = serde_json::from_value(json!({ "id": n, "alias": n, "kind": "claude", "seen": 0 })).unwrap();
                let mut child = tokio::process::Command::new("/bin/cat").stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).kill_on_drop(true).spawn().unwrap();
                let (stdin, out) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
                heard.insert(n.to_string(), BufReader::new(out).lines());
                let proc = Proc { stdin: Arc::new(tokio::sync::Mutex::new(stdin)), child: Arc::new(tokio::sync::Mutex::new(child)), generation: 1, codex: None, acp: None, mcp: vec![], spec: crate::agents::spec(&m), skills: vec![], ro: false, dir: String::new(), hold: None, role: 0 };
                hub.procs.lock().unwrap().insert((p.clone(), n.to_string()), proc);
                hub.with_ws(&p, |ws| ws.members.push(m));
            }
            Chat { hub, p, heard }
        }

        pub(in crate::agents) async fn say(&self, to: Option<&str>, text: &str) {
            self.hub.send_to(&self.p, to, text.into(), "/tmp".into(), None, None, None, vec![], vec![], vec![], None, vec![], vec![], &[]).await.unwrap();
        }

        /// What an agent is handed next.
        pub(in crate::agents) async fn hears(&mut self, who: &str) -> Option<String> {
            self.hears_in(who, 20_000).await
        }

        /// An agent is handed nothing.
        pub(in crate::agents) async fn quiet(&mut self, who: &str) -> bool {
            self.hears_in(who, 700).await.is_none()
        }

        async fn hears_in(&mut self, who: &str, ms: u64) -> Option<String> {
            let until = tokio::time::Instant::now() + std::time::Duration::from_millis(ms);
            loop {
                let line = tokio::time::timeout_at(until, self.heard.get_mut(who).unwrap().next_line()).await.ok()?.unwrap().unwrap();
                let v: Value = serde_json::from_str(&line).unwrap();
                // What else it is sent (told to stop) isn't something it is handed.
                if v["type"] == "user" {
                    return Some(v["message"]["content"][0]["text"].as_str().unwrap().to_string());
                }
            }
        }

        /// An agent answers, and its turn ends.
        pub(in crate::agents) async fn answers(&self, who: &str, text: &str) -> u64 {
            let m = self.hub.push_msg(&self.p, msg(who, Body::Text { text: text.into() }, false));
            self.hub.finish_turn(&self.p, who, None);
            self.hub.update_member(&self.p, who, |m| m.status = MemberStatus::Idle);
            self.hub.turn_ended(self.p.clone(), who.into(), text.into(), vec![m.id], "/tmp".into()).await;
            m.seq
        }

        pub(in crate::agents) fn mode(&self, on: bool) {
            self.hub.set_parallel(&self.p, on, "/nowhere").unwrap();
        }

        fn seqs(&self, text: &str) -> Vec<u64> {
            self.hub.with_ws(&self.p, |ws| ws.messages.iter().filter(|m| matches!(&m.body, Body::Text { text: t } if t == text)).map(|m| m.seq).collect())
        }
    }

    #[tokio::test]
    async fn what_is_said_to_one_is_not_told_to_the_other_but_can_be_looked_up() {
        let mut c = Chat::new(&["a", "b"]);
        c.mode(true);
        c.say(Some("a"), "secret plan @b").await;
        let a = c.hears("a").await.unwrap();
        assert!(a.contains("in Parallel now") && a.contains("secret plan"), "{a}");
        assert!(a.contains("human → @a]"), "for a alone, whoever the text names: {a}");
        assert!(c.quiet("b").await);
        c.answers("a", "a's answer").await;
        for n in 0..3 {
            c.say(Some("b"), &format!("for b {n}")).await;
            let b = c.hears("b").await.unwrap();
            assert!(b.contains(&format!("for b {n}")) && !b.contains("secret") && !b.contains("a's answer"), "{b}");
            assert_eq!(b.contains("in Parallel now"), n == 0, "told once: {b}");
            c.answers("b", "ok").await;
        }
        let (found, _) = c.hub.chat_read_seen(&c.p, &json!({ "query": "secret" })).unwrap();
        assert!(found.contains("secret plan"));
    }

    #[tokio::test]
    async fn a_message_to_all_goes_to_each_as_it_is_free_once_and_with_one_number() {
        let mut c = Chat::new(&["a", "b"]);
        c.mode(true);
        c.say(Some("a"), "long work").await;
        c.hears("a").await.unwrap();
        c.hub.push_msg(&c.p, msg("a", Body::Text { text: "on it".into() }, false));
        c.say(None, "all of you").await;
        // a says more meanwhile: for the chat the message is where b got it.
        let b = c.hears("b").await.unwrap();
        assert!(b.contains("all of you"));
        let seq = c.seqs("all of you");
        assert_eq!(seq.len(), 1);
        assert!(b.contains(&format!("[#{} human → everyone]", seq[0])));
        assert!(c.quiet("a").await, "a is busy");
        let round = c.hub.round_state(&c.p);
        assert_eq!(round["waiting"], json!([]), "it isn't waiting as a whole: b has it");
        assert_eq!(round["cards"][0]["on"], "a");
        let id = round["cards"][0]["msgs"][0].as_str().unwrap().to_string();
        assert!(c.hub.unqueue(&c.p, &id).await.is_err(), "b has it: not to be taken back");
        c.answers("b", "b is through").await;
        let done = c.answers("a", "a is through").await;
        let a = c.hears("a").await.unwrap();
        assert!(a.contains(&format!("[#{} human → everyone]: all of you", seq[0])) && !a.contains("b is through"), "{a}");
        assert_eq!(c.seqs("all of you"), seq, "the same number for both");
        c.hub.with_ws(&c.p, |ws| assert_eq!(ws.messages.iter().find(|m| m.id == id).unwrap().after.get("a"), Some(&done), "in a's card it comes after what a said first"));
        c.answers("a", "again").await;
        assert!(c.quiet("a").await && c.quiet("b").await, "no one gets it twice");
    }

    #[tokio::test]
    async fn the_box_for_everyone_is_for_everyone_whatever_it_quotes() {
        let c = Chat::new(&["a", "b"]);
        let to = |text: &str| c.hub.with_ws(&c.p, |ws| ws.messages.iter().find(|m| matches!(&m.body, Body::Text { text: t } if t == text)).unwrap().to.clone());
        let n = c.answers("a", "an answer").await;
        let (normal, all, one) = (format!("> ↩#{n} @a\n\nin normal"), format!("> ↩#{n} @a\n\nto all"), format!("> ↩#{n} @a\n\n@b only"));
        c.say(None, &normal).await;
        assert_eq!(to(&normal), ["a"]);
        c.mode(true);
        c.say(None, &all).await;
        assert!(to(&all).is_empty());
        c.say(None, &one).await;
        assert_eq!(to(&one), ["b"]);
    }

    #[tokio::test]
    async fn back_in_normal_one_line_says_what_was_missed_and_nothing_is_told_again() {
        let mut c = Chat::new(&["a", "b"]);
        c.mode(true);
        c.say(Some("a"), "only a").await;
        c.hears("a").await.unwrap();
        // Switched while a answers: the answer is still Parallel's, and a isn't stopped.
        c.mode(false);
        let last = c.answers("a", "a said").await;
        assert!(c.hub.with_ws(&c.p, |ws| ws.messages.iter().find(|m| m.seq == last).unwrap().parallel));
        c.say(None, "together").await;
        let first = c.seqs("only a")[0];
        let b = c.hears("b").await.unwrap();
        assert!(!b.contains("only a") && !b.contains("a said"), "{b}");
        assert!(b.contains(&format!("#{first} to #{last} was in Parallel")), "{b}");
        assert!(!b.contains("Back to Normal"), "b never heard of Parallel: {b}");
        let a = c.hears("a").await.unwrap();
        assert!(a.contains("Back to Normal") && !a.contains("was in Parallel"), "a missed nothing: {a}");
        c.answers("a", "a normal").await;
        c.answers("b", "b normal").await;
        c.say(None, "more").await;
        let b = c.hears("b").await.unwrap();
        assert!(b.contains("a normal") && !b.contains("Parallel"), "as before, and said once: {b}");
        // It is kept over a restart, and an old chat is Normal.
        let kept: Workspace = serde_json::from_value(c.hub.with_ws(&c.p, |ws| serde_json::to_value(&*ws).unwrap())).unwrap();
        assert_eq!(kept.mode, c.hub.with_ws(&c.p, |ws| ws.mode.clone()));
        assert!(!serde_json::from_value::<Workspace>(json!({ "members": [], "messages": [] })).unwrap().mode.parallel);
    }

    #[tokio::test]
    async fn a_message_that_waited_is_handed_over_as_it_was_said() {
        let mut c = Chat::new(&["a", "b"]);
        c.mode(true);
        c.say(Some("a"), "first").await;
        c.hears("a").await.unwrap();
        c.say(Some("a"), "second, in Parallel").await;
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        c.mode(false);
        c.say(None, "third, in Normal").await;
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        c.answers("a", "one").await;
        let a = c.hears("a").await.unwrap();
        assert!(a.contains("second") && !a.contains("third"), "{a}");
        assert!(c.hub.rt(&c.p, |r| r.turn_parallel["a"]), "its turn is a Parallel one, folder and all");
        let place = c.hub.place(&c.p, &c.hub.with_ws(&c.p, |ws| ws.members[0].clone()), "/nowhere").await.unwrap();
        assert!(place.parallel);
        assert!(c.quiet("b").await, "the one in Normal waits for a, as ever");
        c.answers("a", "two").await;
        let (a, b) = (c.hears("a").await.unwrap(), c.hears("b").await.unwrap());
        assert!(a.contains("third") && a.contains("Back to Normal"), "{a}");
        assert!(b.contains("third") && !b.contains("second") && !b.contains("two"), "{b}");
        assert!(!c.hub.rt(&c.p, |r| r.turn_parallel["a"]));
    }

    #[tokio::test]
    async fn what_waits_for_one_goes_together_and_one_in_normal_before_it_goes_first() {
        let mut c = Chat::new(&["a", "b"]);
        c.say(Some("a"), "at work").await;
        c.hears("a").await.unwrap();
        c.say(Some("a"), "in Normal").await;
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        c.mode(true);
        for t in ["p one", "p two"] {
            c.say(Some("a"), t).await;
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        }
        c.answers("a", "done").await;
        let a = c.hears("a").await.unwrap();
        assert!(a.contains("in Normal") && !a.contains("p one"), "{a}");
        assert!(!c.hub.rt(&c.p, |r| r.turn_parallel["a"]));
        c.answers("a", "done").await;
        let a = c.hears("a").await.unwrap();
        assert!(a.contains("p one") && a.contains("p two") && !a.contains("in Normal"), "{a}");
    }

    #[tokio::test]
    async fn in_normal_all_are_told_what_the_others_said() {
        let mut c = Chat::new(&["a", "b"]);
        c.say(None, "one").await;
        c.hears("a").await.unwrap();
        c.hears("b").await.unwrap();
        c.answers("a", "a one").await;
        c.answers("b", "b one").await;
        c.say(None, "two").await;
        let (a, b) = (c.hears("a").await.unwrap(), c.hears("b").await.unwrap());
        assert!(a.contains("b one") && b.contains("a one"), "{a}\n---\n{b}");
    }

    #[tokio::test]
    async fn one_cards_send_now_stops_only_its_agent() {
        let mut c = Chat::new(&["a", "b"]);
        c.mode(true);
        c.say(None, "go").await;
        c.hears("a").await.unwrap();
        c.hears("b").await.unwrap();
        c.say(Some("a"), "one more").await;
        c.say(Some("b"), "for b").await;
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        assert!(c.hub.rt(&c.p, |r| r.force_one("a")));
        let members = c.hub.speakers(&c.p);
        assert_eq!(c.hub.rt(&c.p, |r| r.release(&members)), ["a"]);
        assert!(!c.hub.rt(&c.p, |r| r.force_one("a")), "nothing more waits for it");
        assert!(c.hub.rt(&c.p, |r| r.busy.contains("b") && r.queue.len() == 1), "b goes on, what waits for it too");
    }

    #[tokio::test]
    async fn rewinding_takes_the_stretches_after_it_away() {
        let c = Chat::new(&["a"]);
        c.hub.with_ws(&c.p, |ws| ws.mode = Mode { parallel: true, from: 30, past: vec![(2, 5), (8, 12), (20, 22)], ..Default::default() });
        c.hub.mode_rewound(&c.p, 10);
        c.hub.with_ws(&c.p, |ws| assert_eq!((ws.mode.past.clone(), ws.mode.from, ws.mode.parallel), (vec![(2, 5), (8, 9)], 10, true)));
    }

    fn sh(dir: &Path, cmd: &str) -> String {
        let out = Command::new("sh").arg("-c").arg(cmd).current_dir(dir).output().unwrap();
        assert!(out.status.success(), "{cmd}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    #[tokio::test]
    async fn each_works_in_its_own_copy_kept_from_one_time_to_the_next() {
        let d = std::env::temp_dir().join(format!("rq-par-{}", mid())).join("proj");
        std::fs::create_dir_all(&d).unwrap();
        let d = d.canonicalize().unwrap();
        sh(&d, "git init -q -b main && echo one > a.txt && git add -A && git -c user.name=t -c user.email=t@t commit -qm init");
        let c = Chat::new(&["a", "b"]);
        let cwd = d.to_string_lossy().to_string();
        let at = cwd.clone();
        let _ = c.hub.project_lookup.set(Box::new(move |_| Some(crate::agents::Project { id: "s".into(), cwd: at.clone(), home: None, prompt: String::new(), picks: vec![], skills: vec![], rules: vec![], limits: Default::default(), chats: vec![] })));
        let member = |n: usize| c.hub.with_ws(&c.p, |ws| ws.members[n].clone());
        c.hub.set_parallel(&c.p, true, &cwd).unwrap();
        assert!(!c.hub.with_ws(&c.p, |ws| ws.mode.shared));
        let a = c.hub.place(&c.p, &member(0), &cwd).await.unwrap();
        let b = c.hub.place(&c.p, &member(1), &cwd).await.unwrap();
        assert_ne!(a.dir, b.dir);
        let news = c.hub.mode_news(&c.p, "a", &a).unwrap().0;
        assert!(news.contains(&a.dir) && news.contains("node_modules"), "{news}");
        // Both change the same file: neither the other's nor the project's changes.
        std::fs::write(Path::new(&a.dir).join("a.txt"), "A\n").unwrap();
        std::fs::write(Path::new(&b.dir).join("a.txt"), "B\n").unwrap();
        std::fs::write(Path::new(&a.dir).join(".env"), "KEY=1\n").unwrap();
        c.hub.keep_copy(&c.p, "a").await;
        c.hub.keep_copy(&c.p, "b").await;
        assert_eq!(std::fs::read_to_string(d.join("a.txt")).unwrap(), "one\n");
        assert_eq!(sh(&d, "git status --porcelain"), "", "nor its status");
        assert_eq!(sh(Path::new(&a.dir), "git status --porcelain"), "?? .env", "what may be a secret is left out");
        assert!(c.hub.with_ws(&c.p, |ws| ws.messages.iter().any(|m| m.from == "a" && matches!(&m.body, Body::System { text } if text.contains(".env")))));
        // Edits of the project from the copy are refused; the copy's own aren't.
        let fence = std::fs::read(crate::gate::file(&c.p, "a").with_extension("fence")).unwrap();
        let fence: Value = serde_json::from_slice(&fence).unwrap();
        let edit = |p: &Path| crate::gate::outside(&json!({ "tool_name": "Edit", "cwd": a.dir, "tool_input": { "file_path": p } }), &fence).is_some();
        assert!(edit(&d.join("a.txt")) && edit(&Path::new(&b.dir).join("a.txt")) && edit(Path::new("../../../a.txt")) && edit(&d.join("new/dir/x.txt")));
        assert!(!edit(&Path::new(&a.dir).join("a.txt")) && !edit(Path::new("a.txt")) && !edit(&Path::new(&a.dir).join("new/dir/x.txt")) && !edit(Path::new("/tmp/x.txt")));
        let patch = |p: &str| crate::gate::outside(&json!({ "tool_name": "apply_patch", "cwd": a.dir, "tool_input": { "command": format!("*** Begin Patch\n*** Update File: {p}\n@@\n-one\n+two\n*** End Patch") } }), &fence).is_some();
        assert!(patch(&d.join("a.txt").to_string_lossy()) && !patch("a.txt"));
        // A command that wrote to the project: said in its card.
        c.hub.strayed(&c.p, "a", [d.join("a.txt").to_string_lossy().to_string(), format!("{}/a.txt", a.dir)].iter(), true);
        assert!(c.hub.with_ws(&c.p, |ws| ws.messages.last().is_some_and(|m| m.from == "a" && matches!(&m.body, Body::Error { text } if text.contains("a.txt") && !text.contains("worktrees")))));
        // One that was refused isn't said to be changed; the copy's own go by their names in the project.
        c.hub.note_edit(&c.p, "a", &d.join("no.txt").to_string_lossy());
        c.hub.note_edit(&c.p, "a", "a.txt");
        std::fs::write(Path::new(&a.dir).join("a.txt"), "A2\n").unwrap();
        c.hub.finish_turn(&c.p, "a", None);
        c.hub.with_ws(&c.p, |ws| {
            assert!(!ws.messages.iter().any(|m| matches!(&m.body, Body::Error { text } if text.contains("no.txt"))));
            assert!(matches!(&ws.messages.last().unwrap().body, Body::Changes { changed, .. } if changed.len() == 1 && changed[0].path == "a.txt"));
        });
        std::fs::write(Path::new(&a.dir).join("a.txt"), "A\n").unwrap();
        // To Normal: the project's folder; and Parallel again: the same copy, as it was left.
        c.hub.set_parallel(&c.p, false, &cwd).unwrap();
        let back = c.hub.place(&c.p, &member(0), &cwd).await.unwrap();
        assert_eq!((back.dir.as_str(), back.copy.is_none()), (cwd.as_str(), true));
        assert!(!crate::gate::file(&c.p, "a").with_extension("fence").exists());
        sh(&d, "echo more > b.txt && git add b.txt && git -c user.name=t -c user.email=t@t commit -qm more");
        c.hub.set_parallel(&c.p, true, &cwd).unwrap();
        c.hub.update_member(&c.p, "a", |m| m.alias = "renamed".into());
        let again = c.hub.place(&c.p, &member(0), &cwd).await.unwrap();
        assert_eq!(again.dir, a.dir);
        assert_eq!(std::fs::read_to_string(Path::new(&a.dir).join("a.txt")).unwrap(), "A\n");
        assert_eq!(again.copy.as_ref().unwrap().behind, 1, "and told what it hasn't");
        assert_eq!(sh(&d, "git worktree list | wc -l").trim(), "3", "none made twice");
        // Its folder thrown away: made again from its branch.
        std::fs::remove_dir_all(&a.dir).unwrap();
        let anew = c.hub.place(&c.p, &member(0), &cwd).await.unwrap();
        assert_eq!(anew.copy.unwrap().branch, again.copy.unwrap().branch);
        assert_eq!(std::fs::read_to_string(Path::new(&a.dir).join("a.txt")).unwrap(), "A\n");
        // Added to git by the agent itself, a secret is still left out, and still there.
        std::fs::write(Path::new(&a.dir).join("prod.pem"), "KEY\n").unwrap();
        std::fs::write(Path::new(&a.dir).join("ok.txt"), "ok\n").unwrap();
        sh(Path::new(&a.dir), "git add -f prod.pem ok.txt");
        c.hub.keep_copy(&c.p, "a").await;
        assert_eq!(sh(Path::new(&a.dir), "git ls-files prod.pem ok.txt"), "ok.txt");
        assert!(Path::new(&a.dir).join("prod.pem").exists());
        // A plan's task is worked on in the copy; the next agent is told where the first one's work is.
        let task = |id: &str, who: &str, state: &str| json!({ "id": id, "num": 1, "text": id, "by": "you", "created": 0, "state": state, "worker": who });
        let plan = |id: &str| serde_json::from_value::<crate::workspace::Plan>(json!({ "id": id, "num": 1, "name": id, "created": 0, "items": [task("t1", "a", "done"), task("t2", "b", "doing")] })).unwrap();
        c.hub.with_ws(&c.p, |ws| ws.todo_lists.push(plan("todo")));
        let wake = |plan: &str| {
            c.hub.push_msg(&c.p, msg("system", Body::Run { plan: plan.into(), task: None, text: "go".into(), woke: Some("b".into()), brief: String::new() }, false));
            c.hub.rt(&c.p, |r| r.bg.insert("b".into()));
        };
        wake("todo");
        let at = c.hub.place(&c.p, &member(1), &cwd).await.unwrap();
        assert_eq!(at.dir, b.dir);
        std::fs::write(Path::new(&a.dir).join("ok.txt"), "just done\n").unwrap();
        let news = c.hub.plan_news(&c.p, &member(1), &at).await.unwrap();
        assert_eq!(sh(&d, &format!("git show {}:ok.txt", member(0).copy.unwrap().branch)), "just done", "its turn isn't over yet");
        assert!(news.contains(&member(0).copy.unwrap().branch) && !news.contains(&member(1).copy.unwrap().branch), "{news}");
        // A workflow's step is in the project, and says so.
        let mut run = plan("run");
        run.from = Some(serde_json::from_value(json!({ "workflow": "w", "version": 1 })).unwrap());
        c.hub.with_ws(&c.p, |ws| ws.todo_lists.push(run));
        wake("run");
        let at = c.hub.place(&c.p, &member(1), &cwd).await.unwrap();
        assert_eq!((at.dir.as_str(), at.copy.is_none()), (cwd.as_str(), true));
        assert!(c.hub.plan_news(&c.p, &member(1), &at).await.unwrap().contains("workflow"));
        c.hub.rt(&c.p, |r| r.bg.remove("b"));
        assert_eq!(c.hub.place(&c.p, &member(1), &cwd).await.unwrap().dir, b.dir);
        // Taken out of the chat in the middle of its work: that is kept, and it finds it when it is back.
        std::fs::write(Path::new(&a.dir).join("a.txt"), "half\n").unwrap();
        let gone = member(0);
        c.hub.remove_agent(&c.p, "a", Some(cwd.clone())).await;
        assert_eq!(sh(Path::new(&a.dir), "git status --porcelain -- a.txt"), "");
        assert_eq!(sh(&d, &format!("git show {}:a.txt", gone.copy.as_ref().unwrap().branch)), "half");
        assert_eq!(std::fs::read_to_string(d.join("a.txt")).unwrap(), "one\n");
        let branch = gone.copy.clone().unwrap().branch;
        assert!(c.hub.with_ws(&c.p, |ws| ws.messages.iter().any(|m| m.from == "a" && matches!(&m.body, Body::System { text } if text.contains(&branch)))));
        c.hub.restore_agents(&c.p, vec![gone]).unwrap();
        let back = c.hub.with_ws(&c.p, |ws| ws.members.iter().find(|m| m.id == "a").cloned().unwrap());
        assert_eq!(c.hub.place(&c.p, &back, &cwd).await.unwrap().dir, a.dir);
        let _ = std::fs::remove_dir_all(d.parent().unwrap());
    }

    #[test]
    fn nothing_is_committed_anywhere_but_in_a_copy() {
        let d = std::env::temp_dir().join(format!("rq-par-{}", mid()));
        std::fs::create_dir_all(&d).unwrap();
        sh(&d, "git init -q -b main && echo one > a.txt && git add -A && git -c user.name=t -c user.email=t@t commit -qm init && echo two > a.txt");
        let was = sh(&d, "git rev-parse HEAD; git status --porcelain");
        assert!(worktree::commit_copy(&d, "main", "x").is_err());
        assert!(worktree::commit_copy(&d, "rq/chat-a", "x").is_err());
        let cwd = d.to_string_lossy().to_string();
        let copy = worktree::chat_copy(&cwd, None, "k", "名字 a").unwrap().unwrap();
        assert!(copy.branch.is_ascii(), "{}", copy.branch);
        std::fs::write(copy.top.join("a.txt"), "three\n").unwrap();
        sh(&copy.top, "git checkout -q -b mine");
        assert!(worktree::commit_copy(&copy.top, &copy.branch, "x").is_err(), "on a branch of the agent's choosing: left alone");
        assert_eq!(sh(&d, "git rev-parse HEAD; git status --porcelain"), was);
        // The same agent of a chat copied from this one, in another folder of the repository: a
        // branch of its own, from the first's work where it had that, else from the project's.
        std::fs::write(copy.top.join("a.txt"), "work\n").unwrap();
        sh(&copy.top, &format!("git switch -q {}", copy.branch));
        worktree::commit_copy(&copy.top, &copy.branch, "x").unwrap();
        let fresh = worktree::chat_copy(&cwd, None, "k2", "名字 a").unwrap().unwrap();
        assert_eq!((fresh.branch.clone(), sh(&fresh.top, "cat a.txt").as_str()), (format!("{}-2", copy.branch), "one"));
        let kept = worktree::chat_copy(&cwd, Some(copy.branch.clone()), "k3", "名字 a").unwrap().unwrap();
        assert_eq!((kept.branch.clone(), sh(&kept.top, "cat a.txt").as_str()), (format!("{}-3", copy.branch), "work"));
        assert_eq!(worktree::chat_copy(&cwd, Some(kept.branch.clone()), "k3", "名字 a").unwrap().unwrap().branch, kept.branch, "the same one ever after");
        assert!(!worktree::can_copy("/"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_command_that_reaches_the_project_is_told_from_one_in_the_copy() {
        let r = crate::work::reaches;
        assert!(r("echo x > /w/proj/a.txt", "/w/proj") && r("cd ../../.. && echo", "/w/proj") && r("cat /w/proj", "/w/proj"));
        assert!(!r("cd /w/proj/.recursion/worktrees/chat-a && make", "/w/proj") && !r("ls /w/project2", "/w/proj") && !r("sed -i a.txt", "/w/proj"));
    }
}
