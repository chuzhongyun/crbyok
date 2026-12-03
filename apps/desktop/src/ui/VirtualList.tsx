import { useVirtualizer } from "@tanstack/react-virtual";
import { useCallback, useEffect, useRef, type CSSProperties, type ReactNode } from "react";

/** Imperative handle exposed to callers that drive the list (menus, selects). */
export type VirtualListApi = {
  scrollToIndex(index: number, align?: "start" | "center" | "end" | "auto"): void;
  scrollToOffset(offset: number): void;
  scrollToTop(): void;
};

type ItemKey<TItem> = keyof TItem | ((item: TItem, index: number) => string | number);

export type VirtualListProps<TItem> = {
  items: TItem[];
  itemKey: ItemKey<TItem>;
  children: (item: TItem, index: number) => ReactNode;
  empty?: ReactNode;
  className?: string;
  contentClassName?: string;
  style?: CSSProperties;
  overscan?: number;
  itemGap?: number;
  /** Fixed row height, or a per-item estimate for variable-height rows. */
  estimatedItemHeight?: number | ((item: TItem, index: number) => number);
  /** Kept for call sites that reserved space for a floating scrollbar. */
  scrollbarInsetTop?: CSSProperties["top"];
  onReady?: (api: VirtualListApi) => void;
};

/**
 * Windowed list built on TanStack Virtual.
 *
 * Rows are measured after mount, so variable-height content (cards, prose,
 * expanded groups) stays exact instead of drifting from a fixed estimate.
 * Scrolling uses the platform scrollbar: the element the caller styles is the
 * scroll viewport, so `overflow-y` and sizing come from its own stylesheet.
 */
export function VirtualList<TItem>({
  items,
  itemKey,
  children,
  empty = null,
  className,
  contentClassName,
  style,
  overscan = 4,
  itemGap = 0,
  estimatedItemHeight = 54,
  onReady,
}: VirtualListProps<TItem>) {
  const scrollRef = useRef<HTMLDivElement>(null);
  const readyRef = useRef(onReady);
  readyRef.current = onReady;

  const getKey = useCallback(
    (item: TItem, index: number) =>
      String(typeof itemKey === "function" ? itemKey(item, index) : item[itemKey]),
    [itemKey],
  );

  const virtualizer = useVirtualizer({
    count: items.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: (index) =>
      typeof estimatedItemHeight === "function"
        ? estimatedItemHeight(items[index], index)
        : estimatedItemHeight,
    getItemKey: (index) => getKey(items[index], index),
    overscan,
    gap: itemGap,
  });

  // The handle is stable for the lifetime of the list; a caller that keeps it
  // in a ref (Select, Combobox) can scroll before the next render.
  useEffect(() => {
    readyRef.current?.({
      scrollToIndex: (index, align = "auto") => virtualizer.scrollToIndex(index, { align }),
      scrollToOffset: (offset) => virtualizer.scrollToOffset(offset),
      scrollToTop: () => virtualizer.scrollToOffset(0),
    });
    // eslint-disable-next-line react-hooks/exhaustive-deps -- mount-only handle
  }, []);

  if (!items.length) {
    return (
      <div className={className} style={style}>
        {empty}
      </div>
    );
  }

  return (
    <div
      ref={scrollRef}
      className={className}
      style={{ overflowY: "auto", overflowX: "hidden", minHeight: 0, ...style }}
      onScroll={(event) => {
        event.currentTarget.dataset.scrolled = String(event.currentTarget.scrollTop > 0);
      }}
    >
      <div className={contentClassName}>
        <div style={{ position: "relative", width: "100%", height: virtualizer.getTotalSize() }}>
          {virtualizer.getVirtualItems().map((row) => (
            <div
              key={row.key}
              data-index={row.index}
              ref={virtualizer.measureElement}
              style={{
                position: "absolute",
                top: 0,
                left: 0,
                width: "100%",
                transform: `translateY(${row.start}px)`,
              }}
            >
              {children(items[row.index], row.index)}
            </div>
          ))}
        </div>
      </div>
    </div>
  );
}
