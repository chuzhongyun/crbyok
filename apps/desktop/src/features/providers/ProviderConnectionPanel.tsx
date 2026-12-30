import { providerPresets, originOf, requestPreview, localChat } from "./presets";
import { Reachability } from "./Reachability";
import { ALL_HARNESS_CLIENTS } from "../../shared/harnessClients";
import { useState } from "react";
import type { ModelType } from "../../api/generated";
import type { Provider, ProviderFormInput } from "../../api/providers";
import { defaultCustomHeadersText } from "../../shared/utils/modelDefaults";
import { Card } from "../../ui/Card";
import { FormField, SecretTextInput, TextInput } from "../../ui/FormControls";
import { Icon } from "../../ui/Icon";
import { JsonEditor } from "../../ui/JsonEditor";
import { Select } from "../../ui/Select";
import { Switch } from "../../ui/Switch";
import { chevronDownIcon, chevronRightIcon, claudeIcon, geminiIcon, openAiIcon } from "../../ui/icons";
import { normalizeHarnessClients } from "../../shared/utils/modelClients";
import { ClientTargetPicker } from "./ClientTargetPicker";
import styles from "./ProvidersPage.module.scss";

export type ProviderDraft = {
  form: ProviderFormInput;
  openAIExtraParamsText: string;
  customHeadersText: string;
  anthropicExtraParamsText: string;
};

export function emptyProviderDraft(): ProviderDraft {
  return {
    form: {
      sort_order: 0,
      name: "",
      icon: "",
      enabled: true,
      enabled_clients: [...ALL_HARNESS_CLIENTS],
      type: "openai",
      base_url: "",
      use_full_url: false,
      api_key: "",
      openai_endpoint: "/v1/responses",
      openai_extra_params_enabled: false,
      openai_extra_params: {},
      custom_headers_enabled: false,
      custom_headers: {},
      anthropic_extra_params_enabled: false,
      anthropic_extra_params: {},
      discovered_models: [],
      models: [],
    },
    openAIExtraParamsText: "{}",
    customHeadersText: defaultCustomHeadersText,
    anthropicExtraParamsText: "{}",
  };
}

export function draftFromProvider(provider: Provider): ProviderDraft {
  return {
    form: {
      sort_order: provider.sort_order,
      name: provider.name,
      icon: provider.icon,
      enabled: provider.enabled,
      enabled_clients: normalizeHarnessClients(provider.enabled_clients),
      type: provider.type,
      base_url: provider.base_url,
      use_full_url: provider.use_full_url,
      api_key: "",
      openai_endpoint: provider.openai_endpoint,
      openai_extra_params_enabled: provider.openai_extra_params_enabled,
      openai_extra_params: provider.openai_extra_params,
      custom_headers_enabled: provider.custom_headers_enabled,
      custom_headers: provider.custom_headers,
      anthropic_extra_params_enabled: provider.anthropic_extra_params_enabled,
      anthropic_extra_params: provider.anthropic_extra_params,
      discovered_models: provider.discovered_models,
      models: [],
    },
    openAIExtraParamsText: JSON.stringify(provider.openai_extra_params ?? {}, null, 2),
    customHeadersText: JSON.stringify(provider.custom_headers ?? {}, null, 2),
    anthropicExtraParamsText: JSON.stringify(provider.anthropic_extra_params ?? {}, null, 2),
  };
}

export function ProviderConnectionPanel({
  draft,
  isNew,
  hasSecret, savedId, dirty,
  onChange,
}: {
  draft: ProviderDraft;
  isNew: boolean;
  hasSecret: boolean; savedId?:string; dirty?:boolean;
  onChange: (draft: ProviderDraft) => void;
}) {
  const [advancedOpen, setAdvancedOpen] = useState(
    draft.form.custom_headers_enabled
    || draft.form.openai_extra_params_enabled
    || draft.form.anthropic_extra_params_enabled,
  );
  const setForm = (patch: Partial<ProviderFormInput>) => onChange({ ...draft, form: { ...draft.form, ...patch } });

  const preset = providerPresets.find((p) => p.base_url === draft.form.base_url && p.type === draft.form.type && p.openai_endpoint === draft.form.openai_endpoint);
  const preview = requestPreview(draft.form);
  const changeAddress = (base_url:string) => {
    const old = originOf(draft.form.base_url);
    if (old && old !== originOf(base_url)) {
      onChange({ ...draft, customHeadersText: "{}", form: { ...draft.form, base_url, api_key: "", clear_credential: true,
        custom_headers: {}, custom_headers_enabled: false, discovered_models: [] } });
    } else setForm({ base_url });
  };
  const setType = (type: ModelType) => {
    setForm({
      type,
      openai_endpoint: type === "openai" ? (draft.form.openai_endpoint || "/v1/responses") : "",
    });
  };

  const requestUrlPlaceholder = draft.form.use_full_url
    ? draft.form.type === "anthropic"
      ? "https://api.anthropic.com/v1/messages"
      : draft.form.type === "gemini"
        ? "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-pro:streamGenerateContent"
        : draft.form.openai_endpoint === "/v1/chat/completions"
          ? "https://api.openai.com/v1/chat/completions"
          : "https://api.openai.com/v1/responses"
    : draft.form.type === "anthropic"
      ? "https://api.anthropic.com"
      : draft.form.type === "gemini"
        ? "https://generativelanguage.googleapis.com"
        : "https://api.openai.com";

  return (
    <Card className={styles.panelCard}>
      <div className={styles.panelBody}>
        <div className={styles.grid}>
          {isNew && <FormField className={styles.fullWidth} label={t("供应商预设")} hint={t("更换预设会重置连接参数并清空密钥")}>
            <Select ariaLabel={t("供应商预设")} value={preset?.name ?? ""}
              options={[{ value: "", label: t("自定义供应商") }, ...providerPresets.map(({ name }) => ({ value: name, label: name }))]}
              onChange={(name) => {
                const next = emptyProviderDraft();
                const choice = providerPresets.find((p) => p.name === name);
                onChange({ ...next, form: { ...next.form, ...choice, enabled_clients: draft.form.enabled_clients } });
              }} />
          </FormField>}
          <FormField label={t("供应商名称")} hint={t("用于列表展示、各客户端模型分组以及模型留空备注时的说明显示。")}>
            <TextInput
              placeholder={t("例如：DeepSeek / 我的中转站")}
              value={draft.form.name}
              onChange={(event) => setForm({ name: event.target.value })}
            />
          </FormField>

          <FormField label={t("协议类型")}>
            <Select
              ariaLabel={t("协议类型")}
              value={draft.form.type}
              options={[
                { value: "openai", label: "OpenAI", icon: openAiIcon },
                { value: "anthropic", label: "Anthropic", icon: claudeIcon },
                { value: "gemini", label: "Gemini", icon: geminiIcon },
              ]}
              onChange={(value) => setType(value as ModelType)}
            />
          </FormField>

          {draft.form.type === "openai" && (
            <FormField label={t("请求协议")} hint={t("只决定请求与响应的格式，不会改变请求地址。")}>
              <Select
                ariaLabel={t("请求协议")}
                value={draft.form.openai_endpoint || "/v1/responses"}
                options={[
                  { value: "/v1/responses", label: "Responses API" },
                  { value: "/v1/chat/completions", label: "Chat Completions API" },
                ]}
                onChange={(openai_endpoint) => setForm({ openai_endpoint })}
              />
            </FormField>
          )}

          <FormField className={draft.form.type !== "openai" ? styles.fullWidth : undefined} label="API Key" hint={draft.form.clear_credential ? t("目标地址已改变，原密钥与自定义请求头已清空") : localChat(draft.form) ? t("本机 Ollama 可以留空") : t("该供应商下的所有模型共用这一份密钥。")}>
            <SecretTextInput
              placeholder={!isNew && hasSecret && !draft.form.clear_credential ? t("已设置密钥（留空保持不变）") : draft.form.type === "gemini" ? "AIza..." : "sk-xxxxxx"}
              autoComplete="off"
              value={draft.form.api_key ?? ""}
              onChange={(event) => setForm({ api_key: event.target.value, clear_credential: !event.target.value && draft.form.clear_credential })}
            />
          </FormField>

          <div className={`${styles.urlField} ${styles.fullWidth}`}>
            <FormField
              label={draft.form.use_full_url ? t("完整请求 URL") : t("服务器地址")}
              hint={draft.form.use_full_url
                ? t("系统会原样使用此地址，不追加或修改请求路径。")
                : t("系统会根据请求协议自动追加标准端点路径。")}
            >
              <TextInput
                placeholder={requestUrlPlaceholder}
                value={draft.form.base_url}
                onChange={(event) => changeAddress(event.target.value)}
              />
            </FormField>
          </div>

          <div className={styles.connectionProbe}>
            {preview && <div className={styles.probe}><small>{t("请求地址预览")}</small><code>{preview}</code></div>}
            {savedId && <Reachability key={savedId + draft.form.base_url} id={savedId} dirty={Boolean(dirty)} />}
          </div>
          <FormField
            className={styles.fullWidth}
            label={t("开放给客户端")}
            hint={t("控制该供应商下模型默认分发到哪些客户端；也可在「模型设置」中为单个模型进一步限定。")}
          >
            <ClientTargetPicker
              value={normalizeHarnessClients(draft.form.enabled_clients)}
              onChange={(enabled_clients) => setForm({ enabled_clients })}
            />
          </FormField>
        </div>

        {isNew && <div className={styles.advancedBlock}>
          <button
            type="button"
            className={styles.advancedToggle}
            aria-expanded={advancedOpen}
            onClick={() => setAdvancedOpen((open) => !open)}
          >
            <Icon icon={advancedOpen ? chevronDownIcon : chevronRightIcon} size="1em" />
            <span>{t("高级连接参数（自定义 Headers 与额外参数）")}</span>
          </button>

          {advancedOpen && (
            <ProviderAdvancedFields draft={draft} onChange={onChange} />
          )}
        </div>}
      </div>
    </Card>
  );
}

export function ProviderAdvancedFields({draft, onChange}: {
  draft: ProviderDraft;
  onChange: (draft: ProviderDraft) => void;
}) {
  const setForm = (patch: Partial<ProviderFormInput>) => onChange({ ...draft, form: { ...draft.form, ...patch } });
  const preview = requestPreview(draft.form);
  return (
    <div className={styles.advancedFields}>
      <div className={styles.jsonOption}>
        <label>
          <span>{t("使用完整请求地址")}</span>
          <Switch
            checked={Boolean(draft.form.use_full_url)}
            label={t("使用完整请求地址")}
            onChange={(use_full_url) => setForm({ use_full_url })}
          />
        </label>
        {preview && <code className={styles.probe}>{preview}</code>}
      </div>
      <ToggleJsonField
        label={t("自定义 Headers")}
        enabled={Boolean(draft.form.custom_headers_enabled)}
        text={draft.customHeadersText}
        onEnabledChange={(custom_headers_enabled) => setForm({ custom_headers_enabled })}
        onTextChange={(customHeadersText) => onChange({ ...draft, customHeadersText })}
      />
      {draft.form.type === "openai" && (
        <ToggleJsonField
          label={t("OpenAI 额外参数")}
          enabled={Boolean(draft.form.openai_extra_params_enabled)}
          text={draft.openAIExtraParamsText}
          onEnabledChange={(openai_extra_params_enabled) => setForm({ openai_extra_params_enabled })}
          onTextChange={(openAIExtraParamsText) => onChange({ ...draft, openAIExtraParamsText })}
        />
      )}
      {draft.form.type === "anthropic" && (
        <ToggleJsonField
          label={t("Anthropic 额外参数")}
          enabled={Boolean(draft.form.anthropic_extra_params_enabled)}
          text={draft.anthropicExtraParamsText}
          onEnabledChange={(anthropic_extra_params_enabled) => setForm({ anthropic_extra_params_enabled })}
          onTextChange={(anthropicExtraParamsText) => onChange({ ...draft, anthropicExtraParamsText })}
        />
      )}
    </div>
  );
}

function ToggleJsonField({
  label,
  enabled,
  text,
  onEnabledChange,
  onTextChange,
}: {
  label: string;
  enabled: boolean;
  text: string;
  onEnabledChange: (enabled: boolean) => void;
  onTextChange: (text: string) => void;
}) {
  return (
    <div className={styles.jsonOption}>
      <label>
        <span>{label}</span>
        <Switch label={label} checked={enabled} onChange={onEnabledChange} />
      </label>
      {enabled && <JsonEditor ariaLabel={label} value={text} onChange={onTextChange} />}
    </div>
  );
}
