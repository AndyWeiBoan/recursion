//! Plans that run by themselves. Otherwise Recursion doesn't hand tasks out (plans.rs); a plan the
//! human sets running is different: as soon as one of its tasks may start, Recursion picks who
//! does it, takes the task for them and wakes them with its card, the way a human message would.
//!
//! Who: the task's `assign` (anyone, or a member; a role reads as anyone until roles come), its tie
//! to the step before (the same member, or another one), then a health check (logged in, quota
//! left for the human, context not nearly full, not busy) and, among the healthy, whoever has the
//! most quota and the least context. Nobody fit: the task waits and the chat says why. A plan that
//! wakes members three times without a task getting done pauses; a member that ends its turn
//! without finishing its task is reminded once, then the task waits for the human. The rest of
//! the plan goes on meanwhile. Every wake and skip is a line in the chat (`Body::Run`).

use super::plans::{event, labels, open_step, steps, stopper, through};
use super::{msg, Hub};
use crate::i18n::tr;
use crate::workspace::{now_ms, Assign, Auto, Body, Member, MemberStatus, Plan, PlanKind, Rel, TaskState};
use std::sync::Arc;

/// The share of an account's 5-hour quota left to the human: no wakes past it.
const RESERVE: f64 = 0.30;
/// The week's quota: no wakes once it is nearly gone (the 5-hour window refills, the week doesn't soon).
const WEEK_MAX: f64 = 0.95;
/// Past this share of its context a member isn't woken (it would compact mid-task).
const CONTEXT_MAX: f64 = 0.80;
/// Usage older than this (the provider stopped answering) is unknown: no new wakes on it.
const USAGE_STALE_MS: u64 = 15 * 60 * 1000;
/// Wakes in a row with no task done before the plan pauses.
const IDLE_WAKES: u32 = 3;

/// A member woken for a task.
struct Wake {
    member: String,
    task: String,
    brief: String,
}

impl Hub {
    /// Sets a plan running by itself, or pauses it.
    pub fn plan_auto(&self, panel: &str, list: &str, on: bool) -> Result<(), String> {
        let (id, name) = self.with_list(panel, list, |l| {
            if on && l.items.iter().all(|t| through(t) || t.archived) {
                return Err(tr!("auto.err.nothing"));
            }
            match (&mut l.auto, on) {
                (Some(a), true) => (a.paused, a.why, a.idle_wakes) = (false, String::new(), 0),
                (None, true) => l.auto = Some(Auto { started: now_ms(), done_seen: done_count(l), ..Default::default() }),
                (Some(a), false) => (a.paused, a.why) = (true, tr!("auto.why.byYou")),
                (None, false) => {}
            }
            Ok((l.id.clone(), l.name.clone()))
        })?;
        self.run_line(panel, &id, None, tr!(if on { "auto.started" } else { "auto.paused" }, plan = name));
        self.kick(panel);
        Ok(())
    }

    /// Something about the plans changed: look at the chat's running ones soon.
    pub(super) fn kick(&self, panel: &str) {
        self.kicked.lock().unwrap().insert(panel.to_string());
        self.kick_notify.notify_one();
    }

    /// Hands out the tasks of running plans: on every change, and every half minute (a member
    /// that was busy, or out of quota, may be free now).
    pub async fn auto_loop(self: Arc<Self>) {
        loop {
            tokio::select! {
                _ = self.kick_notify.notified() => {}
                _ = tokio::time::sleep(std::time::Duration::from_secs(30)) => {
                    let running: Vec<String> = self.workspaces.lock().unwrap().iter().filter(|(_, ws)| ws.todo_lists.iter().any(|l| l.auto.as_ref().is_some_and(|a| !a.paused))).map(|(p, _)| p.clone()).collect();
                    self.kicked.lock().unwrap().extend(running);
                }
            }
            let panels: Vec<String> = std::mem::take(&mut *self.kicked.lock().unwrap()).into_iter().collect();
            for p in panels {
                self.dispatch(&p);
            }
        }
    }

    fn dispatch(self: &Arc<Self>, panel: &str) {
        let Some(cwd) = self.project_lookup.get().and_then(|f| f(panel)).map(|p| p.cwd) else { return };
        let plans: Vec<String> = self.with_ws(panel, |ws| ws.todo_lists.iter().filter(|l| l.auto.as_ref().is_some_and(|a| !a.paused)).map(|l| l.id.clone()).collect());
        for plan in plans {
            let members: Vec<Member> = self.with_ws(panel, |ws| ws.members.clone());
            // Busy: answering now, or holding a task of any plan.
            let mut busy: Vec<String> = self.with_ws(panel, |ws| {
                let holding = ws.todo_lists.iter().flat_map(|l| &l.items).filter(|t| matches!(t.state, TaskState::Doing | TaskState::Waiting)).filter_map(|t| t.worker.clone());
                members.iter().filter(|m| m.status != MemberStatus::Idle).map(|m| m.id.clone()).chain(holding).collect()
            });
            let health = |m: &Member| self.health(m);
            // Told only when something changed: telling triggers another look (`kick`).
            let Some((wakes, lines, changed)) = self.with_ws(panel, |ws| {
                let l = ws.todo_lists.iter_mut().find(|l| l.id == plan)?;
                let before = serde_json::to_string(&l.auto).ok();
                let (wakes, lines) = hand_out(l, &members, &mut busy, &health);
                let changed = !wakes.is_empty() || serde_json::to_string(&l.auto).ok() != before;
                Some((wakes, lines, changed))
            }) else { continue };
            if changed {
                self.emit_todos(panel);
            }
            // Tasks that went on after the human decided: their member carries on.
            let decided: Vec<(String, String, String)> = self.with_ws(panel, |ws| {
                let Some(l) = ws.todo_lists.iter_mut().find(|l| l.id == plan) else { return vec![] };
                let lb = labels(&l.items);
                let idle = |w: &str| members.iter().any(|m| m.id == w && m.status == MemberStatus::Idle);
                let mut out = vec![];
                for (i, t) in l.items.iter_mut().enumerate() {
                    let Some(w) = t.worker.clone() else { continue };
                    if t.state == TaskState::Doing && t.log.last().is_some_and(|e| e.what == "decided") && idle(&w) {
                        event(t, "auto", "rewoke", None);
                        out.push((w, format!("{}「{}」", lb[i], t.text), format!("The human decided on your proposal (the outcome is above). Carry on with task {} \"{}\" of plan \"#{}\", and finish it with task_done (or task_fail saying why).", lb[i], t.text, l.num)));
                    }
                }
                out
            });
            for (member, task, brief) in decided {
                let alias = members.iter().find(|m| m.id == member).map(|m| m.alias.clone()).unwrap_or_default();
                let m = self.push_msg(panel, msg("system", Body::Run { plan: plan.clone(), task: Some(task.clone()), text: tr!("auto.goOn", task = task, alias = alias), to: Some(member.clone()), brief }, false));
                self.queue_round(panel, Some(vec![member]), cwd.clone(), Some((m.id, m.seq)));
            }
            for (task, text) in lines {
                self.run_line(panel, &plan, task, text);
            }
            for w in wakes {
                let alias = members.iter().find(|m| m.id == w.member).map(|m| m.alias.clone()).unwrap_or_default();
                let name = self.with_ws(panel, |ws| ws.todo_lists.iter().find(|l| l.id == plan).map(|l| l.name.clone())).unwrap_or_default();
                let text = tr!("auto.wake", plan = name, task = w.task, alias = alias);
                let m = self.push_msg(panel, msg("system", Body::Run { plan: plan.clone(), task: Some(w.task), text, to: Some(w.member.clone()), brief: w.brief }, false));
                self.queue_round(panel, Some(vec![w.member]), cwd.clone(), Some((m.id, m.seq)));
            }
        }
    }

    /// Why a member can't be woken now (None: it can), and how much quota and context it has used.
    fn health(&self, m: &Member) -> (Option<String>, f64, f64) {
        let ctx = if m.context_window > 0 { m.context_used as f64 / m.context_window as f64 } else { 0.0 };
        let account = self.accounts.get(&self.accounts.resolve(m.kind, m.account.as_deref()));
        let usage = |k: &str| account.as_ref().and_then(|a| a.usage.get(k).copied()).unwrap_or(0.0);
        let (used, week) = (usage("five_hour"), usage("seven_day"));
        let why = match &account {
            Some(a) if a.expired.is_some() || !a.logged_in => Some(tr!("auto.skip.login", alias = m.alias)),
            Some(a) if a.usage_at > 0 && now_ms().saturating_sub(a.usage_at) > USAGE_STALE_MS => Some(tr!("auto.skip.unknown", alias = m.alias)),
            _ if used >= 1.0 - RESERVE => Some(tr!("auto.skip.quota", alias = m.alias, pct = (used * 100.0).round() as u64)),
            _ if week >= WEEK_MAX => Some(tr!("auto.skip.week", alias = m.alias, pct = (week * 100.0).round() as u64)),
            _ if ctx >= CONTEXT_MAX => Some(tr!("auto.skip.context", alias = m.alias, pct = (ctx * 100.0).round() as u64)),
            _ => None,
        };
        (why, used, ctx)
    }

    /// A member's turn ended. If it still holds a task of a running plan, it forgot to say how
    /// it went: it is reminded once; the next time, the task waits for the human.
    pub(super) fn auto_turn_ended(self: &Arc<Self>, panel: &str, member: &str, cwd: &str) {
        let held = self.with_ws(panel, |ws| {
            ws.todo_lists.iter().filter(|l| l.auto.as_ref().is_some_and(|a| !a.paused)).find_map(|l| {
                let i = l.items.iter().position(|t| t.state == TaskState::Doing && t.worker.as_deref() == Some(member))?;
                let reminded = l.items[i].log.last().is_some_and(|e| e.what == "remind");
                Some((l.id.clone(), l.name.clone(), labels(&l.items)[i].clone(), l.items[i].id.clone(), l.items[i].text.clone(), reminded))
            })
        });
        let Some((plan, name, label, id, text, reminded)) = held else { return };
        let plan_ref = self.with_ws(panel, |ws| ws.todo_lists.iter().find(|l| l.id == plan).map(|l| format!("#{}", l.num))).unwrap_or_default();
        let alias = self.alias_of(panel, member).unwrap_or_default();
        let task = format!("{label}「{text}」");
        // It put a change to Knowledge to the human: the task waits for that, not a reminder.
        let proposed = self.with_ws(panel, |ws| ws.messages.iter().rev().take(50).any(|m| m.from == member && matches!(&m.body, Body::Knowledge { change } if change.state == "pending" && !change.outcome)));
        if proposed {
            let _ = self.with_list(panel, &plan, |l| {
                if let Some(t) = l.items.iter_mut().find(|t| t.id == id) {
                    t.state = TaskState::Waiting;
                    t.wait = tr!("auto.wait.proposal", alias = alias);
                    event(t, "auto", "proposal", None);
                }
                Ok(())
            });
            return;
        }
        if reminded {
            let _ = self.with_list(panel, &plan, |l| {
                if let Some(t) = l.items.iter_mut().find(|t| t.id == id) {
                    t.state = TaskState::Waiting;
                    t.wait = tr!("auto.wait.noDone", alias = alias);
                    event(t, "auto", "wait", None);
                }
                Ok(())
            });
            self.run_line(panel, &plan, Some(task.clone()), tr!("auto.noDone", plan = name, task = task, alias = alias));
            return;
        }
        let _ = self.with_list(panel, &plan, |l| {
            if let Some(t) = l.items.iter_mut().find(|t| t.id == id) {
                event(t, "auto", "remind", None);
            }
            Ok(())
        });
        let brief = format!(
            "Your turn ended, but task {label} \"{text}\" of plan \"{name}\" (plan \"{plan_ref}\", task \"{label}\") is still yours. If it is finished, task_done with what came of it; if you can't do it, task_fail saying why; if someone else should, task_release. Otherwise carry on with it now."
        );
        let m = self.push_msg(panel, msg("system", Body::Run { plan, task: Some(task.clone()), text: tr!("auto.remind", task = task, alias = alias), to: Some(member.to_string()), brief }, false));
        self.queue_round(panel, Some(vec![member.to_string()]), cwd.to_string(), Some((m.id, m.seq)));
    }

    /// A member on a task of a running plan asks the human something mid-turn (a permission):
    /// the task waits meanwhile (`what`), and goes on once it is answered (None).
    pub(super) fn auto_member_asks(&self, panel: &str, member: &str, what: Option<&str>) {
        let changed = self.with_ws(panel, |ws| {
            let mut changed = false;
            for t in ws.todo_lists.iter_mut().filter(|l| l.auto.is_some()).flat_map(|l| l.items.iter_mut()).filter(|t| t.worker.as_deref() == Some(member)) {
                match what {
                    Some(w) if t.state == TaskState::Doing => {
                        t.state = TaskState::Waiting;
                        t.wait = tr!("auto.wait.permission", what = w);
                        event(t, "auto", "permission", None);
                        changed = true;
                    }
                    None if t.state == TaskState::Waiting && t.log.last().is_some_and(|e| e.what == "permission") => {
                        t.state = TaskState::Doing;
                        t.wait.clear();
                        event(t, "you", "answered", None);
                        changed = true;
                    }
                    _ => {}
                }
            }
            changed
        });
        if changed {
            self.emit_todos(panel);
        }
    }

    /// The human decided on a member's Knowledge proposal: a task of a running plan that waited
    /// for it goes on, and the member is woken to carry on (see `dispatch`).
    pub(super) fn auto_decided(&self, panel: &str, member: &str) {
        let changed = self.with_ws(panel, |ws| {
            let mut changed = false;
            for t in ws.todo_lists.iter_mut().filter(|l| l.auto.is_some()).flat_map(|l| l.items.iter_mut()) {
                if t.state == TaskState::Waiting && t.worker.as_deref() == Some(member) && t.log.last().is_some_and(|e| e.what == "proposal") {
                    t.state = TaskState::Doing;
                    t.wait.clear();
                    event(t, "you", "decided", None);
                    changed = true;
                }
            }
            changed
        });
        if changed {
            self.emit_todos(panel);
        }
    }

    /// The human gave a waiting task back: it is handed out again.
    pub fn plan_task_resume(&self, panel: &str, list: &str, item: &str) -> Result<(), String> {
        self.with_list(panel, list, |l| {
            let t = l.items.iter_mut().find(|t| t.id == item).ok_or("No such task.")?;
            if t.state != TaskState::Waiting {
                return Err("It isn't waiting.".into());
            }
            t.state = TaskState::Todo;
            t.worker = None;
            t.wait.clear();
            event(t, "you", "resume", None);
            Ok(())
        })?;
        self.kick(panel);
        Ok(())
    }

    /// A line in the chat about a running plan, for the human only.
    fn run_line(&self, panel: &str, plan: &str, task: Option<String>, text: String) {
        self.push_msg(panel, msg("system", Body::Run { plan: plan.to_string(), task, text, to: None, brief: String::new() }, false));
    }
}

fn done_count(l: &Plan) -> usize {
    l.items.iter().filter(|t| through(t)).count()
}

/// Who gets which task of a running plan now (taking those tasks for them), and the lines to show.
fn hand_out(l: &mut Plan, members: &[Member], busy: &mut Vec<String>, health: &dyn Fn(&Member) -> (Option<String>, f64, f64)) -> (Vec<Wake>, Vec<(Option<String>, String)>) {
    let (mut wakes, mut lines) = (vec![], vec![]);
    let Some(mut auto) = l.auto.clone() else { return (wakes, lines) };
    let say = |auto: &mut Auto, lines: &mut Vec<(Option<String>, String)>, task: Option<String>, why: String| {
        // Said once: the same reason again (every half minute) stays quiet.
        if auto.why != why {
            auto.why = why.clone();
            lines.push((task, why));
        }
    };
    let done = done_count(l);
    if done > auto.done_seen {
        (auto.done_seen, auto.idle_wakes) = (done, 0);
    }
    let lb = labels(&l.items);
    let st = steps(&l.items);
    if l.items.iter().all(|t| through(t) || t.archived) {
        lines.push((None, tr!("auto.done", plan = l.name)));
        l.auto = None;
        return (wakes, lines);
    }
    if let Some(f) = stopper(&l.items) {
        say(&mut auto, &mut lines, Some(lb[f].clone()), tr!("auto.stopped", plan = l.name, task = format!("{}「{}」", lb[f], l.items[f].text)));
        l.auto = Some(auto);
        return (wakes, lines);
    }
    let open = open_step(&l.items, &st);
    // What may start: the open step's tasks, and earlier ones nobody waits for that never started.
    let ready: Vec<usize> = st.iter().take(open + 1).flatten().copied().filter(|&i| l.items[i].state == TaskState::Todo && !l.items[i].archived).collect();
    let agents: Vec<&Member> = members.iter().collect();
    for i in ready {
        if auto.idle_wakes >= IDLE_WAKES {
            auto.paused = true;
            say(&mut auto, &mut lines, None, tr!("auto.stalled", plan = l.name, n = IDLE_WAKES));
            break;
        }
        let task = format!("{}「{}」", lb[i], l.items[i].text);
        // Who did the step before (its first task with someone on record).
        let at = st.iter().position(|s| s.contains(&i)).unwrap_or(0);
        let before = at.checked_sub(1).and_then(|p| st[p].iter().find_map(|&j| l.items[j].done_by.clone().or(l.items[j].worker.clone()))).filter(|w| w != "you");
        let mut cands: Vec<&Member> = match &l.items[i].assign {
            Assign::Member(id) => agents.iter().filter(|m| &m.id == id).copied().collect(),
            Assign::Anyone | Assign::Role(_) => agents.clone(),
        };
        let mut skipped: Vec<String> = vec![];
        if l.items[i].rel == Rel::Other {
            if let Some(b) = &before {
                if let Some(m) = cands.iter().find(|m| &m.id == b) {
                    skipped.push(tr!("auto.skip.other", alias = m.alias));
                }
                cands.retain(|m| &m.id != b);
            }
        }
        let mut fit: Vec<(&Member, f64, f64)> = vec![];
        for m in cands {
            if busy.contains(&m.id) {
                skipped.push(tr!("auto.skip.busy", alias = m.alias));
                continue;
            }
            match health(m) {
                (Some(why), _, _) => skipped.push(why),
                (None, used, ctx) => fit.push((m, used, ctx)),
            }
        }
        fit.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.2.total_cmp(&b.2)));
        if l.items[i].rel == Rel::Same {
            if let Some(p) = fit.iter().position(|(m, _, _)| Some(&m.id) == before.as_ref()) {
                let m = fit.remove(p);
                fit.insert(0, m);
            }
        }
        let Some((m, _, _)) = fit.first() else {
            let why = if skipped.is_empty() { tr!("auto.skip.none") } else { skipped.join("；") };
            say(&mut auto, &mut lines, Some(task.clone()), tr!("auto.nobody", plan = l.name, task = task, why = why));
            continue;
        };
        let preferred = l.items[i].rel == Rel::Same && Some(&m.id) == before.as_ref();
        if !skipped.is_empty() && !preferred {
            lines.push((Some(task.clone()), tr!("auto.skipped", plan = l.name, task = task, why = skipped.join("；"))));
        }
        let brief = brief(l, i, &lb, &st);
        let t = &mut l.items[i];
        t.state = TaskState::Doing;
        t.worker = Some(m.id.clone());
        t.attempts += 1;
        event(t, "auto", "claim", None);
        busy.push(m.id.clone());
        auto.idle_wakes += 1;
        auto.why.clear();
        wakes.push(Wake { member: m.id.clone(), task: task.clone(), brief });
    }
    l.auto = Some(auto);
    (wakes, lines)
}

/// What a woken member is told: the task (taken for it), its card, what came of the step before.
fn brief(l: &Plan, i: usize, lb: &[String], st: &[Vec<usize>]) -> String {
    let t = &l.items[i];
    let mut out = format!(
        "Plan #{} \"{}\" runs by itself, and Recursion took task {} \"{}\" for you: it is yours now (in the task tools: plan \"#{}\", task \"{}\").",
        l.num, l.name, lb[i], t.text, l.num, lb[i]
    );
    for (name, v) in [("Goal", &t.goal), ("How", &t.note), ("References", &t.refs)] {
        if !v.trim().is_empty() {
            out.push_str(&format!("\n{name}:\n{}", v.trim()));
        }
    }
    let at = st.iter().position(|s| s.contains(&i)).unwrap_or(0);
    if let Some(prev) = at.checked_sub(1).map(|p| &st[p]) {
        for &j in prev.iter().filter(|&&j| !l.items[j].result.trim().is_empty()) {
            out.push_str(&format!("\nWhat came of {} \"{}\": {}", lb[j], l.items[j].text, l.items[j].result.trim()));
        }
    }
    if t.attempts > 0 {
        out.push_str(&format!("\nThis is attempt {} at it.", t.attempts + 1));
        if !t.error.is_empty() {
            out.push_str(&format!(" Last time: {}", t.error));
        }
    }
    out.push_str("\nWhen it's finished, task_done with what came of it (what you made or decided, and why, so whoever comes next can go on); if you can't do it, task_fail saying why; if someone else should, task_release.");
    if l.kind == PlanKind::Workflow && t.detach {
        out.push_str(" Nobody waits for it: the next step goes on meanwhile.");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::Task;

    fn member(id: &str) -> Member {
        serde_json::from_value(serde_json::json!({ "id": id, "kind": "claude", "alias": id })).unwrap()
    }
    fn task(id: &str, group: u64, state: TaskState) -> Task {
        Task { id: id.into(), num: 0, text: id.into(), group, detach: false, goal: String::new(), note: String::new(), refs: String::new(), result: String::new(), error: String::new(), ignored: None, log: vec![], state, worker: None, by: "you".into(), done_by: None, archived: false, created: 0, assign: Assign::Anyone, rel: Rel::Any, attempts: 0, retries: None, wait: String::new() }
    }
    fn plan(items: Vec<Task>) -> Plan {
        Plan { id: "p".into(), num: 1, name: "flow".into(), items, next_item: 0, kind: PlanKind::Workflow, next_group: 1, v: 1, created: 0, auto: Some(Auto::default()) }
    }
    fn healthy(_: &Member) -> (Option<String>, f64, f64) {
        (None, 0.1, 0.1)
    }

    #[test]
    fn the_open_step_is_handed_out_to_whoever_is_free() {
        let mut l = plan(vec![task("a", 1, TaskState::Todo), task("b", 1, TaskState::Todo), task("c", 0, TaskState::Todo)]);
        let members = [member("m1"), member("m2")];
        let (wakes, _) = hand_out(&mut l, &members, &mut vec![], &healthy);
        // Step 1's two tasks, one each; step 2 waits.
        assert_eq!(wakes.iter().map(|w| w.member.as_str()).collect::<Vec<_>>(), ["m1", "m2"]);
        assert_eq!(l.items[2].state, TaskState::Todo);
        assert_eq!((l.items[0].worker.as_deref(), l.items[0].attempts), (Some("m1"), 1));
    }

    #[test]
    fn a_review_goes_to_someone_else_and_the_next_step_to_the_same_one() {
        let mut done = task("a", 0, TaskState::Done);
        done.done_by = Some("m1".into());
        let mut review = task("b", 0, TaskState::Todo);
        review.rel = Rel::Other;
        let mut l = plan(vec![done, review]);
        let members = [member("m1"), member("m2")];
        let (wakes, _) = hand_out(&mut l, &members, &mut vec![], &healthy);
        assert_eq!(wakes[0].member, "m2");

        let mut done = task("a", 0, TaskState::Done);
        done.done_by = Some("m2".into());
        let mut next = task("b", 0, TaskState::Todo);
        next.rel = Rel::Same;
        let mut l = plan(vec![done, next]);
        let (wakes, _) = hand_out(&mut l, &members, &mut vec![], &healthy);
        assert_eq!(wakes[0].member, "m2");
    }

    #[test]
    fn nobody_fit_says_why_once_and_the_plan_pauses_after_wakes_that_got_nowhere() {
        let mut l = plan(vec![task("a", 0, TaskState::Todo)]);
        let members = [member("m1")];
        let out = |_: &Member| (Some("m1 out of quota".to_string()), 0.9, 0.1);
        let (wakes, lines) = hand_out(&mut l, &members, &mut vec![], &out);
        assert!(wakes.is_empty() && lines.len() == 1 && lines[0].1.contains("m1 out of quota"), "{lines:?}");
        let (_, lines) = hand_out(&mut l, &members, &mut vec![], &out);
        assert!(lines.is_empty(), "the same reason isn't said twice");

        let mut l = plan(vec![task("a", 0, TaskState::Todo)]);
        l.auto.as_mut().unwrap().idle_wakes = IDLE_WAKES;
        let (wakes, _) = hand_out(&mut l, &members, &mut vec![], &healthy);
        assert!(wakes.is_empty() && l.auto.as_ref().unwrap().paused);
    }

    #[test]
    fn a_busy_member_and_a_member_assigned_by_name_are_respected() {
        let mut t = task("a", 0, TaskState::Todo);
        t.assign = Assign::Member("m2".into());
        let mut l = plan(vec![t]);
        let members = [member("m1"), member("m2")];
        let (wakes, _) = hand_out(&mut l, &members, &mut vec!["m2".into()], &healthy);
        assert!(wakes.is_empty(), "m2 is busy and the task is m2's");
        let (wakes, _) = hand_out(&mut l, &members, &mut vec![], &healthy);
        assert_eq!(wakes[0].member, "m2");
    }

    #[test]
    fn a_finished_plan_stops_running() {
        let mut l = plan(vec![task("a", 0, TaskState::Done)]);
        let (_, lines) = hand_out(&mut l, &[member("m1")], &mut vec![], &healthy);
        assert!(l.auto.is_none() && lines.len() == 1);
    }
}
