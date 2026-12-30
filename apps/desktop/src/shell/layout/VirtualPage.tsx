import { useLayoutEffect, useRef, type ReactNode } from "react";
import { VirtualList } from "../../ui/VirtualList";
import styles from "./VirtualPage.module.scss";

export type VirtualPageSection = {
  key: string;
  estimatedHeight: number;
  content: ReactNode;
};

/**
 * A page whose sections are virtualized independently of the shell scroll.
 *
 * Section heights are estimates only; TanStack Virtual measures each rendered
 * section, so a chart that grows after data arrives does not overlap the next.
 */
export function VirtualPage({ sections, className, contentClassName, scrollKey }: { scrollKey?: string; sections: VirtualPageSection[]; className?: string; contentClassName?: string }) {
  const viewport = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    if (viewport.current) {
      viewport.current.scrollTop = 0;
      viewport.current.dataset.scrolled = "false";
    }
  }, [scrollKey]);
  const rootClassName = [styles.root, "scroll-shadow-top", className].filter(Boolean).join(" ");
  const innerClassName = [styles.content, contentClassName].filter(Boolean).join(" ");

  // 单区块页面（如插件市场、系统设置、存储管理）没有多区块虚拟化收益，
  // 直接使用原生文档流滚动，避免异步内容或列数变化时被绝对定位 + 估算高度截断。
  if (sections.length <= 1) {
    const section = sections[0];
    return <div
      ref={viewport}
      className={rootClassName}
      style={{ overflowY: "auto", overflowX: "hidden", minHeight: 0 }}
      onScroll={(event) => {
        event.currentTarget.dataset.scrolled = String(event.currentTarget.scrollTop > 0);
      }}
    >
      <div className={innerClassName}>
        {section && <section className={styles.section}>
          {section.content}
        </section>}
      </div>
    </div>;
  }

  return <VirtualList
    items={sections}
    itemKey="key"
    estimatedItemHeight={(section) => section.estimatedHeight}
    overscan={2}
    itemGap={16}
    className={rootClassName}
    contentClassName={innerClassName}
  >
    {(section) => <section className={styles.section}>
      {section.content}
    </section>}
  </VirtualList>;
}
