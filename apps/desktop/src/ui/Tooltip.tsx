import type { VirtualElement } from "@floating-ui/dom";
import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { createPortal } from "react-dom";
import styles from "./Tooltip.module.scss";

export type TooltipAnchor = VirtualElement;

function isAnchorConnected(anchor: TooltipAnchor | null): boolean {
  if (!anchor) return false;
  if ("contextElement" in anchor && anchor.contextElement instanceof Element) {
    return anchor.contextElement.isConnected;
  }
  return true;
}

type TooltipContextValue = {
  show: (anchor: TooltipAnchor, id: string | undefined, content: ReactNode) => void;
  hide: (id?: string) => void;
  hideImmediate: (id?: string) => void;
};

const TooltipContext = createContext<TooltipContextValue | null>(null);

export function useTooltip() {
  const context = useContext(TooltipContext);
  if (!context) throw new Error("useTooltip must be used within TooltipProvider");
  return context;
}

export function TooltipProvider({ children }: { children: ReactNode }) {
  const [active, setActive] = useState<{ anchor: TooltipAnchor; id?: string; content: ReactNode } | null>(null);
  const hideTimer = useRef<number | null>(null);
  const clearHide = useCallback(() => {
    if (hideTimer.current !== null) {
      window.clearTimeout(hideTimer.current);
      hideTimer.current = null;
    }
  }, []);
  const hideImmediate = useCallback(
    (id?: string) => {
      const targetId = typeof id === "string" ? id : undefined;
      clearHide();
      setActive((current) => {
        if (!current) return null;
        if (targetId !== undefined && current.id !== targetId) return current;
        return null;
      });
    },
    [clearHide],
  );
  const context = useMemo(
    () => ({
      show: (anchor: TooltipAnchor, id: string | undefined, content: ReactNode) => {
        clearHide();
        if (!isAnchorConnected(anchor)) {
          setActive(null);
          return;
        }
        setActive({ anchor, id, content });
      },
      hide: (id?: string) => {
        const targetId = typeof id === "string" ? id : undefined;
        clearHide();
        hideTimer.current = window.setTimeout(() => {
          setActive((current) => {
            if (!current) return null;
            if (targetId !== undefined && current.id !== targetId) return current;
            return null;
          });
          hideTimer.current = null;
        }, 150);
      },
      hideImmediate,
    }),
    [clearHide, hideImmediate],
  );

  useEffect(() => () => clearHide(), [clearHide]);

  const dismissActive = useCallback(() => {
    hideImmediate(active?.id);
  }, [active?.id, hideImmediate]);

  return (
    <TooltipContext.Provider value={context}>
      {children}
      <Tooltip
        id={active?.id}
        anchor={active?.anchor ?? null}
        onPointerEnter={clearHide}
        onPointerLeave={() => context.hide(active?.id)}
        onDismiss={dismissActive}
      >
        {active?.content}
      </Tooltip>
    </TooltipContext.Provider>
  );
}

export function Tooltip({
  id,
  anchor,
  children,
  onPointerEnter,
  onPointerLeave,
  onDismiss,
}: {
  id?: string;
  anchor: TooltipAnchor | null;
  children: ReactNode;
  onPointerEnter?: () => void;
  onPointerLeave?: () => void;
  onDismiss?: () => void;
}) {
  const tooltipRef = useRef<HTMLDivElement>(null);
  const [position, setPosition] = useState<{ left: number; top: number } | null>(null);
  const [availableHeight, setAvailableHeight] = useState<number | null>(null);

  useLayoutEffect(() => {
    const tooltip = tooltipRef.current;
    if (!anchor || !tooltip) {
      setPosition(null);
      setAvailableHeight(null);
      return;
    }
    if (!isAnchorConnected(anchor)) {
      setPosition(null);
      setAvailableHeight(null);
      onDismiss?.();
      return;
    }

    let disposed = false;
    setPosition(null);
    setAvailableHeight(null);

    const dismissIfDetached = () => {
      if (disposed) return true;
      if (!isAnchorConnected(anchor)) {
        disposed = true;
        setPosition(null);
        setAvailableHeight(null);
        onDismiss?.();
        return true;
      }
      return false;
    };

    let stopPositioning: (() => void) | undefined;
    void import("@floating-ui/dom")
      .then(({ autoUpdate, computePosition, flip, offset, shift, size }) => {
        if (dismissIfDetached()) return;
        const updatePosition = () => {
          if (dismissIfDetached()) return;
          void computePosition(anchor, tooltip, {
            placement: "top",
            middleware: [
              offset(8),
              flip({ padding: 12 }),
              shift({ padding: 12 }),
              size({
                padding: 12,
                apply({ availableHeight }) {
                  if (!disposed) {
                    setAvailableHeight((current) => (current === availableHeight ? current : availableHeight));
                  }
                },
              }),
            ],
          }).then(({ x, y }) => {
            if (dismissIfDetached()) return;
            setPosition({ left: x, top: y });
          });
        };

        stopPositioning = autoUpdate(anchor, tooltip, updatePosition);
      })
      .catch(() => {
        if (!disposed) onDismiss?.();
      });
    let observer: MutationObserver | null = null;
    if (
      "contextElement" in anchor &&
      anchor.contextElement instanceof Element &&
      typeof MutationObserver !== "undefined"
    ) {
      observer = new MutationObserver(() => {
        dismissIfDetached();
      });
      observer.observe(document.body, { childList: true, subtree: true });
    }
    const handleWindowBlur = () => {
      if (!disposed) onDismiss?.();
    };
    window.addEventListener("blur", handleWindowBlur);

    return () => {
      disposed = true;
      stopPositioning?.();
      observer?.disconnect();
      window.removeEventListener("blur", handleWindowBlur);
    };
  }, [anchor, onDismiss]);

  if (!anchor || !isAnchorConnected(anchor)) return null;

  // Tooltip overlays always live under body, outside the trigger's layout and stacking context.
  return createPortal(
    <div
      ref={tooltipRef}
      id={id}
      className={styles.root}
      role="tooltip"
      style={{
        left: position?.left ?? 0,
        top: position?.top ?? 0,
        maxHeight: availableHeight ? `${availableHeight}px` : undefined,
        visibility: position ? "visible" : "hidden",
      }}
      onPointerEnter={onPointerEnter}
      onPointerLeave={onPointerLeave}
    >
      {children}
    </div>,
    document.body,
  );
}
