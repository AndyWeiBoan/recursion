//! What an agent has in its context, in a box to read: as it was sent, with what the chat doesn't
//! show. Loaded as it is scrolled to, and further when the agent goes on.

use crate::gear::Spot;
use crate::look::Look;
use crate::model::Member;
use crate::view::{Act, Window};
use cpui::*;
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Debug, Clone, Deserialize)]
pub struct Piece {
    /// Whose or what it is; empty: the one before goes on.
    #[serde(default)]
    k: String,
    #[serde(default)]
    n: String,
    #[serde(default)]
    t: String,
}

#[derive(Debug, Default)]
pub struct Context {
    mark: String,
    pieces: Vec<Piece>,
    total: usize,
    /// More of it is on its way.
    asked: bool,
    /// Answered at least once.
    come: bool,
    /// What the agent was at when it was last asked for.
    at: (u64, String, u64),
    /// The conversation it is of.
    sid: String,
    /// The number of what was asked last: an answer to anything before it comes too late.
    req: u64,
    /// That daemon is too old to say.
    old: bool,
}

/// Under what it is kept: an agent of a chat.
pub fn key(panel: &str, member: &str) -> String {
    format!("{panel}/{member}")
}

impl Context {
    pub fn take(&mut self, m: &mut Value) {
        if m["req"].as_u64() != Some(self.req) {
            return;
        }
        (self.asked, self.come) = (false, true);
        let (from, mark) = (m["from"].as_u64().unwrap_or(0) as usize, m["mark"].as_str().unwrap_or_default());
        if from == 0 {
            (self.mark, self.pieces) = (mark.into(), vec![]);
        } else if mark != self.mark {
            return;
        }
        self.total = m["total"].as_u64().unwrap_or(0) as usize;
        if from == self.pieces.len() {
            self.pieces.extend(m["pieces"].take().as_array_mut().into_iter().flatten().filter_map(|p| serde_json::from_value(p.take()).ok()));
        }
    }
}

/// Whether an error is a daemon's that doesn't know what it was asked here.
pub fn unknown(all: &mut std::collections::HashMap<String, Context>, why: &str) -> bool {
    let is = why.contains("unknown variant `context_read`");
    if is {
        all.values_mut().for_each(|c| (c.asked, c.come, c.old) = (false, true, true));
    }
    is
}

fn title(p: &Piece) -> String {
    let name = match p.k.as_str() {
        "system" => "System prompt",
        "tools" => tr!("工具說明"),
        "skills" => match p.n.as_str() {
            "skill_listing" => tr!("可以用的 skills"),
            _ => tr!("載入的 skill"),
        },
        "hidden" => tr!("隱藏訊息"),
        "sent" => tr!("送給它的"),
        "said" => tr!("它說的"),
        "thought" => tr!("它的思考"),
        "call" => tr!("用工具"),
        "result" => tr!("工具的結果"),
        "summary" => tr!("壓縮後的摘要"),
        k => k,
    };
    match p.n.as_str() {
        "" | "skill_listing" | "invoked_skills" => name.into(),
        n => format!("{name} · {n}"),
    }
}

impl Window {
    pub fn open_context(&mut self, member: &str) {
        // (Those of before are let go of, but for one that may be beside it: a long one is several MB.)
        if self.model.contexts.len() > 1 {
            self.model.contexts.clear();
        }
        self.mat.set.go(Spot::Context(member.into()));
    }

    pub fn context_page(&mut self, ui: &mut Ui<'_>, panel: &str, m: &Member, l: Look) {
        let c = self.model.contexts.entry(key(panel, &m.id)).or_default();
        if c.sid != m.cli_session_id {
            *c = Context { sid: m.cli_session_id.clone(), ..Default::default() };
        }
        let bg = if ui.theme().is_dark() { l.lit(0.22) } else { ui.theme().background };
        let mut last = 0;
        ui.column().fill().px(14).pb(14).children(|ui| {
            ui.column().fill().bg(bg).rounded(12).border(1, l.line_strong.alpha(l.line_strong.a * 0.6)).overflow_hidden().children(|ui| {
                if c.pieces.is_empty() {
                    let what = if c.old { tr!("這個聊天所在的 Recursion 比較舊，更新後才看得到。") } else if m.cli_session_id.is_empty() { tr!("它在這裡還沒開始對話。傳一則訊息給它，回覆後就看得到。") } else if c.come && !c.asked { tr!("還沒有內容，或這種 agent 沒有留下紀錄。") } else { tr!("載入中…") };
                    ui.column().w_fill().p(14).children(|ui| drop(ui.text(what).text_size(13).text_color(l.dim).w_fill()));
                    return;
                }
                let (pieces, more) = (&c.pieces, c.pieces.len() < c.total);
                ui.list(pieces.len() + more as usize).fill().estimated_row_height(240).show(|ui, i| {
                    last = last.max(i);
                    let Some(p) = pieces.get(i) else {
                        ui.row().w_fill().h(36).center().children(|ui| drop(ui.text(tr!("載入中…")).text_size(12).text_color(l.dim)));
                        return;
                    };
                    ui.column().w_fill().px(14).pt(if p.k.is_empty() { 0 } else { 14 }).pb(if i + 1 == pieces.len() { 14 } else { 0 }).gap(4).children(|ui| {
                        if !p.k.is_empty() {
                            ui.text(title(p)).text_size(12).font_semibold().text_color(l.dim);
                        }
                        ui.text(&p.t).mono().text_size(12).line_height(19).selectable().w_fill();
                    });
                });
            });
        });
        let now = (m.context_used, m.status.clone(), m.status_at);
        let short = c.pieces.len() < c.total && last + 8 >= c.pieces.len();
        // Gone on since: what is new is asked for once all before it is there.
        // Less than it was: compacted, all of it is another.
        let on = c.at != now && (c.pieces.len() == c.total || now.0 < c.at.0);
        // (Nothing goes out while the daemon is away; back, it is asked then.)
        if self.away.is_none() && !c.asked && !c.old && !c.sid.is_empty() && (short || on || !c.come) {
            static REQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
            (c.asked, c.at, c.req) = (true, now, REQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
            let mark = (!c.mark.is_empty()).then_some(&c.mark);
            self.acts.push(Act::Quiet(json!({ "t": "context_read", "panel": panel, "member": m.id, "from": c.pieces.len(), "mark": mark, "req": c.req })));
        }
    }
}
