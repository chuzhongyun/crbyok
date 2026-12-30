import { useEffect, useState } from "react";
import { tr, currentLocale } from "../i18n";
import { request } from "../connection/account";
type Settings = {
  announcement: string;
  maintenance: boolean;
  stopped: boolean;
  accepting: boolean;
};
type Review = {
  csrf: string;
  review: {
    reason: string;
    until: string | null;
    cases: { reason: string; decision: string | null }[];
  };
};
const labels: Record<string, Parameters<typeof tr>[0]> = {
  security: "账号安全",
  abuse: "违规使用",
  privacy: "个人资料请求",
  appeal: "申请复核",
  maintenance: "站点维护",
  review: "复核中",
  upheld: "维持原处置",
  contact: "请联系站点支持",
  accepted: "申诉已通过，请等待处置生效后重新登录",
};
export function SiteStatus() {
  const [site, set] = useState<Settings>();
  useEffect(() => {
    const ac = new AbortController();
    request<Settings>("site/status", undefined, undefined, ac.signal)
      .then((s) => {
        if (!ac.signal.aborted) set(s);
      })
      .catch(() => {});
    return () => ac.abort();
  }, []);
  if (!site) return null;
  const note = site.stopped
    ? tr("站点已暂停远控服务")
    : site.maintenance
      ? tr("站点维护")
      : !site.accepting
        ? tr("站点暂不接受新用户接入")
        : null;
  return note || site.announcement ? (
    <section className="site-notice" role="status">
      {note && <strong>{note} </strong>}
      {site.announcement}
    </section>
  ) : null;
}
export function ReviewPage() {
  const [data, set] = useState<Review>(),
    [error, fail] = useState(""),
    [busy, send] = useState(false),
    [version, reload] = useState(0);
  useEffect(() => {
    const ac = new AbortController();
    request<Review>("site/review", undefined, undefined, ac.signal)
      .then((r) => {
        if (!ac.signal.aborted) set(r);
      })
      .catch(() => {
        if (!ac.signal.aborted) fail(tr("请重新验证身份"));
      });
    return () => ac.abort();
  }, [version]);
  async function submit(reason: string) {
    if (!data || busy) return;
    send(true);
    fail("");
    try {
      const r = await fetch("/api/v1/site/review", {
        method: "POST",
        credentials: "same-origin",
        redirect: "error",
        cache: "no-store",
        headers: {
          "Content-Type": "application/json",
          "X-CSRF-Token": data.csrf,
        },
        body: JSON.stringify({ reason }),
        signal: AbortSignal.timeout(10000),
      });
      if (r.ok) reload((v) => v + 1);
      else
        fail(
          r.status === 409
            ? tr("已有同类请求，请等待处理或在 24 小时后重试。")
            : tr("请重新验证身份"),
        );
    } catch {
      fail(tr("平台暂不可用"));
    } finally {
      send(false);
    }
  }
  return (
    <section className="review">
      <h1>{tr("账号处置与申诉")}</h1>
      {error && <p role="alert">{error}</p>}
      {data && (
        <>
          <p>
            {tr("账号已被限制接入。原因")} ·{" "}
            {tr(labels[data.review.reason] ?? "账号安全")}
          </p>
          <p>
            {data.review.until
              ? tr("限制截止") +
                " · " +
                new Date(data.review.until).toLocaleString()
              : tr("长期限制")}
          </p>
          {["appeal", "privacy", "security"].map((key) => (
            <button key={key} disabled={busy} onClick={() => void submit(key)}>
              {tr(labels[key])}
            </button>
          ))}
          <h2>{tr("近期请求")}</h2>
          {data.review.cases.map((item, i) => (
            <p key={i}>
              {tr(labels[item.reason])} ·{" "}
              {item.decision ? tr(labels[item.decision]) : tr("已受理")}
            </p>
          ))}
        </>
      )}
      <button
        onClick={() => location.assign("/auth/login?locale=" + currentLocale())}
      >
        {tr("重新验证")}
      </button>
    </section>
  );
}
