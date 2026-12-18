//! Dictation for the chat box: this app records (the microphone permission is the app's, and the
//! daemon may be on another computer), `recursion-stt` beside it turns the speech into text,
//! offline, with a model fetched the first time someone dictates.
//!
//! The UI calls `voice_state`, `voice_download` (events `voice-download`), `voice_start`
//! (events `voice-level`), then `voice_stop` → the text, or `voice_cancel`.
use serde::Serialize;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use tauri::{AppHandle, Emitter};

/// SenseVoice Small, INT8 (sherpa-onnx's conversion), at a fixed commit and checked byte for byte.
/// Weights: FunASR Model License v1.1 (credit the source and authors, keep the model's name).
const MODEL_DIR: &str = "sensevoice-int8-2024-07-17";
const MODEL_BASE: &str = "https://huggingface.co/csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17/resolve/2365baeacb507f821a0c8120fcee3d484dba7a07";
const MODEL_FILES: [(&str, &str, u64); 2] = [
    ("model.int8.onnx", "c71f0ce00bec95b07744e116345e33d8cbbe08cef896382cf907bf4b51a2cd51", 239_233_841),
    ("tokens.txt", "f449eb28dc567533d7fa59be34e2abca8784f771850c78a47fb731a31429a1dc", 315_894),
];
/// Spelled this way in the text, whatever case the model wrote them in.
const WORDS: &str = "Recursion,Composer,WorkspaceView,ThreadDrawer,Claude,Codex,Tauri,TypeScript,JavaScript,React,GitHub,SenseVoice,Linux,macOS,README";
const RATE: u32 = 16_000;
/// Longest recording kept (then it stops by itself): 5 minutes.
const MAX_SECONDS: usize = 300;

fn model_dir() -> PathBuf {
    crate::home().join("models").join(MODEL_DIR)
}

fn model_ready() -> bool {
    MODEL_FILES.iter().all(|(name, _, size)| std::fs::metadata(model_dir().join(name)).is_ok_and(|m| m.len() == *size))
}

fn stt_binary() -> PathBuf {
    let name = if cfg!(windows) { "recursion-stt.exe" } else { "recursion-stt" };
    std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join(name))).filter(|p| p.exists()).unwrap_or_else(|| PathBuf::from(name))
}

#[derive(Serialize)]
pub struct VoiceState {
    model: bool,
    recording: bool,
    downloading: bool,
    /// Bytes to fetch when the model isn't there.
    size: u64,
}

static DOWNLOADING: AtomicBool = AtomicBool::new(false);

#[tauri::command]
pub fn voice_state() -> VoiceState {
    VoiceState {
        model: model_ready(),
        recording: RECORDING.lock().unwrap().is_some(),
        downloading: DOWNLOADING.load(Ordering::SeqCst),
        size: MODEL_FILES.iter().map(|f| f.2).sum(),
    }
}

#[derive(Clone, Serialize)]
struct Progress {
    got: u64,
    total: u64,
}

/// Fetches the model into a temporary folder, checks each file's SHA-256, then moves it in place.
#[tauri::command]
pub async fn voice_download(app: AppHandle) -> Result<(), String> {
    if model_ready() {
        return Ok(());
    }
    if DOWNLOADING.swap(true, Ordering::SeqCst) {
        return Err("already downloading".into());
    }
    let r = download(&app).await;
    DOWNLOADING.store(false, Ordering::SeqCst);
    r
}

async fn download(app: &AppHandle) -> Result<(), String> {
    use sha2::{Digest, Sha256};
    let dir = model_dir();
    let tmp = dir.with_extension("part");
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let total: u64 = MODEL_FILES.iter().map(|f| f.2).sum();
    let mut got = 0u64;
    let client = reqwest::Client::builder().connect_timeout(std::time::Duration::from_secs(20)).build().map_err(|e| e.to_string())?;
    for (name, sha, size) in MODEL_FILES {
        let mut res = client.get(format!("{MODEL_BASE}/{name}")).send().await.map_err(|e| e.to_string())?;
        if !res.status().is_success() {
            return Err(format!("{name}: HTTP {}", res.status().as_u16()));
        }
        let mut file = std::fs::File::create(tmp.join(name)).map_err(|e| e.to_string())?;
        let mut hash = Sha256::new();
        let mut last = 0u64;
        while let Some(chunk) = res.chunk().await.map_err(|e| e.to_string())? {
            file.write_all(&chunk).map_err(|e| e.to_string())?;
            hash.update(&chunk);
            got += chunk.len() as u64;
            if got - last > 1 << 20 {
                last = got;
                let _ = app.emit("voice-download", Progress { got, total });
            }
        }
        file.flush().map_err(|e| e.to_string())?;
        let hex: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
        let len = std::fs::metadata(tmp.join(name)).map(|m| m.len()).unwrap_or(0);
        if hex != sha || len != size {
            let _ = std::fs::remove_dir_all(&tmp);
            return Err(format!("{name} didn't match its checksum: try again"));
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::rename(&tmp, &dir).map_err(|e| e.to_string())?;
    let _ = app.emit("voice-download", Progress { got: total, total });
    Ok(())
}

/// A recording under way: its samples (mono, at the device's rate) and how to stop it.
struct Recording {
    samples: Arc<Mutex<Vec<f32>>>,
    rate: u32,
    stop: mpsc::Sender<()>,
    done: std::thread::JoinHandle<()>,
}

static RECORDING: Mutex<Option<Recording>> = Mutex::new(None);
/// The last block's loudness, 0–1000, for the level shown while recording.
static LEVEL: AtomicU32 = AtomicU32::new(0);

#[tauri::command]
pub fn voice_start(app: AppHandle) -> Result<(), String> {
    let mut rec = RECORDING.lock().unwrap();
    if rec.is_some() {
        return Ok(());
    }
    let samples = Arc::new(Mutex::new(Vec::<f32>::new()));
    let (stop, stopped) = mpsc::channel::<()>();
    let (ready, started) = mpsc::channel::<Result<u32, String>>();
    let buf = samples.clone();
    // A stream can't move between threads (CoreAudio's): it lives on one of its own until told to stop.
    let done = std::thread::spawn(move || {
        let stream = match open_input(buf) {
            Ok((s, rate)) => {
                let _ = ready.send(Ok(rate));
                s
            }
            Err(e) => {
                let _ = ready.send(Err(e));
                return;
            }
        };
        loop {
            match stopped.recv_timeout(std::time::Duration::from_millis(100)) {
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    let _ = app.emit("voice-level", LEVEL.load(Ordering::Relaxed));
                }
                _ => break,
            }
        }
        drop(stream);
    });
    let rate = started.recv().map_err(|_| "the recording didn't start".to_string())??;
    LEVEL.store(0, Ordering::Relaxed);
    *rec = Some(Recording { samples, rate, stop, done });
    Ok(())
}

fn open_input(buf: Arc<Mutex<Vec<f32>>>) -> Result<(cpal::Stream, u32), String> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use cpal::SampleFormat as F;
    let host = cpal::default_host();
    let device = host.default_input_device().ok_or("no microphone found")?;
    let config = device.default_input_config().map_err(|e| format!("the microphone can't be opened: {e}"))?;
    let rate = config.sample_rate();
    let channels = config.channels() as usize;
    let format = config.sample_format();
    let config: cpal::StreamConfig = config.into();
    let err = |e: cpal::Error| eprintln!("[voice] input stream: {e}");
    // Each block: every channel mixed into one, at the device's own rate (resampled at the end).
    fn take<T: cpal::SizedSample>(buf: &Arc<Mutex<Vec<f32>>>, channels: usize, rate: u32, data: &[T])
    where
        f32: cpal::FromSample<T>,
    {
        use cpal::Sample;
        let mut b = buf.lock().unwrap();
        if b.len() > rate as usize * MAX_SECONDS {
            return;
        }
        let mut sum = 0f32;
        for frame in data.chunks(channels.max(1)) {
            let x = frame.iter().map(|s| f32::from_sample(*s)).sum::<f32>() / frame.len() as f32;
            sum += x * x;
            b.push(x);
        }
        let rms = (sum / (data.len() / channels.max(1)).max(1) as f32).sqrt();
        LEVEL.store((rms * 4000.0).min(1000.0) as u32, Ordering::Relaxed);
    }
    macro_rules! build {
        ($t:ty) => {{
            let b = buf.clone();
            device.build_input_stream(config.clone(), move |d: &[$t], _: &cpal::InputCallbackInfo| take(&b, channels, rate, d), err, None)
        }};
    }
    let stream = match format {
        F::F32 => build!(f32),
        F::I16 => build!(i16),
        F::U16 => build!(u16),
        F::I32 => build!(i32),
        F::I8 => build!(i8),
        F::U8 => build!(u8),
        F::F64 => build!(f64),
        other => return Err(format!("the microphone gives {other:?} samples, which aren't supported")),
    }
    .map_err(|e| format!("the microphone can't be opened: {e}"))?;
    stream.play().map_err(|e| format!("the microphone can't be started: {e}"))?;
    Ok((stream, rate))
}

fn finish() -> Option<(Vec<f32>, u32)> {
    let rec = RECORDING.lock().unwrap().take()?;
    let _ = rec.stop.send(());
    let _ = rec.done.join();
    let samples = std::mem::take(&mut *rec.samples.lock().unwrap());
    Some((samples, rec.rate))
}

#[tauri::command]
pub fn voice_cancel() {
    finish();
}

/// Stops recording and returns what was said ("" for nothing).
#[tauri::command]
pub async fn voice_stop() -> Result<String, String> {
    let Some((samples, rate)) = finish() else { return Ok(String::new()) };
    if samples.len() < rate as usize / 4 {
        return Ok(String::new()); // under a quarter of a second
    }
    tauri::async_runtime::spawn_blocking(move || transcribe(&resample(&samples, rate, RATE))).await.map_err(|e| e.to_string())?
}

/// To 16 kHz: a windowed-sinc low-pass under the new Nyquist (no aliasing from 44.1/48 kHz),
/// then linear interpolation between the filtered samples.
fn resample(x: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || x.is_empty() {
        return x.to_vec();
    }
    let filtered: Vec<f32> = if from > to {
        let cutoff = 0.45 * to as f32 / from as f32; // of the input rate
        let half = 32i32;
        let taps: Vec<f32> = (-half..=half)
            .map(|n| {
                let n = n as f32;
                let sinc = if n == 0.0 { 2.0 * cutoff } else { (2.0 * std::f32::consts::PI * cutoff * n).sin() / (std::f32::consts::PI * n) };
                let w = 0.42 + 0.5 * (std::f32::consts::PI * n / half as f32).cos() + 0.08 * (2.0 * std::f32::consts::PI * n / half as f32).cos();
                sinc * w
            })
            .collect();
        (0..x.len() as i32)
            .map(|i| taps.iter().enumerate().map(|(k, t)| x.get((i + k as i32 - half) as usize).copied().unwrap_or(0.0) * t).sum())
            .collect()
    } else {
        x.to_vec()
    };
    let step = from as f64 / to as f64;
    let n = (x.len() as f64 / step) as usize;
    (0..n)
        .map(|i| {
            let p = i as f64 * step;
            let a = p.floor() as usize;
            let f = (p - a as f64) as f32;
            let s0 = filtered[a.min(filtered.len() - 1)];
            let s1 = filtered[(a + 1).min(filtered.len() - 1)];
            s0 + (s1 - s0) * f
        })
        .collect()
}

/// recursion-stt, started the first time and kept while it answers (it quits when left idle).
struct Stt {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

static STT: Mutex<Option<Stt>> = Mutex::new(None);

fn start_stt() -> Result<Stt, String> {
    if !model_ready() {
        return Err("the speech model isn't downloaded".into());
    }
    let mut child = Command::new(stt_binary())
        .arg("--model")
        .arg(model_dir())
        .args(["--idle-secs", "300", "--words", WORDS])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("recursion-stt didn't start: {e}"))?;
    let stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    stdout.read_line(&mut line).map_err(|e| e.to_string())?;
    let v: serde_json::Value = serde_json::from_str(&line).map_err(|_| "recursion-stt said nothing".to_string())?;
    if let Some(e) = v["error"].as_str() {
        return Err(e.to_string());
    }
    Ok(Stt { child, stdin, stdout })
}

fn transcribe(samples: &[f32]) -> Result<String, String> {
    let mut frame = Vec::with_capacity(4 + samples.len() * 2);
    frame.extend((samples.len() as u32).to_le_bytes());
    for s in samples {
        frame.extend(((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    let mut stt = STT.lock().unwrap();
    // Twice at most: the one kept may have quit (idle) since it last answered.
    for _ in 0..2 {
        let alive = stt.as_mut().is_some_and(|s| matches!(s.child.try_wait(), Ok(None)));
        if !alive {
            *stt = Some(start_stt()?);
        }
        let s = stt.as_mut().unwrap();
        let mut line = String::new();
        if s.stdin.write_all(&frame).and_then(|_| s.stdin.flush()).is_err() || s.stdout.read_line(&mut line).unwrap_or(0) == 0 {
            *stt = None;
            continue;
        }
        let v: serde_json::Value = serde_json::from_str(&line).map_err(|e| e.to_string())?;
        if let Some(e) = v["error"].as_str() {
            *stt = None;
            return Err(e.to_string());
        }
        return Ok(v["text"].as_str().unwrap_or_default().to_string());
    }
    Err("recursion-stt stopped answering".into())
}

#[cfg(test)]
mod tests {
    use super::resample;

    #[test]
    fn resampling_keeps_length_and_a_low_tone() {
        let tone: Vec<f32> = (0..48_000).map(|i| (2.0 * std::f32::consts::PI * 440.0 * i as f32 / 48_000.0).sin()).collect();
        let out = resample(&tone, 48_000, 16_000);
        assert_eq!(out.len(), 16_000);
        let peak = out[1000..15_000].iter().fold(0f32, |m, x| m.max(x.abs()));
        assert!(peak > 0.9 && peak < 1.1, "{peak}");
    }

    #[test]
    fn resampling_drops_what_16k_cant_hold() {
        // 12 kHz at 48 kHz would alias to 4 kHz at 16 kHz if not filtered out.
        let tone: Vec<f32> = (0..48_000).map(|i| (2.0 * std::f32::consts::PI * 12_000.0 * i as f32 / 48_000.0).sin()).collect();
        let out = resample(&tone, 48_000, 16_000);
        let peak = out[1000..15_000].iter().fold(0f32, |m, x| m.max(x.abs()));
        assert!(peak < 0.05, "{peak}");
    }
}
