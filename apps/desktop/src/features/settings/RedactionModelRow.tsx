import {
  useDeleteRedactionLocalModel,
  useDownloadRedactionLocalModel,
  useRedactionLocalModelStatus,
} from "../../api/settings";
import { Button } from "../../ui/Button";
import { formatBytes, ProgressBar } from "../../ui/ProgressBar";
import { Select } from "../../ui/Select";
import { SettingRow } from "../../ui/SettingRow";
import { Switch } from "../../ui/Switch";
import { useMessage } from "../../ui/message";
import styles from "./RedactionSettingsCard.module.scss";

const THRESHOLD_OPTIONS = [
  { value: "0.5", label: "0.50" },
  { value: "0.6", label: "0.60" },
  { value: "0.7", label: "0.70" },
  { value: "0.8", label: "0.80" },
  { value: "0.9", label: "0.90" },
  { value: "0.95", label: "0.95" },
];

export function RedactionModelRow({
  enabled,
  minScore,
  disabled,
  onToggle,
  onMinScoreChange,
}: {
  enabled: boolean;
  minScore: number;
  disabled: boolean;
  onToggle: (next: boolean) => void;
  onMinScoreChange: (score: number) => void;
}) {
  const message = useMessage();
  const statusQuery = useRedactionLocalModelStatus(true);
  const download = useDownloadRedactionLocalModel();
  const remove = useDeleteRedactionLocalModel();

  const status = statusQuery.data;
  const isDownloading = status?.state === "downloading" || download.isPending;
  const isReady = status?.state === "ready";
  const pct =
    status && status.total_bytes > 0
      ? Math.min(100, Math.round((status.downloaded_bytes / status.total_bytes) * 100))
      : 0;

  const handleToggle = async (next: boolean) => {
    onToggle(next);
    if (next && !isReady && !isDownloading) {
      try {
        await download.mutateAsync();
        message(t("已开始下载 AstrLink Guard（39 MB），完成后自动生效"));
      } catch (cause) {
        message(cause instanceof Error ? cause.message : String(cause), { duration: 5000 });
      }
    }
  };

  const handleDownload = async () => {
    try {
      await download.mutateAsync();
      message(t("已开始下载 AstrLink Guard（39 MB）"));
    } catch (cause) {
      message(cause instanceof Error ? cause.message : String(cause), { duration: 5000 });
    }
  };

  const handleDelete = async () => {
    try {
      await remove.mutateAsync();
      onToggle(false);
      message(t("已卸载并清理 AstrLink Guard 本地模型缓存"));
    } catch (cause) {
      message(cause instanceof Error ? cause.message : String(cause), { duration: 5000 });
    }
  };

  const description = isDownloading
    ? t("正在下载 AstrLink Guard（{downloaded} / {total}，{pct}%）…", {
        downloaded: formatBytes(status?.downloaded_bytes ?? 0),
        total: formatBytes(status?.total_bytes ?? 38_958_270),
        pct,
      })
    : isReady
      ? status?.loaded
        ? t("AstrLink Guard（39 MB，中英文语义识别，已就绪并加载，闲置 5 分钟自动释放内存）")
        : t("AstrLink Guard（39 MB，中英文语义识别，已下载就绪，请求时按需加载，超时自动降级为纯规则）")
      : t("AstrLink Guard（39 MB，Apache-2.0）：识别无前缀的中文/英文人名、住址与裸密码；开启后按 SHA-256 校验按需下载。");

  return (
    <>
      <SettingRow
        title={<strong>{t("用本地模型查找（AstrLink Guard）")}</strong>}
        description={description}
        control={
          <div className={styles.inlineControls}>
            {!isReady && !isDownloading && (
              <Button size="small" disabled={disabled} onClick={() => void handleDownload()}>
                {t("下载模型")}
              </Button>
            )}
            {isReady && (
              <Button
                size="small"
                disabled={disabled || remove.isPending}
                onClick={() => void handleDelete()}
              >
                {t("清理模型")}
              </Button>
            )}
            <Switch
              checked={enabled}
              disabled={disabled}
              label={t("用本地模型查找（AstrLink Guard）")}
              onChange={(next) => void handleToggle(next)}
            />
          </div>
        }
      />
      {isDownloading && (
        <div className={styles.progressWrap}>
          <ProgressBar
            value={pct}
            label={t("下载 AstrLink Guard")}
          />
        </div>
      )}
      {status?.state === "error" && status.error && (
        <div className={styles.progressWrap}>
          <span className={styles.error}>{t("模型下载失败：{error}", { error: status.error })}</span>
        </div>
      )}
      {enabled && (
        <SettingRow
          title={<strong>{t("本地模型置信度阈值")}</strong>}
          description={t("阈值越高越保守（误杀更少）；推荐 0.80。")}
          control={
            <div className={styles.thresholdControl}>
              <Select
                value={String(minScore)}
                ariaLabel={t("本地模型置信度阈值")}
                disabled={disabled}
                options={THRESHOLD_OPTIONS}
                onChange={(v) => onMinScoreChange(Number(v) || 0.8)}
              />
            </div>
          }
        />
      )}
    </>
  );
}
