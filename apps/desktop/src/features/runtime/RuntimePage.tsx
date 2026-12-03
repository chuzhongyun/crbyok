import { useIsMutating } from "@tanstack/react-query";
import { useCursorHarness } from "../../api/harness";
import { useRefreshAll } from "../../api/overview";
import { useModelCatalog } from "../../api/models";
import { usePlugins } from "../../api/plugins";
import { PageContent } from "../../shell/layout/PageContent";
import { CursorRuntimeSettings } from "./CursorRuntimeSettings";

export function RuntimePage() {
  const { data: status = null } = useCursorHarness();
  const { models } = useModelCatalog();
  const { data: plugins = [] } = usePlugins();
  const refreshAll = useRefreshAll();
  // A model or takeover mutation started on another page must disable the
  // runtime actions here, the same way the old global store's `cursorBusy` did.
  const busy = useIsMutating() > 0;

  return <PageContent title={t("运行与诊断")} sections={[{
    key: "runtime",
    estimatedHeight: status?.platform === "linux" ? 680 : 540,
    content: <CursorRuntimeSettings status={status} models={models} plugins={plugins} busy={busy} onRefresh={refreshAll} />,
  }]} />;
}
