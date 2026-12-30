import { useRef, useState } from "react";
import type { SidebarClientItem } from "../../api/generated";
import { useHarnessClientList, harnessRoutes } from "../../shared/harnessClients";
import { Button } from "../../ui/Button";
import { Checkbox } from "../../ui/Checkbox";
import { Icon } from "../../ui/Icon";
import { chevronDownIcon, chevronUpIcon } from "../../ui/icons";
import { moveClient, type ClientStatuses, type ClientStatus } from "./model";
import styles from "./ClientChoices.module.scss";

function statusText(status: ClientStatus) {
  if (status.detection === "failed") return t("检测失败");
  if (status.attention) return t("请检查接管状态");
  if (status.taken) return t("已接管");
  switch (status.detection) {
    case "checking":
      return t("正在检测");
    case "detected":
      return t("检测到");
    case "config":
      return t("仅发现配置");
    case "missing":
      return t("未检测到");
  }
}

export function ClientChoices({
  items,
  statuses,
  disabled,
  onChange,
  onManage,
}: {
  items: SidebarClientItem[];
  statuses: ClientStatuses;
  disabled: boolean;
  onChange: (next: SidebarClientItem[]) => void;
  onManage: (path: string) => void;
}) {
  const clients = useHarnessClientList();
  const list = useRef<HTMLDivElement>(null);
  const [target, setTarget] = useState<number>();
  const move = (from: number, to: number) => onChange(moveClient(items, from, to));
  function dropIndex(y: number) {
    const rows = list.current?.children;
    if (!rows) return undefined;
    return Array.from(rows).findIndex((row) => {
      const rect = row.getBoundingClientRect();
      return rect.top <= y && y <= rect.bottom;
    });
  }

  return (
    <div className={styles.list} ref={list}>
      {items.map(({ client, visible }, index) => {
        const meta = clients.find((x) => x.id === client)!;
        const status = statuses[client];
        return (
          <div key={client} className={styles.row} data-visible={visible} data-target={index === target}>
            <span
              aria-hidden="true"
              className={styles.grip}
              data-grip
              onPointerDown={(event) => {
                if (!disabled && event.isPrimary && event.button === 0) {
                  event.currentTarget.setPointerCapture(event.pointerId);
                }
              }}
              onPointerMove={(event) => {
                if (event.currentTarget.hasPointerCapture(event.pointerId)) setTarget(dropIndex(event.clientY));
              }}
              onPointerUp={(event) => {
                if (!event.currentTarget.hasPointerCapture(event.pointerId)) return;
                const to = dropIndex(event.clientY);
                setTarget(undefined);
                if (!disabled && to != null && to >= 0 && to !== index) move(index, to);
              }}
              onLostPointerCapture={() => setTarget(undefined)}
            />
            <Icon {...(typeof meta.icon === "string" ? { src: meta.icon } : { icon: meta.icon })} size="1.35em" />
            <Checkbox
              label={meta.sidebarLabel}
              checked={visible}
              disabled={disabled}
              onChange={(checked) =>
                onChange(items.map((item) => (item.client === client ? { ...item, visible: checked } : item)))
              }
            />
            <span className={styles.status} data-active={status.taken} aria-live="polite">
              {statusText(status)}
            </span>
            <div className={styles.controls}>
              {!visible && (status.taken || status.attention || status.detection === "failed") && (
                <Button variant="link" disabled={disabled} onClick={() => onManage(harnessRoutes[client])}>
                  {t("管理")}
                </Button>
              )}
              <Button
                variant="ghost"
                size="small"
                aria-label={t("上移 {client}", { client: meta.sidebarLabel })}
                disabled={disabled || index === 0}
                onClick={() => move(index, index - 1)}
              >
                <Icon icon={chevronUpIcon} size="1.25em" />
              </Button>
              <Button
                variant="ghost"
                size="small"
                aria-label={t("下移 {client}", { client: meta.sidebarLabel })}
                disabled={disabled || index === items.length - 1}
                onClick={() => move(index, index + 1)}
              >
                <Icon icon={chevronDownIcon} size="1.25em" />
              </Button>
            </div>
          </div>
        );
      })}
    </div>
  );
}
