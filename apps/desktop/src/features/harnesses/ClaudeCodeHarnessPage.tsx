import {useDraftGuard} from "../../routes/useDestination";
import { useRouteOptions } from "../../api/routingGroups";
import { useHarnessConfirmation } from "./useHarnessConfirmation";
import { useEffect, useMemo, useState } from "react";

import { copyTextToClipboard } from "../../api/client";
import type { HarnessConnectivityResult } from "../../api/generated";
import {
  useClaudeCodeHarness,

  useSetClaudeCodeEnabled,
  useTestClaudeCodeHarness,
  useUpdateClaudeCodeHarnessConfig,
} from "../../api/harness";
import { useModels } from "../../api/models";
import { usePlugins } from "../../api/plugins";
import { useI18n } from "../../i18n/store";
import { buildModelSelectOptions } from "../../shared/utils/modelOptions";
import { usePageData } from "../../shell/ConnectionProvider";
import { PageContent } from "../../shell/layout/PageContent";
import { RoutePlaceholder } from "../../shell/RoutePlaceholder";
import { Button } from "../../ui/Button";
import { Icon } from "../../ui/Icon";
import { chevronDownIcon, informationOutlineIcon } from "../../ui/icons";
import { ModelSelect } from "../../ui/ModelSelect";
import { Switch } from "../../ui/Switch";

import { TitledCard } from "../../ui/TitledCard";
import { useMessage } from "../../ui/message";

import { HarnessActions } from "./HarnessActions";
import { HarnessStatusCard } from "./HarnessStatusCard";
import styles from "./HarnessPage.module.scss";

function errorText(cause: unknown) {
  return cause instanceof Error ? cause.message : String(cause);
}

export function ClaudeCodeHarnessPage() {

  const harnessQuery = useClaudeCodeHarness();

  usePageData("harness-claude-code", !!harnessQuery.data);
  const updateConfig = useUpdateClaudeCodeHarnessConfig();
  const setEnabled = useSetClaudeCodeEnabled();
  const testHarness = useTestClaudeCodeHarness();
  const { data: modelCatalog } = useModels();
  const routes = useRouteOptions("claude_code");
  const { data: plugins = [] } = usePlugins();
  const { locale } = useI18n();
  const message = useMessage();

  const status = harnessQuery.data ?? null;

  const models = modelCatalog?.items ?? [];

  const [defaultModelId, setDefaultModelId] = useState("");
  const [opusModelId, setOpusModelId] = useState("");
  const [sonnetModelId, setSonnetModelId] = useState("");
  const [haikuModelId, setHaikuModelId] = useState("");
  const [skipOnboarding, setSkipOnboarding] = useState(true);
  const [validation, setValidation] = useState<{ key: string; result: HarnessConnectivityResult } | null>(null);
  const configKey = JSON.stringify([defaultModelId, opusModelId, sonnetModelId, haikuModelId, skipOnboarding, status?.base_url, status?.enabled]);
  const testResult = validation?.key === configKey ? validation.result : null;

  useEffect(() => {
    if (!status) return;
    setDefaultModelId(status.config.default_model_id ?? "");
    setOpusModelId(status.config.opus_model_id ?? "");
    setSonnetModelId(status.config.sonnet_model_id ?? "");
    setHaikuModelId(status.config.haiku_model_id ?? "");
    setSkipOnboarding(status.config.skip_onboarding ?? true);
  }, [status?.config]);

  const buildSlotOptions = (emptyLabel: string, fallback?: string) => buildModelSelectOptions({
    models,
    plugins,
    locale,
    client: "claude_code",
    leading: [{ value: "", label: emptyLabel, group: "Claude Code" }, ...routes],
    includeModelIdInLabel: true,
    fallbackValue: fallback || undefined,
    fallbackGroup: "Claude Code",
  });

  const defaultOptions = useMemo(
    () => buildSlotOptions(t("自动（首个可用模型）"), defaultModelId),
    [defaultModelId, locale, models, plugins, routes],
  );
  const opusOptions = useMemo(
    () => buildSlotOptions(t("跟随默认模型"), opusModelId),
    [locale, models, opusModelId, plugins, routes],
  );
  const sonnetOptions = useMemo(
    () => buildSlotOptions(t("跟随默认模型"), sonnetModelId),
    [locale, models, plugins, routes, sonnetModelId],
  );
  const haikuOptions = useMemo(
    () => buildSlotOptions(t("跟随默认模型"), haikuModelId),
    [haikuModelId, locale, models, plugins, routes],
  );

  const dirty = Boolean(
    status
    && (
      (status.config.default_model_id ?? "") !== defaultModelId
      || (status.config.opus_model_id ?? "") !== opusModelId
      || (status.config.sonnet_model_id ?? "") !== sonnetModelId
      || (status.config.haiku_model_id ?? "") !== haikuModelId
      || (status.config.skip_onboarding ?? true) !== skipOnboarding
    ),
  );
  useDraftGuard(dirty,"page");

  const { guard, dialog } = useHarnessConfirmation(status?.config_state, status?.conflict_detail);
  const takenOver = Boolean(status?.enabled && status.config_state === "applied");

  const busy = setEnabled.isPending || updateConfig.isPending;

  const currentPayload = () => ({
    default_model_id: defaultModelId || null,
    opus_model_id: opusModelId || null,
    sonnet_model_id: sonnetModelId || null,
    haiku_model_id: haikuModelId || null,
    skip_onboarding: skipOnboarding,
  });

  const saveConfig = async () => {
    try {
      await updateConfig.mutateAsync(currentPayload());
      message(status?.enabled ? t("Claude Code 配置已保存并同步") : t("Claude Code 配置已保存"));
    } catch (cause) {
      message(errorText(cause), { duration: 5000 });
    }
  };

  const toggleTakeover = async (enabled: boolean) => {
    try {
      if (enabled && dirty) {
        await updateConfig.mutateAsync(currentPayload());
      }
      await setEnabled.mutateAsync(enabled);
      message(
        enabled
          ? t("已开启 Claude Code 接管；请新开终端或重载 IDE 窗口生效")
          : t("已关闭 Claude Code 接管并还原 settings.json"),
      );
    } catch (cause) {
      message(errorText(cause), { duration: 5000 });
    }
  };

  const runTest = async () => {
    setValidation(null);
    try {
      if (dirty) {
        await updateConfig.mutateAsync(currentPayload());
      }
      const result = await testHarness.mutateAsync();
      setValidation({ key: configKey, result });
      message(
        result.passed
          ? result.model_id
            ? t("Claude Code 测试成功（{model} · {duration} ms）", { model: result.model_id, duration: result.duration_ms })
            : t("Claude Code 连通性测试成功（{duration} ms）", { duration: result.duration_ms })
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
      : ["port_mismatch", "catalog_missing", "sync_failed"].includes(status.config_state)
        ? t("需同步")
        : t("配置冲突")
    : t("未接管");

  const takeoverLabel = status?.enabled ? t("关闭接管 Claude Code") : t("开启接管 Claude Code");
  const codeRuntimes = useMemo(
    () => (status?.runtimes ?? []).filter((runtime) => runtime.kind !== "desktop"),
    [status?.runtimes],
  );

  if (!harnessQuery.data) {
    return <RoutePlaceholder retry={harnessQuery.isError ? () => void harnessQuery.refetch() : undefined} />;
  }

  const codeContent = (
    <>
      <HarnessActions
        taken={takenOver}
        enabled={Boolean(status?.enabled)}
        disabled={!status || busy || testHarness.isPending}
        status={takeoverStatusText}
        label={takeoverLabel}
        onChange={(enabled) => guard(enabled, () => toggleTakeover(enabled))}
        testing={!status || testHarness.isPending || busy}
        onTest={() => guard(Boolean(status?.enabled && dirty), runTest)}
        testLabel={testHarness.isPending ? t("测试中…") : dirty ? t("保存并测试") : t("测试连通性")}
      />
      <div className={styles.page}>
        {dialog}
        <HarnessStatusCard
          configPath={status?.config_path ?? "~/.claude/settings.json"}
          baseUrl={status?.base_url ?? "http://127.0.0.1/harness/claude-code"}
          baseUrlHint={t("ANTHROPIC_BASE_URL（不含 /v1）· 自动支持 Messages 与 count_tokens")}
          configState={status?.config_state ?? "not_taken_over"}
          conflictDetail={status?.conflict_detail}
          runtimes={codeRuntimes}
        />
        {!testResult && (
          <div className={styles.verification} role="status">
            {testHarness.isPending ? t("测试中…") : t("连通性未验证")}
            <span>{t("测试将调用所选模型，可能产生费用。")}</span>
          </div>
        )}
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
          title={t("模型映射")}
          action={(
            <Button
              size="small"
              variant="primary"
              disabled={(!dirty && (!status?.enabled || takenOver)) || updateConfig.isPending}
              onClick={() => guard(Boolean(status?.enabled), saveConfig)}
            >
              {updateConfig.isPending ? t("保存中…") : t("保存")}
            </Button>
          )}
        >
          <div className={styles.cardBody}>
            <div className={styles.row}>
              <div className={styles.rowLabel}>
                <strong>{t("默认模型")}</strong>
              </div>
              <div className={styles.rowControl}>
                <ModelSelect
                  mode="single"
                  label={t("选择默认模型")}
                  value={defaultModelId}
                  options={defaultOptions}
                  onChange={setDefaultModelId}
                />
              </div>
            </div>

            <div className={styles.row}>
              <div className={styles.rowLabel}>
                <strong>Opus</strong>
              </div>
              <div className={styles.rowControl}>
                <ModelSelect
                  mode="single"
                  label={t("选择 Opus 槽位模型")}
                  value={opusModelId}
                  options={opusOptions}
                  onChange={setOpusModelId}
                />
              </div>
            </div>

            <div className={styles.row}>
              <div className={styles.rowLabel}>
                <strong>Sonnet</strong>
              </div>
              <div className={styles.rowControl}>
                <ModelSelect
                  mode="single"
                  label={t("选择 Sonnet 槽位模型")}
                  value={sonnetModelId}
                  options={sonnetOptions}
                  onChange={setSonnetModelId}
                />
              </div>
            </div>

            <div className={styles.row}>
              <div className={styles.rowLabel}>
                <strong>{t("Haiku / 快速模型")}</strong>
              </div>
              <div className={styles.rowControl}>
                <ModelSelect
                  mode="single"
                  label={t("选择 Haiku / 快速模型")}
                  value={haikuModelId}
                  options={haikuOptions}
                  onChange={setHaikuModelId}
                />
              </div>
            </div>

            <ClaudeModelDetails />
            <div className={styles.row}>
              <div className={styles.rowLabel}>
                <strong>{t("跳过官方登录引导")}</strong>
                <small>{status?.onboarding_path ?? "~/.claude.json"}</small>
              </div>
              <Switch
                checked={skipOnboarding}
                label={t("跳过官方登录引导")}
                onChange={setSkipOnboarding}
              />
            </div>
          </div>
        </TitledCard>
      </div>
    </>
  );

  return <PageContent title="Claude Code" sections={[{key:"code",estimatedHeight:560,content:codeContent}]} />;
}

function ClaudeModelDetails() {
  const message = useMessage();
  const copyVariable = async (variable: string) => {
    try {
      await copyTextToClipboard(variable);
      message(t("已复制"));
    } catch (cause) {
      message(errorText(cause));
    }
  };

  return (
    <details className={styles.modelDetails}>
      <summary>
        <Icon icon={informationOutlineIcon} size="1.15em" />
        {t("技术详情")}
        <Icon icon={chevronDownIcon} className={styles.detailsChevron} size="1.25em" />
      </summary>
      <dl>
        <div>
          <dt>{t("默认模型")}</dt>
          <dd><code className={styles.codePath}>settings.json · model &amp; modelPicker</code></dd>
        </div>
        {["Opus", "Sonnet", "Haiku"].map((name) => {
          const variable = `ANTHROPIC_DEFAULT_${name.toUpperCase()}_MODEL`;
          return (
            <div key={name}>
              <dt>{name}</dt>
              <dd>
                <code className={styles.codePath}>{variable}</code>
                <button
                  type="button"
                  className={styles.textButton}
                  aria-label={`${t("复制")} ${variable}`}
                  onClick={() => void copyVariable(variable)}
                >
                  {t("复制")}
                </button>
              </dd>
            </div>
          );
        })}
      </dl>
    </details>
  );
}
