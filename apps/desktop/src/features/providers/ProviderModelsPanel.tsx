import { useMemo, useState } from "react";
import type { HarnessClient, ProviderModelInput } from "../../api/generated";
import type { Provider, ProviderModel } from "../../api/providers";
import { formatContextShort, groupByModelFamily } from "../../shared/utils/modelFamily";
import { Button } from "../../ui/Button";
import { Card } from "../../ui/Card";
import { TextInput } from "../../ui/FormControls";
import { Icon } from "../../ui/Icon";
import { SegmentedGroup } from "../../ui/SegmentedGroup";
import { checkIcon, chevronDownIcon, chevronUpIcon } from "../../ui/icons";
import { effectiveModelClients, normalizeHarnessClients } from "../../shared/utils/modelClients";
import { formatClientBadgeSummary } from "./ClientTargetPicker";
import { ModelPurpose } from "../models/ModelPurpose";
import { ModelTestResult, type ModelTestState } from "../models/ModelTestResult";
import styles from "./ProvidersPage.module.scss";

type FilterTab = "all" | "selected" | "image";

const COLLAPSE_THRESHOLD = 14;

export function ProviderModelsPanel({
  provider,
  busy,
  discovering,
  testingIds,
  testResults,
  onSyncModels,
  onDiscover,
  onTestProviderModels,
  onCancelProviderTests,
  onOpenModelSettings,
}: {
  provider: Provider;
  busy: boolean;
  discovering: boolean;
  testingIds: Set<string>;
  testResults: Map<string, ModelTestState>;
  onSyncModels: (models: ProviderModelInput[]) => Promise<void>;
  onDiscover: () => Promise<void>;
  onTestProviderModels: () => Promise<void>;
  onCancelProviderTests: () => Promise<void>;
  onOpenModelSettings: () => void;
}) {
  const [tab, setTab] = useState<FilterTab>("all");
  const [query, setQuery] = useState("");
  const [expanded, setExpanded] = useState(false);
  const [manualImage, setManualImage] = useState(false);
  const [manualModelId, setManualModelId] = useState("");

  const providerClients = useMemo(
    () => normalizeHarnessClients(provider.enabled_clients),
    [provider.enabled_clients],
  );

  const enabledByModelId = useMemo(
    () => new Map(provider.models.map((item) => [item.model_id, item])),
    [provider.models],
  );

  const allModelIds = useMemo(() => {
    const seen = new Set<string>();
    const list: string[] = [];
    for (const id of provider.discovered_models) {
      if (id && !seen.has(id)) {
        seen.add(id);
        list.push(id);
      }
    }
    for (const model of provider.models) {
      if (!seen.has(model.model_id)) {
        seen.add(model.model_id);
        list.push(model.model_id);
      }
    }
    return list;
  }, [provider.discovered_models, provider.models]);

  const visibleModelIds = useMemo(() => {
    const needle = query.trim().toLocaleLowerCase();
    return allModelIds.filter((modelId) => {
      if (tab === "image" && !enabledByModelId.get(modelId)?.image_generation) return false;
      if (tab === "selected" && !enabledByModelId.has(modelId)) return false;
      if (!needle) return true;
      const enabled = enabledByModelId.get(modelId);
      return modelId.toLocaleLowerCase().includes(needle)
        || (enabled?.display_name.toLocaleLowerCase().includes(needle) ?? false);
    });
  }, [allModelIds, enabledByModelId, query, tab]);

  const groups = useMemo(
    () => groupByModelFamily(visibleModelIds, (id) => id),
    [visibleModelIds],
  );

  const shouldCollapse = !expanded && !query.trim() && visibleModelIds.length > COLLAPSE_THRESHOLD;
  const anyTesting = provider.models.some((model) => testingIds.has(model.id));

  const toInput = (modelId: string): ProviderModelInput => {
    const existing = enabledByModelId.get(modelId);
    if (existing) {
      return {
        image_generation: existing.image_generation,
        model_id: existing.model_id,
        display_name: existing.display_name,
        tooltip_data: existing.tooltip_data,
        visible_clients: existing.visible_clients ?? null,
        reasoning_effort: existing.reasoning_effort,
        supported_reasoning_levels: existing.supported_reasoning_levels,
        context_window_tokens: existing.context_window_tokens,
        max_completion_tokens: existing.max_completion_tokens,
        anthropic_max_tokens: existing.anthropic_max_tokens,
        anthropic_thinking_effort: existing.anthropic_thinking_effort,
        thinking_budget_tokens: existing.thinking_budget_tokens,
      };
    }
    return {
      model_id: modelId,
      display_name: modelId,
      tooltip_data: "",
      visible_clients: null,
      supported_reasoning_levels: [],
      context_window_tokens: null,
    };
  };

  const toggleModel = (modelId: string) => {
    const currentlyEnabled = enabledByModelId.has(modelId);
    const nextIds = currentlyEnabled
      ? provider.models.filter((item) => item.model_id !== modelId).map((item) => item.model_id)
      : [...provider.models.map((item) => item.model_id), modelId];
    void onSyncModels(nextIds.map(toInput));
  };

  const selectAllVisible = () => {
    const nextSet = new Set(provider.models.map((item) => item.model_id));
    for (const id of visibleModelIds) nextSet.add(id);
    void onSyncModels([...nextSet].map(toInput));
  };

  const deselectAllVisible = () => {
    const visibleSet = new Set(visibleModelIds);
    const nextIds = provider.models
      .map((item) => item.model_id)
      .filter((id) => !visibleSet.has(id));
    void onSyncModels(nextIds.map(toInput));
  };

  const addManualModel = () => {
    const trimmed = manualModelId.trim();
    if (!trimmed) return;
    if (enabledByModelId.has(trimmed)) {
      setManualModelId("");
      return;
    }
    setManualModelId("");
    void onSyncModels([
      ...provider.models.map((item) => toInput(item.model_id)),
      { ...toInput(trimmed), image_generation: manualImage && provider.type !== "anthropic" },
    ]);
  };

  const activeResults = provider.models
    .map((model) => ({ model, testing: testingIds.has(model.id), result: testResults.get(model.id) }))
    .filter((entry) => entry.testing || entry.result);

  return (
    <Card className={styles.panelCard}>
      <div className={styles.modelsFieldLayout}>

        <div className={styles.modelsFieldMain}>
          <div className={styles.modelsTopRow}>
            <SegmentedGroup ariaLabel={t("模型筛选")}>
              <button
                type="button"
                aria-pressed={tab === "all"}
                onClick={() => setTab("all")}
              >
                {t("供应商列表")}
              </button>
              <button
                type="button"
                aria-pressed={tab === "selected"}
                onClick={() => setTab("selected")}
              >
                {t("仅所选 ({count})", { count: provider.models.length })}
              </button>
              <button type="button" aria-pressed={tab === "image"} onClick={() => setTab("image")}>
                {t("生图模型")}
              </button>
            </SegmentedGroup>

            <div className={styles.modelsSearch}>
              <TextInput
                placeholder={t("搜索模型…")}
                value={query}
                onChange={(event) => setQuery(event.target.value)}
              />
            </div>
          </div>

          <div className={styles.modelsBulkRow}>
            <Button size="small" disabled={busy || visibleModelIds.length === 0} onClick={selectAllVisible}>
              {t("全选")}
            </Button>
            <Button size="small" disabled={busy || provider.models.length === 0} onClick={deselectAllVisible}>
              {t("全不选")}
            </Button>
          </div>

          <div className={styles.modelsCatalogWrap}>
            {groups.length === 0 ? (
              <div className={styles.modelsEmpty}>
                {allModelIds.length === 0
                  ? t("尚未获取模型列表，点击下方「重新获取模型」或在输入框手动添加模型 ID。")
                  : t("没有匹配的模型")}
              </div>
            ) : (
              <div className={`${styles.modelsCatalog} ${shouldCollapse ? styles.modelsCatalogCollapsed : ""}`}>
                {groups.map((group) => (
                  <div className={styles.familyGroup} key={group.family}>
                    <div className={styles.familyHeader}>{group.family}</div>
                    <div className={styles.chipGrid}>
                      {group.items.map((modelId) => {
                        const enabled = enabledByModelId.get(modelId);
                        const contextTag = enabled?.image_generation ? t("图片生成") : formatContextShort(enabled?.context_window_tokens);
                        return (
                          <ModelChip
                            key={modelId}
                            modelId={modelId}
                            enabled={enabled}
                            providerClients={providerClients}
                            contextTag={contextTag}
                            disabled={busy}
                            onToggle={() => toggleModel(modelId)}
                          />
                        );
                      })}
                    </div>
                  </div>
                ))}
                {shouldCollapse && <div className={styles.catalogFade} aria-hidden="true" />}
              </div>
            )}

            {!query.trim() && visibleModelIds.length > COLLAPSE_THRESHOLD && (
              <div className={styles.expandToggleRow}>
                <button
                  type="button"
                  className={styles.expandToggleButton}
                  onClick={() => setExpanded((current) => !current)}
                >
                  <span>{expanded ? t("收起列表") : t("展开列表")}</span>
                  <Icon icon={expanded ? chevronUpIcon : chevronDownIcon} size="1em" />
                </button>
              </div>
            )}
          </div>

          <div className={styles.modelsFooter}>
            <div className={styles.manualAdd}>
              <TextInput
                className={styles.manualInput}
                placeholder={t("添加模型 ID…")}
                value={manualModelId}
                onChange={(event) => setManualModelId(event.target.value)}
                onKeyDown={(event) => {
                  if (event.key === "Enter") {
                    event.preventDefault();
                    addManualModel();
                  }
                }}
              />
              {provider.type !== "anthropic" && <ModelPurpose image={manualImage} onChange={setManualImage} />}
              <Button size="small" disabled={busy || !manualModelId.trim()} onClick={addManualModel}>
                {t("添加模型")}
              </Button>
            </div>

            <div className={styles.footerButtons}>
              <Button size="small" disabled={busy || discovering} onClick={() => void onDiscover()}>
                {discovering ? t("获取中…") : t("重新获取模型")}
              </Button>
              <Button
                size="small"
                disabled={busy || (!anyTesting && !provider.models.some((model) => !model.image_generation))}
                onClick={() => void (anyTesting ? onCancelProviderTests() : onTestProviderModels())}
              >
                {anyTesting ? t("取消测试") : t("测试模型")}
              </Button>
              <Button
                size="small"
                disabled={provider.models.length === 0}
                onClick={onOpenModelSettings}
              >
                {t("模型设置")}
              </Button>
            </div>

            <span className={styles.discoveredMeta}>
              {formatDiscoveredMeta(provider.discovered_at_ms)} · {t("模型测试将发送真实请求，可能产生费用。")}
            </span>
          </div>

          {activeResults.length > 0 && (
            <div className={styles.providerTestList}>
              {anyTesting && activeResults.length > 1 && <span role="status">
                {t("已完成 {done} / {total}", { done: activeResults.filter((item) => !item.testing).length, total: activeResults.length })}
              </span>}
              {activeResults.map(({ model, testing, result }) => (
                <div className={styles.providerTestRow} key={model.id}>
                  <span className={styles.providerTestName}>{model.display_name}</span>
                  <ModelTestResult compact state={result} testing={testing} />
                </div>
              ))}
            </div>
          )}
        </div>
      </div>
    </Card>
  );
}

function ModelChip({
  modelId,
  enabled,
  providerClients,
  contextTag,
  disabled,
  onToggle,
}: {
  modelId: string;
  enabled: ProviderModel | undefined;
  providerClients: readonly HarnessClient[];
  contextTag: string | null;
  disabled: boolean;
  onToggle: () => void;
}) {
  const checked = Boolean(enabled);
  const label = enabled && enabled.display_name !== modelId ? enabled.display_name : modelId;
  const clientBadge = enabled && !enabled.image_generation
    ? formatClientBadgeSummary(
      effectiveModelClients(providerClients, enabled.visible_clients),
      providerClients,
    )
    : null;
  return (
    <button
      type="button"
      className={`${styles.modelChip} ${checked ? styles.modelChipSelected : ""}`}
      aria-pressed={checked}
      disabled={disabled}
      title={enabled && enabled.display_name !== modelId ? `${enabled.display_name} (${modelId})` : modelId}
      onClick={onToggle}
    >
      {checked && <Icon icon={checkIcon} size="0.95em" className={styles.modelChipCheck} />}
      <span className={styles.modelChipLabel}>{label}</span>
      {contextTag && <span className={styles.modelChipMeta}>{contextTag}</span>}
      {clientBadge && <span className={styles.modelChipMeta}>{clientBadge}</span>}
    </button>
  );
}

function formatDiscoveredMeta(discoveredAtMs: number | null | undefined): string {
  if (!discoveredAtMs) return t("尚未获取");
  const diffMinutes = Math.max(0, Math.floor((Date.now() - discoveredAtMs) / 60_000));
  if (diffMinutes < 1) return t("供应商列表 · 刚刚更新");
  if (diffMinutes < 60) return t("供应商列表 · {minutes}分钟前", { minutes: diffMinutes });
  const diffHours = Math.floor(diffMinutes / 60);
  if (diffHours < 24) return t("供应商列表 · {hours}小时前", { hours: diffHours });
  return t("供应商列表 · {days}天前", { days: Math.floor(diffHours / 24) });
}
