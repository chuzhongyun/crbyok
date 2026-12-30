import { expect, test } from "@playwright/test";
import { startDesktop } from "./desktop";
test.use({ ignoreHTTPSErrors: true });
test("browser reviews a real temporary project, confirms deletion and renders HTML inert", async ({
  page,
}) => {
  const d = await startDesktop("files");
  try {
    await d.connect(page,true);
    const row = (path: string) =>
      page.locator(".panel article").filter({ hasText: path });
    await expect(row("empty.txt")).toContainText("修改");
    await expect(
      row("external.txt").getByText("保留", { exact: true }),
    ).toBeEnabled();
    await expect(
      row("external.txt").getByText("撤销", { exact: true }),
    ).toBeDisabled();
    let warning = "";
    page.once("dialog", async (dialog) => {
      warning = dialog.message();
      await dialog.accept();
    });
    await row("added.txt").getByText("撤销", { exact: true }).click();
    await expect(row("added.txt")).toHaveCount(0);
    expect(warning).toContain("将删除已确认的新文件数量 1");
    await page.getByText("浏览文件").click();
    await page.getByLabel("搜索项目文件").fill("index");
    await page.getByRole("button", { name: "index.html", exact: true }).click();
    await expect(
      page
        .locator("pre")
        .filter({ hasText: "<script>window.fixtureRan=true</script>" }),
    ).toBeVisible();
    expect(await page.evaluate(() => "fixtureRan" in window)).toBe(false);
    await page.getByText("引用此文件").click();
    await expect(page.getByText("index.html ×")).toBeVisible();
  } finally {
    await d.close();
  }
});
