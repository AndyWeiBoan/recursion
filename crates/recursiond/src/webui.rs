//! Opening this daemon's Recursion from a browser on another computer: where it listens
//! (`~/.recursion/listen.json`, e.g. `{"bind": "0.0.0.0", "port": 7300}`), a token that stays the
//! same across restarts while it listens beyond this computer (so its address keeps working), and the
//! built UI, embedded at build time (build.rs), served at `/`.
use axum::http::{header, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use std::net::IpAddr;

include!(concat!(env!("OUT_DIR"), "/ui.rs"));

/// Where to listen: `RECURSION_BIND` / `RECURSION_PORT`, else listen.json, else this computer only
/// on a free port.
pub fn listen() -> (IpAddr, u16) {
    #[derive(serde::Deserialize, Default)]
    struct Conf {
        bind: Option<String>,
        port: Option<u16>,
    }
    let conf: Conf = std::fs::read(crate::home().join("listen.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let bind = std::env::var("RECURSION_BIND").ok().or(conf.bind).and_then(|b| b.parse().ok()).unwrap_or(IpAddr::from([127, 0, 0, 1]));
    let port = std::env::var("RECURSION_PORT").ok().and_then(|p| p.parse().ok()).or(conf.port).unwrap_or(0);
    (bind, port)
}

/// The token: a new one each start, unless it listens beyond this computer: then the one kept in
/// `secrets/web-token` (0600), made the first time.
pub fn token(bind: IpAddr) -> String {
    let fresh = || -> String {
        use rand::Rng;
        rand::thread_rng().sample_iter(&rand::distributions::Alphanumeric).take(32).map(char::from).collect()
    };
    if bind.is_loopback() {
        return fresh();
    }
    let path = crate::home().join("secrets").join("web-token");
    if let Ok(t) = std::fs::read_to_string(&path) {
        let t = t.trim().to_string();
        if t.len() >= 24 {
            return t;
        }
    }
    let t = fresh();
    let _ = std::fs::create_dir_all(path.parent().unwrap());
    if std::fs::write(&path, &t).is_ok() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        }
    }
    t
}

/// Compares tokens in time that doesn't depend on where they differ.
pub fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

fn mime(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "otf" => "font/otf",
        "ttf" => "font/ttf",
        "wasm" => "application/wasm",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

include!(concat!(env!("OUT_DIR"), "/window.rs"));

fn accepts_gzip(headers: &axum::http::HeaderMap) -> bool {
    headers.get_all(header::ACCEPT_ENCODING).iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(',')).any(|item| {
        let mut parts = item.split(';');
        parts.next().unwrap().trim().eq_ignore_ascii_case("gzip")
            && parts.all(|p| p.trim().strip_prefix("q=").and_then(|q| q.parse::<f32>().ok()).is_some_and(|q| q > 0.0))
    })
}

fn window(path: &str, headers: &axum::http::HeaderMap) -> Response {
    let path = if path.is_empty() { "index.html" } else { path };
    let Some((_, body)) = WINDOW_FILES.iter().find(|(p, _)| *p == path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let hashed = path.rsplit_once('.').and_then(|(stem, _)| stem.rsplit_once('-'))
        .is_some_and(|(_, hash)| hash.len() == 12 && hash.bytes().all(|b| b.is_ascii_hexdigit()));
    let cache = if hashed { "public, max-age=31536000, immutable" } else { "no-cache" };
    let meta = [(header::CONTENT_TYPE, mime(path)), (header::CACHE_CONTROL, cache),
        (header::VARY, "Accept-Encoding"), (header::REFERRER_POLICY, "no-referrer")];
    if accepts_gzip(headers) {
        return (meta, [(header::CONTENT_ENCODING, "gzip")], *body).into_response();
    }
    use std::io::Read;
    let mut plain = Vec::new();
    if flate2::read::GzDecoder::new(*body).read_to_end(&mut plain).is_err() {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    (meta, plain).into_response()
}

/// The UI's files; any other path without a file extension is the page itself.
pub async fn serve(axum::extract::State(app): axum::extract::State<std::sync::Arc<crate::App>>, uri: Uri, headers: axum::http::HeaderMap) -> Response {
    if uri.path() == "/w/auth" {
        let key = headers.get(header::AUTHORIZATION).and_then(|h| h.to_str().ok()).and_then(|h| h.strip_prefix("Bearer "));
        let status = if key.is_some_and(|k| same(k, &app.token)) { StatusCode::NO_CONTENT } else { StatusCode::UNAUTHORIZED };
        return (status, [(header::CACHE_CONTROL, "no-store")]).into_response();
    }
    if uri.path() == "/w" {
        // What its page asks for is by names beside it. The token stays in the address.
        let to = uri.query().map_or("/w/".into(), |q| format!("/w/?{q}"));
        return (StatusCode::TEMPORARY_REDIRECT, [(header::LOCATION, to)]).into_response();
    }
    if let Some(path) = uri.path().strip_prefix("/w/") {
        return window(path, &headers);
    }
    let path = uri.path().trim_start_matches('/');
    let path = if path.is_empty() { "index.html" } else { path };
    let file = UI_FILES.iter().find(|(p, _)| *p == path).or_else(|| (!path.rsplit('/').next().unwrap_or("").contains('.')).then(|| UI_FILES.iter().find(|(p, _)| *p == "index.html")).flatten());
    match file {
        Some((p, body)) => {
            let cache = if *p == "index.html" { "no-cache" } else { "public, max-age=31536000, immutable" };
            ([(header::CONTENT_TYPE, mime(p)), (header::CACHE_CONTROL, cache)], *body).into_response()
        }
        None if UI_FILES.is_empty() => (StatusCode::NOT_FOUND, "This recursiond was built without the UI").into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_gzip_is_negotiated() {
        let mut h = axum::http::HeaderMap::new();
        assert!(!accepts_gzip(&h));
        for (value, want) in [("br, gzip", true), ("gzip;q=0, br", false), ("GZip; q=0.5", true), ("br", false)] {
            h.insert(header::ACCEPT_ENCODING, value.parse().unwrap());
            assert_eq!(accepts_gzip(&h), want);
        }
    }

    #[test]
    fn window_assets_do_not_fall_through_to_the_other_ui() {
        let mut h = axum::http::HeaderMap::new();
        assert_eq!(window("absent.js", &h).status(), StatusCode::NOT_FOUND);
        if WINDOW_FILES.is_empty() {
            assert_eq!(window("", &h).status(), StatusCode::NOT_FOUND);
            return;
        }
        let plain = window("", &h);
        assert_eq!(plain.status(), StatusCode::OK);
        assert!(!plain.headers().contains_key(header::CONTENT_ENCODING));
        assert_eq!(plain.headers()[header::CACHE_CONTROL], "no-cache");
        h.insert(header::ACCEPT_ENCODING, "gzip".parse().unwrap());
        let wasm = WINDOW_FILES.iter().find(|(name, _)| name.ends_with(".wasm")).unwrap().0;
        let res = window(wasm, &h);
        assert_eq!(res.headers()[header::CONTENT_TYPE], "application/wasm");
        assert_eq!(res.headers()[header::CONTENT_ENCODING], "gzip");
        assert_eq!(res.headers()[header::CACHE_CONTROL], "public, max-age=31536000, immutable");
    }

    #[test]
    fn tokens_compare_whole() {
        assert!(same("abc", "abc"));
        assert!(!same("abc", "abd"));
        assert!(!same("abc", "ab"));
    }

    #[test]
    fn a_loopback_daemon_gets_a_new_token_each_time() {
        let lo = IpAddr::from([127, 0, 0, 1]);
        assert_ne!(token(lo), token(lo));
    }
}
