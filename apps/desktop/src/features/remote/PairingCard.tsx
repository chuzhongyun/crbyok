import { DevicesCard } from "./DevicesCard";
import type { RemoteStatus } from "../../api/generated";
import {
  useApproveRemotePairing,
  useCancelRemotePairing,
  useRejectRemotePairing,
  useStartRemotePairing,
} from "../../api/remote";
import { copyTextToClipboard } from "../../api/client";
import { Button } from "../../ui/Button";
import { TitledCard } from "../../ui/TitledCard";
import { useMessage } from "../../ui/message";
import harnessStyles from "../harnesses/HarnessPage.module.scss";
import styles from "./RemoteControlPage.module.scss";

export function PairingCard({ status }: { status: RemoteStatus | null }) {
  const startPairing = useStartRemotePairing();
  const cancelPairing = useCancelRemotePairing();
  const approvePairing = useApproveRemotePairing();
  const rejectPairing = useRejectRemotePairing();
  const message = useMessage();

  const report = (cause: unknown) =>
    message(cause instanceof Error ? cause.message : String(cause), { duration: 5000 });

  const handleStartPairing = async () => {
    try {
      await startPairing.mutateAsync();
      message(t("配对二维码已生成，10 分钟内有效"));
    } catch (cause) {
      report(cause);
    }
  };

  const handleCopyPairingLink = async () => {
    const uri = status?.active_qr?.uri;
    if (!uri) return;
    try {
      await copyTextToClipboard(uri);
      message(t("配对链接已复制到剪贴板"));
    } catch (cause) {
      report(cause);
    }
  };

  return (
    <TitledCard
      title={status?.devices.length ? t("已配对手机") : t("配对新手机")}
      action={
        <div className={harnessStyles.cardActions}>
          {status?.active_qr ? (
            <>
              <Button variant="secondary" onClick={handleCopyPairingLink}>
                {t("复制配对链接")}
              </Button>
              <Button
                variant="secondary"
                disabled={cancelPairing.isPending}
                onClick={() => void cancelPairing.mutateAsync().catch(report)}
              >
                {t("关闭配对")}
              </Button>
            </>
          ) : (
            <Button variant="primary" disabled={startPairing.isPending} onClick={handleStartPairing}>
              {status?.devices.length ? t("配对新手机") : t("显示配对二维码")}
            </Button>
          )}
        </div>
      }
    >
      <div className={harnessStyles.cardBody}>
        {status?.pending_pairing && (
          <div className={styles.safety}>
            <strong>{t("正在核对设备：{name}", { name: status.pending_pairing.name })}</strong>
            <p
              className={harnessStyles.takeoverStatus}
              style={{ margin: 0, textAlign: "left", whiteSpace: "normal" }}
            >
              {t("请确认手机上显示的 4 组安全码与下方完全一致，以防中间人攻击：")}
            </p>
            <div className={styles.code}>{status.pending_pairing.safety_code}</div>
            {status.pending_pairing.approval_required && (
              <div className={harnessStyles.cardActions}>
                <Button
                  variant="primary"
                  disabled={approvePairing.isPending}
                  onClick={() => void approvePairing.mutateAsync().catch(report)}
                >
                  {t("安全码一致，允许配对")}
                </Button>
                <Button
                  variant="secondary"
                  disabled={rejectPairing.isPending}
                  onClick={() => void rejectPairing.mutateAsync().catch(report)}
                >
                  {t("拒绝")}
                </Button>
              </div>
            )}
          </div>
        )}

        {status?.active_qr ? (
          <div className={harnessStyles.cardActions} style={{ flexWrap: "wrap", padding: "12px 0", gap: 16 }}>
            <div
              className={styles.qr}
              aria-label={t("手机配对二维码")}
              dangerouslySetInnerHTML={{ __html: status.active_qr.svg }}
            />
            <div className={styles.stack}>
              <strong>{t("使用 CR BYOK 手机 App 扫码配对")}</strong>
              <p
                className={harnessStyles.takeoverStatus}
                style={{ margin: 0, textAlign: "left", whiteSpace: "normal" }}
              >
                {t(
                  "打开手机端 CR BYOK App，选择「扫码配对」或在同局域网「附近的电脑」中选择本机。配对码 10 分钟后自动失效。",
                )}
              </p>
              <div className={styles.mono}>{status.active_qr.uri.slice(0, 72)}…</div>
            </div>
          </div>
        ) : status?.devices.length || status?.pending_pairing ? null : (
          <p
            className={harnessStyles.takeoverStatus}
            style={{ margin: 0, padding: "12px 0", textAlign: "left", whiteSpace: "normal" }}
          >
            {t("用手机 App 扫码配对。同一局域网下，也可以在「附近的电脑」中选择本机。")}
          </p>
        )}
        {!!status?.devices.length && <DevicesCard status={status} />}
      </div>
    </TitledCard>
  );
}
