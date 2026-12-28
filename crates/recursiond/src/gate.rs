//! What holds back an agent's next tool call: a file for each agent, read by a hook its CLI runs
//! before every tool (`recursiond gate`; Claude Code's and Codex's PreToolUse). With no file, or
//! anything amiss, the call goes on. Subagents' calls always do: they have no list to keep.

use serde_json::{json, Value};
use std::io::Read;
use std::path::{Path, PathBuf};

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

/// While an agent works in its own copy of the project (agents/parallel.rs), its edit tools are
/// kept out of the project itself: `(project, copy)`, or None when it is back in the project.
/// Kept beside its gate, which comes and goes. What its commands do can't be told beforehand:
/// that is looked at after the turn.
pub fn fence(panel: &str, member: &str, place: Option<(&Path, &Path)>) {
    let file = file(panel, member).with_extension("fence");
    match place {
        Some((root, copy)) => write(&file, &json!({ "root": root, "copy": copy })),
        None => drop(std::fs::remove_file(file)),
    }
}

/// The files an edit tool's call is about to change.
fn edited(asked: &Value) -> Vec<PathBuf> {
    let input = &asked["tool_input"];
    let at = |p: &str| Path::new(asked["cwd"].as_str().unwrap_or("")).join(p);
    match asked["tool_name"].as_str() {
        Some("Edit" | "Write" | "MultiEdit" | "NotebookEdit") => ["file_path", "notebook_path"].iter().filter_map(|k| input[*k].as_str()).map(at).collect(),
        // Codex's: a patch that names each file.
        Some("apply_patch") => {
            let mut text = vec![];
            fn words<'a>(v: &'a Value, out: &mut Vec<&'a str>) {
                match v {
                    Value::String(s) => out.push(s),
                    Value::Array(a) => a.iter().for_each(|x| words(x, out)),
                    Value::Object(o) => o.values().for_each(|x| words(x, out)),
                    _ => {}
                }
            }
            words(input, &mut text);
            text.iter().flat_map(|t| t.lines()).filter_map(|l| ["*** Update File: ", "*** Add File: ", "*** Delete File: ", "*** Move to: "].iter().find_map(|p| l.strip_prefix(p))).map(|p| at(p.trim())).collect()
        }
        _ => vec![],
    }
}

/// What the hook answers to an edit of the project's files from an agent with its own copy.
pub(crate) fn outside(asked: &Value, fence: &Value) -> Option<Value> {
    let (root, copy) = (fence["root"].as_str()?, fence["copy"].as_str()?);
    let (top, own) = (crate::changes::real(Path::new(root)), crate::changes::real(Path::new(copy)));
    let out = edited(asked).into_iter().find(|p| {
        // `..` taken away: a file that isn't there yet has no real path.
        let mut plain = PathBuf::new();
        for c in p.components() {
            match c {
                std::path::Component::ParentDir => {
                    plain.pop();
                }
                c => plain.push(c),
            }
        }
        let p = crate::changes::real(&plain);
        (p.starts_with(&top) || plain.starts_with(root)) && !p.starts_with(&own) && !plain.starts_with(copy)
    })?;
    let why = format!("Not changed: {} is in the human's own project folder. You work in your copy of it, {copy}: change the same file there.", out.display());
    Some(json!({ "hookSpecificOutput": { "hookEventName": "PreToolUse", "permissionDecision": "deny", "permissionDecisionReason": why } }))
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
    let read = |f: &Path| std::fs::read(f).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok());
    let (gate, fence) = (read(&file), read(&file.with_extension("fence")));
    if gate.is_none() && fence.is_none() {
        return;
    }
    let mut asked = String::new();
    let _ = std::io::stdin().read_to_string(&mut asked);
    let asked: Value = serde_json::from_str(&asked).unwrap_or_default();
    if let Some(a) = fence.and_then(|f| outside(&asked, &f)) {
        println!("{a}");
        return;
    }
    let Some(mut gate) = gate else { return };
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    if let Some(a) = answer(&asked, &gate, now) {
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
