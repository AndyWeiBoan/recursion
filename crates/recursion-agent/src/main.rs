//! Recursion's built-in agent, served over the Agent Client Protocol on stdin/stdout.
//!
//! A coding agent on rig-agent: it talks to any OpenAI-compatible endpoint (Ollama, oMLX, vLLM,
//! LM Studio…), works in the session's folder with rig's own tools (`rig-tools`: read, list,
//! search, write, edit, delete, shell), fetches web pages, and calls the tools of the MCP servers
//! (streamable HTTP) the client hands it, such as Recursion's own. Changes and commands ask the
//! person first as the permission mode says (ACP `session/request_permission`).
//!
//! Environment: `RECURSION_LLM_BASE` (e.g. `http://host:11434/v1`), `RECURSION_LLM_KEY`
//! (optional), `RECURSION_LLM_MODEL` (the default model), `RECURSION_PERM_MODE` (`ask`, `edits`,
//! `auto`), `RECURSION_READ_ONLY=1` (only read). Conversations are kept in
//! `~/.recursion/agent-sessions/<id>.json`, so `session/load` picks one up again.

mod history;
mod tools;
mod web;

use futures::StreamExt;
use rig_agent::agent::{AgentBuilder, MultiTurnStreamItem};
use rig_core::message::Message;
use rig_core::providers::openai::OpenAIConfig;
use rig_core::streaming::{Item, StreamEvent};
use rig_core::tool::DynamicTool;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;
use std::collections::HashSet;
use tools::{Asker, Client, Mode};

const PREAMBLE: &str = "You are a coding assistant working in a repository, in a group chat with a person and other agents. \
Use the tools to look before answering; paths are relative to the repository root. Only claim abilities your tools give you. \
Reply in the language the person wrote in; for Chinese, always use Traditional Chinese (繁體中文), never Simplified characters. \
Facts from the web or files: state only what the text you actually fetched or read says. If you saw only a headline or a list, \
say so, and do not add numbers, quotes or details it does not contain; fetch the article itself when the person needs them. \
Give the source URL for each item you report from the web. Be concise.";
const READ_ONLY: &str = "This folder is shared read-only: you can read, list, search and fetch web pages, but not change files or run commands.";

#[derive(Clone)]
struct Out(mpsc::UnboundedSender<Value>);
impl Out {
    fn send(&self, v: Value) {
        let _ = self.0.send(v);
    }
    fn result(&self, id: &Value, result: Value) {
        self.send(json!({ "jsonrpc": "2.0", "id": id, "result": result }));
    }
    fn error(&self, id: &Value, code: i64, message: impl Into<String>) {
        self.send(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message.into() } }));
    }
    fn update(&self, sid: &str, update: Value) {
        self.send(json!({ "jsonrpc": "2.0", "method": "session/update", "params": { "sessionId": sid, "update": update } }));
    }
}

struct Session {
    cwd: PathBuf,
    model: String,
    history: Vec<Message>,
    mcp_tools: Vec<rig_rmcp::McpTool>,
    /// Tools the person said "always allow" for, this session.
    always: Arc<Mutex<HashSet<String>>>,
    /// Keeps the MCP servers connected while the session lives.
    _mcp: Vec<rig_rmcp::McpConnection>,
    /// The prompt in flight: its task, and the request id to answer when it is cancelled.
    running: Option<(tokio::task::JoinHandle<()>, Value)>,
}

struct State {
    base: String,
    key: String,
    default_model: String,
    models: Vec<String>,
    sessions: HashMap<String, Session>,
    client: Client,
    mode: Mode,
}

type Shared = Arc<Mutex<State>>;

fn sessions_dir() -> PathBuf {
    std::env::var_os("RECURSION_HOME").map(PathBuf::from).unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join(".recursion")).join("agent-sessions")
}

fn save_history(sid: &str, model: &str, history: &[Message]) {
    let dir = sessions_dir();
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(dir.join(format!("{sid}.json")), serde_json::to_vec(&json!({ "model": model, "history": history })).unwrap_or_default());
}

fn load_history(sid: &str) -> Option<(Option<String>, Vec<Message>)> {
    if !sid.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return None;
    }
    let v: Value = serde_json::from_slice(&std::fs::read(sessions_dir().join(format!("{sid}.json"))).ok()?).ok()?;
    let history = serde_json::from_value(v["history"].clone()).ok()?;
    Some((v["model"].as_str().map(str::to_string), history))
}

fn config_options(s: &State, current: &str) -> Value {
    let mut models = s.models.clone();
    if !models.iter().any(|m| m == current) {
        models.insert(0, current.to_string());
    }
    json!([{ "id": "model", "name": "Model", "category": "model", "type": "select", "currentValue": current,
             "options": models.iter().map(|m| json!({ "value": m, "name": m })).collect::<Vec<_>>() }])
}

async fn list_models(base: &str, key: &str) -> Vec<String> {
    let client = reqwest::Client::new();
    let mut req = client.get(format!("{}/models", base.trim_end_matches('/'))).timeout(std::time::Duration::from_secs(10));
    if !key.is_empty() {
        req = req.bearer_auth(key);
    }
    let Ok(resp) = req.send().await else { return vec![] };
    let v: Value = resp.json().await.unwrap_or_default();
    v["data"].as_array().map(|a| a.iter().filter_map(|m| m["id"].as_str().map(str::to_string)).collect()).unwrap_or_default()
}

/// Connects the streamable-HTTP MCP servers of `session/new`; stdio ones are skipped (the
/// built-in agent declares `mcpCapabilities.http` only).
async fn connect_mcp(servers: &Value) -> (Vec<rig_rmcp::McpConnection>, Vec<rig_rmcp::McpTool>, Vec<String>) {
    use rmcp::ServiceExt;
    let (mut conns, mut tools, mut errors) = (vec![], vec![], vec![]);
    for s in servers.as_array().cloned().unwrap_or_default() {
        let Some(url) = s["url"].as_str() else { continue };
        let name = s["name"].as_str().unwrap_or("mcp").to_string();
        let transport = rmcp::transport::StreamableHttpClientTransport::from_uri(url.to_string());
        match rig_rmcp::client_config("recursion-agent", env!("CARGO_PKG_VERSION")).serve(transport).await {
            Ok(service) => {
                let conn = rig_rmcp::McpConnection::new(service);
                match conn.tools().await {
                    Ok(t) => tools.extend(t),
                    Err(e) => errors.push(format!("{name}: {e}")),
                }
                conns.push(conn);
            }
            Err(e) => errors.push(format!("{name}: {e}")),
        }
    }
    (conns, tools, errors)
}

async fn new_session(state: &Shared, out: &Out, id: Value, params: Value, load: bool) {
    let cwd = PathBuf::from(params["cwd"].as_str().unwrap_or("."));
    let Ok(cwd) = cwd.canonicalize() else {
        return out.error(&id, -32602, "cwd does not exist");
    };
    let (conns, mcp_tools, errors) = connect_mcp(&params["mcpServers"]).await;
    for e in &errors {
        eprintln!("recursion-agent: MCP server not connected: {e}");
    }
    let (sid, model, history) = if load {
        let sid = params["sessionId"].as_str().unwrap_or("").to_string();
        match load_history(&sid) {
            Some((model, history)) => (sid, model, history),
            None => return out.error(&id, -32002, "no such session"),
        }
    } else {
        (uuid::Uuid::new_v4().to_string(), None, vec![])
    };
    let mut s = state.lock().unwrap();
    let model = model.unwrap_or_else(|| s.default_model.clone());
    let options = config_options(&s, &model);
    s.sessions.insert(sid.clone(), Session { cwd, model, history, mcp_tools, always: Default::default(), _mcp: conns, running: None });
    if load {
        out.result(&id, json!({ "configOptions": options }));
    } else {
        out.result(&id, json!({ "sessionId": sid, "configOptions": options }));
    }
}

/// Past these sizes (about, in tokens) a conversation is trimmed, then compacted, before a turn.
/// Trimming changes the start of what the server has cached, so it waits until it pays.
const TRIM_AT: u64 = 16_000;
fn compact_at() -> u64 {
    std::env::var("RECURSION_COMPACT_AT").ok().and_then(|v| v.parse().ok()).unwrap_or(32_000)
}

/// The history made small enough for the next turn: old tool output cut, then, if still too big,
/// the older turns summed up. A failed summary leaves it as it was.
async fn shrink(out: &Out, sid: &str, llm: &web::Llm, mut history: Vec<Message>) -> Vec<Message> {
    if history::tokens(&history) <= TRIM_AT {
        return history;
    }
    history::trim(&mut history, history::KEEP_TURNS);
    if history::tokens(&history) <= compact_at() {
        return history;
    }
    out.update(sid, json!({ "sessionUpdate": "agent_thought_chunk", "content": { "type": "text", "text": "Compacting the earlier conversation…\n" } }));
    match history::compact(llm, &history, history::KEEP_TURNS).await {
        Ok(Some(h)) => h,
        Ok(None) => history,
        Err(e) => {
            eprintln!("recursion-agent: compacting failed: {e}");
            history
        }
    }
}

/// `_recursion/compact`: the client's "compact" button. Answers the size before and after.
async fn compact_now(state: Shared, out: Out, id: Value, params: Value) {
    let sid = params["sessionId"].as_str().unwrap_or("").to_string();
    let (llm, history) = {
        let s = state.lock().unwrap();
        let Some(sess) = s.sessions.get(&sid) else { return out.error(&id, -32002, "no such session") };
        if sess.running.is_some() {
            return out.error(&id, -32000, "a prompt is running");
        }
        (web::Llm { base: s.base.clone(), key: s.key.clone(), model: sess.model.clone() }, sess.history.clone())
    };
    let before = history::tokens(&history);
    let mut h = history;
    history::trim(&mut h, history::KEEP_TURNS);
    let h = match history::compact(&llm, &h, history::KEEP_TURNS).await {
        Ok(Some(c)) => c,
        Ok(None) => h,
        Err(e) => return out.error(&id, -32603, e),
    };
    let after = history::tokens(&h);
    if let Some(sess) = state.lock().unwrap().sessions.get_mut(&sid) {
        sess.history = h;
        save_history(&sid, &sess.model, &sess.history);
    }
    out.update(&sid, json!({ "sessionUpdate": "usage_update", "used": after }));
    out.result(&id, json!({ "before": before, "after": after }));
}

async fn prompt(state: Shared, out: Out, id: Value, params: Value) {
    let sid = params["sessionId"].as_str().unwrap_or("").to_string();
    let text: String = params["prompt"].as_array().map(|a| a.iter().filter_map(|b| b["text"].as_str()).collect::<Vec<_>>().join("\n")).unwrap_or_default();
    let (base, key, model, cwd, history, mcp_tools, ask) = {
        let s = state.lock().unwrap();
        let Some(sess) = s.sessions.get(&sid) else {
            return out.error(&id, -32002, "no such session");
        };
        if sess.running.is_some() {
            return out.error(&id, -32000, "a prompt is already running");
        }
        let ask = Asker { client: s.client.clone(), sid: sid.clone(), mode: s.mode, always: sess.always.clone() };
        (s.base.clone(), s.key.clone(), sess.model.clone(), sess.cwd.clone(), sess.history.clone(), sess.mcp_tools.clone(), ask)
    };
    let (st, o, i, sid2) = (state.clone(), out.clone(), id.clone(), sid.clone());
    let task = tokio::spawn(async move {
        let llm = web::Llm { base: base.clone(), key: key.clone(), model: model.clone() };
        let history = shrink(&o, &sid2, &llm, history).await;
        let reply = run_turn(&o, &sid2, &base, &key, &model, cwd, history.clone(), mcp_tools, ask, text).await;
        let mut s = st.lock().unwrap();
        let sess = s.sessions.get_mut(&sid2);
        match reply {
            Ok((messages, usage)) => {
                if let Some(sess) = sess {
                    sess.history = history;
                    sess.history.extend(messages);
                    sess.running = None;
                    save_history(&sid2, &sess.model, &sess.history);
                    // How much the conversation takes now, for the client's context meter.
                    o.update(&sid2, json!({ "sessionUpdate": "usage_update", "used": history::tokens(&sess.history) }));
                }
                o.result(&i, json!({ "stopReason": "end_turn", "usage": usage }));
            }
            Err(e) => {
                if let Some(sess) = sess {
                    sess.running = None;
                }
                o.error(&i, -32603, e);
            }
        }
    });
    if let Some(sess) = state.lock().unwrap().sessions.get_mut(&sid) {
        sess.running = Some((task, id));
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_turn(out: &Out, sid: &str, base: &str, key: &str, model: &str, cwd: PathBuf, history: Vec<Message>, mcp_tools: Vec<rig_rmcp::McpTool>, ask: Asker, text: String) -> Result<(Vec<Message>, Value), String> {
    let client = OpenAIConfig::new(if key.is_empty() { "none".to_string() } else { key.to_string() }).with_base_url(base.to_string()).client();
    let ro = if ask.mode == Mode::ReadOnly { READ_ONLY } else { "" };
    let builder = AgentBuilder::new(client.chat(model.to_string())).preamble(format!("{PREAMBLE} {ro}\nThe repository is at {}.", cwd.display())).default_max_turns(40);
    let llm = web::Llm { base: base.to_string(), key: key.to_string(), model: model.to_string() };
    let mut builder = tools::add_tools(builder, &cwd, &ask, &llm);
    for t in mcp_tools {
        if let Ok(d) = DynamicTool::try_from(t) {
            builder = builder.dynamic_tool(d);
        }
    }
    let agent = builder.build();
    let mut stream = agent.prompt(text).history(history).stream();
    let mut names: HashMap<String, String> = HashMap::new();
    while let Some(item) = stream.next().await {
        match item.map_err(|e| e.to_string())? {
            MultiTurnStreamItem::StreamAssistantItem(Item::Event(StreamEvent::Text { text, .. })) => {
                out.update(sid, json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": text } }));
            }
            MultiTurnStreamItem::StreamAssistantItem(Item::Event(StreamEvent::Reasoning { text, .. })) => {
                out.update(sid, json!({ "sessionUpdate": "agent_thought_chunk", "content": { "type": "text", "text": text } }));
            }
            MultiTurnStreamItem::ToolExecutionStarted { tool_call } => {
                let name = tool_call.function.name.to_string();
                let args = Value::Object(tool_call.function.arguments.clone());
                let title = tools::title_of(&name, &args);
                let call_id = tool_call.id.to_string();
                names.insert(call_id.clone(), name.clone());
                out.update(sid, json!({ "sessionUpdate": "tool_call", "toolCallId": call_id, "title": title, "kind": tools::kind_of(&name), "status": "in_progress", "rawInput": args }));
            }
            MultiTurnStreamItem::ToolResult { tool_result } => {
                let call_id = tool_result.call.to_string();
                let body: String = tool_result
                    .content
                    .iter()
                    .map(|c| match serde_json::to_value(c) {
                        Ok(v) => v["text"].as_str().map(str::to_string).unwrap_or_else(|| v.to_string()),
                        Err(_) => String::new(),
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                let failed = tool_result.is_error || body.starts_with("ERROR:");
                out.update(sid, json!({ "sessionUpdate": "tool_call_update", "toolCallId": call_id, "status": if failed { "failed" } else { "completed" },
                                        "content": [{ "type": "content", "content": { "type": "text", "text": body.chars().take(2000).collect::<String>() } }] }));
            }
            MultiTurnStreamItem::FinalResponse(r) => {
                let u = r.usage();
                // What the server read again from its cache is not new input (OpenAI counts it in prompt_tokens).
                let cached = u.cached_input_tokens.unwrap_or(0);
                let usage = json!({ "inputTokens": u.input_tokens.unwrap_or(0).saturating_sub(cached), "cachedReadTokens": cached, "outputTokens": u.output_tokens.unwrap_or(0), "totalTokens": u.total_tokens.unwrap_or(0) });
                let mut messages = vec![];
                messages.extend(r.messages().iter().cloned());
                return Ok((messages, usage));
            }
            _ => {}
        }
    }
    Err("the model stream ended without a final answer".into())
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let base = std::env::var("RECURSION_LLM_BASE").unwrap_or_else(|_| "http://127.0.0.1:11434/v1".into());
    let key = std::env::var("RECURSION_LLM_KEY").unwrap_or_default();
    let models = list_models(&base, &key).await;
    let default_model = std::env::var("RECURSION_LLM_MODEL").ok().filter(|m| !m.is_empty()).or_else(|| models.first().cloned()).unwrap_or_else(|| "default".into());
    let (tx, mut rx) = mpsc::unbounded_channel::<Value>();
    let client = Client::new(tx.clone());
    let state: Shared = Arc::new(Mutex::new(State { base, key, default_model, models, sessions: HashMap::new(), client: client.clone(), mode: Mode::from_env() }));
    let out = Out(tx);
    let writer = tokio::spawn(async move {
        let mut stdout = tokio::io::stdout();
        while let Some(v) = rx.recv().await {
            let mut line = v.to_string();
            line.push('\n');
            if stdout.write_all(line.as_bytes()).await.is_err() {
                break;
            }
            let _ = stdout.flush().await;
        }
    });

    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
        let method = msg["method"].as_str().unwrap_or("").to_string();
        let id = msg["id"].clone();
        let params = msg["params"].clone();
        if method.is_empty() {
            // The answer to one of our requests (a permission asked).
            client.answered(&id, msg);
            continue;
        }
        match method.as_str() {
            "initialize" => out.result(&id, json!({
                "protocolVersion": 1,
                "agentCapabilities": { "loadSession": true, "mcpCapabilities": { "http": true, "sse": false }, "promptCapabilities": { "image": false, "audio": false, "embeddedContext": false } },
                "agentInfo": { "name": "recursion-agent", "title": "Recursion built-in agent", "version": env!("CARGO_PKG_VERSION") },
                "authMethods": []
            })),
            "session/new" => new_session(&state, &out, id, params, false).await,
            "session/load" => new_session(&state, &out, id, params, true).await,
            "session/set_config_option" => {
                let sid = params["sessionId"].as_str().unwrap_or("");
                let mut s = state.lock().unwrap();
                let value = params["value"].as_str().unwrap_or("").to_string();
                match (params["configId"].as_str(), s.sessions.contains_key(sid)) {
                    (Some("model"), true) if !value.is_empty() => {
                        s.sessions.get_mut(sid).unwrap().model = value.clone();
                        let opts = config_options(&s, &value);
                        out.result(&id, json!({ "configOptions": opts }));
                    }
                    _ => out.error(&id, -32602, "unknown session or option"),
                }
            }
            "session/prompt" => prompt(state.clone(), out.clone(), id, params).await,
            "_recursion/compact" => {
                let (st, o) = (state.clone(), out.clone());
                tokio::spawn(compact_now(st, o, id, params));
            }
            "session/cancel" => {
                // The prompt's request is answered "cancelled", as the protocol asks.
                let sid = params["sessionId"].as_str().unwrap_or("").to_string();
                let task = state.lock().unwrap().sessions.get_mut(&sid).and_then(|s| s.running.take());
                if let Some((t, prompt_id)) = task {
                    t.abort();
                    let _ = t.await;
                    out.result(&prompt_id, json!({ "stopReason": "cancelled" }));
                }
            }
            _ if !id.is_null() => out.error(&id, -32601, format!("method not found: {method}")),
            _ => {}
        }
    }
    drop(out);
    let _ = writer.await;
    Ok(())
}
