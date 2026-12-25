//! The box to write in: the words, who they go to, and what goes with them.

use crate::chat::WIDE;
use crate::icons;
use crate::look::{avatar, beside, look, tool, Icon, Look};
use crate::model::{Chat, Spell};
use crate::side::add_agent;
use crate::view::{Act, Draft, Window};
use cpui::{Align, FileDialog, Key, Place, Response, Side, Ui};
use serde_json::{json, Value};

/// The names offered while one is written after an @.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Mention {
    /// The byte the @ is at, up to the caret.
    at: std::ops::Range<usize>,
    pub names: Vec<String>,
    pick: usize,
    /// Escaped from, at this place: not offered again there.
    not: Option<usize>,
    /// The box takes the keyboard in the next frame.
    pub focus: bool,
    /// And its caret goes here; the end, if not said.
    caret: Option<usize>,
}

/// Where the @ of the name being written at `caret` is.
fn naming(text: &str, caret: usize) -> Option<usize> {
    let before = text.get(..caret)?;
    let at = before.rfind('@')?;
    let start = !before[..at].chars().next_back().is_some_and(char::is_alphanumeric);
    let name = before[at + 1..].chars().all(|c| c.is_alphanumeric() || "_-.".contains(c));
    (start && name).then_some(at)
}

/// A text with a mark around what is selected of it, or taken off again; and what to select then.
fn mark(text: &str, sel: std::ops::Range<usize>, with: &str) -> (std::ops::Range<usize>, String, std::ops::Range<usize>) {
    let n = with.len();
    if text[..sel.start].ends_with(with) && text[sel.end..].starts_with(with) {
        return (sel.start - n..sel.end + n, text[sel.clone()].into(), sel.start - n..sel.end - n);
    }
    let new = format!("{with}{}{with}", &text[sel.clone()]);
    (sel.clone(), new, sel.start + n..sel.end + n)
}

/// The lines selected made a list, or no longer.
fn listed(text: &str, sel: std::ops::Range<usize>, numbers: bool) -> (std::ops::Range<usize>, String) {
    let from = text[..sel.start].rfind('\n').map_or(0, |i| i + 1);
    let to = text[sel.end..].find('\n').map_or(text.len(), |i| sel.end + i);
    let mark = |i: usize| if numbers { format!("{}. ", i + 1) } else { "- ".into() };
    let lines: Vec<&str> = text[from..to].split('\n').collect();
    let all = lines.iter().enumerate().all(|(i, l)| l.starts_with(&mark(i)));
    let new: Vec<String> = lines.iter().enumerate().map(|(i, l)| if all { l[mark(i).len()..].into() } else { mark(i) + l }).collect();
    (from..to, new.join("\n"))
}

/// What is sent of a draft.
pub fn message(panel: &str, d: &Draft) -> Value {
    let mut m = json!({ "t": "ws_send", "panel": panel, "text": d.text.trim() });
    if !d.files.is_empty() {
        m["files"] = json!(d.files);
    }
    if !d.spells.is_empty() {
        m["spells"] = d.spells.iter().map(|s| json!({ "name": s.name, "prompt": s.prompt })).collect();
    }
    if let Some(s) = &d.skill {
        m["skill"] = json!(s);
    }
    // Only the doubts still quoted in what is sent.
    let doubts: Vec<u64> = d.doubts.iter().copied().filter(|n| d.text.lines().any(|l| l.trim_start().strip_prefix('>').and_then(|l| l.trim_start().strip_prefix("↩#")).is_some_and(|l| l.split(|c: char| !c.is_ascii_digit()).next() == Some(&n.to_string())))).collect();
    if !doubts.is_empty() {
        m["doubts"] = json!(doubts);
    }
    m
}

/// Who a drawing is asked of: the one named, else one at rest; none if there is nothing to draw, or
/// more than one is named.
fn artist(chat: &Chat, text: &str) -> Option<String> {
    let names = crate::model::named(text);
    let said = text.trim_start();
    let rest = said.strip_prefix('@').map_or(said, |r| r.split_once(char::is_whitespace).map_or("", |r| r.1));
    if names.iter().any(|n| *n != names[0]) || rest.trim().is_empty() {
        return None;
    }
    let mut there = chat.members.iter().filter(|m| !m.passing() && !m.muted);
    match names.first() {
        Some(n) => there.find(|m| m.alias.eq_ignore_ascii_case(n)),
        None => there.clone().find(|m| m.idle()).or_else(|| there.next()),
    }
    .map(|m| m.alias.clone())
}

/// Everyone still at work, on one line over the box: scrolling up never hides it.
fn busy_line(ui: &mut Ui<'_>, l: Look, chat: &Chat) {
    let all = chat.doing();
    if all.is_empty() {
        return;
    }
    let ground = ui.theme().background;
    ui.row().w_fill().h(24).px(2).gap(8).items_center().children(|ui| {
        ui.row().children(|ui| {
            for (i, m) in all.iter().flat_map(|x| &x.0).enumerate() {
                ui.key(&m.id, |ui| ui.row().size(20, 20).ml(if i > 0 { -5 } else { 0 }).center().rounded_full().bg(ground).children(|ui| avatar(ui, &m.kind, 18)));
            }
        });
        let ink = ui.theme().foreground;
        for (i, (who, what, step)) in all.iter().enumerate() {
            ui.key(i, |ui| {
                let names: Vec<String> = who.iter().map(|m| format!("@{}", m.alias)).collect();
                let dot = if i > 0 { "· " } else { "" };
                ui.text(format_args!("{dot}{} {what}", names.join("、"))).text_size(12.5).text_color(if *step { ink } else { l.dim }).truncate();
            });
        }
        if chat.members.iter().any(|m| !m.idle()) {
            ui.text("esc 全部停止").text_size(12.5).text_color(l.dim);
        }
    });
}

impl Window {
    pub fn composer(&mut self, ui: &mut Ui<'_>, panel: &str) {
        let l = look(ui);
        let away = self.away.is_some();
        // Dropped on the window, wherever: the daemon lets them in to the chat and says so.
        if !ui.dropped_files().is_empty() {
            let paths: Vec<_> = ui.dropped_files().iter().map(|p| p.to_string_lossy().into_owned()).collect();
            self.acts.push(Act::Send(json!({ "t": "files_grant", "panel": panel, "paths": paths })));
        }
        let mut draft = self.drafts.remove(panel).unwrap_or_default();
        // Out of the model while the box is drawn: its parts change the window.
        let Some(chat) = self.model.chats.remove(panel) else { return };
        // Enter sends, Shift+Enter starts a line; while a word is being composed (注音) Enter is
        // the input method's and doesn't come here.
        let composing = !ui.input().preedit.is_empty();
        let mut chosen = None;
        if !self.mention.names.is_empty() && !composing {
            let n = self.mention.names.len();
            if ui.take_key(Key::Down) {
                self.mention.pick = (self.mention.pick + 1) % n;
            }
            if ui.take_key(Key::Up) {
                self.mention.pick = (self.mention.pick + n - 1) % n;
            }
            if ui.take_key(Key::Tab) || (!ui.input().shift && ui.take_key(Key::Enter)) {
                chosen = Some(self.mention.pick);
            }
            if ui.take_key(Key::Escape) {
                self.mention.not = Some(self.mention.at.start);
            }
        }
        // Where it begins again from; gone from the chat meanwhile, there is nothing to go back to.
        let back = self.rewinding.as_ref().filter(|r| r.0 == panel).map(|r| chat.messages.iter().position(|m| m.id == r.1));
        if back == Some(None) {
            self.acts.push(Act::Rewind(None));
        }
        let back = back.flatten();
        let enter = ui.input().keys.contains(&Key::Enter) && !ui.input().shift && !composing;
        let mut go = false;
        let tall = if self.tall { (ui.window_size().1 * 0.6).max(160.0) } else { 0.0 };
        ui.column().w_fill().px(20).pb(18).items_center().children(|ui| {
            ui.column().w_fill().max_w(WIDE).gap(6).children(|ui| {
                busy_line(ui, l, &chat);
                if let Some(at) = back {
                    let n = chat.messages[at + 1..].iter().filter(|m| m.kind == "text").count();
                    ui.row().w_fill().h(30).px(10).gap(8).items_center().rounded(8).border(1, l.err.alpha(0.5)).children(|ui| {
                        ui.icon(icons::REWIND).size(13).text_color(l.err);
                        ui.text("從這則訊息重新開始").text_size(12.5).font_semibold();
                        ui.text(format_args!("這則和之後的 {n} 則訊息會被刪除 · 檔案變更不會復原")).text_size(12).text_color(l.dim).truncate();
                        ui.spacer();
                        if tool(ui, icons::CLOSE, "取消 rewind（Esc）", false).clicked() {
                            self.acts.push(Act::Rewind(None));
                        }
                    });
                }
                let (to, all) = chat.to(&draft.text);
                if !all && !draft.text.trim().is_empty() {
                    let who: Vec<String> = to.iter().map(|m| format!("@{}", m.alias)).collect();
                    ui.row().px(4).children(|ui| drop(ui.text(format_args!("→ {}", who.join(" "))).text_size(12).text_color(l.dim)));
                }
                let edge = l.line_strong;
                // In the dark the box shows by its ground alone until it is written in.
                let rest = edge.alpha(if ui.theme().is_dark() { 0.0 } else { 0.7 });
                let (lists, whole) = ui.column().w_fill().bg(l.field).rounded(16).border(1, rest).focus_within(|s| s.border(1, edge)).px(8).pt(9).pb(7).gap(4).children_with_response(|ui| {
                    let mut format = None;
                    if self.formats {
                        ui.row().w_fill().px(4).gap(1).children(|ui| {
                            for f in [(icons::BOLD, "粗體"), (icons::ITALIC, "斜體"), (icons::STRIKE, "刪除線"), (icons::CODE, "程式碼"), (icons::CODE_BLOCK, "程式碼區塊"), (icons::BULLETS, "清單"), (icons::NUMBERS, "編號清單")] {
                                if ui.key(f.1, |ui| tool(ui, f.0, f.1, false)).clicked() {
                                    format = Some(f.1);
                                }
                            }
                        });
                        ui.column().w_fill().h(1).bg(l.line).children(|_| {});
                    }
                    self.with_it(ui, &mut draft, l);
                    // As the line above says; not the one that ends a word of an input method. Before
                    // the box, which would let go of the keyboard with it.
                    if self.typing && !composing && back.is_some() && ui.take_key(Key::Escape) {
                        self.acts.push(Act::Rewind(None));
                    }
                    if self.typing && !composing && !away && chat.members.iter().any(|m| !m.idle()) && ui.take_key(Key::Escape) {
                        self.acts.push(Act::Send(json!({ "t": "ws_stop", "panel": panel })));
                    }
                    let input = ui.row().w_fill().px(7).children(|ui| {
                        let mut th = ui.theme().with_font_size(15);
                        th.muted_foreground = l.dim2;
                        ui.with_theme(th, |ui| {
                            let input = ui.text_input(&mut draft.text).placeholder("傳訊息（沒有 @ 就問全部 agent；Enter 送出，Shift+Enter 換行）").unframed().w_fill().autofocus();
                            if tall > 0.0 { input.multiline(1).h(tall).response() } else { input.multiline(1).max_rows(10).response() }
                        })
                    });
                    if std::mem::take(&mut self.mention.focus) {
                        ui.focus(&input);
                        let to = self.mention.caret.take().unwrap_or(draft.text.len());
                        ui.select_text(&input, to..to);
                    }
                    self.typing = input.focused();
                    if enter && input.changed() {
                        if let Some(at) = ui.text_selection(&input).map(|s| s.range().start).filter(|&at| at > 0 && draft.text.as_bytes().get(at - 1) == Some(&b'\n')) {
                            draft.text.remove(at - 1);
                            go = true;
                        }
                    }
                    self.offer(ui, &input, &chat, &draft.text);
                    if let Some(f) = format {
                        reformat(ui, &input, &draft.text, f);
                    }
                    let lists = ui.row().w_fill().h(32).gap(1).items_center().children(|ui| {
                        let lists = self.tools(ui, panel, &draft);
                        ui.spacer();
                        self.members(ui, panel, &chat, &draft.text, l);
                        let empty = draft.text.trim().is_empty() && draft.files.is_empty() && draft.spells.is_empty() && draft.skill.is_none();
                        let mut th = ui.theme();
                        (th.radius, th.control_height_sm, th.font_size_sm) = (16.0, 32.0, 14.0);
                        ui.with_theme(th, |ui| {
                            if chat.active && empty {
                                if ui.button("停止").icon(icons::STOP).icon_only().small().tooltip("停止所有 agent").clicked() {
                                    self.acts.push(Act::Send(json!({ "t": "ws_stop", "panel": panel })));
                                }
                            } else {
                                let send = ui.button("送出").icon(icons::UP).icon_only().small();
                                go |= if empty { send.disabled(true).tooltip("送出（Enter）").clicked() } else { send.primary().disabled(away).tooltip("送出（Enter）").clicked() };
                            }
                        });
                        lists
                    });
                    if let Some(i) = chosen {
                        self.write_name(ui, &input, i);
                    }
                    lists
                });
                self.lists(ui, lists, &whole, panel, &mut draft, l);
                // Its edges are the box too.
                self.mention.focus |= whole.clicked();
                if !self.mention.names.is_empty() {
                    if let Some(name) = self.names(ui, &whole, &chat, l) {
                        let new = format!("@{name} ");
                        let at = std::mem::take(&mut self.mention).at;
                        self.mention.caret = Some(at.start + new.len());
                        self.mention.focus = true;
                        draft.text.replace_range(at, &new);
                        ui.request_repaint();
                    }
                }
            });
        });
        let mut go = go;
        let drawing = go && draft.spells.iter().any(|s| s.name.eq_ignore_ascii_case("draw"));
        if drawing {
            // One agent draws, on the board that is open.
            match artist(&chat, &draft.text) {
                _ if !crate::web::there() => (go, _) = (false, self.acts.push(Act::NotYet("白板"))),
                Some(who) if !away => {
                    if crate::model::named(&draft.text).is_empty() {
                        draft.text = format!("@{who} {}", draft.text.trim_start());
                    }
                    self.boards.insert(panel.into());
                }
                Some(_) => {}
                None => (go, _) = (false, self.acts.push(Act::Say("請描述要畫的內容，並指定一位可用的 Agent".into()))),
            }
        }
        if go && !away && !(draft.text.trim().is_empty() && draft.files.is_empty()) {
            let mut m = message(panel, &draft);
            if back.is_some() {
                (m["t"], m["msg"]) = (json!("ws_rewind"), json!(self.rewinding.take().map(|r| r.1)));
                self.held = None;
            }
            self.send(m);
            draft = Draft::default();
        }
        self.drafts.insert(panel.into(), draft);
        self.model.chats.insert(panel.into(), chat);
    }

    /// What goes with the words: files, spells, a Skill. Each is taken off by a click.
    fn with_it(&mut self, ui: &mut Ui<'_>, d: &mut Draft, l: Look) {
        if d.files.is_empty() && d.spells.is_empty() && d.skill.is_none() {
            return;
        }
        ui.flow().w_fill().px(6).gap(6).children(|ui| {
            let chip = |ui: &mut Ui<'_>, icon: Icon, name: &str| {
                ui.key(name, |ui| {
                    let (_, r) = ui.row().h(26).px(8).gap(6).items_center().rounded(8).bg(l.lit(0.6)).hover(|s| s.bg(l.sel)).children_with_response(|ui| {
                        ui.icon(icon).size(12).text_color(l.dim);
                        ui.text(name.rsplit('/').next().unwrap_or(name)).text_size(12.5);
                        ui.icon(icons::CLOSE).size(11).text_color(l.dim);
                    });
                    ui.tooltip(&r, format_args!("拿掉「{name}」"));
                    r.clicked()
                })
            };
            d.files.retain(|f| !chip(ui, icons::ATTACH, f));
            d.spells.retain(|s| !chip(ui, icons::ASKS, &s.name));
            if d.skill.as_ref().is_some_and(|s| chip(ui, icons::SKILL, s)) {
                d.skill = None;
            }
        });
    }

    /// The buttons under the words; of these, the two that open a list over the box.
    fn tools(&mut self, ui: &mut Ui<'_>, panel: &str, d: &Draft) -> [Response; 2] {
        if tool(ui, icons::FORMAT, "格式", self.formats).clicked() {
            self.formats = !self.formats;
        }
        if tool(ui, icons::ATTACH, "引用檔案（也可以把檔案拖進來）", false).clicked() {
            ui.show_file_dialog(("files", panel), FileDialog::open_files().title("選擇檔案"));
        }
        if let Some(paths) = ui.file_dialog_result(("files", panel)) {
            let paths: Vec<_> = paths.iter().map(|p| p.to_string_lossy().into_owned()).collect();
            self.acts.push(Act::Send(json!({ "t": "files_grant", "panel": panel, "paths": paths })));
        }
        if tool(ui, icons::POLL, "發起投票：每個 agent 選一個並附理由", false).clicked() {
            self.acts.push(Act::PollForm);
        }
        let ask = tool(ui, icons::ASKS, "請 agent 寫成文件，或排成待辦、流程", !d.spells.is_empty());
        if ask.clicked() {
            self.search.clear();
        }
        let skill = tool(ui, icons::SKILL, "請 agent 用某個 Skill 回答", d.skill.is_some());
        if skill.clicked() {
            self.search.clear();
            self.acts.push(Act::Send(json!({ "t": "ws_skills", "panel": panel })));
        }
        let board = tool(ui, icons::BOARD.thick(17.0), "白板", self.boards.contains(panel));
        if board.hovered() || d.spells.iter().any(|s| s.name.eq_ignore_ascii_case("draw")) {
            // Most of what it takes is done by the time it is asked for.
            self.board_soon(ui, panel);
        }
        if board.clicked() {
            if !crate::web::there() {
                self.acts.push(Act::NotYet("白板"));
            } else if !self.boards.remove(panel) {
                self.boards.insert(panel.into());
                self.board_full = false;
            }
        }
        let (icon, tip) = if self.tall { (icons::ZOOM_OUT, "收回輸入框") } else { (icons::ZOOM_IN, "放大輸入框") };
        if tool(ui, icon, tip, self.tall).clicked() {
            self.tall = !self.tall;
            self.mention.focus = true;
        }
        [ask, skill]
    }

    fn lists(&mut self, ui: &mut Ui<'_>, [ask, skill]: [Response; 2], whole: &Response, panel: &str, d: &mut Draft, l: Look) {
        // A debate or a swarm needs more than a prompt: not from here yet.
        let spells: Vec<Spell> = self.model.spells.iter().filter(|s| s.action.is_empty() && !s.hidden && !s.retired()).cloned().collect();
        if let Some(s) = pick(ui, &ask, whole, &mut self.search, &spells, "搜尋指令…", "沒有符合的指令", l) {
            match d.spells.iter().position(|x| x.name == s.name) {
                Some(i) => drop(d.spells.remove(i)),
                None => d.spells.push(s),
            }
        }
        let none = vec![];
        let skills = self.model.skills.get(panel).unwrap_or(&none);
        if let Some(s) = pick(ui, &skill, whole, &mut self.search, skills, "搜尋 Skill…", "這些 agent 沒有可用的 Skill", l) {
            d.skill = Some(s.name);
        }
    }

    /// Who hears it, and what can be done with each.
    fn members(&mut self, ui: &mut Ui<'_>, panel: &str, chat: &Chat, text: &str, l: Look) {
        let (to, all) = chat.to(text);
        let (_, r) = ui.row().h(28).px(8).gap(6).mr(4).items_center().rounded(8).hover(|s| s.bg(l.lit(0.6))).children_with_response(|ui| {
            ui.row().mr(-2).children(|ui| {
                for (i, m) in to.iter().take(4).enumerate() {
                    // Each set apart from the one it lies on by a rim of the box's ground.
                    ui.key(&m.id, |ui| ui.row().size(20, 20).ml(if i > 0 { -8 } else { -2 }).center().rounded_full().bg(l.field).children(|ui| avatar(ui, &m.kind, 16)));
                }
            });
            let who = match (chat.members.len(), all) {
                (0, _) => "加入 agent".into(),
                (1, true) => format!("@{}", chat.members[0].alias),
                (n, true) => format!("everyone（{n} 位）"),
                _ => to.iter().map(|m| format!("@{}", m.alias)).collect::<Vec<_>>().join(" "),
            };
            beside(ui, |ui| drop(ui.text(who).text_size(12.5).text_color(l.dim).truncate()));
            ui.icon(icons::DROPDOWN).size(12).text_color(l.dim);
        });
        ui.popover(&r).side(Side::Top).align(Align::End).w(268).children(|ui| {
            for m in &chat.members {
                ui.key(&m.id, |ui| {
                    ui.row().w_fill().gap(8).items_center().children(|ui| {
                        avatar(ui, &m.kind, 24);
                        ui.column().w_fill().children(|ui| {
                            ui.text(format_args!("@{}{}", m.alias, if m.muted { "（靜音）" } else { "" })).text_size(14).font_semibold().truncate();
                            let used = (m.context_window > 0).then(|| format!("Context {:.0}%", m.context_used as f64 * 100.0 / m.context_window as f64));
                            let what = if m.waits() { "等你核准".into() } else if !m.idle() { "回覆中".into() } else { used.unwrap_or_else(|| m.runs().into()) };
                            ui.text(what).text_size(11.5).text_color(l.dim);
                        });
                        if m.idle() {
                            if tool(ui, icons::ZOOM_OUT.at(15.0), "壓縮它的記憶", false).clicked() {
                                self.acts.push(Act::Send(json!({ "t": "ws_compact", "panel": panel, "member": m.id })));
                            }
                        } else if tool(ui, icons::STOP.at(12.0), "停止它", false).clicked() {
                            self.acts.push(Act::Send(json!({ "t": "ws_stop_agent", "panel": panel, "member": m.id })));
                        }
                        let (icon, tip) = if m.muted { (icons::MUTED.at(15.0), "解除靜音") } else { (icons::UNMUTED.at(15.0), "靜音") };
                        if tool(ui, icon, tip, m.muted).clicked() {
                            self.acts.push(Act::Send(json!({ "t": "ws_mute", "panel": panel, "member": m.id, "on": !m.muted })));
                        }
                        if tool(ui, icons::CLOSE.at(15.0), "移出聊天", false).clicked() {
                            ui.close_popover();
                            self.acts.push(crate::side::remove_agent(panel, m));
                        }
                    });
                });
            }
            ui.column().w_fill().h(1).bg(l.line).children(|_| {});
            ui.column().w_fill().mx(-8).mb(-8).children(|ui| {
                add_agent(ui, &mut self.acts, panel, &chat.members);
                if ui.menu_item("設定").icon(icons::SETTINGS).clicked() {
                    ui.close_popover();
                    self.acts.push(Act::ChatSettings(panel.into(), crate::settings::Of::Chat));
                }
            });
        });
    }

    /// Looks whether a name is being written, for the list of them.
    fn offer(&mut self, ui: &mut Ui<'_>, input: &Response, chat: &Chat, text: &str) {
        let caret = ui.text_selection(input).filter(|s| s.range().is_empty() && input.focused()).map(|s| s.caret.min(text.len()));
        let at = caret.and_then(|c| Some((naming(text, c)?, c)));
        let m = &mut self.mention;
        if m.not != at.map(|a| a.0) {
            m.not = None;
        }
        let names = match at.filter(|_| m.not.is_none()) {
            Some((from, to)) => {
                let part = text[from + 1..to].to_lowercase();
                m.at = from..to;
                chat.members.iter().map(|m| m.alias.clone()).chain((chat.members.len() > 1).then(|| "all".into())).filter(|n: &String| n.to_lowercase().starts_with(&part)).collect()
            }
            None => vec![],
        };
        if names != m.names {
            (m.names, m.pick) = (names, 0);
            ui.request_repaint();
        }
    }

    fn write_name(&mut self, ui: &mut Ui<'_>, input: &Response, i: usize) {
        if let Some(name) = self.mention.names.get(i) {
            ui.replace_text(input, self.mention.at.clone(), &format!("@{name} "));
            ui.focus(input);
        }
        self.mention.names.clear();
    }

    fn names(&mut self, ui: &mut Ui<'_>, whole: &Response, chat: &Chat, l: Look) -> Option<String> {
        let at = Place::Anchored { anchor: whole.rect(), side: Side::Top, align: Align::Start };
        let mut clicked = None;
        ui.overlay_for(whole, at).w(220).p(4).bg(l.field).border(1, l.line).rounded(10).shadow(18, 6, cpui::Color::hex(0).alpha(0.35)).children(|ui| {
            for (i, name) in self.mention.names.iter().enumerate() {
                ui.key(name, |ui| {
                    let m = chat.members.iter().find(|m| m.alias == *name);
                    let row = ui.row().w_fill().h(30).px(8).gap(9).items_center().rounded(7).when(i == self.mention.pick, |r| r.bg(l.sel));
                    let (_, r) = row.hover(|s| s.bg(l.sel)).children_with_response(|ui| {
                        match m {
                            Some(m) => avatar(ui, &m.kind, 18),
                            None => ui.row().size(18, 18).rounded_full().bg(l.line_strong).center().children(|ui| drop(ui.text("＊").text_size(10).font_bold().text_color(cpui::Color::hex(0xffffff)))),
                        }
                        ui.text(format_args!("@{name}")).text_size(12.5);
                        ui.spacer();
                        ui.text(m.map_or("所有 agent", |m| m.runs())).text_size(11).text_color(l.dim).truncate();
                    });
                    if r.clicked() {
                        clicked = Some(i);
                    }
                });
            }
        });
        clicked.map(|i| self.mention.names[i].clone())
    }
}

fn reformat(ui: &mut Ui<'_>, input: &Response, text: &str, how: &str) {
    let Some(sel) = ui.text_selection(input).map(|s| s.range()).filter(|r| text.get(r.clone()).is_some()) else { return };
    let (range, new, select) = match how {
        "清單" | "編號清單" => {
            let (range, new) = listed(text, sel, how == "編號清單");
            let end = range.start + new.len();
            (range, new, end..end)
        }
        "程式碼區塊" => {
            let new = format!("```\n{}\n```", &text[sel.clone()]);
            let select = sel.start + 4..sel.end + 4;
            (sel, new, select)
        }
        _ => mark(text, sel, match how { "粗體" => "**", "斜體" => "*", "刪除線" => "~~", _ => "`" }),
    };
    ui.replace_text(input, range, &new);
    ui.select_text(input, select);
    ui.focus(input);
}

/// A list to search over the box, as wide as it, of names and what each is; the one chosen.
#[allow(clippy::too_many_arguments)]
fn pick(ui: &mut Ui<'_>, by: &Response, whole: &Response, search: &mut String, of: &[Spell], hint: &str, none: &str, l: Look) -> Option<Spell> {
    let mut th = ui.theme();
    (th.surface, th.spacing) = (l.field, 4.0);
    ui.with_theme(th, |ui| ui.popover(by).by(whole).side(Side::Top).align(Align::Start).w(whole.rect().w).children(|ui| {
        ui.text_input(search).placeholder(hint).w_fill().autofocus();
        let part = search.to_lowercase();
        let found: Vec<&Spell> = of.iter().filter(|s| s.name.to_lowercase().contains(&part) || s.description.to_lowercase().contains(&part)).collect();
        if found.is_empty() {
            ui.row().px(8).py(6).children(|ui| drop(ui.text(none).text_size(12.5).text_color(l.dim)));
        }
        let mut chosen = None;
        ui.scroll().w_fill().max_h(280).children(|ui| {
            for s in found {
                ui.key(&s.name, |ui| {
                    let (_, r) = ui.row().w_fill().h(29).px(6).gap(8).items_center().rounded(7).hover(|x| x.bg(l.sel)).children_with_response(|ui| {
                        ui.text(&s.name).text_size(13).font_semibold();
                        let what = s.what();
                        ui.text(what.lines().next().unwrap_or_default()).text_size(12).text_color(l.dim).truncate();
                    });
                    if r.clicked() {
                        chosen = Some(s.clone());
                        ui.close_popover();
                    }
                });
            }
        });
        chosen
    }))?
}

