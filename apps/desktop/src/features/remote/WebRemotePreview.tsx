import { Icon } from "../../ui/Icon";
import { lockKeyholeIcon } from "../../ui/icons";
import { StatusBadge } from "../../ui/StatusBadge";
import styles from "./RemoteControlPage.module.scss";

// Keep the live WebRemoteCard unmounted while browser access is in testing.
// No account data, enrollment codes or actionable controls sit in the preview.
export function WebRemotePreview() {
  return (
    <div className={styles.webLock}>
      <Icon icon={lockKeyholeIcon} />
      <span>{t("Web 浏览器")}</span>
      <StatusBadge tone="info" size="sm">
        {t("测试版")}
      </StatusBadge>
      <span>{t("Web 远控暂未开放")}</span>
    </div>
  );
}
