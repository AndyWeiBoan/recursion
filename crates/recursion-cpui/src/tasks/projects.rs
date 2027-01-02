//! The Tasks page's first view: a card a project, with how much its agents replied each day of the
//! last weeks; opened, its chats instead, each with what it is on and its agents.

use super::{everyone, folds, matters::Matter, Gone, Of, Report, Run, State};
use crate::dash::num;
use crate::icons;
use crate::look::{ago, day, today, zone, Look};
use crate::model::{Kind, Project};
use crate::view::Window;
use cpui::{Color, Rect, Sizing, Ui};
use std::collections::BTreeMap;

const WEEKS: i64 = 6;
const MOST: f32 = 860.0;
/// Narrower than this a folded card says its days only by the map.
const WORDS: f32 = 620.0;
const HIGH: f32 = 70.0;
const CELL: f32 = 8.0;
const APART: f32 = 3.0;
/// A day is this long where there is room, else square.
const DAY: f32 = 22.0;
/// How many of a chat's agents are drawn before the rest is a number.
const FACES: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Stand {
    Runs,
    Waits,
    Rests,
}

/// How a chat stands, and by which of its matters: what was asked before the latest no longer waits.
fn stand(c: &Of) -> (Stand, Option<&Matter>) {
    let all = || c.matters.iter().flatten();
    if let Some(m) = all().find(|m| !m.permits.is_empty()) {
        return (Stand::Waits, Some(m));
    }
    if !c.runs.is_empty() {
        return (Stand::Runs, all().find(|m| m.state == "doing"));
    }
    let last = all().max_by_key(|m| m.at);
    (if last.is_some_and(|m| m.state == "you") { Stand::Waits } else { Stand::Rests }, last)
}

/// What a chat is on, or was last.
fn words(c: &Of, m: Option<&Matter>) -> String {
    let Some(m) = m else {
        let last = everyone(&[c]).into_iter().map(|(_, r)| r).max_by_key(|r| (!r.idle(), r.at));
        return last.map_or_else(String::new, |r| if r.idle() { r.text.clone() } else { r.what() });
    };
    match m.permits.first() {
        Some(p) => tr!("等你允許：{}", p.tool),
        None if m.now.is_empty() => m.topic.clone(),
        None => tr!("{}：{}", m.topic, m.now),
    }
}

/// A chat of a project, with what is known of it.
struct Line<'a> {
    panel: &'a str,
    title: &'a str,
    of: Option<&'a Of>,
    stand: Stand,
    matter: Option<&'a Matter>,
    at: u64,
}

/// A line around what belongs together, as in the chat's settings.
pub(super) fn edge(l: Look) -> Color {
    l.line_strong.alpha(l.line_strong.a * 0.6)
}

fn level(n: u32) -> usize {
    [0, 20, 100, 300].iter().filter(|x| n > **x).count()
}

/// From no reply to the most: green in every theme, as what it is like.
fn shades(ui: &Ui<'_>) -> [Color; 5] {
    let card = ui.theme().background;
    let (green, most) = if ui.theme().is_dark() { (Color::hex(0x6fae78), Color::hex(0x9ee6ae)) } else { (Color::hex(0x4f9a58), Color::hex(0x237342)) };
    [card.mix(ui.theme().foreground, 0.08), card.mix(green, 0.32), card.mix(green, 0.6), green, most]
}

/// Every day of the last weeks, a column a week from Monday, as GitHub draws it.
fn heat(ui: &mut Ui<'_>, long: f32, days: &BTreeMap<i64, u32>) {
    let inks = shades(ui);
    let (now, from) = (today(), first());
    let (across, step) = (long + APART, CELL + APART);
    let map = ui.canvas(WEEKS as f32 * across - APART, 7.0 * step - APART).track_pointer().paint(|p| {
        for i in 0..=now - from {
            let (x, y) = ((i / 7) as f32 * across, (i % 7) as f32 * step);
            p.rounded(Rect::new(x, y, long, CELL), 2.5, inks[level(days.get(&(from + i)).copied().unwrap_or(0))]);
        }
    });
    let Some((x, y)) = ui.pointer().filter(|_| map.hovered()) else { return };
    let i = ((x - map.rect().x) / across) as i64 * 7 + ((y - map.rect().y) / step) as i64;
    if (0..=now - from).contains(&i) {
        // Its noon here.
        let (_, _, month, date) = day((((from + i) * 1440 + 720 - zone()) * 60_000) as u64);
        let n = days.get(&(from + i)).copied().unwrap_or(0);
        ui.tooltip(&map, tr!("{month}/{date} · {} 則回覆", num(n.into())));
    }
}

/// The Monday the map begins on. 1970 began on a Thursday.
fn first() -> i64 {
    let now = today();
    now - (now + 3).rem_euclid(7) - 7 * (WEEKS - 1)
}

/// The marks of agents, one over the next; those at work with a ring.
pub(super) fn faces(ui: &mut Ui<'_>, size: u32, all: &[(&str, bool)]) -> cpui::Response {
    let (bg, fg) = (ui.theme().background, ui.theme().foreground);
    let dim = fg.alpha(0.6);
    let (_, r) = ui.row().pl(6).items_center().children_with_response(|ui| {
        for (i, (kind, works)) in all.iter().take(FACES).enumerate() {
            let edge = size as f32 + 4.0;
            ui.key(i, |ui| ui.row().size(edge, edge).ml(-6).rounded(edge / 2.0).bg(bg).center().when(*works, |r| r.border(1.5, fg)).children(|ui| crate::look::avatar(ui, kind, size)));
        }
        if all.len() > FACES {
            ui.text(format!("+{}", all.len() - FACES)).text_size(12).text_color(dim);
        }
    });
    r
}

fn team(ui: &mut Ui<'_>, c: &Of) {
    let all = everyone(&[c]);
    let marks: Vec<(&str, bool)> = all.iter().map(|(_, r)| (c.names.get(&r.from).map_or("", |n| n.kind.as_str()), !r.idle())).collect();
    let r = faces(ui, 22, &marks);
    let line = |r: &Run| {
        let n = c.names.get(&r.from).cloned().unwrap_or_default();
        let model = if n.model.is_empty() { String::new() } else { format!(" · {}", n.model) };
        format!("@{}{model}{}", n.alias, if r.idle() { String::new() } else { format!(" · {}", tr!("執行中")) })
    };
    if r.hovered() {
        ui.tooltip(&r, all.iter().map(|(_, r)| line(r)).collect::<Vec<_>>().join("\n"));
    }
}

fn initial(name: &str) -> String {
    name.trim().chars().next().map_or_else(|| "?".into(), |c| c.to_uppercase().collect())
}

/// Square, with a name's first letter.
pub(super) fn square(ui: &mut Ui<'_>, size: f32, name: &str) {
    let fg = ui.theme().foreground;
    ui.row().size(size, size).rounded(size * 0.27).bg(fg.alpha(0.09)).center().children(|ui| drop(ui.text(initial(name)).text_size(size * 0.44).font_semibold().text_color(fg)));
}

/// A list's steps, side by side: done, at it, left.
pub(super) fn bar<'a>(ui: &mut Ui<'_>, steps: impl Iterator<Item = &'a str>) -> cpui::Response {
    let (bg, fg) = (ui.theme().background, ui.theme().foreground);
    let inks: Vec<Color> = steps.map(|s| match s {
        "done" => bg.mix(fg, 0.62),
        "doing" => fg,
        _ => bg.mix(fg, 0.13),
    }).collect();
    ui.canvas(Sizing::FILL, 11).paint(|p| {
        let gap = if inks.len() > 12 { 2.0 } else { 4.0 };
        let wide = (p.size().0 + gap) / inks.len().max(1) as f32 - gap;
        for (i, ink) in inks.iter().enumerate() {
            p.rounded(Rect::new(i as f32 * (wide + gap), 7.0, wide.max(1.0), 3.0), 1.5, *ink);
        }
    })
}

fn chat(ui: &mut Ui<'_>, l: Look, c: &Line) -> bool {
    let fg = ui.theme().foreground;
    let (word, ink) = match c.stand {
        Stand::Runs => (tr!("執行中").to_string(), fg),
        Stand::Waits => (tr!("等你回答").to_string(), l.warn),
        Stand::Rests => (if c.at > 0 { ago(c.at) } else { String::new() }, l.dim),
    };
    let (_, r) = ui.row().w_fill().px(14).py(12).gap(12).items_center().rounded(10).border(1, l.line).hover(|s| s.bg(fg.alpha(0.04))).children_with_response(|ui| {
        square(ui, 32.0, c.title);
        ui.column().w_fill().gap(3).children(|ui| {
            ui.row().w_fill().gap(10).items_center().children(|ui| {
                ui.text(c.title).text_size(14).line_height(20).font_semibold().truncate();
                ui.text(word).tabular_nums(true).text_size(12).text_color(ink).truncate();
            });
            let words = c.of.map_or_else(String::new, |of| words(of, c.matter));
            if !words.is_empty() {
                ui.text(words).text_size(13).line_height(20).text_color(l.dim.mix(fg, 0.15)).line_clamp(2).w_fill();
            }
            // A list with something left of it.
            if let Some(m) = c.matter.filter(|m| c.stand != Stand::Rests && m.done < m.of) {
                let bar = bar(ui, m.steps.iter().map(|s| s.state.as_str()));
                if bar.hovered() {
                    ui.tooltip(&bar, tr!("{} 步，做完 {} 步", m.of, m.done));
                }
            }
        });
        if let Some(of) = c.of {
            team(ui, of);
        }
    });
    r.clicked()
}

/// What a click asked for.
enum Hit {
    Fold,
    /// Its page, of this chat if one was pressed.
    Open(Option<String>),
}

/// How often the agents of a project replied each day since `from`, in its closed chats too.
pub(super) fn days<'a>(chats: impl Iterator<Item = &'a Of>, gone: &[Gone], project: &str, from: i64) -> BTreeMap<i64, u32> {
    let mut days = BTreeMap::new();
    for (d, n) in chats.flat_map(|c| &c.days).chain(gone.iter().filter(|g| g.project == project).flat_map(|g| &g.days)).filter(|(d, _)| *d >= from) {
        *days.entry(*d).or_insert(0) += n;
    }
    days
}

fn project(ui: &mut Ui<'_>, l: Look, p: &Project, chats: &[Line], gone: &[Gone], open: bool) -> Option<Hit> {
    let words = ui.available_width() >= WORDS;
    // One may do both: an agent at work while another waits.
    let count = |f: fn(&Of) -> bool| chats.iter().filter_map(|c| c.of).filter(|c| f(c)).count();
    let (runs, waits) = (count(|c| !c.runs.is_empty()), count(|c| c.matters.iter().flatten().any(|m| m.state == "you")));
    let days = days(chats.iter().filter_map(|c| c.of), gone, &p.id, first());
    let mut out = None;
    ui.column().w_fill().px(if words { 22 } else { 14 }).py(9).rounded(12).border(1, edge(l)).children(|ui| {
        let (_, head) = ui.row().w_fill().h(HIGH).gap(14).items_center().children_with_response(|ui| {
            square(ui, 38.0, &p.name);
            let name = |ui: &mut Ui<'_>| {
                let (_, name) = ui.row().gap(3).items_center().rounded(6).hover(|s| s.bg(l.lit(0.6))).children_with_response(|ui| {
                    ui.text(&p.name).text_size(15).line_height(22).font_semibold().truncate();
                    ui.icon(icons::EXPAND).size(13).text_color(l.dim);
                });
                if name.clicked() {
                    out = Some(Hit::Open(None));
                }
                ui.row().gap(12).items_center().children(|ui| {
                    ui.text(tr!("{} 個聊天", chats.len())).tabular_nums(true).text_size(13).text_color(l.dim).truncate();
                    if runs > 0 {
                        let ink = ui.theme().foreground;
                        ui.row().gap(6).items_center().children(|ui| {
                            crate::look::dot(ui, 6.0, ink);
                            ui.text(tr!("{runs} 個執行中")).tabular_nums(true).text_size(13).text_color(l.dim).truncate();
                        });
                    }
                });
            };
            ui.column().gap(2).children(name);
            if waits > 0 {
                ui.row().ml(14).gap(6).items_center().children(|ui| {
                    crate::look::dot(ui, 6.0, l.warn);
                    ui.text(tr!("需要你 {waits}")).tabular_nums(true).text_size(13).text_color(l.warn).truncate();
                });
            }
            ui.spacer();
            if !open {
                if words {
                    ui.column().items_end().gap(4).children(|ui| for s in [tr!("活躍 {} 天", days.len()), tr!("{} 則回覆", num(days.values().map(|n| *n as i64).sum()))] {
                        ui.key(&s, |ui| drop(ui.text(&s).tabular_nums(true).text_size(13).text_color(l.dim)));
                    });
                    ui.row().w(8).children(|_| {});
                }
                heat(ui, if words { DAY } else { CELL }, &days);
                ui.row().w(10).children(|_| {});
            }
            folds(ui, open, l.dim);
        });
        if out.is_none() && head.clicked() {
            out = Some(Hit::Fold);
        }
        ui.fold("chats", open, crate::look::slide(), |ui| ui.column().w_fill().pt(6).pb(10).gap(10).children(|ui| for c in chats {
            ui.key(c.panel, |ui| if chat(ui, l, c) {
                out = Some(Hit::Open(Some(c.panel.into())));
            });
        }));
    });
    out
}

/// What the shades say.
fn legend(ui: &mut Ui<'_>, l: Look) {
    let inks = shades(ui);
    ui.row().w_fill().px(4).pt(8).gap(5).items_center().children(|ui| {
        ui.text(tr!("一格是一天，近 {WEEKS} 週，越綠代表 agent 回覆越多")).text_size(13).text_color(l.dim).truncate().w_fill();
        ui.text(tr!("少")).text_size(13).text_color(l.dim);
        for (i, ink) in inks.into_iter().enumerate() {
            ui.key(i, |ui| ui.column().size(11, 11).rounded(2).bg(ink).children(|_| {}));
        }
        ui.text(tr!("多")).text_size(13).text_color(l.dim);
    });
}

impl Window {
    pub(super) fn projects_page(&mut self, ui: &mut Ui<'_>, l: Look, st: &mut State, report: &Report) {
        let all: Vec<(&Project, Vec<Line>)> = self.model.projects.iter().filter_map(|p| {
            let chats: Vec<Line> = p.chats.iter().filter(|c| c.kind == Kind::Chat).map(|x| {
                let of = report.chats.iter().find(|c| c.panel == x.panel);
                let (stand, matter) = of.map_or((Stand::Rests, None), stand);
                let last = of.map_or(0, |c| c.rest.iter().map(|r| r.at).max().unwrap_or(0));
                Line { panel: &x.panel, title: &x.title, of, stand, matter, at: last.max(self.model.recent.get(&x.panel).copied().unwrap_or(0)) }
            }).collect();
            Some((p, chats)).filter(|(_, c)| !c.is_empty())
        }).collect();
        let mut hit = None;
        ui.scroll().fill().children(|ui| ui.row().w_fill().px(24).pt(32).pb(24).justify_center().children(|ui| ui.column().w_fill().max_w(MOST).gap(11).children(|ui| {
            if all.is_empty() {
                ui.row().w_fill().py(60).justify_center().children(|ui| drop(ui.text(tr!("還沒有聊天")).text_size(13.5).text_color(l.dim)));
                return;
            }
            for (p, chats) in &all {
                ui.key(&p.id, |ui| if let Some(h) = project(ui, l, p, chats, &report.gone, st.matters.unfolded.contains(&p.id)) {
                    hit = Some((p.id.clone(), h));
                });
            }
            legend(ui, l);
        })));
        match hit {
            Some((id, Hit::Fold)) => {
                crate::chat::flip(&mut st.matters.unfolded, &id);
                ui.request_repaint();
            }
            Some((id, Hit::Open(chat))) => {
                st.page = Some(super::project::Page::new(id, chat));
                ui.request_repaint();
            }
            None => {}
        }
    }
}
