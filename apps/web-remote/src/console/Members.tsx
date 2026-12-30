import { useEffect, useState } from "react";
import { api, type Staff, type Member, type Action } from "./api";
import { t, label } from "./text";
type Filter = {
  member?: string;
  email?: string;
  verified?: boolean;
  banned?: boolean;
  from?: number;
  until?: number;
};
export function Members({
  me,
  act,
  refresh,
}: {
  me: Staff;
  act: (v: Action, description: string) => void;
  refresh: number;
}) {
  const support = me.role === "support";
  const [query, search] = useState<Filter | undefined>(
    support ? undefined : {},
  );
  const [picked, pick] = useState<Member[]>([]);
  const [stack, page] = useState<string[]>([]);
  const [rows, set] = useState<Member[]>(),
    [error, fail] = useState(false);
  const [selected, select] = useState<Member>(),
    [email, reveal] = useState<{ id: string; value: string }>();
  const [reason, why] = useState("security"),
    [hours, period] = useState(24);
  useEffect(() => {
    const ac = new AbortController();
    fail(false);
    set(undefined);
    pick([]);
    select(undefined);
    reveal(undefined);
    if (query)
      api<Member[]>(
        "users/search",
        me,
        { ...query, before: stack.at(-1) },
        ac.signal,
      )
        .then((items) => {
          if (!ac.signal.aborted) set(items);
        })
        .catch(() => {
          if (!ac.signal.aborted) fail(true);
        });
    return () => ac.abort();
  }, [query, stack, refresh, me]);
  return (
    <>
      <form
        className="filters"
        onSubmit={(e) => {
          e.preventDefault();
          const form = new FormData(e.currentTarget);
          const text = String(form.get("text")).trim();
          const f: Filter = text.includes("@")
            ? { email: text }
            : text
              ? { member: text }
              : {};
          for (const k of ["verified", "banned"] as const)
            if (form.get(k)) f[k] = form.get(k) === "yes";
          for (const k of ["from", "until"] as const)
            if (form.get(k))
              f[k] =
                Date.parse(String(form.get(k))) / 1000 +
                (k === "until" ? 86400 : 0);
          page([]);
          search(f);
        }}
      >
        <input
          required={support}
          name="text"
          aria-label={t("查询", "Search")}
          placeholder={t("完整邮箱或会员编号", "Email or member ID")}
          maxLength={320}
        />
        {!support && (
          <>
            <select aria-label={t("验证状态", "Verification")} name="verified">
              <option value="">{t("全部邮箱", "All addresses")}</option>
              <option value="yes">{t("已验证", "Verified")}</option>
              <option value="no">{t("未验证", "Unverified")}</option>
            </select>
            <select aria-label={t("账号状态", "Status")} name="banned">
              <option value="">{t("全部账号", "All accounts")}</option>
              <option value="yes">{label("banned")}</option>
              <option value="no">{t("正常", "Allowed")}</option>
            </select>
            <label>
              {t("注册于", "Joined")} <input type="date" name="from" />
            </label>
            <label>
              {t("至", "Until")} <input type="date" name="until" />
            </label>
          </>
        )}
        <button className="primary">{t("查询", "Search")}</button>
      </form>
      {error && (
        <p role="alert">
          {t(
            "无法查询，请检查输入和目录同步状态。",
            "Check the query or directory sync.",
          )}
        </p>
      )}
      {rows && (
        <>
          {picked.length > 0 && (
            <div className="filters">
              <strong>
                {t("本页选中", "Selected on this page")} · {picked.length}
              </strong>
              <label>
                {t("理由", "Reason")}{" "}
                <select value={reason} onChange={(e) => why(e.target.value)}>
                  {["security", "abuse", "appeal"].map((k) => (
                    <option key={k} value={k}>
                      {label(k)}
                    </option>
                  ))}
                </select>
              </label>
              {["batch_sign_out", "batch_ban", "batch_unban"].map((action) => (
                <button
                  disabled={!me.recent || picked.length < 2}
                  key={action}
                  onClick={() =>
                    act(
                      {
                        action,
                        expected: 1,
                        subjects: picked.map((v) => v.id),
                        revisions: picked.map((v) => v.version),
                        reason,
                        amount: action === "batch_ban" ? 24 : 0,
                      },
                      picked.length +
                        " · " +
                        t("需另一位管理员复核", "Requires another reviewer") +
                        (action === "batch_ban" ? " · 24 h" : "") +
                        "\n" +
                        picked.map((v) => v.id).join("\n"),
                    )
                  }
                >
                  {label(action)}
                </button>
              ))}
              <button onClick={() => pick([])}>
                {t("取消选择", "Clear selection")}
              </button>
            </div>
          )}
          <table>
            <thead>
              <tr>
                {!support && <th>{t("选择", "Select")}</th>}
                {[
                  t("会员编号", "Member ID"),
                  t("注册邮箱", "Email"),
                  t("验证", "Verified"),
                  t("注册日期", "Joined"),
                  t("状态", "Status"),
                ].map((s) => (
                  <th key={s}>{s}</th>
                ))}
              </tr>
            </thead>
            <tbody>
              {rows.slice(0, 50).map((row) => (
                <tr key={row.id}>
                  {!support && (
                    <td>
                      <input
                        type="checkbox"
                        aria-label={row.id}
                        checked={picked.some((v) => v.id === row.id)}
                        onChange={(e) =>
                          pick(
                            e.target.checked
                              ? [...picked, row]
                              : picked.filter((v) => v.id !== row.id),
                          )
                        }
                      />
                    </td>
                  )}
                  <td>
                    <button
                      className="link"
                      onClick={() => {
                        select(row);
                        reveal(undefined);
                      }}
                    >
                      {row.id.slice(0, 8)}
                    </button>
                  </td>
                  <td>{row.email}</td>
                  <td>{row.verified ? t("是", "Yes") : t("否", "No")}</td>
                  <td>{new Date(row.registered).toLocaleDateString()}</td>
                  <td>{row.banned ? label("banned") : t("正常", "Allowed")}</td>
                </tr>
              ))}
            </tbody>
          </table>
          {!rows.length && (
            <p>{t("没有符合条件的注册用户", "No matching members")}</p>
          )}
          {!support && (
            <footer>
              <button
                disabled={!stack.length}
                onClick={() => page(stack.slice(0, -1))}
              >
                {t("上一页", "Previous")}
              </button>{" "}
              {stack.length + 1}{" "}
              <button
                disabled={rows.length <= 50}
                onClick={() => page([...stack, rows[49].id])}
              >
                {t("下一页", "Next")}
              </button>
            </footer>
          )}
        </>
      )}
      {selected && (
        <section>
          <h2>{email?.id === selected.id ? email.value : selected.email}</h2>
          <code>{selected.id}</code>
          <p>
            {selected.reason
              ? label(selected.reason)
              : t("无处置原因", "No sanction")}
          </p>
          {!support && (
            <div className="filters">
              <label>
                {t("理由", "Reason")}{" "}
                <select value={reason} onChange={(e) => why(e.target.value)}>
                  {["security", "abuse", "appeal"].map((r) => (
                    <option key={r} value={r}>
                      {label(r)}
                    </option>
                  ))}
                </select>
              </label>
              <button
                disabled={!me.recent}
                onClick={async () => {
                  if (
                    !confirm(
                      t(
                        "查看完整邮箱将写入管理审计。继续？",
                        "This disclosure will be audited. Continue?",
                      ),
                    )
                  )
                    return;
                  try {
                    const result = await api<{ email: string }>(
                      "users/" + selected.id + "/email",
                      me,
                      { reason },
                    );
                    reveal({ id: selected.id, value: result.email });
                  } catch {
                    fail(true);
                  }
                }}
              >
                {label("email")}
              </button>
              {!selected.banned && (
                <label>
                  {t("封禁时长", "Ban duration")}{" "}
                  <select
                    value={hours}
                    onChange={(e) => period(Number(e.target.value))}
                  >
                    {[1, 24, 168, 720, 0].map((n) => (
                      <option key={n} value={n}>
                        {n ? n + " h" : t("永久", "Permanent")}
                      </option>
                    ))}
                  </select>
                </label>
              )}
              {["sign_out", selected.banned ? "unban" : "ban"].map((action) => (
                <button
                  key={action}
                  disabled={!me.recent}
                  className="risk"
                  onClick={() =>
                    act(
                      {
                        action,
                        expected: selected.version,
                        target: selected.id,
                        reason,
                        amount: action === "ban" ? hours : 0,
                      },
                      selected.id +
                        " · " +
                        selected.email +
                        (action === "ban"
                          ? " · " +
                            (hours ? hours + " h" : t("永久", "Permanent"))
                          : ""),
                    )
                  }
                >
                  {label(action)}
                </button>
              ))}
            </div>
          )}
          <button
            onClick={() => {
              select(undefined);
              reveal(undefined);
            }}
          >
            {t("关闭详情", "Close details")}
          </button>
        </section>
      )}
    </>
  );
}
