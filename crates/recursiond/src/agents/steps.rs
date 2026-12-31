//! An agent's to-do list in its reply: its steps keep who they are and when they were worked on,
//! whatever words and order the agent sends them in; the list is kept up to date by holding back
//! the agent's next tool call when it has been silent for too long (gate.rs); and the human's 👎
//! on a step sends the agent back to it, to run something before it may be ticked again.

use super::{msg, Hub};
use crate::gate;
use crate::i18n::tr;
use crate::workspace::{now_ms, AgentKind, BgTask, Body, MemberStatus, Message, Split, TodoStep};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::Arc;

/// The longest an agent works on without saying how far it is.
pub(super) const SILENT: u64 = 120_000;
pub(super) const LATE: &str = "Not run yet: the human follows your to-do list, and you haven't updated it for over two minutes. Send the whole list \
as it stands now with `todo_update` (what is finished as done, what you are on as doing; the same list again if nothing changed), then make this call again.";

/// Whether a tool is only for keeping the list.
pub(super) fn keeps_list(name: &str) -> bool {
    name.ends_with("todo_update") || name == "update_plan" || name == "TodoWrite"
}

/// Whether two steps' words say much the same: one of them reworded.
fn alike(a: &str, b: &str) -> bool {
    let of = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).collect::<std::collections::HashSet<_>>();
    let (a, b) = (of(a), of(b));
    a.intersection(&b).count() * 2 >= a.len().min(b.len()).max(1)
}

/// The list the agent sends now, over the one it had: a step is told by its id, else by its words,
/// else by its place when it was reworded. `ran`: whether the agent ran anything since then.
fn merge(old: &[TodoStep], new: Vec<TodoStep>, at: u64, ran: impl Fn(u64) -> bool) -> Vec<TodoStep> {
    let mut free: Vec<bool> = vec![true; old.len()];
    let mut from: Vec<Option<usize>> = vec![None; new.len()];
    let mut take = |same: &dyn Fn(usize, &TodoStep, usize, &TodoStep) -> bool| {
        for (i, n) in new.iter().enumerate().filter(|(i, _)| from[*i].is_none()).collect::<Vec<_>>() {
            if let Some(k) = (0..old.len()).find(|&k| free[k] && same(i, n, k, &old[k])) {
                (from[i], free[k]) = (Some(k), false);
            }
        }
    };
    take(&|_, n, _, o| n.id != 0 && n.id == o.id);
    take(&|_, n, _, o| n.text == o.text);
    take(&|i, n, k, o| i == k && alike(&n.text, &o.text));
    let mut next = old.iter().map(|o| o.id).max().unwrap_or(0);
    let mut out: Vec<TodoStep> = new.into_iter().zip(from).map(|(n, from)| {
        let mut s = from.map(|k| old[k].clone()).unwrap_or_else(|| {
            next += 1;
            TodoStep { id: next, ..Default::default() }
        });
        (s.text, s.state) = (n.text, n.state);
        s
    }).collect();
    // One the human said is wrong doesn't go by being left out.
    for (k, o) in old.iter().enumerate().filter(|(k, o)| free[*k] && o.open_redo()) {
        out.insert(k.min(out.len()), o.clone());
    }
    for s in &mut out {
        match s.redo.as_str() {
            "bad" => (s.redo, s.redo_at, s.state) = ("again".into(), at, "doing".into()),
            "again" if s.state == "done" && ran(s.redo_at) => s.redo = "checked".into(),
            "again" => s.state = "doing".into(),
            _ => {}
        }
        s.timed(at);
    }
    out
}

/// A list, and the background work of its agent it waits for. `due`: some of that ended since its
/// agent was last woken (1: since its last turn, 2: in that turn).
#[derive(Default)]
pub(super) struct Waits {
    pub list: String,
    pub on: HashSet<String>,
    due: u8,
}

impl Hub {
    /// Show a turn's to-do list: a card of the turn's, updated in place. An empty one shows nothing.
    /// `title`: what it is all for; empty: as it was.
    pub(super) fn set_todo(&self, panel: &str, member: &str, title: &str, todos: Vec<TodoStep>) {
        self.put_todo(panel, member, title, todos, None);
    }

    /// `split`: what a master decided (split.rs); None: as it was. With that a list may be empty:
    /// one there was stays.
    pub(super) fn put_todo(&self, panel: &str, member: &str, title: &str, todos: Vec<TodoStep>, split: Option<Split>) {
        let todos: Vec<_> = todos.into_iter().filter(|t| !t.text.is_empty()).collect();
        if todos.is_empty() && split.is_none() {
            return;
        }
        let since = self.rt(panel, |r| r.turn_start.get(member).map(|t| t.0)).unwrap_or(0);
        // The steps change when the agent said so: what it called in the same breath comes after.
        let at = self.with_ws(panel, |ws| {
            ws.messages.iter().rev().take(40).find(|m| m.from == member && m.ts >= since && matches!(&m.body, Body::Tool { name, result: None, .. } if keeps_list(name))).map(|m| m.ts)
        });
        let at = at.unwrap_or_else(now_ms);
        let id = self.rt(panel, |r| r.turn_todo.get(member).cloned());
        let old = id.as_deref().and_then(|id| self.with_ws(panel, |ws| match &ws.message_mut(id)?.body {
            Body::Todo { title, split, todos } => Some((title.clone(), split.clone(), todos.clone())),
            _ => None,
        }));
        let (was, decided, before) = old.clone().unwrap_or_default();
        let split = split.or(decided);
        let title = if title.is_empty() { was } else { title.to_string() };
        let todos = if todos.is_empty() { before } else { merge(&before, todos, at, |since| self.ran(panel, member, since)) };
        let listed = !todos.is_empty();
        match id.filter(|_| old.is_some()) {
            Some(id) => self.update_msg(panel, &id, |m| m.body = Body::Todo { title, split, todos }),
            None => {
                let m = self.push_msg(panel, msg(member, Body::Todo { title, split, todos }, false));
                self.rt(panel, |r| r.turn_todo.insert(member.to_string(), m.id.clone()));
            }
        }
        // A list sent just as the human pressed 👎: its agent is still to be told.
        if listed && !gate::untold(panel, member) {
            gate::shut(panel, member, now_ms() + SILENT, LATE);
        }
    }

    /// A turn is over. A list of it not through waits for what its agent started in it and left
    /// running: that wakes it. (Only Claude is woken so; Codex says nothing until it is spoken to.)
    pub(super) fn list_waits(&self, panel: &str, member: &str) {
        let running: HashSet<String> = self.with_ws(panel, |ws| ws.members.iter().filter(|m| m.id == member && m.kind == AgentKind::Claude).flat_map(|m| m.bg_tasks.iter().map(|t| t.id.clone())).collect());
        let list = self.rt(panel, |r| r.turn_todo.get(member).cloned());
        let left = list.as_deref().is_some_and(|id| self.left_of(panel, id));
        self.rt(panel, |r| {
            let new = r.bg_new.remove(member).unwrap_or_default();
            r.bg_over.remove(member);
            let all = r.bg_lists.entry(member.to_string()).or_default();
            // What ended in this turn or the one before: if it was to wake its agent, it has.
            all.retain_mut(|w| {
                w.on.retain(|t| running.contains(t));
                w.due = if w.due == 1 { 2 } else { 0 };
                !w.on.is_empty() || w.due > 0
            });
            if let Some(id) = list {
                let mut w = all.iter().position(|w| w.list == id).map_or(Waits { list: id, ..Default::default() }, |i| all.remove(i));
                // (Through just before the turn was: it may still wake it.)
                if new.iter().any(|t| !running.contains(t)) {
                    w.due = 2;
                }
                w.on.extend(new.into_iter().filter(|t| running.contains(t)));
                if left && (!w.on.is_empty() || w.due > 0) {
                    all.push(w);
                }
            }
        });
        self.bg_marks(panel, member);
    }

    /// What an agent has running in the background changed.
    pub(super) fn bg_moved(self: &Arc<Self>, panel: &str, member: &str, new: Vec<String>, ended: &[BgTask]) {
        self.rt(panel, |r| {
            r.bg_new.entry(member.to_string()).or_default().extend(new);
            for t in ended {
                let mut of = None;
                for w in r.bg_lists.get_mut(member).into_iter().flatten() {
                    if w.on.remove(&t.id) {
                        w.due = 1;
                        of = Some(w.list.clone());
                    }
                }
                // One of the turn in progress is looked at when that ends.
                if of.is_some() || !r.bg_new.get(member).is_some_and(|n| n.contains(&t.id)) {
                    let over = r.bg_over.entry(member.to_string()).or_default();
                    over.1 |= of.is_none();
                    over.0 = of.or(over.0.take());
                }
            }
        });
        // Its agent is woken in a moment: till then the list isn't said to have stopped.
        if self.with_ws(panel, |ws| ws.members.iter().any(|m| m.id == member && m.status == MemberStatus::Idle)) {
            let (hub, panel, member) = (self.clone(), panel.to_string(), member.to_string());
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_secs(10)).await;
                hub.bg_marks(&panel, &member);
            });
        } else {
            self.bg_marks(panel, member);
        }
    }

    /// What an agent left running went with its process: no list waits for it.
    pub(super) fn bg_gone(&self, panel: &str, member: &str) {
        self.rt(panel, |r| {
            r.bg_lists.remove(member);
            r.bg_new.remove(member);
            r.bg_over.remove(member);
        });
        self.bg_marks(panel, member);
    }

    /// An agent is at work by itself: something it left running came in. It goes on with the list
    /// that waited for that, not a new one; with none, when it was something else.
    pub(super) fn list_woken(&self, panel: &str, member: &str) {
        let id = self.rt(panel, |r| {
            let (of, other) = r.bg_over.remove(member).unwrap_or_default();
            let all = r.bg_lists.get_mut(member)?;
            let id = of.or_else(|| all.iter().rev().find(|w| w.due > 0 && !other).map(|w| w.list.clone()));
            all.retain_mut(|w| {
                w.due = 0;
                !w.on.is_empty()
            });
            id
        });
        if let Some(id) = id.filter(|id| self.left_of(panel, id)) {
            self.rt(panel, |r| {
                r.turn_todo.insert(member.to_string(), id.clone());
                r.turn_list.insert(member.to_string(), id.clone());
            });
            self.list_going(panel, member, Some(&id));
        }
        self.bg_marks(panel, member);
    }

    /// Says on each list of an agent whether it waits for what runs in the background.
    fn bg_marks(&self, panel: &str, member: &str) {
        let on: HashSet<String> = self.rt(panel, |r| r.bg_lists.get(member).into_iter().flatten().filter(|w| !w.on.is_empty()).map(|w| w.list.clone()).collect());
        let other: Vec<String> = self.with_ws(panel, |ws| ws.messages.iter().filter(|m| m.from == member && m.bg_on != on.contains(&m.id)).map(|m| m.id.clone()).collect());
        for x in other {
            self.update_msg(panel, &x, |m| m.bg_on = on.contains(&x));
        }
    }

    /// Woken to go on with a list, it sent one for something else: that is a list of its own, and
    /// the one it had stays as it was.
    fn list_anew(&self, panel: &str, member: &str, title: &str, todos: &[TodoStep]) {
        let Some(id) = self.rt(panel, |r| r.turn_list.get(member).cloned().filter(|id| r.turn_todo.get(member) == Some(id))) else { return };
        let same = self.with_ws(panel, |ws| match ws.message_mut(&id).map(|m| &m.body) {
            Some(Body::Todo { title: was, todos: had, .. }) => title.is_empty() || title == was || todos.is_empty() || todos.iter().any(|t| had.iter().any(|h| h.id == t.id && t.id != 0 || h.text == t.text)),
            _ => true,
        });
        if !same {
            self.rt(panel, |r| {
                r.turn_todo.remove(member);
                r.turn_list.remove(member);
            });
            self.list_going(panel, member, None);
        }
    }

    /// Whether anything of a list is not done yet.
    fn left_of(&self, panel: &str, id: &str) -> bool {
        self.with_ws(panel, |ws| ws.message_mut(id).is_some_and(|m| matches!(&m.body, Body::Todo { todos, .. } if todos.iter().any(|t| t.state != "done"))))
    }

    /// Which of an agent's earlier lists it is at now, if any.
    pub(super) fn list_going(&self, panel: &str, member: &str, id: Option<&str>) {
        let other: Vec<String> = self.with_ws(panel, |ws| ws.messages.iter().filter(|m| m.from == member && m.going != (id == Some(m.id.as_str()))).map(|m| m.id.clone()).collect());
        for x in other {
            self.update_msg(panel, &x, |m| m.going = id == Some(x.as_str()));
        }
    }

    /// The `todo_update` MCP tool: any agent's to-do list, whatever its own tools are.
    pub fn todo_list_tool(&self, panel: &str, member: &str, args: &Value) -> Result<String, String> {
        let none = vec![];
        let said = self.split_said(panel, member, args)?;
        let steps = args["steps"].as_array().or(said.is_some().then_some(&none)).ok_or("Give `steps`: a list of {text, state}.")?;
        let todos: Vec<_> = steps
            .iter()
            .map(|s| TodoStep { id: s["id"].as_u64().unwrap_or(0) as u32, ..TodoStep::new(s["text"].as_str().unwrap_or("").trim(), s["state"].as_str().unwrap_or("")) })
            .collect();
        let title = args["title"].as_str().unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ");
        self.list_anew(panel, member, &title, &todos);
        if todos.iter().all(|t| t.text.is_empty()) {
            let Some(split) = said else { return Err("The list is empty.".into()) };
            gate::decided(panel, member);
            self.put_todo(panel, member, &title, vec![], Some(split));
            return Ok("Decided, and shown to the human.".into());
        }
        // One already named this turn stays so; an agent started before titles were asked for is told here.
        let id = self.rt(panel, |r| r.turn_todo.get(member).cloned()).unwrap_or_default();
        let named = self.with_ws(panel, |ws| matches!(ws.message_mut(&id).map(|m| &m.body), Some(Body::Todo { title, .. }) if !title.is_empty()));
        if title.is_empty() && !named {
            return Err("Not shown: give the list a `title`, a few words in the human's language on what all of it is for. The human finds the work by it later. Send the whole list again with it.".into());
        }
        let split = self.split_for(panel, member, &title, said)?;
        let ticked: Vec<String> = todos.iter().filter(|t| t.state == "done").map(|t| t.text.clone()).collect();
        self.put_todo(panel, member, &title, todos, split);
        let id = self.rt(panel, |r| r.turn_todo.get(member).cloned()).unwrap_or_default();
        // Which matter (matters.rs) this is of, before the reply's end tells it.
        let topic = super::about::topic(args["topic"].as_str().unwrap_or(""));
        if !topic.is_empty() {
            self.update_msg(panel, &id, |m| m.about = Some(crate::workspace::About { topic, ..Default::default() }));
        }
        let now = self.with_ws(panel, |ws| match ws.message_mut(&id).map(|m| &m.body) {
            Some(Body::Todo { todos, .. }) => todos.clone(),
            _ => vec![],
        });
        let done = now.iter().filter(|t| t.state == "done").count();
        let ids: Vec<String> = now.iter().map(|t| t.id.to_string()).collect();
        let mut said = format!("To-do list shown: {done} / {} done (ids {}).", now.len(), ids.join(", "));
        for t in now.iter().filter(|t| t.redo == "again" && ticked.contains(&t.text)) {
            said += &format!(" \"{}\" is not ticked: the human said it is wrong (👎) and you have run nothing to check it since. Run something that shows whether it holds, then tick it.", t.text);
        }
        said += &self.split_again(panel, member, &id, &now);
        Ok(said)
    }

    /// Whether the agent ran anything (not only its list) since then, that has come back.
    fn ran(&self, panel: &str, member: &str, since: u64) -> bool {
        self.with_ws(panel, |ws| ws.messages.iter().rev().take_while(|m| m.ts >= since).any(|m| m.from == member && matches!(&m.body, Body::Tool { name, ended: Some(_), .. } if !keeps_list(name) && !name.ends_with("lesson_write"))))
    }

    /// Changes the steps of an agent's lists that `f` says it changed.
    fn each_step(&self, panel: &str, member: &str, f: impl Fn(&mut TodoStep) -> bool) {
        // `f` may look at the chat itself: not while it is held here.
        let lists: Vec<(String, Vec<TodoStep>)> = self.with_ws(panel, |ws| {
            ws.messages.iter().filter(|m| m.from == member).filter_map(|m| match &m.body {
                Body::Todo { todos, .. } => Some((m.id.clone(), todos.clone())),
                _ => None,
            }).collect()
        });
        for (id, mut now) in lists {
            if now.iter_mut().map(&f).fold(false, |a, b| a | b) {
                self.update_msg(panel, &id, |m| if let Body::Todo { todos, .. } = &mut m.body {
                    *todos = now;
                });
            }
        }
    }

    /// A turn begins: what the human sent the agent back to is what it is on now.
    pub(super) fn steps_begin(&self, panel: &str, member: &str) {
        gate::open(panel, member);
        self.split_begin(panel, member);
        let now = now_ms();
        self.each_step(panel, member, |s| {
            let asked = s.redo == "asked";
            if asked {
                (s.redo, s.redo_at) = ("again".into(), now);
            }
            asked
        });
    }

    /// However a turn ended, nothing of its list goes on.
    pub(super) fn steps_over(&self, panel: &str, member: &str) {
        gate::open(panel, member);
        self.split_over(panel, member);
        let now = now_ms();
        let ran = |since| self.ran(panel, member, since);
        self.each_step(panel, member, |s| {
            let was = s.clone();
            s.stopped(now);
            if s.redo == "again" {
                (s.redo, s.state) = if ran(s.redo_at) { ("checked".into(), "done".into()) } else { ("unchecked".into(), "todo".into()) };
            }
            *s != was
        });
    }

    /// The human stopped the agent: it isn't sent back to anything.
    pub(super) fn steps_dropped(&self, panel: &str, member: &str) {
        self.each_step(panel, member, |s| {
            let was = s.open_redo();
            if was {
                (s.redo, s.state) = ("unchecked".into(), "todo".into());
            }
            was
        });
    }

    /// The human's 👎 on a step: kept among the mistakes, and its agent goes back to it, before
    /// its next tool call if it is still in that turn, else woken by a message.
    pub async fn step_wrong(self: &Arc<Self>, panel: &str, msg: &str, step: u32, cwd: String) -> Result<(), String> {
        let found = self.with_ws(panel, |ws| {
            let m: &Message = ws.messages.iter().find(|m| m.id == msg)?;
            let Body::Todo { todos, .. } = &m.body else { return None };
            let s = todos.iter().find(|s| s.id == step && step != 0)?;
            let who = ws.members.iter().find(|x| x.id == m.from)?;
            Some((m.from.clone(), m.seq, s.clone(), who.kind, who.status != MemberStatus::Idle))
        });
        let (member, seq, s, kind, busy) = found.ok_or_else(|| tr!("rate.err.gone"))?;
        if s.open_redo() {
            return Ok(());
        }
        let event = self.remember(panel, &member, "thumbs_down", &s.text, "", vec![seq]);
        let here = busy && self.rt(panel, |r| r.turn_todo.get(&member).map(String::as_str) == Some(msg));
        let held = here && matches!(kind, AgentKind::Claude | AgentKind::Codex);
        self.update_msg(panel, msg, |m| {
            if let Body::Todo { todos, .. } = &mut m.body {
                if let Some(s) = todos.iter_mut().find(|s| s.id == step) {
                    s.stopped(now_ms());
                    (s.redo, s.state) = ("bad".into(), "todo".into());
                }
            }
        });
        if held {
            gate::shut(panel, &member, 0, &back_to(&s.text, event.as_deref()));
            return Ok(());
        }
        self.step_wake(panel, &member, cwd).await
    }

    /// Steps said wrong that its agent hasn't been sent back to: it is, by a message of the human's.
    pub(super) async fn step_wake(self: &Arc<Self>, panel: &str, member: &str, cwd: String) -> Result<(), String> {
        let bad: Vec<(u64, String)> = self.with_ws(panel, |ws| {
            ws.messages.iter().filter(|m| m.from == member).filter_map(|m| match &m.body {
                Body::Todo { todos, .. } => Some(todos.iter().filter(|s| s.redo == "bad").map(|s| (m.seq, s.text.clone())).collect::<Vec<_>>()),
                _ => None,
            }).flatten().collect()
        });
        if bad.is_empty() {
            return Ok(());
        }
        self.each_step(panel, member, |s| {
            let bad = s.redo == "bad";
            if bad {
                s.redo = "asked".into();
            }
            bad
        });
        let alias = self.alias_of(panel, member).unwrap_or_default();
        let names = bad.iter().map(|b| tr!("todo.quoted", text = b.1)).collect::<Vec<_>>().join(&tr!("todo.and"));
        let text = format!("@{alias} {}", tr!("todo.wrongText", steps = names));
        self.send(panel, text, cwd, None, None, None, vec![], vec![], vec!["recheck".into()], None, vec![], vec![], &[]).await
    }
}

/// What the agent is told in place of its next tool's answer.
fn back_to(step: &str, event: Option<&str>) -> String {
    format!(
        "Not run: the human pressed 👎 on the step \"{step}\" of your to-do list: it isn't right, or isn't done. First send the whole list with `todo_update`, \
that step as doing. Then {}{} After that go on with the rest.",
        RECHECK,
        event.map(|e| format!(" (`event`: E-{e})")).unwrap_or_default() + "."
    )
}

/// How a step the human said is wrong is checked: said after either way of telling the agent.
pub(super) const RECHECK: &str = "check it again for real, before anything else: run something that shows whether it holds (reading over what you said before is no \
check; it can't be ticked until you have run something), and put right what is wrong. Say in your reply, in a line or two, what you found, also when it did hold. \
If you were wrong, keep what to do another time with `lesson_write`";

pub(super) fn recheck_brief() -> &'static str {
    static SAID: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    SAID.get_or_init(|| format!("\n(the human pressed 👎 on that step of your to-do list: {RECHECK}; the 👎 is kept as an event, `knowledge_search` kind `event` finds it)"))
}

/// The tool's own words.
pub fn tool() -> Value {
    json!([{
        "name": "todo_update",
        "description": "Show your to-do list for the work you are doing now, in your reply in the chat. Send the whole list each \
time: when you plan the steps, and again as each one starts or ends. state: todo, doing or done. While you work on a list, a tool call more than two minutes \
after its last update is held back until you send it again. The human sees what you ran under the step that was doing, and may press 👎 on a step: you are told then.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "title": { "type": "string", "description": "What the whole list is for, in a few words, in the human's language: they find the work by it later. Keep it the same while it is the same work" },
                "topic": { "type": "string", "description": "The topic your reply will end with, at most 20 characters: the same words as before while the subject is the same. The human's Tasks page puts this list with the rest of that work by it" },
                "steps": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "text": { "type": "string", "description": "The step, a few words" },
                            "state": { "type": "string", "enum": ["todo", "doing", "done"] },
                            "id": { "type": "integer", "description": "The step's id as answered; give it when you reword a step or move it" }
                        },
                        "required": ["text", "state"]
                    }
                },
                "split": {
                    "type": "object",
                    "description": "For this chat's master only (Recursion tells you when you are it): whether other agents help with this work. Give it with the first list of each new thing the human asks, and again if you change your mind. With it `steps` may be left out, if the work needs no list",
                    "properties": {
                        "how": { "type": "string", "enum": ["share", "own"], "description": "share: others do or check some of it. own: you do all of it yourself" },
                        "why": { "type": "string", "description": "One short line for the human, in their language: who does what, or what splitting it up wouldn't gain" }
                    },
                    "required": ["how", "why"]
                }
            },
            "required": ["title"]
        }
    }])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(all: &[(&str, &str)]) -> Vec<TodoStep> {
        all.iter().map(|(t, s)| TodoStep::new(t, s)).collect()
    }
    fn ids(l: &[TodoStep]) -> Vec<u32> {
        l.iter().map(|s| s.id).collect()
    }

    #[test]
    fn steps_stay_who_they_are() {
        let never = |_| false;
        let a = merge(&[], list(&[("讀程式", "doing"), ("修好捲軸", "todo"), ("跑測試", "todo")]), 1_000, never);
        assert_eq!((ids(&a), &a[0].spans), (vec![1, 2, 3], &vec![(1_000, 0)]));
        // Reworded in place, one moved, one new.
        let b = merge(&a, list(&[("讀程式", "done"), ("修好右邊的捲軸", "doing"), ("推上 GitHub", "todo"), ("跑測試", "todo")]), 5_000, never);
        assert_eq!(ids(&b), [1, 2, 4, 3]);
        assert_eq!((&b[0].spans, &b[1].spans), (&vec![(1_000, 5_000)], &vec![(5_000, 0)]));
        // Both at once, told by its id.
        let mut c = list(&[("驗證", "todo"), ("讀程式", "done")]);
        c[0].id = 3;
        assert_eq!(ids(&merge(&b, c, 6_000, never)), [3, 1]);
        // Another list altogether: none of its steps take an old one's time.
        let d = merge(&a, list(&[("write docs", "doing")]), 7_000, never);
        assert_eq!((d[0].id, d[0].spans.len()), (4, 1));
    }

    #[test]
    fn one_said_wrong_is_ticked_again_only_after_something_ran() {
        let mut a = merge(&[], list(&[("修好", "done"), ("跑測試", "done"), ("推", "doing")]), 1_000, |_| true);
        a[1].redo = "bad".into();
        // Left out, or ticked at once: it stays, and is what the agent is on.
        let b = merge(&a, list(&[("修好", "done"), ("推", "todo")]), 2_000, |_| true);
        assert_eq!((b[1].text.as_str(), b[1].state.as_str(), b[1].redo.as_str(), b[1].redo_at), ("跑測試", "doing", "again", 2_000));
        let c = merge(&b, list(&[("修好", "done"), ("跑測試", "done"), ("推", "todo")]), 3_000, |_| false);
        assert_eq!((c[1].state.as_str(), c[1].redo.as_str()), ("doing", "again"));
        let d = merge(&c, list(&[("修好", "done"), ("跑測試", "done"), ("推", "doing")]), 4_000, |since| since == 2_000);
        assert_eq!((d[1].state.as_str(), d[1].redo.as_str(), &d[1].spans), ("done", "checked", &vec![(2_000, 4_000)]));
    }

    #[tokio::test]
    async fn a_thumbs_down_holds_its_agent_until_it_looked_again() {
        let hub = Hub::new();
        let panel = crate::model::new_id();
        let who: crate::workspace::Member = serde_json::from_value(json!({ "id": "a", "kind": "claude", "alias": "claude", "status": "thinking" })).unwrap();
        hub.with_ws(&panel, |ws| ws.members.push(who));
        let shut = || std::fs::read(gate::file(&panel, "a")).ok().map(|b| serde_json::from_slice::<Value>(&b).unwrap());
        let steps = |hub: &Hub| hub.with_ws(&panel, |ws| ws.messages.iter().find_map(|m| match &m.body { Body::Todo { todos, .. } => Some((m.id.clone(), todos.clone())), _ => None })).unwrap();
        let send = |all: &[(&str, &str)]| hub.todo_list_tool(&panel, "a", &json!({ "title": "修捲軸", "steps": all.iter().map(|(t, s)| json!({ "text": t, "state": s })).collect::<Vec<_>>() })).unwrap();
        // Without a name it isn't taken; once it has one, that stays.
        let one = |title: &str| json!({ "title": title, "steps": [{ "text": "跑測試", "state": "doing" }] });
        assert!(hub.todo_list_tool(&panel, "a", &one(" ")).unwrap_err().contains("`title`"));
        assert!(shut().is_none(), "with no list nothing is held back");
        assert_eq!(send(&[("跑測試", "done"), ("推", "doing")]), "To-do list shown: 1 / 2 done (ids 1, 2).");
        assert!(shut().unwrap()["after"].as_u64().unwrap() > now_ms() + 100_000);
        let (id, _) = steps(&hub);
        let title = |hub: &Hub| hub.with_ws(&panel, |ws| ws.messages.iter().find_map(|m| if let Body::Todo { title, .. } = &m.body { Some(title.clone()) } else { None })).unwrap();
        assert!(hub.todo_list_tool(&panel, "a", &json!({ "steps": [{ "text": "跑測試", "state": "done" }, { "text": "推", "state": "doing" }] })).is_ok());
        assert_eq!(title(&hub), "修捲軸");
        hub.step_wrong(&panel, &id, 1, "/tmp".into()).await.unwrap();
        assert_eq!((steps(&hub).1[0].redo.as_str(), steps(&hub).1[0].state.as_str()), ("bad", "todo"));
        let g = shut().unwrap();
        assert!(g["after"] == 0 && g["why"].as_str().unwrap().contains("跑測試"));
        // Its word alone doesn't tick it.
        assert!(send(&[("跑測試", "done"), ("推", "todo")]).contains("is not ticked"));
        assert!(send(&[("跑測試", "done"), ("推", "todo")]).contains("is not ticked"));
        assert_eq!(shut().unwrap()["after"], 0, "sent as the human pressed it: still to be told");
        std::fs::write(gate::file(&panel, "a"), r#"{"after":0,"why":"","told":true}"#).unwrap();
        send(&[("跑測試", "doing"), ("推", "todo")]);
        assert!(shut().unwrap()["after"].as_u64().unwrap() > now_ms(), "told: it may go on");
        let ran: Body = serde_json::from_value(json!({ "kind": "tool", "tool_use_id": "t", "name": "Bash", "summary": "cargo test", "result": "ok", "ended": now_ms() })).unwrap();
        hub.push_msg(&panel, msg("a", ran, false));
        assert_eq!(send(&[("跑測試", "done"), ("推", "doing")]), "To-do list shown: 1 / 2 done (ids 1, 2).");
        assert_eq!(steps(&hub).1[0].redo, "checked");
        // The turn over: no time runs on, nothing is held back.
        hub.finish_turn(&panel, "a", None);
        assert!(steps(&hub).1.iter().all(|s| s.spans.iter().all(|x| x.1 > 0)) && shut().is_none());
        // Said wrong once it has gone quiet: it is woken by a message, and one it doesn't check says so.
        hub.with_ws(&panel, |ws| ws.members[0].muted = true);
        hub.update_member(&panel, "a", |m| m.status = MemberStatus::Idle);
        let _ = hub.step_wrong(&panel, &id, 2, "/tmp".into()).await;
        assert_eq!(steps(&hub).1[1].redo, "asked");
        assert!(hub.with_ws(&panel, |ws| ws.messages.iter().any(|m| m.from == "you" && m.asks == ["recheck"] && matches!(&m.body, Body::Text { text } if text.contains("推")))));
        // What it ran before is no check.
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        hub.steps_begin(&panel, "a");
        assert_eq!(steps(&hub).1[1].redo, "again");
        hub.steps_over(&panel, "a");
        assert_eq!((steps(&hub).1[1].redo.as_str(), steps(&hub).1[1].state.as_str()), ("unchecked", "todo"));
    }
}
