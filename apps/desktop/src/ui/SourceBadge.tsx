import styles from "./SourceBadge.module.scss";

export function SourceBadge({
  label,
  compact = false,
  title,
}: {
  label: string;
  compact?: boolean;
  title?: string;
}) {
  return (
    <span
      className={[styles.badge, compact && styles.compact].filter(Boolean).join(" ")}
      title={title ?? label}
    >
      {label}
    </span>
  );
}
