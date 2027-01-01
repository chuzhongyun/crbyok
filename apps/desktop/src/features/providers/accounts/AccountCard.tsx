import type {
  PluginResourceAction,
  PluginResourceSettingsRequest,
  PluginResourceView,
} from "../../../api/generated";
import { pluginText } from "../../../api/plugins";
import type { AccountDisplayMode } from "../../../app/preferences";
import { maskAccountDisplay, maskAccountText } from "../../../ui/accountMask";
import { Button } from "../../../ui/Button";
import { Card } from "../../../ui/Card";
import { ConcurrencyMenu } from "./ConcurrencyMenu";
import { QuotaMetrics } from "./QuotaMetrics";
import styles from "./AccountPool.module.scss";

export function AccountCard({
  manual = false,
  item,
  locale,
  defaultMaxConcurrency,
  accountDisplayMode,
  actions,
  canRefresh,
  disabled,
  refreshing,
  runningActionId,
  onAction,
  onRefresh,
  onUpdateSettings,
  onOpenCustomConcurrency,
  onDelete,
}: {
  manual?: boolean;
  item: PluginResourceView;
  locale: string;
  defaultMaxConcurrency: number | null;
  accountDisplayMode: AccountDisplayMode;
  actions: readonly PluginResourceAction[];
  canRefresh: boolean;
  disabled: boolean;
  refreshing: boolean;
  runningActionId: string | null;
  onAction: (action: PluginResourceAction) => void;
  onRefresh: () => void;
  onUpdateSettings: (request: PluginResourceSettingsRequest) => void;
  onOpenCustomConcurrency: () => void;
  onDelete: () => void;
}) {
  const displayName = maskAccountDisplay(item.displayName, accountDisplayMode);
  const isPreferred = Boolean(item.preferred);
  const dotClass = item.state.status === "invalid"
    ? styles.dotInvalid
    : item.state.status === "cooling"
      ? styles.dotCooling
      : styles.dotReady;

  return (
    <Card className={styles.card}>
      <div className={styles.cardHeader}>
        <div className={styles.cardMeta}>
          <span
            className={`${styles.statusDot} ${dotClass}`}
            title={item.state.message ?? undefined}
            aria-hidden="true"
          />
          <strong className={accountDisplayMode === "blur" ? styles.accountBlur : undefined}>
            {displayName}
          </strong>
          {item.description && (
            <span className={styles.planBadge}>
              {maskAccountText(pluginText(item.description, locale), accountDisplayMode)}
            </span>
          )}
          <StateLabel state={item.state} />
          {!manual && <ConcurrencyMenu
            overrideValue={item.maxConcurrency ?? null}
            defaultLimit={defaultMaxConcurrency}
            disabled={disabled}
            onUpdateSettings={onUpdateSettings}
            onOpenCustom={onOpenCustomConcurrency}
          />}
        </div>

        <div className={styles.actions}>
          <Button
            size="small"
            variant={isPreferred ? "primary" : undefined}
            disabled={disabled || (manual && (isPreferred || item.state.status !== "ready"))}
            onClick={() => onUpdateSettings({ preferred: !isPreferred })}
          >
            {manual ? (isPreferred ? t("当前账号") : t("切换到此账号")) : isPreferred ? t("首选") : t("设为首选")}
          </Button>
          {actions.map((action) => (
            <Button
              key={action.id}
              size="small"
              disabled={disabled}
              onClick={() => onAction(action)}
            >
              {runningActionId === action.id ? t("执行中…") : pluginText(action.displayName, locale)}
            </Button>
          ))}
          {canRefresh && (
            <Button size="small" disabled={disabled} onClick={onRefresh}>
              {refreshing ? t("刷新中…") : t("刷新")}
            </Button>
          )}
          <Button size="small" disabled={disabled} onClick={onDelete}>
            {t("删除")}
          </Button>
        </div>
      </div>

      <QuotaMetrics metrics={item.metrics} locale={locale} />
    </Card>
  );
}

function StateLabel({ state }: { state: PluginResourceView["state"] }) {
  if (state.status === "cooling") {
    return (
      <span className={`${styles.stateText} ${styles.cooling}`} title={state.message ?? undefined}>
        {t("冷却中")}
      </span>
    );
  }
  if (state.status === "invalid") {
    return (
      <span className={`${styles.stateText} ${styles.invalid}`} title={state.message ?? undefined}>
        {t("已失效")}
      </span>
    );
  }
  return null;
}
