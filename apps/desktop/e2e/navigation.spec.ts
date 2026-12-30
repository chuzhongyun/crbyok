import { expect, test } from "@playwright/test";
import { confirmClientsIfNeeded } from "./client-selection";
import { E2E_TOKEN, HARNESS_READY } from "./env";

test("search locates controls, returns to the source, and preserves a draft when leaving is cancelled", async ({
  page,
}, info) => {
  await page.setViewportSize({ width: 820, height: 558 });
  await page.route("**/api/v2/harness/cursor/status", (route) => route.fulfill({ json: HARNESS_READY }));
  const notice = page.getByRole("button", { name: "我知道了", exact: true });
  await page.addLocatorHandler(notice, () => notice.click());
  await page.goto("./#/models?token=" + E2E_TOKEN);
  await confirmClientsIfNeeded(page);
  const later = page.getByRole("button", { name: "稍后再说", exact: true });
  await page.addLocatorHandler(later, () => later.click());
  const errors: string[] = [],
    writes: string[] = [];
  page.on("pageerror", (error) => errors.push(error.message));
  page.on("request", (request) => {
    const path = new URL(request.url()).pathname;
    if (request.method() !== "GET" && /\/(providers|models|routing-groups|chat|plugins)(\/|$)/.test(path))
      writes.push(path);
  });
  await expect(page.getByPlaceholder("搜索模型")).toBeVisible();
  const search = async (word: string) => {
    await page.keyboard.press("Control+k");
    const input = page.getByRole("combobox", { name: "找功能" });
    await input.fill(word);
    await expect(page.getByRole("option").first()).toBeVisible();
    if (word === "生图") await page.screenshot({ path: info.outputPath("search.png"), animations: "disabled" });
    await input.press("Enter");
  };
  await page.getByPlaceholder("搜索模型").fill("保留筛选");
  await search("生图");
  await expect(page.locator('[data-focus="image"]')).toBeInViewport();
  await page.screenshot({ path: info.outputPath("cursor.png"), animations: "disabled" });
  await page.getByRole("button", { name: "返回", exact: true }).click();
  await expect(page.getByPlaceholder("搜索模型")).toBeVisible();
  await expect(page.getByPlaceholder("搜索模型")).toHaveValue("保留筛选");
  await search("证书");
  await expect(page.locator('[data-focus="ca"]')).toBeInViewport();
  await search("详细模式");
  await expect(page.locator('[data-focus="detailed"]')).toBeInViewport();
  await page.getByRole("link", { name: "供应商与账号", exact: true }).click();
  await page.getByRole("button", { name: "添加供应商" }).first().click();
  const field = page.getByPlaceholder("例如：DeepSeek / 我的中转站");
  await field.fill("保留这份草稿");
  await search("生图");
  const dialog = page.getByRole("alertdialog");
  await dialog.getByRole("button", { name: "继续编辑", exact: true }).last().click();
  await expect(field).toHaveValue("保留这份草稿");
  await page.goBack();
  await dialog.getByRole("button", { name: "放弃修改" }).click();
  await expect(field).toBeHidden();
  expect(writes).toEqual([]);
  expect(errors).toEqual([]);
});
