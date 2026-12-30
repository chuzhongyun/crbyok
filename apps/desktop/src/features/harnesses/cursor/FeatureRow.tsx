import { useId, type ReactNode } from "react";
import { Icon } from "../../../ui/Icon";
import { chevronRightIcon } from "../../../ui/icons";
import styles from "../HarnessPage.module.scss";

type Props = {
  label: string;
  description?: ReactNode;
  children: ReactNode;
  disabled?: boolean;
  onOpen: () => void;
};

export function FeatureRow({ label, description, children, disabled, onOpen }: Props) {
  const valueId = useId();
  const hintId = useId();
  return (
    <button
      type="button"
      className={styles.row}
      aria-label={label}
      aria-describedby={description ? [valueId, hintId].join(" ") : valueId}
      disabled={disabled}
      onClick={onOpen}
    >
      <span className={styles.rowLabel}>
        <strong>{label}</strong>
        {description && <small id={hintId}>{description}</small>}
      </span>
      <span id={valueId} className={styles.rowValue}>
        {children}
        {!disabled && <Icon icon={chevronRightIcon} size="1.15em" />}
      </span>
    </button>
  );
}
