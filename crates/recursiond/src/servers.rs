//! Local model servers: an OpenAI-compatible endpoint (oMLX, Ollama, LM Studio, …) the built-in
//! agent (`recursion-agent`) runs on. Each is an account of kind `acp` with a `url`; its API key
//! is kept by the account id in `secrets/server-keys.json` (0600), never in accounts.json or the chat.

use serde::Serialize;
use std::time::Duration;

/// One model a server offers; `loaded` and `size` only from servers that say (oMLX).
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ServerModel {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub loaded: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
}

/// The address as kept: trimmed, without a trailing slash; only http(s).
pub fn normalize(url: &str) -> Result<String, String> {
    let u = url.trim().trim_end_matches('/').to_string();
    if !(u.starts_with("http://") || u.starts_with("https://")) || u.len() < 10 || u.contains(char::is_whitespace) {
        return Err(crate::tr!("server.err.url"));
    }
    Ok(u)
}

/// Whether two addresses are of one server (scheme, host and port), which may have the same key.
pub fn same_host(a: &str, b: &str) -> bool {
    match (reqwest::Url::parse(a.trim()), reqwest::Url::parse(b.trim())) {
        (Ok(a), Ok(b)) => a.origin() == b.origin(),
        _ => false,
    }
}

/// The models a server offers (`GET <url>/models`), each with what oMLX also tells (loaded, size).
pub async fn models(url: &str, key: Option<&str>) -> Result<Vec<ServerModel>, String> {
    let client = reqwest::Client::builder().timeout(Duration::from_secs(8)).build().map_err(|e| e.to_string())?;
    let get = |path: &str| {
        let r = client.get(format!("{url}{path}"));
        match key.filter(|k| !k.is_empty()) {
            Some(k) => r.bearer_auth(k),
            None => r,
        }
    };
    let res = get("/models").send().await.map_err(|e| {
        if e.is_timeout() {
            crate::tr!("server.err.timeout")
        } else if e.is_connect() {
            crate::tr!("server.err.down")
        } else {
            crate::tr!("server.err.unreachable", error = short(&e.to_string()))
        }
    })?;
    if res.status() == reqwest::StatusCode::UNAUTHORIZED || res.status() == reqwest::StatusCode::FORBIDDEN {
        return Err(crate::tr!("server.err.key"));
    }
    if !res.status().is_success() {
        return Err(crate::tr!("server.err.status", code = res.status().as_u16()));
    }
    let v: serde_json::Value = res.json().await.map_err(|_| crate::tr!("server.err.notOpenai"))?;
    let mut list = parse_models(&v).ok_or_else(|| crate::tr!("server.err.notOpenai"))?;
    // oMLX: which are in memory, and how big.
    if let Ok(r) = get("/models/status").send().await {
        if let Ok(s) = r.json::<serde_json::Value>().await {
            apply_status(&mut list, &s);
        }
    }
    Ok(list)
}

/// What oMLX says of each model: loaded, its size in memory, and leaves out what can't chat
/// (speech, embeddings, MarkItDown).
fn apply_status(list: &mut Vec<ServerModel>, s: &serde_json::Value) {
    let mut drop = vec![];
    for m in s["models"].as_array().into_iter().flatten() {
        let Some(id) = m["id"].as_str() else { continue };
        if m["model_type"].as_str().is_some_and(|t| t != "llm" && t != "vlm") {
            drop.push(id.to_string());
            continue;
        }
        if let Some(x) = list.iter_mut().find(|x| x.id == id) {
            x.loaded = m["loaded"].as_bool();
            x.size = m["resident_estimated_size"].as_u64().or(m["estimated_size"].as_u64());
        }
    }
    list.retain(|x| !drop.contains(&x.id));
}

fn parse_models(v: &serde_json::Value) -> Option<Vec<ServerModel>> {
    let data = v["data"].as_array()?;
    let mut list: Vec<ServerModel> = data.iter().filter_map(|m| m["id"].as_str()).map(|id| ServerModel { id: id.to_string(), loaded: None, size: None }).collect();
    list.sort_by(|a, b| a.id.to_lowercase().cmp(&b.id.to_lowercase()));
    Some(list)
}

fn short(e: &str) -> String {
    e.chars().take(160).collect()
}

// The keys, in one file only the person can read (0600, in a 0700 folder), the way Codex and
// OpenCode keep theirs: not the keychain, which asks again after every update of an app signed
// ad hoc, and holds the agent up until someone answers.
fn keys_path() -> std::path::PathBuf {
    #[cfg(test)]
    {
        std::env::temp_dir().join(format!("recursion-test-keys-{}", std::process::id())).join("server-keys.json")
    }
    #[cfg(not(test))]
    {
        crate::home().join("secrets").join("server-keys.json")
    }
}

static KEYS_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

type Keys = std::collections::BTreeMap<String, String>;

/// None there is none kept; one that can't be read or understood is trouble, not an empty one:
/// written back as empty it would lose every key.
fn read_keys() -> Result<Keys, String> {
    match std::fs::read(keys_path()) {
        Ok(b) => serde_json::from_slice(&b).map_err(|e| e.to_string()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Keys::new()),
        Err(e) => Err(e.to_string()),
    }
}

fn write_keys(keys: &Keys) -> Result<(), String> {
    let path = keys_path();
    let dir = path.parent().unwrap();
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
        let tmp = path.with_extension("tmp");
        let _ = std::fs::remove_file(&tmp);
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp).map_err(|e| e.to_string())?;
        std::io::Write::write_all(&mut f, &serde_json::to_vec_pretty(keys).unwrap_or_default()).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &path).map_err(|e| e.to_string())
    }
    #[cfg(not(unix))]
    {
        std::fs::write(&path, serde_json::to_vec_pretty(keys).unwrap_or_default()).map_err(|e| e.to_string())
    }
}

/// A key is kept under its account and the host it was given for, so that whatever happens to
/// the one file or the other it is never read for another host.
fn slot(account: &str, url: &str) -> String {
    format!("{account}@{}", reqwest::Url::parse(url.trim()).map(|u| u.origin().ascii_serialization()).unwrap_or_default())
}

fn change_keys(f: impl FnOnce(&mut Keys)) -> Result<(), String> {
    let _g = KEYS_LOCK.lock().unwrap();
    let was = read_keys().map_err(|e| crate::tr!("server.err.keyFile", error = e))?;
    let mut keys = was.clone();
    f(&mut keys);
    if keys == was {
        return Ok(());
    }
    write_keys(&keys).map_err(|e| crate::tr!("server.err.keyFile", error = e))
}

pub fn key_set(account: &str, url: &str, key: &str) -> Result<(), String> {
    change_keys(|k| {
        k.insert(slot(account, url), key.to_string());
    })
}

/// The account's key for `url`, which is its own address.
pub fn key_get(account: &str, url: &str) -> Option<String> {
    let _g = KEYS_LOCK.lock().unwrap();
    let mut keys = read_keys().ok()?;
    keys.remove(&slot(account, url)).or_else(|| keys.remove(account))
}

/// A key kept before they said their host is of `url`, the address the account has now.
pub fn key_bind(account: &str, url: &str) -> Result<(), String> {
    change_keys(|k| {
        if let Some(key) = k.remove(account) {
            k.entry(slot(account, url)).or_insert(key);
        }
    })
}

/// The file of keys as it is, set aside under another name to be put back by a rename alone: that
/// takes no room, and so works too when the disk is full. None without a file.
pub fn set_aside() -> Result<Option<std::path::PathBuf>, String> {
    let _g = KEYS_LOCK.lock().unwrap();
    let (path, aside) = (keys_path(), keys_path().with_extension("was"));
    let there = |p: &std::path::Path| p.try_exists().map_err(|e| crate::tr!("server.err.keyFile", error = e));
    // Left by one that couldn't be put back: now, or nothing is changed and it stays.
    if there(&aside)? {
        back(&aside, &path).map_err(|e| crate::tr!("server.err.keyFile", error = e))?;
    }
    if !there(&path)? {
        return Ok(None);
    }
    // The same file twice: a change writes a new one in place of the first.
    std::fs::hard_link(&path, &aside).or_else(|_| std::fs::copy(&path, &aside).map(drop)).map_err(|e| crate::tr!("server.err.keyFile", error = e))?;
    Ok(Some(aside))
}

/// With nothing changed the two are one file, and a rename of one to the other leaves both: the
/// name set aside goes, or the next time it would be copied onto itself, which empties it.
fn back(aside: &std::path::Path, path: &std::path::Path) -> std::io::Result<()> {
    std::fs::rename(aside, path)?;
    match std::fs::remove_file(aside) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

pub fn put_back(aside: Option<std::path::PathBuf>) -> Result<(), String> {
    let _g = KEYS_LOCK.lock().unwrap();
    match aside {
        Some(a) => back(&a, &keys_path()).map_err(|e| e.to_string()),
        None => match std::fs::remove_file(keys_path()) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        },
    }
}

/// The account's keys but the one for `url`; all of them without one.
pub fn key_del(account: &str, but: Option<&str>) -> Result<(), String> {
    let (own, but) = (format!("{account}@"), but.map(|u| slot(account, u)));
    change_keys(|k| k.retain(|s, _| s != account && !s.starts_with(&own) || but.as_ref() == Some(s)))
}

/// The tests share one file of keys: one at a time.
#[cfg(test)]
pub static KEYS_TEST: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_kept_trimmed_and_only_http() {
        assert_eq!(normalize(" http://10.0.0.2:6969/v1/ ").unwrap(), "http://10.0.0.2:6969/v1");
        assert!(normalize("ftp://x/v1").is_err());
        assert!(normalize("localhost:11434").is_err());
    }

    #[test]
    fn a_server_is_its_scheme_host_and_port() {
        assert!(same_host("http://A:80/v1", "http://a/v2"));
        assert!(!same_host("http://a/v1", "https://a/v1") && !same_host("http://a:1", "http://a:2") && !same_host("http://a", "http://a.b"));
        assert!(!same_host("http://a@b/v1", "http://a/v1") && !same_host("", ""));
    }

    #[test]
    fn models_come_from_the_openai_list_sorted() {
        let v = serde_json::json!({ "object": "list", "data": [{ "id": "qwen3.6" }, { "id": "Gemma-4" }, { "nope": 1 }] });
        let l = parse_models(&v).unwrap();
        assert_eq!(l.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["Gemma-4", "qwen3.6"]);
        assert!(parse_models(&serde_json::json!({ "error": "x" })).is_none());
    }

    #[test]
    fn only_models_that_chat_are_offered() {
        let mut l = parse_models(&serde_json::json!({ "data": [{ "id": "qwen" }, { "id": "tts" }, { "id": "MarkItDown" }, { "id": "plain" }] })).unwrap();
        let s = serde_json::json!({ "models": [
            { "id": "qwen", "model_type": "vlm", "loaded": true, "estimated_size": 32, "resident_estimated_size": 20 },
            { "id": "tts", "model_type": "audio_tts" },
            { "id": "MarkItDown", "model_type": "markitdown", "loaded": true },
        ] });
        apply_status(&mut l, &s);
        assert_eq!(l.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["plain", "qwen"]);
        assert_eq!(l[1].size, Some(20));
    }

    #[test]
    fn keys_are_kept_where_only_the_person_reads_them() {
        let _one = KEYS_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let (a, b) = ("http://a/v1", "http://b/v1");
        key_set("a1", a, "k1").unwrap();
        key_set("a2", a, "k2").unwrap();
        assert_eq!(key_get("a1", "http://a:80/v2").as_deref(), Some("k1"));
        assert_eq!(key_get("a1", b), None, "another host's");
        key_set("a1", b, "k3").unwrap();
        key_del("a1", Some(b)).unwrap();
        assert_eq!((key_get("a1", a), key_get("a1", b).as_deref()), (None, Some("k3")));
        key_del("a1", None).unwrap();
        assert_eq!(key_get("a1", b), None);
        assert_eq!(key_get("a2", a).as_deref(), Some("k2"));
        // One kept before they said their host.
        change_keys(|k| drop(k.insert("old".into(), "k".into()))).unwrap();
        assert_eq!(key_get("old", a).as_deref(), Some("k"));
        key_bind("old", a).unwrap();
        assert_eq!((key_get("old", a).as_deref(), key_get("old", b)), (Some("k"), None));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(keys_path()).unwrap().permissions().mode() & 0o777, 0o600);
            assert_eq!(std::fs::metadata(keys_path().parent().unwrap()).unwrap().permissions().mode() & 0o777, 0o700);
        }
        // Put back as they were.
        let was = set_aside().unwrap();
        key_set("old", a, "new").unwrap();
        key_del("a2", None).unwrap();
        put_back(was).unwrap();
        assert_eq!((key_get("old", a).as_deref(), key_get("a2", a).as_deref()), (Some("k"), Some("k2")));
        assert!(!keys_path().with_extension("was").exists());
        // Nothing was changed: still there, and after the next time too, however that one ended.
        for left in [false, true] {
            let was = set_aside().unwrap();
            if !left {
                put_back(was).unwrap();
                assert!(!keys_path().with_extension("was").exists());
            }
        }
        put_back(set_aside().unwrap()).unwrap();
        assert_eq!(key_get("a2", a).as_deref(), Some("k2"));
        // One that couldn't be put back then is put back before the next change.
        set_aside().unwrap();
        key_del("a2", None).unwrap();
        let was = set_aside().unwrap();
        assert_eq!(key_get("a2", a).as_deref(), Some("k2"));
        put_back(was).unwrap();
        // Not understood: said, and left as it is.
        std::fs::write(keys_path(), "{ broken").unwrap();
        assert!(key_set("a3", a, "k").is_err() && key_del("a2", None).is_err() && key_bind("a2", a).is_err());
        assert_eq!(std::fs::read_to_string(keys_path()).unwrap(), "{ broken");
        let _ = std::fs::remove_dir_all(keys_path().parent().unwrap());
    }

    #[tokio::test]
    async fn a_server_lists_its_models_and_a_wrong_key_says_so() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/v1", l.local_addr().unwrap());
        tokio::spawn(async move {
            loop {
                let (mut s, _) = l.accept().await.unwrap();
                let mut b = [0u8; 2048];
                let n = s.read(&mut b).await.unwrap();
                let req = String::from_utf8_lossy(&b[..n]).to_lowercase();
                let (code, body) = if !req.contains("authorization: bearer good") {
                    ("401 Unauthorized", "{}".to_string())
                } else if req.starts_with("get /v1/models/status") {
                    ("200 OK", r#"{"models":[{"id":"big","loaded":true,"estimated_size":20}]}"#.to_string())
                } else {
                    ("200 OK", r#"{"data":[{"id":"big"},{"id":"small"}]}"#.to_string())
                };
                let _ = s.write_all(format!("HTTP/1.1 {code}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len()).as_bytes()).await;
            }
        });
        let m = models(&url, Some("good")).await.unwrap();
        assert_eq!(m[0], ServerModel { id: "big".into(), loaded: Some(true), size: Some(20) });
        assert_eq!(m[1].loaded, None);
        assert!(models(&url, Some("bad")).await.is_err());
        assert!(models("http://127.0.0.1:9/v1", None).await.is_err());
    }
}
