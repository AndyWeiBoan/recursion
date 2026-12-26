//! Settings › 遠端主機: other computers' Recursion (remote.rs), each tested and opened in a window of
//! its own; and the mark of such a window.

use crate::icons;
use crate::look::{dot, look, tool, Look};
use crate::remote::{self, Check};
use crate::settings::{hint, label, small};
use crate::view::{Act, Window};
use cpui::{Ui, Waker};
use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, Sender};

#[derive(Debug)]
enum Test {
    /// Being tested, to be opened if it passes.
    Going(bool),
    Done(Vec<Check>),
}

pub struct Hosts {
    /// Those kept, and those in ~/.ssh/config; read when the page is first looked at.
    kept: Option<Vec<String>>,
    config: Vec<String>,
    new: String,
    tests: HashMap<String, Test>,
    back: (Sender<(String, Vec<Check>)>, Receiver<(String, Vec<Check>)>),
}

impl Default for Hosts {
    fn default() -> Hosts {
        Hosts { kept: None, config: vec![], new: String::new(), tests: HashMap::new(), back: channel() }
    }
}

impl Hosts {
    fn test(&mut self, host: &str, open: bool, waker: Waker) {
        self.tests.insert(host.into(), Test::Going(open));
        let (to, host) = (self.back.0.clone(), host.to_string());
        let _ = std::thread::Builder::new().name("host test".into()).spawn(move || {
            let all = remote::test(&host);
            let _ = to.send((host, all));
            waker.wake();
        });
    }

    /// Those whose test passed and are to be opened.
    fn news(&mut self) -> Vec<String> {
        let mut open = vec![];
        for (host, all) in self.back.1.try_iter() {
            // Taken off the list meanwhile.
            let Some(t) = self.tests.get_mut(&host) else { continue };
            if matches!(t, Test::Going(true)) && all.iter().all(|c| c.ok) {
                self.tests.remove(&host);
                open.push(host);
            } else {
                *t = Test::Done(all);
            }
        }
        open
    }
}

impl Window {
    /// Each frame: a window opens even if the page was left while its host was tested.
    pub fn hosts_news(&mut self, ui: &mut Ui<'_>) {
        for h in self.hosts.news() {
            match crate::update::window_of(&h) {
                Ok(()) => drop(ui.toast(tr!("正在新視窗打開 {h}"))),
                Err(e) => drop(self.hosts.tests.insert(h, Test::Done(vec![Check { ok: false, text: tr!("開不了新視窗：{e}") }]))),
            }
        }
    }

    pub fn hosts(&mut self, ui: &mut Ui<'_>, l: Look) {
        if let Some(h) = &self.far {
            return hint(ui, l, &tr!("這個視窗就是 {h} 的。要連別台，在這台電腦自己的 Recursion 視窗裡開。"));
        }
        hint(ui, l, tr!("透過 SSH 打開另一台電腦上的 Recursion：專案、聊天、agent、終端機都是那台的，跟坐在那台前面用一樣。那台要先裝好 Recursion，SSH 要能用金鑰登入。"));
        if self.hosts.kept.is_none() {
            self.hosts.kept = Some(remote::saved(&self.home));
            self.hosts.config = remote::config_hosts();
        }
        let (h, home) = (&mut self.hosts, &self.home);
        let mut kept = h.kept.clone().unwrap_or_default();
        let mut add = None;
        ui.column().w_fill().gap(8).children(|ui| {
            label(ui, tr!("新增主機"));
            ui.row().w_fill().gap(8).items_center().children(|ui| {
                let enter = ui.text_input(&mut h.new).placeholder(tr!("~/.ssh/config 裡的名字，或 user@host")).aria_label(tr!("主機")).w_fill().submitted();
                let new = h.new.trim().to_string();
                let can = remote::named(&new) && !kept.contains(&new);
                if (ui.button(tr!("新增")).disabled(!can).clicked() || enter) && can {
                    add = Some(new);
                    h.new.clear();
                }
            });
            let more: Vec<_> = h.config.iter().filter(|c| !kept.contains(c)).collect();
            if !more.is_empty() {
                ui.flow().w_fill().gap(6).children(|ui| {
                    ui.row().h(26).items_center().children(|ui| drop(ui.text(tr!("~/.ssh/config 裡的：")).text_size(12.5).text_color(l.dim)));
                    for c in more {
                        if ui.key(c, |ui| ui.button(c).icon(icons::ADD).outline().small().clicked()) {
                            add = Some(c.clone());
                        }
                    }
                });
            }
        });
        let had = kept.len();
        kept.extend(add);
        let mut off = None;
        ui.column().w_fill().gap(8).children(|ui| {
            for name in &kept {
                ui.key(name, |ui| {
                    let test = h.tests.get(name);
                    let going = matches!(test, Some(Test::Going(_)));
                    let mut ask = None;
                    ui.column().w_fill().px(14).py(12).gap(9).rounded(10).border(1, l.line).children(|ui| {
                        ui.row().w_fill().gap(9).items_center().children(|ui| {
                            ui.icon(icons::CONN).size(16).text_color(l.dim);
                            ui.text(name).text_size(14).font_semibold().truncate();
                            ui.spacer();
                            if small(ui, if matches!(test, Some(Test::Going(false))) { tr!("測試中…") } else { tr!("測試連線") }, !going) {
                                ask = Some(false);
                            }
                            if ui.button(if matches!(test, Some(Test::Going(true))) { tr!("連線中…") } else { tr!("to§連線") }).primary().small().disabled(going).clicked() {
                                ask = Some(true);
                            }
                            if tool(ui, icons::CLOSE, tr!("從清單移除"), false).clicked() {
                                off = Some(name.clone());
                            }
                        });
                        if let Some(Test::Done(all)) = test {
                            for (i, c) in all.iter().enumerate() {
                                ui.key(i, |ui| ui.row().w_fill().gap(8).items_start().children(|ui| {
                                    ui.row().h(19).items_center().children(|ui| drop(ui.icon(if c.ok { icons::CHECK } else { icons::CLOSE }).size(13).text_color(if c.ok { l.ok } else { l.err })));
                                    ui.text(&c.text).text_size(12.5).line_height(19).text_color(if c.ok { l.dim } else { l.err }).selectable().w_fill();
                                }));
                            }
                        }
                    });
                    if let Some(open) = ask {
                        h.test(name, open, ui.waker());
                    }
                });
            }
            if kept.is_empty() {
                hint(ui, l, tr!("還沒有遠端主機。"));
            }
        });
        if let Some(o) = &off {
            kept.retain(|k| k != o);
            h.tests.remove(o);
        }
        if kept.len() != had {
            if let Err(e) = remote::save(home, &kept) {
                self.acts.push(Act::Say(tr!("存不了：{e}")));
            }
            h.kept = Some(kept);
            ui.request_repaint();
        }
    }

    /// Which computer this window is of, and whether there is a line to it.
    pub fn far_mark(&self, ui: &mut Ui<'_>, l: Look) {
        let Some(host) = &self.far else { return };
        let on = self.away.is_none();
        let (_, r) = ui.row().h(26).px(9).gap(7).items_center().rounded(8).bg(l.accent.alpha(0.14)).children_with_response(|ui| {
            ui.icon(icons::CONN).size(13).text_color(l.accent);
            ui.text(host).text_size(12.5).font_semibold().text_color(l.accent).truncate();
            if !on {
                dot(ui, 7.0, l.warn);
            }
        });
        match &self.away {
            Some(why) => ui.tooltip(&r, why),
            None => ui.tooltip(&r, tr!("{host} 上的 Recursion，經 SSH 連線")),
        };
    }

    /// In place of the chats, until there was a line to it once.
    pub fn far_first(&self, ui: &mut Ui<'_>) -> bool {
        let (Some(host), Some(why)) = (&self.far, &self.away) else { return false };
        if !self.model.projects.is_empty() {
            return false;
        }
        let l = look(ui);
        ui.column().fill().p(24).center().children(|ui| {
            ui.column().max_w(460).gap(12).items_center().children(|ui| {
                ui.icon(icons::CONN).size(26).text_color(l.dim);
                ui.text(host).text_size(17).font_bold();
                ui.text(why).text_size(13).line_height(20).text_color(l.dim).text_align(cpui::Align::Center).selectable();
                ui.spinner();
            });
        });
        true
    }
}
