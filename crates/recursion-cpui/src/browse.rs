//! A picker of folders and files on the computer a remote window is of: the system's own shows this
//! one's disk, so the daemon there is asked what is in each folder.

use crate::icons;
use crate::look::{look, tool};
use crate::settings::hint;
use crate::view::{Act, Window};
use cpui::Ui;
use serde_json::{json, Value};

/// What is picked, and for what.
#[derive(Debug, Clone, PartialEq)]
pub enum For {
    Project,
    /// Files for what is sent next in this chat.
    Files(String),
}

#[derive(Default)]
pub struct Browse {
    pub to: Option<For>,
    /// What is in the folder on screen, as the daemon said it.
    now: Value,
    path: String,
    hidden: bool,
    picked: Vec<String>,
    error: String,
    /// The answer waited for; others came too late.
    asked: u64,
    waiting: bool,
    /// Where the last one was picked.
    last: String,
}

impl Window {
    /// Opens it, where the last one was picked.
    pub fn pick(&mut self, ui: &mut Ui<'_>, to: For) {
        self.browse = Browse { to: Some(to), last: std::mem::take(&mut self.browse.last), asked: self.browse.asked, ..Browse::default() };
        ui.open_dialog("browse");
        self.look_in(&self.browse.last.clone());
    }

    fn look_in(&mut self, path: &str) {
        let b = &mut self.browse;
        (b.asked, b.waiting) = (b.asked + 1, true);
        let files = matches!(b.to, Some(For::Files(_)));
        let m = json!({ "t": "dir_list", "req": b.asked.to_string(), "path": path, "hidden": b.hidden, "files": files });
        self.acts.push(Act::Send(m));
    }

    /// What the daemon says is in a folder.
    pub fn looked_in(&mut self, m: Value) {
        let b = &mut self.browse;
        if m["req"] != b.asked.to_string() {
            return;
        }
        b.waiting = false;
        if let Some(e) = m["error"].as_str() {
            b.error = e.into();
            // The one picked from last is gone: from the start then.
            if b.now.is_null() && !b.last.is_empty() {
                b.last.clear();
                self.look_in("");
            }
            return;
        }
        b.path = m["path"].as_str().unwrap_or_default().into();
        (b.now, b.error) = (m, String::new());
        b.picked.clear();
    }

    pub fn browse_dialog(&mut self, ui: &mut Ui<'_>) {
        let Some(to) = self.browse.to.clone() else { return };
        let l = look(ui);
        let files = matches!(to, For::Files(_));
        let host = self.far.clone().unwrap_or_default();
        let title = if files { tr!("選 {host} 上的檔案") } else { tr!("選 {host} 上的專案資料夾") };
        let (mut go, mut done) = (None, None);
        ui.dialog("browse").title(title).children(|ui| {
            if !files {
                hint(ui, l, tr!("點資料夾進去，再按「用這個資料夾」。"));
            }
            let b = &mut self.browse;
            ui.row().w_fill().gap(4).items_center().children(|ui| {
                if tool(ui, icons::HOME, tr!("家目錄"), false).clicked() {
                    go = Some("~".to_string());
                }
                let up = b.now["parent"].as_str().map(str::to_string);
                if ui.button(tr!("上一層")).icon(icons::UP).icon_only().ghost().small().disabled(up.is_none()).tooltip(tr!("上一層")).clicked() {
                    go = up;
                }
                if ui.text_input(&mut b.path).aria_label(tr!("路徑")).small().w_fill().submitted() {
                    go = Some(b.path.trim().to_string());
                }
            });
            if !b.error.is_empty() {
                ui.text(&b.error).text_size(12.5).text_color(l.err).selectable().w_fill();
            }
            ui.column().w_fill().h(320).rounded(10).border(1, l.line).overflow_hidden().children(|ui| {
                let Some(all) = b.now["entries"].as_array() else {
                    if b.waiting {
                        ui.column().fill().center().children(|ui| drop(ui.spinner()));
                    }
                    return;
                };
                if all.is_empty() {
                    let none = if files { tr!("這裡沒有檔案") } else { tr!("這裡沒有資料夾") };
                    ui.column().fill().center().children(|ui| drop(ui.text(none).text_size(13).text_color(l.dim)));
                    return;
                }
                // Another folder is looked at from its top.
                ui.key(b.now["path"].as_str().unwrap_or_default(), |ui| {
                    ui.list(all.len()).row_height(30).fill().show(|ui, i| {
                        let e = &all[i];
                        let (name, path, dir) = (e["name"].as_str().unwrap_or("?"), e["path"].as_str().unwrap_or_default(), e["is_dir"] == true);
                        ui.key(path, |ui| {
                            let on = b.picked.iter().any(|p| p == path);
                            let row = ui.row().w_fill().h(30).px(10).gap(9).items_center().when(on, |r| r.bg(l.sel)).hover(|s| s.bg(l.lit(if on { 1.0 } else { 0.5 })));
                            let (_, r) = row.children_with_response(|ui| {
                                let (icon, ink) = if dir { (icons::FOLDER, None) } else { crate::file_icons::of(name) };
                                ui.icon(icon).size(15).text_color(ink.map_or(l.dim, cpui::Color::hex));
                                ui.text(name).text_size(13).truncate();
                                if e["is_git"] == true {
                                    ui.row().px(5).rounded(4).bg(l.lit(0.6)).children(|ui| drop(ui.text("git").text_size(10.5).text_color(l.dim)));
                                }
                                ui.spacer();
                                if on {
                                    ui.icon(icons::CHECK).size(14).text_color(l.accent);
                                }
                            });
                            if r.clicked() {
                                if dir {
                                    go = Some(path.to_string());
                                } else if on {
                                    b.picked.retain(|p| p != path);
                                } else {
                                    b.picked.push(path.into());
                                }
                            }
                        });
                    });
                });
            });
            let was = b.hidden;
            ui.row().w_fill().gap(8).items_center().children(|ui| {
                ui.checkbox(&mut b.hidden, tr!("顯示隱藏的"));
                ui.spacer();
                if ui.button(tr!("取消")).ghost().clicked() {
                    ui.close_dialog("browse");
                }
                let here = b.now["path"].as_str().map(str::to_string);
                let (name, ready) = if files { (if b.picked.is_empty() { tr!("引用").into() } else { tr!("引用 {} 個", b.picked.len()) }, !b.picked.is_empty()) } else { (tr!("用這個資料夾").into(), here.is_some()) };
                if ui.button(name).primary().disabled(!ready || b.waiting).clicked() {
                    b.last = here.clone().unwrap_or_default();
                    done = if files { Some(b.picked.clone()) } else { here.map(|h| vec![h]) };
                }
            });
            if b.hidden != was {
                go = Some(b.now["path"].as_str().unwrap_or_default().into());
            }
        });
        if let Some(p) = go {
            self.look_in(&p);
        }
        if let Some(paths) = done {
            ui.close_dialog("browse");
            self.acts.push(Act::Send(match to {
                For::Project => crate::side::project_in(&paths[0]),
                For::Files(panel) => json!({ "t": "files_grant", "panel": panel, "paths": paths }),
            }));
        }
    }
}
