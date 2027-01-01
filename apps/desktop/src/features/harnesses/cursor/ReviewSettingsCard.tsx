import {useDraftGuard} from "../../../routes/useDestination";
import { FeatureRow } from "./FeatureRow";
import { useCallback, useEffect, useMemo, useState } from "react";
import type {
  AgentReviewBudget,
  AgentReviewMode,
  AutoReviewMode,
  ReviewSettings,
  ReviewSettingsView,
} from "../../../api/generated";
import { useModels } from "../../../api/models";
import { usePlugins } from "../../../api/plugins";
import { useReviewSettings, useUpdateReviewSettings } from "../../../api/settings";
import { useI18n } from "../../../i18n/store";
import { buildModelSelectOptions } from "../../../shared/utils/modelOptions";
import { Button } from "../../../ui/Button";
import controls from "../../../ui/Controls.module.scss";
import { TextInput } from "../../../ui/FormControls";
import { Modal } from "../../../ui/Modal";
import { ModelSelect } from "../../../ui/ModelSelect";
import { Select } from "../../../ui/Select";
import { SourceBadge } from "../../../ui/SourceBadge";
import { Switch } from "../../../ui/Switch";
import { TitledCard } from "../../../ui/TitledCard";
import { useMessage } from "../../../ui/message";
import harnessStyles from "../HarnessPage.module.scss";
import promptStyles from "./CommitSettingsCard.module.scss";

function errorText(cause: unknown) {
  return cause instanceof Error ? cause.message : String(cause);
}

function toInput(view: ReviewSettingsView): ReviewSettings {
  return {
    agent_review_mode: view.agent_review_mode,
    agent_review_model_id: view.agent_review_model_id,
    agent_review_budget: view.agent_review_budget,
    agent_review_prompt: view.agent_review_prompt,
    auto_review_mode: view.auto_review_mode,
    auto_review_model_id: view.auto_review_model_id,
    auto_review_timeout_secs: view.auto_review_timeout_secs,
    auto_review_retry_once: view.auto_review_retry_once,
    auto_review_fallback_enabled: view.auto_review_fallback_enabled,
    auto_review_fallback_model_id: view.auto_review_fallback_model_id,
  };
}

const DEFAULT_DRAFT: ReviewSettings = {
  agent_review_mode: "official",
  agent_review_model_id: "",
  agent_review_budget: "standard",
  agent_review_prompt: "",
  auto_review_mode: "official",
  auto_review_model_id: "",
  auto_review_timeout_secs: 15,
  auto_review_retry_once: true,
  auto_review_fallback_enabled: false,
  auto_review_fallback_model_id: "",
};

export function ReviewSettingsCard() {
  const { data: view } = useReviewSettings();
  const update = useUpdateReviewSettings();
  const { data: modelCatalog } = useModels();
  const models = modelCatalog?.items ?? [];
  const { data: plugins = [] } = usePlugins();
  const { locale } = useI18n();
  const message = useMessage();

  const [draft, setDraft] = useState<ReviewSettings>(DEFAULT_DRAFT);
  const [editing, setEditing] = useState(false);
  const [promptOpen, setPromptOpen] = useState(false);
  const [promptDraft, setPromptDraft] = useState("");
  const [savingPrompt, setSavingPrompt] = useState(false);
  useDraftGuard((editing && !!view && JSON.stringify(draft)!==JSON.stringify(toInput(view)))||(promptOpen&&promptDraft!==(view?.agent_review_prompt||view?.default_agent_review_prompt)),"page");

  useEffect(() => {
    if (view && !editing) {
      setDraft(toInput(view));
    }
  }, [view, editing]);

  const makeModelOptions = useCallback(
    (fallbackValue: string) =>
      buildModelSelectOptions({
        models,
        plugins,
        locale,
        client: "cursor",
        includeModelIdInLabel: true,
        fallbackValue: fallbackValue || undefined,
        fallbackGroup: "Cursor",
      }),
    [locale, models, plugins],
  );

  const agentModelOptions = useMemo(
    () => makeModelOptions(editing ? draft.agent_review_model_id : (view?.agent_review_model_id ?? "")),
    [draft.agent_review_model_id, editing, makeModelOptions, view?.agent_review_model_id],
  );
  const autoModelOptions = useMemo(
    () => makeModelOptions(editing ? draft.auto_review_model_id : (view?.auto_review_model_id ?? "")),
    [draft.auto_review_model_id, editing, makeModelOptions, view?.auto_review_model_id],
  );
  const fallbackModelOptions = useMemo(
    () => makeModelOptions(editing ? draft.auto_review_fallback_model_id : (view?.auto_review_fallback_model_id ?? "")),
    [draft.auto_review_fallback_model_id, editing, makeModelOptions, view?.auto_review_fallback_model_id],
  );

  const renderModelReadout = (
    modelId: string,
    options: ReturnType<typeof makeModelOptions>,
  ) => {
    if (!modelId) return <span className={harnessStyles.mutedValue}>{t("未选择")}</span>;
    const option = options.find((item) => item.value === modelId);
    const source = option && option.group !== "Cursor" ? option.group : null;
    return (
      <>
        <span>{option?.label ?? modelId}</span>
        {source && <SourceBadge label={source} compact />}
      </>
    );
  };

  const startEdit = () => {
    if (!view) return;
    setDraft(toInput(view));
    setEditing(true);
  };

  const cancelEdit = () => {
    if (view) setDraft(toInput(view));
    setEditing(false);
  };

  const saveEdit = async () => {
    if (!view) return;
    if (draft.agent_review_mode === "byok" && !draft.agent_review_model_id.trim()) {
      message(t("请先选择 Agent Review 模型"));
      return;
    }
    if (draft.auto_review_mode === "byok" && !draft.auto_review_model_id.trim()) {
      message(t("请先选择 Auto-Review 主分类模型"));
      return;
    }
    if (
      draft.auto_review_mode !== "manual"
      && draft.auto_review_fallback_enabled
      && !draft.auto_review_fallback_model_id.trim()
    ) {
      message(t("开启兜底后请选择兜底模型"));
      return;
    }
    try {
      const clampedTimeout = Math.min(120, Math.max(5, Math.round(draft.auto_review_timeout_secs || 15)));
      const saved = await update.mutateAsync({
        ...draft,
        auto_review_timeout_secs: clampedTimeout,
      });
      setDraft(toInput(saved));
      setEditing(false);
      message(t("代码审查设置已保存"));
    } catch (cause) {
      message(errorText(cause));
    }
  };

  const openPrompt = () => {
    if (!view) return;
    setPromptDraft(view.agent_review_prompt || view.default_agent_review_prompt);
    setPromptOpen(true);
  };

  const savePrompt = async () => {
    if (!view) return;
    setSavingPrompt(true);
    try {
      const normalized = promptDraft.trim() === view.default_agent_review_prompt.trim()
        ? ""
        : promptDraft.trim();
      const saved = await update.mutateAsync({
        ...toInput(view),
        agent_review_prompt: normalized,
      });
      setDraft(current => ({ ...current, agent_review_prompt: saved.agent_review_prompt }));
      setPromptOpen(false);
      message(t("提示词设置已保存"));
    } catch (cause) {
      message(errorText(cause));
    } finally {
      setSavingPrompt(false);
    }
  };

  if (!editing) {
    return (
      <TitledCard title={t("代码审查与自动审批")}>
        <div className={harnessStyles.cardBody}>
          <FeatureRow label={t("Agent Review 模式")} disabled={!view} onOpen={startEdit}>
            {view?.agent_review_mode === "byok"
              ? renderModelReadout(view.agent_review_model_id, agentModelOptions)
              : <span>{view ? t("官方直连") : t("加载中…")}</span>}
          </FeatureRow>
          <FeatureRow label={t("Auto-Review 审批模式")} disabled={!view} onOpen={startEdit}
            description={t("控制命令与写操作前的自动审批分类；失败时始终回退手动审批。")}>
            {view?.auto_review_mode === "byok"
              ? renderModelReadout(view.auto_review_model_id, autoModelOptions)
              : <span>{!view ? t("加载中…") : view.auto_review_mode === "manual" ? t("始终手动审批") : t("官方直连")}</span>}
          </FeatureRow>
        </div>
      </TitledCard>
    );
  }

  const action = (
    <div className={harnessStyles.cardActions}>
      <Button size="small" disabled={update.isPending} onClick={cancelEdit}>{t("取消")}</Button>
      <Button variant="primary" size="small" disabled={update.isPending} onClick={() => void saveEdit()}>
        {update.isPending ? t("保存中…") : t("保存")}
      </Button>
    </div>
  );

  return (
    <>
      <TitledCard title={t("代码审查与自动审批")} action={action}>
        <div className={harnessStyles.cardBody}>
          <div className={harnessStyles.row}>
            <div className={harnessStyles.rowLabel}>
              <strong>{t("Agent Review 模式")}</strong>
              <small>{t("接管 Cursor Agent Review 代码审查流程，默认官方直连。")}</small>
              <span><Button variant="link" disabled={update.isPending} onClick={openPrompt}>{t("提示词设置")}</Button></span>
            </div>
            <div className={harnessStyles.rowControl}>
              <Select
                value={draft.agent_review_mode}
                ariaLabel={t("Agent Review 模式")}
                options={[
                  { value: "official", label: t("官方直连") },
                  { value: "byok", label: t("本地模型") },
                ]}
                onChange={(value) => setDraft({ ...draft, agent_review_mode: value as AgentReviewMode })}
              />
            </div>
          </div>

          {draft.agent_review_mode === "byok" && (
            <>
              <div className={harnessStyles.row}>
                <div className={harnessStyles.rowLabel}>
                  <strong>{t("审查模型")}</strong>
                  <small>{t("执行 Agent Review 代码审查时使用的已配置模型。")}</small>
                </div>
                <div className={harnessStyles.rowControl}>
                  <ModelSelect
                    mode="single"
                    value={draft.agent_review_model_id}
                    options={agentModelOptions}
                    disabled={update.isPending}
                    label={t("审查模型")}
                    onChange={(value) => setDraft({ ...draft, agent_review_model_id: value })}
                  />
                </div>
              </div>

              <div className={harnessStyles.row}>
                <div className={harnessStyles.rowLabel}>
                  <strong>{t("上下文预算")}</strong>
                  <small>{t("限制单次代码审查发送给模型的 Diff 与只读工具上下文规模。")}</small>
                </div>
                <div className={harnessStyles.rowControl}>
                  <Select
                    value={draft.agent_review_budget}
                    ariaLabel={t("上下文预算")}
                    options={[
                      { value: "compact", label: t("紧凑（64K）") },
                      { value: "standard", label: t("标准（128K）") },
                      { value: "deep", label: t("深度（256K）") },
                    ]}
                    onChange={(value) => setDraft({ ...draft, agent_review_budget: value as AgentReviewBudget })}
                  />
                </div>
              </div>
            </>
          )}

          <div className={harnessStyles.row}>
            <div className={harnessStyles.rowLabel}>
              <strong>{t("Auto-Review 审批模式")}</strong>
              <small>{t("控制命令与写操作前的自动审批分类；失败时始终回退手动审批。")}</small>
            </div>
            <div className={harnessStyles.rowControl}>
              <Select
                value={draft.auto_review_mode}
                ariaLabel={t("Auto-Review 审批模式")}
                options={[
                  { value: "official", label: t("官方直连") },
                  { value: "byok", label: t("本地模型") },
                  { value: "manual", label: t("始终手动审批") },
                ]}
                onChange={(value) => setDraft({ ...draft, auto_review_mode: value as AutoReviewMode })}
              />
            </div>
          </div>

          {draft.auto_review_mode === "byok" && (
            <div className={harnessStyles.row}>
              <div className={harnessStyles.rowLabel}>
                <strong>{t("主分类模型")}</strong>
                <small>{t("建议使用快速低延迟模型进行自动审批判断。")}</small>
              </div>
              <div className={harnessStyles.rowControl}>
                <ModelSelect
                  mode="single"
                  value={draft.auto_review_model_id}
                  options={autoModelOptions}
                  disabled={update.isPending}
                  label={t("主分类模型")}
                  onChange={(value) => setDraft({ ...draft, auto_review_model_id: value })}
                />
              </div>
            </div>
          )}

          {draft.auto_review_mode !== "manual" && (
            <>
              <div className={harnessStyles.row}>
                <div className={harnessStyles.rowLabel}>
                  <strong>{t("分类超时（秒）")}</strong>
                  <small>{t("总截止时间（5–120 秒），超时后自动转手动审批。")}</small>
                </div>
                <div className={harnessStyles.rowControl}>
                  <TextInput
                    type="number"
                    min={5}
                    max={120}
                    value={String(draft.auto_review_timeout_secs)}
                    aria-label={t("分类超时（秒）")}
                    onChange={(event) => {
                      const next = Number(event.target.value);
                      setDraft({
                        ...draft,
                        auto_review_timeout_secs: Number.isFinite(next) ? next : 15,
                      });
                    }}
                  />
                </div>
              </div>

              <label className={harnessStyles.row}>
                <span className={harnessStyles.rowLabel}>
                  <strong>{t("瞬态失败重试一次")}</strong>
                  <small>{t("仅在网络抖动或输出格式无效且仍有预算时自动重试一次。")}</small>
                </span>
                <Switch
                  checked={draft.auto_review_retry_once}
                  label={t("瞬态失败重试一次")}
                  disabled={update.isPending}
                  onChange={(checked) => setDraft({ ...draft, auto_review_retry_once: checked })}
                />
              </label>

              <label className={harnessStyles.row}>
                <span className={harnessStyles.rowLabel}>
                  <strong>{t("失败时切换兜底模型")}</strong>
                  <small>{t("官方直连或主分类模型失败时，尝试使用指定兜底模型。")}</small>
                </span>
                <Switch
                  checked={draft.auto_review_fallback_enabled}
                  label={t("失败时切换兜底模型")}
                  disabled={update.isPending}
                  onChange={(checked) => setDraft({ ...draft, auto_review_fallback_enabled: checked })}
                />
              </label>

              {draft.auto_review_fallback_enabled && (
                <div className={harnessStyles.row}>
                  <div className={harnessStyles.rowLabel}>
                    <strong>{t("兜底模型")}</strong>
                    <small>{t("主分类失败后的备用审批模型。")}</small>
                  </div>
                  <div className={harnessStyles.rowControl}>
                    <ModelSelect
                      mode="single"
                      value={draft.auto_review_fallback_model_id}
                      options={fallbackModelOptions}
                      disabled={update.isPending}
                      label={t("兜底模型")}
                      onChange={(value) => setDraft({ ...draft, auto_review_fallback_model_id: value })}
                    />
                  </div>
                </div>
              )}
            </>
          )}
        </div>
      </TitledCard>

      <Modal
        open={promptOpen}
        title={t("Agent Review 提示词")}
        wide
        fullHeight
        busy={savingPrompt}
        onClose={() => setPromptOpen(false)}
        onSubmit={() => void savePrompt()}
        submitLabel={t("保存")}
        closeLabel={t("取消")}
        secondaryAction={(
          <button
            type="button"
            className={controls.secondary}
            onClick={() => view && setPromptDraft(view.default_agent_review_prompt)}
          >
            {t("恢复默认")}
          </button>
        )}
      >
        <textarea
          className={promptStyles.promptEditor}
          value={promptDraft}
          spellCheck={false}
          aria-label={t("Agent Review 提示词")}
          onChange={(event) => setPromptDraft(event.target.value)}
        />
      </Modal>
    </>
  );
}
