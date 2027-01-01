//! The language the window speaks: its own words are written in the code in Traditional Chinese, and
//! `tr!` (tr/src/lib.rs) has their translations, from `locales/<code>.json`. Which one is the daemon's
//! to keep (`set_lang`); its messages, in the same language, come from `locales/` of the project.

/// Codes and own names; the first is the code's own. A new file in `locales/` is one more.
const OWN: (&str, &str) = ("zh-TW", "繁體中文");
const OTHERS: &[(&str, &str)] = recursion_tr::languages!();
/// Built again when they change.
const _: &str = include_str!("../locales/en.json");

#[cfg(not(test))]
static NOW: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
// Tests run beside each other.
#[cfg(test)]
thread_local!(static NOW: std::cell::Cell<u8> = const { std::cell::Cell::new(0) });

pub fn now() -> u8 {
    #[cfg(not(test))]
    return NOW.load(std::sync::atomic::Ordering::Relaxed);
    #[cfg(test)]
    NOW.get()
}

fn set(i: u8) {
    #[cfg(not(test))]
    NOW.store(i, std::sync::atomic::Ordering::Relaxed);
    #[cfg(test)]
    NOW.set(i);
}

pub fn all() -> impl Iterator<Item = (&'static str, &'static str)> {
    std::iter::once(OWN).chain(OTHERS.iter().copied())
}

pub fn code() -> &'static str {
    all().nth(now() as usize).map_or("en", |x| x.0)
}

/// The best there is for those wanted, best first: the same, else of the same language, else English
/// (`pick` of the daemon's i18n.rs).
pub fn pick<'a>(wanted: impl IntoIterator<Item = &'a str>) -> &'static str {
    let norm = |s: &str| s.split('.').next().unwrap_or("").replace('_', "-").to_lowercase();
    let base = |s: &str| s.split('-').next().unwrap_or("").to_string();
    for w in wanted.into_iter().map(norm).filter(|w| !w.is_empty()) {
        let same = all().find(|(c, _)| norm(c) == w).or_else(|| all().find(|(c, _)| base(&norm(c)) == base(&w)));
        if let Some((c, _)) = same {
            return c;
        }
    }
    "en"
}

/// The system's.
pub fn system() -> &'static str {
    // The tests know the words by the code's own.
    if cfg!(test) {
        return OWN.0;
    }
    static IT: std::sync::OnceLock<&str> = std::sync::OnceLock::new();
    IT.get_or_init(|| {
        let mut wanted: Vec<String> = vec![];
        if cfg!(target_os = "macos") {
            // An app opened from the Dock gets no LANG.
            if let Ok(o) = std::process::Command::new("defaults").args(["read", "-g", "AppleLanguages"]).output() {
                wanted.extend(String::from_utf8_lossy(&o.stdout).lines().map(|l| l.trim().trim_matches(['"', ',', '(', ')']).to_string()));
            }
        }
        #[cfg(target_arch = "wasm32")]
        wanted.extend(web_sys::window().into_iter().flat_map(|w| w.navigator().languages().iter().collect::<Vec<_>>()).filter_map(|l| l.as_string()));
        wanted.extend(["LC_ALL", "LC_MESSAGES", "LANG"].iter().filter_map(|v| std::env::var(v).ok()).filter(|v| v != "C" && v != "POSIX"));
        pick(wanted.iter().map(String::as_str))
    })
}

/// What was chosen, "" for the system's: whether that changed anything.
pub fn choose(lang: &str) -> bool {
    let code = if lang.is_empty() { system() } else { pick([lang]) };
    let i = all().position(|(c, _)| c == code).unwrap_or(0) as u8;
    let was = now();
    set(i);
    was != i
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_language_is_the_nearest() {
        assert_eq!(pick(["zh_TW.UTF-8"]), "zh-TW");
        assert_eq!(pick(["zh-HK"]), "zh-TW");
        assert_eq!(pick(["fr-FR", "en-US"]), "en");
        assert_eq!(pick(["xx"]), "en");
    }

    #[test]
    fn words_are_said_in_it() {
        assert!(!choose("zh-TW"));
        let n = 1;
        assert_eq!((tr!("刪除"), tr!("{} 檔", n).as_str(), tr!("（{}）", n).as_str()), ("刪除", "1 檔", "（1）"));
        assert!(choose("en"));
        assert_eq!((tr!("刪除"), tr!("{} 檔", n).as_str(), tr!("{} 檔", 2).as_str()), ("Delete", "1 file", "2 files"));
        let (from, to) = (3, 4);
        assert_eq!(tr!("封存 #{from}–#{to}（{n} 則）？"), "Archive #3–#4 (1 message)?");
        assert_eq!(tr!("封存 #{from}–#{to}（{n} 則）？", n = 2), "Archive #3–#4 (2 messages)?");
    }
}
