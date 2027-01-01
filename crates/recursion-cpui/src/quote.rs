//! What of a chat is put in its box to write in: dragged there, or by its button.

use crate::icons;
use crate::look::tool;
use crate::model::Artifact;
use crate::view::Act;
use cpui::{Response, Ui};
use serde_json::{json, Value};

#[derive(Debug, Clone, PartialEq)]
pub enum What {
    /// A file or picture, attached by its path.
    File(String),
    /// A reference, as a message carries it: the agents are told what it is and how to read it.
    Ref(Value),
}

/// One of them as it is carried: only its own chat's box takes it.
#[derive(Clone)]
pub struct Carried {
    pub panel: String,
    pub what: What,
    label: String,
}

pub fn of(kind: &str, id: impl ToString, title: &str) -> What {
    What::Ref(json!({ "kind": kind, "id": id.to_string(), "title": title }))
}

/// A part of one: a step of a list, a chapter.
pub fn part(kind: &str, id: impl ToString, item: impl ToString, title: &str) -> What {
    What::Ref(json!({ "kind": kind, "id": id.to_string(), "item": item.to_string(), "title": title }))
}

/// A file the agents shared is attached, as its card's button has it; a document by reference.
pub fn artifact(a: &Artifact) -> What {
    match a.kind.as_str() {
        "file" => What::File(a.target.clone()),
        kind => of(kind, &a.id, &a.title),
    }
}

/// `r` can be dragged into the box of `panel`.
pub fn drag(ui: &mut Ui<'_>, r: &Response, panel: &str, what: &What, label: &str) {
    ui.drag_source(r, || Carried { panel: panel.into(), what: what.clone(), label: label.into() });
}

/// The button that does the same.
pub fn button(ui: &mut Ui<'_>, acts: &mut Vec<Act>, panel: &str, what: What) -> Response {
    let r = tool(ui, icons::QUOTE.at(14.0), tr!("引用到對話"), false);
    if r.clicked() {
        acts.push(Act::Quoted { panel: panel.into(), what });
    }
    r
}

/// Whether the pointer was on it when last drawn.
pub fn over(ui: &mut Ui<'_>) -> bool {
    ui.local("over", || false)
}

/// Keeps it: on the row `r`, or on a button in it once it came by the row.
pub fn set_over(ui: &mut Ui<'_>, was: bool, r: &Response) {
    let a = r.rect();
    let within = ui.pointer().is_some_and(|(x, y)| x >= a.x && x < a.x + a.w && y >= a.y && y < a.y + a.h);
    let on = within && (was || r.hovered());
    if on != was {
        ui.local_mut("over", || false, |o| *o = on);
        ui.request_repaint();
    }
}

/// What tells a row can be dragged, under the pointer: in the room at its left, so nothing moves.
/// The pointer goes through it to the row: an icon would take it from the row, which would then
/// put the icon away, and have the pointer again, at every frame.
pub fn grip(ui: &mut Ui<'_>, over: bool, left: f32) {
    if over {
        let c = ui.theme().muted_foreground;
        ui.row().absolute().left(left).top(0).bottom(0).items_center().children(|ui| {
            ui.canvas(12, 12).pointer_events_none().paint(|p| {
                for (x, y) in [(3.5, 1.5), (3.5, 5.0), (3.5, 8.5), (6.5, 1.5), (6.5, 5.0), (6.5, 8.5)] {
                    p.rounded(cpui::Rect::new(x, y, 2.0, 2.0), 1.0, c);
                }
            });
        });
    }
}

/// Whether something is on its way that the box of `panel` takes, which says so by its border: of
/// this chat, or `files` from another program.
pub fn coming(ui: &Ui<'_>, panel: &str, files: bool) -> bool {
    files && ui.files_hovering() || ui.drag_payload::<Carried>().is_some_and(|c| c.panel == panel)
}

/// What is carried goes along with the pointer.
pub fn carried(ui: &mut Ui<'_>) {
    if let Some(c) = ui.drag_payload::<Carried>() {
        let label: String = c.label.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(40).collect();
        ui.set_cursor(cpui::CursorIcon::Grabbing);
        ui.drag_preview(|ui| drop(ui.text(label).text_size(13)));
    }
}
