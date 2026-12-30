import { autoUpdate, computePosition, flip, offset, shift, size } from "@floating-ui/dom";
import { useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { Icon, type IconProps } from "./Icon";
import { checkIcon, chevronDownIcon, windowCloseIcon } from "./icons";
import { VirtualList } from "./VirtualList";
import styles from "./ModelSelect.module.scss";
import controls from "./FormControls.module.scss";

const ITEM_HEIGHT = 32;
const MAX_MENU_HEIGHT = 320;
const MENU_CHROME_HEIGHT = 10; // 4px vertical padding * 2 + 1px border * 2
const FOOTER_HEIGHT = 38; // 28px footer button + 4px padding-top + 1px border-top + 4px margin-top (+1px rounding)
const MIN_MENU_WIDTH = 240;

export type ModelSelectOption = {
  value: string;
  label: string;
  group: string;
  groupIcon?: ReactNode;
  icon?: IconProps["icon"];
  iconSrc?: string;
};

type ModelSelectProps = {
  label: string;
  options: ModelSelectOption[];
  disabled?: boolean;
  searchable?: boolean;
} & (
  | { mode: "single"; value: string; onChange: (value: string) => void }
  | { mode: "multiple"; emptyLabel?: string; value: string[]; onChange: (value: string[]) => void }
);

type MenuItem =
  | { kind: "group"; key: string; label: string; icon?: ReactNode; options: ModelSelectOption[] }
  | { kind: "option"; key: string; option: ModelSelectOption };

function groupedItems(options: ModelSelectOption[]): MenuItem[] {
  const groups = new Map<string, ModelSelectOption[]>();
  for (const option of options) {
    const group = groups.get(option.group);
    if (group) group.push(option);
    else groups.set(option.group, [option]);
  }
  return [...groups].flatMap(([group, groupOptions]) => [
    {
      kind: "group" as const,
      key: `group:${group}`,
      label: group,
      icon: groupOptions.find((item) => item.groupIcon)?.groupIcon,
      options: groupOptions,
    },
    ...groupOptions.map((option) => ({ kind: "option" as const, key: `option:${option.value}`, option })),
  ]);
}

function GroupCheckbox({ label, icon, options, selected, onChange }: {
  label: string;
  icon?: ReactNode;
  options: ModelSelectOption[];
  selected: Set<string>;
  onChange: (checked: boolean) => void;
}) {
  const input = useRef<HTMLInputElement>(null);
  const selectedCount = options.filter((option) => selected.has(option.value)).length;
  const checked = selectedCount === options.length;
  const indeterminate = selectedCount > 0 && !checked;

  useEffect(() => {
    if (input.current) input.current.indeterminate = indeterminate;
  }, [indeterminate]);

  return <label className={styles.group}>
    <input
      ref={input}
      type="checkbox"
      checked={checked}
      aria-checked={indeterminate ? "mixed" : checked}
      onChange={(event) => onChange(event.target.checked)}
    />
    <span className={styles.checkbox} data-indeterminate={indeterminate || undefined} aria-hidden="true">
      {checked && <Icon icon={checkIcon} size="0.875em" />}
    </span>
    {icon}
    <span className={styles.groupTitle}>{label}</span>
  </label>;
}

export function ModelSelect(props: ModelSelectProps) {
  const { label, options, disabled, mode } = props;
  const root = useRef<HTMLDivElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const menu = useRef<HTMLDivElement>(null);
  const firstOption = useRef<HTMLLabelElement>(null);
  const menuId = useId();
  const [open, setOpen] = useState(false);
  const [position, setPosition] = useState({ left: 0, top: 0, width: MIN_MENU_WIDTH, maxHeight: MAX_MENU_HEIGHT });
  const [query,setQuery] = useState("");
  const search = useRef<HTMLInputElement>(null);
  const items = useMemo(() => {
    const key = query.trim().toLowerCase();
    return groupedItems(key ? options.filter(o => (o.label+" "+o.group+" "+o.value).toLowerCase().includes(key)) : options);
  }, [options,query]);
  const selected = useMemo(
    () => new Set(mode === "multiple" ? props.value : [props.value]),
    [mode, props.value],
  );

  useLayoutEffect(() => {
    if (!open || !root.current || !menu.current) return;
    return autoUpdate(root.current, menu.current, () => {
      let nextWidth: number | undefined;
      let nextMaxHeight: number | undefined;
      void computePosition(root.current!, menu.current!, {
        strategy: "fixed",
        placement: "bottom-start",
        middleware: [
          offset(5),
          flip({ padding: 12 }),
          shift({ padding: 12 }),
          size({
            padding: 12,
            apply: ({ rects, availableWidth, availableHeight }) => {
              const maxWidth = Math.max(rects.reference.width, Math.floor(availableWidth));
              nextWidth = Math.min(Math.max(rects.reference.width, MIN_MENU_WIDTH), maxWidth);
              const usableHeight = Math.max(64, Math.floor(availableHeight));
              nextMaxHeight = Math.min(MAX_MENU_HEIGHT, usableHeight);
            },
          }),
        ],
      }).then(({ x, y }) => {
        const left = Math.round(x);
        const top = Math.round(y);
        setPosition((current) => {
          const width = nextWidth ?? current.width;
          const maxHeight = nextMaxHeight ?? current.maxHeight;
          if (
            current.left === left
            && current.top === top
            && current.width === width
            && current.maxHeight === maxHeight
          ) {
            return current;
          }
          return { left, top, width, maxHeight };
        });
      });
    });
  }, [open, items.length]);

  const close = () => {
    setOpen(false);
    trigger.current?.focus();
  };

  useEffect(() => {
    if (!open) return;
    if (props.searchable) search.current?.focus(); else firstOption.current?.focus();
    const closeOutside = (event: PointerEvent) => {
      const target = event.target as Node;
      if (!root.current?.contains(target) && !menu.current?.contains(target)) close();
    };
    // The virtual list may not have mounted its first option when the menu opens.
    const dismiss = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      event.stopPropagation();
      close();
    };
    document.addEventListener("keydown", dismiss, true);
    document.addEventListener("pointerdown", closeOutside);
    return () => {
      document.removeEventListener("keydown", dismiss, true);
      document.removeEventListener("pointerdown", closeOutside);
    };
  }, [open]);

  const summary = mode === "multiple"
    ? props.value.length === 0 ? (props.emptyLabel ?? t("全部")) : t("已选 {count} 项", { count: props.value.length })
    : options.find((option) => option.value === props.value)?.label ?? (props.value || label);

  const choose = (option: ModelSelectOption) => {
    if (mode === "single") {
      props.onChange(option.value);
      close();
      return;
    }
    props.onChange(selected.has(option.value)
      ? props.value.filter((item) => item !== option.value)
      : [...props.value, option.value]);
  };

  const toggleGroup = (groupOptions: ModelSelectOption[], checked: boolean) => {
    if (mode !== "multiple") return;
    const groupValues = new Set(groupOptions.map((option) => option.value));
    props.onChange(checked
      ? [...props.value, ...groupOptions.filter((option) => !selected.has(option.value)).map((option) => option.value)]
      : props.value.filter((value) => !groupValues.has(value)));
  };

  const openMenu = () => {
    if (disabled) return;
    const width = root.current?.getBoundingClientRect().width;
    if (width) setPosition((current) => ({ ...current, width: Math.max(width, MIN_MENU_WIDTH) }));
    setQuery("");
    setOpen(true);
  };

  const chromeHeight = MENU_CHROME_HEIGHT + (props.searchable ? 38 : 0) + (mode === "multiple" && options.length > 0 ? FOOTER_HEIGHT : 0);
  const listHeight = Math.min(
    Math.max(1, items.length) * ITEM_HEIGHT,
    Math.max(ITEM_HEIGHT, position.maxHeight - chromeHeight),
  );

  return <>
    <div ref={root} className={styles.target} data-open={open || undefined} data-disabled={disabled || undefined}>
      <button
        ref={trigger}
        type="button"
        className={styles.trigger}
        data-mode={mode}
        title={summary || label}
        disabled={disabled}
        aria-label={t("筛选项：{label}，{summary}", { label, summary })}
        aria-haspopup="listbox"
        aria-controls={open ? menuId : undefined}
        aria-expanded={open}
        onClick={() => { if (open) close(); else openMenu(); }}
        onKeyDown={(event) => { if (event.key === "ArrowDown") { event.preventDefault(); openMenu(); } }}
      >
        {mode === "multiple" && <span>{label}</span>}<span className={styles.summary} aria-hidden="true">{summary}</span><Icon icon={chevronDownIcon} size="1.1em" />
      </button>
      {mode === "multiple" && !props.searchable && props.value.length > 0 && <button
        type="button"
        className={styles.clear}
        aria-label={t("清除{label}筛选", { label })}
        onClick={() => props.onChange([])}
      ><Icon icon={windowCloseIcon} size="1.1em" /></button>}
    </div>
    {open && createPortal(<div
      id={menuId}
      ref={menu}
      className={styles.menu}
      aria-label={label}
      style={position}
      onPointerDown={(event) => event.stopPropagation()}
    >
      {props.searchable && <div className={styles.search}>
        <input className={controls.input} ref={search} type="search" value={query} placeholder={t("搜索模型或供应商")} aria-label={t("搜索模型或供应商")} onChange={e=>setQuery(e.target.value)} onKeyDown={e=>{if(e.key==="ArrowDown"){e.preventDefault(); firstOption.current?.focus();}}}/>
      </div>}
      {props.searchable && !items.length && <div className={styles.search}>{t("没有匹配的模型")}</div>}
      <div
        className={styles.listFrame}
        role="listbox"
        aria-label={label}
        aria-multiselectable={mode === "multiple" ? "true" : undefined}
        style={{ height: listHeight }}
      ><VirtualList
          items={items}
          itemKey="key"
          className={styles.list}
          style={{ height: "100%" }}
          estimatedItemHeight={ITEM_HEIGHT}
          overscan={4}
          empty={<div className={styles.empty}>{t("暂无选项")}</div>}
        >{(item, index) => item.kind === "group"
          ? mode === "multiple"
            ? <GroupCheckbox
                label={item.label}
                icon={item.icon}
                options={item.options}
                selected={selected}
                onChange={(checked) => toggleGroup(item.options, checked)}
              />
            : <div className={styles.groupLabel}>{item.icon}<span className={styles.groupTitle}>{item.label}</span></div>
          : <label
              ref={index === 1 ? firstOption : undefined}
              className={styles.optionRow}
              role="option"
              aria-selected={selected.has(item.option.value)}
              tabIndex={index === 1 ? 0 : -1}
              onKeyDown={(event) => {
                if (event.key === " " || event.key === "Enter") {
                  event.preventDefault();
                  choose(item.option);
                }
              }}
            >
              <input
                type="checkbox"
                checked={selected.has(item.option.value)}
                tabIndex={-1}
                onChange={() => choose(item.option)}
              />
              <span className={styles.checkbox} aria-hidden="true">
                {selected.has(item.option.value) && <Icon icon={checkIcon} size="0.875em" />}
              </span>
              <span className={styles.option}>
                {(item.option.icon || item.option.iconSrc) && <Icon icon={item.option.icon} src={item.option.iconSrc} />}
                <span title={item.option.label}>{item.option.label}</span>
              </span>
            </label>}</VirtualList></div>
      {props.searchable && mode==="multiple" && <div className={styles.footer}><button type="button" onClick={close}>{t("完成")}</button></div>}
      {!props.searchable && mode === "multiple" && options.length > 0 && <div className={styles.footer}>
        <button type="button" onClick={() => props.onChange(options.map((option) => option.value))}>{t("全选")}</button>
        <button type="button" onClick={() => props.onChange([])}>{t("全不选")}</button>
      </div>}
    </div>, document.body)}
  </>;
}
