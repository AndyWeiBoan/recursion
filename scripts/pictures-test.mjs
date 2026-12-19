// The pictures of an agent turn for the chat's picture wall (ui/src/pictures.ts).
// Usage: node --test scripts/pictures-test.mjs
import { test } from "node:test";
import assert from "node:assert/strict";
import { picturesOf, nameOf } from "../ui/src/pictures.ts";

const made = (id, path, extra = {}) => ({ id, kind: "tool", name: "ImageGeneration", detail: path, summary: "a red circle", result: path, is_error: false, ...extra });
const shared = (id, args, extra = {}) => ({ id, kind: "tool", name: "mcp__recursion__file_share", detail: JSON.stringify(args, null, 2), result: "Shared", is_error: false, ...extra });

test("pictures Codex made and pictures shared, in the turn's order", () => {
  const ps = picturesOf([made("a", "/h/.codex/generated_images/t/1.png"), shared("b", { path: "shots/home.PNG", title: "首頁" }), { id: "c", kind: "text" }, shared("d", { path: "x.jpg" }, { name: "recursion.file_share" })]);
  assert.deepEqual(ps.map((p) => p.id), ["a", "b", "d"]);
  assert.equal(ps[0].prompt, "a red circle");
  assert.equal(nameOf(ps[1]), "首頁");
  assert.equal(nameOf(ps[2]), "x.jpg");
});

test("one still being made, one that failed, a file that isn't a picture: left out", () => {
  const ps = picturesOf([made("a", "", { result: null }), made("b", "/p.png", { is_error: true }), shared("c", { path: "data.csv" }), shared("d", { path: "p.png" }, { is_error: true }), shared("e", { path: "p.png" }, { result: null })]);
  assert.deepEqual(ps, []);
});

test("the same file shared twice in a turn shows once", () => {
  assert.equal(picturesOf([shared("a", { path: "p.png" }), shared("b", { path: "p.png" })]).length, 1);
});

test("videos shared in a turn are played, not put on the picture wall", async () => {
  const { videosOf } = await import("../ui/src/pictures.ts");
  const turn = [shared("a", { path: "rec/demo.mp4", title: "示範" }), shared("b", { path: "shot.png" }), made("c", "/x.png"), shared("d", { path: "clip.webm" })];
  assert.deepEqual(videosOf(turn).map((v) => v.id), ["a", "d"]);
  assert.deepEqual(picturesOf(turn).map((v) => v.id), ["b", "c"]);
});

test("sounds shared in a turn get the sound player", async () => {
  const { audiosOf } = await import("../ui/src/pictures.ts");
  const turn = [shared("a", { path: "narration.mp3" }), shared("b", { path: "demo.mp4" }), shared("c", { path: "voice.WAV" }), shared("d", { path: "notes.txt" })];
  assert.deepEqual(audiosOf(turn).map((v) => v.id), ["a", "c"]);
});

test("the open picture stays the same one when a twin is found later (#9 review)", async () => {
  const { openAt } = await import("../ui/src/pictures.ts");
  const P = (id) => ({ id, path: `${id}.png` });
  const all = [P("A"), P("A2"), P("B"), P("C")];
  // B opened when all four showed (index 2); then A2 turns out to be A's twin.
  const thumbs = { A: "x", A2: "x", B: "y", C: "z" };
  const shown = [P("A"), P("B"), P("C")];
  assert.equal(shown[openAt("B", shown, all, thumbs)].id, "B", "still B, not C");
  assert.equal(shown[openAt("A2", shown, all, thumbs)].id, "A", "a twin opens the one kept");
});
