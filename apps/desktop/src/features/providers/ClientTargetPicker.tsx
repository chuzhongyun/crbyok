import type { IconifyIcon } from "@iconify/react/offline";
import cursorIconUrl from "../../design/assets/icons/cursor.svg";
import type { HarnessClient } from "../../api/generated";
import {
  formatCursorDisplayName,
  formatCursorShortDisplayName,
  preferences,
  useCursorDisplayNameMode,
  type CursorDisplayNameMode,
} from "../../app/preferences";
import { Icon } from "../../ui/Icon";
import { TooltipTrigger } from "../../ui/TooltipTrigger";
import { checkIcon, claudeIcon, openAiIcon } from "../../ui/icons";
import styles from "./ClientTargetPicker.module.scss";

export const ALL_HARNESS_CLIENTS: readonly HarnessClient[] = ["cursor", "codex", "claude_code"];

export type ClientMeta = {
  id: HarnessClient;
  label: string;
  shortLabel: string;
  icon: IconifyIcon | string;
};

export function getHarnessClientList(mode: CursorDisplayNameMode): readonly ClientMeta[] {
  return [
    {
      id: "cursor",
      label: formatCursorDisplayName(mode),
      shortLabel: formatCursorShortDisplayName(mode),
      icon: cursorIconUrl,
    },
    { id: "codex", label: "Codex", shortLabel: "Codex", icon: openAiIcon },
    { id: "claude_code", label: "Claude Code", shortLabel: "Claude", icon: claudeIcon },
  ];
}

export function useHarnessClientList(): readonly ClientMeta[] {
  return getHarnessClientList(useCursorDisplayNameMode());
}

export const HARNESS_CLIENT_LIST: readonly ClientMeta[] = getHarnessClientList("cursor");

export function normalizeHarnessClients(clients: readonly HarnessClient[] | null | undefined): HarnessClient[] {
  if (!clients) return [...ALL_HARNESS_CLIENTS];
  return ALL_HARNESS_CLIENTS.filter((client) => clients.includes(client));
}

export function effectiveModelClients(
  providerClients: readonly HarnessClient[] | null | undefined,
  modelOverride: readonly HarnessClient[] | null | undefined,
): HarnessClient[] {
  const parent = normalizeHarnessClients(providerClients);
  if (modelOverride == null) return parent;
  return parent.filter((client) => modelOverride.includes(client));
}

export function formatClientBadgeSummary(
  effective: readonly HarnessClient[],
  parent?: readonly HarnessClient[],
): string | null {
  if (effective.length === 0) return t("已隐藏");
  if (parent) {
    const sameAsParent =
      effective.length === parent.length
      && effective.every((client, index) => client === parent[index]);
    if (sameAsParent) return null;
  }
  const clientList = getHarnessClientList(preferences.getSnapshot().cursorDisplayNameMode);
  const names = effective.map(
    (id) => clientList.find((item) => item.id === id)?.shortLabel ?? id,
  );
  if (names.length === 1) return t("仅 {client}", { client: names[0] });
  return names.join(" · ");
}

export function ClientTargetPicker({
  value,
  disabled = false,
  disabledClients = [],
  ariaLabel,
  onChange,
}: {
  value: readonly HarnessClient[];
  disabled?: boolean;
  disabledClients?: readonly HarnessClient[];
  ariaLabel?: string;
  onChange: (next: HarnessClient[]) => void;
}) {
  const clientList = useHarnessClientList();
  const toggle = (client: HarnessClient) => {
    const exists = value.includes(client);
    const next = exists
      ? value.filter((item) => item !== client)
      : [...value, client];
    onChange(normalizeHarnessClients(next));
  };

  return (
    <div className={styles.picker} role="group" aria-label={ariaLabel ?? t("开放给客户端")}>
      {clientList.map((client) => {
        const blocked = disabledClients.includes(client.id);
        const selected = !blocked && value.includes(client.id);
        return (
          <button
            key={client.id}
            type="button"
            className={`${styles.pill} ${selected ? styles.pillSelected : ""} ${blocked ? styles.pillBlocked : ""}`}
            aria-pressed={selected}
            disabled={disabled || blocked}
            title={blocked ? t("当前供应商未向 {client} 开放", { client: client.label }) : client.label}
            onClick={() => toggle(client.id)}
          >
            {typeof client.icon === "string"
              ? <Icon src={client.icon} size="1em" />
              : <Icon icon={client.icon} size="1em" />}
            <span>{client.label}</span>
            {selected && <Icon icon={checkIcon} size="0.95em" className={styles.check} />}
          </button>
        );
      })}
    </div>
  );
}

export function ClientBadges({ clients }: { clients?: readonly HarnessClient[] | null }) {
  const clientList = useHarnessClientList();
  const normalized = normalizeHarnessClients(clients);
  if (normalized.length === 0) {
    return <span className={`${styles.badge} ${styles.badgeMuted}`}>{t("未分发")}</span>;
  }
  const items = normalized
    .map((id) => clientList.find((item) => item.id === id))
    .filter((item): item is ClientMeta => Boolean(item));
  const summary = t("已分发：{clients}", {
    clients: items.map((item) => item.label).join(" · "),
  });
  return (
    <TooltipTrigger label={summary}>
      <span className={styles.iconStrip} aria-label={summary}>
        {items.map((meta) => (
          <span key={meta.id} className={styles.iconChip}>
            {typeof meta.icon === "string"
              ? <Icon src={meta.icon} size="1em" />
              : <Icon icon={meta.icon} size="1em" />}
          </span>
        ))}
      </span>
    </TooltipTrigger>
  );
}
