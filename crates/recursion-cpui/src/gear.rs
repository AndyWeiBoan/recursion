//! A chat's settings, slid out beside it as its map is: its agents, what it is told, and what they may
//! use; each agent has a page of its own there, and so has adding one. A change is saved as it is made.

use crate::composer::face;
use crate::extras::{layered, Kind, KINDS};
use crate::icons;
use crate::join::Join;
use crate::look::{avatar, tool, tool_if, Look};
use crate::materials::Tab;
use crate::model::Member;
use crate::settings::{self, card, chat, choose, hint, mark, mode_icon, modes, name_input, row, rule, value};
use crate::view::{Act, Window};
use cpui::{Align, Ui};
use serde_json::{json, Value};

/// A page under the first one.
#[derive(Debug, Clone, PartialEq)]
pub enum Spot {
    Agent(String),
    /// What an agent has in its context.
    Context(String),
    Add,
    /// What may be used of a kind: by the chat's agents, or by one.
    Extra(Option<String>, Kind),
    Gone,
}

#[derive(Default)]
pub struct State {
    /// The pages gone into, the one on screen last; none: the first one.
    pub path: Vec<Spot>,
    /// Asked whether the agent is to leave.
    leaving: bool,
    query: String,
    pub join: Option<Join>,
    /// What was changed last is saved, in these words.
    saved: Option<&'static str>,
}

impl State {
    pub fn go(&mut self, to: Spot) {
        self.fresh();
        self.path.push(to);
    }

    fn back(&mut self) {
        self.fresh();
        if self.path.pop() == Some(Spot::Add) {
            self.join = None;
        }
    }

    fn fresh(&mut self) {
        (self.leaving, self.saved) = (false, None);
        self.query.clear();
    }

    /// Something wasn't taken: nothing is saved, and the form of an agent that couldn't be added
    /// says why, as it was filled in. Whether it did.
    pub fn refused(&mut self, why: &str) -> bool {
        self.saved = None;
        self.join.as_mut().is_some_and(|j| j.refused(why))
    }
}

/// What a part of the page is, and at its right what can be done there.
pub fn part(ui: &mut Ui<'_>, l: Look, name: &str, f: impl FnOnce(&mut Ui<'_>)) {
    ui.row().w_fill().min_h(28).pl(2).gap(6).items_center().children(|ui| {
        ui.text(name).text_size(12.5).font_medium().text_color(l.dim);
        ui.spacer();
        f(ui);
    });
}

pub fn head(ui: &mut Ui<'_>, l: Look, title: &str, of: &str, back: bool) -> (bool, bool) {
    let (mut went, mut shut) = (false, false);
    ui.row().w_fill().h(46).pl(if back { 6 } else { 16 }).pr(10).gap(8).items_center().children(|ui| {
        if back {
            went = tool(ui, icons::FOLD.at(19.0).lit(), tr!("返回"), false).clicked();
        }
        ui.text(title).text_size(15.5).font_bold().truncate();
        ui.row().w_fill().children(|ui| drop(ui.text(of).text_size(12.5).text_color(l.dim).truncate()));
        shut = tool(ui, icons::CLOSE, tr!("關閉設定"), false).clicked();
    });
    (went, shut)
}

/// The three things an agent may be let do, each with what it means.
pub fn mode_rows(ui: &mut Ui<'_>, l: Look, now: &str) -> Option<&'static str> {
    let now = if now.is_empty() { "edits" } else { now };
    let mut to = None;
    card(ui, l, |ui| {
        for (i, (mode, name, what)) in modes().into_iter().enumerate() {
            ui.key(mode, |ui| {
                if i > 0 {
                    rule(ui, l);
                }
                let on = mode == now;
                let (_, r) = ui.row().w_fill().px(14).py(10).gap(10).items_center().hover(|s| s.bg(l.lit(0.35))).children_with_response(|ui| {
                    ui.row().w(20).center().children(mark(mode_icon(mode), l));
                    ui.column().w_fill().gap(2).children(|ui| {
                        ui.text(name).text_size(14).font_medium();
                        ui.text(what).text_size(12).line_height(17).text_color(if on && mode == "auto" { l.warn } else { l.dim }).w_fill();
                    });
                    if on {
                        ui.icon(icons::CHECK).size(15);
                    }
                });
                if r.clicked() && !on {
                    to = Some(mode);
                }
            });
        }
    });
    to
}

impl Window {
    /// Slides a chat's settings out, at their first page or at one under it.
    pub fn open_gear(&mut self, panel: &str, to: Option<Spot>) {
        if self.open.as_deref() != Some(panel) || self.set.project.is_some() {
            self.open(panel);
        }
        self.materials = Some(Tab::Set);
        self.mat.set = State::default();
        let session = self.project_of(panel).map(|p| p.id.clone());
        self.ask_extras(session.as_deref());
        self.ask_agents();
        if let Some(to) = to {
            if to == Spot::Add {
                self.begin_join();
            }
            self.mat.set.go(to);
        }
    }

    /// The accounts and the models there are.
    pub fn ask_agents(&self) {
        self.send(json!({ "t": "accounts_list" }));
        for kind in ["claude", "codex"] {
            self.send(json!({ "t": "models_list", "kind": kind }));
        }
    }

    /// The chat of the same project last talked in that has agents.
    fn like(&self, panel: &str) -> Option<String> {
        let here = |p: &String| self.model.roster.get(p).is_some_and(|all| all.iter().any(|m| !m.passing()));
        self.project_of(panel)?.chats.iter().map(|c| &c.panel).filter(|p| *p != panel && here(p)).max_by_key(|p| self.model.recent.get(*p).copied().unwrap_or(0)).cloned()
    }

    pub fn gear(&mut self, ui: &mut Ui<'_>, panel: &str, l: Look) {
        let members = self.model.chats[panel].members.clone();
        // One that left takes its pages with it.
        let there = |s: &Spot| match s {
            Spot::Agent(id) | Spot::Context(id) | Spot::Extra(Some(id), _) => members.iter().any(|m| m.id == *id),
            _ => true,
        };
        if let Some(i) = self.mat.set.path.iter().position(|s| !there(s)) {
            self.mat.set.fresh();
            self.mat.set.path.truncate(i);
        }
        let at = self.mat.set.path.last().cloned();
        let name = self.title_of(panel).to_string();
        let of = |id: &String| members.iter().find(|m| m.id == *id).cloned();
        let (title, sub) = match &at {
            None => (tr!("聊天設定").to_string(), name),
            Some(Spot::Agent(id)) => (format!("@{}", of(id).map_or(String::new(), |m| m.alias)), name),
            Some(Spot::Context(id)) => ("Context".into(), of(id).map_or(String::new(), |m| m.context().map_or(format!("@{}", m.alias), |c| format!("@{} · {:.0}%", m.alias, c * 100.0)))),
            Some(Spot::Add) => (tr!("加入 agent").into(), name),
            Some(Spot::Extra(id, k)) => (k.name().into(), id.as_ref().and_then(of).map_or(name, |m| format!("@{}", m.alias))),
            Some(Spot::Gone) => (tr!("最近移出的").into(), name),
        };
        // (A list of its own, which is searched: each chat's on screen keeps its words.)
        std::mem::swap(&mut self.set.extras.query, &mut self.mat.set.query);
        let depth = self.mat.set.path.len();
        let before = self.acts.len();
        let ground = if ui.theme().is_dark() { ui.theme().background } else { l.lit(0.28) };
        ui.column().fill().bg(ground).children(|ui| {
            let (back, shut) = head(ui, l, &title, &sub, depth > 0);
            if shut {
                self.materials = None;
            }
            if let Some(what) = self.mat.set.saved {
                ui.row().w_fill().px(16).pb(8).gap(6).items_center().children(|ui| {
                    ui.icon(icons::CHECK).size(13).text_color(l.ok);
                    ui.text(what).text_size(12.5).text_color(l.dim).truncate();
                });
            }
            ui.key((panel, depth, &title), |ui| {
                if at == Some(Spot::Add) {
                    return self.join(ui, l, panel);
                }
                if let Some(Spot::Context(id)) = &at {
                    return if let Some(m) = of(id) { self.context_page(ui, panel, &m, l) };
                }
                ui.scroll().fill().px(14).pb(28).gap(8).children(|ui| match &at {
                    Some(Spot::Agent(id)) => if let Some(m) = of(id) { self.agent_page(ui, panel, &m, l) },
                    Some(Spot::Extra(id, k)) => self.extra_page(ui, panel, id.as_ref().and_then(of).as_ref(), *k, l),
                    Some(Spot::Gone) => self.gone_page(ui, panel, l),
                    _ => self.first_page(ui, panel, &members, l),
                });
            });
            if back && self.mat.set.path.len() == depth {
                std::mem::swap(&mut self.set.extras.query, &mut self.mat.set.query);
                self.mat.set.back();
                std::mem::swap(&mut self.set.extras.query, &mut self.mat.set.query);
            }
        });
        std::mem::swap(&mut self.set.extras.query, &mut self.mat.set.query);
        let changed = self.acts[before..].iter().any(|a| matches!(a, Act::Send(m) if m["t"] == "ws_agent_settings" || m["t"] == "ws_settings"));
        if changed {
            let busy = match &at {
                Some(Spot::Agent(id) | Spot::Extra(Some(id), _)) => of(id).is_some_and(|m| !m.idle()),
                _ => members.iter().any(|m| !m.idle()),
            };
            self.mat.set.saved = Some(if busy { tr!("已存，這次做完，下一則才生效") } else { tr!("已存，下一則開始生效") });
        }
        if self.materials.is_none() {
            self.mat.set.fresh();
        }
    }

    fn first_page(&mut self, ui: &mut Ui<'_>, panel: &str, members: &[Member], l: Look) {
        let c = &self.model.chats[panel];
        let (begun, master, now) = (c.begun(), c.master.clone(), c.settings.clone());
        let come = crate::recaps::stretch(c, None);
        let title = self.title_of(panel).to_string();
        let count = if members.is_empty() { "Agents".into() } else { format!("Agents · {}", members.len()) };
        part(ui, l, &count, |ui| {
            let r = ui.button("Agent").icon(icons::ADD).small().ghost().response();
            ui.popover(&r).align(Align::End).w(268).children(|ui| self.quick_add(ui, panel));
        });
        if members.is_empty() {
            ui.row().w_fill().px(2).pb(4).children(|ui| hint(ui, l, tr!("還沒有 agent。按「＋ Agent」加一個，就可以開始聊。")));
            if let Some(from) = self.like(panel).filter(|_| !begun) {
                card(ui, l, |ui| {
                    let who: Vec<String> = self.model.roster[&from].iter().filter(|m| !m.passing()).map(|m| format!("@{}", m.alias)).collect();
                    if row(ui, l, false, mark(icons::RECENT, l), tr!("用上次那組"), |ui| value(ui, l, &who.join(" "), false)).clicked() {
                        self.acts.push(Act::Send(json!({ "t": "ws_like", "panel": panel, "from": from })));
                    }
                });
            }
        } else {
            card(ui, l, |ui| {
                for (i, m) in members.iter().enumerate() {
                    ui.key(&m.id, |ui| {
                        if i > 0 {
                            rule(ui, l);
                        }
                        self.agent_row(ui, panel, m, begun, master.as_ref() == Some(&m.id), l);
                    });
                }
                if members.len() > 1 {
                    rule(ui, l);
                    let chief = members.iter().find(|m| master.as_ref() == Some(&m.id));
                    let (_, r) = ui.row().w_fill().min_h(54).px(14).gap(10).items_center().hover(|s| s.bg(l.lit(0.35))).children_with_response(|ui| {
                        ui.row().w(20).center().children(mark(icons::FLAG, l));
                        ui.column().w_fill().gap(1).children(|ui| {
                            ui.text("Master").text_size(14);
                            ui.text(tr!("沒有 @ 的訊息先給它")).text_size(12).text_color(l.dim).truncate();
                        });
                        value(ui, l, &chief.map_or(tr!("不設，大家都回").into(), |m| format!("@{}", m.alias)), true);
                    });
                    let names: Vec<(String, String)> = members.iter().filter(|m| !m.passing()).map(|m| (m.id.clone(), format!("@{}", m.alias))).collect();
                    let of = std::iter::once(("", tr!("不設"), tr!("沒有 @ 就大家都回"))).chain(names.iter().map(|(id, n)| (id.as_str(), n.as_str(), "")));
                    if let Some(v) = choose(ui, &r, chief.map_or("", |m| &m.id), of) {
                        self.acts.push(Act::Send(json!({ "t": "ws_master", "panel": panel, "member": (!v.is_empty()).then_some(v) })));
                    }
                }
            });
        }
        let gone: usize = self.model.closed.iter().filter(|c| c.chat.as_deref() == Some(panel)).map(|c| c.agents.len()).sum();
        if gone > 0 && ui.button(tr!("最近移出的 {gone} 個")).icon(icons::RECENT).small().ghost().clicked() {
            self.mat.set.go(Spot::Gone);
        }
        ui.column().h(6).children(|_| {});
        part(ui, l, tr!("這個聊天"), |_| {});
        card(ui, l, |ui| {
            row(ui, l, false, mark(icons::CHAT, l), tr!("名字"), |ui| {
                let send = |v: &str| (!v.is_empty()).then(|| chat(panel, &now, v, json!({})));
                self.set.fields.show(ui, &mut self.acts, &format!("{panel}/name"), &title, send, name_input(tr!("群聊")));
            });
            rule(ui, l);
            // How far it has come, and how much of that waits to be archived.
            if begun {
                row(ui, l, false, mark(icons::ARCHIVE, l), tr!("訊息"), |ui| {
                    let n = crate::dash::num(come.map_or(0, |c| c.2 as i64));
                    let what = come.map_or(tr!("都封存了").into(), |(_, to, _)| tr!("最新 #{to} · {n} 則未封存"));
                    ui.text(what).text_size(13.5).text_color(l.dim).truncate();
                });
                rule(ui, l);
            }
            let limit = now["usage_limit"].as_u64();
            let r = row(ui, l, false, mark(icons::USAGE, l), tr!("用量上限"), |ui| value(ui, l, &limit.map_or(tr!("不設上限").into(), |n| format!("{n}%")), true));
            let of = [("", tr!("不設上限"), ""), ("50", "50%", ""), ("70", "70%", ""), ("80", "80%", ""), ("90", "90%", "")];
            if let Some(v) = choose(ui, &r, &limit.map_or(String::new(), |n| n.to_string()), of) {
                self.acts.push(Act::Send(chat(panel, &now, &title, json!({ "usage_limit": v.parse::<u64>().ok() }))));
            }
            rule(ui, l);
            let rules = now["rules"].as_str().unwrap_or_default().to_string();
            self.rules(ui, l, &format!("{panel}/rules"), tr!("聊天指示"), tr!("例如：一律用繁體中文回答；回答簡短；改程式之前先問我"), &rules, |v| Some(chat(panel, &now, &title, json!({ "rules": v }))));
        });
        ui.column().h(6).children(|_| {});
        part(ui, l, tr!("每個 agent 都能用的"), |_| {});
        self.extra_rows(ui, panel, None, l);
        if let Some(p) = self.project_of(panel).filter(|p| !p.home).map(|p| (p.id.clone(), p.name.clone())) {
            ui.column().h(6).children(|_| {});
            part(ui, l, tr!("one§專案"), |_| {});
            card(ui, l, |ui| {
                if row(ui, l, false, mark(icons::FOLDER, l), &tr!("{} 的專案設定", p.1), |ui| value(ui, l, "", false)).clicked() {
                    self.acts.push(Act::ProjectSettings(p.0.clone()));
                }
            });
            ui.row().w_fill().px(2).children(|ui| hint(ui, l, tr!("專案設定會影響裡面所有的聊天，所以另外一頁。")));
        }
    }

    fn agent_row(&mut self, ui: &mut Ui<'_>, panel: &str, m: &Member, begun: bool, master: bool, l: Look) {
        let busy = !m.idle() || !m.bg_tasks.is_empty();
        let mut latest = false;
        let (done, r) = ui.row().w_fill().min_h(58).pl(10).pr(if begun { 14 } else { 6 }).gap(10).items_center().hover(|s| s.bg(l.lit(0.35))).children_with_response(|ui| {
            face(ui, m);
            ui.column().w_fill().gap(1).children(|ui| {
                ui.row().w_fill().gap(6).items_center().children(|ui| {
                    ui.text(format_args!("@{}", m.alias)).text_size(14).font_semibold().truncate();
                    if master {
                        ui.row().h(18).px(6).items_center().rounded(5).bg(l.sel).children(|ui| drop(ui.text("Master").text_size(11.5).text_color(l.fg2)));
                    }
                });
                self.facts(ui, m, l);
            });
            let (what, ink) = self.how(m, l);
            // That it is muted, its button says.
            if !what.is_empty() && what != tr!("已靜音") {
                ui.text(what).text_size(12.5).text_color(ink);
            }
            let mut done = None;
            ui.row().gap(2).items_center().children(|ui| {
                if begun && tool(ui, icons::LATEST.at(15.0), tr!("到它最新的回覆"), false).clicked() {
                    latest = true;
                }
                if tool_if(ui, icons::ZOOM_OUT.at(15.0), tr!("壓縮它的記憶"), false, !busy && !m.cli_session_id.is_empty()).clicked() {
                    done = Some(json!({ "t": "ws_compact", "panel": panel, "member": m.id }));
                }
                if busy {
                    if tool(ui, icons::STOP.at(12.0).lit(), tr!("停止它"), false).clicked() {
                        done = Some(json!({ "t": "ws_stop_agent", "panel": panel, "member": m.id }));
                    }
                } else {
                    let (icon, tip) = if m.muted { (icons::MUTED, tr!("解除靜音")) } else { (icons::UNMUTED, tr!("靜音")) };
                    if tool(ui, icon.at(15.0), tip, m.muted).clicked() {
                        done = Some(json!({ "t": "ws_mute", "panel": panel, "member": m.id, "on": !m.muted }));
                    }
                }
                if !begun && tool(ui, icons::CLOSE.at(14.0), &tr!("不加 @{}", m.alias), false).clicked() {
                    done = Some(json!({ "t": "ws_remove_agent", "panel": panel, "member": m.id }));
                }
            });
            if begun {
                ui.icon(icons::EXPAND).size(14).text_color(l.dim);
            }
            done
        });
        if latest {
            self.acts.push(Act::Latest { panel: panel.into(), member: m.id.clone() });
        } else if let Some(what) = done {
            self.acts.push(Act::Send(what));
        } else if r.clicked() {
            self.mat.set.go(Spot::Agent(m.id.clone()));
        }
        ui.context_menu(&r).children(|ui| self.member_menu(ui, panel, m));
    }

    /// Its model, how hard it thinks and what it may do, in a line.
    fn facts(&self, ui: &mut Ui<'_>, m: &Member, l: Look) {
        let all = modes();
        let mode = all.iter().find(|x| x.0 == m.mode).unwrap_or(&all[1]);
        let what: Vec<String> = [self.model_name(m), m.effort.clone()].into_iter().filter(|s| !s.is_empty()).collect();
        ui.row().w_fill().children(|ui| {
            ui.text(format_args!("{} · ", what.join(" · "))).text_size(12.5).text_color(l.dim).truncate();
            ui.text(mode.1).text_size(12.5).text_color(if mode.0 == "auto" { l.warn } else { l.dim });
        });
    }

    /// What it is at, if that matters here; else nothing.
    fn how(&self, m: &Member, l: Look) -> (String, cpui::Color) {
        let account = self.model.accounts.iter().flatten().find(|a| a.kind == m.kind && if m.account.is_empty() { a.id == format!("{}-default", m.kind) } else { a.id == m.account });
        let state = m.state();
        if !state.is_empty() {
            (state, if m.waits() { l.warn } else { l.fg2 })
        } else if account.is_some_and(|a| !a.logged_in || a.expired.is_some()) {
            (if m.kind == "acp" { tr!("伺服器連不上") } else { tr!("要重新登入") }.into(), l.warn)
        } else if m.muted {
            (tr!("已靜音").into(), l.dim)
        } else {
            (String::new(), l.dim)
        }
    }

    /// Saves a change to an agent; one that would stop what it left running is asked about first.
    pub fn save_agent(&mut self, panel: &str, m: &Member, patch: Value) {
        let then = settings::agent(panel, m, patch);
        if m.bg_tasks.is_empty() {
            return self.acts.push(Act::Send(then));
        }
        self.acts.push(Act::Sure { title: tr!("@{} 的背景工作還在跑", m.alias), text: tr!("現在改，那件工作會停掉。也可以先取消，等它做完再改。").into(), yes: tr!("現在改").into(), then });
    }

    fn agent_page(&mut self, ui: &mut Ui<'_>, panel: &str, m: &Member, l: Look) {
        let c = &self.model.chats[panel];
        let (many, master) = (c.members.len() > 1, c.master.as_ref() == Some(&m.id));
        ui.row().w_fill().pl(2).gap(12).items_center().children(|ui| {
            face(ui, m);
            ui.column().w_fill().gap(2).children(|ui| {
                let (what, ink) = self.how(m, l);
                ui.text(if what.is_empty() { tr!("閒置").into() } else { what }).text_size(13).text_color(ink).truncate();
            });
        });
        ui.flow().w_fill().gap(6).children(|ui| {
            if many && ui.button(if master { tr!("取消 Master") } else { tr!("設為 Master") }).icon(icons::FLAG).outline().small().clicked() {
                self.acts.push(Act::Send(json!({ "t": "ws_master", "panel": panel, "member": (!master).then_some(&m.id) })));
            }
            if !m.idle() || !m.bg_tasks.is_empty() {
                if ui.button(tr!("停止")).icon(icons::STOP).outline().small().clicked() {
                    self.acts.push(Act::Send(json!({ "t": "ws_stop_agent", "panel": panel, "member": m.id })));
                }
            } else {
                if ui.button(if m.muted { tr!("解除靜音") } else { tr!("靜音") }).icon(if m.muted { icons::MUTED } else { icons::UNMUTED }).outline().small().tooltip(tr!("靜音時 @ 它也不會回，解除後會補看")).clicked() {
                    self.acts.push(Act::Send(json!({ "t": "ws_mute", "panel": panel, "member": m.id, "on": !m.muted })));
                }
                if ui.button(tr!("壓縮記憶")).icon(icons::ZOOM_OUT).outline().small().disabled(m.cli_session_id.is_empty()).clicked() {
                    self.acts.push(Act::Send(json!({ "t": "ws_compact", "panel": panel, "member": m.id })));
                }
            }
        });
        part(ui, l, tr!("基本"), |_| {});
        card(ui, l, |ui| {
            if m.kind != "acp" {
                let used = m.context().filter(|_| !m.cli_session_id.is_empty()).map_or(String::new(), |c| format!("{:.0}%", c * 100.0));
                if row(ui, l, false, mark(icons::DOC, l), "Context", |ui| value(ui, l, &used, false)).clicked() {
                    self.open_context(&m.id);
                }
                rule(ui, l);
            }
            row(ui, l, false, mark(icons::USER, l), tr!("名字"), |ui| {
                let send = |v: &str| Some(v.trim_start_matches('@')).filter(|v| !v.is_empty()).map(|v| settings::agent(panel, m, json!({ "alias": v })));
                self.set.fields.show(ui, &mut self.acts, &format!("{}/alias", m.id), &m.alias, send, name_input(""));
            });
            rule(ui, l);
            let account = self.model.accounts.iter().flatten().find(|a| a.kind == m.kind && if m.account.is_empty() { a.id == format!("{}-default", m.kind) } else { a.id == m.account });
            if let Some(a) = account.cloned() {
                let own = [&a.name, &a.email, &a.url].into_iter().find(|s| !s.is_empty()).map_or(tr!("預設").to_string(), |s| s.clone());
                row(ui, l, false, mark(icons::KEY, l), if m.kind == "acp" { tr!("伺服器") } else { tr!("帳號") }, |ui| {
                    ui.row().max_w(200).children(|ui| drop(ui.text(&own).text_size(13.5).text_color(l.dim).truncate()));
                    if m.kind != "acp" && (!a.logged_in || a.expired.is_some()) && a.token.is_none() && settings::small(ui, tr!("登入"), true) {
                        self.acts.push(Act::Send(json!({ "t": "account_login", "account": a.id })));
                    }
                });
                rule(ui, l);
            }
            self.model_rows(ui, panel, m, l);
        });
        part(ui, l, tr!("權限"), |_| {});
        if let Some(mode) = mode_rows(ui, l, &m.mode) {
            self.save_agent(panel, m, json!({ "mode": mode }));
        }
        part(ui, l, tr!("指示"), |_| {});
        card(ui, l, |ui| {
            self.rules(ui, l, &format!("{}/prompt", m.id), tr!("只給它的指示"), tr!("例如：你負責寫測試，不改正式程式碼"), &m.prompt, |v| Some(settings::agent(panel, m, json!({ "prompt": v }))));
        });
        ui.row().w_fill().px(2).children(|ui| hint(ui, l, tr!("聊天和專案的指示，它也都會照著做。")));
        part(ui, l, tr!("它能用的"), |_| {});
        self.extra_rows(ui, panel, Some(m), l);
        ui.column().h(6).children(|_| {});
        card(ui, l, |ui| {
            if !self.mat.set.leaving {
                if row(ui, l, false, |ui| drop(ui.icon(icons::CLOSE).size(17).text_color(l.err)), &tr!("把 @{} 移出聊天", m.alias), |_| {}).clicked() {
                    self.mat.set.leaving = true;
                }
                return;
            }
            ui.column().w_fill().p(14).gap(10).children(|ui| {
                let busy = !m.idle() || !m.bg_tasks.is_empty();
                hint(ui, l, &if busy { tr!("要把 @{} 移出嗎？正在做的事會停下。它說過的話會留著，之後可以放回來。", m.alias) } else { tr!("要把 @{} 移出嗎？它說過的話會留著，之後可以放回來。", m.alias) });
                ui.row().w_fill().gap(8).justify_end().children(|ui| {
                    if ui.button(tr!("取消")).ghost().small().clicked() {
                        self.mat.set.leaving = false;
                    }
                    if ui.button(tr!("移出")).danger().small().clicked() {
                        self.mat.set.back();
                        self.acts.push(Act::Send(json!({ "t": "ws_remove_agent", "panel": panel, "member": m.id })));
                    }
                });
            });
        });
    }

    fn model_rows(&mut self, ui: &mut Ui<'_>, panel: &str, m: &Member, l: Look) {
        let offers = self.model.offers.get(&m.kind).cloned().unwrap_or_default();
        let r = row(ui, l, false, mark(icons::SKILL, l), tr!("模型"), |ui| value(ui, l, &self.model_name(m), true));
        // Asked for again when it opens: a model may have come out since.
        if r.clicked() {
            self.acts.push(Act::Quiet(json!({ "t": "models_list", "kind": m.kind })));
        }
        if let Some(v) = choose(ui, &r, &m.model, offers.iter().map(|o| (o.value.as_str(), o.label.as_str(), o.description.as_str()))).filter(|v| *v != m.model) {
            let keeps = offers.iter().any(|o| o.value == v && o.efforts.contains(&m.effort));
            let mut patch = json!({ "model": if v.is_empty() { Value::Null } else { json!(v) } });
            if !keeps {
                patch["effort"] = Value::Null;
            }
            self.save_agent(panel, m, patch);
        }
        let Some(o) = offers.iter().find(|o| o.value == m.model && !o.efforts.is_empty()) else { return };
        rule(ui, l);
        let own = [&m.running_effort, &o.default_effort].into_iter().find(|e| !e.is_empty()).cloned().unwrap_or_default();
        if let Some(v) = efforts(ui, l, &m.effort, &own, &o.efforts) {
            self.save_agent(panel, m, json!({ "effort": if v.is_empty() { Value::Null } else { json!(v) } }));
        }
    }

    /// A row for each kind of what may be used, going to its list.
    fn extra_rows(&mut self, ui: &mut Ui<'_>, panel: &str, m: Option<&Member>, l: Look) {
        let Some(project) = self.project_of(panel).map(|p| p.id.clone()) else { return };
        let chat = self.model.chats[panel].settings.clone();
        card(ui, l, |ui| {
            for (i, k) in KINDS.into_iter().enumerate() {
                ui.key(k.name(), |ui| {
                    if i > 0 {
                        rule(ui, l);
                    }
                    let (base, own) = self.layers(&project, &chat, m, k);
                    let n = self.count_on(&project, k, &layered(&base, &own));
                    let changed = own.as_object().map_or(0, |o| o.len());
                    let what = match (n, changed) {
                        (None, _) => String::new(),
                        (Some(n), 0) => tr!("開了 {} 個", n),
                        (Some(n), c) => tr!("開了 {n} 個 · 改過 {c} 個"),
                    };
                    if row(ui, l, false, mark(k.icon(), l), k.name(), |ui| value(ui, l, &what, false)).clicked() {
                        self.mat.set.go(Spot::Extra(m.map(|m| m.id.clone()), k));
                    }
                });
            }
        });
    }

    /// What is on above, and what the chat (or the agent) says of its own.
    fn layers(&self, project: &str, chat: &Value, m: Option<&Member>, k: Kind) -> (Vec<String>, Value) {
        let base = self.project_on(project, k);
        match m {
            None => (base, chat[k.field()].clone()),
            Some(m) => (layered(&base, &chat[k.field()]), match k { Kind::Skills => &m.skills, Kind::Mcp => &m.mcp, Kind::Guides => &m.guides, Kind::Rules => &m.rule_picks }.clone()),
        }
    }

    fn extra_page(&mut self, ui: &mut Ui<'_>, panel: &str, m: Option<&Member>, k: Kind, l: Look) {
        let Some(project) = self.project_of(panel).map(|p| p.id.clone()) else { return };
        let now = self.model.chats[panel].settings.clone();
        let title = self.title_of(panel).to_string();
        let (base, own) = self.layers(&project, &now, m, k);
        let chats = now[k.field()].clone();
        let from = |id: &str| if m.is_some() && chats[id].is_boolean() { tr!("來自聊天") } else { tr!("來自專案") };
        let to = self.extra_list(ui, l, &project, k, &base, &own, from);
        ui.row().w_fill().px(2).pt(2).children(|ui| hint(ui, l, &match m {
            Some(m) => tr!("只改 @{}，其他 agent 不受影響。", m.alias),
            None => tr!("這個聊天的每個 agent 都會跟著改，專案不變。").into(),
        }));
        match (to, m) {
            (None, _) => {}
            // Guides and rules go with the next message: nothing is begun again for them.
            (Some(v), Some(m)) if matches!(k, Kind::Guides | Kind::Rules) => self.acts.push(Act::Send(settings::agent(panel, m, json!({ k.field(): v })))),
            (Some(v), Some(m)) => self.save_agent(panel, m, json!({ k.field(): v })),
            (Some(v), None) => self.acts.push(Act::Send(chat(panel, &now, &title, json!({ k.field(): v })))),
        }
    }

    fn gone_page(&mut self, ui: &mut Ui<'_>, panel: &str, l: Look) {
        let all: Vec<_> = self.model.closed.iter().filter(|c| c.chat.as_deref() == Some(panel)).cloned().collect();
        if all.is_empty() {
            return hint(ui, l, tr!("沒有"));
        }
        card(ui, l, |ui| {
            for (i, c) in all.iter().enumerate() {
                ui.key(&c.id, |ui| {
                    if i > 0 {
                        rule(ui, l);
                    }
                    ui.row().w_fill().min_h(54).pl(14).pr(10).gap(10).items_center().children(|ui| {
                        for (n, a) in c.agents.iter().take(3).enumerate() {
                            ui.key(n, |ui| avatar(ui, &a.1, 22));
                        }
                        let names: Vec<String> = c.agents.iter().map(|a| format!("@{}", a.0)).collect();
                        ui.row().w_fill().children(|ui| drop(ui.text(names.join(" ")).text_size(14).font_semibold().truncate()));
                        if settings::small(ui, if c.agents.len() > 1 { tr!("一起放回來") } else { tr!("放回來") }, true) {
                            self.acts.push(Act::Send(json!({ "t": "closed_reopen", "id": c.id })));
                        }
                    });
                });
            }
        });
        ui.row().w_fill().px(2).children(|ui| hint(ui, l, tr!("設定和指示都照原本的放回來。移出時正在做的事不會接著做。")));
    }

    /// What is said where the messages will be, before the first.
    pub fn not_begun(&mut self, ui: &mut Ui<'_>, panel: &str, l: Look) {
        let none = self.model.chats[panel].members.is_empty();
        let title = self.title_of(panel).to_string();
        ui.column().fill().center().px(20).gap(8).children(|ui| {
            ui.text(if title.is_empty() { tr!("新聊天") } else { &title }).text_size(18).font_semibold().truncate();
            ui.text(if none { tr!("要先加入 agent 才能聊天。") } else { tr!("直接打字送出就會開始。") }).text_size(13.5).text_color(l.dim);
        });
    }
}

/// How hard it thinks: a few are seen side by side, more of them are in a menu. `own`: what none picked is.
pub fn efforts(ui: &mut Ui<'_>, l: Look, now: &str, own: &str, all: &[String]) -> Option<String> {
    let usual = if own.is_empty() { tr!("預設").to_string() } else { tr!("預設（{own}）") };
    let what = if now.is_empty() { usual.clone() } else { now.to_string() };
    let r = row(ui, l, false, mark(icons::CLOCK, l), tr!("思考程度"), |ui| value(ui, l, &what, true));
    let of = std::iter::once(("", usual.as_str(), "")).chain(all.iter().map(|e| (e.as_str(), e.as_str(), "")));
    choose(ui, &r, now, of).filter(|v| v != now)
}
