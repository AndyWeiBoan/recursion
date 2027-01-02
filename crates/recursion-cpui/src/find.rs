//! Words looked for in the chat in use, in its materials (Ctrl+F). The daemon looks, in what was
//! put away too, and tells where they are; only what is gone to is fetched into the chat, and let
//! go of again afterwards.
use crate::icons;
use crate::look::{ago, tool_if, Look};
use crate::markdown::{self, Run};
use crate::materials::Tab;
use crate::model::Chat;
use crate::view::{Act, Window};
use cpui::{Color, Key, Ui};
use serde::Deserialize;
use serde_json::json;
use crate::sys::time::{Duration, Instant};

/// Once this long nothing was written, it is looked for.
const PAUSE: Duration = Duration::from_millis(250);
/// Not answered by then: asked again.
const LOST: Duration = Duration::from_secs(10);
/// A chat with more messages than this lets go of those fetched for a search, down to the latest.
const MANY: usize = 400;
const LATEST: usize = 200;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Hit {
    pub id: String,
    pub seq: u64,
    pub ts: u64,
    pub from: String,
    pub kind: String,
    pub text: String,
    pub recap: Option<u64>,
}

/// What the daemon found, in the order it was said, and for what.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Found {
    pub panel: String,
    #[serde(flatten)]
    pub want: Want,
    /// How many there are: only the latest are told.
    pub n: usize,
    pub hits: Vec<Hit>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Want {
    pub query: String,
    pub who: Option<String>,
    pub tools: bool,
}

/// One gone to, till it is on screen.
#[derive(Debug, Clone)]
pub struct Jump {
    pub panel: String,
    pub id: String,
    pub seq: u64,
    /// To its beginning, put at the top: no words of it are looked for.
    pub top: bool,
    /// Gone to by a button, not by the materials beside it: it goes on without them.
    pub own: bool,
    /// How many times its line was drawn since it was scrolled to.
    pub drawn: Option<u8>,
}

#[derive(Default)]
pub struct State {
    pub want: Want,
    /// In which chat.
    panel: String,
    /// Since when what is wanted is what it is.
    since: Option<Instant>,
    asked: Option<(String, Want, Instant)>,
    /// What the hits listed are of: with others, none was gone to.
    shown: Option<(String, Want)>,
    /// The one of the hits gone to.
    pub at: Option<usize>,
    pub jump: Option<Jump>,
    /// An agent whose latest reply is to be gone to: in which chat, and whether earlier messages
    /// were asked for to find it.
    pub latest: Option<(String, String, bool)>,
    /// Its box is to have the keyboard.
    pub focus: bool,
    focused: bool,
    /// The log, drawn before the materials, is to go to it.
    again: bool,
    /// The list goes to the one gone to.
    reveal: bool,
    /// The chat earlier messages were fetched into.
    pub fetched: Option<String>,
}

/// One character for one, as the daemon does it (agents/find.rs).
pub fn low(s: &str) -> Vec<char> {
    s.chars().map(|c| c.to_lowercase().next().unwrap_or(c)).collect()
}

/// The words of a query; none if it asks for a message by its number.
pub fn words(q: &str) -> Vec<Vec<char>> {
    match q.trim().strip_prefix('#').is_some_and(|n| n.parse::<u64>().is_ok()) {
        true => vec![],
        false => q.split_whitespace().map(low).collect(),
    }
}

/// Where a word is in a text.
pub fn places<'a>(text: &'a [char], word: &'a [char]) -> impl Iterator<Item = usize> + 'a {
    text.windows(word.len().max(1)).enumerate().filter(move |(_, w)| *w == word).map(|(i, _)| i)
}

/// Enough written to look for: one letter alone is in everything.
fn enough(q: &str) -> bool {
    let q = q.trim();
    match q.strip_prefix('#') {
        Some(n) if n.is_empty() || n.parse::<u64>().is_ok() => !n.is_empty(),
        _ => q.chars().count() > 1 || !q.is_ascii(),
    }
}

/// What marks the words found: those of the one gone to stand out more.
pub fn ink(l: Look, bg: Color, fg: Color, on: bool) -> (Color, Option<Color>) {
    if on { (fg, Some(bg)) } else { (l.fg2.alpha(0.3), None) }
}

impl Window {
    /// The search opened by its keys: for the chat in use, a terminal keeps them for itself.
    pub fn find_keys(&mut self, ui: &mut Ui<'_>) {
        if !ui.shortcut_pressed(crate::view::shortcut("mod-f")) || self.in_term || !self.media.still() || self.set.project.is_some() {
            return;
        }
        if ["settings", "changes", "reading", "recap", "split", "poll", "archive"].iter().any(|d| ui.is_dialog_open(d)) {
            return;
        }
        if self.open.as_ref().is_some_and(|o| self.model.chats.contains_key(o)) {
            self.materials = Some(Tab::Find);
            self.mat.clear();
            self.find.focus = true;
            ui.request_repaint();
        }
    }

    /// Asks for what is wanted, once nothing more is written.
    fn ask_find(&mut self, ui: &mut Ui<'_>, panel: &str) {
        let f = &mut self.find;
        if f.panel != panel {
            (f.panel, f.at, f.jump, f.since) = (panel.into(), None, None, None);
        }
        if !enough(&f.want.query) {
            (self.model.found, f.at, f.since) = (None, None, None);
            return;
        }
        if self.model.found.as_ref().is_some_and(|r| r.panel == panel && r.want == f.want) {
            f.asked = None;
            return;
        }
        let since = *f.since.get_or_insert_with(Instant::now);
        // One at a time: what was written meanwhile is asked for when it is answered.
        let busy = f.asked.as_ref().filter(|a| a.2.elapsed() < LOST && !self.model.found.as_ref().is_some_and(|r| r.panel == a.0 && r.want == a.1));
        if let Some(a) = busy {
            ui.request_repaint_after(LOST.saturating_sub(a.2.elapsed()));
        } else if since.elapsed() < PAUSE {
            ui.request_repaint_after(PAUSE - since.elapsed());
        } else {
            f.asked = Some((panel.into(), f.want.clone(), Instant::now()));
            let ask = json!({ "t": "ws_find", "panel": panel, "query": f.want.query, "who": f.want.who, "tools": f.want.tools });
            self.send(ask);
        }
    }

    /// To the one before, or after, of those still in the chat; past the last, the first.
    fn step(&mut self, back: bool) {
        let Some(f) = &self.model.found else { return };
        let first = f.hits.iter().take_while(|h| h.recap.is_some()).count();
        let n = f.hits.len();
        if first == n {
            return;
        }
        let to = match self.find.at.filter(|a| (first..n).contains(a)) {
            None => n - 1,
            Some(a) if back => if a == first { n - 1 } else { a - 1 },
            Some(a) => if a + 1 == n { first } else { a + 1 },
        };
        self.go(to);
    }

    fn go(&mut self, i: usize) {
        let Some((f, h)) = self.model.found.as_ref().and_then(|f| Some((f, f.hits.get(i)?))) else { return };
        (self.find.at, self.find.reveal) = (Some(i), true);
        match h.recap {
            Some(id) => self.acts.push(Act::Recap { panel: f.panel.clone(), id, at: Some(h.seq) }),
            None => self.find.jump = Some(Jump { panel: f.panel.clone(), id: h.id.clone(), seq: h.seq, top: false, own: false, drawn: None }),
        }
        self.find.again = true;
    }

    /// The materials' page of it.
    pub fn find_page(&mut self, ui: &mut Ui<'_>, panel: &str, chat: &Chat, l: Look) {
        if self.find.focused && self.media.still() && ui.take_key(Key::Escape) {
            self.materials = None;
            self.mat.leaving = true;
        }
        let shift = ui.input().shift;
        let was = self.find.want.clone();
        let (mut back, mut on) = (false, false);
        ui.row().w_fill().px(12).pt(10).pb(8).gap(4).items_center().children(|ui| {
            let r = ui.text_input(&mut self.find.want.query).placeholder(tr!("在這個聊天裡找")).aria_label(tr!("在這個聊天裡找")).icon(icons::SEARCH).small().w_fill().response();
            if std::mem::take(&mut self.find.focus) {
                ui.focus(&r);
                ui.select_text(&r, 0..self.find.want.query.len());
            }
            self.find.focused = r.focused();
            if r.submitted() {
                (back, on) = (!shift, shift);
            }
            let f = self.model.found.as_ref().filter(|f| f.panel == panel && enough(&self.find.want.query));
            let first = f.map_or(0, |f| f.hits.iter().take_while(|h| h.recap.is_some()).count());
            let n = f.map_or(0, |f| f.hits.len() - first);
            if f.is_some() {
                let at = self.find.at.filter(|a| *a >= first).map_or("–".into(), |a| (a - first + 1).to_string());
                // The box beside it stays as wide while they are stepped through.
                let digits = n.to_string().len() as f32;
                ui.row().min_w(18.0 + 15.0 * digits).justify_center().children(|ui| drop(ui.text(format_args!("{at} / {n}")).text_size(12).tabular_nums(true).text_color(l.dim)));
            }
            back |= tool_if(ui, icons::UP, tr!("上一個"), false, n > 0).clicked();
            on |= tool_if(ui, icons::DOWN, tr!("下一個"), false, n > 0).clicked();
        });
        ui.flow().w_fill().px(12).pb(8).gap(2).children(|ui| {
            let who = &mut self.find.want.who;
            if crate::know::chip(ui, l, None, tr!("全部"), None, who.is_none()) {
                *who = None;
            }
            let all = std::iter::once(("you", tr!("你"))).chain(chat.members.iter().map(|m| (m.id.as_str(), m.alias.as_str())));
            for (id, name) in all {
                if ui.key(id, |ui| crate::know::chip(ui, l, None, name, None, who.as_deref() == Some(id))) {
                    *who = Some(id.into());
                }
            }
            if ui.key("tools", |ui| crate::know::chip(ui, l, Some(icons::TERMINAL), tr!("含工具"), None, self.find.want.tools)) {
                self.find.want.tools = !self.find.want.tools;
            }
        });
        if self.find.want != was {
            self.find.since = Some(Instant::now());
        }
        self.ask_find(ui, panel);
        let now = self.model.found.as_ref().map(|f| (f.panel.clone(), f.want.clone()));
        if self.find.shown != now {
            (self.find.shown, self.find.at) = (now, None);
        }
        if back || on {
            self.step(back);
        }
        self.find_list(ui, panel, chat, l);
        if std::mem::take(&mut self.find.again) {
            ui.request_repaint();
        }
    }

    fn find_list(&mut self, ui: &mut Ui<'_>, panel: &str, chat: &Chat, l: Look) {
        let Some(f) = self.model.found.as_ref().filter(|f| f.panel == panel) else {
            let hint = if enough(&self.find.want.query) { tr!("找…") } else { tr!("打幾個字，或 #號碼。Enter 找上一個，Shift+Enter 找下一個。") };
            ui.column().w_fill().pt(24).px(20).items_center().children(|ui| drop(ui.text(hint).text_size(12.5).text_color(l.dim)));
            return;
        };
        if f.hits.is_empty() {
            ui.column().w_fill().pt(24).px(20).items_center().children(|ui| drop(ui.text(tr!("沒有符合的")).text_size(12.5).text_color(l.dim)));
            return;
        }
        if f.n > f.hits.len() {
            ui.row().px(20).pb(6).children(|ui| drop(ui.text(tr!("共 {} 則，只列最新的 {} 則", f.n, f.hits.len())).text_size(12).text_color(l.dim)));
        }
        let words = words(&f.want.query);
        let away = f.hits.iter().take_while(|h| h.recap.is_some()).count();
        let (at, mut go) = (self.find.at, None);
        let list = ui.key((panel, &f.want.query, &f.want.who, f.want.tools), |ui| {
            ui.list(f.hits.len()).fill().estimated_row_height(62).stick_to_end().show(|ui, i| {
                let h = &f.hits[i];
                let head = match i {
                    0 if away > 0 => tr!("已封存的（點開看）"),
                    i if i == away && away > 0 => tr!("在聊天裡的"),
                    _ => "",
                };
                ui.column().w_fill().px(12).pb(2).children(|ui| {
                    if !head.is_empty() {
                        ui.row().px(8).pt(8).pb(4).children(|ui| drop(ui.text(head).text_size(12).font_semibold().text_color(l.dim)));
                    }
                    let on = at == Some(i);
                    let (_, r) = ui.column().w_fill().px(8).py(7).gap(3).rounded(8).when(on, |r| r.bg(l.sel)).when(!on, |r| r.hover(|s| s.bg(l.lit(0.5)))).children_with_response(|ui| {
                        ui.row().w_fill().gap(6).items_center().children(|ui| {
                            match h.kind.as_str() {
                                "tool" => drop(ui.icon(icons::TERMINAL).size(12).text_color(l.dim)),
                                "doc" => drop(ui.icon(icons::DOC).size(12).text_color(l.dim)),
                                _ => {}
                            }
                            ui.text(chat.name(&h.from)).text_size(12).font_semibold().truncate();
                            ui.text(format_args!("#{}", h.seq)).text_size(11.5).text_color(l.dim);
                            ui.spacer();
                            ui.text(ago(h.ts)).text_size(11.5).text_color(l.dim);
                        });
                        let mut runs = vec![Run { text: h.text.clone(), ..Run::default() }];
                        markdown::lit(&mut runs, &words, ink(l, l.side, ui.theme().foreground, false));
                        ui.rich_text::<()>(|t| {
                            for r in &runs {
                                let x = t.text(&r.text);
                                if let Some(b) = r.bg {
                                    x.bg(b);
                                }
                            }
                        }).text_size(12.5).line_height(18).text_color(l.fg2).line_clamp(3).w_fill();
                    });
                    if r.clicked() {
                        go = Some(i);
                    }
                });
            })
        });
        if std::mem::take(&mut self.find.reveal) {
            if let Some(i) = at.or(self.find.at) {
                ui.scroll_to_row(&list, i);
            }
        }
        if let Some(i) = go {
            self.go(i);
        }
    }

    /// In Parallel: the card that has the one gone to, once it is fetched.
    pub fn find_card(&mut self, panel: &str, cards: &[String]) -> Option<String> {
        self.let_go_found(panel, cards.iter().all(|k| self.at_end.get(k) == Some(&true)));
        let id = self.find.jump.as_ref().filter(|j| j.panel == panel)?.id.clone();
        if !self.model.chats[panel].messages.iter().any(|m| m.id == id) {
            self.find_line(panel);
            return None;
        }
        let to = cards.iter().find(|k| self.carded.get(*k).is_some_and(|c| c.messages.iter().any(|m| m.id == id))).cloned();
        match (&to, &mut self.find.jump) {
            (Some(k), Some(j)) => {
                j.panel = k.clone();
                if let Some(g) = &mut self.mat.map.gone {
                    g.card = Some(k.clone());
                }
            }
            _ => {
                self.find.jump = None;
                self.acts.push(Act::Say(tr!("這則訊息在聊天裡沒有顯示").into()));
            }
        }
        to
    }

    /// What was fetched to be gone to is let go of, once it is looked at no more: a long chat is
    /// tens of MB.
    pub fn let_go_found(&mut self, panel: &str, at_end: bool) {
        let goes = matches!(self.materials, Some(Tab::Find | Tab::Map));
        if !goes {
            // Of another beside it, it goes on.
            self.find.jump.take_if(|j| !j.own && crate::cards::real(&j.panel) == crate::cards::real(panel));
        }
        // What another beside it looks for stays.
        let of = self.model.found.as_ref().is_none_or(|f| f.panel == crate::cards::real(panel));
        if self.materials != Some(Tab::Find) && of {
            self.find.at = None;
            if self.mat.tab != Some(Tab::Find) || !self.mat.there {
                self.model.found = None;
            }
        }
        if !at_end || goes || self.find.fetched.as_deref() != Some(panel) || self.kept.is_some() {
            return;
        }
        self.find.fetched = None;
        if let Some(c) = self.model.chats.get_mut(panel).filter(|c| c.messages.len() > MANY && !c.loading_older) {
            let gone = c.messages.len() - LATEST;
            c.messages.drain(..gone);
            c.messages.shrink_to_fit();
            c.older += gone;
            c.rev += 1;
            // Else it stays the window's: many small pieces, which the C library keeps for later.
            #[cfg(all(target_os = "linux", target_env = "gnu"))]
            unsafe {
                libc::malloc_trim(0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_marked_across_styles_and_in_code() {
        let read = |q: &str| {
            let mut b = markdown::parse("好 **Scroll** scroll\n\n```rust\nlet x = Scroll;\n```");
            markdown::mark(&mut b, &words(q), (Color::hex(0), None));
            b
        };
        let marked = |b: &markdown::Block| match b {
            markdown::Block::CodeLit { text, lit, .. } => lit.at.iter().map(|r| text[r.clone()].to_string()).collect(),
            markdown::Block::Para(r) => r.iter().filter(|r| r.bg.is_some()).map(|r| r.text.clone()).collect::<Vec<_>>(),
            _ => vec![],
        };
        let b = read("SCROLL");
        assert_eq!((marked(&b[0]), marked(&b[1])), (vec!["Scroll".to_string(), "scroll".into()], vec!["Scroll".to_string()]));
        assert_eq!(read("沒有")[1], markdown::Block::Code { lang: "rust".into(), text: "let x = Scroll;".into() });
        assert!(words("#12").is_empty() && enough("#1") && !enough("#") && !enough("a") && enough("好"));
    }

    #[test]
    fn what_one_looks_for_is_kept_by_the_map_of_another_beside_it() {
        let mut w = Window::new(Default::default(), true);
        w.materials = Some(Tab::Map);
        let found = |w: &mut Window| (w.model.found, w.find.at) = (Some(Found { panel: "q".into(), ..Default::default() }), Some(3));
        found(&mut w);
        w.let_go_found("p", true);
        assert!(w.model.found.is_some() && w.find.at == Some(3));
        w.let_go_found("q", true);
        assert!(w.model.found.is_none() && w.find.at.is_none());
    }

    /// With a daemon of its own (JOIN: its home, PANEL: a long chat of it, SEQ: one far up): what
    /// going there takes, and what is given back.
    #[test]
    #[ignore = "measures a chat given to it"]
    fn how_much_going_far_up_takes() {
        let home = std::env::var("JOIN").unwrap();
        assert!(home.contains("scratch"), "never one in use");
        let (panel, seq) = (std::env::var("PANEL").unwrap(), std::env::var("SEQ").unwrap());
        let p = panel.as_str();
        let mut h = cpui_test::Harness::new(Window::new(home.into(), true));
        let rss = || crate::sys::fs::read_to_string("/proc/self/status").unwrap().lines().find_map(|l| l.strip_prefix("VmRSS:")?.split_whitespace().next()?.parse::<u64>().ok()).unwrap() / 1024;
        let until = |h: &mut cpui_test::Harness<Window>, what: &str, f: &dyn Fn(&Window) -> bool| {
            let t = Instant::now();
            while t.elapsed() < Duration::from_secs(15) {
                h.frame();
                if f(&h.app) {
                    println!("{what}: {:?}, {} MB", t.elapsed(), rss());
                    return;
                }
                crate::sys::thread::sleep(Duration::from_millis(2));
            }
            panic!("{what}: {:?}", h.app.model.error);
        };
        until(&mut h, "projects", &|w| !w.model.projects.is_empty());
        h.app.open(p);
        until(&mut h, "chat", &|w| w.model.chats.contains_key(p));
        let frame = |h: &mut cpui_test::Harness<Window>| {
            h.settle();
            let t = Instant::now();
            (0..50).for_each(|_| drop(h.frame()));
            println!("  a frame: {:?}, {} messages", t.elapsed() / 50, h.app.model.chats[p].messages.len());
        };
        frame(&mut h);
        h.app.materials = Some(Tab::Find);
        for q in ["記憶體", "搜尋", &format!("#{seq}")] {
            h.app.find.want.query = q.into();
            until(&mut h, q, &|w| w.model.found.as_ref().is_some_and(|f| f.want.query == q));
            println!("  {} found", h.app.model.found.as_ref().unwrap().n);
        }
        h.app.step(true);
        until(&mut h, "gone to", &|w| w.find.jump.is_none() && w.find.at.is_some());
        frame(&mut h);
        h.app.materials = None;
        h.settle();
        h.click(cpui::accesskit::Role::Button, tr!("回到最新"));
        until(&mut h, "let go", &|w| w.model.chats[p].messages.len() < MANY);
        frame(&mut h);
        crate::sys::thread::sleep(Duration::from_secs(1));
        println!("in the end {} MB", rss());
    }
}
