import { useState, type RefObject } from "react";
import { Icon } from "../../ui/Icon";
import { windowCloseIcon, navBellIcon } from "../../ui/icons";
import { Modal } from "../../ui/Modal";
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
  triggerRef: RefObject<HTMLButtonElement | null>;
  onOpen: (notice: SidebarNotice) => void;
  onDismiss: (notice: SidebarNotice) => void;
};

export function NoticeSidebar({
  announcements,
  promotions,
  activeKey,
  dismissingKey,
  readMap,
  triggerRef,
  onOpen,
  onDismiss,
}: NoticeSidebarProps) {
  const [open, setOpen] = useState(false);
  if (announcements.length === 0 && promotions.length === 0) return null;

  const unread = (notice: SidebarNotice) =>
    readMap[noticeKey(notice.kind, notice.item.id)] !== noticeFingerprint(notice);
  const hasUnread = announcements.some((item) => unread({ kind: "announcement", item }))
    || promotions.some((item) => unread({ kind: "promotion", item }));
  const title = t("公告与推广");
  const label = hasUnread ? title + " · " + t("未读") : title;

  const renderItem = (notice: SidebarNotice) => {
    const key = noticeKey(notice.kind, notice.item.id);
    const isAnnouncement = notice.kind === "announcement";
    const isRead = !unread(notice);
    const canDismiss = notice.item.dismissible !== false;
    const { target } = notice.item;
    return <div key={key} className={styles.menuSlotContainer}>
      <button
        type="button"
        className={isAnnouncement ? `${styles.menuSlot} ${styles.announcementSlot}` : styles.menuSlot}
        title={`${target.title}\n${target.description}`}
        aria-label={`${target.title}，${target.description}${isRead ? "" : `，${t("未读")}`}`}
        aria-haspopup="dialog"
        aria-expanded={activeKey === key}
        aria-controls={activeKey === key ? "menu-notice-dialog" : undefined}
        onClick={() => { setOpen(false); onOpen(notice); }}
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

  return (
    <>
      <button
        type="button"
        ref={triggerRef}
        className={styles.bell}
        title={label}
        aria-label={label}
        aria-haspopup="dialog"
        aria-expanded={open}
        aria-controls={open ? "sidebar-notices" : undefined}
        onClick={() => setOpen(true)}
      >
        <Icon icon={navBellIcon} size="1.2em" />
        {hasUnread && <span className={styles.unreadDot} aria-hidden="true" />}
      </button>
      <Modal id="sidebar-notices" compact open={open} title={title} closeLabel={t("关闭")} onClose={() => setOpen(false)}>
        <div className={styles.menuSlots}>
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
        </div>
      </Modal>
    </>
  );
}
