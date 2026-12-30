import { expect, test } from "@playwright/test";
import { shot } from "./shots";
for (const role of ["owner", "admin", "support", "auditor"]) {
  test(
    "staff navigation and revocation for " + role,
    async ({ page, context }) => {
      let signedIn = true;
      await context.route("**/console/api/v1/**", async (r) => {
        if (!signedIn) return r.fulfill({ status: 401 });
        if (r.request().url().endsWith("/me"))
          return r.fulfill({
            json: { id: "test", csrf: "test", recent: true, role },
          });
        const path = new URL(r.request().url()).pathname.split("/").pop();
        if (path === "health")
          return r.fulfill({
            json: { fresh: true, maintenance: false, stopped: false },
          });
        if (path === "audit")
          return r.fulfill({
            json: [
              {
                action: "staff_disable",
                result: "applied",
                at: "2026-12-20T14:01:00Z",
              },
            ],
          });
        if (path === "cases") {
          expect(role).not.toBe("auditor");
          return r.fulfill({
            json: [
              { decision: null },
              { decision: "review" },
              { decision: "reject" },
            ],
          });
        }
        if (path === "approvals") {
          expect(["admin", "owner"]).toContain(role);
          return r.fulfill({ json: [] });
        }
        expect(path).toBe("overview");
        return r.fulfill({
          json: { registered: 120, verified: 111, banned: 2, week: 17 },
        });
      });
      await page.goto("/console.html");
      await expect(page.locator(".metrics")).toContainText("120");
      await expect(page.locator(".overview .event")).toContainText("停用员工账号");
      await expect(
        page.locator(".overview a[href='/console/cases']"),
      ).toHaveCount(role === "auditor" ? 0 : 1);
      if (role !== "auditor")
        await expect(
          page.locator(".overview a[href='/console/cases'] b"),
        ).toHaveText("2");
      await expect(
        page.locator(".overview a[href='/console/approvals']"),
      ).toHaveCount(["owner", "admin"].includes(role) ? 1 : 0);
      const pages = [
        "",
        ...(role === "auditor" ? [] : ["users", "cases"]),
        ...(["admin", "owner"].includes(role)
          ? ["site", "security", "approvals"]
          : []),
        ...(role === "owner" ? ["staff"] : []),
        "audit",
        "health",
      ];
      expect(
        await page
          .locator("nav a")
          .evaluateAll((links) => links.map((a) => a.getAttribute("href"))),
      ).toEqual(pages.map((p) => "/console/" + p));
      expect(await page.locator("body").innerText()).not.toMatch(
        /电脑|机器|设备|browser_id|binding|device/i,
      );
      if (role === "owner") {
        await shot(page, "console-overview");
        await page.setViewportSize({ width: 320, height: 568 });
        await page.emulateMedia({ colorScheme: "dark" });
        expect(
          await page.evaluate(() => document.documentElement.scrollWidth),
        ).toBe(320);
        await shot(page, "console-mobile");
      }
      signedIn = false;
      await page.evaluate(() => window.dispatchEvent(new Event("focus")));
      await expect(page.locator("nav")).toHaveCount(0);
      await expect(
        page.getByRole("link", { name: "管理员登录" }),
      ).toBeVisible();
    },
  );
}
test("an expired staff callback never exposes protocol errors", async ({
  page,
}) => {
  await page.route("**/console/api/v1/me", (r) => r.fulfill({ status: 401 }));
  await page.goto("/console.html#login-expired");
  await expect(page.getByRole("status")).toContainText("登录已过期");
  await expect(page.getByRole("link", { name: "重新登录" })).toHaveAttribute(
    "href",
    "/console/auth/login",
  );
  expect(new URL(page.url()).hash).toBe("");
  await shot(page, "console-expired");
});

test("staff waits for the winning tab's session without repeating the callback", async ({
  page,
}) => {
  let reads = 0;
  await page.route("**/console/api/v1/me", (r) =>
    ++reads < 3
      ? r.fulfill({ status: 401 })
      : r.fulfill({
          json: { id: "staff", csrf: "test", recent: true, role: "owner" },
        }),
  );
  await page.route("**/console/api/v1/overview", (r) =>
    r.fulfill({ json: { registered: 4, verified: 3, banned: 0, week: 1 } }),
  );
  await page.goto("/console.html#login-complete");
  await expect(page.locator(".metrics")).toContainText("4");
  expect(new URL(page.url()).hash).toBe("");
  expect(reads).toBeGreaterThanOrEqual(3);
});

test("restoring a pending action only queries the receipt and never repeats the mutation", async ({
  page,
}) => {
  const id = "edae5392-b887-40a9-b968-51ce809d2b91";
  let status = "pending",
    writes = 0,
    reads = 0;
  await page.route("**/console/api/v1/**", (r) => {
    if (r.request().method() !== "GET") writes++;
    const path = new URL(r.request().url()).pathname;
    if (path.endsWith("/me"))
      return r.fulfill({
        json: { id: "test", csrf: "test", role: "admin", recent: true },
      });
    if (path.endsWith("/actions/" + id)) {
      reads++;
      return r.fulfill({ json: { status } });
    }
    if (path.endsWith("/overview"))
      return r.fulfill({ json: { registered: 30 } });
    if (path.endsWith("/health")) return r.fulfill({ json: { fresh: true } });
    return r.fulfill({ json: [] });
  });
  await page.goto("/console.html");
  await expect(page.locator(".metrics")).toBeVisible();
  await page.evaluate(
    (id) => sessionStorage.setItem("crbyok-console-action", id),
    id,
  );
  await page.reload();
  await expect(page.locator(".receipt")).toContainText("等待另一位管理员复核");
  status = "applied";
  await page.getByRole("button", { name: "查询结果" }).click();
  await expect(page.locator(".receipt")).toContainText("已生效");
  await page.reload();
  await expect(page.locator(".metrics")).toBeVisible();
  await expect(page.locator(".receipt")).toHaveCount(0);
  expect(reads).toBe(2);
  expect(writes).toBe(0);
});
