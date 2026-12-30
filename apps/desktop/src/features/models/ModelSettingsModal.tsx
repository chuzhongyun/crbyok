import { record } from "../history/journal";
import { useDestination, useDraftGuard } from "../../routes/useDestination";
import { ConfirmDialog } from "../../ui/ConfirmDialog";
import type { ReactNode } from "react";

import { ALL_HARNESS_CLIENTS } from "../../shared/harnessClients";
import { useEffect, useState } from "react";
import type {
  HarnessClient,
  PluginModelEnabledRequest,
  PluginProviderDescriptor,
  ProviderModelUpdateInput,
} from "../../api/generated";
import type { Provider } from "../../api/providers";
import { Button } from "../../ui/Button";
import { FormField, TextInput } from "../../ui/FormControls";
import { ModelPurpose } from "./ModelPurpose";
import { ImageTestModal } from "./ImageTestModal";
import { Modal } from "../../ui/Modal";
import { Select } from "../../ui/Select";
import { Switch } from "../../ui/Switch";
import { effectiveModelClients, normalizeHarnessClients } from "../../shared/utils/modelClients";
import { ClientTargetPicker, ClientBadges } from "../providers/ClientTargetPicker";
import styles from "../providers/ProvidersPage.module.scss";

const STANDARD_CONTEXT_PRESETS = [
  { value: "200k", label: "200K", tokens: 200_000 },
  { value: "356k", label: "356K", tokens: 356_000 },
  { value: "500k", label: "500K", tokens: 500_000 },
  { value: "800k", label: "800K", tokens: 800_000 },
  { value: "1m", label: "1M", tokens: 1_000_000 },
] as const;

const REASONING_LEVEL_CHOICES = [
  { value: "low", label: "low" },
  { value: "medium", label: "medium" },
  { value: "high", label: "high" },
  { value: "xhigh", label: "xhigh" },
  { value: "max", label: "max" },
] as const;

type ModelDraft = ProviderModelUpdateInput & { enabled?: boolean };
type SettingsProps = {
  context?: ReactNode;
  closeOnSave?: boolean;
  open: boolean;
  saving: boolean;
  onClose: () => void;
  onTestModel: (model: { id: string; display_name: string }) => void;
} & (
  | {
      provider: Provider | null;
      onSaveModel: (modelId: string, input: ProviderModelUpdateInput) => Promise<boolean>;
    }
  | {
      plugin: PluginProviderDescriptor;
      clients?: HarnessClient[];
      onSaveModel: (input: PluginModelEnabledRequest) => Promise<boolean>;
    }
);

export function ModelSettingsModal(props: SettingsProps) {
  const navigate = useDestination();
  const { open, saving, onClose, onTestModel } = props;
  const plugin = "plugin" in props;
  const provider = plugin ? null : props.provider;
  const models = plugin ? props.plugin.models : (provider?.models ?? []);
  const [testId, setTestId] = useState<string | null>(null);
  const [selectedId, setSelectedId] = useState("");
  const [changes, setChanges] = useState<ModelDraft | null>(null);
  const [discard, setDiscard] = useState<string>();
  const release = useDraftGuard(open && (!!changes || saving), saving ? "busy" : "page");
  const finish = () => {
    const source = plugin ? props.plugin.pluginId : provider?.name;
    void record([source, draft.display_name.trim() || modelId, t("模型设置已保存")].filter(Boolean).join(" · "));
    setChanges(null);
    if (props.closeOnSave) {
      release();
      onClose();
    }
  };
  const selected = models.find((item) => item.id === selectedId) ?? (selectedId ? undefined : models[0]);
  const providerClients = normalizeHarnessClients(plugin ? props.clients : provider?.enabled_clients);
  const blockedClients = ALL_HARNESS_CLIENTS.filter((client) => !providerClients.includes(client));

  useEffect(() => {
    if (!open) {
      setSelectedId("");
      setTestId(null);
      setChanges(null);
    }
  }, [open]);

  if (!open || !selected) return null;
  if (testId) return <ImageTestModal fixed initialId={testId} onClose={() => setTestId(null)} />;

  const pluginModel = "modelId" in selected ? selected : null;
  const modelId = "modelId" in selected ? selected.modelId : selected.model_id;
  const selection = pluginModel?.configuredClients ?? pluginModel?.visibleClients;
  const saved =
    "modelId" in selected
      ? {
          display_name: selected.displayName,
          image_generation: selected.imageGeneration,
          enabled: selected.enabled,
          visible_clients: selection?.length === ALL_HARNESS_CLIENTS.length ? null : selection,
        }
      : draftFromModel(selected);
  const draft: ModelDraft = selectedId === selected.id && changes ? changes : saved;
  const supported = pluginModel ? pluginModel.supportsImageGeneration === true : provider?.type !== "anthropic";
  const image = Boolean(draft.image_generation);
  const cursor = providerClients.includes("cursor");
  const switchLabel = image ? t("允许 Cursor 使用") : t("启用模型");
  const canTest =
    image === Boolean(saved.image_generation) && pluginModel?.enabled !== false && draft.enabled !== false;
  const setDraft = (value: ModelDraft) => {
    setSelectedId(selected.id);
    setChanges(value);
  };

  const numberValue = (value: string) => (value === "" ? null : Math.trunc(Number(value)));

  const toggleReasoningLevel = (level: string) => {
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
    if (plugin) {
      const persisted = await props.onSaveModel({
        modelId,
        displayName: draft.display_name.trim(),
        enabled: Boolean(draft.enabled),
        imageGeneration: image,
        ...(draft.visible_clients === saved.visible_clients
          ? {}
          : { visibleClients: draft.visible_clients ?? [...ALL_HARNESS_CLIENTS] }),
      });
      if (persisted) finish();
      return;
    }
    const persisted = await props.onSaveModel(selected.id, {
      ...draft,
      display_name: draft.display_name.trim(),
      tooltip_data: (draft.tooltip_data ?? "").trim(),
      supported_reasoning_levels: draft.supported_reasoning_levels ?? [],
      preset_context: draft.preset_context || null,
      preset_effort: draft.preset_effort || null,
      preset_fast: draft.preset_fast ?? null,
    });
    if (persisted) finish();
  };

  const presetContextOptions = buildPresetContextOptions(draft.context_window_tokens ?? null);
  const presetContextInvalid = Boolean(
    draft.preset_context && !presetContextOptions.some((option) => option.value === draft.preset_context),
  );
  const presetEffortSupported =
    (draft.supported_reasoning_levels?.length ?? 0) > 0
      ? (draft.supported_reasoning_levels ?? [])
      : REASONING_LEVEL_CHOICES.map((choice) => choice.value);
  const presetEffortInvalid = Boolean(draft.preset_effort && !presetEffortSupported.includes(draft.preset_effort));

  const inheritProviderClients = draft.visible_clients == null;
  const effectiveDraftClients: HarnessClient[] = inheritProviderClients
    ? providerClients
    : normalizeHarnessClients(draft.visible_clients);

  if (discard !== undefined)
    return (
      <ConfirmDialog
        open
        title={t("放弃未保存的修改？")}
        onCancel={() => setDiscard(undefined)}
        onConfirm={() => {
          setDiscard(undefined);
          setChanges(null);
          if (discard) setSelectedId(discard);
          else {
            release();
            onClose();
          }
        }}
      >
        {t("切换后将丢失当前表单中的修改。")}
      </ConfirmDialog>
    );
  return (
    <Modal
      side
      open
      title={t("模型设置")}
      busy={saving}
      onClose={() => (changes ? setDiscard("") : onClose())}
      onSubmit={() => void handleSave()}
      submitLabel={t("保存")}
      submitDisabled={!draft.display_name.trim() || (image && !supported)}
      secondaryAction={
        canTest ? (
          <>
            {!image && !props.context && (
              <Button
                disabled={saving || !!changes}
                variant="ghost"
                onClick={() => {
                  navigate("/routing-groups?model=" + encodeURIComponent(selected.id));
                }}
              >
                {t("新建路由组")}
              </Button>
            )}
            <Button
              disabled={saving || (image && (!cursor || !supported))}
              onClick={() =>
                image ? setTestId(selected.id) : onTestModel({ id: selected.id, display_name: saved.display_name })
              }
            >
              {image ? t("测试生图") : t("测试此模型")}
            </Button>
          </>
        ) : undefined
      }
    >
      {props.context}
      <div className={styles.modelSettingsLayout}>
        {models.length > 1 && (
          <div className={styles.modelSettingsTabs} role="tablist" aria-label={t("模型")}>
            {models.map((item) => (
              <button
                key={item.id}
                type="button"
                role="tab"
                aria-selected={item.id === selected.id}
                className={`${styles.modelSettingsTab} ${item.id === selected.id ? styles.modelSettingsTabActive : ""}`}
                disabled={saving}
                onClick={() => {
                  if (changes && selected.id !== item.id) setDiscard(item.id);
                  else setSelectedId(item.id);
                }}
              >
                {"modelId" in item ? item.displayName : item.display_name}
              </button>
            ))}
          </div>
        )}

        <div className={styles.modelSettingsMeta}>
          <span>{t("上游模型 ID")}</span>
          <code>{modelId}</code>
        </div>

        <div className={styles.modelSectionTitle}>{t("基础信息")}</div>
        <div className={styles.grid}>
          <FormField
            label={t("显示名称")}
            hint={t("用于界面及 Cursor、Codex、Claude Code 模型列表展示，不改变发送给上游的模型 ID。")}
          >
            <TextInput
              placeholder={modelId}
              value={draft.display_name}
              onChange={(event) => setDraft({ ...draft, display_name: event.target.value })}
            />
          </FormField>

          {provider && (
            <FormField label={t("备注（可选）")} hint={t("显示在模型说明中；留空时自动显示供应商名称。")}>
              <TextInput
                placeholder={provider.name}
                value={draft.tooltip_data ?? ""}
                onChange={(event) => setDraft({ ...draft, tooltip_data: event.target.value })}
              />
            </FormField>
          )}
        </div>

        <div className={styles.modelInheritRow}>
          <div className={styles.modelInheritCopy}>
            <strong>{t("模型用途")}</strong>
            <small>
              {!provider
                ? !supported && t("此插件未提供生图接口，请更新插件或使用支持生图的渠道。")
                : provider.type === "anthropic"
                  ? t("此协议不支持图片生成。")
                  : provider.type === "gemini"
                    ? t("使用 Gemini generateContent 接口，需支持 PNG 输出。")
                    : t("使用 OpenAI Images 接口，仅供 Cursor 生图。请确保供应商支持返回 Base64 PNG。")}
            </small>
            {image && !saved.image_generation && <small>{t("保存后可测试生图。")}</small>}
          </div>
          <ModelPurpose
            image={image}
            supported={supported}
            onChange={(image_generation) => setDraft({ ...draft, image_generation })}
          />
        </div>

        {!image && (
          <>
            <div className={styles.modelSectionTitle}>
              {t("客户端分发")} · {t("实际开放范围")}{" "}
              <ClientBadges clients={effectiveModelClients(providerClients, draft.visible_clients)} />
            </div>
            <div className={styles.modelClientBlock}>
              <div className={styles.modelInheritRow}>
                <div className={styles.modelInheritCopy}>
                  <strong>{t("跟随供应商客户端设置")}</strong>
                  <small>
                    {inheritProviderClients
                      ? t("当前跟随供应商，关闭后可单独选择允许使用此模型的客户端。")
                      : t("取消勾选后，该客户端的已有对话和路由组也将无法使用此模型。")}
                  </small>
                </div>
                <Switch
                  label={t("跟随供应商客户端设置")}
                  checked={inheritProviderClients}
                  onChange={(inherit) =>
                    setDraft({
                      ...draft,
                      visible_clients: inherit ? null : [...providerClients],
                    })
                  }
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
          </>
        )}
        {image || !provider ? (
          <div className={styles.modelInheritRow}>
            <div className={styles.modelInheritCopy}>
              <strong>{switchLabel}</strong>
              {image && (
                <small>
                  {cursor ? t("保存后可在「Cursor → 功能」中选择此模型。") : t("请先在供应商设置中启用 Cursor。")}
                </small>
              )}
            </div>
            <Switch
              label={switchLabel}
              checked={
                plugin
                  ? Boolean(draft.enabled && (!image || cursor))
                  : effectiveModelClients(providerClients, draft.visible_clients).includes("cursor")
              }
              disabled={image && !cursor}
              onChange={(enabled) =>
                setDraft(plugin ? { ...draft, enabled } : { ...draft, visible_clients: enabled ? ["cursor"] : [] })
              }
            />
          </div>
        ) : (
          <>
            <details>
              <summary className={styles.modelSectionTitle}>{t("上下文与推理能力")}</summary>
              <div className={styles.grid}>
                <FormField
                  label={t("上下文窗口 Token")}
                  hint={t(
                    "同时影响 Cursor 上下文选项、Codex context_window，以及 Claude Code 自动启用 [1m]（≥ 1,000,000）。",
                  )}
                >
                  <TextInput
                    type="number"
                    min={1}
                    step={1}
                    placeholder={t("留空使用默认值")}
                    value={draft.context_window_tokens ?? ""}
                    onChange={(event) =>
                      setDraft({ ...draft, context_window_tokens: numberValue(event.target.value) })
                    }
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
                        onChange={(event) =>
                          setDraft({ ...draft, anthropic_max_tokens: numberValue(event.target.value) })
                        }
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
                        onChange={(event) =>
                          setDraft({ ...draft, thinking_budget_tokens: numberValue(event.target.value) })
                        }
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
                        onChange={(event) =>
                          setDraft({ ...draft, max_completion_tokens: numberValue(event.target.value) })
                        }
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
                          onChange={(event) =>
                            setDraft({ ...draft, thinking_budget_tokens: numberValue(event.target.value) })
                          }
                        />
                      </FormField>
                    )}
                  </>
                )}

                <FormField
                  className={styles.fullWidth}
                  label={t("支持推理档位（可选）")}
                  hint={t(
                    "决定 Codex 模型目录中的可选推理档位与 Claude Code 的 max 推理能力声明；不选则自动使用全档位默认值。",
                  )}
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
            </details>
            <details>
              <summary className={styles.modelSectionTitle}>{t("Cursor 默认预设")}</summary>
              <div className={styles.grid}>
                <FormField
                  label={t("默认 Context")}
                  hint={
                    presetContextInvalid
                      ? t("预设 {value} 不可用，下发目录时自动回退默认。", { value: draft.preset_context ?? "" })
                      : t("Cursor 默认上下文档位；手动选择优先。")
                  }
                >
                  <Select
                    ariaLabel={t("默认 Context")}
                    value={draft.preset_context ?? ""}
                    options={[
                      { value: "", label: t("跟随默认") },
                      ...presetContextOptions,
                      ...(presetContextInvalid && draft.preset_context
                        ? [{ value: draft.preset_context, label: `${draft.preset_context} (${t("将回退")})` }]
                        : []),
                    ]}
                    onChange={(value) => setDraft({ ...draft, preset_context: value || null })}
                  />
                </FormField>

                <FormField
                  label={t("默认 Effort")}
                  hint={
                    presetEffortInvalid
                      ? t("预设 {value} 不在支持档位中，请调整或重置。", { value: draft.preset_effort ?? "" })
                      : t("未指定思考强度时的默认档位。")
                  }
                >
                  <Select
                    ariaLabel={t("默认 Effort")}
                    value={draft.preset_effort ?? ""}
                    options={[
                      { value: "", label: t("跟随默认") },
                      ...REASONING_LEVEL_CHOICES.map((choice) => ({ value: choice.value, label: choice.label })),
                    ]}
                    onChange={(value) => setDraft({ ...draft, preset_effort: value || null })}
                  />
                </FormField>

                <FormField label={t("默认 Fast")} hint={t("默认是否开启 Fast；手动关闭不受影响。")}>
                  <Select
                    ariaLabel={t("默认 Fast")}
                    value={draft.preset_fast == null ? "" : draft.preset_fast ? "true" : "false"}
                    options={[
                      { value: "", label: t("跟随默认") },
                      { value: "true", label: t("开启") },
                      { value: "false", label: t("关闭") },
                    ]}
                    onChange={(value) =>
                      setDraft({
                        ...draft,
                        preset_fast: value === "" ? null : value === "true",
                      })
                    }
                  />
                </FormField>
              </div>
            </details>
          </>
        )}
      </div>
    </Modal>
  );
}

function draftFromModel(model: ProviderModelUpdateInput): ProviderModelUpdateInput {
  return {
    image_generation: model.image_generation ?? false,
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
    preset_context: model.preset_context ?? null,
    preset_effort: model.preset_effort ?? null,
    preset_fast: model.preset_fast ?? null,
  };
}

function buildPresetContextOptions(contextWindowTokens: number | null) {
  const options: Array<{ value: string; label: string }> = STANDARD_CONTEXT_PRESETS.map((item) => ({
    value: item.value,
    label: item.label,
  }));
  if (
    contextWindowTokens &&
    contextWindowTokens > 0 &&
    !STANDARD_CONTEXT_PRESETS.some((item) => item.tokens === contextWindowTokens)
  ) {
    const label =
      contextWindowTokens >= 1_000_000
        ? `${Math.round(contextWindowTokens / 100_000) / 10}M`
        : contextWindowTokens >= 1_000
          ? `${Math.round(contextWindowTokens / 1_000)}K`
          : String(contextWindowTokens);
    options.push({ value: String(contextWindowTokens), label: `${label} (${t("自定义")})` });
  }
  return options;
}

function effortOptions(optional: boolean, supportedLevels: string[] = []) {
  const levels =
    supportedLevels.length > 0
      ? supportedLevels.map((level) => ({ value: level, label: level }))
      : [
          { value: "low", label: "Low" },
          { value: "medium", label: "Medium" },
          { value: "high", label: "High" },
          { value: "xhigh", label: "Extra High" },
          { value: "max", label: "Max" },
        ];
  return [...(optional ? [{ value: "", label: t("不设置") }] : []), ...levels];
}
