import { expect, test } from "@playwright/test";
import { startDesktop } from "./desktop";
test.use({ ignoreHTTPSErrors: true });
test("authorized project renders an attached Cursor stream and read-only chat cannot submit", async ({
  page,
}) => {
  const d = await startDesktop();
  try {
    await d.connect(page);
    await expect(page.locator(".message strong")).toHaveText("连接成功");
    await expect(page.locator(".message pre code")).toContainText(
      "const ok = true;",
    );
    await expect(page.getByLabel("消息", { exact: true })).toHaveCount(0);
    await page.getByLabel("搜索会话").fill("no match");
    await expect(page.getByText("没有匹配的会话")).toBeVisible();
    expect(await d.command("actions")).toBe("[]");
  } finally {
    await d.close();
  }
});
test("first submit creates a session, selecting new chat does not", async ({
  page,
}) => {
  const d = await startDesktop();
  try {
    await d.connect(page,true);
    await page.getByRole("button", { name: "＋ 新会话" }).click();
    const box = page.getByLabel("消息", { exact: true });
    await box.fill("new draft");
    expect(await d.command("actions")).toBe("[]");
    await page.getByRole("button", { name: "发送", exact: true }).click();
    await expect
      .poll(async () => JSON.parse(await d.command("actions")).length)
      .toBe(2);
    const [creation, send] = JSON.parse(await d.command("actions"));
    expect(send.session).toBe(creation.created);
    expect(send.mode).toBe(1);
    expect(send.params).toBeNull();
    await expect(box).toHaveValue("");
  } finally {
    await d.close();
  }
});
