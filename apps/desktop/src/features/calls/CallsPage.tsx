import { useExperience, configure } from "../../app/experience";
import { usePageData } from "../../shell/ConnectionProvider";
import { useReturnState } from "../../routes/useDestination";
import { lazy, Suspense, useMemo, useState } from "react";
import { useLocation, useNavigate, useSearchParams } from "react-router-dom";
import type { OverviewObservedModel } from "../../api/generated";
import { useCalls } from "../../api/calls";
import { useModels } from "../../api/models";
import { useOverview } from "../../api/overview";
import { usePlugins } from "../../api/plugins";
import { useI18n } from "../../i18n/store";
import { useCursorDisplayName } from "../../app/preferences";
import { buildModelSelectOptions } from "../../shared/utils/modelOptions";
import { CallTable } from "./CallTable";
import { resolveCallSource } from "./callSource";
import { PageContent } from "../../shell/layout/PageContent";
import { PageActions } from "../../shell/PageActions";
import { Button } from "../../ui/Button";
import { ModelSelect } from "../../ui/ModelSelect";
import { Icon } from "../../ui/Icon";
import { refreshIcon } from "../../ui/icons";
import controls from "../../ui/Controls.module.scss";
import { TooltipTrigger } from "../../ui/TooltipTrigger";
import { Select } from "../../ui/Select";
import styles from "./CallsPage.module.scss";

const Inspector = lazy(() => import("./CallDetailsPage").then((module) => ({ default: module.CallInspector })));

export function CallsPage() {
  const { calls: view } = useExperience();
  const [inspected, setInspected] = useReturnState<string | null>("inspected", null);
  const { locale } = useI18n();
  const cursorDisplayName = useCursorDisplayName();
  const [params, setParams] = useSearchParams();
  const location = useLocation();
  const statusFilter = params.get("status") ?? "";
  const modelFilter = params.get("model_hash") ?? "";
  const clientFilter = params.get("client") ?? "";
  const from = Number(params.get("from_ms")) || null;
  const to = Number(params.get("to_ms")) || null;
  const [scrolled, setScrolled] = useState(false);
  const change = (key: string, value: string) => {
    const next = new URLSearchParams(params);
    if (value) next.set(key, value);
    else next.delete(key);
    setScrolled(false);
    setInspected(null);
    setParams(next, { replace: true, state: location.state });
  };
  const { data: catalog } = useModels();
  const { data: plugins = [] } = usePlugins();
  const { data: allTimeOverview } = useOverview();
  const query = useCalls(
    {
      group_by: view,
      client: clientFilter || undefined,
      status: statusFilter || null,
      model_hash: modelFilter || null,
      from_ms: from,
      to_ms: to,
    },
    scrolled || inspected !== null,
  );
  const navigate = useNavigate();
  const loaded = !!query.data;
  usePageData("calls", loaded);
  const calls = useMemo(() => query.data?.pages.flatMap((page) => page.items) ?? [], [query.data]);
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
    () =>
      buildModelSelectOptions({
        models: catalog?.items ?? [],
        plugins,
        locale,
        leading: [{ value: "", label: t("全部"), group: "Cursor" }],
        observedModels,
        onlyObserved: true,
        fallbackValue: modelFilter || undefined,
      }),
    [catalog?.items, locale, modelFilter, observedModels, plugins],
  );

  const content = (
    <div className={styles.workspace}>
      <div className={styles.page}>
        <div style={{ display: "flex", gap: 6, alignItems: "center", flexWrap: "wrap" }}>
          {[
            ["request", t("按请求")],
            ["attempt", t("按尝试")],
            ["session", t("按会话")],
          ].map(([id, name]) => (
            <Button
              size="small"
              variant={view === id ? "primary" : "ghost"}
              key={id}
              onClick={() => {
                setScrolled(false);
                configure({ calls: id });
              }}
            >
              {name}
            </Button>
          ))}
        </div>
        {from && to && (
          <span className={styles.range}>
            {new Date(from).toLocaleString()} – {new Date(to).toLocaleString()}
          </span>
        )}
        {query.isError && !calls.length ? (
          <div className={styles.stateBox} role="alert">
            <strong>{t("无法加载调用记录")}</strong>
            <span>{query.error instanceof Error ? query.error.message : String(query.error)}</span>
            <Button size="small" onClick={() => void query.refetch()}>
              {t("重试")}
            </Button>
          </div>
        ) : query.isPending ? (
          <div className={styles.stateBox} role="status">
            {t("正在加载…")}
          </div>
        ) : !calls.length ? (
          <div className={styles.stateBox}>
            <strong>{params.size ? t("没有匹配的调用记录") : t("暂无调用记录")}</strong>
            {!params.size && <span>{t("开启任意客户端接管或调用外部 API 后，记录会实时显示在这里。")}</span>}
          </div>
        ) : (
          <>
            <div className={styles.tableArea}>
              <CallTable
                key={view + params.toString()}
                view={view}
                calls={calls}
                anchor={location.state?.anchor ?? inspected ?? undefined}
                selectedId={inspected}
                onScrolled={setScrolled}
                sourceForCall={(call) => resolveCallSource(call, catalog?.items ?? [], plugins)}
                onDetails={(call) =>
                  window.innerWidth >= 1200
                    ? setInspected(call.call_id)
                    : navigate("/calls/" + encodeURIComponent(call.call_id), {
                        state: { search: location.search },
                      })
                }
              />
            </div>
          </>
        )}
        <div className={styles.paginationFooter}>
          <span>{t("已加载 {count} 条", { count: calls.length })}</span>
          {params.size > 0 && (
            <Button
              size="small"
              onClick={() => {
                setScrolled(false);
                setInspected(null);
                setParams({}, { replace: true });
              }}
            >
              {t("清除筛选")}
            </Button>
          )}
          {(query.hasNew || query.data?.pageParams[0] != null) && (
            <Button
              size="small"
              onClick={() => {
                setScrolled(false);
                void query.restart();
              }}
            >
              {query.hasNew ? t("有新记录") : t("返回最新")}
            </Button>
          )}
          {query.hasNextPage && (
            <Button size="small" disabled={query.isFetchingNextPage} onClick={() => void query.fetchNextPage()}>
              {query.isFetchingNextPage
                ? t("正在加载更多…")
                : query.isFetchNextPageError
                  ? t("重试")
                  : t("加载更早记录")}
            </Button>
          )}
        </div>
      </div>
      {inspected && (
        <Suspense fallback={null}>
          <Inspector key={inspected} callId={inspected} onClose={() => setInspected(null)} />
        </Suspense>
      )}
    </div>
  );

  return (
    <>
      <PageActions position="left">
        <div className={styles.filters}>
          <Select
            variant="toolbar"
            triggerLabel={!clientFilter ? t("客户端") : undefined}
            ariaLabel={t("按客户端筛选")}
            value={clientFilter}
            options={[
              { value: "", label: t("全部客户端") },
              { value: "cursor", label: cursorDisplayName },
              { value: "claude_code", label: "Claude Code" },
              { value: "claude_desktop", label: "Claude Desktop" },
              { value: "codex", label: "Codex" },
              { value: "acp_panel", label: "CR BYOK · Agent" },
              { value: "external_api", label: t("外部 API") },
              { value: "model_test", label: t("模型测试") },
            ]}
            onChange={(value) => change("client", value)}
          />
          <Select
            variant="toolbar"
            triggerLabel={!statusFilter ? t("状态") : undefined}
            ariaLabel={t("按状态筛选")}
            value={statusFilter}
            options={[
              { value: "", label: t("全部状态") },
              { value: "completed", label: t("成功") },
              { value: "error", label: t("失败") },
              { value: "running", label: t("进行中") },
              { value: "cancelled", label: t("已取消") },
            ]}
            onChange={(value) => change("status", value)}
          />
          <div className={styles.modelFilter}>
            <ModelSelect
              mode="single"
              label={t("模型")}
              value={modelFilter}
              options={modelOptions}
              onChange={(value) => change("model_hash", value)}
            />
          </div>
        </div>
        <TooltipTrigger label={t("刷新")}>
          <button
            className={controls.iconButton}
            aria-label={t("刷新")}
            disabled={query.isFetchingNextPage}
            onClick={() => {
              setScrolled(false);
              void query.restart();
            }}
          >
            <Icon icon={refreshIcon} size="1.1em" />
          </button>
        </TooltipTrigger>
      </PageActions>
      <PageContent
        fixed
        title={t("调用记录")}
        contentClassName={styles.pageContent}
        sections={[{ key: "calls", estimatedHeight: 720, content }]}
      />
    </>
  );
}
