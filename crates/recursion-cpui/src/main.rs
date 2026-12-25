//! Recursion's chats in a native window drawn with CPUI (issue #73), joined to the daemon there is.

mod board;
mod books;
mod scene;
mod chat;
mod composer;
mod daemon;
mod dash;
mod extras;
mod home;
mod icons;
mod join;
mod know;
mod look;
mod markdown;
mod materials;
mod media;
mod model;
mod play;
mod recaps;
mod settings;
mod side;
mod term;
mod themes;
mod update;
mod view;
mod web;
mod wiki;

use cpui::{FontSpec, Options};
use std::path::PathBuf;

/// Whether nothing draws a title bar over the window here, so that it draws its own lights: a tiling
/// compositor on Linux (bare_window in src-tauri/src/lib.rs).
pub fn bare() -> bool {
    const TILING: [&str; 10] = ["niri", "hyprland", "sway", "river", "i3", "qtile", "dwl", "bspwm", "xmonad", "awesome"];
    cfg!(target_os = "linux")
        && ["XDG_CURRENT_DESKTOP", "XDG_SESSION_DESKTOP", "DESKTOP_SESSION"]
            .iter()
            .filter_map(|k| std::env::var(k).ok())
            .any(|v| v.to_lowercase().split(':').any(|d| TILING.contains(&d)))
}

fn main() {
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
    let window = view::Window::new(home, bare());
    let [light, dark] = look::pair(look::chosen(Some(&window.prefs.theme)));
    let title = if update::whole() { "Recursion" } else if live { "Recursion (CPUI)" } else { "[DEV] Recursion (CPUI)" };
    let options = Options::new(title).app_id(if update::whole() { "Recursion" } else { "recursion-cpui" }).size(1280, 820).min_size(560, 400).themes(look::theme(light), look::theme(dark)).integrated_title_bar(true).decorations(!bare());
    // The font the app writes in, where there is one; else the system's.
    let own = Some(&window.prefs.font).filter(|f| !f.is_empty() && FontSpec::Name((*f).clone()).check().is_ok());
    let name = own.map_or("PingFang TC", |f| f.as_str()).to_string();
    let pingfang = name == "PingFang TC";
    let font = FontSpec::Name(name);
    let there = font.check().is_ok();
    look::LOW.store(there && pingfang, std::sync::atomic::Ordering::Relaxed);
    let mut fonts = cpui::FontSet::default();
    term::fonts(&mut fonts);
    // For pictures of whiteboards, in the font the window has.
    let mut own = fonts.clone();
    if there {
        own.ui.insert(0, font.clone());
    }
    let _ = board::FONTS.set(own);
    let options = options.fonts(fonts);
    let options = if there { options.font(font) } else { options };
    if let Err(e) = cpui::run(options, window) {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
