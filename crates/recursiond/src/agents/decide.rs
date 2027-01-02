//! The project's Wiki (decisions.rs) worked on by an agent, on the model recaps are written on.
//! Two things, apart:
//! - A recap saved or written again: its new marks are taken in. Each is set against the decisions
//!   made about there (is it one of them in other words?), then the new ones are put in chapters
//!   and set beside the others for what a later one replaced. Nothing is taken away.
//! - Tidying, only when the human asks: every decision not read yet is read against its messages,
//!   and all set beside each other. What was used once, never agreed to or said twice is moved
//!   out, with why; it can all be undone. More than a tenth at once is asked about first.
//! Each answer is checked, and sent back until it fits.

use super::recap::{model_name, writer_model, writer_pick, WRITE_TIMEOUT, WRITE_TRIES};
use super::threads::Start;
use super::Hub;
use crate::decisions::{self, Answer, Is, Item, Judged, Mark, Move, Need, Page, Pending, Status, Tidied, Unsure};
use crate::recaps;
use crate::workspace::{now_ms, AgentKind, Body};
use crate::tr;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};

/// How much of the message a decision was made at goes along with it: when finding pairs, and when checking one.
const SAID: usize = 200;
const VERIFY_SAID: usize = 600;
/// Of the message the human answered, when a decision is read against its messages: what they
/// said yes to may be far down in it.
const ANSWERED: usize = 2500;
/// At most this many pairs checked in one turn (each with the messages around both).
const VERIFY_MAX: usize = 12;
/// Messages on each side of a decision's own shown when a pair is checked.
const AROUND: u64 = 2;
/// Of a chat's messages not put away, those this near a decision's own are looked at for it.
const NEARBY: u64 = 60;
/// At most this many decisions read against their messages in one turn of a tidying, and about
/// this many new marks set against those made about there.
const CHECK_MAX: usize = 16;
const MATCH_MAX: usize = 16;
/// Chapters (title, ids) and the ids judged important.
type Chaptered = (Vec<(String, Vec<String>)>, Vec<String>);
/// At most this many decisions in a chapter.
const CHAPTER_MAX: usize = 30;
/// About this many decisions judged in one turn (whole chapters).
const BATCH_MAX: usize = 25;

/// The sweep across chapters, in turns of at most this many decisions looked from and this many
/// looked at (each turn sets them all side by side: one prompt of a whole Wiki outgrew the model).
const SWEEP_LATER: usize = 60;
const SWEEP_EARLIER: usize = 200;

/// The sweep's turns: `later` in runs of SWEEP_LATER, each with those of `earlier` made before its
/// last (in runs of SWEEP_EARLIER), so every earlier-later pair is in some turn (two of one run
/// are in all of its turns).
fn sweep_batches<'a>(earlier: &[&'a Mark], later: &[&'a Mark]) -> Vec<(Vec<&'a Mark>, Vec<&'a Mark>)> {
    let mut later: Vec<&Mark> = later.to_vec();
    later.sort_by_key(|m| m.when);
    let mut out = Vec::new();
    for l in later.chunks(SWEEP_LATER) {
        let last = l.last().map(|m| m.when).unwrap_or(0);
        let before: Vec<&Mark> = earlier.iter().filter(|m| m.when < last && !l.iter().any(|x| x.id == m.id)).copied().collect();
        // None before them: still a turn when they can replace one another.
        if before.is_empty() {
            if l.len() > 1 {
                out.push((Vec::new(), l.to_vec()));
            }
            continue;
        }
        for e in before.chunks(SWEEP_EARLIER) {
            out.push((e.to_vec(), l.to_vec()));
        }
    }
    out
}

/// Whether a pair the sweep named is one to check: `b` one looked from, after `a`, in another
/// chapter (the chapters judge their own), and `a` not set by the human.
fn sweep_pair(a: &Mark, b: &Mark, b_later: bool, chapter_of: &dyn Fn(&Mark) -> String, human: &dyn Fn(&Mark) -> bool) -> bool {
    b_later && b.when > a.when && chapter_of(a) != chapter_of(b) && !human(a)
}

/// Who sorts decisions out, on which model, where.
pub(super) struct Writer {
    m: crate::workspace::Member,
    model: String,
    env: super::AgentEnv,
    dir: String,
}

/// What a sorting out took, all tries together.
#[derive(Default)]
pub(super) struct Run {
    model: String,
    input: u64,
    output: u64,
    cost_usd: Option<f64>,
}

impl Run {
    fn line(&self, kind: &str, added: usize, replaced: usize, skipped: usize, started: std::time::Instant) -> decisions::LogLine {
        decisions::LogLine { time: now_ms(), kind: kind.into(), added, replaced, model: self.model.clone(), tokens_in: self.input, tokens_out: self.output, cost_usd: self.cost_usd, secs: started.elapsed().as_secs(), skipped, out: 0, unsure: 0, batch: String::new(), undone: false }
    }
}

/// Decisions as those who judge them are shown them, in the order they were made.
fn in_order<'a>(items: impl Iterator<Item = &'a Item>) -> Vec<Mark> {
    let mut out: Vec<Mark> = items.map(Mark::from).collect();
    out.sort_by(|a, b| (a.when, &a.chat, a.at).cmp(&(b.when, &b.chat, b.at)));
    out
}

/// Projects being sorted out now, and those asked again meanwhile (sorted out once more after).
static BUSY: Mutex<Option<(HashSet<String>, HashSet<String>)>> = Mutex::new(None);

fn busy<T>(f: impl FnOnce(&mut HashSet<String>, &mut HashSet<String>) -> T) -> T {
    let mut g = BUSY.lock().unwrap();
    let (a, b) = g.get_or_insert_with(Default::default);
    f(a, b)
}

impl Hub {
    /// Take in what the project's recaps mark that its Wiki doesn't have, in the background (one at
    /// a time per project: asked again meanwhile, once more after). `chat`: the one that asked
    /// (whose writer it falls back on). `force`: the human asked, so tidy it as well.
    pub fn decisions_kick(self: &Arc<Self>, project: &str, chat: &str, force: bool) {
        let key = project.to_string();
        if !busy(|on, again| {
            if on.contains(&key) {
                again.insert(key.clone());
                false
            } else {
                on.insert(key.clone());
                true
            }
        }) {
            return;
        }
        let (hub, project, chat) = (self.clone(), project.to_string(), chat.to_string());
        tokio::spawn(async move {
            let mut force = force;
            loop {
                let pending = hub.pending_doubts(&chat);
                if let Err(e) = hub.decisions_sort(&project, &chat, force).await {
                    tracing::warn!(chat, error = e, "sorting out decisions");
                    hub.emit(json!({ "t": "decisions_error", "project": project, "chat": chat, "error": e }));
                } else {
                    hub.check_wiki_doubts(&project, &chat, pending).await;
                }
                force = false;
                if !busy(|on, again| {
                    if again.remove(&key) {
                        true
                    } else {
                        on.remove(&key);
                        false
                    }
                }) {
                    break;
                }
            }
            hub.emit(json!({ "t": "decisions_changed", "project": project, "chat": chat }));
        });
    }

    async fn decisions_sort(&self, project: &str, chat: &str, tidy: bool) -> Result<(), String> {
        self.decisions_take(project, chat).await?;
        if tidy {
            self.decisions_tidy(project, chat).await?;
        }
        Ok(())
    }

    /// Take in what the recaps mark that the Wiki doesn't have.
    async fn decisions_take(&self, project: &str, chat: &str) -> Result<(), String> {
        let (all_marks, reach) = decisions::marks(project);
        let old = decisions::try_load(project)?;
        let Need::New(fresh) = decisions::need(old.as_ref(), &all_marks, &reach) else { return Ok(()) };
        let further = |page: &mut Page| page.reach.extend(reach.iter().map(|(c, n)| (c.clone(), *n)));
        // Only further on, nothing new to judge (a recap with no decisions): no writer to ask.
        if fresh.is_empty() {
            return decisions::update(project, "new", "", |page| {
                further(page);
                Ok(())
            });
        }
        let first = old.as_ref().is_none_or(|p| p.items.is_empty());
        let old = old.unwrap_or_default();
        let started = std::time::Instant::now();
        let w = self.decisions_writer(chat).await?;
        self.emit(json!({ "t": "decisions_working", "project": project, "chat": chat, "model": w.model }));
        let run = Mutex::new(Run { model: w.model.clone(), ..Default::default() });
        let report = |pct: f64| self.emit(json!({ "t": "decisions_progress", "project": project, "chat": chat, "pct": pct }));

        // 1. Which are decisions there already, in other words.
        let taken = self.decisions_match(project, &w, &old, &all_marks, &fresh, &run).await?;
        report(0.1);
        // The Wiki as it will be with them in: what the rest is judged on.
        let mut next = old.clone();
        decisions::take_in(&mut next, &taken, now_ms());
        let own: HashSet<&String> = taken.iter().filter_map(|(_, is)| match is { Is::New(id) | Is::Maybe(id, _) => Some(id), Is::Same(_) | Is::Less(_) => None }).collect();
        let marks: Vec<Mark> = in_order(next.items.iter().filter(|i| !matches!(i.status, Status::Out | Status::NotDecision)));
        let new: Vec<&Mark> = marks.iter().filter(|m| own.contains(&m.id)).collect();
        let mut answer = Answer::default();
        let mut skipped = 0;
        if !new.is_empty() {
            let said = self.decisions_said(project, &marks);
            let labels = Labels::of(&marks);
            // 2. Chapters: all of them (the first time), or where each new one goes.
            let (chapters, important) = if first {
                self.decisions_chapters_all(&w, &labels, &marks, &run, &|p| report(0.1 + p * 0.2)).await?
            } else {
                self.decisions_chapters_new(&w, &labels, &new, &old, &run, &|p| report(0.1 + p * 0.2)).await?
            };
            answer.judged_importance = new.iter().map(|m| m.id.clone()).collect();
            (answer.chapters, answer.important) = (chapters, important);
            for (t, ids) in &answer.chapters {
                next.items.iter_mut().filter(|i| ids.contains(&i.id)).for_each(|i| i.chapter = t.clone());
            }
            // 3. What a later one replaced, in each chapter a new one went to and across them.
            let (verdicts, left) = self.decisions_replaced(project, &w, &next, &marks, &labels, &said, &own, Vec::new(), false, &run, &|p| report(0.3 + p * 0.7)).await?;
            (answer.items, skipped) = (verdicts, left);
        }
        let run = run.into_inner().unwrap();
        let (added, total) = decisions::update(project, "new", "", |page| {
            let added = decisions::take_in(page, &taken, now_ms());
            let replaced = decisions::apply(page, &answer);
            further(page);
            page.built = now_ms();
            page.log.push(run.line(if first { "all" } else { "new" }, added, replaced, skipped, started));
            Ok((added, page.items.len()))
        })?;
        tracing::info!(project, marks = fresh.len(), added, decisions = total, "recaps' decisions taken in");
        Ok(())
    }

    /// Each mark not taken in yet: a decision there already, in other words, one of its own, or
    /// maybe one there. Only against those made about the same messages.
    async fn decisions_match(&self, project: &str, w: &Writer, page: &Page, marks: &[Mark], fresh: &[Mark], run: &Mutex<Run>) -> Result<Vec<(Mark, Is)>, String> {
        let own = |m: &Mark| (m.clone(), Is::New(decisions::new_id()));
        let mut out: Vec<(Mark, Is)> = Vec::new();
        let mut ask: Vec<(&Mark, Vec<&Item>)> = Vec::new();
        let mut used: HashSet<String> = HashSet::new();
        for m in fresh {
            let near: Vec<&Item> = decisions::near(page, marks, m);
            // The same words: no one to ask.
            if let Some(i) = near.iter().find(|i| !used.contains(&i.id) && (i.words() == m.text || i.text == m.text)) {
                used.insert(i.id.clone());
                out.push((m.clone(), Is::Same(i.id.clone())));
            } else if near.is_empty() {
                out.push(own(m));
            } else {
                ask.push((m, near));
            }
        }
        for (_, near) in ask.iter_mut() {
            near.retain(|i| !used.contains(&i.id));
        }
        let (ask, none): (Vec<_>, Vec<_>) = ask.into_iter().partition(|(_, near)| !near.is_empty());
        out.extend(none.into_iter().map(|(m, _)| own(m)));
        let there: Vec<Mark> = ask.iter().flat_map(|(m, near)| std::iter::once((*m).clone()).chain(near.iter().map(|i| Mark::from(i)))).collect();
        let said = self.decisions_said(project, &there);
        let batches: Vec<&[(&Mark, Vec<&Item>)]> = ask.chunks(MATCH_MAX).collect();
        type Job<'a> = std::pin::Pin<Box<dyn std::future::Future<Output = Result<Vec<(Mark, Is)>, String>> + Send + 'a>>;
        let mut jobs: Vec<Job> = Vec::new();
        for batch in &batches {
            let said = &said;
            jobs.push(Box::pin(async move {
                // Those there already, each with a label of its own; the messages once each.
                let mut olds: Vec<&Item> = Vec::new();
                let mut near: std::collections::BTreeSet<(&str, u64)> = Default::default();
                for (m, items) in batch.iter() {
                    near.extend((m.at.saturating_sub(AROUND)..=m.at + AROUND).map(|n| (m.chat.as_str(), n)));
                    for i in items {
                        near.extend((i.at.saturating_sub(1)..=i.at + 1).map(|n| (i.chat.as_str(), n)));
                        if !olds.iter().any(|o| o.id == i.id) {
                            olds.push(i);
                        }
                    }
                }
                let label = |id: &str| olds.iter().position(|o| o.id == id).map(|n| format!("K{}", n + 1)).unwrap_or_default();
                let list: Vec<String> = batch.iter().enumerate().map(|(n, (m, items))| format!("N{}: (at #{}) {}\n    may be: {}", n + 1, m.at, m.text, items.iter().map(|i| label(&i.id)).collect::<Vec<_>>().join(", "))).collect();
                let kept: Vec<String> = olds.iter().map(|i| format!("{}: (at #{}) {}", label(&i.id), i.at, i.words())).collect();
                let msgs: Vec<String> = near.iter().filter_map(|(c, n)| said.get(&(c.to_string(), *n)).map(|s| format!("#{n} {}", cut(s, VERIFY_SAID)))).collect();
                let prompt = format!(
                    "A stretch of a project's chat was summed up again. Below are the decisions noted this time (N…), the ones already kept \
from the same messages (K…), and those messages. For each N, say whether it is one of the K it may be, only said in other words.

Answer with only a JSON object, nothing around it:
{{\"items\": [{{\"n\": \"N1\", \"is\": \"same\", \"k\": \"K2\", \"words\": \"K\"}}]}}

is, one of:
- \"same\": the same decision, about the same thing, saying the same is to be done: someone following the one would do just what the \
other says. k: which. words: \"N\" when N says it at least as fully as K and is as clear on its own, \"K\" when N leaves out anything \
K says (a detail, a condition, what it is about).
- \"different\": another decision, or one that changes that one, or that says more or less than it in a way that matters.
- \"unsure\": the messages don't settle which. k: the one it may be.

Rules:
- One answer per N. Judge from the messages, not from how alike the words are; made at the same message doesn't make two the same.
- One K is \"same\" for at most one N: if two N say parts of one K, both are \"unsure\".

Noted now:
{}

Kept already:
{}

The messages:
{}",
                    list.join("\n"),
                    kept.join("\n"),
                    msgs.join("\n")
                );
                self.decisions_turn(w, &prompt, run, batch.len() * 25 + 30, &|_| {}, |v| {
                    let answers = v["items"].as_array().ok_or("no \"items\" list")?;
                    let mut out: Vec<(Mark, Is)> = Vec::new();
                    let mut bad = Vec::new();
                    let mut taken: HashSet<String> = HashSet::new();
                    for (n, (m, items)) in batch.iter().enumerate() {
                        let name = format!("N{}", n + 1);
                        let Some(a) = answers.iter().find(|a| a["n"].as_str().map(str::trim) == Some(&name)) else {
                            bad.push(format!("{name} has no answer"));
                            continue;
                        };
                        let k = items.iter().find(|i| a["k"].as_str().map(str::trim) == Some(&label(&i.id)));
                        out.push(((*m).clone(), match (a["is"].as_str(), k) {
                            (Some("different"), _) => Is::New(decisions::new_id()),
                            (Some("same"), Some(k)) if taken.insert(k.id.clone()) => if a["words"] == "N" { Is::Same(k.id.clone()) } else { Is::Less(k.id.clone()) },
                            (Some("same"), Some(k)) => {
                                bad.push(format!("{} is \"same\" for more than one", label(&k.id)));
                                continue;
                            }
                            (Some("unsure"), Some(k)) => Is::Maybe(decisions::new_id(), k.id.clone()),
                            _ => {
                                bad.push(format!("{name}: \"same\" or \"unsure\" with a k it may be, or \"different\""));
                                continue;
                            }
                        }));
                    }
                    if bad.is_empty() { Ok(out) } else { Err(bad.join("; ")) }
                })
                .await
            }));
        }
        use futures_util::StreamExt;
        for r in futures_util::stream::iter(jobs).buffered(4).collect::<Vec<_>>().await {
            for (m, is) in r? {
                // One decision taken by two marks of different turns: the second may be it, no more.
                out.push(match is {
                    Is::Same(id) | Is::Less(id) if !used.insert(id.clone()) => (m, Is::Maybe(decisions::new_id(), id)),
                    is => (m, is),
                });
            }
        }
        Ok(out)
    }

    /// What a later decision replaced or changed in part, among `marks` (`page` as it stands):
    /// only pairs with one of `from` in them. `tidying`: also pairs that say the same thing.
    /// Returns them, and how many turns across chapters failed and were left out.
    #[allow(clippy::too_many_arguments)]
    async fn decisions_replaced(&self, project: &str, w: &Writer, page: &Page, marks: &[Mark], labels: &Labels, said: &Said, from: &HashSet<&String>, also: Vec<decisions::Verdict>, tidying: bool, run: &Mutex<Run>, report: &(dyn Fn(f64) + Send + Sync)) -> Result<(Vec<decisions::Verdict>, usize), String> {
        let item = |m: &Mark| page.items.iter().find(|i| i.id == m.id);
        let human = |m: &Mark| item(m).is_some_and(|i| i.judged == Judged::Human);
        let chapter_of = |m: &Mark| -> String { item(m).map(|i| i.chapter.clone()).unwrap_or_default() };
        let open = |m: &Mark| from.contains(&m.id) || item(m).is_some_and(|i| i.status == Status::InForce);
        // In each chapter one of them is in, in the order they were made.
        let mut groups: Vec<(String, Vec<&Mark>)> = Vec::new();
        for m in marks.iter().filter(|m| open(m)) {
            let c = chapter_of(m);
            match groups.iter_mut().find(|(t, _)| *t == c) {
                Some((_, ms)) => ms.push(m),
                None => groups.push((c, vec![m])),
            }
        }
        groups.retain(|(_, ms)| ms.len() > 1 && ms.iter().any(|m| from.contains(&m.id)));
        let done = std::sync::atomic::AtomicUsize::new(0);
        // Chapters packed into a few turns (each turn costs its instructions again), a few turns at a time.
        let mut batches: Vec<Vec<(String, Vec<&Mark>)>> = Vec::new();
        for (title, ms) in &groups {
            let fits = batches.last().is_some_and(|b| b.iter().map(|(_, x)| x.len()).sum::<usize>() + ms.len() <= BATCH_MAX);
            if !fits {
                batches.push(Vec::new());
            }
            batches.last_mut().unwrap().push((title.clone(), ms.clone()));
        }
        let total = batches.len().max(1);
        type Job<'a> = std::pin::Pin<Box<dyn std::future::Future<Output = Result<Vec<decisions::Verdict>, String>> + Send + 'a>>;
        let mut jobs: Vec<Job> = Vec::new();
        for batch in &batches {
            let (done, human) = (&done, &human);
            jobs.push(Box::pin(async move {
                let r = self.decisions_judge(w, labels, batch, said, human, Some(page), tidying, run).await;
                let n = done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                report(0.5 * n as f64 / total as f64);
                r
            }));
        }
        let mut candidates = also;
        use futures_util::StreamExt;
        for r in futures_util::stream::iter(jobs).buffered(4).collect::<Vec<_>>().await {
            candidates.extend(r?);
        }
        // Across chapters: a later decision that drops or replaces a whole feature or way of
        // working is filed under its new subject, and the old one's decisions, in their own chapter,
        // were never set beside it ("no more board, a /Swarm spell" left the board's chapter standing).
        // Looked for both ways: a new one made before others (a recap written again) may be what they replaced.
        // Its own step: one that fails is left out (warned), the rest of the sorting out goes on.
        let every: Vec<&Mark> = marks.iter().filter(|m| open(m)).collect();
        let (ours, theirs): (Vec<&Mark>, Vec<&Mark>) = every.iter().partition(|m| from.contains(&m.id));
        let mut turns = sweep_batches(&every, &ours);
        if let Some(first) = ours.iter().map(|m| m.when).min() {
            let after: Vec<&Mark> = theirs.into_iter().filter(|m| m.when > first).collect();
            turns.extend(sweep_batches(&ours, &after).into_iter().filter(|(e, _)| !e.is_empty()));
        }
        let mut skipped = 0;
        let mut sweeps: Vec<Job> = Vec::new();
        for (e, l) in turns {
            let (chapter_of, human) = (&chapter_of, &human);
            sweeps.push(Box::pin(async move { self.decisions_sweep(w, labels, &e, &l, chapter_of, human, run).await }));
        }
        for r in futures_util::stream::iter(sweeps).buffered(4).collect::<Vec<_>>().await {
            match r {
                Ok(c) => candidates.extend(c),
                Err(e) => {
                    skipped += 1;
                    tracing::warn!(project, error = e, "decisions across chapters: a batch left out");
                }
            }
        }
        candidates.retain(|c| from.contains(&c.id) || from.contains(&c.by));
        report(0.6);
        // Each pair found, checked on its own against both messages: can the two hold at once?
        let verdicts = self.decisions_verify(w, labels, marks, candidates, said, tidying, run, &|p| report(0.6 + 0.4 * p)).await?;
        Ok((verdicts, skipped))
    }

    /// Tidy the Wiki (the human asked): each decision not read yet, or reworded since, against its
    /// messages; then all beside each other. See `decisions::tidy` for what is done with it.
    async fn decisions_tidy(&self, project: &str, chat: &str) -> Result<(), String> {
        let Some(page) = decisions::try_load(project)? else { return Ok(()) };
        let lost = |i: &Item| decisions::pending_of(i, &page.items).is_some_and(|p| p.kind == Unsure::ReplacerGone);
        let live: Vec<&Item> = page.items.iter().filter(|i| i.status == Status::InForce || lost(i)).collect();
        let open: Vec<&Item> = live.iter().filter(|i| !i.judged.settled() && (i.checked != i.version() || i.pending.is_some() || lost(i))).copied().collect();
        if open.is_empty() {
            return Ok(());
        }
        let started = std::time::Instant::now();
        let w = self.decisions_writer(chat).await?;
        self.emit(json!({ "t": "decisions_working", "project": project, "chat": chat, "model": w.model }));
        let run = Mutex::new(Run { model: w.model.clone(), ..Default::default() });
        let report = |pct: f64| self.emit(json!({ "t": "decisions_progress", "project": project, "chat": chat, "pct": pct }));
        let marks = in_order(live.iter().copied());
        let said = self.decisions_said(project, &marks);
        let labels = Labels::of(&marks);
        let mut t = self.decisions_check(&w, &labels, &open, &said, &run, &|p| report(p * 0.4)).await?;
        // Those to go are not set beside the others: they replace nothing.
        let going: HashSet<&String> = t.moves.iter().map(|m| &m.id).collect();
        let staying: Vec<Mark> = marks.iter().filter(|m| !going.contains(&m.id)).cloned().collect();
        let from: HashSet<&String> = open.iter().map(|i| &i.id).filter(|id| !going.contains(id)).collect();
        // One that may be another in other words: asked outright.
        let maybe: Vec<(&Item, String)> = open.iter().filter_map(|i| i.pending.as_ref().filter(|p| p.kind == Unsure::MaybeSame).and_then(|p| p.other.clone()).map(|o| (*i, o))).filter(|(i, o)| from.contains(&i.id) && staying.iter().any(|m| m.id == *o)).collect();
        let also = maybe.iter().map(|(i, o)| decisions::Verdict { id: o.clone(), by: i.id.clone(), ..Default::default() }).collect();
        let (verdicts, skipped) = self.decisions_replaced(project, &w, &page, &staying, &labels, &said, &from, also, true, &run, &|p| report(0.4 + p * 0.6)).await?;
        let version = |id: &str| page.items.iter().find(|i| i.id == id).map(Item::version).unwrap_or_default();
        let mut gone: HashSet<String> = HashSet::new();
        for v in verdicts.iter().filter(|v| v.same) {
            // The one noted as maybe the other goes; else the earlier, the later says it as it is now.
            let (out, stays) = if maybe.iter().any(|(i, o)| i.id == v.by && *o == v.id) { (&v.by, &v.id) } else { (&v.id, &v.by) };
            // Only for one that is sure itself: else what both say would be left with no one to say it.
            let sure = !t.unclear.iter().any(|(id, ..)| id == stays);
            if sure && !gone.contains(stays) && gone.insert(out.clone()) {
                t.moves.push(Move { id: out.clone(), why: v.why.clone(), by: Some(stays.clone()), v: version(out) });
            }
        }
        t.apart = maybe.iter().filter(|(i, _)| !gone.contains(&i.id)).map(|(i, _)| i.id.clone()).collect();
        // Out or replaced, not both: the pair that says it is the same wins.
        let answer = Answer { items: verdicts.into_iter().filter(|v| !v.same && !gone.contains(&v.id) && !gone.contains(&v.by)).collect(), ..Default::default() };
        let batch = decisions::new_id();
        let run = run.into_inner().unwrap();
        let (replaced, out, unsure, asked) = decisions::update(project, "tidy", &batch, |page| {
            let now = now_ms();
            let (replaced, out, unsure) = decisions::tidy(page, &t, &answer, &batch, now);
            page.built = now;
            page.log.push(decisions::LogLine { out, unsure, batch: batch.clone(), ..run.line("tidy", 0, replaced, skipped, started) });
            Ok((replaced, out, unsure, page.proposal.as_ref().map(|p| p.moves.len()).unwrap_or(0)))
        })?;
        tracing::info!(project, read = open.len(), replaced, out, unsure, asked, "Wiki tidied");
        Ok(())
    }

    /// Each decision read against the messages about it: does it hold from then on, was it for that
    /// once, was it never agreed to? One whose message can't be read is left as it is.
    async fn decisions_check(&self, w: &Writer, labels: &Labels, open: &[&Item], said: &Said, run: &Mutex<Run>, progress: &(dyn Fn(f64) + Send + Sync)) -> Result<Tidied, String> {
        let readable: Vec<&Item> = open.iter().filter(|i| said.contains_key(&(i.chat.clone(), i.at))).copied().collect();
        let words: std::collections::BTreeMap<(&str, u64), &String> = said.iter().map(|((c, n), s)| ((c.as_str(), *n), s)).collect();
        let batches: Vec<&[&Item]> = readable.chunks(CHECK_MAX).collect();
        let total = batches.len().max(1);
        let done = std::sync::atomic::AtomicUsize::new(0);
        type Job<'a> = std::pin::Pin<Box<dyn std::future::Future<Output = Result<Tidied, String>> + Send + 'a>>;
        let mut jobs: Vec<Job> = Vec::new();
        for batch in &batches {
            let (done, words) = (&done, &words);
            jobs.push(Box::pin(async move {
                let list: Vec<String> = batch
                    .iter()
                    .map(|i| {
                        let near: Vec<String> = about(words, &i.chat, i.at).into_iter().map(|(n, s)| format!("    {}#{n} {s}", if n == i.at { "▶ " } else { "" })).collect();
                        format!("{}: {}\n{}", labels.of_id(&i.id), i.words(), near.join("\n"))
                    })
                    .collect();
                let prompt = format!(
                    "Below are decisions kept in a project's Wiki: what holds from then on for everyone who works on it. Each is given with the \
messages around the one it was noted at (▶). Say of each whether it belongs there, judging only from those messages.

Answer with only a JSON object, nothing around it:
{{\"items\": [{{\"id\": \"#N\", \"is\": \"keep\", \"why\": \"…\"}}]}}

is, one of:
- \"keep\": the human decided it, asked for it or said yes to it, and it says how something is to be, work or be done from then on.
- \"once\": it was only for that moment, and tells no one anything about later work: run this now, publish this version, answer that \
question, try it again. What a feature does or looks like, and a rule for how to work, is never this, even if it is built already.
- \"not_agreed\": the messages show the human didn't decide it: an agent put it forward and the human didn't take it up, only asked \
about it, or turned it down.
- \"unclear\": the messages shown don't settle it.

Rules:
- Being moved out by mistake costs more than staying: \"once\" and \"not_agreed\" only when the messages plainly show it. In doubt \
between them and \"keep\", or when what the human answered to isn't shown, \"unclear\".
- One answer for every decision.
- why: one short sentence in the language of the decision, with the number of the message that shows it. Empty for \"keep\".

{}",
                    list.join("\n\n")
                );
                let r = self
                    .decisions_turn(w, &prompt, run, batch.len() * 35, &|_| {}, |v| {
                        let answers = v["items"].as_array().ok_or("no \"items\" list")?;
                        let mut t = Tidied::default();
                        let mut bad = Vec::new();
                        for i in batch.iter() {
                            let l = labels.of_id(&i.id);
                            let Some(a) = answers.iter().find(|a| labels.id(&a["id"]).as_ref() == Ok(&i.id)) else {
                                bad.push(format!("{l} has no answer"));
                                continue;
                            };
                            let why = a["why"].as_str().unwrap_or("").trim().to_string();
                            match a["is"].as_str() {
                                Some("keep") => t.kept.push((i.id.clone(), i.version())),
                                Some("unclear") => t.unclear.push((i.id.clone(), i.version(), why)),
                                Some("once" | "not_agreed") if numbers_in(&why).iter().any(|n| about(words, &i.chat, i.at).iter().any(|(m, _)| m == n)) => t.moves.push(Move { id: i.id.clone(), why, by: None, v: i.version() }),
                                Some("once" | "not_agreed") => bad.push(format!("{l}: why must name the message shown that says so, as #N")),
                                _ => bad.push(format!("{l}: is must be keep, once, not_agreed or unclear")),
                            }
                        }
                        if bad.is_empty() { Ok(t) } else { Err(bad.join("; ")) }
                    })
                    .await;
                progress((done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1) as f64 / total as f64);
                r
            }));
        }
        let mut all = Tidied::default();
        use futures_util::StreamExt;
        for r in futures_util::stream::iter(jobs).buffered(4).collect::<Vec<_>>().await {
            let t = r?;
            all.kept.extend(t.kept);
            all.unclear.extend(t.unclear);
            all.moves.extend(t.moves);
        }
        Ok(all)
    }

    /// Who sorts decisions out: a Claude agent on the model recaps are written on (Sonnet unless
    /// Settings say otherwise); with no Claude account, the recaps' writer on its model.
    pub(super) async fn decisions_writer(&self, chat: &str) -> Result<Writer, String> {
        let claude = self.accounts.list().into_iter().find(|a| a.kind == AgentKind::Claude && a.logged_in && a.expired.is_none());
        let on_claude = claude.and_then(|a| serde_json::from_value::<crate::workspace::Member>(json!({ "id": "decisions-writer", "kind": AgentKind::Claude, "alias": "", "account": a.id, "model": writer_model() })).ok());
        let mut m = match on_claude {
            Some(m) => m,
            None => self.writer_for(chat, None)?,
        };
        match (m.kind, writer_pick()) {
            (AgentKind::Claude, _) if m.model.is_none() => m.model = Some(writer_model()),
            (AgentKind::Codex, (AgentKind::Codex, Some(model))) => m.model = Some(model),
            _ => {}
        }
        let model = match m.kind {
            AgentKind::Claude => model_name(m.model.as_deref().unwrap_or(&writer_model())),
            AgentKind::Codex => m.model.clone().unwrap_or_else(|| "Codex".into()),
            AgentKind::Acp => return Err(tr!("recap.err.noWriter")),
        };
        Ok(Writer { m, model, env: self.env().await, dir: dirs::home_dir().unwrap_or_default().to_string_lossy().to_string() })
    }

    /// The start of the messages about each decision (by chat and number): from the recaps that
    /// hold them (read once each), and from the chat for those not put away.
    fn decisions_said(&self, project: &str, marks: &[Mark]) -> Said {
        let mut said = Said::new();
        let index = recaps::index(project);
        let chats: std::collections::BTreeSet<&str> = marks.iter().map(|m| m.chat.as_str()).collect();
        for chat in chats {
            let names = self.with_ws(chat, |ws| ws.names());
            let mut add = |m: &crate::workspace::Message| {
                if let Body::Text { text } = &m.body {
                    let who = if m.from == "you" { "human".to_string() } else { format!("@{}", names.get(&m.from).cloned().unwrap_or_default()) };
                    said.insert((chat.to_string(), m.seq), format!("{who}: {}", text.chars().take(ANSWERED).collect::<String>().replace('\n', " ")));
                }
            };
            let at: Vec<u64> = marks.iter().filter(|m| m.chat == chat).map(|m| m.at).collect();
            for r in index.iter().filter(|r| r.chat == chat && at.iter().any(|a| (r.from..=r.to).contains(a))) {
                if let Ok(msgs) = recaps::messages(project, r.id) {
                    msgs.iter().for_each(&mut add);
                }
            }
            self.with_ws(chat, |ws| ws.messages.iter().filter(|m| at.iter().any(|a| a.abs_diff(m.seq) <= NEARBY)).for_each(&mut add));
        }
        said
    }

    /// Every decision into chapters.
    async fn decisions_chapters_all(&self, w: &Writer, labels: &Labels, marks: &[Mark], run: &Mutex<Run>, progress: &(dyn Fn(f64) + Send + Sync)) -> Result<Chaptered, String> {
        let list: Vec<String> = marks.iter().map(|m| format!("{}: {}", labels.of_id(&m.id), m.text)).collect();
        let prompt = format!(
            "Below is every decision a project's chats' recaps marked, in the order they were made, each with its label.

Sort them into chapters: one subject each (a part of the product, a way of working), so that decisions about the same thing, \
including one that later changed another, sit in the same chapter. Answer with only a JSON object, nothing around it:
{{\"chapters\": [{{\"title\": \"…\", \"ids\": [\"#N\", …]}}], \"important\": [\"#N\", …]}}

Rules:
- important: the labels of those that would cost much if an agent missed them: data lost, permissions widened, \
compatibility broken, or how the product is built. Few: about one in ten.
- Every decision goes in exactly one chapter.
- At most {CHAPTER_MAX} decisions in a chapter: split a big subject into its parts. About one chapter per ten to twenty decisions.
- title: a few words in the language of the decisions.
- Order the chapters as a reader would want them, the most central first.

The decisions:
{}",
            list.join("\n")
        );
        let expect = marks.len() * 9 + 200;
        let ids: Vec<String> = marks.iter().map(|m| m.id.clone()).collect();
        self.decisions_turn(w, &prompt, run, expect, progress, |v| {
            let chapters = labels.chapters(v)?;
            let placed: Vec<&String> = chapters.iter().flat_map(|(_, ids)| ids).collect();
            let missing: Vec<String> = ids.iter().filter(|i| !placed.contains(i)).map(|i| labels.of_id(i)).collect();
            let big: Vec<String> = chapters.iter().filter(|(_, ids)| ids.len() > CHAPTER_MAX).map(|(t, ids)| format!("\"{t}\" has {}", ids.len())).collect();
            match (missing.is_empty(), big.is_empty()) {
                (true, true) => Ok((chapters, labels.list(&v["important"]))),
                _ => Err([
                    (!missing.is_empty()).then(|| format!("these are in no chapter: {}", missing.join(", "))),
                    (!big.is_empty()).then(|| format!("these chapters hold more than {CHAPTER_MAX}: {}; split them", big.join(", "))),
                ].into_iter().flatten().collect::<Vec<_>>().join("; ")),
            }
        })
        .await
    }

    /// The new decisions into the chapters there are, or new ones.
    async fn decisions_chapters_new(&self, w: &Writer, labels: &Labels, new: &[&Mark], old: &Page, run: &Mutex<Run>, progress: &(dyn Fn(f64) + Send + Sync)) -> Result<Chaptered, String> {
        // Each chapter with a few of its latest decisions in force, to know what it is about.
        let have: Vec<String> = old
            .chapters
            .iter()
            .map(|c| {
                let some: Vec<&str> = old.items.iter().rev().filter(|i| &i.chapter == c && i.status == Status::InForce).take(6).map(|i| i.text.as_str()).collect();
                format!("- {c}: {}", some.join(" / "))
            })
            .collect();
        let list: Vec<String> = new.iter().map(|m| format!("{}: {}", labels.of_id(&m.id), m.text)).collect();
        let prompt = format!(
            "A project's decisions are sorted into chapters (below, each with a few of its decisions). Put each new decision into the chapter \
it belongs to: keep to these chapters, and start a new one (a few words, in the language of the decisions) only when none of \
them fits at all; and say which of them are important: \
those that would cost much if an agent missed them (data lost, permissions widened, compatibility broken, or how the product is \
built), few of them. Answer with only a JSON object, nothing around it:
{{\"chapters\": [{{\"title\": \"…\", \"ids\": [\"#N\", …]}}], \"important\": [\"#N\", …]}}

The chapters:
{}

The new decisions:
{}",
            have.join("\n"),
            list.join("\n")
        );
        let ids: Vec<String> = new.iter().map(|m| m.id.clone()).collect();
        self.decisions_turn(w, &prompt, run, new.len() * 12 + 100, progress, |v| {
            let chapters = labels.chapters(v)?;
            let placed: Vec<&String> = chapters.iter().flat_map(|(_, ids)| ids).collect();
            let missing: Vec<String> = ids.iter().filter(|i| !placed.contains(i)).map(|i| labels.of_id(i)).collect();
            if missing.is_empty() { Ok((chapters, labels.list(&v["important"]))) } else { Err(format!("these are in no chapter: {}", missing.join(", "))) }
        })
        .await
    }

    /// Some chapters, each with its decisions in the order they were made: which a later one in
    /// the same chapter replaced.
    #[allow(clippy::too_many_arguments)]
    async fn decisions_judge(&self, w: &Writer, labels: &Labels, batch: &[(String, Vec<&Mark>)], said: &Said, human: &(dyn Fn(&Mark) -> bool + Sync), old: Option<&Page>, tidying: bool, run: &Mutex<Run>) -> Result<Vec<decisions::Verdict>, String> {
        let twice = if tidying { "\n- Name also a pair where the later one only says the same thing again (why: that it does)." } else { "" };
        let line = |m: &Mark| {
            let fixed = if human(m) {
                let s = old.and_then(|p| p.items.iter().find(|i| i.id == m.id)).map(|i| i.status).unwrap_or(Status::InForce);
                format!(" [set by the human: {}; don't answer for it]", serde_json::to_value(s).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default())
            } else {
                String::new()
            };
            let msg = said.get(&(m.chat.clone(), m.at)).map(|s| format!("\n    said: {}", s.chars().take(SAID).collect::<String>())).unwrap_or_default();
            format!("{}: {}{fixed}{msg}", labels.of_id(&m.id), m.text)
        };
        let sections: Vec<String> = batch.iter().map(|(t, ms)| format!("## {}\n{}", if t.is_empty() { "(no chapter)" } else { t }, ms.iter().map(|m| line(m)).collect::<Vec<_>>().join("\n"))).collect();
        let prompt = format!(
            "These are a project's decisions (from its chats), by chapter (each chapter one subject), in the order they were made, each with its label and the start of the message it was made at.

Find every one a later one in the same chapter may have changed, in whole or in part: reversed, taken the place of, or \
changed some of what it said, so that all or part of it no longer holds. Each pair you name is checked again on its own against \
both messages (whole, part or neither), so name any that may be one; leave out only pairs that plainly both hold in full (one \
only adds to the other, or is about another part of the same thing). \
Answer with only a JSON object, nothing around it:
{{\"items\": [{{\"id\": \"#N\", \"by\": \"#M\", \"why\": \"…\"}}]}}

Rules:
- Read each chapter in order: when the way something is done changes several times, each step replaces the one before; \
name the one right after it (by), not the last.
- by must be in the same chapter and come after it. Each was marked as a decision when its recap was written: don't judge whether it is one.
- why: one short sentence in the language of the decisions, saying what changed.
- Don't answer for one set by the human.{twice}

{}",
            sections.join("\n\n")
        );
        let known: Vec<Vec<(String, u64)>> = batch.iter().map(|(_, ms)| ms.iter().map(|m| (m.id.clone(), m.when)).collect()).collect();
        let fixed: Vec<String> = batch.iter().flat_map(|(_, ms)| ms.iter().filter(|m| human(m)).map(|m| m.id.clone())).collect();
        let n: usize = batch.iter().map(|(_, ms)| ms.len()).sum();
        self.decisions_turn(w, &prompt, run, n * 30 + 50, &|_| {}, |v| {
            let verdicts = labels.verdicts(v)?;
            // Each against its own chapter: one in another chapter is not one of those listed with it.
            let mut bad = Vec::new();
            for x in &verdicts {
                let own = known.iter().find(|k| k.iter().any(|(i, _)| *i == x.id)).cloned().unwrap_or_default();
                if let Err(e) = decisions::check(std::slice::from_ref(x), &own, &|id| labels.of_id(id)) {
                    bad.push(if own.iter().any(|(i, _)| *i == x.by) || !known.iter().flatten().any(|(i, _)| *i == x.by) { e } else { format!("{}: replaced by {}, which is in another chapter", labels.of_id(&x.id), labels.of_id(&x.by)) });
                }
            }
            if !bad.is_empty() {
                return Err(bad.join("; "));
            }
            Ok(verdicts.into_iter().filter(|x| !fixed.contains(&x.id)).collect())
        })
        .await
    }

    /// Pairs across chapters: one of `earlier` that one of `later` (marked in the list), filed under
    /// another subject, replaced. Pairs that break the rules are left out, not sent back: a run
    /// is not lost over this step.
    async fn decisions_sweep(&self, w: &Writer, labels: &Labels, earlier: &[&Mark], later: &[&Mark], chapter_of: &(dyn Fn(&Mark) -> String + Sync), human: &(dyn Fn(&Mark) -> bool + Sync), run: &Mutex<Run>) -> Result<Vec<decisions::Verdict>, String> {
        let is_later = |id: &str| later.iter().any(|m| m.id == id);
        let mut all: Vec<&Mark> = earlier.to_vec();
        for m in later {
            if !all.iter().any(|x| x.id == m.id) {
                all.push(m);
            }
        }
        all.sort_by_key(|m| m.when);
        let line = |m: &Mark| format!("{}{}: [{}] {}", if is_later(&m.id) { "* " } else { "" }, labels.of_id(&m.id), chapter_of(m), m.text);
        let prompt = format!(
            "These are a project's decisions (from its chats), in the order they were made, each with its label, its chapter (subject) \
in brackets, and what it says. Those starting with * are the ones to look from.

Find each one that a later decision with * in another chapter replaced: the later one dropped, stopped or took the place of a \
whole feature, screen or way of working (\"remove X\", \"no more X, Y instead\", \"X becomes Y\"), so what the earlier one says no \
longer holds. When a whole feature goes, name every decision about it that goes with it. Pairs in the same chapter are found \
elsewhere: name only pairs in different chapters. Each pair you name is checked again on its own against both messages. None \
is a fine answer. Answer with only a JSON object, nothing around it:
{{\"items\": [{{\"id\": \"#N\", \"by\": \"#M\", \"why\": \"…\"}}]}}

Rules:
- by is one with * and comes after id.
- why: one short sentence in the language of the decisions, saying what changed.

{}",
            all.iter().map(|m| line(m)).collect::<Vec<_>>().join("\n")
        );
        let mark = |id: &str| all.iter().find(|m| m.id == id).copied();
        self.decisions_turn(w, &prompt, run, 1500, &|_| {}, |v| {
            let verdicts = labels.verdicts(v)?;
            Ok(verdicts.into_iter().filter(|x| mark(&x.id).zip(mark(&x.by)).is_some_and(|(a, b)| sweep_pair(a, b, is_later(&b.id), &chapter_of, &human))).collect())
        })
        .await
    }

    /// The pairs found (`candidates`: the earlier, the later), each checked against both messages
    /// whole: those that can't both hold are what was replaced. One replaced by several: by the first.
    #[allow(clippy::too_many_arguments)]
    async fn decisions_verify(&self, w: &Writer, labels: &Labels, marks: &[Mark], candidates: Vec<decisions::Verdict>, said: &Said, tidying: bool, run: &Mutex<Run>, progress: &(dyn Fn(f64) + Send + Sync)) -> Result<Vec<decisions::Verdict>, String> {
        let same = if tidying { "- \"same\": both say the same thing just as fully: whichever of the two is dropped, nothing is lost. When one has a detail the other leaves out, or only points to it (\"do number 2 first\"), it is \"none\".\n" } else { "" };
        let mark = |id: &str| marks.iter().find(|m| m.id == id);
        let mut pairs: Vec<decisions::Verdict> = Vec::new();
        for c in candidates {
            if !pairs.iter().any(|p| p.id == c.id && p.by == c.by) && mark(&c.id).is_some() && mark(&c.by).is_some() {
                pairs.push(c);
            }
        }
        // Each with the messages around the one it was made at: a reply's "好" says nothing alone.
        let side = |m: &Mark| {
            let near: Vec<String> = (m.at.saturating_sub(AROUND)..=m.at + AROUND).filter_map(|n| said.get(&(m.chat.clone(), n)).map(|s| format!("    {}#{n} {}", if n == m.at { "▶ " } else { "" }, cut(s, VERIFY_SAID)))).collect();
            format!("{}: {}\n{}", labels.of_id(&m.id), m.text, if near.is_empty() { "    —".to_string() } else { near.join("\n") })
        };
        let batches: Vec<&[decisions::Verdict]> = pairs.chunks(VERIFY_MAX).collect();
        let total = batches.len().max(1);
        let done = std::sync::atomic::AtomicUsize::new(0);
        type Job<'a> = std::pin::Pin<Box<dyn std::future::Future<Output = Result<Vec<decisions::Verdict>, String>> + Send + 'a>>;
        let mut jobs: Vec<Job> = Vec::new();
        for batch in &batches {
            let (done, side) = (&done, &side);
            let mark = &mark;
            jobs.push(Box::pin(async move {
                let listed: Vec<String> = batch.iter().enumerate().map(|(n, p)| format!("Pair {}:\n  earlier {}\n  later {}", n + 1, side(mark(&p.id).unwrap()), side(mark(&p.by).unwrap()))).collect();
                let prompt = format!(
                    "Each pair below is two decisions of a project (made in its chats), an earlier and a later one, each with the message it was made at.

For each pair, say how much of the earlier one the later changed (change), judging only from the messages:
- \"full\": the earlier no longer holds at all: the later reverses it, or the whole thing it is about was changed or removed.
- \"partial\": some part of the earlier no longer holds; the rest still does.
- \"none\": both hold at once: the later only adds a detail, narrows it, gives another way to the same thing, or is about \
another part or another thing.
{same}Be strict: \"full\" only when nothing of the earlier is left. Answer with only a JSON object, nothing around it:
{{\"pairs\": [{{\"n\": 1, \"change\": \"partial\", \"why\": \"…\"}}]}}

Rules:
- One answer per pair, by its number.
- why: one short sentence in the language of the decisions: what changed, or why both hold.

{}",
                    listed.join("\n\n")
                );
                let r = self
                    .decisions_turn(w, &prompt, run, batch.len() * 60, &|_| {}, |v| {
                        let mut out = Vec::new();
                        let answers = v["pairs"].as_array().ok_or("no \"pairs\" list")?;
                        let mut missing = Vec::new();
                        for (n, p) in batch.iter().enumerate() {
                            match answers.iter().find(|a| a["n"].as_u64() == Some(n as u64 + 1)) {
                                Some(a) if matches!(a["change"].as_str(), Some("full" | "partial")) || (tidying && a["change"] == "same") => out.push(decisions::Verdict { id: p.id.clone(), by: p.by.clone(), why: a["why"].as_str().unwrap_or(&p.why).to_string(), partial: a["change"] == "partial", same: a["change"] == "same" }),
                                Some(a) if a["change"] == "none" => {}
                                _ => missing.push((n + 1).to_string()),
                            }
                        }
                        if missing.is_empty() { Ok(out) } else { Err(format!("no \"full\", \"partial\" or \"none\" for pairs {}", missing.join(", "))) }
                    })
                    .await;
                let n = done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                progress(n as f64 / total as f64);
                r
            }));
        }
        let mut out: Vec<decisions::Verdict> = Vec::new();
        use futures_util::StreamExt;
        for r in futures_util::stream::iter(jobs).buffered(4).collect::<Vec<_>>().await {
            for v in r? {
                // Replaced whole: by the first that did. Changed in part: by each that did.
                let at = |id: &str| mark(id).map(|m| m.when).unwrap_or(u64::MAX);
                if v.partial || v.same {
                    out.push(v);
                    continue;
                }
                match out.iter_mut().find(|x| x.id == v.id && !x.partial && !x.same) {
                    Some(x) if at(&v.by) < at(&x.by) => *x = v,
                    Some(_) => {}
                    None => out.push(v),
                }
            }
        }
        Ok(out)
    }

    /// One question to the writer, its answer read by `read` and sent back with what is wrong
    /// until it fits; what it used added to `run`.
    pub(super) async fn decisions_turn<T>(&self, w: &Writer, prompt: &str, run: &Mutex<Run>, expect: usize, progress: &(dyn Fn(f64) + Send + Sync), read: impl Fn(&Value) -> Result<T, String>) -> Result<T, String> {
        let shown_at = Mutex::new(std::time::Instant::now() - std::time::Duration::from_secs(1));
        let streamed = |chars: usize| {
            let mut at = shown_at.lock().unwrap();
            if at.elapsed() >= std::time::Duration::from_millis(300) {
                *at = std::time::Instant::now();
                progress((chars as f64 / expect.max(1) as f64).min(0.95));
            }
        };
        let mut ask = prompt.to_string();
        let mut fork: Option<String> = None;
        let mut last = String::new();
        for _ in 0..WRITE_TRIES {
            let start = fork.as_deref().map_or(Start::Fresh, Start::Resume);
            let turn = async {
                match w.m.kind {
                    AgentKind::Claude => super::threads::claude_turn(&w.env, &self.accounts, &w.m, start, &w.dir, &ask, Some(super::threads::Watch::Chars(&streamed))).await,
                    AgentKind::Codex => super::threads::codex_turn(&w.env, &self.accounts, &w.m, start, &w.dir, &ask, None).await,
                    AgentKind::Acp => Err(tr!("recap.err.noWriter")),
                }
            };
            let (text, sid) = tokio::time::timeout(WRITE_TIMEOUT, turn).await.map_err(|_| tr!("recap.err.timeout", min = WRITE_TIMEOUT.as_secs() / 60))??;
            if let Some(u) = super::threads::take_usage(&sid) {
                let mut r = run.lock().unwrap();
                r.input += u.input;
                r.output += u.output;
                r.cost_usd = Some(r.cost_usd.unwrap_or(0.0) + u.cost_usd.unwrap_or(0.0));
            }
            fork = Some(sid);
            last = match json_of(&text).and_then(|v| read(&v)) {
                Ok(t) => return Ok(t),
                Err(e) => e,
            };
            tracing::info!(why = last, "decisions answer sent back");
            ask = format!("That doesn't fit: {last}. Fix it and answer again with the whole JSON object only.");
        }
        Err(last)
    }

    /// A chat's decisions as the views show them: each with its state (all in force, unjudged,
    /// before it was ever sorted out), whether that is out of date, and whether it is being done.
    pub fn decisions_view(&self, project: &str, chat: &str) -> Value {
        let (marks, reach) = decisions::marks(project);
        let trouble = decisions::try_load(project).err();
        let page = decisions::load(project);
        // (Recaps with no decisions since: nothing to take in, it only goes further next time.)
        let stale = !decisions::fresh(page.as_ref(), &marks).is_empty();
        let titles: std::collections::HashMap<u64, String> = recaps::index(project).into_iter().map(|r| (r.id, recaps_name(&r))).collect();
        let labels = chat_labels(project);
        let all = current_items(project, &marks, page.as_ref());
        let evs = decisions::events(project);
        let cited = self.cited_all(project, &all);
        let counts = decisions::counts(&all, &evs, &cited);
        let sorted = page.is_some();
        let gone = self.messages_gone(project, &all);
        let items: Vec<Value> = all
            .iter()
            .map(|i| {
                json!({
                    "id": i.id, "at": i.at, "recap": i.recap, "recap_title": titles.get(&i.recap), "chat": i.chat, "chat_label": labels.get(&i.chat), "text": i.words(), "rewritten": i.rewritten.is_some(),
                    "status": sorted.then_some(i.status), "by": i.by, "why": i.why, "partly": i.partly, "judged": sorted.then_some(i.judged), "chapter": i.chapter,
                    "important": i.important, "added": i.id.starts_with("m.") || i.id.starts_with("p."), "stats": counts.get(&i.id),
                    "pending": decisions::pending_of(i, &all), "history": i.history, "offer": i.offer, "gone": gone.contains(&(i.chat.clone(), i.at)),
                })
            })
            .collect();
        // The last week, all decisions together.
        let week = now_ms().saturating_sub(7 * 86_400_000);
        let recent = |k: &[&str]| evs.iter().filter(|e| e.time >= week && k.contains(&e.kind.as_str())).count();
        let used_week = cited.iter().filter(|(c, at, t)| *t >= week && all.iter().any(|i| i.at == *at && i.chat == *c)).count();
        let chats: HashSet<&str> = reach.keys().map(String::as_str).chain(std::iter::once(chat)).collect();
        let doubts_week: usize = chats.iter().map(|c| self.with_ws(c, |ws| ws.doubts.iter().filter(|d| d.time >= week).count())).sum();
        let working = busy(|on, _| on.contains(project));
        json!({
            "t": "decisions", "project": project, "chat": chat, "items": items,
            "upto": page.as_ref().map(|p| p.reach.get(chat).copied().unwrap_or(0)), "recaps_upto": reach.get(chat).copied().unwrap_or(0),
            "chats": reach.keys().map(|c| json!({ "chat": c, "label": labels.get(c), "upto": page.as_ref().and_then(|p| p.reach.get(c)), "recaps_upto": reach.get(c) })).collect::<Vec<_>>(),
            "built": page.as_ref().map(|p| p.built), "stale": stale, "sorted": page.is_some(), "working": working,
            "chapters": page.as_ref().map(|p| p.chapters.clone()).unwrap_or_default(), "terms": terms(project),
            "sorted_recaps": sorted_recaps(project, page.as_ref()),
            "week": { "found": recent(&["found"]), "opened": recent(&["opened"]), "used": used_week, "doubts": doubts_week, "fixed": decisions::fixes(project).iter().filter(|f| f.time >= week).count() },
            // Not read against its messages by a tidying yet.
            "unread": all.iter().filter(|i| i.status == Status::InForce && !i.judged.settled() && i.checked != i.version()).count(),
            "proposal": page.as_ref().and_then(|p| p.proposal.clone()), "trouble": trouble,
            "log": page.map(|p| p.log).unwrap_or_default(),
        })
    }

    /// The messages (chat, number) of these decisions that are nowhere any more: their recap or
    /// chat was deleted. The decisions stay.
    fn messages_gone(&self, project: &str, items: &[Item]) -> HashSet<(String, u64)> {
        let index = recaps::index(project);
        let out: Vec<&Item> = items.iter().filter(|i| !index.iter().any(|r| r.chat == i.chat && (r.from..=r.to).contains(&i.at))).collect();
        out.into_iter().filter(|i| !self.with_ws(&i.chat, |ws| ws.messages.iter().any(|m| m.seq == i.at))).map(|i| (i.chat.clone(), i.at)).collect()
    }

    /// The human changes the Wiki: `f` on it as it is, then it is shown again.
    fn wiki_change<T>(self: &Arc<Self>, project: &str, chat: &str, batch: &str, f: impl FnOnce(&mut Page) -> Result<T, String>) -> Result<T, String> {
        let out = decisions::update(project, "human", batch, f)?;
        self.emit(json!({ "t": "decisions_changed", "project": project, "chat": chat }));
        Ok(out)
    }

    /// Take or leave the words a recap written again has for a decision the human set.
    pub fn decisions_offer(self: &Arc<Self>, project: &str, chat: &str, id: &str, take: bool) -> Result<(), String> {
        self.wiki_change(project, chat, "", |page| decisions::answer_offer(page, id, take, now_ms()))
    }

    /// The human's answer to what a tidying would move out: those of `ids` go (none: none do).
    pub fn decisions_proposal(self: &Arc<Self>, project: &str, chat: &str, ids: &[String]) -> Result<(), String> {
        // With the tidying's own changes, so undoing it takes these back too.
        let batch = decisions::try_load(project)?.and_then(|p| p.proposal).map(|p| p.batch).ok_or_else(|| tr!("wiki.err.noBatch"))?;
        self.wiki_change(project, chat, &batch, |page| Ok(decisions::answer_proposal(page, ids))).map(|_| ())
    }

    /// Undo a tidying whole. What was changed again since stays, and is told.
    pub fn decisions_undo(self: &Arc<Self>, project: &str, chat: &str, batch: &str) -> Result<(), String> {
        let left = decisions::undo(project, batch)?;
        self.emit(json!({ "t": "decisions_undone", "project": project, "chat": chat, "left": left }));
        self.emit(json!({ "t": "decisions_changed", "project": project, "chat": chat }));
        Ok(())
    }

    /// The agents' messages citing a message by its number: (the number, when), from the chat and
    /// its recaps (read once per recap: they don't change once put away). Only numbers that are
    /// some decision's are kept by whoever counts them.
    pub(super) fn cited(&self, project: &str, chat: &str) -> Vec<(u64, u64)> {
        static PUT_AWAY: Mutex<Option<std::collections::HashMap<(String, u64, usize), Vec<(u64, u64)>>>> = Mutex::new(None);
        // Each number once per turn of an agent: citing it again in the same answer is the same use.
        let refs = |ms: &[crate::workspace::Message]| -> Vec<(u64, u64)> {
            let mut out = Vec::new();
            let mut turn: std::collections::HashMap<&str, (usize, Vec<u64>)> = std::collections::HashMap::new();
            for (k, m) in ms.iter().enumerate() {
                if m.from == "you" || m.from == "system" {
                    continue;
                }
                let t = turn.entry(m.from.as_str()).or_insert((k, Vec::new()));
                if m.turn {
                    *t = (k, Vec::new());
                }
                let Body::Text { text } = &m.body else { continue };
                for n in numbers_in(text).into_iter().filter(|n| *n < m.seq) {
                    if !t.1.contains(&n) {
                        t.1.push(n);
                        out.push((n, m.ts));
                    }
                }
            }
            out
        };
        let mut out: Vec<(u64, u64)> = self.with_ws(chat, |ws| refs(&ws.messages));
        let recs = self.with_ws(chat, |ws| ws.recaps.iter().filter(|r| !r.deleted).map(|r| r.id).collect::<Vec<_>>());
        for id in recs {
            let Ok(msgs) = recaps::messages(project, id) else { continue };
            let key = (project.to_string(), id, msgs.len());
            let mut cache = PUT_AWAY.lock().unwrap();
            let cache = cache.get_or_insert_with(Default::default);
            out.extend(cache.entry(key).or_insert_with(|| refs(&msgs)).iter().copied());
        }
        out
    }

    /// `cited` for every chat with a decision among `items`: (the chat, number, when).
    pub(super) fn cited_all(&self, project: &str, items: &[Item]) -> Cited {
        let chats: std::collections::BTreeSet<&str> = items.iter().map(|i| i.chat.as_str()).collect();
        chats.into_iter().flat_map(|c| self.cited(project, c).into_iter().map(move |(n, t)| (c.to_string(), n, t))).collect()
    }

    /// The chat's project, from its recaps, else its session (a new chat reads the Wiki its
    /// project's other chats made); none with no recaps in it: it has no Wiki.
    /// The Wiki in numbers, for the memory index: its chapters, its decisions in force, and when
    /// the newest of them was made (ms). None without a Wiki.
    pub(crate) fn wiki_counts(&self, chat: &str) -> Option<(usize, usize, u64)> {
        let project = self.wiki_project(chat)?;
        let (marks, _) = decisions::marks(&project);
        let page = decisions::load(&project);
        let all: Vec<Item> = current_items(&project, &marks, page.as_ref()).into_iter().filter(|i| !retired(i)).collect();
        if all.is_empty() {
            return None;
        }
        Some((page.as_ref().map(|p| p.chapters.len()).unwrap_or(0), all.len(), all.iter().map(|i| i.when).max().unwrap_or(0)))
    }

    pub(super) fn wiki_project(&self, chat: &str) -> Option<String> {
        self.with_ws(chat, |ws| ws.recaps.iter().find(|r| !r.deleted).map(|r| r.project.clone()))
            .or_else(|| self.project_lookup.get().and_then(|f| f(chat)).map(|p| p.id).filter(|p| !p.is_empty() && (!recaps::index(p).is_empty() || decisions::load(p).is_some())))
    }

    /// `chat_read` gave back these messages of the chat (a few: looked up, not read through): the
    /// decisions made at them were opened.
    pub fn decisions_opened(&self, chat: &str, member: &str, seen: &[u64]) {
        if seen.is_empty() || seen.len() > OPENED_SPAN {
            return;
        }
        let Some(project) = self.wiki_project(chat) else { return };
        let (marks, _) = decisions::marks(&project);
        let page = decisions::load(&project);
        let now = now_ms();
        let evs: Vec<decisions::Event> = current_items(&project, &marks, page.as_ref())
            .into_iter()
            .filter(|i| i.chat == chat && seen.contains(&i.at))
            .map(|i| decisions::Event { time: now, kind: "opened".into(), id: i.id.clone(), by: member.into(), v: i.version() })
            .collect();
        decisions::log(&project, chat, &evs);
    }

    /// The `wiki_read` MCP tool.
    pub fn wiki_tool(&self, chat: &str, member: &str, args: &Value) -> Result<String, String> {
        let Some(project) = self.wiki_project(chat) else { return Ok("This project has no Wiki yet: it is made from its chats' recaps.".into()) };
        let (marks, reach) = decisions::marks(&project);
        let upto = reach.get(chat).copied().unwrap_or(0);
        let page = decisions::load(&project);
        let all: Vec<Item> = current_items(&project, &marks, page.as_ref()).into_iter().filter(|i| !retired(i)).collect();
        if all.is_empty() {
            return Ok("This project's recaps mark no decisions yet.".into());
        }
        let names = chat_labels(&project);
        let facts = Facts::of(&project, &all);
        let line = |i: &Item| line(i, &all, chat, &project, &names, &facts);
        let chapters: Vec<String> = page.as_ref().map(|p| p.chapters.clone()).unwrap_or_default();
        let chapter_of = |i: &Item| if chapters.contains(&i.chapter) { i.chapter.clone() } else { String::new() };
        // A chapter all of whose decisions a later one may have changed: likely gone as a whole (said by its title).
        let gone = |c: &str| {
            let these: Vec<&Item> = all.iter().filter(|i| chapter_of(i) == c).collect();
            these.len() >= GONE_MIN && these.iter().all(|i| i.status == Status::Replaced)
        };
        let gone_note = |c: &str| if gone(c) { " (every decision here may have been changed by a later one: likely dropped as a whole)" } else { "" };
        let low = |s: &str| s.to_lowercase();
        let want = args["chapter"].as_str().map(str::trim).filter(|c| !c.is_empty());
        let glossary = crate::memory::terms(&project);
        // A term: what it means, its other names, and the decisions that name it under any of them.
        let mut head = String::new();
        let term_q = match args["term"].as_str().map(str::trim).filter(|t| !t.is_empty()) {
            Some(t) => {
                let lt = low(t);
                let names = |x: &crate::recaps::Term| std::iter::once(&x.name).chain(x.aliases.iter()).map(|n| low(n)).collect::<Vec<_>>();
                let found = glossary.iter().find(|x| names(x).contains(&lt)).or_else(|| glossary.iter().find(|x| names(x).iter().any(|n| n.contains(&lt))));
                let Some(x) = found.filter(|_| t != "?") else {
                    let all: Vec<String> = glossary.iter().map(|x| if x.aliases.is_empty() { x.name.clone() } else { format!("{} ({})", x.name, x.aliases.join(", ")) }).collect();
                    let no = if t == "?" { String::new() } else { format!("No term \"{t}\". ") };
                    return Ok(format!("{no}The project's terms: {}.", all.join("; ")));
                };
                head = format!("# Term: {}{}\n{}\n\n", x.name, if x.aliases.is_empty() { String::new() } else { format!(" (also: {})", x.aliases.join(", ")) }, x.desc);
                Some(std::iter::once(x.name.clone()).chain(x.aliases.iter().cloned()).collect::<Vec<_>>().join(" "))
            }
            None => None,
        };
        let query = term_q.or_else(|| args["query"].as_str().map(str::trim).filter(|q| !q.is_empty()).map(str::to_string));
        let picked: Vec<&Item> = match (want, query.as_deref()) {
            (Some(c), _) => all.iter().filter(|i| low(&chapter_of(i)).contains(&low(c)) || (c == "Other" && chapter_of(i).is_empty())).collect(),
            // Keywords, any of which may match, each under the glossary's other names for it (推送 ↔
            // push); those matching more of them kept first, then shown in the order made.
            (None, Some(q)) => {
                let docs: Vec<(String, String, u64)> = all.iter().map(|i| (i.words().to_string(), i.chapter.clone(), i.at)).collect();
                let mut hit = crate::memory::rank(q, &glossary, &docs);
                hit.truncate(WIKI_FOUND);
                hit.sort();
                hit.into_iter().map(|n| &all[n]).collect()
            }
            (None, None) => {
                let mut order = chapters.clone();
                order.push(String::new());
                let dir: Vec<String> = order
                    .iter()
                    .filter_map(|c| {
                        let n = all.iter().filter(|i| &chapter_of(i) == c).count();
                        (n > 0).then(|| format!("- {} — {n} decisions{}", if c.is_empty() { "Other" } else { c }, gone_note(c)))
                    })
                    .collect();
                // How many terms only: this goes into every agent's first turn.
                let terms = if glossary.is_empty() { String::new() } else { format!("\nAnd {} terms: `term` with one's name reads it with the decisions that name it, `term: \"?\"` lists them.", glossary.len()) };
                return Ok(format!("The project Wiki's chapters (this chat's decisions up to #{upto}, and its other chats'); read one with chapter:\n{}{terms}", dir.join("\n")));
            }
        };
        if picked.is_empty() {
            return Ok(format!("{head}No decision there. The chapters: {}.", chapters.join(", ")));
        }
        let now = now_ms();
        let evs: Vec<decisions::Event> = picked.iter().map(|i| decisions::Event { time: now, kind: "found".into(), id: i.id.clone(), by: member.into(), v: i.version() }).collect();
        decisions::log(&project, chat, &evs);
        let mut out = Vec::new();
        let mut last = None;
        for i in &picked {
            let c = chapter_of(i);
            if last.as_ref() != Some(&c) {
                out.push(format!("## {}{}", if c.is_empty() { "Other" } else { &c }, gone_note(&c)));
                last = Some(c);
            }
            out.push(line(i));
        }
        Ok(format!(
            "{head}{}\n(In the order they were made: when two clash, the later holds. Read a decision's message before you rely on its details: one of this chat with chat_read, one of another chat in its recap with knowledge_read.)",
            out.join("\n")
        ))
    }

    /// The human sets a decision's state (`status` None: back to the agent's judging).
    pub fn decisions_set(self: &Arc<Self>, project: &str, chat: &str, id: &str, status: Option<&str>, by: Option<String>) -> Result<(), String> {
        let (marks, _) = decisions::marks(project);
        let status = match status {
            Some(s) => Some(Status::parse(s).ok_or("not a state")?),
            None => None,
        };
        self.wiki_change(project, chat, "", |page| {
            let id = decisions::adopt(page, &marks, id, now_ms())?;
            decisions::set(page, &id, status, by)
        })
    }
}

/// Messages citing a message by its number: (the chat, the number, when).
pub(super) type Cited = Vec<(String, u64, u64)>;

/// The start of each decision's message, by its chat and number.
type Said = std::collections::HashMap<(String, u64), String>;

fn cut(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// The messages with words about #`at`: the three before it, it and the two after. (By their
/// numbers alone, an agent's tool calls between leave nothing of what was answered.)
fn about(said: &std::collections::BTreeMap<(&str, u64), &String>, chat: &str, at: u64) -> Vec<(u64, String)> {
    let before: Vec<_> = said.range((chat, 0)..(chat, at)).rev().take(3).collect();
    let mut out: Vec<(u64, String)> = Vec::new();
    for (k, ((_, n), s)) in before.into_iter().enumerate() {
        // The last of an agent's before it is what it answers.
        out.push((*n, cut(s, if k == 0 { ANSWERED } else { VERIFY_SAID })));
    }
    out.reverse();
    out.extend(said.range((chat, at)..=(chat, u64::MAX)).take(3).map(|((_, n), s)| (*n, cut(s, VERIFY_SAID))));
    out
}

/// Each chat's name, as its latest recap has it.
pub(super) fn chat_labels(project: &str) -> std::collections::HashMap<String, String> {
    recaps::index(project).into_iter().filter(|r| !r.chat_label.is_empty()).map(|r| (r.chat, r.chat_label)).collect()
}

/// The recaps the Wiki was sorted out from as they are now: summed up, within how far it goes in
/// their chat, and every decision they mark on it as marked.
fn sorted_recaps(project: &str, page: Option<&Page>) -> Vec<u64> {
    let Some(page) = page else { return Vec::new() };
    let (marks, _) = decisions::marks(project);
    recaps::index(project)
        .into_iter()
        .filter(|r| r.summarized() && r.to <= page.reach.get(&r.chat).copied().unwrap_or(0))
        .filter(|r| marks.iter().filter(|m| m.recap == r.id).all(|m| page.seen.contains_key(&m.key())))
        .map(|r| r.id)
        .collect()
}

/// The project's terms, from its recaps' glossaries: one per name (any case), told as the latest
/// recap that has it tells it, with every recap it comes up in and where.
fn terms(project: &str) -> Vec<Value> {
    let mut rs: Vec<recaps::Recap> = recaps::index(project).into_iter().filter(|r| r.summarized()).collect();
    rs.sort_by_key(|r| r.start);
    // (name, description, recaps, where: (recap, message)).
    let mut out: Vec<(String, String, Vec<u64>, Vec<(u64, u64)>)> = Vec::new();
    for r in &rs {
        for t in &r.draft.glossary {
            let at: Vec<(u64, u64)> = t.sources.iter().filter_map(|x| x.rsplit(':').next()?.parse().ok()).map(|n| (r.id, n)).collect();
            match out.iter_mut().find(|x| x.0.to_lowercase() == t.name.to_lowercase()) {
                Some(x) => {
                    if !t.desc.trim().is_empty() {
                        x.1 = t.desc.clone();
                    }
                    if !x.2.contains(&r.id) {
                        x.2.push(r.id);
                    }
                    x.3.extend(at);
                }
                None => out.push((t.name.clone(), t.desc.clone(), vec![r.id], at)),
            }
        }
    }
    // Those that come up most, first.
    out.sort_by(|a, b| b.3.len().cmp(&a.3.len()).then(b.2.len().cmp(&a.2.len())));
    let other = crate::memory::terms(project);
    let aliases = |name: &str| other.iter().find(|t| t.name.to_lowercase() == name.to_lowercase()).map(|t| t.aliases.clone()).unwrap_or_default();
    out.into_iter().map(|(name, desc, recaps, at)| json!({ "aliases": aliases(&name), "name": name, "desc": desc, "recaps": recaps, "sources": at.iter().map(|(r, n)| json!({ "recap": r, "at": n })).collect::<Vec<_>>() })).collect()
}

fn recaps_name(r: &recaps::Recap) -> String {
    if r.draft.title.is_empty() {
        format!("#{}–#{}", r.from, r.to)
    } else {
        r.draft.title.clone()
    }
}

fn json_of(text: &str) -> Result<Value, String> {
    let (a, b) = (text.find('{').ok_or("no JSON object")?, text.rfind('}').ok_or("no JSON object")?);
    serde_json::from_str(&text[a..=b]).map_err(|e| format!("not the JSON object asked for ({e})"))
}

/// What the writer is shown for each decision: its message, with a letter when the message holds
/// more than one (#2131a, #2131b); read back into ids.
struct Labels(Vec<(String, String)>);

impl Labels {
    fn of(marks: &[Mark]) -> Labels {
        let mut out = Vec::new();
        for m in marks {
            let same: Vec<&Mark> = marks.iter().filter(|x| x.at == m.at).collect();
            let label = if same.len() == 1 { format!("#{}", m.at) } else { format!("#{}{}", m.at, (b'a' + same.iter().position(|x| x.id == m.id).unwrap() as u8) as char) };
            out.push((m.id.clone(), label));
        }
        Labels(out)
    }
    /// The ids of a list of labels, those it can read.
    fn list(&self, v: &Value) -> Vec<String> {
        v.as_array().map(|a| a.iter().filter_map(|l| self.id(l).ok()).collect()).unwrap_or_default()
    }
    fn of_id(&self, id: &str) -> String {
        self.0.iter().find(|(i, _)| i == id).map(|(_, l)| l.clone()).unwrap_or_else(|| id.to_string())
    }
    /// The id of a label as the writer wrote it ("#12", "12", "#12b").
    fn id(&self, label: &Value) -> Result<String, String> {
        let raw = match label {
            Value::Number(n) => n.to_string(),
            Value::String(s) => s.trim().to_string(),
            _ => return Err(format!("{label} is not a label like \"#12\"")),
        };
        let l = if raw.starts_with('#') { raw.clone() } else { format!("#{raw}") };
        self.0.iter().find(|(_, x)| *x == l).map(|(i, _)| i.clone()).ok_or_else(|| format!("{raw} is not one of the decisions listed"))
    }
    fn chapters(&self, v: &Value) -> Result<Vec<(String, Vec<String>)>, String> {
        let mut out = Vec::new();
        let mut bad = Vec::new();
        for c in v["chapters"].as_array().ok_or("no \"chapters\" list")? {
            let title = c["title"].as_str().unwrap_or("").trim().to_string();
            if title.is_empty() {
                bad.push("a chapter has no title".to_string());
            }
            let mut ids = Vec::new();
            for l in c["ids"].as_array().map(|a| a.as_slice()).unwrap_or_default() {
                match self.id(l) {
                    Ok(i) if !out.iter().any(|(_, x): &(String, Vec<String>)| x.contains(&i)) && !ids.contains(&i) => ids.push(i),
                    Ok(_) => {}
                    Err(e) => bad.push(e),
                }
            }
            out.push((title, ids));
        }
        if bad.is_empty() { Ok(out) } else { Err(bad.join("; ")) }
    }
    fn verdicts(&self, v: &Value) -> Result<Vec<decisions::Verdict>, String> {
        let mut out = Vec::new();
        for x in v["items"].as_array().map(|a| a.as_slice()).unwrap_or_default() {
            out.push(decisions::Verdict { id: self.id(&x["id"])?, by: self.id(&x["by"])?, why: x["why"].as_str().unwrap_or("").to_string(), ..Default::default() });
        }
        Ok(out)
    }
}

/// The project's decisions as they stand: the Wiki's, each with the recap that holds its message
/// now (0: none does); and the recaps' marks not taken in yet, in force meanwhile. One of those
/// made where the Wiki has a decision no recap marks any more is likely that one in other words:
/// not shown twice, it waits.
pub(super) fn current_items(project: &str, marks: &[Mark], page: Option<&Page>) -> Vec<Item> {
    let index = recaps::index(project);
    let holds = |i: &Item| index.iter().find(|r| r.chat == i.chat && (r.from..=r.to).contains(&i.at)).map(|r| r.id).unwrap_or(0);
    let mut out: Vec<Item> = page.map(|p| p.items.iter().map(|i| Item { recap: holds(i), ..i.clone() }).collect()).unwrap_or_default();
    let waiting: Vec<Item> = decisions::fresh(page, marks)
        .iter()
        .filter(|m| page.is_none_or(|p| decisions::near(p, marks, m).is_empty()))
        .map(|m| Item { id: format!("{}{}", decisions::WAITING, m.key()), ..Item::of(m) })
        .collect();
    out.extend(waiting);
    out.sort_by(|a, b| (a.when, &a.chat, a.at).cmp(&(b.when, &b.chat, b.at)));
    out
}

/// Taken out of what an agent is handed: moved out by a tidying, set aside by the human, or found
/// wrong or out of date on checking a doubt. (One the sorting out only guesses was replaced stays, marked so.)
pub(super) fn retired(i: &Item) -> bool {
    match i.status {
        Status::Out => true,
        Status::NotDecision => i.judged == Judged::Human,
        Status::Replaced => i.judged.settled(),
        Status::InForce => false,
    }
}

/// A `chat_read` of at most this many messages looks them up (more reads through): it opens the decisions there.
const OPENED_SPAN: usize = 21;

/// This many decisions or fewer: an agent joining gets them all; more, the important and most
/// used of them and the chapters to look the rest up in.
const JOIN_ALL: usize = 60;
const JOIN_TOP: usize = 30;

/// What an agent joining a chat is told of its project's decisions: those in force, each pointing
/// to its message, and how far that goes (and that it is out of date, if it is). `cited`: see `Hub::cited_all`.
/// What one who joins after the recaps is told of the decisions: not them all, how to look them
/// up (`memory_search`), and the few that would cost much if missed.
pub fn decisions_pointer(project: &str, chat: &str) -> String {
    let (marks, _) = decisions::marks(project);
    let page = decisions::load(project);
    let all: Vec<Item> = current_items(project, &marks, page.as_ref()).into_iter().filter(|i| i.status == Status::InForce && i.pending.is_none()).collect();
    if all.is_empty() {
        return String::new();
    }
    let chapters: Vec<String> = page.as_ref().map(|p| p.chapters.clone()).unwrap_or_default();
    let names = chat_labels(project);
    let important: Vec<String> = all.iter().filter(|i| i.important).take(IMPORTANT_MAX).map(|i| format!("- {} ({})", i.words(), place(i, chat, &names))).collect();
    let topics = if chapters.is_empty() { String::new() } else { format!(" on {}", chapters.join(", ")) };
    let head = format!(
        "This project has {} decisions of the human's in force, from its recaps{topics}. Before you change how something works, \
search what was decided about it with memory_search (a few keywords, both languages); when two clash, the later holds.\n",
        all.len()
    );
    if important.is_empty() {
        head
    } else {
        format!("{head}Those that would cost much if missed:\n{}\n", important.join("\n"))
    }
}

/// At most this many important decisions told to one who joins.
const IMPORTANT_MAX: usize = 12;

pub fn decisions_text(project: &str, chat: &str, cited: &dyn Fn(&[Item]) -> Cited) -> String {
    let (marks, reach) = decisions::marks(project);
    let upto = reach.get(chat).copied().unwrap_or(0);
    let page = decisions::load(project);
    let all: Vec<Item> = current_items(project, &marks, page.as_ref()).into_iter().filter(|i| !retired(i)).collect();
    if all.is_empty() {
        return String::new();
    }
    let names = chat_labels(project);
    let facts = Facts::of(project, &all);
    let line = |i: &Item| line(i, &all, chat, project, &names, &facts);
    let stale = decisions::need(page.as_ref(), &marks, &reach) != Need::Nothing;
    let state = if page.is_some() && stale { " The latest recaps aren't sorted into chapters yet." } else { "" };
    let others = all.iter().any(|i| i.chat != chat);
    let head = format!(
        "Decisions made in this project{}, from its recaps (this chat's up to #{upto}), by subject and in the order they were made.{state} \
A later decision can change an earlier one, in this chat or another: when two clash, the one decided later holds. \
\"may have been changed by …\" is a guess: read both messages before you rely on either. Messages after #{upto} may \
change them too: a clear decision of the human's there wins over this list. Each points to the message it was made at: before you act on one, or \
answer about its details, read that message (one of this chat with chat_read; one of another chat in its recap, with knowledge_read).\n",
        if others { " (this chat and its other chats)" } else { "" }
    );
    let chapters: Vec<String> = page.as_ref().map(|p| p.chapters.clone()).unwrap_or_default();
    let chapter_of = |i: &Item| if chapters.contains(&i.chapter) { i.chapter.clone() } else { String::new() };
    let mut order = chapters.clone();
    order.push(String::new());
    // Few: all of them, under their chapters.
    if all.len() <= JOIN_ALL || chapters.is_empty() {
        let mut list = Vec::new();
        for c in &order {
            let these: Vec<String> = all.iter().filter(|i| &chapter_of(i) == c).map(&line).collect();
            if these.is_empty() {
                continue;
            }
            if order.len() > 1 {
                list.push(if c.is_empty() { "## Other".to_string() } else { format!("## {c}") });
            }
            list.extend(these);
        }
        return format!("{head}{}\n", list.join("\n"));
    }
    // Many: the chapters to look up with wiki_read, and the decisions most worth having at hand.
    let evs = decisions::events(project);
    let counts = decisions::counts(&all, &evs, &cited(&all));
    let now = now_ms();
    let mut top: Vec<&Item> = all.iter().collect();
    top.sort_by(|a, b| decisions::rank(b, counts.get(&b.id).unwrap_or(&Default::default()), now).total_cmp(&decisions::rank(a, counts.get(&a.id).unwrap_or(&Default::default()), now)));
    top.truncate(JOIN_TOP);
    top.sort_by_key(|i| i.when);
    let dir: Vec<String> = order
        .iter()
        .filter_map(|c| {
            let these: Vec<&Item> = all.iter().filter(|i| &chapter_of(i) == c).collect();
            let last = these.iter().max_by_key(|i| i.when)?;
            Some(format!("- {} — {} decisions, latest {}", if c.is_empty() { "Other" } else { c }, these.len(), place(last, chat, &names)))
        })
        .collect();
    format!(
        "{head}There are {} of them, in {} chapters: read a chapter's whole with wiki_read (chapter, or words to find) before you \
work on its subject.\nChapters:\n{}\nThe ones most worth having at hand (important, or used most):\n{}\n",
        all.len(),
        chapters.len(),
        dir.join("\n"),
        top.iter().map(|i| line(i)).collect::<Vec<_>>().join("\n")
    )
}

/// The message numbers a text cites: "#123", not part of a word or a longer number.
pub(super) fn numbers_in(text: &str) -> Vec<u64> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'#' && (i == 0 || !b[i - 1].is_ascii_alphanumeric()) {
            let j = b[i + 1..].iter().take_while(|c| c.is_ascii_digit()).count();
            if j > 0 && j < 8 {
                if let Ok(n) = text[i + 1..i + 1 + j].parse() {
                    out.push(n);
                }
            }
            i += j + 1;
        } else {
            i += 1;
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Where a decision was made, as an agent in `here` is told: "#12" in that chat, else its chat too.
pub(super) fn place(i: &Item, here: &str, names: &std::collections::HashMap<String, String>) -> String {
    if i.chat == here || i.chat.is_empty() {
        format!("#{}", i.at)
    } else {
        format!("#{} in chat \"{}\"", i.at, names.get(&i.chat).map(String::as_str).unwrap_or("?"))
    }
}

/// What the recaps say of the decisions besides their words: who it came from, why, what it changed.
/// Each with whether it still counts: not one the Wiki took out (`retired`).
pub(super) struct Facts(Vec<(String, recaps::Mark, bool)>);

impl Facts {
    pub(super) fn of(project: &str, all: &[Item]) -> Facts {
        let out: std::collections::HashSet<(&str, u64, &str)> = all.iter().filter(|i| retired(i) && i.status != Status::Replaced).map(|i| (i.chat.as_str(), i.at, i.text.as_str())).collect();
        let marks = recaps::index(project).into_iter().flat_map(|r| r.draft.chapters.into_iter().flat_map(|c| c.marks).filter(|m| m.kind == "decision").map(move |m| (r.chat.clone(), m)));
        Facts(marks.map(|(c, m)| { let counts = !out.contains(&(c.as_str(), m.at, m.text.as_str())); (c, m, counts) }).collect())
    }

    /// The mark decision `i` was made from: of those at its message, the one in its words.
    fn mark(&self, i: &Item) -> Option<&recaps::Mark> {
        let at = || self.0.iter().filter(|(c, m, _)| *c == i.chat && m.at == i.at).map(|(_, m, _)| m);
        at().find(|m| m.text == i.text).or_else(|| at().next().filter(|_| at().count() == 1))
    }

    /// The files that carry it out, to find it by.
    pub(super) fn files(&self, i: &Item) -> String {
        self.mark(i).map(|m| m.files.join(" ")).unwrap_or_default()
    }

    /// Said after decision `i`; empty when nothing is known.
    pub(super) fn say(&self, i: &Item) -> String {
        let mut out = vec![];
        if let Some(m) = self.mark(i) {
            match (m.proposed_at, m.agreed_at) {
                (Some(p), Some(a)) if p != a => out.push(format!("proposed by an agent at #{p}, the human said yes at #{a}")),
                (_, Some(a)) if m.own => out.push(format!("the human asked for it at #{a}")),
                (None, Some(a)) => out.push(format!("the human asked for it or said yes to it at #{a}")),
                _ => {}
            }
            if !m.why.is_empty() {
                out.push(format!("why: {}", m.why));
            }
            if !m.before.is_empty() {
                out.push(format!("before: {}", m.before));
            }
            if !m.replaces.is_empty() {
                out.push(format!("changes {}", m.replaces.iter().map(|n| format!("#{n}")).collect::<Vec<_>>().join(", ")));
            }
            if !m.files.is_empty() {
                out.push(format!("files: {}", m.files.join(", ")));
            }
        }
        // A recap says which message's decision was changed, not which of several made there.
        let one = self.0.iter().filter(|(c, m, _)| *c == i.chat && m.at == i.at).count() < 2;
        for (_, m, _) in self.0.iter().filter(|(c, m, counts)| *counts && *c == i.chat && m.at > i.at && m.replaces.contains(&i.at)) {
            out.push(if one { format!("changed since at #{}: {}", m.at, m.text) } else { format!("one of the decisions made at #{} was changed at #{}, maybe not this one: {}", i.at, m.at, m.text) });
        }
        if out.is_empty() { String::new() } else { format!(" [{}]", out.join("; ")) }
    }
}

/// A decision as an agent is told it: its words, its message, and a guess that a later one changed it.
fn line(i: &Item, all: &[Item], here: &str, project: &str, names: &std::collections::HashMap<String, String>, facts: &Facts) -> String {
    let unsure = unsure(i, all, here, names);
    let maybe = (i.status == Status::Replaced).then(|| i.by.as_ref().and_then(|b| all.iter().find(|x| &x.id == b))).flatten().map(|b| format!(" — may have been changed by {}", place(b, here, names))).unwrap_or_default();
    let read = if i.chat != here && !i.chat.is_empty() && i.recap > 0 { format!("; its recap: knowledge_read \"{}\"", crate::knowledge::recap_id(project, i.recap)) } else { String::new() };
    let partly: Vec<String> = i.partly.iter().filter_map(|p| all.iter().find(|x| x.id == p.by)).map(|b| place(b, here, names)).collect();
    let partly = if partly.is_empty() { String::new() } else { format!(" — partly changed by {} (the rest holds)", partly.join(", ")) };
    format!("- {} ({}{read}){unsure}{maybe}{partly}{}", i.words(), place(i, here, names), facts.say(i))
}

/// Said of a decision that isn't sure: why not. Nothing of one that is.
pub(super) fn unsure(i: &Item, all: &[Item], here: &str, names: &std::collections::HashMap<String, String>) -> String {
    let Some(Pending { kind, why, other }) = decisions::pending_of(i, all) else { return String::new() };
    let other = other.and_then(|o| all.iter().find(|x| x.id == o)).map(|o| place(o, here, names));
    let what = match kind {
        Unsure::NoYes => "noted at an agent's message, no yes of the human's found".to_string(),
        Unsure::MaybeSame => format!("it may be {} said in other words", other.unwrap_or_else(|| "another".into())),
        Unsure::Unclear if why.is_empty() => "its messages don't settle it".into(),
        Unsure::Unclear => format!("its messages don't settle it: {why}"),
        Unsure::ReplacerGone => "what replaced it is itself out or unsure, so it may hold again".into(),
    };
    format!(" [unconfirmed: {what}; read it before relying on it]")
}

/// A chapter said to be likely dropped as a whole has at least this many decisions (one or two
/// all changed is only those changed).
const GONE_MIN: usize = 3;

/// At most this many decisions found by `query` or `term`.
const WIKI_FOUND: usize = 40;

/// The `wiki_read` MCP tool.
pub fn wiki_tools() -> Value {
    json!([{
        "name": "wiki_read",
        "description": "Read this project's Wiki: the decisions made in its chats, by chapter (subject), each with the message it was made at \
(#N in this chat, read it with chat_read; one of another chat names it, read it in its recap with knowledge_read) and, when a later one may have changed it, which. Give a `chapter` (its title, or part of it) for that \
chapter whole; `query` (a few short keywords, any of which may match, in both languages: `推送 push 被擋`) for the decisions that \
mention them, those matching more first; or `term` (a term of the project's glossary, by any of its names) for what it means and the \
decisions that name it. With none, the chapters and the terms. Read the chapter of what you \
are about to work on before you start.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "chapter": { "type": "string", "description": "A chapter's title, or part of it" },
                "query": { "type": "string", "description": "Keywords the decisions mention, any of which may match (any case)" },
                "term": { "type": "string", "description": "A term of the project's glossary, by its name or another name (咒語 or Spells); \"?\" lists them" },
                "why": { "type": "string", "description": "What you are looking for it for, in a few words: shown to the human on the call" }
            }
        }
    }])
}

#[cfg(test)]
mod tests {
    use crate::decisions::{Item, Mark};

    fn mark(n: u64) -> Mark {
        Mark { id: format!("d{n}"), at: n, recap: 1, chat: "c".into(), when: n, text: format!("decision {n}"), ..Default::default() }
    }

    #[test]
    fn a_decision_without_the_humans_yes_says_so_in_the_wiki_too() {
        let all = [Item::of(&mark(1)), Item::of(&Mark { unconfirmed: true, ..mark(2) })];
        let told = |i: &Item| super::line(i, &all, "c", "p", &Default::default(), &super::Facts(vec![]));
        assert_eq!(told(&all[0]), "- decision 1 (#1)");
        assert!(told(&all[1]).starts_with("- decision 2 (#2) [unconfirmed"));
    }

    #[test]
    fn what_is_known_of_a_decision_claims_no_more_than_the_recap_says() {
        let m = |text: &str, at, replaces: &[u64]| crate::recaps::Mark { kind: "decision".into(), text: text.into(), at, agreed_at: Some(at), replaces: replaces.to_vec(), ..Default::default() };
        let say = |marks: Vec<(crate::recaps::Mark, bool)>, at: u64, text: &str| super::Facts(marks.into_iter().map(|(m, counts)| ("c".into(), m, counts)).collect()).say(&Item { text: text.into(), at, ..Item::of(&mark(at)) });
        assert_eq!(say(vec![(m("A", 10, &[]), true)], 10, "A"), " [the human asked for it or said yes to it at #10]");
        assert_eq!(say(vec![(crate::recaps::Mark { own: true, ..m("A", 10, &[]) }, true)], 10, "A"), " [the human asked for it at #10]");
        assert!(say(vec![(m("A", 10, &[]), true), (m("A2", 20, &[10]), true)], 10, "A").contains("changed since at #20: A2"));
        // Two decisions at one message: which of them was changed isn't known.
        assert!(say(vec![(m("A", 10, &[]), true), (m("B", 10, &[]), true), (m("A2", 20, &[10]), true)], 10, "B").contains("maybe not this one: A2"));
        // The Wiki took the later one out.
        assert!(!say(vec![(m("A", 10, &[]), true), (m("A2", 20, &[10]), false)], 10, "A").contains("A2"));
    }

    #[test]
    fn the_sweep_sets_every_earlier_later_pair_side_by_side_in_some_turn_and_no_turn_outgrows_its_bounds() {
        let all: Vec<Mark> = (1..=520).map(mark).collect();
        let refs: Vec<&Mark> = all.iter().collect();
        // Sorting all again: every one is looked from.
        let turns = super::sweep_batches(&refs, &refs);
        assert!(turns.iter().all(|(e, l)| e.len() <= super::SWEEP_EARLIER && l.len() <= super::SWEEP_LATER), "a turn too big");
        for (a, b) in [(1u64, 2u64), (1, 520), (100, 101), (300, 460), (519, 520)] {
            assert!(
                turns.iter().any(|(e, l)| (e.iter().chain(l.iter()).any(|m| m.when == a)) && l.iter().any(|m| m.when == b)),
                "#{a} and #{b} never in one turn"
            );
        }
        // A run on the new: the few new against all those before them, in turns of SWEEP_EARLIER.
        let new: Vec<&Mark> = refs[515..].to_vec();
        let turns = super::sweep_batches(&refs[..515], &new);
        assert_eq!(turns.len(), 515usize.div_ceil(super::SWEEP_EARLIER));
        assert!(turns.iter().all(|(_, l)| l.len() == 5));
        // Nothing before the new: one turn, the new among themselves; one alone, none.
        let turns = super::sweep_batches(&[], &new);
        assert!(turns.len() == 1 && turns[0].0.is_empty() && turns[0].1.len() == 5);
        assert!(super::sweep_batches(&[], &new[..1]).is_empty());
    }

    #[test]
    fn a_pair_the_sweep_names_is_checked_only_across_chapters_forward_and_not_against_the_human() {
        let (a, b) = (mark(1), mark(2));
        let chapter = |m: &Mark| if m.when == 1 { "board".to_string() } else { "swarm".to_string() };
        let same = |_: &Mark| "swarm".to_string();
        let nobody = |_: &Mark| false;
        let theirs = |m: &Mark| m.when == 1;
        assert!(super::sweep_pair(&a, &b, true, &chapter, &nobody));
        assert!(!super::sweep_pair(&b, &a, true, &chapter, &nobody), "an earlier one replaces nothing after it");
        assert!(!super::sweep_pair(&a, &b, false, &chapter, &nobody), "only one looked from replaces");
        assert!(!super::sweep_pair(&a, &b, true, &same, &nobody), "same chapter: the chapter's own judging");
        assert!(!super::sweep_pair(&a, &b, true, &chapter, &theirs), "what the human set stays");
    }

    #[test]
    fn what_a_decision_answered_is_found_past_the_tool_calls_between() {
        let said: super::Said = [(5, "old"), (90, "older"), (100, "the plan"), (160, "好"), (170, "done"), (171, "ok"), (172, "far")].into_iter().map(|(n, t)| (("c".to_string(), n), t.to_string())).chain([(("d".to_string(), 159), "another chat".to_string())]).collect();
        let words = said.iter().map(|((c, n), s)| ((c.as_str(), *n), s)).collect();
        assert_eq!(super::about(&words, "c", 160).iter().map(|x| x.0).collect::<Vec<_>>(), vec![5, 90, 100, 160, 170, 171]);
    }

    #[test]
    fn a_text_cites_message_numbers_not_other_hashes() {
        assert_eq!(super::numbers_in("依 #10505 與 #9423，不是 a#12 也不是 #abc；#10505 再一次"), vec![9423, 10505]);
    }
}
