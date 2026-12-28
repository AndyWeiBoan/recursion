//! Threads: a side discussion about one message, with the agent that wrote it.
//!
//! Each reply runs in a fork of the agent's main conversation (Claude `--resume … --fork-session`,
//! Codex `thread/fork`), so it knows everything up to that point while the main chat and the other
//! agents never see the side talk. Thread turns are read-only (no edits, no shell): they are for
//! discussing, and nobody is watching the main chat's approval cards for them.

use crate::i18n::tr;
use super::{msg, AgentEnv, Hub};
use crate::workspace::{display_tool_name, now_ms, summarize_tool, tool_result_text, AgentKind, Body, Member, Thread, ThreadLive, ThreadMsg, ThreadRef, ThreadStatus, ThreadTool};
use serde_json::{json, Value};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;

const QUOTE_MAX: usize = 1200;
const TURN_TIMEOUT: Duration = Duration::from_secs(600);

const BRING_BACK: &str = "The human wants to take this thread's conclusion back to the main chat. \
Write it as a short message for everyone there: what was asked, what you concluded, and any decision or next step. \
A few sentences or a short list; no greeting, do not mention 'this thread'. \
Write it in the language the human used in this thread.";

impl Hub {
    pub(super) fn emit_thread(&self, panel: &str, t: &Thread) {
        self.emit(json!({ "t": "ws_thread", "panel": panel, "thread": t }));
        self.mark_dirty(panel);
    }

    fn update_thread(&self, panel: &str, id: &str, f: impl FnOnce(&mut Thread)) -> Option<Thread> {
        let t = self.with_ws(panel, |ws| {
            let t = ws.threads.iter_mut().find(|t| t.id == id)?;
            f(t);
            t.updated = now_ms();
            Some(t.clone())
        })?;
        self.emit_thread(panel, &t);
        Some(t)
    }

    /// Start a thread about `msg` (a main-chat message by an agent) with the human's first message.
    pub async fn thread_open(self: &Arc<Self>, panel: &str, msg_id: &str, quote: &str, text: &str, cwd: String) -> Result<String, String> {
        let text = text.trim();
        if text.is_empty() {
            return Err(tr!("err.emptyMessage"));
        }
        let (author, whole) = self
            .with_ws(panel, |ws| {
                let m = ws.messages.iter().find(|m| m.id == msg_id)?;
                let whole = if let Body::Text { text } = &m.body { text.clone() } else { String::new() };
                Some((m.from.clone(), whole))
            })
            .ok_or_else(|| tr!("err.noMessage"))?;
        let member = self.with_ws(panel, |ws| ws.members.iter().find(|m| m.id == author).cloned()).ok_or_else(|| tr!("thread.err.authorGone"))?;
        if member.cli_session_id.is_none() {
            return Err(tr!("thread.err.noConversation", alias = member.alias));
        }
        let is_whole = quote.trim().is_empty();
        let quote = if is_whole { whole } else { quote.trim().to_string() };
        let quote: String = quote.chars().take(QUOTE_MAX).collect();
        let t = self.with_ws(panel, |ws| {
            ws.next_thread += 1;
            let t = Thread {
                id: crate::model::new_id(),
                num: ws.next_thread,
                msg: msg_id.to_string(),
                quote,
                whole: is_whole,
                agent: member.id.clone(),
                fork: None,
                messages: vec![],
                status: ThreadStatus::Waiting,
                updated: now_ms(),
                removed: false,
                live: None,
            };
            ws.threads.push(t.clone());
            t
        });
        self.emit_thread(panel, &t);
        self.thread_send(panel, &t.id, text, cwd).await?;
        Ok(t.id)
    }

    /// The human says something in a thread; the agent answers in its fork.
    pub async fn thread_send(self: &Arc<Self>, panel: &str, thread: &str, text: &str, cwd: String) -> Result<(), String> {
        let text = text.trim().to_string();
        if text.is_empty() {
            return Ok(());
        }
        let t = self.with_ws(panel, |ws| ws.threads.iter().find(|t| t.id == thread).cloned()).ok_or_else(|| tr!("thread.notFound"))?;
        if t.status == ThreadStatus::Replying {
            return Err(tr!("thread.err.busy"));
        }
        self.update_thread(panel, thread, |t| {
            t.messages.push(ThreadMsg { from: "you".into(), text: text.clone(), ts: now_ms(), ..Default::default() });
            t.status = ThreadStatus::Replying;
            // Talking in it again puts it back on the list.
            t.removed = false;
        });
        // Everything the agent has not answered yet: a turn that died (daemon restart, error)
        // must not swallow what the human said before it.
        let mut all = t.messages.clone();
        all.push(ThreadMsg { from: "you".into(), text: text.clone(), ts: 0, ..Default::default() });
        let text = unanswered(&all, &t.agent);
        // No fork yet means the agent has never seen this thread: introduce it. After a rewind the
        // fork is new too, so it also gets what was said in the thread before the rewound message.
        let prompt = if t.fork.is_none() {
            let quoted = t.quote.lines().map(|l| format!("> {l}")).collect::<Vec<_>>().join("\n");
            let before = earlier(&all, &t.agent);
            let before = if before.is_empty() { String::new() } else { format!("What was said in this thread so far:\n\n{before}\n\n") };
            format!(
                "[Recursion thread #{}] The human opened a side thread about this part of your earlier reply in the group chat:\n\n{quoted}\n\n\
                 Only you and the human see this thread; the other agents and the main chat do not. You can read files here but not \
                 change anything or run commands. Answer the human directly, in their language.\n\n{before}Human: {text}",
                t.num
            )
        } else {
            text
        };
        let hub = self.clone();
        let (panel, thread) = (panel.to_string(), thread.to_string());
        tokio::spawn(async move { hub.thread_turn(&panel, &thread, prompt, cwd, false).await });
        Ok(())
    }

    /// Start the thread again from the human's message at `at`: it and everything after it go, and
    /// `text` is sent in its place. The agent's fork is dropped; the next reply runs in a new fork
    /// of its main conversation that is told what the thread said before `at`.
    pub async fn thread_rewind(self: &Arc<Self>, panel: &str, thread: &str, at: usize, text: &str, cwd: String) -> Result<(), String> {
        if text.trim().is_empty() {
            return Err(tr!("err.emptyMessage"));
        }
        let t = self.with_ws(panel, |ws| ws.threads.iter().find(|t| t.id == thread).cloned()).ok_or_else(|| tr!("thread.notFound"))?;
        if t.status == ThreadStatus::Replying {
            return Err(tr!("thread.err.busy"));
        }
        if t.messages.get(at).is_none_or(|m| m.from != "you") {
            return Err(tr!("chat.err.rewindGone"));
        }
        self.update_thread(panel, thread, |t| {
            t.messages.truncate(at);
            t.fork = None;
            t.status = ThreadStatus::Waiting;
        });
        self.thread_send(panel, thread, text, cwd).await
    }

    /// Ask the thread's agent for a conclusion and post it to the main chat.
    pub async fn thread_bring(self: &Arc<Self>, panel: &str, thread: &str, cwd: String) -> Result<(), String> {
        let t = self.with_ws(panel, |ws| ws.threads.iter().find(|t| t.id == thread).cloned()).ok_or_else(|| tr!("thread.notFound"))?;
        if t.status == ThreadStatus::Replying {
            return Err(tr!("thread.err.busy"));
        }
        if t.fork.is_none() {
            return Err(tr!("thread.err.nothingToBring"));
        }
        self.update_thread(panel, thread, |t| t.status = ThreadStatus::Replying);
        let hub = self.clone();
        let (panel, thread) = (panel.to_string(), thread.to_string());
        tokio::spawn(async move { hub.thread_turn(&panel, &thread, BRING_BACK.to_string(), cwd, true).await });
        Ok(())
    }

    async fn thread_turn(self: &Arc<Self>, panel: &str, thread: &str, prompt: String, cwd: String, bring: bool) {
        let t = self.with_ws(panel, |ws| ws.threads.iter().find(|t| t.id == thread).cloned());
        let Some(t) = t else { return };
        let member = self.with_ws(panel, |ws| ws.members.iter().find(|m| m.id == t.agent).cloned());
        // The reply as it is written, shown in the thread: tools at once, words a few times a second.
        let live = std::sync::Mutex::new((ThreadLive::default(), std::time::Instant::now()));
        let on = |e: TurnEvent| {
            let mut l = live.lock().unwrap();
            let now_too = match e {
                TurnEvent::Text(d) => {
                    l.0.text.push_str(&d);
                    false
                }
                TurnEvent::Break => {
                    if !l.0.text.is_empty() && !l.0.text.ends_with("\n\n") {
                        l.0.text.push_str("\n\n");
                    }
                    false
                }
                TurnEvent::ToolStart(tool) => {
                    l.0.tools.push(tool);
                    true
                }
                TurnEvent::ToolEnd { id, result, is_error } => {
                    if let Some(x) = l.0.tools.iter_mut().find(|x| x.id == id) {
                        x.result = Some(result);
                        x.is_error = is_error;
                        x.ended = Some(now_ms());
                    }
                    true
                }
            };
            if now_too || l.1.elapsed() >= Duration::from_millis(150) {
                l.1 = std::time::Instant::now();
                let mut shown = l.0.clone();
                super::about::hide(&mut shown.text);
                drop(l);
                self.update_thread(panel, thread, |t| t.live = Some(shown));
            }
        };
        let result = match member {
            None => Err(tr!("thread.err.agentLeft")),
            Some(m) => {
                let env = self.env().await;
                let dir = if std::path::Path::new(&cwd).is_dir() { cwd.clone() } else { dirs::home_dir().unwrap_or_default().to_string_lossy().to_string() };
                let run = async {
                    match m.kind {
                        AgentKind::Claude => claude_turn(&env, &self.accounts, &m, Start::of(t.fork.as_deref()), &dir, &prompt, Some(Watch::Events(&on))).await,
                        AgentKind::Codex => codex_turn(&env, &self.accounts, &m, Start::of(t.fork.as_deref()), &dir, &prompt, Some(&on)).await,
                        AgentKind::Acp => Err("Threads are not supported for ACP agents yet".to_string()),
                    }
                };
                tokio::time::timeout(TURN_TIMEOUT, run).await.unwrap_or_else(|_| Err(tr!("err.timeout"))).map(|r| (r, m))
            }
        };
        let tools = std::mem::take(&mut live.lock().unwrap().0.tools);
        match result {
            Ok(((text, fork), m)) => {
                // Its fork has the chat's rules: what closes a reply there isn't for a thread.
                let mut text = text;
                super::about::hide(&mut text);
                if bring {
                    let mut out = msg(&m.id, Body::Text { text: text.clone() }, false);
                    out.turn = true;
                    out.from_thread = Some(ThreadRef { thread: t.id.clone(), num: t.num });
                    self.push_msg(panel, out);
                }
                self.update_thread(panel, thread, |t| {
                    t.live = None;
                    t.fork = Some(fork);
                    if bring {
                        t.messages.push(ThreadMsg { from: "system".into(), text: format!("↩ {}", tr!("thread.broughtBack")), ts: now_ms(), ..Default::default() });
                        t.status = ThreadStatus::Brought;
                    } else {
                        t.messages.push(ThreadMsg { from: m.id.clone(), text, ts: now_ms(), tools });
                        t.status = ThreadStatus::Waiting;
                    }
                });
            }
            Err(e) => {
                self.update_thread(panel, thread, |t| {
                    t.live = None;
                    t.messages.push(ThreadMsg { from: "system".into(), text: tr!("err.failed", error = e), ts: now_ms(), ..Default::default() });
                    t.status = ThreadStatus::Waiting;
                });
            }
        }
    }
}

/// The human's messages since the agent last answered, oldest first.
fn unanswered(messages: &[ThreadMsg], agent: &str) -> String {
    let since = messages.iter().rposition(|m| m.from == agent).map_or(0, |i| i + 1);
    messages[since..].iter().filter(|m| m.from == "you").map(|m| m.text.as_str()).collect::<Vec<_>>().join("\n\n")
}

/// What was said before the messages the agent has not answered yet, as a transcript.
fn earlier(messages: &[ThreadMsg], agent: &str) -> String {
    let since = messages.iter().rposition(|m| m.from == agent).map_or(0, |i| i + 1);
    messages[..since]
        .iter()
        .filter(|m| m.from != "system")
        .map(|m| format!("{}: {}", if m.from == "you" { "Human" } else { "You" }, m.text))
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// One Claude reply in the fork. Returns (text, session id to resume next time).
/// Where a one-off turn starts: a fork of the member's conversation, a conversation it forked
/// before, or a new one that knows nothing.
#[derive(Clone, Copy)]
pub(super) enum Start<'a> {
    Fork,
    Resume(&'a str),
    Fresh,
}

impl<'a> Start<'a> {
    /// A thread's: its fork once it has one, the member's conversation forked before that.
    fn of(fork: Option<&'a str>) -> Self {
        fork.map_or(Start::Fork, Start::Resume)
    }
}

/// What a side turn does as it goes: words written, a tool started or done.
pub(super) enum TurnEvent {
    Text(String),
    /// A new message of the reply begins (its words after a tool): a paragraph break.
    Break,
    ToolStart(ThreadTool),
    ToolEnd { id: String, result: String, is_error: bool },
}

/// How a side turn is watched as it streams: how much of the answer has come in (in characters),
/// or all it does.
#[derive(Clone, Copy)]
pub(super) enum Watch<'a> {
    Chars(&'a (dyn Fn(usize) + Send + Sync)),
    Events(&'a (dyn Fn(TurnEvent) + Send + Sync)),
}

fn tool_of(id: &str, name: &str, input: &Value, dir: &str) -> ThreadTool {
    let (summary, detail) = summarize_tool(name, input, dir);
    ThreadTool { id: id.into(), name: display_tool_name(name), summary, detail, ts: now_ms(), ..Default::default() }
}

/// `progress`, if given, watches the answer as it streams (`Watch`).
pub(super) async fn claude_turn(env: &AgentEnv, accounts: &crate::accounts::Accounts, m: &Member, start: Start<'_>, dir: &str, prompt: &str, progress: Option<Watch<'_>>) -> Result<(String, String), String> {
    let bin = env.claude.clone().ok_or_else(|| tr!("err.noCli", cli = "claude"))?;
    let mut cmd = Command::new(bin);
    cmd.env(crate::guides::CLAUDE_DISABLE.0, crate::guides::CLAUDE_DISABLE.1);
    cmd.args(["-p", "--permission-mode", "default", "--disallowedTools", "Bash,Edit,Write,MultiEdit,NotebookEdit"]);
    if progress.is_some() {
        cmd.args(["--output-format", "stream-json", "--verbose", "--include-partial-messages"]);
    } else {
        cmd.args(["--output-format", "json"]);
    }
    match start {
        Start::Resume(sid) => {
            cmd.args(["--resume", sid]);
        }
        Start::Fork => {
            cmd.args(["--resume", m.cli_session_id.as_deref().ok_or("no conversation to fork")?, "--fork-session"]);
        }
        // A new conversation only reads what it is given: no tools to wander off with (and pay for).
        Start::Fresh => {
            cmd.args(["--tools", ""]);
        }
    }
    if let Some(model) = &m.model {
        cmd.args(["--model", model]);
    }
    cmd.current_dir(dir).env("PATH", &env.path).env("CLAUDE_CODE_ENTRYPOINT", "recursion");
    accounts.apply(&mut cmd, m.kind, m.account.as_deref());
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    let mut child = cmd.spawn().map_err(|e| tr!("err.spawn", cli = "claude", error = e))?;
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(prompt.as_bytes()).await.map_err(|e| e.to_string())?;
    drop(stdin);
    let v: Value = if let Some(progress) = progress {
        // Streamed: the answer's text as it is written, then the same result line as `json` gives.
        let mut err = child.stderr.take().unwrap();
        let errs = tokio::spawn(async move {
            let mut b = Vec::new();
            let _ = tokio::io::AsyncReadExt::read_to_end(&mut err, &mut b).await;
            b
        });
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let (mut got, mut result) = (0usize, None);
        while let Ok(Some(line)) = lines.next_line().await {
            let Ok(e) = serde_json::from_str::<Value>(&line) else { continue };
            // A subagent's own steps are its card's business, not this reply's.
            let own = e["parent_tool_use_id"].is_null();
            match (e["type"].as_str(), progress) {
                (Some("stream_event"), Watch::Chars(f)) if e["event"]["delta"]["type"] == "text_delta" => {
                    got += e["event"]["delta"]["text"].as_str().map_or(0, |t| t.chars().count());
                    f(got);
                }
                (Some("stream_event"), Watch::Events(f)) if own => match e["event"]["type"].as_str() {
                    Some("content_block_delta") if e["event"]["delta"]["type"] == "text_delta" => f(TurnEvent::Text(e["event"]["delta"]["text"].as_str().unwrap_or("").to_string())),
                    Some("message_start") => f(TurnEvent::Break),
                    _ => {}
                },
                (Some("assistant"), Watch::Events(f)) if own => {
                    for b in e["message"]["content"].as_array().into_iter().flatten().filter(|b| b["type"] == "tool_use") {
                        f(TurnEvent::ToolStart(tool_of(b["id"].as_str().unwrap_or(""), b["name"].as_str().unwrap_or("tool"), &b["input"], dir)));
                    }
                }
                (Some("user"), Watch::Events(f)) if own => {
                    for b in e["message"]["content"].as_array().into_iter().flatten().filter(|b| b["type"] == "tool_result") {
                        let c = &b["content"];
                        let text = if c.is_array() { tool_result_text(c) } else { c.as_str().unwrap_or("").to_string() };
                        f(TurnEvent::ToolEnd { id: b["tool_use_id"].as_str().unwrap_or("").to_string(), result: text.chars().take(4000).collect(), is_error: b["is_error"].as_bool().unwrap_or(false) });
                    }
                }
                (Some("result"), _) => result = Some(e),
                _ => {}
            }
        }
        let _ = child.wait().await;
        let errs = errs.await.unwrap_or_default();
        result.ok_or_else(|| no_result(&errs))?
    } else {
        let out = child.wait_with_output().await.map_err(|e| e.to_string())?;
        serde_json::from_slice(&out.stdout).map_err(|_| no_result(&out.stderr))?
    };
    let text = v["result"].as_str().unwrap_or("").to_string();
    if v["is_error"].as_bool().unwrap_or(false) {
        return Err(if text.is_empty() { "claude reported an error".into() } else { text });
    }
    let sid = v["session_id"].as_str().ok_or("claude returned no session id")?.to_string();
    tracing::info!(alias = m.alias, cost_usd = %v["total_cost_usd"], duration_ms = %v["duration_ms"], usage = %v["usage"], "claude fork turn");
    let u = &v["usage"];
    let n = |k: &str| u[k].as_u64().unwrap_or(0);
    let mut used = TURN_USAGE.lock().unwrap();
    // Those no one took (most side turns don't ask) go, oldest first by no order in particular.
    while used.len() >= 100 {
        used.pop_first();
    }
    used.insert(sid.clone(), TurnUsage { input: n("input_tokens") + n("cache_creation_input_tokens") + n("cache_read_input_tokens"), output: n("output_tokens"), cost_usd: v["total_cost_usd"].as_f64() });
    drop(used);
    Ok((text, sid))
}

/// What a side turn (claude_turn) used: for the views that tell what a job cost. Taken once, by its session.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct TurnUsage {
    pub input: u64,
    pub output: u64,
    pub cost_usd: Option<f64>,
}
static TURN_USAGE: std::sync::Mutex<std::collections::BTreeMap<String, TurnUsage>> = std::sync::Mutex::new(std::collections::BTreeMap::new());
pub(super) fn take_usage(sid: &str) -> Option<TurnUsage> {
    TURN_USAGE.lock().unwrap().remove(sid)
}

fn no_result(stderr: &[u8]) -> String {
    let err = String::from_utf8_lossy(stderr);
    format!("claude returned no result{}", if err.trim().is_empty() { String::new() } else { format!(": {}", err.trim().chars().take(400).collect::<String>()) })
}

/// One Codex reply in the fork, through a short-lived app-server. Returns (text, thread id).
pub(super) async fn codex_turn(env: &AgentEnv, accounts: &crate::accounts::Accounts, m: &Member, start: Start<'_>, dir: &str, prompt: &str, watch: Option<&(dyn Fn(TurnEvent) + Send + Sync)>) -> Result<(String, String), String> {
    let bin = env.codex.clone().ok_or_else(|| tr!("err.noCli", cli = "codex"))?;
    let mut cmd = Command::new(bin);
    cmd.args(["-c", crate::guides::CODEX_NO_DOCS, "app-server"]).current_dir(dir).env("PATH", &env.path);
    accounts.apply(&mut cmd, m.kind, m.account.as_deref());
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
    let mut child = cmd.spawn().map_err(|e| tr!("err.spawn", cli = "codex", error = e))?;
    let mut stdin = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut next_id = 0u64;
    let mut send = |method: &str, params: Value| {
        next_id += 1;
        (next_id, format!("{}\n", json!({ "jsonrpc": "2.0", "id": next_id, "method": method, "params": params })))
    };

    // Write a request, then read until its response arrives (declining anything Codex asks meanwhile).
    macro_rules! call {
        ($method:expr, $params:expr) => {{
            let (id, line) = send($method, $params);
            stdin.write_all(line.as_bytes()).await.map_err(|e| e.to_string())?;
            loop {
                let l = lines.next_line().await.map_err(|e| e.to_string())?.ok_or("codex exited early")?;
                let Ok(v) = serde_json::from_str::<Value>(&l) else { continue };
                if v["id"] == id && v.get("method").is_none() {
                    if let Some(err) = v.get("error") {
                        break Err(format!("codex {} failed: {}", $method, err["message"].as_str().unwrap_or("")));
                    }
                    break Ok(v["result"].clone());
                }
            }
        }};
    }

    call!("initialize", json!({ "clientInfo": { "name": "recursion", "version": env!("CARGO_PKG_VERSION") } }))?;
    stdin.write_all(format!("{}\n", json!({ "jsonrpc": "2.0", "method": "initialized" })).as_bytes()).await.map_err(|e| e.to_string())?;
    let mut params = json!({ "cwd": dir, "approvalPolicy": "never", "sandbox": "read-only" });
    if let Some(model) = &m.model {
        params["model"] = json!(model);
    }
    let started = match start {
        Start::Resume(tid) => {
            params["threadId"] = json!(tid);
            params["excludeTurns"] = json!(true);
            call!("thread/resume", params)?
        }
        Start::Fork => {
            params["threadId"] = json!(m.cli_session_id.as_deref().ok_or("no conversation to fork")?);
            params["excludeTurns"] = json!(true);
            call!("thread/fork", params)?
        }
        Start::Fresh => call!("thread/start", params)?,
    };
    let tid = started["thread"]["id"].as_str().ok_or("codex returned no thread id")?.to_string();
    call!("turn/start", json!({ "threadId": tid, "input": [{ "type": "text", "text": prompt, "text_elements": [] }] }))?;

    let mut text = String::new();
    loop {
        let l = lines.next_line().await.map_err(|e| e.to_string())?.ok_or("codex exited early")?;
        let Ok(v) = serde_json::from_str::<Value>(&l) else { continue };
        let method = v["method"].as_str().unwrap_or("");
        if !v["id"].is_null() && !method.is_empty() {
            // Approvals and the like: this is a read-only discussion.
            let reply = json!({ "jsonrpc": "2.0", "id": v["id"], "error": { "code": -32601, "message": "not available in a Recursion thread" } });
            stdin.write_all(format!("{reply}\n").as_bytes()).await.map_err(|e| e.to_string())?;
            continue;
        }
        if let Some(f) = watch {
            codex_event(f, method, &v["params"], dir);
        }
        match method {
            "item/completed" if v["params"]["item"]["type"] == "agentMessage" => {
                let t = v["params"]["item"]["text"].as_str().unwrap_or("");
                if !t.is_empty() {
                    if !text.is_empty() {
                        text.push_str("\n\n");
                    }
                    text.push_str(t);
                }
            }
            "turn/completed" => {
                let turn = &v["params"]["turn"];
                if turn["status"] == "failed" {
                    return Err(turn["error"]["message"].as_str().unwrap_or("codex turn failed").to_string());
                }
                break;
            }
            "error" => {
                if v["params"]["willRetry"] != true {
                    return Err(v["params"]["error"]["message"].as_str().unwrap_or("codex reported an error").to_string());
                }
            }
            _ => {}
        }
    }
    let _ = child.kill().await;
    Ok((text, tid))
}

/// What a Codex side turn did, as the main chat shows it (codex.rs), told to `f`.
fn codex_event(f: &(dyn Fn(TurnEvent) + Send + Sync), method: &str, p: &Value, dir: &str) {
    let item = &p["item"];
    let id = item["id"].as_str().unwrap_or("");
    let tool = |name: &str, summary: String, detail: String| ThreadTool { id: id.into(), name: name.into(), summary, detail, ts: now_ms(), ..Default::default() };
    match (method, item["type"].as_str().unwrap_or("")) {
        ("item/agentMessage/delta", _) => f(TurnEvent::Text(p["delta"].as_str().unwrap_or("").to_string())),
        ("item/started", "agentMessage") => f(TurnEvent::Break),
        ("item/started", "commandExecution") => f(TurnEvent::ToolStart(tool("Shell", super::codex::display_command(item), item["command"].as_str().unwrap_or("").to_string()))),
        ("item/started", "fileChange") => {
            let (s, d) = super::codex::file_changes(item, dir);
            f(TurnEvent::ToolStart(tool("Edit", s, d)))
        }
        ("item/started", "mcpToolCall") => {
            let name = format!("{}.{}", item["server"].as_str().unwrap_or("mcp"), item["tool"].as_str().unwrap_or("tool"));
            f(TurnEvent::ToolStart(tool_of(id, &name, &item["arguments"], dir)))
        }
        ("item/started", "webSearch") => f(TurnEvent::ToolStart(tool("WebSearch", item["query"].as_str().unwrap_or("").to_string(), String::new()))),
        ("item/completed", "commandExecution") => {
            let failed = item["exitCode"].as_i64().is_some_and(|c| c != 0) || matches!(item["status"].as_str(), Some("failed" | "declined"));
            f(TurnEvent::ToolEnd { id: id.into(), result: item["aggregatedOutput"].as_str().unwrap_or("").chars().take(4000).collect(), is_error: failed })
        }
        ("item/completed", "fileChange" | "mcpToolCall" | "webSearch") => {
            let r = &item["result"];
            let text = if r["content"].is_array() { tool_result_text(&r["content"]) } else if r.is_null() { item["error"]["message"].as_str().or(item["status"].as_str()).unwrap_or("").to_string() } else { r.to_string() };
            let failed = matches!(item["status"].as_str(), Some("failed" | "declined")) || !item["error"].is_null() || r["isError"].as_bool().unwrap_or(false);
            f(TurnEvent::ToolEnd { id: id.into(), result: text.chars().take(4000).collect(), is_error: failed })
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_codex_side_turn_tells_its_tools_and_words_as_they_come() {
        let seen = std::sync::Mutex::new(Vec::<String>::new());
        let f = |e: TurnEvent| {
            seen.lock().unwrap().push(match e {
                TurnEvent::Text(t) => format!("text {t}"),
                TurnEvent::Break => "break".into(),
                TurnEvent::ToolStart(t) => format!("start {} {} {}", t.id, t.name, t.summary),
                TurnEvent::ToolEnd { id, result, is_error } => format!("end {id} {result:?} {is_error}"),
            })
        };
        codex_event(&f, "item/started", &json!({"item":{"type":"commandExecution","id":"c1","command":"/bin/zsh -lc 'rg lock'"}}), "/p");
        codex_event(&f, "item/completed", &json!({"item":{"type":"commandExecution","id":"c1","exitCode":0,"aggregatedOutput":"a.rs\n"}}), "/p");
        codex_event(&f, "item/started", &json!({"item":{"type":"agentMessage","id":"a1","text":""}}), "/p");
        codex_event(&f, "item/agentMessage/delta", &json!({"itemId":"a1","delta":"Found"}), "/p");
        codex_event(&f, "item/completed", &json!({"item":{"type":"commandExecution","id":"c2","exitCode":2,"aggregatedOutput":""}}), "/p");
        assert_eq!(*seen.lock().unwrap(), vec!["start c1 Shell rg lock", "end c1 \"a.rs\\n\" false", "break", "text Found", "end c2 \"\" true"]);
    }

    fn m(from: &str, text: &str) -> ThreadMsg {
        ThreadMsg { from: from.into(), text: text.into(), ts: 0, ..Default::default() }
    }

    #[test]
    fn a_dead_turn_does_not_swallow_earlier_messages() {
        // First message's turn died with the daemon: no reply, no error line.
        let msgs = [m("you", "重點是經濟虧損"), m("you", "?")];
        assert_eq!(unanswered(&msgs, "a1"), "重點是經濟虧損\n\n?");
        let msgs = [m("you", "q1"), m("a1", "r1"), m("system", "出錯了"), m("you", "q2"), m("you", "q3")];
        assert_eq!(unanswered(&msgs, "a1"), "q2\n\nq3");
    }

    #[test]
    fn a_new_fork_is_told_what_came_before() {
        // Rewound to the second question: the new fork needs the first exchange.
        let msgs = [m("you", "q1"), m("a1", "r1"), m("system", "出錯了"), m("you", "q2 again")];
        assert_eq!(earlier(&msgs, "a1"), "Human: q1\n\nYou: r1");
        assert_eq!(unanswered(&msgs, "a1"), "q2 again");
        assert_eq!(earlier(&[m("you", "first")], "a1"), "");
    }
}
