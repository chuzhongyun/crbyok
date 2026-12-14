import { useEffect, useState } from "react";
import type { HarnessClient, ProviderModelUpdateInput } from "../../api/generated";
import type { Provider, ProviderModel } from "../../api/providers";
import { Button } from "../../ui/Button";
import { FormField, TextInput } from "../../ui/FormControls";
import { Modal } from "../../ui/Modal";
import { Select } from "../../ui/Select";
import { Switch } from "../../ui/Switch";
import {
  ALL_HARNESS_CLIENTS,
  ClientTargetPicker,
  normalizeHarnessClients,
} from "./ClientTargetPicker";
import styles from "./ProvidersPage.module.scss";

const REASONING_LEVEL_CHOICES = [
  { value: "low", label: "low" },
  { value: "medium", label: "medium" },
  { value: "high", label: "high" },
  { value: "xhigh", label: "xhigh" },
  { value: "max", label: "max" },
] as const;

export function ProviderModelSettingsModal({
  open,
  provider,
  saving,
  onClose,
  onSaveModel,
  onTestModel,
}: {
  open: boolean;
  provider: Provider | null;
  saving: boolean;
  onClose: () => void;
  onSaveModel: (modelId: string, input: ProviderModelUpdateInput) => Promise<boolean>;
  onTestModel: (model: ProviderModel) => void;
}) {
  const [selectedId, setSelectedId] = useState<string>("");
  const [draft, setDraft] = useState<ProviderModelUpdateInput | null>(null);

  const models = provider?.models ?? [];
  const selected = models.find((item) => item.id === selectedId) ?? models[0] ?? null;
  const providerClients = normalizeHarnessClients(provider?.enabled_clients);
  const blockedClients = ALL_HARNESS_CLIENTS.filter((client) => !providerClients.includes(client));

  useEffect(() => {
    if (!open || !provider) {
      setSelectedId("");
      setDraft(null);
      return;
    }
    const target = provider.models.find((item) => item.id === selectedId) ?? provider.models[0];
    if (target) {
      setSelectedId(target.id);
      setDraft(draftFromModel(target));
    } else {
      setDraft(null);
    }
  }, [open, provider, selectedId]);

  const selectModel = (model: ProviderModel) => {
    setSelectedId(model.id);
    setDraft(draftFromModel(model));
  };

  const numberValue = (value: string) => (value === "" ? null : Math.trunc(Number(value)));

  const toggleReasoningLevel = (level: string) => {
    if (!draft) return;
    const current = draft.supported_reasoning_levels ?? [];
    const exists = current.includes(level);
    const next = exists
      ? current.filter((item) => item !== level)
      : REASONING_LEVEL_CHOICES.map((choice) => choice.value).filter(
        (candidate) => candidate === level || current.includes(candidate),
      );
    setDraft({ ...draft, supported_reasoning_levels: next });
  };

  const handleSave = async () => {
    if (!selected || !draft) return;
    await onSaveModel(selected.id, {
      ...draft,
      display_name: draft.display_name.trim(),
      tooltip_data: (draft.tooltip_data ?? "").trim(),
      supported_reasoning_levels: draft.supported_reasoning_levels ?? [],
    });
  };

  const inheritProviderClients = draft?.visible_clients == null;
  const effectiveDraftClients: HarnessClient[] = inheritProviderClients
    ? providerClients
    : normalizeHarnessClients(draft?.visible_clients);

  return (
    <Modal
      open={open && Boolean(provider)}
      title={t("模型设置")}
      busy={saving}
      onClose={onClose}
      onSubmit={() => void handleSave()}
      submitLabel={t("保存")}
      secondaryAction={selected ? (
        <Button size="small" disabled={saving} onClick={() => onTestModel(selected)}>
          {t("测试此模型")}
        </Button>
      ) : undefined}
    >
      {provider && selected && draft && (
        <div className={styles.modelSettingsLayout}>
          {models.length > 1 && (
            <div className={styles.modelSettingsTabs} role="tablist" aria-label={t("已启用模型")}>
              {models.map((item) => (
                <button
                  key={item.id}
                  type="button"
                  role="tab"
                  aria-selected={item.id === selected.id}
                  className={`${styles.modelSettingsTab} ${item.id === selected.id ? styles.modelSettingsTabActive : ""}`}
                  onClick={() => selectModel(item)}
                >
                  {item.display_name}
                </button>
              ))}
            </div>
          )}

          <div className={styles.modelSettingsMeta}>
            <span>{t("上游模型 ID")}</span>
            <code>{selected.model_id}</code>
          </div>

          <div className={styles.modelSectionTitle}>{t("基础信息")}</div>
          <div className={styles.grid}>
            <FormField label={t("显示名称")} hint={t("用于界面及 Cursor、Codex、Claude Code 模型列表展示，不改变发送给上游的模型 ID。")}>
              <TextInput
                placeholder={selected.model_id}
                value={draft.display_name}
                onChange={(event) => setDraft({ ...draft, display_name: event.target.value })}
              />
            </FormField>

            <FormField label={t("备注（可选）")} hint={t("显示在模型说明中；留空时自动显示供应商名称。")}>
              <TextInput
                placeholder={provider.name}
                value={draft.tooltip_data ?? ""}
                onChange={(event) => setDraft({ ...draft, tooltip_data: event.target.value })}
              />
            </FormField>
          </div>

          <div className={styles.modelSectionTitle}>{t("客户端分发")}</div>
          <div className={styles.modelClientBlock}>
            <div className={styles.modelInheritRow}>
              <div className={styles.modelInheritCopy}>
                <strong>{t("跟随供应商客户端设置")}</strong>
                <small>
                  {inheritProviderClients
                    ? t("当前自动继承供应商开放的客户端范围；关闭后可为本模型单独指定，全不选即在所有列表中隐藏（仍支持直调）。")
                    : t("已启用单模型自定义；全部取消勾选即在所有客户端列表中隐藏，已有对话和直调不受影响。")}
                </small>
              </div>
              <Switch
                label={t("跟随供应商客户端设置")}
                checked={inheritProviderClients}
                onChange={(inherit) =>
                  setDraft({
                    ...draft,
                    visible_clients: inherit ? null : [...providerClients],
                  })}
              />
            </div>

            <ClientTargetPicker
              value={effectiveDraftClients}
              disabled={inheritProviderClients}
              disabledClients={blockedClients}
              ariaLabel={t("模型可见客户端")}
              onChange={(clients) => setDraft({ ...draft, visible_clients: clients })}
            />
          </div>

          <div className={styles.modelSectionTitle}>{t("上下文与推理能力")}</div>
          <div className={styles.grid}>
            <FormField
              label={t("上下文窗口 Token")}
              hint={t("同时影响 Cursor 上下文选项、Codex context_window，以及 Claude Code 自动启用 [1m]（≥ 1,000,000）。")}
            >
              <TextInput
                type="number"
                min={1}
                step={1}
                placeholder={t("留空使用默认值")}
                value={draft.context_window_tokens ?? ""}
                onChange={(event) => setDraft({ ...draft, context_window_tokens: numberValue(event.target.value) })}
              />
            </FormField>

            {provider.type === "anthropic" ? (
              <>
                <FormField label={t("最大输出 Token")} hint={t("留空时使用默认值。")}>
                  <TextInput
                    type="number"
                    min={1}
                    step={1}
                    placeholder={t("留空使用默认值")}
                    value={draft.anthropic_max_tokens ?? ""}
                    onChange={(event) => setDraft({ ...draft, anthropic_max_tokens: numberValue(event.target.value) })}
                  />
                </FormField>
                <FormField label={t("默认思考强度")}>
                  <Select
                    ariaLabel={t("默认思考强度")}
                    value={draft.anthropic_thinking_effort ?? "xhigh"}
                    options={effortOptions(false, draft.supported_reasoning_levels)}
                    onChange={(anthropic_thinking_effort) => setDraft({ ...draft, anthropic_thinking_effort })}
                  />
                </FormField>
                <FormField label={t("思考预算 Token")} hint={t("留空时使用 adaptive thinking。")}>
                  <TextInput
                    type="number"
                    min={1}
                    step={1}
                    placeholder={t("留空使用 adaptive thinking")}
                    value={draft.thinking_budget_tokens ?? ""}
                    onChange={(event) => setDraft({ ...draft, thinking_budget_tokens: numberValue(event.target.value) })}
                  />
                </FormField>
              </>
            ) : (
              <>
                <FormField label={t("最大输出 Token")} hint={t("留空时使用默认值。")}>
                  <TextInput
                    type="number"
                    min={1}
                    step={1}
                    placeholder={t("留空使用默认值")}
                    value={draft.max_completion_tokens ?? ""}
                    onChange={(event) => setDraft({ ...draft, max_completion_tokens: numberValue(event.target.value) })}
                  />
                </FormField>
                <FormField label={t("默认推理强度")}>
                  <Select
                    ariaLabel={t("默认推理强度")}
                    value={draft.reasoning_effort ?? ""}
                    options={effortOptions(true, draft.supported_reasoning_levels)}
                    onChange={(value) => setDraft({ ...draft, reasoning_effort: value || null })}
                  />
                </FormField>
                {provider.type === "gemini" && (
                  <FormField label={t("思考预算 Token")} hint={t("留空时按推理强度或模型默认策略思考。")}>
                    <TextInput
                      type="number"
                      min={1}
                      step={1}
                      placeholder={t("留空使用默认值")}
                      value={draft.thinking_budget_tokens ?? ""}
                      onChange={(event) => setDraft({ ...draft, thinking_budget_tokens: numberValue(event.target.value) })}
                    />
                  </FormField>
                )}
              </>
            )}

            <FormField
              className={styles.fullWidth}
              label={t("支持推理档位（可选）")}
              hint={t("决定 Codex 模型目录中的可选推理档位与 Claude Code 的 max 推理能力声明；不选则自动使用全档位默认值。")}
            >
              <div className={styles.levelPills} role="group" aria-label={t("支持推理档位")}>
                {REASONING_LEVEL_CHOICES.map((level) => {
                  const selectedLevel = (draft.supported_reasoning_levels ?? []).includes(level.value);
                  return (
                    <button
                      key={level.value}
                      type="button"
                      aria-pressed={selectedLevel}
                      className={`${styles.levelPill} ${selectedLevel ? styles.levelPillSelected : ""}`}
                      onClick={() => toggleReasoningLevel(level.value)}
                    >
                      {level.label}
                    </button>
                  );
                })}
              </div>
            </FormField>
          </div>
        </div>
      )}
    </Modal>
  );
}

function draftFromModel(model: ProviderModel): ProviderModelUpdateInput {
  return {
    display_name: model.display_name,
    tooltip_data: model.tooltip_data,
    visible_clients: model.visible_clients ?? null,
    reasoning_effort: model.reasoning_effort ?? null,
    supported_reasoning_levels: [...(model.supported_reasoning_levels ?? [])],
    context_window_tokens: model.context_window_tokens ?? null,
    max_completion_tokens: model.max_completion_tokens ?? null,
    anthropic_max_tokens: model.anthropic_max_tokens ?? null,
    anthropic_thinking_effort: model.anthropic_thinking_effort ?? "xhigh",
    thinking_budget_tokens: model.thinking_budget_tokens ?? null,
  };
}

function effortOptions(optional: boolean, supportedLevels: string[] = []) {
  const levels = supportedLevels.length > 0
    ? supportedLevels.map((level) => ({ value: level, label: level }))
    : [
      { value: "low", label: "Low" },
      { value: "medium", label: "Medium" },
      { value: "high", label: "High" },
      { value: "xhigh", label: "Extra High" },
      { value: "max", label: "Max" },
    ];
  return [
    ...(optional ? [{ value: "", label: t("不设置") }] : []),
    ...levels,
  ];
}
