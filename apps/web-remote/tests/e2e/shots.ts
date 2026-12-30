import { type Page } from "@playwright/test";
import { mkdtempSync } from "node:fs";
import { join } from "node:path";
import { tmpdir } from "node:os";
const dir =
  process.env.WEB_REMOTE_SCREENSHOTS ??
  mkdtempSync(join(tmpdir(), "crbyok-web-shots-"));
export async function shot(page: Page, name: string) {
  await page.screenshot({
    path: join(dir, name + ".png"),
    animations: "disabled",
  });
}
