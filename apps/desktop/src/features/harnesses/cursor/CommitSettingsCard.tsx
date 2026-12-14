import { useCallback, useEffect, useMemo, useState } from "react";
import { controlApi } from "../../../api/client";
import type { CommitSettingsView } from "../../../api/generated";
import { commitPromptLocale } from "../../../i18n/runtime";
import { useI18n } from "../../../i18n/store";
import { useModels } from "../../../api/models";
import { usePlugins } from "../../../api/plugins";
import { Button } from "../../../ui/Button";
import { Modal } from "../../../ui/Modal";
import { ModelSelect } from "../../../ui/ModelSelect";
import { SourceBadge } from "../../../ui/SourceBadge";
import { TitledCard } from "../../../ui/TitledCard";
import { useMessage } from "../../../ui/message";
import controls from "../../../ui/Controls.module.scss";
import { buildModelSelectOptions } from "../../../shared/utils/modelOptions";
import harnessStyles from "../HarnessPage.module.scss";
import styles from "./CommitSettingsCard.module.scss";

function errorText(cause: unknown) {
  return cause instanceof Error ? cause.message : String(cause);
}

export function CommitSettingsCard() {
  const { data: modelCatalog } = useModels();
  const models = modelCatalog?.items ?? [];
  const { data: plugins = [] } = usePlugins();
  const { locale } = useI18n();
  const message = useMessage();
  const [view, setView] = useState<CommitSettingsView | null>(null);
  const [modelDraft, setModelDraft] = useState("");
  const [editing, setEditing] = useState(false);
  const [savingModel, setSavingModel] = useState(false);
  const [promptOpen, setPromptOpen] = useState(false);
  const [promptDraft, setPromptDraft] = useState("");
  const [savingPrompt, setSavingPrompt] = useState(false);

  useEffect(() => {
    let active = true;
    void (async () => {
      try {
        let loaded = await controlApi.settingsCommitGet({ headers: { "accept-language": locale } });
        const promptLocale = commitPromptLocale(locale);
        if (!loaded.prompt.trim() && loaded.prompt_locale !== promptLocale) {
          loaded = await controlApi.settingsCommitUpdate({
            model_id: loaded.model_id,
            prompt: "",
            prompt_locale: promptLocale,
          });
        }
        if (active) {
          setView(loaded);
          setModelDraft(loaded.model_id);
        }
      } catch (cause) {
        if (active) message(errorText(cause));
      }
    })();
    return () => {
      active = false;
    };
  }, [locale, message]);

  const modelOptions = useMemo(
    () => buildModelSelectOptions({
      models,
      plugins,
      locale,
      client: "cursor",
      leading: [{ value: "", label: t("直连"), group: "Cursor" }],
      includeModelIdInLabel: true,
      fallbackValue: view?.model_id || undefined,
      fallbackGroup: "Cursor",
    }),
    [locale, models, plugins, view],
  );

  const persist = useCallback(
    async (modelId: string, prompt: string) => {
      if (!view) return null;
      const normalizedPrompt =
        prompt.trim() === view.default_prompt.trim() ? "" : prompt.trim();
      return controlApi.settingsCommitUpdate({
        model_id: modelId,
        prompt: normalizedPrompt,
        prompt_locale: commitPromptLocale(locale),
      });
    },
    [view, locale],
  );

  const editModel = useCallback(() => {
    if (!view) return;
    setModelDraft(view.model_id);
    setEditing(true);
  }, [view]);

  const cancelModelEdit = useCallback(() => {
    setModelDraft(view?.model_id ?? "");
    setEditing(false);
  }, [view]);

  const saveModel = useCallback(async () => {
    if (!view) return;
    setSavingModel(true);
    try {
      const saved = await persist(modelDraft, view.prompt);
      if (saved) {
        setView(saved);
        setModelDraft(saved.model_id);
        setEditing(false);
      }
    } catch (cause) {
      message(errorText(cause));
    } finally {
      setSavingModel(false);
    }
  }, [modelDraft, view, persist, message]);

  const openPrompt = useCallback(() => {
    if (!view) return;
    setPromptDraft(view.prompt || view.default_prompt);
    setPromptOpen(true);
  }, [view]);

  const savePrompt = useCallback(async () => {
    if (!view) return;
    setSavingPrompt(true);
    try {
      const saved = await persist(view.model_id, promptDraft);
      if (saved) setView(saved);
      setPromptOpen(false);
      message(t("提示词设置已保存"));
    } catch (cause) {
      message(errorText(cause));
    } finally {
      setSavingPrompt(false);
    }
  }, [view, promptDraft, persist, message]);

  const resetPrompt = useCallback(() => {
    if (!view) return;
    setPromptDraft(view.default_prompt);
  }, [view]);

  const selectedOption = modelOptions.find((option) => option.value === view?.model_id);
  const selectedModelLabel = selectedOption?.label
    ?? view?.model_id
    ?? t("加载中…");
  const selectedSource = selectedOption && selectedOption.value && selectedOption.group !== "Cursor"
    ? selectedOption.group
    : null;

  const action = editing ? (
    <div className={harnessStyles.cardActions}>
      <Button size="small" disabled={savingModel} onClick={cancelModelEdit}>{t("取消")}</Button>
      <Button variant="primary" size="small" disabled={savingModel} onClick={() => void saveModel()}>
        {savingModel ? t("保存中…") : t("保存")}
      </Button>
    </div>
  ) : (
    <div className={harnessStyles.cardActions}>
      <Button size="small" disabled={!view} onClick={openPrompt}>{t("提示词设置")}</Button>
      <Button size="small" disabled={!view} onClick={editModel}>{t("编辑")}</Button>
    </div>
  );

  return (
    <>
      <TitledCard title={t("Commit 提交代码模型设置")} action={action}>
        <div className={harnessStyles.cardBody}>
          <div className={harnessStyles.row}>
            <div className={harnessStyles.rowLabel}>
              <strong>{t("生成模型")}</strong>
              <small>{t("为 Cursor Git 提交信息指定生成模型；选择直连时沿用默认行为。")}</small>
            </div>
            {editing ? (
              <div className={harnessStyles.rowControl}>
                <ModelSelect
                  mode="single"
                  value={modelDraft}
                  options={modelOptions}
                  disabled={savingModel}
                  label={t("生成模型")}
                  onChange={setModelDraft}
                />
              </div>
            ) : (
              <div className={harnessStyles.rowValue}>
                <span>{selectedModelLabel}</span>
                {selectedSource && <SourceBadge label={selectedSource} compact />}
              </div>
            )}
          </div>
        </div>
      </TitledCard>

      <Modal
        open={promptOpen}
        title={t("提示词设置")}
        wide
        fullHeight
        busy={savingPrompt}
        onClose={() => setPromptOpen(false)}
        onSubmit={() => void savePrompt()}
        submitLabel={t("保存")}
        closeLabel={t("取消")}
        secondaryAction={
          <button type="button" className={controls.secondary} onClick={resetPrompt}>
            {t("恢复默认")}
          </button>
        }
      >
        <textarea
          className={styles.promptEditor}
          value={promptDraft}
          spellCheck={false}
          aria-label={t("提交信息提示词")}
          onChange={(event) => setPromptDraft(event.target.value)}
        />
      </Modal>
    </>
  );
}
