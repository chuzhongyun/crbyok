import type { ReactNode } from "react";
import styles from "./StatusBadge.module.scss";

export type StatusTone = "neutral" | "info" | "success" | "warning" | "danger";

export function StatusBadge({
  tone = "neutral",
  size = "md",
  className,
  children,
}: {
  tone?: StatusTone;
  size?: "sm" | "md";
  className?: string;
  children: ReactNode;
}) {
  return (
    <span className={[styles.badge, size === "sm" && styles.sm, styles[tone], className].filter(Boolean).join(" ")}>
      {children}
    </span>
  );
}
