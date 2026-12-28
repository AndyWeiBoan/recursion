//! The `terminal_open` MCP tool: an agent opens a terminal in a tab of its own, where the human
//! sees it, and runs a command there (most often an editor at a line: `nvim +206 -- ui/src/App.tsx`).
//! Only in the chat's own place: its project's folder (or a folder in it), or Home for a chat in
//! Home; never another project's, never outside.

use crate::App;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

pub fn tools() -> Vec<Value> {
    vec![
        json!({
            "name": "file_open",
            "description": "Open files of this chat's project at a line, for the human to look at: in Neovim (a new terminal tab) or in VS Code \
(the project as its workspace), the one they asked for (Neovim if they didn't say). Use it when the human asks to open or be shown a file or a \
line, never an editor in your own shell. Only files inside the project (Home's, for a chat in Home).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "editor": { "type": "string", "enum": ["nvim", "vscode"], "description": "Where to open them (default nvim)" },
                    "files": { "type": "array", "description": "One or more, the first shown first", "items": { "type": "object", "properties": {
                        "path": { "type": "string", "description": "Relative to the project folder (or absolute inside it)" },
                        "line": { "type": "integer", "description": "The line to show (default 1)" }
                    }, "required": ["path"] } }
                },
                "required": ["files"]
            }
        }),
        json!({
        "name": "terminal_open",
        "description": "Open a terminal in a tab of its own beside the chat's, where the human sees it and can type, and run a command in it. Use it (never your own \
shell, where an editor is unseen and never returns) when the human asks to open a file in an editor or to be shown something in a terminal, e.g. a file at a line: command \"nvim +206 -- ui/src/App.tsx\" (or the editor the human \
named: \"code -g ui/src/App.tsx:206\"). It opens in this chat's project folder (Home's, for a chat in Home), or a folder inside it given as \
`cwd`; nowhere else. Each call opens a new terminal; the human closes it when done. Don't use it to run your own work (use your shell for that).",
        "inputSchema": {
            "type": "object",
            "properties": {
                "command": { "type": "string", "description": "What to run in it (typed into the shell for the human to see); none: just a shell" },
                "cwd": { "type": "string", "description": "A folder inside the project to start in, relative to it (default: the project folder)" },
                "title": { "type": "string", "description": "The terminal's name on its tab, e.g. \"App.tsx:206\"" }
            }
        }
    }),
    ]
}

/// `dir` inside `root` (relative or absolute), as it really is (links followed): else why not.
fn inside(root: &Path, dir: &str) -> Result<PathBuf, String> {
    let root = root.canonicalize().map_err(|e| format!("The project folder can't be read: {e}"))?;
    let want = if dir.trim().is_empty() { root.clone() } else { root.join(dir.trim()) };
    let real = want.canonicalize().map_err(|_| format!("No folder {} in this project.", want.display()))?;
    if !real.starts_with(&root) || !real.is_dir() {
        return Err(format!("A terminal opens only in this chat's project folder ({}) or a folder inside it.", root.display()));
    }
    Ok(real)
}

/// A path as the shell reads it, quoted where it needs to be.
fn quote(p: &Path) -> String {
    let s = p.to_string_lossy();
    if s.chars().all(|c| c.is_alphanumeric() || "/._-+,:@%".contains(c)) { s.to_string() } else { format!("'{}'", s.replace('\'', "'\\''")) }
}

/// A file inside `root` (relative or absolute), as it really is: else why not.
fn file_inside(root: &Path, file: &str) -> Result<PathBuf, String> {
    let root = root.canonicalize().map_err(|e| format!("The project folder can't be read: {e}"))?;
    let real = root.join(file.trim()).canonicalize().map_err(|_| format!("No file {file} in this project."))?;
    if !real.starts_with(&root) || !real.is_file() {
        return Err(format!("Only files inside this chat's project folder ({}) open.", root.display()));
    }
    Ok(real)
}

impl App {
    /// `file_open`: the files at their lines, in VS Code (the project as its workspace) or in Neovim in a new tab.
    pub fn file_tool(&self, chat: &str, member: &str, args: &Value) -> Result<String, String> {
        let root = self.state.lock().unwrap().panel_cwd(chat).ok_or("This chat is no longer open.")?;
        // One working in its own copy of the project (Parallel) means its file.
        let own = self.hub.work_dir(chat, member, &root);
        let editor = args["editor"].as_str().unwrap_or("nvim");
        let mut files: Vec<(PathBuf, u64)> = vec![];
        for f in args["files"].as_array().cloned().unwrap_or_default().iter().take(20) {
            let path = crate::files::from_copy(&root, &own, f["path"].as_str().unwrap_or(""));
            files.push((file_inside(Path::new(&root), &path)?, f["line"].as_u64().unwrap_or(1).max(1)));
        }
        if files.is_empty() {
            return Err("Give at least one file.".into());
        }
        let shown = files.iter().map(|(p, l)| format!("{}:{l}", p.strip_prefix(&root).unwrap_or(p).display())).collect::<Vec<_>>().join(", ");
        if editor == "vscode" {
            let mut c = std::process::Command::new("code");
            c.arg(&root);
            for (p, l) in &files {
                c.arg("-g").arg(format!("{}:{l}", p.display()));
            }
            c.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
            c.spawn().map_err(|e| format!("VS Code's `code` command didn't start ({e}): in VS Code, run \"Shell Command: Install 'code' command in PATH\"."))?;
            return Ok(format!("Opened in VS Code: {shown}."));
        }
        // Neovim: the first at its line, each other in a tab of its own at its line.
        let (first, line) = &files[0];
        let mut cmd = format!("nvim +{line}");
        for (p, l) in &files[1..] {
            cmd.push_str(&format!(" -c {}", quote(Path::new(&format!("tabedit +{l} {}", p.display())))));
        }
        cmd.push_str(&format!(" -- {}", quote(first)));
        let title = first.file_name().map(|n| format!("{}:{line}", n.to_string_lossy())).unwrap_or_default();
        self.terminal_tool(chat, member, &json!({ "command": cmd, "title": title }))?;
        Ok(format!("Opened in Neovim, in a new tab: {shown}."))
    }

    pub fn terminal_tool(&self, chat: &str, member: &str, args: &Value) -> Result<String, String> {
        let root = self.state.lock().unwrap().panel_cwd(chat).ok_or("This chat is no longer open.")?;
        let own = self.hub.work_dir(chat, member, &root);
        let dir = inside(Path::new(&own), args["cwd"].as_str().unwrap_or(""))?;
        let command = args["command"].as_str().map(str::trim).filter(|c| !c.is_empty()).map(str::to_string);
        if command.as_deref().is_some_and(|c| c.contains('\n') || c.len() > 2000) {
            return Err("One command, on one line.".into());
        }
        let title = args["title"].as_str().map(str::trim).filter(|t| !t.is_empty()).map(|t| t.chars().take(60).collect::<String>());
        // A tab of its own in the chat's project, brought to the front (the chat isn't split).
        let panel = {
            let mut st = self.state.lock().unwrap();
            let session = st.session_of_panel(chat).map(|s| s.id.clone()).ok_or("This chat is no longer open.")?;
            let w = st.create_window(&session, crate::model::PanelKind::Terminal).map_err(|e| e.to_string())?;
            let p = st.sessions.iter().find(|s| s.id == session).and_then(|s| s.windows.iter().find(|x| x.id == w)).and_then(|x| x.panel_ids().into_iter().next()).ok_or("The terminal didn't open.")?;
            st.mark_from(&p, chat);
            if let Some(t) = &title {
                let _ = st.rename_window(&session, &w, t.clone());
                let _ = st.set_panel_title(&p, t.clone());
            }
            p
        };
        // Typed in once the terminal is up (TermAttach): into the folder first, then the command.
        let mut line = String::new();
        if dir != Path::new(&root).canonicalize().unwrap_or_default() {
            line = format!("cd {}", quote(&dir));
        }
        if let Some(c) = &command {
            line = if line.is_empty() { c.clone() } else { format!("{line} && {c}") };
        }
        if !line.is_empty() {
            self.pending_cmd.lock().unwrap().insert(panel.clone(), line);
        }
        self.mark_changed();
        Ok(format!("Opened a terminal in a new tab, in {}{}.", dir.display(), command.map(|c| format!(", running: {c}")).unwrap_or_default()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_terminal_opens_only_inside_the_project() {
        let root = std::env::temp_dir().join(format!("recursiond-termtool-{}", std::process::id()));
        std::fs::create_dir_all(root.join("ui/src")).unwrap();
        let other = std::env::temp_dir().join(format!("recursiond-termtool-other-{}", std::process::id()));
        std::fs::create_dir_all(&other).unwrap();
        assert!(inside(&root, "").is_ok());
        assert!(inside(&root, "ui/src").unwrap().ends_with("ui/src"));
        assert!(inside(&root, "../").is_err(), "out of it");
        assert!(inside(&root, other.to_str().unwrap()).is_err(), "another folder");
        assert!(inside(&root, "nope").is_err(), "not there");
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&other, root.join("away")).unwrap();
            assert!(inside(&root, "away").is_err(), "a link out of it");
        }
        assert_eq!(quote(Path::new("/a b/c")), "'/a b/c'");
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&other);
    }
}
