//! What a chat left beside its words: threads, documents, plans, polls. On the right, over the chat.

use crate::icons;
use crate::look::{ago, look, tool, Icon, Look};
use crate::markdown;
use crate::model::{Artifact, Chat, Plan, Poll, Task, Thread};
use crate::view::{Act, Window};
use cpui::{Rect, Ui};
use serde_json::json;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Tab {
    All,
    Threads,
    Docs,
    Tasks,
    Polls,
    Know,
}

/// What is looked at in the panel, and written in it.
#[derive(Default)]
pub struct State {
    /// The thread and the plan open in it.
    pub thread: Option<String>,
    plan: Option<String>,
    /// The document looked at in it.
    pub doc: Option<String>,
    /// The words a thread is to be begun about: the message, and what of it.
    pub about: Option<(String, String)>,
    pub search: String,
    say: String,
    task: String,
    list: String,
}

/// Whether a thing is among those searched for: all words of it, or its number.
fn found(search: &str, num: u64, words: &[&str]) -> bool {
    let s = search.trim().to_lowercase();
    match s.strip_prefix('#').and_then(|n| n.parse::<u64>().ok()) {
        Some(n) => n == num,
        None => s.split_whitespace().all(|w| words.iter().any(|x| x.to_lowercase().contains(w.trim_start_matches('@')))),
    }
}

/// The number of the step before that this one waits for.
fn waits_for(plan: &Plan, i: usize) -> Option<u64> {
    let before = plan.items[..i].iter().rev().find(|t| !t.archived)?;
    (plan.items[i].state == "todo" && before.state != "done").then_some(before.num)
}

impl Window {
    pub fn materials(&mut self, ui: &mut Ui<'_>, panel: &str) {
        let Some(tab) = self.materials else { return };
        let panel = panel.to_string();
        let Some(chat) = self.model.chats.remove(&panel) else { return };
        let l = look(ui);
        let room = ui.available_width();
        // Beside others, it may take all but an edge of its chat.
        let most = (room - if room < 700.0 { 40.0 } else { 200.0 }).max(280.0);
        let wide = self.prefs.materials.clamp(280.0, most.min(720.0));
        let bg = ui.theme().background;
        // Not `Ui::resizable`: its panes would take the clicks meant for the chat beside it.
        ui.row().fill().justify_end().items_stretch().children(|ui| {
            let edge = ui.canvas(5, cpui::Sizing::FILL).aria_role(cpui::accesskit::Role::Splitter).aria_label(tr!("素材的寬度")).paint(|p| {
                let (w, h) = p.size();
                p.rect(Rect::new(0.0, 0.0, w, h), bg);
                p.rect(Rect::new(2.0, 0.0, 1.0, h), l.line);
            });
            if edge.hovered() || edge.pressed() {
                ui.set_cursor(cpui::CursorIcon::ResizeHorizontal);
            }
            if let (true, Some((x, _))) = (edge.pressed(), ui.pointer()) {
                self.prefs.materials = (wide + edge.rect().x + 2.0 - x).clamp(280.0, most.min(720.0));
            }
            // Nothing of the chat is pressed through it.
            ui.column().w(wide).h_fill().bg(bg).hover(|s| s).children(|ui| self.panel(ui, tab, &panel, &chat, l));
        });
        self.model.chats.insert(panel, chat);
    }

    fn panel(&mut self, ui: &mut Ui<'_>, tab: Tab, panel: &str, chat: &Chat, l: Look) {
        let docs: Vec<&Artifact> = chat.artifacts.iter().filter(|a| !a.removed).collect();
        let threads: Vec<&Thread> = chat.threads.iter().filter(|t| !t.removed).collect();
        let polls: Vec<&Poll> = chat.polls.iter().filter(|p| !p.removed).collect();
        let all = docs.len() + threads.len() + polls.len();
        if let Some(id) = self.mat.doc.clone() {
            return self.doc_here(ui, panel, &id, l);
        }
        ui.row().w_fill().h(35).px(12).gap(8).items_center().children(|ui| {
            ui.text(tr!("素材")).text_size(13).font_semibold();
            ui.text(all).text_size(12).text_color(l.dim);
            ui.spacer();
            if tool(ui, icons::CLOSE, tr!("關閉素材"), false).clicked() {
                self.materials = None;
            }
        });
        ui.column().w_fill().h(1).bg(l.line).children(|_| {});
        ui.row().w_fill().px(12).pt(9).gap(2).children(|ui| {
            for (t, name, n) in [(Tab::All, tr!("全部"), 0), (Tab::Threads, tr!("討論串"), threads.len()), (Tab::Docs, tr!("many§文件"), docs.len()), (Tab::Tasks, tr!("任務"), chat.plans.len()), (Tab::Polls, tr!("投票"), polls.len()), (Tab::Know, tr!("知識"), 0)] {
                ui.key(name, |ui| {
                    let on = t == tab;
                    let (_, r) = ui.row().h(24).px(9).gap(4).items_center().rounded(6).when(on, |r| r.bg(l.sel)).hover(|s| s.bg(l.lit(0.6))).children_with_response(|ui| {
                        let c = if on { ui.theme().foreground } else { l.dim };
                        ui.text(name).text_size(12.5).text_color(c);
                        if n > 0 {
                            ui.text(n).text_size(12.5).text_color(l.dim);
                        }
                    });
                    if r.clicked() {
                        self.acts.push(Act::Materials(t));
                        (self.mat.thread, self.mat.plan, self.mat.about) = (None, None, None);
                    }
                });
            }
        });
        if tab == Tab::Threads {
            if let Some((msg, quote)) = self.mat.about.clone() {
                return self.new_thread(ui, panel, chat, &msg, &quote, l);
            }
            if let Some(t) = self.mat.thread.as_ref().and_then(|id| threads.iter().find(|t| t.id == *id)) {
                return self.thread(ui, panel, chat, t, l);
            }
        }
        ui.column().w_fill().px(12).pt(10).pb(8).children(|ui| {
            let hint = if tab == Tab::Tasks { tr!("搜尋計畫和任務…") } else if tab == Tab::Know { tr!("搜尋這個聊天看得到的知識…") } else { tr!("搜尋：#3、@claude、或任何字") };
            ui.text_input(&mut self.mat.search).placeholder(hint).small().w_fill();
        });
        let q = self.mat.search.clone();
        ui.key((panel, tab as u8, self.mat.plan.is_some()), |ui| ui.scroll().fill().px(12).pb(16).gap(6).children(|ui| {
            if tab == Tab::Know {
                return self.know_pane(ui, panel, chat, &q);
            }
            if tab == Tab::Tasks {
                return self.tasks(ui, panel, chat, &q, l);
            }
            let mut any = false;
            if matches!(tab, Tab::All | Tab::Threads) {
                for t in threads.iter().rev().filter(|t| found(&q, t.num, &[&t.quote, chat.name(&t.agent)])) {
                    any = true;
                    let about = format!("{}@{} · {}", if t.status == "running" { tr!("回覆中 · ") } else { "" }, chat.name(&t.agent), ago(t.updated));
                    if ui.key(&t.id, |ui| line(ui, icons::THREAD, t.quote.trim(), tr!("one§討論串"), &about, l)) {
                        self.acts.push(Act::Materials(Tab::Threads));
                        self.mat.thread = Some(t.id.clone());
                    }
                }
            }
            if matches!(tab, Tab::All | Tab::Docs) {
                for a in docs.iter().rev().filter(|a| found(&q, 0, &[&a.title, chat.name(&a.by)])) {
                    any = true;
                    let (icon, kind) = match a.kind.as_str() {
                        "page" => (icons::PAGE, tr!("網址")),
                        "file" => (icons::ATTACH, tr!("檔案")),
                        "diagram" => (icons::OUTPUTS, tr!("圖")),
                        _ => (icons::DOC, tr!("網頁")),
                    };
                    if ui.key(&a.id, |ui| line(ui, icon, &a.title, kind, &format!("@{} · {}", chat.name(&a.by), ago(a.updated)), l)) {
                        match a.kind.as_str() {
                            "page" => self.acts.push(Act::Page(a.target.clone())),
                            "doc" => self.acts.push(Act::Doc { panel: panel.into(), id: a.target.clone() }),
                            "file" => self.acts.push(Act::File { panel: panel.into(), path: a.target.clone() }),
                            "diagram" => self.acts.push(Act::Doc { panel: panel.into(), id: a.target.clone() }),
                            _ => {}
                        }
                    }
                }
            }
            if matches!(tab, Tab::All | Tab::Polls) {
                for p in polls.iter().rev().filter(|p| found(&q, p.num, &[&p.question, tr!("投票")])) {
                    any = true;
                    if tab == Tab::Polls {
                        ui.key(&p.id, |ui| crate::chat::poll(ui, &mut self.acts, chat, p, panel));
                    } else if ui.key(&p.id, |ui| line(ui, icons::POLL, &p.question, tr!("one§投票"), if p.status == "open" { tr!("進行中") } else { tr!("已結束") }, l)) {
                        self.acts.push(Act::Materials(Tab::Polls));
                    }
                }
            }
            if tab == Tab::Polls && ui.button(tr!("發起投票")).icon(icons::ADD).ghost().small().clicked() {
                self.acts.push(Act::PollForm);
            }
            if !any {
                let none = match tab {
                    _ if !q.trim().is_empty() => tr!("沒有符合的"),
                    Tab::Threads => tr!("還沒有討論串。在 agent 的回覆裡反白一段文字，選「討論這段」。"),
                    Tab::Docs => tr!("還沒有文件。agent 寫的文件和分享的檔案會在這裡。"),
                    Tab::Polls => tr!("還沒有投票。"),
                    _ => tr!("還沒有素材。討論串、文件和投票會在這裡。"),
                };
                ui.column().w_fill().pt(24).px(8).items_center().children(|ui| drop(ui.text(none).text_size(12.5).text_color(l.dim)));
            }
        }));
    }

    fn tasks(&mut self, ui: &mut Ui<'_>, panel: &str, chat: &Chat, q: &str, l: Look) {
        let Some(plan) = self.mat.plan.as_ref().and_then(|id| chat.plans.iter().find(|p| p.id == *id)) else {
            for p in chat.plans.iter().filter(|p| found(q, p.num, &[&p.name]) || p.items.iter().any(|t| found(q, t.num, &[&t.text]))) {
                ui.key(&p.id, |ui| {
                    let (_, r) = ui.column().w_fill().px(10).py(9).gap(7).rounded(8).border(1, l.line).hover(|s| s.bg(l.lit(0.5))).children_with_response(|ui| {
                        ui.row().w_fill().gap(8).items_center().children(|ui| {
                            ui.icon(icons::TODO_LIST).size(14).text_color(l.dim);
                            ui.text(&p.name).text_size(13.5).font_semibold().truncate();
                            ui.spacer();
                            ui.text(format_args!("{}/{}", p.done(), p.items.len())).text_size(11.5).text_color(l.dim);
                        });
                        progress(ui, p, l);
                    });
                    if r.clicked() {
                        self.mat.plan = Some(p.id.clone());
                    }
                });
            }
            if chat.plans.is_empty() {
                ui.column().w_fill().pt(20).pb(12).items_center().children(|ui| drop(ui.text(tr!("還沒有計畫。")).text_size(12.5).text_color(l.dim)));
            }
            let enter = ui.text_input(&mut self.mat.list).placeholder(tr!("新待辦清單，Enter 建立")).small().w_fill().submitted();
            if enter && !self.mat.list.trim().is_empty() {
                self.acts.push(Act::Send(json!({ "t": "todo_list_create", "panel": panel, "name": self.mat.list.trim(), "kind": "todo" })));
                self.mat.list.clear();
            }
            return;
        };
        if ui.button(tr!("所有計畫")).icon(icons::PREV).ghost().small().clicked() {
            self.mat.plan = None;
        }
        ui.row().w_fill().px(4).gap(8).items_center().children(|ui| {
            ui.icon(icons::TODO_LIST).size(14).text_color(l.dim);
            ui.text(&plan.name).text_size(13.5).font_semibold().truncate();
            ui.text(tr!("（{}/{}）", plan.done(), plan.items.len())).text_size(12.5).text_color(l.dim);
            ui.spacer();
            if ui.button(tr!("自動執行")).icon(icons::AUTO).small().clicked() {
                self.acts.push(Act::NotYet(tr!("自動執行")));
            }
        });
        ui.column().w_fill().px(4).pb(8).children(|ui| progress(ui, plan, l));
        for (i, t) in plan.items.iter().enumerate().filter(|(_, t)| !t.archived && found(q, t.num, &[&t.text])) {
            ui.key(&t.id, |ui| self.task_line(ui, panel, chat, plan, i, t, l));
        }
        let enter = ui.text_input(&mut self.mat.task).placeholder(tr!("新任務，Enter 加到最後")).small().w_fill().submitted();
        if enter && !self.mat.task.trim().is_empty() {
            self.acts.push(Act::Send(json!({ "t": "todo_add", "panel": panel, "list": plan.id, "text": self.mat.task.trim() })));
            self.mat.task.clear();
        }
        let away: Vec<&Task> = plan.items.iter().filter(|t| t.archived).collect();
        if !away.is_empty() {
            ui.column().w_fill().pt(10).px(8).gap(4).children(|ui| {
                ui.text(tr!("完成區")).text_size(12).font_semibold().text_color(l.dim);
                for t in away {
                    ui.key(&t.id, |ui| drop(ui.text(format_args!("{} {}", t.num, t.text)).text_size(12.5).text_color(l.dim)));
                }
            });
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn task_line(&mut self, ui: &mut Ui<'_>, panel: &str, chat: &Chat, plan: &Plan, i: usize, t: &Task, l: Look) {
        let done = t.state == "done";
        ui.row().w_fill().min_h(32).px(10).py(5).gap(8).items_center().rounded(8).border(1, l.line).children(|ui| {
            ui.row().w(30).justify_end().children(|ui| drop(ui.text(t.num).text_size(11.5).text_color(l.dim)));
            let (icon, tip) = match t.state.as_str() {
                "done" => (icons::TASK_DONE, tr!("改回未完成")),
                "doing" => (icons::BUSY, tr!("標成完成")),
                "failed" => (icons::TASK_FAILED, tr!("失敗了：標成完成")),
                _ => (icons::TASK_TODO, tr!("標成完成")),
            };
            if tool(ui, icon, tip, done).clicked() {
                self.acts.push(Act::Send(json!({ "t": "todo_tick", "panel": panel, "list": plan.id, "ids": [t.id], "done": !done })));
            }
            let c = if done { l.dim } else { ui.theme().foreground };
            ui.text(&t.text).text_size(13).text_color(c).w_fill();
            if t.state == "doing" && !t.worker.is_empty() {
                ui.text(format_args!("@{}", chat.name(&t.worker))).text_size(11.5).text_color(l.dim);
            } else if let Some(n) = waits_for(plan, i) {
                ui.text(tr!("等 {n}")).text_size(11.5).text_color(l.dim);
            }
        });
    }

    fn new_thread(&mut self, ui: &mut Ui<'_>, panel: &str, chat: &Chat, msg: &str, quote: &str, l: Look) {
        let who = chat.messages.iter().find(|m| m.id == msg).map_or("agent", |m| chat.name(&m.from)).to_string();
        ui.column().w_fill().p(12).gap(10).children(|ui| {
            if ui.button(tr!("所有討論串")).icon(icons::PREV).ghost().small().clicked() {
                self.mat.about = None;
            }
            quote_of(ui, quote, l);
            ui.text(tr!("和 @{who} 另開一串討論。聊天裡的其他人看不到，也不會被打斷。")).text_size(12.5).text_color(l.dim);
            if let Some(text) = self.say_box(ui, tr!("想問什麼？Enter 送出")) {
                self.acts.push(Act::Send(json!({ "t": "thread_open", "panel": panel, "msg": msg, "quote": quote, "text": text })));
                self.mat.about = None;
            }
        });
    }

    fn thread(&mut self, ui: &mut Ui<'_>, panel: &str, chat: &Chat, t: &Thread, l: Look) {
        ui.column().w_fill().px(12).pt(10).gap(10).children(|ui| {
            if ui.button(tr!("所有討論串")).icon(icons::PREV).ghost().small().clicked() {
                self.mat.thread = None;
            }
            quote_of(ui, &t.quote, l);
        });
        ui.key(&t.id, |ui| ui.scroll().fill().px(12).py(10).gap(14).stick_to_end().children(|ui| {
            for (i, m) in t.messages.iter().chain(&t.live).enumerate() {
                ui.key(i, |ui| {
                    ui.column().w_fill().gap(4).children(|ui| {
                        ui.text(format_args!("{}{}", if m.from == "you" { "" } else { "@" }, chat.name(&m.from))).text_size(12.5).font_semibold().text_color(if m.from == "you" { l.dim } else { crate::look::color_of(&m.from) });
                        let mut words = markdown::parse(&m.text);
                        markdown::name(&mut words, &chat.names(l.accent));
                        if let Some(url) = markdown::show(ui, &words, 13.5) {
                            if url.starts_with("https://") || url.starts_with("http://") {
                                crate::chat::open_with_system(&url);
                            }
                        }
                    });
                });
            }
            if t.status == "running" {
                ui.spinner();
            }
        }));
        ui.column().w_fill().p(12).children(|ui| {
            if let Some(text) = self.say_box(ui, tr!("回覆這串，Enter 送出")) {
                self.acts.push(Act::Send(json!({ "t": "thread_send", "panel": panel, "thread": t.id, "text": text })));
            }
        });
    }

    fn say_box(&mut self, ui: &mut Ui<'_>, hint: &str) -> Option<String> {
        let enter = ui.text_input(&mut self.mat.say).placeholder(hint).w_fill().submitted();
        (enter && !self.mat.say.trim().is_empty() && self.away.is_none()).then(|| std::mem::take(&mut self.mat.say).trim().into())
    }
}

fn quote_of(ui: &mut Ui<'_>, quote: &str, l: Look) {
    let quote = if quote.trim().is_empty() { tr!("整則回覆") } else { quote };
    ui.row().w_fill().gap(10).items_stretch().children(|ui| {
        ui.column().w(3).rounded_full().bg(l.line_strong).children(|_| {});
        ui.text(quote.trim()).text_size(13).text_color(l.fg2).line_clamp(5).w_fill();
    });
}

fn progress(ui: &mut Ui<'_>, p: &Plan, l: Look) {
    let part = p.done() as f32 / p.items.len().max(1) as f32;
    let w = ui.available_width();
    ui.row().w_fill().h(3).rounded_full().bg(l.sel).children(|ui| ui.column().w(w * part).h(3).rounded_full().bg(l.accent).children(|_| {}));
}

/// One thing of the list; whether it was clicked.
fn line(ui: &mut Ui<'_>, icon: Icon, title: &str, kind: &str, about: &str, l: Look) -> bool {
    let (_, r) = ui.row().w_fill().px(10).py(8).gap(12).rounded(8).hover(|s| s.bg(l.lit(0.5))).children_with_response(|ui| {
        ui.icon(icon).size(14).text_color(l.dim);
        ui.column().w_fill().gap(4).children(|ui| {
            ui.text(title).text_size(12.5).line_clamp(2);
            ui.row().gap(8).items_center().children(|ui| {
                ui.row().px(5).rounded(4).bg(l.lit(0.6)).children(|ui| drop(ui.text(kind).text_size(10.5).text_color(l.dim)));
                ui.text(about).text_size(11.5).text_color(l.dim).truncate();
            });
        });
    });
    r.clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn things_are_found_by_number_and_by_all_the_words() {
        assert!(found("#3", 3, &["x"]) && !found("#3", 4, &["3"]));
        assert!(found("@Cla 規格", 0, &["視窗規格", "claude"]) && !found("規格 y", 0, &["視窗規格"]));
        assert!(found("", 1, &[]), "nothing asked: all");
    }
}
