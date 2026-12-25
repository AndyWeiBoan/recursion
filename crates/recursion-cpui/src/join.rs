//! One more agent for a chat, in the rows an agent's own settings have (AddAgentBody in
//! ui/src/SettingsWindow.tsx).

use crate::icons;
use crate::look::{avatar, Look};
use crate::settings::{choose, mark, mode_icon, row, rule, value, modes};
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
    /// The chat it joins.
    to: String,
    kind: String,
    alias: String,
    /// The name is the human's own, not one made for it.
    named: bool,
    model: String,
    mode: String,
    account: String,
}

fn who() -> [(&'static str, &'static str); 3] {
    [("claude", "Claude"), ("codex", "Codex"), ("acp", tr!("本機模型"))]
}

impl Window {
    pub fn begin_join(&mut self, panel: &str) {
        let last = &self.prefs.last_agent;
        let some = |s: &str, or: &str| if s.is_empty() { or.to_string() } else { s.to_string() };
        let kind = some(&last.kind, "claude");
        self.set.join = Some(Join { to: panel.into(), model: last.model(&kind), mode: some(&last.mode, "edits"), kind, ..Join::default() });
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

    pub fn join(&mut self, ui: &mut Ui<'_>, l: Look, panel: &str) {
        let Some(mut j) = self.set.join.take() else { return };
        let all = self.model.accounts.clone().unwrap_or_default();
        let of = |kind: &str| all.iter().filter(|a| a.kind == kind && (kind != "acp" || !a.url.is_empty())).cloned().collect::<Vec<_>>();
        // A kind with no account can't be added: the form starts on one that has.
        if !all.is_empty() && of(&j.kind).is_empty() {
            if let Some((k, _)) = who().into_iter().find(|(k, _)| !of(k).is_empty()) {
                (j.kind, j.model, j.account) = (k.into(), self.prefs.last_agent.model(k), String::new());
            }
        }
        if !j.named {
            j.alias = self.free(&j.to, &j.kind);
        }
        let chats: Vec<(String, String)> = self.project_of(panel).into_iter().flat_map(|p| &p.chats).filter(|c| c.kind == crate::model::Kind::Chat).map(|c| (c.panel.clone(), c.title.clone())).collect();
        if chats.len() > 1 {
            let now = self.title_of(&j.to).to_string();
            let r = row(ui, l, true, mark(icons::CHAT, l), tr!("加到哪個群聊"), |ui| value(ui, l, &now, true));
            if let Some(v) = choose(ui, &r, &j.to, chats.iter().map(|(p, t)| (p.as_str(), t.as_str(), ""))) {
                j.to = v;
            }
            rule(ui, l);
        }
        row(ui, l, true, mark(icons::AGENTS, l), tr!("種類"), |ui| {
            ui.row().p(2).gap(2).rounded(8).border(1, l.line).children(|ui| {
                for (kind, name) in who() {
                    ui.key(kind, |ui| {
                        let (on, can, th) = (j.kind == kind, !of(kind).is_empty(), ui.theme());
                        let half = ui.row().h(24).px(9).gap(6).items_center().rounded(6).opacity(if can { 1.0 } else { 0.35 }).when(on, |r| r.bg(l.lit(0.9)));
                        let (_, r) = half.children_with_response(|ui| {
                            avatar(ui, kind, 14);
                            ui.text(name).text_size(12.5).text_color(if on { th.foreground } else { l.dim });
                        });
                        if !can {
                            ui.tooltip(&r, tr!("Recursion 裡還沒有 {name} 帳號，先到「設定 → 帳號」新增"));
                        } else if r.clicked() && !on {
                            (j.kind, j.model, j.account) = (kind.into(), self.prefs.last_agent.model(kind), String::new());
                        }
                    });
                }
            });
        });
        rule(ui, l);
        row(ui, l, true, mark(icons::USER, l), tr!("別名"), |ui| {
            ui.row().w(200).children(|ui| {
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
                let r = row(ui, l, true, mark(icons::KEY, l), what, |ui| value(ui, l, &named(a), true));
                if let Some(v) = choose(ui, &r, &a.id, names.iter().map(|(i, n)| (i.as_str(), n.as_str(), ""))) {
                    j.account = v;
                    if j.kind == "acp" {
                        j.model.clear();
                    }
                }
            }
            _ => {
                let name = picked.as_ref().map_or(tr!("還沒有這種帳號").into(), &named);
                row(ui, l, true, mark(icons::KEY, l), what, |ui| drop(ui.text(&name).text_size(13.5).text_color(l.dim).truncate()));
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
        let r = row(ui, l, true, mark(icons::SKILL, l), tr!("模型"), |ui| value(ui, l, &now, true));
        if let Some(v) = choose(ui, &r, &j.model, models.iter().map(|m| (m.0.as_str(), m.1.as_str(), m.2.as_str()))) {
            j.model = v;
        }
        rule(ui, l);
        let all = modes();
        let mode = all.iter().find(|x| x.0 == j.mode).unwrap_or(&all[1]);
        let r = row(ui, l, true, mark(mode_icon(mode.0), l), tr!("權限"), |ui| {
            if mode.0 == "auto" {
                ui.icon(icons::WARN).size(13).text_color(l.warn);
            }
            value(ui, l, mode.1, true);
        });
        if let Some(v) = choose(ui, &r, mode.0, modes()) {
            j.mode = v;
        }
        rule(ui, l);
        let ready = !j.alias.trim().is_empty() && picked.is_some() && (j.kind != "acp" || !j.model.is_empty());
        let (mut done, mut add) = (false, false);
        ui.row().w_fill().h(48).px(14).gap(8).items_center().justify_end().children(|ui| {
            done = ui.button(tr!("取消")).ghost().small().clicked();
            let mut th = ui.theme();
            (th.accent, th.accent_foreground) = (th.foreground, th.background);
            let name = if j.alias.trim().is_empty() { "…" } else { j.alias.trim() };
            add = ui.with_theme(th, |ui| ui.button(tr!("加入 @{name}")).primary().small().disabled(!ready).clicked());
        });
        if let (true, Some(a)) = (add, picked) {
            let model = if j.model.is_empty() { Value::Null } else { json!(j.model) };
            self.acts.push(Act::Send(json!({ "t": "ws_add_agent", "panel": j.to, "kind": j.kind, "alias": j.alias.trim(), "model": model, "account": a.id, "mode": j.mode })));
            if j.kind != "acp" {
                let last = &mut self.prefs.last_agent;
                *(if j.kind == "claude" { &mut last.claude_model } else { &mut last.codex_model }) = j.model.clone();
                (last.kind, last.mode) = (j.kind.clone(), j.mode.clone());
            }
            if j.to != panel {
                self.acts.push(Act::Open(j.to.clone()));
            }
        } else if !done {
            self.set.join = Some(j);
        }
    }
}
