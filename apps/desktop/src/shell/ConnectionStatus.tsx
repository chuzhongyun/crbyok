import { useEffect, useState } from "react";
import { currentAppVersion } from "../app/native/appLifecycle";
import { copyTextToClipboard } from "../api/client";
import { Icon } from "../ui/Icon";
import { informationOutlineIcon } from "../ui/icons";
import { Modal } from "../ui/Modal";
import { Button } from "../ui/Button";
import { useMessage } from "../ui/message";
import { useConnection } from "./ConnectionProvider";
import styles from "./ConnectionStatus.module.scss";

export function ConnectionStatus() {
  const { kind, history } = useConnection();
  const [visible, setVisible] = useState(!document.hidden);
  useEffect(() => {
    const sync = () => setVisible(!document.hidden);
    document.addEventListener("visibilitychange", sync);
    return () => document.removeEventListener("visibilitychange", sync);
  }, []);
  if (!visible) return null;
  if (kind !== "ready") return <Waiting />;
  if (history === "recovering" || history === "unavailable")
    return <div role="status" className={styles.status}>{history === "recovering"
      ? t("历史恢复中，配置只读") : t("历史不可用，配置只读")}</div>;
  return null;
}

function Waiting() {
  const { kind, instanceId, retry } = useConnection();
  const [since] = useState(() => performance.now());
  const [delay, setDelay] = useState(0);
  const [open, setOpen] = useState(false);
  const message = useMessage();
  useEffect(() => {
    const short = window.setTimeout(() => setDelay(1), 800);
    const long = window.setTimeout(() => setDelay(2), 8000);
    return () => {
      clearTimeout(short);
      clearTimeout(long);
    };
  }, []);
  const reason =
    kind === "mismatch"
      ? t("前端资源与本地服务版本不一致，请重新启动或重新安装应用。")
      : kind === "rejected"
        ? t("无法验证本地服务，请重试")
        : kind === "failed"
          ? t("本地服务启动失败")
          : kind === "unavailable"
            ? t("无法读取本地服务状态")
            : kind === "reconnecting" && instanceId
              ? t("正在重新连接，数据可能已过期")
              : "";
  if (!reason && !delay && !open) return null;
  const title = reason || (delay === 2 ? t("连接时间较长") : t("正在连接本地服务"));
  const detail = kind === "mismatch" ? reason : t("请稍后重试。若保存时连接中断，请先刷新并核对结果。");
  const copy = async () => {
    try {
      const version = await currentAppVersion();
      await copyTextToClipboard(
        ["CR BYOK", version, kind, Math.round(performance.now() - since) + " ms", title, detail].join(" · "),
      );
      message(t("已复制"));
    } catch {
      message(t("复制失败"));
    }
  };
  return (
    <div aria-live="polite" className={styles.region}>
      <button className={styles.status} type="button" aria-label={title} title={title} onClick={() => setOpen(true)}>
        <Icon icon={informationOutlineIcon} size="1.15em" />
        <span>{title}</span>
      </button>
      <Modal
        open={open}
        title={title}
        onClose={() => setOpen(false)}
        compact
        submitLabel={t("重试")}
        onSubmit={() => {
          setOpen(false);
          retry();
        }}
        secondaryAction={<Button onClick={() => void copy()}>{t("复制诊断摘要")}</Button>}
      >
        {kind !== "mismatch" && <p>{detail}</p>}
      </Modal>
    </div>
  );
}
