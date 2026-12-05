// A list that opens from a button (a picker with a filter): it goes away once the human is done
// with it, clicking or tabbing anywhere outside the button and the list.
import { useEffect, useRef } from "react";

/** Put the returned ref on the element holding both the button and the list. */
export function useDismiss<T extends HTMLElement>(open: boolean, close: () => void) {
  const ref = useRef<T>(null);
  const done = useRef(close);
  done.current = close;
  useEffect(() => {
    if (!open) return;
    const el = ref.current;
    const away = (e: PointerEvent) => el && !el.contains(e.target as Node) && done.current();
    const left = (e: FocusEvent) => el && e.relatedTarget instanceof Node && !el.contains(e.relatedTarget) && done.current();
    window.addEventListener("pointerdown", away, true);
    el?.addEventListener("focusout", left);
    return () => (window.removeEventListener("pointerdown", away, true), el?.removeEventListener("focusout", left));
  }, [open]);
  return ref;
}
