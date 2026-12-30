import {useDraftGuard} from "../../routes/useDestination";
import { PendingContent } from "../../shell/RoutePlaceholder";
import { useEffect, useState } from "react";
import type { DefaultHeaderPreset, DefaultHeadersProviderScope } from "../../api/generated";
import {
  useDefaultHeadersPresets,
  useDefaultHeadersSettings,
  useSetDefaultHeadersSettings,
} from "../../api/settings";
import { Button } from "../../ui/Button";
import { JsonEditor } from "../../ui/JsonEditor";
import { SegmentedGroup } from "../../ui/SegmentedGroup";
import { SettingRow } from "../../ui/SettingRow";
import { Switch } from "../../ui/Switch";
import { TitledCard } from "../../ui/TitledCard";
import { useMessage } from "../../ui/message";
import styles from "./DefaultHeadersSettingsCard.module.scss";

function presetLabel(id: string): string {
  if (id === "claude_code") return "Claude Code (claude-cli)";
  if (id === "codex") return "Codex";
  return id;
}

function providerScopeOptions(): Array<{ value: DefaultHeadersProviderScope; label: string }> {
  return [
    { value: "custom_only", label: t("仅自定义供应商") },
    { value: "plugin_only", label: t("仅插件供应商") },
    { value: "all", label: t("全部供应商") },
    { value: "none", label: t("全部不生效") },
  ];
}

function providerScopeDescription(scope: DefaultHeadersProviderScope): string {
  if (scope === "custom_only") {
    return t("全局默认请求头只应用于自定义 HTTP 供应商。");
  }
  if (scope === "plugin_only") {
    return t("全局默认请求头只应用于插件供应商。");
  }
  if (scope === "all") {
    return t("全局默认请求头同时应用于自定义 HTTP 供应商和插件供应商。");
  }
  return t("全局默认请求头不会应用于任何供应商。");
}

export function DefaultHeadersSettingsCard() {
  const query = useDefaultHeadersSettings();
  const update = useSetDefaultHeadersSettings();
  const message = useMessage();

  const saved = query.data ?? { enabled: false, headers: {}, provider_scope: "custom_only" as DefaultHeadersProviderScope };
  const savedScope: DefaultHeadersProviderScope = saved.provider_scope ?? "custom_only";
  const [enabled, setEnabled] = useState(saved.enabled);
  const [scopeDraft, setScopeDraft] = useState<DefaultHeadersProviderScope | null>(null);
  // Derived: an untouched selector always shows what is saved, even if the
  // settings finish loading after the user already started interacting.
  const providerScope = scopeDraft ?? savedScope;
  const [text, setText] = useState(() => formatHeaders(saved.headers));
  const [dirty, setDirty] = useState(false);

  const presetsQuery = useDefaultHeadersPresets(enabled);
  const presets = presetsQuery.data?.presets ?? [];

  useEffect(() => {
    if (!query.data || dirty) return;
    setEnabled(query.data.enabled);
    setText(formatHeaders(query.data.headers));
  }, [dirty, query.data]);

  const parseHeaders = (raw: string): Record<string, string> => {
    let parsed: unknown;
    try {
      parsed = JSON.parse(raw.trim() || "{}");
    } catch {
      throw new Error(t("默认请求头必须是有效 JSON"));
    }
    if (!parsed || Array.isArray(parsed) || typeof parsed !== "object") {
      throw new Error(t("默认请求头必须是 JSON 对象"));
    }
    const entries: Record<string, string> = {};
    for (const [key, value] of Object.entries(parsed)) {
      if (typeof value !== "string") {
        throw new Error(t("默认请求头的值必须都是字符串"));
      }
      const trimmedKey = key.trim();
      if (!trimmedKey) {
        throw new Error(t("默认请求头的名称不能为空"));
      }
      entries[trimmedKey] = value;
    }
    return entries;
  };

  const handleToggle = async (nextEnabled: boolean) => {
    setEnabled(nextEnabled);
    if (!nextEnabled) {
      try {
        const result = await update.mutateAsync({
          enabled: false,
          headers: saved.headers,
          provider_scope: savedScope,
        });
        setText(formatHeaders(result.headers));
        setScopeDraft(null);
        setDirty(false);
        message(t("已关闭默认请求头"));
      } catch (cause) {
        setEnabled(saved.enabled);
        message(cause instanceof Error ? cause.message : String(cause), { duration: 5000 });
      }
      return;
    }
    setDirty(true);
  };

  const applyPreset = (preset: DefaultHeaderPreset) => {
    setText(formatHeaders(preset.headers));
    setDirty(true);
    message(t("已填充 {preset} 预设，可继续编辑后保存", { preset: presetLabel(preset.id) }));
  };

  const handleCancel = () => {
    setEnabled(saved.enabled);
    setScopeDraft(null);
    setText(formatHeaders(saved.headers));
    setDirty(false);
  };

  const handleSave = async () => {
    try {
      const headers = parseHeaders(text);
      const result = await update.mutateAsync({ enabled, headers, provider_scope: providerScope });
      setEnabled(result.enabled);
      setScopeDraft(null);
      setText(formatHeaders(result.headers));
      setDirty(false);
      message(t("默认请求头已保存"));
    } catch (cause) {
      message(cause instanceof Error ? cause.message : String(cause), { duration: 5000 });
    }
  };

  const normalizedText = text.trim();

  useDraftGuard(dirty);
  if (!query.data) return <PendingContent retry={query.isError ? () => void query.refetch() : undefined} />;

  return (
    <TitledCard title={t("默认请求头")}>
      <div className={styles.body}>
        <SettingRow
          title={<strong>{t("覆盖默认请求头")}</strong>}
          description={t("开启后按下方生效策略应用于供应商，支持 {token} 等运行时动态占位符。", {
            token: "{{session_id}}",
          })}
          control={
            <Switch
              label={t("覆盖默认请求头")}
              checked={enabled}
              disabled={update.isPending}
              onChange={(checked) => void handleToggle(checked)}
            />
          }
        />

        {enabled && (
          <SettingRow
            title={<strong>{t("供应商生效策略")}</strong>}
            description={providerScopeDescription(providerScope)}
            stackOnNarrow
            control={
              <SegmentedGroup ariaLabel={t("供应商生效策略")}>
                {providerScopeOptions().map((option) => (
                  <button
                    key={option.value}
                    type="button"
                    aria-pressed={providerScope === option.value}
                    disabled={update.isPending}
                    onClick={() => {
                      setScopeDraft(option.value);
                      setDirty(true);
                    }}
                  >
                    {option.label}
                  </button>
                ))}
              </SegmentedGroup>
            }
          />
        )}

        {enabled && (
          <div className={styles.editorWrap}>
            <div className={styles.presetBar}>
              <span className={styles.presetLabel}>
                {t("内置预设（自动适配本机系统、架构与运行时版本，选用后可自由修改）")}
              </span>
              <div className={styles.presetButtons}>
                {presets.map((preset) => {
                  const formatted = formatHeaders(preset.headers);
                  const matched = normalizedText === formatted.trim();
                  return (
                    <Button
                      key={preset.id}
                      size="small"
                      className={matched ? styles.selectedPreset : undefined}
                      disabled={update.isPending}
                      onClick={() => applyPreset(preset)}
                    >
                      {presetLabel(preset.id)}
                    </Button>
                  );
                })}
                {presetsQuery.isLoading && presets.length === 0 && (
                  <span className={styles.presetLabel}>{t("正在检测本机环境…")}</span>
                )}
              </div>
            </div>

            <JsonEditor
              ariaLabel={t("默认请求头")}
              className={styles.editor}
              value={text}
              onChange={(next) => {
                setText(next);
                setDirty(true);
              }}
            />

            <span className={styles.hint}>
              {t("填写 JSON 键值对，例如 {example}；供应商中单独配置的同名自定义请求头优先级更高，鉴权与 Content-Type 由各协议自动保护。", {
                example: '{"User-Agent": "Cursor/3.0"}',
              })}
            </span>

            <div className={styles.actions}>
              {dirty && (
                <Button size="small" disabled={update.isPending} onClick={handleCancel}>
                  {t("取消")}
                </Button>
              )}
              <Button
                size="small"
                variant="primary"
                disabled={update.isPending || (!dirty && saved.enabled)}
                onClick={() => void handleSave()}
              >
                {update.isPending ? t("保存中…") : t("保存")}
              </Button>
            </div>
          </div>
        )}
      </div>
    </TitledCard>
  );
}

function formatHeaders(headers: Record<string, string> | undefined): string {
  return JSON.stringify(headers ?? {}, null, 2);
}
