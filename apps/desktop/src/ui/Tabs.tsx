import { useId, useState, type KeyboardEvent, type ReactNode } from "react";
import styles from "./Tabs.module.scss";

export type TabItem = {
  value: string;
  label: string;
  badge?: ReactNode;
  content: ReactNode;
  keepMounted?: boolean;
};

export function Tabs({ items, defaultValue, value, onChange }: { items: TabItem[]; onChange?: (value: string) => void; value?: string; defaultValue?: string }) {
  const initialValue = defaultValue && items.some((item) => item.value === defaultValue)
    ? defaultValue
    : items[0]?.value;
  const [activeValue, setActiveValue] = useState(initialValue);
  const select = (value: string) => { setActiveValue(value); onChange?.(value); };
  const tabsId = useId();
  const activeItem = items.find((item) => item.value === (value ?? activeValue)) ?? items[0];

  if (!activeItem) return null;

  const selectAdjacent = (event: KeyboardEvent<HTMLButtonElement>, offset: number) => {
    const currentIndex = items.findIndex((item) => item.value === activeItem.value);
    const nextIndex = (currentIndex + offset + items.length) % items.length;
    select(items[nextIndex].value);
    event.currentTarget.parentElement
      ?.querySelectorAll<HTMLButtonElement>('[role="tab"]')[nextIndex]
      ?.focus();
  };

  return <div className={styles.root}>
    <div className={styles.list} role="tablist">
      {items.map((item) => {
        const selected = item.value === activeItem.value;
        return <button
          key={item.value}
          id={`${tabsId}-tab-${item.value}`}
          className={styles.tab}
          type="button"
          role="tab"
          aria-selected={selected}
          aria-controls={`${tabsId}-panel-${item.value}`}
          tabIndex={selected ? 0 : -1}
          onClick={() => select(item.value)}
          onKeyDown={(event) => {
            if (event.key === "ArrowLeft") selectAdjacent(event, -1);
            if (event.key === "ArrowRight") selectAdjacent(event, 1);
          }}
        >{item.label}{item.badge}</button>;
      })}
    </div>
    {items.map((item) => item === activeItem || item.keepMounted ? (
      <div
        key={item.value}
        hidden={item !== activeItem}
        id={`${tabsId}-panel-${item.value}`}
        className={styles.panel}
        role="tabpanel"
        aria-labelledby={`${tabsId}-tab-${item.value}`}
      >{item.content}</div>
    ) : null)}
  </div>;
}
