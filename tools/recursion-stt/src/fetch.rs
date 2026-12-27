//! Gets the speech model: into a folder beside its place, each file checked, then moved there whole.
//! Says `{"got":…,"total":…}` as it comes, then `{"done":true}` or `{"error":…}`. Ended, it is as if
//! it had not begun.
use serde_json::json;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::Path;
use std::time::Duration;

/// SenseVoice Small, INT8 (sherpa-onnx's conversion), at a fixed commit and checked byte for byte.
/// Weights: FunASR Model License v1.1 (credit the source and authors, keep the model's name).
const BASE: &str = "https://huggingface.co/csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17/resolve/2365baeacb507f821a0c8120fcee3d484dba7a07";
const FILES: [(&str, &str, u64); 2] = [
    ("model.int8.onnx", "c71f0ce00bec95b07744e116345e33d8cbbe08cef896382cf907bf4b51a2cd51", 239_233_841),
    ("tokens.txt", "f449eb28dc567533d7fa59be34e2abca8784f771850c78a47fb731a31429a1dc", 315_894),
];

pub fn run(dir: &Path) {
    let v = match fetch(dir, BASE, &FILES, |got, total| println!("{}", json!({ "got": got, "total": total }))) {
        Ok(()) => json!({ "done": true }),
        Err(e) => json!({ "error": e }),
    };
    println!("{v}");
}

fn fetch(dir: &Path, base: &str, files: &[(&str, &str, u64)], mut say: impl FnMut(u64, u64)) -> Result<(), String> {
    let tmp = dir.with_extension("part");
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let total = files.iter().map(|f| f.2).sum();
    let r = into(&tmp, base, files, |got| say(got, total)).and_then(|_| {
        let _ = std::fs::remove_dir_all(dir);
        std::fs::rename(&tmp, dir).map_err(|e| e.to_string())
    });
    if r.is_err() {
        let _ = std::fs::remove_dir_all(&tmp);
    }
    r
}

fn into(tmp: &Path, base: &str, files: &[(&str, &str, u64)], mut say: impl FnMut(u64)) -> Result<(), String> {
    let net = ureq::AgentBuilder::new().try_proxy_from_env(true).timeout_connect(Duration::from_secs(20)).timeout_read(Duration::from_secs(60)).build();
    let (mut got, mut last) = (0u64, 0u64);
    say(0);
    for (name, sha, size) in files {
        let mut from = net.get(&format!("{base}/{name}")).call().map_err(|e| e.to_string())?.into_reader();
        let mut file = std::fs::File::create(tmp.join(name)).map_err(|e| e.to_string())?;
        let (mut hash, mut len, mut buf) = (Sha256::new(), 0u64, vec![0u8; 1 << 16]);
        loop {
            let n = from.read(&mut buf).map_err(|e| e.to_string())?;
            len += n as u64;
            if n == 0 || len > *size {
                break;
            }
            file.write_all(&buf[..n]).map_err(|e| e.to_string())?;
            hash.update(&buf[..n]);
            got += n as u64;
            if got - last > 1 << 20 {
                last = got;
                say(got);
            }
        }
        let hex: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
        if hex != *sha || len != *size {
            return Err(format!("{name} didn't match its checksum: try again"));
        }
    }
    say(got);
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};

    /// Answers with `body` to all that is asked.
    fn serve(body: &'static [u8]) -> String {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}", l.local_addr().unwrap());
        std::thread::spawn(move || {
            for mut s in l.incoming().map_while(Result::ok) {
                let _ = s.read(&mut [0; 2048]);
                let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).as_bytes()).and_then(|_| s.write_all(body));
            }
        });
        at
    }

    #[test]
    fn a_model_is_in_its_place_whole_or_not_at_all() {
        const HELLO: &str = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";
        let home = std::env::temp_dir().join(format!("stt-fetch-{}", std::process::id()));
        let dir = home.join("model-2024-07-17");
        let mut told = vec![];
        super::fetch(&dir, &serve(b"hello"), &[("a", HELLO, 5), ("b", HELLO, 5)], |got, of| told.push((got, of))).unwrap();
        assert_eq!((std::fs::read(dir.join("b")).unwrap(), told.last()), (b"hello".to_vec(), Some(&(10, 10))));
        // Not what it should be: what was there stays, and nothing is left beside it.
        for wrong in [&b"hellO"[..], b"hello and more", b"hel"] {
            assert!(super::fetch(&dir, &serve(wrong), &[("a", HELLO, 5)], |_, _| {}).is_err());
        }
        assert_eq!((std::fs::read(dir.join("a")).unwrap(), std::fs::read_dir(&home).unwrap().count()), (b"hello".to_vec(), 1));
        std::fs::remove_dir_all(home).unwrap();
    }
}
