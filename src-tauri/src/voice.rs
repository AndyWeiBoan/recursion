//! Dictation for the chat box: this app records (the microphone permission is the app's, and the
//! daemon may be on another computer), `recursion-stt` beside it turns the speech into text,
//! offline, with a model fetched the first time someone dictates.
//!
//! The UI calls `voice_state`, `voice_download` (events `voice-download`), `voice_start`
//! (events `voice-level`, and `voice-text` as it goes: what is settled and a guess at the rest),
//! then `voice_stop` → the text, or `voice_cancel`.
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

/// Takes the model off this computer (Settings > Voice input); it can be fetched again.
#[tauri::command]
pub fn voice_delete() -> Result<(), String> {
    if DOWNLOADING.load(Ordering::SeqCst) || RECORDING.lock().unwrap().is_some() {
        return Err("busy: the model is being fetched or used".into());
    }
    match std::fs::remove_dir_all(model_dir()) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
        _ => Ok(()),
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
    live: Live,
}

/// Text while recording: every so often what came since the last pause is read for a guess, and a
/// pause settles what came before it (read once more, whole, and kept). Only the part after the
/// last pause is ever read again, so a long recording costs no more than a short one.
struct Live {
    stop: mpsc::Sender<()>,
    done: std::thread::JoinHandle<()>,
    said: Arc<Mutex<Said>>,
}

#[derive(Default)]
struct Said {
    /// Where what is settled ends, in the device's samples.
    cut: usize,
    /// The settled text.
    text: String,
}

#[derive(Clone, Serialize)]
struct LiveText {
    /// Which recording it is of: a late one from the last is told apart.
    rec: u32,
    said: String,
    guess: String,
}

/// How often the part after the last pause is read while recording.
const LIVE_MS: u64 = 700;
/// A pause this long settles what came before it.
const PAUSE_MS: usize = 450;
/// Talking on without a pause: settled anyway at this length, so a guess never takes long.
const LONGEST_S: usize = 20;
static REC: AtomicU32 = AtomicU32::new(0);

static RECORDING: Mutex<Option<Recording>> = Mutex::new(None);
/// The last block's loudness, 0–1000, for the level shown while recording.
static LEVEL: AtomicU32 = AtomicU32::new(0);

#[tauri::command]
/// Starts recording; its number, which its `voice-text` events carry.
pub fn voice_start(app: AppHandle) -> Result<u32, String> {
    let mut rec = RECORDING.lock().unwrap();
    if rec.is_some() {
        return Ok(REC.load(Ordering::Relaxed));
    }
    let samples = Arc::new(Mutex::new(Vec::<f32>::new()));
    let (stop, stopped) = mpsc::channel::<()>();
    let (ready, started) = mpsc::channel::<Result<u32, String>>();
    let buf = samples.clone();
    let app_for_live = app.clone();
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
    let live = start_live(app_for_live, samples.clone(), rate);
    *rec = Some(Recording { samples, rate, stop, done, live });
    Ok(REC.load(Ordering::Relaxed))
}

/// Dev builds: the last recording as heard (at 16 kHz, what the model gets) in the temp folder,
/// and its device rate and loudness in the log, to tell a deaf microphone from a confused model.
#[cfg(debug_assertions)]
fn dump(raw: &[f32], rate: u32, pcm: &[f32]) {
    let peak = raw.iter().fold(0f32, |m, x| m.max(x.abs()));
    let rms = (raw.iter().map(|x| x * x).sum::<f32>() / raw.len().max(1) as f32).sqrt();
    let path = std::env::temp_dir().join("recursion-voice-last.wav");
    eprintln!("[voice] {} samples at {rate} Hz ({:.1} s), peak {peak:.4}, rms {rms:.5} -> {}", raw.len(), raw.len() as f32 / rate as f32, path.display());
    let data: Vec<u8> = pcm.iter().flat_map(|x| ((x.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes()).collect();
    let mut wav = Vec::with_capacity(44 + data.len());
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&RATE.to_le_bytes());
    wav.extend_from_slice(&(RATE * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(data.len() as u32).to_le_bytes());
    wav.extend_from_slice(&data);
    let _ = std::fs::write(path, wav);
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
    eprintln!("[voice] input: {:?}, {channels} ch, {rate} Hz, {format:?}", device.description().map(|d| d.name().to_string()).unwrap_or_default());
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

/// Stops recording: the samples, their rate, and what was settled while recording (and where).
fn finish() -> Option<(Vec<f32>, u32, Said)> {
    let rec = RECORDING.lock().unwrap().take()?;
    let _ = rec.stop.send(());
    let _ = rec.done.join();
    // A read under way is let finish: what it settles is kept.
    let _ = rec.live.stop.send(());
    let _ = rec.live.done.join();
    let samples = std::mem::take(&mut *rec.samples.lock().unwrap());
    let said = std::mem::take(&mut *rec.live.said.lock().unwrap());
    Some((samples, rec.rate, said))
}

fn start_live(app: AppHandle, samples: Arc<Mutex<Vec<f32>>>, rate: u32) -> Live {
    let rec = REC.fetch_add(1, Ordering::Relaxed) + 1;
    let said = Arc::new(Mutex::new(Said::default()));
    let (stop, stopped) = mpsc::channel::<()>();
    let mine = said.clone();
    let done = std::thread::spawn(move || {
        let mut last = (String::new(), String::new());
        // Reads that failed in a row: past a few the recognizer is broken, and each round would read
        // a longer stretch again. Then nothing more is shown while recording; the stop reads the rest.
        let mut failed = 0;
        while let Err(mpsc::RecvTimeoutError::Timeout) = stopped.recv_timeout(std::time::Duration::from_millis(LIVE_MS)) {
            let cut = mine.lock().unwrap().cut;
            let seg: Vec<f32> = samples.lock().unwrap().get(cut..).map(<[f32]>::to_vec).unwrap_or_default();
            let mut guess = String::new();
            // Settled up to a pause (or a long stretch without one); the rest is a guess.
            let settle = pause_at(&seg, rate).or_else(|| (seg.len() > rate as usize * LONGEST_S).then_some(seg.len()));
            // Settled only once it is read: a read that failed leaves the cut where it was, so the
            // next round (or the stop) reads that speech again rather than skipping it (#9 review).
            let read_ok = |x: &[f32]| if has_speech(x, rate) { read(x, rate).ok() } else { Some(String::new()) };
            let settled = settle.map(|p| read_ok(&seg[..p]).map(|text| (p, text)));
            if matches!(settled, Some(None)) {
                failed += 1;
                if failed >= 3 {
                    break;
                }
            }
            let rest = match settled.flatten() {
                Some((p, text)) => {
                    failed = 0;
                    let mut m = mine.lock().unwrap();
                    m.text = join(&m.text, &text);
                    m.cut = cut + p;
                    &seg[p..]
                }
                None => &seg[..],
            };
            if rest.len() > rate as usize * 2 / 5 && has_speech(rest, rate) {
                guess = read(rest, rate).unwrap_or_default();
            }
            let text = mine.lock().unwrap().text.clone();
            if (text.as_str(), guess.as_str()) != (last.0.as_str(), last.1.as_str()) {
                let _ = app.emit("voice-text", LiveText { rec, said: text.clone(), guess: guess.clone() });
                last = (text, guess);
            }
        }
    });
    Live { stop, done, said }
}

/// Speech at the device's rate made text: to 16 kHz, brought to a steady level, read.
fn read(x: &[f32], rate: u32) -> Result<String, String> {
    let text = transcribe(&normalize(resample(x, rate, RATE)))?;
    // Only marks (a breath read as "."): nothing.
    Ok(if text.chars().any(char::is_alphanumeric) { text } else { String::new() })
}

/// Two pieces of text one after the other: a space between words of Latin letters, none in Chinese.
fn join(a: &str, b: &str) -> String {
    let b = b.trim();
    match (a.chars().next_back(), b.chars().next()) {
        (_, None) => a.to_string(),
        (None, _) => b.to_string(),
        (Some(x), Some(y)) if (x.is_ascii_alphanumeric() || ".,!?;:".contains(x)) && y.is_ascii_alphanumeric() => format!("{a} {b}"),
        _ => format!("{a}{b}"),
    }
}

/// Where to settle `x` (samples at `rate`): the middle of the last pause of at least PAUSE_MS
/// after some speech, a pause being 30 ms frames under the gate `has_speech` uses. None without one.
fn pause_at(x: &[f32], rate: u32) -> Option<usize> {
    let n = (rate as usize * 30 / 1000).max(1);
    let rms: Vec<f32> = x.chunks_exact(n).map(|f| (f.iter().map(|s| s * s).sum::<f32>() / n as f32).sqrt()).collect();
    if rms.len() < 10 {
        return None;
    }
    let mut sorted = rms.clone();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let gate = (sorted[sorted.len() / 5] * 4.0).max(0.002);
    let need = PAUSE_MS / 30;
    let (mut quiet, mut spoke, mut found) = (0usize, 0usize, None);
    for (i, r) in rms.iter().enumerate() {
        if *r > gate {
            spoke += 1;
            quiet = 0;
        } else {
            quiet += 1;
            // Some speech before it (a quarter of a second), and quiet long enough.
            if spoke * 30 >= 250 && quiet >= need {
                found = Some((i + 1 - quiet / 2) * n);
            }
        }
    }
    found
}

#[tauri::command]
pub fn voice_cancel() {
    finish();
}

/// Stops recording and returns what was said ("" for nothing).
#[tauri::command]
pub async fn voice_stop() -> Result<String, String> {
    let Some((samples, rate, said)) = finish() else { return Ok(String::new()) };
    if samples.len() < rate as usize / 4 {
        return Ok(String::new()); // under a quarter of a second
    }
    // Digital silence: the microphone is muted (or isn't the one picked). Said so, rather than the
    // model making words out of nothing (it heard "그." in a muted one).
    if samples.iter().all(|x| x.abs() < 1e-4) {
        return Err("The microphone heard nothing: it may be muted in the system's sound settings".into());
    }
    // Quiet room, nobody speaking: the model makes something up out of the hiss ("그."). Only
    // speech is sent: enough 30 ms frames clearly over the room's own noise; else nothing comes of it.
    if !has_speech(&samples, rate) && said.text.is_empty() {
        return Ok(String::new()); // nothing said: nothing written, no error either
    }
    #[cfg(debug_assertions)]
    dump(&samples, rate, &normalize(resample(&samples, rate, RATE)));
    // What was settled while recording, and the rest read now.
    let tail = samples.get(said.cut..).map(<[f32]>::to_vec).unwrap_or_default();
    tauri::async_runtime::spawn_blocking(move || {
        let rest = if tail.len() > rate as usize / 4 && has_speech(&tail, rate) { read(&tail, rate)? } else { String::new() };
        Ok(join(&said.text, &rest))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Whether there is speech in it: at least a quarter of a second of 30 ms frames louder than both
/// a floor (-54 dBFS) and four times the room's noise (its quietest fifth).
fn has_speech(x: &[f32], rate: u32) -> bool {
    let n = (rate as usize * 30 / 1000).max(1);
    let mut rms: Vec<f32> = x.chunks(n).map(|f| (f.iter().map(|s| s * s).sum::<f32>() / f.len() as f32).sqrt()).collect();
    if rms.is_empty() {
        return false;
    }
    let loud = |r: &f32, gate: f32| *r > gate;
    let mut sorted = rms.clone();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let noise = sorted[sorted.len() / 5];
    let gate = (noise * 4.0).max(0.002);
    rms.retain(|r| loud(r, gate));
    rms.len() * 30 >= 250
}

/// Quiet speech (a microphone turned low) brought up to a steady level for the model: the loudest
/// peak to about half of full scale, at most 20 times louder.
fn normalize(mut x: Vec<f32>) -> Vec<f32> {
    let peak = x.iter().fold(0f32, |m, s| m.max(s.abs()));
    if peak > 0.0 {
        let gain = (0.5 / peak).clamp(1.0, 20.0);
        x.iter_mut().for_each(|s| *s *= gain);
    }
    x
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
    #[test]
    fn a_quiet_room_is_not_speech_and_a_voice_is() {
        let rate = 16_000;
        let hiss: Vec<f32> = (0..rate * 3).map(|i| ((i * 7919 % 1000) as f32 / 1000.0 - 0.5) * 0.0006).collect();
        assert!(!super::has_speech(&hiss, rate as u32));
        let mut talk = hiss.clone();
        for (i, s) in talk.iter_mut().enumerate().skip(rate).take(rate) {
            *s += (i as f32 * 0.05).sin() * 0.02;
        }
        assert!(super::has_speech(&talk, rate as u32));
        assert!((super::normalize(vec![0.01, -0.02]).iter().fold(0f32, |m, s| m.max(s.abs())) - 0.4).abs() < 1e-6, "at most 20x");
    }

    #[test]
    fn a_pause_after_speech_is_where_it_settles() {
        let rate = 16_000u32;
        let r = rate as usize;
        let voice = |len: usize| (0..len).map(|i| (i as f32 * 0.05).sin() * 0.05).collect::<Vec<f32>>();
        let hush = |len: usize| (0..len).map(|i| ((i * 7919 % 1000) as f32 / 1000.0 - 0.5) * 0.0006).collect::<Vec<f32>>();
        // Talk, then a short breath: not yet.
        let mut x = [voice(r), hush(r / 5), voice(r / 2)].concat();
        assert_eq!(super::pause_at(&x, rate), None);
        // Talk, a pause of 0.6 s, more talk: settled inside the pause.
        x = [voice(r), hush(r * 6 / 10), voice(r / 2)].concat();
        let at = super::pause_at(&x, rate).expect("a pause");
        assert!(at > r && at < r + r * 6 / 10, "{at}");
        // Silence before anyone spoke settles nothing.
        assert_eq!(super::pause_at(&[hush(r), voice(r / 2)].concat(), rate), None);
    }

    #[test]
    fn pieces_join_with_a_space_only_between_latin_words() {
        assert_eq!(super::join("你好，", "世界。"), "你好，世界。");
        assert_eq!(super::join("Hello,", "world"), "Hello, world");
        assert_eq!(super::join("測試 React", "元件"), "測試 React元件");
        assert_eq!(super::join("", " 開始"), "開始");
        assert_eq!(super::join("前面", ""), "前面");
    }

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
