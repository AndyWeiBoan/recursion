//! Recursion's chats in a native window drawn with CPUI (issue #73), joined to the daemon there is.

// The window's words, in the human's language.
#[macro_use]
extern crate recursion_tr;

mod board;
mod books;
mod browse;
mod cards;
mod scene;
mod changes;
mod chat;
mod composer;
mod context;
mod daemon;
mod dash;
mod extras;
mod file_icons;
mod find;
mod gear;
mod home;
mod hosts;
mod i18n;
mod icons;
mod join;
mod know;
mod look;
mod map;
#[cfg(all(target_os = "macos", not(test)))]
mod mac;
mod markdown;
mod markup;
mod openui;
#[cfg(target_arch = "wasm32")]
mod page;
mod plan;
mod quote;
mod syntax;
mod materials;
mod media;
mod model;
mod play;
mod recaps;
mod remote;
mod settings;
mod side;
mod sys;
mod split;
mod term;
mod themes;
mod server;
mod stuck;
mod token;
mod tabs;
mod tasks;
mod update;
mod view;
mod voice;
mod web;
mod wiki;

use cpui::Options;
use std::path::PathBuf;

/// Whether nothing draws a title bar over the window here, so that it draws its own lights: a tiling
/// compositor on Linux.
pub fn bare() -> bool {
    const TILING: [&str; 10] = ["niri", "hyprland", "sway", "river", "i3", "qtile", "dwl", "bspwm", "xmonad", "awesome"];
    cfg!(target_os = "linux")
        && ["XDG_CURRENT_DESKTOP", "XDG_SESSION_DESKTOP", "DESKTOP_SESSION"]
            .iter()
            .filter_map(|k| std::env::var(k).ok())
            .any(|v| v.to_lowercase().split(':').any(|d| TILING.contains(&d)))
}

/// In a browser's page: web/index.html begins it with the fonts, which a page can't look up.
#[cfg(target_arch = "wasm32")]
fn main() {}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn begin(fonts: Vec<js_sys::Uint8Array>) {
    let host = remote::page();
    let mut window = view::Window::new(sys::HOME.into(), false);
    window.far = Some(host);
    look::FONTS.with(|f| f.replace(fonts.iter().map(|b| &*Box::leak(b.to_vec().into_boxed_slice())).collect()));
    let [light, dark] = look::pair(look::chosen(Some(&window.prefs.theme)));
    let options = Options::new("Recursion").themes(look::theme(light), look::theme(dark)).fonts(look::fonts(&window.prefs.font, &window.prefs.mono));
    if let Err(e) = cpui::run(options, window) {
        web_sys::console::error_1(&e.to_string().into());
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn main() {
    // An AppImage stays mounted while anyone has the pipe it was begun with: not the daemon and the
    // window begun from here, which outlive it.
    #[cfg(target_os = "linux")]
    unsafe {
        libc::syscall(libc::SYS_close_range, 3u32, u32::MAX, libc::CLOSE_RANGE_CLOEXEC);
    }
    // Never the Recursion in use unless said so: what is written here goes to real agents.
    // One installed, its daemon beside it, is the Recursion in use.
    let live = std::env::args().any(|a| a == "--live") || update::whole();
    let home = match (std::env::var_os("RECURSION_HOME"), live) {
        (Some(h), _) => PathBuf::from(h),
        (None, true) => std::env::home_dir().expect("no home dir").join(".recursion"),
        (None, false) => {
            eprintln!("Which daemon? RECURSION_HOME=<its folder>, or --live for the Recursion in use. `pnpm dev:cpui` starts a test one.");
            std::process::exit(2);
        }
    };
    // A trial of updating, its releases no real ones: never on the Recursion in use.
    if env!("TRIAL") == "true" && std::env::var_os("RECURSION_TRIAL_ALONE").is_none() && std::env::home_dir().is_none_or(|h| h.join(".recursion") == home || h.join(".recursion").canonicalize().ok() == home.canonicalize().ok()) {
        eprintln!("A trial build: RECURSION_HOME=<a folder of its own>");
        std::process::exit(2);
    }
    // Another computer's, reached over SSH: its own window, with a folder of its own beside this one's data.
    let whole = update::whole();
    let far = std::env::args().skip_while(|a| a != "--remote").nth(1);
    let home = match &far {
        Some(host) => match remote::begin(&home, host) {
            Ok(h) => h,
            Err(e) => {
                eprintln!("{host}: {e}");
                std::process::exit(2);
            }
        },
        None => home,
    };
    let mut window = view::Window::new(home, bare());
    window.far = far;
    let [light, dark] = look::pair(look::chosen(Some(&window.prefs.theme)));
    let title = if whole { "Recursion" } else if live { "Recursion (CPUI)" } else { "[DEV] Recursion (CPUI)" };
    let title = window.far.as_ref().map_or(title.to_string(), |h| format!("{title} — {h}"));
    let options = Options::new(title).app_id(if whole { "Recursion" } else { "recursion-cpui" }).size(1280, 820).min_size(560, 400).themes(look::theme(light), look::theme(dark)).integrated_title_bar(true).decorations(!bare());
    let options = options.fonts(look::fonts(&window.prefs.font, &window.prefs.mono));
    if let Err(e) = cpui::run(options, window) {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
