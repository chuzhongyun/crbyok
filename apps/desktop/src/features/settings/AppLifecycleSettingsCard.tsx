import { useEffect, useState } from "react";
import { useDesktopSettings, useSetDockIconMode, useSetSilentStart } from "../../api/settings";
import type { DockIconMode } from "../../api/generated";
import {
  hasDockVisibilitySetting,
  hasNativeAppLifecycle,
  readAutostart,
  writeAutostart,
} from "../../app/native/appLifecycle";
import { Button } from "../../ui/Button";
import { Select } from "../../ui/Select";
import { Switch } from "../../ui/Switch";
import { TitledCard } from "../../ui/TitledCard";
import { useMessage } from "../../ui/message";
import styles from "./AppLifecycleSettingsCard.module.scss";

export function AppLifecycleSettingsCard() {
  const message = useMessage();
  const native = hasNativeAppLifecycle();
  const dockVisibilitySetting = hasDockVisibilitySetting();
  const [autostart, setAutostart] = useState(false);
  const [loadingAutostart, setLoadingAutostart] = useState(native);
  const desktop = useDesktopSettings(native);
  const silentStart = useSetSilentStart();
  const dockMode = useSetDockIconMode();
  const busy = silentStart.isPending || dockMode.isPending || desktop.isFetching;

  useEffect(() => {
    let disposed = false;
    if (native) {
      void readAutostart()
        .then((enabled) => { if (!disposed) setAutostart(enabled); })
        .catch((cause) => message(cause instanceof Error ? cause.message : String(cause)))
        .finally(() => { if (!disposed) setLoadingAutostart(false); });
    }
    return () => { disposed = true; };
  }, [message, native]);

  const toggleAutostart = async (enabled: boolean) => {
    try {
      setLoadingAutostart(true);
      await writeAutostart(enabled);
      setAutostart(await readAutostart());
      message(enabled ? t("已开启开机启动") : t("已关闭开机启动"));
    } catch (cause) {
      message(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setLoadingAutostart(false);
    }
  };

  const toggleSilentStart = async (enabled: boolean) => {
    try {
      await silentStart.mutateAsync(enabled);
      message(enabled ? t("已开启静默启动") : t("已关闭静默启动"));
    } catch (cause) {
      message(cause instanceof Error ? cause.message : String(cause));
    }
  };

  const changeDockIconMode = async (mode: DockIconMode) => {
    if (mode === desktop.data?.dock_icon_mode) return;
    try {
      await dockMode.mutateAsync(mode);
      message(
        mode === "always"
          ? t("已设为始终显示 Dock 栏图标")
          : mode === "hide_when_closed"
            ? t("已设为关闭窗口后隐藏 Dock 栏图标")
            : t("已设为始终隐藏 Dock 栏图标"),
      );
    } catch (cause) {
      message(cause instanceof Error ? cause.message : String(cause));
    }
  };

  return (
    <TitledCard title={t("应用设置")}>
      <div className={styles.row}>
        <div>
          <strong>{t("开机启动")}</strong>
          <small>{t("登录系统后自动启动 CR BYOK。")}</small>
        </div>
        <Switch
          checked={autostart}
          disabled={!native || loadingAutostart}
          label={t("开机启动")}
          onChange={(enabled) => void toggleAutostart(enabled)}
        />
      </div>
      {native && !desktop.data && (autostart || dockVisibilitySetting) && (
        <div className={styles.row}>
          {desktop.isError
            ? <Button size="small" onClick={() => void desktop.refetch()}>{t("重试")}</Button>
            : <small role="status">{t("加载中…")}</small>}
        </div>
      )}
      {autostart && desktop.data && <div className={styles.row}>
        <div>
          <strong>{t("静默启动")}</strong>
          <small>{t("开机启动时不显示主窗口，仅保留系统托盘图标。")}</small>
        </div>
        <Switch
          checked={desktop.data.silent_start}
          disabled={busy}
          label={t("静默启动")}
          onChange={(enabled) => void toggleSilentStart(enabled)}
        />
      </div>}
      {dockVisibilitySetting && desktop.data && <div className={styles.row}>
        <div>
          <strong>{t("在 Dock 栏显示")}</strong>
          <small>{t("控制 macOS Dock 栏与 ⌘-Tab 中的应用图标显示方式；隐藏后仍可通过菜单栏图标打开应用。")}</small>
        </div>
        <div className={styles.modeControl}>
          <Select
            value={desktop.data.dock_icon_mode}
            disabled={busy}
            ariaLabel={t("在 Dock 栏显示")}
            options={[
              { value: "always", label: t("始终显示") },
              { value: "hide_when_closed", label: t("关闭窗口后隐藏") },
              { value: "never", label: t("始终隐藏") },
            ]}
            onChange={(next) => void changeDockIconMode(next as DockIconMode)}
          />
        </div>
      </div>}
    </TitledCard>
  );
}
