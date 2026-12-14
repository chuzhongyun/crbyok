import { useEffect, useMemo, useState } from "react";
import { useNavigate } from "react-router-dom";
import type { HarnessConnectivityResult } from "../../api/generated";
import {
  useCodexHarness,
  useSetCodexEnabled,
  useTestCodexHarness,
  useUpdateCodexHarnessConfig,
} from "../../api/harness";
import { useModels } from "../../api/models";
import { usePlugins } from "../../api/plugins";
import { useI18n } from "../../i18n/store";
import { buildModelSelectOptions } from "../../shared/utils/modelOptions";
import { PageActions } from "../../shell/PageActions";
import { PageContent } from "../../shell/layout/PageContent";
import { Button } from "../../ui/Button";
import { ModelSelect } from "../../ui/ModelSelect";
import { Select } from "../../ui/Select";
import { Switch } from "../../ui/Switch";
import { TitledCard } from "../../ui/TitledCard";
import { TooltipTrigger } from "../../ui/TooltipTrigger";
import { useMessage } from "../../ui/message";
import { HarnessStatusCard } from "./HarnessStatusCard";
import styles from "./HarnessPage.module.scss";

function errorText(cause: unknown) {
  return cause instanceof Error ? cause.message : String(cause);
}

export function CodexHarnessPage() {
  const harnessQuery = useCodexHarness();
  const updateConfig = useUpdateCodexHarnessConfig();
  const setEnabled = useSetCodexEnabled();
  const testHarness = useTestCodexHarness();
  const { data: modelCatalog } = useModels();
  const { data: plugins = [] } = usePlugins();
  const { locale } = useI18n();
  const navigate = useNavigate();
  const message = useMessage();

  const status = harnessQuery.data ?? null;
  const models = modelCatalog?.items ?? [];

  const [defaultModelId, setDefaultModelId] = useState("");
  const [reasoningEffort, setReasoningEffort] = useState("");
  const [testResult, setTestResult] = useState<HarnessConnectivityResult | null>(null);

  useEffect(() => {
    if (!status) return;
    setDefaultModelId(status.config.default_model_id ?? "");
    setReasoningEffort(status.config.reasoning_effort ?? "");
  }, [status]);

  const modelOptions = useMemo(
    () => buildModelSelectOptions({
      models,
      plugins,
      locale,
      client: "codex",
      leading: [{ value: "", label: t("自动（首个可用模型）"), group: "Codex" }],
      includeModelIdInLabel: true,
      fallbackValue: defaultModelId || undefined,
      fallbackGroup: "Codex",
    }),
    [defaultModelId, locale, models, plugins],
  );

  const reasoningOptions = useMemo(
    () => [
      { value: "", label: t("跟随默认") },
      { value: "low", label: "low" },
      { value: "medium", label: "medium" },
      { value: "high", label: "high" },
      { value: "xhigh", label: "xhigh" },
      { value: "max", label: "max" },
    ],
    [],
  );

  const dirty = Boolean(
    status
    && (
      (status.config.default_model_id ?? "") !== defaultModelId
      || (status.config.reasoning_effort ?? "") !== reasoningEffort
    ),
  );

  const takenOver = Boolean(status?.enabled && status.config_state === "applied");
  const busy = setEnabled.isPending || updateConfig.isPending;

  const saveConfig = async () => {
    try {
      await updateConfig.mutateAsync({
        default_model_id: defaultModelId || null,
        reasoning_effort: reasoningEffort || null,
      });
      message(status?.enabled ? t("Codex 配置已保存并同步") : t("Codex 配置已保存"));
    } catch (cause) {
      message(errorText(cause), { duration: 5000 });
    }
  };

  const toggleTakeover = async (enabled: boolean) => {
    try {
      if (enabled && dirty) {
        await updateConfig.mutateAsync({
          default_model_id: defaultModelId || null,
          reasoning_effort: reasoningEffort || null,
        });
      }
      await setEnabled.mutateAsync(enabled);
      message(
        enabled
          ? t("已开启 Codex 接管；请新开终端或重启 Codex App 生效")
          : t("已关闭 Codex 接管并还原 config.toml"),
      );
    } catch (cause) {
      message(errorText(cause), { duration: 5000 });
    }
  };

  const runTest = async () => {
    try {
      if (dirty) {
        await updateConfig.mutateAsync({
          default_model_id: defaultModelId || null,
          reasoning_effort: reasoningEffort || null,
        });
      }
      const result = await testHarness.mutateAsync();
      setTestResult(result);
      message(
        result.passed
          ? result.model_id
            ? t("Codex 测试成功（{model} · {duration} ms）", { model: result.model_id, duration: result.duration_ms })
            : t("Codex 连通性测试成功（{duration} ms）", { duration: result.duration_ms })
          : t("连通性测试失败：{error}", { error: result.message }),
        { duration: result.passed ? 3000 : 5000 },
      );
    } catch (cause) {
      message(errorText(cause), { duration: 5000 });
    }
  };

  const takeoverStatusText = status?.enabled
    ? status.config_state === "applied"
      ? t("已接管")
      : status.config_state === "port_mismatch"
        ? t("需同步")
        : t("配置冲突")
    : t("未接管");

  const takeoverLabel = status?.enabled ? t("关闭接管 Codex") : t("开启接管 Codex");

  const content = (
    <div className={styles.page}>
      {testResult && (
        <div className={styles.testStrip} data-passed={String(testResult.passed)}>
          <span>
            {testResult.passed
              ? t("测试通过：{message}", { message: testResult.message })
              : t("测试失败：{message}", { message: testResult.message })}
          </span>
          <span>
            {testResult.model_id ? `${testResult.model_id} · ` : ""}
            {testResult.duration_ms} ms
          </span>
        </div>
      )}

      <TitledCard
        title={t("模型配置")}
        action={(
          <Button
            size="small"
            variant="primary"
            disabled={!dirty || updateConfig.isPending}
            onClick={() => void saveConfig()}
          >
            {updateConfig.isPending ? t("保存中…") : t("保存")}
          </Button>
        )}
      >
        <div className={styles.cardBody}>
          <div className={styles.row}>
            <div className={styles.rowLabel}>
              <strong>{t("默认模型")}</strong>
              <small>{t("写入 config.toml 的 model 字段")}</small>
            </div>
            <div className={styles.rowControl}>
              <ModelSelect
                mode="single"
                label={t("选择默认模型")}
                value={defaultModelId}
                options={modelOptions}
                onChange={setDefaultModelId}
              />
            </div>
          </div>

          <div className={styles.row}>
            <div className={styles.rowLabel}>
              <strong>{t("推理强度")}</strong>
              <small>model_reasoning_effort</small>
            </div>
            <div className={styles.rowControl}>
              <Select
                ariaLabel={t("推理强度")}
                value={reasoningEffort}
                options={reasoningOptions}
                onChange={setReasoningEffort}
              />
            </div>
          </div>
        </div>
      </TitledCard>

      <HarnessStatusCard
        configPath={status?.config_path ?? "~/.codex/config.toml"}
        baseUrl={status?.base_url ?? "http://127.0.0.1/harness/codex/v1"}
        baseUrlHint={t("Responses 协议 · 独立鉴权，无需开启外部 API")}
        configState={status?.config_state ?? "not_taken_over"}
        conflictDetail={status?.conflict_detail}
        runtimes={status?.runtimes ?? []}
      />
    </div>
  );

  return (
    <>
      <PageActions position="left">
        <div className={styles.takeoverActions}>
          <span className={styles.takeoverStatus} data-taken={takenOver || undefined}>
            {takeoverStatusText}
          </span>
          <TooltipTrigger label={takeoverLabel}>
            <Switch
              checked={Boolean(status?.enabled)}
              disabled={!status || busy}
              label={takeoverLabel}
              onChange={(enabled) => void toggleTakeover(enabled)}
            />
          </TooltipTrigger>
        </div>
      </PageActions>
      <PageActions>
        <Button size="small" onClick={() => navigate("/providers")}>
          {t("供应商与模型")}
        </Button>
        <Button size="small" disabled={testHarness.isPending} onClick={() => void runTest()}>
          {testHarness.isPending ? t("测试中…") : t("测试连通性")}
        </Button>
      </PageActions>
      <PageContent
        title="Codex"
        sections={[{ key: "codex-harness", estimatedHeight: 420, content }]}
      />
    </>
  );
}
