//! Home's pages: Welcome, where a question starts a chat of its own (ui/src/HomePages.tsx), and
//! the way to the Dashboard (dash.rs). They are no windows of the daemon's here: another window of
//! the app stays where it is.

use crate::icons;
use crate::look::{avatar, look, tool, Look};
use crate::model::Account;
use crate::settings::Page;
use crate::view::{Act, Window};
use base64::Engine;
use cpui::{Bitmap, Key, Sizing, Ui};
use serde_json::{json, Value};

/// What `Window::open` holds while a page is on screen.
pub const WELCOME: &str = "page:welcome";
pub const DASHBOARD: &str = "page:dashboard";
pub const KNOWLEDGE: &str = "page:knowledge";
pub const TASKS: &str = "page:tasks";

pub fn is_page(panel: &str) -> bool {
    [WELCOME, DASHBOARD, KNOWLEDGE, TASKS].contains(&panel)
}

/// The question being written.
#[derive(Default)]
pub struct Ask {
    pub text: String,
    /// Pictures pasted: as they are sent, and as they are drawn.
    images: Vec<(String, Bitmap)>,
    /// The question sent and not answered for yet, and the id it goes by: sent again, it finds the
    /// chat it made.
    sent: Option<(String, usize, String)>,
    pub sending: bool,
    pub focus: bool,
}

impl Ask {
    /// Its chat is there.
    pub fn done(&mut self) {
        *self = Ask::default();
    }

    fn id(&mut self) -> String {
        let now = (self.text.trim(), self.images.len());
        if let Some((text, n, id)) = &self.sent {
            if (text.as_str(), *n) == now {
                return id.clone();
            }
        }
        let nanos = crate::sys::time::SystemTime::now().duration_since(crate::sys::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        // Two in one tick of the clock are told apart by their count.
        static MADE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = MADE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let id = format!("cpui-{}-{nanos:x}-{n}", crate::sys::id());
        self.sent = Some((now.0.into(), now.1, id.clone()));
        id
    }
}

/// An agent for each account logged in: @claude, @codex, @claude2 for a second one of Claude…
fn agents(accounts: &[Account]) -> Vec<(&Account, String)> {
    let mut n = std::collections::HashMap::new();
    let ready = accounts.iter().filter(|a| a.logged_in && (a.kind == "claude" || a.kind == "codex"));
    ready
        .map(|a| {
            let i = n.entry(a.kind.as_str()).or_insert(0);
            *i += 1;
            (a, if *i == 1 { a.kind.clone() } else { format!("{}{i}", a.kind) })
        })
        .collect()
}

/// An agent's mark in a ring of how much is used of its account's 5 hours.
pub fn ring(ui: &mut Ui<'_>, l: Look, kind: &str, used: Option<f32>, size: f32, mark: u32) {
    let (ink, c) = (ui.theme().foreground, size / 2.0);
    let r = c - 1.5;
    ui.stack().size(size, size).children(|ui| {
        ui.canvas(size, size).pointer_events_none().paint(|p| {
            p.circle((c, c), r, 1.5, l.line_strong.alpha(l.line_strong.a * 0.6));
            // An arc of short strokes.
            let steps = (used.unwrap_or(0.0).clamp(0.0, 1.0) * 60.0).round() as usize;
            let at = |i: usize| {
                let a = i as f32 / 60.0 * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
                (c + r * a.cos(), c + r * a.sin())
            };
            for i in 0..steps {
                p.line(at(i), at(i + 1), 1.5, ink);
            }
        });
        ui.row().size(size, size).center().children(|ui| avatar(ui, kind, mark));
    });
}

impl Window {
    /// A page of Home's, in place of a chat.
    pub fn home_page(&mut self, ui: &mut Ui<'_>, page: &str) {
        if self.away.is_none() && self.model.accounts.is_none() && !std::mem::replace(&mut self.asked_accounts, true) {
            self.send(json!({ "t": "accounts_list" }));
        }
        match page {
            WELCOME => self.welcome(ui),
            KNOWLEDGE => self.know_page(ui),
            TASKS => self.tasks_page(ui),
            _ => self.dashboard(ui),
        }
    }

    fn welcome(&mut self, ui: &mut Ui<'_>) {
        let l = look(ui);
        let accounts = self.model.accounts.clone().unwrap_or_default();
        let all = agents(&accounts);
        let off = &self.prefs.welcome_off;
        let picked: Vec<(&Account, String)> = all.iter().filter(|(a, _)| !off.contains(&a.id)).cloned().collect();
        let composing = !ui.input().preedit.is_empty();
        let mut ask = std::mem::take(&mut self.ask);
        let mut go = false;
        let top = ui.window_size().1 * 0.22;
        ui.scroll().fill().children(|ui| {
            ui.column().w_fill().px(24).pt(top).pb(40).items_center().children(|ui| {
                ui.column().w_fill().max_w(720).items_center().children(|ui| {
                    ui.text(tr!("今天想做什麼？")).text_size(30).line_height(42).font_medium();
                    ui.text(tr!("每個問題都會在 Home 開一個新的群聊")).text_size(13.5).text_color(l.dim);
                    ui.column().h(26).children(|_| {});
                    let edge = l.line_strong;
                    let rest = edge.alpha(if ui.theme().is_dark() { 0.0 } else { 0.7 });
                    ui.column().w_fill().bg(l.field).rounded(18).border(1, rest).focus_within(|s| s.border(1, edge)).pl(18).pr(14).pt(14).pb(10).gap(8).opacity(if ask.sending { 0.7 } else { 1.0 }).children(|ui| {
                        let mut th = ui.theme().with_font_size(15);
                        th.muted_foreground = l.dim2;
                        let input = ui.with_theme(th, |ui| ui.text_input(&mut ask.text).placeholder(tr!("問點什麼…")).unframed().w_fill().autofocus().multiline(2).max_rows(12).response());
                        if std::mem::take(&mut ask.focus) {
                            ui.focus(&input);
                        }
                        if input.pasted() {
                            if let Some(png) = ui.clipboard_image().map(|i| i.into_png()) {
                                if let Ok(b) = Bitmap::from_png(&png) {
                                    ask.images.push((base64::engine::general_purpose::STANDARD.encode(&png), b));
                                    ask.sent = None;
                                }
                            }
                        }
                        // As in a chat: Enter sends, but the one that ends a word of an input method.
                        if input.changed() && !composing && !ui.input().shift && ui.input().keys.contains(&Key::Enter) {
                            if let Some(at) = ui.text_selection(&input).map(|s| s.range().start).filter(|&at| at > 0 && ask.text.as_bytes().get(at - 1) == Some(&b'\n')) {
                                ask.text.remove(at - 1);
                                go = true;
                            }
                        }
                        if !ask.images.is_empty() {
                            ui.flow().w_fill().gap(8).children(|ui| {
                                let mut gone = None;
                                for (i, (_, b)) in ask.images.iter().enumerate() {
                                    ui.key(i, |ui| {
                                        ui.stack().size(64, 64).rounded(8).border(1, l.line).overflow_hidden().children(|ui| {
                                            let (w, h) = b.size();
                                            let fit = 64.0 / (w.max(h).max(1) as f32);
                                            ui.row().size(64, 64).center().children(|ui| drop(ui.image(b).size(w as f32 * fit, h as f32 * fit)));
                                            ui.row().absolute().top(2).right(2).rounded(6).bg(l.raised).children(|ui| {
                                                if tool(ui, icons::CLOSE.at(12.0), tr!("移除"), false).clicked() {
                                                    gone = Some(i);
                                                }
                                            });
                                        });
                                    });
                                }
                                if let Some(i) = gone {
                                    ask.images.remove(i);
                                    ask.sent = None;
                                }
                            });
                        }
                        ui.row().w_fill().gap(8).items_center().justify_end().children(|ui| {
                            let to = match (picked.len(), all.len()) {
                                (0, _) => tr!("至少選一位 agent").into(),
                                (n, m) if n == m => tr!("everyone（{n} 位）"),
                                _ => picked.iter().map(|(_, a)| format!("@{a}")).collect::<Vec<_>>().join(" "),
                            };
                            let (_, who) = ui.row().h(28).pl(6).pr(8).gap(6).items_center().rounded_full().hover(|s| s.bg(l.lit(0.6))).children_with_response(|ui| {
                                for (i, (a, _)) in picked.iter().enumerate() {
                                    ui.key(&a.id, |ui| ui.row().size(20, 20).ml(if i > 0 { -6 } else { 0 }).center().rounded_full().bg(l.field).children(|ui| avatar(ui, &a.kind, 16)));
                                }
                                ui.text(&to).text_size(12.5).text_color(l.dim);
                                ui.icon(icons::DROPDOWN).size(12).text_color(l.dim);
                            });
                            pick(ui, l, &who, &all, &mut self.prefs.welcome_off, &mut self.acts);
                            let ready = !(ask.text.trim().is_empty() && ask.images.is_empty()) && !picked.is_empty() && !ask.sending && self.away.is_none();
                            let mut th = ui.theme();
                            (th.radius, th.control_height_sm, th.font_size_sm) = (16.0, 32.0, 14.0);
                            ui.with_theme(th, |ui| {
                                if ask.sending {
                                    ui.row().size(32, 32).center().children(|ui| drop(ui.spinner()));
                                    return;
                                }
                                let send = ui.button(tr!("送出")).icon(icons::UP).icon_only().small().tooltip(tr!("送出（Enter）"));
                                go |= if ready { send.primary().clicked() } else { send.disabled(true).clicked() };
                            });
                            go &= ready;
                        });
                    });
                });
            });
        });
        if go {
            let agents: Vec<Value> = picked.iter().map(|(a, alias)| json!({ "kind": a.kind, "alias": alias, "account": a.id })).collect();
            let images: Vec<Value> = ask.images.iter().map(|(data, _)| json!({ "data": data, "mime": "image/png" })).collect();
            let rid = ask.id();
            ask.sending = true;
            self.acts.push(Act::Send(json!({ "t": "home_chat", "text": ask.text.trim(), "agents": agents, "rid": rid, "images": images })));
        }
        self.ask = ask;
    }
}

/// Who the question goes to: each account's agent, ticked or not.
fn pick(ui: &mut Ui<'_>, l: Look, who: &cpui::Response, all: &[(&Account, String)], off: &mut Vec<String>, acts: &mut Vec<Act>) {
    ui.popover(who).w(250).children(|ui| {
        ui.column().w_fill().gap(2).children(|ui| {
            if all.is_empty() {
                ui.text(tr!("先登入帳號，才能問 agent")).text_size(13).text_color(l.dim);
                if ui.button(tr!("帳號設定")).small().clicked() {
                    acts.push(Act::Settings(Page::Accounts));
                    ui.close_popover();
                }
            }
            for (a, alias) in all {
                ui.key(&a.id, |ui| {
                    let on = !off.contains(&a.id);
                    let used = a.usage.get("five_hour").copied();
                    let (_, r) = ui.row().w_fill().h(46).px(8).gap(10).items_center().rounded(8).hover(|s| s.bg(l.lit(0.6))).children_with_response(|ui| {
                        ring(ui, l, &a.kind, used, 30.0, 18);
                        ui.column().w(Sizing::FILL).children(|ui| {
                            ui.text(format_args!("@{alias}")).text_size(13).font_semibold().truncate();
                            if !a.name.is_empty() {
                                ui.text(&a.name).text_size(11.5).text_color(l.dim).truncate();
                            }
                        });
                        if on {
                            ui.icon(icons::CHECK).size(14);
                        }
                    });
                    if r.clicked() {
                        if on { off.push(a.id.clone()) } else { off.retain(|x| *x != a.id) }
                    }
                });
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_account_more_of_a_kind_is_numbered_and_one_logged_out_is_left_out() {
        let a = |id: &str, kind: &str, logged_in| Account { id: id.into(), kind: kind.into(), logged_in, ..Default::default() };
        let all = [a("1", "claude", true), a("2", "codex", false), a("3", "claude", true), a("4", "acp", true)];
        assert_eq!(agents(&all).iter().map(|(a, n)| (a.id.as_str(), n.as_str())).collect::<Vec<_>>(), [("1", "claude"), ("3", "claude2")]);
    }

    #[test]
    fn a_question_sent_again_goes_by_the_same_id_until_it_is_changed() {
        let mut q = Ask { text: "a".into(), ..Default::default() };
        let id = q.id();
        q.text = "a ".into();
        assert_eq!(q.id(), id);
        q.text = "b".into();
        assert_ne!(q.id(), id);
    }
}
