import type { ReactNode } from "react";
import { Link } from "react-router-dom";
import { Icon, type IconProps } from "../ui/Icon";
import { chevronRightIcon } from "../ui/icons";
import styles from "./Shortcuts.module.scss";

export function ShortcutGroup({ children }: { children: ReactNode }) {
  return <div className={styles.group}>{children}</div>;
}

export function ShortcutLink({
  to, icon, children,
}: {
  to: string;
  icon?: IconProps["icon"] | string;
  children: ReactNode;
}) {
  return (
    <Link to={to} className={styles.link}>
      {icon && <Icon {...(typeof icon === "string" ? { src: icon } : { icon })} size="1.2em" />}
      <span>{children}</span>
      <Icon icon={chevronRightIcon} size="1.1em" className={styles.arrow} />
    </Link>
  );
}
