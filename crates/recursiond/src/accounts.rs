//! Several logins per CLI. Each extra account is a config folder (`~/.recursion/accounts/<id>/`)
//! handed to the CLI as `CLAUDE_CONFIG_DIR` / `CODEX_HOME`; only the login lives there, the rest
//! (settings, CLAUDE.md, skills, …) is linked back to `~/.claude` / `~/.codex`. The login the CLI
//! already had on this computer (its own folder, untouched) was once offered too, as
//! `<kind>-default`; it no longer is (one login, one account), and one added before is kept. An agent keeps the account it was created with: its conversation
//! is stored in that folder. A Claude account can be a token instead of a login (claude_token.rs):
//! its folder then has everything but the login.

use crate::claude_token;
use crate::i18n::tr;
use crate::workspace::{now_ms, AgentKind};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;
use tokio::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Account {
    pub id: String,
    pub kind: AgentKind,
    pub name: String,
    #[serde(default)]
    pub email: Option<String>,
    /// Subscription, e.g. "pro", "max", "plus".
    #[serde(default)]
    pub plan: Option<String>,
    #[serde(default)]
    pub logged_in: bool,
    /// Latest rate-limit utilisation (0–1) seen from any agent on this account, e.g. {"five_hour": 0.3}.
    #[serde(default)]
    pub usage: BTreeMap<String, f64>,
    #[serde(default)]
    pub usage_at: u64,
    /// When each window resets (seconds since epoch), e.g. {"five_hour": 1795245000}.
    #[serde(default)]
    pub resets: BTreeMap<String, u64>,
    /// Logged in, but the provider turned the login down since: it needs logging in again. The
    /// CLI can't tell (`auth status` only looks at the saved login), so this is what we saw.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expired: Option<Expired>,
    /// A local model server (kind `acp`): its OpenAI-compatible address (servers.rs).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// How many models the server offered when last asked; `None` when it could not be reached.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub models: Option<usize>,
    /// Why it could not be reached, when last asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// A token of `claude setup-token` instead of a login (claude_token.rs): when it was saved (ms
    /// since epoch). Never the token itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Expired {
    /// When it was seen (ms since epoch).
    pub at: u64,
    /// "agent" (an agent was refused) or "usage" (the limits request was).
    pub why: String,
}

/// What asking the provider for an account's limits gave.
pub enum Why {
    /// As it often is: no token, or one that expired, which the CLI renews when next used.
    NoToken,
    Failed(String),
}

pub enum Fetched {
    Limits(BTreeMap<String, f64>, BTreeMap<String, u64>),
    /// The provider refused the login itself: it was logged out, revoked, or the like.
    Refused,
    /// Nothing to go by: no fresh token to ask with, the network, or an answer we don't know.
    Nothing(Why),
}

/// Whether this kind's CLI is logged in on this computer, in its own folder (what `adopt` adds).
pub fn cli_logged_in(kind: AgentKind) -> bool {
    let home = dirs::home_dir().unwrap_or_default();
    match kind {
        AgentKind::Codex => std::env::var_os("CODEX_HOME").map(std::path::PathBuf::from).unwrap_or_else(|| home.join(".codex")).join("auth.json").exists(),
        AgentKind::Claude => home.join(".claude.json").exists() || home.join(".claude").join(".credentials.json").exists(),
        _ => false,
    }
}

pub fn default_id(kind: AgentKind) -> &'static str {
    match kind {
        AgentKind::Claude => "claude-default",
        AgentKind::Codex => "codex-default",
        AgentKind::Acp => "acp-default",
    }
}

fn file() -> PathBuf {
    crate::home().join("accounts.json")
}

/// The config folder of a non-default account.
pub fn dir(id: &str) -> Option<PathBuf> {
    (!id.ends_with("-default") && !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric())).then(|| crate::home().join("accounts").join(id))
}

fn env_var(kind: AgentKind) -> &'static str {
    match kind {
        AgentKind::Claude => "CLAUDE_CONFIG_DIR",
        AgentKind::Codex => "CODEX_HOME",
        AgentKind::Acp => "RECURSION_ACP_HOME",
    }
}

/// Shared from the CLI's own folder into every extra account.
fn shared(kind: AgentKind) -> (PathBuf, &'static [&'static str]) {
    let home = dirs::home_dir().unwrap_or_default();
    match kind {
        AgentKind::Claude => (home.join(".claude"), &["settings.json", "settings.local.json", "CLAUDE.md", "skills", "agents", "commands", "plugins", "output-styles"]),
        AgentKind::Codex => (home.join(".codex"), &["config.toml", "AGENTS.md", "prompts", "skills"]),
        AgentKind::Acp => (home.join(".recursion"), &[]),
    }
}

/// A shell-safe `VAR='dir' ` prefix for commands typed into a terminal ("" for a default account).
pub fn env_prefix(kind: AgentKind, id: &str) -> String {
    match dir(id) {
        Some(d) => format!("{}='{}' ", env_var(kind), d.to_string_lossy().replace('\'', r"'\''")),
        None => String::new(),
    }
}

/// `bin` is the CLI's full path when known: one installed a moment ago is not on the terminal's
/// PATH yet.
pub fn login_command(kind: AgentKind, id: &str, bin: Option<&str>) -> String {
    let p = env_prefix(kind, id);
    let bin = bin.map(|b| format!("'{}'", b.replace('\'', r"'\''"))).unwrap_or_else(|| if kind == AgentKind::Claude { "claude".into() } else { "codex".into() });
    match kind {
        AgentKind::Claude => format!("{p}{bin} auth login"),
        AgentKind::Codex => format!("{p}{bin} login"),
        AgentKind::Acp => String::new(),
    }
}

#[derive(Default)]
pub struct Accounts {
    list: Mutex<Vec<Account>>,
    /// Tokens read from where the system keeps them, by account.
    tokens: Mutex<BTreeMap<String, String>>,
}

impl Accounts {
    pub fn load() -> Self {
        let mut list: Vec<Account> = std::fs::read(file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        // Older versions put the CLI's own login in the list unasked, named 預設 ("default"): keep
        // it only if it was really logged in, under its email.
        list.retain(|a| !a.id.ends_with("-default") || a.logged_in || a.email.is_some());
        for a in list.iter_mut().filter(|a| a.name == "預設") {
            a.name = a.email.clone().unwrap_or_default();
        }
        Accounts { list: Mutex::new(list), ..Default::default() }
    }

    /// One account only, of no one's: how much of it is used, and whether its login is over. Never
    /// saved (the file is the human's).
    #[cfg(test)]
    pub fn only_in_test(&self, kind: AgentKind, used: f64, expired: bool) {
        let expired = expired.then(|| Expired { at: now_ms(), why: "test".into() });
        *self.list.lock().unwrap() = vec![Account { id: "nobodys".into(), kind, name: String::new(), email: None, plan: None, logged_in: true, usage: [("five_hour".to_string(), used)].into(), usage_at: 0, resets: Default::default(), expired, url: None, models: None, error: None, token: None }];
    }

    fn save(&self) {
        let _ = write(&self.list.lock().unwrap());
    }

    pub fn list(&self) -> Vec<Account> {
        self.list.lock().unwrap().clone()
    }

    pub fn get(&self, id: &str) -> Option<Account> {
        self.list.lock().unwrap().iter().find(|a| a.id == id).cloned()
    }

    /// The account an agent runs under: its own, else the default of its kind, else (no CLI login
    /// imported: accounts are made in Recursion now) the first of its kind that is logged in.
    pub fn resolve(&self, kind: AgentKind, id: Option<&str>) -> String {
        if let Some(i) = id.filter(|i| self.get(i).is_some_and(|a| a.kind == kind)) {
            return i.to_string();
        }
        let list = self.list.lock().unwrap();
        let ours = || list.iter().filter(|a| a.kind == kind);
        if ours().any(|a| a.id == default_id(kind)) {
            return default_id(kind).into();
        }
        ours().find(|a| a.logged_in && a.expired.is_none()).or_else(|| ours().next()).map_or_else(|| default_id(kind).into(), |a| a.id.clone())
    }

    /// Point a CLI command at the account's folder (nothing to do for a default account).
    pub fn apply(&self, cmd: &mut Command, kind: AgentKind, id: Option<&str>) {
        let id = self.resolve(kind, id);
        let Some(d) = dir(&id) else { return };
        cmd.env(env_var(kind), d);
        if kind == AgentKind::Claude {
            // A token there may be in the environment would come before this account's own login.
            cmd.env_remove(claude_token::ENV);
            if let Some(t) = self.token(&id) {
                cmd.env(claude_token::ENV, t);
                claude_token::STRONGER.iter().for_each(|k| {
                    cmd.env_remove(k);
                });
            }
        }
    }

    /// The token of an account that is one.
    fn token(&self, id: &str) -> Option<String> {
        self.get(id)?.token?;
        if let Some(t) = self.tokens.lock().unwrap().get(id) {
            return Some(t.clone());
        }
        let t = claude_token::read(id, &dir(id)?)?;
        self.tokens.lock().unwrap().insert(id.into(), t.clone());
        Some(t)
    }

    /// Keep a token that was tested, as a new account or in place of the one `id` had. `name` is the
    /// human's: a token doesn't tell whose it is. Empty, one that has a name keeps it.
    pub fn save_token(&self, id: Option<&str>, name: &str, token: &str, limits: &claude_token::Limits) -> Result<(Account, claude_token::Kept), String> {
        let (new, name) = (id.is_none(), name.trim());
        if new && name.is_empty() {
            return Err(tr!("acct.err.emptyName"));
        }
        if self.list.lock().unwrap().iter().any(|a| a.kind == AgentKind::Claude && a.name == name && !name.is_empty() && id != Some(a.id.as_str())) {
            return Err(tr!("acct.err.duplicate", name = name));
        }
        let id = match id {
            Some(id) => self.get(id).filter(|a| a.token.is_some()).ok_or_else(|| tr!("err.noAccount"))?.id,
            None => self.create(AgentKind::Claude, name)?.id,
        };
        let kept = claude_token::keep(&id, &dir(&id).ok_or("invalid account id")?, token).inspect_err(|_| {
            if new {
                let _ = self.remove(&id);
            }
        })?;
        self.tokens.lock().unwrap().insert(id.clone(), token.into());
        let mut list = self.list.lock().unwrap();
        let a = list.iter_mut().find(|a| a.id == id).ok_or_else(|| tr!("err.noAccount"))?;
        (a.token, a.logged_in, a.expired) = (Some(now_ms()), true, None);
        if !name.is_empty() {
            a.name = name.into();
        }
        // Another token may be another login's: what the old one used says nothing of it.
        (a.usage, a.resets, a.usage_at) = (limits.usage.clone(), limits.resets.clone(), if limits.usage.is_empty() { 0 } else { now_ms() });
        let a = a.clone();
        drop(list);
        self.save();
        Ok((a, kept))
    }

    /// A new, empty login. Without a name it is named after its email once logged in.
    pub fn create(&self, kind: AgentKind, name: &str) -> Result<Account, String> {
        let name = name.trim();
        if !name.is_empty() && self.list.lock().unwrap().iter().any(|a| a.kind == kind && a.name == name) {
            return Err(tr!("acct.err.duplicate", name = name));
        }
        let id = crate::model::new_id();
        let d = dir(&id).ok_or("invalid account id")?;
        std::fs::create_dir_all(&d).map_err(|e| tr!("acct.err.mkdir", error = e))?;
        let (src, items) = shared(kind);
        for item in items {
            let from = src.join(item);
            if from.exists() {
                #[cfg(unix)]
                let _ = std::os::unix::fs::symlink(&from, d.join(item));
            }
        }
        let a = Account { id, kind, name: name.into(), email: None, plan: None, logged_in: false, usage: Default::default(), usage_at: 0, resets: Default::default(), expired: None, url: None, models: None, error: None, token: None };
        self.list.lock().unwrap().push(a.clone());
        self.save();
        Ok(a)
    }

    /// A local model server, new (no `id`) or changed; its key is kept apart (servers.rs). `key`:
    /// none keeps the one it has, unless the server is another host now: that one never gets it.
    pub fn save_server(&self, id: Option<&str>, name: &str, url: &str, key: Option<&str>) -> Result<Account, String> {
        let mut list = self.list.lock().unwrap();
        let mut new = list.clone();
        let was = crate::servers::set_aside()?;
        let kept = keep_server(&mut new, id, name, url, key).and_then(|a| write(&new).map(|_| a).map_err(|e| tr!("acct.err.save", error = e)));
        let a = match kept {
            Ok(a) => a,
            // It stays as it was, with the key it had.
            Err(e) => {
                return Err(match crate::servers::put_back(was) {
                    Ok(()) => e,
                    Err(k) => format!("{e}\n{}", tr!("server.err.keyFile", error = k)),
                })
            }
        };
        if let Some(was) = was {
            let _ = std::fs::remove_file(was);
        }
        *list = new;
        // Those of the hosts before: no use, and never sent anywhere else.
        let _ = crate::servers::key_del(&a.id, a.url.as_deref());
        Ok(a)
    }

    /// A server's address and the key that goes with it, read together: one being changed meanwhile
    /// never has the key of the other address.
    pub fn server(&self, id: &str) -> Option<(String, Option<String>)> {
        let list = self.list.lock().unwrap();
        let url = list.iter().find(|a| a.id == id && a.kind == AgentKind::Acp)?.url.clone()?;
        let key = crate::servers::key_get(id, &url);
        Some((url, key))
    }

    /// The key an address is tested with: the one typed, else the account's if it is its own host.
    pub fn test_key(&self, url: &str, typed: Option<String>, id: Option<&str>) -> Option<String> {
        typed.filter(|k| !k.trim().is_empty()).or_else(|| {
            let (own, key) = self.server(id?)?;
            key.filter(|_| crate::servers::same_host(&own, url))
        })
    }

    /// What asking a server for its models gave. Returns whether anything changed.
    /// One it had before (`url`) says nothing of it now.
    pub fn server_seen(&self, id: &str, url: &str, r: &Result<Vec<crate::servers::ServerModel>, String>) -> bool {
        let mut list = self.list.lock().unwrap();
        let Some(a) = list.iter_mut().find(|a| a.id == id && a.url.as_deref() == Some(url)) else { return false };
        let (ok, n, err) = match r {
            Ok(m) => (true, Some(m.len()), None),
            Err(e) => (false, None, Some(e.clone())),
        };
        let changed = a.logged_in != ok || a.models != n || a.error != err;
        (a.logged_in, a.models, a.error) = (ok, n, err);
        drop(list);
        if changed {
            self.save();
        }
        changed
    }

    pub fn rename(&self, id: &str, name: &str) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() {
            return Err(tr!("acct.err.emptyName"));
        }
        let mut list = self.list.lock().unwrap();
        let a = list.iter_mut().find(|a| a.id == id).ok_or_else(|| tr!("err.noAccount"))?;
        a.name = name.into();
        drop(list);
        self.save();
        Ok(())
    }

    /// Add the login the CLI already has on this computer (its own folder).
    pub fn adopt(&self, kind: AgentKind) -> Account {
        let id = default_id(kind);
        if let Some(a) = self.get(id) {
            return a;
        }
        let a = Account { id: id.into(), kind, name: String::new(), email: None, plan: None, logged_in: false, usage: Default::default(), usage_at: 0, resets: Default::default(), expired: None, url: None, models: None, error: None, token: None };
        self.list.lock().unwrap().push(a.clone());
        self.save();
        a
    }

    /// Take an account out of Recursion. An added CLI login stays logged in on the computer; an
    /// account made here loses its folder (and the login in it).
    pub fn remove(&self, id: &str) -> Result<(), String> {
        let a = self.get(id).ok_or_else(|| tr!("err.noAccount"))?;
        {
            // The keys change only with the list held: one put back (save_server) undoes no other change.
            let mut list = self.list.lock().unwrap();
            if a.kind == AgentKind::Acp {
                let _ = crate::servers::key_del(id, None);
            }
            list.retain(|a| a.id != id);
        }
        self.save();
        if let Some(d) = dir(id) {
            if a.token.is_some() {
                claude_token::forget(id, &d);
                self.tokens.lock().unwrap().remove(id);
            }
            let _ = std::fs::remove_dir_all(d);
        }
        Ok(())
    }

    /// Latest limits seen from an agent on this account. Returns whether anything changed. Limits
    /// only come with a working login, so it is not expired after all.
    /// The limits were just read again, even if they came back the same: "updated just now".
    pub fn touch_usage(&self, id: &str) {
        let mut list = self.list.lock().unwrap();
        let Some(a) = list.iter_mut().find(|a| a.id == id) else { return };
        a.usage_at = now_ms();
        drop(list);
        self.save();
    }

    pub fn record_usage(&self, id: &str, usage: &BTreeMap<String, f64>, resets: &BTreeMap<String, u64>) -> bool {
        let cleared = self.clear_expired(id);
        let mut list = self.list.lock().unwrap();
        let Some(a) = list.iter_mut().find(|a| a.id == id) else { return cleared };
        if &a.usage == usage && (resets.is_empty() || &a.resets == resets) {
            // Nobody else asks for a token's: seen again, they are of now (told once a minute).
            if a.token.is_none() || now_ms().saturating_sub(a.usage_at) < 60_000 {
                return cleared;
            }
        }
        a.usage = usage.clone();
        if !resets.is_empty() {
            a.resets = resets.clone();
        }
        a.usage_at = now_ms();
        drop(list);
        self.save();
        true
    }

    /// The provider refused this account's login. Returns whether that is news.
    pub fn mark_expired(&self, id: &str, why: &str) -> bool {
        let mut list = self.list.lock().unwrap();
        let Some(a) = list.iter_mut().find(|a| a.id == id && a.logged_in && a.expired.is_none()) else { return false };
        a.expired = Some(Expired { at: now_ms(), why: why.into() });
        drop(list);
        self.save();
        true
    }

    /// It works again. Returns whether it was marked.
    pub fn clear_expired(&self, id: &str) -> bool {
        let mut list = self.list.lock().unwrap();
        let Some(a) = list.iter_mut().find(|a| a.id == id && a.expired.is_some()) else { return false };
        a.expired = None;
        drop(list);
        self.save();
        true
    }

    /// Is the account marked as needing a new login? A login saved since it was marked (in a
    /// terminal, or the CLI renewing it) clears the mark. Returns (expired, mark cleared just now).
    pub fn check_expired(&self, id: &str) -> (bool, bool) {
        let Some(a) = self.get(id) else { return (false, false) };
        let Some(e) = a.expired else { return (false, false) };
        let since = credentials_mtime(a.kind, id).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).is_some_and(|t| t.as_millis() as u64 > e.at);
        if since {
            return (false, self.clear_expired(id));
        }
        (true, false)
    }

    /// Ask the CLI who is logged in on this account. Returns whether anything changed.
    pub async fn refresh(&self, id: &str, path: &str, claude: Option<&str>, codex: Option<&str>) -> bool {
        let Some(a) = self.get(id) else { return false };
        if let Some((url, key)) = self.server(id) {
            let r = crate::servers::models(&url, key.as_deref()).await;
            return self.server_seen(id, &url, &r);
        }
        // The CLI says yes to any token; whether it works is seen when it is used.
        if a.token.is_some() {
            return false;
        }
        let Some((logged_in, email, plan)) = status(a.kind, id, path, claude, codex).await else { return false };
        let mut list = self.list.lock().unwrap();
        let Some(a) = list.iter_mut().find(|a| a.id == id) else { return false };
        let mut changed = a.logged_in != logged_in || a.email != email || a.plan != plan;
        a.logged_in = logged_in;
        if logged_in {
            a.email = email;
            a.plan = plan;
            // A name that is an email was filled in from the login: logged in as someone else
            // now (`/login` again in the account's folder), it follows. A name of one's own stays.
            if let Some(e) = a.email.clone().filter(|e| follows_email(&a.name) && a.name != *e) {
                a.name = e;
                changed = true;
            }
        }
        drop(list);
        if changed {
            self.save();
        }
        changed
    }
}

/// Who is logged in on an account's folder (`<kind>-default`: the CLI's own): (logged in, email,
/// plan), or `None` when the CLI is missing or did not answer.
pub async fn status(kind: AgentKind, id: &str, path: &str, claude: Option<&str>, codex: Option<&str>) -> Option<(bool, Option<String>, Option<String>)> {
    let mut cmd = match kind {
        AgentKind::Claude => {
            let mut c = Command::new(claude?);
            c.args(["auth", "status"]);
            c
        }
        AgentKind::Codex => {
            let mut c = Command::new(codex?);
            c.args(["login", "status"]);
            c
        }
        AgentKind::Acp => return None,
    };
    cmd.env("PATH", path).stdin(std::process::Stdio::null()).kill_on_drop(true);
    if let Some(d) = dir(id) {
        cmd.env(env_var(kind), d).env_remove(claude_token::ENV);
    }
    let out = tokio::time::timeout(std::time::Duration::from_secs(20), cmd.output()).await.ok()?.ok()?;
    Some(match kind {
        AgentKind::Claude => {
            let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
            (v["loggedIn"].as_bool().unwrap_or(false), v["email"].as_str().map(String::from), v["subscriptionType"].as_str().map(String::from))
        }
        AgentKind::Codex => {
            let text = String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
            let ok = out.status.success() && !text.to_lowercase().contains("not logged in");
            let (email, plan) = codex_identity(id);
            (ok, email, plan)
        }
        AgentKind::Acp => (true, None, None),
    })
}

/// The official installer, run in a terminal: puts the CLI in ~/.local/bin, no root needed.
pub fn install_command(kind: AgentKind) -> &'static str {
    match kind {
        AgentKind::Claude => "curl -fsSL https://claude.ai/install.sh | bash",
        AgentKind::Codex => "curl -fsSL https://chatgpt.com/codex/install.sh | CODEX_NON_INTERACTIVE=1 sh",
        AgentKind::Acp => "",
    }
}

/// When the account's login file last changed: a fresh login rewrites it, even if the CLI
/// already counted the account as logged in (an expired token still "is" a login).
pub fn credentials_mtime(kind: AgentKind, id: &str) -> Option<std::time::SystemTime> {
    #[cfg(target_os = "macos")]
    if kind == AgentKind::Claude {
        return keychain::modified(&keychain::claude_service(id));
    }
    let home = dirs::home_dir().unwrap_or_default();
    let base = dir(id).unwrap_or_else(|| home.join(if kind == AgentKind::Claude { ".claude" } else { ".codex" }));
    let f = base.join(if kind == AgentKind::Claude { ".credentials.json" } else { "auth.json" });
    std::fs::metadata(f).and_then(|m| m.modified()).ok()
}

/// Ask the provider for this account's limits right now, without waiting for an agent to report
/// them. Codex: its app-server's `account/rateLimits/read`. Claude: the endpoint behind Claude
/// Code's `/usage` (not publicly documented), with the login the CLI already has; the token is only
/// read, never refreshed, so an expired one just means "no data yet".
pub async fn fetch_usage(kind: AgentKind, id: &str, path: &str, codex: Option<&str>) -> Fetched {
    let r = match (kind, codex) {
        (AgentKind::Claude, _) => claude_usage(id).await,
        (AgentKind::Codex, Some(bin)) => codex_usage(id, path, bin).await,
        (AgentKind::Codex, None) | (AgentKind::Acp, _) => Fetched::Nothing(Why::NoToken),
    };
    // Asked every few minutes: what went wrong is told once, until it goes right or wrong otherwise.
    let (kind, why) = match &r {
        Fetched::Nothing(Why::Failed(e)) => (e.split(':').next().unwrap_or(""), e.as_str()),
        Fetched::Refused => ("refused", "the provider refused the login"),
        Fetched::Nothing(Why::NoToken) | Fetched::Limits(..) => ("", ""),
    };
    if news(id, kind) {
        tracing::warn!(account = id, why, "could not read usage from the provider");
    }
    r
}

fn failed(why: impl Into<String>) -> Fetched {
    Fetched::Nothing(Why::Failed(why.into()))
}

/// Whether this trouble of an account ("": none) isn't the one it had last.
fn news(id: &str, kind: &str) -> bool {
    static LAST: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());
    let mut last = LAST.lock().unwrap();
    if kind.is_empty() {
        last.remove(id);
        return false;
    }
    last.insert(id.into(), kind.into()).as_deref() != Some(kind)
}

/// The login Claude Code saved for this account: a file on Linux, the login keychain on macOS.
fn claude_credentials(id: &str) -> Option<serde_json::Value> {
    let base = dir(id).unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join(".claude"));
    if let Some(v) = std::fs::read(base.join(".credentials.json")).ok().and_then(|raw| serde_json::from_slice(&raw).ok()) {
        return Some(v);
    }
    #[cfg(target_os = "macos")]
    if let Some(v) = keychain::secret(&keychain::claude_service(id)).and_then(|raw| serde_json::from_str(&raw).ok()) {
        return Some(v);
    }
    None
}

/// macOS keeps Claude Code's login in the login keychain instead of `.credentials.json`. Read
/// through `security`, as Claude Code itself does, so no keychain prompt appears.
#[cfg(target_os = "macos")]
mod keychain {
    use std::process::Command;

    /// "Claude Code-credentials"; an account with its own config folder adds the first 8 hex
    /// digits of that folder's SHA-256.
    pub fn claude_service(id: &str) -> String {
        let Some(dir) = super::dir(id) else { return "Claude Code-credentials".into() };
        let out = Command::new("/bin/sh").args(["-c", "printf %s \"$1\" | /usr/bin/shasum -a 256", "sh"]).arg(dir).output().ok();
        let hash = out.map(|o| String::from_utf8_lossy(&o.stdout).chars().take(8).collect::<String>()).unwrap_or_default();
        format!("Claude Code-credentials-{hash}")
    }

    fn user() -> String {
        std::env::var("USER").unwrap_or_default()
    }

    pub fn secret(service: &str) -> Option<String> {
        let out = Command::new("/usr/bin/security").args(["find-generic-password", "-a", &user(), "-s", service, "-w"]).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string()).filter(|s| !s.is_empty())
    }

    /// When the item last changed (its `mdat`), without reading the secret.
    pub fn modified(service: &str) -> Option<std::time::SystemTime> {
        let out = Command::new("/usr/bin/security").args(["find-generic-password", "-a", &user(), "-s", service]).output().ok()?;
        let text = String::from_utf8_lossy(&out.stdout);
        // "mdat"<timedate>=0x… "20261122041722Z\000"
        let line = text.lines().find(|l| l.contains("\"mdat\""))?;
        let stamp = line.split('"').nth(3)?.get(..14)?;
        let t = super::parse_rfc3339(&format!("{}-{}-{}T{}:{}:{}Z", &stamp[0..4], &stamp[4..6], &stamp[6..8], &stamp[8..10], &stamp[10..12], &stamp[12..14]))?;
        Some(std::time::UNIX_EPOCH + std::time::Duration::from_secs(t))
    }
}

async fn claude_usage(id: &str) -> Fetched {
    let Some(creds) = claude_credentials(id) else { return Fetched::Nothing(Why::NoToken) };
    let oauth = &creds["claudeAiOauth"];
    let Some(token) = oauth["accessToken"].as_str() else { return Fetched::Nothing(Why::NoToken) };
    // An expired access token is normal (the CLI renews it when next used): it says nothing.
    if oauth["expiresAt"].as_u64().is_some_and(|t| t <= now_ms()) {
        return Fetched::Nothing(Why::NoToken);
    }
    let Ok(client) = reqwest::Client::builder().timeout(std::time::Duration::from_secs(15)).build() else { return failed("no HTTP client") };
    let res = match client.get("https://api.anthropic.com/api/oauth/usage").bearer_auth(token).header("anthropic-beta", "oauth-2025-04-20").send().await {
        Ok(r) => r,
        Err(e) => return failed(format!("request: {e}")),
    };
    let status = res.status();
    let Ok(body) = res.text().await else { return failed("the answer was cut short") };
    if !status.is_success() {
        // Only the API saying the login itself is bad counts: a still-valid token turned down.
        return if status == reqwest::StatusCode::UNAUTHORIZED && body.contains("authentication_error") { Fetched::Refused } else { failed(format!("{status}: {}", body.chars().take(300).collect::<String>())) };
    }
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&body) else { return failed("the answer is no JSON") };
    let (mut usage, mut resets) = (BTreeMap::new(), BTreeMap::new());
    for k in ["five_hour", "seven_day"] {
        if let Some(u) = v[k]["utilization"].as_f64() {
            usage.insert(k.to_string(), u / 100.0);
        }
        if let Some(t) = v[k]["resets_at"].as_str().and_then(parse_rfc3339) {
            resets.insert(k.to_string(), t);
        }
    }
    if usage.is_empty() { failed("no limits in the answer") } else { Fetched::Limits(usage, resets) }
}

async fn codex_usage(id: &str, path: &str, bin: &str) -> Fetched {
    match codex_limits(id, path, bin).await {
        Some(Ok(l)) => l,
        Some(Err(text)) if is_auth_error(&text) => Fetched::Refused,
        Some(Err(text)) => failed(text),
        None => failed("the app-server didn't answer"),
    }
}

/// The limits, or the error the app-server answered with.
async fn codex_limits(id: &str, path: &str, bin: &str) -> Option<Result<Fetched, String>> {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let mut cmd = Command::new(bin);
    cmd.arg("app-server").env("PATH", path).current_dir(dirs::home_dir().unwrap_or_default());
    if let Some(d) = dir(id) {
        cmd.env(env_var(AgentKind::Codex), d);
    }
    cmd.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).kill_on_drop(true);
    let mut child = cmd.spawn().ok()?;
    let mut stdin = child.stdin.take()?;
    let mut lines = BufReader::new(child.stdout.take()?).lines();
    let ask = async {
        let init = serde_json::json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "clientInfo": { "name": "recursion", "version": env!("CARGO_PKG_VERSION") } } });
        stdin.write_all(format!("{init}\n").as_bytes()).await.ok()?;
        let read = serde_json::json!({ "jsonrpc": "2.0", "id": 2, "method": "account/rateLimits/read", "params": {} });
        stdin.write_all(format!("{read}\n").as_bytes()).await.ok()?;
        while let Ok(Some(line)) = lines.next_line().await {
            let m: serde_json::Value = serde_json::from_str(&line).unwrap_or_default();
            if m["id"] == 2 {
                if !m["error"].is_null() {
                    return Some(Err(m["error"]["message"].as_str().map(String::from).unwrap_or_else(|| m["error"].to_string())));
                }
                return Some(Ok(m["result"]["rateLimits"].clone()));
            }
        }
        None
    };
    let rl = tokio::time::timeout(std::time::Duration::from_secs(20), ask).await.ok().flatten();
    let _ = child.kill().await;
    let rl = match rl? {
        Ok(rl) => rl,
        Err(e) => return Some(Err(e)),
    };
    let (mut usage, mut resets) = (BTreeMap::new(), BTreeMap::new());
    for w in [&rl["primary"], &rl["secondary"]] {
        let Some(pct) = w["usedPercent"].as_f64() else { continue };
        let name = match w["windowDurationMins"].as_u64() {
            Some(300) => "five_hour",
            Some(10080) => "seven_day",
            _ => continue,
        };
        usage.insert(name.to_string(), pct / 100.0);
        if let Some(t) = w["resetsAt"].as_u64() {
            resets.insert(name.to_string(), t);
        }
    }
    Some(Ok(if usage.is_empty() { failed("no limits in the answer") } else { Fetched::Limits(usage, resets) }))
}

/// "2026-11-21T07:10:00.61+00:00" → seconds since epoch.
fn parse_rfc3339(s: &str) -> Option<u64> {
    let (date, rest) = s.split_once('T')?;
    let mut d = date.split('-').map(|x| x.parse::<i64>());
    let (y, mo, da) = (d.next()?.ok()?, d.next()?.ok()?, d.next()?.ok()?);
    let (clock, offset) = match rest.find(['+', '-', 'Z']) {
        Some(i) => rest.split_at(i),
        None => (rest, ""),
    };
    let mut c = clock.split(':');
    let (h, mi) = (c.next()?.parse::<i64>().ok()?, c.next()?.parse::<i64>().ok()?);
    let sec = c.next().and_then(|x| x.split('.').next()).and_then(|x| x.parse::<i64>().ok()).unwrap_or(0);
    let off = match offset.chars().next() {
        Some(sign @ ('+' | '-')) => {
            let (oh, om) = offset[1..].split_once(':').unwrap_or((&offset[1..], "0"));
            let mins = oh.parse::<i64>().ok()? * 60 + om.parse::<i64>().ok()?;
            if sign == '+' { mins * 60 } else { -mins * 60 }
        }
        _ => 0,
    };
    // Days from 1970-01-01 to y-mo-da (proleptic Gregorian).
    let (y2, m2) = if mo <= 2 { (y - 1, mo + 9) } else { (y, mo - 3) };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * m2 + 2) / 5 + da - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    u64::try_from(days * 86400 + h * 3600 + mi * 60 + sec - off).ok()
}

/// Email and plan from the Codex login's ID token (a JWT; only its payload is read, not verified).
fn codex_identity(id: &str) -> (Option<String>, Option<String>) {
    use base64::Engine;
    let base = dir(id).unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join(".codex"));
    let Ok(raw) = std::fs::read(base.join("auth.json")) else { return (None, None) };
    let v: serde_json::Value = serde_json::from_slice(&raw).unwrap_or_default();
    let Some(payload) = v["tokens"]["id_token"].as_str().and_then(|t| t.split('.').nth(1)) else { return (None, None) };
    let Ok(bytes) = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(payload.trim_end_matches('=')) else { return (None, None) };
    let claims: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or_default();
    (
        claims["email"].as_str().map(String::from),
        claims["https://api.openai.com/auth"]["chatgpt_plan_type"].as_str().map(String::from),
    )
}

/// Does an agent's error mean its login is gone or expired?
pub fn is_auth_error(text: &str) -> bool {
    let t = text.to_lowercase();
    ["/login", "invalid api key", "oauth token", "not logged in", "authentication_error", "401 unauthorized", "token has expired", "refresh token", "please log in", "login required", "failed to authenticate", "could not be refreshed"]
        .iter()
        .any(|p| t.contains(p))
}

/// Whether an account's name is just the email it was logged in as (or none yet).
fn follows_email(name: &str) -> bool {
    name.is_empty() || name.contains('@')
}

/// Writes the accounts whole, or leaves the file as it was.
fn write(list: &[Account]) -> Result<(), String> {
    let tmp = file().with_extension("json.tmp");
    let json = serde_json::to_vec_pretty(list).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, json).and_then(|_| std::fs::rename(&tmp, file())).map_err(|e| e.to_string())
}

/// Keeps a server in the list, its key first: when that can't be kept or taken away, nothing changes.
fn keep_server(list: &mut Vec<Account>, id: Option<&str>, name: &str, url: &str, key: Option<&str>) -> Result<Account, String> {
    use crate::servers;
    let (name, url) = (name.trim(), servers::normalize(url)?);
    if name.is_empty() {
        return Err(tr!("acct.err.emptyName"));
    }
    if list.iter().any(|a| a.kind == AgentKind::Acp && a.name == name && Some(a.id.as_str()) != id) {
        return Err(tr!("acct.err.duplicate", name = name));
    }
    let at = match id {
        Some(id) => Some(list.iter().position(|a| a.id == id && a.kind == AgentKind::Acp).ok_or_else(|| tr!("err.noAccount"))?),
        None => None,
    };
    let id = at.map_or_else(crate::model::new_id, |i| list[i].id.clone());
    if let Some(old) = at.and_then(|i| list[i].url.as_deref()) {
        servers::key_bind(&id, old)?;
    }
    match key.map(str::trim) {
        Some("") => servers::key_del(&id, None)?,
        Some(k) => servers::key_set(&id, &url, k)?,
        None => {}
    }
    let Some(i) = at else {
        let a = Account { id, kind: AgentKind::Acp, name: name.into(), email: None, plan: None, logged_in: false, usage: Default::default(), usage_at: 0, resets: Default::default(), expired: None, url: Some(url), models: None, error: None, token: None };
        list.push(a.clone());
        return Ok(a);
    };
    let a = &mut list[i];
    a.name = name.into();
    if a.url.as_deref() != Some(url.as_str()) {
        a.url = Some(url);
        a.logged_in = false;
        a.models = None;
    }
    Ok(a.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn another_host_never_gets_the_key_of_the_one_before() {
        use crate::servers::{self, KEYS_TEST};
        let _one = KEYS_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let mut l = vec![];
        let key_get = |id: &str, url: &str| servers::key_get(id, url);
        let id = keep_server(&mut l, None, "A", "http://a:1/v1", Some(" k ")).unwrap().id;
        assert_eq!(key_get(&id, "http://a:1/v1").as_deref(), Some("k"));
        // Another name or path of the same host keeps it, and so does a change that is refused.
        keep_server(&mut l, Some(&id), "B", "http://a:1/v2", None).unwrap();
        assert!(keep_server(&mut l, Some(&id), "", "http://b:1/v1", None).is_err());
        assert_eq!(key_get(&id, "http://a:1/v2").as_deref(), Some("k"));
        // Another port is another server.
        keep_server(&mut l, Some(&id), "B", "http://a:2/v1", None).unwrap();
        assert_eq!(key_get(&id, "http://a:2/v1"), None);
        assert_eq!(key_get(&id, "http://a:1/v1").as_deref(), Some("k"), "there till the change is written, for its own host only");
        keep_server(&mut l, Some(&id), "B", "http://c/v1", Some("new")).unwrap();
        assert_eq!(key_get(&id, "http://c/v1").as_deref(), Some("new"));
        keep_server(&mut l, Some(&id), "B", "http://c/v1", Some("")).unwrap();
        assert_eq!(key_get(&id, "http://c/v1"), None);
        assert_eq!(l.len(), 1);

        // What a test of an address goes with.
        keep_server(&mut l, Some(&id), "B", "http://c/v1", Some("new")).unwrap();
        let all = Accounts { list: Mutex::new(l), ..Default::default() };
        let with = |url: &str, key: Option<&str>| all.test_key(url, key.map(str::to_string), Some(&id));
        assert_eq!(with("http://c/v2", None).as_deref(), Some("new"));
        assert_eq!(with("http://d/v1", None), None);
        assert_eq!(with("http://d/v1", Some("mine")).as_deref(), Some("mine"));
    }

    #[test]
    fn the_same_trouble_is_told_once() {
        assert!(news("a", "429") && !news("a", "429") && news("b", "429"));
        assert!(news("a", "request") && !news("a", ""));
        assert!(news("a", "request"), "it went right between");
    }

    #[test]
    fn a_name_from_the_login_follows_it() {
        assert!(follows_email(""));
        assert!(follows_email("andyweiboan@gmail.com"));
        assert!(!follows_email("公司"));
    }

    #[test]
    fn without_a_default_login_an_agent_runs_on_one_of_its_kind() {
        let acct = |id: &str, kind: AgentKind, logged_in: bool| Account { id: id.into(), kind, name: String::new(), email: None, plan: None, logged_in, usage: Default::default(), usage_at: 0, resets: Default::default(), expired: None, url: None, models: None, error: None, token: None };
        let a = Accounts { list: Mutex::new(vec![acct("c1", AgentKind::Codex, true), acct("k1", AgentKind::Claude, false), acct("k2", AgentKind::Claude, true)]), ..Default::default() };
        // A debate's moderator asks for none: the logged-in one, not a default that isn't there.
        assert_eq!(a.resolve(AgentKind::Claude, None), "k2");
        assert_eq!(a.resolve(AgentKind::Claude, Some("k1")), "k1");
        assert_eq!(a.resolve(AgentKind::Claude, Some("c1")), "k2", "another kind's account isn't its");
        let d = Accounts { list: Mutex::new(vec![acct("claude-default", AgentKind::Claude, true), acct("k2", AgentKind::Claude, true)]), ..Default::default() };
        assert_eq!(d.resolve(AgentKind::Claude, None), "claude-default");
    }

    #[test]
    fn a_token_account_runs_on_its_token_and_the_others_without() {
        let acct = |id: &str, token: Option<u64>| Account { id: id.into(), kind: AgentKind::Claude, name: String::new(), email: None, plan: None, logged_in: true, usage: Default::default(), usage_at: 0, resets: Default::default(), expired: None, url: None, models: None, error: None, token };
        let a = Accounts { list: Mutex::new(vec![acct("tok1", Some(1)), acct("login1", None), acct("claude-default", None)]), tokens: Mutex::new([("tok1".to_string(), "T".to_string())].into()) };
        let env = |id: &str| {
            let mut c = Command::new("claude");
            a.apply(&mut c, AgentKind::Claude, Some(id));
            c.as_std().get_envs().map(|(k, v)| (k.to_string_lossy().to_string(), v.map(|v| v.to_string_lossy().to_string()))).collect::<BTreeMap<_, _>>()
        };
        let t = env("tok1");
        assert_eq!((&t[claude_token::ENV], &t["ANTHROPIC_API_KEY"]), (&Some("T".into()), &None));
        assert!(t["CLAUDE_CONFIG_DIR"].as_ref().unwrap().ends_with("tok1"));
        assert_eq!(env("login1")[claude_token::ENV], None, "taken out of what it would inherit");
        assert!(env("claude-default").is_empty(), "the CLI's own login is left as it is");
        // Named by the human, each its own: refused before anything is kept.
        a.list.lock().unwrap()[1].name = "work".into();
        for (id, name) in [(None, " "), (None, "work"), (Some("tok1"), " work ")] {
            assert!(a.save_token(id, name, "T2", &Default::default()).is_err());
        }
        assert_eq!((a.list().len(), a.token("tok1").as_deref()), (3, Some("T")));
        let said = serde_json::to_string(&a.list()).unwrap();
        assert!(!said.contains("\"T\"") && said.contains("\"token\":1"), "only when it was saved is told: {said}");
    }

    #[test]
    fn login_errors_are_recognised() {
        // What Claude Code says when its login was revoked (seen on 2.1.x).
        assert!(is_auth_error("Failed to authenticate: OAuth session expired and could not be refreshed"));
        assert!(is_auth_error("API Error: 401 Unauthorized"));
        // A network problem is not a login problem.
        assert!(!is_auth_error("API Error: Connection error."));
        assert!(!is_auth_error("request timed out"));
    }

    #[test]
    fn default_accounts_have_no_folder() {
        assert!(dir("claude-default").is_none());
        assert!(dir("../etc").is_none());
        assert!(dir("abc123").is_some());
        assert_eq!(env_prefix(AgentKind::Claude, "claude-default"), "");
        assert!(login_command(AgentKind::Codex, "abc123", None).starts_with("CODEX_HOME='"));
        assert!(login_command(AgentKind::Codex, "abc123", Some("/a b/codex")).ends_with("'/a b/codex' login"));
    }

    #[test]
    fn reset_times_parse() {
        assert_eq!(parse_rfc3339("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_rfc3339("2026-11-21T07:10:00.613843+00:00"), Some(1795245000));
        assert_eq!(parse_rfc3339("2026-11-21T15:10:00+08:00"), Some(1795245000));
    }

    #[test]
    fn auth_errors_are_recognised() {
        assert!(is_auth_error("Invalid API key · Please run /login"));
        assert!(is_auth_error("OAuth token has expired. Please obtain a new token"));
        assert!(!is_auth_error("Claude 意外結束（exit 1）"));
    }
}
