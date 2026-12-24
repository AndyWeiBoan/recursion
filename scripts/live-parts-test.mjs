// A reply being written, cut in finished blocks (ui/src/liveParts.ts): drawn block by block it is
// what it is drawn whole, at every point of its writing.
// Usage: node --test scripts/live-parts-test.mjs   (REPLIES=<file of a JSON list of texts>: those too)
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { Marked } from "marked";
import { liveParts } from "../ui/src/liveParts.ts";
import { due } from "../ui/src/pageMemoryDue.ts";

const md = new Marked();
const html = (t) => md.parse(t, { async: false });
const joined = (t) => {
  const [done, last] = liveParts(t);
  assert.equal(done.join("") + last, t, "nothing lost");
  return [...done, last].map(html).join("");
};
const TEXTS = [
  "First.\n\nSecond **bold**.\n\n# Title\n\nText\n\n- a\n- b\n\n  still b\n\n- c\n\nAfter the list.\n\n1. one\n\n2. two\n\nEnd.",
  "Code:\n\n```ts\nconst a = 1;\n\nconst b = 2;\n```\n\nafter\n\n````md\n```\nin\n\nit\n```\n````\n\nlast",
  "- item\n\n  ```sh\n  ls\n\n  pwd\n  ```\n\nout\n\n> a quote\n\n> its next\n\ntext\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\nafter",
  "See [x].\n\nMore [y][x].\n\n[x]: https://example.com\n\nEnd",
  "<details>\n\n**in it**\n\n</details>\n\nafter",
  "![a](1.png)\n\n![b](2.png)\n\nText\n\n**重點**：中文\n\n第二段\n\n``` not `code` ```\n\nx",
];

test("block by block is the same as whole, at every length", () => {
  for (const t of TEXTS) for (let i = 1; i <= t.length; i++) assert.equal(joined(t.slice(0, i)), html(t.slice(0, i)), JSON.stringify(t.slice(0, i)));
});

test("a long reply is mostly finished blocks", () => {
  const t = "段落文字。\n\n```ts\nconst a = 1;\n```\n\n| a |\n|---|\n| 1 |\n\n".repeat(20) + "寫到一半";
  const [done, last] = liveParts(t);
  assert.ok(done.length >= 20 && last.length < 60, `${done.length} ${last.length}`);
});

if (process.env.REPLIES)
  test("real replies", () => {
    let n = 0;
    for (const t of JSON.parse(readFileSync(process.env.REPLIES, "utf8")))
      for (let i = 37; i <= t.length + 36; i += 37, n++) assert.equal(joined(t.slice(0, i)), html(t.slice(0, i)), JSON.stringify(t.slice(Math.max(0, i - 400), i)));
    console.log(n, "points checked");
  });

test("the page's memory is asked back at a quiet moment", () => {
  assert.ok(due(true, 130_000, 5_000, false));
  assert.ok(!due(false, 900_000, 900_000, false), "nothing came since");
  assert.ok(!due(true, 130_000, 500, false), "typing");
  assert.ok(!due(true, 130_000, 5_000, true), "a reply is being shown");
  assert.ok(due(true, 301_000, 5_000, true), "but not for ever");
});
