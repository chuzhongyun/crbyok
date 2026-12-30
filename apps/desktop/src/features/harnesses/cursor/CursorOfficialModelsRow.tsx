import type { CursorHarnessStatus, CursorOfficialModels } from "../../../api/generated";
import { useSetCursorOfficialModels } from "../../../api/harness";
import { Select } from "../../../ui/Select";
import { useMessage } from "../../../ui/message";
import styles from "../HarnessPage.module.scss";

export function CursorOfficialModelsRow({ status, disabled }: {
  status: CursorHarnessStatus | null;
  disabled: boolean;
}) {
  const update = useSetCursorOfficialModels();
  const message = useMessage();

  const options = [
    { value: "show_all", label: t("全部显示") },
    { value: "hide_auto", label: t("仅隐藏 Auto") },
    { value: "auto_only", label: t("仅保留 Auto") },
    { value: "hide_all", label: t("全部隐藏") },
  ] satisfies { value: CursorOfficialModels; label: string }[];

  const change = async (value: string) => {
    const mode = options.find((option) => option.value === value)?.value;
    if (!mode || mode === status?.official_models) return;
    try {
      const next = await update.mutateAsync(mode);
      message(next.proxy_url
        ? t("模型显示偏好已保存。若列表未刷新，请在任务结束后重启 Cursor。")
        : t("模型显示偏好已保存，下次开启接管时生效。"));
    } catch (cause) {
      message(cause instanceof Error ? cause.message : String(cause), { duration: 5000 });
    }
  };

  return (
    <div className={styles.row}>
      <div className={styles.rowLabel}>
        <strong>{t("Cursor 官方模型")}</strong>
        <small>{t("仅控制官方模型的显示，不影响 BYOK 和插件模型。")}</small>
        {status?.enabled_models === 0 && (
          <small>{t("当前没有可用的本地模型。选择「全部隐藏」后，模型列表将为空。")}</small>
        )}
      </div>
      <div className={styles.officialModelsControl}>
        <Select
          ariaLabel={t("Cursor 官方模型")}
          value={status?.official_models ?? "show_all"}
          options={options}
          disabled={!status || disabled || update.isPending}
          onChange={(value) => void change(value)}
        />
      </div>
    </div>
  );
}
