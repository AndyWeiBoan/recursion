//! Roles: who does a kind of step (審查, 實作…), and what an agent in it may do. The human writes
//! them (only the human: an agent never widens what it or another may do) and puts them on a chat's
//! agents; a workflow's step for a role goes to one of the agents holding it (agents/auto.rs), told
//! the role's brief. An agent holding roles may use the tools any of them allows, and edit files
//! unless every one of them says read-only; one holding none is as it always was.
//!
//! Kept like workflows: a project's in `.recursion/roles/<id>.json`, every project's in
//! `~/.recursion/roles/`.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Of those holding the role and free, who goes first.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Pick {
    /// The one with the most quota left (then the least context).
    #[default]
    Quota,
    /// The one with the least context used.
    Context,
    /// The chat's order of agents.
    Order,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Files {
    /// As the agent's own permission mode says.
    #[default]
    Agent,
    ReadOnly,
    ReadWrite,
}

fn yes() -> bool {
    true
}

/// Groups of Recursion's tools a role allows, and single tools of them it doesn't.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Perms {
    #[serde(default = "yes")]
    pub read: bool,
    #[serde(default = "yes")]
    pub materials: bool,
    #[serde(default = "yes")]
    pub tasks: bool,
    #[serde(default = "yes")]
    pub workflows: bool,
    #[serde(default = "yes")]
    pub browser: bool,
    /// Starting and stopping agents, stopping tasks (a master's): kept for when those tools come.
    #[serde(default)]
    pub manage: bool,
    /// Waking another agent with a message of its own: likewise.
    #[serde(default)]
    pub talk: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub off: Vec<String>,
    #[serde(default)]
    pub files: Files,
}

impl Default for Perms {
    fn default() -> Self {
        Perms { read: true, materials: true, tasks: true, workflows: true, browser: true, manage: false, talk: false, off: vec![], files: Files::Agent }
    }
}

impl Perms {
    fn on(&self, group: &str) -> bool {
        match group {
            "read" => self.read,
            "materials" => self.materials,
            "tasks" => self.tasks,
            "browser" => self.browser,
            "manage" => self.manage,
            "talk" => self.talk,
            _ => true,
        }
    }
}

/// One change the human made, as keys the page words (`name`, `brief`, `read:off`, `files:read_only`…).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Change {
    pub at: u64,
    pub what: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Role {
    #[serde(default)]
    pub id: String,
    pub name: String,
    /// One line: shown in tables and menus.
    #[serde(default)]
    pub duty: String,
    /// What the agent is told with each task of the role.
    #[serde(default)]
    pub brief: String,
    /// An agent kind ("claude", "codex"…) put first among those fit; "" none.
    #[serde(default)]
    pub prefer: String,
    /// The model of an agent added for its steps in a workflow run ("" the kind's usual; a
    /// "codex:<m>" one is a Codex model).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub model: String,
    #[serde(default)]
    pub pick: Pick,
    #[serde(default)]
    pub perms: Perms,
    /// What an agent holding it carries the whole time: Skills of Recursion's library (added to
    /// its own, whatever its settings say), standing instructions (the role's CLAUDE.md /
    /// AGENTS.md, for either kind),.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub instructions: String,
    #[serde(default)]
    pub log: Vec<Change>,
    #[serde(default)]
    pub created: u64,
    #[serde(default)]
    pub updated: u64,
    /// "project" or "shared": not saved, set when read.
    #[serde(default, skip_serializing)]
    pub scope: String,
}

/// The group a tool of Recursion's is in; None: always there (the ones every agent needs).
pub fn group(tool: &str) -> Option<&'static str> {
    Some(match tool {
        "chat_read" | "canvas_read" | "doc_read" | "doc_list" | "knowledge_read" | "knowledge_search" | "poll_list" | "poll_read" | "spell_list" => "read",
        "doc_write" | "canvas_draw" | "diagram_write" | "recap_write" | "file_share" | "knowledge_write" | "knowledge_delete" | "lesson_write" | "spell_write" | "spell_delete" => "materials",
        t if t.starts_with("task_") || t == "poll_vote" => "tasks",
        // Panels it opens beside the chat for the human to see: its browser, a terminal.
        t if t.starts_with("browse_") || t == "terminal_open" || t == "file_open" => "browser",
        _ => return None,
    })
}

/// Whether an agent holding `roles` may use `tool`.
pub fn allows(roles: &[Role], tool: &str) -> bool {
    let Some(g) = group(tool) else { return true };
    roles.is_empty() || roles.iter().any(|r| r.perms.on(g) && !r.perms.off.iter().any(|t| t == tool))
}

/// Whether an agent holding `roles` may only read files.
pub fn read_only(roles: &[Role]) -> bool {
    !roles.is_empty() && roles.iter().all(|r| r.perms.files == Files::ReadOnly)
}

fn lock() -> std::sync::MutexGuard<'static, ()> {
    static L: Mutex<()> = Mutex::new(());
    L.lock().unwrap_or_else(|e| e.into_inner())
}

fn shared_dir() -> PathBuf {
    if cfg!(test) {
        return std::env::temp_dir().join(format!("recursiond-test-roles-{}", std::process::id()));
    }
    crate::home().join("roles")
}

fn project_dir(cwd: &str) -> PathBuf {
    Path::new(cwd).join(".recursion").join("roles")
}

fn is_home(cwd: &str) -> bool {
    dirs::home_dir().is_some_and(|h| Path::new(cwd) == h)
}

fn read_dir(dir: &Path, scope: &str) -> Vec<Role> {
    let mut out: Vec<Role> = std::fs::read_dir(dir)
        .map(|d| d.flatten().filter(|e| e.path().extension().is_some_and(|x| x == "json")).filter_map(|e| serde_json::from_slice::<Role>(&std::fs::read(e.path()).ok()?).ok()).collect())
        .unwrap_or_default();
    for r in &mut out {
        r.scope = scope.to_string();
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

fn list_unlocked(cwd: &str) -> Vec<Role> {
    let dir = project_dir(cwd);
    let mut out = if is_home(cwd) || dir.canonicalize().ok().is_some_and(|d| shared_dir().canonicalize().ok() == Some(d)) { vec![] } else { read_dir(&dir, "project") };
    out.extend(read_dir(&shared_dir(), "shared"));
    out
}

/// A project's roles, then the shared ones: by name.
pub fn list(cwd: &str) -> Vec<Role> {
    let _l = lock();
    list_unlocked(cwd)
}

/// What an agent holding `roles` is told the whole time (again whenever it changes): each role's
/// standing instructions. Empty without roles, or with none written.
pub fn standing(roles: &[Role]) -> String {
    roles
        .iter()
        .filter(|r| !r.instructions.is_empty())
        .map(|r| format!("As {}{}:\n{}\n", r.name, if r.duty.is_empty() { String::new() } else { format!(" ({})", r.duty) }, r.instructions))
        .collect()
}

/// What an agent is told of its role with a task of it.
pub fn brief(r: &Role) -> String {
    let mut out = format!("You do it as {}", r.name);
    if !r.duty.is_empty() {
        out.push_str(&format!(" ({})", r.duty));
    }
    out.push('.');
    if !r.brief.is_empty() {
        out.push_str(&format!("\n{}", r.brief));
    }
    // Said, so a task needing more isn't taken on and left hanging.
    if r.perms.files == Files::ReadOnly {
        out.push_str("\nThis role only reads files: no shell commands (Bash) and no edits. If the task needs them, task_release it at once saying so, so the human can give it to someone else.");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roles_allow_what_any_of_them_allows() {
        let cwd = std::env::temp_dir().join(format!("recursiond-test-roleproj-{}", std::process::id()));
        let cwd = cwd.to_string_lossy().to_string();
        let perms = Perms { files: Files::ReadOnly, tasks: false, browser: false, off: vec!["doc_write".into()], ..Default::default() };
        let rev = Role { id: "r1".into(), name: "審查".into(), instructions: "Cite file:line.".into(), perms, ..Default::default() };
        std::fs::create_dir_all(project_dir(&cwd)).unwrap();
        std::fs::write(project_dir(&cwd).join("r1.json"), serde_json::to_vec(&rev).unwrap()).unwrap();
        let told = standing(&[rev.clone(), Role { name: "x".into(), ..Default::default() }]);
        assert!(told.contains("As 審查") && told.contains("Cite file:line.") && !told.contains("As x"), "{told}");
        assert_eq!(list(&cwd).iter().find(|r| r.name == "審查").map(|r| r.id.clone()), Some(rev.id.clone()));
        let build = Role { name: "實作".into(), perms: Perms { files: Files::ReadWrite, ..Default::default() }, ..Default::default() };
        assert!(allows(&[], "task_add") && allows(&[rev.clone()], "agent_status"));
        assert!(!allows(&[rev.clone()], "task_add") && !allows(&[rev.clone()], "doc_write") && !allows(&[rev.clone()], "browse_open"));
        assert!(allows(&[rev.clone(), build.clone()], "task_add"), "any role allowing it is enough");
        assert!(read_only(&[rev.clone()]) && !read_only(&[rev.clone(), build]) && !read_only(&[]));
        let _ = std::fs::remove_dir_all(cwd);
    }
}
