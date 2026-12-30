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

/// How often one that hasn't decided is held back; then it goes on. What it would decide with may
/// be what is broken.
const HELD: u64 = 2;
/// Calls held back this close together (ms) are one go of the agent's: it hadn't heard of the first.
const ONE_GO: u64 = 1_500;

/// A chat's master that hasn't said whether others should help (agents/split.rs) is held back from
/// `after` on, and from its first edit whenever that is. Kept beside its gate, which its list opens
/// and shuts meanwhile.
fn undecided_file(panel: &str, member: &str) -> PathBuf {
    file(panel, member).with_extension("undecided")
}

pub fn undecided(panel: &str, member: &str, after: u64, why: &str) {
    write(&undecided_file(panel, member), &json!({ "after": after, "why": why }));
}

/// It decided, or needn't. Whether it was held back as often as it is.
pub fn decided(panel: &str, member: &str) -> bool {
    let file = undecided_file(panel, member);
    let was = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).unwrap_or_default();
    let _ = std::fs::remove_file(file);
    was["held"].as_u64().unwrap_or(0) >= HELD
}

/// A list sent without having decided: whether it is turned back (counted with the calls held back).
pub fn turned_back(panel: &str, member: &str, why: &str, now: u64) -> bool {
    let file = undecided_file(panel, member);
    let mut open = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).unwrap_or_else(|| json!({ "why": why }));
    open["after"] = 0.into();
    let held = hold(&mut open, now);
    write(&file, &open);
    held
}

/// Whether it is held back once more, noted in `open`.
fn hold(open: &mut Value, now: u64) -> bool {
    let held = open["held"].as_u64().unwrap_or(0);
    if held > 0 && now < open["at"].as_u64().unwrap_or(0) + ONE_GO {
        return true;
    }
    if held < HELD {
        (open["held"], open["at"]) = ((held + 1).into(), now.into());
    }
    held < HELD
}

/// What the hook answers to a master's call while it hasn't decided.
fn undecided_answer(asked: &Value, open: &mut Value, now: u64) -> Option<Value> {
    let name = asked["tool_name"].as_str()?;
    // Asking another agent is having decided.
    if let_by(asked, name) || ["ask_agent", "cancel_ask", "set_files", "request_files"].iter().any(|t| name.ends_with(t)) {
        return None;
    }
    if now < open["after"].as_u64()? && edited(asked).is_empty() {
        return None;
    }
    let why = open["why"].as_str()?.to_string();
    hold(open, now).then(|| denied(&why))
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
    Some(denied(&why))
}

fn denied(why: &str) -> Value {
    json!({ "hookSpecificOutput": { "hookEventName": "PreToolUse", "permissionDecision": "deny", "permissionDecisionReason": why } })
}

/// The hook's command, as a shell runs it.
pub fn command() -> Option<String> {
    let exe = std::env::current_exe().ok()?.to_string_lossy().to_string();
    // Replaced by an update while it runs: the new one is where it was.
    let exe = exe.trim_end_matches(" (deleted)");
    Some(format!("'{}' gate", exe.replace('\'', "'\\''")))
}

/// How what an agent is told begins when it is only to do something else first (steps.rs, split.rs).
const FIRST: [&str; 3] = ["Not run yet: the human follows", "Not run: the human pressed", "Not done yet: you are this chat's master"];

/// Whether this is what a call held back was told: at its start, after what the CLI puts before it,
/// not in what a command printed (the window tells it so too: `Msg::held_back`).
pub fn held_back(result: &str) -> bool {
    FIRST.iter().any(|w| result.find(w).is_some_and(|at| at < 80))
}

/// Calls never held back: a subagent's, and what keeps the list (or finds the tool that does).
fn let_by(asked: &Value, name: &str) -> bool {
    asked["agent_id"].is_string() || name.ends_with("todo_update") || ["update_plan", "TodoWrite", "ToolSearch"].contains(&name)
}

/// A call that sends a subagent out. What that is told is long, and written all over again when the
/// call is held back: a list out of date is asked for at the call after it (not so once the human
/// pressed 👎, `after` 0: nothing goes on then).
fn sends_out(name: &str) -> bool {
    ["Agent", "Task"].contains(&name) || name.ends_with("spawn_agent")
}

/// What the hook answers to a call (`asked`: what the CLI says of it), if it is held back.
fn answer(asked: &Value, gate: &Value, now: u64) -> Option<Value> {
    let name = asked["tool_name"].as_str()?;
    let after = gate["after"].as_u64()?;
    if let_by(asked, name) || now < after || after > 0 && sends_out(name) {
        return None;
    }
    Some(denied(gate["why"].as_str()?))
}

/// What the hook would say now to a call, by this agent's own file.
#[cfg(test)]
pub(crate) fn holds_back(panel: &str, member: &str, asked: &Value, now: u64) -> bool {
    let open = std::fs::read(undecided_file(panel, member)).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok());
    open.is_some_and(|mut o| undecided_answer(asked, &mut o, now).is_some())
}

/// `recursiond gate`.
pub fn run() {
    let Some(file) = std::env::var_os(ENV).map(PathBuf::from) else { return };
    let read = |f: &Path| std::fs::read(f).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok());
    let (gate, fence, open) = (read(&file), read(&file.with_extension("fence")), read(&file.with_extension("undecided")));
    if gate.is_none() && fence.is_none() && open.is_none() {
        return;
    }
    let mut asked = String::new();
    let _ = std::io::stdin().read_to_string(&mut asked);
    let asked: Value = serde_json::from_str(&asked).unwrap_or_default();
    if let Some(a) = fence.and_then(|f| outside(&asked, &f)) {
        println!("{a}");
        return;
    }
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    // The human's 👎 first, then this, then a list out of date.
    if let Some(mut open) = open.filter(|_| gate.as_ref().is_none_or(|g| g["after"] != 0)) {
        if let Some(a) = undecided_answer(&asked, &mut open, now) {
            // (Not if it has just decided: the file would be back.)
            if file.with_extension("undecided").exists() {
                write(&file.with_extension("undecided"), &open);
            }
            println!("{a}");
            return;
        }
    }
    let Some(mut gate) = gate else { return };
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
    fn a_master_that_has_not_decided_is_held_back_twice_at_most() {
        let new = || json!({ "after": 60_000, "why": "decide" });
        let call = |open: &mut Value, q: Value, now| undecided_answer(&q, open, now).is_some();
        let bash = || json!({ "tool_name": "Bash", "tool_input": { "command": "ls" } });
        let mut open = new();
        assert!(!call(&mut open, bash(), 59_999), "it looks around freely at first");
        // Three at once are one go; then a second time; then it goes on.
        assert!([60_000, 60_010, 60_900].iter().all(|t| call(&mut open, bash(), *t)) && open["held"] == 1);
        assert!(call(&mut open, bash(), 62_000) && call(&mut open, bash(), 62_100));
        assert!(!call(&mut open, bash(), 64_000) && !call(&mut open, bash(), 90_000));
        // An edit doesn't wait for the minute, a command does.
        for edit in [json!({ "tool_name": "Edit", "tool_input": { "file_path": "/p/a" } }), json!({ "tool_name": "apply_patch", "tool_input": { "command": "*** Begin Patch\n*** Add File: a\n+x\n*** End Patch" } })] {
            assert!(call(&mut new(), edit, 1));
        }
        for free in ["mcp__recursion__todo_update", "ToolSearch", "mcp__recursion__ask_agent", "mcp__recursion__set_files"] {
            assert!(!call(&mut new(), json!({ "tool_name": free }), 90_000), "{free}");
        }
        assert!(!call(&mut new(), json!({ "tool_name": "Bash", "agent_id": "a1" }), 90_000));
        // Its list turned back counts too.
        let p = crate::model::new_id();
        assert!(turned_back(&p, "a", "why", 10_000) && turned_back(&p, "a", "why", 12_000) && !turned_back(&p, "a", "why", 14_000));
        assert!(decided(&p, "a") && !decided(&p, "a"));
    }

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
        for out in ["Agent", "Task", "collaboration.spawn_agent"] {
            assert!(!held(json!({ "tool_name": out }), 5_000), "{out}: the list is asked for at the next call");
            assert!(answer(&json!({ "tool_name": out }), &json!({ "after": 0, "why": "back to it" }), 5_000).is_some(), "{out}: 👎 stops all");
        }
        assert_eq!(answer(&json!({ "tool_name": "Read" }), &gate, 5_000).unwrap()["hookSpecificOutput"]["permissionDecisionReason"], "update it");
    }
}
