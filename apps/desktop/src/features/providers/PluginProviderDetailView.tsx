import { useAccountDisplayMode } from "../../app/preferences";
import { maskAccountDisplay } from "../../ui/accountMask";
import { AgentPanel } from "./agents/AgentPanel";
import { AgentModelsPanel } from "./agents/AgentModelsPanel";
import { AntigravityAccounts } from "./agents/AntigravityAccounts";
import { delegatesToAgent, isAgent } from "./agents/plugin";
import { Tabs } from "../../ui/Tabs";
import { useDraftGuard, usePageTab } from "../../routes/useDestination";
import { useEffect, useMemo, useState } from "react";
import { controlApi } from "../../api/client";
import type {
  HarnessClient,
  PluginDescriptor,
  PluginModelDescriptor,
  PluginModelEnabledRequest,
  PluginProviderDescriptor,
  PluginResourceAction,
  PluginResourceActionCard,
  PluginResourceActionResult,
  PluginResourceDescriptor,
  PluginResourceSettingsRequest,
  PluginResourceView,
} from "../../api/generated";
import { pluginText, usePlugin, usePluginBrowsers, useRefreshPlugin } from "../../api/plugins";
import { useI18n } from "../../i18n/store";
import { Button } from "../../ui/Button";
import { Card } from "../../ui/Card";
import { FormField, TextInput } from "../../ui/FormControls";
import { Select } from "../../ui/Select";
import { useMessage } from "../../ui/message";
import { normalizeHarnessClients } from "../../shared/utils/modelClients";
import { ClientTargetPicker } from "./ClientTargetPicker";
import type { ModelTestState } from "../models/ModelTestResult";
import { AccountPoolSection } from "./accounts/AccountPoolSection";
import { ResourceActionModal } from "./accounts/ResourceActionModal";
import { ModelSettingsModal } from "../models/ModelSettingsModal";
import { ModelChipSelector } from "./models/ModelChipSelector";
import styles from "./ProvidersPage.module.scss";

const LOGIN_BROWSER_NONE = "none";
const LOGIN_BROWSER_CUSTOM = "__custom__";

export function PluginProviderDetailView({
  fallbackPlugin,
  testingIds,
  testResults,
  onTestModel,
  onTestModelsBatch,
  onCancelModelsBatch,
}: {
  fallbackPlugin: PluginDescriptor;
  testingIds: Set<string>;
  testResults: Map<string, ModelTestState>;
  onTestModel: (model: { id: string; display_name: string }) => Promise<unknown>;
  onTestModelsBatch: (models: Array<{ id: string; display_name: string }>) => Promise<void>;
  onCancelModelsBatch: (modelIds: string[]) => Promise<void>;
}) {
  const { locale } = useI18n();
  const message = useMessage();
  const refreshPlugin = useRefreshPlugin();
  const { data: detailedPlugin } = usePlugin(fallbackPlugin.id);
  const { data: detectedBrowsers = [] } = usePluginBrowsers();
  const plugin = detailedPlugin ?? fallbackPlugin;
  const codex = plugin.source === "builtin" && plugin.id === "dev.crbyok.codex-plan";
  const displayMode = useAccountDisplayMode();
  const accounts = codex ? plugin.resources.find((r) => r.type === "chatgpt-plan")?.resources ?? [] : [];
  const current = accounts.find((item) => item.preferred && item.state.status === "ready");

  const [settingsId, setSettingsId] = useState<string | null>(null);
  const settingsProvider = plugin.providers.find((item) => item.id === settingsId);
  const [busyKey, setBusyKey] = useState<string | null>(null);
  const [customNameDraft, setCustomNameDraft] = useState(plugin.customName ?? "");
  const savedLoginBrowser = (plugin.loginBrowser ?? "").trim();
  const matchesDetectedBrowser = detectedBrowsers.some((browser) => browser.path === savedLoginBrowser);
  const isSavedCustomBrowser =
    Boolean(savedLoginBrowser) && savedLoginBrowser !== LOGIN_BROWSER_NONE && !matchesDetectedBrowser;
  const [customBrowserMode, setCustomBrowserMode] = useState(isSavedCustomBrowser);
  const [customBrowserDraft, setCustomBrowserDraft] = useState(isSavedCustomBrowser ? savedLoginBrowser : "");
  const [actionModal, setActionModal] = useState<{
    resource: PluginResourceDescriptor;
    item: PluginResourceView;
    action: PluginResourceAction;
    result: PluginResourceActionResult | null;
    error: string | null;
  } | null>(null);

  useEffect(() => {
    setCustomNameDraft(plugin.customName ?? "");
  }, [plugin.id, plugin.customName]);

  useEffect(() => {
    setCustomBrowserMode(isSavedCustomBrowser);
    setCustomBrowserDraft(isSavedCustomBrowser ? savedLoginBrowser : "");
  }, [plugin.id, savedLoginBrowser, isSavedCustomBrowser]);

  const savedCustomName = plugin.customName ?? "";
  const customNameDirty = customNameDraft.trim() !== savedCustomName.trim();
  const defaultPluginName = plugin.defaultName || plugin.name;
  const selectedBrowserValue = customBrowserMode ? LOGIN_BROWSER_CUSTOM : savedLoginBrowser;
  const customBrowserDirty = customBrowserDraft.trim() !== savedLoginBrowser;

  const browserOptions = useMemo(
    () => [
      { value: "", label: t("跟随系统默认浏览器") },
      { value: LOGIN_BROWSER_NONE, label: t("不自动打开浏览器（防双开）") },
      ...detectedBrowsers.map((browser) => ({
        value: browser.path,
        label: browser.name,
      })),
      { value: LOGIN_BROWSER_CUSTOM, label: t("自定义浏览器路径…") },
    ],
    [detectedBrowsers],
  );

  const saveCustomName = (nextName: string) => {
    const trimmed = nextName.trim();
    if (trimmed === savedCustomName.trim()) return;
    void run(
      "plugin-name",
      async () => {
        await controlApi.pluginsUpdateSettings(plugin.id, { customName: trimmed });
        message(trimmed ? t("插件供应商名称已更新") : t("已恢复默认供应商名称"));
      },
      { includeCatalog: true },
    );
  };

  const saveEnabledClients = (enabledClients: HarnessClient[]) => {
    void run(
      "plugin-clients",
      async () => {
        await controlApi.pluginsUpdateSettings(plugin.id, { enabledClients });
        message(t("插件分发客户端已更新"));
      },
      { includeCatalog: true },
    );
  };

  const saveLoginBrowser = (nextBrowser: string, label?: string) => {
    const trimmed = nextBrowser.trim();
    if (trimmed === savedLoginBrowser) return;
    void run("plugin-browser", async () => {
      await controlApi.pluginsUpdateSettings(plugin.id, { loginBrowser: trimmed });
      if (!trimmed) {
        message(t("登录浏览器已恢复为系统默认"));
      } else if (trimmed === LOGIN_BROWSER_NONE) {
        message(t("已设为登录时不自动打开浏览器"));
      } else {
        message(t("登录浏览器已更新为 {browser}", { browser: label || trimmed }));
      }
    });
  };

  const handleSelectBrowser = (nextValue: string) => {
    if (nextValue === LOGIN_BROWSER_CUSTOM) {
      setCustomBrowserMode(true);
      setCustomBrowserDraft(
        savedLoginBrowser && savedLoginBrowser !== LOGIN_BROWSER_NONE ? savedLoginBrowser : "",
      );
      return;
    }
    setCustomBrowserMode(false);
    const matched = detectedBrowsers.find((browser) => browser.path === nextValue);
    saveLoginBrowser(nextValue, matched?.name);
  };

  const run = async (key: string, task: () => Promise<void>, options: { includeCatalog?: boolean } = {}) => {
    setBusyKey(key);
    try {
      await task();
      await refreshPlugin(plugin.id, options);
      return true;
    } catch (cause) {
      message(errorText(cause), { duration: 5000 });
      return false;
    } finally {
      setBusyKey(null);
    }
  };

  const executeResourceAction = async (
    resource: PluginResourceDescriptor,
    item: PluginResourceView,
    action: PluginResourceAction,
    payload: unknown = {},
    fromModal = false,
  ) => {
    const key = `action:${item.id}:${action.id}`;
    setBusyKey(key);
    if (fromModal) {
      setActionModal((current) => (current ? { ...current, error: null } : current));
    }
    try {
      const result = await controlApi.pluginsResourceAction(plugin.id, resource.type, item.id, action.id, {
        payload,
      });
      await refreshPlugin(plugin.id);
      if (result.cards.length === 0 && !fromModal) {
        const summary = pluginText(result.description, locale) || pluginText(result.title, locale);
        message(summary || t("操作已完成"));
      } else {
        setActionModal({ resource, item, action, result, error: null });
      }
    } catch (cause) {
      const text = errorText(cause);
      if (fromModal) {
        setActionModal((current) => (current ? { ...current, error: text } : current));
      } else {
        message(text, { duration: 5000 });
      }
    } finally {
      setBusyKey(null);
    }
  };

  const handleToggleModel = (
    provider: PluginProviderDescriptor,
    model: PluginModelDescriptor,
    enabled: boolean,
  ) => {
    void run(
      `model:${model.id}`,
      async () => {
        await controlApi.pluginsSetModelEnabled(plugin.id, provider.id, {
          modelId: model.modelId,
          enabled,
        });
      },
      { includeCatalog: true },
    );
  };

  const handleSetAllEnabled = (provider: PluginProviderDescriptor, enabled: boolean) => {
    const changed = provider.models.filter((model) => model.enabled !== enabled);
    if (changed.length === 0) return;
    void run(
      `models-all:${provider.id}`,
      async () => {
        for (const model of changed) {
          await controlApi.pluginsSetModelEnabled(plugin.id, provider.id, {
            modelId: model.modelId,
            enabled,
          });
        }
      },
      { includeCatalog: true },
    );
  };

  const [tab, setTab] = usePageTab();
  useDraftGuard(customNameDirty || (customBrowserMode && customBrowserDirty));
  if (plugin.loadError) {
    return (
      <Card className={styles.panelCard}>
        <div className={styles.modelsEmpty}>{plugin.loadError}</div>
      </Card>
    );
  }

  const agentControls = {
    enabled: plugin.enabled ?? true,
    cursorAcp: plugin.cursorAcp ?? false,
    delegation: delegatesToAgent(plugin),
    busy: busyKey !== null,
    onCursorAcp: (cursorAcp: boolean) => void run("agent-list", () =>
      controlApi.pluginsUpdateSettings(plugin.id, { cursorAcp }), { includeCatalog: true }),
    onDelegate: (allow: boolean) => void run("agent-delegate", () =>
      controlApi.pluginsUpdateSettings(plugin.id, { enabledClients: allow ? ["cursor"] : [] }), { includeCatalog: true }),
  };
  const agentModelsTab = {
    value: "models",
    label: t("模型管理"),
    content: (
      <AgentModelsPanel
        plugin={plugin}
        busy={busyKey !== null}
        onOpenAccounts={() => setTab("accounts")}
        onChange={(hiddenCursorModels) => void run("agent-models", () =>
          controlApi.pluginsUpdateSettings(plugin.id, { hiddenCursorModels }), { includeCatalog: true })}
      />
    ),
  };
  if (isAgent(plugin) && !codex) {
    return (
      <Tabs value={tab} onChange={setTab} items={[
        {
          value: "accounts",
          label: t("插件账号"),
          keepMounted: true,
          content: <AntigravityAccounts {...agentControls} />,
        },
        agentModelsTab,
      ]} />
    );
  }

  return (
    <>
      <Tabs
        value={tab}
        onChange={setTab}
        items={[
          ...(plugin.resources.length
            ? [
                {
                  value: "accounts",
                  label: t("插件账号"),
                  keepMounted: true,
                  content: (
                    <div className={styles.pluginSettingsStack}>
                      {codex && accounts.length > 0 && (
                        <Card className={styles.panelBody}>
                          <FormField
                            label={t("当前 ChatGPT 账号")}
                            hint={t("新增账号不会切换当前账号。切换会结束正在运行的任务和独立对话，Cursor 下次提问时会带上部分历史。")}
                          >
                            <Select
                              ariaLabel={t("当前 ChatGPT 账号")}
                              disabled={busyKey !== null}
                              value={current?.id ?? ""}
                              triggerLabel={current ? undefined : t("选择账号")}
                              options={accounts.filter((item) => item.state.status === "ready").map((item) => ({
                                value: item.id, label: maskAccountDisplay(item.displayName, displayMode),
                              }))}
                              onChange={(id) => {
                                if (!id || id === current?.id) return;
                                void run(`settings:${id}`, async () => {
                                  await controlApi.pluginsUpdateResourceSettings(plugin.id, "chatgpt-plan", id, { preferred: true });
                                }, { includeCatalog: true });
                              }}
                            />
                            {!current && <span>{t("请先登录 ChatGPT 并选择当前账号。")}</span>}
                          </FormField>
                        </Card>
                      )}
                      {codex && current && (
                        <AgentPanel key={current.id} kind="codex" {...agentControls} />
                      )}
                      {plugin.resources.map((resource) => (
                        <AccountPoolSection
                          key={resource.type}
                          pluginId={plugin.id}
                          loginBrowser={plugin.loginBrowser ?? null}
                          resource={resource}
                          busyKey={busyKey}
                          onAction={(item, action) => void executeResourceAction(resource, item, action)}
                          onRefresh={(item) =>
                            void run(`refresh:${item.id}`, async () => {
                              await controlApi.pluginsRefreshResource(plugin.id, resource.type, item.id);
                            })
                          }
                          onUpdateSettings={(item, request: PluginResourceSettingsRequest) =>
                            void run(`settings:${item.id}`, async () => {
                              await controlApi.pluginsUpdateResourceSettings(
                                plugin.id,
                                resource.type,
                                item.id,
                                request,
                              );
                            })
                          }
                          onDelete={(item) =>
                            void run(
                              `delete:${item.id}`,
                              async () => {
                                await controlApi.pluginsDeleteResource(plugin.id, resource.type, item.id);
                              },
                              { includeCatalog: true },
                            )
                          }
                        />
                      ))}
                    </div>
                  ),
                },
              ]
            : []),
          ...(codex ? [agentModelsTab] : plugin.providers.length
            ? [
                {
                  value: "models",
                  label: t("模型管理"),
                  content: (
                    <>
                      {plugin.providers.map((provider) => (
                        <ModelChipSelector
                          key={provider.id}
                          provider={provider}
                          busy={busyKey !== null}
                          syncing={busyKey === `sync:${provider.id}`}
                          testingIds={testingIds}
                          testResults={testResults}
                          onOpenModelSettings={() => setSettingsId(provider.id)}
                          onToggleModel={(model, enabled) => handleToggleModel(provider, model, enabled)}
                          onSetAllEnabled={(enabled) => handleSetAllEnabled(provider, enabled)}
                          onSyncModels={() =>
                            void run(
                              `sync:${provider.id}`,
                              async () => {
                                const synced = await controlApi.pluginsSyncModels(plugin.id, provider.id);
                                message(t("已同步 {count} 个模型", { count: synced.models }));
                              },
                              { includeCatalog: true },
                            )
                          }
                          onTestModel={(model) =>
                            void onTestModel({ id: model.id, display_name: model.displayName })
                          }
                          onTestAllEnabled={(models) =>
                            void onTestModelsBatch(
                              models.map((model) => ({ id: model.id, display_name: model.displayName })),
                            )
                          }
                          onCancelAllTests={(modelIds) => void onCancelModelsBatch(modelIds)}
                        />
                      ))}
                    </>
                  ),
                },
              ]
            : []),
          {
            value: "settings",
            label: t("供应商设置"),
            content: (
              <>
                <Card className={styles.panelCard}>
                  <div className={styles.panelBody}>
                    <FormField
                      label={t("供应商名称")}
                      hint={t("留空则使用插件默认名称「{name}」，用于列表展示、各客户端模型分组与调用来源显示。", {
                        name: defaultPluginName,
                      })}
                    >
                      <div className={styles.pluginNameRow}>
                        <TextInput
                          placeholder={defaultPluginName}
                          value={customNameDraft}
                          maxLength={80}
                          disabled={busyKey === "plugin-name"}
                          onChange={(event) => setCustomNameDraft(event.target.value)}
                          onKeyDown={(event) => {
                            if (event.key === "Enter" && customNameDirty) {
                              event.preventDefault();
                              saveCustomName(customNameDraft);
                            }
                          }}
                        />
                        <Button
                          size="small"
                          variant="primary"
                          disabled={busyKey !== null || !customNameDirty}
                          onClick={() => saveCustomName(customNameDraft)}
                        >
                          {busyKey === "plugin-name" ? t("保存中…") : t("保存名称")}
                        </Button>
                        {savedCustomName && (
                          <Button size="small" disabled={busyKey !== null} onClick={() => saveCustomName("")}>
                            {t("恢复默认")}
                          </Button>
                        )}
                      </div>
                    </FormField>

                    {!codex && <FormField
                      label={t("开放给客户端")}
                      hint={t("控制该插件已启用模型向哪些客户端分发；变更后会自动同步已接管客户端的模型列表。")}
                    >
                      <ClientTargetPicker
                        value={normalizeHarnessClients(plugin.enabledClients)}
                        disabled={busyKey !== null}
                        onChange={saveEnabledClients}
                      />
                    </FormField>}

                    <FormField
                      label={t("登录浏览器")}
                      hint={t(
                        "指定该插件登录授权时使用的浏览器，并将 Chromium 路径透传给支持环境变量的插件；若插件自带隔离浏览器导致双开，可选「不自动打开浏览器」。",
                      )}
                    >
                      <div className={styles.pluginSettingsStack}>
                        <Select
                          ariaLabel={t("登录浏览器")}
                          value={selectedBrowserValue}
                          options={browserOptions}
                          disabled={busyKey !== null}
                          onChange={handleSelectBrowser}
                        />
                        {customBrowserMode && (
                          <div className={styles.pluginNameRow}>
                            <TextInput
                              placeholder={t("输入浏览器应用或可执行文件路径")}
                              value={customBrowserDraft}
                              maxLength={512}
                              disabled={busyKey === "plugin-browser"}
                              onChange={(event) => setCustomBrowserDraft(event.target.value)}
                              onKeyDown={(event) => {
                                if (event.key === "Enter" && customBrowserDirty && customBrowserDraft.trim()) {
                                  event.preventDefault();
                                  saveLoginBrowser(customBrowserDraft);
                                }
                              }}
                            />
                            <Button
                              size="small"
                              variant="primary"
                              disabled={busyKey !== null || !customBrowserDraft.trim() || !customBrowserDirty}
                              onClick={() => saveLoginBrowser(customBrowserDraft)}
                            >
                              {busyKey === "plugin-browser" ? t("保存中…") : t("保存路径")}
                            </Button>
                          </div>
                        )}
                      </div>
                    </FormField>
                  </div>
                </Card>
              </>
            ),
          },
        ]}
      />
      {settingsProvider && settingsProvider.models.length > 0 && (
        <ModelSettingsModal
          key={settingsProvider.id}
          open
          plugin={settingsProvider}
          clients={plugin.enabledClients}
          saving={busyKey !== null}
          onClose={() => setSettingsId(null)}
          onTestModel={onTestModel}
          onSaveModel={(input: PluginModelEnabledRequest) =>
            run(
              "model-settings",
              async () => {
                await controlApi.pluginsSetModelEnabled(plugin.id, settingsProvider.id, input);
                message(t("模型设置已保存"));
              },
              { includeCatalog: true },
            )
          }
        />
      )}

      {actionModal && (
        <ResourceActionModal
          action={actionModal.action}
          cardAction={actionModal.resource.actions.find((item) => item.target === "card") ?? null}
          result={actionModal.result}
          busy={busyKey !== null}
          error={actionModal.error}
          onClose={() => setActionModal(null)}
          onCardAction={(cardAction, card: PluginResourceActionCard) =>
            void executeResourceAction(
              actionModal.resource,
              actionModal.item,
              cardAction,
              { cardId: card.id },
              true,
            )
          }
        />
      )}
    </>
  );
}

function errorText(cause: unknown) {
  return cause instanceof Error ? cause.message : String(cause);
}
