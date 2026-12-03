import { Icon } from "./Icon";
import { resolveProviderIcon } from "../shared/utils/providerIcons";
import styles from "./ProviderIcon.module.scss";

export function ProviderIcon({
  icon,
  baseUrl,
  name,
  size = "md",
  className,
}: {
  icon?: string | null;
  baseUrl: string;
  name: string;
  size?: "sm" | "md" | "lg";
  className?: string;
}) {
  const resolved = resolveProviderIcon(icon, baseUrl, name);
  const sizeClass = size === "sm" ? styles.sm : size === "lg" ? styles.lg : styles.md;
  const classes = [styles.root, sizeClass, className].filter(Boolean).join(" ");

  if (resolved.kind === "image") {
    return (
      <span className={`${classes} ${styles.imageWrap}`} aria-hidden="true">
        <img src={resolved.src} alt="" className={styles.image} />
      </span>
    );
  }
  if (resolved.kind === "svg") {
    return (
      <span className={`${classes} ${styles.svgWrap}`} aria-hidden="true">
        <Icon icon={resolved.icon} size={size === "sm" ? "1.25em" : size === "lg" ? "1.45em" : "1.5em"} />
      </span>
    );
  }
  if (resolved.kind === "emoji") {
    return (
      <span className={`${classes} ${styles.emojiWrap}`} aria-hidden="true">
        {resolved.emoji}
      </span>
    );
  }
  return (
    <span
      className={`${classes} ${styles.monogram}`}
      style={{ backgroundColor: resolved.bg, color: resolved.fg }}
      aria-hidden="true"
    >
      {resolved.text}
    </span>
  );
}
