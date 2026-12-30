import { test, expect } from "@playwright/test";
import { startDesktop } from "./desktop";
test.use({ ignoreHTTPSErrors: true });
test("retired fragments never reach the network or activate a connection", async ({
  page,
}) => {
  const d = await startDesktop();
  try {
    const requests: string[] = [];
    page.on("request", (r) => requests.push(r.url()));
    await page.goto(d.origin + "/#v=1&route=old&secret=discard-this-value");
    await expect(page.getByText(/旧邀请已停用/)).toBeVisible();
    expect(page.url()).toBe(d.origin + "/");
    expect(requests.join(" ")).not.toContain("discard-this-value");
    await expect(
      page.getByRole("button", { name: "登录", exact: true }),
    ).toBeVisible();
    expect(await d.command("count")).toBe("0");
  } finally {
    await d.close();
  }
});
test("invalid recovery kit fails closed and correct kit can register", async ({
  page,
}) => {
  const d = await startDesktop();
  try {
    await d.login(page);
    await page.locator('input[type="file"]').setInputFiles({
      name: "wrong.crbyok",
      mimeType: "application/octet-stream",
      buffer: Buffer.alloc(96),
    });
    await expect(page.getByText("设备证明或恢复文件无效")).toBeVisible();
    expect(await d.command("count")).toBe("0");
    await expect(
      page.getByRole("button", { name: "连接", exact: true }),
    ).toBeDisabled();
    await d.register(page);
    expect(await d.command("count")).toBe("1");
  } finally {
    await d.close();
  }
});
test("unauthenticated and cross-site writes cannot enroll a browser", async ({
  page,
}) => {
  const d = await startDesktop();
  try {
    await page.goto(d.origin);
    const url = d.origin + "/api/v1/browsers/challenge";
    expect(
      (
        await page.request.post(url, { headers: { Origin: d.origin } })
      ).status(),
    ).toBe(401);
    await d.login(page);
    expect(
      (
        await page.request.post(url, {
          headers: { Origin: "https://other.invalid" },
        })
      ).status(),
    ).toBe(403);
    expect(await d.command("count")).toBe("0");
  } finally {
    await d.close();
  }
});

test("changing accounts closes the old tab and hides its workspace and local draft", async ({
  page,
  context,
}) => {
  const d = await startDesktop();
  try {
    await d.connect(page, true);
    await page.getByLabel("消息", { exact: true }).fill("unsent-secret");
    const other = await context.newPage();
    await d.login(other, "other");
    for (const tab of [other, page]) {
      await expect(tab.getByText("还没有绑定电脑")).toBeVisible();
      await expect(tab.getByText(/synthetic|Main|unsent-secret/)).toHaveCount(
        0,
      );
      await expect(tab.locator(".composer")).toHaveCount(0);
      await expect(tab.locator("input[type=file]")).toHaveCount(0);
    }
    expect(JSON.parse(await d.command("actions"))).toHaveLength(0);
  } finally {
    await d.close();
  }
});
