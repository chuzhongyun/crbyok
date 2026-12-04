import type { RefObject } from "react";
import { Icon } from "../../ui/Icon";
import { windowCloseIcon } from "../../ui/icons";
import { ProtectedImage } from "./ProtectedImage";
import { noticeFingerprint, noticeKey } from "./state";
import type { AnnouncementItem, PromotionItem, SidebarNotice } from "./types";
import styles from "./Notices.module.scss";

type NoticeSidebarProps = {
  announcements: AnnouncementItem[];
  promotions: PromotionItem[];
  activeKey?: string;
  dismissingKey?: string;
  readMap: Readonly<Record<string, string>>;
  triggerRefs: RefObject<Map<string, HTMLButtonElement>>;
  onOpen: (notice: SidebarNotice) => void;
  onDismiss: (notice: SidebarNotice) => void;
};

export function NoticeSidebar({
  announcements,
  promotions,
  activeKey,
  dismissingKey,
  readMap,
  triggerRefs,
  onOpen,
  onDismiss,
}: NoticeSidebarProps) {
  if (announcements.length === 0 && promotions.length === 0) return null;

  const renderItem = (notice: SidebarNotice) => {
    const key = noticeKey(notice.kind, notice.item.id);
    const isAnnouncement = notice.kind === "announcement";
    const isRead = readMap[key] === noticeFingerprint(notice);
    const canDismiss = notice.item.dismissible !== false;
    const { target } = notice.item;
    return <div key={key} className={styles.menuSlotContainer}>
      <button
        ref={(node) => {
          if (node) triggerRefs.current.set(key, node);
          else triggerRefs.current.delete(key);
        }}
        type="button"
        className={isAnnouncement ? `${styles.menuSlot} ${styles.announcementSlot}` : styles.menuSlot}
        title={`${target.title}\n${target.description}`}
        aria-label={`${target.title}，${target.description}${isRead ? "" : `，${t("未读")}`}`}
        aria-haspopup="dialog"
        aria-expanded={activeKey === key}
        aria-controls={activeKey === key ? "menu-notice-dialog" : undefined}
        onClick={() => onOpen(notice)}
      >
        {!isRead && <span className={styles.unreadDot} aria-hidden="true" />}
        {target.imageUrl?.trim() && (
          <ProtectedImage className={styles.menuImage} src={target.imageUrl} alt="" />
        )}
        <div className={styles.menuCopy}>
          <span className={styles.menuTitle}>{target.title}</span>
          {target.description && (
            <span className={styles.menuSubtitle}>{target.description}</span>
          )}
        </div>
      </button>
      {canDismiss && <button
        type="button"
        className={styles.menuDismiss}
        aria-label={`${isAnnouncement ? t("不再显示公告") : t("不再显示广告")}：${target.title}`}
        aria-haspopup="dialog"
        aria-expanded={dismissingKey === key}
        aria-controls={dismissingKey === key ? "dismiss-notice-dialog" : undefined}
        onClick={() => onDismiss(notice)}
      >
        <Icon icon={windowCloseIcon} size="1em" />
      </button>}
    </div>;
  };

  return <div className={styles.menuSlots} aria-label={t("公告与推广")}>
    {announcements.length > 0 && (
      <section className={styles.noticeSection} aria-label={t("公告")}>
        <div className={styles.sectionLabel}>{t("公告")}</div>
        {announcements.map((item) => renderItem({ kind: "announcement", item }))}
      </section>
    )}
    {promotions.length > 0 && (
      <section className={styles.noticeSection} aria-label={t("推广")}>
        <div className={styles.sectionLabel}>{t("推广")}</div>
        {promotions.map((item) => renderItem({ kind: "promotion", item }))}
      </section>
    )}
  </div>;
}
