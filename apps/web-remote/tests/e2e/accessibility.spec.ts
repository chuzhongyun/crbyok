import { expect, test, chromium, webkit, firefox } from "@playwright/test";
import { startDesktop } from "./desktop";
import { shot } from "./shots";
for (const engine of [chromium, webkit, firefox]) {
  test(
    engine.name() +
      " registers, renders chat and supports keyboard dismissal and language switch",
    async () => {
      const d = await startDesktop("approval");
      const browser = await engine.launch();
      try {
        const page = await browser.newPage({
          locale: "zh-CN",
          ignoreHTTPSErrors: true,
          viewport: { width: 1366, height: 768 },
        });
        await d.connect(page);
        await expect(page.locator(".approval")).toContainText("turn-one");
        await expect(page.locator(".message strong")).toHaveText("连接成功");
        await shot(page, engine.name() + "-readonly");
        await page.setViewportSize({ width: 768, height: 1024 });
        await page.getByText("收起项目").click();
        await expect(page.locator("aside")).toBeHidden();
        const details = page.locator("button.inspect");
        await details.focus();
        await page.keyboard.press("Enter");
        await expect(page.getByRole("dialog")).toBeVisible();
        await page.keyboard.press("Escape");
        await expect(details).toBeFocused();
        await page.getByRole("button", { name: "深色模式" }).click();
        await page.getByLabel("Language").click();
        await expect(
          page.getByText("Read only", { exact: true }),
        ).toBeVisible();
        await expect(
          page.getByText("Disconnect", { exact: true }),
        ).toBeVisible();
        await shot(page, engine.name() + "-english-dark");
      } finally {
        await browser.close();
        await d.close();
      }
    },
  );
}
