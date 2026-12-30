import { expect, test } from "@playwright/test";
import { startDesktop } from "./desktop";
import { shot } from "./shots";
test.use({ ignoreHTTPSErrors: true });
test("workbench preserves the target and draft across widths, navigation, theme and keyboard changes", async ({
  page,
}) => {
  const d = await startDesktop();
  try {
    await d.connect(page, true);
    const input = page.locator(".composer textarea");
    await input.fill("local draft");
    const rail = page.getByRole("separator", { name: "调整侧栏宽度" });
    await rail.press("ArrowRight");
    await expect(rail).toHaveAttribute("aria-valuenow", "270");
    await rail.press("Enter");
    await expect(rail).toHaveAttribute("aria-valuenow", "260");
    await page.getByLabel("搜索范围").selectOption("all");
    await page.getByLabel("搜索会话").fill("other");
    await expect(page.getByText("没有匹配的会话")).toBeVisible();
    await expect(page.getByText(/synthetic\/other/)).toHaveCount(0);
    await page.getByLabel("搜索会话").clear();
    await page.getByText("收起项目").click();
    await page.getByText("展开项目").press("Enter");
    await expect(input).toHaveValue("local draft");
    for (const width of [1440, 1024, 768, 390, 320]) {
      await page.setViewportSize({ width, height: 800 });
      if (width === 390) {
        await page.getByRole("button", { name: /示例对话 0/ }).click();
        await page.goBack();
        await expect(page.locator("aside")).toBeVisible();
        await page.goForward();
      }
      await expect(input).toHaveValue("local draft");
      if (width === 320) {
        await page.getByLabel("深色模式").click();
        await page.getByLabel("Language").click();
      }
      await expect(page.locator(".chat")).toBeVisible();
      expect(
        await page
          .locator("main")
          .evaluate((e) => e.scrollWidth - e.clientWidth),
      ).toBeLessThanOrEqual(1);
      await shot(page, "workbench-" + width);
    }
    expect(page.url()).toBe(d.origin + "/");
    expect(await d.command("actions")).toBe("[]");
  } finally {
    await d.close();
  }
});
