//! Home's Dashboard: what the agents used, over a span of days, across every chat (the closed
//! ones too), and which of the human's messages it went on. Read from the chats' messages: each
//! agent turn's usage is on its first message (`Message::usage`), and a turn belongs to the
//! human message it followed, relays between agents included. What was put away as recaps counts
//! too, and so do agents that have left.

use crate::recaps::RecapRef;
use crate::workspace::{AgentKind, Body, FormerMember, Member, Message, Spent, TurnUsage, Workspace};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};

mod team;

/// One chat's messages and agents, and where it is.
pub struct Chat {
    pub panel: String,
    pub title: String,
    /// The project's name, or "" for Home.
    pub place: String,
    pub session: String,
    pub open: bool,
    pub kept: Kept,
}

/// What of a chat the report is made from.
#[derive(Default)]
pub struct Kept {
    pub members: Vec<Member>,
    /// Agents that have left, by member id.
    pub former: BTreeMap<String, FormerMember>,
    pub messages: Vec<Message>,
    /// Turns a rewind took out of the chat: still counted, tied to no question.
    pub spent: Vec<Spent>,
    pub recaps: Vec<RecapRef>,
    /// The tools run in the turns of put away messages, by the turn's first message.
    tools: HashMap<String, u64>,
}

impl Kept {
    pub fn of(ws: &Workspace) -> Kept {
        Kept { members: ws.members.clone(), former: ws.former.clone(), messages: ws.messages.clone(), spent: ws.spent.clone(), recaps: ws.recaps.clone(), tools: HashMap::new() }
    }

    /// With what was put away as recaps back before the rest. It reads files: not with a chat locked.
    pub fn whole(mut self) -> Kept {
        let mut all = vec![];
        for p in self.recaps.iter().filter(|r| !r.deleted).filter_map(|r| put_away(&r.project, r.id)) {
            all.extend(p.messages.iter().cloned());
            self.tools.extend(p.tools.iter().map(|(k, n)| (k.clone(), *n)));
        }
        all.append(&mut self.messages);
        self.messages = all;
        self
    }

    /// The kind of agent a member is or was; of one that nothing is known of, what its model says.
    fn kind(&self, id: &str, model: Option<&str>) -> Option<AgentKind> {
        let there = self.members.iter().find(|m| m.id == id).map(|m| m.kind);
        there.or_else(|| self.former.get(id).map(|f| f.kind)).or_else(|| match model? {
            m if m.starts_with("claude") => Some(AgentKind::Claude),
            m if m.starts_with("gpt") || m.starts_with("codex") => Some(AgentKind::Codex),
            _ => None,
        })
    }

    fn alias(&self, id: &str) -> Option<&str> {
        self.members.iter().find(|m| m.id == id).map(|m| m.alias.as_str()).or_else(|| self.former.get(id).map(|f| f.alias.as_str()))
    }
}

/// A recap's messages, only what the report needs of them.
struct PutAway {
    messages: Vec<Message>,
    tools: HashMap<String, u64>,
}

fn put_away(project: &str, id: u64) -> Option<Arc<PutAway>> {
    // Read once, as the page asks again every minute. Its number may be another recap's later (one
    // put back or deleted frees it): what was read goes by its file's time.
    type Cache = Mutex<HashMap<(String, u64), (std::time::SystemTime, Arc<PutAway>)>>;
    static CACHE: OnceLock<Cache> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    let key = (project.to_string(), id);
    let made = std::fs::metadata(crate::recaps::file(project, id)).and_then(|m| m.modified()).ok();
    let Some(made) = made else {
        cache.lock().unwrap().remove(&key);
        return None;
    };
    if let Some((_, p)) = cache.lock().unwrap().get(&key).filter(|x| x.0 == made) {
        return Some(p.clone());
    }
    let p = Arc::new(slim(&crate::recaps::read(project, id).ok()?));
    cache.lock().unwrap().insert(key, (made, p.clone()));
    Some(p)
}

/// The human's messages (their beginning), what agents asked each other, and each turn's usage.
fn slim(all: &[Message]) -> PutAway {
    let mut out = PutAway { messages: vec![], tools: HashMap::new() };
    // member → the first message of its turn.
    let mut turn: HashMap<&str, &str> = HashMap::new();
    for m in all {
        if m.usage.is_some() {
            turn.insert(&m.from, &m.id);
        }
        if matches!(m.body, Body::Tool { .. }) {
            if let Some(t) = turn.get(m.from.as_str()) {
                *out.tools.entry(t.to_string()).or_default() += 1;
            }
        }
        let body = match &m.body {
            Body::Text { text } if m.from == "you" => Body::Text { text: text.chars().take(400).collect() },
            Body::Inquiry { .. } => m.body.clone(),
            _ if m.usage.is_some() => Body::Text { text: String::new() },
            _ => continue,
        };
        let mut x: Message = serde_json::from_value(json!({ "id": m.id, "ts": m.ts, "seq": m.seq, "from": m.from, "kind": "text", "text": "" })).expect("a message");
        (x.to, x.usage, x.ask, x.body) = (m.to.clone(), m.usage.clone(), m.ask.clone(), body);
        out.messages.push(x);
    }
    out
}

/// A prompt cache's life: after this long without a turn, an agent's next turn reads it all again.
const CACHE_TTL_MS: u64 = 5 * 60 * 1000;
const DAY_MS: u64 = 24 * 3600 * 1000;
const HOUR_MS: u64 = 3600 * 1000;

#[derive(Default, Clone)]
struct Sum {
    input: u64,
    cached: u64,
    output: u64,
    cost: f64,
    /// Tokens of turns without a price (a subscription, or a local model).
    unpriced: u64,
    turns: u64,
    /// Turns with a price.
    priced: u64,
}

impl Sum {
    fn tokens(&self) -> u64 {
        self.input + self.output
    }
    fn add(&mut self, t: &Turn) {
        self.input += t.input;
        self.cached += t.cached;
        self.output += t.output;
        match t.cost {
            Some(c) => {
                self.cost += c;
                self.priced += 1;
            }
            None => self.unpriced += t.input + t.output,
        }
        self.turns += 1;
    }
    fn cache_rate(&self) -> Option<f64> {
        (self.input > 0).then(|| self.cached as f64 / self.input as f64)
    }
    fn json(&self) -> Value {
        json!({ "tokens": self.tokens(), "input": self.input, "cached": self.cached, "output": self.output, "cost": self.cost, "unpriced": self.unpriced, "turns": self.turns, "cache_rate": self.cache_rate() })
    }
}

/// What one human message's turns came to.
#[derive(Default)]
struct PerMsg {
    sum: Sum,
    relays: u64,
    cold: u64,
    tools: u64,
    full: bool,
}

/// One agent turn in the span.
struct Turn {
    at: u64,
    kind: Option<AgentKind>,
    model: String,
    input: u64,
    cached: u64,
    output: u64,
    cost: Option<f64>,
    /// The human message it followed (its index in the chat's messages).
    trigger: Option<usize>,
    /// Started by another agent's message rather than the human's.
    relay: bool,
    /// Its cache had gone cold: too long since this agent's last turn, and little of it read back.
    cold: bool,
    /// Its context was over 80% full at the end.
    full: bool,
    tools: u64,
}

/// The report for the last `days` days (1: the last 24 hours, by hour), in the human's time zone
/// (`tz_min`: minutes east of UTC), for one session or all.
pub fn report(chats: &[Chat], now: u64, days: u64, tz_min: i64, session: Option<&str>) -> Value {
    let days = days.clamp(1, 90);
    let span = days * DAY_MS;
    let since = now.saturating_sub(span);
    let before = since.saturating_sub(span);
    let tz = tz_min * 60 * 1000;
    let bucket = if days == 1 { HOUR_MS } else { DAY_MS };
    // Buckets start at a local midnight (or a local hour).
    let floor = |t: u64| -> u64 { (((t as i64 + tz).div_euclid(bucket as i64)) * bucket as i64 - tz) as u64 };
    let first_bucket = floor(since.max(1));
    let n_buckets = ((floor(now) - first_bucket) / bucket + 1) as usize;
    let mut series: Vec<BTreeMap<&'static str, u64>> = vec![BTreeMap::new(); n_buckets];

    let mut total = Sum::default();
    let mut prev = Sum::default();
    let mut by_model: BTreeMap<String, (Sum, u64, u64)> = BTreeMap::new(); // sum, time ms, timed turns
    let mut rows = vec![];
    let mut tops = vec![];
    let mut human_msgs = 0u64;
    // Tokens of the turns tied to those questions: the average per question leaves out what is
    // tied to none (a rewind's), which stays in the totals.
    let mut answered_tokens = 0u64;

    for c in chats.iter().filter(|c| session.is_none_or(|s| s == c.session)) {
        let k = &c.kept;
        let turns = turns_of(k);
        let mut sum = Sum::default();
        let mut per_msg: HashMap<usize, PerMsg> = HashMap::new();
        let mut causes = (0u64, 0u64, 0u64, 0u64); // relay tokens, cold tokens, full turns, everyone extra
        for t in &turns {
            if t.at < since {
                if t.at >= before {
                    prev.add(t);
                }
                continue;
            }
            total.add(t);
            sum.add(t);
            let i = ((floor(t.at) - first_bucket) / bucket) as usize;
            if let Some(b) = series.get_mut(i) {
                let k = match t.kind {
                    Some(AgentKind::Claude) => "claude",
                    Some(AgentKind::Codex) => "codex",
                    Some(AgentKind::Acp) | None => "other",
                };
                *b.entry(k).or_default() += t.input + t.output;
            }
            let e = by_model.entry(t.model.clone()).or_default();
            e.0.add(t);
            if t.relay {
                causes.0 += t.input + t.output;
            }
            if t.cold {
                causes.1 += t.input - t.cached;
            }
            if t.full {
                causes.2 += 1;
            }
            if let Some(h) = t.trigger {
                let p = per_msg.entry(h).or_default();
                p.sum.add(t);
                p.relays += u64::from(t.relay);
                p.cold += u64::from(t.cold);
                p.tools += t.tools;
                p.full |= t.full;
            }
        }
        // How long turns took, by model: from the turns that say when they started and ended.
        let usages = k.messages.iter().filter_map(|m| m.usage.as_ref().map(|u| (m.ts, &m.from, u))).chain(k.spent.iter().map(|s| (s.ts, &s.from, &s.usage)));
        for (_, from, u) in usages.filter(|(ts, _, _)| *ts >= since) {
            if let (Some(s), Some(e)) = (u.started, u.ended) {
                let x = by_model.entry(model_of(u, k.kind(from, u.model.as_deref()))).or_default();
                x.1 += e.saturating_sub(s);
                x.2 += 1;
            }
        }
        // Each human message in the span: what its turns came to.
        let mut asked = 0u64;
        let mut on_questions = 0u64;
        for (i, m) in k.messages.iter().enumerate() {
            let Body::Text { text } = &m.body else { continue };
            if m.from != "you" || m.ts < since {
                continue;
            }
            asked += 1;
            let Some(PerMsg { sum: s, relays, cold, tools, full }) = per_msg.get(&i) else { continue };
            on_questions += s.tokens();
            let direct = s.turns - relays;
            let everyone = m.to.is_empty() && direct > 1;
            if everyone {
                // Everyone answered: all but one of the answers is the price of asking everyone.
                causes.3 += s.tokens() * (direct - 1) / direct;
            }
            let mut why = vec![];
            if everyone {
                why.push(json!({ "k": "everyone" }));
            }
            if *relays > 0 {
                why.push(json!({ "k": "relay", "n": relays }));
            }
            if *cold > 0 {
                why.push(json!({ "k": "cold" }));
            }
            if *full {
                why.push(json!({ "k": "context" }));
            }
            if *tools >= 5 {
                why.push(json!({ "k": "tools", "n": tools }));
            }
            let to: Vec<String> = m.to.iter().filter_map(|id| k.alias(id).map(str::to_string)).collect();
            let snippet: String = text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(120).collect();
            tops.push(json!({ "panel": c.panel, "msg": m.id, "text": snippet, "title": c.title, "place": c.place, "open": c.open, "to": to, "turns": s.turns, "tokens": s.tokens(), "cost": s.cost, "unpriced": s.unpriced, "why": why }));
        }
        human_msgs += asked;
        answered_tokens += on_questions;
        if sum.turns == 0 {
            continue;
        }
        // The chat's fullest agent now, for its context column.
        let context = k.members.iter().filter(|m| m.context_window > 0).map(|m| m.context_used as f64 / m.context_window as f64).fold(None::<f64>, |a, b| Some(a.map_or(b, |a| a.max(b))));
        let tokens = sum.tokens().max(1);
        let mut why = vec![];
        if context.is_some_and(|x| x > 0.8) || causes.2 > 0 {
            why.push("context");
        }
        if causes.3 * 4 > tokens {
            why.push("everyone");
        }
        if causes.0 * 4 > tokens {
            why.push("relay");
        }
        if causes.1 * 4 > tokens {
            why.push("cold");
        }
        rows.push(json!({ "panel": c.panel, "title": c.title, "place": c.place, "open": c.open, "asked": asked, "per_msg": (asked > 0).then(|| on_questions / asked), "context": context, "why": why, "sum": sum.json() }));
    }

    rows.sort_by_key(|r| std::cmp::Reverse(r["sum"]["tokens"].as_u64().unwrap_or(0)));
    tops.sort_by_key(|r| std::cmp::Reverse(r["tokens"].as_u64().unwrap_or(0)));
    tops.truncate(5);
    let models: Vec<Value> = by_model
        .into_iter()
        .filter(|(_, (s, _, _))| s.turns > 0)
        .map(|(model, (s, ms, timed))| {
            json!({ "model": model, "turns": s.turns, "avg_in": s.input / s.turns, "avg_out": s.output / s.turns, "avg_ms": (timed > 0).then(|| ms / timed), "cost_per_turn": (s.priced > 0).then(|| s.cost / s.priced as f64), "priced": s.priced, "sum": s.json() })
        })
        .collect();
    let series: Vec<Value> = series.into_iter().enumerate().map(|(i, b)| json!({ "at": first_bucket + i as u64 * bucket, "by": b })).collect();
    json!({
        "t": "usage_report",
        "days": days,
        "session": session,
        "now": now,
        "bucket": if days == 1 { "hour" } else { "day" },
        "total": total.json(),
        "prev": prev.json(),
        "asked": human_msgs,
        "per_msg": (human_msgs > 0).then(|| answered_tokens / human_msgs),
        "series": series,
        "chats": rows,
        "models": models,
        "top": tops,
        "team": team::report(chats.iter().filter(|c| session.is_none_or(|s| s == c.session)), since, &(0..n_buckets as u64).map(|i| first_bucket + i * bucket).collect::<Vec<_>>()),
    })
}

/// The model a turn ran on. For turns from before it was kept, "?" and the kind of agent
/// ("?claude", "?codex"; "?" when the agent is gone): not guessed from the agent's model now,
/// which may have changed since.
fn model_of(u: &TurnUsage, kind: Option<AgentKind>) -> String {
    u.model.clone().unwrap_or_else(|| {
        match kind {
            Some(AgentKind::Claude) => "?claude",
            Some(AgentKind::Codex) => "?codex",
            Some(AgentKind::Acp) => "?local",
            None => "?",
        }
        .into()
    })
}

/// The chat's agent turns, each with the question it answers: the human message it was given
/// last when it began (kept since this was recorded; for older turns, the human message before
/// its first words). An agent's first turn for a question addressed to it answers the human; its
/// other turns for that question were set off by another agent (a relay). Turns a rewind took
/// out come last, tied to no question.
fn turns_of(c: &Kept) -> Vec<Turn> {
    let by_seq: HashMap<u64, usize> = c.messages.iter().enumerate().filter(|(_, m)| m.from == "you" && matches!(m.body, Body::Text { .. })).map(|(i, m)| (m.seq, i)).collect();
    let mut out = vec![];
    let mut human: Option<usize> = None;
    let mut answered: HashMap<usize, HashSet<&str>> = HashMap::new();
    // member → when its last turn ended (or started, for older turns).
    let mut last_turn: HashMap<&str, u64> = HashMap::new();
    // member → index in `out` of its turn in progress, to count its tools.
    let mut open: HashMap<&str, usize> = HashMap::new();
    let full = |u: &TurnUsage| matches!((u.context_used, u.context_window), (Some(a), Some(b)) if b > 0 && a as f64 / b as f64 > 0.8);
    for (i, m) in c.messages.iter().enumerate() {
        if m.from == "you" {
            if matches!(m.body, Body::Text { .. }) {
                human = Some(i);
            }
            continue;
        }
        if let Some(u) = &m.usage {
            let at = u.started.unwrap_or(m.ts);
            let cold = last_turn.get(m.from.as_str()).is_some_and(|&t| at.saturating_sub(t) > CACHE_TTL_MS) && u.input > 0 && (u.cached as f64) < u.input as f64 * 0.3;
            let trigger = u.trigger.and_then(|s| by_seq.get(&s).copied()).or(human);
            let relay = trigger.is_some_and(|h| {
                let q = &c.messages[h];
                let asked = q.to.is_empty() || q.to.contains(&m.from);
                !(asked && answered.entry(h).or_default().insert(m.from.as_str()))
            });
            let kind = c.kind(&m.from, u.model.as_deref());
            out.push(Turn { at, kind, model: model_of(u, kind), input: u.input, cached: u.cached, output: u.output, cost: u.cost_usd, trigger, relay, cold, full: full(u), tools: c.tools.get(&m.id).copied().unwrap_or(0) });
            open.insert(m.from.as_str(), out.len() - 1);
            last_turn.insert(m.from.as_str(), u.ended.unwrap_or(at));
        }
        if matches!(m.body, Body::Tool { .. }) {
            if let Some(&t) = open.get(m.from.as_str()) {
                out[t].tools += 1;
            }
        }
    }
    for s in &c.spent {
        let u = &s.usage;
        let kind = c.kind(&s.from, u.model.as_deref());
        out.push(Turn { at: u.started.unwrap_or(s.ts), kind, model: model_of(u, kind), input: u.input, cached: u.cached, output: u.output, cost: u.cost_usd, trigger: None, relay: false, cold: false, full: full(u), tools: 0 });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::TurnUsage;

    fn member(id: &str, kind: AgentKind) -> Member {
        serde_json::from_value(json!({ "id": id, "kind": kind, "alias": id, "cost_usd": 0.0, "status": "idle" })).unwrap()
    }

    fn text(from: &str, ts: u64, to: &[&str], usage: Option<TurnUsage>) -> Message {
        let mut m: Message = serde_json::from_value(json!({ "id": format!("{from}{ts}"), "ts": ts, "seq": ts, "from": from, "kind": "text", "text": "hello there" })).unwrap();
        m.to = to.iter().map(|s| s.to_string()).collect();
        m.usage = usage;
        m
    }

    fn tool(from: &str, ts: u64) -> Message {
        serde_json::from_value(json!({ "id": format!("t{from}{ts}"), "ts": ts, "from": from, "kind": "tool", "tool_use_id": "x", "name": "Read", "summary": "" })).unwrap()
    }

    fn used(input: u64, cached: u64, output: u64, cost: Option<f64>) -> Option<TurnUsage> {
        Some(TurnUsage { input, cached, output, cost_usd: cost, ..Default::default() })
    }

    fn chat(messages: Vec<Message>) -> Chat {
        Chat { panel: "p".into(), title: "t".into(), place: "proj".into(), session: "s".into(), open: true, kept: Kept { members: vec![member("a", AgentKind::Claude), member("b", AgentKind::Codex)], messages, ..Default::default() } }
    }

    const NOW: u64 = 100 * DAY_MS;

    #[test]
    fn a_question_costs_every_turn_it_led_to() {
        let t = NOW - HOUR_MS;
        let c = chat(vec![
            text("you", t, &[], None),
            text("a", t + 1000, &[], used(1000, 800, 100, Some(0.5))),
            tool("a", t + 1500),
            text("b", t + 2000, &[], used(2000, 1000, 200, None)),
            // b's answer starts another turn of a: a relay, still the same question's.
            text("a", t + 3000, &[], used(500, 400, 50, Some(0.1))),
        ]);
        let r = report(&[c], NOW, 7, 0, None);
        assert_eq!(r["total"]["tokens"], 3850);
        assert_eq!(r["total"]["unpriced"], 2200);
        assert_eq!(r["asked"], 1);
        let top = &r["top"][0];
        assert_eq!(top["tokens"], 3850);
        assert_eq!(top["turns"], 3);
        let why: Vec<&str> = top["why"].as_array().unwrap().iter().map(|w| w["k"].as_str().unwrap()).collect();
        assert!(why.contains(&"everyone"), "{why:?}");
        assert!(why.contains(&"relay"), "{why:?}");
        assert_eq!(r["chats"][0]["sum"]["turns"], 3);
    }

    #[test]
    fn a_turn_long_after_the_last_one_is_cold() {
        let t = NOW - 2 * HOUR_MS;
        let c = chat(vec![
            text("you", t, &["a"], None),
            text("a", t + 1000, &[], used(1000, 900, 10, None)),
            text("you", t + HOUR_MS, &["a"], None),
            text("a", t + HOUR_MS + 1000, &[], used(1000, 100, 10, None)),
        ]);
        let r = report(&[c], NOW, 7, 0, None);
        let tops = r["top"].as_array().unwrap();
        let cold = tops.iter().filter(|x| x["why"].as_array().unwrap().iter().any(|w| w["k"] == "cold")).count();
        assert_eq!(cold, 1);
    }

    #[test]
    fn the_span_and_the_one_before_it() {
        let c = chat(vec![
            text("you", NOW - 10 * DAY_MS, &[], None),
            text("a", NOW - 10 * DAY_MS + 1, &[], used(100, 0, 0, None)),
            text("you", NOW - 3 * DAY_MS, &[], None),
            text("a", NOW - 3 * DAY_MS + 1, &[], used(300, 0, 0, None)),
        ]);
        let r = report(&[c], NOW, 7, 0, None);
        assert_eq!(r["total"]["tokens"], 300);
        assert_eq!(r["prev"]["tokens"], 100);
        assert_eq!(r["series"].as_array().unwrap().len(), 8);
        let r = report(&[chat(vec![])], NOW, 7, 0, Some("other"));
        assert_eq!(r["total"]["tokens"], 0);
    }

    #[test]
    fn a_late_answer_counts_for_the_question_it_was_given() {
        let t = NOW - HOUR_MS;
        let mut late = used(5000, 0, 10, None).unwrap();
        late.trigger = Some(t); // given the first question
        let c = chat(vec![
            text("you", t, &["a"], None),
            text("you", t + 500, &["b"], None),
            // a's first words come after the second question.
            text("a", t + 1000, &[], Some(late)),
        ]);
        let r = report(&[c], NOW, 7, 0, None);
        let first = r["top"].as_array().unwrap().iter().find(|x| x["msg"] == format!("you{t}")).unwrap();
        assert_eq!(first["tokens"], 5010);
        assert!(first["why"].as_array().unwrap().is_empty(), "a direct answer, not a relay");
    }

    #[test]
    fn rewound_turns_still_count_and_models_are_as_they_ran() {
        let t = NOW - HOUR_MS;
        let mut u = used(100, 0, 0, None).unwrap();
        u.model = Some("opus".into());
        let mut c = chat(vec![text("you", t, &[], None), text("a", t + 1, &[], Some(u.clone()))]);
        c.kept.spent = vec![Spent { ts: t - 10, from: "a".into(), usage: TurnUsage { model: Some("sonnet".into()), ..used(50, 0, 0, None).unwrap() } }];
        // An older turn, from before the model was kept.
        c.kept.messages.push(text("b", t + 2, &[], used(7, 0, 0, None)));
        let r = report(&[c], NOW, 7, 0, None);
        assert_eq!(r["total"]["tokens"], 157);
        let models: Vec<&str> = r["models"].as_array().unwrap().iter().map(|m| m["model"].as_str().unwrap()).collect();
        assert_eq!(models, ["?codex", "opus", "sonnet"]);
        // The rewound turn counts in the total, not in the average per question.
        assert_eq!(r["asked"], 1);
        assert_eq!(r["per_msg"], 107);
        assert_eq!(r["chats"][0]["per_msg"], 107);
    }

    #[test]
    fn turns_without_a_model_go_by_agent_and_the_price_per_turn_is_over_priced_turns() {
        let t = NOW - HOUR_MS;
        let mut timed = used(100, 50, 10, Some(0.2)).unwrap();
        timed.model = Some("opus".into());
        timed.started = Some(t + 10);
        timed.ended = Some(t + 4010);
        let c = chat(vec![
            text("you", t, &[], None),
            // From before the model was kept: Claude's with a price, Codex's on a subscription.
            text("a", t + 1, &[], used(1000, 800, 100, Some(0.3))),
            text("a", t + 2, &[], used(3000, 2000, 300, Some(0.5))),
            text("a", t + 3, &[], used(2000, 0, 200, None)),
            text("b", t + 4, &[], used(4000, 1000, 400, None)),
            text("a", t + 5, &[], Some(timed)),
        ]);
        let r = report(&[c], NOW, 7, 0, None);
        // Every turn is still in the totals.
        assert_eq!(r["total"]["tokens"], 11110);
        assert_eq!(r["total"]["turns"], 5);
        assert_eq!(r["total"]["unpriced"], 6600);
        let models = r["models"].as_array().unwrap();
        let row = |m: &str| models.iter().find(|x| x["model"] == m).unwrap();
        let names: Vec<&str> = models.iter().map(|m| m["model"].as_str().unwrap()).collect();
        assert_eq!(names, ["?claude", "?codex", "opus"]);
        // Claude's: two priced turns and one without, averaged over the two.
        let claude = row("?claude");
        assert_eq!(claude["turns"], 3);
        assert_eq!(claude["priced"], 2);
        assert_eq!(claude["avg_in"], 2000);
        assert_eq!(claude["avg_out"], 200);
        assert!((claude["cost_per_turn"].as_f64().unwrap() - 0.4).abs() < 1e-9);
        assert!(claude["avg_ms"].is_null());
        // Codex's: no price at all.
        let codex = row("?codex");
        assert_eq!(codex["priced"], 0);
        assert!(codex["cost_per_turn"].is_null());
        let opus = row("opus");
        assert_eq!(opus["avg_ms"], 4000);
        assert!((opus["cost_per_turn"].as_f64().unwrap() - 0.2).abs() < 1e-9);
        let sum: u64 = models.iter().map(|m| m["sum"]["tokens"].as_u64().unwrap()).sum();
        assert_eq!(sum, 11110);
    }

    #[test]
    fn agents_that_left_count_as_what_they_were() {
        let t = NOW - HOUR_MS;
        let on = |model: &str| Some(TurnUsage { model: Some(model.into()), ..used(100, 0, 0, None).unwrap() });
        let mut c = chat(vec![text("gone", t, &[], used(10, 0, 0, None)), text("x", t, &[], on("gpt-6.3-astra")), text("y", t, &[], on("claude-opus-5-6")), text("z", t, &[], on("qwen3"))]);
        c.kept.former.insert("gone".into(), FormerMember { alias: "codex".into(), kind: AgentKind::Codex });
        let r = report(&[c], NOW, 7, 0, None);
        let by = |k: &str| r["series"].as_array().unwrap().iter().filter_map(|b| b["by"][k].as_u64()).sum::<u64>();
        assert_eq!((by("codex"), by("claude"), by("other")), (110, 100, 100));
    }

    #[test]
    fn what_was_put_away_as_a_recap_still_counts() {
        let t = NOW - HOUR_MS;
        let mut long = text("you", t, &["b"], None);
        long.body = Body::Text { text: "word ".repeat(1000) };
        let mut all = vec![long, text("b", t + 1, &[], used(1000, 0, 10, None))];
        all.extend((0..6).map(|i| tool("b", t + 2 + i)));
        all.push(text("b", t + 20, &[], None));
        let project = format!("usage-{}", uuid::Uuid::new_v4().simple());
        let r = crate::recaps::made(1, &project, "p", "t", 1, 9, &all);
        crate::recaps::store(&r, &all, &[], &HashMap::new()).unwrap();
        let mut c = chat(vec![text("a", t + 30, &[], used(5, 0, 0, None))]);
        c.kept.recaps = serde_json::from_value(json!([{ "id": 1, "project": project, "from": 1, "to": 9, "title": "" }, { "id": 2, "project": project, "from": 10, "to": 12, "title": "no file" }])).unwrap();
        c.kept = c.kept.whole();
        // Only what the report needs is kept of it.
        assert_eq!(c.kept.messages.len(), 3);
        let r = report(&[c], NOW, 7, 0, None);
        assert_eq!((&r["total"]["tokens"], &r["asked"]), (&json!(1015), &json!(1)));
        assert_eq!(r["top"][0]["tokens"], 1015);
        assert!(r["top"][0]["why"].as_array().unwrap().contains(&json!({ "k": "tools", "n": 6 })), "{}", r["top"][0]);
        // Put back in the chat, and another made that gets its number: that one's, not what was read before.
        crate::recaps::remove(&project, 1).unwrap();
        let whole = |project: &str| {
            let mut c = chat(vec![]);
            c.kept.recaps = serde_json::from_value(json!([{ "id": 1, "project": project, "from": 1, "to": 9, "title": "" }])).unwrap();
            c.kept = c.kept.whole();
            report(&[c], NOW, 7, 0, None)["total"]["tokens"].clone()
        };
        assert_eq!(whole(&project), 0);
        let other = [text("b", t, &[], used(70, 0, 7, None))];
        crate::recaps::store(&crate::recaps::made(1, &project, "p", "t", 1, 9, &other), &other, &[], &HashMap::new()).unwrap();
        assert_eq!(whole(&project), 77);
        let _ = std::fs::remove_dir_all(crate::recaps::dir(&project));
    }
}
