import { useEffect, useMemo, useRef } from "react";
import { createPortal } from "react-dom";
import { Icon } from "../../ui/Icon";
import { windowCloseIcon } from "../../ui/icons";
import { VirtualList } from "../../ui/VirtualList";
import { ProtectedImage } from "./ProtectedImage";
import type { AdAction, AdSlot } from "./types";
import styles from "./Ads.module.scss";

type AdTextSection =
  | { key: "intro"; kind: "intro" }
  | { key: string; kind: "detail"; label: string; value: string };

type FloatingAdProps = {
  ad: AdSlot;
  trigger: HTMLButtonElement | null;
  onClose: () => void;
  onAction: (action: AdAction) => void;
};

export function FloatingAd({ ad, trigger, onClose, onAction }: FloatingAdProps) {
  const dialog = useRef<HTMLDivElement>(null);
  const isAnnouncement = ad.kind === "announcement";
  const badgeLabel = isAnnouncement ? t("公告") : t("推广");
  const closeLabel = isAnnouncement ? t("关闭公告") : t("关闭广告");
  const heroImageUrl = ad.content.imageUrl?.trim() ?? "";
  const details = ad.content.details ?? [];
  const button = ad.content.button ?? null;
  const textSections = useMemo<AdTextSection[]>(() => [
    { key: "intro", kind: "intro" },
    ...details.map((detail, index) => ({
      key: `detail-${index}-${detail.label}`,
      kind: "detail" as const,
      label: detail.label,
      value: detail.value,
    })),
  ], [details]);

  useEffect(() => {
    dialog.current?.focus();
    const handlePointerDown = (event: PointerEvent) => {
      const target = event.target as Node;
      if (!dialog.current?.contains(target) && !trigger?.contains(target)) onClose();
    };
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      onClose();
      trigger?.focus();
    };
    document.addEventListener("pointerdown", handlePointerDown);
    document.addEventListener("keydown", handleKeyDown);
    return () => {
      document.removeEventListener("pointerdown", handlePointerDown);
      document.removeEventListener("keydown", handleKeyDown);
    };
  }, [onClose, trigger]);

  return createPortal(<div
    id="menu-ad-dialog"
    ref={dialog}
    className={styles.floatingAd}
    role="dialog"
    aria-modal="false"
    aria-label={ad.content.title}
    tabIndex={-1}
  >
    {heroImageUrl ? (
      <div className={styles.hero}>
        <ProtectedImage src={heroImageUrl} alt="" />
        <span className={styles.promotionLabel}>{badgeLabel}</span>
        <button type="button" className={styles.close} aria-label={closeLabel} onClick={() => { onClose(); trigger?.focus(); }}>
          <Icon icon={windowCloseIcon} size="1.1em" />
        </button>
      </div>
    ) : (
      <div className={styles.headerCompact}>
        <span className={styles.promotionLabelCompact}>{badgeLabel}</span>
        <button type="button" className={styles.closeCompact} aria-label={closeLabel} onClick={() => { onClose(); trigger?.focus(); }}>
          <Icon icon={windowCloseIcon} size="1.1em" />
        </button>
      </div>
    )}
    <VirtualList
      items={textSections}
      itemKey="key"
      estimatedItemHeight={58}
      itemGap={12}
      className={`${styles.body} scroll-shadow-bottom`}
      contentClassName={styles.bodyContent}
    >
      {(section) => section.kind === "intro"
        ? <div className={styles.intro}>
          <h2>{ad.content.title}</h2>
          {ad.content.description && <p>{ad.content.description}</p>}
        </div>
        : <div className={styles.detail}>
          <h3>{section.label}</h3>
          <p>{section.value}</p>
        </div>}
    </VirtualList>
    {button && (
      <div className={styles.footer}>
        <button type="button" onClick={() => { onClose(); onAction(button.action); }}>{button.label}</button>
      </div>
    )}
  </div>, document.body);
}
