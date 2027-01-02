//! Project files for the chat box's 📎: the list to pick from, and a file's content for the
//! viewer panel. Only files inside the session's folder; paths are relative to it.

use std::path::{Component, Path, PathBuf};

/// Folders macOS asks the human about before a program may look in them (none elsewhere). A chat in
/// Home has the whole home folder as its project: going through it for a list would bring up one
/// question after another that no agent has a use for.
pub fn asked_about(home: &Path) -> Vec<PathBuf> {
    if !cfg!(target_os = "macos") {
        return vec![];
    }
    ["Library", "Desktop", "Documents", "Downloads", "Movies", "Music", "Pictures"].map(|d| home.join(d)).into()
}

/// A path as an agent working in `dir` (its own copy of the project, inside it) names it, from the
/// project's folder `home`: the copy's file when it is there.
pub fn from_copy(home: &str, dir: &str, path: &str) -> String {
    if home == dir || Path::new(path).is_absolute() {
        return path.to_string();
    }
    match Path::new(dir).strip_prefix(home) {
        Ok(rel) if Path::new(dir).join(path).exists() => rel.join(path).to_string_lossy().to_string(),
        _ => path.to_string(),
    }
}

/// A file inside `cwd`, or None when `rel` would leave it (absolute, `..`, or a link out).
pub fn resolve(cwd: &str, rel: &str) -> Option<PathBuf> {
    let p = Path::new(rel);
    if p.is_absolute() || p.components().any(|c| matches!(c, Component::ParentDir)) {
        return None;
    }
    let root = std::fs::canonicalize(cwd).ok()?;
    let full = std::fs::canonicalize(root.join(p)).ok()?;
    full.starts_with(&root).then_some(full)
}

/// A picture the models can look at (what an attached image may be).
pub fn is_image(path: &str) -> bool {
    matches!(image_type(Path::new(path)), Some("image/png" | "image/jpeg" | "image/gif" | "image/webp"))
}

/// What a file is, for a page that plays or shows it (`/file`).
pub fn media_type(path: &Path) -> &'static str {
    if let Some(t) = image_type(path) {
        return t;
    }
    match path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).as_deref() {
        Some("mp4" | "m4v") => "video/mp4",
        Some("webm") => "video/webm",
        Some("mov") => "video/quicktime",
        Some("ogv") => "video/ogg",
        Some("mp3") => "audio/mpeg",
        Some("m4a") => "audio/mp4",
        Some("aac") => "audio/aac",
        Some("flac") => "audio/flac",
        Some("wav") => "audio/wav",
        Some("ogg" | "oga" | "opus") => "audio/ogg",
        // Read in a browser's tab; a page (HTML) never is, it would run as the daemon's own.
        Some("txt" | "md" | "log" | "csv" | "json") => "text/plain; charset=utf-8",
        Some("pdf") => "application/pdf",
        _ => "application/octet-stream",
    }
}

/// Content-Disposition for a file to be downloaded by its own name, whatever is in it.
pub fn attachment(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let said: String = name.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    format!("attachment; filename*=UTF-8''{said}")
}

/// The most a file sent from a browser holds (`MOST` in the window's page.rs).
pub const MAX_UPLOAD: u64 = 200 * 1024 * 1024;

/// The name a file sent from elsewhere is kept by: never a path, hidden, or one that reads as another
/// than it is, and no longer than a file system takes.
pub fn kept_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let turns = |c: char| matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    let clean: String = last.chars().filter(|c| !turns(*c)).map(|c| if c.is_control() || "<>:\"|?*".contains(c) { '-' } else { c }).collect();
    let clean = clean.trim().trim_start_matches(['.', ' ']).trim_end_matches(['.', ' ']);
    if clean.is_empty() {
        return "file".into();
    }
    // What it ends in says what it is: that stays.
    let (stem, end) = clean.rsplit_once('.').filter(|(s, e)| !s.is_empty() && e.len() <= 16).map_or((clean, String::new()), |(s, e)| (s, format!(".{e}")));
    let mut cut = stem.len().min(200 - end.len());
    while !stem.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}{end}", &stem[..cut])
}

/// Keeps what comes as a file in a folder of its own under `dir`, by its name made safe. None: it is
/// larger than `most`; then, and when it breaks off, nothing is left of it.
pub async fn keep<B: AsRef<[u8]>, E: std::fmt::Display>(dir: &Path, name: &str, mut from: impl futures_util::Stream<Item = Result<B, E>> + Unpin, most: u64) -> Result<Option<PathBuf>, String> {
    use futures_util::StreamExt;
    use std::io::Write;
    let own = dir.join(crate::model::new_id());
    std::fs::create_dir_all(&own).map_err(|e| e.to_string())?;
    let to = own.join(kept_name(name));
    let all = async {
        let mut f = std::fs::File::create_new(&to).map_err(|e| e.to_string())?;
        let mut had = 0;
        while let Some(b) = from.next().await {
            let b = b.map_err(|e| e.to_string())?;
            had += b.as_ref().len() as u64;
            if had > most {
                return Ok(false);
            }
            f.write_all(b.as_ref()).map_err(|e| e.to_string())?;
        }
        Ok::<_, String>(true)
    }
    .await;
    if !matches!(all, Ok(true)) {
        let _ = std::fs::remove_dir_all(&own);
    }
    Ok(all?.then_some(to))
}

/// A Range header (`bytes=a-b`, `bytes=a-`, `bytes=-n`) as the first and last byte of a file of
/// `len` bytes; None when it asks for nothing in it. Only one range: players ask for one.
pub fn byte_range(header: &str, len: u64) -> Option<(u64, u64)> {
    let spec = header.trim().strip_prefix("bytes=")?.split(',').next()?.trim();
    let (a, b) = spec.split_once('-')?;
    let (start, end) = match (a.trim(), b.trim()) {
        ("", n) => {
            let n: u64 = n.parse().ok()?;
            (len.checked_sub(n.min(len))?, len.checked_sub(1)?)
        }
        (a, "") => (a.parse().ok()?, len.checked_sub(1)?),
        (a, b) => (a.parse().ok()?, b.parse::<u64>().ok()?.min(len.checked_sub(1)?)),
    };
    (start <= end && start < len).then_some((start, end))
}

pub fn image_type(path: &Path) -> Option<&'static str> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        "svg" => Some("image/svg+xml"),
        "ico" => Some("image/x-icon"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_sent_here_keeps_only_a_name() {
        for (said, kept) in [
            ("報告 1.pdf", "報告 1.pdf"), ("../../etc/passwd", "passwd"), ("..\\..\\a.txt", "a.txt"), ("/abs/b.txt", "b.txt"), ("..", "file"), ("", "file"), ("x/", "file"),
            (".bashrc", "bashrc"), (". .ssh", "ssh"), ("a\0b\n.txt", "a-b-.txt"), ("photo\u{202e}gnp.exe", "photognp.exe"), ("a:b?.md", "a-b-.md"),
        ] {
            assert_eq!(kept_name(said), kept, "{said:?}");
        }
        let long = kept_name(&format!("{}.tar", "長".repeat(300)));
        assert!(long.len() <= 200 && long.ends_with("長.tar"));
        assert_eq!(attachment(Path::new("/x/報 a\".txt")), "attachment; filename*=UTF-8''%E5%A0%B1%20a%22.txt");
    }

    #[tokio::test]
    async fn a_file_sent_here_stays_in_its_folder_and_within_its_size() {
        let dir = std::env::temp_dir().join(format!("rq-sent-{}", crate::model::new_id()));
        let parts = |all: &[&str]| futures_util::stream::iter(all.iter().map(|s| Ok::<_, String>(s.as_bytes().to_vec())).collect::<Vec<_>>());
        let a = keep(&dir, "../../a.txt", parts(&["ab", "cd"]), 4).await.unwrap().unwrap();
        let b = keep(&dir, "a.txt", parts(&[]), 4).await.unwrap().unwrap();
        assert!(a.starts_with(&dir) && a.ends_with("a.txt") && a != b, "two of a name stand apart");
        assert_eq!((std::fs::read(&a).unwrap(), std::fs::read(&b).unwrap().len()), (b"abcd".to_vec(), 0));
        assert_eq!(keep(&dir, "big", parts(&["abc", "de"]), 4).await, Ok(None));
        let broken = futures_util::stream::iter([Ok(b"ab".to_vec()), Err("cut off".to_string())]);
        assert_eq!(keep(&dir, "broken", broken, 4).await, Err("cut off".into()));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2, "nothing is left of those");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn stays_inside_the_project() {
        let dir = std::env::temp_dir().join(format!("rc-files-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/a.rs"), "fn a() {}").unwrap();
        let cwd = dir.to_string_lossy().to_string();
        assert!(resolve(&cwd, "src/a.rs").is_some());
        assert!(resolve(&cwd, "../etc/passwd").is_none());
        assert!(resolve(&cwd, "/etc/passwd").is_none());
        assert!(resolve(&cwd, "src/missing.rs").is_none());
        std::fs::remove_dir_all(dir).ok();
    }
}

#[cfg(test)]
mod range_tests {
    #[test]
    fn ranges_as_players_ask() {
        assert_eq!(super::byte_range("bytes=0-", 1000), Some((0, 999)));
        assert_eq!(super::byte_range("bytes=100-199", 1000), Some((100, 199)));
        assert_eq!(super::byte_range("bytes=900-5000", 1000), Some((900, 999)));
        assert_eq!(super::byte_range("bytes=-100", 1000), Some((900, 999)));
        assert_eq!(super::byte_range("bytes=1000-", 1000), None, "past the end");
        assert_eq!(super::byte_range("bytes=5-2", 1000), None);
        assert_eq!(super::byte_range("items=0-1", 1000), None);
        assert_eq!(super::media_type(std::path::Path::new("a/demo.MP4")), "video/mp4");
    }
}
