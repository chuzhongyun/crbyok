import { useMemo } from "react";
import { useNavigate, useParams } from "react-router-dom";
import { useCallRequest, useCallResponse, useCallSummary, useCallTrace } from "../../api/calls";
import { useModels } from "../../api/models";
import { usePlugins } from "../../api/plugins";
import { Button } from "../../ui/Button";
import { SourceBadge } from "../../ui/SourceBadge";
import { CallDetails } from "./CallDetails";
import { resolveCallClient, resolveCallSource } from "./callSource";
import { TitledCard } from "../../ui/TitledCard";
import styles from "./CallDetailsPage.module.scss";
import { ScrollableContent } from "../../ui/ScrollableContent";

export function CallDetailsPage() {
  const navigate = useNavigate();
  const { callId = "" } = useParams();
  const summary = useCallSummary(callId);
  const request = useCallRequest(callId);
  const response = useCallResponse(callId);
  const trace = useCallTrace(callId);
  const { data: catalog } = useModels();
  const { data: plugins = [] } = usePlugins();
  const error = summary.error ?? request.error ?? response.error ?? trace.error;
  const chunks = response.data?.pages.flatMap((page) => page.chunks) ?? [];
  const totalChunks = response.data?.pages.at(-1)?.total_chunks ?? chunks.length;
  const clientInfo = useMemo(
    () => (summary.data ? resolveCallClient(summary.data) : null),
    [summary.data],
  );
  const sourceLabel = useMemo(
    () => (summary.data ? resolveCallSource(summary.data, catalog?.items ?? [], plugins) : null),
    [catalog?.items, plugins, summary.data],
  );

  const content = error
    ? <TitledCard title={t("无法加载调用详情")}><div style={{ padding: 16 }}>{error.message}</div></TitledCard>
    : summary.data
      ? <CallDetails
          call={summary.data}
          sourceLabel={sourceLabel}
          request={request.data ?? null}
          chunks={chunks}
          totalChunks={totalChunks}
          hasMoreChunks={response.hasNextPage}
          loadingMoreChunks={response.isFetchingNextPage}
          onLoadMoreChunks={() => void response.fetchNextPage()}
          trace={trace.data ?? null}
        />
      : <TitledCard title={t("调用详情")}><div style={{ padding: 16 }}>{t("正在加载调用详情…")}</div></TitledCard>;

  return <main className={styles.root}>
    <div className={styles.titlebar} data-tauri-drag-region aria-hidden="true" />
    <ScrollableContent className={styles.scroller} contentClassName={styles.content}>
      <div className={styles.inner}>
        <header className={styles.pageHeader}>
          <Button size="small" onClick={() => navigate("/calls")}>{t("返回列表")}</Button>
          <h1>{summary.data?.display_name ?? t("调用详情")}</h1>
          {clientInfo && (
            <SourceBadge label={clientInfo.label} title={t("客户端")} />
          )}
          {sourceLabel && (
            <SourceBadge label={sourceLabel} title={t("来源")} />
          )}
        </header>
        {content}
      </div>
    </ScrollableContent>
  </main>;
}
