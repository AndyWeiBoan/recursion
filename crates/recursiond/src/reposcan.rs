//! What a downloaded Git repo (repos.rs) holds, sorted into what Recursion uses: Skills, rules
//! (standing instructions), MCP servers, roles (an agent's own instructions) and Knowledge
//! (reference documents). Repos are laid out every which way, so it goes by rules, the first
//! that fits deciding, and says which one did:
//!
//! - known formats, certain: `SKILL.md`, a Claude command, `AGENTS.md`/`CLAUDE.md` and other
//!   tools' rule files, `.mcp.json`, a Claude subagent;
//! - guesses, said to be: a collection (the same file in three folders or more, like
//!   `*/DESIGN.md`), a Markdown file with a name and description up top, documents under `docs/`.
//!
//! The human ticks what to take in (`apply`); a collection can also get an index Skill that lists
//! its documents, for an agent to pick one and read it where the download keeps it.

use crate::library::{self, Kind};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// At most this many files looked at, and this deep.
const FILES_MAX: usize = 5000;
const DEPTH_MAX: usize = 8;
/// A collection: the same file name in at least this many folders.
const COLLECTION_MIN: usize = 3;
/// The most of a document a Knowledge note takes.
const NOTE_MAX: usize = 200_000;

/// One thing found in a repo. Its kind: "skill", "instr" (a repo's own instructions to agents:
/// AGENTS.md, CLAUDE.md), "rule" (other tools' rule files), "mcp", "role" or "know".
#[derive(Debug, Clone, Serialize)]
pub struct Piece {
    /// Inside the repo ("skills/taste", "design-md/stripe/DESIGN.md").
    pub path: String,
    pub kind: &'static str,
    /// Its format is known (else it is a guess).
    pub sure: bool,
    /// Which rule decided (an i18n key's last part: "skill", "command", "agentsMd", "collection"…).
    pub why: &'static str,
    pub name: String,
    pub description: String,
    /// The collection it is part of ("DESIGN.md"), if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// Taken in already.
    pub taken: bool,
    /// What the safety check found (audit.rs), the worst first, and that worst level.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<crate::audit::Finding>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub risk: Option<&'static str>,
    /// What it needs installed before its scripts run ("package.json", "requirements.txt"…).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub deps: Vec<String>,
}

const INSTR_FILES: &[&str] = &["AGENTS.md", "CLAUDE.md", "GEMINI.md"];
const RULE_FILES: &[&str] = &[".cursorrules", ".clinerules", ".windsurfrules"];
const SKIP_DIRS: &[&str] = &[".git", "node_modules", "target", "dist", "build", "vendor", ".venv", "__pycache__", ".next"];
const SKIP_FILES: &[&str] = &["readme.md", "license.md", "license", "contributing.md", "changelog.md", "code_of_conduct.md", "security.md"];

fn walk(root: &Path, d: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > DEPTH_MAX || out.len() >= FILES_MAX {
        return;
    }
    let Ok(rd) = std::fs::read_dir(d) else { return };
    let mut es: Vec<_> = rd.flatten().collect();
    es.sort_by_key(|e| e.file_name());
    for e in es {
        let p = e.path();
        let name = e.file_name().to_string_lossy().to_string();
        let Ok(t) = e.file_type() else { continue };
        if t.is_dir() && !SKIP_DIRS.contains(&name.as_str()) {
            walk(root, &p, depth + 1, out);
        } else if t.is_file() {
            out.push(p);
        }
    }
}

fn rel(root: &Path, p: &Path) -> String {
    p.strip_prefix(root).unwrap_or(p).to_string_lossy().replace('\\', "/")
}

/// A name a library entry can have: letters, digits, - and _.
fn slug(s: &str) -> String {
    let s: String = s.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c.to_ascii_lowercase() } else { '-' }).collect();
    s.trim_matches('-').to_string()
}

/// Sort a repo's download into pieces. `key`: "owner/name".
pub fn scan(key: &str) -> Vec<Piece> {
    let root = crate::repos::dir_of(key);
    let mut files = vec![];
    walk(&root, &root, 0, &mut files);
    let mut out: Vec<Piece> = vec![];
    let mut used: Vec<PathBuf> = vec![];
    let text = |p: &Path| std::fs::read_to_string(p).unwrap_or_default();
    let push = |out: &mut Vec<Piece>, path: String, kind, sure, why, name: String, description: String, group: Option<String>| {
        out.push(Piece { path, kind, sure, why, name, description, group, taken: false, findings: vec![], risk: None, deps: vec![] });
    };

    // Skills: a folder with a SKILL.md (its other files go with it).
    let skill_dirs: Vec<PathBuf> = files.iter().filter(|f| f.file_name().is_some_and(|n| n == "SKILL.md")).filter_map(|f| f.parent().map(Path::to_path_buf)).collect();
    for d in &skill_dirs {
        let f = library::front(&text(&d.join("SKILL.md")));
        let name = f.name.clone().unwrap_or_else(|| d.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| key.rsplit('/').next().unwrap_or(key).to_string()));
        push(&mut out, rel(&root, d), "skill", true, "skill", name, if f.description.is_empty() { library::first_line(&f.body) } else { f.description }, None);
    }
    let in_skill = |p: &Path| skill_dirs.iter().any(|d| p.starts_with(d));

    for f in files.iter().filter(|f| !in_skill(f)) {
        let r = rel(&root, f);
        let name = f.file_name().unwrap_or_default().to_string_lossy().to_string();
        let lower = name.to_lowercase();
        let stem = f.file_stem().unwrap_or_default().to_string_lossy().to_string();
        let md = lower.ends_with(".md") || lower.ends_with(".mdc");
        let piece = if r.contains(".claude/commands/") && md {
            // A Claude slash command: a prompt to run, so a Skill.
            let fr = library::front(&text(f));
            Some(("skill", true, "command", stem.clone(), if fr.description.is_empty() { library::first_line(&fr.body) } else { fr.description }))
        } else if r.contains(".claude/agents/") && md {
            let fr = library::front(&text(f));
            Some(("role", true, "subagent", fr.name.clone().unwrap_or(stem.clone()), fr.description))
        } else if INSTR_FILES.contains(&name.as_str()) {
            // Written for that repo itself, most often: taken in only if the human means to.
            Some(("instr", true, "instrFile", name.clone(), library::first_line(&library::front(&text(f)).body)))
        } else if RULE_FILES.contains(&name.as_str()) || r.ends_with(".github/copilot-instructions.md") {
            Some(("rule", true, "ruleFile", name.clone(), library::first_line(&library::front(&text(f)).body)))
        } else if r.contains(".cursor/rules/") && lower.ends_with(".mdc") {
            let fr = library::front(&text(f));
            Some(("rule", true, "cursorRule", stem.clone(), if fr.description.is_empty() { library::first_line(&fr.body) } else { fr.description }))
        } else if lower == ".mcp.json" || lower == "mcp.json" {
            None // below: one piece a server
        } else {
            None
        };
        if let Some((kind, sure, why, n, d)) = piece {
            push(&mut out, r, kind, sure, why, n, d, None);
            used.push(f.clone());
        } else if lower == ".mcp.json" || lower == "mcp.json" {
            let v: Value = serde_json::from_str(&text(f)).unwrap_or(Value::Null);
            for (n, s) in v["mcpServers"].as_object().cloned().unwrap_or_default() {
                let d = s["command"].as_str().map(|c| format!("{c} {}", s["args"].as_array().map(|a| a.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(" ")).unwrap_or_default())).or_else(|| s["url"].as_str().map(str::to_string)).unwrap_or_default();
                push(&mut out, format!("{r}#{n}"), "mcp", true, "mcpJson", n, d.trim().to_string(), None);
            }
            used.push(f.clone());
        }
    }

    // Collections: the same Markdown file name in three folders or more (*/DESIGN.md).
    let mut by_name: BTreeMap<String, Vec<&PathBuf>> = BTreeMap::new();
    for f in files.iter().filter(|f| !in_skill(f) && !used.contains(f)) {
        let n = f.file_name().unwrap_or_default().to_string_lossy().to_string();
        if n.to_lowercase().ends_with(".md") && !SKIP_FILES.contains(&n.to_lowercase().as_str()) {
            by_name.entry(n).or_default().push(f);
        }
    }
    for (n, fs) in by_name.iter().filter(|(_, fs)| fs.len() >= COLLECTION_MIN) {
        for f in fs {
            let parent = f.parent().and_then(|p| p.file_name()).map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
            push(&mut out, rel(&root, f), "know", false, "collection", parent, library::first_line(&library::front(&text(f)).body), Some(n.clone()));
            used.push((*f).clone());
        }
    }

    // The rest of the Markdown: one with a name and description up top may be a Skill; under
    // docs/, prompts/ or the like, a document.
    for f in files.iter().filter(|f| !in_skill(f) && !used.contains(f)) {
        let r = rel(&root, f);
        let n = f.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
        if !n.ends_with(".md") || SKIP_FILES.contains(&n.as_str()) {
            continue;
        }
        let fr = library::front(&text(f));
        let stem = f.file_stem().unwrap_or_default().to_string_lossy().to_string();
        if fr.name.is_some() && !fr.description.is_empty() {
            push(&mut out, r, "skill", false, "frontmatter", fr.name.clone().unwrap_or(stem), fr.description, None);
        } else if ["docs/", "doc/", "prompts/", "templates/", "guides/", "examples/"].iter().any(|d| r.starts_with(d) || r.contains(&format!("/{d}"))) {
            push(&mut out, r, "know", false, "docsFolder", stem, library::first_line(&fr.body), None);
        }
    }

    // The safety check, and what a Skill needs installed.
    for p in &mut out {
        let (file, server) = p.path.split_once('#').map(|(f, n)| (f.to_string(), Some(n.to_string()))).unwrap_or((p.path.clone(), None));
        let abs = root.join(&file);
        p.findings = match &server {
            Some(n) => {
                let v: Value = serde_json::from_str(&text(&abs)).unwrap_or(Value::Null);
                crate::audit::mcp(&file, n, &v["mcpServers"][n])
            }
            None => crate::audit::check(&root, &abs),
        };
        p.risk = crate::audit::worst(&p.findings);
        if p.kind == "skill" && abs.is_dir() {
            p.deps = ["package.json", "requirements.txt", "pyproject.toml", "Pipfile", "Gemfile", "go.mod", "Cargo.toml"].iter().filter(|f| abs.join(f).is_file()).map(|f| f.to_string()).collect();
        }
    }
    // What is taken in already.
    let skills = library::list(Kind::Skill);
    let rules = library::list(Kind::Rule);
    let notes = crate::knowledge::items();
    for p in &mut out {
        let abs = root.join(p.path.split('#').next().unwrap_or(&p.path)).to_string_lossy().to_string();
        p.taken = match p.kind {
            "skill" if p.why == "command" || p.why == "frontmatter" => skills.iter().any(|s| s.name == own_name(key, p)),
            "skill" => skills.iter().any(|s| s.from == abs),
            "rule" | "instr" => rules.iter().any(|s| s.from == abs),
            "know" => notes.iter().any(|n| n.deleted == 0 && n.tags.contains(&tag(key, &p.path))),
            "mcp" => crate::mcp::Mcps::load().names().contains(&p.name),
            _ => false,
        };
    }
    out
}

/// The library name a piece written here (not copied) takes.
fn own_name(key: &str, p: &Piece) -> String {
    slug(&format!("{}-{}", key.rsplit('/').next().unwrap_or(key), p.name))
}

/// The tag a Knowledge note made from a repo's document carries, to find it again.
fn tag(key: &str, path: &str) -> String {
    format!("repo:{key}:{path}")
}

/// What the human ticked: each piece by its path, to take in or let go.
#[derive(Debug, Deserialize)]
pub struct Pick {
    pub path: String,
    pub on: bool,
}

/// Take in what is ticked and let go of what was taken in and isn't any more; for each collection
/// in `index`, an index Skill too. Returns what was done, for a line to the human.
pub fn apply(key: &str, picks: &[Pick], index: &[String]) -> Result<Value, String> {
    let root = crate::repos::dir_of(key);
    let pieces = scan(key);
    let repo = key.rsplit('/').next().unwrap_or(key);
    let (mut added, mut removed) = (0, 0);
    let meta = crate::knowledge::Meta { by: String::new(), chat: String::new(), reason: format!("from {key}"), approved: false };
    let mut notes_out = vec![];
    // Knowledge taken in and let go of in one go each, after.
    let notes = crate::knowledge::items();
    let mut drop_ids: Vec<String> = vec![];
    for p in &pieces {
        let Some(pick) = picks.iter().find(|x| x.path == p.path) else { continue };
        if pick.on == p.taken {
            continue;
        }
        let abs = root.join(p.path.split('#').next().unwrap_or(&p.path));
        match (p.kind, pick.on) {
            ("skill", true) if p.why == "command" || p.why == "frontmatter" => {
                let fr = library::front(&std::fs::read_to_string(&abs).unwrap_or_default());
                library::write(Kind::Skill, &own_name(key, p), if p.description.is_empty() { &p.name } else { &p.description }, &fr.body, true)?;
            }
            ("skill", true) => {
                library::import(Kind::Skill, &[abs.to_string_lossy().to_string()], false)?;
            }
            ("rule" | "instr", true) => {
                let base = slug(&format!("{repo}-{}", p.name.trim_start_matches('.').trim_end_matches(".md").trim_end_matches(".mdc")));
                library::import_named(Kind::Rule, &[(abs.to_string_lossy().to_string(), Some(base))], false)?;
            }
            ("know", true) => {
                let body: String = std::fs::read_to_string(&abs).unwrap_or_default().chars().take(NOTE_MAX).collect();
                let name = match &p.group {
                    Some(g) => format!("{} · {}", p.name, g.trim_end_matches(".md")),
                    None => p.name.clone(),
                };
                notes_out.push(crate::knowledge::Item { kind: "note".into(), name, group: repo.to_string(), tags: vec![tag(key, &p.path)], body, ..Default::default() });
            }
            // MCP servers are taken in by the caller (`mcp_edit`), into the running list.
            ("skill", false) if p.why == "command" || p.why == "frontmatter" => library::remove(Kind::Skill, &own_name(key, p))?,
            ("skill", false) => {
                let abs = abs.to_string_lossy().to_string();
                if let Some(s) = library::list(Kind::Skill).into_iter().find(|s| s.from == abs) {
                    library::remove(Kind::Skill, &s.name)?;
                }
            }
            ("rule" | "instr", false) => {
                let abs = abs.to_string_lossy().to_string();
                if let Some(s) = library::list(Kind::Rule).into_iter().find(|s| s.from == abs) {
                    library::remove(Kind::Rule, &s.name)?;
                }
            }
            ("know", false) => {
                let t = tag(key, &p.path);
                drop_ids.extend(notes.iter().filter(|n| n.deleted == 0 && n.tags.contains(&t)).map(|n| n.id.clone()));
            }
            _ => continue,
        }
        if pick.on {
            added += 1;
        } else {
            removed += 1;
        }
    }
    let made = if notes_out.is_empty() { vec![] } else { crate::knowledge::create_many(notes_out, &meta)? };
    if !drop_ids.is_empty() {
        crate::knowledge::trash(&drop_ids, &meta)?;
    }
    // Index Skills: each document of the collection on a line, where the download keeps it.
    for g in index {
        let docs: Vec<&Piece> = pieces.iter().filter(|p| p.group.as_deref() == Some(g.as_str())).collect();
        if docs.is_empty() {
            continue;
        }
        let name = slug(&format!("{repo}-{}", g.trim_end_matches(".md")));
        let list = docs.iter().map(|p| format!("- **{}**: {} — `{}`", p.name, if p.description.is_empty() { "—" } else { &p.description }, root.join(&p.path).display())).collect::<Vec<_>>().join("\n");
        let body = format!(
            "# {g} collection from {key}\n\n{} documents, one a folder. When the human wants something made in one of these styles (or asks which fits), pick the closest by its name and line below, read that file whole, and follow it. Say which one you used.\n\n{list}\n",
            docs.len()
        );
        let description = format!("{} {g} documents from {key}: pick one by name and read it before designing in that style", docs.len());
        let fresh = !library::list(Kind::Skill).iter().any(|s| s.name == name);
        library::write(Kind::Skill, &name, &description, &body, fresh)?;
        added += 1;
    }
    Ok(json!({ "added": added, "removed": removed, "notes": made.len() }))
}

/// An MCP server a repo's `.mcp.json` describes (`path`: "<file>#<name>"), to add to the list.
pub fn mcp_edit(key: &str, path: &str) -> Option<(String, crate::mcp::Edit)> {
    let (file, name) = path.split_once('#')?;
    let v: Value = serde_json::from_str(&std::fs::read_to_string(crate::repos::dir_of(key).join(file)).ok()?).ok()?;
    let s = &v["mcpServers"][name];
    let edit = serde_json::from_value(json!({
        "command": s["command"], "args": s["args"].as_array().cloned().unwrap_or_default(), "url": s["url"],
        "env": s["env"].as_object().map(|m| m.iter().map(|(k, v)| (k.clone(), v.as_str().map(str::to_string))).collect::<BTreeMap<_, _>>()).unwrap_or_default(),
    }))
    .ok()?;
    Some((name.to_string(), edit))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_repo_is_sorted_by_its_files() {
        let key = format!("test-{}/scan", std::process::id());
        let root = crate::repos::dir_of(&key);
        let _ = std::fs::remove_dir_all(&root);
        let w = |p: &str, s: &str| {
            let f = root.join(p);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, s).unwrap();
        };
        w("skills/taste/SKILL.md", "---\nname: taste\ndescription: Review a UI\n---\nbody");
        w("skills/taste/ref.md", "# ref");
        w(".claude/commands/ship.md", "Ship it");
        w(".claude/agents/reviewer.md", "---\nname: reviewer\ndescription: Reviews code\n---\nYou review.");
        w("AGENTS.md", "# Use pnpm");
        w(".cursor/rules/react.mdc", "---\ndescription: React rules\n---\nUse hooks");
        w(".mcp.json", r#"{"mcpServers":{"docs":{"command":"npx","args":["-y","docs-mcp"]}}}"#);
        for s in ["stripe", "linear", "vercel"] {
            w(&format!("design-md/{s}/DESIGN.md"), &format!("# {s} style"));
        }
        w("docs/arch.md", "# Architecture");
        w("notes/helper.md", "---\nname: helper\ndescription: Helps\n---\nDo it");
        w("README.md", "# Readme");
        let ps = scan(&key);
        let find = |p: &str| ps.iter().find(|x| x.path == p).map(|x| (x.kind, x.sure, x.why));
        assert_eq!(find("skills/taste"), Some(("skill", true, "skill")));
        assert!(find("skills/taste/ref.md").is_none(), "a Skill's own files go with it");
        assert_eq!(find(".claude/commands/ship.md"), Some(("skill", true, "command")));
        assert_eq!(find(".claude/agents/reviewer.md"), Some(("role", true, "subagent")));
        assert_eq!(find("AGENTS.md"), Some(("instr", true, "instrFile")));
        assert_eq!(find(".cursor/rules/react.mdc"), Some(("rule", true, "cursorRule")));
        assert_eq!(find(".mcp.json#docs"), Some(("mcp", true, "mcpJson")));
        assert_eq!(find("design-md/stripe/DESIGN.md"), Some(("know", false, "collection")));
        assert_eq!(ps.iter().find(|x| x.path == "design-md/stripe/DESIGN.md").and_then(|x| x.group.clone()).as_deref(), Some("DESIGN.md"));
        assert_eq!(find("docs/arch.md"), Some(("know", false, "docsFolder")));
        assert_eq!(find("notes/helper.md"), Some(("skill", false, "frontmatter")));
        assert!(find("README.md").is_none());
        let _ = std::fs::remove_dir_all(&root);
    }
}
