(() => {
    const [, , href, held, down] = KEPT;
    if (!(held.length || down) || location.href !== href) return;
    let moved = false;
    for (const t of ['wheel', 'mousedown', 'keydown']) addEventListener(t, () => moved = true, { once: true, capture: true });
    let left = held, tries = 0;
    const put = () => {
        const fields = document.querySelectorAll('input,textarea,select');
        left = left.filter(([i, what, value]) => {
            const e = fields[i];
            if (!e || e.tagName + e.type + e.name !== what) return true;
            const key = typeof value === 'boolean' ? 'checked' : 'value';
            if (e[key] === value) return false;
            const own = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(e), key);
            own && own.set ? own.set.call(e, value) : (e[key] = value);
            for (const t of ['input', 'change']) e.dispatchEvent(new Event(t, { bubbles: true }));
            return false;
        });
        // Long enough by now, and no hand at it since.
        const back = down && !moved && Math.abs(scrollY - down) > 2;
        if (back) scrollTo({ top: down, behavior: 'instant' });
        if ((left.length || (back && Math.abs(scrollY - down) > 2)) && tries++ < 20) setTimeout(put, 250);
    };
    put();
})()
