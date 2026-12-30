import { chromium, expect, test } from "@playwright/test";
import { join } from "node:path";
import { startDesktop, connected } from "./desktop";
test("trusted browser proves identity after process and desktop restart and stops on revocation", async () => {
  const d = await startDesktop();
  const launch = () =>
    chromium.launchPersistentContext(join(d.dir, "profile"), {
      locale: "zh-CN",
      ignoreHTTPSErrors: true,
    });
  let context = await launch();
  try {
    await d.connect(context.pages()[0]);
    await context.close();
    context = await launch();
    const page = context.pages()[0];
    await page.goto(d.origin);
    await page.getByRole("button", { name: "连接", exact: true }).click();
    await connected(page);
    const tab = await context.newPage();
    await tab.goto(d.origin);
    await tab.getByRole("button", { name: "连接", exact: true }).click();
    await expect(tab.getByText("其他标签页正在连接此电脑")).toBeVisible();
    await tab.close();
    for (const action of ["gateway", "restart"]) {
      const nextSocket = page.waitForEvent("websocket");
      expect(await d.command(action)).toBe("ok");
      await nextSocket;
      await connected(page);
    }
    await page.getByText("断开", { exact: true }).click();
    await expect(
      page.getByText("我的电脑", { exact: true }).first(),
    ).toBeVisible();
    await page.getByRole("button", { name: "连接", exact: true }).click();
    await connected(page);
    await d.command("revoke");
    await expect(page.getByRole("heading", { name: "我的电脑" })).toBeVisible();
    await expect(page.getByText(/synthetic/)).toHaveCount(0);
    await page.reload();
    await expect(page.getByText("还没有绑定电脑")).toBeVisible();
  } finally {
    await context.close().finally(d.close);
  }
});
test("offline signout is retried, clearing storage requires enrollment", async ({
  browser,
}) => {
  const d = await startDesktop();
  const context = await browser.newContext({
    locale: "zh-CN",
    ignoreHTTPSErrors: true,
  });
  try {
    const page = await context.newPage();
    await d.connect(page);
    await page.getByRole("button", { name: "断开", exact: true }).click();
    await context.setOffline(true);
    await page.getByText("退出并撤销此浏览器", { exact: true }).click();
    await expect(page.getByText("退出尚未确认，联网后重试")).toBeVisible();
    expect(await d.command("count")).toBe("1");
    await context.setOffline(false);
    await expect(page.getByText("登录 Web 远控")).toBeVisible();
    expect(await d.command("count")).toBe("0");
    await d.connect(page);
    const cdp = await context.newCDPSession(page);
    await cdp.send("Storage.clearDataForOrigin", {
      origin: d.origin,
      storageTypes: "indexeddb",
    });
    await page.reload();
    await expect(
      page.getByRole("heading", { name: "登记此浏览器" }),
    ).toBeVisible();
    await expect(
      page.getByRole("button", { name: "连接", exact: true }),
    ).toBeDisabled();
  } finally {
    await context.close().finally(d.close);
  }
});
