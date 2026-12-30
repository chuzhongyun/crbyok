import { directory, homeIcon } from "./directory";
import { useExperience } from "../app/experience";
import type { ReactNode } from "react";
import { preview } from "../app/launchSnapshot";
import { useConnection } from "./ConnectionProvider";
import type { IconifyIcon } from "@iconify/react/offline";
import type { SidebarClientItem } from "../api/generated";
import { canAddSidebarClient, harnessRoutes, useHarnessClientList } from "../shared/harnessClients";
import type { ClientStatuses } from "./sidebarClients/model";
import { TooltipTrigger } from "../ui/TooltipTrigger";
import { addIcon, navSettingsIcon, refreshIcon } from "../ui/icons";
import { NavLink } from "react-router-dom";
import { Icon } from "../ui/Icon";
import styles from "./AppLayout.module.scss";

type NavItem = {
  path: string;
  label: string;
  status?: string;
  icon: IconifyIcon | string;
};

export function AppNavigation({
  children,
  remoteLabel,
  hasPluginUpdates,
}: {
  children: ReactNode;
  remoteLabel: string;
  hasPluginUpdates: boolean;
}) {
  const { kind } = useConnection();
  const visible = kind === "ready" || kind === "reconnecting";
  const prefs = useExperience();
  const entries = directory();
  const links = (start: number, end: number) => {
    const group = entries.slice(start, end);
    return prefs.order.flatMap((path) => {
      const item = group.find((entry) => entry.path === path);
      if (!item || prefs.hidden.includes(path)) return [];
      return (
        <NavigationLink
          key={path}
          item={{ ...item, status: path === "/remote" && visible ? remoteLabel : "" }}
          hasPluginUpdates={visible && hasPluginUpdates}
        />
      );
    });
  };
  const section = (start: number, end: number, title: string) => {
    const rows = links(start, end);
    if (!rows.length) return null;
    return (
      <section aria-label={title}>
        <div className={styles.navGroup}>{title}</div>
        {rows}
      </section>
    );
  };
  return (
    <div className={styles.navList}>
      <section aria-label={t("日常使用")}>
        <NavigationLink item={{ path: "/", label: t("首页"), icon: homeIcon }} />
        {links(0, 2)}
      </section>
      <section aria-label={t("客户端")}>{children}</section>
      {section(2, 5, t("模型与服务"))}
      {section(5, 8, t("工具与扩展"))}
      {section(8, 10, t("管理"))}
    </div>
  );
}

function NavigationLink({
  item,
  hasCursorMoltenRelayNotice,
  hasPluginUpdates,
}: {
  item: NavItem;
  hasCursorMoltenRelayNotice?: boolean;
  hasPluginUpdates?: boolean;
}) {
  return (
    <NavLink
      title={item.label}
      aria-label={item.status ? [item.label, item.status].join(" · ") : item.label}
      key={item.path}
      to={item.path}
      end={item.path === "/"}
    >
      {typeof item.icon === "string" ? (
        <Icon src={item.icon} size="1.15em" />
      ) : (
        <Icon icon={item.icon} size="1.15em" />
      )}
      <span>{item.label}</span>
      {item.status && (
        <span className={styles.menuStatusTag} title={item.status}>
          {item.status}
        </span>
      )}
      {item.path === "/harness/cursor" && hasCursorMoltenRelayNotice && (
        <span className={styles.menuIndicatorDot} data-corner data-molten-relay-indicator aria-hidden="true" />
      )}
      {item.path === "/plugins" && hasPluginUpdates && (
        <span className={styles.menuIndicatorDot} aria-hidden="true" />
      )}
    </NavLink>
  );
}

export function PendingClients() {
  const clients = useHarnessClientList();
  if (!preview.clients) return <div className={styles.clientPending} aria-busy="true" />;
  return preview.clients.map((id) => {
    const client = clients.find((c) => c.id === id);
    return (
      client && (
        <NavigationLink
          key={id}
          item={{
            path: harnessRoutes[client.id],
            label: client.sidebarLabel,
            icon: client.icon,
          }}
        />
      )
    );
  });
}

export function ClientGroup({
  items,
  statuses,
  onEdit,
  failed,
  busy,
  readOnly,
  hasCursorMoltenRelayNotice,
}: {
  items: SidebarClientItem[];
  statuses: ClientStatuses;
  onEdit: () => void;
  failed: boolean;
  busy: boolean;
  readOnly: boolean;
  hasCursorMoltenRelayNotice: boolean;
}) {
  const clients = useHarnessClientList();
  const visible = items.filter((item) => item.visible);
  const hidden = items.filter((item) => !item.visible).map((item) => statuses[item.client]);
  const taken = hidden.filter((status) => status.taken).length;
  const attention = hidden.some((status) => status.attention || status.detection === "failed");
  const action = failed ? t("侧边栏读取失败，点击重试") : t("编辑客户端");
  const hint = [
    action,
    taken ? t("已隐藏的客户端中有 {count} 个仍在接管", { count: taken }) : "",
    attention ? t("请检查接管状态") : "",
  ]
    .filter(Boolean)
    .join(" · ");
  const links = visible.map(({ client }) => {
    const meta = clients.find((item) => item.id === client)!;
    return (
      <NavigationLink
        key={client}
        item={{
          path: harnessRoutes[client],
          label: meta.sidebarLabel,
          icon: meta.icon,
          status: statuses[client].taken ? t("已接管") : "",
        }}
        hasCursorMoltenRelayNotice={hasCursorMoltenRelayNotice}
      />
    );
  });
  return (
    <>
      <div className={styles.clientHeader}>
        <div className={styles.navGroup}>{t("我的客户端")}</div>
        <TooltipTrigger label={hint}>
          <button
            type="button"
            className={styles.editClients}
            aria-label={hint}
            disabled={busy || readOnly}
            onClick={onEdit}
            data-warning={failed || attention}
          >
            <Icon icon={failed ? refreshIcon : navSettingsIcon} />
            <span>{t("管理")}</span>
            {(taken > 0 || attention) && <strong>{taken || "!"}</strong>}
          </button>
        </TooltipTrigger>
      </div>
      {busy ? <PendingClients /> : links}
      {!busy && !failed && canAddSidebarClient(items) && (
        <NavigationLink item={{ path: "/setup", label: t("添加客户端"), icon: addIcon }} />
      )}
    </>
  );
}
