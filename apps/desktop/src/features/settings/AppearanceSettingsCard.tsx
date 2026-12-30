import {
  preferences,
  useAccountDisplayMode,
  useCursorDisplayNameMode,
  usePreferences,
  type AccountDisplayMode,
  type CursorDisplayNameMode,
} from "../../app/preferences";
import { setLocalePreference, useI18n, type LocalePreference } from "../../i18n/store";
import { Button } from "../../ui/Button";
import { Select } from "../../ui/Select";
import { SettingRow } from "../../ui/SettingRow";
import { TitledCard } from "../../ui/TitledCard";
import { themeOptions } from "../../design/theme";
import styles from "./AppearanceSettingsCard.module.scss";

export function AppearanceSettingsCard() {
  const { theme, mode } = usePreferences();
  const accountDisplayMode = useAccountDisplayMode();
  const cursorDisplayNameMode = useCursorDisplayNameMode();
  const { preference, locale } = useI18n();

  return (
    <TitledCard title={t("外观与体验")}>
      <SettingRow
        title={<strong>{t("主题")}</strong>}
        control={
          <div className={styles.themeActions}>
            {themeOptions.map(({ id }) => (
              <Button
                className={theme === id ? styles.selected : ""}
                data-scheme={id}
                key={id}
                aria-pressed={theme === id}
                onClick={() => preferences.setTheme(id)}
              >
                {id === "system" ? t("跟随系统主题") : id === "default-dark" ? t("默认暗色") : t("默认亮色")}
              </Button>
            ))}
          </div>
        }
      />
      <SettingRow
        title={<strong>{t("界面语言")}</strong>}
        description={preference === "system" && t("当前语言：{language}", { language: locale === "zh-CN" ? "简体中文" : locale === "pt-BR" ? "Português (Brasil)" : "English" })}
        control={
          <div className={styles.selectControl}>
            <Select
              value={preference}
              ariaLabel={t("界面语言")}
              options={[
                { value: "system", label: t("跟随系统") },
                { value: "zh-CN", label: "简体中文" },
                { value: "en-US", label: "English" },
                { value: "pt-BR", label: "Português (Brasil)" },
              ]}
              onChange={(value) => setLocalePreference(value as LocalePreference)}
            />
          </div>
        }
      />
      <SettingRow
        title={<strong>{t("界面模式")}</strong>}
        description={t("专家模式可配置端口、维护存储。")}
        control={
          <div className={styles.selectControl}>
            <Select
              value={mode}
              ariaLabel={t("界面模式")}
              options={[
                { value: "simple", label: t("简单模式") },
                { value: "expert", label: t("专家模式") },
              ]}
              onChange={(value) => preferences.setMode(value === "expert" ? "expert" : "simple")}
            />
          </div>
        }
      />
      <SettingRow
        title={<strong>{t("插件账号显示")}</strong>}
        description={t("仅隐藏账号名称，套餐与额度仍可见。")}
        control={
          <div className={styles.selectControl}>
            <Select
              value={accountDisplayMode}
              ariaLabel={t("插件账号显示")}
              options={[
                { value: "partial", label: t("部分打码") },
                { value: "full", label: t("全部显示") },
                { value: "blur", label: t("完全打码") },
              ]}
              onChange={(value) => preferences.setAccountDisplayMode(value as AccountDisplayMode)}
            />
          </div>
        }
      />
      <SettingRow
        title={<strong>{t("Cursor 显示名称")}</strong>}
        control={
          <div className={styles.selectControl}>
            <Select
              value={cursorDisplayNameMode}
              ariaLabel={t("Cursor 显示名称")}
              options={[
                { value: "cursor", label: "Cursor" },
                { value: "grok_build", label: "Grok Build" },
              ]}
              onChange={(value) => preferences.setCursorDisplayNameMode(value as CursorDisplayNameMode)}
            />
          </div>
        }
      />
    </TitledCard>
  );
}
