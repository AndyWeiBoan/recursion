//! Recursion's chats in a native window drawn with CPUI (issue #73), joined to the daemon there is.

mod daemon;
mod markdown;
mod model;
mod view;

use cpui::{Color, Options, Theme};
use std::path::PathBuf;

/// The app's Default Dark (ui/src/themes.ts).
fn dark() -> Theme {
    let mut t = Theme::dark();
    t.background = Color::hex(0x1d1e22);
    t.surface = Color::hex(0x2b2c32);
    t.muted = Color::hex(0x26272c);
    t.foreground = Color::hex(0xe8e8ea);
    t.muted_foreground = Color::hex(0x8d8f98);
    t.with_accent(Color::hex(0xe8714a))
}

fn light() -> Theme {
    Theme::light().with_accent(Color::hex(0xc2501f))
}

fn main() {
    // Never the Recursion in use unless said so: what is written here goes to real agents.
    let live = std::env::args().any(|a| a == "--live");
    let home = match (std::env::var_os("RECURSION_HOME"), live) {
        (Some(h), _) => PathBuf::from(h),
        (None, true) => std::env::home_dir().expect("no home dir").join(".recursion"),
        (None, false) => {
            eprintln!("Which daemon? RECURSION_HOME=<its folder>, or --live for the Recursion in use. `pnpm dev:cpui` starts a test one.");
            std::process::exit(2);
        }
    };
    let title = if live { "Recursion (CPUI)" } else { "[DEV] Recursion (CPUI)" };
    let options = Options::new(title).app_id("recursion-cpui").size(1200, 800).min_size(480, 360).themes(light(), dark());
    if let Err(e) = cpui::run(options, view::Window::new(home)) {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
