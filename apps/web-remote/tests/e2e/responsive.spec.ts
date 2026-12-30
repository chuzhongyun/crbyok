import { expect, test } from "@playwright/test";
import { startDesktop } from "./desktop";
import { shot } from "./shots";
test.use({ ignoreHTTPSErrors: true });
test("layout follows usable width, orientation and keyboard height", async ({
  page,
  context,
}) => {
  const d = await startDesktop("files");
  try {
    await page.goto(d.origin);
    await expect(page.getByText("登录 Web 远控")).toBeVisible();
    await shot(page, "welcome");
    await d.connect(page, true);
    await expect(
      page.getByText("会话改动", { exact: false }).first(),
    ).toBeVisible();
    await shot(page, "changes");
    await page
      .getByLabel("模型", { exact: true })
      .selectOption({ label: "Fixture Chat" });
    await shot(page, "model");
    for (const [width, height] of [
      [1920, 1080],
      [1440, 900],
      [1280, 800],
      [1366, 768],
      [1024, 768],
      [768, 1024],
      [430, 932],
      [390, 844],
      [375, 667],
      [320, 568],
      [667, 375],
      [390, 440],
    ]) {
      await page.setViewportSize({ width, height });
      if (width === 430) {
        await shot(page, "conversations");
        await page.getByRole("button", { name: /示例对话 0/ }).click();
      }
      await expect(
        page.getByRole("button", { name: "发送", exact: true }),
      ).toBeVisible();
      await expect(page.locator(".message strong")).toHaveText("连接成功");
      const extent = await page.evaluate(() =>
        [
          document.documentElement,
          document.querySelector("main")!,
          document.querySelector(".workbench")!,
          document.querySelector(".chat")!,
        ].map((el) => el.scrollWidth - el.clientWidth),
      );
      expect(Math.max(...extent), String(width)).toBeLessThanOrEqual(1);
      const box = await page.locator(".composer textarea").boundingBox();
      expect(box!.y + box!.height, String(width)).toBeLessThanOrEqual(height);
      if (width <= 740) {
        for (const name of ["模式", "模型"]) {
          const bounds = await page
            .getByLabel(name, { exact: true })
            .boundingBox();
          expect(bounds!.x).toBeGreaterThanOrEqual(0);
          expect(bounds!.x + bounds!.width).toBeLessThanOrEqual(width);
        }
        const send = await page
          .getByRole("button", { name: "发送", exact: true })
          .boundingBox();
        const tools = await page.locator(".composer .tools").boundingBox();
        expect(send!.y + send!.height, String(width)).toBeLessThanOrEqual(
          height,
        );
        if (width === 320) {
          await page.getByRole("button", { name: "参数", exact: true }).click();
          const panel = page.getByRole("dialog", { name: "模型参数" });
          await expect(panel).toBeVisible();
          await panel.getByLabel("思考强度").selectOption("max");
          await panel.getByLabel("Fast").check();
          await panel.getByRole("button", { name: "恢复默认速度" }).click();
          await expect(panel.getByLabel("Fast")).not.toBeChecked();
          await shot(page, "model-options");
          await page.keyboard.press("Escape");
          await expect(panel).toBeHidden();
        }
        expect(tools!.x + tools!.width).toBeLessThanOrEqual(send!.x);
      }
      await shot(page, width + "x" + height);
    }
    await context.setOffline(true);
    await expect(page.getByText("正在恢复连接")).toBeVisible();
    await shot(page, "reconnecting");
  } finally {
    await d.close();
  }
});
