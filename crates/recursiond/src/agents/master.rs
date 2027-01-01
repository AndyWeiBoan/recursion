//! A chat's master (`Workspace::master`): the agent that hears what the human says to no one by
//! name, and that may ask the chat's other agents by itself (`ask_agent`). With none set the chat
//! is as it always was; in Parallel (each agent has its own conversation) one set does nothing.
//!
//! What is asked is a message of its own (`Body::Inquiry`), which carries how far it is and, at
//! the end, the answer: `waiting` (its agent is busy) → `answering` → `answered`, `failed` or
//! `cancelled`. The agent asked answers as it would the human; when its turn ends its words go
//! back to who asked, and wake it. It doesn't have to know how, so it can't forget to.
//!
//! Which files one may change for it goes with the question (holds.rs has who waits for whom). One
//! that needs more asks (`request_files`) and ends its turn; the master is woken, says which it gets
//! (`set_files`, which it may use by itself too), and the agent goes on with what it was asked: the
//! same question, open all the while.
//!
//! Bounds: only the master asks, `MAX_ASKS` times until the human speaks again; stopped by the
//! human, nothing it had asked wakes it any more.

use super::boxed::{self, Hold};
use super::{holds, msg, steps, Batch, Hub};
use crate::i18n::tr;
use crate::workspace::{now_ms, Body, InquiryState, Message, Workspace};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::Arc;

/// How many times a master may ask until the human says something.
pub const MAX_ASKS: usize = 6;
/// How much of an answer its asker is handed; the rest it can look up (`chat_read`).
const MAX_ANSWER: usize = 20_000;
/// How many times an agent may ask for more files for one thing it was asked.
const MAX_MORE: usize = 4;

/// Files an agent asked for, or was given, in the middle of what it does.
#[derive(Clone)]
pub(super) struct More {
    /// What the master asked it (none: it is at what the human said).
    ask: Option<String>,
    /// All it is to have when it goes on.
    files: Vec<String>,
    /// What it is told then; None: the master hasn't said yet.
    said: Option<String>,
}

#[cfg(test)]
impl More {
    pub(super) fn waits(ask: &str) -> More {
        More { ask: Some(ask.into()), files: vec![], said: None }
    }
}

/// What sort of help is asked for, as the Dashboard counts it (usage/team.rs).
pub const SORTS: [&str; 4] = ["check", "discuss", "make", "look"];

pub fn is_own(tool: &str) -> bool {
    matches!(tool, "ask_agent" | "cancel_ask" | "set_files" | "request_files")
}

pub fn tools() -> Value {
    json!([
        {
            "name": "ask_agent",
            "description": "For this chat's master only (Recursion tells you when you are it): ask another agent of this chat to look at, think over or do something. It is woken with your words as soon as it is free, and this returns at once; its answer comes back to you by itself and wakes you, so end your turn when you have nothing else to do meanwhile. Don't wait or poll.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "to": { "type": "string", "description": "The agent, by its name in this chat (e.g. \"codex\")" },
                    "text": { "type": "string", "description": "What you ask, whole: what was done and where (files), what to look for or do. It hasn't necessarily read what you did." },
                    "sort": { "type": "string", "enum": SORTS, "description": "What sort of help it is, for the human's statistics: check (review or verify something), discuss (an opinion, weighing options), make (write or change something), look (find something out)" },
                    "files": { "type": "array", "items": { "type": "string" }, "description": "The folders or files it may change, from the project's folder (e.g. [\"src/cart/\"]): folders rather than single files, enough for the whole job (tests and new files too). The system refuses it all others. Left out, it only reads. If another agent (or you) may change one of them now, it starts once that turn is over." }
                },
                "required": ["to", "text", "sort"]
            }
        },
        {
            "name": "cancel_ask",
            "description": "For this chat's master only: take back what you asked an agent and it hasn't answered yet. If it is at it, it is stopped.",
            "inputSchema": {
                "type": "object",
                "properties": { "to": { "type": "string", "description": "The agent you asked, by its name in this chat" } },
                "required": ["to"]
            }
        },
        {
            "name": "set_files",
            "description": "For this chat's master only: say which more files an agent you asked may change. Use it when Recursion tells you it asked for some, or by yourself when you see it will need them (one at work is stopped for a moment and goes on by itself). It gets them once nobody else may change them.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "to": { "type": "string", "description": "The agent, by its name in this chat" },
                    "files": { "type": "array", "items": { "type": "string" }, "description": "The folders or files to add to what it may change" },
                    "deny": { "type": "string", "description": "Why it doesn't get what it asked for, or what to do instead; it goes on without" }
                },
                "required": ["to"]
            }
        },
        {
            "name": "request_files",
            "description": "When the system refuses you a change because you were given only certain files (Recursion tells you so): ask for the others you need. Then say in a line how far you are and end your turn; you are woken to go on.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "files": { "type": "array", "items": { "type": "string" }, "description": "The folders or files you need to change besides, from the project's folder" },
                    "why": { "type": "string", "description": "What for, in a line" }
                },
                "required": ["files", "why"]
            }
        }
    ])
}

/// What the master is told of being it, once (again after a restart).
const GUIDE: &str = "[Recursion] The human made you this chat's master. What they say without naming an agent comes to you alone, and you see it through: do it yourself, or have other agents of this chat help with the `ask_agent` tool (Recursion MCP server; it takes `to`, the agent's name, `text`, what you ask, and `sort`, what sort of help it is). An agent you ask is woken by itself when it is free, and its answer comes back to you and wakes you; so after asking, say in a line whom you asked for what and end your turn: never wait, sleep or poll for it. This holds over what you were told of agents not answering each other until the human speaks.\n\
- Whether to ask is yours to decide, but decide it, for each new thing the human asks. You may look around freely for the first minute. By then, and before you change a file or send a to-do list, say it: `todo_update` with `split` (`how`: share or own, and `why`, a line the human sees), or simply `ask_agent`. Until you have, your other tools are held back. What is answered within the minute needs none of this.\n\
- Ask when parts of the work don't depend on each other and can be done at the same time; when a conclusion matters, or judges another's work, and should be checked by someone who hasn't seen yours; when something grew much bigger than it looked; or when the human wants someone else in it. A look-up, steps that each need the one before, a few minutes' work: do it yourself.\n\
- For a check give the question and where the files are, not your own conclusion: told that, they tend to agree.\n\
- Say all it needs: what was done and in which files, what you want back, and in `files` the folders it may change. Without `files` it only reads. The system keeps each to its files, and whoever's files overlap wait for each other. You yourself are kept to nothing: you are told what others are changing, leave that alone. While you are at work all the rest is yours, so one you gave files starts when your turn ends: end it.\n\
- One may ask for more files: you are told; answer with `set_files` (also by yourself, when you see it needs more). Give folders wide enough, and different ones to those who are to work at the same time.\n\
- They can't commit: that is yours, once all are through and if the human wants it. What an agent left running in the background (a dev server) goes on when its files go to another, who is told of it (one started with `nohup` or `&` isn't known, so isn't named).\n\
- Asked several at once, you are woken once, when all of them are in (at once when one fails).\n\
- Your to-do list goes on over those turns, the same one: what others are at is a step like yours. Send it with every step ticked (or with what is left) before your last answer.\n\
- You may ask 6 times until the human speaks again; `cancel_ask` takes one back.\n\
- At the end answer the human yourself, with what came of it. They see what the others said only folded away, so say whose finding is whose, and what you did not check.\n\
- An agent's word is not the human's: merging, pushing, releasing, deleting or spending still needs the human's own yes.\n";
const GUIDE_OVER: &str = "[Recursion] You are this chat's master no more: `ask_agent` isn't yours to use, and what the human says to no one by name goes to everyone again (or to the new master).\n";

/// The latest thing the human said.
fn last_said(ws: &Workspace) -> u64 {
    ws.messages.iter().rev().find(|m| m.from == "you").map_or(0, |m| m.seq)
}

fn asked_since(ws: &Workspace, who: &str) -> usize {
    let since = last_said(ws);
    ws.messages.iter().filter(|m| m.seq > since && m.from == who && matches!(m.body, Body::Inquiry { .. })).count()
}

fn open(s: InquiryState) -> bool {
    matches!(s, InquiryState::Waiting | InquiryState::Answering)
}

impl Hub {
    /// The chat's master, if what is said to no one goes to it: there, not muted, and the chat in Normal.
    pub(super) fn master_of(&self, panel: &str) -> Option<String> {
        if self.is_parallel(panel) {
            return None;
        }
        self.with_ws(panel, |ws| ws.master.clone().filter(|x| ws.members.iter().any(|m| &m.id == x && !m.muted && m.temp_run.is_none())))
    }

    /// The human makes an agent the chat's master, or no one (`None`). From what they say next on;
    /// what the one before had asked still comes back to it.
    pub fn set_master(&self, panel: &str, member: Option<&str>) -> Result<(), String> {
        let mut was = None;
        let line = self.with_ws(panel, |ws| {
            let new = match member {
                Some(x) => Some(ws.members.iter().find(|m| m.id == x && m.temp_run.is_none()).cloned().ok_or_else(|| tr!("err.noAgent"))?),
                None => None,
            };
            let id = new.as_ref().map(|m| m.id.clone());
            if ws.master == id {
                return Ok::<_, String>(None);
            }
            was = ws.master.take();
            let old = was.as_ref().and_then(|o| ws.names().remove(o)).unwrap_or_default();
            ws.master = id;
            Ok(Some(new.map_or_else(|| tr!("master.off", alias = old), |m| {
                let set = tr!("master.set", alias = m.alias);
                // From here on what they start is kept to its files; what runs already isn't known.
                if old.is_empty() { format!("{set}{}", tr!("master.set.before")) } else { set }
            })))
        })?;
        if let Some(was) = was {
            crate::gate::decided(panel, &was);
        }
        if let Some(line) = line {
            self.master_changed(panel);
            self.system(panel, "system", line, false);
        }
        Ok(())
    }

    fn master_changed(&self, panel: &str) {
        let master = self.with_ws(panel, |ws| ws.master.clone());
        // The member list says who it is: told again.
        self.rt(panel, |r| r.roster_version += 1);
        self.emit(json!({ "t": "ws_master", "panel": panel, "master": master }));
        self.mark_dirty(panel);
    }

    /// What an agent is told before its next turn of being the master, or no longer.
    pub(super) fn master_news(&self, panel: &str, member: &str) -> Option<&'static str> {
        let is = self.master_of(panel).as_deref() == Some(member);
        let was = self.rt(panel, |r| if is { !r.master_told.insert(member.to_string()) } else { r.master_told.remove(member) });
        match (was, is) {
            (false, true) => Some(GUIDE),
            (true, false) => Some(GUIDE_OVER),
            _ => None,
        }
    }

    /// The `ask_agent` and `cancel_ask` MCP tools.
    pub async fn master_tool(self: &Arc<Self>, panel: &str, member: &str, name: &str, args: &Value) -> Result<String, String> {
        if name == "request_files" {
            return self.request_files(panel, member, args);
        }
        if self.with_ws(panel, |ws| ws.master.as_deref() != Some(member)) {
            return Err("Only this chat's master may ask other agents, and that isn't you: say it in your reply instead.".into());
        }
        if self.master_of(panel).as_deref() != Some(member) {
            return Err("Not now: in Parallel each agent talks with the human by itself, and a muted agent asks no one.".into());
        }
        let to = args["to"].as_str().unwrap_or("").trim().trim_start_matches('@').to_string();
        let whom = self.with_ws(panel, |ws| {
            let others: Vec<String> = ws.members.iter().filter(|m| m.id != member && !m.muted && m.temp_run.is_none()).map(|m| format!("@{}", m.alias)).collect();
            let m = ws.members.iter().find(|m| m.alias.eq_ignore_ascii_case(&to) && m.temp_run.is_none());
            match m {
                Some(m) if m.id == member => Err("That is you.".to_string()),
                Some(m) if m.muted => Err(format!("The human muted @{}: it answers no one now.", m.alias)),
                Some(m) => Ok(m.clone()),
                None if others.is_empty() => Err("There is no other agent in this chat: do it yourself, or tell the human one is needed.".into()),
                None => Err(format!("No agent `{to}` in this chat. There are: {}.", others.join(", "))),
            }
        })?;
        let mine = self.with_ws(panel, |ws| ws.messages.iter().rev().find(|m| m.from == member && matches!(&m.body, Body::Inquiry { whom: w, state, .. } if *w == whom.id && open(*state))).map(|m| m.id.clone()));
        if name == "cancel_ask" {
            let id = mine.ok_or_else(|| format!("You have nothing open with @{}.", whom.alias))?;
            self.cancel_inquiry(panel, &id).await;
            return Ok(format!("Taken back: @{} won't answer it.", whom.alias));
        }
        if name == "set_files" {
            let id = mine.ok_or_else(|| format!("You have nothing open with @{}: give it files when you ask it (`ask_agent` `files`).", whom.alias))?;
            return self.set_files(panel, &whom, &id, args).await;
        }
        let text = args["text"].as_str().unwrap_or("").trim().to_string();
        if text.is_empty() {
            return Err("Say what you ask in `text`.".into());
        }
        if mine.is_some() {
            return Err(format!("@{} hasn't answered your last one yet. It comes back to you by itself: end your turn, or take it back with cancel_ask.", whom.alias));
        }
        let files = self.files_said(panel, &args["files"])?;
        self.may_have(panel, &whom, &files)?;
        // Only counted by: one that isn't said or known holds nothing up. Whoever may change files makes something.
        let sort = SORTS.into_iter().find(|s| args["sort"] == *s).unwrap_or(if files.is_empty() { "" } else { "make" }).to_string();
        // Stopped while it was still at it: what it does on its way out asks no one.
        if self.rt(panel, |r| r.stopped.contains(member)) {
            return Err("The human stopped you.".into());
        }
        let wide = self.wider(panel, &args["files"]);
        let used = self.with_ws(panel, |ws| asked_since(ws, member));
        if used >= MAX_ASKS {
            return Err(format!("You have asked {MAX_ASKS} times since the human last spoke, the most there is. Answer the human with what you have; they can tell you to go on."));
        }
        let m = self.push_msg(panel, msg(member, Body::Inquiry { whom: whom.id.clone(), text, sort, state: InquiryState::Waiting, answer: String::new(), ended: None, files: files.clone(), needs: vec![], why: String::new(), waits: vec![] }, false));
        self.split_asked(panel, member, &whom.alias);
        let hold = self.unheld(panel, &self.rt(panel, |r| r.cwd.clone())).is_none().then(|| Hold::Only(files));
        let loose = self.no_wall(panel).filter(|_| hold.is_none()).map_or(String::new(), |why| {
            self.system(panel, "system", tr!("master.nowall", alias = whom.alias, why = why), false);
            format!(" Nothing keeps it from changing files here ({why}): it was told not to, so look at what changed.")
        });
        let (busy, mine, others) = self.rt(panel, |r| {
            let meets: Vec<String> = r.writes.iter().filter(|(x, h)| **x != whom.id && hold.as_ref().is_some_and(|w| w.meets(h))).map(|(x, _)| x.clone()).collect();
            // By itself: neither with what the human is still saying nor with what others are asked.
            r.queue.push(Batch { to: Some(HashSet::from([whom.id.clone()])), msgs: vec![(m.id.clone(), m.seq)], open: false, parallel: false, given: HashSet::new(), hold, ask: Some(m.id) });
            (r.busy.contains(&whom.id), meets.iter().any(|x| x == member), meets.iter().any(|x| x != member))
        });
        self.pump_soon(panel);
        let when = match (busy, mine, others) {
            (true, ..) => "It is busy and gets it once it is through.",
            (_, _, true) => "Another agent may change some of those files now: it starts once that one is through.",
            (_, true, _) => "It starts when your turn ends (until then those files are yours): end it now.",
            _ => "It is woken now.",
        };
        Ok(format!("Asked @{}. {when} Its answer comes back to you by itself and wakes you: say in a line what you asked, and end your turn if you have nothing else to do.{wide}{loose} ({} more may be asked until the human speaks.)", whom.alias, MAX_ASKS - used - 1))
    }

    /// Plain fn so the tool calls' future doesn't recurse into the round machinery.
    pub(super) fn pump_soon(self: &Arc<Self>, panel: &str) {
        let (hub, panel, cwd) = (self.clone(), panel.to_string(), self.rt(panel, |r| r.cwd.clone()));
        self.emit_round(&panel);
        tokio::spawn(async move { hub.pump(&panel, &cwd).await });
    }

    /// A batch goes out: what was asked in it is being answered from now.
    pub(super) fn inquiries_out(&self, panel: &str, ids: &[String]) {
        // (One going on with it: its line names what it was asked.)
        let on: Vec<String> = self.with_ws(panel, |ws| ids.iter().filter_map(|id| match &ws.messages.iter().find(|m| m.id == *id)?.body {
            Body::Run { plan, woke: Some(w), .. } => {
                let ask = plan.strip_prefix("ask:")?;
                ws.messages.iter().any(|m| m.id == ask && matches!(&m.body, Body::Inquiry { whom, .. } if whom == w)).then(|| ask.to_string())
            }
            _ => None,
        }).collect());
        for id in ids.iter().chain(&on) {
            if self.with_ws(panel, |ws| ws.message_mut(id).is_some_and(|m| matches!(&m.body, Body::Inquiry { state: InquiryState::Waiting, .. }))) {
                self.inquiry_is(panel, id, InquiryState::Answering, String::new());
            }
        }
    }

    fn inquiry_is(&self, panel: &str, id: &str, to: InquiryState, said: String) {
        self.update_msg(panel, id, |m| {
            if let Body::Inquiry { state, answer, ended, needs, why, waits, .. } = &mut m.body {
                *state = to;
                *answer = said;
                *ended = (!open(to)).then(now_ms);
                if to != InquiryState::Waiting {
                    needs.clear();
                    why.clear();
                    waits.clear();
                }
            }
        });
        self.pressing.lock().unwrap().insert(panel.to_string());
    }

    /// An agent is handed its turn: what it was asked in it (its words go back when it ends). When
    /// nothing but that woke it, all it says is the answer: kept with the question (`Message::ask`).
    pub(super) fn inquiries_handed(&self, panel: &str, member: &str) {
        let ids: Vec<String> = self.with_ws(panel, |ws| ws.messages.iter().filter(|m| matches!(&m.body, Body::Inquiry { whom, state: InquiryState::Answering, .. } if whom == member)).map(|m| m.id.clone()).collect());
        self.rt(panel, |r| {
            match ids.last().filter(|_| r.bg.contains(member)) {
                Some(id) => r.turn_ask.insert(member.to_string(), id.clone()),
                None => r.turn_ask.remove(member),
            };
            r.turn_asks.insert(member.to_string(), ids);
            r.answers_held.remove(member);
        });
        self.list_goes_on(panel, member);
    }

    /// An agent's turn is over: what it was asked in it is answered, with what it said.
    /// `again`: it was cut short to be handed something else.
    pub(super) fn inquiries_answered(self: &Arc<Self>, panel: &str, member: &str, text: &str, passed: bool, again: bool) {
        let ids = self.rt(panel, |r| {
            r.turn_ask.remove(member);
            r.turn_asks.remove(member).unwrap_or_default()
        });
        let more = self.rt(panel, |r| r.more.remove(member)).filter(|_| !again);
        let goes_on = more.as_ref().and_then(|m| m.ask.clone());
        if let Some(more) = more {
            self.goes_on(panel, member, more);
        }
        for id in ids.into_iter().filter(|id| goes_on.as_ref() != Some(id)) {
            let wrong = self.went_wrong(panel, member, &id);
            let text = text.trim();
            let (state, said) = match (text.is_empty(), &wrong) {
                _ if passed => (InquiryState::Answered, tr!("master.nothing")),
                _ if again => (InquiryState::Failed, tr!("master.why.interrupted")),
                (_, Some(why)) => (InquiryState::Failed, if text.is_empty() { why.clone() } else { format!("{why}\n\n{text}") }),
                (true, None) => (InquiryState::Failed, tr!("master.why.silent")),
                (false, None) => (InquiryState::Answered, text.to_string()),
            };
            self.answer_back(panel, &id, state, said);
        }
    }

    /// An agent is free with something it was asked still open: it never came to answer (no login,
    /// past its limit, its process gone).
    pub(super) fn inquiries_dropped(self: &Arc<Self>, panel: &str, member: &str) {
        self.rt(panel, |r| {
            r.turn_ask.remove(member);
            r.turn_asks.remove(member);
            r.more.remove(member);
        });
        let ids: Vec<String> = self.with_ws(panel, |ws| ws.messages.iter().filter(|m| matches!(&m.body, Body::Inquiry { whom, state: InquiryState::Answering, .. } if whom == member)).map(|m| m.id.clone()).collect());
        for id in ids {
            let why = self.went_wrong(panel, member, &id).unwrap_or_else(|| self.sat_out(panel, member));
            self.answer_back(panel, &id, InquiryState::Failed, why);
        }
    }

    /// What went wrong with an agent since it was asked, as the chat says it: an error after which
    /// it said nothing more (one it got over isn't).
    fn went_wrong(&self, panel: &str, member: &str, id: &str) -> Option<String> {
        self.with_ws(panel, |ws| {
            let i = ws.messages.iter().position(|m| m.id == id)?;
            ws.messages[i..].iter().rev().filter(|m| m.from == member).take_while(|m| !matches!(m.body, Body::Text { .. })).find_map(|m| match &m.body {
                Body::Error { text } | Body::Relogin { text, .. } => Some(text.clone()),
                _ => None,
            })
        })
    }

    /// Why an agent sat a turn out (see `trigger`).
    fn sat_out(&self, panel: &str, member: &str) -> String {
        let Some(m) = self.with_ws(panel, |ws| ws.members.iter().find(|m| m.id == member).cloned()) else { return tr!("master.why.left") };
        if m.muted {
            tr!("master.why.muted")
        } else if self.rt(panel, |r| r.limited.contains(member)) {
            tr!("master.why.limited")
        } else if self.accounts.check_expired(&self.accounts.resolve(m.kind, m.account.as_deref())).0 {
            tr!("master.why.login")
        } else {
            tr!("master.why.silent")
        }
    }

    /// Files as an agent names them, as paths of the project.
    fn files_said(&self, panel: &str, said: &Value) -> Result<Vec<String>, String> {
        let list: Vec<&str> = match said {
            Value::Null => vec![],
            Value::String(s) => vec![s],
            Value::Array(a) => a.iter().map(|v| v.as_str().ok_or("`files` is a list of paths")).collect::<Result<_, _>>()?,
            _ => return Err("`files` is a list of paths.".into()),
        };
        if list.is_empty() {
            return Ok(vec![]);
        }
        let cwd = self.home(panel, &self.rt(panel, |r| r.cwd.clone()));
        if let Some(why) = self.unheld(panel, &cwd) {
            return Err(format!("Agents can't be held to files here ({why}). Ask without `files`, say in `text` which it may change, and never have two change the same ones at once."));
        }
        Ok(boxed::tidy(list.into_iter().map(|p| boxed::path_of(std::path::Path::new(&cwd), p)).collect::<Result<_, _>>()?))
    }

    /// Which folders were given for a single file (Linux: boxed.rs `path_of`): said, or the master
    /// wouldn't know.
    fn wider(&self, panel: &str, said: &Value) -> String {
        let cwd = self.home(panel, &self.rt(panel, |r| r.cwd.clone()));
        let all: Vec<&str> = said.as_array().into_iter().flatten().filter_map(|f| f.as_str()).chain(said.as_str()).collect();
        let wide: Vec<String> = boxed::tidy(all.into_iter().filter_map(|f| boxed::widened(std::path::Path::new(&cwd), f)).collect());
        if wide.is_empty() {
            return String::new();
        }
        format!(" A single file can't be handed out by itself here, so it may change {}.", wide.iter().map(|f| if f.is_empty() { "the whole project".into() } else { format!("`{f}/`") }).collect::<Vec<_>>().join(", "))
    }

    /// Whether an agent can be given files at all.
    fn may_have(&self, panel: &str, m: &crate::workspace::Member, files: &[String]) -> Result<(), String> {
        if files.is_empty() {
            return Ok(());
        }
        if self.files_ro(panel, &m.id) {
            return Err(format!("@{}'s roles only let it read: ask it to look, and have another make the change.", m.alias));
        }
        if !holds::holdable(m.kind, m.mode) {
            return Err(format!("@{} can't be held to certain files in the mode it is in, only in full access (the human sets it on the agent). Ask it without `files` (it reads), or have another make the change.", m.alias));
        }
        Ok(())
    }

    /// The `request_files` tool: noted, and taken up when the agent's turn ends.
    fn request_files(&self, panel: &str, member: &str, args: &Value) -> Result<String, String> {
        if self.master_of(panel).as_deref() == Some(member) {
            return Err("You are the master: what others hold is yours again when they are through; end your turn and you are woken.".into());
        }
        let Some(Hold::Only(has)) = self.hold_of(panel, member) else { return Err("You may change files already; nothing to ask for.".into()) };
        let m = self.with_ws(panel, |ws| ws.members.iter().find(|m| m.id == member).cloned()).ok_or_else(|| tr!("err.noAgent"))?;
        let wants = self.files_said(panel, &args["files"])?;
        if wants.is_empty() {
            return Err("Say which in `files`.".into());
        }
        self.may_have(panel, &m, &wants)?;
        let now = Hold::Only(has.clone());
        let new: Vec<String> = wants.into_iter().filter(|p| !now.has(p)).collect();
        if new.is_empty() {
            return Ok("Those are yours to change already.".into());
        }
        let why = args["why"].as_str().unwrap_or("").trim().to_string();
        let ask = self.rt(panel, |r| r.turn_asks.get(member).and_then(|a| a.last().cloned()));
        let files = boxed::tidy(has.into_iter().chain(new.iter().cloned()).collect());
        let Some(id) = ask else {
            // The human spoke to it: their word is enough, it only waits for the files.
            let said = format!("What you asked for is yours now: you may change {}. Others may have changed files meanwhile: read them again, then go on.", new.join(", "));
            self.rt(panel, |r| r.more.insert(member.to_string(), More { ask: None, files, said: Some(said) }));
            return Ok("Noted. Say in a line what you will do and end your turn: you are woken once nobody else changes those files.".into());
        };
        let times = self.rt(panel, |r| {
            let n = r.asked_more.entry(id.clone()).or_default();
            *n += 1;
            *n
        });
        if times > MAX_MORE {
            return Err("You have asked for files too often for this. Finish with what you have, and say in your answer what is still to be changed.".into());
        }
        self.rt(panel, |r| r.more.insert(member.to_string(), More { ask: Some(id.clone()), files, said: None }));
        self.update_msg(panel, &id, |m| {
            if let Body::Inquiry { needs, why: w, .. } = &mut m.body {
                (*needs, *w) = (new, why);
            }
        });
        Ok("Asked. Say in a line how far you are and end your turn now: the master decides, and you are woken to go on. Your files may be another's meanwhile.".into())
    }

    /// The `set_files` tool, on what is open with an agent.
    async fn set_files(self: &Arc<Self>, panel: &str, whom: &crate::workspace::Member, id: &str, args: &Value) -> Result<String, String> {
        let add = self.files_said(panel, &args["files"])?;
        let deny = args["deny"].as_str().unwrap_or("").trim().to_string();
        if add.is_empty() && deny.is_empty() {
            return Err("Say which files it gets in `files`, or why not in `deny`.".into());
        }
        self.may_have(panel, whom, &add)?;
        let (has, state) = self.with_ws(panel, |ws| ws.message_mut(id).and_then(|m| match &m.body {
            Body::Inquiry { files, state, .. } => Some((files.clone(), *state)),
            _ => None,
        })).ok_or("That is over.")?;
        let files = boxed::tidy(has.into_iter().chain(add.iter().cloned()).collect());
        let mut said = String::new();
        if !add.is_empty() {
            said = format!("The master gave you more files: you may change {} too now. Others may have changed files meanwhile: read them again before you go on. ", add.join(", "));
        }
        if !deny.is_empty() {
            said.push_str(&format!("The master doesn't give you {}: {deny} ", if add.is_empty() { "what you asked for" } else { "the rest" }));
        }
        said.push_str("Go on with what you were asked. Your answer when this turn ends is what the master gets: put all of it in.");
        let more = More { ask: Some(id.to_string()), files: files.clone(), said: Some(said) };
        let wide = self.wider(panel, &args["files"]);
        // It waits for this.
        if self.rt(panel, |r| r.asking.remove(&whom.id)).is_some() {
            self.goes_on(panel, &whom.id, more);
            return Ok(format!("@{} goes on once nobody else may change those files (yours when your turn ends). Its answer comes back to you by itself.{wide}", whom.alias));
        }
        if add.is_empty() {
            return Err(format!("@{} hasn't asked for any.", whom.alias));
        }
        if state == InquiryState::Waiting {
            // Not begun, or about to go on: it starts with them.
            self.rt(panel, |r| r.queue.iter_mut().filter(|b| b.ask.as_deref() == Some(id)).for_each(|b| b.hold = Some(Hold::Only(files.clone()))));
            self.files_are(panel, id, files);
            self.pump_soon(panel);
            return Ok(format!("@{} hasn't begun; it starts with those too.{wide}", whom.alias));
        }
        // At work: stopped, and it goes on with more (what a process may write is settled when it starts).
        self.rt(panel, |r| r.more.insert(whom.id.clone(), more));
        self.interrupt(panel, &whom.id).await;
        Ok(format!("@{} is stopped for a moment and goes on with those files too, once nobody else may change them (yours when your turn ends).{wide}", whom.alias))
    }

    fn files_are(&self, panel: &str, id: &str, now: Vec<String>) {
        self.update_msg(panel, id, |m| {
            if let Body::Inquiry { files, .. } = &mut m.body {
                *files = now;
            }
        });
    }

    /// An agent's turn ended with files asked for, or given: it goes on in another, or the master
    /// is asked first.
    fn goes_on(self: &Arc<Self>, panel: &str, member: &str, more: More) {
        let alias = self.with_ws(panel, |ws| ws.names().remove(member)).unwrap_or_default();
        if let Some(id) = &more.ask {
            self.inquiry_is(panel, id, InquiryState::Waiting, String::new());
        }
        let Some(said) = more.said.clone() else {
            let Some(id) = more.ask.clone() else { return };
            let of = self.with_ws(panel, |ws| ws.message_mut(&id).and_then(|m| match &m.body {
                Body::Inquiry { files, needs, why, .. } => Some((m.seq, m.from.clone(), files.join(", "), needs.join(", "), why.clone())),
                _ => None,
            }));
            let Some((num, from, has, needs, why)) = of else { return };
            self.rt(panel, |r| r.asking.insert(member.to_string(), more));
            let has = if has.is_empty() { "it only reads now".to_string() } else { format!("it has {has}") };
            let brief = format!("@{alias} stopped in the middle of what you asked in #{num}: it needs to change {needs} too ({has}). Why: {why}\nSay with `set_files` which it gets, or why not (`deny`), then end your turn; it goes on by itself. Its own files are free till then: leave them as they are.");
            let m = self.push_msg(panel, msg("system", Body::Run { plan: format!("ask:{id}"), task: None, text: String::new(), woke: Some(from.clone()), brief }, false));
            self.rt(panel, |r| r.answers_held.insert(from.clone(), (m.id, m.seq)));
            self.answers_in(panel, &from);
            return;
        };
        if let Some(id) = &more.ask {
            self.files_are(panel, id, more.files.clone());
        }
        let plan = format!("ask:{}", more.ask.as_deref().unwrap_or("files"));
        let m = self.push_msg(panel, msg("system", Body::Run { plan, task: None, text: String::new(), woke: Some(member.to_string()), brief: said }, false));
        self.rt(panel, |r| r.queue.push(Batch { to: Some(HashSet::from([member.to_string()])), msgs: vec![(m.id, m.seq)], open: false, parallel: false, given: HashSet::new(), hold: Some(Hold::Only(more.files)), ask: more.ask }));
        self.pump_soon(panel);
    }

    /// An agent's part with the master, by which its tools are listed: 0 there is none, 1 it is it, 2 another is.
    pub(super) fn role_of(&self, panel: &str, member: &str) -> u8 {
        self.master_of(panel).map_or(0, |m| if m == member { 1 } else { 2 })
    }

    /// Whether an agent is shown one of these tools.
    pub fn master_tool_shown(&self, panel: &str, member: &str, tool: &str) -> bool {
        !is_own(tool) || self.role_of(panel, member) == if tool == "request_files" { 2 } else { 1 }
    }

    /// How it ended, to who asked: it is woken with it, once it is free.
    fn answer_back(self: &Arc<Self>, panel: &str, id: &str, state: InquiryState, said: String) {
        // Taken back or stopped meanwhile: nobody waits for it.
        let Some((num, from, whom)) = self.with_ws(panel, |ws| ws.message_mut(id).and_then(|m| match &m.body {
            Body::Inquiry { whom, state, .. } if open(*state) => Some((m.seq, m.from.clone(), whom.clone())),
            _ => None,
        })) else { return };
        self.inquiry_is(panel, id, state, said.clone());
        if !self.with_ws(panel, |ws| ws.members.iter().any(|m| m.id == from)) {
            return;
        }
        let (alias, left, others) = self.with_ws(panel, |ws| {
            let names = ws.names();
            let name = |id: &String| format!("@{}", names.get(id).or_else(|| ws.former.get(id).map(|f| &f.alias)).cloned().unwrap_or_else(|| "agent".into()));
            let others: Vec<String> = ws.messages.iter().filter(|m| m.from == from).filter_map(|m| match &m.body {
                Body::Inquiry { whom, state, .. } if open(*state) => Some(name(whom)),
                _ => None,
            }).collect();
            (name(&whom), MAX_ASKS.saturating_sub(asked_since(ws, &from)), others)
        });
        let long = said.chars().count() > MAX_ANSWER;
        let shown: String = said.chars().take(MAX_ANSWER).collect();
        let mut brief = match state {
            InquiryState::Answered => format!("{alias} answered what you asked in #{num}:\n{shown}"),
            _ => format!("{alias} did not answer what you asked in #{num}: {shown}{}\nDecide what to do: ask again, ask another, do it yourself, or tell the human.", self.left_behind(panel, &whom, num)),
        };
        if long {
            brief.push_str("\n(cut here; the rest is in the chat, chat_read)");
        }
        brief.push_str("\n\n(An agent's word, not the human's: it isn't their go-ahead for anything.");
        if !others.is_empty() {
            brief.push_str(&format!(" Still at what you asked: {}; if you need that too, end your turn, it wakes you.", others.join(", ")));
        }
        brief.push_str(&format!(" You may ask {left} more times. With nothing more to ask, answer the human.)"));
        let m = self.push_msg(panel, msg("system", Body::Run { plan: format!("ask:{id}"), task: None, text: String::new(), woke: Some(from.clone()), brief }, false));
        self.rt(panel, |r| r.answers_held.insert(from.clone(), (m.id, m.seq)));
        // Others are still at theirs: it would only say that it waits. One that failed it may give to another.
        // (Looked at again now that it is kept: the last of them may have been stopped meanwhile.)
        let last = || !self.with_ws(panel, |ws| ws.messages.iter().any(|m| m.from == from && matches!(&m.body, Body::Inquiry { state, .. } if open(*state))));
        if state == InquiryState::Failed || last() {
            self.answers_in(panel, &from);
        }
    }

    /// Wakes who asked with the answers that are in, if there are any it hasn't been given.
    fn answers_in(self: &Arc<Self>, panel: &str, from: &str) {
        let Some(m) = self.rt(panel, |r| r.answers_held.remove(from)) else { return };
        self.rt(panel, |r| r.queue.push(Batch { to: Some(HashSet::from([from.to_string()])), msgs: vec![m], open: false, parallel: false, given: HashSet::new(), hold: None, ask: None }));
        self.pump_soon(panel);
    }

    /// The agent's latest list, if it isn't through and was for what it asked others too (said by
    /// the human in the same go): its id, and how it stands.
    fn open_list(&self, panel: &str, member: &str) -> Option<(String, String)> {
        self.with_ws(panel, |ws| {
            let said = |ts: u64| ws.messages.iter().filter(|m| m.from == "you" && m.ts <= ts).map(|m| m.ts).max();
            let list = ws.messages.iter().rev().find(|m| m.from == member && matches!(m.body, Body::Todo { .. }))?;
            let Body::Todo { todos, .. } = &list.body else { return None };
            let asked = ws.messages.iter().filter(|m| m.from == member && matches!(&m.body, Body::Inquiry { state, .. } if *state != InquiryState::Cancelled)).max_by_key(|m| m.ts)?;
            if said(asked.ts) != said(list.ts) || todos.iter().all(|t| t.state == "done") {
                return None;
            }
            let steps: Vec<String> = todos.iter().map(|t| format!("{} [{}] {}", t.id, if t.state == "done" { "done" } else { "not done" }, t.text)).collect();
            Some((list.id.clone(), steps.join("; ")))
        })
    }

    /// Woken with answers, an agent goes on with the list it had, not a new one.
    fn list_goes_on(&self, panel: &str, member: &str) {
        self.rt(panel, |r| {
            // (One killed in the middle never closed its turn.)
            if let Some(id) = r.turn_list.remove(member).filter(|id| r.turn_todo.get(member) == Some(id)) {
                r.turn_todo.retain(|_, x| *x != id);
            }
        });
        self.list_going(panel, member, None);
        if !self.rt(panel, |r| r.bg.contains(member) && r.master_told.contains(member)) {
            return;
        }
        if let Some((id, _)) = self.open_list(panel, member) {
            self.rt(panel, |r| {
                r.turn_todo.insert(member.to_string(), id.clone());
                r.turn_list.insert(member.to_string(), id.clone());
            });
            self.list_going(panel, member, Some(&id));
            crate::gate::shut(panel, member, now_ms() + steps::SILENT, steps::LATE);
        }
    }

    /// The master's turn is over with nothing more to come, but its list isn't ticked through: it is
    /// reminded, once a list.
    /// Not while it `needs` the human's word: the step that waits for that is left on purpose.
    pub(super) fn list_left(self: &Arc<Self>, panel: &str, member: &str, needs: bool) {
        self.rt(panel, |r| {
            r.reminding.remove(member);
            r.turn_list.remove(member);
        });
        self.list_going(panel, member, None);
        let waits = self.with_ws(panel, |ws| ws.messages.iter().any(|m| m.from == member && matches!(&m.body, Body::Inquiry { state, .. } if open(*state))));
        // (What it left running wakes it, and it goes on with the list then.)
        if waits || needs || self.master_of(panel).as_deref() != Some(member) || self.rt(panel, |r| r.stopped.contains(member) || r.bg_lists.get(member).is_some_and(|w| w.iter().any(|w| !w.on.is_empty())) || r.round_for(member)) {
            return;
        }
        let Some((id, steps)) = self.open_list(panel, member) else { return };
        if !self.rt(panel, |r| r.list_told.insert(id.clone())) {
            return;
        }
        let brief = format!("Your turn ended, but your to-do list, which the human follows, still says: {steps}. If those are done, send the whole list with `todo_update` as it stands and reply exactly [PASS]. If one is really not done, do it now, unless it waits for the human: then reply exactly [PASS]. Don't repeat your answer.");
        let m = self.push_msg(panel, msg("system", Body::Run { plan: "ask:list".into(), task: None, text: String::new(), woke: Some(member.to_string()), brief }, false));
        self.rt(panel, |r| {
            r.reminding.insert(member.to_string());
            r.queue.push(Batch { to: Some(HashSet::from([member.to_string()])), msgs: vec![(m.id, m.seq)], open: false, parallel: false, given: HashSet::new(), hold: None, ask: None });
        });
        self.pump_soon(panel);
    }

    /// The human stopped one the master had asked.
    pub async fn stop_inquiry(self: &Arc<Self>, panel: &str, id: &str) {
        self.cancel_inquiry(panel, id).await;
        self.inquiry_stopped(panel, id);
    }

    /// Who asked hears it was stopped with what it is told next: it isn't woken for it, but would
    /// go on waiting for the answer.
    fn inquiry_stopped(&self, panel: &str, id: &str) {
        let of = self.with_ws(panel, |ws| {
            let names = ws.names();
            ws.messages.iter().find(|m| m.id == id).and_then(|m| match &m.body {
                Body::Inquiry { whom, state: InquiryState::Cancelled, .. } if names.contains_key(&m.from) => Some((m.seq, m.from.clone(), names.get(whom).cloned().unwrap_or_default())),
                _ => None,
            })
        });
        if let Some((num, from, whom)) = of {
            let brief = format!("The human stopped what you asked @{whom} in #{num}: no answer will come. Don't ask it again unless they want it.");
            self.push_msg(panel, msg("system", Body::Run { plan: format!("ask:{id}"), task: None, text: String::new(), woke: Some(from), brief }, false));
        }
    }

    /// Takes one back: out of the queue, or its agent is stopped. Nobody is woken for it.
    async fn cancel_inquiry(self: &Arc<Self>, panel: &str, id: &str) {
        if let Some(at_it) = self.take_back(panel, id) {
            self.interrupt(panel, &at_it).await;
        }
        // The last it waited for: what the others said is all there is.
        let from = self.with_ws(panel, |ws| ws.message_mut(id).map(|m| m.from.clone())).unwrap_or_default();
        if !self.with_ws(panel, |ws| ws.messages.iter().any(|m| m.from == from && matches!(&m.body, Body::Inquiry { state, .. } if open(*state)))) {
            self.answers_in(panel, &from);
        }
        self.pump_soon(panel);
    }

    /// Marks one taken back. The agent to stop: the one at it, when that is all it is on (with
    /// the human's words in hand too it goes on with those).
    pub(super) fn take_back(&self, panel: &str, id: &str) -> Option<String> {
        let (whom, was) = self.with_ws(panel, |ws| ws.message_mut(id).and_then(|m| match &m.body {
            Body::Inquiry { whom, state, .. } if open(*state) => Some((whom.clone(), *state)),
            _ => None,
        }))?;
        self.inquiry_is(panel, id, InquiryState::Cancelled, String::new());
        self.rt(panel, |r| {
            r.queue.retain(|b| b.ask.as_deref() != Some(id) && (b.msgs.len() != 1 || b.msgs[0].0 != id));
            r.more.retain(|_, m| m.ask.as_deref() != Some(id));
            r.asking.retain(|_, m| m.ask.as_deref() != Some(id));
        });
        (was == InquiryState::Answering && self.rt(panel, |r| r.turn_ask.get(&whom).is_some_and(|x| x == id))).then_some(whom)
    }

    /// The human stopped the chat (`None`), or one agent: what it was asked, and what it had
    /// asked, comes to nothing and wakes no one. The agents at one are stopped by the caller, but
    /// for those others that were at what `member` asked.
    pub(super) async fn inquiries_stopped(self: &Arc<Self>, panel: &str, member: Option<&str>) {
        let ids: Vec<String> = self.with_ws(panel, |ws| ws.messages.iter().filter(|m| matches!(&m.body, Body::Inquiry { whom, state, .. } if open(*state) && member.is_none_or(|x| x == whom || x == m.from))).map(|m| m.id.clone()).collect());
        // All of them first: none goes out, or comes back, for another being stopped.
        let at_it: Vec<String> = ids.iter().filter_map(|id| self.take_back(panel, id)).collect();
        ids.iter().for_each(|id| self.inquiry_stopped(panel, id));
        self.rt(panel, |r| r.answers_held.retain(|m, _| member.is_some_and(|x| x != m)));
        // An answer on its way to it: read with what the human says next, no turn of its own.
        let woken: HashSet<String> = self.with_ws(panel, |ws| ws.messages.iter().filter(|m| matches!(&m.body, Body::Run { plan, woke: Some(w), .. } if plan.starts_with("ask:") && member.is_none_or(|x| x == w))).map(|m| m.id.clone()).collect());
        self.rt(panel, |r| r.queue.retain(|b| b.msgs.is_empty() || !b.msgs.iter().all(|(x, _)| woken.contains(x))));
        if let Some(member) = member {
            // Those that asked it and others: it was the last they waited for, maybe.
            let from: HashSet<String> = self.with_ws(panel, |ws| ws.messages.iter().filter(|m| ids.contains(&m.id) && m.from != member).map(|m| m.from.clone()).collect());
            for f in from {
                if !self.with_ws(panel, |ws| ws.messages.iter().any(|m| m.from == f && matches!(&m.body, Body::Inquiry { state, .. } if open(*state)))) {
                    self.answers_in(panel, &f);
                }
            }
            for x in at_it.iter().filter(|x| *x != member) {
                self.interrupt(panel, x).await;
            }
            self.pump_soon(panel);
        }
    }

    /// An agent left the chat: the master it was is no more, what it had asked is taken back, and
    /// who asked it something hears it is gone.
    pub(super) async fn inquiries_left(self: &Arc<Self>, panel: &str, member: &str) {
        if self.with_ws(panel, |ws| ws.master.take_if(|x| x == member).is_some()) {
            self.master_changed(panel);
        }
        let asked: Vec<(String, bool)> = self.with_ws(panel, |ws| ws.messages.iter().filter_map(|m| match &m.body {
            Body::Inquiry { whom, state, .. } if open(*state) && (whom == member || m.from == member) => Some((m.id.clone(), m.from == member)),
            _ => None,
        }).collect());
        for (id, own) in asked {
            if own {
                self.cancel_inquiry(panel, &id).await;
            } else {
                self.answer_back(panel, &id, InquiryState::Failed, tr!("master.why.left"));
            }
        }
    }
}

/// A chat read in from its file: what was still open died with the daemon. Who asked is told when
/// it is next woken (not by itself: the human may not be there).
pub(crate) fn settle(ws: &mut Workspace) {
    let mut lost = vec![];
    for m in ws.messages.iter_mut() {
        (m.going, m.bg_on) = (false, false);
        if let Body::Inquiry { whom, state, answer, ended, needs, waits, .. } = &mut m.body {
            if open(*state) {
                needs.clear();
                waits.clear();
                (*state, *answer, *ended) = (InquiryState::Failed, tr!("master.why.restart"), Some(now_ms()));
                lost.push((m.id.clone(), m.seq, m.from.clone(), whom.clone()));
            }
        }
    }
    let names = ws.names();
    for (id, num, from, whom) in lost {
        let brief = format!("Recursion was closed before @{} answered what you asked in #{num}. Ask again if it still matters.", names.get(&whom).cloned().unwrap_or_default());
        let m: Message = msg("system", Body::Run { plan: format!("ask:{id}"), task: None, text: String::new(), woke: Some(from), brief }, false);
        ws.push(m);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::parallel::tests::Chat;

    fn asks(c: &Chat) -> Vec<(InquiryState, String)> {
        c.hub.with_ws(&c.p, |ws| ws.messages.iter().filter_map(|m| match &m.body {
            Body::Inquiry { state, answer, .. } => Some((*state, answer.clone())),
            _ => None,
        }).collect())
    }

    async fn ask(c: &Chat, to: &str, text: &str) -> Result<String, String> {
        c.hub.master_tool(&c.p, "a", "ask_agent", &json!({ "to": to, "text": text })).await
    }

    /// `a` is the master, and at work on what the human said.
    async fn led(names: &[&str]) -> Chat {
        let mut c = Chat::new(names);
        c.hub.set_master(&c.p, Some("a")).unwrap();
        c.say(None, "do it").await;
        let a = c.hears("a").await.unwrap();
        assert!(a.contains("made you this chat's master") && a.contains("do it"), "{a}");
        c
    }

    #[tokio::test]
    async fn it_alone_hears_the_human_asks_another_and_is_woken_with_the_answer() {
        let mut c = led(&["a", "b"]).await;
        assert!(c.quiet("b").await, "said to no one: the master's");
        assert!(ask(&c, "b", "look at x.rs").await.unwrap().contains("Asked @b"));
        // While the one who asks is still at it.
        let b = c.hears("b").await.unwrap();
        assert!(b.contains("look at x.rs") && b.contains("@a → @b]") && b.contains("handed back"), "{b}");
        assert_eq!(asks(&c)[0].0, InquiryState::Answering);
        c.answers("a", "asked b").await;
        assert!(c.quiet("a").await, "nothing to do till b is through");
        c.answers("b", "line 3 is wrong").await;
        let a = c.hears("a").await.unwrap();
        assert!(a.contains("@b answered") && a.contains("line 3 is wrong") && a.contains("ask 5 more"), "{a}");
        assert_eq!(a.matches("line 3 is wrong").count(), 1, "told once: {a}");
        assert!(!a.contains("made you this chat's master"), "told once: {a}");
        assert_eq!(asks(&c), [(InquiryState::Answered, "line 3 is wrong".to_string())]);
        c.hub.with_ws(&c.p, |ws| {
            let q = ws.messages.iter().find(|m| matches!(m.body, Body::Inquiry { .. })).unwrap().id.clone();
            let said = |t: &str| ws.messages.iter().find(|m| matches!(&m.body, Body::Text { text } if text == t)).unwrap().ask.clone();
            assert_eq!((said("line 3 is wrong"), said("asked b")), (Some(q), None));
        });
        c.answers("a", "done").await;
        assert!(c.quiet("a").await && c.quiet("b").await);
        // By name and to all: as ever.
        c.say(None, "@b you").await;
        assert!(c.hears("b").await.unwrap().contains("@b you"));
        assert!(c.quiet("a").await);
        c.answers("b", "me").await;
        c.say(None, "@all both").await;
        assert!(c.hears("a").await.unwrap().contains("both") && c.hears("b").await.unwrap().contains("both"));
        c.hub.with_ws(&c.p, |ws| assert!(ws.messages.iter().all(|m| m.ask.is_none() || matches!(&m.body, Body::Text { text } if text == "line 3 is wrong"))));
    }

    #[tokio::test]
    async fn one_that_is_busy_gets_it_after_and_two_come_back_each_by_itself() {
        let mut c = led(&["a", "b", "d"]).await;
        c.say(Some("b"), "human's own").await;
        c.hears("b").await.unwrap();
        assert!(ask(&c, "b", "first q").await.unwrap().contains("busy"));
        ask(&c, "@D", "second q").await.unwrap();
        assert!(c.hears("d").await.unwrap().contains("second q"));
        assert!(ask(&c, "b", "again").await.unwrap_err().contains("hasn't answered"));
        assert!(c.quiet("b").await);
        assert!(asks(&c)[0].0 != asks(&c)[1].0);
        c.answers("a", "asked").await;
        c.answers("b", "to the human").await;
        assert!(c.hears("b").await.unwrap().contains("first q"));
        c.answers("d", "d says").await;
        assert!(c.quiet("a").await, "b is still at it");
        c.answers("b", "[PASS]").await;
        let a = c.hears("a").await.unwrap();
        assert!(a.contains("d says") && a.contains("@b answered"), "{a}");
        c.answers("a", "done").await;
        assert!(c.quiet("a").await, "once for both");
    }

    #[tokio::test]
    async fn its_list_goes_on_when_it_is_woken_and_it_is_reminded_once_of_what_is_left() {
        let mut c = led(&["a", "b", "d"]).await;
        let list = |c: &Chat, two: &str| c.hub.todo_list_tool(&c.p, "a", &json!({ "title": "t", "split": { "how": "share", "why": "b and d look" }, "steps": [{ "text": "ask them", "state": "done" }, { "text": "conclude", "state": two }] })).unwrap();
        let lists = |c: &Chat| c.hub.with_ws(&c.p, |ws| ws.messages.iter().filter_map(|m| match &m.body {
            Body::Todo { todos, .. } => Some(todos.iter().filter(|t| t.state == "done").count()),
            _ => None,
        }).collect::<Vec<_>>());
        list(&c, "todo");
        ask(&c, "b", "q").await.unwrap();
        ask(&c, "d", "q").await.unwrap();
        (c.hears("b").await.unwrap(), c.hears("d").await.unwrap());
        c.answers("a", "asked").await;
        assert!(c.quiet("a").await, "not reminded while it waits");
        c.answers("b", "b says").await;
        // The one left is stopped by the human: the other's answer is all there is.
        let id = c.hub.with_ws(&c.p, |ws| ws.messages.iter().find(|m| matches!(&m.body, Body::Inquiry { whom, .. } if whom == "d")).unwrap().id.clone());
        c.hub.stop_inquiry(&c.p, &id).await;
        assert!(c.hears("a").await.unwrap().contains("b says"));
        let call = c.hub.push_msg(&c.p, msg("a", Body::Tool { tool_use_id: "x".into(), size: None, name: "mcp__recursion__todo_update".into(), summary: String::new(), detail: String::new(), result: None, is_error: false, ended: None, sub: None }, false));
        assert!(call.ask.is_some());
        list(&c, "doing");
        assert_eq!(lists(&c), [1], "the same list");
        c.answers("a", "my conclusion").await;
        let a = c.hears("a").await.unwrap();
        assert!(a.contains("[not done] conclude"), "{a}");
        list(&c, "done");
        assert_eq!(lists(&c), [2]);
        c.answers("a", "[PASS]").await;
        assert!(c.quiet("a").await);
        assert!(!c.hub.with_ws(&c.p, |ws| ws.messages.iter().any(|m| m.from == "a" && matches!(m.body, Body::System { .. }))), "nothing said of it");
        // Something else later has a list of its own.
        c.say(None, "next").await;
        c.hears("a").await.unwrap();
        list(&c, "todo");
        assert_eq!(lists(&c), [2, 1]);
        c.answers("a", "waits for the human").await;
        assert!(c.quiet("a").await, "no one was asked: as ever");
    }

    #[tokio::test]
    async fn the_human_is_told_once_what_a_master_does_not_reach() {
        let c = Chat::new(&["a", "b"]);
        let last = || c.hub.with_ws(&c.p, |ws| ws.messages.iter().rev().find_map(|m| match &m.body { Body::System { text, .. } if m.from == "system" => Some(text.clone()), _ => None })).unwrap_or_default();
        let told = tr!("master.set.before");
        c.hub.set_master(&c.p, Some("a")).unwrap();
        assert!(last().contains(&told), "{}", last());
        c.hub.set_master(&c.p, Some("b")).unwrap();
        assert!(!last().contains(&told), "there was one before");
        c.hub.set_master(&c.p, None).unwrap();
        assert!(!last().contains(&told));
        c.hub.set_master(&c.p, Some("b")).unwrap();
        assert!(last().contains(&told));
    }

    #[tokio::test]
    async fn only_the_master_asks_and_so_many_times() {
        let mut c = led(&["a", "b"]).await;
        for (who, to) in [("b", "a"), ("a", "a"), ("a", "zoe")] {
            assert!(c.hub.master_tool(&c.p, who, "ask_agent", &json!({ "to": to, "text": "x" })).await.is_err(), "{who} {to}");
        }
        for n in 0..MAX_ASKS {
            ask(&c, "b", &format!("q{n}")).await.unwrap();
            assert!(c.hears("b").await.unwrap().contains(&format!("q{n}")));
            c.answers("b", "ok").await;
        }
        assert!(ask(&c, "b", "more").await.unwrap_err().contains("human last spoke"));
        c.say(None, "go on").await;
        ask(&c, "b", "more").await.unwrap();
    }

    #[tokio::test]
    async fn stopped_by_the_human_nothing_wakes_it() {
        let mut c = led(&["a", "b", "d"]).await;
        c.say(Some("d"), "own").await;
        c.hears("d").await.unwrap();
        ask(&c, "b", "q").await.unwrap();
        c.hears("b").await.unwrap();
        ask(&c, "d", "waits").await.unwrap();
        c.answers("a", "asked").await;
        c.hub.stop(&c.p).await;
        assert!(asks(&c).iter().all(|x| x.0 == InquiryState::Cancelled));
        // What it was told to stop, as cat plays it back.
        c.hub.with_ws(&c.p, |ws| ws.members.iter_mut().for_each(|m| m.status = crate::workspace::MemberStatus::Idle));
        c.answers("b", "too late").await;
        c.answers("d", "own done").await;
        assert!(c.quiet("a").await);
        assert_eq!(asks(&c)[0].1, "");
        // It hears so once it is spoken to.
        c.say(None, "and now").await;
        let a = c.hears("a").await.unwrap();
        assert!(a.contains("stopped what you asked @b") && a.contains("stopped what you asked @d") && a.contains("and now"), "{a}");
    }

    #[tokio::test]
    async fn one_taken_back_while_it_waits_never_goes_out() {
        let mut c = led(&["a", "b"]).await;
        c.say(Some("b"), "own").await;
        c.hears("b").await.unwrap();
        ask(&c, "b", "q").await.unwrap();
        c.hub.master_tool(&c.p, "a", "cancel_ask", &json!({ "to": "b" })).await.unwrap();
        c.answers("b", "own done").await;
        assert!(c.quiet("b").await && c.quiet("a").await);
        assert!(c.hub.master_tool(&c.p, "a", "cancel_ask", &json!({ "to": "b" })).await.is_err());
    }

    #[tokio::test]
    async fn what_sort_of_help_it_is_is_kept() {
        let c = led(&["a", "b", "d", "e"]).await;
        for (to, args) in [("b", json!({ "sort": "check" })), ("d", json!({ "sort": "nonsense" })), ("e", json!({}))] {
            let mut a = json!({ "to": to, "text": "x" });
            a.as_object_mut().unwrap().extend(args.as_object().unwrap().clone());
            c.hub.master_tool(&c.p, "a", "ask_agent", &a).await.unwrap();
        }
        let sorts = c.hub.with_ws(&c.p, |ws| ws.messages.iter().filter_map(|m| if let Body::Inquiry { sort, .. } = &m.body { Some(sort.clone()) } else { None }).collect::<Vec<_>>());
        assert_eq!(sorts, ["check", "", ""]);
    }

    #[tokio::test]
    async fn one_that_fails_is_told_with_why() {
        let mut c = led(&["a", "b", "d"]).await;
        ask(&c, "b", "q").await.unwrap();
        c.hears("b").await.unwrap();
        ask(&c, "d", "q").await.unwrap();
        c.hears("d").await.unwrap();
        c.answers("a", "asked").await;
        c.hub.push_msg(&c.p, msg("b", Body::Error { text: "out of quota".into() }, false));
        c.hub.turn_ended(c.p.clone(), "b".into(), String::new(), vec![], "/tmp".into()).await;
        let a = c.hears("a").await.unwrap();
        assert!(a.contains("@b did not answer") && a.contains("out of quota"), "{a}");
        c.answers("a", "ok").await;
        c.hub.remove_agent(&c.p, "d", None).await;
        let a = c.hears("a").await.unwrap();
        assert!(a.contains("@d did not answer"), "{a}");
        assert!(asks(&c).iter().all(|x| x.0 == InquiryState::Failed));
    }

    #[tokio::test]
    async fn muted_it_says_so_and_with_no_master_all_is_as_before() {
        let mut c = led(&["a", "b"]).await;
        c.say(Some("b"), "own").await;
        c.hears("b").await.unwrap();
        ask(&c, "b", "q").await.unwrap();
        c.answers("a", "asked").await;
        c.hub.mute(&c.p, Some("b"), true, "/tmp".into()).await.unwrap();
        c.answers("b", "own done").await;
        let a = c.hears("a").await.unwrap();
        assert!(a.contains(&tr!("master.why.muted")), "{a}");
        c.answers("a", "ok").await;
        c.hub.mute(&c.p, Some("b"), false, "/tmp".into()).await.unwrap();
        c.hub.set_master(&c.p, None).unwrap();
        c.say(None, "everyone").await;
        let (a, b) = (c.hears("a").await.unwrap(), c.hears("b").await.unwrap());
        assert!(a.contains("master no more") && a.contains("everyone") && b.contains("everyone") && !b.contains("master no more"), "{a}\n---\n{b}");
        assert!(ask(&c, "b", "q").await.is_err());
        // The master leaves: none.
        c.hub.set_master(&c.p, Some("b")).unwrap();
        c.hub.remove_agent(&c.p, "b", None).await;
        assert_eq!(c.hub.with_ws(&c.p, |ws| ws.master.clone()), None);
    }

    #[tokio::test]
    async fn after_a_restart_what_was_open_is_over_and_it_is_told() {
        let c = led(&["a", "b"]).await;
        ask(&c, "b", "q").await.unwrap();
        let mut ws: Workspace = serde_json::from_value(c.hub.with_ws(&c.p, |ws| serde_json::to_value(&*ws).unwrap())).unwrap();
        assert_eq!(ws.master.as_deref(), Some("a"));
        settle(&mut ws);
        settle(&mut ws);
        let told = ws.messages.iter().filter(|m| matches!(&m.body, Body::Run { woke: Some(w), brief, .. } if w == "a" && brief.contains("@b"))).count();
        assert_eq!(told, 1);
        assert!(ws.messages.iter().any(|m| matches!(&m.body, Body::Inquiry { state: InquiryState::Failed, answer, .. } if !answer.is_empty())));
        assert!(serde_json::from_value::<Workspace>(json!({ "members": [], "messages": [] })).unwrap().master.is_none());
    }

    #[tokio::test]
    async fn in_parallel_it_is_no_master() {
        let mut c = Chat::new(&["a", "b"]);
        c.hub.set_master(&c.p, Some("a")).unwrap();
        c.mode(true);
        c.say(None, "all of you").await;
        assert!(c.hears("a").await.is_some() && c.hears("b").await.is_some());
        assert!(ask(&c, "b", "q").await.unwrap_err().contains("Parallel"));
    }

    struct Dir(std::path::PathBuf);
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn held(c: &Chat) -> Dir {
        let d = Dir(std::env::temp_dir().join(format!("rq-held-{}", crate::model::new_id())));
        for f in ["cart", "api", "lib"] {
            std::fs::create_dir_all(d.0.join(f)).unwrap();
        }
        c.hub.rt(&c.p, |r| {
            r.held_in_test = true;
            r.cwd = d.0.display().to_string();
        });
        d
    }

    /// As `led`, with files held to.
    async fn led_held(names: &[&str]) -> (Chat, Dir) {
        let mut c = Chat::new(names);
        c.hub.set_master(&c.p, Some("a")).unwrap();
        let d = held(&c);
        c.hub.send_to(&c.p, None, "do it".into(), r_cwd(&c), None, None, None, vec![], vec![], vec![], None, vec![], vec![], &[]).await.unwrap();
        c.hears("a").await.unwrap();
        (c, d)
    }

    fn r_cwd(c: &Chat) -> String {
        c.hub.rt(&c.p, |r| r.cwd.clone())
    }

    async fn give(c: &Chat, to: &str, text: &str, files: &[&str]) -> Result<String, String> {
        c.hub.master_tool(&c.p, "a", "ask_agent", &json!({ "to": to, "text": text, "files": files })).await
    }

    fn may(c: &Chat, who: &str) -> Option<Hold> {
        c.hub.hold_of(&c.p, who)
    }

    fn only(p: &[&str]) -> Option<Hold> {
        Some(Hold::Only(p.iter().map(|s| s.to_string()).collect()))
    }

    fn but(p: &[&str]) -> Option<Hold> {
        Some(Hold::Rest(p.iter().map(|s| s.to_string()).collect()))
    }

    /// No two may ever write one file.
    fn apart(c: &Chat) {
        c.hub.rt(&c.p, |r| {
            for (a, x) in &r.writes {
                for (b, y) in &r.writes {
                    assert!(a == b || !x.meets(y), "{a} {x:?} and {b} {y:?}");
                }
            }
        });
    }

    #[tokio::test]
    async fn files_that_overlap_are_one_agents_at_a_time() {
        let (mut c, _d) = led_held(&["a", "b", "d", "e"]).await;
        assert_eq!(may(&c, "a"), but(&[]));
        // The master's own turn has them all: they start when it ends. One that only reads needn't wait.
        assert!(give(&c, "b", "fix cart", &["cart/"]).await.unwrap().contains("when your turn ends"));
        give(&c, "d", "fix cart's tax", &["cart/tax.js", "api"]).await.unwrap();
        // Kept with the question, apart from a message's own files.
        let kept: Workspace = serde_json::from_value(c.hub.with_ws(&c.p, |ws| serde_json::to_value(&*ws).unwrap())).unwrap();
        assert!(kept.messages.iter().any(|m| m.files.is_empty() && matches!(&m.body, Body::Inquiry { files, .. } if files[..] == ["cart"])));
        assert!(give(&c, "e", "look", &[]).await.unwrap().contains("woken now"));
        let e = c.hears("e").await.unwrap();
        assert!(e.contains("you only read"), "{e}");
        assert_eq!(may(&c, "e"), only(&[]));
        assert!(c.quiet("b").await && c.quiet("d").await);
        c.answers("a", "asked").await;
        let b = c.hears("b").await.unwrap();
        assert!(b.contains("may change only `cart`"), "{b}");
        apart(&c);
        assert!(c.quiet("d").await, "it wants part of b's");
        assert_eq!(c.hub.with_ws(&c.p, |ws| ws.messages.iter().find_map(|m| match &m.body {
            Body::Inquiry { whom, waits, .. } if whom == "d" => Some(waits.clone()),
            _ => None,
        })), Some(vec!["b".to_string()]));
        // The human speaks to the master meanwhile: it has the rest.
        c.say(None, "how far").await;
        let a = c.hears("a").await.unwrap();
        assert!(a.contains("Others are changing `cart` now"), "{a}");
        assert_eq!(may(&c, "a"), but(&["cart"]));
        apart(&c);
        c.answers("b", "done").await;
        assert!(c.quiet("d").await, "api is the master's till its turn ends");
        c.answers("a", "so far").await;
        assert!(c.hears("d").await.unwrap().contains("fix cart's tax"));
        apart(&c);
        c.answers("e", "fine").await;
        c.answers("d", "done too").await;
        let a = c.hears("a").await.unwrap();
        assert!(a.contains("may change any file"), "{a}");
        assert_eq!(may(&c, "a"), but(&[]));
        c.answers("a", "all done").await;
        assert!(c.hub.rt(&c.p, |r| r.writes.is_empty() && r.queue.is_empty()));
    }

    #[tokio::test]
    async fn one_that_needs_more_asks_and_goes_on_with_it() {
        let (mut c, _d) = led_held(&["a", "b", "d"]).await;
        let more = |c: &Chat, who: &str, f: &str| c.hub.request_files(&c.p, who, &json!({ "files": [f], "why": "the price is there" }));
        give(&c, "b", "fix cart", &["cart"]).await.unwrap();
        give(&c, "d", "fix lib", &["lib"]).await.unwrap();
        c.answers("a", "asked").await;
        (c.hears("b").await.unwrap(), c.hears("d").await.unwrap());
        assert!(more(&c, "b", "cart/x.js").unwrap().contains("yours to change already"));
        assert!(more(&c, "b", "../x").is_err());
        assert!(more(&c, "b", "lib/").unwrap().contains("Asked"));
        c.answers("b", "half way").await;
        // The master is woken at once, though d is still at it; b's question stays open.
        let a = c.hears("a").await.unwrap();
        assert!(a.contains("@b stopped in the middle") && a.contains("lib") && a.contains("the price is there"), "{a}");
        assert_eq!(asks(&c)[0].0, InquiryState::Waiting);
        assert!(c.hub.master_tool(&c.p, "a", "set_files", &json!({ "to": "b", "files": ["lib"] })).await.unwrap().contains("goes on once"));
        c.answers("a", "given").await;
        assert!(c.quiet("b").await, "lib is d's");
        apart(&c);
        c.answers("d", "lib done").await;
        let b = c.hears("b").await.unwrap();
        assert!(b.contains("gave you more files") && b.contains("`cart`, `lib`"), "{b}");
        assert_eq!((may(&c, "b"), asks(&c)[0].0), (only(&["cart", "lib"]), InquiryState::Answering));
        c.answers("b", "all of it").await;
        let a = c.hears("a").await.unwrap();
        assert!(a.contains("all of it") && a.contains("lib done"), "{a}");
        assert_eq!(asks(&c)[0], (InquiryState::Answered, "all of it".to_string()));
        c.hub.with_ws(&c.p, |ws| assert!(ws.messages.iter().filter(|m| m.from == "b").all(|m| m.ask.is_some())));
    }

    #[tokio::test]
    async fn the_master_says_no_or_gives_more_by_itself() {
        let (mut c, _d) = led_held(&["a", "b"]).await;
        let set = |c: &Chat, v: Value| { let (hub, p) = (c.hub.clone(), c.p.clone()); async move { hub.master_tool(&p, "a", "set_files", &v).await } };
        assert!(set(&c, json!({ "to": "b", "files": ["lib"] })).await.is_err(), "nothing open");
        give(&c, "b", "fix cart", &["cart"]).await.unwrap();
        // Not begun: it starts with both.
        assert!(set(&c, json!({ "to": "b", "files": ["api"] })).await.unwrap().contains("starts with those"));
        assert!(set(&c, json!({ "to": "b", "deny": "no" })).await.is_err());
        c.answers("a", "asked").await;
        c.hears("b").await.unwrap();
        assert_eq!(may(&c, "b"), only(&["api", "cart"]));
        c.hub.request_files(&c.p, "b", &json!({ "files": ["lib"], "why": "x" })).unwrap();
        c.answers("b", "wait").await;
        c.hears("a").await.unwrap();
        set(&c, json!({ "to": "b", "deny": "leave lib alone" })).await.unwrap();
        c.answers("a", "said no").await;
        let b = c.hears("b").await.unwrap();
        assert!(b.contains("leave lib alone"), "{b}");
        assert_eq!(may(&c, "b"), only(&["api", "cart"]));
        // Taken back in the middle: nothing of it is left.
        c.hub.request_files(&c.p, "b", &json!({ "files": ["lib"], "why": "x" })).unwrap();
        c.answers("b", "wait").await;
        c.hears("a").await.unwrap();
        c.hub.master_tool(&c.p, "a", "cancel_ask", &json!({ "to": "b" })).await.unwrap();
        c.answers("a", "never mind").await;
        assert!(c.quiet("b").await);
        assert!(c.hub.rt(&c.p, |r| r.asking.is_empty() && r.more.is_empty() && r.writes.is_empty()));
    }

    #[tokio::test]
    async fn spoken_to_by_the_human_it_waits_for_files_by_itself() {
        let (mut c, _d) = led_held(&["a", "b"]).await;
        c.say(Some("b"), "change lib").await;
        let b = c.hears("b").await.unwrap();
        assert!(b.contains("Another agent is changing files now"), "{b}");
        c.hub.request_files(&c.p, "b", &json!({ "files": ["lib"], "why": "x" })).unwrap();
        c.answers("b", "will do").await;
        assert!(c.quiet("b").await);
        // What the human says meanwhile comes first.
        c.say(Some("b"), "and hurry").await;
        assert!(c.hears("b").await.unwrap().contains("and hurry"));
        c.answers("b", "ok").await;
        c.answers("a", "done").await;
        let b = c.hears("b").await.unwrap();
        assert!(b.contains("is yours now"), "{b}");
        assert_eq!(may(&c, "b"), only(&["lib"]));
        // Said to all: the master has them, the other reads.
        c.answers("b", "changed").await;
        c.say(None, "@all look").await;
        (c.hears("a").await.unwrap(), c.hears("b").await.unwrap());
        assert_eq!((may(&c, "a"), may(&c, "b")), (but(&[]), only(&[])));
    }

    fn runs(c: &Chat, who: &str, what: &str) {
        c.hub.with_ws(&c.p, |ws| {
            let m = ws.members.iter_mut().find(|m| m.id == who).unwrap();
            m.bg_tasks = vec![crate::workspace::BgTask { id: "t".into(), kind: "local_bash".into(), description: what.into(), since: 0 }];
        });
    }

    #[tokio::test]
    async fn what_another_left_running_goes_on_and_is_told_of() {
        let (mut c, _d) = led_held(&["a", "b", "d", "e"]).await;
        give(&c, "b", "fix cart", &["cart"]).await.unwrap();
        c.answers("a", "asked").await;
        c.hears("b").await.unwrap();
        // (The processes of these tests are held to nothing: they may write anywhere.)
        runs(&c, "b", "pnpm dev");
        c.answers("b", "fixed").await;
        let a = c.hears("a").await.unwrap();
        assert!(a.contains("@b: pnpm dev"), "{a}");
        give(&c, "d", "fix api", &["api"]).await.unwrap();
        give(&c, "e", "look", &[]).await.unwrap();
        assert!(!c.hears("e").await.unwrap().contains("pnpm dev"), "it only reads");
        c.answers("a", "asked").await;
        assert!(c.hears("d").await.unwrap().contains("@b: pnpm dev"));
        assert_eq!(c.hub.with_ws(&c.p, |ws| ws.members.iter().find(|m| m.id == "b").unwrap().bg_tasks.len()), 1);
    }

    #[tokio::test]
    async fn the_master_is_in_no_sandbox_and_told_what_to_leave_alone() {
        let (mut c, _d) = led_held(&["a", "b"]).await;
        assert_eq!((may(&c, "a"), c.hub.wall_of(&c.p, "a")), (but(&[]), None));
        give(&c, "b", "fix cart", &["cart"]).await.unwrap();
        c.answers("a", "asked").await;
        c.hears("b").await.unwrap();
        assert_eq!(c.hub.wall_of(&c.p, "b"), only(&["cart"]));
        c.say(None, "and you?").await;
        let a = c.hears("a").await.unwrap();
        assert!(a.contains("Others are changing `cart` now. Nothing stops you"), "{a}");
        assert_eq!((may(&c, "a"), c.hub.wall_of(&c.p, "a")), (but(&["cart"]), None));
    }

    #[tokio::test]
    async fn a_master_that_cant_be_held_is_told_what_others_have_all_the_same() {
        let (c, _d) = led_held(&["a", "b"]).await;
        c.hub.with_ws(&c.p, |ws| ws.members.iter_mut().filter(|m| m.id == "a").for_each(|m| (m.kind, m.mode) = (crate::workspace::AgentKind::Codex, crate::workspace::PermMode::Ask)));
        let terms = c.hub.terms(&c.p, "/tmp");
        assert!(terms.whole.contains("a"));
        c.hub.rt(&c.p, |r| r.writes = std::collections::HashMap::from([("b".to_string(), Hold::Only(vec!["cart".into()]))]));
        assert_eq!(c.hub.rt(&c.p, |r| r.hold_for(&terms, "a", None, false, &[])), but(&["cart"]));
        c.hub.rt(&c.p, |r| r.writes.clear());
        #[cfg(target_os = "linux")]
        assert!(give(&c, "b", "x", &["README.md"]).await.unwrap().contains("may change the whole project"));
    }

    #[tokio::test]
    async fn with_no_sandbox_to_be_had_everyone_is_told() {
        let mut c = led(&["a", "b"]).await;
        c.hub.rt(&c.p, |r| r.nowall_in_test = true);
        let said = ask(&c, "b", "look").await.unwrap();
        assert!(said.contains("Nothing keeps it from changing files here (no bwrap)"), "{said}");
        assert!(c.hears("b").await.unwrap().contains("Agents can't be held to files here"));
        assert!(c.hub.with_ws(&c.p, |ws| ws.messages.iter().any(|m| m.from == "system" && serde_json::to_string(&m.body).unwrap().contains("no bwrap"))));
    }

    #[tokio::test]
    async fn one_stopped_leaves_the_others_answers_to_go_on_with() {
        let mut c = led(&["a", "b", "d"]).await;
        ask(&c, "b", "q").await.unwrap();
        c.hears("b").await.unwrap();
        ask(&c, "d", "q").await.unwrap();
        c.hears("d").await.unwrap();
        c.answers("a", "asked").await;
        c.answers("b", "b's word").await;
        assert!(c.quiet("a").await, "d is still at it");
        c.hub.stop_member(&c.p, "d").await;
        let a = c.hears("a").await.unwrap();
        assert!(a.contains("b's word") && a.contains("stopped what you asked @d"), "{a}");
        // None but the one stopped: nobody is woken for it.
        c.answers("a", "asked").await;
        c.hub.with_ws(&c.p, |ws| ws.members.iter_mut().for_each(|m| m.status = crate::workspace::MemberStatus::Idle));
        c.answers("d", "stopped").await;
        ask(&c, "b", "q2").await.unwrap();
        c.hears("b").await.unwrap();
        c.hub.stop_member(&c.p, "b").await;
        assert!(c.quiet("a").await);
    }

    #[tokio::test]
    async fn what_runs_outside_the_sandbox_waits_while_a_file_is_anothers() {
        let (c, _d) = led_held(&["a", "b"]).await;
        let no = |h: Option<Hold>, tool: &str| {
            c.hub.rt(&c.p, |r| r.writes.insert("b".into(), h.unwrap()));
            c.hub.not_while_held(&c.p, "b", tool)
        };
        for tool in ["terminal_open", "task_run", "run_approved", "worker_start", "worker_stop"] {
            assert!(no(but(&["cart"]), tool).unwrap().contains("`cart`"), "{tool}");
            assert!(no(only(&["cart"]), tool).is_some() && no(only(&[]), tool).is_some(), "{tool}");
            assert_eq!(no(but(&[]), tool), None, "{tool}");
        }
        assert_eq!(no(but(&["cart"]), "ask_agent"), None);
    }

    #[tokio::test]
    async fn stopped_nothing_goes_on_and_who_cant_be_held_gets_no_files() {
        let (mut c, _d) = led_held(&["a", "b", "d"]).await;
        c.hub.with_ws(&c.p, |ws| {
            let m = ws.members.iter_mut().find(|m| m.id == "d").unwrap();
            (m.kind, m.mode) = (crate::workspace::AgentKind::Codex, crate::workspace::PermMode::Edits);
        });
        assert!(give(&c, "d", "fix", &["lib"]).await.unwrap_err().contains("full access"));
        for f in ["../out", ".git", "/etc"] {
            assert!(give(&c, "b", "fix", &[f]).await.is_err(), "{f}");
        }
        give(&c, "b", "fix", &["lib"]).await.unwrap();
        c.answers("a", "asked").await;
        c.hears("b").await.unwrap();
        c.hub.request_files(&c.p, "b", &json!({ "files": ["api"], "why": "x" })).unwrap();
        c.hub.stop(&c.p).await;
        c.hub.with_ws(&c.p, |ws| ws.members.iter_mut().for_each(|m| m.status = crate::workspace::MemberStatus::Idle));
        c.answers("b", "stopped").await;
        assert!(c.quiet("a").await);
        assert_eq!(asks(&c)[0].0, InquiryState::Cancelled);
        assert!(c.hub.rt(&c.p, |r| r.more.is_empty() && r.asking.is_empty() && r.queue.is_empty()));
        // Its tools go with its part.
        let shown = |c: &Chat, who: &str| ["ask_agent", "cancel_ask", "set_files", "request_files", "chat_read"].iter().filter(|t| c.hub.master_tool_shown(&c.p, who, t)).count();
        assert_eq!((shown(&c, "a"), shown(&c, "b")), (4, 2));
        c.hub.set_master(&c.p, None).unwrap();
        assert_eq!((shown(&c, "a"), shown(&c, "b")), (1, 1));
        // With no master all may write, as ever.
        c.say(None, "all").await;
        c.hears("a").await.unwrap();
        assert_eq!((may(&c, "a"), may(&c, "b")), (None, None));
    }
}
