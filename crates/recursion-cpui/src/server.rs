//! A server of local models as an account (the daemon's servers.rs): added or changed, and tried
//! first if the human likes.

use crate::look::look;
use crate::model::Account;
use crate::view::{Act, Window};
use cpui::Ui;
use serde_json::{json, Value};

/// The server being written. Its key is kept nowhere here.
#[derive(Default)]
pub struct Entry {
    account: Option<String>,
    name: String,
    url: String,
    key: String,
    /// The address it was opened with: its key goes to no other host.
    had: String,
    /// The key as last written, and the host it was for; whether one was taken out since.
    written: (String, String),
    left: bool,
    /// Which answer of the daemon's to the test is waited for.
    rid: String,
    /// The same of a save, and what was sent.
    saving: Option<(String, [String; 3])>,
    /// Of which address and key the last test was, and what it said: how many models, or why not.
    tested: Option<((String, String), Option<Result<usize, String>>)>,
}

impl Entry {
    /// Whether the daemon says it is saved, as it is written now.
    fn hear(&mut self, m: &Value) -> bool {
        if m["t"] == "server_saved" {
            // An older daemon doesn't say which.
            let Some((_, sent)) = self.saving.take_if(|(rid, _)| m["rid"].is_null() || m["rid"] == rid.as_str()) else { return false };
            if sent == self.now() {
                return true;
            }
            // Written on since: that is saved to the same one, next time.
            self.account = m["account"].as_str().map(str::to_string);
            self.had = sent[1].clone();
            return false;
        }
        if let Some((_, r)) = self.tested.as_mut().filter(|_| m["rid"].as_str() == Some(&self.rid)) {
            *r = Some(if m["ok"] == true { Ok(m["models"].as_array().map_or(0, Vec::len)) } else { Err(m["error"].as_str().unwrap_or_default().into()) });
        }
        false
    }

    fn test(&mut self) -> Act {
        self.rid = rid();
        self.tested = Some(((self.url.clone(), self.key.clone()), None));
        Act::Quiet(json!({ "t": "server_test", "url": self.url.trim(), "key": some(&self.key), "account": self.account.as_ref().filter(|_| !self.moved()), "rid": self.rid }))
    }

    fn save(&mut self) -> Act {
        let rid = rid();
        self.saving = Some((rid.clone(), self.now()));
        // None keeps the key it has; "" has none, said outright for a daemon that would keep it.
        let key = some(&self.key).or(self.moved().then_some(""));
        Act::Send(json!({ "t": "server_save", "account": self.account, "name": self.name.trim(), "url": self.url.trim(), "key": key, "rid": rid }))
    }

    fn now(&self) -> [String; 3] {
        [self.name.clone(), self.url.clone(), self.key.clone()]
    }

    /// Changed, and on another host: the key it has isn't used there.
    fn moved(&self) -> bool {
        self.account.is_some() && host(&self.url) != host(&self.had)
    }

    /// A key is for the host there was when it was written: with another it is taken out, to be
    /// written again for that one.
    fn leave_key(&mut self) {
        if self.key != self.written.0 {
            self.written = (self.key.clone(), host(&self.url));
        } else if !self.key.is_empty() && host(&self.url) != self.written.1 {
            self.key.clear();
            (self.written.0, self.left) = (String::new(), true);
        }
    }

    /// A save was refused, or the line dropped: what is waited for doesn't come.
    pub fn refused(&mut self) {
        self.saving = None;
        self.tested.take_if(|(_, r)| r.is_none());
    }
}

/// One of a kind, among all forms opened.
fn rid() -> String {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    format!("server-{}-{}", crate::look::now(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
}

/// An address up to its path, without the port that goes without saying.
fn host(url: &str) -> String {
    let h = url.trim().splitn(4, '/').take(3).collect::<Vec<_>>().join("/").to_lowercase();
    let port = if h.starts_with("https:") { ":443" } else { ":80" };
    h.strip_suffix(port).map(str::to_string).unwrap_or(h)
}

fn some(s: &str) -> Option<&str> {
    Some(s.trim()).filter(|s| !s.is_empty())
}

impl Window {
    pub fn enter_server(&mut self, ui: &mut Ui<'_>, a: Option<&Account>) {
        self.server = Some(match a {
            Some(a) => Entry { account: Some(a.id.clone()), name: a.name.clone(), url: a.url.clone(), had: a.url.clone(), ..Entry::default() },
            None => Entry { url: "http://localhost:11434/v1".into(), ..Entry::default() },
        });
        ui.open_dialog("server");
    }

    pub fn server_dialog(&mut self, ui: &mut Ui<'_>) {
        let news = std::mem::take(&mut self.model.server_news);
        for m in news.iter().filter(|m| m["t"] == "server_saved") {
            // Its models are asked for anew.
            self.model.served.remove(m["account"].as_str().unwrap_or_default());
        }
        // Sent while the line is down it would never be answered.
        let here = self.away.is_none();
        let Some(e) = &mut self.server else { return };
        if news.iter().any(|m| e.hear(m)) {
            ui.close_dialog("server");
            self.server = None;
            return;
        }
        let l = look(ui);
        let (mut act, mut done) = (None, false);
        ui.dialog("server").title(if e.account.is_some() { tr!("修改模型伺服器") } else { tr!("新增模型伺服器") }).children(|ui| {
            ui.column().w_fill().gap(12).children(|ui| {
                ui.text(tr!("Ollama、LM Studio、llama.cpp 這類 OpenAI 相容的伺服器都可以。")).text_size(13).line_height(20).text_color(l.dim).w_fill();
                let mut enter = false;
                ui.column().w_fill().gap(6).children(|ui| {
                    ui.text(tr!("名稱")).text_size(12.5).font_semibold();
                    enter |= ui.text_input(&mut e.name).aria_label(tr!("名稱")).placeholder(tr!("例如：Ollama")).w_fill().autofocus().submitted();
                });
                ui.column().w_fill().gap(6).children(|ui| {
                    ui.text(tr!("網址")).text_size(12.5).font_semibold();
                    enter |= ui.text_input(&mut e.url).aria_label(tr!("網址")).placeholder("http://localhost:11434/v1").w_fill().submitted();
                });
                ui.column().w_fill().gap(6).children(|ui| {
                    ui.text(tr!("API key（不需要就留空）")).text_size(12.5).font_semibold();
                    e.leave_key();
                let hint = if e.left || e.moved() { tr!("換了主機，原本的 key 不會沿用") } else if e.account.is_none() { "" } else { tr!("留空就沿用原本的") };
                    enter |= ui.text_input(&mut e.key).aria_label("API key").password().placeholder(hint).w_fill().submitted();
                    e.leave_key();
                });
                // Only of what is written now.
                let said = e.tested.as_ref().filter(|(of, _)| *of == (e.url.clone(), e.key.clone())).map(|(_, r)| r.clone());
                let (text, ink) = match &said {
                    None => (String::new(), l.dim),
                    Some(None) => (tr!("測試中…").into(), l.dim),
                    Some(Some(Ok(n))) => (tr!("✓ 連上了，有 {n} 個模型"), l.ok),
                    Some(Some(Err(why))) => (why.clone(), l.err),
                };
                if !text.is_empty() {
                    ui.text(text).text_size(12.5).line_height(19).text_color(ink).selectable().w_fill();
                }
                let (there, busy) = (here && !e.url.trim().is_empty(), matches!(said, Some(None)));
                let ready = there && !e.name.trim().is_empty() && e.saving.is_none();
                ui.row().w_fill().gap(8).children(|ui| {
                    ui.spacer();
                    done = ui.button(tr!("取消")).ghost().clicked();
                    if ui.button(tr!("測試連線")).outline().disabled(!there || busy).clicked() {
                        act = Some(e.test());
                    }
                    if ui.button(if e.saving.is_some() { tr!("儲存中…") } else { tr!("儲存") }).primary().disabled(!ready).clicked() || enter && ready {
                        act = Some(e.save());
                    }
                });
            });
        });
        self.acts.extend(act);
        if done {
            ui.close_dialog("server");
        }
        if done || !ui.is_dialog_open("server") {
            self.server = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_test_counts_for_what_was_tested_and_an_empty_key_keeps_the_old_one() {
        let mut e = Entry { account: Some("a".into()), name: " Ollama ".into(), url: "http://x/v1".into(), had: "http://x/v1".into(), ..Entry::default() };
        let Act::Quiet(m) = e.test() else { panic!() };
        assert_eq!((m["t"].as_str(), m["key"].as_str(), m["account"].as_str()), (Some("server_test"), None, Some("a")));
        assert!(!e.hear(&json!({ "t": "server_test", "rid": "other", "ok": true, "models": [] })));
        assert!(matches!(e.tested, Some((_, None))));
        assert!(!e.hear(&json!({ "t": "server_test", "rid": m["rid"], "ok": true, "models": [{}, {}] })));
        assert!(matches!(e.tested, Some((_, Some(Ok(2))))));
        let Act::Send(m) = e.save() else { panic!() };
        assert_eq!(m, json!({ "t": "server_save", "account": "a", "name": "Ollama", "url": "http://x/v1", "key": null, "rid": m["rid"] }));
        assert!(e.hear(&json!({ "t": "server_saved", "account": "a" })), "an older daemon's");
        assert!(!e.hear(&json!({ "t": "server_saved", "account": "a" })), "nothing is waited for");
    }

    #[test]
    fn a_late_answer_closes_no_other_form() {
        let mut a = Entry { name: "A".into(), url: "http://a/v1".into(), ..Entry::default() };
        let Act::Send(sent) = a.save() else { panic!() };
        let saved = json!({ "t": "server_saved", "account": "1", "rid": sent["rid"] });
        let mut b = Entry { name: "B".into(), url: "http://b/v1".into(), ..Entry::default() };
        assert!(!b.hear(&saved));
        let _ = b.save();
        assert!(!b.hear(&saved) && b.saving.is_some());
        // Written on while it was saved: it stays, and is the same server when saved again.
        a.url = "http://c/v1".into();
        assert!(!a.hear(&saved) && a.saving.is_none() && a.moved());
        let Act::Send(again) = a.save() else { panic!() };
        assert_eq!((again["account"].as_str(), again["key"].as_str()), (Some("1"), Some("")), "another host: without the key it had");
        let Act::Quiet(t) = a.test() else { panic!() };
        assert!(t["account"].is_null());
        // The line dropped: nothing is waited for any more.
        let _ = a.test();
        a.refused();
        assert!(a.saving.is_none() && a.tested.is_none());
    }

    #[test]
    fn a_key_stays_with_its_host() {
        let of = |url: &str| Entry { account: Some("a".into()), had: "http://a:1/v1".into(), url: url.into(), ..Entry::default() }.moved();
        assert!(!of("http://A:1/v2/") && !of(" http://a:1"));
        assert_eq!(host("https://a:443/v1"), host("https://A"));
        // A key goes with the host it was written for, tried there or not; another path keeps it.
        let mut e = Entry { url: "http://a/v1".into(), ..Entry::default() };
        let mut now = |url: &str, key: Option<&str>| {
            e.url = url.into();
            e.leave_key();
            if let Some(k) = key {
                e.key = k.into();
                e.leave_key();
            }
            (e.key.clone(), e.left)
        };
        assert_eq!(now("http://a/v1", Some("k")), ("k".into(), false));
        assert_eq!(now("http://a:80/v2", None), ("k".into(), false));
        assert_eq!(now("http://b/v1", None), (String::new(), true));
        assert_eq!(now("http://b/v1", Some("k2")).0, "k2");
        assert_eq!(now("http://a/v1", None).0, "");
        assert!(of("http://a:2/v1") && of("https://a:1/v1") && of("http://b:1/v1"));
    }
}
