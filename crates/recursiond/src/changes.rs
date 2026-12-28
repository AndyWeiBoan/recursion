//! What an agent changed in the project in one turn, to look over like a diff in VS Code: each
//! file as it was before the turn's first edit of it, and as it is at the turn's end. Kept in
//! `~/.recursion/changes/<chat>/<id>.json.zst`; the chat shows a card (`Body::Changes`) with each file's
//! lines added and removed, which opens the two sides.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Files past this size aren't kept (a diff of them would be no use to read anyway).
const FILE_MAX: u64 = 2_000_000;

/// One file in a card: where (from the project folder) and how many lines added and removed.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Changed {
    pub path: String,
    pub add: u32,
    pub del: u32,
    /// New in this turn, or deleted in it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub new: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub gone: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Side {
    path: String,
    before: String,
    after: String,
}

fn dir(chat: &str) -> PathBuf {
    crate::home().join("changes").join(chat)
}

/// A file as it is now: its text, or None when it isn't there (or too big, or not text).
pub fn read(p: &Path) -> Option<String> {
    let m = std::fs::metadata(p).ok()?;
    if !m.is_file() || m.len() > FILE_MAX {
        return None;
    }
    std::fs::read_to_string(p).ok()
}

/// A file's text before a patch, from its text after it and the patch's hunks (`@@ -a,b +c,d @@`,
/// as Codex reports an edit). None when the hunks' new lines aren't there: not applied yet.
pub fn unapply(now: &str, diff: &str) -> Option<String> {
    let mut hunks: Vec<(usize, Vec<&str>, Vec<&str>)> = vec![];
    for line in diff.lines() {
        if let Some(h) = line.strip_prefix("@@ ") {
            let start = h.split_whitespace().find_map(|t| t.strip_prefix('+')).and_then(|t| t.split(',').next()?.parse::<usize>().ok()).unwrap_or(1);
            hunks.push((start, vec![], vec![]));
        } else if let Some((_, old, new)) = hunks.last_mut() {
            match line.split_at_checked(1).unwrap_or((" ", "")) {
                (" ", l) => {
                    old.push(l);
                    new.push(l);
                }
                ("-", l) => old.push(l),
                ("+", l) => new.push(l),
                _ => {}
            }
        }
    }
    if hunks.is_empty() {
        return None;
    }
    let lines: Vec<&str> = now.split_inclusive('\n').collect();
    let bare = |l: &str| l.trim_end_matches('\n').trim_end_matches('\r').to_string();
    let fits = |at: usize, new: &[&str]| at + new.len() <= lines.len() && new.iter().enumerate().all(|(i, n)| bare(lines[at + i]) == n.trim_end_matches('\r'));
    let mut out = String::new();
    let mut at = 0;
    for (start, old, new) in hunks {
        // Where the hunk says, else the nearest place after the last hunk where its lines are.
        let want = if new.is_empty() { start } else { start.saturating_sub(1) }.max(at);
        let place = if fits(want, &new) { want } else { (at..=lines.len()).find(|&i| fits(i, &new))? };
        out.extend(lines[at..place].iter().copied());
        for l in old {
            out.push_str(l);
            out.push('\n');
        }
        at = place + new.len();
    }
    out.extend(lines[at..].iter().copied());
    // The last old line had no newline when the file ends without one after it.
    if at == lines.len() && !now.is_empty() && !now.ends_with('\n') && out.ends_with('\n') {
        out.pop();
    }
    Some(out)
}

/// A file's path without links in its folders; it may be gone.
pub fn real(p: &Path) -> PathBuf {
    let dir = p.parent().and_then(|d| d.canonicalize().ok());
    dir.zip(p.file_name()).map_or(p.to_path_buf(), |(d, n)| d.join(n))
}

/// Lines added and removed between two texts.
fn count(before: &str, after: &str) -> (u32, u32) {
    // Two big files with little in common could take minutes to compare well.
    let d = similar::TextDiff::configure().timeout(std::time::Duration::from_millis(300)).diff_lines(before, after);
    let (mut add, mut del) = (0, 0);
    for c in d.iter_all_changes() {
        match c.tag() {
            similar::ChangeTag::Insert => add += 1,
            similar::ChangeTag::Delete => del += 1,
            similar::ChangeTag::Equal => {}
        }
    }
    (add, del)
}

/// Keep a turn's changes: `before`, each file (absolute) as it was before its first edit (None:
/// it wasn't there); `roots`: the folders its path is shown from, the first it is in. Returns the id and the card's files, or None when nothing really changed.
pub fn record(chat: &str, roots: &[String], before: BTreeMap<String, Option<String>>) -> Option<(String, Vec<Changed>)> {
    let mut sides = vec![];
    let mut files = vec![];
    let tops: Vec<PathBuf> = roots.iter().flat_map(|r| [PathBuf::from(r), Path::new(r).canonicalize().unwrap_or(r.into())]).collect();
    for (abs, old) in before {
        let now = read(Path::new(&abs));
        if now == old {
            continue;
        }
        let path = tops.iter().find_map(|t| Path::new(&abs).strip_prefix(t).ok().map(Path::to_path_buf).or_else(|| real(Path::new(&abs)).strip_prefix(t).ok().map(Path::to_path_buf))).map_or(abs.clone(), |p| p.to_string_lossy().to_string());
        let (b, a) = (old.clone().unwrap_or_default(), now.clone().unwrap_or_default());
        let (add, del) = count(&b, &a);
        files.push(Changed { path: path.clone(), add, del, new: old.is_none(), gone: now.is_none() });
        sides.push(Side { path, before: b, after: a });
    }
    if files.is_empty() {
        return None;
    }
    // By the path shown: some come by their real path, some by a link.
    files.sort_by(|a: &Changed, b| a.path.cmp(&b.path));
    sides.sort_by(|a: &Side, b| a.path.cmp(&b.path));
    let id = crate::model::new_id();
    let d = dir(chat);
    std::fs::create_dir_all(&d).ok()?;
    std::fs::write(d.join(format!("{id}.json.zst")), zstd::encode_all(&serde_json::to_vec(&sides).ok()?[..], 3).ok()?).ok()?;
    Some((id, files))
}

/// A card's two sides, each file before and after.
pub fn load(chat: &str, id: &str) -> Result<serde_json::Value, String> {
    if id.contains('/') || id.contains("..") {
        return Err("no such changes".into());
    }
    // Those of before aren't packed.
    let packed = std::fs::read(dir(chat).join(format!("{id}.json.zst"))).and_then(|b| zstd::decode_all(&b[..]));
    let s = packed.or_else(|_| std::fs::read(dir(chat).join(format!("{id}.json")))).map_err(|_| crate::tr!("changes.gone"))?;
    serde_json::from_slice(&s).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_changes_card_is_saved_and_read_back() {
        // Its fields sit flattened beside the message's own: none may share a name with them.
        let mut m: crate::workspace::Message = serde_json::from_value(serde_json::json!({ "id": "m1", "ts": 1, "from": "a", "seq": 3, "streaming": false, "kind": "text", "text": "" })).unwrap();
        m.body = crate::workspace::Body::Changes { changes: "c1".into(), changed: vec![Changed { path: "a.rs".into(), add: 1, del: 2, new: false, gone: false }] };
        let v = serde_json::to_value(&m).unwrap();
        assert_eq!((v["id"].as_str(), v["changes"].as_str()), (Some("m1"), Some("c1")));
        let back: crate::workspace::Message = serde_json::from_value(v).unwrap();
        assert_eq!(back.id, "m1");
        assert!(matches!(back.body, crate::workspace::Body::Changes { ref changed, .. } if changed[0].del == 2));
    }

    #[test]
    fn a_patch_is_taken_back_off_a_file() {
        let diff = "@@ -2,3 +2,3 @@\n two\n-three\n+3\n four\n@@ -6,2 +6,3 @@\n six\n+six and a half\n seven\n";
        let before = "one\ntwo\nthree\nfour\nfive\nsix\nseven\n";
        let after = "one\ntwo\n3\nfour\nfive\nsix\nsix and a half\nseven\n";
        assert_eq!(unapply(after, diff).as_deref(), Some(before));
        // Not applied yet: its new lines aren't there.
        assert_eq!(unapply(before, diff), None);
        // Lines moved since the hunk was made: found further on.
        assert_eq!(unapply(&format!("zero\n{after}"), diff).as_deref(), Some(format!("zero\n{before}").as_str()));
        // A line added at the very end of a file with no last newline.
        assert_eq!(unapply("a\nb", "@@ -1 +1,2 @@\n-a\n+a\n+b\n\\ No newline at end of file\n").as_deref(), Some("a"));
    }

    #[test]
    fn a_turns_changes_are_counted_and_kept() {
        let root = std::env::temp_dir().join(format!("recursiond-changes-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let a = root.join("a.rs");
        std::fs::write(&a, "one\ntwo\nthree\n").unwrap();
        let b = root.join("b.rs");
        let same = root.join("same.rs");
        std::fs::write(&same, "x\n").unwrap();
        let mut before = BTreeMap::new();
        before.insert(a.to_string_lossy().to_string(), read(&a));
        before.insert(b.to_string_lossy().to_string(), None);
        before.insert(same.to_string_lossy().to_string(), read(&same));
        std::fs::write(&a, "one\n2\nthree\nfour\n").unwrap();
        std::fs::write(&b, "new\n").unwrap();
        let chat = format!("test-{}", std::process::id());
        let (id, files) = record(&chat, &[root.to_string_lossy().to_string()], before).unwrap();
        assert_eq!(files.len(), 2, "unchanged left out");
        assert_eq!((files[0].path.as_str(), files[0].add, files[0].del), ("a.rs", 2, 1));
        assert!(files[1].new);
        let sides = load(&chat, &id).unwrap();
        assert_eq!(sides[0]["before"], "one\ntwo\nthree\n");
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(dir(&chat));
    }
}
