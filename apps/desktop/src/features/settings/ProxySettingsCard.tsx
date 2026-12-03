import type { ProxyMode, ProxySettings } from "../../api/generated";
import { Button } from "../../ui/Button";
import { Checkbox } from "../../ui/Checkbox";
import { TextInput } from "../../ui/FormControls";
import { Select } from "../../ui/Select";
import { TitledCard } from "../../ui/TitledCard";
import styles from "./ProxySettingsCard.module.scss";

export interface ProxyDraft {
  mode: ProxyMode;
  address: string;
  auth_enabled: boolean;
  username: string;
  password: string;
  clear_password: boolean;
}

export function ProxySettingsCard({
  settings,
  draft,
  editing,
  saving,
  onDraftChange,
  onEdit,
  onCancel,
  onSave,
}: {
  settings: ProxySettings | null;
  draft: ProxyDraft;
  editing: boolean;
  saving: boolean;
  onDraftChange: (draft: ProxyDraft) => void;
  onEdit: () => void;
  onCancel: () => void;
  onSave: () => void;
}) {
  const custom = draft.mode === "custom";
  const modeLabel = (mode: ProxyMode) => mode === "default" ? t("默认") : t("自定义");
  const action = editing ? (
    <div className={styles.actionGroup}>
      <Button size="small" disabled={saving} onClick={onCancel}>{t("取消")}</Button>
      <Button variant="primary" size="small" disabled={saving} onClick={onSave}>{saving ? t("保存中…") : t("保存")}</Button>
    </div>
  ) : (
    <button type="button" className={styles.headerAction} disabled={!settings} onClick={onEdit}>
      {t("编辑")}
    </button>
  );

  return <TitledCard title={t("代理设置")} action={action}>
    <div className={styles.content}>
      {editing ? <>
        <div className={styles.row}>
          <strong>{t("代理方式")}</strong>
          <div className={styles.control}><Select ariaLabel={t("代理方式")} value={draft.mode} options={[{ value: "default", label: t("默认") }, { value: "custom", label: t("自定义") }]} onChange={(mode) => onDraftChange({ ...draft, mode: mode as ProxyMode })} /></div>
        </div>
        {custom && <div className={styles.customFields}>
          <div className={styles.row}>
            <strong>{t("代理地址")}</strong>
            <div className={styles.control}><TextInput value={draft.address} placeholder="http://127.0.0.1:7890" onChange={(event) => onDraftChange({ ...draft, address: event.target.value })} /></div>
          </div>
          <div className={styles.row}>
            <strong>{t("认证")}</strong>
            <Checkbox checked={draft.auth_enabled} label={t("代理需要认证")} onChange={(auth_enabled) => onDraftChange({ ...draft, auth_enabled })} />
          </div>
          {draft.auth_enabled && <div className={styles.customFields}>
            <div className={styles.row}>
              <strong>{t("用户名")}</strong>
              <div className={styles.control}><TextInput value={draft.username} autoComplete="off" onChange={(event) => onDraftChange({ ...draft, username: event.target.value })} /></div>
            </div>
            <div className={styles.row}>
              <strong>{t("密码")}</strong>
              <div className={styles.control}>
                <TextInput
                  type="password"
                  value={draft.password}
                  autoComplete="new-password"
                  placeholder={settings?.has_secret ? t("留空表示保留当前密码") : ""}
                  onChange={(event) => onDraftChange({ ...draft, password: event.target.value, clear_password: false })}
                />
              </div>
            </div>
            {settings?.has_secret && <div className={styles.row}>
              <span />
              <Checkbox
                checked={draft.clear_password}
                label={t("清除已保存的密码")}
                onChange={(clear_password) => onDraftChange({ ...draft, clear_password, password: clear_password ? "" : draft.password })}
              />
            </div>}
          </div>}
        </div>}
      </> : <>
        <div className={styles.row}><strong>{t("代理方式")}</strong><span className={styles.value}>{settings ? modeLabel(settings.mode) : t("加载中…")}</span></div>
        {settings?.mode === "custom" && <div className={styles.customFields}>
          <div className={styles.row}><strong>{t("代理地址")}</strong><span className={styles.value}>{settings.address}</span></div>
          <div className={styles.row}><strong>{t("认证")}</strong><span className={styles.value}>{settings.auth_enabled ? t("已启用") : t("未启用")}</span></div>
          {settings.auth_enabled && <>
            <div className={styles.row}><strong>{t("用户名")}</strong><span className={styles.value}>{settings.username || "—"}</span></div>
            <div className={styles.row}><strong>{t("密码")}</strong><span className={styles.value}>{settings.has_secret ? t("已设置") : t("未设置")}</span></div>
          </>}
        </div>}
      </>}
    </div>
  </TitledCard>;
}
