// Tiny bridge so any component can ask "which panel kind?" before creating one.
import type { PanelKind } from "./types";
import type { PickRequest } from "./KindPicker";

let show: ((r: PickRequest | null) => void) | null = null;
let open = false;

export function registerPicker(fn: (r: PickRequest | null) => void) {
  show = (r) => {
    open = !!r;
    fn(r);
  };
}

/** `onSub`: the menu can also open it as the current chat's sub-window (a terminal or a browser). */
export function requestKind(title: string, anchor: DOMRect | null, onPick: (k: PanelKind) => void, onSub?: (k: PanelKind) => void) {
  show?.({ title, anchor, onPick, onSub });
}

export function closePicker() {
  show?.(null);
}

export function pickerOpen() {
  return open;
}
