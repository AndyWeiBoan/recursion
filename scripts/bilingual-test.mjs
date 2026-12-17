// Cutting a message into sentences for the 文A translation (ui/src/bilingual.ts): the same cut
// when asked for and when drawn; bold and code spans aren't split. Usage: node --test scripts/bilingual-test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { piecesOf, sentencesToTranslate } from "../ui/src/bilingual.ts";

test("paragraphs and list items are cut into sentences, Chinese and English alike", () => {
  assert.deepEqual(sentencesToTranslate("第一句。第二句！\n\nIt works. Does it?"), ["第一句。", "第二句！", "It works.", "Does it?"]);
  assert.deepEqual(sentencesToTranslate("- 一項。另一句。\n- 第二項"), ["一項。", "另一句。", "第二項"]);
});

test("a cut inside bold or code keeps the span whole", () => {
  assert.deepEqual(sentencesToTranslate("**不在右鍵選單裡。** 它在按鈕列。"), ["**不在右鍵選單裡。**", "它在按鈕列。"]);
  assert.deepEqual(sentencesToTranslate("Use `a. b` here. Yes!"), ["Use `a. b` here.", "Yes!"]);
});

test("code, tables and headings: code and tables as they are, a heading as one", () => {
  const p = piecesOf("## 標題\n\n```js\nconst a = 1.\n```\n\n| a | b |\n|---|---|\n| 1 | 2 |");
  assert.deepEqual(p[0], { kind: "h", depth: 2, sentences: ["標題"] });
  assert.ok("raw" in p[1] && p[1].raw.startsWith("```js"));
  assert.ok("raw" in p[2] && p[2].raw.startsWith("| a"));
  assert.deepEqual(sentencesToTranslate("```\nnot. this.\n```"), []);
});
