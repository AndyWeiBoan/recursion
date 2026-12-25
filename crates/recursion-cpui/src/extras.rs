//! What agents may use — Skills, MCP servers, guidance files, rules — over three layers, the
//! project's, a chat's and an agent's, the nearest one's say (ui/src/PickList.tsx); and the app's
//! own of them, copied in from the CLIs (ui/src/Mcp.tsx, ui/src/Library.tsx).

use crate::icons;
use crate::look::{dot, flick, look, tool, Look};
use crate::model::{Piece, Server};
use crate::settings::{hint, label, mark, row, rule, small, value};
use crate::view::{Act, Window};
use cpui::{Color, Ui};
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Skills,
    Mcp,
    Guides,
    Rules,
}

pub const KINDS: [Kind; 4] = [Kind::Skills, Kind::Mcp, Kind::Guides, Kind::Rules];

impl Kind {
    pub fn name(self) -> &'static str {
        ["Skills", "MCP", tr!("指示"), tr!("規則")][self as usize]
    }
    fn icon(self) -> crate::look::Icon {
        [icons::SKILL, icons::PLUG, icons::DOC, icons::FLAG][self as usize]
    }
    /// Its name among a chat's and an agent's settings.
    pub fn field(self) -> &'static str {
        ["skills", "mcp", "guides", "rule_picks"][self as usize]
    }
    /// The library's word for it.
    fn library(self) -> &'static str {
        if self == Kind::Skills { "skill" } else { "rule" }
    }
}

/// `base` as a layer over it has it: what it names is on or off by it.
pub fn layered(base: &[String], own: &Value) -> Vec<String> {
    let mut out = base.to_vec();
    for (id, on) in own.as_object().into_iter().flatten() {
        out.retain(|x| x != id);
        if on == true {
            out.push(id.clone());
        }
    }
    out
}

/// What a layer says once `ids` are on or off in it: only what differs from the one above.
fn with(base: &[String], own: &Value, ids: &[String], on: bool) -> Value {
    let mut all: Map<String, Value> = own.as_object().cloned().unwrap_or_default();
    for id in ids {
        if on == base.contains(id) {
            all.remove(id);
        } else {
            all.insert(id.clone(), json!(on));
        }
    }
    Value::Object(all)
}

/// One to turn on or off.
struct Item {
    id: String,
    lead: Option<Color>,
    note: String,
}

/// A text being read: a guidance file's, a Skill's or a rule's.
#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    pub key: String,
    pub title: String,
}

/// An MCP server being written.
#[derive(Debug, Default)]
pub struct Form {
    old: Option<String>,
    name: String,
    http: bool,
    command: String,
    args: String,
    url: String,
    sse: bool,
    /// A name, its value, and whether there is one kept that isn't shown.
    env: Vec<(String, String, bool)>,
    headers: Vec<(String, String, bool)>,
}

impl Form {
    fn of(name: &str, s: &Server) -> Form {
        let kept = |m: &Value| m.as_object().into_iter().flatten().map(|(k, _)| (k.clone(), String::new(), true)).collect();
        Form { old: Some(name.into()), name: name.into(), http: !s.url.is_empty(), command: s.command.clone(), args: s.args.join("\n"), url: s.url.clone(), sse: s.sse, env: kept(&s.env), headers: kept(&s.headers) }
    }

    fn named(&self) -> bool {
        let n = self.name.trim();
        !n.is_empty() && n != "recursion" && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    }

    fn ready(&self) -> bool {
        let url = self.url.trim();
        self.named() && if self.http { url.starts_with("http://") || url.starts_with("https://") } else { !self.command.trim().is_empty() }
    }

    fn save(&self) -> Value {
        // A value kept goes back as null: this window never had it.
        let pairs = |all: &[(String, String, bool)]| -> Value {
            all.iter().filter(|(k, ..)| !k.trim().is_empty()).map(|(k, v, kept)| (k.trim().to_string(), if *kept && v.is_empty() { Value::Null } else { json!(v) })).collect::<Map<_, _>>().into()
        };
        let server = match self.http {
            true => json!({ "url": self.url.trim(), "headers": pairs(&self.headers), "sse": self.sse }),
            false => json!({ "command": self.command.trim(), "args": self.args.lines().map(str::trim).filter(|a| !a.is_empty()).collect::<Vec<_>>(), "env": pairs(&self.env) }),
        };
        json!({ "t": "mcp_save", "name": self.name.trim(), "old": self.old, "server": server })
    }
}

#[derive(Default)]
pub struct State {
    /// The list folded out, of a chat's or an agent's.
    pub open: Option<Kind>,
    query: String,
    pub reading: Option<Reading>,
    /// The app's page: which of its kinds, those ticked to be copied in, the server whose failure
    /// is shown, the one being written.
    pub tab: Option<Kind>,
    ticks: BTreeSet<String>,
    why: Option<String>,
    form: Option<Form>,
}

fn status(s: &Server, l: Look) -> (Color, String) {
    match s.state.as_str() {
        "ok" => (l.ok, tr!("已連線 · {} 個工具", s.tools)),
        "failed" => (l.err, tr!("連不上").into()),
        "testing" => (l.warn, tr!("連線測試中…").into()),
        _ => (l.dim2, tr!("還沒測試").into()),
    }
}

fn short(path: &str) -> String {
    let home = std::env::home_dir().unwrap_or_default();
    std::path::Path::new(path).strip_prefix(&home).map_or(path.into(), |rest| format!("~/{}", rest.display()))
}

fn from(s: &str) -> String {
    match s {
        "" => tr!("自己新增").into(),
        "codex" => "Codex".into(),
        "claude" => tr!("Claude · 所有專案").into(),
        s => format!("Claude · {}", short(s.trim_start_matches("claude:"))),
    }
}

fn tag(ui: &mut Ui<'_>, l: Look, text: &str, ink: Color) {
    ui.row().px(6).h(18).items_center().rounded(5).bg(l.lit(0.6)).children(|ui| drop(ui.text(text).text_size(11).text_color(ink)));
}

/// The line over a list: what to look for in it, and what is at its right.
fn search(ui: &mut Ui<'_>, l: Look, indent: u32, query: &mut String, of: &str, right: impl FnOnce(&mut Ui<'_>)) {
    ui.row().w_fill().h(42).pl(indent).pr(14).gap(8).items_center().children(|ui| {
        ui.icon(icons::SEARCH).size(14).text_color(l.dim);
        ui.row().w_fill().children(|ui| ui.text_input(query).placeholder(tr!("找 {of}")).unframed().w_fill().response());
        right(ui);
    });
    rule(ui, l);
}

fn word(ui: &mut Ui<'_>, text: &str, can: bool) -> bool {
    ui.button(text).ghost().small().disabled(!can).clicked()
}

impl Window {
    /// What the settings show of these, asked for when they open.
    pub fn ask_extras(&mut self, session: Option<&str>) {
        self.set.extras.query.clear();
        self.send(json!({ "t": "mcp_list" }));
        for kind in ["skill", "rule"] {
            self.send(json!({ "t": "library_list", "kind": kind }));
        }
        if let Some(s) = session {
            self.send(json!({ "t": "guides_list", "session": s }));
        }
    }

    /// What the project of `panel` turned on of a kind.
    pub fn of_project_on(&self, panel: &str, kind: Kind) -> Vec<String> {
        let Some(p) = self.project_of(panel) else { return vec![] };
        match kind {
            Kind::Guides => self.model.guides.get(&p.id).map(|g| g.1.clone()).unwrap_or_default(),
            _ => p.raw[if kind == Kind::Rules { "rules" } else { kind.field() }].as_array().into_iter().flatten().filter_map(|v| v.as_str()).map(str::to_string).collect(),
        }
    }

    /// All there are to turn on; none yet while they haven't come.
    fn items(&self, panel: &str, kind: Kind, l: Look) -> Option<Vec<Item>> {
        Some(match kind {
            Kind::Mcp => self.model.servers.as_ref()?.iter().map(|(n, s)| (n, status(s, l))).map(|(n, (c, note))| Item { id: n.clone(), lead: Some(c), note }).collect(),
            Kind::Guides => self.model.guides.get(&self.project_of(panel)?.id)?.0.iter().map(|g| Item { id: g.path.clone(), lead: None, note: tr!("{} 行", g.lines) }).collect(),
            _ => {
                let note = |p: &Piece| if p.paths.is_empty() { p.description.lines().next().unwrap_or_default().to_string() } else { tr!("只在 {}", p.paths.join(", ")) };
                self.model.library.get(kind.library())?.0.iter().map(|p| Item { id: p.name.clone(), lead: None, note: note(p) }).collect()
            }
        })
    }

    /// A row for each kind, with how many are on, folding out its list. `own`: this layer's say,
    /// over `base`; `from`: which layer above it is that turned one on or off.
    pub fn extras(&mut self, ui: &mut Ui<'_>, l: Look, deep: bool, panel: &str, own: &Value, base: impl Fn(&Window, Kind) -> Vec<String>, from: impl Fn(Kind, &str) -> &'static str, save: impl Fn(Kind, Value) -> Act) {
        for (i, kind) in KINDS.into_iter().enumerate() {
            ui.key(kind.name(), |ui| {
                if i > 0 {
                    rule(ui, l);
                }
                let (base, own) = (base(self, kind), &own[kind.field()]);
                let items = self.items(panel, kind, l);
                let mut on = layered(&base, own);
                if kind == Kind::Guides {
                    on.retain(|p| items.iter().flatten().any(|i| i.id == *p));
                }
                let open = self.set.extras.open == Some(kind);
                let n = if kind == Kind::Guides && items.is_none() { String::new() } else { tr!("開了 {} 個", on.len()) };
                if row(ui, l, deep, mark(kind.icon(), l), kind.name(), |ui| value(ui, l, &n, open)).clicked() {
                    self.set.extras.open = if open { None } else { Some(kind) };
                    self.set.extras.query.clear();
                }
                if open {
                    rule(ui, l);
                    ui.column().w_fill().bg(l.lit(0.25)).children(|ui| self.list(ui, l, if deep { 68 } else { 44 }, panel, kind, items, &base, own, |id| from(kind, id), |v| save(kind, v)));
                }
            });
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn list(&mut self, ui: &mut Ui<'_>, l: Look, indent: u32, panel: &str, kind: Kind, items: Option<Vec<Item>>, base: &[String], own: &Value, from: impl Fn(&str) -> &'static str, save: impl Fn(Value) -> Act) {
        let Some(items) = items else {
            ui.row().w_fill().h(60).center().children(|ui| drop(ui.spinner()));
            return;
        };
        let mut manage = false;
        if items.is_empty() {
            ui.row().w_fill().pl(indent).pr(14).py(14).gap(10).items_center().children(|ui| {
                let none = match kind {
                    Kind::Guides => tr!("這個資料夾裡沒有指示檔（AGENTS.md、CLAUDE.md）。").to_string(),
                    Kind::Mcp => tr!("還沒有任何 MCP。").into(),
                    k => tr!("Recursion 裡還沒有{}，按「管理…」導入。", if k == Kind::Skills { " Skills" } else { tr!("規則") }),
                };
                hint(ui, l, &none);
                manage = kind != Kind::Guides && small(ui, tr!("管理…"), true);
            });
        } else {
            let on = |id: &String| own[id.as_str()].as_bool().unwrap_or_else(|| base.contains(id));
            let q = self.set.extras.query.trim().to_lowercase();
            let shown: Vec<&Item> = items.iter().filter(|i| i.id.to_lowercase().contains(&q)).collect();
            let ids: Vec<String> = shown.iter().map(|i| i.id.clone()).collect();
            let lit = ids.iter().filter(|id| on(id)).count();
            let mut all = None;
            search(ui, l, indent, &mut self.set.extras.query, if kind == Kind::Guides { tr!("many§檔案") } else { kind.name() }, |ui| {
                if items.len() > 1 {
                    if word(ui, tr!("全選"), lit < ids.len()) {
                        all = Some(true);
                    }
                    if word(ui, tr!("全不選"), lit > 0) {
                        all = Some(false);
                    }
                }
                manage = kind != Kind::Guides && word(ui, tr!("管理…"), true);
            });
            if let Some(on) = all {
                self.acts.push(save(with(base, own, &ids, on)));
            }
            ui.scroll().w_fill().max_h(330).children(|ui| {
                for (i, item) in shown.iter().enumerate() {
                    ui.key(&item.id, |ui| {
                        if i > 0 {
                            rule(ui, l);
                        }
                        ui.row().w_fill().h(42).pl(indent).pr(14).gap(8).items_center().children(|ui| {
                            if let Some(c) = item.lead {
                                dot(ui, 7.0, c);
                            }
                            ui.row().max_w(150).children(|ui| drop(ui.text(&item.id).text_size(13.5).truncate()));
                            if own[item.id.as_str()].is_boolean() {
                                ui.text(tr!("自己設定")).text_size(12).text_color(l.fg2);
                                if word(ui, tr!("還原"), true) {
                                    self.acts.push(save(with(base, own, std::slice::from_ref(&item.id), base.contains(&item.id))));
                                }
                            } else {
                                ui.text(from(&item.id)).text_size(12).text_color(l.dim2);
                            }
                            ui.row().w_fill().children(|ui| drop(ui.text(&item.note).text_size(12).text_color(l.dim).truncate()));
                            if kind != Kind::Mcp && tool(ui, icons::PREVIEW.at(15.0), &tr!("預覽 {}", item.id), false).clicked() {
                                self.read(panel, kind, &item.id);
                            }
                            let now = on(&item.id);
                            if flick(ui, now, &item.id) {
                                self.acts.push(save(with(base, own, std::slice::from_ref(&item.id), !now)));
                            }
                        });
                    });
                }
                if shown.is_empty() {
                    ui.row().w_fill().h(42).center().children(|ui| drop(ui.text(tr!("沒有符合的")).text_size(12.5).text_color(l.dim)));
                }
            });
            rule(ui, l);
            ui.row().w_fill().pl(indent).pr(14).py(9).children(|ui| {
                hint(ui, l, match kind {
                    Kind::Guides => tr!("沒自己設定的跟著上一層。勾的檔案會插進給 agent 的提示裡，Claude 和 Codex 都會讀到。"),
                    Kind::Rules => tr!("沒自己設定的跟著上一層。開了的規則下一則訊息就生效。"),
                    _ => tr!("沒自己設定的跟著上一層。改了之後，agent 會在閒下來時接回原本的對話重開。"),
                })
            });
        }
        if manage {
            self.set.extras.tab = Some(kind);
            self.acts.push(Act::Settings(crate::settings::Page::Extras));
        }
    }

    fn read(&mut self, panel: &str, kind: Kind, id: &str) {
        let key = match (kind, self.project_of(panel).map(|p| p.id.clone())) {
            (Kind::Guides, Some(s)) => {
                self.acts.push(Act::Quiet(json!({ "t": "guide_read", "session": s, "path": id })));
                format!("{s}/{id}")
            }
            _ => {
                self.acts.push(Act::Quiet(json!({ "t": "library_read", "kind": kind.library(), "name": id, "path": null })));
                format!("{}/{id}/", kind.library())
            }
        };
        self.model.texts.remove(&key);
        self.acts.push(Act::Read(Reading { key, title: id.into() }));
    }

    pub fn reading(&mut self, ui: &mut Ui<'_>) {
        let Some(r) = self.set.extras.reading.clone() else { return };
        let l = look(ui);
        ui.dialog("reading").pane(680.0, 600.0).children(|ui| {
            ui.column().fill().children(|ui| {
                ui.row().w_fill().h(48).pl(20).pr(12).items_center().children(|ui| {
                    ui.text(&r.title).text_size(14).font_semibold().truncate();
                    ui.spacer();
                    if tool(ui, icons::CLOSE, tr!("關閉預覽"), false).clicked() {
                        ui.close_dialog("reading");
                    }
                });
                rule(ui, l);
                ui.scroll().fill().px(20).py(14).gap(8).children(|ui| match self.model.texts.get(&r.key) {
                    Some(t) => drop(crate::markdown::show(ui, &crate::markdown::parse(t), 13.5)),
                    None => drop(ui.spinner()),
                });
            });
        });
        if !ui.is_dialog_open("reading") {
            self.set.extras.reading = None;
        }
    }

    /// The app's page: what Recursion has of its own, and what the CLIs have to be copied in.
    pub fn resources(&mut self, ui: &mut Ui<'_>, l: Look) {
        let tab = self.set.extras.tab.unwrap_or(Kind::Mcp);
        ui.row().gap(2).children(|ui| {
            for k in [Kind::Mcp, Kind::Skills, Kind::Rules] {
                ui.key(k.name(), |ui| {
                    let on = k == tab;
                    let ink = if on { ui.theme().foreground } else { l.dim };
                    let (_, r) = ui.row().h(28).px(10).items_center().rounded(8).when(on, |r| r.bg(l.lit(0.6))).hover(|s| s.bg(l.lit(0.6))).children_with_response(|ui| drop(ui.text(k.name()).text_size(13).text_color(ink)));
                    if r.clicked() {
                        let e = &mut self.set.extras;
                        (e.tab, e.form, e.query) = (Some(k), None, String::new());
                        e.ticks.clear();
                    }
                });
            }
        });
        if tab == Kind::Mcp { self.servers(ui, l) } else { self.library(ui, l, tab) }
        hint(ui, l, tr!("從 Git repo 收、從資料夾導入和自己寫，在 CPUI 版還沒接上，先在 Recursion 裡做；做好的這裡一樣看得到。"));
    }

    fn servers(&mut self, ui: &mut Ui<'_>, l: Look) {
        hint(ui, l, tr!("MCP 是給 agent 的額外工具。這裡是 Recursion 自己的一份；每個專案、聊天和 agent 再各自選要用哪些。"));
        let Some(all) = self.model.servers.clone() else {
            ui.spinner();
            return;
        };
        ui.column().w_fill().gap(6).children(|ui| {
            label(ui, tr!("Recursion 的 MCP"));
            if all.is_empty() && self.set.extras.form.is_none() {
                hint(ui, l, tr!("還沒有。可以從下面導入，或自己新增。"));
            }
            for (name, s) in &all {
                ui.key(name, |ui| {
                    if self.set.extras.form.as_ref().is_some_and(|f| f.old.as_ref() == Some(name)) {
                        return self.write_server(ui, l);
                    }
                    let (color, line) = status(s, l);
                    ui.row().w_fill().px(12).py(10).gap(10).items_center().rounded(10).border(1, l.line).children(|ui| {
                        dot(ui, 8.0, color);
                        ui.column().w_fill().gap(3).children(|ui| {
                            ui.row().w_fill().gap(8).items_center().children(|ui| {
                                ui.text(name).text_size(13.5).font_semibold();
                                tag(ui, l, &from(&s.from), l.dim);
                            });
                            ui.text(s.what()).mono().text_size(12).text_color(l.dim).truncate().w_fill();
                            ui.row().gap(6).items_center().children(|ui| {
                                ui.text(&line).text_size(12).text_color(if s.state == "failed" { l.err } else { l.dim });
                                let open = self.set.extras.why.as_ref() == Some(name);
                                if s.state == "failed" && !s.error.is_empty() && word(ui, if open { tr!("收合") } else { tr!("看原因") }, true) {
                                    self.set.extras.why = if open { None } else { Some(name.clone()) };
                                }
                            });
                            if s.state == "failed" && self.set.extras.why.as_ref() == Some(name) {
                                ui.text(&s.error).mono().text_size(12).text_color(l.fg2).w_fill();
                            }
                        });
                        if small(ui, if s.state == "failed" { tr!("重試") } else { tr!("測試") }, s.state != "testing") {
                            self.acts.push(Act::Send(json!({ "t": "mcp_test", "name": name })));
                        }
                        if tool(ui, icons::EDIT, &tr!("編輯 {name}"), false).clicked() {
                            self.set.extras.form = Some(Form::of(name, s));
                        }
                        if tool(ui, icons::CLOSE, &tr!("刪除 {name}"), false).clicked() {
                            self.acts.push(Act::Sure { title: tr!("刪除 MCP「{name}」？"), text: tr!("用它的 agent 之後就沒有這些工具了。Claude、Codex 自己的設定不受影響。").into(), yes: tr!("刪除").into(), then: json!({ "t": "mcp_remove", "name": name }) });
                        }
                    });
                });
            }
            match &self.set.extras.form {
                Some(f) if f.old.is_none() => self.write_server(ui, l),
                _ => {
                    if ui.button(tr!("新增 MCP")).icon(icons::ADD).ghost().small().clicked() {
                        self.set.extras.form = Some(Form::default());
                    }
                }
            }
        });
        let found = self.model.found_servers.clone();
        ui.column().w_fill().gap(6).children(|ui| {
            label(ui, tr!("在 Claude、Codex 找到的"));
            hint(ui, l, if found.is_empty() { tr!("Claude 和 Codex 都還沒設定 MCP。") } else { tr!("勾選要複製進來的。這是複製：之後 CLI 那邊改了，這裡會標「有不同」，再導入一次就會更新。") });
            for (name, s, state) in &found {
                let key = format!("{}\n{name}", s.from);
                ui.key(&key, |ui| self.found(ui, l, &key, name, &from(&s.from), &s.what(), state, None));
            }
            let picks: Vec<Value> = found.iter().filter(|(n, s, _)| self.set.extras.ticks.contains(&format!("{}\n{n}", s.from))).map(|(n, s, _)| json!([n, s.from])).collect();
            if !found.is_empty() && small(ui, &tr!("導入勾選的（{}）", picks.len()), !picks.is_empty()) {
                self.acts.push(Act::Send(json!({ "t": "mcp_import", "picks": picks })));
                self.set.extras.ticks.clear();
            }
        });
    }

    /// One found on this computer, to tick.
    #[allow(clippy::too_many_arguments)]
    fn found(&mut self, ui: &mut Ui<'_>, l: Look, key: &str, name: &str, from: &str, what: &str, state: &str, read: Option<Kind>) {
        ui.row().w_fill().h(48).px(12).gap(10).items_center().rounded(9).border(1, l.line).children(|ui| {
            let mut on = self.set.extras.ticks.contains(key);
            if ui.checkbox(&mut on, "").aria_label(name).changed() {
                self.set.extras.ticks.remove(key);
                if on {
                    self.set.extras.ticks.insert(key.into());
                }
            }
            ui.column().w_fill().gap(1).children(|ui| {
                ui.row().w_fill().gap(8).items_center().children(|ui| {
                    ui.text(name).text_size(13).font_semibold().truncate();
                    tag(ui, l, from, l.dim);
                    match state {
                        "same" => tag(ui, l, tr!("已導入"), l.dim),
                        "changed" => tag(ui, l, tr!("有不同"), l.warn),
                        _ => {}
                    }
                });
                ui.text(what).text_size(12).text_color(l.dim).truncate().w_fill();
            });
            if let Some(kind) = read {
                if tool(ui, icons::PREVIEW.at(15.0), &tr!("預覽 {name}"), false).clicked() {
                    self.acts.push(Act::Quiet(json!({ "t": "library_read", "kind": kind.library(), "name": null, "path": key })));
                    self.acts.push(Act::Read(Reading { key: format!("{}//{key}", kind.library()), title: name.into() }));
                }
            }
        });
    }

    fn write_server(&mut self, ui: &mut Ui<'_>, l: Look) {
        let Some(f) = &mut self.set.extras.form else { return };
        let (mut done, mut save) = (false, false);
        ui.column().w_fill().p(14).gap(8).rounded(10).border(1, l.line_strong).children(|ui| {
            label(ui, tr!("名字"));
            ui.text_input(&mut f.name).placeholder("github").w_fill().autofocus();
            let bad = !f.name.is_empty() && !f.named();
            ui.text(tr!("英文、數字、- 或 _，不能叫 recursion。")).text_size(12).text_color(if bad { l.err } else { l.dim });
            ui.row().gap(6).children(|ui| {
                for (http, name) in [(false, tr!("本機程式")), (true, tr!("網址"))] {
                    let b = ui.button(name).small();
                    if (if f.http == http { b.outline() } else { b.ghost() }).clicked() {
                        f.http = http;
                    }
                }
            });
            if f.http {
                label(ui, tr!("網址"));
                ui.text_input(&mut f.url).placeholder("https://…/mcp").w_fill();
                ui.checkbox(&mut f.sse, tr!("舊版 SSE 傳輸（Codex 不支援）"));
                pairs(ui, l, tr!("HTTP 標頭"), tr!("例如 Authorization：Bearer 你的 key。存進來後不再顯示；留空就是不改。"), &mut f.headers);
            } else {
                label(ui, tr!("指令"));
                ui.text_input(&mut f.command).placeholder("npx").w_fill();
                label(ui, tr!("參數（一行一個）"));
                ui.text_input(&mut f.args).placeholder("-y\n@modelcontextprotocol/server-github").multiline(3).max_rows(8).w_fill();
                pairs(ui, l, tr!("環境變數"), tr!("像 API key 這類值，存進來後不再顯示；留空就是不改。"), &mut f.env);
            }
            ui.row().w_fill().gap(8).children(|ui| {
                ui.spacer();
                done = ui.button(tr!("取消")).ghost().small().clicked();
                save = ui.button(tr!("儲存並測試")).primary().small().disabled(!f.ready()).clicked();
            });
        });
        if save {
            self.acts.push(Act::Send(f.save()));
        }
        if save || done {
            self.set.extras.form = None;
        }
    }

    fn library(&mut self, ui: &mut Ui<'_>, l: Look, kind: Kind) {
        let noun = kind.name();
        let Some((items, found)) = self.model.library.get(kind.library()).cloned() else {
            ui.spinner();
            return;
        };
        ui.column().w_fill().gap(6).children(|ui| {
            label(ui, &tr!("Recursion 的 {noun}"));
            if items.is_empty() {
                hint(ui, l, tr!("還沒有。從下面勾選導入。"));
            }
            for i in &items {
                ui.key(&i.name, |ui| {
                    ui.row().w_fill().h(50).pl(12).pr(8).gap(8).items_center().rounded(9).border(1, l.line).children(|ui| {
                        ui.column().w_fill().gap(1).children(|ui| {
                            ui.row().w_fill().gap(8).items_center().children(|ui| {
                                ui.text(&i.name).text_size(13).font_semibold().truncate();
                                if i.changed {
                                    tag(ui, l, if i.repo.is_empty() { tr!("有不同") } else { tr!("有新版") }, l.warn);
                                }
                                if i.missing {
                                    tag(ui, l, tr!("原本的不見了"), l.dim);
                                }
                                if i.own {
                                    tag(ui, l, tr!("自己的"), l.dim);
                                }
                                if !i.repo.is_empty() {
                                    tag(ui, l, &i.repo, l.dim);
                                }
                            });
                            ui.text(i.description.lines().next().unwrap_or("—")).text_size(12).text_color(l.dim).truncate().w_fill();
                        });
                        if tool(ui, icons::PREVIEW.at(15.0), &tr!("預覽 {}", i.name), false).clicked() {
                            self.read("", kind, &i.name);
                        }
                        if i.changed && small(ui, tr!("重新導入"), true) {
                            self.acts.push(Act::Send(json!({ "t": "library_import", "kind": kind.library(), "paths": [i.from] })));
                        }
                        if tool(ui, icons::CLOSE, &tr!("移除 {}", i.name), false).clicked() {
                            let text = if i.own { tr!("這份是 Recursion 自己的，移除就沒有了。") } else { tr!("只移除 Recursion 這份，原本的檔案還在。") };
                            self.acts.push(Act::Sure { title: tr!("移除「{}」？", i.name), text: text.into(), yes: tr!("移除").into(), then: json!({ "t": "library_remove", "kind": kind.library(), "name": i.name }) });
                        }
                    });
                });
            }
        });
        ui.column().w_fill().gap(6).children(|ui| {
            ui.row().w_fill().gap(8).items_center().children(|ui| {
                label(ui, tr!("在這台電腦找到的"));
                ui.spacer();
                if word(ui, tr!("重新掃描"), true) {
                    self.acts.push(Act::Send(json!({ "t": "library_list", "kind": kind.library() })));
                }
            });
            if found.is_empty() {
                hint(ui, l, &tr!("這台電腦上沒找到 {noun}。"));
                return;
            }
            let q = self.set.extras.query.trim().to_lowercase();
            let mut import = false;
            let n = found.iter().filter(|f| self.set.extras.ticks.contains(&f.path)).count();
            ui.row().w_fill().gap(8).items_center().children(|ui| {
                ui.text_input(&mut self.set.extras.query).placeholder(tr!("找 {noun}")).small().w_fill();
                import = small(ui, &tr!("導入（{n}）"), n > 0);
            });
            for f in found.iter().filter(|f| f.name.to_lowercase().contains(&q)) {
                let vendor = match f.vendor.as_str() {
                    "claude" => "Claude",
                    "codex" => "Codex",
                    "cursor" => "Cursor",
                    "git" => "Git",
                    v => v,
                };
                let what = if f.description.is_empty() { short(&f.path) } else { f.description.lines().next().unwrap_or_default().into() };
                ui.key(&f.path, |ui| self.found(ui, l, &f.path, &f.name, vendor, &what, &f.state, Some(kind)));
            }
            if import {
                let paths: Vec<&String> = found.iter().map(|f| &f.path).filter(|p| self.set.extras.ticks.contains(*p)).collect();
                self.acts.push(Act::Send(json!({ "t": "library_import", "kind": kind.library(), "paths": paths })));
                self.set.extras.ticks.clear();
            }
            hint(ui, l, tr!("導入會複製一份到 Recursion，之後跟原本的脫鉤：原本的改了，這裡會標「有不同」，想要新版就重新導入。"));
        });
    }
}

fn pairs(ui: &mut Ui<'_>, l: Look, name: &str, about: &str, all: &mut Vec<(String, String, bool)>) {
    label(ui, name);
    let mut gone = None;
    for (i, (k, v, kept)) in all.iter_mut().enumerate() {
        ui.key((name, i), |ui| {
            ui.row().w_fill().gap(6).items_center().children(|ui| {
                ui.text_input(k).placeholder(tr!("名稱")).small().w_fill();
                ui.text_input(v).placeholder(if *kept { tr!("••••（不改）") } else { tr!("值") }).password().small().w_fill();
                if tool(ui, icons::CLOSE, &tr!("刪除第 {} 個", i + 1), false).clicked() {
                    gone = Some(i);
                }
            });
        });
    }
    if let Some(i) = gone {
        all.remove(i);
    }
    if ui.button(tr!("加一個")).icon(icons::ADD).ghost().small().clicked() {
        all.push(Default::default());
    }
    hint(ui, l, about);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_nearest_layer_has_its_say_and_keeps_only_what_differs() {
        let base = vec!["a".to_string(), "b".into()];
        let own = with(&base, &json!({}), &["a".into(), "c".into()], false);
        assert_eq!(own, json!({ "a": false }));
        assert_eq!(layered(&base, &own), ["b"]);
        let own = with(&base, &own, &["a".into(), "c".into()], true);
        assert_eq!(own, json!({ "c": true }), "a follows the one above again");
        assert_eq!(layered(&base, &own), ["a", "b", "c"]);
        assert_eq!(layered(&base, &Value::Null), base);
    }

    #[test]
    fn a_kept_secret_goes_back_as_nothing_known() {
        let s: Server = serde_json::from_value(json!({ "command": "npx", "args": ["-y", "x"], "env": { "KEY": null } })).unwrap();
        let mut f = Form::of("gh", &s);
        assert!(f.ready());
        assert_eq!(f.save(), json!({ "t": "mcp_save", "name": "gh", "old": "gh", "server": { "command": "npx", "args": ["-y", "x"], "env": { "KEY": null } } }));
        f.env[0].1 = "new".into();
        assert_eq!(f.save()["server"]["env"]["KEY"], "new");
        f.name = "recursion".into();
        assert!(!f.ready());
    }
}
