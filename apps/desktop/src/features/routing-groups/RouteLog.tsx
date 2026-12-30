import type { RouteStep, RouteTrace } from "../../api/generated";
import { reasonLabel, routeResult } from "./routing";
import s from "./RoutingGroupsPage.module.scss";

function Step({
  step,
  current,
  showId,
  multipleAccounts,
}: {
  step: RouteStep;
  current?: boolean;
  showId?: boolean;
  multipleAccounts?: boolean;
}) {
  const parts = step.label.split(" / ");
  const model = parts.pop();
  const source = parts.join(" · ");
  return (
    <div className={s.line}>
      <div className={s.summary}>
        <div>
          {model} {current && <span className={s.badge}>{t("本次调用")}</span>}
        </div>
        {source && <span>{source}</span>}
        {showId && step.call_id && <code className={s.note}>{step.call_id}</code>}
      </div>
      {multipleAccounts && !!step.account_attempt && (
        <span className={s.note}>{t("账号尝试 {n}", { n: step.account_attempt })}</span>
      )}
      <span className={step.reason === "completed" ? s.green : step.call_id ? s.warning : s.note}>
        {reasonLabel(step.reason)}
      </span>
      {step.call_id && (
        <span className={s.note}>
          {step.duration_ms >= 1000 ? (step.duration_ms / 1000).toFixed(2) + " s" : step.duration_ms + " ms"}
        </span>
      )}
    </div>
  );
}

export function RouteLog({ trace, callId }: { trace: RouteTrace; callId?: string }) {
  const attempts = trace.steps.filter((step) => step.call_id);
  const skipped = trace.steps.filter((step) => !step.call_id);
  const multiple = attempts.some((step) => (step.account_attempt ?? 0) > 1);
  return (
    <div className={s.stack}>
      {attempts.length !== 1 && <strong>{routeResult(trace)}</strong>}
      {attempts.map((step) => (
        <Step
          key={step.call_id}
          step={step}
          multipleAccounts={multiple}
          current={attempts.length > 1 && step.call_id === callId}
          showId={!callId}
        />
      ))}
      {skipped.length > 0 && (
        <details open={!attempts.length}>
          <summary className={s.note}>{t("已跳过 {n} 项", { n: skipped.length })}</summary>
          <div className={s.stack}>
            {skipped.map((step, i) => (
              <Step key={i} step={step} />
            ))}
          </div>
        </details>
      )}
    </div>
  );
}
