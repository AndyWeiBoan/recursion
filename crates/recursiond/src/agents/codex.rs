//! Codex driver: `codex app-server` over stdio JSON-RPC.
//!
//! Flow: initialize → initialized → thread/start (or thread/resume) → turn/start per delivery.
//! Approvals arrive as server requests (`item/commandExecution/requestApproval`,
//! `item/fileChange/requestApproval`) and are answered from the permission cards.

use crate::i18n::tr;
use super::{group_prompt, msg, Hub, PendingPerm, Proc};
use crate::workspace::{display_tool_name, AgentKind, summarize_tool, tool_result_text, BgTask, Body, Member, MemberStatus, PermState, TurnUsage};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::oneshot;

pub struct Rpc {
    next_id: AtomicU64,
    pending: Mutex<HashMap<u64, oneshot::Sender<Value>>>,
    pub thread_id: Mutex<Option<String>>,
    pub(super) turn_id: Mutex<Option<String>>,
}

impl Rpc {
    fn new() -> Self {
        Rpc { next_id: AtomicU64::new(1), pending: Mutex::new(HashMap::new()), thread_id: Mutex::new(None), turn_id: Mutex::new(None) }
    }

    #[cfg(test)]
    pub(super) fn for_test(thread: &str) -> Self {
        let rpc = Rpc::new();
        *rpc.thread_id.lock().unwrap() = Some(thread.into());
        rpc
    }

    #[cfg(test)]
    pub(super) fn answer_for_test(&self, id: u64) {
        self.resolve(id, json!({ "result": { "turn": { "id": "t" } } }));
    }

    async fn call(&self, hub: &Hub, panel: &str, member: &str, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, tx);
        hub.write(panel, member, json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })).await?;
        let resp = tokio::time::timeout(std::time::Duration::from_secs(60), rx).await.map_err(|_| format!("Codex did not answer {method}"))?.map_err(|_| "Codex exited".to_string())?;
        if let Some(err) = resp.get("error") {
            return Err(format!("Codex {method} failed: {}", err["message"].as_str().unwrap_or(&err.to_string())));
        }
        Ok(resp["result"].clone())
    }

    /// What Codex runs when nothing is picked: its config's model and effort, else the catalog's
    /// default model and that model's default effort. `model`: the one picked, if any.
    pub async fn defaults(&self, hub: &Hub, panel: &str, member: &str, model: Option<&str>) -> (Option<String>, Option<String>) {
        let cfg = self.call(hub, panel, member, "config/read", json!({})).await.unwrap_or_default();
        let str_of = |v: &Value| v.as_str().filter(|s| !s.is_empty()).map(str::to_string);
        let mut name = model.map(str::to_string).or_else(|| str_of(&cfg["config"]["model"]));
        let mut effort = str_of(&cfg["config"]["model_reasoning_effort"]);
        if name.is_none() || effort.is_none() {
            let list = self.call(hub, panel, member, "model/list", json!({})).await.unwrap_or_default();
            let all = list["data"].as_array().cloned().unwrap_or_default();
            let pick = match &name {
                Some(n) => all.iter().find(|x| x["model"].as_str() == Some(n) || x["id"].as_str() == Some(n)),
                None => all.iter().find(|x| x["isDefault"] == true),
            };
            if let Some(x) = pick {
                name = name.or_else(|| str_of(&x["model"]).or_else(|| str_of(&x["id"])));
                effort = effort.or_else(|| str_of(&x["defaultReasoningEffort"]));
            }
        }
        (if model.is_some() { None } else { name }, effort)
    }

    /// Asks Codex to summarise the thread; it runs as a turn and ends with `turn/completed`.
    pub async fn compact(&self, hub: &Hub, panel: &str, member: &str) -> Result<(), String> {
        let thread = self.thread_id.lock().unwrap().clone().ok_or("Codex thread not started yet")?;
        self.call(hub, panel, member, "thread/compact/start", json!({ "threadId": thread })).await.map(|_| ())
    }

    fn resolve(&self, id: u64, resp: Value) {
        if let Some(tx) = self.pending.lock().unwrap().remove(&id) {
            let _ = tx.send(resp);
        }
    }

    /// `images`: pictures the human attached, shown to Codex with the text.
    pub async fn start_turn(&self, hub: &Arc<Hub>, panel: &str, member: &str, text: &str, images: &[std::path::PathBuf]) -> Result<(), String> {
        let thread = self.thread_id.lock().unwrap().clone().ok_or("Codex thread not started yet")?;
        let mut input = vec![json!({ "type": "text", "text": text, "text_elements": [] })];
        input.extend(images.iter().map(|p| json!({ "type": "localImage", "path": p })));
        let mut params = json!({ "threadId": thread, "input": input });
        // Its reasoning summed up, for the turn's thinking card.
        if crate::agenttools::on("codex.reasoning") {
            params["summary"] = json!("auto");
        }
        let r = self.call(hub, panel, member, "turn/start", params).await?;
        *self.turn_id.lock().unwrap() = r["turn"]["id"].as_str().map(|s| s.to_string());
        Ok(())
    }

    pub async fn interrupt(&self, hub: &Arc<Hub>, panel: &str, member: &str) {
        let thread = self.thread_id.lock().unwrap().clone();
        let turn = self.turn_id.lock().unwrap().clone();
        if let (Some(thread), Some(turn)) = (thread, turn) {
            let _ = self.call(hub, panel, member, "turn/interrupt", json!({ "threadId": thread, "turnId": turn })).await;
        }
    }
}

/// `/bin/zsh -lc 'node -e …'` → `node -e …`
pub(super) fn display_command(item: &Value) -> String {
    if let Some(c) = item["commandActions"].as_array().and_then(|a| a.first()).and_then(|a| a["command"].as_str()) {
        return c.to_string();
    }
    let c = item["command"].as_str().unwrap_or("");
    for prefix in ["/bin/zsh -lc ", "/bin/bash -lc ", "bash -lc ", "zsh -lc "] {
        if let Some(rest) = c.strip_prefix(prefix) {
            return rest.trim_matches('\'').to_string();
        }
    }
    c.to_string()
}

/// A file as it was before one of Codex's changes. By the time Codex tells of a change it has
/// usually made it already, so the file as it is now is the "after": its diff is taken back off.
fn codex_before(change: &Value, now: Option<String>) -> Option<String> {
    let diff = change["diff"].as_str().unwrap_or("");
    match change["kind"]["type"].as_str().or(change["kind"].as_str()).unwrap_or("update") {
        "add" => None,
        "delete" => now.or_else(|| Some(diff.to_string())),
        _ => now.map(|n| crate::changes::unapply(&n, diff).unwrap_or(n)),
    }
}

pub(super) fn file_changes(item: &Value, cwd: &str) -> (String, String) {
    let prefix = format!("{}/", cwd.trim_end_matches('/'));
    let changes = item["changes"].as_array().cloned().unwrap_or_default();
    let paths: Vec<String> = changes
        .iter()
        .filter_map(|c| c["path"].as_str())
        .map(|p| p.strip_prefix(&prefix).unwrap_or(p).to_string())
        .collect();
    let diff: String = changes.iter().filter_map(|c| c["diff"].as_str()).collect::<Vec<_>>().join("\n");
    (paths.join(", "), diff.chars().take(8000).collect())
}

/// What gives Codex the hook (gate.rs), and has it trust that one alone: it runs no hook the human
/// hasn't trusted, and those of their own, or of a project's, stay as they are. Trust goes by the
/// hook's name and hash, which this Codex is asked for first (a tenth of a second).
async fn gate_args(mut ask: Command, gate: &str, cwd: &str) -> Option<Vec<String>> {
    let text = |s: &str| serde_json::to_string(s).unwrap_or_default();
    let hook = format!("hooks.PreToolUse=[{{matcher=\".*\",hooks=[{{type=\"command\",command={},timeout=5}}]}}]", text(gate));
    ask.args(["-c", &hook, "app-server"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true);
    let listed = async {
        let mut child = ask.spawn().ok()?;
        let (mut to, from) = (child.stdin.take()?, child.stdout.take()?);
        let said = [
            json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "clientInfo": { "name": "recursion", "title": "Recursion", "version": env!("CARGO_PKG_VERSION") }, "capabilities": null } }),
            json!({ "jsonrpc": "2.0", "method": "initialized" }),
            json!({ "jsonrpc": "2.0", "id": 2, "method": "hooks/list", "params": { "cwds": [cwd] } }),
        ];
        to.write_all(said.map(|v| format!("{v}\n")).concat().as_bytes()).await.ok()?;
        let mut lines = BufReader::new(from).lines();
        while let Ok(Some(l)) = lines.next_line().await {
            let v: Value = serde_json::from_str(&l).unwrap_or_default();
            if v["id"] == 2 {
                let own = v["result"]["data"].as_array()?.iter().flat_map(|c| c["hooks"].as_array().cloned().unwrap_or_default()).find(|h| h["command"] == gate)?;
                return Some((own["key"].as_str()?.to_string(), own["currentHash"].as_str()?.to_string()));
            }
        }
        None
    };
    let (key, hash) = tokio::time::timeout(std::time::Duration::from_secs(5), listed).await.ok()??;
    Some(vec!["-c".into(), hook, "-c".into(), format!("hooks.state={{{}={{trusted_hash={}}}}}", text(&key), text(&hash))])
}

impl Hub {
    pub(super) async fn spawn_codex(self: &Arc<Self>, panel: &str, m: &Member, cwd: &str) -> Result<(), String> {
        let env = self.env().await;
        let bin = env.codex.clone().ok_or_else(|| tr!("err.noCli", cli = "codex"))?;
        let dir = self.run_in(panel, cwd)?;
        let enabled = self.member_mcp(panel, &m.id);
        // Skills: the ones picked for it (a folder given after `initialize`), and none of those
        // the human put in Codex's own folders (what Codex comes with stays).
        let skills = self.member_skills(panel, &m.id);
        let skills_dir = crate::library::agent_skills_dir(&format!("{panel}-{}", m.id), &skills)?;
        let codex_dir = crate::library::codex_dir(crate::accounts::dir(&self.accounts.resolve(AgentKind::Codex, m.account.as_deref())));
        let own = crate::library::codex_own_skills(&codex_dir, cwd);
        let mut cmd = Command::new(bin);
        // Guidance files reach it from Recursion, only those the human ticked (guides.rs).
        cmd.args(["-c", crate::guides::CODEX_NO_DOCS]);
        if !own.is_empty() {
            // By path: an imported Skill of the same name stays on. (TOML takes JSON's strings.)
            let off: Vec<String> = own.iter().map(|p| format!("{{path={},enabled=false}}", serde_json::to_string(&p.to_string_lossy()).unwrap_or_default())).collect();
            cmd.args(["-c", &format!("skills.config=[{}]", off.join(","))]);
        }
        cmd.arg("app-server");
        // Codex keeps its plan tool off unless asked; its plan is the to-do card in the chat. Said
        // either way: off in Settings > Agents stays off even if Codex's own config turns it on.
        let plan = if crate::agenttools::on("codex.update_plan") { "true" } else { "false" };
        cmd.args(["-c", &format!("tools.update_plan.enabled={plan}")]);
        cmd.current_dir(&dir).env("PATH", &env.path);
        self.accounts.apply(&mut cmd, m.kind, m.account.as_deref());
        // Asked before each of its tools: a list out of date, or a 👎, comes first.
        if let Some(gate) = crate::gate::command() {
            let mut ask = Command::new(cmd.as_std().get_program());
            ask.current_dir(&dir).env("PATH", &env.path);
            self.accounts.apply(&mut ask, m.kind, m.account.as_deref());
            match gate_args(ask, &gate, &dir).await {
                Some(args) => drop(cmd.args(args).env(crate::gate::ENV, crate::gate::file(panel, &m.id))),
                None => tracing::warn!(panel, "this Codex doesn't take the hook that keeps its to-do list up to date"),
            }
        }
        self.clear_own(panel, &m.id).await;
        let (mut cmd, held) = self.hold_in(panel, m, &dir, cmd, &env.path).await?;
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
        self.update_member(panel, &m.id, |m| m.status = MemberStatus::Starting);
        let mut child = cmd.spawn().map_err(|e| tr!("err.spawn", cli = "codex", error = e))?;
        let stdin = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();
        let generation = self.generation.fetch_add(1, Ordering::Relaxed) + 1;
        let hold = held.as_ref().map(|h| h.0.clone());
        if held.is_some() {
            self.boxed_started(panel, &m.id, generation, child.id(), held);
        }
        let child = Arc::new(tokio::sync::Mutex::new(child));
        let rpc = Arc::new(Rpc::new());
        self.procs.lock().unwrap().insert(
            (panel.to_string(), m.id.clone()),
            Proc { stdin: Arc::new(tokio::sync::Mutex::new(stdin)), child: child.clone(), generation, codex: Some(rpc.clone()), acp: None, mcp: enabled.clone(), spec: super::spec(m), skills: skills.clone(), ro: self.files_ro(panel, &m.id), dir: cwd.to_string(), hold: hold.clone(), role: self.role_of(panel, &m.id) },
        );

        let err_buf = Arc::new(Mutex::new(String::new()));
        {
            let err_buf = err_buf.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(l)) = lines.next_line().await {
                    let mut b = err_buf.lock().unwrap();
                    if b.len() < 4000 {
                        b.push_str(&l);
                        b.push('\n');
                    }
                }
            });
        }
        {
            let (hub, panel_s, member_s, rpc) = (self.clone(), panel.to_string(), m.id.clone(), rpc.clone());
            let mut reader = Reader::new(hub.clone(), panel_s.clone(), member_s.clone(), dir.clone(), rpc.clone());
            let cwd_done = dir.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(stdout).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    hub.heard.lock().unwrap().insert((panel_s.clone(), member_s.clone()), crate::workspace::now_ms());
                    if let Ok(v) = serde_json::from_str::<Value>(&line) {
                        reader.handle(v).await;
                    }
                }
                // Fail any in-flight calls.
                rpc.pending.lock().unwrap().clear();
                // What it left running in the background ended with it.
                for id in reader.bg.values() {
                    hub.update_msg(&panel_s, id, |m| {
                        if let Body::Tool { result: result @ None, .. } = &mut m.body {
                            *result = Some(tr!("tool.ended"));
                        }
                    });
                }
                if !reader.bg.is_empty() {
                    hub.update_member(&panel_s, &member_s, Member::lose_bg_tasks);
                }
                let status = super::ends::exited(&child).await;
                let current = hub.procs.lock().unwrap().get(&(panel_s.clone(), member_s.clone())).map(|p| p.generation);
                if current == Some(generation) {
                    hub.procs.lock().unwrap().remove(&(panel_s.clone(), member_s.clone()));
                    hub.todo_release_all(&panel_s, &member_s);
                    let busy = hub.with_ws(&panel_s, |ws| ws.members.iter().any(|m| m.id == member_s && m.status != MemberStatus::Idle));
                    if busy {
                        let err = err_buf.lock().unwrap().trim().to_string();
                        let code = status.and_then(|s| s.code()).map(|c| c.to_string()).unwrap_or_else(|| "?".into());
                        let detail = if err.is_empty() { String::new() } else { format!("\n\n```\n{}\n```", err.chars().take(1500).collect::<String>()) };
                        hub.system(&panel_s, &member_s, format!("{}{detail}", tr!("agent.crashed", cli = "Codex", code = code)), true);
                        super::ends::spawn_turn_over(hub.clone(), panel_s.clone(), member_s.clone(), cwd_done.clone());
                    }
                }
            });
        }

        // Handshake + thread.
        rpc.call(self, panel, &m.id, "initialize", json!({ "clientInfo": { "name": "recursion", "title": "Recursion", "version": env!("CARGO_PKG_VERSION") }, "capabilities": null }))
            .await?;
        self.write(panel, &m.id, json!({ "jsonrpc": "2.0", "method": "initialized" })).await?;
        rpc.call(self, panel, &m.id, "skills/extraRoots/set", json!({ "extraRoots": [skills_dir.join("skills")] })).await?;
        let (approval, sandbox) = m.mode.codex();
        // Its roles only read: Codex's sandbox says so.
        let sandbox = if self.files_ro(panel, &m.id) { "read-only" } else { sandbox };
        // Nor may it now, while others change files (agents/holds.rs): not by asking either.
        let reads = !super::holds::holdable(m.kind, m.mode) && matches!(hold, Some(super::boxed::Hold::Only(_)));
        let (approval, sandbox) = if reads { ("never", "read-only") } else { (approval, sandbox) };
        // Recursion's own server and the ones the session turned on; Codex's own others are switched off.
        let mut mcp = self.mcps.codex_config(&enabled, crate::accounts::dir(&self.accounts.resolve(AgentKind::Codex, m.account.as_deref())));
        mcp.insert("recursion".into(), json!({ "url": self.mcp_url(panel, &m.id) }));
        let mut params = json!({
            "cwd": dir,
            "approvalPolicy": approval,
            "sandbox": sandbox,
            "developerInstructions": group_prompt(&m.alias),
            "config": { "mcp_servers": mcp },
        });
        if let Some(model) = &m.model {
            params["model"] = json!(model);
        }
        if let Some(effort) = &m.effort {
            params["config"]["model_reasoning_effort"] = json!(effort);
        }
        // Its reasoning summed up (asked for on each turn/start): a tool call doesn't wait for the
        // summary, which comes a section at a time (as T3 Code runs it).
        if crate::agenttools::on("codex.reasoning") {
            params["config"]["features.concurrent_reasoning_summaries"] = json!(true);
        }
        let result = match &m.cli_session_id {
            Some(tid) => {
                let mut p = params.clone();
                // A thread keeps the model and effort it last ran with: back to "default" has
                // to name what the default is.
                if m.model.is_none() || m.effort.is_none() {
                    let (model, effort) = rpc.defaults(self, panel, &m.id, m.model.as_deref()).await;
                    if let (None, Some(model)) = (&m.model, model) {
                        p["model"] = json!(model);
                    }
                    if let (None, Some(effort)) = (&m.effort, effort) {
                        p["config"]["model_reasoning_effort"] = json!(effort);
                    }
                }
                p["threadId"] = json!(tid);
                p["excludeTurns"] = json!(true);
                match rpc.call(self, panel, &m.id, "thread/resume", p).await {
                    Ok(r) => r,
                    // The old thread may be gone (e.g. Codex data cleared): start fresh.
                    Err(_) => rpc.call(self, panel, &m.id, "thread/start", params.clone()).await?,
                }
            }
            None => rpc.call(self, panel, &m.id, "thread/start", params.clone()).await?,
        };
        let tid = result["thread"]["id"].as_str().ok_or("Codex returned no thread id")?.to_string();
        self.codex_started(panel, &m.id, &result, enabled.clone());
        if let Some(model) = result["model"].as_str().filter(|s| !s.is_empty()) {
            let model = model.to_string();
            let effort = result["reasoningEffort"].as_str().map(str::to_string);
            self.update_member(panel, &m.id, |m| {
                m.running_model = Some(model);
                m.running_effort = effort;
            });
        }
        // Rewound: drop the turns from that one on. If Codex can't, it starts a new thread
        // and is fed the chat again.
        let mut tid = tid;
        if let Some(turn) = self.rewind_point(panel, &m.id).filter(|_| m.cli_session_id.as_deref() == Some(&tid)) {
            let reverted = rpc.call(self, panel, &m.id, "thread/revert", json!({ "threadId": tid, "beforeTurnId": turn })).await;
            if reverted.is_err() {
                let r = rpc.call(self, panel, &m.id, "thread/start", params).await?;
                tid = r["thread"]["id"].as_str().ok_or("Codex returned no thread id")?.to_string();
            }
            self.rewind_taken(panel, &m.id, reverted.is_err());
        }
        *rpc.thread_id.lock().unwrap() = Some(tid.clone());
        self.update_member(panel, &m.id, |m| m.cli_session_id = Some(tid));
        Ok(())
    }
}

struct Reader {
    hub: Arc<Hub>,
    panel: String,
    member: String,
    cwd: String,
    rpc: Arc<Rpc>,
    /// Codex item id → our message id
    items: HashMap<String, String>,
    /// Commands still running when their turn ended (Codex's background sessions): Codex reports
    /// them done later, outside any turn.
    bg: HashMap<String, String>,
    turn_text: String,
    turn_text_ids: Vec<String>,
    /// Sum of per-request usage (`tokenUsage.last`) since the turn started.
    turn_usage: TurnUsage,
    /// A spawned agent's thread → the card of its spawn. Its messages, tool calls and turns are
    /// its own (they come on this connection, with its thread id): folded into that card, never
    /// this member's words, and its turn ending doesn't end ours.
    subs: HashMap<String, String>,
    /// Errors already shown this turn: Codex sends a failed turn's error twice, as an `error`
    /// notification and again on `turn/completed`, and the chat shows it once.
    turn_errors: Vec<String>,
}

impl Reader {
    fn new(hub: Arc<Hub>, panel: String, member: String, cwd: String, rpc: Arc<Rpc>) -> Self {
        Reader { hub, panel, member, cwd, rpc, items: HashMap::new(), bg: HashMap::new(), turn_text: String::new(), turn_text_ids: Vec::new(), turn_usage: TurnUsage::default(), subs: HashMap::new(), turn_errors: Vec::new() }
    }

    fn push(&mut self, item_id: &str, body: Body, streaming: bool) -> String {
        let is_text = matches!(body, Body::Text { .. });
        let m = self.hub.push_msg(&self.panel, msg(&self.member, body, streaming));
        if is_text {
            self.turn_text_ids.push(m.id.clone());
        }
        self.items.insert(item_id.to_string(), m.id.clone());
        m.id
    }

    /// The card a spawned agent's thread folds into; one is made if it shows up before its spawn.
    fn sub_card(&mut self, thread: &str, summary: &str) -> String {
        if let Some(id) = self.subs.get(thread) {
            return id.clone();
        }
        let id = self.push(&format!("sub:{thread}"), Body::Tool { ended: None, tool_use_id: thread.to_string(), name: "Agent".into(), summary: summary.to_string(), detail: String::new(), result: None, is_error: false, size: None, sub: Some(Default::default()) }, true);
        self.subs.insert(thread.to_string(), id.clone());
        id
    }

    /// On our own thread: a spawn (collabAgentToolCall) or a spawned agent's news (subAgentActivity).
    fn sub_item(&mut self, params: &Value, completed: bool) {
        let item = &params["item"];
        match item["type"].as_str().unwrap_or("") {
            "collabAgentToolCall" if item["tool"] == "spawnAgent" => {
                let prompt = item["prompt"].as_str().unwrap_or("").trim();
                let summary: String = prompt.lines().next().unwrap_or("").chars().take(120).collect();
                for t in item["receiverThreadIds"].as_array().into_iter().flatten().filter_map(|t| t.as_str()) {
                    let id = self.sub_card(t, &summary);
                    let detail = prompt.to_string();
                    self.hub.update_msg(&self.panel, &id, |m| {
                        if let Body::Tool { summary: s, detail: d, .. } = &mut m.body {
                            if s.is_empty() || s.starts_with('/') {
                                *s = summary.clone();
                            }
                            if d.is_empty() {
                                *d = detail;
                            }
                        }
                    });
                }
                if completed && item["status"] == "failed" {
                    for t in item["receiverThreadIds"].as_array().into_iter().flatten().filter_map(|t| t.as_str()) {
                        if let Some(id) = self.subs.get(t).cloned() {
                            self.hub.update_msg(&self.panel, &id, |m| {
                                m.streaming = false;
                                if let Body::Tool { result, is_error, .. } = &mut m.body {
                                    *result = Some("failed".into());
                                    *is_error = true;
                                }
                            });
                        }
                    }
                }
            }
            "subAgentActivity" => {
                let Some(t) = item["agentThreadId"].as_str() else { return };
                let id = self.sub_card(t, item["agentPath"].as_str().unwrap_or(""));
                if matches!(item["kind"].as_str(), Some("completed" | "interrupted")) {
                    let failed = item["kind"] == "interrupted";
                    self.sub_done(&id, failed);
                }
            }
            _ => {}
        }
    }

    fn sub_done(&self, id: &str, failed: bool) {
        self.hub.update_msg(&self.panel, id, |m| {
            m.streaming = false;
            if let Body::Tool { result, is_error, sub, .. } = &mut m.body {
                sub.get_or_insert_with(Default::default).finish();
                if result.is_none() {
                    *result = Some(if failed { "interrupted".into() } else { sub.as_ref().map(|s| s.report.chars().take(4000).collect()).unwrap_or_default() });
                }
                *is_error = failed;
            }
        });
    }

    /// Something on a spawned agent's own thread.
    fn sub_event(&mut self, method: &str, params: &Value, thread: &str) {
        let item = &params["item"];
        let call = match item["type"].as_str() {
            Some("commandExecution") => Some(("Shell".to_string(), display_command(item))),
            Some("fileChange") => Some(("Edit".into(), file_changes(item, &self.cwd).0)),
            Some("mcpToolCall" | "dynamicToolCall") => {
                let name = item["server"].as_str().map_or(String::new(), |s| format!("{s}.")) + item["tool"].as_str().unwrap_or("tool");
                Some((display_tool_name(&name), summarize_tool(&name, &item["arguments"], &self.cwd).0))
            }
            Some("webSearch") => Some(("WebSearch".into(), item["query"].as_str().unwrap_or("").to_string())),
            _ => None,
        };
        let item_id = item["id"].as_str().unwrap_or("").to_string();
        let mut over = None;
        if let (true, Some(_)) = (method == "item/completed", &call) {
            let bad = matches!(item["status"].as_str(), Some("failed" | "declined")) || item["exitCode"].as_i64().is_some_and(|c| c != 0);
            over = Some((bad, item["aggregatedOutput"].as_str().or(item["error"]["message"].as_str()).unwrap_or("").to_string()));
        }
        let (call, report) = match method {
            "item/started" if call.is_some() => (call, None),
            "item/completed" if item["type"] == "agentMessage" => (None, item["text"].as_str().map(str::trim).filter(|t| !t.is_empty()).map(String::from)),
            "item/completed" if item["type"] == "fileChange" => {
                for c in item["changes"].as_array().into_iter().flatten() {
                    self.hub.note_edit_with(&self.panel, &self.member, c["path"].as_str().unwrap_or(""), |now| codex_before(c, now));
                }
                (None, None)
            }
            "item/completed" if over.is_some() => (None, None),
            "turn/completed" => {
                let id = self.sub_card(thread, "");
                self.sub_done(&id, matches!(params["turn"]["status"].as_str(), Some("failed" | "interrupted")));
                return;
            }
            _ => return,
        };
        let id = self.sub_card(thread, "");
        self.hub.update_msg(&self.panel, &id, |m| {
            if let Body::Tool { sub, .. } = &mut m.body {
                let sub = sub.get_or_insert_with(Default::default);
                if let Some((name, summary)) = call {
                    sub.call(&item_id, name, &summary);
                }
                if let Some((bad, said)) = over {
                    sub.came_back(&item_id, &said, bad);
                }
                if let Some(r) = report {
                    sub.report = r;
                }
            }
        });
    }

    async fn handle(&mut self, v: Value) {
        let hub = self.hub.clone();
        let (panel, member) = (self.panel.clone(), self.member.clone());
        let method = v["method"].as_str().unwrap_or("").to_string();
        tracing::trace!(line = %v.to_string().chars().take(300).collect::<String>(), "codex");

        // Response to one of our calls.
        if method.is_empty() {
            if let Some(id) = v["id"].as_u64() {
                self.rpc.resolve(id, v);
            }
            return;
        }
        let params = &v["params"];

        // Request from the server (needs an answer).
        if !v["id"].is_null() {
            let rpc_id = v["id"].clone();
            tracing::debug!(%method, params = %params.to_string().chars().take(400).collect::<String>(), "codex server request");
            match method.as_str() {
                "item/commandExecution/requestApproval" | "item/fileChange/requestApproval" => {
                    let item_id = params["itemId"].as_str().unwrap_or("").to_string();
                    let (tool, summary, mut detail) = if method.starts_with("item/command") {
                        ("Shell".to_string(), display_command(params), String::new())
                    } else {
                        let existing = self.items.get(&item_id).cloned();
                        let (sum, det) = existing
                            .and_then(|id| hub.with_ws(&panel, |ws| ws.message_mut(&id).map(|m| m.body.clone())))
                            .and_then(|b| if let Body::Tool { summary, detail, .. } = b { Some((summary, detail)) } else { None })
                            .unwrap_or_default();
                        ("Edit".to_string(), if sum.is_empty() { tr!("tool.editFiles") } else { sum }, det)
                    };
                    if let Some(reason) = params["reason"].as_str() {
                        detail = if detail.is_empty() { reason.to_string() } else { format!("{reason}\n\n{detail}") };
                    }
                    let request_id = crate::model::new_id();
                    // Asked for by a spawned agent: its card says so.
                    if let Some(card) = params["threadId"].as_str().and_then(|t| self.subs.get(t)) {
                        hub.update_msg(&panel, card, |m| {
                            if let Body::Tool { sub: Some(sub), .. } = &mut m.body {
                                sub.asks(&item_id, &request_id);
                            }
                        });
                    }
                    let waiting = if summary.is_empty() { tool.clone() } else { summary.clone() };
                    hub.auto_member_asks(&panel, &member, Some(&waiting));
                    let msg_id = hub.push_msg(&panel, msg(&member, Body::Permission { request_id: request_id.clone(), tool, summary, detail, state: PermState::Pending }, false)).id;
                    hub.perms.lock().unwrap().insert(
                        request_id,
                        PendingPerm { panel: panel.clone(), member: member.clone(), msg_id, input: Value::Null, suggestions: Value::Null, codex_request: Some(rpc_id), acp_options: None },
                    );
                    hub.update_member(&panel, &member, |m| {
                        m.status = MemberStatus::WaitingPermission;
                        m.waiting_for = Some(waiting);
                    });
                }
                // Codex asks before each MCP tool call. Our own server only touches this session's
                // documents, and the others are the ones the human turned on for it: say yes.
                "mcpServer/elicitation/request" => {
                    let _ = hub.write(&panel, &member, json!({ "jsonrpc": "2.0", "id": rpc_id, "result": { "action": "accept", "content": {} } })).await;
                }
                _ => {
                    // Not supported yet (user input prompts, MCP elicitations…): decline so the turn can continue.
                    let _ = hub.write(&panel, &member, json!({ "jsonrpc": "2.0", "id": rpc_id, "error": { "code": -32601, "message": "not supported by Recursion" } })).await;
                }
            }
            return;
        }

        // A spawned agent's own thread: fold it into its card, and nothing else.
        let main = self.rpc.thread_id.lock().unwrap().clone();
        if let (Some(t), Some(main)) = (params["threadId"].as_str(), main.as_deref()) {
            if t != main {
                self.sub_event(&method, params, t);
                return;
            }
        }

        match method.as_str() {
            "item/started" | "item/completed" if matches!(params["item"]["type"].as_str(), Some("collabAgentToolCall" | "subAgentActivity")) => self.sub_item(params, method == "item/completed"),
            "item/started" | "item/completed" | "item/reasoning/summaryTextDelta" | "item/reasoning/summaryPartAdded" if !crate::agenttools::on("codex.reasoning") && (method.starts_with("item/reasoning/") || params["item"]["type"] == "reasoning") => {}
            // Each reasoning item its own stretch: with concurrent summaries, two may come at once.
            "item/started" if params["item"]["type"] == "reasoning" => hub.think_start(&panel, &member, params["item"]["id"].as_str().unwrap_or("")),
            "item/reasoning/summaryTextDelta" => hub.think_more(&panel, &member, params["itemId"].as_str().unwrap_or(""), params["delta"].as_str().unwrap_or("")),
            // A new paragraph of the same stretch's summary.
            "item/reasoning/summaryPartAdded" if params["summaryIndex"].as_i64().unwrap_or(0) > 0 => hub.think_more(&panel, &member, params["itemId"].as_str().unwrap_or(""), "\n\n"),
            "item/reasoning/summaryPartAdded" => {}
            "item/completed" if params["item"]["type"] == "reasoning" => {
                let whole: Vec<&str> = params["item"]["summary"].as_array().into_iter().flatten().filter_map(|p| p.as_str()).collect();
                hub.think_end(&panel, &member, params["item"]["id"].as_str().unwrap_or(""), Some(&whole.join("\n\n")));
            }
            "item/started" => {
                let item = &params["item"];
                let id = item["id"].as_str().unwrap_or("").to_string();
                match item["type"].as_str().unwrap_or("") {
                    "agentMessage" => {
                        if !self.turn_text.is_empty() {
                            self.turn_text.push_str("\n\n");
                        }
                        self.push(&id, Body::Text { text: item["text"].as_str().unwrap_or("").to_string() }, true);
                    }
                    "commandExecution" => {
                        self.push(&id, Body::Tool { ended: None, tool_use_id: id.clone(), name: "Shell".into(), summary: display_command(item), detail: item["command"].as_str().unwrap_or("").to_string(), result: None, is_error: false, size: None, sub: None }, true);
                    }
                    "fileChange" => {
                        for c in item["changes"].as_array().into_iter().flatten() {
                            hub.note_edit_with(&panel, &member, c["path"].as_str().unwrap_or(""), |now| codex_before(c, now));
                        }
                        let (summary, detail) = file_changes(item, &self.cwd);
                        self.push(&id, Body::Tool { ended: None, tool_use_id: id.clone(), name: "Edit".into(), summary, detail, result: None, is_error: false, size: None, sub: None }, true);
                    }
                    "mcpToolCall" => {
                        let name = format!("{}.{}", item["server"].as_str().unwrap_or("mcp"), item["tool"].as_str().unwrap_or("tool"));
                        let (summary, detail) = summarize_tool(&name, &item["arguments"], &self.cwd);
                        self.push(&id, Body::Tool { ended: None, tool_use_id: id.clone(), name: display_tool_name(&name), summary, detail, result: None, is_error: false, size: None, sub: None }, true);
                    }
                    "webSearch" => {
                        self.push(&id, Body::Tool { ended: None, tool_use_id: id.clone(), name: "WebSearch".into(), summary: item["query"].as_str().unwrap_or("").to_string(), detail: String::new(), result: None, is_error: false, size: None, sub: None }, true);
                    }
                    // A picture being made (its built-in image tool): shown in the chat's picture wall once saved.
                    "imageGeneration" => {
                        self.push(&id, Body::Tool { ended: None, tool_use_id: id.clone(), name: "ImageGeneration".into(), summary: String::new(), detail: String::new(), result: None, is_error: false, size: None, sub: None }, true);
                    }
                    _ => {}
                }
            }
            "item/agentMessage/delta" => {
                let item = params["itemId"].as_str().unwrap_or("");
                let delta = params["delta"].as_str().unwrap_or("").to_string();
                if let Some(id) = self.items.get(item).cloned() {
                    self.turn_text.push_str(&delta);
                    hub.more_text(&panel, &id, &delta);
                }
            }
            // In the middle of a turn, by itself (one asked for is seen to as it ends).
            "item/completed" if params["item"]["type"] == "contextCompaction" => {
                if !hub.is_compacting(&panel, &member) {
                    hub.codex_compacted(&panel, &member);
                }
            }
            "item/completed" => {
                let item = &params["item"];
                let item_id = item["id"].as_str().unwrap_or("");
                let Some(id) = self.items.get(item_id).or_else(|| self.bg.get(item_id)).cloned() else { return };
                if self.bg.remove(item_id).is_some() {
                    let task = hub.with_ws(&panel, |ws| ws.members.iter().find(|m| m.id == member).and_then(|m| m.bg_tasks.iter().find(|t| t.id == item_id).cloned()));
                    hub.update_member(&panel, &member, |m| m.bg_tasks.retain(|t| t.id != item_id));
                    if let Some(task) = task {
                        let failed = item["exitCode"].as_i64().is_some_and(|c| c != 0) || matches!(item["status"].as_str(), Some("failed" | "declined"));
                        hub.bg_ended(&panel, &member, &task, failed);
                    }
                }
                match item["type"].as_str().unwrap_or("") {
                    "agentMessage" => {
                        let full = item["text"].as_str().unwrap_or("").to_string();
                        hub.update_msg(&panel, &id, |m| {
                            m.streaming = false;
                            if let Body::Text { text } = &mut m.body {
                                if !full.is_empty() {
                                    m.tail.clear();
                                    *text = full;
                                }
                            }
                        });
                    }
                    "commandExecution" => {
                        let out = item["aggregatedOutput"].as_str().unwrap_or("").to_string();
                        let code = item["exitCode"].as_i64();
                        let status = item["status"].as_str().unwrap_or("");
                        let failed = code.map(|c| c != 0).unwrap_or(false) || status == "failed" || status == "declined";
                        hub.stat_call(&panel, &member, &id, "shell", &json!({ "command": item["command"] }), if status == "declined" { "declined" } else { &out }, failed, code);
                        hub.update_msg(&panel, &id, |m| {
                            m.streaming = false;
                            if let Body::Tool { result, is_error, size, .. } = &mut m.body {
                                *size = Some(out.chars().count() as u64);
                                *result = Some(if out.is_empty() && status == "declined" { tr!("perm.denied") } else { out.chars().take(4000).collect() });
                                *is_error = code.map(|c| c != 0).unwrap_or(false) || status == "failed" || status == "declined";
                            }
                        });
                    }
                    // Its `result` is the picture itself in base64 (hundreds of kB): only where it was saved
                    // is kept, and that file is granted to the chat so its thumbnail and viewer can read it.
                    "imageGeneration" => {
                        let saved = item["savedPath"].as_str().unwrap_or("").to_string();
                        let failed = saved.is_empty() || item["status"] == "failed" || !item["failure"].is_null();
                        let prompt: String = item["revisedPrompt"].as_str().unwrap_or("").chars().take(300).collect();
                        if !failed {
                            hub.grant(&panel, &self.cwd, &[saved.clone()]);
                        }
                        let said = if failed { item["failure"].as_str().map(str::to_string).unwrap_or_else(|| item["failure"]["message"].as_str().unwrap_or("failed").to_string()) } else { saved.clone() };
                        hub.update_msg(&panel, &id, |m| {
                            m.streaming = false;
                            if let Body::Tool { result, is_error, summary, detail, .. } = &mut m.body {
                                *summary = prompt;
                                *detail = saved;
                                *result = Some(said);
                                *is_error = failed;
                            }
                        });
                    }
                    "fileChange" => {
                        let status = item["status"].as_str().unwrap_or("").to_string();
                        let (summary, detail) = file_changes(item, &self.cwd);
                        hub.update_msg(&panel, &id, |m| {
                            m.streaming = false;
                            if let Body::Tool { result, is_error, summary: s, detail: d, .. } = &mut m.body {
                                if !summary.is_empty() {
                                    *s = summary;
                                    *d = detail;
                                }
                                *result = Some(match status.as_str() { "completed" => tr!("tool.applied"), "declined" => tr!("perm.denied"), other => other.to_string() });
                                *is_error = status == "failed" || status == "declined";
                            }
                        });
                    }
                    _ => {
                        // MCP results are {content: [{type: "text", text}]}; show the text, not the envelope.
                        let r = &item["result"];
                        let text = if r["content"].is_array() { tool_result_text(&r["content"]) } else if r.is_null() { item["error"]["message"].as_str().unwrap_or("").to_string() } else { r.to_string() };
                        let full = text.chars().count() as u64;
                        let text: String = text.chars().take(2000).collect();
                        // Failed: the call itself (status / error) or the tool's own answer (isError).
                        let failed = matches!(item["status"].as_str(), Some("failed" | "declined")) || !item["error"].is_null() || r["isError"].as_bool().unwrap_or(false);
                        if item["type"] == "mcpToolCall" {
                            let tool = format!("{}.{}", item["server"].as_str().unwrap_or("mcp"), item["tool"].as_str().unwrap_or("tool"));
                            let said = if item["status"] == "declined" { "declined".to_string() } else { text.clone() };
                            hub.stat_call(&panel, &member, &id, &tool, &item["arguments"], &said, failed, None);
                        }
                        hub.update_msg(&panel, &id, |m| {
                            m.streaming = false;
                            if let Body::Tool { result, is_error, size, .. } = &mut m.body {
                                *result = Some(text);
                                *size = Some(full);
                                *is_error = failed;
                            }
                        });
                    }
                }
            }
            "account/rateLimits/updated" => {
                let rl = &params["rateLimits"];
                let mut usage = Vec::new();
                let mut resets = std::collections::BTreeMap::new();
                for (key, w) in [("primary", &rl["primary"]), ("secondary", &rl["secondary"])] {
                    if let Some(pct) = w["usedPercent"].as_f64() {
                        let mins = w["windowDurationMins"].as_u64().unwrap_or(0);
                        let name = if mins == 300 { "five_hour" } else if mins == 10080 { "seven_day" } else { key };
                        usage.push((name.to_string(), pct / 100.0));
                        if let Some(t) = w["resetsAt"].as_u64() {
                            resets.insert(name.to_string(), t);
                        }
                    }
                }
                hub.update_member(&panel, &member, |m| usage.into_iter().for_each(|(k, u)| {
                    m.usage.insert(k, u);
                }));
                // The same numbers belong to the account (Claude's path does this too).
                let m = hub.with_ws(&panel, |ws| ws.members.iter().find(|m| m.id == member).cloned());
                if let Some(m) = m {
                    if hub.accounts.record_usage(&hub.accounts.resolve(m.kind, m.account.as_deref()), &m.usage, &resets) {
                        hub.emit_accounts();
                    }
                }
            }
            // Its plan for the turn: the chat's to-do card for it.
            "turn/plan/updated" => {
                let todos = params["plan"].as_array().map(|a| a.iter().map(|s| crate::workspace::TodoStep::new(s["step"].as_str().unwrap_or(""), s["status"].as_str().unwrap_or(""))).collect()).unwrap_or_default();
                hub.set_todo(&panel, &member, "", todos);
            }
            "error" => {
                let text = params["error"]["message"].as_str().or(params["message"].as_str()).unwrap_or("Codex reported an error").to_string();
                if !self.turn_errors.contains(&text) {
                    self.turn_errors.push(text.clone());
                    hub.system(&panel, &member, text, true);
                }
            }
            "thread/tokenUsage/updated" => {
                hub.touch(&panel, &member);
                let last = &params["tokenUsage"]["last"];
                let n = |k: &str| last[k].as_u64().unwrap_or(0);
                let (used, window) = (n("totalTokens"), params["tokenUsage"]["modelContextWindow"].as_u64());
                // While compacting, this is the summarising call, which read the whole history:
                // not the context it leaves (compact_done marks that as not known).
                let compacting = hub.is_compacting(&panel, &member);
                hub.update_member(&panel, &member, |m| {
                    if used > 0 && !compacting {
                        m.context_used = used;
                        m.context_estimated = false;
                    }
                    if let Some(w) = window {
                        m.context_window = w;
                    }
                });
                self.turn_usage.input += n("inputTokens");
                self.turn_usage.cached += n("cachedInputTokens");
                self.turn_usage.output += n("outputTokens");
            }
            "turn/completed" if hub.is_compacting(&panel, &member) => {
                *self.rpc.turn_id.lock().unwrap() = None;
                self.items.clear();
                let error = (params["turn"]["status"] == "failed").then(|| params["turn"]["error"]["message"].as_str().unwrap_or("Codex turn failed").to_string());
                super::spawn_compact_done(hub, panel, member, None, error);
            }
            "turn/completed" => {
                let turn = &params["turn"];
                let usage = std::mem::take(&mut self.turn_usage);
                hub.finish_turn(&panel, &member, (usage.input + usage.output > 0).then_some(usage));
                *self.rpc.turn_id.lock().unwrap() = None;
                let shown = std::mem::take(&mut self.turn_errors);
                if turn["status"] == "failed" {
                    let text = turn["error"]["message"].as_str().unwrap_or("Codex turn failed").to_string();
                    if !shown.contains(&text) {
                        hub.system(&panel, &member, text, true);
                    }
                }
                // A command still running goes on in the background; its card waits for the result.
                let running: Vec<(String, String, String)> = self
                    .items
                    .iter()
                    .filter_map(|(item, id)| {
                        hub.with_ws(&panel, |ws| match ws.message_mut(id).map(|m| &m.body) {
                            Some(Body::Tool { name, summary, result: None, .. }) if name == "Shell" => Some((item.clone(), id.clone(), summary.clone())),
                            _ => None,
                        })
                    })
                    .collect();
                if !running.is_empty() {
                    let tasks: Vec<BgTask> = running.iter().map(|(item, _, summary)| BgTask { id: item.clone(), kind: "command".into(), description: summary.clone() }).collect();
                    self.bg.extend(running.into_iter().map(|(item, id, _)| (item, id)));
                    hub.update_member(&panel, &member, |m| m.bg_tasks.extend(tasks));
                }
                // Anything still marked streaming from this turn is done.
                let open: Vec<String> = self.items.values().cloned().collect();
                for id in open {
                    let streaming = hub.with_ws(&panel, |ws| ws.message_mut(&id).map(|m| m.streaming).unwrap_or(false));
                    if streaming {
                        hub.update_msg(&panel, &id, |m| m.streaming = false);
                    }
                }
                self.items.clear();
                hub.update_member(&panel, &member, |m| m.status = MemberStatus::Idle);
                let text = std::mem::take(&mut self.turn_text);
                let ids = std::mem::take(&mut self.turn_text_ids);
                spawn_turn_ended(hub, panel, member, text, ids, self.cwd.clone());
            }
            _ => {}
        }
    }
}

/// Kept as a plain fn so the reader's future type doesn't recurse into `turn_ended` → `deliver` → `spawn_codex`.
fn spawn_turn_ended(hub: Arc<Hub>, panel: String, member: String, text: String, ids: Vec<String>, cwd: String) {
    tokio::spawn(async move { hub.turn_ended(panel, member, text, ids, cwd).await });
}

// From issues #6 and #7 (fault injection, no CLI or account needed).
#[cfg(test)]
mod issue_regressions {
    use super::*;

    // Concurrent summaries: two reasoning items' words come interleaved; each stays its own.
    #[tokio::test]
    async fn interleaved_reasoning_summaries_stay_apart() {
        let hub = Hub::new();
        let panel = crate::model::new_id();
        let member: Member = serde_json::from_value(json!({"id":"cx","alias":"codex","kind":"codex","status":"thinking"})).unwrap();
        hub.with_ws(&panel, |ws| ws.members.push(member.clone()));
        let rpc = Arc::new(Rpc::new());
        *rpc.thread_id.lock().unwrap() = Some("t".into());
        let mut r = Reader::new(hub.clone(), panel.clone(), "cx".into(), "/tmp".into(), rpc);
        let n = |method: &str, params: Value| json!({ "method": method, "params": params });
        r.handle(n("item/started", json!({"threadId":"t","item":{"type":"reasoning","id":"A"}}))).await;
        r.handle(n("item/started", json!({"threadId":"t","item":{"type":"reasoning","id":"B"}}))).await;
        r.handle(n("item/reasoning/summaryTextDelta", json!({"threadId":"t","itemId":"A","delta":"A1","summaryIndex":0}))).await;
        r.handle(n("item/reasoning/summaryTextDelta", json!({"threadId":"t","itemId":"B","delta":"B1","summaryIndex":0}))).await;
        r.handle(n("item/reasoning/summaryTextDelta", json!({"threadId":"t","itemId":"A","delta":"A2","summaryIndex":0}))).await;
        r.handle(n("item/completed", json!({"threadId":"t","item":{"type":"reasoning","id":"A","summary":["A1A2"]}}))).await;
        r.handle(n("item/completed", json!({"threadId":"t","item":{"type":"reasoning","id":"B","summary":["B1"]}}))).await;
        let steps = hub.with_ws(&panel, |ws| ws.messages.iter().find_map(|m| if let Body::Think { steps, live } = &m.body { assert!(!live); Some(steps.clone()) } else { None })).unwrap();
        assert_eq!(steps.iter().map(|s| s.text.as_str()).collect::<Vec<_>>(), ["A1A2", "B1"]);
    }

    // A turn stopped by force never reports its end: the next turn starts with nothing of its thinking.
    #[test]
    fn a_turn_stopped_by_force_leaves_no_thinking_behind() {
        let hub = Hub::new();
        let panel = crate::model::new_id();
        let member: Member = serde_json::from_value(json!({"id":"cx","alias":"codex","kind":"codex","status":"thinking"})).unwrap();
        hub.with_ws(&panel, |ws| ws.members.push(member));
        hub.think_start(&panel, "cx", "A");
        hub.think_more(&panel, "cx", "A", "half a thought");
        hub.think_over(&panel, "cx");
        hub.think_more(&panel, "cx", "B", "next turn");
        let cards: Vec<Vec<String>> = hub.with_ws(&panel, |ws| ws.messages.iter().filter_map(|m| if let Body::Think { steps, .. } = &m.body { Some(steps.iter().map(|s| s.text.clone()).collect()) } else { None }).collect());
        assert_eq!(cards, [vec!["half a thought".to_string()], vec!["next turn".to_string()]], "a new card for the new turn");
    }

    #[tokio::test]
    async fn rejected_turn_does_not_consume_unseen_messages() {
        let hub = Hub::new();
        let panel = crate::model::new_id();
        let member: Member = serde_json::from_value(json!({"id":"audit","alias":"audit","kind":"codex"})).unwrap();
        hub.with_ws(&panel, |ws| ws.members.push(member.clone()));
        hub.push_msg(&panel, msg("you", Body::Text { text: "Remember the audit marker 7429".into() }, false));
        let mut child = Command::new("/bin/cat").stdin(Stdio::piped()).stdout(Stdio::null()).kill_on_drop(true).spawn().unwrap();
        let stdin = child.stdin.take().unwrap();
        let child = Arc::new(tokio::sync::Mutex::new(child));
        let rpc = Arc::new(Rpc::new());
        *rpc.thread_id.lock().unwrap() = Some("test-thread".into());
        hub.procs.lock().unwrap().insert((panel.clone(), member.id.clone()), Proc { stdin: Arc::new(tokio::sync::Mutex::new(stdin)), child: child.clone(), generation: 1, codex: Some(rpc.clone()), acp: None, mcp: vec![], spec: crate::agents::spec(&member), skills: vec![], ro: false, dir: String::new(), hold: None, role: 0 });
        let responder = tokio::spawn(async move {
            loop {
                let id = rpc.pending.lock().unwrap().keys().next().copied();
                if let Some(id) = id {
                    rpc.resolve(id, json!({"id": id, "error": {"code": -32000, "message": "test: turn rejected"}}));
                    break;
                }
                tokio::task::yield_now().await;
            }
        });
        let result = hub.deliver(&panel, &member, "/tmp").await;
        responder.await.unwrap();
        child.lock().await.kill().await.unwrap();
        assert!(result.unwrap_err().contains("turn rejected"));
        let seen = hub.with_ws(&panel, |ws| ws.members[0].seen);
        assert_eq!(seen, 0, "a rejected turn must leave the human's message to be delivered again");
    }

    // Stopped just as a turn was handed to it (no turn id from Codex yet): its process goes, and
    // with it anything that would say the turn ended. It is free again at once: idle, its lock
    // let go, so what the human sends it next reaches it (it had gone deaf, #7000).
    #[tokio::test]
    async fn stopped_before_its_turn_has_an_id_it_still_hears_the_next_message() {
        let hub = Hub::new();
        let panel = crate::model::new_id();
        let member: Member = serde_json::from_value(json!({"id":"astra","alias":"astra","kind":"codex"})).unwrap();
        hub.with_ws(&panel, |ws| ws.members.push(member.clone()));
        let mut child = Command::new("/bin/cat").stdin(Stdio::piped()).stdout(Stdio::null()).kill_on_drop(true).spawn().unwrap();
        let stdin = child.stdin.take().unwrap();
        let rpc = Arc::new(Rpc::new());
        hub.procs.lock().unwrap().insert((panel.clone(), member.id.clone()), Proc { stdin: Arc::new(tokio::sync::Mutex::new(stdin)), child: Arc::new(tokio::sync::Mutex::new(child)), generation: 1, codex: Some(rpc), acp: None, mcp: vec![], spec: crate::agents::spec(&member), skills: vec![], ro: false, dir: String::new(), hold: None, role: 0 });
        // Its turn just handed over: answering, its lock taken, Codex not yet back with the turn's id.
        hub.update_member(&panel, "astra", |m| m.status = MemberStatus::Thinking);
        hub.rt(&panel, |r| r.busy.insert("astra".into()));
        hub.stop_member(&panel, "astra").await;
        for _ in 0..50 {
            if !hub.rt(&panel, |r| r.busy.contains("astra")) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(hub.with_ws(&panel, |ws| ws.members[0].status), MemberStatus::Idle);
        assert!(!hub.rt(&panel, |r| r.busy.contains("astra")), "its lock is let go");
        // A message for it now goes out to it, not waiting for a turn that will never end.
        hub.rt(&panel, |r| r.queue.push(crate::agents::Batch { to: Some(["astra".to_string()].into()), msgs: vec![("m1".into(), 1)], open: false, parallel: false, given: Default::default(), hold: None, ask: None }));
        let members = hub.speakers(&panel);
        assert_eq!(hub.rt(&panel, |r| r.release(&members)), vec!["astra".to_string()]);
    }

    // Told to stop in the middle of a turn, Codex never answers: the wait is counted from the
    // stop, not from an answer (it was up to a minute more), and then its process goes.
    #[tokio::test]
    async fn one_that_never_answers_the_stop_is_stopped_all_the_same() {
        let hub = Hub::new();
        let panel = crate::model::new_id();
        for id in ["astra", "nova"] {
            let member: Member = serde_json::from_value(json!({"id":id,"alias":id,"kind":"codex"})).unwrap();
            hub.with_ws(&panel, |ws| ws.members.push(member.clone()));
            let mut child = Command::new("/bin/cat").stdin(Stdio::piped()).stdout(Stdio::null()).kill_on_drop(true).spawn().unwrap();
            let stdin = child.stdin.take().unwrap();
            let rpc = Arc::new(Rpc::new());
            *rpc.thread_id.lock().unwrap() = Some("th".into());
            *rpc.turn_id.lock().unwrap() = Some("t".into());
            hub.procs.lock().unwrap().insert((panel.clone(), id.into()), Proc { stdin: Arc::new(tokio::sync::Mutex::new(stdin)), child: Arc::new(tokio::sync::Mutex::new(child)), generation: 1, codex: Some(rpc), acp: None, mcp: vec![], spec: crate::agents::spec(&member), skills: vec![], ro: false, dir: String::new(), hold: None, role: 0 });
            hub.update_member(&panel, id, |m| m.status = MemberStatus::Thinking);
        }
        let wait = crate::agents::STOP_WAIT;
        // Both at once: the second isn't kept going by the first.
        tokio::time::timeout(wait * 3 / 2, hub.interrupt_all(&panel)).await.expect("the stop itself doesn't hang");
        tokio::time::sleep(wait / 2).await;
        assert!(hub.with_ws(&panel, |ws| ws.members.iter().all(|m| m.status == MemberStatus::Idle)));
        assert!(hub.procs.lock().unwrap().is_empty(), "their processes went");
    }

    // Stopped while compacting: the process goes, and with it the end of the compact that would
    // have handed it what it missed meanwhile. The compact ends here: idle, no longer
    // compacting, and what waited for it goes to it in a round of its own.
    #[tokio::test]
    async fn stopped_while_compacting_it_gets_what_it_missed() {
        let hub = Hub::new();
        let panel = crate::model::new_id();
        let member: Member = serde_json::from_value(json!({"id":"astra","alias":"astra","kind":"codex"})).unwrap();
        hub.with_ws(&panel, |ws| ws.members.push(member.clone()));
        let mut child = Command::new("/bin/cat").stdin(Stdio::piped()).stdout(Stdio::null()).kill_on_drop(true).spawn().unwrap();
        let stdin = child.stdin.take().unwrap();
        let rpc = Arc::new(Rpc::new());
        *rpc.turn_id.lock().unwrap() = Some("compact-turn".into());
        hub.procs.lock().unwrap().insert((panel.clone(), member.id.clone()), Proc { stdin: Arc::new(tokio::sync::Mutex::new(stdin)), child: Arc::new(tokio::sync::Mutex::new(child)), generation: 1, codex: Some(rpc), acp: None, mcp: vec![], spec: crate::agents::spec(&member), skills: vec![], ro: false, dir: String::new(), hold: None, role: 0 });
        hub.update_member(&panel, "astra", |m| m.status = MemberStatus::Compacting);
        // A round went on without it meanwhile.
        hub.rt(&panel, |r| { r.compacting.insert("astra".into(), "/tmp".into()); r.missed.insert("astra".into()); });
        hub.stop_member(&panel, "astra").await;
        assert_eq!(hub.with_ws(&panel, |ws| ws.members[0].status), MemberStatus::Idle);
        assert!(!hub.is_compacting(&panel, "astra"), "no longer compacting");
        assert!(hub.rt(&panel, |r| r.queue.iter().any(|b| b.to.as_ref().is_some_and(|t| t.contains("astra")))), "what it missed is on its way to it");
    }

    // A turn the provider refuses comes as an `error` notification and again on `turn/completed`
    // with the same message: the chat shows it once. The next turn's error still shows.
    #[tokio::test]
    async fn a_failed_turns_error_shows_once() {
        let hub = Hub::new();
        let panel = crate::model::new_id();
        let mut reader = Reader::new(hub.clone(), panel.clone(), "audit".into(), "/tmp".into(), Arc::new(Rpc::new()));
        let flagged = "Invalid prompt: your prompt was flagged";
        let errors = |hub: &Arc<Hub>| hub.snapshot(&panel)["ws"]["messages"].as_array().unwrap().iter().filter(|m| m["kind"] == "error").count();
        reader.handle(json!({"method":"error","params":{"error":{"message":flagged},"willRetry":false}})).await;
        reader.handle(json!({"method":"turn/completed","params":{"turn":{"id":"t1","status":"failed","error":{"message":flagged}}}})).await;
        assert_eq!(errors(&hub), 1, "the same error twice in one turn shows once");
        reader.handle(json!({"method":"turn/completed","params":{"turn":{"id":"t2","status":"failed","error":{"message":flagged}}}})).await;
        assert_eq!(errors(&hub), 2, "a later turn's failure shows again");
    }

    // Codex's plan for a turn is one to-do card, updated in place; the next turn gets its own.
    #[tokio::test]
    async fn a_turns_plan_is_one_todo_card_updated_in_place() {
        let hub = Hub::new();
        let panel = crate::model::new_id();
        let mut reader = Reader::new(hub.clone(), panel.clone(), "audit".into(), "/tmp".into(), Arc::new(Rpc::new()));
        let todos = |hub: &Arc<Hub>| hub.snapshot(&panel)["ws"]["messages"].as_array().unwrap().iter().filter(|m| m["kind"] == "todo").cloned().collect::<Vec<_>>();
        let plan = |a: &str, b: &str| json!({"method":"turn/plan/updated","params":{"turnId":"t1","plan":[{"step":"read","status":a},{"step":"fix","status":b}]}});
        reader.handle(plan("inProgress", "pending")).await;
        reader.handle(plan("completed", "inProgress")).await;
        let cards = todos(&hub);
        assert_eq!(cards.len(), 1, "one card per turn: {cards:?}");
        let steps: Vec<_> = cards[0]["todos"].as_array().unwrap().iter().map(|t| (t["text"].as_str().unwrap(), t["state"].as_str().unwrap())).collect();
        assert_eq!(steps, [("read", "done"), ("fix", "doing")]);
        reader.handle(json!({"method":"turn/completed","params":{"turn":{"id":"t1","status":"completed"}}})).await;
        reader.handle(plan("pending", "pending")).await;
        assert_eq!(todos(&hub).len(), 2, "the next turn's plan is a card of its own");
    }

    // A picture Codex made: one tool line with where it was saved (never the base64 it comes with),
    // and the file granted to the chat so its thumbnail can be read.
    #[tokio::test]
    async fn a_made_picture_keeps_its_path_and_is_granted() {
        let hub = Hub::new();
        let panel = crate::model::new_id();
        let dir = std::env::temp_dir().join(crate::model::new_id());
        std::fs::create_dir_all(&dir).unwrap();
        let png = dir.join("a.png");
        std::fs::write(&png, b"png").unwrap();
        let saved = std::fs::canonicalize(&png).unwrap().to_string_lossy().to_string();
        let mut reader = Reader::new(hub.clone(), panel.clone(), "audit".into(), "/nonexistent".into(), Arc::new(Rpc::new()));
        reader.handle(json!({"method":"item/started","params":{"item":{"type":"imageGeneration","id":"g1","status":"in_progress","result":""}}})).await;
        reader.handle(json!({"method":"item/completed","params":{"item":{"type":"imageGeneration","id":"g1","status":"completed","revisedPrompt":"a red circle","result":"iVBORw0KGgo".repeat(1000),"failure":null,"savedPath":saved}}})).await;
        let snap = hub.snapshot(&panel);
        let tools: Vec<_> = snap["ws"]["messages"].as_array().unwrap().iter().filter(|m| m["kind"] == "tool").cloned().collect();
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0]["name"], "ImageGeneration");
        assert_eq!(tools[0]["detail"], saved);
        assert_eq!(tools[0]["summary"], "a red circle");
        assert_eq!(tools[0]["is_error"], false);
        assert!(!tools[0].to_string().contains("iVBORw0KGgo"), "the base64 isn't kept");
        assert!(hub.usable_file(&panel, "/nonexistent", &saved).is_some(), "granted to the chat");
        std::fs::remove_dir_all(dir).ok();
    }

    async fn check_mcp_failure(result: Value, error: Value) {
        let hub = Hub::new();
        let panel = crate::model::new_id();
        let mut reader = Reader::new(hub.clone(), panel.clone(), "audit".into(), "/tmp".into(), Arc::new(Rpc::new()));
        reader.handle(json!({"method":"item/started","params":{"item":{"type":"mcpToolCall","id":"tool1","server":"recursion","tool":"doc_read","arguments":{"id":"missing"}}}})).await;
        reader.handle(json!({"method":"item/completed","params":{"item":{"type":"mcpToolCall","id":"tool1","status":"failed","result":result,"error":error}}})).await;
        let state = hub.snapshot(&panel);
        let row = state["ws"]["messages"].as_array().unwrap().last().unwrap();
        assert_eq!(row["streaming"], false);
        assert_eq!(row["is_error"], true, "failed MCP row: {row}");
    }

    #[tokio::test]
    async fn mcp_transport_failure_is_marked_error() {
        check_mcp_failure(Value::Null, json!({"message":"test transport failure"})).await;
    }

    #[tokio::test]
    async fn mcp_result_error_is_marked_error() {
        check_mcp_failure(json!({"content":[{"type":"text","text":"document not found"}],"isError":true}), Value::Null).await;
    }

    // #50: the summarising call reads the whole history; the context after a compaction is not
    // known until the next reply, and the sidebar says so instead of a figure higher than before.
    #[tokio::test]
    async fn compaction_shows_not_known_rather_than_the_summarising_call() {
        let hub = Hub::new();
        let panel = crate::model::new_id();
        let member: Member = serde_json::from_value(json!({"id":"a","alias":"a","kind":"codex","context_used":110_000,"context_window":1_000_000})).unwrap();
        hub.with_ws(&panel, |ws| ws.members.push(member));
        hub.rt(&panel, |r| r.compacting.insert("a".into(), "/tmp".into()));
        let mut reader = Reader::new(hub.clone(), panel.clone(), "a".into(), "/tmp".into(), Arc::new(Rpc::new()));
        let usage = |n: u64| json!({"method":"thread/tokenUsage/updated","params":{"tokenUsage":{"last":{"totalTokens":n},"modelContextWindow":1_000_000}}});
        reader.handle(usage(120_000)).await;
        assert_eq!(hub.with_ws(&panel, |ws| ws.members[0].context_used), 110_000);
        hub.compact_done(&panel, "a", None, None).await;
        let m = hub.with_ws(&panel, |ws| ws.members[0].clone());
        assert_eq!((m.context_used, m.context_estimated), (0, true));
        reader.handle(usage(40_000)).await;
        let m = hub.with_ws(&panel, |ws| ws.members[0].clone());
        assert_eq!((m.context_used, m.context_estimated), (40_000, false));
    }

    // Codex left `sleep 25` running in a background session and ended its turn; it reported the
    // command done 23 seconds later, outside any turn. The card used to spin for good.
    #[tokio::test]
    async fn command_outliving_its_turn_gets_its_result() {
        let hub = Hub::new();
        let panel = crate::model::new_id();
        let member: Member = serde_json::from_value(json!({"id":"audit","alias":"audit","kind":"codex","status":"thinking"})).unwrap();
        hub.with_ws(&panel, |ws| ws.members.push(member));
        let mut reader = Reader::new(hub.clone(), panel.clone(), "audit".into(), "/tmp".into(), Arc::new(Rpc::new()));
        reader.handle(json!({"method":"item/started","params":{"item":{"type":"commandExecution","id":"exec1","command":"/bin/bash -lc 'sleep 25; echo FINISHED'","status":"inProgress"}}})).await;
        reader.handle(json!({"method":"turn/completed","params":{"turn":{"id":"t1","status":"completed"}}})).await;
        let bg = hub.with_ws(&panel, |ws| ws.members[0].bg_tasks.clone());
        assert_eq!(bg.len(), 1, "still running: background work");
        assert_eq!(bg[0].id, "exec1");
        reader.handle(json!({"method":"item/completed","params":{"item":{"type":"commandExecution","id":"exec1","status":"completed","exitCode":0,"aggregatedOutput":"FINISHED\r\n"}}})).await;
        assert!(hub.with_ws(&panel, |ws| ws.members[0].bg_tasks.is_empty()), "done: no background work left");
        let said = hub.snapshot(&panel)["ws"]["messages"].as_array().unwrap().iter().any(|m| m["text"].as_str().is_some_and(|t| t.contains("@audit") && t.contains("sleep 25")));
        assert!(said, "the chat says whose background work ended");
        let state = hub.snapshot(&panel);
        let row = state["ws"]["messages"].as_array().unwrap().iter().find(|m| m["name"] == "Shell").cloned().unwrap();
        assert_eq!(row["result"], "FINISHED\r\n", "the card shows its result: {row}");
    }

    #[tokio::test]
    async fn a_spawned_agent_that_asks_or_is_interrupted_says_so_on_its_card() {
        let hub = Hub::new();
        let panel = crate::model::new_id();
        let member: Member = serde_json::from_value(json!({"id":"x","alias":"x","kind":"codex","status":"thinking"})).unwrap();
        hub.with_ws(&panel, |ws| ws.members.push(member));
        let rpc = Arc::new(Rpc::new());
        *rpc.thread_id.lock().unwrap() = Some("main".into());
        let mut r = Reader::new(hub.clone(), panel.clone(), "x".into(), "/tmp".into(), rpc);
        let find = |k: &str, v: &str| hub.snapshot(&panel)["ws"]["messages"].as_array().unwrap().iter().find(|m| m[k] == v).unwrap().clone();
        r.handle(json!({"method":"item/started","params":{"threadId":"kid","item":{"type":"commandExecution","id":"k1","command":"rm x"}}})).await;
        r.handle(json!({"id":7,"method":"item/commandExecution/requestApproval","params":{"threadId":"kid","itemId":"k1","command":"rm x"}})).await;
        let (card, ask) = (find("name", "Agent"), find("kind", "permission"));
        assert!(ask["request_id"].is_string());
        assert_eq!(card["sub"]["calls"][0]["ask"], ask["request_id"], "{card}");
        r.handle(json!({"method":"turn/completed","params":{"threadId":"kid","turn":{"id":"kt","status":"interrupted"}}})).await;
        let card = find("name", "Agent");
        assert_eq!((card["is_error"].clone(), card["result"].clone(), card["sub"]["done"].clone()), (json!(true), json!("interrupted"), json!(true)), "{card}");
    }

    // Codex runs a spawned agent on its own thread, over this same connection: its words folded
    // into our bubble and its turn ending ended ours.
    #[tokio::test]
    async fn a_spawned_agent_folds_into_its_card_and_doesnt_end_our_turn() {
        let hub = Hub::new();
        let panel = crate::model::new_id();
        let member: Member = serde_json::from_value(json!({"id":"x","alias":"x","kind":"codex","status":"thinking"})).unwrap();
        hub.with_ws(&panel, |ws| ws.members.push(member));
        let rpc = Arc::new(Rpc::new());
        *rpc.thread_id.lock().unwrap() = Some("main".into());
        let mut r = Reader::new(hub.clone(), panel.clone(), "x".into(), "/tmp".into(), rpc);
        let on = |t: &str, method: &str, params: Value| { let mut p = params; p["threadId"] = json!(t); json!({"method": method, "params": p}) };
        r.handle(on("main", "item/completed", json!({"item":{"type":"collabAgentToolCall","id":"c1","tool":"spawnAgent","status":"completed","senderThreadId":"main","receiverThreadIds":["kid"],"prompt":"Review the lock\nin detail","agentsStates":{}}}))).await;
        r.handle(on("kid", "item/started", json!({"item":{"type":"commandExecution","id":"k1","command":"rg lock"}}))).await;
        r.handle(on("kid", "item/started", json!({"item":{"type":"agentMessage","id":"k2","text":""}}))).await;
        r.handle(on("kid", "item/agentMessage/delta", json!({"itemId":"k2","delta":"KID"}))).await;
        r.handle(on("kid", "item/completed", json!({"item":{"type":"agentMessage","id":"k2","text":"KID REPORT"}}))).await;
        r.handle(on("kid", "turn/completed", json!({"turn":{"id":"kt","status":"completed"}}))).await;
        assert_eq!(hub.with_ws(&panel, |ws| ws.members[0].status), MemberStatus::Thinking, "its turn ending isn't ours");
        let msgs = hub.snapshot(&panel)["ws"]["messages"].as_array().unwrap().clone();
        assert!(msgs.iter().all(|m| m["text"].as_str().is_none_or(|t| !t.contains("KID"))), "not in the chat as ours: {msgs:?}");
        let card = msgs.iter().find(|m| m["name"] == "Agent").unwrap();
        assert_eq!(card["summary"], "Review the lock");
        assert_eq!((card["sub"]["tools"].clone(), card["sub"]["report"].clone(), card["sub"]["done"].clone()), (json!(1), json!("KID REPORT"), json!(true)), "{card}");
        r.handle(on("main", "turn/completed", json!({"turn":{"id":"t","status":"completed"}}))).await;
        assert_eq!(hub.with_ws(&panel, |ws| ws.members[0].status), MemberStatus::Idle, "ours does end it");
    }
}
