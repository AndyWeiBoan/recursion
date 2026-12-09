// macOS-style window buttons for Linux under a tiling compositor (niri, Hyprland…), which draws no
// title bar: close, minimize, maximize, where macOS puts its own lights (the corner's left padding).
import { useEffect, useState } from "react";
import { t } from "./i18n";

const isTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

export function WindowLights() {
  const [bare, setBare] = useState(false);
  useEffect(() => {
    if (!isTauri) return;
    import("@tauri-apps/api/core").then(({ invoke }) => invoke<boolean>("bare_window")).then(setBare, () => {});
  }, []);
  if (!bare) return null;
  const act = (what: "close" | "minimize" | "toggleMaximize") => () => import("@tauri-apps/api/window").then(({ getCurrentWindow }) => getCurrentWindow()[what]());
  return (
    <span className="win-lights">
      <button className="win-light close" onClick={act("close")} title={t("win.close")} aria-label={t("win.close")}>
        <svg viewBox="0 0 8 8"><path d="M2 2l4 4M6 2L2 6" /></svg>
      </button>
      <button className="win-light min" onClick={act("minimize")} title={t("win.minimize")} aria-label={t("win.minimize")}>
        <svg viewBox="0 0 8 8"><path d="M1.5 4h5" /></svg>
      </button>
      <button className="win-light max" onClick={act("toggleMaximize")} title={t("win.maximize")} aria-label={t("win.maximize")}>
        <svg viewBox="0 0 8 8"><path d="M4 1.5v5M1.5 4h5" /></svg>
      </button>
    </span>
  );
}
