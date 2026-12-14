import { useEffect, useState } from "react";
import type { TabMode } from "../api/generated";
import { useCursorHarness } from "../api/harness";
import { useSetTabSettings, useTabSettings } from "../api/settings";
import { useStorageQuota, useUpdateStorageQuota } from "../api/storage";
import { FormField, TextInput } from "../ui/FormControls";
import { Modal } from "../ui/Modal";
import { SegmentedGroup } from "../ui/SegmentedGroup";
import { useMessage } from "../ui/message";
import styles from "./OnboardingModal.module.scss";

const GIB = 1024 * 1024 * 1024;
const SESSION_DISMISS_KEY = "crbyok:onboarding-dismissed";

function formatGiB(bytes: number): string {
  return String(Math.max(1, Math.round((bytes / GIB) * 10) / 10));
}

/**
 * First-launch onboarding dialog.
 *
 * Shown once on a fresh standard-mode installation until the user confirms
 * (or customizes) the conservative disk-based storage quota and TAB mode. Explains:
 * - suggested quota and automatic cleanup policy;
 * - TAB completion service selection (public / direct / custom);
 * - OS credential vault storage;
 * - local CA / Cursor takeover readiness;
 * - that legacy 1.x (`~/.cursor-byok-v3`) data is untouched and not imported.
 */
export function OnboardingModal({ onOpenChange }: { onOpenChange?: (open: boolean) => void } = {}) {
  const message = useMessage();
  const quotaQuery = useStorageQuota();
  const harnessQuery = useCursorHarness();
  const tabQuery = useTabSettings();
  const updateQuota = useUpdateStorageQuota();
  const setTabSettings = useSetTabSettings();
  const [dismissed, setDismissed] = useState(() => sessionStorage.getItem(SESSION_DISMISS_KEY) === "1");
  const [quotaGiB, setQuotaGiB] = useState("");
  const [tabMode, setTabMode] = useState<TabMode>("direct");
  const [tabAddress, setTabAddress] = useState("");
  const [tabInitialized, setTabInitialized] = useState(false);

  const quota = quotaQuery.data;
  const needsConfirmation = Boolean(
    !dismissed
    && quota
    && quota.enabled
    && quota.configured_limit_bytes === null,
  );

  useEffect(() => {
    onOpenChange?.(needsConfirmation);
    return () => onOpenChange?.(false);
  }, [needsConfirmation, onOpenChange]);

  useEffect(() => {
    if (quota && !quotaGiB) {
      setQuotaGiB(formatGiB(quota.suggested_limit_bytes));
    }
  }, [quota, quotaGiB]);

  useEffect(() => {
    if (tabQuery.data && !tabInitialized) {
      setTabMode(tabQuery.data.mode);
      setTabAddress(tabQuery.data.address);
      setTabInitialized(true);
    }
  }, [tabQuery.data, tabInitialized]);

  if (!needsConfirmation || !quota) return null;

  const busy = updateQuota.isPending || setTabSettings.isPending;
  const tabHint = tabMode === "direct"
    ? t("默认推荐直接连接当前账号对应的官方 TAB 服务，稳定可靠，不经第三方中转。")
    : tabMode === "public"
      ? t("使用内置多节点公益 TAB 服务，自动切换可用节点；若不可用可随时切回直连。")
      : t("填写自行部署的 TAB 服务地址，原接口路径会自动追加到该地址后。");

  const confirm = async () => {
    const trimmedAddress = tabAddress.trim();
    if (tabMode === "custom" && !trimmedAddress) {
      message(t("请填写自定义 TAB 服务地址"));
      return;
    }
    const parsed = Number(quotaGiB);
    const bytes = Number.isFinite(parsed) && parsed >= 0.1
      ? Math.round(parsed * GIB)
      : quota.suggested_limit_bytes;
    try {
      await setTabSettings.mutateAsync({
        mode: tabMode,
        address: tabMode === "custom" ? trimmedAddress : "",
      });
      await updateQuota.mutateAsync(bytes);
      message(t("已保存初始配置"));
    } catch (cause) {
      message(cause instanceof Error ? cause.message : String(cause));
    }
  };

  const dismiss = () => {
    sessionStorage.setItem(SESSION_DISMISS_KEY, "1");
    setDismissed(true);
  };

  return (
    <Modal
      open
      title={t("欢迎使用 CR BYOK 2.0")}
      busy={busy}
      submitLabel={t("确认并开始使用")}
      closeLabel={t("稍后再说")}
      onClose={dismiss}
      onSubmit={() => void confirm()}
    >
      <div className={styles.body}>
        <div className={styles.notice}>
          <strong>{t("全新 2.0 独立数据目录")}</strong>
          <small>
            {t("2.0 使用平台标准应用数据目录。旧版 1.x 的 ~/.cursor-byok-v3 目录不会被读取、导入或修改，回退 1.x 仍可原样使用。")}
          </small>
        </div>

        <div className={styles.notice}>
          <strong>{t("系统凭据库与本地接管")}</strong>
          <small>
            {t("API 密钥、代理密码与外部 API 密钥均存于系统凭据库（Keychain / Credential Manager / Secret Service），不再以明文写入 SQLite。")}
          </small>
          <small>
            {harnessQuery.data?.ca === "ready"
              ? t("本地 CA 状态：已就绪，可直接在「供应商与模型」添加模型，并在 Cursor 页面开启接管。")
              : t("本地 CA 状态：尚未就绪，可在 Cursor 页面按引导完成初始化。")}
          </small>
        </div>

        <FormField label={t("TAB 补全服务")} hint={tabHint}>
          <div className={styles.tabField}>
            <SegmentedGroup ariaLabel={t("TAB 选择")}>
              <button
                type="button"
                aria-pressed={tabMode === "direct"}
                disabled={busy}
                onClick={() => setTabMode("direct")}
              >
                {t("官方直连（推荐）")}
              </button>
              <button
                type="button"
                aria-pressed={tabMode === "public"}
                disabled={busy}
                onClick={() => setTabMode("public")}
              >
                {t("使用公益服务")}
              </button>
              <button
                type="button"
                aria-pressed={tabMode === "custom"}
                disabled={busy}
                onClick={() => setTabMode("custom")}
              >
                {t("自定义")}
              </button>
            </SegmentedGroup>
            {tabMode === "custom" && (
              <TextInput
                value={tabAddress}
                placeholder="https://cr-tab.cznova.com"
                aria-label={t("TAB 服务地址")}
                disabled={busy}
                onChange={(event) => setTabAddress(event.target.value)}
              />
            )}
          </div>
        </FormField>

        <FormField
          label={t("磁盘配额建议（GiB）")}
          hint={t("已根据当前磁盘容量与可用空间保守估算为 {gib} GiB，可按需调整。", { gib: formatGiB(quota.suggested_limit_bytes) })}
        >
          <div className={styles.quotaField}>
            <TextInput
              type="number"
              min={0.1}
              max={1024}
              step={0.5}
              value={quotaGiB}
              aria-label={t("确认磁盘配额（GiB）")}
              onChange={(event) => setQuotaGiB(event.target.value)}
            />
          </div>
        </FormField>

        <div className={styles.notice}>
          <strong>{t("默认自动清理策略")}</strong>
          <ul className={styles.policyList}>
            <li>{t("临时暂存 1 小时 · 网页缓存 24 小时 · 协议缓存与诊断负载 7 天")}</li>
            <li>{t("追踪摘要 30 天 · 未置顶闲置对话 90 天 · 调用摘要 365 天")}</li>
            <li>{t("已置顶对话、模型配置、凭据与本地 CA 永不自动删除，全部清理都会写入审计日志。")}</li>
          </ul>
        </div>
      </div>
    </Modal>
  );
}
