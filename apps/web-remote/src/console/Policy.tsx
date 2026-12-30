import { useState } from "react";
import { label, t } from "./text";
import type { Staff, Action, Settings } from "./api";
export function Policy({
  me,
  data,
  act,
  security,
}: {
  me: Staff;
  data: Settings;
  act: (input: Action, description: string) => void;
  security: boolean;
}) {
  const [hours, change] = useState(data.max_hours),
    [message, edit] = useState(data.announcement);
  const owner = me.role === "owner";
  const actions = security
    ? [data.stopped ? "resume" : "stop", "sign_out_all", "session_limit"]
    : [
        data.maintenance ? "normal" : "maintenance",
        data.accepting ? "close_admission" : "open_admission",
        "announcement",
      ];
  return (
    <>
      <p>
        {security
          ? t(
              "紧急停用会中断远控。全站退出需第二位管理员复核。",
              "Stopping access disconnects users. Global sign-out requires a second reviewer.",
            )
          : t(
              "暂停接入仅限制新用户使用服务，注册页面仍可访问。",
              "Pausing admissions restricts new users. Registration stays available.",
            )}
      </p>
      {actions.map((action) => (
        <section key={action}>
          <h2>{label(action)}</h2>
          {action === "session_limit" && (
            <label>
              {t("小时", "Hours")}{" "}
              <input
                type="number"
                min="1"
                max="720"
                value={hours}
                onChange={(e) => change(Number(e.target.value))}
              />
            </label>
          )}
          {action === "announcement" && (
            <label>
              {t(
                "纯文本，留空撤下公告",
                "Plain text. Leave empty to unpublish.",
              )}
              <input
                value={message}
                maxLength={240}
                onChange={(e) => edit(e.target.value)}
              />
            </label>
          )}
          <button
            disabled={
              !me.recent ||
              (!owner &&
                ["resume", "normal", "open_admission", "sign_out_all"].includes(
                  action,
                ))
            }
            onClick={() =>
              act(
                {
                  action,
                  expected: data.revision,
                  reason: security ? "security" : "maintenance",
                  message: action === "announcement" ? message : "",
                  amount: action === "session_limit" ? hours : 0,
                },
                t("全站", "Site-wide") +
                  (action === "announcement"
                    ? " · " + message
                    : action === "session_limit"
                      ? " · " + hours + " h"
                      : ""),
              )
            }
          >
            {t("检查并确认", "Review")}
          </button>
        </section>
      ))}
    </>
  );
}
