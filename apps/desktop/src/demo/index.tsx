const params = new URLSearchParams(window.location.search);
const locale = params.get("locale") === "en-US" ? "en-US" : params.get("locale") === "pt-BR" ? "pt-BR" : "zh-CN";
const theme = params.get("theme") === "default-light" ? "default-light" : "default-dark";

document.documentElement.dataset.platform = "macos";
localStorage.setItem("crbyok.locale", locale);
localStorage.setItem("crbyok.theme", theme);

// Initialize preferences before the demo catalog imports client labels.
void import("./api").then(({ installDemoApi }) => {
  installDemoApi();
  return import("../index");
});
