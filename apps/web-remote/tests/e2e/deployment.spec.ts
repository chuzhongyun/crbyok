import { expect, test } from "@playwright/test";
import { readFileSync } from "node:fs";
import { startDesktop } from "./desktop";

test.use({ ignoreHTTPSErrors: true });
test("deployed content policy permits the built WASM, enrollment and session view", async ({
  page,
}) => {
  const template = readFileSync("../../deploy/web-remote/nginx.conf", "utf8");
  const policy = template.match(/add_header Content-Security-Policy "([^"]+)" always;/)?.[1];
  if (!policy) throw new Error("Missing content policy");
  const d = await startDesktop();
  try {
    await page.addInitScript(() => {
      document.addEventListener("securitypolicyviolation", (event) => {
        document.documentElement.dataset.cspViolation = event.effectiveDirective;
      });
    });
    const documentResponse = page.waitForResponse(
      (response) => response.request().resourceType() === "document",
    );
    await d.connect(page);
    const headers = (await documentResponse).headers();
    expect(headers["content-security-policy"]).toBe(
      policy.replace("${WEB_HOST}", new URL(d.origin).host),
    );
    expect(await page.evaluate(() => document.documentElement.dataset.cspViolation)).toBeUndefined();
    await expect(page.locator(".message strong")).toHaveText("连接成功");
    expect(await page.evaluate(() => document.documentElement.dataset.cspViolation)).toBeUndefined();
  } finally {
    await d.close();
  }
});
