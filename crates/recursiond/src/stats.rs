//! Home's Dashboard, "Tools & data": how often the agents ran each command, called each MCP tool,
//! loaded each skill and read each Knowledge item, how often that failed and why, and about how
//! many tokens of context it took. One line a call in `~/.recursion/stats/<yyyy-mm>.jsonl`,
//! written as the call ends: a chat's messages can be put away or deleted, its counts stay.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

/// How long the lines are kept (months, this one included).
const KEEP_MONTHS: i64 = 6;
/// The most of an error kept, after secrets are masked.
const ERR_MAX: usize = 200;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Event {
    pub at: u64,
    pub chat: String,
    /// The agent's member id, or "you".
    pub who: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub alias: String,
    /// "cli", "mcp", "skill" or "know".
    pub kind: String,
    /// The command ("cargo"), the tool ("chat_read"), the skill, the Knowledge item's id.
    pub name: String,
    /// An MCP tool's server.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub srv: String,
    /// "call" (a command run, a tool called, a skill loaded, an item read), "view" (a skill's other
    /// files read, an item opened by the human), "ref" (put in a message, ticked in a chat), "hit" (found by a search).
    pub act: String,
    /// Whether it worked; None when the human said no or stopped it (not counted either way).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ok: Option<bool>,
    /// Why it failed (`category`), and what it said, masked.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub cat: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub err: String,
    /// About how many tokens of context it took (what went in and what came back).
    #[serde(default)]
    pub tok: u64,
    /// The tool's message, to go to.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub msg: String,
    /// Part of a workflow run.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub run: bool,
}

fn dir() -> PathBuf {
    if cfg!(test) {
        return std::env::temp_dir().join(format!("recursiond-test-stats-{}", std::process::id()));
    }
    crate::home().join("stats")
}

/// "2026-12" for a time in ms (UTC).
fn month(ms: u64) -> String {
    let days = (ms / 86_400_000) as i64;
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}")
}

static WRITING: Mutex<()> = Mutex::new(());

/// Keep one event (a failure to write is only logged: counting must never get in the way).
pub fn record(e: Event) {
    let _l = WRITING.lock().unwrap();
    let d = dir();
    let path = d.join(format!("{}.jsonl", month(e.at)));
    let fresh = !path.exists();
    let r = std::fs::create_dir_all(&d).and_then(|_| std::fs::OpenOptions::new().create(true).append(true).open(&path)).and_then(|mut f| writeln!(f, "{}", serde_json::to_string(&e).unwrap_or_default()));
    if let Err(err) = r {
        tracing::warn!(error = %err, "stats not written");
    }
    // A new month: the ones past keeping go.
    if fresh {
        let oldest = month(e.at.saturating_sub(KEEP_MONTHS as u64 * 31 * 86_400_000));
        for f in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let n = f.file_name().to_string_lossy().to_string();
            if n.ends_with(".jsonl") && n[..n.len() - 6] < *oldest {
                let _ = std::fs::remove_file(f.path());
            }
        }
    }
}

/// Every event since `since` (ms).
pub fn since(since: u64) -> Vec<Event> {
    let first = month(since);
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir()).into_iter().flatten().flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|x| x == "jsonl") && p.file_stem().is_some_and(|s| s.to_string_lossy().as_ref() >= first.as_str())).collect();
    files.sort();
    files.iter().filter_map(|p| std::fs::read_to_string(p).ok()).flat_map(|s| s.lines().filter_map(|l| serde_json::from_str::<Event>(l).ok()).collect::<Vec<_>>()).filter(|e| e.at >= since).collect()
}

/// About how many tokens a text is: a token is about four letters or digits, or one CJK character.
pub fn tokens(s: &str) -> u64 {
    let (mut ascii, mut wide) = (0u64, 0u64);
    for c in s.chars() {
        if c.is_ascii() {
            ascii += 1;
        } else {
            wide += 1;
        }
    }
    ascii.div_ceil(4) + wide
}

/// A call as the agent's CLI tells it, in its own words: what kind it is and its name, or None
/// for one not counted (reading and editing files, searching the web…).
/// - `tool`: Claude's tool name ("Bash", "Skill", "mcp__github__create_issue", "Read"); Codex's
///   "shell", or "<server>.<tool>" for MCP.
pub fn classify(tool: &str, input: &Value) -> Option<(&'static str, String, String, &'static str)> {
    if let Some(rest) = tool.strip_prefix("mcp__") {
        let (srv, name) = rest.split_once("__")?;
        return Some(("mcp", name.to_string(), srv.to_string(), "call"));
    }
    match tool {
        "Bash" | "shell" => {
            let cmd = input["command"].as_str().map(str::to_string).or_else(|| input["command"].as_array().map(|a| a.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(" "))).unwrap_or_default();
            // A skill read with a shell (Codex): its SKILL.md is the skill loaded.
            if let Some(s) = skill_of(&cmd) {
                return Some(s);
            }
            Some(("cli", command_name(&cmd)?, String::new(), "call"))
        }
        "Skill" => {
            let name = input["skill"].as_str().or(input["command"].as_str()).or(input["name"].as_str())?;
            Some(("skill", name.trim_start_matches('/').to_string(), String::new(), "call"))
        }
        "Read" => skill_of(input["file_path"].as_str().unwrap_or("")),
        _ => tool.split_once('.').map(|(srv, name)| ("mcp", name.to_string(), srv.to_string(), "call")),
    }
}

/// A path under `skills/<name>/` in a text: its SKILL.md is the skill loaded, another of its files is it looked into.
fn skill_of(text: &str) -> Option<(&'static str, String, String, &'static str)> {
    let at = text.find("/skills/")?;
    let rest = &text[at + 8..];
    let name: String = rest.chars().take_while(|c| !"/ '\"".contains(*c)).collect();
    if name.is_empty() || !rest[name.len()..].starts_with('/') {
        return None;
    }
    let act = if rest.contains("SKILL.md") { "call" } else { "view" };
    Some(("skill", name, String::new(), act))
}

/// The command a shell line runs: the first word, past a wrapping `bash -lc '…'`, a leading
/// `cd … &&`, variables set before it, `sudo`/`env`/`time` and the shell's own words (`for … do`,
/// `if [ … ]; then`); its file name only. Quoted text and a heredoc's body are never a command.
pub fn command_name(line: &str) -> Option<String> {
    let mut line = line.trim().to_string();
    for sh in ["/bin/bash -lc ", "bash -lc ", "/bin/zsh -lc ", "zsh -lc ", "/bin/sh -c ", "sh -c ", "bash -c "] {
        if let Some(r) = line.strip_prefix(sh) {
            line = r.trim().trim_matches(|c| c == '\'' || c == '"').to_string();
        }
    }
    // A heredoc's body is data: only its first line runs.
    if let Some(i) = line.find("<<") {
        line = line[..line[i..].find('\n').map_or(line.len(), |n| i + n)].to_string();
    }
    let line = unquote(&line).replace(">&", "> ").replace("&>", " >");
    // Words before a command (a loop's or a test's condition is one too: `until grep -q …`).
    const SKIP: [&str; 16] = ["sudo", "env", "time", "exec", "command", "nohup", "(", "{", "then", "do", "else", "while", "until", "if", "elif", "!"];
    // Parts that run nothing worth counting.
    const BLOCK: [&str; 8] = ["for", "case", "select", "[", "[[", "done", "fi", "esac"];
    for part in line.split(|c| c == ';' || c == '|' || c == '&' || c == '\n').map(str::trim).filter(|p| !p.is_empty()) {
        let mut words = part.split_whitespace().skip_while(|w| w.contains('=') && !w.starts_with('-') || SKIP.contains(w));
        let Some(w) = words.next() else { continue };
        let w = w.trim_start_matches('(').rsplit('/').next().unwrap_or(w);
        if BLOCK.contains(&w) || w.starts_with('-') || w.is_empty() || !w.chars().next().is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '.') {
            continue;
        }
        if ["cd", "export", "set", "source", ".", "}", ")"].contains(&w) {
            continue;
        }
        return Some(w.to_string());
    }
    None
}

/// The line with what is inside quotes blanked out, so a `;` or `|` there splits nothing.
fn unquote(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut quote: Option<char> = None;
    let mut esc = false;
    for c in line.chars() {
        match quote {
            _ if esc => {
                esc = false;
                out.push(if quote.is_some() { ' ' } else { c });
            }
            Some(q) if c == q => {
                quote = None;
                out.push('Q');
            }
            Some('"') if c == '\\' => esc = true,
            Some(_) => out.push(if c == '\n' { '\n' } else { ' ' }),
            None if c == '\'' || c == '"' => quote = Some(c),
            None if c == '\\' => {
                esc = true;
                out.push(c);
            }
            None => out.push(c),
        }
    }
    out
}

/// Why a call failed, from what it said: one of a few kinds, else "exit" for a command that
/// ended with an error, "other" for the rest.
pub fn category(kind: &str, text: &str, code: Option<i64>) -> &'static str {
    let t = text.to_lowercase();
    let has = |ws: &[&str]| ws.iter().any(|w| t.contains(w));
    if code == Some(127) || has(&["command not found", "no such file", "not found:", "did not match any file", "enoent", "cannot find"]) {
        "notfound"
    } else if has(&["permission denied", "401", "403", "unauthorized", "forbidden", "not logged in", "bad credentials", "authentication"]) {
        "auth"
    } else if code == Some(124) || has(&["timed out", "timeout", "deadline exceeded"]) {
        "timeout"
    } else if has(&["econnrefused", "connection refused", "err_connection", "network", "transport", "connection reset", "could not resolve host"]) {
        "network"
    } else if has(&["invalid argument", "invalid type", "invalid value", "missing field", "unknown field", "unexpected argument", "usage:", "schema"]) {
        "args"
    } else if kind == "cli" {
        "exit"
    } else {
        "other"
    }
}

/// Said by the CLI when the human said no to a call, or stopped it: not the tool failing.
pub fn refused(text: &str) -> bool {
    let t = text.to_lowercase();
    ["doesn't want to proceed", "user denied", "denied by the user", "request interrupted", "rejected by the user", "declined"].iter().any(|w| t.contains(w))
}

/// The line of an error worth showing (one that says "error", else the first), with what looks
/// like a secret masked.
pub fn excerpt(text: &str) -> String {
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let line = lines.iter().find(|l| l.to_lowercase().contains("error")).or(lines.first()).copied().unwrap_or("");
    mask(line).chars().take(ERR_MAX).collect()
}

/// A value after `token=`, `password:`, `Bearer `…, and any long run of letters and digits, as ***.
fn mask(s: &str) -> String {
    let mut out = Vec::new();
    let mut hide = false;
    for w in s.split(' ') {
        let lw = w.to_lowercase();
        let long = w.len() >= 24 && w.chars().all(|c| c.is_ascii_alphanumeric() || "-_=+/.".contains(c)) && w.chars().any(|c| c.is_ascii_digit()) && !w.contains('/');
        if hide {
            out.push("***".to_string());
            hide = false;
            continue;
        }
        if let Some(k) = ["token=", "password=", "secret=", "key=", "token:", "password:", "secret:"].iter().find_map(|k| lw.find(k).map(|i| i + k.len())) {
            if k < w.len() {
                out.push(format!("{}***", &w[..k]));
            } else {
                out.push(w.to_string());
                hide = true;
            }
            continue;
        }
        if long {
            out.push("***".to_string());
            continue;
        }
        if lw == "bearer" || lw == "token" {
            hide = true;
        }
        out.push(w.to_string());
    }
    out.join(" ")
}

/// Where a chat is: its project (session id), its project's name ("" for Home), its title.
pub struct Place {
    pub session: String,
    pub place: String,
    pub title: String,
}

#[derive(Default)]
struct Row {
    srv: String,
    calls: u64,
    fails: u64,
    refused: u64,
    views: u64,
    refs: u64,
    hits: u64,
    human: u64,
    tok: u64,
    last: u64,
    cats: BTreeMap<String, u64>,
    errs: Vec<Value>,
    who: BTreeMap<String, u64>,
    daily: BTreeMap<i64, (u64, u64)>,
}

/// What the tab shows over the last `days` (`tz_min`: minutes east of UTC), for one project or
/// all, a workflow's runs too ("all"), only ("only") or not ("none"). `names`: Knowledge ids → names.
pub fn report(events: &[Event], places: &HashMap<String, Place>, names: &HashMap<String, String>, now: u64, days: u64, tz_min: i64, session: Option<&str>, runs: &str) -> Value {
    let from = now.saturating_sub(days * 86_400_000);
    let day = |at: u64| (at as i64 + tz_min * 60_000).div_euclid(86_400_000);
    let mut kinds: BTreeMap<&str, BTreeMap<String, Row>> = BTreeMap::new();
    for k in ["cli", "mcp", "skill", "know"] {
        kinds.insert(k, BTreeMap::new());
    }
    for e in events.iter().filter(|e| e.at >= from) {
        if session.is_some_and(|s| places.get(&e.chat).is_none_or(|p| p.session != s)) || (runs == "only" && !e.run) || (runs == "none" && e.run) {
            continue;
        }
        let Some(rows) = kinds.get_mut(e.kind.as_str()) else { continue };
        let key = if e.srv.is_empty() { e.name.clone() } else { format!("{}/{}", e.srv, e.name) };
        let r = rows.entry(key).or_default();
        r.srv = e.srv.clone();
        r.tok += e.tok;
        r.last = r.last.max(e.at);
        let who = if e.who == "you" { "you".to_string() } else if e.run { "run".to_string() } else { format!("@{}", if e.alias.is_empty() { &e.who } else { &e.alias }) };
        *r.who.entry(who).or_default() += 1;
        if e.who == "you" {
            r.human += 1;
        }
        let d = r.daily.entry(day(e.at)).or_default();
        d.0 += 1;
        match e.act.as_str() {
            "view" => r.views += 1,
            "ref" => r.refs += 1,
            "hit" => r.hits += 1,
            _ => {
                r.calls += 1;
                match e.ok {
                    None => r.refused += 1,
                    Some(false) => {
                        r.fails += 1;
                        d.1 += 1;
                        *r.cats.entry(e.cat.clone()).or_default() += 1;
                        let place = places.get(&e.chat);
                        r.errs.push(json!({ "at": e.at, "err": e.err, "cat": e.cat, "who": if e.run { "run".to_string() } else { format!("@{}", e.alias) }, "chat": e.chat, "chat_title": place.map(|p| p.title.clone()).unwrap_or_default(), "place": place.map(|p| p.place.clone()).unwrap_or_default(), "msg": e.msg }));
                    }
                    Some(true) => {}
                }
            }
        }
    }
    let today = day(now);
    let out: BTreeMap<&str, Value> = kinds
        .into_iter()
        .map(|(k, rows)| {
            let mut list: Vec<Value> = rows
                .into_iter()
                .map(|(key, mut r)| {
                    r.errs.sort_by_key(|e| std::cmp::Reverse(e["at"].as_u64().unwrap_or(0)));
                    r.errs.truncate(5);
                    let counted = r.calls - r.refused;
                    let name = if k == "know" { names.get(&key).cloned().unwrap_or_else(|| key.clone()) } else { key.rsplit('/').next().unwrap_or(&key).to_string() };
                    let mut who: Vec<(String, u64)> = r.who.into_iter().collect();
                    who.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
                    who.truncate(5);
                    let daily: Vec<Value> = (0..days.min(30) as i64).rev().map(|b| r.daily.get(&(today - b)).map(|(n, f)| json!([n, f])).unwrap_or(json!([0, 0]))).collect();
                    json!({
                        "key": key, "name": name, "srv": r.srv, "calls": r.calls, "fails": r.fails, "refused": r.refused,
                        "rate": if counted > 0 { json!((counted - r.fails) as f64 / counted as f64) } else { Value::Null },
                        "views": r.views, "refs": r.refs, "hits": r.hits, "human": r.human, "tok": r.tok, "last": r.last,
                        "cats": r.cats, "errs": r.errs, "who": who, "daily": daily,
                    })
                })
                .collect();
            list.sort_by_key(|v| std::cmp::Reverse(v["calls"].as_u64().unwrap_or(0) + v["views"].as_u64().unwrap_or(0) + v["refs"].as_u64().unwrap_or(0)));
            (k, Value::Array(list))
        })
        .collect();
    json!({ "t": "stats_report", "days": days, "session": session, "runs": runs, "kinds": out })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_is_named_by_what_it_runs() {
        assert_eq!(command_name("cargo test -p recursiond").as_deref(), Some("cargo"));
        assert_eq!(command_name("cd ~/x && RUST_LOG=1 cargo build 2>&1 | tail").as_deref(), Some("cargo"));
        assert_eq!(command_name("/bin/bash -lc 'git status --short'").as_deref(), Some("git"));
        assert_eq!(command_name("sudo /usr/bin/python3 -I a.py").as_deref(), Some("python3"));
        assert_eq!(command_name("   ").as_deref(), None);
    }

    #[test]
    fn quoted_text_and_the_shells_own_words_are_not_commands() {
        assert_eq!(command_name(r#"python3 -c "import json;print(json.load(open('a'))['k'])""#).as_deref(), Some("python3"));
        assert_eq!(command_name("for f in a b; do wc -l $f; done").as_deref(), Some("wc"));
        assert_eq!(command_name("if [ -f x ]; then cargo build; fi").as_deref(), Some("cargo"));
        assert_eq!(command_name("until grep -q ok log; do sleep 2; done").as_deref(), Some("grep"));
        assert_eq!(command_name("cargo test 2>&1 | tail -3").as_deref(), Some("cargo"));
        assert_eq!(command_name("python3 - <<'EOF'\nimport os; print(1)\nEOF").as_deref(), Some("python3"));
        assert_eq!(command_name("grep -rn 'a|b' src | head").as_deref(), Some("grep"));
        assert_eq!(command_name("echo \"x; y\" && git status").as_deref(), Some("echo"));
    }

    #[test]
    fn calls_are_sorted_into_kinds() {
        assert_eq!(classify("mcp__github__create_issue", &json!({})), Some(("mcp", "create_issue".into(), "github".into(), "call")));
        assert_eq!(classify("recursion.chat_read", &json!({})), Some(("mcp", "chat_read".into(), "recursion".into(), "call")));
        assert_eq!(classify("Skill", &json!({"skill": "dataviz"})).map(|c| c.1), Some("dataviz".into()));
        assert_eq!(classify("Read", &json!({"file_path": "/h/.claude/skills/pdf/SKILL.md"})), Some(("skill", "pdf".into(), String::new(), "call")));
        assert_eq!(classify("Read", &json!({"file_path": "/h/.claude/skills/pdf/forms.md"})).map(|c| c.3), Some("view"));
        assert_eq!(classify("shell", &json!({"command": "sed -n 1,80p /h/.codex/skills/xlsx/SKILL.md"})).map(|c| (c.0, c.1)), Some(("skill", "xlsx".into())));
        assert_eq!(classify("Read", &json!({"file_path": "/src/main.rs"})), None);
        assert_eq!(classify("Edit", &json!({})), None);
    }

    #[test]
    fn failures_are_put_in_kinds_and_secrets_are_masked() {
        assert_eq!(category("cli", "bash: foo: command not found", Some(127)), "notfound");
        assert_eq!(category("mcp", "HTTP 401: Bad credentials", None), "auth");
        assert_eq!(category("cli", "error[E0308]: mismatched types", Some(101)), "exit");
        assert_eq!(category("mcp", "net::ERR_CONNECTION_REFUSED", None), "network");
        assert!(refused("The user doesn't want to proceed with this tool use."));
        let e = excerpt("Compiling x\nerror: login failed token=ghp_abcdefghijklmnop1234567890 for Bearer sk-123");
        assert!(e.starts_with("error: login failed token=***"), "{e}");
        assert!(!e.contains("sk-123") && !e.contains("ghp_"), "{e}");
    }

    #[test]
    fn tokens_are_about_four_letters_or_one_cjk_character() {
        assert_eq!(tokens("abcdefgh"), 2);
        assert_eq!(tokens("回顧總結"), 4);
        assert_eq!(month(0), "1970-01");
        assert_eq!(month(1_796_000_000_000), "2026-11");
    }

    #[test]
    fn the_report_counts_rates_and_leaves_out_what_the_human_stopped() {
        let ev = |name: &str, ok: Option<bool>, run: bool| Event { at: 1_000_000, chat: "c".into(), who: "a".into(), alias: "codex".into(), kind: "cli".into(), name: name.into(), act: "call".into(), ok, cat: if ok == Some(false) { "exit".into() } else { String::new() }, tok: 10, run, ..Default::default() };
        let events = vec![ev("cargo", Some(true), false), ev("cargo", Some(false), false), ev("cargo", None, false), ev("cargo", Some(true), true), ev("git", Some(true), false)];
        let places = HashMap::from([("c".to_string(), Place { session: "p".into(), place: "recursion".into(), title: "dev".into() })]);
        let r = report(&events, &places, &HashMap::new(), 2_000_000, 7, 0, None, "all");
        let cargo = &r["kinds"]["cli"][0];
        assert_eq!((cargo["name"].as_str(), cargo["calls"].as_u64(), cargo["fails"].as_u64(), cargo["refused"].as_u64()), (Some("cargo"), Some(4), Some(1), Some(1)));
        assert!((cargo["rate"].as_f64().unwrap() - 2.0 / 3.0).abs() < 1e-9);
        assert_eq!(cargo["cats"]["exit"].as_u64(), Some(1));
        assert_eq!(report(&events, &places, &HashMap::new(), 2_000_000, 7, 0, None, "only")["kinds"]["cli"][0]["calls"].as_u64(), Some(1));
        assert_eq!(report(&events, &places, &HashMap::new(), 2_000_000, 7, 0, Some("other"), "all")["kinds"]["cli"].as_array().unwrap().len(), 0);
    }
}
