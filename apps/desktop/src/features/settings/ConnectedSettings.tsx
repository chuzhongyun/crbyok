import {useDraftGuard} from "../../routes/useDestination";
import { usePageData } from "../../shell/ConnectionProvider";
import type { SettingsSection } from "./SettingsPage";
import { PendingContent } from "../../shell/RoutePlaceholder";
import { useEffect, useState } from "react";
import type { CredentialMutation } from "../../api/generated";
import {
  useObservability,
  usePorts,
  useProxySettings,
  useSetObservability,
  useSetPorts,
  useSetProxySettings,
} from "../../api/settings";
import { preferences, usePreferences } from "../../app/preferences";
import { AboutSettingsSection } from "./AboutSettingsSection";
import { AppLifecycleSettingsCard } from "./AppLifecycleSettingsCard";
import { DefaultHeadersSettingsCard } from "./DefaultHeadersSettingsCard";
import { ShortcutLink } from "../../shell/Shortcuts";
import { ProxySettingsCard, type ProxyDraft } from "./ProxySettingsCard";
import { RedactionSettingsCard } from "./RedactionSettingsCard";
import { RuntimeModeCard } from "./RuntimeModeCard";
import { StorageSettingsSection } from "./StorageSettingsSection";
import { Button } from "../../ui/Button";
import { Checkbox } from "../../ui/Checkbox";
import { FormField, TextInput } from "../../ui/FormControls";
import { SettingRow } from "../../ui/SettingRow";
import { Switch } from "../../ui/Switch";
import { TitledCard } from "../../ui/TitledCard";
import { useMessage } from "../../ui/message";
import styles from "./SettingsPage.module.scss";

export function ConnectedSettings({
  section,
  setSection,
}: {
  section: SettingsSection;
  setSection: (section: SettingsSection) => void;
}) {
  const observability = useObservability();
  const portsQuery = usePorts();
  const proxyQuery = useProxySettings();
  usePageData("settings", !!portsQuery.data);
  const setObservability = useSetObservability();
  const setPorts = useSetPorts();
  const setProxy = useSetProxySettings();
  const detailed = observability.data?.detailed ?? false;
  const ports = portsQuery.data ?? { proxy_port: 0, service_port: 0 };
  const outboundProxy = proxyQuery.data ?? null;
  const { developerMode } = usePreferences();
  const message = useMessage();
  const [proxyPort, setProxyPort] = useState(String(ports.proxy_port));
  const [servicePort, setServicePort] = useState(String(ports.service_port));
  const [editingPorts, setEditingPorts] = useState(false);
  const [savingPorts, setSavingPorts] = useState(false);
  const [proxyDraft, setProxyDraft] = useState<ProxyDraft>({
    mode: "default",
    address: "",
    auth_enabled: false,
    username: "",
    password: "",
    clear_password: false,
  });
  const [editingProxy, setEditingProxy] = useState(false);
  useDraftGuard(editingPorts||editingProxy);

  useEffect(() => {
    if (editingPorts) return;
    setProxyPort(String(ports.proxy_port));
    setServicePort(String(ports.service_port));
  }, [ports.proxy_port, ports.service_port, editingPorts]);

  useEffect(() => {
    if (outboundProxy && !editingProxy) {
      setProxyDraft({
        mode: outboundProxy.mode,
        address: outboundProxy.address,
        auth_enabled: outboundProxy.auth_enabled,
        username: outboundProxy.username,
        password: "",
        clear_password: false,
      });
    }
  }, [outboundProxy, editingProxy]);

  const parsePort = (value: string, label: string) => {
    const port = Number(value);
    if (!Number.isInteger(port) || port < 0 || port > 65_535) {
      throw new Error(`${label}${t("必须是 0–65535 之间的整数")}`);
    }
    return port;
  };
  const savePorts = async () => {
    try {
      const next = {
        proxy_port: parsePort(proxyPort, t("代理端口")),
        service_port: parsePort(servicePort, t("服务端口")),
      };
      setSavingPorts(true);
      await setPorts.mutateAsync(next);
      setEditingPorts(false);
      message(t("端口设置已保存，重启软件后生效"), { duration: 4_000 });
    } catch (cause) {
      message(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setSavingPorts(false);
    }
  };
  const editPorts = () => {
    setProxyPort(String(ports.proxy_port));
    setServicePort(String(ports.service_port));
    setEditingPorts(true);
  };
  const cancelPortEdit = () => {
    setProxyPort(String(ports.proxy_port));
    setServicePort(String(ports.service_port));
    setEditingPorts(false);
  };

  const editProxy = () => {
    if (!outboundProxy) return;
    setProxyDraft({
      mode: outboundProxy.mode,
      address: outboundProxy.address,
      auth_enabled: outboundProxy.auth_enabled,
      username: outboundProxy.username,
      password: "",
      clear_password: false,
    });
    setEditingProxy(true);
  };
  const cancelProxyEdit = () => {
    if (outboundProxy) {
      setProxyDraft({
        mode: outboundProxy.mode,
        address: outboundProxy.address,
        auth_enabled: outboundProxy.auth_enabled,
        username: outboundProxy.username,
        password: "",
        clear_password: false,
      });
    }
    setEditingProxy(false);
  };
  const saveProxy = async () => {
    try {
      const credential: CredentialMutation = proxyDraft.clear_password
        ? { action: "clear" }
        : proxyDraft.password
          ? { action: "replace", value: proxyDraft.password }
          : { action: "keep" };
      await setProxy.mutateAsync({
        mode: proxyDraft.mode,
        address: proxyDraft.address,
        auth_enabled: proxyDraft.auth_enabled,
        username: proxyDraft.username,
        credential,
      });
      setEditingProxy(false);
      message(t("代理设置已保存"));
    } catch (cause) {
      message(cause instanceof Error ? cause.message : String(cause));
    }
  };

  return (
    <>
      <div className={styles.page} hidden={section !== "general"}>
        <AppLifecycleSettingsCard />
      </div>
      <div className={styles.page} hidden={section !== "network"}>
        {portsQuery.data ? (
          <>
            <div data-focus="ports">
              <TitledCard
                title={t("端口设置")}
                action={
                  editingPorts ? (
                    <div className={styles.cardActions}>
                      <Button size="small" disabled={savingPorts} onClick={cancelPortEdit}>
                        {t("取消")}
                      </Button>
                      <Button variant="primary" size="small" disabled={savingPorts} onClick={() => void savePorts()}>
                        {savingPorts ? t("保存中…") : t("保存")}
                      </Button>
                    </div>
                  ) : (
                    <Button variant="link" onClick={editPorts}>
                      {t("编辑")}
                    </Button>
                  )
                }
              >
                <div className={styles.portSettings}>
                  <div className={styles.portFields}>
                    {editingPorts ? (
                      <>
                        <FormField
                          label={t("代理端口")}
                          hint={t("Cursor 使用的本地代理端口；填写 0 时启动时随机选择。")}
                        >
                          <TextInput
                            type="number"
                            min={0}
                            max={65535}
                            step={1}
                            value={proxyPort}
                            onChange={(event) => setProxyPort(event.target.value)}
                          />
                        </FormField>
                        <FormField
                          label={t("服务端口")}
                          hint={t("本地管理服务与 Codex / Claude Code 本地网关端口；填写 0 时启动时随机选择。")}
                        >
                          <TextInput
                            type="number"
                            min={0}
                            max={65535}
                            step={1}
                            value={servicePort}
                            onChange={(event) => setServicePort(event.target.value)}
                          />
                        </FormField>
                      </>
                    ) : (
                      <>
                        <div className={styles.portValue}>
                          <strong>{t("代理端口")}</strong>
                          <span>{ports.proxy_port}</span>
                        </div>
                        <div className={styles.portValue}>
                          <strong>{t("服务端口")}</strong>
                          <span>{ports.service_port}</span>
                        </div>
                      </>
                    )}
                  </div>
                  <div className={styles.portFooter}>
                    <small>{t("端口被占用时会自动选择新的随机端口并保存。修改后需要重启软件才会生效。")}</small>
                  </div>
                </div>
              </TitledCard>
            </div>
            <ShortcutLink to="/api-service">{t("API 服务")}</ShortcutLink>
          </>
        ) : (
          <PendingContent retry={portsQuery.isError ? () => void portsQuery.refetch() : undefined} />
        )}
        {proxyQuery.data ? (
          <div data-focus="proxy"><ProxySettingsCard
            settings={outboundProxy}
            draft={proxyDraft}
            editing={editingProxy}
            saving={setProxy.isPending}
            onDraftChange={setProxyDraft}
            onEdit={editProxy}
            onCancel={cancelProxyEdit}
            onSave={() => void saveProxy()}
          /></div>
        ) : (
          <PendingContent retry={proxyQuery.isError ? () => void proxyQuery.refetch() : undefined} />
        )}
        <div data-focus="headers"><DefaultHeadersSettingsCard /></div>
      </div>
      <div className={styles.page} hidden={section !== "privacy"}>
        <div data-focus="privacy"><RedactionSettingsCard /></div>
      </div>
      <div className={styles.page} hidden={section !== "storage"}>
        {section === "storage" && <StorageSettingsSection onNavigateSection={setSection} />}
      </div>
      <div className={styles.page} hidden={section !== "advanced"}>
        <div data-focus="runtime"><RuntimeModeCard /></div>
        {observability.data ? (
          <div data-focus="detailed"><TitledCard title={t("调用观测")}>
            <SettingRow
              title={<strong>{t("详细模式")}</strong>}
              description={t("额外保存完整请求和流响应；默认只保存时间、状态与用量。")}
              control={
                <Checkbox
                  label={t("详细模式")}
                  checked={detailed}
                  onChange={(checked) => setObservability.mutate(checked)}
                />
              }
            />
          </TitledCard></div>
        ) : (
          <PendingContent retry={observability.isError ? () => void observability.refetch() : undefined} />
        )}
        <div data-focus="developer"><TitledCard title={t("开发者选项")}>
          <SettingRow
            title={<strong>{t("开发者模式")}</strong>}
            description={t("开启后可在插件管理页拖入插件目录或 ZIP 压缩包安装；需先初始化插件运行时。")}
            control={
              <Switch
                label={t("开发者模式")}
                checked={developerMode}
                onChange={(checked) => preferences.setDeveloperMode(checked)}
              />
            }
          />
        </TitledCard></div>
      </div>
      <div className={styles.page} hidden={section !== "about"}>
        {section === "about" && <AboutSettingsSection />}
      </div>
    </>
  );
}
