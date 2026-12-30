import { useEffect, useState } from "react";
import { api, type Settings, type Staff } from "./api";
import { label, t } from "./text";

type Event = { action: string; result: string; at: string };
type Queue = { decision?: string | null };
type Status = {
  health?: Settings;
  audit?: Event[];
  cases?: Queue[];
  approvals?: Queue[];
};

export function Overview({ role }: { role: Staff["role"] }) {
  const [status, set] = useState<Status>();
  const [generation, reload] = useState(0);
  const review = role === "owner" || role === "admin";
  const cases = role !== "auditor";
  useEffect(() => {
    const ac = new AbortController();
    const read = <T,>(path: string) =>
      api<T>(path, undefined, undefined, ac.signal).catch(() => undefined);
    void Promise.all([
      read<Settings>("health"),
      read<Event[]>("audit"),
      cases ? read<Queue[]>("cases") : undefined,
      review ? read<Queue[]>("approvals") : undefined,
    ]).then(([health, audit, cases, approvals]) => {
      if (!ac.signal.aborted) set({ health, audit, cases, approvals });
    });
    return () => ac.abort();
  }, [generation, cases, review]);
  const unavailable = t("暂时无法读取", "Unavailable");
  const health = status?.health;
  const open = status?.cases?.filter(
    (item) => !item.decision || item.decision === "review",
  ).length;
  return (
    <div className="overview">
      <section>
        <h2>{t("站点与待办", "Service and tasks")}</h2>
        <a href="/console/health">
          <span>{label("health")}</span>
          <b>
            {!status
              ? "…"
              : !health
                ? unavailable
                : health.stopped
                  ? t("远控已停用", "Remote access stopped")
                  : health.maintenance
                    ? t("维护中", "Maintenance")
                    : !health.fresh
                      ? t("目录同步延迟", "Directory delayed")
                      : t("正常服务", "Available")}
          </b>
        </a>
        {cases && (
          <a href="/console/cases">
            <span>{t("待处理申诉", "Open cases")}</span>
            <b>{!status ? "…" : (open ?? unavailable)}</b>
          </a>
        )}
        {review && (
          <a href="/console/approvals">
            <span>{t("等待复核", "Pending reviews")}</span>
            <b>{!status ? "…" : (status.approvals?.length ?? unavailable)}</b>
          </a>
        )}
        {(status?.cases?.length === 100 ||
          status?.approvals?.length === 100) && (
          <small>
            {t(
              "每个列表仅统计已返回的 100 条记录。",
              "Counts cover up to 100 returned entries per list.",
            )}
          </small>
        )}
      </section>
      <section>
        <h2>
          {t("最近操作", "Recent activity")}{" "}
          <a href="/console/audit">{t("查看审计", "View audit")}</a>
        </h2>
        {!status ? (
          <p>{t("正在读取…", "Loading…")}</p>
        ) : !status.audit ? (
          <p>{unavailable}</p>
        ) : status.audit.length === 0 ? (
          <p>{t("暂无记录", "No entries")}</p>
        ) : (
          status.audit.slice(0, 4).map((item, i) => (
            <div className="event" key={i}>
              <span>
                {label(item.action)} · {label(item.result)}
              </span>
              <time dateTime={item.at}>
                {new Date(item.at).toLocaleString(t("zh-CN", "en"), {
                  month: "short",
                  day: "numeric",
                  hour: "2-digit",
                  minute: "2-digit",
                })}
              </time>
            </div>
          ))
        )}
      </section>
      {status &&
        (!health ||
          !status.audit ||
          (cases && !status.cases) ||
          (review && !status.approvals)) && (
          <button
            onClick={() => {
              set(undefined);
              reload((n) => n + 1);
            }}
          >
            {t("重试", "Retry")}
          </button>
        )}
    </div>
  );
}
