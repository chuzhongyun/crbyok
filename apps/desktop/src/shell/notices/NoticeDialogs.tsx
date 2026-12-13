import { useEffect, useRef } from "react";
import { createPortal } from "react-dom";
import controls from "../../ui/Controls.module.scss";
import { Icon } from "../../ui/Icon";
import { windowCloseIcon } from "../../ui/icons";
import { Modal } from "../../ui/Modal";
import { ProtectedImage } from "./ProtectedImage";
import type { AnnouncementItem, NoticeAction, SidebarNotice } from "./types";
import styles from "./Notices.module.scss";

export function FloatingCard({
  notice,
  trigger,
  onClose,
  onAction,
}: {
  notice: SidebarNotice;
  trigger: HTMLButtonElement | null;
  onClose: () => void;
  onAction: (action: NoticeAction) => void;
}) {
  const dialog = useRef<HTMLDivElement>(null);
  const isAnnouncement = notice.kind === "announcement";
  const badgeLabel = isAnnouncement ? t("公告") : t("推广");
  const closeLabel = isAnnouncement ? t("关闭公告") : t("关闭广告");
  const { content } = notice.item;
  const heroImageUrl = content.imageUrl?.trim() ?? "";
  const details = content.details ?? [];
  const buttons = content.buttons ?? [];

  useEffect(() => {
    dialog.current?.focus();
    const onPointerDown = (e: PointerEvent) => {
      const target = e.target as Node;
      if (!dialog.current?.contains(target) && !trigger?.contains(target)) onClose();
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.preventDefault();
      onClose();
      trigger?.focus();
    };
    document.addEventListener("pointerdown", onPointerDown);
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown);
      document.removeEventListener("keydown", onKeyDown);
    };
  }, [onClose, trigger]);

  return createPortal(<div
    id="menu-notice-dialog"
    ref={dialog}
    className={styles.floatingCard}
    role="dialog"
    aria-modal="false"
    aria-label={content.title}
    tabIndex={-1}
  >
    {heroImageUrl ? (
      <div className={styles.hero}>
        <ProtectedImage src={heroImageUrl} alt="" />
        <span className={styles.badge}>{badgeLabel}</span>
        <button type="button" className={styles.close} aria-label={closeLabel} onClick={() => { onClose(); trigger?.focus(); }}>
          <Icon icon={windowCloseIcon} size="1.1em" />
        </button>
      </div>
    ) : (
      <div className={styles.headerCompact}>
        <span className={`${styles.badge} ${styles.badgeCompact}`}>{badgeLabel}</span>
        <button type="button" className={`${styles.close} ${styles.closeCompact}`} aria-label={closeLabel} onClick={() => { onClose(); trigger?.focus(); }}>
          <Icon icon={windowCloseIcon} size="1.1em" />
        </button>
      </div>
    )}
    <div className={`${styles.body} scroll-shadow-bottom`}>
      <div className={styles.intro}>
        <h2>{content.title}</h2>
        {content.description && <p>{content.description}</p>}
      </div>
      {details.map((detail, index) => (
        <div key={`${index}-${detail.label}`} className={styles.detail}>
          <h3>{detail.label}</h3>
          <p>{detail.value}</p>
        </div>
      ))}
    </div>
    {buttons.length > 0 && (
      <div className={styles.footer}>
        {buttons.map((btn, index) => (
          <button key={`${index}-${btn.label}`} type="button" onClick={() => { onClose(); onAction(btn.action); }}>
            {btn.label}
          </button>
        ))}
      </div>
    )}
  </div>, document.body);
}

export function AnnouncementModal({
  announcement,
  onAcknowledge,
  onDismiss,
  onAction,
}: {
  announcement: AnnouncementItem | null;
  onAcknowledge: (item: AnnouncementItem) => void;
  onDismiss: (item: AnnouncementItem) => void;
  onAction: (action: NoticeAction) => void;
}) {
  if (!announcement) return null;
  const { content } = announcement;
  const heroImageUrl = content.imageUrl?.trim() ?? "";
  const details = content.details ?? [];
  const buttons = content.buttons ?? [];
  const canDismissSidebar = Boolean(announcement.keepInSidebar) && announcement.dismissible !== false;

  return (
    <Modal
      id="announcement-modal"
      open
      title={content.title}
      closeLabel={t("我知道了")}
      onClose={() => onAcknowledge(announcement)}
      secondaryAction={canDismissSidebar ? (
        <button type="button" className={controls.secondary} onClick={() => onDismiss(announcement)}>
          {t("不再显示")}
        </button>
      ) : undefined}
    >
      <div className={styles.modalBody}>
        <div className={styles.modalHeading}>
          <span className={styles.modalBadge}>{t("公告")}</span>
          {announcement.target.description && (
            <p className={styles.modalSubtitle}>{announcement.target.description}</p>
          )}
        </div>
        {heroImageUrl && (
          <div className={styles.modalHero}>
            <ProtectedImage src={heroImageUrl} alt="" />
          </div>
        )}
        {content.description && <p className={styles.modalDesc}>{content.description}</p>}
        {details.map((detail, index) => (
          <div key={`${index}-${detail.label}`} className={styles.detail}>
            <h3>{detail.label}</h3>
            <p>{detail.value}</p>
          </div>
        ))}
        {buttons.length > 0 && (
          <div className={styles.modalActions}>
            {buttons.map((btn, index) => (
              <button
                key={`${index}-${btn.label}`}
                type="button"
                className={index === 0 ? controls.primary : controls.secondary}
                onClick={() => onAction(btn.action)}
              >
                <span>{btn.label}</span>
                <span aria-hidden="true">↗</span>
              </button>
            ))}
          </div>
        )}
      </div>
    </Modal>
  );
}
