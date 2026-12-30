import { expect, test } from "@playwright/test";
import { startDesktop } from "./desktop";
const png =
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/aZkAAAAASUVORK5CYII=";
test.use({ ignoreHTTPSErrors: true });
test("choose and remove image, paste one and deliver a single attachment with an operation receipt", async ({
  page,
}) => {
  const d = await startDesktop();
  try {
    await d.connect(page, true);
    const input = page.getByLabel("添加图片");
    await input.setInputFiles({
      name: "too-big.png",
      mimeType: "image/png",
      buffer: Buffer.alloc(6 * 1024 * 1024 + 1),
    });
    await expect(page.getByRole("alert")).toContainText("6 MiB");
    await input.setInputFiles({
      name: "a.png",
      mimeType: "image/png",
      buffer: Buffer.from(png, "base64"),
    });
    await page.getByLabel("移除图片 1").click();
    await expect(page.getByAltText("预览 1")).toHaveCount(0);
    await page.locator(".composer textarea").evaluate((el, encoded) => {
      const data = new DataTransfer();
      data.items.add(
        new File(
          [Uint8Array.from(atob(encoded), (x) => x.charCodeAt(0))],
          "b.png",
          { type: "image/png" },
        ),
      );
      el.dispatchEvent(
        new ClipboardEvent("paste", { clipboardData: data, bubbles: true }),
      );
    }, png);
    await expect(page.getByAltText("预览 1")).toBeVisible();
    await page.getByRole("button", { name: "技能", exact: true }).click();
    await page.getByLabel("选择技能").selectOption("fixture");
    await expect(page.locator(".composer textarea")).toHaveValue("/fixture ");
    await page.getByRole("button", { name: "发送", exact: true }).click();
    await expect(page.getByText("已送达电脑")).toBeVisible();
    const actions = JSON.parse(await d.command("actions"));
    expect(actions).toHaveLength(1);
    expect(actions[0].images).toBe(1);
  } finally {
    await d.close();
  }
});

test("one image without text starts exactly one turn", async ({ page }) => {
  const d = await startDesktop();
  try {
    await d.connect(page, true);
    await page.getByText("＋ 新会话").click();
    await page
      .getByLabel("模型", { exact: true })
      .selectOption({ label: "Fixture Chat" });
    await page.getByLabel("添加图片").setInputFiles({
      name: "pixel.png",
      mimeType: "image/png",
      buffer: Buffer.from(png, "base64"),
    });
    await expect(page.getByAltText("预览 1")).toBeVisible();
    await page.locator(".composer textarea").press("Control+Enter");
    await expect(page.getByText("已送达电脑")).toBeVisible();
    const actions = JSON.parse(await d.command("actions"));
    expect(actions).toHaveLength(2);
    expect(actions[0].created).toBeTruthy();
    expect(actions[1]).toMatchObject({
      session: actions[0].created,
      images: 1,
    });
    await expect(page.locator(".readback")).toContainText(
      "上次发送 · Fixture Chat",
    );
  } finally {
    await d.close();
  }
});
