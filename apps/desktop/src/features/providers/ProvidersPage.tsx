import { delegatesToAgent, isAgent } from "./agents/plugin";
import { useDraftGuard, usePageTab, useDestination, useReturnState } from "../../routes/useDestination";
import { Tabs } from "../../ui/Tabs";
import { localChat } from "./presets";
import { usePageData } from "../../shell/ConnectionProvider";
import { RoutePlaceholder } from "../../shell/RoutePlaceholder";
import { harnessRoutes, useHarnessClientList } from "../../shared/harnessClients";
import { useEffect, useMemo, useRef, useState } from "react";
import { modelRows } from "../models/catalog";
import { useLocation, useNavigate, useSearchParams } from "react-router-dom";
import { ProviderDraftReview, ordinaryFields, providerDrafts, persistProvider } from "./ProviderDraftReview";
import { useApiScope } from "../../app/ApiScope";
import { useConnection } from "../../shell/ConnectionProvider";
import { controlApi } from "../../api/client";
import type {
  HarnessClient,
  PluginDescriptor,
  PluginSettingsRequest,
  ProviderModelInput,
  ProviderModelUpdateInput,
} from "../../api/generated";
import { useModelTests } from "../models/useModelTests";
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
import { useRoutingGroups } from "../../api/routingGroups";
import { groupPage } from "../../routes/destinations";
import { TextInput } from "../../ui/FormControls";
import { Icon } from "../../ui/Icon";
import { SegmentedGroup } from "../../ui/SegmentedGroup";
import { Modal } from "../../ui/Modal";
import { record, safeProvider, safeModel } from "../history/journal";
import { Switch } from "../../ui/Switch";
import { addIcon, chevronLeftIcon } from "../../ui/icons";
import { useMessage } from "../../ui/message";

import { ProviderList } from "./ProviderList";
import { effectiveModelClients, normalizeHarnessClients } from "../../shared/utils/modelClients";
import styles from "./ProvidersPage.module.scss";
import {
  draftFromProvider,
  emptyProviderDraft,
  ProviderConnectionPanel,
  ProviderAdvancedFields,
  type ProviderDraft,
} from "./ProviderConnectionPanel";
import { ProviderIconCard } from "./ProviderIconPicker";
import { ModelSettingsModal } from "../models/ModelSettingsModal";
import { ProviderModelsPanel } from "./ProviderModelsPanel";
import { PluginProviderDetailView } from "./PluginProviderDetailView";

type ClientFilter = "all" | "cursor" | "codex" | "claude";
type ClaudeSubFilter = "all" | "claude_code" | "claude_desktop";

function matchesClientFilter(
  clients: readonly HarnessClient[],
  filter: ClientFilter,
  claudeSub: ClaudeSubFilter,
): boolean {
  if (filter === "all") return true;
  if (filter === "cursor" || filter === "codex") return clients.includes(filter);
  if (claudeSub === "all") {
    return clients.includes("claude_code") || clients.includes("claude_desktop");
  }
  return clients.includes(claudeSub);
}

type View =
  { kind: "list" } | { kind: "provider"; id: string } | { kind: "new" } | { kind: "plugin"; pluginId: string };

export function ProvidersPage() {
  const catalog = useProviderCatalog();
  usePageData("providers", !!catalog.data);
  const { data: plugins = [], isPending: loadingPlugins } = usePlugins();
  const refreshPlugin = useRefreshPlugin();
  const createProviderRequest = useCreateProvider();
  const updateProviderRequest = useUpdateProvider();
  const deleteProviderRequest = useDeleteProvider();
  const importMagpieRequest = useImportMagpie();
  const discoverProviderRequest = useDiscoverProviderModels();
  const syncModelsRequest = useSyncProviderModels();
  const updateModelRequest = useUpdateProviderModel();

  const providers = catalog.providers;
  const clientList = useHarnessClientList();
  const cursorDisplayName = clientList.find((item) => item.id === "cursor")?.label ?? "Cursor";
  const revision = catalog.revision;
  const navigate = useNavigate();
  const go = useDestination();
  const [searchParams, setSearchParams] = useSearchParams();
  const message = useMessage();
  const { locale } = useI18n();

  const setup = clientList.find((client) => client.id === searchParams.get("setup"));
  const { state } = useLocation();
  const setupReady = !!setup && modelRows(providers, plugins, [], setup.id).some((m) => !m.image && !m.issue);
  useEffect(() => {
    if (!state?.onboarding || !setup || !catalog.data || loadingPlugins) return;
    if (setupReady) navigate(harnessRoutes[setup.id], { replace: true });
    else setSearchParams(searchParams, { replace: true, state: null });
  }, [state, setup, catalog.data, loadingPlugins, setupReady, navigate, setSearchParams, searchParams]);
  const [tab, setTab] = usePageTab();
  const view = useMemo<View>(() => {
    const pluginId = searchParams.get("plugin"),
      id = searchParams.get("provider");
    if (pluginId) return { kind: "plugin", pluginId };
    if (id) return { kind: "provider", id };
    return searchParams.has("new") ? { kind: "new" } : { kind: "list" };
  }, [searchParams]);
  const setView = (next: View, replace = false) => {
    const params = new URLSearchParams();
    if (setup) params.set("setup", setup.id);
    if (next.kind === "plugin") params.set("plugin", next.pluginId);
    if (next.kind === "provider") {
      params.set("provider", next.id);
      if (replace) params.set("tab", "models");
    }
    if (next.kind === "new") params.set("new", "1");
    setSearchParams(params, { replace: replace || !!state?.from, state });
  };
  const [providerQuery, setProviderQuery] = useReturnState("query", "");
  const [clientFilter, setClientFilter] = useReturnState<ClientFilter>("client", () => {
    if (!setup) return "all";
    if (setup.id === "claude_code" || setup.id === "claude_desktop") return "claude";
    return setup.id;
  });
  const [claudeSubFilter, setClaudeSubFilter] = useReturnState<ClaudeSubFilter>("claude", () =>
    setup?.id === "claude_code" || setup?.id === "claude_desktop" ? setup.id : "all",
  );
  const [draft, setDraft] = useState<ProviderDraft | null>(null);
  const [draftDirty, setDraftDirty] = useState(false);
  const [togglingProviderId, setTogglingProviderId] = useState<string | null>(null);
  const [togglingPluginId, setTogglingPluginId] = useState<string | null>(null);
  const [deletingProvider, setDeletingProvider] = useState<Provider | null>(null);
  const references = useRoutingGroups();
  const deletingModels = new Set(deletingProvider?.models.map((m) => m.id));
  const related =
    references.data?.items.filter((g) => g.members.some((m) => deletingModels.has(m.model_id))) ?? [];
  const cannotDelete = !references.data || references.isError || related.length > 0;
  const [modelSettingsOpen, setModelSettingsOpen] = useState(false);
  const { testingIds, testResults, testModel, testModelsBatch, cancelModelsBatch } = useModelTests();
  const submitting =
    createProviderRequest.isPending || updateProviderRequest.isPending || importMagpieRequest.isPending;
  const switchView = (next: View) => setView(next);
  const isListView = view.kind === "list";
  useHidePageActions(!isListView);

  const selectedProvider =
    view.kind === "provider" ? (providers.find((item) => item.id === view.id) ?? null) : null;
  const selectedPlugin =
    view.kind === "plugin" ? (plugins.find((item) => item.id === view.pluginId) ?? null) : null;

  const filteredProviders = useMemo(() => {
    const needle = providerQuery.trim().toLocaleLowerCase();
    return providers.filter((provider) => {
      if (clientFilter !== "all") {
        const providerClients = normalizeHarnessClients(provider.enabled_clients);
        if (!matchesClientFilter(providerClients, clientFilter, claudeSubFilter)) return false;
        if (
          provider.models.length > 0 &&
          !provider.models.some((model) =>
            matchesClientFilter(
              effectiveModelClients(providerClients, model.visible_clients),
              clientFilter,
              claudeSubFilter,
            ),
          )
        ) {
          return false;
        }
      }
      if (!needle) return true;
      return (
        provider.name.toLocaleLowerCase().includes(needle) ||
        provider.base_url.toLocaleLowerCase().includes(needle) ||
        provider.models.some(
          (model) =>
            model.model_id.toLocaleLowerCase().includes(needle) ||
            model.display_name.toLocaleLowerCase().includes(needle),
        )
      );
    });
  }, [claudeSubFilter, clientFilter, providerQuery, providers]);

  const filteredPlugins = useMemo(() => {
    const needle = providerQuery.trim().toLocaleLowerCase();
    return plugins.filter((plugin) => {
      if (clientFilter !== "all") {
        if (isAgent(plugin)) {
          if (clientFilter !== "cursor" || !(plugin.cursorAcp || delegatesToAgent(plugin))) return false;
        } else if (!matchesClientFilter(normalizeHarnessClients(plugin.enabledClients), clientFilter, claudeSubFilter)) {
          return false;
        }
      }
      if (!needle) return true;
      return (
        plugin.name.toLocaleLowerCase().includes(needle) ||
        (plugin.defaultName ?? "").toLocaleLowerCase().includes(needle) ||
        plugin.id.toLocaleLowerCase().includes(needle) ||
        plugin.providers.some(
          (provider) =>
            pluginText(provider.displayName, locale).toLocaleLowerCase().includes(needle) ||
            provider.id.toLocaleLowerCase().includes(needle) ||
            provider.models.some(
              (model) =>
                model.modelId.toLocaleLowerCase().includes(needle) ||
                model.displayName.toLocaleLowerCase().includes(needle),
            ),
        )
      );
    });
  }, [claudeSubFilter, clientFilter, locale, plugins, providerQuery]);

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

  const scope = useApiScope(),
    connected = useConnection().kind === "ready";
  const id = selectedProvider?.id ?? "new";
  const [drafts, refreshDrafts] = useState(providerDrafts);
  const release = useDraftGuard(
    draftDirty || submitting,
    submitting ? "busy" : "object",
    drafts[id] ? () => discard(id) : undefined,
  );
  const discard = (target: string) => {
    persistProvider(target);
    refreshDrafts(providerDrafts());
  };
  const editRevision = useRef(revision);
  const initial = useRef(ordinaryFields(emptyProviderDraft()));
  const updateDraft = (next: ProviderDraft) => {
    if (!draftDirty) {
      editRevision.current = revision;
      initial.current = ordinaryFields(draft ?? emptyProviderDraft());
    }
    const edited = ordinaryFields(next);
    if (JSON.stringify(edited) !== JSON.stringify(initial.current)) {
      if (!persistProvider(id, { scope, original: initial.current, edited })) message(t("无法保存草稿"));
    } else persistProvider(id);
    refreshDrafts(providerDrafts());
    setDraft(next);
    setDraftDirty(true);
  };

  const saveProvider = async (quiet = false): Promise<Provider | null> => {
    if (!draft) return null;
    if (!connected) {
      message(t("草稿已保留，重新连接后请核对并保存"));
      return null;
    }
    try {
      const isNew = view.kind === "new";
      const parsed = buildProviderInput(draft, !isNew);
      if (isNew) {
        if (!parsed.icon && parsed.base_url) {
          const autoIcon = await fetchFaviconBestEffort(parsed.base_url);
          if (autoIcon) parsed.icon = autoIcon;
        }
        const list = await createProviderRequest.mutateAsync(parsed);
        discard("new");
        const created =
          list.items.find((item) => !providers.some((old) => old.id === item.id)) ??
          list.items[list.items.length - 1] ??
          null;
        if (created) {
          void record(created.name + " · " + t("供应商已创建"));
          loadedProviderRef.current = created.id;
          release();
          setView({ kind: "provider", id: created.id }, true);
          setDraft(draftFromProvider(created));
        }
        setDraftDirty(false);
        if (!quiet) message(t("供应商已创建"));
        return created;
      }
      if (selectedProvider) {
        const updated = await updateProviderRequest.mutateAsync({
          id: selectedProvider.id,
          revision: draftDirty ? editRevision.current : revision,
          provider: parsed,
        });
        discard(selectedProvider.id);
        void record(updated.name + " · " + t("供应商配置已保存"));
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
      release();
      setView({ kind: "provider", id: imported.id }, true);
      message(
        t("已从本机 Magpie 导入 {count} 个聊天模型", {
          count: imported.models.length,
        }),
      );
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
          enabled_clients: normalizeHarnessClients(provider.enabled_clients),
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
      void record(updated.name + " · " + (updated.enabled ? t("已启用") : t("已停用")));
      if (selectedProvider?.id === updated.id && draft) {
        setDraft((current) =>
          current && loadedProviderRef.current === updated.id
            ? { ...current, form: { ...current.form, enabled: updated.enabled } }
            : current,
        );
      }
    } catch (cause) {
      message(errorText(cause), { duration: 5000 });
    } finally {
      setTogglingProviderId(null);
    }
  };

  const updatePlugin = async (plugin: PluginDescriptor, patch: PluginSettingsRequest) => {
    if (togglingPluginId) return;
    setTogglingPluginId(plugin.id);
    try {
      await controlApi.pluginsUpdateSettings(plugin.id, patch);
      await refreshPlugin(plugin.id, { includeCatalog: true });
    } catch (cause) {
      message(errorText(cause), { duration: 5000 });
    } finally {
      setTogglingPluginId(null);
    }
  };

  const togglePluginEnabled = (plugin: PluginDescriptor, enabled: boolean) => updatePlugin(plugin, { enabled });

  const confirmDeleteProvider = async () => {
    if (!deletingProvider || cannotDelete) return;
    const target = deletingProvider;
    try {
      const snapshot = safeProvider(target);
      await deleteProviderRequest.mutateAsync({ id: target.id, revision });
      discard(target.id);
      void record(target.name + " · " + t("删除供应商"), {
        kind: "deleted-provider",
        id: target.id,
        value: snapshot,
      });
      setDeletingProvider(null);
      if (!isListView) {
        release();
        setDraftDirty(false);
        loadedProviderRef.current = null;
        setView({ kind: "list" }, true);
      }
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
      const removed = selectedProvider.models
        .filter((m) => !models.some((next) => next.model_id === m.model_id))
        .map(safeModel);
      await syncModelsRequest.mutateAsync({
        id: selectedProvider.id,
        revision,
        models,
      });
      const added = models.filter((m) => !selectedProvider.models.some((old) => old.model_id === m.model_id));
      const summary = (action: string, items: ProviderModelInput[]) =>
        [selectedProvider.name, action, items.length === 1 ? items[0].model_id : items.length].join(" · ");
      if (added.length) void record(summary(t("添加模型"), added));
      if (removed.length)
        void record(summary(t("删除模型"), removed), {
          kind: "deleted-models",
          provider: selectedProvider.id,
          models: removed,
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

  const testSelectedProviderModels = async () => {
    if (!selectedProvider) return;
    await testModelsBatch(
      selectedProvider.models
        .filter((m) => !m.image_generation)
        .map((m) => ({ id: m.id, display_name: m.display_name })),
    );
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
        <div style={{ display: "inline-flex", alignItems: "center", flexWrap: "wrap", gap: 8 }}>
          <SegmentedGroup ariaLabel={t("按客户端筛选供应商")}>
            <button type="button" aria-pressed={clientFilter === "all"} onClick={() => setClientFilter("all")}>
              {t("全部")}
            </button>
            <button
              type="button"
              aria-pressed={clientFilter === "cursor"}
              onClick={() => setClientFilter("cursor")}
            >
              {clientList.find((item) => item.id === "cursor")?.shortLabel ?? "Cursor"}
            </button>
            <button type="button" aria-pressed={clientFilter === "codex"} onClick={() => setClientFilter("codex")}>
              Codex
            </button>
            <button
              type="button"
              aria-pressed={clientFilter === "claude"}
              onClick={() => setClientFilter("claude")}
            >
              Claude
            </button>
          </SegmentedGroup>

          {clientFilter === "claude" && (
            <SegmentedGroup ariaLabel={t("按 Claude 客户端筛选")}>
              <button
                type="button"
                aria-pressed={claudeSubFilter === "all"}
                onClick={() => setClaudeSubFilter("all")}
              >
                {t("全部")}
              </button>
              <button
                type="button"
                aria-pressed={claudeSubFilter === "claude_code"}
                onClick={() => setClaudeSubFilter("claude_code")}
              >
                Code
              </button>
              <button
                type="button"
                aria-pressed={claudeSubFilter === "claude_desktop"}
                onClick={() => setClaudeSubFilter("claude_desktop")}
              >
                Desktop
              </button>
            </SegmentedGroup>
          )}
        </div>

        <div className={styles.listTopActions}>
          <div className={styles.providerSearch}>
            <TextInput
              placeholder={t("查找供应商")}
              value={providerQuery}
              onChange={(event) => setProviderQuery(event.target.value)}
            />
          </div>
        </div>
      </div>

      <ProviderList
        filteredProviders={filteredProviders}
        filteredPlugins={filteredPlugins}
        openProvider={openProvider}
        requestDelete={setDeletingProvider}
        openPlugin={(pluginId) => setView({ kind: "plugin", pluginId })}
        togglingProviderId={togglingProviderId}
        togglingPluginId={togglingPluginId}
        toggleProviderEnabled={toggleProviderEnabled}
        togglePluginEnabled={togglePluginEnabled}
      />
    </div>
  );

  const missing =
    (view.kind === "provider" && !!catalog.data && !selectedProvider) ||
    (view.kind === "plugin" && !loadingPlugins && !selectedPlugin);
  const detailHeader = (
    <div className={styles.detailHeader}>
      <div className={styles.breadcrumb}>
        <button type="button" className={styles.backLink} onClick={() => switchView({ kind: "list" })}>
          <Icon icon={chevronLeftIcon} size="1.1em" />
          <span>{t("供应商")}</span>
        </button>
        <span className={styles.breadcrumbSep}>/</span>
        <span className={styles.breadcrumbCurrent} title={selectedProvider?.name ?? selectedPlugin?.name}>
          {view.kind === "new"
            ? draft?.form.name.trim() || t("新建供应商")
            : (selectedProvider?.name ?? selectedPlugin?.name ?? "")}
        </span>
        {draftDirty && view.kind === "provider" && <span className={styles.dirtyHint}>{t("有未保存修改")}</span>}
      </div>

      <div className={styles.detailHeaderActions}>
        {view.kind === "new" && tab !== "plugins" && (
          <>
            <Button size="small" disabled={savingProvider} onClick={() => switchView({ kind: "list" })}>
              {t("取消")}
            </Button>
            <Button size="small" variant="primary" disabled={savingProvider} onClick={() => void saveProvider()}>
              {savingProvider ? t("保存中…") : t("创建供应商")}
            </Button>
          </>
        )}

        {setup && (selectedProvider || selectedPlugin) && setupReady && (
          <Button size="small" disabled={draftDirty} onClick={() => navigate(harnessRoutes[setup.id])}>
            {t("配置 {client}", { client: setup.label })}
          </Button>
        )}
        {selectedProvider && (
          <>
            <Button
              size="small"
              disabled={draftDirty}
              onClick={() => navigate("/discovery?provider=" + encodeURIComponent(selectedProvider.id))}
            >
              {t("新模型")}
            </Button>
            <Button
              size="small"
              variant="danger"
              disabled={savingProvider || deleteProviderRequest.isPending}
              onClick={() => setDeletingProvider(selectedProvider)}
            >
              {t("删除供应商")}
            </Button>
            <div className={styles.detailEnableSwitch}>
              <span>{selectedProvider.enabled ? t("已启用") : t("已停用")}</span>
              <Switch
                checked={selectedProvider.enabled}
                disabled={togglingProviderId === selectedProvider.id}
                label={t("启用供应商 {name}", { name: selectedProvider.name })}
                onChange={(enabled) => void toggleProviderEnabled(selectedProvider, enabled)}
              />
            </div>
            <Button size="small" variant="primary" disabled={savingProvider} onClick={() => void saveProvider()}>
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
                disabled={togglingPluginId === selectedPlugin.id}
                label={t("启用供应商 {name}", { name: selectedPlugin.name })}
                onChange={(enabled) => void togglePluginEnabled(selectedPlugin, enabled)}
              />
            </div>
            <Button size="small" onClick={() => navigate("/plugins")}>
              {t("插件管理")}
            </Button>
          </>
        )}
      </div>
    </div>
  );

  const detailView = (
    <div className={styles.detailShell}>
      {draft && !draftDirty && drafts[id] && (
        <ProviderDraftReview
          key={id + revision}
          value={drafts[id]}
          scope={scope}
          current={draft}
          onApply={updateDraft}
          onDiscard={() => discard(id)}
        />
      )}
      {selectedProvider && draftDirty && editRevision.current !== revision && (
        <div role="alert">
          {t("配置已变更，重新加载会放弃当前修改。")}
          <Button
            variant="link"
            onClick={() => {
              discard(selectedProvider.id);
              setDraft(draftFromProvider(selectedProvider));
              setDraftDirty(false);
            }}
          >
            {t("重新加载")}
          </Button>
        </div>
      )}
      {missing && <span role="alert">{t("供应商已不可用")}</span>}
      {view.kind === "new" && draft && (
        <Tabs
          value={tab}
          onChange={setTab}
          items={[
            {
              value: "connection",
              label: t("接口凭据"),
              keepMounted: true,
              content: (
                <div className={styles.detailShell}>
                  <ProviderConnectionPanel draft={draft} isNew hasSecret={false} onChange={updateDraft} />
                  <div data-focus="magpie">
                    <Card className={styles.magpieImportCard}>
                      <div className={styles.magpieImportContent}>
                        <div>
                          <strong>{t("从本机 Magpie 导入")}</strong>
                          <p>{t("仅扫描 127.0.0.1；远程 Magpie 请手动填写地址和密钥。")}</p>
                        </div>
                        <Button
                          size="small"
                          variant="secondary"
                          disabled={savingProvider || importMagpieRequest.isPending || draftDirty}
                          onClick={() => void importLocalMagpie()}
                        >
                          {importMagpieRequest.isPending ? t("正在扫描并导入…") : t("扫描并一键导入")}
                        </Button>
                      </div>
                    </Card>
                  </div>
                  <ProviderIconCard
                    autoFetchKey="__new__"
                    icon={draft.form.icon ?? ""}
                    baseUrl={draft.form.base_url}
                    name={draft.form.name}
                    onChange={(icon) => updateDraft({ ...draft, form: { ...draft.form, icon } })}
                  />
                </div>
              ),
            },
            {
              value: "plugins",
              label: t("插件账号"),
              content: (
                <div className={styles.detailShell}>
                  {plugins.map((plugin) => (
                    <Button
                      key={plugin.id}
                      variant="link"
                      onClick={() => switchView({ kind: "plugin", pluginId: plugin.id })}
                    >
                      {plugin.customName || plugin.name} ›
                    </Button>
                  ))}
                  <Button variant="link" onClick={() => go("/plugins?tab=marketplace")}>
                    {t("插件市场")} ›
                  </Button>
                </div>
              ),
            },
          ]}
        />
      )}

      {selectedProvider && draft && (
        <Tabs
          key={selectedProvider.id}
          value={tab}
          onChange={setTab}
          items={[
            {
              value: "connection",
              label: t("连接配置"),
              keepMounted: true,
              content: (
                <div className={styles.detailShell}>
                  <ProviderConnectionPanel
                    draft={draft}
                    isNew={false}
                    hasSecret={selectedProvider.has_secret}
                    savedId={selectedProvider.id}
                    dirty={draftDirty}
                    onChange={updateDraft}
                  />
                  <ProviderIconCard
                    autoFetchKey={selectedProvider.id}
                    icon={draft.form.icon ?? ""}
                    baseUrl={draft.form.base_url}
                    name={draft.form.name}
                    onChange={(icon) => updateDraft({ ...draft, form: { ...draft.form, icon } })}
                  />
                </div>
              ),
            },
            {
              value: "models",
              label: t("模型管理"),
              keepMounted: true,
              content: (
                <ProviderModelsPanel
                  key={selectedProvider.id}
                  provider={selectedProvider}
                  busy={syncingModels}
                  discovering={discoverProviderRequest.isPending}
                  testingIds={testingIds}
                  testResults={testResults}
                  onSyncModels={syncModels}
                  onDiscover={discoverProvider}
                  onTestProviderModels={testSelectedProviderModels}
                  onCancelProviderTests={cancelSelectedProviderTests}
                  onOpenModelSettings={() => setModelSettingsOpen(true)}
                />
              ),
            },
            {
              value: "advanced",
              label: t("高级设置"),
              content: (
                <div className={styles.detailShell}>
                  <Card className={styles.panelBody}>
                    <ProviderAdvancedFields draft={draft} onChange={updateDraft} />
                  </Card>
                </div>
              ),
            },
          ]}
        />
      )}

      {selectedPlugin && (
        <PluginProviderDetailView
          key={selectedPlugin.id}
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
  const content = hasAnyCatalog ? (
    listView
  ) : (
    <div className={styles.gate}>
      <strong>{t("尚未配置任何供应商")}</strong>
      <span>
        {t("添加供应商并勾选需要启用的模型后，可统一分发给 {client}、Codex 与 Claude Code 使用。", {
          client: cursorDisplayName,
        })}
      </span>
    </div>
  );

  if (!catalog.data)
    return <RoutePlaceholder retry={catalog.isError ? () => void catalog.refetch() : undefined} />;

  return (
    <>
      {isListView && Object.entries(drafts).length > 0 && (
        <PageActions position="left">
          {Object.entries(drafts).map(([key, d]) => (
            <Button key={key} size="small" onClick={() => (key === "new" ? openNewProvider() : openProvider(key))}>
              {t("继续编辑")} · {d.edited.name || t("新建供应商")}
            </Button>
          ))}
        </PageActions>
      )}
      {setup && isListView && setupReady && (
        <PageActions position="left">
          <Button size="small" onClick={() => navigate(harnessRoutes[setup.id])}>
            {t("配置 {client}", { client: setup.label })}
          </Button>
        </PageActions>
      )}
      {isListView && (
        <PageActions>
          <Button size="small" variant="primary" onClick={openNewProvider}>
            <Icon icon={addIcon} size="1em" />
            {t("添加供应商")}
          </Button>
        </PageActions>
      )}
      <PageContent title={t("供应商")} sections={[{ key: "providers-page", estimatedHeight: 680, content }]} />
      {!isListView && (
        <Modal
          open
          side
          customFooter
          title={selectedProvider?.name ?? selectedPlugin?.name ?? t("添加供应商")}
          header={detailHeader}
          onClose={() => switchView({ kind: "list" })}
          busy={savingProvider}
        >
          {detailView}
        </Modal>
      )}
      <Modal
        open={deletingProvider !== null}
        role="alertdialog"
        title={t("删除供应商")}
        busy={deleteProviderRequest.isPending}
        closeLabel={t("取消")}
        submitLabel={t("删除")}
        submitDisabled={cannotDelete}
        onClose={() => setDeletingProvider(null)}
        onSubmit={() => void confirmDeleteProvider()}
      >
        <p>
          {t("确定删除供应商「{name}」及其下全部 {count} 个已启用模型吗？", {
            name: deletingProvider?.name ?? "",
            count: deletingProvider?.models.length ?? 0,
          })}
        </p>
        <p>{deletingProvider?.models.map((m) => m.display_name || m.model_id).join(" · ")}</p>
        {references.isError ? (
          <Button onClick={() => void references.refetch()}>{t("重试")}</Button>
        ) : !references.data ? (
          <p>{t("正在检查")}</p>
        ) : related.length ? (
          <>
            <p>{t("请先从以下路由组移除此供应商的模型")}</p>
            {related.map((g) => (
              <Button
                key={g.id}
                variant="link"
                onClick={() => {
                  setDeletingProvider(null);
                  navigate(groupPage(g.id));
                }}
              >
                {g.name}
              </Button>
            ))}
          </>
        ) : (
          <p>{t("回收站仅保留基础配置。恢复后请重新填写地址、密钥和请求头。")}</p>
        )}
      </Modal>
      <ModelSettingsModal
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

function buildProviderInput(draft: ProviderDraft, isEditing: boolean) {
  const name = draft.form.name.trim();
  const base_url = draft.form.base_url.trim();
  const api_key = draft.form.api_key?.trim();
  if (!name || !base_url || ((!isEditing || draft.form.clear_credential) && !api_key && !localChat(draft.form))) {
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
