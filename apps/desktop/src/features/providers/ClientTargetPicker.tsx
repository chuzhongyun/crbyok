import {normalizeHarnessClients} from "../../shared/utils/modelClients";
import type { HarnessClient } from "../../api/generated";
import { preferences } from "../../app/preferences";
import { type ClientMeta, getHarnessClientList, useHarnessClientList } from "../../shared/harnessClients";
import { Icon } from "../../ui/Icon";
import { TooltipTrigger } from "../../ui/TooltipTrigger";
import { checkIcon } from "../../ui/icons";
import styles from "./ClientTargetPicker.module.scss";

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

  const hasClaudeCode = normalized.includes("claude_code");
  const hasClaudeDesktop = normalized.includes("claude_desktop");
  const hasAnyClaude = hasClaudeCode || hasClaudeDesktop;
  const claudePartial = hasClaudeCode !== hasClaudeDesktop;

  const chips: Array<{ key: string; icon: ClientMeta["icon"]; partial?: boolean }> = [];
  const summaryParts: string[] = [];

  for (const id of ["cursor", "codex"] as const) {
    if (!normalized.includes(id)) continue;
    const meta = clientList.find((item) => item.id === id);
    if (!meta) continue;
    chips.push({ key: meta.id, icon: meta.icon });
    summaryParts.push(meta.label);
  }

  if (hasAnyClaude) {
    const claudeMeta = clientList.find((item) => item.id === "claude_code");
    if (claudeMeta) {
      chips.push({ key: "claude", icon: claudeMeta.icon, partial: claudePartial });
    }
    if (hasClaudeCode && hasClaudeDesktop) {
      summaryParts.push("Claude Code / Claude Desktop");
    } else if (hasClaudeCode) {
      summaryParts.push("Claude Code");
    } else {
      summaryParts.push("Claude Desktop");
    }
  }

  const summary = t("已分发：{clients}", { clients: summaryParts.join(" · ") });
  return (
    <TooltipTrigger label={summary}>
      <span className={styles.iconStrip} aria-label={summary}>
        {chips.map((chip) => (
          <span
            key={chip.key}
            className={styles.iconChip}
            data-client-chip={chip.key}
            data-partial={chip.partial ? "true" : undefined}
            style={chip.partial ? { opacity: 0.42 } : undefined}
          >
            {typeof chip.icon === "string"
              ? <Icon src={chip.icon} size="1em" />
              : <Icon icon={chip.icon} size="1em" />}
          </span>
        ))}
      </span>
    </TooltipTrigger>
  );
}
