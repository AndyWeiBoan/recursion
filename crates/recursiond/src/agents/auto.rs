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
//! the plan goes on meanwhile. A task with a time limit whose agent shows no sign of life that long
//! is reminded, and as long again, waits for the human; a gated one, done, waits for the human to
//! pass it or send it back; the human can give a task to someone else. Every wake and skip is a
//! line in the chat (`Body::Run`).

use super::plans::{end_run, event, go, labels, open_step, steps, stopper, through, went_line, Went};
use super::{msg, Hub};
use crate::i18n::tr;
use super::plans::NewTask;
use crate::workflows::{fill_vars, Check, Cond, Script};
use crate::workspace::{now_ms, AgentKind, Assign, Auto, Body, CardRef, DebateRun, Member, MemberStatus, PermMode, Plan, PlanFrom, PlanKind, PollStatus, Rel, RunTag, TaskState, RUN_AGENTS};
use std::sync::Arc;

/// Wakes in a row with no task done before the plan pauses.
const IDLE_WAKES: u32 = 3;

/// A member woken for a task.
pub(super) struct Wake {
    member: String,
    task: String,
    brief: String,
}

/// A workflow run's own agents: how many more may be added now, whether an agent on a model could
/// work now (None) or why not, and the ones to add (each for a task waiting on it).
pub(super) struct Pool<'a> {
    pub room: usize,
    /// Project mode (agents/project.rs): every task gets a worker of its own, added for it; tasks
    /// touching the same paths don't run at once (`running`: what is being done now, and its
    /// label); why there is no room, when it is a limit of the project or the machine.
    pub project: bool,
    pub running: Vec<(Vec<String>, String)>,
    pub full_why: Option<String>,
    /// Agents on their way for this run already (a model and role each).
    pub coming: Vec<(String, Option<String>)>,
    pub ok: &'a dyn Fn(&str) -> Option<String>,
    pub adds: Vec<Add>,
}

/// An agent to add for a run: on this model ("" the summary's, "codex:<m>"), holding this role.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Add {
    pub task: String,
    /// The task's id, in project mode: the worker added is for it alone.
    pub task_id: Option<String>,
    pub pick: String,
    pub role: Option<String>,
}

/// Agents being added for each run (plan id): counted against its room until they are there.
static ADDING: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<String, Vec<(String, Option<String>)>>>> = std::sync::LazyLock::new(Default::default);
/// The tasks (plan, task) an agent is being added for: two looks at a run at once add one.
static ADDING_FOR: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<(String, String)>>> = std::sync::LazyLock::new(Default::default);
/// Agents of runs over that are being removed.
static LEAVING: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<String>>> = std::sync::LazyLock::new(Default::default);
fn adding(plan: &str) -> Vec<(String, Option<String>)> {
    ADDING.lock().unwrap().get(plan).cloned().unwrap_or_default()
}
fn adding_total() -> usize {
    ADDING.lock().unwrap().values().map(Vec::len).sum()
}
/// The tasks of these plans a worker is being added for now (on its way, not there yet).
pub(super) fn on_way(plans: &[String]) -> Vec<String> {
    ADDING_FOR.lock().unwrap().iter().filter(|(p, _)| plans.contains(p)).map(|(_, t)| t.clone()).collect()
}

/// The model an agent runs on, as a step picks one ("" none said, "codex:<m>" a Codex one).
pub(super) fn pick_of(m: &Member) -> String {
    match m.kind {
        AgentKind::Codex => format!("codex:{}", m.model.clone().unwrap_or_default()),
        _ => m.model.clone().unwrap_or_default(),
    }
}

/// A pick as an agent kind and model: "" the summary's (recap::writer_pick).
pub fn pick_parts(pick: &str) -> (AgentKind, Option<String>) {
    if pick.is_empty() {
        return super::recap::writer_pick();
    }
    match pick.strip_prefix("codex:") {
        Some(m) => (AgentKind::Codex, Some(m.to_string()).filter(|m| !m.is_empty())),
        None => (AgentKind::Claude, Some(pick.to_string())),
    }
}

/// A run's agents' permission mode when it says none: the chat's own agents' when they all agree
/// (the human set them so), else edits on their own and asks before running commands.
pub(crate) fn run_mode(chat: &[PermMode]) -> PermMode {
    match chat.first() {
        Some(&m) if chat.iter().all(|x| *x == m) => m,
        _ => PermMode::Edits,
    }
}

/// An agent kind's key in a run's accounts.
pub(crate) fn kind_key(kind: AgentKind) -> &'static str {
    match kind {
        AgentKind::Codex => "codex",
        AgentKind::Acp => "acp",
        AgentKind::Claude => "claude",
    }
}

/// A pick, for people: "Codex gpt-5", "Claude opus", "Claude".
pub(crate) fn model_words(pick: &str) -> String {
    let (kind, model) = pick_parts(pick);
    let k = if kind == AgentKind::Codex { "Codex" } else { "Claude" };
    match model {
        Some(m) => format!("{k} {m}"),
        None => k.to_string(),
    }
}

/// Whether a run's agent fits a pick: same kind, and the same model when one is said.
fn fits_pick(m: &Member, pick: &str) -> bool {
    let (kind, model) = pick_parts(pick);
    m.kind == kind && (model.is_none() || m.model == model)
}

impl Hub {
    /// Sets a plan running by itself, or pauses it.
    pub fn plan_auto(&self, panel: &str, list: &str, on: bool) -> Result<(), String> {
        self.plan_auto_by(panel, list, on, None)
    }

    /// As `plan_auto`, by the human (None) or an agent of the chat (its id and @alias): an agent
    /// sets only a plain plan going, and the chat says which agent did.
    pub fn plan_auto_by(&self, panel: &str, list: &str, on: bool, agent: Option<(&str, &str)>) -> Result<(), String> {
        self.plan_auto_said(panel, list, on, agent).map(|_| ())
    }

    /// As `plan_auto_by`; Some(why) when an agent's call changed nothing (pausing what is already
    /// paused, or not running): why, for the agent.
    pub(super) fn plan_auto_said(&self, panel: &str, list: &str, on: bool, agent: Option<(&str, &str)>) -> Result<Option<String>, String> {
        let (id, name, same) = self.with_list(panel, list, |l| {
            if agent.is_some() && l.from.is_some() {
                return Err("This plan is a workflow run or a debate: Recursion runs it, and only the human starts or pauses it.".into());
            }
            if on && l.items.iter().all(|t| through(t) || t.archived) {
                return Err(tr!("auto.err.nothing"));
            }
            let why = match agent {
                Some((_, alias)) => tr!("auto.why.byAgent", alias = alias),
                None => tr!("auto.why.byYou"),
            };
            if agent.is_some() {
                match (&l.auto, on) {
                    // An agent doesn't undo the human's pause, nor Recursion's (it stopped getting
                    // anywhere): set going again, that brake would be none.
                    (Some(a), true) if a.paused && a.paused_by.is_empty() => {
                        return Err(format!("This plan was paused by the human or by Recursion ({}): only the human sets it going again. Say so in the chat and leave it.", if a.why.is_empty() { "no reason given" } else { &a.why }));
                    }
                    // Nor makes such a pause its own by pausing it again: it stays as it was.
                    (Some(a), false) if a.paused => {
                        let who = if a.paused_by.is_empty() { "the human or Recursion".to_string() } else { format!("@{}", self.alias_of(panel, &a.paused_by).unwrap_or_else(|| "an agent".into())) };
                        return Ok((l.id.clone(), l.name.clone(), Some(format!("It is paused already, by {who} ({}): nothing changed.", if a.why.is_empty() { "no reason given" } else { &a.why }))));
                    }
                    (None, false) => return Ok((l.id.clone(), l.name.clone(), Some("It isn't running by itself: nothing to pause.".to_string()))),
                    _ => {}
                }
            }
            match (&mut l.auto, on) {
                // Rounds that got nowhere start over only for the human: an agent pausing and
                // setting it going again would otherwise wipe the count, and the plan never stop.
                (Some(a), true) => {
                    let idle = if agent.is_some() { a.idle_wakes } else { 0 };
                    (a.paused, a.why, a.idle_wakes, a.paused_by) = (false, String::new(), idle, String::new());
                }
                (None, true) => l.auto = Some(Auto { started: now_ms(), done_seen: done_count(l), ..Default::default() }),
                (Some(a), false) => (a.paused, a.why, a.paused_by) = (true, why, agent.map(|(id, _)| id.to_string()).unwrap_or_default()),
                (None, false) => {}
            }
            Ok((l.id.clone(), l.name.clone(), None))
        })?;
        if same.is_some() {
            return Ok(same);
        }
        let line = match agent {
            Some((_, alias)) => tr!(if on { "auto.startedBy" } else { "auto.pausedBy" }, plan = name, alias = alias),
            None => tr!(if on { "auto.started" } else { "auto.paused" }, plan = name),
        };
        self.run_line(panel, &id, None, line);
        self.kick(panel);
        Ok(None)
    }

    /// Something about the plans changed: look at the chat's running ones soon.
    pub fn kick(&self, panel: &str) {
        self.kicked.lock().unwrap().insert(panel.to_string());
        self.kick_notify.notify_one();
    }

    /// Hands out the tasks of running plans: on every change (a task done, an agent free again,
    /// one added), and every half minute for what no event tells (a quota or limit window over).
    pub async fn auto_loop(self: Arc<Self>) {
        // After a restart: chats with a plan running go on without anyone opening them (reading
        // one in kicks it, and hands out again what was being done when Recursion stopped).
        for e in std::fs::read_dir(crate::workspace::dir()).into_iter().flatten().flatten() {
            let path = e.path();
            let Some(panel) = path.file_stem().and_then(|s| s.to_str()).filter(|_| path.extension().is_some_and(|x| x == "json")) else { continue };
            if std::fs::read_to_string(&path).is_ok_and(|s| s.contains("\"auto\":{")) {
                self.with_ws(panel, |_| ());
            }
        }
        loop {
            tokio::select! {
                _ = self.kick_notify.notified() => {}
                _ = tokio::time::sleep(std::time::Duration::from_secs(30)) => {
                    let running: Vec<String> = self.workspaces.lock().unwrap().iter().filter(|(_, ws)| !ws.leads.is_empty() || ws.todo_lists.iter().any(|l| l.auto.as_ref().is_some_and(|a| !a.paused))).map(|(p, _)| p.clone()).collect();
                    self.kicked.lock().unwrap().extend(running);
                }
            }
            let panels: Vec<String> = std::mem::take(&mut *self.kicked.lock().unwrap()).into_iter().collect();
            for p in panels {
                self.run_checks(&p);
                self.timeouts(&p);
                self.dispatch(&p);
            }
            // Moderators whose debate is over, in any chat: on every pass, not only the half-minute
            // one (a busy chat elsewhere kicks often enough that it never comes).
            let over: Vec<String> = self
                .workspaces
                .lock()
                .unwrap()
                .iter()
                .filter(|(_, ws)| {
                    ws.todo_lists.iter().any(|l| l.auto.is_none() && l.from.as_ref().and_then(|f| f.debate.as_ref()).is_some_and(|d| d.temp))
                        || !leavers(ws).is_empty()
                })
                .map(|(p, _)| p.clone())
                .collect();
            for p in over {
                if let Some(cwd) = self.project_lookup.get().and_then(|f| f(&p)).map(|x| x.cwd) {
                    self.moderators_leave(&p, &cwd);
                }
            }
        }
    }

    fn dispatch(self: &Arc<Self>, panel: &str) {
        // Every plan held by the human's switch: checks still run, nobody new is woken; each running
        // plan says so (once), not left looking stuck.
        if self.auto_off.load(std::sync::atomic::Ordering::Relaxed) {
            let why = tr!("auto.why.allOff");
            let told: Vec<(String, String)> = self.with_ws(panel, |ws| {
                ws.todo_lists
                    .iter_mut()
                    .filter_map(|l| {
                        let a = l.auto.as_mut().filter(|a| !a.paused && !a.held)?;
                        a.why = why.clone();
                        a.held = true;
                        Some((l.id.clone(), l.name.clone()))
                    })
                    .collect()
            });
            if !told.is_empty() {
                self.emit_todos(panel);
            }
            for (id, name) in told {
                self.run_line(panel, &id, None, tr!("auto.heldAll", plan = name));
            }
            return;
        }
        let Some(project) = self.project_lookup.get().and_then(|f| f(panel)) else { return };
        let cwd = project.cwd.clone();
        if self.frozen(panel) {
            return;
        }
        self.swarm_settle(panel);
        let proj = !self.leads_here(panel).is_empty();
        self.moderators_leave(panel, &cwd);
        let plans: Vec<String> = self.with_ws(panel, |ws| {
            let mut ls: Vec<&crate::workspace::Plan> = ws.todo_lists.iter().filter(|l| l.auto.as_ref().is_some_and(|a| !a.paused)).collect();
            // Project mode's order when room frees up: goals already going (their next step) before
            // new goals, each the oldest first; reviews come first within a goal (hand_out_to).
            if proj {
                ls.sort_by_key(|l| (!l.items.iter().any(|t| t.state != TaskState::Todo), l.created));
            }
            ls.into_iter().map(|l| l.id.clone()).collect()
        });
        for plan in plans {
            let members: Vec<Member> = self.with_ws(panel, |ws| ws.members.clone());
            // Busy: answering now, or holding a task of any plan.
            let mut busy: Vec<String> = self.with_ws(panel, |ws| {
                let holding = ws.todo_lists.iter().flat_map(|l| &l.items).filter(|t| matches!(t.state, TaskState::Doing | TaskState::Waiting)).filter_map(|t| t.worker.clone());
                members.iter().filter(|m| m.status != MemberStatus::Idle).map(|m| m.id.clone()).chain(holding).collect()
            });
            // Those passed over only for their context, and how that was said.
            let full = std::cell::RefCell::new(Vec::<(String, String, f64)>::new());
            let health = |m: &Member| {
                let (why, used, ctx) = self.health(m);
                if let Some(w) = why.as_ref().filter(|w| **w == skip_context(m, ctx)) {
                    full.borrow_mut().push((m.id.clone(), w.clone(), ctx));
                }
                (why, used, ctx)
            };
            let roles = crate::roles::list(project.store());
            // A run's own agents: how many more may work at once, its own limit and every chat's
            // together. Only those working count (and those on their way): one done with its step
            // and idle takes no room, so a step none of the idle ones fits still gets one.
            let lim = self.auto_limits.lock().unwrap().max_agents as usize;
            let all = self.workspaces.lock().unwrap().values().map(|ws| {
                let holding: Vec<&str> = ws.todo_lists.iter().flat_map(|l| &l.items).filter(|t| matches!(t.state, TaskState::Doing | TaskState::Waiting)).filter_map(|t| t.worker.as_deref()).collect();
                ws.members.iter().filter(|m| m.temp_run.is_some() && (m.status != MemberStatus::Idle || holding.contains(&m.id.as_str()))).count()
            }).sum::<usize>() + adding_total();
            let (mine, max) = self.with_ws(panel, |ws| {
                let max = ws.todo_lists.iter().find(|l| l.id == plan).and_then(|l| l.from.as_ref()).map(|f| f.max_agents.unwrap_or(RUN_AGENTS) as usize).unwrap_or(0);
                (ws.members.iter().filter(|m| m.temp_run.as_deref() == Some(plan.as_str()) && busy.contains(&m.id)).count(), max)
            });
            let limits = project.limits.clone();
            let ok = |pick: &str| {
                if proj {
                    let (kind, _) = pick_parts(pick);
                    if !limits.kinds.is_empty() && !limits.kinds.iter().any(|k| k == kind_key(kind)) {
                        return Some(tr!("project.skip.kind", kind = model_words(pick)));
                    }
                    if let Some(left) = self.quota_left(kind).filter(|l| *l < limits.quota_left as f64) {
                        return Some(tr!("project.skip.quota", kind = model_words(pick), left = left.round() as u64, floor = limits.quota_left));
                    }
                }
                self.can_add(pick)
            };
            let coming = adding(&plan);
            let mut pool = Pool { room: max.saturating_sub(mine + coming.len()).min(lim.saturating_sub(all)), project: false, running: vec![], full_why: None, coming, ok: &ok, adds: vec![] };
            if proj {
                // Workers of every project, of this one, of this goal: each holding a task being
                // done or to be reviewed (one waiting for the human takes no room).
                let wlim = self.auto_limits.lock().unwrap().max_workers as usize;
                let mem = (*self.auto_limits.lock().unwrap()).mem_pct;
                let counting = |ws: &crate::workspace::Workspace, plan: Option<&str>| {
                    ws.members.iter().filter(|m| m.temp_task.is_some() && plan.is_none_or(|p| m.temp_run.as_deref() == Some(p))).filter(|m| ws.todo_lists.iter().flat_map(|l| &l.items).any(|t| t.worker.as_deref() == Some(m.id.as_str()) && matches!(t.state, TaskState::Doing | TaskState::Review))).count()
                };
                let everywhere: usize = self.workspaces.lock().unwrap().values().map(|ws| counting(ws, None)).sum::<usize>() + adding_total();
                let on_way: std::collections::HashSet<(String, String)> = ADDING_FOR.lock().unwrap().clone();
                let (here, goal, running) = self.with_ws(panel, |ws| {
                    let mut lb_all: Vec<(Vec<String>, String)> = vec![];
                    for l in &ws.todo_lists {
                        let lb = labels(&l.items);
                        for (i, t) in l.items.iter().enumerate() {
                            let label = format!("{}「{}」", lb[i], t.text);
                            if matches!(t.state, TaskState::Doing | TaskState::Review) || (t.state == TaskState::Todo && on_way.contains(&(l.id.clone(), label.clone()))) {
                                lb_all.push((t.touches.clone(), label));
                            }
                        }
                    }
                    (counting(ws, None), counting(ws, Some(plan.as_str())), lb_all)
                });
                let coming_here = coming_len(&plan);
                let room = (limits.workers as usize).saturating_sub(here + coming_here).min(wlim.saturating_sub(everywhere)).min((limits.per_goal as usize).saturating_sub(goal + coming_here));
                let used = super::project::mem_used_pct();
                pool.full_why = if used.is_some_and(|u| u >= mem) {
                    Some(tr!("project.full.mem", pct = used.unwrap_or(0), max = mem))
                } else if goal + coming_here >= limits.per_goal as usize {
                    Some(tr!("project.full.goal", n = limits.per_goal))
                } else if here + coming_here >= limits.workers as usize {
                    Some(tr!("project.full.project", n = limits.workers))
                } else if everywhere >= wlim {
                    Some(tr!("project.full.all", n = wlim))
                } else {
                    None
                };
                pool.room = if used.is_some_and(|u| u >= mem) { 0 } else { room };
                pool.project = true;
                pool.running = running;
            }
            // Told only when something changed: telling triggers another look (`kick`).
            let Some((wakes, lines, scripts, changed, held, lead)) = self.with_ws(panel, |ws| {
                let l = ws.todo_lists.iter_mut().find(|l| l.id == plan)?;
                let lead = l.lead.clone();
                let before = serde_json::to_string(&l.auto).ok();
                let (wakes, lines, scripts) = hand_out_to(l, &members, &roles, &mut busy, &health, Some(&mut pool));
                let changed = !wakes.is_empty() || !scripts.is_empty() || serde_json::to_string(&l.auto).ok() != before;
                // What holds the plan now (a task nobody can start, no room), said for the first time.
                let held = l.auto.as_ref().map(|a| a.why.clone()).filter(|w| !w.is_empty() && lines.iter().any(|(_, t)| t == w));
                Some((wakes, lines, scripts, changed, held, lead.filter(|_| proj && l.from.is_none())))
            }) else { continue };
            // A task waits for one with its context full: that one makes room now, being idle, and
            // is looked at again once it has.
            let waits = self.with_ws(panel, |ws| ws.todo_lists.iter().find(|l| l.id == plan).and_then(|l| l.auto.as_ref()).map(|a| a.said.clone())).unwrap_or_default();
            let roomless = full.into_inner().into_iter().filter(|(_, w, _)| waits.iter().any(|s| s.contains(w.as_str()))).collect();
            for a in std::mem::take(&mut pool.adds) {
                self.add_run_agent(panel, &plan, a);
            }
            if changed {
                self.emit_todos(panel);
            }
            // Who is on what, on disk at once: after a crash those tasks go out again.
            if !wakes.is_empty() {
                self.save_now(panel);
            }
            for item in scripts {
                self.start_script(panel, &plan, &item, &cwd);
            }
            self.votes_closed(panel, &plan, &cwd);
            if let Some((from, run)) = self.with_ws(panel, |ws| ws.todo_lists.iter().find(|l| l.id == plan && l.auto.is_none()).and_then(|l| l.from.clone().map(|f| (f, l.name.clone())))) {
                self.card_done(panel, &from, &run);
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
                let m = self.push_msg(panel, msg("system", Body::Run { plan: plan.clone(), task: Some(task.clone()), text: tr!("auto.goOn", task = task, alias = alias), woke: Some(member.clone()), brief }, false));
                self.queue_round(panel, Some(vec![member]), cwd.clone(), Some((m.id, m.seq)));
            }
            for (task, text) in lines {
                // A swarm held for a reason: its leader is woken with it (once a reason), to hand the
                // task to another worker, split it, or ask the human; the plan no longer just waits.
                if let (Some(lead), true) = (&lead, held.as_deref() == Some(text.as_str())) {
                    let brief = format!("Recursion can't go on with plan \"{}\": {}. Decide now: hand the task to another kind of worker (worker_start), change or split it (task_write), or, if only the human can decide, ask them with ask_human. Say in a line what you did.", self.with_ws(panel, |ws| ws.todo_lists.iter().find(|l| l.id == plan).map(|l| l.name.clone())).unwrap_or_default(), text.trim_start_matches("⚙ "));
                    let m = self.push_msg(panel, msg("system", Body::Run { plan: plan.clone(), task, text, woke: Some(lead.clone()), brief }, false));
                    self.queue_round(panel, Some(vec![lead.clone()]), cwd.clone(), Some((m.id, m.seq)));
                    continue;
                }
                self.run_line(panel, &plan, task, text);
            }
            self.make_room(panel, &plan, roomless, &cwd);
            for w in wakes {
                let alias = members.iter().find(|m| m.id == w.member).map(|m| m.alias.clone()).unwrap_or_default();
                let name = self.with_ws(panel, |ws| ws.todo_lists.iter().find(|l| l.id == plan).map(|l| l.name.clone())).unwrap_or_default();
                let text = tr!("auto.wake", plan = name, task = w.task, alias = alias);
                let m = self.push_msg(panel, msg("system", Body::Run { plan: plan.clone(), task: Some(w.task), text, woke: Some(w.member.clone()), brief: w.brief }, false));
                self.queue_round(panel, Some(vec![w.member]), cwd.clone(), Some((m.id, m.seq)));
            }
        }
    }

    /// Of those with their context full that a plan waits for, the least full compacts (it costs a
    /// little of its quota): once, until it has had another turn. If it can't, or is as full after,
    /// the plan waits, and a master hears of it (stuck.rs).
    fn make_room(self: &Arc<Self>, panel: &str, plan: &str, mut full: Vec<(String, String, f64)>, cwd: &str) {
        full.sort_by(|a, b| a.2.total_cmp(&b.2));
        if full.iter().any(|(m, ..)| self.is_compacting(panel, m)) {
            return;
        }
        let ready = full.into_iter().find_map(|(m, _, ctx)| {
            let turn = self.rt(panel, |r| {
                let turn = r.turns_started.get(&m).copied().unwrap_or(0);
                (!r.round_for(&m) && r.made_room.get(&m) != Some(&turn)).then_some(turn)
            })?;
            // (It just got something to do: looked at again when it is through.)
            let who = self.compact_begin(panel, &m, cwd).ok()?;
            self.rt(panel, |r| r.made_room.insert(m, turn));
            Some((who, ctx))
        });
        let Some((who, ctx)) = ready else { return };
        let name = self.with_ws(panel, |ws| ws.todo_lists.iter().find(|l| l.id == plan).map(|l| l.name.clone())).unwrap_or_default();
        self.run_line(panel, plan, None, tr!("auto.makeRoom", plan = name, alias = who.alias, pct = (ctx * 100.0).round() as u64));
        let (hub, panel, cwd) = (self.clone(), panel.to_string(), cwd.to_string());
        tokio::spawn(async move { hub.compact_run(&panel, &who, cwd).await });
    }

    /// Why a member can't be woken now (None: it can), and how much quota and context it has used.
    fn health(&self, m: &Member) -> (Option<String>, f64, f64) {
        let lim = *self.auto_limits.lock().unwrap();
        let ctx = if m.context_window > 0 { m.context_used as f64 / m.context_window as f64 } else { 0.0 };
        let account = self.accounts.get(&self.accounts.resolve(m.kind, m.account.as_deref()));
        let usage = |k: &str| account.as_ref().and_then(|a| a.usage.get(k).copied()).unwrap_or(0.0);
        let (used, week) = (usage("five_hour"), usage("seven_day"));
        let why = match &account {
            Some(a) if a.expired.is_some() || !a.logged_in => Some(tr!("auto.skip.login", alias = m.alias)),
            // Not read lately (the provider refused, say): what was last read still counts, and
            // only one near a limit waits for a fresh reading.
            Some(a) if a.usage_at > 0 && now_ms().saturating_sub(a.usage_at) > lim.stale_min as u64 * 60_000 && (used * 100.0 + 10.0 >= lim.five_hour as f64 || week * 100.0 + 10.0 >= lim.week as f64) => Some(tr!("auto.skip.unknown", alias = m.alias)),
            _ if used * 100.0 >= lim.five_hour as f64 => Some(tr!("auto.skip.quota", alias = m.alias, pct = (used * 100.0).round() as u64, limit = lim.five_hour)),
            _ if week * 100.0 >= lim.week as f64 => Some(tr!("auto.skip.week", alias = m.alias, pct = (week * 100.0).round() as u64)),
            _ if ctx * 100.0 >= lim.context as f64 => Some(skip_context(m, ctx)),
            _ => None,
        };
        (why, used, ctx)
    }

    /// A member's turn ended. If it still holds a task of a running plan, it forgot to say how
    /// it went: it is reminded once; the next time, the task waits for the human.
    pub(super) fn auto_turn_ended(self: &Arc<Self>, panel: &str, member: &str, cwd: &str) {
        // A round already on its way to it (a check that failed sends it back) says what to do.
        if self.rt(panel, |r| r.round_for(member)) {
            return;
        }
        let held = self.with_ws(panel, |ws| {
            ws.todo_lists.iter().filter(|l| l.auto.as_ref().is_some_and(|a| !a.paused)).find_map(|l| {
                // Said done and being checked: it did say how it went; the check answers next.
                // A project worker that asked on its channel waits for the answer: no reminder.
                let i = l.items.iter().position(|t| t.state == TaskState::Doing && t.worker.as_deref() == Some(member) && !being_checked(t) && !t.channel.last().is_some_and(|c| c.kind == "question" && c.by == member))?;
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
        let m = self.push_msg(panel, msg("system", Body::Run { plan, task: Some(task.clone()), text: tr!("auto.remind", task = task, alias = alias), woke: Some(member.to_string()), brief }, false));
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

    /// The human lets a waiting (or failed) task go: not done, the run goes on without it.
    pub fn plan_task_skip(&self, panel: &str, list: &str, item: &str) -> Result<(), String> {
        let line = self.with_list(panel, list, |l| {
            let lb = labels(&l.items);
            let i = l.items.iter().position(|t| t.id == item).ok_or("No such task.")?;
            let task = format!("{}「{}」", lb[i], fill_vars(&l.items[i].text, &l.vars));
            let t = &mut l.items[i];
            if !matches!(t.state, TaskState::Waiting | TaskState::Failed | TaskState::Todo) {
                return Err("It is being done, or is through.".into());
            }
            t.state = TaskState::Done;
            t.worker = None;
            t.wait.clear();
            t.ignored = None;
            t.skipped = tr!("auto.skip.byYou");
            event(t, "you", "skip", None);
            if let Some(a) = l.auto.as_mut() {
                (a.paused, a.why, a.idle_wakes) = (false, String::new(), 0);
            }
            Ok((l.id.clone(), task.clone(), tr!("auto.skippedByYou", plan = l.name, task = task)))
        })?;
        self.run_line(panel, &line.0, Some(line.1), line.2);
        self.kick(panel);
        Ok(())
    }

    /// The human ends a run: failed, what is left of it skipped, nobody woken for it again.
    pub fn plan_end(&self, panel: &str, list: &str) -> Result<(), String> {
        let line = self.with_list(panel, list, |l| {
            let why = tr!("auto.skip.endedByYou");
            for t in l.items.iter_mut().filter(|t| !through(t) && !t.archived) {
                t.state = TaskState::Done;
                t.worker = None;
                t.wait.clear();
                t.skipped = why.clone();
                event(t, "you", "skip", None);
            }
            l.ended = Some(crate::workspace::Ended { ok: false, why: tr!("auto.endedByYouWhy"), at_step: String::new(), at: now_ms() });
            l.auto = None;
            Ok((l.id.clone(), tr!("auto.endedByYou", plan = l.name)))
        })?;
        self.run_line(panel, &line.0, None, line.1);
        Ok(())
    }

    /// The human has one task of a run (or a plan running by itself) done again: done or failed,
    /// it goes back to be handed out, what came of it last time kept for its next agent; the plan
    /// runs again if it had finished. The rest of the plan stays as it is.
    pub fn plan_task_redo(&self, panel: &str, list: &str, item: &str) -> Result<(), String> {
        self.with_list(panel, list, |l| {
            let t = l.items.iter_mut().find(|t| t.id == item).ok_or("No such task.")?;
            if matches!(t.state, TaskState::Doing | TaskState::Waiting | TaskState::Todo) {
                return Err("It isn't done yet.".into());
            }
            let last = if t.state == TaskState::Failed { t.error.clone() } else { t.result.clone() };
            t.state = TaskState::Todo;
            t.worker = None;
            t.done_by = None;
            t.ignored = None;
            // Its next agent is told this is another go, and what came of the last one.
            t.attempts = 1;
            t.result.clear();
            t.error = if last.trim().is_empty() { String::new() } else { format!("(done once already; that time: {})", last.trim()) };
            event(t, "you", "redo", None);
            match &mut l.auto {
                Some(a) => (a.paused, a.why, a.idle_wakes) = (false, String::new(), 0),
                None => l.auto = Some(Auto { started: now_ms(), done_seen: done_count(l), ..Default::default() }),
            }
            Ok(())
        })?;
        self.kick(panel);
        Ok(())
    }

    /// The human looks over a gated task its agent finished: passed, the plan goes on; sent back,
    /// it is handed out again with what the human said and what came of it.
    pub fn plan_gate(&self, panel: &str, list: &str, item: &str, pass: bool, note: &str) -> Result<(), String> {
        let line = self.with_list(panel, list, |l| {
            let lb = labels(&l.items);
            let (id, name) = (l.id.clone(), l.name.clone());
            let i = l.items.iter().position(|t| t.id == item).ok_or("No such task.")?;
            let t = &mut l.items[i];
            if t.state != TaskState::Waiting || !t.log.last().is_some_and(|e| e.what == "gate") {
                return Err("It isn't waiting for you to look it over.".into());
            }
            let task = format!("{}「{}」", lb[i], t.text);
            t.wait.clear();
            if pass {
                t.state = TaskState::Done;
                event(t, "you", "passed", None);
                if let Some(k) = t.branches.iter().position(|b| b.when == Cond::Else) {
                    let result = t.result.clone();
                    let went = go(l, i, k, &result);
                    return Ok((id, task.clone(), went_line(&name, &task, &went)));
                }
                return Ok((id, task.clone(), tr!("auto.passed", plan = name, task = task)));
            }
            let last = std::mem::take(&mut t.result);
            t.state = TaskState::Todo;
            t.worker = None;
            t.done_by = None;
            t.attempts = t.attempts.max(1);
            t.error = format!("(sent back by the human{}; that time: {})", if note.trim().is_empty() { String::new() } else { format!(": {}", note.trim()) }, last.trim());
            event(t, "you", "sent_back", None);
            Ok((id, task.clone(), tr!("auto.sentBack", plan = name, task = task)))
        })?;
        self.run_line(panel, &line.0, Some(line.1), line.2);
        self.kick(panel);
        Ok(())
    }

    /// The human gives a task of a running plan to someone else (a member, a role, or anyone):
    /// whoever was on it lets go of it, and it is handed out again.
    pub fn plan_task_assign(&self, panel: &str, list: &str, item: &str, assign: Assign) -> Result<(), String> {
        let who = match &assign {
            Assign::Member(m) => format!("@{}", self.alias_of(panel, m).unwrap_or_default()),
            Assign::Role(r) => self.project_lookup.get().and_then(|f| f(panel)).and_then(|p| crate::roles::list(p.store()).into_iter().find(|x| &x.id == r)).map(|x| x.name).unwrap_or_else(|| r.clone()),
            Assign::Anyone => tr!("auto.anyone"),
            Assign::Agent(p) => model_words(p),
        };
        let line = self.with_list(panel, list, |l| {
            let lb = labels(&l.items);
            let (id, name) = (l.id.clone(), l.name.clone());
            let i = l.items.iter().position(|t| t.id == item).ok_or("No such task.")?;
            let t = &mut l.items[i];
            if through(t) {
                return Err("It is through: have it done again instead.".into());
            }
            t.assign = assign;
            if matches!(t.state, TaskState::Doing | TaskState::Waiting) {
                t.state = TaskState::Todo;
                t.worker = None;
                t.wait.clear();
            }
            event(t, "you", "reassign", None);
            let task = format!("{}「{}」", lb[i], t.text);
            Ok((id, task.clone(), tr!("auto.reassigned", plan = name, task = task, who = who)))
        })?;
        self.run_line(panel, &line.0, Some(line.1), line.2);
        self.kick(panel);
        Ok(())
    }

    /// A member did something (a model call): a sign of life for a task's time limit.
    pub(super) fn touch(&self, panel: &str, member: &str) {
        self.active.lock().unwrap().insert(format!("{panel}/{member}"), now_ms());
    }

    /// Tasks of running plans past their time limit with no sign of life from their agent: the
    /// first time it is reminded, the next it waits for the human.
    fn timeouts(self: &Arc<Self>, panel: &str) {
        if self.auto_off.load(std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        let Some(cwd) = self.project_lookup.get().and_then(|f| f(panel)).map(|p| p.cwd) else { return };
        let now = now_ms();
        let active = self.active.lock().unwrap().clone();
        let mut lines = vec![];
        let mut wakes = vec![];
        let mut stalls: Vec<(String, String, String)> = vec![];
        let changed = self.with_ws(panel, |ws| {
            let workers: Vec<String> = ws.members.iter().filter(|m| m.temp_task.is_some()).map(|m| m.id.clone()).collect();
            let status_at: std::collections::HashMap<String, u64> = ws.members.iter().map(|m| (m.id.clone(), m.status_at)).collect();
            let mut changed = false;
            for l in ws.todo_lists.iter_mut().filter(|l| l.auto.as_ref().is_some_and(|a| !a.paused)) {
                let lb = labels(&l.items);
                for (i, t) in l.items.iter_mut().enumerate() {
                    let (Some(limit), Some(w)) = (t.timeout_m, t.worker.clone()) else { continue };
                    if t.state != TaskState::Doing || limit == 0 {
                        continue;
                    }
                    let last = t.log.last().map_or(0, |e| e.at).max(active.get(&format!("{panel}/{w}")).copied().unwrap_or(0)).max(status_at.get(&w).copied().unwrap_or(0));
                    if now.saturating_sub(last) < limit as u64 * 60_000 {
                        continue;
                    }
                    let task = format!("{}「{}」", lb[i], t.text);
                    if workers.contains(&w) {
                        stalls.push((l.id.clone(), t.id.clone(), w.clone()));
                        continue;
                    }
                    if t.log.last().is_some_and(|e| e.what == "timeout") {
                        t.state = TaskState::Waiting;
                        t.wait = tr!("auto.wait.timeout", n = limit * 2);
                        event(t, "auto", "wait", None);
                        lines.push((l.id.clone(), task.clone(), tr!("auto.timedOut", plan = l.name, task = task, n = limit * 2)));
                    } else {
                        event(t, "auto", "timeout", None);
                        let brief = format!("Task {} \"{}\" of plan \"#{}\" has had no sign of progress for {limit} minutes. If it is finished, task_done with what came of it; if you are stuck, task_fail saying why; if someone else should, task_release. Otherwise carry on with it now.", lb[i], t.text, l.num);
                        wakes.push((l.id.clone(), task.clone(), w.clone(), brief));
                    }
                    changed = true;
                }
            }
            changed
        });
        if changed {
            self.emit_todos(panel);
        }
        for (plan, task, worker) in stalls {
            self.project_stalled(panel, &plan, &task, &worker);
        }
        for (plan, task, text) in lines {
            self.run_line(panel, &plan, Some(task), text);
        }
        for (plan, task, member, brief) in wakes {
            let alias = self.alias_of(panel, &member).unwrap_or_default();
            let m = self.push_msg(panel, msg("system", Body::Run { plan, task: Some(task.clone()), text: tr!("auto.timeoutRemind", task = task, alias = alias), woke: Some(member.clone()), brief }, false));
            self.queue_round(panel, Some(vec![member]), cwd.clone(), Some((m.id, m.seq)));
        }
    }

    /// Checks the tasks whose agent said they're done (`task_done` set them `check`): each command
    /// must succeed in the project's folder (the first time a command runs there, the human allows
    /// it), each file must be there. Passed, the task is done; failed, it goes back to its agent
    /// with what went wrong, up to its retries, then waits for the human.
    fn run_checks(self: &Arc<Self>, panel: &str) {
        let Some(cwd) = self.project_lookup.get().and_then(|f| f(panel)).map(|p| p.cwd) else { return };
        type Todo = (String, String, Vec<Check>, String, String, String, Vec<String>);
        let (todo, waits): (Vec<Todo>, bool) = self.with_ws(panel, |ws| {
            let (mut out, mut waits) = (vec![], false);
            for l in ws.todo_lists.iter_mut() {
                // A workflow's commands the human saw when they saved it are allowed wherever it runs.
                let wf = l.from.as_ref().map(|f| format!("wf:{}", f.workflow));
                for t in l.items.iter_mut().filter(|t| t.state == TaskState::Doing && t.log.last().is_some_and(|e| e.what == "check")) {
                    let unapproved: Vec<String> = t.checks.iter().filter_map(|c| match c { Check::Cmd { cmd, .. } if !checks_allowed(&cwd, cmd) && !wf.as_ref().is_some_and(|w| checks_allowed(w, cmd)) => Some(cmd.clone()), _ => None }).collect();
                    if unapproved.is_empty() {
                        event(t, "auto", "checking", None);
                        // What rules and judges look at: the run's folder, the task, what came of it.
                        let dir = l.from.as_ref().map(|f| f.dir.clone()).unwrap_or_default();
                        let what = format!("{}{}", t.text, if t.goal.is_empty() { String::new() } else { format!("\nGoal: {}", t.goal) });
                        let rules = t.branches.iter().map(|b| match &b.when { Cond::Rule { code } => code.clone(), _ => String::new() }).collect();
                        out.push((l.id.clone(), t.id.clone(), t.checks.clone(), dir, what, t.result.clone(), rules));
                    } else {
                        t.state = TaskState::Waiting;
                        t.wait = tr!("auto.wait.allow", cmd = unapproved.join("；"));
                        event(t, "auto", "allow", None);
                        waits = true;
                    }
                }
            }
            (out, waits)
        });
        // Told only when something changed: telling looks again (`kick`).
        if waits || !todo.is_empty() {
            self.emit_todos(panel);
        }
        for (list, item, checks, dir, what, result, rules) in todo {
            let (hub, panel, cwd) = (self.clone(), panel.to_string(), cwd.clone());
            tokio::spawn(async move {
                let mut failed = check_all(&cwd, &dir, &result, &checks).await;
                // Criteria in words last (they cost a model call): only once the rest passed.
                for c in &checks {
                    if failed.is_some() {
                        break;
                    }
                    if let Check::Prompt { text } = c {
                        failed = hub.judge(&panel, &dir, &what, &result, text).await;
                    }
                }
                // Passed: the branch whose rule holds (the first), judged here, not by the agent.
                let mut hit = None;
                if failed.is_none() {
                    for (k, code) in rules.iter().enumerate().filter(|(_, c)| !c.is_empty()) {
                        match run_rule(&cwd, &dir, &result, code).await {
                            Ok(None) => {
                                hit = Some(k);
                                break;
                            }
                            Ok(Some(_)) => {}
                            Err(why) => {
                                failed = Some(format!("The rule is wrong: {why}"));
                                break;
                            }
                        }
                    }
                }
                hub.checked(&panel, &list, &item, failed, &cwd, hit);
            });
        }
    }

    /// A criterion in words, judged by a small model apart from the agent that did the task (it
    /// doesn't mark its own work): the task, what came of it, the files of its run (a little of
    /// each). None: it holds; else why not. No Claude account to judge on: said so, for the human.
    pub(super) async fn judge(&self, panel: &str, dir: &str, what: &str, result: &str, criterion: &str) -> Option<String> {
        // On a chat's Claude agent's account, else any logged-in Claude account.
        let account = self.with_ws(panel, |ws| ws.members.iter().find(|m| m.kind == crate::workspace::AgentKind::Claude).map(|m| m.account.clone())).flatten().or_else(|| self.accounts.list().into_iter().find(|a| a.kind == crate::workspace::AgentKind::Claude && a.logged_in).map(|a| a.id));
        let Some(account) = account else { return Some("The judge is wrong: no Claude account to judge with".into()) };
        let judge: Member = match serde_json::from_value(serde_json::json!({ "id": "judge", "kind": "claude", "alias": "judge", "model": JUDGE_MODEL, "account": account })) {
            Ok(m) => m,
            Err(e) => return Some(format!("The judge is wrong: {e}")),
        };
        let mut files = String::new();
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten().filter(|e| e.path().is_file()).take(5) {
            let text: String = std::fs::read_to_string(e.path()).unwrap_or_default().chars().take(4000).collect();
            files.push_str(&format!("\n--- {} ---\n{text}\n", e.file_name().to_string_lossy()));
        }
        let prompt = format!(
            "You check one task's result against a criterion, for a workflow. Judge only by the criterion.\n\nCriterion: {criterion}\n\nTask: {what}\n\nWhat its agent said came of it:\n{result}\n{}\nAnswer with one line only: PASS, or FAIL: <why, in one sentence, in the criterion's language>.",
            if files.is_empty() { String::new() } else { format!("\nThe files it made:{files}") }
        );
        let env = self.env().await;
        let cwd = if dir.is_empty() { ".".to_string() } else { dir.to_string() };
        match super::threads::claude_turn(&env, &self.accounts, &judge, super::threads::Start::Fresh, &cwd, &prompt, None).await {
            Ok((text, _)) => {
                let line = text.trim().lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim().to_string();
                if line.to_uppercase().starts_with("PASS") {
                    None
                } else {
                    Some(format!("The judge found it falls short of \"{criterion}\": {}", line.trim_start_matches(|c: char| c.is_ascii_alphabetic() || c == ':' || c == ' ').trim()))
                }
            }
            Err(e) => Some(format!("The judge is wrong: {e}")),
        }
    }

    /// How a task's checks went (None: all passed).
    /// `hit`: the branch a rule chose (else "其他", if the step has one).
    fn checked(self: &Arc<Self>, panel: &str, list: &str, item: &str, failed: Option<String>, cwd: &str, hit: Option<usize>) {
        let mut back: Option<(String, String, String)> = None;
        let mut line: Option<(String, Option<String>, String)> = None;
        let _ = self.with_list(panel, list, |l| {
            let lb = labels(&l.items);
            let (name, num, plan) = (l.name.clone(), l.num, l.id.clone());
            let Some(i) = l.items.iter().position(|t| t.id == item) else { return Ok(()) };
            let t = &mut l.items[i];
            let task = format!("{}「{}」", lb[i], t.text);
            let who = t.worker.clone().unwrap_or_default();
            // Passed, with a branch to take (a rule's, else "其他"): the run goes that way at once.
            let route = if failed.is_none() { hit.or_else(|| t.branches.iter().position(|b| b.when == Cond::Else)) } else { None };
            if let Some(k) = route {
                t.state = TaskState::Done;
                t.done_by = Some(who.clone());
                t.worker = None;
                t.error.clear();
                event(t, &who, "done", None);
                let result = t.result.clone();
                let went = go(l, i, k, &result);
                line = Some((plan, Some(task.clone()), went_line(&name, &task, &went)));
                return Ok(());
            }
            match failed {
                None if t.gate => {
                    t.state = TaskState::Waiting;
                    t.done_by = Some(who.clone());
                    t.worker = None;
                    t.error.clear();
                    t.wait = tr!("auto.wait.gate");
                    event(t, &who, "gate", None);
                    line = Some((plan, Some(task.clone()), tr!("auto.gate", plan = name, task = task)));
                }
                None => {
                    t.state = TaskState::Done;
                    t.done_by = Some(who.clone());
                    t.worker = None;
                    t.error.clear();
                    event(t, &who, "done", None);
                    line = Some((plan, Some(task.clone()), tr!("auto.checked", plan = name, task = task)));
                }
                // The command itself is wrong: the human fixes the workflow, the agent can't.
                Some(why) if check_broken(&why) => {
                    t.error = why.clone();
                    t.state = TaskState::Waiting;
                    t.wait = tr!("auto.wait.badCheck");
                    event(t, "auto", "check_failed", None);
                    line = Some((plan, Some(task.clone()), tr!("auto.badCheck", plan = name, task = task)));
                }
                Some(why) => {
                    t.error = why.clone();
                    if t.attempts > t.retries.unwrap_or(2) {
                        t.state = TaskState::Waiting;
                        t.wait = tr!("auto.wait.checks", n = t.attempts);
                        event(t, "auto", "check_failed", None);
                        line = Some((plan, Some(task.clone()), tr!("auto.checkGaveUp", plan = name, task = task, n = t.attempts)));
                    } else {
                        t.attempts += 1;
                        event(t, "auto", "check_failed", None);
                        line = Some((plan, Some(task.clone()), tr!("auto.checkFailed", plan = name, task = task, n = t.attempts)));
                        back = Some((who, task, format!("Task {} \"{}\" of plan \"#{num}\" didn't pass its check:\n{why}\nFix it, then task_done again (attempt {}).", lb[i], t.text, t.attempts)));
                    }
                }
            }
            Ok(())
        });
        if let Some((plan, task, text)) = line {
            self.run_line(panel, &plan, task, text);
        }
        if let Some((member, task, brief)) = back {
            let m = self.push_msg(panel, msg("system", Body::Run { plan: list.to_string(), task: Some(task), text: String::new(), woke: Some(member.clone()), brief }, false));
            self.queue_round(panel, Some(vec![member]), cwd.to_string(), Some((m.id, m.seq)));
        }
        self.kick(panel);
    }

    /// The human allows a task's check commands in this project, and the checks run.
    pub fn plan_check_allow(&self, panel: &str, list: &str, item: &str) -> Result<(), String> {
        let cwd = self.project_lookup.get().and_then(|f| f(panel)).map(|p| p.cwd).ok_or("This chat is no longer open.")?;
        self.with_list(panel, list, |l| {
            let t = l.items.iter_mut().find(|t| t.id == item).ok_or("No such task.")?;
            for c in &t.checks {
                if let Check::Cmd { cmd, .. } = c {
                    allow_check(&cwd, cmd)?;
                }
            }
            if let Some(Script::Cmd { cmd }) = &t.script {
                allow_check(&cwd, cmd)?;
            }
            if t.state == TaskState::Waiting && t.log.last().is_some_and(|e| e.what == "allow") {
                t.wait.clear();
                // A script is run again from the start; a check goes on being checked.
                if t.script.is_some() {
                    t.state = TaskState::Todo;
                    event(t, "you", "allowed", None);
                } else {
                    t.state = TaskState::Doing;
                    event(t, "you", "check", None);
                }
            }
            Ok(())
        })?;
        self.kick(panel);
        Ok(())
    }

    /// Runs a script step of a running plan (taken by `hand_out`): its command (allowed by the human
    /// when they saved the workflow, or in this project) or its Starlark, the run's variables put in.
    fn start_script(self: &Arc<Self>, panel: &str, list: &str, item: &str, cwd: &str) {
        let job = self.with_ws(panel, |ws| {
            let l = ws.todo_lists.iter_mut().find(|l| l.id == list)?;
            let i = l.items.iter().position(|t| t.id == item)?;
            let wf = l.from.as_ref().map(|f| format!("wf:{}", f.workflow));
            let dir = l.from.as_ref().map(|f| f.dir.clone()).unwrap_or_default();
            // What the step before came to: a Starlark script's `result`.
            let st = steps(&l.items);
            let at = st.iter().position(|s| s.contains(&i)).unwrap_or(0);
            let before = at.checked_sub(1).map(|p| st[p].iter().map(|&j| l.items[j].result.clone()).filter(|r| !r.is_empty()).collect::<Vec<_>>().join("\n")).unwrap_or_default();
            let vars = l.vars.clone();
            let t = &mut l.items[i];
            let minutes = t.timeout_m.filter(|m| *m > 0).unwrap_or(SCRIPT_MINUTES);
            let script = t.script.clone()?;
            if let Script::Cmd { cmd } = &script {
                if !checks_allowed(cwd, cmd) && !wf.as_ref().is_some_and(|w| checks_allowed(w, cmd)) {
                    t.state = TaskState::Waiting;
                    t.wait = tr!("auto.wait.allow", cmd = cmd);
                    event(t, "auto", "allow", None);
                    return Some(None);
                }
            }
            Some(Some((script, dir, before, vars, minutes)))
        });
        let Some(Some((script, dir, before, vars, minutes))) = job else {
            self.emit_todos(panel);
            return;
        };
        if let Script::Vote { question, voters, file } = &script {
            self.emit_todos(panel);
            self.start_vote(panel, list, item, cwd, &fill_vars(question, &vars), voters.clone(), file);
            return;
        }
        let (hub, panel, list, item, cwd) = (self.clone(), panel.to_string(), list.to_string(), item.to_string(), cwd.to_string());
        tokio::spawn(async move {
            let ran = run_script(&cwd, &dir, &script, &vars, &before, minutes).await;
            hub.scripted(&panel, &list, &item, ran, &cwd);
        });
    }

    /// How a script step went: what it printed is its result (and its variable), then the run goes
    /// by the first branch that holds; else on, or, failed, the human decides.
    fn scripted(self: &Arc<Self>, panel: &str, list: &str, item: &str, ran: Ran, cwd: &str) {
        let r = self.with_list(panel, list, |l| {
            let Some(i) = l.items.iter().position(|t| t.id == item && t.state == TaskState::Doing) else { return Ok(None) };
            let lb = labels(&l.items);
            let (name, id) = (l.name.clone(), l.id.clone());
            let dir = l.from.as_ref().map(|f| f.dir.clone()).unwrap_or_default();
            // What it printed goes to its file first (when it went), then its outputs must be there.
            let file = l.items[i].file.clone();
            let ran = match ran {
                Ran::Ok(out) if !file.is_empty() => {
                    let path = std::path::Path::new(cwd).join(out_path(&dir, &file));
                    let _ = path.parent().map(std::fs::create_dir_all);
                    match std::fs::write(&path, &out) {
                        Ok(()) => Ran::Ok(out),
                        Err(e) => Ran::Failed(format!("`{file}` couldn't be written: {e}"), out),
                    }
                }
                r => r,
            };
            let ran = match ran {
                Ran::Ok(out) => match l.items[i].outputs.iter().find(|o| !std::path::Path::new(cwd).join(out_path(&dir, o)).exists()) {
                    Some(o) => Ran::Failed(format!("`{o}` isn't there."), out),
                    None => Ran::Ok(out),
                },
                r => r,
            };
            let (out, failed) = match &ran {
                Ran::Ok(o) | Ran::End(_, o) => (o.trim().to_string(), None),
                Ran::Failed(w, o) | Ran::Broken(w, o) => (o.trim().to_string(), Some(w.clone())),
            };
            // What it printed last, as JSON, may set variables (or end the run: `{"end": "why"}`).
            let said: Option<serde_json::Value> = out.lines().last().filter(|x| x.trim_start().starts_with('{')).and_then(|x| serde_json::from_str(x).ok());
            if failed.is_none() {
                if let Some(vs) = said.as_ref().and_then(|v| v["vars"].as_object()) {
                    for (k, v) in vs {
                        l.vars.insert(k.clone(), v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()));
                    }
                }
                let var = l.items[i].var.clone();
                if !var.is_empty() {
                    let printed = if said.is_some() { out.lines().take(out.lines().count().saturating_sub(1)).collect::<Vec<_>>().join("\n") } else { out.clone() };
                    l.vars.insert(var, printed.trim().to_string());
                }
            }
            let task = format!("{}「{}」", lb[i], fill_vars(&l.items[i].text, &l.vars));
            let t = &mut l.items[i];
            t.worker = None;
            t.result = clip(&out);
            let end = match &ran {
                Ran::End(why, _) => Some(why.clone()),
                Ran::Ok(_) => said.as_ref().and_then(|v| v["end"].as_str()).map(str::to_string),
                _ => None,
            };
            if let Some(why) = failed {
                t.error = why.clone();
                if let (false, Some(k)) = (matches!(ran, Ran::Broken(..)), t.branches.iter().position(|b| b.when == Cond::Failed)) {
                    t.state = TaskState::Failed;
                    t.ignored = Some(crate::workspace::Ignored { by: "auto".into(), why: tr!("auto.failBranch") });
                    event(t, "auto", "fail", None);
                    let went = go(l, i, k, &why);
                    return Ok(Some((id, task.clone(), went_line(&name, &task, &went))));
                }
                // The script itself is wrong (not found, bad syntax): the human fixes the workflow.
                let broken = matches!(ran, Ran::Broken(..));
                t.state = TaskState::Waiting;
                t.wait = tr!(if broken { "auto.wait.badScript" } else { "auto.wait.script" });
                event(t, "auto", "script_failed", None);
                return Ok(Some((id, task.clone(), tr!(if broken { "auto.badScript" } else { "auto.scriptFailed" }, plan = name, task = task))));
            }
            t.error.clear();
            t.state = TaskState::Done;
            t.done_by = Some("auto".into());
            event(t, "auto", "done", None);
            if let Some(why) = end {
                end_run(l, i, true, &why);
                return Ok(Some((id, task.clone(), went_line(&name, &task, &Went::Ended(true)))));
            }
            let hit = l.items[i].branches.iter().position(|b| match &b.when {
                Cond::Empty => out.is_empty(),
                Cond::Contains { text } => !text.is_empty() && out.contains(text.as_str()),
                _ => false,
            }).or_else(|| l.items[i].branches.iter().position(|b| b.when == Cond::Else));
            if let Some(k) = hit {
                let went = go(l, i, k, &out);
                return Ok(Some((id, task.clone(), went_line(&name, &task, &went))));
            }
            let t = &mut l.items[i];
            if t.gate {
                t.state = TaskState::Waiting;
                t.wait = tr!("auto.wait.gate");
                event(t, "auto", "gate", None);
                return Ok(Some((id, task.clone(), tr!("auto.gate", plan = name, task = task))));
            }
            Ok(Some((id, task.clone(), tr!("auto.scriptDone", plan = name, task = task))))
        });
        if let Ok(Some((plan, task, line))) = r {
            self.run_line(panel, &plan, Some(task), line);
        }
        self.kick(panel);
    }

    /// Whether a run of this workflow is still going in this chat.
    pub fn running_of(&self, panel: &str, workflow: &str) -> bool {
        self.with_ws(panel, |ws| ws.todo_lists.iter().any(|l| l.from.as_ref().is_some_and(|f| f.workflow == workflow) && l.auto.is_some() && !l.items.iter().all(|t| through(t) || t.archived)))
    }

    /// Every plan of the chats open now, with its chat: for Home's 任務. Those let go of from memory
    /// (nothing running in them) count as open still.
    pub fn all_plans(&self) -> Vec<(String, Plan)> {
        let ws = self.workspaces.lock().unwrap();
        let mut all: Vec<(String, Plan)> = ws.iter().flat_map(|(panel, w)| w.todo_lists.iter().map(|l| (panel.clone(), l.clone()))).collect();
        for (panel, ls) in self.let_go_plans.lock().unwrap().iter().filter(|(p, _)| !ws.contains_key(*p)) {
            all.extend(ls.iter().map(|l| (panel.clone(), l.clone())));
        }
        all
    }


    /// The switch for every running plan.
    pub fn set_auto_off(&self, off: bool) {
        self.auto_off.store(off, std::sync::atomic::Ordering::Relaxed);
        if !off {
            // Running plans said they were held: that's over.
            let why = tr!("auto.why.allOff");
            let mut ws = self.workspaces.lock().unwrap();
            for a in ws.values_mut().flat_map(|w| w.todo_lists.iter_mut()).filter_map(|l| l.auto.as_mut()).filter(|a| a.held || a.why == why) {
                a.why.clear();
                a.held = false;
            }
        }
        if !off {
            let panels: Vec<String> = self.workspaces.lock().unwrap().keys().cloned().collect();
            for p in panels {
                self.kick(&p);
            }
        }
    }

    /// Runs a workflow in this chat (for a card, a task of another plan, if given): a plan of its
    /// tasks, running by itself at once. Returns the plan's id.
    pub fn workflow_run(&self, panel: &str, w: &crate::workflows::Workflow, card: Option<CardRef>, how: &str, vars: std::collections::BTreeMap<String, String>, debate: Option<DebateRun>) -> Result<String, String> {
        if w.version == 0 {
            return Err(tr!("wf.err.draftOnly"));
        }
        // A debate is started by hand, with its topic and who is in it.
        let debate = match (w.is_debate(), debate) {
            (true, Some(d)) => Some(self.debate_check(panel, d, w.debate_rounds())?),
            (true, None) => return Err(tr!("debate.err.byHand")),
            (false, _) => None,
        };
        let card_text = match &card {
            Some(c) => Some(self.with_ws(panel, |ws| ws.todo_lists.iter().find(|l| l.id == c.list).and_then(|l| l.items.iter().find(|t| t.id == c.item)).map(|t| t.text.clone())).ok_or("No such card.")?),
            None => None,
        };
        let name_of = |n: usize| match (&card_text, &debate) {
            (_, Some(d)) => format!("{} #{n} · {}", w.name, d.topic.chars().take(60).collect::<String>()),
            (Some(c), None) => format!("{} #{n} · {c}", w.name),
            (None, None) => format!("{} #{n}", w.name),
        };
        // The next number, past any plan that already has the name (a deleted run, one renamed, a
        // plan whose run never got going).
        let name = self.with_ws(panel, |ws| {
            let mut n = ws.todo_lists.iter().filter(|l| l.from.as_ref().is_some_and(|f| f.workflow == w.id)).count() + 1;
            while ws.todo_lists.iter().any(|l| l.name.eq_ignore_ascii_case(&name_of(n))) {
                n += 1;
            }
            name_of(n)
        });
        let fill = |s: &str| match &card_text { Some(c) => s.replace("{卡片}", c), None => s.replace("{卡片}", "").trim().to_string() };
        let plan = self.todo_list_create(panel, &name, PlanKind::Workflow)?;
        // Its own folder for what its steps make; a step's outputs are checked to be there.
        let cwd = self.project_lookup.get().and_then(|f| f(panel)).map(|p| p.cwd).unwrap_or_default();
        let dir = run_dir(&cwd, &plan.id);
        let _ = std::fs::create_dir_all(&dir);
        let dir = dir.to_string_lossy().to_string();
        let specs = match &debate {
            Some(d) => debate_steps(d, &self.with_ws(panel, |ws| ws.members.iter().map(|m| (m.id.clone(), m.alias.clone())).collect::<Vec<_>>())),
            None => w.steps.clone(),
        };
        // A step given to an agent of the chat (before runs had their own): one on that agent's model.
        let members = self.with_ws(panel, |ws| ws.members.clone());
        let assign = |a: &Assign| match a {
            Assign::Member(id) if debate.is_none() => match members.iter().find(|m| &m.id == id) {
                Some(m) if m.kind != AgentKind::Acp => Assign::Agent(pick_of(m)),
                _ => Assign::Anyone,
            },
            a => a.clone(),
        };
        let steps: Vec<Vec<NewTask>> = specs
            .iter()
            .map(|s| {
                s.iter()
                    .map(|t| {
                        let mut checks = t.checks.clone();
                        checks.extend(t.outputs.iter().map(|o| Check::File { path: out_path(&dir, o) }));
                        NewTask { text: fill(&t.text), goal: fill(&t.goal), note: fill(&t.how), refs: t.refs.clone(), knowledge: t.knowledge.clone(), outputs: t.outputs.iter().cloned().chain(Some(t.file.clone()).filter(|f| !f.is_empty() && !t.outputs.contains(f))).collect(), script: t.script.clone(), var: t.var.clone(), file: t.file.clone(), branches: t.branches.clone(), detach: t.detach, assign: assign(&t.assign), rel: t.rel, rel_to: t.rel_to, checks, retries: t.retries, gate: t.gate, timeout_m: t.timeout_m.or(w.timeout_m) , accept: String::new(), forbid: String::new(), touches: vec![], ver: 0 }
                    })
                    .collect()
            })
            .collect();
        self.todo_add(panel, &plan.id, "you", steps)?;
        self.with_list(panel, &plan.id, |l| {
            l.from = Some(PlanFrom { workflow: w.id.clone(), version: w.version, card, how: how.to_string(), dir: dir.clone(), debate: debate.clone(), max_agents: w.max_agents, sources: w.sources.clone(), mode: w.mode, accounts: w.accounts.clone() });
            l.vars = vars.into_iter().map(|(k, v)| (k.trim().to_string(), v.trim().to_string())).filter(|(k, _)| !k.is_empty()).collect();
            Ok(())
        })?;
        self.plan_auto(panel, &plan.id, true)?;
        // On disk at once: a run Recursion forgets when it stops within the save's wait is lost.
        self.save_now(panel);
        Ok(plan.id)
    }

    /// A debate as the human gave it, checked against the chat: a topic, two or more debaters
    /// among its agents, a moderator who is not one of them.
    fn debate_check(&self, panel: &str, mut d: DebateRun, rounds: u8) -> Result<DebateRun, String> {
        d.topic = d.topic.trim().to_string();
        if d.topic.is_empty() {
            return Err(tr!("debate.err.topic"));
        }
        let ids: Vec<String> = self.with_ws(panel, |ws| ws.members.iter().map(|m| m.id.clone()).collect());
        d.debaters.dedup();
        d.debaters.retain(|x| ids.contains(x) && *x != d.moderator);
        if d.debaters.len() < 2 {
            return Err(tr!("debate.err.debaters"));
        }
        if !ids.contains(&d.moderator) {
            return Err(tr!("debate.err.moderator"));
        }
        d.rounds = rounds;
        Ok(d)
    }

    /// A debate's vote step, now its turn: the poll of its debaters on the options its moderator
    /// wrote. Options that aren't there or are too few: the step fails, for the human to see.
    fn start_vote(self: &Arc<Self>, panel: &str, list: &str, item: &str, cwd: &str, question: &str, voters: Vec<String>, file: &str) {
        let dir = self.with_ws(panel, |ws| ws.todo_lists.iter().find(|l| l.id == list).and_then(|l| l.from.as_ref().map(|f| f.dir.clone()))).unwrap_or_default();
        let path = std::path::Path::new(cwd).join(out_path(&dir, file));
        let options = std::fs::read_to_string(&path).map(|s| vote_options(&s)).unwrap_or_default();
        if options.len() < 2 || options.len() > crate::workspace::POLL_OPTIONS_MAX {
            let why = tr!("debate.err.options", file = path.display().to_string(), max = crate::workspace::POLL_OPTIONS_MAX);
            self.scripted(panel, list, item, Ran::Broken(why, String::new()), cwd);
            return;
        }
        let task = Some(RunTag::new(list, item));
        if let Err(why) = self.poll_start(panel, question, &tr!("debate.pollNote"), options, None, cwd.to_string(), Some(voters), task) {
            self.scripted(panel, list, item, Ran::Broken(why, String::new()), cwd);
        }
    }

    /// A debate over (or ended), its moderator added for it done talking: it leaves the chat.
    fn moderators_leave(self: &Arc<Self>, panel: &str, cwd: &str) {
        let going: Vec<String> = self.with_ws(panel, |ws| {
            let idle: Vec<String> = ws.members.iter().filter(|m| m.status == MemberStatus::Idle).map(|m| m.id.clone()).collect();
            ws.todo_lists
                .iter_mut()
                .filter(|l| l.auto.is_none())
                .filter_map(|l| l.from.as_mut()?.debate.as_mut().filter(|d| d.temp && idle.contains(&d.moderator)))
                .map(|d| {
                    d.temp = false;
                    d.moderator.clone()
                })
                .collect()
        });
        // Agents added for a run that is over or stopped, once they are done talking.
        let runs_over: Vec<String> = self.with_ws(panel, |ws| leavers(ws));
        let mut going = going;
        for id in runs_over {
            if !going.contains(&id) {
                going.push(id);
            }
        }
        let mut leaving = LEAVING.lock().unwrap();
        for id in going {
            // Asked once: its removal takes a moment, and the sweep comes round often.
            if !leaving.insert(id.clone()) {
                continue;
            }
            let (me, panel, cwd) = (self.clone(), panel.to_string(), cwd.to_string());
            tokio::spawn(async move {
                me.remove_agent(&panel, &id, Some(cwd)).await;
                LEAVING.lock().unwrap().remove(&id);
            });
        }
    }

    /// The chats an agent of a workflow run may read besides its own (None: it is no run's).
    pub fn run_sources(&self, panel: &str, member: &str) -> Option<crate::workspace::Sources> {
        if let Some(s) = self.project_sources(panel, member) {
            return Some(s);
        }
        self.with_ws(panel, |ws| {
            let plan = ws.members.iter().find(|m| m.id == member)?.temp_run.clone()?;
            ws.todo_lists.iter().find(|l| l.id == plan)?.from.as_ref().map(|f| f.sources.clone())
        })
    }

    /// Agents added before their run was made (a debate's): theirs now, leaving when it is over.
    pub fn temps_join_run(&self, panel: &str, ids: &[String], plan: &str) {
        if ids.is_empty() {
            return;
        }
        self.with_ws(panel, |ws| {
            for m in ws.members.iter_mut().filter(|m| ids.contains(&m.id)) {
                m.temp_run = Some(plan.to_string());
            }
        });
        for m in self.with_ws(panel, |ws| ws.members.iter().filter(|m| ids.contains(&m.id)).cloned().collect::<Vec<_>>()) {
            self.emit(serde_json::json!({ "t": "ws_member", "panel": panel, "member": m }));
        }
    }

    /// Whether an agent on this model could work now (None), or why not: its account logged in
    /// and within the limits.
    /// Why a swarm's worker of this pick can't be started now (the project's kinds, the quota left,
    /// no account…), None: it can. What the engine checks before adding one.
    pub(super) fn start_block(&self, panel: &str, pick: &str) -> Option<String> {
        let limits = self.project_lookup.get().and_then(|f| f(panel)).map(|p| p.limits).unwrap_or_default();
        let (kind, _) = pick_parts(pick);
        if !limits.kinds.is_empty() && !limits.kinds.iter().any(|k| k == kind_key(kind)) {
            return Some(tr!("project.skip.kind", kind = model_words(pick)));
        }
        if let Some(left) = self.quota_left(kind).filter(|l| *l < limits.quota_left as f64) {
            return Some(tr!("project.skip.quota", kind = model_words(pick), left = left.round() as u64, floor = limits.quota_left));
        }
        self.can_add(pick)
    }

    fn can_add(&self, pick: &str) -> Option<String> {
        let (kind, _) = pick_parts(pick);
        let alias = match kind {
            AgentKind::Codex => "Codex",
            _ => "Claude",
        };
        let probe = Member { id: String::new(), kind, alias: alias.into(), model: None, running_model: None, copy: None, account: None, cli_session_id: None, cost_usd: 0.0, status: MemberStatus::Idle, usage: Default::default(), context_used: 0, context_window: 0, seen: 0, mode: Default::default(), effort: None, running_effort: None, prompt: String::new(), guides: Default::default(), mcp: Default::default(), skills: Default::default(), rule_picks: Default::default(), roles: vec![], waiting_for: None, replied: 0, replied_at: 0, status_at: 0, busy_at: 0, context_estimated: false, bg_tasks: Vec::new(), bg_lost: Vec::new(), muted: false, temp_run: None, temp_task: None };
        self.health(&probe).0
    }

    /// Adds an agent for a run's task: on the step's model, holding its role, knowing nothing of
    /// the chat (it starts after its latest message). Then the run looks again and wakes it.
    fn add_run_agent(self: &Arc<Self>, panel: &str, plan: &str, a: Add) {
        if !ADDING_FOR.lock().unwrap().insert((plan.to_string(), a.task.clone())) {
            return;
        }
        ADDING.lock().unwrap().entry(plan.to_string()).or_default().push((a.pick.clone(), a.role.clone()));
        let (me, panel, plan) = (self.clone(), panel.to_string(), plan.to_string());
        tokio::spawn(async move {
            let got = me.add_run_agent_now(&panel, &plan, &a).await;
            {
                let mut adding = ADDING.lock().unwrap();
                if let Some(v) = adding.get_mut(&plan) {
                    if let Some(k) = v.iter().position(|x| x.0 == a.pick && x.1 == a.role) {
                        v.remove(k);
                    }
                    if v.is_empty() {
                        adding.remove(&plan);
                    }
                }
                ADDING_FOR.lock().unwrap().remove(&(plan.clone(), a.task.clone()));
            }
            if let (Err(e), Some(task)) = (&got, &a.task_id) {
                // Project mode: the task's card asks the human (try again, or the agent hands it
                // to someone else); the goal's other tasks go on.
                me.project_add_failed(&panel, &plan, task, e);
                me.kick(&panel);
                return;
            }
            if let Err(e) = got {
                // Said, and the run waits: trying again every pass would only fail again.
                let name = me.with_ws(&panel, |ws| {
                    let l = ws.todo_lists.iter_mut().find(|l| l.id == plan)?;
                    let auto = l.auto.as_mut()?;
                    auto.paused = true;
                    auto.paused_by.clear();
                    auto.why = tr!("auto.addFailed", task = a.task, why = e.clone());
                    Some(l.name.clone())
                });
                if name.is_some() {
                    me.emit_todos(&panel);
                    me.run_line(&panel, &plan, Some(a.task.clone()), tr!("auto.addFailed", task = a.task, why = e));
                }
            }
            me.kick(&panel);
        });
    }

    async fn add_run_agent_now(self: &Arc<Self>, panel: &str, plan: &str, a: &Add) -> Result<String, String> {
        let (kind, model) = pick_parts(&a.pick);
        let store = self.project_lookup.get().and_then(|f| f(panel)).map(|p| p.store().to_string()).unwrap_or_default();
        let base = a.role.as_ref().and_then(|r| crate::roles::list(&store).into_iter().find(|x| &x.id == r)).map(|r| r.name).unwrap_or_else(|| if a.task_id.is_some() { "worker".into() } else { tr!("run.agentAlias") });
        // A project's worker: its own copy of the project first, where it will work.
        if let Some(t) = &a.task_id {
            self.prepare_worktree(panel, plan, t)?;
        }
        let id = self.add_temp_agent(panel, plan, &base, kind, model, a.role.clone().into_iter().collect()).await?;
        if let Some(t) = &a.task_id {
            self.update_member(panel, &id, |m| m.temp_task = Some(t.clone()));
            if let Some(m) = self.with_ws(panel, |ws| ws.members.iter().find(|m| m.id == id).cloned()) {
                self.emit(serde_json::json!({ "t": "ws_member", "panel": panel, "member": m }));
            }
        }
        Ok(id)
    }

    /// An agent added for a run (a debate's moderator and debaters too): named after `base` (with a
    /// number when taken), on this model, knowing nothing of the chat; it leaves when the run is over.
    pub async fn add_temp_agent(self: &Arc<Self>, panel: &str, plan: &str, base: &str, kind: AgentKind, model: Option<String>, roles: Vec<String>) -> Result<String, String> {
        let base: String = base.chars().filter(|c| c.is_alphanumeric() || *c == '_' || *c == '-').collect();
        let base = if base.is_empty() { tr!("run.agentAlias") } else { base };
        // As free as the chat's own agents are, when they all are the same (the human set them so);
        // else it edits on its own and asks before running commands.
        // Its run may say otherwise (its workflow's, or set for this run), and which account.
        let (said, account) = self.with_ws(panel, |ws| {
            let from = ws.todo_lists.iter().find(|l| l.id == plan).and_then(|l| l.from.as_ref());
            (from.and_then(|f| f.mode), from.and_then(|f| f.accounts.get(kind_key(kind)).cloned()))
        });
        // No account of that kind in Recursion yet: the CLI's own login on this computer, when it
        // has one (as adding it by hand would); else said plainly, not "no such account".
        if !self.accounts.list().iter().any(|a| a.kind == kind) {
            if crate::accounts::cli_logged_in(kind) {
                let a = self.accounts.adopt(kind);
                self.refresh_accounts(Some(&a.id)).await;
                self.emit_accounts();
            } else {
                return Err(tr!("swarm.err.noKind", kind = if kind == AgentKind::Codex { "Codex" } else { "Claude" }));
            }
        }
        let modes: Vec<PermMode> = self.with_ws(panel, |ws| ws.members.iter().filter(|m| m.temp_run.is_none() && m.kind != AgentKind::Acp).map(|m| m.mode).collect());
        // A swarm's worker: as its project's settings say, else as its leader may.
        let leader = self.lead_of(panel, plan);
        let leader_mode = leader.as_ref().and_then(|a| self.with_ws(panel, |ws| ws.members.iter().find(|m| &m.id == a).map(|m| m.mode)));
        let mode = match leader_mode {
            Some(lm) => self.project_lookup.get().and_then(|f| f(panel)).and_then(|p| p.limits.worker_mode).unwrap_or(lm),
            None => said.unwrap_or_else(|| run_mode(&modes)),
        };
        // Agents added at once (a run's parallel steps) may pick the same free name: the one in
        // second tries the next.
        let mut last = String::new();
        for _ in 0..5 {
            // Nor a name one that left had: a new worker named as an earlier one reads, to everyone, as that one
            // (a review's worker took itself for the tests' and stood down).
            let taken: Vec<String> = self.with_ws(panel, |ws| ws.members.iter().map(|m| m.alias.to_lowercase()).chain(ws.former.values().map(|f| f.alias.to_lowercase())).collect());
            let alias = (1..).map(|n| if n == 1 { base.clone() } else { format!("{base}{n}") }).find(|a| !taken.contains(&a.to_lowercase())).unwrap();
            match self.add_agent_as(panel, kind, alias.clone(), model.clone(), account.clone(), mode, Some((plan.to_string(), roles.clone()))).await {
                Ok(id) => return Ok(id),
                Err(e) if e == tr!("agent.err.duplicate", alias = alias) => last = e,
                Err(e) => return Err(e),
            }
        }
        Err(last)
    }

    /// Vote steps of this run whose poll has closed: done, the result their output.
    fn votes_closed(self: &Arc<Self>, panel: &str, plan: &str, cwd: &str) {
        let done: Vec<(String, String)> = self.with_ws(panel, |ws| {
            let names: std::collections::HashMap<String, String> = ws.members.iter().map(|m| (m.id.clone(), m.alias.clone())).collect();
            let Some(l) = ws.todo_lists.iter().find(|l| l.id == plan) else { return vec![] };
            l.items
                .iter()
                .filter(|t| t.state == TaskState::Doing && matches!(t.script, Some(Script::Vote { .. })))
                .filter_map(|t| {
                    let p = ws.polls.iter().find(|p| p.status == PollStatus::Closed && p.task.as_ref().is_some_and(|r| r.plan == plan && r.task == t.id))?;
                    let who = |v: &str| if v == "you" { "the human".to_string() } else { format!("@{}", names.get(v).cloned().unwrap_or_else(|| "agent".into())) };
                    Some((t.id.clone(), format!("{}\n{}", p.ballot(), p.result(&who))))
                })
                .collect()
        });
        for (item, result) in done {
            self.scripted(panel, plan, &item, Ran::Ok(result), cwd);
        }
    }

    /// A run that is done marks its card done.
    fn card_done(&self, panel: &str, from: &PlanFrom, run: &str) {
        let Some(c) = &from.card else { return };
        let _ = self.with_list(panel, &c.list, |l| {
            if let Some(t) = l.items.iter_mut().find(|t| t.id == c.item && t.state != TaskState::Done) {
                t.state = TaskState::Done;
                t.worker = None;
                if t.result.is_empty() {
                    t.result = tr!("wf.cardDone", run = run);
                }
                event(t, "auto", "done", None);
            }
            Ok(())
        });
    }

    /// A line in the chat about a workflow (an agent drafted one): the UI offers to open it.
    pub fn workflow_note(&self, panel: &str, workflow: &str, text: String) {
        self.push_msg(panel, msg("system", Body::Run { plan: format!("wf:{workflow}"), task: None, text, woke: None, brief: String::new() }, false));
    }

    /// A line in the chat about a running plan, for the human only.
    pub(super) fn run_line(&self, panel: &str, plan: &str, task: Option<String>, text: String) {
        self.push_msg(panel, msg("system", Body::Run { plan: plan.to_string(), task, text, woke: None, brief: String::new() }, false));
    }
}

/// Commands the human allowed as checks, per project folder: kept with Recursion, not in the
/// project (a cloned repository can't allow its own).
fn skip_context(m: &Member, ctx: f64) -> String {
    tr!("auto.skip.context", alias = m.alias, pct = (ctx * 100.0).round() as u64)
}

fn allowed_path() -> std::path::PathBuf {
    if cfg!(test) {
        return std::env::temp_dir().join(format!("recursiond-test-checks-{}.json", std::process::id()));
    }
    crate::home().join("check-commands.json")
}

fn checks_allowed(cwd: &str, cmd: &str) -> bool {
    let all: std::collections::BTreeMap<String, Vec<String>> = std::fs::read(allowed_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    all.get(cwd).is_some_and(|l| l.iter().any(|c| c == cmd))
}

/// The human saved (or published) workflow `id` seeing these commands: allowed as its checks.
pub fn allow_workflow_checks(id: &str, cmds: &[String]) -> Result<(), String> {
    cmds.iter().try_for_each(|c| allow_check(&format!("wf:{id}"), c))
}

fn allow_check(cwd: &str, cmd: &str) -> Result<(), String> {
    let path = allowed_path();
    let mut all: std::collections::BTreeMap<String, Vec<String>> = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let l = all.entry(cwd.to_string()).or_default();
    if !l.iter().any(|c| c == cmd) {
        l.push(cmd.to_string());
    }
    std::fs::write(&path, serde_json::to_vec_pretty(&all).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

/// Runs the checks in order; the first that fails says why (its output's end).
async fn check_all(cwd: &str, dir: &str, result: &str, checks: &[Check]) -> Option<String> {
    for c in checks {
        match c {
            Check::Prompt { .. } => {}
            Check::Rule { code } => match run_rule(cwd, dir, result, code).await {
                Ok(None) => {}
                Ok(Some(why)) => return Some(format!("The rule didn't hold: {why}")),
                Err(why) => return Some(format!("The rule is wrong: {why}")),
            },
            Check::File { path } => {
                if !std::path::Path::new(cwd).join(path).exists() {
                    return Some(format!("`{path}` isn't there."));
                }
            }
            Check::Cmd { cmd, timeout_s } => {
                // Its own process group: past the time, the whole of it goes (a test runner's children too).
                let mut c = tokio::process::Command::new("sh");
                c.arg("-c").arg(cmd).current_dir(cwd).kill_on_drop(true).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
                #[cfg(unix)]
                c.process_group(0);
                let child = match c.spawn() {
                    Ok(ch) => ch,
                    Err(e) => return Some(format!("`{cmd}` didn't start: {e}")),
                };
                let pid = child.id();
                let run = child.wait_with_output();
                match tokio::time::timeout(std::time::Duration::from_secs(timeout_s.unwrap_or(600)), run).await {
                    Err(_) => {
                        #[cfg(unix)]
                        if let Some(pid) = pid {
                            let _ = std::process::Command::new("kill").arg("-KILL").arg(format!("-{pid}")).status();
                        }
                        return Some(format!("`{cmd}` took longer than {} s.", timeout_s.unwrap_or(600)));
                    }
                    Ok(Err(e)) => return Some(format!("`{cmd}` didn't start: {e}")),
                    Ok(Ok(out)) if !out.status.success() => {
                        let all = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
                        let tail: Vec<&str> = all.lines().rev().take(30).collect::<Vec<_>>().into_iter().rev().collect();
                        return Some(format!("`{cmd}` failed ({}):\n{}", out.status, tail.join("\n")));
                    }
                    Ok(Ok(_)) => {}
                }
            }
        }
    }
    None
}

/// Runs a Starlark rule (tools/recursion-rules, a program of its own beside this one: built with
/// the daemon, the starlark crate would change how it reads JSON). Ok(None): it holds; Ok(Some):
/// why not; Err: the rule itself is wrong, or the program can't be run.
pub async fn run_rule(cwd: &str, dir: &str, result: &str, code: &str) -> Result<Option<String>, String> {
    let v = rules_call(serde_json::json!({ "code": code, "cwd": cwd, "dir": dir, "result": result })).await?;
    let why = v["why"].as_str().unwrap_or("").to_string();
    match v["outcome"].as_str() {
        Some("pass") => Ok(None),
        Some("fail") => Ok(Some(why)),
        _ => Err(why),
    }
}

/// One call of tools/recursion-rules: what to run on its stdin, what it said back.
async fn rules_call(input: serde_json::Value) -> Result<serde_json::Value, String> {
    use tokio::io::AsyncWriteExt;
    let beside = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("recursion-rules"))).filter(|p| p.exists());
    let bin = beside.unwrap_or_else(|| std::path::PathBuf::from("recursion-rules"));
    let mut child = tokio::process::Command::new(&bin)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("recursion-rules didn't start ({e})"))?;
    let input = input.to_string();
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(input.as_bytes()).await;
    }
    let out = match tokio::time::timeout(std::time::Duration::from_secs(10), child.wait_with_output()).await {
        Ok(Ok(o)) => o,
        Ok(Err(e)) => return Err(format!("recursion-rules: {e}")),
        Err(_) => return Err("it took longer than 10 s".into()),
    };
    serde_json::from_slice(&out.stdout).map_err(|_| "recursion-rules said nothing readable".to_string())
}

/// How long a script step may run when its step doesn't say (minutes): then it is stopped, failed.
const SCRIPT_MINUTES: u32 = 10;

/// How a script step went: what it printed; the run's end it asked for (exit status 78, or
/// Starlark's `end("why")`: why, what it printed); a failure (why, what it printed); or the script
/// itself is wrong (not found, bad syntax).
#[derive(Debug, PartialEq)]
enum Ran {
    Ok(String),
    End(String, String),
    Failed(String, String),
    Broken(String, String),
}

/// What a step keeps of what a script printed: its end, past 4000 characters.
fn clip(s: &str) -> String {
    let n = s.chars().count();
    if n <= 4000 {
        return s.to_string();
    }
    format!("…{}", s.chars().skip(n - 4000).collect::<String>())
}

/// Runs a script step: a command in the project's folder (the run's variables put in its words, and
/// in its environment as RUN_<NAME>; RUN_DIR its run's folder), or Starlark (tools/recursion-rules).
async fn run_script(cwd: &str, dir: &str, script: &Script, vars: &std::collections::BTreeMap<String, String>, before: &str, minutes: u32) -> Ran {
    let cmd = match script {
        Script::Star { code } => {
            return match rules_call(serde_json::json!({ "mode": "script", "code": fill_vars(code, vars), "cwd": cwd, "dir": dir, "result": before, "vars": vars })).await {
                Err(why) => Ran::Broken(why, String::new()),
                Ok(v) => {
                    let (why, out) = (v["why"].as_str().unwrap_or("").to_string(), v["output"].as_str().unwrap_or("").to_string());
                    match v["outcome"].as_str() {
                        Some("pass") => Ran::Ok(out),
                        Some("end") => Ran::End(why, out),
                        Some("fail") => Ran::Failed(why, out),
                        _ => Ran::Broken(why, out),
                    }
                }
            };
        }
        Script::Cmd { cmd } => fill_vars(cmd, vars),
        // Held by Recursion (`start_vote`), never run.
        Script::Vote { .. } => return Ran::Broken("a poll is not run as a script".into(), String::new()),
    };
    let mut c = tokio::process::Command::new("sh");
    c.arg("-c").arg(&cmd).current_dir(cwd).kill_on_drop(true).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    for (k, v) in vars {
        c.env(format!("RUN_{}", k.to_uppercase()), v);
    }
    if !dir.is_empty() {
        c.env("RUN_DIR", dir);
    }
    #[cfg(unix)]
    c.process_group(0);
    let child = match c.spawn() {
        Ok(ch) => ch,
        Err(e) => return Ran::Broken(format!("`{cmd}` didn't start: {e}"), String::new()),
    };
    let pid = child.id();
    match tokio::time::timeout(std::time::Duration::from_secs(minutes as u64 * 60), child.wait_with_output()).await {
        Err(_) => {
            #[cfg(unix)]
            if let Some(pid) = pid {
                let _ = std::process::Command::new("kill").arg("-KILL").arg(format!("-{pid}")).status();
            }
            Ran::Failed(format!("`{cmd}` took longer than {minutes} min: stopped."), String::new())
        }
        Ok(Err(e)) => Ran::Broken(format!("`{cmd}` didn't start: {e}"), String::new()),
        Ok(Ok(out)) => {
            let stdout = String::from_utf8_lossy(&out.stdout).to_string();
            if out.status.success() {
                return Ran::Ok(stdout);
            }
            let err = String::from_utf8_lossy(&out.stderr);
            let tail: Vec<&str> = err.lines().rev().take(30).collect::<Vec<_>>().into_iter().rev().collect();
            let why = format!("`{cmd}` failed ({}){}", out.status, if tail.is_empty() { String::new() } else { format!(":\n{}", tail.join("\n")) });
            match out.status.code() {
                // The run ends here, done: the last line it printed says why.
                Some(78) => Ran::End(stdout.trim().lines().last().unwrap_or("").to_string(), stdout),
                Some(126) | Some(127) => Ran::Broken(why, stdout),
                // The shell couldn't read it (any language it speaks: "sh: -c: …").
                _ if shell_broken(&why) => Ran::Broken(why, stdout),
                _ => Ran::Failed(why, stdout),
            }
        }
    }
}

/// The human tries a Starlark script step before saving: on the workflow's latest run (its folder,
/// its last result), whether it went, and what it printed (or why not).
pub async fn try_star_script(cwd: &str, dir: &str, result: &str, code: &str) -> (bool, String) {
    match run_script(cwd, dir, &Script::Star { code: code.to_string() }, &Default::default(), result, 1).await {
        Ran::Ok(out) => (true, out),
        Ran::End(why, _) => (true, format!("end: {why}")),
        Ran::Failed(why, _) => (false, why),
        Ran::Broken(why, _) => (false, format!("✗ {why}")),
    }
}

/// The small model criteria in words are judged on.
const JUDGE_MODEL: &str = "haiku";

/// Where a step's output is: `./x` the project's (from its folder, as checks take paths), any
/// other name in the run's folder.
pub fn out_path(dir: &str, o: &str) -> String {
    match o.strip_prefix("./") {
        Some(p) => p.to_string(),
        None => format!("{dir}/{o}"),
    }
}

/// The shell itself couldn't read a command (bad syntax), in whatever language it says so.
fn shell_broken(why: &str) -> bool {
    why.to_lowercase().contains("syntax error") || why.contains("語法錯誤") || why.contains("sh: -c:") || why.contains("sh: 1: Syntax")
}

/// A failed check that says the command itself is wrong (not found, not runnable, bad shell
/// syntax), not what was made: no use sending the agent back to fix its work.
fn check_broken(why: &str) -> bool {
    why.contains("exit status: 127") || why.contains("exit status: 126") || why.contains("didn't start") || shell_broken(why) || why.starts_with("The rule is wrong") || why.starts_with("The judge is wrong")
}

/// The human tries a check command before saving: run once in the project's folder (a minute at
/// most), whether it passed, and the end of what it printed.
pub async fn try_check(cwd: &str, cmd: &str) -> (bool, String) {
    let mut c = tokio::process::Command::new("sh");
    c.arg("-c").arg(cmd).current_dir(cwd).kill_on_drop(true).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    #[cfg(unix)]
    c.process_group(0);
    let child = match c.spawn() {
        Ok(ch) => ch,
        Err(e) => return (false, format!("didn't start: {e}")),
    };
    let pid = child.id();
    match tokio::time::timeout(std::time::Duration::from_secs(60), child.wait_with_output()).await {
        Err(_) => {
            #[cfg(unix)]
            if let Some(pid) = pid {
                let _ = std::process::Command::new("kill").arg("-KILL").arg(format!("-{pid}")).status();
            }
            (false, "took longer than 60 s".into())
        }
        Ok(Err(e)) => (false, format!("didn't start: {e}")),
        Ok(Ok(out)) => {
            let all = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
            let tail: Vec<&str> = all.lines().rev().take(20).collect::<Vec<_>>().into_iter().rev().collect();
            (out.status.success(), format!("({})\n{}", out.status, tail.join("\n")).trim().to_string())
        }
    }
}

/// A run's own folder, for the files its steps make.
pub fn run_dir(cwd: &str, plan: &str) -> std::path::PathBuf {
    std::path::Path::new(cwd).join(".recursion").join("runs").join(plan)
}

fn done_count(l: &Plan) -> usize {
    l.items.iter().filter(|t| through(t)).count()
}

/// Who gets which task of a running plan now (taking those tasks for them), and the lines to show.
#[cfg(test)]
fn hand_out(l: &mut Plan, members: &[Member], roles: &[crate::roles::Role], busy: &mut Vec<String>, health: &dyn Fn(&Member) -> (Option<String>, f64, f64)) -> (Vec<Wake>, Vec<(Option<String>, String)>, Vec<String>) {
    hand_out_to(l, members, roles, busy, health, None)
}

#[cfg(test)]
pub(super) fn hand_out_for_test(l: &mut Plan, members: &[Member], pool: &mut Pool) -> (Vec<Wake>, Vec<(Option<String>, String)>, Vec<String>) {
    let healthy = |_: &Member| (None, 0.0, 0.0);
    hand_out_to(l, members, &[], &mut vec![], &healthy, Some(pool))
}

/// As `hand_out`; a workflow run's steps (given its pool) go to agents of its own, added as they
/// are needed (up to the pool's room) and fit to the step: its role's, its model's, or plain ones.
fn hand_out_to(l: &mut Plan, members: &[Member], roles: &[crate::roles::Role], busy: &mut Vec<String>, health: &dyn Fn(&Member) -> (Option<String>, f64, f64), mut pool: Option<&mut Pool>) -> (Vec<Wake>, Vec<(Option<String>, String)>, Vec<String>) {
    let (mut wakes, mut lines, mut scripts) = (vec![], vec![], vec![]);
    if l.from.is_none() && !pool.as_ref().is_some_and(|p| p.project) {
        pool = None;
    }
    let project = pool.as_ref().is_some_and(|p| p.project);
    let Some(mut auto) = l.auto.clone() else { return (wakes, lines, scripts) };
    // Said once: a reason said at the last look stays quiet, even with two tasks each waiting
    // for its own (which, one after the other, said both again at every look).
    let before_said = std::mem::take(&mut auto.said);
    let say = |auto: &mut Auto, lines: &mut Vec<(Option<String>, String)>, task: Option<String>, why: String| {
        if auto.why != why && !before_said.contains(&why) {
            lines.push((task, why.clone()));
        }
        auto.why = why.clone();
        auto.said.push(why);
    };
    let done = done_count(l);
    if done > auto.done_seen {
        (auto.done_seen, auto.idle_wakes) = (done, 0);
    }
    let lb = labels(&l.items);
    let st = steps(&l.items);
    if l.items.iter().all(|t| through(t) || t.archived) {
        // Ended by a branch: the line about it was said then.
        if l.ended.is_none() {
            lines.push((None, tr!("auto.done", plan = l.name)));
        }
        l.auto = None;
        return (wakes, lines, scripts);
    }
    if let Some(f) = stopper(&l.items) {
        say(&mut auto, &mut lines, Some(lb[f].clone()), tr!("auto.stopped", plan = l.name, task = format!("{}「{}」", lb[f], l.items[f].text)));
        l.auto = Some(auto);
        return (wakes, lines, scripts);
    }
    let open = open_step(&l.items, &st);
    // What may start: the open step's tasks, and earlier ones nobody waits for that never started.
    let mut ready: Vec<usize> = st.iter().take(open + 1).flatten().copied().filter(|&i| l.items[i].state == TaskState::Todo && !l.items[i].archived).collect();
    // Project mode: reviews and checks first, then the rest in order.
    if pool.as_ref().is_some_and(|p| p.project) {
        ready.sort_by_key(|&i| !(l.items[i].rel == Rel::Other || l.items[i].script.is_some()));
    }
    // A run's own agents; any other plan's, the chat's (those added for runs are theirs only).
    let agents: Vec<&Member> = match &pool {
        Some(_) => members.iter().filter(|m| m.temp_run.as_deref() == Some(l.id.as_str())).collect(),
        None => members.iter().filter(|m| m.temp_run.is_none()).collect(),
    };
    // Rounds of waking that got no task done: a step of many tasks woken at once is one round.
    // Only once nobody is still on one. A workflow run never stops for this: what nobody can take
    // now waits for whoever is free next, and a task given out again and again without getting
    // done waits for the human by itself (below) while the rest goes on.
    let working = l.items.iter().any(|t| matches!(t.state, TaskState::Doing | TaskState::Waiting));
    if pool.is_none() && !ready.is_empty() && auto.idle_wakes >= IDLE_WAKES && !working {
        auto.paused = true;
        auto.paused_by.clear();
        say(&mut auto, &mut lines, None, tr!("auto.stalled", plan = l.name, n = IDLE_WAKES));
        l.auto = Some(auto);
        return (wakes, lines, scripts);
    }
    for i in ready {
        // What a task waited for at the last look is said again below if it still holds (the files of
        // one since done, a full room since freed: no longer).
        if project && l.items[i].state == TaskState::Todo {
            l.items[i].queue.clear();
        }
        // A run's task handed out this often that came back undone: it waits for the human.
        if pool.is_some() && l.items[i].script.is_none() && l.items[i].attempts >= IDLE_WAKES {
            let t = &mut l.items[i];
            t.state = TaskState::Waiting;
            t.wait = tr!("auto.wait.tries", n = t.attempts);
            event(t, "auto", "waiting", None);
            lines.push((Some(lb[i].clone()), tr!("auto.gaveUp", plan = l.name, task = format!("{}「{}」", lb[i], l.items[i].text), n = IDLE_WAKES)));
            continue;
        }
        // A script step: Recursion runs it (dispatch), nobody is woken.
        if l.items[i].script.is_some() {
            let t = &mut l.items[i];
            t.state = TaskState::Doing;
            t.attempts += 1;
            event(t, "auto", "script", None);
            scripts.push(t.id.clone());
            continue;
        }
        let task = format!("{}「{}」", lb[i], fill_vars(&l.items[i].text, &l.vars));
        // Who did the step it is tied to (the one before, or the one it names): every one of its
        // tasks' members.
        let at = st.iter().position(|s| s.contains(&i)).unwrap_or(0);
        let tied = l.items[i].rel_to.filter(|&n| n < at).or(at.checked_sub(1));
        let before: Vec<String> = tied.map(|p| st[p].iter().filter_map(|&j| l.items[j].done_by.clone().or(l.items[j].worker.clone())).filter(|w| w != "you" && w != "auto").collect()).unwrap_or_default();
        // A role's step: those holding it, the role's way of picking among them.
        let role = match &l.items[i].assign {
            Assign::Role(id) => match roles.iter().find(|r| &r.id == id) {
                Some(r) => Some(r),
                None => {
                    say(&mut auto, &mut lines, Some(task.clone()), tr!("auto.nobody", plan = l.name, task = task, why = tr!("auto.skip.noRole", role = id)));
                    continue;
                }
            },
            _ => None,
        };
        // What an agent added for this step runs on: the step's pick, its role's, else the summary's.
        let want: String = match &l.items[i].assign {
            Assign::Agent(p) => p.clone(),
            _ => role.map(|r| match (r.prefer.as_str(), r.model.as_str()) {
                (_, m) if m.starts_with("codex:") => m.to_string(),
                ("codex", m) => format!("codex:{m}"),
                (_, m) => m.to_string(),
            }).unwrap_or_default(),
        };
        let mut cands: Vec<&Member> = match &l.items[i].assign {
            // Named: that one, a run's or not (a debate's debaters). In a plain plan, one who
            // left the chat leaves the task to anyone.
            Assign::Member(id) if l.from.is_none() && !members.iter().any(|m| &m.id == id) => agents.clone(),
            Assign::Member(id) => members.iter().filter(|m| &m.id == id).collect(),
            Assign::Role(id) => agents.iter().filter(|m| m.roles.contains(id)).copied().collect(),
            // A run's: a plain agent on the model it asks for (anyone: the usual one).
            // Project mode: only the worker added for this very task.
            Assign::Agent(_) | Assign::Anyone if project => agents.iter().filter(|m| m.temp_task.as_deref() == Some(l.items[i].id.as_str())).copied().collect(),
            Assign::Agent(p) if pool.is_some() => agents.iter().filter(|m| m.roles.is_empty() && fits_pick(m, p)).copied().collect(),
            Assign::Anyone if pool.is_some() => agents.iter().filter(|m| m.roles.is_empty() && fits_pick(m, "")).copied().collect(),
            Assign::Anyone | Assign::Agent(_) => agents.clone(),
        };
        if project {
            let p = pool.as_deref().unwrap();
            // Another task's files (this one may be among them: on its way, or waiting on the human).
            if let Some((_, who)) = p.running.iter().find(|(t, who)| *who != task && super::project::touches_overlap(t, &l.items[i].touches)) {
                l.items[i].queue = tr!("project.q.touches", other = who.clone());
                say(&mut auto, &mut lines, Some(task.clone()), tr!("project.wait.touches", task = task, other = who.clone()));
                continue;
            }
        }
        if let (Some(r), true, None) = (role, cands.is_empty(), &pool) {
            say(&mut auto, &mut lines, Some(task.clone()), tr!("auto.nobody", plan = l.name, task = task, why = tr!("auto.skip.noHolder", role = r.name)));
            continue;
        }
        let mut skipped: Vec<String> = vec![];
        if l.items[i].rel == Rel::Other {
            for m in cands.iter().filter(|m| before.contains(&m.id)) {
                skipped.push(tr!("auto.skip.other", alias = m.alias));
            }
            cands.retain(|m| !before.contains(&m.id));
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
        match role.map(|r| r.pick) {
            Some(crate::roles::Pick::Order) => {}
            Some(crate::roles::Pick::Context) => fit.sort_by(|a, b| a.2.total_cmp(&b.2).then(a.1.total_cmp(&b.1))),
            _ => fit.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.2.total_cmp(&b.2))),
        }
        if let Some(kind) = role.map(|r| r.prefer.as_str()).filter(|k| !k.is_empty()) {
            fit.sort_by_key(|(m, _, _)| serde_json::to_value(m.kind).ok().and_then(|v| v.as_str().map(|s| s != kind)).unwrap_or(true));
        }
        if l.items[i].rel == Rel::Same {
            if let Some(p) = fit.iter().position(|(m, _, _)| before.contains(&m.id)) {
                let m = fit.remove(p);
                fit.insert(0, m);
            }
        }
        let Some((m, _, _)) = fit.first() else {
            // A run's step nobody of its own fits: one is added for it, while there is room.
            if let Some(p) = pool.as_deref_mut().filter(|_| !matches!(l.items[i].assign, Assign::Member(_))) {
                let role_id = role.map(|r| r.id.clone());
                // One already on its way for a step like it: it takes this when it is there.
                let like = |x: &(String, Option<String>)| x.0 == want && x.1 == role_id;
                if !p.project && (p.adds.iter().any(|a| like(&(a.pick.clone(), a.role.clone()))) || p.coming.iter().any(like)) {
                    continue;
                }
                let want = match (p.ok)(&want) {
                    None => want.clone(),
                    Some(why) => {
                        // A swarm's task waits for no one when a worker of its kind can't start (its
                        // quota low, no account): one of the other kind takes it, its card says so.
                        let other = if pick_parts(&want).0 == crate::workspace::AgentKind::Codex { "sonnet" } else { "codex:" };
                        if !p.project || (p.ok)(other).is_some() {
                            if p.project {
                                l.items[i].queue = why.clone();
                            }
                            say(&mut auto, &mut lines, Some(task.clone()), tr!("auto.nobody", plan = l.name, task = task, why = why));
                            continue;
                        }
                        let text = tr!("project.otherKind", kind = model_words(other), why = why);
                        l.items[i].assign = Assign::Agent(other.into());
                        l.items[i].say("auto", "note", text.clone());
                        lines.push((Some(task.clone()), format!("⚙ {task} {text}")));
                        other.to_string()
                    }
                };
                if p.room == 0 {
                    if let Some(w) = p.full_why.as_ref().filter(|_| p.project) {
                        l.items[i].queue = tr!("project.q.full", why = w.clone());
                    }
                    let why = match &p.full_why {
                        Some(w) => tr!("project.full", task = task, why = w.clone()),
                        None => tr!("auto.full", plan = l.name, task = task),
                    };
                    say(&mut auto, &mut lines, Some(task.clone()), why);
                    continue;
                }
                p.room -= 1;
                if p.project {
                    p.running.push((l.items[i].touches.clone(), task.clone()));
                }
                p.adds.push(Add { task: task.clone(), task_id: p.project.then(|| l.items[i].id.clone()), pick: want.clone(), role: role_id });
                auto.why.clear();
                continue;
            }
            let why = if skipped.is_empty() { tr!("auto.skip.none") } else { skipped.join("；") };
            say(&mut auto, &mut lines, Some(task.clone()), tr!("auto.nobody", plan = l.name, task = task, why = why));
            continue;
        };
        let preferred = l.items[i].rel == Rel::Same && before.contains(&m.id);
        if !skipped.is_empty() && !preferred {
            lines.push((Some(task.clone()), tr!("auto.skipped", plan = l.name, task = task, why = skipped.join("；"))));
        }
        let mut brief = brief(l, i, &lb, &st, role);
        if project {
            brief.push_str(&project_brief(&l.items[i], m.id == l.items[i].assign_member().unwrap_or_default()));
            if let Some(p) = pool.as_deref_mut() {
                p.running.push((l.items[i].touches.clone(), task.clone()));
            }
            let (alias, ver) = (m.alias.clone(), l.items[i].ver.max(1));
            l.items[i].say("auto", "dispatch", tr!("project.dispatched", alias = alias, ver = ver));
        }
        let t = &mut l.items[i];
        t.state = TaskState::Doing;
        t.queue.clear();
        t.worker = Some(m.id.clone());
        t.attempts += 1;
        // Taken for it: the log says who has it (the run says Recursion handed it out).
        event(t, &m.id, "claim", None);
        busy.push(m.id.clone());
        // One of the run's own, idle until now, is working now: it takes room like one added.
        if let Some(p) = pool.as_deref_mut().filter(|_| m.temp_run.as_deref() == Some(l.id.as_str())) {
            p.room = p.room.saturating_sub(1);
        }
        auto.why.clear();
        wakes.push(Wake { member: m.id.clone(), task: task.clone(), brief });
    }
    if !wakes.is_empty() {
        auto.idle_wakes += 1;
    }
    l.auto = Some(auto);
    (wakes, lines, scripts)
}

/// A run's agents that should leave now: idle, holding no task, and their run over or gone, or
/// stopped (paused by the human, or at a failed step over to them); new ones join when it goes on.
/// A debate's stay while it is stopped: its steps are theirs by name. The one rule for both the
/// sweep that finds chats to look at and the look itself.
/// A task its agent said is done, whose checks are to run or running (`task_done` logs `check`,
/// `run_checks` then `checking`); the outcome logs `done`, `check_failed`, … after them.
pub(super) fn being_checked(t: &crate::workspace::Task) -> bool {
    t.state == TaskState::Doing && t.log.last().is_some_and(|e| e.what == "check" || e.what == "checking")
}

pub(super) fn leavers(ws: &crate::workspace::Workspace) -> Vec<String> {
    let holding: Vec<&str> = ws.todo_lists.iter().flat_map(|l| &l.items).filter(|t| matches!(t.state, TaskState::Doing | TaskState::Waiting | TaskState::Review)).filter_map(|t| t.worker.as_deref()).collect();
    ws.members
        .iter()
        .filter(|m| m.status == MemberStatus::Idle && !holding.contains(&m.id.as_str()))
        .filter(|m| {
            // A project's worker: its one task is through, gone, or went to another (one still
            // waiting to be handed to it keeps it: it was added for that).
            if let Some(task) = &m.temp_task {
                return match ws.todo_lists.iter().flat_map(|l| &l.items).find(|t| &t.id == task) {
                    None => true,
                    Some(t) => matches!(t.state, TaskState::Done | TaskState::Failed) || t.archived || t.worker.as_deref().is_some_and(|w| w != m.id),
                };
            }
            m.temp_run.as_ref().is_some_and(|p| match ws.todo_lists.iter().find(|l| &l.id == p) {
                None => true,
                Some(l) => match &l.auto {
                    None => true,
                    Some(a) => l.from.as_ref().is_none_or(|f| f.debate.is_none()) && (a.paused || super::plans::stopper(&l.items).is_some()),
                },
            })
        })
        .map(|m| m.id.clone())
        .collect()
}

/// Agents on their way for this plan (project mode counts them against its room).
fn coming_len(plan: &str) -> usize {
    adding(plan).len()
}

/// What a project's worker is told besides the card: its acceptance, what not to do, the paths,
/// and how project mode goes (it asks on the channel, hands in to be reviewed).
fn project_brief(t: &crate::workspace::Task, own: bool) -> String {
    let mut out = String::new();
    if !t.accept.is_empty() {
        out.push_str(&format!("\nAccepted when: {}", t.accept));
    }
    if !t.forbid.is_empty() {
        out.push_str(&format!("\nMust not: {}", t.forbid));
    }
    if !t.touches.is_empty() {
        out.push_str(&format!("\nIt changes only: {}", t.touches.join(", ")));
    }
    if t.ver > 0 {
        out.push_str(&format!("\nCard version {}.", t.ver));
    }
    if own {
        out.push_str("\n\nYou set this task for yourself: do it, then task_done.");
    } else {
        out.push_str("\n\nYou are a worker of this chat's swarm, here for this one task only: its leader (the project agent) laid it out, and only it changes the card. Ask it on the task's channel when something is unclear (channel_post with question: true); you are woken with the answer. When it is finished and checked against the acceptance, hand it in with task_done (what you made, where, how you checked it): the project agent reviews it, and may send it back saying what is missing. Don't talk to the human; they read the channel.");
    }
    out
}

/// What a woken member is told: the task (taken for it), its card, what came of the step before.
fn brief(l: &Plan, i: usize, lb: &[String], st: &[Vec<usize>], role: Option<&crate::roles::Role>) -> String {
    let t = &l.items[i];
    let mut out = format!(
        "Plan #{} \"{}\" runs by itself, and Recursion took task {} \"{}\" for you: it is yours now (in the task tools: plan \"#{}\", task \"{}\").",
        l.num, l.name, lb[i], fill_vars(&t.text, &l.vars), l.num, lb[i]
    );
    if let Some(r) = role {
        out.push_str(&format!("\n{}", crate::roles::brief(r)));
    }
    for (name, v) in [("Goal", &t.goal), ("How", &t.note), ("References", &t.refs)] {
        if !v.trim().is_empty() {
            out.push_str(&format!("\n{name}:\n{}", fill_vars(v.trim(), &l.vars)));
        }
    }
    if !l.vars.is_empty() {
        out.push_str(&format!("\nThis run's variables: {}", l.vars.iter().map(|(k, v)| format!("{k} = {v}")).collect::<Vec<_>>().join(", ")));
    }
    // A step that may send the run back: how, and how many times are left.
    if let Some(to) = t.back_to {
        let max = t.back_max.unwrap_or(crate::workflows::BACK_MAX);
        out.push_str(&format!("\nIf what came before isn't good enough, task_done with back: true and say why in result: steps {}–{} are done again, told why ({} of {max} times used).", to + 1, st.iter().position(|s| s.contains(&i)).unwrap_or(0) + 1, t.backs));
    }
    // The outcomes it may finish with, besides finishing as usual: where each takes the run.
    let outcomes: Vec<String> = t
        .branches
        .iter()
        .enumerate()
        .filter_map(|(k, b)| match (&b.when, &b.to) {
            // Used up: still the one to pick when it holds; the human decides then, not the agent.
            (Cond::Outcome { name }, crate::workflows::Goto::Step { .. }) if t.hits.get(k).copied().unwrap_or(0) >= b.max.unwrap_or(crate::workflows::BACK_MAX) => Some(format!("\"{name}\" (it went back as often as it may: pick it anyway when it holds, and the human decides; don't task_fail for it)")),
            (Cond::Outcome { name }, crate::workflows::Goto::Step { .. }) => Some(format!("\"{name}\" ({}, {} of {} times used)", crate::workflows::branch_words(b).split_once(": ").map(|x| x.1).unwrap_or(""), t.hits.get(k).copied().unwrap_or(0), b.max.unwrap_or(crate::workflows::BACK_MAX))),
            (Cond::Outcome { name }, _) => Some(format!("\"{name}\" ({})", crate::workflows::branch_words(b).split_once(": ").map(|x| x.1).unwrap_or(""))),
            _ => None,
        })
        .collect();
    // Goal and How are written freely, and may say what passes: how the step is judged is its
    // branches' to say, told so in so many words (what its words say feeds the agent's pick).
    if !outcomes.is_empty() {
        out.push_str("\nHow this step is judged: by the outcomes below, and only by them. Goal and How say what to do; where they also say what passes or fails, take that as what to weigh when you pick an outcome, not as a reason to task_fail. If they and the outcomes disagree, the outcomes decide.");
    } else if t.branches.iter().any(|b| matches!(b.when, Cond::Rule { .. })) {
        out.push_str("\nHow this step is judged: by rules Recursion runs on what you make, not by you. Do the work and say plainly what came of it; where Goal or How say what passes, don't decide it yourself and don't task_fail for it.");
    }
    if let (false, Some(b)) = (outcomes.is_empty(), t.branches.iter().find(|b| b.when == Cond::Else)) {
        out.push_str(&format!("\nIf none of the outcomes below holds, finish it as usual (no `outcome`): {}.", crate::workflows::branch_words(b).split_once(": ").map(|x| x.1).unwrap_or("")));
    }
    if !outcomes.is_empty() {
        out.push_str(&format!("\nBesides finishing it as usual, you may finish it with one of these outcomes (task_done with `outcome`, saying why in result): {}. Pick one only when it holds. A judgment is an outcome, not a failure: task_fail only when you can't do the task.", outcomes.join("; ")));
    }
    if t.branches.iter().any(|b| b.when == Cond::Failed) {
        out.push_str("\nIf it can't be done, task_fail saying why: this run has a way on for that.");
    }
    // Its run's folder: where what it makes goes; what it is to make there (checked).
    if let Some(dir) = l.from.as_ref().map(|f| f.dir.as_str()).filter(|d| !d.is_empty()) {
        out.push_str(&format!("\nThis run's folder (put files you make for it here): {dir}"));
        if !t.outputs.is_empty() {
            out.push_str(&format!("\nMake these (checked when you say it's done): {}", t.outputs.iter().map(|o| out_path(dir, o)).collect::<Vec<_>>().join(", ")));
        }
    }
    // This step's data sources (Knowledge items), by name, for knowledge_read.
    if !t.knowledge.is_empty() {
        let all = crate::knowledge::items();
        let named: Vec<String> = t.knowledge.iter().filter_map(|id| all.iter().find(|i| &i.id == id).map(|i| format!("\"{}\" (id {id})", i.name))).collect();
        if !named.is_empty() {
            out.push_str(&format!("\nKnowledge to use for it (read with knowledge_read): {}", named.join(", ")));
        }
    }
    let at = st.iter().position(|s| s.contains(&i)).unwrap_or(0);
    // A debate's: every round so far, not only the last (a speaker answers the whole debate).
    if l.from.as_ref().is_some_and(|f| f.debate.is_some()) && at > 1 {
        for &j in st[..at - 1].iter().flatten().filter(|&&j| !l.items[j].result.trim().is_empty()) {
            out.push_str(&format!("\nWhat came of {} \"{}\": {}", lb[j], fill_vars(&l.items[j].text, &l.vars), l.items[j].result.trim()));
        }
    }
    if let Some(prev) = at.checked_sub(1).map(|p| &st[p]) {
        for &j in prev.iter().filter(|&&j| !l.items[j].result.trim().is_empty()) {
            out.push_str(&format!("\nWhat came of {} \"{}\": {}", lb[j], l.items[j].text, l.items[j].result.trim()));
        }
        // And the files the step before made: its declared outputs and what its agents listed.
        let dir = l.from.as_ref().map(|f| f.dir.clone()).unwrap_or_default();
        let files: Vec<String> = prev.iter().flat_map(|&j| l.items[j].outputs.iter().map(|o| out_path(&dir, o)).chain(l.items[j].files.iter().cloned())).fold(vec![], |mut v, f| (if !v.contains(&f) { v.push(f) }, v).1);
        if !files.is_empty() {
            out.push_str(&format!("\nFiles from the step before: {}", files.join(", ")));
        }
    }
    if t.attempts > 0 {
        out.push_str(&format!("\nThis is attempt {} at it.", t.attempts + 1));
        if !t.error.is_empty() {
            out.push_str(&format!(" Last time: {}", t.error));
        }
    }
    // Its agents start knowing nothing of any chat: those it may read, if its workflow says.
    if l.from.as_ref().is_some_and(|f| !f.sources.is_none()) {
        out.push_str("\nThis run may read other chats for background: chat_read with chats=true lists them; with chat=<id> it reads one (recaps=true: its recaps' summaries).");
    }
    out.push_str("\nWhen it's finished, task_done with what came of it (what you made or decided, and why, so whoever comes next can go on); if you can't do it, task_fail saying why; if someone else should, task_release.");
    if l.kind == PlanKind::Workflow && t.detach {
        out.push_str(" Nobody waits for it: the next step goes on meanwhile.");
    }
    out
}

/// A debate's steps, made when it starts: the moderator opens it; every debater speaks in each
/// round (all at once, each seeing every round before); the moderator writes the options down;
/// the debaters vote (a poll Recursion holds); the moderator writes the record.
pub fn debate_steps(d: &DebateRun, names: &[(String, String)]) -> Vec<Vec<crate::workflows::Spec>> {
    use crate::workflows::Spec;
    let at = |id: &str| format!("@{}", names.iter().find(|(m, _)| m == id).map(|(_, a)| a.as_str()).unwrap_or("agent"));
    let debaters = d.debaters.iter().map(|x| at(x)).collect::<Vec<_>>().join("、");
    let rounds = d.rounds.max(1);
    let to = |id: &str| Assign::Member(id.to_string());
    let mut steps = vec![vec![Spec { text: tr!("debate.open", topic = d.topic), how: tr!("debate.openHow", debaters = debaters, rounds = rounds), assign: to(&d.moderator), ..Default::default() }]];
    for r in 1..=rounds {
        let stage = if r == 1 { "opening" } else if r == rounds { "closing" } else { "rebuttal" };
        let how = format!("{}\n{}", tr!(&format!("debate.how.{stage}")), tr!("debate.how.rules"));
        steps.push(d.debaters.iter().map(|x| Spec { text: tr!("debate.round", n = r, of = rounds, stage = tr!(&format!("debate.stage.{stage}")), topic = d.topic), how: how.clone(), assign: to(x), ..Default::default() }).collect());
    }
    steps.push(vec![Spec { text: tr!("debate.options", topic = d.topic), how: tr!("debate.optionsHow", file = DEBATE_OPTIONS), outputs: vec![DEBATE_OPTIONS.into()], assign: to(&d.moderator), ..Default::default() }]);
    steps.push(vec![Spec { text: tr!("debate.vote"), script: Some(Script::Vote { question: d.topic.clone(), voters: d.debaters.clone(), file: DEBATE_OPTIONS.into() }), var: "vote".into(), ..Default::default() }]);
    steps.push(vec![Spec { text: tr!("debate.record", topic = d.topic), how: tr!("debate.recordHow", topic = d.topic), assign: to(&d.moderator), ..Default::default() }]);
    steps
}

/// Where a debate's moderator writes the options to vote on, in its run's folder.
pub const DEBATE_OPTIONS: &str = "options.txt";

/// The options in what a moderator wrote: a line each, numbering and bullets dropped, no repeats.
fn vote_options(s: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for line in s.lines() {
        let mut o = line.trim().trim_start_matches(['-', '*', '•']).trim();
        // "1." "1)" "A." "A)" "A、" in front.
        if let Some((head, rest)) = o.split_once(['.', ')', '、', '）']) {
            if (head.len() <= 2 && head.chars().all(|c| c.is_ascii_digit())) || (head.len() == 1 && head.chars().all(|c| c.is_ascii_uppercase())) {
                o = rest.trim();
            }
        }
        if !o.is_empty() && !out.iter().any(|x| x == o) {
            out.push(o.to_string());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_debate_is_rounds_of_every_debater_then_options_a_vote_and_a_record() {
        let d = DebateRun { topic: "Keys in a file?".into(), debaters: vec!["a".into(), "b".into(), "c".into()], moderator: "m".into(), rounds: 3, temp: false, picks: vec![], mod_pick: None };
        let names: Vec<(String, String)> = [("a", "claude"), ("b", "codex"), ("c", "gemini"), ("m", "master")].iter().map(|(i, n)| (i.to_string(), n.to_string())).collect();
        let st = debate_steps(&d, &names);
        assert_eq!(st.iter().map(|s| s.len()).collect::<Vec<_>>(), [1, 3, 3, 3, 1, 1, 1], "open, three rounds of three, options, vote, record");
        assert!(st[1..4].iter().all(|s| s.iter().map(|t| t.assign.clone()).collect::<Vec<_>>() == ["a", "b", "c"].map(|x| Assign::Member(x.into()))));
        for k in [0, 4, 6] {
            assert_eq!(st[k][0].assign, Assign::Member("m".into()), "the moderator opens, writes the options and the record");
        }
        assert!(st[0][0].how.contains("@claude、@codex、@gemini"), "{}", st[0][0].how);
        assert_eq!(st[4][0].outputs, [DEBATE_OPTIONS]);
        match &st[5][0].script {
            Some(Script::Vote { voters, file, .. }) => assert_eq!((voters.as_slice(), file.as_str()), (d.debaters.as_slice(), DEBATE_OPTIONS), "only the debaters vote"),
            s => panic!("the vote is a poll Recursion holds: {s:?}"),
        }
        let one = debate_steps(&DebateRun { rounds: 1, ..d.clone() }, &names);
        assert_eq!(one.len(), 5);
    }

    #[test]
    fn vote_options_come_a_line_each_without_numbers_or_repeats() {
        assert_eq!(vote_options("- 改存檔案\n2. 維持鑰匙圈\nB) 先不動\n\n改存檔案\n暫不決定\n"), ["改存檔案", "維持鑰匙圈", "先不動", "暫不決定"]);
        assert_eq!(vote_options("Version 2.0 first\nA、Ship it"), ["Version 2.0 first", "Ship it"]);
    }
    use crate::workspace::Task;

    fn member(id: &str) -> Member {
        serde_json::from_value(serde_json::json!({ "id": id, "kind": "claude", "alias": id })).unwrap()
    }
    fn task(id: &str, group: u64, state: TaskState) -> Task {
        Task { id: id.into(), num: 0, text: id.into(), group, detach: false, goal: String::new(), note: String::new(), refs: String::new(), knowledge: vec![], outputs: vec![], files: vec![], spent: None, back_to: None, back_max: None, backs: 0, rounds: vec![], script: None, var: String::new(), file: String::new(), branches: vec![], hits: vec![], skipped: String::new(), queue: String::new(), result: String::new(), error: String::new(), ignored: None, log: vec![], state, worker: None, by: "you".into(), done_by: None, archived: false, created: 0, assign: Assign::Anyone, rel: Rel::Any, rel_to: None, attempts: 0, retries: None, wait: String::new(), checks: vec![], gate: false, timeout_m: None, ver: 0, result_ver: None, accept: String::new(), forbid: String::new(), touches: vec![], ask: None, channel: vec![], worktree: None }
    }
    fn plan(items: Vec<Task>) -> Plan {
        Plan { id: "p".into(), num: 1, name: "flow".into(), items, next_item: 0, kind: PlanKind::Workflow, next_group: 1, v: 1, created: 0, auto: Some(Auto::default()), from: None, vars: Default::default(), ended: None, lead: None }
    }
    fn healthy(_: &Member) -> (Option<String>, f64, f64) {
        (None, 0.1, 0.1)
    }

    #[test]
    fn the_open_step_is_handed_out_to_whoever_is_free() {
        let mut l = plan(vec![task("a", 1, TaskState::Todo), task("b", 1, TaskState::Todo), task("c", 0, TaskState::Todo)]);
        let members = [member("m1"), member("m2")];
        let (wakes, _, _) = hand_out(&mut l, &members, &[], &mut vec![], &healthy);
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
        let (wakes, _, _) = hand_out(&mut l, &members, &[], &mut vec![], &healthy);
        assert_eq!(wakes[0].member, "m2");

        let mut done = task("a", 0, TaskState::Done);
        done.done_by = Some("m2".into());
        let mut next = task("b", 0, TaskState::Todo);
        next.rel = Rel::Same;
        let mut l = plan(vec![done, next]);
        let (wakes, _, _) = hand_out(&mut l, &members, &[], &mut vec![], &healthy);
        assert_eq!(wakes[0].member, "m2");
    }

    fn run_plan(items: Vec<Task>) -> Plan {
        let mut l = plan(items);
        l.from = Some(PlanFrom { workflow: "w".into(), version: 1, card: None, how: String::new(), dir: "/p/.recursion/runs/p".into(), debate: None, max_agents: None, sources: Default::default(), mode: None, accounts: Default::default() });
        l
    }
    fn ours(id: &str, model: Option<&str>) -> Member {
        let mut m = member(id);
        m.temp_run = Some("p".into());
        m.model = model.map(str::to_string);
        m
    }

    #[test]
    fn a_runs_steps_go_to_agents_added_for_it_never_the_chats_own() {
        let ok = |_: &str| None;
        // Two steps alongside, nobody of its own yet: two are added (the chat's own agent isn't used).
        let mut a = task("a", 1, TaskState::Todo);
        a.assign = Assign::Agent("opus".into());
        let mut l = run_plan(vec![a, task("b", 1, TaskState::Todo)]);
        let mut pool = Pool { room: 3, project: false, running: vec![], full_why: None, coming: vec![], ok: &ok, adds: vec![] };
        let (wakes, _, _) = hand_out_to(&mut l, &[member("chat1")], &[], &mut vec![], &healthy, Some(&mut pool));
        assert!(wakes.is_empty());
        assert_eq!(pool.adds.iter().map(|x| x.pick.as_str()).collect::<Vec<_>>(), ["opus", ""]);
        assert_eq!(pool.room, 1);

        // Once they are there, each goes to the one that fits: the model asked for, a plain one.
        let members = [member("chat1"), ours("r1", Some("opus")), ours("r2", Some("sonnet"))];
        let mut pool = Pool { room: 1, project: false, running: vec![], full_why: None, coming: vec![], ok: &ok, adds: vec![] };
        let (wakes, _, _) = hand_out_to(&mut l, &members, &[], &mut vec![], &healthy, Some(&mut pool));
        let mut got: Vec<(String, String)> = wakes.iter().map(|w| (w.task.clone(), w.member.clone())).collect();
        got.sort();
        assert_eq!(got.iter().map(|x| x.1.as_str()).collect::<Vec<_>>(), ["r1", "r2"]);
        assert!(pool.adds.is_empty());
    }

    #[test]
    fn a_runs_idle_agents_taking_tasks_use_up_its_room() {
        // Limit 2, its two agents idle (between steps): they take two of the four tasks, and no
        // more are added for the other two; three would work at once.
        let ok = |_: &str| None;
        let mut l = run_plan((0..4).map(|n| task(&format!("t{n}"), 1, TaskState::Todo)).collect());
        let mut pool = Pool { room: 2, project: false, running: vec![], full_why: None, coming: vec![], ok: &ok, adds: vec![] };
        let (wakes, _, _) = hand_out_to(&mut l, &[ours("r1", Some("sonnet")), ours("r2", Some("sonnet"))], &[], &mut vec![], &healthy, Some(&mut pool));
        assert_eq!(wakes.len(), 2);
        assert!(pool.adds.is_empty(), "no more are added: {:?}", pool.adds);
        assert_eq!(pool.room, 0);
    }

    #[test]
    fn two_tasks_waiting_for_room_are_said_once_not_at_every_look() {
        let ok = |_: &str| None;
        let mut l = run_plan(vec![task("a", 1, TaskState::Todo), task("b", 1, TaskState::Todo)]);
        let mut pool = Pool { room: 0, project: false, running: vec![], full_why: None, coming: vec![], ok: &ok, adds: vec![] };
        let (_, lines, _) = hand_out_to(&mut l, &[], &[], &mut vec![], &healthy, Some(&mut pool));
        assert_eq!(lines.len(), 2, "each said once: {lines:?}");
        for _ in 0..3 {
            let mut pool = Pool { room: 0, project: false, running: vec![], full_why: None, coming: vec![], ok: &ok, adds: vec![] };
            let (_, lines, _) = hand_out_to(&mut l, &[], &[], &mut vec![], &healthy, Some(&mut pool));
            assert!(lines.is_empty(), "said again: {lines:?}");
        }
    }

    #[test]
    fn only_a_runs_own_agents_take_its_tasks_and_no_more_than_its_limit() {
        let mut items: Vec<Task> = (0..4).map(|n| task(&format!("t{n}"), 1, TaskState::Todo)).collect();
        items[0].state = TaskState::Doing;
        items[0].worker = Some("r1".into());
        let mut l = run_plan(items);
        l.from.as_mut().unwrap().max_agents = Some(2);
        l.auto = Some(Default::default());
        let claim = super::super::plans::run_claim_ok;
        assert!(claim(&l, 1, "lead", None).is_err(), "the chat's own agent leaves it");
        assert!(claim(&l, 1, "r2", Some("p")).is_ok());
        l.items[1].state = TaskState::Doing;
        l.items[1].worker = Some("r2".into());
        assert!(claim(&l, 2, "r3", Some("p")).is_err(), "two are on it already");
        assert!(claim(&l, 2, "r1", Some("p")).is_ok(), "one already on it takes another");
        l.auto.as_mut().unwrap().paused = true;
        assert!(claim(&l, 2, "lead", None).is_ok(), "paused: the human's to sort out");
    }

    #[test]
    fn a_run_with_no_room_waits_and_a_review_gets_an_agent_of_its_own() {
        let ok = |_: &str| None;
        let mut l = run_plan(vec![task("a", 0, TaskState::Todo)]);
        let mut pool = Pool { room: 0, project: false, running: vec![], full_why: None, coming: vec![], ok: &ok, adds: vec![] };
        let (wakes, lines, _) = hand_out_to(&mut l, &[], &[], &mut vec![], &healthy, Some(&mut pool));
        assert!(wakes.is_empty() && pool.adds.is_empty());
        assert!(lines[0].1.contains("flow"), "it says it waits in line: {lines:?}");

        // A review is someone else's: its one agent did the step before, so one more is added.
        let mut done = task("a", 0, TaskState::Done);
        done.done_by = Some("r1".into());
        let mut review = task("b", 0, TaskState::Todo);
        review.rel = Rel::Other;
        let mut l = run_plan(vec![done, review]);
        let mut pool = Pool { room: 2, project: false, running: vec![], full_why: None, coming: vec![], ok: &ok, adds: vec![] };
        let (wakes, _, _) = hand_out_to(&mut l, &[ours("r1", None)], &[], &mut vec![], &healthy, Some(&mut pool));
        assert!(wakes.is_empty());
        assert_eq!(pool.adds.len(), 1);

        // One on its way for it already: it waits for that one quietly, nothing more added.
        let mut l = run_plan(vec![task("a", 0, TaskState::Todo)]);
        let mut pool = Pool { room: 0, project: false, running: vec![], full_why: None, coming: vec![(String::new(), None)], ok: &ok, adds: vec![] };
        let (_, lines, _) = hand_out_to(&mut l, &[], &[], &mut vec![], &healthy, Some(&mut pool));
        assert!(pool.adds.is_empty() && lines.is_empty(), "{lines:?}");

        // An account that can't work now: said, nobody added.
        let no = |_: &str| Some("logged out".to_string());
        let mut l = run_plan(vec![task("a", 0, TaskState::Todo)]);
        let mut pool = Pool { room: 2, project: false, running: vec![], full_why: None, coming: vec![], ok: &no, adds: vec![] };
        let (_, lines, _) = hand_out_to(&mut l, &[], &[], &mut vec![], &healthy, Some(&mut pool));
        assert!(pool.adds.is_empty() && lines[0].1.contains("logged out"));
    }

    #[test]
    fn nobody_fit_says_why_once_and_the_plan_pauses_after_wakes_that_got_nowhere() {
        let mut l = plan(vec![task("a", 0, TaskState::Todo)]);
        let members = [member("m1")];
        let out = |_: &Member| (Some("m1 out of quota".to_string()), 0.9, 0.1);
        let (wakes, lines, _) = hand_out(&mut l, &members, &[], &mut vec![], &out);
        assert!(wakes.is_empty() && lines.len() == 1 && lines[0].1.contains("m1 out of quota"), "{lines:?}");
        let (_, lines, _) = hand_out(&mut l, &members, &[], &mut vec![], &out);
        assert!(lines.is_empty(), "the same reason isn't said twice");

        let mut l = plan(vec![task("a", 0, TaskState::Todo)]);
        l.auto.as_mut().unwrap().idle_wakes = IDLE_WAKES;
        let (wakes, _, _) = hand_out(&mut l, &members, &[], &mut vec![], &healthy);
        assert!(wakes.is_empty() && l.auto.as_ref().unwrap().paused);
    }

    #[test]
    fn a_busy_member_and_a_member_assigned_by_name_are_respected() {
        let mut t = task("a", 0, TaskState::Todo);
        t.assign = Assign::Member("m2".into());
        let mut l = plan(vec![t]);
        let members = [member("m1"), member("m2")];
        let (wakes, _, _) = hand_out(&mut l, &members, &[], &mut vec!["m2".into()], &healthy);
        assert!(wakes.is_empty(), "m2 is busy and the task is m2's");
        let (wakes, _, _) = hand_out(&mut l, &members, &[], &mut vec![], &healthy);
        assert_eq!(wakes[0].member, "m2");
    }

    // An agent laying out a plan names who does each task (演練 #14-5: the change went to the
    // reviewer twice): run by itself, the plan hands it to that one, and a review to the other.
    #[test]
    fn a_plan_an_agent_lays_out_goes_to_who_it_names() {
        let hub = Hub::new();
        let panel = crate::model::new_id();
        hub.with_ws(&panel, |ws| ws.members.extend([member("lead"), member("rev")]));
        let args = serde_json::json!({ "plan": "drill", "kind": "todo", "steps": [{ "title": "change", "assign": "@lead" }, { "title": "review", "assign": "rev", "not_by_previous": true }] });
        hub.todo_tool(&panel, "lead", "task_add", &args).unwrap();
        let mut l = hub.with_ws(&panel, |ws| ws.todo_lists[0].clone());
        l.auto = Some(Auto::default());
        let members = [member("rev"), member("lead")];
        let (wakes, _, _) = hand_out(&mut l, &members, &[], &mut vec![], &healthy);
        assert_eq!(wakes.iter().map(|w| w.member.as_str()).collect::<Vec<_>>(), ["lead"], "the change goes to lead only, though rev is free and first");
    }

    #[test]
    fn a_plain_plans_task_for_an_agent_who_left_goes_to_whoever_is_free() {
        let mut t = task("a", 0, TaskState::Todo);
        t.assign = Assign::Member("gone".into());
        let mut l = plan(vec![t]);
        let (wakes, _, _) = hand_out(&mut l, &[member("m1")], &[], &mut vec![], &healthy);
        assert_eq!(wakes.iter().map(|w| w.member.as_str()).collect::<Vec<_>>(), ["m1"]);
    }

    // An agent sets the plan it laid out going, and pauses it (演練 #14-5, gap A: only the
    // human's button could), the chat saying which agent did.
    fn agents_chat() -> (Arc<Hub>, String) {
        let hub = Hub::new();
        let panel = crate::model::new_id();
        hub.with_ws(&panel, |ws| ws.members.extend([member("lead"), member("rev")]));
        (hub, panel)
    }
    fn run_tool(hub: &Arc<Hub>, panel: &str, who: &str, plan: &str, on: bool) -> Result<String, String> {
        hub.todo_tool(panel, who, "task_run", &serde_json::json!({ "plan": plan, "on": on }))
    }
    fn lines(hub: &Hub, panel: &str) -> Vec<String> {
        hub.with_ws(panel, |ws| ws.messages.iter().filter_map(|m| match &m.body { Body::Run { text, .. } => Some(text.clone()), _ => None }).collect())
    }

    #[test]
    fn an_agent_starts_and_pauses_its_plan_and_the_chat_says_who() {
        let (hub, panel) = agents_chat();
        hub.todo_tool(&panel, "lead", "task_add", &serde_json::json!({ "plan": "fix", "kind": "todo", "steps": [{ "title": "change" }] })).unwrap();
        run_tool(&hub, &panel, "lead", "fix", true).unwrap();
        let auto = hub.with_ws(&panel, |ws| ws.todo_lists[0].auto.clone()).expect("running");
        assert!(!auto.paused);
        assert!(lines(&hub, &panel).last().unwrap().contains("@lead"), "{:?}", lines(&hub, &panel));
        run_tool(&hub, &panel, "rev", "fix", false).unwrap();
        let auto = hub.with_ws(&panel, |ws| ws.todo_lists[0].auto.clone()).unwrap();
        assert!(auto.paused);
        assert!(auto.why.contains("@rev"), "paused by whom: {}", auto.why);
        assert!(lines(&hub, &panel).last().unwrap().contains("@rev"));
        // The human's button says it as before.
        hub.plan_auto(&panel, "fix", false).unwrap();
        assert_eq!(hub.with_ws(&panel, |ws| ws.todo_lists[0].auto.clone()).unwrap().why, tr!("auto.why.byYou"));
    }

    #[test]
    fn an_agent_cannot_start_a_workflow_run_or_a_plan_with_nothing_left() {
        let (hub, panel) = agents_chat();
        let mut l = run_plan(vec![task("a", 0, TaskState::Todo)]);
        l.auto = None;
        hub.with_ws(&panel, |ws| ws.todo_lists.push(l));
        assert!(run_tool(&hub, &panel, "lead", "#1", true).unwrap_err().contains("workflow run"));
        assert!(hub.with_ws(&panel, |ws| ws.todo_lists[0].auto.is_none()), "unchanged");
        hub.todo_tool(&panel, "lead", "task_add", &serde_json::json!({ "plan": "empty", "kind": "todo", "steps": [{ "title": "only" }] })).unwrap();
        hub.todo_tool(&panel, "lead", "task_claim", &serde_json::json!({ "plan": "empty", "task": "1" })).unwrap();
        hub.todo_tool(&panel, "lead", "task_done", &serde_json::json!({ "plan": "empty", "task": "1", "result": "done" })).unwrap();
        assert_eq!(run_tool(&hub, &panel, "lead", "empty", true).unwrap_err(), tr!("auto.err.nothing"));
    }

    // The human's pause and Recursion's own (no progress) are brakes an agent doesn't let off;
    // one agent's pause another agent may.
    #[test]
    fn an_agent_sets_going_only_what_an_agent_paused() {
        let (hub, panel) = agents_chat();
        hub.todo_tool(&panel, "lead", "task_add", &serde_json::json!({ "plan": "fix", "kind": "todo", "steps": [{ "title": "change" }] })).unwrap();
        let auto = |hub: &Hub| hub.with_ws(&panel, |ws| ws.todo_lists[0].auto.clone()).unwrap();
        // (a) The human paused it.
        hub.plan_auto(&panel, "fix", true).unwrap();
        hub.plan_auto(&panel, "fix", false).unwrap();
        let err = run_tool(&hub, &panel, "lead", "fix", true).unwrap_err();
        assert!(err.contains("only the human"), "{err}");
        assert!(auto(&hub).paused);
        // (b) Recursion paused it, getting nowhere: still paused, its count kept.
        hub.plan_auto(&panel, "fix", true).unwrap();
        hub.with_ws(&panel, |ws| {
            let a = ws.todo_lists[0].auto.as_mut().unwrap();
            a.idle_wakes = IDLE_WAKES;
        });
        let mut l = hub.with_ws(&panel, |ws| ws.todo_lists[0].clone());
        let members = hub.with_ws(&panel, |ws| ws.members.clone());
        hand_out(&mut l, &members, &[], &mut vec![], &healthy);
        assert!(l.auto.as_ref().unwrap().paused, "it paused itself");
        hub.with_ws(&panel, |ws| ws.todo_lists[0] = l);
        assert!(run_tool(&hub, &panel, "rev", "fix", true).is_err());
        assert!(auto(&hub).paused);
        assert!(auto(&hub).idle_wakes >= IDLE_WAKES, "its count isn't wiped");
        // (d) The human sets going any pause, as before.
        hub.plan_auto(&panel, "fix", true).unwrap();
        assert!(!auto(&hub).paused);
        // (c) One agent paused it: another sets it going.
        run_tool(&hub, &panel, "lead", "fix", false).unwrap();
        assert_eq!(auto(&hub).paused_by, "lead");
        run_tool(&hub, &panel, "rev", "fix", true).unwrap();
        assert!(!auto(&hub).paused);
        assert!(auto(&hub).paused_by.is_empty());
    }

    // Pausing again doesn't make the human's pause (or Recursion's) an agent's, to set going after.
    #[test]
    fn an_agent_cannot_make_a_pause_its_own_by_pausing_again() {
        let (hub, panel) = agents_chat();
        hub.todo_tool(&panel, "lead", "task_add", &serde_json::json!({ "plan": "fix", "kind": "todo", "steps": [{ "title": "change" }] })).unwrap();
        let auto = |hub: &Hub| hub.with_ws(&panel, |ws| ws.todo_lists[0].auto.clone()).unwrap();
        hub.plan_auto(&panel, "fix", true).unwrap();
        hub.plan_auto(&panel, "fix", false).unwrap();
        let lines_before = lines(&hub, &panel).len();
        let said = run_tool(&hub, &panel, "lead", "fix", false).unwrap();
        assert!(said.contains("paused already, by the human or Recursion"), "{said}");
        assert_eq!((auto(&hub).paused_by.as_str(), auto(&hub).why), ("", tr!("auto.why.byYou")), "untouched");
        assert_eq!(lines(&hub, &panel).len(), lines_before, "nothing said in the chat");
        assert!(run_tool(&hub, &panel, "lead", "fix", true).unwrap_err().contains("only the human"));
        assert!(auto(&hub).paused);
        // Recursion's own pause, the same.
        hub.plan_auto(&panel, "fix", true).unwrap();
        hub.with_ws(&panel, |ws| ws.todo_lists[0].auto.as_mut().unwrap().idle_wakes = IDLE_WAKES);
        let mut l = hub.with_ws(&panel, |ws| ws.todo_lists[0].clone());
        let members = hub.with_ws(&panel, |ws| ws.members.clone());
        hand_out(&mut l, &members, &[], &mut vec![], &healthy);
        let why = l.auto.as_ref().unwrap().why.clone();
        hub.with_ws(&panel, |ws| ws.todo_lists[0] = l);
        run_tool(&hub, &panel, "rev", "fix", false).unwrap();
        assert_eq!((auto(&hub).paused_by.as_str(), auto(&hub).why), ("", why));
        assert!(run_tool(&hub, &panel, "rev", "fix", true).is_err());
        assert!(auto(&hub).paused);
    }

    // Rounds that got nowhere aren't wiped by an agent pausing and setting it going again.
    #[test]
    fn an_agent_setting_its_plan_going_again_keeps_its_count_of_rounds_that_got_nowhere() {
        let (hub, panel) = agents_chat();
        hub.todo_tool(&panel, "lead", "task_add", &serde_json::json!({ "plan": "fix", "kind": "todo", "steps": [{ "title": "change" }] })).unwrap();
        run_tool(&hub, &panel, "lead", "fix", true).unwrap();
        hub.with_ws(&panel, |ws| ws.todo_lists[0].auto.as_mut().unwrap().idle_wakes = 2);
        run_tool(&hub, &panel, "lead", "fix", true).unwrap();
        run_tool(&hub, &panel, "lead", "fix", false).unwrap();
        run_tool(&hub, &panel, "rev", "fix", true).unwrap();
        assert_eq!(hub.with_ws(&panel, |ws| ws.todo_lists[0].auto.clone()).unwrap().idle_wakes, 2);
        // The human's go starts it over, as before.
        hub.plan_auto(&panel, "fix", false).unwrap();
        hub.plan_auto(&panel, "fix", true).unwrap();
        assert_eq!(hub.with_ws(&panel, |ws| ws.todo_lists[0].auto.clone()).unwrap().idle_wakes, 0);
    }

    // A plan kept paused before agents could pause one reads as the human's (or Recursion's).
    #[test]
    fn a_pause_kept_before_reads_as_the_humans() {
        let a: Auto = serde_json::from_str(r#"{"paused":true,"why":"You paused it","started":1}"#).unwrap();
        assert!(a.paused && a.paused_by.is_empty());
    }

    #[test]
    fn set_going_while_the_human_holds_everything_an_agent_is_told_so() {
        let (hub, panel) = agents_chat();
        hub.todo_tool(&panel, "lead", "task_add", &serde_json::json!({ "plan": "fix", "kind": "todo", "steps": [{ "title": "change" }] })).unwrap();
        hub.auto_off.store(true, std::sync::atomic::Ordering::Relaxed);
        let said = run_tool(&hub, &panel, "lead", "fix", true).unwrap();
        assert!(said.contains("paused all running by itself"), "{said}");
        assert!(!hub.with_ws(&panel, |ws| ws.todo_lists[0].auto.clone()).unwrap().paused, "set all the same");
    }

    // The whole way, as an agent lays it out: the change goes to its author first, never the
    // reviewer, though the reviewer is free and first in the chat.
    #[test]
    fn a_plan_an_agent_lays_out_and_starts_hands_the_change_to_its_author() {
        let (hub, panel) = agents_chat();
        hub.with_ws(&panel, |ws| ws.members.reverse());
        let steps = serde_json::json!([{ "title": "change", "assign": "lead" }, { "title": "review", "assign": "rev", "not_by_previous": true, "back_to": 1 }]);
        hub.todo_tool(&panel, "lead", "task_add", &serde_json::json!({ "plan": "fix", "kind": "todo", "steps": steps })).unwrap();
        run_tool(&hub, &panel, "lead", "fix", true).unwrap();
        let mut l = hub.with_ws(&panel, |ws| ws.todo_lists[0].clone());
        let members = hub.with_ws(&panel, |ws| ws.members.clone());
        assert_eq!(members[0].id, "rev");
        let (wakes, _, _) = hand_out(&mut l, &members, &[], &mut vec![], &healthy);
        assert_eq!(wakes.iter().map(|w| w.member.as_str()).collect::<Vec<_>>(), ["lead"]);
    }

    #[tokio::test]
    async fn checks_pass_or_say_why() {
        let dir = std::env::temp_dir().join(format!("recursiond-test-checkdir-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("out.txt"), "x").unwrap();
        let cwd = dir.to_string_lossy().to_string();
        assert_eq!(check_all(&cwd, "", "", &[Check::File { path: "out.txt".into() }, Check::Cmd { cmd: "test -s out.txt".into(), timeout_s: None }]).await, None);
        let why = check_all(&cwd, "", "", &[Check::Cmd { cmd: "echo boom; exit 3".into(), timeout_s: None }]).await.unwrap();
        assert!(why.contains("boom"), "{why}");
        assert!(check_all(&cwd, "", "", &[Check::File { path: "nope".into() }]).await.unwrap().contains("nope"));
        // A command that can't run is told apart from one that ran and failed.
        assert!(check_broken(&check_all(&cwd, "", "", &[Check::Cmd { cmd: "no-such-command-xyz".into(), timeout_s: None }]).await.unwrap()));
        assert!(!check_broken(&why));
        assert_eq!(out_path("/r", "./docs/a.md"), "docs/a.md");
        assert_eq!(out_path("/r", "a.md"), "/r/a.md");
        assert!(!checks_allowed(&cwd, "make"));
        allow_check(&cwd, "make").unwrap();
        assert!(checks_allowed(&cwd, "make") && !checks_allowed("/elsewhere", "make"));
        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_file(allowed_path());
    }

    #[test]
    fn wakes_while_tasks_are_still_being_done_dont_pause_the_run() {
        // A run's agents joined one at a time, each woken for its task: three wakes, none done yet.
        let mut l = plan(vec![task("a", 1, TaskState::Doing), task("b", 1, TaskState::Doing), task("c", 1, TaskState::Todo)]);
        l.auto.as_mut().unwrap().idle_wakes = IDLE_WAKES;
        let (wakes, _, _) = hand_out(&mut l, &[member("m1")], &[], &mut vec![], &healthy);
        assert_eq!(wakes.len(), 1, "the one that just joined gets its task");
        assert!(!l.auto.as_ref().unwrap().paused);
    }

    #[test]
    fn a_run_never_pauses_itself_a_task_that_keeps_coming_back_waits_for_the_human() {
        let ok = |_: &str| None;
        let mut l = run_plan(vec![task("a", 1, TaskState::Todo), task("b", 1, TaskState::Todo)]);
        l.auto.as_mut().unwrap().idle_wakes = IDLE_WAKES + 5;
        l.items[0].attempts = IDLE_WAKES;
        let m = ours("m1", Some("sonnet"));
        let mut pool = Pool { room: 2, project: false, running: vec![], full_why: None, coming: vec![], ok: &ok, adds: vec![] };
        let (wakes, _, _) = hand_out_to(&mut l, &[m], &[], &mut vec![], &healthy, Some(&mut pool));
        assert!(!l.auto.as_ref().unwrap().paused, "a run isn't paused by idle wakes");
        assert_eq!(l.items[0].state, TaskState::Waiting, "given out three times, it waits for the human");
        assert_eq!(wakes.len(), 1, "the other task still goes out");
    }

    #[test]
    fn a_runs_agents_leave_when_it_is_over_paused_or_stopped_but_a_debates_stay() {
        let mut ws = crate::workspace::Workspace::default();
        let mut l = run_plan(vec![task("a", 0, TaskState::Todo)]);
        ws.members.push(ours("r1", None));
        ws.todo_lists.push(l.clone());
        assert!(leavers(&ws).is_empty(), "running: it stays");
        ws.todo_lists[0].auto.as_mut().unwrap().paused = true;
        assert_eq!(leavers(&ws), ["r1"], "paused by the human: it goes");
        ws.todo_lists[0].auto = None;
        assert_eq!(leavers(&ws), ["r1"], "over: it goes");
        // Stopped at a failed step.
        l.items[0].state = TaskState::Failed;
        ws.todo_lists[0] = l.clone();
        assert_eq!(leavers(&ws), ["r1"]);
        // Holding a task: it stays.
        l.items[0].state = TaskState::Doing;
        l.items[0].worker = Some("r1".into());
        l.auto.as_mut().unwrap().paused = true;
        ws.todo_lists[0] = l.clone();
        assert!(leavers(&ws).is_empty());
        // A debate paused: its debaters stay.
        let mut d = run_plan(vec![task("a", 0, TaskState::Todo)]);
        d.from.as_mut().unwrap().debate = Some(DebateRun { topic: "t".into(), debaters: vec!["r1".into()], moderator: "m".into(), rounds: 1, temp: false, picks: vec![], mod_pick: None });
        d.auto.as_mut().unwrap().paused = true;
        ws.todo_lists[0] = d;
        assert!(leavers(&ws).is_empty());
    }

    #[test]
    fn after_a_restart_tasks_that_were_being_done_go_out_again() {
        let mut ws = crate::workspace::Workspace::default();
        let mut a = task("a", 1, TaskState::Doing);
        a.worker = Some("r1".into());
        let mut b = task("b", 1, TaskState::Doing);
        b.script = Some(Script::Vote { question: String::new(), voters: vec![], file: String::new() });
        ws.todo_lists.push(run_plan(vec![a, b, task("c", 1, TaskState::Done)]));
        assert_eq!(ws.release_interrupted(), 1);
        let items = &ws.todo_lists[0].items;
        assert_eq!((items[0].state, items[0].worker.as_deref()), (TaskState::Todo, None));
        assert_eq!(items[0].log.last().map(|e| e.what.as_str()), Some("interrupted"));
        assert_eq!(items[1].state, TaskState::Doing, "a script step has no worker to lose");
        // Then handed out like any other.
        let ok = |_: &str| None;
        let mut pool = Pool { room: 1, project: false, running: vec![], full_why: None, coming: vec![], ok: &ok, adds: vec![] };
        let (wakes, _, _) = hand_out_to(&mut ws.todo_lists[0], &[ours("r1", Some("sonnet"))], &[], &mut vec![], &healthy, Some(&mut pool));
        assert_eq!(wakes.len(), 1);
    }

    #[test]
    fn a_step_of_many_tasks_is_one_round_of_waking() {
        let mut l = plan((0..4).map(|k| task(&format!("t{k}"), 1, TaskState::Todo)).collect());
        l.auto.as_mut().unwrap().idle_wakes = IDLE_WAKES - 1;
        let members: Vec<Member> = (0..4).map(|k| member(&format!("m{k}"))).collect();
        let (wakes, _, _) = hand_out(&mut l, &members, &[], &mut vec![], &healthy);
        assert_eq!(wakes.len(), 4);
        assert!(!l.auto.as_ref().unwrap().paused);
    }

    #[test]
    fn a_run_step_is_told_its_folder_its_outputs_and_the_files_before_it() {
        let mut a = task("a", 1, TaskState::Done);
        (a.outputs, a.files) = (vec!["report.md".into()], vec!["/tmp/x.csv".into()]);
        let mut b = task("b", 0, TaskState::Todo);
        b.outputs = vec!["review.md".into()];
        let mut l = plan(vec![a, b]);
        l.from = Some(PlanFrom { workflow: "w".into(), version: 1, card: None, how: String::new(), dir: "/p/.recursion/runs/p".into(), debate: None, max_agents: None, sources: Default::default(), mode: None, accounts: Default::default() });
        let (wakes, _, _) = hand_out(&mut l, &[member("m1")], &[], &mut vec![], &healthy);
        let told = &wakes[0].brief;
        assert!(told.contains("folder (put files you make for it here): /p/.recursion/runs/p"), "{told}");
        assert!(told.contains("Make these (checked when you say it's done): /p/.recursion/runs/p/review.md"), "{told}");
        assert!(told.contains("Files from the step before: /p/.recursion/runs/p/report.md, /tmp/x.csv"), "{told}");
    }

    #[test]
    fn a_role_step_goes_to_one_holding_it_told_the_role() {
        let reviewer = crate::roles::Role { id: "rv".into(), name: "審查".into(), brief: "only find problems".into(), prefer: "codex".into(), ..Default::default() };
        let mut t = task("t", 0, TaskState::Todo);
        t.assign = Assign::Role("rv".into());
        let mut l = plan(vec![t.clone()]);
        let (wakes, lines, _) = hand_out(&mut l, &[member("m1")], &[reviewer.clone()], &mut vec![], &healthy);
        assert!(wakes.is_empty() && lines[0].1.contains("審查"), "nobody holds it: {lines:?}");
        let mut m2 = member("m2");
        m2.roles = vec!["rv".into()];
        let mut m3 = member("m3");
        (m3.roles, m3.kind) = (vec!["rv".into()], crate::workspace::AgentKind::Codex);
        let mut l = plan(vec![t]);
        let (wakes, _, _) = hand_out(&mut l, &[member("m1"), m2, m3], &[reviewer], &mut vec![], &healthy);
        assert_eq!(wakes[0].member, "m3", "a holder, the kind the role prefers first");
        assert!(wakes[0].brief.contains("You do it as 審查") && wakes[0].brief.contains("only find problems"));
    }

    #[test]
    fn a_step_tied_to_an_earlier_step_than_the_one_before_goes_by_who_did_that_one() {
        let mut a = task("a", 0, TaskState::Done);
        a.done_by = Some("m1".into());
        let mut b = task("b", 0, TaskState::Done);
        b.done_by = Some("m2".into());
        let mut c = task("c", 0, TaskState::Todo);
        (c.rel, c.rel_to) = (Rel::Same, Some(0));
        let mut l = plan(vec![a.clone(), b.clone(), c.clone()]);
        let (wakes, _, _) = hand_out(&mut l, &[member("m1"), member("m2")], &[], &mut vec![], &healthy);
        assert_eq!(wakes[0].member, "m1", "the one who did step 1, not step 2");
        (c.rel, c.rel_to) = (Rel::Other, Some(0));
        let mut l = plan(vec![a, b, c]);
        let (wakes, _, _) = hand_out(&mut l, &[member("m1"), member("m2")], &[], &mut vec![], &healthy);
        assert_eq!(wakes[0].member, "m2");
    }

    #[test]
    fn a_review_avoids_everyone_of_the_step_before() {
        let mut a = task("a", 1, TaskState::Done);
        a.done_by = Some("m1".into());
        let mut b = task("b", 1, TaskState::Done);
        b.done_by = Some("m2".into());
        let mut r = task("r", 0, TaskState::Todo);
        r.rel = Rel::Other;
        let mut l = plan(vec![a, b, r]);
        let (wakes, _, _) = hand_out(&mut l, &[member("m1"), member("m2"), member("m3")], &[], &mut vec![], &healthy);
        assert_eq!(wakes[0].member, "m3");
    }

    #[test]
    fn a_script_step_is_run_by_recursion_and_goes_by_what_it_printed() {
        use crate::workflows::{Branch, Goto};
        let hub = Arc::new(Hub::new());
        let p = "p";
        let mut find = task("find", 0, TaskState::Todo);
        (find.script, find.var) = (Some(Script::Cmd { cmd: "gh issue list".into() }), "issue".into());
        find.branches = vec![Branch { when: Cond::Empty, to: Goto::Done, max: None }];
        let mut fix = task("fix", 0, TaskState::Todo);
        fix.text = "fix #{issue}".into();
        // Taken for Recursion to run: nobody is woken for it.
        let mut l = plan(vec![find.clone(), fix.clone()]);
        let (wakes, _, scripts) = hand_out(&mut l, &[member("m1")], &[], &mut vec![], &healthy);
        assert!(wakes.is_empty() && scripts == vec!["find".to_string()] && l.items[0].state == TaskState::Doing);
        // What it printed goes to its file too, when it has one.
        let dir = std::env::temp_dir().join(format!("recursiond-test-scriptfile-{}", std::process::id()));
        let mut lf = plan(vec![Task { file: "found.txt".into(), outputs: vec!["found.txt".into()], ..find.clone() }]);
        lf.from = Some(PlanFrom { workflow: "w".into(), version: 1, card: None, how: String::new(), dir: dir.to_string_lossy().to_string(), debate: None, max_agents: None, sources: Default::default(), mode: None, accounts: Default::default() });
        lf.items[0].state = TaskState::Doing;
        hub.with_ws(p, |ws| ws.todo_lists.push(lf));
        hub.scripted(p, "p", "find", Ran::Ok("12\n".into()), "/");
        assert_eq!(std::fs::read_to_string(dir.join("found.txt")).ok().as_deref(), Some("12\n"));
        assert_eq!(hub.with_ws(p, |ws| ws.todo_lists[0].items[0].state), TaskState::Done);
        let _ = std::fs::remove_dir_all(&dir);
        hub.with_ws(p, |ws| ws.todo_lists.clear());
        // It printed an issue: kept as {issue}, and the next step is about it.
        hub.with_ws(p, |ws| ws.todo_lists.push(l.clone()));
        hub.scripted(p, "p", "find", Ran::Ok("12\n".into()), "/");
        let l2 = hub.with_ws(p, |ws| ws.todo_lists[0].clone());
        assert_eq!((l2.items[0].state, l2.vars.get("issue").map(String::as_str), l2.ended.is_none()), (TaskState::Done, Some("12"), true));
        let mut l3 = l2.clone();
        let (wakes, _, _) = hand_out(&mut l3, &[member("m1")], &[], &mut vec![], &healthy);
        assert!(wakes[0].task.contains("fix #12") && wakes[0].brief.contains("fix #12") && wakes[0].brief.contains("issue = 12"));
        // Nothing printed: the run ends, done, the rest skipped.
        hub.with_ws(p, |ws| ws.todo_lists[0] = l.clone());
        hub.scripted(p, "p", "find", Ran::Ok(String::new()), "/");
        let l4 = hub.with_ws(p, |ws| ws.todo_lists[0].clone());
        assert!(l4.ended.as_ref().is_some_and(|e| e.ok) && !l4.items[1].skipped.is_empty());
        // Failed with no way on for that: the human decides; a script that is itself wrong says so.
        hub.with_ws(p, |ws| ws.todo_lists[0] = l.clone());
        hub.scripted(p, "p", "find", Ran::Failed("`gh` failed (exit status: 1)".into(), String::new()), "/");
        let t = hub.with_ws(p, |ws| ws.todo_lists[0].items[0].clone());
        assert_eq!((t.state, t.wait.as_str()), (TaskState::Waiting, tr!("auto.wait.script").as_str()));
        hub.with_ws(p, |ws| ws.todo_lists[0] = l.clone());
        hub.scripted(p, "p", "find", Ran::Broken("`gh` didn't start".into(), String::new()), "/");
        assert_eq!(hub.with_ws(p, |ws| ws.todo_lists[0].items[0].wait.clone()), tr!("auto.wait.badScript"));
        // `{"vars": …}` printed last sets several; `{"end": …}` ends the run.
        hub.with_ws(p, |ws| ws.todo_lists[0] = l.clone());
        hub.scripted(p, "p", "find", Ran::Ok("15\n{\"vars\": {\"title\": \"crash\"}}".into()), "/");
        let v = hub.with_ws(p, |ws| ws.todo_lists[0].vars.clone());
        assert_eq!((v.get("issue").map(String::as_str), v.get("title").map(String::as_str)), (Some("15"), Some("crash")));
        hub.with_ws(p, |ws| ws.todo_lists[0] = l.clone());
        hub.scripted(p, "p", "find", Ran::Ok("{\"end\": \"all fixed\"}".into()), "/");
        assert!(hub.with_ws(p, |ws| ws.todo_lists[0].ended.clone()).is_some_and(|e| e.why == "all fixed"));
    }

    #[tokio::test]
    async fn a_rule_that_holds_or_otherwise_takes_the_run_its_way_once_checks_pass() {
        use crate::workflows::{Branch, Goto};
        let hub = Arc::new(Hub::new());
        let p = "p";
        let mut r = task("r", 0, TaskState::Doing);
        r.worker = Some("m".into());
        r.branches = vec![Branch { when: Cond::Rule { code: "True".into() }, to: Goto::Done, max: None }, Branch { when: Cond::Else, to: Goto::Fail, max: None }];
        let fresh = |r: Task| {
            let mut l = plan(vec![r, task("next", 0, TaskState::Todo)]);
            l.id = "x".into();
            l
        };
        // The rule held: done, the run over.
        hub.with_ws(p, |ws| ws.todo_lists.push(fresh(r.clone())));
        hub.checked(p, "x", "r", None, "/", Some(0));
        assert!(hub.with_ws(p, |ws| ws.todo_lists[0].ended.clone()).is_some_and(|e| e.ok));
        // None held: "其他", failed.
        hub.with_ws(p, |ws| ws.todo_lists[0] = fresh(r.clone()));
        hub.checked(p, "x", "r", None, "/", None);
        assert!(hub.with_ws(p, |ws| ws.todo_lists[0].ended.clone()).is_some_and(|e| !e.ok));
        // A check that didn't pass goes back to its agent, as always: no branch.
        hub.with_ws(p, |ws| ws.todo_lists[0] = fresh(r.clone()));
        hub.checked(p, "x", "r", Some("`x` failed".into()), "/", None);
        assert!(hub.with_ws(p, |ws| ws.todo_lists[0].ended.is_none() && ws.todo_lists[0].items[0].state == TaskState::Doing));
    }

    #[tokio::test]
    async fn a_turn_that_ends_while_its_task_is_checked_or_sent_back_is_not_reminded() {
        use super::super::Batch;
        let hub = Arc::new(Hub::new());
        let p = "rm";
        let ev = |what: &str| crate::workspace::TaskEvent { at: 1, by: "m".into(), what: what.into(), msg: None };
        let mut t = task("a", 0, TaskState::Doing);
        t.worker = Some("m".into());
        hub.with_ws(p, |ws| {
            ws.members.push(member("m"));
            ws.todo_lists.push(plan(vec![t]));
        });
        let last = |hub: &Hub| hub.with_ws(p, |ws| (ws.todo_lists[0].items[0].state, ws.todo_lists[0].items[0].log.last().map(|e| e.what.clone())));
        // It said done; the checks are to run, then running: no reminder.
        for what in ["check", "checking"] {
            hub.with_ws(p, |ws| ws.todo_lists[0].items[0].log = vec![ev(what)]);
            hub.auto_turn_ended(p, "m", "/");
            assert_eq!(last(&hub), (TaskState::Doing, Some(what.to_string())), "being checked ({what})");
        }
        // The check failed and sent it back: that round is on its way, no reminder on top.
        hub.with_ws(p, |ws| ws.todo_lists[0].items[0].log = vec![ev("check_failed")]);
        hub.rt(p, |r| r.queue.push(Batch { to: Some(["m".to_string()].into()), msgs: vec![], open: false, parallel: false, given: Default::default(), hold: None, ask: None }));
        hub.auto_turn_ended(p, "m", "/");
        assert_eq!(last(&hub), (TaskState::Doing, Some("check_failed".to_string())));
        // Nothing on its way and nothing said: reminded, as before.
        hub.rt(p, |r| r.queue.clear());
        hub.auto_turn_ended(p, "m", "/");
        assert_eq!(last(&hub), (TaskState::Doing, Some("remind".to_string())));
    }

    #[tokio::test]
    async fn an_agent_that_leaves_is_out_of_the_chat_and_of_every_round_waiting_for_it() {
        use super::super::Batch;
        let hub = Arc::new(Hub::new());
        let p = "rv";
        hub.with_ws(p, |ws| {
            ws.members.push(member("m"));
            ws.members.push(member("o"));
        });
        hub.rt(p, |r| {
            r.queue.push(Batch { to: Some(["m".to_string()].into()), msgs: vec![], open: false, parallel: false, given: Default::default(), hold: None, ask: None });
            r.queue.push(Batch { to: Some(["m".to_string(), "o".to_string()].into()), msgs: vec![], open: false, parallel: false, given: Default::default(), hold: None, ask: None });
            r.queue.push(Batch { to: None, msgs: vec![], open: false, parallel: false, given: Default::default(), hold: None, ask: None });
            r.pending.insert("m".into());
            r.busy.insert("m".into());
        });
        hub.remove_agent(p, "m", None).await;
        assert!(hub.with_ws(p, |ws| ws.members.iter().all(|x| x.id != "m")));
        hub.rt(p, |r| {
            assert!(!r.round_for("m") && !r.busy.contains("m"));
            // Its own batch went; the shared one keeps the other; everyone's stays.
            assert_eq!(r.queue.len(), 2);
            assert_eq!(r.queue[0].to.as_ref().map(|t| t.len()), Some(1));
            assert!(r.queue[1].to.is_none());
        });
    }

    #[test]
    fn the_human_skips_a_waiting_step_or_ends_the_run() {
        let hub = Arc::new(Hub::new());
        let p = "p";
        let mut l = plan(vec![task("a", 0, TaskState::Waiting), task("b", 0, TaskState::Todo), task("c", 0, TaskState::Todo)]);
        l.id = "r".into();
        hub.with_ws(p, |ws| ws.todo_lists.push(l));
        hub.plan_task_skip(p, "r", "a").unwrap();
        let st = |hub: &Hub| hub.with_ws(p, |ws| ws.todo_lists[0].items.iter().map(|t| (t.state, !t.skipped.is_empty())).collect::<Vec<_>>());
        assert_eq!(st(&hub), vec![(TaskState::Done, true), (TaskState::Todo, false), (TaskState::Todo, false)]);
        hub.plan_end(p, "r").unwrap();
        assert_eq!(st(&hub), vec![(TaskState::Done, true), (TaskState::Done, true), (TaskState::Done, true)]);
        assert!(hub.with_ws(p, |ws| ws.todo_lists[0].ended.clone().is_some_and(|e| !e.ok) && ws.todo_lists[0].auto.is_none()));
    }

    #[tokio::test]
    async fn a_script_command_prints_ends_the_run_or_is_wrong() {
        let vars: std::collections::BTreeMap<String, String> = [("issue".to_string(), "7".to_string())].into();
        let cmd = |c: &str| Script::Cmd { cmd: c.into() };
        assert_eq!(run_script("/", "", &cmd("echo fix {issue} $RUN_ISSUE"), &vars, "", 1).await, Ran::Ok("fix 7 7\n".into()));
        assert_eq!(run_script("/", "", &cmd("echo nothing left; exit 78"), &vars, "", 1).await, Ran::End("nothing left".into(), "nothing left\n".into()));
        assert!(matches!(run_script("/", "", &cmd("exit 3"), &vars, "", 1).await, Ran::Failed(..)));
        assert!(matches!(run_script("/", "", &cmd("no-such-command-here"), &vars, "", 1).await, Ran::Broken(..)));
        assert!(matches!(run_script("/", "", &cmd("echo 1 >> > x"), &vars, "", 1).await, Ran::Broken(..)), "the shell can't read it");
    }

    #[test]
    fn a_finished_plan_stops_running() {
        let mut l = plan(vec![task("a", 0, TaskState::Done)]);
        let (_, lines, _) = hand_out(&mut l, &[member("m1")], &[], &mut vec![], &healthy);
        assert!(l.auto.is_none() && lines.len() == 1);
    }

    #[test]
    fn a_gated_task_waits_for_the_human_to_pass_it_or_send_it_back() {
        let hub = Hub::new();
        let p = "gate";
        let mut t = task("a", 0, TaskState::Doing);
        t.gate = true;
        t.worker = Some("m1".into());
        hub.with_ws(p, |ws| ws.todo_lists.push(plan(vec![t, task("b", 0, TaskState::Todo)])));
        hub.todo_tool(p, "m1", "task_done", &serde_json::json!({ "plan": "#1", "task": "1", "result": "made it" })).unwrap();
        let state = |i: usize| hub.with_ws(p, |ws| (ws.todo_lists[0].items[i].state, ws.todo_lists[0].items[i].worker.clone()));
        assert_eq!(state(0), (TaskState::Waiting, None), "done by its agent, it waits for the human; the agent is free");
        hub.plan_gate(p, "p", "a", false, "shorter").unwrap();
        hub.with_ws(p, |ws| {
            let t = &ws.todo_lists[0].items[0];
            assert_eq!(t.state, TaskState::Todo);
            assert!(t.error.contains("shorter") && t.error.contains("made it"), "{}", t.error);
        });
        assert!(hub.plan_gate(p, "p", "a", true, "").is_err(), "only a task waiting at its gate is passed");
        hub.with_ws(p, |ws| {
            let t = &mut ws.todo_lists[0].items[0];
            t.state = TaskState::Doing;
            t.worker = Some("m1".into());
        });
        hub.todo_tool(p, "m1", "task_done", &serde_json::json!({ "plan": "#1", "task": "1", "result": "again" })).unwrap();
        hub.plan_gate(p, "p", "a", true, "").unwrap();
        assert_eq!(state(0).0, TaskState::Done);
    }

    #[test]
    fn a_task_given_to_someone_else_is_let_go_and_handed_out_again() {
        let hub = Hub::new();
        let p = "assign";
        let mut t = task("a", 0, TaskState::Doing);
        t.worker = Some("m1".into());
        hub.with_ws(p, |ws| ws.todo_lists.push(plan(vec![t, task("d", 0, TaskState::Done)])));
        hub.plan_task_assign(p, "p", "a", Assign::Member("m2".into())).unwrap();
        hub.with_ws(p, |ws| {
            let t = &ws.todo_lists[0].items[0];
            assert_eq!((t.state, t.worker.clone(), t.assign.clone()), (TaskState::Todo, None, Assign::Member("m2".into())));
        });
        assert!(hub.plan_task_assign(p, "p", "d", Assign::Anyone).is_err(), "one done is done again instead");
    }

    #[test]
    fn words_said_on_a_runs_task_stay_with_it_unless_they_are_for_the_human() {
        let hub = Hub::new();
        let p = &crate::model::new_id();
        let mut a = member("a");
        a.status = MemberStatus::Thinking;
        let mut doing = task("t", 0, TaskState::Doing);
        doing.worker = Some("a".into());
        hub.with_ws(p, |ws| {
            ws.members.push(a);
            ws.todo_lists.push(run_plan(vec![doing]));
        });
        let said = |text: &str| hub.push_msg(p, crate::agents::msg("a", Body::Text { text: text.into() }, false)).run;
        let tag = said("Read the first source.").expect("said on a run's task: that task's");
        assert_eq!((tag.plan.as_str(), tag.task.as_str(), tag.ask), ("p", "t", false));
        assert!(said("@you Bloomberg needs a login: another source, or skip it?").unwrap().ask, "names the human");
        assert!(said("Done with Reuters.\n\n要換來源還是跳過？").unwrap().ask, "its last line asks");
        assert!(!said("Is it up? Yes, it is.").unwrap().ask, "a question answered in the same line isn't one for the human");
        // A streamed answer: decided by its words as they grow, not as it began.
        let m = hub.push_msg(p, crate::agents::msg("a", Body::Text { text: "Checking".into() }, true));
        assert!(!m.run.as_ref().unwrap().ask);
        hub.update_msg(p, &m.id, |m| m.body = Body::Text { text: "Checking… which one should I keep?".into() });
        assert!(hub.with_ws(p, |ws| ws.message_mut(&m.id).unwrap().run.as_ref().unwrap().ask));
        // What it says after task_done in the same turn (how it went): still that task's.
        hub.with_ws(p, |ws| ws.todo_lists[0].items[0].state = TaskState::Done);
        assert_eq!(said("Done: the file has it.").map(|t| t.task), Some("t".to_string()));
        // Next turn, not on a task: no tag at all.
        hub.rt(p, |r| r.turn_run.clear());
        hub.with_ws(p, |ws| ws.todo_lists[0].items[0].state = TaskState::Done);
        assert!(said("@you all done").is_none());
    }

    #[test]
    fn a_runs_agents_take_its_mode_and_account_else_the_chats() {
        use crate::workspace::PermMode;
        assert_eq!(run_mode(&[PermMode::Auto, PermMode::Auto]), PermMode::Auto, "the chat's agents agree");
        assert_eq!(run_mode(&[PermMode::Auto, PermMode::Ask]), PermMode::Edits, "they don't: edits, asks for commands");
        assert_eq!(run_mode(&[]), PermMode::Edits);
        let w = crate::workflows::Workflow { id: "w".into(), version: 1, steps: vec![vec![crate::workflows::Spec { text: "x".into(), ..Default::default() }]], ..Default::default() };
        let t = crate::workflows::RunTweak { mode: Some(PermMode::Auto), accounts: [("codex".to_string(), "acct2".to_string())].into(), ..Default::default() };
        let hub = Hub::new();
        let p = &crate::model::new_id();
        let plan = hub.workflow_run(p, &t.apply(&w), None, "", Default::default(), None).unwrap();
        let from = hub.with_ws(p, |ws| ws.todo_lists.iter().find(|l| l.id == plan).unwrap().from.clone().unwrap());
        assert_eq!((from.mode, from.accounts.get(kind_key(AgentKind::Codex)).map(String::as_str)), (Some(PermMode::Auto), Some("acct2")), "the run keeps what it was started with");
        assert_eq!(from.accounts.get(kind_key(AgentKind::Claude)), None, "a kind not said: its usual account");
        // No project here: its folder was made under the test's own; not left behind.
        let _ = std::fs::remove_dir_all(run_dir("", &plan));
    }
}

#[cfg(test)]
mod room_tests {
    use super::*;
    use crate::agents::parallel::tests::Chat;
    use serde_json::json;

    /// A plan whose one step is for `b`, who has used this much of its context.
    fn waits_for_b(used: u64) -> Chat {
        let c = Chat::new(&["a", "b"]);
        let _ = c.hub.project_lookup.set(Box::new(|_| Some(crate::agents::Project { id: "s".into(), cwd: "/tmp".into(), home: None, prompt: String::new(), picks: vec![], skills: vec![], rules: vec![], limits: Default::default(), chats: vec![] })));
        let l = json!({ "id": "l", "num": 1, "name": "ship", "by": "you", "created": 1, "auto": { "started": 1 },
            "items": [{ "id": "t", "num": 1, "by": "you", "created": 1, "text": "open dev", "state": "todo" }] });
        c.hub.with_ws(&c.p, |ws| {
            ws.todo_lists.push(serde_json::from_value(l).unwrap());
            ws.todo_lists[0].items[0].assign = Assign::Member("b".into());
            let b = ws.member_mut("b").unwrap();
            (b.context_used, b.context_window, b.cli_session_id) = (used, 100, Some("s".into()));
        });
        c
    }

    fn task(c: &Chat) -> TaskState {
        c.hub.with_ws(&c.p, |ws| ws.todo_lists[0].items[0].state)
    }

    #[tokio::test]
    async fn one_a_plan_waits_for_compacts_and_is_handed_its_step() {
        let mut c = waits_for_b(85);
        c.hub.dispatch(&c.p);
        assert_eq!(c.hears("b").await.unwrap(), "/compact");
        assert!(c.hub.is_compacting(&c.p, "b") && task(&c) == TaskState::Todo);
        // Said to it meanwhile: it hears that once it is through.
        c.say(Some("b"), "and this").await;
        // Looked at again meanwhile: nothing more is asked of it.
        c.hub.dispatch(&c.p);
        assert!(c.quiet("b").await);
        c.hub.compact_done(&c.p, "b", Some((85, 10)), None).await;
        c.hub.dispatch(&c.p);
        assert!(c.hears("b").await.unwrap().contains("and this"));
        c.answers("b", "yes").await;
        c.hub.dispatch(&c.p);
        assert!(c.hears("b").await.unwrap().contains("open dev"));
        assert!(task(&c) == TaskState::Doing && c.quiet("a").await);
        assert_eq!(c.hub.with_ws(&c.p, |ws| ws.messages.iter().filter(|m| matches!(&m.body, Body::Run { text, .. } if *text == tr!("auto.makeRoom", plan = "ship", alias = "b", pct = 85))).count()), 1);
    }

    #[tokio::test]
    async fn from_the_moment_it_is_picked_no_round_reaches_it_and_a_stop_waits_for_its_process() {
        let mut c = waits_for_b(85);
        let up = c.hub.procs.lock().unwrap().remove(&(c.p.clone(), "b".into())).unwrap();
        let who = c.hub.compact_begin(&c.p, "b", "/tmp").unwrap();
        assert!(c.hub.compact_begin(&c.p, "b", "/tmp").is_err(), "once");
        c.say(Some("b"), "and this").await;
        assert!(c.quiet("b").await);
        assert!(c.hub.rt(&c.p, |r| r.missed.contains("b") && !r.busy.contains("b")), "it waits: no second process is started for it");
        c.hub.stop_member(&c.p, "b").await;
        assert!(c.hub.is_compacting(&c.p, "b") && c.hub.procs.lock().unwrap().len() == 1);
        // Its process is there now: ended, and what waited for it goes on its way.
        c.hub.procs.lock().unwrap().insert((c.p.clone(), "b".into()), up);
        c.hub.with_ws(&c.p, |ws| ws.member_mut("b").unwrap().muted = true);
        assert!(!c.hub.compact_up(&c.p, &who.id).await);
        assert!(!c.hub.is_compacting(&c.p, "b") && c.hub.procs.lock().unwrap().len() == 1);
        assert!(c.hub.with_ws(&c.p, |ws| ws.members[1].status == MemberStatus::Idle));
    }

    #[tokio::test]
    async fn one_that_leaves_while_its_process_starts_leaves_none_behind() {
        let c = waits_for_b(85);
        let key = (c.p.clone(), "b".to_string());
        let up = c.hub.procs.lock().unwrap().remove(&key).unwrap();
        c.hub.compact_begin(&c.p, "b", "/tmp").unwrap();
        c.hub.remove_agent(&c.p, "b", None).await;
        assert!(!c.hub.is_compacting(&c.p, "b") && c.hub.rt(&c.p, |r| r.compact_starts.is_empty()));
        c.hub.procs.lock().unwrap().insert(key.clone(), up);
        assert!(!c.hub.compact_up(&c.p, "b").await && !c.hub.procs.lock().unwrap().contains_key(&key));
    }

    #[tokio::test]
    async fn one_a_round_is_on_its_way_to_is_left_alone_and_nothing_is_said() {
        let mut c = waits_for_b(85);
        c.hub.rt(&c.p, |r| r.busy.insert("b".into()));
        c.hub.dispatch(&c.p);
        assert!(c.quiet("b").await && !c.hub.is_compacting(&c.p, "b"));
        c.hub.rt(&c.p, |r| r.busy.remove("b"));
        c.hub.dispatch(&c.p);
        assert_eq!(c.hears("b").await.unwrap(), "/compact", "it wasn't counted as tried");
    }

    #[tokio::test]
    async fn one_that_is_as_full_after_is_not_asked_again_and_the_plan_waits() {
        for error in [None, Some("no".to_string())] {
            let mut c = waits_for_b(85);
            c.hub.dispatch(&c.p);
            c.hears("b").await.unwrap();
            c.hub.compact_done(&c.p, "b", Some((85, 84)), error).await;
            c.hub.dispatch(&c.p);
            assert!(c.quiet("b").await && task(&c) == TaskState::Todo);
            assert!(!c.hub.with_ws(&c.p, |ws| ws.todo_lists[0].auto.as_ref().unwrap().said.is_empty()), "why it waits is still said: a master is woken with it");
            // It had another turn, and is as full: worth another try.
            c.hub.rt(&c.p, |r| *r.turns_started.entry("b".into()).or_default() += 1);
            c.hub.dispatch(&c.p);
            assert_eq!(c.hears("b").await.unwrap(), "/compact");
        }
    }

    #[tokio::test]
    async fn one_at_work_or_with_room_or_whom_nothing_waits_for_does_not_compact() {
        let mut c = waits_for_b(85);
        c.hub.update_member(&c.p, "b", |m| m.status = MemberStatus::Thinking);
        c.hub.dispatch(&c.p);
        assert!(c.quiet("b").await && !c.hub.is_compacting(&c.p, "b"));
        let mut c = waits_for_b(79);
        c.hub.dispatch(&c.p);
        assert!(c.hears("b").await.unwrap().contains("open dev"));
        // Anyone may do it, and another has room.
        let mut c = waits_for_b(85);
        c.hub.with_ws(&c.p, |ws| ws.todo_lists[0].items[0].assign = Assign::Anyone);
        c.hub.dispatch(&c.p);
        assert!(c.hears("a").await.unwrap().contains("open dev"));
        assert!(c.quiet("b").await && !c.hub.is_compacting(&c.p, "b"));
    }
}
