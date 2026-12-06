// The ↻ beside a model picker's label: asks the agent's CLI for its models again, for when it was
// upgraded while the app was open.
import { refreshModels, useModels } from "./client";
import { t } from "./i18n";
import { Icon } from "./icons";
import type { AgentKind } from "./types";

/** `also`: another CLI asked at the same time (a picker listing both). */
export function ModelRefresh({ kind, also }: { kind: AgentKind; also?: AgentKind }) {
  const a = useModels(kind);
  const b = useModels(also ?? kind);
  const loading = a.loading || b.loading;
  return (
    <button type="button" className="model-refresh" onClick={() => (refreshModels(kind), also && refreshModels(also))} disabled={loading} title={t("agent.refreshModels")} aria-label={t("agent.refreshModels")}>
      <Icon name={loading ? "busy" : "reload"} size={13} />
    </button>
  );
}
