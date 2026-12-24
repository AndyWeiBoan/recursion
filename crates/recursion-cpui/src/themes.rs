//! The app's color themes. Written by scripts/cpui-themes.mjs from ui/src/themes.ts.

use cpui::Color;

pub struct Palette {
    pub id: &'static str,
    pub name: &'static str,
    pub dark: bool,
    pub bg: Color,
    pub side: Color,
    pub raised: Color,
    pub fg: Color,
    pub dim: Color,
    pub accent: Color,
    pub ok: Color,
    pub err: Color,
    pub warn: Color,
    /// A terminal's ground, blue and words.
    pub term: [Color; 3],
}

/// A dark one and a light one, as the system is.
pub struct Family {
    pub id: &'static str,
    pub name: &'static str,
    pub dark: &'static str,
    pub light: &'static str,
    pub sub: &'static str,
}

#[rustfmt::skip]
pub const THEMES: &[Palette] = &[
    Palette { id: "default-dark", name: "Default Dark", dark: true, bg: Color::hex(0x1d1e22), side: Color::hex(0x26272c), raised: Color::hex(0x2b2c32), fg: Color::hex(0xe8e8ea), dim: Color::hex(0x8d8f98), accent: Color::hex(0xe8714a), ok: Color::hex(0x4fae7a), err: Color::hex(0xe05a4f), warn: Color::hex(0xf6c177), term: [Color::hex(0x1d1e22), Color::hex(0x6aa6ff), Color::hex(0xe6e6e8)] },
    Palette { id: "default-light", name: "Default Light", dark: false, bg: Color::hex(0xffffff), side: Color::hex(0xf3f3f4), raised: Color::hex(0xf4f4f5), fg: Color::hex(0x18181b), dim: Color::hex(0x5b5c64), accent: Color::hex(0xc2501f), ok: Color::hex(0x1a7f4b), err: Color::hex(0xcc3439), warn: Color::hex(0xa15c00), term: [Color::hex(0xf7f7f8), Color::hex(0x0550ae), Color::hex(0x18181b)] },
    Palette { id: "tokyo-night", name: "Tokyo Night", dark: true, bg: Color::hex(0x1a1b26), side: Color::hex(0x16161e), raised: Color::hex(0x24283b), fg: Color::hex(0xc0caf5), dim: Color::hex(0x737aa2), accent: Color::hex(0x7aa2f7), ok: Color::hex(0x9ece6a), err: Color::hex(0xf7768e), warn: Color::hex(0xe0af68), term: [Color::hex(0x1a1b26), Color::hex(0x7aa2f7), Color::hex(0xc0caf5)] },
    Palette { id: "tokyo-night-day", name: "Tokyo Night Day", dark: false, bg: Color::hex(0xe1e2e7), side: Color::hex(0xd0d5e3), raised: Color::hex(0xc4c8da), fg: Color::hex(0x3760bf), dim: Color::hex(0x6172b0), accent: Color::hex(0x2e7de9), ok: Color::hex(0x587539), err: Color::hex(0xf52a65), warn: Color::hex(0x8c6c3e), term: [Color::hex(0xe1e2e7), Color::hex(0x2e7de9), Color::hex(0x3760bf)] },
    Palette { id: "catppuccin-mocha", name: "Catppuccin Mocha", dark: true, bg: Color::hex(0x1e1e2e), side: Color::hex(0x181825), raised: Color::hex(0x313244), fg: Color::hex(0xcdd6f4), dim: Color::hex(0xa6adc8), accent: Color::hex(0xcba6f7), ok: Color::hex(0xa6e3a1), err: Color::hex(0xf38ba8), warn: Color::hex(0xf9e2af), term: [Color::hex(0x1e1e2e), Color::hex(0x89b4fa), Color::hex(0xcdd6f4)] },
    Palette { id: "catppuccin-latte", name: "Catppuccin Latte", dark: false, bg: Color::hex(0xeff1f5), side: Color::hex(0xe6e9ef), raised: Color::hex(0xccd0da), fg: Color::hex(0x4c4f69), dim: Color::hex(0x6c6f85), accent: Color::hex(0x8839ef), ok: Color::hex(0x40a02b), err: Color::hex(0xd20f39), warn: Color::hex(0xdf8e1d), term: [Color::hex(0xeff1f5), Color::hex(0x1e66f5), Color::hex(0x4c4f69)] },
    Palette { id: "nord", name: "Nord", dark: true, bg: Color::hex(0x2e3440), side: Color::hex(0x272c36), raised: Color::hex(0x3b4252), fg: Color::hex(0xeceff4), dim: Color::hex(0xa3abb9), accent: Color::hex(0x88c0d0), ok: Color::hex(0xa3be8c), err: Color::hex(0xbf616a), warn: Color::hex(0xebcb8b), term: [Color::hex(0x2e3440), Color::hex(0x81a1c1), Color::hex(0xd8dee9)] },
    Palette { id: "gruvbox-dark", name: "Gruvbox Dark", dark: true, bg: Color::hex(0x282828), side: Color::hex(0x1d2021), raised: Color::hex(0x3c3836), fg: Color::hex(0xebdbb2), dim: Color::hex(0xa89984), accent: Color::hex(0xfe8019), ok: Color::hex(0xb8bb26), err: Color::hex(0xfb4934), warn: Color::hex(0xfabd2f), term: [Color::hex(0x282828), Color::hex(0x458588), Color::hex(0xebdbb2)] },
    Palette { id: "dracula", name: "Dracula", dark: true, bg: Color::hex(0x282a36), side: Color::hex(0x21222c), raised: Color::hex(0x44475a), fg: Color::hex(0xf8f8f2), dim: Color::hex(0xa0a3b8), accent: Color::hex(0xbd93f9), ok: Color::hex(0x50fa7b), err: Color::hex(0xff5555), warn: Color::hex(0xf1fa8c), term: [Color::hex(0x282a36), Color::hex(0xbd93f9), Color::hex(0xf8f8f2)] },
    Palette { id: "github-dark", name: "GitHub Dark", dark: true, bg: Color::hex(0x0d1117), side: Color::hex(0x010409), raised: Color::hex(0x21262d), fg: Color::hex(0xe6edf3), dim: Color::hex(0x9198a1), accent: Color::hex(0x4493f8), ok: Color::hex(0x3fb950), err: Color::hex(0xf85149), warn: Color::hex(0xd29922), term: [Color::hex(0x0d1117), Color::hex(0x58a6ff), Color::hex(0xe6edf3)] },
    Palette { id: "github-dark-dimmed", name: "GitHub Dark Dimmed", dark: true, bg: Color::hex(0x22272e), side: Color::hex(0x1c2128), raised: Color::hex(0x2d333b), fg: Color::hex(0xadbac7), dim: Color::hex(0x768390), accent: Color::hex(0x539bf5), ok: Color::hex(0x57ab5a), err: Color::hex(0xe5534b), warn: Color::hex(0xc69026), term: [Color::hex(0x22272e), Color::hex(0x539bf5), Color::hex(0xadbac7)] },
    Palette { id: "vscode-dark", name: "VS Code Dark", dark: true, bg: Color::hex(0x1f1f1f), side: Color::hex(0x181818), raised: Color::hex(0x2b2b2b), fg: Color::hex(0xcccccc), dim: Color::hex(0x9d9d9d), accent: Color::hex(0x0078d4), ok: Color::hex(0x2ea043), err: Color::hex(0xf85149), warn: Color::hex(0xcca700), term: [Color::hex(0x181818), Color::hex(0x2472c8), Color::hex(0xcccccc)] },
    Palette { id: "github-light", name: "GitHub Light", dark: false, bg: Color::hex(0xffffff), side: Color::hex(0xf6f8fa), raised: Color::hex(0xeff2f5), fg: Color::hex(0x1f2328), dim: Color::hex(0x59636e), accent: Color::hex(0x0969da), ok: Color::hex(0x1a7f37), err: Color::hex(0xd1242f), warn: Color::hex(0x9a6700), term: [Color::hex(0xf6f8fa), Color::hex(0x0969da), Color::hex(0x1f2328)] },
    Palette { id: "vscode-light", name: "VS Code Light", dark: false, bg: Color::hex(0xffffff), side: Color::hex(0xf8f8f8), raised: Color::hex(0xf2f2f2), fg: Color::hex(0x3b3b3b), dim: Color::hex(0x616161), accent: Color::hex(0x005fb8), ok: Color::hex(0x2ea043), err: Color::hex(0xe51400), warn: Color::hex(0xbf8803), term: [Color::hex(0xf8f8f8), Color::hex(0x0451a5), Color::hex(0x3b3b3b)] },
    Palette { id: "solarized-light", name: "Solarized Light", dark: false, bg: Color::hex(0xfdf6e3), side: Color::hex(0xeee8d5), raised: Color::hex(0xeee8d5), fg: Color::hex(0x586e75), dim: Color::hex(0x839496), accent: Color::hex(0x268bd2), ok: Color::hex(0x859900), err: Color::hex(0xdc322f), warn: Color::hex(0xb58900), term: [Color::hex(0xfdf6e3), Color::hex(0x268bd2), Color::hex(0x586e75)] },
    Palette { id: "claude-light", name: "Claude Light", dark: false, bg: Color::hex(0xf5f4ee), side: Color::hex(0xefede5), raised: Color::hex(0xe8e5db), fg: Color::hex(0x2b2a27), dim: Color::hex(0x73706a), accent: Color::hex(0xc96442), ok: Color::hex(0x4c7a4e), err: Color::hex(0xb53b2e), warn: Color::hex(0xa66a22), term: [Color::hex(0xfaf9f5), Color::hex(0x3d6fb4), Color::hex(0x2b2a27)] },
    Palette { id: "claude-gray", name: "Claude White Grey", dark: false, bg: Color::hex(0xffffff), side: Color::hex(0xf4f4f5), raised: Color::hex(0xefeff1), fg: Color::hex(0x1f1f22), dim: Color::hex(0x6b6b73), accent: Color::hex(0xc96442), ok: Color::hex(0x3f7a52), err: Color::hex(0xb53b2e), warn: Color::hex(0xa66a22), term: [Color::hex(0xfafafa), Color::hex(0x3d6fb4), Color::hex(0x1f1f22)] },
    Palette { id: "claude-dark", name: "Claude Dark", dark: true, bg: Color::hex(0x191919), side: Color::hex(0x252220), raised: Color::hex(0x2b2b2a), fg: Color::hex(0xece9e4), dim: Color::hex(0x9e9a94), accent: Color::hex(0xd97757), ok: Color::hex(0x8db78f), err: Color::hex(0xe0705f), warn: Color::hex(0xe0a55c), term: [Color::hex(0x1f1e1d), Color::hex(0x8aaee0), Color::hex(0xedeae3)] },
];

pub const FAMILIES: &[Family] = &[
    Family { id: "fam:default", name: "Default", dark: "default-dark", light: "default-light", sub: "Dark / Light" },
    Family { id: "fam:claude", name: "Claude", dark: "claude-dark", light: "claude-light", sub: "Dark / Light" },
    Family { id: "fam:tokyo-night", name: "Tokyo Night", dark: "tokyo-night", light: "tokyo-night-day", sub: "Night / Day" },
    Family { id: "fam:catppuccin", name: "Catppuccin", dark: "catppuccin-mocha", light: "catppuccin-latte", sub: "Mocha / Latte" },
    Family { id: "fam:github", name: "GitHub", dark: "github-dark", light: "github-light", sub: "Dark / Light" },
    Family { id: "fam:vscode", name: "VS Code", dark: "vscode-dark", light: "vscode-light", sub: "Dark / Light" },
];
