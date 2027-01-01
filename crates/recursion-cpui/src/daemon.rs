//! The line to the daemon: its messages come in on a thread of their own and wake the window.
//! Joined again by itself when it drops.

use crate::update::Say;
use cpui::Waker;
use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use crate::sys::time::Duration;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
#[cfg(not(target_arch = "wasm32"))]
use tokio_tungstenite::tungstenite::Message;

pub enum Event {
    Joined,
    Dropped(String),
    Got(Value),
    /// How the change to this release's daemon stands (update.rs).
    Update(Option<crate::update::Note>),
}

pub struct Daemon {
    pub events: Receiver<Event>,
    out: UnboundedSender<String>,
    update: Sender<Say>,
}

impl Daemon {
    #[cfg(target_arch = "wasm32")]
    pub fn join(_: PathBuf, waker: Waker) -> Daemon {
        let (tx, events) = channel();
        let (out, rx) = unbounded_channel();
        let (update, _) = channel();
        crate::sys::later(page::run(tx, rx, waker));
        Daemon { events, out, update }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn join(home: PathBuf, waker: Waker) -> Daemon {
        let (tx, events) = channel();
        let (out, rx) = unbounded_channel();
        let (update, say) = channel();
        crate::update::watch(home.clone(), tx.clone(), say, waker.clone());
        crate::sys::thread::Builder::new()
            .name("daemon".into())
            .spawn(move || tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(run(home, tx, rx, waker)))
            .unwrap();
        Daemon { events, out, update }
    }

    pub fn tell(&self, s: Say) {
        let _ = self.update.send(s);
    }

    pub fn send(&self, m: Value) {
        let _ = self.out.send(m.to_string());
    }
}

#[cfg(not(target_arch = "wasm32"))]
async fn run(home: PathBuf, tx: Sender<Event>, mut out: UnboundedReceiver<String>, waker: Waker) {
    let (mut wait, mut told) = (200, String::new());
    loop {
        // Another computer's: not till there is a line to it, which says itself what is in the way.
        if let Some(Err(why)) = crate::remote::daemon_there() {
            if why != told {
                told.clone_from(&why);
                if tx.send(Event::Dropped(why)).is_err() {
                    return;
                }
                waker.wake();
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
            wait = 200;
            continue;
        }
        told.clear();
        // Another language than this window's: not till it is changed for one that has it.
        if !crate::update::speaks(&home) {
            tokio::time::sleep(Duration::from_millis(300)).await;
            continue;
        }
        let why = match talk(&home, &tx, &mut out, &waker, &mut wait).await {
            // The window is gone.
            Ok(()) => return,
            Err(e) => e,
        };
        if tx.send(Event::Dropped(why)).is_err() {
            return;
        }
        waker.wake();
        tokio::time::sleep(Duration::from_millis(wait)).await;
        wait = (wait * 2).min(5000);
        // Asked for while it was away: asked again once joined, not sent late.
        while out.try_recv().is_ok() {}
    }
}

#[cfg(not(target_arch = "wasm32"))]
async fn talk(home: &std::path::Path, tx: &Sender<Event>, out: &mut UnboundedReceiver<String>, waker: &Waker, wait: &mut u64) -> Result<(), String> {
    // Read each time: a daemon started again has another port and token.
    let info: Value = match crate::remote::daemon_there() {
        Some(there) => there?,
        None => {
            let info = crate::sys::fs::read(home.join("daemon.json")).map_err(|e| format!("{}: {e}", home.join("daemon.json").display()))?;
            serde_json::from_slice(&info).map_err(|e| e.to_string())?
        }
    };
    let url = format!("ws://127.0.0.1:{}/ws?token={}", info["port"], info["token"].as_str().unwrap_or_default());
    // A chat can come in one message of many MB.
    let config = tokio_tungstenite::tungstenite::protocol::WebSocketConfig::default().max_message_size(None).max_frame_size(None);
    let (ws, _) = tokio_tungstenite::connect_async_with_config(url, Some(config), true).await.map_err(|e| e.to_string())?;
    let (mut to, mut from) = ws.split();
    *wait = 200;
    if tx.send(Event::Joined).is_err() {
        return Ok(());
    }
    waker.wake();
    loop {
        tokio::select! {
            m = from.next() => match m {
                Some(Ok(Message::Text(t))) => {
                    let Ok(v) = serde_json::from_str(&t) else { continue };
                    if tx.send(Event::Got(v)).is_err() {
                        return Ok(());
                    }
                    waker.wake();
                }
                Some(Ok(Message::Close(_))) | None => return Err("the daemon closed the line".into()),
                Some(Ok(_)) => {}
                Some(Err(e)) => return Err(e.to_string()),
            },
            m = out.recv() => match m {
                Some(m) => to.send(Message::text(m)).await.map_err(|e| e.to_string())?,
                None => return Ok(()),
            },
        }
    }
}

/// In a browser: the page's own WebSocket, joined again when it drops.
#[cfg(target_arch = "wasm32")]
mod page {
    use super::*;
    use wasm_bindgen::{closure::Closure, prelude::wasm_bindgen, JsCast};

    #[wasm_bindgen]
    extern "C" {
        #[wasm_bindgen(js_name = recursionAuthorized)]
        async fn authorized() -> wasm_bindgen::JsValue;
    }

    /// What the socket said: joined, a message, or gone.
    enum Said {
        Open,
        Text(String),
        Gone,
    }

    pub async fn run(tx: Sender<Event>, mut out: UnboundedReceiver<String>, waker: Waker) {
        let mut wait = 200;
        loop {
            let (say, mut said) = unbounded_channel();
            if let Ok(ws) = web_sys::WebSocket::new(&crate::remote::address("ws", "/ws", "")) {
                let (a, b, c) = (say.clone(), say.clone(), say);
                let open = Closure::<dyn FnMut()>::new(move || drop(a.send(Said::Open)));
                let got = Closure::<dyn FnMut(web_sys::MessageEvent)>::new(move |e: web_sys::MessageEvent| drop(e.data().as_string().map(|t| b.send(Said::Text(t)))));
                let gone = Closure::<dyn FnMut()>::new(move || drop(c.send(Said::Gone)));
                ws.set_onopen(Some(open.as_ref().unchecked_ref()));
                ws.set_onmessage(Some(got.as_ref().unchecked_ref()));
                ws.set_onclose(Some(gone.as_ref().unchecked_ref()));
                let mut up = false;
                loop {
                    tokio::select! {
                        s = said.recv() => match s {
                            Some(Said::Open) => {
                                (up, wait) = (true, 200);
                                let _ = tx.send(Event::Joined);
                            }
                            Some(Said::Text(t)) => if let Ok(v) = serde_json::from_str(&t) {
                                let _ = tx.send(Event::Got(v));
                            },
                            Some(Said::Gone) | None => break,
                        },
                        m = out.recv(), if up => match m {
                            Some(m) => drop(ws.send_with_str(&m)),
                            None => return,
                        },
                    }
                    waker.wake();
                }
                ws.set_onopen(None);
                ws.set_onmessage(None);
                ws.set_onclose(None);
            }
            if authorized().await.as_bool() == Some(false) {
                return;
            }
            if tx.send(Event::Dropped(tr!("還沒連上 {}", crate::remote::host()))).is_err() {
                return;
            }
            waker.wake();
            crate::sys::pause(wait).await;
            wait = (wait * 2).min(5000);
            // Asked for while it was away: asked again once joined, not sent late.
            while out.try_recv().is_ok() {}
        }
    }
}
