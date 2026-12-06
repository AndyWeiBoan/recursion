// A place in the code shown as a tag (`ui/src/App.tsx:206`, a sent selection): right-click (or
// click a tag in an answer) to open it in Neovim or VS Code, at its line, or copy it.
import { useEffect, useState } from "react";
import { t } from "./i18n";
import { send, toast } from "./client";
import { copyText } from "./clipboard";
import { FloatMenu } from "./SessionTree";

type Open = { el: HTMLElement; panel: string; path: string; line: number };

export function LocMenu() {
  const [at, setAt] = useState<Open | null>(null);
  useEffect(() => {
    const pick = (e: MouseEvent, click: boolean) => {
      const el = (e.target as HTMLElement).closest?.<HTMLElement>(".loc-tag");
      // A sent selection's tag opens its lines on a click: its menu is on the right button only.
      if (!el || (click && el.tagName === "BUTTON")) return;
      const panel = el.closest<HTMLElement>("[data-panel]")?.dataset.panel;
      if (!panel) return;
      e.preventDefault();
      e.stopPropagation();
      setAt({ el, panel, path: el.dataset.path ?? "", line: Number(el.dataset.line) || 1 });
    };
    const menu = (e: MouseEvent) => pick(e, false);
    const click = (e: MouseEvent) => pick(e, true);
    document.addEventListener("contextmenu", menu, true);
    document.addEventListener("click", click, true);
    return () => {
      document.removeEventListener("contextmenu", menu, true);
      document.removeEventListener("click", click, true);
    };
  }, []);
  if (!at) return null;
  const open = (editor: "nvim" | "vscode") => (send({ t: "editor_open", panel: at.panel, path: at.path, line: at.line, editor }), setAt(null));
  return (
    <FloatMenu anchor={at.el} onClose={() => setAt(null)}>
      <button onClick={() => open("nvim")}>{t("loc.nvim")}</button>
      <button onClick={() => open("vscode")}>{t("loc.vscode")}</button>
      <div className="menu-sep" />
      <button onClick={() => (void copyText(`${at.path}:${at.line}`).then((ok) => ok && toast(t("code.copied"), true)), setAt(null))}>{t("loc.copy")}</button>
    </FloatMenu>
  );
}
