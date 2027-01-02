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
    /// Which answer of the daemon's is waited for.
    rid: String,
    asked: usize,
    /// Of which address and key the last test was, and what it said: how many models, or why not.
    tested: Option<((String, String), Option<Result<usize, String>>)>,
}

impl Entry {
    /// Whether the daemon says it is saved.
    fn hear(&mut self, m: &Value) -> bool {
        if m["t"] == "server_saved" {
            return true;
        }
        if let Some((_, r)) = self.tested.as_mut().filter(|_| m["rid"].as_str() == Some(&self.rid)) {
            *r = Some(if m["ok"] == true { Ok(m["models"].as_array().map_or(0, Vec::len)) } else { Err(m["error"].as_str().unwrap_or_default().into()) });
        }
        false
    }

    fn test(&mut self) -> Act {
        self.asked += 1;
        self.rid = format!("server-{}-{}", crate::look::now(), self.asked);
        self.tested = Some(((self.url.clone(), self.key.clone()), None));
        Act::Quiet(json!({ "t": "server_test", "url": self.url.trim(), "key": some(&self.key), "account": self.account, "rid": self.rid }))
    }

    fn save(&self) -> Act {
        // None keeps the key it has.
        Act::Send(json!({ "t": "server_save", "account": self.account, "name": self.name.trim(), "url": self.url.trim(), "key": some(&self.key) }))
    }
}

fn some(s: &str) -> Option<&str> {
    Some(s.trim()).filter(|s| !s.is_empty())
}

impl Window {
    pub fn enter_server(&mut self, ui: &mut Ui<'_>, a: Option<&Account>) {
        self.server = Some(match a {
            Some(a) => Entry { account: Some(a.id.clone()), name: a.name.clone(), url: a.url.clone(), ..Entry::default() },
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
                    enter |= ui.text_input(&mut e.key).aria_label("API key").password().placeholder(if e.account.is_some() { tr!("留空就沿用原本的") } else { "" }).w_fill().submitted();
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
                let (there, busy) = (!e.url.trim().is_empty(), matches!(said, Some(None)));
                let ready = there && !e.name.trim().is_empty();
                ui.row().w_fill().gap(8).children(|ui| {
                    ui.spacer();
                    done = ui.button(tr!("取消")).ghost().clicked();
                    if ui.button(tr!("測試連線")).outline().disabled(!there || busy).clicked() {
                        act = Some(e.test());
                    }
                    if ui.button(tr!("儲存")).primary().disabled(!ready).clicked() || enter && ready {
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
        let mut e = Entry { account: Some("a".into()), name: " Ollama ".into(), url: "http://x/v1".into(), ..Entry::default() };
        let Act::Quiet(m) = e.test() else { panic!() };
        assert_eq!((m["t"].as_str(), m["key"].as_str(), m["account"].as_str()), (Some("server_test"), None, Some("a")));
        assert!(!e.hear(&json!({ "t": "server_test", "rid": "other", "ok": true, "models": [] })));
        assert!(matches!(e.tested, Some((_, None))));
        assert!(!e.hear(&json!({ "t": "server_test", "rid": m["rid"], "ok": true, "models": [{}, {}] })));
        assert!(matches!(e.tested, Some((_, Some(Ok(2))))));
        let Act::Send(m) = e.save() else { panic!() };
        assert_eq!(m, json!({ "t": "server_save", "account": "a", "name": "Ollama", "url": "http://x/v1", "key": null }));
        assert!(e.hear(&json!({ "t": "server_saved", "account": "a" })));
    }
}
