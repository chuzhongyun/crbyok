import { useEffect, useState } from "react";
import type { DockIconMode } from "../../api/generated";
import {
  currentAppVersion,
  hasDockVisibilitySetting,
  hasNativeAppLifecycle,
  readAutostart,
  readDesktopSettings,
  writeAutostart,
  writeDockIconMode,
  writeSilentStart,
} from "../../app/native/appLifecycle";
import {
  preferences,
  useAccountDisplayMode,
  useUpdateMode,
  type AccountDisplayMode,
  type UpdateMode,
} from "../../app/preferences";
import { updateStore, useUpdateStore } from "../../app/updateStore";
import { useI18n } from "../../i18n/store";
import { Button } from "../../ui/Button";
import controls from "../../ui/Controls.module.scss";
import { Icon } from "../../ui/Icon";
import { formatBytes, ProgressBar } from "../../ui/ProgressBar";
import { refreshIcon } from "../../ui/icons";
import { Select } from "../../ui/Select";
import { Switch } from "../../ui/Switch";
import { TitledCard } from "../../ui/TitledCard";
import { useMessage } from "../../ui/message";
import { CursorAutoUpdateRow } from "./CursorAutoUpdateRow";
import styles from "./AppLifecycleSettingsCard.module.scss";

function formatLastChecked(timestamp: number, locale: string): string {
  return new Intl.DateTimeFormat(locale, {
    month: "short",
    day: "numeric",
    weekday: "short",
    hour: "numeric",
    minute: "2-digit",
  }).format(timestamp);
}

export function AppLifecycleSettingsCard() {
  const message = useMessage();
  const { locale } = useI18n();
  const native = hasNativeAppLifecycle();
  const dockVisibilitySetting = hasDockVisibilitySetting();
  const updateMode = useUpdateMode();
  const accountDisplayMode = useAccountDisplayMode();
  const { availableVersion, downloadedVersion, downloadedBytes, totalBytes, lastCheckedAt, checking, downloading, installing } = useUpdateStore();
  const [version, setVersion] = useState("…");
  const [autostart, setAutostart] = useState(false);
  const [loadingAutostart, setLoadingAutostart] = useState(native);
  const [silentStart, setSilentStart] = useState(false);
  const [dockIconMode, setDockIconMode] = useState<DockIconMode>("always");
  const [loadingDesktopSettings, setLoadingDesktopSettings] = useState(native);

  useEffect(() => {
    let disposed = false;
    void currentAppVersion().then((next) => { if (!disposed) setVersion(next); });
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

  const checkUpdate = async () => {
    if (updateMode === "off") return;
    try {
      const nextVersion = await updateStore.check({ autoDownload: updateMode === "auto" });
      if (!nextVersion) {
        message(t("当前已是最新版本"));
      } else if (updateStore.getSnapshot().downloadedVersion === nextVersion) {
        message(t("新版本 {version} 已下载，可重启安装", { version: nextVersion }));
      } else {
        message(t("发现新版本 {version}", { version: nextVersion }));
      }
    } catch (cause) {
      const error = cause instanceof Error ? cause.message : String(cause);
      message(t("检查更新失败：{error}", { error }));
    }
  };

  const updateNow = async () => {
    try {
      await updateStore.install();
    } catch (cause) {
      const error = cause instanceof Error ? cause.message : String(cause);
      message(t("安装更新失败：{error}", { error }));
    }
  };

  const updatesEnabled = updateMode !== "off";
  const showInstall = updatesEnabled && Boolean(availableVersion);
  const transferActive = downloading || (installing && !downloadedVersion && downloadedBytes > 0);
  const downloadPercent =
    transferActive && totalBytes && totalBytes > 0
      ? Math.min(100, Math.round((downloadedBytes / totalBytes) * 100))
      : null;
  const transferText =
    transferActive && totalBytes && totalBytes > 0
      ? `${t("正在下载 {downloaded} / {total}", { downloaded: formatBytes(downloadedBytes), total: formatBytes(totalBytes) })} (${downloadPercent}%)`
      : transferActive && downloadedBytes > 0
        ? t("正在下载 {downloaded}", { downloaded: formatBytes(downloadedBytes) })
        : `${t("下载中…")} ${availableVersion ?? ""}`;
  const versionDetail = transferActive
    ? `${version} · ${transferText}`
    : updatesEnabled && downloadedVersion
      ? `${version} · ${t("新版本 {version} 已下载，可重启安装", { version: downloadedVersion })}`
      : updatesEnabled && availableVersion
        ? `${version} · ${t("发现新版本 {version}", { version: availableVersion })}`
        : lastCheckedAt
          ? `${version} · ${t("上次检查：{time}", { time: formatLastChecked(lastCheckedAt, locale) })}`
          : `${version} · ${t("尚未检查")}`;

  return <>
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
      <div className={styles.row}>
        <div>
          <strong>{t("插件账号显示")}</strong>
          <small>{t("控制插件账号名称的隐私打码方式，不影响套餐与额度显示。")}</small>
        </div>
        <div className={styles.modeControl}>
          <Select
            value={accountDisplayMode}
            ariaLabel={t("插件账号显示")}
            options={[
              { value: "partial", label: t("部分打码") },
              { value: "full", label: t("全部显示") },
              { value: "blur", label: t("完全打码") },
            ]}
            onChange={(next) => preferences.setAccountDisplayMode(next as AccountDisplayMode)}
          />
        </div>
      </div>
    </TitledCard>
    <TitledCard title={t("更新")}>
      <div className={styles.row}>
        <div style={{ flex: 1 }}>
          <strong>{t("当前版本")}</strong>
          <small>{versionDetail}</small>
          {(downloading || installing) && <ProgressBar value={downloadPercent} />}
        </div>
        {showInstall
          ? <Button size="small" variant="primary" disabled={installing || downloading} onClick={() => void updateNow()}>
              {installing
                ? t("安装中…")
                : downloadedVersion
                  ? t("重启并安装")
                  : t("下载并安装")}
              <span className={styles.updateDot} aria-hidden="true" />
            </Button>
          : <Button size="small" disabled={!native || !updatesEnabled || checking || downloading} onClick={() => void checkUpdate()}>
              <Icon icon={refreshIcon} size="1em" className={checking ? controls.spin : undefined} />
              {checking ? t("检查中…") : t("检查更新")}
            </Button>}
      </div>
      <div className={styles.row}>
        <div>
          <strong>{t("更新方式")}</strong>
          <small>{t("控制 CR BYOK 是否自动检查并下载新版本。")}</small>
        </div>
        <div className={styles.modeControl}>
          <Select
            value={updateMode}
            ariaLabel={t("更新方式")}
            options={[
              { value: "auto", label: t("自动检查并下载") },
              { value: "manual", label: t("仅手动检查") },
              { value: "off", label: t("关闭") },
            ]}
            onChange={(next) => preferences.setUpdateMode(next as UpdateMode)}
          />
        </div>
      </div>
      <CursorAutoUpdateRow className={styles.row} />
    </TitledCard>
  </>;
}
