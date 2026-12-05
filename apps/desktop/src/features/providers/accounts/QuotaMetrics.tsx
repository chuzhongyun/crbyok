import type { PluginResourceMetric } from "../../../api/generated";
import { pluginText } from "../../../api/plugins";
import styles from "./AccountPool.module.scss";

export function QuotaMetrics({
  metrics,
  locale,
}: {
  metrics: readonly PluginResourceMetric[];
  locale: string;
}) {
  if (metrics.length === 0) return null;
  return (
    <div className={styles.metricList}>
      {metrics.map((metric) => (
        <MetricRow key={metric.id} metric={metric} locale={locale} />
      ))}
    </div>
  );
}

function MetricRow({ metric, locale }: { metric: PluginResourceMetric; locale: string }) {
  const label = pluginText(metric.label, locale);
  const resetText = metric.resetAtMs ? formatResetCountdown(metric.resetAtMs) : null;
  const expiryText = metric.runsOutAtMs
    ? formatExpiryCountdown(metric.runsOutAtMs, metric.runsOut ?? null, metric.unitLabel ?? null)
    : null;

  if (metric.unit === "percent") {
    const pct = Math.max(0, Math.min(100, metric.value));
    const toneClass = pct < 10 ? styles.toneDanger : pct < 30 ? styles.toneWarn : styles.toneOk;
    const percentText = t("剩余 {percent}%", { percent: formatMetricNumber(pct) });
    let summary = percentText;
    if (
      metric.amount !== null && metric.amount !== undefined &&
      metric.limit !== null && metric.limit !== undefined && metric.limit > 0
    ) {
      const suffix = metric.unitLabel ? ` ${metric.unitLabel}` : "";
      summary = `${formatMetricNumber(metric.amount)} / ${formatMetricNumber(metric.limit)}${suffix} · ${percentText}`;
    } else if (metric.display) {
      summary = `${metric.display} · ${percentText}`;
    }
    return (
      <div className={styles.metricBarRow}>
        <span className={styles.metricLabel}>{label}</span>
        <div
          className={styles.metricTrack}
          role="progressbar"
          aria-label={label}
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={Math.round(pct)}
        >
          <div className={`${styles.metricFill} ${toneClass}`} style={{ width: `${pct}%` }} />
        </div>
        <span className={styles.metricValue}>{summary}</span>
        {resetText && <span className={styles.metricMeta}>{resetText}</span>}
        {expiryText && <span className={styles.metricMeta}>{expiryText}</span>}
      </div>
    );
  }

  const valueText =
    metric.display ??
    (metric.unitLabel
      ? `${formatMetricNumber(metric.value)} ${metric.unitLabel}`
      : formatMetricNumber(metric.value));
  const isError = metric.id === "usage-error";
  return (
    <div className={styles.metricTextRow}>
      <span className={styles.metricLabel}>{label}</span>
      <span className={isError ? styles.metricError : styles.metricValue}>{valueText}</span>
      {resetText && <span className={styles.metricMeta}>{resetText}</span>}
      {expiryText && <span className={styles.metricMeta}>{expiryText}</span>}
    </div>
  );
}

function formatMetricNumber(value: number): string {
  const rounded = Math.round(value * 100) / 100;
  return rounded.toLocaleString("en-US", { maximumFractionDigits: 2 });
}

function formatResetCountdown(resetAtMs: number): string | null {
  const diffMs = resetAtMs - Date.now();
  if (diffMs <= 0) return t("即将重置");
  const minutes = Math.ceil(diffMs / 60_000);
  if (minutes < 60) return t("{count} 分钟后重置", { count: minutes });
  const hours = Math.ceil(diffMs / 3_600_000);
  if (hours < 48) return t("{count} 小时后重置", { count: hours });
  const days = Math.ceil(diffMs / 86_400_000);
  return t("{count} 天后重置", { count: days });
}

function formatExpiryCountdown(
  runsOutAtMs: number,
  runsOut: number | null,
  unitLabel: string | null,
): string | null {
  const diffMs = runsOutAtMs - Date.now();
  if (diffMs <= 0) return null;
  const amountPrefix = runsOut !== null && runsOut > 0
    ? `${formatMetricNumber(runsOut)}${unitLabel ? ` ${unitLabel}` : ""} `
    : "";
  const hours = Math.ceil(diffMs / 3_600_000);
  if (hours < 48) return t("{amount}{count} 小时后过期", { amount: amountPrefix, count: hours });
  const days = Math.ceil(diffMs / 86_400_000);
  return t("{amount}{count} 天后过期", { amount: amountPrefix, count: days });
}
