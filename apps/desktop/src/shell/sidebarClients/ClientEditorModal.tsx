import { useEffect, useState } from "react";
import type { SidebarClientItem, SidebarClientsSettings } from "../../api/generated";
import { useDetectHarnesses } from "../../api/harness";
import { sameLayout, useSaveSidebarClients } from "../../api/sidebarClients";
import { useHarnessClientList } from "../../shared/harnessClients";
import { Button } from "../../ui/Button";
import { Modal } from "../../ui/Modal";
import { ClientChoices } from "./ClientChoices";
import { allVisible, suggestedLayout, type ClientStatuses } from "./model";
import styles from "./ClientChoices.module.scss";

export function ClientEditorModal({
  settings,
  statuses,
  readOnly = false,
  onDismiss,
  onSaved,
  onManage,
}: {
  settings: SidebarClientsSettings;
  statuses: ClientStatuses;
  readOnly?: boolean;
  onDismiss: () => void;
  onSaved: () => void;
  onManage: (path: string) => void;
}) {
  const clients = useHarnessClientList();
  const [original] = useState(settings);
  const [draft, setDraft] = useState<SidebarClientItem[] | null>(() => (settings.pending ? null : settings.items));
  const [confirmation, setConfirmation] = useState("");
  const [timedOut, setTimedOut] = useState(false);
  const detect = useDetectHarnesses();
  const save = useSaveSidebarClients();
  const waiting = Object.values(statuses).some((status) => status.detection === "checking");
  useEffect(() => {
    if (draft !== null) return;
    const timer = window.setTimeout(() => setTimedOut(true), 2000);
    return () => window.clearTimeout(timer);
  }, [draft]);
  useEffect(() => {
    if (!draft && (!waiting || timedOut)) setDraft(suggestedLayout(statuses));
  }, [statuses, draft, waiting, timedOut]);

  const items = draft ?? original.items;
  const empty = items.every((item) => !item.visible);
  const stale = !sameLayout(original.items, settings.items) || original.pending !== settings.pending;
  const warnings = clients.flatMap(({ id, sidebarLabel }) => {
    if (
      !original.items.some((x) => x.client === id && x.visible) ||
      !items.some((x) => x.client === id && !x.visible)
    )
      return [];
    const status = statuses[id];
    if (status.detection === "failed" || status.detection === "checking") {
      return [t("无法确认 {client} 的接管状态。", { client: sidebarLabel })];
    }
    if (status.taken) return [t("{client} 仍在接管中。", { client: sidebarLabel })];
    return status.attention ? [t("请检查 {client} 的接管状态。", { client: sidebarLabel })] : [];
  });
  const warning = warnings.join(" ");
  const confirmHide = Boolean(warning && confirmation === warning);

  const change = (next: SidebarClientItem[]) => {
    setDraft(next);
    setConfirmation("");
    save.reset();
  };

  return (
    <Modal
      open
      compact
      title={t("编辑客户端")}
      busy={save.isPending && !readOnly}
      closeLabel={t("取消")}
      submitDisabled={readOnly || stale || !draft}
      submitLabel={confirmHide ? t("仍然隐藏") : t("保存")}
      onClose={onDismiss}
      onSubmit={() => {
        if (warning && !confirmHide) {
          setConfirmation(warning);
          return;
        }
        save.mutate(items, { onSuccess: onSaved });
      }}
    >
      <div className={styles.body}>
        <div className={styles.hint}>{t("勾选要显示的软件，拖动或使用上下按钮调整顺序。")}</div>
        <ClientChoices
          items={items}
          statuses={statuses}
          disabled={readOnly || save.isPending}
          onChange={change}
          onManage={onManage}
        />
        <div className={styles.actions}>
          <Button
            variant="link"
            disabled={readOnly || save.isPending || detect.isPending}
            onClick={() => {
              if (!draft) setDraft(items);
              detect.mutate();
            }}
          >
            {detect.isPending ? t("正在检测") : t("重新检测")}
          </Button>
          <Button variant="link" disabled={readOnly || save.isPending} onClick={() => change(allVisible())}>
            {t("恢复默认")}
          </Button>
        </div>
        {empty && <div className={styles.hint}>{t("仅显示通用功能，稍后可添加客户端。")}</div>}
        {confirmHide && (
          <div role="alert" className={styles.warning}>
            {warning} {t("隐藏入口不会停止接管。")}
          </div>
        )}
        {stale && !save.isPending && <div role="alert">{t("侧边栏已更新，请关闭后重新编辑。")}</div>}
        {save.isError && (
          <div role="alert" className={styles.warning}>
            {t("未能保存侧边栏，请重试。")}
          </div>
        )}
      </div>
    </Modal>
  );
}
