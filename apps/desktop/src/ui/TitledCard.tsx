import type { ReactNode } from "react";
import { Card } from "./Card";
import styles from "./TitledCard.module.scss";

export function TitledCard({ title, action, children }: { title: ReactNode; action?: ReactNode; children: ReactNode }) {
  return <section className={styles.root}><header className={styles.header}><h2 className={styles.title}>{title}</h2>{action}</header><Card>{children}</Card></section>;
}
