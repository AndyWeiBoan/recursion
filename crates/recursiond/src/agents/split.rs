//! A chat's master decides whether others help with what the human asked, before it is deep in it:
//! never whom to ask, only that it was thought of, in a line the human sees. It looks around freely
//! for `FREE`; then, and before its first edit (gate.rs) or list, it is held back until it said so.
//! Asking another agent says it too. Nothing of it is kept but what it said, on its list.

use super::Hub;
use crate::gate;
use crate::i18n::tr;
use crate::workspace::{now_ms, Body, InquiryState, Split, TodoStep, Workspace};
use serde_json::Value;

/// How long a master may work on something new without having decided.
const FREE: u64 = 60_000;
/// By how many steps a list has to grow for its master to be asked to think again.
const GREW: usize = 3;

/// Whom an agent asked since message `from`, by name, each once.
fn asked(ws: &Workspace, who: &str, from: u64) -> Vec<String> {
    let names = ws.names();
    let mut out: Vec<String> = vec![];
    for m in ws.messages.iter().filter(|m| m.seq > from && m.from == who) {
        if let Body::Inquiry { whom, state, .. } = &m.body {
            let name = names.get(whom).cloned().unwrap_or_default();
            if *state != InquiryState::Cancelled && !out.contains(&name) {
                out.push(name);
            }
        }
    }
    out
}

/// What it decided for the list it hasn't finished, and that list's title: holds on once it goes on
/// with that same list, whatever the human said in between.
fn going_on(ws: &Workspace, who: &str) -> Option<(String, Split)> {
    let (title, split, todos) = ws.messages.iter().rev().filter(|m| m.from == who).find_map(|m| match &m.body {
        // (Not a plan of its CLI's own, which says nothing of it.)
        Body::Todo { title, split: Some(split), todos } => Some((title, split, todos)),
        _ => None,
    })?;
    todos.iter().any(|t| t.state != "done").then(|| (title.clone(), split.clone()))
}

fn shared(who: &[String], from: u64) -> Split {
    let who = who.iter().map(|w| format!("@{w}")).collect::<Vec<_>>().join(&tr!("todo.and"));
    Split { how: "share".into(), why: tr!("master.split.asked", who = who), from, ..Default::default() }
}

impl Hub {
    /// Whom a master could ask now. Empty: there is nothing to decide.
    fn could_help(&self, panel: &str, member: &str) -> Vec<String> {
        let others: Vec<_> = self.with_ws(panel, |ws| ws.members.iter().filter(|m| m.id != member && !m.muted && m.temp_run.is_none()).cloned().collect());
        let limited = self.rt(panel, |r| r.limited.clone());
        others.into_iter().filter(|m| !limited.contains(&m.id) && !self.accounts.check_expired(&self.accounts.resolve(m.kind, m.account.as_deref())).0).map(|m| format!("@{}", m.alias)).collect()
    }

    /// The human's message a member's turn answers: its number.
    fn answers(&self, panel: &str, member: &str) -> Option<u64> {
        self.rt(panel, |r| r.turn_start.get(member).and_then(|t| t.1))
    }

    /// If this turn is a master's on what the human said, with someone to ask: that message's number,
    /// and what it is told until it has decided. (Woken by an answer it goes on with what it was at.)
    fn to_decide(&self, panel: &str, member: &str) -> Option<(u64, String)> {
        if self.master_of(panel).as_deref() != Some(member) || self.rt(panel, |r| r.bg.contains(member)) {
            return None;
        }
        let from = self.answers(panel, member)?;
        let who = self.could_help(panel, member);
        // Whether what the human said is about the list it had only it can tell.
        let on = self.with_ws(panel, |ws| going_on(ws, member)).filter(|x| !x.0.is_empty()).map_or(String::new(), |(title, _)| {
            format!(" If this is still the work of your list \"{title}\", sending that list again with the same title is enough: what you decided then holds.")
        });
        (!who.is_empty()).then(|| (from, format!(
            "Not done yet: you are this chat's master and haven't said whether others should help with this ({}). Decide it now, whichever way: are there \
parts that don't depend on each other, or a conclusion someone should check without knowing yours? Then either ask them (`ask_agent`: that says it), or send `todo_update` with \
`split`: {{\"how\": \"share\" or \"own\", \"why\": one short line for the human in their language}} (`steps` may be left out if you keep no list). Then go on with what you were doing; the human sees what you decided, so your reply needn't tell of this.{on}",
            who.join(", ")
        )))
    }

    /// A turn begins.
    pub(super) fn split_begin(&self, panel: &str, member: &str) {
        gate::decided(panel, member);
        let Some((from, why)) = self.to_decide(panel, member) else { return };
        // (Handed the same message again, after a restart say, it may have.)
        let said = |ws: &Workspace| ws.messages.iter().any(|m| m.from == member && matches!(&m.body, Body::Todo { split: Some(s), .. } if s.from == from));
        if self.with_ws(panel, |ws| !said(ws) && asked(ws, member, from).is_empty()) {
            gate::undecided(panel, member, now_ms() + FREE, &why);
        }
    }

    /// However a turn ended. One that went on without ever having decided: the human hears of it.
    pub(super) fn split_over(&self, panel: &str, member: &str) {
        if gate::decided(panel, member) && !self.rt(panel, |r| r.stopped.contains(member)) {
            let alias = self.alias_of(panel, member).unwrap_or_default();
            self.system(panel, "system", tr!("master.split.none", alias = alias), false);
        }
    }

    /// What the list of this turn says was decided, and how long it is.
    fn split_here(&self, panel: &str, list: &str) -> Option<(Option<Split>, usize)> {
        self.with_ws(panel, |ws| match &ws.message_mut(list)?.body {
            Body::Todo { split, todos, .. } => Some((split.clone(), todos.len())),
            _ => None,
        })
    }

    fn set_split(&self, panel: &str, list: &str, new: Split) {
        self.update_msg(panel, list, |m| if let Body::Todo { split, .. } = &mut m.body {
            *split = Some(new);
        });
    }

    /// It asked another agent: it decided to share.
    pub(super) fn split_asked(&self, panel: &str, member: &str, alias: &str) {
        gate::decided(panel, member);
        let Some(id) = self.rt(panel, |r| r.turn_todo.get(member).cloned()) else { return };
        let Some((was, of)) = self.split_here(panel, &id).filter(|(s, _)| s.as_ref().is_none_or(|s| s.how != "share")) else { return };
        let was = was.unwrap_or_else(|| Split { from: self.answers(panel, member).unwrap_or(0), of, ..Default::default() });
        let new = shared(&[alias.to_string()], was.from);
        self.set_split(panel, &id, Split { how: new.how, why: new.why, ..was });
    }

    /// What `todo_update` was given as `split`, if it is a master's to say.
    pub(super) fn split_said(&self, panel: &str, member: &str, args: &Value) -> Result<Option<Split>, String> {
        if args["split"].is_null() || self.master_of(panel).as_deref() != Some(member) {
            return Ok(None);
        }
        let how = args["split"]["how"].as_str().unwrap_or("");
        let why = args["split"]["why"].as_str().unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ");
        if !["share", "own"].contains(&how) || why.is_empty() {
            return Err("Not shown: give `split` both `how` (\"share\" or \"own\") and `why`, one short line for the human in their language.".into());
        }
        let new = Split { how: how.into(), why: why.chars().take(200).collect(), from: self.answers(panel, member).unwrap_or(0), ..Default::default() };
        // Said again for the same list, it isn't asked once more what it was asked before.
        let on = self.rt(panel, |r| r.turn_todo.get(member).cloned()).unwrap_or_default();
        Ok(Some(match self.split_here(panel, &on).and_then(|x| x.0) {
            Some(was) => Split { how: new.how, why: new.why, ..was },
            None => new,
        }))
    }

    /// What a list is sent with: what it says now (`said`), or what was decided before. Err: that is
    /// still to be said.
    pub(super) fn split_for(&self, panel: &str, member: &str, title: &str, said: Option<Split>) -> Result<Option<Split>, String> {
        let on = self.rt(panel, |r| r.turn_todo.get(member).cloned());
        let need = self.to_decide(panel, member);
        let split = said.or_else(|| self.split_here(panel, on.as_deref()?)?.0).or_else(|| {
            // The same list in a new turn. (By its title: it is asked to keep that.)
            self.with_ws(panel, |ws| going_on(ws, member)).filter(|(t, _)| !title.is_empty() && t == title).map(|x| x.1)
        }).or_else(|| {
            let from = need.as_ref()?.0;
            let who = self.with_ws(panel, |ws| asked(ws, member, from));
            (!who.is_empty()).then(|| shared(&who, from))
        });
        if let (None, Some((_, why))) = (&split, &need) {
            // (A card there is already says nothing: its CLI's own plan makes one too.)
            return if gate::turned_back(panel, member, why, now_ms()) { Err(why.clone()) } else { Ok(None) };
        }
        gate::decided(panel, member);
        Ok(split)
    }

    /// What a master is asked to think of again as its list stands now, each once a list: it only
    /// hears it, nothing is held back.
    pub(super) fn split_again(&self, panel: &str, member: &str, list: &str, now: &[TodoStep]) -> String {
        if self.master_of(panel).as_deref() != Some(member) || self.could_help(panel, member).is_empty() {
            return String::new();
        }
        let Some((Some(was), _)) = self.split_here(panel, list) else { return String::new() };
        let (mut new, mut say) = (was.clone(), String::new());
        if new.of == 0 {
            new.of = now.len();
        }
        let through = now.iter().all(|t| t.state == "done");
        if !new.grew && !through && now.len() >= new.of + GREW {
            new.grew = true;
            say += &format!(" The list has grown by {} steps since you decided on sharing the work: could another agent do some of it now? If you change your mind, ask them, or send `split` again.", now.len() - new.of);
        }
        if !new.closing && through && self.with_ws(panel, |ws| asked(ws, member, new.from)).is_empty() && self.changed_since(panel, member, new.from) {
            new.closing = true;
            say += " Files were changed and nobody else has looked at them. If it matters that they are right, have another agent check before you answer the human (`ask_agent`): \
give it the question and where the files are, not your own conclusion. If it isn't worth that, just finish.";
        }
        if new != was {
            self.set_split(panel, list, new);
        }
        say
    }

    /// Whether the agent changed files since message `from`: in turns that are over, or in this one
    /// (by its edit tools; what its commands changed isn't known before the turn ends).
    fn changed_since(&self, panel: &str, member: &str, from: u64) -> bool {
        self.with_ws(panel, |ws| ws.messages.iter().any(|m| m.seq > from && m.from == member && matches!(m.body, Body::Changes { .. })))
            || self.rt(panel, |r| r.edits.get(member).cloned()).is_some_and(|all| all.iter().any(|(p, was)| crate::changes::read(std::path::Path::new(p)) != *was))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::msg;
    use crate::agents::parallel::tests::Chat;
    use serde_json::json;

    async fn led(names: &[&str]) -> Chat {
        let c = Chat::new(names);
        c.hub.set_master(&c.p, Some("a")).unwrap();
        c
    }
    fn file(c: &Chat) -> std::path::PathBuf {
        gate::file(&c.p, "a").with_extension("undecided")
    }
    /// The one before was long enough ago to be another go.
    fn later(c: &Chat) {
        let mut open: Value = serde_json::from_slice(&std::fs::read(file(c)).unwrap()).unwrap();
        open["at"] = 1.into();
        std::fs::write(file(c), open.to_string()).unwrap();
    }
    fn send(c: &Chat, title: &str, steps: &[&str], split: Value) -> Result<String, String> {
        let steps: Vec<Value> = steps.iter().map(|s| s.strip_prefix('+').map_or_else(|| json!({ "text": s, "state": "todo" }), |s| json!({ "text": s, "state": "done" }))).collect();
        c.hub.todo_list_tool(&c.p, "a", &json!({ "title": title, "steps": steps, "split": split }))
    }
    fn own() -> Value {
        json!({ "how": "own", "why": "只改一處" })
    }
    fn split(c: &Chat) -> Option<Split> {
        c.hub.with_ws(&c.p, |ws| ws.messages.iter().rev().find_map(|m| if let Body::Todo { split, .. } = &m.body { Some(split.clone()) } else { None })).unwrap()
    }
    fn told_so(c: &Chat) -> usize {
        let line = tr!("master.split.none", alias = "a");
        c.hub.with_ws(&c.p, |ws| ws.messages.iter().filter(|m| m.from == "system" && serde_json::to_string(m).unwrap().contains(&line)).count())
    }

    #[tokio::test]
    async fn a_list_says_what_was_decided_and_that_goes_on_with_it() {
        let mut c = led(&["a", "b"]).await;
        c.say(None, "do it").await;
        c.hears("a").await.unwrap();
        let open: Value = serde_json::from_slice(&std::fs::read(file(&c)).unwrap()).unwrap();
        assert!(open["after"].as_u64().unwrap() > now_ms() + 50_000 && open["why"].as_str().unwrap().contains("@b"));
        let no = send(&c, "t", &["1", "2"], Value::Null).unwrap_err();
        assert!(no.contains("ask_agent") && gate::held_back(&no) && gate::held_back(crate::agents::steps::LATE), "{no}");
        assert!(send(&c, "t", &["1", "2"], json!({ "how": "own" })).unwrap_err().contains("`why`"));
        send(&c, "t", &["1", "2"], own()).unwrap();
        assert!(!file(&c).exists() && split(&c).unwrap().how == "own");
        send(&c, "t", &["+1", "2"], Value::Null).unwrap();
        assert_eq!(split(&c).unwrap().why, "只改一處");
        c.answers("a", "half").await;
        assert_eq!(told_so(&c), 0);
        // The human says something in between: it may be something else, so its edits are held back
        // until it goes on with that list; then what it decided holds.
        c.say(None, "go on").await;
        c.hears("a").await.unwrap();
        let open: Value = serde_json::from_slice(&std::fs::read(file(&c)).unwrap()).unwrap();
        assert!(open["why"].as_str().unwrap().contains("your list \"t\""));
        send(&c, "t", &["+1", "2"], Value::Null).unwrap();
        assert!(!file(&c).exists());
        assert_eq!(split(&c).unwrap().why, "只改一處");
        c.answers("a", "half").await;
        // Another list is something else.
        c.say(None, "and that").await;
        c.hears("a").await.unwrap();
        assert!(send(&c, "u", &["1"], Value::Null).is_err() && file(&c).exists());
        send(&c, "u", &["+1"], own()).unwrap();
        c.answers("a", "done").await;
        // That one is through: what comes now is new.
        c.say(None, "next").await;
        c.hears("a").await.unwrap();
        assert!(file(&c).exists());
        c.answers("a", "42").await;
        assert!(!file(&c).exists() && told_so(&c) == 0, "answered within the minute: nothing of it is said");
    }

    #[tokio::test]
    async fn something_new_is_held_back_though_the_list_before_was_left_open() {
        let mut c = led(&["a", "b"]).await;
        c.say(None, "do it").await;
        c.hears("a").await.unwrap();
        send(&c, "t", &["+1", "2"], own()).unwrap();
        c.answers("a", "half").await;
        c.say(None, "leave that, do this").await;
        c.hears("a").await.unwrap();
        let edit = json!({ "tool_name": "Edit", "tool_input": { "file_path": "/p/a" } });
        let ls = json!({ "tool_name": "Bash", "tool_input": { "command": "ls" } });
        assert!(gate::holds_back(&c.p, "a", &edit, now_ms()), "its first edit");
        assert!(!gate::holds_back(&c.p, "a", &ls, now_ms()) && gate::holds_back(&c.p, "a", &ls, now_ms() + FREE + 1));
        // It does go on with it: at once, also with its CLI's own plan shown first.
        c.hub.set_todo(&c.p, "a", "", vec![TodoStep::new("2", "in_progress")]);
        send(&c, "t", &["+1", "2"], Value::Null).unwrap();
        assert!(!gate::holds_back(&c.p, "a", &edit, now_ms()) && !gate::holds_back(&c.p, "a", &ls, now_ms() + FREE + 1));
    }

    #[tokio::test]
    async fn a_plan_of_its_clis_own_is_no_decision() {
        let mut c = led(&["a", "b"]).await;
        c.say(None, "do it").await;
        c.hears("a").await.unwrap();
        c.hub.set_todo(&c.p, "a", "", vec![TodoStep::new("1", "in_progress")]);
        assert!(file(&c).exists() && split(&c).is_none());
        assert!(send(&c, "t", &["1", "2"], Value::Null).is_err());
        send(&c, "t", &["1", "2"], own()).unwrap();
        assert!(!file(&c).exists() && split(&c).unwrap().how == "own");
        // Let go on, it is held back no more in that turn, whatever list it sends.
        c.answers("a", "half").await;
        c.say(None, "next").await;
        c.hears("a").await.unwrap();
        c.hub.set_todo(&c.p, "a", "", vec![TodoStep::new("x", "in_progress")]);
        for _ in 0..2 {
            assert!(send(&c, "u", &["x"], Value::Null).is_err());
            later(&c);
        }
        assert!((0..3).all(|_| send(&c, "u", &["x"], Value::Null).is_ok()));
        c.answers("a", "done").await;
        assert_eq!(told_so(&c), 1);
    }

    #[tokio::test]
    async fn asking_another_is_having_decided_and_an_answer_asks_nothing_again() {
        let mut c = led(&["a", "b"]).await;
        c.say(None, "do it").await;
        c.hears("a").await.unwrap();
        c.hub.master_tool(&c.p, "a", "ask_agent", &json!({ "to": "b", "text": "q" })).await.unwrap();
        assert!(!file(&c).exists());
        send(&c, "t", &["1", "2"], Value::Null).unwrap();
        let s = split(&c).unwrap();
        assert!(s.how == "share" && s.why.contains("@b"), "{s:?}");
        c.answers("a", "asked").await;
        c.hears("b").await.unwrap();
        c.answers("b", "b says").await;
        assert!(c.hears("a").await.unwrap().contains("b says"));
        assert!(!file(&c).exists());
        send(&c, "t", &["+1", "+2"], Value::Null).unwrap();
        c.answers("a", "done").await;
        // By itself at first, then it asked after all.
        c.say(None, "next").await;
        c.hears("a").await.unwrap();
        send(&c, "v", &["1"], own()).unwrap();
        c.hub.master_tool(&c.p, "a", "ask_agent", &json!({ "to": "b", "text": "q" })).await.unwrap();
        assert_eq!(split(&c).unwrap().how, "share");
    }

    #[tokio::test]
    async fn it_is_let_go_on_after_two_and_the_human_hears_of_it() {
        let mut c = led(&["a", "b"]).await;
        c.say(None, "do it").await;
        c.hears("a").await.unwrap();
        for _ in 0..2 {
            assert!(send(&c, "t", &["1"], Value::Null).is_err() && send(&c, "t", &["1"], Value::Null).is_err(), "the same go");
            later(&c);
        }
        send(&c, "t", &["1"], Value::Null).unwrap();
        send(&c, "t", &["+1"], Value::Null).unwrap();
        assert!(split(&c).is_none());
        c.answers("a", "done").await;
        assert_eq!(told_so(&c), 1);
        c.say(None, "next").await;
        c.hears("a").await.unwrap();
        assert!(send(&c, "u", &["1"], Value::Null).is_err(), "asked anew for what is new");
    }

    #[tokio::test]
    async fn with_no_one_to_ask_or_no_master_nothing_is_to_be_decided() {
        let mut c = led(&["a", "b"]).await;
        c.hub.with_ws(&c.p, |ws| ws.members[1].muted = true);
        c.say(None, "do it").await;
        c.hears("a").await.unwrap();
        assert!(!file(&c).exists());
        send(&c, "t", &["+1"], Value::Null).unwrap();
        c.answers("a", "done").await;
        c.hub.with_ws(&c.p, |ws| ws.members[1].muted = false);
        c.say(None, "next").await;
        c.hears("a").await.unwrap();
        assert!(file(&c).exists());
        // No master any more in the middle of it: held back no more, and `split` isn't its to say.
        c.hub.set_master(&c.p, None).unwrap();
        assert!(!file(&c).exists());
        send(&c, "u", &["1"], own()).unwrap();
        assert!(split(&c).is_none());
    }

    #[tokio::test]
    async fn it_may_decide_with_no_list() {
        let mut c = led(&["a", "b"]).await;
        c.say(None, "do it").await;
        c.hears("a").await.unwrap();
        c.hub.todo_list_tool(&c.p, "a", &json!({ "title": "t", "split": own() })).unwrap();
        assert!(!file(&c).exists() && split(&c).unwrap().how == "own");
        assert!(!gate::file(&c.p, "a").exists(), "no list: none to be out of date");
        send(&c, "t", &["1", "2"], Value::Null).unwrap();
        assert_eq!((split(&c).unwrap().why.as_str(), split(&c).unwrap().of), ("只改一處", 2));
        // And the other way round: the list stays.
        c.hub.todo_list_tool(&c.p, "a", &json!({ "title": "t", "split": { "how": "share", "why": "b 測" } })).unwrap();
        let n = c.hub.with_ws(&c.p, |ws| ws.messages.iter().filter_map(|m| if let Body::Todo { todos, .. } = &m.body { Some(todos.len()) } else { None }).collect::<Vec<_>>());
        assert_eq!((n, split(&c).unwrap().why), (vec![2], "b 測".into()));
    }

    #[tokio::test]
    async fn it_is_asked_to_think_again_once_as_the_list_grows_and_once_as_it_is_through() {
        let mut c = led(&["a", "b"]).await;
        c.say(None, "do it").await;
        c.hears("a").await.unwrap();
        send(&c, "t", &["1", "2"], own()).unwrap();
        assert!(!send(&c, "t", &["1", "2", "3", "4"], Value::Null).unwrap().contains("grown"));
        assert!(send(&c, "t", &["1", "2", "3", "4", "5"], Value::Null).unwrap().contains("grown by 3"));
        assert!(!send(&c, "t", &["1", "2", "3", "4", "5", "6"], own()).unwrap().contains("grown"));
        assert!(!send(&c, "t", &["+1", "+2"], Value::Null).unwrap().contains("nobody else"), "it changed nothing");
        c.hub.push_msg(&c.p, msg("a", Body::Changes { changes: "x".into(), changed: vec![] }, false));
        let said = send(&c, "t", &["+1", "+2"], Value::Null).unwrap();
        assert!(said.contains("nobody else") && said.contains("not your own conclusion"), "{said}");
        assert!(!send(&c, "t", &["+1", "+2"], Value::Null).unwrap().contains("nobody else"));
    }

    #[tokio::test]
    async fn being_held_back_is_no_failure_to_learn_from() {
        let c = led(&["a", "b"]).await;
        let ran = |said: &str, bad: bool| drop(c.hub.push_msg(&c.p, msg("a", Body::Tool { tool_use_id: "x".into(), size: None, name: "Write".into(), summary: String::new(), detail: String::new(), result: Some(said.into()), is_error: bad, ended: Some(1), sub: None }, false)));
        assert!(c.hub.slipped(&c.p, "a").is_none());
        ran("PreToolUse:Write hook error: Not done yet: you are this chat's master and haven't said", true);
        ran("ok", false);
        assert!(c.hub.slipped(&c.p, "a").is_none());
        ran("no such folder", true);
        ran("ok", false);
        assert_eq!(c.hub.slipped(&c.p, "a").as_deref(), Some("Write"));
    }
}
