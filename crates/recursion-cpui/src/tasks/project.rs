//! The page of a project on the Tasks page: what it is on, what waits for the human, what was done
//! and made; or, the other way to look at it, when its agents were on what (times.rs).

use super::matters::{At, Gave};
use super::projects::{bar, days, edge, faces, square};
use super::{Report, State};
use crate::icons;
use crate::look::{clock, day, today, zone, Icon, Look};
use crate::chat::decide;
use crate::model::{Kind, Project};
use crate::view::{Act, Window};
use cpui::{Color, Container, Key, Sizing, Ui};

/// The most the page is wide, and narrower than what its parts stand under each other.
pub(super) const MOST: f32 = 1060.0;
const WIDE: f32 = 760.0;
/// How many of what was done are listed before the rest is asked for; documents; what stands still.
const DONE: usize = 4;
const DOCS: usize = 3;
const STILL: usize = 6;
/// What stands still longer than this is no longer told.
const PAST: u64 = 14 * 86_400_000;
const WEEK: i64 = 7;

#[derive(Debug, Clone, Default)]
pub struct Page {
    pub(super) id: String,
    /// The time chart, not the cards.
    pub(super) times: bool,
    /// The chat of the chart, and its matter whose details are at the right.
    pub(super) chat: Option<String>,
    pub(super) sel: Option<String>,
    /// All that was done today.
    all: bool,
    pub(super) chart: super::times::Chart,
}

impl Page {
    pub(super) fn new(id: String, chat: Option<String>) -> Page {
        Page { id, chat, ..Default::default() }
    }
}

/// When, in few words: the time today, else the day too.
pub(super) fn when(at: u64) -> String {
    match today() - day(at).0 {
        0 => clock(at),
        1 => tr!("昨天 {}", clock(at)),
        _ => {
            let (_, _, m, d) = day(at);
            format!("{m}/{d} {}", clock(at))
        }
    }
}

/// A box with its name, and a word at its end.
fn card<'u, 'a>(ui: &'u mut Ui<'a>, line: Color) -> Container<'u, 'a> {
    ui.column().w_fill().h_fill().px(18).pt(15).pb(16).rounded(12).border(1, line)
}

fn head(ui: &mut Ui<'_>, l: Look, name: &str, ink: Color, end: &str) {
    ui.row().w_fill().pb(10).gap(8).items_center().children(|ui| {
        ui.text(name).text_size(13).line_height(20).font_semibold().text_color(ink).truncate().w_fill();
        if !end.is_empty() {
            ui.text(end).tabular_nums(true).text_size(12.5).text_color(l.dim);
        }
    });
}

fn badge(ui: &mut Ui<'_>, icon: Icon, ink: Color) {
    let bg = ui.theme().foreground.alpha(0.07);
    ui.row().size(30, 30).rounded(9).bg(bg).center().children(|ui| drop(ui.icon(icon).size(14).text_color(ink)));
}

/// Words as a button: what they are of is open with them.
fn words(ui: &mut Ui<'_>, l: Look, text: &str) -> bool {
    let (_, r) = ui.row().py(2).px(4).ml(-4).rounded(6).hover(|s| s.bg(l.lit(0.6))).children_with_response(|ui| drop(ui.text(text).text_size(13).text_color(l.dim).truncate()));
    r.clicked()
}

/// What one pressed opens: a matter in the chart.
type To = Option<(String, String)>;

fn team(ui: &mut Ui<'_>, a: &At<'_>) {
    let marks: Vec<(&str, bool)> = a.m.from.iter().map(|f| (a.kind(f), false)).collect();
    let r = faces(ui, 18, &marks);
    if r.hovered() {
        ui.tooltip(&r, a.m.from.iter().map(|f| format!("@{}", a.alias(f))).collect::<Vec<_>>().join("\n"));
    }
}

/// What agents are on now.
fn doing(ui: &mut Ui<'_>, l: Look, all: &[&At<'_>], wide: bool, to: &mut To) {
    let fg = ui.theme().foreground;
    let each = |ui: &mut Ui<'_>, a: &At<'_>, to: &mut To| {
        let (_, r) = ui.column().w_fill().h_fill().p(14).gap(3).rounded(10).border(1, l.line).hover(|s| s.bg(fg.alpha(0.04))).children_with_response(|ui| {
            badge(ui, icons::PLAY, fg);
            ui.row().h(6).children(|_| {});
            ui.text(&a.m.topic).text_size(14.5).line_height(22).font_semibold().truncate().w_fill();
            ui.text(if a.m.now.is_empty() { a.now() } else { tr!("現在：{}", a.m.now) }).text_size(13).line_height(20).text_color(l.dim).line_clamp(2).w_fill();
            ui.column().w_fill().h(Sizing::FILL).children(|_| {});
            ui.row().w_fill().pt(8).gap(14).items_center().children(|ui| {
                if a.m.of > 0 {
                    bar(ui, a.m.steps.iter().map(|s| s.state.as_str()));
                    ui.text(format!("{}/{}", a.m.done, a.m.of)).tabular_nums(true).text_size(12).text_color(l.dim);
                } else {
                    ui.spacer();
                }
                team(ui, a);
            });
        });
        if r.clicked() {
            *to = Some(a.id());
        }
    };
    if wide && all.len() > 1 {
        ui.grid_cols(all.len().min(2) as u32).w_fill().gap(12).children(|ui| for a in all {
            ui.key(a.id(), |ui| each(ui, a, to));
        });
    } else {
        ui.column().w_fill().h(Sizing::FILL).gap(12).children(|ui| for a in all {
            ui.key(a.id(), |ui| each(ui, a, to));
        });
    }
}

/// How often the agents replied each of the last days.
fn week(ui: &mut Ui<'_>, l: Look, days: &std::collections::BTreeMap<i64, u32>) {
    let (bg, fg) = (ui.theme().background, ui.theme().foreground);
    let now = today();
    let all: Vec<(i64, u32)> = (now - WEEK + 1..=now).map(|d| (d, days.get(&d).copied().unwrap_or(0))).collect();
    let most = all.iter().map(|d| d.1).max().unwrap_or(0).max(1) as f32;
    ui.column().w_fill().h(Sizing::FILL).min_h(170).justify_end().children(|ui| ui.row().w_fill().gap(7).items_end().children(|ui| for (d, n) in all {
        let on = d == now;
        ui.key(d, |ui| ui.column().w(Sizing::FILL).items_center().gap(4).children(|ui| {
            ui.text(crate::dash::num(n.into())).tabular_nums(true).text_size(11.5).text_color(if on { fg } else { l.dim });
            ui.column().w_fill().h((n as f32 / most * 120.0).max(3.0)).rounded(4).bg(if on { fg } else { bg.mix(fg, 0.22) }).children(|_| {});
            // Its noon here.
            let (_, _, m, date) = day((((d) * 1440 + 720 - zone()) * 60_000) as u64);
            ui.text(if on { tr!("今天").to_string() } else { format!("{m}/{date}") }).text_size(11.5).text_color(l.dim);
        }));
    }));
}

impl Window {
    pub(super) fn task_project(&mut self, ui: &mut Ui<'_>, l: Look, st: &mut State, report: &Report) {
        let Some(mut page) = st.page.take() else { return };
        // Taken out while the page is drawn: what it shows is of them.
        let projects = std::mem::take(&mut self.model.projects);
        let stays = match projects.iter().find(|p| p.id == page.id) {
            Some(p) => self.page_of(ui, l, st, report, &mut page, p),
            None => false,
        };
        self.model.projects = projects;
        if stays {
            self.ask_times(&page);
            st.page = Some(page);
        } else {
            ui.request_repaint();
        }
    }

    /// False once it is left.
    fn page_of(&mut self, ui: &mut Ui<'_>, l: Look, st: &mut State, report: &Report, page: &mut Page, p: &Project) -> bool {
        st.matters.said.retain(|_, s| s.1.elapsed() < super::matters::SENT);
        let of = |panel: &str| report.chats.iter().find(|c| c.panel == panel);
        let chats: Vec<(&str, &str)> = p.chats.iter().filter(|c| c.kind == Kind::Chat).map(|c| (c.panel.as_str(), c.title.as_str())).collect();
        let mut all: Vec<At> = chats.iter().filter_map(|(panel, title)| Some((of(panel)?, *title))).flat_map(|(c, title)| {
            c.matters.iter().flatten().map(move |m| At { m, panel: &c.panel, names: &c.names, project: &p.name, chat: title })
        }).collect();
        all.sort_by_key(|a| std::cmp::Reverse(a.m.at));
        let runs: usize = chats.iter().filter_map(|c| of(c.0)).map(|c| c.runs.len()).sum();
        // Of one no longer there, nothing can be shown.
        if page.sel.as_ref().is_some_and(|k| !all.iter().any(|a| Some(a.panel) == page.chat.as_deref() && a.m.key == *k)) {
            page.sel = None;
        }
        let mut stays = true;
        // The details are left first.
        if page.sel.is_none() && ui.take_key(Key::Escape) {
            stays = false;
        }
        let beside = page.times && ui.available_width() >= super::times::BOTH;
        let over = page.times && page.sel.is_some() && !beside;
        ui.row().fill().items_stretch().children(|ui| {
            if !over {
                ui.column().w(Sizing::FILL).h_fill().children(|ui| ui.key(page.times, |ui| ui.scroll().fill().children(|ui| ui.row().w_fill().px(28).pt(22).pb(28).justify_center().children(|ui| ui.column().w_fill().max_w(MOST).children(|ui| {
                    let (_, back) = ui.row().h(26).px(6).ml(-6).gap(5).items_center().rounded(7).hover(|s| s.bg(l.lit(0.6))).children_with_response(|ui| {
                        ui.icon(icons::PREV).size(14).text_color(l.dim);
                        ui.text(tr!("專案總覽")).text_size(13).text_color(l.dim);
                    });
                    stays &= !back.clicked();
                    let room = ui.available_width();
                    ui.row().w_fill().h(38).mt(8).mb(18).gap(12).items_center().children(|ui| {
                        square(ui, 36.0, &p.name);
                        ui.text(&p.name).text_size(18).font_semibold().truncate();
                        if runs > 0 && room > 420.0 {
                            let fg = ui.theme().foreground;
                            super::times::chip(ui, tr!("進行中"), fg);
                        }
                        ui.spacer();
                        if room > 520.0 {
                            let count = tr!("{} 個聊天", chats.len());
                            ui.text(if runs > 0 { format!("{count}，{}", tr!("{runs} 位 agent 在工作")) } else { count }).tabular_nums(true).text_size(13).text_color(l.dim).truncate();
                        }
                        let mut at = page.times as usize;
                        if ui.key("way", |ui| crate::dash::segments(ui, l, &[tr!("首頁"), tr!("時間圖")], &mut at)) {
                            (page.times, page.sel) = (at == 1, None);
                        }
                    });
                    if page.times {
                        self.times_page(ui, l, st, report, page, &chats, &all);
                    } else {
                        self.project_home(ui, l, st, report, page, p, &all);
                    }
                })))));
            }
            if page.times {
                self.times_side(ui, l, st, page, &all, if beside { Some(super::times::SIDE) } else { None });
            }
        });
        stays
    }

    #[allow(clippy::too_many_arguments)]
    fn project_home(&mut self, ui: &mut Ui<'_>, l: Look, st: &mut State, report: &Report, page: &mut Page, p: &Project, all: &[At<'_>]) {
        let fg = ui.theme().foreground;
        let line = edge(l);
        let wide = ui.available_width() >= WIDE;
        let goes: Vec<&At> = all.iter().filter(|a| a.m.state == "doing").collect();
        let waits: Vec<&At> = all.iter().filter(|a| a.m.state == "you" && !st.matters.said.contains_key(&a.id())).collect();
        let done = || all.iter().filter(|a| a.m.state == "done" && a.m.proof);
        let now = today();
        let today: Vec<&At> = done().filter(|a| day(a.m.at).0 == now).collect();
        let (name, past) = if today.is_empty() { (tr!("最近完成"), done().take(DONE).collect()) } else { (tr!("今天完成"), today) };
        let since = crate::look::now().saturating_sub(PAST);
        let still: Vec<&At> = all.iter().filter(|a| matches!(a.m.state.as_str(), "left" | "cut") && a.m.at >= since).take(STILL).collect();
        let replies = days(p.chats.iter().filter_map(|c| report.chats.iter().find(|o| o.panel == c.panel)), &report.gone, &p.id, now - WEEK + 1);
        let times = self.model.tasks.times.take();
        let mut docs: Vec<(&str, &super::times::Doc)> = times.iter().flat_map(|t| &t.chats).filter(|c| p.chats.iter().any(|x| x.panel == c.panel)).flat_map(|c| c.docs.iter().map(|d| (c.panel.as_str(), d))).collect();
        docs.sort_by_key(|d| std::cmp::Reverse(d.1.at));
        docs.truncate(DOCS);
        let (mut to, mut open) = (None, None);
        // Two rows; what there is nothing of leaves its room to the others.
        let row = |ui: &mut Ui<'_>, key: &str, f: &mut dyn FnMut(&mut Ui<'_>)| {
            ui.key(key, |ui| if wide { ui.row().w_fill().gap(14).items_stretch().children(f) } else { ui.column().w_fill().gap(14).children(f) });
        };
        ui.column().w_fill().gap(14).children(|ui| {
            row(ui, "now", &mut |ui| {
                let part = |w: f32| if wide { Sizing::from(w) } else { Sizing::FILL };
                let room = ui.available_width();
                if !goes.is_empty() || waits.is_empty() {
                    ui.key("doing", |ui| ui.column().w(Sizing::FILL).children(|ui| card(ui, line).children(|ui| {
                        head(ui, l, tr!("正在做"), fg, &if goes.len() > 2 { tr!("{} 件", goes.len()) } else { String::new() });
                        if goes.is_empty() {
                            ui.text(tr!("現在沒有 agent 在工作")).text_size(13).text_color(l.dim);
                        } else {
                            doing(ui, l, &goes, wide, &mut to);
                        }
                    })));
                }
                if let Some(a) = waits.first() {
                    let w = if goes.is_empty() { Sizing::FILL } else { part((room - 28.0) / 3.0) };
                    ui.key("waits", |ui| ui.column().w(w).children(|ui| card(ui, l.warn.alpha(0.45)).children(|ui| {
                        head(ui, l, tr!("需要你"), l.warn, &if waits.len() > 1 { tr!("{} 件", waits.len()) } else { String::new() });
                        if let Some(did) = self.wait(ui, l, a, &mut to) {
                            self.answered(st, a, did);
                        }
                    })));
                }
            });
            row(ui, "past", &mut |ui| {
                if !past.is_empty() {
                    ui.key("done", |ui| ui.column().w(Sizing::FILL).children(|ui| card(ui, line).children(|ui| {
                        head(ui, l, name, fg, &tr!("{} 件", past.len()));
                        for a in past.iter().take(if page.all { usize::MAX } else { DONE }) {
                            ui.key(a.id(), |ui| {
                                let (_, r) = ui.row().w_fill().h(48).px(8).mx(-8).gap(12).items_center().rounded(9).hover(|s| s.bg(fg.alpha(0.04))).children_with_response(|ui| {
                                    badge(ui, icons::CHECK, l.dim);
                                    super::two_words(ui, l, &a.m.topic, &when(a.m.at));
                                    team(ui, a);
                                });
                                if r.clicked() {
                                    to = Some(a.id());
                                }
                            });
                        }
                        if past.len() > DONE && !page.all && words(ui, l, &tr!("再看 {} 件", past.len() - DONE)) {
                            page.all = true;
                        }
                    })));
                }
                ui.key("days", |ui| ui.column().w(Sizing::FILL).children(|ui| card(ui, line).children(|ui| {
                    head(ui, l, tr!("每天回覆數"), fg, tr!("最近七天"));
                    week(ui, l, &replies);
                })));
                if !docs.is_empty() || !still.is_empty() {
                    ui.key("docs", |ui| ui.column().w(Sizing::FILL).children(|ui| card(ui, line).children(|ui| {
                        if !docs.is_empty() {
                            head(ui, l, tr!("最近文件"), fg, "");
                            ui.grid_cols(DOCS as u32).w_fill().gap(11).children(|ui| for (panel, d) in &docs {
                                ui.key(&d.id, |ui| {
                                    let (_, r) = ui.column().w_fill().gap(7).children_with_response(|ui| {
                                        sheet(ui, l);
                                        ui.text(&d.title).text_size(12.5).line_height(18).line_clamp(2).w_fill();
                                    });
                                    if r.hovered() {
                                        ui.set_cursor(cpui::CursorIcon::Pointer);
                                        ui.tooltip(&r, format!("{}\n{}", d.title, when(d.at)));
                                    }
                                    if r.clicked() {
                                        open = Some((panel.to_string(), d.id.clone()));
                                    }
                                });
                            });
                        }
                        if !still.is_empty() {
                            if !docs.is_empty() {
                                ui.row().h(18).children(|_| {});
                            }
                            head(ui, l, tr!("擱著"), fg, "");
                            ui.column().w_fill().mt(-5).children(|ui| for a in &still {
                                ui.key(a.id(), |ui| if words(ui, l, &a.m.topic) {
                                    to = Some(a.id());
                                });
                            });
                        }
                    })));
                }
            });
        });
        if let Some((panel, id)) = open {
            // In a browser it is shown beside its chat.
            if crate::web::there() {
                self.acts.push(Act::Open(panel.clone()));
            }
            self.acts.push(Act::Doc { panel, id });
        }
        self.model.tasks.times = times;
        if let Some((panel, key)) = to {
            (page.times, page.chat, page.sel) = (true, Some(panel), Some(key));
            page.chart.aim = true;
            ui.request_repaint();
        }
    }

    /// What one waits for, to be answered where it stands.
    fn wait(&mut self, ui: &mut Ui<'_>, l: Look, a: &At<'_>, to: &mut To) -> Option<Gave> {
        let (_, r) = ui.column().w_fill().gap(3).children_with_response(|ui| {
            ui.text(&a.m.topic).text_size(14.5).line_height(22).font_semibold().line_clamp(2).w_fill();
            ui.text(a.now()).text_size(13).line_height(20).text_color(l.fg2).line_clamp(4).w_fill();
            let who = a.m.permits.first().map(|p| &p.from).or(a.m.needs.as_ref().map(|n| &n.from)).map_or("", |id| a.alias(id));
            ui.text([a.chat.to_string(), format!("@{who}"), when(a.m.at)].join(" · ")).text_size(12.5).line_height(20).text_color(l.dim).truncate().w_fill();
        });
        if r.hovered() {
            ui.set_cursor(cpui::CursorIcon::Pointer);
        }
        if r.clicked() {
            *to = Some(a.id());
        }
        ui.column().h(Sizing::FILL).min_h(12).children(|_| {});
        answers(ui, &mut self.acts, a)
    }
}

/// The answers there are to pick from; with none, its chat is where one is written.
pub(super) fn answers(ui: &mut Ui<'_>, acts: &mut Vec<Act>, a: &At<'_>) -> Option<Gave> {
    let mut out = None;
    for p in &a.m.permits {
        ui.key(&p.id, |ui| ui.column().w_fill().gap(6).children(|ui| {
            ui.text(tr!("@{} 想要使用 {}", a.alias(&p.from), p.tool)).text_size(13).font_semibold();
            // Cut off on its way here: a yes is only to what can be read whole.
            if p.detail.ends_with("\n…") {
                ui.text(&p.detail).mono().text_size(12.5).line_clamp(6).w_fill();
                if ui.button(tr!("內容太長，到聊天裡看完再回答")).outline().small().clicked() {
                    acts.push(Act::Open(a.panel.to_string()));
                }
            } else if decide(ui, acts, p) {
                out = Some(Gave::Permit);
            }
        }));
    }
    if !a.m.permits.is_empty() {
        return out;
    }
    // One who left the chat can't be told.
    let of: &[String] = a.m.needs.as_ref().filter(|n| !a.gone(&n.from)).map_or(&[], |n| &n.of);
    // The first in the words' own colour, as all of the page is.
    let mut theme = ui.theme();
    (theme.accent, theme.accent_foreground) = (theme.foreground, theme.background);
    ui.with_theme(theme, |ui| ui.flow().w_fill().gap(8).children(|ui| {
        for (i, o) in of.iter().enumerate() {
            ui.key(i, |ui| {
                let b = ui.button(o).small();
                if (if i == 0 { b.primary() } else { b.outline() }).clicked() {
                    out = Some(Gave::Say(o.clone()));
                }
            });
        }
        if of.is_empty() && ui.button(tr!("到聊天裡回答")).outline().small().clicked() {
            acts.push(Act::Open(a.panel.to_string()));
        }
    }));
    out
}

/// How long something took, to the minute.
pub(super) fn lasted(ms: u64) -> String {
    match ms / 60_000 {
        0 => tr!("不到 1 分").into(),
        m @ 1..60 => tr!("{} 分", m),
        m => tr!("{} 小時 {} 分", m / 60, m % 60),
    }
}

/// A document, small.
fn sheet(ui: &mut Ui<'_>, l: Look) {
    let fg = ui.theme().foreground;
    ui.column().w_fill().h(76).p(11).gap(6).rounded(8).border(1, edge(l)).children(|ui| for (i, (part, ink, high)) in [(0.55, 0.4, 6.0), (1.0, 0.13, 3.0), (0.78, 0.13, 3.0), (1.0, 0.13, 3.0)].into_iter().enumerate() {
        ui.key(i, |ui| ui.canvas(Sizing::FILL, high).pointer_events_none().paint(|p| {
            let w = p.size().0 * part;
            p.rounded(cpui::Rect::new(0.0, 0.0, w, high), high / 2.0, fg.alpha(ink));
        }));
    });
}
