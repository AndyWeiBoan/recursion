//! Dictation: the microphone is heard here and read as it goes, for the window to show. Here and not
//! in the window, so that the window needs no sound library to run.
//!
//! `recursion-stt --dictate --model <dir> [--words a,b]` says, a line each: `{"on":true}` once it
//! hears; `{"level":0..1000}` every 100 ms; `{"said":…,"guess":…}` as words come (settled at a pause,
//! and a guess at the rest); at the end `{"text":…}` (empty: nothing was said) or `{"error":…}`:
//! `no-mic`, `muted` (it heard nothing at all), `model`, or what the system says of the microphone.
//! On stdin `stop` ends it; `cancel`, or stdin closed (the window is gone), drops it all.
use crate::Reader;
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

const RATE: u32 = 16_000;
/// Longest recording: it ends by itself then.
const MAX_SECONDS: usize = 300;
/// How often the part after the last pause is read while recording.
const LIVE_MS: u64 = 700;
/// A pause this long settles what came before it.
const PAUSE_MS: usize = 450;
/// Talking on without a pause: settled anyway at this length, so a guess never takes long.
const LONGEST_S: usize = 20;
/// The last block's loudness, 0 to 1000.
static LEVEL: AtomicU32 = AtomicU32::new(0);

fn say(v: Value) {
    let mut out = std::io::stdout().lock();
    if writeln!(out, "{v}").and_then(|_| out.flush()).is_err() {
        std::process::exit(0); // the window is gone
    }
}

pub fn run(dir: &Path, words: Vec<String>) {
    let samples = Arc::new(Mutex::new(Vec::<f32>::new()));
    let (stream, rate) = match open_input(samples.clone()) {
        Ok(s) => s,
        Err(e) => return say(json!({ "error": e })),
    };
    say(json!({ "on": true }));
    let (stop, stopped) = mpsc::channel::<()>();
    std::thread::spawn(move || {
        for l in std::io::stdin().lock().lines().map_while(Result::ok) {
            match l.trim() {
                "stop" => drop(stop.send(())),
                "cancel" => break,
                _ => {}
            }
        }
        std::process::exit(0);
    });
    let (hush, hushed) = mpsc::channel::<()>();
    let ticks = std::thread::spawn(move || {
        while let Err(mpsc::RecvTimeoutError::Timeout) = hushed.recv_timeout(Duration::from_millis(100)) {
            say(json!({ "level": LEVEL.load(Ordering::Relaxed) }));
        }
    });
    // It takes a second or so, and is heard meanwhile.
    let Some(reader) = Reader::new(dir, words) else { return say(json!({ "error": "model" })) };
    let read = |x: &[f32]| {
        let text = reader.read(&normalize(resample(x, rate, RATE)));
        // Only marks (a breath read as "."): nothing.
        if text.chars().any(char::is_alphanumeric) { text } else { String::new() }
    };
    let mut text = Live::default();
    let mut last = (String::new(), String::new());
    while let Err(mpsc::RecvTimeoutError::Timeout) = stopped.recv_timeout(Duration::from_millis(LIVE_MS)) {
        let (seg, whole) = {
            let s = samples.lock().unwrap();
            (s[text.cut..].to_vec(), s.len())
        };
        let guess = text.go_on(&seg, rate, &read);
        if (&text.said, &guess) != (&last.0, &last.1) {
            say(json!({ "said": text.said, "guess": guess }));
            last = (text.said.clone(), guess);
        }
        if whole > rate as usize * MAX_SECONDS {
            break;
        }
    }
    drop(stream);
    drop(hush);
    let _ = ticks.join();
    let all = std::mem::take(&mut *samples.lock().unwrap());
    say(text.end(&all, rate, &read));
}

/// What is read while recording: only what came after the last pause is ever read again, so a long
/// recording costs no more than a short one.
#[derive(Default)]
struct Live {
    /// Where what is settled ends, in the microphone's samples.
    cut: usize,
    said: String,
}

impl Live {
    /// `seg`: all since `cut`. Settles what came before a pause; a guess at the rest.
    fn go_on(&mut self, seg: &[f32], rate: u32, read: &impl Fn(&[f32]) -> String) -> String {
        let settle = pause_at(seg, rate).or_else(|| (seg.len() > rate as usize * LONGEST_S).then_some(seg.len()));
        let rest = settle.map_or(seg, |p| {
            if has_speech(&seg[..p], rate) {
                self.said = join(&self.said, &read(&seg[..p]));
            }
            self.cut += p;
            &seg[p..]
        });
        if rest.len() > rate as usize * 2 / 5 && has_speech(rest, rate) { read(rest) } else { String::new() }
    }

    fn end(self, all: &[f32], rate: u32, read: &impl Fn(&[f32]) -> String) -> Value {
        // Digital silence: the microphone is muted, not the one meant, or not allowed (macOS). Said so,
        // rather than the model making words out of nothing (it heard "그." in a muted one).
        if all.len() >= rate as usize / 4 && all.iter().all(|x| x.abs() < 1e-4) {
            return json!({ "error": "muted" });
        }
        // Nor out of a quiet room's hiss.
        let rest = &all[self.cut.min(all.len())..];
        let rest = if rest.len() > rate as usize / 4 && has_speech(rest, rate) { read(rest) } else { String::new() };
        json!({ "text": join(&self.said, &rest) })
    }
}

fn open_input(buf: Arc<Mutex<Vec<f32>>>) -> Result<(cpal::Stream, u32), String> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use cpal::SampleFormat as F;
    let host = cpal::default_host();
    let device = host.default_input_device().ok_or("no-mic")?;
    let config = device.default_input_config().map_err(|e| format!("{e}"))?;
    let rate = config.sample_rate();
    let channels = config.channels() as usize;
    let format = config.sample_format();
    let config: cpal::StreamConfig = config.into();
    let err = |e: cpal::Error| eprintln!("microphone: {e}");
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
        other => return Err(format!("{other:?}")),
    }
    .map_err(|e| format!("{e}"))?;
    stream.play().map_err(|e| format!("{e}"))?;
    Ok((stream, rate))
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
    fn what_is_said_is_read_once_settled_and_the_rest_at_the_end() {
        let rate = 16_000u32;
        let r = rate as usize;
        let voice = |len: usize| (0..len).map(|i| (i as f32 * 0.05).sin() * 0.05).collect::<Vec<f32>>();
        let hush = |len: usize| (0..len).map(|i| ((i * 7919 % 1000) as f32 / 1000.0 - 0.5) * 0.0006).collect::<Vec<f32>>();
        // Read as how many half seconds it is.
        let read = |x: &[f32]| format!("{} ", x.len() * 2 / r);
        let all = [hush(r / 2), voice(r), hush(r), voice(r)].concat();
        let mut l = super::Live::default();
        assert_eq!(l.go_on(&all[..r * 3 / 2], rate, &read), "3 ", "a guess");
        assert_eq!((l.said.as_str(), l.cut), ("", 0));
        assert_eq!(l.go_on(&all[..r * 5 / 2], rate, &read), "", "nothing since the pause");
        assert_eq!(l.said, "4", "to the middle of the pause");
        let (said, cut) = (l.said.clone(), l.cut);
        assert!(cut > r * 3 / 2 && cut < r * 5 / 2);
        let end = l.end(&all, rate, &read);
        assert!(end["text"].as_str().unwrap().starts_with(&said) && end["text"].as_str().unwrap().len() > said.len(), "{end}");
        assert_eq!(super::Live::default().end(&vec![0.0; r], rate, &read)["error"], "muted");
        assert_eq!(super::Live::default().end(&hush(r), rate, &read)["text"], "", "a quiet room");
        assert_eq!(super::Live::default().end(&voice(r / 8), rate, &read)["text"], "", "a press and no more");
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
