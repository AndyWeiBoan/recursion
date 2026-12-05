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
            "workflows" => self.workflows,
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
    #[serde(default)]
    pub pick: Pick,
    #[serde(default)]
    pub perms: Perms,
    /// What an agent holding it carries the whole time: Skills of Recursion's library (added to
    /// its own, whatever its settings say), standing instructions (the role's CLAUDE.md /
    /// AGENTS.md, for either kind), and Knowledge items it is pointed to.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub instructions: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub knowledge: Vec<String>,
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
        "chat_read" | "doc_read" | "doc_list" | "knowledge_read" | "knowledge_search" | "workflow_list" | "workflow_read" | "poll_list" | "poll_read" => "read",
        "doc_write" | "diagram_write" | "recap_write" | "file_share" | "knowledge_write" | "knowledge_delete" => "materials",
        "workflow_write" => "workflows",
        t if t.starts_with("task_") || t == "poll_vote" => "tasks",
        t if t.starts_with("browse_") => "browser",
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

fn dir_of(cwd: &str, scope: &str) -> PathBuf {
    if scope == "shared" || is_home(cwd) { shared_dir() } else { project_dir(cwd) }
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

/// What changed from `a` to `b`, as `Change` keys.
fn diff(a: &Role, b: &Role) -> Vec<String> {
    let mut out = vec![];
    for (k, x, y) in [("name", &a.name, &b.name), ("duty", &a.duty, &b.duty), ("brief", &a.brief, &b.brief), ("prefer", &a.prefer, &b.prefer)] {
        if x != y {
            out.push(k.to_string());
        }
    }
    if a.instructions != b.instructions {
        out.push("instructions".into());
    }
    for (k, x, y) in [("skill", &a.skills, &b.skills), ("knowledge", &a.knowledge, &b.knowledge)] {
        for v in y.iter().filter(|v| !x.contains(v)) {
            out.push(format!("{k}:{v}:on"));
        }
        for v in x.iter().filter(|v| !y.contains(v)) {
            out.push(format!("{k}:{v}:off"));
        }
    }
    if a.pick != b.pick {
        out.push(format!("pick:{}", serde_json::to_value(b.pick).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default()));
    }
    for g in ["read", "materials", "tasks", "workflows", "browser", "manage", "talk"] {
        if a.perms.on(g) != b.perms.on(g) {
            out.push(format!("{g}:{}", if b.perms.on(g) { "on" } else { "off" }));
        }
    }
    for t in b.perms.off.iter().filter(|t| !a.perms.off.contains(t)) {
        out.push(format!("tool:{t}:off"));
    }
    for t in a.perms.off.iter().filter(|t| !b.perms.off.contains(t)) {
        out.push(format!("tool:{t}:on"));
    }
    if a.perms.files != b.perms.files {
        out.push(format!("files:{}", serde_json::to_value(b.perms.files).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default()));
    }
    if a.scope != b.scope {
        out.push(format!("scope:{}", b.scope));
    }
    out
}

/// The human saves a role (new without an id), in `scope` ("project" or "shared").
pub fn save(cwd: &str, mut r: Role, scope: &str) -> Result<Role, String> {
    r.name = r.name.trim().to_string();
    r.duty = r.duty.trim().to_string();
    r.brief = r.brief.trim().to_string();
    r.instructions = r.instructions.trim().to_string();
    if r.name.is_empty() {
        return Err(crate::tr!("role.err.noName"));
    }
    let _l = lock();
    let all = list_unlocked(cwd);
    if all.iter().any(|x| x.id != r.id && x.name.eq_ignore_ascii_case(&r.name)) {
        return Err(crate::tr!("role.err.taken", name = r.name));
    }
    let now = crate::workspace::now_ms();
    r.scope = if scope == "shared" || is_home(cwd) { "shared".into() } else { "project".into() };
    let old = all.into_iter().find(|x| x.id == r.id && !r.id.is_empty());
    match &old {
        Some(o) => {
            let what = diff(o, &r);
            if what.is_empty() {
                return Ok(o.clone());
            }
            r.log = o.log.clone();
            r.log.push(Change { at: now, what });
            r.created = o.created;
        }
        None => {
            r.id = crate::model::new_id();
            r.log = vec![Change { at: now, what: vec!["created".into()] }];
            r.created = now;
        }
    }
    r.updated = now;
    let dir = dir_of(cwd, &r.scope);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(format!("{}.json", r.id));
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(&r).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    // Moved between this project and every project's: not in both.
    if let Some(o) = old.filter(|o| o.scope != r.scope) {
        let _ = std::fs::remove_file(dir_of(cwd, &o.scope).join(format!("{}.json", o.id)));
    }
    Ok(r)
}

pub fn remove(cwd: &str, id: &str) -> Result<(), String> {
    let _l = lock();
    let r = list_unlocked(cwd).into_iter().find(|r| r.id == id).ok_or_else(|| crate::tr!("role.err.gone"))?;
    std::fs::remove_file(dir_of(cwd, &r.scope).join(format!("{id}.json"))).map_err(|e| e.to_string())
}

/// What an agent holding `roles` is told the whole time (again whenever it changes): each role's
/// standing instructions, and the Knowledge items it is pointed to (`name` gives an item's name).
/// Empty without roles.
pub fn standing(roles: &[Role], name: &dyn Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    for r in roles {
        let items: Vec<String> = r.knowledge.iter().filter_map(|id| name(id).map(|n| format!("\"{n}\" (id {id})"))).collect();
        if r.instructions.is_empty() && items.is_empty() {
            continue;
        }
        out.push_str(&format!("As {}{}:\n", r.name, if r.duty.is_empty() { String::new() } else { format!(" ({})", r.duty) }));
        if !r.instructions.is_empty() {
            out.push_str(&format!("{}\n", r.instructions));
        }
        if !items.is_empty() {
            out.push_str(&format!("Knowledge for this role (read with knowledge_read): {}\n", items.join(", ")));
        }
    }
    out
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
    fn roles_allow_what_any_of_them_allows_and_log_what_changed() {
        let cwd = std::env::temp_dir().join(format!("recursiond-test-roleproj-{}", std::process::id()));
        let cwd = cwd.to_string_lossy().to_string();
        let mut rev = save(&cwd, Role { name: "審查".into(), perms: Perms { files: Files::ReadOnly, workflows: false, ..Default::default() }, ..Default::default() }, "project").unwrap();
        assert_eq!(rev.log[0].what, vec!["created"]);
        assert!(save(&cwd, Role { name: "審查".into(), ..Default::default() }, "project").is_err(), "names are one each");
        rev.perms.browser = false;
        rev.perms.off.push("doc_write".into());
        rev.skills.push("review".into());
        rev.instructions = "Cite file:line.".into();
        let rev = save(&cwd, rev, "project").unwrap();
        assert_eq!(rev.log.last().unwrap().what, vec!["instructions", "skill:review:on", "browser:off", "tool:doc_write:off"]);
        let told = standing(&[rev.clone(), Role { name: "x".into(), knowledge: vec!["k1".into(), "gone".into()], ..Default::default() }], &|id| (id == "k1").then(|| "prod DB".into()));
        assert!(told.contains("As 審查") && told.contains("Cite file:line.") && told.contains("\"prod DB\" (id k1)") && !told.contains("gone"), "{told}");
        assert_eq!(list(&cwd).iter().find(|r| r.name == "審查").map(|r| r.id.clone()), Some(rev.id.clone()));
        let build = Role { name: "實作".into(), perms: Perms { files: Files::ReadWrite, ..Default::default() }, ..Default::default() };
        assert!(allows(&[], "workflow_write") && allows(&[rev.clone()], "agent_status"));
        assert!(!allows(&[rev.clone()], "workflow_write") && !allows(&[rev.clone()], "doc_write") && !allows(&[rev.clone()], "browse_open"));
        assert!(allows(&[rev.clone(), build.clone()], "workflow_write"), "any role allowing it is enough");
        assert!(read_only(&[rev.clone()]) && !read_only(&[rev.clone(), build]) && !read_only(&[]));
        remove(&cwd, &rev.id).unwrap();
        assert!(list(&cwd).iter().all(|r| r.id != rev.id));
        let _ = std::fs::remove_dir_all(cwd);
    }
}
