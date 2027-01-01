//! Dictation into the box: `recursion-stt` (tools/recursion-stt) hears this computer's microphone and
//! turns it into words here, with no net; this shows them as they come. One at a time, for the chat it
//! was begun in: the words go into its draft, even if another is open by then, and are never sent by
//! themselves. A program of its own: the window needs no sound library, and the model's memory goes
//! with it.

use crate::icons;
use crate::look::{tool, tool_if, Look};
use crate::view::Window;
use cpui::{Key, Sizing, Ui, Waker};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use crate::sys::time::{Duration, Instant};

/// SenseVoice Small, INT8; what it is made of and where it is from are in tools/recursion-stt/src/fetch.rs.
const MODEL: &str = "sensevoice-int8-2024-07-17";
/// Spelled this way, however they were heard.
const WORDS: &str = "Recursion,Composer,WorkspaceView,ThreadDrawer,Claude,Codex,Tauri,TypeScript,JavaScript,React,GitHub,SenseVoice,Linux,macOS,README";
/// As many of the latest levels are kept, one each 100 ms: as wide as the box gets.
const LEVELS: usize = 160;
const FADE: f32 = 0.36;

/// What is being said into a chat's box.
struct Take {
    panel: String,
    /// Where in its draft.
    at: usize,
    since: Option<Instant>,
    /// Asked to end: the last of it is being read.
    ending: bool,
    levels: VecDeque<f32>,
    /// Settled at a pause, and a guess at the rest.
    said: String,
    guess: String,
    /// So much of the two was there before the latest came, which fades in; how often some came.
    old: usize,
    came: u32,
    /// How many levels came: what breathes goes by it.
    ticks: u32,
    /// Let go of, the program ends, and the microphone with it.
    to: Option<Box<dyn Write>>,
    from: Receiver<Value>,
}

#[derive(Default)]
pub struct Voice {
    take: Option<Take>,
    /// The model being got: of how much, and the program that does.
    coming: Option<(u64, u64, Child, Receiver<Value>)>,
    failed: String,
    /// Asked before it is deleted.
    sure: bool,
    /// Wanted, and not there: Settings opens where it can be got.
    wanted: bool,
    lit: Option<Instant>,
}

/// On this computer, whichever's Recursion the window is of.
fn model() -> Option<PathBuf> {
    let home = std::env::var_os("RECURSION_HOME").map(PathBuf::from).or_else(|| Some(std::env::home_dir()?.join(".recursion")))?;
    Some(home.join("models").join(MODEL))
}

/// It is moved to its place whole.
fn there() -> bool {
    model().is_some_and(|d| d.join("tokens.txt").is_file())
}

fn begin(args: &[&str], waker: Waker) -> std::io::Result<(Child, Receiver<Value>)> {
    let (at, model) = (crate::web::beside("recursion-stt").ok_or(std::io::ErrorKind::NotFound)?, model().ok_or(std::io::ErrorKind::NotFound)?);
    let mut child = Command::new(at).args(args).arg("--model").arg(model).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
    let out = child.stdout.take().expect("piped");
    let (tx, from) = channel();
    crate::sys::thread::Builder::new().name("voice".into()).spawn(move || {
        for l in std::io::BufReader::new(out).lines().map_while(Result::ok) {
            if serde_json::from_str(&l).is_ok_and(|v: Value| tx.send(v).is_err()) {
                break;
            }
            waker.wake();
        }
        let _ = tx.send(json!({ "end": true }));
        waker.wake();
    })?;
    Ok((child, from))
}

/// Not left behind as a dead one.
fn reap(mut child: Child) {
    let _ = crate::sys::thread::Builder::new().name("voice".into()).spawn(move || child.wait());
}

/// `new` between `before` and `after`: a space only between words of Latin letters.
fn gaps(before: &str, new: &str, after: &str) -> [&'static str; 2] {
    let gap = |a: Option<char>, b: Option<char>| match (a, b) {
        (Some(a), Some(b)) if (a.is_ascii_alphanumeric() || ".,!?_".contains(a)) && (b.is_ascii_alphanumeric() || b == '_') => " ",
        _ => "",
    };
    [gap(before.chars().next_back(), new.chars().next()), gap(new.chars().next_back(), after.chars().next())]
}

fn put(text: &mut String, at: usize, new: &str) -> usize {
    let at = place(text, at);
    let [a, b] = gaps(&text[..at], new, &text[at..]);
    text.insert_str(at, &format!("{a}{new}{b}"));
    at + a.len() + new.len()
}

/// The draft may have changed since.
fn place(text: &str, at: usize) -> usize {
    (0..=at.min(text.len())).rev().find(|i| text.is_char_boundary(*i)).unwrap_or(0)
}

fn why(e: &str) -> String {
    match e {
        "no-mic" => tr!("找不到麥克風").into(),
        "muted" => tr!("麥克風沒有聲音：可能被靜音了，或系統沒有允許 Recursion 用它").into(),
        "model" => tr!("語音模型讀不出來，請到「設定 › 軟體資訊」刪掉再下載一次").into(),
        e => tr!("語音輸入停住了：{e}"),
    }
}

impl Window {
    /// Whether the box of this chat is being spoken into.
    pub fn speaking(&self, panel: &str) -> bool {
        self.voice.take.as_ref().is_some_and(|t| t.panel == panel)
    }

    /// The box's edge while it is: it breathes, a step with each level heard, and asks for no frames of its own.
    pub fn breath(&self, ink: cpui::Color) -> cpui::Color {
        let at = self.voice.take.as_ref().map_or(0, |t| t.ticks) as f32 / 24.0;
        ink.alpha(if crate::look::still() { 0.4 } else { 0.3 - 0.15 * (at * std::f32::consts::TAU).cos() })
    }

    fn speak(&mut self, ui: &Ui<'_>, panel: &str, at: usize) {
        if !there() {
            self.voice.wanted = true;
            return;
        }
        match begin(&["--dictate", "--words", WORDS], ui.waker()) {
            Ok((mut child, from)) => {
                let to = child.stdin.take().map(|s| Box::new(s) as Box<dyn Write>);
                reap(child);
                self.take(panel, at, to, from);
            }
            Err(e) => self.acts.push(crate::view::Act::Say(why(&e.to_string()))),
        }
    }

    fn take(&mut self, panel: &str, at: usize, to: Option<Box<dyn Write>>, from: Receiver<Value>) {
        self.voice.take = Some(Take { panel: panel.into(), at, since: None, ending: false, levels: VecDeque::new(), said: String::new(), guess: String::new(), old: 0, came: 0, ticks: 0, to, from });
    }

    /// Each frame: what was heard since, and how much of the model came.
    pub fn hears(&mut self, ui: &mut Ui<'_>) {
        if std::mem::take(&mut self.voice.wanted) {
            self.voice.lit = Some(Instant::now());
            self.open_settings(ui, crate::settings::Page::About);
        }
        self.coming();
        let Some(t) = &mut self.voice.take else { return };
        let mut done = None;
        for m in t.from.try_iter() {
            if let Some(n) = m["level"].as_u64() {
                t.levels.push_back(n as f32 / 1000.0);
                t.ticks += 1;
                if t.levels.len() > LEVELS {
                    t.levels.pop_front();
                }
            } else if m["on"] == true {
                t.since = Some(Instant::now());
            } else if let Some(said) = m["said"].as_str() {
                let was = format!("{}{}", t.said, t.guess);
                (t.said, t.guess) = (said.into(), m["guess"].as_str().unwrap_or_default().into());
                let now = format!("{}{}", t.said, t.guess);
                let same = was.char_indices().zip(now.chars()).find(|((_, a), b)| a != b).map_or(was.len().min(now.len()), |((i, _), _)| i);
                (t.old, t.came) = (same, t.came + 1);
            } else if let Some(text) = m["text"].as_str() {
                done = Some((text.trim().to_string(), None));
                break;
            } else if m["error"].is_string() || m["end"] == true {
                // What was shown is kept, not lost with it.
                done = Some((format!("{}{}", t.said, t.guess).trim().to_string(), Some(why(m["error"].as_str().unwrap_or("recursion-stt")))));
                break;
            }
        }
        let Some((text, wrong)) = done else { return };
        let t = self.voice.take.take().expect("there");
        if !text.is_empty() {
            let end = put(&mut self.drafts.entry(t.panel.clone()).or_default().text, t.at, &text);
            if self.open.as_deref() == Some(&t.panel) {
                self.mention.point(end);
            }
        } else if self.open.as_deref() == Some(&t.panel) {
            self.mention.point(t.at);
        }
        if let Some(e) = wrong {
            self.acts.push(crate::view::Act::Say(e));
        }
        ui.request_repaint();
    }

    /// Where the words are written, while they are said: as the box shows them, but not to be typed in.
    pub fn spoken(&mut self, ui: &mut Ui<'_>, text: &str, tall: f32, l: Look) -> cpui::Response {
        let Some(t) = &self.voice.take else { unreachable!("asked by `speaking`") };
        let (before, after) = text.split_at(place(text, t.at));
        let new = format!("{}{}", t.said, t.guess);
        let [a, b] = if new.is_empty() { [""; 2] } else { gaps(before, &new, after) };
        let fg = ui.theme().foreground;
        let fade = 1.0 - (t.came as f32 - ui.animate_with("said", t.came as f32, cpui::Motion::new(FADE).linear())).clamp(0.0, 1.0);
        let inner = |ui: &mut Ui<'_>| {
            if text.is_empty() && new.is_empty() {
                let hint = if t.since.is_none() { tr!("正在開啟麥克風…") } else { tr!("請說話…") };
                ui.text(hint).text_size(15).text_color(l.dim2);
                return;
            }
            ui.rich_text::<()>(|x| {
                x.text(before);
                x.text(a);
                let old = place(&new, t.old);
                x.text(&new[..old]);
                x.text(&new[old..]).text_color(fg.alpha(fade));
                x.text(b);
                x.text(after);
            }).text_size(15).w_fill();
        };
        let (_, r) = ui.column().w_fill().children_with_response(|ui| {
            let s = ui.scroll().w_fill().stick_to_end();
            if tall > 0.0 { s.h(tall).children(inner) } else { s.max_h(220).children(inner) };
        });
        r
    }

    /// The microphone beside the arrow. `at`: where the caret is.
    pub fn microphone(&mut self, ui: &mut Ui<'_>, panel: &str, at: usize) {
        // A browser can't run the program that turns speech into words.
        if crate::sys::WEB {
            return;
        }
        let can = self.voice.take.is_none();
        if tool_if(ui, icons::MIC, tr!("語音輸入（在這台電腦上轉成文字）"), false, can).clicked() {
            self.speak(ui, panel, at);
        }
    }

    /// In place of the buttons under the words, while they are said: for how long, how loud, and to end it.
    pub fn wave(&mut self, ui: &mut Ui<'_>, l: Look, here: bool) {
        let Some(t) = &mut self.voice.take else { return };
        let secs = t.since.map_or(0, |s| s.elapsed().as_secs());
        ui.row().w_fill().pl(7).pr(10).gap(12).items_center().children(|ui| {
            ui.row().min_w(30).children(|ui| drop(ui.text(format!("{}:{:02}", secs / 60, secs % 60)).tabular_nums(true).text_size(12.5).text_color(l.dim)));
            if t.ending {
                ui.text(tr!("正在轉成文字…")).text_size(12.5).text_color(l.dim);
            }
            let (levels, ink) = (&t.levels, ui.theme().foreground.alpha(if t.ending { 0.35 } else { 0.7 }));
            ui.canvas(Sizing::FILL, 26).pointer_events_none().aria_label(tr!("錄音中")).paint(|p| {
                let (w, n) = (p.size().0, (p.size().0 / 5.0) as usize);
                for i in 0..n {
                    // The latest at the right; a dot where there is none yet.
                    let v = levels.len().checked_sub(i + 1).map_or(0.0, |k| levels[k]);
                    let h = ((v * 3.0).min(1.0).sqrt() * 24.0).max(2.0);
                    p.rounded(cpui::Rect::new(w - 2.0 - i as f32 * 5.0, 13.0 - h / 2.0, 2.0, h), 1.0, ink);
                }
            });
        });
        let mut end = tool(ui, icons::STOP, tr!("停止並寫入（Enter）"), true).clicked();
        if here {
            end |= !ui.input().shift && ui.take_key(Key::Enter);
            if ui.take_key(Key::Escape) {
                let at = t.at;
                self.voice.take = None;
                self.mention.point(at);
                ui.request_repaint();
                return;
            }
        }
        if end && !std::mem::replace(&mut t.ending, true) {
            // It says so itself if it is gone.
            let _ = t.to.as_mut().map(|to| to.write_all(b"stop\n").and_then(|_| to.flush()));
        }
    }

    fn coming(&mut self) {
        let Some((got, total, _, from)) = &mut self.voice.coming else { return };
        let mut over = false;
        for m in from.try_iter() {
            if let (Some(g), Some(t)) = (m["got"].as_u64(), m["total"].as_u64()) {
                (*got, *total) = (g, t);
            } else {
                over = true;
                if let Some(e) = m["error"].as_str() {
                    self.voice.failed = e.into();
                } else if m["end"] == true && !there() {
                    self.voice.failed = "recursion-stt".into();
                }
                break;
            }
        }
        if over {
            self.voice.coming.take().into_iter().for_each(|c| reap(c.2));
        }
    }

    /// In Settings: the model, got and deleted there.
    pub fn voice_box(&mut self, ui: &mut Ui<'_>, l: Look) {
        if crate::sys::WEB {
            return;
        }
        let (v, there) = (&mut self.voice, there());
        let mb = |n: u64| (n as f64 / 1e6).round();
        // Brought here for it.
        let lit = v.lit.is_some_and(|t| t.elapsed() < Duration::from_secs(12)) && v.coming.is_none() && !there;
        let edge = if lit { ui.theme().foreground.alpha(0.45) } else { l.line };
        ui.row().w_fill().px(16).py(14).gap(16).items_center().rounded(10).border(1, edge).children(|ui| {
            ui.column().w_fill().gap(6).children(|ui| {
                ui.text(tr!("語音輸入模型")).text_size(13).font_semibold();
                let line = if there { tr!("已下載。按輸入框裡送出旁邊的麥克風，就能在這台電腦上把語音轉成文字，不用網路。") } else { tr!("輸入框裡的麥克風要用它，在這台電腦上把語音轉成文字。約 240 MB，只需下載一次。") };
                crate::settings::hint(ui, l, line);
                if let Some((got, total, ..)) = &v.coming {
                    ui.progress((*total > 0).then(|| *got as f64 / *total as f64));
                    ui.text(format!("{} / {} MB", mb(*got), mb(*total))).mono().text_size(12).text_color(l.dim);
                } else if !v.failed.is_empty() {
                    crate::settings::hint(ui, l, &tr!("下載失敗：{}", v.failed));
                }
            });
            if v.coming.is_some() {
                if crate::settings::small(ui, tr!("取消下載"), true) {
                    if let Some((_, _, mut c, _)) = v.coming.take() {
                        let _ = c.kill();
                        reap(c);
                    }
                }
            } else if !there {
                if ui.button(tr!("下載模型")).primary().small().clicked() {
                    v.failed.clear();
                    match begin(&["--fetch"], ui.waker()) {
                        Ok((c, from)) => v.coming = Some((0, 0, c, from)),
                        Err(e) => v.failed = e.to_string(),
                    }
                }
            } else if !v.sure {
                v.sure = crate::settings::small(ui, tr!("刪除模型"), v.take.is_none());
            } else if ui.button(tr!("確定刪除？")).danger().small().clicked() {
                v.sure = false;
                if let Some(Err(e)) = model().map(crate::sys::fs::remove_dir_all) {
                    v.failed = e.to_string();
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::tests::sample;
    use cpui::accesskit::Role;
    use cpui_test::Harness;
    use std::sync::{mpsc::Sender, Arc, Mutex};

    /// What recursion-stt is told.
    #[derive(Clone, Default)]
    struct Told(Arc<Mutex<Vec<u8>>>);
    impl Write for Told {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn begun(h: &mut Harness<Window>, at: usize) -> (Told, Sender<Value>) {
        let (told, (tx, from)) = (Told::default(), channel());
        h.app.take("p", at, Some(Box::new(told.clone())), from);
        h.frame();
        (told, tx)
    }

    fn picture(h: &Harness<Window>, name: &str) {
        if std::env::var_os("CPUI_UPDATE_SNAPSHOTS").is_some() {
            h.assert_snapshot(name);
        }
    }

    #[test]
    fn what_is_said_is_shown_as_it_comes_and_put_where_the_caret_was() {
        let mut h = sample();
        h.settle();
        h.type_text("先看，再說");
        h.settle();
        picture(&h, "voice-before");
        let (told, tx) = begun(&mut h, "先看，".len());
        for i in 0..70 {
            tx.send(json!({ "level": (i * 37) % 300 })).unwrap();
        }
        tx.send(json!({ "on": true })).unwrap();
        tx.send(json!({ "said": "把 README 改好。", "guess": "然後跑" })).unwrap();
        h.advance(Duration::from_millis(600));
        assert!(h.find(Role::Label, "先看，把 README 改好。然後跑再說").is_some());
        assert!(h.find(Role::Button, "白板").is_none() && h.find(Role::Button, "停止並寫入（Enter）").is_some());
        assert_eq!(h.app.drafts["p"].text, "先看，再說", "not yet the draft");
        picture(&h, "voice");
        h.key(Key::Enter);
        h.key(Key::Enter);
        assert_eq!(told.0.lock().unwrap().as_slice(), b"stop\n", "once");
        assert!(h.find(Role::Label, "正在轉成文字…").is_some());
        tx.send(json!({ "text": "把 README 改好。然後跑測試。" })).unwrap();
        h.settle();
        assert_eq!(h.app.drafts["p"].text, "先看，把 README 改好。然後跑測試。再說");
        assert!(!h.app.sent.borrow().iter().any(|m| m["t"] == "ws_send"), "never sent by itself");
        // The caret is after it.
        h.type_text("！");
        h.settle();
        assert_eq!(h.app.drafts["p"].text, "先看，把 README 改好。然後跑測試。！再說");
    }

    #[test]
    fn escape_drops_it_and_stops_no_agent() {
        let mut h = sample();
        h.app.model.chats.get_mut("p").unwrap().members[0].status = "thinking".into();
        h.advance(Duration::from_millis(300));
        let (told, tx) = begun(&mut h, 0);
        tx.send(json!({ "said": "", "guess": "不要了" })).unwrap();
        h.advance(Duration::from_millis(300));
        h.key(Key::Escape);
        h.advance(Duration::from_millis(300));
        assert!(!h.app.speaking("p") && h.app.drafts["p"].text.is_empty());
        assert!(tx.send(json!({})).is_err() && Arc::strong_count(&told.0) == 1, "let go of, it ends");
        assert!(!h.app.sent.borrow().iter().any(|m| m["t"] == "ws_stop"));
    }

    #[test]
    fn what_was_shown_is_kept_when_it_fails_whichever_chat_is_open() {
        let mut h = sample();
        h.settle();
        let (_told, tx) = begun(&mut h, 0);
        tx.send(json!({ "said": "Hello", "guess": "" })).unwrap();
        h.settle();
        h.app.open(crate::home::DASHBOARD);
        h.advance(Duration::from_millis(300));
        tx.send(json!({ "end": true })).unwrap();
        h.advance(Duration::from_millis(300));
        assert_eq!(h.app.drafts["p"].text, "Hello");
        assert!(h.find(Role::Label, "語音輸入停住了：recursion-stt").is_some());
    }

    #[test]
    fn words_go_between_words() {
        let into = |text: &str, at: usize, new: &str| {
            let mut t = text.to_string();
            let end = put(&mut t, at, new);
            (t, end)
        };
        assert_eq!(into("see it", 4, "all of"), ("see all of it".into(), 10));
        assert_eq!(into("看完", 3, "README"), ("看README完".into(), 9));
        assert_eq!(into("看完", 4, "了"), ("看了完".into(), 6), "never within a letter");
        assert_eq!(into("", 9, "Hi"), ("Hi".into(), 2));
    }

    /// By the button, with recursion-stt itself: `PLAY` begins what the microphone hears (a virtual one).
    #[test]
    #[ignore = "needs a microphone and the model"]
    fn dictated_for_real() {
        let mut h = sample();
        h.settle();
        h.click(cpui::accesskit::Role::Button, "語音輸入（在這台電腦上轉成文字）");
        let until = |h: &mut Harness<Window>, what: &str, f: &dyn Fn(&Window) -> bool| {
            let t = Instant::now();
            while !f(&h.app) {
                assert!(t.elapsed() < Duration::from_secs(20), "never: {what}");
                h.frame();
                crate::sys::thread::sleep(Duration::from_millis(15));
            }
            eprintln!("{what}: {} ms", t.elapsed().as_millis());
        };
        until(&mut h, "on", &|w| w.voice.take.as_ref().expect("begun").since.is_some());
        let mut play = Command::new("sh").arg("-c").arg(std::env::var("PLAY").unwrap()).spawn().unwrap();
        until(&mut h, "words", &|w| !w.voice.take.as_ref().unwrap().guess.is_empty());
        until(&mut h, "settled", &|w| !w.voice.take.as_ref().unwrap().said.is_empty());
        let _ = play.wait();
        picture(&h, "voice-real");
        h.key(Key::Enter);
        until(&mut h, "written", &|w| w.voice.take.is_none());
        eprintln!("{}", h.app.drafts["p"].text);
        assert!(!h.app.drafts["p"].text.is_empty());
    }
}
