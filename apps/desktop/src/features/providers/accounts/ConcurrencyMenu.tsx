import type { PluginResourceSettingsRequest } from "../../../api/generated";
import { ActionMenu, type ActionMenuItem } from "../../../ui/ActionMenu";
import { FormField, TextInput } from "../../../ui/FormControls";
import { Modal } from "../../../ui/Modal";

const CONCURRENCY_PRESETS = [1, 2, 3, 5, 10] as const;

export function ConcurrencyMenu({
  overrideValue,
  defaultLimit,
  disabled,
  onUpdateSettings,
  onOpenCustom,
}: {
  overrideValue: number | null;
  defaultLimit: number | null;
  disabled: boolean;
  onUpdateSettings: (request: PluginResourceSettingsRequest) => void;
  onOpenCustom: () => void;
}) {
  const label = formatConcurrencyBadge(overrideValue, defaultLimit);
  const items = buildConcurrencyMenuItems(overrideValue, defaultLimit, onUpdateSettings, onOpenCustom);
  return <ActionMenu label={label} items={items} disabled={disabled} />;
}

export function CustomConcurrencyModal({
  open,
  value,
  busy,
  onChange,
  onClose,
  onSubmit,
}: {
  open: boolean;
  value: string;
  busy: boolean;
  onChange: (next: string) => void;
  onClose: () => void;
  onSubmit: (limit: number) => void;
}) {
  if (!open) return null;
  const parsed = Number(value.trim());
  const valid = Number.isInteger(parsed) && parsed >= 1 && parsed <= 1000;

  return (
    <Modal
      compact
      open
      title={t("自定义并发上限")}
      busy={busy}
      submitDisabled={!valid}
      submitLabel={t("确定")}
      onClose={onClose}
      onSubmit={() => {
        if (!valid) return;
        onSubmit(parsed);
      }}
    >
      <FormField label={t("并发数（1–1000）")}>
        <TextInput
          type="number"
          min={1}
          max={1000}
          value={value}
          placeholder={t("输入最大并发数，如 4")}
          onChange={(event) => onChange(event.target.value)}
        />
      </FormField>
    </Modal>
  );
}

function formatConcurrencyBadge(overrideValue: number | null, defaultLimit: number | null): string {
  if (overrideValue === 0) return t("并发 不限制");
  if (overrideValue !== null && overrideValue > 0) return t("并发 {count}", { count: overrideValue });
  if (defaultLimit !== null && defaultLimit > 0) return t("并发 {count}", { count: defaultLimit });
  return t("并发 不限制");
}

function buildConcurrencyMenuItems(
  overrideValue: number | null,
  defaultLimit: number | null,
  onUpdateSettings: (request: PluginResourceSettingsRequest) => void,
  onOpenCustom: () => void,
): ActionMenuItem[] {
  const inheritLabel = defaultLimit !== null && defaultLimit > 0
    ? t("沿用提供商（并发 {count}）", { count: defaultLimit })
    : t("沿用提供商（不限制）");
  const mark = (active: boolean, text: string) => (active ? `✓ ${text}` : text);
  const isCustomNonPreset =
    overrideValue !== null &&
    overrideValue > 0 &&
    !(CONCURRENCY_PRESETS as readonly number[]).includes(overrideValue);

  return [
    {
      id: "inherit",
      label: mark(overrideValue === null, inheritLabel),
      onSelect: () => onUpdateSettings({ concurrencyMode: "inherit" }),
    },
    {
      id: "unlimited",
      label: mark(overrideValue === 0, t("不限制")),
      onSelect: () => onUpdateSettings({ concurrencyMode: "unlimited" }),
    },
    ...CONCURRENCY_PRESETS.map((count) => ({
      id: `preset-${count}`,
      label: mark(overrideValue === count, String(count)),
      onSelect: () => onUpdateSettings({ concurrencyMode: "custom", maxConcurrency: count }),
    })),
    {
      id: "custom",
      label: mark(
        isCustomNonPreset,
        isCustomNonPreset ? t("其他（当前 {count}）…", { count: overrideValue }) : t("其他…"),
      ),
      onSelect: onOpenCustom,
    },
  ];
}
