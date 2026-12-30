import { test, expect } from "@playwright/test";
import { shot } from "./shots";
import { startDesktop } from "./desktop";

test("owner pages survive reload, protect email and end a session without revoking browser trust", async ({
  browser,
}) => {
  const d = await startDesktop();
  const context = await browser.newContext({
    locale: "zh-CN",
    ignoreHTTPSErrors: true,
  });
  try {
    const p = await context.newPage();
    await d.login(p);
    await d.register(p);
    await p.getByRole("button", { name: "我的账号" }).click();
    await p.getByRole("button", { name: "个人资料" }).click();
    await p.getByLabel("昵称").fill("Test user");
    await p.getByText("保存偏好").click();
    await expect(p.getByText("偏好已更新")).toBeVisible();
    await p.reload();
    await expect(p.getByLabel("昵称")).toHaveValue("Test user");
    await shot(p, "account-profile");
    expect(
      await p.evaluate(async () => {
        const me = await (await fetch("/api/v1/me")).json();
        return (
          await fetch("/api/v1/account/profile", {
            method: "PATCH",
            headers: {
              "Content-Type": "application/json",
              "X-CSRF-Token": me.csrf,
            },
            body: JSON.stringify({ email: "other@example.invalid" }),
          })
        ).status;
      }),
    ).toBe(422);
    await p.getByRole("button", { name: "安全记录", exact: true }).click();
    await shot(p, "account-security");
    await p.getByLabel("记录类型").selectOption("preferences");
    await p.getByRole("button", { name: "标记已读" }).first().click();
    await expect(p.getByText("已读", { exact: false }).first()).toBeVisible();
    await expect(p.getByRole("button", { name: "标记已读" })).toHaveCount(0);
    await p.getByRole("button", { name: "网页会话", exact: true }).click();
    await p.getByRole("button", { name: "结束会话", exact: true }).click();
    await expect(p.getByText("登录 Web 远控")).toBeVisible();
    expect(await d.command("count")).toBe("1");
    await d.login(p);
    await expect(p.getByText(/已登记的浏览器/)).toBeVisible();
  } finally {
    await context.close();
    await d.close();
  }
});
