//! Project mode: a project agent, its workers, and the project's other chats frozen meanwhile.
//!
//! The human appoints one agent of the project (Settings › Project). From then on they talk only to
//! it, in its chat; the project's other chats are frozen: read only, their agents stopped (still
//! members), their plans paused, nothing wakes anyone. The agent lays out goals as plans of its
//! chat, a task card each; Recursion hands each task to a worker of its own, added for that one
//! task with nothing of the chat (agents/auto.rs), and wakes it with the card. The worker asks on
//! the task's channel (`channel_post`) and hands in what came of it (`task_done`): the task is then
//! to be reviewed, not done; the project agent passes it or sends it back (`task_review`). Only the
//! agent changes a card (each change a new version, said on the channel, its worker woken to read
//! it again). What only the human may decide goes to them as a question with choices
//! (`ask_human`), answered from the summary's board, its Worker tab or the channel alike.
//!
//! Tools are given by role, and checked again when called: the agent's (lay out, change, review,
//! ask the human, read the project's other chats) and the worker's (read its card, post on its
//! channel, hand in, fail).

use super::plans::{event, find_list, find_task, labels};
use super::{msg, Hub};
use crate::i18n::tr;
use crate::workspace::{now_ms, Ask, Assign, Body, Frozen, MemberStatus, TaskState};
use serde_json::{json, Value};
use std::sync::Arc;

/// Minutes a worker may show no sign of life before Recursion restarts it (then asks the human);
/// RECURSION_stall_min() changes it (a drill).
pub fn stall_min() -> u32 {
    std::env::var("RECURSION_stall_min()").ok().and_then(|v| v.parse().ok()).filter(|n| *n > 0).unwrap_or(5)
}
/// Times the agent may send a task back before the human decides.
pub const REVIEW_BACKS: u32 = 3;

/// Who an agent is in its project.
#[derive(Debug, Clone, PartialEq)]
pub enum Role {
    /// Not in project mode (no project agent, or another chat than its).
    None,
    Agent,
    /// Added for one task (plan id, task id).
    Worker { plan: String, task: String },
}

/// What the project agent is told, above its project's brief.
pub const AGENT_GUIDE: &str = "[Recursion] You are this project's agent. The human talks only to you here; the project's other chats are frozen (read them with chat_read chat=<id>, chats=true lists them). You don't do the work yourself: turn what the human wants into goals (a plan each, task_add, named in a few plain words in the human's language, e.g. 修好 sum.js 的 bug, never an id like fix-sum; the human sees that name on the summary) with a card per task (title, goal, accept, forbid, touches, how), small enough for one worker. Recursion queues them and hands each task to a fresh worker of its own (worker: claude/codex/<model>, or \"self\" for a small thing you do yourself; worker_start changes who). In a git repository each worker works in its own copy of the project on its own branch; what passes your review is merged into the goal's branch rq/goal-<plan id>, never into the human's branch by itself. Look at resources before laying out much at once. Workers ask you on the task's channel (you are woken): answer with channel_post, or change the card (task_write: a new version, the worker is told). A worker hands in: review it in its copy (check the files, run the test) and task_review pass or back with exactly what is missing. Anything only the human may decide goes to them with ask_human: merging a goal into their branch, pushing, a release, deleting, spending more. You cannot push, merge, tag or release yourself: once they chose the main option, run it with run_approved. Tell the human briefly what you set going and, when a goal is done, what came of it.\n\n";

/// What only a worker may use, besides reading, its channel and handing in.
const WORKER_TOOLS: &[&str] = &[
    "task_plans", "task_read", "task_done", "task_fail", "channel_post", "chat_read", "file_share", "doc_write", "doc_read", "doc_list", "diagram_write", "file_open", "terminal_open", "wiki_read", "knowledge_search", "knowledge_read",
];
/// The agent's own, outside project mode nobody's.
const AGENT_TOOLS: &[&str] = &["ask_human", "task_review", "resources", "worker_stop", "worker_start", "run_approved"];
/// Recursion hands tasks out in project mode: nobody takes or lets go of one.
const AGENT_HIDDEN: &[&str] = &["task_claim", "task_release"];

/// Project mode's own tools: allowed by its role, whatever roles.rs says.
pub fn is_own(tool: &str) -> bool {
    AGENT_TOOLS.contains(&tool) || tool == "channel_post"
}

pub fn tools() -> Value {
    json!([
        {
            "name": "channel_post",
            "description": "Project mode: say something on a task's channel (the human reads it there). A worker asks the project agent (question: true wakes it) or reports how far it is; the project agent answers a worker's question (it wakes the worker). Only on a task you are the worker of, or, for the project agent, any task of its plans.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "plan": { "type": "string", "description": "The plan (its name or #n)" },
                    "task": { "type": "string", "description": "The task (its number as task_read shows it, or its id)" },
                    "text": { "type": "string" },
                    "question": { "type": "boolean", "description": "A worker's question for the project agent: it is woken to answer" }
                },
                "required": ["plan", "task", "text"]
            }
        },
        {
            "name": "ask_human",
            "description": "Project agent only: ask the human to decide something only they may (merging into main, a release, deleting files, spending more, picking between two ways), with 2–4 short choices. Give a task it is about, or a title for a new task card that stands for the decision. The task waits; the human answers from the summary or the channel, and you are woken with the choice. Don't ask what you can decide yourself.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "plan": { "type": "string", "description": "The plan (goal) it belongs to" },
                    "task": { "type": "string", "description": "The task it is about; omit and give `title` for a new card" },
                    "title": { "type": "string", "description": "A new task card's title, e.g. \"Merge fix/gitstats into main\"" },
                    "question": { "type": "string" },
                    "why": { "type": "string", "description": "What was done, what changes, what each choice leads to, in a line or two" },
                    "options": { "type": "array", "items": { "type": "string" }, "description": "2–4 choices, the main one first" }
                },
                "required": ["plan", "question", "options"]
            }
        },
        {
            "name": "task_review",
            "description": "Project agent only: a worker handed in a task (it is to be reviewed). Pass it (it is done, its worker leaves), or send it back saying exactly what is missing (its worker is woken with that; at most 3 times, then the human decides). Read the result, and check it (the files, a test) before passing.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "plan": { "type": "string" },
                    "task": { "type": "string" },
                    "pass": { "type": "boolean" },
                    "reason": { "type": "string", "description": "Sending back: what is missing or wrong. Passing: a line on what was checked" }
                },
                "required": ["plan", "task", "pass", "reason"]
            }
        },
        {
            "name": "resources",
            "description": "Project agent only: how much this machine and the accounts have left (memory, CPU load, disk, quota) and the workers running, each on what and for how long; and the limits on workers. Look before laying out much work at once.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "worker_start",
            "description": "Project agent only: hand a task to a new worker on this model (\"claude\", \"codex\", \"claude:<model>\", \"codex:<model>\"), or to yourself (\"self\"). A worker already on it is stopped first; the new one starts from the card (and the same copy of the project, so its work so far stays).",
            "inputSchema": {
                "type": "object",
                "properties": { "plan": { "type": "string" }, "task": { "type": "string" }, "worker": { "type": "string" }, "reason": { "type": "string" } },
                "required": ["plan", "task", "worker"]
            }
        },
        {
            "name": "run_approved",
            "description": "Project agent only: run a command only the human may let run (git push, git merge, git tag, git rebase, a release, publishing) in the project's folder, after the human chose the main option of the question you asked on this task (ask_human). Once per answer. Merging a goal into the human's branch: `git merge rq/goal-<plan id>` (task_read shows it).",
            "inputSchema": {
                "type": "object",
                "properties": { "plan": { "type": "string" }, "task": { "type": "string", "description": "The task whose question the human answered" }, "command": { "type": "string" } },
                "required": ["plan", "task", "command"]
            }
        },
        {
            "name": "worker_stop",
            "description": "Project agent only: stop a task's worker (it leaves); the task goes back to be handed out again to a new worker (pause the plan with task_run on:false first to hold it).",
            "inputSchema": {
                "type": "object",
                "properties": { "plan": { "type": "string" }, "task": { "type": "string" }, "reason": { "type": "string" } },
                "required": ["plan", "task", "reason"]
            }
        }
    ])
}

/// Memory used (%), from /proc/meminfo; None where there is none.
pub fn mem_used_pct() -> Option<u32> {
    let s = std::fs::read_to_string("/proc/meminfo").ok()?;
    let kb = |k: &str| s.lines().find(|l| l.starts_with(k)).and_then(|l| l.split_whitespace().nth(1)?.parse::<f64>().ok());
    let (total, avail) = (kb("MemTotal:")?, kb("MemAvailable:")?);
    (total > 0.0).then(|| (((total - avail) / total) * 100.0).round() as u32)
}

fn load_avg() -> Option<String> {
    let s = std::fs::read_to_string("/proc/loadavg").ok()?;
    let n = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
    Some(format!("{} (over {n} cores)", s.split_whitespace().take(3).collect::<Vec<_>>().join(" ")))
}

fn disk_free(path: &str) -> Option<String> {
    let out = std::process::Command::new("df").args(["-h", "--output=avail,pcent", path]).output().ok()?;
    let s = String::from_utf8_lossy(&out.stdout);
    let l = s.lines().nth(1)?.split_whitespace().collect::<Vec<_>>();
    Some(format!("{} free ({} used)", l.first()?, l.get(1)?))
}

/// Whether two tasks' paths overlap: one is in the other (empty is the whole project).
pub fn touches_overlap(a: &[String], b: &[String]) -> bool {
    if a.is_empty() || b.is_empty() {
        return true;
    }
    let norm = |p: &str| p.trim().trim_start_matches("./").trim_end_matches('/').to_string();
    a.iter().any(|x| {
        let x = norm(x);
        b.iter().any(|y| {
            let y = norm(y);
            x == y || x.starts_with(&format!("{y}/")) || y.starts_with(&format!("{x}/")) || x.is_empty() || y.is_empty()
        })
    })
}

impl Hub {
    /// Whether `member` of `panel` is this kind, on this account (None: any) and model: appointed
    /// again as it was. Its model is set to the one asked for when only that differs (true then too).
    pub fn reuse_as_agent(&self, panel: &str, member: &str, kind: crate::workspace::AgentKind, model: &Option<String>, account: &Option<String>) -> bool {
        let same = self.with_ws(panel, |ws| ws.members.iter().find(|m| m.id == member).map(|m| m.kind == kind && account.as_ref().is_none_or(|a| m.account.as_ref() == Some(a)))).unwrap_or(false);
        if same {
            self.update_member(panel, member, |m| m.model = model.clone().filter(|x| !x.is_empty()));
            if let Some(m) = self.with_ws(panel, |ws| ws.members.iter().find(|m| m.id == member).cloned()) {
                self.emit(json!({ "t": "ws_member", "panel": panel, "member": m }));
            }
        }
        same
    }

    /// The project agent of this chat's project, when this chat is its (its member id).
    pub(crate) fn project_agent_here(&self, panel: &str) -> Option<String> {
        let p = self.project_lookup.get().and_then(|f| f(panel))?;
        p.agent.filter(|(chat, _)| chat == panel).map(|(_, m)| m)
    }

    pub(crate) fn project_role(&self, panel: &str, member: &str) -> Role {
        let Some(agent) = self.project_agent_here(panel) else { return Role::None };
        if agent == member {
            return Role::Agent;
        }
        self.with_ws(panel, |ws| {
            let m = ws.members.iter().find(|m| m.id == member)?;
            Some(Role::Worker { plan: m.temp_run.clone()?, task: m.temp_task.clone()? })
        })
        .unwrap_or(Role::None)
    }

    /// What is left of the 5-hour quota (%) of this kind's default account, when known.
    pub(crate) fn quota_left(&self, kind: crate::workspace::AgentKind) -> Option<f64> {
        let a = self.accounts.get(&self.accounts.resolve(kind, None))?;
        let used = a.usage.get("five_hour").copied()?;
        Some((1.0 - used) * 100.0)
    }

    /// Its process ends, to start again on its next turn (its conversation resumed).
    pub(crate) async fn restart_member(&self, panel: &str, member: &str) {
        self.kill(panel, member).await;
    }

    pub(crate) fn system_line(&self, panel: &str, text: String) {
        self.system(panel, "system", text, false);
    }

    /// The chat says who the project agent is now.
    pub(crate) fn project_said(&self, panel: &str, member: &str) {
        let alias = self.alias_of(panel, member).unwrap_or_default();
        self.system(panel, "system", tr!("project.appointed", alias = alias), false);
        self.rt(panel, |r| r.roster_version += 1);
    }

    /// A task's title, by its plan's and its own id: what its chat is named.
    pub fn task_title(&self, panel: &str, list: &str, task: &str) -> Option<String> {
        self.with_ws(panel, |ws| ws.todo_lists.iter().find(|l| l.id == list)?.items.iter().find(|t| t.id == task).map(|t| t.text.clone()))
    }

    pub(crate) fn frozen(&self, panel: &str) -> bool {
        self.with_ws(panel, |ws| ws.frozen.is_some())
    }

    /// Whether project mode lets this member use this tool: None leaves it to its roles.
    pub(crate) fn project_tool_ok(&self, panel: &str, member: &str, tool: &str) -> Option<bool> {
        let project_only = AGENT_TOOLS.contains(&tool) || tool == "channel_post";
        match self.project_role(panel, member) {
            Role::None => project_only.then_some(false),
            Role::Agent => AGENT_HIDDEN.contains(&tool).then_some(false),
            Role::Worker { .. } => Some(WORKER_TOOLS.contains(&tool) || tool.starts_with("browse_")),
        }
    }

    /// The chats the project agent may read besides its own: every other chat of its project.
    pub(crate) fn project_sources(&self, panel: &str, member: &str) -> Option<crate::workspace::Sources> {
        if self.project_role(panel, member) != Role::Agent {
            return None;
        }
        let p = self.project_lookup.get().and_then(|f| f(panel))?;
        Some(crate::workspace::Sources { any: false, chats: p.chats.into_iter().filter(|c| c != panel).collect() })
    }

    /// Wakes a member about a task, with what it is told; the chat keeps the line (its run's).
    fn poke(self: &Arc<Self>, panel: &str, member: &str, plan: &str, task: &str, line: String, brief: String) {
        if self.frozen(panel) {
            return;
        }
        let Some(cwd) = self.project_lookup.get().and_then(|f| f(panel)).map(|p| p.cwd) else { return };
        let m = self.push_msg(panel, msg("system", Body::Run { plan: plan.to_string(), task: Some(task.to_string()), text: line, woke: Some(member.to_string()), brief }, false));
        self.queue_round(panel, Some(vec![member.to_string()]), cwd, Some((m.id, m.seq)));
    }

    /// Freezes a chat of a project whose agent was appointed: its running plans pause, its agents'
    /// turns stop and their processes end (they stay members, their conversations kept).
    pub async fn freeze(self: &Arc<Self>, panel: &str) {
        if self.frozen(panel) {
            return;
        }
        let paused: Vec<String> = self.with_ws(panel, |ws| {
            let mut paused = vec![];
            for l in ws.todo_lists.iter_mut() {
                if let Some(a) = l.auto.as_mut().filter(|a| !a.paused) {
                    a.paused = true;
                    a.paused_by.clear();
                    a.why = tr!("project.frozenWhy");
                    paused.push(l.id.clone());
                }
            }
            ws.frozen = Some(Frozen { at: now_ms(), paused: paused.clone() });
            paused
        });
        let _ = paused;
        self.stop(panel).await;
        let members: Vec<String> = self.procs.lock().unwrap().keys().filter(|(p, _)| p == panel).map(|(_, m)| m.clone()).collect();
        for m in members {
            self.kill(panel, &m).await;
        }
        self.with_ws(panel, |ws| {
            for m in ws.members.iter_mut() {
                m.status = MemberStatus::Idle;
                m.waiting_for = None;
            }
        });
        self.system(panel, "system", tr!("project.frozen"), false);
        self.emit_todos(panel);
        self.emit_frozen(panel);
        self.save_now(panel);
    }

    /// Lets a frozen chat speak again: its agents carry on from their conversations when next
    /// spoken to; its plans stay paused for the human to set going.
    pub fn unfreeze(&self, panel: &str) {
        if !self.frozen(panel) {
            return;
        }
        self.with_ws(panel, |ws| ws.frozen = None);
        self.system(panel, "system", tr!("project.unfrozen"), false);
        self.emit_frozen(panel);
        self.save_now(panel);
    }

    fn emit_frozen(&self, panel: &str) {
        let frozen = self.with_ws(panel, |ws| ws.frozen.clone());
        self.emit(json!({ "t": "ws_frozen", "panel": panel, "frozen": frozen }));
    }

    /// The project agent was taken back: its plans pause, its workers leave; the chat and its
    /// cards stay, to carry on when it is appointed again.
    pub async fn project_agent_gone(self: &Arc<Self>, panel: &str) {
        self.with_ws(panel, |ws| {
            for l in ws.todo_lists.iter_mut() {
                if let Some(a) = l.auto.as_mut().filter(|a| !a.paused) {
                    a.paused = true;
                    a.paused_by.clear();
                    a.why = tr!("project.agentGoneWhy");
                }
                for t in l.items.iter_mut().filter(|t| matches!(t.state, TaskState::Doing | TaskState::Review)) {
                    if t.worker.is_some() && t.state == TaskState::Doing {
                        t.say("auto", "note", tr!("project.agentGoneWhy"));
                    }
                }
            }
        });
        let workers: Vec<String> = self.with_ws(panel, |ws| ws.members.iter().filter(|m| m.temp_task.is_some()).map(|m| m.id.clone()).collect());
        let cwd = self.project_lookup.get().and_then(|f| f(panel)).map(|p| p.cwd);
        for w in workers {
            self.release_worker_task(panel, &w);
            self.remove_agent(panel, &w, cwd.clone()).await;
        }
        self.emit_todos(panel);
    }

    /// A worker leaving before its task is through: the task goes back to be handed out.
    fn release_worker_task(&self, panel: &str, worker: &str) {
        self.with_ws(panel, |ws| {
            for t in ws.todo_lists.iter_mut().flat_map(|l| l.items.iter_mut()).filter(|t| t.worker.as_deref() == Some(worker)) {
                if matches!(t.state, TaskState::Doing | TaskState::Review) {
                    t.state = TaskState::Todo;
                    t.worker = None;
                    event(t, "auto", "release", None);
                }
            }
        });
    }

    /// Project mode's own tools, and its say on the task tools (None: the usual task tool does).
    pub(super) fn project_tool(self: &Arc<Self>, panel: &str, member: &str, name: &str, args: &Value) -> Option<Result<String, String>> {
        let role = self.project_role(panel, member);
        if role == Role::None {
            return match name {
                "channel_post" | "ask_human" | "task_review" | "resources" | "worker_stop" | "worker_start" | "run_approved" => Some(Err("This is for project mode: only in the project agent's chat.".into())),
                _ => None,
            };
        }
        let s = |k: &str| args[k].as_str().unwrap_or("").trim().to_string();
        let (list, item) = (s("plan"), s("task"));
        match (&role, name) {
            (Role::Worker { .. }, "task_add" | "task_write" | "task_claim" | "task_release" | "task_run" | "task_ignore") => {
                Some(Err("Only the project agent changes the plan and its cards. Ask it on your task's channel (channel_post with question: true).".into()))
            }
            (Role::Worker { plan, task }, "task_done") => Some(self.hand_in(panel, member, plan, task, &list, &item, args)),
            (Role::Worker { plan, task }, "task_fail") => {
                if !self.is_own_task(panel, plan, task, &list, &item) {
                    return Some(Err("That isn't your task: you work on one task only.".into()));
                }
                None
            }
            (Role::Worker { plan, task }, "channel_post") => {
                if !self.is_own_task(panel, plan, task, &list, &item) {
                    return Some(Err("That isn't your task: post on your own task's channel.".into()));
                }
                Some(self.channel_post(panel, member, &list, &item, &s("text"), args["question"].as_bool() == Some(true), false))
            }
            (Role::Agent, "channel_post") => Some(self.channel_post(panel, member, &list, &item, &s("text"), false, true)),
            (Role::Agent, "ask_human") => Some(self.ask_human(panel, member, &list, &item, args)),
            (Role::Agent, "task_review") => Some(self.task_review(panel, member, &list, &item, args)),
            (Role::Agent, "resources") => Some(Ok(self.resources_text(panel))),
            (Role::Agent, "worker_stop") => Some(self.worker_stop(panel, &list, &item, &s("reason"))),
            (Role::Agent, "worker_start") => Some(self.worker_start(panel, member, &list, &item, &s("worker"), &s("reason"))),
            (Role::Agent, "run_approved") => Some(self.run_approved(panel, &list, &item, &s("command"))),
            (Role::Agent, "task_write") => Some(self.card_write(panel, member, &list, &item, args)),
            _ => None,
        }
    }

    fn is_own_task(&self, panel: &str, plan: &str, task: &str, list: &str, item: &str) -> bool {
        self.with_ws(panel, |ws| {
            let l = find_list(&mut ws.todo_lists, list)?;
            let i = find_task(l, item)?;
            Some(l.id == plan && l.items[i].id == task)
        })
        .unwrap_or(false)
    }

    /// A worker hands in what came of its task: to be reviewed by the project agent.
    fn hand_in(self: &Arc<Self>, panel: &str, member: &str, plan: &str, task: &str, list: &str, item: &str, args: &Value) -> Result<String, String> {
        if !self.is_own_task(panel, plan, task, list, item) {
            return Err("That isn't your task: you hand in your own task only.".into());
        }
        let result = args["result"].as_str().unwrap_or("").trim().to_string();
        if result.is_empty() {
            return Err("Say what came of it in `result`: what you made or found, where it is, and how you checked it.".into());
        }
        let files: Vec<String> = args["files"].as_array().map(|a| a.iter().filter_map(|f| f.as_str()).map(|f| f.trim().to_string()).filter(|f| !f.is_empty()).collect()).unwrap_or_default();
        let agent = self.project_agent_here(panel).ok_or("No project agent.")?;
        // Its own copy of the project: what it changed is committed on its branch for the review.
        let (wt, title) = self.with_ws(panel, |ws| ws.todo_lists.iter().flat_map(|l| &l.items).find(|t| t.id == task).map(|t| (t.worktree.clone(), t.text.clone()))).unwrap_or_default();
        let mut where_ = String::new();
        if let Some(dir) = &wt {
            match super::worktree::commit_all(std::path::Path::new(dir), &title) {
                Ok(c) => {
                    let cwd = self.project_lookup.get().and_then(|f| f(panel)).map(|p| p.cwd).unwrap_or_default();
                    let stat = super::worktree::repo_root(&cwd).map(|r| super::worktree::diff_stat(&r, plan, task)).unwrap_or_default();
                    where_ = format!(
                        "\n\nIts changes are on branch {} (commit {}), in its own copy of the project: {dir}. Review them there (`git -C {dir} diff {}...HEAD`, run the tests there); passed, they are merged into the goal's branch {}, not into the human's.\n{stat}",
                        super::worktree::task_branch(task),
                        c.unwrap_or_else(|| "none: nothing changed".into()),
                        super::worktree::goal_branch(plan),
                        super::worktree::goal_branch(plan)
                    );
                }
                Err(e) => where_ = format!("\n\n(Committing its copy failed: {e})"),
            }
        }
        let out = self.with_list(panel, list, |l| {
            let i = find_task(l, item).ok_or("No such task.")?;
            let lb = labels(&l.items)[i].clone();
            let (num, name) = (l.num, l.name.clone());
            let t = &mut l.items[i];
            if t.state != TaskState::Doing || t.worker.as_deref() != Some(member) {
                return Err(format!("{lb} isn't being done by you now."));
            }
            t.state = TaskState::Review;
            t.result = result.clone();
            t.files = files.clone();
            t.result_ver = Some(t.ver);
            t.error.clear();
            let old = t.ver > 0 && t.result_ver < Some(t.ver);
            t.say(member, "result", result.clone());
            event(t, member, "review", None);
            Ok((lb, t.text.clone(), num, name, old))
        })?;
        let (lb, text, num, name, _old) = out;
        self.emit_todos(panel);
        let alias = self.alias_of(panel, member).unwrap_or_default();
        let brief = format!(
            "@{alias} handed in task {lb} \"{text}\" of plan \"{name}\" (plan \"#{num}\", task \"{lb}\"). Its result:\n{result}\n\nReview it now: read the result and check it against the card's acceptance (the files, a test, the diff). Then task_review with pass: true, or pass: false and exactly what is missing.{where_}"
        );
        self.poke(panel, &agent, plan, &format!("{lb}「{text}」"), tr!("project.handedIn", alias = alias, task = format!("{lb}「{text}」")), brief);
        Ok(format!("{lb} handed in: the project agent reviews it now. Stay ready: if it is sent back you are woken with what is missing; if it passes you are done."))
    }

    fn channel_post(self: &Arc<Self>, panel: &str, member: &str, list: &str, item: &str, text: &str, question: bool, from_agent: bool) -> Result<String, String> {
        if text.is_empty() {
            return Err("Say something in `text`.".into());
        }
        let agent = self.project_agent_here(panel).ok_or("No project agent.")?;
        let (plan, lb, title, worker, state) = self.with_list(panel, list, |l| {
            let i = find_task(l, item).ok_or("No such task.")?;
            let lb = labels(&l.items)[i].clone();
            let t = &mut l.items[i];
            t.say(member, if question { "question" } else { "post" }, text.to_string());
            Ok((l.id.clone(), lb, t.text.clone(), t.worker.clone(), t.state))
        })?;
        self.emit_todos(panel);
        let alias = self.alias_of(panel, member).unwrap_or_default();
        let task = format!("{lb}「{title}」");
        if question {
            let brief = format!("@{alias}, the worker on task {lb} \"{title}\", asks on its channel:\n{text}\n\nAnswer with channel_post (plan and task as here); if the card is what's wrong, change it with task_write (the worker is told). Small things you may look into yourself first.");
            self.poke(panel, &agent, &plan, &task, tr!("project.asked", alias = alias, task = task), brief);
            return Ok("Asked: the project agent is woken to answer on the channel. Carry on with what you can meanwhile; end your turn if you can't, you're woken with the answer.".into());
        }
        if from_agent {
            if let Some(w) = worker.filter(|w| w != member && matches!(state, TaskState::Doing | TaskState::Review)) {
                let brief = format!("The project agent wrote on your task {lb} \"{title}\"'s channel:\n{text}\n\nCarry on with your task with that in mind; hand it in with task_done when it's finished.");
                self.poke(panel, &w, &plan, &task, tr!("project.answered", task = task), brief);
                return Ok("Posted; the worker is woken to read it.".into());
            }
        }
        Ok("Posted on the channel.".into())
    }

    /// The project agent changes a card: a new version, said on the channel; its worker is woken.
    fn card_write(self: &Arc<Self>, panel: &str, member: &str, list: &str, item: &str, args: &Value) -> Result<String, String> {
        let get = |k: &str| args[k].as_str().map(|v| v.trim().to_string());
        let (plan, lb, title, worker, state, ver, what) = self.with_list(panel, list, |l| {
            let i = find_task(l, item).ok_or("No such task.")?;
            let lb = labels(&l.items)[i].clone();
            let t = &mut l.items[i];
            let mut what = vec![];
            if let Some(v) = get("goal").filter(|v| *v != t.goal) {
                t.goal = v;
                what.push("goal");
            }
            if let Some(v) = get("how").filter(|v| *v != t.note) {
                t.note = v;
                what.push("how");
            }
            if let Some(v) = get("references").filter(|v| *v != t.refs) {
                t.refs = v;
                what.push("references");
            }
            if let Some(v) = get("accept").filter(|v| *v != t.accept) {
                t.accept = v;
                what.push("accept");
            }
            if let Some(v) = get("forbid").filter(|v| *v != t.forbid) {
                t.forbid = v;
                what.push("forbid");
            }
            if let Some(a) = args["touches"].as_array() {
                let v: Vec<String> = a.iter().filter_map(|x| x.as_str()).map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect();
                if v != t.touches {
                    t.touches = v;
                    what.push("touches");
                }
            }
            if what.is_empty() {
                return Err("Nothing changed: give the fields to change (goal, how, references, accept, forbid, touches).".into());
            }
            t.ver = t.ver.max(1) + 1;
            let note = get("why").filter(|w| !w.is_empty()).map(|w| format!(" — {w}")).unwrap_or_default();
            t.say(member, "edit", format!("v{}: {}{note}", t.ver, what.join(", ")));
            Ok((l.id.clone(), lb, t.text.clone(), t.worker.clone(), t.state, t.ver, what.join(", ")))
        })?;
        self.emit_todos(panel);
        if let Some(w) = worker.filter(|w| w != member && state == TaskState::Doing) {
            let task = format!("{lb}「{title}」");
            let brief = format!("The project agent changed your task {lb} \"{title}\"'s card ({what}): it is version {ver} now. Read it again (task_read), and go on by the new card; hand in with task_done when it's finished.");
            self.poke(panel, &w, &plan, &task, tr!("project.cardChanged", task = task, ver = ver), brief);
        }
        Ok(format!("{lb}'s card is version {ver} now; the change is on its channel."))
    }

    fn ask_human(&self, panel: &str, member: &str, list: &str, item: &str, args: &Value) -> Result<String, String> {
        let q = args["question"].as_str().unwrap_or("").trim().to_string();
        let options: Vec<String> = args["options"].as_array().map(|a| a.iter().filter_map(|o| o.as_str()).map(|o| o.trim().chars().take(30).collect::<String>()).filter(|o| !o.is_empty()).collect()).unwrap_or_default();
        if q.is_empty() || !(2..=4).contains(&options.len()) {
            return Err("Give a `question` and 2–4 short `options` (the main one first).".into());
        }
        let why = args["why"].as_str().unwrap_or("").trim().to_string();
        let ask = Ask { q: q.clone(), why, options, main: 0, kind: String::new(), answer: None, at: now_ms(), answered: None, by: member.to_string() };
        let title = args["title"].as_str().unwrap_or("").trim().to_string();
        if item.is_empty() {
            if title.is_empty() {
                return Err("Give the `task` it is about, or a `title` for a new card that stands for the decision.".into());
            }
            if self.with_ws(panel, |ws| find_list(&mut ws.todo_lists, list).is_none()) {
                self.todo_list_create(panel, list, crate::workspace::PlanKind::Workflow)?;
            }
            let ids = self.todo_add(panel, list, member, vec![vec![super::plans::NewTask { text: title.clone(), assign: Assign::Member(member.to_string()), ver: 1, ..Default::default() }]])?;
            let item = ids.first().cloned().unwrap_or_default();
            return self.ask_on(panel, member, list, &item, ask);
        }
        self.ask_on(panel, member, list, item, ask)
    }

    fn ask_on(&self, panel: &str, member: &str, list: &str, item: &str, ask: Ask) -> Result<String, String> {
        let lb = self.with_list(panel, list, |l| {
            let i = find_task(l, item).ok_or("No such task.")?;
            let lb = labels(&l.items)[i].clone();
            let t = &mut l.items[i];
            if matches!(t.state, TaskState::Done) {
                return Err(format!("{lb} is done already."));
            }
            if t.worker.is_none() {
                t.worker = Some(member.to_string());
            }
            t.state = TaskState::Waiting;
            t.wait = ask.q.clone();
            t.say(member, "ask", ask.q.clone());
            t.ask = Some(ask);
            event(t, member, "ask", None);
            Ok(lb)
        })?;
        self.emit_todos(panel);
        Ok(format!("{lb} waits for the human's choice: you are woken with it. End your turn now unless something else is to be done."))
    }

    /// The human chose one of a question's choices (from the board, the Worker tab or the channel).
    pub fn task_answer(self: &Arc<Self>, panel: &str, list: &str, item: &str, choice: usize) -> Result<(), String> {
        let agent = self.project_agent_here(panel);
        let (plan, lb, title, ask, worker) = self.with_list(panel, list, |l| {
            let i = find_task(l, item).ok_or_else(|| tr!("err.noTask"))?;
            let lb = labels(&l.items)[i].clone();
            let t = &mut l.items[i];
            let a = t.ask.as_mut().filter(|a| a.answer.is_none()).ok_or_else(|| tr!("project.err.noAsk"))?;
            let pick = a.options.get(choice).cloned().ok_or_else(|| tr!("project.err.noAsk"))?;
            a.answer = Some(pick.clone());
            a.answered = Some(now_ms());
            let a = a.clone();
            t.say("you", "answer", pick);
            t.wait.clear();
            event(t, "you", "answered", None);
            Ok((l.id.clone(), lb, t.text.clone(), a, t.worker.clone()))
        })?;
        let pick = ask.answer.clone().unwrap_or_default();
        let task = format!("{lb}「{title}」");
        if ask.kind == "stall" {
            // Recursion asked: 重開 hands it to a new worker, 改派 asks the agent to decide.
            let restart = choice == 0;
            let _ = self.with_ws(panel, |ws| {
                let l = find_list(&mut ws.todo_lists, list)?;
                let i = find_task(l, item)?;
                let t = &mut l.items[i];
                t.state = TaskState::Todo;
                t.worker = None;
                t.attempts = 0;
                Some(())
            });
            if let Some(w) = worker.filter(|w| Some(w) != agent.as_ref()) {
                let (me, panel2, w2) = (self.clone(), panel.to_string(), w.clone());
                let cwd = self.project_lookup.get().and_then(|f| f(panel)).map(|p| p.cwd);
                tokio::spawn(async move { me.remove_agent(&panel2, &w2, cwd).await });
            }
            if !restart {
                if let Some(a) = &agent {
                    let brief = format!("The human wants task {lb} \"{title}\" handed to someone else (its worker had stopped answering, or none could be added). Change who does it (task_write, or a new task with `worker`), or do it yourself, then let the plan go on.");
                    let _ = self.with_ws(panel, |ws| {
                        let l = find_list(&mut ws.todo_lists, list)?;
                        let i = find_task(l, item)?;
                        l.items[i].state = TaskState::Waiting;
                        l.items[i].wait = tr!("project.wait.reassign");
                        Some(())
                    });
                    self.poke(panel, a, &plan, &task, tr!("project.chose", task = task, pick = pick), brief);
                }
            }
            self.emit_todos(panel);
            self.kick(panel);
            return Ok(());
        }
        // The agent's question: the task goes on with whoever holds it, woken with the choice.
        let holder = worker.clone().or(agent.clone());
        let _ = self.with_ws(panel, |ws| {
            let l = find_list(&mut ws.todo_lists, list)?;
            let i = find_task(l, item)?;
            l.items[i].state = TaskState::Doing;
            Some(())
        });
        self.emit_todos(panel);
        if let Some(h) = holder {
            let brief = format!(
                "The human answered your question on task {lb} \"{title}\": \"{}\" — they chose \"{pick}\". Carry on with that: do what it means, say on the task's channel what came of it (channel_post), and finish the task (task_done, or task_review if it was a worker's).",
                ask.q
            );
            self.poke(panel, &h, &plan, &task, tr!("project.chose", task = task, pick = pick), brief);
        }
        Ok(())
    }

    fn task_review(self: &Arc<Self>, panel: &str, member: &str, list: &str, item: &str, args: &Value) -> Result<String, String> {
        let pass = args["pass"].as_bool().ok_or("Say `pass`: true or false.")?;
        let reason = args["reason"].as_str().unwrap_or("").trim().to_string();
        if reason.is_empty() {
            return Err("Say in `reason` what you checked (passing) or what is missing (sending back).".into());
        }
        // Passed: its branch goes into the goal's first; a conflict sends it back instead.
        let mut reason = reason;
        let mut pass = pass;
        let (pid, tid, wt) = self.with_ws(panel, |ws| {
            let l = find_list(&mut ws.todo_lists, list)?;
            let i = find_task(l, item)?;
            Some((l.id.clone(), l.items[i].id.clone(), l.items[i].worktree.clone()))
        }).ok_or("No such task.")?;
        let cwd = self.project_lookup.get().and_then(|f| f(panel)).map(|p| p.cwd).unwrap_or_default();
        if pass && wt.is_some() {
            if let Err(e) = super::worktree::merge_task(&cwd, &pid, &tid) {
                pass = false;
                reason = format!("Its branch doesn't merge into the goal's ({}): {e}\nBring the goal's branch into yours (`git merge {}` in your copy), settle the conflict, check again, and hand in.", super::worktree::goal_branch(&pid), super::worktree::goal_branch(&pid));
            }
        }
        let (plan, lb, title, worker, maxed) = self.with_list(panel, list, |l| {
            let i = find_task(l, item).ok_or("No such task.")?;
            let lb = labels(&l.items)[i].clone();
            let t = &mut l.items[i];
            if t.state != TaskState::Review {
                return Err(format!("{lb} isn't handed in for review."));
            }
            let w = t.worker.clone();
            if pass {
                t.state = TaskState::Done;
                t.done_by = w.clone();
                t.worker = None;
                t.say(member, "pass", reason.clone());
                event(t, member, "done", None);
                return Ok((l.id.clone(), lb, t.text.clone(), w, false));
            }
            t.backs += 1;
            t.say(member, "back", reason.clone());
            if t.backs > REVIEW_BACKS {
                t.state = TaskState::Waiting;
                t.wait = tr!("project.wait.backs", n = REVIEW_BACKS);
                event(t, member, "wait", None);
                return Ok((l.id.clone(), lb, t.text.clone(), w, true));
            }
            t.state = TaskState::Doing;
            t.error = reason.clone();
            event(t, member, "back", None);
            Ok((l.id.clone(), lb, t.text.clone(), w, false))
        })?;
        self.emit_todos(panel);
        self.kick(panel);
        let task = format!("{lb}「{title}」");
        if pass {
            if wt.is_some() {
                super::worktree::remove_task(&cwd, &tid, true);
                return Ok(format!("{lb} passed: done, merged into the goal's branch {}. Its worker leaves; the plan goes on. When the goal is done, ask the human (ask_human) whether to merge {} into their branch.", super::worktree::goal_branch(&pid), super::worktree::goal_branch(&pid)));
            }
            return Ok(format!("{lb} passed: done. Its worker leaves; the plan goes on."));
        }
        if maxed {
            return Ok(format!("{lb} was sent back {REVIEW_BACKS} times already: it waits for the human now. Tell them in the chat what is in the way."));
        }
        if let Some(w) = worker {
            let brief = format!("The project agent sent your task {lb} \"{title}\" back:\n{reason}\n\nFix exactly that, check it, and hand it in again with task_done.");
            self.poke(panel, &w, &plan, &task, tr!("project.sentBack", task = task), brief);
        }
        Ok(format!("{lb} sent back: its worker is woken with your reason."))
    }

    fn worker_stop(self: &Arc<Self>, panel: &str, list: &str, item: &str, reason: &str) -> Result<String, String> {
        let worker = self.with_list(panel, list, |l| {
            let i = find_task(l, item).ok_or("No such task.")?;
            let t = &mut l.items[i];
            let w = t.worker.clone().ok_or("Nobody is on that task.")?;
            t.state = TaskState::Todo;
            t.worker = None;
            t.say("auto", "restart", reason.to_string());
            event(t, "auto", "release", None);
            Ok(w)
        })?;
        if self.project_role(panel, &worker) == Role::Agent {
            return Ok("That task was yours: it is back to be handed out.".into());
        }
        self.emit_todos(panel);
        let (me, panel2) = (self.clone(), panel.to_string());
        let cwd = self.project_lookup.get().and_then(|f| f(panel)).map(|p| p.cwd);
        tokio::spawn(async move {
            me.remove_agent(&panel2, &worker, cwd).await;
            me.kick(&panel2);
        });
        Ok("Its worker is stopped and leaves; the task goes to a new worker when the plan hands it out.".into())
    }

    /// The project's workers in its agent chat now.
    pub(crate) fn temp_workers(&self, panel: &str) -> Vec<String> {
        self.with_ws(panel, |ws| ws.members.iter().filter(|m| m.temp_task.is_some()).map(|m| m.id.clone()).collect())
    }

    /// Where a project's worker works: its task's own copy of the project.
    pub(crate) fn member_dir(&self, panel: &str, member: &str) -> Option<String> {
        self.with_ws(panel, |ws| {
            let task = ws.members.iter().find(|m| m.id == member)?.temp_task.clone()?;
            ws.todo_lists.iter().flat_map(|l| &l.items).find(|t| t.id == task)?.worktree.clone()
        })
        .filter(|d| std::path::Path::new(d).is_dir())
    }

    /// Before a worker is added for a task: its own copy of the project (in a repository).
    pub(crate) fn prepare_worktree(&self, panel: &str, plan: &str, task: &str) -> Result<(), String> {
        let Some(cwd) = self.project_lookup.get().and_then(|f| f(panel)).map(|p| p.cwd) else { return Ok(()) };
        if let Some(dir) = super::worktree::task_dir(&cwd, plan, task)? {
            let d = dir.to_string_lossy().to_string();
            self.with_ws(panel, |ws| {
                if let Some(t) = ws.todo_lists.iter_mut().flat_map(|l| l.items.iter_mut()).find(|t| t.id == task) {
                    if t.worktree.as_deref() != Some(d.as_str()) {
                        t.say("auto", "note", tr!("project.ownCopy", branch = super::worktree::task_branch(task)));
                    }
                    t.worktree = Some(d.clone());
                }
            });
        }
        Ok(())
    }

    fn worker_start(self: &Arc<Self>, panel: &str, member: &str, list: &str, item: &str, worker: &str, reason: &str) -> Result<String, String> {
        let assign = match worker.trim().to_lowercase().as_str() {
            "self" => Assign::Member(member.to_string()),
            "claude" => Assign::Agent("sonnet".into()),
            "codex" => Assign::Agent("codex:".into()),
            w if w.starts_with("codex:") => Assign::Agent(w.to_string()),
            w if w.starts_with("claude:") => Assign::Agent(w.trim_start_matches("claude:").to_string()),
            w => return Err(format!("`worker` is \"self\", \"claude\", \"codex\", \"claude:<model>\" or \"codex:<model>\", not \"{w}\".")),
        };
        let old = self.with_list(panel, list, |l| {
            let i = find_task(l, item).ok_or("No such task.")?;
            let t = &mut l.items[i];
            if matches!(t.state, TaskState::Done) {
                return Err("That task is done.".into());
            }
            let old = t.worker.clone();
            t.assign = assign.clone();
            t.state = TaskState::Todo;
            t.worker = None;
            t.attempts = 0;
            t.say(member, "restart", format!("{worker}{}", if reason.is_empty() { String::new() } else { format!(" — {reason}") }));
            event(t, member, "release", None);
            Ok(old)
        })?;
        self.emit_todos(panel);
        if let Some(w) = old.filter(|w| w != member && self.project_role(panel, w) != Role::Agent) {
            let (me, panel2) = (self.clone(), panel.to_string());
            let cwd = self.project_lookup.get().and_then(|f| f(panel)).map(|p| p.cwd);
            tokio::spawn(async move {
                me.remove_agent(&panel2, &w, cwd).await;
                me.kick(&panel2);
            });
        } else {
            self.kick(panel);
        }
        Ok(format!("It goes to {worker} now: Recursion hands it out as soon as it may start."))
    }

    fn run_approved(&self, panel: &str, list: &str, item: &str, command: &str) -> Result<String, String> {
        let command = command.trim();
        if !super::worktree::guarded(command) {
            return Err("That command needs nobody's choice: run it yourself. run_approved is for what only the human may let run (push, merge, tag, release, publish).".into());
        }
        let ok = self.with_ws(panel, |ws| {
            let l = find_list(&mut ws.todo_lists, list)?;
            let t = &l.items[find_task(l, item)?];
            let a = t.ask.as_ref()?;
            let main = a.options.get(a.main).cloned()?;
            let ran = t.channel.iter().any(|c| c.kind == "ran" && c.at >= a.answered.unwrap_or(0));
            Some((a.answer.as_deref() == Some(main.as_str()), ran, a.q.clone(), main))
        });
        let Some((chose, ran, q, main)) = ok else { return Err("That task has no question the human answered: ask them first (ask_human), with what you mean to run.".into()) };
        if !chose {
            return Err(format!("The human didn't choose \"{main}\" for \"{q}\": it isn't to be run."));
        }
        if ran {
            return Err("Already run once for that answer: ask again for another time.".into());
        }
        let cwd = self.project_lookup.get().and_then(|f| f(panel)).map(|p| p.cwd).ok_or("No project.")?;
        let out = std::process::Command::new("sh").arg("-c").arg(command).current_dir(&cwd).env("GIT_TERMINAL_PROMPT", "0").output().map_err(|e| e.to_string())?;
        let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        let text: String = text.chars().rev().take(3000).collect::<Vec<_>>().into_iter().rev().collect();
        let status = if out.status.success() { "ok" } else { "failed" };
        let _ = self.with_list(panel, list, |l| {
            let i = find_task(l, item).ok_or("")?;
            l.items[i].say("auto", "ran", format!("`{command}` — {status}"));
            Ok(())
        });
        self.emit_todos(panel);
        Ok(format!("Ran `{command}` in {cwd}: {status}.\n{text}"))
    }

    fn resources_text(&self, panel: &str) -> String {
        let p = self.project_lookup.get().and_then(|f| f(panel));
        let lim = *self.auto_limits.lock().unwrap();
        let mut out = vec![];
        out.push(format!("Memory used: {}% (no new worker past {}%)", mem_used_pct().map(|m| m.to_string()).unwrap_or("?".into()), lim.mem_pct));
        if let Some(l) = load_avg() {
            out.push(format!("CPU load: {l}"));
        }
        if let Some(d) = p.as_ref().and_then(|p| disk_free(&p.cwd)) {
            out.push(format!("Disk: {d}"));
        }
        let now = now_ms();
        let workers: Vec<String> = self.with_ws(panel, |ws| {
            ws.members
                .iter()
                .filter(|m| m.temp_task.is_some())
                .map(|m| {
                    let t = ws.todo_lists.iter().flat_map(|l| &l.items).find(|t| Some(&t.id) == m.temp_task.as_ref());
                    let since = t.and_then(|t| t.log.iter().rev().find(|e| e.what == "claim")).map(|e| (now.saturating_sub(e.at) / 60_000).to_string()).unwrap_or("?".into());
                    format!("- @{} ({:?}{}) on \"{}\" — {}, {since} min", m.alias, m.kind, m.model.as_deref().map(|x| format!(" {x}")).unwrap_or_default(), t.map(|t| t.text.as_str()).unwrap_or("?"), if m.status == MemberStatus::Idle { "idle" } else { "working" })
                })
                .collect()
        });
        let limits = p.map(|p| p.limits).unwrap_or_default();
        out.push(format!("Workers: {} here (at most {} in this project, {} per goal, {} on this machine)", workers.len(), limits.workers, limits.per_goal, lim.max_workers));
        out.extend(workers);
        for a in self.accounts.list() {
            let used = a.usage.get("five_hour").copied().unwrap_or(0.0);
            out.push(format!("Account {} ({:?}): 5-hour quota {}% used{}", a.name, a.kind, (used * 100.0).round(), if a.logged_in { "" } else { ", not logged in" }));
        }
        out.join("\n")
    }

    /// A worker couldn't be added for a task (its copy of the project, its account…): the task
    /// waits on its card with what went wrong, for the human to try again or have it handed on.
    pub(super) fn project_add_failed(&self, panel: &str, plan: &str, task: &str, why: &str) {
        let _ = self.with_ws(panel, |ws| {
            let t = ws.todo_lists.iter_mut().find(|l| l.id == plan)?.items.iter_mut().find(|t| t.id == task)?;
            t.state = TaskState::Waiting;
            t.worker = None;
            t.wait = tr!("project.wait.addFailed");
            t.say("auto", "stall", tr!("project.addFailed", why = why));
            t.ask = Some(Ask { q: tr!("project.addQ"), why: why.to_string(), options: vec![tr!("project.retry"), tr!("project.reassign")], main: 0, kind: "stall".into(), answer: None, at: now_ms(), answered: None, by: "auto".into() });
            event(t, "auto", "ask", None);
            Some(())
        });
        self.emit_todos(panel);
    }

    /// A project worker's task stalled (no sign of life for its limit): the first time Recursion
    /// restarts it on a new worker, the next time it asks the human (restart or reassign).
    pub(super) fn project_stalled(self: &Arc<Self>, panel: &str, plan: &str, task: &str, worker: &str) {
        let restarted_before = self.with_ws(panel, |ws| ws.todo_lists.iter().flat_map(|l| &l.items).find(|t| t.id == task).is_some_and(|t| t.channel.iter().any(|c| c.kind == "restart" && c.by == "auto")));
        let _ = self.with_ws(panel, |ws| {
            let t = ws.todo_lists.iter_mut().find(|l| l.id == plan)?.items.iter_mut().find(|t| t.id == task)?;
            if restarted_before {
                t.state = TaskState::Waiting;
                t.wait = tr!("project.wait.stall");
                t.say("auto", "stall", tr!("project.stallAsk", n = stall_min()));
                t.ask = Some(Ask { q: tr!("project.stallQ"), why: tr!("project.stallWhy", n = stall_min()), options: vec![tr!("project.restart"), tr!("project.reassign")], main: 0, kind: "stall".into(), answer: None, at: now_ms(), answered: None, by: "auto".into() });
                event(t, "auto", "ask", None);
            } else {
                t.state = TaskState::Todo;
                t.worker = None;
                t.say("auto", "restart", tr!("project.restarted", n = stall_min()));
                event(t, "auto", "release", None);
            }
            Some(())
        });
        self.emit_todos(panel);
        if !restarted_before {
            let (me, panel2, w) = (self.clone(), panel.to_string(), worker.to_string());
            let cwd = self.project_lookup.get().and_then(|f| f(panel)).map(|p| p.cwd);
            tokio::spawn(async move {
                me.remove_agent(&panel2, &w, cwd).await;
                me.kick(&panel2);
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::Member;

    fn member(id: &str) -> Member {
        serde_json::from_value(json!({ "id": id, "kind": "claude", "alias": id })).unwrap()
    }

    /// A project whose agent is "lead" in this chat; a frozen other chat.
    fn project() -> (Arc<Hub>, String) {
        let hub = Hub::new();
        let panel = crate::model::new_id();
        hub.with_ws(&panel, |ws| ws.members.push(member("lead")));
        let p = panel.clone();
        hub.set_project_lookup(move |x| {
            Some(super::super::Project { id: "s".into(), cwd: std::env::temp_dir().to_string_lossy().into(), prompt: String::new(), picks: vec![], skills: vec![], rules: vec![], agent: Some((p.clone(), "lead".into())), limits: Default::default(), chats: vec![p.clone(), "other".into()] }).filter(|_| !x.is_empty())
        });
        (hub, panel)
    }

    fn worker_for(hub: &Hub, panel: &str, task_no: usize) -> (String, String) {
        let (plan, task) = hub.with_ws(panel, |ws| (ws.todo_lists[0].id.clone(), ws.todo_lists[0].items[task_no].id.clone()));
        let mut w = member("w1");
        w.temp_run = Some(plan.clone());
        w.temp_task = Some(task.clone());
        hub.with_ws(panel, |ws| {
            ws.members.push(w);
            let t = &mut ws.todo_lists[0].items[task_no];
            t.state = TaskState::Doing;
            t.worker = Some("w1".into());
        });
        (plan, task)
    }

    #[test]
    fn appointed_again_the_one_before_takes_the_model_picked_and_another_kind_is_not_it() {
        use crate::workspace::AgentKind;
        let (hub, p) = project();
        hub.update_member(&p, "lead", |m| m.model = Some("sonnet".into()));
        assert!(hub.reuse_as_agent(&p, "lead", AgentKind::Claude, &Some("opus".into()), &None));
        assert_eq!(hub.with_ws(&p, |ws| ws.members[0].model.clone()).as_deref(), Some("opus"), "the model picked, not the one it had");
        assert!(!hub.reuse_as_agent(&p, "lead", AgentKind::Codex, &None, &None), "a Codex asked for: a new member");
        assert!(!hub.reuse_as_agent(&p, "lead", AgentKind::Claude, &None, &Some("other-account".into())), "another account: a new member");
    }

    #[test]
    fn every_tool_of_project_mode_reaches_its_handler() {
        // The MCP side sends these on by `is_own`; one missing answered "Unknown tool" (worker_start did).
        for t in tools().as_array().unwrap() {
            let n = t["name"].as_str().unwrap();
            assert!(n.starts_with("task_") || is_own(n), "{n} is not routed");
        }
    }

    #[test]
    fn paths_overlap_when_one_is_in_the_other_or_either_is_the_whole_project() {
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(touches_overlap(&v(&[]), &v(&["ui/src"])));
        assert!(touches_overlap(&v(&["ui/src"]), &v(&["ui/src/App.tsx"])));
        assert!(touches_overlap(&v(&["./crates/"]), &v(&["crates/recursiond/src/main.rs"])));
        assert!(!touches_overlap(&v(&["ui/src"]), &v(&["crates"])));
        assert!(!touches_overlap(&v(&["ui/src/App.tsx"]), &v(&["ui/src/Apps.tsx"])));
    }

    #[tokio::test]
    async fn the_agents_cards_keep_versions_go_to_workers_of_their_own_and_are_queued() {
        let (hub, p) = project();
        let r = hub.todo_tool(&p, "lead", "task_add", &json!({ "plan": "goal", "kind": "workflow", "steps": [{ "title": "change", "accept": "tests pass", "touches": ["ui/src"] }, { "title": "tiny", "worker": "self" }] })).unwrap();
        assert!(r.contains("queued"), "{r}");
        let l = hub.with_ws(&p, |ws| ws.todo_lists[0].clone());
        assert!(l.auto.is_some());
        assert_eq!((l.items[0].ver, l.items[0].timeout_m, l.items[0].accept.as_str()), (1, Some(stall_min()), "tests pass"));
        assert!(matches!(&l.items[0].assign, Assign::Agent(_)));
        assert_eq!(l.items[1].assign, Assign::Member("lead".into()));
        assert!(!hub.tool_allowed(&p, "lead", "task_claim"));
        assert!(hub.tool_allowed(&p, "lead", "ask_human"));
    }

    #[tokio::test]
    async fn a_worker_reads_and_hands_in_its_own_task_only_and_never_changes_a_card() {
        let (hub, p) = project();
        hub.todo_tool(&p, "lead", "task_add", &json!({ "plan": "goal", "kind": "workflow", "steps": [[{ "title": "a", "touches": ["a"] }, { "title": "b", "touches": ["b"] }]] })).unwrap();
        worker_for(&hub, &p, 0);
        assert!(!hub.tool_allowed(&p, "w1", "task_write"));
        assert!(!hub.tool_allowed(&p, "w1", "ask_human"));
        assert!(hub.tool_allowed(&p, "w1", "task_done"));
        assert!(hub.tool_allowed(&p, "w1", "channel_post"));
        assert!(hub.todo_tool(&p, "w1", "task_write", &json!({ "plan": "goal", "task": "1.1", "goal": "x" })).is_err());
        assert!(hub.todo_tool(&p, "w1", "task_done", &json!({ "plan": "goal", "task": "1.2", "result": "x" })).is_err());
        // Not a project member: the agent's own tools are out of reach elsewhere.
        assert_eq!(hub.project_tool_ok("elsewhere", "x", "ask_human"), Some(false));
        // Handed in: to be reviewed, not done; made from version 1.
        hub.todo_tool(&p, "w1", "task_done", &json!({ "plan": "goal", "task": "1.1", "result": "did it" })).unwrap();
        let t = hub.with_ws(&p, |ws| ws.todo_lists[0].items[0].clone());
        assert_eq!((t.state, t.result_ver, t.worker.as_deref()), (TaskState::Review, Some(1), Some("w1")));
        assert_eq!(t.channel.last().map(|c| c.kind.as_str()), Some("result"));
    }

    #[tokio::test]
    async fn the_agent_changes_a_card_sends_back_and_passes() {
        let (hub, p) = project();
        hub.todo_tool(&p, "lead", "task_add", &json!({ "plan": "goal", "kind": "todo", "steps": [{ "title": "a" }] })).unwrap();
        worker_for(&hub, &p, 0);
        hub.todo_tool(&p, "lead", "task_write", &json!({ "plan": "goal", "task": "1", "accept": "a test", "why": "forgot" })).unwrap();
        let t = hub.with_ws(&p, |ws| ws.todo_lists[0].items[0].clone());
        assert_eq!(t.ver, 2);
        assert!(t.channel.iter().any(|c| c.kind == "edit" && c.text.contains("v2")));
        hub.todo_tool(&p, "w1", "task_done", &json!({ "plan": "goal", "task": "1", "result": "r" })).unwrap();
        hub.todo_tool(&p, "lead", "task_review", &json!({ "plan": "goal", "task": "1", "pass": false, "reason": "no test" })).unwrap();
        let t = hub.with_ws(&p, |ws| ws.todo_lists[0].items[0].clone());
        assert_eq!((t.state, t.error.as_str(), t.backs), (TaskState::Doing, "no test", 1));
        hub.todo_tool(&p, "w1", "task_done", &json!({ "plan": "goal", "task": "1", "result": "r2" })).unwrap();
        hub.todo_tool(&p, "lead", "task_review", &json!({ "plan": "goal", "task": "1", "pass": true, "reason": "ran it" })).unwrap();
        let t = hub.with_ws(&p, |ws| ws.todo_lists[0].items[0].clone());
        assert_eq!((t.state, t.done_by.as_deref(), t.worker.as_deref()), (TaskState::Done, Some("w1"), None));
        // Its task through, the worker leaves; one added for a task not handed to it yet stays.
        assert_eq!(hub.with_ws(&p, |ws| super::super::auto::leavers(ws)), vec!["w1".to_string()]);
        hub.todo_tool(&p, "lead", "task_add", &json!({ "plan": "goal", "steps": [{ "title": "b" }] })).unwrap();
        let (plan, b) = hub.with_ws(&p, |ws| (ws.todo_lists[0].id.clone(), ws.todo_lists[0].items[1].id.clone()));
        let mut w2 = member("w2");
        w2.temp_run = Some(plan);
        w2.temp_task = Some(b);
        hub.with_ws(&p, |ws| ws.members.push(w2));
        assert!(!hub.with_ws(&p, |ws| super::super::auto::leavers(ws)).contains(&"w2".to_string()));
    }

    #[tokio::test]
    async fn what_only_the_human_decides_waits_on_a_card_until_they_choose() {
        let (hub, p) = project();
        hub.todo_tool(&p, "lead", "task_add", &json!({ "plan": "goal", "kind": "workflow", "steps": [{ "title": "a" }] })).unwrap();
        assert!(hub.todo_tool(&p, "lead", "ask_human", &json!({ "plan": "goal", "question": "merge?", "options": ["only one"] })).is_err());
        hub.todo_tool(&p, "lead", "ask_human", &json!({ "plan": "goal", "title": "Merge fix", "question": "Merge into main?", "options": ["Merge", "Not yet"] })).unwrap();
        let t = hub.with_ws(&p, |ws| ws.todo_lists[0].items.iter().find(|t| t.text == "Merge fix").cloned().unwrap());
        assert_eq!((t.state, t.worker.as_deref()), (TaskState::Waiting, Some("lead")));
        hub.task_answer(&p, "goal", &t.id, 0).unwrap();
        let t = hub.with_ws(&p, |ws| ws.todo_lists[0].items.iter().find(|t| t.text == "Merge fix").cloned().unwrap());
        assert_eq!((t.state, t.ask.as_ref().and_then(|a| a.answer.as_deref())), (TaskState::Doing, Some("Merge")));
        assert!(hub.task_answer(&p, "goal", &t.id, 1).is_err());
    }

    #[test]
    fn a_task_waits_while_one_touching_the_same_paths_is_done_and_each_gets_its_own_worker() {
        use crate::workspace::{Auto, Plan};
        let mut l: Plan = serde_json::from_value(json!({ "id": "g", "num": 1, "name": "g", "created": 0, "kind": "workflow" })).unwrap();
        for (id, touches) in [("a", vec!["ui"]), ("b", vec!["ui/x.ts"]), ("c", vec!["crates"])] {
            let mut t: crate::workspace::Task = serde_json::from_value(json!({ "id": id, "num": 0, "text": id, "by": "lead", "created": 0, "group": 1 })).unwrap();
            t.touches = touches.iter().map(|s| s.to_string()).collect();
            t.assign = Assign::Agent(String::new());
            l.items.push(t);
        }
        l.auto = Some(Auto::default());
        let ok = |_: &str| None;
        let mut pool = super::super::auto::Pool { room: 5, project: true, running: vec![], full_why: None, coming: vec![], ok: &ok, adds: vec![] };
        let (wakes, lines, _) = super::super::auto::hand_out_for_test(&mut l, &[], &mut pool);
        assert!(wakes.is_empty());
        // a and c get a worker each; b waits for a (inside ui/).
        let adds: Vec<Option<String>> = pool.adds.iter().map(|a| a.task_id.clone()).collect();
        assert_eq!(adds, vec![Some("a".to_string()), Some("c".to_string())]);
        assert!(lines.iter().any(|(_, t)| t.contains('b')), "{lines:?}");
    }
}
