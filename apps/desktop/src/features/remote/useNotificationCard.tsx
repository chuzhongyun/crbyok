import { useDraftGuard } from "../../routes/useDestination";
import { useEffect, useMemo, useState } from "react";
import type { RemoteDeviceStatus, RemoteNotifyProvider } from "../../api/generated";
import { useRemoteNotify, useTestRemoteNotify, useUpdateRemoteNotify } from "../../api/remote";
import { Button } from "../../ui/Button";
import { FormField, SecretTextInput, TextInput } from "../../ui/FormControls";
import { Select } from "../../ui/Select";
import { SettingRow } from "../../ui/SettingRow";
import { Switch } from "../../ui/Switch";
import { TitledCard } from "../../ui/TitledCard";
import { useMessage } from "../../ui/message";
import harnessStyles from "../harnesses/HarnessPage.module.scss";
import styles from "./RemoteControlPage.module.scss";

// Hold the form in the page so virtual scrolling never discards an unfinished edit.
export function useNotificationCard(devices: RemoteDeviceStatus[]) {
  const notifyQuery = useRemoteNotify();
  const updateNotify = useUpdateRemoteNotify();
  const testNotify = useTestRemoteNotify();
  const message = useMessage();

  const notify = notifyQuery.data ?? null;

  const [endpoints, setEndpoints] = useState<Record<string, string>>({});
  const [showTitle, setShowTitle] = useState(false);
  const [notifyEnabled, setNotifyEnabled] = useState(false);
  const [notifyProvider, setNotifyProvider] = useState<RemoteNotifyProvider>("none");
  const [notifyUrl, setNotifyUrl] = useState("");
  const [notifySecret, setNotifySecret] = useState("");
  const [clearNotifySecret, setClearNotifySecret] = useState(false);
  const [notifyNeedsInput, setNotifyNeedsInput] = useState(true);
  const [notifyTurnDone, setNotifyTurnDone] = useState(true);

  useEffect(() => {
    if (!notify) return;
    setEndpoints(notify.device_endpoints ?? {});
    setShowTitle(Boolean(notify.show_title));
    setNotifyEnabled(notify.enabled);
    setNotifyProvider(notify.provider);
    setNotifyUrl(notify.endpoint_url);
    setNotifyNeedsInput(notify.notify_needs_input);
    setNotifyTurnDone(notify.notify_turn_done);
    setNotifySecret("");
    setClearNotifySecret(false);
  }, [notify]);

  const notifyProviderOptions = useMemo(
    () => [
      { value: "none", label: t("不启用外部推送") },
      { value: "bark", label: t("Bark（iPhone 零证书锁屏推送）") },
      { value: "ntfy", label: "ntfy" },
      { value: "webhook", label: t("自定义 Webhook") },
    ],
    [],
  );

  const notifyDirty = Boolean(
    notify &&
      (notify.enabled !== notifyEnabled ||
        Boolean(notify.show_title) !== showTitle ||
        JSON.stringify(notify.device_endpoints ?? {}) !== JSON.stringify(endpoints) ||
        notify.provider !== notifyProvider ||
        notify.endpoint_url !== notifyUrl ||
        notify.notify_needs_input !== notifyNeedsInput ||
        notify.notify_turn_done !== notifyTurnDone ||
        notifySecret.trim().length > 0 ||
        clearNotifySecret),
  );

  useDraftGuard(notifyDirty);
  const saveNotifySettings = async () => {
    try {
      await updateNotify.mutateAsync({
        enabled: notifyEnabled,
        device_endpoints: Object.fromEntries(
          Object.entries(endpoints)
            .filter(([id, url]) => url.trim() && devices.some((d) => d.device_id === id))
            .map(([id, url]) => [id, url.trim()]),
        ),
        show_title: showTitle,
        provider: notifyProvider,
        endpoint_url: notifyUrl,
        notify_needs_input: notifyNeedsInput,
        notify_turn_done: notifyTurnDone,
        secret: notifySecret.trim() ? notifySecret.trim() : null,
        clear_secret: clearNotifySecret,
      });
      message(t("后台通知配置已保存"));
    } catch (cause) {
      message(cause instanceof Error ? cause.message : String(cause), { duration: 5000 });
    }
  };

  const handleTestNotify = async () => {
    try {
      await testNotify.mutateAsync();
      message(t("测试通知已发送"));
    } catch (cause) {
      message(cause instanceof Error ? cause.message : String(cause), { duration: 5000 });
    }
  };

  const applyNotifyPreset = (preset: "bark" | "ntfy") => {
    setNotifyEnabled(true);
    setNotifyProvider(preset);
    if (preset === "bark") {
      if (!notifyUrl.trim() || notifyUrl.includes("ntfy.sh")) {
        setNotifyUrl("https://api.day.app/<your-bark-key>");
      }
    } else if (!notifyUrl.trim() || notifyUrl.includes("api.day.app")) {
      const rand = Math.random().toString(36).slice(2, 8);
      setNotifyUrl(`https://ntfy.sh/crbyok-${rand}`);
    }
  };

  return (
    <TitledCard
      title={t("后台锁屏通知（零证书方案）")}
      action={
        <div className={harnessStyles.cardActions}>
          <Button
            variant="secondary"
            disabled={
              notifyDirty ||
              testNotify.isPending ||
              notifyProvider === "none" ||
              (!notifyUrl.trim() && !Object.keys(endpoints).length)
            }
            onClick={handleTestNotify}
          >
            {t("发送测试通知")}
          </Button>
          <Button variant="primary" disabled={!notifyDirty || updateNotify.isPending} onClick={saveNotifySettings}>
            {t("保存通知配置")}
          </Button>
        </div>
      }
    >
      <div className={harnessStyles.cardBody}>
        <SettingRow
          title={t("启用后台锁屏推送")}
          description={t("需配置 Bark、ntfy 或 Webhook。通知可打开对应电脑的会话，仍需联网同步后手动确认。")}
          control={<Switch checked={notifyEnabled} label={t("启用后台锁屏推送")} onChange={setNotifyEnabled} />}
        />
        <SettingRow
          title={t("快速配置模板")}
          description={t("一键预填常用零证书推送渠道参数，替换占位 Key 后保存即可测试")}
          control={
            <div className={harnessStyles.cardActions}>
              <Button variant="secondary" onClick={() => applyNotifyPreset("bark")}>
                {t("Bark 模板")}
              </Button>
              <Button variant="secondary" onClick={() => applyNotifyPreset("ntfy")}>
                {t("ntfy 模板")}
              </Button>
            </div>
          }
          stackOnNarrow
        />
        <div className={styles.grid}>
          <FormField label={t("推送渠道")}>
            <Select
              value={notifyProvider}
              options={notifyProviderOptions}
              ariaLabel={t("推送渠道")}
              onChange={(v) => setNotifyProvider(v as RemoteNotifyProvider)}
            />
          </FormField>
          <FormField label={t("推送接口地址")}>
            <TextInput
              value={notifyUrl}
              onChange={(e) => setNotifyUrl(e.target.value)}
              placeholder={
                notifyProvider === "bark"
                  ? "https://api.day.app/<your-bark-key>"
                  : notifyProvider === "ntfy"
                    ? "https://ntfy.sh/<your-topic>"
                    : "https://example.com/webhook"
              }
            />
          </FormField>
          <FormField label={t("鉴权令牌（可选，留空保持已保存凭据）")}>
            <SecretTextInput
              value={notifySecret}
              onChange={(e) => {
                setNotifySecret(e.target.value);
                if (e.target.value) setClearNotifySecret(false);
              }}
              placeholder={notify?.has_secret ? t("已配置令牌，输入新值可替换") : t("可选 Bearer Token")}
            />
          </FormField>
        </div>
        <SettingRow
          title={t("在通知中显示会话标题")}
          description={t(
            "默认只显示事件类型。填写任一设备地址后，仅向已填地址的后台设备推送，使用上方渠道，不附带共享令牌。",
          )}
          control={<Switch checked={showTitle} label={t("在通知中显示会话标题")} onChange={setShowTitle} />}
        />
        {devices.map((device) => (
          <FormField key={device.device_id} label={t("{name} 的独立通知地址", { name: device.name })}>
            <TextInput
              value={endpoints[device.device_id] ?? ""}
              onChange={(e) => setEndpoints({ ...endpoints, [device.device_id]: e.target.value })}
            />
          </FormField>
        ))}
        <SettingRow
          title={t("等待工具审批或提问时通知")}
          control={
            <Switch
              checked={notifyNeedsInput}
              label={t("等待工具审批或提问时通知")}
              onChange={setNotifyNeedsInput}
            />
          }
        />
        <SettingRow
          title={t("Cursor 回合完成时通知")}
          control={
            <Switch checked={notifyTurnDone} label={t("Cursor 回合完成时通知")} onChange={setNotifyTurnDone} />
          }
        />
      </div>
    </TitledCard>
  );
}
