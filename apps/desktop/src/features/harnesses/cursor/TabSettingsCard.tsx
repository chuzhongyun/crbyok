import { useEffect, useState } from "react";
import type { TabMode, TabSettings } from "../../../api/generated";
import { useSetTabSettings, useTabSettings } from "../../../api/settings";
import { Button } from "../../../ui/Button";
import { TextInput } from "../../../ui/FormControls";
import { Select } from "../../../ui/Select";
import { TitledCard } from "../../../ui/TitledCard";
import { useMessage } from "../../../ui/message";
import styles from "../HarnessPage.module.scss";

export function TabSettingsCard() {
  const tabQuery = useTabSettings();
  const setTab = useSetTabSettings();
  const message = useMessage();
  const settings = tabQuery.data ?? null;
  const [draft, setDraft] = useState<TabSettings>({ mode: "direct", address: "" });
  const [editing, setEditing] = useState(false);

  useEffect(() => {
    if (settings && !editing) {
      setDraft({ mode: settings.mode, address: settings.address });
    }
  }, [settings?.mode, settings?.address, editing]);

  const edit = () => {
    if (!settings) return;
    setDraft(settings);
    setEditing(true);
  };
  const cancel = () => {
    if (settings) setDraft(settings);
    setEditing(false);
  };
  const save = async () => {
    try {
      if (draft.mode === "custom" && !draft.address.trim()) throw new Error(t("TAB 服务地址不能为空"));
      await setTab.mutateAsync({ ...draft, address: draft.address.trim() });
      setEditing(false);
      message(t("TAB 设置已保存"));
    } catch (cause) {
      message(cause instanceof Error ? cause.message : String(cause));
    }
  };

  const modeLabel = (mode: TabMode) => {
    if (mode === "public") return t("使用公益服务");
    if (mode === "direct") return t("直连");
    return t("自定义");
  };

  const action = editing ? (
    <div className={styles.cardActions}>
      <Button size="small" disabled={setTab.isPending} onClick={cancel}>{t("取消")}</Button>
      <Button variant="primary" size="small" disabled={setTab.isPending} onClick={() => void save()}>
        {setTab.isPending ? t("保存中…") : t("保存")}
      </Button>
    </div>
  ) : (
    <Button size="small" disabled={!settings} onClick={edit}>{t("编辑")}</Button>
  );

  return (
    <TitledCard title={t("TAB 设置")} action={action}>
      <div className={styles.cardBody}>
        <div className={styles.row}>
          <div className={styles.rowLabel}>
            <strong>{t("TAB 选择")}</strong>
            <small>{t("控制 Cursor TAB 相关接口的连接方式。")}</small>
          </div>
          {editing ? (
            <div className={styles.rowControl}>
              <Select
                value={draft.mode}
                ariaLabel={t("TAB 选择")}
                options={[
                  { value: "direct", label: t("直连") },
                  { value: "public", label: t("使用公益服务") },
                  { value: "custom", label: t("自定义") },
                ]}
                onChange={(mode) => setDraft({ ...draft, mode: mode as TabMode })}
              />
            </div>
          ) : (
            <div className={styles.rowValue}>
              <span>{settings ? modeLabel(settings.mode) : t("加载中…")}</span>
            </div>
          )}
        </div>

        {(editing ? draft.mode === "custom" : settings?.mode === "custom") && (
          <div className={styles.row}>
            <div className={styles.rowLabel}>
              <strong>{t("TAB 服务地址")}</strong>
              <small>{t("原接口路径会追加到此服务地址。")}</small>
            </div>
            {editing ? (
              <div className={styles.rowControl}>
                <TextInput
                  value={draft.address}
                  placeholder="https://cr-tab.cznova.com"
                  aria-label={t("TAB 服务地址")}
                  onChange={(event) => setDraft({ ...draft, address: event.target.value })}
                  onKeyDown={(event) => { if (event.key === "Enter") void save(); }}
                />
              </div>
            ) : (
              <div className={styles.rowValue}>
                <code>{settings?.address}</code>
              </div>
            )}
          </div>
        )}
      </div>
    </TitledCard>
  );
}
