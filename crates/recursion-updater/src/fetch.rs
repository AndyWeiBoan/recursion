//! Newer releases: whether there is one, and putting it in place of the app that asks.
//!
//! `check` and `install` take `--home DIR --feed URL --key KEY --version NOW --kind KIND --app PATH`
//! and say how it goes on stdout, a line of JSON each. The feed, the packages and their signatures are
//! the ones of the app from before CPUI (tauri-plugin-updater), so that either updates to the other.
//!
//! KIND: `appimage` and `app` (a Mac's) are replaced where they are, PATH, and what was there is kept to
//! go back to; `deb` and `rpm` are the system's to install, which asks for the password.

use crate::older;
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub struct Ask {
    pub home: PathBuf,
    pub feed: String,
    pub key: String,
    pub version: String,
    pub kind: String,
    pub app: PathBuf,
}

/// No package comes near it; a line that never ends does.
const MOST: u64 = 1 << 30;

pub struct Release {
    pub version: String,
    url: String,
    signature: String,
}

fn agent() -> ureq::Agent {
    // A line the computer's sleep left half open would be waited for without end.
    ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(20)).timeout_read(Duration::from_secs(30)).user_agent("recursion-updater").build()
}

fn get(url: &str) -> Result<ureq::Response, String> {
    agent().get(url).call().map_err(|e| e.to_string())
}

/// The newer release for this computer and way of installing, if there is one.
pub fn newer(a: &Ask) -> Result<Option<Release>, String> {
    let mut text = String::new();
    get(&a.feed)?.into_reader().take(1 << 20).read_to_string(&mut text).map_err(|e| e.to_string())?;
    pick(&serde_json::from_str(&text).map_err(|e| e.to_string())?, a)
}

fn pick(feed: &Value, a: &Ask) -> Result<Option<Release>, String> {
    let version = feed["version"].as_str().ok_or("The feed says no version")?.trim_start_matches('v').to_string();
    if !older(&a.version, &version) {
        return Ok(None);
    }
    let os = if cfg!(target_os = "macos") { "darwin" } else { std::env::consts::OS };
    let on = format!("{os}-{}", std::env::consts::ARCH);
    let all = &feed["platforms"];
    // What it was installed with, then what this computer takes: only an app replaced where it is can
    // be given that.
    let exact = &all[format!("{on}-{}", a.kind)];
    let p = if exact.is_object() || matches!(a.kind.as_str(), "deb" | "rpm") { exact } else { &all[&on] };
    match (p["url"].as_str(), p["signature"].as_str()) {
        (Some(u), Some(s)) => Ok(Some(Release { version, url: u.into(), signature: s.into() })),
        _ => Err(format!("{version} has no package for {on}-{}", a.kind)),
    }
}

/// Signed by us, and as this version: the feed itself isn't signed, and could give an old release a new number.
fn verify(data: &[u8], r: &Release, key: &str) -> Result<(), String> {
    let text = |b: &str| STANDARD.decode(b.trim()).ok().and_then(|b| String::from_utf8(b).ok()).ok_or("not base64");
    let bad = |e: &dyn std::fmt::Display| format!("The update's signature isn't right: {e}");
    let key = minisign_verify::PublicKey::decode(&text(key).map_err(|e| bad(&e))?).map_err(|e| bad(&e))?;
    let sig = minisign_verify::Signature::decode(&text(&r.signature).map_err(|e| bad(&e))?).map_err(|e| bad(&e))?;
    key.verify(data, &sig, true).map_err(|e| bad(&e))?;
    // Covered by the signature, so to be read only now.
    let of = sig.trusted_comment().split('\t').find_map(|p| p.strip_prefix("version:"));
    if of != Some(r.version.as_str()) {
        return Err(bad(&format_args!("it is of {}, not {}", of.unwrap_or("no version"), r.version)));
    }
    Ok(())
}

fn say(v: Value) {
    println!("{v}");
    let _ = std::io::stdout().flush();
}

pub fn check(a: &Ask) -> Result<(), String> {
    say(json!({ "version": newer(a)?.map(|r| r.version) }));
    Ok(())
}

pub fn install(a: &Ask) -> Result<(), String> {
    let r = newer(a)?.ok_or("There is no newer release")?;
    if matches!(a.kind.as_str(), "appimage" | "app") {
        // Before the download, not after it.
        drop(Room::beside(&a.app)?);
    }
    let from = get(&r.url)?;
    let total = from.header("content-length").and_then(|l| l.parse::<u64>().ok());
    let mut from = from.into_reader().take(MOST);
    let mut data = Vec::with_capacity(total.unwrap_or(0).min(MOST) as usize);
    let mut buf = vec![0; 1 << 16];
    let mut last: Option<Instant> = None;
    loop {
        let n = from.read(&mut buf).map_err(|e| format!("The download broke off: {e}"))?;
        data.extend_from_slice(&buf[..n]);
        if n == 0 || last.is_none_or(|t| t.elapsed() > Duration::from_millis(100)) {
            last = Some(Instant::now());
            say(json!({ "got": data.len(), "total": total }));
        }
        if n == 0 {
            break;
        }
    }
    if total.is_some_and(|t| t != data.len() as u64) {
        return Err("The download broke off".into());
    }
    verify(&data, &r, &a.key)?;
    say(json!({ "placing": true }));
    match a.kind.as_str() {
        "appimage" => replace(a, |to| {
            if !data.starts_with(b"\x7fELF") {
                return Err("The update is no AppImage".into());
            }
            let mode = std::fs::metadata(&a.app).map_or(0o755, |m| std::os::unix::fs::PermissionsExt::mode(&m.permissions())) | 0o500;
            let e = |e: std::io::Error| e.to_string();
            let mut f = std::fs::File::create_new(to).map_err(e)?;
            f.write_all(&data).map_err(e)?;
            f.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(mode)).map_err(e)?;
            f.sync_all().map_err(e)
        })?,
        "app" => replace(a, |to| unpack(&data, to))?,
        "deb" => system(&data, "dpkg", "-i", "deb")?,
        "rpm" => system(&data, "rpm", "-U", "rpm")?,
        k => return Err(format!("no such kind: {k}")),
    }
    say(json!({ "done": r.version }));
    Ok(())
}

/// A Mac's app, its folder's name in the archive left off.
fn unpack(data: &[u8], to: &Path) -> Result<(), String> {
    let mut all = tar::Archive::new(flate2::read::GzDecoder::new(data));
    std::fs::create_dir(to).map_err(|e| e.to_string())?;
    for e in all.entries().map_err(|e| e.to_string())? {
        let mut e = e.map_err(|e| e.to_string())?;
        let rest: PathBuf = e.path().map_err(|e| e.to_string())?.components().skip(1).collect();
        if rest.components().any(|c| !matches!(c, std::path::Component::Normal(_))) {
            return Err("The update names files outside itself".into());
        }
        if rest.as_os_str().is_empty() {
            continue;
        }
        let at = to.join(&rest);
        if let Some(d) = at.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        e.unpack(&at).map_err(|e| format!("{}: {e}", rest.display()))?;
    }
    if to.join("Contents/Info.plist").exists() {
        Ok(())
    } else {
        Err("The update is no app".into())
    }
}

/// A folder of our own beside the app, so on its disk, to make the new one in and move the old one
/// to. It goes with all in it, and nothing else does: whatever has a name we might want is someone's.
struct Room(PathBuf);

impl Room {
    fn beside(app: &Path) -> Result<Room, String> {
        use std::hash::{BuildHasher, Hasher};
        let dir = app.parent().ok_or("no folder")?;
        for _ in 0..20 {
            let at = dir.join(format!(".recursion-update-{:016x}", std::hash::RandomState::new().build_hasher().finish()));
            // Never one that is there already.
            match std::fs::create_dir(&at) {
                Ok(()) => return Ok(Room(at)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(format!("{} can't be written to: {e}", dir.display())),
            }
        }
        Err(format!("{} can't be written to", dir.display()))
    }
}

impl Drop for Room {
    fn drop(&mut self) {
        // The old app, when neither it nor the new one could be put in place: the only one there is.
        if !self.0.join("kept").exists() {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

/// A copy, or for an app's folder one with everything in it.
fn copied(from: &Path, to: &Path) -> std::io::Result<()> {
    crate::data::copy_all(from, to)
}

/// `make` writes the new one beside the old, which is kept in the data folder; then they change places.
fn replace(a: &Ask, make: impl FnOnce(&Path) -> Result<(), String>) -> Result<(), String> {
    let name = a.app.file_name().ok_or("no name")?.to_string_lossy().into_owned();
    let room = Room::beside(&a.app)?;
    let new = room.0.join("new");
    make(&new)?;
    let kept = a.home.join("bin/app").join(&a.version).join(&name);
    let keep = || -> std::io::Result<()> {
        let all = a.home.join("bin/app");
        if all.exists() {
            std::fs::remove_dir_all(&all)?;
        }
        std::fs::create_dir_all(kept.parent().unwrap())?;
        copied(&a.app, &kept)?;
        std::fs::write(all.join("previous.json"), json!({ "version": a.version, "kept": kept, "at": a.app }).to_string())
    };
    keep().map_err(|e| format!("The app there is couldn't be kept: {e}"))?;
    swap(&room, &a.app).map_err(|e| format!("{}: {e}", a.app.display()))
}

/// The new one in `room` where `at` is. A file is renamed over the other; a folder can't be, and is moved aside first.
fn swap(room: &Room, at: &Path) -> std::io::Result<()> {
    let new = room.0.join("new");
    if !at.is_dir() {
        return std::fs::rename(new, at);
    }
    let aside = room.0.join("old");
    std::fs::rename(at, &aside)?;
    if let Err(e) = std::fs::rename(new, at) {
        if std::fs::rename(&aside, at).is_err() {
            let _ = std::fs::rename(&aside, room.0.join("kept"));
        }
        return Err(e);
    }
    Ok(())
}

/// By the system's own program, as root: it asks for the password.
fn system(data: &[u8], program: &str, how: &str, ext: &str) -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!("recursion-update-{}", std::process::id()));
    let e = |e: std::io::Error| e.to_string();
    std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700).create(&dir).map_err(e)?;
    let file = dir.join(format!("recursion.{ext}"));
    let run = || {
        std::fs::write(&file, data).map_err(e)?;
        let mut cmd = if unsafe { libc::geteuid() } == 0 { Command::new(program) } else { Command::new("pkexec") };
        if unsafe { libc::geteuid() } != 0 {
            cmd.arg(program);
        }
        let out = cmd.arg(how).arg(&file).stdin(Stdio::null()).output().map_err(|e| format!("{}: {e}", cmd.get_program().to_string_lossy()))?;
        match out.status.code() {
            Some(0) => Ok(()),
            // pkexec's: turned away, or no one there to ask.
            Some(126 | 127) => Err("The password wasn't given, so nothing was installed".to_string()),
            _ => Err(format!("{program} ({}): {}", out.status, String::from_utf8_lossy(&out.stderr).trim())),
        }
    };
    let done = run();
    let _ = std::fs::remove_dir_all(&dir);
    done
}

/// The app from before `version` was put in, where it was: for when the daemon of `version` doesn't
/// start and its window can't speak with the old one. Where it now is, or None when there is none kept.
pub fn app_back(home: &Path, version: &str) -> Option<PathBuf> {
    let p = crate::read(&home.join("bin/app/previous.json")).filter(|p| p["version"] == version)?;
    let (kept, at) = (PathBuf::from(p["kept"].as_str()?), PathBuf::from(p["at"].as_str()?));
    let back = Room::beside(&at).and_then(|room| copied(&kept, &room.0.join("new")).and_then(|()| swap(&room, &at)).map_err(|e| e.to_string()));
    if let Err(e) = back {
        eprintln!("The old app isn't put back: {}: {e}", at.display());
        return None;
    }
    Some(at)
}

/// Opens the app again, by itself.
pub fn open(app: &Path) {
    let inside = app.join("Contents/MacOS/recursion-cpui");
    // Told its folder by a variable, it is to be told again: what `open` starts isn't.
    let mut cmd = if std::env::var_os("RECURSION_HOME").is_some() && inside.exists() {
        Command::new(inside)
    } else if cfg!(target_os = "macos") {
        let mut c = Command::new("/usr/bin/open");
        c.arg("-n").arg(app);
        c
    } else {
        Command::new(app)
    };
    crate::daemon::clean(&mut cmd);
    let _ = cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(kind: &str) -> Ask {
        Ask { home: PathBuf::new(), feed: String::new(), key: String::new(), version: "1.2.56".into(), kind: kind.into(), app: PathBuf::new() }
    }

    #[test]
    fn the_package_it_was_installed_with() {
        let on = format!("{}-{}", if cfg!(target_os = "macos") { "darwin" } else { "linux" }, std::env::consts::ARCH);
        let p = |u: &str| json!({ "url": u, "signature": "s" });
        let feed = |v: &str| json!({ "version": v, "platforms": { on.clone(): p("any"), format!("{on}-rpm"): p("rpm") } });
        let url = |v: &str, k: &str| pick(&feed(v), &ask(k)).map(|r| r.map(|r| r.url));
        assert_eq!(url("1.2.57", "rpm"), Ok(Some("rpm".into())));
        assert_eq!(url("1.2.57", "appimage"), Ok(Some("any".into())));
        assert!(url("1.2.57", "deb").is_err(), "not given an AppImage to install");
        assert_eq!(url("1.2.56", "rpm"), Ok(None));
        assert_eq!(url("1.2.9", "rpm"), Ok(None));
    }

    /// An app that is a file and one that is a folder, with all the names once used beside them.
    #[test]
    fn nothing_beside_the_app_is_touched() {
        let top = std::env::temp_dir().join(format!("updater-beside-{}", std::process::id()));
        for folder in [false, true] {
            let dir = top.join(folder.to_string());
            std::fs::create_dir_all(&dir).unwrap();
            let app = dir.join("R");
            let put = |to: &Path, what: &str| {
                if folder {
                    std::fs::create_dir(to).unwrap();
                    std::fs::write(to.join("x"), what).unwrap();
                } else {
                    std::fs::write(to, what).unwrap();
                }
            };
            let said = |p: &Path| std::fs::read_to_string(if folder { p.join("x") } else { p.into() }).unwrap();
            put(&app, "old");
            let names = [".recursion-update", ".R.new", ".R.old", ".R.back"];
            for n in names {
                std::fs::write(dir.join(n), n).unwrap();
            }
            let a = Ask { home: top.join(format!("home-{folder}")), app: app.clone(), ..ask("app") };
            assert!(replace(&a, |_| Err("no".into())).is_err() && said(&app) == "old");
            replace(&a, |to| Ok(put(to, "new"))).unwrap();
            assert_eq!(said(&app), "new");
            assert_eq!(app_back(&a.home, "1.2.9"), None, "of another version");
            assert_eq!(app_back(&a.home, &a.version), Some(app.clone()));
            assert_eq!(said(&app), "old");
            assert!(names.iter().all(|n| std::fs::read_to_string(dir.join(n)).unwrap() == *n));
            assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 5, "none of ours left");
        }
        std::fs::remove_dir_all(top).unwrap();
    }

    /// 1.2.56's own signature and key, over something else.
    #[test]
    fn what_we_did_not_sign_is_refused() {
        let key = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDYxNDg3NjA4MTI1NUVDQjcKUldTMzdGVVNDSFpJWVZEOVVBV1BDNEpXTlI1NDNnbUV2UkQwOFNZUmFBSkJkWkQxZGhvWGMzTU0K";
        let sig = "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRhdXJpIHNlY3JldCBrZXkKUlVTMzdGVVNDSFpJWWN4ZTAwYTdaRCtvZHFVQ2xoeXYrRUZvZzRUYVZ5eHBQVnB2UVFScGZPRHk2WGVaNHFzc3diUy9vVEZKVTFkVjh1OFd3bnArRGQ5dVU2cDNVY2ZOaFFjPQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxNzk4MDkwMTE5CWZpbGU6UmVjdXJzaW9uLTEuMi41Ni0xLmFhcmNoNjQucnBtCXZlcnNpb246MS4yLjU2Ck1NV0RUNGNJbDcyMWJVSU14bWJ0T21qNTY1TTJtc0pLTkUyWTRuckNjUzhKcy96cnlvM0h6L094cTMyT3RURWYwbnY1VlpmQWszdndPeG5kTSs0UURnPT0K";
        let r = Release { version: "1.2.56".into(), url: String::new(), signature: sig.into() };
        assert!(verify(b"\x7fELF and more", &r, key).is_err());
    }
}
