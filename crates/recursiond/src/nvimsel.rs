//! What the human selects in a Neovim running in one of Recursion's terminals, for the chat: the
//! file, the lines, the text and the function it is in. Neovim always listens on a socket of its
//! own (`$XDG_RUNTIME_DIR/nvim.<pid>.0`, or under `$TMPDIR` on macOS); through it, once, a small
//! autocommand is added that writes the selection to a file each time it settles. Nothing to
//! install, nothing in the human's config; it goes with that Neovim.

use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The autocommand, as a Lua chunk that returns a function of the file to write to.
const HOOK: &str = r#"
return function(path)
  local grp = vim.api.nvim_create_augroup('RecursionSelection', { clear = true })
  local pending = false
  local function names(node)
    while node do
      local t = node:type()
      if t:find('function') or t:find('method') or t:find('class') or t == 'impl_item' or t == 'arrow_function' then
        local n = node:field('name')[1]
        if n then return vim.treesitter.get_node_text(n, 0) end
      end
      node = node:parent()
    end
    return ''
  end
  local function write()
    pending = false
    local m = vim.fn.mode()
    if m ~= 'v' and m ~= 'V' and m ~= '\22' then return end
    local a, b = vim.fn.getpos('v'), vim.fn.getpos('.')
    local l1, l2 = math.min(a[2], b[2]), math.max(a[2], b[2])
    local lines = vim.api.nvim_buf_get_lines(0, l1 - 1, l2, false)
    local ok, node = pcall(vim.treesitter.get_node, { pos = { l1 - 1, math.max(0, vim.fn.indent(l1)) } })
    local func = ok and node and names(node) or ''
    local f = io.open(path, 'w')
    if not f then return end
    f:write(vim.json.encode({ file = vim.api.nvim_buf_get_name(0), from = l1, to = l2, text = table.concat(lines, '\n'), func = func, ft = vim.bo.filetype }))
    f:close()
  end
  vim.api.nvim_create_autocmd({ 'ModeChanged', 'CursorMoved' }, { group = grp, callback = function()
    if pending then return end
    pending = true
    vim.defer_fn(write, 200)
  end })
  return 'ok'
end
"#;

/// At most this much of a selection is kept.
const TEXT_MAX: usize = 20_000;

struct Hooked {
    pid: i32,
    file: PathBuf,
    seen: Option<std::time::SystemTime>,
}

static HOOKED: Mutex<Option<HashMap<String, Hooked>>> = Mutex::new(None);

fn dir() -> PathBuf {
    crate::home().join("run").join("nvim")
}

/// The socket the Neovim at `pid` listens on: its own, or (since 0.10 the screen is one process
/// and the editor another, `nvim --embed`, under it) its child's.
fn socket(pid: i32) -> Option<PathBuf> {
    socket_of(pid).or_else(|| children(pid).into_iter().find_map(socket_of))
}

fn children(pid: i32) -> Vec<i32> {
    std::process::Command::new("pgrep").arg("-P").arg(pid.to_string()).output().map(|o| String::from_utf8_lossy(&o.stdout).lines().filter_map(|l| l.trim().parse().ok()).collect()).unwrap_or_default()
}

fn socket_of(pid: i32) -> Option<PathBuf> {
    let name = format!("nvim.{pid}.");
    let mut roots: Vec<PathBuf> = vec![];
    for v in ["XDG_RUNTIME_DIR", "TMPDIR"] {
        if let Ok(d) = std::env::var(v) {
            roots.push(PathBuf::from(d));
        }
    }
    roots.push(PathBuf::from("/tmp"));
    fn find(d: &Path, name: &str, depth: usize) -> Option<PathBuf> {
        for e in std::fs::read_dir(d).ok()?.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            if n.starts_with(name) {
                return Some(e.path());
            }
            if depth > 0 && e.file_type().is_ok_and(|t| t.is_dir()) && n.starts_with("nvim") {
                if let Some(p) = find(&e.path(), name, depth - 1) {
                    return Some(p);
                }
            }
        }
        None
    }
    roots.iter().find_map(|r| find(r, &name, 2))
}

/// Add the autocommand to the Neovim at `sock`, writing to `out`.
fn hook(sock: &Path, out: &Path) -> Result<(), String> {
    let d = dir();
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    let lua = d.join("selection.lua");
    std::fs::write(&lua, HOOK).map_err(|e| e.to_string())?;
    let q = |p: &Path| format!("'{}'", p.to_string_lossy().replace('\'', "''"));
    let expr = format!("luaeval('dofile(_A[1])(_A[2])', [{}, {}])", q(&lua), q(out));
    let o = std::process::Command::new("nvim").arg("--server").arg(sock).arg("--remote-expr").arg(expr).output().map_err(|e| e.to_string())?;
    let said = String::from_utf8_lossy(&o.stdout);
    if said.trim() != "ok" {
        return Err(format!("nvim said: {} {}", said.trim(), String::from_utf8_lossy(&o.stderr).trim()));
    }
    Ok(())
}

/// The function a line is in, when Neovim couldn't say (no parser for the language): the nearest
/// line above that starts one.
fn func_above(file: &Path, line: usize) -> String {
    let Ok(text) = std::fs::read_to_string(file) else { return String::new() };
    let lines: Vec<&str> = text.lines().collect();
    for l in lines[..line.min(lines.len())].iter().rev() {
        let t = l.trim_start();
        for kw in ["fn ", "pub fn ", "async fn ", "pub async fn ", "function ", "async function ", "def ", "async def ", "func ", "export function ", "export async function ", "export default function "] {
            if let Some(rest) = t.strip_prefix(kw) {
                let name: String = rest.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
                if !name.is_empty() {
                    return name;
                }
            }
        }
    }
    String::new()
}

/// Look at the terminals: hook a Neovim newly in front, and for one whose selection changed, what
/// the chat should know (`panel`, and the selection as the UI takes it). `fg`: each terminal's
/// foreground process (pid, name).
pub fn poll(fg: &HashMap<String, (i32, String)>) -> Vec<(String, Value)> {
    let mut g = HOOKED.lock().unwrap();
    let hooked = g.get_or_insert_with(HashMap::new);
    hooked.retain(|p, h| fg.get(p).is_some_and(|(pid, _)| *pid == h.pid));
    let mut out = vec![];
    for (panel, (pid, name)) in fg {
        if name != "nvim" {
            continue;
        }
        if !hooked.contains_key(panel) {
            let Some(sock) = socket(*pid) else { continue };
            let file = dir().join(format!("sel-{panel}.json"));
            let _ = std::fs::remove_file(&file);
            match hook(&sock, &file) {
                Ok(()) => {
                    hooked.insert(panel.clone(), Hooked { pid: *pid, file, seen: None });
                }
                Err(e) => {
                    tracing::debug!(panel, error = e, "nvim selection hook");
                    continue;
                }
            }
        }
        let h = hooked.get_mut(panel).unwrap();
        let Ok(m) = std::fs::metadata(&h.file).and_then(|m| m.modified()) else { continue };
        if h.seen == Some(m) {
            continue;
        }
        h.seen = Some(m);
        let Ok(v) = std::fs::read_to_string(&h.file).map_err(|_| ()).and_then(|s| serde_json::from_str::<Value>(&s).map_err(|_| ())) else { continue };
        let file = v["file"].as_str().unwrap_or("").to_string();
        let from = v["from"].as_u64().unwrap_or(1) as usize;
        let mut func = v["func"].as_str().unwrap_or("").to_string();
        if func.is_empty() && !file.is_empty() {
            func = func_above(Path::new(&file), from);
        }
        let text: String = v["text"].as_str().unwrap_or("").chars().take(TEXT_MAX).collect();
        out.push((panel.clone(), json!({ "file": file, "from": from, "to": v["to"], "text": text, "func": func, "ft": v["ft"] })));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_selection_goes_as_an_excerpt() {
        let long: String = (1..=654).map(|n| format!("line {n}")).collect::<Vec<_>>().join("\n");
        let e = crate::agents::excerpt(&long);
        assert_eq!(e.lines().count(), 9);
        assert!(e.starts_with("line 1\n") && e.contains("… (646 lines left out)") && e.ends_with("line 654"));
        assert_eq!(crate::agents::excerpt("a\nb"), "a\nb");
    }

    #[test]
    fn a_function_is_found_above_a_line() {
        let f = std::env::temp_dir().join(format!("recursiond-nvimsel-{}.rs", std::process::id()));
        std::fs::write(&f, "use x;\n\npub async fn pump(a: u8) {\n    let b = 1;\n    b\n}\n").unwrap();
        assert_eq!(func_above(&f, 4), "pump");
        assert_eq!(func_above(&f, 1), "");
        let _ = std::fs::remove_file(&f);
    }
}
