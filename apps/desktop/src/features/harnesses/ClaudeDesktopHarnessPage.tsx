import {useDraftGuard} from "../../routes/useDestination";
import { useRouteOptions } from "../../api/routingGroups";
import { useHarnessConfirmation } from "./useHarnessConfirmation";
import { useEffect, useMemo, useState } from "react";
import type { HarnessConnectivityResult } from "../../api/generated";
import {
  useClaudeDesktopHarness,
  useSetClaudeDesktopEnabled,
  useTestClaudeDesktopHarness,
  useUpdateClaudeDesktopHarnessConfig,
} from "../../api/harness";
import { useModels } from "../../api/models";
import { usePlugins } from "../../api/plugins";
import { useI18n } from "../../i18n/store";
import { buildModelSelectOptions } from "../../shared/utils/modelOptions";
import { Button } from "../../ui/Button";
import { ModelSelect } from "../../ui/ModelSelect";
import { TitledCard } from "../../ui/TitledCard";
import { useMessage } from "../../ui/message";
import { ClaudeDesktopLocalizationCard } from "./ClaudeDesktopLocalizationCard";
import { HarnessActions } from "./HarnessActions";
import { HarnessStatusCard } from "./HarnessStatusCard";
import styles from "./HarnessPage.module.scss";

const CRBYOK_PROFILE_ID = "00000000-0000-4000-8000-000000157221";

function errorText(cause: unknown) {
  return cause instanceof Error ? cause.message : String(cause);
}

import {PageContent} from "../../shell/layout/PageContent";
import {usePageData} from "../../shell/ConnectionProvider";
export default function ClaudeDesktopPage(){usePageData("harness-claude-desktop",true);return <PageContent title="Claude Desktop" sections={[{key:"desktop",estimatedHeight:660,content:<ClaudeDesktopHarnessTab/>}]}/>}
function ClaudeDesktopHarnessTab() {
  const query = useClaudeDesktopHarness();
  const update = useUpdateClaudeDesktopHarnessConfig();
  const toggle = useSetClaudeDesktopEnabled();
  const testHarness = useTestClaudeDesktopHarness();
  const { data: catalog } = useModels();
  const routes = useRouteOptions("claude_desktop");
  const { data: plugins = [] } = usePlugins();
  const { locale } = useI18n();
  const message = useMessage();

  const status = query.data ?? null;
  const models = catalog?.items ?? [];

  const [defaultId, setDefaultId] = useState("");
  const [sonnetId, setSonnetId] = useState("");
  const [opusId, setOpusId] = useState("");
  const [haikuId, setHaikuId] = useState("");
  const [validation, setValidation] = useState<{ key: string; result: HarnessConnectivityResult } | null>(null);
  const configKey = JSON.stringify([defaultId, sonnetId, opusId, haikuId, status?.base_url, status?.enabled]);
  const testResult = validation?.key === configKey ? validation.result : null;

  useEffect(() => {
    if (!status) return;
    setDefaultId(status.config.default_model_id ?? "");
    setSonnetId(status.config.sonnet_model_id ?? "");
    setOpusId(status.config.opus_model_id ?? "");
    setHaikuId(status.config.haiku_model_id ?? "");
  }, [status?.config]);

  const buildSlotOptions = (emptyLabel: string, fallback?: string) => buildModelSelectOptions({
    models,
    plugins,
    locale,
    client: "claude_desktop",
    leading: [{ value: "", label: emptyLabel, group: "Claude Desktop" }, ...routes],
    includeModelIdInLabel: true,
    fallbackValue: fallback || undefined,
    fallbackGroup: "Claude Desktop",
  });

  const defaultOptions = useMemo(
    () => buildSlotOptions(t("自动（首个可用模型）"), defaultId),
    [defaultId, locale, models, plugins, routes],
  );
  const sonnetOptions = useMemo(
    () => buildSlotOptions(t("跟随默认模型"), sonnetId),
    [locale, models, plugins, routes, sonnetId],
  );
  const opusOptions = useMemo(
    () => buildSlotOptions(t("跟随默认模型"), opusId),
    [locale, models, opusId, plugins, routes],
  );
  const haikuOptions = useMemo(
    () => buildSlotOptions(t("跟随默认模型"), haikuId),
    [haikuId, locale, models, plugins, routes],
  );

  const dirty = Boolean(
    status
    && (
      defaultId !== (status.config.default_model_id ?? "")
      || sonnetId !== (status.config.sonnet_model_id ?? "")
      || opusId !== (status.config.opus_model_id ?? "")
      || haikuId !== (status.config.haiku_model_id ?? "")
    ),
  );
  useDraftGuard(dirty,"page");
  const busy = update.isPending || toggle.isPending;
  const takenOver = Boolean(status?.enabled && status.config_state === "applied");

  const currentPayload = () => ({
    default_model_id: defaultId || null,
    sonnet_model_id: sonnetId || null,
    opus_model_id: opusId || null,
    haiku_model_id: haikuId || null,
  });

  const saveConfig = async () => {
    try {
      const next = await update.mutateAsync(currentPayload());
      message(
        next.restart_required
          ? t("Claude Desktop 配置已保存。请完全退出并重启 Claude Desktop 生效。")
          : t("Claude Desktop 配置已保存"),
      );
    } catch (cause) {
      message(errorText(cause), { duration: 5000 });
    }
  };

  const toggleTakeover = async (enabled: boolean) => {
    try {
      if (enabled && dirty) {
        await update.mutateAsync(currentPayload());
      }
      const next = await toggle.mutateAsync(enabled);
      message(
        enabled
          ? next.restart_required
            ? t("Claude Desktop 接管配置已写入。请完全退出并重启 Claude Desktop。")
            : t("Claude Desktop 接管配置已写入，下次启动 Claude Desktop 时自动生效。")
          : next.restart_required
            ? t("Claude Desktop 接管已关闭并恢复原配置。请完全退出并重启 Claude Desktop。")
            : t("Claude Desktop 接管已关闭并恢复原配置。"),
      );
    } catch (cause) {
      message(errorText(cause), { duration: 5000 });
    }
  };

  const runTest = async () => {
    setValidation(null);
    try {
      if (dirty) {
        await update.mutateAsync(currentPayload());
      }
      const result = await testHarness.mutateAsync();
      setValidation({ key: configKey, result });
      message(
        result.passed
          ? result.model_id
            ? t("Claude Desktop 测试成功（{model} · {duration} ms）", { model: result.model_id, duration: result.duration_ms })
            : t("Claude Desktop 连通性测试成功（{duration} ms）", { duration: result.duration_ms })
          : t("连通性测试失败：{error}", { error: result.message }),
        { duration: result.passed ? 3000 : 5000 },
      );
    } catch (cause) {
      message(errorText(cause), { duration: 5000 });
    }
  };

  const otherProfileActive = Boolean(
    status?.active_profile_id
    && status.active_profile_id !== CRBYOK_PROFILE_ID,
  );
  const otherProfileLabel = status?.active_profile_name?.trim() || status?.active_profile_id || "";

  const { guard, dialog } = useHarnessConfirmation(otherProfileActive ? "conflict" : status?.config_state, otherProfileActive ? otherProfileLabel : status?.conflict_detail);
  const takeoverStatusText = status?.enabled
    ? status.config_state === "applied"
      ? t("已接管")
      : ["port_mismatch", "catalog_missing", "sync_failed"].includes(status.config_state)
        ? t("需同步")
        : t("配置冲突")
    : t("未接管");
  const takeoverLabel = status?.enabled ? t("关闭接管 Claude Desktop") : t("开启接管 Claude Desktop");

  return (
    <>
      <HarnessActions
        taken={takenOver}
        enabled={Boolean(status?.enabled)}
        disabled={!status || busy || testHarness.isPending || (!status.installed && !status.enabled)}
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
          configPath={status?.profile_path ?? "Claude-3p/configLibrary"}
          baseUrl={status?.base_url ?? "http://127.0.0.1/harness/claude-desktop"}
          baseUrlHint={t("Claude Desktop 3P profile 网关 · 修改配置或开关接管后需完全退出并重启 Claude Desktop")}
          configState={status?.config_state ?? "not_taken_over"}
          conflictDetail={status?.conflict_detail}
          runtimes={status?.runtimes ?? []}
        />
        {otherProfileActive && !status?.enabled && (
          <div className={styles.verification} role="status">
            <span>{t("检测到当前由其他 3P profile（{profile}）接管，开启接管后将切换为 CR BYOK 并需重启 Claude Desktop。", { profile: otherProfileLabel })}</span>
          </div>
        )}
        {status?.restart_required && (
          <div className={styles.verification} role="status">
            <span>
              {status.enabled
                ? t("配置已写入，完全退出并重启 Claude Desktop 后生效。")
                : t("已恢复原配置，完全退出并重启 Claude Desktop 后生效。")}
            </span>
          </div>
        )}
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
              disabled={(!dirty && (!status?.enabled || takenOver)) || update.isPending}
              onClick={() => guard(Boolean(status?.enabled), saveConfig)}
            >
              {update.isPending ? t("保存中…") : t("保存")}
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
                  value={defaultId}
                  options={defaultOptions}
                  onChange={setDefaultId}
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
                  value={sonnetId}
                  options={sonnetOptions}
                  onChange={setSonnetId}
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
                  value={opusId}
                  options={opusOptions}
                  onChange={setOpusId}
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
                  value={haikuId}
                  options={haikuOptions}
                  onChange={setHaikuId}
                />
              </div>
            </div>
          </div>
        </TitledCard>

        <div data-focus="localization"><ClaudeDesktopLocalizationCard onRestarted={() => void query.refetch?.()} /></div>
      </div>
    </>
  );
}
