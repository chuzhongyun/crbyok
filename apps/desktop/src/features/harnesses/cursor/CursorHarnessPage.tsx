import { usePageTab, useDestination } from "../../../routes/useDestination";
import { lazy, Suspense } from "react";
import { usePageData } from "../../../shell/ConnectionProvider";
import { RoutePlaceholder } from "../../../shell/RoutePlaceholder";
import { HarnessActions } from "../HarnessActions";
import { useEffect, useState } from "react";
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
import { PageContent } from "../../../shell/layout/PageContent";
import { Button } from "../../../ui/Button";
import { CursorRestartDialog } from "./CursorRestartDialog";
import { ConfirmDialog } from "../../../ui/ConfirmDialog";
import { Tabs, type TabItem } from "../../../ui/Tabs";
import { SettingRow } from "../../../ui/SettingRow";
import { TitledCard } from "../../../ui/TitledCard";
import { useMessage } from "../../../ui/message";
import { CursorCaGate, CursorCaProvider } from "./CursorCaGate";
import styles from "../HarnessPage.module.scss";
import { ImageSettingsCard } from "./ImageSettingsCard";
import { CommitSettingsCard } from "./CommitSettingsCard";
import { CursorAccountRow } from "./CursorAccountRow";
import { CursorOfficialModelsRow } from "./CursorOfficialModelsRow";
import { CursorProtocolRow } from "./CursorProtocolRow";
import { CursorAutoUpdateRow } from "./CursorAutoUpdateRow";
import { CursorCaCard } from "./CursorCaCard";
import { CursorCliTakeoverCard } from "./CursorCliTakeoverCard";
import { CursorErrorSettingsCard } from "./CursorErrorSettingsCard";
import { CursorMoltenRelayRow } from "./CursorMoltenRelayRow";
import { CursorSelfTestDialog } from "./CursorSelfTestDialog";
import { ReviewSettingsCard } from "./ReviewSettingsCard";
import { TabSettingsCard } from "./TabSettingsCard";

function errorText(cause: unknown) {
  return cause instanceof Error ? cause.message : String(cause);
}

const ClientModels = lazy(() => import("../../models/ModelList").then((m) => ({ default: m.ModelList })));
export function CursorHarnessPage() {
  const harnessQuery = useCursorHarness({ watchAgentProtocol: true });
  usePageData("harness-cursor", !!harnessQuery.data);
  const initializeCaRequest = useInitializeCursorCa();
  const installTrustRequest = useInstallLinuxCaTrust();
  const setCursorEnabledRequest = useSetCursorEnabled();
  const restartCursorRequest = useRestartCursor();
  const { models } = useModelCatalog();
  const { data: plugins = [] } = usePlugins();
  const refreshAll = useRefreshAll();
  const navigate = useDestination();
  const [tab, setTab] = usePageTab();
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
  const [restartPrompt, setRestartPrompt] = useState<"enabled" | "disabled" | "manual" | null>(null);

  const caReady = cursorHarness?.ca === "ready";
  const degraded = cursorHarness?.integration === "degraded";
  const cursorTakenOver = cursorHarness?.integration === "enabled" || degraded;
  const takeoverTransition =
    cursorHarness?.integration === "enabling" || cursorHarness?.integration === "disabling";
  const takeoverLabel =
    cursorHarness?.integration === "enabling"
      ? t("正在开启接管…")
      : cursorHarness?.integration === "disabling"
        ? t("正在关闭接管…")
        : cursorTakenOver
          ? t("关闭接管 Cursor")
          : t("开启接管 Cursor");
  const takeoverStatus =
    cursorHarness?.integration === "enabling"
      ? t("正在接管…")
      : cursorHarness?.integration === "disabling"
        ? t("正在恢复…")
        : degraded
          ? t("Cursor 接管状态异常，请检查 CA 和代理配置。")
          : cursorTakenOver
            ? t("已接管")
            : t("未接管");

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

  const confirmRestartCursor = async (useLocalProxy: boolean) => {
    try {
      await restartCursorRequest.mutateAsync(useLocalProxy);
      setRestartPrompt(null);
      message(useLocalProxy ? t("已通过代理启动 Cursor，请新建本地对话并检查调用记录。") : t("已重启 Cursor"));
    } catch (cause) {
      setRestartPrompt(null);
      message(errorText(cause), { duration: 5000 });
    }
  };

  const compatibilityLabel =
    cursorHarness?.compatibility === "in_range"
      ? t("已适配")
      : cursorHarness?.compatibility === "older"
        ? t("版本偏旧")
        : cursorHarness?.compatibility === "newer"
          ? t("版本较新（待验证）")
          : t("未检测到");

  const hasMoltenRelayNotice = Boolean(
    cursorHarness &&
      ((!cursorHarness.molten_relay_configured && cursorHarness.molten_relay_state === "disabled") ||
        (cursorHarness.molten_relay_enabled && cursorHarness.molten_relay_state === "outdated")),
  );

  const tabs: TabItem[] = [
    {
      value: "takeover",
      label: t("概览"),
      content: (
        <CursorCaProvider>
          <div className={styles.page}>
            {cursorHarness?.proxy_restart_required && (
              <div className={styles.noticeStrip}>
                <span>{t("Cursor 可能仍在使用旧代理。请保存工作并普通重启，或重新选择代理启动。")}</span>
                <button
                  type="button"
                  className={styles.textButton}
                  disabled={restartCursorRequest.isPending || cursorBusy || takeoverTransition}
                  onClick={() => setRestartPrompt("manual")}
                >
                  {t("选择启动方式")}
                </button>
              </div>
            )}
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
                    <span>{t("尚未启用任何模型，请前往「模型」添加模型或检查开放范围。")}</span>
                    <button
                      type="button"
                      className={styles.textButton}
                      onClick={() => navigate("/models?client=cursor")}
                    >
                      {t("前往配置")}
                    </button>
                  </div>
                )}

                <TitledCard title={t("运行状态")}>
                  <SettingRow
                    title={t("客户端版本")}
                    control={
                      cursorHarness?.cursor_version
                        ? `${cursorHarness.cursor_version}（${compatibilityLabel}）`
                        : compatibilityLabel
                    }
                  />
                  <SettingRow
                    title={t("可用模型")}
                    control={
                      <>
                        <span>
                          {t("已启用 {enabled} / 共 {total} 个", {
                            enabled: cursorHarness?.enabled_models ?? 0,
                            total: cursorHarness?.configured_models ?? 0,
                          })}
                        </span>
                        <button type="button" className={styles.textButton} onClick={() => setTab("models")}>
                          {t("管理")}
                        </button>
                      </>
                    }
                  />
                  <SettingRow
                    title={t("本地代理")}
                    control={cursorHarness?.proxy_url ? t("运行中") : t("未启动")}
                  />
                  <SettingRow title={t("本地 CA 证书")} control={t("已安装并受系统信任")} />
                </TitledCard>

                <TitledCard title={t("常用设置")}>
                  <div className={styles.cardBody}>
                    <CursorOfficialModelsRow status={cursorHarness} disabled={cursorBusy || takeoverTransition} />

                    <CursorAccountRow
                      className={styles.row}
                      copyClassName={styles.rowLabel}
                      valueClassName={styles.rowValue}
                      status={cursorHarness}
                      disabled={cursorBusy || takeoverTransition}
                    />

                    <CursorAutoUpdateRow
                      className={styles.row}
                      copyClassName={styles.rowLabel}
                      status={cursorHarness}
                    />
                  </div>
                </TitledCard>
              </div>
            </CursorCaGate>
            {caReady && <CursorCliTakeoverCard cursorProxyReady={Boolean(cursorHarness?.proxy_url)} />}
          </div>
        </CursorCaProvider>
      ),
    },
    {
      value: "models",
      label: t("模型"),
      content: (
        <Suspense fallback={<RoutePlaceholder />}>
          <ClientModels cursor />
        </Suspense>
      ),
    },
    {
      value: "features",
      label: t("功能"),
      content: (
        <div className={styles.page}>
          <TitledCard title={t("编程辅助")}>
            <div className={styles.cardBody}>
              <div data-focus="tab">
                <TabSettingsCard />
              </div>
              <div data-focus="commit">
                <CommitSettingsCard />
              </div>
              <div data-focus="image">
                <ImageSettingsCard />
              </div>
            </div>
          </TitledCard>
          <div data-focus="review">
            <ReviewSettingsCard />
          </div>
          <CursorErrorSettingsCard />
        </div>
      ),
    },
    {
      value: "diagnose",
      badge: hasMoltenRelayNotice ? (
        <span
          className={styles.runtimeDot}
          data-danger
          data-experimental-indicator
          style={{ position: "absolute", top: 6, right: 4 }}
          aria-hidden="true"
        />
      ) : undefined,

      label: t("诊断"),
      content: (
        <div className={styles.page}>
          <div className={styles.diagnostics} data-focus="selftest">
            <h2>{t("诊断")}</h2>
            <div className={styles.cardActions}>
              <Button size="small" onClick={() => setSelfTestOpen(true)}>
                {t("运行自检")}
              </Button>
              <Button
                size="small"
                disabled={restartCursorRequest.isPending || cursorBusy || takeoverTransition}
                onClick={() => setRestartPrompt("manual")}
              >
                {restartCursorRequest.isPending ? t("正在重启…") : t("重启 Cursor")}
              </Button>
            </div>
          </div>
          <TitledCard title={t("网络")}>
            <div className={styles.cardBody}>
              <CursorProtocolRow status={cursorHarness} disabled={cursorBusy || takeoverTransition} />

              <div className={styles.row}>
                <div className={styles.rowLabel}>
                  <strong>{t("本地代理地址")}</strong>
                  <small>
                    {t("若本机 Agents Window（Molten）未走代理，可在「重启 Cursor」中选择通过本地代理启动。")}
                  </small>
                </div>
                <div className={styles.rowValue}>
                  {cursorHarness?.proxy_url ? (
                    <code title={cursorHarness.proxy_url}>{cursorHarness.proxy_url}</code>
                  ) : (
                    <span className={styles.mutedValue}>{t("未启动")}</span>
                  )}
                </div>
              </div>
            </div>
          </TitledCard>
          <div data-focus="ca">
            {" "}
            <CursorCaCard status={cursorHarness} busy={cursorBusy || installingUserTrust} onRefresh={refreshAll} />
          </div>
          <details data-focus="relay">
            <summary>{t("实验性功能")}</summary>
            <TitledCard title={t("远端会话兼容")}>
              <div className={styles.cardBody}>
                <CursorMoltenRelayRow
                  className={styles.row}
                  copyClassName={styles.rowLabel}
                  status={cursorHarness}
                />
              </div>
            </TitledCard>
          </details>
        </div>
      ),
    },
  ];

  if (!harnessQuery.data)
    return <RoutePlaceholder retry={harnessQuery.isError ? () => void harnessQuery.refetch() : undefined} />;

  return (
    <>
      <HarnessActions
        taken={cursorTakenOver && !degraded}
        enabled={cursorTakenOver}
        disabled={
          cursorBusy || restartCursorRequest.isPending || takeoverTransition || (!cursorTakenOver && !caReady)
        }
        status={!cursorTakenOver && !caReady ? t("证书未就绪") : takeoverStatus}
        label={takeoverLabel}
        onChange={(enabled) => {
          if (enabled) void toggleTakeover(true);
          else setConfirmDisableTakeover(true);
        }}
      />
      <PageContent
        scrollKey={tab}
        title={cursorDisplayName}
        sections={[
          {
            key: "cursor-harness",
            estimatedHeight: 620,
            content: <Tabs items={tabs} value={tab} onChange={setTab} />,
          },
        ]}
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
        <p>{t("如果此前通过本地代理启动，请在关闭接管后普通重启 Cursor，以免终端和扩展继续使用旧代理。")}</p>
        <p>
          {t(
            "关闭后会恢复接管前的 Cursor 代理配置。登录官方账号通常无需关闭接管，BYOK 与官方模型可同时使用。确定关闭接管并恢复原有代理设置吗？",
          )}
        </p>
      </ConfirmDialog>
      {restartPrompt !== null && (
        <CursorRestartDialog
          status={cursorHarness}
          busy={restartCursorRequest.isPending}
          title={
            restartPrompt === "manual"
              ? t("重启 Cursor")
              : restartPrompt === "enabled"
                ? t("接管已开启，是否重启 Cursor？")
                : t("接管已关闭，是否重启 Cursor？")
          }
          onCancel={() => setRestartPrompt(null)}
          onConfirm={confirmRestartCursor}
        >
          <p>{t("代理配置已更新，立即重启 Cursor 可使新配置马上生效；你也可以稍后手动重启。")}</p>
        </CursorRestartDialog>
      )}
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
            {t(
              "你可以点击“重试系统授权”再次唤起系统弹窗，或复制下方命令到终端执行；安装完成后本窗口会自动检测并生效。",
            )}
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
