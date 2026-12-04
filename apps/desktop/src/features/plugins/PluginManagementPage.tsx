import { useEffect, useMemo, useRef, useState } from "react";
import type {
  InstallRemotePluginRequest,
  PluginDescriptor,
  PluginImportFile,
  PluginInstallProgress,
  PluginRuntimePhase,
  PluginRuntimeStatus,
  RemotePluginItem,
} from "../../api/generated";
import {
  exportPluginResources,
  importPluginResources,
  pluginText,
  remotePluginInstallRequest,
  useCancelPluginRuntime,
  useInitializePluginRuntime,
  useInstallRemotePlugin,
  usePluginInstallProgress,
  usePluginRegistryCatalog,
  usePluginRuntime,
  usePlugins,
  useRefreshPlugins,
  useUninstallPlugin,
} from "../../api/plugins";
import { useI18n } from "../../i18n/store";
import { PageActions } from "../../shell/PageActions";
import { PageContent } from "../../shell/layout/PageContent";
import { ActionMenu, type ActionMenuItem } from "../../ui/ActionMenu";
import { Button } from "../../ui/Button";
import { Card } from "../../ui/Card";
import { ConfirmDialog } from "../../ui/ConfirmDialog";
import controls from "../../ui/Controls.module.scss";
import { Icon } from "../../ui/Icon";
import { refreshIcon } from "../../ui/icons";
import { Modal } from "../../ui/Modal";
import { formatBytes, ProgressBar } from "../../ui/ProgressBar";
import { SegmentedGroup } from "../../ui/SegmentedGroup";
import { TooltipTrigger } from "../../ui/TooltipTrigger";
import { useMessage } from "../../ui/message";
import { TruncatedButton } from "../../ui/TruncatedButton";
import {
  InstallProgressInline,
  PluginMarketplacePanel,
  PluginRegistrySettingsModal,
  pluginSourceLabel,
} from "./PluginMarketplacePanel";
import { PluginAddPanel, PluginSettingsPanel } from "./PluginResourcePanels";
import styles from "./PluginManagementPage.module.scss";

const registrySettingsIcon = {
  body: '<path fill="currentColor" d="M3 17v2h6v-2zM3 5v2h10V5zm10 16v-2h8v-2h-8v-2h-2v6zM7 9v2H3v2h4v2h2V9zm14 4v-2H11v2zm-6-4h2V7h4V5h-4V3h-2z"/>',
  width: 24,
  height: 24,
};

type PluginPageTab = "installed" | "marketplace";

type ActivePluginInstall = {
  id: string;
  name: string;
  mode: "install" | "update";
  batchIndex?: number;
  batchTotal?: number;
};

export function PluginManagementPage() {
  const message = useMessage();
  const { data: pluginRuntime = null } = usePluginRuntime();
  const { data: plugins = [] } = usePlugins();
  const [tab, setTab] = useState<PluginPageTab>("installed");
  const [registrySettingsOpen, setRegistrySettingsOpen] = useState(false);
  const [activeInstall, setActiveInstall] = useState<ActivePluginInstall | null>(null);
  const installSawActiveRef = useRef(false);
  const {
    data: remoteCatalog,
    isFetching: catalogFetching,
    refetch: refetchCatalog,
  } = usePluginRegistryCatalog({ enabled: pluginRuntime?.state === "ready" });
  const installRemote = useInstallRemotePlugin();
  const { data: rawInstallProgress = null } = usePluginInstallProgress({
    enabled: activeInstall !== null,
  });
  const initializeRuntime = useInitializePluginRuntime();
  const cancelRuntime = useCancelPluginRuntime();
  const [progressOpen, setProgressOpen] = useState(false);
  const [starting, setStarting] = useState(false);
  const [selected, setSelected] = useState<{ pluginId: string; mode: "add" | "settings" } | null>(null);
  const cancelRequested = useRef(false);
  const selectedPlugin = selected ? plugins.find((plugin) => plugin.id === selected.pluginId) ?? null : null;

  const activeProgress = useMemo(() => {
    if (!activeInstall || !rawInstallProgress) return null;
    if (activeInstall.id !== "__direct__" && rawInstallProgress.targetId !== activeInstall.id) {
      return null;
    }
    const terminal = rawInstallProgress.phase === "completed" || rawInstallProgress.phase === "failed";
    if (!terminal) {
      installSawActiveRef.current = true;
    } else if (!installSawActiveRef.current) {
      return null;
    }
    return rawInstallProgress;
  }, [activeInstall, rawInstallProgress]);

  const updatesById = useMemo(() => {
    const map = new Map<string, RemotePluginItem>();
    for (const item of remoteCatalog?.items ?? []) {
      if (item.status === "update_available") {
        map.set(item.id, item);
      }
    }
    return map;
  }, [remoteCatalog?.items]);

  useEffect(() => {
    if (pluginRuntime?.state === "initializing" && !cancelRequested.current) setProgressOpen(true);
  }, [pluginRuntime?.state]);

  const initialize = async () => {
    if (starting) return;
    cancelRequested.current = false;
    setStarting(true);
    setProgressOpen(true);
    try {
      const status = await initializeRuntime.mutateAsync();
      setStarting(false);
      if (cancelRequested.current && status.state === "initializing") cancelRuntime.mutate();
    } catch {
      setStarting(false);
      setProgressOpen(false);
    }
  };

  const closeProgress = () => {
    setProgressOpen(false);
    cancelRequested.current = true;
    if (pluginRuntime?.state === "initializing") cancelRuntime.mutate();
  };

  const checkPluginUpdates = async () => {
    const result = await refetchCatalog();
    if (result.error) {
      const error = result.error instanceof Error ? result.error.message : String(result.error);
      message(t("检查更新失败：{error}", { error }));
      return;
    }
    const count = (result.data?.items ?? []).filter((item) => item.status === "update_available").length;
    if (count > 0) {
      message(t("发现 {count} 个插件可更新", { count }));
    } else if (result.data?.errors?.length) {
      message(t("检查更新失败：{error}", { error: result.data.errors[0] }), { duration: 5000 });
    } else {
      message(t("当前已是最新版本"));
    }
  };

  const executeInstall = async (
    info: ActivePluginInstall,
    payload: InstallRemotePluginRequest,
    toastOnSuccess: boolean,
  ): Promise<boolean> => {
    installSawActiveRef.current = false;
    setActiveInstall(info);
    try {
      const result = await installRemote.mutateAsync(payload);
      if (toastOnSuccess) {
        message(
          info.mode === "update"
            ? t("已更新 {name} 至 v{version}", { name: result.name, version: result.version })
            : t("已安装 {name} v{version}", { name: result.name, version: result.version }),
        );
      }
      return true;
    } catch (cause) {
      message(cause instanceof Error ? cause.message : String(cause), { duration: 5000 });
      return false;
    } finally {
      if (!info.batchTotal) setActiveInstall(null);
    }
  };

  const handleInstallItem = async (item: RemotePluginItem): Promise<boolean> => {
    if (activeInstall !== null) return false;
    const mode = item.status === "update_available" ? "update" : "install";
    return executeInstall({ id: item.id, name: item.name, mode }, remotePluginInstallRequest(item), true);
  };

  const handleDirectInstall = async (spec: string): Promise<boolean> => {
    if (activeInstall !== null) return false;
    const isDirectPathOrUrl =
      /^https?:\/\//i.test(spec) ||
      /^github:/i.test(spec) ||
      /^gh:/i.test(spec) ||
      /^file:\/\//i.test(spec) ||
      /^(~\/|\/|\.\.?\/|[a-zA-Z]:[\\/])/.test(spec);
    const payload: InstallRemotePluginRequest = isDirectPathOrUrl
      ? { source: "custom", downloadUrl: spec }
      : { source: "community", packageName: spec };
    return executeInstall({ id: "__direct__", name: spec, mode: "install" }, payload, true);
  };

  const updateAllInstalled = async () => {
    const targets = Array.from(updatesById.values());
    if (targets.length === 0 || activeInstall !== null) return;
    let updated = 0;
    try {
      for (let i = 0; i < targets.length; i += 1) {
        const item = targets[i];
        const ok = await executeInstall(
          {
            id: item.id,
            name: item.name,
            mode: "update",
            batchIndex: i + 1,
            batchTotal: targets.length,
          },
          remotePluginInstallRequest(item),
          false,
        );
        if (ok) updated += 1;
      }
      if (updated > 0) message(t("已完成批量更新：{count} 个插件", { count: updated }));
    } finally {
      setActiveInstall(null);
    }
  };

  const busy = activeInstall !== null;
  const batchUpdating = Boolean(activeInstall?.batchTotal);
  const runtimeReady = pluginRuntime?.state === "ready";
  const activityBanner = runtimeReady
    ? activeInstall
      ? (
        <div className={styles.activityBanner}>
          <strong>
            {activeInstall.batchTotal
              ? `${t("批量更新中…")} (${activeInstall.batchIndex}/${activeInstall.batchTotal}) · ${activeInstall.name}`
              : `${activeInstall.mode === "update" ? t("更新中…") : t("安装中…")} · ${activeInstall.name}`}
          </strong>
          <InstallProgressInline progress={activeProgress} />
        </div>
      )
      : catalogFetching
        ? (
          <div className={styles.activityBanner} aria-live="polite">
            <ProgressBar label={t("检查中…")} />
            <span>{t("检查中…")}</span>
          </div>
        )
        : null
    : null;
  const content = !runtimeReady
    ? <RuntimeGate status={pluginRuntime} starting={starting} onInitialize={() => void initialize()} />
    : <>
      {activityBanner}
      {tab === "marketplace"
        ? (
          <PluginMarketplacePanel
            catalog={remoteCatalog}
            installedPlugins={plugins}
            loading={catalogFetching}
            busyId={activeInstall?.id ?? null}
            installProgress={activeProgress}
            onInstallItem={handleInstallItem}
            onDirectInstall={handleDirectInstall}
            onOpenPlugin={(pluginId, mode) => setSelected({ pluginId, mode })}
            onOpenSettings={() => setRegistrySettingsOpen(true)}
          />
        )
        : (
          <PluginCards
            plugins={plugins}
            updatesById={updatesById}
            busyId={activeInstall?.id ?? null}
            installProgress={activeProgress}
            onUpdateItem={handleInstallItem}
            onOpen={(pluginId, mode) => setSelected({ pluginId, mode })}
            onOpenMarketplace={() => setTab("marketplace")}
          />
        )}
    </>;
  const estimatedHeight = tab === "marketplace"
    ? Math.max(420, Math.ceil((remoteCatalog?.items.length ?? 6) / 3) * 200)
    : plugins.length > 0
      ? Math.max(320, Math.ceil(plugins.length / 3) * 180)
      : 320;

  return <>
    {runtimeReady && <>
      <PageActions position="left">
        <SegmentedGroup ariaLabel={t("切换插件视图")}>
          <button
            type="button"
            aria-pressed={tab === "installed"}
            onClick={() => setTab("installed")}
          >
            {t("已安装 ({count})", { count: plugins.length })}
          </button>
          <button
            type="button"
            aria-pressed={tab === "marketplace"}
            onClick={() => setTab("marketplace")}
          >
            {updatesById.size > 0
              ? t("插件市场 ({updates} 可更新)", { updates: updatesById.size })
              : t("插件市场")}
          </button>
        </SegmentedGroup>
      </PageActions>
      <PageActions>
        {updatesById.size > 0 && (
          <Button
            size="small"
            variant="primary"
            disabled={busy || catalogFetching}
            onClick={() => void updateAllInstalled()}
          >
            {batchUpdating ? t("批量更新中…") : t("全部更新 ({count})", { count: updatesById.size })}
          </Button>
        )}
        <Button
          size="small"
          disabled={catalogFetching || busy}
          onClick={() => void checkPluginUpdates()}
        >
          <Icon icon={refreshIcon} size="1em" className={catalogFetching ? controls.spin : undefined} />
          {catalogFetching ? t("检查中…") : t("检查更新")}
        </Button>
        <TooltipTrigger label={t("配置插件源")}>
          <button
            type="button"
            className={controls.iconButton}
            aria-label={t("配置插件源")}
            onClick={() => setRegistrySettingsOpen(true)}
          >
            <Icon icon={registrySettingsIcon} size="1.1em" />
          </button>
        </TooltipTrigger>
      </PageActions>
    </>}
    <PageContent
      title={t("插件配置")}
      sections={[{ key: tab === "marketplace" ? "plugin-marketplace" : "installed-plugins", estimatedHeight, content }]}
    />
    <RuntimeProgressModal
      open={progressOpen}
      status={pluginRuntime}
      starting={starting}
      onClose={closeProgress}
    />
    <PluginRegistrySettingsModal
      open={registrySettingsOpen}
      onClose={() => setRegistrySettingsOpen(false)}
    />
    <Modal
      fullHeight
      open={selectedPlugin !== null}
      title={selected?.mode === "settings"
        ? t("{name} 账号管理", { name: selectedPlugin?.name ?? "" })
        : t("添加 {name} 账号", { name: selectedPlugin?.name ?? "" })}
      onClose={() => setSelected(null)}
      onSubmit={() => setSelected(null)}
      submitLabel={t("确定")}
    >
      {selected?.mode === "add" && selectedPlugin && <PluginAddPanel plugin={selectedPlugin} onConfigured={() => setSelected(null)} />}
      {selected?.mode === "settings" && selectedPlugin && <PluginSettingsPanel plugin={selectedPlugin} />}
    </Modal>
  </>;
}

function RuntimeGate({ status, starting, onInitialize }: { status: PluginRuntimeStatus | null; starting: boolean; onInitialize: () => void }) {
  const checking = status === null;
  const initializing = starting || status?.state === "initializing";
  const failed = status?.state === "failed";
  const unsupported = status?.state === "unsupported";
  const title = checking
    ? t("正在检查插件运行时")
    : failed
      ? t("插件运行时初始化失败")
      : unsupported
        ? t("当前系统不支持插件运行时")
        : t("需要先初始化插件运行时");
  const description = failed
    ? t("请重试初始化")
    : unsupported
      ? status.error ?? t("当前操作系统或 CPU 架构暂不受支持")
      : t("初始化将下载并安装插件运行时。");

  return <div className={styles.gate}>
    <strong>{title}</strong>
    <span>{description}</span>
    {!unsupported && <Button variant="primary" disabled={checking || initializing} onClick={onInitialize}>
      {checking ? t("检查中…") : initializing ? t("初始化中…") : failed ? t("重新初始化插件") : t("初始化插件")}
    </Button>}
  </div>;
}

function PluginCards({ plugins, updatesById, busyId, installProgress, onUpdateItem, onOpen, onOpenMarketplace }: {
  plugins: PluginDescriptor[];
  updatesById: Map<string, RemotePluginItem>;
  busyId: string | null;
  installProgress: PluginInstallProgress | null;
  onUpdateItem: (item: RemotePluginItem) => Promise<boolean>;
  onOpen: (pluginId: string, mode: "add" | "settings") => void;
  onOpenMarketplace: () => void;
}) {
  if (plugins.length === 0) {
    return <div className={styles.empty}>
      <strong>{t("还没有安装插件")}</strong>
      <span>{t("安装插件后会显示在这里。")}</span>
      <Button variant="primary" size="small" onClick={onOpenMarketplace}>
        {t("前往插件市场")}
      </Button>
    </div>;
  }
  return <div className={styles.pluginGrid}>
    {plugins.map((plugin) => (
      <PluginCard
        key={plugin.id}
        plugin={plugin}
        updateItem={updatesById.get(plugin.id) ?? null}
        busyId={busyId}
        installProgress={installProgress}
        onUpdateItem={onUpdateItem}
        onOpen={onOpen}
      />
    ))}
  </div>;
}

function PluginCard({ plugin, updateItem, busyId, installProgress, onUpdateItem, onOpen }: {
  plugin: PluginDescriptor;
  updateItem: RemotePluginItem | null;
  busyId: string | null;
  installProgress: PluginInstallProgress | null;
  onUpdateItem: (item: RemotePluginItem) => Promise<boolean>;
  onOpen: (pluginId: string, mode: "add" | "settings") => void;
}) {
  const { locale } = useI18n();
  const message = useMessage();
  const refreshPlugins = useRefreshPlugins();
  const uninstallPlugin = useUninstallPlugin();
  const importInput = useRef<HTMLInputElement>(null);
  const [importing, setImporting] = useState(false);
  const [exporting, setExporting] = useState(false);
  const [confirmUninstall, setConfirmUninstall] = useState(false);
  const updating = busyId === plugin.id;
  const hasError = Boolean(plugin.loadError);
  const configured = plugin.providers.some((provider) => provider.configured);
  const accountCount = plugin.resources.reduce((count, resource) => count + resource.resources.length, 0);
  const modelCount = plugin.providers.reduce((count, provider) => count + provider.models.length, 0);
  const subtitle = plugin.providers.map((provider) => pluginText(provider.displayName, locale)).join(" · ") || plugin.id;
  const importResource = plugin.resources.find((resource) => resource.import);
  const exportResource = plugin.resources.find((resource) => resource.resources.length > 0);
  const sourceLabel = pluginSourceLabel(plugin.source);

  const runUninstall = async () => {
    try {
      await uninstallPlugin.mutateAsync(plugin.id);
      message(t("已卸载插件 {name}", { name: plugin.name }));
    } catch (cause) {
      message(cause instanceof Error ? cause.message : String(cause), { duration: 5000 });
    } finally {
      setConfirmUninstall(false);
    }
  };

  const importFiles = async (files: FileList | null) => {
    if (!files?.length || !importResource) return;
    setImporting(true);
    try {
      const entries: PluginImportFile[] = await Promise.all(
        [...files].map(async (file) => ({ name: file.name, content: await file.text() })),
      );
      const result = await importPluginResources(plugin.id, importResource.type, entries);
      await refreshPlugins();
      const summary = t("导入完成：新增 {added}，更新 {updated}", { added: result.added, updated: result.updated });
      if (result.modelSyncError) {
        message(t("账号已保存，但同步模型失败：{error}", { error: result.modelSyncError }), { duration: 5000 });
      } else if (result.warnings.length > 0) {
        message(`${summary} · ${result.warnings.join("; ")}`, { duration: 5000 });
      } else {
        message(summary);
      }
    } catch (cause) {
      message(cause instanceof Error ? cause.message : String(cause), { duration: 5000 });
    } finally {
      setImporting(false);
      if (importInput.current) importInput.current.value = "";
    }
  };

  const exportResources = async () => {
    if (!exportResource || exporting) return;
    setExporting(true);
    try {
      await exportPluginResources(plugin.id, exportResource.type);
    } catch (cause) {
      message(cause instanceof Error ? cause.message : String(cause), { duration: 5000 });
    } finally {
      setExporting(false);
    }
  };

  const moreItems: ActionMenuItem[] = [
    ...(importResource
      ? [
          {
            id: "import",
            label: importing ? t("正在导入…") : t("批量导入"),
            disabled: importing,
            onSelect: () => importInput.current?.click(),
          },
        ]
      : []),
    ...(exportResource
      ? [
          {
            id: "export",
            label: exporting ? t("正在导出…") : t("批量导出"),
            disabled: exporting,
            onSelect: () => void exportResources(),
          },
        ]
      : []),
    ...(plugin.canUninstall
      ? [
          {
            id: "uninstall",
            label: t("卸载插件"),
            onSelect: () => setConfirmUninstall(true),
          },
        ]
      : []),
    ...(plugin.version
      ? [{ id: "version", type: "text" as const, label: `${sourceLabel} · v${plugin.version}` }]
      : []),
  ];

  return (
    <Card className={styles.pluginCard}>
      <div className={styles.pluginCardTop}>
        <img className={styles.pluginIcon} src={plugin.icon} />
        <div className={styles.pluginIdentity}>
          <span className={styles.pluginName}>{plugin.name}</span>
          <span className={styles.pluginId}>{subtitle}</span>
        </div>
        <span
          className={`${styles.stateBadge} ${!hasError && configured ? styles.stateReady : ""}`}
          style={hasError ? { color: "var(--vscode-errorForeground)", borderColor: "var(--vscode-errorForeground)" } : undefined}
        >
          {hasError ? t("加载失败") : configured ? t("已配置") : t("未配置")}
        </span>
      </div>
      {updating ? (
        <InstallProgressInline progress={installProgress} />
      ) : hasError ? (
        <p
          className={styles.marketSummary}
          style={{ color: "var(--vscode-errorForeground)" }}
          title={plugin.loadError ?? undefined}
        >
          {plugin.loadError}
        </p>
      ) : (
        <div className={styles.pluginMeta}>
          <span>
            {t("{accounts} 个账号 · {models} 个模型", {
              accounts: accountCount,
              models: modelCount,
            })}
          </span>
          <span className={styles.metaVersion}>
            {plugin.version
              ? updateItem?.version
                ? `v${plugin.version} → v${updateItem.version}`
                : `v${plugin.version}`
              : sourceLabel}
          </span>
        </div>
      )}
      <div className={styles.cardActions}>
        {hasError ? (
          plugin.canUninstall && (
            <TruncatedButton
              size="small"
              variant="danger"
              label={t("卸载插件")}
              onClick={() => setConfirmUninstall(true)}
            />
          )
        ) : (
          <TruncatedButton
            size="small"
            variant="primary"
            label={t("添加账号")}
            onClick={() => onOpen(plugin.id, "add")}
          />
        )}
        {!hasError && configured && (
          <TruncatedButton
            size="small"
            label={t("账号管理")}
            onClick={() => onOpen(plugin.id, "settings")}
          />
        )}
        {updateItem && (
          <TruncatedButton
            size="small"
            disabled={busyId !== null}
            label={updating
              ? t("更新中…")
              : updateItem.version
                ? t("更新 v{version}", { version: updateItem.version })
                : t("更新")}
            onClick={() => void onUpdateItem(updateItem)}
          />
        )}
        {moreItems.length > 0 && (
          <span className={styles.moreAction}>
            <ActionMenu label={t("更多")} items={moreItems} />
          </span>
        )}
        {importResource && (
          <input
            ref={importInput}
            type="file"
            hidden
            accept={importResource.import?.accept.join(",")}
            multiple={importResource.import?.multiple ?? false}
            onChange={(event) => void importFiles(event.target.files)}
          />
        )}
      </div>
      <ConfirmDialog
        open={confirmUninstall}
        title={t("卸载插件 {name}？", { name: plugin.name })}
        confirmLabel={t("卸载")}
        busy={uninstallPlugin.isPending}
        onCancel={() => setConfirmUninstall(false)}
        onConfirm={() => void runUninstall()}
      >
        {t("卸载将删除该插件文件及其已保存的账号和模型配置，且无法恢复。")}
      </ConfirmDialog>
    </Card>
  );
}

function RuntimeProgressModal({ open, status, starting, onClose }: { open: boolean; status: PluginRuntimeStatus | null; starting: boolean; onClose: () => void }) {
  const initializing = starting || status?.state === "initializing";
  const downloaded = status?.downloaded_bytes ?? 0;
  const total = status?.total_bytes ?? null;
  const percent = total && total > 0 ? Math.min(100, Math.round((downloaded / total) * 100)) : null;
  const stage = status?.state === "ready"
    ? t("插件运行时初始化完成")
    : status?.state === "failed"
      ? t("插件运行时初始化失败")
      : phaseText(status?.phase ?? null);

  return <Modal
    open={open}
    title={t("初始化插件运行时")}
    closeLabel={status?.state === "ready" ? t("完成") : initializing ? t("取消") : t("关闭")}
    onClose={onClose}
  >
    <div className={styles.progressContent} aria-live="polite">
      <strong>{stage}</strong>
      {status?.phase === "downloading" && <>
        <ProgressBar value={percent} label={t("下载进度")} />
        <span>
          {total ? t("已下载 {downloaded} / {total}", { downloaded: formatBytes(downloaded), total: formatBytes(total) }) : t("已下载 {downloaded}", { downloaded: formatBytes(downloaded) })}
        </span>
      </>}
      {status?.state === "failed" && <span className={styles.error}>{t("请重试初始化")}</span>}
      {status?.state === "ready" && <span>{t("插件运行时 {version} 已安装，可以开始使用插件。", { version: status.version })}</span>}
    </div>
  </Modal>;
}

function phaseText(phase: PluginRuntimePhase | null) {
  switch (phase) {
    case "checking": return t("正在检查插件运行时");
    case "downloading": return t("正在下载插件运行时");
    case "verifying": return t("正在验证插件运行时下载文件");
    case "installing": return t("正在安装插件运行时");
    case "validating": return t("正在验证插件运行时");
    default: return t("正在准备插件运行时");
  }
}
