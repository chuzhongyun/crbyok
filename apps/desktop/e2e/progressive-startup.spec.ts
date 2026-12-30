import { expect, test, type Page } from "@playwright/test";
import { E2E_TOKEN } from "./env";

const meta = "**/__byok-api__/api/v2/meta";
const open = (page: Page, path = "/") => page.goto(`./#${path}?token=${E2E_TOKEN}`);
function watch(page: Page) {
  const requests: string[] = [];
  page.on("request", request => {
    const path = new URL(request.url()).pathname;
    if (path.includes("/api/v2/") && !path.endsWith("/meta")) requests.push(path);
  });
  return requests;
}

test("navigation and appearance are live before verification and keep their focus", async ({ page }) => {
  const business = watch(page);
  let resume!: () => void;
  const waiting = new Promise<void>(resolve => { resume = resolve; });
  await page.route(meta, async route => { await waiting; await route.continue(); });
  await page.route("**/settings/sidebar-clients", route => route.fulfill({ json: { pending: true, items: [{ client: "cursor", visible: true }] } }));
  await open(page);
  const nav = page.getByRole("navigation");
  const shell = await nav.elementHandle();
  for (const path of ["calls", "providers", "plugins", "remote", "settings"]) {
    const link = nav.locator(`a[href="#/${path}"]`);
    await link.click();
    await expect(link).toHaveAttribute("aria-current", "page");
  }
  const theme = page.getByRole("button", { name: "默认暗色" });
  await theme.click();
  await expect(theme).toHaveAttribute("aria-pressed", "true");
  await expect(nav.getByRole("button", { name: "正在连接本地服务" })).toBeVisible();
  expect(business).toEqual([]);
  await theme.focus();
  resume();
  await expect.poll(() => business.length).toBeGreaterThan(0);
  await expect(nav.getByRole("button", { name: "正在连接本地服务" })).toHaveCount(0);
  await expect(theme).toBeFocused();
  expect(await shell?.evaluate(node => node.isConnected)).toBe(true);
  await expect(page).toHaveURL(/#\/settings$/);
  await expect(nav.getByRole("link", { name: "添加客户端" })).toBeVisible();
  await expect(nav.locator('a[href^="#/harness"]')).toHaveCount(0);
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await expect(page.getByText("首次启动需要初始化数据库，通常很快完成。")).toHaveCount(0);
});

test("a 15 second wait across the request timeout cannot start business traffic", async ({ page }) => {
  const business = watch(page);
  await page.addInitScript(() => localStorage.setItem("crbyok:web:skip-welcome", "true"));
  let until = 0;
  let attempts = 0;
  await page.route(meta, async route => {
    attempts++;
    until ||= Date.now() + 15000;
    await new Promise(resolve => setTimeout(resolve, Math.max(0, until - Date.now())));
    await route.continue().catch(() => {});
  });
  await open(page);
  await expect(page.getByRole("button", { name: "连接时间较长" })).toBeVisible({ timeout: 12500 });
  await page.getByRole("link", { name: "设置" }).click();
  await expect.poll(() => attempts).toBeGreaterThan(1);
  await page.getByRole("button", { name: "默认亮色" }).click();
  expect(business).toEqual([]);
  await expect.poll(() => business.length).toBeGreaterThan(0);
  await expect(page.getByRole("button", { name: "默认亮色" })).toHaveAttribute("aria-pressed", "true");
});

for (const fault of ["403", "schema", "instance"]) {
  test(`${fault} blocks all business requests and leaves local settings available`, async ({ page }) => {
    const business = watch(page);
    await page.route(meta, async route => {
      if (fault === "403") return route.fulfill({ status: 403, json: { error: { message: "sensitive-error" } } });
      const response = await route.fetch();
      const data = await response.json();
      if (fault === "schema") data.schema_hash = "different";
      else data.backend_instance_id = " ";
      await route.fulfill({ response, json: data });
    });
    await open(page, "/settings");
    await page.getByRole("button", { name: fault === "403" ? /无法验证/ : /版本不一致/ }).click();
    await expect(page.getByRole("button", { name: "重试", exact: true })).toBeVisible();
    await expect(page.locator("body")).not.toContainText("sensitive-error");
    await page.keyboard.press("Escape");
    await page.getByRole("button", { name: "默认暗色" }).click();
    expect(business).toEqual([]);
  });
}

test("details keep their own connection status without the main shell", async ({ page }) => {
  await page.route(meta, route => route.fulfill({ status: 403 }));
  await open(page, "/calls/test");
  await expect(page.getByRole("button", { name: /无法验证/ })).toBeVisible();
  await expect(page.getByRole("navigation")).toHaveCount(0);
});

test("home only shows real metrics and does not wait for remote status", async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem("crbyok:web:skip-welcome", "true"));
  let release!: () => void;
  const wait = new Promise<void>(resolve => { release = resolve; });
  const requests: boolean[] = [];
  await page.route("**/api/v2/**", async route => {
    const path = new URL(route.request().url()).pathname;
    if (path.includes("/remote/") || path.includes("/plugins")) return;
    if (path.includes("/overview")) {
      const bounded = new URL(route.request().url()).searchParams.has("start_ms");
      requests.push(bounded);
      if (!bounded) return;
      await wait;
    }
    await route.continue();
  });
  await open(page);
  const label = page.getByText("模型调用", { exact: true });
  await expect(label).toBeVisible();
  const value = label.locator("..").locator("b");
  await expect(value).toHaveText("—");
  await expect.poll(() => requests).toEqual([true]);
  release();
  await expect(value).toHaveText(/^\d[\d,]*$/);
  expect(requests).toEqual([true]);
});

test("a local language edit before verification only syncs the last language and keeps the menu open", async ({ page }) => {
  const business = watch(page);
  let resume!: () => void;
  const waiting = new Promise<void>(resolve => { resume = resolve; });
  await page.route(meta, async route => { await waiting; await route.continue(); });
  await page.route("**/settings/sidebar-clients", route => route.fulfill({ json: { pending: true, items: [{ client: "cursor", visible: true }] } }));
  const synced: string[] = [];
  await page.route("**/settings/cursor-errors", async route => {
    if (route.request().method() === "PUT") {
      const body = route.request().postDataJSON();
      synced.push(body.interface_locale);
      await route.fulfill({ json: body });
    } else await route.continue();
  });
  await open(page, "/settings");
  for (const [name, option, theme] of [
    ["界面语言", "English", "Default dark"],
    ["Display language", "Português (Brasil)", "Escuro padrão"],
    ["Idioma da interface", "简体中文", "默认暗色"],
  ]) {
    await page.getByRole("button", { name, exact: true }).click();
    await page.getByRole("option", { name: option, exact: true }).click();
    await expect(page.getByRole("button", { name: theme })).toBeVisible();
  }
  await page.getByRole("button", { name: "界面语言", exact: true }).click();
  expect(business).toEqual([]);
  resume();
  await expect.poll(() => synced).toEqual(["zh-CN"]);
  await expect(page.getByRole("listbox")).toBeVisible();
  await expect(page.getByRole("dialog")).toHaveCount(0);
});

test("a failed sidebar read never shows all clients and can be retried independently", async ({ page }) => {
  let attempts = 0;
  await page.route("**/settings/sidebar-clients", route => ++attempts === 1
    ? route.fulfill({ status: 503 })
    : route.fulfill({ json: { pending: false, items: [{ client: "cursor", visible: true }] } }));
  await page.addInitScript(() => localStorage.setItem("crbyok:web:skip-welcome", "true"));
  await open(page);
  const retry = page.getByRole("button", { name: /侧边栏读取失败/ });
  await expect(retry).toBeVisible();
  await expect(page.locator('nav a[href^="#/harness"]')).toHaveCount(0);
  await retry.click();
  await expect(page.locator('nav a[href="#/harness/cursor"]')).toBeVisible();
  await expect(page.locator('nav a[href^="#/harness"]')).toHaveCount(1);
  expect(attempts).toBe(2);
});

test("slow-start navigation fits compact and full-width windows", async ({ page }) => {
  await page.route(meta, route => route.abort());
  await open(page);
  const status = page.getByRole("button", { name: "正在连接本地服务" });
  await expect(status).toBeVisible();
  for (const width of [740, 820, 1199, 1440]) {
    await page.setViewportSize({ width, height: 558 });
    await expect(page.getByRole("link", { name: "设置" })).toBeInViewport();
    await expect(status).toBeInViewport();
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
    if (width <= 870) await expect(status.locator("span")).toBeHidden();
    else await expect(status.locator("span")).toBeVisible();
  }
});

test("overview metrics stay usable while the chart module is loading", async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem("crbyok:web:skip-welcome", "true"));
  let release!: () => void;
  const waiting = new Promise<void>(resolve => { release = resolve; });
  const chart = "**/DailyTokenUsageChart-*.js";
  await page.route(chart, async route => { await waiting; await route.continue(); });
  const requested = page.waitForRequest(chart);
  try {
    await open(page, "/usage");
    await requested;
    await expect(page.getByRole("region", { name: "调用统计" })).toBeVisible();
    await expect(page.getByRole("link", { name: "查看调用记录" })).toBeVisible();
    await expect(page.getByRole("region", { name: "Token 用量趋势" })).toHaveCount(0);
  } finally {
    release();
  }
  await expect(page.getByRole("region", { name: "Token 用量趋势" })).toBeVisible();
});
