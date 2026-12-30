import { useEffect, useState, useCallback } from "react";
import { announceStaffChange } from "../auth/session";
import {
  api,
  Failure,
  execute,
  type Staff,
  type Settings,
  type Action,
} from "./api";
import { label, t } from "./text";
import { Members } from "./Members";
import { Overview } from "./Overview";
import { Receipt, rememberAction } from "./Receipt";
import { Policy } from "./Policy";
function failureMessage(error: unknown, writing: boolean) {
  if (error instanceof Failure) {
    switch (error.status) {
      case 401:
        return t("登录已过期，请重新登录。", "Sign in again to continue.");
      case 403:
        return t(
          "权限不足或需要重新验证。",
          "Permission denied or verification required.",
        );
      case 404:
        return t(
          "记录已失效，请核对最新列表。",
          "This record is no longer available. Check the current list.",
        );
      case 409:
        return label("conflict");
      case 429:
        return t(
          "操作频繁，请稍后再试。",
          "Too many requests. Try again later.",
        );
    }
  }
  return writing
    ? t(
        "无法确认结果，请先查阅审计记录。",
        "Check the audit log before trying again.",
      )
    : t("读取失败，请刷新重试。", "Could not load. Refresh to retry.");
}
type Row = {
  subjects?: string[];
  amount?: number;
  id: string;
  actor: string;
  role: string;
  enabled: boolean;
  version: number;
  target?: string;
  member?: string;
  at: string;
  action: string;
  reason: string;
  result: string;
  decision?: string;
  request?: string;
};
type Summary = Record<string, number>;
export function Dashboard({ me, expire }: { me: Staff; expire: () => void }) {
  const owner = me.role === "owner",
    admin = owner || me.role === "admin";
  const pages = [
    "overview",
    ...(me.role === "auditor" ? [] : ["users", "cases"]),
    ...(admin ? ["site", "security", "approvals"] : []),
    ...(owner ? ["staff"] : []),
    "audit",
    "health",
  ];
  const page = location.pathname.split("/")[2] || "overview";
  const [version, refresh] = useState(0),
    [result, set] = useState<Settings | Summary | Row[]>(),
    [busy, working] = useState(false),
    [note, report] = useState("");
  const ready = pages.includes(page);
  const settled = useCallback(() => refresh((n) => n + 1), []);
  const [pending, setPending] = useState<string>();
  useEffect(() => {
    if (!ready || page === "users") return;
    const ac = new AbortController();
    api<Settings | Summary | Row[]>(
      page === "site" || page === "security" ? "policies" : page,
      undefined,
      undefined,
      ac.signal,
    )
      .then((v) => {
        if (!ac.signal.aborted) set(v);
      })
      .catch((e) => {
        if (!ac.signal.aborted) report(failureMessage(e, false));
      });
    return () => ac.abort();
  }, [page, version, ready]);
  async function run(task: () => Promise<string>) {
    if (busy) return;
    working(true);
    report("");
    try {
      report(await task());
      refresh((n) => n + 1);
    } catch (e) {
      if (e instanceof Failure && [404, 409].includes(e.status))
        refresh((n) => n + 1);
      report(failureMessage(e, true));
    } finally {
      working(false);
    }
  }
  function act(input: Action, description: string) {
    if (
      !confirm(
        [
          label(input.action),
          description,
          label(input.reason),
          t("确认提交？", "Submit?"),
        ].join("\n"),
      )
    )
      return;
    const id = crypto.randomUUID();
    void run(async () => {
      rememberAction(id);
      setPending(id);
      try {
        const status = await execute(me, input, id);
        if (!["pending", "queued"].includes(status)) rememberAction();
        return label(status) + " · " + id;
      } catch (error) {
        if (error instanceof Failure && error.status < 500) rememberAction();
        throw error;
      } finally {
        setPending(undefined);
      }
    });
  }
  const settings = result as Settings;
  return (
    <div className="shell">
      <aside>
        <strong>
          CR BYOK <small> / {t("网站管理", "Admin")}</small>
        </strong>
        <nav>
          {pages.map((p) => (
            <a
              key={p}
              aria-current={p === page ? "page" : undefined}
              href={"/console/" + (p === "overview" ? "" : p)}
            >
              {label(p)}
            </a>
          ))}
        </nav>
        <div>
          {label(me.role)}{" "}
          <button
            onClick={() =>
              void run(async () => {
                await api("logout", me, {});
                rememberAction();
                announceStaffChange();
                expire();
                return "";
              })
            }
          >
            {label("logout")}
          </button>
        </div>
      </aside>
      <main>
        <header>
          <h1>{ready ? label(page) : t("无访问权限", "Access denied")}</h1>
          <a
            href="/console/auth/login"
            onClick={() => {
              try {
                sessionStorage.setItem("staff.return", page);
              } catch {
                /* Optional navigation preference. */
              }
            }}
          >
            {t("重新验证", "Verify again")}
          </a>
        </header>
        {!me.recent && (
          <p>
            {t(
              "执行敏感操作前需要重新验证。",
              "Verify again before making sensitive changes.",
            )}
          </p>
        )}
        <p role="status">{busy ? t("正在提交…", "Submitting…") : note}</p>
        {admin && !pending && <Receipt onSettled={settled} />}
        <fieldset disabled={busy}>
          {owner && page === "staff" && (
            <form
              className="filters"
              onSubmit={(e) => {
                e.preventDefault();
                const form = e.currentTarget;
                const values = new FormData(form);
                const email = String(values.get("email")),
                  role = String(values.get("role"));
                if (
                  confirm(
                    t(
                      "发送 30 分钟有效的员工邀请？",
                      "Send an invitation valid for 30 minutes?",
                    ) +
                      "\n" +
                      email +
                      " · " +
                      label(role),
                  )
                )
                  void run(async () => {
                    await api("staff/invite", me, { email, role });
                    form.reset();
                    return t(
                      "邀请已提交，请提醒收件人检查邮箱。",
                      "Invitation queued. Ask the recipient to check their inbox.",
                    );
                  });
              }}
            >
              <input
                name="email"
                aria-label={t("员工邮箱", "Staff email")}
                type="email"
                required
                maxLength={254}
                placeholder={t("员工邮箱", "Staff email")}
              />
              <select name="role" aria-label={t("角色", "Role")}>
                {["support", "admin", "auditor"].map((r) => (
                  <option key={r} value={r}>
                    {label(r)}
                  </option>
                ))}
              </select>
              <button disabled={!me.recent}>
                {t("邀请员工", "Invite staff")}
              </button>
            </form>
          )}
          {ready && page === "users" && (
            <Members me={me} act={act} refresh={version} />
          )}
          {result && page === "overview" && (
            <div className="metrics">
              {Object.entries(result as Summary).map(([k, v]) => (
                <section key={k}>
                  {label(k)}
                  <b>{v}</b>
                </section>
              ))}
            </div>
          )}
          {page === "overview" && <Overview role={me.role} />}
          {result && page === "health" && (
            <section>
              <h2>{settings.title}</h2>
              <p>
                {t("注册目录", "Registration directory")} ·{" "}
                {settings.fresh
                  ? t("同步正常", "Up to date")
                  : t("同步延迟", "Delayed")}
              </p>
              <p>
                {t("策略版本", "Policy revision")} · {settings.revision}
              </p>
              <p>
                {settings.stopped
                  ? t("远控已停用", "Remote access stopped")
                  : settings.maintenance
                    ? t("维护中", "Under maintenance")
                    : t("正常服务", "Available")}
              </p>
            </section>
          )}
          {result && (page === "site" || page === "security") && (
            <Policy
              key={settings.revision}
              me={me}
              data={settings}
              act={act}
              security={page === "security"}
            />
          )}
          {page === "audit" && (owner || me.role === "auditor") && (
            <button
              disabled={!me.recent}
              onClick={() => {
                if (
                  confirm(
                    t(
                      "出于安全复核目的导出最近 100 条管理记录？",
                      "Export up to 100 recent entries for security review?",
                    ),
                  )
                )
                  void run(async () => {
                    const log = await api("audit/export", me, {
                      reason: "security",
                    });
                    const link = document.createElement("a");
                    link.href = URL.createObjectURL(
                      new Blob([JSON.stringify(log, null, 2)], {
                        type: "application/json",
                      }),
                    );
                    link.download = "audit.json";
                    link.click();
                    setTimeout(() => URL.revokeObjectURL(link.href), 1000);
                    return label("export");
                  });
              }}
            >
              {label("export")}
            </button>
          )}
          {Array.isArray(result) && !result.length && (
            <p>{t("暂无记录", "No entries")}</p>
          )}
          {Array.isArray(result) &&
            result.map((r, i) => (
              <section key={r.id || i}>
                {r.subjects?.length ? (
                  <p>
                    {r.subjects.join(" · ")}{" "}
                    {r.action === "batch_ban" &&
                      (r.amount ? r.amount + " h" : t("永久", "Permanent"))}
                  </p>
                ) : null}
                {page === "staff" && r.enabled && r.role === "admin" && (
                  <button
                    disabled={!me.recent}
                    onClick={() =>
                      act(
                        {
                          action: "transfer",
                          expected: r.version,
                          subjects: [r.id],
                          revisions: [r.version],
                          reason: "security",
                        },
                        r.id +
                          " · " +
                          t(
                            "对方确认后，你将降为网站管理员。",
                            "Your role becomes administrator after acceptance.",
                          ),
                      )
                    }
                  >
                    {label("transfer")}
                  </button>
                )}
                <strong>{label(r.action || r.role || r.reason)}</strong>
                <p>
                  {r.at && new Date(r.at).toLocaleString()}{" "}
                  {r.result && label(r.result)} {r.reason && label(r.reason)}{" "}
                  {r.decision && label(r.decision)}
                </p>
                <code>
                  {[r.actor, r.id, r.target, r.member, r.request]
                    .filter(Boolean)
                    .join(" · ")}
                </code>
                {page === "approvals" &&
                  (r.action !== "transfer" || r.subjects?.[0] === me.id) &&
                  r.actor !== me.id && (
                    <button
                      disabled={!me.recent}
                      onClick={() => {
                        if (confirm(label(r.action) + " · " + r.actor))
                          void run(async () => {
                            await api("approvals/" + r.id, me, {});
                            return label("queued");
                          });
                      }}
                    >
                      {label("approve")}
                    </button>
                  )}
                {page === "staff" && (
                  <p>
                    {r.enabled
                      ? t("已启用", "Active")
                      : t("已停用", "Disabled")}
                  </p>
                )}
                {page === "staff" &&
                  r.role !== "owner" &&
                  [
                    r.enabled ? "disable" : "enable",
                    "sign_out",
                    "admin",
                    "support",
                    "auditor",
                  ]
                    .filter((c) => c !== r.role)
                    .map((c) => (
                      <button
                        key={c}
                        disabled={!me.recent}
                        onClick={() => {
                          if (confirm(label(c) + " · " + r.id))
                            void run(async () => {
                              await api("staff/" + r.id, me, {
                                expected: r.version,
                                change: c,
                                reason: "security",
                              });
                              return label("applied");
                            });
                        }}
                      >
                        {label(c)}
                      </button>
                    ))}
                {page === "cases" &&
                  (!r.decision || r.decision === "review") &&
                  (admin
                    ? ["upheld", "accepted", "contact"]
                    : r.decision
                      ? []
                      : ["review"]
                  ).map((c) => (
                    <button
                      key={c}
                      disabled={!me.recent}
                      onClick={() => {
                        if (confirm(label(c) + " · " + r.member))
                          void run(async () => {
                            await api("cases/" + r.id, me, {
                              expected: r.version,
                              decision: c,
                            });
                            return label("applied");
                          });
                      }}
                    >
                      {label(c)}
                    </button>
                  ))}
              </section>
            ))}
        </fieldset>
      </main>
    </div>
  );
}
