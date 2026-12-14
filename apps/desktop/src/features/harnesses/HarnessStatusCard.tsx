import { copyTextToClipboard } from "../../api/client";
import type { ClientRuntimePresence, HarnessConfigState } from "../../api/generated";
import { TitledCard } from "../../ui/TitledCard";
import { TooltipTrigger } from "../../ui/TooltipTrigger";
import { useMessage } from "../../ui/message";
import styles from "./HarnessPage.module.scss";

function runtimeTooltip(runtime: ClientRuntimePresence): string {
  const parts: string[] = [];
  if (runtime.installed) {
    if (runtime.version) parts.push(runtime.version);
    if (runtime.path) parts.push(runtime.path);
  } else {
    parts.push(t("未检测到"));
  }
  if (runtime.note === "desktop_shared_config") {
    parts.push(t("与 Codex CLI 共用 config.toml，修改后需完全重启 Codex App"));
  } else if (runtime.note === "claude_desktop_isolation_hint") {
    parts.push(t("部分内置会话可能隔离环境变量，如未生效请使用 CLI"));
  }
  return parts.join(" · ");
}

export function HarnessStatusCard({
  configPath,
  baseUrl,
  baseUrlHint,
  configState,
  conflictDetail,
  runtimes,
}: {
  configPath: string;
  baseUrl: string;
  baseUrlHint?: string;
  configState: HarnessConfigState;
  conflictDetail?: string | null;
  runtimes: readonly ClientRuntimePresence[];
}) {
  const message = useMessage();

  const copy = async (text: string, notice: string) => {
    try {
      await copyTextToClipboard(text);
      message(notice);
    } catch (cause) {
      message(cause instanceof Error ? cause.message : String(cause));
    }
  };

  return (
    <>
      {(configState === "conflict" || configState === "port_mismatch") && (
        <div className={styles.noticeStrip}>
          <span>
            {configState === "port_mismatch"
              ? t("本地服务端口已变化，请重新保存或切换接管以同步配置。")
              : conflictDetail || t("检测到配置文件已被外部修改，重新保存可覆盖同步。")}
          </span>
        </div>
      )}

      <TitledCard title={t("接入信息")}>
        <div className={styles.cardBody}>
          <div className={styles.row}>
            <div className={styles.rowLabel}>
              <strong>{t("本机客户端")}</strong>
            </div>
            <div className={styles.runtimePills}>
              {runtimes.map((runtime) => (
                <TooltipTrigger key={`${runtime.kind}:${runtime.label}`} label={runtimeTooltip(runtime)}>
                  <span className={styles.runtimePill} data-installed={runtime.installed || undefined}>
                    <span className={styles.runtimeDot} aria-hidden="true" />
                    <span>{runtime.label}</span>
                  </span>
                </TooltipTrigger>
              ))}
            </div>
          </div>

          <div className={styles.row}>
            <div className={styles.rowLabel}>
              <strong>{t("配置文件")}</strong>
              <small>{t("无损编辑，关闭接管自动还原")}</small>
            </div>
            <div className={styles.rowValue}>
              <code title={configPath}>{configPath}</code>
              <button
                type="button"
                className={styles.textButton}
                onClick={() => void copy(configPath, t("配置文件路径已复制"))}
              >
                {t("复制")}
              </button>
            </div>
          </div>

          <div className={styles.row}>
            <div className={styles.rowLabel}>
              <strong>{t("本机网关")}</strong>
              {baseUrlHint && <small>{baseUrlHint}</small>}
            </div>
            <div className={styles.rowValue}>
              <code title={baseUrl}>{baseUrl}</code>
              <button
                type="button"
                className={styles.textButton}
                onClick={() => void copy(baseUrl, t("接入地址已复制"))}
              >
                {t("复制")}
              </button>
            </div>
          </div>
        </div>
      </TitledCard>
    </>
  );
}
