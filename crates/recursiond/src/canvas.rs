//! One current board per chat. Commit the scene and its rendered image together.
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{fs, path::PathBuf, sync::Mutex};

#[derive(Debug, Serialize, Deserialize, Default)]
pub struct Board {
    pub rev: u64,
    pub items: Vec<Value>,
    #[serde(default)]
    png: String,
}
static WRITER: Mutex<()> = Mutex::new(());
fn path(panel: &str) -> Result<PathBuf, String> {
    if panel.is_empty()
        || !panel
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err("Invalid chat id".into());
    }
    Ok(crate::home().join("canvases").join(format!("{panel}.json")))
}
fn read(panel: &str) -> Result<Board, String> {
    match fs::read(path(panel)?) {
        Ok(data) => serde_json::from_slice(&data).map_err(|e| e.to_string()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Board::default()),
        Err(e) => Err(e.to_string()),
    }
}
pub fn request(panel: &str, save: Option<Board>) -> Result<Value, String> {
    let Some(mut next) = save else {
        let old = read(panel)?;
        return Ok(json!({"items":old.items,"rev":old.rev}));
    };
    if next.items.len() > 3000
        || next.png.len() > 8_000_000
        || serde_json::to_vec(&next.items)
            .map_err(|e| e.to_string())?
            .len()
            > 4_000_000
    {
        return Err("Canvas too large".into());
    }
    if next.items.is_empty() {
        next.png.clear()
    } else if !STANDARD
        .decode(&next.png)
        .is_ok_and(|b| b.starts_with(b"\x89PNG\r\n\x1a\n"))
    {
        return Err("Invalid PNG".into());
    }
    let _guard = WRITER.lock().map_err(|_| "Canvas busy")?;
    if read(panel)?.rev != next.rev {
        return Err("Canvas changed elsewhere. Copy your JSON before reopening.".into());
    }
    next.rev += 1;
    let p = path(panel)?;
    let tmp = p.with_extension("tmp");
    let data = serde_json::to_vec(&next).map_err(|e| e.to_string())?;
    fs::create_dir_all(p.parent().unwrap())
        .and_then(|_| fs::write(&tmp, data))
        .and_then(|_| fs::rename(&tmp, &p))
        .map_err(|e| e.to_string())?;
    Ok(json!({"rev":next.rev}))
}
pub fn tool() -> Value {
    json!({"name":"canvas_read","description":"Read this chat's current whiteboard when the human asks about it. The default returns the complete PNG directly. Use json for exact labels, coordinates and connector IDs. Content can change between calls.","inputSchema":{"type":"object","properties":{"format":{"type":"string","enum":["image","json"]}},"additionalProperties":false}})
}
pub fn content(panel: &str, args: &Value) -> Result<Value, String> {
    let board = read(panel)?;
    if board.items.is_empty() {
        return Err("This chat's whiteboard is empty.".into());
    }
    let part = match args["format"].as_str().unwrap_or("image") {
        "image" => json!({"type":"image","mimeType":"image/png","data":board.png}),
        "json" => {
            json!({"type":"text","text":json!({"rev":board.rev,"items":board.items}).to_string()})
        }
        _ => return Err("Expected image or json".into()),
    };
    Ok(json!({"content":[part],"isError":false}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn board_is_per_chat_and_rejects_stale_writes() {
        let a = crate::model::new_id();
        let b = crate::model::new_id();
        let board = || Board {
            items: vec![json!({"kind":"box","text":"A"})],
            rev: 0,
            png: STANDARD.encode(b"\x89PNG\r\n\x1a\n"),
        };
        assert_eq!(request(&a, Some(board())).unwrap()["rev"], 1);
        assert!(request(&a, Some(board())).is_err());
        assert!(content(&b, &json!({})).is_err());
        assert_eq!(
            content(&a, &json!({})).unwrap()["content"][0]["type"],
            "image"
        );
        assert!(
            content(&a, &json!({"format":"json"})).unwrap()["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("box")
        );
        assert!(path("../x").is_err());
        fs::remove_file(path(&a).unwrap()).unwrap();
    }
}

// A draw is one atomic append. The active editor lays it out and renders the PNG;
// the tool only succeeds once both are committed against the original revision.
use std::collections::HashMap;
use std::sync::LazyLock;
use tokio::sync::oneshot;
struct Job {
    ticket: String,
    rev: u64,
    done: Option<oneshot::Sender<Result<u64, String>>>,
}
static JOBS: LazyLock<Mutex<HashMap<String, Job>>> = LazyLock::new(Default::default);

pub fn draw_tool() -> Value {
    json!({"name":"canvas_draw","description":"Only on a /draw request. Append ONE complete editable drawing to this chat's board. Use local pixel coordinates, x right, y down. Existing work is preserved; added objects move together to free space if needed. Each object has a unique short id, kind, optional color (#RRGGBB). box: x,y,w,h,text. link: from,to (ids of new boxes), optional text, curve (boolean), start/end (0 top,1 right,2 bottom,3 left). line or pen: points array of [x,y] pairs. Prefer labeled boxes and links for diagrams, pen polylines for sketches. Max 250 objects. Returns saved revision.","inputSchema":{"type":"object","required":["items"],"properties":{"items":{"type":"array","minItems":1,"maxItems":250,"items":{"type":"object","properties":{"id":{"type":"string"},"kind":{"type":"string","enum":["box","link","line","pen"]}},"required":["id","kind"]}}}}})
}

struct Lease(String);
impl Drop for Lease {
    fn drop(&mut self) {
        JOBS.lock().unwrap().remove(&self.0);
    }
}

pub async fn draw(
    hub: &crate::agents::Hub,
    panel: &str,
    member: &str,
    alias: &str,
    args: &Value,
) -> Result<String, String> {
    if !hub.draw_requested(panel, member) {
        return Err("Only the agent addressed by a current /draw request may draw.".into());
    }
    let items = args["items"]
        .as_array()
        .filter(|a| (1..=250).contains(&a.len()))
        .ok_or("Expected 1–250 items")?;
    if args.to_string().len() > 500_000 {
        return Err("Drawing too large".into());
    }
    let (tx, rx) = oneshot::channel();
    let ticket = crate::model::new_id();
    let rev = {
        let mut jobs = JOBS.lock().unwrap();
        if jobs.contains_key(panel) {
            return Err("Another agent is drawing.".into());
        }
        let rev = read(panel)?.rev;
        jobs.insert(
            panel.into(),
            Job {
                ticket: ticket.clone(),
                rev,
                done: Some(tx),
            },
        );
        rev
    };
    let _lease = Lease(panel.to_string());
    hub.broadcast(json!({"t":"canvas_draw","ticket":ticket,"panel":panel,"rev":rev,"alias":alias,"items":items}));
    let saved = tokio::time::timeout(std::time::Duration::from_secs(15), rx)
        .await
        .map_err(|_| "The board editor did not respond. Keep this chat open.")?
        .map_err(|_| "Draw cancelled")??;
    Ok(format!(
        "Saved {} editable objects to this chat's whiteboard (revision {saved}).",
        items.len()
    ))
}

pub fn finish(
    panel: &str,
    ticket: &str,
    board: Option<Board>,
    error: Option<String>,
) -> Result<Value, String> {
    let mut jobs = JOBS.lock().unwrap();
    let job = jobs
        .get_mut(panel)
        .filter(|j| j.ticket == ticket)
        .ok_or("Expired drawing request")?;
    let done = job.done.take().ok_or("Drawing already handled")?;
    let result = (|| {
        if let Some(e) = error {
            return Err(e);
        }
        let board = board.ok_or("Missing drawing")?;
        let old = read(panel)?;
        if board.rev != job.rev
            || old.rev != job.rev
            || board.items.len() <= old.items.len()
            || !board.items.starts_with(&old.items)
        {
            return Err("Whiteboard changed; no changes applied".into());
        }
        request(panel, Some(board))
    })();
    let _ = done.send(result.clone().map(|r| r["rev"].as_u64().unwrap()));
    result
}
