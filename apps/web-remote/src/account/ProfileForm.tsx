import { useState } from "react";
import { tr, currentLocale } from "../i18n";
import { request, type Me } from "../connection/account";
export type Profile = {
  email: string | null;
  verified: boolean;
  nickname: string;
  theme?: string;
  locale?: string;
};
export function ProfileForm({
  me,
  data,
  dark,
  preferences,
}: {
  me: Me;
  data: Profile;
  dark: boolean;
  preferences: (dark: boolean, english: boolean) => void;
}) {
  const [nickname, name] = useState(data.nickname);
  const [theme, setTheme] = useState(data.theme ?? (dark ? "dark" : "light"));
  const [locale, setLocale] = useState(data.locale ?? currentLocale());
  const [feedback, setFeedback] = useState("");
  const [busy, setBusy] = useState(false);
  return (
    <form
      onSubmit={async (e) => {
        e.preventDefault();
        setBusy(true);
        setFeedback("");
        try {
          await request(
            "account/profile",
            me,
            { nickname, theme, locale },
            undefined,
            "PATCH",
          );
          preferences(theme === "dark", locale === "en");
          setFeedback(tr("偏好已更新"));
        } catch {
          setFeedback(tr("平台暂不可用"));
        } finally {
          setBusy(false);
        }
      }}
    >
      <p>
        {data.verified
          ? tr("已验证邮箱") + " · " + data.email
          : tr("请重新登录以同步邮箱")}
      </p>
      <label>
        {tr("昵称")}{" "}
        <input
          value={nickname}
          maxLength={64}
          onChange={(e) => name(e.target.value)}
        />
      </label>
      <label>
        {tr("语言")}{" "}
        <select value={locale} onChange={(e) => setLocale(e.target.value)}>
          <option value="zh-CN">简体中文</option>
          <option value="en">English</option>
        </select>
      </label>
      <label>
        {tr("外观")}{" "}
        <select value={theme} onChange={(e) => setTheme(e.target.value)}>
          <option value="light">{tr("浅色模式")}</option>
          <option value="dark">{tr("深色模式")}</option>
        </select>
      </label>
      <button className="primary" disabled={busy}>
        {tr("保存偏好")}
      </button>
      <p role="status">{feedback}</p>
    </form>
  );
}
