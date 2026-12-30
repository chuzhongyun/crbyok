import { useState } from "react";
import { ConfirmDialog } from "../../ui/ConfirmDialog";
import type { HarnessConfigState } from "../../api/generated";

export function useHarnessConfirmation(state: HarnessConfigState | undefined, detail?: string | null) {
  const [pending, setPending] = useState<{ run: () => Promise<void> } | null>(null);
  const guard = (write: boolean, run: () => Promise<void>) => {
    if (write && (state === "conflict" || state === "sync_failed")) {
      setPending({ run });
    } else {
      void run();
    }
  };
  const dialog = <ConfirmDialog open={!!pending} title={t("确认重新接管")} confirmLabel={t("重新接管")}
    onCancel={() => setPending(null)}
    onConfirm={() => { setPending(null); void pending?.run(); }}>
    {detail && <p>{detail}</p>}
    <p>{t("继续会覆盖客户端当前的连接、鉴权和模型配置。其他设置会保留。")}</p>
  </ConfirmDialog>;
  return { guard, dialog };
}
