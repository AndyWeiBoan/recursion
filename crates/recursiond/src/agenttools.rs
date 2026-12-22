// Agents' own tools the human turned off in Settings > Agents (all on by default), by id:
// "codex.update_plan" (Codex's plan, the to-do card), "recursion.todo_update" (Recursion's to-do
// tool, for agents with no plan of their own), "claude.thinking" and "codex.reasoning" (their
// thinking summed up on the turn's thinking card).
use std::sync::{OnceLock, RwLock};

fn off() -> &'static RwLock<Vec<String>> {
    static OFF: OnceLock<RwLock<Vec<String>>> = OnceLock::new();
    OFF.get_or_init(|| RwLock::new(Vec::new()))
}

pub fn set_off(ids: &[String]) {
    *off().write().unwrap() = ids.to_vec();
}

pub fn on(id: &str) -> bool {
    !off().read().unwrap().iter().any(|t| t == id)
}

/// Kept: ids as the UI names them, short, no repeats.
pub fn clean(ids: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for id in ids {
        let id = id.trim().to_string();
        if !id.is_empty() && id.len() <= 80 && id.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)) && !out.contains(&id) {
            out.push(id);
        }
    }
    out
}
