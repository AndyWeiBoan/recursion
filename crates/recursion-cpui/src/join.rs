//! One more agent for a chat, in the rows an agent's own settings have (AddAgentBody in
//! ui/src/SettingsWindow.tsx).

use crate::icons;
use crate::look::{avatar, Look};
use crate::gear::part;
use crate::model::Account;
use crate::settings::{card, choose, mark, row, rule, value};
use crate::view::{Act, Window};
use cpui::Ui;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// What the last one added was: the next starts from it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Last {
    kind: String,
    mode: String,
    claude_model: String,
    codex_model: String,
}

impl Last {
    fn model(&self, kind: &str) -> String {
        match kind {
            "claude" => self.claude_model.clone(),
            "codex" => self.codex_model.clone(),
            _ => String::new(),
        }
    }
}

#[derive(Debug, Default)]
pub struct Join {
    kind: String,
    alias: String,
    /// The name is the human's own, not one made for it.
    named: bool,
    model: String,
    mode: String,
    account: String,
    effort: String,
    prompt: String,
    /// Asked for, and not there yet; why it couldn't be.
    sent: bool,
    fail: String,
}

impl Join {
    /// It couldn't be added: the form stays as it was filled in, and says why.
    pub fn refused(&mut self, why: &str) -> bool {
        if !std::mem::take(&mut self.sent) {
            return false;
        }
        self.fail = why.into();
        true
    }
}

fn who() -> [(&'static str, &'static str); 3] {
    [("claude", "Claude"), ("codex", "Codex"), ("acp", tr!("本機模型"))]
}

impl Window {
    pub fn begin_join(&mut self) {
        let last = &self.prefs.last_agent;
        let some = |s: &str, or: &str| if s.is_empty() { or.to_string() } else { s.to_string() };
        let kind = some(&last.kind, "claude");
        self.mat.set.join = Some(Join { model: last.model(&kind), mode: some(&last.mode, "edits"), kind, ..Join::default() });
    }

    fn free(&self, panel: &str, kind: &str) -> String {
        // The built-in agent goes by @local, not the protocol it speaks.
        let base = if kind == "acp" { "local" } else { kind };
        let taken = |a: &String| self.model.roster.get(panel).into_iter().chain(self.model.chats.get(panel).map(|c| &c.members)).flatten().any(|m| m.alias.eq_ignore_ascii_case(a));
        std::iter::once(base.to_string()).chain((2..).map(|n| format!("{base}{n}"))).find(|a| !taken(a)).unwrap_or_default()
    }

    /// What adds an agent of a kind as the last of it was, by an account that is logged in; none has it: nothing.
    pub fn quick(&self, panel: &str, kind: &str) -> Option<Value> {
        let all = self.model.accounts.as_deref().unwrap_or_default();
        let a = all.iter().find(|a| a.kind == kind && a.logged_in).or_else(|| all.iter().find(|a| a.kind == kind))?;
        let last = &self.prefs.last_agent;
        let model = Some(last.model(kind)).filter(|m| !m.is_empty());
        let mode = if last.mode.is_empty() { "edits" } else { &last.mode };
        Some(json!({ "t": "ws_add_agent", "panel": panel, "kind": kind, "alias": self.free(panel, kind), "model": model, "account": a.id, "mode": mode }))
    }

    /// What one added so would be: its model, what it may do, and whose it is where there are several.
    pub fn quick_says(&self, kind: &str) -> String {
        let last = &self.prefs.last_agent;
        let model = last.model(kind);
        let model = self.model.offers.get(kind).and_then(|o| o.iter().find(|o| o.value == model)).map_or(if model.is_empty() { tr!("預設模型").into() } else { model }, |o| o.label.clone());
        let all = crate::settings::modes();
        let mode = all.iter().find(|m| m.0 == last.mode).unwrap_or(&all[1]).1;
        let of: Vec<_> = self.model.accounts.iter().flatten().filter(|a| a.kind == kind).collect();
        let whose = of.iter().find(|a| a.logged_in).filter(|_| of.len() > 1).map(|a| if a.name.is_empty() { a.email.clone() } else { a.name.clone() });
        [Some(model), Some(mode.into()), whose].into_iter().flatten().filter(|s: &String| !s.is_empty()).collect::<Vec<_>>().join(" · ")
    }

    /// The form an agent is added by, to a chat.
    pub fn join(&mut self, ui: &mut Ui<'_>, l: Look, panel: &str) {
        let Some(mut j) = self.mat.set.join.take() else { return };
        let some = |s: &str| if s.trim().is_empty() { Value::Null } else { json!(s) };
        let here = |w: &Window, a: &str| w.model.chats.get(panel).is_some_and(|c| c.members.iter().any(|m| m.alias.eq_ignore_ascii_case(a.trim())));
        if j.sent && here(self, &j.alias) {
            // It came: back to the list, where it is. An older daemon, of another computer, doesn't
            // take how hard it thinks and what it is told: that is set after.
            if let Some(m) = self.model.chats[panel].members.iter().find(|m| m.alias.eq_ignore_ascii_case(j.alias.trim())) {
                if !j.effort.is_empty() && m.effort.is_empty() || !j.prompt.trim().is_empty() && m.prompt.is_empty() {
                    self.acts.push(Act::Send(crate::settings::agent(panel, m, json!({ "effort": some(&j.effort), "prompt": j.prompt.trim() }))));
                }
            }
            self.mat.set.path.pop();
            return;
        }
        let all = self.model.accounts.clone().unwrap_or_default();
        let of = |kind: &str| all.iter().filter(|a| a.kind == kind && (kind != "acp" || !a.url.is_empty())).cloned().collect::<Vec<_>>();
        // A kind with no account can't be added: the form starts on one that has.
        if !all.is_empty() && of(&j.kind).is_empty() {
            if let Some((k, _)) = who().into_iter().find(|(k, _)| !of(k).is_empty()) {
                (j.kind, j.model, j.account) = (k.into(), self.prefs.last_agent.model(k), String::new());
            }
        }
        if !j.named && !j.sent {
            j.alias = self.free(panel, &j.kind);
        }
        self.ask_clis();
        let (mut done, mut add, mut picked) = (false, false, None);
        ui.column().fill().children(|ui| {
            ui.scroll().fill().px(14).pb(20).gap(8).children(|ui| {
                if !j.fail.is_empty() {
                    ui.row().w_fill().px(12).py(10).gap(8).rounded(10).border(1, l.warn.alpha(0.5)).items_start().children(|ui| {
                        ui.icon(icons::WARN).size(15).text_color(l.warn);
                        ui.text(tr!("沒有加成功：{}。你選的都還在，可以再按一次。", j.fail.trim_end_matches(['。', '.']))).text_size(13).line_height(19).w_fill();
                    });
                }
                if let Some(act) = crate::settings::missing(ui, l, self.model.clis.as_ref(), &j.kind) {
                    self.acts.push(act);
                }
                part(ui, l, tr!("基本"), |_| {});
                card(ui, l, |ui| picked = self.join_rows(ui, l, &mut j, &of));
                let twin = !j.sent && here(self, &j.alias);
                let bad = if j.alias.trim().is_empty() || j.alias.chars().any(|c| !(c.is_alphanumeric() || c == '_' || c == '-')) { tr!("名字不能空著，也不能有空白或符號") } else if twin { tr!("這個聊天已經有同名的 agent") } else { "" };
                if !bad.is_empty() {
                    ui.row().w_fill().px(2).children(|ui| drop(ui.text(bad).text_size(12.5).text_color(l.err)));
                }
                part(ui, l, tr!("權限"), |_| {});
                if let Some(mode) = crate::gear::mode_rows(ui, l, &j.mode) {
                    j.mode = mode.into();
                }
                part(ui, l, tr!("只給它的指示"), |_| {});
                ui.text_input(&mut j.prompt).aria_label(tr!("只給它的指示")).placeholder(tr!("可以先空著，之後再寫")).multiline(3).max_rows(10).w_fill();
                j.fail = if !bad.is_empty() { String::new() } else { std::mem::take(&mut j.fail) };
                add = bad.is_empty();
            });
            ui.column().w_fill().h(1).bg(l.line).children(|_| {});
            ui.row().w_fill().h(52).px(14).gap(8).items_center().justify_end().children(|ui| {
                done = ui.button(tr!("取消")).ghost().small().clicked();
                let mut th = ui.theme();
                (th.accent, th.accent_foreground) = (th.foreground, th.background);
                let name = if j.alias.trim().is_empty() { "…" } else { j.alias.trim() };
                let ready = add && !j.sent && picked.as_ref().is_some_and(|a| a.logged_in) && (j.kind != "acp" || !j.model.is_empty());
                let text = if j.sent { tr!("加入中…").into() } else { tr!("加入 @{name}") };
                add = ui.with_theme(th, |ui| ui.button(text).primary().small().disabled(!ready).clicked());
            });
        });
        if done {
            self.mat.set.path.pop();
            return;
        }
        if let (true, Some(a)) = (add, picked) {
            self.acts.push(Act::Send(json!({ "t": "ws_add_agent", "panel": panel, "kind": j.kind, "alias": j.alias.trim(), "model": some(&j.model), "account": a.id, "mode": j.mode, "effort": some(&j.effort), "prompt": j.prompt.trim() })));
            (j.sent, j.fail) = (true, String::new());
            if j.kind != "acp" {
                let last = &mut self.prefs.last_agent;
                *(if j.kind == "claude" { &mut last.claude_model } else { &mut last.codex_model }) = j.model.clone();
                (last.kind, last.mode) = (j.kind.clone(), j.mode.clone());
            }
        }
        self.mat.set.join = Some(j);
    }

    /// What it is, and the account it would be added by.
    fn join_rows(&mut self, ui: &mut Ui<'_>, l: Look, j: &mut Join, of: &dyn Fn(&str) -> Vec<Account>) -> Option<Account> {
        let kind = who().into_iter().find(|w| w.0 == j.kind).map_or("", |w| w.1);
        let (_, r) = ui.row().w_fill().min_h(46).px(14).gap(10).items_center().hover(|s| s.bg(l.lit(0.35))).children_with_response(|ui| {
            ui.row().w(20).center().children(mark(icons::AGENTS, l));
            ui.text(tr!("種類")).text_size(14);
            ui.spacer();
            avatar(ui, &j.kind, 16);
            value(ui, l, kind, true);
        });
        let kinds: Vec<_> = who().into_iter().filter(|(k, _)| !of(k).is_empty()).map(|(k, n)| (k, n, "")).collect();
        if let Some(k) = choose(ui, &r, &j.kind, kinds).filter(|k| *k != j.kind) {
            (j.model, j.account, j.effort) = (self.prefs.last_agent.model(&k), String::new(), String::new());
            j.kind = k;
        }
        rule(ui, l);
        row(ui, l, false, mark(icons::USER, l), tr!("名字"), |ui| {
            ui.row().w(180).children(|ui| {
                if ui.text_input(&mut j.alias).small().w_fill().changed() {
                    j.named = true;
                    j.alias = j.alias.trim_start_matches('@').into();
                }
            });
        });
        rule(ui, l);
        let accounts = of(&j.kind);
        let picked = accounts.iter().find(|a| a.id == j.account).or_else(|| accounts.iter().find(|a| a.logged_in)).or(accounts.first()).cloned();
        let named = |a: &crate::model::Account| {
            let own = [&a.name, &a.email, &a.url].into_iter().find(|s| !s.is_empty()).map_or(tr!("新帳號"), |s| s.as_str());
            let state = if !a.logged_in { if a.kind == "acp" { tr!("（連不上）") } else { tr!("（還沒登入）") } } else if a.expired.is_some() { tr!("（需要重新登入）") } else { "" };
            format!("{own}{state}")
        };
        let what = if j.kind == "acp" { tr!("伺服器") } else { tr!("帳號") };
        match &picked {
            Some(a) if accounts.len() > 1 => {
                let names: Vec<(String, String)> = accounts.iter().map(|a| (a.id.clone(), named(a))).collect();
                let r = row(ui, l, false, mark(icons::KEY, l), what, |ui| value(ui, l, &named(a), true));
                if let Some(v) = choose(ui, &r, &a.id, names.iter().map(|(i, n)| (i.as_str(), n.as_str(), ""))) {
                    j.account = v;
                    if j.kind == "acp" {
                        j.model.clear();
                    }
                }
            }
            _ => {
                let name = picked.as_ref().map_or(tr!("還沒有這種帳號").into(), &named);
                row(ui, l, false, mark(icons::KEY, l), what, |ui| ui.row().max_w(200).children(|ui| drop(ui.text(&name).text_size(13.5).text_color(l.dim).truncate())));
            }
        }
        rule(ui, l);
        let mut models: Vec<(String, String, String)> = vec![];
        let mut waiting = false;
        if j.kind == "acp" {
            // A local server's own models: asked of the one picked.
            if let Some(a) = &picked {
                match self.model.served.get(&a.id) {
                    Some(Some(all)) => models = all.iter().map(|(id, loaded)| (id.clone(), if *loaded { tr!("{id} · 已載入") } else { id.clone() }, String::new())).collect(),
                    Some(None) => waiting = true,
                    None => {
                        waiting = true;
                        self.model.served.insert(a.id.clone(), None);
                        self.acts.push(Act::Quiet(json!({ "t": "server_models", "account": a.id })));
                    }
                }
                if j.model.is_empty() {
                    j.model = self.model.served.get(&a.id).cloned().flatten().and_then(|all| all.iter().find(|m| m.1).or(all.first()).map(|m| m.0.clone())).unwrap_or_default();
                }
            }
        } else {
            models = self.model.offers.get(&j.kind).into_iter().flatten().map(|o| (o.value.clone(), o.label.clone(), o.description.clone())).collect();
        }
        let now = match models.iter().find(|m| m.0 == j.model) {
            Some(m) => m.1.clone(),
            None if waiting => tr!("正在問伺服器…").into(),
            None if j.kind == "acp" => tr!("沒有模型").into(),
            None if j.model.is_empty() => tr!("預設模型").into(),
            None => j.model.clone(),
        };
        let r = row(ui, l, false, mark(icons::SKILL, l), tr!("模型"), |ui| value(ui, l, &now, true));
        if let Some(v) = choose(ui, &r, &j.model, models.iter().map(|m| (m.0.as_str(), m.1.as_str(), m.2.as_str()))) {
            j.model = v;
        }
        if let Some(a) = picked.as_ref().filter(|a| !a.logged_in && a.kind != "acp") {
            rule(ui, l);
            ui.row().w_fill().px(14).py(9).gap(8).items_center().children(|ui| {
                crate::settings::hint(ui, l, tr!("這個帳號還沒登入，登入後就能加。"));
                if crate::settings::small(ui, tr!("登入"), true) {
                    self.acts.push(Act::Send(json!({ "t": "account_login", "account": a.id })));
                }
            });
        }
        if let Some(o) = self.model.offers.get(&j.kind).and_then(|all| all.iter().find(|o| o.value == j.model && !o.efforts.is_empty())) {
            rule(ui, l);
            if !o.efforts.contains(&j.effort) {
                j.effort.clear();
            }
            if let Some(v) = crate::gear::efforts(ui, l, &j.effort, &o.default_effort, &o.efforts) {
                j.effort = v;
            }
        }
        picked
    }
}
