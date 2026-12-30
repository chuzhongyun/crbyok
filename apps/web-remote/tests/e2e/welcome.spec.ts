import { expect, test } from "@playwright/test";
import { startDesktop } from "./desktop";

test("remembers language and theme and passes preferences to all account pages", async ({
  browser,
}) => {
  const d = await startDesktop();
  const page = await browser.newPage({
    locale: "en-US",
    colorScheme: "light",
    ignoreHTTPSErrors: true,
    viewport: { width: 320, height: 680 },
  });
  try {
    await page.route("**/auth/**", (route) =>
      route.fulfill({ contentType: "text/html", body: "Identity" }),
    );
    await page.goto(d.origin);
    await expect(
      page.getByRole("heading", { name: "Sign in to Web Remote" }),
    ).toBeVisible();
    await page.getByRole("button", { name: "Sign in", exact: true }).click();
    await expect(page).toHaveURL(
      d.origin + "/auth/login?remember=false&locale=en",
    );
    await page.goto(d.origin);
    await page.getByLabel("Language").click();
    await page.getByLabel("深色模式").click();
    for (const [label, action] of [
      ["登录", "login"],
      ["注册账号", "register"],
      ["找回密码", "recover"],
    ]) {
      await page.goto(d.origin);
      await expect(page.locator("html")).toHaveAttribute("lang", "zh-CN");
      await expect(page.locator(".app")).toHaveAttribute("data-theme", "dark");
      await page.getByLabel("在此设备保持登录").check();
      expect(
        await page.evaluate(() => document.documentElement.scrollWidth),
      ).toBeLessThanOrEqual(320);
      await page.getByRole("button", { name: label, exact: true }).click();
      await expect(page).toHaveURL(
        d.origin + "/auth/" + action + "?remember=true&locale=zh-CN",
      );
    }
  } finally {
    await page.close();
    await d.close();
  }
});
