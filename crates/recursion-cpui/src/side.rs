//! The sidebar: where to go, the projects with their chats, and every agent by what it is doing.

use crate::icons;
use crate::look::{ago, avatar, beside, look, tool, tool_if, Icon, Look};
use crate::model::{Entry, Member, Project};
use crate::settings::Of;
use crate::view::{new_window, Act, Window, BAR};
use cpui::Ui;
use serde_json::json;

fn go(ui: &mut Ui<'_>, icon: Icon, name: &str) -> bool {
    let (l, th) = (look(ui), ui.theme());
    let row = ui.row().w_fill().h(34).px(7).gap(10).items_center().rounded(8).hover(|s| s.bg(l.lit(0.5)));
    let (_, r) = row.children_with_response(|ui| {
        ui.icon(icon).size(18).text_color(th.foreground);
        beside(ui, |ui| drop(ui.text(name).text_size(13.5)));
    });
    r.clicked()
}

pub fn close_chat(panel: &str, title: &str) -> Act {
    Act::Sure {
        title: format!("關閉「{title}」？"),
        text: "正在做的事會停下。之後可以從左上角的「最近關閉」重新打開。".into(),
        yes: "關閉".into(),
        then: json!({ "t": "panel_close", "panel": panel }),
    }
}

/// Closing a terminal asks only when it would stop something: a bare shell has nothing to lose
/// (ui/src/closing.ts).
pub fn close(model: &crate::model::Model, panel: &str, title: &str) -> Act {
    const SHELLS: [&str; 8] = ["bash", "zsh", "fish", "sh", "dash", "nu", "shell", "login"];
    if !model.projects.iter().flat_map(|p| &p.chats).any(|c| c.terminal && c.panel == panel) {
        return close_chat(panel, title);
    }
    let then = json!({ "t": "panel_close", "panel": panel });
    match model.running.get(panel).filter(|fg| !SHELLS.contains(&fg.as_str())) {
        Some(fg) => Act::Sure { title: format!("關閉「{title}」？"), text: format!("{fg} 還在裡面跑，會一起停掉。"), yes: "關閉".into(), then },
        None => Act::Send(then),
    }
}

pub fn term_menu(ui: &mut Ui<'_>, acts: &mut Vec<Act>, model: &crate::model::Model, c: &Entry) {
    if ui.menu_item("重新命名").clicked() {
        acts.push(Act::Rename { panel: true, id: c.panel.clone(), name: c.title.clone() });
    }
    if ui.menu_item("關閉").danger().clicked() {
        acts.push(close(model, &c.panel, &c.title));
    }
}

/// A project's settings are beside those of a chat of it.
fn of_project(acts: &mut Vec<Act>, p: &Project, of: Of) {
    acts.push(match p.chats.iter().find(|c| !c.terminal) {
        Some(c) => Act::ChatSettings(c.panel.clone(), of),
        None => Act::Say("這個專案還沒有聊天，先開一個才能設定".into()),
    });
}

pub fn remove_agent(panel: &str, m: &Member) -> Act {
    Act::Sure {
        title: format!("把 @{} 移出這個聊天？", m.alias),
        text: "它正在做的事會停下。之後可以從左上角的「最近關閉」放回來。".into(),
        yes: "移出".into(),
        then: json!({ "t": "ws_remove_agent", "panel": panel, "member": m.id }),
    }
}

fn chat_menu(ui: &mut Ui<'_>, acts: &mut Vec<Act>, c: &Entry, members: &[Member]) {
    let p = &c.panel;
    ui.menu_label("加入 agent");
    add_agent(ui, acts, p, members);
    ui.menu_separator();
    if ui.menu_item("群聊設定…").clicked() {
        acts.push(Act::ChatSettings(p.clone(), Of::Chat));
    }
    if ui.menu_item("重新命名").clicked() {
        acts.push(Act::Rename { panel: true, id: p.clone(), name: c.title.clone() });
    }
    ui.menu_separator();
    if ui.menu_item("封存聊天").clicked() {
        acts.push(Act::NotYet("封存聊天"));
    }
    if ui.menu_item("只壓縮 agent 的記憶").disabled(!members.iter().any(Member::idle)).clicked() {
        for m in members.iter().filter(|m| m.idle()) {
            acts.push(Act::Send(json!({ "t": "ws_compact", "panel": p, "member": m.id })));
        }
    }
    if ui.menu_item("全部靜音").disabled(members.iter().all(|m| m.muted)).clicked() {
        acts.push(Act::Send(json!({ "t": "ws_mute", "panel": p, "on": true })));
    }
    if ui.menu_item("全部解除靜音").disabled(!members.iter().any(|m| m.muted)).clicked() {
        acts.push(Act::Send(json!({ "t": "ws_mute", "panel": p, "on": false })));
    }
    ui.menu_separator();
    if ui.menu_item("移除全部 agent").danger().disabled(members.is_empty()).clicked() {
        acts.push(Act::Sure {
            title: format!("移除「{}」的全部 agent？", c.title),
            text: "正在做的事會停下。之後可以從左上角的「最近關閉」放回來。".into(),
            yes: "移除".into(),
            then: json!({ "t": "ws_remove_all_agents", "panel": p }),
        });
    }
    if ui.menu_item("關閉").danger().clicked() {
        acts.push(close_chat(p, &c.title));
    }
}

/// An agent more, by its kind, with its CLI's own login and model.
pub fn add_agent(ui: &mut Ui<'_>, acts: &mut Vec<Act>, panel: &str, members: &[Member]) {
    for kind in ["claude", "codex"] {
        if ui.menu_item(if kind == "claude" { "Claude" } else { "Codex" }).icon(icons::ADD).clicked() {
            let taken = |a: &String| members.iter().any(|m| m.alias.eq_ignore_ascii_case(a));
            let alias = std::iter::once(kind.to_string()).chain((2..).map(|n| format!("{kind}{n}"))).find(|a| !taken(a)).unwrap_or_default();
            // Asks before it runs a command, as one added in the app does unless told otherwise.
            acts.push(Act::Send(json!({ "t": "ws_add_agent", "panel": panel, "kind": kind, "alias": alias, "mode": "edits" })));
        }
    }
}

fn project_menu(ui: &mut Ui<'_>, acts: &mut Vec<Act>, p: &Project) {
    new_window(ui, acts, &p.id);
    ui.menu_separator();
    if ui.menu_item("重新命名").clicked() {
        acts.push(Act::Rename { panel: false, id: p.id.clone(), name: p.name.clone() });
    }
    if ui.menu_item("設定…").clicked() {
        of_project(acts, p, Of::Project);
    }
    if ui.menu_item("擴充…").clicked() {
        of_project(acts, p, Of::Extras);
    }
    if ui.menu_item("複製絕對路徑").clicked() {
        ui.copy_text(&p.cwd);
        acts.push(Act::Say("已複製路徑".into()));
    }
    ui.menu_separator();
    if ui.menu_item("關閉").danger().clicked() {
        acts.push(Act::Sure {
            title: format!("關閉專案「{}」？", p.name),
            text: "它的聊天都會關閉，檔案不會動。之後可以從左上角的「最近關閉」重新打開。".into(),
            yes: "關閉".into(),
            then: json!({ "t": "session_close", "session": p.id }),
        });
    }
}

impl Window {
    pub fn sidebar(&mut self, ui: &mut Ui<'_>) {
        let l = look(ui);
        ui.column().fill().bg(l.side).children(|ui| {
            self.side_top(ui, l);
            ui.column().w_fill().px(8).children(|ui| {
                for (icon, name) in [(icons::WELCOME.bold(18.0), "歡迎"), (icons::USAGE.bold(18.0), "總覽"), (icons::KNOWLEDGE.bold(18.0), "知識"), (icons::TODO_LIST.bold(18.0), "任務")] {
                    if ui.key(name, |ui| go(ui, icon, name)) {
                        self.acts.push(Act::NotYet(name));
                    }
                }
                ui.column().w_fill().h(1).mx(8).mt(7).mb(8).bg(l.line).children(|_| {});
                if go(ui, icons::FOLDER_ADD.bold(18.0), "新增專案") {
                    ui.show_file_dialog("project", cpui::FileDialog::open_folder().title("選擇專案資料夾"));
                }
            });
            if let Some(dir) = ui.file_dialog_result("project").and_then(|p| p.first().cloned()) {
                let name = dir.file_name().map_or("專案".into(), |n| n.to_string_lossy().into_owned());
                self.acts.push(Act::Send(json!({ "t": "session_create", "name": name, "cwd": dir.to_string_lossy(), "kind": "workspace" })));
            }
            self.projects(ui, l);
            self.agents(ui, l);
            ui.column().w_fill().h(1).bg(l.line).children(|_| {});
            ui.column().w_fill().px(8).pt(4).pb(6).children(|ui| {
                let row = ui.row().w_fill().h(29).px(8).gap(11).items_center().rounded(8).hover(|s| s.bg(l.lit(0.5)));
                let (_, r) = row.children_with_response(|ui| {
                    ui.icon(icons::SETTINGS).size(16);
                    beside(ui, |ui| drop(ui.text("設定").text_size(12.5)));
                });
                ui.tooltip(&r, "設定（Ctrl+,）");
                if r.clicked() {
                    self.acts.push(Act::Settings(crate::settings::Page::General));
                }
            });
        });
    }

    /// Room for what stays at the window's corner while the sidebar slides.
    pub fn corner_width(&self, ui: &Ui<'_>) -> f32 {
        self.lights_width(ui) + 60.0 + 60.0 * (1.0 - self.sight)
    }

    /// Over the sidebar and the tabs, at the same place with either: the window's lights, the
    /// sidebar's button, what was closed last, and with the sidebar away the ways back and on.
    pub fn corner(&mut self, ui: &mut Ui<'_>) {
        let l = look(ui);
        ui.row().absolute().top(0).left(0).h(BAR).gap(2).items_center().drag_window().children(|ui| {
            self.lights(ui);
            let tip = if self.prefs.side_open { "收起側欄（Ctrl+Shift+B）" } else { "展開側欄（Ctrl+Shift+B）" };
            if ui.key("side", |ui| tool(ui, icons::SIDEBAR.bold(18.0), tip, false).clicked()) {
                self.prefs.side_open = !self.prefs.side_open;
            }
            // How many, in the accent colour while one of them hasn't been looked at.
            let n = self.model.closed.len();
            let ids = || self.model.closed.iter().map(|c| c.id.clone()).collect::<Vec<_>>();
            if n > 0 && self.prefs.closed_seen.is_none() {
                self.prefs.closed_seen = Some(ids());
            }
            let new = self.prefs.closed_seen.as_ref().is_some_and(|seen| self.model.closed.iter().any(|c| !seen.contains(&c.id)));
            let closed = ui.stack().children(|ui| {
                let button = tool(ui, icons::RECENT.bold(18.0), "最近關閉", false);
                if n > 0 {
                    let th = ui.theme();
                    let (bg, ink) = if new { (l.accent, th.accent_foreground) } else { (l.dim, th.background) };
                    ui.row().absolute().top(-2).right(-4).h(13).min_w(13).px(3).center().rounded(7).bg(bg).children(|ui| {
                        let count = if n > 99 { "99+".into() } else { n.to_string() };
                        ui.text(count).text_size(9).line_height(13).font_semibold().text_color(ink);
                    });
                }
                button
            });
            ui.dropdown_menu(&closed).children(|ui| {
                if new {
                    self.prefs.closed_seen = Some(ids());
                }
                ui.menu_label("最近關閉");
                for c in self.model.closed.iter().take(12) {
                    ui.key(&c.id, |ui| {
                        if ui.menu_item(&c.what).clicked() {
                            self.acts.push(Act::Send(json!({ "t": "closed_reopen", "id": c.id })));
                        }
                    });
                }
                if self.model.closed.is_empty() {
                    ui.menu_item("沒有").disabled(true);
                }
            });
            if self.sight == 0.0 {
                self.arrows(ui);
            }
        });
    }

    fn arrows(&mut self, ui: &mut Ui<'_>) {
        let (back, ahead) = self.can_go();
        for (icon, tip, can, act) in [(icons::PREV.bold(20.0), "上一頁", back, Act::Back), (icons::EXPAND.bold(20.0), "下一頁", ahead, Act::Forward)] {
            if ui.key(tip, |ui| tool_if(ui, icon, tip, false, can).clicked()) {
                self.acts.push(act);
            }
        }
    }

    fn side_top(&mut self, ui: &mut Ui<'_>, l: Look) {
        ui.row().w_fill().h(BAR).pr(10).gap(2).items_center().drag_window().children(|ui| {
            let corner = self.corner_width(ui);
            ui.row().w(corner).children(|_| {});
            ui.spacer();
            // Sliding, they would go under the corner's.
            if self.sight < 1.0 {
                return;
            }
            self.arrows(ui);
            ui.row().h(27).px(2).gap(2).items_center().rounded(8).border(1, l.line).children(|ui| {
                for (icon, tip, flat) in [(icons::CHAT, "只列聊天", true), (icons::FOLDER, "依專案列出", false)] {
                    ui.key(tip, |ui| {
                        let (on, th) = (self.prefs.flat == flat, ui.theme());
                        let half = ui.row().size(28, 22).center().rounded(6).when(on, |r| r.bg(l.lit(0.6))).hover(|s| s.bg(l.lit(0.6)));
                        let (_, r) = half.children_with_response(|ui| drop(ui.icon(icon).size(15).text_color(if on { th.foreground } else { l.dim })));
                        ui.tooltip(&r, tip);
                        if r.clicked() {
                            self.prefs.flat = flat;
                        }
                    });
                }
            });
        });
    }

    fn projects(&mut self, ui: &mut Ui<'_>, l: Look) {
        let head = self.open.as_ref().map(|o| self.head(o).to_string());
        let Window { model, prefs, acts, .. } = self;
        let foreground = ui.theme().foreground;
        ui.scroll().fill().px(8).pt(2).pb(8).children(|ui| {
            ui.row().px(11).py(4).children(|ui| drop(ui.text(if prefs.flat { "聊天" } else { "專案" }).text_size(12).text_color(l.faint)));
            for p in &model.projects {
                ui.key(&p.id, |ui| {
                    let folded = prefs.folded.contains(&p.id);
                    if !prefs.flat {
                        let over = ui.local("over", || false);
                        let (_, r) = ui.row().w_fill().h(32).pl(7).pr(2).gap(6).mt(4).items_center().children_with_response(|ui| {
                            ui.text(&p.name).text_size(15).text_color(l.dim).truncate();
                            ui.icon(if folded { icons::EXPAND.thick(14.0) } else { icons::DROPDOWN.thick(14.0) }).size(14).text_color(l.dim);
                            ui.spacer();
                            // Their room is kept, so the name doesn't move.
                            ui.row().opacity(if over { 1.0 } else { 0.0 }).children(|ui| {
                                if tool(ui, icons::ADD.bold(14.0), "新聊天", false).clicked() {
                                    acts.push(Act::Create(p.id.clone(), "workspace", None));
                                }
                                let more = tool(ui, icons::MORE, "更多", false);
                                ui.dropdown_menu(&more).children(|ui| project_menu(ui, acts, p));
                            });
                        });
                        let now = r.hovered();
                        ui.local_mut("over", || false, |o| *o = now);
                        ui.context_menu(&r).children(|ui| project_menu(ui, acts, p));
                        if r.clicked() {
                            if folded { prefs.folded.retain(|f| *f != p.id) } else { prefs.folded.push(p.id.clone()) }
                        }
                        if folded {
                            return;
                        }
                    }
                    if !prefs.flat {
                        ui.column().h(5).children(|_| {});
                    }
                    // Chats alone, when only those are listed.
                    for c in p.chats.iter().filter(|c| c.under.is_none() && !(prefs.flat && c.terminal)) {
                        ui.key(&c.panel, |ui| {
                            let on = head.as_ref() == Some(&c.panel);
                            let none = vec![];
                            let members = model.roster.get(&c.panel).unwrap_or(&none);
                            let over = ui.local("over", || false);
                            let row = ui.row().w_fill().h(36).mx(7).mb(2).pl(8).pr(4).gap(6).items_center().rounded(8).when(on, |r| r.bg(l.lit(0.8)));
                            let (_, r) = row.hover(|s| s.bg(l.lit(if on { 0.8 } else { 0.4 }))).children_with_response(|ui| {
                                if c.terminal {
                                    ui.icon(icons::TERMINAL).size(15).text_color(l.dim);
                                }
                                ui.text(&c.title).text_size(15).text_color(foreground).truncate();
                                ui.spacer();
                                let waits = members.iter().any(Member::waits);
                                if waits || members.iter().any(|m| !m.idle()) {
                                    crate::look::dot(ui, 6.0, if waits { l.warn } else { l.accent });
                                }
                                ui.row().opacity(if over { 1.0 } else { 0.0 }).children(|ui| {
                                    let more = tool(ui, icons::MORE, "更多", false);
                                    ui.dropdown_menu(&more).children(|ui| if c.terminal { term_menu(ui, acts, model, c) } else { chat_menu(ui, acts, c, members) });
                                });
                            });
                            let now = r.hovered();
                            ui.local_mut("over", || false, |o| *o = now);
                            ui.context_menu(&r).children(|ui| if c.terminal { term_menu(ui, acts, model, c) } else { chat_menu(ui, acts, c, members) });
                            if r.clicked() {
                                acts.push(Act::Open(c.panel.clone()));
                            }
                        });
                    }
                });
            }
        });
    }

    fn agents(&mut self, ui: &mut Ui<'_>, l: Look) {
        let Window { model, prefs, acts, .. } = self;
        let mut all = Vec::new();
        for p in &model.projects {
            for c in &p.chats {
                all.extend(model.roster.get(&c.panel).into_iter().flatten().map(|m| (m, p, c)));
            }
        }
        if all.is_empty() {
            return;
        }
        ui.column().w_fill().h(1).bg(l.line).children(|_| {});
        ui.column().w_fill().px(8).pt(6).pb(8).children(|ui| {
            let (_, head) = ui.row().w_fill().h(29).px(8).gap(11).items_center().rounded(8).hover(|s| s.bg(l.lit(0.5))).children_with_response(|ui| {
                ui.icon(icons::AGENTS).size(16).text_color(l.dim);
                beside(ui, |ui| drop(ui.text("Agents").text_size(12.5)));
                ui.spacer();
                ui.text(all.len()).text_size(11.5).text_color(l.dim);
            });
            if head.clicked() {
                prefs.agents = !prefs.agents;
            }
            if !prefs.agents {
                return;
            }
            // The latest first in each: since it began to wait or to work, since it last replied.
            let (mut wait, rest): (Vec<_>, Vec<_>) = all.into_iter().partition(|(m, ..)| m.waits());
            let (mut idle, mut run): (Vec<_>, Vec<_>) = rest.into_iter().partition(|(m, ..)| m.idle());
            wait.sort_by_key(|(m, ..)| std::cmp::Reverse(m.status_at));
            run.sort_by_key(|(m, ..)| std::cmp::Reverse(m.status_at));
            idle.sort_by_key(|(m, ..)| std::cmp::Reverse(m.replied_at));
            let tall = ui.window_size().1 * 0.36;
            ui.scroll().w_fill().max_h(tall).children(|ui| {
                for (name, list, color) in [("等你", wait, l.warn.mix(l.side, 0.3)), ("執行中", run, l.dim), ("閒置", idle, l.dim)] {
                    ui.key(name, |ui| {
                        ui.row().w_fill().h(match name { "等你" => 32, "執行中" => 43, _ => 35 }).px(8).pb(3).items_end().children(|ui| {
                            ui.text(name).text_size(11).text_color(color);
                            ui.spacer();
                            ui.text(list.len()).text_size(11.5).text_color(l.dim2);
                        });
                        for (m, p, c) in list {
                            ui.key((&c.panel, &m.id), |ui| {
                                let row = ui.row().w_fill().h(41).px(8).gap(8).items_center().rounded(8).hover(|s| s.bg(l.lit(0.5)));
                                let (_, r) = row.children_with_response(|ui| {
                                    avatar(ui, &m.kind, 16);
                                    ui.column().w_fill().children(|ui| {
                                        ui.text(format_args!("@{}", m.alias)).text_size(12.5).font_semibold().truncate();
                                        let what = if m.waits() && !m.waiting_for.is_empty() { format!(" · {}", m.waiting_for) } else { String::new() };
                                        ui.text(format_args!("{} › {}{what}", p.name, c.title)).text_size(11).text_color(l.dim).truncate();
                                    });
                                    if m.waits() {
                                        ui.text("待核准").text_size(11.5).text_color(l.warn);
                                    } else if m.idle() && m.replied_at > 0 {
                                        ui.text(ago(m.replied_at)).text_size(11).text_color(l.dim2);
                                    }
                                });
                                if r.clicked() {
                                    acts.push(Act::Open(c.panel.clone()));
                                }
                            });
                        }
                    });
                }
            });
        });
    }
}
