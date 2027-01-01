//! Parallel: a card for each agent of a chat, beside each other, each with its own talk and its own
//! box; the box under them all is for everyone. A card's log is the chat's own log (chat.rs) over
//! what is that agent's of the chat, kept under a name of its own: `key`.
use crate::composer::{line_of, picture, queue};
use crate::icons;
use crate::look::{agent, color_of, dot, look, slide, tool, tool_if, Look};
use crate::model::{Chat, Member, Msg, Waiting};
use crate::view::{Act, Window};
use cpui::{Key, Rect, Ui};
use serde_json::{json, Value};
use std::collections::HashMap;

/// Between a chat's panel and the agent whose card it is.
pub const OF: char = '\u{1f}';
/// How wide a card gets, alone and beside others; the least it is read well at; between two; beside
/// the first and the last.
const ALONE: f32 = 760.0;
const WIDE: f32 = 640.0;
const LEAST: f32 = 340.0;
/// The most cards in sight at once.
const SIGHT: usize = 3;
const GAP: f32 = 16.0;
pub const EDGE: f32 = 16.0;

/// What a card's draft, log and place in it are kept under.
pub fn key(panel: &str, member: &str) -> String {
    format!("{panel}{OF}{member}")
}

/// The chat's panel, of a card's or its own.
pub fn real(panel: &str) -> &str {
    panel.split(OF).next().unwrap_or(panel)
}

/// Whose card it is, if it is one.
pub fn whose(panel: &str) -> Option<&str> {
    panel.split_once(OF).map(|p| p.1)
}

/// What a card asks of the daemon is of its chat, and for its agent alone.
pub fn addressed(mut m: Value) -> Value {
    let Some((panel, who)) = m["panel"].as_str().and_then(|p| p.split_once(OF)).map(|(p, w)| (p.to_string(), w.to_string())) else { return m };
    m["panel"] = panel.into();
    match m["t"].as_str().unwrap_or_default() {
        "ws_send" | "ws_rewind" => m["to"] = who.into(),
        "ws_send_now" => m["member"] = who.into(),
        "ws_stop" => (m["t"], m["member"]) = ("ws_stop_agent".into(), who.into()),
        _ => {}
    }
    m
}

/// What is done from a card, but for what goes into its box, is done to its chat.
fn at_home(a: &mut Act) {
    match a {
        Act::Archive { panel, .. } | Act::Recap { panel, .. } | Act::Propose { panel, .. } | Act::Changes { panel, .. } | Act::Discuss { panel, .. } | Act::Doc { panel, .. } | Act::DocWindow { panel, .. } | Act::DocOutside { panel, .. } | Act::DocSave { panel, .. } | Act::FileSave { panel, .. } | Act::File { panel, .. } | Act::Picture { panel, .. } | Act::ChatSettings(panel, _) | Act::AgentSettings(panel, _) => *panel = real(panel).into(),
        _ => {}
    }
}

/// Whether a line of Recursion's own is for an agent: it names it, or nobody (one that left is somebody).
fn noted(m: &Msg, who: &Member, chat: &Chat) -> bool {
    let names = |alias: &str| m.text.match_indices(&format!("@{alias}")).any(|(i, n)| !m.text[i + n.len()..].starts_with(|c: char| c.is_alphanumeric() || "_-.".contains(c)));
    names(&who.alias) || !chat.members.iter().map(|x| &x.alias).chain(chat.former.values()).any(|a| names(a))
}

/// What a card has of its chat: what the agent said and did, and what was said to it.
pub fn of(chat: &Chat, member: &str) -> Chat {
    let Some(who) = chat.members.iter().find(|m| m.id == member) else { return Chat::default() };
    let polled = |m: &Msg| chat.polls.iter().find(|p| p.id == m.poll).is_none_or(|p| p.voters.iter().any(|v| v == member));
    let its = |m: &&Msg| match m.from.as_str() {
        from if from == member => true,
        _ if m.kind == "poll" => polled(m),
        "you" => m.to.is_empty() || m.to.iter().any(|t| t == member),
        "system" | "" => noted(m, who, chat),
        _ => false,
    };
    let mut messages: Vec<Msg> = chat.messages.iter().filter(its).cloned().collect();
    // One it was given late comes after what it was on then.
    messages.sort_by_key(|m| m.after.get(member).map_or((m.seq, 0, 0), |n| (*n, 1, m.seq)));
    let mut former = chat.former.clone();
    former.extend(chat.members.iter().map(|m| (m.id.clone(), m.alias.clone())));
    Chat {
        messages,
        members: vec![who.clone()],
        former,
        older: chat.older,
        loading_older: chat.loading_older,
        polls: chat.polls.clone(),
        threads: chat.threads.clone(),
        ratings: chat.ratings.clone(),
        doubts: chat.doubts.clone(),
        recaps: chat.recaps.clone(),
        first: chat.first,
        active: !who.idle(),
        waiting: chat.held.iter().filter(|h| h.on == member).map(|h| Waiting { msgs: h.msgs.clone(), on: vec![h.on.clone()], given: h.given.clone() }).collect(),
        mode: chat.mode.clone(),
        rev: chat.rev,
        ..Chat::default()
    }
}

/// Where the cards of a chat are, and what of them was seen.
#[derive(Default)]
pub struct Deck {
    /// How far along they are, how far they go, and how wide one is, as last drawn.
    at: f32,
    most: f32,
    wide: f32,
    /// The card to go to; how many times it was; from where to where, on the way.
    aim: Option<String>,
    times: u32,
    way: Option<(f32, f32)>,
    /// Up to which of its answers each agent's card was in sight.
    seen: HashMap<String, u64>,
    places: HashMap<String, Rect>,
    /// The agents whose cards are in sight.
    shown: Vec<String>,
    /// Where each began, as last drawn.
    lay: Vec<(String, f32)>,
    /// Whether the materials were open beside them, and how many frames ago that changed.
    beside: bool,
    keep: u8,
    /// Whose cards there were: one more is gone to.
    had: Vec<String>,
}

impl Deck {
    /// Which card is the first whole one, as a place between two of them.
    fn first(&self) -> f32 {
        self.at / (self.wide + GAP).max(1.0)
    }
}

/// How wide each of `n` cards is: as many as are in sight share the room there is.
fn width(n: usize, room: f32) -> f32 {
    let share = |k: usize| (room - 2.0 * EDGE - (k as f32 - 1.0) * GAP) / k as f32;
    let k = (1..=n.clamp(1, SIGHT)).rev().find(|k| share(*k) >= LEAST).unwrap_or(1);
    share(k).min(if n < 2 { ALONE } else { WIDE }).max(120.0)
}

/// How wide the box for everyone is under one card or two: from the first's edge to the last's.
/// Under more it is as in one conversation.
pub fn under(chat: &Chat, room: f32) -> Option<f32> {
    let n = own(chat).count();
    if !chat.mode.parallel || !(1..SIGHT).contains(&n) {
        return None;
    }
    let wide = width(n, room);
    Some((n as f32 * (wide + GAP) - GAP).min(room - 2.0 * EDGE))
}

/// Those with a card: not one there for a task or a run only.
fn own(chat: &Chat) -> impl Iterator<Item = &Member> {
    chat.members.iter().filter(|m| !m.passing())
}

impl Window {
    /// Whether how its agents work together is chosen in this chat.
    pub fn has_modes(&self, panel: &str, chat: &Chat) -> bool {
        // A task's chat is of its agents alone.
        chat.mode.parallel || own(chat).count() > 1 && self.entry(panel).is_none_or(|e| e.under.is_none())
    }

    /// Among the buttons of the box for everyone: how the agents work together, one icon for each way.
    /// It stays where it is when pressed; in Parallel the arrows between the cards come out beside it.
    pub fn mode_switch(&mut self, ui: &mut Ui<'_>, panel: &str, chat: &Chat) {
        let (l, on) = (look(ui), chat.mode.parallel);
        let shared = tr!("這個專案不在 git 裡，大家會共用同一個資料夾");
        let tip = match (on, chat.mode.shared) {
            (true, true) => format!("{}\n{shared}", tr!("回到 Normal：大家在同一個對話裡")),
            (true, false) => tr!("回到 Normal：大家在同一個對話裡").to_string(),
            _ => tr!("改成 Parallel：每個 agent 一張卡片").to_string(),
        };
        ui.row().rounded(8).when(on, |r| r.bg(l.lit(0.5))).items_center().children(|ui| {
            let icon = if on { icons::COLUMNS } else { icons::CHAT };
            if ui.key("mode", |ui| tool_if(ui, icon, &tip, on, self.away.is_none())).clicked() {
                self.acts.push(Act::Send(json!({ "t": "ws_parallel", "panel": panel, "on": !on })));
            }
            if on {
                self.card_arrows(ui, panel, chat);
            }
        });
    }

    /// To the card before and the one after, dim where there is none out of sight on that side, with a
    /// dot where one there has said something new.
    fn card_arrows(&mut self, ui: &mut Ui<'_>, panel: &str, chat: &Chat) {
        let l = look(ui);
        let Some(deck) = self.decks.get_mut(panel) else { return };
        let all: Vec<&Member> = own(chat).collect();
        let first = deck.first();
        let shown = |m: &&Member| deck.shown.contains(&m.id);
        let (from, end) = (all.iter().position(shown).unwrap_or(0), all.iter().rposition(shown).map_or(all.len(), |i| i + 1));
        let new = |of: &[&Member]| of.iter().any(|m| deck.seen.get(&m.id).is_some_and(|s| m.replied > *s));
        let mut aim = None;
        for (icon, tip, can, new, to) in [
            (icons::PREV, tr!("上一張卡片"), deck.at > 1.0, new(&all[..from]), (first - 0.02).ceil() - 1.0),
            (icons::NEXT, tr!("下一張卡片"), deck.at + 1.0 < deck.most, new(&all[end..]), (first + 0.02).floor() + 1.0),
        ] {
            ui.stack().children(|ui| {
                if tool_if(ui, icon, tip, false, can).clicked() {
                    aim = all.get(to.max(0.0) as usize).map(|m| m.id.clone());
                }
                if new {
                    ui.row().absolute().top(3).right(3).children(|ui| dot(ui, 7.0, l.accent));
                }
            });
        }
        if aim.is_some() {
            deck.aim = aim;
            ui.request_repaint();
        }
    }

    /// An agent's card is closed: it leaves the chat. At once when it is free, as what is closed
    /// lately brings it back; asked first when that stops something.
    fn close_card(&mut self, panel: &str, m: &Member) {
        let gone = json!({ "t": "ws_remove_agent", "panel": panel, "member": m.id });
        let waits = self.model.chats.get(panel).is_some_and(|c| c.held.iter().any(|h| h.on == m.id));
        if m.idle() && m.bg_tasks.is_empty() && !waits {
            self.acts.push(Act::Send(gone));
            self.acts.push(Act::Say(tr!("@{} 已關閉，可以從左上角的「最近關閉」放回來", m.alias)));
        } else {
            self.acts.push(Act::Sure {
                title: tr!("關閉 @{}？", m.alias),
                text: tr!("正在做的事會停下，還在等它的訊息不會送出。之後可以從左上角的「最近關閉」放回來。").into(),
                yes: tr!("關閉").into(),
                then: gone,
            });
        }
    }

    /// The cards, in the middle of the room there is, or slid along where they are more than fit, in all the room between the bar and the box for everyone.
    pub fn deck(&mut self, ui: &mut Ui<'_>, panel: &str) {
        let base = &self.model.chats[panel];
        let who: Vec<Member> = own(base).cloned().collect();
        for m in &who {
            let k = key(panel, &m.id);
            if self.carded.get(&k).is_none_or(|c| c.rev != base.rev) {
                self.carded.insert(k, of(base, &m.id));
            }
        }
        // Of one that left nothing is kept: no message is looked for in its card.
        self.carded.retain(|k, _| real(k) != panel || who.iter().any(|m| whose(k) == Some(&m.id)));
        let mut deck = self.decks.remove(panel).unwrap_or_default();
        if !deck.had.is_empty() {
            deck.aim = who.iter().rfind(|m| !deck.had.contains(&m.id)).map(|m| m.id.clone()).or(deck.aim.take());
        }
        deck.had = who.iter().map(|m| m.id.clone()).collect();
        // A message to go to is in some card: that one is gone to.
        if let Some((at, n)) = self.go.clone().filter(|g| real(&g.0) == panel) {
            let has = |k: &String| self.carded.get(k).is_some_and(|c| c.messages.iter().any(|m| m.seq == n));
            let to = [Some(at), self.card.clone()].into_iter().flatten().chain(who.iter().map(|m| key(panel, &m.id))).find(has);
            deck.aim = to.as_deref().and_then(whose).filter(|w| !deck.shown.iter().any(|s| s == w)).map(str::to_string).or(deck.aim.take());
            self.go = to.map(|k| (k, n));
        }
        // So is one searched for.
        let keys: Vec<String> = who.iter().map(|m| key(panel, &m.id)).collect();
        if let Some(k) = self.find_card(panel, &keys) {
            deck.aim = whose(&k).filter(|w| !deck.shown.iter().any(|s| s == w)).map(str::to_string).or(deck.aim.take());
        }
        // With the materials opened or closed there is room for more or fewer: the one in use stays in sight.
        let open = self.materials.is_some();
        if std::mem::replace(&mut deck.beside, open) != open && deck.aim.is_none() {
            deck.keep = 3;
        }
        if deck.keep > 0 {
            // Which are in sight is known once they are laid out anew.
            deck.keep -= 1;
            ui.request_repaint();
            if deck.keep == 0 && deck.aim.is_none() {
                deck.aim = self.card.as_ref().filter(|k| real(k) == panel).and_then(|k| whose(k)).filter(|w| who.iter().any(|m| m.id == *w) && !deck.shown.iter().any(|s| s == w)).map(str::to_string);
            }
        }
        // What is put in a card's box is to be seen there.
        if let Some(w) = self.card_focus.as_ref().filter(|k| real(k) == panel).and_then(|k| whose(k)).filter(|w| !deck.shown.iter().any(|s| s == w)) {
            deck.aim = Some(w.into());
        }
        // The one in use: what is selected in it, its menus are about.
        let on = ui.pointer().and_then(|(x, y)| deck.places.iter().find(|(_, r)| r.contains(x, y)).map(|(id, _)| key(panel, id)));
        let i = ui.input();
        if i.pressed || i.secondary {
            self.card = on.clone().or(self.card.take());
        }
        let on = on.filter(|_| self.takes_files(panel));
        self.files_over = on.clone().filter(|_| ui.files_hovering());
        if let Some(k) = on.filter(|_| !ui.dropped_files().is_empty()) {
            self.dropped = true;
            let files = ui.dropped_files().to_vec();
            self.take_files(ui, &k, files);
        }
        let all = ui.available_width();
        let wide = width(who.len(), all);
        // However wide the window, no more than those are in sight.
        let room = all.min(SIGHT as f32 * (wide + GAP) - GAP + 2.0 * EDGE);
        let left = ((room - who.len() as f32 * (wide + GAP) + GAP) / 2.0).max(EDGE);
        // Cut off, it holds nothing open: with less room than before, what is as wide as the room was
        // would keep it that wide.
        let area = ui.row().fill().overflow_hidden().justify_center().children(|ui| ui.scroll().flex_row().w(room).h_fill().pl(left).pr(EDGE).py(12).gap(GAP).items_stretch().children_with_response(|ui| {
            for m in &who {
                ui.key(&m.id, |ui| {
                    let r = self.one_card(ui, panel, m, wide);
                    deck.places.insert(m.id.clone(), r);
                });
            }
        }).1);
        // Where they are is known a frame late: one that moved is drawn again.
        let now: Vec<(String, f32)> = who.iter().filter_map(|m| Some((m.id.clone(), deck.places.get(&m.id)?.x))).collect();
        if now != deck.lay {
            deck.lay = now;
            ui.request_repaint();
        }
        deck.places.retain(|id, _| who.iter().any(|m| m.id == *id));
        // Only what of a card is in sight takes a press.
        for r in deck.places.values_mut() {
            let (left, right) = (r.x.max(area.rect().x), r.right().min(area.rect().right()));
            *r = Rect::new(left, r.y, (right - left).max(0.0), r.h);
        }
        (deck.at, deck.most, deck.wide) = (ui.scroll_offset(&area), ui.scroll_metrics(&area).map_or(0.0, |m| m.max_offset()), wide);
        if let Some(i) = deck.aim.take().and_then(|id| who.iter().position(|m| m.id == id)) {
            deck.times += 1;
            // As far as they go with the one just come, which what was drawn before doesn't have.
            let most = (left + who.len() as f32 * (wide + GAP) - GAP + EDGE - room).max(0.0);
            deck.way = Some((deck.at, (i as f32 * (wide + GAP)).min(most)));
        }
        let n = deck.times as f32;
        let part = 1.0 - (n - ui.animate_with("deck", n, slide())).clamp(0.0, 1.0);
        // Moved by hand meanwhile, it stays with the hand.
        if ui.input().scroll != 0.0 || ui.input().scroll_x != 0.0 {
            deck.way = None;
        }
        if let Some((from, to)) = deck.way {
            ui.set_scroll_offset(&area, from + (to - from) * part);
            if part >= 1.0 {
                deck.way = None;
            }
            ui.request_repaint();
        }
        deck.shown = who.iter().enumerate().filter(|(i, _)| {
            let x = left + *i as f32 * (wide + GAP) - deck.at;
            (x + wide).min(room) - x.max(0.0) >= wide * 0.6
        }).map(|(_, m)| m.id.clone()).collect();
        for m in &who {
            let seen = deck.seen.entry(m.id.clone()).or_insert(m.replied);
            if deck.shown.contains(&m.id) {
                *seen = m.replied;
            }
        }
        self.decks.insert(panel.into(), deck);
    }

    fn one_card(&mut self, ui: &mut Ui<'_>, panel: &str, m: &Member, wide: f32) -> Rect {
        let (l, k) = (look(ui), key(panel, &m.id));
        let Some(chat) = self.carded.remove(&k) else { return Rect::default() };
        self.model.chats.insert(k.clone(), chat);
        let before = self.acts.len();
        let (_, r) = ui.column().w(wide).h_fill().rounded(16).border(1, l.line).bg(l.lit(0.22)).overflow_hidden().children_with_response(|ui| {
            let (_, head) = ui.row().w_fill().h(46).pl(16).pr(8).gap(9).items_center().children_with_response(|ui| {
                agent(ui, &m.kind, 22, true);
                ui.text(format_args!("@{}", m.alias)).text_size(13.5).font_semibold().text_color(color_of(&m.id)).truncate();
                ui.row().w_fill().children(|ui| drop(ui.text(m.model_name()).text_size(12.5).text_color(l.dim).truncate()));
                if m.muted {
                    ui.icon(icons::MUTED).size(14).text_color(l.dim);
                }
                if tool(ui, icons::MORE.at(16.0), &tr!("設定 @{}", m.alias), false).clicked() {
                    self.acts.push(Act::AgentSettings(panel.into(), Some(m.id.clone())));
                }
                if tool(ui, icons::CLOSE.at(15.0), &tr!("關閉 @{}", m.alias), false).clicked() {
                    self.close_card(panel, m);
                }
            });
            ui.context_menu(&head).children(|ui| self.member_menu(ui, panel, m));
            ui.column().fill().children(|ui| self.log(ui, &k));
            self.card_box(ui, panel, &k, m, l);
        });
        for a in self.acts.iter_mut().skip(before) {
            at_home(a);
        }
        if let Some(chat) = self.model.chats.remove(&k) {
            self.carded.insert(k, chat);
        }
        r.rect()
    }

    /// A card's own box: what is written in it is for its agent only.
    fn card_box(&mut self, ui: &mut Ui<'_>, panel: &str, k: &str, m: &Member, l: Look) {
        let away = self.away.is_some();
        let mut draft = self.drafts.remove(k).unwrap_or_default();
        let Some(chat) = self.model.chats.remove(k) else { return };
        let composing = !ui.input().preedit.is_empty();
        let enter = ui.input().keys.contains(&Key::Enter) && !ui.input().shift && !composing;
        let back = self.rewinding.as_ref().filter(|r| r.0 == k).map(|r| r.1.clone());
        let typing = ui.local("typing", || false);
        let mut go = false;
        ui.column().w_fill().px(10).pb(10).gap(6).children(|ui| {
            line_of(ui, &mut self.acts, l, &chat, k);
            queue(ui, &mut self.acts, l, &chat, k);
            if let Some(id) = &back {
                let base = &self.model.chats[panel].messages;
                let from = base.iter().find(|m| m.id == *id).map_or(0, |m| m.seq);
                let n = base.iter().filter(|m| m.seq > from && m.kind == "text").count();
                ui.row().w_fill().px(10).py(6).gap(8).items_center().rounded(8).border(1, l.err.alpha(0.5)).children(|ui| {
                    ui.text(tr!("從這則重新開始：整個聊天裡這則和之後的 {n} 則都會刪除，包括其他 agent 的")).text_size(12).text_color(l.dim).w_fill();
                    if tool(ui, icons::CLOSE, tr!("取消 rewind（Esc）"), false).clicked() {
                        self.acts.push(Act::Rewind(None));
                    }
                });
            }
            let coming = crate::quote::coming(ui, panel, self.files_over.as_deref() == Some(k));
            let (edge, typed) = if coming { (l.accent, l.accent) } else { (l.line, l.line_strong) };
            let (_, whole) = ui.column().w_fill().rounded(12).bg(l.field).border(1, edge).focus_within(|s| s.border(1, typed)).px(6).py(5).gap(4).children_with_response(|ui| {
                self.with_it(ui, k, &mut draft, l);
                // Before the box, which would let go of the keyboard with it.
                if typing && !composing && back.is_some() && ui.take_key(Key::Escape) {
                    self.acts.push(Act::Rewind(None));
                } else if typing && !composing && !away && !m.idle() && ui.take_key(Key::Escape) {
                    self.acts.push(Act::Send(json!({ "t": "ws_stop", "panel": k })));
                }
                ui.row().w_fill().gap(6).items_end().children(|ui| {
                    let input = ui.row().w_fill().pl(7).py(5).children(|ui| {
                        let mut th = ui.theme().with_font_size(14);
                        th.muted_foreground = l.dim2;
                        ui.with_theme(th, |ui| ui.text_input(&mut draft.text).placeholder(tr!("只對 @{} 說", m.alias)).unframed().w_fill().multiline(1).max_rows(8).response())
                    });
                    if self.card_focus.take_if(|c| c == k).is_some() {
                        ui.focus(&input);
                        let end = draft.text.len();
                        ui.select_text(&input, end..end);
                    }
                    let now = input.focused();
                    ui.local_mut("typing", || false, |t| *t = now);
                    if input.pasted() && !away {
                        if let Some(png) = ui.clipboard_image().map(|i| i.into_png()) {
                            self.acts.push(Act::Send(picture(k, &png)));
                        }
                    }
                    if enter && input.changed() {
                        if let Some(at) = ui.text_selection(&input).map(|s| s.range().start).filter(|&at| at > 0 && draft.text.as_bytes().get(at - 1) == Some(&b'\n')) {
                            draft.text.remove(at - 1);
                            go = true;
                        }
                    }
                    if draft.ready() || self.files_coming(k) > 0 {
                        let mut th = ui.theme();
                        (th.radius, th.control_height_sm, th.font_size_sm) = (14.0, 28.0, 13.0);
                        ui.with_theme(th, |ui| go |= ui.button(tr!("送出")).icon(icons::UP).icon_only().small().primary().disabled(away).tooltip(tr!("送出（Enter）")).clicked());
                    }
                });
            });
            let mut target = ui.drop_target::<crate::quote::Carried>(&whole);
            if target.payload().is_some_and(|c| c.panel == panel) {
                if let Some(c) = target.drop() {
                    self.acts.push(Act::Quoted { panel: k.into(), what: c.what });
                }
            }
            if whole.clicked() {
                self.card_focus = Some(k.into());
                ui.request_repaint();
            }
        });
        if go && !away && (draft.ready() || self.files_coming(k) > 0) {
            let from = back.and_then(|_| self.rewinding.take()).map(|r| r.1);
            if from.is_some() {
                self.held = None;
            }
            if let Some(base) = self.model.chats.remove(panel) {
                self.send_draft(k, std::mem::take(&mut draft), from, &base);
                self.model.chats.insert(panel.into(), base);
            }
        }
        self.drafts.insert(k.into(), draft);
        self.model.chats.insert(k.into(), chat);
    }

    /// The keyboard goes to the box a panel or a card has.
    pub fn to_box(&mut self, panel: &str) {
        if whose(panel).is_some() {
            self.card_focus = Some(panel.into());
        } else {
            self.mention.focus = true;
        }
    }

    /// A chat let go of: what was worked out of it too.
    pub fn no_cards(&mut self, panel: &str) {
        self.carded.retain(|k, _| real(k) != panel);
        self.lines.retain(|k, _| real(k) != panel);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cpui_test::{Harness, Role, Setup};
    use std::path::PathBuf;

    const NAMES: [(&str, &str, &str, &str); 6] = [("a", "claude2", "claude", "claude-opus-5-6"), ("b", "codex-astra-6-3", "codex", "gpt-6.3-astra"), ("c", "claude-review", "claude", "claude-sonnet-5-6"), ("d", "codex-ui", "codex", "gpt-6.3-astra"), ("e", "qwen-local", "acp", "qwen3-coder"), ("f", "claude-docs", "claude", "claude-haiku-5-5")];

    fn msg(seq: u64, from: &str, text: &str) -> Value {
        json!({ "id": format!("m{seq}"), "seq": seq, "ts": 1_766_000_000_000u64 + seq * 1000, "from": from, "kind": "text", "text": text, "turn": from != "you", "parallel": true })
    }
    fn only(mut m: Value, to: &str) -> Value {
        m["to"] = json!([to]);
        m
    }
    fn members(n: usize) -> Vec<Value> {
        NAMES[..n].iter().map(|(id, alias, kind, model)| json!({ "id": id, "alias": alias, "kind": kind, "model": model, "status": "idle", "replied": 1 })).collect()
    }
    fn talk() -> Vec<Value> {
        vec![
            msg(1, "you", "幫我設計一個新的 Landing Page"),
            msg(2, "a", "我會從**使用情境**切入，讓人先看到自己的麻煩。\n\n- 開場一句：「還在貼兩次嗎？」\n- 接著示範一次送出、兩邊回覆\n- 最後才講安裝"),
            msg(3, "b", "我建議讓訪客**直接試用**，不用先讀介紹。\n\n| 做法 | 要多久 |\n|---|---|\n| 互動原型 | 兩天 |\n| 影片 | 五天 |"),
            json!({ "id": "doc", "seq": 4, "ts": 1_766_000_004_000u64, "from": "b", "kind": "doc", "doc": "d", "title": "互動原型" }),
            msg(5, "c", "兩種都可行，但先確認一件事：**訪客知道什麼是 agent 嗎？**\n\n```rust\nfn a_rather_long_name_of_a_function(with: &str, many: usize, things: Vec<String>) -> Option<String> { None }\n```"),
            only(msg(6, "you", "輸入框再大一點"), "b"),
            msg(7, "b", "好，我把它放到第一屏最上面。"),
        ]
    }
    fn chat(n: usize, size: (u32, u32), on: bool, messages: Vec<Value>) -> Harness<Window> {
        let mut w = Window::new(PathBuf::new(), true);
        w.model.apply(json!({ "t": "state", "state": { "panels": { "p": { "kind": "workspace", "title": "dev" } }, "sessions": [{ "id": "s", "name": "Recursion", "windows": [{ "id": "w", "root": { "panel": "p" } }] }] } }));
        w.model.apply(json!({ "t": "ws_state", "panel": "p", "ws": { "members": members(n), "messages": messages, "mode": { "parallel": on } } }));
        w.away = None;
        w.prefs.side_open = false;
        w.open = Some("p".into());
        w.tabs = vec!["p".into()];
        let mut h = Harness::with(Setup::new().size(size.0, size.1).theme(crate::look::theme(crate::look::palette("default-dark").unwrap())), w);
        h.settle();
        h
    }
    fn sent(h: &Harness<Window>, t: &str) -> Vec<Value> {
        h.app.sent.borrow().iter().filter(|m| m["t"] == t).cloned().collect()
    }
    fn picture(h: &mut Harness<Window>, name: &str) {
        h.settle();
        if std::env::var_os("CPUI_UPDATE_SNAPSHOTS").is_some() {
            h.assert_snapshot(name);
        }
    }
    fn label(h: &Harness<Window>, words: &str) -> Rect {
        h.all(Role::Label).iter().find(|x| x.name() == Some(words)).unwrap_or_else(|| panic!("{words}")).rect()
    }
    fn press(h: &mut Harness<Window>, r: Rect) {
        h.click_at((r.x + r.w / 2.0, r.y + r.h / 2.0));
        h.settle();
    }
    /// Into the box of a card in sight.
    fn write(h: &mut Harness<Window>, member: &str, words: &str) {
        h.app.card_focus = Some(key("p", member));
        h.settle();
        h.type_text(words);
        h.settle();
    }

    #[test]
    fn a_card_has_what_is_its_agents_and_nothing_of_the_others() {
        let mut w = Window::new(PathBuf::new(), true);
        let mut all = talk();
        // Given to a late, after it had said #2 and before what follows.
        let mut late = msg(8, "you", "各給我一版文案");
        late["after"] = json!({ "a": 1 });
        all.push(late);
        all.push(json!({ "id": "n1", "seq": 9, "from": "system", "kind": "text", "text": "@claude2 連不上" }));
        all.push(json!({ "id": "n2", "seq": 10, "from": "system", "kind": "text", "text": "改了名字" }));
        w.model.apply(json!({ "t": "ws_state", "panel": "p", "ws": { "members": members(3), "messages": all, "mode": { "parallel": true } }, "round": { "active": true, "waiting": [], "cards": [{ "on": "b", "msgs": ["m8"], "given": ["m8"] }] } }));
        let seqs = |who: &str| of(&w.model.chats["p"], who).messages.iter().map(|m| m.seq).collect::<Vec<_>>();
        assert_eq!(seqs("a"), [1, 8, 2, 9, 10]);
        assert_eq!(seqs("b"), [1, 3, 4, 6, 7, 8, 10], "said to it alone, and to all");
        assert_eq!(seqs("c"), [1, 5, 8, 10]);
        let b = of(&w.model.chats["p"], "b");
        assert_eq!((b.waiting.len(), b.waiting[0].given.len(), b.name("a")), (1, 1, "claude2"));
        assert!(of(&w.model.chats["p"], "a").waiting.is_empty());
    }

    #[test]
    fn what_a_card_asks_is_for_its_agent_alone() {
        let k = key("p", "a");
        let to = |t: &str| addressed(json!({ "t": t, "panel": k }));
        assert_eq!(to("ws_send"), json!({ "t": "ws_send", "panel": "p", "to": "a" }));
        assert_eq!(to("ws_stop"), json!({ "t": "ws_stop_agent", "panel": "p", "member": "a" }));
        assert_eq!(to("ws_send_now"), json!({ "t": "ws_send_now", "panel": "p", "member": "a" }));
        assert_eq!(to("msg_rate"), json!({ "t": "msg_rate", "panel": "p" }));
        assert_eq!(addressed(json!({ "t": "ws_send", "panel": "p" })), json!({ "t": "ws_send", "panel": "p" }));
    }

    #[test]
    fn each_box_is_for_its_agent_and_the_one_below_for_all() {
        let mut h = chat(3, (1280, 820), true, talk());
        picture(&mut h, "cards-3");
        write(&mut h, "b", "再大一點");
        assert_eq!(h.app.drafts[&key("p", "b")].text, "再大一點");
        assert!(h.app.drafts.get("p").is_none_or(|d| d.text.is_empty()), "not in the box for all");
        picture(&mut h, "cards-typing");
        h.key(Key::Enter);
        h.settle();
        let s = sent(&h, "ws_send");
        assert_eq!((s.len(), &s[0]["text"], &s[0]["to"], &s[0]["panel"]), (1, &json!("再大一點"), &json!("b"), &json!("p")));
        assert!(h.app.drafts[&key("p", "b")].text.is_empty());
        // It is in the chat: nothing to give back.
        h.app.got(json!({ "t": "ws_msg", "panel": "p", "msg": only(msg(8, "you", "再大一點"), "b") }));
        assert!(h.app.on_way.is_empty());
        h.app.mention.focus = true;
        h.settle();
        h.type_text("大家好");
        h.settle();
        h.key(Key::Enter);
        h.settle();
        let s = sent(&h, "ws_send");
        assert_eq!((s.len(), &s[1]["text"], s[1].get("to")), (2, &json!("大家好"), None));
    }

    #[test]
    fn what_is_refused_or_taken_back_is_in_the_box_it_came_from() {
        let mut h = chat(2, (1280, 820), true, talk());
        write(&mut h, "b", "一");
        h.key(Key::Enter);
        h.settle();
        h.app.got(json!({ "t": "error", "msg": "no" }));
        h.settle();
        h.app.got(json!({ "t": "ws_unqueued", "panel": "p", "msg": only(msg(9, "you", "二"), "a") }));
        assert_eq!(h.app.drafts[&key("p", "a")].text, "二");
        h.app.got(json!({ "t": "ws_unqueued", "panel": "p", "msg": msg(10, "you", "三") }));
        assert_eq!(h.app.drafts["p"].text, "三");
        // In one conversation again, it has to say who it is for.
        h.app.got(json!({ "t": "ws_mode", "panel": "p", "mode": { "parallel": false } }));
        h.app.drafts.clear();
        h.app.got(json!({ "t": "ws_unqueued", "panel": "p", "msg": only(msg(11, "you", "四"), "a") }));
        assert_eq!(h.app.drafts["p"].text, "@claude2 四");
    }

    #[test]
    fn a_file_goes_to_the_box_that_asked_for_it() {
        let mut h = chat(2, (1280, 820), true, talk());
        for p in [key("p", "a"), "p".to_string()] {
            h.app.acts.push(Act::Send(json!({ "t": "files_grant", "panel": p, "paths": ["/x"] })));
        }
        h.settle();
        assert!(sent(&h, "files_grant").iter().all(|m| m["panel"] == "p"));
        h.app.got(json!({ "t": "files_granted", "panel": "p", "paths": ["/one"] }));
        h.app.got(json!({ "t": "files_granted", "panel": "p", "paths": ["/two"] }));
        assert_eq!((&h.app.drafts[&key("p", "a")].files[..], &h.app.drafts["p"].files[..]), (&["/one".to_string()][..], &["/two".to_string()][..]));
    }

    #[test]
    fn cards_out_of_sight_are_slid_to_and_say_what_is_new() {
        let mut h = chat(6, (1280, 820), true, talk());
        assert_eq!(h.app.decks["p"].shown, ["a", "b", "c"]);
        h.app.got(json!({ "t": "ws_msg", "panel": "p", "msg": msg(8, "f", "文件寫好了。") }));
        let mut f = members(6)[5].clone();
        f["replied"] = 8.into();
        h.app.got(json!({ "t": "ws_member", "panel": "p", "member": f }));
        h.settle();
        assert_eq!(h.app.decks["p"].seen["f"], 1);
        picture(&mut h, "cards-6");
        h.app.prefs.theme = "default-dark".into();
        picture(&mut h, "cards-dark");
        h.click(Role::Button, "下一張卡片");
        h.settle();
        assert_eq!(h.app.decks["p"].shown, ["b", "c", "d"]);
        assert!((h.app.decks["p"].at - (width(6, 1280.0) + GAP)).abs() < 1.0, "{}", h.app.decks["p"].at);
        h.click(Role::Button, "上一張卡片");
        h.settle();
        assert!(h.app.decks["p"].at < 1.0);
        h.app.decks.get_mut("p").unwrap().aim = Some("f".into());
        h.settle();
        let d = &h.app.decks["p"];
        assert!(d.shown.contains(&"f".to_string()) && (d.at - d.most).abs() < 1.0);
        assert_eq!(d.seen["f"], 8, "seen now");
        picture(&mut h, "cards-6-end");
        // A message is gone to in the card that has it.
        h.app.go = Some(("p".into(), 2));
        h.settle();
        assert!(h.app.decks["p"].shown.contains(&"a".to_string()));
    }

    #[test]
    fn a_narrow_window_has_a_card_as_wide_as_it() {
        let mut h = chat(2, (400, 640), true, talk());
        picture(&mut h, "cards-narrow");
        assert!(h.app.decks["p"].wide <= 400.0 - 2.0 * EDGE + 0.5);
        assert_eq!(h.app.decks["p"].shown, ["a"]);
    }

    #[test]
    fn the_buttons_of_the_box_stay_in_it_however_narrow() {
        for n in [2, 3, 6] {
            for on in [false, true] {
                for w in [300, 340, 400, 460, 520, 600, 680, 760, 900, 1280] {
                    let h = chat(n, (w, 640), on, talk());
                    let send = h.find(Role::Button, "送出").unwrap().rect();
                    assert!(send.right() <= w as f32 - EDGE - 6.0, "{n} {on} {w}: {send:?}");
                    let row: Vec<Rect> = h.all(Role::Button).iter().map(|b| b.rect()).filter(|r| (r.y + r.h / 2.0 - send.y - send.h / 2.0).abs() < 4.0 && r.w > 1.0).collect();
                    for (i, a) in row.iter().enumerate() {
                        assert!(row[i + 1..].iter().all(|b| a.right() <= b.x + 0.5 || b.right() <= a.x + 0.5), "{n} {on} {w}: {row:?}");
                    }
                    assert_eq!(h.find(Role::Button, "下一張卡片").is_some(), on, "{n} {on} {w}");
                }
            }
        }
    }

    #[test]
    fn few_cards_are_wide_and_in_the_middle_and_three_at_most_are_in_sight() {
        for (room, n, wide) in [(1600.0, 1, 760.0), (1600.0, 2, 640.0), (1600.0, 3, 512.0), (1600.0, 6, 512.0), (1280.0, 3, 405.3), (900.0, 3, 426.0), (400.0, 2, 368.0), (2560.0, 5, 640.0)] {
            assert!((width(n, room) - wide).abs() < 0.2, "{room} {n}: {}", width(n, room));
        }
        for size in [1500, 2560] {
            for n in 1..=6 {
                let mut h = chat(n, (size, 820), true, talk());
                let d = &h.app.decks["p"];
                let seen: Vec<Rect> = d.places.values().filter(|r| r.w > 1.0).copied().collect();
                let (first, last) = (seen.iter().map(|r| r.x).fold(f32::MAX, f32::min), seen.iter().map(|r| r.right()).fold(0.0, f32::max));
                assert_eq!((d.shown.len(), d.most > 1.0), (n.min(3), n > 3), "{size} {n}");
                if n < 4 {
                    assert!((first - (size as f32 - last)).abs() < 1.5, "{size} {n}: {first} {last}");
                }
                let everyone = under(&h.app.model.chats["p"], size as f32);
                assert_eq!(everyone.is_some(), n < 3);
                if let Some(w) = everyone {
                    assert!((w - (last - first)).abs() < 1.5, "{size} {n}: {w}");
                }
                picture(&mut h, &format!("cards-few-{size}-{n}"));
            }
        }
    }

    #[test]
    fn a_card_is_added_and_gone_to_and_closed_alone() {
        let mut h = chat(4, (1280, 820), true, talk());
        h.app.model.accounts = Some(serde_json::from_value(json!([{ "id": "x", "kind": "claude", "logged_in": true }])).unwrap());
        h.settle();
        let at = label(&h, "everyone（4 位）");
        press(&mut h, at);
        let at = label(&h, "Agent");
        press(&mut h, at);
        picture(&mut h, "cards-add");
        let at = label(&h, "Claude");
        press(&mut h, at);
        assert_eq!((sent(&h, "ws_add_agent")[0]["panel"].clone(), sent(&h, "ws_add_agent")[0]["kind"].clone()), (json!("p"), json!("claude")));
        h.key(Key::Escape);
        h.app.got(json!({ "t": "ws_member", "panel": "p", "member": members(5)[4] }));
        h.settle();
        assert!(h.app.decks["p"].shown.contains(&"e".to_string()), "{:?}", h.app.decks["p"].shown);
        // One that is free goes at once, and the cards left are in the middle.
        h.click(Role::Button, "關閉 @qwen-local");
        h.settle();
        assert_eq!(sent(&h, "ws_remove_agent"), [json!({ "t": "ws_remove_agent", "panel": "p", "member": "e" })]);
        for m in ["e", "d", "c"] {
            h.app.got(json!({ "t": "ws_member_removed", "panel": "p", "member": m }));
        }
        h.app.got(json!({ "t": "ws_msg", "panel": "p", "msg": { "id": "l", "seq": 8, "ts": 1, "from": "system", "kind": "system", "text": "@claude-review 離開了群聊" } }));
        h.settle();
        assert_eq!((h.app.decks["p"].shown.len(), h.app.decks["p"].at), (2, 0.0));
        let (a, b) = (h.app.decks["p"].places["a"], h.app.decks["p"].places["b"]);
        assert!((a.x - (1280.0 - b.right())).abs() < 1.5 && a.w > 600.0, "{a:?} {b:?}");
        // Files over a card are for it, and its box alone says so.
        h.move_to((b.x + 50.0, b.y + 200.0));
        h.ctx.input.file_hover = true;
        h.settle();
        if std::env::var_os("CPUI_UPDATE_SNAPSHOTS").is_some() {
            h.assert_snapshot("files-over-card");
        }
        h.ctx.input.file_hover = false;
        assert!(h.app.carded.len() == 2 && h.app.carded.values().all(|c| c.messages.iter().all(|m| m.id != "l")), "said of another");
        // One at work is asked about first.
        let mut a = members(1)[0].clone();
        a["status"] = "thinking".into();
        h.app.got(json!({ "t": "ws_member", "panel": "p", "member": a }));
        for _ in 0..5 {
            h.frame();
        }
        h.click(Role::Button, "關閉 @claude2");
        h.settle();
        assert_eq!(sent(&h, "ws_remove_agent").len(), 1);
        assert!(h.find(Role::Button, "取消").is_some());
        picture(&mut h, "cards-close");
        // Others have that name too: the one beside "取消".
        let no = h.find(Role::Button, "取消").unwrap().rect();
        let at = h.all(Role::Button).iter().filter(|b| b.name() == Some("關閉")).map(|b| b.rect()).find(|r| (r.y - no.y).abs() < 2.0).unwrap();
        press(&mut h, at);
        assert_eq!(sent(&h, "ws_remove_agent")[1]["member"], "a");
    }

    #[test]
    fn the_box_for_everyone_says_everyone_whatever_it_quotes() {
        let text = "> ↩#2 @claude2\n\n你們覺得呢";
        for on in [false, true] {
            let h = chat(2, (1280, 820), on, talk());
            let c = &h.app.model.chats["p"];
            assert_eq!((c.to(text).0.len(), c.to(text).1), if on { (2, true) } else { (1, false) });
            assert_eq!(c.to(&format!("{text} @claude2")).0.len(), 1);
        }
    }

    #[test]
    fn with_a_master_what_is_quoted_goes_to_it_unless_another_is_named() {
        let mut h = chat(2, (1280, 820), false, talk());
        let c = h.app.model.chats.get_mut("p").unwrap();
        let ids: Vec<String> = c.members.iter().map(|m| m.id.clone()).collect();
        let text = "> ↩#2 @claude2\n\n你來接手";
        let was = c.to(text).0[0].id.clone();
        let other = ids.iter().find(|i| **i != was).unwrap().clone();
        c.master = Some(other.clone());
        assert_eq!(c.to(text).0.iter().map(|m| &m.id).collect::<Vec<_>>(), [&other]);
        let named = format!("{text} @{}", c.members.iter().find(|m| m.id == was).unwrap().alias);
        assert_eq!(c.to(&named).0.iter().map(|m| &m.id).collect::<Vec<_>>(), [&was]);
    }

    #[test]
    fn with_less_room_than_before_the_cards_stay_in_the_window() {
        let mut h = chat(3, (1500, 800), true, talk());
        let arrow = |h: &Harness<Window>| h.find(Role::Button, "下一張卡片").map(|b| b.rect()).filter(|_| h.app.decks["p"].most > 1.0);
        assert!(arrow(&h).is_none(), "all in sight: nowhere to go");
        let inside = |h: &Harness<Window>, wide: f32| {
            let r = arrow(h).expect("the arrows, now that one is out of sight");
            assert!(r.right() <= wide, "{r:?} of {wide}");
            let r = h.find(Role::Button, "素材").map(|b| b.rect());
            assert!(r.is_none_or(|r| r.right() <= wide), "{r:?} of {wide}");
        };
        // The bar at the side opened, then the window made smaller, then as it was.
        h.app.prefs.side_open = true;
        h.settle();
        h.resize(1200, 800);
        h.settle();
        inside(&h, 1200.0);
        picture(&mut h, "parallel_less_room");
        h.click(Role::Button, "下一張卡片");
        h.settle();
        inside(&h, 1200.0);
        h.app.prefs.side_open = false;
        h.resize(1500, 800);
        h.settle();
        assert!(arrow(&h).is_none());
        h.resize(900, 800);
        h.settle();
        inside(&h, 900.0);
    }

    #[test]
    fn the_card_of_what_is_searched_for_is_seen_beside_the_materials() {
        let mut wrong = vec![];
        for (size, side, wide) in [(1250, true, 280.0), (1250, true, 380.0), (1250, true, 640.0), (1250, false, 640.0), (1500, true, 380.0), (900, true, 380.0), (1900, false, 720.0)] {
            let mut all: Vec<Value> = (1..61).map(|i| msg(i, ["a", "b", "c"][i as usize % 3], "別的話")).collect();
            for (i, words) in [(12, "甲的捲軸"), (13, "乙的捲軸"), (14, "丙的捲軸")] {
                all[i as usize - 1] = msg(i, ["a", "b", "c"][i as usize % 3], words);
            }
            let mut h = chat(3, (size, 800), true, all);
            h.app.prefs.side_open = side;
            h.app.prefs.materials = wide;
            h.settle();
            h.app.materials = Some(crate::materials::Tab::Find);
            h.app.find.want.query = "捲軸".into();
            let hits: Vec<Value> = (12..15u64).map(|i| json!({ "id": format!("m{i}"), "seq": i, "ts": 1, "from": (["a", "b", "c"][i as usize % 3]), "kind": "text", "text": "捲軸" })).collect();
            h.app.model.apply(json!({ "t": "ws_found", "panel": "p", "query": "捲軸", "tools": false, "n": 3, "hits": hits }));
            h.settle();
            for (n, words) in ["丙的捲軸", "乙的捲軸", "甲的捲軸", "丙的捲軸"].into_iter().enumerate() {
                h.click(Role::Button, "上一個");
                h.settle();
                let r = h.all(Role::Label).iter().find(|e| e.name().is_some_and(|x| x.contains(words))).map(|e| e.rect());
                let id = ["c", "b", "a", "c"][n];
                let card = h.app.decks["p"].places[id];
                let (left, right) = (if side { 285.0 } else { 0.0 }, h.app.mat.left());
                if n == 0 {
                    picture(&mut h, &format!("find_third_{size}_{side}_{wide}"));
                }
                if !(r.is_some_and(|r| r.x >= left && r.x + 60.0 <= right && (60.0..740.0).contains(&r.y)) && card.x >= left && card.right() <= right + 1.0 && card.w > 250.0) {
                    wrong.push(format!("{size} {side} {wide}, {words}: {r:?} in {card:?}, room {left}..{right}"));
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn the_card_in_use_stays_in_sight_when_the_materials_open() {
        let mut h = chat(3, (1300, 800), true, talk());
        let third = |h: &Harness<Window>| h.app.decks["p"].places["c"];
        let r = third(&h);
        h.click_at((r.x + 100.0, r.y + 300.0));
        h.settle();
        h.app.materials = Some(crate::materials::Tab::All);
        h.settle();
        let (r, left) = (third(&h), h.app.mat.left());
        assert!(r.w > 300.0 && r.right() <= left + 1.0, "{r:?}, the materials from {left}");
        picture(&mut h, "parallel_materials");
        h.app.materials = None;
        h.settle();
        assert!(third(&h).w > 300.0 && third(&h).right() <= 1300.0);
    }

    #[test]
    fn what_is_searched_for_is_gone_to_in_its_card() {
        let hit = |seq: u64, from: &str| json!({ "id": format!("m{seq}"), "seq": seq, "ts": 1_790_000_000_000u64, "from": from, "kind": "text", "text": "捲軸" });
        let line = |seq: u64, from: &str, text: &str| json!({ "id": format!("m{seq}"), "seq": seq, "from": from, "kind": "text", "text": text, "turn": true });
        let all: Vec<Value> = (100..160).map(|i| line(i, if i % 2 == 0 { "a" } else { "b" }, if i == 111 { "這裡的捲軸" } else { "別的話" })).collect();
        let mut w = Window::new(Default::default(), true);
        w.model.apply(json!({ "t": "state", "state": { "panels": { "p": { "kind": "workspace", "title": "dev" } }, "sessions": [{ "id": "s", "name": "Recursion", "windows": [{ "id": "w", "root": { "panel": "p" } }] }] } }));
        w.model.apply(json!({ "t": "ws_state", "panel": "p", "ws": { "members": [{ "id": "a", "alias": "claude", "status": "idle" }, { "id": "b", "alias": "codex", "status": "idle" }], "messages": all, "older": 99, "mode": { "parallel": true } } }));
        (w.away, w.open, w.tabs) = (None, Some("p".into()), vec!["p".into()]);
        let mut h = Harness::with(Setup::new().size(1500, 800), w);
        h.settle();
        h.app.materials = Some(crate::materials::Tab::Find);
        h.app.find.want.query = "捲軸".into();
        h.app.model.apply(json!({ "t": "ws_found", "panel": "p", "query": "捲軸", "tools": false, "n": 2, "hits": [hit(20, "a"), hit(111, "b")] }));
        h.settle();
        h.click(Role::Button, "上一個");
        h.settle();
        let seen = |h: &Harness<Window>, t: &str| h.all(Role::Label).iter().any(|e| e.name().is_some_and(|n| n.contains(t)) && (60.0..740.0).contains(&e.rect().y) && e.rect().x < 1100.0);
        assert!(h.app.find.jump.is_none() && seen(&h, "這裡的捲軸"));
        if std::env::var_os("CPUI_UPDATE_SNAPSHOTS").is_some() {
            h.assert_snapshot("find_parallel");
        }
        h.click(Role::Button, "上一個");
        h.settle();
        assert!(h.app.sent.borrow().iter().any(|m| m["t"] == "ws_messages" && m["panel"] == "p"), "whoever asked first");
        let old: Vec<Value> = (1..100).map(|i| line(i, "a", if i == 20 { "更早的捲軸" } else { "舊話" })).collect();
        h.app.model.apply(json!({ "t": "ws_older", "panel": "p", "messages": old, "older": 0 }));
        h.settle();
        let at: Vec<Rect> = h.all(Role::Label).iter().filter(|e| e.name().is_some_and(|n| n.contains("更早的捲軸"))).map(|e| e.rect()).collect();
        assert!(h.app.find.jump.is_none() && seen(&h, "更早的捲軸"), "{at:?} {:?}", h.app.find.jump.is_some());
    }

    #[test]
    fn what_the_map_goes_to_is_marked_in_whichever_card_it_is() {
        let all: Vec<Value> = (1..61).map(|i| msg(i, if i % 2 == 0 { "a" } else { "b" }, &format!("第 {i} 句\n\n別的話"))).collect();
        let mut h = chat(2, (1500, 800), true, all);
        h.settle();
        h.app.materials = Some(crate::materials::Tab::Map);
        h.settle();
        let used = h.app.card.clone();
        for n in [11u64, 20, 31] {
            let points: Vec<Value> = [1, n, n + 1].iter().map(|i| json!({ "id": format!("m{i}"), "seq": i, "ts": 1, "text": format!("那件 {i}") })).collect();
            h.app.model.apply(json!({ "t": "ws_map", "panel": "p", "points": points }));
            h.settle();
            h.click(Role::Label, &format!("那件 {n}"));
            h.settle();
            let (left, words) = (h.app.mat.left(), format!("第 {n} 句"));
            let r = h.all(Role::Label).iter().find(|e| e.name().is_some_and(|x| x.contains(&words))).map(|e| e.rect());
            assert!(r.is_some_and(|r| r.x < left && (60.0..760.0).contains(&r.y)), "{n}: {r:?}");
            assert_eq!((h.app.mat.map.line(&h.app.model.maps["p"]), h.app.find.jump.is_none()), (Some(n), true));
            assert_eq!(h.app.card, used, "whom one writes to stays");
        }
    }

    #[test]
    fn one_conversation_says_where_it_was_in_parallel() {
        let lines = |h: &Harness<Window>| h.app.lines["p"].1.iter().filter_map(|r| match r { crate::chat::Row::Mode { at, on } => Some((*at, *on)), _ => None }).collect::<Vec<_>>();
        let mut h = chat(3, (1280, 820), false, talk());
        assert!(lines(&h).is_empty());
        let mut past = |past: Value| {
            h.app.got(json!({ "t": "ws_mode", "panel": "p", "mode": { "parallel": false, "past": past } }));
            h.settle();
            lines(&h)
        };
        assert_eq!(past(json!([[6, 7]])), [(5, true), (7, false)]);
        // Nothing said in it, or between two: no lines for that.
        assert_eq!(past(json!([[3, 5], [6, 6], [8, 9]])), [(2, true), (6, false)]);
        assert_eq!(past(json!([[2, 5], [7, 7]])), [(1, true), (5, false), (6, true), (7, false)]);
        past(json!([[6, 6]]));
        picture(&mut h, "cards-lines");
        // None in the cards.
        h.app.got(json!({ "t": "ws_mode", "panel": "p", "mode": { "parallel": true, "past": [[6, 6]] } }));
        h.settle();
        assert!(h.app.lines.iter().filter(|(k, _)| whose(k).is_some()).all(|(_, l)| l.1.iter().all(|r| !matches!(r, crate::chat::Row::Mode { .. }))));
    }

    #[test]
    fn an_answer_that_is_over_does_not_turn_again_when_its_agent_is_asked_anew() {
        for on in [false, true] {
            // Tall: all of it is in sight.
            let mut h = chat(2, (1280, 1800), on, talk());
            let ends = |h: &Harness<Window>| h.all(Role::Button).iter().filter(|b| b.name() == Some("重新回答")).count();
            let all = ends(&h);
            let mut at_work = |h: &mut Harness<Window>, since: u64| {
                let mut b = members(2)[1].clone();
                (b["status"], b["busy_at"]) = ("thinking".into(), (1_766_000_000_000u64 + since).into());
                h.app.got(json!({ "t": "ws_member", "panel": "p", "member": b }));
                for _ in 0..4 {
                    h.frame();
                }
            };
            // Its last turn is the one it is on: not over, so nothing is done with it yet.
            at_work(&mut h, 6_500);
            assert_eq!(ends(&h), all - 1);
            // It went to work after that one, and has said nothing yet.
            at_work(&mut h, 60_000);
            if std::env::var_os("CPUI_UPDATE_SNAPSHOTS").is_some() {
                h.assert_snapshot(&format!("asked-anew-{on}"));
            }
            assert_eq!(ends(&h), all);
        }
    }

    #[test]
    fn it_is_switched_by_one_icon_that_stays_put() {
        let mut h = chat(3, (1280, 820), false, talk());
        picture(&mut h, "cards-normal");
        let c = &h.app.model.chats["p"];
        let said = |text: &str, to: &str| c.said(&serde_json::from_value(only(msg(9, "you", text), to)).unwrap()).to_string();
        assert_eq!(said("再大一點", "b"), "@codex-astra-6-3 再大一點");
        assert_eq!(said("@codex-astra-6-3 再大一點", "b"), "@codex-astra-6-3 再大一點");
        assert_eq!(said("@claude2 說的對嗎", "b"), "@codex-astra-6-3 @claude2 說的對嗎");
        assert_eq!(said("> ↩#2 @claude2\n> 前面\n\n對嗎", "b"), "> ↩#2 @claude2\n> 前面\n\n@codex-astra-6-3 對嗎");
        assert_eq!(said("```\ncode\n```", "b"), "@codex-astra-6-3\n\n```\ncode\n```");
        assert_eq!(c.said(&serde_json::from_value(msg(9, "you", "大家好")).unwrap()), "大家好");
        let was = h.find(Role::Button, "改成 Parallel：每個 agent 一張卡片").unwrap().rect();
        press(&mut h, was);
        assert_eq!(sent(&h, "ws_parallel"), [json!({ "t": "ws_parallel", "panel": "p", "on": true })]);
        h.app.got(json!({ "t": "ws_mode", "panel": "p", "mode": { "parallel": true, "shared": true } }));
        picture(&mut h, "cards-shared");
        assert_eq!(h.app.decks["p"].shown.len(), 3);
        // It is where it was: pressed again, it goes back.
        press(&mut h, was);
        assert_eq!(sent(&h, "ws_parallel")[1]["on"], false);
        // One agent alone has nothing to choose.
        let h = chat(1, (1280, 820), false, talk());
        assert!(h.find(Role::Button, "改成 Parallel：每個 agent 一張卡片").is_none());
    }

    #[test]
    fn a_card_at_work_says_so_and_is_stopped_alone() {
        let mut h = chat(3, (1280, 820), true, talk());
        let mut a = members(3)[0].clone();
        a["status"] = "thinking".into();
        h.app.got(json!({ "t": "ws_member", "panel": "p", "member": a }));
        h.app.got(json!({ "t": "ws_msg", "panel": "p", "msg": { "id": "t", "seq": 8, "ts": crate::look::now(), "from": "a", "turn": true, "kind": "tool", "name": "Bash", "summary": "cargo test" } }));
        h.app.got(json!({ "t": "ws_msg", "panel": "p", "msg": msg(9, "you", "各給我一版文案") }));
        h.app.got(json!({ "t": "ws_round", "panel": "p", "active": true, "waiting": [], "cards": [{ "on": "a", "msgs": ["m9"], "given": ["m9"] }] }));
        for _ in 0..5 {
            h.frame();
        }
        if std::env::var_os("CPUI_UPDATE_SNAPSHOTS").is_some() {
            h.assert_snapshot("cards-busy");
        }
        assert!(h.find(Role::Button, "撤回").is_none(), "the others have it");
        h.click(Role::Button, "打斷並送出");
        h.click(Role::Button, "停止它");
        for _ in 0..3 {
            h.frame();
        }
        assert_eq!(sent(&h, "ws_send_now")[0]["member"], "a");
        assert_eq!(sent(&h, "ws_stop_agent")[0]["member"], "a");
    }

    #[test]
    fn a_message_begun_again_from_a_card_goes_where_it_came_from() {
        let mut h = chat(3, (1280, 820), true, talk());
        h.app.acts.push(Act::Rewind(Some((key("p", "b"), "m6".into()))));
        h.settle();
        assert_eq!((h.app.rewinding.clone().unwrap().0, &h.app.drafts[&key("p", "b")].text[..]), (key("p", "b"), "輸入框再大一點"));
        picture(&mut h, "cards-rewind");
        h.app.card_focus = Some(key("p", "b"));
        h.settle();
        h.key(Key::Enter);
        h.settle();
        assert_eq!((&sent(&h, "ws_rewind")[0]["to"], &sent(&h, "ws_rewind")[0]["msg"]), (&json!("b"), &json!("m6")));
        h.app.acts.push(Act::Rewind(Some((key("p", "b"), "m1".into()))));
        h.settle();
        assert_eq!(h.app.rewinding.clone().unwrap().0, "p", "said to all, it is said to all again");
    }

    /// JOIN: a folder with the daemon.json of a dev daemon; CHAT: a chat of it, in Parallel.
    #[test]
    #[ignore = "needs a daemon (JOIN, CHAT)"]
    fn a_real_chat_in_cards() {
        let home = PathBuf::from(std::env::var_os("JOIN").expect("JOIN"));
        let p = std::env::var("CHAT").expect("CHAT");
        let mut h = Harness::with(Setup::new().size(1500, 900), Window::new(home, true));
        for theme in ["claude-dark", "default-light"] {
            for _ in 0..60 {
                h.frame();
                if h.app.open.as_deref() != Some(&p) && h.app.entry(&p).is_some() {
                    h.app.open(&p);
                }
                h.app.model.theme = Some(Some(theme.into()));
                crate::sys::thread::sleep(crate::sys::time::Duration::from_millis(50));
            }
            assert!(h.app.model.chats[&p].mode.parallel);
            let began = crate::sys::time::Instant::now();
            for _ in 0..20 {
                h.app.model.chats.get_mut(&p).unwrap().rev += 1;
                h.frame();
            }
            println!("a frame with all worked out again: {:?}", began.elapsed() / 20);
            h.assert_snapshot(&format!("cards-real-{theme}"));
        }
    }
}
