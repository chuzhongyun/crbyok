import { expect, test } from "@playwright/test";
import { confirmClientsIfNeeded } from "./client-selection";
import { E2E_TOKEN, HARNESS_READY } from "./env";

test("welcome choices, empty layout, restoration and order survive page loads", async ({ page }, info) => {
  await page.setViewportSize({ width: 1000, height: 680 });
  const notice = page.getByRole("button", { name: "我知道了", exact: true });
  await page.addLocatorHandler(notice, () => notice.click());
  await page.route("**/api/v2/harness/cursor/status", (route) =>
    route.fulfill({ json: { ...HARNESS_READY, cursor_version: "3.35.11" } }),
  );
  await page.route("**/api/v2/harness/claude-desktop/status", (route) =>
    route.fulfill({ json: { installed: false, enabled: false, config_state: "not_taken_over" } }),
  );
  for (const client of ["codex", "claude-code"]) {
    await page.route("**/api/v2/harness/" + client + "/status", (route) =>
      route.fulfill({
        json: {
          enabled: false,
          config_state: "not_taken_over",
          runtimes: [],
          config: {},
          config_path: "test",
          base_url: "",
          has_token: false,
        },
      }),
    );
  }
  const errors: string[] = [];
  page.on("pageerror", (error) => errors.push(error.message));
  const writes: string[] = [];
  page.on("request", (request) => {
    if (request.method() === "PUT") writes.push(new URL(request.url()).pathname);
  });
  const capture = async (name: string) => {
    await page.screenshot({ path: info.outputPath(name + ".png"), animations: "disabled" });
  };
  const dialog = page.getByRole("dialog");
  const button = (name: string) => page.getByRole("button", { name, exact: true });
  const nav = page.getByRole("navigation", { name: "主菜单" });
  const clients = nav.locator('a[href*="/harness/"]');
  await page.goto("./#/?token=" + E2E_TOKEN);
  const welcome = page.getByRole("main");
  await expect(welcome.getByText("欢迎使用 CR BYOK", { exact: true })).toBeVisible();
  const cursor = welcome.getByRole("button", { name: /Cursor/ }).first();
  const codex = welcome.getByRole("button", { name: /Codex/ }).first();
  await cursor.click();
  await codex.click();
  await expect(cursor).toHaveAttribute("aria-pressed", "true");
  await expect(codex).toHaveAttribute("aria-pressed", "true");
  await capture("selection");
  await button("跳过引导").click();
  await button("编辑客户端").click();
  await expect(dialog).toHaveAccessibleName("编辑客户端");
  for (const label of await dialog.locator("label").all()) {
    const input = label.locator("input");
    if ((await input.isChecked()) !== (await label.innerText()).includes("Codex")) await label.click();
  }
  await dialog.getByRole("button", { name: "保存", exact: true }).click();
  await expect(dialog).toBeHidden();
  await expect(clients).toHaveText(["Codex"]);
  expect(writes.filter((path) => path.includes("/harness/") || path.endsWith("/tab"))).toEqual([]);
  await expect(nav.getByRole("link", { name: "添加客户端" })).toBeVisible();
  await capture("single");
  await button("编辑客户端").click();
  await dialog.locator("label").filter({ hasText: "Codex" }).click();
  await dialog.getByRole("button", { name: "保存", exact: true }).click();
  await expect(clients).toHaveCount(0);
  await expect(nav.getByRole("link",{name:"添加客户端",exact:true})).toBeVisible();
  await capture("empty");
  await page.goto("./?reload=1#/harness/codex?token=" + E2E_TOKEN);
  await button("编辑客户端").click();
  await button("恢复默认").click();
  const grips = dialog.locator("[data-grip]");
  await grips.nth(1).dragTo(grips.first());
  await expect(dialog.locator("label").first()).toHaveText("Codex");
  await button("下移 Codex").click();
  await button("上移 Codex").click();
  await dialog.getByRole("button", { name: "保存", exact: true }).click();
  await expect(clients).toHaveText(["Codex", "Cursor", "Claude Code", "Claude Desktop"]);
  await page.goto("./?reload=2#/?token=" + E2E_TOKEN);
  await expect(clients).toHaveText(["Codex", "Cursor", "Claude Code", "Claude Desktop"]);
  await button("编辑客户端").click();
  await button("恢复默认").click();
  await dialog.getByRole("button", { name: "保存", exact: true }).click();
  await expect(clients).toHaveText(["Cursor", "Codex", "Claude Code", "Claude Desktop"]);
  await expect(nav.getByRole("link", { name: "添加客户端" })).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("daily navigation rows stay evenly spaced in text and icon sidebars", async ({ page }) => {
  await page.route("**/api/v2/harness/cursor/status", (route) => route.fulfill({ json: HARNESS_READY }));
  await page.goto("./#/calls?token=" + E2E_TOKEN);
  await confirmClientsIfNeeded(page);
  const nav = page.getByRole("navigation", { name: "主菜单" });
  const calls = nav.getByRole("link", { name: "调用记录", exact: true });
  await expect(calls).toHaveAttribute("aria-current", "page");
  for (const [width, height] of [[1000, 680], [820, 558], [1000, 691], [1280, 900]]) {
    await page.setViewportSize({ width, height });
    const [home, selected, usage] = await nav.locator("a").evaluateAll((links) =>
      links.slice(0, 3).map((link) => link.getBoundingClientRect().toJSON()),
    );
    const gap = selected.top - home.bottom;
    expect(gap).toBeGreaterThan(0);
    expect(usage.top - selected.bottom).toBeCloseTo(gap);
    await expect(nav.getByRole("link", { name: "设置", exact: true })).toBeInViewport({ ratio: 1 });
  }
});

test("hiding entries redistributes sidebar space without moving settings", async ({ page }) => {
  await page.setViewportSize({ width: 1000, height: 680 });
  await page.route("**/api/v2/harness/cursor/status", (route) => route.fulfill({ json: HARNESS_READY }));
  await page.route("**/api/v2/promotions", (route) =>
    route.fulfill({ json: { announcements: [], promotions: [] } }),
  );
  await page.goto("./#/directory?token=" + E2E_TOKEN);
  await confirmClientsIfNeeded(page);
  const nav = page.getByRole("navigation", { name: "主菜单" });
  const home = nav.getByRole("link", { name: "首页", exact: true });
  const settings = nav.getByRole("link", { name: "设置", exact: true });
  const options = page.getByRole("main").getByRole("checkbox");
  const height = () => home.evaluate((link) => link.getBoundingClientRect().height);
  const tools = nav.getByRole("region", { name: "工具与扩展" });
  await expect(nav.getByRole("button", { name: "编辑客户端" })).toBeEnabled();
  await expect(options).toHaveCount(10);
  const full = await height();
  const footer = await settings.boundingBox();
  for (const name of ["插件管理", "远程控制", "API 服务"]) {
    await page.getByRole("main").getByRole("checkbox", { name, exact: true }).uncheck();
  }
  await expect(tools).toHaveCount(0);
  expect(await height()).toBeGreaterThan(full);
  await expect(nav.getByRole("link", { name: "回收站" })).toBeInViewport({ ratio: 1 });
  expect(await settings.boundingBox()).toEqual(footer);

  await page.setViewportSize({ width: 820, height: 558 });
  const reduced = await height();
  for (const option of await options.all()) await option.uncheck();
  expect(await height()).toBeGreaterThan(reduced);
  expect(await height()).toBeLessThanOrEqual(36);
  await expect(settings).toBeInViewport({ ratio: 1 });

  await page.setViewportSize({ width: 1000, height: 680 });
  await page.getByRole("main").getByRole("button", { name: "恢复默认", exact: true }).click();
  await expect(tools).toHaveCount(1);
  expect(await height()).toBeCloseTo(full);
});

test("client shortcuts follow visibility and preference controls share the desktop dropdown", async ({ page }) => {
  await page.setViewportSize({ width: 1000, height: 680 });
  await page.route("**/api/v2/promotions", (route) => route.fulfill({ json: { announcements: [], promotions: [] } }));
  await page.route("**/api/v2/harness/cursor/status", (route) => route.fulfill({ json: HARNESS_READY }));
  await page.goto("./#/settings?token=" + E2E_TOKEN);
  await confirmClientsIfNeeded(page);
  const main = page.getByRole("main");
  const nav = page.getByRole("navigation", { name: "主菜单" });
  await main.getByRole("link", { name: "外观与导航" }).click();
  await expect(nav.getByRole("link", { name: "个性化" })).toHaveAttribute("aria-current", "page");
  await expect(main.getByRole("heading", { name: "个性化", exact: true })).toBeVisible();
  const add = page.getByRole("link", { name: "添加客户端", exact: true });
  await expect(main.getByRole("link", { name: "Claude Desktop" })).toBeVisible();
  await expect(nav.locator('a[href*="/harness/"]')).toHaveCount(4);
  await expect(add).toHaveCount(0);
  const edit = nav.getByRole("button", { name: /编辑客户端/ });
  const dialog = page.getByRole("dialog", { name: "编辑客户端" });
  const save = dialog.getByRole("button", { name: "保存", exact: true });
  await edit.click();
  await dialog.locator("label").filter({ hasText: "Codex" }).click();
  await save.click();
  await expect(add).toHaveCount(2);
  await edit.click();
  await dialog.getByRole("button", { name: "恢复默认" }).click();
  await save.click();
  await expect(add).toHaveCount(0);

  const side = main.getByRole("button", { name: "侧边栏", exact: true });
  await side.click();
  await expect(page.getByRole("option", { name: "自动" })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(side).toBeFocused();
  await expect(page.getByRole("listbox")).toHaveCount(0);
  await main.getByRole("button", { name: "操作偏好" }).click();
  const cleanup = main.getByRole("button", { name: "达到空间上限时" });
  await cleanup.click();
  await page.getByRole("option", { name: "提醒我手动清理" }).click();
  await expect(cleanup).toHaveText("提醒我手动清理");
  const fields = main.locator('button[aria-haspopup="listbox"], input[type="number"]');
  await expect(fields).toHaveCount(8);
  const sizes = await fields.evaluateAll((items) => items.map((el) => {
    const { x, width, height } = el.getBoundingClientRect();
    return [x, width, height].join(",");
  }));
  expect(new Set(sizes).size).toBe(1);
  await expect(main.locator("select")).toHaveCount(0);
});

test("sidebar icons stay aligned and notices never displace the navigation", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.route("**/api/v2/harness/cursor/status", (route) => route.fulfill({ json: HARNESS_READY }));
  const target = { title: "测试公告", description: "测试内容" };
  const announcement = { id: "layout", version: "1", enabled: true, target, content: target };
  const nav = page.getByRole("navigation", { name: "主菜单" });
  const bell = nav.getByRole("button", { name: /公告与推广/ });
  let withBell = false;
  await page.route("**/api/v2/promotions", (route) =>
    route.fulfill({ json: { announcements: withBell ? [announcement] : [], promotions: [] } }),
  );

  const heights = new Map<number, number>();
  for (const notices of [false, true]) {
    withBell = notices;
    await page.goto("./?notices=" + notices + "#/routing-groups?token=" + E2E_TOKEN);
    await confirmClientsIfNeeded(page);
    await expect(nav.locator('a[href*="/harness/"]')).toHaveCount(4);
    await expect(nav.getByRole("button", { name: /编辑客户端/ })).toBeEnabled();
    await expect(bell).toHaveCount(notices ? 1 : 0);
    for (const [width, height] of [[1024, 820], [1000, 680], [871, 680], [820, 558]]) {
      await page.setViewportSize({ width, height });
      await expect(nav.getByRole("link", { name: "设置" })).toBeInViewport({ ratio: 1 });
      const metrics = await nav.evaluate(async (menu) => {
        await document.fonts.ready;
        await new Promise<void>((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => resolve())));
        const center = (el: Element) => {
          const { x, width } = el.getBoundingClientRect();
          return x + width / 2;
        };
        const links = Array.from(menu.querySelectorAll("a"));
        const icons = (selector: string) => Array.from(menu.querySelectorAll(selector), center);
        const brand = menu.querySelector("strong")!;
        const toggle = menu.querySelector('button[aria-label="切换侧栏"]')!;
        return {
          rows: icons("section a svg, section a img, a[href$='/directory'] svg"),
          buttons: icons("button[aria-label^='编辑客户端'] svg, button[aria-label^='公告与推广'] svg"),
          toggle: center(toggle),
          opticalOffset: center(toggle) - center(toggle.querySelector("svg")!),
          settings: center(menu.querySelector("a[href$='/settings'] svg")!),
          logo: center(brand.previousElementSibling!),
          search: center(menu.querySelector('button[aria-label="找功能"] svg')!),
          headerGap: toggle.getBoundingClientRect().top - brand.getBoundingClientRect().top,
          clipped: links.flatMap((link) => {
            const label = link.querySelector("span")!;
            return label.scrollWidth > label.clientWidth ? [label.textContent] : [];
          }),
          height: links[0].getBoundingClientRect().height,
        };
      });
      const aligned = (positions: number[]) => expect(Math.max(...positions) - Math.min(...positions)).toBeLessThan(0.5);
      expect(metrics.opticalOffset).toBeCloseTo(1, 1);
      if (width === 820) {
        aligned([...metrics.rows, ...metrics.buttons, metrics.toggle, metrics.search, metrics.settings]);
        continue;
      }
      aligned([...metrics.rows, metrics.logo]);
      aligned([...metrics.buttons, metrics.toggle]);
      if (height === 820) aligned([metrics.search, metrics.logo]);
      expect(metrics.headerGap).toBeLessThanOrEqual(0);
      expect(metrics.clipped, String(width)).toEqual([]);
      expect(metrics.height).toBeGreaterThanOrEqual(height === 820 ? 32 : 28);
      if (notices) {
        const home = nav.getByRole("link", { name: "首页", exact: true });
        await expect.poll(() => home.evaluate((row) => row.getBoundingClientRect().height)).toBe(heights.get(width));
      } else heights.set(width, metrics.height);
      await expect(nav.getByRole("link", { name: "回收站" })).toBeInViewport({ ratio: 1 });
    }
  }

  await bell.click();
  const list = page.getByRole("dialog", { name: "公告与推广" });
  await list.getByRole("button", { name: /^测试公告/ }).click();
  await expect(list).toBeHidden();
  await expect(page.getByRole("dialog", { name: "测试公告" })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(bell).toHaveAccessibleName("公告与推广");
});
