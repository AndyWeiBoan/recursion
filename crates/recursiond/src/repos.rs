//! Git repos the human added to import Skills from: each downloaded to ~/.recursion/sources/,
//! remembered with the commit it is at, and downloaded again when it has moved on. Their Skills
//! are listed with what is found on this computer (library::scan), and imported the same way.
//!
//! With git (`clone --depth 1`, the human's own logins for private repos) when there is a real
//! one; otherwise a public GitHub or GitLab repo is downloaded as an archive. Asking for the
//! latest commit downloads nothing: `git ls-remote`, or the same answer from `info/refs`.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Repo {
    pub url: String,
    /// None: the repo's default branch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// The commit downloaded.
    pub sha: String,
    /// When it was downloaded (ms since epoch).
    pub at: u64,
    /// "git" or "archive".
    pub via: String,
}

fn file() -> PathBuf {
    crate::home().join("repos.json")
}
pub fn load() -> BTreeMap<String, Repo> {
    std::fs::read_to_string(file()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}
fn save(m: &BTreeMap<String, Repo>) -> Result<(), String> {
    std::fs::write(file(), serde_json::to_string_pretty(m).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}
fn root() -> PathBuf {
    crate::home().join("sources")
}
/// Where a repo is downloaded to.
pub fn dir_of(key: &str) -> PathBuf {
    root().join(key.replace('/', "-"))
}
/// The repo (and its commit) a path in a downloaded one is in.
pub fn owning(path: &Path) -> Option<(String, String)> {
    load().into_iter().find(|(k, _)| path.starts_with(dir_of(k))).map(|(k, r)| (k, r.sha))
}

/// "owner/name" of a git URL (https, ssh or scp-like), and its web host when it has one.
fn parse(url: &str) -> Result<(String, Option<String>), String> {
    let u = url.trim().trim_end_matches('/');
    let u = u.strip_suffix(".git").unwrap_or(u);
    let (host, path) = if let Some(rest) = u.strip_prefix("https://").or_else(|| u.strip_prefix("http://")).or_else(|| u.strip_prefix("ssh://")) {
        let rest = rest.rsplit_once('@').map(|(_, r)| r).unwrap_or(rest);
        rest.split_once('/').map(|(h, p)| (h.split(':').next().unwrap_or(h).to_string(), p.to_string())).ok_or("no path")?
    } else if let Some((h, p)) = u.split_once(':').filter(|(h, _)| h.contains('@')) {
        (h.rsplit_once('@').map(|(_, h)| h).unwrap_or(h).to_string(), p.to_string())
    } else {
        return Err(crate::i18n::tr!("repo.badUrl"));
    };
    let parts: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    if parts.len() < 2 || parts.iter().any(|p| *p == ".." || p.starts_with('.')) {
        return Err(crate::i18n::tr!("repo.badUrl"));
    }
    Ok((parts[parts.len() - 2..].join("/"), Some(host)))
}

/// A git that works. The Mac's /usr/bin/git without the developer tools is a stand-in that
/// asks to install them (a dialog) instead of running.
async fn has_git() -> bool {
    let ok = |c: &mut Command| {
        c.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    };
    if cfg!(target_os = "macos") {
        let which = Command::new("sh").args(["-c", "command -v git"]).output().await.ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
        if which.as_deref() == Some("/usr/bin/git") {
            let mut c = Command::new("xcode-select");
            c.arg("-p");
            ok(&mut c);
            if !c.status().await.is_ok_and(|s| s.success()) {
                return false;
            }
        }
    }
    let mut c = Command::new("git");
    c.arg("--version");
    ok(&mut c);
    c.status().await.is_ok_and(|s| s.success())
}

/// git, never asking for a password or a host key (there is no one at a terminal to answer).
fn git() -> Command {
    let mut c = Command::new("git");
    c.env("GIT_TERMINAL_PROMPT", "0").stdin(std::process::Stdio::null()).kill_on_drop(true);
    if std::env::var_os("GIT_SSH_COMMAND").is_none() {
        c.env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes");
    }
    c
}
async fn run(mut c: Command, secs: u64) -> Result<String, String> {
    let out = tokio::time::timeout(Duration::from_secs(secs), c.output()).await.map_err(|_| crate::i18n::tr!("repo.timeout"))?.map_err(|e| e.to_string())?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let line = err.lines().filter(|l| !l.trim().is_empty()).last().unwrap_or("").trim().to_string();
        return Err(if line.is_empty() { format!("exit {}", out.status) } else { line });
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

fn http() -> reqwest::Client {
    reqwest::Client::builder().connect_timeout(Duration::from_secs(10)).timeout(Duration::from_secs(120)).build().unwrap_or_default()
}

/// The latest commit of the branch (the default one when None), downloading nothing.
async fn latest(url: &str, branch: Option<&str>, with_git: bool) -> Result<String, String> {
    let want = branch.map(|b| format!("refs/heads/{b}"));
    let refs = if with_git {
        let mut c = git();
        c.args(["ls-remote", "--", url, want.as_deref().unwrap_or("HEAD")]);
        run(c, 30).await?
    } else {
        // What `git ls-remote` asks for, over plain HTTP: lines of "<len><sha> <ref>".
        let base = url.trim_end_matches('/').trim_end_matches(".git");
        let r = http().get(format!("{base}.git/info/refs?service=git-upload-pack")).send().await.map_err(|e| e.to_string())?;
        if !r.status().is_success() {
            return Err(crate::i18n::tr!("repo.noAccess", status = r.status().as_u16()));
        }
        pkt_refs(&r.bytes().await.map_err(|e| e.to_string())?)
    };
    let want = want.as_deref().unwrap_or("HEAD");
    refs.lines()
        .find_map(|l| l.split_once(['\t', ' ']).filter(|(_, r)| r.trim() == want).map(|(s, _)| s.trim().to_string()))
        .filter(|s| s.len() == 40)
        .ok_or_else(|| crate::i18n::tr!("repo.noBranch", branch = branch.unwrap_or("HEAD")))
}

/// The "<sha> <ref>" lines of git's pkt-line answer: each a 4-hex-digit length (with itself)
/// then that much; "0000" ends a section; the first ref carries capabilities after a NUL.
fn pkt_refs(body: &[u8]) -> String {
    let mut out = vec![];
    let mut i = 0;
    while i + 4 <= body.len() {
        let Some(n) = std::str::from_utf8(&body[i..i + 4]).ok().and_then(|h| usize::from_str_radix(h, 16).ok()) else { break };
        if n < 4 {
            i += 4;
            continue;
        }
        let Some(line) = body.get(i + 4..i + n) else { break };
        let line = String::from_utf8_lossy(line);
        let line = line.split('\0').next().unwrap_or("").trim_end();
        if line.len() > 41 && line.as_bytes()[40] == b' ' {
            out.push(line.to_string());
        }
        i += n;
    }
    out.join("\n")
}

/// Download the repo at `sha` into `to` (which must not exist).
async fn download(url: &str, branch: Option<&str>, sha: &str, host: Option<&str>, key: &str, with_git: bool, to: &Path) -> Result<(), String> {
    if with_git {
        let mut c = git();
        c.args(["clone", "--quiet", "--depth", "1", "--single-branch"]);
        if let Some(b) = branch {
            c.args(["--branch", b]);
        }
        c.arg("--").arg(url).arg(to);
        run(c, 300).await?;
        // Only the files are wanted; what's new is asked of the remote.
        let _ = std::fs::remove_dir_all(to.join(".git"));
        return Ok(());
    }
    let name = key.rsplit('/').next().unwrap_or(key);
    let archive = match host {
        Some("github.com") => format!("https://codeload.github.com/{key}/tar.gz/{sha}"),
        Some("gitlab.com") => format!("https://gitlab.com/{key}/-/archive/{sha}/{name}-{sha}.tar.gz"),
        _ => return Err(crate::i18n::tr!("repo.needGit")),
    };
    let r = http().get(&archive).send().await.map_err(|e| e.to_string())?;
    if !r.status().is_success() {
        return Err(crate::i18n::tr!("repo.noAccess", status = r.status().as_u16()));
    }
    let bytes = r.bytes().await.map_err(|e| e.to_string())?;
    std::fs::create_dir_all(to).map_err(|e| e.to_string())?;
    let tgz = to.join(".download.tar.gz");
    std::fs::write(&tgz, &bytes).map_err(|e| e.to_string())?;
    // The archive holds one folder (name-sha): its contents are the repo.
    let mut c = Command::new("tar");
    c.arg("-xzf").arg(&tgz).arg("-C").arg(to).arg("--strip-components=1").kill_on_drop(true);
    let res = run(c, 120).await;
    let _ = std::fs::remove_file(&tgz);
    res.map(|_| ())
}

/// Download (again) into the repo's folder: next to it first, then in its place.
async fn fetch(key: &str, url: &str, branch: Option<&str>, sha: &str, host: Option<&str>, with_git: bool) -> Result<(), String> {
    std::fs::create_dir_all(root()).map_err(|e| e.to_string())?;
    let dir = dir_of(key);
    let tmp = dir.with_extension("download");
    let _ = std::fs::remove_dir_all(&tmp);
    if let Err(e) = download(url, branch, sha, host, key, with_git, &tmp).await {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(e);
    }
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::rename(&tmp, &dir).map_err(|e| e.to_string())
}

/// Add a repo: download it. Its key ("owner/name").
pub async fn add(url: &str, branch: Option<&str>) -> Result<String, String> {
    let url = url.trim();
    let branch = branch.map(str::trim).filter(|b| !b.is_empty());
    let (key, host) = parse(url)?;
    if let Some(r) = load().get(&key) {
        if r.url != url {
            return Err(crate::i18n::tr!("repo.taken", name = key));
        }
    }
    let with_git = has_git().await;
    if !with_git && !url.starts_with("https://") {
        return Err(crate::i18n::tr!("repo.needGit"));
    }
    let sha = latest(url, branch, with_git).await?;
    fetch(&key, url, branch, &sha, host.as_deref(), with_git).await?;
    let mut m = load();
    m.insert(key.clone(), Repo { url: url.to_string(), branch: branch.map(String::from), sha, at: crate::workspace::now_ms(), via: if with_git { "git" } else { "archive" }.into() });
    save(&m)?;
    Ok(key)
}

/// Download what moved on since. The keys of those that did; errors by repo.
pub async fn check() -> (Vec<String>, Vec<String>) {
    let with_git = has_git().await;
    let (mut moved, mut errs) = (vec![], vec![]);
    for (key, r) in load() {
        let res = async {
            let host = parse(&r.url)?.1;
            let sha = latest(&r.url, r.branch.as_deref(), with_git).await?;
            if sha == r.sha && dir_of(&key).is_dir() {
                return Ok(false);
            }
            fetch(&key, &r.url, r.branch.as_deref(), &sha, host.as_deref(), with_git).await?;
            let mut m = load();
            if let Some(e) = m.get_mut(&key) {
                e.sha = sha;
                e.at = crate::workspace::now_ms();
                e.via = if with_git { "git" } else { "archive" }.into();
            }
            save(&m).map(|_| true)
        }
        .await;
        match res {
            Ok(true) => moved.push(key),
            Ok(false) => {}
            Err(e) => errs.push(format!("{key}: {e}")),
        }
    }
    (moved, errs)
}

/// Forget a repo and delete its download (what was imported from it stays, a copy).
pub fn remove(key: &str) -> Result<(), String> {
    let mut m = load();
    if m.remove(key).is_none() {
        return Err(format!("{key} not found"));
    }
    let _ = std::fs::remove_dir_all(dir_of(key));
    save(&m)
}

/// The Skills in a downloaded repo: folders with a SKILL.md, a few levels down.
pub fn skill_dirs(key: &str) -> Vec<PathBuf> {
    fn walk(d: &Path, depth: usize, out: &mut Vec<PathBuf>) {
        if d.join("SKILL.md").is_file() {
            out.push(d.to_path_buf());
            return;
        }
        if depth == 0 {
            return;
        }
        let Ok(rd) = std::fs::read_dir(d) else { return };
        for e in rd.flatten() {
            if e.file_type().is_ok_and(|t| t.is_dir()) && !e.file_name().to_string_lossy().starts_with('.') {
                walk(&e.path(), depth - 1, out);
            }
        }
    }
    let mut out = vec![];
    walk(&dir_of(key), 4, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_urls() {
        assert_eq!(parse("https://github.com/anthropics/skills").unwrap(), ("anthropics/skills".into(), Some("github.com".into())));
        assert_eq!(parse("https://github.com/anthropics/skills.git/").unwrap().0, "anthropics/skills");
        assert_eq!(parse("git@github.com:me/team-skills.git").unwrap(), ("me/team-skills".into(), Some("github.com".into())));
        assert_eq!(parse("ssh://git@gitlab.com:2222/group/sub/repo").unwrap(), ("sub/repo".into(), Some("gitlab.com".into())));
        assert!(parse("skills").is_err());
        assert!(parse("https://github.com/only").is_err());
        assert!(parse("https://github.com/a/..").is_err());
    }

    #[test]
    fn refs_over_http() {
        let sha = "e4bb5d960d87126ff3b3a8af1a104b7db67560ba";
        let head = format!("{sha} HEAD\0multi_ack symref=HEAD:refs/heads/main\n");
        let main = format!("{sha} refs/heads/main\n");
        let body = format!("001e# service=git-upload-pack\n0000{:04x}{head}{:04x}{main}0000", head.len() + 4, main.len() + 4);
        assert_eq!(pkt_refs(body.as_bytes()), format!("{sha} HEAD\n{sha} refs/heads/main"));
    }
}
