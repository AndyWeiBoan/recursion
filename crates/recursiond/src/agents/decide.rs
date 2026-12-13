//! Sorting out a chat's decisions in force (decisions.rs): which of its recaps' decisions still
//! hold. An agent, on the model recaps are written on, reads them in order (each with the message
//! it was decided at) and says which a later one replaced and which aren't decisions; checked
//! against the order they were made in, sent back until it fits. Started when a recap is saved,
//! deleted or put back, and by the human.

use super::recap::{model_name, writer_model, writer_pick, WRITE_TIMEOUT, WRITE_TRIES};
use super::threads::Start;
use super::Hub;
use crate::decisions::{self, Answer, Item, Judged, Mark, Need, Page, Status};
use crate::recaps;
use crate::workspace::{now_ms, AgentKind, Body};
use crate::tr;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};

/// How much of the message a decision was made at goes along with it: when finding pairs, and when checking one.
const SAID: usize = 200;
const VERIFY_SAID: usize = 600;
/// At most this many pairs checked in one turn.
const VERIFY_MAX: usize = 30;
/// The model decisions are sorted out on.
const SORT_MODEL: &str = "sonnet";
/// At most this many decisions in a chapter.
const CHAPTER_MAX: usize = 30;
/// About this many decisions judged in one turn (whole chapters).
const BATCH_MAX: usize = 25;

/// Who sorts decisions out, on which model, where.
struct Writer {
    m: crate::workspace::Member,
    model: String,
    env: super::AgentEnv,
    dir: String,
}

/// What a sorting out took, all tries together.
#[derive(Default)]
struct Run {
    model: String,
    input: u64,
    output: u64,
    cost_usd: Option<f64>,
}

/// Chats being sorted out now, and those asked again meanwhile (sorted out once more after).
static BUSY: Mutex<Option<(HashSet<String>, HashSet<String>)>> = Mutex::new(None);

fn busy<T>(f: impl FnOnce(&mut HashSet<String>, &mut HashSet<String>) -> T) -> T {
    let mut g = BUSY.lock().unwrap();
    let (a, b) = g.get_or_insert_with(Default::default);
    f(a, b)
}

impl Hub {
    /// Sort out `chat`'s decisions if they need it, in the background (one at a time per chat:
    /// asked again meanwhile, once more after). `force`: all of them again, even if they don't.
    pub fn decisions_kick(self: &Arc<Self>, project: &str, chat: &str, force: bool) {
        let key = format!("{project}/{chat}");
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
                if let Err(e) = hub.decisions_sort(&project, &chat, force).await {
                    tracing::warn!(chat, error = e, "sorting out decisions");
                    hub.emit(json!({ "t": "decisions_error", "project": project, "chat": chat, "error": e }));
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

    async fn decisions_sort(&self, project: &str, chat: &str, force: bool) -> Result<(), String> {
        let (marks, upto) = decisions::marks(project, chat);
        let old = decisions::load(project, chat);
        let need = if force && !marks.is_empty() { Need::All } else { decisions::need(old.as_ref(), &marks, upto) };
        let kind = match need {
            Need::Nothing => return Ok(()),
            Need::All => "all",
            Need::New(_) => "new",
        };
        // Only further on, nothing new to judge (a recap with no decisions): no writer to ask.
        if matches!(&need, Need::New(new) if new.is_empty()) {
            if let Some(mut page) = old {
                page.upto = upto;
                decisions::save(project, chat, &page)?;
            }
            return Ok(());
        }
        let human = |m: &Mark| old.as_ref().is_some_and(|p| p.items.iter().any(|i| i.id == m.id && i.text == m.text && i.judged == Judged::Human));
        let started = std::time::Instant::now();
        let w = self.decisions_writer(chat).await?;
        self.emit(json!({ "t": "decisions_working", "project": project, "chat": chat, "model": w.model }));
        let said = self.decisions_said(project, chat, &marks);
        let labels = Labels::of(&marks);
        let run = Mutex::new(Run { model: w.model.clone(), ..Default::default() });
        let report = |pct: f64| self.emit(json!({ "t": "decisions_progress", "project": project, "chat": chat, "pct": pct }));

        // 1. Chapters: all of them (a run on all), or where each new one goes.
        let (new, chapters): (Vec<&Mark>, Vec<(String, Vec<String>)>) = match &need {
            Need::New(new) => {
                let new: Vec<&Mark> = marks.iter().filter(|m| new.contains(m)).collect();
                let old = old.as_ref().unwrap();
                let c = self.decisions_chapters_new(&w, &labels, &new, old, &run, &|p| report(p * 0.2)).await?;
                (new, c)
            }
            _ => (Vec::new(), self.decisions_chapters_all(&w, &labels, &marks, &run, &|p| report(p * 0.2)).await?),
        };
        // 2. In each chapter (those a new one went to, in a run on the new), in the order they
        // were made: what a later one replaced.
        let chapter_of = |m: &Mark| -> String {
            chapters.iter().find(|(_, ids)| ids.contains(&m.id)).map(|(t, _)| t.clone()).or_else(|| old.as_ref().and_then(|p| p.items.iter().find(|i| i.id == m.id)).map(|i| i.chapter.clone())).unwrap_or_default()
        };
        let holds = |m: &Mark| old.as_ref().and_then(|p| p.items.iter().find(|i| i.id == m.id)).is_none_or(|i| i.status == Status::InForce);
        let mut groups: Vec<(String, Vec<&Mark>)> = Vec::new();
        for m in &marks {
            let c = chapter_of(m);
            let wanted = kind == "all" || new.contains(&m) || holds(m);
            if !wanted {
                continue;
            }
            match groups.iter_mut().find(|(t, _)| *t == c) {
                Some((_, ms)) => ms.push(m),
                None => groups.push((c, vec![m])),
            }
        }
        // A run on the new: only the chapters they went to; nothing to judge in one alone.
        if kind == "new" {
            groups.retain(|(_, ms)| ms.iter().any(|m| new.contains(m)));
        }
        groups.retain(|(_, ms)| ms.len() > 1);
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
            let (w, labels, said, run, done, old, human, report) = (&w, &labels, &said, &run, &done, old.as_ref(), &human, &report);
            jobs.push(Box::pin(async move {
                let r = self.decisions_judge(w, labels, batch, said, human, old, run).await;
                let n = done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                report(0.2 + 0.4 * n as f64 / total as f64);
                r
            }));
        }
        let mut candidates = Vec::new();
        use futures_util::StreamExt;
        for r in futures_util::stream::iter(jobs).buffered(4).collect::<Vec<_>>().await {
            candidates.extend(r?);
        }
        // 3. Each pair it found, checked on its own against both messages: can the two hold at once?
        let verdicts = self.decisions_verify(&w, &labels, &marks, candidates, &said, &run, &|p| report(0.6 + 0.4 * p)).await?;
        let asked: Vec<String> = groups.iter().flat_map(|(_, ms)| ms.iter().filter(|m| !human(m)).map(|m| m.id.clone())).chain(new.iter().filter(|m| !human(m)).map(|m| m.id.clone())).collect();
        let answer = Answer { items: verdicts, chapters };
        let mut page = decisions::apply(old.as_ref(), &marks, upto, &asked, &answer, kind, now_ms());
        let run = run.into_inner().unwrap();
        if let Some(l) = page.log.last_mut() {
            (l.model, l.tokens_in, l.tokens_out, l.cost_usd, l.secs) = (run.model, run.input, run.output, run.cost_usd, started.elapsed().as_secs());
        }
        // What the human set while this ran stays as they set it.
        if let Some(now) = decisions::load(project, chat) {
            for h in now.items.iter().filter(|i| i.judged == Judged::Human) {
                if let Some(i) = page.items.iter_mut().find(|i| i.id == h.id && i.text == h.text) {
                    *i = Item { chapter: i.chapter.clone(), ..h.clone() };
                }
            }
        }
        decisions::save(project, chat, &page)?;
        tracing::info!(chat, kind, decisions = page.items.len(), in_force = page.items.iter().filter(|i| i.status == Status::InForce).count(), chapters = page.chapters.len(), "decisions sorted out");
        Ok(())
    }

    /// Who sorts decisions out: Sonnet, whatever recaps are written on (it judges them best for
    /// what it costs); with no Claude account, the recaps' writer on its model.
    async fn decisions_writer(&self, chat: &str) -> Result<Writer, String> {
        let claude = self.accounts.list().into_iter().find(|a| a.kind == AgentKind::Claude && a.logged_in && a.expired.is_none());
        let sonnet = claude.and_then(|a| serde_json::from_value::<crate::workspace::Member>(json!({ "id": "decisions-writer", "kind": AgentKind::Claude, "alias": "", "account": a.id, "model": SORT_MODEL })).ok());
        let mut m = match sonnet {
            Some(m) => m,
            None => self.writer_for(chat, None)?,
        };
        match (m.kind, writer_pick()) {
            (AgentKind::Claude, _) if m.model.is_none() => m.model = Some(writer_model()),
            (AgentKind::Codex, (AgentKind::Codex, Some(model))) => m.model = Some(model),
            _ => {}
        }
        let model = match m.kind {
            AgentKind::Claude => model_name(m.model.as_deref().unwrap_or(SORT_MODEL)),
            AgentKind::Codex => m.model.clone().unwrap_or_else(|| "Codex".into()),
            AgentKind::Acp => return Err(tr!("recap.err.noWriter")),
        };
        Ok(Writer { m, model, env: self.env().await, dir: dirs::home_dir().unwrap_or_default().to_string_lossy().to_string() })
    }

    /// The start of the message each decision was made at, from its recap's files (read once per recap).
    fn decisions_said(&self, project: &str, chat: &str, marks: &[Mark]) -> std::collections::HashMap<u64, String> {
        let mut said = std::collections::HashMap::new();
        let names = self.with_ws(chat, |ws| ws.names());
        for r in marks.iter().map(|m| m.recap).collect::<HashSet<_>>() {
            if let Ok(msgs) = recaps::messages(project, r) {
                for m in msgs.iter() {
                    if let Body::Text { text } = &m.body {
                        let who = if m.from == "you" { "human".to_string() } else { format!("@{}", names.get(&m.from).cloned().unwrap_or_default()) };
                        said.insert(m.seq, format!("{who}: {}", text.chars().take(VERIFY_SAID).collect::<String>().replace('\n', " ")));
                    }
                }
            }
        }
        said
    }

    /// Every decision into chapters.
    async fn decisions_chapters_all(&self, w: &Writer, labels: &Labels, marks: &[Mark], run: &Mutex<Run>, progress: &(dyn Fn(f64) + Send + Sync)) -> Result<Vec<(String, Vec<String>)>, String> {
        let list: Vec<String> = marks.iter().map(|m| format!("{}: {}", labels.of_id(&m.id), m.text)).collect();
        let prompt = format!(
            "Below is every decision a chat's recaps marked, in the order they were made, each with its label.

Sort them into chapters: one subject each (a part of the product, a way of working), so that decisions about the same thing, \
including one that later changed another, sit in the same chapter. Answer with only a JSON object, nothing around it:
{{\"chapters\": [{{\"title\": \"…\", \"ids\": [\"#N\", …]}}]}}

Rules:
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
                (true, true) => Ok(chapters),
                _ => Err([
                    (!missing.is_empty()).then(|| format!("these are in no chapter: {}", missing.join(", "))),
                    (!big.is_empty()).then(|| format!("these chapters hold more than {CHAPTER_MAX}: {}; split them", big.join(", "))),
                ].into_iter().flatten().collect::<Vec<_>>().join("; ")),
            }
        })
        .await
    }

    /// The new decisions into the chapters there are, or new ones.
    async fn decisions_chapters_new(&self, w: &Writer, labels: &Labels, new: &[&Mark], old: &Page, run: &Mutex<Run>, progress: &(dyn Fn(f64) + Send + Sync)) -> Result<Vec<(String, Vec<String>)>, String> {
        // Each chapter with a few of its latest decisions in force, to know what it is about.
        let have: Vec<String> = old
            .chapters
            .iter()
            .map(|c| {
                let some: Vec<&str> = old.items.iter().rev().filter(|i| &i.chapter == c && i.status == Status::InForce).take(3).map(|i| i.text.as_str()).collect();
                format!("- {c}: {}", some.join(" / "))
            })
            .collect();
        let list: Vec<String> = new.iter().map(|m| format!("{}: {}", labels.of_id(&m.id), m.text)).collect();
        let prompt = format!(
            "A chat's decisions are sorted into chapters (below, each with a few of its decisions). Put each new decision into the chapter \
it belongs to, or a new one (a few words, in the language of the decisions) when none fits. Answer with only a JSON object, nothing around it:
{{\"chapters\": [{{\"title\": \"…\", \"ids\": [\"#N\", …]}}]}}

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
            if missing.is_empty() { Ok(chapters) } else { Err(format!("these are in no chapter: {}", missing.join(", "))) }
        })
        .await
    }

    /// Some chapters, each with its decisions in the order they were made: which a later one in
    /// the same chapter replaced.
    #[allow(clippy::too_many_arguments)]
    async fn decisions_judge(&self, w: &Writer, labels: &Labels, batch: &[(String, Vec<&Mark>)], said: &std::collections::HashMap<u64, String>, human: &(dyn Fn(&Mark) -> bool + Sync), old: Option<&Page>, run: &Mutex<Run>) -> Result<Vec<decisions::Verdict>, String> {
        let line = |m: &Mark| {
            let fixed = if human(m) {
                let s = old.and_then(|p| p.items.iter().find(|i| i.id == m.id)).map(|i| i.status).unwrap_or(Status::InForce);
                format!(" [set by the human: {}; don't answer for it]", serde_json::to_value(s).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default())
            } else {
                String::new()
            };
            let msg = said.get(&m.at).map(|s| format!("\n    said: {}", s.chars().take(SAID).collect::<String>())).unwrap_or_default();
            format!("{}: {}{fixed}{msg}", labels.of_id(&m.id), m.text)
        };
        let sections: Vec<String> = batch.iter().map(|(t, ms)| format!("## {}\n{}", if t.is_empty() { "(no chapter)" } else { t }, ms.iter().map(|m| line(m)).collect::<Vec<_>>().join("\n"))).collect();
        let prompt = format!(
            "These are a chat's decisions, by chapter (each chapter one subject), in the order they were made, each with its label and the start of the message it was made at.

Find every one a later one in the same chapter may have replaced: changed, reversed or taken the place of, so the two \
can't both hold. Each pair you name is checked again on its own against both messages, so name any that may be one; leave \
out only pairs that plainly both hold (one only adds to the other, or is about another part of the same thing). \
Answer with only a JSON object, nothing around it:
{{\"items\": [{{\"id\": \"#N\", \"by\": \"#M\", \"why\": \"…\"}}]}}

Rules:
- Read each chapter in order: when the way something is done changes several times, each step replaces the one before; \
name the one right after it (by), not the last.
- by must be in the same chapter and come after it. Each was marked as a decision when its recap was written: don't judge whether it is one.
- why: one short sentence in the language of the decisions, saying what changed.
- Don't answer for one set by the human.

{}",
            sections.join("\n\n")
        );
        let known: Vec<Vec<(String, u64)>> = batch.iter().map(|(_, ms)| ms.iter().map(|m| (m.id.clone(), m.at)).collect()).collect();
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

    /// The pairs found (`candidates`: the earlier, the later), each checked against both messages
    /// whole: those that can't both hold are what was replaced. One replaced by several: by the first.
    #[allow(clippy::too_many_arguments)]
    async fn decisions_verify(&self, w: &Writer, labels: &Labels, marks: &[Mark], candidates: Vec<decisions::Verdict>, said: &std::collections::HashMap<u64, String>, run: &Mutex<Run>, progress: &(dyn Fn(f64) + Send + Sync)) -> Result<Vec<decisions::Verdict>, String> {
        let mark = |id: &str| marks.iter().find(|m| m.id == id);
        let mut pairs: Vec<decisions::Verdict> = Vec::new();
        for c in candidates {
            if !pairs.iter().any(|p| p.id == c.id && p.by == c.by) && mark(&c.id).is_some() && mark(&c.by).is_some() {
                pairs.push(c);
            }
        }
        let side = |m: &Mark| format!("{}: {}\n    said: {}", labels.of_id(&m.id), m.text, said.get(&m.at).map(String::as_str).unwrap_or("—"));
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
                    "Each pair below is two decisions of a chat, an earlier and a later one, each with the message it was made at.

For each pair, say whether both can hold at once. They can't when the later one changes, reverses or takes the place of \
the earlier: following the later, you could no longer do what the earlier says. They can when the later only adds to it, \
narrows it, gives another way to the same thing, or is about another part of it. Answer with only a JSON object, nothing around it:
{{\"pairs\": [{{\"n\": 1, \"both_hold\": false, \"why\": \"…\"}}]}}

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
                                Some(a) if a["both_hold"].as_bool() == Some(false) => out.push(decisions::Verdict { id: p.id.clone(), by: p.by.clone(), why: a["why"].as_str().unwrap_or(&p.why).to_string() }),
                                Some(a) if a["both_hold"].is_boolean() => {}
                                _ => missing.push((n + 1).to_string()),
                            }
                        }
                        if missing.is_empty() { Ok(out) } else { Err(format!("no yes or no for pairs {}", missing.join(", "))) }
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
                let at = |id: &str| mark(id).map(|m| m.at).unwrap_or(u64::MAX);
                match out.iter_mut().find(|x| x.id == v.id) {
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
    async fn decisions_turn<T>(&self, w: &Writer, prompt: &str, run: &Mutex<Run>, expect: usize, progress: &(dyn Fn(f64) + Send + Sync), read: impl Fn(&Value) -> Result<T, String>) -> Result<T, String> {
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
                    AgentKind::Claude => super::threads::claude_turn(&w.env, &self.accounts, &w.m, start, &w.dir, &ask, Some(&streamed)).await,
                    AgentKind::Codex => super::threads::codex_turn(&w.env, &self.accounts, &w.m, start, &w.dir, &ask).await,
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
        let (marks, upto) = decisions::marks(project, chat);
        let mut page = decisions::load(project, chat);
        // Recaps with no decisions since: nothing to judge, it only goes further (saved, no writer asked).
        if let Some(p) = page.as_mut().filter(|p| matches!(decisions::need(Some(p), &marks, upto), Need::New(ref n) if n.is_empty())) {
            p.upto = upto;
            let _ = decisions::save(project, chat, p);
        }
        let stale = decisions::need(page.as_ref(), &marks, upto) != Need::Nothing;
        let titles: std::collections::HashMap<u64, String> = recaps::index(project).into_iter().filter(|r| r.chat == chat).map(|r| (r.id, recaps_name(&r))).collect();
        let items: Vec<Value> = marks
            .iter()
            .map(|m| {
                let i = page.as_ref().and_then(|p| p.items.iter().find(|i| i.id == m.id && i.text == m.text));
                json!({
                    "id": m.id, "at": m.at, "recap": m.recap, "recap_title": titles.get(&m.recap), "text": m.text,
                    "status": i.map(|i| i.status), "by": i.and_then(|i| i.by.clone()), "why": i.map(|i| i.why.clone()).unwrap_or_default(),
                    "judged": i.map(|i| i.judged), "chapter": i.map(|i| i.chapter.clone()).unwrap_or_default(),
                })
            })
            .collect();
        let working = busy(|on, _| on.contains(&format!("{project}/{chat}")));
        json!({
            "t": "decisions", "project": project, "chat": chat, "items": items, "upto": page.as_ref().map(|p| p.upto), "recaps_upto": upto,
            "built": page.as_ref().map(|p| p.built), "stale": stale, "sorted": page.is_some(), "working": working,
            "chapters": page.as_ref().map(|p| p.chapters.clone()).unwrap_or_default(), "terms": terms(project, chat),
            "sorted_recaps": sorted_recaps(project, chat, page.as_ref()),
            "log": page.map(|p| p.log).unwrap_or_default(),
        })
    }

    /// The human sets a decision's state (`status` None: back to the agent's judging).
    pub fn decisions_set(self: &Arc<Self>, project: &str, chat: &str, id: &str, status: Option<&str>, by: Option<String>) -> Result<(), String> {
        let (marks, upto) = decisions::marks(project, chat);
        // Never sorted out: every decision in force until it is, this one as set.
        let mut page = decisions::load(project, chat).unwrap_or_else(|| {
            let mut p = decisions::apply(None, &marks, upto, &[], &Answer::default(), "all", now_ms());
            p.basis = String::new();
            p.log.clear();
            p
        });
        let status = match status {
            Some(s) => Some(Status::parse(s).ok_or("not a state")?),
            None => None,
        };
        decisions::set(&mut page, id, status, by)?;
        decisions::save(project, chat, &page)?;
        self.emit(json!({ "t": "decisions_changed", "project": project, "chat": chat }));
        Ok(())
    }
}

/// The chat's recaps the Wiki was sorted out from as they are now: summed up, within how far it
/// goes, and every decision they mark on it as marked.
fn sorted_recaps(project: &str, chat: &str, page: Option<&Page>) -> Vec<u64> {
    let Some(page) = page else { return Vec::new() };
    let (marks, _) = decisions::marks(project, chat);
    recaps::index(project)
        .into_iter()
        .filter(|r| r.chat == chat && r.summarized() && r.to <= page.upto)
        .filter(|r| marks.iter().filter(|m| m.recap == r.id).all(|m| page.items.iter().any(|i| i.id == m.id && i.text == m.text)))
        .map(|r| r.id)
        .collect()
}

/// The chat's terms, from its recaps' glossaries: one per name (any case), told as the latest
/// recap that has it tells it, with every recap it comes up in and where.
fn terms(project: &str, chat: &str) -> Vec<Value> {
    let mut rs: Vec<recaps::Recap> = recaps::index(project).into_iter().filter(|r| r.chat == chat && r.summarized()).collect();
    rs.sort_by_key(|r| r.from);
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
    out.into_iter().map(|(name, desc, recaps, at)| json!({ "name": name, "desc": desc, "recaps": recaps, "sources": at.iter().map(|(r, n)| json!({ "recap": r, "at": n })).collect::<Vec<_>>() })).collect()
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
            out.push(decisions::Verdict { id: self.id(&x["id"])?, by: self.id(&x["by"])?, why: x["why"].as_str().unwrap_or("").to_string() });
        }
        Ok(out)
    }
}

/// What an agent joining a chat is told of its decisions: those in force, each pointing to its
/// message, and how far that goes (and that it is out of date, if it is).
pub fn decisions_text(project: &str, chat: &str) -> String {
    let (marks, upto) = decisions::marks(project, chat);
    if marks.is_empty() {
        return String::new();
    }
    let page = decisions::load(project, chat);
    let stale = decisions::need(page.as_ref(), &marks, upto) != Need::Nothing;
    let item = |m: &Mark| page.as_ref().and_then(|p| p.items.iter().find(|i| i.id == m.id && i.text == m.text));
    // All of them: only the human takes one off (it isn't a decision). One the sorting out thinks
    // a later one replaced says so, and which: that guess can be wrong, so it is not left out.
    let listed = |m: &Mark| !item(m).is_some_and(|i| i.status == Status::NotDecision && i.judged == Judged::Human);
    let line = |m: &Mark| {
        let maybe = item(m).filter(|i| i.status == Status::Replaced).and_then(|i| i.by.as_ref()).and_then(|b| marks.iter().find(|x| &x.id == b)).map(|b| format!(" — may have been changed by #{}", b.at)).unwrap_or_default();
        format!("- {} (#{}){maybe}", m.text, m.at)
    };
    // Under their chapters, when sorted out into some; in each, in the order they were made.
    let chapter_of = |m: &Mark| item(m).map(|i| i.chapter.clone()).unwrap_or_default();
    let mut order: Vec<String> = page.as_ref().map(|p| p.chapters.clone()).unwrap_or_default();
    order.push(String::new());
    let mut list: Vec<String> = Vec::new();
    for c in &order {
        let these: Vec<String> = marks.iter().filter(|m| listed(m) && (&chapter_of(m) == c || (c.is_empty() && !order.contains(&chapter_of(m))))).map(line).collect();
        if these.is_empty() {
            continue;
        }
        if order.len() > 1 {
            list.push(if c.is_empty() { "## Other".to_string() } else { format!("## {c}") });
        }
        list.extend(these);
    }
    let state = match &page {
        Some(p) if stale => format!(" Sorted into chapters up to #{}; later recaps aren't yet.", p.upto),
        _ => String::new(),
    };
    format!(
        "Decisions made in this chat, from its recaps up to #{upto}, by subject and in the order they were made.{state} \
A later decision can change an earlier one: when two clash, the one with the larger number, decided later, holds. \
\"may have been changed by #N\" is a guess: read both messages before you rely on either. Messages after #{upto} may \
change them too: the chat wins over this list. Each is at the message its number points to: before you act on one, or \
answer about its details, read that message with chat_read.\n{}\n",
        list.join("\n")
    )
}
