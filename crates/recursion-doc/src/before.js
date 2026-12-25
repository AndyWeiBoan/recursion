// Before a document's own scripts: the way back to the chat (DOC_BRIDGE in ui/src/Layout.tsx), and what
// Blitz's scripts don't have yet that documents use.
(function () {
  var post = function (action, more) { __blitz_send_message(JSON.stringify(Object.assign({ action: action }, more))); };
  var text = function (d) { if (typeof d === "string") return d; try { return JSON.stringify(d, null, 2); } catch (e) { return String(d); } };
  globalThis.recursion = { reply: function (d) { post("reply", { data: text(d) }); }, sendPrompt: function (t) { post("prompt", { data: text(t) }); } };
  var copy = function (t) { post("copy", { data: String(t) }); return Promise.resolve(); };
  try { navigator.clipboard = { writeText: copy }; } catch (e) {}
  globalThis.alert = function (t) { post("alert", { data: String(t === undefined ? "" : t) }); };
  globalThis.open = function (u) { post("open", { data: String(u) }); return null; };
  if (typeof globalThis.print !== "function") globalThis.print = function () {};
  if (typeof globalThis.matchMedia !== "function") globalThis.matchMedia = function (q) {
    q = String(q);
    var is = function (one) {
      var m = /\(\s*(min|max)-(width|height)\s*:\s*([\d.]+)(px|em|rem)\s*\)/.exec(one);
      if (m) {
        var at = m[2] === "width" ? innerWidth : innerHeight, to = parseFloat(m[3]) * (m[4] === "px" ? 1 : 16);
        return m[1] === "min" ? at >= to : at <= to;
      }
      return /prefers-color-scheme\s*:\s*light|\(\s*hover|pointer\s*:\s*fine|^\s*(all|screen)\s*$/.test(one);
    };
    return {
      media: q, onchange: null,
      get matches() { return q.split(",").some(function (p) { return p.split(/\band\b/).every(is); }); },
      addEventListener: function () {}, removeEventListener: function () {}, addListener: function () {}, removeListener: function () {},
    };
  };
  if (typeof globalThis.Option !== "function") globalThis.Option = function (label, value, was, now) {
    var o = document.createElement("option");
    if (label !== undefined) o.textContent = label;
    if (value !== undefined) o.setAttribute("value", value);
    if (was || now) o.setAttribute("selected", "");
    return o;
  };
  try {
    Object.defineProperty(document, "title", {
      configurable: true,
      get: function () { var t = document.querySelector("title"); return t ? t.textContent.trim() : ""; },
      set: function (to) {
        var t = document.querySelector("title");
        if (!t) (document.head || document.documentElement).appendChild(t = document.createElement("title"));
        t.textContent = String(to);
        post("title", { data: String(to) });
      },
    });
  } catch (e) {}
  // Handlers written on the elements themselves, and forms not sent before what they ask for is
  // there. Run before the document's scripts, and again before the hand or a key does something.
  var made = new WeakMap(), types = "click dblclick auxclick contextmenu mousedown mouseup mousemove mouseover mouseout mouseenter mouseleave pointerdown pointermove pointerup pointerenter pointerleave input change submit reset keydown keyup keypress focus blur focusin focusout scroll wheel toggle".split(" ");
  var written = types.map(function (t) { return "[on" + t + "]"; }).join() + ",form";
  var lacks = function (form) {
    return [].slice.call(form.querySelectorAll("[required]")).filter(function (i) {
      if (i.disabled) return false;
      if (i.type === "checkbox") return !i.checked;
      if (i.type === "radio") return ![].slice.call(form.querySelectorAll("input")).some(function (o) { return o.type === "radio" && o.name === i.name && o.checked; });
      return !i.value;
    })[0];
  };
  var runs = globalThis.__runs = [];
  globalThis.__wire = function () {
    [].forEach.call(document.querySelectorAll(written), function (el) {
      var had = made.get(el);
      if (!had) {
        made.set(el, had = {});
        if (el.tagName === "FORM") el.addEventListener("submit", function (e) {
          var one = !el.hasAttribute("novalidate") && lacks(el);
          if (one) { e.preventDefault(); e.stopImmediatePropagation(); one.focus(); }
        });
      }
      if (el.tagName === "FORM") controls(el).forEach(function (i) {
        if (!i.name || i.name in el) return;
        Object.defineProperty(el, i.name, { configurable: true, get: function () { return named(el, i.name); } });
      });
      types.forEach(function (type) {
        var code = el.getAttribute("on" + type);
        if (code === null || had[type] === code) return;
        had[type] = code;
        // Made by the page as a script: a function made of words here doesn't see
        // the const and let of the document's own scripts.
        var n = runs.length;
        runs.push(null);
        post("make", { data: "__runs[" + n + "] = function (event) { with (document) with (this.form || {}) with (this) {" + code + "\n} }" });
        el["on" + type] = function (event) {
          var is = runs[n] && runs[n].call(this, event);
          if (is === false) event.preventDefault();
          return is;
        };
      });
    });
  };
  var all = Object.getPrototypeOf(document.createElement("div"));
  var controls = function (form) { return [].slice.call(form.querySelectorAll("input,textarea,select,button")); };
  var named = function (form, name) {
    var found = controls(form).filter(function (i) { return i.name === name || i.id === name; });
    if (found.length < 2) return found[0] || null;
    // Several of a name are a list, its value that of the one chosen.
    Object.defineProperty(found, "value", {
      get: function () { var i = found.filter(function (i) { return i.checked; })[0]; return i ? i.value : ""; },
      set: function (to) { found.forEach(function (i) { i.checked = i.value === to; }); },
    });
    return found;
  };
  // What an element says of its attributes, where it doesn't yet.
  var says = function (name, get, set) { if (!(name in all)) Object.defineProperty(all, name, { configurable: true, get: get, set: set }); };
  "name title min max step target alt src rel lang placeholder autocomplete for:htmlFor value:defaultValue".split(" ").forEach(function (n) {
    n = n.split(":");
    says(n[1] || n[0], function () { return this.getAttribute(n[0]) || ""; }, function (to) { this.setAttribute(n[0], to); });
  });
  "required multiple autofocus readonly:readOnly checked:defaultChecked".split(" ").forEach(function (n) {
    n = n.split(":");
    says(n[1] || n[0], function () { return this.hasAttribute(n[0]); }, function (on) { if (on) this.setAttribute(n[0], ""); else this.removeAttribute(n[0]); });
  });
  "rows cols tabindex:tabIndex maxlength:maxLength colspan:colSpan rowspan:rowSpan".split(" ").forEach(function (n) {
    n = n.split(":");
    says(n[1] || n[0], function () {
      var v = parseInt(this.getAttribute(n[0]), 10);
      if (n[1] === "tabIndex") return isNaN(v) ? (/^(A|BUTTON|INPUT|TEXTAREA|SELECT|SUMMARY)$/.test(this.tagName) ? 0 : -1) : v;
      return n[0] === "rows" && this.tagName === "TABLE" ? this.querySelectorAll("tr") : isNaN(v) ? (n[0] === "maxlength" ? -1 : 1) : v;
    }, function (to) { this.setAttribute(n[0], to); });
  });
  says("form", function () { return this.closest("form"); });
  says("control", function () { var f = this.getAttribute("for"); return f ? document.getElementById(f) : this.querySelector("input,textarea,select"); });
  says("elements", function () {
    if (this.tagName !== "FORM") return undefined;
    var form = this, list = controls(form);
    list.namedItem = function (n) { return named(form, n); };
    list.forEach(function (i) { if (i.name && !(i.name in list)) list[i.name] = named(form, i.name); });
    return list;
  });
  // A list of choices: the one chosen is all that shows of it (data-rq-on, in the styles of main.rs);
  // the window shows them all, once it is pressed.
  var options = function (s) { return [].slice.call(s.querySelectorAll("option")); };
  var off = function (o) { return o.hasAttribute("disabled") || !!(o.parentNode && o.parentNode.tagName === "OPTGROUP" && o.parentNode.hasAttribute("disabled")); };
  var worth = function (o) { return o.hasAttribute("value") ? o.getAttribute("value") : o.textContent.trim().replace(/\s+/g, " "); };
  var chosen = function (s) {
    var all = options(s), had = -1, first = -1;
    if (s.hasAttribute("data-rq-none")) return -1;
    for (var i = 0; i < all.length; i++) {
      if (all[i].hasAttribute("data-rq-on")) return i;
      if (all[i].hasAttribute("selected")) had = i;
      if (first < 0 && !off(all[i])) first = i;
    }
    return had >= 0 ? had : first;
  };
  var choose = function (s, at) {
    options(s).forEach(function (o, i) {
      if ((i === at) !== o.hasAttribute("data-rq-on")) { if (i === at) o.setAttribute("data-rq-on", ""); else o.removeAttribute("data-rq-on"); }
    });
    if ((at < 0) !== s.hasAttribute("data-rq-none")) { if (at < 0) s.setAttribute("data-rq-none", ""); else s.removeAttribute("data-rq-none"); }
  };
  var selects = function () { return [].slice.call(document.querySelectorAll("select")); };
  globalThis.__selects = function () { selects().forEach(function (s) { choose(s, chosen(s)); }); };
  globalThis.__options = function (n) {
    var s = selects()[n], now = chosen(s), i = 0, list = [];
    if (s.hasAttribute("disabled")) return;
    [].forEach.call(s.querySelectorAll("option,optgroup"), function (o) {
      if (o.tagName === "OPTGROUP") return list.push({ name: o.getAttribute("label") || "", group: true, on: false, now: false });
      list.push({ name: o.getAttribute("label") || o.textContent.trim().replace(/\s+/g, " "), group: false, on: !off(o), now: i++ === now });
    });
    post("options", { all: list });
  };
  globalThis.__choose = function (n, at) { var s = selects()[n]; at = options(s).indexOf(s.querySelectorAll("option,optgroup")[at]); if (chosen(s) !== at) { choose(s, at); post("chosen", { n: n, data: s.value }); } };
  (function () {
    var had = null;
    for (var o = all; o && !had; o = Object.getPrototypeOf(o)) had = Object.getOwnPropertyDescriptor(o, "value");
    if (had) Object.defineProperty(all, "value", {
      configurable: true,
      get: function () {
        if (this.tagName === "SELECT") { var o = options(this)[chosen(this)]; return o ? worth(o) : ""; }
        return this.tagName === "OPTION" ? worth(this) : had.get.call(this);
      },
      set: function (to) {
        if (this.tagName !== "SELECT") return had.set.call(this, to);
        choose(this, options(this).map(worth).indexOf(String(to)));
      },
    });
    var only = function (tag, name, get, set) {
      var was = Object.getOwnPropertyDescriptor(all, name);
      Object.defineProperty(all, name, {
        configurable: true,
        get: function () { return this.tagName === tag ? get.call(this) : was && was.get ? was.get.call(this) : undefined; },
        set: function (to) { if (this.tagName === tag && set) set.call(this, to); else if (was && was.set) was.set.call(this, to); else Object.defineProperty(this, name, { configurable: true, writable: true, value: to }); },
      });
    };
    only("SELECT", "options", function () { return options(this); });
    only("SELECT", "selectedIndex", function () { return chosen(this); }, function (to) { choose(this, to); });
    only("SELECT", "selectedOptions", function () { var o = options(this)[chosen(this)]; return o ? [o] : []; });
    only("OPTION", "index", function () { var s = this.closest("select"); return s ? options(s).indexOf(this) : 0; });
    only("OPTION", "text", function () { return this.textContent.trim(); }, function (to) { this.textContent = to; });
    only("OPTION", "selected", function () {
      var s = this.closest("select");
      return s ? options(s)[chosen(s)] === this : this.hasAttribute("selected");
    }, function (on) {
      var s = this.closest("select");
      if (!s) { if (on) this.setAttribute("selected", ""); else this.removeAttribute("selected"); }
      else if (on) choose(s, options(s).indexOf(this));
      else if (this.selected) { choose(s, -1); choose(s, chosen(s)); }
    });
  })();
  // Kept as long as the document is open.
  ["localStorage", "sessionStorage"].forEach(function (name) {
    try { if (globalThis[name]) return; } catch (e) {}
    var kept = new Map();
    globalThis[name] = {
      getItem: function (k) { k = String(k); return kept.has(k) ? kept.get(k) : null; },
      setItem: function (k, v) { kept.set(String(k), String(v)); },
      removeItem: function (k) { kept.delete(String(k)); },
      clear: function () { kept.clear(); },
      key: function (n) { return Array.from(kept.keys())[n] || null; },
      get length() { return kept.size; },
    };
  });
  var adds = function (name, f) { if (!(name in all)) all[name] = f; };
  adds("toggleAttribute", function (n, on) {
    if (on === undefined) on = !this.hasAttribute(n);
    if (on) this.setAttribute(n, ""); else this.removeAttribute(n);
    return !!on;
  });
  // Done as by the hand, right after the script.
  adds("click", function () { this.setAttribute("data-rq-click", ""); post("click"); });
  adds("requestSubmit", function () {
    var b = controls(this).filter(function (i) { return i.tagName === "BUTTON" && i.type !== "button" && i.type !== "reset" || i.type === "submit"; })[0];
    if (!b) throw new Error("a form without a button can't be sent here");
    b.click();
  });
  adds("checkValidity", function () { return this.tagName === "FORM" ? !lacks(this) : !(this.required && !this.value); });
  adds("reportValidity", function () { var one = this.tagName === "FORM" && lacks(this); if (one) one.focus(); return this.checkValidity(); });
  adds("setPointerCapture", function () {});
  adds("releasePointerCapture", function () {});
  adds("hasPointerCapture", function () { return false; });
  if (!("hidden" in document)) document.hidden = false;
  if (!("visibilityState" in document)) document.visibilityState = "visible";
  if (!document.hasFocus) document.hasFocus = function () { return true; };
  if (!("forms" in document)) Object.defineProperty(document, "forms", { get: function () { return document.querySelectorAll("form"); } });
  if (!document.getElementsByName) document.getElementsByName = function (n) { return [].slice.call(document.querySelectorAll("[name]")).filter(function (e) { return e.getAttribute("name") === n; }); };
  var born = Date.now();
  if (!globalThis.performance) globalThis.performance = { timeOrigin: born, now: function () { return Date.now() - born; }, mark: function () {}, measure: function () {} };
  if (!globalThis.requestIdleCallback) {
    globalThis.requestIdleCallback = function (f) { return setTimeout(function () { f({ didTimeout: false, timeRemaining: function () { return 10; } }); }, 1); };
    globalThis.cancelIdleCallback = clearTimeout;
  }
  if (!globalThis.crypto) globalThis.crypto = {
    getRandomValues: function (a) { for (var i = 0; i < a.length; i++) a[i] = Math.floor(Math.random() * 4294967296); return a; },
    randomUUID: function () { return "10000000-1000-4000-8000-100000000000".replace(/[018]/g, function (c) { return (+c ^ (Math.random() * 16) >> (+c / 4)).toString(16); }); },
  };
  if (!all.insertAdjacentHTML) all.insertAdjacentHTML = function (where, html) {
    var t = document.createElement("div"), at = this;
    t.innerHTML = html;
    var new_ = [].slice.call(t.childNodes), first = at.firstChild, next = at.nextSibling;
    new_.forEach(function (n) {
      if (/^beforeend$/i.test(where)) at.appendChild(n);
      else if (/^afterbegin$/i.test(where)) at.insertBefore(n, first);
      else at.parentNode.insertBefore(n, /^beforebegin$/i.test(where) ? at : next);
    });
  };
  if (!("open" in all)) Object.defineProperty(all, "open", {
    configurable: true,
    get: function () { return /^(DETAILS|DIALOG)$/.test(this.tagName) ? this.hasAttribute("open") : undefined; },
    set: function (on) { if (on) this.setAttribute("open", ""); else this.removeAttribute("open"); },
  });
  if (!all.showModal) {
    all.show = function () { this.setAttribute("open", ""); };
    all.showModal = function () { this.setAttribute("open", ""); this.setAttribute("data-modal", ""); };
    all.close = function (value) {
      if (!this.hasAttribute("open")) return;
      if (value !== undefined) this.returnValue = value;
      this.removeAttribute("open");
      this.removeAttribute("data-modal");
      if (typeof this.onclose === "function") this.onclose();
    };
  }
  if (typeof globalThis.FormData !== "function") {
    var FormData = globalThis.FormData = function (form) {
      var all = this.all = [];
      if (form) [].slice.call(form.querySelectorAll("input,textarea,select")).forEach(function (i) {
        if (!i.name || i.disabled || /^(submit|button|reset|image|file)$/.test(i.type)) return;
        if ((i.type === "checkbox" || i.type === "radio") && !i.checked) return;
        all.push([i.name, i.type === "checkbox" || i.type === "radio" ? i.getAttribute("value") || "on" : i.value]);
      });
    };
    FormData.prototype = {
      constructor: FormData,
      get: function (k) { var f = this.all.filter(function (p) { return p[0] === k; })[0]; return f ? f[1] : null; },
      getAll: function (k) { return this.all.filter(function (p) { return p[0] === k; }).map(function (p) { return p[1]; }); },
      has: function (k) { return this.get(k) !== null; },
      append: function (k, v) { this.all.push([String(k), String(v)]); },
      set: function (k, v) { this.delete(k); this.append(k, v); },
      delete: function (k) { this.all = this.all.filter(function (p) { return p[0] !== k; }); },
      forEach: function (f) { this.all.forEach(function (p) { f(p[1], p[0]); }); },
      entries: function () { return this.all[Symbol.iterator](); },
      keys: function () { return this.all.map(function (p) { return p[0]; })[Symbol.iterator](); },
      values: function () { return this.all.map(function (p) { return p[1]; })[Symbol.iterator](); },
    };
    FormData.prototype[Symbol.iterator] = FormData.prototype.entries;
  }
  // Digits in threes, as every browser writes them here.
  Number.prototype.toLocaleString = function (_, o) {
    var n = Number(this);
    if (!isFinite(n)) return String(n);
    o = o || {};
    var least = o.minimumFractionDigits || 0, most = o.maximumFractionDigits === undefined ? Math.max(3, least) : o.maximumFractionDigits;
    if (o.style === "percent") { n *= 100; if (o.maximumFractionDigits === undefined) most = least; }
    var p = Math.abs(n).toFixed(most).split("."), f = p[1] || "";
    while (f.length > least && f.charAt(f.length - 1) === "0") f = f.slice(0, -1);
    return (n < 0 ? "-" : "") + p[0].replace(/\B(?=(\d{3})+$)/g, ",") + (f ? "." + f : "") + (o.style === "percent" ? "%" : "");
  };
  __wire();
  __selects();
})();
