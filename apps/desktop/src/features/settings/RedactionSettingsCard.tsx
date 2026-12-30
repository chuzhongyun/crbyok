import {useDraftGuard} from "../../routes/useDestination";
import { PendingContent } from "../../shell/RoutePlaceholder";
import { useEffect, useMemo, useState } from "react";
import type {
  CustomRedactionRule,
  RedactionAction,
  RedactionPreview,
  RedactionSettings,
} from "../../api/generated";
import { useModels } from "../../api/models";
import { pluginText, usePlugins } from "../../api/plugins";
import { useProviders } from "../../api/providers";
import {
  DEFAULT_REDACTION_SETTINGS,
  usePreviewRedaction,
  useRedactionSettings,
  useSetRedactionSettings,
} from "../../api/settings";
import { useI18n } from "../../i18n/store";
import { buildModelSelectOptions } from "../../shared/utils/modelOptions";
import { Button } from "../../ui/Button";
import { Checkbox } from "../../ui/Checkbox";
import { TextInput } from "../../ui/FormControls";
import { ModelSelect } from "../../ui/ModelSelect";
import { Select } from "../../ui/Select";
import { SettingRow } from "../../ui/SettingRow";
import { Switch } from "../../ui/Switch";
import { TitledCard } from "../../ui/TitledCard";
import { useMessage } from "../../ui/message";
import { RedactionModelRow } from "./RedactionModelRow";
import styles from "./RedactionSettingsCard.module.scss";

const ACTION_KINDS = [
  "PRIVATE_KEY",
  "API_KEY",
  "SECRET",
  "PASSWORD",
  "TOKEN",
  "EMAIL",
  "PHONE",
  "ID_CARD",
  "BANK_CARD",
  "PERSON",
  "ADDRESS",
] as const;

function parseBatchInput(raw: string): string[] {
  return raw
    .split(/[\n,，]+/)
    .map((s) => s.trim())
    .filter(Boolean);
}

export function RedactionSettingsCard() {
  const query = useRedactionSettings();
  const update = useSetRedactionSettings();
  const preview = usePreviewRedaction();
  const { data: modelCatalog } = useModels();
  const models = modelCatalog?.items ?? [];
  const { data: providerCatalog } = useProviders();
  const providers = providerCatalog?.items ?? [];
  const { data: plugins = [] } = usePlugins();
  const { locale } = useI18n();
  const message = useMessage();

  const saved = query.data ?? DEFAULT_REDACTION_SETTINGS;
  const [draft, setDraft] = useState<RedactionSettings>(saved);
  const [dirty, setDirty] = useState(false);
  const [showWords, setShowWords] = useState(false);
  const [wordInput, setWordInput] = useState("");
  const [allowInput, setAllowInput] = useState("");
  const [ruleLabel, setRuleLabel] = useState("");
  const [rulePrefix, setRulePrefix] = useState("");
  const [ruleRegex, setRuleRegex] = useState("");
  const [sampleText, setSampleText] = useState("");
  const [previewResult, setPreviewResult] = useState<RedactionPreview | null>(null);
  const [advancedOpen, setAdvancedOpen] = useState(false);

  useEffect(() => {
    if (!query.data || dirty) return;
    setDraft(query.data);
  }, [dirty, query.data]);

  const patch = (next: Partial<RedactionSettings>) => {
    setDraft((cur) => ({ ...cur, ...next }));
    setDirty(true);
  };

  // Distinct provider entries (built-in + plugin) for unmasked provider exemption chips.
  const providerEntries = useMemo(() => {
    const map = new Map<string, string>();
    for (const provider of providers) {
      map.set(provider.id, provider.name || provider.base_url);
    }
    for (const plugin of plugins) {
      for (const provider of plugin.providers) {
        const key = `plugin:${plugin.id}/${provider.id}`;
        const label = pluginText(provider.displayName, locale) || provider.id;
        map.set(key, `${label} (${plugin.name})`);
      }
    }
    return Array.from(map.entries()).map(([id, label]) => ({ id, label }));
  }, [locale, plugins, providers]);

  const rerouteModelOptions = useMemo(
    () =>
      buildModelSelectOptions({
        models,
        plugins,
        locale,
        leading: [{ value: "", label: t("关闭（正常脱敏后发往当前模型）"), group: t("默认") }],
      }),
    [locale, models, plugins],
  );

  const handleMasterToggle = async (enabled: boolean) => {
    if (!enabled && !dirty) {
      try {
        const result = await update.mutateAsync({ ...saved, enabled: false });
        setDraft(result);
        setDirty(false);
        message(t("已关闭隐私脱敏"));
      } catch (cause) {
        message(cause instanceof Error ? cause.message : String(cause), { duration: 5000 });
      }
      return;
    }
    patch({ enabled });
  };

  const addWords = () => {
    const items = parseBatchInput(wordInput);
    if (items.length === 0) return;
    const seen = new Set(draft.custom_words.map((w) => w.toLowerCase()));
    const next = [...draft.custom_words];
    for (const item of items) {
      if (item.length < 2) {
        message(t("自定义敏感词「{word}」至少需要 2 个字符", { word: item }));
        return;
      }
      if (!seen.has(item.toLowerCase())) {
        seen.add(item.toLowerCase());
        next.push(item);
      }
    }
    patch({ custom_words: next });
    setWordInput("");
  };

  const addAllow = () => {
    const items = parseBatchInput(allowInput);
    if (items.length === 0) return;
    const seen = new Set(draft.allowlist.map((w) => w.toLowerCase()));
    const next = [...draft.allowlist];
    for (const item of items) {
      if (!seen.has(item.toLowerCase())) {
        seen.add(item.toLowerCase());
        next.push(item);
      }
    }
    patch({ allowlist: next });
    setAllowInput("");
  };

  const addCustomRule = () => {
    const label = ruleLabel.trim();
    const prefix = rulePrefix.trim();
    const regex = ruleRegex.trim();
    if (!label || (!prefix && !regex)) {
      message(t("请填写规则名称，并提供前缀或正则表达式"));
      return;
    }
    const nextRule: CustomRedactionRule = { label, prefix, regex };
    patch({ custom_rules: [...draft.custom_rules, nextRule] });
    setRuleLabel("");
    setRulePrefix("");
    setRuleRegex("");
  };

  const toggleUnmaskedProvider = (providerId: string) => {
    const exists = draft.unmasked_providers.includes(providerId);
    const next = exists
      ? draft.unmasked_providers.filter((id) => id !== providerId)
      : [...draft.unmasked_providers, providerId];
    patch({ unmasked_providers: next });
  };

  const setKindAction = (kind: string, action: RedactionAction) => {
    const next = { ...draft.actions };
    if (action === "mask") {
      delete next[kind];
    } else {
      next[kind] = action;
    }
    patch({ actions: next });
  };

  const handleSave = async () => {
    try {
      const result = await update.mutateAsync(draft);
      setDraft(result);
      setDirty(false);
      message(t("隐私脱敏配置已保存"));
    } catch (cause) {
      message(cause instanceof Error ? cause.message : String(cause), { duration: 5000 });
    }
  };

  const handleCancel = () => {
    setDraft(saved);
    setDirty(false);
  };

  const handlePreview = async () => {
    if (!sampleText.trim()) return;
    try {
      const res = await preview.mutateAsync({ text: sampleText, settings: draft });
      setPreviewResult(res);
    } catch (cause) {
      message(cause instanceof Error ? cause.message : String(cause), { duration: 5000 });
    }
  };

  const busy = update.isPending;

  useDraftGuard(dirty);
  if (!query.data) return <PendingContent retry={query.isError ? () => void query.refetch() : undefined} />;

  return (
    <TitledCard title={t("隐私脱敏")}>
      <div className={styles.body}>
        <SettingRow
          title={<strong>{t("启用出站隐私脱敏")}</strong>}
          description={t(
            "发送前在本机替换敏感内容，返回时还原。原值仅存于内存。",
          )}
          control={
            <Switch
              checked={draft.enabled}
              disabled={busy}
              label={t("启用出站隐私脱敏")}
              onChange={(next) => void handleMasterToggle(next)}
            />
          }
        />

        {draft.enabled && (
          <>
            <SettingRow
              title={<strong>{t("脱敏密钥与凭据")}</strong>}
              description={t("识别 API Key、私钥、JWT、连接串密码和常见密码变量。")}
              control={
                <Switch
                  checked={draft.mask_secrets}
                  disabled={busy}
                  label={t("脱敏密钥与凭据")}
                  onChange={(mask_secrets) => patch({ mask_secrets })}
                />
              }
            />

            <SettingRow
              title={<strong>{t("保留密钥格式")}</strong>}
              description={t("用相同格式的虚拟密钥替换原密钥。")}
              control={
                <Switch
                  checked={draft.shape_secrets}
                  disabled={busy || !draft.mask_secrets}
                  label={t("保留密钥格式")}
                  onChange={(shape_secrets) => patch({ shape_secrets })}
                />
              }
            />

            <SettingRow
              title={<strong>{t("脱敏个人数据")}</strong>}
              description={t("识别邮箱、手机号、身份证号、银行卡号和内网 IPv4。")}
              control={
                <Switch
                  checked={draft.mask_personal}
                  disabled={busy}
                  label={t("脱敏个人数据")}
                  onChange={(mask_personal) => patch({ mask_personal })}
                />
              }
            />

            <SettingRow
              title={<strong>{t("记录脱敏审计日志")}</strong>}
              description={t(
                "记录次数、分类、前缀提示和占位符，不记录明文。请求和响应由「详细记录」单独控制。",
              )}
              control={
                <Switch
                  checked={draft.record_audit_log ?? true}
                  disabled={busy}
                  label={t("记录脱敏审计日志")}
                  onChange={(record_audit_log) => patch({ record_audit_log })}
                />
              }
            />

            <RedactionModelRow
              enabled={draft.local_model_enabled}
              minScore={draft.local_model_min_score}
              disabled={busy}
              onToggle={(local_model_enabled) => patch({ local_model_enabled })}
              onMinScoreChange={(local_model_min_score) => patch({ local_model_min_score })}
            />

            <div className={styles.section}>
              <div className={styles.subHeader}>
                <strong>{t("自定义敏感词")}</strong>
                <Button size="small" variant="link" onClick={() => setShowWords((v) => !v)}>
                  {showWords ? t("隐藏内容") : t("显示内容")}
                </Button>
              </div>
              <span className={styles.hint}>
                {t("添加项目代号、客户名称或内网域名（支持逗号批量输入，默认打点遮挡显示）。")}
              </span>
              <div className={styles.inputRow}>
                <TextInput
                  value={wordInput}
                  placeholder={t("例如：Nightjar, db.acme-corp.internal")}
                  onChange={(e) => setWordInput(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") {
                      e.preventDefault();
                      addWords();
                    }
                  }}
                />
                <Button size="small" disabled={busy} onClick={addWords}>
                  {t("添加")}
                </Button>
              </div>
              <div className={styles.inlineControls}>
                <Checkbox
                  checked={draft.custom_words_ignore_case}
                  disabled={busy}
                  label={t("忽略大小写")}
                  onChange={(custom_words_ignore_case) => patch({ custom_words_ignore_case })}
                />
                <Checkbox
                  checked={draft.custom_words_whole_word}
                  disabled={busy}
                  label={t("仅匹配整词")}
                  onChange={(custom_words_whole_word) => patch({ custom_words_whole_word })}
                />
              </div>
              {draft.custom_words.length > 0 && (
                <div className={styles.chipList}>
                  {draft.custom_words.map((word) => (
                    <span className={styles.chip} key={word}>
                      <span>{showWords ? word : "••••••"}</span>
                      <button
                        type="button"
                        className={styles.chipRemove}
                        aria-label={t("移除")}
                        onClick={() =>
                          patch({
                            custom_words: draft.custom_words.filter((item) => item !== word),
                          })
                        }
                      >
                        ×
                      </button>
                    </span>
                  ))}
                </div>
              )}
            </div>

            <div className={styles.section}>
              <strong>{t("永不脱敏白名单")}</strong>
              <span className={styles.hint}>
                {t("放行指定文本（忽略大小写），命中时跳过所有规则与本地模型。")}
              </span>
              <div className={styles.inputRow}>
                <TextInput
                  value={allowInput}
                  placeholder={t("例如：sk-demo-public-example")}
                  onChange={(e) => setAllowInput(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") {
                      e.preventDefault();
                      addAllow();
                    }
                  }}
                />
                <Button size="small" disabled={busy} onClick={addAllow}>
                  {t("添加")}
                </Button>
              </div>
              {draft.allowlist.length > 0 && (
                <div className={styles.chipList}>
                  {draft.allowlist.map((item) => (
                    <span className={styles.chip} key={item}>
                      <span>{item}</span>
                      <button
                        type="button"
                        className={styles.chipRemove}
                        aria-label={t("移除")}
                        onClick={() =>
                          patch({ allowlist: draft.allowlist.filter((v) => v !== item) })
                        }
                      >
                        ×
                      </button>
                    </span>
                  ))}
                </div>
              )}
            </div>

            <div className={styles.section}>
              <div className={styles.subHeader}>
                <strong>{t("高级策略（路由豁免、自定义正则与动作）")}</strong>
                <Button size="small" variant="link" onClick={() => setAdvancedOpen((v) => !v)}>
                  {advancedOpen ? t("收起") : t("展开")}
                </Button>
              </div>
              {advancedOpen && (
                <>
                  <SettingRow
                    title={<strong>{t("命中敏感内容时改发至免脱敏模型")}</strong>}
                    description={t(
                      "可选：指定本地或可信内网模型，命中敏感内容时直接以明文改道发往该模型；若其不可用则直接报错，绝不回退公网模型。",
                    )}
                    control={
                      <div className={styles.modelControl}>
                        <ModelSelect
                          mode="single"
                          value={draft.sensitive_route_model_id ?? ""}
                          disabled={busy}
                          label={t("改道模型")}
                          options={rerouteModelOptions}
                          onChange={(value) =>
                            patch({ sensitive_route_model_id: value || null })
                          }
                        />
                      </div>
                    }
                  />

                  <div className={styles.subHeader}>
                    <strong>{t("免脱敏供应商（原样发送）")}</strong>
                  </div>
                  <span className={styles.hint}>
                    {t("选中的供应商（如本地 Ollama 或私有部署）将跳过脱敏，请求按原样发出。")}
                  </span>
                  {providerEntries.length > 0 ? (
                    <div className={styles.chipList}>
                      {providerEntries.map((p) => {
                        const selected = draft.unmasked_providers.includes(p.id);
                        return (
                          <button
                            key={p.id}
                            type="button"
                            className={`${styles.chip} ${selected ? styles.chipSelected : ""}`}
                            onClick={() => toggleUnmaskedProvider(p.id)}
                          >
                            {selected ? `✓ ${p.label}` : p.label}
                          </button>
                        );
                      })}
                    </div>
                  ) : (
                    <span className={styles.hint}>{t("暂无已配置的供应商")}</span>
                  )}

                  <div className={styles.subHeader}>
                    <strong>{t("自定义正则 / 前缀规则")}</strong>
                  </div>
                  <div className={styles.ruleGrid}>
                    <TextInput
                      value={ruleLabel}
                      placeholder={t("分类名如 CORP_KEY")}
                      onChange={(e) => setRuleLabel(e.target.value)}
                    />
                    <TextInput
                      value={rulePrefix}
                      placeholder={t("固定前缀如 corp_live_")}
                      onChange={(e) => setRulePrefix(e.target.value)}
                    />
                    <TextInput
                      value={ruleRegex}
                      placeholder={t("或正则（优先前缀）")}
                      onChange={(e) => setRuleRegex(e.target.value)}
                    />
                    <Button size="small" disabled={busy} onClick={addCustomRule}>
                      {t("添加")}
                    </Button>
                  </div>
                  {draft.custom_rules.map((rule, idx) => (
                    <div className={styles.ruleRow} key={`${rule.label}-${idx}`}>
                      <span>
                        <strong>{rule.label}</strong>{" "}
                        <code>{rule.prefix ? `prefix:${rule.prefix}` : rule.regex}</code>
                      </span>
                      <Button
                        size="small"
                        variant="link"
                        onClick={() =>
                          patch({
                            custom_rules: draft.custom_rules.filter((_, i) => i !== idx),
                          })
                        }
                      >
                        {t("移除")}
                      </Button>
                    </div>
                  ))}

                  <div className={styles.subHeader}>
                    <strong>{t("按分类设置动作")}</strong>
                  </div>
                  <span className={styles.hint}>
                    {t("默认「脱敏替换」；「仅告警」原样发送并记录审计；「阻断」直接拦截不发上游。")}
                  </span>
                  <div className={styles.actionGrid}>
                    {ACTION_KINDS.map((kind) => (
                      <div className={styles.actionItem} key={kind}>
                        <code>{kind}</code>
                        <div className={styles.actionSelect}>
                          <Select
                            value={draft.actions[kind] ?? "mask"}
                            ariaLabel={kind}
                            disabled={busy}
                            options={[
                              { value: "mask", label: t("脱敏") },
                              { value: "warn", label: t("告警") },
                              { value: "block", label: t("阻断") },
                            ]}
                            onChange={(v) => setKindAction(kind, v as RedactionAction)}
                          />
                        </div>
                      </div>
                    ))}
                  </div>
                </>
              )}
            </div>

            <div className={styles.section}>
              <div className={styles.subHeader}>
                <strong>{t("实时预览测试")}</strong>
                <Button
                  size="small"
                  disabled={preview.isPending || !sampleText.trim()}
                  onClick={() => void handlePreview()}
                >
                  {preview.isPending ? t("测试中…") : t("测试脱敏")}
                </Button>
              </div>
              <textarea
                className={styles.previewInput}
                value={sampleText}
                placeholder={t("粘贴示例文本（如 API Key、密码、邮箱或自定义词），查看上游实际收到的内容…")}
                onChange={(e) => setSampleText(e.target.value)}
              />
              {previewResult && (
                <>
                  <pre className={styles.previewOutput}>{previewResult.masked_text}</pre>
                  {previewResult.blocked && (
                    <span className={styles.error}>{t("命中了「阻断」规则，真实请求将被拦截不发往上游。")}</span>
                  )}
                  {previewResult.model_degraded && (
                    <span className={styles.warning}>{t("本地模型尚未下载或超时，本次预览仅运行了规则引擎。")}</span>
                  )}
                  <div className={styles.chipList}>
                    {previewResult.hits.length === 0 ? (
                      <span className={styles.hint}>{t("未命中任何敏感内容")}</span>
                    ) : (
                      previewResult.hits.map((hit, idx) => (
                        <span className={styles.chip} key={`${hit.kind}-${idx}`}>
                          <code>{hit.kind}</code> · {hit.finder} · {hit.action}
                        </span>
                      ))
                    )}
                  </div>
                </>
              )}
            </div>
          </>
        )}

        {dirty && (
          <div className={styles.actions}>
            <Button size="small" disabled={busy} onClick={handleCancel}>
              {t("取消")}
            </Button>
            <Button size="small" variant="primary" disabled={busy} onClick={() => void handleSave()}>
              {busy ? t("保存中…") : t("保存")}
            </Button>
          </div>
        )}
      </div>
    </TitledCard>
  );
}
