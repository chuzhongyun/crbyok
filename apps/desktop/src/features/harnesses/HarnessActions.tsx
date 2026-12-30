import { useDestination } from "../../routes/useDestination";
import { useLocation } from "react-router-dom";
import { PageActions } from "../../shell/PageActions";
import { Icon } from "../../ui/Icon";
import { navProvidersIcon } from "../../ui/icons";
import { Button } from "../../ui/Button";
import { Switch } from "../../ui/Switch";
import { TooltipTrigger } from "../../ui/TooltipTrigger";
import styles from "./HarnessPage.module.scss";

export function HarnessActions({
  taken,
  enabled,
  disabled,
  status,
  label,
  onChange,
  testLabel,
  testing,
  onTest,
}: {
  taken: boolean;
  enabled: boolean;
  disabled: boolean;
  status: string;
  label: string;
  onChange: (enabled: boolean) => void;
  testLabel?: string;
  testing?: boolean;
  onTest?: () => void;
}) {
  const navigate = useDestination();
  const location = useLocation();
  const client = location.pathname.endsWith("codex")
    ? "codex"
    : new URLSearchParams(location.search).get("tab") === "desktop"
      ? "claude_desktop"
      : "claude_code";
  return (
    <>
      <PageActions position="left">
        <div className={styles.takeoverActions}>
          <span className={styles.takeoverStatus} data-taken={taken || undefined}>
            {status}
          </span>
          <TooltipTrigger label={label}>
            <Switch checked={enabled} disabled={disabled} label={label} onChange={onChange} />
          </TooltipTrigger>
        </div>
      </PageActions>
      {onTest && (
        <PageActions>
          <TooltipTrigger label={t("模型")}>
            <Button
              className={styles.providerShortcut}
              size="small"
              variant="ghost"
              aria-label={t("模型")}
              onClick={() => navigate("/models?client=" + client)}
            >
              <span>{t("模型")}</span>
              <span>
                <Icon icon={navProvidersIcon} size="1.15em" />
              </span>
            </Button>
          </TooltipTrigger>
          <Button size="small" variant="primary" disabled={testing} onClick={onTest}>
            {testLabel}
          </Button>
        </PageActions>
      )}
    </>
  );
}
