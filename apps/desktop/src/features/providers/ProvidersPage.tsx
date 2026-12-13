import { useEffect, useMemo, useRef, useState } from "react";
import { useNavigate, useSearchParams } from "react-router-dom";
import { controlApi, copyTextToClipboard } from "../../api/client";
import type { PluginDescriptor, ProviderModelInput, ProviderModelUpdateInput } from "../../api/generated";
import {
  useCursorHarness,
  useInitializeCursorCa,
  useInstallLinuxCaTrust,
  useRestartCursor,
  useSetCursorEnabled,
} from "../../api/harness";
import { useCancelModelTest, useModelTest } from "../../api/models";
import { pluginText, usePlugins, useRefreshPlugin } from "../../api/plugins";
import {
  useCreateProvider,
  useDeleteProvider,
  useDiscoverProviderModels,
  useImportMagpie,
  useProviderCatalog,
  useSyncProviderModels,
  useUpdateProvider,
  useUpdateProviderModel,
  type Provider,
} from "../../api/providers";
import { useI18n } from "../../i18n/store";
import { PageActions, useHidePageActions } from "../../shell/PageActions";
import { PageContent } from "../../shell/layout/PageContent";
import { Button } from "../../ui/Button";
import { Card } from "../../ui/Card";
import { ConfirmDialog } from "../../ui/ConfirmDialog";
import controls from "../../ui/Controls.module.scss";
import { TextInput } from "../../ui/FormControls";
import { Icon } from "../../ui/Icon";
import { ProviderIcon } from "../../ui/ProviderIcon";
import { Switch } from "../../ui/Switch";
import { TooltipTrigger } from "../../ui/TooltipTrigger";
import { addIcon, chevronLeftIcon, chevronRightIcon } from "../../ui/icons";
import { useMessage } from "../../ui/message";
import { CursorCaGate, CursorCaProvider, CursorModelGate, CursorModelProvider } from "../models/CursorGates";
import type { CursorModelTestState } from "../models/CursorModelTestResult";
import styles from "../models/CursorSettings.module.scss";
import {
  draftFromProvider,
  emptyProviderDraft,
  ProviderConnectionPanel,
  type ProviderDraft,
} from "../models/ProviderConnectionPanel";
import { ProviderIconCard } from "../models/ProviderIconPicker";
import { ProviderModelSettingsModal } from "../models/ProviderModelSettingsModal";
import { ProviderModelsPanel } from "../models/ProviderModelsPanel";
import { PluginProviderDetailView } from "./PluginProviderDetailView";

type View =
  | { kind: "list" }
  | { kind: "provider"; id: string }
  | { kind: "new" }
  | { kind: "plugin"; pluginId: string };

export function ProvidersPage() {
  const catalog = useProviderCatalog();
  const harnessQuery = useCursorHarness();
  const { data: plugins = [] } = usePlugins();
  const refreshPlugin = useRefreshPlugin();
  const initializeCaRequest = useInitializeCursorCa();
  const installTrustRequest = useInstallLinuxCaTrust();
  const setCursorEnabledRequest = useSetCursorEnabled();
  const restartCursorRequest = useRestartCursor();
  const createProviderRequest = useCreateProvider();
  const updateProviderRequest = useUpdateProvider();
  const deleteProviderRequest = useDeleteProvider();
  const importMagpieRequest = useImportMagpie();
  const discoverProviderRequest = useDiscoverProviderModels();
  const syncModelsRequest = useSyncProviderModels();
  const updateModelRequest = useUpdateProviderModel();
  const modelTestRequest = useModelTest();
  const cancelTestRequest = useCancelModelTest();

  const providers = catalog.providers;
  const revision = catalog.revision;
  const cursorHarness = harnessQuery.data;
  const cursorBusy =
    initializeCaRequest.isPending || installTrustRequest.isPending || setCursorEnabledRequest.isPending;
  const navigate = useNavigate();
  const [searchParams, setSearchParams] = useSearchParams();
  const message = useMessage();
  const { locale } = useI18n();

  const initialPluginParam = searchParams.get("plugin");
  const [view, setView] = useState<View>(() =>
    initialPluginParam ? { kind: "plugin", pluginId: initialPluginParam } : { kind: "list" },
  );
  const [providerQuery, setProviderQuery] = useState("");
  const [draft, setDraft] = useState<ProviderDraft | null>(null);
  const [draftDirty, setDraftDirty] = useState(false);
  const [togglingProviderId, setTogglingProviderId] = useState<string | null>(null);
  const [togglingPluginId, setTogglingPluginId] = useState<string | null>(null);
  const [caCommand, setCaCommand] = useState<string | null>(null);
  const [waitingForCaRefresh, setWaitingForCaRefresh] = useState(false);
  const [installingUserTrust, setInstallingUserTrust] = useState(false);
  const [confirmDisableTakeover, setConfirmDisableTakeover] = useState(false);
  const [restartPrompt, setRestartPrompt] = useState<"enabled" | "disabled" | null>(null);
  const [deletingProvider, setDeletingProvider] = useState<Provider | null>(null);
  const [modelSettingsOpen, setModelSettingsOpen] = useState(false);
  const [testingIds, setTestingIds] = useState<Set<string>>(() => new Set());
  const [testResults, setTestResults] = useState<Map<string, CursorModelTestState>>(() => new Map());
  const activeTests = useRef(
    new Map<string, { testId: string; controller: AbortController; cancelling: boolean }>(),
  );

  // 支持从扩展管理页通过 ?plugin=<id> 直达指定插件供应商详情。
  useEffect(() => {
    const requested = searchParams.get("plugin");
    if (requested) {
      setView({ kind: "plugin", pluginId: requested });
      setSearchParams({}, { replace: true });
    }
  }, [searchParams, setSearchParams]);

  const isListView = view.kind === "list";
  useHidePageActions(!isListView);

  const caReady = cursorHarness?.ca === "ready";
  const cursorTakenOver = cursorHarness?.settings_applied ?? false;
  const takeoverTransition =
    cursorHarness?.integration === "enabling" || cursorHarness?.integration === "disabling";
  const takeoverLabel = cursorHarness?.integration === "enabling"
    ? t("正在开启接管…")
    : cursorHarness?.integration === "disabling"
      ? t("正在关闭接管…")
      : cursorTakenOver ? t("关闭接管Cursor") : t("开启接管Cursor");
  const takeoverStatus = cursorHarness?.integration === "enabling"
    ? t("正在接管…")
    : cursorHarness?.integration === "disabling"
      ? t("正在恢复…")
      : cursorTakenOver ? t("已接管") : t("未接管");

  useEffect(() => {
    if (view.kind === "provider" && !providers.some((p) => p.id === view.id)) {
      setView({ kind: "list" });
    } else if (view.kind === "plugin" && plugins.length > 0 && !plugins.some((p) => p.id === view.pluginId)) {
      setView({ kind: "list" });
    }
  }, [plugins, providers, view]);

  const selectedProvider = view.kind === "provider"
    ? providers.find((item) => item.id === view.id) ?? null
    : null;
  const selectedPlugin = view.kind === "plugin"
    ? plugins.find((item) => item.id === view.pluginId) ?? null
    : null;

  const filteredProviders = useMemo(() => {
    const needle = providerQuery.trim().toLocaleLowerCase();
    if (!needle) return providers;
    return providers.filter((provider) => (
      provider.name.toLocaleLowerCase().includes(needle)
      || provider.base_url.toLocaleLowerCase().includes(needle)
      || provider.models.some((model) => (
        model.model_id.toLocaleLowerCase().includes(needle)
        || model.display_name.toLocaleLowerCase().includes(needle)
      ))
    ));
  }, [providerQuery, providers]);

  const filteredPlugins = useMemo(() => {
    const needle = providerQuery.trim().toLocaleLowerCase();
    if (!needle) return plugins;
    return plugins.filter((plugin) => (
      plugin.name.toLocaleLowerCase().includes(needle)
      || (plugin.defaultName ?? "").toLocaleLowerCase().includes(needle)
      || plugin.id.toLocaleLowerCase().includes(needle)
      || plugin.providers.some((provider) => (
        pluginText(provider.displayName, locale).toLocaleLowerCase().includes(needle)
        || provider.id.toLocaleLowerCase().includes(needle)
        || provider.models.some((model) => (
          model.modelId.toLocaleLowerCase().includes(needle)
          || model.displayName.toLocaleLowerCase().includes(needle)
        ))
      ))
    ));
  }, [locale, plugins, providerQuery]);

  const loadedProviderRef = useRef<string | null>(null);
  useEffect(() => {
    if (view.kind === "new") {
      if (loadedProviderRef.current !== "__new__") {
        loadedProviderRef.current = "__new__";
        setDraft(emptyProviderDraft());
        setDraftDirty(false);
      }
      return;
    }
    if (!selectedProvider) {
      loadedProviderRef.current = null;
      setDraft(null);
      setDraftDirty(false);
      return;
    }
    if (loadedProviderRef.current !== selectedProvider.id || !draftDirty) {
      loadedProviderRef.current = selectedProvider.id;
      setDraft(draftFromProvider(selectedProvider));
      setDraftDirty(false);
    }
  }, [draftDirty, selectedProvider, view]);

  const [caCopied, setCaCopied] = useState(false);

  useEffect(() => {
    if (caReady) {
      if (caCommand !== null || waitingForCaRefresh) {
        setCaCommand(null);
        setWaitingForCaRefresh(false);
        message(t("本地 CA 已安装并信任"));
      }
      return;
    }
    if (caCommand === null && !waitingForCaRefresh) return;
    const timer = window.setInterval(() => {
      void harnessQuery.refetch();
    }, 1500);
    return () => window.clearInterval(timer);
  }, [caCommand, caReady, harnessQuery, message, waitingForCaRefresh]);

  const copyCaCommand = async () => {
    if (!caCommand) return;
    try {
      await copyTextToClipboard(caCommand);
      setCaCopied(true);
      message(t("安装命令已复制"));
      window.setTimeout(() => setCaCopied(false), 2000);
    } catch (cause) {
      message(errorText(cause));
    }
  };

  const initializeCa = async () => {
    try {
      const status = await initializeCaRequest.mutateAsync();
      if (status?.ca === "ready") {
        setCaCommand(null);
        setWaitingForCaRefresh(false);
        message(t("本地 CA 已安装并信任"));
        return;
      }
      if (status?.ca === "untrusted" && status.platform !== "linux" && status.ca_install_command) {
        setCaCopied(false);
        setCaCommand(status.ca_install_command);
      }
    } catch (cause) {
      message(errorText(cause), { duration: 5000 });
    }
  };

  const installUserTrust = async () => {
    if (installingUserTrust) return;
    setInstallingUserTrust(true);
    try {
      await installTrustRequest.mutateAsync();
      message(t("用户 CA 配置已更新，请重启 Cursor。"));
    } catch (cause) {
      message(errorText(cause));
    } finally {
      setInstallingUserTrust(false);
    }
  };

  const refreshCa = async () => {
    const latest = await harnessQuery.refetch();
    if (latest.data?.ca !== "ready") setWaitingForCaRefresh(false);
  };

  const finishCaCommand = () => {
    setCaCommand(null);
    setWaitingForCaRefresh(true);
  };

  const toggleTakeover = async (enabled: boolean) => {
    try {
      const status = await setCursorEnabledRequest.mutateAsync(enabled);
      if (status.cursor_running) {
        setRestartPrompt(enabled ? "enabled" : "disabled");
      }
    } catch (cause) {
      message(errorText(cause), { duration: 5000 });
    }
  };

  const confirmRestartCursor = async () => {
    try {
      await restartCursorRequest.mutateAsync();
      setRestartPrompt(null);
      message(t("已重启 Cursor"));
    } catch (cause) {
      setRestartPrompt(null);
      message(errorText(cause), { duration: 5000 });
    }
  };

  const openList = () => {
    loadedProviderRef.current = null;
    setDraftDirty(false);
    setView({ kind: "list" });
  };

  const openNewProvider = () => {
    loadedProviderRef.current = "__new__";
    setDraft(emptyProviderDraft());
    setDraftDirty(false);
    setView({ kind: "new" });
  };

  const openProvider = (id: string) => {
    loadedProviderRef.current = null;
    setDraftDirty(false);
    setView({ kind: "provider", id });
  };

  const updateDraft = (next: ProviderDraft) => {
    setDraft(next);
    setDraftDirty(true);
  };

  const saveProvider = async (quiet = false): Promise<Provider | null> => {
    if (!draft) return null;
    try {
      const isNew = view.kind === "new";
      const parsed = buildProviderInput(draft, !isNew);
      if (isNew) {
        if (!parsed.icon && parsed.base_url) {
          const autoIcon = await fetchFaviconBestEffort(parsed.base_url);
          if (autoIcon) parsed.icon = autoIcon;
        }
        const list = await createProviderRequest.mutateAsync(parsed);
        const created = list.items.find((item) => !providers.some((old) => old.id === item.id))
          ?? list.items[list.items.length - 1]
          ?? null;
        if (created) {
          loadedProviderRef.current = created.id;
          setView({ kind: "provider", id: created.id });
          setDraft(draftFromProvider(created));
        }
        setDraftDirty(false);
        if (!quiet) message(t("供应商已创建"));
        return created;
      }
      if (selectedProvider) {
        const updated = await updateProviderRequest.mutateAsync({
          id: selectedProvider.id,
          revision,
          provider: parsed,
        });
        setDraft(draftFromProvider(updated));
        setDraftDirty(false);
        if (!quiet) message(t("供应商配置已保存"));
        return updated;
      }
      return null;
    } catch (cause) {
      message(errorText(cause), { duration: 5000 });
      return null;
    }
  };

  const importLocalMagpie = async () => {
    try {
      const imported = await importMagpieRequest.mutateAsync();
      loadedProviderRef.current = imported.id;
      setDraft(draftFromProvider(imported));
      setDraftDirty(false);
      setView({ kind: "provider", id: imported.id });
      message(t("已从本机 Magpie 导入 {count} 个聊天模型", {
        count: imported.models.length,
      }));
    } catch (cause) {
      message(t("本机 Magpie 导入失败：{error}", { error: errorText(cause) }), { duration: 5000 });
    }
  };

  const toggleProviderEnabled = async (provider: Provider, enabled: boolean) => {
    if (togglingProviderId) return;
    setTogglingProviderId(provider.id);
    try {
      const updated = await updateProviderRequest.mutateAsync({
        id: provider.id,
        revision,
        provider: {
          sort_order: provider.sort_order,
          name: provider.name,
          icon: provider.icon,
          enabled,
          type: provider.type,
          base_url: provider.base_url,
          use_full_url: provider.use_full_url,
          openai_endpoint: provider.openai_endpoint,
          openai_extra_params_enabled: provider.openai_extra_params_enabled,
          openai_extra_params: provider.openai_extra_params,
          custom_headers_enabled: provider.custom_headers_enabled,
          custom_headers: provider.custom_headers,
          anthropic_extra_params_enabled: provider.anthropic_extra_params_enabled,
          anthropic_extra_params: provider.anthropic_extra_params,
          discovered_models: provider.discovered_models,
          models: [],
        },
      });
      if (selectedProvider?.id === updated.id && draft) {
        setDraft({ ...draft, form: { ...draft.form, enabled: updated.enabled } });
      }
    } catch (cause) {
      message(errorText(cause), { duration: 5000 });
    } finally {
      setTogglingProviderId(null);
    }
  };

  const togglePluginEnabled = async (plugin: PluginDescriptor, enabled: boolean) => {
    if (togglingPluginId) return;
    setTogglingPluginId(plugin.id);
    try {
      await controlApi.pluginsUpdateSettings(plugin.id, { enabled });
      await refreshPlugin(plugin.id, { includeCatalog: true });
    } catch (cause) {
      message(errorText(cause), { duration: 5000 });
    } finally {
      setTogglingPluginId(null);
    }
  };

  const confirmDeleteProvider = async () => {
    if (!deletingProvider) return;
    const target = deletingProvider;
    setDeletingProvider(null);
    try {
      await deleteProviderRequest.mutateAsync({ id: target.id, revision });
      setDraftDirty(false);
      loadedProviderRef.current = null;
      setView({ kind: "list" });
      message(t("供应商已删除"));
    } catch (cause) {
      message(errorText(cause));
    }
  };

  const discoverProvider = async () => {
    if (!selectedProvider) return;
    if (draftDirty) {
      const saved = await saveProvider(true);
      if (!saved) return;
    }
    try {
      const updated = await discoverProviderRequest.mutateAsync(selectedProvider.id);
      message(t("已获取 {count} 个模型", { count: updated.discovered_models.length }));
    } catch (cause) {
      message(t("获取模型失败：{error}", { error: errorText(cause) }), { duration: 5000 });
    }
  };

  const syncModels = async (models: ProviderModelInput[]) => {
    if (!selectedProvider) return;
    try {
      await syncModelsRequest.mutateAsync({
        id: selectedProvider.id,
        revision,
        models,
      });
    } catch (cause) {
      message(errorText(cause), { duration: 5000 });
    }
  };

  const saveModelOverrides = async (modelId: string, input: ProviderModelUpdateInput): Promise<boolean> => {
    if (!selectedProvider) return false;
    try {
      if (!input.display_name.trim()) throw new Error(t("显示名称不能为空"));
      await updateModelRequest.mutateAsync({
        providerId: selectedProvider.id,
        modelId,
        revision,
        input,
      });
      message(t("模型设置已保存"));
      return true;
    } catch (cause) {
      message(errorText(cause), { duration: 5000 });
      return false;
    }
  };

  const cancelModelTest = async (modelId: string) => {
    const active = activeTests.current.get(modelId);
    if (!active || active.cancelling) return;
    active.cancelling = true;
    active.controller.abort();
    try {
      await cancelTestRequest.mutateAsync({ modelId, testId: active.testId });
    } catch (cause) {
      message(t("取消测试失败：{error}", { error: errorText(cause) }), { duration: 5000 });
    }
  };

  const testModel = async (
    model: { id: string; display_name: string },
    notify = true,
  ): Promise<"success" | "failure" | "cancelled"> => {
    if (activeTests.current.has(model.id)) {
      await cancelModelTest(model.id);
      return "cancelled";
    }
    const active = { testId: crypto.randomUUID(), controller: new AbortController(), cancelling: false };
    activeTests.current.set(model.id, active);
    setTestingIds((current) => new Set(current).add(model.id));
    try {
      const result = await modelTestRequest.mutateAsync({
        id: model.id,
        testId: active.testId,
        signal: active.controller.signal,
      });
      setTestResults((current) => new Map(current).set(model.id, { status: "success", result }));
      if (notify) {
        message(t("模型 {model} 连通性测试成功（{duration} ms）", {
          model: model.display_name,
          duration: result.duration_ms,
        }));
      }
      return "success";
    } catch (cause) {
      if (active.cancelling || active.controller.signal.aborted) {
        setTestResults((current) => new Map(current).set(model.id, { status: "cancelled" }));
        return "cancelled";
      }
      const error = errorText(cause);
      setTestResults((current) => new Map(current).set(model.id, { status: "error", error }));
      if (notify) message(t("连通性测试失败：{error}", { error }), { duration: 5000 });
      return "failure";
    } finally {
      if (activeTests.current.get(model.id) === active) activeTests.current.delete(model.id);
      setTestingIds((current) => {
        const next = new Set(current);
        next.delete(model.id);
        return next;
      });
    }
  };

  const testModelsBatch = async (targets: Array<{ id: string; display_name: string }>) => {
    if (targets.length === 0) return;
    const results = await Promise.all(targets.map((model) => testModel(model, false)));
    const successful = results.filter((r) => r === "success").length;
    const failed = results.filter((r) => r === "failure").length;
    const cancelled = results.filter((r) => r === "cancelled").length;
    message(
      cancelled > 0
        ? t("连通性测试已取消：成功 {successful}，失败 {failed}", { successful, failed })
        : failed === 0
          ? t("全部 {count} 个模型连通性测试成功", { count: targets.length })
          : t("连通性测试完成：成功 {successful}，失败 {failed}", { successful, failed }),
      { duration: failed === 0 && cancelled === 0 ? 2400 : 5000 },
    );
  };

  const cancelModelsBatch = async (modelIds: string[]) => {
    await Promise.all(
      modelIds
        .filter((id) => activeTests.current.has(id))
        .map((id) => cancelModelTest(id)),
    );
  };

  const testSelectedProviderModels = async () => {
    if (!selectedProvider) return;
    await testModelsBatch(selectedProvider.models.map((m) => ({ id: m.id, display_name: m.display_name })));
  };

  const cancelSelectedProviderTests = async () => {
    if (!selectedProvider) return;
    await cancelModelsBatch(selectedProvider.models.map((m) => m.id));
  };

  const savingProvider = createProviderRequest.isPending || updateProviderRequest.isPending;
  const syncingModels = syncModelsRequest.isPending;

  const listView = (
    <div className={styles.listShell}>
      <div className={styles.listTopBar}>
        <div className={styles.breadcrumb}>
          <span className={styles.breadcrumbMuted}>{t("模型")}</span>
          <span className={styles.breadcrumbSep}>/</span>
          <span className={styles.breadcrumbCurrent}>{t("供应商")}</span>
        </div>

        <div className={styles.listTopActions}>
          <div className={styles.providerSearch}>
            <TextInput
              placeholder={t("查找供应商")}
              value={providerQuery}
              onChange={(event) => setProviderQuery(event.target.value)}
            />
          </div>
          <Button size="small" onClick={() => navigate("/plugins")}>
            {t("扩展市场")}
          </Button>
          <Button size="small" variant="primary" disabled={cursorBusy} onClick={openNewProvider}>
            <Icon icon={addIcon} size="1em" />
            {t("添加供应商")}
          </Button>
        </div>
      </div>

      {filteredProviders.length > 0 && (
        <Card className={styles.providerTableCard}>
          {filteredProviders.map((provider) => {
            const host = displayHost(provider.base_url);
            const statusClass = !provider.enabled
              ? styles.statusDotDisabled
              : provider.has_secret
                ? styles.statusDotReady
                : styles.statusDotWarn;
            return (
              <div
                key={provider.id}
                role="button"
                tabIndex={0}
                className={`${styles.providerRow} ${!provider.enabled ? styles.providerRowDisabled : ""}`}
                onClick={() => openProvider(provider.id)}
                onKeyDown={(event) => {
                  if (event.key === "Enter" || event.key === " ") {
                    event.preventDefault();
                    openProvider(provider.id);
                  }
                }}
              >
                <ProviderIcon
                  icon={provider.icon}
                  baseUrl={provider.base_url}
                  name={provider.name}
                  size="md"
                  className={styles.providerRowIcon}
                />

                <div className={styles.providerRowMain}>
                  <div className={styles.providerRowName}>{provider.name}</div>
                  <div className={styles.providerRowMeta}>
                    <span className={styles.providerRowHost}>{host}</span>
                    <span aria-hidden="true">·</span>
                    <span>{t("{count} 个模型", { count: provider.models.length })}</span>
                  </div>
                </div>

                <div className={styles.providerRowRight}>
                  <span className={styles.providerRowStatus}>
                    <span className={`${styles.statusDot} ${statusClass}`} aria-hidden="true" />
                    <span>
                      {provider.type === "anthropic"
                        ? "Anthropic"
                        : provider.type === "gemini"
                          ? "Gemini"
                          : "OpenAI"}
                    </span>
                  </span>

                  <div
                    className={styles.providerRowSwitch}
                    onClick={(event) => event.stopPropagation()}
                    onKeyDown={(event) => event.stopPropagation()}
                  >
                    <Switch
                      checked={provider.enabled}
                      disabled={cursorBusy || togglingProviderId === provider.id}
                      label={t("启用供应商 {name}", { name: provider.name })}
                      onChange={(enabled) => void toggleProviderEnabled(provider, enabled)}
                    />
                  </div>

                  <Icon icon={chevronRightIcon} size="1.15em" className={styles.providerRowChevron} />
                </div>
              </div>
            );
          })}
        </Card>
      )}

      {filteredPlugins.length > 0 && (
        <div className={styles.pluginSection}>
          <div className={styles.sectionHeading}>{t("插件供应商")}</div>
          <Card className={styles.providerTableCard}>
            {filteredPlugins.map((plugin) => {
              const summary = summarizePlugin(plugin);
              const pluginEnabled = plugin.enabled ?? true;
              const statusClass = plugin.loadError || !pluginEnabled
                ? styles.statusDotDisabled
                : summary.configured
                  ? styles.statusDotReady
                  : styles.statusDotWarn;
              return (
                <div
                  key={plugin.id}
                  role="button"
                  tabIndex={0}
                  className={`${styles.providerRow} ${!pluginEnabled ? styles.providerRowDisabled : ""}`}
                  onClick={() => setView({ kind: "plugin", pluginId: plugin.id })}
                  onKeyDown={(event) => {
                    if (event.key === "Enter" || event.key === " ") {
                      event.preventDefault();
                      setView({ kind: "plugin", pluginId: plugin.id });
                    }
                  }}
                >
                  <div className={styles.providerPluginAvatar}>
                    <Icon src={plugin.icon} size="1.35em" />
                  </div>
                  <div className={styles.providerRowMain}>
                    <div className={styles.providerRowName}>{plugin.name}</div>
                    <div className={styles.providerRowMeta}>
                      <span>{t("{accounts} 个账号", { accounts: summary.accounts })}</span>
                      <span aria-hidden="true">·</span>
                      <span>
                        {t("已启用 {enabled} / {total} 模型", {
                          enabled: summary.enabledModels,
                          total: summary.totalModels,
                        })}
                      </span>
                    </div>
                  </div>
                  <div className={styles.providerRowRight}>
                    <span className={styles.providerRowStatus}>
                      <span className={`${styles.statusDot} ${statusClass}`} aria-hidden="true" />
                      <span>
                        {plugin.loadError
                          ? t("加载失败")
                          : !pluginEnabled
                            ? t("已停用")
                            : summary.configured
                              ? t("已就绪")
                              : t("待配置")}
                      </span>
                    </span>

                    <div
                      className={styles.providerRowSwitch}
                      onClick={(event) => event.stopPropagation()}
                      onKeyDown={(event) => event.stopPropagation()}
                    >
                      <Switch
                        checked={pluginEnabled}
                        disabled={cursorBusy || togglingPluginId === plugin.id}
                        label={t("启用供应商 {name}", { name: plugin.name })}
                        onChange={(enabled) => void togglePluginEnabled(plugin, enabled)}
                      />
                    </div>

                    <Icon icon={chevronRightIcon} size="1.15em" className={styles.providerRowChevron} />
                  </div>
                </div>
              );
            })}
          </Card>
        </div>
      )}

      {filteredProviders.length === 0 && filteredPlugins.length === 0 && (
        <Card className={styles.providerTableCard}>
          <div className={styles.modelsEmpty}>{t("没有匹配的供应商")}</div>
        </Card>
      )}
    </div>
  );

  const detailView = (
    <div className={styles.detailShell}>
      <div className={styles.detailHeader}>
        <div className={styles.breadcrumb}>
          <button type="button" className={styles.backLink} onClick={openList}>
            <Icon icon={chevronLeftIcon} size="1.1em" />
            <span>{t("供应商")}</span>
          </button>
          <span className={styles.breadcrumbSep}>/</span>
          <span className={styles.breadcrumbCurrent}>
            {view.kind === "new"
              ? draft?.form.name.trim() || t("新建供应商")
              : selectedProvider?.name ?? selectedPlugin?.name ?? ""}
          </span>
          {draftDirty && view.kind === "provider" && (
            <span className={styles.dirtyHint}>{t("有未保存修改")}</span>
          )}
        </div>

        <div className={styles.detailHeaderActions}>
          {view.kind === "new" && (
            <>
              <Button size="small" disabled={savingProvider} onClick={openList}>{t("取消")}</Button>
              <Button size="small" variant="primary" disabled={savingProvider} onClick={() => void saveProvider()}>
                {savingProvider ? t("保存中…") : t("创建供应商")}
              </Button>
            </>
          )}

          {selectedProvider && (
            <>
              <div className={styles.detailEnableSwitch}>
                <span>{selectedProvider.enabled ? t("已启用") : t("已停用")}</span>
                <Switch
                  checked={selectedProvider.enabled}
                  disabled={cursorBusy || togglingProviderId === selectedProvider.id}
                  label={t("启用供应商 {name}", { name: selectedProvider.name })}
                  onChange={(enabled) => void toggleProviderEnabled(selectedProvider, enabled)}
                />
              </div>
              <Button
                size="small"
                variant="danger"
                disabled={savingProvider}
                onClick={() => setDeletingProvider(selectedProvider)}
              >
                {t("删除供应商")}
              </Button>
              <Button
                size="small"
                variant="primary"
                disabled={savingProvider}
                onClick={() => void saveProvider()}
              >
                {savingProvider ? t("保存中…") : t("保存配置")}
              </Button>
            </>
          )}

          {selectedPlugin && (
            <>
              <div className={styles.detailEnableSwitch}>
                <span>{(selectedPlugin.enabled ?? true) ? t("已启用") : t("已停用")}</span>
                <Switch
                  checked={selectedPlugin.enabled ?? true}
                  disabled={cursorBusy || togglingPluginId === selectedPlugin.id}
                  label={t("启用供应商 {name}", { name: selectedPlugin.name })}
                  onChange={(enabled) => void togglePluginEnabled(selectedPlugin, enabled)}
                />
              </div>
              <Button size="small" onClick={() => navigate("/plugins")}>
                {t("管理扩展")}
              </Button>
            </>
          )}
        </div>
      </div>

      {view.kind === "new" && draft && (
        <>
          <Card className={styles.magpieImportCard}>
            <div className={styles.magpieImportContent}>
              <div>
                <strong>{t("从本机 Magpie 导入")}</strong>
                <p>{t("仅扫描 127.0.0.1；远程 Magpie 请手动填写地址和密钥。")}</p>
              </div>
              <Button
                size="small"
                variant="primary"
                disabled={savingProvider || importMagpieRequest.isPending}
                onClick={() => void importLocalMagpie()}
              >
                {importMagpieRequest.isPending
                  ? t("正在扫描并导入…")
                  : t("扫描并一键导入")}
              </Button>
            </div>
          </Card>
          <ProviderIconCard
            autoFetchKey="__new__"
            icon={draft.form.icon ?? ""}
            baseUrl={draft.form.base_url}
            name={draft.form.name}
            onChange={(icon) => updateDraft({ ...draft, form: { ...draft.form, icon } })}
          />
          <ProviderConnectionPanel
            draft={draft}
            isNew
            hasSecret={false}
            onChange={updateDraft}
          />
        </>
      )}

      {selectedProvider && draft && (
        <>
          <ProviderIconCard
            autoFetchKey={selectedProvider.id}
            icon={draft.form.icon ?? ""}
            baseUrl={draft.form.base_url}
            name={draft.form.name}
            onChange={(icon) => updateDraft({ ...draft, form: { ...draft.form, icon } })}
          />
          <ProviderConnectionPanel
            draft={draft}
            isNew={false}
            hasSecret={selectedProvider.has_secret}
            onChange={updateDraft}
          />
          <ProviderModelsPanel
            provider={selectedProvider}
            busy={cursorBusy || syncingModels}
            discovering={discoverProviderRequest.isPending}
            testingIds={testingIds}
            testResults={testResults}
            onSyncModels={syncModels}
            onDiscover={discoverProvider}
            onTestProviderModels={testSelectedProviderModels}
            onCancelProviderTests={cancelSelectedProviderTests}
            onOpenModelSettings={() => setModelSettingsOpen(true)}
          />
        </>
      )}

      {selectedPlugin && (
        <PluginProviderDetailView
          fallbackPlugin={selectedPlugin}
          testingIds={testingIds}
          testResults={testResults}
          onTestModel={testModel}
          onTestModelsBatch={testModelsBatch}
          onCancelModelsBatch={cancelModelsBatch}
        />
      )}
    </div>
  );

  const hasAnyCatalog = providers.length > 0 || plugins.length > 0;
  const pageBody = isListView
    ? (hasAnyCatalog ? listView : (
      <CursorModelProvider>
        <CursorModelGate busy={cursorBusy} onAdd={openNewProvider}>
          {listView}
        </CursorModelGate>
      </CursorModelProvider>
    ))
    : detailView;

  const content = (
    <CursorCaProvider>
      <CursorCaGate
        busy={cursorBusy || installingUserTrust}
        waitingForRefresh={waitingForCaRefresh}
        onInitialize={() => void initializeCa()}
        onRefresh={() => void refreshCa()}
        onInstallUserTrust={() => void installUserTrust()}
      >
        <div className={styles.page}>
          {pageBody}
        </div>
      </CursorCaGate>
    </CursorCaProvider>
  );

  return (
    <>
      {isListView && (
        <>
          <PageActions position="left">
            <div className={styles.takeoverActions}>
              <span className={styles.takeoverStatus}>{takeoverStatus}</span>
              <TooltipTrigger label={takeoverLabel}>
                <Switch
                  checked={cursorTakenOver}
                  disabled={cursorBusy || takeoverTransition || (!cursorTakenOver && !caReady)}
                  label={takeoverLabel}
                  onChange={(enabled) => {
                    if (enabled) void toggleTakeover(true);
                    else setConfirmDisableTakeover(true);
                  }}
                />
              </TooltipTrigger>
            </div>
          </PageActions>
          <PageActions>
            <TooltipTrigger label={caReady ? t("添加供应商") : t("请先初始化 CA")}>
              <button
                className={controls.iconButton}
                aria-label={t("添加供应商")}
                disabled={!caReady || cursorBusy}
                onClick={openNewProvider}
              >
                <Icon icon={addIcon} size="1.1em" />
              </button>
            </TooltipTrigger>
          </PageActions>
        </>
      )}
      <PageContent
        title={isListView ? "Cursor" : undefined}
        sections={[{ key: "providers-page", estimatedHeight: caReady ? 680 : 250, content }]}
      />
      <ConfirmDialog
        open={confirmDisableTakeover}
        title={t("关闭接管Cursor？")}
        cancelLabel={t("取消")}
        confirmLabel={t("关闭接管")}
        onCancel={() => setConfirmDisableTakeover(false)}
        onConfirm={() => {
          setConfirmDisableTakeover(false);
          void toggleTakeover(false);
        }}
      >
        <p>{t("关闭后会恢复接管前的 Cursor 代理配置。登录官方账号通常无需关闭接管，BYOK 与官方模型可同时使用。确定关闭接管并恢复原有代理设置吗？")}</p>
      </ConfirmDialog>
      <ConfirmDialog
        open={restartPrompt !== null}
        busy={restartCursorRequest.isPending}
        title={restartPrompt === "enabled" ? t("接管已开启，是否重启 Cursor？") : t("接管已关闭，是否重启 Cursor？")}
        cancelLabel={t("稍后手动重启")}
        confirmLabel={restartCursorRequest.isPending ? t("正在重启…") : t("立即重启")}
        onCancel={() => {
          if (!restartCursorRequest.isPending) setRestartPrompt(null);
        }}
        onConfirm={() => void confirmRestartCursor()}
      >
        <p>{t("代理配置已更新，立即重启 Cursor 可使新配置马上生效；你也可以稍后手动重启。")}</p>
      </ConfirmDialog>
      <ConfirmDialog
        open={caCommand !== null}
        busy={initializeCaRequest.isPending}
        title={t("手动安装本地 CA")}
        cancelLabel={t("关闭")}
        confirmLabel={initializeCaRequest.isPending ? t("等待系统授权…") : t("重试系统授权")}
        onCancel={finishCaCommand}
        onConfirm={() => void initializeCa()}
      >
        <div className={styles.editor}>
          <strong>{t("系统授权未完成，可重试或改用终端手动安装")}</strong>
          <span>{t("你可以点击“重试系统授权”再次唤起系统弹窗，或复制下方命令到终端执行；安装完成后本窗口会自动检测并生效。")}</span>
          <pre className={styles.command}>{caCommand}</pre>
          <div>
            <Button size="small" onClick={() => void copyCaCommand()}>
              {caCopied ? t("已复制命令") : t("复制安装命令")}
            </Button>
          </div>
        </div>
      </ConfirmDialog>
      <ConfirmDialog
        open={deletingProvider !== null}
        title={t("删除供应商")}
        cancelLabel={t("取消")}
        confirmLabel={t("删除")}
        onCancel={() => setDeletingProvider(null)}
        onConfirm={() => void confirmDeleteProvider()}
      >
        <p>
          {t("确定删除供应商「{name}」及其下全部 {count} 个已启用模型吗？", {
            name: deletingProvider?.name ?? "",
            count: deletingProvider?.models.length ?? 0,
          })}
        </p>
      </ConfirmDialog>
      <ProviderModelSettingsModal
        open={modelSettingsOpen}
        provider={selectedProvider}
        saving={updateModelRequest.isPending}
        onClose={() => setModelSettingsOpen(false)}
        onSaveModel={saveModelOverrides}
        onTestModel={(model) => void testModel({ id: model.id, display_name: model.display_name })}
      />
    </>
  );
}

function summarizePlugin(plugin: PluginDescriptor) {
  const accounts = plugin.resources.reduce((sum, resource) => sum + resource.resources.length, 0);
  const totalModels = plugin.providers.reduce((sum, provider) => sum + provider.models.length, 0);
  const enabledModels = plugin.providers.reduce(
    (sum, provider) => sum + provider.models.filter((model) => model.enabled).length,
    0,
  );
  const configured = plugin.providers.some((provider) => provider.configured);
  return { accounts, totalModels, enabledModels, configured };
}

function displayHost(baseUrl: string): string {
  try {
    return new URL(baseUrl).host || baseUrl;
  } catch {
    return baseUrl;
  }
}

function buildProviderInput(draft: ProviderDraft, isEditing: boolean) {
  const name = draft.form.name.trim();
  const base_url = draft.form.base_url.trim();
  const api_key = draft.form.api_key?.trim();
  if (!name || !base_url || (!isEditing && !api_key)) {
    throw new Error(t("供应商名称、服务器地址和 API Key 不能为空"));
  }
  return {
    ...draft.form,
    name,
    icon: draft.form.icon?.trim() ?? "",
    base_url,
    api_key: api_key ? api_key : isEditing ? undefined : "",
    openai_extra_params: parseObject(draft.openAIExtraParamsText, t("OpenAI 额外参数")),
    custom_headers: parseHeaders(draft.customHeadersText),
    anthropic_extra_params: parseObject(draft.anthropicExtraParamsText, t("Anthropic 额外参数")),
  };
}

function parseHeaders(text: string): Record<string, string> {
  const parsed = parseObject(text, t("自定义 Headers"));
  if (Object.values(parsed).some((value) => typeof value !== "string")) {
    throw new Error(t("自定义 Headers 的值必须都是字符串"));
  }
  return parsed as Record<string, string>;
}

function parseObject(text: string, label: string): Record<string, unknown> {
  let parsed: unknown;
  try {
    parsed = JSON.parse(text || "{}");
  } catch {
    throw new Error(t("{label} 必须是有效 JSON", { label }));
  }
  if (!parsed || Array.isArray(parsed) || typeof parsed !== "object") {
    throw new Error(t("{label} 必须是 JSON 对象", { label }));
  }
  return parsed as Record<string, unknown>;
}

async function fetchFaviconBestEffort(baseUrl: string): Promise<string | null> {
  try {
    const url = new URL(baseUrl.trim());
    if (url.protocol !== "http:" && url.protocol !== "https:") return null;
    if (!url.hostname || (url.hostname !== "localhost" && !url.hostname.includes("."))) return null;
    const result = await Promise.race([
      controlApi.providersFetchFavicon({ base_url: url.origin }),
      new Promise<null>((resolve) => window.setTimeout(() => resolve(null), 2500)),
    ]);
    return result?.icon || null;
  } catch {
    return null;
  }
}

function errorText(cause: unknown) {
  return cause instanceof Error ? cause.message : String(cause);
}
