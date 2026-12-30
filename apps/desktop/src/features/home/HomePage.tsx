import { resumeSetup } from "../onboarding/progress";
import { readLocal, writeLocal } from "../../app/experience";
import { useNavigate } from "react-router-dom";
import { useEffect, useState } from "react";
import { Link } from "react-router-dom";
import { useQuery } from "@tanstack/react-query";
import { useApiScope } from "../../app/ApiScope";
import { instanceKey } from "../../api/keys";
import { controlApi } from "../../api/client";
import { useOverview } from "../../api/overview";
import { useSidebarClients } from "../../api/sidebarClients";
import {
  useClaudeCodeHarness,
  useClaudeDesktopHarness,
  useCodexHarness,
  useCursorHarness,
} from "../../api/harness";
import { clientStatus } from "../../shell/sidebarClients/model";
import { harnessRoutes, useHarnessClientList } from "../../shared/harnessClients";
import { useConnection, usePageData } from "../../shell/ConnectionProvider";
import { PageContent } from "../../shell/layout/PageContent";
import { PageActions } from "../../shell/PageActions";
import { metricLabels, homeLabels } from "../../shell/directory";
import { metrics, pages, useExperience } from "../../app/experience";
import { Modal } from "../../ui/Modal";
import { Icon } from "../../ui/Icon";
import { Button } from "../../ui/Button";
import { DisplaySettings } from "../../shell/DirectoryPage";
import { resolveCallClient, callModelLabel } from "../calls/callSource";
import { actualCalls, groupCalls } from "../calls/grouping";
import { callStatusLabel } from "../calls/CallTable";
import { historyBlocked } from "../../api/session";
import s from "../../shell/Experience.module.scss";

export function HomePage() {
  const p = useExperience(),
    scope = useApiScope(),
    connection = useConnection(),
    sidebar = useSidebarClients();
  usePageData("home", !!sidebar.data);
  const clients = useHarnessClientList();
  const states = {
    cursor: clientStatus(useCursorHarness()),
    codex: clientStatus(useCodexHarness()),
    claude_code: clientStatus(useClaudeCodeHarness()),
    claude_desktop: clientStatus(useClaudeDesktopHarness()),
  };
  const active = clients.filter(
    (c) =>
      states[c.id].taken ||
      states[c.id].attention ||
      (!sidebar.data?.pending && sidebar.data?.items.some((item) => item.visible && item.client === c.id)),
  );
  const [custom, setCustom] = useState(false);
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    const refresh = () => {
      if (!document.hidden) setNow(Date.now());
    };
    const timer = setInterval(refresh, 60000);
    document.addEventListener("visibilitychange", refresh);
    return () => {
      clearInterval(timer);
      document.removeEventListener("visibilitychange", refresh);
    };
  }, []);
  const startMs = new Date(now).setHours(0, 0, 0, 0),
    ready = !historyBlocked(connection.history);
  const today = useOverview({ preset: "today", startMs, endMs: now, clientActivity: true }, ready);
  const latest = useQuery({
    queryKey: [...instanceKey(scope), "home", "recent"],
    enabled: ready && connection.kind === "ready",
    queryFn: ({ signal }) => controlApi.callsList({ limit: 80 }, { signal }),
    refetchInterval: 10000,
  });
  const recent = actualCalls(latest.data?.items ?? []),
    m = today.data?.metrics;
  const lastByClient = [...recent, ...(today.data?.latest_calls ?? [])].sort(
    (a, b) => b.created_at_ms - a.created_at_ms,
  );
  const values = [
    today.data?.cursor_messages,
    m?.llm_calls,
    m?.token_usage,
    m?.prompt_tokens
      ? (
          (100 * m.cache_read_tokens) /
          Math.max(1, m.cache_read_tokens, m.prompt_tokens - m.cache_write_tokens)
        ).toFixed(1) + "%"
      : null,
  ];
  const clientContent = (
    <div className={s.box}>
      {active.map((c) => {
        const status = states[c.id],
          last = lastByClient.find((x) => resolveCallClient(x).kind === c.id),
          unknown =
            connection.kind !== "ready" || status.detection === "checking" || status.detection === "failed";
        return (
          <div className={s.row} key={c.id}>
            {typeof c.icon === "string" ? (
              <Icon src={c.icon} size="1.45em" />
            ) : (
              <Icon icon={c.icon} size="1.45em" />
            )}
            <div className={s.main}>
              <Link className={s.name} to={harnessRoutes[c.id]}>
                {c.label}
              </Link>
              <small>
                <span className={unknown ? "" : status.attention ? s.warn : status.taken ? s.good : ""}>
                  ●{" "}
                  {unknown
                    ? t("正在检查")
                    : status.attention
                      ? t("需检查")
                      : status.taken
                        ? t("已接管")
                        : t("未接管")}
                </span>
              </small>
            </div>
            <div className={s.main}>
              {last ? (
                <>
                  {callModelLabel(last)}
                  <small>
                    {new Date(last.created_at_ms).toLocaleString()} · {callStatusLabel(last.status)}{" "}
                    {last.duration_ms != null && " · " + last.duration_ms + " ms"}
                  </small>
                </>
              ) : !latest.data ? (
                t("正在检查")
              ) : latest.data.next_cursor ? (
                t("近期无记录")
              ) : (
                t("尚未收到调用")
              )}
            </div>
            <Link to={c.id === "cursor" ? "/harness/cursor?tab=models" : "/models?client=" + c.id}>
              {t("模型")}
            </Link>
            <Link to={harnessRoutes[c.id]} aria-label={c.label}>
              {status.attention ? t("查看原因") : "›"}
            </Link>
          </div>
        );
      })}
      {!active.length && (
        <div className={s.row}>{!sidebar.data ? t("正在检查") : <Link to="/setup">{t("开始配置")}</Link>}</div>
      )}
    </div>
  );
  const content: Record<string, React.ReactNode> = {
    clients: clientContent,
    metrics: (
      <div className={s.box + " " + s.metric}>
        {p.metric
          .filter((id) => !p.muted.includes(id))
          .map((id) => {
            const i = metrics.indexOf(id);
            return (
              <div key={id}>
                <span className={s.sub}>{metricLabels()[i]}</span>
                <b
                  title={
                    values[i] == null
                      ? t("数据不足，暂无法统计")
                      : i === 3
                        ? t("公式：缓存读取 /（缓存读取 + 非缓存输入）")
                        : ""
                  }
                >
                  {values[i]?.toLocaleString() ?? "—"}
                </b>
              </div>
            );
          })}
      </div>
    ),
    recent: (
      <div className={s.box}>
        {groupCalls(recent, "request")
          .slice(0, 4)
          .map(([c, ...rest]) => (
            <div key={c.call_id} className={s.row}>
              <span className={s.sub}>{new Date(c.created_at_ms).toLocaleTimeString()}</span>
              <div className={s.main}>
                <Link className={s.name} state={{ fromHome: true }} to={"/calls/" + encodeURIComponent(c.call_id)}>
                  {callModelLabel(c)}
                </Link>
                <small>
                  {resolveCallClient(c).label}
                  {rest.length > 0 &&
                    " · " + t("{count} 轮请求", { count: groupCalls([c, ...rest], "round").length })}
                </small>
              </div>
              {c.duration_ms != null && <span className={s.sub}>{c.duration_ms} ms</span>}
              <span className={c.status === "completed" ? s.good : s.warn}>{callStatusLabel(c.status)}</span>
            </div>
          ))}
        {!recent.length && (
          <div className={s.row}>
            {latest.isError ? (
              <Button onClick={() => void latest.refetch()}>{t("重试")}</Button>
            ) : latest.data ? (
              t("暂无调用记录")
            ) : (
              t("正在检查")
            )}
          </div>
        )}
      </div>
    ),
  };
  const urls: Record<string, string> = { clients: "/setup", metrics: "/usage", recent: "/calls" };
  const actions: Record<string, string> = {
    clients: t("添加客户端"),
    metrics: t("用量统计"),
    recent: t("全部记录"),
  };
  const sections = p.home
    .filter((id) => !p.muted.includes(id) && content[id])
    .map((id) => ({
      key: id,
      estimatedHeight: 180,
      content: (
        <div className={s.block} style={{ paddingBlock: 10 }}>
          <div className={s.heading}>
            {homeLabels()[pages.indexOf(id)]}
            <Link to={urls[id]}>{actions[id]} ›</Link>
          </div>
          {content[id]}
        </div>
      ),
    }));
  const nav = useNavigate(),
    [seen, mark] = useState(() => readLocal<string[]>("knownClients", []));
  const fresh = clients.filter(
    (c) => states[c.id].detection === "detected" && !active.includes(c) && !seen.includes(c.id),
  );
  const acknowledge = () => {
    const updated = [...seen, ...fresh.map((c) => c.id)];
    writeLocal("knownClients", updated);
    mark(updated);
  };
  const prompt = !!fresh.length && !!sidebar.data && !sidebar.data.pending && connection.kind === "ready";
  useEffect(() => {
    if (prompt && p.discover === "setup" && !resumeSetup()) {
      acknowledge();
      nav("/setup");
    }
  }, [prompt, p.discover, nav]);
  if (prompt && p.discover === "notice")
    sections.unshift({
      key: "new",
      estimatedHeight: 56,
      content: (
        <div className={s.alert}>
          {t("发现新客户端")} · {fresh.map((c) => c.label).join(", ")}
          <Link onClick={acknowledge} to="/setup">
            {t("配置")}
          </Link>
          <Button size="small" onClick={acknowledge}>
            {t("忽略")}
          </Button>
        </div>
      ),
    });
  if (resumeSetup())
    sections.unshift({
      key: "resume",
      estimatedHeight: 56,
      content: (
        <div className={s.alert}>
          <Link to="/setup">{t("继续上次的配置")}</Link>
        </div>
      ),
    });
  if (connection.kind === "ready")
    for (const c of active.filter((c) => states[c.id].attention))
      sections.unshift({
        key: c.id,
        estimatedHeight: 60,
        content: (
          <div className={s.alert}>
            {c.label} · {t("请检查接管状态")}
            <Link to={harnessRoutes[c.id]}>{t("查看原因")}</Link>
          </div>
        ),
      });
  return (
    <>
      <PageActions>
        <Button variant="link" onClick={() => setCustom(true)}>
          {t("自定义首页")}
        </Button>
      </PageActions>
      <PageContent title={t("首页")} sections={sections} />
      <Modal open={custom} title={t("自定义首页")} onClose={() => setCustom(false)} closeLabel={t("关闭")}>
        <DisplaySettings home />
      </Modal>
    </>
  );
}
