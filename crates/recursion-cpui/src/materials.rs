//! What a chat left beside its words: threads, documents, plans, polls. On the right, over the chat.

use crate::icons;
use crate::file_icons;
use crate::look::{ago, avatar, clock, look, tool, tool_if, Icon, slide, Look};
use crate::markdown::{self, Block, Run};
use crate::media::{self, Share};
use crate::model::{Artifact, Chat, Plan, Poll, Task, Thread};
use crate::quote::{self, What};
use crate::remote;
use crate::view::{Act, Window};
use cpui::{Color, Key, Motion, Rect, Response, Ui};
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::rc::Rc;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Tab {
    All,
    Threads,
    Docs,
    Tasks,
    Polls,
    Know,
    /// Words looked for in the chat (find.rs).
    Find,
    /// What was said, to go back to (map.rs): with a button and a head of its own.
    Map,
    /// The chat's settings and its agents' (gear.rs): in the same way.
    Set,
}

/// One of the materials, by its id: of a document, that of the document itself.
#[derive(Debug, Clone, PartialEq)]
pub enum Thing {
    Doc(String),
    File(String),
    /// A picture the human sent, by its path.
    Sent(String),
    Thread(String),
    Poll(String),
    Plan(String),
}

/// Which of the documents are listed.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
enum Only {
    #[default]
    All,
    Files,
    Pictures,
}

/// What marks a thing in the list: its icon, in a colour of its own if it has one.
#[derive(Clone, Copy)]
struct Mark(Icon, Option<Color>);

impl From<Icon> for Mark {
    fn from(icon: Icon) -> Mark {
        Mark(icon, None)
    }
}

/// How far from its card's edge the buttons beside the arrow end.
const ARROW: f32 = 33.0;

/// What a file has to read, as far as it is shown here.
enum Words {
    Blocks(Vec<Block>),
    Plain(String),
    Gone,
    /// Of a kind its own program shows.
    Not,
}

/// What is looked at in the panel, and written in it.
#[derive(Default)]
pub struct State {
    /// Its edge, as it was taken hold of.
    held: Option<(f32, f32)>,
    /// The one whose card is unfolded, down to the end of the panel.
    open: Option<Thing>,
    /// Folding again: it is let go of once it is as small as it was.
    folding: bool,
    /// Where its card is in the list, which it grows from.
    from: Option<Rect>,
    area: Rect,
    /// What it shows, or showed: on its way out too.
    pub tab: Option<Tab>,
    pub there: bool,
    /// Closed by its own button: nothing is unfolded when it is opened again.
    pub leaving: bool,
    file: Option<(String, Option<remote::When>, Rc<Words>)>,
    /// The words a thread is to be begun about: the message, and what of it.
    pub about: Option<(String, String)>,
    /// Several of the documents are being chosen, to do something with all of them.
    pub picking: bool,
    picked: HashSet<String>,
    /// The one pressed last: with Shift, all from it to the next.
    last: Option<String>,
    sweep: Option<Sweep>,
    /// What a folder is asked for, to be copied to; the folder, once it is told.
    pub saving: Vec<PathBuf>,
    into: Option<PathBuf>,
    /// The documents of those whose text is still to come, by what name each is saved; and the names
    /// of those that won't come.
    pub waits: HashMap<String, String>,
    pub unsaved: Vec<String>,
    pub search: String,
    only: Only,
    /// What is written and not sent, by the thread (or the message a new one is about).
    says: HashMap<String, String>,
    /// The thread being started again, and from which of its messages.
    rewind: Option<(String, usize)>,
    task: String,
    list: String,
    pub map: crate::map::State,
    pub set: crate::gear::State,
}

/// Several chosen, or let go of, in one go: the pointer held and moved over them.
struct Sweep {
    from: usize,
    on: bool,
    before: HashSet<String>,
}

impl State {
    pub fn show(&mut self, it: Thing) {
        self.clear();
        self.done_picking();
        self.open = Some(it);
    }

    #[cfg(test)]
    pub fn chosen(&self, chat: &Chat) -> Vec<String> {
        self.listed(chat, Tab::Docs).iter().filter(|a| self.picked.contains(&a.id)).map(|a| a.title.clone()).collect()
    }

    #[cfg(test)]
    pub fn nothing(&self) -> bool {
        self.open.is_none()
    }

    /// Nothing unfolded.
    pub fn clear(&mut self) {
        (self.open, self.folding, self.from, self.file, self.about, self.rewind) = (None, false, None, None, None, None);
    }

    /// The daemon went: the documents to save that hadn't come don't.
    pub fn docs_lost(&mut self) {
        self.unsaved.extend(self.waits.drain().map(|w| w.1));
    }

    pub fn done_picking(&mut self) {
        (self.picking, self.last, self.sweep) = (false, None, None);
        self.picked.clear();
    }

    /// The documents listed now, the newest first.
    fn listed<'a>(&self, chat: &'a Chat, tab: Tab) -> Vec<&'a Artifact> {
        let only = if tab == Tab::Docs { self.only } else { Only::All };
        chat.artifacts.iter().rev().filter(|a| !a.removed)
            .filter(|a| only == Only::All || is_picture(a) == (only == Only::Pictures))
            .filter(|a| found(&self.search, 0, &[&a.title, chat.name(&a.by), &kind_of(a).1]))
            .collect()
    }

    /// Where it begins, across the window.
    pub fn left(&self) -> f32 {
        self.area.x
    }

    pub fn doc(&self) -> Option<&str> {
        match &self.open {
            Some(Thing::Doc(id)) => Some(id),
            _ => None,
        }
    }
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

/// The room that is left of a chat that gives way to them: for a card with its edges, and at the least.
const LEFT: f32 = 372.0;
const LITTLE: f32 = 300.0;

/// How wide they may be: beside others, all but an edge of their chat, if it lies under them.
fn most(room: f32, gives_way: bool) -> f32 {
    let left = if gives_way { LEFT + 5.0 } else if room < 700.0 { 40.0 } else { 200.0 };
    (room - left).max(280.0)
}

impl Window {
    /// Whether the chat stands beside the materials, not under them: what is looked for in it is to
    /// be seen, and so is each agent's card.
    fn gives_way(&self, chat: &Chat, room: f32) -> bool {
        let beside = |t: Option<Tab>| matches!(t, Some(Tab::Find | Tab::Map | Tab::Set));
        (beside(self.mat.tab) || beside(self.materials) || chat.mode.parallel) && room - 285.0 >= LITTLE
    }

    /// How much of its room a chat gives them.
    pub fn beside_materials(&self, panel: &str, room: f32) -> f32 {
        // At once, not as they come: its lines would be broken anew in every frame of that.
        let gives = self.materials.is_some() && self.gives_way(&self.model.chats[panel], room);
        let least = if self.materials == Some(Tab::Set) { 340.0f32.min(most(room, true)) } else { 280.0 };
        if gives { self.prefs.materials.clamp(280.0, most(room, true).min(720.0)).max(least) + 5.0 } else { 0.0 }
    }

    pub fn materials(&mut self, ui: &mut Ui<'_>, panel: &str) {
        if self.materials.is_some() {
            (self.mat.tab, self.mat.there) = (self.materials, true);
        }
        // It comes from the edge and goes back to it, as it was.
        let part = ui.animate_with("materials", if self.materials.is_some() { 1.0 } else { 0.0 }, slide());
        if part == 0.0 && self.materials.is_none() {
            self.mat.there = false;
            if std::mem::take(&mut self.mat.leaving) {
                self.mat.clear();
            }
            return;
        }
        let Some(tab) = self.mat.tab else { return };
        let panel = panel.to_string();
        let room = ui.available_width();
        let Some(gives) = self.model.chats.get(&panel).map(|c| self.gives_way(c, room)) else { return };
        // Its settings change the window's own of it: it stays in the model for them.
        let chat = if tab == Tab::Set { None } else { self.model.chats.remove(&panel) };
        let l = look(ui);
        let most = most(room, gives);
        let wide = self.prefs.materials.clamp(280.0, most.min(720.0));
        // Where there is no room for both, they have all of it.
        let wide = if tab == Tab::Set { if gives { wide.max(340.0f32.min(most)) } else { room.min(wide.max(420.0)) } } else { wide };
        let bg = ui.theme().background;
        // Not `Ui::resizable`: its panes would take the clicks meant for the chat beside it.
        let whole = ui.row().fill().justify_end().items_stretch();
        // Cut off at the edge only as it moves: a press is not for what is in something cut.
        let whole = if part < 1.0 { whole.overflow_hidden() } else { whole };
        whole.children(|ui| {
            let edge = ui.canvas(5, cpui::Sizing::FILL).aria_role(cpui::accesskit::Role::Splitter).aria_label(tr!("素材的寬度")).paint(|p| {
                let (w, h) = p.size();
                p.rect(Rect::new(0.0, 0.0, w, h), bg);
                p.rect(Rect::new(2.0, 0.0, 1.0, h), l.line);
            });
            if edge.hovered() || edge.pressed() {
                ui.set_cursor(cpui::CursorIcon::ResizeHorizontal);
            }
            if let Some((was, by)) = crate::look::pulled(ui, &edge, &mut self.mat.held, wide) {
                self.prefs.materials = (was - by).clamp(280.0, most.min(720.0));
            }
            // Nothing of the chat is pressed through it.
            ui.column().w(wide).h_fill().mr(-(wide + 5.0) * (1.0 - part)).bg(bg).hover(|s| s).children(|ui| match &chat {
                Some(chat) => self.panel(ui, tab, &panel, chat, l),
                None => self.gear(ui, &panel, l),
            });
        });
        if let Some(chat) = chat {
            self.model.chats.insert(panel, chat);
        }
    }

    fn panel(&mut self, ui: &mut Ui<'_>, tab: Tab, panel: &str, chat: &Chat, l: Look) {
        let docs: Vec<&Artifact> = chat.artifacts.iter().filter(|a| !a.removed).collect();
        let threads: Vec<&Thread> = chat.threads.iter().filter(|t| !t.removed).collect();
        let polls: Vec<&Poll> = chat.polls.iter().filter(|p| !p.removed).collect();
        let all = docs.len() + threads.len() + polls.len();
        if tab != Tab::Docs || self.mat.picking && !self.mat.picked.is_empty() && !docs.iter().any(|a| self.mat.picked.contains(&a.id)) {
            // Looked at something else, or what was chosen is all gone from the list.
            self.mat.done_picking();
        }
        if self.mat.picking && self.mat.open.is_none() && self.media.still() && ui.take_key(Key::Escape) {
            self.mat.done_picking();
        }
        self.saved(ui);
        if tab == Tab::Map {
            let (_, r) = ui.column().fill().children_with_response(|ui| self.map(ui, panel, chat, l));
            self.mat.area = r.rect();
            return;
        }
        // A thread has the panel to itself, under a head of its own.
        if tab == Tab::Threads {
            if let Some((msg, quote)) = self.mat.about.clone() {
                return self.new_thread(ui, panel, chat, &msg, &quote, l);
            }
        }
        if let Some(Thing::Thread(id)) = &self.mat.open {
            if let Some(t) = chat.threads.iter().find(|t| t.id == *id) {
                return self.thread(ui, panel, chat, t, l);
            }
        }
        ui.row().w_fill().h(35).px(12).gap(8).items_center().children(|ui| {
            if self.mat.picking {
                return self.pick_head(ui, chat, l);
            }
            ui.text(tr!("素材")).text_size(13).font_semibold();
            ui.text(all).text_size(12).text_color(l.dim);
            ui.spacer();
            if tab == Tab::Docs && !docs.is_empty() && self.mat.open.is_none() && word(ui, tr!("選取"), false, l) {
                self.mat.picking = true;
            }
            if tool(ui, icons::CLOSE, tr!("關閉素材"), false).clicked() {
                self.materials = None;
                self.mat.leaving = true;
            }
        });
        ui.column().w_fill().h(1).bg(l.line).children(|_| {});
        let (_, r) = ui.stack().fill().children_with_response(|ui| {
            ui.column().fill().children(|ui| self.cards(ui, tab, panel, chat, l));
            self.unfolded_card(ui, panel, chat, l);
            self.pick_foot(ui, panel, chat, l);
        });
        self.mat.area = r.rect();
    }

    /// The list, each thing folded.
    fn cards(&mut self, ui: &mut Ui<'_>, tab: Tab, panel: &str, chat: &Chat, l: Look) {
        let docs: Vec<&Artifact> = chat.artifacts.iter().filter(|a| !a.removed).collect();
        let threads: Vec<&Thread> = chat.threads.iter().filter(|t| !t.removed).collect();
        let polls: Vec<&Poll> = chat.polls.iter().filter(|p| !p.removed).collect();
        ui.row().w_fill().px(12).pt(9).gap(2).children(|ui| {
            for (t, name, n) in [(Tab::All, tr!("全部"), 0), (Tab::Threads, tr!("討論串"), threads.len()), (Tab::Docs, tr!("many§文件"), docs.len()), (Tab::Tasks, tr!("任務"), chat.plans.len()), (Tab::Polls, tr!("投票"), polls.len()), (Tab::Know, tr!("知識"), 0), (Tab::Find, tr!("搜尋"), 0)] {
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
                        self.find.focus = t == Tab::Find;
                        self.mat.clear();
                    }
                });
            }
        });
        if tab == Tab::Find {
            return self.find_page(ui, panel, chat, l);
        }
        ui.column().w_fill().px(12).pt(10).pb(8).children(|ui| {
            let hint = if tab == Tab::Tasks { tr!("搜尋計畫和任務…") } else if tab == Tab::Know { tr!("搜尋這個聊天看得到的知識…") } else { tr!("搜尋：#3、@claude、或任何字") };
            ui.text_input(&mut self.mat.search).placeholder(hint).small().w_fill();
        });
        if tab == Tab::Docs {
            let pictures = docs.iter().filter(|a| is_picture(a)).count();
            ui.row().w_fill().px(12).pb(8).gap(2).children(|ui| {
                for (only, name, n) in [(Only::All, tr!("全部"), docs.len()), (Only::Files, tr!("many§檔案"), docs.len() - pictures), (Only::Pictures, tr!("many§圖片"), pictures)] {
                    if ui.key(name, |ui| crate::know::chip(ui, l, None, name, Some(n), self.mat.only == only)) {
                        self.mat.only = only;
                    }
                }
            });
        }
        let only = if tab == Tab::Docs { self.mat.only } else { Only::All };
        let picking = ui.animate_with("picking", if self.mat.picking { 1.0 } else { 0.0 }, slide());
        let q = self.mat.search.clone();
        ui.key((panel, tab as u8, only as u8), |ui| ui.scroll().fill().px(12).pb(16.0 + 72.0 * picking).gap(6).children(|ui| {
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
                    let about = format!("{}@{} · {}", if t.status == "replying" { tr!("回覆中 · ") } else { "" }, chat.name(&t.agent), ago(t.updated));
                    let quote = if t.quote.trim().is_empty() { tr!("整則回覆") } else { t.quote.trim() };
                    self.card(ui, panel, chat, Thing::Thread(t.id.clone()), icons::THREAD, quote, tr!("one§討論串"), &about, l);
                }
            }
            let listed = if matches!(tab, Tab::All | Tab::Docs) { self.mat.listed(chat, tab) } else { vec![] };
            any |= !listed.is_empty();
            if tab == Tab::Docs && picking > 0.0 {
                self.pick_rows(ui, chat, &listed, picking, l);
            } else {
                for a in listed {
                    let (icon, kind) = kind_of(a);
                    let about = format!("@{} · {}", chat.name(&a.by), ago(a.updated));
                    let it = match a.kind.as_str() {
                        "doc" | "diagram" if crate::web::there() => Some(Thing::Doc(a.target.clone())),
                        "file" => Some(Thing::File(a.id.clone())),
                        _ => None,
                    };
                    match it {
                        Some(it) => self.card(ui, panel, chat, it, icon, &a.title, &kind, &about, l),
                        // Seen in a browser alone.
                        None => {
                            let r = ui.key(&a.id, |ui| ui.column().w_fill().children(|ui| {
                                let over = quote::over(ui);
                                let r = line(ui, icon, &a.title, &kind, &about, None, l);
                                quote::grip(ui, over, 1.0);
                                quote::set_over(ui, over, &r);
                                r
                            }));
                            quote::drag(ui, &r, panel, &quote::artifact(a), &a.title);
                            if r.clicked() {
                                self.acts.push(if a.kind == "page" { Act::Page(a.target.clone()) } else { Act::Doc { panel: panel.into(), id: a.target.clone() } });
                            }
                        }
                    }
                }
            }
            if matches!(tab, Tab::All | Tab::Polls) {
                for p in polls.iter().rev().filter(|p| found(&q, p.num, &[&p.question, tr!("投票")])) {
                    any = true;
                    self.card(ui, panel, chat, Thing::Poll(p.id.clone()), icons::POLL, &p.question, tr!("one§投票"), &outcome(p), l);
                }
            }
            if tab == Tab::Polls && ui.button(tr!("發起投票")).icon(icons::ADD).ghost().small().clicked() {
                self.acts.push(Act::PollForm);
            }
            if !any {
                let none = match tab {
                    _ if !q.trim().is_empty() => tr!("沒有符合的"),
                    Tab::Threads => tr!("還沒有討論串。在 agent 的回覆裡反白一段文字，選「討論這段」。"),
                    Tab::Docs if only == Only::Pictures => tr!("還沒有圖片。agent 分享的圖片會在這裡。"),
                    Tab::Docs => tr!("還沒有文件。agent 寫的文件和分享的檔案會在這裡。"),
                    Tab::Polls => tr!("還沒有投票。"),
                    _ => tr!("還沒有素材。討論串、文件和投票會在這裡。"),
                };
                ui.column().w_fill().pt(24).px(8).items_center().children(|ui| drop(ui.text(none).text_size(12.5).text_color(l.dim)));
            }
        }));
    }

    fn tasks(&mut self, ui: &mut Ui<'_>, panel: &str, chat: &Chat, q: &str, l: Look) {
            for p in chat.plans.iter().filter(|p| found(q, p.num, &[&p.name]) || p.items.iter().any(|t| found(q, t.num, &[&t.text]))) {
                ui.key(&p.id, |ui| {
                    let over = quote::over(ui);
                    let what = quote::of("todo", &p.id, &p.name);
                    let (_, r) = ui.column().w_fill().pl(15).pr(10).py(9).gap(7).rounded(8).border(1, l.line).hover(|s| s.bg(l.lit(0.5))).children_with_response(|ui| {
                        quote::grip(ui, over, 1.0);
                        ui.row().w_fill().h(24).gap(8).items_center().children(|ui| {
                            ui.icon(icons::TODO_LIST).size(14).text_color(l.dim);
                            ui.text(&p.name).text_size(13.5).font_semibold().truncate();
                            ui.spacer();
                            let n = crate::stuck::count(p);
                            if n > 0 {
                                ui.text(tr!("{n} 件等你")).text_size(11.5).text_color(l.warn);
                            }
                            ui.text(p.stands()).text_size(11.5).text_color(l.dim);
                            if over {
                                quote::button(ui, &mut self.acts, panel, what.clone());
                            }
                        });
                        progress(ui, p, l);
                    });
                    quote::set_over(ui, over, &r);
                    quote::drag(ui, &r, panel, &what, &p.name);
                    self.at_card(ui, chat, Thing::Plan(p.id.clone()), &r);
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
    }

    fn plan(&mut self, ui: &mut Ui<'_>, panel: &str, chat: &Chat, plan: &Plan, l: Look) {
        ui.row().w_fill().px(4).gap(8).items_center().children(|ui| {
            let runs = plan.auto.as_ref().is_some_and(|a| !a.paused);
            // Why it stands still, unless a task of it says so itself.
            let why = plan.auto.as_ref().map_or("", |a| a.why.as_str());
            ui.text(if crate::stuck::count(plan) == 0 { why } else { "" }).text_size(12).text_color(l.warn).w_fill();
            quote::button(ui, &mut self.acts, panel, quote::of("todo", &plan.id, &plan.name));
            let left = plan.items.iter().any(|t| !t.archived && !t.through());
            if left && (runs || plan.from.is_none()) {
                let b = if runs { ui.button(tr!("暫停")).icon(icons::STOP) } else { ui.button(tr!("自動執行")).icon(icons::AUTO) };
                if b.small().clicked() {
                    self.acts.push(Act::Send(json!({ "t": "plan_auto", "panel": panel, "list": plan.id, "on": !runs })));
                }
            }
        });
        ui.column().w_fill().px(4).pb(8).children(|ui| progress(ui, plan, l));
        for (i, t) in plan.items.iter().enumerate().filter(|(_, t)| !t.archived) {
            ui.key(&t.id, |ui| {
                self.task_line(ui, panel, chat, plan, i, t, l);
                ui.column().w_fill().pl(50).pr(10).children(|ui| crate::stuck::answers(ui, &mut self.acts, l, panel, chat, plan, t, &mut self.sent_back));
            });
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
        let what = quote::part("todo", &plan.id, &t.id, &t.text);
        let over = quote::over(ui);
        let (_, r) = ui.row().w_fill().min_h(32).px(10).py(5).gap(8).items_center().rounded(8).border(1, l.line).children_with_response(|ui| {
            quote::grip(ui, over, 2.0);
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
            quote::button(ui, &mut self.acts, panel, what.clone());
        });
        quote::set_over(ui, over, &r);
        quote::drag(ui, &r, panel, &what, &t.text);
    }

    /// Over a thread: back to the list, what it is, and the materials closed.
    fn thread_head(&mut self, ui: &mut Ui<'_>, what: &str, about: &str, l: Look) {
        ui.row().w_fill().h(36).px(12).gap(8).items_center().children(|ui| {
            if ui.button(tr!("返回")).icon(icons::PREV).ghost().small().clicked() {
                self.mat.clear();
            }
            ui.text(what).text_size(13).font_semibold();
            ui.text(about).text_size(12).text_color(l.dim).truncate();
            ui.spacer();
            if tool(ui, icons::CLOSE, tr!("關閉素材"), false).clicked() {
                self.materials = None;
                self.mat.leaving = true;
            }
        });
        ui.column().w_fill().h(1).bg(l.line).children(|_| {});
    }

    fn new_thread(&mut self, ui: &mut Ui<'_>, panel: &str, chat: &Chat, msg: &str, quote: &str, l: Look) {
        let who = chat.messages.iter().find(|m| m.id == msg).map_or("agent", |m| chat.name(&m.from)).to_string();
        self.thread_head(ui, tr!("新的討論串"), "", l);
        ui.scroll().fill().p(12).gap(10).children(|ui| {
            ui.text(tr!("和 @{who} 另開一串討論。聊天裡的其他人看不到，也不會被打斷。")).text_size(12).text_color(l.dim);
            quote_of(ui, quote, l);
        });
        let key = format!("new:{msg}:{quote}");
        if let Some(text) = self.say_box(ui, &key, &tr!("問 @{who}…（Enter 送出）"), false, l) {
            self.acts.push(Act::Send(json!({ "t": "thread_open", "panel": panel, "msg": msg, "quote": quote, "text": text })));
            self.mat.about = None;
        }
        ui.row().w_fill().h(12).children(|_| {});
    }

    fn thread(&mut self, ui: &mut Ui<'_>, panel: &str, chat: &Chat, t: &Thread, l: Look) {
        let who = chat.name(&t.agent).to_string();
        let busy = t.status == "replying";
        let state = match t.status.as_str() {
            "replying" => tr!("回覆中…"),
            "brought" => tr!("已帶回"),
            _ => tr!("等你回"),
        };
        self.thread_head(ui, &format!("#{}", t.num), &format!("@{who} · {state}"), l);
        // Only one of the human's own can be started again from, and not under a reply on its way.
        let rewind = self.mat.rewind.as_ref().filter(|r| r.0 == t.id && !busy && t.messages.get(r.1).is_some_and(|m| m.from == "you")).map(|r| r.1);
        if rewind.is_none() {
            self.mat.rewind = None;
        }
        let kind = |id: &str| chat.members.iter().find(|m| m.id == id).map_or("acp", |m| &m.kind).to_string();
        let mut from = None;
        ui.key(&t.id, |ui| ui.scroll().fill().p(12).gap(14).stick_to_end().children(|ui| {
            quote_of(ui, &t.quote, l);
            for (i, m) in t.messages.iter().enumerate() {
                let gone = rewind.is_some_and(|at| i >= at);
                ui.key(i, |ui| {
                    let row = ui.column().w_fill().opacity(if gone { 0.35 } else { 1.0 });
                    if m.from == "you" {
                        let (_, r) = row.items_end().children_with_response(|ui| {
                            let most = ui.available_width() * 0.88;
                            ui.column().max_w(most).px(11).py(7).rounded(12).bg(l.accent.alpha(0.25)).children(|ui| drop(ui.text(&m.text).text_size(13).selectable()));
                        });
                        if !busy {
                            ui.context_menu(&r).over_text().children(|ui| {
                                if ui.menu_item(tr!("從這則重新開始（Rewind）")).icon(icons::REWIND).clicked() {
                                    from = Some((i, m.text.clone()));
                                }
                            });
                        }
                    } else if m.from == "system" {
                        row.items_center().children(|ui| drop(ui.text(&m.text).text_size(12).text_color(l.dim)));
                    } else {
                        row.gap(4).children(|ui| {
                            // What the memory check says is no agent's.
                            let name = if m.from == "memory" { tr!("記憶查證").to_string() } else { format!("@{}", chat.name(&m.from)) };
                            ui.row().gap(6).items_center().children(|ui| {
                                avatar(ui, &kind(&m.from), 16);
                                ui.text(format_args!("{name} · {}", clock(m.ts))).mono().text_size(11.5).text_color(l.dim);
                            });
                            self.thread_words(ui, chat, &m.text, l);
                        });
                    }
                });
            }
            if busy {
                ui.column().w_fill().gap(4).children(|ui| {
                    ui.row().gap(6).items_center().children(|ui| {
                        avatar(ui, &kind(&t.agent), 16);
                        ui.text(format_args!("@{who}")).mono().text_size(11.5).text_color(l.dim);
                        ui.spinner().size(12);
                    });
                    if let Some(m) = t.live.as_ref().filter(|m| !m.text.is_empty()) {
                        self.thread_words(ui, chat, &m.text, l);
                    }
                });
            }
        }));
        let key = t.id.clone();
        if let Some((i, text)) = from {
            self.mat.says.insert(key.clone(), text);
            self.mat.rewind = Some((t.id.clone(), i));
        }
        if let Some(at) = rewind {
            let n = t.messages[at..].iter().filter(|m| m.from != "system").count();
            let mut leave = ui.take_key(Key::Escape);
            ui.row().w_fill().px(12).pb(6).gap(8).items_center().children(|ui| {
                ui.text(tr!("這則和之後的 {n} 則訊息會被刪除")).text_size(12).text_color(l.warn).w_fill();
                leave |= tool(ui, icons::CLOSE, tr!("取消"), false).clicked();
            });
            if leave {
                self.mat.rewind = None;
                self.mat.says.remove(&key);
            }
        }
        let hint = if busy { tr!("等 agent 回完…").to_string() } else { tr!("回覆 @{who}…（Enter 送出）") };
        if let Some(text) = self.say_box(ui, &key, &hint, busy, l) {
            self.acts.push(Act::Send(match self.mat.rewind.take().filter(|r| r.0 == t.id) {
                Some((_, at)) => json!({ "t": "thread_rewind", "panel": panel, "thread": t.id, "at": at, "text": text }),
                None => json!({ "t": "thread_send", "panel": panel, "thread": t.id, "text": text }),
            }));
        }
        ui.row().w_fill().px(12).pt(8).pb(12).justify_end().children(|ui| {
            // Nothing to conclude before the agent has had it.
            let no = busy || t.fork.is_none() || self.away.is_some();
            if ui.button(tr!("帶回聊天")).icon(icons::BRING).small().disabled(no).tooltip(tr!("請 agent 整理結論，貼回聊天")).clicked() {
                self.acts.push(Act::Send(json!({ "t": "thread_bring", "panel": panel, "thread": t.id })));
            }
        });
    }

    fn thread_words(&mut self, ui: &mut Ui<'_>, chat: &Chat, text: &str, l: Look) {
        let mut words = markdown::parse(text);
        markdown::name(&mut words, &chat.names(l.accent));
        if let Some(url) = markdown::show(ui, &words, 13.5) {
            if url.starts_with("https://") || url.starts_with("http://") {
                self.acts.push(Act::Page(url));
            }
        }
    }

    /// A thing in the list; a click unfolds it. What else can be done with it is there while the
    /// pointer is on it, where it is once unfolded.
    #[allow(clippy::too_many_arguments)]
    fn card(&mut self, ui: &mut Ui<'_>, panel: &str, chat: &Chat, it: Thing, icon: impl Into<Mark>, title: &str, kind: &str, about: &str, l: Look) {
        let icon = icon.into();
        let r = ui.key(format!("{it:?}"), |ui| ui.column().w_fill().children(|ui| {
            let r = line(ui, icon, title, kind, about, Some(false), l);
            let over = ui.local("over", || false);
            // Not through the one unfolded over it.
            let mut on = r.hovered() && self.mat.open.is_none();
            if over && quoted(chat, &it).is_some() {
                let row = ui.row().absolute().top(1).right(ARROW).h((r.rect().h - 2.0).max(20.0)).pl(8).gap(2).items_center().bg(l.raised);
                let (inside, row) = row.children_with_response(|ui| self.doors(ui, panel, chat, &it));
                on |= inside || row.hovered();
            }
            quote::grip(ui, over && quoted(chat, &it).is_some(), 1.0);
            if on != over {
                ui.local_mut("over", || false, |o| *o = on);
                ui.request_repaint();
            }
            r
        }));
        if let Some((what, label)) = quoted(chat, &it) {
            quote::drag(ui, &r, panel, &what, &label);
        }
        self.at_card(ui, chat, it, &r);
    }

    /// While several are chosen, what stands over the list: all of them, how many, and the end of it.
    fn pick_head(&mut self, ui: &mut Ui<'_>, chat: &Chat, l: Look) {
        let ids: Vec<&String> = self.mat.listed(chat, Tab::Docs).into_iter().map(|a| &a.id).collect();
        let n = ids.iter().filter(|id| self.mat.picked.contains(**id)).count();
        let all = n > 0 && n == ids.len();
        if word(ui, if all { tr!("取消全選") } else { tr!("全選") }, false, l) {
            for id in ids {
                if all { self.mat.picked.remove(id); } else { self.mat.picked.insert(id.clone()); }
            }
        }
        ui.spacer();
        ui.text(if n == 0 { tr!("選取項目").into() } else { tr!("已選 {} 項", n) }).text_size(13).font_semibold();
        ui.spacer();
        if word(ui, tr!("完成"), true, l) {
            self.mat.done_picking();
        }
    }

    /// The documents to choose from: a press chooses one, or lets go of it, and the pointer held and
    /// moved does the same to all it passes.
    fn pick_rows(&mut self, ui: &mut Ui<'_>, chat: &Chat, listed: &[&Artifact], part: f32, l: Look) {
        let (mut rects, mut hit) = (Vec::with_capacity(listed.len()), None);
        for (i, a) in listed.iter().enumerate() {
            let on = self.mat.picked.contains(&a.id);
            let (icon, kind) = kind_of(a);
            let about = format!("@{} · {}", chat.name(&a.by), ago(a.updated));
            let r = ui.key((&a.id, "pick"), |ui| {
                let mut hit = None;
                ui.stack().w_fill().children(|ui| {
                    ui.row().w_fill().items_center().children(|ui| {
                        ui.row().w(30.0 * part).h(20).overflow_hidden().children(|ui| tick(ui, on, l));
                        ui.column().w(cpui::Sizing::FILL).children(|ui| line(ui, icon, &a.title, &kind, &about, None, l));
                    });
                    // Over all of it: it is one thing to press.
                    ui.column().absolute().top(0).left(0).fill().children(|ui| {
                        let c = ui.canvas(cpui::Sizing::FILL, cpui::Sizing::FILL).aria_role(cpui::accesskit::Role::CheckBox).aria_label(&a.title).aria_value(if on { tr!("已選") } else { tr!("未選") });
                        hit = Some(c.paint(|p| if on {
                            let (w, h) = p.size();
                            p.rounded(Rect::new(30.0 * part, 0.0, w - 30.0 * part, h), 10.0, l.accent.alpha(0.09));
                        }));
                    });
                });
                hit.unwrap()
            });
            if r.hovered() {
                ui.set_cursor(cpui::CursorIcon::Pointer);
            }
            if self.mat.picking && ui.input().pressed && (r.pressed() || r.clicked()) {
                hit = Some(i);
            }
            rects.push(r.rect());
        }
        let (down, shift) = (ui.input().down, ui.input().shift);
        if let Some(i) = hit {
            let id = &listed[i].id;
            let last = self.mat.last.as_ref().filter(|_| shift).and_then(|x| listed.iter().position(|a| a.id == *x));
            let on = last.is_some() || !self.mat.picked.contains(id);
            self.mat.sweep = Some(Sweep { from: last.unwrap_or(i), on, before: self.mat.picked.clone() });
            self.mat.last = Some(id.clone());
        }
        let Some(s) = &self.mat.sweep else { return };
        // The one under the pointer, or the nearest above it.
        let to = hit.or_else(|| ui.pointer().map(|(_, y)| rects.iter().rposition(|r| r.y <= y).unwrap_or(0)));
        if let Some(to) = to.filter(|_| s.from < listed.len()) {
            let mut now = s.before.clone();
            for a in &listed[s.from.min(to)..=s.from.max(to)] {
                if s.on { now.insert(a.id.clone()); } else { now.remove(&a.id); }
            }
            if now != self.mat.picked {
                self.mat.picked = now;
                ui.request_repaint();
            }
        }
        if !down {
            self.mat.sweep = None;
        }
    }

    /// What is done with all that is chosen, in a bar that comes up from below.
    fn pick_foot(&mut self, ui: &mut Ui<'_>, panel: &str, chat: &Chat, l: Look) {
        let part = ui.animate_with("pick foot", if self.mat.picking && self.mat.open.is_none() { 1.0 } else { 0.0 }, slide());
        let area = self.mat.area;
        if part == 0.0 || area.h < 100.0 {
            return;
        }
        let picked: Vec<&Artifact> = self.mat.listed(chat, Tab::Docs).into_iter().filter(|a| self.mat.picked.contains(&a.id)).collect();
        let files = picked.iter().filter(|a| a.kind != "page").count();
        let (tall, wide) = (56.0, (area.w - 24.0).min(380.0));
        let bar = ui.row().absolute().left((area.w - wide) / 2.0).top(area.h - (tall + 12.0) * part).w(wide).h(tall).px(6).gap(4).items_center().rounded(16).border(1, l.line_strong).bg(l.menu).shadow_lg().hover(|s| s);
        let mut pressed = None;
        bar.children(|ui| {
            for (i, (icon, name, can, ink)) in [
                (icons::QUOTE, tr!("to§引用"), !picked.is_empty(), l.fg2),
                (icons::DOWNLOAD, tr!("儲存"), files > 0, l.fg2),
                (icons::TRASH, tr!("移除"), !picked.is_empty(), l.err),
            ].into_iter().enumerate() {
                let ink = if can { ink } else { l.faint };
                let (_, r) = ui.key(name, |ui| ui.column().w(cpui::Sizing::FILL).h(44).gap(3).center().rounded(11).when(can, |c| c.hover(|s| s.bg(l.lit(0.7)))).children_with_response(|ui| {
                    ui.icon(icon).size(17).text_color(ink);
                    ui.text(name).text_size(11).text_color(ink);
                }));
                if can && r.clicked() {
                    pressed = Some(i);
                }
            }
        });
        match pressed {
            Some(0) => {
                let d = self.drafts.entry(panel.into()).or_default();
                // As they are listed, the oldest first.
                for a in picked.iter().rev() {
                    if a.kind == "file" {
                        if !d.files.contains(&a.target) {
                            d.files.push(a.target.clone());
                        }
                    } else if !d.refs.iter().any(|r| r["id"] == a.id.as_str()) {
                        d.refs.push(json!({ "kind": a.kind, "id": a.id, "title": a.title }));
                    }
                }
                self.mat.done_picking();
            }
            Some(1) => {
                let root = self.root_of(panel);
                self.mat.saving = picked.iter().filter(|a| a.kind == "file").map(|a| remote::at(&root, &a.target)).collect();
                (self.mat.into, self.mat.unsaved) = (None, vec![]);
                self.mat.waits = picked.iter().filter(|a| !matches!(a.kind.as_str(), "file" | "page")).map(|a| (a.target.clone(), doc_name(&a.title, a.kind == "diagram"))).collect();
                if let Some(p) = self.project_of(panel).map(|p| p.id.clone()) {
                    if self.away.is_some() {
                        self.mat.docs_lost();
                    }
                    self.acts.extend(self.mat.waits.keys().map(|id| Act::Send(json!({ "t": "doc_get", "session": p, "doc": id }))));
                }
                if crate::sys::WEB {
                    self.mat.into = Some(PathBuf::new());
                } else {
                    ui.show_file_dialog("mat-save", cpui::FileDialog::open_folder().title(tr!("存到哪個資料夾")));
                }
            }
            Some(_) => self.acts.push(Act::Sure {
                title: tr!("從清單移除 {} 項？", picked.len()),
                text: tr!("只是不再列在素材裡，對話裡還看得到，檔案也不會刪除。").into(),
                yes: tr!("移除").into(),
                then: picked.iter().map(|a| json!({ "t": "output_remove", "panel": panel, "id": a.id })).collect(),
            }),
            None => {}
        }
    }

    /// Copies what was chosen, once a folder was.
    fn saved(&mut self, ui: &mut Ui<'_>) {
        if let Some(to) = ui.file_dialog_result("mat-save").and_then(|p| p.first().cloned()) {
            self.mat.into = Some(to);
        }
        if !self.mat.waits.is_empty() {
            return;
        }
        let Some(to) = self.mat.into.take() else { return };
        let (files, unsaved) = (std::mem::take(&mut self.mat.saving), std::mem::take(&mut self.mat.unsaved));
        if files.is_empty() && unsaved.is_empty() {
            return;
        }
        #[cfg(target_arch = "wasm32")]
        {
            let (n, lost) = (files.len(), unsaved.join(tr!("、")));
            files.into_iter().for_each(|f| self.take_out(f, false));
            let all = unsaved.is_empty() && self.away.is_none();
            self.acts.push(Act::Saved(if unsaved.is_empty() { tr!("開始下載 {n} 個檔案") } else { tr!("存了 {n} 個，{} 個存不了：{}", unsaved.len(), lost) }, all));
        }
        #[cfg(not(target_arch = "wasm32"))]
        let far = self.far.is_some();
        #[cfg(not(target_arch = "wasm32"))]
        self.soon(ui.waker(), far, move || {
            let mut bad = copy_all(&files, &to);
            let n = files.len() - bad.len();
            bad.extend(unsaved);
            Some(Act::Saved(if bad.is_empty() { tr!("已存 {n} 個檔案到 {}", to.display()) } else { tr!("存了 {n} 個，{} 個存不了：{}", bad.len(), bad.join(tr!("、"))) }, bad.is_empty()))
        });
    }

    /// What can be done with a thing besides reading it here; whether the pointer is on any of it.
    fn doors(&mut self, ui: &mut Ui<'_>, panel: &str, chat: &Chat, it: &Thing) -> bool {
        let (a, b) = match it {
            Thing::Doc(id) => {
                let q = quoted(chat, it).map(|(what, _)| quote::button(ui, &mut self.acts, panel, what).hovered());
                self.mark_button(ui, &format!("beside:{id}"), panel, id, self.mat.area.w > 560.0);
                self.widths(ui, id);
                // One as it was when it was drawn on has no window of its own.
                let a = tool_if(ui, icons::OPEN.at(14.0), tr!("在新視窗打開"), false, !id.contains('@'));
                if a.clicked() {
                    self.acts.push(Act::DocWindow { panel: panel.into(), id: id.into() });
                }
                let b = tool(ui, icons::BROWSER.at(14.0), tr!("用系統瀏覽器打開"), false);
                if b.clicked() {
                    self.acts.push(Act::DocOutside { panel: panel.into(), id: id.into() });
                }
                let own = chat.artifacts.iter().find(|a| a.target == *id && a.kind != "file");
                let named = self.project_of(panel).and_then(|p| p.docs.iter().find(|d| d.id == *id));
                let title = named.map(|d| d.title.clone()).or(own.map(|a| a.title.clone())).unwrap_or_default();
                let name = doc_name(&title, named.map_or(own.is_some_and(|a| a.kind == "diagram"), |d| d.kind == "diagram"));
                let c = tool(ui, icons::DOWNLOAD.at(14.0), tr!("另存新檔"), false);
                if c.clicked() {
                    self.acts.push(Act::DocSave { panel: panel.into(), id: id.into(), name });
                }
                if q == Some(true) || c.hovered() {
                    return true;
                }
                (a, b)
            }
            Thing::File(id) => {
                let Some(f) = chat.artifacts.iter().find(|a| a.id == *id) else { return false };
                let a = tool(ui, icons::QUOTE.at(14.0), tr!("引用到對話"), false);
                if a.clicked() {
                    self.acts.push(Act::Attach { panel: panel.into(), path: f.target.clone() });
                }
                let b = tool(ui, icons::OPEN.at(14.0), tr!("用系統的程式打開"), false);
                if b.clicked() {
                    self.acts.push(Act::File { panel: panel.into(), path: f.target.clone() });
                }
                let c = tool(ui, icons::DOWNLOAD.at(14.0), tr!("另存新檔"), false);
                if c.clicked() {
                    self.acts.push(Act::FileSave { panel: panel.into(), path: f.target.clone() });
                }
                if c.hovered() {
                    return true;
                }
                (a, b)
            }
            Thing::Sent(path) => {
                let a = tool(ui, icons::QUOTE.at(14.0), tr!("引用到對話"), false);
                if a.clicked() {
                    self.acts.push(Act::Attach { panel: panel.into(), path: path.clone() });
                }
                let b = tool(ui, icons::OPEN.at(14.0), tr!("用系統的程式打開"), false);
                if b.clicked() {
                    self.acts.push(Act::File { panel: panel.into(), path: path.clone() });
                }
                let c = tool(ui, icons::DOWNLOAD.at(14.0), tr!("另存新檔"), false);
                if c.clicked() {
                    self.acts.push(Act::FileSave { panel: panel.into(), path: path.clone() });
                }
                if c.hovered() {
                    return true;
                }
                (a, b)
            }
            _ => return quoted(chat, it).is_some_and(|(what, _)| quote::button(ui, &mut self.acts, panel, what).hovered()),
        };
        a.hovered() || b.hovered()
    }

    fn at_card(&mut self, ui: &Ui<'_>, chat: &Chat, it: Thing, r: &Response) {
        if r.clicked() {
            match &it {
                // One pressed with Ctrl or ⌘ begins to choose several.
                Thing::Doc(id) | Thing::File(id) if ui.input().command && self.materials == Some(Tab::Docs) => {
                    let Some(a) = chat.artifacts.iter().find(|a| !a.removed && (a.id == *id || a.target == *id)) else { return };
                    self.mat.picking = true;
                    self.mat.picked = HashSet::from([a.id.clone()]);
                    self.mat.last = Some(a.id.clone());
                }
                _ => self.mat.show(it.clone()),
            }
        }
        if self.mat.open.as_ref() == Some(&it) {
            self.mat.from = Some(r.rect());
        }
    }

    /// The one unfolded, over the list: it grows from its card to the end of the panel, and back.
    fn unfolded_card(&mut self, ui: &mut Ui<'_>, panel: &str, chat: &Chat, l: Look) {
        let goal = if self.mat.open.is_some() && !self.mat.folding { 1.0 } else { 0.0 };
        let part = ui.animate_with("unfold", goal, Motion::new(0.26).ease_out());
        if part == 0.0 && self.mat.folding {
            self.mat.clear();
        }
        let Some(it) = self.mat.open.clone() else { return };
        let file = |id: &str| chat.artifacts.iter().find(|a| a.id == id);
        let by = |a: &Artifact| format!("@{} · {}", chat.name(&a.by), ago(a.updated));
        // Of another chat, or taken away since: nothing to show.
        let head = match &it {
            Thing::Doc(id) => {
                let (id, was) = id.split_once('@').map_or((id.as_str(), None), |(i, n)| (i, Some(n)));
                let a = chat.artifacts.iter().find(|a| a.target == *id && a.kind != "file");
                let named = self.project_of(panel).and_then(|p| p.docs.iter().find(|d| d.id == *id)).map(|d| d.title.clone());
                let (icon, kind) = a.map_or((icons::DOC.into(), tr!("網頁").into()), kind_of);
                Some((icon, named.or(a.map(|a| a.title.clone())).unwrap_or(tr!("文件").into()), kind, was.map(|n| tr!("第 {n} 版，你標示時的樣子").to_string()).or(a.map(by)).unwrap_or_default()))
            }
            Thing::File(id) => file(id).map(|a| {
                let (icon, kind) = kind_of(a);
                (icon, a.title.clone(), kind, by(a))
            }),
            Thing::Sent(path) => {
                let (icon, kind) = file_mark(path);
                let when = chat.messages.iter().rev().find(|m| m.files.contains(path)).map(|m| format!(" · {}", ago(m.ts))).unwrap_or_default();
                Some((icon, path.rsplit(['/', '\\']).next().unwrap_or(path).into(), kind, format!("{}{when}", tr!("你"))))
            }
            Thing::Thread(id) => chat.threads.iter().find(|t| t.id == *id).map(|t| (icons::THREAD.into(), if t.quote.trim().is_empty() { tr!("整則回覆").into() } else { t.quote.trim().to_string() }, tr!("one§討論串").into(), format!("@{} · {}", chat.name(&t.agent), ago(t.updated)))),
            Thing::Poll(id) => chat.polls.iter().find(|p| p.id == *id).map(|p| (icons::POLL.into(), p.question.clone(), tr!("one§投票").into(), outcome(p))),
            Thing::Plan(id) => chat.plans.iter().find(|p| p.id == *id).map(|p| (icons::TODO_LIST.into(), p.name.clone(), tr!("任務").into(), p.stands())),
        };
        let Some((icon, title, kind, about)) = head else { return };
        let area = self.mat.area;
        // The panel was just opened with it: its place is known from the next frame.
        if area.h < 100.0 {
            return ui.request_repaint();
        }
        let (top, tall) = (8.0, (area.h - 16.0).max(60.0));
        // From where it is in the list, or, not in sight there, from the top.
        let from = self.mat.from.map_or((top, 52.0), |r| ((r.y - area.y).clamp(top, area.h), r.h));
        let (y, h) = (from.0 + (top - from.0) * part, from.1 + (tall - from.1) * part);
        let still = part == 1.0;
        let bg = ui.theme().background;
        if still {
            // Covered, not gone: the list is where it was as it folds.
            ui.column().absolute().top(0).left(0).fill().bg(bg).hover(|s| s).children(|_| {});
        }
        let card = ui.column().absolute().top(y).left(8).w((area.w - 16.0).max(100.0)).h(h).rounded(10).border(1, l.line_strong).bg(bg).hover(|s| s);
        // Cut off only as it moves: a press is not for what is in something cut.
        let card = if still { card } else { card.overflow_hidden() };
        card.children(|ui| {
            ui.row().w_fill().pr(7).gap(2).items_center().children(|ui| {
                if let Thing::Doc(id) = &it {
                    ui.row().pl(7).children(|ui| self.mark(ui, &format!("beside:{id}"), Some(id)));
                }
                let r = ui.column().w(cpui::Sizing::FILL).children(|ui| line(ui, icon, &title, &kind, &about, Some(true), l));
                if r.clicked() {
                    self.mat.folding = true;
                }
                self.doors(ui, panel, chat, &it);
                // Where the list has it: the same place folds it again.
                if tool(ui, icons::DROPDOWN.at(13.0), tr!("收起"), false).clicked() {
                    self.mat.folding = true;
                }
            });
            ui.column().w_fill().h(1).bg(l.line).children(|_| {});
            // Of its last size from the first: a page isn't laid out anew at each step.
            let rest = (tall - 2.0 - 54.0).max(20.0);
            // Its edge is seen, and its round corners.
            let body = ui.column().w_fill().px(1).pb(7);
            let body = if still { body.h(cpui::Sizing::FILL) } else { body.h(rest).min_h(rest) };
            body.children(|ui| ui.key(format!("{it:?}"), |ui| match &it {
                Thing::Doc(id) => self.doc_here(ui, panel, id, l),
                Thing::File(id) => if let Some(a) = file(id) { self.file(ui, panel, &a.target, l) },
                Thing::Sent(path) => self.file(ui, panel, path, l),
                // Has the whole panel (`panel`).
                Thing::Thread(_) => {}
                Thing::Poll(id) => if let Some(p) = chat.polls.iter().find(|p| p.id == *id) {
                    ui.scroll().fill().p(10).children(|ui| crate::chat::poll(ui, &mut self.acts, chat, p, panel));
                },
                Thing::Plan(id) => if let Some(p) = chat.plans.iter().find(|p| p.id == *id) {
                    ui.scroll().fill().px(10).py(10).gap(6).children(|ui| self.plan(ui, panel, chat, p, l));
                },
            }));
        });
    }

    /// A file, seen in its card.
    fn file(&mut self, ui: &mut Ui<'_>, panel: &str, path: &str, l: Look) {
        let root = self.root_of(panel);
        if let Some(s) = Share::of(path, path) {
            ui.scroll().fill().p(10).children(|ui| match s.kind {
                media::Kind::Picture => self.media.whole(ui, &s, panel, &root),
                _ => self.media.show(ui, &mut self.acts, &[s], panel, &root),
            });
            return;
        }
        let file = remote::at(&root, path);
        // Another computer's comes first; one that came before is shown meanwhile.
        // In a browser, one that isn't to be seen here isn't fetched whole to say so.
        let came = if crate::sys::WEB && !in_words(&file) { Some(Ok(())) } else { remote::want(&file, ui.waker()) };
        if came.is_none() && !crate::sys::is_file(&file) {
            ui.column().fill().center().children(|ui| drop(ui.spinner()));
            return;
        }
        // Read again only when it was written.
        let when = remote::when(&file);
        if self.mat.file.as_ref().is_none_or(|(p, w, _)| p != path || *w != when) {
            self.mat.file = Some((path.into(), when, Rc::new(words_of(&file))));
        }
        let Some((_, _, words)) = self.mat.file.clone() else { return };
        ui.scroll().fill().p(12).gap(10).children(|ui| match &*words {
            Words::Blocks(b) => if let Some(url) = markdown::show(ui, b, 13.0) {
                if crate::web::on_net(&url) {
                    self.acts.push(Act::Page(url));
                }
            },
            Words::Plain(t) => drop(ui.text(t).mono().text_size(12).line_height(19).selectable().w_fill()),
            w => ui.column().w_fill().py(40).gap(12).items_center().children(|ui| {
                let gone = matches!(w, Words::Gone);
                ui.text(if gone { tr!("檔案不在了：{path}") } else { tr!("這種檔案不能在這裡看。").into() }).text_size(13).text_color(l.dim);
                if !gone && ui.button(tr!("用系統的程式打開")).small().clicked() {
                    self.acts.push(Act::File { panel: panel.into(), path: path.into() });
                }
            }),
        });
    }

    /// A thread's box to write in: it has the keyboard as it comes, Enter sends and Shift+Enter
    /// starts a line, as in the chat's. `wait`: nothing is sent yet.
    fn say_box(&mut self, ui: &mut Ui<'_>, key: &str, hint: &str, wait: bool, l: Look) -> Option<String> {
        let composing = !ui.input().preedit.is_empty();
        let enter = ui.input().keys.contains(&Key::Enter) && !ui.input().shift && !composing;
        let mut text = self.mat.says.remove(key).unwrap_or_default();
        let no = wait || self.away.is_some();
        let mut go = false;
        ui.column().w_fill().px(12).children(|ui| {
            ui.column().w_fill().p(8).gap(4).rounded(14).border(1, l.line_strong).bg(l.field).children(|ui| {
                let input = ui.key(key, |ui| ui.text_input(&mut text).placeholder(hint).unframed().w_fill().autofocus().multiline(3).max_rows(8).response());
                if enter && input.changed() {
                    if let Some(at) = ui.text_selection(&input).map(|s| s.range().start).filter(|&at| at > 0 && text.as_bytes().get(at - 1) == Some(&b'\n')) {
                        text.remove(at - 1);
                        go = true;
                    }
                }
                ui.row().w_fill().justify_end().children(|ui| {
                    let send = ui.button(tr!("送出")).icon(icons::UP).icon_only().small();
                    go |= if no || text.trim().is_empty() { send.disabled(true).tooltip(tr!("送出（Enter）")).clicked() } else { send.primary().tooltip(tr!("送出（Enter）")).clicked() };
                });
            });
        });
        if go && !no && !text.trim().is_empty() {
            return Some(text.trim().into());
        }
        if !text.is_empty() {
            self.mat.says.insert(key.into(), text);
        }
        None
    }
}

/// What a card puts in the box, and what it is called there. A plan's has its own (`tasks`).
fn quoted(chat: &Chat, it: &Thing) -> Option<(What, String)> {
    let shared = |a: &Artifact| (quote::artifact(a), a.title.clone());
    match it {
        Thing::Doc(id) => chat.artifacts.iter().find(|a| !a.removed && a.target == *id && a.kind != "file").map(shared),
        Thing::File(id) => chat.artifacts.iter().find(|a| a.id == *id).map(shared),
        Thing::Sent(path) => Some((What::File(path.clone()), path.rsplit(['/', '\\']).next().unwrap_or(path).into())),
        Thing::Thread(id) => chat.threads.iter().find(|t| t.id == *id).map(|t| {
            let title = if t.quote.trim().is_empty() { tr!("整則回覆") } else { t.quote.trim() };
            (quote::of("thread", id, title), title.into())
        }),
        Thing::Poll(id) => chat.polls.iter().find(|p| p.id == *id).map(|p| (quote::of("poll", id, &p.question), p.question.clone())),
        Thing::Plan(_) => None,
    }
}

/// Words to press, in the app's colour.
fn word(ui: &mut Ui<'_>, name: &str, strong: bool, l: Look) -> bool {
    let (_, r) = ui.key((name, "word"), |ui| ui.row().h(26).px(6).items_center().rounded(7).hover(|s| s.bg(l.lit(0.6))).children_with_response(|ui| {
        let t = ui.text(name).text_size(13).text_color(l.accent);
        if strong {
            t.font_semibold();
        }
    }));
    r.clicked()
}

/// The circle before a thing to choose, filled once it is.
fn tick(ui: &mut Ui<'_>, on: bool, l: Look) {
    let row = ui.row().size(20, 20).center().rounded_full();
    let row = if on { row.bg(l.accent) } else { row.border(1.5, l.line_strong) };
    row.children(|ui| if on {
        ui.icon(icons::CHECK).size(12).text_color(Color::hex(0xffffff));
    });
}

/// The name a document is saved by: its title, without what a file's name can't have.
fn doc_name(title: &str, picture: bool) -> String {
    let t: String = title.chars().map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { '-' } else { c }).take(80).collect();
    let t = t.trim().trim_matches('.').trim();
    format!("{}.{}", if t.is_empty() { "document" } else { t }, if picture { "svg" } else { "html" })
}

/// Copies files into a folder, beside what is there: none is written over. The names of those it
/// couldn't.
fn copy_all(files: &[PathBuf], to: &Path) -> Vec<String> {
    let mut bad = vec![];
    for f in files {
        let name = f.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let (stem, end) = name.rsplit_once('.').filter(|x| !x.0.is_empty()).map_or((name.as_str(), String::new()), |(s, e)| (s, format!(".{e}")));
        let copied = (1..1000).map(|n| to.join(if n == 1 { name.clone() } else { format!("{stem} ({n}){end}") })).find(|p| !p.exists()).is_some_and(|p| remote::ready(f).is_ok() && crate::sys::fs::copy(f, p).is_ok());
        if !copied {
            bad.push(name);
        }
    }
    bad
}

fn quote_of(ui: &mut Ui<'_>, quote: &str, l: Look) {
    let quote = if quote.trim().is_empty() { tr!("整則回覆") } else { quote };
    ui.row().w_fill().items_stretch().rounded(6).bg(l.side).overflow_hidden().children(|ui| {
        ui.column().w(3).bg(l.accent).children(|_| {});
        ui.column().w_fill().px(10).py(5).children(|ui| drop(ui.text(quote.trim()).text_size(12.5).text_color(l.dim).line_clamp(7).w_fill()));
    });
}

fn progress(ui: &mut Ui<'_>, p: &Plan, l: Look) {
    let part = (p.done() + p.skipped()) as f32 / p.items.len().max(1) as f32;
    let w = ui.available_width();
    ui.row().w_fill().h(3).rounded_full().bg(l.sel).children(|ui| ui.column().w(w * part).h(3).rounded_full().bg(l.accent).children(|_| {}));
}

/// How a poll stands, in a line: nothing of the votes while it is open.
fn outcome(p: &Poll) -> String {
    if p.status == "open" {
        let done = p.voters.iter().filter(|v| p.votes.iter().any(|x| x.voter == **v)).count();
        return tr!("進行中 · {done}/{} 已投", p.voters.len());
    }
    let n: Vec<usize> = (0..p.options.len()).map(|i| p.votes.iter().filter(|v| v.option == i).count()).collect();
    let top = n.iter().copied().max().unwrap_or(0);
    let won: Vec<String> = n.iter().zip('A'..).filter(|(n, _)| **n == top).map(|(_, c)| c.to_string()).collect();
    match won.len() {
        _ if top == 0 => tr!("已結束 · 沒有人投票").into(),
        1 => tr!("已結束 · {} 勝出（{top} 票）", won[0]),
        _ => tr!("已結束 · {} 平手（各 {top} 票）", won.join(tr!("、"))),
    }
}

/// One thing of the list, or the head of its card (`open`); its response.
fn line(ui: &mut Ui<'_>, Mark(icon, ink): Mark, title: &str, kind: &str, about: &str, open: Option<bool>, l: Look) -> Response {
    let row = ui.row().w_fill().pl(15).pr(10).py(8).gap(12).items_center().rounded(10);
    let row = if open == Some(true) { row } else { row.border(1, l.line).bg(l.raised).hover(|s| s.border(1, l.line_strong)) };
    row.children_with_response(|ui| {
        // A dark one is made lighter where it is on something dark.
        let ink = ink.map_or(l.dim, |c| if ui.theme().is_dark() { c.mix(Color::hex(0xffffff), 0.3) } else { c });
        ui.icon(icon).size(16).text_color(ink);
        ui.column().w_fill().gap(4).children(|ui| {
            ui.text(title).text_size(12.5).line_clamp(2);
            ui.row().w_fill().gap(8).items_center().children(|ui| {
                ui.row().px(5).rounded(4).bg(l.lit(0.6)).children(|ui| drop(ui.text(kind).text_size(10.5).text_color(l.dim)));
                // It gives way, not the word before it.
                ui.row().w(cpui::Sizing::FILL).children(|ui| drop(ui.text(about).text_size(11.5).text_color(l.dim).truncate()));
            });
        });
        if open == Some(false) {
            ui.icon(icons::EXPAND).size(13).text_color(l.dim);
        }
    }).1
}

/// Its mark, and what it is in a word: of a file, what its name ends in.
fn kind_of(a: &Artifact) -> (Mark, String) {
    let (icon, kind) = match a.kind.as_str() {
        "file" => return file_mark(&a.target),
        "page" => (icons::PAGE, tr!("網址")),
        "diagram" => (icons::OUTPUTS, tr!("圖")),
        _ => (icons::DOC, tr!("網頁")),
    };
    (icon.into(), kind.into())
}

fn file_mark(path: &str) -> (Mark, String) {
    let (icon, ink) = file_icons::of(path);
    (Mark(icon, ink.map(Color::hex)), ending(path).unwrap_or(tr!("檔案").into()))
}

/// What a file's name ends in, as it is spoken of: PNG.
fn ending(path: &str) -> Option<String> {
    let (name, kind) = path.rsplit(['/', '\\']).next()?.rsplit_once('.')?;
    (!name.is_empty() && (1..=8).contains(&kind.len()) && kind.chars().all(|c| c.is_ascii_alphanumeric())).then(|| kind.to_uppercase())
}

fn is_picture(a: &Artifact) -> bool {
    a.kind == "file" && media::is_picture(&a.target)
}

/// Whether a file's words are shown here, by its kind.
fn in_words(file: &Path) -> bool {
    file.extension().is_some_and(|e| ["md", "txt", "log", "csv", "json"].contains(&e.to_string_lossy().to_lowercase().as_str()))
}

/// A file's words, by its kind; the first of a long one.
fn words_of(file: &Path) -> Words {
    const MOST: u64 = 400_000;
    let kind = file.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if !in_words(file) {
        return if crate::sys::WEB || file.is_file() { Words::Not } else { Words::Gone };
    }
    let mut b = Vec::new();
    let read = if crate::sys::WEB {
        crate::sys::fs::read(file).map(|all| b.extend(all.into_iter().take(MOST as usize)))
    } else {
        crate::sys::fs::File::open(file).and_then(|f| f.take(MOST).read_to_end(&mut b)).map(drop)
    };
    if read.is_err() {
        return Words::Gone;
    }
    let mut text = String::from_utf8_lossy(&b).into_owned();
    if b.len() as u64 == MOST {
        text.push_str("\n…");
    }
    match kind.as_str() {
        "md" => Words::Blocks(markdown::parse(&text)),
        "csv" => Words::Blocks(vec![Block::Table(csv(&text, 200))]),
        _ => Words::Plain(text),
    }
}

/// A CSV's rows, at most so many: cells between quotes may have commas and lines in them.
fn csv(text: &str, most: usize) -> Vec<Vec<Vec<Run>>> {
    let (mut rows, mut row, mut cell, mut quoted) = (Vec::new(), Vec::new(), String::new(), false);
    let run = |s: &mut String| vec![Run { text: std::mem::take(s), ..Run::default() }];
    let mut all = text.trim_start_matches('\u{feff}').chars().peekable();
    while let Some(c) = all.next() {
        match c {
            '"' if quoted && all.peek() == Some(&'"') => cell.extend(all.next()),
            '"' if quoted || cell.is_empty() => quoted = !quoted,
            ',' if !quoted => row.push(run(&mut cell)),
            '\r' if !quoted => {}
            '\n' if !quoted => {
                row.push(run(&mut cell));
                rows.push(std::mem::take(&mut row));
                if rows.len() == most {
                    rows.push(vec![run(&mut "…".to_string())]);
                    return rows;
                }
            }
            c => cell.push(c),
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(run(&mut cell));
        rows.push(row);
    }
    rows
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

    #[test]
    fn a_document_is_saved_by_its_title() {
        assert_eq!(super::doc_name("看板示意（可以點）", false), "看板示意（可以點）.html");
        assert_eq!(super::doc_name("a/b: ..\\c?", true), "a-b- ..-c-.svg");
        assert_eq!([super::doc_name("../", false), super::doc_name(" .. ", false)], ["-.html", "document.html"]);
        assert!(super::doc_name(&"長".repeat(300), false).len() < 255);
    }

    #[test]
    fn copies_stand_beside_what_is_there() {
        let dir = crate::sys::temp_dir().join(format!("rq-copy-{}", crate::sys::id()));
        let (a, b, to) = (dir.join("a"), dir.join("b"), dir.join("to"));
        for d in [&a, &b, &to] {
            crate::sys::fs::create_dir_all(d).unwrap();
        }
        crate::sys::fs::write(a.join("x.png"), "1").unwrap();
        crate::sys::fs::write(b.join("x.png"), "2").unwrap();
        crate::sys::fs::write(to.join("x.png"), "old").unwrap();
        assert_eq!(super::copy_all(&[a.join("x.png"), b.join("x.png"), a.join("gone.md")], &to), ["gone.md"]);
        let read = |n: &str| crate::sys::fs::read_to_string(to.join(n)).unwrap();
        assert_eq!([read("x.png"), read("x (2).png"), read("x (3).png")], ["old", "1", "2"]);
        crate::sys::fs::remove_dir_all(&dir).ok();
    }
}
