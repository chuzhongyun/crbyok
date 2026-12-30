import { usePorts } from "../../api/settings";
import { PageContent } from "../../shell/layout/PageContent";
import { PendingContent } from "../../shell/RoutePlaceholder";
import { usePageData } from "../../shell/ConnectionProvider";
import { ExternalApiSettingsCard } from "../settings/ExternalApiSettingsCard";
import { ShortcutLink } from "../../shell/Shortcuts";
export default function ApiServicePage() {
  const ports = usePorts();
  usePageData("api-service", !!ports.data);
  return (
    <PageContent
      title={t("API 服务")}
      sections={[
        {
          key: "api",
          estimatedHeight: 360,
          content: ports.data ? (
            <ExternalApiSettingsCard servicePort={ports.data.service_port} />
          ) : (
            <PendingContent retry={ports.isError ? () => void ports.refetch() : undefined} />
          ),
        },
        {
          key: "ports",
          estimatedHeight: 50,
          content: <ShortcutLink to="/settings?section=network&focus=ports">{t("端口设置")}</ShortcutLink>,
        },
      ]}
    />
  );
}
