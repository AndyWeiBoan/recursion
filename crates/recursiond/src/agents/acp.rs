//! ACP driver: any agent that speaks the Agent Client Protocol over stdio
//! (<https://agentclientprotocol.com>), such as OpenCode (`opencode acp`) or Recursion's own
//! built-in agent (`recursion-agent`).
//!
//! Flow: initialize → session/new (or session/load) → session/set_config_option (model) →
//! session/prompt per delivery, whose answer ends the turn. `session/update` notifications
//! stream text and tool calls; `session/request_permission` becomes a permission card;
//! stopping sends `session/cancel`.
//!
//! Which agent a member runs is its `account` field: the name of an entry in
//! `~/.recursion/acp.json` (see [`AgentSpec`]).

use super::{group_prompt, msg, Hub, PendingPerm, Proc};
use crate::workspace::{display_tool_name, Body, Member, MemberStatus, PermState, TurnUsage};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::oneshot;

/// One agent in `~/.recursion/acp.json`:
///
/// ```json
/// { "agents": {
///     "builtin":  { "name": "Built-in", "command": "recursion-agent", "env": { "RECURSION_LLM_BASE": "http://host:6969/v1", "RECURSION_LLM_KEY": "$keychain:recursion-omlx" } },
///     "opencode": { "name": "OpenCode", "command": "~/.opencode/bin/opencode", "args": ["acp"], "env": { "OPENCODE_CONFIG_CONTENT": "{\"permission\":{\"edit\":\"ask\",\"bash\":\"ask\"}}" } }
/// } }
/// ```
///
/// An env value `$keychain:<service>` is read from the macOS keychain when the agent starts
/// (`$env:NAME` from the daemon's environment), so no key sits in the file or in the chat.
#[derive(Debug, Clone, Deserialize)]
pub struct AgentSpec {
    #[serde(default)]
    pub name: Option<String>,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: HashMap<String, String>,
}

#[derive(Debug, Default, Deserialize)]
struct Config {
    #[serde(default)]
    agents: HashMap<String, AgentSpec>,
}

fn config_path() -> std::path::PathBuf {
    std::env::var_os("RECURSION_HOME").map(std::path::PathBuf::from).unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join(".recursion")).join("acp.json")
}

/// The ACP agents the human set up, by name.
pub fn agents() -> HashMap<String, AgentSpec> {
    std::fs::read_to_string(config_path()).ok().and_then(|s| serde_json::from_str::<Config>(&s).ok()).map(|c| c.agents).unwrap_or_default()
}

fn expand(s: &str) -> String {
    match s.strip_prefix("~/") {
        Some(rest) => dirs::home_dir().unwrap_or_default().join(rest).to_string_lossy().to_string(),
        None => s.to_string(),
    }
}

/// `recursion-agent` ships next to the daemon; elsewhere it is looked up on PATH.
fn resolve_command(cmd: &str) -> String {
    if cmd == "recursion-agent" {
        if let Some(dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf())) {
            let p = dir.join("recursion-agent");
            if p.is_file() {
                return p.to_string_lossy().to_string();
            }
        }
    }
    expand(cmd)
}

async fn env_value(v: &str) -> Result<String, String> {
    // `$env:NAME`: from the daemon's own environment (tests, or a key the launcher exports).
    if let Some(name) = v.strip_prefix("$env:") {
        return std::env::var(name).map_err(|_| format!("environment variable {name} is not set"));
    }
    let Some(service) = v.strip_prefix("$keychain:") else { return Ok(expand(v)) };
    let out = Command::new("/usr/bin/security").args(["find-generic-password", "-s", service, "-w"]).output().await.map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(format!("no keychain item '{service}'"));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim_end_matches('\n').to_string())
}

pub struct Rpc {
    next_id: AtomicU64,
    pending: Mutex<HashMap<u64, oneshot::Sender<Value>>>,
    pub session_id: Mutex<Option<String>>,
    /// The id of the `session/prompt` in flight: its answer ends the turn.
    prompt_id: Mutex<Option<u64>>,
    /// A new session has not had the group prompt yet: it goes ahead of the first message.
    fresh: AtomicBool,
    /// While `session/load` replays the old conversation: those updates are not news.
    loading: AtomicBool,
    /// The agent's last line on stderr: why it stopped, when it does.
    last_err: Mutex<String>,
}

impl Rpc {
    fn new() -> Self {
        Rpc { next_id: AtomicU64::new(1), pending: Mutex::new(HashMap::new()), session_id: Mutex::new(None), prompt_id: Mutex::new(None), fresh: AtomicBool::new(false), loading: AtomicBool::new(false), last_err: Mutex::new(String::new()) }
    }

    async fn call(&self, hub: &Hub, panel: &str, member: &str, method: &str, params: Value, secs: u64) -> Result<Value, String> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, tx);
        hub.write(panel, member, json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })).await?;
        let resp = tokio::time::timeout(std::time::Duration::from_secs(secs), rx).await.map_err(|_| format!("the agent did not answer {method}"))?.map_err(|_| {
            let why = self.last_err.lock().unwrap().clone();
            if why.is_empty() { crate::tr!("acp.err.exited") } else { crate::tr!("acp.err.exitedWhy", why = why) }
        })?;
        if let Some(err) = resp.get("error") {
            return Err(format!("{method} failed: {}", err["message"].as_str().unwrap_or(&err.to_string())));
        }
        Ok(resp["result"].clone())
    }

    fn resolve(&self, id: u64, resp: Value) -> bool {
        match self.pending.lock().unwrap().remove(&id) {
            Some(tx) => {
                let _ = tx.send(resp);
                true
            }
            None => false,
        }
    }

    /// Starts a turn: `session/prompt`, answered when the turn is over (see `Reader`).
    pub async fn start_turn(&self, hub: &Arc<Hub>, panel: &str, member: &str, text: &str) -> Result<(), String> {
        let sid = self.session_id.lock().unwrap().clone().ok_or("ACP session not started yet")?;
        let text = if self.fresh.swap(false, Ordering::Relaxed) { format!("{}\n\n{text}", group_prompt(&hub.alias_of(panel, member).unwrap_or_default())) } else { text.to_string() };
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        *self.prompt_id.lock().unwrap() = Some(id);
        hub.write(panel, member, json!({ "jsonrpc": "2.0", "id": id, "method": "session/prompt", "params": { "sessionId": sid, "prompt": [{ "type": "text", "text": text }] } })).await
    }

    pub async fn interrupt(&self, hub: &Arc<Hub>, panel: &str, member: &str) {
        let sid = self.session_id.lock().unwrap().clone();
        if let Some(sid) = sid {
            let _ = hub.write(panel, member, json!({ "jsonrpc": "2.0", "method": "session/cancel", "params": { "sessionId": sid } })).await;
        }
        // Permission questions still open are answered "cancelled", as the protocol asks.
        let open: Vec<(String, Value)> = hub.perms.lock().unwrap().iter().filter(|(_, p)| p.panel == panel && p.member == member && p.acp_options.is_some()).map(|(k, p)| (k.clone(), p.codex_request.clone().unwrap_or(Value::Null))).collect();
        for (k, rpc_id) in open {
            let p = hub.perms.lock().unwrap().remove(&k);
            if let Some(p) = p {
                let _ = hub.write(panel, member, json!({ "jsonrpc": "2.0", "id": rpc_id, "result": { "outcome": { "outcome": "cancelled" } } })).await;
                hub.update_msg(&p.panel, &p.msg_id, |m| {
                    if let Body::Permission { state, .. } = &mut m.body {
                        *state = PermState::Denied;
                    }
                });
            }
        }
    }
}

/// The answer to a permission card, in ACP's terms: the option of the kind the human picked.
pub fn permission_answer(options: &Value, decision: &str) -> (PermState, Value) {
    let (state, kinds): (PermState, &[&str]) = match decision {
        "deny" => (PermState::Denied, &["reject_once", "reject_always"]),
        "always" => (PermState::AlwaysAllowed, &["allow_always", "allow_once"]),
        _ => (PermState::Allowed, &["allow_once", "allow_always"]),
    };
    let opts = options.as_array().cloned().unwrap_or_default();
    let pick = kinds.iter().find_map(|k| opts.iter().find(|o| o["kind"] == *k)).and_then(|o| o["optionId"].as_str());
    let result = match pick {
        Some(id) => json!({ "outcome": { "outcome": "selected", "optionId": id } }),
        None => json!({ "outcome": { "outcome": "cancelled" } }),
    };
    (state, result)
}

impl Hub {
    /// A member running the ACP agent named `agent` (an entry of `~/.recursion/acp.json`;
    /// "builtin" when none is named).
    pub(super) async fn add_acp_agent(self: &Arc<Self>, panel: &str, alias: String, model: Option<String>, agent: Option<String>, mode: crate::workspace::PermMode) -> Result<(), String> {
        let agent = agent.filter(|a| !a.is_empty()).unwrap_or_else(|| "builtin".into());
        let server = self.accounts.get(&agent).is_some_and(|a| a.kind == crate::workspace::AgentKind::Acp && a.url.is_some());
        if !server && !agents().contains_key(&agent) {
            return Err(format!("No ACP agent named '{agent}' in {}", config_path().display()));
        }
        let alias = self.check_alias(panel, &alias, None)?;
        let member: Member = serde_json::from_value(json!({ "id": super::mid(), "kind": "acp", "alias": alias, "model": model.filter(|m| !m.is_empty()), "account": agent, "mode": mode })).map_err(|e| e.to_string())?;
        self.with_ws(panel, |ws| ws.members.push(member.clone()));
        self.rt(panel, |r| r.roster_version += 1);
        self.emit(json!({ "t": "ws_member", "panel": panel, "member": member }));
        self.system(panel, &member.id, crate::i18n::tr!("agent.joined", alias = alias), false);
        Ok(())
    }

    /// "Compact": Recursion's own agent sums up its earlier conversation (`_recursion/compact`, an
    /// ACP extension); another ACP agent says it can't. The answer comes back as `compact_done`.
    pub(super) async fn compact_acp(self: &Arc<Self>, panel: &str, member: &str) -> Result<(), String> {
        let key = (panel.to_string(), member.to_string());
        let rpc = self.procs.lock().unwrap().get(&key).and_then(|p| p.acp.clone()).ok_or("The agent is not running")?;
        let (hub, panel, member) = (self.clone(), panel.to_string(), member.to_string());
        tokio::spawn(async move {
            // Just started for this: its session may still be loading.
            let mut sid = None;
            for _ in 0..150 {
                sid = rpc.session_id.lock().unwrap().clone();
                if sid.is_some() && !rpc.loading.load(Ordering::Relaxed) {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            }
            let r = match sid {
                Some(sid) => rpc.call(&hub, &panel, &member, "_recursion/compact", json!({ "sessionId": sid }), 900).await,
                None => Err("ACP session not started yet".to_string()),
            };
            match r {
                Ok(v) => hub.compact_done(&panel, &member, Some((v["before"].as_u64().unwrap_or(0), v["after"].as_u64().unwrap_or(0))), None).await,
                Err(e) => hub.compact_done(&panel, &member, None, Some(e)).await,
            }
        });
        Ok(())
    }

    pub(super) async fn spawn_acp(self: &Arc<Self>, panel: &str, m: &Member, cwd: &str) -> Result<(), String> {
        let name = m.account.clone().unwrap_or_else(|| "builtin".into());
        // A local model server (an account): Recursion's own agent on it, with the key kept for it.
        let server = self.accounts.get(&name).filter(|a| a.kind == crate::workspace::AgentKind::Acp).and_then(|a| a.url.clone().map(|u| (a, u)));
        let (spec, mut vars) = match server {
            Some((a, url)) => {
                let mut vars = vec![("RECURSION_LLM_BASE".to_string(), url), ("RECURSION_LLM_KEY".to_string(), crate::servers::key_get(&a.id).unwrap_or_default())];
                if let Some(model) = m.model.clone().filter(|x| !x.is_empty()) {
                    vars.push(("RECURSION_LLM_MODEL".to_string(), model));
                }
                // What it may do without asking; a member whose role only reads gets no change or command tools.
                let mode = match m.mode {
                    crate::workspace::PermMode::Ask => "ask",
                    crate::workspace::PermMode::Edits => "edits",
                    crate::workspace::PermMode::Auto => "auto",
                };
                vars.push(("RECURSION_PERM_MODE".to_string(), mode.to_string()));
                if self.files_ro(panel, &m.id) {
                    vars.push(("RECURSION_READ_ONLY".to_string(), "1".to_string()));
                }
                (AgentSpec { name: Some(a.name), command: "recursion-agent".into(), args: vec![], env: HashMap::new() }, vars)
            }
            None => (agents().remove(&name).ok_or_else(|| format!("No ACP agent named '{name}' in {}", config_path().display()))?, vec![]),
        };
        for (k, v) in &spec.env {
            vars.push((k.clone(), env_value(v).await?));
        }
        let env = self.env().await;
        let dir = if std::path::Path::new(cwd).is_dir() { cwd.to_string() } else { dirs::home_dir().unwrap_or_default().to_string_lossy().to_string() };
        let mut cmd = Command::new(resolve_command(&spec.command));
        cmd.args(&spec.args).current_dir(&dir).env("PATH", &env.path);
        for (k, v) in &vars {
            cmd.env(k, v);
        }
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
        self.update_member(panel, &m.id, |m| m.status = MemberStatus::Starting);
        let label = spec.name.clone().unwrap_or_else(|| name.clone());
        let mut child = cmd.spawn().map_err(|e| format!("Could not start {label} ({}): {e}", spec.command))?;
        let stdin = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();
        let generation = self.generation.fetch_add(1, Ordering::Relaxed) + 1;
        let child = Arc::new(tokio::sync::Mutex::new(child));
        let rpc = Arc::new(Rpc::new());
        let enabled = self.member_mcp(panel, &m.id);
        self.procs.lock().unwrap().insert(
            (panel.to_string(), m.id.clone()),
            Proc { stdin: Arc::new(tokio::sync::Mutex::new(stdin)), child: child.clone(), generation, codex: None, acp: Some(rpc.clone()), mcp: enabled.clone(), spec: super::spec(m), skills: vec![], ro: self.files_ro(panel, &m.id) },
        );

        let err_buf = Arc::new(Mutex::new(String::new()));
        {
            let (err_buf, rpc) = (err_buf.clone(), rpc.clone());
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(l)) = lines.next_line().await {
                    if !l.trim().is_empty() {
                        *rpc.last_err.lock().unwrap() = l.trim().chars().take(300).collect();
                    }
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
            let label = label.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(stdout).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    if let Ok(v) = serde_json::from_str::<Value>(&line) {
                        reader.handle(v).await;
                    }
                }
                rpc.pending.lock().unwrap().clear();
                let status = child.lock().await.wait().await.ok();
                let current = hub.procs.lock().unwrap().get(&(panel_s.clone(), member_s.clone())).map(|p| p.generation);
                if current == Some(generation) {
                    hub.procs.lock().unwrap().remove(&(panel_s.clone(), member_s.clone()));
                    hub.todo_release_all(&panel_s, &member_s);
                    let busy = hub.with_ws(&panel_s, |ws| ws.members.iter().any(|m| m.id == member_s && m.status != MemberStatus::Idle));
                    if busy {
                        reader.close_open();
                        let err = err_buf.lock().unwrap().trim().to_string();
                        let code = status.and_then(|s| s.code()).map(|c| c.to_string()).unwrap_or_else(|| "?".into());
                        let detail = if err.is_empty() { String::new() } else { format!("\n\n```\n{}\n```", err.chars().take(1500).collect::<String>()) };
                        hub.system(&panel_s, &member_s, format!("{label} exited (code {code}).{detail}"), true);
                        hub.update_member(&panel_s, &member_s, |m| m.status = MemberStatus::Idle);
                        super::spawn_member_done(hub.clone(), panel_s.clone(), member_s.clone(), reader.cwd.clone());
                    }
                }
            });
        }

        let init = rpc
            .call(self, panel, &m.id, "initialize", json!({ "protocolVersion": 1, "clientCapabilities": { "fs": { "readTextFile": false, "writeTextFile": false }, "terminal": false }, "clientInfo": { "name": "recursion", "title": "Recursion", "version": env!("CARGO_PKG_VERSION") } }), 60)
            .await?;
        let can_load = init["agentCapabilities"]["loadSession"].as_bool().unwrap_or(false);
        // Recursion's own server and the ones the session turned on.
        let mut mcp = vec![json!({ "type": "http", "name": "recursion", "url": self.mcp_url(panel, &m.id), "headers": [] })];
        for (n, v) in self.mcps.claude_config(&enabled) {
            if let Some(url) = v["url"].as_str() {
                mcp.push(json!({ "type": "http", "name": n, "url": url, "headers": [] }));
            } else if let Some(c) = v["command"].as_str() {
                let env: Vec<Value> = v["env"].as_object().map(|o| o.iter().map(|(k, v)| json!({ "name": k, "value": v.as_str().unwrap_or("") })).collect()).unwrap_or_default();
                mcp.push(json!({ "name": n, "command": c, "args": v["args"].clone(), "env": env }));
            }
        }
        let mut session = None;
        if let (Some(sid), true) = (&m.cli_session_id, can_load) {
            rpc.loading.store(true, Ordering::Relaxed);
            let r = rpc.call(self, panel, &m.id, "session/load", json!({ "sessionId": sid, "cwd": dir, "mcpServers": mcp }), 120).await;
            rpc.loading.store(false, Ordering::Relaxed);
            if let Ok(r) = r {
                session = Some((sid.clone(), r));
            }
        }
        let (sid, result) = match session {
            Some(s) => s,
            None => {
                let r = rpc.call(self, panel, &m.id, "session/new", json!({ "cwd": dir, "mcpServers": mcp }), 120).await?;
                let sid = r["sessionId"].as_str().ok_or("the agent returned no session id")?.to_string();
                rpc.fresh.store(true, Ordering::Relaxed);
                (sid, r)
            }
        };
        let mut options = result["configOptions"].clone();
        if let Some(model) = &m.model {
            let opt = options.as_array().and_then(|a| a.iter().find(|o| o["category"] == "model" || o["id"] == "model")).and_then(|o| o["id"].as_str()).map(str::to_string);
            match opt {
                Some(config_id) => {
                    let r = rpc.call(self, panel, &m.id, "session/set_config_option", json!({ "sessionId": sid, "configId": config_id, "value": model }), 60).await?;
                    options = r["configOptions"].clone();
                }
                None => {
                    rpc.call(self, panel, &m.id, "session/set_model", json!({ "sessionId": sid, "modelId": model }), 60).await?;
                }
            }
        }
        let running = options.as_array().and_then(|a| a.iter().find(|o| o["category"] == "model" || o["id"] == "model")).and_then(|o| o["currentValue"].as_str()).map(str::to_string);
        let mut info = json!({ "agent": init["agentInfo"].clone(), "protocolVersion": init["protocolVersion"].clone(), "command": spec.command, "configOptions": options });
        info["mcp_servers"] = json!(enabled.iter().map(|n| json!({ "name": n })).collect::<Vec<_>>());
        self.rt(panel, |r| r.cli_info.insert(m.id.clone(), info));
        *rpc.session_id.lock().unwrap() = Some(sid.clone());
        self.update_member(panel, &m.id, |m| {
            m.cli_session_id = Some(sid);
            if running.is_some() {
                m.running_model = running;
            }
        });
        Ok(())
    }
}

struct Reader {
    hub: Arc<Hub>,
    panel: String,
    member: String,
    cwd: String,
    rpc: Arc<Rpc>,
    /// The text message being streamed now, if any.
    text_msg: Option<String>,
    /// ACP toolCallId → our message id.
    tools: HashMap<String, String>,
    turn_text: String,
    turn_text_ids: Vec<String>,
}

fn content_text(c: &Value) -> String {
    // tool_call content: [{type:"content", content:{type:"text",text}} | {type:"diff",path,oldText,newText}]
    let mut out = Vec::new();
    for item in c.as_array().cloned().unwrap_or_default() {
        match item["type"].as_str() {
            Some("content") => {
                if let Some(t) = item["content"]["text"].as_str() {
                    out.push(t.to_string());
                }
            }
            Some("diff") => out.push(format!("{} (edited)", item["path"].as_str().unwrap_or(""))),
            _ => {}
        }
    }
    out.join("\n")
}

impl Reader {
    fn new(hub: Arc<Hub>, panel: String, member: String, cwd: String, rpc: Arc<Rpc>) -> Self {
        Reader { hub, panel, member, cwd, rpc, text_msg: None, tools: HashMap::new(), turn_text: String::new(), turn_text_ids: Vec::new() }
    }

    fn end_text(&mut self) {
        if let Some(id) = self.text_msg.take() {
            self.hub.update_msg(&self.panel, &id, |m| m.streaming = false);
        }
    }

    /// The turn is over: nothing it opened stays "running".
    fn close_open(&mut self) {
        self.end_text();
        for (_, id) in self.tools.drain() {
            self.hub.update_msg(&self.panel, &id, |m| {
                m.streaming = false;
                if let Body::Tool { result, .. } = &mut m.body {
                    if result.is_none() {
                        *result = Some("(no result: the turn ended)".into());
                    }
                }
            });
        }
    }

    fn tool_name(u: &Value) -> String {
        let kind = u["kind"].as_str().unwrap_or("other");
        match kind {
            "read" => "Read",
            "edit" => "Edit",
            "delete" => "Delete",
            "move" => "Move",
            "search" => "Search",
            "execute" => "Shell",
            "fetch" => "Fetch",
            "think" => "Think",
            _ => "",
        }
        .to_string()
    }

    async fn handle(&mut self, v: Value) {
        let hub = self.hub.clone();
        let (panel, member) = (self.panel.clone(), self.member.clone());
        let method = v["method"].as_str().unwrap_or("").to_string();
        tracing::trace!(line = %v.to_string().chars().take(300).collect::<String>(), "acp");

        // An answer to one of our calls; the prompt's answer ends the turn.
        if method.is_empty() {
            let Some(id) = v["id"].as_u64() else { return };
            let is_prompt = *self.rpc.prompt_id.lock().unwrap() == Some(id);
            if is_prompt {
                *self.rpc.prompt_id.lock().unwrap() = None;
                self.turn_over(&v);
            } else {
                self.rpc.resolve(id, v);
            }
            return;
        }
        let params = &v["params"];

        // A request from the agent.
        if !v["id"].is_null() {
            let rpc_id = v["id"].clone();
            match method.as_str() {
                "session/request_permission" => {
                    let tc = &params["toolCall"];
                    let tool = {
                        let n = Self::tool_name(tc);
                        if n.is_empty() { "Tool".to_string() } else { n }
                    };
                    let summary = tc["title"].as_str().unwrap_or("").to_string();
                    let detail = if tc["rawInput"].is_null() { String::new() } else { serde_json::to_string_pretty(&tc["rawInput"]).unwrap_or_default().chars().take(8000).collect() };
                    let request_id = crate::model::new_id();
                    let waiting = if summary.is_empty() { tool.clone() } else { summary.clone() };
                    let msg_id = hub.push_msg(&panel, msg(&member, Body::Permission { request_id: request_id.clone(), tool, summary, detail, state: PermState::Pending }, false)).id;
                    hub.perms.lock().unwrap().insert(
                        request_id,
                        PendingPerm { panel: panel.clone(), member: member.clone(), msg_id, input: Value::Null, suggestions: Value::Null, codex_request: Some(rpc_id), acp_options: Some(params["options"].clone()) },
                    );
                    hub.update_member(&panel, &member, |m| {
                        m.status = MemberStatus::WaitingPermission;
                        m.waiting_for = Some(waiting);
                    });
                }
                _ => {
                    // fs/* and terminal/*: we said we don't offer them.
                    let _ = hub.write(&panel, &member, json!({ "jsonrpc": "2.0", "id": rpc_id, "error": { "code": -32601, "message": "not supported by Recursion" } })).await;
                }
            }
            return;
        }

        if method != "session/update" || self.rpc.loading.load(Ordering::Relaxed) {
            return;
        }
        let u = &params["update"];
        match u["sessionUpdate"].as_str().unwrap_or("") {
            // Its plan (the whole list each time): the chat's to-do card for it.
            "plan" => {
                let todos = u["entries"].as_array().map(|a| a.iter().map(|e| crate::workspace::TodoStep::new(e["content"].as_str().unwrap_or(""), e["status"].as_str().unwrap_or(""))).collect()).unwrap_or_default();
                hub.set_todo(&panel, &member, "", todos);
            }
            "agent_message_chunk" => {
                let delta = u["content"]["text"].as_str().unwrap_or("").to_string();
                if delta.is_empty() {
                    return;
                }
                self.turn_text.push_str(&delta);
                match self.text_msg.clone() {
                    Some(id) => {
                        hub.with_ws(&panel, |ws| {
                            if let Some(crate::workspace::Message { body: Body::Text { text }, .. }) = ws.message_mut(&id) {
                                text.push_str(&delta);
                            }
                        });
                        hub.emit(json!({ "t": "ws_delta", "panel": panel, "id": id, "text": delta }));
                    }
                    None => {
                        let m = hub.push_msg(&panel, msg(&member, Body::Text { text: delta.trim_start().to_string() }, true));
                        self.turn_text_ids.push(m.id.clone());
                        self.text_msg = Some(m.id);
                    }
                }
            }
            "tool_call" => {
                self.end_text();
                if !self.turn_text.is_empty() {
                    self.turn_text.push_str("\n\n");
                }
                let id = u["toolCallId"].as_str().unwrap_or("").to_string();
                let title = u["title"].as_str().unwrap_or("").to_string();
                let name = {
                    let n = Self::tool_name(u);
                    if n.is_empty() { display_tool_name(&title) } else { n }
                };
                let detail = if u["rawInput"].is_null() { String::new() } else { serde_json::to_string_pretty(&u["rawInput"]).unwrap_or_default().chars().take(4000).collect() };
                let m = hub.push_msg(&panel, msg(&member, Body::Tool { ended: None, tool_use_id: id.clone(), name, summary: title, detail, result: None, is_error: false, size: None, sub: None }, true));
                self.tools.insert(id, m.id);
                self.tool_update(u);
            }
            "tool_call_update" => self.tool_update(u),
            "usage_update" => {
                let used = u["used"].as_u64().or(u["usage"]["used"].as_u64());
                let size = u["size"].as_u64().or(u["usage"]["size"].as_u64());
                if let Some(used) = used {
                    hub.update_member(&panel, &member, |m| {
                        m.context_used = used;
                        if let Some(s) = size {
                            m.context_window = s;
                        }
                    });
                }
            }
            _ => {}
        }
    }

    fn tool_update(&mut self, u: &Value) {
        let id = u["toolCallId"].as_str().unwrap_or("");
        let Some(msg_id) = self.tools.get(id).cloned() else { return };
        let status = u["status"].as_str().unwrap_or("");
        let title = u["title"].as_str().map(str::to_string);
        let raw_in = (!u["rawInput"].is_null()).then(|| serde_json::to_string_pretty(&u["rawInput"]).unwrap_or_default());
        let done = matches!(status, "completed" | "failed");
        let text = {
            let t = content_text(&u["content"]);
            if t.is_empty() && !u["rawOutput"].is_null() {
                u["rawOutput"]["output"].as_str().map(str::to_string).unwrap_or_else(|| u["rawOutput"].to_string())
            } else {
                t
            }
        };
        self.hub.update_msg(&self.panel, &msg_id, |m| {
            if let Body::Tool { result, is_error, summary, detail, .. } = &mut m.body {
                if let Some(t) = title.filter(|t| !t.is_empty()) {
                    *summary = t;
                }
                if let Some(r) = raw_in.filter(|_| detail.is_empty()) {
                    *detail = r.chars().take(4000).collect();
                }
                if done {
                    *result = Some(if text.is_empty() { status.to_string() } else { text.chars().take(4000).collect() });
                    *is_error = status == "failed";
                }
            }
            if done {
                m.streaming = false;
            }
        });
        if done {
            self.tools.remove(id);
        }
    }

    fn turn_over(&mut self, v: &Value) {
        let hub = self.hub.clone();
        let (panel, member) = (self.panel.clone(), self.member.clone());
        self.close_open();
        let r = &v["result"];
        let usage = &r["usage"];
        let n = |k: &str| usage[k].as_u64().unwrap_or(0);
        let tu = TurnUsage { input: n("inputTokens") + n("cachedReadTokens"), cached: n("cachedReadTokens"), output: n("outputTokens"), ..Default::default() };
        hub.finish_turn(&panel, &member, (tu.input + tu.output > 0).then_some(tu));
        if let Some(err) = v.get("error") {
            hub.system(&panel, &member, format!("The agent's turn failed: {}", err["message"].as_str().unwrap_or(&err.to_string())), true);
        } else if r["stopReason"] == "refusal" {
            hub.system(&panel, &member, "The agent refused to continue.".to_string(), true);
        }
        hub.update_member(&panel, &member, |m| m.status = MemberStatus::Idle);
        let text = std::mem::take(&mut self.turn_text);
        let ids = std::mem::take(&mut self.turn_text_ids);
        let cwd = self.cwd.clone();
        tokio::spawn(async move { hub.turn_ended(panel, member, text, ids, cwd).await });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_option_of_the_kind_asked() {
        let opts = json!([{ "optionId": "a", "kind": "allow_once" }, { "optionId": "aa", "kind": "allow_always" }, { "optionId": "r", "kind": "reject_once" }]);
        assert_eq!(permission_answer(&opts, "deny").1["outcome"]["optionId"], "r");
        assert_eq!(permission_answer(&opts, "allow").1["outcome"]["optionId"], "a");
        assert_eq!(permission_answer(&opts, "always").1["outcome"]["optionId"], "aa");
        assert_eq!(permission_answer(&json!([]), "allow").1["outcome"]["outcome"], "cancelled");
    }

    #[test]
    fn tool_content_reads_as_text() {
        let c = json!([{ "type": "content", "content": { "type": "text", "text": "hello" } }, { "type": "diff", "path": "a.rs", "oldText": "x", "newText": "y" }]);
        assert_eq!(content_text(&c), "hello\na.rs (edited)");
    }
}
