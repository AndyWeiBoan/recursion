//! What holds back an agent's next tool call: a file for each agent, read by a hook its CLI runs
//! before every tool (`recursiond gate`; Claude Code's and Codex's PreToolUse). With no file, or
//! anything amiss, the call goes on. Subagents' calls always do: they have no list to keep.

use serde_json::{json, Value};
use std::io::Read;
use std::path::PathBuf;

/// Tells the hook which file is its agent's.
pub const ENV: &str = "RECURSION_GATE";

pub fn file(panel: &str, member: &str) -> PathBuf {
    // Tests have the computer's own agents beside them.
    let home = if cfg!(test) { std::env::temp_dir().join(format!("recursion-gate-{}", std::process::id())) } else { crate::home() };
    home.join("gate").join(format!("{panel}-{member}.json"))
}

/// Tools are held back from `after` (ms since epoch) on, and told `why`.
pub fn shut(panel: &str, member: &str, after: u64, why: &str) {
    write(&file(panel, member), &json!({ "after": after, "why": why }));
}

/// The human's word (`shut` from 0 on) that the agent hasn't been told yet.
pub fn untold(panel: &str, member: &str) -> bool {
    let gate = std::fs::read(file(panel, member)).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).unwrap_or_default();
    gate["after"] == 0 && gate["told"] != true
}

fn write(file: &std::path::Path, gate: &Value) {
    let _ = file.parent().map(std::fs::create_dir_all);
    let tmp = file.with_extension("tmp");
    // Whole or not at all: a hook may be reading it.
    if std::fs::write(&tmp, gate.to_string()).is_ok() {
        let _ = std::fs::rename(&tmp, file);
    }
}

pub fn open(panel: &str, member: &str) {
    let _ = std::fs::remove_file(file(panel, member));
}

/// The hook's command, as a shell runs it.
pub fn command() -> Option<String> {
    let exe = std::env::current_exe().ok()?.to_string_lossy().to_string();
    // Replaced by an update while it runs: the new one is where it was.
    let exe = exe.trim_end_matches(" (deleted)");
    Some(format!("'{}' gate", exe.replace('\'', "'\\''")))
}

/// What the hook answers to a call (`asked`: what the CLI says of it), if it is held back.
fn answer(asked: &Value, gate: &Value, now: u64) -> Option<Value> {
    let name = asked["tool_name"].as_str()?;
    let let_by = asked["agent_id"].is_string() || name.ends_with("todo_update") || ["update_plan", "TodoWrite", "ToolSearch"].contains(&name);
    if let_by || now < gate["after"].as_u64()? {
        return None;
    }
    Some(json!({ "hookSpecificOutput": { "hookEventName": "PreToolUse", "permissionDecision": "deny", "permissionDecisionReason": gate["why"].as_str()? } }))
}

/// `recursiond gate`.
pub fn run() {
    let Some(file) = std::env::var_os(ENV).map(PathBuf::from) else { return };
    let Some(mut gate) = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()) else { return };
    let mut asked = String::new();
    let _ = std::io::stdin().read_to_string(&mut asked);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    if let Some(a) = serde_json::from_str(&asked).ok().and_then(|q| answer(&q, &gate, now)) {
        println!("{a}");
        if gate["after"] == 0 {
            gate["told"] = true.into();
            write(&file, &gate);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_agents_own_late_calls_are_held_back() {
        let gate = json!({ "after": 1_000, "why": "update it" });
        let held = |q: Value, now| answer(&q, &gate, now).is_some();
        assert!(!held(json!({ "tool_name": "Bash" }), 999));
        assert!(held(json!({ "tool_name": "Bash" }), 1_000));
        for free in ["mcp__recursion__todo_update", "update_plan", "TodoWrite", "ToolSearch"] {
            assert!(!held(json!({ "tool_name": free }), 5_000), "{free}");
        }
        assert!(!held(json!({ "tool_name": "Bash", "agent_id": "a1" }), 5_000), "a subagent's");
        assert_eq!(answer(&json!({ "tool_name": "Read" }), &gate, 5_000).unwrap()["hookSpecificOutput"]["permissionDecisionReason"], "update it");
    }
}
