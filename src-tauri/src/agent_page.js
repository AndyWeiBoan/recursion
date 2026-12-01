// Runs inside a browser panel's page, in an isolated JS world (the page's own scripts can't
// see or tamper with it), as the body of an async function with `op` and `args` in scope.
// Returns a JSON string.
//
// The page is shown to the agent as an outline of what assistive tech sees: roles, accessible
// names and states, nested under landmarks, lists, forms and dialogs. Everything it can act on
// is a token like [e12 button "Save"]. An element keeps its ref for as long as the document
// lives, so refs don't go stale when something else on the page changes.

const MAX = 30000; // characters per part of a long page
const FOLD = 20; // a run of more look-alike items than this is cut short
const NAME_MAX = 100;

const SKIP = new Set(["script", "style", "noscript", "template", "head", "meta", "link", "svg", "math", "datalist", "option", "optgroup"]);
const BLOCK = new Set([
  "p", "div", "section", "article", "main", "header", "footer", "nav", "aside", "ul", "ol", "menu", "li", "table", "tr", "form",
  "fieldset", "legend", "blockquote", "pre", "h1", "h2", "h3", "h4", "h5", "h6", "dl", "dt", "dd", "figure", "figcaption", "br",
  "hr", "details", "dialog", "address", "hgroup", "caption", "search",
]);
// Things an agent can act on: each gets a ref.
const INTERACTIVE = new Set([
  "link", "button", "textbox", "searchbox", "checkbox", "radio", "combobox", "listbox", "option", "tab", "menuitem",
  "menuitemcheckbox", "menuitemradio", "switch", "slider", "spinbutton", "treeitem", "clickable",
]);
// Things that hold other things: an indented level of the outline.
const CONTAINER = new Set([
  "banner", "navigation", "main", "complementary", "contentinfo", "region", "search", "form", "dialog", "alertdialog", "list",
  "menu", "menubar", "tablist", "tree", "radiogroup", "table", "grid", "treegrid", "group", "toolbar", "tabpanel",
]);
// Roles whose accessible name comes from their content.
const FROM_CONTENT = new Set([
  "link", "button", "tab", "menuitem", "menuitemcheckbox", "menuitemradio", "option", "treeitem", "checkbox", "radio", "switch",
  "heading", "cell", "columnheader", "rowheader", "clickable", "tooltip",
]);
const CONTROLS =
  'a[href],button,input:not([type=hidden]),select,textarea,summary,[contenteditable=""],[contenteditable=true],' +
  "[role=button],[role=link],[role=checkbox],[role=radio],[role=tab],[role=menuitem],[role=option],[role=switch],[role=textbox],[role=combobox]";

// Survives between calls (the isolated world's global lives as long as the document).
const S = (globalThis.__recursionAgent ??= { ids: new WeakMap(), els: new Map(), next: 0, base: null });

const info = () => ({ url: location.href, title: document.title });
const clip = (s, n) => (s.length > n ? s.slice(0, n - 1) + "…" : s);
const squash = (s) => String(s ?? "").replace(/\s+/g, " ").trim();
const quote = (s) => JSON.stringify(clip(squash(s), NAME_MAX));
// `defer: false` (macOS): don't schedule anything. A hidden WKWebView's timers are paused, so a
// scheduled click never happens; the app sends the action as its own "act" call instead.
const deferred = args.defer !== false;
// A click or submit may navigate away, which throws this world away mid-call and the answer never
// comes back. So the action runs just after we return; the app then waits to see where it landed.
const later = (f) => setTimeout(f, 0);

function refOf(el) {
  let id = S.ids.get(el);
  if (!id) {
    id = ++S.next;
    S.ids.set(el, id);
    S.els.set(id, new WeakRef(el));
    if (S.els.size > 20000) for (const [k, w] of S.els) if (!w.deref()) S.els.delete(k);
  }
  return id;
}

/** "e12", "12", 12 or "#12" → the element, if it is still on the page. */
function byRef(r) {
  const n = Number(String(r ?? "").trim().replace(/^#?e?/i, ""));
  const el = Number.isInteger(n) ? S.els.get(n)?.deref() : null;
  return el && el.isConnected ? el : null;
}

function hidden(el) {
  if (el.checkVisibility) {
    if (el.checkVisibility({ checkOpacity: false, checkVisibilityCSS: true })) return false;
    // `display: contents` has no box of its own, but its children do.
    return getComputedStyle(el).display !== "contents";
  }
  const s = getComputedStyle(el);
  return s.display === "none" || s.visibility === "hidden";
}

const editableAttr = (el) => {
  const v = el?.getAttribute?.("contenteditable");
  return v === "" || v === "true" || v === "plaintext-only";
};
// Not `isContentEditable`: that turns false while a modal dialog makes the rest of the page inert.
const isEditableRoot = (el) => (el.isContentEditable || editableAttr(el)) && !(el.parentElement?.isContentEditable || el.parentElement?.closest("[contenteditable]:not([contenteditable=false])"));

function role(el) {
  const explicit = (el.getAttribute("role") || "").trim().split(/\s+/)[0];
  if (explicit && !["none", "presentation", "generic"].includes(explicit)) return explicit;
  const t = el.localName;
  if (isEditableRoot(el)) return "textbox";
  switch (t) {
    case "a":
    case "area":
      return el.hasAttribute("href") ? "link" : "";
    case "button":
    case "summary":
      return "button";
    case "select":
      return el.multiple || el.size > 1 ? "listbox" : "combobox";
    case "textarea":
      return "textbox";
    case "input": {
      const ty = (el.getAttribute("type") || "text").toLowerCase();
      const by = { checkbox: "checkbox", radio: "radio", range: "slider", number: "spinbutton", button: "button", submit: "button", reset: "button", image: "button", file: "button", color: "button", hidden: "" };
      if (ty in by) return by[ty];
      if (el.hasAttribute("list")) return "combobox";
      return ty === "search" ? "searchbox" : "textbox";
    }
    case "h1":
    case "h2":
    case "h3":
    case "h4":
    case "h5":
    case "h6":
      return "heading";
    case "img":
      return el.getAttribute("alt") === "" ? "" : "img";
    case "nav":
      return "navigation";
    case "main":
      return "main";
    case "aside":
      return "complementary";
    case "search":
      return "search";
    case "header":
      return el.parentElement?.closest("article,aside,main,nav,section") ? "" : "banner";
    case "footer":
      return el.parentElement?.closest("article,aside,main,nav,section") ? "" : "contentinfo";
    case "section":
      return el.hasAttribute("aria-label") || el.hasAttribute("aria-labelledby") ? "region" : "";
    case "form":
      return "form";
    case "dialog":
      return "dialog";
    case "ul":
    case "ol":
    case "menu":
      return "list";
    case "li":
      return "listitem";
    case "table":
      return "table";
    case "tr":
      return "row";
    case "fieldset":
    case "details":
      return "group";
    case "iframe":
    case "frame":
      return "iframe";
  }
  return "";
}

/** Text of an element as a name: its visible text, or for an icon, the image's alt or the svg's title. */
function content(el) {
  const s = squash(el.innerText ?? el.textContent);
  if (s) return s;
  const d = el.querySelector("img[alt]:not([alt='']), [aria-label], svg title, [title]");
  if (!d) return "";
  return squash(d.getAttribute("alt") || d.getAttribute("aria-label") || (d.localName === "title" ? d.textContent : d.getAttribute("title")));
}

function name(el, r) {
  const by = el.getAttribute("aria-labelledby");
  if (by) {
    const s = squash(
      by
        .split(/\s+/)
        .map((id) => el.ownerDocument.getElementById(id))
        .filter(Boolean)
        .map((e) => e.innerText || e.textContent || "")
        .join(" "),
    );
    if (s) return s;
  }
  const label = squash(el.getAttribute("aria-label"));
  if (label) return label;
  const t = el.localName;
  if (t === "input" || t === "textarea" || t === "select") {
    const ty = (el.getAttribute("type") || "").toLowerCase();
    if (ty === "submit" || ty === "reset" || ty === "button") return el.value || (ty === "submit" ? "Submit" : ty === "reset" ? "Reset" : "");
    if (ty === "image") return el.getAttribute("alt") || el.value || "Submit";
    const l = squash([...(el.labels || [])].map((x) => x.innerText).join(" "));
    if (l) return l;
    return squash(el.getAttribute("title") || el.getAttribute("placeholder") || el.getAttribute("aria-placeholder") || el.name || "");
  }
  if (t === "img" || t === "area") return squash(el.getAttribute("alt") || el.getAttribute("title"));
  if (t === "iframe" || t === "frame") return squash(el.getAttribute("title") || el.getAttribute("name"));
  if (t === "fieldset") return squash(el.querySelector(":scope > legend")?.innerText);
  if (t === "table") return squash(el.querySelector(":scope > caption")?.innerText);
  if (t === "details") return squash(el.querySelector(":scope > summary")?.innerText);
  if (r === "textbox" && isEditableRoot(el)) return squash(el.getAttribute("placeholder") || el.getAttribute("data-placeholder") || el.getAttribute("title"));
  if (FROM_CONTENT.has(r)) {
    const s = content(el);
    if (s) return s;
  }
  return squash(el.getAttribute("title"));
}

function states(el, r, o = {}) {
  const out = [];
  const a = (n) => el.getAttribute(n);
  const t = el.localName;
  if (a("aria-expanded")) out.push(a("aria-expanded") === "true" ? "expanded" : "collapsed");
  else if (t === "summary") out.push(el.parentElement?.open ? "expanded" : "collapsed");
  if (t === "input" && (el.type === "checkbox" || el.type === "radio")) out.push(el.checked ? "checked" : "unchecked");
  else if (a("aria-checked")) out.push(a("aria-checked") === "true" ? "checked" : a("aria-checked") === "mixed" ? "mixed" : "unchecked");
  if (a("aria-pressed") === "true") out.push("pressed");
  if (a("aria-selected") === "true") out.push("selected");
  if (a("aria-current") && a("aria-current") !== "false") out.push("current");
  if (el.disabled || a("aria-disabled") === "true") out.push("disabled");
  if (el.required || a("aria-required") === "true") out.push("required");
  if (a("aria-invalid") && a("aria-invalid") !== "false") out.push("invalid");
  if (!o.quiet && el === el.ownerDocument.activeElement && r !== "link") out.push("focused");
  if (t === "select") {
    const opts = [...el.options];
    const sel = opts.filter((o) => o.selected).map((o) => squash(o.text));
    if (sel.length) out.push(`value=${quote(sel.join(", "))}`);
    const list = opts.slice(0, 15).map((o) => squash(o.text)).join(" | ");
    out.push(`options=${JSON.stringify(list + (opts.length > 15 ? ` | …(${opts.length} in all)` : ""))}`);
  } else if ((t === "input" || t === "textarea") && !["checkbox", "radio", "button", "submit", "reset", "image", "file"].includes(el.type)) {
    if (el.value) out.push(`value=${el.type === "password" ? '"••••"' : JSON.stringify(clip(el.value, 80))}`);
  } else if (r === "textbox" && isEditableRoot(el)) {
    const v = squash(el.innerText);
    if (v) out.push(`value=${JSON.stringify(clip(v, 80))}`);
  } else if (a("aria-valuenow")) out.push(`value=${JSON.stringify(a("aria-valuetext") || a("aria-valuenow"))}`);
  return out.length ? " " + out.join(" ") : "";
}

/** Where a link goes, short: the path on this site, or host + path elsewhere. */
function where(el) {
  try {
    const u = new URL(el.href, location.href);
    return clip(u.host === location.host ? u.pathname + u.search + u.hash : u.host + u.pathname, 80);
  } catch {
    return "";
  }
}

function token(el, r, o) {
  const n = name(el, r);
  let s = `[e${refOf(el)} ${r}`;
  if (n) s += " " + quote(n);
  else if (r === "link") s += " → " + where(el);
  s += states(el, r, o);
  if (o.urls && r === "link" && el.href) s += " → " + clip(el.href, 200);
  return s + "]";
}

/** Generic elements a page made clickable itself (a div with a click handler shows a hand cursor). */
function clickable(el, r) {
  if (r && r !== "listitem" && r !== "img") return false;
  const t = el.localName;
  if (t === "label" || t === "body" || t === "html") return false;
  const ti = el.getAttribute("tabindex");
  if (!(ti !== null && Number(ti) >= 0) && !el.hasAttribute("onclick")) {
    if (getComputedStyle(el).cursor !== "pointer") return false;
    const p = el.parentElement;
    if (p && getComputedStyle(p).cursor === "pointer") return false;
  }
  if (el.querySelector(CONTROLS)) return false;
  return !!content(el);
}

/**
 * The page as outline lines: { d: depth, parts: [text | {t, role}], head?, heading?, raw? }.
 * A `head` line opens a container; the lines after it with a greater depth are inside it.
 */
function outline(root, o) {
  const lines = [];
  let cur = null;
  const flush = () => {
    if (cur && cur.parts.some((p) => typeof p !== "string" || p.trim())) lines.push(cur);
    cur = null;
  };
  const put = (d, part) => {
    if (!cur) cur = { d, parts: [] };
    cur.parts.push(part);
  };
  const active = document.activeElement;
  const kids = (el) => {
    if (el.shadowRoot) return el.shadowRoot.childNodes;
    if (el.localName === "slot") {
      const a = el.assignedNodes({ flatten: true });
      return a.length ? a : el.childNodes;
    }
    return el.childNodes;
  };
  // `mute`: inside a <label> whose control already carries its text as its name.
  const walk = (node, d, mute = false) => {
    if (node.nodeType === Node.TEXT_NODE) {
      const t = node.nodeValue.replace(/\s+/g, " ");
      if (t.trim() && !mute) put(d, t);
      return;
    }
    if (node.nodeType !== Node.ELEMENT_NODE) return;
    const el = node;
    const tag = el.localName;
    if (SKIP.has(tag) || hidden(el)) return;
    if (el.getAttribute("aria-hidden") === "true" && !el.contains(active)) return;
    let r = role(el);
    if (!INTERACTIVE.has(r) && !CONTAINER.has(r) && r !== "heading" && clickable(el, r)) r = "clickable";

    if (INTERACTIVE.has(r)) {
      // A big clickable area (a card) still shows what is inside it.
      if (r === "clickable" && content(el).length > NAME_MAX) {
        flush();
        lines.push({ d, parts: [{ t: `[e${refOf(el)} clickable]`, role: r }] });
        for (const c of kids(el)) walk(c, d + 1, mute);
        flush();
        return;
      }
      if (BLOCK.has(tag) || r === "option" || r === "tab" || r.startsWith("menuitem") || r === "treeitem") flush();
      put(d, { t: token(el, r, o), role: r });
      if (BLOCK.has(tag)) flush();
      return;
    }
    if (r === "iframe") {
      flush();
      let doc = null;
      try {
        doc = el.contentDocument;
      } catch {}
      const head = `[e${refOf(el)} iframe${name(el, r) ? " " + quote(name(el, r)) : ""}]`;
      if (doc?.body) {
        lines.push({ d, head });
        walk(doc.body, d + 1);
        flush();
      } else if (el.src && !el.src.startsWith("about:")) {
        lines.push({ d, parts: [`${head} from another site, so its inside can't be read here; browse_open ${clip(el.src, 200)} to read it on its own`] });
      }
      return;
    }
    if (tag === "canvas") {
      const b = el.getBoundingClientRect();
      if (b.width * b.height > 10000) {
        flush();
        lines.push({ d, parts: [`[canvas${name(el, r) ? " " + quote(name(el, r)) : ""}: drawn content, use browse_screenshot to see it]`] });
      }
      return;
    }
    if (CONTAINER.has(r)) {
      flush();
      const n = name(el, r);
      lines.push({ d, head: `[e${refOf(el)} ${r}${n ? " " + quote(n) : ""}${states(el, r)}]` });
      for (const c of kids(el)) walk(c, d + 1, mute);
      flush();
      return;
    }
    if (r === "heading") {
      flush();
      const level = Number(el.getAttribute("aria-level")) || Number(tag[1]) || 2;
      cur = { d, parts: [`h${level}: `], heading: true };
      for (const c of kids(el)) walk(c, d, mute);
      flush();
      return;
    }
    if (tag === "pre") {
      flush();
      const t = (el.innerText || "").replace(/\n+$/, "");
      if (t.trim()) lines.push({ d, parts: ["```\n" + t + "\n```"], raw: true });
      return;
    }
    if (r === "img") {
      const n = name(el, r);
      if (n) put(d, `[image ${quote(n)}]`);
      return;
    }
    const block = BLOCK.has(tag);
    if (block) flush();
    if (tag === "td" || tag === "th") put(d, " | ");
    const quiet = mute || (tag === "label" && el.control && !hidden(el.control) && el.control.getAttribute("aria-label") === null);
    for (const c of kids(el)) walk(c, d, quiet);
    if (block) flush();
  };
  walk(root, 0);
  flush();
  return lines;
}

const lineText = (l) =>
  l.head
    ? l.head + ":"
    : l.raw
      ? l.parts.join("")
      : squash(l.parts.map((p) => (typeof p === "string" ? p : ` ${p.t} `)).join(""));
const indent = (l) => "  ".repeat(l.d) + "- ";

/** Only what can be acted on, under the headings and containers it sits in. */
function interactiveOnly(lines) {
  const out = [];
  for (const l of lines) {
    if (l.head) out.push(l);
    else if (l.heading) out.push(l);
    else for (const p of l.parts) if (typeof p !== "string") out.push({ d: l.d, parts: [p] });
  }
  return prune(out);
}

/** Drop containers left with nothing inside. */
function prune(lines) {
  let out = lines;
  for (;;) {
    const keep = out.filter((l, i) => !l.head || (out[i + 1] && out[i + 1].d > l.d));
    if (keep.length === out.length) return keep;
    out = keep;
  }
}

/** The lines matching every word of `q`, with the containers they sit in. */
function matching(lines, q) {
  const words = q.toLowerCase().split(/\s+/).filter(Boolean);
  const keep = new Set();
  lines.forEach((l, i) => {
    const s = lineText(l).toLowerCase();
    if (!words.every((w) => s.includes(w))) return;
    keep.add(i);
    let d = l.d;
    for (let j = i - 1; j >= 0 && d > 0; j--) {
      if (lines[j].head && lines[j].d < d) {
        keep.add(j);
        d = lines[j].d;
      }
    }
  });
  return lines.filter((_, i) => keep.has(i));
}

/** Cut long runs of look-alike items (700 language links in a menu) short. */
function fold(lines) {
  const out = [];
  const one = (l) => !l.head && !l.heading && l.parts.length === 1 && typeof l.parts[0] !== "string" && l.parts[0].role;
  for (let i = 0; i < lines.length; ) {
    const l = lines[i];
    const kind = one(l);
    let j = i + 1;
    if (kind) while (j < lines.length && lines[j].d === l.d && one(lines[j]) === kind) j++;
    if (kind && j - i > FOLD) {
      out.push(...lines.slice(i, i + FOLD));
      const parent = [...out].reverse().find((p) => p.head && p.d < l.d);
      const scope = parent ? `, or browse_read with scope="${parent.head.match(/^\[(e\d+)/)?.[1]}" for all of them` : "";
      out.push({ d: l.d, parts: [`… ${j - i - FOLD} more ${kind} items (browse_read with query to find one${scope})`] });
      i = j;
      continue;
    }
    // One line with very many items in it.
    if (!l.head && !l.raw && l.parts) {
      const toks = l.parts.filter((p) => typeof p !== "string").length;
      if (toks > FOLD) {
        let n = 0;
        const cut = l.parts.findIndex((p) => typeof p !== "string" && ++n > FOLD);
        out.push({ d: l.d, parts: [...l.parts.slice(0, cut), ` … ${toks - FOLD} more items (browse_read with query to find one)`] });
        i++;
        continue;
      }
    }
    out.push(l);
    i++;
  }
  return out;
}

function render(lines) {
  return lines.map((l) => indent(l) + lineText(l)).join("\n");
}

/** The note shown first when a modal dialog covers the page. */
function modalNote() {
  let m = null;
  try {
    m = document.querySelector("dialog:modal");
  } catch {}
  m ??= [...document.querySelectorAll('[aria-modal="true"]')].find((e) => !hidden(e));
  return m ? `(A dialog is open over the page: [e${refOf(m)} ${role(m) || "dialog"}${name(m, "dialog") ? " " + quote(name(m, "dialog")) : ""}]. Close it, e.g. browse_key Escape, to use the rest.)\n\n` : "";
}

function rootFor(scope) {
  if (scope === undefined || scope === null || scope === "") return { root: document.body || document.documentElement };
  const s = String(scope).trim();
  if (/^#?e?\d+$/i.test(s)) {
    const el = byRef(s);
    return el ? { root: el } : { error: `No element ${s} on the page now.` };
  }
  try {
    const el = document.querySelector(s);
    return el ? { root: el } : { error: `Nothing on the page matches the selector ${s}.` };
  } catch {
    return { error: `${s} is neither a ref (like e12) nor a CSS selector.` };
  }
}

/** The page (or a part of it) as text, as browse_read shows it. */
function read(a) {
  const mode = a.mode === "interactive" ? "interactive" : "full";
  const { root, error } = rootFor(a.scope);
  if (error) return { error };
  let lines = outline(root, { urls: !!a.urls });
  if (mode === "interactive") lines = interactiveOnly(lines);
  const q = squash(a.query);
  if (q) lines = matching(lines, q);
  const depth = Number(a.depth);
  if (Number.isInteger(depth) && depth >= 0) {
    const out = [];
    for (let i = 0; i < lines.length; i++) {
      const l = lines[i];
      if (l.d > depth) continue;
      if (l.head && l.d === depth) {
        let n = 0;
        for (let j = i + 1; j < lines.length && lines[j].d > l.d; j++) n++;
        if (n) {
          out.push({ ...l, head: `${l.head} (${n} line${n === 1 ? "" : "s"} inside, browse_read with scope="${l.head.match(/^\[(e\d+)/)?.[1]}")` });
          continue;
        }
      }
      out.push(l);
    }
    lines = out;
  }
  // Asking for a part of the page (or a search) shows it all; otherwise long runs fold.
  if (!q && (a.scope === undefined || a.scope === null || a.scope === "")) lines = fold(lines);
  let text = render(lines);
  if (q && !lines.length) text = `Nothing on the page matches "${q}".`;
  if (!a.scope && !q) text = modalNote() + text;
  if (mode === "interactive" && !q) text = "(Only what you can act on. mode=\"full\" also shows the text.)\n\n" + text;
  const from = Math.max(0, Number(a.from) || 0);
  const part = text.slice(from, from + MAX);
  const more = from + MAX < text.length ? from + MAX : null;
  return { ...info(), text: part, total: text.length, more };
}

const headRef = (l) => (l.head ? l.head.match(/^\[(e\d+)/)?.[1] : null);
const snap = (lines) => lines.map((l) => ({ s: indent(l) + lineText(l), d: l.d, c: headRef(l) }));

/** Remember the page as it is, to tell what an action changed. */
function mark() {
  S.base = snap(outline(document.body || document.documentElement, { quiet: true }));
}

/** The index of the container line that line `i` sits in, or -1. */
function parentOf(lines, i) {
  for (let j = i - 1; j >= 0; j--) if (lines[j].d < lines[i].d && (lines[j].head || lines[j].c)) return j;
  return -1;
}

/**
 * What changed since `mark()`. A small container (a menu, a form, a dialog) that changed is shown
 * whole, so a list that was filtered shows what is left in it, not only what went away.
 */
function changes() {
  const lines = outline(document.body || document.documentElement, { quiet: true });
  const now = snap(lines);
  const base = S.base;
  S.base = now;
  if (!base) return { replaced: true };
  const pool = new Map();
  base.forEach((b, i) => {
    if (!pool.has(b.s)) pool.set(b.s, []);
    pool.get(b.s).push(i);
  });
  const added = [];
  now.forEach((n, i) => {
    const q = pool.get(n.s);
    if (q?.length) q.shift();
    else added.push(i);
  });
  const gone = [...pool.values()].flat().sort((a, b) => a - b);
  if (!added.length && !gone.length) return { same: true };
  // Most of what was there is gone and most of what is there is new (a single-page site moved
  // on): show the page afresh instead. A menu opening or a list filtering is only one of the two.
  if (gone.length > 0.6 * base.length && added.length > 0.6 * now.length && added.length > 30) return { replaced: true };

  const SMALL = 40;
  const at = new Map();
  now.forEach((n, i) => n.c && at.set(n.c, i));
  const keep = new Set(added);
  const whole = (ci) => {
    if (ci < 0) return;
    let e = ci + 1;
    while (e < lines.length && lines[e].d > lines[ci].d) e++;
    if (e - ci - 1 <= SMALL) for (let k = ci; k < e; k++) keep.add(k);
  };
  for (const i of added) whole(parentOf(lines, i));
  for (const g of gone) {
    const p = parentOf(base, g);
    if (p >= 0 && at.has(base[p].c)) whole(at.get(base[p].c));
  }
  for (const i of [...keep]) for (let j = parentOf(lines, i); j >= 0; j = parentOf(lines, j)) keep.add(j);

  let text = "";
  if (keep.size) text += "Changed part of the page:\n" + render(fold(lines.filter((_, i) => keep.has(i))));
  if (gone.length) {
    const shown = gone.slice(0, 8).map((g) => "  " + base[g].s.trim());
    text += `${text ? "\n\n" : ""}Gone from the page:\n${shown.join("\n")}${gone.length > 8 ? `\n  … and ${gone.length - 8} more lines` : ""}`;
  }
  return { text: clip(text, MAX) };
}

/** No element for a ref: say so, and show the page as it is now so the agent can pick again. */
function stale(r) {
  const now = read({ mode: "interactive" });
  return {
    error: `No element ${String(r).replace(/^#?e?/i, "e")} on the page now (the page changed, or that ref is from a page that has since been left).`,
    recover: `The page as it is now:\n\n${now.text}`,
  };
}

function submit(el) {
  const enter = { key: "Enter", code: "Enter", keyCode: 13, bubbles: true, cancelable: true };
  const go = el.dispatchEvent(new KeyboardEvent("keydown", enter));
  el.dispatchEvent(new KeyboardEvent("keyup", enter));
  if (go && el.form) el.form.requestSubmit ? el.form.requestSubmit() : el.form.submit();
}

/** Run a click or submit now (Linux) or tell the app to send it as its own call (macOS). */
function act(el, what) {
  const run = () => (what === "click" ? el.click() : what === "form" ? (el.form?.requestSubmit ? el.form.requestSubmit() : el.form?.submit()) : submit(el));
  if (deferred) {
    later(run);
    return {};
  }
  return { then: { ref: `e${refOf(el)}`, what } };
}

const KEYS = {
  enter: "Enter", return: "Enter", escape: "Escape", esc: "Escape", tab: "Tab", space: " ", backspace: "Backspace", delete: "Delete",
  arrowup: "ArrowUp", up: "ArrowUp", arrowdown: "ArrowDown", down: "ArrowDown", arrowleft: "ArrowLeft", left: "ArrowLeft",
  arrowright: "ArrowRight", right: "ArrowRight", home: "Home", end: "End", pageup: "PageUp", pagedown: "PageDown",
};
const KEYCODES = { Enter: 13, Escape: 27, Tab: 9, " ": 32, Backspace: 8, Delete: 46, ArrowUp: 38, ArrowDown: 40, ArrowLeft: 37, ArrowRight: 39, Home: 36, End: 35, PageUp: 33, PageDown: 34 };

function keyInit(combo) {
  const s = String(combo ?? "");
  const parts = s.length > 1 ? s.split("+") : [s];
  let raw = parts.pop();
  if (raw === "" && s.endsWith("+")) raw = "+";
  const mods = new Set(parts.map((p) => p.trim().toLowerCase()));
  const key = KEYS[raw.trim().toLowerCase()] || raw;
  const code = key.length === 1 ? (/[a-z]/i.test(key) ? "Key" + key.toUpperCase() : /\d/.test(key) ? "Digit" + key : key === " " ? "Space" : "") : key;
  const kc = KEYCODES[key] ?? (key.length === 1 ? key.toUpperCase().charCodeAt(0) : 0);
  return {
    key, code, keyCode: kc, which: kc, bubbles: true, cancelable: true, composed: true,
    ctrlKey: mods.has("ctrl") || mods.has("control"), shiftKey: mods.has("shift"), altKey: mods.has("alt") || mods.has("option"),
    metaKey: mods.has("meta") || mods.has("cmd") || mods.has("command"),
  };
}

const editable = (el) => isEditableRoot(el) || el.isContentEditable || (el.localName === "textarea") || (el.localName === "input" && !["checkbox", "radio", "button", "submit", "reset", "image", "file", "range", "color"].includes(el.type));

function focusables() {
  const sel = 'a[href],button,input:not([type=hidden]),select,textarea,summary,[tabindex],[contenteditable=""],[contenteditable=true]';
  return [...document.querySelectorAll(sel)].filter((e) => e.getAttribute("tabindex") !== "-1" && !e.disabled && !hidden(e));
}

function scroller(el) {
  for (let e = el; e && e !== document.body && e !== document.documentElement; e = e.parentElement) {
    const s = getComputedStyle(e);
    if (/(auto|scroll)/.test(s.overflowY) && e.scrollHeight > e.clientHeight + 4) return e;
  }
  return document.scrollingElement || document.documentElement;
}

/** Fill a field the way typing would, so the page's own framework notices. */
function setValue(el, value) {
  if (el.isContentEditable) {
    el.focus();
    const sel = getSelection();
    sel.selectAllChildren(el);
    if (!document.execCommand("insertText", false, value)) el.textContent = value;
    return;
  }
  // The setter of the element's own prototype: React and the like watch the instance's.
  let p = Object.getPrototypeOf(el);
  while (p && !Object.getOwnPropertyDescriptor(p, "value")) p = Object.getPrototypeOf(p);
  Object.getOwnPropertyDescriptor(p, "value").set.call(el, value);
  el.dispatchEvent(new Event("input", { bubbles: true }));
  el.dispatchEvent(new Event("change", { bubbles: true }));
}

const out = (o) => JSON.stringify(o);

switch (op) {
  case "act": {
    const el = byRef(args.ref);
    if (!el) return out({ error: `No element ${args.ref}` });
    if (args.what === "click") el.click();
    else if (args.what === "form") el.form?.requestSubmit ? el.form.requestSubmit() : el.form?.submit();
    else if (args.what === "submit") submit(el);
    return out({});
  }
  case "info":
    return out({ ...info(), ready: document.readyState });
  case "go": {
    const to = String(args.to || "back");
    if (!["back", "forward", "reload"].includes(to)) return out({ error: `\`to\` is back, forward or reload, not ${to}.` });
    mark();
    // These only start a navigation; the call still answers.
    to === "back" ? history.back() : to === "forward" ? history.forward() : location.reload();
    return out({ ...info(), did: `went ${to}` });
  }
  case "read":
    return out(read(args));
  case "changes": {
    const c = changes();
    if (c.replaced) return out({ ...info(), replaced: true, text: read({ mode: "interactive" }).text });
    return out({ ...info(), ...c });
  }
  case "probe": {
    let found = false;
    if (args.selector) {
      try {
        const e = document.querySelector(args.selector);
        found = !!e && !hidden(e);
      } catch {
        return out({ error: `${args.selector} is not a valid CSS selector.` });
      }
    } else found = (document.body?.innerText || "").toLowerCase().includes(String(args.text || "").toLowerCase());
    return out({ ...info(), found });
  }
  case "click": {
    const el = byRef(args.ref);
    if (!el) return out(stale(args.ref));
    mark();
    const did = `clicked ${token(el, role(el) || "clickable", {})}`;
    el.scrollIntoView({ block: "center" });
    el.focus?.({ preventScroll: true });
    return out({ ...info(), did, ...act(el, "click") });
  }
  case "fill": {
    const el = byRef(args.ref);
    if (!el) return out(stale(args.ref));
    mark();
    const value = String(args.value ?? "");
    el.scrollIntoView({ block: "center" });
    el.focus?.({ preventScroll: true });
    if (el.localName === "select") {
      const opt = [...el.options].find((o) => o.value === value || squash(o.text) === squash(value)) ?? [...el.options].find((o) => squash(o.text).toLowerCase() === squash(value).toLowerCase());
      if (!opt) return out({ error: `${token(el, role(el), {})} has no option "${value}".` });
      el.value = opt.value;
      el.dispatchEvent(new Event("input", { bubbles: true }));
      el.dispatchEvent(new Event("change", { bubbles: true }));
    } else if (el.type === "checkbox" || el.type === "radio") {
      const want = !/^(false|0|no|off|)$/i.test(value);
      if (el.checked !== want) el.click();
    } else if (editable(el)) {
      setValue(el, value);
    } else {
      return out({ error: `${token(el, role(el) || "clickable", {})} is not something to type into or choose in.` });
    }
    const did = `filled ${token(el, role(el), {})}${args.submit ? " and submitted" : ""}`;
    return out({ ...info(), did, ...(args.submit ? act(el, "submit") : {}) });
  }
  case "key": {
    let el = args.ref ? byRef(args.ref) : null;
    if (args.ref && !el) return out(stale(args.ref));
    if (el) el.focus?.({ preventScroll: true });
    const ae = document.activeElement;
    let target = el || (ae && ae !== document.documentElement ? ae : document.body);
    // The active element of a same-site frame is the frame itself: go in.
    try {
      while (target?.localName === "iframe" && target.contentDocument?.activeElement) target = target.contentDocument.activeElement;
    } catch {}
    mark();
    const init = keyInit(args.key);
    const k = init.key;
    const go = target.dispatchEvent(new KeyboardEvent("keydown", init));
    let then = {};
    let note = "";
    if (go) {
      const r = role(target);
      if (k.length === 1 && !init.ctrlKey && !init.metaKey) {
        target.dispatchEvent(new KeyboardEvent("keypress", init));
        if (editable(target)) {
          if (!document.execCommand("insertText", false, k)) setValue(target, (target.value ?? "") + k);
        } else if (k === " " && ["button", "checkbox", "radio", "switch"].includes(r)) then = act(target, "click");
        else if (k === " ") scroller(target).scrollBy(0, innerHeight * 0.85);
      } else if (k === "Enter") {
        if (["link", "button", "menuitem", "tab", "option", "treeitem", "clickable"].includes(r)) then = act(target, "click");
        else if (target.localName === "input" && target.form) then = act(target, "form");
      } else if (k === "Tab") {
        const all = focusables();
        const i = all.indexOf(target);
        const next = all[(i + (init.shiftKey ? -1 : 1) + all.length) % all.length];
        if (next) {
          next.focus();
          note = `; focus is now on ${token(next, role(next) || "clickable", {})}`;
        }
      } else if (k === "Escape") {
        const dlg = target.closest?.("dialog[open]");
        if (dlg) dlg.requestClose ? dlg.requestClose() : dlg.close();
      } else if (k === "Backspace" && editable(target)) {
        if (!document.execCommand("delete")) setValue(target, String(target.value ?? "").slice(0, -1));
      } else if (k === "a" && (init.ctrlKey || init.metaKey) && editable(target)) {
        target.select ? target.select() : getSelection().selectAllChildren(target);
      } else if ((k === "ArrowDown" || k === "ArrowUp") && target.localName === "select") {
        target.selectedIndex = Math.max(0, Math.min(target.options.length - 1, target.selectedIndex + (k === "ArrowDown" ? 1 : -1)));
        target.dispatchEvent(new Event("input", { bubbles: true }));
        target.dispatchEvent(new Event("change", { bubbles: true }));
      } else if (["PageDown", "PageUp", "Home", "End"].includes(k) && !editable(target)) {
        const box = scroller(target);
        if (k === "Home") box.scrollTop = 0;
        else if (k === "End") box.scrollTop = box.scrollHeight;
        else box.scrollBy(0, (k === "PageDown" ? 1 : -1) * innerHeight * 0.85);
      }
    }
    target.dispatchEvent(new KeyboardEvent("keyup", init));
    const on = target === document.body ? "the page" : token(target, role(target) || "clickable", {});
    return out({ ...info(), did: `pressed ${args.key} on ${on}${go ? "" : " (the page handled it itself)"}${note}`, ...then });
  }
  case "hover": {
    const el = byRef(args.ref);
    if (!el) return out(stale(args.ref));
    mark();
    el.scrollIntoView({ block: "center" });
    const b = el.getBoundingClientRect();
    const at = { clientX: b.left + b.width / 2, clientY: b.top + b.height / 2, composed: true };
    for (const t of ["pointerover", "pointerenter", "mouseover", "mouseenter", "pointermove", "mousemove"]) {
      const C = t.startsWith("pointer") && typeof PointerEvent === "function" ? PointerEvent : MouseEvent;
      el.dispatchEvent(new C(t, { ...at, bubbles: !t.endsWith("enter") }));
    }
    return out({ ...info(), did: `moved the pointer onto ${token(el, role(el) || "clickable", {})}` });
  }
  case "scroll": {
    const el = args.ref ? byRef(args.ref) : null;
    if (args.ref && !el) return out(stale(args.ref));
    mark();
    const to = args.to ? String(args.to) : el ? "to it" : "down";
    const box = el ? scroller(el) : document.scrollingElement || document.documentElement;
    const whole = box === document.scrollingElement || box === document.documentElement;
    const h = whole ? innerHeight : box.clientHeight;
    if (to === "to it") el.scrollIntoView({ block: "center" });
    else if (to === "top") box.scrollTop = 0;
    else if (to === "bottom") box.scrollTop = box.scrollHeight;
    else box.scrollTop += (to === "up" ? -1 : 1) * h * 0.85;
    const seen = Math.min(100, Math.round((100 * (box.scrollTop + h)) / Math.max(1, box.scrollHeight)));
    return out({ ...info(), did: `scrolled ${whole ? "the page" : "its box"} ${to}; now showing down to ${seen}% of ${whole ? "the page" : "it"}` });
  }
}
return out({ error: `unknown op ${op}` });
