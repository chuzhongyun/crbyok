import { agentSummary, isAgent } from "./agents/plugin";
import { Button } from "../../ui/Button";
import type { PluginDescriptor } from "../../api/generated";
import type { Provider } from "../../api/providers";
import { Card } from "../../ui/Card";
import { Icon } from "../../ui/Icon";
import { chevronRightIcon } from "../../ui/icons";
import { ProviderIcon } from "../../ui/ProviderIcon";
import { Switch } from "../../ui/Switch";
import { localChat } from "./presets";
import { ClientBadges } from "./ClientTargetPicker";
import styles from "./ProvidersPage.module.scss";

export function ProviderList({
  filteredProviders,
  filteredPlugins,
  openProvider,
  openPlugin,
  requestDelete,
  togglingProviderId,
  togglingPluginId,
  toggleProviderEnabled,
  togglePluginEnabled,
}: {
  filteredProviders: Provider[];
  filteredPlugins: PluginDescriptor[];
  requestDelete: (provider: Provider) => void;
  openProvider: (id: string) => void;
  openPlugin: (id: string) => void;
  togglingProviderId: string | null;
  togglingPluginId: string | null;
  toggleProviderEnabled: (provider: Provider, enabled: boolean) => void;
  togglePluginEnabled: (plugin: PluginDescriptor, enabled: boolean) => void;
}) {
  return (
    <>
      {filteredProviders.length > 0 && (
        <Card className={styles.providerTableCard}>
          {filteredProviders.map((provider) => {
            const host = displayHost(provider.base_url);
            return (
              <div
                key={provider.id}
                className={`${styles.providerRow} ${!provider.enabled ? styles.providerRowDisabled : ""}`}
              >
                <button type="button" className={styles.openProvider} onClick={() => openProvider(provider.id)}>
                  <ProviderIcon
                    icon={provider.icon}
                    baseUrl={provider.base_url}
                    name={provider.name}
                    size="md"
                    className={styles.providerRowIcon}
                  />

                  <span className={styles.providerRowMain}>
                    <span className={styles.providerRowName}>{provider.name}</span>
                    <span className={styles.providerRowMeta}>
                      <span className={styles.providerRowHost}>{host}</span>
                      <span aria-hidden="true">·</span>
                      <span>{t("{count} 个模型", { count: provider.models.length })}</span>
                    </span>
                  </span>
                </button>
                <div className={styles.providerRowRight}>
                  {provider.enabled && !provider.has_secret && !localChat(provider) && (
                    <span className={styles.providerRowStatus}>{t("未设置密钥")}</span>
                  )}

                  <div
                    className={styles.providerRowSwitch}
                    onClick={(event) => event.stopPropagation()}
                    onKeyDown={(event) => event.stopPropagation()}
                  >
                    <Switch
                      checked={provider.enabled}
                      disabled={togglingProviderId === provider.id}
                      label={t("启用供应商 {name}", { name: provider.name })}
                      onChange={(enabled) => void toggleProviderEnabled(provider, enabled)}
                    />
                  </div>

                  <Button
                    size="small"
                    variant="ghost"
                    aria-label={t("删除供应商「{name}」", { name: provider.name })}
                    disabled={togglingProviderId === provider.id}
                    onClick={() => requestDelete(provider)}
                  >
                    {t("删除")}
                  </Button>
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
              const agent = isAgent(plugin);
              const pluginEnabled = plugin.enabled ?? true;
              const statusClass =
                plugin.loadError || !pluginEnabled
                  ? styles.statusDotDisabled
                  : agent || summary.configured
                    ? styles.statusDotReady
                    : styles.statusDotWarn;
              return (
                <div
                  key={plugin.id}
                  role="button"
                  tabIndex={0}
                  className={`${styles.providerRow} ${!pluginEnabled ? styles.providerRowDisabled : ""}`}
                  onClick={() => openPlugin(plugin.id)}
                  onKeyDown={(event) => {
                    if (event.key === "Enter" || event.key === " ") {
                      event.preventDefault();
                      openPlugin(plugin.id);
                    }
                  }}
                >
                  <div className={styles.providerPluginAvatar}>
                    <Icon src={plugin.icon} size="1.35em" />
                  </div>
                  <div className={styles.providerRowMain}>
                    <div className={styles.providerRowName}>{plugin.name}</div>
                    <div className={styles.providerRowMeta}>
                      {agent ? agentSummary(plugin) : (
                        <>
                          <span>{t("{accounts} 个账号", { accounts: summary.accounts })}</span>
                          <span aria-hidden="true">·</span>
                          <span>
                            {t("已启用 {enabled} / {total} 模型", {
                              enabled: summary.enabledModels,
                              total: summary.totalModels,
                            })}
                          </span>
                        </>
                      )}
                    </div>
                  </div>
                  <div className={styles.providerRowRight}>
                    {!agent && <ClientBadges clients={plugin.enabledClients} />}

                    <span className={styles.providerRowStatus}>
                      <span className={`${styles.statusDot} ${statusClass}`} aria-hidden="true" />
                      <span>
                        {plugin.loadError
                          ? t("加载失败")
                          : !pluginEnabled
                            ? t("已停用")
                            : agent || summary.configured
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
                        disabled={togglingPluginId === plugin.id}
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
