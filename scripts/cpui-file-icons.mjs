// Writes crates/recursion-cpui/src/file_icons.rs: the icon and colour of each kind of file, from
// the app's own list of them (ui/src/fileIcons.ts, ui/src/fileicons). Run it again when that changes:
//
//   node scripts/cpui-file-icons.mjs
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { steps } from "./icon-steps.mjs";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const src = readFileSync(join(root, "ui/src/fileIcons.ts"), "utf8");
const used = new Set(["file"]);
const look = (icon, color) => (used.add(icon), `(${id(icon)}, ${color ? `Some(0x${color.slice(1)})` : "None"})`);
const id = (icon) => icon.replaceAll("-", "_").toUpperCase();
const arm = (names, icon, color) => `        ${names.map((n) => `"${n}"`).join(" | ")} => ${look(icon, color)},`;

const kinds = [...src.matchAll(/^set\("([^"]+)", "([^"]+)"(?:, "([^"]+)")?\);/gm)].map((m) => arm(m[1].split(" "), m[2], m[3]));
const names = [...src.match(/const BY_NAME[^{]*\{([\s\S]*?)\n\};/)[1].matchAll(/^ {2}"?([^":]+)"?: \["([^"]+)"(?:, "([^"]+)")?\],/gm)].map((m) => arm([m[1]], m[2], m[3]));

const drawn = [...used].sort().map((icon) => {
  const svg = readFileSync(join(root, `ui/src/fileicons/${icon}.svg`), "utf8");
  const all = [...svg.replace(/<svg[^>]*>/, "").matchAll(/<(\w+)\s([^>]*?)\/>/g)]
    .map(([, tag, a]) => [tag, Object.fromEntries([...a.matchAll(/([\w-]+)="([^"]*)"/g)].map((m) => [m[1], m[2]]))])
    .filter(([, a]) => a.stroke !== "none");
  return `const ${id(icon)}: Icon = Icon::new(&[${all.flatMap(steps).map((x) => x.replaceAll("-0.,", "0.,")).join(", ")}]);`;
});

writeFileSync(
  join(root, "crates/recursion-cpui/src/file_icons.rs"),
  `//! What marks each kind of file: its icon, on a grid of 24, and its colour. Written by
//! scripts/cpui-file-icons.mjs: change them there. Tabler's (MIT licence, see
//! ui/src/fileicons/LICENSE).
#![cfg_attr(rustfmt, rustfmt::skip)]

use crate::look::Icon;
use cpui::IconStep::{${drawn.some((d) => /\bZ\b/.test(d.split("&[")[1])) ? "Close as Z, " : ""}Cubic as C, Line as L, Move as M};

/// By the file's name, or else by what the name ends in.
pub fn of(path: &str) -> (Icon, Option<u32>) {
    let name = path.rsplit(['/', '\\\\']).next().unwrap_or(path).to_lowercase();
    match name.as_str() {
${names.join("\n")}
        _ => by_kind(name.rsplit_once('.').map_or("", |x| x.1)),
    }
}

fn by_kind(kind: &str) -> (Icon, Option<u32>) {
    match kind {
${kinds.join("\n")}
        _ => (FILE, None),
    }
}

${drawn.join("\n")}
`,
);
console.log(`${used.size} icons, ${kinds.length} kinds, ${names.length} names`);
