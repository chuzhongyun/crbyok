import { useEffect, useState } from "react";
import type { HarnessClient, TabMode } from "../../api/generated";
import { useCursorHarness, useSetCursorMoltenRelay } from "../../api/harness";
import { PUBLIC_TAB_SERVICE_URL, useSetTabSettings, useTabSettings } from "../../api/settings";
import { useStorageQuota, useUpdateStorageQuota } from "../../api/storage";
import { FormField, TextInput } from "../../ui/FormControls";
import { SIDEBAR_HARNESS_CLIENTS, useHarnessClientList } from "../../shared/harnessClients";
import { Modal } from "../../ui/Modal";
import { SegmentedGroup } from "../../ui/SegmentedGroup";
import { useMessage } from "../../ui/message";
import styles from "./InitialSettings.module.scss";

const GIB = 1024 * 1024 * 1024;

function formatGiB(bytes: number): string {
  return String(Math.max(1, Math.round((bytes / GIB) * 10) / 10));
}

export function InitialSettings({
  visibleClients = SIDEBAR_HARNESS_CLIENTS,
  onClose,
  onConfirmed,
}: {
  visibleClients?: readonly HarnessClient[];
  onClose: () => void;
  onConfirmed: (client: HarnessClient) => void;
}) {
  const message = useMessage();
  const clients = useHarnessClientList();
  const [selected, setClient] = useState<HarnessClient>();
  const client = selected && visibleClients.includes(selected) ? selected : visibleClients[0];
  const quotaQuery = useStorageQuota();
  const harnessQuery = useCursorHarness();
  const tabQuery = useTabSettings();
  const updateQuota = useUpdateStorageQuota();
  const setTabSettings = useSetTabSettings();
  const setMoltenRelay = useSetCursorMoltenRelay();
  const [quotaGiB, setQuotaGiB] = useState("");
  const [tabMode, setTabMode] = useState<TabMode>("direct");
  const [tabAddress, setTabAddress] = useState("");
  const [tabInitialized, setTabInitialized] = useState(false);
  const [moltenRelayEnabled, setMoltenRelayEnabled] = useState(false);

  const quota = quotaQuery.data;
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

  if (!quota) return null;

  const busy = updateQuota.isPending || setTabSettings.isPending || setMoltenRelay.isPending;
  const moltenRelayState = harnessQuery.data?.molten_relay_state;
  const showMoltenRelayOption =
    moltenRelayState !== undefined &&
    moltenRelayState !== "not_installed" &&
    moltenRelayState !== "native_supported";
  const moltenRelayHint = moltenRelayEnabled
    ? t(
        "在 Beta Agents Window 连接 SSH / WSL 时也能使用本地模型（远端无需设置）；会临时修改本机 Cursor 文件，后续可在「实验性功能」随时关闭恢复。",
      )
    : t("普通窗口的 Remote-SSH 已默认可用。保持关闭不会改动本机 Cursor 文件，推荐大多数用户选择。");
  const tabHint =
    tabMode === "direct"
      ? t("默认推荐直接连接当前账号对应的官方 TAB 服务，稳定可靠，不经第三方中转。")
      : tabMode === "public"
        ? t("TAB 请求将发送到 {address}，可随时切回直连。", { address: PUBLIC_TAB_SERVICE_URL })
        : t("填写自行部署的 TAB 服务地址，原接口路径会自动追加到该地址后。");

  const confirm = async () => {
    const trimmedAddress = tabAddress.trim();
    if (client === "cursor" && tabMode === "custom" && !trimmedAddress) {
      message(t("请填写自定义 TAB 服务地址"));
      return;
    }
    const parsed = Number(quotaGiB);
    const bytes =
      Number.isFinite(parsed) && parsed >= 0.1 ? Math.round(parsed * GIB) : quota.suggested_limit_bytes;
    try {
      if (client === "cursor")
        await setTabSettings.mutateAsync({
          mode: tabMode,
          address: tabMode === "custom" ? trimmedAddress : "",
        });
      if (client === "cursor" && showMoltenRelayOption) {
        await setMoltenRelay.mutateAsync(moltenRelayEnabled);
      }
      await updateQuota.mutateAsync(bytes);
      message(t("已保存初始配置"));
      if (client) onConfirmed(client);
    } catch (cause) {
      message(cause instanceof Error ? cause.message : String(cause));
    }
  };

  return (
    <Modal
      open
      title={t("高级设置")}
      busy={busy}
      submitDisabled={client === "cursor" && (!tabInitialized || !harnessQuery.data)}
      submitLabel={t("保存配置")}
      closeLabel={t("稍后再说")}
      onClose={onClose}
      onSubmit={() => void confirm()}
    >
      <div className={styles.body}>
        {client && (
          <div className={styles.tabField}>
            {visibleClients.length > 1 ? (
              <>
                <strong>{t("先配置哪个客户端？")}</strong>
                <SegmentedGroup ariaLabel={t("客户端")}>
                  {visibleClients.map((id) => (
                    <button
                      key={id}
                      type="button"
                      aria-pressed={client === id}
                      disabled={busy}
                      onClick={() => setClient(id)}
                    >
                      {clients.find((item) => item.id === id)?.label}
                    </button>
                  ))}
                </SegmentedGroup>
              </>
            ) : (
              <strong>{clients.find((item) => item.id === client)?.label}</strong>
            )}
            <small>{t("下一步添加供应商并启用模型，确认后再开启接管。")}</small>
          </div>
        )}
        <div className={styles.notice}>
          <strong>{t("全新 2.0 独立数据目录")}</strong>
          <small>
            {t(
              "2.0 使用平台标准应用数据目录。旧版 1.x 的 ~/.cursor-byok-v3 目录不会被读取、导入或修改，回退 1.x 仍可原样使用。",
            )}
          </small>
        </div>

        <div className={styles.notice}>
          <strong>{t("系统凭据库与本地接管")}</strong>
          <small>
            {t(
              "API 密钥、代理密码与外部 API 密钥均存于系统凭据库（Keychain / Credential Manager / Secret Service），不再以明文写入 SQLite。",
            )}
          </small>
          {client === "cursor" && harnessQuery.data && (
            <small>
              {harnessQuery.data?.ca === "ready"
                ? t("本地 CA 已就绪。请在「模型」中添加模型，再到 Cursor 页面开启接管。")
                : t("本地 CA 状态：尚未就绪，可在 Cursor 页面按引导完成初始化。")}
            </small>
          )}
        </div>

        {client === "cursor" && (tabQuery.isError || harnessQuery.isError) && (
          <button
            type="button"
            disabled={busy}
            onClick={() => {
              if (tabQuery.isError) void tabQuery.refetch();
              if (harnessQuery.isError) void harnessQuery.refetch();
            }}
          >
            {t("重试")}
          </button>
        )}
        {client === "cursor" && tabInitialized && (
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
                  placeholder={PUBLIC_TAB_SERVICE_URL}
                  aria-label={t("TAB 服务地址")}
                  disabled={busy}
                  onChange={(event) => setTabAddress(event.target.value)}
                />
              )}
            </div>
          </FormField>
        )}

        {client === "cursor" && showMoltenRelayOption && (
          <FormField label={t("Beta Agents Window 远端会话")} hint={moltenRelayHint}>
            <div className={styles.tabField}>
              <SegmentedGroup ariaLabel={t("Beta Agents Window 远端会话")}>
                <button
                  type="button"
                  aria-pressed={!moltenRelayEnabled}
                  disabled={busy}
                  onClick={() => setMoltenRelayEnabled(false)}
                >
                  {t("关闭（推荐）")}
                </button>
                <button
                  type="button"
                  aria-pressed={moltenRelayEnabled}
                  disabled={busy}
                  onClick={() => setMoltenRelayEnabled(true)}
                >
                  {t("开启（SSH / WSL）")}
                </button>
              </SegmentedGroup>
            </div>
          </FormField>
        )}

        <FormField
          label={t("磁盘配额建议（GiB）")}
          hint={t("已根据当前磁盘容量与可用空间保守估算为 {gib} GiB，可按需调整。", {
            gib: formatGiB(quota.suggested_limit_bytes),
          })}
        >
          <div className={styles.quotaField}>
            <TextInput
              type="number"
              disabled={busy}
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
            <li>{t("临时暂存 1 小时 · 网页缓存 24 小时 · 调用详细负载与诊断负载 7 天")}</li>
            <li>{t("运行日志 14 天 · 追踪摘要 30 天 · 调用摘要 365 天")}</li>
            <li>
              {t(
                "过期对话自动清理默认关闭，可在「设置 → 存储」按需开启；已置顶对话、模型配置与凭据永不自动删除。",
              )}
            </li>
          </ul>
        </div>
      </div>
    </Modal>
  );
}
