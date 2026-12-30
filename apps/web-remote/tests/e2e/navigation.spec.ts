import { chromium, expect, test } from "@playwright/test";
import { join } from "node:path";
import { startDesktop } from "./desktop";
import { shot } from "./shots";
test("trusted computer list, phone navigation, draft guard and approval drawer", async () => {
  const d = await startDesktop("approval");
  const context = await chromium.launchPersistentContext(join(d.dir, "nav"), {
    locale: "zh-CN",
    ignoreHTTPSErrors: true,
    viewport: { width: 390, height: 844 },
  });
  try {
    const page = context.pages()[0];
    await d.login(page);
    await expect(
      page.getByRole("heading", { name: "登记此浏览器" }),
    ).toBeVisible();
    await shot(page, "enrollment");
    await d.connect(page, true);
    await page.getByText("断开", { exact: true }).click();
    await expect(page.getByText("管理电脑")).toBeVisible();
    await shot(page, "computers");
    await expect(page.getByText("移除此电脑")).toBeHidden();
    await page.getByText("管理电脑").click();
    await expect(page.getByText("移除此电脑")).toBeVisible();
    await page.getByRole("button", { name: "连接", exact: true }).click();
    const chat = page.getByRole("button", { name: /示例对话 0/ });
    await chat.click();
    await expect(page.getByText("详情 · 1")).toBeVisible();
    await page.locator(".inspect").click();
    await expect(page.getByText("仅允许本次")).toBeVisible();
    await shot(page, "approval");
    await page.getByText("关闭详情").click();
    await page.locator(".composer textarea").fill("draft");
    await page.getByText("‹ 项目与会话").click();
    await chat.click();
    await expect(page.locator(".composer textarea")).toHaveValue("draft");
    let prompt = "";
    page.once("dialog", async (dialog) => {
      prompt = dialog.message();
      await dialog.dismiss();
    });
    await page.getByText("断开", { exact: true }).click();
    expect(prompt).toContain("草稿");
    await expect(page.locator(".composer textarea")).toHaveValue("draft");
  } finally {
    await context.close();
    await d.close();
  }
});
