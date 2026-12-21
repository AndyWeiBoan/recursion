//! A chat's plans (named), of two kinds, chosen when made: a todo list, its tasks done one at a
//! time in order; or a workflow, tasks that follow one another in steps. Tasks next to each
//! other with the same group are one step and run alongside; a step starts once the one before
//! it is through, that is once each of its tasks is done (or failed and was let go), except the
//! fire-and-forget (`detach`ed) ones, which nobody waits for. A failed task stops the plan: nothing
//! new starts until it's done after all, or someone (the human or an agent) ignores it.
//!
//! Recursion doesn't hand tasks out: an agent takes one with `task_claim`, which fails while
//! someone else holds it, or while it may not start yet, so two agents never do the same task and
//! none starts early. It finishes with `task_done` (saying what came of it) or `task_fail` (saying
//! why). What happens is logged as it happens, with the message it happened by. The hold ends when
//! the agent finishes, lets go, or disconnects. Agents read the plans with their next turn whenever
//! they changed. Saved with the chat.

use super::Hub;
use crate::workspace::{now_ms, AgentKind, Assign, Ignored, PlanKind, Rel, TaskEvent, Task, Plan, TaskState};
use serde_json::{json, Value};

/// The plan's steps: runs of tasks (by index) next to each other with the same non-zero group.
/// What's put away isn't in any.
pub fn steps(items: &[Task]) -> Vec<Vec<usize>> {
    let mut out: Vec<Vec<usize>> = vec![];
    for (i, t) in items.iter().enumerate().filter(|(_, t)| !t.archived) {
        match out.last_mut() {
            Some(s) if t.group != 0 && items[s[0]].group == t.group => s.push(i),
            _ => out.push(vec![i]),
        }
    }
    out
}

/// A task's place: its step's number, then (in a step of several) its own: 2, 2.1, 2.2… (What's
/// put away has none.)
pub(super) fn labels(items: &[Task]) -> Vec<String> {
    let mut out = vec![String::new(); items.len()];
    for (si, s) in steps(items).iter().enumerate() {
        for (k, &i) in s.iter().enumerate() {
            out[i] = if s.len() > 1 { format!("{}.{}", si + 1, k + 1) } else { format!("{}", si + 1) };
        }
    }
    out
}

/// A task's place (2.1), by id.
pub fn place(items: &[Task], id: &str) -> Option<String> {
    items.iter().position(|t| t.id == id).map(|i| labels(items).swap_remove(i))
}

/// Done, or failed and let go.
pub(super) fn through(t: &Task) -> bool {
    t.state == TaskState::Done || (t.state == TaskState::Failed && t.ignored.is_some())
}

/// The step open now: the first with a task to wait for that isn't through (all of them: past the end).
pub(super) fn open_step(items: &[Task], steps: &[Vec<usize>]) -> usize {
    steps.iter().position(|s| s.iter().any(|&i| !items[i].detach && !through(&items[i]))).unwrap_or(steps.len())
}

/// Whether a workflow has started (then its order stays as it is).
fn started(items: &[Task]) -> bool {
    items.iter().any(|t| t.state != TaskState::Todo || !t.log.is_empty())
}

/// The failed task the plan is stopped at.
pub(super) fn stopper(items: &[Task]) -> Option<usize> {
    items.iter().position(|t| t.state == TaskState::Failed && t.ignored.is_none() && !t.archived)
}

/// Lists by id, #number or name.
pub(super) fn find_list<'a>(lists: &'a mut [Plan], key: &str) -> Option<&'a mut Plan> {
    let key = key.trim();
    let n = key.trim_start_matches('#');
    lists.iter_mut().find(|l| l.id == key || l.num.to_string() == n || l.name.eq_ignore_ascii_case(key))
}

/// Tasks by place (2.1), id, or #number (kept from before plans).
/// The model a swarm worker named only by its kind ("claude", "codex") runs on: the human's pick
/// in Settings, else Sonnet for Claude and the CLI's own default for Codex.
static WORKER_MODELS: std::sync::RwLock<(Option<String>, Option<String>)> = std::sync::RwLock::new((None, None));
pub const WORKER_CLAUDE: &str = "sonnet";

/// The human's picks (`None`: the default above).
pub fn set_worker_models(claude: Option<&str>, codex: Option<&str>) {
    let ok = |m: Option<&str>| m.map(|m| m.trim_start_matches("codex:")).filter(|m| super::recap::writer_model_ok(m)).map(str::to_string);
    *WORKER_MODELS.write().unwrap() = (ok(claude), ok(codex));
}

/// What "claude" / "codex" mean now: the pick an agent of that kind is started on.
pub fn worker_default(codex: bool) -> String {
    let (c, x) = WORKER_MODELS.read().unwrap().clone();
    if codex {
        format!("codex:{}", x.unwrap_or_default())
    } else {
        c.unwrap_or_else(|| WORKER_CLAUDE.into())
    }
}

/// A swarm task's `worker`, as its leader names it: a new worker of a kind (or model), or itself.
pub(super) fn worker_assign(w: &str, member: &str) -> Result<Assign, String> {
    Ok(match w.trim().to_lowercase().as_str() {
        "self" => Assign::Member(member.to_string()),
        "claude" => Assign::Agent(worker_default(false)),
        "codex" => Assign::Agent(worker_default(true)),
        w if w.starts_with("codex:") || w.starts_with("claude:") => Assign::Agent(w.trim_start_matches("claude:").to_string()),
        w => return Err(format!("`worker` is \"self\", \"claude\", \"codex\", \"claude:<model>\" or \"codex:<model>\", not \"{w}\".")),
    })
}

impl super::Hub {
    /// `worker_assign`, and a model named that its CLI doesn't list refused, with the ones it does
    /// (a typo started a worker on nothing, or on whatever the CLI made of it). Not checked while
    /// the list isn't known yet: it is asked for then, for the next time.
    pub(super) fn worker_pick(self: &std::sync::Arc<Self>, w: &str, member: &str) -> Result<Assign, String> {
        let a = worker_assign(w, member)?;
        // Only a model the leader named: a kind alone is the human's pick in Settings.
        if let (Assign::Agent(pick), true) = (&a, w.contains(':')) {
            let (kind, model) = super::auto::pick_parts(pick);
            let Some(model) = model else { return Ok(a) };
            // A full Claude model id ("claude-opus-5-5") is the CLI's too, though it lists aliases.
            let full_id = kind == AgentKind::Claude && model.starts_with("claude-");
            if let Some(list) = self.models_known(kind).filter(|_| !full_id) {
                if !list.iter().any(|m| m.value.eq_ignore_ascii_case(&model) || m.label.eq_ignore_ascii_case(&model)) {
                    let prefix = if kind == AgentKind::Codex { "codex:" } else { "claude:" };
                    let names: Vec<String> = list.iter().filter(|m| !m.value.is_empty()).map(|m| format!("{prefix}{}", m.value)).collect();
                    return Err(format!("No model \"{model}\" for {}: pick one of {}, or just \"{}\" ({}).", if kind == AgentKind::Codex { "Codex" } else { "Claude" }, names.join(", "), &prefix[..prefix.len() - 1], worker_default(kind == AgentKind::Codex)));
                }
            }
        }
        Ok(a)
    }
}

pub(super) fn find_task(l: &Plan, key: &str) -> Option<usize> {
    let k = key.trim();
    if let Some(n) = k.strip_prefix('#') {
        return l.items.iter().position(|t| t.num.to_string() == n);
    }
    l.items.iter().position(|t| t.id == k).or_else(|| labels(&l.items).iter().position(|x| x == k))
}

fn progress(l: &Plan) -> String {
    format!("{}/{}", l.items.iter().filter(|t| t.state == TaskState::Done).count(), l.items.len())
}

/// Where a branch took a run.
#[derive(Debug, PartialEq)]
pub(super) enum Went {
    /// Back to step `to` (0 the first): those steps are done again; the `n`th time of `max`.
    Back { to: usize, n: u32, max: u32 },
    /// It went back as often as it may: the step waits for the human.
    Maxed(u32),
    /// On to step `to`, the steps between skipped.
    Ahead(usize),
    /// The run is over (done, or failed), what was left skipped.
    Ended(bool),
    /// The step waits for the human.
    Wait,
}

/// Not done, and nobody waits for it: a branch went past it, or the run ended before it.
fn skip(t: &mut Task, why: &str) {
    if through(t) || t.archived {
        return;
    }
    t.state = TaskState::Done;
    t.worker = None;
    t.wait.clear();
    t.skipped = why.to_string();
    event(t, "auto", "skip", None);
}

/// The run ends at task `i`, done or failed: what is left of it is skipped.
pub(super) fn end_run(l: &mut Plan, i: usize, ok: bool, why: &str) {
    let lb = labels(&l.items);
    let skipped = crate::tr!("auto.skip.ended", task = lb[i]);
    for (j, t) in l.items.iter_mut().enumerate() {
        if j != i {
            skip(t, &skipped);
        }
    }
    l.ended = Some(crate::workspace::Ended { ok, why: why.trim().to_string(), at_step: lb[i].clone(), at: now_ms() });
}

/// The run goes by task `i`'s branch `k`: `i` has finished as the branch says (done, or failed and
/// let go); `why` is what came of it (told to the step it goes back to).
pub(super) fn go(l: &mut Plan, i: usize, k: usize, why: &str) -> Went {
    use crate::workflows::Goto;
    let Some(b) = l.items[i].branches.get(k).cloned() else { return Went::Wait };
    if l.items[i].hits.len() < l.items[i].branches.len() {
        let n = l.items[i].branches.len();
        l.items[i].hits.resize(n, 0);
    }
    let st = steps(&l.items);
    let lb = labels(&l.items);
    let here = st.iter().position(|s| s.contains(&i)).unwrap_or(0);
    match b.to {
        Goto::Step { n: to } if to <= here => {
            let max = b.max.unwrap_or(crate::workflows::BACK_MAX);
            if l.items[i].hits[k] >= max {
                let t = &mut l.items[i];
                t.state = TaskState::Waiting;
                t.worker = None;
                t.wait = crate::tr!("auto.wait.backMax", n = max);
                return Went::Maxed(max);
            }
            let first = st.get(to).cloned().unwrap_or_default();
            let again: Vec<usize> = st[to..=here].iter().flatten().copied().collect();
            // This round kept before it is done again: each task's result, who did it, why it was
            // sent back; its outputs moved to the folder's round-N/.
            l.items[i].hits[k] += 1;
            l.items[i].backs += 1;
            let n = l.items[i].hits[k];
            let dir = l.from.as_ref().map(|f| f.dir.clone()).unwrap_or_default();
            for &j in &again {
                let u = &mut l.items[j];
                let mut files = vec![];
                // The project's own files stay where they are (git keeps their rounds).
                for o in u.outputs.iter().filter(|o| !o.starts_with("./")) {
                    let (from, to) = (std::path::Path::new(&dir).join(o), std::path::Path::new(&dir).join(format!("round-{n}")).join(o));
                    if !dir.is_empty() && from.exists() {
                        let _ = std::fs::create_dir_all(to.parent().unwrap_or(&to));
                        if std::fs::rename(&from, &to).is_ok() {
                            files.push(format!("round-{n}/{o}"));
                        }
                    }
                }
                let (result, by) = (u.result.clone(), u.done_by.clone());
                u.rounds.push(crate::workspace::Round { n, result, by, at: now_ms(), why: if j == i { String::new() } else { why.to_string() }, files });
            }
            for &j in &again {
                let u = &mut l.items[j];
                u.state = TaskState::Todo;
                u.worker = None;
                u.done_by = None;
                u.ignored = None;
                u.skipped.clear();
                // What came of it is the round's now (kept above): this round has none yet.
                u.result.clear();
                u.files.clear();
                u.wait.clear();
                u.attempts = u.attempts.max(1);
                // The step it goes back to hears why; the rest only that it's another go.
                // It hears what it made the round before too, to do better than that.
                let before = u.rounds.last().map(|r| r.result.trim().to_string()).filter(|r| !r.is_empty()).map(|r| format!("\nWhat came of it that round: {r}")).unwrap_or_default();
                u.error = if first.contains(&j) { format!("Sent back by {}: {why}{before}", lb[i]) } else { format!("(done again: {} sent the run back){before}", lb[i]) };
            }
            // Fewer done now: counting rounds without progress starts over, or the run would
            // pause as stalled while it redoes them.
            if let Some(a) = l.auto.as_mut() {
                (a.done_seen, a.idle_wakes) = (0, 0);
            }
            l.ended = None;
            Went::Back { to, n, max }
        }
        Goto::Step { n: to } => {
            let skipped = crate::tr!("auto.skip.jump", task = lb[i], to = to + 1);
            for &j in st[here + 1..to.min(st.len())].iter().flatten() {
                skip(&mut l.items[j], &skipped);
            }
            Went::Ahead(to)
        }
        Goto::Done | Goto::Fail => {
            let ok = b.to == Goto::Done;
            end_run(l, i, ok, why);
            Went::Ended(ok)
        }
        Goto::Wait => {
            let t = &mut l.items[i];
            t.state = TaskState::Waiting;
            t.worker = None;
            t.wait = crate::tr!("auto.wait.branch");
            Went::Wait
        }
    }
}

/// The branch an agent's outcome names (case aside).
pub(super) fn outcome_branch(t: &Task, name: &str) -> Option<usize> {
    t.branches.iter().position(|b| matches!(&b.when, crate::workflows::Cond::Outcome { name: n } if n.trim().eq_ignore_ascii_case(name.trim())))
}

/// A run's line about where a branch took it.
pub(super) fn went_line(plan: &str, task: &str, went: &Went) -> String {
    match went {
        Went::Back { to, n, max } => crate::tr!("auto.back", plan = plan, task = task, to = to + 1, n = n, max = max),
        Went::Maxed(_) => crate::tr!("auto.backMax", plan = plan, task = task),
        Went::Ahead(to) => crate::tr!("auto.jump", plan = plan, task = task, to = to + 1),
        Went::Ended(true) => crate::tr!("auto.ended", plan = plan, task = task),
        Went::Ended(false) => crate::tr!("auto.endedFail", plan = plan, task = task),
        Went::Wait => crate::tr!("auto.branchWait", plan = plan, task = task),
    }
}

pub(super) fn event(t: &mut Task, by: &str, what: &str, msg: Option<String>) {
    t.log.push(TaskEvent { at: now_ms(), by: by.to_string(), what: what.to_string(), msg });
}

/// A new task, as the human or an agent gives it.
#[derive(Default)]
pub struct NewTask {
    pub text: String,
    pub goal: String,
    pub note: String,
    pub refs: String,
    pub knowledge: Vec<String>,
    pub outputs: Vec<String>,
    pub detach: bool,
    /// From a workflow: a script step's, and where the run goes from it.
    pub script: Option<crate::workflows::Script>,
    pub var: String,
    pub file: String,
    pub branches: Vec<crate::workflows::Branch>,
    /// From a workflow: who it goes to, its tie to the step before, its checks.
    pub assign: crate::workspace::Assign,
    pub rel: crate::workspace::Rel,
    pub rel_to: Option<usize>,
    pub checks: Vec<crate::workflows::Check>,
    pub retries: Option<u32>,
    pub gate: bool,
    pub timeout_m: Option<u32>,
    /// A project's task card (agents/project.rs): how it's accepted, what not to do, the paths it
    /// changes; `ver` 1 for a card that keeps versions.
    pub accept: String,
    pub forbid: String,
    pub touches: Vec<String>,
    pub ver: u32,
}

/// The human's change to a task: only what's given changes. The wording and fire-and-forget are
/// settled once it has started.
#[derive(Debug, Default, serde::Deserialize)]
pub struct TaskPatch {
    pub text: Option<String>,
    pub goal: Option<String>,
    pub note: Option<String>,
    pub refs: Option<String>,
    pub result: Option<String>,
    pub detach: Option<bool>,
    /// Who it goes to when the plan runs by itself, and its tie to the step before.
    pub assign: Option<crate::workspace::Assign>,
    pub rel: Option<crate::workspace::Rel>,
}

impl Hub {
    pub(super) fn emit_todos(&self, panel: &str) {
        let lists = self.with_ws(panel, |ws| ws.todo_lists.clone());
        // A swarm's leader may be through once its plans are (agents/project.rs, swarm_settle).
        let running = lists.iter().any(|l| l.auto.as_ref().is_some_and(|a| !a.paused)) || self.with_ws(panel, |ws| !ws.leads.is_empty());
        self.emit(json!({ "t": "ws_todos", "panel": panel, "lists": lists }));
        self.mark_dirty(panel);
        if running {
            self.kick(panel);
        }
    }

    /// Changes one plan (found by id, #number or name) and tells everyone.
    pub(super) fn with_list<R>(&self, panel: &str, list: &str, f: impl FnOnce(&mut Plan) -> Result<R, String>) -> Result<R, String> {
        let r = self.with_ws(panel, |ws| match find_list(&mut ws.todo_lists, list) {
            Some(l) => f(l),
            None => Err(format!("No plan `{list}`. Use task_plans to see them.")),
        })?;
        self.emit_todos(panel);
        Ok(r)
    }

    /// The message something happens by: the member's reply being written, else the chat's last.
    fn msg_now(&self, panel: &str, member: &str) -> Option<String> {
        self.with_ws(panel, |ws| ws.messages.iter().rev().find(|m| m.from == member && m.streaming).or(ws.messages.last()).map(|m| m.id.clone()))
    }

    pub fn todo_list_create(&self, panel: &str, name: &str, kind: PlanKind) -> Result<Plan, String> {
        let name = name.trim().to_string();
        if name.is_empty() {
            return Err("The plan needs a name.".into());
        }
        let l = self.with_ws(panel, |ws| {
            if ws.todo_lists.iter().any(|l| l.name.eq_ignore_ascii_case(&name)) {
                return Err(format!("There is already a plan named {name}."));
            }
            ws.next_list += 1;
            let l = Plan { id: crate::model::new_id(), num: ws.next_list, name, items: vec![], next_item: 0, kind, next_group: 0, v: 1, created: now_ms(), auto: None, from: None, vars: Default::default(), ended: None, lead: None };
            ws.todo_lists.push(l.clone());
            Ok(l)
        })?;
        self.emit_todos(panel);
        Ok(l)
    }

    pub fn todo_list_rename(&self, panel: &str, list: &str, name: &str) -> Result<(), String> {
        let name = name.trim().to_string();
        if name.is_empty() {
            return Err("The plan needs a name.".into());
        }
        self.with_list(panel, list, |l| {
            l.name = name;
            Ok(())
        })
    }

    pub fn todo_list_remove(&self, panel: &str, list: &str) {
        self.with_ws(panel, |ws| ws.todo_lists.retain(|l| l.id != list));
        self.emit_todos(panel);
    }

    /// Adds steps at the end of the plan: each a task, or several to run alongside.
    pub fn todo_add(&self, panel: &str, list: &str, by: &str, steps: Vec<Vec<NewTask>>) -> Result<Vec<String>, String> {
        if steps.iter().flatten().any(|t| t.text.trim().is_empty()) || steps.iter().all(|s| s.is_empty()) {
            return Err("Each task needs a title.".into());
        }
        self.with_list(panel, list, |l| {
            if l.kind == PlanKind::Todo && steps.iter().any(|s| s.len() > 1 || s.iter().any(|t| t.detach)) {
                return Err(TODO_ONLY.into());
            }
            let mut ids = vec![];
            for s in steps.into_iter().filter(|s| !s.is_empty()) {
                let group = if s.len() > 1 {
                    l.next_group += 1;
                    l.next_group
                } else {
                    0
                };
                for n in s {
                    l.next_item += 1;
                    let t = Task {
                        id: crate::model::new_id(),
                        num: l.next_item,
                        text: n.text.trim().to_string(),
                        group,
                        detach: n.detach,
                        goal: n.goal.trim().to_string(),
                        note: n.note.trim().to_string(),
                        refs: n.refs.trim().to_string(),
                        knowledge: n.knowledge.clone(),
                        outputs: n.outputs.clone(),
                        files: vec![],
                        spent: None,
                        back_to: None,
                        back_max: None,
                        backs: 0,
                        rounds: vec![],
                        hits: vec![0; n.branches.len()],
                        script: n.script.clone(),
                        var: n.var.clone(),
                        file: n.file.clone(),
                        branches: n.branches.clone(),
                        skipped: String::new(),
                        queue: String::new(),
                        result: String::new(),
                        error: String::new(),
                        ignored: None,
                        log: vec![],
                        state: TaskState::Todo,
                        worker: None,
                        by: by.to_string(),
                        done_by: None,
                        archived: false,
                        created: now_ms(),
                        assign: n.assign.clone(),
                        rel: n.rel,
                        rel_to: n.rel_to,
                        attempts: 0,
                        retries: n.retries,
                        wait: String::new(),
                        checks: n.checks.clone(),
                        gate: n.gate,
                        timeout_m: n.timeout_m,
                        ver: n.ver,
                        result_ver: None,
                        accept: n.accept.trim().to_string(),
                        forbid: n.forbid.trim().to_string(),
                        touches: n.touches.clone(),
                        ask: None,
                        channel: vec![],
                        worktree: None,
                    };
                    ids.push(t.id.clone());
                    // Above the 完成區, which stays at the end.
                    let at = l.items.iter().position(|x| x.archived).unwrap_or(l.items.len());
                    l.items.insert(at, t);
                }
            }
            let lb = labels(&l.items);
            Ok(ids.iter().filter_map(|id| l.items.iter().position(|t| &t.id == id)).map(|i| lb[i].clone()).collect())
        })
    }

    pub fn todo_update(&self, panel: &str, list: &str, item: &str, p: TaskPatch) -> Result<(), String> {
        self.with_list(panel, list, |l| {
            if l.kind == PlanKind::Todo && p.detach == Some(true) {
                return Err(TODO_ONLY.into());
            }
            let i = find_task(l, item).ok_or("No such task.")?;
            let t = &mut l.items[i];
            if (p.text.is_some() || p.detach.is_some()) && t.state != TaskState::Todo {
                return Err("It has started: its title and whether to wait for it stay as they are.".into());
            }
            if let Some(x) = p.text.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
                t.text = x;
            }
            if let Some(d) = p.detach {
                t.detach = d;
            }
            if let Some(a) = p.assign {
                t.assign = a;
            }
            if let Some(r) = p.rel {
                t.rel = r;
            }
            for (field, v) in [(&mut t.goal, p.goal), (&mut t.note, p.note), (&mut t.refs, p.refs), (&mut t.result, p.result)] {
                if let Some(v) = v {
                    *field = v.trim().to_string();
                }
            }
            Ok(())
        })
    }

    /// These tasks become one step, run alongside, where the first of them was.
    pub fn todo_group(&self, panel: &str, list: &str, ids: &[String]) -> Result<(), String> {
        self.with_list(panel, list, |l| {
            if l.kind == PlanKind::Todo {
                return Err(TODO_ONLY.into());
            }
            let at = l.items.iter().position(|t| ids.contains(&t.id)).ok_or("No such task.")?;
            let picked: Vec<Task> = l.items.iter().filter(|t| ids.contains(&t.id)).cloned().collect();
            if picked.len() < 2 {
                return Err("Pick two tasks or more.".into());
            }
            l.next_group += 1;
            let g = l.next_group;
            l.items.retain(|t| !ids.contains(&t.id));
            for (k, mut t) in picked.into_iter().enumerate() {
                t.group = g;
                l.items.insert(at + k, t);
            }
            Ok(())
        })
    }

    /// Each of these tasks leaves its step: a step of its own, right after it.
    pub fn todo_ungroup(&self, panel: &str, list: &str, ids: &[String]) -> Result<(), String> {
        self.with_list(panel, list, |l| {
            for id in ids {
                let Some(i) = l.items.iter().position(|t| &t.id == id) else { continue };
                let st = steps(&l.items);
                let s = st.iter().find(|s| s.contains(&i)).unwrap();
                if s.len() < 2 {
                    continue;
                }
                let last = *s.last().unwrap();
                let mut t = l.items.remove(i);
                t.group = 0;
                l.items.insert(last, t);
            }
            Ok(())
        })
    }

    /// The human ticks tasks done, or back to do (a todo list's; or ones they're on themselves).
    /// All of them or, if one can't be, none.
    pub fn todo_tick(&self, panel: &str, list: &str, ids: &[String], done: bool) -> Result<(), String> {
        self.with_list(panel, list, |l| {
            // Steps the human wrote, not running by themselves, tick off by hand like a todo list.
            let by_hand = l.kind == PlanKind::Todo || (l.from.is_none() && !l.auto.as_ref().is_some_and(|a| !a.paused));
            let at = ids.iter().map(|id| l.items.iter().position(|t| &t.id == id).ok_or("No such task.")).collect::<Result<Vec<_>, _>>()?;
            for &i in &at {
                let t = &l.items[i];
                if !by_hand && t.worker.as_deref() != Some("you") && done {
                    return Err("A workflow's tasks are done by whoever takes them: take it yourself first.".into());
                }
                if t.state == TaskState::Doing && t.worker.as_deref() != Some("you") {
                    return Err(format!("An agent is on \"{}\".", t.text));
                }
            }
            for i in at {
                let t = &mut l.items[i];
                t.worker = None;
                if done && t.state != TaskState::Done {
                    t.state = TaskState::Done;
                    t.done_by = Some("you".into());
                    event(t, "you", "done", None);
                } else if !done && t.state == TaskState::Done {
                    t.state = TaskState::Todo;
                    t.done_by = None;
                    event(t, "you", "reopen", None);
                }
            }
            Ok(())
        })
    }

    /// A todo list's tasks put away in its 完成區 (done, or not to be done), or taken out again to
    /// `index` among the rest (a task not done not above the ones started). All or none.
    pub fn todo_archive(&self, panel: &str, list: &str, ids: &[String], put: bool, index: Option<usize>) -> Result<(), String> {
        self.with_list(panel, list, |l| {
            if l.kind != PlanKind::Todo {
                return Err("Only a todo list has a 完成區.".into());
            }
            if ids.iter().any(|id| !l.items.iter().any(|t| &t.id == id)) {
                return Err("No such task.".into());
            }
            if put {
                if let Some(t) = l.items.iter().find(|t| ids.contains(&t.id) && t.state == TaskState::Doing) {
                    return Err(format!("Someone is on \"{}\": it can't be put away.", t.text));
                }
            }
            let (mut moved, rest): (Vec<Task>, Vec<Task>) = std::mem::take(&mut l.items).into_iter().partition(|t| ids.contains(&t.id) && t.archived != put);
            l.items = rest;
            for t in moved.iter_mut() {
                t.archived = put;
                event(t, "you", if put { "archive" } else { "unarchive" }, None);
            }
            let active = l.items.iter().filter(|t| !t.archived).count();
            if put {
                // At the end of the 完成區.
                l.items.extend(moved);
            } else {
                let first = l.items.iter().position(|t| t.state == TaskState::Todo && !t.archived).unwrap_or(active);
                let mut at = index.unwrap_or(active).min(active);
                for t in moved {
                    if t.state == TaskState::Todo {
                        at = at.max(first);
                    }
                    l.items.insert(at, t);
                    at += 1;
                }
            }
            Ok(())
        })
    }

    /// The human takes a task to do it themselves (agents then leave it), or lets it go.
    pub fn todo_hold(&self, panel: &str, list: &str, item: &str, on: bool) -> Result<(), String> {
        self.with_list(panel, list, |l| {
            let i = find_task(l, item).ok_or("No such task.")?;
            let t = &mut l.items[i];
            match (on, t.state, t.worker.as_deref()) {
                (true, TaskState::Doing, Some(w)) if w != "you" => Err("An agent is on it.".into()),
                (true, TaskState::Done, _) => Err("It's done.".into()),
                (true, _, _) => {
                    t.state = TaskState::Doing;
                    t.worker = Some("you".into());
                    event(t, "you", "claim", None);
                    Ok(())
                }
                (false, TaskState::Doing, Some("you")) => {
                    t.state = TaskState::Todo;
                    t.worker = None;
                    event(t, "you", "release", None);
                    Ok(())
                }
                (false, _, _) => Ok(()),
            }
        })
    }

    /// A todo list's task, dragged to `index` (in the list without it): only one not started, and
    /// not above the ones that have.
    pub fn todo_move(&self, panel: &str, list: &str, item: &str, index: usize) -> Result<(), String> {
        self.with_list(panel, list, |l| {
            if l.kind != PlanKind::Todo {
                return Err("Use todo_place for a workflow.".into());
            }
            let from = l.items.iter().position(|t| t.id == item).ok_or("No such task.")?;
            if l.items[from].state != TaskState::Todo {
                return Err("It has started: it stays where it is.".into());
            }
            if l.items[from].archived {
                return Err("It's put away: take it out first.".into());
            }
            let t = l.items.remove(from);
            let active = l.items.iter().filter(|t| !t.archived).count();
            let first = l.items.iter().position(|t| t.state == TaskState::Todo && !t.archived).unwrap_or(active);
            l.items.insert(index.clamp(first.min(active), active), t);
            Ok(())
        })
    }

    /// A workflow's task, dragged before it has started: into step `step`'s group at `into`, or as
    /// a step of its own before step `step` (past the end: the last). Places are as they were
    /// before it was taken out.
    pub fn todo_place(&self, panel: &str, list: &str, item: &str, step: usize, into: Option<usize>) -> Result<(), String> {
        self.with_list(panel, list, |l| {
            if l.kind != PlanKind::Workflow {
                return Err("Use todo_move for a todo list.".into());
            }
            if started(&l.items) {
                return Err("The workflow has started: its order stays as it is.".into());
            }
            let from = l.items.iter().position(|t| t.id == item).ok_or("No such task.")?;
            let mut st: Vec<Vec<Option<Task>>> = steps(&l.items).iter().map(|s| s.iter().map(|&i| Some(l.items[i].clone())).collect()).collect();
            let t = st.iter_mut().flatten().find(|x| x.as_ref().is_some_and(|x| x.id == l.items[from].id)).and_then(Option::take).unwrap();
            match into {
                Some(k) if step < st.len() && st[step].len() > 1 => {
                    let at = k.min(st[step].len());
                    st[step].insert(at, Some(t))
                }
                _ => st.insert(step.min(st.len()), vec![Some(t)]),
            }
            // The steps again, each group a group of its own.
            l.items.clear();
            for s in st.into_iter().map(|s| s.into_iter().flatten().collect::<Vec<_>>()).filter(|s| !s.is_empty()) {
                let g = if s.len() > 1 {
                    l.next_group += 1;
                    l.next_group
                } else {
                    0
                };
                l.items.extend(s.into_iter().map(|mut t| {
                    t.group = g;
                    t
                }));
            }
            Ok(())
        })
    }

    /// Deletes tasks, except ones an agent is on.
    pub fn todo_remove(&self, panel: &str, list: &str, ids: &[String]) -> Result<(), String> {
        self.with_list(panel, list, |l| {
            l.items.retain(|t| !ids.contains(&t.id) || t.state == TaskState::Doing);
            Ok(())
        })
    }

    /// An agent takes tasks out of a plan that haven't started: the steps after move up, and what
    /// may send the run back to a later step follows them; one that may send it back to a step
    /// removed whole keeps it from going.
    pub fn todo_remove_planned(&self, panel: &str, list: &str, keys: &[String]) -> Result<Vec<String>, String> {
        let coming = self.with_ws(panel, |ws| find_list(&mut ws.todo_lists, list).map(|l| super::auto::on_way(&[l.id.clone()]))).unwrap_or_default();
        self.with_list(panel, list, |l| {
            let lb = labels(&l.items);
            let mut idx: Vec<usize> = vec![];
            for k in keys {
                let i = find_task(l, k).ok_or_else(|| format!("No task `{k}` in that plan."))?;
                let t = &l.items[i];
                if t.state != TaskState::Todo || t.archived || t.worker.is_some() || coming.contains(&t.id) {
                    return Err(format!("{} \"{}\" has started (or is through, or a worker is starting on it): only tasks not started yet can be removed.", lb[i], t.text));
                }
                if !idx.contains(&i) {
                    idx.push(i);
                }
            }
            // Steps removed whole (by place, from 0): the later ones move up by as many.
            let whole: Vec<usize> = steps(&l.items).iter().enumerate().filter(|(_, s)| s.iter().all(|i| idx.contains(i))).map(|(n, _)| n).collect();
            for (i, t) in l.items.iter().enumerate().filter(|(i, _)| !idx.contains(i)) {
                let back = t.branches.iter().filter_map(|b| match b.to { crate::workflows::Goto::Step { n } => Some(n), _ => None }).chain(t.back_to);
                if let Some(n) = back.into_iter().find(|n| whole.contains(n)) {
                    return Err(format!("{} \"{}\" may send the run back to step {}: remove it too, or keep a task in that step.", lb[i], t.text, n + 1));
                }
            }
            let shift = |n: usize| n - whole.iter().filter(|&&w| w < n).count();
            for t in l.items.iter_mut() {
                for b in t.branches.iter_mut() {
                    if let crate::workflows::Goto::Step { n } = &mut b.to {
                        *n = shift(*n);
                    }
                }
                if let Some(n) = t.back_to.as_mut() {
                    *n = shift(*n);
                }
            }
            let names = idx.iter().map(|&i| format!("{} \"{}\"", lb[i], l.items[i].text)).collect();
            let mut k = 0;
            l.items.retain(|_| {
                k += 1;
                !idx.contains(&(k - 1))
            });
            Ok(names)
        })
    }

    /// Lets a failed task go, so the plan goes on.
    pub fn todo_ignore(&self, panel: &str, list: &str, item: &str, by: &str, why: &str) -> Result<String, String> {
        let msg = self.msg_now(panel, by);
        self.with_list(panel, list, |l| {
            let i = find_task(l, item).ok_or("No such task.")?;
            let lb = labels(&l.items)[i].clone();
            let t = &mut l.items[i];
            if t.state != TaskState::Failed || t.ignored.is_some() {
                return Err(format!("{lb} hasn't failed: there is nothing to ignore."));
            }
            t.ignored = Some(Ignored { by: by.to_string(), why: why.trim().to_string() });
            event(t, by, "ignore", msg);
            Ok(lb)
        })
    }

    /// An agent went away (its process ended, or it left the chat): what it was on is free again.
    pub(super) fn todo_release_all(&self, panel: &str, member: &str) {
        let freed = self.with_ws(panel, |ws| {
            let mut n = 0;
            for t in ws.todo_lists.iter_mut().flat_map(|l| l.items.iter_mut()) {
                if t.state == TaskState::Doing && t.worker.as_deref() == Some(member) {
                    t.state = TaskState::Todo;
                    t.worker = None;
                    event(t, member, "interrupted", None);
                    n += 1;
                }
            }
            n
        });
        if freed > 0 {
            self.emit_todos(panel);
        }
    }

    /// The plans as agents read them: where each one is, and each task's state.
    /// The chat's plans as the agents read them, each by its id (JSON: `[[id, text], …]`), so a
    /// member is told only the ones that changed. A plan all through is one line.
    pub(super) fn todo_text(&self, panel: &str) -> String {
        let lists = self.with_ws(panel, |ws| ws.todo_lists.clone());
        let each: Vec<(String, String)> = lists
            .iter()
            .map(|l| {
                let done = !l.items.is_empty() && l.auto.is_none() && l.items.iter().all(|t| through(t) || t.archived);
                let text = if done { format!("Plan #{} \"{}\": done, every task through (task_read reads it).", l.num, l.name) } else { self.list_text(panel, l, false) };
                (l.id.clone(), text)
            })
            .collect();
        if each.is_empty() { String::new() } else { serde_json::to_string(&each).unwrap_or_default() }
    }

    fn who(&self, panel: &str, m: &str) -> String {
        if m == "you" {
            "the human".to_string()
        } else {
            format!("@{}", self.alias_of(panel, m).unwrap_or_else(|| "agent".into()))
        }
    }

    fn list_text(&self, panel: &str, l: &Plan, all: bool) -> String {
        let st = steps(&l.items);
        let lb = labels(&l.items);
        let open = open_step(&l.items, &st);
        let todo = l.kind == PlanKind::Todo;
        let here: Vec<String> = self.with_ws(panel, |ws| ws.members.iter().map(|m| m.id.clone()).collect());
        let mut out = format!(
            "Plan #{} \"{}\", {} ({} done). ",
            l.num,
            l.name,
            if todo { "a todo list: one task at a time, in order" } else { "a workflow" },
            progress(l)
        );
        out.push_str(&if l.items.is_empty() {
            "No tasks yet.".to_string()
        } else if open == st.len() {
            "Everything is through.".to_string()
        } else if todo {
            format!("Next: task {}.", open + 1)
        } else {
            format!("Open now: step {} (and the don't-wait tasks before it).", open + 1)
        });
        if let Some(i) = stopper(&l.items) {
            let t = &l.items[i];
            out.push_str(&format!(
                "\nSTOPPED: {} \"{}\" failed: {}. Nothing new may start until it is done after all (task_claim it) or let go (task_ignore, saying why).",
                lb[i], t.text, t.error
            ));
        }
        for s in &st {
            if s.len() > 1 {
                out.push_str(&format!("\n  {} — {} tasks, alongside:", lb[s[0]].split('.').next().unwrap_or(""), s.len()));
            }
            for &i in s {
                let t = &l.items[i];
                let mark = match (t.state, t.ignored.is_some()) {
                    (TaskState::Todo, _) => "[ ]",
                    (TaskState::Doing, _) => "[~]",
                    (TaskState::Done, _) => "[x]",
                    (TaskState::Failed, false) => "[!]",
                    (TaskState::Failed, true) => "[-]",
                    (TaskState::Waiting, _) => "[?]",
                    (TaskState::Review, _) => "[r]",
                };
                out.push_str(&format!("\n  {} {mark} {}", lb[i], t.text));
                if let Assign::Member(m) = &t.assign {
                    if here.contains(m) {
                        out.push_str(&format!(" → {}", self.who(panel, m)));
                    } else {
                        out.push_str(&format!(" — was for {}, who left: anyone may take it", self.who(panel, m)));
                    }
                }
                // A step that may send the run back: to where, how often so far. (An outcome that
                // jumps ahead isn't one: `go` takes only a step not after this one as going back.)
                let at = st.iter().position(|s| s.contains(&i)).unwrap_or(0);
                for (k, b) in t.branches.iter().enumerate() {
                    if let (crate::workflows::Cond::Outcome { .. }, crate::workflows::Goto::Step { n }) = (&b.when, &b.to) {
                        if *n > at {
                            continue;
                        }
                        out.push_str(&format!(" — may send back to {} ({} of {} times used)", n + 1, t.hits.get(k).copied().unwrap_or(0), b.max.unwrap_or(crate::workflows::BACK_MAX)));
                    }
                }
                if t.rel == Rel::Other {
                    out.push_str(" — not by whoever did the step before");
                }
                if t.detach {
                    out.push_str(" — don't wait for it");
                }
                match t.state {
                    TaskState::Doing => {
                        out.push_str(&format!(" — {} is on it", self.who(panel, t.worker.as_deref().unwrap_or(""))));
                        if !t.error.is_empty() {
                            out.push_str(&format!(" — {}", t.error.lines().next().unwrap_or("")));
                        }
                    }
                    TaskState::Done => out.push_str(&format!(" — done by {}", self.who(panel, t.done_by.as_deref().unwrap_or("")))),
                    TaskState::Failed => {
                        out.push_str(&format!(" — failed: {}", t.error));
                        if let Some(g) = &t.ignored {
                            out.push_str(&format!(" (ignored by {}{})", self.who(panel, &g.by), if g.why.is_empty() { String::new() } else { format!(": {}", g.why) }));
                        }
                    }
                    TaskState::Waiting => out.push_str(&format!(" — {} is on it, waiting for the human: {}", self.who(panel, t.worker.as_deref().unwrap_or("")), t.wait)),
                    TaskState::Review => out.push_str(&format!(" — handed in by {}, to be reviewed (task_review)", self.who(panel, t.worker.as_deref().unwrap_or("")))),
                    TaskState::Todo if !t.error.is_empty() => out.push_str(&format!(" — {}", t.error.lines().next().unwrap_or(""))),
                    TaskState::Todo => {}
                }
                // The cards go with task_read only: every turn would otherwise carry them all.
                // Why it is done again, also once taken: its author reads the card after task_claim.
                let again = if matches!(t.state, TaskState::Todo | TaskState::Doing) { t.error.clone() } else { String::new() };
                let ver = if t.ver > 0 { format!("{}", t.ver) } else { String::new() };
                let touches = t.touches.join(", ");
                let parts = [("card version", &ver), ("goal", &t.goal), ("accepted when", &t.accept), ("must not", &t.forbid), ("touches", &touches), ("how", &t.note), ("references", &t.refs), ("result", &t.result), ("sent back", &again)];
                if all {
                    for (name, v) in parts.iter().filter(|(_, v)| !v.is_empty()) {
                        out.push_str(&format!("\n      {name}:\n{}", v.lines().map(|l| format!("      | {l}")).collect::<Vec<_>>().join("\n")));
                    }
                } else if parts.iter().any(|(_, v)| !v.is_empty()) {
                    out.push_str(" — has a card (task_read shows it)");
                }
            }
        }
        let away: Vec<&Task> = l.items.iter().filter(|t| t.archived).collect();
        if !away.is_empty() {
            out.push_str("\n  Put away by the human (done, or not to be done; nobody waits for them, don't take them):");
            for t in away {
                out.push_str(&format!("\n  - {} {}", if t.state == TaskState::Done { "[x]" } else { "[-]" }, t.text));
            }
        }
        out
    }

    /// The `task_*` MCP tools.
    pub fn todo_tool(self: &std::sync::Arc<Self>, panel: &str, member: &str, name: &str, args: &Value) -> Result<String, String> {
        if let Some(r) = self.project_tool(panel, member, name, args) {
            return r;
        }
        let s = |k: &str| args[k].as_str().unwrap_or("").trim().to_string();
        let list = s("plan");
        let item = s("task");
        let result = match name {
            "task_plans" => {
                let lists = self.with_ws(panel, |ws| ws.todo_lists.clone());
                return Ok(if lists.is_empty() {
                    "No plans in this chat yet. task_add with a new plan name starts one.".into()
                } else {
                    lists.iter().map(|l| format!("#{} \"{}\" ({} done)", l.num, l.name, progress(l))).collect::<Vec<_>>().join("\n")
                });
            }
            "task_read" => {
                let l = self.with_ws(panel, |ws| find_list(&mut ws.todo_lists, &list).cloned()).ok_or_else(|| format!("No plan `{list}`. Use task_plans to see them."))?;
                return Ok(self.list_text(panel, &l, true));
            }
            "task_add" => {
                if list.is_empty() {
                    return Err("Say which plan (its name, or a new name to start one).".into());
                }
                // Who a task goes to, by alias: an agent of this chat, or an error naming them.
                let agents: Vec<(String, String)> = self.with_ws(panel, |ws| ws.members.iter().map(|m| (m.alias.clone(), m.id.clone())).collect());
                // Project mode: the project agent's cards go to workers of their own (its own model
                // unless `worker` says), keep versions, and are restarted when they stall.
                let proj = self.project_role(panel, member) == super::project::Role::Agent;
                let own_pick = self.with_ws(panel, |ws| ws.members.iter().find(|m| m.id == member).map(super::auto::pick_of)).unwrap_or_default();
                // Steps the plan has before these: a task may send the run back to one of those or
                // to an earlier one of these, by the number task_read shows.
                let had = self.with_ws(panel, |ws| find_list(&mut ws.todo_lists, &list).map(|l| steps(&l.items).len())).unwrap_or(0);
                let back = |v: &Value, at: usize| -> Result<Vec<crate::workflows::Branch>, String> {
                    let Some(to) = v.get("back_to").filter(|x| !x.is_null()) else { return Ok(vec![]) };
                    let to = to.as_u64().filter(|&n| n >= 1 && (n as usize) <= at).ok_or_else(|| {
                        format!("\"{}\": back_to must be the number of an earlier step (1–{at}), as task_read shows it.", v["title"].as_str().unwrap_or(""))
                    })?;
                    let max = match v.get("back_max").filter(|x| !x.is_null()) {
                        None => PLAN_BACK_MAX,
                        Some(m) => m.as_u64().and_then(|m| u32::try_from(m).ok()).filter(|&m| m <= PLAN_BACK_MOST).ok_or_else(|| format!("\"{}\": back_max must be a whole number from 0 to {PLAN_BACK_MOST}.", v["title"].as_str().unwrap_or("")))?,
                    };
                    Ok(vec![crate::workflows::Branch { when: crate::workflows::Cond::Outcome { name: crate::tr!("wf.backOutcome") }, to: crate::workflows::Goto::Step { n: to as usize - 1 }, max: Some(max) }])
                };
                let task = |v: &Value, at: usize| -> Result<NewTask, String> {
                    let assign = match v["assign"].as_str().map(|a| a.trim().trim_start_matches('@')).filter(|a| !a.is_empty()) {
                        None if proj => match v["worker"].as_str().map(str::trim).filter(|w| !w.is_empty()) {
                            None => Assign::Agent(own_pick.clone()),
                            Some(w) => self.worker_pick(w, member)?,
                        },
                        None => Assign::Anyone,
                        Some(a) => match agents.iter().find(|(alias, _)| alias.eq_ignore_ascii_case(a)) {
                            Some((_, id)) => Assign::Member(id.clone()),
                            None => return Err(format!("No agent `@{a}` in this chat. Its agents: {}.", agents.iter().map(|(alias, _)| format!("@{alias}")).collect::<Vec<_>>().join(", "))),
                        },
                    };
                    Ok(NewTask {
                        text: v["title"].as_str().unwrap_or("").to_string(),
                        goal: v["goal"].as_str().unwrap_or("").to_string(),
                        note: v["how"].as_str().unwrap_or("").to_string(),
                        refs: v["references"].as_str().unwrap_or("").to_string(),
                        detach: v["dont_wait"].as_bool().unwrap_or(false),
                        assign,
                        rel: if v["not_by_previous"].as_bool().unwrap_or(false) { Rel::Other } else { Rel::Any },
                        branches: back(v, at)?,
                        accept: v["accept"].as_str().unwrap_or("").to_string(),
                        forbid: v["forbid"].as_str().unwrap_or("").to_string(),
                        touches: v["touches"].as_array().map(|a| a.iter().filter_map(|x| x.as_str()).map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()).unwrap_or_default(),
                        ver: if proj { 1 } else { 0 },
                        timeout_m: proj.then_some(super::project::stall_min()),
                        ..Default::default()
                    })
                };
                let steps: Vec<Vec<NewTask>> = args["steps"]
                    .as_array()
                    .ok_or("Give `steps`: each a task, or a list of tasks to run alongside.")?
                    .iter()
                    .enumerate()
                    .map(|(k, s)| match s.as_array() {
                        Some(a) => a.iter().map(|v| task(v, had + k)).collect::<Result<Vec<_>, _>>(),
                        None => task(s, had + k).map(|t| vec![t]),
                    })
                    .collect::<Result<_, _>>()?;
                // Two agents laying out the same plan at once: the second finds the first's tasks there.
                let dup = self.with_ws(panel, |ws| {
                    let l = find_list(&mut ws.todo_lists, &list)?;
                    let lb = labels(&l.items);
                    let same = |t: &Task| steps.iter().flatten().any(|n| n.text.trim().eq_ignore_ascii_case(t.text.trim()));
                    let found: Vec<String> = l.items.iter().enumerate().filter(|(_, t)| !through(t) && same(t)).map(|(i, t)| format!("{} \"{}\"", lb[i], t.text)).collect();
                    (!found.is_empty()).then(|| found.join(", "))
                });
                if let Some(found) = dup {
                    return Err(format!("Already in the plan: {found}. Someone laid these out: take them with task_claim instead; add only tasks that are new."));
                }
                if self.with_ws(panel, |ws| find_list(&mut ws.todo_lists, &list).is_none()) {
                    let kind = match s("kind").as_str() {
                        "todo" => PlanKind::Todo,
                        "workflow" => PlanKind::Workflow,
                        _ => return Err("A new plan needs a `kind`: \"todo\" (one task at a time, in order) or \"workflow\" (steps; a step's tasks alongside). Use the one the human asked for.".into()),
                    };
                    self.todo_list_create(panel, &list, kind)?;
                }
                let added = self.todo_add(panel, &list, member, steps)?;
                if proj {
                    self.swarm_claim(panel, &list, member);
                }
                // Project mode: laid out is queued; Recursion hands it out (unless the human paused it).
                if proj && args["run"].as_bool() != Some(false) {
                    let running = self.with_ws(panel, |ws| find_list(&mut ws.todo_lists, &list).map(|l| l.auto.is_some()));
                    if running == Some(false) {
                        let alias = self.alias_of(panel, member).unwrap_or_default();
                        let _ = self.plan_auto_said(panel, &list, true, Some((member, &alias)));
                    }
                    return Ok(format!("Added {} to \"{list}\": queued, Recursion hands each task to a worker of its own as it may start (one at a time where their paths overlap). You are woken when a worker asks something or hands a task in.", added.join(", ")));
                }
                format!("Added {} to \"{list}\".", added.join(", "))
            }
            "task_claim" => {
                let msg = self.msg_now(panel, member);
                let aliases: Vec<(String, String)> = self.with_ws(panel, |ws| ws.members.iter().map(|m| (m.id.clone(), m.alias.clone())).collect());
                let own = self.with_ws(panel, |ws| ws.members.iter().find(|m| m.id == member).and_then(|m| m.temp_run.clone()));
                let r = self.with_list(panel, &list, |l| {
                    let i = find_task(l, &item).ok_or_else(|| format!("No task `{item}` in that plan."))?;
                    let st = steps(&l.items);
                    let lb = labels(&l.items);
                    let open = open_step(&l.items, &st);
                    let at = st.iter().position(|s| s.contains(&i)).unwrap();
                    let stop = stopper(&l.items);
                    let t = &l.items[i];
                    if t.archived {
                        return Err(format!("\"{}\" is put away: it's not to be done.", t.text));
                    }
                    match (t.state, t.worker.clone()) {
                        (TaskState::Done, _) => return Err(format!("{} is already done.", lb[i])),
                        (TaskState::Doing, Some(w)) if w != member => return Ok(Err(w)),
                        (TaskState::Doing, _) => return Ok(Ok(lb[i].clone())),
                        (TaskState::Failed, _) if t.ignored.is_some() => return Err(format!("{} failed and was let go: it is not to be done.", lb[i])),
                        _ => {}
                    }
                    if let Some(f) = stop.filter(|&f| f != i) {
                        return Err(format!(
                            "The plan is stopped: {} \"{}\" failed ({}). Nothing new starts until it is done after all (task_claim it) or let go (task_ignore, saying why).",
                            lb[f], l.items[f].text, l.items[f].error
                        ));
                    }
                    if at > open {
                        let waiting: Vec<String> = st[open].iter().filter(|&&j| !l.items[j].detach && !through(&l.items[j])).map(|&j| lb[j].clone()).collect();
                        return Err(if l.kind == PlanKind::Todo {
                            format!("{} can't start yet: this todo list goes one task at a time, in order, and {} isn't done.", lb[i], open + 1)
                        } else {
                            format!("{} can't start yet: step {} isn't through ({} still to finish). Take a task of step {} instead.", lb[i], open + 1, waiting.join(", "), open + 1)
                        });
                    }
                    run_claim_ok(l, i, member, own.as_deref())?;
                    plain_claim_ok(l, i, at, &st, member, |id| aliases.iter().find(|(m, _)| m == id).map(|(_, a)| format!("@{a}")))?;
                    let t = &mut l.items[i];
                    t.state = TaskState::Doing;
                    t.worker = Some(member.to_string());
                    event(t, member, "claim", msg);
                    Ok(Ok(lb[i].clone()))
                })?;
                match r {
                    Ok(lb) => format!("{lb} is yours. When it's finished, task_done with what came of it; if you can't do it, task_fail saying why; or task_release to let it go."),
                    Err(w) => return Err(format!("It is taken: {} is on it. Pick another task.", self.who(panel, &w))),
                }
            }
            "task_write" => {
                let p = TaskPatch {
                    goal: args["goal"].as_str().map(str::to_string),
                    note: args["how"].as_str().map(str::to_string),
                    refs: args["references"].as_str().map(str::to_string),
                    ..Default::default()
                };
                self.todo_update(panel, &list, &item, p)?;
                format!("{item}'s card saved.")
            }
            "task_done" | "task_fail" | "task_release" => {
                let done = name == "task_done";
                let fail = name == "task_fail";
                let text = s(if done { "result" } else { "reason" });
                if (done || fail) && text.is_empty() {
                    return Err(if done { "Say what came of it in `result`: what you made or found, and where it is." } else { "Say why in `reason`." }.into());
                }
                let msg = self.msg_now(panel, member);
                let mut checking = false;
                let mut gated: Option<(String, String, String)> = None;
                let mut branched: Option<(String, String, String, Went)> = None;
                let lb = self.with_list(panel, &list, |l| {
                    let i = find_task(l, &item).ok_or_else(|| format!("No task `{item}` in that plan."))?;
                    let lb = labels(&l.items)[i].clone();
                    let t = &mut l.items[i];
                    if t.state != TaskState::Doing || t.worker.as_deref() != Some(member) {
                        return Err(format!("{lb} isn't yours: take it with task_claim first."));
                    }
                    // The files it says it made: shown on the run, handed to the steps after.
                    if done {
                        t.files = args["files"].as_array().map(|a| a.iter().filter_map(|f| f.as_str()).map(|f| f.trim().to_string()).filter(|f| !f.is_empty()).collect()).unwrap_or_default();
                    }
                    // Kept before branches: a step that may send the run back has that as a branch.
                    if let (true, Some(n)) = (t.branches.is_empty(), t.back_to.take()) {
                        t.branches.push(crate::workflows::Branch { when: crate::workflows::Cond::Outcome { name: crate::tr!("wf.backOutcome") }, to: crate::workflows::Goto::Step { n }, max: t.back_max.take() });
                        t.hits = vec![t.backs];
                    }
                    // An outcome its workflow gives it (or `back`, the first that goes back): the run
                    // goes that way at once, its checks and gate aside (it didn't finish as usual).
                    let named = args["outcome"].as_str().map(str::trim).filter(|o| !o.is_empty()).map(str::to_string);
                    let back = args["back"].as_bool() == Some(true);
                    if done && (named.is_some() || back) {
                        let k = match &named {
                            Some(o) => outcome_branch(t, o),
                            None => t.branches.iter().position(|b| matches!(b.when, crate::workflows::Cond::Outcome { .. }) && matches!(b.to, crate::workflows::Goto::Step { .. })),
                        };
                        let Some(k) = k else {
                            let have: Vec<String> = t.branches.iter().filter_map(|b| match &b.when { crate::workflows::Cond::Outcome { name } => Some(format!("\"{name}\"")), _ => None }).collect();
                            return Err(if have.is_empty() { format!("{lb} has no outcomes to pick: finish it without `outcome`.") } else { format!("{lb}'s outcomes are {}: pick one of them, or leave `outcome` out to finish it as usual.", have.join(", ")) });
                        };
                        let to = match t.branches[k].to { crate::workflows::Goto::Step { n } => Some(n), _ => None };
                        t.worker = None;
                        t.state = TaskState::Done;
                        t.done_by = Some(member.to_string());
                        t.result = text.clone();
                        t.error.clear();
                        let back = to.is_some_and(|n| n <= steps(&l.items).iter().position(|s| s.contains(&i)).unwrap_or(0));
                        event(&mut l.items[i], member, if back { "back" } else { "branch" }, msg);
                        let went = go(l, i, k, &text);
                        branched = Some((l.id.clone(), l.name.clone(), format!("{lb}「{}」", crate::workflows::fill_vars(&l.items[i].text, &l.vars)), went));
                        return Ok(lb);
                    }
                    // Failed, with a way out for that: it is let go, and the run goes that way.
                    if fail {
                        if let Some(k) = t.branches.iter().position(|b| b.when == crate::workflows::Cond::Failed) {
                            t.worker = None;
                            t.state = TaskState::Failed;
                            t.error = text.clone();
                            t.ignored = Some(Ignored { by: "auto".into(), why: crate::tr!("auto.failBranch") });
                            event(t, member, "fail", msg);
                            let went = go(l, i, k, &text);
                            branched = Some((l.id.clone(), l.name.clone(), format!("{lb}「{}」", crate::workflows::fill_vars(&l.items[i].text, &l.vars)), went));
                            return Ok(lb);
                        }
                    }
                    // It has checks (from its workflow), or rules to judge where the run goes: done
                    // once they pass, then on by the rule that holds (agents/auto.rs).
                    if done && (!t.checks.is_empty() || t.branches.iter().any(|b| matches!(b.when, crate::workflows::Cond::Rule { .. }))) {
                        t.result = text.clone();
                        event(t, member, "check", msg);
                        checking = true;
                        return Ok(lb);
                    }
                    t.worker = None;
                    // A gate: done by its agent, it waits for the human to pass it.
                    if done && t.gate {
                        t.state = TaskState::Waiting;
                        t.done_by = Some(member.to_string());
                        t.result = text.clone();
                        t.error.clear();
                        t.wait = crate::tr!("auto.wait.gate");
                        event(t, member, "gate", msg);
                        gated = Some((l.id.clone(), l.name.clone(), format!("{lb}「{}」", l.items[i].text)));
                        return Ok(lb);
                    }
                    if done {
                        t.state = TaskState::Done;
                        t.done_by = Some(member.to_string());
                        t.result = text.clone();
                        t.error.clear();
                        // Finished as usual: "其他", when the step has one.
                        if let Some(k) = t.branches.iter().position(|b| b.when == crate::workflows::Cond::Else) {
                            event(t, member, "done", msg);
                            let went = go(l, i, k, &text);
                            branched = Some((l.id.clone(), l.name.clone(), format!("{lb}「{}」", crate::workflows::fill_vars(&l.items[i].text, &l.vars)), went));
                            return Ok(lb);
                        }
                    } else if fail {
                        t.state = TaskState::Failed;
                        t.error = text.clone();
                        t.ignored = None;
                    } else {
                        t.state = TaskState::Todo;
                    }
                    event(t, member, if done { "done" } else if fail { "fail" } else { "release" }, msg);
                    Ok(lb)
                })?;
                if done || fail {
                    let title = self.with_ws(panel, |ws| find_list(&mut ws.todo_lists, &list).and_then(|l| find_task(l, &item).map(|i| l.items[i].text.clone()))).unwrap_or_default();
                    let at = vec![self.last_seq(panel)];
                    self.remember(panel, member, if done { "task_done" } else { "task_failed" }, &title, &text, at);
                }
                if let Some((id, plan, task, went)) = branched {
                    self.run_line(panel, &id, Some(task.clone()), went_line(&plan, &task, &went));
                    self.kick(panel);
                    match went {
                        Went::Back { to, n, max } => format!("{lb} sent the run back to step {} ({n} of {max} times): those steps are done again, told why.", to + 1),
                        Went::Maxed(_) => format!("{lb} has sent the run back as many times as it may: the human decides now."),
                        Went::Ahead(to) => format!("{lb} done: the run goes on at step {}.", to + 1),
                        Went::Ended(ok) => format!("{lb} done: the run is over ({}).", if ok { "done" } else { "failed" }),
                        Went::Wait => format!("{lb}: the human decides how the run goes on."),
                    }
                } else if let Some((id, plan, task)) = gated {
                    self.run_line(panel, &id, Some(task.clone()), crate::tr!("auto.gate", plan = plan, task = task));
                    format!("{lb} done: the human looks it over before the plan goes on. Nothing more to do on it unless it comes back to you.")
                } else if checking {
                    self.kick(panel);
                    format!("{lb}: checking it now. You'll be told if a check doesn't pass; then fix it and task_done again.")
                } else if fail {
                    format!("{lb} failed. The plan stops here until it is done after all or someone lets it go.")
                } else {
                    format!("{lb} {}.", if done { "done" } else { "released" })
                }
            }
            "task_run" => {
                let on = args["on"].as_bool().ok_or("Say `on`: true to set the plan running by itself, false to pause it.")?;
                let alias = self.alias_of(panel, member).unwrap_or_else(|| "agent".into());
                if let Some(same) = self.plan_auto_said(panel, &list, on, Some((member, &alias)))? {
                    same
                } else if on && self.auto_off.load(std::sync::atomic::Ordering::Relaxed) {
                    "Set to run by itself, but the human has paused all running by itself (Home's switch): nobody is woken for it until they turn that back on. Say so in the chat if it matters; don't wait on it.".to_string()
                } else if on {
                    "It runs by itself now: Recursion hands each open task to the agent it is for (or whoever fits) and wakes them, step by step. Nothing more to do here.".to_string()
                } else {
                    "Paused: nobody new is woken for it until it is set running again.".to_string()
                }
            }
            "task_remove" => {
                let mut keys: Vec<String> = args["tasks"].as_array().map(|a| a.iter().filter_map(|v| v.as_str()).map(|v| v.trim().to_string()).filter(|v| !v.is_empty()).collect()).unwrap_or_default();
                if keys.is_empty() && !item.is_empty() {
                    keys.push(item.clone());
                }
                if keys.is_empty() {
                    return Err("Say which tasks in `tasks`, by their places as task_read shows them.".into());
                }
                let gone = self.todo_remove_planned(panel, &list, &keys)?;
                format!("Removed {}. The tasks after are numbered again: task_read shows them.", gone.join(", "))
            }
            "task_ignore" => {
                let why = s("why");
                if why.is_empty() {
                    return Err("Say in `why` why it's all right to go on without it.".into());
                }
                let lb = self.todo_ignore(panel, &list, &item, member, &why)?;
                format!("{lb} let go: the plan goes on.")
            }
            _ => return Err(format!("Unknown tool {name}")),
        };
        // It made this change itself: no need to tell it the plans changed.
        let text = self.todo_text(panel);
        self.rt(panel, |r| r.todos_seen.insert(member.to_string(), text));
        Ok(result)
    }
}

const TODO_ONLY: &str = "This plan is a todo list: one task at a time, in order. Give each task as a step of its own, none dont_wait.";

pub fn tools() -> Value {
    let plan = json!({ "type": "string", "description": "The plan's name (or #number)" });
    let task = json!({ "type": "string", "description": "The task's place in the plan, as shown: 2, 2.1…" });
    let new_task = json!({
        "type": "object",
        "properties": {
            "title": { "type": "string", "description": "Short: what to do" },
            "goal": { "type": "string", "description": "Optional, Markdown: what it is for, what done looks like" },
            "how": { "type": "string", "description": "Optional, Markdown: how to do it, steps, things to mind" },
            "references": { "type": "string", "description": "Optional, Markdown: files, links, documents to look at" },
            "dont_wait": { "type": "boolean", "description": "Fire-and-forget: the next step starts without waiting for it (it still runs, and its failure still stops the plan)" },
            "assign": { "type": "string", "description": "Optional: the agent of this chat it is for, by alias (\"claude\" or \"@claude\"). Only that one may take it, and a plan running by itself hands it to that one only" },
            "not_by_previous": { "type": "boolean", "description": "Optional: not to be done by whoever did the step before (a review of that work). Ignored on a first step" },
            "back_to": { "type": "integer", "description": "Optional: an earlier step's number (as task_read shows it) this one may send the run back to, e.g. a review sends it back to the change: task_done with back: true and why, and those steps are done again, by whoever they are for, told why" },
            "back_max": { "type": "integer", "description": "Optional, with back_to: at most how many times it may send back (default 2, at most 5); after that it waits for the human" },
            "accept": { "type": "string", "description": "Project mode: how to tell it is done (what the reviewer checks)" },
            "forbid": { "type": "string", "description": "Project mode: what the worker must not do" },
            "touches": { "type": "array", "items": { "type": "string" }, "description": "Project mode: the paths it changes (files or folders). Tasks whose paths overlap never run at once; none given: the whole project (it runs alone)" },
            "worker": { "type": "string", "description": "Project mode: who does it — a new worker on \"claude\" or \"codex\" (the model the human set in Settings for that kind; resources lists it), \"claude:<model>\" or \"codex:<model>\" (a model resources lists), or \"self\" for a small thing you do yourself. Left out: a worker on your own model" }
        },
        "required": ["title"]
    });
    json!([
        {
            "name": "task_plans",
            "description": "This chat's plans: name and how many tasks are done.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "task_read",
            "description": "One plan in full: its steps, each task's state ([ ] to do, [~] being done and by whom, [x] done, [!] failed, [-] failed and let go), and each task's card (goal, how, references, result).",
            "inputSchema": { "type": "object", "properties": { "plan": plan }, "required": ["plan"] }
        },
        {
            "name": "task_add",
            "description": "Add steps at the end of a plan of this chat; a name no plan has yet starts a new plan. Steps run one after another: a step starts once the one before it is through. \
A step is one task, or a list of tasks that run alongside. Mark a task dont_wait when the next step needn't wait for it.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "plan": plan,
                    "kind": { "type": "string", "enum": ["todo", "workflow"], "description": "Only for a new plan: \"todo\" (tasks done one at a time, in order: each step one task, none dont_wait) or \"workflow\" (steps; a step's tasks run alongside). Use the one the human asked for." },
                    "steps": { "type": "array", "items": { "anyOf": [new_task, { "type": "array", "items": new_task }] }, "description": "In order. Each: a task, or a list of tasks to run alongside" }
                },
                "required": ["plan", "steps"]
            }
        },
        {
            "name": "task_claim",
            "description": "Take a task before you work on it. It fails if someone else is on it, if its step hasn't started yet (the one before isn't through), \
or if the plan is stopped at a failed task (claiming that failed task is how you do it again). You keep it until task_done, task_fail or task_release, or until you disconnect.",
            "inputSchema": { "type": "object", "properties": { "plan": plan, "task": task }, "required": ["plan", "task"] }
        },
        {
            "name": "task_write",
            "description": "Write a task's card, in Markdown: its goal, how, references (only what you give changes; an empty one clears it). Project mode: also the title and the worker of a task not started yet.",
            "inputSchema": { "type": "object", "properties": { "plan": plan, "task": task, "title": { "type": "string", "description": "Project mode, a task not started yet: its new title" }, "worker": { "type": "string", "description": "Project mode, a task not started yet: who does it, as in task_add (claude, codex, claude:<model>, codex:<model>, self)" }, "goal": { "type": "string" }, "how": { "type": "string" }, "references": { "type": "string" }, "accept": { "type": "string", "description": "Project mode" }, "forbid": { "type": "string", "description": "Project mode" }, "touches": { "type": "array", "items": { "type": "string" }, "description": "Project mode" }, "why": { "type": "string", "description": "Project mode: why it changed (said on the channel)" } }, "required": ["plan", "task"] }
        },
        {
            "name": "task_remove",
            "description": "Take tasks not started yet out of a plan (one being done, handed in or through stays). The tasks after move up and are numbered again. \
To put a task in between or change the order: remove the later ones not started and task_add them again in the new order.",
            "inputSchema": { "type": "object", "properties": { "plan": plan, "tasks": { "type": "array", "items": { "type": "string" }, "description": "Their places, as task_read shows them: 3, 4.2…" } }, "required": ["plan", "tasks"] }
        },
        {
            "name": "task_done",
            "description": "Finish a task you took, saying what came of it.",
            "inputSchema": { "type": "object", "properties": { "plan": plan, "task": task, "result": { "type": "string", "description": "Markdown: what you made or found, and where it is" }, "files": { "type": "array", "items": { "type": "string" }, "description": "Files you made for it (paths), shown on the run and handed to the steps after" }, "back": { "type": "boolean", "description": "Only for a step that may send the run back (its brief says so): true when what came before isn't good enough; say why in `result`" } }, "required": ["plan", "task", "result"] }
        },
        {
            "name": "task_fail",
            "description": "Give up on a task you took, saying why. The plan stops there: nothing new starts until it's done after all, or someone lets it go with task_ignore.",
            "inputSchema": { "type": "object", "properties": { "plan": plan, "task": task, "reason": { "type": "string" } }, "required": ["plan", "task", "reason"] }
        },
        {
            "name": "task_release",
            "description": "Let go of a task you took without finishing it, so someone else can take it.",
            "inputSchema": { "type": "object", "properties": { "plan": plan, "task": task }, "required": ["plan", "task"] }
        },
        {
            "name": "task_run",
            "description": "Set a plan you laid out running by itself (on: true), or pause it (on: false). Running, Recursion hands each open task to the agent it is for (assign), never a review to whoever did the step before (not_by_previous), and wakes them in turn: no one needs to pass the work on. So give those fields in task_add first. Not for a workflow run or a debate.",
            "inputSchema": { "type": "object", "properties": { "plan": plan, "on": { "type": "boolean" } }, "required": ["plan", "on"] }
        },
        {
            "name": "task_ignore",
            "description": "Let a failed task go, so the plan goes on without it. Only when going on without it is right: say why.",
            "inputSchema": { "type": "object", "properties": { "plan": plan, "task": task, "why": { "type": "string" } }, "required": ["plan", "task", "why"] }
        }
    ])
}

/// A running workflow run's tasks are Recursion's to hand out: only the run's own agents (or the
/// one a task names) take one, and no more work on it at once than its limit.
pub(super) fn run_claim_ok(l: &Plan, i: usize, member: &str, own: Option<&str>) -> Result<(), String> {
    let Some(from) = &l.from else { return Ok(()) };
    if !l.auto.as_ref().is_some_and(|a| !a.paused) {
        return Ok(());
    }
    let named = matches!(&l.items[i].assign, crate::workspace::Assign::Member(m) if m == member);
    if !named && own != Some(l.id.as_str()) {
        return Err("This is a workflow run's task: Recursion hands its tasks to the run's own agents. Leave it.".into());
    }
    let max = from.max_agents.unwrap_or(crate::workspace::RUN_AGENTS) as usize;
    let mut on: Vec<&str> = l.items.iter().filter(|t| matches!(t.state, TaskState::Doing | TaskState::Waiting)).filter_map(|t| t.worker.as_deref()).filter(|w| *w != member).collect();
    on.sort();
    on.dedup();
    if !named && on.len() >= max {
        return Err(format!("{max} agents are already on this run's tasks, its limit: wait until one is done."));
    }
    Ok(())
}

/// How many times a task an agent lays out may send the run back, unless it says (`back_max`).
const PLAN_BACK_MAX: u32 = 2;
/// The most it may say: each go back starts its count of rounds that got nowhere over.
const PLAN_BACK_MOST: u32 = 5;

/// A plain plan's task named for one agent goes to that one only, and a review (not by whoever
/// did the step before) not to them. A workflow run's are `run_claim_ok`'s.
/// `name` gives an agent of the chat as @alias, None for one no longer in it: a task for one
/// who left is anyone's.
pub(super) fn plain_claim_ok(l: &Plan, i: usize, at: usize, st: &[Vec<usize>], member: &str, name: impl Fn(&str) -> Option<String>) -> Result<(), String> {
    if l.from.is_some() {
        return Ok(());
    }
    let t = &l.items[i];
    if let Assign::Member(m) = &t.assign {
        if let (true, Some(who)) = (m != member, name(m)) {
            return Err(format!("This task is for {who}, not you: leave it to them."));
        }
    }
    if t.rel == Rel::Other {
        let tied = t.rel_to.filter(|&n| n < at).or(at.checked_sub(1));
        let did = tied.is_some_and(|p| st[p].iter().any(|&j| l.items[j].done_by.as_deref().or(l.items[j].worker.as_deref()) == Some(member)));
        if did {
            return Err("This task is not to be done by whoever did the step before it (it reviews that work), and that was you: leave it to another agent.".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::{Assign, Rel};

    #[test]
    fn a_worker_named_by_kind_runs_on_the_model_set_in_settings() {
        set_worker_models(None, None);
        assert_eq!(worker_assign("claude", "m").unwrap(), Assign::Agent("sonnet".into()));
        assert_eq!(worker_assign("codex", "m").unwrap(), Assign::Agent("codex:".into()));
        set_worker_models(Some("opus"), Some("codex:gpt-6.2-sol"));
        assert_eq!(worker_assign("Claude", "m").unwrap(), Assign::Agent("opus".into()));
        assert_eq!(worker_assign("codex", "m").unwrap(), Assign::Agent("codex:gpt-6.2-sol".into()));
        // Named models stay as named; nothing that could pass for an option is taken.
        assert_eq!(worker_assign("claude:haiku", "m").unwrap(), Assign::Agent("haiku".into()));
        set_worker_models(Some("--evil"), None);
        assert_eq!(worker_assign("claude", "m").unwrap(), Assign::Agent("sonnet".into()));
        set_worker_models(None, None);
    }

    fn task(id: &str, group: u64, detach: bool, state: TaskState) -> Task {
        Task {
            id: id.into(),
            num: 0,
            text: id.into(),
            group,
            detach,
            goal: String::new(),
            note: String::new(),
            refs: String::new(),
            knowledge: vec![],
            outputs: vec![],
            files: vec![],
            spent: None,
            back_to: None,
            back_max: None,
            backs: 0,
            rounds: vec![],
            script: None,
            var: String::new(),
            file: String::new(),
            branches: vec![],
            hits: vec![],
            skipped: String::new(),
            queue: String::new(),
            result: String::new(),
            error: String::new(),
            ignored: None,
            log: vec![],
            state,
            worker: None,
            by: "you".into(),
            done_by: None,
            archived: false,
            created: 0,
            assign: Default::default(),
            rel: Default::default(),
            rel_to: None,
            attempts: 0,
            retries: None,
            wait: String::new(),
            checks: vec![],
            gate: false,
            timeout_m: None,
            ver: 0,
            result_ver: None,
            accept: String::new(),
            forbid: String::new(),
            touches: vec![],
            ask: None,
            channel: vec![],
            worktree: None,
        }
    }

    #[test]
    fn a_task_saved_before_assigning_reads_as_anyone_and_keeps_its_new_fields() {
        let old = r#"{"id":"a","num":1,"text":"x","state":"todo","by":"you","created":0}"#;
        let t: Task = serde_json::from_str(old).unwrap();
        assert_eq!((t.assign.clone(), t.rel, t.attempts, t.retries), (Assign::Anyone, Rel::Any, 0, None));
        // Nothing new is written for a task that doesn't use it, so older apps read it as before.
        assert!(!serde_json::to_string(&t).unwrap().contains("assign"));
        let mut t = t;
        t.assign = Assign::Role("reviewer".into());
        t.rel = Rel::Other;
        let back: Task = serde_json::from_str(&serde_json::to_string(&t).unwrap()).unwrap();
        assert_eq!((back.assign, back.rel), (Assign::Role("reviewer".into()), Rel::Other));
    }

    #[test]
    fn a_workflow_task_moves_into_a_group_or_a_step_of_its_own() {
        use TaskState::*;
        let hub = Hub::new();
        let p = "p";
        hub.with_ws(p, |ws| ws.todo_lists.push(Plan { id: "l".into(), num: 1, name: "w".into(), items: vec![task("a", 0, false, Todo), task("b", 1, false, Todo), task("c", 1, false, Todo), task("d", 0, false, Todo)], next_item: 0, kind: PlanKind::Workflow, next_group: 1, v: 1, created: 0, auto: None, from: None, vars: Default::default(), ended: None, lead: None }));
        let order = || hub.with_ws(p, |ws| labels(&ws.todo_lists[0].items).iter().zip(&ws.todo_lists[0].items).map(|(l, t)| format!("{l}{}", t.id)).collect::<Vec<_>>().join(" "));
        hub.todo_place(p, "l", "d", 1, Some(1)).unwrap(); // into the group, between b and c
        assert_eq!(order(), "1a 2.1b 2.2d 2.3c");
        hub.todo_place(p, "l", "b", 0, None).unwrap(); // out, a step of its own first
        assert_eq!(order(), "1b 2a 3.1d 3.2c");
        hub.todo_place(p, "l", "a", 3, None).unwrap(); // to the end
        assert_eq!(order(), "1b 2.1d 2.2c 3a");
        // Once anything has started, the order stays.
        hub.with_ws(p, |ws| ws.todo_lists[0].items[0].state = Doing);
        assert!(hub.todo_place(p, "l", "a", 0, None).is_err());
    }

    #[test]
    fn an_outcome_ends_the_run_or_skips_ahead_and_a_failure_with_a_way_on_takes_it() {
        use crate::workflows::{Branch, Cond, Goto};
        use TaskState::*;
        let hub = Hub::new();
        let p = "p";
        let br = |when: Cond, to: Goto| Branch { when, to, max: None };
        let mut r = task("r", 0, false, Doing);
        r.worker = Some("m".into());
        r.branches = vec![br(Cond::Outcome { name: "Duplicate".into() }, Goto::Done), br(Cond::Outcome { name: "Small".into() }, Goto::Step { n: 3 }), br(Cond::Failed, Goto::Step { n: 3 })];
        let fresh = |r: Task| Plan { id: "l".into(), num: 1, name: "w".into(), items: vec![task("a", 0, false, Done), r, task("c", 0, false, Todo), task("notify", 0, false, Todo)], next_item: 0, kind: PlanKind::Workflow, next_group: 1, v: 1, created: 0, auto: None, from: None, vars: Default::default(), ended: None, lead: None };
        let st = |hub: &Hub| hub.with_ws(p, |ws| ws.todo_lists[0].items.iter().map(|t| (t.state, !t.skipped.is_empty())).collect::<Vec<_>>());
        // Not one of its outcomes: said, nothing changes.
        hub.with_ws(p, |ws| ws.todo_lists.push(fresh(r.clone())));
        assert!(hub.todo_tool(p, "m", "task_done", &json!({ "plan": "#1", "task": "2", "result": "x", "outcome": "nope" })).unwrap_err().contains("\"Duplicate\""));
        // Ends the run, done: the rest skipped.
        assert!(hub.todo_tool(p, "m", "task_done", &json!({ "plan": "#1", "task": "2", "result": "same as #3", "outcome": "duplicate" })).unwrap().contains("run is over"));
        assert_eq!(st(&hub), vec![(Done, false), (Done, false), (Done, true), (Done, true)]);
        assert!(hub.with_ws(p, |ws| ws.todo_lists[0].ended.clone()).is_some_and(|e| e.ok && e.why == "same as #3" && e.at_step == "2"));
        // On to step 4: step 3 skipped.
        hub.with_ws(p, |ws| ws.todo_lists[0] = fresh(r.clone()));
        hub.todo_tool(p, "m", "task_done", &json!({ "plan": "#1", "task": "2", "result": "tiny", "outcome": "Small" })).unwrap();
        assert_eq!(st(&hub), vec![(Done, false), (Done, false), (Done, true), (Todo, false)]);
        // Failed, with a way on: let go, and on to step 4.
        hub.with_ws(p, |ws| ws.todo_lists[0] = fresh(r.clone()));
        hub.todo_tool(p, "m", "task_fail", &json!({ "plan": "#1", "task": "2", "reason": "can't reach it" })).unwrap();
        assert_eq!(st(&hub), vec![(Done, false), (Failed, false), (Done, true), (Todo, false)]);
        assert!(hub.with_ws(p, |ws| stopper(&ws.todo_lists[0].items)).is_none(), "the run isn't stopped at it");
    }

    #[test]
    fn a_review_sends_the_run_back_then_the_human_decides() {
        use TaskState::*;
        let hub = Hub::new();
        let p = "p";
        let mut r = task("r", 0, false, Doing);
        (r.worker, r.back_to, r.back_max) = (Some("m".into()), Some(0), Some(1));
        hub.with_ws(p, |ws| ws.todo_lists.push(Plan { id: "l".into(), num: 1, name: "w".into(), items: vec![task("a", 0, false, Done), task("b", 0, false, Done), r], next_item: 0, kind: PlanKind::Workflow, next_group: 1, v: 1, created: 0, auto: None, from: None, vars: Default::default(), ended: None, lead: None }));
        let done = |back: bool| hub.todo_tool(p, "m", "task_done", &json!({ "plan": "#1", "task": "3", "result": "7/10, the ending falls flat", "back": back }));
        assert!(done(true).unwrap().contains("back to step 1"));
        let st = || hub.with_ws(p, |ws| ws.todo_lists[0].items.iter().map(|t| (t.state, t.error.clone(), t.backs)).collect::<Vec<_>>());
        let now = st();
        assert!(now.iter().all(|(s, _, _)| *s == Todo), "{now:?}");
        assert!(now[0].1.contains("Sent back by 3: 7/10") && now[1].1.contains("done again") && now[2].2 == 1, "{now:?}");
        // The round is kept: each task's result then, and why it ended.
        let kept = hub.with_ws(p, |ws| ws.todo_lists[0].items.iter().map(|t| t.rounds.clone()).collect::<Vec<_>>());
        assert!(kept.iter().all(|r| r.len() == 1 && r[0].n == 1) && kept[0][0].why.contains("ending falls flat") && kept[2][0].why.is_empty() && kept[2][0].result.contains("7/10"), "{kept:?}");
        // Its one go used: next time the human decides.
        hub.with_ws(p, |ws| {
            let r = &mut ws.todo_lists[0].items[2];
            (r.state, r.worker) = (Doing, Some("m".into()));
        });
        assert!(done(true).unwrap().contains("human decides"));
        assert_eq!(st()[2].0, Waiting);
    }

    #[test]
    fn a_todo_task_moves_only_below_the_ones_started() {
        use TaskState::*;
        let hub = Hub::new();
        let p = "p";
        hub.with_ws(p, |ws| ws.todo_lists.push(Plan { id: "l".into(), num: 1, name: "t".into(), items: vec![task("a", 0, false, Done), task("b", 0, false, Doing), task("c", 0, false, Todo), task("d", 0, false, Todo)], next_item: 0, kind: PlanKind::Todo, next_group: 0, v: 1, created: 0, auto: None, from: None, vars: Default::default(), ended: None, lead: None }));
        let order = || hub.with_ws(p, |ws| ws.todo_lists[0].items.iter().map(|t| t.id.clone()).collect::<String>());
        hub.todo_move(p, "l", "d", 0).unwrap();
        assert_eq!(order(), "abdc");
        assert!(hub.todo_move(p, "l", "b", 3).is_err());
        // A todo list takes no groups, nor don't-wait tasks.
        assert!(hub.todo_group(p, "l", &["c".into(), "d".into()]).is_err());
        assert!(hub.todo_add(p, "l", "you", vec![vec![NewTask { text: "x".into(), detach: true, ..Default::default() }]]).is_err());
    }

    #[test]
    fn put_away_tasks_are_not_waited_for_and_come_back() {
        use TaskState::*;
        let hub = Hub::new();
        let p = "p2";
        hub.with_ws(p, |ws| ws.todo_lists.push(Plan { id: "l".into(), num: 1, name: "t".into(), items: vec![task("a", 0, false, Done), task("b", 0, false, Todo), task("c", 0, false, Doing), task("d", 0, false, Todo)], next_item: 0, kind: PlanKind::Todo, next_group: 0, v: 1, created: 0, auto: None, from: None, vars: Default::default(), ended: None, lead: None }));
        let order = || hub.with_ws(p, |ws| ws.todo_lists[0].items.iter().map(|t| format!("{}{}", t.id, if t.archived { "*" } else { "" })).collect::<String>());
        // One of them can't go (someone is on it): none goes.
        assert!(hub.todo_archive(p, "l", &["b".into(), "c".into()], true, None).is_err());
        assert_eq!(order(), "abcd");
        hub.todo_archive(p, "l", &["a".into(), "b".into()], true, None).unwrap();
        assert_eq!(order(), "cda*b*");
        hub.with_ws(p, |ws| {
            let it = &ws.todo_lists[0].items;
            assert_eq!(labels(it), ["1", "2", "", ""]);
            assert_eq!(open_step(it, &steps(it)), 0);
        });
        // Taken out above the one started, a task not done lands below it.
        hub.todo_archive(p, "l", &["b".into()], false, Some(0)).unwrap();
        assert_eq!(order(), "cbda*");
        // New tasks go above the 完成區.
        hub.todo_add(p, "l", "you", vec![vec![NewTask { text: "e".into(), ..Default::default() }]]).unwrap();
        assert_eq!(hub.with_ws(p, |ws| ws.todo_lists[0].items.iter().map(|t| t.text.clone()).collect::<String>()), "cbdea");
    }

    #[test]
    fn steps_and_places() {
        use TaskState::*;
        let items = vec![task("a", 0, false, Done), task("b", 3, false, Todo), task("c", 3, false, Todo), task("d", 3, true, Todo), task("e", 0, false, Todo), task("f", 0, true, Todo), task("g", 0, false, Todo)];
        assert_eq!(steps(&items), vec![vec![0], vec![1, 2, 3], vec![4], vec![5], vec![6]]);
        assert_eq!(labels(&items), ["1", "2.1", "2.2", "2.3", "3", "4", "5"]);
        assert_eq!(open_step(&items, &steps(&items)), 1);
    }

    #[test]
    fn dont_wait_tasks_are_not_waited_for() {
        use TaskState::*;
        // Step 2's waited-for tasks are done, its don't-wait one hasn't even started: step 3 is open.
        // A step of only a don't-wait task is through at once: the one after it opens with it.
        let mut items = vec![task("a", 0, false, Done), task("b", 1, false, Done), task("c", 1, true, Todo), task("d", 0, true, Todo), task("e", 0, false, Todo)];
        assert_eq!(open_step(&items, &steps(&items)), 3);
        // A failed one stops the plan until it's let go; let go, it counts as through.
        items[1].state = Failed;
        assert_eq!(stopper(&items), Some(1));
        assert_eq!(open_step(&items, &steps(&items)), 1);
        items[1].ignored = Some(Ignored { by: "you".into(), why: String::new() });
        assert_eq!(stopper(&items), None);
        assert_eq!(open_step(&items, &steps(&items)), 3);
        // A don't-wait task failing stops it too.
        items[2].state = Failed;
        assert_eq!(stopper(&items), Some(2));
    }

    fn chat(hub: &Hub) -> String {
        let panel = crate::model::new_id();
        hub.with_ws(&panel, |ws| {
            for a in ["lead", "rev", "other"] {
                ws.members.push(serde_json::from_value(json!({ "id": format!("id-{a}"), "kind": "claude", "alias": a })).unwrap());
            }
        });
        panel
    }
    fn add(hub: &std::sync::Arc<Hub>, panel: &str, steps: Value) -> Result<String, String> {
        hub.todo_tool(panel, "id-lead", "task_add", &json!({ "plan": "p", "kind": "todo", "steps": steps }))
    }
    fn claim(hub: &std::sync::Arc<Hub>, panel: &str, who: &str, task: &str) -> Result<String, String> {
        hub.todo_tool(panel, who, "task_claim", &json!({ "plan": "p", "task": task }))
    }

    #[test]
    fn task_remove_takes_out_tasks_not_started_and_moves_a_send_back_with_them() {
        let hub = Hub::new();
        let panel = chat(&hub);
        add(&hub, &panel, json!([{ "title": "a" }, { "title": "b" }, { "title": "c" }, { "title": "review", "back_to": 3 }])).unwrap();
        claim(&hub, &panel, "id-lead", "1").unwrap();
        let rm = |tasks: Value| hub.todo_tool(&panel, "id-lead", "task_remove", &json!({ "plan": "p", "tasks": tasks }));
        assert!(rm(json!(["1"])).unwrap_err().contains("has started"), "one being done stays");
        assert!(rm(json!(["3"])).unwrap_err().contains("may send the run back to step 3"), "the review would go back to nothing");
        rm(json!(["2"])).unwrap();
        let items = hub.with_ws(&panel, |ws| ws.todo_lists[0].items.clone());
        assert_eq!(items.iter().map(|t| t.text.as_str()).collect::<Vec<_>>(), ["a", "c", "review"]);
        assert_eq!(items[2].branches[0].to, crate::workflows::Goto::Step { n: 1 }, "still back to c, now step 2");
    }

    #[test]
    fn task_add_names_who_a_task_is_for_by_alias() {
        let hub = Hub::new();
        let panel = chat(&hub);
        add(&hub, &panel, json!([{ "title": "change", "assign": "@Lead" }, { "title": "review", "not_by_previous": true }, { "title": "free" }])).unwrap();
        let items = hub.with_ws(&panel, |ws| ws.todo_lists[0].items.clone());
        assert_eq!((items[0].assign.clone(), items[0].rel), (Assign::Member("id-lead".into()), Rel::Any));
        assert_eq!((items[1].assign.clone(), items[1].rel), (Assign::Anyone, Rel::Other));
        assert_eq!((items[2].assign.clone(), items[2].rel), (Assign::Anyone, Rel::Any), "neither given: as before");
        let text = hub.todo_tool(&panel, "id-lead", "task_read", &json!({ "plan": "p" })).unwrap();
        assert!(text.contains("change → @lead"), "{text}");
        assert!(text.contains("review — not by whoever did the step before"), "{text}");
    }

    #[test]
    fn task_add_for_an_agent_not_in_the_chat_says_who_is() {
        let hub = Hub::new();
        let panel = chat(&hub);
        let err = add(&hub, &panel, json!([{ "title": "change", "assign": "codex" }])).unwrap_err();
        assert!(err.contains("@codex") && err.contains("@lead, @rev, @other"), "{err}");
        assert!(hub.with_ws(&panel, |ws| ws.todo_lists.is_empty()), "nothing added");
    }

    #[test]
    fn a_task_for_one_agent_is_taken_by_that_one_only() {
        let hub = Hub::new();
        let panel = chat(&hub);
        add(&hub, &panel, json!([{ "title": "change", "assign": "lead" }])).unwrap();
        let err = claim(&hub, &panel, "id-rev", "1").unwrap_err();
        assert!(err.contains("for @lead"), "{err}");
        assert_eq!(hub.with_ws(&panel, |ws| ws.todo_lists[0].items[0].state), TaskState::Todo, "refused: unchanged");
        claim(&hub, &panel, "id-lead", "1").unwrap();
    }

    #[test]
    fn a_review_is_not_taken_by_whoever_did_the_step_before() {
        let hub = Hub::new();
        let panel = chat(&hub);
        add(&hub, &panel, json!([{ "title": "change" }, { "title": "review", "not_by_previous": true }])).unwrap();
        claim(&hub, &panel, "id-lead", "1").unwrap();
        hub.todo_tool(&panel, "id-lead", "task_done", &json!({ "plan": "p", "task": "1", "result": "changed" })).unwrap();
        let err = claim(&hub, &panel, "id-lead", "2").unwrap_err();
        assert!(err.contains("whoever did the step before"), "{err}");
        assert_eq!(hub.with_ws(&panel, |ws| ws.todo_lists[0].items[1].state), TaskState::Todo);
        claim(&hub, &panel, "id-rev", "2").unwrap();
    }

    #[test]
    fn a_task_for_no_one_in_particular_is_anyones_as_before() {
        let hub = Hub::new();
        let panel = chat(&hub);
        add(&hub, &panel, json!([{ "title": "change" }, { "title": "review" }])).unwrap();
        claim(&hub, &panel, "id-other", "1").unwrap();
        hub.todo_tool(&panel, "id-other", "task_done", &json!({ "plan": "p", "task": "1", "result": "changed" })).unwrap();
        claim(&hub, &panel, "id-other", "2").unwrap();
    }

    fn done(hub: &std::sync::Arc<Hub>, panel: &str, who: &str, task: &str, result: &str, back: bool) -> Result<String, String> {
        hub.todo_tool(panel, who, "task_done", &json!({ "plan": "p", "task": task, "result": result, "back": back }))
    }
    fn review_plan(hub: &std::sync::Arc<Hub>, panel: &str, max: Option<u32>) {
        let mut review = json!({ "title": "review", "assign": "rev", "not_by_previous": true, "back_to": 1 });
        if let Some(m) = max {
            review["back_max"] = json!(m);
        }
        add(hub, panel, json!([{ "title": "change", "assign": "lead" }, review])).unwrap();
    }

    #[test]
    fn task_add_keeps_where_a_review_may_send_back_and_how_often() {
        let hub = Hub::new();
        let panel = chat(&hub);
        review_plan(&hub, &panel, None);
        add(&hub, &panel, json!([{ "title": "again", "back_to": 2, "back_max": 5 }])).unwrap();
        let items = hub.with_ws(&panel, |ws| ws.todo_lists[0].items.clone());
        let to = |t: &Task| t.branches.iter().map(|b| (b.to.clone(), b.max)).collect::<Vec<_>>();
        assert_eq!(to(&items[0]), vec![], "the change sends nothing back");
        assert_eq!(to(&items[1]), vec![(crate::workflows::Goto::Step { n: 0 }, Some(2))], "back to step 1, at most 2 times by default");
        assert_eq!(to(&items[2]), vec![(crate::workflows::Goto::Step { n: 1 }, Some(5))], "a later batch counts the steps already there");
        let text = hub.todo_tool(&panel, "id-lead", "task_read", &json!({ "plan": "p" })).unwrap();
        assert!(text.contains("may send back to 1 (0 of 2 times used)"), "{text}");
    }

    #[test]
    fn task_add_refuses_a_back_to_that_is_not_an_earlier_step() {
        let hub = Hub::new();
        let panel = chat(&hub);
        // The review is step 2: 1 is the only earlier step; 2 is itself.
        for to in [0, 2, 9] {
            let err = add(&hub, &panel, json!([{ "title": "change" }, { "title": "review", "back_to": to }])).map(|_| String::new()).unwrap_or_else(|e| e);
            assert!(err.contains("back_to must be the number of an earlier step"), "back_to {to}: {err}");
        }
        assert!(hub.with_ws(&panel, |ws| ws.todo_lists.is_empty()), "nothing added");
        for max in [json!(-1), json!(1.5), json!("2"), json!(6), json!(1000)] {
            let err = add(&hub, &panel, json!([{ "title": "change" }, { "title": "review", "back_to": 1, "back_max": max }])).unwrap_err();
            assert!(err.contains("back_max must be a whole number from 0 to 5"), "back_max {max}: {err}");
        }
        assert!(hub.with_ws(&panel, |ws| ws.todo_lists.is_empty()), "nothing added");
        add(&hub, &panel, json!([{ "title": "change" }, { "title": "review", "back_to": 1, "back_max": 5 }])).unwrap();
        // A later batch is held to it too, step by step.
        assert!(add(&hub, &panel, json!([{ "title": "again", "back_to": 2, "back_max": 6 }])).is_err());
        let maxes: Vec<Option<u32>> = hub.with_ws(&panel, |ws| ws.todo_lists[0].items.iter().flat_map(|t| t.branches.iter().map(|b| b.max)).collect());
        assert_eq!(maxes, vec![Some(5)]);
        hub.with_ws(&panel, |ws| ws.todo_lists.clear());
        assert!(hub.with_ws(&panel, |ws| ws.todo_lists.is_empty()), "nothing added");
    }

    #[test]
    fn a_review_sends_the_change_back_to_its_author_told_why() {
        let hub = Hub::new();
        let panel = chat(&hub);
        review_plan(&hub, &panel, None);
        claim(&hub, &panel, "id-lead", "1").unwrap();
        done(&hub, &panel, "id-lead", "1", "added the test", false).unwrap();
        claim(&hub, &panel, "id-rev", "2").unwrap();
        done(&hub, &panel, "id-rev", "2", "the zero case is missing", true).unwrap();
        let items = hub.with_ws(&panel, |ws| ws.todo_lists[0].items.clone());
        assert_eq!((items[0].state, items[0].assign.clone()), (TaskState::Todo, Assign::Member("id-lead".into())), "back to its author");
        assert_eq!(items[1].state, TaskState::Todo, "the review waits for the next round");
        assert!(claim(&hub, &panel, "id-rev", "1").unwrap_err().contains("for @lead"));
        let text = hub.todo_tool(&panel, "id-lead", "task_read", &json!({ "plan": "p" })).unwrap();
        assert!(text.contains("may send back to 1 (1 of 2 times used)"), "{text}");
        // The author takes it, then reads its card: why is there still.
        claim(&hub, &panel, "id-lead", "1").unwrap();
        let text = hub.todo_tool(&panel, "id-lead", "task_read", &json!({ "plan": "p" })).unwrap();
        let card = text.split("sent back:").nth(1).unwrap_or_else(|| panic!("no sent back part once taken: {text}"));
        assert!(card.contains("the zero case is missing"), "{text}");
        assert!(text.lines().any(|l| l.contains("[~] change") && l.contains("the zero case is missing")), "{text}");
    }

    // A workflow's outcome that jumps ahead is no going back: task_read doesn't call it one.
    #[test]
    fn an_outcome_that_jumps_ahead_is_not_shown_as_sending_back() {
        let hub = Hub::new();
        let panel = chat(&hub);
        add(&hub, &panel, json!([{ "title": "change" }, { "title": "check" }, { "title": "ship" }])).unwrap();
        hub.with_ws(&panel, |ws| {
            let to = |n| crate::workflows::Branch { when: crate::workflows::Cond::Outcome { name: "x".into() }, to: crate::workflows::Goto::Step { n }, max: None };
            ws.todo_lists[0].items[1].branches = vec![to(2)];
        });
        let text = hub.todo_tool(&panel, "id-lead", "task_read", &json!({ "plan": "p" })).unwrap();
        assert!(!text.contains("may send back"), "{text}");
    }

    #[test]
    fn sent_back_as_often_as_it_may_it_waits_for_the_human() {
        let hub = Hub::new();
        let panel = chat(&hub);
        review_plan(&hub, &panel, Some(1));
        for round in 0..2 {
            claim(&hub, &panel, "id-lead", "1").unwrap();
            done(&hub, &panel, "id-lead", "1", "changed", false).unwrap();
            claim(&hub, &panel, "id-rev", "2").unwrap();
            done(&hub, &panel, "id-rev", "2", "still wrong", true).unwrap();
            let items = hub.with_ws(&panel, |ws| ws.todo_lists[0].items.clone());
            if round == 0 {
                assert_eq!(items[0].state, TaskState::Todo, "the one go back it may have");
            } else {
                assert_eq!(items[0].state, TaskState::Done, "not done again");
                assert_eq!(items[1].state, TaskState::Waiting, "the human decides");
                assert!(!items[1].wait.is_empty(), "and is told why");
            }
        }
    }

    #[test]
    fn a_task_for_an_agent_who_left_is_anyones() {
        let hub = Hub::new();
        let panel = chat(&hub);
        add(&hub, &panel, json!([{ "title": "change", "assign": "lead" }])).unwrap();
        hub.with_ws(&panel, |ws| ws.members.retain(|m| m.id != "id-lead"));
        let text = hub.todo_tool(&panel, "id-rev", "task_read", &json!({ "plan": "p" })).unwrap();
        assert!(text.contains("was for @"), "{text}");
        claim(&hub, &panel, "id-rev", "1").unwrap();
    }
}
