import { useSyncExternalStore } from "react";
import { createPortal } from "react-dom";
import { message, getMessageSnapshot, subscribeToMessages } from "./message";
import styles from "./MessageProvider.module.scss";

export function MessageProvider() {
  const { current } = useSyncExternalStore(subscribeToMessages, getMessageSnapshot);

  return createPortal(
    <div className={styles.region} aria-live="polite" aria-atomic="true">
      {current && (
        <div
          key={current.id}
          className={`${styles.message} ${current.leaving ? styles.leaving : ""}`}
          role="status"
        >
          {current.content}
          {current.action && (
            <button
              className={styles.action}
              type="button"
              disabled={current.leaving}
              onClick={() => {
                message.clear();
                current.action?.run();
              }}
            >
              {current.action.label}
            </button>
          )}
        </div>
      )}
    </div>,
    document.body,
  );
}
