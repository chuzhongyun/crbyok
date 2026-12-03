import type { ReactNode } from "react";
import styles from "./SegmentedGroup.module.scss";

export function SegmentedGroup({
  ariaLabel,
  className,
  children,
}: {
  ariaLabel?: string;
  className?: string;
  children: ReactNode;
}) {
  return (
    <div className={[styles.group, className].filter(Boolean).join(" ")} role={ariaLabel ? "group" : undefined} aria-label={ariaLabel}>
      {children}
    </div>
  );
}
