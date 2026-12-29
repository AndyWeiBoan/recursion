//! A token of `claude setup-token` as a Claude account (the daemon's claude_token.rs): pasted,
//! tested, and only then saved.

use crate::look::look;
use crate::view::{Act, Window};
use cpui::Ui;
use serde_json::{json, Value};

/// The token being entered. Gone with its window: it is kept nowhere here.
#[derive(Default)]
pub struct Entry {
    /// The account whose token it is to replace; none: a new one.
    account: Option<String>,
    /// What the human calls it: a token doesn't tell whose account it is.
    name: String,
    /// The name it had.
    was: String,
    text: String,
    /// Which answer of the daemon's is waited for.
    rid: String,
    asked: usize,
    testing: bool,
    saving: bool,
    /// What the last test said, and of which text.
    tested: Option<(String, Result<(), String>)>,
}

impl Entry {
    /// The daemon's answer to a test or a save. Whether it is saved, in a file or not.
    fn hear(&mut self, m: &Value) -> Option<bool> {
        if m["rid"].as_str() != Some(&self.rid) {
            return None;
        }
        let why = m["error"].as_str().map(str::to_string);
        (self.testing, self.saving) = (false, false);
        if m["saved"] == true {
            return Some(m["file"] == true);
        }
        self.tested = Some((self.text.clone(), why.map_or(Ok(()), Err)));
        None
    }

    fn ask(&mut self, test: bool) -> Act {
        self.asked += 1;
        self.rid = format!("token-{}-{}", crate::look::now(), self.asked);
        (self.testing, self.saving) = (test, !test);
        if test {
            self.tested = None;
            return Act::Quiet(json!({ "t": "claude_token_test", "token": self.text, "rid": self.rid }));
        }
        Act::Quiet(json!({ "t": "claude_token_save", "token": self.text, "account": self.account, "name": self.name.trim(), "rid": self.rid }))
    }
}

impl Window {
    pub fn enter_token(&mut self, ui: &mut Ui<'_>, account: Option<String>) {
        let name = self.model.accounts.iter().flatten().find(|a| Some(&a.id) == account.as_ref()).map(|a| a.name.clone()).unwrap_or_default();
        self.token = Some(Entry { account, was: name.clone(), name, ..Entry::default() });
        ui.open_dialog("token");
    }

    pub fn token_dialog(&mut self, ui: &mut Ui<'_>) {
        let news = std::mem::take(&mut self.model.token_news);
        let Some(e) = &mut self.token else { return };
        if let Some(file) = news.iter().find_map(|m| e.hear(m)) {
            self.acts.push(Act::Say(if file { tr!("已儲存。系統鑰匙圈不能用，所以存成只有你能讀的檔案。").into() } else { tr!("已儲存 Claude token").into() }));
            ui.close_dialog("token");
            self.token = None;
            return;
        }
        let l = look(ui);
        let far = self.far.as_deref();
        let taken = self.model.accounts.iter().flatten().any(|a| a.kind == "claude" && a.name == e.name.trim() && Some(&a.id) != e.account.as_ref());
        let (mut act, mut done) = (None, false);
        ui.dialog("token").title(if e.account.is_some() { tr!("更換 Claude token") } else { tr!("輸入 Claude token") }).children(|ui| {
            ui.column().w_fill().gap(12).children(|ui| {
                ui.text(tr!("在終端機執行 claude setup-token，把得到的 token 貼到這裡。")).text_size(13).line_height(20).text_color(l.dim).w_fill();
                let busy = e.testing || e.saving;
                let field = |ui: &mut Ui<'_>, name: &str| {
                    ui.text(name).text_size(12.5).font_semibold();
                };
                let enter = ui.column().w_fill().gap(6).children(|ui| {
                    field(ui, tr!("名稱"));
                    let named = ui.text_input(&mut e.name).aria_label(tr!("名稱")).placeholder(tr!("例如：公司帳號")).w_fill().autofocus().submitted();
                    ui.text(tr!("token 查不到是哪個帳號，取個你認得的名字。")).text_size(12).text_color(l.dim).w_fill();
                    named
                });
                let enter = ui.column().w_fill().gap(6).children(|ui| {
                    field(ui, "Token");
                    ui.text_input(&mut e.text).aria_label("Claude token").password().placeholder(if e.account.is_some() { tr!("只改名稱的話，這裡留空") } else { "sk-ant-oat01-…" }).w_fill().submitted()
                }) || enter;
                let said = e.tested.as_ref().filter(|(of, _)| *of == e.text).map(|(_, r)| r.clone());
                let passed = matches!(said, Some(Ok(())));
                let named = !e.name.trim().is_empty() && !taken;
                let (text, ink) = match &said {
                    _ if taken => (tr!("已經有帳號用這個名稱了。").to_string(), l.err),
                    _ if e.testing => (tr!("測試中…").to_string(), l.dim),
                    _ if e.saving => (tr!("儲存中…").to_string(), l.dim),
                    Some(Ok(())) if !named => (tr!("✓ 可以用，再取個名稱就能儲存。").to_string(), l.ok),
                    Some(Ok(())) => (tr!("✓ 可以用").to_string(), l.ok),
                    Some(Err(why)) => (why.clone(), l.err),
                    None => (far.map_or(tr!("會存在這台電腦的系統鑰匙圈。").to_string(), |h| tr!("會存在 {h} 的系統鑰匙圈。")), l.dim),
                };
                ui.text(text).text_size(12.5).line_height(19).text_color(ink).selectable().w_fill();
                let (some, good) = (!e.text.trim().is_empty() && !busy, passed && named && !busy);
                // Only its name: nothing to test.
                let only = e.account.is_some() && e.text.trim().is_empty() && named && e.name.trim() != e.was;
                ui.row().w_fill().gap(8).children(|ui| {
                    ui.spacer();
                    let test = ui.button("Test").outline().disabled(!some).clicked();
                    let save = ui.button("Save").primary().disabled(!good && !only).clicked();
                    if only && (save || enter) {
                        act = Some(Act::Send(json!({ "t": "account_rename", "account": e.account, "name": e.name.trim() })));
                        done = true;
                    } else if save || enter && good {
                        act = Some(e.ask(false));
                    } else if test || enter && some && !passed {
                        act = Some(e.ask(true));
                    }
                });
            });
        });
        self.acts.extend(act);
        if done {
            ui.close_dialog("token");
            self.token = None;
            return;
        }
        if !ui.is_dialog_open("token") {
            self.token = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_answer_waited_for_counts_and_only_for_that_text() {
        let mut e = Entry { text: "a".into(), ..Entry::default() };
        let Act::Quiet(m) = e.ask(true) else { panic!() };
        assert_eq!((m["t"].as_str(), m["token"].as_str()), (Some("claude_token_test"), Some("a")));
        assert_eq!(e.hear(&json!({ "rid": "other", "ok": true })), None);
        assert!(e.testing);
        assert_eq!(e.hear(&json!({ "rid": m["rid"], "ok": false, "error": "no" })), None);
        assert_eq!((e.testing, e.tested.clone()), (false, Some(("a".into(), Err("no".into())))));
        let Act::Quiet(m) = e.ask(false) else { panic!() };
        assert_eq!(e.hear(&json!({ "rid": m["rid"], "saved": true, "file": true, "error": null })), Some(true));
    }
}
