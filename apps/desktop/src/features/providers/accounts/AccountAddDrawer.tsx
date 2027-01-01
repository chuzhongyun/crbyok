import { useEffect, useRef, useState } from "react";
import { controlApi, copyTextToClipboard, openExternalUrl } from "../../../api/client";
import type {
  PluginAddMethod,
  PluginOAuthBegin,
  PluginResourceDescriptor,
} from "../../../api/generated";
import {
  importPluginResources,
  pluginText,
  submitPluginForm,
  useRefreshPlugin,
} from "../../../api/plugins";
import { useAccountDisplayMode } from "../../../app/preferences";
import { maskAccountDisplay } from "../../../ui/accountMask";
import { useI18n } from "../../../i18n/store";
import { Button } from "../../../ui/Button";
import { Card } from "../../../ui/Card";
import { FormField, SecretTextInput, TextInput } from "../../../ui/FormControls";
import { Select } from "../../../ui/Select";
import { useMessage } from "../../../ui/message";
import styles from "./AccountPool.module.scss";

export function AccountAddDrawer({
  pluginId,
  loginBrowser,
  resource,
  onClose,
}: {
  pluginId: string;
  loginBrowser?: string | null;
  resource: PluginResourceDescriptor;
  onClose: () => void;
}) {
  const { locale } = useI18n();
  return (
    <div className={styles.drawer}>
      <div className={styles.drawerHeader}>
        <strong>{t("添加 {name}", { name: pluginText(resource.displayName, locale) })}</strong>
        <Button size="small" onClick={onClose}>{t("收起")}</Button>
      </div>
      {resource.add.map((method) =>
        method.type === "form"
          ? (
            <FormMethodCard
              key={method.id}
              pluginId={pluginId}
              resourceType={resource.type}
              method={method}
              onConfigured={onClose}
            />
          )
          : (
            <OAuthMethodCard
              key={method.id}
              pluginId={pluginId}
              loginBrowser={loginBrowser}
              registrations={pluginId === "dev.crbyok.codex-plan" ? resource.resources : undefined}
              resourceType={resource.type}
              method={method}
              onConfigured={onClose}
            />
          ),
      )}
      {resource.import && (
        <CredentialImportCard
          pluginId={pluginId}
          resource={resource}
          onConfigured={onClose}
        />
      )}
    </div>
  );
}

function FormMethodCard({
  pluginId,
  resourceType,
  method,
  onConfigured,
}: {
  pluginId: string;
  resourceType: string;
  method: PluginAddMethod;
  onConfigured: () => void;
}) {
  const { locale } = useI18n();
  const refreshPlugin = useRefreshPlugin();
  const message = useMessage();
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

  const missingRequired = fields.some(
    (field) => field.required && !(values[field.key] ?? "").trim(),
  );

  const handleSubmit = async () => {
    if (busy || missingRequired) return;
    setBusy(true);
    setError(null);
    try {
      const result = await submitPluginForm(pluginId, resourceType, method.id, values);
      await refreshPlugin(pluginId, { includeCatalog: true });
      if (result.modelSyncError) {
        setError(t("账号已保存，但同步模型失败：{error}", { error: result.modelSyncError }));
        return;
      }
      message(t("账号已保存，模型目录已同步。"));
      onConfigured();
    } catch (cause) {
      setError(errorText(cause));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Card className={styles.methodCard}>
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
        return (
          <FormField key={field.key} label={field.required ? `${label} *` : label}>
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
          </FormField>
        );
      })}
      <div className={styles.actions}>
        <Button size="small" variant="primary" disabled={busy || missingRequired} onClick={() => void handleSubmit()}>
          {busy ? t("正在保存…") : t("保存账号")}
        </Button>
      </div>
      {error && <span className={styles.error} role="alert">{error}</span>}
    </Card>
  );
}

function CredentialImportCard({
  pluginId,
  resource,
  onConfigured,
}: {
  pluginId: string;
  resource: PluginResourceDescriptor;
  onConfigured: () => void;
}) {
  const { locale } = useI18n();
  const refreshPlugin = useRefreshPlugin();
  const message = useMessage();
  const fileInput = useRef<HTMLInputElement>(null);
  const [credentialText, setCredentialText] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const importSpec = resource.import!;

  const submitEntries = async (entries: { name: string; content: string }[]) => {
    setBusy(true);
    setError(null);
    try {
      const result = await importPluginResources(pluginId, resource.type, entries);
      await refreshPlugin(pluginId, { includeCatalog: true });
      if (result.modelSyncError) {
        setError(t("账号已保存，但同步模型失败：{error}", { error: result.modelSyncError }));
        return;
      }
      setCredentialText("");
      message(t("导入完成：新增 {added}，更新 {updated}", { added: result.added, updated: result.updated }));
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

  return (
    <Card className={styles.methodCard}>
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
        <Button size="small" variant="primary" disabled={busy || !credentialText.trim()} onClick={handleSaveText}>
          {busy ? t("正在导入…") : t("保存凭证")}
        </Button>
        <Button size="small" disabled={busy} onClick={() => fileInput.current?.click()}>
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
      {error && <span className={styles.error} role="alert">{error}</span>}
    </Card>
  );
}

function OAuthMethodCard({
  pluginId,
  loginBrowser,
  registrations,
  resourceType,
  method,
  onConfigured,
}: {
  pluginId: string;
  loginBrowser?: string | null;
  registrations?: PluginResourceDescriptor["resources"];
  resourceType: string;
  method: PluginAddMethod;
  onConfigured: () => void;
}) {
  const displayMode = useAccountDisplayMode();
  const { locale } = useI18n();
  const refreshPlugin = useRefreshPlugin();
  const message = useMessage();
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

  useEffect(() => () => {
    stopped.current = true;
  }, []);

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
          await refreshPlugin(pluginId, { includeCatalog: true });
          if (result.modelSyncError) {
            setStatus("error");
            setError(registrations ? result.modelSyncError : t("账号已保存，但同步模型失败：{error}", { error: result.modelSyncError }));
            return;
          }
          setStatus("success");
          message(registrations ? t("ChatGPT 授权已保存。") : t("账号已保存，模型目录已同步。"));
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
  }, [begun, message, onConfigured, pluginId, refreshPlugin, status]);

  const configuredBrowser = (loginBrowser ?? "").trim();
  const skipAutoOpenBrowser = configuredBrowser.toLowerCase() === "none";

  const openLoginUrl = async (url: string, manual = false) => {
    if (!/^https?:\/\//i.test(url)) return;
    if (!manual && skipAutoOpenBrowser) return;
    if (configuredBrowser && !skipAutoOpenBrowser) {
      await controlApi.pluginsOpenUrl(pluginId, { url });
      return;
    }
    await openExternalUrl(url);
  };

  const start = async () => {
    if (missingRequired || status === "starting" || status === "polling" || status === "submitting") return;
    setStatus("starting");
    setError(null);
    setVerifyCode("");
    try {
      const next = await controlApi.pluginsOAuthBegin(pluginId, resourceType, method.id, { values });
      setBegun(next);
      const nextUrl = (next.verificationUrlComplete || next.verificationUrl || "").trim();
      if (next.userCode) await copyTextToClipboard(next.userCode).catch(() => undefined);
      await openLoginUrl(nextUrl, false);
      setStatus(next.inputMode === "code" ? "code" : "polling");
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
        await refreshPlugin(pluginId, { includeCatalog: true });
        if (result.modelSyncError) {
          setStatus("code");
          setError(registrations ? result.modelSyncError : t("账号已保存，但同步模型失败：{error}", { error: result.modelSyncError }));
          return;
        }
        setStatus("success");
        message(registrations ? t("ChatGPT 授权已保存。") : t("账号已保存，模型目录已同步。"));
        onConfigured();
        return;
      }
      setStatus("code");
      setError(
        result.status === "pending"
          ? t("等待验证中，请重试。")
          : (result.message || t("验证失败，请检查后重试。")),
      );
    } catch (cause) {
      setStatus("code");
      setError(errorText(cause));
    }
  };

  const userCode = begun?.userCode;
  const busyInputs = status === "starting" || status === "polling" || status === "submitting";
  return (
    <Card className={styles.methodCard}>
      {!registrations && <strong>{pluginText(method.displayName, locale)}</strong>}
      {registrations && registrations.length > 0 && (
        <FormField label={t("ChatGPT 授权账号")}>
          <Select
            ariaLabel={t("ChatGPT 授权账号")}
            value={values.resourceId ?? ""}
            disabled={busyInputs}
            options={[
              { value: "", label: t("授权新账号或工作区") },
              ...registrations.map((record) => ({
                value: record.id,
                label: maskAccountDisplay(record.displayName, displayMode),
              })),
            ]}
            onChange={(resourceId) => setValues({ resourceId })}
          />
        </FormField>
      )}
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
        return (
          <FormField key={field.key} label={field.required ? `${label} *` : label}>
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
          </FormField>
        );
      })}
      {begun?.instructions && (status === "polling" || status === "code" || status === "submitting") && (
        <span>{begun.instructions}</span>
      )}
      {userCode && status === "polling" && (
        <div className={styles.deviceCode}>
          <small>{t("设备验证码")}</small>
          <button type="button" onClick={() => void copyCode(userCode)}>{userCode}</button>
          <button type="button" className={styles.copy} onClick={() => void copyCode(userCode)}>
            {copied ? t("已复制") : t("复制")}
          </button>
        </div>
      )}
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
              size="small"
              variant="primary"
              disabled={status === "submitting" || !verifyCode.trim()}
              onClick={() => void submitVerifyCode()}
            >
              {status === "submitting" ? t("正在验证…") : t("提交验证")}
            </Button>
            <Button
              size="small"
              disabled={status === "submitting" || missingRequired}
              onClick={() => void start()}
            >
              {t("重新获取")}
            </Button>
          </>
        ) : (
          <Button
            size="small"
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
                : registrations ? pluginText(method.displayName, locale) : t("开始登录")}
          </Button>
        )}
        {begun && status === "polling" && hasBrowserUrl && (
          <Button
            size="small"
            onClick={() => void openLoginUrl(targetUrl, true).catch((cause) => message(errorText(cause), { duration: 5000 }))}
          >
            {t("打开授权网页")}
          </Button>
        )}
      </div>
      {begun && status === "polling" && hasBrowserUrl && skipAutoOpenBrowser && (
        <span className={styles.hint}>{t("已设为不自动打开浏览器，可等待插件隔离窗口弹出或手动点击「打开授权网页」。")}</span>
      )}
      {error && <span className={styles.error} role="alert">{error}</span>}
    </Card>
  );
}

function errorText(cause: unknown) {
  return cause instanceof Error ? cause.message : String(cause);
}
