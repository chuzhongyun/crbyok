import { confirmClientsIfNeeded } from "./client-selection";
import { expect, test, type Page } from "@playwright/test";
import { E2E_TOKEN, HARNESS_READY } from "./env";

const SECRET = "sk-e2e-must-never-surface";
const PROVIDER_NAME = "E2E Relay";
const PROVIDER_URL = "https://relay.example.com";
const MODEL_ONE = "deepseek-v4-pro";
const MODEL_TWO = "deepseek-v4-flash";
const RENAMED = "E2E 主力模型";

test.beforeEach(async ({ page }) => {
  const notice = page.getByRole("button", { name: "我知道了", exact: true });
  await page.addLocatorHandler(notice, () => notice.click());
  // Only the CA precondition is served locally; see e2e/env.ts.
  await page.route("**/__byok-api__/api/v2/harness/cursor/status", (route) =>
    route.fulfill({ status: 200, json: HARNESS_READY }),
  );
});

async function openProviders(page: Page) {
  await page.goto(`./#/providers?token=${E2E_TOKEN}`);
  await confirmClientsIfNeeded(page);
  await expect(page.getByRole("button", { name: "添加供应商" }).first()).toBeEnabled();
}

test("provider drawer keeps one fixed header below the window drag region", async ({ page }) => {
  await page.setViewportSize({ width: 1024, height: 820 });
  await openProviders(page);
  await page.getByRole("button", { name: "添加供应商" }).first().click();
  const drawer = page.getByRole("dialog", { name: "添加供应商", exact: true });
  const header = drawer.locator(":scope > header");
  const create = header.getByRole("button", { name: "创建供应商" });
  const split = header.getByRole("button", { name: "并排编辑" });
  await expect(create).toBeVisible();
  await expect(split).toBeHidden();
  expect(await drawer.boundingBox()).toMatchObject({ y: 0, height: 820 });
  const drag = drawer.locator("..").locator(":scope > [data-tauri-drag-region]");
  expect((await create.boundingBox())!.y).toBeGreaterThanOrEqual((await drag.boundingBox())!.height);

  const name = drawer.getByPlaceholder("例如：DeepSeek / 我的中转站");
  await name.fill("测试草稿");
  await page.setViewportSize({ width: 820, height: 558 });
  await expect(split).toBeHidden();
  await expect(name).toHaveValue("测试草稿");
  const position = await header.boundingBox();
  await drawer.getByRole("button", { name: "选择供应商图标" }).scrollIntoViewIfNeeded();
  expect(await header.boundingBox()).toEqual(position);
  await expect(create).toBeInViewport();
});

test("provider editor switches between a centered modal and an interactive split view", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 820 });
  await openProviders(page);
  await page.getByRole("button", { name: "添加供应商" }).first().click();
  const editor = page.getByRole("dialog", { name: "添加供应商", exact: true });
  const main = page.getByRole("main");
  const name = editor.getByPlaceholder("例如：DeepSeek / 我的中转站");
  const split = editor.getByRole("button", { name: "并排编辑" });
  const float = editor.getByRole("button", { name: "浮层" });
  const right = (element: typeof main) => element.evaluate((el) => el.getBoundingClientRect().right);
  await name.fill("测试草稿");
  const initial = (await editor.boundingBox())!;
  expect(initial.x + initial.width / 2).toBeCloseTo(640);
  expect(await right(main)).toBeCloseTo(1280);

  await split.click();
  await expect(editor).toHaveAttribute("aria-modal", "false");
  expect(await right(editor)).toBeCloseTo(1280);
  expect(await right(main)).toBeCloseTo((await editor.boundingBox())!.x, 0);
  const heading = main.getByRole("heading", { name: "供应商", exact: true });
  await heading.click();
  await expect(name).toHaveValue("测试草稿");
  const menu = page.getByRole("navigation", { name: "主菜单" });
  await menu.getByRole("button", { name: "切换侧栏" }).focus();
  await page.keyboard.press("Tab");
  await expect(menu.locator(":focus")).toHaveCount(1);

  await page.setViewportSize({ width: 1179, height: 820 });
  await expect(float).toBeHidden();
  await expect(editor).toHaveAttribute("aria-modal", "true");
  await expect(editor).toBeFocused();
  expect(await right(main)).toBeCloseTo(1179);
  await page.setViewportSize({ width: 1280, height: 820 });
  await expect(float).toBeVisible();
  expect(await right(main)).toBeCloseTo((await editor.boundingBox())!.x, 0);

  const icon = editor.getByRole("button", { name: "选择供应商图标" });
  await icon.click();
  await page.keyboard.press("Escape");
  await expect(icon).toBeFocused();
  await expect(page.getByRole("dialog", { name: "选择供应商图标" })).toBeHidden();
  await float.click();
  await expect(editor).toHaveAttribute("aria-modal", "true");
  expect(await editor.boundingBox()).toEqual(initial);
  expect(await right(main)).toBeCloseTo(1280);
  await expect(name).toHaveValue("测试草稿");
});

test("provider and model CRUD works end to end without exposing the credential", async ({ page }) => {
  await openProviders(page);
  await expect(page.getByText("尚未配置任何供应商")).toBeVisible();

  const created = page.waitForResponse(
    (response) =>
      response.url().endsWith("/api/v2/providers") && response.request().method() === "POST",
  );
  await page.getByRole("button", { name: "添加供应商" }).first().click();
  await expect(page.getByRole("button", { name: "添加供应商" })).toBeHidden();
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
  await page.goto(`./?reload=1#/providers?token=${E2E_TOKEN}`);
  await expect(page.getByRole("button", { name: "添加供应商" }).first()).toBeEnabled();
  const providerRow = page.getByRole("button").filter({ hasText: PROVIDER_NAME }).filter({ hasText: "relay.example.com" });
  await expect(providerRow).toBeVisible();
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

  await page.getByRole("button",{name:`删除供应商「${PROVIDER_NAME}」`}).click();
  await page.getByRole("alertdialog").getByRole("button",{name:"取消",exact:true}).last().click();

  // Drill into provider detail view.
  await providerRow.click();
  await page.getByRole("tab", {name:"模型管理"}).click();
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

  // The shared model directory edits the same object and joins a group through a draft only.
  await page.keyboard.press("Escape");
  await page.getByRole("link",{name:"模型管理",exact:true}).click();
  await expect(page.getByPlaceholder("搜索模型")).toBeVisible();
  await expect(page.getByRole("button",{name:new RegExp(PROVIDER_NAME)})).toHaveAttribute("aria-expanded","true");
  await page.getByRole("button",{name:new RegExp(RENAMED)}).click();
  await expect(settingsDialog).toBeVisible();
  await settingsDialog.getByRole("button",{name:"加入路由组"}).click();
  await page.getByRole("button",{name:"新建路由组",exact:true}).click();
  const groupName=page.getByRole("textbox",{name:"名称",exact:true});
  await groupName.fill("仅草稿");
  await page.getByRole("button",{name:"高级",exact:true}).click();
  await page.getByText("切换与等待",{exact:false}).first().click();
  await expect(page.locator('[data-focus="rate-limit"]')).toBeVisible();
  await page.getByRole("button",{name:"成员与范围"}).click();
  await expect(groupName).toHaveValue("仅草稿");
  // The editor is behind its own confirmation. Each click dismisses one layer.
  const picker = page.getByRole("button", { name: /再加一个模型/ });
  await picker.click();
  await expect(picker).toHaveAttribute("aria-expanded", "true");
  await page.mouse.click(30, 160);
  await expect(picker).toHaveAttribute("aria-expanded", "false");
  await expect(page.getByRole("alertdialog")).toHaveCount(0);
  await page.mouse.click(30, 160);
  const leave = page.getByRole("alertdialog", { name: "有未保存修改" });
  await expect(leave).toBeVisible();
  await page.mouse.click(30, 160);
  await expect(leave).toBeHidden();
  await expect(groupName).toHaveValue("仅草稿");
  await page.keyboard.press("Escape");
  await page.getByRole("alertdialog").getByRole("button",{name:"放弃修改"}).click();
  await page.getByRole("link",{name:"供应商与账号",exact:true}).click();
  await providerRow.click();

  // Delete provider cascades its enabled models and returns to the empty gate.
  const deleted = page.waitForResponse(
    (response) =>
      /\/api\/v2\/providers\/[^/]+$/.test(new URL(response.url()).pathname)
      && response.request().method() === "DELETE",
  );
  await expect(page.getByRole("tab",{name:"连接配置"})).toHaveAttribute("aria-selected","true");
  await page.getByRole("button", { name: "删除供应商", exact: true }).click();
  const confirm = page.getByRole("alertdialog", { name: "删除供应商" });
  await confirm.getByRole("button", { name: "删除" }).click();

  const deleteResponse = await deleted;
  expect(deleteResponse.status()).toBe(204);
  expect(deleteResponse.headers().etag).toBeTruthy();
  await expect(page.getByText("尚未配置任何供应商")).toBeVisible();

  const nav = page.getByRole("navigation", { name: "主菜单" });
  const main = page.getByRole("main");
  const deletion = main.getByText(PROVIDER_NAME + " · 删除供应商");
  await nav.getByRole("link", { name: "操作历史" }).click();
  await expect(deletion).toHaveCount(1);
  await expect(main.getByText(PROVIDER_NAME + " · 供应商已创建")).toBeVisible();
  await main.getByPlaceholder("搜索").fill("删除供应商");
  await expect(main.getByRole("button", { name: "彻底删除" })).toBeDisabled();
  await main.getByRole("button", { name: "预览恢复" }).last().click();
  await expect(page.getByRole("dialog", { name: "预览恢复" })).toBeVisible();
  await page.mouse.click(30, 160);
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await nav.getByRole("link", { name: "回收站" }).click();
  await expect(main.getByRole("checkbox", { name: /删除供应商/ })).toBeVisible();
  await expect(deletion).toHaveCount(1);
  await expect(main.getByText(PROVIDER_NAME + " · 供应商已创建")).toHaveCount(0);
  await page.goto("./?reload=trash#/trash?token=" + E2E_TOKEN);
  await expect(deletion).toHaveCount(1);
  await main.getByRole("checkbox", { name: /删除供应商/ }).check();
  await main.getByRole("button", { name: "彻底删除" }).click();
  await page.getByRole("dialog").getByRole("button", { name: "彻底删除" }).click();
  await expect(deletion).toHaveCount(0);
  await nav.getByRole("link", { name: "操作历史" }).click();
  await expect(deletion).toHaveCount(1);
  await expect(main.getByRole("checkbox", { name: /删除供应商/ })).toHaveCount(1);
  await expect(main.getByRole("button", { name: "预览恢复" })).toHaveCount(1);
});

test("the startup marks exist and stay inside a generous ceiling", async ({ page }) => {
  await openProviders(page);

  const marks = await page.evaluate(() => ({
    bootstrap: performance.getEntriesByName("byok:app.bootstrap.start").length,
    ready: performance.getEntriesByName("byok:app.ready")[0]?.startTime ?? null,
    route: performance.getEntriesByName("byok:app.route.providers").length,
  }));

  expect(marks.bootstrap).toBeGreaterThan(0);
  expect(marks.ready).not.toBeNull();
  expect(marks.ready!).toBeLessThan(10_000);
  expect(marks.route).toBeGreaterThan(0);
});

test("both model directories select one provider and search across duplicate model names", async ({ page }) => {
  const items = ["Disabled", "Primary", "Spare"].map((name, index) => ({
    id: name,
    name,
    type: "openai",
    base_url: PROVIDER_URL,
    enabled: index !== 0,
    discovered_models: [MODEL_ONE],
    enabled_clients: ["cursor"],
    models: [{
      id: name + "-chat",
      provider_id: name,
      model_id: MODEL_ONE,
      display_name: MODEL_ONE,
      visible_clients: ["cursor"],
    }],
  }));
  await page.route("**/__byok-api__/api/v2/providers", (route) =>
    route.fulfill({ json: { revision: "test", items } }),
  );
  await openProviders(page);
  await page.getByRole("link", { name: "模型管理", exact: true }).click();
  await page.getByRole("button", {name:"布局",exact:true}).click();
  await page.getByRole("option",{name:"左侧目录"}).click();
  const directory = page.getByRole("group", { name: "供应商", exact: true });
  const models = page.getByRole("button", { name: new RegExp(MODEL_ONE) });
  const search = page.getByPlaceholder("搜索模型");
  for (const scope of ["all", "cursor"]) {
    if (scope === "cursor") {
      await page.getByRole("link", { name: /^Cursor/ }).click();
      await page.getByRole("tab", { name: "模型", exact: true }).click();
    }
    await expect(directory.getByRole("button", { name: /Primary/ })).toHaveAttribute("aria-pressed", "true");
    await expect(models).toHaveCount(1);
    await directory.getByRole("button", { name: /Disabled/ }).click();
    await expect(models).toContainText("已停用");
    await search.fill(MODEL_ONE);
    await expect(models).toHaveCount(3);
    await expect(models.last()).toContainText("Disabled");
    await directory.getByRole("button", { name: /Spare/ }).click();
    await expect(models).toHaveCount(1);
    await search.clear();
  }
});

test("inactive plugins do not contribute sources or pending models", async ({ page }) => {
  await page.route("**/api/v2/providers", (route) => route.fulfill({ json: { revision: "test", items: [] } }));
  await page.route("**/api/v2/plugins", (route) => route.fulfill({ json: {
    items: ["PluginOn", "PluginOff"].map((name, index) => ({
      id: name, name, enabled: index === 0, resources: [], icon: "",
      providers: [{ id: "chat", configured: true, models: [
        { id: name + "-ready", modelId: name + "-ready", enabled: true },
        { id: name + "-pending", modelId: name + "-pending", enabled: false, pending: true },
      ] }],
    })),
  } }));
  await page.goto("./#/models?token=" + E2E_TOKEN);
  await confirmClientsIfNeeded(page);
  const main = page.getByRole("main");
  const discovery = main.getByRole("link", { name: /新模型/ });
  await expect(discovery).toHaveText("新模型 · 1");
  await expect(main.getByText(/PluginOn-ready/).first()).toBeVisible();
  await expect(main.getByText(/PluginOff/)).toHaveCount(0);
  await main.getByPlaceholder("搜索模型").fill("PluginOff");
  await expect(main.getByText(/PluginOff-ready/)).toHaveCount(0);
  await discovery.click();
  await main.getByRole("button", { name: "供应商", exact: true }).click();
  await expect(page.getByRole("option", { name: "PluginOn" })).toBeVisible();
  await expect(page.getByRole("option", { name: "PluginOff" })).toHaveCount(0);
});
