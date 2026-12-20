import { Component, type ReactNode } from "react";
import { t } from "./i18n";

// Keep a broken panel from unmounting the rest of the desktop. Retry only on request.
export class RenderBoundary extends Component<{ children: ReactNode; panel?: boolean }, { error: string | null }> {
  state: { error: string | null } = { error: null };

  static getDerivedStateFromError(error: unknown) {
    return { error: error instanceof Error ? [error.message, error.stack].filter(Boolean).join("\n") : String(error) };
  }

  render() {
    if (this.state.error === null) return this.props.children;
    return (
      <section role="alert" style={{ padding: 24, maxHeight: "100%", minWidth: 0, overflow: "auto" }}>
        <strong>{t("render.failed")}</strong>
        <details style={{ marginBlock: 12 }}>
          <summary>{t("render.details")}</summary>
          <pre style={{ whiteSpace: "pre-wrap", overflowWrap: "anywhere", userSelect: "text", WebkitUserSelect: "text" }}>{this.state.error}</pre>
        </details>
        {this.props.panel && <button className="primary" onClick={() => this.setState({ error: null })}>{t("mcp.retry")}</button>}
        <button className="primary" style={{ marginInlineStart: this.props.panel ? 8 : 0 }} onClick={() => window.location.reload()}>{t("browser.reload")}</button>
      </section>
    );
  }
}
