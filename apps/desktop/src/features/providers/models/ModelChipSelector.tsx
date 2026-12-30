import { useMemo, useState } from "react";
import type { PluginModelDescriptor, PluginProviderDescriptor } from "../../../api/generated";
import { pluginText } from "../../../api/plugins";
import { useI18n } from "../../../i18n/store";
import { groupByModelFamily } from "../../../shared/utils/modelFamily";
import { Button } from "../../../ui/Button";
import { Card } from "../../../ui/Card";
import { TextInput } from "../../../ui/FormControls";
import { Icon } from "../../../ui/Icon";
import { checkIcon, chevronDownIcon, chevronUpIcon } from "../../../ui/icons";
import { SegmentedGroup } from "../../../ui/SegmentedGroup";
import { ModelTestResult, type ModelTestState } from "../../models/ModelTestResult";
import styles from "./ModelChipSelector.module.scss";

type FilterMode = "all" | "selected" | "free" | "image";
const COLLAPSE_THRESHOLD = 18;

export function ModelChipSelector({
  provider,
  busy,
  syncing,
  testingIds,
  testResults,
  onToggleModel,
  onSetAllEnabled,
  onSyncModels,
  onOpenModelSettings,
  onTestModel,
  onTestAllEnabled,
  onCancelAllTests,
}: {
  provider: PluginProviderDescriptor;
  busy: boolean;
  syncing: boolean;
  testingIds: Set<string>;
  testResults: Map<string, ModelTestState>;
  onToggleModel: (model: PluginModelDescriptor, enabled: boolean) => void;
  onSetAllEnabled: (enabled: boolean) => void;
  onSyncModels: () => void;
  onOpenModelSettings?: () => void;
  onTestModel: (model: PluginModelDescriptor) => void;
  onTestAllEnabled: (models: PluginModelDescriptor[]) => void;
  onCancelAllTests: (modelIds: string[]) => void;
}) {
  const { locale } = useI18n();
  const [filter, setFilter] = useState<FilterMode>("all");
  const [query, setQuery] = useState("");
  const [expanded, setExpanded] = useState(false);

  const enabledModels = useMemo(
    () => provider.models.filter((model) => model.enabled),
    [provider.models],
  );
  const chatModels = enabledModels.filter((model) => !model.imageGeneration);
  const freeModels = useMemo(
    () => provider.models.filter(isFreeModel),
    [provider.models],
  );

  const visibleModels = useMemo(() => {
    const needle = query.trim().toLocaleLowerCase();
    return provider.models.filter((model) => {
      if (filter === "image" && !model.imageGeneration) return false;
      if (filter === "selected" && !model.enabled) return false;
      if (filter === "free" && !isFreeModel(model)) return false;
      if (!needle) return true;
      return (
        model.modelId.toLocaleLowerCase().includes(needle) ||
        model.displayName.toLocaleLowerCase().includes(needle)
      );
    });
  }, [filter, provider.models, query]);

  const shouldCollapse = !expanded && !query.trim() && visibleModels.length > COLLAPSE_THRESHOLD;
  const displayedModels = shouldCollapse
    ? visibleModels.slice(0, COLLAPSE_THRESHOLD)
    : visibleModels;

  const groups = useMemo(
    () => groupByModelFamily(displayedModels, (model) => model.modelId),
    [displayedModels],
  );

  const anyTesting = chatModels.some((model) => testingIds.has(model.id));
  const title = pluginText(provider.displayName, locale) || provider.id;

  return (
    <Card className={styles.panel}>
      <div className={styles.header}>
        <div className={styles.titleGroup}>
          <strong>{title}</strong>
          <span>
            {provider.providerType}
            {" · "}
            {t("已启用 {enabled} / {total}", {
              enabled: enabledModels.length,
              total: provider.models.length,
            })}
            {" · "}
            {provider.configured ? t("可调用") : t("未就绪")}
          </span>
        </div>

        <div className={styles.toolbar}>
          {onOpenModelSettings && (
            <Button size="small" disabled={busy || !provider.models.length} onClick={onOpenModelSettings}>
              {t("模型设置")}
            </Button>
          )}
          {chatModels.length > 0 && (
            <Button
              size="small"
              disabled={busy && !anyTesting}
              onClick={() =>
                anyTesting
                  ? onCancelAllTests(chatModels.map((model) => model.id))
                  : onTestAllEnabled(chatModels)}
            >
              {anyTesting ? t("取消全部测试") : t("测试已启用")}
            </Button>
          )}
          {provider.hasModels && (
            <Button size="small" disabled={busy || syncing} onClick={onSyncModels}>
              {syncing ? t("正在同步…") : t("同步模型")}
            </Button>
          )}
        </div>
      </div>

      {provider.models.length > 0 ? (
        <>
          <div className={styles.toolbar}>
            <SegmentedGroup ariaLabel={t("筛选模型")}>
              <button
                type="button"
                aria-pressed={filter === "all"}
                onClick={() => setFilter("all")}
              >
                {t("全部 ({count})", { count: provider.models.length })}
              </button>
              <button
                type="button"
                aria-pressed={filter === "selected"}
                onClick={() => setFilter("selected")}
              >
                {t("仅所选 ({count})", { count: enabledModels.length })}
              </button>
              {provider.models.some((m) => m.supportsImageGeneration || m.imageGeneration) && (
                <button type="button" aria-pressed={filter === "image"} onClick={() => setFilter("image")}>
                  {t("生图模型")}
                </button>
              )}
              {freeModels.length > 0 && (
                <button
                  type="button"
                  aria-pressed={filter === "free"}
                  onClick={() => setFilter("free")}
                >
                  {t("免费 ({count})", { count: freeModels.length })}
                </button>
              )}
            </SegmentedGroup>

            <div className={styles.search}>
              <TextInput
                aria-label={t("筛选模型名称")}
                placeholder={t("搜索模型…")}
                value={query}
                onChange={(event) => setQuery(event.target.value)}
              />
            </div>

            {provider.hasModels && (
              <>
                <Button size="small" disabled={busy} onClick={() => onSetAllEnabled(true)}>
                  {t("全选")}
                </Button>
                <Button size="small" disabled={busy} onClick={() => onSetAllEnabled(false)}>
                  {t("全不选")}
                </Button>
              </>
            )}
          </div>

          {groups.length > 0 ? (
            <div className={styles.groups}>
              {groups.map((group) => (
                <div key={group.family} className={styles.group}>
                  <div className={styles.groupLabel}>{group.family}</div>
                  <div className={styles.chips}>
                    {group.items.map((model) => {
                      const free = isFreeModel(model);
                      return (
                        <button
                          key={model.id}
                          type="button"
                          aria-pressed={model.enabled}
                          disabled={busy || !provider.hasModels}
                          className={`${styles.chip} ${model.enabled ? styles.chipSelected : ""}`}
                          title={model.description || model.modelId}
                          onClick={() => onToggleModel(model, !model.enabled)}
                        >
                          {model.enabled && <Icon icon={checkIcon} size="0.95em" />}
                          <span>{model.displayName}</span>
                          {model.imageGeneration && <span className={styles.chipBadge}>{t("图片生成")}</span>}
                          {free && (
                            <span className={`${styles.chipBadge} ${styles.chipFree}`}>
                              {t("免费")}
                            </span>
                          )}
                        </button>
                      );
                    })}
                  </div>
                </div>
              ))}
            </div>
          ) : (
            <div className={styles.empty}>{t("没有匹配的模型")}</div>
          )}

          {visibleModels.length > COLLAPSE_THRESHOLD && !query.trim() && (
            <div className={styles.expandRow}>
              <Button size="small" onClick={() => setExpanded((prev) => !prev)}>
                <Icon icon={expanded ? chevronUpIcon : chevronDownIcon} size="1em" />
                {expanded
                  ? t("收起模型列表")
                  : t("显示其余 {count} 个模型", { count: visibleModels.length - COLLAPSE_THRESHOLD })}
              </Button>
            </div>
          )}

          {chatModels.length > 0 && testResults.size > 0 && (
            <div className={styles.testList}>
              {chatModels
                .filter((model) => testingIds.has(model.id) || testResults.has(model.id))
                .map((model) => {
                  const testing = testingIds.has(model.id);
                  const state = testResults.get(model.id);
                  return (
                    <div key={model.id} className={styles.testRow}>
                      <div className={styles.testName}>
                        <span>{model.displayName}</span>
                        <small>{model.modelId}</small>
                      </div>
                      <ModelTestResult compact state={state} testing={testing} />
                      <Button
                        size="small"
                        disabled={busy && !testing}
                        onClick={() => onTestModel(model)}
                      >
                        {testing ? t("取消测试") : t("重试")}
                      </Button>
                    </div>
                  );
                })}
            </div>
          )}
        </>
      ) : (
        <div className={styles.empty}>
          {t("尚未同步模型，请先添加账号或点击「同步模型」。")}
        </div>
      )}
    </Card>
  );
}

function isFreeModel(model: PluginModelDescriptor): boolean {
  const hay = `${model.displayName} ${model.modelId} ${model.description ?? ""}`.toLowerCase();
  return /\bfree\b|免费/.test(hay);
}
