import type { ReactNode } from "react";
import styles from "./SettingRow.module.scss";

export function SettingRow({
  title,
  description,
  control,
  stackOnNarrow = false,
  className,
}: {
  title: ReactNode;
  description?: ReactNode;
  control: ReactNode;
  stackOnNarrow?: boolean;
  className?: string;
}) {
  return (
    <div className={[styles.row, stackOnNarrow && styles.stackOnNarrow, className].filter(Boolean).join(" ")}>
      <div className={styles.copy}>
        <span className={styles.title}>{title}</span>
        {description && <small className={styles.description}>{description}</small>}
      </div>
      <div className={styles.control}>{control}</div>
    </div>
  );
}
