import { Suspense, lazy, useEffect, useRef, useState } from "react";
import type { IconifyIcon } from "@iconify/react/offline";
import { NavLink, Outlet, useLocation } from "react-router-dom";
import cursorIconUrl from "../design/assets/icons/cursor.svg";
import { useClaudeCodeHarness, useCodexHarness, useCursorHarness } from "../api/harness";
import { useRefreshAll } from "../api/overview";
import {
  usePluginRegistryCatalog,
  usePluginRegistrySettings,
  usePluginRuntime,
} from "../api/plugins";
import { NoticeSidebar } from "./notices/NoticeSidebar";
import { noticeKey, useNoticesState } from "./notices/state";
import { PageLayout } from "./layout/PageLayout";
import { Card } from "../ui/Card";
import { ConfirmDialog } from "../ui/ConfirmDialog";
import controls from "../ui/Controls.module.scss";
import { Icon } from "../ui/Icon";
import { TooltipTrigger } from "../ui/TooltipTrigger";
import {
  claudeIcon,
  navCallsIcon,
  navDashboardIcon,
  navPluginsIcon,
  navProvidersIcon,
  navSettingsIcon,
  openAiIcon,
  refreshIcon,
} from "../ui/icons";
import { useMessage } from "../ui/message";
import { useI18n } from "../i18n/store";
import { useCursorDisplayName, useUpdateMode } from "../app/preferences";
import { useUpdateStore } from "../app/updateStore";
import styles from "./AppLayout.module.scss";
import { PageActionsTarget } from "./PageActions";

type NavItem = {
  path: string;
  label: string;
  icon: IconifyIcon | string;
};

type NavGroup = {
  id: string;
  label?: string;
  items: NavItem[];
};

const OnboardingModal = lazy(() => import("./OnboardingModal").then((m) => ({ default: m.OnboardingModal })));
const AnnouncementModal = lazy(() => import("./notices/NoticeDialogs").then((m) => ({ default: m.AnnouncementModal })));
const FloatingCard = lazy(() => import("./notices/NoticeDialogs").then((m) => ({ default: m.FloatingCard })));

export function AppLayout() {
  const [publicTabOutageAlerted, setPublicTabOutageAlerted] = useState(false);
  const publicTabOutageAlertedRef = useRef(false);
  const { data: cursorHarness } = useCursorHarness({ watchPublicTabOutage: !publicTabOutageAlerted });
  const { data: claudeCodeHarness } = useClaudeCodeHarness();
  const { data: codexHarness } = useCodexHarness();
  const refreshAll = useRefreshAll();
  const [refreshing, setRefreshing] = useState(false);
  const { availableVersion } = useUpdateStore();
  const updateMode = useUpdateMode();
  const cursorDisplayName = useCursorDisplayName();
  const { data: pluginRuntime } = usePluginRuntime({ enabled: updateMode !== "off" });
  const { data: pluginRegistrySettings } = usePluginRegistrySettings({
    enabled: updateMode !== "off",
  });
  const pluginUpdateInterval = pluginRegistrySettings
    ? (pluginRegistrySettings.updateCheckInterval ?? "6h")
    : undefined;
  const { data: pluginCatalog } = usePluginRegistryCatalog({
    enabled:
      updateMode !== "off"
      && pluginRuntime?.state === "ready"
      && pluginUpdateInterval !== undefined
      && pluginUpdateInterval !== "manual",
    interval: pluginUpdateInterval,
  });
  const hasPluginUpdates = updateMode !== "off"
    && (pluginCatalog?.items.some((item) => item.status === "update_available") ?? false);
  const { locale } = useI18n();
  const message = useMessage();

  useEffect(() => {
    if (publicTabOutageAlertedRef.current) return;
    if ((cursorHarness?.public_tab_outage_count ?? 0) > 0) {
      publicTabOutageAlertedRef.current = true;
      setPublicTabOutageAlerted(true);
      message(
        t("内置公益 TAB 节点当前均超时或不可用，可在「{client} → 功能配置」中切换直连或自定义服务。", {
          client: cursorDisplayName,
        }),
        { duration: 8000 },
      );
    }
  }, [cursorDisplayName, cursorHarness?.public_tab_outage_count, message]);

  const location = useLocation();
  const [leftActionTarget, setLeftActionTarget] = useState<HTMLDivElement | null>(null);
  const [rightActionTarget, setRightActionTarget] = useState<HTMLDivElement | null>(null);
  const [actionsHidden, setActionsHidden] = useState(false);
  const [onboardingOpen, setOnboardingOpen] = useState(false);
  const noticeTriggers = useRef(new Map<string, HTMLButtonElement>());
  const notices = useNoticesState({
    locale,
    modalBlocked: onboardingOpen,
    onActionError: message,
  });

  const navGroups: NavGroup[] = [
    {
      id: "overview",
      items: [
        { path: "/", label: t("数据概览"), icon: navDashboardIcon },
        { path: "/calls", label: t("调用详细"), icon: navCallsIcon },
      ],
    },
    {
      id: "harnesses",
      label: t("客户端"),
      items: [
        { path: "/harness/cursor", label: cursorDisplayName, icon: cursorIconUrl },
        { path: "/harness/codex", label: "Codex", icon: openAiIcon },
        { path: "/harness/claude-code", label: "Claude Code", icon: claudeIcon },
      ],
    },
    {
      id: "resources",
      label: t("资源"),
      items: [
        { path: "/providers", label: t("供应商与模型"), icon: navProvidersIcon },
        { path: "/plugins", label: t("扩展管理"), icon: navPluginsIcon },
      ],
    },
  ];

  const activeKey = notices.activeCard ? noticeKey(notices.activeCard.kind, notices.activeCard.item.id) : undefined;
  const dismissingKey = notices.dismissCandidate
    ? noticeKey(notices.dismissCandidate.kind, notices.dismissCandidate.item.id)
    : undefined;
  const isDismissingAnnouncement = notices.dismissCandidate?.kind === "announcement";

  return <PageLayout className={styles.root}>
    <Card as="aside" className={styles.menuCard}>
      <nav className={styles.nav} aria-label={t("主菜单")}>
        <div className={`${styles.navList} scroll-shadow-bottom`}>
          {navGroups.map((group) => (
            <section key={group.id} aria-label={group.label ?? t("概览")}>
              {group.label && <div className={styles.navGroup}>{group.label}</div>}
              {group.items.map((item) => (
                <NavLink key={item.path} to={item.path} end={item.path === "/"}>
                  {typeof item.icon === "string"
                    ? <Icon src={item.icon} size="1.15em" />
                    : <Icon icon={item.icon} size="1.15em" />}
                  <span>{item.label}</span>
                  {item.path === "/harness/cursor" && cursorHarness?.settings_applied && <span
                    className={styles.menuStatusTag}
                    data-taken
                  >
                    {t("已接管")}
                  </span>}
                  {item.path === "/harness/claude-code" && claudeCodeHarness?.enabled && claudeCodeHarness.config_state === "applied" && <span
                    className={styles.menuStatusTag}
                    data-taken
                  >
                    {t("已接管")}
                  </span>}
                  {item.path === "/harness/codex" && codexHarness?.enabled && codexHarness.config_state === "applied" && <span
                    className={styles.menuStatusTag}
                    data-taken
                  >
                    {t("已接管")}
                  </span>}
                  {item.path === "/plugins" && hasPluginUpdates && <span className={styles.menuIndicatorDot} aria-hidden="true" />}
                </NavLink>
              ))}
            </section>
          ))}
        </div>
        <NoticeSidebar
          announcements={notices.sidebarAnnouncements}
          promotions={notices.sidebarPromotions}
          activeKey={activeKey}
          dismissingKey={dismissingKey}
          readMap={notices.readMap}
          triggerRefs={noticeTriggers}
          onOpen={notices.openCard}
          onDismiss={notices.openDismiss}
        />
        <div className={styles.navFooter}>
          <NavLink to="/settings">
            <Icon icon={navSettingsIcon} size="1.15em" />
            <span>{t("系统设置")}</span>
            {updateMode === "auto" && availableVersion && (
              <span className={styles.menuIndicatorDot} data-update-indicator aria-hidden="true" />
            )}
          </NavLink>
        </div>
      </nav>
    </Card>
    {notices.activeCard && (
      <Suspense fallback={null}>
        <FloatingCard
          notice={notices.activeCard}
          trigger={(activeKey && noticeTriggers.current.get(activeKey)) || null}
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
    <main className={styles.content}>
      <div className={styles.actionRegion} hidden={actionsHidden}>
        <Card className={styles.actions}>
          <div ref={setLeftActionTarget} className={styles.pageActions} />
          {location.pathname !== "/" && <TooltipTrigger label={t("刷新")}><button className={controls.iconButton} aria-label={t("刷新")} disabled={refreshing} onClick={() => {
            setRefreshing(true);
            void refreshAll().finally(() => setRefreshing(false));
          }}>
            <Icon className={refreshing ? controls.spin : ""} icon={refreshIcon} size="1.1em" />
          </button></TooltipTrigger>}
          <div ref={setRightActionTarget} className={styles.pageActions} />
        </Card>
      </div>
      <PageActionsTarget.Provider value={{ left: leftActionTarget, right: rightActionTarget, setHidden: setActionsHidden }}>
        <div className={styles.pageOutlet}>
          <Outlet />
        </div>
      </PageActionsTarget.Provider>
    </main>
    <Suspense fallback={null}>
      <OnboardingModal onOpenChange={setOnboardingOpen} />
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
  </PageLayout>;
}
