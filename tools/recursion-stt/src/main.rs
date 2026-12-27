//! recursion-stt: turns 16 kHz mono speech into text with SenseVoice (sherpa-onnx), offline.
//!
//! `recursion-stt --model <dir> [--idle-secs N] [--words a,b,c]`, where <dir> holds
//! `model.int8.onnx` and `tokens.txt`. Says `{"ready":true,"load_ms":…}` once the model is loaded,
//! then for each frame on stdin — a little-endian u32 count of samples, then that many i16 LE
//! samples — writes one line: `{"text":…,"ms":…}` or `{"error":…}`. A frame of 0 samples is a
//! ping (answered with empty text). Stdin closing (the app quit) or no frame for N seconds
//! (default 300) ends it: a model takes ~400 MB, kept only while someone is dictating.
//!
//! `--dictate --model <dir>`: hears the microphone itself (dictate.rs). `--fetch --model <dir>`: gets
//! the model (fetch.rs).
mod dictate;
mod fetch;

use sherpa_onnx::{OfflineRecognizer, OfflineRecognizerConfig, OfflineSenseVoiceModelConfig};
use std::io::{BufWriter, Read, Write};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const RATE: i32 = 16_000;
/// At most 5 minutes of speech in one frame.
const MAX_SAMPLES: usize = RATE as usize * 300;

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

/// English words SenseVoice lowercases, written back the way the project spells them.
fn fix_case(text: &str, words: &[String]) -> String {
    let mut out = text.to_string();
    for w in words.iter().filter(|w| !w.is_empty() && w.is_ascii()) {
        let lw = w.to_ascii_lowercase();
        let mut from = 0;
        while let Some(p) = out[from..].to_ascii_lowercase().find(&lw) {
            let at = from + p;
            // Whole words only: "composer" in "composers" stays as it is.
            let before = out[..at].chars().next_back();
            let after = out[at + w.len()..].chars().next();
            let edge = |c: Option<char>| c.map_or(true, |c| !c.is_ascii_alphanumeric() && c != '_');
            if edge(before) && edge(after) {
                out.replace_range(at..at + w.len(), w);
            }
            from = at + w.len();
        }
    }
    out
}

struct Reader {
    recognizer: OfflineRecognizer,
    words: Vec<String>,
}

impl Reader {
    fn new(dir: &std::path::Path, words: Vec<String>) -> Option<Reader> {
        let mut config = OfflineRecognizerConfig::default();
        config.model_config.sense_voice = OfflineSenseVoiceModelConfig {
            model: Some(dir.join("model.int8.onnx").to_string_lossy().into()),
            language: Some("auto".into()),
            use_itn: true,
        };
        config.model_config.tokens = Some(dir.join("tokens.txt").to_string_lossy().into());
        config.model_config.num_threads = std::thread::available_parallelism().map_or(2, |n| n.get().clamp(1, 4) as i32);
        OfflineRecognizer::create(&config).map(|recognizer| Reader { recognizer, words })
    }

    fn read(&self, samples: &[f32]) -> String {
        let stream = self.recognizer.create_stream();
        stream.accept_waveform(RATE, samples);
        self.recognizer.decode(&stream);
        let raw = stream.get_result().map(|r| r.text).unwrap_or_default();
        fix_case(&zhconv::zhconv(raw.trim(), zhconv::Variant::ZhTW), &self.words)
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let Some(dir) = arg(&args, "--model") else {
        eprintln!("usage: recursion-stt --model <dir> [--idle-secs N] [--words a,b]");
        std::process::exit(2);
    };
    let idle = Duration::from_secs(arg(&args, "--idle-secs").and_then(|s| s.parse().ok()).unwrap_or(300));
    let words: Vec<String> = arg(&args, "--words").map(|s| s.split(',').map(|w| w.trim().to_string()).collect()).unwrap_or_default();
    let dir = std::path::Path::new(&dir);
    if args.iter().any(|a| a == "--dictate") {
        return dictate::run(dir, words);
    }
    if args.iter().any(|a| a == "--fetch") {
        return fetch::run(dir);
    }
    let mut out = BufWriter::new(std::io::stdout().lock());
    let say = |out: &mut BufWriter<std::io::StdoutLock>, v: serde_json::Value| {
        let _ = writeln!(out, "{v}");
        let _ = out.flush();
    };

    let t = Instant::now();
    let Some(reader) = Reader::new(dir, words) else {
        say(&mut out, serde_json::json!({ "error": "the speech model didn't load" }));
        std::process::exit(1);
    };
    say(&mut out, serde_json::json!({ "ready": true, "load_ms": t.elapsed().as_millis() as u64 }));

    // Frames are read on a thread of their own, so that waiting for one can time out.
    let (tx, rx) = mpsc::sync_channel::<Result<Vec<f32>, String>>(1);
    std::thread::spawn(move || {
        let mut stdin = std::io::stdin().lock();
        loop {
            let mut n = [0u8; 4];
            if stdin.read_exact(&mut n).is_err() {
                return; // closed: the app is gone
            }
            let n = u32::from_le_bytes(n) as usize;
            if n > MAX_SAMPLES {
                let _ = tx.send(Err(format!("a frame of {n} samples is more than {MAX_SAMPLES}")));
                return;
            }
            let mut bytes = vec![0u8; n * 2];
            if stdin.read_exact(&mut bytes).is_err() {
                return;
            }
            let samples = bytes.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect();
            if tx.send(Ok(samples)).is_err() {
                return;
            }
        }
    });

    loop {
        let samples = match rx.recv_timeout(idle) {
            Ok(Ok(s)) => s,
            Ok(Err(e)) => {
                say(&mut out, serde_json::json!({ "error": e }));
                std::process::exit(1);
            }
            Err(_) => return, // idle, or stdin closed
        };
        if samples.is_empty() {
            say(&mut out, serde_json::json!({ "text": "", "ms": 0 }));
            continue;
        }
        let t = Instant::now();
        let text = reader.read(&samples);
        say(&mut out, serde_json::json!({ "text": text, "ms": t.elapsed().as_millis() as u64 }));
    }
}

#[cfg(test)]
mod tests {
    use super::fix_case;

    #[test]
    fn whole_words_get_their_case_back() {
        let w = vec!["Composer".to_string(), "WorkspaceView".to_string()];
        assert_eq!(fix_case("把composer拆開", &w), "把Composer拆開");
        assert_eq!(fix_case("composers 和 workspaceview", &w), "composers 和 WorkspaceView");
    }
}
