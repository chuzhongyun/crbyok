import { configure, useExperience } from "../app/experience";
import { useEffect, useRef, useSyncExternalStore, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { Button } from "./Button";
import { Icon } from "./Icon";
import { windowCloseIcon } from "./icons";
import { ScrollableContent } from "./ScrollableContent";
import controls from "./Controls.module.scss";
import styles from "./Modal.module.scss";

type ModalProps = {
  id?: string;
  open: boolean;
  title: string;
  header?: ReactNode;
  children: ReactNode;
  banner?: ReactNode;
  busy?: boolean;
  wide?: boolean;
  compact?: boolean;
  fullHeight?: boolean;
  side?: boolean;
  customFooter?: boolean;
  role?: "dialog" | "alertdialog";
  ariaDescribedBy?: string;
  initialFocus?: "first" | "submit";
  onClose: () => void;
  onSubmit?: () => void;
  secondaryAction?: ReactNode;
  closeLabel?: string;
  submitLabel?: string;
  submitDisabled?: boolean;
};

const focusableSelector = [
  "a[href]",
  "button:not([disabled])",
  "input:not([disabled])",
  "select:not([disabled])",
  "textarea:not([disabled])",
  "[tabindex]:not([tabindex='-1'])",
].join(",");

function focusableElements(root: HTMLElement) {
  return [...root.querySelectorAll<HTMLElement>(focusableSelector)].filter(
    (element) => element.getClientRects().length > 0,
  );
}

const openPopup = '[aria-haspopup][aria-expanded="true"]';
const wideWindow = window.matchMedia("(min-width: 1180px)");

function subscribeWidth(notify: () => void) {
  wideWindow.addEventListener("change", notify);
  return () => wideWindow.removeEventListener("change", notify);
}

function isTopDialog(dialog: HTMLElement | null) {
  const stack = document.getElementsByClassName(styles.dialog);
  return dialog !== null && stack[stack.length - 1] === dialog;
}

export function Modal({
  id,
  open,
  title,
  header,
  children,
  banner,
  busy,
  wide,
  compact,
  fullHeight,
  side,
  customFooter,
  role = "dialog",
  ariaDescribedBy,
  initialFocus = "first",
  onClose,
  onSubmit,
  secondaryAction,
  closeLabel = t("取消"),
  submitLabel = t("保存"),
  submitDisabled = false,
}: ModalProps) {
  const { panel } = useExperience();
  const canSplit = useSyncExternalStore(subscribeWidth, () => wideWindow.matches);
  const layout = side ? (canSplit ? panel : "drawer") : undefined;
  const dialog = useRef<HTMLDivElement>(null);
  const pressedMask = useRef(false);
  const submitButton = useRef<HTMLButtonElement>(null);
  const closeRef = useRef(onClose);
  const busyRef = useRef(Boolean(busy));
  closeRef.current = onClose;
  busyRef.current = Boolean(busy);
  useEffect(() => {
    if (!open) return;
    const previous = document.activeElement as HTMLElement | null;
    const onKey = (event: KeyboardEvent) => {
      if (event.defaultPrevented || !isTopDialog(dialog.current)) return;
      if (event.key === "Escape" && !busyRef.current) {
        if (dialog.current?.querySelector(openPopup)) return;
        event.preventDefault();
        closeRef.current();
        return;
      }
      if (event.key !== "Tab" || dialog.current?.ariaModal !== "true") return;
      const focusable = focusableElements(dialog.current);
      if (!focusable.length) {
        event.preventDefault();
        dialog.current.focus();
        return;
      }
      const first = focusable[0];
      const last = focusable.at(-1)!;
      const active = document.activeElement;
      if (event.shiftKey && (active === first || !dialog.current.contains(active))) {
        event.preventDefault();
        last.focus();
      } else if (!event.shiftKey && (active === last || !dialog.current.contains(active))) {
        event.preventDefault();
        first.focus();
      }
    };
    document.addEventListener("keydown", onKey);
    const focusFrame = requestAnimationFrame(() => {
      const currentDialog = dialog.current;
      if (!currentDialog) return;
      const target = initialFocus === "submit" ? submitButton.current : focusableElements(currentDialog)[0];
      (target ?? currentDialog).focus();
    });
    return () => {
      cancelAnimationFrame(focusFrame);
      document.removeEventListener("keydown", onKey);
      if (previous && document.contains(previous)) previous.focus();
    };
  }, [initialFocus, open]);
  useEffect(() => {
    // A resize can put the focused list control behind the drawer's backdrop.
    const current = dialog.current;
    if (layout === "drawer" && current && isTopDialog(current) && !current.contains(document.activeElement)) {
      current.focus();
    }
  }, [layout]);
  if (!open) return null;
  return createPortal(
    <div
      className={styles.mask}
      data-panel={layout}
      onPointerDownCapture={(event) => {
        // A drag from the dialog can end with a click targeted at the mask.
        // Check for open menus before their outside-pointer handlers run.
        pressedMask.current =
          event.target === event.currentTarget &&
          !busy &&
          isTopDialog(dialog.current) &&
          !dialog.current?.querySelector(openPopup);
      }}
      onPointerCancel={() => { pressedMask.current = false; }}
      onClick={(event) => {
        const dismiss = pressedMask.current && event.target === event.currentTarget;
        pressedMask.current = false;
        if (dismiss && !busy && isTopDialog(dialog.current)) onClose();
      }}
    >
      <div className={styles.dragLayer} data-tauri-drag-region aria-hidden="true" />
      <div
        id={id}
        ref={dialog}
        className={[styles.dialog, wide && styles.wide, compact && styles.compact, fullHeight && styles.fullHeight]
          .filter(Boolean)
          .join(" ")}
        role={role}
        aria-modal={layout !== "split"}
        aria-label={title}
        aria-describedby={ariaDescribedBy}
        tabIndex={-1}
      >
        <header>
          {header ?? <span>{title}</span>}
          {side && (
            <div className={styles.panelActions}>
              {canSplit && (
                <Button
                  size="small"
                  variant="ghost"
                  onClick={() => configure({ panel: panel === "split" ? "float" : "split" })}
                >
                  {panel === "split" ? t("浮层") : t("并排编辑")}
                </Button>
              )}
              <button
                type="button"
                aria-label={t("关闭")}
                className={controls.iconButton}
                disabled={busy}
                onClick={onClose}
              >
                <Icon icon={windowCloseIcon} size="1.2em" />
              </button>
            </div>
          )}
        </header>
        {banner && <div className={styles.banner}>{banner}</div>}
        <ScrollableContent alwaysShowVertical className={styles.body} contentClassName={styles.bodyContent}>
          {children}
        </ScrollableContent>
        {!customFooter && (
          <footer>
            <button type="button" className={controls.primary} disabled={busy} onClick={onClose}>
              {closeLabel}
            </button>
            {secondaryAction}
            {onSubmit && (
              <button
                ref={submitButton}
                type="button"
                className={controls.primary}
                disabled={busy || submitDisabled}
                onClick={onSubmit}
              >
                {busy ? t("处理中…") : submitLabel}
              </button>
            )}
          </footer>
        )}
      </div>
    </div>,
    document.body,
  );
}
