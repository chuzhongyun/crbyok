import { expect, test } from "@playwright/test";
import { startDesktop } from "./desktop";
test.use({ ignoreHTTPSErrors: true });
test("desktop decodes the exact mode, context, effort and fast flag in SendAction", async ({
  page,
}) => {
  const d = await startDesktop();
  try {
    await d.connect(page, true);
    await expect(page.locator(".message strong")).toHaveText("连接成功");
    const model = page.getByLabel("模型", { exact: true });
    await model.selectOption({ label: "Fixture Chat" });
    const id = await model.inputValue();
    await page.getByLabel("模式", { exact: true }).selectOption("plan");
    await page.getByLabel("上下文", { exact: true }).selectOption("500k");
    await page.getByLabel("思考强度", { exact: true }).selectOption("max");
    await page.getByLabel("Fast").check();
    await page.getByLabel("消息", { exact: true }).fill("test model");
    await page.getByRole("button", { name: "发送", exact: true }).click();
    await expect(page.getByText("已送达电脑")).toBeVisible();
    const actions = JSON.parse(await d.command("actions"));
    expect(actions).toHaveLength(1);
    expect(actions[0]).toMatchObject({
      session: "chat-0",
      mode: 3,
      model: id,
      params: { context: "500k", reasoning: "max", fast: "true" },
    });
    expect(actions[0].operation).toMatch(/^[a-f0-9-]{36}$/);
    await expect(page.locator(".assistant").last()).toContainText(
      "已收到本次请求",
    );
  } finally {
    await d.close();
  }
});

test("an explicit Fast off reaches Cursor and switching to inherit clears overrides", async ({
  page,
}) => {
  const d = await startDesktop();
  try {
    await d.connect(page, true);
    const model = page.getByLabel("模型", { exact: true });
    await model.selectOption({ label: "Fixture Chat" });
    await page.getByLabel("Fast").check();
    await page.getByLabel("Fast").uncheck();
    const send = page.getByRole("button", { name: "发送", exact: true });
    await page.locator(".composer textarea").fill("off");
    await send.click();
    await expect(page.getByText("已送达电脑")).toBeVisible();
    await expect(page.locator(".readback")).toContainText("Cursor 未返回该项");
    expect(JSON.parse(await d.command("actions"))[0].params.fast).toBe("false");
    await expect(model).toHaveValue("");
    await page.locator(".composer textarea").fill("inherit");
    await send.click();
    await expect
      .poll(async () => JSON.parse(await d.command("actions"))[1]?.params)
      .toBeNull();
  } finally {
    await d.close();
  }
});
