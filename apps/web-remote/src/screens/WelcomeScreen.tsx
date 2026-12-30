import { useState } from "react";
import { currentLocale, tr } from "../i18n";
import { Mark } from "../components/Mark";
export function WelcomeScreen() {
  const [remember, set] = useState(false);
  const enter = (kind: "login" | "register" | "recover") => {
    const query = new URLSearchParams({
      remember: String(remember),
      locale: currentLocale(),
    });
    location.assign(`/auth/${kind}?${query}`);
  };
  return (
    <section className="entry">
      <Mark className="symbol" />
      <h1>{tr("登录 Web 远控")}</h1>
      <p>
        {tr("在浏览器中连接你的电脑，查看会话、发送消息，接着完成手头的工作。")}
      </p>
      <label>
        <input
          type="checkbox"
          checked={remember}
          onChange={(e) => set(e.target.checked)}
        />{" "}
        {tr("在此设备保持登录")}
      </label>
      <button className="primary" onClick={() => enter("login")}>
        {tr("登录")}
        <span aria-hidden="true">→</span>
      </button>
      <footer>
        <button onClick={() => enter("register")}>{tr("注册账号")}</button>
        <button onClick={() => enter("recover")}>{tr("找回密码")}</button>
      </footer>
      <details>
        <summary>{tr("首次连接")}</summary>
        <p>
          {tr(
            "使用与电脑相同的账号。首次使用请先在桌面端绑定电脑并保存恢复文件。",
          )}
        </p>
        <ol>
          <li>{tr("在桌面端登录并绑定电脑")}</li>
          <li>{tr("在此登录，选择电脑并验证浏览器")}</li>
        </ol>
        <small>{tr("电脑掌握授权，连接端到端加密。")}</small>
      </details>
    </section>
  );
}
