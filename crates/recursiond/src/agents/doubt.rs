//! A doubt the human raises about an agent's message: "this may not be right" — not that the
//! agent is wrong (the human may be the one who forgot). Checked in the background against the
//! chat's Wiki (decisions.rs) and the messages: the finding goes in a side thread on the message,
//! counts for the decisions it was about, and, when the messages plainly settle it, sets the Wiki
//! right (a decision out of date retired, one unclear rewritten, one missing added). The human
//! only marks; nothing is put to them.

use super::Hub;
use crate::decisions::{self, Event, Item, Judged, Status};
use crate::workspace::{now_ms, Body, Doubt, Thread, ThreadMsg, ThreadStatus};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

/// At most this many decisions are weighed for one doubt.
const CANDIDATES: usize = 16;
/// How much of a decision's message goes with it; of the doubted message, all of it up to this.
const SAID: usize = 600;
const DOUBTED: usize = 4000;
/// Messages after the doubted one read with it (what was said next may settle it).
const AFTER: usize = 6;

/// What checking a doubt can find.
const VERDICTS: &[&str] = &["supported", "misused", "missed", "outdated", "unclear", "missing", "unverified"];

impl Hub {
    /// The human doubts message `msg`: noted, and checked in the background.
    pub fn doubt_mark(self: &Arc<Self>, panel: &str, msg: &str, note: &str) -> Result<(), String> {
        let ok = self.with_ws(panel, |ws| ws.messages.iter().any(|m| m.id == msg && m.from != "you" && matches!(m.body, Body::Text { .. })));
        if !ok {
            return Err("Only an agent's message can be doubted".into());
        }
        let busy = self.with_ws(panel, |ws| ws.doubts.iter().any(|d| d.msg == msg && d.state == "checking"));
        if busy {
            return Ok(());
        }
        self.with_ws(panel, |ws| {
            ws.doubts.retain(|d| d.msg != msg);
            ws.doubts.push(Doubt { msg: msg.into(), note: note.trim().into(), time: now_ms(), state: "checking".into(), verdict: None, thread: None, error: None });
        });
        self.mark_dirty(panel);
        self.emit(self.snapshot(panel));
        let (hub, p, m, n) = (self.clone(), panel.to_string(), msg.to_string(), note.trim().to_string());
        tokio::spawn(async move {
            let r = hub.doubt_check(&p, &m, &n).await;
            hub.with_ws(&p, |ws| {
                if let Some(d) = ws.doubts.iter_mut().find(|d| d.msg == m) {
                    match &r {
                        Ok((verdict, thread)) => {
                            d.state = "done".into();
                            d.verdict = Some(verdict.clone());
                            d.thread = thread.clone();
                        }
                        Err(e) => {
                            d.state = "failed".into();
                            d.error = Some(e.clone());
                        }
                    }
                }
            });
            if let Err(e) = &r {
                tracing::warn!(panel = p, error = e, "checking a doubt");
            }
            hub.mark_dirty(&p);
            hub.emit(hub.snapshot(&p));
        });
        Ok(())
    }

    /// Take a doubt back.
    pub fn doubt_clear(&self, panel: &str, msg: &str) {
        self.with_ws(panel, |ws| ws.doubts.retain(|d| d.msg != msg || d.state == "checking"));
        self.mark_dirty(panel);
        self.emit(self.snapshot(panel));
    }

    /// Check a doubt: (what it found, the thread it is told in).
    async fn doubt_check(&self, panel: &str, msg: &str, note: &str) -> Result<(String, Option<String>), String> {
        let project = self.with_ws(panel, |ws| ws.recaps.iter().find(|r| !r.deleted).map(|r| r.project.clone()));
        let names = self.with_ws(panel, |ws| ws.names());
        let who = |from: &str| if from == "you" { "human".to_string() } else { format!("@{}", names.get(from).cloned().unwrap_or_default()) };
        // The doubted message, what the human asked before it, and what was said after.
        let (doubted, before, after) = self.with_ws(panel, |ws| {
            let i = ws.messages.iter().position(|m| m.id == msg)?;
            let m = ws.messages[i].clone();
            let before = ws.messages[..i].iter().rev().find(|x| x.from == "you" && matches!(x.body, Body::Text { .. })).cloned();
            let after: Vec<_> = ws.messages[i + 1..].iter().filter(|x| matches!(x.body, Body::Text { .. })).take(AFTER).cloned().collect();
            Some((m, before, after))
        })
        .ok_or("the message is gone")?;
        let text = |m: &crate::workspace::Message, n: usize| match &m.body {
            Body::Text { text } => text.chars().take(n).collect::<String>(),
            _ => String::new(),
        };
        // The decisions it may be about: those the message cites, those its author looked up in
        // that turn, and those whose words it shares most.
        let (all, cands) = match &project {
            Some(project) => {
                let (marks, _) = decisions::marks(project, panel);
                let page = decisions::load(project, panel);
                let all = super::decide::current_items(&marks, page.as_ref());
                let since = before.as_ref().map(|b| b.ts).unwrap_or(0);
                let looked: Vec<String> = decisions::events(project, panel).into_iter().filter(|e| e.by == doubted.from && e.time >= since && e.time <= doubted.ts + 60_000).map(|e| e.id).collect();
                let cited = super::decide::numbers_in(&text(&doubted, DOUBTED));
                let words = grams(&format!("{} {note}", text(&doubted, DOUBTED)));
                let mut scored: Vec<(usize, &Item)> = all
                    .iter()
                    .map(|i| {
                        let shared = grams(i.words()).iter().filter(|g| words.contains(*g)).count();
                        let pinned = if cited.contains(&i.at) || looked.contains(&i.id) { 1000 } else { 0 };
                        (pinned + shared, i)
                    })
                    .filter(|(s, _)| *s > 1)
                    .collect();
                scored.sort_by(|a, b| b.0.cmp(&a.0));
                let cands: Vec<Item> = scored.into_iter().take(CANDIDATES).map(|(_, i)| i.clone()).collect();
                (all, cands)
            }
            None => (Vec::new(), Vec::new()),
        };
        // The message each was made at, from its recap.
        let mut said = std::collections::HashMap::new();
        if let Some(project) = &project {
            for r in cands.iter().map(|i| i.recap).filter(|r| *r > 0).collect::<std::collections::HashSet<_>>() {
                if let Ok(ms) = crate::recaps::messages(project, r) {
                    for m in ms.iter().filter(|m| cands.iter().any(|i| i.at == m.seq)) {
                        said.insert(m.seq, format!("{}: {}", who(&m.from), text(m, SAID).replace('\n', " ")));
                    }
                }
            }
        }
        let label = |i: &Item| {
            let same = all.iter().filter(|x| x.at == i.at).count();
            if same > 1 { format!("#{}{}", i.at, (b'a' + all.iter().filter(|x| x.at == i.at).position(|x| x.id == i.id).unwrap_or(0) as u8) as char) } else { format!("#{}", i.at) }
        };
        let list: Vec<String> = cands
            .iter()
            .map(|i| {
                let state = match i.status {
                    Status::Replaced => i.by.as_ref().and_then(|b| all.iter().find(|x| &x.id == b)).map(|b| format!(" [may have been changed by #{}]", b.at)).unwrap_or_default(),
                    Status::NotDecision => " [set aside by the human]".into(),
                    Status::InForce => String::new(),
                };
                format!("{}: {}{state}{}\n    said: {}", label(i), i.words(), if i.chapter.is_empty() { String::new() } else { format!(" (chapter \"{}\")", i.chapter) }, said.get(&i.at).map(String::as_str).unwrap_or("—"))
            })
            .collect();
        let prompt = format!(
            "The human of a chat marked an agent's message as doubtful: they think it may not be right. That is only a doubt: \
the agent may be wrong, or the human may have forgotten or remember it differently. Settle it from the messages alone.

The human's words with the mark: {note_line}

What the human asked before it (#{bseq}): {btext}

The doubted message (#{dseq}, {dwho}):
{dtext}

What was said after it:
{after}

The chat's decisions it may be about (label: the decision, and the start of the message it was made at):
{list}

Answer with only a JSON object, nothing around it:
{{\"verdict\": \"…\", \"ids\": [\"#N\"], \"fix\": {{\"kind\": \"none\", \"id\": \"#N\", \"by\": M, \"text\": \"…\", \"at\": M}}, \"reply\": \"…\"}}

verdict, one of:
- supported: the message agrees with the decisions as they stand (the human may have forgotten one). ids: those it agrees with.
- misused: a decision applies, and the message went against it or used it where it doesn't hold.
- missed: a decision applies that the message didn't follow, as if it wasn't looked up.
- outdated: the message followed a decision a later message changed. fix: retire it, by: the number of the message that changed it.
- unclear: a decision's words led the message astray. fix: rewrite, text: the same decision said so it can't be misread (its scope too).
- missing: the messages settled a rule no decision holds, and the message went against it. fix: add, text: the rule, at: the human's message that settled it.
- unverified: the messages don't settle it. No fix.
Rules:
- Change the decisions (a fix other than none) only when the messages plainly settle it; when in doubt, unverified.
- ids: the labels of the decisions the finding is about.
- reply: two to four sentences to the human, in their language: what the decisions and messages say, with #numbers, and what was done.",
            note_line = if note.is_empty() { "(none)".to_string() } else { note.to_string() },
            bseq = before.as_ref().map(|b| b.seq).unwrap_or(0),
            btext = before.as_ref().map(|b| text(b, 1500)).unwrap_or_default(),
            dseq = doubted.seq,
            dwho = who(&doubted.from),
            dtext = text(&doubted, DOUBTED),
            after = if after.is_empty() { "(nothing yet)".to_string() } else { after.iter().map(|m| format!("#{} {}: {}", m.seq, who(&m.from), text(m, 800))).collect::<Vec<_>>().join("\n") },
            list = if list.is_empty() { "(none found)".to_string() } else { list.join("\n") },
        );
        let label_id = |l: &Value| -> Option<String> {
            let raw = match l {
                Value::Number(n) => n.to_string(),
                Value::String(s) => s.trim().trim_start_matches('#').to_string(),
                _ => return None,
            };
            cands.iter().find(|i| label(i).trim_start_matches('#') == raw).map(|i| i.id.clone())
        };
        let w = self.decisions_writer(panel).await?;
        let run = Mutex::new(super::decide::Run::default());
        let last_seq = self.with_ws(panel, |ws| ws.next_seq);
        let answer = self
            .decisions_turn(&w, &prompt, &run, 400, &|_| {}, |v| {
                let verdict = v["verdict"].as_str().unwrap_or("");
                if !VERDICTS.contains(&verdict) {
                    return Err(format!("verdict \"{verdict}\" is not one of {}", VERDICTS.join(", ")));
                }
                let fix = &v["fix"];
                let kind = fix["kind"].as_str().unwrap_or("none");
                match kind {
                    "none" => {}
                    "retire" | "rewrite" if label_id(&fix["id"]).is_none() => return Err(format!("fix {kind}: id must be one of the decisions listed")),
                    "retire" if fix["by"].as_u64().is_none_or(|b| b == 0 || b > last_seq) => return Err("fix retire: by must be the number of the message that changed it".into()),
                    "rewrite" if fix["text"].as_str().is_none_or(|t| t.trim().is_empty()) => return Err("fix rewrite: give the text".into()),
                    "add" if fix["text"].as_str().is_none_or(|t| t.trim().is_empty()) || fix["at"].as_u64().is_none_or(|a| a > last_seq) => return Err("fix add: give the text, and at: the human's message that settled it".into()),
                    "retire" | "rewrite" | "add" => {}
                    k => return Err(format!("fix kind \"{k}\" is not none, retire, rewrite or add")),
                }
                Ok(v.clone())
            })
            .await?;
        let verdict = answer["verdict"].as_str().unwrap_or("unverified").to_string();
        let ids: Vec<String> = answer["ids"].as_array().map(|a| a.iter().filter_map(&label_id).collect()).unwrap_or_default();
        let reply = answer["reply"].as_str().unwrap_or("").trim().to_string();
        // Counted for the decisions it was about, against their words now.
        if let Some(project) = &project {
            let now = now_ms();
            let evs: Vec<Event> = ids.iter().filter_map(|id| all.iter().find(|i| &i.id == id)).map(|i| Event { time: now, kind: verdict.clone(), id: i.id.clone(), by: msg.into(), v: i.version() }).collect();
            decisions::log(project, panel, &evs);
            self.doubt_fix(project, panel, &answer["fix"], &label_id, &all, &reply, &doubted.seq);
        }
        // The finding, in a side thread on the message.
        let thread = self.with_ws(panel, |ws| {
            ws.next_thread += 1;
            let mut msgs = Vec::new();
            msgs.push(ThreadMsg { from: "you".into(), text: if note.is_empty() { crate::tr!("doubt.marked") } else { format!("{} {note}", crate::tr!("doubt.marked")) }, ts: now_ms() });
            msgs.push(ThreadMsg { from: "memory".into(), text: format!("**{}**\n\n{reply}", crate::tr!(&format!("doubt.v.{verdict}"))), ts: now_ms() });
            let quote: String = text(&doubted, 300);
            let t = Thread { id: crate::model::new_id(), num: ws.next_thread, msg: msg.into(), quote, whole: true, agent: doubted.from.clone(), fork: None, messages: msgs, status: ThreadStatus::Waiting, updated: now_ms(), removed: false };
            ws.threads.push(t.clone());
            t
        });
        self.emit_thread(panel, &thread);
        if let Some(project) = &project {
            self.emit(json!({ "t": "decisions_changed", "project": project, "chat": panel }));
        }
        Ok((verdict, Some(thread.id)))
    }

    /// Set the Wiki right as a checked doubt found: retire, rewrite or add a decision.
    #[allow(clippy::too_many_arguments)]
    fn doubt_fix(&self, project: &str, chat: &str, fix: &Value, label_id: &dyn Fn(&Value) -> Option<String>, all: &[Item], reply: &str, at: &u64) {
        let kind = fix["kind"].as_str().unwrap_or("none");
        if kind == "none" {
            return;
        }
        let (marks, upto) = decisions::marks(project, chat);
        let mut page = decisions::load(project, chat).unwrap_or_else(|| {
            let mut p = decisions::apply(None, &marks, upto, &[], &decisions::Answer::default(), "all", now_ms());
            p.basis = String::new();
            p.log.clear();
            p
        });
        let why: String = reply.chars().take(200).collect();
        match kind {
            "retire" | "rewrite" => {
                let Some(id) = label_id(&fix["id"]) else { return };
                let by_at = fix["by"].as_u64();
                let by = by_at.and_then(|b| all.iter().find(|i| i.at == b).map(|i| i.id.clone()));
                let item = page.items.iter_mut().chain(page.added.iter_mut()).find(|i| i.id == id);
                let Some(i) = item else { return };
                if kind == "retire" {
                    i.status = Status::Replaced;
                    i.by = by;
                    i.why = match by_at {
                        Some(b) => format!("#{b}: {why}"),
                        None => why,
                    };
                    i.judged = Judged::Check;
                } else if let Some(t) = fix["text"].as_str() {
                    i.rewritten = Some(t.trim().to_string());
                }
            }
            "add" => {
                let (Some(t), Some(src)) = (fix["text"].as_str(), fix["at"].as_u64()) else { return };
                let chapter = label_id(&fix["id"]).and_then(|id| all.iter().find(|i| i.id == id).map(|i| i.chapter.clone())).unwrap_or_default();
                page.added.retain(|i| i.at != src);
                page.added.push(Item { id: format!("m.{src}"), at: src, recap: 0, text: t.trim().to_string(), status: Status::InForce, by: None, why: format!("#{at}"), judged: Judged::Check, chapter, important: false, rewritten: None });
            }
            _ => return,
        }
        let _ = decisions::save(project, chat, &page);
    }
}

/// The pairs of letters (and whole words) a text is made of, for telling which decisions share its words.
fn grams(t: &str) -> std::collections::HashSet<String> {
    let mut out = std::collections::HashSet::new();
    let low = t.to_lowercase();
    let chars: Vec<char> = low.chars().collect();
    for w in chars.windows(2) {
        if w.iter().all(|c| !c.is_ascii() && c.is_alphanumeric()) {
            out.insert(w.iter().collect());
        }
    }
    for w in low.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').filter(|w| w.len() > 2) {
        out.insert(w.to_string());
    }
    out
}
