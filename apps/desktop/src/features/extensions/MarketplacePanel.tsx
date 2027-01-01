import { SegmentedGroup } from "../../ui/SegmentedGroup";
import { useMemo, useState } from "react";
import type {
  PluginDescriptor,
  PluginInstallPhase,
  PluginInstallProgress,
  PluginRegistrySettings,
  PluginUpdateCheckInterval,
  RemotePluginCatalog,
  RemotePluginItem,
} from "../../api/generated";
import { usePluginRegistrySettings, useUpdatePluginRegistrySettings } from "../../api/plugins";
import { useI18n } from "../../i18n/store";
import { ActionMenu, type ActionMenuItem } from "../../ui/ActionMenu";
import { Button } from "../../ui/Button";
import { Card } from "../../ui/Card";
import { ConfirmDialog } from "../../ui/ConfirmDialog";
import controls from "../../ui/Controls.module.scss";
import { FormField, TextInput } from "../../ui/FormControls";
import formStyles from "../../ui/FormControls.module.scss";
import { Modal } from "../../ui/Modal";
import { formatBytes, ProgressBar } from "../../ui/ProgressBar";
import { Select } from "../../ui/Select";
import { Switch } from "../../ui/Switch";
import { TruncatedButton } from "../../ui/TruncatedButton";
import { useMessage } from "../../ui/message";
import styles from "./ExtensionsPage.module.scss";

const DEFAULT_COMMUNITY_REGISTRY = "https://raw.githubusercontent.com/magpie-community/plugins/main/registry.json";

type SourceFilter = "all" | "builtin" | "custom" | "community" | "github";
const PAGE_SIZE = 36;

function repository(item: RemotePluginItem) {
  if (item.source !== "community") return undefined;
  return /^(?:https:\/\/github\.com\/|github:)([\w.-]+\/[\w.-]+)$/.exec(item.registryUrl)?.[1];
}

function marketSource(item: RemotePluginItem) {
  return repository(item) ? "github" : item.source;
}

function marketLabel(item: RemotePluginItem) {
  return repository(item) ? "GitHub" : pluginSourceLabel(item.source);
}

type StatusFilter = "all" | "update_available" | "up_to_date" | "not_installed";

const STATUS_RANK: Record<RemotePluginItem["status"], number> = {
  update_available: 0,
  up_to_date: 1,
  not_installed: 2,
};

export type ActivePluginTask = {
  taskId: string;
  pluginId: string | null;
  name: string;
  mode: "install" | "update" | "uninstall";
};

export function pluginSourceLabel(source: PluginDescriptor["source"]): string {
  return source === "community" ? t("社区 OpenCode") : source === "custom" ? t("自有源") : t("随包附带");
}

export function PluginMarketplacePanel({
  catalog,
  installedPlugins,
  loading,
  activeTasksByPluginId,
  progressByTaskId,
  directTasks,
  onInstallItem,
  onDirectInstall,
  onOpenPlugin,
  onOpenSettings,
}: {
  catalog: RemotePluginCatalog | undefined;
  installedPlugins: PluginDescriptor[];
  loading: boolean;
  activeTasksByPluginId: ReadonlyMap<string, ActivePluginTask>;
  progressByTaskId: ReadonlyMap<string, PluginInstallProgress>;
  directTasks: ActivePluginTask[];
  onInstallItem: (item: RemotePluginItem) => Promise<boolean>;
  onDirectInstall: (spec: string) => Promise<boolean>;
  onOpenPlugin: (pluginId: string) => void;
  onOpenSettings: () => void;
}) {
  const { locale } = useI18n();
  const [sourceFilter, setSourceFilter] = useState<SourceFilter>("all");
  const [statusFilter, setStatusFilter] = useState<StatusFilter>("all");
  const [limit, setLimit] = useState(PAGE_SIZE);
  const [keyword, setKeyword] = useState("");
  const [directSpec, setDirectSpec] = useState("");
  const [confirmCommunity, setConfirmCommunity] = useState<RemotePluginItem | null>(null);
  const [detailItem, setDetailItem] = useState<RemotePluginItem | null>(null);

  const items = catalog?.items ?? [];
  const errors = catalog?.errors ?? [];

  const installedById = useMemo(
    () => new Map(installedPlugins.map((plugin) => [plugin.id, plugin])),
    [installedPlugins],
  );

  const updatableItems = useMemo(() => items.filter((item) => item.status === "update_available"), [items]);

  const filtered = useMemo(() => {
    const query = keyword.trim().toLowerCase();
    return items
      .filter((item) => {
        if (sourceFilter !== "all" && marketSource(item) !== sourceFilter) return false;
        if (statusFilter !== "all" && item.status !== statusFilter) return false;
        if (!query) return true;
        return (
          item.name.toLowerCase().includes(query) ||
          (repository(item) ?? "").toLowerCase().includes(query) ||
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
  const communityCount = items.filter((item) => marketSource(item) === "community").length;
  const githubCount = items.filter((item) => marketSource(item) === "github").length;

  const handleInstallAction = (item: RemotePluginItem) => {
    if (activeTasksByPluginId.has(item.id)) return;
    if (item.source === "community" && item.status === "not_installed") {
      setConfirmCommunity(item);
      return;
    }
    void onInstallItem(item);
  };

  const handleDirectInstall = () => {
    const trimmed = directSpec.trim();
    if (!trimmed) return;
    setDirectSpec("");
    void onDirectInstall(trimmed);
  };

  const summaryOf = (item: RemotePluginItem): string => {
    const isZh = locale.toLowerCase().startsWith("zh");
    return (isZh ? item.summaryZh || item.summaryEn : item.summaryEn || item.summaryZh) ?? "";
  };

  const detailInstalled = detailItem ? (installedById.get(detailItem.id) ?? null) : null;

  return (
    <div className={styles.marketplace}>
      <div className={styles.marketplaceToolbar}>
        <SegmentedGroup ariaLabel={t("筛选插件来源")} className={styles.sourceChoices}>
          {(
            [
              { value: "all", label: t("全部来源 ({count})", { count: items.length }) },
              { value: "builtin", label: t("随包附带 ({count})", { count: builtinCount }) },
              { value: "custom", label: t("自有源 ({count})", { count: customCount }) },
              { value: "community", label: t("社区插件 ({count})", { count: communityCount }) },
              { value: "github", label: t("GitHub 插件 ({count})", { count: githubCount }) },
            ] as const
          ).map(({ value, label }) => (
            <button
              type="button"
              key={value}
              aria-pressed={sourceFilter === value}
              onClick={() => { setSourceFilter(value); setLimit(PAGE_SIZE); }}
            >
              {label}
            </button>
          ))}
        </SegmentedGroup>
        <div className={styles.communityUrlRow}>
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
            onChange={(value) => { setStatusFilter(value as StatusFilter); setLimit(PAGE_SIZE); }}
          />
          <div className={styles.searchBox}>
            <TextInput
              className={styles.searchInput}
              value={keyword}
              placeholder={t("搜索插件、供应商、仓库或包名…")}
              onChange={(event) => { setKeyword(event.target.value); setLimit(PAGE_SIZE); }}
            />
            {keyword && (
              <button
                type="button"
                className={`${controls.iconButton} ${styles.clearSearch}`}
                aria-label={t("清空搜索")}
                onClick={() => { setKeyword(""); setLimit(PAGE_SIZE); }}
              >
                ×
              </button>
            )}
          </div>
        </div>
      </div>

      <details className={styles.installSource}>
        <summary>{t("从 npm、GitHub 或本机安装")}</summary>
        <div className={styles.communityUrlRow}>
          <TextInput
            value={directSpec}
            placeholder={t("npm 包名、GitHub 仓库 (github:owner/repo) 或本机文件夹")}
            onChange={(event) => setDirectSpec(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === "Enter" && directSpec.trim()) handleDirectInstall();
            }}
          />
          <Button variant="primary" size="small" disabled={!directSpec.trim()} onClick={handleDirectInstall}>
            {t("安装")}
          </Button>
        </div>
        {directTasks.map((task) => (
          <div key={task.taskId} style={{ display: "grid", gap: 4 }}>
            <span style={{ fontSize: "inherit" }}>{task.name}</span>
            <InstallProgressInline progress={progressByTaskId.get(task.taskId) ?? null} />
          </div>
        ))}
      </details>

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
          {filtered.slice(0, limit).map((item) => {
            const activeTask = activeTasksByPluginId.get(item.id) ?? null;
            const itemBusy = activeTask !== null;
            const uninstalling = activeTask?.mode === "uninstall";
            const installing = activeTask !== null && !uninstalling;
            const itemProgress = activeTask ? (progressByTaskId.get(activeTask.taskId) ?? null) : null;
            const installed = installedById.get(item.id) ?? null;
            const loadFailed = Boolean(installed?.loadError);
            const summary = summaryOf(item);
            const sourceLabel = marketLabel(item);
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
                      label: uninstalling ? t("卸载中…") : installing ? t("安装中…") : t("重新安装"),
                      disabled: itemBusy,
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
                    <span className={styles.pluginName} title={item.name}>
                      {item.name}
                    </span>
                    <span className={styles.pluginId}>
                      {item.providers.length > 0 ? item.providers.join(" · ") : (item.packageName ?? item.id)}
                    </span>
                  </div>
                  <span
                    className={badgeClass}
                    style={
                      loadFailed
                        ? { color: "var(--vscode-errorForeground)", borderColor: "var(--vscode-errorForeground)" }
                        : undefined
                    }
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
                ) : (
                  summary && (
                    <p
                      className={styles.marketSummary}
                      style={{ cursor: "pointer" }}
                      onClick={() => setDetailItem(item)}
                    >
                      {summary}
                    </p>
                  )
                )}

                {installing ? (
                  <InstallProgressInline progress={itemProgress} />
                ) : (
                  <div className={styles.pluginMeta}>
                    {(item.installedVersion || item.version) && (
                      <span className={styles.metaVersion}>
                        {item.installedVersion
                          ? t("已装 v{version}", { version: item.installedVersion })
                          : `v${item.version}`}
                      </span>
                    )}
                    <span className={styles.pluginAuthor}>{repository(item) ?? item.packageName ?? item.author ?? sourceLabel}</span>
                  </div>
                )}

                <div className={styles.cardActions}>
                  {item.status === "not_installed" ? (
                    <TruncatedButton
                      size="small"
                      variant="primary"
                      disabled={itemBusy}
                      label={uninstalling ? t("卸载中…") : installing ? t("安装中…") : t("安装")}
                      onClick={() => handleInstallAction(item)}
                    />
                  ) : item.status === "update_available" ? (
                    <>
                      <TruncatedButton
                        size="small"
                        variant="primary"
                        disabled={itemBusy}
                        label={
                          uninstalling
                            ? t("卸载中…")
                            : installing
                              ? t("更新中…")
                              : item.version
                                ? t("更新到 v{version}", { version: item.version })
                                : t("更新")
                        }
                        onClick={() => handleInstallAction(item)}
                      />
                      {installed && (
                        <TruncatedButton
                          size="small"
                          disabled={uninstalling}
                          label={t("配置供应商")}
                          onClick={() => onOpenPlugin(installed.id)}
                        />
                      )}
                    </>
                  ) : installed && !loadFailed ? (
                    <TruncatedButton
                      size="small"
                      variant="primary"
                      disabled={uninstalling}
                      label={uninstalling ? t("卸载中…") : t("配置供应商")}
                      onClick={() => onOpenPlugin(installed.id)}
                    />
                  ) : (
                    <TruncatedButton
                      size="small"
                      disabled={itemBusy}
                      label={uninstalling ? t("卸载中…") : installing ? t("安装中…") : t("重新安装")}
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

      {filtered.length > limit && (
        <Button size="small" onClick={() => setLimit((current) => current + PAGE_SIZE)}>
          {t("加载更多（已显示 {shown} / {total}）", { shown: limit, total: filtered.length })}
        </Button>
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
                <span className={styles.pluginId}>{detailItem.packageName ?? detailItem.id}</span>
              </div>
              <span className={styles.stateBadge}>{marketLabel(detailItem)}</span>
            </div>

            {summaryOf(detailItem) && (
              <p className={styles.confirmCopy} style={{ margin: 0 }}>
                {summaryOf(detailItem)}
              </p>
            )}

            <div className={styles.registryWarning}>
              {repository(detailItem) && <span>{t("GitHub 仓库 {repo}", { repo: repository(detailItem) ?? "" })}</span>}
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
                {detailItem.source === "community"
                  ? t("权限说明：社区 OpenCode 插件运行时具备网络、环境变量、本地凭证与本机 CLI 访问权限。")
                  : t("权限说明：自有原生插件运行在严格 Deno 沙箱内，仅允许声明的域名通信。")}
              </span>
            </div>

            {(() => {
              const detailTask = activeTasksByPluginId.get(detailItem.id) ?? null;
              const detailBusy = detailTask !== null;
              const detailUninstalling = detailTask?.mode === "uninstall";
              const detailInstalling = detailTask !== null && !detailUninstalling;
              const detailProgress = detailTask ? (progressByTaskId.get(detailTask.taskId) ?? null) : null;
              return (
                <>
                  {detailInstalling && <InstallProgressInline progress={detailProgress} />}

                  <div className={styles.cardActions}>
                    {detailItem.status === "not_installed" ? (
                      <Button
                        variant="primary"
                        disabled={detailBusy}
                        onClick={() => handleInstallAction(detailItem)}
                      >
                        {detailUninstalling ? t("卸载中…") : detailInstalling ? t("安装中…") : t("安装")}
                      </Button>
                    ) : detailItem.status === "update_available" ? (
                      <Button
                        variant="primary"
                        disabled={detailBusy}
                        onClick={() => handleInstallAction(detailItem)}
                      >
                        {detailUninstalling ? t("卸载中…") : detailInstalling ? t("更新中…") : t("更新")}
                      </Button>
                    ) : detailInstalled ? (
                      <Button
                        variant="primary"
                        disabled={detailUninstalling}
                        onClick={() => {
                          setDetailItem(null);
                          onOpenPlugin(detailInstalled.id);
                        }}
                      >
                        {detailUninstalling ? t("卸载中…") : t("配置供应商")}
                      </Button>
                    ) : (
                      <Button disabled={detailBusy} onClick={() => handleInstallAction(detailItem)}>
                        {detailUninstalling ? t("卸载中…") : detailInstalling ? t("安装中…") : t("重新安装")}
                      </Button>
                    )}
                  </div>
                </>
              );
            })()}
          </div>
        )}
      </Modal>

      <ConfirmDialog
        open={confirmCommunity !== null}
        title={t("安装社区 OpenCode 插件？")}
        confirmLabel={t("信任并安装")}
        busy={confirmCommunity ? activeTasksByPluginId.has(confirmCommunity.id) : false}
        onCancel={() => setConfirmCommunity(null)}
        onConfirm={() => {
          const target = confirmCommunity;
          setConfirmCommunity(null);
          if (target) void onInstallItem(target);
        }}
      >
        <div className={styles.confirmCopy}>
          <p>
            {t("即将安装社区插件「{name}」（{pkg}）。", {
              name: confirmCommunity?.name ?? "",
              pkg: confirmCommunity?.packageName ?? "",
            })}
          </p>
          {confirmCommunity && repository(confirmCommunity) && (
            <p>{t("该供应商插件来自 GitHub 仓库 {repo}，未经审核。请确认你信任该作者。", { repo: repository(confirmCommunity) ?? "" })}</p>
          )}
          <p>{t("权限说明：社区 OpenCode 插件运行时具备网络、环境变量、本地凭证与本机 CLI 访问权限。")}</p>
        </div>
      </ConfirmDialog>
    </div>
  );
}

export function InstallProgressInline({ progress }: { progress: PluginInstallProgress | null }) {
  const downloaded = progress?.downloadedBytes ?? 0;
  const total = progress?.totalBytes ?? null;
  const percent = installPercent(progress);
  const label = installPhaseLabel(progress?.phase ?? null, downloaded, total);
  return (
    <div className={styles.progressContent} aria-live="polite">
      <ProgressBar value={percent} label={label} />
      <span>{label}</span>
    </div>
  );
}

function installPercent(progress: PluginInstallProgress | null): number {
  const downloaded = progress?.downloadedBytes ?? 0;
  const total = progress?.totalBytes ?? null;
  switch (progress?.phase) {
    case "queued":
      return 6;
    case "resolving":
      return 14;
    case "downloading":
      return total && total > 0 ? 18 + Math.round(Math.min(1, downloaded / total) * 60) : 48;
    case "verifying":
      return 82;
    case "extracting":
      return 88;
    case "validating":
      return 94;
    case "reloading":
      return 97;
    case "completed":
      return 100;
    default:
      return 8;
  }
}

function installPhaseLabel(phase: PluginInstallPhase | null, downloaded: number, total: number | null): string {
  switch (phase) {
    case "queued":
      return t("排队中…");
    case "resolving":
      return t("正在解析插件包信息…");
    case "downloading":
      if (total && total > 0) {
        const pct = Math.min(100, Math.round((downloaded / total) * 100));
        return `${t("正在下载 {downloaded} / {total}", {
          downloaded: formatBytes(downloaded),
          total: formatBytes(total),
        })} (${pct}%)`;
      }
      return downloaded > 0
        ? t("正在下载 {downloaded}", { downloaded: formatBytes(downloaded) })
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

function RemotePluginIcon({ name, iconUrl }: { name: string; iconUrl?: string | null }) {
  const [failed, setFailed] = useState(false);
  if (iconUrl && !failed) {
    return (
      <div className={styles.iconFrame}>
        <img src={iconUrl} alt="" onError={() => setFailed(true)} />
      </div>
    );
  }
  const initial = (name.trim()[0] ?? "P").toUpperCase();
  return <div className={styles.iconFrame}>{initial}</div>;
}

export function PluginRegistrySettingsModal({ open, onClose }: { open: boolean; onClose: () => void }) {
  const message = useMessage();
  const { data: settings } = usePluginRegistrySettings();
  const updateSettings = useUpdatePluginRegistrySettings();
  const [customText, setCustomText] = useState<string | null>(null);
  const [communityEnabled, setCommunityEnabled] = useState<boolean | null>(null);
  const [communityUrl, setCommunityUrl] = useState<string | null>(null);
  const [updateCheckInterval, setUpdateCheckInterval] = useState<PluginUpdateCheckInterval | null>(null);

  const effectiveCustomText = customText ?? (settings?.customRegistryUrls ?? []).join("\n");
  const effectiveCommunityEnabled = communityEnabled ?? settings?.communityEnabled ?? true;
  const effectiveCommunityUrl = communityUrl ?? settings?.communityRegistryUrl ?? DEFAULT_COMMUNITY_REGISTRY;
  const effectiveUpdateCheckInterval: PluginUpdateCheckInterval =
    updateCheckInterval ?? settings?.updateCheckInterval ?? "6h";

  const resetDraft = () => {
    setCustomText(null);
    setCommunityEnabled(null);
    setCommunityUrl(null);
    setUpdateCheckInterval(null);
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
      updateCheckInterval: effectiveUpdateCheckInterval,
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
          hint={t(
            "支持 Cloudflare Worker + KV 或 GitHub Raw 返回的 JSON 列表（schemaVersion: 1），用于分发你自定义的 CR BYOK 插件与更新。",
          )}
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
            <span>{t("同时发现 GitHub 上带有 magpie-plugin 主题的仓库。仅展示并允许安装供应商插件。")}</span>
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

        <FormField
          label={t("检查更新频率")}
          hint={t("控制后台自动检查插件更新的频率；选择「仅手动」后仅在点击检查更新或浏览插件市场时拉取插件源。")}
        >
          <Select
            ariaLabel={t("检查更新频率")}
            value={effectiveUpdateCheckInterval}
            options={[
              { value: "manual", label: t("仅手动") },
              { value: "1h", label: t("每 1 小时") },
              { value: "6h", label: t("每 6 小时") },
              { value: "12h", label: t("每 12 小时") },
              { value: "24h", label: t("每天") },
              { value: "168h", label: t("每周") },
            ]}
            onChange={(value) => setUpdateCheckInterval(value as PluginUpdateCheckInterval)}
          />
        </FormField>
      </div>
    </Modal>
  );
}
