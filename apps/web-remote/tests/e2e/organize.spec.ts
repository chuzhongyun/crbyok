import { test, expect } from "@playwright/test";
import { startDesktop } from "./desktop";
test.use({ ignoreHTTPSErrors: true });
test("organize requests round trip through the attached Cursor session", async ({
  page,
}) => {
  const d = await startDesktop("organize");
  try {
    await d.connect(page, true);
    const panel = page.locator(".organize");
    await panel.locator("summary").click();
    await panel.getByText("重命名").click();
    await panel.getByLabel("会话标题").fill("整理后的会话");
    await panel.getByText("保存标题").click();
    await expect(page.locator(".chat h1")).toHaveText("整理后的会话");
    await panel.getByText("置顶", { exact: true }).click();
    await expect(panel.getByText("取消置顶")).toBeVisible();
    await panel.getByText("归档", { exact: true }).click();
    await expect(page.locator(".composer")).toHaveCount(0);
    await expect(panel.getByText("重命名")).toHaveCount(0);
    await expect(panel.getByText("取消置顶")).toHaveCount(0);
    await page.getByLabel("筛选会话").selectOption("archived");
    await expect(
      page.locator("aside nav").getByText(/整理后的会话/),
    ).toBeVisible();
    await panel.getByText("恢复会话").click();
    await expect(page.locator(".composer")).toBeVisible();
    expect(JSON.parse(await d.command("actions"))).toEqual([
      { title: "整理后的会话" },
      { pinned: true },
      { archived: true },
      { archived: false },
    ]);
  } finally {
    await d.close();
  }
});
test("viewer cannot organize chats", async ({ page }) => {
  const d = await startDesktop();
  try {
    await d.connect(page);
    await expect(page.locator(".message")).toBeVisible();
    await expect(page.locator(".organize")).toHaveCount(0);
  } finally {
    await d.close();
  }
});
