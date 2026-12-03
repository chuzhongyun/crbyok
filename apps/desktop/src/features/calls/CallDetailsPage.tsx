import { useParams } from "react-router-dom";
import { useCallRequest, useCallResponse, useCallSummary, useCallTrace } from "../../api/calls";
import { CallDetails } from "./CallDetails";
import { TitledCard } from "../../ui/TitledCard";
import styles from "./CallDetailsPage.module.scss";
import { ScrollableContent } from "../../ui/ScrollableContent";

export function CallDetailsPage() {
  const { callId = "" } = useParams();
  const summary = useCallSummary(callId);
  const request = useCallRequest(callId);
  const response = useCallResponse(callId);
  const trace = useCallTrace(callId);
  const error = summary.error ?? request.error ?? response.error ?? trace.error;
  const chunks = response.data?.pages.flatMap((page) => page.chunks) ?? [];
  const totalChunks = response.data?.pages.at(-1)?.total_chunks ?? chunks.length;

  const content = error
    ? <TitledCard title={t("无法加载调用详情")}><div style={{ padding: 16 }}>{error.message}</div></TitledCard>
    : summary.data
      ? <CallDetails
          call={summary.data}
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
    <ScrollableContent className={styles.scroller} contentClassName={styles.content}>
      <h1>{summary.data?.display_name ?? t("调用详情")}</h1>
      {content}
    </ScrollableContent>
  </main>;
}
