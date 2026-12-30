import { expect, test } from "@playwright/test";
import { startDesktop } from "./desktop";

test.use({ ignoreHTTPSErrors: true });

test("browser registration keeps messages and projects out of client storage", async ({
  page,
}) => {
  const d = await startDesktop();
  try {
    await d.connect(page, true);
    const marker = "isolated-user-marker-58c3";
    await page.getByLabel("消息", { exact: true }).fill(marker);
    await page.getByRole("button", { name: "发送", exact: true }).click();
    await expect(page.getByText("已送达电脑")).toBeVisible();
    await expect(
      page.locator(".message").filter({ hasText: "已收到本次请求" }),
    ).toHaveCount(1);
    expect(page.url()).toBe(d.origin + "/");
    const raw = await page.evaluate(async () => {
      const db = await new Promise<IDBDatabase>((resolve, reject) => {
        const req = indexedDB.open("crbyok-account-v1");
        req.onsuccess = () => resolve(req.result);
        req.onerror = () => reject(req.error);
      });
      const records = await new Promise<unknown[]>((resolve, reject) => {
        const req = db
          .transaction("identities")
          .objectStore("identities")
          .getAll();
        req.onsuccess = () => resolve(req.result);
        req.onerror = () => reject(req.error);
      });
      db.close();
      return JSON.stringify({
        records,
        localStorage,
        sessionStorage,
        caches: await caches.keys(),
      });
    });
    for (const word of [marker, "/synthetic/work", await d.command("recovery")])
      expect(raw.includes(word)).toBe(false);
    expect(await d.command("count")).toBe("1");
  } finally {
    await d.close();
  }
});
