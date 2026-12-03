import type { ReactNode } from "react";
import styles from "./ScrollableContent.module.scss";

type ScrollableContentProps = {
  children: ReactNode;
  className?: string;
  viewportClassName?: string;
  contentClassName?: string;
  /** Reserved above a floating scrollbar in the old implementation. */
  scrollbarInsetTop?: string;
  horizontal?: boolean;
  alwaysShowVertical?: boolean;
};

/**
 * Native scroll container.
 *
 * The desktop window renders inside a WebView, where platform scrollbars are
 * already overlaid, animated, and accessible. Keeping the layout in three
 * elements (frame, viewport, content) lets callers keep sizing their own
 * viewport without a second scroll implementation.
 */
export function ScrollableContent({
  children,
  className,
  viewportClassName,
  contentClassName,
  horizontal = false,
  alwaysShowVertical = false,
}: ScrollableContentProps) {
  return (
    <div className={[styles.root, className].filter(Boolean).join(" ")}>
      <div
        className={[styles.viewport, horizontal && styles.horizontal, viewportClassName].filter(Boolean).join(" ")}
        style={{ overflowY: alwaysShowVertical ? "scroll" : "auto" }}
      >
        <div className={[styles.content, contentClassName].filter(Boolean).join(" ")}>{children}</div>
      </div>
    </div>
  );
}
