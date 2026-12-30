import { useState, useEffect } from "react";
import type { WebAccountStatus, WebBrowserRequest } from "../../api/generated";
import { controlApi } from "../../api/client";
import { Button } from "../../ui/Button";
import { FormField, TextInput } from "../../ui/FormControls";
import { SettingRow } from "../../ui/SettingRow";
import { ConfirmDialog } from "../../ui/ConfirmDialog";
import styles from "./RemoteControlPage.module.scss";

type Run = (call: () => Promise<void>) => void;

function Approval({
  row,
  busy,
  run,
}: {
  row: WebBrowserRequest;
  busy: boolean;
  run: Run;
}) {
  const [value, setValue] = useState("");
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 500);
    const clear = () => setValue("");
    document.addEventListener("visibilitychange", clear);
    window.addEventListener("blur", clear);
    return () => {
      clearInterval(timer);
      document.removeEventListener("visibilitychange", clear);
      window.removeEventListener("blur", clear);
    };
  }, []);
  if (row.expires_ms <= now) return null;
  const decide = (approve: boolean) => {
    if (
      document.hidden ||
      Date.now() >= row.expires_ms ||
      (approve && (!document.hasFocus() || value !== row.code))
    )
      return;
    const { id, generation, code } = row;
    setValue("");
    run(() => controlApi.remoteWebDecide({ id, generation, code, approve }));
  };
  return (
    <div className={styles.stack}>
      <strong>
        {t("浏览器申请访问此电脑")} · <bdi>{row.name}</bdi> ·{" "}
        {Math.ceil((row.expires_ms - now) / 1000)} s
      </strong>
      <span>
        {t("名称由申请方提供。只允许自己发起的申请，权限和工作区见上方。")}
      </span>
      <FormField label={t("输入浏览器上的六位核对码")}>
        <TextInput
          value={value}
          maxLength={6}
          inputMode="numeric"
          autoComplete="off"
          onChange={(e) => setValue(e.target.value.replace(/\D/g, ""))}
        />
      </FormField>
      <Button disabled={busy} onClick={() => decide(false)}>
        {t("拒绝")}
      </Button>
      <Button
        disabled={busy || value !== row.code}
        onClick={() => decide(true)}
      >
        {t("仅允许此电脑")}
      </Button>
    </div>
  );
}
export function WebBrowserRequests({
  data,
  busy,
  run,
}: {
  data: WebAccountStatus;
  busy: boolean;
  run: Run;
}) {
  const [id, setId] = useState("");
  const grant = data.browser_grants.find((g) => g.id === id);
  if (!data.gateway_online || !data.binding) return null;
  return (
    <>
      {!!data.browser_requests.length && (
        <span>
          {data.binding.label} · {data.binding.id.slice(0, 8)}
        </span>
      )}
      {data.browser_requests.map((row) => (
        <Approval key={row.id} row={row} busy={busy} run={run} />
      ))}
      {data.browser_grants.map((g) => (
        <SettingRow
          key={g.id}
          title={<bdi>{g.name}</bdi>}
          description={t("仅此电脑授权") + " · " + g.id.slice(0, 8)}
          control={
            <Button disabled={busy} onClick={() => setId(g.id)}>
              {t("撤销授权")}
            </Button>
          }
        />
      ))}
      {grant && (
        <ConfirmDialog
          open
          title={t("撤销授权")}
          busy={busy}
          onCancel={() => setId("")}
          onConfirm={() => {
            setId("");
            run(() => controlApi.remoteWebRevokeGrant({ id }));
          }}
        >
          <bdi>{grant.name}</bdi> ·{" "}
          {t("该浏览器将断开，再次访问此电脑需要重新申请。")}
        </ConfirmDialog>
      )}
    </>
  );
}
