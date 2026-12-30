import type { RemotePathKind, RemoteStatus } from "../../api/generated";
import { useRemoveRemoteDevice } from "../../api/remote";
import { Button } from "../../ui/Button";
import { useState } from "react";
import { ConfirmDialog } from "../../ui/ConfirmDialog";
import { useMessage } from "../../ui/message";
import harnessStyles from "../harnesses/HarnessPage.module.scss";
import styles from "./RemoteControlPage.module.scss";

function pathLabel(kind: RemotePathKind | null | undefined): string {
  switch (kind) {
    case "lan_direct":
      return t("局域网直连");
    case "p2p_direct":
      return t("P2P 直连");
    case "relay":
      return t("经中继");
    default:
      return t("已连接");
  }
}

export function DevicesCard({ status }: { status: RemoteStatus }) {
  const removeDevice = useRemoveRemoteDevice();
  const message = useMessage();

  const [target, setTarget] = useState<RemoteStatus["devices"][number]>();
  return (
    <>
      <div className={styles.stack}>
        {status.devices.map((device) => (
          <div
            key={device.device_id}
            style={{
              display: "flex",
              alignItems: "center",
              justifyContent: "space-between",
              gap: 12,
              padding: "10px 0",
              borderTop: "1px solid var(--oa-border-subtle)",
            }}
          >
            <div className={styles.stack}>
              <div className={harnessStyles.cardActions}>
                <strong style={{ overflowWrap: "anywhere" }}>{device.name}</strong>
                <span className={device.online ? harnessStyles.statusSuccess : harnessStyles.takeoverStatus}>
                  {device.online
                    ? `${pathLabel(device.path_kind)}${device.rtt_ms != null ? ` · ${device.rtt_ms}ms` : ""}`
                    : t("离线")}
                </span>
              </div>
              <span className={styles.hint} title={device.device_id}>
                {device.platform.toLowerCase() === "ios" ? "iOS" : device.platform}
              </span>
            </div>
            <Button variant="secondary" disabled={removeDevice.isPending} onClick={() => setTarget(device)}>
              {t("撤销配对")}
            </Button>
          </div>
        ))}
      </div>
      {target && (
        <ConfirmDialog
          open
          title={t("撤销配对")}
          confirmLabel={t("撤销配对")}
          busy={removeDevice.isPending}
          onCancel={() => setTarget(undefined)}
          onConfirm={() => {
            void removeDevice
              .mutateAsync(target.device_id)
              .then(() => {
                setTarget(undefined);
                message(t("已取消该设备的配对"));
              })
              .catch((cause) => message(cause instanceof Error ? cause.message : String(cause)));
          }}
        >
          {t("确定撤销与「{name}」的配对吗？", { name: target.name })}
        </ConfirmDialog>
      )}
    </>
  );
}
