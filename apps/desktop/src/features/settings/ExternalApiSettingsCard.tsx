import {useDraftGuard} from "../../routes/useDestination";
import { PendingContent } from "../../shell/RoutePlaceholder";
import { useState } from "react";
import type { CredentialMutation } from "../../api/generated";
import { useExternalApiSettings, useSetExternalApiSettings } from "../../api/settings";
import { Button } from "../../ui/Button";
import { Checkbox } from "../../ui/Checkbox";
import { FormField, SecretTextInput, TextInput } from "../../ui/FormControls";
import { Switch } from "../../ui/Switch";
import { TitledCard } from "../../ui/TitledCard";
import { useMessage } from "../../ui/message";
import styles from "./ExternalApiSettingsCard.module.scss";

export function ExternalApiSettingsCard({ servicePort }: { servicePort: number }) {
  const message = useMessage();
  const query = useExternalApiSettings();
  const update = useSetExternalApiSettings();
  const saved = query.data ?? null;
  const [enabledDraft, setEnabled] = useState<boolean>();
  const enabled = enabledDraft ?? saved?.enabled ?? false;
  const [bodySizeDraft, setBodySizeDraft] = useState<number>();
  const bodySize = bodySizeDraft ?? saved?.max_body_size_mib ?? 64;
  const [apiKeyDraft, setApiKeyDraft] = useState("");
  const [clearSecret, setClearSecret] = useState(false);

  const save = async () => {
    try {
      const trimmed = apiKeyDraft.trim();
      const credential: CredentialMutation = clearSecret
        ? { action: "clear" }
        : trimmed
          ? { action: "replace", value: trimmed }
          : { action: "keep" };
      await update.mutateAsync({ enabled, max_body_size_mib: bodySize, credential });
      setEnabled(undefined);
      setApiKeyDraft("");
      setClearSecret(false);
      message(t("外部 API 设置已保存"));
    } catch (cause) {
      message(cause instanceof Error ? cause.message : String(cause));
    }
  };

  const address = `http://127.0.0.1:${servicePort}/byok/v1`;
  const saving = update.isPending;
  const changed = Boolean(saved && (saved.enabled !== enabled || saved.max_body_size_mib !== bodySize || apiKeyDraft.trim().length > 0 || clearSecret));

  useDraftGuard(changed);
  if (!query.data) return <PendingContent retry={query.isError ? () => void query.refetch() : undefined} />;

  return <TitledCard title={t("外部 API")} action={<Button size="small" variant="primary" disabled={!changed || saving} onClick={() => void save()}>
    {saving ? t("保存中…") : t("保存")}
  </Button>}>
    <div className={styles.content}>
      <div className={styles.row}>
        <div className={styles.description}>
          <strong>{t("开启外部 API")}</strong>
          <small>{t("允许本机应用使用密钥调用已配置的模型，包括插件模型。")}</small>
        </div>
        <Switch label={t("开启外部 API")} checked={enabled} disabled={!saved || saving}
          onChange={setEnabled} />
      </div>
      <FormField
        label={t("API 密钥")}
        hint={saved?.has_secret
          ? t("已保存密钥（仅存于系统凭据库，不再回显）；留空保持不变，输入新值可替换。")
          : t("开启后，所有外部请求都必须提供此密钥。")}
      >
        <SecretTextInput
          value={apiKeyDraft}
          placeholder={saved?.has_secret ? t("留空保持现有密钥") : ""}
          autoComplete="new-password"
          disabled={!saved || saving || clearSecret}
          onChange={(event) => setApiKeyDraft(event.target.value)}
        />
      </FormField>
      <FormField
        label={t("最大请求体大小（MiB）")}
        hint={t("范围为 1–512 MiB，仅限制本机网关接收的请求大小，不代表模型上下文上限。")}
      >
        <TextInput
          type="number"
          min={1}
          max={512}
          step={1}
          value={bodySize}
          disabled={!saved || saving}
          onChange={(event) => setBodySizeDraft(Math.min(512, Math.max(1, Number(event.target.value) || 1)))}
        />
      </FormField>
      {saved?.has_secret && <Checkbox
        checked={clearSecret}
        disabled={saving}
        label={t("清除已保存的外部 API 密钥")}
        onChange={(checked) => {
          setClearSecret(checked);
          if (checked) {
            setApiKeyDraft("");
            setEnabled(false);
          }
        }}
      />}
      <div className={styles.address}>
        <strong>{t("基础地址")}</strong>
        <code>{address}</code>
      </div>
    </div>
  </TitledCard>;
}
