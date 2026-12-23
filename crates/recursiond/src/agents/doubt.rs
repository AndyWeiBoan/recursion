//! A doubt the human raises about part of an agent's message: they quote it in the box, as they
//! would to answer it, and say what bothers them. Only a doubt, not that the agent is wrong (the
//! human may be the one who forgot). Checked when the chat's Wiki is next sorted
//! (decisions.rs) and the messages: the finding goes on the question that raised it and counts
//! for the decisions it was about. When the messages plainly settle it, the Wiki is set right (a
//! decision out of date retired, one that misled rewritten, one missing added): only with a
//! message given as evidence, whose words are checked to be in it, and kept as a correction
//! (decisions::Fix), which tidying the Wiki doesn't touch. The human only
//! marks; nothing is put to them.

use super::Hub;
use crate::decisions::{self, Event, Fix, Item, Status};
use crate::workspace::{now_ms, Body, Doubt, Message};
use serde_json::{json, Value};
use std::sync::Mutex;

/// At most this many decisions are weighed for one doubt.
const CANDIDATES: usize = 16;
/// How much of a decision's message goes with it; of the doubted message, all of it up to this.
const SAID: usize = 600;
const DOUBTED: usize = 4000;
/// Messages after the doubted one read with it (what was said next may settle it).
const AFTER: usize = 6;
/// Evidence quoted from a message must be at least this long to count (a word or two is in anything).
const QUOTE_MIN: usize = 6;

/// What checking a doubt can find, and the change to the Wiki each may make.
const VERDICTS: &[(&str, &str)] = &[("supported", "none"), ("misused", "none"), ("missed", "none"), ("outdated", "retire"), ("unclear", "rewrite"), ("missing", "add"), ("unverified", "none")];

impl Hub {
    /// Mark the doubt for the next Wiki sort.
    pub fn doubt_mark(&self, panel: &str, msg: &str, quote: &str, note: &str, ask: Option<String>) -> Result<(), String> {
        self.with_ws(panel, |ws| {
            let seq = ws.messages.iter().find(|m| m.id == msg && m.from != "you" && m.from != "system" && !m.streaming && matches!(m.body, Body::Text { .. }))
                .map(|m| m.seq).ok_or("Only a finished agent message can be doubted")?;
            if ws.doubts.iter().any(|d| d.msg == msg && d.ask == ask && matches!(d.state.as_str(), "pending" | "checking")) {
                return Ok(());
            }
            ws.doubts.retain(|d| d.msg != msg || d.ask != ask);
            ws.doubts.push(Doubt { msg: msg.into(), seq, quote: quote.trim().into(), note: note.trim().into(), ask, time: now_ms(), state: "pending".into(), verdict: None, report: None, thread: None, error: None });
            Ok::<(), String>(())
        })?;
        self.mark_dirty(panel);
        self.emit(self.snapshot(panel));
        // What was doubted, and by whom: the human found it wrong (a 👎, a quoted doubt).
        if let Some((from, seq, said)) = self.with_ws(panel, |ws| ws.messages.iter().find(|m| m.id == msg).map(|m| (m.from.clone(), m.seq, match &m.body { Body::Text { text } => text.chars().take(200).collect::<String>(), _ => String::new() }))) {
            let what = if quote.trim().is_empty() { said } else { quote.trim().to_string() };
            self.remember(panel, &from, "doubt", &what, note.trim(), vec![seq]);
        }
        if let Some(project) = self.with_ws(panel, |ws| ws.recaps.iter().find(|r| !r.deleted).map(|r| r.project.clone())) {
            self.emit(json!({ "t": "decisions_doubts_changed", "project": project, "chat": panel }));
        }
        Ok(())
    }

    /// Store the quoted doubts on the message that raised them. Returns whether it raised one.
    pub(super) fn doubts_in(&self, panel: &str, ask: &str, text: &str, doubts: &[u64]) -> bool {
        if doubts.is_empty() {
            return false;
        }
        let note = crate::workspace::without_quotes(text).trim().to_string();
        let quoted: Vec<(String, String)> = self.with_ws(panel, |ws| {
            crate::workspace::quote_blocks(text)
                .into_iter()
                .filter(|(seq, _)| doubts.contains(seq))
                .filter_map(|(seq, quote)| ws.messages.iter().find(|m| m.seq == seq).map(|m| (m.id.clone(), quote)))
                .collect()
        });
        let mut marked = false;
        for (msg, quote) in quoted {
            match self.doubt_mark(panel, &msg, &quote, &note, Some(ask.to_string())) {
                Ok(()) => marked = true,
                Err(e) => tracing::warn!(panel, error = e, "marking a doubt"),
            }
        }
        marked
    }

    /// The pending labels at the start of this Wiki sort. New ones wait for the next sort.
    pub(super) fn pending_doubts(&self, panel: &str) -> Vec<Doubt> {
        self.with_ws(panel, |ws| ws.doubts.iter().filter(|d| matches!(d.state.as_str(), "pending" | "failed")).cloned().collect())
    }

    pub(super) async fn check_wiki_doubts(&self, project: &str, panel: &str, pending: Vec<Doubt>) {
        for doubt in pending {
            let same = |d: &Doubt| d.msg == doubt.msg && d.ask == doubt.ask && d.time == doubt.time;
            if !self.with_ws(panel, |ws| {
                let Some(d) = ws.doubts.iter_mut().find(|d| same(d) && matches!(d.state.as_str(), "pending" | "failed")) else {
                    return false;
                };
                d.state = "checking".into();
                d.error = None;
                true
            }) {
                continue;
            }
            self.mark_dirty(panel);
            self.emit(self.snapshot(panel));
            let result = self.doubt_check(project, panel, &doubt).await;
            self.with_ws(panel, |ws| {
                if let Some(d) = ws.doubts.iter_mut().find(|d| same(d)) {
                    match result {
                        Ok((verdict, report)) => {
                            d.state = "done".into();
                            d.verdict = Some(verdict);
                            d.report = Some(report);
                        }
                        Err(e) => {
                            tracing::warn!(panel, error = e, "checking a doubt while sorting the Wiki");
                            d.state = "failed".into();
                            d.error = Some(e);
                        }
                    }
                }
            });
            self.mark_dirty(panel);
            self.emit(self.snapshot(panel));
        }
    }

    /// Take a doubt back (not one being checked).
    pub fn doubt_clear(&self, panel: &str, msg: &str) {
        self.with_ws(panel, |ws| ws.doubts.retain(|d| d.msg != msg || d.ask.is_some() || d.state == "checking"));
        self.mark_dirty(panel);
        self.emit(self.snapshot(panel));
    }

    /// A message of the chat by its number, still in it or put away in a recap.
    pub(super) fn message_at(&self, panel: &str, seq: u64) -> Option<Message> {
        self.with_ws(panel, |ws| ws.messages.iter().find(|m| m.seq == seq).cloned()).or_else(|| self.recap_messages(panel, Some((seq, seq))).into_iter().find(|m| m.seq == seq))
    }

    /// Check a doubt and return its verdict and inline report.
    async fn doubt_check(&self, project: &str, panel: &str, doubt: &Doubt) -> Result<(String, String), String> {
        let msg = &doubt.msg;
        let quote = &doubt.quote;
        let note = &doubt.note;
        let ask = doubt.ask.as_deref();
        let names = self.with_ws(panel, |ws| ws.names());
        let who = |from: &str| if from == "you" { "human".to_string() } else { format!("@{}", names.get(from).cloned().unwrap_or_default()) };
        // The source may have moved to a recap before this Wiki sort.
        let range = (doubt.seq != 0).then(|| (doubt.seq.saturating_sub(100), doubt.seq.saturating_add(100)));
        let mut messages = self.recap_messages(panel, range);
        self.with_ws(panel, |ws| messages.extend(ws.messages.iter().filter(|m| range.is_none_or(|(from, to)| (from..=to).contains(&m.seq))).cloned()));
        messages.sort_by_key(|m| m.seq);
        messages.dedup_by_key(|m| m.seq);
        let i = messages.iter().position(|m| &m.id == msg).ok_or("the message is gone")?;
        let doubted = &messages[i];
        let before = messages[..i].iter().rev().find(|m| m.from == "you" && matches!(m.body, Body::Text { .. }));
        let after: Vec<_> = messages[i + 1..].iter().filter(|m| matches!(m.body, Body::Text { .. })).take(AFTER).collect();
        let text = |m: &Message, n: usize| match &m.body {
            Body::Text { text } => text.chars().take(n).collect::<String>(),
            _ => String::new(),
        };
        // This chat's decisions in the project's Wiki: the messages they point to are the ones read here.
        let (marks, _) = decisions::marks(project);
        let all: Vec<Item> = super::decide::current_items(project, &marks, decisions::load(project).as_ref()).into_iter().filter(|i| i.chat == panel).collect();
        // The decisions it may be about: those the message cites, those its author looked up in
        // that turn, and those whose words it shares most.
        let cands: Vec<Item> = {
            let since = before.as_ref().map(|b| b.ts).unwrap_or(0);
            let looked: Vec<String> = decisions::events(project).into_iter().filter(|e| e.by == doubted.from && e.time >= since && e.time <= doubted.ts + 60_000).map(|e| e.id).collect();
            let cited = super::decide::numbers_in(&text(&doubted, DOUBTED));
            let words = grams(&format!("{quote} {note} {}", text(&doubted, DOUBTED)));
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
            scored.into_iter().take(CANDIDATES).map(|(_, i)| i.clone()).collect()
        };
        // The message each was made at.
        let said: std::collections::HashMap<u64, String> = cands.iter().filter_map(|i| self.message_at(panel, i.at).map(|m| (i.at, format!("{}: {}", who(&m.from), text(&m, SAID).replace('\n', " "))))).collect();
        let label = |i: &Item| {
            let same: Vec<&Item> = all.iter().filter(|x| x.at == i.at).collect();
            if same.len() > 1 { format!("#{}{}", i.at, (b'a' + same.iter().position(|x| x.id == i.id).unwrap_or(0) as u8) as char) } else { format!("#{}", i.at) }
        };
        let list: Vec<String> = cands
            .iter()
            .map(|i| {
                let state = match i.status {
                    Status::Replaced => i.by.as_ref().and_then(|b| all.iter().find(|x| &x.id == b)).map(|b| format!(" [may have been changed by #{}]", b.at)).unwrap_or_default(),
                    Status::NotDecision => " [set aside by the human]".into(),
                    Status::Out => " [moved out of the Wiki]".into(),
                    Status::InForce => String::new(),
                };
                format!("{}: {}{state}{}\n    said: {}", label(i), i.words(), if i.chapter.is_empty() { String::new() } else { format!(" (chapter \"{}\")", i.chapter) }, said.get(&i.at).map(String::as_str).unwrap_or("—"))
            })
            .collect();
        let prompt = format!(
            "The human of a chat doubts part of an agent's message: they think it may not be right. It is only a doubt: the agent \
may be wrong, or the human may have forgotten or remember it differently. Settle it from the messages alone.

The part doubted: {quote_line}
What the human asked about it: {note_line}

What the human asked before the message (#{bseq}): {btext}

The doubted message (#{dseq}, {dwho}):
{dtext}

What was said after it:
{after}

The chat's decisions it may be about (label: the decision, and the start of the message it was made at):
{list}

Answer with only a JSON object, nothing around it:
{{\"verdict\": \"…\", \"ids\": [\"#N\"], \"fix\": {{\"id\": \"#N\", \"text\": \"…\", \"at\": M, \"quote\": \"…\", \"why\": \"…\"}}, \"reply\": \"…\"}}

verdict, one of:
- supported: the message agrees with the decisions as they stand (the human may have forgotten one). ids: those it agrees with.
- misused: a decision applies, and the message went against it or used it where it doesn't hold.
- missed: a decision applies that the message didn't follow, as if it wasn't looked up.
- outdated: the message followed a decision that a later message of the human changed. fix: id: that decision; at: the number of \
the human's message that changed it; quote: its words that say so, copied exactly.
- unclear: a decision's words led the message astray. fix: id: that decision; text: the same decision said so it can't be misread \
(its scope too); at: the message that shows what was meant (the decision's own, or a later one of the human); quote: its words, copied exactly.
- missing: the human settled a rule in a message that no decision holds, and the message went against it. fix: text: the rule; at: \
that message of the human; quote: its words that settle it, copied exactly; id: the decision nearest to it in subject, if any.
- unverified: the messages don't settle it.
Rules:
- fix only with outdated, unclear or missing, and only when the message you give plainly settles it; it is checked that the quote is \
in that message word for word. Otherwise answer unverified, or leave fix out. why: what changed, in a sentence.
- ids: the labels of the decisions the finding is about.
- reply: two to four sentences to the human, in their language: what the decisions and messages say, with #numbers.",
            quote_line = if quote.is_empty() { "(the whole message)".to_string() } else { quote.to_string() },
            note_line = if note.is_empty() { "(nothing said)".to_string() } else { note.to_string() },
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
        // The answer, its fix checked against the messages.
        let (verdict, ids, fix, reply) = self
            .decisions_turn(&w, &prompt, &run, 400, &|_| {}, |v| {
                let verdict = v["verdict"].as_str().unwrap_or("");
                let Some((_, allowed)) = VERDICTS.iter().find(|(k, _)| *k == verdict) else {
                    return Err(format!("verdict \"{verdict}\" is not one of {}", VERDICTS.iter().map(|(k, _)| *k).collect::<Vec<_>>().join(", ")));
                };
                let ids: Vec<String> = v["ids"].as_array().map(|a| a.iter().filter_map(&label_id).collect()).unwrap_or_default();
                let reply = v["reply"].as_str().unwrap_or("").trim().to_string();
                let fix = match (*allowed, v["fix"].is_object()) {
                    ("none", _) | (_, false) => None,
                    (kind, true) => Some(self.doubt_fix_checked(panel, kind, &v["fix"], &label_id, &all, msg, ask).map_err(|e| format!("{e}. Give a fix the messages settle, or answer unverified with no fix"))?),
                };
                Ok((verdict.to_string(), ids, fix, reply))
            })
            .await?;
        // Kept, then told: a correction counts only once it is saved.
        let mut saved = None;
        if let Some(f) = &fix {
            match decisions::fix(project, panel, f, "doubt") {
                Ok(()) => saved = Some(f.kind.clone()),
                Err(e) => tracing::warn!(panel, error = e, "keeping a correction"),
            }
        }
        let now = now_ms();
        let evs: Vec<Event> = ids.iter().filter_map(|id| all.iter().find(|i| &i.id == id)).map(|i| Event { time: now, kind: verdict.clone(), id: i.id.clone(), by: ask.unwrap_or(msg).to_string(), v: i.version() }).collect();
        decisions::log(project, panel, &evs);
        let outcome = match saved.as_deref() {
            Some(k) => crate::tr!(&format!("doubt.fixed.{k}")),
            None if fix.is_some() => crate::tr!("doubt.fixFailed"),
            None => crate::tr!("doubt.noChange"),
        };
        Ok((verdict, format!("{reply}\n\n_{outcome}_")))
    }

    /// The correction an answer asks for, checked against the messages: the message it gives as
    /// evidence is there and has the quoted words; a decision retired was made before it, by a
    /// message of the human's; one added is settled in a message of the human's.
    fn doubt_fix_checked(&self, panel: &str, kind: &str, fix: &Value, label_id: &dyn Fn(&Value) -> Option<String>, all: &[Item], doubt: &str, ask: Option<&str>) -> Result<Fix, String> {
        let at = fix["at"].as_u64().ok_or("fix: at must be the number of the message that settles it")?;
        let quote = fix["quote"].as_str().unwrap_or("").trim().to_string();
        if quote.chars().count() < QUOTE_MIN {
            return Err("fix: quote must copy the words of that message that settle it".into());
        }
        let m = self.message_at(panel, at).ok_or_else(|| format!("fix: there is no message #{at}"))?;
        if ask == Some(m.id.as_str()) {
            return Err("fix: the question raising the doubt is not evidence of a decision".into());
        }
        let said = match &m.body {
            Body::Text { text } => text.clone(),
            _ => String::new(),
        };
        let squash = |s: &str| s.split_whitespace().collect::<String>();
        if !squash(&said).contains(&squash(&quote)) {
            return Err(format!("fix: message #{at} doesn't have those words"));
        }
        let target = label_id(&fix["id"]).and_then(|id| all.iter().find(|i| i.id == id));
        let text = fix["text"].as_str().unwrap_or("").trim().to_string();
        let why = fix["why"].as_str().unwrap_or("").trim().to_string();
        let made = |kind: &str, id: String, v: String, text: String, chapter: String| Fix { time: now_ms(), kind: kind.into(), id, v, text, chapter, at, quote: quote.clone(), why: why.clone(), doubt: doubt.into(), chat: panel.to_string(), when: 0 };
        match kind {
            "retire" => {
                let t = target.ok_or("fix: id must be one of the decisions listed")?;
                if m.from != "you" {
                    return Err(format!("fix: #{at} is not the human's: only the human changes a decision"));
                }
                if at <= t.at {
                    return Err(format!("fix: #{at} came before the decision (#{}): only a later message changes it", t.at));
                }
                Ok(made("retire", t.id.clone(), t.version(), String::new(), String::new()))
            }
            "rewrite" => {
                let t = target.ok_or("fix: id must be one of the decisions listed")?;
                if text.is_empty() {
                    return Err("fix: give the text".into());
                }
                if at != t.at && (m.from != "you" || at < t.at) {
                    return Err(format!("fix: #{at} must be the decision's own message or a later one of the human's"));
                }
                Ok(made("rewrite", t.id.clone(), t.version(), text, String::new()))
            }
            "add" => {
                if text.is_empty() {
                    return Err("fix: give the text".into());
                }
                if m.from != "you" {
                    return Err(format!("fix: #{at} is not the human's: only the human settles a rule"));
                }
                let chapter = target.map(|t| t.chapter.clone()).unwrap_or_default();
                Ok(made("add", format!("m.{at}.{}", now_ms()), String::new(), text, chapter))
            }
            _ => Err("fix: not one this verdict makes".into()),
        }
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
