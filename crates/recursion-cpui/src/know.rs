//! Knowledge: its page (ui/src/Knowledge.tsx), a chat's part of it in Materials
//! (KnowledgePane.tsx), and what an agent would change of it, in the chat (KnowledgeChange.tsx).

use crate::quote;
use crate::books::{Books, Change, Field, Happened, Item, Knowledge, Lesson, Listed, MemoryRow, Version, WikiRow};
use crate::dash::{picker, segments};
use crate::icons;
use crate::look::{ago, look, now, tool, Icon, Look};
use crate::markdown;
use crate::model::{Chat, Msg};
use crate::recaps::{none, section, tag, uncited, Of};
use crate::settings::hint;
use crate::view::{Act, Window};
use cpui::{Response, Ui};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

const DAY: u64 = 86_400_000;
/// Not checked for this long, a data source or connection is flagged.
const STALE: u64 = 90 * DAY;
/// How many of the project's own a chat lists before "all".
const FEW: usize = 5;
const DRAWER: u32 = 430;
/// What there is of each kind, as the daemon and the human call it.
fn kinds() -> [(&'static str, &'static str, Icon); 7] {
    [
    ("recap", tr!("回顧"), icons::RECAP),
    ("decisions", "Wiki", icons::WIKI),
    ("memory", tr!("記憶"), icons::MEMORY),
    ("source", tr!("資料來源"), icons::SOURCE),
    ("conn", tr!("連線設定"), icons::CONN),
    ("note", tr!("筆記"), icons::NOTE_KIND),
    ("custom", tr!("自訂"), icons::CUSTOM),
]
}
fn types() -> [(&'static str, &'static str); 7] {
    [("text", tr!("文字")), ("multiline", tr!("多行")), ("url", tr!("網址")), ("code", tr!("程式碼")), ("select", tr!("下拉")), ("date", tr!("日期")), ("secret", tr!("機密"))]
}

#[derive(Clone, Copy)]
enum What<'a> {
    Item(&'a Item),
    Recap(&'a Listed),
    Wiki(&'a WikiRow),
    Memory(&'a MemoryRow),
}

struct Row<'a> {
    key: &'a str,
    kind: &'a str,
    name: String,
    group: &'a str,
    tags: &'a [String],
    version: u64,
    updated: u64,
    by: &'a str,
    verified: u64,
    archived: bool,
    /// A recap not summed up yet: listed last.
    pending: bool,
    deleted: bool,
    of: What<'a>,
}

fn rows(k: &Knowledge) -> Vec<Row<'_>> {
    let base = |key: &'static str| Row { key, kind: "", name: String::new(), group: "", tags: &[], version: 0, updated: 0, by: "", verified: 0, archived: false, pending: false, deleted: false, of: What::Item(EMPTY.get_or_init(Item::default)) };
    let or = |s: &str| if s.is_empty() { "—".to_string() } else { s.to_string() };
    let mut out: Vec<Row> = Vec::new();
    for i in &k.items {
        out.push(Row { key: &i.id, kind: &i.kind, name: i.name.clone(), group: &i.group, tags: &i.tags, version: i.version, updated: i.updated, by: &i.by, verified: i.verified, archived: i.archived, deleted: i.deleted > 0, of: What::Item(i), ..base("") });
    }
    for r in &k.recaps {
        out.push(Row { key: &r.key, kind: "recap", name: r.recap.name(), group: &r.group, updated: r.recap.created, by: &r.recap.by, archived: r.recap.hidden, pending: !r.recap.summed(), of: What::Recap(r), ..base("") });
    }
    for w in &k.decisions {
        out.push(Row { key: &w.key, kind: "decisions", name: format!("Wiki · {}", or(&w.project_name)), group: &w.group, updated: w.built, of: What::Wiki(w), ..base("") });
    }
    for m in &k.memory {
        out.push(Row { key: &m.key, kind: "memory", name: tr!("記憶 · {}", or(&m.project_name)), group: &m.group, updated: m.updated, of: What::Memory(m), ..base("") });
    }
    out
}

static EMPTY: std::sync::OnceLock<Item> = std::sync::OnceLock::new();

impl Row<'_> {
    fn stale(&self) -> bool {
        matches!(self.kind, "source" | "conn") && now().saturating_sub(if self.verified > 0 { self.verified } else { self.updated }) > STALE
    }

    /// Whether every one of these words is somewhere in it; a secret's are not looked at.
    fn has(&self, q: &str) -> bool {
        let q = q.to_lowercase();
        let mut words = q.split_whitespace().peekable();
        if words.peek().is_none() {
            return true;
        }
        let mut all = vec![self.name.as_str(), self.group];
        all.extend(self.tags.iter().map(String::as_str));
        match self.of {
            What::Item(i) => {
                all.push(&i.body);
                all.extend(i.fields.iter().filter(|f| f.kind != "secret").map(|f| f.value.as_str()));
            }
            What::Recap(r) => {
                all.push(&r.recap.draft.summary);
                all.extend(r.recap.draft.chapters.iter().map(|c| c.title.as_str()));
                all.extend(r.recap.draft.glossary.iter().map(|g| g.name.as_str()));
            }
            _ => {}
        }
        let all = all.join(" ").to_lowercase();
        words.all(|w| all.contains(w))
    }

    /// Whether it can be moved, put away and deleted.
    fn free(&self) -> bool {
        matches!(self.of, What::Item(_) | What::Recap(_))
    }
}

fn kind_name(k: &str) -> &str {
    kinds().iter().find(|x| x.0 == k).map_or(k, |x| x.1)
}

fn kind_icon(k: &str) -> Icon {
    kinds().iter().find(|x| x.0 == k).map_or(icons::CUSTOM, |x| x.2)
}

fn when(ms: u64) -> String {
    if ms == 0 { "—".into() } else { ago(ms) }
}

fn who(by: &str) -> String {
    if by.is_empty() { tr!("你").into() } else { format!("@{by}") }
}

fn group_name(g: &str) -> &str {
    if g.is_empty() { tr!("未分組") } else { g }
}

/// Whether a group is another one or inside it.
fn within(group: &str, scope: &str) -> bool {
    group.strip_prefix(scope).is_some_and(|r| r.is_empty() || r.starts_with('/'))
}

fn clean(group: &str) -> String {
    group.split('/').map(str::trim).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("/")
}

/// Every group there is, with those they are in, in order.
fn groups<'a>(all: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut out = std::collections::BTreeSet::new();
    for g in all {
        let mut at = String::new();
        for part in g.split('/').filter(|p| !p.is_empty()) {
            if !at.is_empty() {
                at.push('/');
            }
            at.push_str(part);
            out.insert(at.clone());
        }
    }
    // Those inside a group right after it, whatever is between by the letters alone.
    let mut out: Vec<String> = out.into_iter().collect();
    out.sort_by(|a, b| a.split('/').cmp(b.split('/')));
    out
}

/// How many chats were given a thing by hand: itself, or a group it is in.
fn uses(k: &Knowledge, key: &str, group: &str) -> usize {
    k.refs.values().filter(|all| all.iter().any(|r| r.id == key || r.id.strip_prefix("g:").is_some_and(|g| within(group, g)))).count()
}

/// What a field, or a part of an item, is called.
fn field_name(key: &str) -> &str {
    match key {
        "url" => tr!("來源連結"),
        "env" => tr!("環境"),
        "grain" => tr!("一列代表什麼"),
        "metric" => tr!("口徑"),
        "owner" => tr!("負責人"),
        "basis" => tr!("依據"),
        "engine" => tr!("種類"),
        "host" => tr!("主機:port"),
        "database" => tr!("資料庫"),
        "topic" => "Topic",
        "user" => tr!("帳號"),
        "password" => tr!("密碼"),
        "access" => tr!("權限"),
        "redisUse" => tr!("db 用途"),
        "keys" => tr!("key 慣例"),
        "ttl" => "TTL",
        "partitions" => "Partitions",
        "retention" => tr!("保留期"),
        "message" => tr!("一則訊息是什麼"),
        "schema" => "Schema",
        "name" => tr!("名稱"),
        "group" => tr!("群組"),
        "tags" => tr!("標籤"),
        "body" => tr!("內容"),
        k => k,
    }
}

/// The fields a kind begins with.
fn template(kind: &str, engine: &str) -> Vec<Field> {
    let mut keys: Vec<(&str, &str)> = match kind {
        "source" => vec![("url", "url"), ("env", "select"), ("grain", "text"), ("metric", "multiline"), ("owner", "text"), ("basis", "url")],
        "conn" => vec![("engine", "select"), ("host", "text"), (if engine == "Kafka" { "topic" } else { "database" }, "text"), ("user", "text"), ("password", "secret"), ("access", "select"), ("owner", "text")],
        _ => vec![],
    };
    match (kind, engine) {
        ("conn", "Redis") => keys.extend([("redisUse", "text"), ("keys", "text"), ("ttl", "text")]),
        ("conn", "Kafka") => keys.extend([("partitions", "text"), ("retention", "text"), ("message", "multiline"), ("schema", "code")]),
        _ => {}
    }
    let field = |(key, of): (&str, &str)| Field { key: key.into(), label: field_name(key).into(), kind: of.into(), value: if key == "engine" { engine.into() } else { String::new() }, kept: false };
    keys.into_iter().map(field).collect()
}

/// What a field of choices can be: as it is kept, and as it reads.
fn choices(key: &str) -> Vec<(String, String)> {
    let of: &[(&str, &str)] = match key {
        "engine" => &[("Postgres", "Postgres"), ("MySQL", "MySQL"), ("Redis", "Redis"), ("Kafka", "Kafka"), ("other", tr!("其他"))],
        "env" => &[("", "—"), ("prod", "prod"), ("staging", "staging"), ("dev", "dev")],
        "access" => &[("", "—"), ("唯讀", tr!("唯讀")), ("可寫", tr!("可寫"))],
        _ => &[("", "—")],
    };
    of.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
}

fn body_name(kind: &str) -> &'static str {
    match kind {
        "source" => tr!("查詢範例"),
        "conn" => tr!("連線方式（psql／redis-cli／kcat 指令）"),
        "note" => tr!("內容（Markdown）"),
        _ => tr!("用法"),
    }
}

/// How a secret stands in the form.
#[derive(Clone, PartialEq)]
enum Secret {
    Keep,
    Typed(String),
    Clear,
    /// A link into a vault: the field's own value.
    Link,
}

/// An item being written.
pub struct Form {
    item: Item,
    title: String,
    tags: String,
    secrets: HashMap<String, Secret>,
    /// A field more: its name and its type.
    extra: (String, String),
    /// An agent's proposal to say yes to with it: the chat and its message.
    to: Option<(String, String)>,
    waiting: bool,
}

impl Form {
    fn new(item: Item) -> Form {
        let title = if item.id.is_empty() { tr!("新增{}", kind_name(&item.kind)) } else { tr!("編輯「{}」", item.name) };
        let how = |f: &Field| if f.kept { Secret::Keep } else if f.value.is_empty() { Secret::Typed(String::new()) } else { Secret::Link };
        let secrets = item.fields.iter().filter(|f| f.kind == "secret").map(|f| (f.key.clone(), how(f))).collect();
        Form { title, tags: item.tags.join(", "), secrets, extra: (String::new(), "text".into()), to: None, waiting: false, item }
    }

    fn of_kind(kind: &str, group: &str) -> Form {
        Form::new(Item { kind: kind.into(), group: group.into(), fields: template(kind, "Postgres"), ..Item::default() })
    }

    /// Another engine has fields of its own; what was written in those they share stays.
    fn engine(&mut self, engine: &str) {
        let was = std::mem::take(&mut self.item.fields);
        let mut fields = template("conn", engine);
        for f in fields.iter_mut().filter(|f| f.key != "engine") {
            if let Some(o) = was.iter().find(|o| o.key == f.key) {
                *f = Field { label: f.label.clone(), ..o.clone() };
            }
        }
        fields.extend(was.into_iter().filter(|f| f.key.starts_with("x_")));
        self.item.fields = fields;
    }

    /// The item as it is kept and the secrets typed, for the keyring alone; or what is wrong.
    fn done(&self) -> Result<(Item, BTreeMap<String, String>), String> {
        let mut item = self.item.clone();
        if item.name.trim().is_empty() {
            return Err(tr!("請填名稱").into());
        }
        let mut secrets = BTreeMap::new();
        for f in item.fields.iter_mut().filter(|f| f.kind == "secret") {
            let how = self.secrets.get(&f.key).cloned().unwrap_or(Secret::Link);
            match how {
                Secret::Link => {
                    f.value = f.value.trim().into();
                    let link = f.value.split_once("://").is_some_and(|(s, r)| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c)) && !r.is_empty() && !r.contains(char::is_whitespace));
                    if !f.value.is_empty() && !link {
                        return Err(tr!("「{}」只能放憑證庫的連結（例如 op://…），不能放密碼本身", if f.label.is_empty() { &f.key } else { &f.label }));
                    }
                    if f.kept {
                        secrets.insert(f.key.clone(), String::new());
                    }
                }
                Secret::Typed(s) => {
                    f.value.clear();
                    if !s.trim().is_empty() {
                        secrets.insert(f.key.clone(), s);
                    }
                }
                Secret::Clear => drop(secrets.insert(f.key.clone(), String::new())),
                Secret::Keep => {}
            }
        }
        item.group = clean(&item.group);
        item.tags = self.tags.split([',', '，']).map(str::trim).filter(|t| !t.is_empty()).map(str::to_string).collect();
        Ok((item, secrets))
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
enum View {
    #[default]
    Live,
    Archived,
    Trash,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Col {
    Name,
    Kind,
    Version,
    Uses,
    Updated,
    Verified,
}

/// The page: what is listed, in what order, and what is ticked or open.
struct Page {
    query: String,
    flat: bool,
    view: View,
    kind: String,
    sort: (Col, bool),
    ticked: HashSet<String>,
    last: Option<String>,
    folded: HashSet<String>,
    open: Option<String>,
    group: String,
}

impl Default for Page {
    fn default() -> Page {
        Page { query: String::new(), flat: false, view: View::Live, kind: String::new(), sort: (Col::Updated, false), ticked: HashSet::new(), last: None, folded: HashSet::new(), open: None, group: String::new() }
    }
}

/// Things being picked for a chat.
struct Picking {
    panel: String,
    query: String,
    picked: HashSet<String>,
}

#[derive(Default)]
pub struct State {
    /// The kind a chat's part shows; none: all.
    pub chip: String,
    all: bool,
    shut: HashSet<String>,
    picking: Option<Picking>,
    /// The item looked at from a chat: which chat, which item, and with what changed since.
    card: Option<(String, String, bool)>,
    page: Page,
    /// The item's history is looked at, and one of its versions.
    tab: usize,
    version: Option<u64>,
    /// A memory's part.
    part: usize,
    form: Option<Form>,
    /// The group a new thing of a kind still to be picked goes in.
    adding: Option<String>,
    /// Secrets asked for: to be shown, or copied; and the one shown.
    asked: Option<(String, bool)>,
    shown: Option<(String, String)>,
}

impl State {
    /// What was to be saved wasn't, by an error or a line that dropped: it can be tried again.
    pub fn unlock(&mut self) {
        if let Some(f) = &mut self.form {
            f.waiting = false;
        }
    }
}

impl State {
    /// Nothing secret stays on the screen, nor in memory.
    fn turn(&mut self) {
        (self.tab, self.version, self.part, self.asked, self.shown) = (0, None, 0, None, None);
    }
}

/// What a chat's agents see of it: by the groups its project ticks, and by hand.
fn seen<'r, 'a>(k: &Knowledge, all: &'r [Row<'a>], project: &str, panel: &str) -> (Vec<&'r Row<'a>>, Vec<&'r Row<'a>>) {
    let empty = vec![];
    let scope = k.scopes.get(project).unwrap_or(&empty);
    let none = vec![];
    let refs = k.refs.get(panel).unwrap_or(&none);
    let auto = |r: &Row| !r.archived && in_scope(scope, r.group);
    let there = || all.iter().filter(|r| !r.deleted);
    let by_hand = |r: &&Row| refs.iter().any(|x| x.id == r.key || x.id.strip_prefix("g:").is_some_and(|g| within(r.group, g)));
    (there().filter(|r| auto(r)).collect(), there().filter(|r| !auto(r)).filter(|r| by_hand(r)).collect())
}

fn in_scope(scope: &[String], group: &str) -> bool {
    scope.iter().any(|s| if s.is_empty() { group.is_empty() } else { within(group, s) })
}

/// A part of an item as it is shown beside what it was; a secret's words never.
fn part(i: &Item, key: &str) -> String {
    let f = i.fields.iter().find(|f| f.key == key);
    match key {
        _ if f.is_some_and(|f| f.kept) => tr!("（密碼已變更）").into(),
        "name" => i.name.clone(),
        "group" => group_name(&i.group).into(),
        "tags" => i.tags.join(", "),
        "body" => i.body.clone(),
        _ => match f {
            Some(f) if f.kind == "secret" => if f.value.is_empty() { String::new() } else { tr!("在憑證庫").into() },
            f => f.map_or(String::new(), |f| f.value.clone()),
        },
    }
}

fn part_name(i: &Item, key: &str) -> String {
    i.fields.iter().find(|f| f.key == key && !f.label.is_empty()).map_or(field_name(key).into(), |f| f.label.clone())
}

fn diff(ui: &mut Ui<'_>, l: Look, was: &Item, is: &Item, keys: &[String]) {
    ui.column().w_fill().gap(8).children(|ui| {
        for k in keys {
            ui.key(k, |ui| {
                ui.column().w_fill().gap(3).children(|ui| {
                    ui.text(part_name(is, k)).text_size(11.5).text_color(l.dim);
                    for (sign, t, ink) in [("−", part(was, k), l.err), ("+", part(is, k), l.ok)] {
                        if !t.is_empty() {
                            ui.key(sign, |ui| {
                                ui.row().w_fill().px(8).py(3).gap(8).items_start().rounded(6).bg(ink.alpha(0.1)).children(|ui| {
                                    ui.text(sign).mono().text_size(12.5).text_color(ink);
                                    ui.text(t).text_size(12.5).line_height(19).w_fill();
                                });
                            });
                        }
                    }
                });
            });
        }
    });
}

/// What was asked for of a secret: to see it (or no more), or to copy it.
enum Asked {
    Show(String),
    Hide,
    Copy(String),
}

/// An item to read, `most` wide: a table in it takes what room there is. `shown`: the secret shown now, as "<id>/<key>"; none where none may be asked for.
fn item_view(ui: &mut Ui<'_>, l: Look, most: u32, i: &Item, shown: Option<&Option<(String, String)>>) -> Option<Asked> {
    let mut asked = None;
    ui.column().w_fill().max_w(most).gap(10).children(|ui| {
        for f in i.fields.iter().filter(|f| f.kept || !f.value.trim().is_empty()) {
            ui.key(&f.key, |ui| {
                ui.column().w_fill().gap(3).children(|ui| {
                    ui.text(if f.label.is_empty() { &f.key } else { &f.label }).text_size(11.5).text_color(l.dim);
                    let key = format!("{}/{}", i.id, f.key);
                    let open = shown.and_then(|s| s.as_ref()).filter(|s| s.0 == key);
                    match f.kind.as_str() {
                        _ if f.kept => ui.row().w_fill().gap(8).items_center().children(|ui| {
                            ui.icon(icons::LOCK).size(13).text_color(l.dim);
                            ui.text(open.map_or("••••••••", |s| &s.1)).mono().text_size(13);
                            ui.text(tr!("在系統鑰匙圈")).text_size(11.5).text_color(l.dim);
                            if shown.is_some() {
                                ui.spacer();
                                if ui.button(if open.is_some() { tr!("隱藏") } else { tr!("顯示") }).ghost().small().clicked() {
                                    asked = Some(if open.is_some() { Asked::Hide } else { Asked::Show(f.key.clone()) });
                                }
                                if ui.button(tr!("複製")).ghost().small().clicked() {
                                    asked = Some(Asked::Copy(f.key.clone()));
                                }
                            }
                        }),
                        "secret" => ui.row().w_fill().gap(8).items_center().children(|ui| {
                            ui.icon(icons::LOCK).size(13).text_color(l.dim);
                            ui.text(tr!("在憑證庫")).text_size(13);
                            ui.text(&f.value).mono().text_size(12).text_color(l.dim).truncate();
                        }),
                        "url" if f.value.starts_with("https://") || f.value.starts_with("http://") => {
                            if ui.rich_text(|x| drop(x.link(&f.value, ()))).text_size(13).clicked_key().is_some() {
                                crate::web::visit(&f.value);
                            }
                        }
                        "code" => drop(ui.text(&f.value).mono().text_size(12.5).line_height(19).selectable().w_fill()),
                        _ => drop(ui.text(&f.value).text_size(13.5).line_height(20).selectable().w_fill()),
                    }
                });
            });
        }
        if !i.tags.is_empty() {
            ui.flow().w_fill().gap(5).children(|ui| {
                for t in &i.tags {
                    ui.key(t, |ui| tag(ui, t, l.dim, l.line));
                }
            });
        }
        if !i.body.trim().is_empty() {
            if i.kind == "note" {
                words(ui, &i.body);
            } else {
                ui.column().w_fill().rounded(8).border(1, l.line).children(|ui| {
                    ui.row().w_fill().h(32).pl(10).pr(4).items_center().children(|ui| {
                        ui.text(body_name(&i.kind)).text_size(12).text_color(l.dim).truncate();
                        ui.spacer();
                        if tool(ui, icons::COPY.at(14.0), tr!("複製用法"), false).clicked() {
                            ui.copy_text(&i.body);
                            ui.toast(tr!("已複製"));
                        }
                    });
                    ui.column().w_fill().px(10).pb(10).children(|ui| drop(ui.text(&i.body).mono().text_size(12.5).line_height(19).selectable().w_fill()));
                });
            }
        }
    });
    asked
}

/// Markdown; only the web's links are followed.
fn words(ui: &mut Ui<'_>, text: &str) {
    if let Some(url) = markdown::show(ui, &markdown::parse(text), 13.5) {
        if url.starts_with("https://") || url.starts_with("http://") {
            crate::web::visit(&url);
        }
    }
}

/// Words to press, lit while they are what is shown.
pub fn chip(ui: &mut Ui<'_>, l: Look, icon: Option<Icon>, name: &str, n: Option<usize>, on: bool) -> bool {
    let ink = if on { ui.theme().foreground } else { l.dim };
    let (_, r) = ui.row().h(26).px(9).gap(5).items_center().rounded(7).when(on, |r| r.bg(l.sel)).hover(|s| s.bg(l.lit(if on { 1.0 } else { 0.6 }))).children_with_response(|ui| {
        if let Some(i) = icon {
            ui.icon(i).size(13).text_color(ink);
        }
        ui.text(name).text_size(12.5).text_color(ink);
        if let Some(n) = n {
            ui.text(n).text_size(12).text_color(l.dim2);
        }
    });
    r.clicked()
}

/// What stands at the left of a name, by how deep it is.
fn deep(ui: &mut Ui<'_>, n: usize) {
    if n > 0 {
        ui.column().w(n as f32 * 16.0).h(1).children(|_| {});
    }
}

/// A change of an agent's, in the chat: a card to say yes or no to, or a line once it was made.
pub fn change(ui: &mut Ui<'_>, l: Look, acts: &mut Vec<Act>, books: &mut Books, m: &Msg, c: &Change, panel: &str, unfolded: &mut HashSet<String>) {
    // As it says what was done, and what is asked for.
    let (did, verb) = match c.action.as_str() {
        "create" => (tr!("did§新增"), tr!("to§新增")),
        "delete" => (tr!("did§刪除"), tr!("to§刪除")),
        _ => (tr!("did§修改"), tr!("to§修改")),
    };
    if c.state == "done" {
        let open = unfolded.contains(&m.id);
        let mut line = tr!("@{} {did}了「{}」", c.by, c.name);
        if c.action == "update" {
            line.push_str(&tr!("（v{} → v{}）", c.from_v, c.to_v));
        }
        if !c.reason.is_empty() {
            line.push_str(&tr!("「{}」", c.reason));
        }
        let (_, r) = ui.row().w_fill().gap(6).items_center().children_with_response(|ui| {
            ui.icon(icons::KNOWLEDGE).size(13).text_color(l.dim);
            ui.text(line).text_size(12).text_color(l.dim).truncate();
            if c.action == "update" {
                ui.icon(if open { icons::DROPDOWN } else { icons::EXPAND }).size(12).text_color(l.dim);
            }
        });
        if r.clicked() {
            match c.action.as_str() {
                "update" if open => drop(unfolded.remove(&m.id)),
                "update" => drop(unfolded.insert(m.id.clone())),
                _ => acts.push(Act::Know(if c.action == "delete" { String::new() } else { c.item.clone() })),
            }
        }
        if open {
            let all = books.history.want(&c.item, || acts.push(Act::Quiet(json!({ "t": "knowledge_history", "id": c.item }))));
            let of = |v: u64| all.as_ref().and_then(|a| a.iter().find(|x| x.item.version == v));
            if let (Some(was), Some(is)) = (of(c.from_v), of(c.to_v)) {
                ui.column().w_fill().pt(6).children(|ui| diff(ui, l, &was.item, &is.item, &is.changed));
            }
        }
        return;
    }
    let all = books.knowledge.want("", || acts.push(Act::Quiet(json!({ "t": "knowledge_list" }))));
    let now = all.as_ref().and_then(|k| k.items.iter().find(|i| i.id == c.item));
    let pending = c.state == "pending";
    // What it would change is gone since: only a no is left.
    let gone = pending && c.action != "create" && all.is_some() && now.is_none_or(|i| i.deleted > 0);
    let say = |yes: bool| Act::Send(json!({ "t": "knowledge_decide", "panel": panel, "msg": m.id, "approve": yes }));
    ui.column().w_fill().px(14).py(12).gap(10).rounded(10).border(1, if pending { l.warn.alpha(0.6) } else { l.line }).bg(l.raised).children(|ui| {
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            ui.icon(icons::KNOWLEDGE).size(15).text_color(if pending { l.warn } else { l.dim });
            ui.text(tr!("@{} 想{verb}「{}」", c.by, c.name)).text_size(13.5).font_semibold().truncate();
            ui.spacer();
            let (state, ink) = match c.state.as_str() {
                "approved" => (tr!("已同意"), l.ok),
                "rejected" => (tr!("no§已拒絕"), l.dim),
                _ => (tr!("等你決定"), l.warn),
            };
            ui.text(state).text_size(12).text_color(ink);
        });
        if !c.reason.is_empty() {
            ui.text(tr!("「{}」", c.reason)).text_size(13).text_color(l.dim).w_fill();
        }
        match (c.action.as_str(), now, &c.proposed) {
            ("update", Some(was), Some(is)) => diff(ui, l, was, is, &c.changed),
            ("create", _, Some(is)) => {
                ui.text(format_args!("{} · {}", kind_name(&is.kind), group_name(&is.group))).text_size(12).text_color(l.dim);
                item_view(ui, l, crate::chat::WIDE - 68, is, None);
            }
            ("delete", ..) if !gone => hint(ui, l, tr!("同意後會移到「已刪除」，30 天內都能還原。")),
            _ => {}
        }
        if gone {
            hint(ui, l, tr!("這筆已經不在了"));
        }
        if pending {
            ui.row().gap(8).children(|ui| {
                if !gone && ui.button(tr!("同意")).primary().small().clicked() {
                    acts.push(say(true));
                }
                if let Some(p) = c.proposed.as_ref().filter(|_| !gone) {
                    if ui.button(tr!("改一下再同意")).small().clicked() {
                        acts.push(Act::Propose { panel: panel.into(), msg: m.id.clone(), by: c.by.clone(), item: Box::new(p.clone()) });
                    }
                }
                if ui.button(if gone { tr!("關掉") } else { tr!("拒絕") }).small().clicked() {
                    acts.push(say(false));
                }
            });
        } else if c.state == "approved" && !c.item.is_empty() && ui.button(tr!("在知識頁打開")).ghost().small().clicked() {
            acts.push(Act::Know(c.item.clone()));
        }
    });
}

/// A line of the page's table.
enum Line {
    /// A group: its whole name, how deep, how many are in it.
    Group(String, usize, usize),
    Row(usize, usize),
}

/// The rows by their groups, each group under the one it is in; those folded away left out.
fn lines(all: &[Row<'_>], shown: &[usize], flat: bool, folded: &HashSet<String>) -> Vec<Line> {
    if flat {
        return shown.iter().map(|&i| Line::Row(i, 0)).collect();
    }
    let mut out = Vec::new();
    for g in groups(shown.iter().map(|&i| all[i].group)) {
        if folded.iter().any(|f| *f != g && !f.is_empty() && within(&g, f)) {
            continue;
        }
        let depth = g.matches('/').count();
        out.push(Line::Group(g.clone(), depth, shown.iter().filter(|&&i| within(all[i].group, &g)).count()));
        if !folded.contains(&g) {
            out.extend(shown.iter().filter(|&&i| all[i].group == g).map(|&i| Line::Row(i, depth + 1)));
        }
    }
    let loose: Vec<usize> = shown.iter().copied().filter(|&i| all[i].group.is_empty()).collect();
    if !loose.is_empty() {
        out.push(Line::Group(String::new(), 0, loose.len()));
        if !folded.contains("") {
            out.extend(loose.into_iter().map(|i| Line::Row(i, 1)));
        }
    }
    out
}

impl Window {
    pub fn knowledge(&mut self) -> Option<Rc<Knowledge>> {
        let acts = &mut self.acts;
        self.model.books.knowledge.want("", || acts.push(Act::Quiet(json!({ "t": "knowledge_list" }))))
    }

    /// Something of it on its page; "": the page alone.
    pub fn show_known(&mut self, key: String) {
        self.know.turn();
        if !key.is_empty() {
            self.know.page = Page { open: Some(key), ..Page::default() };
        }
        self.open(crate::home::KNOWLEDGE);
    }

    pub fn propose(&mut self, ui: &mut Ui<'_>, panel: String, msg: String, by: &str, item: Item) {
        self.know.form = Some(Form { title: tr!("修改 @{by} 的提案後同意"), to: Some((panel, msg)), ..Form::new(item) });
        ui.open_dialog("know form");
        ui.request_repaint();
    }

    /// What the daemon answered that something here waits for.
    pub fn know_news(&mut self, ui: &mut Ui<'_>) {
        if let Some(i) = self.model.books.saved.take() {
            if self.know.form.as_ref().is_some_and(|f| f.waiting) {
                self.know.form = None;
                ui.close_dialog("know form");
                self.know.turn();
                self.know.page.open = Some(i.id);
            }
        }
        if let Some((key, value)) = self.model.books.secret.take() {
            if let Some((_, copy)) = self.know.asked.take_if(|a| a.0 == key) {
                match value {
                    None => drop(ui.toast(tr!("這台電腦的鑰匙圈裡沒有這個密碼，請重新輸入"))),
                    Some(v) if copy => {
                        ui.copy_text(v);
                        ui.toast(tr!("已複製"));
                    }
                    Some(v) => self.know.shown = Some((key, v)),
                }
            }
        }
        if let Some((panel, at)) = self.model.books.found.take() {
            match at {
                Some((id, seq)) => self.read_recap(ui, Of::Chat(panel), id, Some(seq)),
                None => drop(ui.toast(tr!("找不到這則訊息，它可能已經被刪除了"))),
            }
        }
    }

    /// The page.
    pub fn know_page(&mut self, ui: &mut Ui<'_>) {
        let l = look(ui);
        let Some(k) = self.knowledge() else { return none(ui, l, tr!("載入中…")) };
        let all = rows(&k);
        let mut p = std::mem::take(&mut self.know.page);
        let was = p.open.clone();
        ui.stack().fill().children(|ui| {
            // Beside what is open where there is room for both, else under it.
            let wide = ui.window_size().0 - self.sight * self.prefs.side;
            let room = if p.open.is_some() && wide > 1050.0 { DRAWER } else { 0 };
            ui.column().fill().pr(room).children(|ui| self.know_table(ui, l, &k, &all, &mut p));
            if let Some(r) = p.open.as_ref().and_then(|o| all.iter().find(|r| r.key == *o)) {
                ui.row().fill().justify_end().items_stretch().children(|ui| {
                    // Nothing of the table is pressed through it.
                    ui.column().w(DRAWER).h_fill().bg(l.menu).border(1, l.line).hover(|s| s).children(|ui| {
                        ui.key(r.key, |ui| {
                            if self.know_drawer(ui, l, &k, r) {
                                p.open = None;
                            }
                        });
                    });
                });
            }
        });
        if p.open != was {
            self.know.turn();
        }
        self.know.page = p;
    }

    fn know_table(&mut self, ui: &mut Ui<'_>, l: Look, k: &Knowledge, all: &[Row<'_>], p: &mut Page) {
        let there = |r: &Row, v: View| match v {
            View::Trash => r.deleted,
            v => !r.deleted && r.archived == (v == View::Archived),
        };
        // The box gives way first, then the words.
        let find = (ui.available_width() - 570.0).clamp(110.0, 260.0);
        ui.row().w_fill().px(24).pt(16).gap(8).items_center().children(|ui| {
            ui.icon(icons::KNOWLEDGE).size(20);
            ui.text(tr!("知識")).text_size(20).font_bold();
            ui.row().w(find).ml(8).children(|ui| drop(ui.text_input(&mut p.query).placeholder(tr!("搜尋名稱、內容、名詞、章節…")).small().w_fill()));
            ui.spacer();
            let mut at = p.flat as usize;
            if segments(ui, l, &[tr!("分組"), tr!("不分組")], &mut at) {
                p.flat = at == 1;
            }
            let trash = all.iter().filter(|r| r.deleted).count();
            for (name, icon, v, n) in [(tr!("已歸檔"), icons::ARCHIVE, View::Archived, None), (tr!("已刪除"), icons::TRASH, View::Trash, Some(trash).filter(|n| *n > 0))] {
                if ui.key(name, |ui| chip(ui, l, Some(icon), name, n, p.view == v)) {
                    p.view = if p.view == v { View::Live } else { v };
                    p.ticked.clear();
                }
            }
            let rules = tool(ui, icons::AGENTS, tr!("agent 可以做什麼"), false);
            self.know_rules(ui, l, &rules, &k.rules);
            if ui.button(tr!("新增")).icon(icons::ADD).small().clicked() {
                self.add_known(ui, "");
            }
        });
        ui.flow().w_fill().px(22).pt(10).pb(8).gap(3).children(|ui| {
            for (id, name, icon) in std::iter::once(("", tr!("全部"), None)).chain(kinds().iter().map(|x| (x.0, x.1, Some(x.2)))) {
                let n = all.iter().filter(|r| there(r, p.view) && (id.is_empty() || r.kind == id)).count();
                if ui.key(id, |ui| chip(ui, l, icon, name, Some(n), p.kind == id)) {
                    p.kind = id.into();
                    p.ticked.clear();
                }
            }
        });
        let picked: Vec<&Row> = all.iter().filter(|r| p.ticked.contains(r.key)).collect();
        if !picked.is_empty() {
            self.know_picked(ui, l, k, all, &picked, p.view, &mut p.group, &mut p.ticked);
        }
        let mut shown: Vec<usize> = (0..all.len()).filter(|&i| there(&all[i], p.view) && (p.kind.is_empty() || all[i].kind == p.kind) && all[i].has(&p.query)).collect();
        let (col, up) = p.sort;
        shown.sort_by(|&a, &b| {
            let (a, b) = (&all[a], &all[b]);
            let o = match col {
                Col::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
                Col::Kind => kind_name(a.kind).cmp(kind_name(b.kind)),
                Col::Version => a.version.cmp(&b.version),
                Col::Uses => uses(k, a.key, a.group).cmp(&uses(k, b.key, b.group)),
                Col::Updated => a.updated.cmp(&b.updated),
                Col::Verified => a.verified.cmp(&b.verified),
            };
            a.pending.cmp(&b.pending).then(if up { o } else { o.reverse() })
        });
        if shown.is_empty() {
            return none(ui, l, match p.view {
                _ if !p.query.trim().is_empty() => tr!("沒有符合的"),
                View::Trash => tr!("已刪除是空的"),
                View::Archived => tr!("沒有歸檔的項目"),
                View::Live => tr!("還沒有任何知識。封存聊天會產生回顧，也可以按「新增」。"),
            });
        }
        let lines = lines(all, &shown, p.flat, &p.folded);
        let order: Vec<&str> = lines.iter().filter_map(|x| if let Line::Row(i, _) = x { Some(&all[*i]) } else { None }).filter(|r| r.free()).map(|r| r.key).collect();
        let wide = ui.available_width();
        // Where there is less room, less is told.
        let cols: Vec<(Col, &str, f32)> = [(Col::Kind, tr!("類型"), 130.0, 0.0), (Col::Version, tr!("版本"), 46.0, 860.0), (Col::Uses, tr!("引用"), 46.0, 860.0), (Col::Updated, tr!("最後更新"), 170.0, 560.0), (Col::Verified, tr!("最後驗證"), 100.0, 760.0)].into_iter().filter(|c| wide >= c.3).map(|c| (c.0, c.1, c.2)).collect();
        ui.row().w_fill().h(30).px(24).gap(12).items_center().children(|ui| {
            let mut on = !order.is_empty() && order.iter().all(|k| p.ticked.contains(*k));
            let some = !on && order.iter().any(|k| p.ticked.contains(*k));
            ui.row().w(20).children(|ui| {
                if ui.checkbox(&mut on, "").indeterminate(some).aria_label(tr!("全選")).changed() {
                    p.ticked = if on { order.iter().map(|k| k.to_string()).collect() } else { HashSet::new() };
                }
            });
            for (c, name, w) in std::iter::once((Col::Name, tr!("名稱"), 0.0)).chain(cols.iter().copied()) {
                ui.key(name, |ui| {
                    let cell = if w > 0.0 { ui.row().w(w) } else { ui.row().w_fill().min_w(120) };
                    let (_, r) = cell.gap(3).items_center().children_with_response(|ui| {
                        let ink = if c == col { ui.theme().foreground } else { l.dim };
                        ui.text(name).text_size(12).text_color(ink);
                        if c == col {
                            ui.icon(if up { icons::SORT_UP } else { icons::DROPDOWN }).size(12);
                        }
                    });
                    if r.clicked() {
                        p.sort = if c == col { (c, !up) } else { (c, matches!(c, Col::Name | Col::Kind)) };
                    }
                });
            }
        });
        ui.column().w_fill().h(1).bg(l.line).children(|_| {});
        let mut drop_on = None;
        ui.list(lines.len()).fill().estimated_row_height(38).row_key(|i| match &lines[i] {
            Line::Group(g, ..) => (0, g.as_str()),
            Line::Row(r, _) => (1, all[*r].key),
        }).show(|ui, i| match &lines[i] {
            Line::Group(g, depth, n) => {
                let shut = p.folded.contains(g);
                let (_, r) = ui.row().w_fill().h(36).px(24).gap(6).items_center().hover(|s| s.bg(l.lit(0.3))).children_with_response(|ui| {
                    deep(ui, *depth);
                    ui.icon(if shut { icons::EXPAND } else { icons::DROPDOWN }).size(13).text_color(l.dim);
                    if !g.is_empty() {
                        ui.icon(icons::FOLDER).size(14).text_color(l.dim);
                    }
                    ui.text(group_name(g).rsplit('/').next().unwrap_or(g)).text_size(13).font_semibold();
                    ui.text(n).text_size(12).text_color(l.dim);
                    ui.spacer();
                    if p.view == View::Live && tool(ui, icons::ADD.at(14.0), &tr!("在「{}」新增", group_name(g)), false).clicked() {
                        self.add_known(ui, g);
                    }
                });
                if let Some(ids) = ui.drop_target::<Vec<String>>(&r).drop() {
                    drop_on = Some((ids, g.clone()));
                }
                if r.clicked() && !p.folded.remove(g) {
                    p.folded.insert(g.clone());
                }
            }
            Line::Row(at, depth) => {
                let r = &all[*at];
                let on = p.open.as_deref() == Some(r.key);
                let ticked = p.ticked.contains(r.key);
                let row = ui.row().w_fill().min_h(38).px(24).gap(12).items_center().when(on || ticked, |c| c.bg(l.lit(0.6))).opacity(if r.pending { 0.6 } else { 1.0 });
                let (_, hit) = row.hover(|s| s.bg(l.lit(if on || ticked { 0.6 } else { 0.35 }))).children_with_response(|ui| {
                    ui.row().w(20).children(|ui| {
                        let mut t = ticked;
                        if r.free() && ui.checkbox(&mut t, "").aria_label(&r.name).changed() {
                            let of = |k: &str| order.iter().position(|x| *x == k);
                            // With Shift, all from the one ticked last.
                            let span = match (ui.input().shift, p.last.as_deref().and_then(of), of(r.key)) {
                                (true, Some(a), Some(b)) => &order[a.min(b)..=a.max(b)],
                                _ => &[r.key][..],
                            };
                            for k in span {
                                if t { p.ticked.insert(k.to_string()) } else { p.ticked.remove(*k) };
                            }
                            p.last = Some(r.key.into());
                        }
                    });
                    ui.row().w_fill().min_w(120).gap(6).items_center().overflow_hidden().children(|ui| {
                        deep(ui, *depth);
                        ui.text(&r.name).text_size(13.5).truncate();
                        match r.of {
                            What::Wiki(w) => {
                                let s = match w {
                                    w if w.working => tr!("整理中…").into(),
                                    w if !w.sorted => tr!("還沒整理").into(),
                                    w if w.stale => tr!("需要更新").into(),
                                    w => tr!("有效 {} · 被取代 {}", w.in_force, w.replaced),
                                };
                                tag(ui, &s, l.dim, l.line);
                            }
                            What::Memory(m) => drop(tag(ui, &tr!("教訓 {} · 筆記 {} · 事件 {}", m.lessons, m.notes, m.events), l.dim, l.line)),
                            _ => {}
                        }
                        if r.stale() {
                            tag(ui, tr!("90 天未驗證"), l.warn, l.warn.alpha(0.5));
                        }
                        if wide > 760.0 {
                            for (i, t) in r.tags.iter().take(3).enumerate() {
                                ui.key(i, |ui| tag(ui, t, l.dim, l.line));
                            }
                        }
                    });
                    for &(c, name, w) in &cols {
                        ui.key(name, |ui| ui.row().w(w).gap(5).items_center().overflow_hidden().children(|ui| {
                            let mut say = |t: String| drop(ui.text(t).text_size(12.5).text_color(l.dim).truncate());
                            let own = matches!(r.of, What::Item(_));
                            match c {
                                Col::Kind => {
                                    let engine = if let What::Item(i) = r.of { i.field("engine") } else { "" };
                                    ui.icon(kind_icon(r.kind)).size(14).text_color(l.dim);
                                    ui.text(kind_name(r.kind)).text_size(12.5).text_color(l.dim);
                                    if !engine.is_empty() {
                                        ui.text(engine).text_size(12.5).text_color(l.dim2).truncate();
                                    }
                                }
                                Col::Version => say(if own { format!("v{}", r.version) } else { "—".into() }),
                                Col::Uses => say(match uses(k, r.key, r.group) { 0 => "—".into(), n => n.to_string() }),
                                Col::Updated => say(format!("{} · {}", when(r.updated), match r.kind { "recap" => tr!("封存產生").into(), "decisions" => tr!("來自回顧").into(), "memory" => tr!("來自 agent").into(), _ => who(r.by) })),
                                Col::Verified if matches!(r.kind, "source" | "conn") => {
                                    let ink = if r.stale() { l.warn } else { l.dim };
                                    ui.text(if r.verified > 0 { ago(r.verified) } else { tr!("從未").into() }).text_size(12.5).text_color(ink);
                                    if tool(ui, icons::VERIFIED.at(14.0), tr!("標成已驗證"), false).clicked() {
                                        self.acts.push(Act::Send(json!({ "t": "knowledge_verify", "id": r.key })));
                                    }
                                }
                                Col::Verified => say("—".into()),
                                Col::Name => {}
                            }
                        }));
                    }
                });
                if r.free() && p.view != View::Trash {
                    ui.drag_source(&hit, || if ticked { p.ticked.iter().cloned().collect::<Vec<String>>() } else { vec![r.key.to_string()] });
                }
                if hit.clicked() {
                    p.open = Some(r.key.into());
                }
            }
        });
        if let Some((ids, group)) = drop_on {
            self.acts.push(Act::Send(json!({ "t": "knowledge_move", "ids": ids, "group": group })));
            p.ticked.clear();
        }
    }

    fn add_known(&mut self, ui: &mut Ui<'_>, group: &str) {
        self.know.adding = Some(group.into());
        ui.open_dialog("know kind");
        ui.request_repaint();
    }

    /// What agents may do of it without asking.
    fn know_rules(&mut self, ui: &mut Ui<'_>, l: Look, r: &Response, rules: &BTreeMap<String, String>) {
        ui.popover(r).w(330).children(|ui| {
            ui.column().w_fill().p(6).gap(10).children(|ui| {
                ui.text(tr!("agent 可以做什麼")).text_size(13.5).font_semibold();
                hint(ui, l, tr!("agent 能新增、修改、刪除它看得到的項目（回顧除外）。每個動作可以設成每次先問你，或直接做。"));
                for (key, name) in [("create", tr!("新增")), ("update", tr!("修改")), ("delete", tr!("刪除"))] {
                    ui.key(key, |ui| {
                        ui.row().w_fill().items_center().children(|ui| {
                            ui.text(name).text_size(13);
                            ui.spacer();
                            let mut at = (rules.get(key).map(String::as_str) == Some("auto")) as usize;
                            if segments(ui, l, &[tr!("每次問我"), tr!("不用問")], &mut at) {
                                let mut next = rules.clone();
                                next.insert(key.into(), ["ask", "auto"][at].into());
                                self.acts.push(Act::Send(json!({ "t": "knowledge_rules", "rules": next })));
                            }
                        });
                    });
                }
                hint(ui, l, tr!("不管哪一種，聊天裡都會留一行紀錄；修改記在歷程，刪除先進「已刪除」。"));
            });
        });
    }

    /// What can be done to all that is ticked.
    #[allow(clippy::too_many_arguments)]
    fn know_picked(&mut self, ui: &mut Ui<'_>, l: Look, k: &Knowledge, all: &[Row<'_>], picked: &[&Row<'_>], view: View, name: &mut String, ticked: &mut HashSet<String>) {
        let ids: Vec<&str> = picked.iter().map(|r| r.key).collect();
        let mut done = false;
        ui.row().w_fill().h(40).mx(24).mb(6).px(12).gap(8).items_center().rounded(10).bg(l.lit(0.7)).children(|ui| {
            ui.text(tr!("已選 {} 項", ids.len())).text_size(13).font_semibold();
            if view == View::Trash {
                if ui.button(tr!("還原")).icon(icons::REWIND).small().clicked() {
                    self.acts.push(Act::Send(json!({ "t": "knowledge_restore", "ids": ids })));
                    done = true;
                }
                if ui.button(tr!("永久刪除")).icon(icons::TRASH).small().clicked() {
                    self.acts.push(purge(&ids));
                }
            } else {
                let to = ui.button(tr!("搬到群組")).icon(icons::MOVE).small().response();
                ui.popover(&to).w(260).children(|ui| {
                    let enter = ui.text_input(name).placeholder(tr!("搜尋或打新群組名稱（/ 分層）")).small().w_fill().autofocus().submitted();
                    let new = clean(name);
                    let mut go = (enter && !new.is_empty()).then(|| new.clone());
                    let there = groups(all.iter().map(|r| r.group));
                    ui.scroll().w_fill().max_h(260).children(|ui| {
                        for g in there.iter().filter(|g| g.to_lowercase().contains(&new.to_lowercase())) {
                            if ui.key(g, |ui| ui.menu_item(g).icon(icons::FOLDER).clicked()) {
                                go = Some(g.clone());
                            }
                        }
                        if !new.is_empty() && !there.contains(&new) && ui.menu_item(tr!("新群組「{new}」")).icon(icons::ADD).clicked() {
                            go = Some(new.clone());
                        }
                        if ui.menu_item(tr!("移出群組（未分組）")).icon(icons::CLOSE).clicked() {
                            go = Some(String::new());
                        }
                    });
                    if let Some(g) = go {
                        self.acts.push(Act::Send(json!({ "t": "knowledge_move", "ids": ids, "group": g })));
                        ui.close_popover();
                        name.clear();
                        done = true;
                    }
                });
                let away = view == View::Archived;
                if ui.button(if away { tr!("放回") } else { tr!("歸檔") }).icon(if away { icons::UNARCHIVE } else { icons::ARCHIVE }).small().clicked() {
                    self.acts.push(Act::Send(json!({ "t": "knowledge_archive", "ids": ids, "archived": !away })));
                    done = true;
                }
                if ui.button(tr!("刪除")).icon(icons::TRASH).small().clicked() {
                    self.acts.push(delete(k, picked));
                }
            }
            ui.spacer();
            done |= ui.button(tr!("取消")).ghost().small().clicked();
        });
        if done {
            ticked.clear();
        }
    }

    /// One of them, beside the table; true once it is to be closed.
    fn know_drawer(&mut self, ui: &mut Ui<'_>, l: Look, k: &Knowledge, r: &Row<'_>) -> bool {
        let mut close = false;
        ui.row().w_fill().pl(18).pr(10).pt(14).gap(8).items_center().children(|ui| {
            ui.icon(kind_icon(r.kind)).size(16).text_color(l.dim);
            ui.text(&r.name).text_size(16).font_bold().truncate();
            ui.spacer();
            close = tool(ui, icons::CLOSE, tr!("關閉詳情"), false).clicked();
        });
        let n = uses(k, r.key, r.group);
        let mut about = format!("{} · {}", kind_name(r.kind), group_name(r.group));
        if let What::Item(i) = r.of {
            about.push_str(&format!(" · v{} · {} {}", i.version, who(&i.by), when(i.updated)));
        }
        if n > 0 {
            about.push_str(&tr!(" · {n} 個聊天引用"));
        }
        if r.archived {
            about.push_str(tr!(" · 已歸檔"));
        }
        ui.column().w_fill().px(18).pt(4).pb(8).gap(8).children(|ui| {
            ui.text(about).text_size(12).text_color(l.dim).w_fill();
            if let What::Item(i) = r.of {
                if i.deleted > 0 {
                    let why = if i.deleted_why.is_empty() { String::new() } else { tr!("「{}」", i.deleted_why) };
                    ui.text(tr!("{}刪除 · {}{why} · 30 天後會永久刪除", who(&i.deleted_by), when(i.deleted))).text_size(12.5).text_color(l.err).w_fill();
                }
                ui.row().children(|ui| segments(ui, l, &[tr!("內容"), tr!("歷程")], &mut self.know.tab));
            }
        });
        ui.column().w_fill().h(1).bg(l.line).children(|_| {});
        ui.scroll().fill().px(18).py(14).gap(10).children(|ui| match r.of {
            What::Item(i) if self.know.tab == 1 => self.know_history(ui, l, i),
            What::Item(i) => {
                let asked = item_view(ui, l, DRAWER - 38, i, Some(&self.know.shown));
                self.ask_secret(&i.id, asked);
            }
            What::Recap(x) => self.know_recap(ui, l, k, x),
            What::Wiki(w) => self.wiki_summary(ui, l, &w.project, &w.chat),
            What::Memory(m) => self.know_memory(ui, l, &m.project),
        });
        if matches!(r.of, What::Wiki(_) | What::Memory(_)) {
            return close;
        }
        ui.column().w_fill().h(1).bg(l.line).children(|_| {});
        ui.flow().w_fill().px(14).py(10).gap(6).children(|ui| {
            let b = |ui: &mut Ui<'_>, name: &str, icon: Icon| ui.key(name, |ui| ui.button(name).icon(icon).outline().small().clicked());
            match r.of {
                What::Item(i) if i.deleted > 0 => {
                    if b(ui, tr!("還原"), icons::REWIND) {
                        self.acts.push(Act::Send(json!({ "t": "knowledge_restore", "ids": [i.id] })));
                    }
                    if b(ui, tr!("永久刪除"), icons::TRASH) {
                        self.acts.push(purge(&[&i.id]));
                    }
                    return;
                }
                What::Item(i) => {
                    if b(ui, tr!("編輯"), icons::EDIT) {
                        self.know.form = Some(Form::new(i.clone()));
                        ui.open_dialog("know form");
                    }
                    if matches!(r.kind, "source" | "conn") && b(ui, tr!("標成已驗證"), icons::VERIFIED) {
                        self.acts.push(Act::Send(json!({ "t": "knowledge_verify", "id": i.id })));
                    }
                }
                What::Recap(x) => {
                    if b(ui, tr!("看原文"), icons::PREVIEW) {
                        self.read_recap(ui, Of::Project(x.project.clone()), x.recap.id, None);
                    }
                    let from = k.chats.get(&x.recap.chat);
                    let open = self.entry(&x.recap.chat).is_some();
                    let shut = from.filter(|o| !open && o.state == "closed" && !o.closed.is_empty());
                    let busy = self.model.books.making.get(&x.recap.chat).is_some_and(|m| m.id == x.recap.id && m.error.is_empty());
                    if (open || shut.is_some()) && !x.recap.summed() && !busy && b(ui, tr!("總結"), icons::RECAP) {
                        self.acts.push(Act::Send(json!({ "t": "recap_summarize", "panel": x.recap.chat, "id": x.recap.id })));
                    }
                    // Only a chat's latest goes back into it: the chat goes on from there.
                    let latest = k.recaps.iter().filter(|y| y.recap.chat == x.recap.chat).all(|y| y.recap.id <= x.recap.id);
                    if (open || shut.is_some()) && latest && !busy && b(ui, tr!("還原到聊天"), icons::REWIND) {
                        let name = from.map(|o| o.name.as_str()).filter(|n| !n.is_empty()).unwrap_or(if x.recap.chat_label.is_empty() { tr!("原本的聊天") } else { &x.recap.chat_label });
                        let back = json!({ "t": "recap_restore", "panel": x.recap.chat, "id": x.recap.id });
                        let (title, then) = match shut {
                            Some(o) => (tr!("「{name}」已經關閉，要重新打開並還原嗎？"), json!([{ "t": "closed_reopen", "id": o.closed }, back])),
                            None => (tr!("把這份回顧的訊息還原回「{name}」？"), json!([back])),
                        };
                        self.acts.push(Act::Sure { title, text: tr!("訊息放回原本的聊天，這份回顧和它的總結會拿掉。").into(), yes: tr!("還原").into(), then });
                    }
                    if open && b(ui, tr!("回到聊天"), icons::CHAT) {
                        self.acts.push(Act::Open(x.recap.chat.clone()));
                    }
                }
                _ => {}
            }
            if b(ui, if r.archived { tr!("放回") } else { tr!("歸檔") }, if r.archived { icons::UNARCHIVE } else { icons::ARCHIVE }) {
                self.acts.push(Act::Send(json!({ "t": "knowledge_archive", "ids": [r.key], "archived": !r.archived })));
            }
            if b(ui, tr!("刪除"), icons::TRASH) {
                self.acts.push(delete(k, &[r]));
            }
        });
        close
    }

    fn ask_secret(&mut self, id: &str, asked: Option<Asked>) {
        let (key, copy) = match asked {
            None => return,
            Some(Asked::Hide) => return self.know.shown = None,
            Some(Asked::Show(k)) => (k, false),
            Some(Asked::Copy(k)) => (k, true),
        };
        self.know.asked = Some((format!("{id}/{key}"), copy));
        self.acts.push(Act::Send(json!({ "t": "knowledge_secret", "id": id, "key": key })));
    }

    fn know_recap(&mut self, ui: &mut Ui<'_>, l: Look, k: &Knowledge, x: &Listed) {
        let d = &x.recap.draft;
        if d.summary.is_empty() {
            let busy = self.model.books.making.get(&x.recap.chat).is_some_and(|m| m.id == x.recap.id && m.error.is_empty());
            ui.text(if busy { tr!("總結中…") } else { tr!("還沒總結") }).text_size(13).text_color(l.dim);
        } else {
            ui.text(&d.summary).text_size(13.5).line_height(21).w_fill();
        }
        let from = k.chats.get(&x.recap.chat);
        let name = from.map(|o| o.name.as_str()).filter(|n| !n.is_empty()).unwrap_or(&x.recap.chat_label);
        let from = match from.map(|o| o.state.as_str()) {
            Some("gone") => tr!("來源聊天已刪除").into(),
            Some("closed") => tr!("{name}（已關閉）"),
            _ => name.to_string(),
        };
        let all = [x.project_name.clone(), from, format!("#{}–#{}", x.recap.from, x.recap.to), tr!("{} 則", x.recap.count)];
        ui.text(all.into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ")).text_size(12).text_color(l.dim).w_fill();
        for (i, c) in d.chapters.iter().enumerate() {
            ui.key(("chapter", i), |ui| {
                let (_, r) = ui.row().w_fill().px(8).py(6).gap(10).items_start().rounded(8).hover(|s| s.bg(l.lit(0.5))).children_with_response(|ui| {
                    ui.row().w(16).pt(2).justify_end().children(|ui| drop(ui.text(i + 1).mono().text_size(11.5).text_color(l.dim)));
                    ui.column().w_fill().gap(2).children(|ui| {
                        ui.text(&c.title).text_size(13).font_medium().w_fill();
                        ui.text(uncited(&c.desc)).text_size(12).line_height(18).text_color(l.dim).w_fill();
                    });
                });
                if r.clicked() {
                    self.read_recap(ui, Of::Project(x.project.clone()), x.recap.id, Some(c.from));
                }
            });
        }
        ui.flow().w_fill().gap(5).children(|ui| {
            for (i, t) in d.glossary.iter().enumerate() {
                ui.key(i, |ui| {
                    tag(ui, &t.name, l.dim, l.line);
                });
            }
        });
    }

    /// An item's versions, the newest first; going back to one makes a new one.
    fn know_history(&mut self, ui: &mut Ui<'_>, l: Look, i: &Item) {
        let acts = &mut self.acts;
        let Some(all) = self.model.books.history.want(&i.id, || acts.push(Act::Quiet(json!({ "t": "knowledge_history", "id": i.id })))) else { return none(ui, l, tr!("載入中…")) };
        for (n, v) in all.iter().enumerate().rev() {
            let was: Option<&Version> = n.checked_sub(1).and_then(|n| all.get(n));
            let on = self.know.version == Some(v.item.version);
            ui.key(v.item.version, |ui| {
                let (_, r) = ui.column().w_fill().px(10).py(8).gap(3).rounded(8).border(1, l.line).when(on, |c| c.bg(l.lit(0.4))).hover(|s| s.bg(l.lit(0.5))).children_with_response(|ui| {
                    ui.row().w_fill().gap(8).items_center().children(|ui| {
                        ui.text(format_args!("v{}", v.item.version)).text_size(13).font_semibold();
                        ui.text(who(v.meta.by.as_ref().unwrap_or(&v.item.by))).text_size(13);
                        if v.meta.approved {
                            tag(ui, tr!("經你同意"), l.dim, l.line);
                        }
                        ui.spacer();
                        ui.text(when(v.item.updated)).text_size(12).text_color(l.dim);
                    });
                    if !v.meta.reason.is_empty() {
                        ui.text(tr!("「{}」", v.meta.reason)).text_size(12.5).w_fill();
                    }
                    let what = match was {
                        None => tr!("建立").into(),
                        Some(_) if v.changed.is_empty() => "—".into(),
                        Some(_) => v.changed.iter().map(|k| part_name(i, k)).collect::<Vec<_>>().join(tr!("、")),
                    };
                    ui.text(what).text_size(12).text_color(l.dim).w_fill();
                });
                if r.clicked() {
                    self.know.version = if on { None } else { Some(v.item.version) };
                }
                if on {
                    if let Some(was) = was {
                        diff(ui, l, &was.item, &v.item, &v.changed);
                    }
                    if v.item.version != i.version && i.deleted == 0 && ui.button(tr!("還原成 v{}", v.item.version)).icon(icons::REWIND).outline().small().clicked() {
                        // As it was then, over the one there is now.
                        let back = Item { id: i.id.clone(), version: i.version, archived: i.archived, ..v.item.clone() };
                        self.acts.push(Act::Send(json!({ "t": "knowledge_save", "item": back })));
                    }
                }
            });
        }
    }

    /// A project's memory: its lessons and notes, what happened, its words.
    fn know_memory(&mut self, ui: &mut Ui<'_>, l: Look, project: &str) {
        let acts = &mut self.acts;
        let Some(m) = self.model.books.memories.want(project, || acts.push(Act::Quiet(json!({ "t": "memory_list", "project": project })))) else { return none(ui, l, tr!("載入中…")) };
        let tidy = self.model.books.tidies.get(project).cloned().unwrap_or_default();
        let busy = tidy.state == "working";
        if ui.button(if busy { tr!("整理中…") } else { tr!("整理記憶") }).icon(icons::SUMMARIZE).outline().small().disabled(busy).clicked() {
            self.acts.push(Act::Send(json!({ "t": "memory_tidy", "project": project })));
        }
        match tidy.state.as_str() {
            "done" => drop(ui.text(&tidy.report).text_size(12.5).line_height(19).text_color(l.dim).w_fill()),
            "failed" => drop(ui.text(&tidy.error).text_size(12.5).text_color(l.err).w_fill()),
            _ => {}
        }
        // The last 30 days' mistakes, and the kind most made.
        let wrong: Vec<&Happened> = m.events.iter().filter(|e| mistake(&e.kind) && now().saturating_sub(e.at) < 30 * DAY).collect();
        if !wrong.is_empty() {
            let mut n: BTreeMap<&str, usize> = BTreeMap::new();
            wrong.iter().filter(|e| !e.group.is_empty()).for_each(|e| *n.entry(&e.group).or_default() += 1);
            let most = n.into_iter().max_by_key(|x| x.1).map_or(String::new(), |x| tr!("，最常犯：{}", x.0));
            ui.text(tr!("這 30 天 {} 次錯誤{most}", wrong.len())).text_size(12.5).text_color(l.dim).w_fill();
        }
        let of = |notes: bool| {
            let mut all: Vec<&Lesson> = m.lessons.iter().filter(|x| x.is_note() == notes).collect();
            all.sort_by_key(|x| !x.off.is_empty());
            all
        };
        let live = |notes: bool| of(notes).iter().filter(|x| x.off.is_empty()).count();
        let names = [tr!("教訓 {}", live(false)), tr!("筆記 {}", live(true)), tr!("事件 {}", m.events.len()), tr!("詞彙 {}", m.terms.len())];
        ui.row().children(|ui| segments(ui, l, &names.each_ref().map(String::as_str), &mut self.know.part));
        match self.know.part {
            n @ (0 | 1) => {
                let all = of(n == 1);
                if all.is_empty() {
                    hint(ui, l, if n == 1 { tr!("還沒有筆記。agent 試出做法、規則或環境特性時會寫下來（沒有出錯的那種）。") } else { tr!("還沒有教訓。agent 遇到一開始做錯、後來找到正確做法時會寫下來。") });
                }
                for x in all {
                    ui.key(&x.id, |ui| self.lesson(ui, l, project, x, &m.events));
                }
            }
            2 => {
                if m.events.is_empty() {
                    hint(ui, l, tr!("還沒有記錄。"));
                }
                for e in m.events.iter().rev().take(60) {
                    ui.key(&e.id, |ui| {
                        ui.column().w_fill().gap(3).children(|ui| {
                            ui.row().w_fill().gap(6).items_start().children(|ui| {
                                tag(ui, happened(&e.kind), if mistake(&e.kind) { l.err } else { l.dim }, l.line);
                                ui.text(&e.text).text_size(13).line_height(19).w_fill();
                            });
                            if !e.outcome.is_empty() {
                                ui.text(format_args!("→ {}", e.outcome)).text_size(12.5).text_color(l.dim).w_fill();
                            }
                            let learned = m.lessons.iter().find(|x| x.id == e.lesson).map(|x| format!("→ {}", x.label()));
                            let by = if e.alias.is_empty() { String::new() } else { format!("@{}{}", e.alias, if e.model.is_empty() { String::new() } else { tr!("（{}）", e.model) }) };
                            let all = [by, kind_of(&e.group, &e.category), learned.unwrap_or_default(), when(e.at)];
                            ui.text(all.into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ")).text_size(11.5).text_color(l.dim).w_fill();
                        });
                    });
                }
            }
            _ => {
                let bare = m.terms.iter().filter(|t| t.aliases.is_empty()).count();
                if bare > 0 {
                    hint(ui, l, &tr!("有 {bare} 個詞彙還沒有對照名稱，按「整理記憶」會補上。"));
                }
                for (i, t) in m.terms.iter().enumerate() {
                    ui.key(i, |ui| {
                        ui.row().w_fill().gap(12).items_start().children(|ui| {
                            ui.text(&t.name).text_size(13).w(150);
                            ui.text(if t.aliases.is_empty() { "—".into() } else { t.aliases.join(" · ") }).text_size(13).text_color(l.dim).w_fill();
                        });
                    });
                }
            }
        }
    }

    fn lesson(&mut self, ui: &mut Ui<'_>, l: Look, project: &str, x: &Lesson, events: &[Happened]) {
        let off = !x.off.is_empty();
        ui.column().w_fill().px(12).py(10).gap(6).rounded(10).border(1, l.line).opacity(if off { 0.6 } else { 1.0 }).children(|ui| {
            ui.row().w_fill().gap(8).items_start().children(|ui| {
                ui.text(x.label()).mono().text_size(12).text_color(l.dim);
                ui.text(&x.when).text_size(13).font_semibold().line_height(19).w_fill();
            });
            if !x.is_note() {
                ui.text(tr!("先試了：{}", x.tried)).text_size(12.5).line_height(19).text_color(l.dim).w_fill();
            }
            ui.text(format_args!("{}{}", if x.is_note() { "" } else { tr!("後來有效的：") }, x.worked)).text_size(12.5).line_height(19).w_fill();
            let mut all = vec![if x.by.is_empty() { String::new() } else { format!("@{}", x.by) }, kind_of(&x.group, &x.category), when(x.updated.max(x.at)), x.evidence.iter().map(|n| format!("#{n}")).collect::<Vec<_>>().join(" ")];
            if off {
                all.push(tr!("已停用：{}", x.off));
            }
            ui.text(all.into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ")).text_size(11.5).text_color(l.dim).w_fill();
            let from: Vec<String> = events.iter().filter(|e| x.events.contains(&e.id) && e.kind != "lesson").map(|e| tr!("{}「{}」", happened(&e.kind), e.text.chars().take(40).collect::<String>())).collect();
            if !from.is_empty() {
                ui.text(tr!("起因：{}", from.join(tr!("、")))).text_size(11.5).text_color(l.dim).w_fill();
            }
            ui.row().gap(6).children(|ui| {
                let (name, icon) = if off { (tr!("啟用"), icons::UNARCHIVE) } else { (tr!("停用"), icons::ARCHIVE) };
                if ui.button(name).icon(icon).ghost().small().clicked() {
                    self.acts.push(Act::Send(json!({ "t": "lesson_set", "project": project, "id": x.id, "off": if off { "" } else { tr!("你停用的") } })));
                }
                if ui.button(tr!("刪除")).icon(icons::TRASH).ghost().small().clicked() {
                    self.acts.push(Act::Sure { title: tr!("刪除 {}？", x.label()), text: tr!("刪除後不能復原。只是暫時不用的話，可以停用。").into(), yes: tr!("刪除").into(), then: json!({ "t": "lesson_set", "project": project, "id": x.id, "delete": true }) });
                }
            });
        });
    }

    /// Materials' part: the chat's recaps and Wiki, and what its agents can look up.
    pub fn know_pane(&mut self, ui: &mut Ui<'_>, panel: &str, chat: &Chat, q: &str) {
        let l = look(ui);
        let (Some(k), Some(project)) = (self.knowledge(), self.project_of(panel).map(|p| p.id.clone())) else {
            // The chat's own wait for none of the rest.
            return match self.know.chip.as_str() {
                "recap" => self.recap_pane(ui, panel, chat, q),
                "decisions" => self.wiki_pane(ui, panel),
                _ => none(ui, l, tr!("載入中…")),
            };
        };
        let all = rows(&k);
        let (auto, manual) = seen(&k, &all, &project, panel);
        let on = self.know.chip.clone();
        ui.flow().w_fill().ml(-4).gap(2).children(|ui| {
            for (id, name) in std::iter::once(("", tr!("全部"))).chain(kinds().iter().map(|x| (x.0, x.1))) {
                let n = auto.iter().chain(&manual).filter(|r| id.is_empty() || r.kind == id).count();
                let n = if id == "recap" { n.max(chat.recaps.len()) } else { n };
                if ui.key(id, |ui| chip(ui, l, None, name, Some(n), on == id)) {
                    self.know.chip = id.into();
                }
            }
        });
        match on.as_str() {
            "recap" => self.recap_pane(ui, panel, chat, q),
            "decisions" => self.wiki_pane(ui, panel),
            _ => {}
        }
        // The project's own have their cards above.
        let own = |r: &Row| match r.of {
            What::Recap(x) => x.project == project,
            What::Wiki(x) => x.project == project,
            What::Memory(x) => x.project == project,
            What::Item(_) => false,
        };
        let pick = |list: Vec<&'_ Row<'_>>| -> Vec<usize> {
            let mut out: Vec<&Row> = list.into_iter().filter(|r| (on.is_empty() || r.kind == on) && r.has(q) && !(matches!(on.as_str(), "recap" | "decisions" | "memory") && own(r))).collect();
            out.sort_by_key(|r| std::cmp::Reverse(r.updated));
            out.iter().filter_map(|r| all.iter().position(|x| x.key == r.key)).collect()
        };
        let (auto, manual) = (pick(auto), pick(manual));
        let empty = (vec![], vec![]);
        let (scope, refs) = (k.scopes.get(&project).unwrap_or(&empty.0), k.refs.get(panel).unwrap_or(&empty.1));
        let names: Vec<&str> = scope.iter().map(|s| group_name(s)).collect();
        ui.row().w_fill().pt(8).gap(6).items_center().children(|ui| {
            ui.text(tr!("自動")).text_size(12).font_semibold().text_color(l.dim);
            ui.text(if names.is_empty() { "—".into() } else { names.join(tr!("、")) }).text_size(12).text_color(l.dim).truncate();
            ui.spacer();
            let gear = tool(ui, icons::SETTINGS.at(14.0), tr!("這個專案自動看得到的群組"), false);
            self.know_scope(ui, l, &gear, &project, scope, &all);
        });
        if auto.is_empty() {
            hint(ui, l, tr!("專案設定勾的群組裡還沒有東西"));
        }
        for &i in auto.iter().take(if self.know.all { usize::MAX } else { FEW }) {
            ui.key(("auto", all[i].key), |ui| self.known(ui, l, &k, panel, &project, &all[i], 0, false));
        }
        if auto.len() > FEW && ui.button(if self.know.all { tr!("收起").to_string() } else { tr!("看全部 {} 項", auto.len()) }).ghost().small().clicked() {
            self.know.all = !self.know.all;
        }
        ui.row().w_fill().pt(8).gap(6).items_center().children(|ui| {
            ui.text(tr!("手動引用")).text_size(12).font_semibold().text_color(l.dim);
            ui.spacer();
            if ui.button(tr!("引用")).icon(icons::ADD).ghost().small().clicked() {
                self.know.picking = Some(Picking { panel: panel.into(), query: String::new(), picked: HashSet::new() });
                ui.open_dialog("know refs");
            }
        });
        let given: Vec<&str> = refs.iter().filter_map(|r| r.id.strip_prefix("g:")).collect();
        let single = |r: &Row| refs.iter().any(|x| x.id == r.key);
        for g in &given {
            let there = !scope.is_empty() && scope.iter().any(|s| !s.is_empty() && within(g, s));
            let under: Vec<usize> = manual.iter().copied().filter(|&i| within(all[i].group, g) && !single(&all[i])).collect();
            ui.key(("group", *g), |ui| {
                let shut = self.know.shut.contains(*g);
                let over = quote::over(ui);
                let (_, r) = ui.row().w_fill().h(32).pl(15).pr(2).gap(7).items_center().rounded(8).hover(|s| s.bg(l.lit(0.5))).children_with_response(|ui| {
                    quote::grip(ui, over, 1.0);
                    if !there {
                        ui.icon(if shut { icons::EXPAND } else { icons::DROPDOWN }).size(12).text_color(l.dim);
                    }
                    ui.icon(icons::FOLDER).size(14).text_color(l.dim);
                    ui.text(g).text_size(13).truncate();
                    ui.spacer();
                    ui.text(if there { tr!("自動看得到").into() } else { tr!("整個群組 · {}", under.len()) }).text_size(11.5).text_color(l.dim);
                    quote::button(ui, &mut self.acts, panel, quote::of("knowledge", format_args!("g:{g}"), g));
                    self.unref(ui, panel, &format!("g:{g}"));
                });
                quote::set_over(ui, over, &r);
                quote::drag(ui, &r, panel, &quote::of("knowledge", format_args!("g:{g}"), g), g);
                if r.clicked() && !there && !self.know.shut.remove(*g) {
                    self.know.shut.insert(g.to_string());
                }
                if !shut && !there {
                    for &i in &under {
                        ui.key(all[i].key, |ui| self.known(ui, l, &k, panel, &project, &all[i], 1, false));
                    }
                }
            });
        }
        let alone: Vec<usize> = manual.iter().copied().filter(|&i| single(&all[i])).collect();
        for &i in &alone {
            ui.key(("one", all[i].key), |ui| self.known(ui, l, &k, panel, &project, &all[i], 0, true));
        }
        if alone.is_empty() && given.is_empty() {
            hint(ui, l, tr!("還沒有手動引用的"));
        }
    }

    fn unref(&mut self, ui: &mut Ui<'_>, panel: &str, id: &str) {
        if tool(ui, icons::CLOSE.at(13.0), tr!("取消引用"), false).clicked() {
            self.acts.push(Act::Send(json!({ "t": "knowledge_refs", "panel": panel, "remove": [id] })));
        }
    }

    /// One of them on a chat's list.
    #[allow(clippy::too_many_arguments)]
    fn known(&mut self, ui: &mut Ui<'_>, l: Look, k: &Knowledge, panel: &str, project: &str, r: &Row<'_>, depth: usize, by_hand: bool) {
        let given = k.refs.get(panel).and_then(|all| all.iter().find(|x| x.id == r.key));
        let what = match r.of {
            What::Recap(x) if x.recap.chat == panel => quote::of("recap", x.recap.id, &r.name),
            _ => quote::of("knowledge", r.key, &r.name),
        };
        let over = quote::over(ui);
        let (_, hit) = ui.row().w_fill().h(32).pl(15).pr(2).gap(7).items_center().rounded(8).hover(|s| s.bg(l.lit(0.5))).children_with_response(|ui| {
            quote::grip(ui, over, 1.0);
            deep(ui, depth);
            ui.icon(kind_icon(r.kind)).size(14).text_color(l.dim);
            ui.text(&r.name).text_size(13).truncate();
            if given.is_some_and(|g| g.v > 0 && g.v < r.version) {
                tag(ui, tr!("有更新"), l.warn, l.warn.alpha(0.5));
            }
            if r.archived {
                tag(ui, tr!("已歸檔"), l.dim, l.line);
            }
            ui.spacer();
            let v = if r.version > 0 { format!(" · v{}", r.version) } else { String::new() };
            ui.text(format_args!("{}{v}", group_name(r.group))).text_size(11.5).text_color(l.dim);
            quote::button(ui, &mut self.acts, panel, what.clone());
            if by_hand {
                self.unref(ui, panel, r.key);
            }
        });
        quote::set_over(ui, over, &hit);
        quote::drag(ui, &hit, panel, &what, &r.name);
        if !hit.clicked() {
            return;
        }
        match r.of {
            What::Recap(x) => self.read_recap(ui, if x.project == project { Of::Chat(panel.into()) } else { Of::Project(x.project.clone()) }, x.recap.id, None),
            What::Wiki(w) => self.open_wiki(ui, &w.project, &w.chat, true, None),
            What::Memory(_) => self.acts.push(Act::Know(r.key.into())),
            What::Item(_) => {
                self.know.turn();
                self.know.card = Some((panel.into(), r.key.into(), false));
                ui.open_dialog("know card");
                ui.request_repaint();
            }
        }
    }

    /// The groups all of a project's agents see.
    fn know_scope(&mut self, ui: &mut Ui<'_>, l: Look, gear: &Response, project: &str, scope: &[String], all: &[Row<'_>]) {
        ui.popover(gear).w(300).children(|ui| {
            ui.column().w_fill().p(6).gap(8).children(|ui| {
                hint(ui, l, tr!("勾了的群組，這個專案的 agent 自動搜得到；其他群組可以在聊天裡手動引用。"));
                ui.scroll().w_fill().max_h(300).gap(6).children(|ui| {
                    let mut names = groups(all.iter().filter(|r| !r.deleted).map(|r| r.group).chain(scope.iter().map(String::as_str)));
                    names.push(String::new());
                    for g in names {
                        ui.key(&g, |ui| {
                            let mut on = scope.contains(&g);
                            ui.row().w_fill().children(|ui| {
                                deep(ui, g.matches('/').count());
                                let name = group_name(&g).rsplit('/').next().unwrap_or("").to_string();
                                if ui.checkbox(&mut on, name).changed() {
                                    let mut next: Vec<&String> = scope.iter().filter(|s| **s != g).collect();
                                    if on {
                                        next.push(&g);
                                    }
                                    self.acts.push(Act::Send(json!({ "t": "knowledge_scope", "project": project, "groups": next })));
                                }
                            });
                        });
                    }
                });
            });
        });
    }

    pub fn know_dialogs(&mut self, ui: &mut Ui<'_>) {
        self.know_kinds(ui);
        self.know_refs(ui);
        self.know_card(ui);
        self.know_form(ui);
        // Away from the page nothing secret is kept.
        if self.know.shown.is_some() && !ui.is_dialog_open("know card") && self.open.as_deref() != Some(crate::home::KNOWLEDGE) {
            self.know.shown = None;
        }
    }

    fn know_kinds(&mut self, ui: &mut Ui<'_>) {
        let Some(group) = self.know.adding.clone() else { return };
        let l = look(ui);
        let mut kind = None;
        ui.dialog("know kind").title(tr!("新增 · 選類型")).children(|ui| {
            for (id, about) in [("source", tr!("資料表、報表、API：在哪、口徑、誰負責")), ("conn", tr!("Postgres、Redis、Kafka、API…的連線方式")), ("note", tr!("一段 Markdown")), ("custom", tr!("自己挑欄位"))] {
                ui.key(id, |ui| {
                    let (_, r) = ui.row().w_fill().px(12).py(10).gap(12).items_center().rounded(10).border(1, l.line).hover(|s| s.bg(l.lit(0.5))).children_with_response(|ui| {
                        ui.icon(kind_icon(id)).size(18).text_color(l.dim);
                        ui.column().w_fill().gap(2).children(|ui| {
                            ui.text(kind_name(id)).text_size(13.5).font_semibold();
                            ui.text(about).text_size(12).text_color(l.dim);
                        });
                    });
                    if r.clicked() {
                        kind = Some(id);
                    }
                });
            }
            hint(ui, l, tr!("回顧不能新增，只會從封存聊天產生。"));
        });
        if let Some(k) = kind {
            self.know.form = Some(Form::of_kind(k, &group));
            ui.close_dialog("know kind");
            ui.open_dialog("know form");
            ui.request_repaint();
        }
        if !ui.is_dialog_open("know kind") {
            self.know.adding = None;
        }
    }

    /// Things and whole groups to give a chat.
    fn know_refs(&mut self, ui: &mut Ui<'_>) {
        let Some(mut p) = self.know.picking.take() else { return };
        let l = look(ui);
        let k = self.knowledge();
        let project = self.project_of(&p.panel).map(|x| x.id.clone()).unwrap_or_default();
        ui.dialog("know refs").pane(560.0, 600.0).children(|ui| {
            let Some(k) = k else { return none(ui, l, tr!("載入中…")) };
            let all = rows(&k);
            let empty = (vec![], vec![]);
            let (scope, refs) = (k.scopes.get(&project).unwrap_or(&empty.0), k.refs.get(&p.panel).unwrap_or(&empty.1));
            let live: Vec<&Row> = all.iter().filter(|r| !r.archived && !r.deleted && r.has(&p.query)).collect();
            ui.column().w_fill().px(18).pt(16).pb(10).gap(10).children(|ui| {
                ui.text(tr!("引用知識到這個聊天")).text_size(15).font_bold();
                ui.text_input(&mut p.query).placeholder(tr!("搜尋名稱、內容、名詞、章節…")).small().w_fill().autofocus();
            });
            // Why one can't be ticked: it is seen here already.
            let taken = |picked: &HashSet<String>, id: &str, group: &str| -> Option<String> {
                if refs.iter().any(|r| r.id == id) {
                    return Some(tr!("已引用").into());
                }
                if in_scope(scope, group) {
                    return Some(tr!("自動看得到").into());
                }
                let mut whole = refs.iter().map(|r| r.id.as_str()).chain(picked.iter().map(String::as_str)).filter(|x| *x != id).filter_map(|x| x.strip_prefix("g:"));
                whole.find(|g| within(group, g)).map(|g| tr!("含在「{g}」裡"))
            };
            let mut tick = |ui: &mut Ui<'_>, id: &str, group: &str, depth: usize, icon: Icon, name: &str, about: &str| -> bool {
                let why = taken(&p.picked, id, group);
                ui.key(id, |ui| {
                    ui.row().w_fill().h(30).gap(8).items_center().opacity(if why.is_some() { 0.6 } else { 1.0 }).children(|ui| {
                        deep(ui, depth);
                        let mut on = why.is_none() && p.picked.contains(id);
                        if ui.checkbox(&mut on, "").aria_label(name).disabled(why.is_some()).changed() && !p.picked.remove(id) {
                            p.picked.insert(id.into());
                        }
                        ui.icon(icon).size(14).text_color(l.dim);
                        ui.text(name).text_size(13).truncate();
                        ui.spacer();
                        ui.text(why.as_deref().unwrap_or(about)).text_size(11.5).text_color(l.dim);
                    });
                });
                why.is_some() || p.picked.contains(id)
            };
            ui.scroll().fill().px(18).children(|ui| {
                for g in groups(live.iter().map(|r| r.group)) {
                    let depth = g.matches('/').count();
                    let n = all.iter().filter(|r| !r.deleted && within(r.group, &g)).count();
                    // A group taken whole stands for what is in it.
                    if tick(ui, &format!("g:{g}"), &g, depth, icons::FOLDER, g.rsplit('/').next().unwrap_or(&g), &tr!("整個群組 · {n} 項")) {
                        continue;
                    }
                    for r in live.iter().filter(|r| r.group == g) {
                        tick(ui, r.key, r.group, depth + 1, kind_icon(r.kind), &r.name, kind_name(r.kind));
                    }
                }
                let loose: Vec<&&Row> = live.iter().filter(|r| r.group.is_empty()).collect();
                if !loose.is_empty() {
                    section(ui, l, tr!("未分組"), loose.len());
                }
                for r in loose {
                    tick(ui, r.key, "", 0, kind_icon(r.kind), &r.name, kind_name(r.kind));
                }
                if live.is_empty() {
                    none(ui, l, tr!("沒有符合的"));
                }
            });
            ui.row().w_fill().px(18).py(12).gap(8).justify_end().children(|ui| {
                if ui.button(tr!("取消")).ghost().small().clicked() {
                    ui.close_dialog("know refs");
                }
                if ui.button(tr!("引用 {} 項", p.picked.len())).primary().small().disabled(p.picked.is_empty()).clicked() {
                    let mut ids: Vec<&String> = p.picked.iter().collect();
                    ids.sort();
                    let add: Vec<Value> = ids.iter().map(|id| json!({ "id": id, "v": k.items.iter().find(|i| i.id == **id).map_or(0, |i| i.version) })).collect();
                    self.acts.push(Act::Send(json!({ "t": "knowledge_refs", "panel": p.panel, "add": add })));
                    ui.close_dialog("know refs");
                }
            });
        });
        if ui.is_dialog_open("know refs") {
            self.know.picking = Some(p);
        }
    }

    /// An item as a chat has it: read only, and what changed since it was given to it.
    fn know_card(&mut self, ui: &mut Ui<'_>) {
        let Some((panel, id, mut open)) = self.know.card.clone() else { return };
        let l = look(ui);
        let k = self.knowledge();
        ui.dialog("know card").pane(620.0, 560.0).children(|ui| {
            let Some(i) = k.as_ref().and_then(|k| k.items.iter().find(|i| i.id == id)) else { return none(ui, l, tr!("這筆已經不在了")) };
            let given = k.as_ref().and_then(|k| k.refs.get(&panel)).and_then(|all| all.iter().find(|r| r.id == id));
            ui.column().w_fill().px(20).pt(16).pb(10).gap(4).children(|ui| {
                ui.row().w_fill().gap(8).items_center().children(|ui| {
                    ui.icon(kind_icon(&i.kind)).size(16).text_color(l.dim);
                    ui.text(&i.name).text_size(16).font_bold().truncate();
                    ui.spacer();
                    if given.is_some() && ui.button(tr!("取消引用")).ghost().small().clicked() {
                        self.acts.push(Act::Send(json!({ "t": "knowledge_refs", "panel": panel, "remove": [id] })));
                        ui.close_dialog("know card");
                    }
                    if ui.button(tr!("在知識頁打開")).ghost().small().clicked() {
                        self.acts.push(Act::Know(id.clone()));
                        ui.close_dialog("know card");
                    }
                });
                ui.text(format_args!("v{} · {} · {} · {} {}", i.version, kind_name(&i.kind), group_name(&i.group), who(&i.by), when(i.updated))).text_size(12).text_color(l.dim);
            });
            ui.scroll().fill().px(20).pb(18).gap(12).children(|ui| {
                if let Some(g) = given.filter(|g| g.v > 0 && g.v < i.version) {
                    ui.column().w_fill().px(12).py(10).gap(8).rounded(8).bg(l.warn.alpha(0.12)).children(|ui| {
                        ui.text(tr!("已由 {} 更新（v{} → v{}）", who(&i.by), g.v, i.version)).text_size(13).w_fill();
                        ui.row().gap(6).children(|ui| {
                            if ui.button(tr!("看改了什麼")).small().clicked() {
                                open = !open;
                            }
                            if ui.button(tr!("知道了")).small().clicked() {
                                self.acts.push(Act::Send(json!({ "t": "knowledge_refs", "panel": panel, "add": [{ "id": id, "v": i.version }] })));
                            }
                        });
                        let acts = &mut self.acts;
                        let all = if open { self.model.books.history.want(&id, || acts.push(Act::Quiet(json!({ "t": "knowledge_history", "id": id })))) } else { None };
                        if let Some(was) = all.as_ref().and_then(|a| a.iter().find(|v| v.item.version == g.v)) {
                            let mut keys: Vec<String> = i.fields.iter().filter(|f| was.item.field(&f.key) != f.value).map(|f| f.key.clone()).collect();
                            if was.item.body != i.body {
                                keys.push("body".into());
                            }
                            diff(ui, l, &was.item, i, &keys);
                        }
                    });
                }
                let asked = item_view(ui, l, 580, i, Some(&self.know.shown));
                self.ask_secret(&i.id, asked);
            });
        });
        if ui.is_dialog_open("know card") {
            self.know.card = Some((panel, id, open));
        } else {
            self.know.card = None;
            (self.know.shown, self.know.asked) = (None, None);
        }
    }

    fn know_form(&mut self, ui: &mut Ui<'_>) {
        let Some(mut f) = self.know.form.take() else { return };
        let l = look(ui);
        let all = self.knowledge();
        let there = all.as_ref().map(|k| groups(k.items.iter().map(|i| i.group.as_str()).chain(k.recaps.iter().map(|r| r.group.as_str())))).unwrap_or_default();
        ui.dialog("know form").pane(620.0, 680.0).children(|ui| {
            ui.row().w_fill().px(20).pt(16).pb(8).gap(8).items_center().children(|ui| {
                ui.icon(kind_icon(&f.item.kind)).size(16).text_color(l.dim);
                ui.text(&f.title).text_size(16).font_bold().truncate();
            });
            ui.scroll().fill().px(20).pb(16).gap(14).children(|ui| {
                field(ui, l, tr!("名稱"), |ui| drop(ui.text_input(&mut f.item.name).aria_label(tr!("名稱")).autofocus().w_fill()));
                field(ui, l, tr!("群組（選填）"), |ui| {
                    ui.row().w_fill().gap(6).items_center().children(|ui| {
                        ui.text_input(&mut f.item.group).aria_label(tr!("群組")).placeholder(tr!("未分組")).w_fill();
                        if !there.is_empty() {
                            let r = tool(ui, icons::FOLDER, tr!("選一個群組"), false);
                            if let Some(g) = crate::settings::choose(ui, &r, &f.item.group, there.iter().map(|g| (g.as_str(), g.as_str(), ""))) {
                                f.item.group = g;
                            }
                        }
                    });
                });
                field(ui, l, tr!("標籤"), |ui| drop(ui.text_input(&mut f.tags).aria_label(tr!("標籤")).placeholder(tr!("用逗號分隔")).w_fill()));
                let (mut engine, mut gone) = (None, None);
                for (n, x) in f.item.fields.iter_mut().enumerate() {
                    ui.key(x.key.clone(), |ui| {
                        let name = if x.label.is_empty() { x.key.clone() } else { x.label.clone() };
                        ui.column().w_fill().gap(5).children(|ui| {
                            ui.row().w_fill().gap(5).items_center().children(|ui| {
                                if x.kind == "secret" {
                                    ui.icon(icons::LOCK).size(12).text_color(l.dim);
                                }
                                ui.text(&name).text_size(12.5).text_color(l.fg2);
                                if x.key.starts_with("x_") && tool(ui, icons::CLOSE.at(12.0), &tr!("移除「{name}」"), false).clicked() {
                                    gone = Some(n);
                                }
                            });
                            match x.kind.as_str() {
                                "select" => {
                                    let mut of = choices(&x.key);
                                    // A field of one's own has no choices: what it says is written.
                                    if of.len() < 2 {
                                        return drop(ui.text_input(&mut x.value).aria_label(&name).w_fill());
                                    }
                                    if !of.iter().any(|c| c.0 == x.value) {
                                        of.push((x.value.clone(), x.value.clone()));
                                    }
                                    ui.row().children(|ui| {
                                        if let Some(v) = picker(ui, l, &x.value, &of) {
                                            if x.key == "engine" { engine = Some(v) } else { x.value = v }
                                        }
                                    });
                                }
                                "multiline" | "code" => drop(ui.text_input(&mut x.value).aria_label(&name).multiline(3).max_rows(10).w_fill()),
                                "secret" => secret(ui, l, x, &name, f.secrets.entry(x.key.clone()).or_insert(Secret::Typed(String::new()))),
                                "date" => drop(ui.text_input(&mut x.value).aria_label(&name).placeholder("2026-01-31").w_fill()),
                                _ => drop(ui.text_input(&mut x.value).aria_label(&name).w_fill()),
                            }
                        });
                    });
                }
                if let Some(n) = gone {
                    f.item.fields.remove(n);
                }
                if let Some(e) = engine {
                    f.engine(&e);
                }
                ui.row().w_fill().gap(6).items_center().children(|ui| {
                    let enter = ui.text_input(&mut f.extra.0).aria_label(tr!("自訂欄位名稱")).placeholder(tr!("自訂欄位名稱")).small().w_fill().submitted();
                    let of: Vec<(String, String)> = types().iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
                    if let Some(v) = picker(ui, l, &f.extra.1, &of) {
                        f.extra.1 = v;
                    }
                    if (ui.button(tr!("加欄位")).icon(icons::ADD).small().clicked() || enter) && !f.extra.0.trim().is_empty() {
                        // One of the same moment has another name already.
                        let key = (now()..).map(|t| format!("x_{t:x}")).find(|k| !f.item.fields.iter().any(|x| x.key == *k)).unwrap_or_default();
                        f.item.fields.push(Field { key, label: f.extra.0.trim().into(), kind: f.extra.1.clone(), ..Field::default() });
                        f.extra.0.clear();
                    }
                });
                let note = f.item.kind == "note";
                field(ui, l, body_name(&f.item.kind), |ui| drop(ui.text_input(&mut f.item.body).aria_label(tr!("內容")).multiline(if note { 10 } else { 4 }).max_rows(18).w_fill()));
            });
            ui.column().w_fill().h(1).bg(l.line).children(|_| {});
            ui.row().w_fill().px(20).py(12).gap(8).justify_end().children(|ui| {
                if ui.button(tr!("取消")).ghost().clicked() {
                    ui.close_dialog("know form");
                }
                if ui.button(if f.to.is_some() { tr!("同意") } else { tr!("儲存") }).primary().disabled(f.waiting).clicked() {
                    match f.done() {
                        Err(e) => drop(ui.toast(e).key("know form")),
                        Ok((item, secrets)) => match &f.to {
                            Some((panel, msg)) => {
                                self.acts.push(Act::Send(json!({ "t": "knowledge_decide", "panel": panel, "msg": msg, "approve": true, "item": item, "secrets": secrets })));
                                ui.close_dialog("know form");
                            }
                            None => {
                                f.waiting = true;
                                self.acts.push(Act::Send(json!({ "t": "knowledge_save", "item": item, "secrets": secrets })));
                            }
                        },
                    }
                }
            });
        });
        if ui.is_dialog_open("know form") {
            self.know.form = Some(f);
        }
    }
}

fn field(ui: &mut Ui<'_>, l: Look, name: &str, f: impl FnOnce(&mut Ui<'_>)) {
    ui.key(name, |ui| {
        ui.column().w_fill().gap(5).children(|ui| {
            ui.text(name).text_size(12.5).text_color(l.fg2);
            f(ui);
        });
    });
}

/// A secret: typed, for the system's keyring, or a link into a vault.
fn secret(ui: &mut Ui<'_>, l: Look, x: &mut Field, name: &str, how: &mut Secret) {
    let link = *how == Secret::Link;
    let mut at = link as usize;
    ui.row().children(|ui| {
        if segments(ui, l, &[tr!("直接輸入"), tr!("憑證庫連結")], &mut at) {
            *how = match at {
                1 => Secret::Link,
                _ => {
                    x.value.clear();
                    if x.kept { Secret::Keep } else { Secret::Typed(String::new()) }
                }
            };
        }
    });
    let mut next = None;
    match how {
        Secret::Link => drop(ui.text_input(&mut x.value).aria_label(name).placeholder(tr!("op://… 或 Bitwarden 連結")).w_fill()),
        Secret::Typed(s) => drop(ui.text_input(s).aria_label(name).password().placeholder(tr!("輸入密碼")).w_fill()),
        Secret::Keep => ui.row().w_fill().gap(8).items_center().children(|ui| {
            ui.text("••••••••").mono().text_size(13);
            ui.text(tr!("在系統鑰匙圈")).text_size(12).text_color(l.dim);
            if ui.button(tr!("變更")).ghost().small().clicked() {
                next = Some(Secret::Typed(String::new()));
            }
            if ui.button(tr!("清除")).ghost().small().clicked() {
                next = Some(Secret::Clear);
            }
        }),
        Secret::Clear => ui.row().w_fill().gap(8).items_center().children(|ui| {
            ui.text(tr!("儲存後會從鑰匙圈清除")).text_size(12.5).text_color(l.dim);
            if ui.button(tr!("取消清除")).ghost().small().clicked() {
                next = Some(Secret::Keep);
            }
        }),
    }
    if let Some(n) = next {
        *how = n;
    }
    hint(ui, l, if link { tr!("不存密碼本身，只存憑證庫的連結；agent 拿不到。") } else { tr!("存在這台電腦的系統鑰匙圈，不寫進知識的檔案；agent 拿不到。") });
}

fn purge(ids: &[&str]) -> Act {
    Act::Sure { title: tr!("永久刪除 {} 項？", ids.len()), text: tr!("刪掉就不能復原。").into(), yes: tr!("永久刪除").into(), then: json!({ "t": "knowledge_purge", "ids": ids }) }
}

/// Items go to the trash at once; a recap goes for good, so it is asked first.
fn delete(k: &Knowledge, all: &[&Row<'_>]) -> Act {
    let ids: Vec<&str> = all.iter().map(|r| r.key).collect();
    let then = json!({ "t": "knowledge_delete", "ids": ids });
    let recaps = all.iter().filter(|r| r.kind == "recap").count();
    if recaps == 0 {
        return Act::Send(then);
    }
    let used: usize = all.iter().map(|r| uses(k, r.key, r.group)).sum();
    let used = if used > 0 { tr!("有 {used} 個聊天引用。") } else { String::new() };
    let rest = if recaps < ids.len() { tr!("其他項目會移到「已刪除」。") } else { "" };
    Act::Sure { title: tr!("刪除 {} 項？", ids.len()), text: tr!("{used}其中 {recaps} 份回顧會連原文一起永久刪除，不能復原。{rest}"), yes: tr!("刪除").into(), then }
}

fn mistake(kind: &str) -> bool {
    matches!(kind, "task_failed" | "task_back" | "doubt" | "lesson" | "thumbs_down")
}

fn happened(kind: &str) -> &str {
    match kind {
        "task_done" => tr!("完成"),
        "task_failed" => tr!("失敗"),
        "task_pass" => tr!("通過"),
        "task_back" => tr!("退回"),
        "doubt" => tr!("質疑"),
        "lesson" => tr!("出錯"),
        "thumbs_down" => tr!("倒讚"),
        k => k,
    }
}

fn kind_of(group: &str, category: &str) -> String {
    if group.is_empty() || category.is_empty() { group.into() } else { format!("{group} › {category}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(key: &'static str, group: &'static str) -> Row<'static> {
        Row { key, kind: "note", name: key.into(), group, tags: &[], version: 1, updated: 0, by: "", verified: 0, archived: false, pending: false, deleted: false, of: What::Item(EMPTY.get_or_init(Item::default)) }
    }

    #[test]
    fn groups_stand_under_those_they_are_in_and_fold_with_them() {
        let all = [row("a", "BBU/連線"), row("b", "BBU"), row("c", ""), row("d", "BBU x")];
        let say = |folded: &[&str]| {
            let folded = folded.iter().map(|s| s.to_string()).collect();
            lines(&all, &[0, 1, 2, 3], false, &folded).iter().map(|l| match l {
                Line::Group(g, d, n) => format!("{g}:{d}:{n}"),
                Line::Row(i, d) => format!("{}{d}", all[*i].key),
            }).collect::<Vec<_>>().join(" ")
        };
        assert_eq!(say(&[]), "BBU:0:2 b1 BBU/連線:1:1 a2 BBU x:0:1 d1 :0:1 c1");
        assert_eq!(say(&["BBU", ""]), "BBU:0:2 BBU x:0:1 d1 :0:1");
    }

    #[test]
    fn a_form_keeps_what_engines_share_and_takes_no_password_for_a_link() {
        let mut f = Form::of_kind("conn", " a / b ");
        assert_eq!(f.done().unwrap_err(), "請填名稱");
        f.item.name = "db".into();
        let at = |f: &mut Form, k: &str, v: &str| f.item.fields.iter_mut().find(|x| x.key == k).unwrap().value = v.into();
        at(&mut f, "host", "h:1");
        f.item.fields.push(Field { key: "x_1".into(), label: "own".into(), kind: "text".into(), value: "o".into(), kept: false });
        f.engine("Kafka");
        assert_eq!((f.item.field("engine"), f.item.field("host"), f.item.field("x_1")), ("Kafka", "h:1", "o"));
        assert!(f.item.fields.iter().any(|x| x.key == "schema") && !f.item.fields.iter().any(|x| x.key == "database"));
        f.secrets.insert("password".into(), Secret::Typed("hunter2".into()));
        let (item, secrets) = f.done().unwrap();
        assert_eq!((item.group.as_str(), secrets["password"].as_str()), ("a/b", "hunter2"));
        assert!(!serde_json::to_string(&item).unwrap().contains("hunter2"), "never in the item");
        f.secrets.insert("password".into(), Secret::Link);
        at(&mut f, "password", "hunter2");
        assert!(f.done().unwrap_err().contains("不能放密碼本身"));
        at(&mut f, "password", "op://a/b");
        assert_eq!(f.done().unwrap().0.field("password"), "op://a/b");
    }

    #[test]
    fn a_secret_kept_is_let_be_unless_changed_or_cleared() {
        let of = Item { id: "1".into(), kind: "conn".into(), name: "x".into(), fields: vec![Field { key: "password".into(), kind: "secret".into(), kept: true, ..Field::default() }], ..Item::default() };
        let mut f = Form::new(of);
        assert!(f.done().unwrap().1.is_empty());
        f.secrets.insert("password".into(), Secret::Typed(" ".into()));
        assert!(f.done().unwrap().1.is_empty(), "nothing typed");
        f.secrets.insert("password".into(), Secret::Clear);
        assert_eq!(f.done().unwrap().1["password"], "");
    }

    #[test]
    fn a_chat_sees_its_projects_groups_and_what_it_was_given() {
        let k: Knowledge = serde_json::from_value(json!({ "scopes": { "p": ["a", ""] }, "refs": { "c": [{ "id": "g:b", "v": 0 }, { "id": "z", "v": 1 }] } })).unwrap();
        let all = [row("1", "a/x"), row("2", ""), row("3", "b/y"), row("z", "q"), row("5", "q"), row("6", "ab")];
        let (auto, manual) = seen(&k, &all, "p", "c");
        let keys = |r: Vec<&Row>| r.iter().map(|r| r.key).collect::<Vec<_>>().join("");
        assert_eq!((keys(auto), keys(manual)), ("12".into(), "3z".into()));
        assert_eq!(uses(&k, "3", "b/y"), 1);
    }
}
