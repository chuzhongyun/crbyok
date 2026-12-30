// Isolated smoke checks for the built demo. Run from apps/desktop with node scripts/verify-desktop.mjs.
import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium, expect } from "@playwright/test";
import { build, preview } from "vite";

const root = fileURLToPath(new URL("../", import.meta.url));
const temp = await mkdtemp(join(tmpdir(), "crbyok-demo-check-"));
const config = {
  root,
  configFile: join(root, "vite.demo.config.ts"),
  logLevel: "error",
  build: { outDir: join(temp, "product-demo") },
  preview: { host: "127.0.0.1", port: 0, open: false },
};
let server, browser;

async function verify(page) {
  const button = (name) => page.getByRole("button", { name, exact: true }).first();
  const text = (value) => page.getByText(value, { exact: true }).first();
  const go = async (route) => {
    await page.evaluate((path) => {
      location.hash = "#/" + path;
    }, route);
    await page.waitForURL((url) => url.hash === "#/" + route);
  };
  const main = page.locator("main");
  for (const name of [/Cursor/, /Codex/, /快速配置/]) await main.getByRole("button", { name }).first().click();
  await button("开始配置").click();
  await button("填写 API Key").click();
  const key = page.locator('input[type="password"]').first();
  const marker = "test-unsubmitted-key";
  await key.fill(marker);
  await main.getByRole("button", { name: /逐步引导/ }).click();
  await expect(key).toHaveValue(marker);
  await button("稍后继续").click();
  await text("继续上次的配置").click();
  await expect(key).toHaveValue("");
  assert.equal(await page.evaluate((value) => JSON.stringify(localStorage).includes(value), marker), false);
  await button("跳过引导").click();
  await expect(text("自定义首页")).toBeVisible();
  await main.locator('a[href*="calls/"]').first().click();
  await button("返回首页").click();
  await expect(text("自定义首页")).toBeVisible();

  await go("discovery");
  await text("全选 · 0").click();
  await button("忽略").click();
  await button("确认忽略").click();
  await button("已忽略 3").click();
  await text("全选 · 0").click();
  await button("恢复").click();
  await button("确认恢复").click();
  await expect(button("已忽略 0")).toBeVisible();

  await go("harness/cursor?tab=models");
  const toggle = page.getByLabel("显示 Claude Sonnet 4", { exact: true }).first();
  await toggle.click();
  await expect(text("仅隐藏")).toBeVisible();
  await button("撤销").click();
  await expect(text("仅隐藏")).toBeHidden();
  await toggle.click();
  await expect(text("仅隐藏")).toBeVisible();
  await expect(button("撤销")).toBeVisible();
  await go("history");
  const entry = main.getByText(/Claude Sonnet 4 · 显示/, { exact: false }).first();
  await expect(entry).toBeVisible();
  await main.getByRole("button", { name: "预览恢复", exact: true }).nth(1).click();
  await button("确认恢复").click();
  await expect(text("已完成 1")).toBeVisible();
  await go("harness/cursor?tab=models");
  await expect(toggle).toBeVisible();
  await expect(text("仅隐藏")).toBeHidden();

  await go("providers?provider=demo-anthropic&tab=models");
  await button("删除供应商").click();
  const confirm = page.getByRole("alertdialog");
  await expect(confirm.getByRole("button", { name: "删除", exact: true })).toBeDisabled();
  await confirm.getByRole("button", { name: "Daily Coding", exact: true }).click();
  await page.waitForURL(/routing-groups/);
  await expect(page.getByRole("dialog").first()).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.getByRole("dialog")).toHaveCount(0);

  await go("calls");
  await expect(main.locator("details summary").first()).toContainText("展开请求");
  await button("按尝试").click();
  await expect(main.locator("details summary")).toHaveCount(0);
  for (const [name, title] of [
    ["按会话", "展开会话"],
    ["按请求", "展开请求"],
  ]) {
    await button(name).click();
    await expect(main.locator("details summary").first()).toContainText(title);
  }
  await main.locator("details summary").first().click();
  await expect(main.locator("details details summary").first()).toContainText("Daily Coding");
}

try {
  await build(config);
  server = await preview(config);
  const url = new URL("demo/index.html", server.resolvedUrls.local[0]);
  browser = await chromium.launch();
  const page = await browser.newPage({
    locale: "zh-CN",
    viewport: { width: 1000, height: 680 },
    serviceWorkers: "block",
    reducedMotion: "reduce",
  });
  const errors = [];
  page.on("pageerror", (error) => errors.push(error.message));
  await page.route("**/*", (route) => {
    const request = new URL(route.request().url());
    return request.origin === url.origin && request.pathname.startsWith("/product-demo/")
      ? route.continue()
      : route.abort();
  });
  await page.goto(url.href + "?locale=zh-CN&theme=default-light#/setup");
  await verify(page);
  await page.setViewportSize({ width: 820, height: 558 });
  await page.goto(url.href + "?locale=en-US&theme=default-dark#/models");
  await expect(page.locator("html")).toHaveAttribute("data-theme", "default-dark");
  await expect(page.getByRole("button", { name: "Add model", exact: true })).toBeVisible();
  assert.equal(
    await page
      .locator("main")
      .first()
      .evaluate((node) => node.scrollWidth > node.clientWidth + 1),
    false,
  );
  assert.deepEqual(errors, []);
  console.log("Desktop demo checks passed");
} finally {
  await browser?.close();
  await server?.close();
  await rm(temp, { recursive: true, force: true });
}
