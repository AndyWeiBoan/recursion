//! Agents driving browser panels (the browse_* MCP tools).
//!
//! The pages live in the desktop app's OS webviews, not here, so every call travels
//! daemon → app (a client that announced itself with `browser_host`) → back as `browse_result`.
//! Each agent gets its own browser panel next to its chat, so the human sees what it is doing.

use crate::App;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use tokio::sync::{mpsc::UnboundedSender, oneshot};

/// Longer than the app's own 60 s limit, so its error message wins.
const TIMEOUT: Duration = Duration::from_secs(75);
/// Largest screenshot passed on to an agent (base64 PNG).
const MAX_SHOT: usize = 6 * 1024 * 1024;

#[derive(Default)]
pub struct Bridge {
    hosts: Mutex<Vec<(u64, UnboundedSender<String>)>>,
    pending: Mutex<HashMap<u64, oneshot::Sender<Result<Value, String>>>>,
    next: AtomicU64,
}

impl Bridge {
    pub fn add_host(&self, client: u64, tx: UnboundedSender<String>) {
        let mut hosts = self.hosts.lock().unwrap();
        hosts.retain(|(c, _)| *c != client);
        hosts.push((client, tx));
    }

    pub fn remove_host(&self, client: u64) {
        self.hosts.lock().unwrap().retain(|(c, _)| *c != client);
    }

    pub fn resolve(&self, id: u64, result: Result<Value, String>) {
        if let Some(tx) = self.pending.lock().unwrap().remove(&id) {
            let _ = tx.send(result);
        }
    }

    async fn request(&self, panel: &str, op: &str, args: Value) -> Result<Value, String> {
        // The most recently connected app window does the work.
        let host = self.hosts.lock().unwrap().last().map(|(_, tx)| tx.clone());
        let host = host.ok_or("The Recursion desktop app is not open, and the browser lives in it. Ask the human to open the app.")?;
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, tx);
        let req = json!({ "t": "browse_req", "id": id, "panel": panel, "op": op, "args": args });
        if host.send(req.to_string()).is_err() {
            self.pending.lock().unwrap().remove(&id);
            return Err("The Recursion app just disconnected; try again.".into());
        }
        match tokio::time::timeout(TIMEOUT, rx).await {
            Ok(Ok(r)) => r,
            Ok(Err(_)) => Err("The browser went away before answering.".into()),
            Err(_) => {
                self.pending.lock().unwrap().remove(&id);
                Err("The browser did not answer in time.".into())
            }
        }
    }
}

pub fn tools() -> Vec<Value> {
    let rf = json!({ "type": "string", "description": "An element's ref from the page text, e.g. \"e12\" for [e12 button \"Save\"]" });
    let mode = json!({ "type": "string", "enum": ["full", "interactive"], "description": "\"interactive\": only what can be acted on (much shorter). Default \"full\": the text too." });
    vec![
        json!({
            "name": "browse_open",
            "description": "Open a URL in your own browser panel next to the chat (the human sees it) and return the page as an outline: \
headings and text, nested under the page's regions, lists, forms and dialogs, with everything you can act on as a token like \
[e12 button \"Save\"] or [e7 textbox \"Email\" value=\"a@b.c\"] (its ref, role, name and state). Pass the ref to browse_click, \
browse_fill, browse_key, browse_hover or browse_scroll; an element keeps its ref while the page stays loaded. \
Works for any site and for the project's dev server (e.g. http://localhost:5173). \
The browser shares the human's logins, so never purchase, post, send, delete or change settings without the human's explicit go-ahead.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "url": { "type": "string", "description": "Full URL; a bare host like example.com gets https://" },
                    "mode": mode
                },
                "required": ["url"]
            }
        }),
        json!({
            "name": "browse_read",
            "description": "Read the page in your browser panel again, or a part of it. \
`query` keeps only the lines that contain all its words, with the sections they are in: the cheap way to find one thing on a long page. \
`scope` reads one part in full: a ref (like e40) or a CSS selector. Without `scope` or `query`, long runs of similar items are cut short. \
`depth` stops at that nesting level. `urls: true` adds where each link goes. Long pages come in parts: pass `from` to continue.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "mode": mode,
                    "query": { "type": "string" },
                    "scope": { "type": "string" },
                    "depth": { "type": "integer" },
                    "urls": { "type": "boolean" },
                    "from": { "type": "integer", "description": "Character offset to continue from" }
                }
            }
        }),
        json!({
            "name": "browse_click",
            "description": "Click an element by its ref. Answers with what changed on the page, or with the new page if it navigated, \
so you rarely need browse_read afterwards.",
            "inputSchema": { "type": "object", "properties": { "ref": rf }, "required": ["ref"] }
        }),
        json!({
            "name": "browse_fill",
            "description": "Type into a field (input, textarea, editable area), replacing what is there; pick an option of a select (by its text or value); \
or set a checkbox/radio (\"true\"/\"false\"). `submit: true` then submits its form. Answers with what changed.",
            "inputSchema": {
                "type": "object",
                "properties": { "ref": rf, "value": { "type": "string" }, "submit": { "type": "boolean" } },
                "required": ["ref", "value"]
            }
        }),
        json!({
            "name": "browse_key",
            "description": "Press a key: Enter, Escape, Tab, Shift+Tab, ArrowDown, ArrowUp, PageDown, Backspace, a single character, or a combination like Control+a. \
It goes to the element `ref` (focused first), or else to whatever has focus. Use it to close menus and dialogs (Escape), to move through \
a list or autocomplete, or to type one character at a time where filling doesn't trigger the page. Answers with what changed.",
            "inputSchema": { "type": "object", "properties": { "key": { "type": "string" }, "ref": rf }, "required": ["key"] }
        }),
        json!({
            "name": "browse_hover",
            "description": "Move the pointer onto an element, for menus and tooltips that open on hover. A menu made with CSS :hover alone \
does not react to this; click it instead. Answers with what changed.",
            "inputSchema": { "type": "object", "properties": { "ref": rf }, "required": ["ref"] }
        }),
        json!({
            "name": "browse_scroll",
            "description": "Scroll the page, or with `ref` the box that element scrolls in: `to` is up, down, top or bottom. With `ref` and no `to`, \
bring that element into view. Pages that load more as you scroll load it this way. Answers with what changed.",
            "inputSchema": {
                "type": "object",
                "properties": { "to": { "type": "string", "enum": ["up", "down", "top", "bottom"] }, "ref": rf }
            }
        }),
        json!({
            "name": "browse_go",
            "description": "Go back or forward in your browser panel's history, or reload the page.",
            "inputSchema": {
                "type": "object",
                "properties": { "to": { "type": "string", "enum": ["back", "forward", "reload"] } },
                "required": ["to"]
            }
        }),
        json!({
            "name": "browse_wait",
            "description": "Wait until `text` appears on the page (or an element matching the CSS `selector` is visible), or with `gone: true` \
until it goes away. For results, messages and spinners that come a moment after an action. `timeout` in seconds: 10 unless given, at most 30. \
When it appears, shows the part of the page that has it.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "text": { "type": "string" },
                    "selector": { "type": "string" },
                    "gone": { "type": "boolean" },
                    "timeout": { "type": "number" }
                }
            }
        }),
        json!({
            "name": "browse_screenshot",
            "description": "Take a screenshot of what is visible in your browser panel, to check layout or visuals, or to see what the page \
draws on a canvas.",
            "inputSchema": { "type": "object", "properties": {} }
        }),
    ]
}

fn text(t: impl Into<String>, is_error: bool) -> Value {
    json!({ "content": [{ "type": "text", "text": t.into() }], "isError": is_error })
}

/// What an agent typed → a URL the webview accepts.
fn normalize(url: &str) -> Result<String, String> {
    let u = url.trim();
    if u.is_empty() {
        return Err("`url` is required.".into());
    }
    // "name:" that is not "host:port" means the URL already has a scheme.
    let has_scheme = u.split_once(':').is_some_and(|(s, rest)| {
        s.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
            && s.chars().all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
            && !rest.starts_with(|c: char| c.is_ascii_digit())
    });
    let full = if has_scheme {
        u.to_string()
    } else if u.starts_with("localhost") || u.starts_with("127.0.0.1") || u.starts_with("[::1]") || u.starts_with("0.0.0.0") {
        format!("http://{u}")
    } else if u.starts_with('/') {
        format!("file://{u}")
    } else {
        format!("https://{u}")
    };
    let scheme = full.split(':').next().unwrap_or("").to_ascii_lowercase();
    match scheme.as_str() {
        "http" | "https" | "file" | "about" => Ok(full),
        s => Err(format!("Only http, https and file URLs can be opened, not {s}:")),
    }
}

fn page_text(r: &Value) -> String {
    let s = |k: &str| r[k].as_str().unwrap_or("").to_string();
    let mut out = format!("# {}\n{}\n\n", s("title"), s("url"));
    if let Some(n) = r["note"].as_str() {
        out.push_str(&format!("({n})\n\n"));
    }
    out.push_str(&s("text"));
    if let Some(more) = r["more"].as_u64() {
        let total = r["total"].as_u64().unwrap_or(0);
        out.push_str(&format!("\n\n(… page continues: {more} of {total} characters shown. Call browse_read with from={more} for the next part.)"));
    }
    out
}

/// What an action did: the new page if it navigated, or what changed on this one.
fn step_text(r: &Value) -> String {
    let did = r["did"].as_str().unwrap_or("done");
    let at = format!("{} — {}", r["title"].as_str().unwrap_or(""), r["url"].as_str().unwrap_or(""));
    if r["navigated"] == true {
        return format!("{did}. The page navigated.\n\n{}", page_text(r));
    }
    if r["replaced"] == true {
        return format!("{did}. Most of the page changed; this is it now ({at}):\n\n{}", r["text"].as_str().unwrap_or(""));
    }
    if r["same"] == true {
        return format!("{did}. Nothing on the page changed. ({at})");
    }
    format!("{did}. ({at})\n\n{}", r["changes"].as_str().unwrap_or(""))
}

fn wait_text(r: &Value, args: &Value) -> String {
    let what = match (args["text"].as_str(), args["selector"].as_str()) {
        (Some(t), _) => format!("\"{t}\""),
        (_, Some(s)) => format!("an element matching {s}"),
        _ => "it".into(),
    };
    let secs = r["waited"].as_f64().unwrap_or(0.0);
    let gone = args["gone"] == true;
    match (r["met"] == true, gone) {
        (true, true) => format!("{what} is gone (after {secs:.1} s)."),
        (true, false) => format!("{what} is on the page (after {secs:.1} s):\n\n{}", r["text"].as_str().unwrap_or("")),
        (false, true) => format!("After {secs:.0} s, {what} is still on the page."),
        (false, false) => format!("After {secs:.0} s, {what} still has not appeared."),
    }
}

impl App {
    pub async fn browse(&self, chat: &str, member: &str, name: &str, args: &Value) -> Value {
        let r = self.browse_inner(chat, member, name, args).await;
        r.unwrap_or_else(|e| text(e, true))
    }

    async fn browse_inner(&self, chat: &str, member: &str, name: &str, args: &Value) -> Result<Value, String> {
        let (panel, created) = self.state.lock().unwrap().agent_browser(chat, member).map_err(|e| e.to_string())?;
        if created {
            self.mark_changed();
        }
        let (op, req) = match name {
            "browse_open" => {
                let url = normalize(args["url"].as_str().unwrap_or(""))?;
                self.state.lock().unwrap().set_panel_url(&panel, url.clone()).map_err(|e| e.to_string())?;
                self.mark_changed();
                ("open", json!({ "url": url, "mode": args["mode"] }))
            }
            _ => {
                let url = self.state.lock().unwrap().panels.get(&panel).and_then(|p| p.url.clone());
                let Some(url) = url else {
                    return Err("Your browser has no page open yet. Call browse_open first.".into());
                };
                let with_url = |mut a: Value| {
                    a["url"] = json!(url);
                    a
                };
                let need_ref = || -> Result<(), String> {
                    match &args["ref"] {
                        Value::String(s) if !s.trim().is_empty() => Ok(()),
                        Value::Number(_) => Ok(()),
                        _ => Err("`ref` is required: the element's ref from the page text, like e12.".into()),
                    }
                };
                match name {
                    "browse_read" => ("read", with_url(json!({ "from": args["from"], "mode": args["mode"], "query": args["query"], "scope": args["scope"], "depth": args["depth"], "urls": args["urls"] }))),
                    "browse_click" => {
                        need_ref()?;
                        ("click", with_url(json!({ "ref": args["ref"] })))
                    }
                    "browse_fill" => {
                        need_ref()?;
                        ("fill", with_url(json!({ "ref": args["ref"], "value": args["value"], "submit": args["submit"] })))
                    }
                    "browse_key" => {
                        if args["key"].as_str().is_none_or(|k| k.is_empty()) {
                            return Err("`key` is required, e.g. Enter, Escape, Tab or ArrowDown.".into());
                        }
                        ("key", with_url(json!({ "key": args["key"], "ref": args["ref"] })))
                    }
                    "browse_hover" => {
                        need_ref()?;
                        ("hover", with_url(json!({ "ref": args["ref"] })))
                    }
                    "browse_scroll" => ("scroll", with_url(json!({ "to": args["to"], "ref": args["ref"] }))),
                    "browse_go" => ("go", with_url(json!({ "to": args["to"] }))),
                    "browse_wait" => {
                        if args["text"].as_str().is_none_or(|t| t.is_empty()) && args["selector"].as_str().is_none_or(|t| t.is_empty()) {
                            return Err("Give `text` to wait for, or a CSS `selector`.".into());
                        }
                        ("wait", with_url(json!({ "text": args["text"], "selector": args["selector"], "gone": args["gone"], "timeout": args["timeout"] })))
                    }
                    "browse_screenshot" => ("screenshot", with_url(json!({}))),
                    _ => return Err(format!("Unknown tool {name}")),
                }
            }
        };
        let r = self.browser.request(&panel, op, req).await?;
        // Remember where the page ended up, so the panel reopens there.
        if let Some(url) = r["url"].as_str().filter(|u| !u.is_empty()) {
            let differs = self.state.lock().unwrap().panels.get(&panel).is_some_and(|p| p.url.as_deref() != Some(url));
            if differs {
                let _ = self.state.lock().unwrap().set_panel_url(&panel, url.to_string());
                self.mark_changed();
            }
        }
        // Each page it lands on goes in the chat's 產出 list.
        if let Some(url) = r["url"].as_str().filter(|u| u.starts_with("http")) {
            self.hub.record_artifact(chat, crate::workspace::ArtifactKind::Page, url, r["title"].as_str().unwrap_or(""), member);
        }
        Ok(match op {
            "open" | "read" => text(page_text(&r), false),
            "screenshot" => {
                let png = r["png"].as_str().unwrap_or("");
                if png.is_empty() || png.len() > MAX_SHOT {
                    return Err("The screenshot came back empty or too large.".into());
                }
                json!({ "content": [
                    { "type": "image", "data": png, "mimeType": "image/png" },
                    { "type": "text", "text": format!("{} — {}", r["title"].as_str().unwrap_or(""), r["url"].as_str().unwrap_or("")) }
                ], "isError": false })
            }
            "wait" => text(wait_text(&r, args), false),
            _ => text(step_text(&r), false),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{normalize, step_text, wait_text};
    use serde_json::json;

    #[test]
    fn an_action_answers_with_what_it_did() {
        let base = json!({ "did": "clicked [e3 button \"Go\"]", "title": "T", "url": "https://x.test/" });
        let mut changed = base.clone();
        changed["changes"] = json!("Changed part of the page:\n- [e9 dialog]:");
        assert!(step_text(&changed).contains("[e9 dialog]"));
        let mut same = base.clone();
        same["same"] = json!(true);
        assert!(step_text(&same).contains("Nothing on the page changed"));
        let mut moved = base.clone();
        moved["navigated"] = json!(true);
        moved["text"] = json!("- h1: Hello");
        moved["more"] = json!(30000);
        moved["total"] = json!(40000);
        let t = step_text(&moved);
        assert!(t.contains("navigated") && t.contains("- h1: Hello") && t.contains("from=30000"));
    }

    #[test]
    fn waits_say_what_happened() {
        let args = json!({ "text": "Done" });
        assert!(wait_text(&json!({ "met": true, "waited": 1.24, "text": "- Done!" }), &args).contains("after 1.2 s"));
        assert!(wait_text(&json!({ "met": false, "waited": 10.0 }), &args).contains("still has not appeared"));
        assert!(wait_text(&json!({ "met": true, "waited": 0.3 }), &json!({ "text": "Loading", "gone": true })).contains("is gone"));
    }

    #[test]
    fn urls_get_a_scheme() {
        assert_eq!(normalize("example.com/a").unwrap(), "https://example.com/a");
        assert_eq!(normalize("localhost:5173").unwrap(), "http://localhost:5173");
        assert_eq!(normalize("http://x.test").unwrap(), "http://x.test");
        assert_eq!(normalize("/tmp/a.html").unwrap(), "file:///tmp/a.html");
        assert!(normalize("javascript:alert(1)").is_err());
        assert!(normalize("").is_err());
    }
}
