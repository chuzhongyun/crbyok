import {
  cloneElement,
  useCallback,
  useEffect,
  useId,
  useRef,
  useState,
  type FocusEventHandler,
  type MouseEventHandler,
  type PointerEventHandler,
  type ReactElement,
} from "react";
import { useTooltip, type TooltipAnchor } from "./Tooltip";

function anchorFor(element: HTMLElement): TooltipAnchor {
  return { contextElement: element, getBoundingClientRect: () => element.getBoundingClientRect() };
}

type TriggerProps = {
  "aria-describedby"?: string;
  onPointerMove?: PointerEventHandler<HTMLElement>;
  onPointerLeave?: PointerEventHandler<HTMLElement>;
  onPointerDown?: PointerEventHandler<HTMLElement>;
  onClick?: MouseEventHandler<HTMLElement>;
  onFocus?: FocusEventHandler<HTMLElement>;
  onBlur?: FocusEventHandler<HTMLElement>;
};

export function TooltipTrigger({ label, children }: { label: string; children: ReactElement<TriggerProps> }) {
  const { show: showTooltip, hide: hideTooltip, hideImmediate } = useTooltip();
  const [open, setOpen] = useState(false);
  const openRef = useRef(false);
  const tooltipId = useId();

  const openWith = useCallback((element: HTMLElement) => {
    if (!element.isConnected) return;
    openRef.current = true;
    setOpen(true);
    showTooltip(anchorFor(element), tooltipId, label);
  }, [label, showTooltip, tooltipId]);

  const hideNow = useCallback(() => {
    openRef.current = false;
    setOpen(false);
    hideImmediate(tooltipId);
  }, [hideImmediate, tooltipId]);

  const scheduleHide = useCallback(() => {
    openRef.current = false;
    setOpen(false);
    hideTooltip(tooltipId);
  }, [hideTooltip, tooltipId]);

  useEffect(() => () => {
    if (openRef.current) {
      openRef.current = false;
      hideImmediate(tooltipId);
    }
  }, [hideImmediate, tooltipId]);

  useEffect(() => {
    if (!open) return;
    const close = (event: KeyboardEvent) => {
      if (event.key === "Escape") hideNow();
    };
    document.addEventListener("keydown", close);
    return () => document.removeEventListener("keydown", close);
  }, [hideNow, open]);

  const trigger = cloneElement(children, {
    "aria-describedby": [children.props["aria-describedby"], open ? tooltipId : null].filter(Boolean).join(" ") || undefined,
    onPointerMove: (event) => {
      children.props.onPointerMove?.(event);
      if (event.pointerType !== "touch" && event.buttons === 0 && !openRef.current) {
        openWith(event.currentTarget);
      }
    },
    onPointerLeave: (event) => {
      children.props.onPointerLeave?.(event);
      if (openRef.current) scheduleHide();
    },
    onPointerDown: (event) => {
      hideNow();
      children.props.onPointerDown?.(event);
    },
    onClick: (event) => {
      hideNow();
      children.props.onClick?.(event);
    },
    onFocus: (event) => {
      children.props.onFocus?.(event);
      if (event.currentTarget.matches(":focus-visible")) {
        openWith(event.currentTarget);
      } else if (openRef.current) {
        hideNow();
      }
    },
    onBlur: (event) => {
      children.props.onBlur?.(event);
      if (openRef.current) scheduleHide();
    },
  });

  return trigger;
}

