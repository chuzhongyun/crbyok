import { useEffect, useSyncExternalStore } from "react";
import type { ReactNode } from "react";
import { CONTROL_PROTOCOL_VERSION, CONTROL_SCHEMA_HASH } from "../api/generated";
import { useMeta } from "../api/meta";
import { connectionState, retryConnection, subscribeConnection } from "../api/session";
import { ApiScopeProvider } from "../app/ApiScope";
import { mark } from "../app/performance";
import { Button } from "../ui/Button";
import styles from "./ConnectionGate.module.scss";

/**
 * Keeps the shell usable while the embedded backend is still starting.
 *
 * The window paints before the listener exists, so a page that needs the
 * control API waits here instead of failing every request. Once the backend
 * answers, its identity becomes the scope of every query, so a restarted
 * backend cannot serve records cached from the previous process.
 */
export function ConnectionGate({ children }: { children: ReactNode }) {
  const state = useSyncExternalStore(subscribeConnection, connectionState);

  if (state.kind === "failed") {
    return <BootFailure message={state.message} onRetry={() => void retryConnection()} />;
  }
  if (state.kind === "connecting") return <BootPending />;

  return <MetaBoundary>{children}</MetaBoundary>;
}

function MetaBoundary({ children }: { children: ReactNode }) {
  const meta = useMeta();

  if (meta.isPending) return <BootPending />;
  if (meta.isError) {
    return <BootFailure message={errorText(meta.error)} onRetry={() => void meta.refetch()} />;
  }
  if (
    meta.data.control_protocol_version !== CONTROL_PROTOCOL_VERSION
    || meta.data.schema_hash !== CONTROL_SCHEMA_HASH
  ) {
    return (
      <BootFailure
        message={t("前端资源与本地服务版本不一致，请重新启动或重新安装应用。")}
        onRetry={() => void meta.refetch()}
      />
    );
  }

  const instanceId = meta.data.backend_instance_id;
  return <ReadyScope instanceId={instanceId}>{children}</ReadyScope>;
}

/**
 * Publishes the backend identity once `/meta` agrees with this build.
 *
 * Kept as its own component so the performance mark is a hook that always runs
 * in the same order; calling it after the early returns above would break the
 * Rules of Hooks on the transition from pending to ready.
 */
function ReadyScope({ instanceId, children }: { instanceId: string; children: ReactNode }) {
  useEffect(() => {
    mark("app.meta-ready");
  }, [instanceId]);
  return <ApiScopeProvider instanceId={instanceId}>{children}</ApiScopeProvider>;
}

function BootPending() {
  return (
    <main className={styles.root}>
      <div className={styles.panel}>
        <h1>{t("正在启动本地服务")}</h1>
        <p>{t("首次启动需要初始化数据库，通常很快完成。")}</p>
        <span className={styles.spinner} aria-hidden="true" />
      </div>
    </main>
  );
}

function BootFailure({ message, onRetry }: { message: string; onRetry: () => void }) {
  return (
    <main className={styles.root}>
      <div className={styles.panel}>
        <h1>{t("本地服务未能启动")}</h1>
        <p>{t("转发与统计依赖后台服务，界面暂时无法读取数据。")}</p>
        <pre>{message}</pre>
        <Button variant="primary" onClick={onRetry}>{t("重试")}</Button>
      </div>
    </main>
  );
}

function errorText(cause: unknown) {
  return cause instanceof Error ? cause.message : String(cause);
}
