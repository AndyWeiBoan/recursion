// The ↻ beside a model picker's label: asks the agent's CLI for its models again, for when it was
// upgraded while the app was open.
import { refreshModels, useModels } from "./client";
import { t } from "./i18n";
import { Icon } from "./icons";
import type { AgentKind } from "./types";

export function ModelRefresh({ kind }: { kind: AgentKind }) {
  const { loading } = useModels(kind);
  return (
    <button type="button" className="model-refresh" onClick={() => refreshModels(kind)} disabled={loading} title={t("agent.refreshModels")} aria-label={t("agent.refreshModels")}>
      <Icon name={loading ? "busy" : "reload"} size={13} />
    </button>
  );
}
