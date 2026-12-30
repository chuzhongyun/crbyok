import { expect, test } from "@playwright/test";
import { startDesktop, connected } from "./desktop";

test("desktop approvals use the same verification code and only grant that computer", async ({
  browser,
}) => {
  test.setTimeout(75000);
  const d = await startDesktop("dual");
  const ctx = await browser.newContext({
    locale: "zh-CN",
    ignoreHTTPSErrors: true,
  });
  try {
    const page = await ctx.newPage();
    await d.command("read");
    await d.login(page);
    const main = page.locator("article").filter({ hasText: "Main" });
    const second = page.locator("article").filter({ hasText: "Second" });
    const request = main.getByRole("button", { name: "申请访问此电脑" });
    const connect = main.getByRole("button", { name: "连接", exact: true });
    const code = page.getByTestId("approval-code");
    async function begin() {
      await request.click();
      await expect(code).toHaveText(/^\d{6}$/);
      await expect
        .poll(async () => JSON.parse(await d.command("approvals"))[0]?.code)
        .toBe(await code.textContent());
    }
    await begin();
    await page.getByText("取消申请", { exact: true }).click();
    await expect.poll(() => d.command("approvals")).toBe("[]");
    await begin();
    await d.command("reject");
    await expect(main.getByText("电脑已拒绝申请")).toBeVisible();
    await expect(connect).toBeDisabled();
    await begin();
    await d.command("approve");
    await expect(connect).toBeEnabled();
    await expect(
      second.getByRole("button", { name: "连接", exact: true }),
    ).toBeDisabled();
    await d.login(page);
    await expect(connect).toBeEnabled();
    await connect.click();
    await connected(page);
    await d.command("revoke-grant");
    await expect(request).toBeVisible({ timeout: 18000 });
    await expect(connect).toBeDisabled();
    expect(await d.command("count")).toBe("1");
  } finally {
    await ctx.close();
    await d.close();
  }
});
