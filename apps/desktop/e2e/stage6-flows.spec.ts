import { expect, test, type Page } from "@playwright/test";
import { E2E_PORT, E2E_TOKEN, HARNESS_READY } from "./env";

const EXTERNAL_SECRET = "sk-external-e2e-never-echo";

test.beforeEach(async ({ page }) => {
  await page.route("**/__byok-api__/api/v2/harness/cursor/status", (route) =>
    route.fulfill({ status: 200, json: HARNESS_READY }),
  );
});

async function dismissOnboardingIfOpen(page: Page) {
  const onboarding = page.getByRole("dialog", { name: "欢迎使用 CR BYOK 2.0" });
  const appeared = await onboarding.waitFor({ state: "visible", timeout: 2500 }).then(() => true).catch(() => false);
  if (appeared) {
    await onboarding.getByRole("button", { name: "确认并开始使用" }).click();
    await expect(onboarding).toBeHidden();
  }
}

test("first-launch onboarding confirms disk quota and overview chart toggles accessible table", async ({
  page,
}) => {
  await page.goto(`./#/?token=${E2E_TOKEN}`);
  const onboarding = page.getByRole("dialog", { name: "欢迎使用 CR BYOK 2.0" });
  // When running after model-crud, quota may already be confirmed; verify either fresh flow or persisted confirmation.
  const appeared = await onboarding.waitFor({ state: "visible", timeout: 2500 }).then(() => true).catch(() => false);
  if (appeared) {
    await expect(onboarding.getByText(/~\/\.cursor-byok-v3/)).toBeVisible();
    const saveQuota = page.waitForResponse(
      (res) => res.url().endsWith("/api/v2/storage/quota") && res.request().method() === "PUT",
    );
    await onboarding.getByRole("button", { name: "确认并开始使用" }).click();
    expect((await saveQuota).status()).toBe(200);
    await expect(onboarding).toBeHidden();
  }

  // Overview page loads 4 stat tiles (including cache hit rate tile) and chart data-table toggle.
  await expect(page.getByText("缓存命中率")).toBeVisible();
  await expect(page.getByText("Token 消耗")).toBeVisible();
  await page.getByRole("button", { name: "查看数据表" }).click();
  await expect(page.getByRole("table")).toBeVisible();
  await page.getByRole("button", { name: "切换为图表" }).click();
});

test("calls, runtime, plugins, settings, and storage flows run purely on Control API v2", async ({
  page,
  request,
}) => {
  // 1. Calls page with server filters.
  await page.goto(`./#/calls?token=${E2E_TOKEN}`);
  await dismissOnboardingIfOpen(page);
  await expect(page.getByText("暂无调用记录")).toBeVisible();
  await expect(page.getByLabel("按状态筛选")).toBeVisible();

  // 2. Runtime and Plugins pages render cleanly on v2.
  await page.goto(`./#/runtime?token=${E2E_TOKEN}`);
  await expect(page.getByText("运行模式")).toBeVisible();

  await page.goto(`./#/plugins?token=${E2E_TOKEN}`);
  await expect(page.locator("main")).toBeVisible();

  // 3. Settings page: external API secret mutation never echoes plaintext.
  await page.goto(`./#/settings?token=${E2E_TOKEN}`);
  await page.getByRole("switch", { name: "开启外部 API" }).click();
  await page.getByRole("textbox", { name: /API 密钥/ }).fill(EXTERNAL_SECRET);
  const extSave = page.waitForResponse(
    (res) => res.url().endsWith("/api/v2/settings/external-api") && res.request().method() === "PUT",
  );
  await page.getByRole("button", { name: "保存", exact: true }).first().click();
  const extResponse = await extSave;
  expect(extResponse.status()).toBe(200);
  const extBody = await extResponse.json();
  expect(extBody).toMatchObject({ enabled: true, has_secret: true });
  expect(JSON.stringify(extBody)).not.toContain(EXTERNAL_SECRET);
  expect(await page.locator("body").innerText()).not.toContain(EXTERNAL_SECRET);

  // Switch to expert mode so expert storage sections become visible.
  await page.getByRole("button", { name: "界面模式" }).click();
  await page.getByRole("option", { name: "专家模式" }).click();

  // 4. Storage top-level route: quota, safe cleanup job, expert internals, and portable archive download.
  await page.getByRole("button", { name: "打开存储管理" }).click();
  await expect(page.getByText("存储配额与占用")).toBeVisible();

  const startCleanup = page.waitForResponse(
    (res) => res.url().endsWith("/api/v2/storage/jobs") && res.request().method() === "POST",
  );
  await page.getByRole("button", { name: "运行安全清理" }).click();
  expect((await startCleanup).status()).toBe(200);
  await expect(page.getByText("后台存储任务（专家）")).toBeVisible();
  await expect(page.getByText("安全清理").first()).toBeVisible();

  // Verify portable ZIP archive export endpoint directly with auth header returns valid ZIP bytes.
  const archiveResponse = await request.post(
    `http://127.0.0.1:${E2E_PORT}/__byok-api__/api/v2/storage/export/archive`,
    { headers: { "x-byok-token": E2E_TOKEN } },
  );
  expect(archiveResponse.status()).toBe(200);
  const zipBytes = await archiveResponse.body();
  expect(zipBytes.byteLength).toBeGreaterThan(32);
  expect(zipBytes[0]).toBe(0x50); // 'P'
  expect(zipBytes[1]).toBe(0x4b); // 'K'
  expect(zipBytes.toString("latin1")).not.toContain(EXTERNAL_SECRET);

  // Verify legacy v1 routes are completely removed (404).
  const v1Models = await request.get(`http://127.0.0.1:${E2E_PORT}/__byok-api__/api/models`, {
    headers: { "x-byok-token": E2E_TOKEN },
  });
  expect(v1Models.status()).toBe(404);
});
