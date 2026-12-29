//! A Claude account that is a token of `claude setup-token` (good for a year, for running Claude
//! only) instead of a login in a folder. The token is kept by the system (macOS: the login
//! keychain; Linux: the Secret Service), or, where there is none to be had (a computer nobody is
//! logged in on), in a file only its owner can read. It is given to the CLI as `ENV`, which the
//! CLI keeps from the commands its agent runs.

use crate::i18n::tr;
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const ENV: &str = "CLAUDE_CODE_OAUTH_TOKEN";
/// What the CLI would use before the token.
pub const STRONGER: [&str; 2] = ["ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN"];

const PREFIX: &str = "sk-ant-oat01-";
const SERVICE: &str = "Recursion Claude token";

/// Limits seen while testing: how much is used, and when each starts anew.
#[derive(Clone, Default, PartialEq)]
pub struct Limits {
    pub usage: BTreeMap<String, f64>,
    pub resets: BTreeMap<String, u64>,
}

/// The token in what was pasted (a terminal breaks it over lines), or why it can't be one.
pub fn clean(pasted: &str) -> Result<String, String> {
    let t: String = pasted.chars().filter(|c| !c.is_whitespace()).collect();
    if t.starts_with("sk-ant-api") {
        return Err(tr!("token.err.apiKey"));
    }
    // Nothing but these: it is written into a command for the keychain.
    let rest = t.strip_prefix(PREFIX).ok_or_else(|| tr!("token.err.shape"))?;
    if rest.len() < 20 || !rest.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Err(tr!("token.err.shape"));
    }
    Ok(t)
}

/// Whether Claude takes the token: one short answer asked of it, in an empty folder, so that no
/// other login or setting has a part in it. `auth status` can't tell: it says yes to any token.
pub async fn test(bin: &str, path: &str, token: &str) -> Result<Limits, String> {
    let dir = std::env::temp_dir().join(format!("recursion-token-{}", crate::model::new_id()));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut cmd = tokio::process::Command::new(bin);
    // The question first: `--tools` takes all that comes after it.
    cmd.args(["-p", "Reply with OK only.", "--output-format", "stream-json", "--verbose", "--model", "haiku", "--tools", ""])
        .current_dir(&dir)
        .env("PATH", path)
        .env("CLAUDE_CODE_ENTRYPOINT", "recursion")
        .env("CLAUDE_CONFIG_DIR", &dir)
        .env(ENV, token)
        .stdin(Stdio::null())
        .kill_on_drop(true);
    STRONGER.iter().for_each(|k| {
        cmd.env_remove(k);
    });
    let out = tokio::time::timeout(Duration::from_secs(60), cmd.output()).await;
    let _ = std::fs::remove_dir_all(&dir);
    let out = out.map_err(|_| tr!("token.err.noAnswer"))?.map_err(|e| tr!("err.spawn", cli = "claude", error = e))?;
    verdict(&String::from_utf8_lossy(&out.stdout)).unwrap_or_else(|| {
        let why: String = String::from_utf8_lossy(&out.stderr).trim().chars().take(300).collect();
        Err(if why.is_empty() { tr!("token.err.noAnswer") } else { why.replace(token, "…") })
    })
}

/// What the CLI's lines say of the token; `None` when it never came to an answer.
fn verdict(lines: &str) -> Option<Result<Limits, String>> {
    let mut l = Limits::default();
    for v in lines.lines().filter_map(|x| serde_json::from_str::<Value>(x).ok()) {
        match v["type"].as_str() {
            Some("rate_limit_event") => {
                for (k, w) in v["rate_limit_info"]["unifiedWindows"].as_object().into_iter().flatten() {
                    l.usage.extend(w["utilization"].as_f64().map(|u| (k.clone(), u)));
                    l.resets.extend(w["resetsAt"].as_u64().map(|t| (k.clone(), t)));
                }
            }
            Some("result") => {
                let text = v["result"].as_str().unwrap_or_default();
                return Some(match v["api_error_status"].as_u64() {
                    _ if v["is_error"] != true => Ok(l),
                    // Its limit is used up: Claude knows who it is.
                    Some(429) => Ok(l),
                    Some(401 | 403) => Err(tr!("token.err.refused")),
                    _ if crate::accounts::is_auth_error(text) => Err(tr!("token.err.refused")),
                    _ => Err(tr!("token.err.other", why = text.chars().take(300).collect::<String>())),
                });
            }
            _ => {}
        }
    }
    None
}

/// Where a token went.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kept {
    System,
    File,
}

/// `dir`: the account's folder, where the file goes if the system can't keep it.
pub fn keep(id: &str, dir: &Path, token: &str) -> Result<Kept, String> {
    if system::set(id, token) && system::get(id).as_deref() == Some(token) {
        let _ = std::fs::remove_file(file(dir));
        return Ok(Kept::System);
    }
    // One kept before must not be read in place of this one.
    system::del(id);
    write(&file(dir), token).map_err(|e| tr!("token.err.keep", error = e))?;
    Ok(Kept::File)
}

pub fn read(id: &str, dir: &Path) -> Option<String> {
    // The file is there only when the system couldn't keep it.
    std::fs::read_to_string(file(dir)).ok().map(|s| s.trim().to_string()).or_else(|| system::get(id)).filter(|s| !s.is_empty())
}

pub fn forget(id: &str, dir: &Path) {
    system::del(id);
    let _ = std::fs::remove_file(file(dir));
}

fn file(dir: &Path) -> PathBuf {
    dir.join("setup-token")
}

fn write(path: &Path, token: &str) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    let _ = std::fs::remove_file(&tmp);
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o.open(&tmp)?.write_all(token.as_bytes())?;
    std::fs::rename(&tmp, path)
}

/// Runs a program of the system's with `input`; what it said, if all went well. One that waits
/// for somebody (to unlock a keychain) isn't waited for.
#[cfg_attr(test, allow(dead_code))]
fn run(program: &str, args: &[&str], input: &str) -> Option<String> {
    let mut child = Command::new(program).args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let _ = child.stdin.take()?.write_all(input.as_bytes());
    let until = Instant::now() + Duration::from_secs(10);
    let status = loop {
        match child.try_wait().ok()? {
            Some(s) => break s,
            None if Instant::now() > until => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            None => std::thread::sleep(Duration::from_millis(5)),
        }
    };
    let mut out = String::new();
    child.stdout.take()?.read_to_string(&mut out).ok()?;
    status.success().then(|| out.trim().to_string())
}

#[cfg(all(target_os = "macos", not(test)))]
mod system {
    use super::{run, SERVICE};
    const SECURITY: &str = "/usr/bin/security";

    /// Told on its standard input: a token among its arguments would show in `ps`.
    pub fn set(id: &str, token: &str) -> bool {
        run(SECURITY, &["-i"], &format!("add-generic-password -U -a {id} -s \"{SERVICE}\" -w {token}\n")).is_some()
    }
    pub fn get(id: &str) -> Option<String> {
        run(SECURITY, &["find-generic-password", "-a", id, "-s", SERVICE, "-w"], "")
    }
    pub fn del(id: &str) {
        run(SECURITY, &["delete-generic-password", "-a", id, "-s", SERVICE], "");
    }
}

#[cfg(all(not(target_os = "macos"), not(test)))]
mod system {
    use super::{run, SERVICE};

    pub fn set(id: &str, token: &str) -> bool {
        run("secret-tool", &["store", "--label", SERVICE, "service", SERVICE, "account", id], token).is_some()
    }
    pub fn get(id: &str) -> Option<String> {
        run("secret-tool", &["lookup", "service", SERVICE, "account", id], "")
    }
    pub fn del(id: &str) {
        run("secret-tool", &["clear", "service", SERVICE, "account", id], "");
    }
}

/// Tests leave the computer's own keychain alone.
#[cfg(test)]
mod system {
    pub fn set(_: &str, _: &str) -> bool {
        false
    }
    pub fn get(_: &str) -> Option<String> {
        None
    }
    pub fn del(_: &str) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: &str = "sk-ant-oat01-abcdefghij_KLMNOPQRST-0123456789";

    #[test]
    fn a_token_broken_over_lines_is_put_together() {
        assert_eq!(clean("  sk-ant-oat01-abcdefghij_\n  KLMNOPQRST-0123456789\n").as_deref(), Ok(T));
        assert_eq!(clean("sk-ant-api03-abcdefghijklmnopqrstuvwxyz"), Err(tr!("token.err.apiKey")));
        for bad in ["", "hello", "sk-ant-oat01-", "sk-ant-oat01-short", "sk-ant-oat01-abcdefghijklmnopqrst\"uvw", "sk-ant-oat01-abcdefghijklmnopqrst;uvw"] {
            assert_eq!(clean(bad), Err(tr!("token.err.shape")), "{bad}");
        }
    }

    #[test]
    fn what_the_cli_says_of_a_token() {
        // As 2.1.x wrote them.
        let good = r#"{"type":"system","subtype":"init"}
{"type":"rate_limit_event","rate_limit_info":{"unifiedWindows":{"five_hour":{"utilization":0.29,"resetsAt":1798515000},"seven_day":{"utilization":0.27,"resetsAt":1798592400}}}}
{"type":"result","is_error":false,"result":"OK"}"#;
        let l = verdict(good).unwrap().ok().unwrap();
        assert_eq!((l.usage["five_hour"], l.resets["seven_day"]), (0.29, 1798592400));
        let said = |s: &str| verdict(s).map(|r| r.map(|_| ()));
        assert_eq!(said(r#"{"type":"result","is_error":true,"api_error_status":401,"result":"Failed to authenticate. API Error: 401 OAuth access token is invalid."}"#), Some(Err(tr!("token.err.refused"))));
        assert_eq!(said(r#"{"type":"result","is_error":true,"api_error_status":429,"result":"You've hit your limit"}"#), Some(Ok(())), "a token whose limit is used up is a good one");
        assert_eq!(said(r#"{"type":"result","is_error":true,"api_error_status":null,"result":"API Error: Connection error."}"#), Some(Err(tr!("token.err.other", why = "API Error: Connection error."))));
        assert_eq!(said(r#"{"type":"system","subtype":"init"}"#), None);
    }

    #[test]
    fn where_the_system_keeps_none_it_is_a_file_of_its_owner_alone() {
        let dir = std::env::temp_dir().join(format!("rq-token-{}", crate::model::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(keep("abc", &dir, T), Ok(Kept::File));
        assert_eq!(read("abc", &dir).as_deref(), Some(T));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(file(&dir)).unwrap().permissions().mode() & 0o777, 0o600);
        }
        forget("abc", &dir);
        assert_eq!(read("abc", &dir), None);
        let _ = std::fs::remove_dir_all(dir);
    }
}
