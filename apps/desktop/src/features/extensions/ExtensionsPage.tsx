import { agentSummary, isAgent } from "../providers/agents/plugin";
import { usePageData } from "../../shell/ConnectionProvider";
import { RoutePlaceholder } from "../../shell/RoutePlaceholder";
import { useEffect, useMemo, useRef, useState } from "react";
import {useLocation} from "react-router-dom";
import {useDestination,usePageTab} from "../../routes/useDestination";

import { usePreferences } from "../../app/preferences";
import type {
  InstallRemotePluginRequest,
  PluginDescriptor,
  PluginInstallProgress,
  PluginRuntimePhase,
  PluginRuntimeStatus,
  RemotePluginItem,
} from "../../api/generated";
import {
  pluginText,
  remotePluginInstallRequest,
  useCancelPluginRuntime,
  useInitializePluginRuntime,
  useInstallRemotePlugin,
  usePluginInstallProgress,
  usePluginRegistryCatalog,
  usePluginRegistrySettings,
  usePluginRuntime,
  usePlugins,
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
import { TruncatedButton } from "../../ui/TruncatedButton";
import { useMessage } from "../../ui/message";
import {
  type ActivePluginTask,
  InstallProgressInline,
  PluginMarketplacePanel,
  PluginRegistrySettingsModal,
  pluginSourceLabel,
} from "./MarketplacePanel";
import styles from "./ExtensionsPage.module.scss";

const registrySettingsIcon = {
  body: '<path fill="currentColor" d="M3 17v2h6v-2zM3 5v2h10V5zm10 16v-2h8v-2h-8v-2h-2v6zM7 9v2H3v2h4v2h2V9zm14 4v-2H11v2zm-6-4h2V7h4V5h-4V3h-2z"/>',
  width: 24,
  height: 24,
};

type ExtensionsTab = "installed" | "marketplace";

let nextTaskSeq = 1;
function createTaskId(prefix: string): string {
  const id = `${prefix}-${Date.now()}-${nextTaskSeq}`;
  nextTaskSeq += 1;
  return id;
}

export function ExtensionsPage() {
  const navigate = useDestination();
  const message = useMessage();
  const { developerMode } = usePreferences();
  const { data: pluginRuntime = null } = usePluginRuntime();
  const pluginsQuery = usePlugins();
  usePageData("extensions", !!pluginsQuery.data);
  const { data: plugins = [] } = pluginsQuery;
  const [currentTab,setTab]=usePageTab();
  const runtimeFocus=new URLSearchParams(useLocation().search).get("focus")==="runtime";
  const tab: ExtensionsTab = currentTab === "marketplace" ? "marketplace" : "installed";

  const [registrySettingsOpen, setRegistrySettingsOpen] = useState(false);
  const [activeTasks, setActiveTasks] = useState<Map<string, ActivePluginTask>>(() => new Map());
  const [batchUpdating, setBatchUpdating] = useState(false);
  const activePluginIdsRef = useRef<Set<string>>(new Set());

  const { data: registrySettings } = usePluginRegistrySettings({
    enabled: pluginRuntime?.state === "ready",
  });
  const pluginUpdateInterval = registrySettings
    ? (registrySettings.updateCheckInterval ?? "6h")
    : undefined;
  const autoCheckUpdates =
    pluginUpdateInterval !== undefined && pluginUpdateInterval !== "manual";
  const {
    data: remoteCatalog,
    isFetching: catalogFetching,
    refetch: refetchCatalog,
  } = usePluginRegistryCatalog({
    enabled: pluginRuntime?.state === "ready" && (tab === "marketplace" || autoCheckUpdates),
    interval: pluginUpdateInterval,
  });

  const installRemote = useInstallRemotePlugin();
  const uninstallPlugin = useUninstallPlugin();
  const hasActiveInstallTasks = useMemo(
    () => Array.from(activeTasks.values()).some((task) => task.mode !== "uninstall"),
    [activeTasks],
  );
  const { data: installProgressList = [] } = usePluginInstallProgress({
    enabled: hasActiveInstallTasks,
  });
  const initializeRuntime = useInitializePluginRuntime();
  const cancelRuntime = useCancelPluginRuntime();
  const [progressOpen, setProgressOpen] = useState(false);
  const [fileDropActive, setFileDropActive] = useState(false);
  const [starting, setStarting] = useState(false);
  const cancelRequested = useRef(false);

  const openProviderConfig = (pluginId: string, tab?: "models") => {
    const params = new URLSearchParams({ plugin: pluginId });
    if (tab) params.set("tab", tab);
    navigate(`/providers?${params}`);
  };

  const progressByTaskId = useMemo(() => {
    const map = new Map<string, PluginInstallProgress>();
    for (const item of installProgressList) {
      map.set(item.taskId, item);
    }
    return map;
  }, [installProgressList]);

  const activeTasksByPluginId = useMemo(() => {
    const map = new Map<string, ActivePluginTask>();
    for (const task of activeTasks.values()) {
      if (task.pluginId) map.set(task.pluginId, task);
    }
    return map;
  }, [activeTasks]);

  const directTasks = useMemo(
    () => Array.from(activeTasks.values()).filter((task) => task.pluginId === null && task.mode !== "uninstall"),
    [activeTasks],
  );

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

  const registerTask = (task: ActivePluginTask): boolean => {
    if (task.pluginId && activePluginIdsRef.current.has(task.pluginId)) {
      return false;
    }
    if (task.pluginId) activePluginIdsRef.current.add(task.pluginId);
    setActiveTasks((prev) => {
      const next = new Map(prev);
      next.set(task.taskId, task);
      return next;
    });
    return true;
  };

  const unregisterTask = (task: ActivePluginTask) => {
    if (task.pluginId) activePluginIdsRef.current.delete(task.pluginId);
    setActiveTasks((prev) => {
      if (!prev.has(task.taskId)) return prev;
      const next = new Map(prev);
      next.delete(task.taskId);
      return next;
    });
  };

  const executeInstall = async (
    task: ActivePluginTask,
    payload: InstallRemotePluginRequest,
    toastOnSuccess: boolean,
  ): Promise<boolean> => {
    if (!registerTask(task)) return false;
    try {
      const result = await installRemote.mutateAsync({ ...payload, taskId: task.taskId });
      if (toastOnSuccess) {
        message(
          task.mode === "update"
            ? t("已更新 {name} 至 v{version}", { name: result.name, version: result.version })
            : t("已安装 {name} v{version}", { name: result.name, version: result.version }),
        );
      }
      return true;
    } catch (cause) {
      message(cause instanceof Error ? cause.message : String(cause), { duration: 5000 });
      return false;
    } finally {
      unregisterTask(task);
    }
  };

  const handleInstallItem = async (item: RemotePluginItem): Promise<boolean> => {
    const mode = item.status === "update_available" ? "update" : "install";
    const task: ActivePluginTask = {
      taskId: createTaskId(item.id),
      pluginId: item.id,
      name: item.name,
      mode,
    };
    return executeInstall(task, remotePluginInstallRequest(item), true);
  };

  const handleDirectInstall = async (spec: string): Promise<boolean> => {
    const isDirectPathOrUrl =
      /^https?:\/\//i.test(spec) ||
      /^github:/i.test(spec) ||
      /^gh:/i.test(spec) ||
      /^file:\/\//i.test(spec) ||
      /^(~\/|\/|\.\.?\/|[a-zA-Z]:[\\/])/.test(spec);
    const payload: InstallRemotePluginRequest = isDirectPathOrUrl
      ? { source: "custom", downloadUrl: spec }
      : { source: "community", packageName: spec };
    const task: ActivePluginTask = {
      taskId: createTaskId("direct"),
      pluginId: null,
      name: spec,
      mode: "install",
    };
    return executeInstall(task, payload, true);
  };
  const handleDirectInstallRef = useRef(handleDirectInstall);
  handleDirectInstallRef.current = handleDirectInstall;

  const handleUninstallPlugin = async (plugin: PluginDescriptor): Promise<boolean> => {
    const task: ActivePluginTask = {
      taskId: createTaskId(`uninstall-${plugin.id}`),
      pluginId: plugin.id,
      name: plugin.name,
      mode: "uninstall",
    };
    if (!registerTask(task)) return false;
    try {
      await uninstallPlugin.mutateAsync(plugin.id);
      message(t("已卸载插件 {name}", { name: plugin.name }));
      return true;
    } catch (cause) {
      message(cause instanceof Error ? cause.message : String(cause), { duration: 5000 });
      return false;
    } finally {
      unregisterTask(task);
    }
  };

  useEffect(() => {
    if (!developerMode || !("__TAURI_INTERNALS__" in window)) {
      setFileDropActive(false);
      return;
    }

    let cancelled = false;
    let unlisten: (() => void) | undefined;
    void import("@tauri-apps/api/webview")
      .then(({ getCurrentWebview }) =>
        getCurrentWebview().onDragDropEvent(({ payload }) => {
          if (payload.type === "enter") {
            setFileDropActive(true);
          } else if (payload.type === "leave") {
            setFileDropActive(false);
          } else if (payload.type === "drop") {
            setFileDropActive(false);
            if (payload.paths.length === 0) return;
            if (pluginRuntime?.state !== "ready") {
              message(t("请先初始化插件运行时，再拖入插件安装。"));
              return;
            }
            for (const path of payload.paths) {
              void handleDirectInstallRef.current(path);
            }
          }
        }),
      )
      .then((stopListening) => {
        if (cancelled) stopListening();
        else unlisten = stopListening;
      })
      .catch((cause: unknown) => {
        if (!cancelled) message(cause instanceof Error ? cause.message : String(cause));
      });

    return () => {
      cancelled = true;
      setFileDropActive(false);
      unlisten?.();
    };
  }, [developerMode, message, pluginRuntime?.state]);

  const updateAllInstalled = async () => {
    const targets = Array.from(updatesById.values()).filter(
      (item) => !activePluginIdsRef.current.has(item.id),
    );
    if (targets.length === 0 || batchUpdating) return;
    setBatchUpdating(true);
    try {
      const results = await Promise.all(
        targets.map((item) =>
          executeInstall(
            {
              taskId: createTaskId(item.id),
              pluginId: item.id,
              name: item.name,
              mode: "update",
            },
            remotePluginInstallRequest(item),
            false,
          ),
        ),
      );
      const updated = results.filter(Boolean).length;
      if (updated > 0) message(t("已完成批量更新：{count} 个插件", { count: updated }));
    } finally {
      setBatchUpdating(false);
    }
  };

  const activeTaskList = Array.from(activeTasks.values());
  const runtimeReady = pluginRuntime?.state === "ready";
  const activityBanner = runtimeReady && activeTaskList.length > 0
    ? (
      <div className={styles.activityBanner}>
        {activeTaskList.length === 1 ? (
          <>
            <strong>
              {activeTaskList[0].mode === "uninstall"
                ? `${t("卸载中…")} · ${activeTaskList[0].name}`
                : activeTaskList[0].mode === "update"
                  ? `${t("更新中…")} · ${activeTaskList[0].name}`
                  : `${t("安装中…")} · ${activeTaskList[0].name}`}
            </strong>
            {activeTaskList[0].mode !== "uninstall" && (
              <InstallProgressInline progress={progressByTaskId.get(activeTaskList[0].taskId) ?? null} />
            )}
          </>
        ) : (
          <>
            <strong>{t("正在并行处理 {count} 个插件任务", { count: activeTaskList.length })}</strong>
            <span>{activeTaskList.map((task) => task.name).join(" · ")}</span>
          </>
        )}
      </div>
    )
    : null;

  const content = !runtimeReady
    ? <RuntimeGate status={pluginRuntime} starting={starting} onInitialize={() => void initialize()} />
    : (
      <>
        {activityBanner}
        {tab === "marketplace"
          ? (
            <PluginMarketplacePanel
              catalog={remoteCatalog}
              installedPlugins={plugins}
              loading={catalogFetching}
              activeTasksByPluginId={activeTasksByPluginId}
              progressByTaskId={progressByTaskId}
              directTasks={directTasks}
              onInstallItem={handleInstallItem}
              onDirectInstall={handleDirectInstall}
              onOpenPlugin={(pluginId) => openProviderConfig(pluginId)}
              onOpenSettings={() => setRegistrySettingsOpen(true)}
            />
          )
          : (
            <InstalledExtensionsGrid
              plugins={plugins}
              updatesById={updatesById}
              activeTasksByPluginId={activeTasksByPluginId}
              progressByTaskId={progressByTaskId}
              onUpdateItem={handleInstallItem}
              onUninstallPlugin={handleUninstallPlugin}
              onOpenProvider={openProviderConfig}
              onOpenMarketplace={() => setTab("marketplace")}
            />
          )}
      </>
    );

  const estimatedHeight = tab === "marketplace"
    ? Math.max(420, Math.ceil((remoteCatalog?.items.length ?? 6) / 3) * 200)
    : plugins.length > 0
      ? Math.max(320, Math.ceil(plugins.length / 3) * 180)
      : 320;

  if (!pluginsQuery.data) return <RoutePlaceholder retry={pluginsQuery.isError ? () => void pluginsQuery.refetch() : undefined} />;

  return (
    <>
      {runtimeReady && (
        <>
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
                disabled={batchUpdating || catalogFetching}
                onClick={() => void updateAllInstalled()}
              >
                {batchUpdating ? t("批量更新中…") : t("全部更新 ({count})", { count: updatesById.size })}
              </Button>
            )}
            <Button
              size="small"
              disabled={catalogFetching}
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
        </>
      )}
      <PageContent
        title={t("插件管理")}
        sections={[{ key: tab === "marketplace" ? "plugin-marketplace" : "installed-plugins", estimatedHeight, content:runtimeFocus?<div data-focus="runtime">{runtimeReady&&<p>{t("插件运行时 {version} 已安装，可以开始使用插件。",{version:pluginRuntime.version??""})}</p>}{content}</div>:content }]}
      />
      {fileDropActive && (
        <div className={styles.dropOverlay} aria-live="polite">
          <div className={styles.dropOverlayCard}>
            <strong>{t("拖放以安装插件")}</strong>
            <span>{t("支持插件目录或 ZIP 压缩包")}</span>
          </div>
        </div>
      )}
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
    </>
  );
}

function InstalledExtensionsGrid({
  plugins,
  updatesById,
  activeTasksByPluginId,
  progressByTaskId,
  onUpdateItem,
  onUninstallPlugin,
  onOpenProvider,
  onOpenMarketplace,
}: {
  plugins: PluginDescriptor[];
  updatesById: Map<string, RemotePluginItem>;
  activeTasksByPluginId: ReadonlyMap<string, ActivePluginTask>;
  progressByTaskId: ReadonlyMap<string, PluginInstallProgress>;
  onUpdateItem: (item: RemotePluginItem) => Promise<boolean>;
  onUninstallPlugin: (plugin: PluginDescriptor) => Promise<boolean>;
  onOpenProvider: (pluginId: string, tab?: "models") => void;
  onOpenMarketplace: () => void;
}) {
  if (plugins.length === 0) {
    return (
      <div className={styles.empty}>
        <strong>{t("还没有安装插件")}</strong>
        <span>{t("安装插件后会显示在这里，并自动出现在 Cursor 供应商列表中。")}</span>
        <Button variant="primary" size="small" onClick={onOpenMarketplace}>
          {t("前往插件市场")}
        </Button>
      </div>
    );
  }
  return (
    <div className={styles.pluginGrid}>
      {plugins.map((plugin) => {
        const activeTask = activeTasksByPluginId.get(plugin.id) ?? null;
        return (
          <ExtensionCard
            key={plugin.id}
            plugin={plugin}
            updateItem={updatesById.get(plugin.id) ?? null}
            activeTask={activeTask}
            installProgress={activeTask ? (progressByTaskId.get(activeTask.taskId) ?? null) : null}
            onUpdateItem={onUpdateItem}
            onUninstallPlugin={onUninstallPlugin}
            onOpenProvider={onOpenProvider}
          />
        );
      })}
    </div>
  );
}

function ExtensionCard({
  plugin,
  updateItem,
  activeTask,
  installProgress,
  onUpdateItem,
  onUninstallPlugin,
  onOpenProvider,
}: {
  plugin: PluginDescriptor;
  updateItem: RemotePluginItem | null;
  activeTask: ActivePluginTask | null;
  installProgress: PluginInstallProgress | null;
  onUpdateItem: (item: RemotePluginItem) => Promise<boolean>;
  onUninstallPlugin: (plugin: PluginDescriptor) => Promise<boolean>;
  onOpenProvider: (pluginId: string, tab?: "models") => void;
}) {
  const { locale } = useI18n();
  const [confirmUninstall, setConfirmUninstall] = useState(false);

  const uninstalling = activeTask?.mode === "uninstall";
  const updating = activeTask !== null && !uninstalling;
  const cardBusy = activeTask !== null;
  const hasError = Boolean(plugin.loadError);
  const agent = isAgent(plugin);
  const configured = agent ? plugin.enabled : plugin.providers.some((provider) => provider.configured);
  const accountCount = plugin.resources.reduce((count, resource) => count + resource.resources.length, 0);
  const modelCount = plugin.providers.reduce((count, provider) => count + provider.models.length, 0);
  const subtitle = plugin.providers.map((provider) => pluginText(provider.displayName, locale)).join(" · ") || plugin.id;
  const sourceLabel = pluginSourceLabel(plugin.source);

  const runUninstall = () => {
    setConfirmUninstall(false);
    void onUninstallPlugin(plugin);
  };

  const moreItems: ActionMenuItem[] = [
    ...(plugin.canUninstall
      ? [{
          id: "uninstall",
          label: uninstalling ? t("卸载中…") : t("卸载插件"),
          disabled: cardBusy,
          onSelect: () => setConfirmUninstall(true),
        }]
      : []),
    ...(plugin.version
      ? [{ id: "version", type: "text" as const, label: `${sourceLabel} · v${plugin.version}` }]
      : []),
  ];

  return (
    <Card className={styles.pluginCard}>
      <div className={styles.pluginCardTop}>
        {plugin.icon?<img className={styles.pluginIcon} src={plugin.icon} alt=""/>:<span aria-hidden="true">{plugin.name.slice(0,1)}</span>}
        <div className={styles.pluginIdentity}>
          <span className={styles.pluginName}>{plugin.name}</span>
          <span className={styles.pluginId} title={agent ? plugin.id : undefined}>
            {agent ? plugin.author?.trim() || plugin.id : subtitle}
          </span>
        </div>
        <span
          className={`${styles.stateBadge} ${!hasError && configured ? styles.stateReady : ""}`}
          style={hasError ? { color: "var(--vscode-errorForeground)", borderColor: "var(--vscode-errorForeground)" } : undefined}
        >
          {hasError ? t("加载失败") : agent ? (plugin.enabled ? t("已启用") : t("已停用")) : configured ? t("已配置") : t("未配置")}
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
          <span>{agent ? agentSummary(plugin) : t("{accounts} 个账号 · {models} 个模型", { accounts: accountCount, models: modelCount })}</span>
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
              disabled={cardBusy}
              label={uninstalling ? t("卸载中…") : t("卸载插件")}
              onClick={() => setConfirmUninstall(true)}
            />
          )
        ) : (
          <TruncatedButton
            size="small"
            variant="primary"
            disabled={uninstalling}
            label={uninstalling ? t("卸载中…") : agent ? t("打开助手") : plugin.resources.length ? t("配置账号") : t("配置供应商")}
            onClick={() => onOpenProvider(plugin.id)}
          />
        )}
        {agent && !hasError && (
          <TruncatedButton
            size="small"
            disabled={cardBusy}
            label={t("模型管理")}
            onClick={() => onOpenProvider(plugin.id, "models")}
          />
        )}
        {updateItem && (
          <TruncatedButton
            size="small"
            disabled={cardBusy}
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
      </div>

      <ConfirmDialog
        open={confirmUninstall}
        title={t("卸载插件 {name}？", { name: plugin.name })}
        confirmLabel={t("卸载")}
        busy={uninstalling}
        onCancel={() => setConfirmUninstall(false)}
        onConfirm={runUninstall}
      >
        {t("卸载将删除该插件文件及其已保存的账号和模型配置，且无法恢复。")}
      </ConfirmDialog>
    </Card>
  );
}

function RuntimeGate({
  status,
  starting,
  onInitialize,
}: {
  status: PluginRuntimeStatus | null;
  starting: boolean;
  onInitialize: () => void;
}) {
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

  return (
    <div className={styles.gate}>
      <strong>{title}</strong>
      <span>{description}</span>
      {!unsupported && (
        <Button variant="primary" disabled={checking || initializing} onClick={onInitialize}>
          {checking
            ? t("检查中…")
            : initializing
              ? t("初始化中…")
              : failed
                ? t("重新初始化插件")
                : t("初始化插件")}
        </Button>
      )}
    </div>
  );
}

function RuntimeProgressModal({
  open,
  status,
  starting,
  onClose,
}: {
  open: boolean;
  status: PluginRuntimeStatus | null;
  starting: boolean;
  onClose: () => void;
}) {
  const initializing = starting || status?.state === "initializing";
  const downloaded = status?.downloaded_bytes ?? 0;
  const total = status?.total_bytes ?? null;
  const percent = total && total > 0 ? Math.min(100, Math.round((downloaded / total) * 100)) : null;
  const stage = status?.state === "ready"
    ? t("插件运行时初始化完成")
    : status?.state === "failed"
      ? t("插件运行时初始化失败")
      : phaseText(status?.phase ?? null);

  return (
    <Modal
      open={open}
      title={t("初始化插件运行时")}
      closeLabel={status?.state === "ready" ? t("完成") : initializing ? t("取消") : t("关闭")}
      onClose={onClose}
    >
      <div className={styles.progressContent} aria-live="polite">
        <strong>{stage}</strong>
        {status?.phase === "downloading" && (
          <>
            <ProgressBar value={percent} label={t("下载进度")} />
            <span>
              {total
                ? t("已下载 {downloaded} / {total}", {
                  downloaded: formatBytes(downloaded),
                  total: formatBytes(total),
                })
                : t("已下载 {downloaded}", { downloaded: formatBytes(downloaded) })}
            </span>
          </>
        )}
        {status?.state === "failed" && <span className={styles.error}>{t("请重试初始化")}</span>}
        {status?.state === "ready" && (
          <span>{t("插件运行时 {version} 已安装，可以开始使用插件。", { version: status.version })}</span>
        )}
      </div>
    </Modal>
  );
}

function phaseText(phase: PluginRuntimePhase | null) {
  switch (phase) {
    case "checking":
      return t("正在检查插件运行时");
    case "downloading":
      return t("正在下载插件运行时");
    case "verifying":
      return t("正在验证插件运行时下载文件");
    case "installing":
      return t("正在安装插件运行时");
    case "validating":
      return t("正在验证插件运行时");
    default:
      return t("正在准备插件运行时");
  }
}
