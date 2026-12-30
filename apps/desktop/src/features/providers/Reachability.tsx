import { useMutation } from "@tanstack/react-query";
import { controlApi } from "../../api/client";
import { Button } from "../../ui/Button";
import styles from "./ProvidersPage.module.scss";

export function Reachability({ id, dirty }: { id: string; dirty: boolean }) {
  const check = useMutation({ mutationFn: () => controlApi.providersReachability(id) });
  const result = check.data;
  return <div className={styles.probe}>
    <Button size="small" disabled={dirty || check.isPending} onClick={() => check.mutate()}>
      {check.isPending ? t("检测中…") : t("检测地址")}
    </Button>
    <small role="status">
      {dirty ? t("保存后可检测新地址")
        : check.isError ? t("地址检测失败")
        : result?.http_status ? t("地址可达 · HTTP {status} · {ms} ms，未验证密钥", { status: result.http_status, ms: result.duration_ms })
        : result ? result.timed_out ? t("连接超时") : t("地址不可达")
        : t("不发送密钥，不调用模型")}
    </small>
  </div>;
}
