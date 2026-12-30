import { expect, test } from "@playwright/test";
import { shot } from "./shots";

test("five first visits share one short preparation and keep independent destinations", async ({
  context,
}) => {
  let created = 0,
    ready = false;
  await context.route("**/auth/prepare", async (route) => {
    expect(route.request().method()).toBe("POST");
    const fresh = !ready;
    if (fresh) created++;
    await new Promise((resolve) => setTimeout(resolve, 60));
    ready = true;
    await route.fulfill({
      status: 204,
      headers: { "X-Login-Binding": fresh ? "created" : "ready" },
    });
  });
  await context.route(/\/auth\/(register|login|recover|restore)\?/, (route) =>
    route.fulfill({ contentType: "text/html", body: "Accepted" }),
  );
  const pages = await Promise.all(
    Array.from({ length: 5 }, () => context.newPage()),
  );
  await Promise.all(
    pages.map(async (p, i) => {
      const path =
        "/auth/" +
        ["register", "login", "recover", "restore", "login"][i] +
        "?locale=" +
        (i === 4 ? "en" : "zh-CN");
      await p.goto("/#start:" + path);
      await expect(p.locator("body")).toHaveText("Accepted");
      expect(p.url()).toBe(new URL(path, p.url()).href);
    }),
  );
  expect(created).toBe(1);
});

test("blocked cookies stop the entry once and clear the address", async ({
  page,
}) => {
  let requests = 0;
  await page.route("**/auth/prepare", (route) => {
    requests++;
    return route.fulfill({
      status: 204,
      headers: { "X-Login-Binding": "created" },
    });
  });
  await page.route("**/api/v1/**", (route) => route.fulfill({ status: 401 }));
  await page.goto("/#start:/auth/login");
  await expect(page.getByRole("alert")).toContainText("Cookie");
  expect(new URL(page.url()).hash).toBe("");
  expect(requests).toBe(2);
  await shot(page, "cookies-disabled");
});

test("without Web Locks a racing cookie stops before login and leaves no receipt", async ({
  page,
}) => {
  await page.addInitScript(() =>
    Object.defineProperty(navigator, "locks", { value: undefined }),
  );
  let attempts = 0;
  await page.route("**/auth/prepare", (route) => {
    const receipt = route.request().headers()["x-login-receipt"];
    expect(receipt).toBe(++attempts === 1 ? "request" : "test-receipt");
    return route.fulfill(
      attempts === 1
        ? {
            status: 204,
            headers: {
              "X-Login-Binding": "created",
              "X-Login-Receipt": "test-receipt",
            },
          }
        : { status: 409 },
    );
  });
  await page.route("**/api/v1/**", (route) => route.fulfill({ status: 401 }));
  await page.goto("/#start:/auth/login");
  await expect(page.getByRole("alert")).toContainText("Cookie");
  expect(attempts).toBe(2);
  expect(
    await page.evaluate(() =>
      JSON.stringify([location.href, sessionStorage, localStorage]),
    ),
  ).not.toContain("test-receipt");
});

for (const staff of [false, true]) {
  test(`rate limit on ${staff ? "staff" : "user"} preparation shows a wait without replay`, async ({
    page,
  }) => {
    const prefix = staff ? "/console" : "";
    if (staff) {
      await page.route("**/console/", async (route) => {
        const doc = await page.request.get("/console.html");
        await route.fulfill({ response: doc });
      });
    }
    await page.route("**/api/v1/**", (r) => r.fulfill({ status: 401 }));
    let calls = 0;
    await page.route("**/auth/prepare", (route) => {
      calls++;
      return route.fulfill(
        calls === 1
          ? { status: 204, headers: { "X-Login-Binding": "created" } }
          : { status: 429, headers: { "Retry-After": "10" } },
      );
    });
    await page.goto(
      (staff ? "/console.html" : "/") + "#start:" + prefix + "/auth/login",
    );
    await expect(
      page.getByText("登录请求过于频繁，请等待 10 秒后重试。"),
    ).toBeVisible();
    expect(new URL(page.url()).hash).toBe("");
    expect(calls).toBe(2);
  });
}
