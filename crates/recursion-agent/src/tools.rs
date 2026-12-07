//! The agent's tools. The file and shell tools are rig's own (`rig-tools`, MIT, by the rig
//! authors: https://github.com/0xPlaygrounds/rig), confined to the session's folder; what is ours
//! is [`Gate`], which asks the person (ACP `session/request_permission`) before a call the
//! member's permission mode does not let through. `web_fetch` is in `web.rs`.

use rig_core::tool::{Tool, ToolContext, ToolExecutionError, Touches};
use rig_tools::process::Launcher;
use rig_tools::workspace::Root;
use rig_tools::{Delete, Edit, List, Read, Search, Shell, Write};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::{mpsc, oneshot};

/// What a member may do without asking, as the client set it (`RECURSION_PERM_MODE`), or only
/// read (`RECURSION_READ_ONLY`: a folder the person shared read-only).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    ReadOnly,
    /// Ask before every change and command.
    Ask,
    /// Change files in the folder freely; ask before a command.
    Edits,
    /// Ask nothing.
    Auto,
}

impl Mode {
    pub fn from_env() -> Mode {
        if std::env::var("RECURSION_READ_ONLY").is_ok_and(|v| v == "1") {
            return Mode::ReadOnly;
        }
        match std::env::var("RECURSION_PERM_MODE").as_deref() {
            Ok("ask") => Mode::Ask,
            Ok("auto") => Mode::Auto,
            _ => Mode::Edits,
        }
    }
    fn asks(self, tool: &str) -> bool {
        match self {
            Mode::Auto | Mode::ReadOnly => false,
            Mode::Edits => tool == "shell",
            Mode::Ask => matches!(tool, "shell" | "write" | "edit" | "delete" | "web_fetch"),
        }
    }
}

/// Requests from the agent to the client, and their answers by id.
#[derive(Clone)]
pub struct Client {
    pub tx: mpsc::UnboundedSender<Value>,
    pub pending: Arc<Mutex<HashMap<u64, oneshot::Sender<Value>>>>,
    next: Arc<AtomicU64>,
}

impl Client {
    pub fn new(tx: mpsc::UnboundedSender<Value>) -> Self {
        Client { tx, pending: Default::default(), next: Arc::new(AtomicU64::new(1)) }
    }
    /// An answer to one of our requests.
    pub fn answered(&self, id: &Value, msg: Value) {
        if let Some(tx) = id.as_u64().and_then(|i| self.pending.lock().unwrap().remove(&i)) {
            let _ = tx.send(msg);
        }
    }
    async fn request(&self, method: &str, params: Value) -> Option<Value> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, tx);
        let _ = self.tx.send(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        rx.await.ok()
    }
}

/// Asks the person about one session's calls; "always" lets that tool through for the session.
#[derive(Clone)]
pub struct Asker {
    pub client: Client,
    pub sid: String,
    pub mode: Mode,
    pub always: Arc<Mutex<HashSet<String>>>,
}

impl Asker {
    async fn allow(&self, tool: &str, args: &Value) -> bool {
        if !self.mode.asks(tool) || self.always.lock().unwrap().contains(tool) {
            return true;
        }
        let call = json!({ "toolCallId": uuid::Uuid::new_v4().to_string(), "title": title_of(tool, args), "kind": kind_of(tool), "status": "pending", "rawInput": args });
        let options = json!([
            { "optionId": "allow", "name": "Allow", "kind": "allow_once" },
            { "optionId": "always", "name": "Always allow", "kind": "allow_always" },
            { "optionId": "reject", "name": "Reject", "kind": "reject_once" },
        ]);
        let Some(msg) = self.client.request("session/request_permission", json!({ "sessionId": self.sid, "toolCall": call, "options": options })).await else { return false };
        let o = &msg["result"]["outcome"];
        match (o["outcome"].as_str(), o["optionId"].as_str()) {
            (Some("selected"), Some("allow")) => true,
            (Some("selected"), Some("always")) => {
                self.always.lock().unwrap().insert(tool.to_string());
                true
            }
            _ => false,
        }
    }
}

/// A tool that asks first, when the mode says so.
pub struct Gate<T> {
    inner: T,
    ask: Asker,
}

impl<T: Tool> Tool for Gate<T> {
    const NAME: &'static str = T::NAME;
    type Args = Value;
    type Output = T::Output;
    type Error = ToolExecutionError;
    fn description(&self) -> String {
        self.inner.description()
    }
    fn parameters(&self) -> Value {
        self.inner.parameters()
    }
    fn annotations(&self) -> rig_core::completion::ToolAnnotations {
        self.inner.annotations()
    }
    fn footprint(&self, args: &Value) -> Touches {
        match serde_json::from_value::<T::Args>(args.clone()) {
            Ok(a) => self.inner.footprint(&a),
            Err(_) => Touches::from_annotations(&self.inner.annotations()),
        }
    }
    async fn call(&self, ctx: &mut ToolContext, args: Value) -> Result<T::Output, ToolExecutionError> {
        let parsed: T::Args = serde_json::from_value(args.clone()).map_err(|e| ToolExecutionError::invalid_args(format!("bad arguments: {e}")))?;
        if !self.ask.allow(T::NAME, &args).await {
            return Err(ToolExecutionError::refused("The person did not allow this. Do not try it another way; ask them what they want instead."));
        }
        self.inner.call(ctx, parsed).await.map_err(|e| self.inner.map_error(e))
    }
}

/// The tools for a turn in `cwd`: rig's file tools confined to it, its shell starting there
/// (never handed our model key), and the web; changes and commands only when the mode allows.
pub fn add_tools(b: rig_agent::agent::AgentBuilder, cwd: &Path, ask: &Asker, llm: &crate::web::Llm) -> rig_agent::agent::AgentBuilder {
    let root = Root { base: Some(cwd.to_path_buf()), confine: true, ..Root::default() };
    let seen = rig_tools::Seen::default();
    let mut b = b
        .tool(Read { root: root.clone(), seen: seen.clone() })
        .tool(List { root: root.clone() })
        .tool(Search { root: root.clone() })
        .tool(Gate { inner: crate::web::WebFetch(llm.clone()), ask: ask.clone() });
    if ask.mode != Mode::ReadOnly {
        let launcher = Launcher { cwd: Some(cwd.to_path_buf()), unset_env: vec!["RECURSION_LLM_KEY".into()], ..Launcher::default() };
        b = b
            .tool(Gate { inner: Write { root: root.clone(), seen: seen.clone() }, ask: ask.clone() })
            .tool(Gate { inner: Edit { root: root.clone(), seen }, ask: ask.clone() })
            .tool(Gate { inner: Delete { root }, ask: ask.clone() })
            .tool(Gate { inner: Shell { launcher, confine: true, ..Shell::default() }, ask: ask.clone() });
    }
    b
}

/// ACP's tool kind, for the client's icons and permission cards.
pub fn kind_of(name: &str) -> &'static str {
    match name {
        "read" | "list" => "read",
        "search" => "search",
        "write" | "edit" => "edit",
        "delete" => "delete",
        "shell" => "execute",
        "web_fetch" => "fetch",
        _ => "other",
    }
}

/// One line for a call: the tool and what it acts on.
pub fn title_of(name: &str, args: &Value) -> String {
    let on = ["command", "path", "pattern", "url"].iter().find_map(|k| args[*k].as_str());
    match on {
        Some(x) => format!("{name} {}", x.chars().take(160).collect::<String>()),
        None => name.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_ask_about_what_they_should() {
        assert!(!Mode::Auto.asks("shell"));
        assert!(Mode::Edits.asks("shell") && !Mode::Edits.asks("edit") && !Mode::Edits.asks("web_fetch"));
        assert!(Mode::Ask.asks("edit") && Mode::Ask.asks("shell") && Mode::Ask.asks("web_fetch") && !Mode::Ask.asks("read"));
    }

    #[tokio::test]
    async fn the_file_tools_stay_inside_the_folder() {
        let base = std::env::temp_dir().join(format!("ra-confine-{}", std::process::id()));
        let (proj, out) = (base.join("proj"), base.join("outside"));
        std::fs::create_dir_all(proj.join("src")).unwrap();
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(proj.join("src/main.py"), "print(1)").unwrap();
        std::fs::write(out.join("secret.txt"), "s3cret").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(out.join("secret.txt"), proj.join("link")).unwrap();
        let root = Root { base: Some(proj.clone()), confine: true, ..Root::default() };
        let read = Read { root: root.clone(), seen: Default::default() };
        let mut ctx = ToolContext::default();
        assert!(read.call(&mut ctx, rig_tools::ReadArgs::new("src/main.py")).await.is_ok());
        let outside = out.join("secret.txt").display().to_string();
        for bad in ["../outside/secret.txt", outside.as_str(), "link"] {
            assert!(read.call(&mut ctx, rig_tools::ReadArgs::new(bad)).await.is_err(), "{bad} was not refused");
        }
        let write = Write { root, seen: Default::default() };
        assert!(write.call(&mut ctx, rig_tools::WriteArgs::new("../outside/new.txt", "x")).await.is_err());
        assert!(!out.join("new.txt").exists());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_call_is_titled_by_what_it_acts_on() {
        assert_eq!(title_of("shell", &json!({ "command": "cargo test" })), "shell cargo test");
        assert_eq!(title_of("edit", &json!({ "path": "src/a.rs", "edits": [] })), "edit src/a.rs");
        assert_eq!(kind_of("shell"), "execute");
    }
}
