import type { ReactNode } from "react";
import { Icon } from "../../../ui/Icon";
import { checkIcon } from "../../../ui/icons";
import styles from "./ModelChipSelector.module.scss";

export function ModelChip({ selected, disabled, title, onClick, children }: {
  selected: boolean;
  disabled: boolean;
  title: string;
  onClick: () => void;
  children: ReactNode;
}) {
  return (
    <button
      type="button"
      aria-pressed={selected}
      disabled={disabled}
      className={`${styles.chip} ${selected ? styles.chipSelected : ""}`}
      title={title}
      onClick={onClick}
    >
      {selected && <Icon icon={checkIcon} size="0.95em" />}
      {children}
    </button>
  );
}
