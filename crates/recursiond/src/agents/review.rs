//! Checking the decisions of recaps written before a decision named the human's yes
//! (`recaps::migrate`): Sonnet reads each one's message and those around it and says whether
//! the human agreed to it, only asked, chose it for that once, or never answered an agent's
//! proposal. Those not agreed to become proposals, with what they were kept to put them back. On
//! by default, in the background, once per decision; the human can turn it off in settings.

use super::decide::Run;
use super::Hub;
use crate::recaps::{self, Mark};
use crate::workspace::{now_ms, Body, Message};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// The model the check runs on: Haiku took too many requests for questions (40 tried by hand).
const REVIEW_MODEL: &str = "sonnet";
/// Decisions looked at in one turn.
const BATCH: usize = 20;
/// Messages on each side of the one a decision is at.
const AROUND: u64 = 3;
/// How much of each message goes along.
const SAID: usize = 300;

static OFF: AtomicBool = AtomicBool::new(false);
static BUSY: Mutex<Option<HashSet<String>>> = Mutex::new(None);

/// Turned off in settings: nothing new is checked (a check under way finishes its turn).
pub fn set_off(off: bool) {
    OFF.store(off, Ordering::Relaxed);
}

/// One check of a project's decisions, kept in `recaps/<project>/review.json` for the memory page.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ReviewLog {
    pub time: u64,
    pub model: String,
    /// Decisions looked at, and those made proposals (with why).
    pub looked: usize,
    pub changed: Vec<Changed>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_usd: Option<f64>,
    pub secs: u64,
    /// Left to look at when it stopped (an error, or turned off).
    #[serde(default)]
    pub left: usize,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub error: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Changed {
    pub id: String,
    pub at: u64,
    pub text: String,
    pub verdict: String,
    pub why: String,
}

fn log_path(project: &str) -> std::path::PathBuf {
    recaps::dir(project).join("review.json")
}

pub fn logs(project: &str) -> Vec<ReviewLog> {
    std::fs::read(log_path(project)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save_log(project: &str, l: ReviewLog) {
    let mut all = logs(project);
    all.push(l);
    if let Ok(b) = serde_json::to_vec_pretty(&all) {
        let _ = std::fs::write(log_path(project), b);
    }
}

pub fn working(project: &str) -> bool {
    BUSY.lock().unwrap().as_ref().is_some_and(|b| b.contains(project))
}

/// What the memory page shows of it: under way, how many wait, the checks so far (newest last).
pub fn view(project: &str) -> Value {
    let waiting_n = recaps::index(project).iter().flat_map(|r| r.draft.chapters.iter().flat_map(|c| &c.marks)).filter(|m| waiting(m)).count();
    json!({ "working": working(project), "waiting": waiting_n, "off": OFF.load(Ordering::Relaxed), "logs": logs(project) })
}

fn waiting(m: &Mark) -> bool {
    m.kind == "decision" && (m.review == "pending" || m.review == "unconfirmed")
}

/// What a decision's verdict does to it: agreed stays a decision (an agent's one gets the human's
/// yes it was taken up at); the others become proposals, with the kind it had kept in `was`.
fn apply(m: &mut Mark, verdict: &str, agreed_at: Option<u64>) {
    m.review = verdict.to_string();
    if verdict == "agreed" {
        if let Some(a) = agreed_at {
            m.agreed_at = Some(a);
        }
        return;
    }
    m.was = std::mem::replace(&mut m.kind, "proposal".into());
}

fn said(m: &Message) -> String {
    let t = match &m.body {
        Body::Text { text } => text.clone(),
        Body::Doc { title, .. } => format!("[document] {title}"),
        Body::Tool { .. } => return String::new(),
        _ => return String::new(),
    };
    t.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(SAID).collect()
}

impl Hub {
    /// Check the project's decisions waiting for it, in the background (one at a time per project).
    /// `chat`: one of the project's, whose writer it falls back on.
    pub fn memory_review_kick(self: &Arc<Self>, project: &str, chat: &str) {
        if OFF.load(Ordering::Relaxed) {
            return;
        }
        let waiting_any = recaps::index(project).iter().any(|r| r.draft.chapters.iter().flat_map(|c| &c.marks).any(waiting));
        if !waiting_any {
            return;
        }
        {
            let mut b = BUSY.lock().unwrap();
            if !b.get_or_insert_with(Default::default).insert(project.to_string()) {
                return;
            }
        }
        let (hub, project, chat) = (self.clone(), project.to_string(), chat.to_string());
        tokio::spawn(async move {
            hub.emit(json!({ "t": "decisions_changed", "project": project, "chat": chat }));
            let l = hub.memory_review(&project, &chat).await;
            tracing::info!(project, looked = l.looked, changed = l.changed.len(), left = l.left, error = l.error, "recap decisions checked");
            save_log(&project, l);
            BUSY.lock().unwrap().get_or_insert_with(Default::default).remove(&project);
            hub.emit(json!({ "t": "decisions_changed", "project": project, "chat": chat }));
        });
    }

    async fn memory_review(&self, project: &str, chat: &str) -> ReviewLog {
        let started = std::time::Instant::now();
        let mut log = ReviewLog { time: now_ms(), ..Default::default() };
        let w = match self.decisions_writer_on(chat, REVIEW_MODEL).await {
            Ok(w) => w,
            Err(e) => {
                log.error = e;
                return log;
            }
        };
        log.model = w.model.clone();
        let run = Mutex::new(Run { model: w.model.clone(), ..Default::default() });
        // (recap, id, mark), oldest first.
        let todo: Vec<(u64, String, Mark)> = recaps::index(project)
            .iter()
            .flat_map(|r| recaps::numbered(&r.draft).filter(|(_, m)| waiting(m)).map(|(k, m)| (r.id, format!("{}.{k}", r.id), m.clone())).collect::<Vec<_>>())
            .collect();
        let mut left = todo.len();
        for batch in todo.chunks(BATCH) {
            if OFF.load(Ordering::Relaxed) {
                break;
            }
            match self.review_batch(&w, project, batch, &run).await {
                Ok(verdicts) => {
                    log.looked += batch.len();
                    left -= batch.len();
                    for (id, verdict, agreed_at, why) in verdicts {
                        let Some((recap, _, m)) = batch.iter().find(|(_, i, _)| *i == id) else { continue };
                        let at = m.at;
                        let text = m.text.clone();
                        let done = recaps::update(project, *recap, |r| {
                            let k: usize = id.rsplit('.').next().and_then(|k| k.parse().ok()).unwrap_or(0);
                            let mut n = 0;
                            for mk in r.draft.chapters.iter_mut().flat_map(|c| c.marks.iter_mut()) {
                                if mk.kind == "decision" || mk.was == "decision" {
                                    n += 1;
                                    if n == k && mk.at == at && waiting(mk) {
                                        apply(mk, &verdict, agreed_at);
                                    }
                                }
                            }
                        });
                        if done.is_ok() && verdict != "agreed" {
                            log.changed.push(Changed { id, at, text, verdict, why });
                        }
                    }
                }
                Err(e) => {
                    log.error = e;
                    break;
                }
            }
        }
        let run = run.into_inner().unwrap();
        (log.cost_usd, log.secs, log.left) = (run.cost_usd, started.elapsed().as_secs(), left);
        log
    }

    /// One turn: each decision with the messages around it; a verdict for each.
    async fn review_batch(&self, w: &super::decide::Writer, project: &str, batch: &[(u64, String, Mark)], run: &Mutex<Run>) -> Result<Vec<(String, String, Option<u64>, String)>, String> {
        let (prompt, humans) = prompt(project, batch)?;
        let ids: Vec<String> = batch.iter().map(|(_, id, _)| id.clone()).collect();
        self.decisions_turn(w, &prompt, run, prompt.len() / 4, &|_| {}, |v: &Value| read(v, &ids, &humans)).await
    }
}

/// The question for a batch, and the human's messages shown with each decision.
fn prompt(project: &str, batch: &[(u64, String, Mark)]) -> Result<(String, Vec<(String, HashSet<u64>)>), String> {
    let mut text = String::new();
    let mut humans: Vec<(String, HashSet<u64>)> = Vec::new();
    for (recap, id, m) in batch {
        let msgs = recaps::messages(project, *recap)?;
        let near: Vec<&Message> = msgs.iter().filter(|x| x.seq + AROUND >= m.at && x.seq <= m.at + AROUND).collect();
        humans.push((id.clone(), near.iter().filter(|x| x.from == "you").map(|x| x.seq).collect()));
        text.push_str(&format!("\n## {id}: {} (recorded at #{})\n", m.text, m.at));
        for x in near {
            let s = said(x);
            if s.is_empty() {
                continue;
            }
            let who = if x.from == "you" { "human" } else { "agent" };
            text.push_str(&format!("#{} {who}: {s}\n", x.seq));
        }
    }
    let prompt = format!(
        "A chat between a human and AI agents was summed up, and these were recorded as the human's decisions: rules that hold from \
then on. Some were recorded wrongly. For each, read the messages around it and say which it is:\n\
- \"agreed\": the human asked for it or said yes to it (a short \"好\", \"改\", \"照第二個做\" taking up the proposal just before counts). \
Give agreed_at: the number of the human's message that says so.\n\
The human saying what should or shouldn't be, or that something is a bug (\"X 不應該 Y 吧\"), asks for it: agreed, even said as a question.\n\
- \"question\": the human only asked about it, to learn how it is or would be (\"是 X 嗎？\", \"can we do X?\"), and never said yes.\n\
- \"once\": the human chose it for that time only (\"這次先這樣\", \"for now\"), not as a rule.\n\
- \"unanswered\": an agent put it forward and the human never took it up here.\n\
When unsure, \"agreed\" only if a human message here says yes to what is recorded.\n\
Answer with a JSON object only: {{\"items\": [{{\"id\": \"…\", \"verdict\": \"agreed|question|once|unanswered\", \"agreed_at\": N or null, \"why\": \"one short sentence\"}}]}}, one for each of: {}.\n{text}",
        batch.iter().map(|(_, id, _)| id.as_str()).collect::<Vec<_>>().join(", ")
    );
    Ok((prompt, humans))
}

/// The verdicts, one for each id; an agreed one's agreed_at must be a human message shown with it.
fn read(v: &Value, ids: &[String], humans: &[(String, HashSet<u64>)]) -> Result<Vec<(String, String, Option<u64>, String)>, String> {
    let items = v.get("items").and_then(Value::as_array).ok_or("no \"items\" array")?;
    let mut out = Vec::new();
    for it in items {
        let id = it.get("id").and_then(Value::as_str).ok_or("an item without \"id\"")?.to_string();
        if !ids.contains(&id) {
            return Err(format!("\"{id}\" is not one of those asked about"));
        }
        let verdict = it.get("verdict").and_then(Value::as_str).unwrap_or_default().to_string();
        if !["agreed", "question", "once", "unanswered"].contains(&verdict.as_str()) {
            return Err(format!("{id}: verdict must be agreed, question, once or unanswered, not \"{verdict}\""));
        }
        let agreed_at = it.get("agreed_at").and_then(Value::as_u64);
        if verdict == "agreed" {
            let ok = humans.iter().find(|(i, _)| *i == id).is_some_and(|(_, h)| agreed_at.is_some_and(|a| h.contains(&a)));
            if !ok {
                return Err(format!("{id}: an agreed one's agreed_at is the number of a human message shown with it"));
            }
        }
        let why = it.get("why").and_then(Value::as_str).unwrap_or_default().to_string();
        out.push((id, verdict, agreed_at, why));
    }
    if let Some(miss) = ids.iter().find(|i| !out.iter().any(|(o, ..)| o == *i)) {
        return Err(format!("no verdict for {miss}"));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The prompt for some decisions of a copy of real recaps, to try on a model by hand:
    /// TMPDIR=<dir holding recursiond-test-recaps/<project>> REVIEW_PROJECT=<project> REVIEW_IDS=5.34,5.32
    #[test]
    #[ignore]
    fn print_a_prompt() {
        let project = std::env::var("REVIEW_PROJECT").unwrap();
        let ids: Vec<String> = std::env::var("REVIEW_IDS").unwrap().split(',').map(str::to_string).collect();
        let batch: Vec<(u64, String, Mark)> = recaps::index(&project).iter().flat_map(|r| recaps::numbered(&r.draft).map(|(k, m)| (r.id, format!("{}.{k}", r.id), m.clone())).collect::<Vec<_>>()).filter(|(_, id, _)| ids.contains(id)).collect();
        println!("{}", prompt(&project, &batch).unwrap().0);
    }

    #[test]
    fn a_verdict_not_agreed_makes_a_proposal_that_can_be_put_back() {
        let mut m = Mark { kind: "decision".into(), text: "x".into(), at: 9015, agreed_at: Some(9015), review: "pending".into(), ..Default::default() };
        apply(&mut m, "question", None);
        assert_eq!((m.kind.as_str(), m.was.as_str(), m.review.as_str()), ("proposal", "decision", "question"));
        let mut a = Mark { kind: "decision".into(), text: "y".into(), at: 8, review: "unconfirmed".into(), ..Default::default() };
        apply(&mut a, "agreed", Some(9));
        assert_eq!((a.kind.as_str(), a.agreed_at), ("decision", Some(9)));
    }

    #[test]
    fn an_answer_must_cover_each_and_an_agreed_one_names_a_human_message() {
        let ids = vec!["5.34".to_string(), "5.35".to_string()];
        let humans = vec![("5.34".to_string(), HashSet::from([9015])), ("5.35".to_string(), HashSet::from([9020]))];
        let ok = json!({ "items": [{ "id": "5.34", "verdict": "question", "agreed_at": null, "why": "only asked" }, { "id": "5.35", "verdict": "agreed", "agreed_at": 9020, "why": "said yes" }] });
        assert_eq!(read(&ok, &ids, &humans).unwrap().len(), 2);
        let agent_yes = json!({ "items": [{ "id": "5.34", "verdict": "agreed", "agreed_at": 9016 }, { "id": "5.35", "verdict": "once" }] });
        assert!(read(&agent_yes, &ids, &humans).is_err(), "#9016 is an agent's");
        let short = json!({ "items": [{ "id": "5.34", "verdict": "question" }] });
        assert!(read(&short, &ids, &humans).unwrap_err().contains("5.35"));
    }
}
