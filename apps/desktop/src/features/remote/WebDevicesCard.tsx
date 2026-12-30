import type { WebConnectionView } from "../../api/generated";
import { Button } from "../../ui/Button";
import { SettingRow } from "../../ui/SettingRow";

export function WebDevicesCard({
  devices,
  busy,
  disconnect,
}: {
  devices: WebConnectionView[];
  busy: boolean;
  disconnect: (id: string) => void;
}) {
  return (
    <>
      {devices.map((d) => (
        <SettingRow
          key={d.id}
          title={d.name}
          description={t("已连接")}
          control={
            <Button disabled={busy} onClick={() => disconnect(d.id)}>
              {t("断开")}
            </Button>
          }
        />
      ))}
    </>
  );
}
