import { useEffect, useMemo, useRef, useState } from "react";
import { controlApi, copyTextToClipboard, openExternalUrl } from "../../api/client";
import type {
  PluginAddMethod,
  PluginDescriptor,
  PluginOAuthBegin,
  PluginProviderDescriptor,
  PluginResourceAction,
  PluginResourceActionCard,
  PluginResourceActionResult,
  PluginResourceDescriptor,
  PluginResourceView,
} from "../../api/generated";
import { importPluginResources, pluginText, submitPluginForm, useRefreshPlugins } from "../../api/plugins";
import { preferences, useAccountDisplayMode, type AccountDisplayMode } from "../../app/preferences";
import { useI18n } from "../../i18n/store";
import { maskAccountDisplay, maskAccountText } from "../../ui/accountMask";
import { Button } from "../../ui/Button";
import { Card } from "../../ui/Card";
import { ConfirmDialog } from "../../ui/ConfirmDialog";
import { FormField, SecretTextInput, TextInput } from "../../ui/FormControls";
import { Modal } from "../../ui/Modal";
import { SegmentedGroup } from "../../ui/SegmentedGroup";
import { Select } from "../../ui/Select";
import { Switch } from "../../ui/Switch";
import styles from "./PluginResourcePanels.module.scss";

const PAGE_SIZE = 10;

export function PluginAddPanel({ plugin, onConfigured }: { plugin: PluginDescriptor; onConfigured: () => void }) {
  return <div className={styles.panel}>
    {plugin.resources.map((resource) => <ResourceAddSection
      key={resource.type}
      plugin={plugin}
      resource={resource}
      onConfigured={onConfigured}
    />)}
    {plugin.resources.length === 0 && <span className={styles.empty}>{t("该插件不需要添加资源")}</span>}
  </div>;
}

function ResourceAddSection({ plugin, resource, onConfigured }: {
  plugin: PluginDescriptor;
  resource: PluginResourceDescriptor;
  onConfigured: () => void;
}) {
  return <>
    {resource.add.map((method) =>
      method.type === "form"
        ? <FormMethodCard
            key={method.id}
            pluginId={plugin.id}
            resourceType={resource.type}
            method={method}
            onConfigured={onConfigured}
          />
        : <OAuthMethodCard
            key={method.id}
            pluginId={plugin.id}
            resourceType={resource.type}
            method={method}
            onConfigured={onConfigured}
          />,
    )}
    {resource.import && <CredentialImportCard
      pluginId={plugin.id}
      resource={resource}
      onConfigured={onConfigured}
    />}
  </>;
}

function FormMethodCard({ pluginId, resourceType, method, onConfigured }: {
  pluginId: string;
  resourceType: string;
  method: PluginAddMethod;
  onConfigured: () => void;
}) {
  const { locale } = useI18n();
  const refreshPlugins = useRefreshPlugins();
  const fields = method.fields ?? [];
  const [values, setValues] = useState<Record<string, string>>(() => {
    const initial: Record<string, string> = {};
    for (const field of fields) {
      initial[field.key] = field.defaultValue ?? field.options?.[0]?.value ?? "";
    }
    return initial;
  });
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [success, setSuccess] = useState<string | null>(null);

  const missingRequired = fields.some(
    (field) => field.required && !(values[field.key] ?? "").trim(),
  );

  const handleSubmit = async () => {
    if (busy || missingRequired) return;
    setBusy(true);
    setError(null);
    setSuccess(null);
    try {
      const result = await submitPluginForm(pluginId, resourceType, method.id, values);
      await refreshPlugins();
      if (result.modelSyncError) {
        setError(t("账号已保存，但同步模型失败：{error}", { error: result.modelSyncError }));
        return;
      }
      setSuccess(t("账号已保存，模型目录已同步。"));
      onConfigured();
    } catch (cause) {
      setError(errorText(cause));
    } finally {
      setBusy(false);
    }
  };

  return <Card className={styles.methodCard}>
    <strong>{pluginText(method.displayName, locale)}</strong>
    {method.description && <span>{pluginText(method.description, locale)}</span>}
    {fields.map((field) => {
      const label = pluginText(field.label, locale) || field.key;
      const placeholder = pluginText(field.placeholder, locale) || undefined;
      const options = field.options ?? [];
      const value = values[field.key] ?? "";
      const update = (next: string) => setValues((current) => ({ ...current, [field.key]: next }));
      const onKeyDown = (event: React.KeyboardEvent<HTMLInputElement>) => {
        if (event.key === "Enter" && !missingRequired) void handleSubmit();
      };
      return <FormField key={field.key} label={field.required ? `${label} *` : label}>
        {field.kind === "select" && options.length > 0 ? (
          <Select
            ariaLabel={label}
            value={value}
            disabled={busy}
            options={options.map((option) => ({
              value: option.value,
              label: pluginText(option.label, locale) || option.value,
            }))}
            onChange={update}
          />
        ) : field.kind === "password" ? (
          <SecretTextInput
            value={value}
            disabled={busy}
            placeholder={placeholder}
            onChange={(event) => update(event.target.value)}
            onKeyDown={onKeyDown}
          />
        ) : (
          <TextInput
            value={value}
            disabled={busy}
            placeholder={placeholder}
            onChange={(event) => update(event.target.value)}
            onKeyDown={onKeyDown}
          />
        )}
      </FormField>;
    })}
    <div className={styles.actions}>
      <Button variant="primary" disabled={busy || missingRequired} onClick={() => void handleSubmit()}>
        {busy ? t("正在保存…") : t("保存账号")}
      </Button>
    </div>
    {success && <span className={styles.success}>{success}</span>}
    {error && <span className={styles.error} role="alert">{error}</span>}
  </Card>;
}

function CredentialImportCard({ pluginId, resource, onConfigured }: {
  pluginId: string;
  resource: PluginResourceDescriptor;
  onConfigured: () => void;
}) {
  const { locale } = useI18n();
  const refreshPlugins = useRefreshPlugins();
  const fileInput = useRef<HTMLInputElement>(null);
  const [credentialText, setCredentialText] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [success, setSuccess] = useState<string | null>(null);
  const importSpec = resource.import!;

  const submitEntries = async (entries: { name: string; content: string }[]) => {
    setBusy(true);
    setError(null);
    setSuccess(null);
    try {
      const result = await importPluginResources(pluginId, resource.type, entries);
      await refreshPlugins();
      if (result.modelSyncError) {
        setError(t("账号已保存，但同步模型失败：{error}", { error: result.modelSyncError }));
        return;
      }
      setCredentialText("");
      setSuccess(t("导入完成：新增 {added}，更新 {updated}", { added: result.added, updated: result.updated }));
      onConfigured();
    } catch (cause) {
      setError(errorText(cause));
    } finally {
      setBusy(false);
      if (fileInput.current) fileInput.current.value = "";
    }
  };

  const handleSaveText = () => {
    const trimmed = credentialText.trim();
    if (!trimmed) return;
    const isJson = trimmed.startsWith("{") || trimmed.startsWith("[");
    void submitEntries([{ name: isJson ? "credential.json" : "api-key.txt", content: trimmed }]);
  };

  const handleFiles = async (files: FileList | null) => {
    if (!files?.length) return;
    const entries = await Promise.all(
      [...files].map(async (file) => ({ name: file.name, content: await file.text() })),
    );
    await submitEntries(entries);
  };

  const acceptsApiKey = importSpec.accept.includes(".txt");

  return <Card className={styles.methodCard}>
    <strong>{pluginText(importSpec.displayName, locale)}</strong>
    {importSpec.description && <span>{pluginText(importSpec.description, locale)}</span>}
    <FormField label={acceptsApiKey ? t("输入 API Key 或粘贴 JSON 凭证") : t("粘贴 JSON 凭证")}>
      <TextInput
        value={credentialText}
        disabled={busy}
        placeholder={acceptsApiKey ? t("粘贴 API Key 或凭证 JSON 内容") : t("粘贴凭证 JSON 内容")}
        onChange={(event) => setCredentialText(event.target.value)}
        onKeyDown={(event) => {
          if (event.key === "Enter" && credentialText.trim()) handleSaveText();
        }}
      />
    </FormField>
    <div className={styles.actions}>
      <Button
        variant="primary"
        disabled={busy || !credentialText.trim()}
        onClick={handleSaveText}
      >
        {busy ? t("正在导入…") : t("保存凭证")}
      </Button>
      <Button
        disabled={busy}
        onClick={() => fileInput.current?.click()}
      >
        {t("选择文件导入")}
      </Button>
      <input
        ref={fileInput}
        type="file"
        hidden
        accept={importSpec.accept.join(",")}
        multiple={importSpec.multiple}
        onChange={(event) => void handleFiles(event.target.files)}
      />
    </div>
    {success && <span className={styles.success}>{success}</span>}
    {error && <span className={styles.error} role="alert">{error}</span>}
  </Card>;
}

function OAuthMethodCard({ pluginId, resourceType, method, onConfigured }: {
  pluginId: string;
  resourceType: string;
  method: PluginAddMethod;
  onConfigured: () => void;
}) {
  const { locale } = useI18n();
  const refreshPlugins = useRefreshPlugins();
  const fields = method.fields ?? [];
  const [values, setValues] = useState<Record<string, string>>(() => {
    const initial: Record<string, string> = {};
    for (const field of fields) {
      initial[field.key] = field.defaultValue ?? field.options?.[0]?.value ?? "";
    }
    return initial;
  });
  const [status, setStatus] = useState<"idle" | "starting" | "polling" | "code" | "submitting" | "success" | "error">("idle");
  const [begun, setBegun] = useState<PluginOAuthBegin | null>(null);
  const [verifyCode, setVerifyCode] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);
  const stopped = useRef(false);

  const missingRequired = fields.some(
    (field) => field.required && !(values[field.key] ?? "").trim(),
  );
  const targetUrl = (begun?.verificationUrlComplete || begun?.verificationUrl || "").trim();
  const hasBrowserUrl = /^https?:\/\//i.test(targetUrl);

  const copyCode = async (code: string) => {
    await copyTextToClipboard(code).catch(() => undefined);
    setCopied(true);
    window.setTimeout(() => setCopied(false), 2000);
  };

  useEffect(() => () => { stopped.current = true; }, []);

  useEffect(() => {
    if (!begun || status !== "polling") return;
    let timer = 0;
    const poll = async (intervalMs: number) => {
      if (stopped.current) return;
      try {
        const result = await controlApi.pluginsOAuthPoll(begun.sessionId, {});
        if (stopped.current) return;
        if (result.status === "pending") {
          timer = window.setTimeout(() => void poll(result.pollIntervalMs), Math.max(1000, result.pollIntervalMs));
          return;
        }
        if (result.status === "completed") {
          await refreshPlugins();
          if (result.modelSyncError) {
            setStatus("error");
            setError(t("账号已保存，但同步模型失败：{error}", { error: result.modelSyncError }));
            return;
          }
          setStatus("success");
          onConfigured();
          return;
        }
        setStatus("error");
        setError(result.message || t("授权被拒绝或已失败。"));
      } catch (cause) {
        if (stopped.current) return;
        setError(errorText(cause));
        timer = window.setTimeout(() => void poll(intervalMs), Math.max(1000, intervalMs));
      }
    };
    timer = window.setTimeout(() => void poll(begun.pollIntervalMs), Math.max(1000, begun.pollIntervalMs));
    return () => window.clearTimeout(timer);
  }, [begun, onConfigured, refreshPlugins, status]);

  const start = async () => {
    if (missingRequired || status === "starting" || status === "polling" || status === "submitting") return;
    setStatus("starting");
    setError(null);
    setVerifyCode("");
    try {
      const next = await controlApi.pluginsOAuthBegin(pluginId, resourceType, method.id, {
        values,
      });
      setBegun(next);
      const nextUrl = (next.verificationUrlComplete || next.verificationUrl || "").trim();
      if (next.userCode) await copyTextToClipboard(next.userCode).catch(() => undefined);
      if (/^https?:\/\//i.test(nextUrl)) {
        await openExternalUrl(nextUrl);
      }
      if (next.inputMode === "code") {
        setStatus("code");
      } else {
        setStatus("polling");
      }
    } catch (cause) {
      setStatus("error");
      setError(errorText(cause));
    }
  };

  const submitVerifyCode = async () => {
    const trimmed = verifyCode.trim();
    if (!begun || !trimmed || status === "submitting") return;
    setStatus("submitting");
    setError(null);
    try {
      const result = await controlApi.pluginsOAuthPoll(begun.sessionId, { code: trimmed });
      if (result.status === "completed") {
        await refreshPlugins();
        if (result.modelSyncError) {
          setStatus("code");
          setError(t("账号已保存，但同步模型失败：{error}", { error: result.modelSyncError }));
          return;
        }
        setStatus("success");
        onConfigured();
        return;
      }
      setStatus("code");
      setError(result.status === "pending" ? t("等待验证中，请重试。") : (result.message || t("验证失败，请检查后重试。")));
    } catch (cause) {
      setStatus("code");
      setError(errorText(cause));
    }
  };

  const userCode = begun?.userCode;
  const busyInputs = status === "starting" || status === "polling" || status === "submitting";
  return <Card className={styles.methodCard}>
    <strong>{pluginText(method.displayName, locale)}</strong>
    {method.description && <span>{pluginText(method.description, locale)}</span>}
    {fields.map((field) => {
      const label = pluginText(field.label, locale) || field.key;
      const placeholder = pluginText(field.placeholder, locale) || undefined;
      const options = field.options ?? [];
      const value = values[field.key] ?? "";
      const update = (next: string) => setValues((current) => ({ ...current, [field.key]: next }));
      const onKeyDown = (event: React.KeyboardEvent<HTMLInputElement>) => {
        if (event.key === "Enter" && !missingRequired) void start();
      };
      return <FormField key={field.key} label={field.required ? `${label} *` : label}>
        {field.kind === "select" && options.length > 0 ? (
          <Select
            ariaLabel={label}
            value={value}
            disabled={busyInputs}
            options={options.map((option) => ({
              value: option.value,
              label: pluginText(option.label, locale) || option.value,
            }))}
            onChange={update}
          />
        ) : field.kind === "password" ? (
          <SecretTextInput
            value={value}
            disabled={busyInputs}
            placeholder={placeholder}
            onChange={(event) => update(event.target.value)}
            onKeyDown={onKeyDown}
          />
        ) : (
          <TextInput
            value={value}
            disabled={busyInputs}
            placeholder={placeholder}
            onChange={(event) => update(event.target.value)}
            onKeyDown={onKeyDown}
          />
        )}
      </FormField>;
    })}
    {begun?.instructions && (status === "polling" || status === "code" || status === "submitting") && (
      <span>{begun.instructions}</span>
    )}
    {userCode && status === "polling" && <div className={styles.deviceCode}>
      <small>{t("设备验证码")}</small>
      <button type="button" onClick={() => void copyCode(userCode)}>{userCode}</button>
      <button type="button" className={styles.copy} onClick={() => void copyCode(userCode)}>
        {copied ? t("已复制") : t("复制")}
      </button>
    </div>}
    {(status === "code" || status === "submitting") && (
      <FormField label={t("输入验证码或授权码")}>
        <TextInput
          value={verifyCode}
          disabled={status === "submitting"}
          placeholder={t("请输入收到的验证码或授权码")}
          onChange={(event) => setVerifyCode(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === "Enter" && verifyCode.trim()) void submitVerifyCode();
          }}
        />
      </FormField>
    )}
    <div className={styles.actions}>
      {status === "code" || status === "submitting" ? (
        <>
          <Button
            variant="primary"
            disabled={status === "submitting" || !verifyCode.trim()}
            onClick={() => void submitVerifyCode()}
          >
            {status === "submitting" ? t("正在验证…") : t("提交验证")}
          </Button>
          <Button
            disabled={status === "submitting" || missingRequired}
            onClick={() => void start()}
          >
            {t("重新获取")}
          </Button>
        </>
      ) : (
        <Button
          variant="primary"
          disabled={missingRequired || status === "starting" || status === "polling"}
          onClick={() => void start()}
        >
          {status === "starting"
            ? t("正在启动登录…")
            : status === "polling"
              ? hasBrowserUrl
                ? t("等待网页端确认授权中…")
                : t("正在验证登录态…")
              : t("开始登录")}
        </Button>
      )}
      {begun && status === "polling" && hasBrowserUrl && (
        <Button onClick={() => void openExternalUrl(targetUrl)}>{t("打开授权网页")}</Button>
      )}
    </div>
    {status === "success" && <span className={styles.success}>{t("账号已保存，模型目录已同步。")}</span>}
    {error && <span className={styles.error} role="alert">{error}</span>}
  </Card>;
}

export function PluginSettingsPanel({ plugin }: { plugin: PluginDescriptor }) {
  const refreshPlugins = useRefreshPlugins();
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [modelProviderId, setModelProviderId] = useState<string | null>(null);
  const [resourceAction, setResourceAction] = useState<{
    resource: PluginResourceDescriptor;
    item: PluginResourceView;
  } | null>(null);
  const [resourceActionResult, setResourceActionResult] = useState<PluginResourceActionResult | null>(null);
  const [resourceActionError, setResourceActionError] = useState<string | null>(null);
  const modelProvider = modelProviderId ? plugin.providers.find((provider) => provider.id === modelProviderId) ?? null : null;

  const run = async (key: string, task: () => Promise<void>) => {
    setBusy(key);
    setError(null);
    try {
      await task();
      await refreshPlugins();
    } catch (cause) {
      setError(errorText(cause));
    } finally {
      setBusy(null);
    }
  };

  const executeResourceAction = async (
    target: { resource: PluginResourceDescriptor; item: PluginResourceView },
    action: PluginResourceAction,
    input: unknown = {},
  ) => {
    const key = `action:${target.item.id}:${action.id}`;
    setBusy(key);
    setResourceActionError(null);
    try {
      const result = await controlApi.pluginsResourceAction(
        plugin.id,
        target.resource.type,
        target.item.id,
        action.id,
        { payload: input },
      );
      setResourceActionResult(result);
      await refreshPlugins();
    } catch (cause) {
      setResourceActionError(errorText(cause));
    } finally {
      setBusy(null);
    }
  };

  const openResourceAction = (resource: PluginResourceDescriptor, item: PluginResourceView, action: PluginResourceAction) => {
    setResourceAction({ resource, item });
    setResourceActionResult(null);
    setResourceActionError(null);
    void executeResourceAction({ resource, item }, action);
  };

  return <div className={styles.panel}>
    {plugin.providers.map((provider) => <ProviderRow
      key={provider.id}
      provider={provider}
      busy={busy !== null}
      syncing={busy === `sync:${provider.id}`}
      onManageModels={() => setModelProviderId(provider.id)}
      onSync={() => void run(`sync:${provider.id}`, async () => {
        await controlApi.pluginsSyncModels(plugin.id, provider.id);
      })}
    />)}
    {plugin.resources.map((resource) => <ResourceList
      key={resource.type}
      resource={resource}
      busy={busy !== null}
      onAction={(item, action) => openResourceAction(resource, item, action)}
      onRefresh={(item) => void run(`refresh:${item.id}`, async () => {
        await controlApi.pluginsRefreshResource(plugin.id, resource.type, item.id);
      })}
      onDelete={(item) => void run(`delete:${item.id}`, async () => {
        await controlApi.pluginsDeleteResource(plugin.id, resource.type, item.id);
      })}
    />)}
    {error && <span className={styles.error} role="alert">{error}</span>}
    {modelProvider && <ModelManagementModal
      provider={modelProvider}
      busy={busy !== null}
      onClose={() => setModelProviderId(null)}
      onSubmit={(enabledByModel) => void run("models", async () => {
        for (const model of modelProvider.models) {
          const enabled = enabledByModel[model.id] ?? model.enabled;
          if (model.enabled !== enabled) await controlApi.pluginsSetModelEnabled(plugin.id, modelProvider.id, { modelId: model.modelId, enabled });
        }
      })}
    />}
    {resourceAction && <ResourceActionModal
      action={resourceAction.resource.actions.find((item) => item.target === "resource") ?? null}
      cardAction={resourceAction.resource.actions.find((item) => item.target === "card") ?? null}
      result={resourceActionResult}
      busy={busy !== null}
      error={resourceActionError}
      onClose={() => setResourceAction(null)}
      onCardAction={(action, card) => void executeResourceAction(resourceAction, action, { cardId: card.id })}
    />}
  </div>;
}

function ProviderRow({ provider, busy, syncing, onManageModels, onSync }: {
  provider: PluginProviderDescriptor;
  busy: boolean;
  syncing: boolean;
  onManageModels: () => void;
  onSync: () => void;
}) {
  const { locale } = useI18n();
  return <Card className={styles.providerRow}>
    <div>
      <strong>{pluginText(provider.displayName, locale)}</strong>
      <span>
        {provider.providerType}
        {" · "}
        {provider.models.length > 0 ? t("{count} 个模型", { count: provider.models.length }) : t("尚未同步模型")}
        {" · "}
        {provider.configured ? t("可调用") : t("未就绪")}
      </span>
    </div>
    {provider.hasModels && <div className={styles.actions}>
      <Button size="small" disabled={busy || provider.models.length === 0} onClick={onManageModels}>{t("模型管理")}</Button>
      <Button size="small" disabled={busy} onClick={onSync}>
        {syncing ? t("正在同步…") : t("同步模型")}
      </Button>
    </div>}
  </Card>;
}

function ModelManagementModal({ provider, busy, onClose, onSubmit }: {
  provider: PluginProviderDescriptor;
  busy: boolean;
  onClose: () => void;
  onSubmit: (enabledByModel: Record<string, boolean>) => void;
}) {
  const { locale } = useI18n();
  const [enabledByModel, setEnabledByModel] = useState<Record<string, boolean>>({});

  useEffect(() => {
    setEnabledByModel(Object.fromEntries(provider.models.map((model) => [model.id, model.enabled])));
  }, [provider.models]);

  const setAll = (enabled: boolean) => {
    setEnabledByModel(Object.fromEntries(provider.models.map((model) => [model.id, enabled])));
  };

  return <Modal
    fullHeight
    open
    title={t("{name} 模型管理", { name: pluginText(provider.displayName, locale) })}
    busy={busy}
    onClose={onClose}
    onSubmit={() => onSubmit(enabledByModel)}
    submitLabel={t("确定")}
  >
    <div className={styles.modelToolbar}>
      <Button size="small" disabled={busy || provider.models.length === 0} onClick={() => setAll(true)}>{t("全选")}</Button>
      <Button size="small" disabled={busy || provider.models.length === 0} onClick={() => setAll(false)}>{t("全不选")}</Button>
    </div>
    <div className={styles.modelTableWrap}>
      <table className={styles.modelTable}>
        <thead><tr><th scope="col">{t("模型名称")}</th><th scope="col">{t("启用")}</th></tr></thead>
        <tbody>
          {provider.models.map((model) => <tr key={model.id}>
            <td><div className={styles.modelName}>
              <strong>{model.displayName}</strong>
              {model.description && <span>{model.description}</span>}
            </div></td>
            <td><Switch
              checked={enabledByModel[model.id] ?? model.enabled}
              disabled={busy}
              label={t("启用 {model}", { model: model.displayName })}
              onChange={(enabled) => setEnabledByModel((current) => ({ ...current, [model.id]: enabled }))}
            /></td>
          </tr>)}
        </tbody>
      </table>
      {provider.models.length === 0 && <span className={styles.empty}>{t("尚未同步模型")}</span>}
    </div>
  </Modal>;
}

function ResourceList({ resource, busy, onAction, onRefresh, onDelete }: {
  resource: PluginResourceDescriptor;
  busy: boolean;
  onAction: (item: PluginResourceView, action: PluginResourceAction) => void;
  onRefresh: (item: PluginResourceView) => void;
  onDelete: (item: PluginResourceView) => void;
}) {
  const { locale } = useI18n();
  const accountDisplayMode = useAccountDisplayMode();
  const [query, setQuery] = useState("");
  const [page, setPage] = useState(1);
  const filtered = useMemo(
    () => resource.resources.filter((item) => item.displayName.toLowerCase().includes(query.trim().toLowerCase())),
    [resource.resources, query],
  );
  const pageCount = Math.max(1, Math.ceil(filtered.length / PAGE_SIZE));
  const visible = filtered.slice((Math.min(page, pageCount) - 1) * PAGE_SIZE, Math.min(page, pageCount) * PAGE_SIZE);
  const modes: { value: AccountDisplayMode; label: string }[] = [
    { value: "partial", label: t("部分打码") },
    { value: "full", label: t("全部显示") },
    { value: "blur", label: t("完全打码") },
  ];

  useEffect(() => setPage(1), [query]);

  return <FormField label={pluginText(resource.displayName, locale)}>
    <div className={styles.resourceSection}>
      {resource.resources.length > 0 && <div className={styles.toolbar}>
        {resource.resources.length > PAGE_SIZE && <TextInput
          aria-label={t("搜索资源")}
          placeholder={t("搜索资源")}
          value={query}
          onChange={(event) => setQuery(event.target.value)}
        />}
        <SegmentedGroup ariaLabel={t("插件账号显示")}>
          {modes.map((option) => <button
            key={option.value}
            type="button"
            aria-pressed={accountDisplayMode === option.value}
            onClick={() => preferences.setAccountDisplayMode(option.value)}
          >
            {option.label}
          </button>)}
        </SegmentedGroup>
      </div>}
      <div className={styles.resourceList}>
        {visible.map((item) => <ResourceRow
          key={item.id}
          item={item}
          accountDisplayMode={accountDisplayMode}
          actions={resource.actions.filter((action) => action.target === "resource")}
          canRefresh={resource.canRefresh}
          disabled={busy}
          onAction={(action) => onAction(item, action)}
          onRefresh={() => onRefresh(item)}
          onDelete={() => onDelete(item)}
        />)}
        {visible.length === 0 && <span className={styles.empty}>{t("还没有资源，请先添加。")}</span>}
      </div>
      {pageCount > 1 && <div className={styles.pagination}>
        <Button size="small" disabled={page <= 1} onClick={() => setPage((current) => current - 1)}>{t("上一页")}</Button>
        <span>{t("第 {page} / {total} 页", { page: Math.min(page, pageCount), total: pageCount })}</span>
        <Button size="small" disabled={page >= pageCount} onClick={() => setPage((current) => current + 1)}>{t("下一页")}</Button>
      </div>}
    </div>
  </FormField>;
}

function ResourceRow({ item, accountDisplayMode, actions, canRefresh, disabled, onAction, onRefresh, onDelete }: {
  item: PluginResourceView;
  accountDisplayMode: AccountDisplayMode;
  actions: PluginResourceAction[];
  canRefresh: boolean;
  disabled: boolean;
  onAction: (action: PluginResourceAction) => void;
  onRefresh: () => void;
  onDelete: () => void;
}) {
  const { locale } = useI18n();
  const displayName = maskAccountDisplay(item.displayName, accountDisplayMode);
  return <Card className={styles.resourceRow}>
    <div>
      <strong className={accountDisplayMode === "blur" ? styles.accountBlur : undefined}>{displayName}</strong>
      {item.description && <span>{maskAccountText(pluginText(item.description, locale), accountDisplayMode)}</span>}
      {item.metrics.map((metric) => <span key={metric.id}>
        {metric.unit === "percent"
          ? t("{label} 剩余 {percent}%", { label: pluginText(metric.label, locale), percent: Math.round(metric.value) })
          : `${pluginText(metric.label, locale)}: ${metric.value}`}
      </span>)}
    </div>
    <div className={styles.actions}>
      <StateBadge state={item.state} />
      {actions.map((action) => <Button key={action.id} size="small" disabled={disabled} onClick={() => onAction(action)}>{pluginText(action.displayName, locale)}</Button>)}
      {canRefresh && <Button size="small" disabled={disabled} onClick={onRefresh}>{t("刷新")}</Button>}
      <Button size="small" disabled={disabled} onClick={onDelete}>{t("删除")}</Button>
    </div>
  </Card>;
}

function ResourceActionModal({ action, cardAction, result, busy, error, onClose, onCardAction }: {
  action: PluginResourceAction | null;
  cardAction: PluginResourceAction | null;
  result: PluginResourceActionResult | null;
  busy: boolean;
  error: string | null;
  onClose: () => void;
  onCardAction: (action: PluginResourceAction, card: PluginResourceActionCard) => void;
}) {
  const { locale } = useI18n();
  const [pendingCard, setPendingCard] = useState<PluginResourceActionCard | null>(null);
  const title = result ? pluginText(result.title, locale) : action ? pluginText(action.displayName, locale) : t("资源详情");
  const cardActions = cardAction ? [cardAction] : [];

  return <>
    <Modal compact open title={title} busy={busy} onClose={onClose} submitLabel={t("关闭")} onSubmit={onClose}>
      <div className={styles.actionBody}>
        {result?.description && <span className={styles.actionDescription}>{pluginText(result.description, locale)}</span>}
        {busy && <span className={styles.empty}>{t("正在加载…")}</span>}
        {error && <span className={styles.error} role="alert">{error}</span>}
        {!busy && !error && result && result.cards.length === 0 && <span className={styles.empty}>{t("没有可用的重置卡。")}</span>}
        {!busy && !error && result && <div className={styles.actionCardList}>
        {result.cards.map((card) => <Card key={card.id} className={styles.actionCard}>
          <div className={styles.actionCardMain}>
            <strong>{pluginText(card.title, locale)}</strong>
            {card.status && <span>{formatActionStatus(card.status, locale)}</span>}
            {card.grantedAtMs !== null && card.grantedAtMs !== undefined && <span>{t("发放时间：{time}", { time: formatActionDate(card.grantedAtMs, locale) })}</span>}
            {card.expiresAtMs !== null && card.expiresAtMs !== undefined && <span>{t("到期时间：{time}", { time: formatActionDate(card.expiresAtMs, locale) })}</span>}
            {card.fields.map((field) => <span key={field.id}>{pluginText(field.label, locale)}: {field.value}</span>)}
          </div>
          {cardActions.length > 0 && <div className={styles.actions}>
            {cardActions.map((cardActionItem) => <Button
              key={cardActionItem.id}
              size="small"
              disabled={busy || card.status !== "available"}
              onClick={() => cardActionItem.destructive ? setPendingCard(card) : onCardAction(cardActionItem, card)}
            >{pluginText(cardActionItem.displayName, locale)}</Button>)}
          </div>}
        </Card>)}
      </div>}
      </div>
    </Modal>
    {pendingCard && cardAction && <ConfirmDialog
      open
      title={t("使用重置卡")}
      busy={busy}
      confirmLabel={t("确认使用")}
      onCancel={() => setPendingCard(null)}
      onConfirm={() => {
        const card = pendingCard;
        setPendingCard(null);
        onCardAction(cardAction, card);
      }}
    >
      <p>{t("使用后会立即消耗这张重置卡，且无法恢复。确定继续吗？")}</p>
      <strong>{pluginText(pendingCard.title, locale)}</strong>
    </ConfirmDialog>}
  </>;
}

function formatActionStatus(status: PluginResourceActionCard["status"], locale: string) {
  const value = typeof status === "string" ? status : pluginText(status, locale);
  switch (value.toLowerCase()) {
    case "available": return t("可用");
    case "redeemed":
    case "used": return t("已使用");
    case "expired": return t("已过期");
    default: return value;
  }
}

function formatActionDate(value: number, locale: string) {
  return new Date(value).toLocaleString(locale);
}

function StateBadge({ state }: { state: PluginResourceView["state"] }) {
  if (state.status === "cooling") {
    return <span className={styles.cooling} title={state.message ?? undefined}>{t("冷却中")}</span>;
  }
  if (state.status === "invalid") {
    return <span className={styles.invalid} title={state.message ?? undefined}>{t("已失效")}</span>;
  }
  return <span className={styles.ready}>{t("可用")}</span>;
}

function errorText(cause: unknown) {
  return cause instanceof Error ? cause.message : String(cause);
}
