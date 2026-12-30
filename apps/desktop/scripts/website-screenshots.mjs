// Run with "npm --prefix apps/desktop run screenshots:website".
// Only load the Vite demo. No running desktop app, backend or browser profile is used.
import { copyFile, mkdir, mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "@playwright/test";
import { build, preview } from "vite";

const root = fileURLToPath(new URL("../", import.meta.url));
const readme = join(root, "../../images");
const website = join(root, "../../website/assets");
const temp = await mkdtemp(join(tmpdir(), "crbyok-website-"));
const config = {
  root, configFile: join(root, "vite.demo.config.ts"), logLevel: "error",
  build: { outDir: join(temp, "product-demo") },
  preview: { host: "127.0.0.1", port: 0, open: false },
};
const images = [];
let server, browser;

async function capture(locale, url) {
  const zh = locale === "zh-CN";
  const page = await browser.newPage({
    locale, timezoneId: "Asia/Shanghai", deviceScaleFactor: 2, reducedMotion: "reduce",
    serviceWorkers: "block", viewport: { width: 960, height: 660 },
  });
  const errors = [];
  page.setDefaultTimeout(9000);
  page.on("pageerror", (error) => errors.push(error.message));
  await page.route("**/*", (route) => {
    const request = new URL(route.request().url());
    return request.origin === url.origin && request.pathname.startsWith("/product-demo/")
      ? route.continue() : route.abort();
  });
  await page.clock.setFixedTime(new Date("2026-12-30T06:28:41Z"));

  async function visit(route, width = 1040, height = 704, theme = "light") {
    await page.setViewportSize({ width, height });
    await page.goto(url.href + "?locale=" + locale + "&theme=default-" + theme + "#/" + route);
    await page.locator("main").waitFor();
    if (route === "calls") {
      await page.getByRole("button", { name: zh ? "按尝试" : "By attempt", exact: true }).click();
    }
  }

  async function shot(name) {
    await page.mouse.move(0, 0);
    await page.locator('[aria-busy="true"]:visible').first().waitFor({ state: "hidden" });
    await page.evaluate(async () => {
      await document.fonts.ready;
      await Promise.all(Array.from(document.images, (img) => img.decode().catch(() => {})));
      await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
    });
    const copy = await page.locator("body").innerText();
    if (errors.length || /\/Users\/|[\\]Users[\\]|\/home\/|正在加载…|Loading…/.test(copy) ||
        (!zh && /[\u4e00-\u9fff]/.test(copy))) {
      throw new Error([name, ...errors, copy.slice(0, 900)].join("\n"));
    }
    const file = name + "-" + (zh ? "zh" : "en") + ".png";
    await page.screenshot({ path: join(temp, file), animations: "disabled" });
    console.log(file);
    images.push(file);
  }

  for (const theme of ["light", "dark"]) {
    await visit("usage", 1000, 704, theme);
    await page.getByText("162", { exact: true }).waitFor();
    await page.waitForFunction(() => document.querySelectorAll("main canvas").length >= 2);
    await shot(theme === "light" ? "overview" : "overview-dark");
  }

  const screens = [
    ["harness-cursor", "harness/cursor", /Grok CLI/, 1060, 824],
    ["cursor-models", "harness/cursor?tab=models", /Anthropic/],
    ["cursor-features", "harness/cursor?tab=features", /Auto-Review/],
    ["harness-codex", "harness/codex", "model_reasoning_effort"],
    ["harness-claude-code", "harness/claude-code", /Claude Opus 4/],
    ["harness-claude-desktop", "harness/claude-desktop", /v1.4.39/, 1060, 810],
    ["providers", "providers", /api.openai.com/],
    ["provider-editor", "providers?provider=demo-anthropic&tab=models", /Claude Sonnet 4/],
    ["models", "models", /Anthropic/],
    ["routing-groups", "routing-groups", /2\/2/],
    ["plugin-marketplace", "plugins?tab=marketplace", "Command Code"],
    ["remote", "remote", "Demo iPhone"],
    ["redaction-settings", "settings?section=privacy", zh ? "脱敏个人数据" : "Mask personal data", 1200, 1040],
    ["storage", "settings?section=storage", /148 MB/, 820, zh ? 866 : 920],
    ["calls", "calls", "HTTP 429"],
    ["route-details", "calls/mock-call-004", "812 ms", 960, 674],
  ];
  for (const [name, path, ready, width, height] of screens) {
    await visit(path, width, height);
    const content = name === "provider-editor" ? page.getByRole("dialog") : page.locator("main");
    await content.getByText(ready, { exact: true }).first().waitFor();
    if (name === "cursor-models") {
      await content.getByRole("button", { name: zh ? /路由组/ : /Routing groups/ }).first().click();
      await content.getByText(/Daily Coding/).first().waitFor();
      await content.getByText(/Code Review/).first().waitFor();
    }
    if (name === "models") {
      await content.getByText(zh ? "自动布局" : "Automatic layout", { exact: true }).click();
      await page.getByText(zh ? "左侧目录" : "Left directory", { exact: true }).click();
      await content.getByRole("button", { name: /OpenAI/ }).first().click();
      await page.getByText(/GPT-5.2/).first().waitFor();
    }
    await shot(name);
  }

  await visit("providers?new=1", 1060, 810);
  await page.getByPlaceholder(/DeepSeek/).fill("Example API");
  await page.locator('input[placeholder^="https://"]').first().fill("https://api.example.com");
  await page.locator("input[type=password]").first().fill("demo-only-placeholder");
  await page.locator("input[type=password]").first().blur();
  await page.mouse.move(0, 0);
  await shot("provider-create");

  await visit("calls", 1280, 820);
  await page.getByText("HTTP 429", { exact: true }).click();
  await page.getByText("Mock provider rate limit", { exact: true }).first().waitFor();
  await shot("call-details");
  await visit("calls/mock-call-001", 960, 540);
  await page.getByRole("tab", { name: zh ? "隐私脱敏" : "Privacy Redaction" }).click();
  await page.getByText("{{EMAIL_b034}}", { exact: true }).waitFor();
  await shot("redaction-audit");

  const main = page.locator("main");
  await visit("", 1060, 916);
  await main.getByText("1846 ms", { exact: true }).waitFor();
  await main.getByText("86.2%", { exact: true }).waitFor();
  await shot("home");

  // Use the demo's own action history to illustrate how to undo an ignore rule.
  await visit("discovery");
  await main.getByRole("checkbox", { name: /anthropic-preview/ }).check();
  await main.getByText(zh ? "忽略选项" : "Ignore options", { exact: true }).click();
  const ignore = main.getByRole("button", { name: zh ? "确认忽略" : "Confirm ignore", exact: true });
  await ignore.waitFor();
  await shot("discovery");
  await ignore.click();
  await main.getByRole("link", { name: zh ? "操作历史" : "Action history" }).click();
  await main.getByRole("checkbox", { name: zh ? /已忽略/ : /Ignored/ }).check();
  await main.getByRole("button", { name: zh ? "预览恢复" : "Preview restore" }).first().click();
  await page.getByRole("dialog").getByText(zh ? "确认恢复" : "Confirm restore").waitFor();
  await page.getByText(zh ? "撤销" : "Undo", { exact: true }).waitFor({ state: "hidden" });
  await shot("history");

  // Saving a demo provider changes the list of newly discovered models. Capture setup last.
  await visit("setup", 1060, 810);
  await main.getByText(zh ? "智能引导" : "Smart setup", { exact: true }).waitFor();
  await main.getByRole("button", { name: /Codex/ }).click();
  await main.getByRole("button", { name: /Claude Code/ }).click();
  await shot("setup");

  // Smart setup skips the source step when the demo already has models.
  const click = (label) => main.getByRole("button", { name: label, exact: true }).click();
  await click(zh ? "开始配置" : "Start setup");
  await click(zh ? "‹ 返回" : "‹ Back");
  await click(zh ? "填写 API Key" : "Enter API key");
  await main.getByPlaceholder(zh ? "供应商名称" : "Provider name").fill("Example API");
  await main.getByPlaceholder("https://api.example.com/v1").fill("https://api.example.com/v1");
  await main.getByPlaceholder("API Key").fill("demo-only-placeholder");
  await click(zh ? "获取模型" : "Fetch models");
  const save = main.getByRole("button", {
    name: zh ? "保存供应商和已选模型" : "Save provider and selected models",
  });
  await save.waitFor();
  await shot("setup-source");
  await save.click();
  await click(zh ? "下一步" : "Next");
  await click(zh ? "确认并应用" : "Confirm and apply");
  await page.getByRole("dialog").getByText(/gpt-5\.2/).first().waitFor();
  await page.getByText(zh ? "供应商配置已保存" : "Provider settings saved").waitFor({ state: "hidden" });
  await shot("setup-confirm");
  await page.close();
}

try {
  await build(config);
  server = await preview(config);
  const url = new URL("demo/index.html", server.resolvedUrls.local[0]);
  browser = await chromium.launch();
  await Promise.all(["zh-CN", "en-US"].map((locale) => capture(locale, url)));
  // Keep the old gallery intact if a route or translation failed.
  await mkdir(readme, { recursive: true });
  await mkdir(website, { recursive: true });
  for (const file of images) {
    if (!/^setup-(source|confirm)-/.test(file)) {
      await copyFile(join(temp, file), join(readme, file));
    }
    if (!/^(storage|cursor-features|cursor-models)-/.test(file)) {
      await copyFile(join(temp, file), join(website, file));
    }
  }
} finally {
  await browser?.close();
  await server?.close();
  await rm(temp, { recursive: true, force: true });
}
