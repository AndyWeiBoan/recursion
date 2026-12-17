// A message translated sentence by sentence (the 文A button under an answer): where its sentences
// are, cut the same way when asked for and when drawn, and which messages show their translation.
import { useSyncExternalStore } from "react";
import { Lexer, type Token, type Tokens } from "marked";

export type Lang = "en" | "zh-TW";

/** A piece of the message: drawn as it is (code, a table…), or its sentences, each to translate. */
export type Piece = { raw: string } | { kind: "p"; text: string; sentences: string[] } | { kind: "h"; sentences: string[]; depth: number } | { kind: "list"; ordered: boolean; start: number; items: { text: string; sentences: string[] }[] };

const seg = typeof Intl !== "undefined" && "Segmenter" in Intl ? new Intl.Segmenter("zh", { granularity: "sentence" }) : null;
/** A stretch of text in sentences (Chinese and English alike). */
export function sentencesOf(text: string): string[] {
  const t = text.replace(/\s*\n\s*/g, " ").trim();
  if (!t) return [];
  if (!seg) return [t];
  const out: string[] = [];
  for (let s of [...seg.segment(t)].map((x) => x.segment.trim()).filter(Boolean)) {
    // A bold or code span the cut fell inside of (`**句子。** 下一句`): its closing marks stay with it.
    const close = /^(\*\*|__|\*|_|`)+/.exec(s)?.[0];
    if (close && out.length && open(out[out.length - 1])) {
      out[out.length - 1] += close;
      s = s.slice(close.length).trim();
      if (!s) continue;
    }
    if (out.length && open(out[out.length - 1])) out[out.length - 1] += " " + s;
    else out.push(s);
  }
  return out;
}

/** A span left open: an odd number of `**` or of backticks. */
const open = (s: string) => (s.match(/\*\*/g)?.length ?? 0) % 2 === 1 || (s.match(/`/g)?.length ?? 0) % 2 === 1;

/** The message in pieces. Paragraphs, headings and list items are translated; code, tables,
 *  quotes, OpenUI cards and the rest are drawn as they are. */
export function piecesOf(text: string): Piece[] {
  let tokens: Token[];
  try {
    tokens = new Lexer({ gfm: true }).lex(text);
  } catch {
    return [{ raw: text }];
  }
  const out: Piece[] = [];
  for (const t of tokens) {
    if (t.type === "paragraph") out.push({ kind: "p", text: (t as Tokens.Paragraph).text, sentences: sentencesOf((t as Tokens.Paragraph).text) });
    else if (t.type === "heading") out.push({ kind: "h", depth: (t as Tokens.Heading).depth, sentences: [(t as Tokens.Heading).text.trim()] });
    else if (t.type === "list") {
      const l = t as Tokens.List;
      out.push({ kind: "list", ordered: l.ordered, start: typeof l.start === "number" ? l.start : 1, items: l.items.map((i) => ({ text: i.text, sentences: sentencesOf(i.text) })) });
    } else if (t.type !== "space") out.push({ raw: t.raw });
  }
  return out;
}

/** Every sentence to translate, in order: what is sent, and what the translations line up with. */
export function sentencesToTranslate(text: string): string[] {
  return piecesOf(text).flatMap((p) => ("raw" in p ? [] : p.kind === "list" ? p.items.flatMap((i) => i.sentences) : p.sentences));
}

// Which messages show their translation, and in what language (per window, not saved), and the
// language picked last (kept: a plain click on 文A uses it).
const shown = new Map<string, Lang>();
const subs = new Set<() => void>();
const LAST = "recursion.translateTo";
export function lastLang(text: string): Lang {
  try {
    const v = localStorage.getItem(LAST);
    if (v === "en" || v === "zh-TW") return v;
  } catch {
    /* no storage: decide by the text */
  }
  return /[㐀-鿿]/.test(text) ? "en" : "zh-TW";
}
export function showTranslation(ids: string[], lang: Lang | null) {
  for (const id of ids) lang ? shown.set(id, lang) : shown.delete(id);
  if (lang)
    try {
      localStorage.setItem(LAST, lang);
    } catch {
      /* not kept */
    }
  subs.forEach((f) => f());
}
export function useShownTranslation(id: string): Lang | null {
  return useSyncExternalStore(
    (f) => (subs.add(f), () => subs.delete(f)),
    () => shown.get(id) ?? null,
  );
}
