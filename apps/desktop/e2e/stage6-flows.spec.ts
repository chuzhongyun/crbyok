import { confirmClientsIfNeeded } from "./client-selection";
import { expect, test } from "@playwright/test";
import { E2E_PORT, E2E_TOKEN, HARNESS_READY } from "./env";

const EXTERNAL_SECRET = "sk-external-e2e-never-echo";

test.beforeEach(async ({ page }) => {
  const notice = page.getByRole("button", { name: "我知道了", exact: true });
  await page.addLocatorHandler(notice, () => notice.click());
  await page.route("**/__byok-api__/api/v2/harness/cursor/status", (route) =>
    route.fulfill({ status: 200, json: HARNESS_READY }),
  );
});



test("setup previews disk quota without applying it and usage toggles accessible table", async ({page}) => {
  const quotaWrites: string[] = [];
  page.on("request", req => {
    if(req.method() === "PUT" && req.url().endsWith("/storage/quota")) quotaWrites.push(req.url());
  });
  const response = page.waitForResponse(res=>res.url().endsWith("/storage/quota") && res.request().method()==="GET");
  await page.goto(`./#/setup?token=${E2E_TOKEN}`);
  const quota=await (await response).json();
  const main=page.locator("main");
  await main.getByRole("button",{name:/Cursor/}).first().click();
  await main.getByRole("button",{name:/快速配置/}).click();
  await main.getByRole("button",{name:"开始配置",exact:true}).click();
  if(quota.enabled && quota.configured_limit_bytes == null) {
    await expect(main.getByText(/建议存储上限/)).toBeVisible();
    await main.getByRole("button",{name:"高级设置",exact:true}).click();
    await expect(page.getByLabel("确认磁盘配额（GiB）")).toBeVisible();
    await page.keyboard.press("Escape");
  }
  expect(quotaWrites).toHaveLength(0);
  await page.getByRole("link", { name: "用量统计",exact:true }).click();
  // Overview page loads 4 stat tiles (including cache hit rate tile) and chart data-table toggle.
  await expect(page.getByText("缓存命中率")).toBeVisible();
  await expect(page.getByText("Token 消耗")).toBeVisible();
  await page.getByRole("button", { name: "查看数据表" }).first().click();
  await expect(page.getByRole("table").first()).toBeVisible();
  await page.getByRole("button", { name: "切换为图表" }).click();
});

test("calls, runtime, plugins, settings, and storage flows run purely on Control API v2", async ({
  page,
  request,
}) => {
  // 1. Calls page with server filters.
  await page.goto(`./#/calls?token=${E2E_TOKEN}`);
  await confirmClientsIfNeeded(page);
  await expect(page.getByText("暂无调用记录")).toBeVisible();
  await expect(page.getByLabel("按状态筛选")).toBeVisible();

  // 2. Runtime mode is in advanced settings.
  await page.goto(`./#/settings?token=${E2E_TOKEN}`);
  await page.getByRole("button", { name: "运行与诊断", exact: true }).click();
  await expect(page.getByText("运行模式与诊断")).toBeVisible();

  await page.goto(`./#/plugins?token=${E2E_TOKEN}`);
  await expect(page.locator("main")).toBeVisible();

  // 3. The API service never echoes plaintext secrets.
  await page.goto(`./#/api-service?token=${E2E_TOKEN}`);
  await page.getByRole("switch", { name: "开启外部 API" }).click();
  await page.locator('input[type="password"]:visible').first().fill(EXTERNAL_SECRET);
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
  await page.getByRole("link", { name: "设置", exact: true }).click();
  await page.getByRole("button", { name: "界面模式" }).click();
  await page.getByRole("option", { name: "专家模式" }).click();

  // 4. Storage settings: quota, safe cleanup job, expert internals, and portable archive download.
  await page.getByRole("button", { name: "存储与数据", exact: true }).click();
  await expect(page.getByText("存储总览与配额")).toBeVisible();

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
