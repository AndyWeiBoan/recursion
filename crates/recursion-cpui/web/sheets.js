// Documents over the window (src/web.rs, `By::Sheets`): each in a frame of its own, without the page's
// origin: its scripts can't reach the window, the daemon or what the browser keeps for them.
const all = new Map();
let say = () => {};

export function begin(f) {
  say = (m) => f(JSON.stringify(m));
}

addEventListener('message', (e) => {
  const d = e.data;
  const [id, s] = [...all].find(([, s]) => s.frame.contentWindow === e.source) ?? [];
  if (!s || d?.recursion !== 1) return;
  const text = typeof d.data === 'string' ? d.data : '';
  if (d.action === 'download' && d.data instanceof ArrayBuffer) {
    const a = document.createElement('a');
    a.href = URL.createObjectURL(new Blob([d.data]));
    a.download = String(d.name || 'download');
    a.click();
    setTimeout(() => URL.revokeObjectURL(a.href), 60000);
  } else if (d.action === 'reply' || d.action === 'prompt' || d.action === 'copy') say({ t: 'said', id, what: { action: d.action, data: text } });
  else if (d.action === 'pick') {
    const image = d.image && { alt: String(d.image.alt ?? ''), src: String(d.image.src ?? '') };
    say({ t: 'said', id, what: { action: 'pick', text: String(d.text ?? ''), image } });
    menu(s, id, Number(d.x) || 0, Number(d.y) || 0);
  } else if (d.action === 'unpick') shut();
});

// What the other button offers on words or a picture: to answer just that.
let open = null;
function shut() {
  open?.remove();
  open = null;
}
function menu(s, id, x, y) {
  shut();
  const at = s.frame.getBoundingClientRect();
  open = document.createElement('button');
  open.textContent = s.quote;
  open.style.cssText = `position:fixed;z-index:3;left:${at.left + x * s.zoom}px;top:${at.top + y * s.zoom}px;padding:6px 12px;font:13px system-ui,sans-serif;border:1px solid #8886;border-radius:8px;background:Canvas;color:CanvasText;color-scheme:light dark;box-shadow:0 4px 16px #0003`;
  open.onclick = () => { shut(); say({ t: 'menu', id, what: 'quote' }); };
  document.body.append(open);
}
addEventListener('pointerdown', (e) => { if (e.target !== open) shut(); }, true);

export function tell(text) {
  const m = JSON.parse(text);
  let s = all.get(m.id);
  if (m.t === 'open') {
    if (!s) {
      const frame = document.createElement('iframe');
      frame.setAttribute('sandbox', 'allow-scripts allow-forms allow-modals');
      frame.style.cssText = 'position:fixed;border:0;background:#fff;transform-origin:0 0;visibility:hidden;z-index:2';
      all.set(m.id, s = { frame, zoom: 1, quote: m.quote });
      frame.addEventListener('load', () => say({ t: 'info', id: m.id, title: '', url: '', loading: false }));
      document.body.append(frame);
    }
    s.frame.srcdoc = m.html ?? '';
  } else if (!s) return;
  else if (m.t === 'close') {
    s.frame.remove();
    all.delete(m.id);
    shut();
  } else if (m.t === 'place') {
    // Nowhere this frame: it stays as it is, out of sight.
    const st = s.frame.style;
    if (!m.at) return void (st.visibility = 'hidden', shut());
    const dots = devicePixelRatio, css = (n) => n / dots;
    const [x, y, w, h] = m.at.map(css), zoom = s.zoom = m.scale / dots;
    Object.assign(st, { left: `${x}px`, top: `${y}px`, width: `${w / zoom}px`, height: `${h / zoom}px`, transform: `scale(${zoom})`, visibility: 'visible' });
    // Cut to where it may be, and out of it what the window painted over it.
    const box = ([a, b, c, d]) => {
      const [l, t, r, u] = [(css(a) - x) / zoom, (css(b) - y) / zoom, (css(a + c) - x) / zoom, (css(b + d) - y) / zoom];
      return `M${l} ${t}H${r}V${u}H${l}Z`;
    };
    st.clipPath = m.holes.length ? `path(evenodd, "${box(m.clip)}${m.holes.map(box).join('')}")` : `path("${box(m.clip)}")`;
  }
}

/** A document in a tab of its own, as shut in there as here. */
export function outside(html) {
  const page = `<!doctype html><meta charset="utf-8"><style>html,body{margin:0;height:100%}iframe{border:0;width:100%;height:100%;display:block}</style><iframe sandbox="allow-scripts allow-forms allow-modals" srcdoc="${html.replace(/&/g, '&amp;').replace(/"/g, '&quot;')}"></iframe>`;
  const url = URL.createObjectURL(new Blob([page], { type: 'text/html' }));
  const t = window.open(url, '_blank');
  if (t) t.opener = null;
  setTimeout(() => URL.revokeObjectURL(url), 60000);
}
