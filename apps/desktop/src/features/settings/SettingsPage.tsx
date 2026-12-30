import { ShortcutGroup, ShortcutLink } from "../../shell/Shortcuts";
import { menuIcon, historyIcon } from "../../shell/directory";
import { navSettingsIcon, refreshIcon } from "../../ui/icons";
import { usePageTab } from "../../routes/useDestination";
import { ConnectedRegion } from "../../shell/ConnectedRegion";
import { PendingContent } from "../../shell/RoutePlaceholder";
import { ConnectedSettings } from "./ConnectedSettings";
import { useUpdateMode } from "../../app/preferences";
import { Select } from "../../ui/Select";
import { PageActions } from "../../shell/PageActions";
import { PageContent } from "../../shell/layout/PageContent";
import { useUpdateStore } from "../../app/updateStore";
import { AppearanceSettingsCard } from "./AppearanceSettingsCard";
import { SegmentedGroup } from "../../ui/SegmentedGroup";
import styles from "./SettingsPage.module.scss";
import lifecycleStyles from "./AppLifecycleSettingsCard.module.scss";

export type SettingsSection = "general" | "network" | "privacy" | "storage" | "advanced" | "about";

export function SettingsPage() {
  const updateMode = useUpdateMode();
  const { availableVersion } = useUpdateStore();
  const hasAppUpdate = updateMode !== "off" && Boolean(availableVersion);
  const [current, setSection] = usePageTab("section");
  const section: SettingsSection = ["network", "privacy", "storage", "advanced", "about"].includes(current)
    ? (current as SettingsSection)
    : "general";

  const content = (
    <div className={styles.page}>
      <div className={styles.page} hidden={section !== "general"}>
        <ShortcutGroup>
          <ShortcutLink to="/directory" icon={menuIcon}>{t("外观与导航")}</ShortcutLink>
          <ShortcutLink to="/directory?tab=preferences" icon={navSettingsIcon}>{t("操作偏好")}</ShortcutLink>
          <ShortcutLink to="/setup" icon={refreshIcon}>{t("重新运行配置引导")}</ShortcutLink>
          <ShortcutLink to="/history" icon={historyIcon}>{t("操作历史")}</ShortcutLink>
        </ShortcutGroup>
        <AppearanceSettingsCard />
      </div>
      <ConnectedRegion
        controls
        needsHistory={section !== "general"}
        fallback={section !== "general" && <PendingContent />}
      >
        <ConnectedSettings section={section} setSection={setSection} />
      </ConnectedRegion>
    </div>
  );
  const categories: { value: SettingsSection; label: string }[] = [
    { value: "general", label: t("常规") },
    { value: "network", label: t("网络与端口") },
    { value: "privacy", label: t("隐私与脱敏") },
    { value: "storage", label: t("存储与数据") },
    { value: "advanced", label: t("运行与诊断") },
    { value: "about", label: t("关于与更新") },
  ];
  return (
    <>
      <PageActions position="left">
        <div className={styles.compactCategories}>
          <Select
            ariaLabel={t("设置分类")}
            options={categories}
            value={section}
            onChange={(value) => setSection(value as SettingsSection)}
          />
          {hasAppUpdate && <span className={lifecycleStyles.updateDot} aria-hidden="true" />}
        </div>
        <div className={styles.allCategories}>
          <SegmentedGroup ariaLabel={t("设置分类")}>
            {categories.map(({ value, label }) => (
              <button
                key={value}
                type="button"
                className={styles.cardActions}
                aria-pressed={section === value}
                onClick={() => setSection(value)}
              >
                {label}
                {value === "about" && hasAppUpdate && (
                  <span className={lifecycleStyles.updateDot} aria-hidden="true" />
                )}
              </button>
            ))}
          </SegmentedGroup>
        </div>
      </PageActions>
      <PageContent
        scrollKey={section}
        title={t("设置")}
        sections={[{ key: "settings", estimatedHeight: 1800, content }]}
      />
    </>
  );
}
