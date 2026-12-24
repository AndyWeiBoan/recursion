import { RenderBoundary } from "./RenderBoundary";
import { createRoot } from "react-dom/client";
import App from "./App";
import { useLang } from "./i18n";
import { installClipboardKeys } from "./clipboard";
import { connect } from "./client";
import { startBeat } from "./beat";
import "./styles.css";
import "./look-claude.css";
// Before the first paint: the fonts chosen on this computer.
import "./appearance";

// Linux: a mark for look-claude.css, which turns off the hover fades there (being tried against a shake, see there).
if (/Linux/.test(navigator.userAgent) && !/Android/.test(navigator.userAgent)) document.documentElement.dataset.os = "linux";
connect();
installClipboardKeys();
startBeat();
// A new language re-renders everything: text is looked up while rendering.
function Root() {
  return <App key={useLang()} />;
}

if ("__TAURI_INTERNALS__" in window)
  void Promise.all([import("@tauri-apps/api/core"), import("./pageMemory")]).then(([{ invoke }, m]) => m.keepPageSmall(() => invoke("page_gc")));

createRoot(document.getElementById("root")!).render(<RenderBoundary><Root /></RenderBoundary>);

// Dev only: the scripted walkthrough for the how-to video (`RECURSION_TOUR=1` on a debug app).
if ((import.meta as { env?: { DEV?: boolean } }).env?.DEV && "__TAURI_INTERNALS__" in window) {
  import("@tauri-apps/api/core")
    .then(({ invoke }) => invoke<string | null>("dev_tour"))
    .then((project) => {
      if (project) import("./devtour").then((t) => t.start(project));
    });
}
