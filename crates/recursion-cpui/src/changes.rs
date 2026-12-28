//! What an agent changed in a turn (the daemon's changes.rs): a line under its words, and the files
//! before and after when it is pressed, beside each other or in one column, the stretches left as
//! they were folded.

use crate::chat::IN;
use crate::icons;
use crate::look::{look, tool, tool_if, Look};
use crate::model::Msg;
use crate::syntax::{self, Inks, Open};
use crate::view::{Act, Window};
use cpui::Ui;
use serde::Deserialize;
use similar::{ChangeTag, TextDiff};
use std::collections::HashSet;

/// Lines kept around a change.
const AROUND: usize = 3;

/// A file of the card: how many lines came and went.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Changed {
    pub path: String,
    pub add: u32,
    pub del: u32,
    pub new: bool,
    pub gone: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Side {
    pub path: String,
    pub before: String,
    pub after: String,
}

/// A line of a file: as it stayed (' '), came ('+') or went ('-'), and its number before and after.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    how: char,
    was: Option<usize>,
    is: Option<usize>,
    text: String,
    inks: Inks,
}

#[derive(Debug, Clone, PartialEq)]
enum Shown {
    Line(usize),
    /// Lines left as they were: from which, how many.
    Same(usize, usize),
}

/// The changes looked at.
#[derive(Default)]
pub struct Looking {
    pub id: String,
    pub file: usize,
    /// The file's lines, once worked out; which stretches of it are opened.
    pub lines: Option<Vec<Line>>,
    pub opened: HashSet<usize>,
    /// Which of the file's changes ‹ › went to; `last`: it is come to from the file after.
    pub at: usize,
    pub last: bool,
    /// It has been brought into view.
    pub still: bool,
    /// Why they can't be shown: the daemon's word, come instead of them.
    pub gone: Option<String>,
}

/// A row of the file as it is shown.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Row {
    Same(usize, usize),
    One(usize),
    /// Before and after, beside each other.
    Two(Option<usize>, Option<usize>),
}

/// The rows, and from which to which each change is.
fn rows(all: &[Line], shown: &[Shown], beside: bool) -> (Vec<Row>, Vec<(usize, usize)>) {
    let (mut out, mut changes) = (vec![], vec![]);
    let changed = |s: &Shown| match s {
        Shown::Line(i) if all[*i].how != ' ' => Some(*i),
        _ => None,
    };
    let mut i = 0;
    while i < shown.len() {
        let run: Vec<usize> = shown[i..].iter().map_while(changed).collect();
        if run.is_empty() {
            out.push(match shown[i] {
                Shown::Same(from, n) => Row::Same(from, n),
                Shown::Line(at) if beside => Row::Two(Some(at), Some(at)),
                Shown::Line(at) => Row::One(at),
            });
            i += 1;
            continue;
        }
        let from = out.len();
        if beside {
            let (went, came): (Vec<usize>, Vec<usize>) = run.iter().partition(|&&x| all[x].how == '-');
            out.extend((0..went.len().max(came.len())).map(|k| Row::Two(went.get(k).copied(), came.get(k).copied())));
        } else {
            out.extend(run.iter().map(|&x| Row::One(x)));
        }
        changes.push((from, out.len()));
        i += run.len();
    }
    (out, changes)
}

/// The change after (or before) the one gone to; scrolled away from that, the one after what is in
/// view (`top` to `end`). None: there is no other in this file.
fn step(changes: &[(usize, usize)], at: usize, top: usize, end: usize, on: bool) -> Option<usize> {
    let seen = changes.get(at).is_some_and(|c| c.0 < end && c.1 > top);
    match (on, seen) {
        (true, true) => (at + 1 < changes.len()).then_some(at + 1),
        (true, false) => changes.iter().position(|c| c.0 >= top),
        (false, true) => at.checked_sub(1),
        (false, false) => changes.iter().rposition(|c| c.0 < top),
    }
}

fn lines(s: &Side) -> Vec<Line> {
    let d = TextDiff::configure().timeout(std::time::Duration::from_millis(300)).diff_lines(&s.before, &s.after);
    let lang = syntax::lang(&s.path);
    // What a line leaves open, before and after each by its own.
    let (mut was, mut is) = (Open::default(), Open::default());
    d.iter_all_changes().map(|c| {
        let text = c.value().trim_end_matches(['\n', '\r']).replace('\t', "    ");
        let mut inks = vec![];
        if let Some(lang) = lang {
            if c.tag() != ChangeTag::Insert {
                inks = lang.inks(&text, &mut was);
            }
            if c.tag() != ChangeTag::Delete {
                inks = lang.inks(&text, &mut is);
            }
        }
        Line {
            how: match c.tag() {
                ChangeTag::Equal => ' ',
                ChangeTag::Insert => '+',
                ChangeTag::Delete => '-',
            },
            was: c.old_index().map(|i| i + 1),
            is: c.new_index().map(|i| i + 1),
            text,
            inks,
        }
    }).collect()
}

/// The changes with a few lines around each; a fold that would hide a line or two isn't made.
fn folded(all: &[Line], opened: &HashSet<usize>) -> Vec<Shown> {
    let mut out = vec![];
    let mut i = 0;
    while i < all.len() {
        if all[i].how != ' ' {
            out.push(Shown::Line(i));
            i += 1;
            continue;
        }
        let end = all[i..].iter().position(|l| l.how != ' ').map_or(all.len(), |n| i + n);
        let from = if i == 0 { 0 } else { (i + AROUND).min(end) };
        let to = if end == all.len() { end } else { end.saturating_sub(AROUND).max(from) };
        if to - from < 4 || opened.contains(&from) {
            out.extend((i..end).map(Shown::Line));
        } else {
            out.extend((i..from).map(Shown::Line));
            out.push(Shown::Same(from, to - from));
            out.extend((to..end).map(Shown::Line));
        }
        i = end;
    }
    out
}

fn counts(ui: &mut Ui<'_>, l: Look, add: u32, del: u32, size: f32) {
    if add > 0 {
        ui.text(format_args!("+{add}")).mono().text_size(size).text_color(l.ok);
    }
    if del > 0 {
        ui.text(format_args!("−{del}")).mono().text_size(size).text_color(l.err);
    }
}

/// Beside the change gone to.
fn mark(ui: &mut Ui<'_>, l: Look, on: bool) {
    let c = ui.column().w(3);
    if on { c.bg(l.fg2) } else { c }.children(|_| {});
}

/// A line with its number; none: nothing stands there on this side.
fn half(ui: &mut Ui<'_>, l: Look, x: Option<&Line>, n: Option<usize>, digits: f32, wide: f32) {
    let row = ui.row().w(wide).min_h(20).px(6).gap(8).items_start().overflow_hidden();
    let Some(x) = x else { return row.bg(l.lit(0.2)).children(|_| {}) };
    let ink = match x.how {
        '+' => Some(l.ok),
        '-' => Some(l.err),
        _ => None,
    };
    if let Some(c) = ink { row.bg(c.alpha(0.13)) } else { row }.children(|ui| {
        ui.row().w(digits * 7.5 + 4.0).justify_end().children(|ui| drop(ui.text(n.unwrap_or(0)).mono().text_size(11.5).line_height(20).text_color(l.dim2)));
        ui.text(match x.how { '-' => "−", '+' => "+", _ => " " }).mono().text_size(12).line_height(20).text_color(ink.unwrap_or(l.dim));
        syntax::show(ui, &x.text, &x.inks, 12.0, true);
    });
}

fn split(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap_or(("", path))
}

/// Under an agent's words: how many files its turn changed, and by how much.
pub fn row(ui: &mut Ui<'_>, acts: &mut Vec<Act>, m: &Msg, panel: &str) {
    let l = look(ui);
    ui.row().w_fill().pl(IN - 8).py(3).children(|ui| {
        let (_, r) = ui.row().h(28).px(8).gap(8).items_center().rounded(7).hover(|s| s.bg(l.lit(0.5))).children_with_response(|ui| {
            ui.icon(icons::EDITS).size(14).text_color(l.dim);
            ui.text(tr!("改了 {} 個檔案", m.changed.len())).text_size(12.5).text_color(l.fg2);
            counts(ui, l, m.changed.iter().map(|c| c.add).sum(), m.changed.iter().map(|c| c.del).sum(), 12.0);
            let names: Vec<&str> = m.changed.iter().take(3).map(|c| split(&c.path).1).collect();
            let more = if m.changed.len() > 3 { "…" } else { "" };
            ui.text(format_args!("{}{more}", names.join(" · "))).text_size(12).text_color(l.dim).truncate();
        });
        if r.clicked() {
            acts.push(Act::Changes { panel: panel.into(), id: m.changes.clone() });
        }
    });
}

impl Window {
    pub fn changes(&mut self, ui: &mut Ui<'_>) {
        let Some(mut v) = self.changes.take() else { return };
        let l = look(ui);
        let files = self.model.sides.get(&v.id);
        let cards = self.model.chats.values().flat_map(|c| &c.messages).find(|m| m.changes == v.id).map(|m| m.changed.clone()).unwrap_or_default();
        ui.dialog("changes").pane(1440.0, 900.0).children(|ui| {
            let Some(files) = files else {
                ui.column().fill().center().gap(12).children(|ui| {
                    let Some(why) = &v.gone else { return drop(ui.spinner()) };
                    ui.text(why).text_size(13).text_color(l.dim);
                    if ui.button(tr!("關閉")).outline().small().clicked() {
                        ui.close_dialog("changes");
                    }
                });
                return;
            };
            let side = ui.available_width() - 271.0;
            ui.row().fill().items_stretch().children(|ui| {
                ui.scroll().w(270).h_fill().px(8).py(12).gap(1).children(|ui| {
                    ui.row().w_fill().px(8).pb(6).children(|ui| drop(ui.text(tr!("改了 {} 個檔案", files.len())).text_size(13).font_semibold()));
                    for (i, f) in files.iter().enumerate() {
                        ui.key(i, |ui| {
                            let c = cards.iter().find(|c| c.path == f.path).cloned().unwrap_or_default();
                            let (dir, name) = split(&f.path);
                            let on = v.file == i;
                            let (_, r) = ui.row().w_fill().px(8).py(5).gap(6).items_center().rounded(7).when(on, |r| r.bg(l.sel)).when(!on, |r| r.hover(|s| s.bg(l.lit(0.5)))).children_with_response(|ui| {
                                ui.column().w_fill().children(|ui| {
                                    ui.text(name).text_size(13).truncate();
                                    let state = if c.new { tr!("新檔案") } else if c.gone { tr!("已刪除") } else { "" };
                                    let under = [state, dir].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" · ");
                                    if !under.is_empty() {
                                        ui.text(under).text_size(11.5).text_color(l.dim).truncate();
                                    }
                                });
                                counts(ui, l, c.add, c.del, 11.5);
                            });
                            if r.clicked() && !on {
                                v = Looking { id: std::mem::take(&mut v.id), file: i, ..Looking::default() };
                            }
                        });
                    }
                });
                ui.column().w(1).h_fill().bg(l.line).children(|_| {});
                ui.column().w(side).h_fill().overflow_hidden().children(|ui| {
                    let f = files.get(v.file);
                    let all = f.map(|f| &*v.lines.get_or_insert_with(|| lines(f))).map_or(&[][..], |l| l);
                    let (rows, changes) = rows(all, &folded(all, &v.opened), !self.prefs.diff_one);
                    if std::mem::take(&mut v.last) {
                        v.at = changes.len().saturating_sub(1);
                    }
                    let mut to = None;
                    ui.row().w_fill().h(44).pl(16).pr(10).gap(8).items_center().children(|ui| {
                        ui.text(f.map_or("", |f| &f.path)).text_size(12.5).mono().truncate().w_fill();
                        if tool_if(ui, icons::UP, tr!("上一個變更"), false, v.at > 0 || v.file > 0).clicked() {
                            to = Some(false);
                        }
                        if !changes.is_empty() {
                            ui.text(format_args!("{} / {}", v.at + 1, changes.len())).text_size(12).tabular_nums(true).text_color(l.dim);
                        }
                        if tool_if(ui, icons::DOWN, tr!("下一個變更"), false, v.at + 1 < changes.len() || v.file + 1 < files.len()).clicked() {
                            to = Some(true);
                        }
                        ui.column().w(4).children(|_| {});
                        let was = self.prefs.diff_one;
                        ui.segmented(&mut self.prefs.diff_one).aria_label(tr!("怎麼排")).children(|g| {
                            g.item(false, tr!("左右"));
                            g.item(true, tr!("合併"));
                        });
                        v.still &= was == self.prefs.diff_one;
                        if tool(ui, icons::CLOSE, tr!("關閉"), false).clicked() {
                            ui.close_dialog("changes");
                        }
                    });
                    ui.column().w_fill().h(1).bg(l.line).children(|_| {});
                    let digits = all.len().max(100).ilog10() as f32 + 1.0;
                    let here = changes.get(v.at).copied().unwrap_or_default();
                    let mut open = None;
                    // Of a file its own place, and its own heights.
                    let list = ui.key((&v.id, v.file, self.prefs.diff_one), |ui| ui.list(rows.len()).fill().estimated_row_height(20).show(|ui, i| {
                        let lit = (here.0..here.1).contains(&i);
                        match rows[i] {
                            Row::Same(from, n) => {
                                let (_, r) = ui.row().w_fill().h(26).my(2).px(16).items_center().bg(l.lit(0.35)).hover(|s| s.bg(l.lit(0.7))).children_with_response(|ui| drop(ui.text(tr!("⋯ {n} 行沒變")).text_size(12).text_color(l.dim)));
                                if r.clicked() {
                                    open = Some(from);
                                }
                            }
                            Row::One(at) => ui.row().w_fill().items_stretch().children(|ui| {
                                mark(ui, l, lit);
                                half(ui, l, Some(&all[at]), all[at].is.or(all[at].was), digits, side - 3.0);
                            }),
                            Row::Two(a, b) => ui.row().w_fill().items_stretch().children(|ui| {
                                let wide = ((side - 4.0) / 2.0).floor();
                                mark(ui, l, lit);
                                ui.key("a", |ui| half(ui, l, a.map(|a| &all[a]), a.and_then(|a| all[a].was), digits, wide));
                                ui.column().w(1).bg(l.line).children(|_| {});
                                ui.key("b", |ui| half(ui, l, b.map(|b| &all[b]), b.and_then(|b| all[b].is), digits, wide));
                            }),
                        }
                    }));
                    if let Some(on) = to {
                        let top = ui.top_row(&list).0;
                        let end = top + ui.scroll_metrics(&list).map_or(1, |m| (m.viewport / 20.0) as usize).max(1);
                        match step(&changes, v.at, top, end, on) {
                            Some(at) => (v.at, v.still) = (at, false),
                            // On to the file beside this one.
                            None => {
                                let file = if on { v.file + 1 } else { v.file.wrapping_sub(1) };
                                if file < files.len() {
                                    v = Looking { id: std::mem::take(&mut v.id), file, last: !on, ..Looking::default() };
                                    return;
                                }
                            }
                        }
                    }
                    if !std::mem::replace(&mut v.still, true) {
                        if let Some(c) = changes.get(v.at) {
                            ui.set_top_row(&list, c.0.saturating_sub(AROUND + 1), 0);
                        }
                    }
                    v.opened.extend(open);
                });
            });
        });
        if ui.is_dialog_open("changes") {
            self.changes = Some(v);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_stayed_is_folded_but_for_a_few_lines_around() {
        let before: String = (1..=30).map(|i| format!("{i}\n")).collect();
        let after = before.replace("\n15\n", "\nx\ny\n");
        let all = lines(&Side { path: "a".into(), before, after });
        let f = folded(&all, &HashSet::new());
        assert_eq!(f[0], Shown::Same(0, 11));
        assert_eq!(f.last(), Some(&Shown::Same(20, 12)));
        let said: Vec<String> = f.iter().filter_map(|s| match s { Shown::Line(i) => Some(format!("{}{}", all[*i].how, all[*i].text)), _ => None }).collect();
        assert_eq!(said, [" 12", " 13", " 14", "-15", "+x", "+y", " 16", " 17", " 18"]);
        assert_eq!((all[15].was, all[15].is), (None, Some(15)));
        assert_eq!(folded(&all, &[0, 20].into()).len(), all.len());
        // In one column, and beside each other: the two that came by the one that went.
        let (one, at) = rows(&all, &f, false);
        assert_eq!((one.len(), &at[..]), (f.len(), &[(4, 7)][..]));
        let (two, at) = rows(&all, &f, true);
        assert_eq!((&two[4..6], &at[..]), (&[Row::Two(Some(14), Some(15)), Row::Two(None, Some(16))][..], &[(4, 6)][..]));
        assert_eq!(two[3], Row::Two(Some(13), Some(13)));
        // A new file is all there.
        assert_eq!(folded(&lines(&Side { after: "a\nb".into(), ..Side::default() }), &HashSet::new()).len(), 2);
    }
    #[test]
    fn the_next_change_is_after_the_one_gone_to_or_after_what_is_in_view() {
        let c = [(4, 6), (20, 21), (90, 95)];
        assert_eq!(step(&c, 0, 0, 30, true), Some(1));
        assert_eq!(step(&c, 1, 16, 46, true), Some(2));
        assert_eq!(step(&c, 2, 86, 116, true), None);
        assert_eq!(step(&c, 1, 16, 46, false), Some(0));
        assert_eq!(step(&c, 0, 0, 30, false), None);
        // Scrolled away by hand.
        assert_eq!(step(&c, 0, 50, 80, true), Some(2));
        assert_eq!(step(&c, 0, 50, 80, false), Some(1));
        assert_eq!(step(&c, 0, 100, 130, true), None);
    }
}
