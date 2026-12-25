// Writes crates/recursion-cpui/src/icons.rs: the app's icons (ui/src/icons.tsx, by the same
// names) as lines and curves, for the CPUI window. Run it again when the app's icons change:
//
//   node scripts/cpui-icons.mjs
import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { createRequire } from "node:module";
import { fileURLToPath, pathToFileURL } from "node:url";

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

const n = (x) => String(Math.round(x * 1000) / 1000).replace(/^(-?\d+)$/, "$1.");
const pt = (...p) => p.map(n).join(", ");

/** An SVG arc as cubic curves, a quarter turn at most each (the SVG specification, F.6). */
function arc([x1, y1], rx, ry, turn, large, sweep, [x2, y2]) {
  if (!rx || !ry) return [`L(${pt(x2, y2)})`];
  const f = (turn * Math.PI) / 180, c = Math.cos(f), s = Math.sin(f);
  const dx = (x1 - x2) / 2, dy = (y1 - y2) / 2, x = c * dx + s * dy, y = c * dy - s * dx;
  const grow = Math.sqrt(Math.max(1, (x * x) / (rx * rx) + (y * y) / (ry * ry)));
  (rx = Math.abs(rx) * grow), (ry = Math.abs(ry) * grow);
  const q = Math.max(0, (rx * rx * ry * ry - rx * rx * y * y - ry * ry * x * x) / (rx * rx * y * y + ry * ry * x * x));
  const k = Math.sqrt(q) * (large === sweep ? -1 : 1), cx = (k * rx * y) / ry, cy = (-k * ry * x) / rx;
  const mx = c * cx - s * cy + (x1 + x2) / 2, my = s * cx + c * cy + (y1 + y2) / 2;
  const from = Math.atan2((y - cy) / ry, (x - cx) / rx);
  let by = Math.atan2((-y - cy) / ry, (-x - cx) / rx) - from;
  if (sweep && by < 0) by += 2 * Math.PI;
  if (!sweep && by > 0) by -= 2 * Math.PI;
  const parts = Math.ceil(Math.abs(by) / (Math.PI / 2) - 1e-6), d = by / parts, h = (4 / 3) * Math.tan(d / 4), out = [];
  const at = (u, v) => [mx + c * rx * u - s * ry * v, my + s * rx * u + c * ry * v];
  for (let i = 0; i < parts; i++) {
    const a = from + i * d, b = a + d;
    const [ca, sa, cb, sb] = [Math.cos(a), Math.sin(a), Math.cos(b), Math.sin(b)];
    const end = i === parts - 1 ? [x2, y2] : at(cb, sb);
    out.push(`C(${pt(...at(ca - h * sa, sa + h * ca), ...at(cb + h * sb, sb - h * cb), ...end)})`);
  }
  return out;
}

const TAKES = { m: 2, l: 2, h: 1, v: 1, c: 6, s: 4, q: 4, a: 7, z: 0 };

function path(d) {
  const out = [];
  let i = 0, at = [0, 0], start = [0, 0], cmd = "", ctrl = null;
  const skip = () => { while (/[\s,]/.test(d[i] ?? "")) i++; };
  const number = () => { skip(); const m = /^[+-]?(\d+\.?\d*|\.\d+)(e[+-]?\d+)?/i.exec(d.slice(i)); if (!m) throw new Error(`${d} at ${i}`); i += m[0].length; return +m[0]; };
  const flag = () => (skip(), +d[i++]);
  for (skip(); i < d.length; skip()) {
    if (/[a-z]/i.test(d[i])) cmd = d[i++];
    const low = cmd.toLowerCase(), rel = cmd === low ? at : [0, 0];
    const a = low === "a" ? [number(), number(), number(), flag(), flag(), number(), number()] : Array.from({ length: TAKES[low] }, number);
    const p = (j) => [a[j] + rel[0], a[j + 1] + rel[1]];
    let next = null;
    if (low === "z") { out.push("Z"); at = start; }
    else if (low === "m") { at = start = p(0); out.push(`M(${pt(...at)})`); cmd = cmd === "m" ? "l" : "L"; }
    else if (low === "l") { at = p(0); out.push(`L(${pt(...at)})`); }
    else if (low === "h") { at = [a[0] + rel[0], at[1]]; out.push(`L(${pt(...at)})`); }
    else if (low === "v") { at = [at[0], a[0] + rel[1]]; out.push(`L(${pt(...at)})`); }
    else if (low === "c") { next = p(2); out.push(`C(${pt(...p(0), ...next, ...p(4))})`); at = p(4); }
    else if (low === "s") { const one = ctrl ? [2 * at[0] - ctrl[0], 2 * at[1] - ctrl[1]] : at; next = p(0); out.push(`C(${pt(...one, ...next, ...p(2))})`); at = p(2); }
    else if (low === "q") { // a quadratic, as the cubic it is
      const [c, to] = [p(0), p(2)], near = (e) => [e[0] + (2 / 3) * (c[0] - e[0]), e[1] + (2 / 3) * (c[1] - e[1])];
      out.push(`C(${pt(...near(at), ...near(to), ...to)})`);
      at = to;
    }
    else if (low === "a") { const to = p(5); out.push(...arc(at, a[0], a[1], a[2], a[3], a[4], to)); at = to; }
    else throw new Error(`no ${cmd} yet: ${d}`);
    ctrl = next;
  }
  return out;
}

const ring = (cx, cy, rx, ry) => path(`M${cx - rx} ${cy}a${rx} ${ry} 0 1 1 ${2 * rx} 0a${rx} ${ry} 0 1 1 ${-2 * rx} 0z`);
function steps([tag, a]) {
  const v = (k) => +(a[k] ?? 0);
  if (tag === "path") return path(a.d);
  if (tag === "circle") return ring(v("cx"), v("cy"), v("r"), v("r"));
  if (tag === "ellipse") return ring(v("cx"), v("cy"), v("rx"), v("ry"));
  if (tag === "line") return path(`M${a.x1} ${a.y1}L${a.x2} ${a.y2}`);
  if (tag === "polyline" || tag === "polygon") return path(`M${a.points}${tag === "polygon" ? "z" : ""}`);
  if (tag === "rect") {
    const r = +(a.rx ?? a.ry ?? 0), w = v("width") - 2 * r, h = v("height") - 2 * r, q = (x, y) => `a${r} ${r} 0 0 1 ${x} ${y}`;
    return path(`M${v("x") + r} ${v("y")}h${w}${q(r, r)}v${h}${q(-r, r)}h${-w}${q(-r, -r)}v${-h}${q(r, -r)}z`);
  }
  throw new Error(`no <${tag}> yet`);
}

const names = [...src.match(/const ICONS = \{([\s\S]*?)\n\}/)[1].matchAll(/^ {2}(\w+): (\w+),/gm)].map((m) => [m[1], m[2]]);
names.push(["board", "Presentation"]); // the whiteboard's, named by itself in the app
names.push(["forward", "ArrowRight"]); // a browser's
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
