import { useState } from "react";
import { controlApi } from "../../api/client";
import type {
  PluginDescriptor,
  PluginModelDescriptor,
  PluginProviderDescriptor,
  PluginResourceAction,
  PluginResourceActionCard,
  PluginResourceActionResult,
  PluginResourceDescriptor,
  PluginResourceSettingsRequest,
  PluginResourceView,
} from "../../api/generated";
import { pluginText, usePlugin, useRefreshPlugin } from "../../api/plugins";
import { useI18n } from "../../i18n/store";
import { Card } from "../../ui/Card";
import { useMessage } from "../../ui/message";
import type { CursorModelTestState } from "../models/CursorModelTestResult";
import { AccountPoolSection } from "./accounts/AccountPoolSection";
import { ResourceActionModal } from "./accounts/ResourceActionModal";
import { ModelChipSelector } from "./models/ModelChipSelector";
import styles from "../models/CursorSettings.module.scss";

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
  testResults: Map<string, CursorModelTestState>;
  onTestModel: (model: { id: string; display_name: string }) => Promise<unknown>;
  onTestModelsBatch: (models: Array<{ id: string; display_name: string }>) => Promise<void>;
  onCancelModelsBatch: (modelIds: string[]) => Promise<void>;
}) {
  const { locale } = useI18n();
  const message = useMessage();
  const refreshPlugin = useRefreshPlugin();
  const { data: detailedPlugin } = usePlugin(fallbackPlugin.id);
  const plugin = detailedPlugin ?? fallbackPlugin;

  const [busyKey, setBusyKey] = useState<string | null>(null);
  const [actionModal, setActionModal] = useState<{
    resource: PluginResourceDescriptor;
    item: PluginResourceView;
    action: PluginResourceAction;
    result: PluginResourceActionResult | null;
    error: string | null;
  } | null>(null);

  const run = async (
    key: string,
    task: () => Promise<void>,
    options: { includeCatalog?: boolean } = {},
  ) => {
    setBusyKey(key);
    try {
      await task();
      await refreshPlugin(plugin.id, options);
    } catch (cause) {
      message(errorText(cause), { duration: 5000 });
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
      const result = await controlApi.pluginsResourceAction(
        plugin.id,
        resource.type,
        item.id,
        action.id,
        { payload },
      );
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

  if (plugin.loadError) {
    return (
      <Card className={styles.panelCard}>
        <div className={styles.modelsEmpty}>{plugin.loadError}</div>
      </Card>
    );
  }

  return (
    <>
      {plugin.resources.map((resource) => (
        <AccountPoolSection
          key={resource.type}
          pluginId={plugin.id}
          resource={resource}
          busyKey={busyKey}
          onAction={(item, action) => void executeResourceAction(resource, item, action)}
          onRefresh={(item) =>
            void run(`refresh:${item.id}`, async () => {
              await controlApi.pluginsRefreshResource(plugin.id, resource.type, item.id);
            })}
          onUpdateSettings={(item, request: PluginResourceSettingsRequest) =>
            void run(`settings:${item.id}`, async () => {
              await controlApi.pluginsUpdateResourceSettings(
                plugin.id,
                resource.type,
                item.id,
                request,
              );
            })}
          onDelete={(item) =>
            void run(
              `delete:${item.id}`,
              async () => {
                await controlApi.pluginsDeleteResource(plugin.id, resource.type, item.id);
              },
              { includeCatalog: true },
            )}
        />
      ))}

      {plugin.providers.map((provider) => (
        <ModelChipSelector
          key={provider.id}
          provider={provider}
          busy={busyKey !== null}
          syncing={busyKey === `sync:${provider.id}`}
          testingIds={testingIds}
          testResults={testResults}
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
            )}
          onTestModel={(model) =>
            void onTestModel({ id: model.id, display_name: model.displayName })}
          onTestAllEnabled={(models) =>
            void onTestModelsBatch(
              models.map((model) => ({ id: model.id, display_name: model.displayName })),
            )}
          onCancelAllTests={(modelIds) => void onCancelModelsBatch(modelIds)}
        />
      ))}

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
            )}
        />
      )}
    </>
  );
}

function errorText(cause: unknown) {
  return cause instanceof Error ? cause.message : String(cause);
}
