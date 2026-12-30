import { expect, test } from "@playwright/test";
import { startDesktop } from "./desktop";
test.use({ ignoreHTTPSErrors: true });
test("pending approval stays bound to the current interaction and requires a click", async ({
  page,
}) => {
  const d = await startDesktop("approval");
  try {
    await d.connect(page,true);
    const panel = page.locator(".approval");
    await expect(panel).toContainText("turn-one");
    await expect(panel).toContainText("example.txt");
    await expect(panel).toContainText("/synthetic/work");
    expect(await d.command("actions")).toBe("[]");
    await panel.getByText("仅允许本次").click();
    await expect
      .poll(async () => JSON.parse(await d.command("actions")))
      .toEqual([{ id: "approval-one", approved: true }]);
  } finally {
    await d.close();
  }
});
test("read-only browser cannot answer", async ({ page }) => {
  const d = await startDesktop("approval");
  try {
    await d.connect(page);
    await expect(page.locator(".approval")).toContainText("turn-one");
    await expect(page.getByText("仅允许本次")).toHaveCount(0);
    expect(await d.command("actions")).toBe("[]");
  } finally {
    await d.close();
  }
});
