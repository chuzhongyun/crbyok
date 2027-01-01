import { useCursorErrorSettings, useUpdateCursorErrorSettings } from "../../../api/settings";
import { Switch } from "../../../ui/Switch";
import { TitledCard } from "../../../ui/TitledCard";
import { useMessage } from "../../../ui/message";
import styles from "../HarnessPage.module.scss";

export function CursorErrorSettingsCard() {
  const settingsQuery = useCursorErrorSettings();
  const updateSettings = useUpdateCursorErrorSettings();
  const message = useMessage();
  const localizeEnabled = settingsQuery.data?.localize_enabled ?? true;
  const busy = settingsQuery.isPending || updateSettings.isPending;

  const toggle = async (enabled: boolean) => {
    try {
      await updateSettings.mutateAsync({ localize_enabled: enabled });
      message(enabled ? t("已开启本地化 Cursor 错误提示") : t("已关闭本地化 Cursor 错误提示"));
    } catch (cause) {
      message(cause instanceof Error ? cause.message : String(cause));
    }
  };

  return (
    <TitledCard title={t("错误提示")}>
      <div className={styles.cardBody}>
        <label className={styles.row}>
          <span className={styles.rowLabel}>
            <strong>{t("本地化 Cursor 错误提示")}</strong>
            <small>{t("保留原始报错，在非英文界面补充排查建议。")}</small>
          </span>
          <Switch
            label={t("本地化 Cursor 错误提示")}
            checked={localizeEnabled}
            disabled={busy}
            onChange={(checked) => void toggle(checked)}
          />
        </label>
      </div>
    </TitledCard>
  );
}
