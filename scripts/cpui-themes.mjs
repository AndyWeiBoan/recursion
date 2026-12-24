// Writes crates/recursion-cpui/src/themes.rs: the app's color themes (ui/src/themes.ts), for the
// CPUI window. Run it again when they change:
//
//   node scripts/cpui-themes.mjs
import { writeFileSync } from "node:fs";
import { FAMILIES, THEMES } from "../ui/src/themes.ts";

const c = (hex) => `Color::hex(0x${hex.slice(1, 7).toLowerCase()})`;
const s = JSON.stringify;
const ANSI = ["black", "red", "green", "yellow", "blue", "magenta", "cyan", "white"];
const names = [...ANSI, ...ANSI.map((n) => "bright" + n[0].toUpperCase() + n.slice(1))];
const screen = (t) => `Screen { bg: ${c(t.background)}, fg: ${c(t.foreground)}, cursor: ${c(t.cursor)}, cursor_ink: ${c(t.cursorAccent)}, pick: ${c(t.selectionBackground)}, pick_a: ${t.selectionBackground.length > 7 ? (parseInt(t.selectionBackground.slice(7), 16) / 255).toFixed(3) : "1.0"}, ansi: [${names.map((n) => c(t[n])).join(", ")}] }`;
const themes = THEMES.map((t) => {
  const parts = ["bg", "side", "raised", "fg", "dim", "accent", "ok", "err", "warn"].map((k) => `${k}: ${c(t[k])}`);
  return `    Palette { id: ${s(t.id)}, name: ${s(t.name)}, dark: ${t.dark}, ${parts.join(", ")}, screen: ${screen(t.term)} },`;
});
const families = FAMILIES.map((f) => `    Family { id: ${s("fam:" + f.id)}, name: ${s(f.name)}, dark: ${s(f.dark)}, light: ${s(f.light)}, sub: ${s(f.sub)} },`);
writeFileSync(
  new URL("../crates/recursion-cpui/src/themes.rs", import.meta.url),
  `//! The app's color themes. Written by scripts/cpui-themes.mjs from ui/src/themes.ts.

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
    pub screen: Screen,
}

/// A terminal's colors.
pub struct Screen {
    pub bg: Color,
    pub fg: Color,
    pub cursor: Color,
    /// What is written under the cursor.
    pub cursor_ink: Color,
    /// The ground of what is selected, and how much of it shows.
    pub pick: Color,
    pub pick_a: f32,
    pub ansi: [Color; 16],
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
${themes.join("\n")}
];

pub const FAMILIES: &[Family] = &[
${families.join("\n")}
];
`,
);
