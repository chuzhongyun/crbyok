import { chromium, expect, test } from "@playwright/test";
import { join } from "node:path";
import { connected, startDesktop } from "./desktop";

test("two independent browser grants share updates and one browser may disconnect alone", async ({
  browser,
}) => {
  const d = await startDesktop();
  const a = await browser.newContext({
    locale: "zh-CN",
    ignoreHTTPSErrors: true,
  });
  const b = await browser.newContext({
    locale: "zh-CN",
    ignoreHTTPSErrors: true,
  });
  try {
    const writer = await a.newPage(),
      viewer = await b.newPage();
    await d.connect(writer, true);
    await d.connect(viewer, true);
    await expect(viewer.locator(".message strong")).toHaveText("连接成功");
    expect(await d.command("count")).toBe("2");
    await writer.getByLabel("消息", { exact: true }).fill("shared session");
    await writer.getByRole("button", { name: "发送", exact: true }).click();
    await expect(
      viewer.locator(".message").filter({ hasText: "已收到本次请求" }),
    ).toHaveCount(1);
    await expect(viewer.getByLabel("消息", { exact: true })).toBeVisible();
    await writer.close();
    await expect(
      viewer.getByRole("status").filter({ hasText: "可操作" }),
    ).toBeVisible();
    const reconnected = viewer.waitForEvent("websocket");
    await d.command("gateway");
    await reconnected;
    await expect(
      viewer.getByRole("status").filter({ hasText: "可操作" }),
    ).toBeVisible();
    expect(JSON.parse(await d.command("actions"))).toHaveLength(1);
  } finally {
    await a.close();
    await b.close();
    await d.close();
  }
});

test("two desktop identities on one origin can be selected and revoked independently", async () => {
  const d = await startDesktop("dual");
  const context = await chromium.launchPersistentContext(
    join(d.dir, "computers"),
    { locale: "zh-CN", ignoreHTTPSErrors: true },
  );
  try {
    const page = context.pages()[0];
    await d.connect(page);
    await page.getByText("断开", { exact: true }).click();
    expect(await d.command("switch")).toBe("ok");
    await page.goto("about:blank");
    await d.connect(page, true, "Second");
    await page.getByText("断开", { exact: true }).click();
    await expect(page.locator("article")).toHaveCount(2);
    await page
      .locator("article")
      .filter({ hasText: "Main" })
      .getByRole("button", { name: "连接", exact: true })
      .click();
    await connected(page);
    await d.command("revoke");
    await connected(page);
    await page.getByText("断开", { exact: true }).click();
    await page.getByText("刷新", { exact: true }).click();
    await expect(
      page.locator("article").filter({ hasText: "Second" }),
    ).toHaveCount(0);
    await expect(page.getByLabel("消息", { exact: true })).toHaveCount(0);
  } finally {
    await context.close();
    await d.close();
  }
});

test("switching computers retains separate unsent drafts in memory only", async ({
  browser,
}) => {
  const d = await startDesktop("dual");
  const context = await browser.newContext({
    locale: "zh-CN",
    ignoreHTTPSErrors: true,
  });
  try {
    const page = await context.newPage();
    await d.command("switch");
    await d.command("write");
    await d.command("switch");
    await d.connect(page, true);
    const box = page.locator(".composer textarea");
    await box.fill("A-only-draft");
    const change = page.getByLabel("切换电脑");
    await change.selectOption({ index: 1 });
    await expect(page.locator("header .alias")).toHaveText("Second");
    await expect(box).toHaveValue("");
    await box.fill("B-only-draft");
    await change.selectOption({ index: 1 });
    await expect(page.locator("header .alias")).toHaveText("Main");
    await expect(box).toHaveValue("A-only-draft");
    expect(
      await page.evaluate(() => JSON.stringify([localStorage, sessionStorage])),
    ).not.toContain("only-draft");
    expect(await d.command("actions")).toBe("[]");
  } finally {
    await context.close();
    await d.close();
  }
});
