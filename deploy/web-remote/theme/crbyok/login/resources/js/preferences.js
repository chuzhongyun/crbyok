// Staff and user pages share a theme bundle but never share stored preferences.
const staffPage = location.pathname.startsWith("/realms/crbyok-staff/");
try {
  const preferences = staffPage ? sessionStorage : localStorage;
  const theme = preferences.getItem(
    staffPage ? "crbyok-console-theme" : "crbyok-theme",
  );
  if (theme === "dark" || theme === "light")
    document.documentElement.dataset.theme = theme;
  if (new URLSearchParams(location.search).has("kc_locale")) {
    const locale = document.documentElement.lang;
    if (locale === "zh-CN" || locale === "en")
      preferences.setItem(
        staffPage ? "crbyok-console-language" : "crbyok-locale",
        locale,
      );
  }
} catch {
  // Storage can be disabled. The form and native locale menu still work.
}
if (staffPage)
  document.addEventListener("DOMContentLoaded", () => {
    const chinese = document.documentElement.lang.startsWith("zh");
    const label = chinese ? "网站管理" : "Site administration";
    document.title = "CR BYOK · " + label;
    const set = (selector, value) => {
      const element = document.querySelector(selector);
      if (element) element.textContent = value;
    };
    set("#kc-header-wrapper b", label);
    set(
      "#kc-header-wrapper span",
      chinese
        ? "仅限获授权的员工。请使用独立的员工账号。"
        : "Authorized staff only. Use your staff account.",
    );
    if (document.querySelector("#kc-form-login #password")) {
      // With an existing SSO identity Keycloak renders the account and
      // restart link instead of a heading. Keep both intact during reauth.
      const account = document.getElementById("kc-username");
      if (!document.getElementById("kc-page-title") && account) {
        const heading = document.createElement("h1");
        heading.id = "kc-page-title";
        account.before(heading);
      }
      set("#kc-page-title", chinese ? "管理员登录" : "Staff sign-in");
    }
  });
