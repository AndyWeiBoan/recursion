// Kept apart from OpenUI.tsx so the chat can tell a reply has OpenUI blocks without loading the
// parser: that loads only when one is drawn (startup stays as it was).
/** A reply's text in pieces: markdown, and the ```openui blocks in it (one still being written included). */
export function splitOpenUI(text: string): { md?: string; ui?: string; done?: boolean }[] {
  const out: { md?: string; ui?: string; done?: boolean }[] = [];
  const re = /```openui[^\n]*\n([\s\S]*?)(```|$)/g;
  let at = 0;
  for (let m; (m = re.exec(text)); ) {
    if (m.index > at) out.push({ md: text.slice(at, m.index) });
    out.push({ ui: m[1], done: m[2] === "```" });
    at = re.lastIndex;
    if (!m[0]) break;
  }
  if (at < text.length) out.push({ md: text.slice(at) });
  return out;
}
