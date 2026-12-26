//! What an agent does in a browser's page (the browse_* tools): open, read, click, fill, screenshot.
//! The page's reader is agent_page.js, in a world of its own that the page's scripts don't see.

use crate::linux::{say, Page};
use base64::Engine;
use gtk::{cairo, glib};
use javascriptcore::ValueExt;
use serde_json::{json, Value};
use std::rc::Rc;
use std::time::{Duration, Instant};
use webkit2gtk::{SnapshotOptions, SnapshotRegion, WebView, WebViewExt};

const PAGE: &str = include_str!("agent_page.js");
/// Screenshots are at most this many dots wide.
const SHOT: f64 = 1280.0;
/// The daemon waits 75 s.
const LONGEST: Duration = Duration::from_secs(60);

/// One step; its answer says which it was of.
pub fn step(p: Rc<Page>, m: &Value) {
    let (req, op, args) = (m["req"].clone(), m["op"].as_str().unwrap_or_default().to_string(), m["args"].clone());
    glib::MainContext::default().spawn_local(async move {
        p.stir(true);
        p.asked.borrow_mut().clear();
        let r = glib::future_with_timeout(LONGEST, run(&p, &op, &args)).await.unwrap_or_else(|_| Err("The browser did not answer within 60 seconds".into()));
        p.stir(false);
        say(match r {
            Ok(mut r) => {
                let asked = std::mem::take(&mut *p.asked.borrow_mut());
                if let (Some(did), false) = (r["did"].as_str().map(str::to_string), asked.is_empty()) {
                    r["did"] = format!("{did}; the page asked {asked:?}, and as the human wasn't looking at it the answer was no").into();
                }
                json!({ "t": "did", "req": req, "ok": true, "result": r })
            }
            Err(e) => json!({ "t": "did", "req": req, "ok": false, "error": e }),
        });
    });
}

async fn page(v: &WebView, op: &str, args: &Value) -> Result<Value, String> {
    let body = format!("const op = {};\nconst args = {};\n{PAGE}", json!(op), args);
    let r = v.call_async_javascript_function_future(&body, None, Some("recursion-agent"), None).await.map_err(|e| format!("Script error in the page: {e}"))?;
    let out: Value = serde_json::from_str(&r.to_str()).map_err(|e| format!("Couldn't read what the page returned: {e}"))?;
    match out["error"].as_str() {
        Some(e) => Err(e.into()),
        None => Ok(out),
    }
}

/// Until the page has loaded (or 20 s): WebKit's own flag, then the document's.
async fn settle(v: &WebView) {
    let end = Instant::now() + Duration::from_secs(20);
    glib::timeout_future(Duration::from_millis(250)).await;
    while Instant::now() < end {
        if !v.is_loading() && page(v, "info", &json!({})).await.is_ok_and(|i| i["ready"] == "complete") {
            return;
        }
        glib::timeout_future(Duration::from_millis(150)).await;
    }
}

async fn screenshot(v: &WebView) -> Result<Value, String> {
    let shot = v.snapshot_future(SnapshotRegion::Visible, SnapshotOptions::NONE).await.map_err(|e| format!("Screenshot failed: {e}"))?;
    let src = cairo::ImageSurface::try_from(shot).map_err(|_| "Unexpected screenshot format")?;
    let (w, h) = (src.width() as f64, src.height() as f64);
    if w < 2.0 || h < 2.0 {
        return Err("The view is empty".into());
    }
    let k = (SHOT / w).min(1.0);
    let bad = |e: cairo::Error| e.to_string();
    let out = cairo::ImageSurface::create(cairo::Format::Rgb24, (w * k) as i32, (h * k) as i32).map_err(bad)?;
    {
        let cr = cairo::Context::new(&out).map_err(bad)?;
        cr.scale(k, k);
        cr.set_source_surface(&src, 0.0, 0.0).map_err(bad)?;
        cr.paint().map_err(bad)?;
    }
    let mut png = Vec::new();
    out.write_to_png(&mut png).map_err(|e| e.to_string())?;
    Ok(json!({ "png": base64::engine::general_purpose::STANDARD.encode(png), "width": out.width(), "height": out.height() }))
}

async fn run(p: &Page, op: &str, args: &Value) -> Result<Value, String> {
    let v = &p.view;
    match op {
        "open" => {
            let url = args["url"].as_str().ok_or("Missing url")?;
            // Already there, or on its way there.
            if v.uri().as_deref() != Some(url) {
                p.error.take();
                v.load_uri(url);
            }
            settle(v).await;
            if let Some(e) = p.error.take() {
                return Err(format!("Could not load {url}: {e}. The page was not opened."));
            }
            page(v, "read", &json!({})).await
        }
        "read" => {
            // One just woken is still coming.
            if v.is_loading() {
                settle(v).await;
            }
            page(v, "read", args).await
        }
        "click" | "fill" => {
            let before = v.uri();
            if op == "fill" {
                p.write_in();
            }
            let mut r = page(v, op, args).await?;
            // A click may start a navigation, and a single-page site (GitHub's Turbo, say) only
            // changes the address after fetching: watched for up to 2 s.
            let mut moved = false;
            for _ in 0..13 {
                glib::timeout_future(Duration::from_millis(150)).await;
                if v.is_loading() || v.uri() != before {
                    moved = true;
                    break;
                }
            }
            if moved {
                settle(v).await;
                // Such a site changes the title a little after the address.
                let old = r["title"].clone();
                for _ in 0..5 {
                    if let Ok(i) = page(v, "info", &json!({})).await {
                        (r["url"], r["title"], r["navigated"]) = (i["url"].clone(), i["title"].clone(), true.into());
                        if i["title"] != old {
                            break;
                        }
                    }
                    glib::timeout_future(Duration::from_millis(150)).await;
                }
            }
            Ok(r)
        }
        "screenshot" => {
            if v.is_loading() {
                settle(v).await;
            }
            let mut r = screenshot(v).await?;
            if let Ok(i) = page(v, "info", &json!({})).await {
                (r["url"], r["title"]) = (i["url"].clone(), i["title"].clone());
            }
            Ok(r)
        }
        other => Err(format!("Unknown browser action: {other}")),
    }
}
