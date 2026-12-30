//! A Codex conversation begun again from its own summary (Settings > Agents, off unless the human
//! turns it on). Codex's own compact keeps every message and picture it was ever handed, so a long
//! conversation stays half full after it, and every step sends all of it again. Here a copy of the
//! conversation, in a process of its own, writes a handover; the agent's next turn is then a new
//! conversation, given that, the chat's latest messages and the rules. The chat stays as it is.
//!
//! What each Codex conversation was told of the project and the chat's rules (`Told`) is kept too:
//! it is still in there after a restart of the daemon, and isn't said again.

use super::*;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

/// By its id in the human's settings: off unless listed there (agenttools.rs).
pub const SWITCH: &str = "codex.fresh.on";
/// So full, and it begins again once its turn is over: well before it has no room left, as each of
/// its steps costs what is in it.
const FULL: u64 = 110_000;
/// How long after its turn: what waited for it goes first.
const AFTER: std::time::Duration = std::time::Duration::from_millis(if cfg!(test) { 100 } else { 5_000 });
/// A summary not written by then never will be.
const WAIT: std::time::Duration = std::time::Duration::from_secs(240);
/// Less than this is no summary; more is cut.
const LEAST: usize = 200;
const MOST: usize = 24_000;

const ASK: &str = "Write a handover of this whole conversation, for yourself: it is closed after this, and you go on in a new one that has only your handover, the chat's latest messages and the project's rules (given again by themselves: don't copy them). Use no tools; answer with the handover alone, in the conversation's language, in these parts:\n\
1. Now: what you were last asked, where it stands, what comes next and who is to do it.\n\
2. What the human decided or asked for that still holds, word for word where the wording matters.\n\
3. The work still open: files (with paths), functions, branches, commands that work, what was found, what was fixed. Findings of a review that may still be referred to: each in a line, what it was and what came of it.\n\
4. Known problems, and what isn't proven or tested.\n\
5. Pictures that still matter: what each showed, and its path.\n\
6. What is over: a line each.\n\
Give the message number (#123) of each thing, so that you can read it again with chat_read. Say nothing of the tools you have or lack now, guess nothing, and leave out the closing `<!-- topic … -->` line. At most about 2,000 words.";

/// What a conversation was told once and for all, as digests (empty: there was nothing to tell).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Told {
    /// The CLI's conversation that was told.
    pub cli: String,
    #[serde(default)]
    pub roster: String,
    #[serde(default)]
    pub project: String,
    #[serde(default)]
    pub index: String,
    #[serde(default)]
    pub rules: String,
    #[serde(default)]
    pub own: String,
    #[serde(default)]
    pub roles: String,
    /// How others' long messages come (`about::HOW`).
    #[serde(default)]
    pub how: bool,
}

/// An agent's own summary of the conversation it had before the one it has.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Handover {
    pub text: String,
    /// The last message that conversation was shown.
    pub upto: u64,
    /// The conversation it is of (it stays on disk).
    pub of: String,
    /// Its new conversation is still to be given it.
    #[serde(default)]
    pub owed: bool,
}

pub(super) fn digest(s: &str) -> String {
    use std::hash::{DefaultHasher, Hash, Hasher};
    if s.is_empty() {
        return String::new();
    }
    let mut h = DefaultHasher::new();
    s.hash(&mut h);
    format!("{:016x}", h.finish())
}

/// What it was told, as kept: the text itself if that is it still, else one that is no text now.
fn known(kept: &str, now: &str) -> String {
    if kept == digest(now) { now.to_string() } else if kept.is_empty() { String::new() } else { "\0".into() }
}

/// How the writing of a summary went.
enum Wrote {
    /// Its next turn begins a new conversation.
    Yes,
    /// Stopped by the human, or it left: that is seen to already.
    Stopped,
    No(String),
}

impl Hub {
    /// Whether a compact of this agent is to be a new conversation.
    fn begins_again(&self, panel: &str, m: &Member) -> bool {
        #[cfg(not(test))]
        let on = crate::agenttools::listed(SWITCH);
        #[cfg(test)]
        let on = self.rt(panel, |r| r.fresh_in_test);
        // (What it left running goes with its process; a rewind it owes is Codex's to take.)
        on && m.kind == AgentKind::Codex && m.temp_run.is_none() && m.cli_session_id.is_some() && m.bg_tasks.is_empty() && self.rewind_point(panel, &m.id).is_none()
    }

    /// Its turn is over: with a full conversation and nothing on its way to it, it begins again.
    pub(super) fn room_after_turn(self: &Arc<Self>, panel: &str, member: &str, cwd: &str) {
        let full = |hub: &Hub, panel: &str, member: &str| {
            let m = hub.with_ws(panel, |ws| ws.members.iter().find(|m| m.id == member).cloned())?;
            let at = if m.context_window > 0 { FULL.min(m.context_window * 6 / 10) } else { FULL };
            let tried = hub.rt(panel, |r| r.fresh_failed.contains(member));
            (!m.context_estimated && m.context_used >= at && !tried && hub.begins_again(panel, &m)).then_some(())
        };
        if full(self, panel, member).is_none() {
            return;
        }
        let (hub, panel, member, cwd) = (self.clone(), panel.to_string(), member.to_string(), cwd.to_string());
        let turn = self.rt(&panel, |r| r.turns_started.get(&member).copied());
        tokio::spawn(async move {
            tokio::time::sleep(AFTER).await;
            let same = hub.rt(&panel, |r| !r.round_for(&member) && r.turns_started.get(&member).copied() == turn);
            if same && full(&hub, &panel, &member).is_some() {
                // (At something again: looked at once that is over.)
                let _ = hub.compact(&panel, &member, cwd).await;
            }
        });
    }

    /// The compact of an agent marked as compacting, as a new conversation. False: it is to be the
    /// CLI's own after all.
    pub(super) async fn compact_fresh(self: &Arc<Self>, panel: &str, m: &Member, cwd: &str) -> bool {
        if !self.begins_again(panel, m) {
            return false;
        }
        match self.begin_again(panel, m, cwd).await {
            Wrote::Stopped => true,
            Wrote::Yes => {
                self.rt(panel, |r| r.fresh_failed.remove(&m.id));
                let said = tr!("agent.begunAgain", alias = m.alias, before = m.context_used);
                self.compact_over(panel, &m.id, None, None, Some(said)).await;
                true
            }
            Wrote::No(e) => {
                tracing::warn!(panel, member = m.id, error = e, "no summary to begin again from: Codex's own compact");
                // Its process is started next, as for any compact, unless it was stopped just now.
                let on = self.rt(panel, |r| {
                    r.fresh_stops.remove(&m.id);
                    r.fresh_failed.insert(m.id.clone());
                    let on = r.compacting.contains_key(&m.id);
                    if on {
                        r.compact_starts.insert(m.id.clone(), false);
                    }
                    on
                });
                if on {
                    self.system(panel, &m.id, tr!("agent.noHandover", alias = m.alias, error = e), false);
                }
                !on
            }
        }
    }

    async fn begin_again(self: &Arc<Self>, panel: &str, m: &Member, cwd: &str) -> Wrote {
        // From here a stop ends the compact at once, and with it `stop`: the writer goes.
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let begun = self.rt(panel, |r| {
            let told_to_stop = r.compact_starts.remove(&m.id) == Some(true);
            if r.compacting.contains_key(&m.id) {
                r.fresh_stops.insert(m.id.clone(), stop);
            }
            !told_to_stop
        });
        if !begun {
            self.compact_done(panel, &m.id, None, Some(tr!("chat.stopped"))).await;
            return Wrote::Stopped;
        }
        let started = now_ms();
        let dir = self.member_dir(panel, &m.id).unwrap_or(cwd.to_string());
        let wrote = tokio::select! {
            r = tokio::time::timeout(WAIT, self.handover(m, &dir)) => r.unwrap_or_else(|_| Err(tr!("agent.err.handoverSlow", secs = WAIT.as_secs()))),
            _ = stopped => return Wrote::Stopped,
        };
        let (text, mut usage) = match wrote {
            Ok(w) => w,
            Err(e) => return Wrote::No(e),
        };
        usage.started = Some(started);
        usage.ended = Some(now_ms());
        usage.model = m.running_model.clone().or(m.model.clone());
        self.with_ws(panel, |ws| ws.spent.push(crate::workspace::Spent { ts: now_ms(), from: m.id.clone(), usage }));
        self.mark_dirty(panel);
        // Another account's, or another conversation meanwhile: the summary isn't of what it has.
        let same = |x: &Member| x.cli_session_id == m.cli_session_id && x.account == m.account;
        if !self.with_ws(panel, |ws| ws.members.iter().any(|x| x.id == m.id && same(x))) {
            return Wrote::No(tr!("agent.err.handoverMoved"));
        }
        // Its process has the old conversation open: ended first, the new one starts with its next turn.
        if !self.rt(panel, |r| r.fresh_stops.contains_key(&m.id)) {
            return Wrote::Stopped;
        }
        self.kill(panel, &m.id).await;
        if self.rt(panel, |r| r.fresh_stops.remove(&m.id)).is_none() {
            return Wrote::Stopped;
        }
        let begun = self.with_ws(panel, |ws| {
            let Some(x) = ws.members.iter_mut().find(|x| x.id == m.id).filter(|x| same(x)) else { return false };
            let of = x.cli_session_id.take().unwrap_or_default();
            let upto = x.seen;
            // (No turn of the new conversation to rewind to: before this it starts from the chat.)
            ws.turns.remove(&m.id);
            ws.told.remove(&m.id);
            ws.mode.told.remove(&m.id);
            ws.handovers.insert(m.id.clone(), Handover { text, upto, of, owed: true });
            true
        });
        if !begun {
            return Wrote::No(tr!("agent.err.handoverMoved"));
        }
        self.forget_told(panel, &m.id);
        // On disk at once, whole: the old conversation let go of and the summary are one.
        self.save_now(panel);
        Wrote::Yes
    }

    /// Its conversation was told nothing yet: the members, rules and the rest go with its next turn.
    pub(super) fn forget_told(&self, panel: &str, member: &str) {
        self.rt(panel, |r| {
            r.roster_seen.remove(member);
            r.project_seen.remove(member);
            r.index_seen.remove(member);
            r.rules_seen.remove(member);
            r.agent_seen.remove(member);
            r.roles_seen.remove(member);
            r.todos_seen.remove(member);
            r.hold_told.remove(member);
            r.master_told.remove(member);
        });
    }

    /// First turn since the daemon started: what its conversation was told before counts, as long
    /// as it is that conversation (it holds what it was handed until it is compacted: `codex_compacted`).
    pub(super) fn recall_told(&self, panel: &str, m: &Member, roster: &str) {
        if m.kind != AgentKind::Codex || self.rt(panel, |r| r.roster_seen.contains_key(&m.id)) {
            return;
        }
        let Some(t) = self.with_ws(panel, |ws| ws.told.get(&m.id).filter(|t| m.cli_session_id.as_ref() == Some(&t.cli)).cloned()) else { return };
        let n = self.now_told(panel, m, roster);
        self.rt(panel, |r| {
            let id = || m.id.clone();
            let ver = |same: bool, v: u64| if same { v } else { u64::MAX };
            r.roster_seen.insert(id(), ver(t.roster == digest(roster), r.roster_version));
            r.project_seen.insert(id(), known(&t.project, &n.project));
            if !t.index.is_empty() {
                r.index_seen.insert(id(), known(&t.index, &n.index));
            }
            r.rules_seen.insert(id(), ver(t.rules == digest(&n.rules), r.rules_version));
            r.agent_seen.insert(id(), known(&t.own, &n.own));
            r.roles_seen.insert(id(), known(&t.roles, &n.roles));
        });
    }

    /// Those texts as they are now.
    fn now_told(&self, panel: &str, m: &Member, roster: &str) -> Told {
        Told {
            roster: roster.to_string(),
            project: self.member_brief(panel, &m.id),
            index: self.project_lookup.get().and_then(|f| f(panel)).and_then(|p| self.memory_index(panel, &p.id)).unwrap_or_default(),
            rules: self.with_ws(panel, |ws| ws.settings.rules.clone()),
            own: m.prompt.trim().to_string(),
            roles: crate::roles::standing(&self.member_roles(panel, &m.id)),
            ..Default::default()
        }
    }

    /// Whether its conversation was told how others' long messages come.
    pub(super) fn knows_how(&self, panel: &str, m: &Member) -> bool {
        m.kind == AgentKind::Codex && self.with_ws(panel, |ws| ws.told.get(&m.id).is_some_and(|t| t.how && m.cli_session_id.as_ref() == Some(&t.cli)))
    }

    /// A turn was handed over with all that: kept with the conversation it went to. `m` is the
    /// agent as it was before; `how`: that turn said how long messages come.
    pub(super) fn keep_told(&self, panel: &str, m: &Member, roster: &str, how: bool) {
        self.with_ws(panel, |ws| ws.handovers.get_mut(&m.id).map(|h| h.owed = false));
        if m.kind != AgentKind::Codex {
            return;
        }
        let how = how || self.knows_how(panel, m);
        let now = self.with_ws(panel, |ws| ws.members.iter().find(|x| x.id == m.id).and_then(|x| x.cli_session_id.clone()));
        let Some(cli) = now else { return };
        let n = self.now_told(panel, m, roster);
        let t = Told { cli, roster: digest(&n.roster), project: digest(&n.project), index: digest(&n.index), rules: digest(&n.rules), own: digest(&n.own), roles: digest(&n.roles), how };
        self.with_ws(panel, |ws| ws.told.insert(m.id.clone(), t));
    }

    /// Codex compacted its conversation itself. It keeps what it was handed, but the oldest goes once
    /// that is long, and the rules are in the oldest: told again with its next turn.
    pub(super) fn codex_compacted(&self, panel: &str, member: &str) {
        if self.with_ws(panel, |ws| ws.members.iter().any(|m| m.id == member && m.kind == AgentKind::Codex) && ws.told.remove(member).is_some()) {
            self.forget_told(panel, member);
            self.mark_dirty(panel);
        }
    }

    /// Its process is up, in another conversation than the one it had (that was gone): the agent as
    /// it is now, told nothing yet and shown nothing.
    pub(super) fn lost_conversation(&self, panel: &str, m: &Member) -> Option<Member> {
        let now = self.with_ws(panel, |ws| ws.members.iter().find(|x| x.id == m.id).cloned())?;
        if m.kind != AgentKind::Codex || m.cli_session_id.is_none() || now.cli_session_id == m.cli_session_id {
            return None;
        }
        self.starts_over(panel, &m.id);
        self.with_ws(panel, |ws| {
            ws.turns.remove(&m.id);
            ws.mode.told.remove(&m.id);
        });
        self.update_member(panel, &m.id, |x| x.seen = 0);
        Some(Member { seen: 0, ..now })
    }

    /// Its conversation starts over from the chat (a rewind): it was told nothing yet, and is given
    /// the summary of the one before again.
    pub(super) fn starts_over(&self, panel: &str, member: &str) {
        self.with_ws(panel, |ws| {
            ws.told.remove(member);
            if let Some(h) = ws.handovers.get_mut(member) {
                h.owed = true;
            }
        });
        self.forget_told(panel, member);
    }

    /// The summary, written by a copy of the conversation that is kept nowhere, in a process of its
    /// own: nothing of it shows in the chat, and it has none of Recursion's tools to act with.
    async fn handover(&self, m: &Member, dir: &str) -> Result<(String, crate::workspace::TurnUsage), String> {
        let env = self.env().await;
        let bin = env.codex.clone().ok_or_else(|| tr!("err.noCli", cli = "codex"))?;
        let mut cmd = Command::new(bin);
        cmd.args(["-c", crate::guides::CODEX_NO_DOCS, "-c", "features.hooks=false", "app-server"]).current_dir(dir).env("PATH", &env.path);
        self.accounts.apply(&mut cmd, m.kind, m.account.as_deref());
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
        let mut child = cmd.spawn().map_err(|e| tr!("err.spawn", cli = "codex", error = e))?;
        let mut to = child.stdin.take().ok_or("no stdin")?;
        let mut from = BufReader::new(child.stdout.take().ok_or("no stdout")?).lines();
        // No server of its own: each one Codex has set up is switched off.
        let mcp = self.mcps.codex_config(&[], crate::accounts::dir(&self.accounts.resolve(AgentKind::Codex, m.account.as_deref())));
        let mut fork = json!({ "threadId": m.cli_session_id, "excludeTurns": true, "ephemeral": true, "cwd": dir, "approvalPolicy": "never", "sandbox": "read-only", "config": { "mcp_servers": mcp } });
        if let Some(model) = m.running_model.as_ref().or(m.model.as_ref()) {
            fork["model"] = json!(model);
        }
        let says = |id: u64, method: &str, params: Value| format!("{}\n", json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        let hello = says(1, "initialize", json!({ "clientInfo": { "name": "recursion", "title": "Recursion", "version": env!("CARGO_PKG_VERSION") }, "capabilities": { "experimentalApi": true } }));
        to.write_all(hello.as_bytes()).await.map_err(|e| e.to_string())?;
        let (mut text, mut usage) = (String::new(), crate::workspace::TurnUsage::default());
        loop {
            let line = from.next_line().await.map_err(|e| e.to_string())?.ok_or("Codex exited early")?;
            let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
            let (method, p) = (v["method"].as_str().unwrap_or(""), &v["params"]);
            let next = match (v["id"].as_u64(), method) {
                (Some(_), "") if v["error"].is_object() => return Err(v["error"]["message"].as_str().unwrap_or("Codex refused").to_string()),
                (Some(1), "") => Some(format!("{}\n{}", json!({ "jsonrpc": "2.0", "method": "initialized" }), says(2, "thread/fork", fork.clone()))),
                (Some(2), "") => Some(says(3, "turn/start", json!({ "threadId": v["result"]["thread"]["id"], "input": [{ "type": "text", "text": ASK, "text_elements": [] }], "effort": "low" }))),
                (None, "item/completed") if p["item"]["type"] == "agentMessage" => {
                    // (Words on the way to it aren't it: the last is.)
                    text = p["item"]["text"].as_str().unwrap_or("").to_string();
                    None
                }
                (None, "thread/tokenUsage/updated") => {
                    let n = |k: &str| p["tokenUsage"]["last"][k].as_u64().unwrap_or(0);
                    usage.input += n("inputTokens");
                    usage.cached += n("cachedInputTokens");
                    usage.output += n("outputTokens");
                    None
                }
                (None, "error") if p["willRetry"] != true => return Err(p["error"]["message"].as_str().unwrap_or("Codex reported an error").to_string()),
                (None, "turn/completed") => {
                    if p["turn"]["status"] != "completed" {
                        return Err(p["turn"]["error"]["message"].as_str().unwrap_or("its turn failed").to_string());
                    }
                    break;
                }
                // It asks for something (a command, a file): not here.
                (_, m) if !v["id"].is_null() && !m.is_empty() => Some(format!("{}\n", json!({ "jsonrpc": "2.0", "id": v["id"], "error": { "code": -32601, "message": "not available here: write the handover" } }))),
                _ => None,
            };
            if let Some(n) = next {
                to.write_all(n.as_bytes()).await.map_err(|e| e.to_string())?;
            }
        }
        let _ = child.kill().await;
        about::hide(&mut text);
        let text: String = text.trim().chars().take(MOST).collect();
        if text.chars().count() < LEAST {
            return Err(tr!("agent.err.handoverShort"));
        }
        Ok((text, usage))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::parallel::tests::Chat;
    use std::os::unix::fs::PermissionsExt;

    /// A Codex that answers what is asked of it here, and keeps what it was sent in `log`.
    /// `how`: what it does with the turn that writes the summary.
    fn codex(how: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("fresh-{}", crate::model::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (bin, log) = (dir.join("codex"), dir.join("log"));
        let turn = match how {
            "writes" => format!("printf '%s\\n' '{}' '{}' '{}'",
                json!({ "method": "item/completed", "params": { "item": { "type": "agentMessage", "text": format!("HANDOVER {}\n<!-- topic: x | summary: y -->", "word ".repeat(60)) } } }),
                json!({ "method": "thread/tokenUsage/updated", "params": { "tokenUsage": { "last": { "inputTokens": 900, "cachedInputTokens": 800, "outputTokens": 70 } } } }),
                json!({ "method": "turn/completed", "params": { "turn": { "status": "completed" } } })),
            "fails" => format!("echo '{}'", json!({ "method": "turn/completed", "params": { "turn": { "status": "failed", "error": { "message": "limit" } } } })),
            _ => "sleep 60".into(),
        };
        let script = format!("#!/bin/sh\necho \"$$\" > {0}.pid\nwhile IFS= read -r l; do printf '%s\\n' \"$l\" >> {0}\ncase \"$l\" in\n*'\"initialize\"'*) echo '{{\"id\":1,\"result\":{{}}}}';;\n*'\"thread/fork\"'*) echo '{{\"id\":2,\"result\":{{\"thread\":{{\"id\":\"copy\"}}}}}}';;\n*'\"turn/start\"'*) echo '{{\"id\":3,\"result\":{{}}}}'; {turn};;\nesac\ndone\n", log.display());
        std::fs::write(&bin, script).unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        (bin, log)
    }

    /// "b" is a Codex agent with a long conversation; what it is handed is read as Claude's would be.
    async fn chat(how: &str) -> (Chat, std::path::PathBuf) {
        let c = Chat::new(&["a", "b"]);
        let (bin, log) = codex(how);
        *c.hub.env.write().await = Some((AgentEnv { path: "/usr/bin:/bin".into(), claude: Some("/bin/cat".into()), codex: Some(bin.to_string_lossy().into()) }, std::time::Instant::now()));
        c.hub.rt(&c.p, |r| r.fresh_in_test = true);
        for n in 1..=3 {
            c.hub.push_msg(&c.p, msg(if n == 2 { "b" } else { "you" }, Body::Text { text: format!("old-{n}") }, false));
        }
        c.hub.with_ws(&c.p, |ws| {
            let seen = ws.next_seq;
            let b = ws.member_mut("b").unwrap();
            b.kind = AgentKind::Codex;
            b.cli_session_id = Some("long".into());
            (b.context_used, b.context_window, b.seen) = (120_000, 258_000, seen);
            ws.told.insert("b".into(), Told { cli: "long".into(), how: true, ..Default::default() });
        });
        (c, log)
    }

    /// A compact to its end.
    async fn whole(hub: &Arc<Hub>, p: &str) {
        let m = hub.compact_begin(p, "b", "/tmp").unwrap();
        hub.compact_run(p, &m, "/tmp".into()).await;
    }

    #[tokio::test]
    async fn who_asks_for_it_does_not_wait_for_the_summary() {
        let (c, _) = chat("hangs").await;
        tokio::time::timeout(std::time::Duration::from_secs(1), c.hub.compact(&c.p, "b", "/tmp".into())).await.expect("at once").unwrap();
        assert!(c.hub.is_compacting(&c.p, "b") && c.hub.compact(&c.p, "b", "/tmp".into()).await.is_err());
        // (Stopped before the writer is even there: as soon as it would be.)
        c.hub.stop_member(&c.p, "b").await;
        for _ in 0..100 {
            if !c.hub.is_compacting(&c.p, "b") { break }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert!(!c.hub.is_compacting(&c.p, "b") && b(&c).cli_session_id.as_deref() == Some("long"));
    }

    fn b(c: &Chat) -> Member {
        c.hub.with_ws(&c.p, |ws| ws.member_mut("b").unwrap().clone())
    }

    fn lines(c: &Chat) -> Vec<String> {
        c.hub.with_ws(&c.p, |ws| ws.messages.iter().filter_map(|m| if let Body::System { text } | Body::Error { text } = &m.body { Some(text.clone()) } else { None }).collect())
    }

    /// What its next turn would be handed: caught by a process in the place of Codex.
    async fn handed(c: &mut Chat) -> Option<String> {
        let x = b(c);
        // (Handed as a Claude turn: its words are the same, and there is a process to read them.)
        let mut child = Command::new("/bin/cat").stdin(Stdio::piped()).stdout(Stdio::piped()).kill_on_drop(true).spawn().unwrap();
        let (stdin, out) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
        let rpc = Arc::new(codex::Rpc::for_test("new"));
        c.hub.procs.lock().unwrap().insert((c.p.clone(), "b".into()), Proc { stdin: Arc::new(tokio::sync::Mutex::new(stdin)), child: Arc::new(tokio::sync::Mutex::new(child)), generation: 9, codex: Some(rpc.clone()), acp: None, mcp: vec![], spec: spec(&x), skills: vec![], ro: false, dir: String::new(), hold: None, role: 0 });
        let mut from = BufReader::new(out).lines();
        let read = async {
            let v: Value = serde_json::from_str(&from.next_line().await.unwrap().unwrap()).unwrap();
            rpc.answer_for_test(v["id"].as_u64().unwrap());
            v["params"]["input"].clone()
        };
        let dir = c.p.clone();
        let give = c.hub.deliver(&dir, &x, "/tmp");
        tokio::select! {
            (v, went) = async { tokio::join!(read, give) } => { assert!(went.unwrap()); Some(v.to_string()) }
            _ = tokio::time::sleep(std::time::Duration::from_secs(3)) => None,
        }
    }

    #[tokio::test]
    async fn full_and_through_it_goes_on_in_a_new_conversation_with_its_summary() {
        let (mut c, log) = chat("writes").await;
        c.hub.room_after_turn(&c.p, "b", "/tmp");
        for _ in 0..100 {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            if b(&c).cli_session_id.is_none() && !c.hub.is_compacting(&c.p, "b") { break }
        }
        let x = b(&c);
        assert_eq!((x.cli_session_id, x.status, x.context_used, x.context_estimated), (None, MemberStatus::Idle, 0, true));
        // The copy alone was asked, kept nowhere, with nothing to act with.
        let asked = std::fs::read_to_string(&log).unwrap();
        let fork: Value = asked.lines().map(|l| serde_json::from_str::<Value>(l).unwrap()).find(|v| v["method"] == "thread/fork").unwrap();
        assert_eq!((&fork["params"]["threadId"], &fork["params"]["ephemeral"], &fork["params"]["sandbox"], &fork["params"]["approvalPolicy"]), (&json!("long"), &json!(true), &json!("read-only"), &json!("never")));
        assert!(!c.hub.with_ws(&c.p, |ws| ws.messages.iter().any(|m| matches!(&m.body, Body::Text { text } if text.contains("HANDOVER")) || matches!(m.body, Body::Tool { .. }))), "nothing of it in the chat");
        assert_eq!(c.hub.with_ws(&c.p, |ws| ws.spent.iter().map(|s| (s.from.clone(), s.usage.input, s.usage.cached, s.usage.output)).collect::<Vec<_>>()), [("b".to_string(), 900, 800, 70)]);
        // Nothing new said: no turn. Then what is new, after the summary and the latest of before.
        assert!(!c.hub.deliver(&c.p.clone(), &b(&c), "/tmp").await.unwrap());
        c.hub.push_msg(&c.p, msg("you", Body::Text { text: "and now".into() }, false));
        let t = handed(&mut c).await.unwrap();
        assert!(t.contains("HANDOVER word") && !t.contains("summary: y") && t.contains("Members of this chat"), "{t}");
        assert!(t.contains("old-1") && t.contains("old-2") && t.contains("and now") && t.find("HANDOVER") < t.find("old-1"));
        // Once: the turn after has what is new alone.
        c.hub.with_ws(&c.p, |ws| ws.member_mut("b").unwrap().cli_session_id = Some("new".into()));
        c.hub.push_msg(&c.p, msg("you", Body::Text { text: "more".into() }, false));
        let t = handed(&mut c).await.unwrap();
        assert!(t.contains("more") && !t.contains("HANDOVER") && !t.contains("old-1") && !t.contains("Members of this chat"), "{t}");
    }

    #[tokio::test]
    async fn stopped_while_it_writes_it_keeps_its_conversation_and_the_writer_is_gone() {
        let (c, log) = chat("hangs").await;
        let (hub, p) = (c.hub.clone(), c.p.clone());
        let run = tokio::spawn(async move { whole(&hub, &p).await });
        for _ in 0..100 {
            tokio::time::sleep(std::time::Duration::from_millis(30)).await;
            if std::fs::read_to_string(&log).is_ok_and(|l| l.contains("turn/start")) { break }
        }
        c.hub.stop_member(&c.p, "b").await;
        tokio::time::timeout(std::time::Duration::from_secs(5), run).await.expect("at once").unwrap();
        let x = b(&c);
        assert_eq!((x.cli_session_id.as_deref(), x.status), (Some("long"), MemberStatus::Idle));
        assert!(!c.hub.is_compacting(&c.p, "b") && c.hub.with_ws(&c.p, |ws| ws.handovers.is_empty()));
        let pid = std::fs::read_to_string(log.with_extension("pid")).unwrap();
        let mut gone = false;
        for _ in 0..50 {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            gone = !std::process::Command::new("kill").args(["-0", pid.trim()]).stderr(Stdio::null()).status().unwrap().success();
            if gone { break }
        }
        assert!(gone, "the writer goes with it");
    }

    #[tokio::test]
    async fn one_that_leaves_while_it_writes_comes_back_nowhere() {
        let (c, log) = chat("hangs").await;
        let (hub, p) = (c.hub.clone(), c.p.clone());
        let run = tokio::spawn(async move { whole(&hub, &p).await });
        for _ in 0..100 {
            tokio::time::sleep(std::time::Duration::from_millis(30)).await;
            if std::fs::read_to_string(&log).is_ok_and(|l| l.contains("turn/start")) { break }
        }
        c.hub.remove_agent(&c.p, "b", None).await;
        tokio::time::timeout(std::time::Duration::from_secs(5), run).await.expect("at once").unwrap();
        assert!(c.hub.with_ws(&c.p, |ws| ws.handovers.is_empty() && ws.told.is_empty() && ws.members.len() == 1));
    }

    #[tokio::test]
    async fn without_a_summary_codex_compacts_as_before_and_it_is_not_tried_again_by_itself() {
        let (c, _) = chat("fails").await;
        let m = c.hub.compact_begin(&c.p, "b", "/tmp").unwrap();
        assert!(!c.hub.compact_fresh(&c.p, &m, "/tmp").await, "the CLI's own is next");
        assert!(c.hub.is_compacting(&c.p, "b") && c.hub.rt(&c.p, |r| r.compact_starts.get("b") == Some(&false) && r.fresh_stops.is_empty()));
        assert_eq!(b(&c).cli_session_id.as_deref(), Some("long"));
        assert!(lines(&c).iter().any(|l| *l == tr!("agent.noHandover", alias = "b", error = "limit")));
        c.hub.compact_done(&c.p, "b", None, None).await;
        c.hub.update_member(&c.p, "b", |m| (m.context_used, m.context_estimated) = (120_000, false));
        c.hub.room_after_turn(&c.p, "b", "/tmp");
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        assert!(!c.hub.is_compacting(&c.p, "b") && lines(&c).len() == 2, "{:?}", lines(&c));
    }

    #[tokio::test]
    async fn off_or_with_room_or_with_work_left_running_or_not_codex_it_is_left_as_it_was() {
        let (c, _) = chat("writes").await;
        assert!(c.hub.begins_again(&c.p, &b(&c)));
        assert!(!c.hub.begins_again(&c.p, &Member { kind: AgentKind::Claude, ..b(&c) }));
        c.hub.update_member(&c.p, "b", |m| m.bg_tasks.push(serde_json::from_value(json!({ "id": "t" })).unwrap()));
        assert!(!c.hub.begins_again(&c.p, &b(&c)));
        c.hub.update_member(&c.p, "b", |m| (m.context_used, _) = (90_000, m.bg_tasks.clear()));
        c.hub.room_after_turn(&c.p, "b", "/tmp");
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        assert_eq!(b(&c).cli_session_id.as_deref(), Some("long"));
        c.hub.rt(&c.p, |r| r.fresh_in_test = false);
        c.hub.update_member(&c.p, "b", |m| m.context_used = 200_000);
        c.hub.room_after_turn(&c.p, "b", "/tmp");
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        assert_eq!(b(&c).cli_session_id.as_deref(), Some("long"));
    }

    #[tokio::test]
    async fn back_to_before_the_summary_it_goes_and_after_it_is_given_again() {
        let (c, _) = chat("writes").await;
        whole(&c.hub, &c.p).await;
        let upto = c.hub.with_ws(&c.p, |ws| ws.handovers["b"].upto);
        let after = c.hub.push_msg(&c.p, msg("you", Body::Text { text: "after".into() }, false));
        c.hub.with_ws(&c.p, |ws| {
            ws.handovers.get_mut("b").unwrap().owed = false;
            ws.member_mut("b").unwrap().cli_session_id = Some("new".into());
            ws.turns.insert("b".into(), vec![crate::workspace::TurnMark { upto: after.seq, end: None, point: Some("t".into()) }]);
        });
        c.hub.rewind_to(&c.p, &after.id, "/tmp").await.unwrap();
        assert!(c.hub.with_ws(&c.p, |ws| ws.handovers["b"].owed) && b(&c).cli_session_id.is_none());
        let old = c.hub.with_ws(&c.p, |ws| ws.messages.iter().find(|m| m.from == "you" && m.seq <= upto).unwrap().id.clone());
        c.hub.rewind_to(&c.p, &old, "/tmp").await.unwrap();
        assert!(c.hub.with_ws(&c.p, |ws| ws.handovers.is_empty()) && b(&c).cli_session_id.is_none() && b(&c).seen == 0);
    }

    #[tokio::test]
    async fn after_a_restart_only_what_changed_is_told_again_and_all_to_another_conversation() {
        let (mut c, _) = chat("writes").await;
        c.hub.with_ws(&c.p, |ws| (ws.settings.rules, ws.told) = ("RULE-ONE".into(), Default::default()));
        let say = |c: &Chat, t: &str| c.hub.push_msg(&c.p, msg("you", Body::Text { text: t.into() }, false));
        let restart = |c: &Chat| c.hub.rt(&c.p, |r| *r = Runtime { fresh_in_test: true, ..Default::default() });
        say(&c, "one");
        let t = handed(&mut c).await.unwrap();
        assert!(t.contains("RULE-ONE") && t.contains("Members of this chat"));
        restart(&c);
        say(&c, "two");
        let t = handed(&mut c).await.unwrap();
        assert!(t.contains("two") && !t.contains("RULE-ONE") && !t.contains("Members of this chat"), "{t}");
        restart(&c);
        c.hub.with_ws(&c.p, |ws| ws.settings.rules = "RULE-TWO".into());
        say(&c, "three");
        let t = handed(&mut c).await.unwrap();
        assert!(t.contains("RULE-TWO") && !t.contains("Members of this chat"), "{t}");
        restart(&c);
        c.hub.with_ws(&c.p, |ws| ws.settings.rules = String::new());
        say(&c, "four");
        assert!(handed(&mut c).await.unwrap().contains("removed this chat's rules"));
        restart(&c);
        c.hub.with_ws(&c.p, |ws| (ws.settings.rules, ws.member_mut("b").unwrap().cli_session_id) = ("RULE-TWO".into(), Some("other".into())));
        say(&c, "five");
        let t = handed(&mut c).await.unwrap();
        assert!(t.contains("RULE-TWO") && t.contains("Members of this chat"), "{t}");
    }

    #[tokio::test]
    async fn codex_compacting_by_itself_is_told_the_rules_again() {
        let (mut c, _) = chat("writes").await;
        c.hub.with_ws(&c.p, |ws| ws.settings.rules = "RULE-ONE".into());
        let say = |c: &Chat, t: &str| c.hub.push_msg(&c.p, msg("you", Body::Text { text: t.into() }, false));
        for (n, told) in [(1, true), (2, false), (3, true), (4, false)] {
            if n == 3 {
                c.hub.codex_compacted(&c.p, "b");
            }
            say(&c, &format!("say-{n}"));
            let t = handed(&mut c).await.unwrap();
            assert!(t.contains(&format!("say-{n}")) && t.contains("RULE-ONE") == told && !t.contains("old-1"), "{n} {t}");
        }
    }

    /// A Codex that has lost the conversation: the new one is handed, in that same turn, what one
    /// that joins is.
    #[tokio::test]
    async fn a_conversation_that_is_gone_is_made_up_for_in_the_same_turn() {
        let (c, log) = chat("writes").await;
        let bin = log.with_file_name("codex");
        let script = format!(r##"#!/bin/sh
while IFS= read -r l; do printf '%s\n' "$l" >> {0}
id=$(printf '%s' "$l" | sed 's/.*"id":\([0-9][0-9]*\).*/\1/')
case "$l" in
*'"thread/resume"'*) echo "{{\"id\":$id,\"error\":{{\"message\":\"gone\"}}}}";;
*'"thread/start"'*) echo "{{\"id\":$id,\"result\":{{\"thread\":{{\"id\":\"new\"}}}}}}";;
*'"turn/start"'*) echo "{{\"id\":$id,\"result\":{{\"turn\":{{\"id\":\"t\"}}}}}}";;
*'"method":"initialized"'*) ;;
*) echo "{{\"id\":$id,\"result\":{{}}}}";;
esac
done
"##, log.display());
        std::fs::write(&bin, script).unwrap();
        c.hub.with_ws(&c.p, |ws| ws.settings.rules = "RULE-ONE".into());
        // Told before the restart, as far as is known.
        let m = b(&c);
        c.hub.keep_told(&c.p, &m, "x", true);
        c.hub.procs.lock().unwrap().remove(&(c.p.clone(), "b".to_string()));
        c.hub.push_msg(&c.p, msg("you", Body::Text { text: "and now".into() }, false));
        assert!(c.hub.deliver(&c.p, &m, "/tmp").await.unwrap());
        let sent = std::fs::read_to_string(&log).unwrap();
        let turns: Vec<&str> = sent.lines().filter(|l| l.contains("turn/start")).collect();
        assert_eq!(turns.len(), 1);
        for w in ["RULE-ONE", "Members of this chat", "old-1", "and now"] {
            assert!(turns[0].contains(w), "{w}: {}", turns[0]);
        }
        assert!(b(&c).cli_session_id.as_deref() == Some("new") && c.hub.with_ws(&c.p, |ws| ws.told["b"].cli == "new"));
    }

    #[tokio::test]
    async fn how_long_words_come_is_said_once_and_anothers_picture_by_its_path() {
        let (mut c, _) = chat("writes").await;
        c.hub.with_ws(&c.p, |ws| ws.told.get_mut("b").unwrap().how = false);
        let png = std::path::Path::new("/tmp").join(format!("{}.png", c.p));
        std::fs::write(&png, b"image").unwrap();
        for (n, to) in [("a", 1), ("b", 0)] {
            c.hub.push_msg(&c.p, msg("a", Body::Text { text: "long words ".repeat(40) }, false));
            let mut x = msg("you", Body::Text { text: "look".into() }, false);
            (x.to, x.files) = (vec![n.to_string()], vec![png.to_string_lossy().into()]);
            c.hub.push_msg(&c.p, x);
            let t = handed(&mut c).await.unwrap();
            assert_eq!(t.contains("longer messages come as an entry"), to == 1, "{t}");
            assert_eq!((t.contains("localImage"), t.contains("sent to another agent")), (n == "b", n == "a"), "{t}");
        }
        std::fs::remove_file(png).unwrap();
    }
}
