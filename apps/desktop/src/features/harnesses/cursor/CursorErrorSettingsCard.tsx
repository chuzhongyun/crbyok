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
        <div className={styles.row}>
          <div className={styles.rowLabel}>
            <strong>{t("本地化 Cursor 错误提示")}</strong>
            <small>{t("默认开启；在非英文界面下为常见上游与网络错误补充易懂原因和排查建议，并在下方完整保留原始报错。英文界面始终原样透传。")}</small>
          </div>
          <Switch
            label={t("本地化 Cursor 错误提示")}
            checked={localizeEnabled}
            disabled={busy}
            onChange={(checked) => void toggle(checked)}
          />
        </div>
      </div>
    </TitledCard>
  );
}
