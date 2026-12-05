//! Workflows: a way of working, kept to run again. Steps of tasks (a step's tasks alongside),
//! each saying who does it (anyone free, a member; roles later), its tie to the step before, and
//! how to tell it is done. Not a plan: running one makes a plan in a chat (a run, plans.rs), which
//! then runs by itself (agents/auto.rs).
//!
//! A project's live in its folder, `.recursion/workflows/<id>.json` (whether they go into git is
//! the human's call); ones for every project in `~/.recursion/workflows/`. The human's saves are
//! versions; an agent's (`workflow_write`) are a draft the human publishes, and a draft never runs.
//! `{卡片}` in a task's text is the title of the card a run is for.

use crate::workspace::{Assign, Rel};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// One task of a workflow, as it will be in each run.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Spec {
    pub text: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub goal: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub how: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub refs: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub detach: bool,
    #[serde(default)]
    pub assign: Assign,
    #[serde(default)]
    pub rel: Rel,
    /// How to tell it is done, checked when its agent says it is (see agents/checks.rs).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<Check>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retries: Option<u32>,
}

/// A check of a task done: a command that must succeed (in the project's folder), or a file that must be there.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Check {
    Cmd { cmd: String, #[serde(default)] timeout_s: Option<u64> },
    File { path: String },
}

/// What an agent proposed: not run until the human publishes it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Draft {
    pub name: String,
    #[serde(default)]
    pub note: String,
    pub steps: Vec<Vec<Spec>>,
    /// The agent's alias.
    pub by: String,
    #[serde(default)]
    pub why: String,
    pub at: u64,
    /// The chat it was written in.
    #[serde(default)]
    pub chat: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Version {
    pub version: u32,
    /// "" is the human; else the agent whose draft it was.
    #[serde(default)]
    pub by: String,
    pub at: u64,
    #[serde(default)]
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Workflow {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub note: String,
    /// 0: only a draft so far.
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub steps: Vec<Vec<Spec>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<Draft>,
    #[serde(default)]
    pub history: Vec<Version>,
    /// Chats it belongs to: made there, or set to run there. Shown first in their Tasks.
    #[serde(default)]
    pub chats: Vec<String>,
    #[serde(default)]
    pub created: u64,
    #[serde(default)]
    pub updated: u64,
    /// Where it lives ("project" or "shared"): not saved, set when read.
    #[serde(default, skip_serializing)]
    pub scope: String,
}

fn lock() -> std::sync::MutexGuard<'static, ()> {
    static L: Mutex<()> = Mutex::new(());
    L.lock().unwrap_or_else(|e| e.into_inner())
}

fn shared_dir() -> PathBuf {
    if cfg!(test) {
        return std::env::temp_dir().join(format!("recursiond-test-workflows-{}", std::process::id()));
    }
    crate::home().join("workflows")
}

fn project_dir(cwd: &str) -> PathBuf {
    Path::new(cwd).join(".recursion").join("workflows")
}

/// Home's chats run in the home folder: what they keep is shared, never in `~/.recursion` by
/// another way round (which is the real one even when testing with another home).
fn is_home(cwd: &str) -> bool {
    dirs::home_dir().is_some_and(|h| Path::new(cwd) == h)
}

fn dir_of(cwd: &str, scope: &str) -> PathBuf {
    if scope == "shared" || is_home(cwd) { shared_dir() } else { project_dir(cwd) }
}

fn ok_id(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric())
}

fn read_dir(dir: &Path, scope: &str) -> Vec<Workflow> {
    let mut out: Vec<Workflow> = std::fs::read_dir(dir)
        .map(|d| d.flatten().filter(|e| e.path().extension().is_some_and(|x| x == "json")).filter_map(|e| serde_json::from_slice::<Workflow>(&std::fs::read(e.path()).ok()?).ok()).collect())
        .unwrap_or_default();
    for w in &mut out {
        w.scope = scope.to_string();
    }
    out
}

/// A project's workflows, then the shared ones: by name.
pub fn list(cwd: &str) -> Vec<Workflow> {
    let _l = lock();
    let mut out = own(cwd);
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    let mut shared = read_dir(&shared_dir(), "shared");
    shared.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out.extend(shared);
    out
}

pub fn get(cwd: &str, id: &str) -> Option<Workflow> {
    list(cwd).into_iter().find(|w| w.id == id)
}

/// By id, or by name (any case).
pub fn find(cwd: &str, key: &str) -> Option<Workflow> {
    let key = key.trim();
    list(cwd).into_iter().find(|w| w.id == key || w.name.eq_ignore_ascii_case(key))
}

fn write(cwd: &str, w: &Workflow) -> Result<(), String> {
    if !ok_id(&w.id) {
        return Err("bad workflow id".into());
    }
    let dir = dir_of(cwd, &w.scope);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(format!("{}.json", w.id));
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(w).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())
}

fn clean(steps: Vec<Vec<Spec>>) -> Result<Vec<Vec<Spec>>, String> {
    let steps: Vec<Vec<Spec>> = steps
        .into_iter()
        .map(|s| s.into_iter().map(|mut t| (t.text = t.text.trim().to_string(), t).1).filter(|t| !t.text.is_empty()).collect::<Vec<_>>())
        .filter(|s: &Vec<Spec>| !s.is_empty())
        .collect();
    if steps.is_empty() {
        return Err(crate::tr!("wf.err.empty"));
    }
    Ok(steps)
}

/// The human saves a workflow (new without an id): a new version, run from now on.
pub fn save(cwd: &str, id: Option<&str>, scope: &str, name: &str, note: &str, steps: Vec<Vec<Spec>>, chat: Option<&str>) -> Result<Workflow, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(crate::tr!("wf.err.noName"));
    }
    let steps = clean(steps)?;
    let _l = lock();
    let now = crate::workspace::now_ms();
    let mut w = match id {
        Some(id) => list_unlocked(cwd).into_iter().find(|w| w.id == id).ok_or_else(|| crate::tr!("wf.err.gone"))?,
        None => Workflow { id: crate::model::new_id(), scope: if scope == "shared" || is_home(cwd) { "shared".into() } else { "project".into() }, created: now, ..Default::default() },
    };
    if w.version > 0 && w.steps == steps && w.name == name && w.note == note {
        return Ok(w);
    }
    w.name = name.to_string();
    w.note = note.to_string();
    w.steps = steps;
    w.version += 1;
    w.updated = now;
    w.history.push(Version { version: w.version, by: String::new(), at: now, note: String::new() });
    if let Some(c) = chat.filter(|c| !w.chats.iter().any(|x| x == c)) {
        w.chats.push(c.to_string());
    }
    write(cwd, &w)?;
    Ok(w)
}

/// A project's own (none for Home, whose folder's are the shared ones).
fn own(cwd: &str) -> Vec<Workflow> {
    let dir = project_dir(cwd);
    if is_home(cwd) || dir.canonicalize().ok().is_some_and(|d| shared_dir().canonicalize().ok() == Some(d)) {
        return vec![];
    }
    read_dir(&dir, "project")
}

fn list_unlocked(cwd: &str) -> Vec<Workflow> {
    let mut out = own(cwd);
    out.extend(read_dir(&shared_dir(), "shared"));
    out
}

/// An agent writes a workflow: a draft of a new one, or of the next version of one there is.
pub fn draft(cwd: &str, key: Option<&str>, name: &str, note: &str, steps: Vec<Vec<Spec>>, by: &str, why: &str, chat: &str) -> Result<Workflow, String> {
    let steps = clean(steps)?;
    let _l = lock();
    let now = crate::workspace::now_ms();
    let mut w = match key.filter(|k| !k.trim().is_empty()) {
        Some(k) => list_unlocked(cwd).into_iter().find(|w| w.id == k.trim() || w.name.eq_ignore_ascii_case(k.trim())).ok_or_else(|| crate::tr!("wf.err.gone"))?,
        None => Workflow { id: crate::model::new_id(), scope: if is_home(cwd) { "shared".into() } else { "project".into() }, created: now, ..Default::default() },
    };
    let name = if name.trim().is_empty() { w.name.clone() } else { name.trim().to_string() };
    if name.is_empty() {
        return Err(crate::tr!("wf.err.noName"));
    }
    if w.name.is_empty() {
        w.name = name.clone();
    }
    w.draft = Some(Draft { name, note: note.to_string(), steps, by: by.to_string(), why: why.to_string(), at: now, chat: chat.to_string() });
    if !chat.is_empty() && !w.chats.iter().any(|c| c == chat) {
        w.chats.push(chat.to_string());
    }
    w.updated = now;
    write(cwd, &w)?;
    Ok(w)
}

/// The human publishes a draft (as it is, or as they edited it): the next version.
pub fn publish(cwd: &str, id: &str, edited: Option<(String, String, Vec<Vec<Spec>>)>) -> Result<Workflow, String> {
    let _l = lock();
    let mut w = list_unlocked(cwd).into_iter().find(|w| w.id == id).ok_or_else(|| crate::tr!("wf.err.gone"))?;
    let d = w.draft.take().ok_or_else(|| crate::tr!("wf.err.noDraft"))?;
    let (name, note, steps) = edited.unwrap_or((d.name.clone(), d.note.clone(), d.steps.clone()));
    let now = crate::workspace::now_ms();
    w.name = name.trim().to_string();
    w.note = note;
    w.steps = clean(steps)?;
    w.version += 1;
    w.updated = now;
    w.history.push(Version { version: w.version, by: d.by, at: now, note: d.why });
    write(cwd, &w)?;
    Ok(w)
}

/// Drops a draft; a workflow that was only a draft goes with it.
pub fn discard(cwd: &str, id: &str) -> Result<(), String> {
    let _l = lock();
    let mut w = list_unlocked(cwd).into_iter().find(|w| w.id == id).ok_or_else(|| crate::tr!("wf.err.gone"))?;
    if w.version == 0 {
        return std::fs::remove_file(dir_of(cwd, &w.scope).join(format!("{id}.json"))).map_err(|e| e.to_string());
    }
    w.draft = None;
    write(cwd, &w)
}

pub fn remove(cwd: &str, id: &str) -> Result<(), String> {
    let _l = lock();
    let w = list_unlocked(cwd).into_iter().find(|w| w.id == id).ok_or_else(|| crate::tr!("wf.err.gone"))?;
    std::fs::remove_file(dir_of(cwd, &w.scope).join(format!("{id}.json"))).map_err(|e| e.to_string())
}

/// Whether a chat shows it first (it was made there, or set to run there).
pub fn pin(cwd: &str, id: &str, chat: &str, on: bool) -> Result<(), String> {
    let _l = lock();
    let mut w = list_unlocked(cwd).into_iter().find(|w| w.id == id).ok_or_else(|| crate::tr!("wf.err.gone"))?;
    w.chats.retain(|c| c != chat);
    if on {
        w.chats.push(chat.to_string());
    }
    write(cwd, &w)
}

/// The commands a workflow's checks run (the human sees them when saving it).
pub fn commands(w: &Workflow) -> Vec<String> {
    w.steps.iter().flatten().flat_map(|t| &t.checks).filter_map(|c| match c { Check::Cmd { cmd, .. } => Some(cmd.clone()), _ => None }).collect()
}

/// What the agents read of a workflow.
pub fn for_agent(w: &Workflow, names: &dyn Fn(&str) -> String, roles: &dyn Fn(&str) -> String) -> String {
    let steps_text = |steps: &[Vec<Spec>]| {
        steps
            .iter()
            .enumerate()
            .map(|(i, s)| {
                s.iter()
                    .enumerate()
                    .map(|(k, t)| {
                        let place = if s.len() > 1 { format!("{}.{}", i + 1, k + 1) } else { format!("{}", i + 1) };
                        let who = match &t.assign {
                            Assign::Member(m) => format!(" — by @{}", names(m)),
                            Assign::Role(r) => format!(" — by whoever holds the role {}", roles(r)),
                            Assign::Anyone => String::new(),
                        };
                        let rel = match t.rel {
                            Rel::Same => " — same one as the step before",
                            Rel::Other => " — not whoever did the step before",
                            Rel::Any => "",
                        };
                        let checks: Vec<String> = t.checks.iter().map(|c| match c { Check::Cmd { cmd, .. } => format!("`{cmd}` succeeds"), Check::File { path } => format!("`{path}` exists") }).collect();
                        let mut line = format!("  {place} {}{who}{rel}{}{}", t.text, if t.detach { " — don't wait for it" } else { "" }, if checks.is_empty() { String::new() } else { format!(" — done when {}", checks.join(" and ")) });
                        // What each step is for and how, as the one doing it will be told.
                        for (label, v) in [("Goal", &t.goal), ("How", &t.how), ("References", &t.refs)] {
                            if !v.trim().is_empty() {
                                line.push_str(&format!("\n      {label}: {}", v.trim().replace('\n', "\n        ")));
                            }
                        }
                        line
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    let mut out = format!("Workflow \"{}\" (id {}, {}{})", w.name, w.id, if w.scope == "shared" { "for every project" } else { "this project's" }, if w.version > 0 { format!(", version {}", w.version) } else { ", only a draft".into() });
    if !w.note.is_empty() {
        out.push_str(&format!("\n{}", w.note));
    }
    if w.version > 0 {
        out.push_str(&format!("\n{}", steps_text(&w.steps)));
    }
    if let Some(d) = &w.draft {
        out.push_str(&format!("\nDraft by @{} waiting for the human to publish:\n{}", d.by, steps_text(&d.steps)));
    }
    out
}

pub fn tools() -> serde_json::Value {
    let spec = serde_json::json!({
        "type": "object",
        "properties": {
            "title": { "type": "string", "description": "What to do; {卡片} stands for the title of the card a run is for" },
            "goal": { "type": "string" },
            "how": { "type": "string" },
            "references": { "type": "string" },
            "dont_wait": { "type": "boolean", "description": "The next step goes on without waiting for it" },
            "who": { "type": "string", "description": "\"anyone\" (default: whoever is free), a member as @alias, or a role as role:<name> (whoever holds it)" },
            "after": { "type": "string", "enum": ["any", "same", "other"], "description": "Tie to the step before: the same member goes on, or another one (a review)" },
            "done_when": { "type": "array", "items": { "type": "string" }, "description": "Checks the human will see before publishing: \"cmd: <command that must succeed>\" or \"file: <path that must exist>\"" }
        },
        "required": ["title"]
    });
    serde_json::json!([
        {
            "name": "workflow_list",
            "description": "The workflows this project can run (its own and shared ones): ways of working kept to run again. Look here before laying out steps for something that has been done before.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "workflow_read",
            "description": "One workflow in full: its steps, who does each, how each is checked, and any draft.",
            "inputSchema": { "type": "object", "properties": { "workflow": { "type": "string", "description": "Its name or id" } }, "required": ["workflow"] }
        },
        {
            "name": "workflow_write",
            "description": "Write a workflow as a DRAFT the human opens, edits and publishes (only then can it run): a new one, or the next version of one (name it in `workflow`). Use it when the human asks to keep a way of working, e.g. \"save what we just did as a workflow\". Give steps in order; a step's tasks run alongside.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "workflow": { "type": "string", "description": "An existing workflow's name or id, to draft its next version; leave out for a new one" },
                    "name": { "type": "string" },
                    "note": { "type": "string", "description": "What it is for" },
                    "steps": { "type": "array", "items": { "oneOf": [spec, { "type": "array", "items": spec }] } },
                    "why": { "type": "string", "description": "What it is based on, for the human" }
                },
                "required": ["steps", "why"]
            }
        }
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(t: &str) -> Spec {
        Spec { text: t.into(), ..Default::default() }
    }

    #[test]
    fn saves_are_versions_drafts_wait_for_publishing() {
        let cwd = std::env::temp_dir().join(format!("recursiond-test-wfproj-{}", std::process::id()));
        let cwd = cwd.to_string_lossy().to_string();
        let w = save(&cwd, None, "project", "dev", "", vec![vec![spec("build")], vec![spec("review"), spec("notes")]], Some("chat1")).unwrap();
        assert_eq!((w.version, w.steps.len(), w.chats.clone()), (1, 2, vec!["chat1".to_string()]));
        // The same again isn't a new version.
        assert_eq!(save(&cwd, Some(&w.id), "project", "dev", "", w.steps.clone(), None).unwrap().version, 1);
        let d = draft(&cwd, Some("DEV"), "", "", vec![vec![spec("build")], vec![spec("review")]], "claude", "drop notes", "chat2").unwrap();
        assert_eq!((d.version, d.steps.len(), d.draft.as_ref().unwrap().steps.len()), (1, 2, 2), "the running version stays until published");
        let p = publish(&cwd, &w.id, None).unwrap();
        assert_eq!((p.version, p.steps.len(), p.draft.is_none(), p.history.last().unwrap().by.as_str()), (2, 2, true, "claude"));
        // A new one that is only a draft goes when discarded.
        let n = draft(&cwd, None, "new", "", vec![vec![spec("x")]], "claude", "", "").unwrap();
        assert_eq!(n.version, 0);
        discard(&cwd, &n.id).unwrap();
        assert!(get(&cwd, &n.id).is_none());
        // What an agent reads of it carries each step's goal and how.
        let g = save(&cwd, None, "project", "goals", "", vec![vec![Spec { goal: "find the bug".into(), how: "read the log".into(), ..spec("look") }]], None).unwrap();
        let read = for_agent(&g, &|_| "x".into(), &|_| "r".into());
        assert!(read.contains("Goal: find the bug") && read.contains("How: read the log"), "{read}");
        assert!(save(&cwd, None, "project", "  ", "", vec![vec![spec("x")]], None).is_err());
        assert!(save(&cwd, None, "project", "e", "", vec![vec![spec("  ")]], None).is_err());
        let _ = std::fs::remove_dir_all(cwd);
    }
}
