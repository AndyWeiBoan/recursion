//! What an agent changed in a turn (the daemon's changes.rs): a line under its words, and the files
//! before and after when it is pressed, the stretches left as they were folded.

use crate::chat::IN;
use crate::icons;
use crate::look::{look, tool, Look};
use crate::model::Msg;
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
}

fn lines(s: &Side) -> Vec<Line> {
    let d = TextDiff::configure().timeout(std::time::Duration::from_millis(300)).diff_lines(&s.before, &s.after);
    d.iter_all_changes().map(|c| Line {
        how: match c.tag() {
            ChangeTag::Equal => ' ',
            ChangeTag::Insert => '+',
            ChangeTag::Delete => '-',
        },
        was: c.old_index().map(|i| i + 1),
        is: c.new_index().map(|i| i + 1),
        text: c.value().trim_end_matches(['\n', '\r']).replace('\t', "    "),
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
        ui.dialog("changes").pane(1100.0, 760.0).children(|ui| {
            let Some(files) = files else {
                ui.column().fill().center().children(|ui| drop(ui.spinner()));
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
                    ui.row().w_fill().h(44).pl(16).pr(10).gap(8).items_center().children(|ui| {
                        ui.text(f.map_or("", |f| &f.path)).text_size(12.5).mono().truncate().w_fill();
                        if tool(ui, icons::CLOSE, tr!("關閉"), false).clicked() {
                            ui.close_dialog("changes");
                        }
                    });
                    ui.column().w_fill().h(1).bg(l.line).children(|_| {});
                    let Some(f) = f else { return };
                    let all = v.lines.get_or_insert_with(|| lines(f));
                    let shown = folded(all, &v.opened);
                    let digits = all.len().max(100).ilog10() as f32 + 1.0;
                    let mut open = None;
                    // Of a file its own place, and its own heights.
                    ui.key((&v.id, v.file), |ui| {
                        ui.list(shown.len()).fill().estimated_row_height(20).show(|ui, i| match shown[i] {
                            Shown::Same(from, n) => {
                                let (_, r) = ui.row().w_fill().h(26).my(2).px(16).items_center().bg(l.lit(0.35)).hover(|s| s.bg(l.lit(0.7))).children_with_response(|ui| drop(ui.text(tr!("⋯ {n} 行沒變")).text_size(12).text_color(l.dim)));
                                if r.clicked() {
                                    open = Some(from);
                                }
                            }
                            Shown::Line(at) => {
                                let x = &all[at];
                                let ink = match x.how {
                                    '+' => Some(l.ok),
                                    '-' => Some(l.err),
                                    _ => None,
                                };
                                let row = ui.row().w_fill().min_h(20).px(8).gap(8).items_start();
                                (match ink { Some(c) => row.bg(c.alpha(0.13)), None => row }).children(|ui| {
                                    let n = x.is.or(x.was).unwrap_or(0);
                                    ui.row().w(digits * 7.5 + 4.0).justify_end().children(|ui| drop(ui.text(n).mono().text_size(11.5).line_height(20).text_color(l.dim2)));
                                    ui.text(match x.how { '-' => "−", '+' => "+", _ => " " }).mono().text_size(12).line_height(20).text_color(ink.unwrap_or(l.dim));
                                    ui.text(&x.text).mono().text_size(12).line_height(20).selectable().w_fill();
                                });
                            }
                        });
                    });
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
        // A new file is all there.
        assert_eq!(folded(&lines(&Side { after: "a\nb".into(), ..Side::default() }), &HashSet::new()).len(), 2);
    }
}
