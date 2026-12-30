import { preview } from "../app/launchSnapshot";
import { useLocation } from "react-router-dom";
import { PageActions } from "./PageActions";
import page from "./layout/PageContent.module.scss";
import { Button } from "../ui/Button";
import metrics from "../features/usage/metrics/HomeMetrics.module.scss";
import styles from "./RoutePlaceholder.module.scss";

export function PendingContent({ home, retry }: { home?: boolean; retry?: () => void }) {
  const month = home && preview.month;
  const bars = month ? month.slice(5) : [];
  const peak = Math.max(1, ...bars);
  if (retry) return <Button onClick={retry}>{t("重试")}</Button>;
  return (
    <div aria-busy="true">
      {home && (
        <div className={metrics.root}>
          {[t("LLM 调用"), t("未成功"), t("Token 消耗"), t("缓存命中率")].map((label, i) => (
            <div key={label} className={metrics.metric}>
              <span className={metrics.label}>{label}</span>
              <span className={metrics.value}>
                {!month
                  ? "—"
                  : i < 3
                    ? month[i + 1].toLocaleString()
                    : month[4] < 0
                      ? t("暂无数据")
                      : (month[4] / 100).toFixed(2) + "%"}
              </span>
            </div>
          ))}
        </div>
      )}
      {home ? (
        <>
          <div className={styles.chartHeading}>
            <strong>{t("Token 用量趋势")}</strong>
            {month && <span>{t("上次更新 {time}", { time: new Date(month[0]).toLocaleString() })}</span>}
          </div>
          <div className={styles.chart} aria-hidden="true">
            {bars.map((n, i) => (
              <i key={i} style={{ height: (n / peak) * 95 + "%" }} />
            ))}
          </div>
        </>
      ) : (
        <div className={styles.rows} aria-hidden="true">
          <i />
          <i />
          <i />
          <i />
        </div>
      )}
    </div>
  );
}

export function RoutePlaceholder({ retry }: { retry?: () => void }) {
  const { pathname } = useLocation();
  const titles: Record<string, string> = {
    "/": t("首页"),
    "/usage": t("用量统计"),
    "/setup": t("添加客户端"),
    "/directory": t("个性化"),
    "/harness/claude-desktop": "Claude Desktop",
    "/api-service": t("API 服务"),
    "/history": t("操作历史"),
    "/trash": t("回收站"),
    "/discovery": t("新模型"),
    "/calls": t("调用记录"),
    "/routing-groups": t("路由组"),
    "/models": t("模型"),
    "/providers": t("供应商"),
    "/remote": t("远程控制"),
    "/plugins": t("插件管理"),
    "/settings": t("设置"),
    "/harness/cursor": "Cursor",
    "/harness/claude-code": "Claude Code",
    "/harness/codex": "Codex",
  };
  return (
    <div className={page.root}>
      {pathname === "/usage" && (
        <PageActions>
          <span>{t("近一个月")}</span>
        </PageActions>
      )}
      {titles[pathname] && <h1 className={page.title}>{titles[pathname]}</h1>}
      <div className={page.fixedContent}>
        <PendingContent home={pathname === "/usage"} retry={retry} />
      </div>
    </div>
  );
}
