//! The Dashboard's teamwork: what a chat's master had other agents do (`Body::Inquiry`), how it
//! ended, how long they were at it and what it took, and what the master's own turns for those
//! same questions took.

use super::{Chat, Kept};
use crate::workspace::{Body, InquiryState, TurnUsage};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};

/// How many of the latest are listed one by one.
const LISTED: usize = 50;

#[derive(Default, Clone, Copy)]
struct Took {
    /// Tokens read anew and written; those read again from the cache (far cheaper) are apart.
    fresh: u64,
    cached: u64,
    /// In its turns, not waiting for one.
    ms: u64,
}

impl Took {
    fn add(&mut self, u: &TurnUsage) {
        self.fresh += u.input.saturating_sub(u.cached) + u.output;
        self.cached += u.cached;
        if let (Some(a), Some(b)) = (u.started, u.ended) {
            self.ms += b.saturating_sub(a);
        }
    }
    fn plus(&mut self, o: Took) {
        self.fresh += o.fresh;
        self.cached += o.cached;
        self.ms += o.ms;
    }
}

#[derive(Default)]
struct Sum {
    n: u64,
    answered: u64,
    failed: u64,
    cancelled: u64,
    took: Took,
    /// Of that, what was answered: one that failed or was cut short says nothing of what help takes.
    done: Took,
}

impl Sum {
    fn add(&mut self, state: InquiryState, took: Took) {
        self.n += 1;
        match state {
            InquiryState::Answered => {
                self.answered += 1;
                self.done.plus(took);
            }
            InquiryState::Failed => self.failed += 1,
            InquiryState::Cancelled => self.cancelled += 1,
            InquiryState::Waiting | InquiryState::Answering => {}
        }
        self.took.plus(took);
    }
    fn json(&self) -> Value {
        json!({ "n": self.n, "answered": self.answered, "failed": self.failed, "cancelled": self.cancelled, "fresh": self.took.fresh, "cached": self.took.cached, "ms": self.took.ms, "each": (self.answered > 0).then(|| json!({ "fresh": self.done.fresh / self.answered, "ms": self.done.ms / self.answered })) })
    }
}

/// What was asked since `since`; `days`: when each bar of the chart begins, oldest first.
pub fn report<'a>(chats: impl Iterator<Item = &'a Chat>, since: u64, days: &[u64]) -> Value {
    let mut series: Vec<BTreeMap<&str, u64>> = vec![BTreeMap::new(); days.len()];
    let (mut all, mut own) = (Sum::default(), Took::default());
    let mut by_sort: BTreeMap<String, Sum> = BTreeMap::new();
    let mut by_agent: BTreeMap<(String, &str), Sum> = BTreeMap::new();
    let mut list = vec![];
    for c in chats {
        let k = &c.kept;
        let mut took: HashMap<&str, Took> = HashMap::new();
        for m in &k.messages {
            if let (Some(a), Some(u)) = (&m.ask, &m.usage) {
                took.entry(a).or_default().add(u);
            }
        }
        for m in k.messages.iter().filter(|m| m.ts >= since) {
            let Body::Inquiry { whom, text, state, sort, .. } = &m.body else { continue };
            let t = took.get(m.id.as_str()).copied().unwrap_or_default();
            all.add(*state, t);
            by_sort.entry(sort.clone()).or_default().add(*state, t);
            let kind = match k.kind(whom, None) {
                Some(crate::workspace::AgentKind::Claude) => "claude",
                Some(crate::workspace::AgentKind::Codex) => "codex",
                _ => "acp",
            };
            let name = |id: &str| k.alias(id).unwrap_or_default().to_string();
            by_agent.entry((name(whom), kind)).or_default().add(*state, t);
            if let Some(b) = days.partition_point(|d| *d <= m.ts).checked_sub(1) {
                *series[b].entry(kind).or_default() += 1;
            }
            let line: String = text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(120).collect();
            list.push(json!({ "at": m.ts, "panel": c.panel, "msg": m.id, "title": c.title, "open": c.open, "from": name(&m.from), "to": name(whom), "sort": sort, "text": line, "state": state, "fresh": t.fresh, "cached": t.cached, "ms": t.ms }));
        }
        own.plus(asker(k, since));
    }
    list.sort_by_key(|x| std::cmp::Reverse(x["at"].as_u64()));
    list.truncate(LISTED);
    let most = |mut v: Vec<Value>| {
        v.sort_by_key(|x| std::cmp::Reverse(x["sum"]["n"].as_u64()));
        v
    };
    json!({
        "all": all.json(),
        "own": { "fresh": own.fresh, "cached": own.cached, "ms": own.ms },
        "sorts": most(by_sort.iter().map(|(s, x)| json!({ "sort": s, "sum": x.json() })).collect()),
        "agents": most(by_agent.iter().map(|((name, kind), x)| json!({ "name": name, "kind": kind, "sum": x.json() })).collect()),
        "series": days.iter().zip(&series).map(|(at, by)| json!({ "at": at, "by": by })).collect::<Vec<_>>(),
        "list": list,
    })
}

/// What the ones who asked spent themselves, on the questions of the human's they asked others for.
fn asker(k: &Kept, since: u64) -> Took {
    // Each turn's question (as `turns_of` has it) and, of each that asked, the turn it asked in.
    let mut human = 0u64;
    let mut turns: Vec<(&str, u64, &TurnUsage)> = vec![];
    let mut now: HashMap<&str, usize> = HashMap::new();
    let mut asked: HashSet<(&str, u64)> = HashSet::new();
    // A message's `ask` may also be the list it goes on with (`steps::keeps_list`): its own turn.
    let inquiries: HashSet<&str> = k.messages.iter().filter(|m| matches!(m.body, Body::Inquiry { .. })).map(|m| m.id.as_str()).collect();
    for m in &k.messages {
        if m.from == "you" {
            if matches!(m.body, Body::Text { .. }) {
                human = m.seq;
            }
            continue;
        }
        if let Some(u) = m.usage.as_ref().filter(|_| !m.ask.as_ref().is_some_and(|a| inquiries.contains(a.as_str()))) {
            turns.push((&m.from, u.trigger.unwrap_or(human), u));
            now.insert(&m.from, turns.len() - 1);
        }
        if matches!(m.body, Body::Inquiry { .. }) && m.ts >= since {
            // The turn it is in; one still running has no usage yet, and what it took counts later.
            let q = now.get(m.from.as_str()).map(|&i| &turns[i]).filter(|t| t.2.ended.is_none_or(|e| e >= m.ts)).map_or(human, |t| t.1);
            asked.insert((&m.from, q));
        }
    }
    let mut out = Took::default();
    turns.iter().filter(|(who, q, _)| asked.contains(&(*who, *q))).for_each(|t| out.add(t.2));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::{AgentKind, Message};

    fn used(input: u64, cached: u64, output: u64, from: u64, to: u64, trigger: u64) -> Value {
        json!({ "input": input, "cached": cached, "output": output, "started": from, "ended": to, "trigger": trigger })
    }

    fn say(id: &str, ts: u64, from: &str, more: Value) -> Message {
        let mut v = json!({ "id": id, "ts": ts, "seq": ts, "from": from, "kind": "text", "text": "words" });
        v.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        serde_json::from_value(v).unwrap()
    }

    fn ask(id: &str, ts: u64, whom: &str, state: &str, sort: &str) -> Message {
        say(id, ts, "a", json!({ "kind": "inquiry", "whom": whom, "text": "look at\n this", "state": state, "sort": sort }))
    }

    fn chat(messages: Vec<Message>) -> Chat {
        let members = serde_json::from_value(json!([{ "id": "a", "kind": "claude", "alias": "lead", "cost_usd": 0.0, "status": "idle" }])).unwrap();
        let former = [("b".to_string(), crate::workspace::FormerMember { alias: "codex".into(), kind: AgentKind::Codex })].into();
        Chat { panel: "p".into(), title: "t".into(), place: String::new(), session: "s".into(), open: true, kept: Kept { members, former, messages, ..Default::default() } }
    }

    #[test]
    fn what_was_asked_what_it_took_and_what_the_asker_took_itself() {
        let c = chat(vec![
            say("h1", 10, "you", json!({})),
            say("1", 20, "a", json!({ "usage": used(100, 90, 5, 20, 40, 10) })),
            ask("q1", 30, "b", "answered", "check"),
            // Two turns for one thing asked (it was given more files between), one of them long after.
            say("2", 50, "b", json!({ "ask": "q1", "usage": used(1000, 800, 50, 50, 150, 10) })),
            say("3", 160, "b", json!({ "ask": "q1", "usage": used(500, 500, 10, 160, 200, 10) })),
            // Woken with the answer: still the same question of the human's.
            say("4", 210, "a", json!({ "ask": "its-list", "usage": used(200, 150, 20, 210, 220, 10) })),
            // Another question, which it did alone, and one asked that never began.
            say("h2", 300, "you", json!({})),
            say("5", 310, "a", json!({ "usage": used(9000, 0, 9, 310, 320, 300) })),
            say("h3", 400, "you", json!({})),
            say("6", 410, "a", json!({ "usage": used(10, 0, 1, 410, 430, 400) })),
            ask("q2", 420, "b", "failed", ""),
        ]);
        let r = report([&c].into_iter(), 0, &[0, 100, 420]);
        assert_eq!(r["series"], json!([{ "at": 0, "by": { "codex": 1 } }, { "at": 100, "by": {} }, { "at": 420, "by": { "codex": 1 } }]));
        assert_eq!(r["all"], json!({ "n": 2, "answered": 1, "failed": 1, "cancelled": 0, "fresh": 260, "cached": 1300, "ms": 140, "each": { "fresh": 260, "ms": 140 } }));
        assert_eq!(r["own"], json!({ "fresh": 15 + 70 + 11, "cached": 240, "ms": 50 }));
        assert_eq!(r["agents"][0]["name"], "codex");
        assert_eq!((&r["agents"][0]["kind"], &r["agents"][0]["sum"]["n"]), (&json!("codex"), &json!(2)));
        assert_eq!(r["sorts"].as_array().unwrap().len(), 2);
        let l = r["list"].as_array().unwrap();
        assert_eq!((&l[0]["msg"], &l[1]["msg"], &l[1]["text"], &l[1]["from"], &l[1]["to"]), (&json!("q2"), &json!("q1"), &json!("look at this"), &json!("lead"), &json!("codex")));
        // Only what was asked in the span, with the asker's turns for that.
        let r = report([&c].into_iter(), 415, &[]);
        assert_eq!((&r["all"]["n"], &r["all"]["fresh"], &r["own"]["fresh"]), (&json!(1), &json!(0), &json!(11)));
        assert_eq!(r["all"]["each"], Value::Null, "none answered");
    }
}
