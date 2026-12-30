import { Tabs } from "../../ui/Tabs";
import { PageActions } from "../../shell/PageActions";
import { usePageTab, useDraftGuard } from "../../routes/useDestination";
import { useSearchParams } from "react-router-dom";
import { usePageData } from "../../shell/ConnectionProvider";
import { RoutePlaceholder } from "../../shell/RoutePlaceholder";
import { useEffect, useMemo, useState } from "react";
import type { HarnessClient, RemoteClientStatus, RemoteRelayMode } from "../../api/generated";
import { useRemoteSettings, useRemoteStatus, useUpdateRemoteSettings } from "../../api/remote";
import { PageContent } from "../../shell/layout/PageContent";
import { Button } from "../../ui/Button";
import { FormField, TextInput } from "../../ui/FormControls";
import { Select } from "../../ui/Select";
import { SettingRow } from "../../ui/SettingRow";
import { Switch } from "../../ui/Switch";
import { TitledCard } from "../../ui/TitledCard";
import { useMessage } from "../../ui/message";
import harnessStyles from "../harnesses/HarnessPage.module.scss";
import styles from "./RemoteControlPage.module.scss";
import { WebRemotePreview } from "./WebRemotePreview";
import { PairingCard } from "./PairingCard";
import { useNotificationCard } from "./useNotificationCard";

function errorText(cause: unknown) {
  return cause instanceof Error ? cause.message : String(cause);
}

function clientDisplayName(id: HarnessClient): string {
  switch (id) {
    case "cursor":
      return "Cursor";
    case "codex":
      return "Codex";
    case "claude_code":
      return "Claude Code";
    case "claude_desktop":
      return "Claude Desktop";
  }
}

function clientStatusText(client: RemoteClientStatus, hostRunning: boolean): string {
  if (!client.enabled) return t("未开放");
  if (!hostRunning) return t("待开启远控");
  return client.connected ? t("已连入") : t("等待连入");
}

function auditActionLabel(action: string): string {
  switch (action) {
    case "send":
      return t("发送消息");
    case "keep_changes":
      return t("保留改动");
    case "undo_changes":
      return t("撤销改动");
    case "stop":
      return t("停止生成");
    case "approve":
      return t("批准操作");
    case "reject":
      return t("拒绝操作");
    case "answers":
      return t("回答提问");
    case "create_session":
      return t("新建对话");
    case "open_in_ide":
      return t("在 IDE 打开");
    case "launch_cursor":
      return t("启动 Cursor");
    case "cancel_queued":
      return t("取消排队");
    default:
      return action;
  }
}

function formatAuditTime(ms: number): string {
  if (!Number.isFinite(ms) || ms <= 0) return "";
  const d = new Date(ms);
  return d.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", second: "2-digit" });
}

export function RemoteControlPage() {
  const statusQuery = useRemoteStatus({ poll: true });
  usePageData("remote", !!statusQuery.data);
  const settingsQuery = useRemoteSettings();

  const updateSettings = useUpdateRemoteSettings();

  const message = useMessage();

  const status = statusQuery.data ?? null;
  const settings = settingsQuery.data ?? null;

  const [deviceName, setDeviceName] = useState("");
  const [lanDiscovery, setLanDiscovery] = useState(true);
  const [relayMode, setRelayMode] = useState<RemoteRelayMode>("auto");
  const [customRelayUrl, setCustomRelayUrl] = useState("");
  const [directUdpPort, setDirectUdpPort] = useState("47200");
  const [publicAddress, setPublicAddress] = useState("");

  const [editing, setEditing] = useState(false);
  useEffect(() => {
    if (!settings || editing) return;
    setDeviceName(settings.device_name);
    setLanDiscovery(settings.lan_discovery);
    setRelayMode(settings.relay_mode);
    setCustomRelayUrl(settings.custom_relay_url);
    setDirectUdpPort(String(settings.direct_udp_port));
    setPublicAddress(settings.public_address);
  }, [settings, editing]);

  const relayModeOptions = useMemo(
    () => [
      { value: "auto", label: t("自动（局域网 + P2P 打洞 + 盲中继）") },
      { value: "custom", label: t("自定义自建中继（iroh-relay）") },
      { value: "direct_only", label: t("仅直连（固定 UDP 端口 / 公网 DDNS）") },
    ],
    [],
  );

  const parsedPort = Number.parseInt(directUdpPort, 10);
  const settingsDirty = Boolean(
    settings &&
      (settings.device_name !== deviceName ||
        settings.lan_discovery !== lanDiscovery ||
        settings.relay_mode !== relayMode ||
        settings.custom_relay_url !== customRelayUrl ||
        settings.direct_udp_port !== (Number.isFinite(parsedPort) ? parsedPort : 47200) ||
        settings.public_address !== publicAddress),
  );

  useDraftGuard(settingsDirty && editing);
  const [params] = useSearchParams();
  const [tab, setTab] = usePageTab();
  const toggleEnabled = async (enabled: boolean) => {
    if (!settings) return;
    try {
      await updateSettings.mutateAsync({
        ...settings,
        enabled,
      });
      message(
        enabled ? t("已开启手机远控；若 Cursor 已打开，请等待自动连入或重启一次 Cursor") : t("已关闭手机远控"),
      );
    } catch (cause) {
      message(errorText(cause), { duration: 5000 });
    }
  };

  const toggleClientExposed = async (clientId: HarnessClient, nextEnabled: boolean) => {
    if (!settings) return;
    const current = settings.exposed_clients ?? [];
    const nextClients = nextEnabled
      ? Array.from(new Set([...current, clientId]))
      : current.filter((c) => c !== clientId);
    try {
      await updateSettings.mutateAsync({
        ...settings,
        exposed_clients: nextClients,
      });
      const label = clientDisplayName(clientId);
      message(
        nextEnabled
          ? t("已向已配对手机开放 {client} 远控", { client: label })
          : t("已关闭 {client} 远控开放（手机配对保持有效）", { client: label }),
      );
    } catch (cause) {
      message(errorText(cause), { duration: 5000 });
    }
  };

  const saveNetworkSettings = async () => {
    if (!settings) return;
    const port = Number.parseInt(directUdpPort, 10);
    const resolvedPort = Number.isFinite(port) ? port : 47200;
    try {
      await updateSettings.mutateAsync({
        enabled: settings.enabled,
        lan_discovery: lanDiscovery,
        device_name: deviceName,
        relay_mode: relayMode,
        custom_relay_url: customRelayUrl,
        direct_udp_port: resolvedPort,
        public_address: publicAddress,
        exposed_clients: settings.exposed_clients,
      });
      setEditing(false);
      message(t("手机远控网络配置已保存"));
    } catch (cause) {
      message(errorText(cause), { duration: 5000 });
    }
  };

  const notificationCard = useNotificationCard(status?.devices ?? []);
  if (!status || !settings)
    return (
      <RoutePlaceholder
        retry={
          statusQuery.isError || settingsQuery.isError
            ? () => {
                if (!status) void statusQuery.refetch();
                if (!settings) void settingsQuery.refetch();
              }
            : undefined
        }
      />
    );
  const focus = params.get("focus");
  const active = focus === "pairing" ? "devices" : focus || tab;
  const clients = status.clients ?? [];
  const enabled = clients.filter((c) => c.supported && c.enabled).map((c) => clientDisplayName(c.id));
  const panels = [
    {
      value: "devices",
      label: t("设备与配对"),
      content: (
        <div className={styles.panels} data-focus="devices">
          <div data-focus="pairing">
            <PairingCard status={status} />
          </div>
          <Button variant="link" onClick={() => setTab("clients")}>
            {t("开放的客户端")} · {enabled.join("、") || t("未开放")} ›
          </Button>
          <WebRemotePreview />
        </div>
      ),
    },
    {
      value: "clients",
      label: t("客户端权限"),
      content: (
        <div data-focus="clients">
          <TitledCard
            title={t("开放的客户端")}
            action={<span className={styles.hint}>{t("所有客户端共用已配对的手机，无需重复扫码")}</span>}
          >
            <div className={harnessStyles.cardBody}>
              {clients
                .filter((client) => client.supported)
                .map((client) => {
                  const name = clientDisplayName(client.id);
                  const badgeClass = client.connected ? harnessStyles.statusSuccess : harnessStyles.takeoverStatus;
                  return (
                    <SettingRow
                      key={client.id}
                      title={name}
                      description={t("开放后，已配对手机可同步会话历史、收发消息与浏览工作区文件")}
                      control={
                        <div className={styles.clientControl}>
                          <span className={badgeClass}>{clientStatusText(client, Boolean(status?.running))}</span>
                          <Switch
                            checked={client.enabled}
                            disabled={!client.supported || updateSettings.isPending || !settings}
                            label={t("开放 {client} 远控", { client: name })}
                            onChange={(checked) => void toggleClientExposed(client.id, checked)}
                          />
                        </div>
                      }
                    />
                  );
                })}
              {clients.some((c) => !c.supported) && (
                <SettingRow
                  title={t("即将支持")}
                  control={clients
                    .filter((c) => !c.supported)
                    .map((c) => clientDisplayName(c.id))
                    .join("、")}
                />
              )}
            </div>
          </TitledCard>
        </div>
      ),
    },
    { value: "notify", label: t("通知"), content: <div data-focus="notify">{notificationCard}</div> },
    {
      value: "network",
      label: t("网络与中继"),
      content: (
        <div className={styles.panels} data-focus="network">
          <TitledCard
            title={t("网络与中继设置")}
            action={
              <Button
                variant="primary"
                disabled={!settingsDirty || updateSettings.isPending}
                onClick={saveNetworkSettings}
              >
                {t("保存网络配置")}
              </Button>
            }
          >
            <div className={harnessStyles.cardBody}>
              <SettingRow
                title={t("局域网发现（mDNS）")}
                description={t("在同一 Wi-Fi 下广播本机，支持手机「附近的电脑」秒发现与局域网直连")}
                control={
                  <Switch
                    checked={lanDiscovery}
                    label={t("局域网发现（mDNS）")}
                    onChange={(value) => {
                      setEditing(true);
                      setLanDiscovery(value);
                    }}
                  />
                }
              />
              <div className={styles.grid}>
                <FormField label={t("本机显示名称")}>
                  <TextInput
                    value={deviceName}
                    onChange={(e) => {
                      setEditing(true);
                      setDeviceName(e.target.value);
                    }}
                    placeholder={t("留空使用本机名称")}
                  />
                </FormField>
                <FormField label={t("中继模式")}>
                  <Select
                    value={relayMode}
                    options={relayModeOptions}
                    ariaLabel={t("中继模式")}
                    onChange={(v) => {
                      setEditing(true);
                      setRelayMode(v as RemoteRelayMode);
                    }}
                  />
                </FormField>
                {relayMode === "custom" && (
                  <FormField
                    label={t("自建 iroh-relay 地址")}
                    hint={t("参考仓库 deploy/iroh-relay 一键部署，中继仅转发密文")}
                  >
                    <TextInput
                      value={customRelayUrl}
                      onChange={(e) => {
                        setEditing(true);
                        setCustomRelayUrl(e.target.value);
                      }}
                      placeholder="https://relay.example.com"
                    />
                  </FormField>
                )}
                {relayMode === "direct_only" && (
                  <>
                    <FormField label={t("固定 UDP 端口（1024–65535）")}>
                      <TextInput
                        value={directUdpPort}
                        onChange={(e) => {
                          setEditing(true);
                          setDirectUdpPort(e.target.value);
                        }}
                        placeholder="47200"
                      />
                    </FormField>
                    <FormField
                      label={[
                        t("公网地址 / DDNS（可选）"),
                        settings?.public_address && settings.public_address === publicAddress && t("已配置"),
                      ]
                        .filter(Boolean)
                        .join(" · ")}
                    >
                      <TextInput
                        value={publicAddress}
                        onChange={(e) => {
                          setEditing(true);
                          setPublicAddress(e.target.value);
                        }}
                        placeholder="home.example.com:47200"
                      />
                    </FormField>
                  </>
                )}
              </div>
            </div>
          </TitledCard>
          <TitledCard title={t("连接信息")}>
            <div>
              <SettingRow
                title={t("本机设备指纹（Ed25519）")}
                description={t("手机通过此公钥与电脑端到端加密通信，换 IP 或切网自动续连")}
                control={<span className={styles.mono}>{status?.fingerprint ?? "—"}</span>}
                stackOnNarrow
              />
              <SettingRow
                title={t("当前中继节点")}
                description={t("中继仅盲转发 QUIC/TLS 1.3 密文，看不到任何代码与对话内容")}
                control={
                  <span className={styles.mono}>
                    {status?.relays.length ? status.relays.join(", ") : t("仅直连 / 未连接中继")}
                  </span>
                }
                stackOnNarrow
              />
            </div>
          </TitledCard>
        </div>
      ),
    },
    {
      value: "audit",
      label: t("操作记录"),
      content: (
        <div data-focus="audit">
          <TitledCard title={t("手机端近期操作审计")}>
            <div className={harnessStyles.cardBody}>
              {status?.audit_log?.length ? (
                status.audit_log.map((entry, idx) => (
                  <SettingRow
                    key={`${entry.timestamp_ms}-${idx}`}
                    title={`${entry.device_name} · ${auditActionLabel(entry.action)}`}
                    description={entry.summary}
                    control={<span className={styles.mono}>{formatAuditTime(entry.timestamp_ms)}</span>}
                  />
                ))
              ) : (
                <p
                  className={harnessStyles.takeoverStatus}
                  style={{ margin: 0, padding: "12px 0", textAlign: "left", whiteSpace: "normal" }}
                >
                  {t("暂无手机端操作记录。")}
                </p>
              )}
            </div>
          </TitledCard>
        </div>
      ),
    },
  ];
  return (
    <>
      <PageActions position="left">
        <div className={harnessStyles.takeoverActions}>
          <span className={harnessStyles.takeoverStatus} data-taken={status?.running || undefined}>
            {t("手机 App")} · {status.running ? t("运行中") : t("未开启")}
          </span>
          <Switch
            checked={Boolean(settings?.enabled)}
            disabled={updateSettings.isPending || !settings}
            label={t("开启手机远控")}
            onChange={toggleEnabled}
          />
        </div>
      </PageActions>
      <PageContent
        title={t("远程控制")}
        scrollKey={active}
        sections={[
          {
            key: "remote",
            estimatedHeight: 450,
            content: (
              <>
                {status.error && (
                  <p role="alert" className={harnessStyles.statusDanger}>
                    {status.error}
                  </p>
                )}
                <Tabs value={active} onChange={setTab} items={panels} />
              </>
            ),
          },
        ]}
      />
    </>
  );
}
