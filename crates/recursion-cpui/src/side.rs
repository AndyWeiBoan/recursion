//! The sidebar: where to go, the projects with their chats, and every agent by what it is doing.

use crate::home::{ring, DASHBOARD, KNOWLEDGE, TASKS, WELCOME};
use crate::icons;
use crate::look::{ago, anew, beside, dot, look, now, tool, tool_if, zone, Icon, Look};
use crate::model::{Entry, Kind, Member, Model, Project};
use crate::settings::Of;
use crate::view::{new_window, Act, Window, BAR};
use cpui::{Sizing, Ui};
use serde_json::{json, Value};

fn go(ui: &mut Ui<'_>, icon: Icon, name: &str, on: bool) -> bool {
    let (l, th) = (look(ui), ui.theme());
    let row = ui.row().w_fill().h(34).px(7).gap(10).items_center().rounded(8).when(on, |r| r.bg(l.lit(0.8))).when(!on, |r| r.hover(|s| s.bg(l.lit(0.5))));
    let (_, r) = row.children_with_response(|ui| {
        ui.icon(icon).size(18).text_color(th.foreground);
        beside(ui, |ui| drop(ui.text(name).text_size(13.5)));
    });
    r.clicked()
}

pub fn close_chat(panel: &str, title: &str) -> Act {
    Act::Sure {
        title: tr!("關閉「{title}」？"),
        text: tr!("正在做的事會停下。之後可以從左上角的「最近關閉」重新打開。").into(),
        yes: tr!("關閉").into(),
        then: json!({ "t": "panel_close", "panel": panel }),
    }
}

/// Closing a terminal asks only when it would stop something: a bare shell has nothing to lose
/// (ui/src/closing.ts).
pub fn close(model: &crate::model::Model, panel: &str, title: &str) -> Act {
    const SHELLS: [&str; 8] = ["bash", "zsh", "fish", "sh", "dash", "nu", "shell", "login"];
    let kind = model.projects.iter().flat_map(|p| &p.chats).find(|c| c.panel == panel).map_or(Kind::Chat, |c| c.kind);
    let then = json!({ "t": "panel_close", "panel": panel });
    match kind {
        Kind::Chat => return close_chat(panel, title),
        Kind::Browser => return Act::Send(then),
        Kind::Terminal => {}
    }
    match model.running.get(panel).filter(|fg| !SHELLS.contains(&fg.as_str())) {
        Some(fg) => Act::Sure { title: tr!("關閉「{title}」？"), text: tr!("{fg} 還在裡面跑，會一起停掉。"), yes: tr!("關閉").into(), then },
        None => Act::Send(then),
    }
}

pub fn term_menu(ui: &mut Ui<'_>, acts: &mut Vec<Act>, model: &crate::model::Model, c: &Entry) {
    if ui.menu_item(tr!("重新命名")).clicked() {
        acts.push(Act::Rename { panel: true, id: c.panel.clone(), name: c.title.clone() });
    }
    if ui.menu_item(tr!("關閉")).danger().clicked() {
        acts.push(close(model, &c.panel, &c.title));
    }
}

/// A project's settings are beside those of a chat of it.
fn of_project(acts: &mut Vec<Act>, p: &Project, of: Of) {
    acts.push(match p.chats.iter().find(|c| c.kind == Kind::Chat) {
        Some(c) => Act::ChatSettings(c.panel.clone(), of),
        None => Act::Say(tr!("這個專案還沒有聊天，先開一個才能設定").into()),
    });
}

fn chat_menu(ui: &mut Ui<'_>, acts: &mut Vec<Act>, c: &Entry, members: &[Member]) {
    let p = &c.panel;
    ui.menu_label(tr!("加入 agent"));
    add_agent(ui, acts, p, members);
    ui.menu_separator();
    if ui.menu_item(tr!("群聊設定…")).clicked() {
        acts.push(Act::ChatSettings(p.clone(), Of::Chat));
    }
    if ui.menu_item(tr!("重新命名")).clicked() {
        acts.push(Act::Rename { panel: true, id: p.clone(), name: c.title.clone() });
    }
    ui.menu_separator();
    if ui.menu_item(tr!("封存聊天")).disabled(members.iter().any(|m| !m.idle())).clicked() {
        acts.push(Act::Archive { panel: p.clone(), upto: None });
    }
    if ui.menu_item(tr!("只壓縮 agent 的記憶")).disabled(!members.iter().any(Member::idle)).clicked() {
        for m in members.iter().filter(|m| m.idle()) {
            acts.push(Act::Send(json!({ "t": "ws_compact", "panel": p, "member": m.id })));
        }
    }
    if ui.menu_item(tr!("全部靜音")).disabled(members.iter().all(|m| m.muted)).clicked() {
        acts.push(Act::Send(json!({ "t": "ws_mute", "panel": p, "on": true })));
    }
    if ui.menu_item(tr!("全部解除靜音")).disabled(!members.iter().any(|m| m.muted)).clicked() {
        acts.push(Act::Send(json!({ "t": "ws_mute", "panel": p, "on": false })));
    }
    ui.menu_separator();
    if ui.menu_item(tr!("移除全部 agent")).danger().disabled(members.is_empty()).clicked() {
        acts.push(Act::Sure {
            title: tr!("移除「{}」的全部 agent？", c.title),
            text: tr!("正在做的事會停下。之後可以從左上角的「最近關閉」放回來。").into(),
            yes: tr!("移除").into(),
            then: json!({ "t": "ws_remove_all_agents", "panel": p }),
        });
    }
    if ui.menu_item(tr!("關閉")).danger().clicked() {
        acts.push(close_chat(p, &c.title));
    }
}

/// An agent more, by its kind, with its CLI's own login and model.
fn add_agent(ui: &mut Ui<'_>, acts: &mut Vec<Act>, panel: &str, members: &[Member]) {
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
    if ui.menu_item(tr!("重新命名")).clicked() {
        acts.push(Act::Rename { panel: false, id: p.id.clone(), name: p.name.clone() });
    }
    if ui.menu_item(tr!("設定…")).clicked() {
        of_project(acts, p, Of::Project);
    }
    if ui.menu_item(tr!("擴充…")).clicked() {
        of_project(acts, p, Of::Extras);
    }
    if ui.menu_item(tr!("複製絕對路徑")).clicked() {
        ui.copy_text(&p.cwd);
        acts.push(Act::Say(tr!("已複製路徑").into()));
    }
    ui.menu_separator();
    if ui.menu_item(tr!("關閉")).danger().clicked() {
        acts.push(Act::Sure {
            title: tr!("關閉專案「{}」？", p.name),
            text: tr!("它的聊天都會關閉，檔案不會動。之後可以從左上角的「最近關閉」重新打開。").into(),
            yes: tr!("關閉").into(),
            then: json!({ "t": "session_close", "session": p.id }),
        });
    }
}

/// Chat mode's list: Home's chats, the latest first, by the day (ChatModeList in ui/src/App.tsx).
fn home_chats(ui: &mut Ui<'_>, l: Look, acts: &mut Vec<Act>, model: &Model, head: Option<&str>) {
    const DAY: u64 = 86_400_000;
    let here = |ms: u64| (ms as i64 + zone() * 60_000) / DAY as i64;
    let today = here(now());
    let at = |c: &Entry| model.recent.get(&c.panel).copied().unwrap_or(0);
    let mut all: Vec<&Entry> = model.projects.iter().filter(|p| p.home).flat_map(|p| &p.chats).filter(|c| c.listed()).collect();
    all.sort_by_key(|c| std::cmp::Reverse(at(c)));
    let mut last = "";
    for c in all {
        let day = match today - here(at(c)) {
            ..=0 => tr!("今天"),
            1 => tr!("昨天"),
            2..=7 => tr!("過去 7 天"),
            _ => tr!("更早"),
        };
        if day != std::mem::replace(&mut last, day) {
            ui.key(day, |ui| ui.row().px(11).pt(8).pb(4).children(|ui| drop(ui.text(day).text_size(12).text_color(l.faint))));
        }
        chat_row(ui, l, acts, model, c, head);
    }
    if last.is_empty() {
        ui.row().px(11).py(8).children(|ui| drop(ui.text(tr!("Home 還沒有聊天：到「歡迎」問第一個問題")).text_size(12.5).text_color(l.dim)));
    }
}

/// A chat or a terminal in the list.
fn chat_row(ui: &mut Ui<'_>, l: Look, acts: &mut Vec<Act>, model: &Model, c: &Entry, head: Option<&str>) {
    let ink = ui.theme().foreground;
    ui.key(&c.panel, |ui| {
        let on = head == Some(c.panel.as_str());
        let none = vec![];
        let members = model.roster.get(&c.panel).unwrap_or(&none);
        let over = ui.local("over", || false);
        let row = ui.row().w_fill().h(36).mx(7).mb(2).pl(8).pr(4).gap(6).items_center().rounded(8).when(on, |r| r.bg(l.lit(0.8)));
        let (_, r) = row.hover(|s| s.bg(l.lit(if on { 0.8 } else { 0.4 }))).children_with_response(|ui| {
            ui.text(&c.title).text_size(15).text_color(ink).truncate();
            if let Some(all) = crate::split::names(model, c) {
                ui.icon(icons::SPLIT_RIGHT.at(13.0)).size(13).text_color(l.dim).tooltip(tr!("分割：{all}"));
            }
            ui.spacer();
            let here: Vec<&Member> = crate::split::chats(model, c).filter_map(|c| model.roster.get(&c.panel)).flatten().collect();
            let waits = here.iter().any(|m| m.waits());
            if waits || here.iter().any(|m| !m.idle()) {
                crate::look::dot(ui, 6.0, if waits { l.warn } else { l.accent });
            }
            ui.row().opacity(if over { 1.0 } else { 0.0 }).children(|ui| {
                let more = tool(ui, icons::MORE, tr!("更多"), false);
                ui.dropdown_menu(&more).children(|ui| chat_menu(ui, acts, c, members));
            });
        });
        let now = r.hovered();
        ui.local_mut("over", || false, |o| *o = now);
        ui.context_menu(&r).children(|ui| chat_menu(ui, acts, c, members));
        if r.clicked() {
            acts.push(Act::Tab(c.panel.clone()));
        }
    });
}

/// A new project of a folder, by its name.
pub fn project_in(dir: &str) -> Value {
    let name = dir.trim_end_matches('/').rsplit('/').next().filter(|n| !n.is_empty()).unwrap_or(tr!("one§專案"));
    json!({ "t": "session_create", "name": name, "cwd": dir, "kind": "workspace" })
}

impl Window {
    pub fn sidebar(&mut self, ui: &mut Ui<'_>) {
        let l = look(ui);
        ui.column().fill().bg(l.side).children(|ui| {
            self.side_top(ui, l);
            if self.far.is_some() {
                ui.row().w_fill().px(10).pb(6).children(|ui| self.far_mark(ui, l));
            }
            ui.column().w_fill().px(8).children(|ui| {
                self.welcome_row(ui, l);
                let page = self.open.clone().unwrap_or_default();
                if ui.key(tr!("總覽"), |ui| go(ui, icons::USAGE.bold(18.0), tr!("總覽"), page == DASHBOARD)) {
                    self.acts.push(Act::Open(DASHBOARD.into()));
                }
                if ui.key(tr!("知識"), |ui| go(ui, icons::KNOWLEDGE.bold(18.0), tr!("知識"), page == KNOWLEDGE)) {
                    self.acts.push(Act::Open(KNOWLEDGE.into()));
                }
                if ui.key(tr!("任務"), |ui| go(ui, icons::TODO_LIST.bold(18.0), tr!("任務"), page == TASKS)) {
                    self.acts.push(Act::Open(TASKS.into()));
                }
                // Chats alone have no projects to add to.
                if self.prefs.flat {
                    return;
                }
                ui.column().w_fill().h(1).mx(8).mt(7).mb(8).bg(l.line).children(|_| {});
                if go(ui, icons::FOLDER_ADD.bold(18.0), tr!("新增專案"), false) {
                    if self.far.is_some() {
                        self.pick(ui, crate::browse::For::Project);
                    } else {
                        ui.show_file_dialog("project", cpui::FileDialog::open_folder().title(tr!("選擇專案資料夾")));
                    }
                }
            });
            if let Some(dir) = ui.file_dialog_result("project").and_then(|p| p.first().cloned()) {
                self.acts.push(Act::Send(project_in(&dir.to_string_lossy())));
            }
            self.projects(ui, l);
            self.agents(ui, l);
            self.usage(ui, l);
            ui.column().w_fill().h(1).mx(8).bg(l.line).children(|_| {});
            ui.column().w_fill().px(8).pt(4).pb(6).children(|ui| {
                // The CLIs' own may be left out; one added is meant to be used.
                let out = self.model.accounts.iter().flatten().filter(|a| !a.logged_in && !a.id.ends_with("-default")).count();
                let row = ui.row().w_fill().h(29).px(8).gap(11).items_center().rounded(8).hover(|s| s.bg(l.lit(0.5)));
                let (_, r) = row.children_with_response(|ui| {
                    ui.icon(icons::SETTINGS).size(16);
                    beside(ui, |ui| drop(ui.text(tr!("設定")).text_size(12.5)));
                    if out > 0 {
                        ui.spacer();
                        dot(ui, 7.0, l.warn);
                    }
                });
                if out > 0 { ui.tooltip(&r, tr!("設定（Ctrl+,）· {out} 個帳號還沒登入")) } else { ui.tooltip(&r, tr!("設定（Ctrl+,）")) };
                if r.clicked() {
                    self.acts.push(Act::Settings(crate::settings::Page::General));
                }
            });
        });
    }

    /// Welcome is Home: its ⋯ starts a chat there, and its chats fold under it.
    fn welcome_row(&mut self, ui: &mut Ui<'_>, l: Look) {
        let head = self.open.as_ref().map(|o| self.head(o).to_string());
        let Window { model, prefs, acts, .. } = self;
        let on = head.as_deref() == Some(WELCOME);
        let home = model.projects.iter().find(|p| p.home && p.chats.iter().any(Entry::listed)).filter(|_| !prefs.flat);
        let folded = home.is_some_and(|h| prefs.folded.contains(&h.id));
        let mut turn = false;
        ui.key(tr!("歡迎"), |ui| {
            let (over, ink) = (ui.local("over", || false), ui.theme().foreground);
            let row = ui.row().w_fill().h(34).pl(7).pr(4).gap(10).items_center().rounded(8).when(on, |r| r.bg(l.lit(0.8))).when(!on, |r| r.hover(|s| s.bg(l.lit(0.5))));
            let (_, r) = row.children_with_response(|ui| {
                ui.icon(icons::WELCOME.bold(18.0)).size(18).text_color(ink);
                beside(ui, |ui| drop(ui.text(tr!("歡迎")).text_size(13.5)));
                if home.is_some() {
                    turn = tool(ui, if folded { icons::EXPAND.at(13.0) } else { icons::DROPDOWN.at(13.0) }, if folded { tr!("展開 Home 的聊天") } else { tr!("收合 Home 的聊天") }, false).clicked();
                }
                ui.spacer();
                if let Some(id) = &model.home {
                    ui.row().opacity(if over { 1.0 } else { 0.0 }).children(|ui| {
                        let more = tool(ui, icons::MORE, tr!("Home 的更多"), false);
                        ui.dropdown_menu(&more).children(|ui| {
                            if ui.menu_item(tr!("新聊天")).icon(icons::ADD).clicked() {
                                acts.push(Act::Create(id.clone(), "workspace", None));
                            }
                        });
                    });
                }
            });
            let now = r.hovered();
            ui.local_mut("over", || false, |o| *o = now);
            if r.clicked() {
                acts.push(Act::Open(WELCOME.into()));
            }
        });
        let Some(home) = home else { return };
        if turn {
            if folded { prefs.folded.retain(|f| *f != home.id) } else { prefs.folded.push(home.id.clone()) }
        }
        if !folded {
            // Many of them scroll, so that the projects keep room.
            ui.scroll().w_fill().max_h(228).pl(12).pt(2).children(|ui| {
                for c in home.chats.iter().filter(|c| c.listed()) {
                    chat_row(ui, l, acts, model, c, head.as_deref());
                }
            });
        }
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
            let tip = if self.prefs.side_open { tr!("收起側欄（Ctrl+Shift+B）") } else { tr!("展開側欄（Ctrl+Shift+B）") };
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
                let button = tool(ui, icons::RECENT.bold(18.0), tr!("最近關閉"), false);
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
                ui.menu_label(tr!("最近關閉"));
                for c in self.model.closed.iter().take(12) {
                    ui.key(&c.id, |ui| {
                        if ui.menu_item(&c.what).clicked() {
                            self.acts.push(Act::Send(json!({ "t": "closed_reopen", "id": c.id })));
                        }
                    });
                }
                if self.model.closed.is_empty() {
                    ui.menu_item(tr!("沒有")).disabled(true);
                }
            });
            if self.sight == 0.0 {
                self.arrows(ui);
            }
        });
    }

    fn arrows(&mut self, ui: &mut Ui<'_>) {
        let (back, ahead) = self.can_go();
        for (icon, tip, can, act) in [(icons::PREV.bold(20.0), tr!("上一頁"), back, Act::Back), (icons::EXPAND.bold(20.0), tr!("下一頁"), ahead, Act::Forward)] {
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
                for (icon, tip, flat) in [(icons::CHAT, tr!("Chat mode：只有聊天，沒有專案"), true), (icons::FOLDER, tr!("Project mode：專案、代理人和任務"), false)] {
                    ui.key(tip, |ui| {
                        let (on, th) = (self.prefs.flat == flat, ui.theme());
                        let half = ui.row().size(28, 22).center().rounded(6).when(on, |r| r.bg(l.lit(0.6))).hover(|s| s.bg(l.lit(0.6)));
                        let (_, r) = half.children_with_response(|ui| drop(ui.icon(icon).size(15).text_color(if on { th.foreground } else { l.dim })));
                        ui.tooltip(&r, tip);
                        if r.clicked() {
                            self.prefs.flat = flat;
                            // What orders them.
                            self.acts.push(Act::Quiet(json!({ "t": "recent_chats" })));
                        }
                    });
                }
            });
        });
    }

    fn projects(&mut self, ui: &mut Ui<'_>, l: Look) {
        let head = self.open.as_ref().map(|o| self.head(o).to_string());
        let Window { model, prefs, acts, .. } = self;
        ui.scroll().fill().px(8).pt(2).pb(8).children(|ui| {
            if prefs.flat {
                return home_chats(ui, l, acts, model, head.as_deref());
            }
            ui.row().px(11).py(4).children(|ui| drop(ui.text(tr!("專案")).text_size(12).text_color(l.faint)));
            // Home's are under Welcome.
            for p in model.projects.iter().filter(|p| !p.home) {
                ui.key(&p.id, |ui| {
                    let folded = prefs.folded.contains(&p.id);
                    {
                        let over = ui.local("over", || false);
                        let (_, r) = ui.row().w_fill().h(32).pl(7).pr(2).gap(6).mt(4).items_center().children_with_response(|ui| {
                            ui.text(&p.name).text_size(15).text_color(l.dim).truncate();
                            ui.icon(if folded { icons::EXPAND.thick(14.0) } else { icons::DROPDOWN.thick(14.0) }).size(14).text_color(l.dim);
                            ui.spacer();
                            // Their room is kept, so the name doesn't move.
                            ui.row().opacity(if over { 1.0 } else { 0.0 }).children(|ui| {
                                if tool(ui, icons::ADD.bold(14.0), tr!("新聊天"), false).clicked() {
                                    acts.push(Act::Create(p.id.clone(), "workspace", None));
                                }
                                let more = tool(ui, icons::MORE, tr!("更多"), false);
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
                    ui.column().h(5).children(|_| {});
                    for c in p.chats.iter().filter(|c| c.listed()) {
                        chat_row(ui, l, acts, model, c, head.as_deref());
                    }
                });
            }
        });
    }

    /// Each login's 5-hour and weekly limits, folded to a line.
    fn usage(&mut self, ui: &mut Ui<'_>, l: Look) {
        let mut all: Vec<_> = self.model.accounts.iter().flatten().collect();
        if all.is_empty() {
            return;
        }
        all.sort_by_key(|a| a.kind != "claude");
        let ink = ui.theme().foreground;
        // Turns until the new numbers are here, a moment at least, not for good.
        let asking = self.asking_usage();
        let (mut fold, mut again) = (false, false);
        ui.column().w_fill().h(1).mx(8).bg(l.line).children(|_| {});
        ui.column().w_fill().px(8).py(4).children(|ui| {
            ui.row().w_fill().h(29).items_center().children(|ui| {
                let row = ui.row().w(Sizing::FILL).h(29).px(8).gap(11).items_center().rounded(8).hover(|s| s.bg(l.lit(0.5)));
                let (_, head) = row.children_with_response(|ui| {
                    ui.icon(icons::USAGE).size(16);
                    beside(ui, |ui| drop(ui.text(tr!("用量")).text_size(12.5)));
                });
                ui.tooltip(&head, if self.prefs.usage { tr!("收起用量") } else { tr!("展開用量") });
                fold = head.clicked();
                if self.prefs.usage {
                    ui.row().size(28, 28).center().children(|ui| {
                        again = crate::dash::reload(ui, tr!("重新讀取所有帳號的用量"), asking)
                    });
                }
            });
            let open = self.prefs.usage;
            ui.fold("usage", open, crate::look::slide(), |ui| {
            // "3 分鐘前" goes on.
            ui.request_repaint_after(std::time::Duration::from_secs(30));
            let tall = ui.window_size().1 * 0.36;
            ui.scroll().w_fill().max_h(tall).children(|ui| {
                for (i, a) in all.iter().enumerate() {
                    if all[..i].iter().any(|b| a.same_login(b)) {
                        continue;
                    }
                    ui.key(&a.id, |ui| {
                        let known: Vec<_> = [("five_hour", "5h"), ("seven_day", tr!("週"))].into_iter().filter_map(|(k, name)| Some((name, *a.usage.get(k)?, a.resets.get(k).copied().filter(|t| *t > 0.0)))).collect();
                        let row = ui.row().w_fill().pl(4).pr(8).py(7).gap(4).rounded(8).hover(|s| s.bg(l.lit(0.5)));
                        let (_, r) = row.children_with_response(|ui| {
                            ring(ui, l, &a.kind, a.usage.get("five_hour").copied(), 24.0, 16);
                            ui.column().w(Sizing::FILL).gap(1).children(|ui| {
                                let kind = match a.kind.as_str() { "claude" => "Claude", "codex" => "Codex", _ => "ACP" };
                                let who = if a.name.is_empty() { &a.email } else { &a.name };
                                ui.row().w_fill().gap(6).items_center().children(|ui| {
                                    ui.text(format_args!("{kind} · {who}")).text_size(12.5).font_semibold().truncate();
                                    if a.usage_at > 0 && now().saturating_sub(a.usage_at) > 3_600_000 {
                                        ui.text(ago(a.usage_at)).text_size(11).text_color(l.dim);
                                    }
                                });
                                let mut line = |text: &str, color| drop(ui.text(text).text_size(11).text_color(color).truncate());
                                if !a.email.is_empty() && a.email != a.name {
                                    line(&a.email, l.dim);
                                }
                                let n = all.iter().filter(|b| a.same_login(b)).count();
                                if n > 1 {
                                    line(&tr!("{n} 個帳號共用這個登入"), l.dim);
                                }
                                if known.is_empty() {
                                    return line(if a.logged_in { tr!("讀不到用量") } else { tr!("還沒登入") }, l.dim);
                                }
                                if a.logged_in && a.expired.is_some() {
                                    line(tr!("已過時，重新登入後才會更新"), l.dim);
                                }
                                line(&known.iter().map(|(name, v, _)| format!("{name} {:.0}%", v.min(1.0) * 100.0)).collect::<Vec<_>>().join(" · "), if asking { l.dim } else { ink.mix(l.side, 0.15) });
                                let anews: Vec<_> = known.iter().filter_map(|(name, _, t)| Some(format!("{name} {}", anew((*t)?)))).collect();
                                if !anews.is_empty() {
                                    line(&anews.join(" · "), l.dim);
                                }
                            });
                        });
                        ui.tooltip(&r, tr!("{}　點一下打開帳號設定", if a.email.is_empty() { &a.name } else { &a.email }));
                        if r.clicked() {
                            self.acts.push(Act::Settings(crate::settings::Page::Accounts));
                        }
                    });
                }
            });
            });
        });
        if fold {
            self.prefs.usage = !self.prefs.usage;
        }
        if again || fold && self.prefs.usage {
            self.asked_usage = now();
            self.acts.push(Act::Quiet(json!({ "t": "accounts_refresh" })));
        }
    }

    /// The accounts were asked for what they used, and haven't said yet (or only just).
    pub fn asking_usage(&self) -> bool {
        let since = now().saturating_sub(self.asked_usage);
        since < 800 || self.model.accounts_at < self.asked_usage && since < 15_000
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
            ui.fold("agents", prefs.agents, crate::look::slide(), |ui| {
            // The latest first in each: since it began to wait or to work, since it last replied.
            let (mut wait, rest): (Vec<_>, Vec<_>) = all.into_iter().partition(|(m, ..)| m.waits());
            let (mut idle, mut run): (Vec<_>, Vec<_>) = rest.into_iter().partition(|(m, ..)| m.idle());
            wait.sort_by_key(|(m, ..)| std::cmp::Reverse(m.status_at));
            run.sort_by_key(|(m, ..)| std::cmp::Reverse(m.status_at));
            idle.sort_by_key(|(m, ..)| std::cmp::Reverse(m.replied_at));
            let tall = ui.window_size().1 * 0.36;
            ui.scroll().w_fill().max_h(tall).children(|ui| {
                for (i, (name, list, color)) in [(tr!("等你"), wait, l.warn.mix(l.side, 0.3)), (tr!("執行中"), run, l.dim), (tr!("閒置"), idle, l.dim)].into_iter().enumerate() {
                    ui.key(name, |ui| {
                        ui.row().w_fill().h([32, 43, 35][i]).px(8).pb(3).items_end().children(|ui| {
                            ui.text(name).text_size(11).text_color(color);
                            ui.spacer();
                            ui.text(list.len()).text_size(11.5).text_color(l.dim2);
                        });
                        for (m, p, c) in list {
                            ui.key((&c.panel, &m.id), |ui| {
                                let row = ui.row().w_fill().h(41).px(8).gap(8).items_center().rounded(8).hover(|s| s.bg(l.lit(0.5)));
                                let (_, r) = row.children_with_response(|ui| {
                                    crate::look::agent(ui, &m.kind, 16, !m.idle());
                                    ui.column().w_fill().children(|ui| {
                                        ui.text(format_args!("@{}", m.alias)).text_size(12.5).font_semibold().truncate();
                                        let what = if m.waits() && !m.waiting_for.is_empty() { format!(" · {}", m.waiting_for) } else { String::new() };
                                        ui.text(format_args!("{} › {}{what}", p.name, c.title)).text_size(11).text_color(l.dim).truncate();
                                    });
                                    if m.waits() {
                                        ui.text(tr!("待核准")).text_size(11.5).text_color(l.warn);
                                    } else if !m.idle() && m.busy_at > 0 {
                                        let ms = crate::look::now().saturating_sub(m.busy_at);
                                        ui.text(crate::chat::took(ms / 1000 * 1000)).text_size(11).text_color(l.dim2);
                                        ui.request_repaint_after(std::time::Duration::from_millis(1000 - ms % 1000));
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
        });
    }
}
