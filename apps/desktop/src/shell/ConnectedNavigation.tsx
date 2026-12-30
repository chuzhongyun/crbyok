import { remember } from "../app/launchSnapshot";
import { createPortal } from "react-dom";
import { useConnection } from "./ConnectionProvider";
import { Suspense, lazy, useLayoutEffect, useEffect, useRef, useState } from "react";
import { useLocation, useNavigate } from "react-router-dom";
import { useClaudeCodeHarness, useClaudeDesktopHarness, useCodexHarness, useCursorHarness } from "../api/harness";
import { useSidebarClients } from "../api/sidebarClients";
import { SIDEBAR_HARNESS_CLIENTS } from "../shared/harnessClients";
import { clientStatus } from "./sidebarClients/model";
import { useRemoteStatus } from "../api/remote";
import { useRefreshAll } from "../api/overview";
import { usePluginRegistryCatalog, usePluginRegistrySettings, usePluginRuntime } from "../api/plugins";
import { NoticeSidebar } from "./notices/NoticeSidebar";
import { noticeKey, useNoticesState } from "./notices/state";
import { ClientGroup } from "./AppNavigation";
import { ConfirmDialog } from "../ui/ConfirmDialog";
import controls from "../ui/Controls.module.scss";
import { Icon } from "../ui/Icon";
import { TooltipTrigger } from "../ui/TooltipTrigger";
import { refreshIcon } from "../ui/icons";
import { useMessage } from "../ui/message";
import { useI18n } from "../i18n/store";
import { useCursorDisplayName, useUpdateMode } from "../app/preferences";
import styles from "./AppLayout.module.scss";

const DiscoveryMonitor = lazy(() => import("../features/models/DiscoveryMonitor"));
const ClientEditorModal = lazy(() =>
  import("./sidebarClients/ClientEditorModal").then((m) => ({ default: m.ClientEditorModal })),
);
import { isSkipped, resumeSetup } from "../features/onboarding/progress";
const AnnouncementModal = lazy(() =>
  import("./notices/NoticeDialogs").then((m) => ({ default: m.AnnouncementModal })),
);
const FloatingCard = lazy(() => import("./notices/NoticeDialogs").then((m) => ({ default: m.FloatingCard })));

export function ConnectedNavigation({
  idle,
  setBadges,
  refreshTarget,
  noticeTarget,
}: {
  idle: boolean;
  setBadges: (badges: { remoteLabel: string; hasPluginUpdates: boolean }) => void;
  refreshTarget: HTMLElement | null;
  noticeTarget: HTMLElement | null;
}) {
  const { kind, secondary, background } = useConnection();
  const location = useLocation();
  const [publicTabOutageAlerted, setPublicTabOutageAlerted] = useState(false);
  const publicTabOutageAlertedRef = useRef(false);
  const cursor = useCursorHarness({ enabled: secondary, watchPublicTabOutage: !publicTabOutageAlerted });
  const codex = useCodexHarness(secondary);
  const claude = useClaudeCodeHarness(secondary);
  const claudeDesktop = useClaudeDesktopHarness(secondary);
  const { data: cursorHarness } = cursor;
  const refreshCodex = codex.refetch;
  const refreshClaude = claude.refetch;
  const claudeCodeStatus = clientStatus(claude);
  const claudeDesktopStatus = clientStatus(claudeDesktop);
  const statuses = {
    cursor: clientStatus(cursor),
    codex: clientStatus(codex),
    claude_code: claudeCodeStatus,
    claude_desktop: claudeDesktopStatus,
  };
  const sidebar = useSidebarClients();
  useEffect(() => {
    if (sidebar.data && !sidebar.data.pending) {
      remember({
        clients: sidebar.data.items
          .filter((i) => i.visible && SIDEBAR_HARNESS_CLIENTS.includes(i.client))
          .map((i) => i.client),
      });
    }
  }, [sidebar.data]);
  const [editing, setEditing] = useState(false);
  const firstRun = Boolean(
    secondary && sidebar.data?.pending && !isSkipped() && !resumeSetup() && idle && location.pathname === "/",
  );
  const items = sidebar.data?.pending ? [] : (sidebar.data?.items ?? []);
  const dismissEditor = () => setEditing(false);
  const { data: remoteStatus, refetch: refreshRemote } = useRemoteStatus({ enabled: secondary });
  const refreshAll = useRefreshAll();
  const [refreshRoute, setRefreshRoute] = useState<string>();
  const refreshing = refreshRoute === location.key;
  const updateMode = useUpdateMode();
  const cursorDisplayName = useCursorDisplayName();
  const { data: pluginRuntime } = usePluginRuntime({ enabled: background && updateMode !== "off" });
  const { data: pluginRegistrySettings } = usePluginRegistrySettings({
    enabled: background && updateMode !== "off",
  });
  const pluginUpdateInterval = pluginRegistrySettings
    ? (pluginRegistrySettings.updateCheckInterval ?? "6h")
    : undefined;
  const { data: pluginCatalog } = usePluginRegistryCatalog({
    enabled:
      background &&
      updateMode !== "off" &&
      pluginRuntime?.state === "ready" &&
      pluginUpdateInterval !== undefined &&
      pluginUpdateInterval !== "manual",
    interval: pluginUpdateInterval,
  });
  const hasPluginUpdates =
    updateMode !== "off" && (pluginCatalog?.items.some((item) => item.status === "update_available") ?? false);
  const hasCursorMoltenRelayNotice = Boolean(
    cursorHarness &&
    ((!cursorHarness.molten_relay_configured && cursorHarness.molten_relay_state === "disabled") ||
      (cursorHarness.molten_relay_enabled && cursorHarness.molten_relay_state === "outdated")),
  );
  const { locale } = useI18n();
  const message = useMessage();
  useEffect(() => {
    const warn = () => message(t("操作历史未能写入，请检查可用空间"));
    window.addEventListener("history-write-failed", warn);
    return () => window.removeEventListener("history-write-failed", warn);
  }, [message]);
  const restartNoticeShown = useRef(false);
  const needsRestart = Boolean(cursorHarness?.proxy_restart_required);
  useEffect(() => {
    if (needsRestart && !restartNoticeShown.current) {
      message(t("Cursor 可能仍在使用旧代理，请在「接管与诊断」中重启 Cursor。"), { duration: 8000 });
    }
    restartNoticeShown.current = !!needsRestart;
  }, [message, needsRestart]);

  useEffect(() => {
    if (publicTabOutageAlertedRef.current) return;
    if ((cursorHarness?.public_tab_outage_count ?? 0) > 0) {
      publicTabOutageAlertedRef.current = true;
      setPublicTabOutageAlerted(true);
      message(
        t("内置公益 TAB 节点当前均超时或不可用，可在「{client} → 功能」中切换直连或自定义服务。", {
          client: cursorDisplayName,
        }),
        { duration: 8000 },
      );
    }
  }, [cursorDisplayName, cursorHarness?.public_tab_outage_count, message]);

  const refreshPage =
    location.pathname === "/harness/codex"
      ? refreshCodex
      : location.pathname === "/harness/claude-code"
        ? refreshClaude
        : location.pathname === "/harness/claude-desktop"
          ? claudeDesktop.refetch
          : location.pathname === "/remote"
            ? refreshRemote
            : refreshAll;
  const navigate = useNavigate();
  useEffect(() => {
    const offer = (event: Event) => {
      const { title, id } = (event as CustomEvent<{ title: string; id: string }>).detail;
      message(title, {
        duration: 5500,
        action: {
          label: t("撤销"),
          run: async () => {
            try {
              const { undo } = await import("../features/history/recover");
              await undo(id);
              message(t("已恢复"));
            } catch (error) {
              message(String(error), {
                duration: 6500,
                action: { label: t("操作历史"), run: () => navigate("/history") },
              });
            } finally {
              void refreshAll();
            }
          },
        },
      });
    };
    window.addEventListener("history-undo", offer);
    return () => window.removeEventListener("history-undo", offer);
  }, [refreshAll, message, navigate]);
  useEffect(() => {
    if (firstRun) navigate("/setup", { replace: true });
  }, [firstRun, navigate]);
  const noticeTrigger = useRef<HTMLButtonElement>(null);
  const notices = useNoticesState({
    locale,
    enabled: background,
    modalBlocked:
      kind !== "ready" ||
      !background ||
      !idle ||
      !sidebar.data ||
      sidebar.isPending ||
      firstRun ||
      editing ||
      location.pathname === "/setup",
    onActionError: message,
  });

  const activeKey = notices.activeCard
    ? noticeKey(notices.activeCard.kind, notices.activeCard.item.id)
    : undefined;
  const dismissingKey = notices.dismissCandidate
    ? noticeKey(notices.dismissCandidate.kind, notices.dismissCandidate.item.id)
    : undefined;
  const isDismissingAnnouncement = notices.dismissCandidate?.kind === "announcement";

  const remoteLabel = remoteStatus?.running
    ? remoteStatus.devices.some((device) => device.online)
      ? t("已连接")
      : t("运行中")
    : "";
  useLayoutEffect(() => {
    setBadges({ remoteLabel, hasPluginUpdates });
    return () => setBadges({ remoteLabel: "", hasPluginUpdates: false });
  }, [setBadges, remoteLabel, hasPluginUpdates]);

  return (
    <>
      {background && kind === "ready" && !sidebar.data?.pending && (
        <Suspense fallback={null}>
          <DiscoveryMonitor />
        </Suspense>
      )}
      <ClientGroup
        items={items}
        statuses={statuses}
        failed={sidebar.isError}
        readOnly={!secondary || kind !== "ready"}
        busy={sidebar.isPending || (sidebar.isError && sidebar.isFetching)}
        onEdit={() => {
          if (sidebar.isError) void sidebar.refetch();
          else setEditing(true);
        }}
        hasCursorMoltenRelayNotice={hasCursorMoltenRelayNotice}
      />
      {noticeTarget &&
        createPortal(
          <NoticeSidebar
            announcements={notices.sidebarAnnouncements}
            promotions={notices.sidebarPromotions}
            activeKey={activeKey}
            dismissingKey={dismissingKey}
            readMap={notices.readMap}
            triggerRef={noticeTrigger}
            onOpen={notices.openCard}
            onDismiss={notices.openDismiss}
          />,
          noticeTarget,
        )}
      {notices.activeCard && (
        <Suspense fallback={null}>
          <FloatingCard
            notice={notices.activeCard}
            trigger={noticeTrigger.current}
            onClose={notices.closeCard}
            onAction={notices.performAction}
          />
        </Suspense>
      )}
      <ConfirmDialog
        id="dismiss-notice-dialog"
        open={notices.dismissCandidate !== null}
        title={isDismissingAnnouncement ? t("不再显示此公告") : t("不再显示此广告")}
        cancelLabel={t("取消")}
        confirmLabel={t("确认")}
        onCancel={notices.closeDismiss}
        onConfirm={notices.confirmDismiss}
      >
        <p>{isDismissingAnnouncement ? t("你确认不想再看到此公告吗？") : t("你确认不想再看到此广告吗？")}</p>
        {!isDismissingAnnouncement && (
          <label className={styles.dismissReason}>
            <span>{t("原因（可选）")}</span>
            <textarea
              value={notices.dismissReason}
              maxLength={2000}
              rows={4}
              placeholder={t("可以告诉我们原因")}
              onChange={(event) => notices.setDismissReason(event.target.value)}
            />
          </label>
        )}
      </ConfirmDialog>
      {refreshTarget &&
        !location.pathname.startsWith("/calls") &&
        ![
          "/",
          "/usage",
          "/directory",
          "/setup",
          "/api-service",
          "/history",
          "/trash",
          "/discovery",
          "/models",
          "/providers",
          "/routing-groups",
          "/settings",
          "/plugins",
        ].includes(location.pathname) &&
        createPortal(
          <TooltipTrigger label={t("刷新")}>
            <button
              className={controls.iconButton}
              aria-label={t("刷新")}
              disabled={kind !== "ready" || refreshing}
              onClick={() => {
                setRefreshRoute(location.key);
                void refreshPage().finally(() =>
                  setRefreshRoute((key) => (key === location.key ? undefined : key)),
                );
              }}
            >
              <Icon className={refreshing ? controls.spin : ""} icon={refreshIcon} size="1.1em" />
            </button>
          </TooltipTrigger>,
          refreshTarget,
        )}
      <Suspense fallback={null}>
        {editing && sidebar.data && (
          <ClientEditorModal
            readOnly={!secondary || kind !== "ready"}
            settings={sidebar.data}
            statuses={statuses}
            onDismiss={dismissEditor}
            onSaved={() => setEditing(false)}
            onManage={(path) => {
              setEditing(false);
              navigate(path);
            }}
          />
        )}
      </Suspense>
      {notices.activeModal && (
        <Suspense fallback={null}>
          <AnnouncementModal
            announcement={notices.activeModal}
            onAcknowledge={notices.acknowledgeModal}
            onDismiss={notices.dismissModalPermanently}
            onAction={notices.performAction}
          />
        </Suspense>
      )}
    </>
  );
}
