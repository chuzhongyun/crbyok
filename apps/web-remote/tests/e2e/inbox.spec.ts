import { expect, test } from "@playwright/test";
import { startDesktop } from "./desktop";
test.use({ ignoreHTTPSErrors: true });
test("pending activity is distinct from unread and opening it cannot approve anything", async ({
  page,
}) => {
  const d = await startDesktop("approval");
  try {
    await d.connect(page, true);
    await expect(page.locator(".approval")).toBeVisible();
    const inbox = page.locator(".inbox");
    await expect(inbox).toContainText("待我处理 1");
    await inbox.locator("summary").click();
    await inbox.locator("button").click();
    await expect(page.locator(".approval")).toBeVisible();
    await expect(inbox).toContainText("待我处理 1");
    expect(await d.command("actions")).toBe("[]");
  } finally {
    await d.close();
  }
});
