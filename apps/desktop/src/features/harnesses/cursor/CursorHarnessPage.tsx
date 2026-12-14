import { useEffect, useState } from "react";
import { useNavigate } from "react-router-dom";
import { useCursorDisplayName } from "../../../app/preferences";
import { copyTextToClipboard } from "../../../api/client";
import {
  useCursorHarness,
  useInitializeCursorCa,
  useInstallLinuxCaTrust,
  useRestartCursor,
  useSetCursorEnabled,
} from "../../../api/harness";
import { useModelCatalog } from "../../../api/models";
import { useRefreshAll } from "../../../api/overview";
import { usePlugins } from "../../../api/plugins";
import { PageActions } from "../../../shell/PageActions";
import { PageContent } from "../../../shell/layout/PageContent";
import { Button } from "../../../ui/Button";
import { ConfirmDialog } from "../../../ui/ConfirmDialog";
import { Switch } from "../../../ui/Switch";
import { Tabs, type TabItem } from "../../../ui/Tabs";
import { TitledCard } from "../../../ui/TitledCard";
import { TooltipTrigger } from "../../../ui/TooltipTrigger";
import { useMessage } from "../../../ui/message";
import { CursorCaGate, CursorCaProvider } from "./CursorCaGate";
import styles from "../HarnessPage.module.scss";
import { CommitSettingsCard } from "./CommitSettingsCard";
import { CursorAutoUpdateRow } from "./CursorAutoUpdateRow";
import { CursorCaCard } from "./CursorCaCard";
import { CursorErrorSettingsCard } from "./CursorErrorSettingsCard";
import { CursorSelfTestDialog } from "./CursorSelfTestDialog";
import { CursorStoragePanel } from "./CursorStoragePanel";
import { TabSettingsCard } from "./TabSettingsCard";

function errorText(cause: unknown) {
  return cause instanceof Error ? cause.message : String(cause);
}

export function CursorHarnessPage() {
  const harnessQuery = useCursorHarness();
  const initializeCaRequest = useInitializeCursorCa();
  const installTrustRequest = useInstallLinuxCaTrust();
  const setCursorEnabledRequest = useSetCursorEnabled();
  const restartCursorRequest = useRestartCursor();
  const { models } = useModelCatalog();
  const { data: plugins = [] } = usePlugins();
  const refreshAll = useRefreshAll();
  const navigate = useNavigate();
  const cursorDisplayName = useCursorDisplayName();
  const message = useMessage();

  const cursorHarness = harnessQuery.data ?? null;
  const cursorBusy =
    initializeCaRequest.isPending || installTrustRequest.isPending || setCursorEnabledRequest.isPending;

  const [selfTestOpen, setSelfTestOpen] = useState(false);
  const [caCommand, setCaCommand] = useState<string | null>(null);
  const [caCopied, setCaCopied] = useState(false);
  const [waitingForCaRefresh, setWaitingForCaRefresh] = useState(false);
  const [installingUserTrust, setInstallingUserTrust] = useState(false);
  const [confirmDisableTakeover, setConfirmDisableTakeover] = useState(false);
  const [restartPrompt, setRestartPrompt] = useState<"enabled" | "disabled" | null>(null);

  const caReady = cursorHarness?.ca === "ready";
  const cursorTakenOver = cursorHarness?.settings_applied ?? false;
  const takeoverTransition =
    cursorHarness?.integration === "enabling" || cursorHarness?.integration === "disabling";
  const takeoverLabel = cursorHarness?.integration === "enabling"
    ? t("正在开启接管…")
    : cursorHarness?.integration === "disabling"
      ? t("正在关闭接管…")
      : cursorTakenOver ? t("关闭接管 Cursor") : t("开启接管 Cursor");
  const takeoverStatus = cursorHarness?.integration === "enabling"
    ? t("正在接管…")
    : cursorHarness?.integration === "disabling"
      ? t("正在恢复…")
      : cursorTakenOver ? t("已接管") : t("未接管");

  useEffect(() => {
    if (caReady) {
      if (caCommand !== null || waitingForCaRefresh) {
        setCaCommand(null);
        setWaitingForCaRefresh(false);
        message(t("本地 CA 已安装并信任"));
      }
      return;
    }
    if (caCommand === null && !waitingForCaRefresh) return;
    const timer = window.setInterval(() => {
      void harnessQuery.refetch();
    }, 1500);
    return () => window.clearInterval(timer);
  }, [caCommand, caReady, harnessQuery, message, waitingForCaRefresh]);

  const copyCaCommand = async () => {
    if (!caCommand) return;
    try {
      await copyTextToClipboard(caCommand);
      setCaCopied(true);
      message(t("安装命令已复制"));
      window.setTimeout(() => setCaCopied(false), 2000);
    } catch (cause) {
      message(errorText(cause));
    }
  };

  const initializeCa = async () => {
    try {
      const status = await initializeCaRequest.mutateAsync();
      if (status?.ca === "ready") {
        setCaCommand(null);
        setWaitingForCaRefresh(false);
        message(t("本地 CA 已安装并信任"));
        return;
      }
      if (status?.ca === "untrusted" && status.platform !== "linux" && status.ca_install_command) {
        setCaCopied(false);
        setCaCommand(status.ca_install_command);
      }
    } catch (cause) {
      message(errorText(cause), { duration: 5000 });
    }
  };

  const refreshCa = async () => {
    try {
      const result = await harnessQuery.refetch();
      if (result.data?.ca === "ready") {
        setCaCommand(null);
        setWaitingForCaRefresh(false);
        message(t("本地 CA 已安装并信任"));
      } else {
        message(t("仍未检测到受信任的本地 CA，请确认安装命令已执行完成"), { duration: 4000 });
      }
    } catch (cause) {
      message(errorText(cause), { duration: 5000 });
    }
  };

  const installUserTrust = async () => {
    setInstallingUserTrust(true);
    try {
      const status = await installTrustRequest.mutateAsync();
      if (status?.ca === "ready") {
        setCaCommand(null);
        setWaitingForCaRefresh(false);
        message(t("本地 CA 已配置"));
      }
    } catch (cause) {
      message(errorText(cause), { duration: 5000 });
    } finally {
      setInstallingUserTrust(false);
    }
  };

  const toggleTakeover = async (enabled: boolean) => {
    try {
      const next = await setCursorEnabledRequest.mutateAsync(enabled);
      if (next.cursor_running) {
        setRestartPrompt(enabled ? "enabled" : "disabled");
      } else {
        message(enabled ? t("已开启 Cursor 接管") : t("已关闭 Cursor 接管并恢复原有代理设置"));
      }
    } catch (cause) {
      message(errorText(cause), { duration: 5000 });
    }
  };

  const confirmRestartCursor = async () => {
    try {
      await restartCursorRequest.mutateAsync();
      setRestartPrompt(null);
      message(t("已重启 Cursor"));
    } catch (cause) {
      setRestartPrompt(null);
      message(errorText(cause), { duration: 5000 });
    }
  };

  const compatibilityLabel = cursorHarness?.compatibility === "in_range"
    ? t("已适配")
    : cursorHarness?.compatibility === "older"
      ? t("版本偏旧")
      : cursorHarness?.compatibility === "newer"
        ? t("版本较新（待适配）")
        : t("未检测到");

  const tabs: TabItem[] = [
    {
      value: "takeover",
      label: t("接管与诊断"),
      content: (
        <CursorCaProvider>
          <CursorCaGate
            busy={cursorBusy || installingUserTrust}
            waitingForRefresh={waitingForCaRefresh}
            onInitialize={() => void initializeCa()}
            onRefresh={() => void refreshCa()}
            onInstallUserTrust={() => void installUserTrust()}
          >
            <div className={styles.page}>
              {(cursorHarness?.enabled_models ?? 0) === 0 && (
                <div className={styles.noticeStrip}>
                  <span>{t("尚未启用任何模型，请前往「供应商与模型」添加供应商或启用插件模型。")}</span>
                  <button
                    type="button"
                    className={styles.textButton}
                    onClick={() => navigate("/providers")}
                  >
                    {t("前往配置")}
                  </button>
                </div>
              )}

              <TitledCard
                title={t("运行状态")}
                action={(
                  <Button
                    size="small"
                    disabled={restartCursorRequest.isPending}
                    onClick={() => void confirmRestartCursor()}
                  >
                    {restartCursorRequest.isPending ? t("正在重启…") : t("重启 Cursor")}
                  </Button>
                )}
              >
                <div className={styles.cardBody}>
                  <div className={styles.row}>
                    <div className={styles.rowLabel}>
                      <strong>{t("客户端版本")}</strong>
                    </div>
                    <div className={styles.rowValue}>
                      <span>
                        {cursorHarness?.cursor_version
                          ? `${cursorHarness.cursor_version}（${compatibilityLabel}）`
                          : compatibilityLabel}
                      </span>
                    </div>
                  </div>

                  <div className={styles.row}>
                    <div className={styles.rowLabel}>
                      <strong>{t("可用模型")}</strong>
                    </div>
                    <div className={styles.rowValue}>
                      <span>
                        {t("已启用 {enabled} / 共 {total} 个", {
                          enabled: cursorHarness?.enabled_models ?? 0,
                          total: cursorHarness?.configured_models ?? 0,
                        })}
                      </span>
                      <button
                        type="button"
                        className={styles.textButton}
                        onClick={() => navigate("/providers")}
                      >
                        {t("管理")}
                      </button>
                    </div>
                  </div>

                  <div className={styles.row}>
                    <div className={styles.rowLabel}>
                      <strong>{t("本地代理地址")}</strong>
                    </div>
                    <div className={styles.rowValue}>
                      {cursorHarness?.proxy_url
                        ? <code>{cursorHarness.proxy_url}</code>
                        : <span className={styles.mutedValue}>{t("未启动")}</span>}
                    </div>
                  </div>

                  <CursorAutoUpdateRow
                    className={styles.row}
                    copyClassName={styles.rowLabel}
                    status={cursorHarness}
                  />
                </div>
              </TitledCard>

              <CursorCaCard
                status={cursorHarness}
                busy={cursorBusy || installingUserTrust}
                onRefresh={refreshAll}
              />
            </div>
          </CursorCaGate>
        </CursorCaProvider>
      ),
    },
    {
      value: "features",
      label: t("功能配置"),
      content: (
        <div className={styles.page}>
          <TabSettingsCard />
          <CommitSettingsCard />
          <CursorErrorSettingsCard />
        </div>
      ),
    },
    {
      value: "storage",
      label: t("存储管理"),
      content: <CursorStoragePanel />,
    },
  ];

  return (
    <>
      <PageActions position="left">
        <div className={styles.takeoverActions}>
          <span className={styles.takeoverStatus} data-taken={cursorTakenOver || undefined}>
            {takeoverStatus}
          </span>
          <TooltipTrigger label={takeoverLabel}>
            <Switch
              checked={cursorTakenOver}
              disabled={cursorBusy || takeoverTransition || (!cursorTakenOver && !caReady)}
              label={takeoverLabel}
              onChange={(enabled) => {
                if (enabled) void toggleTakeover(true);
                else setConfirmDisableTakeover(true);
              }}
            />
          </TooltipTrigger>
        </div>
      </PageActions>
      <PageActions>
        <Button size="small" onClick={() => navigate("/providers")}>
          {t("供应商与模型")}
        </Button>
        <Button size="small" onClick={() => setSelfTestOpen(true)}>
          {t("运行自检")}
        </Button>
      </PageActions>
      <PageContent
        title={cursorDisplayName}
        sections={[{ key: "cursor-harness", estimatedHeight: 620, content: <Tabs items={tabs} /> }]}
      />
      <CursorSelfTestDialog
        open={selfTestOpen}
        models={models}
        plugins={plugins}
        onClose={() => setSelfTestOpen(false)}
      />
      <ConfirmDialog
        open={confirmDisableTakeover}
        title={t("关闭接管 Cursor？")}
        cancelLabel={t("取消")}
        confirmLabel={t("关闭接管")}
        onCancel={() => setConfirmDisableTakeover(false)}
        onConfirm={() => {
          setConfirmDisableTakeover(false);
          void toggleTakeover(false);
        }}
      >
        <p>{t("关闭后会恢复接管前的 Cursor 代理配置。登录官方账号通常无需关闭接管，BYOK 与官方模型可同时使用。确定关闭接管并恢复原有代理设置吗？")}</p>
      </ConfirmDialog>
      <ConfirmDialog
        open={restartPrompt !== null}
        busy={restartCursorRequest.isPending}
        title={restartPrompt === "enabled" ? t("接管已开启，是否重启 Cursor？") : t("接管已关闭，是否重启 Cursor？")}
        cancelLabel={t("稍后手动重启")}
        confirmLabel={restartCursorRequest.isPending ? t("正在重启…") : t("立即重启")}
        onCancel={() => {
          if (!restartCursorRequest.isPending) setRestartPrompt(null);
        }}
        onConfirm={() => void confirmRestartCursor()}
      >
        <p>{t("代理配置已更新，立即重启 Cursor 可使新配置马上生效；你也可以稍后手动重启。")}</p>
      </ConfirmDialog>
      <ConfirmDialog
        open={caCommand !== null}
        busy={initializeCaRequest.isPending}
        title={t("手动安装本地 CA")}
        cancelLabel={t("关闭")}
        confirmLabel={initializeCaRequest.isPending ? t("等待系统授权…") : t("重试系统授权")}
        onCancel={() => {
          setCaCommand(null);
          setWaitingForCaRefresh(true);
        }}
        onConfirm={() => void initializeCa()}
      >
        <div className={styles.dialogBody}>
          <strong>{t("系统授权未完成，可重试或改用终端手动安装")}</strong>
          <p>
            {t("你可以点击“重试系统授权”再次唤起系统弹窗，或复制下方命令到终端执行；安装完成后本窗口会自动检测并生效。")}
          </p>
          <pre className={styles.commandBox}>{caCommand}</pre>
          <div>
            <Button size="small" onClick={() => void copyCaCommand()}>
              {caCopied ? t("已复制命令") : t("复制安装命令")}
            </Button>
          </div>
        </div>
      </ConfirmDialog>
    </>
  );
}
