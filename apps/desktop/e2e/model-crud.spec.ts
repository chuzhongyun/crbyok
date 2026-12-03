import { expect, test, type Page } from "@playwright/test";
import { E2E_TOKEN, HARNESS_READY } from "./env";

const SECRET = "sk-e2e-must-never-surface";
const PROVIDER_NAME = "E2E Relay";
const PROVIDER_URL = "https://relay.example.com";
const MODEL_ONE = "deepseek-v4-pro";
const MODEL_TWO = "deepseek-v4-flash";
const RENAMED = "E2E 主力模型";

test.beforeEach(async ({ page }) => {
  // Only the CA precondition is served locally; see e2e/env.ts.
  await page.route("**/__byok-api__/api/v2/harness/cursor/status", (route) =>
    route.fulfill({ status: 200, json: HARNESS_READY }),
  );
});

async function openProviders(page: Page) {
  await page.goto(`./#/harness/cursor?token=${E2E_TOKEN}`);
  const onboarding = page.getByRole("dialog", { name: "欢迎使用 CR BYOK 2.0" });
  const appeared = await onboarding.waitFor({ state: "visible", timeout: 3000 }).then(() => true).catch(() => false);
  if (appeared) {
    await onboarding.getByRole("button", { name: "确认并开始使用" }).click();
    await expect(onboarding).toBeHidden();
  }
  await expect(page.getByRole("button", { name: "添加供应商" }).first()).toBeEnabled();
}

test("provider and model CRUD works end to end without exposing the credential", async ({ page }) => {
  await openProviders(page);
  await expect(page.getByText("还没有可供 Cursor 使用的供应商")).toBeVisible();

  const created = page.waitForResponse(
    (response) =>
      response.url().endsWith("/api/v2/providers") && response.request().method() === "POST",
  );
  await page.getByRole("button", { name: "添加供应商" }).first().click();
  // Detail/create view hides the global top-right takeover toggle bar.
  await expect(page.getByRole("switch", { name: "开启接管Cursor" })).toBeHidden();
  await page.getByRole("button", { name: "选择供应商图标" }).click();
  const iconDialog = page.getByRole("dialog", { name: "选择供应商图标" });
  await expect(iconDialog).toBeVisible();
  await iconDialog.getByTitle("DeepSeek").click();
  await expect(iconDialog).toBeHidden();
  await page.getByPlaceholder("例如：DeepSeek / 我的中转站").fill(PROVIDER_NAME);
  await page.getByPlaceholder("https://api.openai.com").fill(PROVIDER_URL);
  await page.locator('input[type="password"]').fill(SECRET);
  await page.getByRole("button", { name: "创建供应商", exact: true }).click();

  const createResponse = await created;
  expect(createResponse.status()).toBe(200);
  expect(createResponse.headers()["x-request-id"]).toBeTruthy();
  const createdBody = await createResponse.json();
  expect(createdBody.items).toHaveLength(1);
  expect(createdBody.items[0]).toMatchObject({
    name: PROVIDER_NAME,
    icon: "brand:deepseek",
    enabled: true,
    has_secret: true,
  });
  expect(JSON.stringify(createdBody)).not.toContain(SECRET);
  expect(await page.locator("body").innerText()).not.toContain(SECRET);
  expect(await page.evaluate(() => JSON.stringify(localStorage))).not.toContain(SECRET);

  // Add first and second models via manual model ID input in the detail view.
  for (const [modelId, expectedCount] of [[MODEL_ONE, 1], [MODEL_TWO, 2]] as const) {
    const synced = page.waitForResponse(
      (response) =>
        /\/api\/v2\/providers\/[^/]+\/models$/.test(new URL(response.url()).pathname)
        && response.request().method() === "PUT",
    );
    await page.getByPlaceholder("添加模型 ID…").fill(modelId);
    await page.getByRole("button", { name: "添加模型", exact: true }).click();
    const syncResponse = await synced;
    expect(syncResponse.status()).toBe(200);
    const syncedBody = await syncResponse.json();
    expect(syncedBody.models).toHaveLength(expectedCount);
  }
  await expect(page.getByRole("button", { name: MODEL_ONE })).toBeVisible();
  await expect(page.getByRole("button", { name: MODEL_TWO })).toBeVisible();

  // Reload to verify persistence on the full-width provider list view, toggle enabled switch, and drill into detail.
  await page.goto(`./?reload=1#/harness/cursor?token=${E2E_TOKEN}`);
  await expect(page.getByRole("button", { name: "添加供应商" }).first()).toBeEnabled();
  await expect(page.getByText(PROVIDER_NAME)).toBeVisible();
  await expect(page.getByText("relay.example.com")).toBeVisible();
  await expect(page.getByText("2 个模型")).toBeVisible();

  const toggledOff = page.waitForResponse(
    (response) =>
      /\/api\/v2\/providers\/[^/]+$/.test(new URL(response.url()).pathname)
      && response.request().method() === "PUT",
  );
  await page.getByRole("switch", { name: `启用供应商 ${PROVIDER_NAME}` }).click();
  expect((await toggledOff).status()).toBe(200);

  const toggledOn = page.waitForResponse(
    (response) =>
      /\/api\/v2\/providers\/[^/]+$/.test(new URL(response.url()).pathname)
      && response.request().method() === "PUT",
  );
  await page.getByRole("switch", { name: `启用供应商 ${PROVIDER_NAME}` }).click();
  expect((await toggledOn).status()).toBe(200);

  // Drill into provider detail view.
  await page.getByText(PROVIDER_NAME).click();
  await expect(page.getByRole("button", { name: MODEL_ONE })).toBeVisible();

  // Edit per-model overrides in the model settings modal.
  const updated = page.waitForResponse(
    (response) =>
      /\/api\/v2\/providers\/[^/]+\/models\/[^/]+$/.test(new URL(response.url()).pathname)
      && response.request().method() === "PUT",
  );
  await page.getByRole("button", { name: "模型设置", exact: true }).click();
  const settingsDialog = page.getByRole("dialog", { name: "模型设置" });
  await expect(settingsDialog).toBeVisible();
  await settingsDialog.getByPlaceholder(MODEL_ONE).fill(RENAMED);
  await settingsDialog.getByRole("button", { name: "保存", exact: true }).click();

  const updateResponse = await updated;
  expect(updateResponse.status()).toBe(200);
  expect(updateResponse.request().headers()["if-match"]).toBeTruthy();
  const updatedBody = await updateResponse.json();
  expect(updatedBody).toMatchObject({ display_name: RENAMED, tooltip_data: "" });
  expect(JSON.stringify(updatedBody)).not.toContain(SECRET);
  await settingsDialog.getByRole("button", { name: "关闭" }).or(settingsDialog.getByRole("button", { name: "取消" })).first().click();
  await expect(page.getByRole("button", { name: RENAMED })).toBeVisible();

  // Delete provider cascades its enabled models and returns to the empty gate.
  const deleted = page.waitForResponse(
    (response) =>
      /\/api\/v2\/providers\/[^/]+$/.test(new URL(response.url()).pathname)
      && response.request().method() === "DELETE",
  );
  await page.getByRole("button", { name: "删除供应商", exact: true }).click();
  const confirm = page.getByRole("alertdialog", { name: "删除供应商" });
  await confirm.getByRole("button", { name: "删除" }).click();

  const deleteResponse = await deleted;
  expect(deleteResponse.status()).toBe(204);
  expect(deleteResponse.headers().etag).toBeTruthy();
  await expect(page.getByText("还没有可供 Cursor 使用的供应商")).toBeVisible();
});

test("the startup marks exist and stay inside a generous ceiling", async ({ page }) => {
  await openProviders(page);

  const marks = await page.evaluate(() => ({
    bootstrap: performance.getEntriesByName("byok:app.bootstrap.start").length,
    ready: performance.getEntriesByName("byok:app.ready")[0]?.startTime ?? null,
    route: performance.getEntriesByName("byok:app.route.models").length,
  }));

  expect(marks.bootstrap).toBeGreaterThan(0);
  expect(marks.ready).not.toBeNull();
  expect(marks.ready!).toBeLessThan(10_000);
  expect(marks.route).toBeGreaterThan(0);
});
