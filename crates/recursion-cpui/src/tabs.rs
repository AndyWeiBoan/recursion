//! The row over each part of the window: the windows opened, a chat's sub-windows beside its own
//! tab, and what divides the part. A window's parts that touch the top have theirs on one line,
//! each on its side of the divider; the tabs of all windows are over the one that leads.
use crate::icons;
use crate::look::{look, tool};
use crate::materials::Tab;
use crate::model::{Entry, Kind, Node};
use crate::view::{kinds, shut, Act, Window, BAR};
use cpui::{Response, Sizing, Ui};

/// How wide each sub-window's tab is: with its name, the least for the one looked at and for the
/// others, and as its icon alone.
const SUB: f32 = 124.0;
const SUB_LEAST: f32 = 98.0;
const SUB_NAMED: f32 = 56.0;
const SUB_ICON: f32 = 24.0;
/// A tab as its icon alone.
const ICON: f32 = 34.0;

/// One of what a window is divided into, and where it is.
pub struct Part {
    /// The panel the daemon has there.
    pub leaf: String,
    /// It touches the window's top.
    pub top: bool,
    /// The tabs of all windows are over it.
    pub lead: bool,
    /// It touches the window's corner.
    pub first: bool,
}

/// A tab on its way elsewhere.
#[derive(Clone)]
pub struct Carried {
    pub panel: String,
    /// It is a part of the window on screen, not a window of its own.
    pub part: bool,
}

/// Where the room goes.
struct Room {
    /// The most a window's tab takes; the others' shown as icons.
    most: f32,
    icons: bool,
    /// Sub-windows not looked at as icons, for want of room.
    tight: bool,
    /// How wide those with their name are.
    sub: f32,
    /// How many other windows have a tab.
    others: usize,
}

/// The most a tab may take for all of them to fit, each no wider than its words ask for.
fn cap(all: f32, asks: &[f32]) -> f32 {
    let mut asks: Vec<f32> = asks.iter().map(|a| a.min(220.0) + 4.0).collect();
    asks.sort_by(f32::total_cmp);
    let mut left = all;
    for (i, a) in asks.iter().enumerate() {
        let each = left / (asks.len() - i) as f32;
        if *a > each {
            return each - 4.0;
        }
        left -= a;
    }
    220.0
}

/// About how wide a tab is with all of its name, its icon and its ×.
fn asks(title: &str) -> f32 {
    title.chars().map(|c| if c.is_ascii() { 8.5 } else { 14.5 }).sum::<f32>() + 70.0
}

/// `asked`: how wide the tabs of the other windows and its own would be.
fn share(all: f32, asked: &[f32], subs: usize, folded: bool, lit: bool) -> Room {
    let others = asked.len().saturating_sub(1);
    // The frame and, where they can be folded away, the button for it: folded, that and the one looked at are all.
    let small = |frame: f32, least: f32| if subs == 0 { 0.0 } else { frame + if lit { least + 2.0 } else { 0.0 } + if folded { 0.0 } else { (subs - usize::from(lit)) as f32 * (SUB_ICON + 2.0) } };
    let each = |taken: f32| cap(all - taken, asked);
    // One more makes them all a little narrower. Whether one is looked at changes nothing.
    let mut sub = SUB;
    while sub >= SUB_NAMED {
        let wide = if folded || subs == 0 { small(42.0, SUB) } else { 42.0 + (subs - 1) as f32 * (sub + 2.0) + sub.max(SUB_LEAST) + 2.0 };
        if each(wide) >= if subs == 0 { 64.0 } else { 108.0 } {
            return Room { most: each(wide).min(220.0), icons: false, tight: false, sub, others };
        }
        if folded || subs == 0 {
            break;
        }
        sub -= 2.0;
    }
    let tight = small(if folded { 42.0 } else { 14.0 }, SUB_LEAST);
    if each(tight) >= if subs == 0 { 64.0 } else { 84.0 } {
        return Room { most: each(tight).min(220.0), icons: false, tight: true, sub: SUB_ICON, others };
    }
    // The others as icons, as many as there is room for beside its own.
    let left = all - tight - 84.0;
    let fits = ((left / (ICON + 4.0)).max(0.0) as usize).min(others);
    // Those left out are in a menu.
    let fits = if fits < others { fits.saturating_sub(1) } else { fits };
    let most = (all - tight - (fits + usize::from(fits < others)) as f32 * (ICON + 4.0) - 4.0).clamp(60.0, 220.0);
    Room { most, icons: true, tight: true, sub: SUB_ICON, others: fits }
}

impl Window {
    /// The chat a sub-window is of, or the panel itself: whose tab stands over it.
    pub fn base<'a>(&'a self, panel: &'a str) -> &'a str {
        self.entry(panel).and_then(|c| c.under.as_deref()).unwrap_or(panel)
    }

    /// What is looked at where a panel is: a chat's sub-window, or itself.
    pub fn shown_at(&self, panel: &str) -> String {
        let sub = self.shown.get(panel).filter(|s| self.entry(s).is_some_and(|e| e.under.as_deref() == Some(panel) && !self.model.splits.contains_key(&e.window)));
        sub.map_or(panel, |s| s).to_string()
    }

    fn subs(&self, chat: &str) -> Vec<Entry> {
        self.model.projects.iter().flat_map(|p| &p.chats).filter(|c| c.under.as_deref() == Some(chat) && c.leads()).cloned().collect()
    }

    /// Whether two are of one project: only there does a panel go from window to window.
    fn akin(&self, a: &str, b: &str) -> bool {
        self.project_of(a).zip(self.project_of(b)).is_some_and(|(a, b)| a.id == b.id)
    }

    /// The tabs beside one: its project's, and those of a project with no chat to go to them by.
    fn near(&self, of: &str) -> Vec<String> {
        let shown = |t: &&String| self.akin(t, of) || self.project_of(t).is_some_and(|p| !p.chats.iter().any(Entry::listed));
        self.tabs.iter().filter(shown).cloned().collect()
    }

    /// The materials of the chat there, open or not.
    fn drawer(&self, panel: &str) -> Option<Tab> {
        if self.open.as_deref() == Some(panel) { self.materials } else { self.panes.get(panel).and_then(|p| p.materials) }
    }

    pub fn bar(&mut self, ui: &mut Ui<'_>, part: Option<&Part>) {
        let l = look(ui);
        let (top, first, lead) = part.map_or((true, true, true), |p| (p.top, p.first, p.lead));
        let row = ui.row().w_fill().h(BAR).pl(if first { 5 } else { 8 }).pr(if top { 14 } else { 8 }).gap(2).items_center().overflow_hidden();
        let row = if top { row.drag_window() } else { row };
        let (_, whole) = row.children_with_response(|ui| {
            let mut all = ui.available_width();
            // Clear of the window's corner, as far as the sidebar no longer keeps them so.
            let corner = if first { (self.corner_width(ui) - self.sight * self.prefs.side - 3.0).max(0.0) } else { 0.0 };
            if corner > 0.0 {
                ui.row().w(corner).children(|_| {});
                all -= corner;
            }
            // With the sidebar away, here.
            if first && !self.prefs.side_open {
                self.far_mark(ui, l);
                all -= if self.far.is_some() && !crate::sys::WEB { 120.0 } else { 0.0 };
            }
            let Some(part) = part else {
                ui.spacer();
                return self.away_mark(ui);
            };
            let panel = self.base(&part.leaf).to_string();
            let chat = self.is_chat(&panel);
            let looked = if panel == part.leaf { self.shown_at(&panel) } else { part.leaf.clone() };
            let set = self.set.chat.as_ref().is_some_and(|(of, _)| *of == panel) && looked == panel;
            all -= 72.0 + if lead { 36.0 } else { 0.0 } + if chat { 72.0 } else { 0.0 } + if lead && self.away.is_some() { 76.0 } else { 0.0 };
            if chat && self.model.books.making.contains_key(&panel) {
                all -= (all * 0.4).min(260.0);
            }
            self.tabs_of(ui, part, &panel, &looked, set, all.max(60.0));
            if lead {
                let plus = tool(ui, icons::ADD.thick(18.0), tr!("新 window"), false);
                if let Some(p) = self.project_of(&panel).map(|p| p.id.clone()) {
                    kinds(ui, &plus, &mut self.acts, &mut self.prefs, &p, chat.then(|| panel.clone()));
                }
            }
            ui.spacer();
            if lead {
                self.away_mark(ui);
            }
            if chat {
                self.recap_status(ui, &panel);
            }
            self.split_tools(ui, &panel, 17.0);
            if chat {
                let there = self.drawer(&panel).filter(|_| looked == panel);
                let map = there == Some(Tab::Map);
                for (icon, name, tab, open) in [(icons::OUTPUTS, tr!("素材：討論串、文件、任務、投票"), Tab::All, there.is_some() && !map), (icons::MAP, tr!("地圖：說過的事，點了回到那裡"), Tab::Map, map)] {
                    if tool(ui, icon.bold(17.0), name, open).clicked() {
                        if looked != panel || self.open.as_deref() != Some(&panel) {
                            self.acts.push(Act::Open(panel.clone()));
                        }
                        self.acts.push(Act::Drawer((!open).then_some(tab)));
                    }
                }
            }
        });
        ui.column().w_fill().h(1).bg(l.line).children(|_| {});
        // On the empty part of the row over all: a window of its own, or the last of them.
        let Some(part) = part.filter(|p| p.top) else { return };
        let of = self.base(&part.leaf).to_string();
        let mut target = ui.drop_target::<Carried>(&whole);
        if let Some(c) = target.drop() {
            if c.part {
                if self.is_split(&c.panel) && self.akin(&c.panel, &of) {
                    self.acts.push(Act::Out { panel: c.panel, into: None });
                }
            } else if let Some(last) = self.near(&of).last().filter(|t| lead && **t != c.panel) {
                self.acts.push(Act::Reorder { panel: c.panel, by: last.clone(), after: true });
            }
        }
    }

    fn away_mark(&self, ui: &mut Ui<'_>) {
        if self.away.is_some() {
            ui.badge(tr!("未連線"));
        }
    }

    fn tabs_of(&mut self, ui: &mut Ui<'_>, part: &Part, panel: &str, looked: &str, set: bool, all: f32) {
        let head = self.head(panel).to_string();
        // Over one that doesn't lead its window, its own.
        let tabs = if part.lead { self.near(&head) } else { vec![] };
        let at = tabs.iter().position(|t| *t == head).unwrap_or(tabs.len());
        let (mut before, mut after): (Vec<_>, Vec<_>) = (tabs[..at].to_vec(), tabs.get(at + 1..).unwrap_or_default().to_vec());
        let subs = self.subs(panel);
        let folded = self.prefs.subs_folded.iter().any(|p| p == panel);
        let asked: Vec<f32> = before.iter().chain(&after).map(|t| asks(self.title_of(t)) + 17.0 * self.subs(t).len().min(3) as f32).chain([asks(self.title_of(panel))]).collect();
        let room = share(all, &asked, subs.len() + usize::from(set), folded, set || looked != panel);
        let mut out = Vec::new();
        while before.len() + after.len() > room.others {
            // The farthest first.
            if after.len() >= before.len() { out.extend(after.pop()) } else { out.push(before.remove(0)) }
        }
        ui.row().max_w(all).gap(2).items_center().overflow_hidden().children(|ui| {
            for t in &before {
                self.tab(ui, t, None, &room);
            }
            self.group(ui, part, panel, looked, set, &subs, folded, &room);
            for t in &after {
                self.tab(ui, t, None, &room);
            }
            if !out.is_empty() {
                let more = tool(ui, icons::MORE.bold(16.0), tr!("其他 window"), false);
                ui.dropdown_menu(&more).children(|ui| {
                    for t in &out {
                        ui.key(t, |ui| {
                            if ui.menu_item(self.title_of(t)).clicked() {
                                self.acts.push(Act::Tab(t.clone()));
                            }
                        });
                    }
                });
            }
        });
    }

    /// The tab of what is on screen, and in the same frame its sub-windows, a size smaller.
    #[allow(clippy::too_many_arguments)]
    fn group(&mut self, ui: &mut Ui<'_>, part: &Part, panel: &str, looked: &str, set: bool, subs: &[Entry], folded: bool, room: &Room) {
        let l = look(ui);
        if subs.is_empty() && !set {
            return self.tab(ui, panel, Some((part, true)), room);
        }
        let ground = ui.theme().foreground.alpha(0.07);
        ui.row().h(35).pl(3).gap(4).items_center().rounded(10).border(1, l.line).children(|ui| {
            self.tab(ui, panel, Some((part, looked == panel && !set)), room);
            // On a ground of their own, which a window's tab is never on.
            ui.row().h(33).px(3).gap(2).items_center().rounded(9).bg(ground).children(|ui| {
            let wide = |on: bool| if on { room.sub.max(SUB_LEAST) } else { room.sub };
            if set {
                let (r, close) = sub_tab(ui, icons::SETTINGS, tr!("設定"), tr!("關閉設定，回到聊天"), true, wide(true));
                if wide(true) <= SUB_ICON {
                    ui.tooltip(&r, tr!("設定"));
                }
                if close {
                    self.set.chat = None;
                }
            }
            for c in subs.iter().filter(|c| !folded || !set && looked == c.panel) {
                ui.key(&c.panel, |ui| {
                    let on = !set && looked == c.panel;
                    let (r, close) = sub_tab(ui, self.icon_of(c), &c.title, &tr!("關閉 {}", c.title), on, wide(on));
                    // With its name shown there is nothing to tell.
                    if wide(on) <= SUB_ICON {
                        ui.tooltip(&r, &c.title);
                    }
                    ui.context_menu(&r).children(|ui| crate::side::term_menu(ui, &mut self.acts, &self.model, c));
                    if close {
                        self.acts.push(crate::side::close(&self.model, &c.panel, &c.title));
                    } else if r.clicked() {
                        self.acts.push(Act::Open(c.panel.clone()));
                    }
                });
            }
            // With no room for their names, there is nothing to fold.
            if !subs.is_empty() && (folded || !room.tight) {
                let (icon, name) = if folded { (icons::EXPAND, tr!("展開 sub-window")) } else { (icons::FOLD, tr!("折疊 sub-window")) };
                if tool(ui, icon.at(14.0), name, false).clicked() {
                    if folded { self.prefs.subs_folded.retain(|p| p != panel) } else { self.prefs.subs_folded.push(panel.into()) }
                }
            }
            });
        });
    }

    /// A window's tab; `here`: it is of the part of the one on screen, and whether it is that which
    /// is looked at there, not a sub-window of it.
    fn tab(&mut self, ui: &mut Ui<'_>, panel: &str, here: Option<(&Part, bool)>, room: &Room) {
        ui.key(panel, |ui| self.tab_in(ui, panel, here, room));
    }

    fn tab_in(&mut self, ui: &mut Ui<'_>, panel: &str, here: Option<(&Part, bool)>, room: &Room) {
        let l = look(ui);
        let th = ui.theme();
        let c = self.entry(panel).cloned();
        let own = c.as_ref().filter(|c| c.kind != Kind::Chat);
        let on = here.is_some_and(|h| h.1);
        let split = self.is_split(panel);
        // Of two beside each other, the one in use is brighter.
        let ink = if on && self.open.as_deref() == Some(panel) { th.foreground } else if on { l.fg2 } else { l.dim };
        let title = self.title_of(panel).to_string();
        let small = here.is_none() && room.icons;
        let (drop, after) = ui.local("drop", || (false, false));
        let tab = ui.row().h(if here.is_some() { 29 } else { 31 }).gap(5).items_center().rounded(8).border(1, if drop { l.accent } else if on { l.line } else { th.background.alpha(0.0) });
        let tab = if small { tab.w(ICON).justify_center() } else { tab.max_w(room.most).pl(11).pr(5) };
        let tab = tab.when(on, |t| t.bg(l.raised)).hover(|s| s.bg(l.raised));
        let tucked = if here.is_none() && !small { self.subs(panel) } else { vec![] };
        let (_, r) = tab.children_with_response(|ui| {
            ui.icon(c.as_ref().map_or(icons::CHAT, |c| self.icon_of(c)).bold(16.0)).size(16).text_color(ink);
            if small {
                return;
            }
            ui.text(&title).text_size(14).font_semibold().text_color(ink).truncate();
            for s in tucked.iter().take(3) {
                ui.icon(self.icon_of(s)).size(12).text_color(l.faint);
            }
            let mut small = th;
            (small.control_height_sm, small.font_size_sm) = (20.0, 14.0);
            ui.with_theme(small, |ui| {
                let (name, tip) = match own.map(|c| c.kind) {
                    None | Some(Kind::Chat) => (tr!("收起"), tr!("從分頁收起，還在側欄裡")),
                    Some(k) => (tr!("關閉"), shut(k)),
                };
                if ui.button(format_args!("{name} {title}")).icon(icons::CLOSE.bold(16.0)).icon_only().ghost().small().tooltip(tip).clicked() {
                    self.acts.push(match own {
                        // Of the window on screen, only its own part goes.
                        None if here.is_some() && split => Act::Off(panel.into()),
                        None => Act::PutAway(panel.into()),
                        Some(_) if here.is_none() && split => self.close_split(panel),
                        Some(_) => crate::side::close(&self.model, panel, &title),
                    });
                }
            });
        });
        if small {
            ui.tooltip(&r, &title);
        }
        if let Some(c) = &c {
            ui.context_menu(&r).children(|ui| {
                if here.is_some() && split && ui.menu_item(tr!("移到自己的分頁")).clicked() {
                    self.acts.push(Act::Out { panel: panel.into(), into: None });
                }
                crate::side::term_menu(ui, &mut self.acts, &self.model, c);
            });
        }
        if r.clicked() {
            self.acts.push(if here.is_some() { Act::Open(panel.into()) } else { Act::Tab(panel.into()) });
        }
        let part = here.is_some() && split;
        ui.drag_source(&r, || Carried { panel: panel.into(), part });
        let mut now = (false, false);
        // Over a tab: a part joins that window, a window takes its place in the row.
        let what = ui.drag_payload::<Carried>().cloned();
        let mut target = ui.drop_target::<Carried>(&r);
        let right = target.pointer_relative().is_some_and(|(x, _)| x > 0.5);
        let takes = |c: &Carried| c.panel != panel && if c.part { here.is_none() && self.akin(&c.panel, panel) } else { here.is_none_or(|h| h.0.lead) };
        if target.hovered() && what.as_ref().is_some_and(takes) {
            now = (true, right);
        }
        if let Some(c) = target.payload().cloned().filter(takes).and_then(|_| target.drop()) {
            self.acts.push(if c.part {
                Act::Out { panel: c.panel, into: self.entry(panel).map(|e| e.window.clone()) }
            } else {
                Act::Reorder { panel: c.panel, by: panel.into(), after: right }
            });
        }
        if now.0 != drop || now.1 != after {
            ui.local_mut("drop", || (false, false), |d| *d = now);
            ui.request_repaint();
        }
    }

    /// Over what a part shows, where a tab let go would go.
    pub fn landing(&mut self, ui: &mut Ui<'_>, leaf: &str, area: &Response) {
        let l = look(ui);
        let what = ui.drag_payload::<Carried>().cloned();
        let takes = |c: &Carried| c.panel != leaf && self.akin(&c.panel, leaf) && if c.part { self.together(&c.panel, leaf) } else { !self.together(&c.panel, leaf) };
        let mut target = ui.drop_target::<Carried>(area);
        let Some(at) = target.pointer_relative() else { return };
        let side = nearest(at);
        if let Some(c) = target.payload().cloned().filter(takes).and_then(|_| target.drop()) {
            self.acts.push(if c.part { Act::Swap(c.panel, leaf.into()) } else { Act::Join { panel: c.panel, beside: leaf.into(), side } });
            return;
        }
        let Some(c) = what.filter(takes) else { return };
        let r = area.rect();
        let (x, y, w, h) = match side {
            _ if c.part => (0.0, 0.0, r.w, r.h),
            "left" => (0.0, 0.0, r.w / 2.0, r.h),
            "right" => (r.w / 2.0, 0.0, r.w / 2.0, r.h),
            "top" => (0.0, 0.0, r.w, r.h / 2.0),
            _ => (0.0, r.h / 2.0, r.w, r.h / 2.0),
        };
        ui.row().absolute().left(x + 4.0).top(BAR as f32 + 1.0 + y + 4.0).w(w - 8.0).h(h - 8.0).rounded(10).border(1, l.accent).bg(l.accent.alpha(0.14)).center().children(|ui| {
            if c.part {
                ui.text(tr!("放開就交換位置")).text_size(13).text_color(l.accent);
            }
        });
    }

    /// What is carried goes along with the pointer.
    pub fn carried(&mut self, ui: &mut Ui<'_>) {
        if let Some(c) = ui.drag_payload::<Carried>().cloned() {
            let title = self.title_of(&c.panel).to_string();
            ui.set_cursor(cpui::CursorIcon::Grabbing);
            ui.drag_preview(|ui| drop(ui.text(title).text_size(13)));
        }
    }
}

/// The edge a point is nearest to, of a place's own 0 to 1.
fn nearest((x, y): (f32, f32)) -> &'static str {
    [("left", x), ("right", 1.0 - x), ("top", y), ("bottom", 1.0 - y)].into_iter().min_by(|a, b| a.1.total_cmp(&b.1)).map_or("right", |e| e.0)
}

/// The panels of a window that touch its top, from the left.
pub fn tops(node: &Node) -> Vec<&str> {
    match node {
        Node::Leaf(p) => vec![p],
        Node::Split { row: true, children, .. } => children.iter().flat_map(tops).collect(),
        Node::Split { children, .. } => children.first().map_or(vec![], tops),
    }
}

/// One of a chat's sub-windows, and whether its × was pressed. All are as wide, whatever they are
/// called; the × is there with the pointer, or on the one looked at.
fn sub_tab(ui: &mut Ui<'_>, icon: crate::look::Icon, name: &str, shut: &str, on: bool, wide: f32) -> (Response, bool) {
    let l = look(ui);
    let mut th = ui.theme();
    let over = ui.local("over", || false);
    let ink = if on { th.foreground } else { l.dim };
    let named = wide > SUB_ICON;
    let row = ui.row().h(25).w(Sizing::from(wide)).gap(5).items_center().rounded(7).border(1, if on { l.line } else { th.background.alpha(0.0) }).when(on, |r| r.bg(th.background)).hover(|s| s.bg(th.background));
    let row = if named { row.pl(7).pr(3) } else { row.justify_center() };
    let (close, r) = row.children_with_response(|ui| {
        ui.icon(icon).size(13).text_color(ink);
        if !named {
            return false;
        }
        ui.text(name).text_size(12.5).text_color(ink).truncate();
        ui.spacer();
        th.control_height_sm = 18.0;
        (on || over) && ui.with_theme(th, |ui| tool(ui, icons::CLOSE.at(13.0), shut, false).clicked())
    });
    let now = r.hovered();
    if now != over {
        ui.local_mut("over", || false, |o| *o = now);
        ui.request_repaint();
    }
    (r, close)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn room_goes_to_names_first_to_those_looked_at() {
        let r = share(900.0, &[200.0; 4], 2, false, false);
        assert!(!r.icons && !r.tight && r.most > 100.0);
        // Half a window: sub-windows not looked at are icons.
        let r = share(330.0, &[200.0; 2], 2, false, true);
        assert!(r.tight && !r.icons && r.most >= 64.0);
        let r = share(300.0, &[200.0; 10], 2, false, true);
        assert!(r.icons && r.others < 9 && r.most >= 60.0);
        assert!(r.most + 10.0 + 100.0 + 26.0 + (r.others + 1) as f32 * 38.0 <= 300.0 + 1.0);
        assert_eq!(share(300.0, &[90.0], 0, false, false).most, 220.0);
        // One more sub-window narrows them all, before any loses its name.
        let wide = |subs| share(990.0, &[121.0, 121.0, 105.0], subs, false, true);
        assert_eq!((wide(4).sub, wide(5).tight, wide(6).tight), (SUB, false, false));
        assert!(wide(5).sub > wide(6).sub && wide(6).sub >= SUB_NAMED);
        assert!(38.0 + 5.0 * (wide(6).sub + 2.0) + 100.0 + 3.0 * 104.0 <= 990.0);
        assert!(wide(20).tight);
        // What a short name leaves goes to a longer one.
        assert_eq!(cap(300.0, &[90.0, 210.0]), 300.0 - 94.0 - 4.0);
    }

    #[test]
    fn the_nearest_edge_and_those_at_the_top() {
        assert_eq!([(0.1, 0.5), (0.9, 0.5), (0.5, 0.1), (0.5, 0.95)].map(nearest), ["left", "right", "top", "bottom"]);
        let leaf = |p: &str| Node::Leaf(p.into());
        let under = Node::Split { id: "b".into(), row: false, children: vec![leaf("q"), leaf("t")], sizes: vec![0.5, 0.5] };
        assert_eq!(tops(&Node::Split { id: "a".into(), row: true, children: vec![leaf("p"), under], sizes: vec![0.5, 0.5] }), ["p", "q"]);
    }
}
