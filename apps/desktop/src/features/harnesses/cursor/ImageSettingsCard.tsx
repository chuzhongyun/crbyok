import {useDraftGuard,useDestination} from "../../../routes/useDestination";
import { FeatureRow } from "./FeatureRow";
import { useState } from "react";
import { useImageGeneration } from "../../../api/settings";
import { useI18n } from "../../../i18n/store";
import { buildModelSelectOptions } from "../../../shared/utils/modelOptions";
import { Button } from "../../../ui/Button";
import { ImageTestModal } from "../../models/ImageTestModal";
import { ModelSelect } from "../../../ui/ModelSelect";
import { SourceBadge } from "../../../ui/SourceBadge";
import styles from "../HarnessPage.module.scss";

export function ImageSettingsCard() {
  const { view, save } = useImageGeneration();
  const { locale } = useI18n();
  const navigate = useDestination();
  const [draft, setDraft] = useState<string | null>(null);
  const [testId, setTestId] = useState<string | null>(null);
  const settings = view.data?.settings;
  const saved = settings?.mode === "fixed" ? settings.model_hash ?? "" : settings?.mode;
  const models = view.data?.models ?? [];
  const pluginImages = view.data?.plugin_models ?? [];
  const hasModels = models.length + pluginImages.length > 0;
  const options = buildModelSelectOptions({
    models, pluginImages, plugins: [], locale, client: "cursor", includeModelIdInLabel: true,
    leading: [
      { value: "off", label: t("关闭"), group: "Cursor" },
      ...(hasModels ? [{ value: "ask", label: t("每次询问"), group: "Cursor" }] : []),
    ],
  });
  const selected = options.find((option) => option.value === saved);
  const available = [...models, ...pluginImages].some((model) => model.id === saved);
  const editing = draft !== null;
  useDraftGuard(editing&&draft!==(saved??""),"page");
  const submit = () => {
    if (!draft || save.isPending) return;
    save.mutate(draft === "off" || draft === "ask" ? { mode: draft } : { mode: "fixed", model_hash: draft }, {
      onSuccess: () => setDraft(null),
    });
  };

  const description = t("在对话中确认后才会生图，可能产生费用。选择「每次询问」可在确认时选模型。");
  const unavailable = settings?.mode === "fixed" && !available;

  if (!editing) {
    const configureProvider = !hasModels && saved === "off";
    return (
      <FeatureRow
        label={t("图片生成模型")}
        disabled={!settings && !view.isError}
        description={view.error ? <span role="alert">{view.error.message}</span>
          : unavailable ? <span role="alert">{t("原图片模型已不可用，请重新选择或关闭。")}</span>
          : configureProvider ? t("未启用图片模型") : description}
        onOpen={() => {
          if (view.isError) void view.refetch();
          else if (configureProvider) navigate("/models?client=cursor&purpose=image");
          else setDraft(saved ?? "");
        }}
      >
        <span>{view.isError ? t("重试") : view.isPending ? t("加载中…") : configureProvider
          ? t("查看图片模型") : selected?.label ?? (saved === "ask" ? t("每次询问") : t("不可用"))}</span>
        {available && selected?.group && <SourceBadge label={selected.group} compact />}
      </FeatureRow>
    );
  }

  return (
    <>
      <div className={styles.row}>
        <div className={styles.rowLabel}>
          <strong>{t("图片生成模型")}</strong>
          <small>{description}</small>
          {hasModels ? (
            <span><Button variant="link" disabled={save.isPending} onClick={() => setTestId(
              models.some(m => m.id === draft) || pluginImages.some(m => m.id === draft) ? draft : ""
            )}>{t("测试生图")}</Button></span>
          ) : (
            <small>{t("未启用图片模型")} <button type="button" className={styles.textButton} onClick={() => navigate("/models?client=cursor&purpose=image")}>{t("查看图片模型")}</button></small>
          )}
          {unavailable && <small role="alert">{t("原图片模型已不可用，请重新选择或关闭。")}</small>}
          {save.error && <small role="alert">{save.error.message}</small>}
        </div>
        <div className={styles.rowControl}>
          <ModelSelect mode="single" label={t("图片生成模型")} options={options} value={draft} disabled={save.isPending} onChange={setDraft} />
        </div>
        <div className={styles.cardActions}>
          <Button size="small" disabled={save.isPending} onClick={() => { setDraft(null); save.reset(); }}>{t("取消")}</Button>
          <Button size="small" variant="primary" disabled={save.isPending || !options.some((option) => option.value === draft)} onClick={submit}>
            {save.isPending ? t("保存中…") : t("保存")}
          </Button>
        </div>
      </div>
      {testId !== null && <ImageTestModal initialId={testId} onClose={() => setTestId(null)} />}
    </>
  );
}
