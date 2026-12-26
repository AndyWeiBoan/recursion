//! The line to the daemon: its messages come in on a thread of their own and wake the window.
//! Joined again by itself when it drops.

use crate::update::Say;
use cpui::Waker;
use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Duration;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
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
    pub fn join(home: PathBuf, waker: Waker) -> Daemon {
        let (tx, events) = channel();
        let (out, rx) = unbounded_channel();
        let (update, say) = channel();
        crate::update::watch(home.clone(), tx.clone(), say, waker.clone());
        std::thread::Builder::new()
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

async fn talk(home: &std::path::Path, tx: &Sender<Event>, out: &mut UnboundedReceiver<String>, waker: &Waker, wait: &mut u64) -> Result<(), String> {
    // Read each time: a daemon started again has another port and token.
    let info: Value = match crate::remote::daemon_there() {
        Some(there) => there?,
        None => {
            let info = std::fs::read(home.join("daemon.json")).map_err(|e| format!("{}: {e}", home.join("daemon.json").display()))?;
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
