import { useEffect, useState } from "react";
import type { DockIconMode } from "../../api/generated";
import {
  hasDockVisibilitySetting,
  hasNativeAppLifecycle,
  readAutostart,
  readDesktopSettings,
  writeAutostart,
  writeDockIconMode,
  writeSilentStart,
} from "../../app/native/appLifecycle";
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
  const [silentStart, setSilentStart] = useState(false);
  const [dockIconMode, setDockIconMode] = useState<DockIconMode>("always");
  const [loadingDesktopSettings, setLoadingDesktopSettings] = useState(native);

  useEffect(() => {
    let disposed = false;
    if (native) {
      void readAutostart()
        .then((enabled) => { if (!disposed) setAutostart(enabled); })
        .catch((cause) => message(cause instanceof Error ? cause.message : String(cause)))
        .finally(() => { if (!disposed) setLoadingAutostart(false); });
      void readDesktopSettings()
        .then((settings) => {
          if (disposed) return;
          setSilentStart(settings.silent_start);
          setDockIconMode(settings.dock_icon_mode);
        })
        .catch(() => {})
        .finally(() => {
          if (disposed) return;
          setLoadingDesktopSettings(false);
        });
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
      setLoadingDesktopSettings(true);
      await writeSilentStart(enabled);
      setSilentStart(enabled);
      message(enabled ? t("已开启静默启动") : t("已关闭静默启动"));
    } catch (cause) {
      message(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setLoadingDesktopSettings(false);
    }
  };

  const changeDockIconMode = async (mode: DockIconMode) => {
    if (mode === dockIconMode) return;
    try {
      setLoadingDesktopSettings(true);
      await writeDockIconMode(mode);
      setDockIconMode(mode);
      message(
        mode === "always"
          ? t("已设为始终显示 Dock 栏图标")
          : mode === "hide_when_closed"
            ? t("已设为关闭窗口后隐藏 Dock 栏图标")
            : t("已设为始终隐藏 Dock 栏图标"),
      );
    } catch (cause) {
      message(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setLoadingDesktopSettings(false);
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
      {autostart && <div className={styles.row}>
        <div>
          <strong>{t("静默启动")}</strong>
          <small>{t("开机启动时不显示主窗口，仅保留系统托盘图标。")}</small>
        </div>
        <Switch
          checked={silentStart}
          disabled={!native || loadingDesktopSettings}
          label={t("静默启动")}
          onChange={(enabled) => void toggleSilentStart(enabled)}
        />
      </div>}
      {dockVisibilitySetting && <div className={styles.row}>
        <div>
          <strong>{t("在 Dock 栏显示")}</strong>
          <small>{t("控制 macOS Dock 栏与 ⌘-Tab 中的应用图标显示方式；隐藏后仍可通过菜单栏图标打开应用。")}</small>
        </div>
        <div className={styles.modeControl}>
          <Select
            value={dockIconMode}
            disabled={loadingDesktopSettings}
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
