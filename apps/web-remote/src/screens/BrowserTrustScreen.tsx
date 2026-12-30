import { browserName } from "./browserName";
import { identityAction } from "../connection/identityAction";
import { tr } from "../i18n";
import type { Connection } from "../connection/state";
import { useState } from "react";
export function BrowserTrustScreen({ connection }: { connection: Connection }) {
  const [failed, fail] = useState(false);
  const [label, set] = useState(browserName);
  const { me, status } = connection.get();
  return (
    <section className="enroll">
      <h2>{tr("登记此浏览器")}</h2>
      {!me?.root ? (
        <p>{tr("请先在桌面端绑定第一台电脑。")}</p>
      ) : me.browser_id || !me.recent ? (
        <>
          <button
            onClick={() =>
              void identityAction(me, "reauthenticate").catch(() => fail(true))
            }
          >
            {tr("重新验证")}
          </button>
          {failed && <p role="alert">{tr("平台暂不可用")}</p>}
        </>
      ) : (
        <>
          <p>{tr("可在下方选择在线电脑，向该电脑申请访问。")}</p>
          <details>
            <summary>{tr("使用恢复文件登记")}</summary>
            <p>{tr("将授予此浏览器账号级访问权限。文件只在本机读取。")}</p>
            <label>
              {tr("浏览器名称")}{" "}
              <input
                value={label}
                onBlur={() => { if (!label.trim()) set(browserName()); }}
                maxLength={64}
                onChange={(e) => set(e.target.value)}
              />
            </label>
            <label>
              {tr("恢复文件")}{" "}
              <input
                type="file"
                accept=".crbyok"
                disabled={!label.trim() || status === "verifying"}
                onChange={(e) => {
                  const file = e.target.files?.[0];
                  if (file) void connection.register(file, label.trim());
                  e.target.value = "";
                }}
              />
            </label>
          </details>
        </>
      )}
    </section>
  );
}
