import { useEffect, useState } from "react";
import { useAboutConfig } from "../../api/about";
import { openExternalUrl } from "../../api/client";
import type { AboutLink } from "../../api/generated";
import {
  currentAppVersion,
  hasNativeAppLifecycle,
} from "../../app/native/appLifecycle";
import {
  preferences,
  useUpdateMode,
  type UpdateMode,
} from "../../app/preferences";
import { updateStore, useUpdateStore } from "../../app/updateStore";
import { useI18n } from "../../i18n/store";
import { Button } from "../../ui/Button";
import controls from "../../ui/Controls.module.scss";
import { Icon } from "../../ui/Icon";
import { refreshIcon } from "../../ui/icons";
import { formatBytes, ProgressBar } from "../../ui/ProgressBar";
import { Select } from "../../ui/Select";
import { SettingRow } from "../../ui/SettingRow";
import { TitledCard } from "../../ui/TitledCard";
import { useMessage } from "../../ui/message";
import styles from "./AppLifecycleSettingsCard.module.scss";
import { LegalNoticesCard } from "./LegalNoticesCard";

function formatLastChecked(timestamp: number, locale: string): string {
  return new Intl.DateTimeFormat(locale, {
    month: "short",
    day: "numeric",
    weekday: "short",
    hour: "numeric",
    minute: "2-digit",
  }).format(timestamp);
}

async function openProjectUrl(url: string): Promise<void> {
  if (hasNativeAppLifecycle()) {
    await openExternalUrl(url);
    return;
  }
  window.open(url, "_blank", "noopener,noreferrer");
}

export function AboutSettingsSection() {
  const { locale } = useI18n();
  const message = useMessage();
  const native = hasNativeAppLifecycle();
  const updateMode = useUpdateMode();
  const {
    availableVersion,
    downloadedVersion,
    downloadedBytes,
    totalBytes,
    lastCheckedAt,
    checking,
    downloading,
    installing,
  } = useUpdateStore();
  const aboutQuery = useAboutConfig(locale);
  const [version, setVersion] = useState("…");

  useEffect(() => {
    let disposed = false;
    void currentAppVersion().then((next) => {
      if (!disposed) setVersion(next);
    });
    return () => {
      disposed = true;
    };
  }, []);

  const remoteContent = aboutQuery.data?.content;

  const localLinks: AboutLink[] = [
    {
      id: "website",
      title: t("官方网站"),
      description: "https://crbyok.cznova.com/",
      actionLabel: t("访问官网"),
      url: "https://crbyok.cznova.com/",
    },
    {
      id: "github",
      title: "GitHub",
      description: "https://github.com/chuzhongyun/crbyok",
      actionLabel: t("打开仓库"),
      url: "https://github.com/chuzhongyun/crbyok",
    },
    {
      id: "qq-group",
      title: t("QQ 交流群"),
      description: "1129453441",
      actionLabel: t("加入 Q 群"),
      url: "https://qm.qq.com/q/iUWS4FLR2U",
    },
  ];

  const links = remoteContent?.links && remoteContent.links.length > 0 ? remoteContent.links : localLinks;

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

  const handleOpenLink = async (url: string) => {
    try {
      await openProjectUrl(url);
    } catch (cause) {
      message(cause instanceof Error ? cause.message : String(cause));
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

  return (
    <>
      <TitledCard title={t("版本与更新")}>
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
      </TitledCard>

      <LegalNoticesCard />

      <TitledCard title={t("相关链接")}>
        {links.map((item) => (
          <SettingRow
            key={item.id}
            title={<strong>{item.title}</strong>}
            description={item.description || item.url}
            control={
              <Button variant="link" onClick={() => void handleOpenLink(item.url)}>
                {item.actionLabel}
              </Button>
            }
          />
        ))}
      </TitledCard>
    </>
  );
}
