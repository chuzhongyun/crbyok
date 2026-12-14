import { useMemo, useState } from "react";
import { useNavigate } from "react-router-dom";
import type { OverviewObservedModel } from "../../api/generated";
import { useCalls } from "../../api/calls";
import { useModels } from "../../api/models";
import { useOverview } from "../../api/overview";
import { usePlugins } from "../../api/plugins";
import { useI18n } from "../../i18n/store";
import { useCursorDisplayName } from "../../app/preferences";
import { buildModelSelectOptions } from "../../shared/utils/modelOptions";
import { CallTable } from "./CallTable";
import { resolveCallClient, resolveCallSource, type CallClientKind } from "./callSource";
import { PageContent } from "../../shell/layout/PageContent";
import { PageActions } from "../../shell/PageActions";
import { Button } from "../../ui/Button";
import { ModelSelect } from "../../ui/ModelSelect";
import { Select } from "../../ui/Select";
import styles from "./CallsPage.module.scss";

export function CallsPage() {
  const { locale } = useI18n();
  const cursorDisplayName = useCursorDisplayName();
  const [statusFilter, setStatusFilter] = useState("");
  const [clientFilter, setClientFilter] = useState<"" | CallClientKind>("");
  const [modelFilter, setModelFilter] = useState("");
  const { data: catalog } = useModels();
  const { data: plugins = [] } = usePlugins();
  const { data: allTimeOverview } = useOverview();
  const query = useCalls({
    status: statusFilter || null,
    model_hash: modelFilter || null,
  });
  const navigate = useNavigate();
  const rawCalls = useMemo(() => query.data?.pages.flatMap((page) => page.items) ?? [], [query.data]);
  const calls = useMemo(
    () => (clientFilter ? rawCalls.filter((call) => resolveCallClient(call).kind === clientFilter) : rawCalls),
    [clientFilter, rawCalls],
  );
  const observedModels = useMemo(() => {
    const byHash = new Map<string, OverviewObservedModel>();
    for (const item of allTimeOverview?.observed_models ?? []) {
      if (item.model_hash) byHash.set(item.model_hash, item);
    }
    for (const call of calls) {
      if (!call.model_hash) continue;
      const testCall = call.call_id.startsWith("model-test-");
      const existing = byHash.get(call.model_hash);
      if (!existing) {
        byHash.set(call.model_hash, {
          model_hash: call.model_hash,
          model_id: call.model_id,
          display_name: call.display_name,
          provider_type: call.provider_type,
          provider_url: call.provider_url,
          test_only: testCall,
        });
      } else if (existing.test_only && !testCall) {
        byHash.set(call.model_hash, { ...existing, test_only: false });
      }
    }
    return [...byHash.values()];
  }, [allTimeOverview?.observed_models, calls]);
  const modelOptions = useMemo(
    () => buildModelSelectOptions({
      models: catalog?.items ?? [],
      plugins,
      locale,
      leading: [{ value: "", label: t("全部模型"), group: "Cursor" }],
      observedModels,
      onlyObserved: true,
      fallbackValue: modelFilter || undefined,
    }),
    [catalog?.items, locale, modelFilter, observedModels, plugins],
  );

  const content = (
    <div className={styles.page}>
      {query.isError ? (
        <div className={styles.stateBox} role="alert">
          <strong>{t("无法加载调用记录")}</strong>
          <span>{query.error instanceof Error ? query.error.message : String(query.error)}</span>
          <Button size="small" onClick={() => void query.refetch()}>{t("重试")}</Button>
        </div>
      ) : calls.length === 0 && !query.isLoading ? (
        <div className={styles.stateBox}>
          <strong>{t("暂无调用记录")}</strong>
          <span>{t("开启任意客户端接管或调用外部 API 后，记录会实时显示在这里。")}</span>
        </div>
      ) : (
        <>
          <div className={styles.tableArea}>
            <CallTable
              calls={calls}
              sourceForCall={(call) => resolveCallSource(call, catalog?.items ?? [], plugins)}
              onDetails={(call) => navigate(`/calls/${encodeURIComponent(call.call_id)}`)}
            />
          </div>
          {query.hasNextPage && (
            <div className={styles.paginationFooter}>
              <Button
                size="small"
                disabled={query.isFetchingNextPage}
                onClick={() => void query.fetchNextPage()}
              >
                {query.isFetchingNextPage ? t("正在加载更多…") : t("加载更多调用记录")}
              </Button>
            </div>
          )}
        </>
      )}
    </div>
  );

  return (
    <>
      <PageActions position="left">
        <div className={styles.filters}>
          <Select
            variant="toolbar"
            ariaLabel={t("按客户端筛选")}
            value={clientFilter}
            options={[
              { value: "", label: t("全部客户端") },
              { value: "cursor", label: cursorDisplayName },
              { value: "claude_code", label: "Claude Code" },
              { value: "codex", label: "Codex" },
              { value: "external_api", label: t("外部 API") },
              { value: "model_test", label: t("模型测试") },
            ]}
            onChange={(value) => setClientFilter(value as "" | CallClientKind)}
          />
          <Select
            variant="toolbar"
            ariaLabel={t("按状态筛选")}
            value={statusFilter}
            options={[
              { value: "", label: t("全部状态") },
              { value: "completed", label: t("成功") },
              { value: "error", label: t("失败") },
              { value: "running", label: t("进行中") },
              { value: "cancelled", label: t("已取消") },
            ]}
            onChange={setStatusFilter}
          />
          <div className={styles.modelFilter}>
            <ModelSelect
              mode="single"
              label={t("模型")}
              value={modelFilter}
              options={modelOptions}
              onChange={setModelFilter}
            />
          </div>
        </div>
      </PageActions>
      <PageContent
        fixed
        title={t("调用")}
        contentClassName={styles.pageContent}
        sections={[{ key: "calls", estimatedHeight: 720, content }]}
      />
    </>
  );
}
