import en from "./en.json";
let english = false;
export function currentLocale() {
  return english ? "en" : "zh-CN";
}
export function initialLocale() {
  try {
    const saved = localStorage.getItem("crbyok-locale");
    return (
      saved === "en" ||
      (saved !== "zh-CN" && navigator.language.startsWith("en"))
    );
  } catch {
    return navigator.language.startsWith("en");
  }
}
export function setLocale(value: boolean) {
  english = value;
  document.documentElement.lang = currentLocale();
  document.title = tr("Web 远控") + " · CR BYOK";
}
export function saveLocale(value: boolean) {
  setLocale(value);
  try {
    localStorage.setItem("crbyok-locale", currentLocale());
  } catch {
    /* preferences are optional */
  }
}
export function tr(key: keyof typeof en) {
  return english ? en[key] : key;
}
