import { useMemo, useState } from "react";
import type {
  InstallRemotePluginRequest,
  PluginDescriptor,
  PluginInstallPhase,
  PluginInstallProgress,
  PluginRegistrySettings,
  RemotePluginCatalog,
  RemotePluginItem,
} from "../../api/generated";
import {
  useInstallRemotePlugin,
  usePluginInstallProgress,
  usePluginRegistrySettings,
  useUpdatePluginRegistrySettings,
} from "../../api/plugins";
import { useI18n } from "../../i18n/store";
import { ActionMenu, type ActionMenuItem } from "../../ui/ActionMenu";
import { Button } from "../../ui/Button";
import { Card } from "../../ui/Card";
import { ConfirmDialog } from "../../ui/ConfirmDialog";
import controls from "../../ui/Controls.module.scss";
import { FormField, TextInput } from "../../ui/FormControls";
import formStyles from "../../ui/FormControls.module.scss";
import { Modal } from "../../ui/Modal";
import { SegmentedGroup } from "../../ui/SegmentedGroup";
import { Select } from "../../ui/Select";
import { Switch } from "../../ui/Switch";
import { TruncatedButton } from "../../ui/TruncatedButton";
import { useMessage } from "../../ui/message";
import styles from "./PluginManagementPage.module.scss";

const DEFAULT_COMMUNITY_REGISTRY =
  "https://raw.githubusercontent.com/magpie-community/plugins/main/registry.json";

type SourceFilter = "all" | "builtin" | "custom" | "community";
type StatusFilter = "all" | "update_available" | "up_to_date" | "not_installed";

const STATUS_RANK: Record<RemotePluginItem["status"], number> = {
  update_available: 0,
  up_to_date: 1,
  not_installed: 2,
};

export function PluginMarketplacePanel({
  catalog,
  installedPlugins,
  loading,
  onOpenPlugin,
  onOpenSettings,
}: {
  catalog: RemotePluginCatalog | undefined;
  installedPlugins: PluginDescriptor[];
  loading: boolean;
  onOpenPlugin: (pluginId: string, mode: "add" | "settings") => void;
  onOpenSettings: () => void;
}) {
  const { locale } = useI18n();
  const message = useMessage();
  const installPlugin = useInstallRemotePlugin();
  const [sourceFilter, setSourceFilter] = useState<SourceFilter>("all");
  const [statusFilter, setStatusFilter] = useState<StatusFilter>("all");
  const [keyword, setKeyword] = useState("");
  const [directSpec, setDirectSpec] = useState("");
  const [busyId, setBusyId] = useState<string | null>(null);
  const [batchUpdating, setBatchUpdating] = useState(false);
  const [confirmCommunity, setConfirmCommunity] = useState<RemotePluginItem | null>(null);
  const [detailItem, setDetailItem] = useState<RemotePluginItem | null>(null);
  const { data: installProgress = null } = usePluginInstallProgress({
    enabled: busyId !== null,
  });

  const items = catalog?.items ?? [];
  const errors = catalog?.errors ?? [];

  const installedById = useMemo(
    () => new Map(installedPlugins.map((plugin) => [plugin.id, plugin])),
    [installedPlugins],
  );

  const updatableItems = useMemo(
    () => items.filter((item) => item.status === "update_available"),
    [items],
  );

  const filtered = useMemo(() => {
    const query = keyword.trim().toLowerCase();
    return items
      .filter((item) => {
        if (sourceFilter !== "all" && item.source !== sourceFilter) return false;
        if (statusFilter !== "all" && item.status !== statusFilter) return false;
        if (!query) return true;
        return (
          item.name.toLowerCase().includes(query) ||
          item.id.toLowerCase().includes(query) ||
          (item.packageName ?? "").toLowerCase().includes(query) ||
          (item.summaryZh ?? "").toLowerCase().includes(query) ||
          (item.summaryEn ?? "").toLowerCase().includes(query) ||
          item.providers.some((provider) => provider.toLowerCase().includes(query))
        );
      })
      .sort((a, b) => STATUS_RANK[a.status] - STATUS_RANK[b.status]);
  }, [items, keyword, sourceFilter, statusFilter]);

  const builtinCount = items.filter((item) => item.source === "builtin").length;
  const customCount = items.filter((item) => item.source === "custom").length;
  const communityCount = items.filter((item) => item.source === "community").length;

  const runInstall = async (item: RemotePluginItem): Promise<boolean> => {
    setBusyId(item.id);
    try {
      const payload: InstallRemotePluginRequest = {
        source: item.source,
        id: item.id,
        name: item.name,
        packageName: item.packageName ?? undefined,
        downloadUrl: item.downloadUrl ?? undefined,
        sha256: item.sha256 ?? undefined,
        iconUrl: item.iconUrl ?? undefined,
        registryUrl: item.registryUrl,
      };
      const result = await installPlugin.mutateAsync(payload);
      message(
        t("已安装 {name} v{version}", {
          name: result.name,
          version: result.version,
        }),
      );
      return true;
    } catch (cause) {
      message(cause instanceof Error ? cause.message : String(cause), { duration: 5000 });
      return false;
    } finally {
      setBusyId(null);
    }
  };

  const handleInstallAction = (item: RemotePluginItem) => {
    if (busyId !== null) return;
    if (item.source === "community" && item.status === "not_installed") {
      setConfirmCommunity(item);
      return;
    }
    void runInstall(item);
  };

  const handleUpdateAll = async () => {
    if (busyId !== null || batchUpdating || updatableItems.length === 0) return;
    setBatchUpdating(true);
    let updated = 0;
    try {
      for (const item of updatableItems) {
        if (await runInstall(item)) updated += 1;
      }
      if (updated > 0) {
        message(t("已完成批量更新：{count} 个插件", { count: updated }));
      }
    } finally {
      setBatchUpdating(false);
    }
  };

  const handleDirectInstall = async () => {
    const trimmed = directSpec.trim();
    if (!trimmed || busyId !== null) return;
    setBusyId("__direct__");
    try {
      const isDirectPathOrUrl =
        /^https?:\/\//i.test(trimmed) ||
        /^github:/i.test(trimmed) ||
        /^gh:/i.test(trimmed) ||
        /^file:\/\//i.test(trimmed) ||
        /^(~\/|\/|\.\.?\/|[a-zA-Z]:[\\/])/.test(trimmed);
      const payload: InstallRemotePluginRequest = isDirectPathOrUrl
        ? { source: "custom", downloadUrl: trimmed }
        : { source: "community", packageName: trimmed };
      const result = await installPlugin.mutateAsync(payload);
      message(t("已安装 {name} v{version}", { name: result.name, version: result.version }));
      setDirectSpec("");
    } catch (cause) {
      message(cause instanceof Error ? cause.message : String(cause), { duration: 5000 });
    } finally {
      setBusyId(null);
    }
  };

  const summaryOf = (item: RemotePluginItem): string => {
    const isZh = locale.toLowerCase().startsWith("zh");
    return (isZh ? item.summaryZh || item.summaryEn : item.summaryEn || item.summaryZh) ?? "";
  };

  const detailInstalled = detailItem ? installedById.get(detailItem.id) ?? null : null;
  const detailConfigured =
    detailInstalled?.providers.some((provider) => provider.configured) ?? false;

  return (
    <div className={styles.marketplace}>
      <div className={styles.marketplaceToolbar}>
        <SegmentedGroup ariaLabel={t("筛选插件来源")}>
          <button
            type="button"
            aria-pressed={sourceFilter === "all"}
            onClick={() => setSourceFilter("all")}
          >
            {t("全部 ({count})", { count: items.length })}
          </button>
          <button
            type="button"
            aria-pressed={sourceFilter === "builtin"}
            onClick={() => setSourceFilter("builtin")}
          >
            {t("随包附带 ({count})", { count: builtinCount })}
          </button>
          <button
            type="button"
            aria-pressed={sourceFilter === "custom"}
            onClick={() => setSourceFilter("custom")}
          >
            {t("自有源 ({count})", { count: customCount })}
          </button>
          <button
            type="button"
            aria-pressed={sourceFilter === "community"}
            onClick={() => setSourceFilter("community")}
          >
            {t("社区插件 ({count})", { count: communityCount })}
          </button>
        </SegmentedGroup>
        <div className={styles.communityUrlRow}>
          {updatableItems.length > 1 && (
            <Button
              size="small"
              variant="primary"
              disabled={busyId !== null || batchUpdating}
              onClick={() => void handleUpdateAll()}
            >
              {batchUpdating
                ? t("批量更新中…")
                : t("全部更新 ({count})", { count: updatableItems.length })}
            </Button>
          )}
          <Select
            variant="toolbar"
            ariaLabel={t("按安装状态筛选")}
            value={statusFilter}
            options={[
              { value: "all", label: t("全部状态") },
              { value: "update_available", label: t("可更新 ({count})", { count: updatableItems.length }) },
              { value: "up_to_date", label: t("已安装") },
              { value: "not_installed", label: t("未安装") },
            ]}
            onChange={(value) => setStatusFilter(value as StatusFilter)}
          />
          <div className={styles.searchBox}>
            <TextInput
              className={styles.searchInput}
              value={keyword}
              placeholder={t("搜索插件名称、提供商或包名…")}
              onChange={(event) => setKeyword(event.target.value)}
            />
            {keyword && (
              <button
                type="button"
                className={`${controls.iconButton} ${styles.clearSearch}`}
                aria-label={t("清空搜索")}
                onClick={() => setKeyword("")}
              >
                ×
              </button>
            )}
          </div>
        </div>
      </div>

      <div
        className={styles.registryWarning}
        style={{ borderStyle: "dashed", padding: "10px 12px", gap: 8 }}
      >
        <div className={styles.communityUrlRow}>
          <span style={{ whiteSpace: "nowrap", flexShrink: 0 }}>{t("已有想装的？")}</span>
          <TextInput
            value={directSpec}
            disabled={busyId !== null}
            placeholder={t("npm 包名、GitHub 仓库 (github:owner/repo) 或本机文件夹")}
            onChange={(event) => setDirectSpec(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === "Enter" && directSpec.trim()) void handleDirectInstall();
            }}
          />
          <Button
            variant="primary"
            size="small"
            disabled={busyId !== null || !directSpec.trim()}
            onClick={() => void handleDirectInstall()}
          >
            {busyId === "__direct__" ? t("安装中…") : t("安装")}
          </Button>
        </div>
        {busyId === "__direct__" && <InstallProgressInline progress={installProgress} />}
      </div>

      {errors.length > 0 && (
        <div className={styles.registryWarning}>
          <strong>{t("部分插件源拉取失败")}</strong>
          <span>{errors.join(" · ")}</span>
        </div>
      )}

      {loading && items.length === 0 ? (
        <div className={styles.empty}>
          <strong>{t("正在加载插件列表…")}</strong>
          <span>{t("正在从自有插件源与社区源获取可用插件。")}</span>
        </div>
      ) : filtered.length === 0 ? (
        <div className={styles.empty}>
          <strong>{t("没有找到匹配的插件")}</strong>
          <span>
            {sourceFilter === "custom" && customCount === 0
              ? t("尚未配置自有插件源地址，可点击「配置插件源」添加你的 Cloudflare Worker 或 GitHub 列表地址。")
              : t("尝试更换关键词、切换插件来源或刷新列表。")}
          </span>
          {sourceFilter === "custom" && customCount === 0 && (
            <Button variant="primary" size="small" onClick={onOpenSettings}>
              {t("配置插件源")}
            </Button>
          )}
        </div>
      ) : (
        <div className={styles.pluginGrid}>
          {filtered.map((item) => {
            const installing = busyId === item.id;
            const installed = installedById.get(item.id) ?? null;
            const loadFailed = Boolean(installed?.loadError);
            const configured = !loadFailed && (installed?.providers.some((provider) => provider.configured) ?? false);
            const summary = summaryOf(item);
            const sourceLabel = item.source === "builtin"
              ? t("随包附带")
              : item.source === "community"
                ? t("社区")
                : t("自有源");
            const badgeText = loadFailed
              ? t("加载失败")
              : item.status === "update_available"
                ? t("可更新")
                : item.status === "up_to_date"
                  ? t("已安装")
                  : sourceLabel;
            const badgeClass = loadFailed
              ? styles.stateBadge
              : item.status === "up_to_date"
                ? `${styles.stateBadge} ${styles.stateReady}`
                : item.source === "community"
                  ? `${styles.stateBadge} ${styles.sourceCommunity}`
                  : styles.stateBadge;

            const moreItems: ActionMenuItem[] = [
              {
                id: "details",
                label: t("查看详情"),
                onSelect: () => setDetailItem(item),
              },
              ...(item.status === "up_to_date"
                ? [
                    {
                      id: "reinstall",
                      label: installing ? t("安装中…") : t("重新安装"),
                      disabled: busyId !== null,
                      onSelect: () => handleInstallAction(item),
                    },
                  ]
                : []),
              ...(item.installedVersion
                ? [{ id: "version", type: "text" as const, label: `${sourceLabel} · v${item.installedVersion}` }]
                : []),
            ];

            return (
              <Card key={`${item.source}:${item.id}`} className={styles.pluginCard}>
                <div
                  className={styles.pluginCardTop}
                  style={{ cursor: "pointer" }}
                  onClick={() => setDetailItem(item)}
                >
                  <RemotePluginIcon name={item.name} iconUrl={item.iconUrl} />
                  <div className={styles.pluginIdentity}>
                    <span className={styles.pluginName}>{item.name}</span>
                    <span className={styles.pluginId}>
                      {item.providers.length > 0 ? item.providers.join(" · ") : (item.packageName ?? item.id)}
                    </span>
                  </div>
                  <span
                    className={badgeClass}
                    style={loadFailed ? { color: "var(--vscode-errorForeground)", borderColor: "var(--vscode-errorForeground)" } : undefined}
                  >
                    {badgeText}
                  </span>
                </div>

                {loadFailed ? (
                  <p
                    className={styles.marketSummary}
                    style={{ color: "var(--vscode-errorForeground)" }}
                    title={installed?.loadError ?? undefined}
                  >
                    {installed?.loadError}
                  </p>
                ) : summary && (
                  <p
                    className={styles.marketSummary}
                    style={{ cursor: "pointer" }}
                    onClick={() => setDetailItem(item)}
                  >
                    {summary}
                  </p>
                )}

                {installing ? (
                  <InstallProgressInline progress={installProgress} />
                ) : (
                  <div className={styles.pluginMeta}>
                    {(item.installedVersion || item.version) && (
                      <span className={styles.metaVersion}>
                        {item.installedVersion
                          ? t("已装 v{version}", { version: item.installedVersion })
                          : `v${item.version}`}
                      </span>
                    )}
                    <span className={styles.pluginAuthor}>{item.packageName ?? item.author ?? sourceLabel}</span>
                  </div>
                )}

                <div className={styles.cardActions}>
                  {item.status === "not_installed" ? (
                    <TruncatedButton
                      size="small"
                      variant="primary"
                      disabled={busyId !== null}
                      label={installing ? t("安装中…") : t("安装")}
                      onClick={() => handleInstallAction(item)}
                    />
                  ) : item.status === "update_available" ? (
                    <>
                      <TruncatedButton
                        size="small"
                        variant="primary"
                        disabled={busyId !== null}
                        label={installing
                          ? t("更新中…")
                          : item.version
                            ? t("更新到 v{version}", { version: item.version })
                            : t("更新")}
                        onClick={() => handleInstallAction(item)}
                      />
                      {installed && (
                        <TruncatedButton
                          size="small"
                          label={configured ? t("账号管理") : t("添加账号")}
                          onClick={() => onOpenPlugin(installed.id, configured ? "settings" : "add")}
                        />
                      )}
                    </>
                  ) : installed && !loadFailed ? (
                    <>
                      <TruncatedButton
                        size="small"
                        variant="primary"
                        label={configured ? t("账号管理") : t("添加账号")}
                        onClick={() => onOpenPlugin(installed.id, configured ? "settings" : "add")}
                      />
                      {configured && (
                        <TruncatedButton
                          size="small"
                          label={t("添加账号")}
                          onClick={() => onOpenPlugin(installed.id, "add")}
                        />
                      )}
                    </>
                  ) : (
                    <TruncatedButton
                      size="small"
                      disabled={busyId !== null}
                      label={installing ? t("安装中…") : t("重新安装")}
                      onClick={() => handleInstallAction(item)}
                    />
                  )}
                  {moreItems.length > 0 && (
                    <span className={styles.moreAction}>
                      <ActionMenu label={t("更多")} items={moreItems} />
                    </span>
                  )}
                </div>
              </Card>
            );
          })}
        </div>
      )}

      <Modal
        open={detailItem !== null}
        title={detailItem?.name ?? ""}
        closeLabel={t("关闭")}
        onClose={() => setDetailItem(null)}
      >
        {detailItem && (
          <div className={styles.registryForm}>
            <div className={styles.pluginCardTop}>
              <RemotePluginIcon name={detailItem.name} iconUrl={detailItem.iconUrl} />
              <div className={styles.pluginIdentity}>
                <span className={styles.pluginName}>{detailItem.name}</span>
                <span className={styles.pluginId}>
                  {detailItem.packageName ?? detailItem.id}
                </span>
              </div>
              <span className={styles.stateBadge}>
                {detailItem.source === "builtin"
                  ? t("随包附带")
                  : detailItem.source === "community"
                    ? t("社区 OpenCode")
                    : t("自有源")}
              </span>
            </div>

            {summaryOf(detailItem) && (
              <p className={styles.confirmCopy} style={{ margin: 0 }}>
                {summaryOf(detailItem)}
              </p>
            )}

            <div className={styles.registryWarning}>
              {detailItem.providers.length > 0 && (
                <span>
                  {t("支持提供商：{providers}", {
                    providers: detailItem.providers.join(" · "),
                  })}
                </span>
              )}
              {(detailItem.installedVersion || detailItem.version) && (
                <span>
                  {detailItem.installedVersion
                    ? t("当前已安装：v{installed}{latest}", {
                        installed: detailItem.installedVersion,
                        latest: detailItem.version ? ` / v${detailItem.version}` : "",
                      })
                    : t("可用版本：v{version}", { version: detailItem.version ?? "" })}
                </span>
              )}
              <span>
                {detailItem.source === "builtin"
                  ? t("权限说明：随包附带的原生插件离线打包在应用内，运行在严格 Deno 沙箱中，可按需安装或随时卸载。")
                  : detailItem.source === "community"
                    ? t("权限说明：社区 OpenCode 插件运行时具备网络、环境变量、本地凭证与本机 CLI 访问权限。")
                    : t("权限说明：自有原生插件运行在严格 Deno 沙箱内，仅允许声明的域名通信。")}
              </span>
            </div>

            {busyId === detailItem.id && <InstallProgressInline progress={installProgress} />}

            <div className={styles.cardActions}>
              {detailItem.status === "not_installed" ? (
                <Button
                  variant="primary"
                  disabled={busyId !== null}
                  onClick={() => handleInstallAction(detailItem)}
                >
                  {busyId === detailItem.id ? t("安装中…") : t("安装插件")}
                </Button>
              ) : detailItem.status === "update_available" ? (
                <Button
                  variant="primary"
                  disabled={busyId !== null}
                  onClick={() => handleInstallAction(detailItem)}
                >
                  {busyId === detailItem.id ? t("更新中…") : t("更新插件")}
                </Button>
              ) : detailInstalled ? (
                <Button
                  variant="primary"
                  onClick={() => {
                    setDetailItem(null);
                    onOpenPlugin(detailInstalled.id, detailConfigured ? "settings" : "add");
                  }}
                >
                  {detailConfigured ? t("账号管理") : t("添加账号")}
                </Button>
              ) : (
                <Button
                  disabled={busyId !== null}
                  onClick={() => handleInstallAction(detailItem)}
                >
                  {t("重新安装")}
                </Button>
              )}
            </div>
          </div>
        )}
      </Modal>

      <ConfirmDialog
        open={confirmCommunity !== null}
        title={t("安装社区 OpenCode 插件？")}
        confirmLabel={t("信任并安装")}
        busy={busyId !== null}
        onCancel={() => setConfirmCommunity(null)}
        onConfirm={() => {
          const target = confirmCommunity;
          setConfirmCommunity(null);
          if (target) void runInstall(target);
        }}
      >
        <div className={styles.confirmCopy}>
          <p>
            {t("即将安装社区插件「{name}」（{pkg}）。", {
              name: confirmCommunity?.name ?? "",
              pkg: confirmCommunity?.packageName ?? "",
            })}
          </p>
          <p>
            {t(
              "社区 OpenCode 插件来自第三方生态，运行时将获得网络访问、环境变量读取、本地凭证读取及调用本机 CLI 的扩展权限（不同于严格沙箱化的内置原生插件）。请仅安装你信任的插件。",
            )}
          </p>
        </div>
      </ConfirmDialog>
    </div>
  );
}

export function InstallProgressInline({
  progress,
}: {
  progress: PluginInstallProgress | null;
}) {
  const downloaded = progress?.downloadedBytes ?? 0;
  const total = progress?.totalBytes ?? null;
  const percent =
    progress?.phase === "downloading" && total && total > 0
      ? Math.min(100, Math.round((downloaded / total) * 100))
      : null;
  const label = installPhaseLabel(progress?.phase ?? null, downloaded, total);
  return (
    <div className={styles.progressContent} aria-live="polite">
      <div
        className={styles.progressBar}
        role="progressbar"
        aria-label={label}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={percent ?? undefined}
      >
        <div className={styles.progressFill} style={{ width: `${percent ?? 100}%` }} />
      </div>
      <span>{label}</span>
    </div>
  );
}

function installPhaseLabel(
  phase: PluginInstallPhase | null,
  downloaded: number,
  total: number | null,
): string {
  switch (phase) {
    case "resolving":
      return t("正在解析插件包信息…");
    case "downloading":
      if (total && total > 0) {
        return t("正在下载 {downloaded} / {total}", {
          downloaded: formatProgressBytes(downloaded),
          total: formatProgressBytes(total),
        });
      }
      return downloaded > 0
        ? t("正在下载 {downloaded}", { downloaded: formatProgressBytes(downloaded) })
        : t("正在下载插件包…");
    case "verifying":
      return t("正在校验完整性…");
    case "extracting":
      return t("正在解压并安装文件…");
    case "validating":
      return t("正在验证插件清单…");
    case "reloading":
      return t("正在热重载插件…");
    case "completed":
      return t("安装完成");
    case "failed":
      return t("安装失败");
    default:
      return t("正在准备安装…");
  }
}

function formatProgressBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  const units = ["KB", "MB", "GB"];
  let value = bytes / 1024;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return `${value < 10 ? value.toFixed(1) : value.toFixed(0)} ${units[unit]}`;
}

function RemotePluginIcon({ name, iconUrl }: { name: string; iconUrl?: string | null }) {
  const [failed, setFailed] = useState(false);
  if (iconUrl && !failed) {
    return (
      <div className={styles.iconFrame}>
        <img
          src={iconUrl}
          alt=""
          onError={() => setFailed(true)}
        />
      </div>
    );
  }
  const initial = (name.trim()[0] ?? "P").toUpperCase();
  return <div className={styles.iconFrame}>{initial}</div>;
}

export function PluginRegistrySettingsModal({
  open,
  onClose,
}: {
  open: boolean;
  onClose: () => void;
}) {
  const message = useMessage();
  const { data: settings } = usePluginRegistrySettings();
  const updateSettings = useUpdatePluginRegistrySettings();
  const [customText, setCustomText] = useState<string | null>(null);
  const [communityEnabled, setCommunityEnabled] = useState<boolean | null>(null);
  const [communityUrl, setCommunityUrl] = useState<string | null>(null);

  const effectiveCustomText =
    customText ?? (settings?.customRegistryUrls ?? []).join("\n");
  const effectiveCommunityEnabled =
    communityEnabled ?? settings?.communityEnabled ?? true;
  const effectiveCommunityUrl =
    communityUrl ?? settings?.communityRegistryUrl ?? DEFAULT_COMMUNITY_REGISTRY;

  const resetDraft = () => {
    setCustomText(null);
    setCommunityEnabled(null);
    setCommunityUrl(null);
  };

  const handleClose = () => {
    resetDraft();
    onClose();
  };

  const handleSubmit = async () => {
    const customRegistryUrls = effectiveCustomText
      .split(/\r?\n/)
      .map((line) => line.trim())
      .filter(Boolean);
    const payload: PluginRegistrySettings = {
      customRegistryUrls,
      communityEnabled: effectiveCommunityEnabled,
      communityRegistryUrl: effectiveCommunityUrl.trim() || DEFAULT_COMMUNITY_REGISTRY,
    };
    try {
      await updateSettings.mutateAsync(payload);
      message(t("插件源配置已保存"));
      resetDraft();
      onClose();
    } catch (cause) {
      message(cause instanceof Error ? cause.message : String(cause), { duration: 5000 });
    }
  };

  return (
    <Modal
      open={open}
      wide
      title={t("配置插件源")}
      busy={updateSettings.isPending}
      submitLabel={t("保存")}
      onClose={handleClose}
      onSubmit={() => void handleSubmit()}
    >
      <div className={styles.registryForm}>
        <FormField
          label={t("自有插件源列表（每行一个 URL）")}
          hint={t("支持 Cloudflare Worker + KV 或 GitHub Raw 返回的 JSON 列表（schemaVersion: 1），用于分发你自定义的 CR BYOK 插件与更新。")}
        >
          <textarea
            className={`${formStyles.input} ${styles.urlTextarea}`}
            rows={4}
            value={effectiveCustomText}
            placeholder={"https://plugins.example.com/api/v1/plugins"}
            onChange={(event) => setCustomText(event.target.value)}
          />
        </FormField>

        <div className={styles.switchRow}>
          <div className={styles.switchCopy}>
            <strong>{t("启用社区 OpenCode 插件源")}</strong>
            <span>{t("启用后可在插件市场一键安装与更新开源社区提供商插件。")}</span>
          </div>
          <Switch
            checked={effectiveCommunityEnabled}
            label={t("启用社区 OpenCode 插件源")}
            onChange={(checked) => setCommunityEnabled(checked)}
          />
        </div>

        <FormField
          label={t("社区插件源地址")}
          hint={t("兼容 Magpie / OpenCode 社区 registry.json 格式，留空则自动恢复默认源。")}
        >
          <div className={styles.communityUrlRow}>
            <TextInput
              value={effectiveCommunityUrl}
              disabled={!effectiveCommunityEnabled}
              onChange={(event) => setCommunityUrl(event.target.value)}
            />
            <Button
              disabled={!effectiveCommunityEnabled}
              onClick={() => setCommunityUrl(DEFAULT_COMMUNITY_REGISTRY)}
            >
              {t("恢复默认")}
            </Button>
          </div>
        </FormField>
      </div>
    </Modal>
  );
}
