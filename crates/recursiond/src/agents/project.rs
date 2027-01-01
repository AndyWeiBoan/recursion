//! Swarm: one agent of a chat leads a piece of work, workers of its own do it.
//!
//! The human casts `/Swarm` naming exactly one agent of the chat (`swarm_start`); from then on it
//! leads a swarm there, until the plans it lays out are over (`swarm_settle`). Several agents of a
//! chat may lead at once, each its own plans (`Plan::lead`). It lays the work out as plans of the chat, a task card each; Recursion
//! hands each task to a worker of its own, added for that one task with nothing of the chat
//! (agents/auto.rs), and wakes it with the card. The worker asks on the task's channel
//! (`channel_post`) and hands in what came of it (`task_done`): the task is then to be reviewed, not
//! done; the leader passes it or sends it back (`task_review`). Only the leader changes a card (each
//! change a new version, said on the channel, its worker woken to read it again). What only the
//! human may decide goes to them as a question with choices (`ask_human`), answered on the plan's
//! card in the chat. The chat's other agents carry on as before.
//!
//! Tools are given by role, and checked again when called: the leader's (lay out, change, review,
//! ask the human) and the worker's (read its card, post on its channel, hand in, fail).

use super::plans::{event, find_list, find_task, labels};
use super::{msg, Hub};
use crate::i18n::tr;
use crate::workspace::{now_ms, Ask, Assign, Body, MemberStatus, TaskState};
use serde_json::{json, Value};
use std::sync::Arc;

/// Minutes a worker may show no sign of life before Recursion restarts it (then asks the human);
/// RECURSION_stall_min() changes it (a drill).
pub fn stall_min() -> u32 {
    std::env::var("RECURSION_stall_min()").ok().and_then(|v| v.parse().ok()).filter(|n| *n > 0).unwrap_or(5)
}
/// Seconds a command the human let run may take (a release waits on its build).
const RUN_APPROVED_MAX_S: u64 = 60 * 60;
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

/// What the swarm's leader is told, above its project's brief.
pub const AGENT_GUIDE: &str = "[Recursion] You lead a swarm in this chat (the human cast /Swarm naming you) until the plans you lay out are over; then you are a regular agent again. Others may lead swarms of their own here: each changes only its own plans. You don't do the work yourself: turn what the human wants into a plan (task_add, named in a few plain words in the human's language, e.g. 研究類似專案的 UI, never an id) with a card per task (title, goal, accept, forbid, touches, how), small enough for one worker, and tasks that may run alongside in the same step. Recursion shows the plan to the human as one card in this chat that updates by itself, so don't paste the plan or progress tables into your replies. It hands each task to a fresh worker of its own (worker: claude/codex/<model>: pick per task, e.g. Codex to check Claude's work; or \"self\" for a small thing you do yourself; worker_start changes who). In a git repository each worker works in its own copy of the project on its own branch; what passes your review is merged into the plan's branch rq/goal-<plan id>, never into the human's branch by itself. Look at resources before laying out much at once. Workers ask you on the task's channel (you are woken): answer with channel_post, or change the card (task_write: a new version, the worker is told). The plan is a draft. After each hand-in, adjust it: add what it showed is missing (a follow-up, a check, a review by the other kind), change or drop tasks not started, or end early once the goal is met or the direction proves wrong — say why in a line; ask the human first if it changes what they asked for. Tools: task_add (steps at the end), task_write, task_remove, worker_stop. A worker hands in: review it in its copy yourself (open the files, run the test, open the page) and task_review pass or back with exactly what is missing. Decide what is yours without asking: which kind of worker when one can't start (Recursion says why: hand it to the other kind), trying again, splitting a task, a fresh worker of either kind for an independent review; say in a line what you decided. Anything only the human may decide goes to them with ask_human, choices they click on the plan's card: picking between directions, merging into their branch, pushing, a release, deleting, spending more. You cannot push, merge, tag or release yourself: once they chose the main option, run it with run_approved. Say in a few lines what you set going; at each milestone, a line or two on what passed and what you checked yourself; when it is done, what came of it.\n\n";

/// What only a worker may use, besides reading, its channel and handing in.
const WORKER_TOOLS: &[&str] = &[
    "task_plans", "task_read", "task_done", "task_fail", "channel_post", "chat_read", "file_share", "doc_write", "doc_read", "doc_list", "diagram_write", "file_open", "terminal_open", "wiki_read", "memory_search", "knowledge_search", "knowledge_read", "lesson_write",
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
            "description": "Project agent only: hand a task to a new worker on this model (\"claude\" or \"codex\": the model set in Settings for that kind; \"claude:<model>\", \"codex:<model>\": one resources lists), or to yourself (\"self\"). A worker already on it is stopped first; the new one starts from the card (and the same copy of the project, so its work so far stays).",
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

    /// Who lead a swarm in this chat now (member ids), those still members.
    pub(crate) fn leads_here(&self, panel: &str) -> Vec<String> {
        self.with_ws(panel, |ws| ws.leads.iter().map(|l| l.member.clone()).filter(|id| ws.members.iter().any(|m| &m.id == id)).collect())
    }

    /// Whether this member leads a swarm here now.
    pub(crate) fn is_lead(&self, panel: &str, member: &str) -> bool {
        self.leads_here(panel).iter().any(|l| l == member)
    }

    /// Who leads this plan (found by id, #number or name): its leader, while still a member.
    pub(crate) fn lead_of(&self, panel: &str, plan: &str) -> Option<String> {
        self.with_ws(panel, |ws| {
            let lead = find_list(&mut ws.todo_lists, plan)?.lead.clone()?;
            ws.members.iter().any(|m| m.id == lead).then_some(lead)
        })
    }

    /// What a member may do without asking.
    pub fn member_mode(&self, panel: &str, member: &str) -> Option<crate::workspace::PermMode> {
        self.with_ws(panel, |ws| ws.members.iter().find(|m| m.id == member).map(|m| m.mode))
    }

    /// Whether a plan of this chat (its name or #n) is a swarm's: laid out by its leader.
    pub(crate) fn is_swarm_plan(&self, panel: &str, plan: &str) -> bool {
        self.with_ws(panel, |ws| find_list(&mut ws.todo_lists, plan).is_some_and(|l| l.lead.is_some()))
    }

    /// A leader laid out (or added to) a plan: it is that swarm's, and the leader leads till it is over.
    pub(crate) fn swarm_claim(&self, panel: &str, plan: &str, member: &str) {
        self.with_ws(panel, |ws| {
            let Some(l) = find_list(&mut ws.todo_lists, plan) else { return };
            if l.lead.as_deref().is_some_and(|x| x != member) {
                return;
            }
            l.lead = Some(member.to_string());
            let id = l.id.clone();
            if let Some(ld) = ws.leads.iter_mut().find(|ld| ld.member == member) {
                if !ld.plans.contains(&id) {
                    ld.plans.push(id);
                }
            }
        });
    }

    /// A project agent appointed before swarms: it leads a swarm here now (its plans carry on).
    pub fn swarm_adopt(&self, panel: &str, member: &str) {
        self.with_ws(panel, |ws| {
            if !ws.leads.iter().any(|l| l.member == member) && ws.members.iter().any(|m| m.id == member) {
                let plans = ws.todo_lists.iter_mut().filter(|l| l.from.is_none() && l.items.iter().any(|t| t.by == member)).map(|l| {
                    l.lead = Some(member.to_string());
                    l.id.clone()
                }).collect();
                ws.leads.push(crate::workspace::Lead { member: member.to_string(), plans });
            }
        });
        self.save_now(panel);
    }

    /// `/Swarm @x`: x leads a swarm in this chat, until the plans it lays out are over. Several
    /// agents may lead at once, each its own plans. Its process starts again to get a leader's
    /// tools; its conversation is kept.
    pub async fn swarm_start(self: &Arc<Self>, panel: &str, leader: &str) -> Result<(), String> {
        let ok = self.with_ws(panel, |ws| ws.members.iter().any(|m| m.id == leader && m.temp_run.is_none() && m.temp_task.is_none()));
        if !ok {
            return Err(tr!("swarm.err.leader"));
        }
        let new = self.with_ws(panel, |ws| {
            if ws.leads.iter().any(|l| l.member == leader) {
                return false;
            }
            ws.leads.push(crate::workspace::Lead { member: leader.to_string(), plans: vec![] });
            true
        });
        if !new {
            return Ok(());
        }
        self.restart_member(panel, leader).await;
        let alias = self.alias_of(panel, leader).unwrap_or_default();
        self.system(panel, "system", tr!("swarm.lead", alias = alias), false);
        self.swarm_changed(panel);
        Ok(())
    }

    fn swarm_changed(&self, panel: &str) {
        let leads = self.with_ws(panel, |ws| ws.leads.clone());
        self.rt(panel, |r| r.roster_version += 1);
        self.emit(json!({ "t": "ws_swarm", "panel": panel, "leads": leads }));
        self.save_now(panel);
    }

    /// Leaders whose plans are all over (done, ended, or taken away), when quiet: they lead no
    /// more, and start again as the agents they were (no leader's guide, push and release theirs
    /// again). A leader that left the chat is dropped.
    pub(crate) fn swarm_settle(self: &Arc<Self>, panel: &str) {
        let (gone, dropped) = self.with_ws(panel, |ws| {
            let over = |id: &String| {
                ws.todo_lists.iter().find(|l| &l.id == id).is_none_or(|l| l.ended.is_some() || (!l.items.is_empty() && l.items.iter().all(super::plans::through)))
            };
            let (mut gone, mut dropped) = (vec![], false);
            let mut keep = vec![];
            for ld in std::mem::take(&mut ws.leads) {
                match ws.members.iter().find(|m| m.id == ld.member) {
                    None => dropped = true,
                    Some(m) if m.status == MemberStatus::Idle && !ld.plans.is_empty() && ld.plans.iter().all(over) => gone.push(ld.member),
                    Some(_) => keep.push(ld),
                }
            }
            ws.leads = keep;
            (gone, dropped)
        });
        if gone.is_empty() && !dropped {
            return;
        }
        for m in &gone {
            let alias = self.alias_of(panel, m).unwrap_or_default();
            self.system(panel, "system", tr!("swarm.ended", alias = alias), false);
        }
        self.swarm_changed(panel);
        let hub = self.clone();
        let panel = panel.to_string();
        tokio::spawn(async move {
            for m in gone {
                hub.restart_member(&panel, &m).await;
            }
        });
    }

    pub(crate) fn project_role(&self, panel: &str, member: &str) -> Role {
        if self.is_lead(panel, member) {
            return Role::Agent;
        }
        self.with_ws(panel, |ws| {
            let m = ws.members.iter().find(|m| m.id == member)?;
            let plan = m.temp_run.clone()?;
            // A worker of a swarm's plan (not of a workflow's run).
            ws.todo_lists.iter().find(|l| l.id == plan)?.lead.as_ref()?;
            Some(Role::Worker { plan, task: m.temp_task.clone()? })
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






    /// Project mode's own tools, and its say on the task tools (None: the usual task tool does).
    pub(super) fn project_tool(self: &Arc<Self>, panel: &str, member: &str, name: &str, args: &Value) -> Option<Result<String, String>> {
        let role = self.project_role(panel, member);
        if role == Role::None {
            return match name {
                "channel_post" | "ask_human" | "task_review" | "resources" | "worker_stop" | "worker_start" | "run_approved" => Some(Err("This is for a swarm: only its leader and workers use it.".into())),
                // The swarm's plans are its leader's: changed by another, no new version, no worker told.
                "task_write" | "task_claim" | "task_done" | "task_fail" | "task_release" | "task_add" | "task_remove" | "task_run" if self.is_swarm_plan(panel, args["plan"].as_str().unwrap_or("")) => {
                    Some(Err("That plan is this chat's swarm's: only its leader changes it. Ask it in the chat.".into()))
                }
                _ => None,
            };
        }
        let s = |k: &str| args[k].as_str().unwrap_or("").trim().to_string();
        let (list, item) = (s("plan"), s("task"));
        // Several leaders at once: each changes its own plans only.
        if role == Role::Agent && !list.is_empty() {
            if let Some(other) = self.lead_of(panel, &list).filter(|l| l != member) {
                let alias = self.alias_of(panel, &other).unwrap_or_default();
                return Some(Err(format!("That plan is @{alias}'s swarm's: only it changes it. Lay out your own plan under another name.")));
            }
        }
        match (&role, name) {
            (Role::Worker { .. }, "task_add" | "task_write" | "task_remove" | "task_claim" | "task_release" | "task_run" | "task_ignore") => {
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
            (Role::Agent, "run_approved") => Some(self.run_approved(panel, member, &list, &item, &s("command"))),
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
        let agent = self.lead_of(panel, plan).ok_or("This plan's leader is gone: nobody reviews it now.")?;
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
        let agent = self.lead_of(panel, list).ok_or("This plan's leader is gone.")?;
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
            // Its title and who does it, settled until it starts (then worker_start hands it on).
            let fresh = t.state == TaskState::Todo && t.worker.is_none();
            if let Some(v) = get("title").filter(|v| !v.is_empty() && *v != t.text) {
                if !fresh {
                    return Err(format!("{lb} has started: its title stays. Change its card (goal, accept…) instead."));
                }
                t.text = v;
                what.push("title");
            }
            if let Some(w) = get("worker").filter(|w| !w.is_empty()) {
                if !fresh {
                    return Err(format!("{lb} has started: worker_start hands it to another worker."));
                }
                let a = self.worker_pick(&w, member)?;
                if a != t.assign {
                    t.assign = a;
                    what.push("worker");
                }
            }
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
                return Err("Nothing changed: give the fields to change (title, worker, goal, how, references, accept, forbid, touches).".into());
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
        let agent = self.lead_of(panel, list);
        let (plan, lb, title, ask, worker) = self.with_list(panel, list, |l| {
            let i = find_task(l, item).ok_or_else(|| tr!("project.err.noTask"))?;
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
        let backs_before = self.with_ws(panel, |ws| find_list(&mut ws.todo_lists, list).and_then(|l| find_task(l, item).map(|i| l.items[i].backs))).unwrap_or(0);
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
        let at = vec![self.last_seq(panel)];
        self.remember(panel, worker.as_deref().unwrap_or(member), if pass { "task_pass" } else { "task_back" }, &title, &reason, at);
        // Right only after being sent back: what made the difference may be worth keeping.
        let learned = if pass && backs_before > 0 {
            format!("\nIt passed after being sent back {backs_before} time(s): if what was missing is something the next one could get wrong too, keep it with lesson_write.")
        } else {
            String::new()
        };
        let task = format!("{lb}「{title}」");
        if pass {
            if wt.is_some() {
                super::worktree::remove_task(&cwd, &tid, true);
                return Ok(format!("{lb} passed: done, merged into the goal's branch {}. Its worker leaves; the plan goes on. When the goal is done, ask the human (ask_human) whether to merge {} into their branch.{learned}", super::worktree::goal_branch(&pid), super::worktree::goal_branch(&pid)));
            }
            return Ok(format!("{lb} passed: done. Its worker leaves; the plan goes on.{learned}"));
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
    /// The model a member runs on (what its CLI said, else what was picked), "" if neither.
    pub(crate) fn model_of(&self, panel: &str, member: &str) -> String {
        self.with_ws(panel, |ws| ws.members.iter().find(|m| m.id == member).and_then(|m| m.running_model.clone().or(m.model.clone()))).unwrap_or_default()
    }

    /// Keeps what happened in the project's memory (memory.rs): not what anyone thinks of it.
    pub(crate) fn remember(&self, panel: &str, member: &str, kind: &str, text: &str, outcome: &str, msgs: Vec<u64>) -> Option<String> {
        let project = self.project_lookup.get().and_then(|f| f(panel)).map(|p| p.id)?;
        let alias = self.alias_of(panel, member).unwrap_or_default();
        let model = self.model_of(panel, member);
        let e = crate::memory::Event { id: String::new(), at: now_ms(), chat: panel.to_string(), by: member.to_string(), alias, kind: kind.into(), text: text.chars().take(300).collect(), outcome: outcome.chars().take(1500).collect(), msgs, model, ..Default::default() };
        let id = crate::memory::record(&project, e);
        self.emit(json!({ "t": "memory_changed", "project": project }));
        id
    }

    /// The number of this chat's latest message.
    pub(crate) fn last_seq(&self, panel: &str) -> u64 {
        self.with_ws(panel, |ws| ws.next_seq)
    }

    /// The plan a swarm's worker works on.
    pub(crate) fn worker_plan(&self, panel: &str, member: &str) -> Option<String> {
        self.with_ws(panel, |ws| ws.members.iter().find(|m| m.id == member)?.temp_run.clone())
    }

    pub(crate) fn temp_workers(&self, panel: &str) -> Vec<String> {
        self.with_ws(panel, |ws| ws.members.iter().filter(|m| m.temp_task.is_some()).map(|m| m.id.clone()).collect())
    }

    /// Where an agent works when not in the project's folder: its task's own copy of the project.
    pub(crate) fn member_dir(&self, panel: &str, member: &str) -> Option<String> {
        self.with_ws(panel, |ws| {
            let task = ws.members.iter().find(|m| m.id == member)?.temp_task.clone()?;
            ws.todo_lists.iter().flat_map(|l| &l.items).find(|t| t.id == task)?.worktree.clone()
        })
        // Or, in Parallel, an agent of the chat its own (agents/parallel.rs).
        .or_else(|| self.rt(panel, |r| r.copies.get(member).cloned()))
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
        let assign = self.worker_pick(worker, member)?;
        // Told at once when it can't start, rather than "it goes to it" and nothing happening.
        if let Assign::Agent(pick) = &assign {
            if let Some(why) = self.start_block(panel, pick) {
                return Err(format!("A {worker} worker can't start now: {why}. Pick the other kind, or ask the human (ask_human) if only they can decide."));
            }
        }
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

    /// Runs what the human let run, in the background: a release waits on its build for many
    /// minutes, and the leader's turn (and the chat with it) must not hang on it. The leader is
    /// woken with what came of it.
    fn run_approved(self: &Arc<Self>, panel: &str, member: &str, list: &str, item: &str, command: &str) -> Result<String, String> {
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
        let (plan, task_id, task) = self.with_list(panel, list, |l| {
            let i = find_task(l, item).ok_or("No such task.")?;
            let lb = labels(&l.items)[i].clone();
            let t = &mut l.items[i];
            // Once per answer: taken now, not when it ends.
            t.say("auto", "ran", format!("`{command}` — …"));
            Ok((l.id.clone(), t.id.clone(), format!("{lb}「{}」", t.text)))
        })?;
        self.emit_todos(panel);
        let said = format!("Running `{command}` in {cwd} in the background: you are woken with what came of it. End your turn now unless something else is to be done.");
        let (hub, panel, member, command) = (self.clone(), panel.to_string(), member.to_string(), command.to_string());
        let cwd2 = cwd.clone();
        tokio::spawn(async move {
            // The app's daemon has a bare PATH: where gh and the like are on this computer too.
            let path = format!("{}:/opt/homebrew/bin:/usr/local/bin", std::env::var("PATH").unwrap_or_default());
            let run = tokio::process::Command::new("sh").arg("-c").arg(&command).current_dir(&cwd2).env("GIT_TERMINAL_PROMPT", "0").env("PATH", path).kill_on_drop(true).output();
            let (status, text) = match tokio::time::timeout(std::time::Duration::from_secs(RUN_APPROVED_MAX_S), run).await {
                Ok(Ok(out)) => {
                    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
                    (if out.status.success() { "ok" } else { "failed" }, text)
                }
                Ok(Err(e)) => ("failed", e.to_string()),
                Err(_) => ("failed", format!("stopped after {} minutes", RUN_APPROVED_MAX_S / 60)),
            };
            let text: String = text.chars().rev().take(3000).collect::<Vec<_>>().into_iter().rev().collect();
            let _ = hub.with_list(&panel, &plan, |l| {
                let i = l.items.iter().position(|t| t.id == task_id).ok_or("")?;
                l.items[i].say("auto", "ran", format!("`{command}` — {status}"));
                Ok(())
            });
            hub.emit_todos(&panel);
            let brief = format!("`{command}` (run with the human's go-ahead on task {task}) ended in {cwd2}: {status}.\n{text}\n\nSay on the task's channel what came of it and finish the task (task_done), or tell the human what went wrong.");
            hub.poke(&panel, &member, &plan, &task, format!("`{command}` — {status}"), brief);
        });
        Ok(said)
    }

    fn resources_text(self: &Arc<Self>, panel: &str) -> String {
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
        // The models a worker can be put on, and what a kind alone means.
        for (kind, name, prefix) in [(crate::workspace::AgentKind::Claude, "Claude", "claude"), (crate::workspace::AgentKind::Codex, "Codex", "codex")] {
            let default = super::plans::worker_default(kind == crate::workspace::AgentKind::Codex);
            let default = default.trim_start_matches("codex:");
            let default = if default.is_empty() { "the CLI's own default".to_string() } else { default.to_string() };
            match self.models_known(kind) {
                Some(list) => out.push(format!(
                    "Models for {name} workers (\"{prefix}:<model>\"): {}; \"{prefix}\" alone is {default} (set in Settings)",
                    list.iter().filter(|m| !m.value.is_empty()).map(|m| m.value.as_str()).collect::<Vec<_>>().join(", ")
                )),
                None => out.push(format!("Models for {name} workers: being listed, ask resources again in a moment; \"{prefix}\" alone is {default} (set in Settings)")),
            }
        }
        out.extend(workers);
        // Workers being started (a minute or so before they show above), and tasks that wait, with why.
        let (plans, waiting): (Vec<String>, Vec<String>) = self.with_ws(panel, |ws| {
            let plans = ws.todo_lists.iter().filter(|l| l.auto.is_some()).map(|l| l.id.clone()).collect();
            let waiting = ws.todo_lists.iter().filter(|l| l.auto.is_some()).flat_map(|l| {
                let held = l.auto.as_ref().map(|a| a.why.clone()).unwrap_or_default();
                l.items.iter().filter(|t| t.state == TaskState::Todo && !t.archived).filter_map(move |t| {
                    let why = if !t.queue.is_empty() { t.queue.clone() } else if held.contains(&format!("「{}」", t.text)) { held.clone() } else { return None };
                    Some(format!("- \"{}\" waits: {}", t.text, why))
                }).collect::<Vec<_>>()
            }).collect();
            (plans, waiting)
        });
        for t in super::auto::on_way(&plans) {
            out.push(format!("- a worker is starting for {t} (it shows above once there)"));
        }
        if !waiting.is_empty() {
            out.push("Tasks waiting to start:".into());
            out.extend(waiting);
        }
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

    /// A chat whose swarm "lead" leads.
    fn project() -> (Arc<Hub>, String) {
        let hub = Hub::new();
        let panel = crate::model::new_id();
        hub.with_ws(&panel, |ws| {
            ws.members.push(member("lead"));
            ws.leads.push(crate::workspace::Lead { member: "lead".into(), plans: vec![] });
        });
        let p = panel.clone();
        hub.set_project_lookup(move |x| {
            Some(super::super::Project { id: "s".into(), cwd: std::env::temp_dir().to_string_lossy().into(), home: None, prompt: String::new(), picks: vec![], skills: vec![], rules: vec![], limits: Default::default(), chats: vec![p.clone(), "other".into()] }).filter(|_| !x.is_empty())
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

    #[tokio::test]
    async fn several_lead_at_once_each_its_own_plans_and_a_worker_never_does() {
        let (hub, p) = project();
        hub.with_ws(&p, |ws| ws.members.push(member("other")));
        assert_eq!(hub.project_role(&p, "lead"), Role::Agent);
        assert_eq!(hub.project_role(&p, "other"), Role::None, "the chat's other agents carry on as before");
        assert!(!hub.tool_allowed(&p, "other", "ask_human"));
        hub.todo_tool(&p, "lead", "task_add", &json!({ "plan": "goal", "kind": "workflow", "steps": [{ "title": "change" }] })).unwrap();
        assert_eq!(hub.lead_of(&p, "goal").as_deref(), Some("lead"));
        worker_for(&hub, &p, 0);
        assert_eq!(hub.project_role(&p, "w1"), Role::Worker { plan: hub.with_ws(&p, |ws| ws.todo_lists[0].id.clone()), task: hub.with_ws(&p, |ws| ws.todo_lists[0].items[0].id.clone()) });
        assert!(hub.swarm_start(&p, "w1").await.is_err(), "a worker can't lead");
        assert!(hub.swarm_start(&p, "nobody").await.is_err());
        let r = hub.todo_tool(&p, "other", "task_write", &json!({ "plan": "goal", "task": "1", "goal": "something else" }));
        assert!(r.is_err(), "another agent of the chat doesn't change the swarm's card: {r:?}");
        hub.swarm_start(&p, "other").await.unwrap();
        assert_eq!(hub.project_role(&p, "other"), Role::Agent);
        assert_eq!(hub.project_role(&p, "lead"), Role::Agent, "the one before leads on: several at once");
        let r = hub.todo_tool(&p, "other", "task_write", &json!({ "plan": "goal", "task": "1", "goal": "something else" }));
        assert!(r.is_err(), "a leader doesn't change another's plan: {r:?}");
        hub.todo_tool(&p, "other", "task_add", &json!({ "plan": "mine", "kind": "workflow", "steps": [{ "title": "look" }] })).unwrap();
        assert_eq!(hub.lead_of(&p, "mine").as_deref(), Some("other"));
    }

    #[tokio::test]
    async fn a_leader_leads_no_more_once_its_plans_are_over() {
        let (hub, p) = project();
        hub.swarm_settle(&p);
        assert!(hub.is_lead(&p, "lead"), "cast, nothing laid out yet: it still leads");
        hub.todo_tool(&p, "lead", "task_add", &json!({ "plan": "goal", "kind": "workflow", "steps": [{ "title": "a" }, { "title": "b" }] })).unwrap();
        hub.with_ws(&p, |ws| ws.todo_lists[0].items[0].state = TaskState::Done);
        hub.swarm_settle(&p);
        assert!(hub.is_lead(&p, "lead"), "a task still to do");
        hub.with_ws(&p, |ws| {
            ws.todo_lists[0].items[1].state = TaskState::Done;
            ws.members[0].status = MemberStatus::Thinking;
        });
        hub.swarm_settle(&p);
        assert!(hub.is_lead(&p, "lead"), "still answering: not cut off mid-turn");
        hub.with_ws(&p, |ws| ws.members[0].status = MemberStatus::Idle);
        hub.swarm_settle(&p);
        assert!(!hub.is_lead(&p, "lead"));
        assert_eq!(hub.project_role(&p, "lead"), Role::None, "push and release are its own again");
        assert!(hub.is_swarm_plan(&p, "goal"), "its plan stays the swarm's card");
        hub.swarm_start(&p, "lead").await.unwrap();
        assert!(hub.is_lead(&p, "lead"), "cast again, it leads again");
    }

    #[test]
    fn one_leader_of_old_leads_the_plans_it_laid_out() {
        let ws = json!({ "swarm": "a", "members": [{ "id": "a", "kind": "claude", "alias": "a" }], "messages": [],
            "todo_lists": [{ "id": "l1", "num": 1, "name": "g", "created": 0, "items": [{ "id": "t", "num": 1, "created": 0, "text": "x", "by": "a", "ver": 1 }] }, { "id": "l2", "num": 2, "name": "mine", "created": 0, "items": [{ "id": "u", "num": 1, "created": 0, "text": "y", "by": "you" }] }] });
        let mut w: crate::workspace::Workspace = serde_json::from_value(ws).unwrap();
        w.old_swarm();
        assert_eq!(w.leads, vec![crate::workspace::Lead { member: "a".into(), plans: vec!["l1".into()] }]);
        assert_eq!(w.todo_lists[0].lead.as_deref(), Some("a"));
        assert_eq!(w.todo_lists[1].lead, None);
        assert!(serde_json::to_value(&w).unwrap().get("swarm").is_none());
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
        // What they let run runs in the background: the leader's turn doesn't hang on it.
        let r = hub.project_tool(&p, "lead", "run_approved", &json!({ "plan": "goal", "task": "2", "command": "git tag rq-test-not-a-repo" })).unwrap().unwrap();
        assert!(r.contains("background"), "{r}");
        let again = hub.project_tool(&p, "lead", "run_approved", &json!({ "plan": "goal", "task": "2", "command": "git tag rq-test-not-a-repo" })).unwrap();
        assert!(again.is_err(), "once per answer, taken when it starts");
        let mut ended = None;
        for _ in 0..50 {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            ended = hub.with_ws(&p, |ws| ws.todo_lists[0].items.iter().find(|t| t.text == "Merge fix").and_then(|t| t.channel.iter().rev().find(|c| c.kind == "ran" && !c.text.ends_with('…')).map(|c| c.text.clone())));
            if ended.is_some() {
                break;
            }
        }
        assert!(ended.as_ref().is_some_and(|e| e.ends_with("failed")), "its end is said on the task: {ended:?}");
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
        let (wakes, lines) = super::super::auto::hand_out_for_test(&mut l, &[], &mut pool);
        assert!(wakes.is_empty());
        // a and c get a worker each; b waits for a (inside ui/).
        let adds: Vec<Option<String>> = pool.adds.iter().map(|a| a.task_id.clone()).collect();
        assert_eq!(adds, vec![Some("a".to_string()), Some("c".to_string())]);
        assert!(lines.iter().any(|(_, t)| t.contains('b')), "{lines:?}");
    }
}
