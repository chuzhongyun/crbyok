import { useEffect, useState } from "react";
import type { CredentialMutation, TabSettings } from "../../api/generated";
import {
  useObservability,
  usePorts,
  useProxySettings,
  useSetObservability,
  useSetPorts,
  useSetProxySettings,
  useSetTabSettings,
  useTabSettings,
} from "../../api/settings";
import { PageActions } from "../../shell/PageActions";
import { PageContent } from "../../shell/layout/PageContent";
import { preferences, usePreferences } from "../../app/preferences";
import { AppLifecycleSettingsCard } from "./AppLifecycleSettingsCard";
import { AppearanceSettingsCard } from "./AppearanceSettingsCard";
import { CommitSettingsCard } from "./CommitSettingsCard";
import { DefaultHeadersSettingsCard } from "./DefaultHeadersSettingsCard";
import { ExternalApiSettingsCard } from "./ExternalApiSettingsCard";
import { PricingSettingsCard } from "./PricingSettingsCard";
import { ProxySettingsCard, type ProxyDraft } from "./ProxySettingsCard";
import { RedactionSettingsCard } from "./RedactionSettingsCard";
import { TabSettingsCard } from "./TabSettingsCard";
import { Button } from "../../ui/Button";
import { Checkbox } from "../../ui/Checkbox";
import { FormField, TextInput } from "../../ui/FormControls";
import { SegmentedGroup } from "../../ui/SegmentedGroup";
import { SettingRow } from "../../ui/SettingRow";
import { Switch } from "../../ui/Switch";
import { TitledCard } from "../../ui/TitledCard";
import { useMessage } from "../../ui/message";
import styles from "./SettingsPage.module.scss";

type SettingsSection = "general" | "network" | "cursor" | "advanced";

export function SettingsPage() {
  const observability = useObservability();
  const portsQuery = usePorts();
  const proxyQuery = useProxySettings();
  const tabQuery = useTabSettings();
  const setObservability = useSetObservability();
  const setPorts = useSetPorts();
  const setProxy = useSetProxySettings();
  const setTab = useSetTabSettings();
  const detailed = observability.data?.detailed ?? false;
  const ports = portsQuery.data ?? { proxy_port: 0, service_port: 0 };
  const outboundProxy = proxyQuery.data ?? null;
  const tabSettings = tabQuery.data ?? null;
  const { developerMode } = usePreferences();
  const message = useMessage();
  const [section, setSection] = useState<SettingsSection>("general");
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
  const [tabDraft, setTabDraft] = useState<TabSettings>({ mode: "direct", address: "" });
  const [editingTab, setEditingTab] = useState(false);

  useEffect(() => {
    setProxyPort(String(ports.proxy_port));
    setServicePort(String(ports.service_port));
  }, [ports.proxy_port, ports.service_port]);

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

  useEffect(() => {
    if (tabSettings && !editingTab) setTabDraft(tabSettings);
  }, [tabSettings, editingTab]);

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

  const editTab = () => {
    if (!tabSettings) return;
    setTabDraft(tabSettings);
    setEditingTab(true);
  };
  const cancelTabEdit = () => {
    if (tabSettings) setTabDraft(tabSettings);
    setEditingTab(false);
  };
  const saveTab = async () => {
    try {
      if (tabDraft.mode === "custom" && !tabDraft.address.trim()) throw new Error(t("TAB 服务地址不能为空"));
      await setTab.mutateAsync({ ...tabDraft, address: tabDraft.address.trim() });
      setEditingTab(false);
      message(t("TAB 设置已保存"));
    } catch (cause) {
      message(cause instanceof Error ? cause.message : String(cause));
    }
  };

  const content = (
    <>
      <div className={styles.page} hidden={section !== "general"}>
        <AppearanceSettingsCard />
        <AppLifecycleSettingsCard />
      </div>
      <div className={styles.page} hidden={section !== "network"}>
        <div data-expert-only>
          <TitledCard title={t("端口设置")} action={editingPorts ? (
            <div className={styles.cardActions}>
              <Button size="small" disabled={savingPorts} onClick={cancelPortEdit}>{t("取消")}</Button>
              <Button variant="primary" size="small" disabled={savingPorts} onClick={() => void savePorts()}>{savingPorts ? t("保存中…") : t("保存")}</Button>
            </div>
          ) : (
            <Button variant="link" onClick={editPorts}>{t("编辑")}</Button>
          )}>
            <div className={styles.portSettings}>
              <div className={styles.portFields}>
                {editingPorts ? <><FormField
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
                  hint={t("桌面前端连接的本地管理服务端口；填写 0 时启动时随机选择。")}
                >
                  <TextInput
                    type="number"
                    min={0}
                    max={65535}
                    step={1}
                    value={servicePort}
                    onChange={(event) => setServicePort(event.target.value)}
                  />
                </FormField></> : <>
                  <div className={styles.portValue}><strong>{t("代理端口")}</strong><span>{ports.proxy_port}</span></div>
                  <div className={styles.portValue}><strong>{t("服务端口")}</strong><span>{ports.service_port}</span></div>
                </>}
              </div>
              <div className={styles.portFooter}>
                <small>{t("端口被占用时会自动选择新的随机端口并保存。修改后需要重启软件才会生效。")}</small>
              </div>
            </div>
          </TitledCard>
        </div>
        <ExternalApiSettingsCard servicePort={ports.service_port} />
        <ProxySettingsCard settings={outboundProxy} draft={proxyDraft} editing={editingProxy} saving={setProxy.isPending} onDraftChange={setProxyDraft} onEdit={editProxy} onCancel={cancelProxyEdit} onSave={() => void saveProxy()} />
        <DefaultHeadersSettingsCard />
      </div>
      <div className={styles.page} hidden={section !== "cursor"}>
        <TabSettingsCard settings={tabSettings} draft={tabDraft} editing={editingTab} saving={setTab.isPending} onDraftChange={setTabDraft} onEdit={editTab} onCancel={cancelTabEdit} onSave={() => void saveTab()} />
        <CommitSettingsCard />
        <RedactionSettingsCard />
      </div>
      <div className={styles.page} hidden={section !== "advanced"}>
        <TitledCard title={t("调用观测")}>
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
        </TitledCard>
        <PricingSettingsCard />
        <TitledCard title={t("开发者选项")}>
          <SettingRow
            title={<strong>{t("开发者模式")}</strong>}
            description={t("开启后可在扩展管理页拖入插件目录或 ZIP 压缩包安装；需先初始化插件运行时。")}
            control={
              <Switch
                label={t("开发者模式")}
                checked={developerMode}
                onChange={(checked) => preferences.setDeveloperMode(checked)}
              />
            }
          />
        </TitledCard>
      </div>
    </>
  );
  return <>
    <PageActions position="left">
      <SegmentedGroup ariaLabel={t("设置分类")}>
        <button type="button" aria-pressed={section === "general"} onClick={() => setSection("general")}>{t("常规与外观")}</button>
        <button type="button" aria-pressed={section === "network"} onClick={() => setSection("network")}>{t("网络与接口")}</button>
        <button type="button" aria-pressed={section === "cursor"} onClick={() => setSection("cursor")}>{t("Cursor 与隐私")}</button>
        <button type="button" aria-pressed={section === "advanced"} onClick={() => setSection("advanced")}>{t("数据与高级")}</button>
      </SegmentedGroup>
    </PageActions>
    <PageContent title={t("设置")} sections={[{ key: "settings", estimatedHeight: 1800, content }]} />
  </>;
}
