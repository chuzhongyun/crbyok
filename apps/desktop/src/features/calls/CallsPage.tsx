import { useMemo, useState } from "react";
import { useNavigate } from "react-router-dom";
import { useCalls } from "../../api/calls";
import { useModels } from "../../api/models";
import { usePlugins } from "../../api/plugins";
import { useI18n } from "../../i18n/store";
import { buildModelSelectOptions } from "../../shared/utils/modelOptions";
import { CallTable } from "./CallTable";
import { PageContent } from "../../shell/layout/PageContent";
import { PageActions } from "../../shell/PageActions";
import { Button } from "../../ui/Button";
import { ModelSelect } from "../../ui/ModelSelect";
import { Select } from "../../ui/Select";
import styles from "./CallsPage.module.scss";

export function CallsPage() {
  const { locale } = useI18n();
  const [statusFilter, setStatusFilter] = useState("");
  const [modelFilter, setModelFilter] = useState("");
  const { data: catalog } = useModels();
  const { data: plugins = [] } = usePlugins();
  const query = useCalls({
    status: statusFilter || null,
    model_hash: modelFilter || null,
  });
  const navigate = useNavigate();
  const calls = query.data?.pages.flatMap((page) => page.items) ?? [];
  const modelOptions = useMemo(
    () => buildModelSelectOptions({
      models: catalog?.items ?? [],
      plugins,
      locale,
      leading: [{ value: "", label: t("全部模型"), group: "Cursor" }],
      includeDisabledPlugins: true,
    }),
    [catalog?.items, locale, plugins],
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
          <span>{t("开启 Cursor 接管或调用外部 API 后，记录会实时显示在这里。")}</span>
        </div>
      ) : (
        <>
          <div className={styles.tableArea}>
            <CallTable
              calls={calls}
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
