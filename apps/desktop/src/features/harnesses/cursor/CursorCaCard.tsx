import { useEffect, useRef, useState } from "react";
import { controlApi, copyTextToClipboard } from "../../../api/client";
import type {
  CaState,
  CursorHarnessStatus,
  LinuxCaTrustStatus,
} from "../../../api/generated";
import { Button } from "../../../ui/Button";
import { Checkbox } from "../../../ui/Checkbox";
import { ConfirmDialog } from "../../../ui/ConfirmDialog";
import { TitledCard } from "../../../ui/TitledCard";
import { useMessage } from "../../../ui/message";
import styles from "../HarnessPage.module.scss";

function errorText(cause: unknown) {
  return cause instanceof Error ? cause.message : String(cause);
}

function caStateLabel(state: CaState) {
  switch (state) {
    case "ready": return t("已安装并受系统信任");
    case "untrusted": return t("已生成，待系统信任");
    case "missing": return t("尚未生成");
    case "invalid": return t("证书损坏或已失效");
  }
}

function caStateClassName(state: CaState) {
  switch (state) {
    case "ready": return styles.statusSuccess;
    case "invalid": return styles.statusDanger;
    case "untrusted":
    case "missing":
      return styles.statusWarning;
  }
}

export function CursorCaCard({
  status,
  busy: externalBusy = false,
  onRefresh,
}: {
  status: CursorHarnessStatus | null;
  busy?: boolean;
  onRefresh: () => Promise<void>;
}) {
  const message = useMessage();
  const linux = status?.platform === "linux";
  const [trust, setTrust] = useState<LinuxCaTrustStatus | null>(null);
  const [trustError, setTrustError] = useState<string | null>(null);
  const [loadingTrust, setLoadingTrust] = useState(linux);
  const [busyAction, setBusyAction] = useState<"ca" | "trust" | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const [reinstallCaOpen, setReinstallCaOpen] = useState(false);
  const [regenerateCa, setRegenerateCa] = useState(false);
  const [caCommand, setCaCommand] = useState<string | null>(null);
  const [caCopied, setCaCopied] = useState(false);
  const [removeTrustOpen, setRemoveTrustOpen] = useState(false);
  const busyRef = useRef(false);

  useEffect(() => {
    if (!linux) {
      setTrust(null);
      setTrustError(null);
      setLoadingTrust(false);
      return;
    }
    let disposed = false;
    setLoadingTrust(true);
    setTrustError(null);
    void controlApi.harnessLinuxCaStatus()
      .then((next) => { if (!disposed) setTrust(next); })
      .catch((cause) => { if (!disposed) setTrustError(errorText(cause)); })
      .finally(() => { if (!disposed) setLoadingTrust(false); });
    return () => { disposed = true; };
  }, [linux, status?.ca, status?.integration, status?.proxy_url]);

  useEffect(() => {
    if (caCommand === null) return;
    if (status?.ca === "ready") {
      setCaCommand(null);
      message(t("本地 CA 已安装并信任"));
    }
  }, [caCommand, message, status?.ca]);

  const disabled = externalBusy || loadingTrust || busyAction !== null;

  const copyCaCommand = async () => {
    if (!caCommand) return;
    try {
      await copyTextToClipboard(caCommand);
      setCaCopied(true);
      message(t("安装命令已复制"));
      window.setTimeout(() => setCaCopied(false), 2000);
    } catch (cause) {
      message(errorText(cause));
    }
  };

  const reinstallCa = async (regenerate: boolean) => {
    if (busyRef.current) return;
    busyRef.current = true;
    setBusyAction("ca");
    setActionError(null);
    try {
      const result = await controlApi.harnessCursorReinstallCa({ regenerate });
      await onRefresh();
      if (linux) {
        setTrust(await controlApi.harnessLinuxCaStatus());
      }
      setReinstallCaOpen(false);
      setRegenerateCa(false);
      if (result.ca === "ready") {
        setCaCommand(null);
        if (regenerate) {
          message(t("本地 CA 已重新生成并安装信任，请重启 Cursor 使新证书生效。"));
        } else if (result.platform === "linux") {
          message(t("用户 CA 配置已更新，请重启 Cursor。"));
        } else {
          message(t("本地 CA 已重新安装并信任"));
        }
        return;
      }
      if (result.platform !== "linux" && result.ca_install_command) {
        setCaCopied(false);
        setCaCommand(result.ca_install_command);
      }
    } catch (cause) {
      setActionError(errorText(cause));
    } finally {
      busyRef.current = false;
      setBusyAction(null);
    }
  };

  const removeLinuxTrust = async () => {
    if (busyRef.current) return;
    busyRef.current = true;
    setBusyAction("trust");
    setActionError(null);
    try {
      await controlApi.harnessLinuxCaRemove();
      await onRefresh();
      setTrust(await controlApi.harnessLinuxCaStatus());
      setRemoveTrustOpen(false);
      message(t("用户 CA 配置已更新，请重启 Cursor。"));
    } catch (cause) {
      setActionError(errorText(cause));
    } finally {
      busyRef.current = false;
      setBusyAction(null);
    }
  };

  const cardAction = (
    <div className={styles.cardActions}>
      {linux && (trust?.authority_configured || trust?.nss_trusted) && (
        <Button size="small" disabled={disabled} onClick={() => setRemoveTrustOpen(true)}>
          {t("移除用户 CA 配置")}
        </Button>
      )}
      <Button
        size="small"
        disabled={disabled || (linux && !trust?.supported)}
        onClick={() => {
          setRegenerateCa(false);
          setActionError(null);
          setReinstallCaOpen(true);
        }}
      >
        {busyAction === "ca" ? t("正在安装…") : t("重新安装 CA")}
      </Button>
    </div>
  );

  return (
    <>
      <TitledCard title={t("本地 CA 证书")} action={cardAction}>
        <div className={styles.cardBody}>
          <div className={styles.row}>
            <div className={styles.rowLabel}>
              <strong>{t("HTTPS 接管证书")}</strong>
              <small>
                {linux
                  ? t("为当前用户配置 Cursor 的本地 CA，无需管理员权限；更改后需要重启 Cursor。")
                  : t("用于本地 HTTPS 接管；可重新安装系统信任，证书缺失或损坏时会自动重建。")}
              </small>
            </div>
            <div className={styles.rowValue}>
              {status ? (
                <span className={caStateClassName(status.ca)}>
                  {caStateLabel(status.ca)}
                </span>
              ) : (
                <span className={styles.mutedValue}>{t("检查中…")}</span>
              )}
            </div>
          </div>

          {linux && trust && (
            <div className={styles.row}>
              <div className={styles.rowLabel}>
                <strong>{t("用户证书配置")}</strong>
                {!trust.nss_available && <small>{t("未检测到 certutil；仍可通过 Cursor 用户配置使用证书。")}</small>}
                {trust.nss_available && !trust.nss_trusted && trust.authority_configured && (
                  <small>{t("NSS 可选信任未就绪；Cursor 将使用用户证书配置。")}</small>
                )}
                {trust.argv_path && <code className={styles.codePath}>{trust.argv_path}</code>}
              </div>
              <div className={styles.rowValue}>
                <span className={trust.authority_configured ? styles.statusSuccess : styles.statusWarning}>
                  {trust.authority_configured ? t("已就绪") : t("未配置")}
                </span>
              </div>
            </div>
          )}

          {linux && trustError && <p className={styles.errorAlert} role="alert">{trustError}</p>}
          {actionError && <p className={styles.errorAlert} role="alert">{actionError}</p>}
        </div>
      </TitledCard>

      <ConfirmDialog
        open={reinstallCaOpen}
        title={t("重新安装本地 CA？")}
        busy={busyAction === "ca"}
        cancelLabel={t("取消")}
        confirmLabel={busyAction === "ca" ? t("正在安装…") : t("重新安装")}
        onCancel={() => {
          setReinstallCaOpen(false);
          setRegenerateCa(false);
        }}
        onConfirm={() => void reinstallCa(regenerateCa)}
      >
        <div className={styles.dialogBody}>
          <p>{t("默认保留现有本地 CA 证书并重新安装系统信任；若证书文件缺失或已损坏，将自动重新生成。")}</p>
          <Checkbox
            checked={regenerateCa}
            disabled={busyAction === "ca"}
            label={t("重新生成新证书（轮换 CA 密钥，完成后需重启 Cursor）")}
            onChange={setRegenerateCa}
          />
          {actionError && <p className={styles.errorAlert} role="alert">{actionError}</p>}
        </div>
      </ConfirmDialog>

      <ConfirmDialog
        open={caCommand !== null}
        busy={busyAction === "ca"}
        title={t("手动安装本地 CA")}
        cancelLabel={t("关闭")}
        confirmLabel={busyAction === "ca" ? t("等待系统授权…") : t("重试系统授权")}
        onCancel={() => {
          setCaCommand(null);
          void onRefresh();
        }}
        onConfirm={() => void reinstallCa(false)}
      >
        <div className={styles.dialogBody}>
          <strong>{t("系统授权未完成，可重试或改用终端手动安装")}</strong>
          <p>{t("你可以点击“重试系统授权”再次唤起系统弹窗，或复制下方命令到终端执行；安装完成后刷新状态即可生效。")}</p>
          <pre className={styles.commandBox}>{caCommand}</pre>
          <div>
            <Button size="small" onClick={() => void copyCaCommand()}>
              {caCopied ? t("已复制命令") : t("复制安装命令")}
            </Button>
          </div>
        </div>
      </ConfirmDialog>

      <ConfirmDialog
        open={removeTrustOpen}
        title={t("移除用户 CA 配置？")}
        busy={busyAction === "trust"}
        confirmLabel={t("移除")}
        onCancel={() => setRemoveTrustOpen(false)}
        onConfirm={() => void removeLinuxTrust()}
      >
        <div className={styles.dialogBody}>
          <p>{t("移除会关闭 Cursor 接管，并恢复由本应用写入的用户证书配置。请重启 Cursor 使更改生效。")}</p>
          {actionError && <p className={styles.errorAlert} role="alert">{actionError}</p>}
        </div>
      </ConfirmDialog>
    </>
  );
}
