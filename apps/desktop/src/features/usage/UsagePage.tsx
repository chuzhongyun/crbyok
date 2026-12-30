import { remember } from "../../app/launchSnapshot";
import { useConnection, usePageData } from "../../shell/ConnectionProvider";
import { PendingContent } from "../../shell/RoutePlaceholder";
import { lazy, Suspense, useCallback, useEffect, useMemo, useState } from "react";
import { ModelSelect } from "../../ui/ModelSelect";
import { useDestination, useReturnState } from "../../routes/useDestination";
import { useSidebarClients } from "../../api/sidebarClients";
import { useProviderCatalog } from "../../api/providers";
import { modelRows } from "../models/catalog";
import { harnessRoutes } from "../../shared/harnessClients";
import { Link } from "react-router-dom";
import { Button } from "../../ui/Button";
import type { Overview } from "../../api/generated";
import { EMPTY_OVERVIEW, useOverview } from "../../api/overview";
import { useModels } from "../../api/models";
import { usePlugins } from "../../api/plugins";
import { HomeMetrics } from "./metrics/HomeMetrics";
import { PageContent } from "../../shell/layout/PageContent";
import type { VirtualPageSection } from "../../shell/layout/VirtualPage";
import {
  OverviewTimeRangeFilter,
  type OverviewRangePreset,
  type QuickPreset,
} from "./overview/OverviewTimeRangeFilter";
import { PageActions } from "../../shell/PageActions";
import { formatTimeInput, parseTimeInput } from "../../shared/utils/parseTimeInput";
import { buildModelSelectOptions } from "../../shared/utils/modelOptions";
import { useI18n } from "../../i18n/store";

const DailyTokenUsageChart = lazy(async () => ({
  default: (await import("./charts/DailyTokenUsageChart")).DailyTokenUsageChart,
}));

const ContributionCalendarChart = lazy(async () => ({
  default: (await import("./charts/ContributionCalendarChart")).ContributionCalendarChart,
}));

type TimeRange = { startMs: number; endMs: number };

const CALENDAR_DAYS = 365;
const DAY_MS = 24 * 60 * 60_000;

function contributionCalendarData(overview: Overview, endMs: number) {
  const tokensByDate = new Map<string, number>();
  for (const bucket of overview.token_usage_series) {
    const date = new Date(bucket.bucket_start_ms).toISOString().slice(0, 10);
    const tokens =
      bucket.input_tokens + bucket.cache_read_tokens + bucket.cache_write_tokens + bucket.output_tokens;
    tokensByDate.set(date, (tokensByDate.get(date) ?? 0) + tokens);
  }
  const lastDay = new Date(Math.max(0, endMs - 1));
  lastDay.setUTCHours(0, 0, 0, 0);
  const firstDayMs = lastDay.getTime() - (CALENDAR_DAYS - 1) * DAY_MS;
  return Array.from({ length: CALENDAR_DAYS }, (_, offset) => {
    const date = new Date(firstDayMs + offset * DAY_MS).toISOString().slice(0, 10);
    return { date, tokens: tokensByDate.get(date) ?? 0 };
  });
}

function presetRange(preset: Exclude<OverviewRangePreset, "custom">, now = new Date()): TimeRange {
  const endMs = now.getTime();
  if (preset === "today") {
    const start = new Date(now);
    start.setHours(0, 0, 0, 0);
    return { startMs: start.getTime(), endMs };
  }
  if (preset === "month") {
    const start = new Date(now);
    start.setMonth(start.getMonth() - 1);
    return { startMs: start.getTime(), endMs };
  }
  const duration = preset === "ten-minutes" ? 10 * 60_000 : preset === "hour" ? 60 * 60_000 : 7 * 24 * 60 * 60_000;
  return { startMs: now.getTime() - duration, endMs };
}

export function UsagePage() {
  const { locale } = useI18n();
  const [preset, setPreset] = useReturnState<OverviewRangePreset>("preset", "month");
  const [quick, setQuick] = useReturnState<QuickPreset | null>("quick", null);
  const [customRange, setCustomRange] = useReturnState<TimeRange | null>("range", null);
  const [customOpen, setCustomOpen] = useState(false);
  const [customStart, setCustomStart] = useReturnState("start", "");
  const [customEnd, setCustomEnd] = useReturnState("end", "");
  const [appliedModels, setAppliedModels] = useReturnState<string[]>("models", []);
  const [rangeAnchor, setRangeAnchor] = useReturnState("anchor", () => Date.now());
  const selectedRange = useMemo(
    () => (preset === "custom" ? customRange : presetRange(preset, new Date(rangeAnchor))),
    [preset, customRange, rangeAnchor],
  );
  const { kind, history } = useConnection();
  const [browse, setBrowse] = useState(false);
  const overviewQuery = useOverview(selectedRange ? { ...selectedRange, preset, modelHashes: appliedModels } : undefined);
  const calendarQuery = useOverview(undefined, !!overviewQuery.data, true);
  const needOptions = browse || appliedModels.length > 0;
  const needHistory = needOptions || overviewQuery.data?.metrics.llm_calls === 0;
  const allTimeOverviewQuery = useOverview(undefined, needHistory);
  const modelsQuery = useModels(needOptions);
  const { data: plugins = [] } = usePlugins(needOptions);
  useEffect(() => {
    if (kind !== "ready" || preset === "custom") return;
    const refresh = () => {
      const now = Date.now();
      if (!document.hidden && Math.abs(now - rangeAnchor) >= 30_000) setRangeAnchor(now);
    };
    refresh();
    document.addEventListener("visibilitychange", refresh);
    window.addEventListener("focus", refresh);
    return () => {
      document.removeEventListener("visibilitychange", refresh);
      window.removeEventListener("focus", refresh);
    };
  }, [kind, preset, rangeAnchor, setRangeAnchor]);

  const { data, dataUpdatedAt, isPlaceholderData } = overviewQuery;
  useEffect(() => {
    if (!data || isPlaceholderData || history !== "ready" || preset !== "month" || appliedModels.length) return;
    const m = data.metrics;
    const denominator = Math.max(m.cache_read_tokens, m.prompt_tokens - m.cache_write_tokens);
    remember({ month: [
      dataUpdatedAt, m.llm_calls, m.failed_calls, m.token_usage,
      denominator ? Math.round(10000 * m.cache_read_tokens / denominator) : -1,
      ...data.token_usage_series.slice(-32).map(b => b.input_tokens + b.cache_read_tokens + b.cache_write_tokens + b.output_tokens),
    ] });
  }, [data, dataUpdatedAt, history, preset, appliedModels, isPlaceholderData]);
  const models = modelsQuery.data?.items ?? [];
  const loaded = !!overviewQuery.data;
  usePageData("usage", loaded);
  const filteredOverview = overviewQuery.data ?? EMPTY_OVERVIEW;
  const busy = overviewQuery.isFetching;

  const dailyTokenUsage = filteredOverview.token_usage_series.map((bucket) => ({
    bucketStartMs: bucket.bucket_start_ms,
    inputTokens: bucket.input_tokens,
    cacheReadTokens: bucket.cache_read_tokens,
    cacheWriteTokens: bucket.cache_write_tokens,
    outputTokens: bucket.output_tokens,
  }));
  const contribution = contributionCalendarData(calendarQuery.data ?? EMPTY_OVERVIEW, rangeAnchor);
  const metrics = {
    llmCalls: filteredOverview.metrics.llm_calls,
    successfulCalls: filteredOverview.metrics.successful_calls,
    failedCalls: filteredOverview.metrics.failed_calls,
    tokenUsage: filteredOverview.metrics.token_usage,
    promptTokens: filteredOverview.metrics.prompt_tokens,
    cacheReadTokens: filteredOverview.metrics.cache_read_tokens,
    cacheWriteTokens: filteredOverview.metrics.cache_write_tokens,
  };
  const openCustom = useCallback(
    (open: boolean) => {
      if (open && !customStart && !customEnd) {
        const now = new Date();
        setCustomEnd(formatTimeInput(now));
        setCustomStart(formatTimeInput(new Date(now.getTime() - 60 * 60_000)));
      }
      setCustomOpen(open);
    },
    [customStart, customEnd],
  );
  const applyCustom = () => {
    const startMs = parseTimeInput(customStart);
    const endMs = parseTimeInput(customEnd);
    if (startMs === null || endMs === null || startMs >= endMs) return;
    setCustomRange({ startMs, endMs });
    setQuick(null);
    setPreset("custom");
    setCustomOpen(false);
  };
  const selectQuick = (durationMs: number) => {
    const end = new Date();
    const start = new Date(end.getTime() - durationMs);
    setCustomStart(formatTimeInput(start));
    setCustomEnd(formatTimeInput(end));
    setCustomRange({ startMs: start.getTime(), endMs: end.getTime() });
    setQuick(durationMs === 4 * 60 * 60_000 ? "four-hours" : "twenty-four-hours");
    setPreset("custom");
    setCustomOpen(false);
  };
  const selectPreset = (value: Exclude<OverviewRangePreset, "custom">) => {
    setRangeAnchor(Date.now());
    setPreset(value);
    setQuick(null);
    setCustomOpen(false);
  };
  const refresh = async () => {
    setRangeAnchor(Date.now());
    await Promise.all([calendarQuery.refetch(), needHistory && allTimeOverviewQuery.refetch(), ...(preset === "custom" ? [overviewQuery.refetch()] : [])]);
  };
  const observedModels = useMemo(() => {
    const byHash = new Map<string, NonNullable<Overview["observed_models"]>[number]>();
    for (const item of [
      ...(allTimeOverviewQuery.data?.observed_models ?? []),
      ...(filteredOverview.observed_models ?? []),
    ]) {
      if (!item.model_hash) continue;
      const existing = byHash.get(item.model_hash);
      if (!existing) {
        byHash.set(item.model_hash, item);
      } else if (existing.test_only && !item.test_only) {
        byHash.set(item.model_hash, { ...existing, test_only: false });
      }
    }
    return [...byHash.values()];
  }, [allTimeOverviewQuery.data?.observed_models, filteredOverview.observed_models]);
  const modelOptions = useMemo(
    () =>
      buildModelSelectOptions({
        models,
        plugins,
        locale,
        observedModels,
        onlyObserved: true,
      }),
    [locale, models, observedModels, plugins],
  );
  const go = useDestination();
  const callParams = new URLSearchParams();
  if (selectedRange) {
    callParams.set("from_ms", String(selectedRange.startMs));
    callParams.set("to_ms", String(selectedRange.endMs));
  }
  if (appliedModels.length === 1) callParams.set("model_hash", appliedModels[0]);
  const sections: VirtualPageSection[] = [
    {
      key: "metrics",
      estimatedHeight: 110,
      content: (
        <>
          <HomeMetrics data={metrics} callsUrl={appliedModels.length <= 1 ? "/calls?" + callParams : undefined} />
          {appliedModels.length > 1 && (
            <ModelSelect
              mode="single"
              label={t("选择模型查看调用")}
              value=""
              options={modelOptions.filter((m) => appliedModels.includes(m.value))}
              onChange={(hash) => {
                const next = new URLSearchParams(callParams);
                next.set("model_hash", hash);
                go("/calls?" + next);
              }}
            />
          )}
        </>
      ),
    },
    {
      key: "daily-token-usage",
      estimatedHeight: 260,
      content: (
        <Suspense fallback={<PendingContent />}>
          <DailyTokenUsageChart data={dailyTokenUsage} granularity={filteredOverview.token_usage_granularity} />
        </Suspense>
      ),
    },
    {
      key: "activity",
      estimatedHeight: 130,
      content: calendarQuery.data ? (
        <Suspense fallback={<PendingContent />}>
          <ContributionCalendarChart data={contribution} />
        </Suspense>
      ) : (
        <PendingContent
          retry={calendarQuery.isError ? () => void calendarQuery.refetch() : undefined}
        />
      ),
    },
  ];

  return (
    <>
      <PageActions>
        <OverviewTimeRangeFilter
          value={preset}
          quick={quick}
          customOpen={customOpen}
          customStart={customStart}
          customEnd={customEnd}
          onModelIntent={() => setBrowse(true)}
          modelOptions={modelOptions}
          selectedModels={appliedModels}
          busy={busy}
          onSelect={selectPreset}
          onQuickSelect={selectQuick}
          onCustomOpenChange={openCustom}
          onCustomStartChange={setCustomStart}
          onCustomEndChange={setCustomEnd}
          onSelectedModelsChange={setAppliedModels}
          onCustomApply={applyCustom}
          onRefresh={() => void refresh()}
        />
      </PageActions>
      <PageContent
        title={t("用量统计")}
        sections={
          !loaded || !metrics.llmCalls
            ? [
                {
                  key: "state",
                  estimatedHeight: 140,
                  content: (
                    <div role="status">
                      {overviewQuery.isPending ? (
                        <PendingContent home={preset === "month" && !appliedModels.length} />
                      ) : overviewQuery.isError ? (
                        <>
                          <p>{overviewQuery.error.message}</p>
                          <Button onClick={() => void overviewQuery.refetch()}>{t("重试")}</Button>
                        </>
                      ) : !allTimeOverviewQuery.data ? (
                        <PendingContent
                          retry={
                            allTimeOverviewQuery.isError ? () => void allTimeOverviewQuery.refetch() : undefined
                          }
                        />
                      ) : allTimeOverviewQuery.data.metrics.llm_calls ? (
                        <>
                          <p>{t("所选范围内没有调用")}</p>
                          <Button
                            onClick={() => {
                              setAppliedModels([]);
                              selectPreset("month");
                            }}
                          >
                            {t("清除筛选")}
                          </Button>
                        </>
                      ) : (
                        <FirstCall />
                      )}
                    </div>
                  ),
                },
                ...(loaded ? sections : []),
              ]
            : sections
        }
      />
    </>
  );
}
function FirstCall() {
  const sources = useProviderCatalog(),
    plugins = usePlugins();
  // The navigation owns loading and retry. Read its cached selection only.
  const sidebar = useSidebarClients(false);
  const client = sidebar.data?.items.find((item) => item.visible)?.client;
  if (!sources.data || !plugins.data)
    return (
      <PendingContent
        retry={
          sources.isError || plugins.isError
            ? () => {
                void sources.refetch();
                void plugins.refetch();
              }
            : undefined
        }
      />
    );
  if (!sources.providers.length && !plugins.data.length)
    return (
      <>
        <p>{t("尚未配置任何供应商")}</p>
        <Link to="/providers?new=1">{t("添加供应商")}</Link>
      </>
    );
  const rows = modelRows(sources.providers, plugins.data, [], client);
  if (!rows.length) return <Link to="/models">{t("去添加模型")}</Link>;
  if (client && !rows.some((m) => !m.image && !m.issue))
    return (
      <>
        <p>{t("模型未开放")}</p>
        <Link to={"/models?client=" + client}>{t("检查未显示原因")}</Link>
      </>
    );
  return (
    <>
      <p>{t("暂无调用记录")}</p>
      <Link to={client ? harnessRoutes[client] : "/models"}>{client ? t("接管与诊断") : t("模型")}</Link>
    </>
  );
}
