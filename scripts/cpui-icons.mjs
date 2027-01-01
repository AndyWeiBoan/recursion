// Writes crates/recursion-cpui/src/icons.rs: the app's icons (ui/src/icons.tsx, by the same
// names) as lines and curves, for the CPUI window. Run it again when the app's icons change:
//
//   node scripts/cpui-icons.mjs
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { createRequire } from "node:module";
import { fileURLToPath, pathToFileURL } from "node:url";
import { steps } from "./icon-steps.mjs";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const lucide = join(dirname(createRequire(join(root, "ui/src/icons.tsx")).resolve("lucide-react")), "../esm");
const src = readFileSync(join(root, "ui/src/icons.tsx"), "utf8");
const all = readFileSync(join(lucide, "lucide-react.mjs"), "utf8");

/** An icon's elements: one drawn in icons.tsx, or Lucide's by its component's name. */
async function nodes(name) {
  const own = src.match(new RegExp(`const ${name} = createLucideIcon\\("[^"]+", (\\[[\\s\\S]*?\\n\\])\\)`));
  if (own) return new Function(`return ${own[1]}`)();
  const file = all.split("\n").find((l) => new RegExp(`\\b(default as|,) ${name}\\b`).test(l))?.match(/'\.\/(icons\/[^']+)'|"\.\/(icons\/[^"]+)"/);
  if (!file) throw new Error(`no icon ${name}`);
  return (await import(pathToFileURL(join(lucide, file[1] ?? file[2])))).__iconData.node;
}

const names = [...src.match(/const ICONS = \{([\s\S]*?)\n\}/)[1].matchAll(/^ {2}(\w+): (\w+),/gm)].map((m) => [m[1], m[2]]);
names.push(["board", "Presentation"]); // the whiteboard's, named by itself in the app
names.push(["forward", "ArrowRight"]); // a browser's
names.push(["map", "Map"]); // of what was said in a chat
// Who draws a page: WebKit, Blitz; and how wide it is drawn.
for (const [n, from] of [["compass", "Compass"], ["zap", "Zap"], ["phone", "Smartphone"], ["tablet", "Tablet"], ["monitor", "Monitor"]]) names.push([n, from]);
// Those of the whiteboard's own page (ui/src/canvasEditor.html).
for (const n of ["MousePointer2", "Square", "MoveUpRight", "Pencil", "Hand", "Spline", "ArrowUpRight", "BrushCleaning", "FileBraces", "ImageDown", "Undo2", "Redo2", "Group", "Ungroup", "Send"]) names.push([`board${n}`, n]);
let out = `//! The app's icons by the names they have in ui/src/icons.tsx, on a grid of 24. Written by
//! scripts/cpui-icons.mjs: change them there. Lucide's (ISC licence, lucide.dev), but \`FORMAT\`.
#![allow(dead_code)]
#![cfg_attr(rustfmt, rustfmt::skip)]

use crate::look::Icon;
use cpui::IconStep::{Close as Z, Cubic as C, Line as L, Move as M};
`;
for (const [name, from] of names) {
  const s = (await nodes(from)).flatMap(steps).map((x) => x.replaceAll("-0.,", "0.,"));
  out += `\npub const ${name.replace(/[A-Z]/g, "_$&").toUpperCase()}: Icon = Icon::new(&[${s.join(", ")}]);`;
}
writeFileSync(join(root, "crates/recursion-cpui/src/icons.rs"), out + "\n");
console.log(`${names.length} icons`);
