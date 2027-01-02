//! Session documents and the built-in MCP server that lets agents write them.
//!
//! Each agent process gets its own MCP URL (`/mcp/<key>`, see `Hub::mcp_url`), so a tool call
//! knows which chat and which agent it came from without the agent having to say. The server
//! speaks MCP's streamable-HTTP transport in its simplest form: one JSON-RPC POST, one JSON reply.

use crate::i18n::tr;
use crate::model::{Doc, DocKind};
use crate::workspace::now_ms;
use crate::App;
use axum::extract::{Path, State as AxState};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;

const MAX_HTML: usize = 2 * 1024 * 1024;
/// A diagram's drawing is longer than what it was drawn from.
const MAX_KEPT: usize = 8 * 1024 * 1024;

fn dir(session: &str) -> PathBuf {
    crate::home().join("docs").join(session)
}

fn file(session: &str, doc: &str) -> PathBuf {
    dir(session).join(format!("{doc}.html"))
}

/// A diagram's JSON, next to the SVG drawn from it.
fn spec_file(session: &str, doc: &str) -> PathBuf {
    dir(session).join(format!("{doc}.json"))
}

pub fn read(session: &str, doc: &str) -> Option<String> {
    // Ids are ours (alphanumeric), but they also arrive from clients and agents.
    let (id, rev) = edition(doc);
    if !ours(session) || !ours(id) || (rev.is_none() && id != doc) {
        return None;
    }
    std::fs::read_to_string(file(session, doc)).ok()
}

fn ours(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric())
}

/// A document's id, and the edition asked for: `abc@2` is `abc` as it was when the human drew on it.
fn edition(doc: &str) -> (&str, Option<u64>) {
    match doc.split_once('@') {
        Some((id, n)) => (id, n.parse().ok().filter(|r: &u64| r.to_string() == n)),
        None => (doc, None),
    }
}

/// An edition put aside waits this long for the message it is to go with.
const ASIDE: std::time::Duration = std::time::Duration::from_secs(7 * 24 * 3600);

fn aside(session: &str, doc: &str, rev: u64) -> PathBuf {
    dir(session).join(format!("{doc}@{rev}.tmp"))
}

/// Puts the edition the human drew on aside, as they saw it: the next one is written over it. It is
/// kept once a message with it is sent (`settle`), and gone after a while if none is.
pub fn keep(session: &str, doc: &str, rev: u64, html: &str) -> Result<(), String> {
    if !ours(session) || !ours(doc) {
        return Err(crate::i18n::t("err.noDoc"));
    }
    if html.len() > MAX_KEPT {
        return Err(crate::i18n::t("image.err.big"));
    }
    for f in std::fs::read_dir(dir(session)).into_iter().flatten().flatten() {
        let old = || f.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|t| t > ASIDE);
        if f.file_name().to_string_lossy().split_once('@').is_some_and(|(_, n)| n.ends_with(".tmp")) && old() {
            let _ = std::fs::remove_file(f.path());
        }
    }
    if file(session, &format!("{doc}@{rev}")).exists() {
        return Ok(());
    }
    std::fs::create_dir_all(dir(session)).and_then(|_| std::fs::write(aside(session, doc, rev), html)).map_err(|e| e.to_string())
}

/// A message with it is sent: it is kept with the document. Whether it is there.
pub fn settle(session: &str, doc: &str, rev: u64) -> bool {
    if !ours(session) || !ours(doc) {
        return false;
    }
    let to = file(session, &format!("{doc}@{rev}"));
    to.exists() || std::fs::rename(aside(session, doc, rev), to).is_ok()
}

pub fn delete_session(session: &str) {
    let _ = std::fs::remove_dir_all(dir(session));
}

/// A session's docs join another session's (a closed session reopened into one on its folder).
pub fn move_session(from: &str, to: &str) {
    let Ok(files) = std::fs::read_dir(dir(from)) else { return };
    let _ = std::fs::create_dir_all(dir(to));
    for f in files.flatten() {
        let _ = std::fs::rename(f.path(), dir(to).join(f.file_name()));
    }
    let _ = std::fs::remove_dir(dir(from));
}

/// Tools sent whole, never deferred behind Claude's tool search.
const ALWAYS_LOADED: &[&str] = &["chat_read", "file_share", "doc_write", "todo_update"];

fn tools() -> Value {
    let mut all = doc_tools();
    all.as_array_mut().unwrap().push(crate::canvas::tool());
    all.as_array_mut().unwrap().push(crate::canvas::draw_tool());
    all.as_array_mut().unwrap().extend(crate::browse::tools());
    all.as_array_mut().unwrap().extend(crate::termtool::tools());
    all.as_array_mut().unwrap().extend(crate::agents::poll_tools().as_array().unwrap().clone());
    all.as_array_mut().unwrap().extend(crate::agents::todo_tools().as_array().unwrap().clone());
    all.as_array_mut().unwrap().extend(crate::agents::master::tools().as_array().unwrap().clone());
    all.as_array_mut().unwrap().extend(crate::agents::project::tools().as_array().unwrap().clone());
    if crate::agenttools::on("recursion.todo_update") {
        all.as_array_mut().unwrap().extend(crate::agents::progress_tools().as_array().unwrap().clone());
    }
    all.as_array_mut().unwrap().extend(crate::agents::chat_tools().as_array().unwrap().clone());
    all.as_array_mut().unwrap().extend(crate::agents::recap_tools().as_array().unwrap().clone());
    all.as_array_mut().unwrap().extend(crate::agents::decide::wiki_tools().as_array().unwrap().clone());
    all.as_array_mut().unwrap().extend(crate::agents::catalog::tools().as_array().unwrap().clone());
    all.as_array_mut().unwrap().extend(crate::knowledge::tools().as_array().unwrap().clone());
    all.as_array_mut().unwrap().extend(crate::memory::tools().as_array().unwrap().clone());
    all.as_array_mut().unwrap().extend(spell_tools().as_array().unwrap().clone());
    all
}

/// The human's spells, for agents to read and keep up (`spell_*`).
fn spell_tools() -> Value {
    json!([
        {
            "name": "spell_list",
            "description": "List the human's spells: prompts they keep and cast on a message (the composer's menu, or /name), said to you after it. Shared by every chat.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "spell_write",
            "description": "Add a spell for the human, or change one (by its name): its name (its /command, no spaces) and its prompt, written to the agents in the first person as the human (\"Answer with…\", \"Show me…\"). Only when the human asks for it. A spell that does something of its own (Swarm) takes a new name only. The human sees the change in Settings › Spells at once.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "name": { "type": "string", "description": "The spell's name; an existing one changes it, a new one adds it" },
                    "prompt": { "type": "string", "description": "What it says to the agents (for a new spell, or to change it)" },
                    "rename": { "type": "string", "description": "A new name for it" },
                    "hidden": { "type": "boolean", "description": "Out of the composer's menu (kept), or back in it" }
                },
                "required": ["name"]
            }
        },
        {
            "name": "spell_delete",
            "description": "Delete one of the human's spells, by name. Only when the human asks for it. Swarm can only be hidden (spell_write hidden: true).",
            "inputSchema": { "type": "object", "properties": { "name": { "type": "string" } }, "required": ["name"] }
        }
    ])
}

fn doc_tools() -> Value {
    json!([
        {
            "name": "doc_write",
            "description": "Save an HTML document to this chat's session and show it to the human as a card that opens in its own panel. \
Use it for anything long or visual: reports, big tables, comparisons, diagrams (inline SVG, or Mermaid from a CDN), dashboards, \
interactive explainers. Write one complete, self-contained HTML page; scripts and CDN libraries are allowed. \
Not for handing over a file (a CSV, a spreadsheet, a PDF): save the file in the project and call `file_share` instead. \
Pass `id` to replace an existing document (same card, updated content) instead of creating a new one. \
The page can talk back: `recursion.reply(data)` sends `data` (string or JSON) to you as the human's next message, \
so send only what the human chose or entered (e.g. {\"database\": \"SQLite\"}), not your own text; you answer after it arrives. \
`recursion.sendPrompt(text)` posts `text` to the whole chat as the human. Call them from a button or form submit, \
e.g. to collect choices or answers from a form you designed. \
Keep your chat reply short and point to the document. \
For architecture, workflow or sequence diagrams use diagram_write instead.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "title": { "type": "string", "description": "Short title shown on the card and panel" },
                    "html": { "type": "string", "description": "A complete HTML document" },
                    "file": { "type": "string", "description": "Path of an HTML file to show instead of `html` (absolute, or relative to the chat's folder)" },
                    "id": { "type": "string", "description": "Existing document id to replace; omit to create a new one" }
                },
                "required": ["title"]
            }
        },
        {
            "name": "diagram_write",
            "description": crate::diagram::GUIDE,
            "inputSchema": {
                "type": "object",
                "properties": {
                    "title": { "type": "string", "description": "Short title shown on the card and panel" },
                    "diagram": { "type": "object", "description": "The diagram as JSON: `type` plus its boxes and lines (see the description)" },
                    "id": { "type": "string", "description": "Existing diagram id to replace; omit to create a new one" }
                },
                "required": ["title", "diagram"]
            }
        },
        {
            "name": "doc_read",
            "description": "Read a document in this session (yours or another agent's): the HTML of a page, or the JSON of a diagram.",
            "inputSchema": {
                "type": "object",
                "properties": { "id": { "type": "string" } },
                "required": ["id"]
            }
        },
        {
            "name": "doc_list",
            "description": "List the documents in this session: id, title, last author.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "file_share",
            "description": "Give the human a file of the project (a CSV, a spreadsheet, a PDF, a picture, any file you made or found): \
it goes into the chat's materials as a card, and opens in the app's own viewer (a CSV as a table they can sort, with its raw text a click away). \
Save the file in the project first, then share its path. Use this rather than writing a document that only shows or wraps a file's contents. \
A picture (png, jpg, gif, webp, svg) you share also shows in the chat under your reply, several side by side; share each one you want seen. \
A video (mp4, webm) plays in the chat the same way, and a sound (mp3, m4a, wav, ogg) gets a player with its wave: when showing how something is used or how an idea works says it better than text, \
record it (screenshots of a page taken in a loop, or frames of an animation) and put the frames together with ffmpeg as H.264 MP4 \
(`-c:v libx264` or, where that is missing, `libopenh264`; `-pix_fmt yuv420p -movflags +faststart`, `-framerate` the frames you took a second). \
Keep logins, keys and private windows out of what you record.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "The file's path, relative to the project folder (or absolute inside it)" },
                    "title": { "type": "string", "description": "What to call it on the card; the file's name if left out" }
                },
                "required": ["path"]
            }
        }
    ])
}

fn text(t: impl Into<String>, is_error: bool) -> Value {
    json!({ "content": [{ "type": "text", "text": t.into() }], "isError": is_error })
}

impl App {
    async fn call_tool(&self, panel: &str, member: &str, alias: &str, name: &str, args: &Value) -> Value {
        if name == "canvas_draw" {
            return match crate::canvas::draw(&self.hub, panel, member, alias, args).await {
                Ok(msg) => text(msg, false),
                Err(e) => text(e, true),
            };
        }
        if name == "canvas_read" {
            return crate::canvas::content(panel, args).unwrap_or_else(|e| text(e, true));
        }
        if name.starts_with("browse_") {
            return self.browse(panel, member, name, args).await;
        }
        if name == "file_open" {
            return match self.file_tool(panel, member, args) {
                Ok(t) => text(t, false),
                Err(e) => text(e, true),
            };
        }
        if name == "terminal_open" {
            return match self.terminal_tool(panel, member, args) {
                Ok(t) => text(t, false),
                Err(e) => text(e, true),
            };
        }
        // Project mode's own tools go where the task tools do (its one list: a tool added there is reached).
        if name.starts_with("task_") || crate::agents::project::is_own(name) {
            return match self.hub.todo_tool(panel, member, name, args) {
                Ok(t) => text(t, false),
                Err(e) => text(e, true),
            };
        }
        if crate::agents::master::is_own(name) {
            return match self.hub.master_tool(panel, member, name, args).await {
                Ok(t) => text(t, false),
                Err(e) => text(e, true),
            };
        }
        if name == "recap_write" {
            return match self.hub.recap_tool(panel, member, args) {
                Ok(t) => text(t, false),
                Err(e) => text(e, true),
            };
        }
        if name == "memory_search" {
            return match self.hub.memory_search(panel, member, args) {
                Ok(t) => text(t, false),
                Err(e) => text(e, true),
            };
        }
        if name == "wiki_read" {
            return match self.hub.wiki_tool(panel, member, args) {
                Ok(t) => text(t, false),
                Err(e) => text(e, true),
            };
        }
        if name == "chat_read" {
            return match self.chat_read(panel, member, args) {
                Ok(t) => text(t, false),
                Err(e) => text(e, true),
            };
        }
        if name.starts_with("knowledge_") || name == "lesson_write" {
            return match self.knowledge_tool(panel, member, alias, name, args) {
                Ok(t) => text(t, false),
                Err(e) => text(e, true),
            };
        }
        if name.starts_with("spell_") {
            return match self.spell_tool(name, args) {
                Ok(t) => text(t, false),
                Err(e) => text(e, true),
            };
        }
        // Off in Settings: it leaves the tool list of agents started from then on; one already
        // working keeps it till it restarts (as the page says), so its list doesn't break midway.
        if name == "todo_update" {
            return match self.hub.todo_list_tool(panel, member, args) {
                Ok(t) => text(t, false),
                Err(e) => text(e, true),
            };
        }
        if name.starts_with("poll_") {
            return match self.hub.poll_tool(panel, member, name, args) {
                Ok(t) => text(t, false),
                Err(e) => text(e, true),
            };
        }
        if name == "file_share" {
            let path = args["path"].as_str().unwrap_or("").trim().to_string();
            // One working in its own copy of the project names files as they are there.
            let home = self.state.lock().unwrap().panel_cwd(panel).unwrap_or_default();
            let path = crate::files::from_copy(&home, &self.hub.work_dir(panel, member, &home), &path);
            return match self.usable_file(panel, &path) {
                Some(full) if full.is_file() => {
                    let title = args["title"].as_str().filter(|t| !t.trim().is_empty()).map(str::to_string).unwrap_or_else(|| full.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or(path.clone()));
                    self.hub.record_artifact(panel, crate::workspace::ArtifactKind::File, &path, &title, member);
                    text(format!("Shared `{path}` in the chat's materials as \"{title}\"."), false)
                }
                Some(_) => text(format!("`{path}` is not a file."), true),
                None => text(format!("`{path}` is not a file of this project (or one the human gave this chat)."), true),
            };
        }
        let Some(session) = self.state.lock().unwrap().session_of_panel(panel).map(|s| s.id.clone()) else {
            return text("This chat is no longer open.", true);
        };
        let docs: Vec<Doc> = self.state.lock().unwrap().sessions.iter().find(|s| s.id == session).map(|s| s.docs.clone()).unwrap_or_default();
        match name {
            "doc_list" => {
                if docs.is_empty() {
                    return text("No documents yet.", false);
                }
                text(
                    docs.iter()
                        .map(|d| format!("{} — {}{} (by @{}, rev {})", d.id, d.title, if d.kind == DocKind::Diagram { " [diagram]" } else { "" }, d.author, d.rev))
                        .collect::<Vec<_>>()
                        .join("\n"),
                    false,
                )
            }
            "doc_read" => {
                let id = args["id"].as_str().unwrap_or("");
                // A diagram is read as the JSON it was drawn from: that's what an agent edits.
                if docs.iter().any(|d| d.id == id && d.kind == DocKind::Diagram) {
                    return match std::fs::read_to_string(spec_file(&session, id)) {
                        Ok(spec) => text(format!("Diagram `{id}` (edit this JSON and pass it to diagram_write with id \"{id}\"):\n{spec}"), false),
                        Err(_) => text(format!("Diagram `{id}` has no saved JSON."), true),
                    };
                }
                match docs.iter().any(|d| d.id == edition(id).0).then(|| read(&session, id)).flatten() {
                    Some(html) => text(html, false),
                    None => text(format!("No document with id `{id}`. Use doc_list to see what exists."), true),
                }
            }
            "doc_write" => {
                let title = args["title"].as_str().unwrap_or("").trim().to_string();
                // A file the agent made (archify and the like), or the HTML itself.
                let from_file = match args["file"].as_str().map(str::trim).filter(|f| !f.is_empty()) {
                    Some(f) => {
                        let cwd = self.state.lock().unwrap().panel_cwd(panel).unwrap_or_default();
                        let cwd = self.hub.work_dir(panel, member, &cwd);
                        let path = std::path::Path::new(&cwd).join(f);
                        if !matches!(path.extension().and_then(|e| e.to_str()), Some("html" | "htm")) {
                            return text("`file` must be an .html file.", true);
                        }
                        match std::fs::read_to_string(&path) {
                            Ok(h) => Some(h),
                            Err(e) => return text(format!("Could not read {}: {e}", path.display()), true),
                        }
                    }
                    None => None,
                };
                let html = from_file.as_deref().unwrap_or_else(|| args["html"].as_str().unwrap_or(""));
                if title.is_empty() || html.trim().is_empty() {
                    return text("`title` and either `html` or `file` are required.", true);
                }
                // A document named like a data file is a file being handed over: that is file_share's.
                let ext = title.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
                if matches!(ext.as_str(), "csv" | "tsv" | "xlsx" | "xls" | "pdf" | "json" | "txt" | "parquet") {
                    return text(format!("Not saved: \"{title}\" is a file, not a document. Save the file in the project and call `file_share` with its path; the human opens it in the app's own viewer (a CSV as a sortable table)."), true);
                }
                if html.len() > MAX_HTML {
                    return text(format!("Document too large ({} bytes, max {MAX_HTML}).", html.len()), true);
                }
                let id = args["id"].as_str().filter(|s| !s.is_empty());
                match self.save_doc(&session, &docs, panel, member, alias, id, DocKind::Html, title, html, None) {
                    Ok((doc, created)) => text(
                        format!(
                            "{} document `{}` (rev {}). The human sees it as a card in the chat and in its Materials, and opens it from there. \
To revise it, call doc_write again with id \"{}\".",
                            if created { "Created" } else { "Updated" },
                            doc.id,
                            doc.rev,
                            doc.id
                        ),
                        false,
                    ),
                    Err(e) => text(e, true),
                }
            }
            "diagram_write" => {
                let title = args["title"].as_str().unwrap_or("").trim().to_string();
                if title.is_empty() {
                    return text("`title` is required.", true);
                }
                // Some clients send the object as a JSON string.
                let spec = match &args["diagram"] {
                    Value::String(s) => serde_json::from_str(s).unwrap_or(Value::Null),
                    v => v.clone(),
                };
                let drawn = match crate::diagram::render(&spec) {
                    Ok(d) => d,
                    Err(problems) => return text(format!("Not drawn; fix these and call again:\n- {}", problems.join("\n- ")), true),
                };
                let id = args["id"].as_str().filter(|s| !s.is_empty());
                let pretty = serde_json::to_string_pretty(&spec).unwrap_or_default();
                match self.save_doc(&session, &docs, panel, member, alias, id, DocKind::Diagram, title, &drawn.svg, Some(&pretty)) {
                    Ok((doc, created)) => {
                        let mut t = format!(
                            "{} diagram `{}` (rev {}); the human sees it as a card in the chat and opens it from there. To change it, call diagram_write again with id \"{}\".",
                            if created { "Created" } else { "Updated" },
                            doc.id,
                            doc.rev,
                            doc.id
                        );
                        if !drawn.warnings.is_empty() {
                            t += &format!("\nIt was drawn, but has layout problems worth fixing:\n- {}", drawn.warnings.join("\n- "));
                        }
                        text(t, false)
                    }
                    Err(e) => text(e, true),
                }
            }
            _ => text(format!("Unknown tool {name}"), true),
        }
    }

    /// Saves a new or revised document and posts its card. Nothing opens: the human opens it from
    /// the card or the chat's Materials when they want to.
    #[allow(clippy::too_many_arguments)]
    /// The `spell_*` tools: the human's spells, kept in the state like their Settings change them.
    fn spell_tool(&self, name: &str, args: &Value) -> Result<String, String> {
        use crate::model::Spell;
        let arg = |k: &str| args[k].as_str().map(str::trim).filter(|v| !v.is_empty()).map(str::to_string);
        let line = |s: &Spell| format!("/{}{}: {}", s.name, if s.hidden { " (hidden)" } else { "" }, if s.action.is_some() { "(does something of its own with what was typed, not a prompt)".to_string() } else { s.prompt.clone() });
        let mut st = self.state.lock().unwrap();
        let list = st.spells.get_or_insert_with(Vec::new);
        let named = arg("name").map(|n| n.trim_start_matches('/').to_string());
        let at = named.as_ref().and_then(|n| list.iter().position(|s| s.name.eq_ignore_ascii_case(n)));
        let out = match name {
            "spell_list" => return Ok({
                // Not those for what is gone: their tools are no longer there.
                let live: Vec<String> = list.iter().filter(|s| s.id != "workflow" && s.action.as_deref() != Some("debate")).map(line).collect();
                if live.is_empty() { "No spells yet.".into() } else { live.join("\n") }
            }),
            "spell_write" => {
                let n = named.ok_or("Give the spell's `name`.")?;
                let mut s = match at {
                    Some(i) => list[i].clone(),
                    None => Spell { id: crate::model::new_id(), name: n.clone(), prompt: String::new(), desc: String::new(), action: None, hidden: false },
                };
                if let Some(p) = arg("prompt") {
                    if s.action.is_some() {
                        return Err(format!("/{} does something of its own: it has no prompt to change, only its name.", s.name));
                    }
                    s.prompt = p;
                }
                if let Some(r) = arg("rename") {
                    s.name = r.trim_start_matches('/').to_string();
                }
                if let Some(h) = args["hidden"].as_bool() {
                    s.hidden = h;
                }
                if s.name.contains(char::is_whitespace) {
                    return Err("A spell's name is its /command: no spaces.".into());
                }
                if list.iter().enumerate().any(|(i, x)| Some(i) != at && x.name.eq_ignore_ascii_case(&s.name)) {
                    return Err(format!("There is a /{} already.", s.name));
                }
                if s.action.is_none() && s.prompt.is_empty() {
                    return Err("Give it a `prompt`: what it says to the agents.".into());
                }
                let said = format!("{} {}", if at.is_some() { "Changed" } else { "Added" }, line(&s));
                match at {
                    Some(i) => list[i] = s,
                    None => list.push(s),
                }
                said
            }
            "spell_delete" => {
                let i = at.ok_or_else(|| format!("No spell /{}. spell_list shows them.", named.unwrap_or_default()))?;
                if list[i].action.is_some() {
                    return Err(format!("/{} can't be deleted, only hidden (spell_write with hidden: true).", list[i].name));
                }
                format!("Deleted /{}.", list.remove(i).name)
            }
            _ => return Err(format!("Unknown tool {name}")),
        };
        let cleaned = Spell::clean(std::mem::take(list));
        *list = cleaned;
        drop(st);
        self.mark_changed();
        Ok(out)
    }

    fn save_doc(&self, session: &str, docs: &[Doc], panel: &str, member: &str, alias: &str, id: Option<&str>, kind: DocKind, title: String, content: &str, spec: Option<&str>) -> Result<(Doc, bool), String> {
        if let Some(id) = id {
            if !docs.iter().any(|d| d.id == id) {
                return Err(format!("No document with id `{id}`. Omit `id` to create a new one."));
            }
        }
        let (doc, created) = self.state.lock().unwrap().write_doc(session, id, kind, title, alias.to_string(), panel, member, now_ms()).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(dir(session)).map_err(|e| format!("Could not save: {e}"))?;
        std::fs::write(file(session, &doc.id), content).map_err(|e| format!("Could not save: {e}"))?;
        match spec {
            Some(s) => std::fs::write(spec_file(session, &doc.id), s).map_err(|e| format!("Could not save: {e}"))?,
            None => {
                let _ = std::fs::remove_file(spec_file(session, &doc.id));
            }
        }
        self.mark_changed();
        self.hub.post_doc(panel, member, &doc, !created);
        let art = if kind == DocKind::Diagram { crate::workspace::ArtifactKind::Diagram } else { crate::workspace::ArtifactKind::Doc };
        self.hub.record_artifact(panel, art, &doc.id, &doc.title, member);
        Ok((doc, created))
    }

    async fn rpc(&self, panel: &str, member: &str, alias: &str, req: &Value) -> Option<Value> {
        let id = req.get("id")?.clone(); // notifications get no reply
        let params = &req["params"];
        let result = match req["method"].as_str().unwrap_or("") {
            "initialize" => json!({
                "protocolVersion": params["protocolVersion"].as_str().unwrap_or("2025-06-18"),
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "recursion", "version": env!("CARGO_PKG_VERSION") }
            }),
            "ping" => json!({}),
            // Only what its roles let it use (roles.rs); asked anyway, said no.
            "tools/list" => {
                let all = tools();
                let shown: Vec<&Value> = all.as_array().map(|a| a.iter().filter(|t| self.hub.tool_allowed(panel, member, t["name"].as_str().unwrap_or("")) && self.hub.master_tool_shown(panel, member, t["name"].as_str().unwrap_or(""))).collect()).unwrap_or_default();
                // The few used in most turns come with their schemas: behind Claude's tool search an
                // agent knew only their names, and gave a picture as a link instead of sharing it.
                let shown: Vec<Value> = shown.into_iter().map(|t| if ALWAYS_LOADED.contains(&t["name"].as_str().unwrap_or("")) { let mut t = t.clone(); t["_meta"] = json!({ "anthropic/alwaysLoad": true }); t } else { t.clone() }).collect();
                json!({ "tools": shown })
            }
            "tools/call" => {
                let name = params["name"].as_str().unwrap_or("");
                if let Some(no) = self.hub.not_while_held(panel, member, name) {
                    text(no, true)
                } else if self.hub.tool_allowed(panel, member, name) {
                    self.call_tool(panel, member, alias, name, &params["arguments"]).await
                } else {
                    text(format!("Your roles in this chat don't let you use {name}; only the human can change that."), true)
                }
            }
            m => return Some(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": format!("method not found: {m}") } })),
        };
        Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }))
    }
}

const MAX_PAGE_MESSAGE: usize = 8000;
const PAGE_MESSAGE_GAP: std::time::Duration = std::time::Duration::from_secs(2);

impl App {
    /// A doc page called `recursion.reply` / `recursion.sendPrompt`. It is posted as the human
    /// (the human clicked something in it), labelled with the doc, so nothing happens unseen.
    pub async fn doc_action(&self, session: &str, doc: &str, action: &str, data: &str) -> Result<(), String> {
        let (d, cwd) = {
            let st = self.state.lock().unwrap();
            let s = st.sessions.iter().find(|s| s.id == session).ok_or_else(|| tr!("err.noSession"))?;
            let d = s.docs.iter().find(|d| d.id == doc).cloned().ok_or_else(|| tr!("err.noDoc"))?;
            let cwd = st.panel_cwd(&d.chat).unwrap_or_else(|| s.cwd.clone());
            (d, cwd)
        };
        // A page script could loop; one message per doc every couple of seconds is plenty for clicks.
        {
            let mut last = self.doc_last.lock().unwrap();
            let now = std::time::Instant::now();
            if last.get(doc).is_some_and(|t| now.duration_since(*t) < PAGE_MESSAGE_GAP) {
                return Err(tr!("doc.tooFast", title = d.title));
            }
            last.insert(doc.to_string(), now);
        }
        let data = data.trim();
        if data.is_empty() {
            return Ok(());
        }
        if data.chars().count() > MAX_PAGE_MESSAGE {
            return Err(tr!("doc.tooLong", title = d.title, max = MAX_PAGE_MESSAGE));
        }
        let chat_alive = self.state.lock().unwrap().panels.get(&d.chat).is_some_and(|p| p.kind == crate::model::PanelKind::Workspace);
        if !chat_alive {
            return Err(tr!("doc.chatGone", title = d.title));
        }
        let body = if data.contains('\n') || data.starts_with('{') || data.starts_with('[') { format!("```\n{data}\n```") } else { data.to_string() };
        let text = match action {
            "reply" => {
                // To whoever wrote it, under their current name; everyone if they left.
                let to = self.hub.alias_of(&d.chat, &d.member).map(|a| format!("@{a} ")).unwrap_or_default();
                format!("{to}{}\n{body}", tr!("doc.fromDoc", title = d.title))
            }
            "prompt" => format!("{}\n{body}", tr!("doc.fromDoc", title = d.title)),
            other => return Err(format!("Unknown document action: {other}")),
        };
        let via = crate::workspace::DocVia { doc: d.id.clone(), title: d.title.clone(), data: data.to_string() };
        self.hub.send(&d.chat, text, cwd, Some(via), None, None, vec![], vec![], vec![], None, vec![], vec![], &[]).await
    }
}

pub async fn mcp(AxState(app): AxState<Arc<App>>, Path(key): Path<String>, body: String) -> Response {
    let Some((panel, member, alias)) = app.hub.mcp_caller(&key) else {
        return (StatusCode::NOT_FOUND, "unknown MCP key").into_response();
    };
    tracing::debug!(%alias, body = %body.chars().take(300).collect::<String>(), "mcp request");
    let Ok(req) = serde_json::from_str::<Value>(&body) else {
        return (StatusCode::BAD_REQUEST, "bad JSON").into_response();
    };
    let reply = match &req {
        Value::Array(batch) => {
            let mut out = vec![];
            for r in batch {
                out.extend(app.rpc(&panel, &member, &alias, r).await);
            }
            (!out.is_empty()).then(|| Value::Array(out))
        }
        r => app.rpc(&panel, &member, &alias, r).await,
    };
    match reply {
        Some(v) => Json(v).into_response(),
        None => StatusCode::ACCEPTED.into_response(),
    }
}

/// No server-initiated stream: GET (SSE) is not offered.
pub async fn mcp_get() -> StatusCode {
    tracing::debug!("mcp GET (no SSE offered)");
    StatusCode::METHOD_NOT_ALLOWED
}

impl App {
    /// `chat_read`: this chat; or, for an agent of a workflow run, the other chats its run may
    /// read (`chats` lists them, `chat` reads one, `recaps` its recaps' summaries).
    fn chat_read(&self, panel: &str, member: &str, args: &Value) -> Result<String, String> {
        let sources = self.hub.run_sources(panel, member);
        let chats = || -> Vec<(String, String, String)> {
            let st = self.state.lock().unwrap();
            let mut out: Vec<(String, String, String)> = st
                .sessions
                .iter()
                .flat_map(|s| s.windows.iter().flat_map(|w| w.panel_ids()).map(move |p| (p, s.name.clone())))
                .filter_map(|(p, project)| st.panels.get(&p).filter(|x| x.kind == crate::model::PanelKind::Workspace).map(|x| (p.clone(), x.title.clone(), project)))
                .filter(|(p, _, _)| p != panel && sources.as_ref().is_some_and(|s| s.allows(p)))
                .collect();
            out.sort_by(|a, b| a.2.cmp(&b.2).then(a.1.cmp(&b.1)));
            out
        };
        if args["chats"].as_bool() == Some(true) {
            if sources.is_none() {
                return Err("Only an agent of a workflow run that may read other chats lists them.".into());
            }
            let list = chats();
            if list.is_empty() {
                return Ok("No other chats to read.".into());
            }
            return Ok(list.iter().map(|(id, title, project)| format!("- {id}: {} (project {project})", if title.is_empty() { "(untitled chat)" } else { title })).collect::<Vec<_>>().join("\n"));
        }
        let other = args["chat"].as_str().map(str::trim).filter(|c| !c.is_empty() && *c != panel);
        let at = match other {
            None => panel.to_string(),
            Some(c) => {
                if !chats().iter().any(|(id, _, _)| id == c) {
                    return Err(format!("Chat {c} isn't one this run may read (chat_read with chats=true lists them)."));
                }
                c.to_string()
            }
        };
        if args["recaps"].as_bool() == Some(true) {
            return Ok(self.hub.recap_summaries(&at).unwrap_or_else(|| "This chat has no recaps.".into()));
        }
        let (out, seen) = self.hub.chat_read_seen(&at, args)?;
        // A few messages looked up in its own chat, as they came back: the Wiki's decisions made at them were opened.
        if other.is_none() {
            self.hub.decisions_opened(panel, member, &seen);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_edition_is_asked_for_by_its_number() {
        assert_eq!(edition("abc@12"), ("abc", Some(12)));
        assert_eq!(edition("abc"), ("abc", None));
        for bad in ["abc@", "abc@+1", "abc@1/../x", "@1", "../abc", "a@01"] {
            assert!(read("s", bad).is_none(), "{bad}");
        }
        assert!(keep("s", "a/b", 1, "x").is_err() && keep("..", "a", 1, "x").is_err() && !settle("s", "../a", 1));
    }

    #[test]
    fn an_edition_is_kept_once_it_is_sent() {
        let s = format!("keep{}", crate::model::new_id().replace(|c: char| !c.is_ascii_alphanumeric(), ""));
        keep(&s, "abc", 1, "one").unwrap();
        assert!(read(&s, "abc@1").is_none(), "only put aside");
        assert!(settle(&s, "abc", 1) && read(&s, "abc@1").as_deref() == Some("one"));
        // Drawn on again, it is what it was.
        keep(&s, "abc", 1, "other").unwrap();
        assert!(settle(&s, "abc", 1) && read(&s, "abc@1").as_deref() == Some("one"));
        assert!(!settle(&s, "abc", 2));
        // One never sent goes after a while.
        keep(&s, "abc", 3, "three").unwrap();
        let old = std::fs::File::options().write(true).open(aside(&s, "abc", 3)).unwrap();
        old.set_modified(std::time::SystemTime::now() - ASIDE - std::time::Duration::from_secs(9)).unwrap();
        keep(&s, "abc", 4, "four").unwrap();
        assert!(!aside(&s, "abc", 3).exists() && aside(&s, "abc", 4).exists());
        delete_session(&s);
    }
}
