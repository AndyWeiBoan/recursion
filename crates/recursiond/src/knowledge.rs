//! Knowledge: one library of what the agents should know, across projects. Recaps (recaps.rs)
//! are one kind; the rest are items the human (or an agent, with the human's yes) writes: a data
//! source, a connection (a database, cache, queue or API), a note, or fields of their own.
//!
//! Organised by groups only, never by project: a group is a name (`BBU/連線`, `/` nests), made by
//! moving something into it and gone when nothing is left in it. A project's agents see the groups
//! its settings tick (by default the group named after the project, where its recaps go), and
//! whatever a chat references by hand (an item, a recap, or a whole group).
//!
//! Secrets are never kept here: a secret field holds a link into the human's vault (1Password,
//! Bitwarden), or the secret typed in goes to the system keyring (GNOME Keyring / KWallet,
//! macOS Keychain) and the item only says it is there. Agents are only ever told one exists.
//!
//! Agents may add, change and delete items too (`knowledge_write`, `knowledge_delete`): each
//! action either done at once or put to the human first (`rules.json`), and every change logged.
//! Deleted items wait in the trash, with who deleted them and why, until deleted for good.
//!
//! `~/.recursion/knowledge/`:
//! - `items.json`: every item but recaps (the trash among them).
//! - `history/<id>.jsonl`: each version an item had, oldest first, and who made it why.
//! - `log.jsonl`: every change, deletions for good included.
//! - `scopes.json`: project → the groups its agents see (absent: the project's own group).
//! - `refs.json`: chat → what it references by hand.
//! - `rules.json`: what agents may do without asking.

use crate::recaps::{self, Recap};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Mutex;

/// The most hits `knowledge_search` returns.
const SEARCH_MAX: usize = 30;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Field {
    pub key: String,
    #[serde(default)]
    pub label: String,
    /// text, multiline, url, code, select, date, secret.
    #[serde(default, rename = "type")]
    pub ty: String,
    #[serde(default)]
    pub value: String,
    /// A secret typed in, kept in the system keyring (`value` stays empty).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub kept: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Item {
    #[serde(default)]
    pub id: String,
    /// source, conn, note, custom.
    pub kind: String,
    pub name: String,
    /// "" is no group.
    #[serde(default)]
    pub group: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub fields: Vec<Field>,
    /// A note's Markdown; the usage (an example query, how to connect) for the others.
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub created: u64,
    #[serde(default)]
    pub updated: u64,
    /// Who last changed it: "" is the human, else an agent's alias.
    #[serde(default)]
    pub by: String,
    /// When it was last checked to still be right (ms; 0: never).
    #[serde(default)]
    pub verified: u64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub archived: bool,
    /// In the trash since (ms; 0: not), by whom ("" the human) and why.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub deleted: u64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub deleted_by: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub deleted_why: String,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

impl Item {
    /// What an agent may read of it: secret fields only say they exist.
    pub fn for_agent(&self) -> String {
        let mut out = format!("# {}\nid: {} · kind: {} · version {}", self.name, self.id, self.kind, self.version);
        if !self.group.is_empty() {
            out.push_str(&format!(" · group: {}", self.group));
        }
        if !self.tags.is_empty() {
            out.push_str(&format!(" · tags: {}", self.tags.join(", ")));
        }
        if self.archived {
            out.push_str(" · archived");
        }
        out.push('\n');
        for f in self.fields.iter().filter(|f| !f.value.trim().is_empty() || f.kept) {
            let label = if f.label.is_empty() { &f.key } else { &f.label };
            if f.ty == "secret" {
                let at = if f.kept { "the human's keyring" } else { "the human's vault" };
                out.push_str(&format!("- {label}: (secret, kept in {at}; not available to agents)\n"));
            } else if f.value.contains('\n') || f.ty == "code" || f.ty == "multiline" {
                out.push_str(&format!("- {label}:\n```\n{}\n```\n", f.value.trim_end()));
            } else {
                out.push_str(&format!("- {label}: {}\n", f.value));
            }
        }
        if !self.body.trim().is_empty() {
            out.push('\n');
            out.push_str(self.body.trim_end());
            out.push('\n');
        }
        out
    }

    fn words(&self) -> String {
        let mut s = format!("{} {} {} {}", self.name, self.group, self.tags.join(" "), self.body);
        for f in self.fields.iter().filter(|f| f.ty != "secret") {
            s.push(' ');
            s.push_str(&f.value);
        }
        s.to_lowercase()
    }
}

/// One saved version of an item.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Version {
    pub item: Item,
    /// The fields (and name, group, tags, body) changed from the version before.
    #[serde(default)]
    pub changed: Vec<String>,
    #[serde(default)]
    pub meta: Meta,
}

/// Who made a change, where and why.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Meta {
    /// "" is the human, else an agent's alias.
    #[serde(default)]
    pub by: String,
    /// The chat it was made from (an agent's).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub chat: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reason: String,
    /// An agent's change the human said yes to.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub approved: bool,
}

impl Meta {
    pub fn human() -> Self {
        Meta::default()
    }
}

/// One line of `log.jsonl`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LogLine {
    pub at: u64,
    /// create, update, delete (to the trash), restore, purge (for good).
    pub action: String,
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub version: u32,
    #[serde(flatten)]
    pub meta: Meta,
}

fn log(action: &str, it: &Item, meta: &Meta) {
    let line = LogLine { at: crate::workspace::now_ms(), action: action.into(), id: it.id.clone(), name: it.name.clone(), version: it.version, meta: meta.clone() };
    let _ = std::fs::create_dir_all(dir());
    if let (Ok(mut f), Ok(text)) = (std::fs::OpenOptions::new().create(true).append(true).open(dir().join("log.jsonl")), serde_json::to_string(&line)) {
        use std::io::Write;
        let _ = writeln!(f, "{text}");
    }
}

/// The latest `n` changes, newest first.
pub fn log_lines(n: usize) -> Vec<LogLine> {
    let all: Vec<LogLine> = std::fs::read_to_string(dir().join("log.jsonl")).map(|s| s.lines().filter_map(|l| serde_json::from_str(l).ok()).collect()).unwrap_or_default();
    all.into_iter().rev().take(n).collect()
}

/// What a chat references by hand: an item (`<id>`), a recap (`r:<project>:<id>`) or a group
/// (`g:<group>`, with what is put in it later), and the version it saw.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Ref {
    pub id: String,
    #[serde(default)]
    pub v: u32,
}

fn dir() -> PathBuf {
    if cfg!(test) {
        return std::env::temp_dir().join(format!("recursiond-test-knowledge-{}", std::process::id()));
    }
    crate::home().join("knowledge")
}

/// One writer at a time: reads and writes of the files below go through it.
fn lock() -> std::sync::MutexGuard<'static, ()> {
    static L: Mutex<()> = Mutex::new(());
    L.lock().unwrap_or_else(|e| e.into_inner())
}

fn read<T: for<'de> Deserialize<'de> + Default>(name: &str) -> T {
    std::fs::read_to_string(dir().join(name)).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

fn write<T: Serialize>(name: &str, v: &T) -> Result<(), String> {
    std::fs::create_dir_all(dir()).map_err(|e| e.to_string())?;
    let path = dir().join(name);
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(v).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())
}

pub fn items() -> Vec<Item> {
    let _l = lock();
    read("items.json")
}

/// What `new` changes from `old`: field keys, and name, group, body, tags, kind.
pub fn diff(old: &Item, new: &Item) -> Vec<String> {
    changed(Some(old), new)
}

fn changed(old: Option<&Item>, new: &Item) -> Vec<String> {
    let Some(old) = old else { return vec![] };
    let mut out = vec![];
    for (k, a, b) in [("name", &old.name, &new.name), ("group", &old.group, &new.group), ("body", &old.body, &new.body)] {
        if a != b {
            out.push(k.to_string());
        }
    }
    if old.tags != new.tags {
        out.push("tags".into());
    }
    if old.kind != new.kind {
        out.push("kind".into());
    }
    // A field changed: its value, or what it is (a text field made a secret must not read as unchanged).
    let val = |fs: &[Field], k: &str| fs.iter().find(|f| f.key == k).map(|f| (f.value.clone(), f.ty.clone(), f.label.clone(), f.kept));
    let mut keys: Vec<&str> = old.fields.iter().chain(&new.fields).map(|f| f.key.as_str()).collect();
    keys.dedup();
    for k in keys {
        if val(&old.fields, k) != val(&new.fields, k) && !out.iter().any(|x| x == k) {
            out.push(k.to_string());
        }
    }
    out
}

/// Whether an item may be saved as it is: a name, a kind, and secrets only as vault links (or
/// kept in the keyring). The error says what to fix.
pub fn check(item: &Item) -> Result<(), String> {
    if item.name.trim().is_empty() {
        return Err(crate::tr!("knowledge.err.noName"));
    }
    if !matches!(item.kind.as_str(), "source" | "conn" | "note" | "custom") {
        return Err(format!("unknown kind: {}", item.kind));
    }
    if !item.id.is_empty() && !item.id.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(format!("bad id: {}", item.id));
    }
    // Never the secret itself in the file: it would be kept in the clear, in every version.
    for f in item.fields.iter().filter(|f| f.ty == "secret" && !f.kept) {
        let v = f.value.trim();
        if !v.is_empty() && !vault_link(v) {
            return Err(crate::tr!("knowledge.err.secret", field = if f.label.is_empty() { f.key.clone() } else { f.label.clone() }));
        }
    }
    Ok(())
}

/// Save an item (new without an id): a new version, kept in its history with who made it and
/// why. `secrets`: secret fields typed in (field key → the secret; "" clears it), for the keyring.
pub fn save(mut item: Item, meta: &Meta, secrets: &BTreeMap<String, String>) -> Result<Item, String> {
    for f in item.fields.iter_mut().filter(|f| f.ty == "secret") {
        f.value = f.value.trim().to_string();
        // Typed in: the keyring holds it, the file nothing. Cleared (""): a link may take its place.
        if secrets.get(&f.key).is_some_and(|v| !v.is_empty()) {
            f.value.clear();
        }
    }
    for f in item.fields.iter_mut().filter(|f| f.ty != "secret") {
        f.kept = false;
    }
    check(&item)?;
    item.name = item.name.trim().to_string();
    item.group = clean_group(&item.group);
    item.tags = item.tags.iter().map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect();
    let _l = lock();
    let mut all: Vec<Item> = read("items.json");
    let now = crate::workspace::now_ms();
    let old = all.iter().position(|x| !item.id.is_empty() && x.id == item.id);
    let before = old.map(|i| all[i].clone());
    let typed: Vec<&String> = secrets.keys().filter(|k| item.fields.iter().any(|f| &f.key == *k && f.ty == "secret")).collect();
    if let Some(b) = &before {
        if typed.is_empty() && changed(Some(b), &item).is_empty() && b.archived == item.archived && b.verified == item.verified {
            return Ok(b.clone());
        }
        // Not in the trash by an edit: that is restore's.
        item.deleted = b.deleted;
        item.deleted_by = b.deleted_by.clone();
        item.deleted_why = b.deleted_why.clone();
    }
    if item.id.is_empty() {
        item.id = format!("k{}", crate::model::new_id());
    }
    // Typed secrets into the keyring, before anything says they are there.
    for k in &typed {
        let v = &secrets[*k];
        if v.is_empty() {
            secret_del(&item.id, k);
        } else {
            secret_set(&item.id, k, v)?;
        }
        if let Some(f) = item.fields.iter_mut().find(|f| &f.key == *k) {
            f.kept = !v.is_empty();
        }
    }
    item.version = before.as_ref().map(|b| b.version).unwrap_or(0) + 1;
    item.created = before.as_ref().map(|b| b.created).unwrap_or(now);
    item.updated = now;
    item.by = meta.by.clone();
    let mut what = changed(before.as_ref(), &item);
    for k in typed {
        if !what.contains(k) {
            what.push(k.clone());
        }
    }
    let v = Version { changed: what, item: item.clone(), meta: meta.clone() };
    match old {
        Some(i) => all[i] = item.clone(),
        None => all.push(item.clone()),
    }
    write("items.json", &all)?;
    let hist = dir().join("history");
    std::fs::create_dir_all(&hist).map_err(|e| e.to_string())?;
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(hist.join(format!("{}.jsonl", item.id))).map_err(|e| e.to_string())?;
    writeln!(f, "{}", serde_json::to_string(&v).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    log(if before.is_some() { "update" } else { "create" }, &item, meta);
    Ok(item)
}

/// New items (no secrets) in one go: the list written once, not once each (a repo's collection
/// can be a hundred documents and more).
pub fn create_many(items: Vec<Item>, meta: &Meta) -> Result<Vec<String>, String> {
    let _l = lock();
    let mut all: Vec<Item> = read("items.json");
    let now = crate::workspace::now_ms();
    let hist = dir().join("history");
    std::fs::create_dir_all(&hist).map_err(|e| e.to_string())?;
    let mut made = vec![];
    for mut item in items {
        check(&item)?;
        item.name = item.name.trim().to_string();
        item.group = clean_group(&item.group);
        item.id = format!("k{}", crate::model::new_id());
        (item.version, item.created, item.updated, item.by) = (1, now, now, meta.by.clone());
        let v = Version { changed: changed(None, &item), item: item.clone(), meta: meta.clone() };
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(hist.join(format!("{}.jsonl", item.id))).map_err(|e| e.to_string())?;
        writeln!(f, "{}", serde_json::to_string(&v).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        log("create", &item, meta);
        made.push(item.id.clone());
        all.push(item);
    }
    write("items.json", &all)?;
    Ok(made)
}

// The system keyring, one entry per secret field: service "recursion-knowledge", user
// "<item id>/<field key>". Tests keep theirs in memory, never in the human's keyring.
const KEYRING: &str = "recursion-knowledge";

/// The keyring's Linux backend blocks on an async runtime of its own, which can't start inside
/// the daemon's: each call runs on a thread of its own.
#[cfg(not(test))]
fn off_runtime<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::spawn(f).join().expect("keyring thread")
}

#[cfg(test)]
fn test_keyring() -> std::sync::MutexGuard<'static, HashMap<String, String>> {
    static K: std::sync::OnceLock<Mutex<HashMap<String, String>>> = std::sync::OnceLock::new();
    K.get_or_init(Default::default).lock().unwrap()
}

pub fn secret_set(id: &str, key: &str, value: &str) -> Result<(), String> {
    let user = format!("{id}/{key}");
    #[cfg(test)]
    {
        let _ = KEYRING;
        test_keyring().insert(user, value.to_string());
        Ok(())
    }
    #[cfg(not(test))]
    {
        let value = value.to_string();
        off_runtime(move || keyring::Entry::new(KEYRING, &user).and_then(|e| e.set_password(&value))).map_err(|e| crate::tr!("knowledge.err.keyring", error = e.to_string()))
    }
}

pub fn secret_get(id: &str, key: &str) -> Option<String> {
    let user = format!("{id}/{key}");
    #[cfg(test)]
    {
        test_keyring().get(&user).cloned()
    }
    #[cfg(not(test))]
    {
        off_runtime(move || keyring::Entry::new(KEYRING, &user).and_then(|e| e.get_password()).ok())
    }
}

pub fn secret_del(id: &str, key: &str) {
    let user = format!("{id}/{key}");
    #[cfg(test)]
    {
        test_keyring().remove(&user);
    }
    #[cfg(not(test))]
    {
        off_runtime(move || {
            let _ = keyring::Entry::new(KEYRING, &user).and_then(|e| e.delete_credential());
        });
    }
}

/// A link into a vault (`op://…`, `bitwarden://…`, an https page of it): `scheme://` and no spaces.
pub fn vault_link(v: &str) -> bool {
    match v.split_once("://") {
        Some((scheme, rest)) => !scheme.is_empty() && scheme.chars().all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c)) && !rest.is_empty() && !rest.contains(char::is_whitespace),
        None => false,
    }
}

/// A project renamed: its group (where its recaps go) takes the new name, with what is in it,
/// the groups inside it, the projects that tick it and the chats that reference it. Recaps that
/// never moved follow their project's name by themselves.
pub fn rename_group(old: &str, new: &str) -> Result<(), String> {
    let (old, new) = (clean_group(old), clean_group(new));
    if old.is_empty() || new.is_empty() || old == new {
        return Ok(());
    }
    let to = |g: &str| if within(g, &old) { Some(format!("{new}{}", &g[old.len()..])) } else { None };
    let _l = lock();
    let mut all: Vec<Item> = read("items.json");
    if all.iter().any(|it| within(&it.group, &old)) {
        for it in all.iter_mut() {
            if let Some(g) = to(&it.group) {
                it.group = g;
            }
        }
        write("items.json", &all)?;
    }
    let mut scopes: BTreeMap<String, Vec<String>> = read("scopes.json");
    for gs in scopes.values_mut() {
        for g in gs.iter_mut() {
            if let Some(n) = to(g) {
                *g = n;
            }
        }
    }
    write("scopes.json", &scopes)?;
    let mut refs: BTreeMap<String, Vec<Ref>> = read("refs.json");
    for list in refs.values_mut() {
        for r in list.iter_mut() {
            if let Some(n) = r.id.strip_prefix("g:").and_then(|g| to(g)) {
                r.id = format!("g:{n}");
            }
        }
    }
    write("refs.json", &refs)?;
    drop(_l);
    for p in recap_projects() {
        for r in recaps::index(&p) {
            if let Some(n) = r.group.as_deref().and_then(|g| to(g)) {
                recaps::update(&p, r.id, |x| x.group = Some(n.clone()))?;
            }
        }
    }
    Ok(())
}

/// An item's versions, oldest first.
pub fn history(id: &str) -> Vec<Version> {
    if !id.chars().all(|c| c.is_ascii_alphanumeric()) {
        return vec![];
    }
    std::fs::read_to_string(dir().join("history").join(format!("{id}.jsonl")))
        .map(|s| s.lines().filter_map(|l| serde_json::from_str(l).ok()).collect())
        .unwrap_or_default()
}

/// Change some items in place (moved, archived, verified): not a new version of what they say.
fn touch(ids: &[String], f: impl Fn(&mut Item)) -> Result<(), String> {
    let _l = lock();
    let mut all: Vec<Item> = read("items.json");
    for it in all.iter_mut().filter(|x| ids.contains(&x.id)) {
        f(it);
    }
    write("items.json", &all)
}

/// Into the trash (still there to restore, with who deleted it and why), not gone.
pub fn trash(ids: &[String], meta: &Meta) -> Result<(), String> {
    let now = crate::workspace::now_ms();
    let _l = lock();
    let mut all: Vec<Item> = read("items.json");
    for it in all.iter_mut().filter(|x| ids.contains(&x.id) && x.deleted == 0) {
        it.deleted = now;
        it.deleted_by = meta.by.clone();
        it.deleted_why = meta.reason.clone();
        log("delete", it, meta);
    }
    write("items.json", &all)
}

/// Out of the trash, as it was.
pub fn restore(ids: &[String], meta: &Meta) -> Result<(), String> {
    let _l = lock();
    let mut all: Vec<Item> = read("items.json");
    for it in all.iter_mut().filter(|x| ids.contains(&x.id) && x.deleted != 0) {
        it.deleted = 0;
        it.deleted_by.clear();
        it.deleted_why.clear();
        log("restore", it, meta);
    }
    write("items.json", &all)
}

/// Deleted for good: the item, its history, its secrets in the keyring, references to it. The
/// log keeps a line of it.
pub fn remove(ids: &[String], meta: &Meta) -> Result<(), String> {
    let _l = lock();
    let mut all: Vec<Item> = read("items.json");
    for it in all.iter().filter(|x| ids.contains(&x.id)) {
        for f in it.fields.iter().filter(|f| f.kept) {
            secret_del(&it.id, &f.key);
        }
        log("purge", it, meta);
    }
    all.retain(|x| !ids.contains(&x.id));
    write("items.json", &all)?;
    for id in ids.iter().filter(|id| id.chars().all(|c| c.is_ascii_alphanumeric())) {
        let _ = std::fs::remove_file(dir().join("history").join(format!("{id}.jsonl")));
    }
    let mut refs: BTreeMap<String, Vec<Ref>> = read("refs.json");
    for r in refs.values_mut() {
        r.retain(|x| !ids.contains(&x.id));
    }
    write("refs.json", &refs)
}

/// Days an item waits in the trash before it goes for good.
pub const TRASH_DAYS: u64 = 30;

/// What has waited in the trash long enough goes for good.
pub fn empty_old_trash() {
    let cut = crate::workspace::now_ms().saturating_sub(TRASH_DAYS * 24 * 3600 * 1000);
    let old: Vec<String> = items().into_iter().filter(|x| x.deleted != 0 && x.deleted < cut).map(|x| x.id).collect();
    if !old.is_empty() {
        let _ = remove(&old, &Meta { reason: format!("in the trash over {TRASH_DAYS} days"), ..Meta::human() });
    }
}

/// What agents may do without asking: "auto", or "ask" (the human says yes or no in the chat).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Rules {
    #[serde(default = "auto")]
    pub create: String,
    #[serde(default = "ask")]
    pub update: String,
    #[serde(default = "ask")]
    pub delete: String,
}

fn auto() -> String {
    "auto".into()
}
fn ask() -> String {
    "ask".into()
}

impl Default for Rules {
    fn default() -> Self {
        Rules { create: auto(), update: ask(), delete: ask() }
    }
}

impl Rules {
    pub fn asks(&self, action: &str) -> bool {
        match action {
            "create" => self.create != "auto",
            "update" => self.update != "auto",
            _ => self.delete != "auto",
        }
    }
}

pub fn rules() -> Rules {
    let _l = lock();
    std::fs::read_to_string(dir().join("rules.json")).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

pub fn set_rules(r: &Rules) -> Result<(), String> {
    let ok = |m: &str| m == "auto" || m == "ask";
    if !(ok(&r.create) && ok(&r.update) && ok(&r.delete)) {
        return Err("rules: each is \"auto\" or \"ask\"".into());
    }
    let _l = lock();
    write("rules.json", r)
}

/// An agent's change, as the chat shows it: put to the human (`pending`, then `approved` or
/// `rejected`), or done at once (`done`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Change {
    /// create, update, delete.
    pub action: String,
    /// The agent's alias.
    #[serde(default)]
    pub by: String,
    /// The item ("" for one not made yet).
    #[serde(default)]
    pub item: String,
    pub name: String,
    #[serde(default)]
    pub reason: String,
    pub state: String,
    /// What it would be (create, update): applied when the human says yes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposed: Option<Item>,
    /// The version it was proposed against (update, delete), and the one it made.
    #[serde(default)]
    pub from_v: u32,
    #[serde(default)]
    pub to_v: u32,
    /// What it changes (update): field keys, name, group, tags, body.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changed: Vec<String>,
    /// A line telling the agents how it ended (the card itself is the one above it).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub outcome: bool,
}

impl Change {
    /// How an agent is told of it.
    pub fn for_agent(&self) -> String {
        let who = self.by.as_str();
        let what = match self.action.as_str() {
            "create" => "adding",
            "update" => "changing",
            _ => "deleting",
        };
        match self.state.as_str() {
            "pending" => format!("[@{who} proposed {what} knowledge \"{}\" — waiting for the human to approve or reject]", self.name),
            "approved" => format!("[the human approved @{who}'s proposal {what} knowledge \"{}\"{}]", self.name, if self.item.is_empty() { String::new() } else { format!(" (id {}, v{})", self.item, self.to_v) }),
            "rejected" => format!("[the human rejected @{who}'s proposal {what} knowledge \"{}\"]", self.name),
            _ => format!("[@{who} {} knowledge \"{}\"{}]", match self.action.as_str() { "create" => "added", "update" => "changed", _ => "deleted" }, self.name, if self.item.is_empty() { String::new() } else { format!(" (id {})", self.item) }),
        }
    }
}

/// `knowledge_write`: an item as an agent asks it to be — `base` (the item changed, if any) with
/// what `args` says over it. Secret fields take vault links only: a secret itself is the human's
/// to type in Knowledge.
pub fn from_agent(base: Option<&Item>, args: &serde_json::Value) -> Result<Item, String> {
    let mut it = base.cloned().unwrap_or_default();
    let s = |k: &str| args[k].as_str().map(str::to_string);
    if base.is_none() {
        it.kind = s("kind").unwrap_or_default();
    }
    if let Some(v) = s("name") {
        it.name = v;
    }
    if let Some(v) = s("group") {
        it.group = v;
    }
    if let Some(v) = s("body") {
        it.body = v;
    }
    if let Some(tags) = args["tags"].as_array() {
        it.tags = tags.iter().filter_map(|t| t.as_str().map(str::to_string)).collect();
    }
    for f in args["fields"].as_array().into_iter().flatten() {
        let key = f["key"].as_str().unwrap_or("").trim().to_string();
        if key.is_empty() {
            continue;
        }
        let value = f["value"].as_str().unwrap_or("").to_string();
        let ty = f["type"].as_str().map(str::to_string);
        let label = f["label"].as_str().map(str::to_string);
        match it.fields.iter_mut().find(|x| x.key == key) {
            Some(x) => {
                if let Some(t) = ty {
                    x.ty = t;
                }
                if let Some(l) = label {
                    x.label = l;
                }
                // A secret kept in the keyring stays there unless the agent gives a link instead.
                if x.kept && value.is_empty() {
                    continue;
                }
                x.kept = false;
                x.value = value;
            }
            None => it.fields.push(Field { label: label.unwrap_or_else(|| key.clone()), key, ty: ty.unwrap_or_else(|| "text".into()), value, kept: false }),
        }
    }
    if it.fields.iter().any(|f| f.ty == "secret" && !f.kept && !f.value.trim().is_empty() && !vault_link(f.value.trim())) {
        return Err("A secret field takes a link into the human's vault (op://…, bitwarden://…), never the secret itself. Leave it empty and ask the human to type the secret in Knowledge.".into());
    }
    check(&it)?;
    Ok(it)
}

/// `a / b/ c ` → `a/b/c`.
pub fn clean_group(g: &str) -> String {
    g.split('/').map(str::trim).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("/")
}

/// Whether `group` is `scope` or inside it.
pub fn within(group: &str, scope: &str) -> bool {
    group == scope || group.strip_prefix(scope).is_some_and(|r| r.starts_with('/'))
}

/// A recap's id in Knowledge.
pub fn recap_id(project: &str, id: u64) -> String {
    format!("r:{project}:{id}")
}

pub fn parse_recap_id(id: &str) -> Option<(String, u64)> {
    let rest = id.strip_prefix("r:")?;
    let (p, n) = rest.rsplit_once(':')?;
    Some((p.to_string(), n.parse().ok()?))
}

/// A recap's group: the one it was moved to, else its project's.
pub fn recap_group(r: &Recap, project_name: &str) -> String {
    r.group.clone().unwrap_or_else(|| clean_group(project_name))
}

/// What a reference to Knowledge is called now (an item, a recap, a group); None once it is gone.
pub fn title_of(id: &str) -> Option<String> {
    if let Some(g) = id.strip_prefix("g:") {
        return Some(g.to_string());
    }
    if let Some((project, n)) = parse_recap_id(id) {
        let r = recaps::index(&project).into_iter().find(|r| r.id == n)?;
        return Some(if r.draft.title.is_empty() { format!("#{}–#{}", r.from, r.to) } else { r.draft.title });
    }
    items().into_iter().find(|x| x.id == id && x.deleted == 0).map(|x| x.name)
}

/// Every project that has recaps (their ids).
pub fn recap_projects() -> Vec<String> {
    let base = recaps::dir("x");
    let base = base.parent().map(|p| p.to_path_buf()).unwrap_or_default();
    let mut out: Vec<String> = std::fs::read_dir(base).map(|d| d.flatten().filter(|e| e.path().join("index.jsonl").is_file()).map(|e| e.file_name().to_string_lossy().to_string()).collect()).unwrap_or_default();
    out.sort();
    out
}

/// Move some items and recaps into `group` ("" is none).
pub fn move_to(ids: &[String], group: &str) -> Result<(), String> {
    let g = clean_group(group);
    touch(ids, |it| it.group = g.clone())?;
    for (project, id) in ids.iter().filter_map(|i| parse_recap_id(i)) {
        recaps::update(&project, id, |r| r.group = Some(g.clone()))?;
    }
    Ok(())
}

/// Archive (or bring back) some items and recaps. A recap archived is the one taken off its chat's list.
pub fn archive(ids: &[String], archived: bool) -> Result<(), String> {
    touch(ids, |it| it.archived = archived)?;
    for (project, id) in ids.iter().filter_map(|i| parse_recap_id(i)) {
        recaps::update(&project, id, |r| r.hidden = archived)?;
    }
    Ok(())
}

pub fn verify(id: &str) -> Result<(), String> {
    let now = crate::workspace::now_ms();
    touch(&[id.to_string()], |it| it.verified = now)
}

pub fn scopes() -> BTreeMap<String, Vec<String>> {
    let _l = lock();
    read("scopes.json")
}

/// The groups a project's agents see: what its settings tick, else its own group.
pub fn scope(project: &str, name: &str) -> Vec<String> {
    scopes().get(project).cloned().unwrap_or_else(|| vec![clean_group(name)])
}

pub fn set_scope(project: &str, groups: Vec<String>) -> Result<(), String> {
    let _l = lock();
    let mut all: BTreeMap<String, Vec<String>> = read("scopes.json");
    all.insert(project.to_string(), groups.iter().map(|g| clean_group(g)).collect());
    write("scopes.json", &all)
}

pub fn all_refs() -> BTreeMap<String, Vec<Ref>> {
    let _l = lock();
    read("refs.json")
}

pub fn refs(chat: &str) -> Vec<Ref> {
    all_refs().remove(chat).unwrap_or_default()
}

/// Reference more in a chat, or stop referencing some.
pub fn set_refs(chat: &str, add: Vec<Ref>, remove: &[String]) -> Result<Vec<Ref>, String> {
    let _l = lock();
    let mut all: BTreeMap<String, Vec<Ref>> = read("refs.json");
    let list = all.entry(chat.to_string()).or_default();
    list.retain(|r| !remove.contains(&r.id));
    for a in add {
        match list.iter_mut().find(|r| r.id == a.id) {
            Some(r) => r.v = a.v,
            None => list.push(a),
        }
    }
    let out = list.clone();
    if out.is_empty() {
        all.remove(chat);
    }
    write("refs.json", &all)?;
    Ok(out)
}

/// Everything in Knowledge as one list entry, for the agents' tools.
pub struct Entry {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub group: String,
    pub archived: bool,
    pub words: String,
    pub updated: u64,
    pub recap: Option<(String, Recap)>,
    pub item: Option<Item>,
    /// A lesson or an event: what knowledge_read gives, and its first line in a search.
    pub text: Option<String>,
}

/// Every item and recap; `names` gives each project's name (its recaps' group).
pub fn entries(names: &HashMap<String, String>) -> Vec<Entry> {
    let mut out: Vec<Entry> = items()
        .into_iter()
        .filter(|it| it.deleted == 0)
        .map(|it| Entry { id: it.id.clone(), kind: it.kind.clone(), name: it.name.clone(), group: it.group.clone(), archived: it.archived, words: it.words(), updated: it.updated, recap: None, item: Some(it), text: None })
        .collect();
    for p in recap_projects() {
        let pname = names.get(&p).cloned().unwrap_or_default();
        for r in recaps::index(&p) {
            let name = if r.draft.title.is_empty() { format!("#{}–#{}", r.from, r.to) } else { r.draft.title.clone() };
            let words = [r.draft.title.clone(), r.draft.summary.clone(), r.opening.clone(), r.closing.clone()]
                .into_iter()
                .chain(r.draft.chapters.iter().flat_map(|c| [c.title.clone(), c.desc.clone()].into_iter().chain(c.marks.iter().map(|m| m.text.clone()))))
                .chain(r.draft.glossary.iter().flat_map(|t| std::iter::once(t.name.clone()).chain(t.aliases.iter().cloned())))
                .collect::<Vec<_>>()
                .join(" ")
                .to_lowercase();
            out.push(Entry { id: recap_id(&p, r.id), kind: "recap".into(), name, group: recap_group(&r, &pname), archived: r.hidden, words, updated: r.created, recap: Some((p.clone(), r)), item: None, text: None });
        }
    }
    out
}

/// Whether a chat whose project ticks `scope` sees `group` without referencing it.
pub fn in_scope(group: &str, scope: &[String]) -> bool {
    scope.iter().any(|s| if s.is_empty() { group.is_empty() } else { within(group, s) })
}

/// An item an agent of `chat` made where the chat doesn't look (a group its project doesn't
/// tick): the chat references it, or the agent could never read, change or delete what it made.
pub fn keep_in_view(chat: &str, scope: &[String], item: &Item) -> Result<(), String> {
    if in_scope(&item.group, scope) {
        return Ok(());
    }
    set_refs(chat, vec![Ref { id: item.id.clone(), v: item.version }], &[]).map(|_| ())
}

/// What a chat's agents may see: the groups its project ticks (archived left out), and what the
/// chat references by hand (archived or not).
pub fn visible(entries: Vec<Entry>, scope: &[String], refs: &[Ref]) -> Vec<Entry> {
    entries
        .into_iter()
        .filter(|e| {
            let by_ref = refs.iter().any(|r| r.id == e.id || r.id.strip_prefix("g:").is_some_and(|g| within(&e.group, g)));
            let by_scope = !e.archived && in_scope(&e.group, scope);
            by_ref || by_scope
        })
        .collect()
}

/// The glossary of the recaps among `found`: their terms with their other names.
pub fn terms_of(found: &[Entry]) -> Vec<crate::recaps::Term> {
    found.iter().filter_map(|e| e.recap.as_ref()).flat_map(|(_, r)| r.draft.glossary.iter().cloned()).collect()
}

/// `knowledge_search`: what matches any keyword of `query`, the best first (memory.rs: more of
/// them, in the name, the whole query as written); each keyword also under the other names the
/// glossary gives it. Without a query, the newest.
pub fn search(found: Vec<Entry>, query: &str, kind: Option<&str>, more_terms: &[crate::recaps::Term]) -> String {
    let mut terms = terms_of(&found);
    terms.extend(more_terms.iter().cloned());
    let found: Vec<Entry> = found.into_iter().filter(|e| kind.is_none_or(|k| e.kind == k)).collect();
    let hits: Vec<Entry> = if query.trim().is_empty() {
        let mut all = found;
        all.sort_by(|a, b| b.updated.cmp(&a.updated));
        all
    } else {
        let docs: Vec<(String, String, u64)> = found.iter().map(|e| (e.name.clone(), e.words.clone(), e.updated)).collect();
        let order = crate::memory::rank(query, &terms, &docs);
        let mut slots: Vec<Option<Entry>> = found.into_iter().map(Some).collect();
        order.into_iter().filter_map(|i| slots[i].take()).collect()
    };
    if hits.is_empty() {
        return "Nothing in this chat's knowledge matches. Try other keywords: the other language, other words for it, a shorter part.".into();
    }
    let more = hits.len().saturating_sub(SEARCH_MAX);
    let mut out: String = hits
        .iter()
        .take(SEARCH_MAX)
        .map(|e| {
            let what = match (&e.recap, &e.item) {
                _ if e.text.is_some() => e.text.clone().unwrap_or_default().lines().find(|l| !l.trim().is_empty() && !l.starts_with('#')).unwrap_or("").to_string(),
                (Some((_, r)), _) => r.draft.summary.clone(),
                (_, Some(it)) => it.fields.iter().filter(|f| f.ty != "secret" && !f.value.is_empty()).take(2).map(|f| f.value.lines().next().unwrap_or("").to_string()).collect::<Vec<_>>().join(" · "),
                _ => String::new(),
            };
            let what: String = what.chars().take(120).collect();
            format!("{} · {} · {}{}{}{}", e.id, e.kind, e.name, if e.group.is_empty() { String::new() } else { format!(" · [{}]", e.group) }, if e.archived { " · archived" } else { "" }, if what.is_empty() { String::new() } else { format!(" — {what}") })
        })
        .collect::<Vec<_>>()
        .join("\n");
    if more > 0 {
        out.push_str(&format!("\n({more} more: narrow the query)"));
    }
    out.push_str("\nRead one whole with knowledge_read.");
    out
}

/// `knowledge_read` of a recap: its summary, chapters and glossary, and where its messages are.
pub fn recap_for_agent(project: &str, r: &Recap) -> String {
    let mut out = format!("# Recap {} — {}\nid: {} · messages #{}–#{} ({}) of chat {}\n", r.id, if r.draft.title.is_empty() { "(not summed up yet)" } else { &r.draft.title }, recap_id(project, r.id), r.from, r.to, r.count, r.chat);
    if !r.draft.summary.is_empty() {
        out.push_str(&format!("\n{}\n", r.draft.summary));
    }
    for (i, c) in r.draft.chapters.iter().enumerate() {
        out.push_str(&format!("\n{}. {} (#{}–#{})\n", i + 1, c.title, c.from, c.to));
        if !c.desc.is_empty() {
            out.push_str(&format!("   {}\n", c.desc));
        }
        for m in &c.marks {
            out.push_str(&format!("   - {}: {} (#{})\n", m.kind, m.text, m.at));
        }
    }
    if !r.draft.glossary.is_empty() {
        out.push_str("\nGlossary:\n");
        for t in &r.draft.glossary {
            out.push_str(&format!("- {}: {}\n", t.name, t.desc));
        }
    }
    out.push_str(&format!("\nIts messages, word for word: {}\n", recaps::dir(project).join(format!("{}.md", r.id)).display()));
    out
}

pub fn tools() -> serde_json::Value {
    serde_json::json!([
        {
            "name": "knowledge_search",
            "description": "Search the knowledge this chat can see: recaps of earlier chats (summaries, chapters, decisions, glossary), \
data sources, connections (databases, caches, queues, APIs), notes, the project's lessons (what went wrong before and what worked) and \
events (tasks done, failed, sent back; messages doubted), from the groups this project uses and what the human referenced in this chat. \
Give a few short keywords, any of which may match, in both languages and other ways of saying it (`推送 push 被擋 rejected`); what \
matches more of them comes first. Each is looked for as written, so short parts find more than whole phrases. Nothing found: try \
other words before concluding it isn't there. With no query, the newest. Returns one line each (id, kind, name, group); read one with \
knowledge_read. Look here before asking the human where data lives, how to connect to something, what was decided, or whether \
something was tried before.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Words to look for (any case)" },
                    "kind": { "type": "string", "enum": ["recap", "source", "conn", "note", "custom", "lesson", "event"], "description": "Only this kind" },
                    "why": { "type": "string", "description": "What you are looking for it for, in a few words: shown to the human on the call" }
                }
            }
        },
        {
            "name": "knowledge_write",
            "description": "Add an item to Knowledge (no `id`), or change one this chat can see (its `id`): a data source, a connection \
(database, cache, queue, API), a note, or fields of your own. Give only what you set or change: name, group (`a/b` nests; omit for \
none), tags, fields (each by `key`; a new one may say its `label` and `type`: text, multiline, url, code, select, date, secret), \
and body (a note's Markdown, or the usage: an example query, the command to connect). Always say why in `reason`. \
Secret fields take a link into the human's vault (op://…), never the secret: leave it out and ask the human to type it in Knowledge. \
Depending on the human's settings it is saved at once, or put to them first: the result says which.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": { "type": "string", "description": "The item to change; omit to add one" },
                    "kind": { "type": "string", "enum": ["source", "conn", "note", "custom"], "description": "For a new item" },
                    "name": { "type": "string" },
                    "group": { "type": "string" },
                    "tags": { "type": "array", "items": { "type": "string" } },
                    "fields": { "type": "array", "items": { "type": "object", "properties": { "key": { "type": "string" }, "label": { "type": "string" }, "type": { "type": "string" }, "value": { "type": "string" } }, "required": ["key", "value"] } },
                    "body": { "type": "string" },
                    "reason": { "type": "string", "description": "Why: shown to the human and kept in the item's history" }
                },
                "required": ["reason"]
            }
        },
        {
            "name": "knowledge_delete",
            "description": "Delete an item this chat can see (not a recap): it goes to the trash, where the human can bring it back. \
Depending on the human's settings it is done at once, or put to them first. Always say why.",
            "inputSchema": {
                "type": "object",
                "properties": { "id": { "type": "string" }, "reason": { "type": "string" } },
                "required": ["id", "reason"]
            }
        },
        {
            "name": "knowledge_read",
            "description": "Read one knowledge item whole, by the id knowledge_search gave. Secrets (passwords, keys) are never given: they stay in the human's vault.",
            "inputSchema": {
                "type": "object",
                "properties": { "id": { "type": "string" } },
                "required": ["id"]
            }
        }
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, group: &str, archived: bool) -> Entry {
        Entry { id: id.into(), kind: "note".into(), name: id.into(), group: group.into(), archived, words: id.into(), updated: 0, recap: None, item: None, text: None }
    }

    #[test]
    fn groups_nest_and_clean() {
        assert_eq!(clean_group(" BBU / 連線/ "), "BBU/連線");
        assert!(within("BBU/連線", "BBU"));
        assert!(within("BBU", "BBU"));
        assert!(!within("BBUX", "BBU"));
        assert_eq!(parse_recap_id(&recap_id("abc", 7)), Some(("abc".into(), 7)));
    }

    #[test]
    fn a_chat_sees_its_groups_and_its_references() {
        let all = vec![entry("a", "BBU/連線", false), entry("b", "other", false), entry("c", "BBU", true), entry("d", "", false), entry("e", "x/y", false)];
        let ids = |v: Vec<Entry>| v.into_iter().map(|e| e.id).collect::<Vec<_>>();
        assert_eq!(ids(visible(all, &["BBU".into()], &[])), ["a"], "archived left out of the project's groups");
        let all = vec![entry("a", "BBU/連線", false), entry("b", "other", false), entry("c", "BBU", true), entry("d", "", false), entry("e", "x/y", false)];
        let refs = [Ref { id: "c".into(), v: 1 }, Ref { id: "g:x".into(), v: 0 }];
        assert_eq!(ids(visible(all, &["".into()], &refs)), ["c", "d", "e"], "ungrouped ticked; a referenced group brings what is in it");
    }

    #[test]
    fn secrets_are_vault_links_and_a_changed_field_type_is_a_change() {
        assert!(vault_link("op://Infra/redis/password") && vault_link("bitwarden://item/1") && vault_link("https://vault.example/x"));
        assert!(!vault_link("hunter2") && !vault_link("pass word://x") && !vault_link("op://"));
        let f = |ty: &str, value: &str| Field { key: "password".into(), ty: ty.into(), value: value.into(), ..Default::default() };
        let plain = Item { kind: "conn".into(), name: "db".into(), fields: vec![f("secret", "hunter2")], ..Default::default() };
        let none = BTreeMap::new();
        assert!(save(plain, &Meta::human(), &none).is_err(), "a password itself is refused");
        let a = save(Item { kind: "conn".into(), name: "db".into(), fields: vec![f("text", "op://v/db")], ..Default::default() }, &Meta::human(), &none).unwrap();
        let mut b = a.clone();
        b.fields[0].ty = "secret".into();
        assert_eq!(save(b, &Meta::human(), &none).unwrap().version, 2, "made a secret: a new version");
        assert!(save(Item { id: "../x".into(), kind: "note".into(), name: "n".into(), ..Default::default() }, &Meta::human(), &none).is_err());
        remove(&[a.id], &Meta::human()).unwrap();
    }

    #[test]
    fn what_an_agent_makes_elsewhere_stays_in_its_chats_view() {
        let none = BTreeMap::new();
        let scope = vec!["gp-agentic".to_string()];
        let there = save(Item { kind: "note".into(), name: "qat db".into(), group: "qat/postgres".into(), ..Default::default() }, &Meta::human(), &none).unwrap();
        let here = save(Item { kind: "note".into(), name: "ours".into(), group: "gp-agentic/x".into(), ..Default::default() }, &Meta::human(), &none).unwrap();
        keep_in_view("chat-own", &scope, &there).unwrap();
        keep_in_view("chat-own", &scope, &here).unwrap();
        assert_eq!(refs("chat-own").iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), [there.id.as_str()], "only the one outside is referenced");
        let seen = visible(entries(&HashMap::new()), &scope, &refs("chat-own"));
        assert!(seen.iter().any(|e| e.id == there.id) && seen.iter().any(|e| e.id == here.id));
        assert!(!visible(entries(&HashMap::new()), &scope, &[]).iter().any(|e| e.id == there.id), "another chat of the project still doesn't see it");
        set_refs("chat-own", vec![], &[there.id.clone()]).unwrap();
        remove(&[there.id, here.id], &Meta::human()).unwrap();
    }

    #[test]
    fn a_project_renamed_takes_its_group_along() {
        let it = save(Item { kind: "note".into(), name: "n".into(), group: "oldproj/sub".into(), ..Default::default() }, &Meta::human(), &BTreeMap::new()).unwrap();
        set_scope("p1", vec!["oldproj".into(), "other".into()]).unwrap();
        set_refs("chat1", vec![Ref { id: "g:oldproj/sub".into(), v: 0 }], &[]).unwrap();
        rename_group("oldproj", "newproj").unwrap();
        assert_eq!(items().into_iter().find(|x| x.id == it.id).unwrap().group, "newproj/sub");
        assert_eq!(scopes()["p1"], ["newproj", "other"]);
        assert_eq!(refs("chat1")[0].id, "g:newproj/sub");
        remove(&[it.id], &Meta::human()).unwrap();
    }

    #[test]
    fn saving_keeps_versions_and_secrets_stay_out() {
        let none = BTreeMap::new();
        let item = Item { kind: "conn".into(), name: "redis".into(), fields: vec![Field { key: "host".into(), value: "r:6379".into(), ..Default::default() }, Field { key: "password".into(), ty: "secret".into(), value: "op://vault/redis".into(), ..Default::default() }], ..Default::default() };
        let a = save(item, &Meta::human(), &none).unwrap();
        assert_eq!(a.version, 1);
        let mut b = a.clone();
        b.fields[0].value = "r2:6379".into();
        let by = Meta { by: "claude".into(), chat: "c1".into(), reason: "moved".into(), approved: false };
        let b = save(b, &by, &none).unwrap();
        assert_eq!((b.version, b.by.as_str()), (2, "claude"));
        let h = history(&b.id);
        assert_eq!(h.len(), 2);
        assert_eq!((h[1].changed.clone(), h[1].meta.reason.as_str()), (vec!["host".to_string()], "moved"));
        let text = b.for_agent();
        assert!(text.contains("r2:6379") && !text.contains("op://"), "{text}");
        assert_eq!(save(b.clone(), &Meta::human(), &none).unwrap().version, 2, "saved unchanged: no new version");
        remove(&[b.id.clone()], &Meta::human()).unwrap();
        assert!(history(&b.id).is_empty());
    }

    #[test]
    fn a_typed_secret_goes_to_the_keyring_never_the_file() {
        let item = Item { kind: "conn".into(), name: "pg".into(), fields: vec![Field { key: "password".into(), ty: "secret".into(), ..Default::default() }], ..Default::default() };
        let typed = BTreeMap::from([("password".to_string(), "hunter2".to_string())]);
        let a = save(item, &Meta::human(), &typed).unwrap();
        assert!(a.fields[0].kept && a.fields[0].value.is_empty());
        assert_eq!(secret_get(&a.id, "password").as_deref(), Some("hunter2"));
        let file = std::fs::read_to_string(dir().join("items.json")).unwrap() + &std::fs::read_to_string(dir().join("history").join(format!("{}.jsonl", a.id))).unwrap();
        assert!(!file.contains("hunter2"));
        assert!(a.for_agent().contains("keyring") && !a.for_agent().contains("hunter2"));
        // Changed again: a new version saying the password changed, not what to.
        let b = save(a.clone(), &Meta::human(), &BTreeMap::from([("password".to_string(), "s3cret".to_string())])).unwrap();
        assert_eq!((b.version, history(&b.id)[1].changed.clone()), (2, vec!["password".to_string()]));
        remove(&[b.id.clone()], &Meta::human()).unwrap();
        assert_eq!(secret_get(&b.id, "password"), None, "deleted for good: out of the keyring too");
    }

    #[test]
    fn deleting_goes_to_the_trash_first_and_is_logged() {
        let none = BTreeMap::new();
        let a = save(Item { kind: "note".into(), name: "trash me".into(), ..Default::default() }, &Meta::human(), &none).unwrap();
        let by = Meta { by: "claude".into(), reason: "outdated".into(), ..Default::default() };
        trash(&[a.id.clone()], &by).unwrap();
        let t = items().into_iter().find(|x| x.id == a.id).unwrap();
        assert!(t.deleted > 0 && t.deleted_by == "claude" && t.deleted_why == "outdated");
        assert!(entries(&HashMap::new()).iter().all(|e| e.id != a.id), "agents don't see the trash");
        restore(&[a.id.clone()], &Meta::human()).unwrap();
        assert_eq!(items().into_iter().find(|x| x.id == a.id).unwrap().deleted, 0);
        remove(&[a.id.clone()], &Meta::human()).unwrap();
        let actions: Vec<String> = log_lines(1000).into_iter().filter(|l| l.id == a.id).map(|l| l.action).collect();
        assert_eq!(actions, ["purge", "restore", "delete", "create"]);
    }

    #[test]
    fn an_agent_changes_only_what_it_says_and_never_types_a_secret() {
        let base = Item { id: "k1".into(), kind: "conn".into(), name: "redis".into(), fields: vec![Field { key: "host".into(), value: "a:1".into(), ..Default::default() }, Field { key: "password".into(), ty: "secret".into(), kept: true, ..Default::default() }], ..Default::default() };
        let it = from_agent(Some(&base), &serde_json::json!({ "fields": [{ "key": "host", "value": "b:2" }, { "key": "ttl", "label": "TTL", "value": "30m" }], "reason": "x" })).unwrap();
        assert_eq!(it.fields.iter().map(|f| (f.key.as_str(), f.value.as_str())).collect::<Vec<_>>(), [("host", "b:2"), ("password", ""), ("ttl", "30m")]);
        assert!(it.fields[1].kept, "a kept secret stays kept");
        assert!(from_agent(Some(&base), &serde_json::json!({ "fields": [{ "key": "password", "value": "hunter2" }] })).is_err());
        assert!(from_agent(None, &serde_json::json!({ "name": "n" })).is_err(), "a new one needs a kind");
        assert!(Rules::default().asks("update") && !Rules::default().asks("create"));
    }
}
