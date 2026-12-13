import { DEFAULT_TOKEN_PRICING, usePricing, useSetPricing } from "../../api/settings";
import { SettingRow } from "../../ui/SettingRow";
import { Switch } from "../../ui/Switch";
import { useMessage } from "../../ui/message";

export function ValueEstimationSettingsRow() {
  const { data: savedPricing } = usePricing();
  const setPricing = useSetPricing();
  const pricing = savedPricing ?? DEFAULT_TOKEN_PRICING;
  const message = useMessage();

  const toggleEnabled = async (enabled: boolean) => {
    try {
      await setPricing.mutateAsync({ ...pricing, enabled });
      message(enabled ? t("已开启价值估算") : t("已关闭价值估算"));
    } catch (cause) {
      message(cause instanceof Error ? cause.message : String(cause));
    }
  };

  return (
    <SettingRow
      title={<strong>{t("启用价值估算")}</strong>}
      description={t("默认关闭；开启后在概览页按下方单价估算 Token 费用，单位：美元 / 百万 Token。")}
      control={
        <Switch
          label={t("启用价值估算")}
          checked={pricing.enabled}
          disabled={setPricing.isPending}
          onChange={(checked) => void toggleEnabled(checked)}
        />
      }
    />
  );
}
