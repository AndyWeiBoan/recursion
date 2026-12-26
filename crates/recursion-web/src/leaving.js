(() => {
    const all = [...document.querySelectorAll('*')], at = document.activeElement;
    const fields = [...document.querySelectorAll('input,textarea,select')];
    const plain = (e) => !/^(hidden|button|submit|reset|image)$/.test(e.type);
    const words = (e) => /^(textarea|input)$/i.test(e.tagName) && plain(e) && !/^(checkbox|radio|range|color)$/.test(e.type) && e.getClientRects().length && e.value;
    if (TYPED) {
        if ((at && at.tagName === 'IFRAME') || all.some((e) => e.shadowRoot || (e.isContentEditable && e.textContent.trim())) || fields.some((e) => e.type === 'file' && e.files.length)) return 'stay';
        if (!PRESSED && fields.some(words)) return 'stay';
    }
    let kept = [];
    try { kept = Object.entries(sessionStorage); } catch {}
    const held = TYPED ? fields.map((e, i) => [i, e.tagName + e.type + e.name, /^(checkbox|radio)$/.test(e.type) ? e.checked : e.value]).filter((_, i) => plain(fields[i]) && fields[i].type !== 'file') : [];
    return JSON.stringify([location.origin, kept, location.href, held, scrollY]);
})()
