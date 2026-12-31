//! How a turn ends, whatever ends it, and the look that frees what no turn keeps.

use super::*;

/// How long a lock, files or a round put off may be kept by no turn before they are let go.
pub(super) const LOOSE_MS: u64 = if cfg!(test) { 1500 } else { 30_000 };
/// How often that is looked at, while anything is kept.
const LOOK_MS: u64 = if cfg!(test) { 100 } else { 5_000 };
/// A turn on its way to an agent, or being wound up, this long is said in the log (once).
const SLOW_MS: u64 = if cfg!(test) { 3_000 } else { 60_000 };

/// A turn on its way to an agent (`trigger`, `deliver`) or being wound up (`turn_ended`): what the
/// agent keeps isn't taken for kept by no turn meanwhile. Gone when dropped.
pub(super) struct Transit {
    hub: Arc<Hub>,
    panel: String,
    member: String,
}

/// Of each agent with a turn on its way: since when, where it is at, how many, said in the log.
#[derive(Default)]
pub(super) struct Way {
    since: u64,
    stage: &'static str,
    n: u32,
    told: bool,
}

impl Drop for Transit {
    fn drop(&mut self) {
        self.hub.rt(&self.panel, |r| {
            if let Some(w) = r.transit.get_mut(&self.member) {
                w.n = w.n.saturating_sub(1);
                if w.n == 0 {
                    r.transit.remove(&self.member);
                }
            }
        });
    }
}

impl Hub {
    pub(super) fn transit(self: &Arc<Self>, panel: &str, member: &str, stage: &'static str) -> Transit {
        self.rt(panel, |r| {
            let w = r.transit.entry(member.to_string()).or_insert_with(|| Way { since: now_ms(), ..Default::default() });
            w.stage = stage;
            w.n += 1;
        });
        self.look_after(panel);
        Transit { hub: self.clone(), panel: panel.to_string(), member: member.to_string() }
    }

    /// Where a turn on its way is at: said in the log if it takes too long.
    pub(super) fn at_stage(&self, panel: &str, member: &str, stage: &'static str) {
        self.rt(panel, |r| {
            if let Some(w) = r.transit.get_mut(member) {
                w.stage = stage;
            }
        });
    }

    /// A turn was handed to the agent's process running now: the end that process says is its.
    pub(super) fn turn_on(&self, panel: &str, member: &str) {
        let generation = self.procs.lock().unwrap().get(&(panel.to_string(), member.to_string())).map(|p| p.generation);
        if let Some(g) = generation {
            self.rt(panel, |r| r.turn_gen.insert(member.to_string(), g));
        }
    }

    /// The end said by a process no longer the agent's, of a turn a later one on another process
    /// followed: not the end of the turn in progress, which keeps its lock and files.
    pub(super) fn stale_end(&self, panel: &str, member: &str, generation: u64) -> bool {
        self.rt(panel, |r| r.turn_gen.get(member).is_some_and(|g| *g != generation))
    }

    /// The agent's turn is over, however it ended (its CLI said so, it was stopped, its process
    /// went): it is idle, and is handed the round that came for it meanwhile, or lets go of its
    /// files and lock, and what waited for them goes.
    pub(super) async fn turn_over(self: &Arc<Self>, panel: &str, member: &str, cwd: &str) {
        // (Compacting in the middle of its turn, by itself, it is over with the turn.)
        let compacts = self.is_compacting(panel, member);
        self.update_member(panel, member, |m| {
            if !compacts || m.status != MemberStatus::Compacting {
                m.status = MemberStatus::Idle;
            }
        });
        if self.rt(panel, |r| r.pending.remove(member)) {
            self.trigger(panel, member, cwd).await;
        } else {
            self.member_done(panel, member, cwd).await;
        }
    }

    /// While anything is kept (locks, files, rounds put off), it is looked at now and then.
    pub(super) fn look_if_kept(self: &Arc<Self>, panel: &str) {
        if self.rt(panel, |r| !(r.busy.is_empty() && r.writes.is_empty() && r.pending.is_empty())) {
            self.look_after(panel);
        }
    }

    fn look_after(self: &Arc<Self>, panel: &str) {
        if self.rt(panel, |r| std::mem::replace(&mut r.looking, true)) {
            return;
        }
        let (hub, panel) = (self.clone(), panel.to_string());
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_millis(LOOK_MS)).await;
                hub.look(&panel).await;
                let done = hub.rt(&panel, |r| {
                    let done = r.busy.is_empty() && r.writes.is_empty() && r.pending.is_empty() && r.transit.is_empty();
                    if done {
                        r.looking = false;
                        r.loose_since.clear();
                    }
                    done
                });
                if done {
                    break;
                }
            }
        });
    }

    /// A lock, files or a round put off that an idle agent has kept a while with no turn on its
    /// way to it or being wound up: let go, said in the log. Compacting, asking the human, being
    /// handed a turn, answering: it keeps them. (What its processes left running still keeps
    /// files from others: that is `make_way`'s, when they are handed over.)
    async fn look(self: &Arc<Self>, panel: &str) {
        let now = now_ms();
        let status: HashMap<String, MemberStatus> = self.with_ws(panel, |ws| ws.members.iter().map(|m| (m.id.clone(), m.status)).collect());
        let asking: HashSet<String> = self.perms.lock().unwrap().values().filter(|p| p.panel == panel).map(|p| p.member.clone()).collect();
        let (loose, slow, cwd) = self.rt(panel, |r| {
            let mut slow = vec![];
            for (m, w) in r.transit.iter_mut() {
                if !w.told && now.saturating_sub(w.since) >= SLOW_MS {
                    w.told = true;
                    slow.push((m.clone(), w.stage, now.saturating_sub(w.since)));
                }
            }
            let kept: HashSet<String> = r.busy.iter().chain(r.writes.keys()).chain(r.pending.iter()).cloned().collect();
            r.loose_since.retain(|m, _| kept.contains(m));
            let mut loose = vec![];
            for m in kept {
                let free = status.get(&m).is_none_or(|s| *s == MemberStatus::Idle) && !r.transit.contains_key(&m) && !r.compacting.contains_key(&m) && !asking.contains(&m);
                if !free {
                    r.loose_since.remove(&m);
                    continue;
                }
                let since = *r.loose_since.entry(m.clone()).or_insert(now);
                if now.saturating_sub(since) >= LOOSE_MS {
                    r.loose_since.remove(&m);
                    loose.push((r.busy.contains(&m), r.writes.contains_key(&m), r.pending.contains(&m), now.saturating_sub(since), r.handed.get(&m).copied().unwrap_or(0), m));
                }
            }
            (loose, slow, r.cwd.clone())
        });
        for (member, stage, ms) in slow {
            tracing::warn!(panel, member, stage, secs = ms / 1000, "a turn on its way to an agent, or being wound up, is taking long");
        }
        for (lock, files, pending, ms, handed, member) in loose {
            // One let go before it may have set this one going.
            if !self.still_loose(panel, &member, handed) {
                continue;
            }
            tracing::warn!(panel, member, lock, files, pending, secs = ms / 1000, "an idle agent kept what no turn of its keeps (lock: the queue's; files: the master's hand-out; pending: a round for a turn already over): let go");
            self.turn_over(panel, &member, &cwd).await;
        }
    }
}

impl Hub {
    /// Whether what an idle agent kept is still what it was seen with, now that it is its turn to be
    /// let go. Then it has its lock from here on, so no round can be handed to it before `turn_over`
    /// lets go of all it has.
    fn still_loose(&self, panel: &str, member: &str, handed: u64) -> bool {
        let had = self.rt(panel, |r| {
            let same = r.handed.get(member).copied().unwrap_or(0) == handed && !r.transit.contains_key(member) && !r.compacting.contains_key(member);
            let kept = r.busy.contains(member) || r.writes.contains_key(member) || r.pending.contains(member);
            (same && kept).then(|| !r.busy.insert(member.to_string()))
        });
        let Some(had) = had else { return false };
        // At it by itself since (background work of its came in): it keeps what it has.
        let idle = self.with_ws(panel, |ws| ws.members.iter().find(|m| m.id == member).is_none_or(|m| m.status == MemberStatus::Idle));
        if !idle && !had {
            self.rt(panel, |r| r.busy.remove(member));
        }
        idle
    }
}

/// Waits until an agent's process is gone. Not by holding on to it: one that has closed its output
/// but doesn't go would keep whoever wants to end it waiting for good, and with them every turn
/// that needs its files.
pub(super) async fn exited(child: &tokio::sync::Mutex<tokio::process::Child>) -> Option<std::process::ExitStatus> {
    loop {
        match child.lock().await.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) => {}
            Err(_) => return None,
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
}

/// (A plain fn: the reader's future type doesn't recurse into `turn_over` → `deliver`.)
pub(super) fn spawn_turn_over(hub: Arc<Hub>, panel: String, member: String, cwd: String) {
    tokio::spawn(async move { hub.turn_over(&panel, &member, &cwd).await });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::boxed::Hold;
    use crate::agents::parallel::tests::Chat;

    /// Its CLI says the turn is over, as Claude does once stopped.
    fn ends(c: &Chat, who: &str, generation: u64) {
        let mut r = ClaudeReader::new(c.hub.clone(), c.p.clone(), who.into(), generation, "/tmp".into());
        r.handle(json!({ "type": "result", "subtype": "error_during_execution", "is_error": true, "session_id": "s1", "usage": {} }));
    }

    fn led(names: &[&str]) -> (Chat, std::path::PathBuf) {
        let c = Chat::new(names);
        c.hub.set_master(&c.p, Some("a")).unwrap();
        let d = std::env::temp_dir().join(format!("rq-ends-{}", crate::model::new_id()));
        std::fs::create_dir_all(d.join("cart")).unwrap();
        c.hub.rt(&c.p, |r| {
            r.held_in_test = true;
            r.cwd = d.display().to_string();
        });
        (c, d)
    }

    fn queued(c: &Chat) -> Value {
        c.hub.round_state(&c.p)["waiting"].clone()
    }

    async fn stopped_then_the_next_reaches_it(mut c: Chat) {
        c.say(Some("a"), "first").await;
        assert!(c.hears("a").await.unwrap().contains("first"));
        c.say(Some("a"), "second").await;
        assert!(c.quiet("a").await, "it is still at the first");
        c.hub.interrupt(&c.p, "a").await;
        ends(&c, "a", 1);
        let a = c.hears("a").await.expect("the message that waited reaches it once it stopped");
        assert!(a.contains("second"), "{a}");
        assert_eq!(queued(&c), json!([]));
    }

    #[tokio::test]
    async fn stopped_with_no_master_the_next_message_reaches_it() {
        stopped_then_the_next_reaches_it(Chat::new(&["a", "b"])).await;
    }

    #[tokio::test]
    async fn stopped_with_a_master_the_next_message_reaches_it() {
        let (c, d) = led(&["a", "b"]);
        stopped_then_the_next_reaches_it(c).await;
        let _ = std::fs::remove_dir_all(d);
    }

    /// "Interrupt and send": the lock is taken from the turn being stopped. Once that turn is
    /// over the message goes, and once it is answered nothing is left waiting or locked.
    #[tokio::test]
    async fn interrupt_and_send_goes_once_the_stopped_turn_is_over_and_leaves_nothing_locked() {
        let mut c = Chat::new(&["a"]);
        c.say(None, "first").await;
        c.hears("a").await.unwrap();
        c.say(None, "second").await;
        assert!(c.quiet("a").await);
        c.hub.send_now(&c.p, "/tmp".into()).await;
        ends(&c, "a", 1);
        assert!(c.hears("a").await.unwrap().contains("second"));
        c.answers("a", "done").await;
        c.say(None, "third").await;
        assert!(c.hears("a").await.unwrap().contains("third"), "its lock was let go");
    }

    /// The end of a turn on a process since replaced comes late: the turn handed to the new
    /// process goes on, its lock and files kept.
    #[tokio::test]
    async fn a_late_end_of_an_earlier_process_leaves_the_turn_after_alone() {
        let mut c = Chat::new(&["a", "b"]);
        c.say(Some("a"), "first").await;
        c.hears("a").await.unwrap();
        // Its process goes (stopped by force) and a new one takes the next turn.
        let old = c.hub.procs.lock().unwrap().remove(&(c.p.clone(), "a".to_string())).unwrap();
        let mut child = tokio::process::Command::new("/bin/cat").stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).kill_on_drop(true).spawn().unwrap();
        let stdin = child.stdin.take().unwrap();
        c.hub.procs.lock().unwrap().insert((c.p.clone(), "a".into()), Proc { stdin: Arc::new(tokio::sync::Mutex::new(stdin)), child: Arc::new(tokio::sync::Mutex::new(child)), generation: 2, ..old });
        c.hub.update_member(&c.p, "a", |m| m.status = MemberStatus::Idle);
        c.hub.rt(&c.p, |r| r.busy.remove("a"));
        c.say(Some("a"), "second").await;
        // (Handed to the new process, which says nothing back.)
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        assert_eq!(c.hub.with_ws(&c.p, |ws| ws.members[0].status), MemberStatus::Thinking, "the new turn is on");
        ends(&c, "a", 1);
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        assert_eq!(c.hub.with_ws(&c.p, |ws| ws.members[0].status), MemberStatus::Thinking, "not ended by the old one");
        assert!(c.hub.rt(&c.p, |r| r.busy.contains("a")), "its lock is kept");
        c.say(Some("a"), "third").await;
        assert_eq!(queued(&c).as_array().map(|a| a.len()), Some(1), "what comes next waits for it");
    }

    /// A task waits for files another holds; that one's files go with no lock of its own to let
    /// go (stopped by force, or compacting): what waited goes.
    async fn files_let_go(end: impl AsyncFnOnce(&Chat)) {
        let (mut c, d) = led(&["a", "b", "e"]);
        c.hub.rt(&c.p, |r| drop(r.writes.insert("b".into(), Hold::Only(vec!["cart".into()]))));
        let m = c.hub.push_msg(&c.p, msg("system", Body::Run { plan: "p1".into(), task: None, text: "do task 2".into(), woke: Some("e".into()), brief: "do task 2".into() }, false));
        c.hub.queue_round(&c.p, Some(vec!["e".into()]), r_cwd(&c), Some((m.id, m.seq)));
        assert!(c.quiet("e").await, "a task waits while another changes files");
        end(&c).await;
        assert!(c.hub.rt(&c.p, |r| r.queue.is_empty() && r.busy.contains("e")), "the files are free: the task goes at once");
        assert!(c.hears("e").await.is_some());
        let _ = std::fs::remove_dir_all(d);
    }

    fn r_cwd(c: &Chat) -> String {
        c.hub.rt(&c.p, |r| r.cwd.clone())
    }

    #[tokio::test]
    async fn files_let_go_with_no_lock_free_what_waits_for_them() {
        files_let_go(async |c: &Chat| c.hub.member_done(&c.p, "b", &r_cwd(c)).await).await;
    }

    #[tokio::test]
    async fn a_compact_over_frees_what_waits_for_its_files() {
        files_let_go(async |c: &Chat| {
            let cwd = r_cwd(c);
            c.hub.rt(&c.p, |r| drop(r.compacting.insert("b".into(), cwd)));
            c.hub.compact_done(&c.p, "b", None, None).await
        })
        .await;
    }

    /// A lock no turn keeps (an idle agent, nothing on its way to it): let go after a while, and
    /// what waited for it goes.
    #[tokio::test]
    async fn a_lock_no_turn_keeps_is_let_go_and_what_waits_goes() {
        let mut c = Chat::new(&["a"]);
        c.hub.rt(&c.p, |r| r.busy.insert("a".into()));
        c.say(None, "hello").await;
        assert!(c.quiet("a").await);
        assert!(c.hears("a").await.unwrap().contains("hello"));
    }

    /// Two are found at once, and letting the one go hands both a round: the other is at that now.
    #[tokio::test]
    async fn one_set_going_by_anothers_lock_let_go_keeps_its_own() {
        // (Which is let go first is chance: often enough for both.)
        for _ in 0..8 {
            let mut c = Chat::new(&["a", "b"]);
            c.hub.rt(&c.p, |r| {
                r.busy.insert("a".into());
                r.writes.insert("b".into(), Hold::Only(vec!["cart".into()]));
            });
            c.say(None, "both of you").await;
            assert!(c.hears("a").await.unwrap().contains("both") && c.hears("b").await.unwrap().contains("both"));
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            for m in ["a", "b"] {
                let at_it = c.hub.with_ws(&c.p, |ws| ws.members.iter().any(|x| x.id == m && x.status != MemberStatus::Idle));
                assert!(at_it && c.hub.rt(&c.p, |r| r.busy.contains(m)), "{m} is at its turn, its lock with it");
            }
        }
    }

    #[tokio::test]
    async fn what_was_seen_is_looked_at_again_before_it_is_let_go() {
        let c = Chat::new(&["a"]);
        let kept = |f: &dyn Fn(&mut Runtime)| {
            c.hub.rt(&c.p, |r| {
                (r.busy, r.handed, r.transit) = Default::default();
                r.busy.insert("a".into());
                f(r);
            });
            c.hub.still_loose(&c.p, "a", 0)
        };
        assert!(kept(&|_| ()));
        assert!(!kept(&|r| drop(r.handed.insert("a".into(), 1))), "a new round's");
        assert!(!kept(&|r| drop(r.transit.insert("a".into(), Way::default()))), "one on its way");
        assert!(!kept(&|r| drop(r.busy.remove("a"))), "nothing kept any more");
        c.hub.update_member(&c.p, "a", |m| m.status = MemberStatus::Thinking);
        assert!(!kept(&|_| ()), "at it by itself");
        assert!(c.hub.rt(&c.p, |r| r.busy.contains("a")), "a lock it had it keeps");
        // With files only: the lock taken to look isn't left behind.
        let files = |r: &mut Runtime| {
            r.busy.clear();
            r.writes.insert("a".into(), Hold::Only(vec!["cart".into()]));
        };
        assert!(!kept(&files));
        assert!(c.hub.rt(&c.p, |r| r.busy.is_empty() && r.writes.contains_key("a")));
    }

    /// Files no turn keeps go the same way, and so does a round put off for a turn already over.
    #[tokio::test]
    async fn files_and_a_round_no_turn_keeps_are_let_go() {
        let (mut c, d) = led(&["a", "b", "e"]);
        c.hub.rt(&c.p, |r| drop(r.writes.insert("b".into(), Hold::Only(vec!["cart".into()]))));
        let m = c.hub.push_msg(&c.p, msg("system", Body::Run { plan: "p1".into(), task: None, text: "do task 2".into(), woke: Some("e".into()), brief: "do task 2".into() }, false));
        c.hub.queue_round(&c.p, Some(vec!["e".into()]), r_cwd(&c), Some((m.id, m.seq)));
        assert!(c.quiet("e").await);
        assert!(c.hears("e").await.is_some(), "b's files were let go");
        // A round put off till a turn ends that ended unheard.
        c.hub.push_msg(&c.p, msg("you", Body::Text { text: "for b".into() }, false));
        c.hub.rt(&c.p, |r| {
            r.busy.insert("b".into());
            r.pending.insert("b".into());
        });
        c.hub.pump(&c.p, &r_cwd(&c)).await;
        assert!(c.hears("b").await.unwrap().contains("for b"));
        let _ = std::fs::remove_dir_all(d);
    }

    /// Claude makes room by itself in the middle of a turn: said while it lasts, and gone with it.
    #[tokio::test]
    async fn compacting_by_itself_is_said_and_ends_with_it_or_with_the_turn() {
        let c = Chat::new(&["a"]);
        let status = || c.hub.with_ws(&c.p, |ws| ws.members[0].status);
        let mut r = ClaudeReader::new(c.hub.clone(), c.p.clone(), "a".into(), 1, "/tmp".into());
        let mut says = |s: Value| r.handle(json!({ "type": "system", "subtype": "status", "status": s }));
        says("compacting".into());
        assert_eq!(status(), MemberStatus::Idle, "not in a turn");
        c.hub.update_member(&c.p, "a", |m| m.status = MemberStatus::Thinking);
        let began = c.hub.with_ws(&c.p, |ws| ws.members[0].busy_at);
        says("compacting".into());
        assert_eq!(status(), MemberStatus::Compacting);
        says(Value::Null);
        assert_eq!(status(), MemberStatus::Thinking);
        assert_eq!(c.hub.with_ws(&c.p, |ws| ws.members[0].busy_at), began, "the same turn");
        // Stopped, or its process gone, while it does.
        says("compacting".into());
        c.hub.turn_over(&c.p, "a", "/tmp").await;
        assert_eq!(status(), MemberStatus::Idle);
        // One asked for says its own end.
        c.hub.rt(&c.p, |r| r.compacting.insert("a".into(), "/tmp".into()));
        c.hub.update_member(&c.p, "a", |m| m.status = MemberStatus::Compacting);
        says(Value::Null);
        assert_eq!(status(), MemberStatus::Compacting);
    }

    /// Compacting, asking the human, being handed its turn: not taken for stuck, however long.
    #[tokio::test]
    async fn one_at_something_keeps_its_lock() {
        let c = Chat::new(&["a", "b", "e"]);
        c.hub.rt(&c.p, |r| {
            r.busy.extend(["a".to_string(), "b".into(), "e".into()]);
            r.compacting.insert("a".into(), "/tmp".into());
        });
        c.hub.update_member(&c.p, "a", |m| m.status = MemberStatus::Compacting);
        c.hub.update_member(&c.p, "b", |m| m.status = MemberStatus::WaitingPermission);
        let _handed = c.hub.transit(&c.p, "e", "make_way");
        c.hub.pump(&c.p, "/tmp").await;
        tokio::time::sleep(std::time::Duration::from_millis(3 * LOOSE_MS)).await;
        assert!(c.hub.rt(&c.p, |r| ["a", "b", "e"].iter().all(|m| r.busy.contains(*m))));
    }

    #[tokio::test]
    async fn one_that_closed_its_output_and_stays_can_still_be_ended() {
        let c = Chat::new(&["a"]);
        let child = tokio::process::Command::new("/bin/sh").args(["-c", "exec >&- 2>&-; exec sleep 60"]).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).kill_on_drop(true).spawn().unwrap();
        let child = Arc::new(tokio::sync::Mutex::new(child));
        c.hub.procs.lock().unwrap().get_mut(&(c.p.clone(), "a".into())).unwrap().child = child.clone();
        // As the reader does once nothing more comes.
        let seen = tokio::spawn(async move { exited(&child).await });
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        tokio::time::timeout(std::time::Duration::from_secs(8), c.hub.kill(&c.p, "a")).await.expect("it is ended");
        assert!(seen.await.unwrap().is_some_and(|s| !s.success()));
    }
}
