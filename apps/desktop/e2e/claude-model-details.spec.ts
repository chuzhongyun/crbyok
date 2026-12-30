import { expect, test } from "@playwright/test";
import { E2E_TOKEN, HARNESS_READY } from "./env";

test("Claude model details expand, copy only the variable name and never edit configuration", async ({ page }, info) => {
  const copied: string[] = [];
  const writes: string[] = [];
  await page.exposeFunction("captureCopy", (value: string) => { copied.push(value); });
  await page.addInitScript(() => {
    sessionStorage.setItem("crbyok:sidebar-skipped", "1");
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { writeText: Reflect.get(window, "captureCopy") },
    });
  });
  await page.route("**/api/v2/harness/cursor/status", route => route.fulfill({ json: HARNESS_READY }));
  await page.route("**/api/v2/harness/claude-code/**", route => {
    const request = route.request();
    if (request.method() !== "GET") {
      writes.push(request.url());
      return route.abort();
    }
    return route.fulfill({ json: {
      config_state: "not_taken_over", enabled: false, runtimes: [], config: {},
      config_path: "~/.claude/settings.json", base_url: "", has_token: false,
    } });
  });
  await page.setViewportSize({ width: 820, height: 558 });
  await page.goto("./#/harness/claude-code?token=" + E2E_TOKEN);
  const details = page.locator("details").filter({ hasText: "技术详情" });
  const summary = details.locator("summary");
  const mappings = details.locator("dl");
  await expect(summary).toBeVisible();
  await expect(mappings).toBeHidden();
  await summary.press("Enter");
  await expect(mappings.locator("dt")).toHaveText(["默认模型", "Opus", "Sonnet", "Haiku"]);
  await expect(mappings.locator("code").first()).toHaveText("settings.json · model & modelPicker");
  await mappings.locator("dt").first().click();
  for (const colorScheme of ["light", "dark"] as const) {
    await page.emulateMedia({ colorScheme });
    await expect(page.locator("html")).toHaveAttribute("data-theme", "default-" + colorScheme);
    await expect(mappings).toBeVisible();
    expect(await details.evaluate(el => el.scrollWidth <= el.clientWidth)).toBe(true);
    await details.screenshot({ path: info.outputPath(colorScheme + ".png"), animations: "disabled" });
  }
  const variables = ["OPUS", "SONNET", "HAIKU"].map(name => "ANTHROPIC_DEFAULT_" + name + "_MODEL");
  for (const variable of variables) {
    await mappings.getByRole("button", { name: "复制 " + variable, exact: true }).click();
  }
  await expect.poll(() => copied).toEqual(variables);
  await expect(page.getByText("已复制", { exact: true })).toBeVisible();
  await page.evaluate(() => { Object.defineProperty(navigator, "clipboard", { value: undefined }); });
  await mappings.getByRole("button").first().press("Enter");
  await expect(page.getByText("当前浏览器无法写入剪贴板，请手动复制。")).toBeVisible();
  await expect(mappings).toBeVisible();
  await summary.press("Space");
  await expect(mappings).toBeHidden();
  await expect(page.getByRole("button", { name: "保存", exact: true })).toBeDisabled();
  expect(writes).toEqual([]);
});
