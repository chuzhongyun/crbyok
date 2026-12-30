import { WebBrowserRequests } from "./WebBrowserRequests";
import { useState } from "react";
import { controlApi, openExternalUrl } from "../../api/client";
import { useWebRemote } from "../../api/remote";
import type { RemoteControlSettings } from "../../api/generated";
import { Button } from "../../ui/Button";
import { ConfirmDialog } from "../../ui/ConfirmDialog";
import { SettingRow } from "../../ui/SettingRow";
import { Switch } from "../../ui/Switch";
import { TitledCard } from "../../ui/TitledCard";
import { useMessage } from "../../ui/message";
import harness from "../harnesses/HarnessPage.module.scss";
import styles from "./RemoteControlPage.module.scss";

import { WebPermissionsDialog } from "./WebPermissionsDialog";
import { WebDevicesCard } from "./WebDevicesCard";

export function WebRemoteCard({
  settings,
}: {
  settings: RemoteControlSettings | null;
}) {
  const { status, action } = useWebRemote();
  const [confirm, setConfirm] = useState<
    "enable" | "reset" | "unbind" | "permissions" | null
  >(null);
  const message = useMessage();
  const data = status.data;
  const busy = action.isPending;
  const direct = settings?.relay_mode === "direct_only";
  const exposed = settings?.exposed_clients?.includes("cursor");
  const enabled = Boolean(data?.enabled);
  const showError = () => message(t("操作失败，请重试"), { duration: 5000 });
  const run = (call: () => Promise<void>) => {
    action.mutate(call, {
      onSuccess: () => setConfirm(null),
      onError: showError,
    });
  };
  const signIn = (start: typeof controlApi.remoteWebLogin) =>
    run(async () => openExternalUrl((await start()).url));
  const binding = data?.binding;
  const canEnable = data?.origin && !direct && exposed;
  const label = settings?.device_name.trim() ?? "";
  return (
    <TitledCard
      title={t("Web 浏览器")}
      action={
        <Switch
          label={t("开启 Web 远控")}
          disabled={
            busy ||
            data?.login === "waiting" ||
            !binding ||
            binding.state === "pending" ||
            (!enabled && !canEnable)
          }
          checked={enabled}
          onChange={(on) =>
            on
              ? setConfirm("enable")
              : run(() =>
                  controlApi.remoteWebSettings({
                    enabled: false,
                    consent: false,
                  }),
                )
          }
        />
      }
    >
      <div className={harness.cardBody}>
        {status.isError && (
          <Button onClick={() => void status.refetch()}>{t("重试")}</Button>
        )}
        <SettingRow
          title={binding?.label ?? label}
          stackOnNarrow
          description={
            data?.origin && (
              <a
                href={data.origin}
                target="_blank"
                rel="noopener noreferrer"
                onClick={(event) => {
                  event.preventDefault();
                  void openExternalUrl(event.currentTarget.href).catch(showError);
                }}
              >
                {data.origin}
              </a>
            )
          }
          control={
            <span className={styles.hint}>
              {enabled
                ? data?.gateway_online
                  ? t("网关在线，电脑已注册")
                  : t("网关离线，重试中")
                : binding?.state === "pending"
                  ? t("绑定未确认，请解绑后重试")
                  : binding
                    ? t("已暂停")
                    : t("未绑定")}
            </span>
          }
        />
        {direct && (
          <span className={styles.hint}>
            {t("仅直连模式下无法使用 Web 中继。")}
          </span>
        )}
        {settings && !exposed && (
          <span className={styles.hint}>{t("请先开放 Cursor 远控。")}</span>
        )}
        {data?.account && (
          <p>
            {t("远控账号")} · {data.account.slice(0, 8)}
          </p>
        )}
        {data?.revocation_pending && (
          <p>{t("本机已停止远控，等待平台确认解绑。")}</p>
        )}
        {data?.login === "reset" && (
          <p>{t("远控身份已重置，请重新绑定并保存新的恢复文件。")}</p>
        )}
        {data?.login === "waiting" && <p>{t("请在系统浏览器中登录")}</p>}
        {data?.login === "failed" && <p>{t("验证未完成，请重新登录")}</p>}
        {data?.login === "confirmed" && (
          <p>
            {data.first_computer
              ? t("请保存恢复文件，登记其他设备时需要它。")
              : t("请使用首次绑定时保存的恢复文件。")}
          </p>
        )}
        {binding && (
          <>
            <span>{t("此权限适用于该账号的所有可信浏览器")}</span>
            <span className={styles.mono}>
              {binding.grant.roots.join(" · ")}
            </span>
            <span>
              {[
                t("只读访问"),
                binding.grant.messages && t("发送消息与控制任务"),
                binding.grant.approvals && t("处理审批"),
                binding.grant.review && t("保留或撤销文件改动"),
              ]
                .filter(Boolean)
                .join(" · ")}
            </span>
          </>
        )}
        {enabled && data && (
          <>
            <SettingRow
              title="Cursor"
              description={t("断开不会停止电脑上的任务。")}
              control={
                data.ready
                  ? t("已就绪")
                  : data.cursor_connected
                    ? t("正在同步…")
                    : t("等待连入")
              }
            />
            <WebBrowserRequests data={data} busy={busy} run={run} />
            <WebDevicesCard
              devices={data.connections}
              busy={busy}
              disconnect={(id) =>
                run(() => controlApi.remoteWebDisconnect({ id }))
              }
            />
          </>
        )}
        <div className={harness.cardActions}>
          {!binding &&
            data?.login !== "waiting" &&
            data?.login !== "confirmed" && (
              <Button
                disabled={!canEnable || busy}
                onClick={() => signIn(controlApi.remoteWebLogin)}
              >
                {t("登录并绑定电脑")}
              </Button>
            )}
          {data?.login === "waiting" || data?.login === "confirmed" ? (
            <Button
              disabled={busy}
              onClick={() => run(() => controlApi.remoteWebCancel())}
            >
              {t("取消")}
            </Button>
          ) : null}
          {(enabled || data?.login === "confirmed") && (
            <Button
              disabled={busy}
              onClick={() => setConfirm(binding ? "permissions" : "enable")}
            >
              {binding ? t("设置 Web 权限") : t("确认账号并绑定")}
            </Button>
          )}
          {!!data?.connections.length && (
            <Button
              disabled={busy}
              onClick={() => run(() => controlApi.remoteWebDisconnectAll())}
            >
              {t("断开全部浏览器")}
            </Button>
          )}
          {binding?.state === "paused" &&
            canEnable &&
            data?.login !== "waiting" && (
              <Button
                variant="danger"
                disabled={busy}
                onClick={() => setConfirm("reset")}
              >
                {t("重置远控身份")}
              </Button>
            )}
          {binding && (
            <Button
              variant="danger"
              disabled={busy}
              onClick={() => setConfirm("unbind")}
            >
              {t("解绑电脑")}
            </Button>
          )}
        </div>
      </div>
      {confirm === "reset" && (
        <ConfirmDialog
          open
          busy={busy}
          title={t("重置远控身份")}
          confirmLabel={t("验证并重置")}
          onCancel={() => setConfirm(null)}
          onConfirm={() => signIn(controlApi.remoteWebReset)}
        >
          {t(
            "仅在恢复文件丢失或账号被冻结时使用。完成登录验证后，将移除所有电脑和网页授权。手机保持不变。",
          )}
        </ConfirmDialog>
      )}
      {confirm === "permissions" && data && (
        <WebPermissionsDialog
          busy={busy}
          workspaces={data.workspaces}
          initial={binding?.grant}
          computerName={binding ? undefined : label}
          decide={(grant, name) =>
            grant
              ? run(() =>
                  binding
                    ? controlApi.remoteWebPolicy({
                        binding_id: binding.id,
                        expected_version: binding.policy_version,
                        grant,
                      })
                    : controlApi.remoteWebBind({
                        label: name ?? label,
                        consent: true,
                        grant,
                      }),
                )
              : setConfirm(null)
          }
        />
      )}
      {(confirm === "enable" || confirm === "unbind") && (
        <ConfirmDialog
          open
          busy={busy}
          title={
            confirm === "enable" ? t("允许使用 Web 中继？") : t("解绑电脑")
          }
          confirmLabel={confirm === "enable" ? t("同意并开启") : t("确认")}
          onCancel={() => setConfirm(null)}
          onConfirm={() =>
            confirm === "unbind"
              ? run(() => controlApi.remoteWebUnbind())
              : binding
                ? run(() =>
                    controlApi.remoteWebSettings({
                      enabled: true,
                      consent: true,
                    }),
                  )
                : setConfirm("permissions")
          }
        >
          {confirm === "enable" ? (
            <>
              <p>{t("独立中继消耗流量，可见 IP、连接时间和流量大小。")}</p>
              <p className={styles.mono}>{data?.origin}</p>
              {settings?.relay_mode === "custom" && (
                <p>{t("手机保留自定义中继，Web 单独连接。")}</p>
              )}
            </>
          ) : (
            t("断开所有网页连接，重新绑定需在本机确认。手机保持不变。")
          )}
        </ConfirmDialog>
      )}
    </TitledCard>
  );
}
