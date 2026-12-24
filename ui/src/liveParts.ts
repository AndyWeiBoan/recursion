// A reply being written, in the blocks already finished and the one still written. The whole of it
// was rendered anew for every few words (parsed, sanitized, highlighted): the longer the reply, the
// more thrown away each time, hundreds of MB for a few replies, which the WebView was slow to give
// back. Finished blocks are rendered once.

/** Cut only where a new block surely starts: after an empty line, outside code, at a line that can't
 *  go on a list, a quote, a table or HTML, nor belong with pictures before it. What could tie blocks
 *  to each other (HTML, a link's address given apart) leaves the text whole. */
export function liveParts(text: string): [string[], string] {
  const out: string[] = [];
  let from = 0, at = 0, blank = false;
  let fence = "";
  for (const line of text.split("\n")) {
    const mark = /^\s*(?:[-*+>]\s+|\d+[.)]\s+)*(`{3,}|~{3,})(.*)$/.exec(line);
    if (!fence) {
      if (/^\s{0,3}(<[a-z!/?]|\[[^\]]+\]:)/i.test(line)) return [[], text];
      if (blank && at > from && /^([^\s>|+*\-\d<![=_`~]|\*\*[^\s*]|`{3}|`[^`])/.test(line)) (out.push(text.slice(from, at)), (from = at));
      // A line of ``` with more ` after it is code within a line, not a block's start.
      if (mark && !(mark[1][0] === "`" && mark[2].includes("`"))) fence = mark[1];
    } else if (mark && !mark[2].trim() && mark[1][0] === fence[0] && mark[1].length >= fence.length) fence = "";
    blank = !line.trim();
    at += line.length + 1;
  }
  return [out, text.slice(from)];
}
