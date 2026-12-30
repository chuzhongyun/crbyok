import {
  navCallsIcon,
  navProvidersIcon,
  navModelsIcon,
  navRoutingIcon,
  navPluginsIcon,
  navRemoteIcon,
  navDashboardIcon,
  lockKeyholeIcon,
} from "../ui/icons";
const line = (d: string) => ({
  body:
    '<path d="' +
    d +
    '" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>',
  width: 24,
  height: 24,
});
export const homeIcon = line("M3 10 12 3l9 7v11h-7v-7h-4v7H3z");
export const menuIcon = line("M3 4h18v16H3zM9 4v16");
export const historyIcon = line("M3 5v5h5M3 10a9 9 0 1 1 2 8M12 7v5l3 2");
export const directory = () => [
  { path: "/calls", label: t("调用记录"), icon: navCallsIcon },
  { path: "/usage", label: t("用量统计"), icon: line("M3 3v18h18M8 16v-4m5 4V5m5 11V9") },
  { path: "/providers", label: t("供应商与账号"), icon: navProvidersIcon },
  { path: "/models", label: t("模型管理"), icon: navModelsIcon },
  { path: "/routing-groups", label: t("路由组"), icon: navRoutingIcon },
  { path: "/plugins", label: t("插件管理"), icon: navPluginsIcon },
  { path: "/remote", label: t("远程控制"), icon: navRemoteIcon },
  { path: "/api-service", label: t("API 服务"), icon: lockKeyholeIcon },
  { path: "/history", label: t("操作历史"), icon: historyIcon },
  { path: "/trash", label: t("回收站"), icon: line("M3 6h18M9 6V3h6v3M5 6l1 15h12l1-15M10 10v7m4-7v7") },
];
export const allIcon = navDashboardIcon;
export const homeLabels = () => [t("我的客户端"), t("今日用量"), t("最近调用")];
export const metricLabels = () => ["Cursor · "+t("消息"), t("模型调用"), t("Token 消耗"), t("缓存命中率")];
