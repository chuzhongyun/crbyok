import { usePageData } from "../../shell/ConnectionProvider";
import { useMemo, useState } from "react";
import { useLocation, useNavigate, useParams } from "react-router-dom";
import { useCallRequest, useCallResponse, useCallSummary, useCallTrace } from "../../api/calls";
import { useModels } from "../../api/models";
import { usePlugins } from "../../api/plugins";
import { Button } from "../../ui/Button";
import { SourceBadge } from "../../ui/SourceBadge";
import { useProviderCatalog } from "../../api/providers";
import { providerPage, pluginPage } from "../../routes/destinations";
import { useDestination } from "../../routes/useDestination";
import { CallDetails } from "./CallDetails";
import { callModelLabel, parsePluginId, resolveCallClient, resolveCallSource } from "./callSource";
import { TitledCard } from "../../ui/TitledCard";
import styles from "./CallDetailsPage.module.scss";
import { ScrollableContent } from "../../ui/ScrollableContent";

export function CallDetailsPage() {
  const { callId = "" } = useParams();
  return <CallInspector key={callId} callId={callId} />;
}

export function CallInspector({ callId, onClose }: { callId: string; onClose?: () => void }) {
  const navigate = useNavigate();
  const location = useLocation();
  const [tab, setTab] = useState("call");
  const summary = useCallSummary(callId);
  usePageData("call-details", !!summary.data);
  const request = useCallRequest(tab === "request" ? callId : "");
  const response = useCallResponse(tab === "response" ? callId : "");
  const trace = useCallTrace(tab === "cursor-trace" ? callId : "");
  const { data: catalog } = useModels();
  const { data: plugins = [] } = usePlugins();
  const go = useDestination();
  const { providers } = useProviderCatalog();
  const hash = summary.data?.model_hash;
  const provider = hash && providers.find((p) => p.models.some((m) => m.id === hash));
  const pluginId = summary.data && parsePluginId(summary.data);
  const plugin = plugins.find((p) => p.id === pluginId || (hash && p.providers.some((c) => c.models.some((m) => m.id === hash))));
  const error = summary.error;
  const panel =
    tab === "request" ? request : tab === "response" ? response : tab === "cursor-trace" ? trace : null;
  const chunks = response.data?.pages.flatMap((page) => page.chunks) ?? [];
  const totalChunks = response.data?.pages.at(-1)?.total_chunks ?? chunks.length;
  const clientInfo = useMemo(() => (summary.data ? resolveCallClient(summary.data) : null), [summary.data]);
  const sourceLabel = useMemo(
    () => (summary.data ? resolveCallSource(summary.data, catalog?.items ?? [], plugins) : null),
    [catalog?.items, plugins, summary.data],
  );

  const content = error ? (
    <TitledCard title={t("无法加载调用详情")}>
      <div role="alert">
        {error.message}{" "}
        <Button size="small" onClick={() => void summary.refetch()}>
          {t("重试")}
        </Button>
      </div>
    </TitledCard>
  ) : summary.data ? (
    <CallDetails
      onTabChange={setTab}
      panelState={
        panel?.isLoading ? (
          <p role="status">{t("正在加载…")}</p>
        ) : panel?.error && !panel.data ? (
          <p role="alert">
            {panel.error.message} <Button onClick={() => void panel.refetch()}>{t("重试")}</Button>
          </p>
        ) : null
      }
      call={summary.data}
      sourceLabel={sourceLabel}
      go={go}
      sourcePath={plugin ? pluginPage(plugin.id) : provider ? providerPage(provider.id) : undefined}
      request={request.data ?? null}
      chunks={chunks}
      totalChunks={totalChunks}
      hasMoreChunks={response.hasNextPage}
      loadingMoreChunks={response.isFetchingNextPage}
      onLoadMoreChunks={() => void response.fetchNextPage()}
      trace={trace.data ?? null}
    />
  ) : (
    <TitledCard title={t("调用详情")}>
      <div style={{ padding: 16 }}>{t("正在加载调用详情…")}</div>
    </TitledCard>
  );

  const Region = onClose ? "aside" : "main";
  return (
    <Region className={styles.root}>
      {!onClose && <div className={styles.titlebar} data-tauri-drag-region aria-hidden="true" />}
      <ScrollableContent className={styles.scroller} contentClassName={styles.content}>
        <div className={styles.inner}>
          <header className={styles.pageHeader}>
            {onClose && (
              <Button
                size="small"
                onClick={() =>
                  navigate("/calls/" + encodeURIComponent(callId), { state: { search: location.search } })
                }
              >
                {t("查看详情")}
              </Button>
            )}
            <Button
              size="small"
              onClick={
                onClose ??
                (() => location.state?.fromHome ? navigate("/",{replace:true}) :
                  navigate(
                    { pathname: "/calls", search: location.state?.search ?? "" },
                    { replace: true, state: { anchor: callId } },
                  ))
              }
            >
              {onClose ? t("关闭") : location.state?.fromHome ? t("返回首页") : t("返回列表")}
            </Button>
            <h1>{summary.data ? callModelLabel(summary.data) : t("调用详情")}</h1>
            {clientInfo && <SourceBadge label={clientInfo.label} title={t("客户端")} />}
            {sourceLabel && <SourceBadge label={sourceLabel} title={t("来源")} />}
          </header>
          {summary.data?.error_message && (
            <p role="alert" className={styles.error}>
              {summary.data.error_message}
            </p>
          )}
          {content}
        </div>
      </ScrollableContent>
    </Region>
  );
}
