import { expect, test } from "@playwright/test";
import { startDesktop } from "./desktop";
test.use({ ignoreHTTPSErrors: true });
test("re-authorization restores the active draft and does not resubmit a delivered turn", async ({
  page,
  context,
}) => {
  const d = await startDesktop();
  try {
    await d.connect(page,true);
    const box = page.getByLabel("消息", { exact: true });
    await box.fill("one turn");
    await page.getByRole("button", { name: "发送", exact: true }).click();
    await expect(page.getByText("已送达电脑")).toBeVisible();
    await box.fill("second draft");
    await context.setOffline(true);
    await expect(page.getByText("正在恢复连接")).toBeVisible();
    await expect(box).toHaveCount(0);
    await context.setOffline(false);
    await expect(box).toHaveValue("second draft");
    await expect(
      page.getByRole("button", { name: "发送", exact: true }),
    ).toBeEnabled();
    expect(JSON.parse(await d.command("actions"))).toHaveLength(1);
  } finally {
    await d.close();
  }
});
