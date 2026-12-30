use super::*;
use crate::agents::parallel::tests::Chat;
use serde_json::{json, Value};

async fn led(names: &[&str]) -> Chat {
    let mut c = Chat::new(names);
    c.hub.set_master(&c.p, Some("a")).unwrap();
    c.say(None, "go").await;
    c.hears("a").await.unwrap();
    c
}

async fn ask(c: &Chat, to: &str) {
    c.hub.master_tool(&c.p, "a", "ask_agent", &json!({ "to": to, "text": "look" })).await.unwrap();
}

/// It is `min` minutes later.
fn look(c: &Chat, min: u64) {
    c.hub.look_for_stuck(&c.p, now_ms() + min * MINUTE);
}

fn tool(c: &Chat, who: &str, result: Option<&str>) -> String {
    let body = json!({ "id": crate::model::new_id(), "seq": 0, "ts": 0, "from": who, "kind": "tool", "tool_use_id": "t", "name": "Bash", "summary": "cargo test", "detail": "", "result": result, "is_error": false });
    let m: Message = serde_json::from_value(body).unwrap();
    c.hub.push_msg(&c.p, msg(who, m.body, false)).id
}

fn cards(c: &Chat) -> Vec<(String, String, String, StopState)> {
    c.hub.with_ws(&c.p, |ws| ws.messages.iter().filter_map(|m| match &m.body {
        Body::MasterStopped { why, left, state, .. } => Some((m.id.clone(), why.clone(), left.clone(), *state)),
        _ => None,
    }).collect())
}

/// Its turn ends with an error and no words.
async fn breaks(c: &Chat, who: &str, why: &str) {
    c.hub.push_msg(&c.p, msg(who, Body::Error { text: why.into() }, false));
    c.hub.finish_turn(&c.p, who, None);
    c.hub.update_member(&c.p, who, |m| m.status = MemberStatus::Idle);
    c.hub.turn_ended(c.p.clone(), who.into(), String::new(), vec![], "/tmp".into()).await;
}

#[tokio::test]
async fn one_that_is_quiet_wakes_the_master_once_and_again_after_twice_as_long() {
    let mut c = led(&["a", "b"]).await;
    ask(&c, "b").await;
    c.hears("b").await.unwrap();
    // The master is still at its own turn: it hears when it is through.
    look(&c, 6);
    c.answers("a", "asked").await;
    look(&c, 4);
    assert!(c.quiet("a").await, "four minutes are no hang");
    look(&c, 6);
    let a = c.hears("a").await.unwrap();
    assert!(a.contains("@b has shown no sign of life for 6 minutes") && a.contains("hasn't used a tool"), "{a}");
    c.answers("a", "[PASS]").await;
    assert!(c.hub.with_ws(&c.p, |ws| !ws.messages.iter().any(|m| matches!(&m.body, Body::System { text } if *text == tr!("agent.passed", alias = "a")))), "nothing to say is not said");
    look(&c, 9);
    assert!(c.quiet("a").await, "it knows");
    look(&c, 11);
    assert!(c.hears("a").await.unwrap().contains("for 11 minutes"));
}

#[tokio::test]
async fn a_command_may_take_longer_and_who_asks_the_human_is_left_alone() {
    let mut c = led(&["a", "b"]).await;
    ask(&c, "b").await;
    c.hears("b").await.unwrap();
    c.answers("a", "asked").await;
    let t = tool(&c, "b", None);
    look(&c, 14);
    assert!(c.quiet("a").await);
    look(&c, 16);
    let a = c.hears("a").await.unwrap();
    assert!(a.contains("Bash cargo test (no result yet)"), "{a}");
    c.answers("a", "ok").await;
    // Its CLI says something: it is alive.
    c.hub.heard.lock().unwrap().insert((c.p.clone(), "b".into()), now_ms() + 30 * MINUTE);
    look(&c, 32);
    assert!(c.quiet("a").await);
    c.hub.update_msg(&c.p, &t, |m| if let Body::Tool { result, .. } = &mut m.body { *result = Some("ok".into()) });
    let ask: Message = serde_json::from_value(json!({ "id": "p", "seq": 0, "ts": 0, "from": "b", "kind": "permission", "request_id": "r", "tool": "Bash", "summary": "rm", "detail": "", "state": "pending" })).unwrap();
    c.hub.push_msg(&c.p, msg("b", ask.body, false));
    look(&c, 60);
    assert!(c.quiet("a").await, "the human is asked: they see it");
}

#[tokio::test]
async fn one_that_fails_leaves_its_last_step_and_its_files_with_the_master() {
    let mut c = led(&["a", "b"]).await;
    ask(&c, "b").await;
    c.hears("b").await.unwrap();
    c.answers("a", "asked").await;
    tool(&c, "b", None);
    c.hub.push_msg(&c.p, msg("b", Body::Changes { changes: "x".into(), changed: vec![crate::changes::Changed { path: "src/cart.rs".into(), add: 1, del: 0, new: false, gone: false }] }, false));
    // And one it was at when it went, not recorded yet.
    let half = std::env::temp_dir().join(format!("half-{}.rs", c.p));
    std::fs::write(&half, "half").unwrap();
    c.hub.rt(&c.p, |r| r.edits.entry("b".into()).or_default().insert(half.to_string_lossy().to_string(), Some("whole".into())));
    c.hub.push_msg(&c.p, msg("b", Body::Error { text: "it crashed".into() }, false));
    c.hub.update_member(&c.p, "b", |m| m.status = MemberStatus::Idle);
    c.hub.member_done(&c.p, "b", "/tmp").await;
    let a = c.hears("a").await.unwrap();
    let _ = std::fs::remove_file(&half);
    assert!(a.contains("did not answer") && a.contains("it crashed") && a.contains("Bash cargo test (no result yet)"), "{a}");
    assert!(a.contains("src/cart.rs") && a.contains("half-"), "{a}");
}

fn plan(c: &Chat, auto: Value, items: Value) {
    let l = serde_json::from_value(json!({ "id": "l", "num": 7, "name": "ship", "by": "a", "created": 1, "items": items, "auto": auto })).unwrap();
    c.hub.with_ws(&c.p, |ws| ws.todo_lists = vec![l]);
}

#[tokio::test]
async fn a_plan_that_waits_for_someone_wakes_the_master_with_why() {
    let mut c = led(&["a", "b"]).await;
    c.answers("a", "on its way").await;
    let auto = |why: &str| json!({ "started": 1, "why": why, "said": [why] });
    let items = json!([{ "id": "t", "num": 1, "by": "a", "created": 1, "text": "open dev", "state": "todo" }]);
    plan(&c, auto("⚙ step 3 waits: @b is 80% full"), items.clone());
    look(&c, 0);
    assert!(c.quiet("a").await, "it may be over in a moment");
    look(&c, 2);
    let a = c.hears("a").await.unwrap();
    assert!(a.contains("Plan #7 \"ship\" can't go on: step 3 waits: @b is 80% full"), "{a}");
    c.answers("a", "[PASS]").await;
    plan(&c, auto("⚙ step 3 waits: @b is 81% full"), items.clone());
    look(&c, 9);
    assert!(c.quiet("a").await, "the same reason, told once");
    // Paused by the human: theirs. Paused by itself: told.
    plan(&c, json!({ "started": 1, "paused": true, "why": "you did", "said": ["other"] }), items.clone());
    look(&c, 10);
    look(&c, 20);
    assert!(c.quiet("a").await);
    plan(&c, json!({ "started": 1, "paused": true, "why": "three times nothing", "said": ["three times nothing"] }), items);
    look(&c, 21);
    look(&c, 23);
    assert!(c.hears("a").await.unwrap().contains("three times nothing"));
}

#[tokio::test]
async fn others_at_work_a_plan_may_wait_longer() {
    let mut c = led(&["a", "b"]).await;
    c.answers("a", "on its way").await;
    plan(&c, json!({ "started": 1, "why": "@b is busy", "said": ["@b is busy"] }), json!([{ "id": "t", "num": 1, "by": "a", "created": 1, "text": "x", "state": "todo" }]));
    c.hub.update_member(&c.p, "b", |m| m.status = MemberStatus::Thinking);
    look(&c, 0);
    look(&c, 4);
    assert!(c.quiet("a").await);
    look(&c, 6);
    assert!(c.hears("a").await.is_some());
}

#[tokio::test]
async fn a_master_that_stops_leaves_the_human_a_card_and_goes_on_when_told() {
    let mut c = led(&["a", "b"]).await;
    c.hub.todo_list_tool(&c.p, "a", &json!({ "title": "t", "split": { "how": "share", "why": "b looks" }, "steps": [{ "text": "x", "state": "done" }, { "text": "y", "state": "doing" }] })).unwrap();
    breaks(&c, "a", "API Error: 500").await;
    // (Its list is unfinished: it is reminded of that first.)
    if let Some(a) = c.hears("a").await { assert!(a.contains("to-do list"), "{a}"); breaks(&c, "a", "API Error: 500").await }
    look(&c, 0);
    look(&c, 0);
    let all = cards(&c);
    assert_eq!(all.len(), 1, "once: {all:?}");
    assert!(all[0].1.contains("500") && all[0].2 == tr!("master.left.steps", n = 1) && all[0].3 == StopState::Open, "{all:?}");
    c.hub.master_again(&c.p, &all[0].0, None).await.unwrap();
    assert_eq!(cards(&c)[0].3, StopState::Again);
    let a = c.hears("a").await.unwrap();
    assert!(a.contains("The human wants you to go on") && a.contains("500"), "{a}");
    assert!(c.hub.master_again(&c.p, &all[0].0, None).await.is_err(), "pressed twice, once");
    look(&c, 0);
    assert_eq!(cards(&c).len(), 1, "it is at it");
    // The same again is news again.
    breaks(&c, "a", "API Error: 500").await;
    look(&c, 0);
    assert_eq!(cards(&c).len(), 2);
    // It goes on without: nothing is asked any more.
    c.say(None, "and now").await;
    c.hears("a").await.unwrap();
    c.answers("a", "all well").await;
    look(&c, 0);
    assert_eq!(cards(&c)[1].3, StopState::Over);
}

#[tokio::test]
async fn another_takes_over_with_what_was_asked() {
    let mut c = led(&["a", "b", "d"]).await;
    ask(&c, "b").await;
    c.hears("b").await.unwrap();
    breaks(&c, "a", "no credit").await;
    look(&c, 0);
    let card = cards(&c).remove(0);
    assert!(card.2.contains("@b"), "{card:?}");
    assert!(c.hub.master_again(&c.p, &card.0, Some("nobody")).await.is_err());
    c.hub.master_again(&c.p, &card.0, Some("d")).await.unwrap();
    assert_eq!((cards(&c)[0].3, c.hub.master_of(&c.p).as_deref()), (StopState::Moved, Some("d")));
    let d = c.hears("d").await.unwrap();
    assert!(d.contains("You are this chat's master now: @a was") && d.contains("Still at what it asked: @b") && d.contains("ask_agent"), "{d}");
    c.answers("d", "waiting for b").await;
    c.answers("b", "it is fine").await;
    assert!(c.hears("d").await.unwrap().contains("it is fine"), "the answer goes to who took over");
    assert!(c.quiet("a").await);
}

#[tokio::test]
async fn it_goes_on_with_what_it_was_at_not_with_what_another_was_asked_since() {
    for to in [None, Some("d")] {
        let mut c = led(&["a", "b", "d"]).await;
        let first = c.hub.with_ws(&c.p, |ws| ws.messages.iter().find(|m| m.from == "you").unwrap().seq);
        breaks(&c, "a", "no credit").await;
        look(&c, 0);
        c.say(Some("b"), "something else").await;
        c.hears("b").await.unwrap();
        look(&c, 0);
        let card = cards(&c).remove(0);
        c.hub.master_again(&c.p, &card.0, to).await.unwrap();
        let heard = c.hears(to.unwrap_or("a")).await.unwrap();
        assert!(heard.contains(&format!("the human asked in #{first}.")) || heard.contains(&format!("what they asked in #{first}.")), "{heard}");
    }
}

/// a → b → d, each stopping in turn: the work is the same all along.
#[tokio::test]
async fn handed_on_twice_it_is_still_the_same_work() {
    for limited in [false, true] {
        let mut c = Chat::new(&["a", "b", "d"]);
        c.hub.set_master(&c.p, Some("a")).unwrap();
        // b was at something of its own before, and has read all there is.
        c.say(Some("b"), "an old thing for b").await;
        c.hears("b").await.unwrap();
        c.answers("b", "done").await;
        c.say(None, "the work").await;
        c.hears("a").await.unwrap();
        let work = c.hub.with_ws(&c.p, |ws| ws.messages.iter().rev().find(|m| m.from == "you").unwrap().seq);
        breaks(&c, "a", "no credit").await;
        look(&c, 0);
        c.say(Some("b"), "and this, b").await;
        c.hears("b").await.unwrap();
        c.answers("b", "done too").await;
        c.hub.master_again(&c.p, &cards(&c)[0].0, Some("b")).await.unwrap();
        c.hears("b").await.unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        if limited {
            // (As `trigger` leaves it: idle, what woke it unread.)
            let woke = c.hub.with_ws(&c.p, |ws| ws.messages.iter().rev().find(|m| matches!(&m.body, Body::Run { plan, .. } if plan == AGAIN)).unwrap().seq);
            c.hub.update_member(&c.p, "b", |m| (m.status, m.seen) = (MemberStatus::Idle, woke - 1));
            c.hub.rt(&c.p, |r| {
                r.limited.insert("b".into());
                r.busy.remove("b");
            });
        } else {
            breaks(&c, "b", "crashed").await;
        }
        look(&c, 0);
        let all = cards(&c);
        assert_eq!((all.len(), all[1].3), (2, StopState::Open), "limited {limited}: {all:?}");
        c.hub.master_again(&c.p, &all[1].0, Some("d")).await.unwrap();
        let d = c.hears("d").await.unwrap();
        assert!(d.contains(&format!("the human asked in #{work}.")), "limited {limited}: {d}");
        // Given something new, that is its work.
        c.answers("d", "done").await;
        c.say(None, "the next").await;
        c.hears("d").await.unwrap();
        let next = c.hub.with_ws(&c.p, |ws| ws.messages.iter().rev().find(|m| m.from == "you").unwrap().seq);
        breaks(&c, "d", "crashed").await;
        look(&c, 0);
        c.hub.master_again(&c.p, &cards(&c)[2].0, None).await.unwrap();
        assert!(c.hears("d").await.unwrap().contains(&format!("they asked in #{next}.")));
    }
}

/// b takes over, but its account can't begin: `why` it can't, really looked at as its turn comes.
async fn cannot_begin(c: &mut Chat, expired: bool) {
    c.hub.accounts.only_in_test(crate::workspace::AgentKind::Claude, if expired { 0.0 } else { 0.9 }, expired);
    c.hub.with_ws(&c.p, |ws| ws.settings.usage_limit = Some(50));
    let card = cards(c).pop().unwrap();
    c.hub.master_again(&c.p, &card.0, Some("b")).await.unwrap();
    assert!(c.quiet("b").await, "it isn't woken");
    look(c, 0);
}

fn can_begin(c: &Chat) {
    c.hub.accounts.only_in_test(crate::workspace::AgentKind::Claude, 0.0, false);
}

#[tokio::test]
async fn what_nobody_read_goes_on_from_one_to_the_next() {
    for expired in [false, true] {
        let mut c = led(&["a", "b", "d", "e"]).await;
        for x in ["d", "b"] {
            ask(&c, x).await;
            c.hears(x).await.unwrap();
        }
        // The answer comes in while the master hangs.
        c.answers("d", "line 3 is wrong").await;
        look(&c, 6);
        c.hub.update_member(&c.p, "b", |m| m.status = MemberStatus::Idle);
        c.hub.rt(&c.p, |r| r.busy.remove("b"));
        cannot_begin(&mut c, expired).await;
        assert_eq!(cards(&c).last().unwrap().3, StopState::Open, "expired {expired}: {:?}", cards(&c));
        can_begin(&c);
        c.hub.master_again(&c.p, &cards(&c).last().unwrap().0, Some("e")).await.unwrap();
        let e = c.hears("e").await.unwrap();
        // (The chat has d's own words as well: this is what is handed on.)
        let handed = e.split_once(HANDED).expect("something is handed on").1;
        assert_eq!(handed.matches("line 3 is wrong").count(), 1, "{e}");
        assert!(handed.contains("What @b was asked in #"), "what b was asked, and never did: {e}");
    }
}

#[tokio::test]
async fn one_stopped_before_that_cannot_begin_is_told_of() {
    let mut c = led(&["a", "b"]).await;
    c.hub.rt(&c.p, |r| r.stuck.halted.insert("b".into()));
    breaks(&c, "a", "no credit").await;
    look(&c, 0);
    cannot_begin(&mut c, false).await;
    let all = cards(&c);
    assert_eq!((all.len(), all[1].1.clone(), all[1].3), (2, tr!("master.why.limited"), StopState::Open), "{all:?}");
    // The same once more is said once more.
    c.hub.master_again(&c.p, &all[1].0, None).await.unwrap();
    assert!(c.quiet("b").await);
    look(&c, 0);
    look(&c, 0);
    assert_eq!(cards(&c).len(), 3);
}

/// Recursion is started again: what it only had in mind is gone, the chat is there.
#[tokio::test]
async fn after_a_restart_the_card_there_is_is_enough_and_works() {
    let mut c = led(&["a", "b"]).await;
    breaks(&c, "a", "no credit").await;
    look(&c, 0);
    c.hub.rt(&c.p, |r| r.stuck = Told::default());
    look(&c, 0);
    let all = cards(&c);
    assert_eq!((all.len(), all[0].3), (1, StopState::Open), "{all:?}");
    c.hub.master_again(&c.p, &all[0].0, None).await.unwrap();
    assert!(c.hears("a").await.unwrap().contains("The human wants you to go on"));
}

#[tokio::test]
async fn past_its_limit_it_is_no_news_that_another_was_asked_something() {
    let mut c = led(&["a", "b"]).await;
    c.answers("a", "done").await;
    c.hub.rt(&c.p, |r| r.limited.insert("a".into()));
    c.say(Some("b"), "for b").await;
    c.hears("b").await.unwrap();
    look(&c, 0);
    assert!(cards(&c).is_empty());
}

#[tokio::test]
async fn a_card_far_up_is_over_too_and_holds_no_reminder_back() {
    let mut c = led(&["a", "b"]).await;
    breaks(&c, "a", "no credit").await;
    look(&c, 0);
    assert_eq!(cards(&c)[0].3, StopState::Open);
    for n in 0..450 {
        c.hub.push_msg(&c.p, msg("b", Body::Text { text: format!("line {n}") }, false));
    }
    c.say(None, "and now").await;
    c.hears("a").await.unwrap();
    c.answers("a", "all well").await;
    look(&c, 0);
    assert_eq!(cards(&c)[0].3, StopState::Over);
    plan(&c, json!({ "started": 1, "why": "@b is full", "said": ["@b is full"] }), json!([{ "id": "t", "num": 1, "by": "a", "created": 1, "text": "x", "state": "todo" }]));
    look(&c, 0);
    look(&c, 2);
    assert!(c.hears("a").await.unwrap().contains("@b is full"));
}

#[tokio::test]
async fn in_parallel_a_card_of_before_does_nothing() {
    let mut c = led(&["a", "b"]).await;
    breaks(&c, "a", "no credit").await;
    look(&c, 0);
    let card = cards(&c).remove(0);
    c.mode(true);
    for to in [None, Some("b")] {
        assert_eq!(c.hub.master_again(&c.p, &card.0, to).await.unwrap_err(), tr!("master.err.notNow"));
    }
    assert!(c.quiet("a").await && c.quiet("b").await);
    // Back in Normal it is there still.
    c.mode(false);
    c.hub.master_again(&c.p, &card.0, None).await.unwrap();
    assert!(c.hears("a").await.is_some());
}

#[tokio::test]
async fn one_that_waits_for_the_masters_word_takes_over_and_waits_for_no_one() {
    let mut c = led(&["a", "b"]).await;
    ask(&c, "b").await;
    c.hears("b").await.unwrap();
    // It wants more files, and the master goes before it says which.
    let id = c.hub.with_ws(&c.p, |ws| ws.messages.iter().find(|m| matches!(m.body, Body::Inquiry { .. })).unwrap().id.clone());
    c.hub.rt(&c.p, |r| r.asking.insert("b".into(), crate::agents::master::More::waits(&id)));
    c.hub.update_member(&c.p, "b", |m| m.status = MemberStatus::Idle);
    c.hub.rt(&c.p, |r| { r.turn_asks.remove("b"); r.busy.remove("b") });
    breaks(&c, "a", "no credit").await;
    look(&c, 0);
    let card = cards(&c).remove(0);
    c.hub.master_again(&c.p, &card.0, Some("b")).await.unwrap();
    let b = c.hears("b").await.unwrap();
    assert!(b.contains("You are this chat's master now") && b.contains("What @b was asked in #") && b.contains("is yours to do as master now") && !b.contains("Still at what it asked"), "{b}");
    c.hub.with_ws(&c.p, |ws| assert!(!ws.messages.iter().any(|m| matches!(&m.body, Body::Inquiry { state, .. } if open(*state))), "it asks itself nothing"));
    assert!(c.hub.rt(&c.p, |r| r.asking.is_empty()));
}

#[tokio::test]
async fn an_answer_the_old_master_had_not_read_is_read_by_the_new() {
    let mut c = led(&["a", "b", "d"]).await;
    ask(&c, "b").await;
    c.hears("b").await.unwrap();
    // It comes in while the master is still at its turn, which then breaks (as it hangs: no end).
    c.answers("b", "line 3 is wrong").await;
    look(&c, 6);
    let card = cards(&c).remove(0);
    c.hub.master_again(&c.p, &card.0, Some("d")).await.unwrap();
    let d = c.hears("d").await.unwrap();
    assert!(d.contains("nobody has read it yet") && d.contains("line 3 is wrong"), "{d}");
    c.hub.with_ws(&c.p, |ws| assert!(!ws.messages.iter().any(|m| matches!(&m.body, Body::Run { woke: Some(w), .. } if w == "a")), "not told to the old one as well"));
}

#[tokio::test]
async fn a_master_that_hangs_is_told_of_and_stopped_by_the_human_it_is_not() {
    let mut c = led(&["a", "b"]).await;
    look(&c, 4);
    assert!(cards(&c).is_empty());
    look(&c, 6);
    assert_eq!((cards(&c).len(), cards(&c)[0].1.clone()), (1, tr!("master.why.quiet", n = 6)));
    // It was only thinking.
    c.hub.heard.lock().unwrap().insert((c.p.clone(), "a".into()), now_ms() + 1);
    look(&c, 0);
    assert_eq!(cards(&c)[0].3, StopState::Over);
    c.answers("a", "there").await;
    c.say(None, "more").await;
    c.hears("a").await.unwrap();
    // (Handing it over forgets an earlier stop, a moment after it is heard.)
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    c.hub.rt(&c.p, |r| r.stopped.insert("a".into()));
    breaks(&c, "a", "interrupted").await;
    look(&c, 0);
    assert_eq!(cards(&c).len(), 1, "the human stopped it: they know");
}

#[tokio::test]
async fn with_no_master_nothing_is_said() {
    let mut c = Chat::new(&["a", "b"]);
    c.say(None, "go").await;
    c.hears("a").await.unwrap();
    c.hears("b").await.unwrap();
    breaks(&c, "a", "boom").await;
    look(&c, 60);
    assert!(cards(&c).is_empty() && c.quiet("a").await && c.quiet("b").await);
}
