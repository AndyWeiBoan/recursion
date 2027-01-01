//! A project's Wiki: the decisions its chats' recaps brought to it, by chapter, each with how it
//! came to be, and its terms (ui/src/WikiViews.tsx).

use crate::quote;
use crate::books::{Decision, Run, Sorting, Wiki, WikiTerm};
use crate::icons;
use crate::look::{clock, date, look, tool, tool_if, Look};
use crate::recaps::{elapsed, meter, none, section, tag, Of};
use crate::view::{Act, Window};
use cpui::Ui;
use serde_json::json;
use std::collections::HashSet;
use std::rc::Rc;
use crate::sys::time::Duration;

#[derive(Debug, Clone, Default, PartialEq)]
enum Pick {
    /// What there is to say yes to, else the first chapter.
    #[default]
    First,
    /// "": decisions under no chapter.
    Chapter(String),
    Term(String),
    /// Those the human says are no decisions, and those moved out.
    Denied,
    Out,
}

/// The Wiki open to read.
pub struct View {
    project: String,
    chat: String,
    /// Opened from Knowledge: its chat may be closed.
    far: bool,
    pick: Pick,
    query: String,
    open: HashSet<String>,
    only_here: bool,
    /// Of those proposed to go, the ones to stay.
    stay: HashSet<String>,
}

#[derive(Default)]
pub struct State {
    pub view: Option<View>,
    /// Its card in Materials is unfolded.
    open: bool,
}

fn when(ms: u64) -> String {
    let (m, d, ..) = date(ms);
    format!("{m}/{d} {}", clock(ms))
}

fn mss(s: u64) -> String {
    format!("{}:{:02}", s / 60, s % 60)
}

/// The last sorting out: when, what it read and wrote, how long it took.
fn last_run(l: &Sorting) -> String {
    let t = crate::dash::tokens;
    let used = if l.tokens_in + l.tokens_out > 0 { tr!("{} tokens（讀 {}、寫 {}）", t(l.tokens_in + l.tokens_out), t(l.tokens_in), t(l.tokens_out)) } else { tr!("沒有回報 token 用量").into() };
    let skipped = if l.skipped > 0 { tr!(" · 跨章比對有 {} 批沒做完，有些被推翻的可能沒標到", l.skipped) } else { String::new() };
    tr!("上次整理 {} · {used} · 花了 {}{skipped}", when(l.time), mss(l.secs))
}

/// The chapters in their order, each with its decisions; under "" those in none.
fn chapters<'a>(w: &'a Wiki, seen: impl Fn(&Decision) -> bool) -> Vec<(&'a str, Vec<&'a Decision>)> {
    let live: Vec<&Decision> = w.items.iter().filter(|d| d.listed() && seen(d)).collect();
    let of = |c: &str| live.iter().copied().filter(|d| d.chapter == c).collect::<Vec<_>>();
    let mut out: Vec<(&str, Vec<&Decision>)> = w.chapters.iter().map(|c| (c.as_str(), of(c))).collect();
    out.push(("", live.iter().copied().filter(|d| d.chapter.is_empty() || !w.chapters.contains(&d.chapter)).collect()));
    out.retain(|c| !c.1.is_empty());
    out
}

fn chapter_name(c: &str) -> &str {
    if c.is_empty() { tr!("其他") } else { c }
}

/// What a decision replaced, and what those did, in the order they were made.
fn past<'a>(items: &'a [Decision], id: &str) -> Vec<&'a Decision> {
    let (mut all, mut todo) = (HashSet::new(), vec![id.to_string()]);
    while let Some(n) = todo.pop() {
        for d in items.iter().filter(|d| d.status == "replaced" && d.by == n) {
            if all.insert(d.id.as_str()) {
                todo.push(d.id.clone());
            }
        }
    }
    items.iter().filter(|d| all.contains(d.id.as_str())).collect()
}

/// The decisions a search finds: by any of its words or the other names the terms give them, those
/// with more of them first (as memory.rs of the daemon finds them).
fn ranked<'a>(items: &[&'a Decision], query: &str, terms: &[WikiTerm]) -> Vec<&'a Decision> {
    let whole = query.trim().to_lowercase();
    let mut keys: Vec<Vec<String>> = Vec::new();
    for k in whole.split(|c: char| c.is_whitespace() || ",，、;；|".contains(c)).filter(|k| !k.is_empty()) {
        if keys.iter().any(|x| x[0] == k) {
            continue;
        }
        let mut names = vec![k.to_string()];
        for t in terms {
            let all: Vec<String> = std::iter::once(&t.name).chain(&t.aliases).map(|n| n.to_lowercase()).collect();
            if all.iter().any(|n| n == k) {
                names.extend(all);
            }
        }
        keys.push(names);
    }
    let mut out: Vec<(usize, &Decision)> = items
        .iter()
        .map(|d| {
            let text = d.text.to_lowercase();
            let hits = keys.iter().filter(|names| names.iter().any(|n| text.contains(n.as_str()))).count();
            (hits * 2 + (keys.len() > 1 && text.contains(&whole)) as usize, *d)
        })
        .filter(|x| x.0 > 0)
        .collect();
    out.sort_by_key(|x| std::cmp::Reverse(x.0));
    out.into_iter().map(|x| x.1).collect()
}

/// Where a decision was made, as a chat sees it.
fn place(d: Option<&Decision>, here: &str) -> String {
    match d {
        None => "?".into(),
        Some(d) if d.chat == here || d.chat.is_empty() => format!("#{}", d.at),
        Some(d) => format!("{} #{}", if d.chat_label.is_empty() { "?" } else { &d.chat_label }, d.at),
    }
}

fn why(s: &str) -> String {
    if s.is_empty() { String::new() } else { tr!("：{s}") }
}

/// What there is to know of a decision before it is relied on.
fn remarks(d: &Decision, items: &[Decision], here: &str) -> Vec<String> {
    let at = |id: &str| place(items.iter().find(|x| x.id == id), here);
    let mut out = Vec::new();
    match d.status.as_str() {
        "replaced" if d.judged == "check" => out.push(tr!("查證後已失效{}", why(&d.why))),
        "replaced" if !d.by.is_empty() => out.push(tr!("可能已被 {} 改掉{}", at(&d.by), why(&d.why))),
        "out" => out.push(if d.by.is_empty() { d.why.clone() } else { tr!("和 {} 重複：{}", at(&d.by), d.why) }),
        _ => {}
    }
    if let Some(p) = &d.pending {
        let what = match p.kind.as_str() {
            "no_yes" => tr!("待確認：找不到你答應的那句話").to_string(),
            "maybe_same" => tr!("待確認：可能和 {} 是同一條", at(&p.other)),
            "replacer_gone" => tr!("待確認：取代它的那條已移出或還不確定").into(),
            _ => tr!("待確認：看原文還不能確定").into(),
        };
        out.push(what + &why(&p.why));
    }
    if d.status != "replaced" {
        out.extend(d.partly.iter().map(|p| tr!("部分被 {} 改了，其餘仍有效{}", at(&p.by), why(&p.why))));
    }
    out.retain(|r| !r.is_empty());
    out
}

fn about(d: &Decision, here: &str, past: usize) -> String {
    let mut all = Vec::new();
    if d.chat != here && !d.chat_label.is_empty() {
        all.push(d.chat_label.clone());
    }
    if !d.recap_title.is_empty() {
        all.push(d.recap_title.clone());
    }
    all.push(format!("#{}", d.at));
    let mut say = |on: bool, s: String| if on { all.push(s) };
    say(d.gone, tr!("原文已不在").into());
    say(!d.history.is_empty(), tr!("換過 {} 次說法", d.history.len()));
    say(past > 0, tr!("改過 {past} 次"));
    say(d.judged == "human", tr!("你確認的").into());
    say(d.important, tr!("重要").into());
    say(d.rewritten, tr!("已改寫").into());
    say(d.added, tr!("由查證新增").into());
    if let Some(s) = &d.stats {
        say(s.found + s.opened + s.used + s.doubts > 0, tr!("查 {} · 引用 {} · 質疑 {} · 錯 {}", s.found + s.opened, s.used, s.doubts, s.wrong));
    }
    all.join(" · ")
}

fn state_of(w: &Wiki) -> String {
    match w {
        w if !w.sorted => tr!("還沒整理").into(),
        w if w.stale => tr!("需要更新").into(),
        w => tr!("這個 chat 整理到 #{}", w.upto.unwrap_or(0)),
    }
}

fn chats(w: &Wiki) -> usize {
    w.items.iter().map(|d| d.chat.as_str()).collect::<HashSet<_>>().len()
}

fn progress(ui: &mut Ui<'_>, l: Look, run: &Run) {
    ui.request_repaint_after(Duration::from_secs(1));
    let who = if run.model.is_empty() { "LLM" } else { &run.model };
    let part = run.part.map(|p| p.min(0.97));
    meter(ui, l, part.unwrap_or(0.03) as f32);
    let what = part.map_or(tr!("{who} 正在讀取決策…"), |p| tr!("{who} 正在判斷 · 約 {:.0}%", p * 100.0));
    ui.text(format_args!("{what} · {}", elapsed(run.since))).text_size(12).text_color(l.dim);
}

impl Window {
    pub fn wiki_of(&mut self, project: &str, chat: &str) -> Option<Rc<Wiki>> {
        let acts = &mut self.acts;
        self.model.books.wikis.want(&format!("{project}/{chat}"), || acts.push(Act::Quiet(json!({ "t": "decisions", "project": project, "chat": chat }))))
    }

    pub fn open_wiki(&mut self, ui: &mut Ui<'_>, project: &str, chat: &str, far: bool, chapter: Option<&str>) {
        let pick = chapter.map_or(Pick::First, |c| Pick::Chapter(c.into()));
        self.wiki.view = Some(View { project: project.into(), chat: chat.into(), far, pick, query: String::new(), open: HashSet::new(), only_here: false, stay: HashSet::new() });
        ui.open_dialog("wiki");
        ui.request_repaint();
    }

    fn sort_wiki(&mut self, project: &str, chat: &str) {
        if self.away.is_none() {
            let m = self.model.books.sort(project, chat);
            self.acts.push(Act::Send(m));
        }
    }

    /// Materials' Wiki: the project's, on a card that opens it.
    pub fn wiki_pane(&mut self, ui: &mut Ui<'_>, panel: &str) {
        let l = look(ui);
        let project = self.project_of(panel).map(|p| p.id.clone()).unwrap_or_default();
        let Some(w) = self.wiki_of(&project, panel) else { return none(ui, l, tr!("載入中…")) };
        if w.items.is_empty() {
            return none(ui, l, tr!("還沒有 Wiki：封存並總結後就會從 recap 整理出來"));
        }
        let all = chapters(&w, |_| true);
        let run = self.model.books.runs.get(&project).cloned();
        let open = self.wiki.open;
        ui.column().w_fill().px(12).py(10).gap(6).rounded(10).border(1, l.line).bg(l.raised).children(|ui| {
            let over = quote::over(ui);
            let (_, head) = ui.row().w_fill().gap(6).items_center().children_with_response(|ui| {
                quote::grip(ui, over, -12.0);
                ui.icon(if open { icons::DROPDOWN } else { icons::EXPAND }).size(12).text_color(l.dim);
                ui.icon(icons::PIN).size(13).text_color(l.dim);
                ui.text("Wiki").text_size(13.5).font_semibold();
                ui.spacer();
                quote::button(ui, &mut self.acts, panel, quote::of("wiki", panel, "Wiki"));
                if tool_if(ui, icons::RELOAD.at(14.0), tr!("對照原始訊息整理 Wiki：移出一次性或沒同意過的、標出被取代的。檢查過且沒變的不會重查，全部可以復原。"), false, run.is_none()).clicked() {
                    self.sort_wiki(&project, panel);
                }
                let mine = self.recaps_of(panel).map_or(0, |r| r.iter().filter(|r| r.chat == panel).count());
                let can = !self.model.books.batches.contains_key(panel) && self.model.books.making.get(panel).is_none_or(|m| !m.error.is_empty());
                let more = tool(ui, icons::MORE.at(14.0), tr!("更多"), false);
                ui.dropdown_menu(&more).align(cpui::Align::End).children(|ui| {
                    if ui.menu_item(tr!("全部重新總結")).icon(icons::RELOAD).disabled(!can || mine == 0).clicked() {
                        self.acts.push(Act::Sure {
                            title: tr!("要重新總結這個聊天的全部 {mine} 份 recap 嗎？"),
                            text: tr!("每份會直接重寫並存檔（每份約幾萬 token），全部完成後 Wiki 整理一次。").into(),
                            yes: tr!("重新總結").into(),
                            then: json!({ "t": "recap_summarize_all", "panel": panel }),
                        });
                    }
                });
                if tool(ui, icons::NEXT.at(14.0), tr!("打開 Wiki"), false).clicked() {
                    self.open_wiki(ui, &project, panel, false, None);
                }
            });
            quote::set_over(ui, over, &head);
            quote::drag(ui, &head, panel, &quote::of("wiki", panel, "Wiki"), "Wiki");
            if head.clicked() {
                self.wiki.open = !open;
            }
            ui.column().w_fill().pl(18).gap(6).children(|ui| {
                let (n, maybe) = (all.iter().map(|c| c.1.len()).sum::<usize>(), w.items.iter().filter(|d| d.status == "replaced").count());
                let mut words = tr!("決定 {n} 條，分成 {} 章", all.iter().filter(|c| !c.0.is_empty()).count());
                if maybe > 0 {
                    words.push_str(&tr!(" · 其中 {maybe} 條可能已被後來改掉"));
                }
                if chats(&w) > 1 {
                    words.push_str(&tr!(" · 整個專案 · {} 個 chat", chats(&w)));
                }
                if run.is_none() {
                    words.push_str(&format!(" · {}", state_of(&w)));
                }
                ui.text(words).text_size(13).line_height(20).w_fill();
                if !w.terms.is_empty() {
                    ui.row().w_fill().gap(4).overflow_hidden().children(|ui| {
                        for (i, t) in w.terms.iter().take(6).enumerate() {
                            ui.key(i, |ui| {
                                tag(ui, &t.name, l.dim, l.line);
                            });
                        }
                    });
                }
                if open {
                    for (i, (c, items)) in all.iter().enumerate() {
                        ui.key(("chapter", i), |ui| {
                            let over = quote::over(ui);
                            let (_, r) = ui.row().w_fill().px(6).py(4).gap(8).rounded(6).hover(|s| s.bg(l.lit(0.6))).children_with_response(|ui| {
                                quote::grip(ui, over && !c.is_empty(), -5.0);
                                ui.text(i + 1).mono().text_size(11.5).text_color(l.dim);
                                ui.text(chapter_name(c)).text_size(12.5).w_fill();
                                ui.text(items.len()).mono().text_size(11).text_color(l.dim);
                            });
                            // Those of no chapter can't be named to an agent.
                            quote::set_over(ui, over, &r);
                            if !c.is_empty() {
                                quote::drag(ui, &r, panel, &quote::part("wiki", panel, c, c), c);
                            }
                            if r.clicked() {
                                self.open_wiki(ui, &project, panel, false, Some(c));
                            }
                        });
                    }
                }
                if let Some(k) = w.week.as_ref().filter(|k| k.found + k.opened + k.used + k.doubts > 0) {
                    ui.text(tr!("近 7 天：被查 {} 次、被引用 {} 次、被質疑 {} 次、修正 {} 條", k.found + k.opened, k.used, k.doubts, k.fixed)).text_size(11.5).text_color(l.dim).w_fill();
                }
                if let Some(p) = w.proposal.as_ref().filter(|_| run.is_none()) {
                    if ui.button(tr!("建議移出 {} 條，等你確認", p.moves.len())).outline().small().clicked() {
                        self.open_wiki(ui, &project, panel, false, None);
                    }
                }
                if let Some((done, total)) = self.model.books.batches.get(panel) {
                    ui.text(tr!("重新總結中 {}/{total}…", done + 1)).text_size(11.5).text_color(l.dim);
                }
                self.run_of(ui, l, &project, &w);
            });
        });
    }

    /// How its sorting out goes, or how the last one went.
    fn run_of(&mut self, ui: &mut Ui<'_>, l: Look, project: &str, w: &Wiki) {
        if let Some(run) = self.model.books.runs.get(project) {
            progress(ui, l, run);
        } else if let Some(e) = self.model.books.failed.get(project) {
            ui.text(tr!("整理失敗：{e}")).text_size(12).text_color(l.err).w_fill();
        } else if let Some(last) = w.log.last() {
            ui.text(last_run(last)).text_size(11.5).text_color(l.dim).w_fill();
        }
    }

    /// For Knowledge's drawer: the chapters, and the way into the Wiki.
    pub fn wiki_summary(&mut self, ui: &mut Ui<'_>, l: Look, project: &str, chat: &str) {
        let Some(w) = self.wiki_of(project, chat) else { return none(ui, l, tr!("載入中…")) };
        let all = chapters(&w, |_| true);
        ui.text(tr!("決定 {} 條，分成 {} 章 · {}", all.iter().map(|c| c.1.len()).sum::<usize>(), all.iter().filter(|c| !c.0.is_empty()).count(), state_of(&w))).text_size(13.5).w_fill();
        self.run_of(ui, l, project, &w);
        for (i, (c, items)) in all.iter().enumerate() {
            ui.key(("chapter", i), |ui| {
                let (_, r) = ui.row().w_fill().px(8).py(5).gap(8).rounded(6).hover(|s| s.bg(l.lit(0.5))).children_with_response(|ui| {
                    ui.text(i + 1).mono().text_size(11.5).text_color(l.dim);
                    ui.text(chapter_name(c)).text_size(13).w_fill();
                    ui.text(tr!("{} 條", items.len())).text_size(12).text_color(l.dim);
                });
                if r.clicked() {
                    self.open_wiki(ui, project, chat, true, Some(c));
                }
            });
        }
        ui.row().gap(8).pt(6).children(|ui| {
            if ui.button(tr!("打開 Wiki")).icon(icons::WIKI).outline().small().clicked() {
                self.open_wiki(ui, project, chat, true, None);
            }
            let busy = self.model.books.runs.contains_key(project);
            if ui.button(tr!("整理 Wiki")).icon(icons::RELOAD).outline().small().disabled(busy).clicked() {
                self.sort_wiki(project, chat);
            }
        });
    }

    pub fn wiki_reader(&mut self, ui: &mut Ui<'_>) {
        let Some(mut v) = self.wiki.view.take() else { return };
        let l = look(ui);
        let w = self.wiki_of(&v.project, &v.chat);
        ui.dialog("wiki").pane(1100.0, 760.0).children(|ui| {
            let Some(w) = w else { return none(ui, l, tr!("載入中…")) };
            // Said outright: a table wider than there is room for would widen it.
                let side = ui.available_width() - 331.0;
                ui.row().fill().items_stretch().children(|ui| {
                ui.scroll().w(330).h_fill().px(18).py(20).gap(6).children(|ui| self.wiki_index(ui, l, &mut v, &w));
                ui.column().w(1).h_fill().bg(l.line).children(|_| {});
                ui.column().w(side).h_fill().overflow_hidden().children(|ui| self.wiki_side(ui, l, &mut v, &w));
            });
        });
        if ui.is_dialog_open("wiki") && self.wiki.view.is_none() {
            self.wiki.view = Some(v);
        }
    }

    fn wiki_index(&mut self, ui: &mut Ui<'_>, l: Look, v: &mut View, w: &Wiki) {
        ui.row().gap(8).items_center().children(|ui| {
            ui.icon(icons::WIKI).size(16).text_color(l.dim);
            ui.text("Wiki").text_size(16).font_bold();
        });
        let upto = w.upto.unwrap_or(0);
        let state = match w {
            w if !w.sorted => tr!("還沒整理：在整理之前，全部當作有效。").to_string(),
            w if w.stale => tr!("這個 chat 整理到 #{upto}；之後有 recap 變動，需要更新。"),
            _ => tr!("這個 chat 整理到 #{upto}"),
        };
        ui.text(state).text_size(11.5).text_color(l.dim).w_fill();
        self.run_of(ui, l, &v.project, w);
        let busy = self.model.books.runs.contains_key(&v.project);
        if ui.button(tr!("整理 Wiki")).icon(icons::RELOAD).outline().small().disabled(busy).clicked() {
            self.sort_wiki(&v.project, &v.chat);
        }
        if let Some(t) = w.log.iter().rev().find(|x| x.kind == "tidy" && !x.batch.is_empty()).filter(|_| !busy) {
            if t.undone {
                let left = self.model.books.undone.get(&v.project).filter(|n| **n > 0).map_or(String::new(), |n| tr!(" · {n} 條之後又改過，保留現在的樣子"));
                ui.text(tr!("上次的整理已復原{left}")).text_size(11.5).text_color(l.dim).w_fill();
            } else {
                ui.text(tr!("{} 整理：移出 {} 條、標出被取代 {} 條、待確認 {} 條", when(t.time), t.out, t.replaced, t.unsure)).text_size(11.5).text_color(l.dim).w_fill();
                if ui.button(tr!("整批復原")).ghost().small().clicked() {
                    self.acts.push(Act::Sure {
                        title: tr!("整批復原這次整理？").into(),
                        text: tr!("把這次整理改過的決策全部復原。之後又改過的會保留現在的樣子。").into(),
                        yes: tr!("復原").into(),
                        then: json!({ "t": "decisions_undo", "project": v.project, "chat": v.chat, "batch": t.batch }),
                    });
                }
            }
        }
        if !busy && w.unread >= 20 {
            ui.text(tr!("有 {} 條還沒對照過原文，可以按「整理 Wiki」", w.unread)).text_size(11.5).text_color(l.dim).w_fill();
        }
        if !w.trouble.is_empty() {
            ui.text(tr!("Wiki 檔案有問題，先不寫入：{}", w.trouble)).text_size(12).text_color(l.err).w_fill();
        }
        if w.items.iter().any(|d| d.chat != v.chat) {
            ui.checkbox(&mut v.only_here, tr!("只看這個 chat（整個專案 {} 個）", chats(w)));
        }
        ui.text_input(&mut v.query).placeholder(tr!("搜尋決策")).small().w_fill();
        let (only, here, searching) = (v.only_here, v.chat.clone(), !v.query.trim().is_empty());
        let seen = |d: &Decision| !only || d.chat == here;
        let all = chapters(w, seen);
        section(ui, l, tr!("章節"), all.len());
        let now = self.picked(v, w);
        let mut go = None;
        let mut line = |ui: &mut Ui<'_>, no: String, name: &str, n: usize, pick: Pick| {
            ui.key((&no, name), |ui| {
                let on = now == pick && !searching;
                let (_, r) = ui.row().w_fill().px(8).py(6).gap(8).items_start().rounded(8).when(on, |r| r.bg(l.sel)).hover(|s| s.bg(l.lit(if on { 1.0 } else { 0.5 }))).children_with_response(|ui| {
                    ui.row().w(18).pt(2).justify_end().children(|ui| drop(ui.text(&no).mono().text_size(11.5).text_color(l.dim)));
                    ui.text(name).text_size(13).font_medium().w_fill();
                    ui.text(tr!("{n} 條")).text_size(11.5).text_color(l.dim);
                });
                if r.clicked() {
                    go = Some(pick);
                }
            });
        };
        if let Some(p) = &w.proposal {
            line(ui, "?".into(), tr!("建議移出，等你確認"), p.moves.len(), Pick::First);
        }
        for (i, (c, items)) in all.iter().enumerate() {
            line(ui, (i + 1).to_string(), chapter_name(c), items.len(), Pick::Chapter(c.to_string()));
        }
        let count = |f: &dyn Fn(&Decision) -> bool| w.items.iter().filter(|d| seen(d) && f(d)).count();
        let (out, denied) = (count(&|d| d.status == "out"), count(&|d| d.status == "not_decision" && d.judged == "human"));
        if out > 0 {
            line(ui, "·".into(), tr!("已移出"), out, Pick::Out);
        }
        if denied > 0 {
            line(ui, "·".into(), tr!("不是決策（你設定的）"), denied, Pick::Denied);
        }
        if !w.terms.is_empty() {
            section(ui, l, tr!("名詞"), w.terms.len());
            ui.flow().w_fill().gap(5).children(|ui| {
                for (i, t) in w.terms.iter().enumerate() {
                    ui.key(("term", i), |ui| {
                        let on = v.pick == Pick::Term(t.name.clone());
                        let (_, r) = ui.row().px(8).py(2).gap(5).rounded(6).border(1, if on { l.accent } else { l.line }).bg(l.raised).hover(|s| s.border(1, l.line_strong)).children_with_response(|ui| {
                            ui.text(&t.name).text_size(12);
                            ui.text(t.sources.len()).text_size(12).text_color(l.dim);
                        });
                        if r.clicked() {
                            go = Some(Pick::Term(t.name.clone()));
                        }
                    });
                }
            });
        }
        if let Some(p) = go {
            v.pick = p;
            v.query.clear();
        }
    }

    /// What is looked at when nothing was picked.
    fn picked(&self, v: &View, w: &Wiki) -> Pick {
        match &v.pick {
            Pick::First if w.proposal.is_none() => chapters(w, |d| !v.only_here || d.chat == v.chat).first().map_or(Pick::First, |c| Pick::Chapter(c.0.into())),
            p => p.clone(),
        }
    }

    fn wiki_side(&mut self, ui: &mut Ui<'_>, l: Look, v: &mut View, w: &Wiki) {
        let seen = |d: &&Decision| !v.only_here || d.chat == v.chat;
        let q = v.query.trim().to_string();
        let pick = self.picked(v, w);
        let mut shown: Vec<&Decision> = match &pick {
            _ if !q.is_empty() => {
                let all: Vec<&Decision> = w.items.iter().filter(|d| d.listed() && seen(d)).collect();
                let at: Vec<&Decision> = all.iter().copied().filter(|d| d.at.to_string() == q.trim_start_matches('#')).collect();
                if at.is_empty() { ranked(&all, &q, &w.terms) } else { at }
            }
            Pick::Chapter(c) => chapters(w, |d| seen(&d)).into_iter().find(|x| x.0 == c).map(|x| x.1).unwrap_or_default(),
            Pick::Out => w.items.iter().filter(|d| d.status == "out" && seen(d)).collect(),
            Pick::Denied => w.items.iter().filter(|d| d.status == "not_decision" && d.judged == "human" && seen(d)).collect(),
            _ => vec![],
        };
        let title = match &pick {
            _ if !q.is_empty() => tr!("找到 {} 條", shown.len()),
            Pick::First => tr!("建議移出，等你確認").into(),
            Pick::Chapter(c) => chapter_name(c).into(),
            Pick::Term(t) => t.clone(),
            Pick::Out => tr!("已移出").into(),
            Pick::Denied => tr!("不是決策（你設定的）").into(),
        };
        ui.row().w_fill().h(48).pl(18).pr(12).gap(8).items_center().children(|ui| {
            ui.text(title).text_size(13).font_semibold().truncate();
            ui.spacer();
            if tool(ui, icons::CLOSE, tr!("關閉 Wiki"), false).clicked() {
                ui.close_dialog("wiki");
            }
        });
        ui.column().w_fill().h(1).bg(l.line).children(|_| {});
        let mut go: Option<(u64, u64)> = None;
        if q.is_empty() {
            match &pick {
                Pick::First => {
                    if let Some(p) = &w.proposal {
                        ui.scroll().fill().px(18).py(14).gap(10).children(|ui| self.proposed(ui, l, v, w, p, &mut go));
                    } else {
                        none(ui, l, tr!("這裡沒有"));
                    }
                    shown.clear();
                }
                Pick::Term(name) => {
                    if let Some(t) = w.terms.iter().find(|t| t.name == *name) {
                        ui.scroll().fill().px(18).py(14).gap(8).children(|ui| {
                            if !t.aliases.is_empty() {
                                ui.text(tr!("也叫：{}", t.aliases.join(tr!("、")))).text_size(13).text_color(l.dim).w_fill();
                            }
                            ui.text(&t.desc).text_size(13.5).line_height(21).w_fill();
                            ui.text(tr!("出現在 {} 份 recap：", t.recaps.len())).text_size(13).text_color(l.dim);
                            ui.flow().w_fill().gap(6).children(|ui| {
                                for (i, s) in t.sources.iter().enumerate() {
                                    ui.key(i, |ui| {
                                        if at(ui, l, &format!("#{}", s.at), true) {
                                            go = Some((s.recap, s.at));
                                        }
                                    });
                                }
                            });
                        });
                    }
                    shown.clear();
                }
                _ if shown.is_empty() => none(ui, l, tr!("這裡沒有")),
                _ => {}
            }
        } else if shown.is_empty() {
            none(ui, l, tr!("這裡沒有"));
        }
        if !shown.is_empty() {
            ui.key((&title_key(&pick), &q), |ui| {
                ui.list(shown.len()).fill().estimated_row_height(70).row_key(|i| shown[i].id.as_str()).show(|ui, i| {
                    ui.column().w_fill().px(18).children(|ui| self.decision(ui, l, v, w, shown[i], &mut go));
                });
            });
        }
        if let Some((recap, at)) = go {
            let of = if v.far { Of::Project(v.project.clone()) } else { Of::Chat(v.chat.clone()) };
            self.read_recap(ui, of, recap, Some(at));
        }
    }

    fn decision(&mut self, ui: &mut Ui<'_>, l: Look, v: &mut View, w: &Wiki, d: &Decision, go: &mut Option<(u64, u64)>) {
        let past = past(&w.items, &d.id);
        let (more, open) = (past.len() + d.history.len() > 0, v.open.contains(&d.id));
        let set = |status: Option<&str>| Act::Send(json!({ "t": "decisions_set", "project": v.project, "chat": v.chat, "id": d.id, "status": status, "by": null }));
        let ink = if d.status == "replaced" { l.dim } else { ui.theme().foreground };
        ui.row().w_fill().py(9).gap(8).items_start().children(|ui| {
            let c = ui.column().w_fill().px(8).py(2).ml(-8).gap(3).rounded(6);
            let c = if more { c.hover(|s| s.bg(l.lit(0.5))) } else { c };
            let (_, r) = c.children_with_response(|ui| {
                ui.text(&d.text).text_size(13.5).line_height(21).text_color(ink).w_fill();
                for (i, t) in remarks(d, &w.items, &v.chat).iter().enumerate() {
                    ui.key(("remark", i), |ui| drop(ui.text(t).text_size(12).line_height(18).text_color(l.warn).w_fill()));
                }
                ui.text(about(d, &v.chat, past.len())).text_size(11.5).text_color(l.dim).w_fill();
            });
            if more && r.clicked() && !v.open.remove(&d.id) {
                v.open.insert(d.id.clone());
            }
            if d.status == "out" && ui.button(tr!("復原")).outline().small().clicked() {
                self.acts.push(set(Some("in_force")));
            }
            if d.pending.is_some() && ui.button(tr!("確認有效")).outline().small().clicked() {
                self.acts.push(set(Some("in_force")));
            }
            if at(ui, l, &place(Some(d), &v.chat), !d.gone) {
                *go = Some((d.recap, d.at));
            }
            let menu = tool(ui, icons::MORE.at(14.0), tr!("設定狀態"), false);
            ui.dropdown_menu(&menu).align(cpui::Align::End).children(|ui| {
                if ui.menu_item(tr!("有效")).clicked() {
                    self.acts.push(set(Some("in_force")));
                }
                if ui.menu_item(tr!("不是決策")).clicked() {
                    self.acts.push(set(Some("not_decision")));
                }
                if d.judged == "human" && ui.menu_item(tr!("交給 LLM 判斷")).clicked() {
                    self.acts.push(set(None));
                }
            });
        });
        if !d.offer.is_empty() {
            ui.column().w_fill().px(10).py(8).mb(8).gap(6).rounded(8).bg(l.lit(0.4)).children(|ui| {
                ui.text(tr!("recap 重寫後的說法：{}", d.offer)).text_size(12.5).line_height(19).w_fill();
                ui.row().gap(6).children(|ui| {
                    for (name, take) in [(tr!("採用"), true), (tr!("保留原本"), false)] {
                        if ui.key(name, |ui| ui.button(name).outline().small().clicked()) {
                            self.acts.push(Act::Send(json!({ "t": "decisions_offer", "project": v.project, "chat": v.chat, "id": d.id, "take": take })));
                        }
                    }
                });
            });
        }
        if open {
            ui.row().w_fill().pb(10).gap(12).items_stretch().children(|ui| {
                ui.column().w(2).rounded_full().bg(l.line_strong).children(|_| {});
                ui.column().w_fill().gap(10).children(|ui| {
                    let step = |ui: &mut Ui<'_>, head: String, text: &str, why: &str| {
                        ui.column().w_fill().gap(2).children(|ui| {
                            ui.text(head).text_size(11.5).text_color(l.dim).w_fill();
                            ui.text(text).text_size(13).line_height(20).w_fill();
                            if !why.is_empty() {
                                ui.text(format_args!("→ {why}")).text_size(12).text_color(l.dim).w_fill();
                            }
                        });
                    };
                    for p in &past {
                        ui.key(&p.id, |ui| step(ui, format!("{} · {}", p.recap_title, place(Some(p), &v.chat)), &p.text, &p.why));
                    }
                    for (i, h) in d.history.iter().enumerate() {
                        ui.key(("was", i), |ui| step(ui, tr!("{} 以前的說法 · #{}", when(h.until), h.at), &h.text, ""));
                    }
                    step(ui, tr!("{} · {} · 現在", d.recap_title, place(Some(d), &v.chat)), &d.text, "");
                });
            });
        }
        ui.column().w_fill().h(1).bg(l.line).children(|_| {});
    }

    /// What a sorting out would move out, for the human to go through: those ticked go.
    fn proposed(&mut self, ui: &mut Ui<'_>, l: Look, v: &mut View, w: &Wiki, p: &crate::books::Proposal, go: &mut Option<(u64, u64)>) {
        let moves: Vec<(&Decision, &str)> = p.moves.iter().filter_map(|m| Some((w.items.iter().find(|d| d.id == m.id)?, m.why.as_str()))).collect();
        ui.text(tr!("這次整理想移出 {} 條，超過有效決策的一成，所以先給你看。打勾的會移出。", moves.len())).text_size(13).w_fill();
        for (d, why) in &moves {
            ui.key(&d.id, |ui| {
                ui.row().w_fill().gap(8).items_start().children(|ui| {
                    let mut on = !v.stay.contains(&d.id);
                    if ui.checkbox(&mut on, "").aria_label(&d.text).changed() && !v.stay.remove(&d.id) {
                        v.stay.insert(d.id.clone());
                    }
                    ui.column().w_fill().gap(2).children(|ui| {
                        ui.text(&d.text).text_size(13.5).line_height(21).w_fill();
                        ui.text(why).text_size(12).text_color(l.warn).w_fill();
                    });
                    if at(ui, l, &place(Some(d), &v.chat), !d.gone) {
                        *go = Some((d.recap, d.at));
                    }
                });
            });
        }
        let ids: Vec<&str> = moves.iter().map(|m| m.0.id.as_str()).filter(|id| !v.stay.contains(*id)).collect();
        ui.row().w_fill().pt(6).gap(8).items_center().children(|ui| {
            let answer = |ids: &[&str]| Act::Send(json!({ "t": "decisions_proposal", "project": v.project, "chat": v.chat, "ids": ids }));
            if ui.button(tr!("移出打勾的 {} 條", ids.len())).primary().small().disabled(ids.is_empty()).clicked() {
                self.acts.push(answer(&ids));
            }
            if ui.button(tr!("都不移出")).outline().small().clicked() {
                self.acts.push(answer(&[]));
            }
            ui.text(tr!("沒打勾的會記成你確認有效。移出的隨時可以復原。")).text_size(12).text_color(l.dim);
        });
    }
}

/// What a list is kept by, so that each has its own place.
fn title_key(p: &Pick) -> (u8, String) {
    match p {
        Pick::First => (0, String::new()),
        Pick::Chapter(c) => (1, c.clone()),
        Pick::Term(t) => (2, t.clone()),
        Pick::Denied => (3, String::new()),
        Pick::Out => (4, String::new()),
    }
}

/// The number of a message, to open it by.
fn at(ui: &mut Ui<'_>, l: Look, name: &str, can: bool) -> bool {
    let (_, r) = ui.row().px(6).py(2).rounded(6).when(can, |r| r.hover(|s| s.bg(l.lit(0.8)))).children_with_response(|ui| drop(ui.text(name).mono().text_size(11.5).text_color(l.dim)));
    can && r.clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(id: &str, status: &str, by: &str, text: &str, chapter: &str) -> Decision {
        Decision { id: id.into(), status: status.into(), by: by.into(), text: text.into(), chapter: chapter.into(), ..Decision::default() }
    }

    #[test]
    fn decisions_stand_by_chapter_and_those_moved_out_do_not() {
        let w = Wiki { chapters: vec!["甲".into(), "空".into()], items: vec![d("1", "in_force", "", "a", "甲"), d("2", "out", "", "b", "甲"), d("3", "", "", "c", "沒有的"), d("4", "replaced", "1", "d", "甲")], ..Wiki::default() };
        let all: Vec<(&str, usize)> = chapters(&w, |_| true).iter().map(|c| (c.0, c.1.len())).collect();
        assert_eq!(all, [("甲", 2), ("", 1)]);
    }

    #[test]
    fn how_a_decision_came_to_be_goes_all_the_way_back_and_ends() {
        let items = [d("1", "replaced", "2", "a", ""), d("2", "replaced", "3", "b", ""), d("3", "in_force", "", "c", ""), d("4", "replaced", "5", "x", ""), d("5", "replaced", "4", "y", "")];
        assert_eq!(past(&items, "3").iter().map(|d| d.id.as_str()).collect::<Vec<_>>(), ["1", "2"]);
        assert_eq!(past(&items, "5").len(), 2, "two that replace each other");
    }

    #[test]
    fn a_search_knows_the_other_names_of_a_term() {
        let items = [d("1", "", "", "改用 push 通知", ""), d("2", "", "", "推送 要先問", ""), d("3", "", "", "別的", "")];
        let terms = [WikiTerm { name: "推送".into(), aliases: vec!["Push".into()], ..WikiTerm::default() }];
        let all: Vec<&Decision> = items.iter().collect();
        assert_eq!(ranked(&all, "推送 要先問", &terms).iter().map(|d| d.id.as_str()).collect::<Vec<_>>(), ["2", "1"]);
    }
}
