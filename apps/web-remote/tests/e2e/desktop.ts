import { expect, type Page } from "@playwright/test";
import { spawn } from "node:child_process";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";

export async function startDesktop(mode = "default") {
  const dir = await mkdtemp(join(tmpdir(), "crbyok-web-test-"));
  const processHandle = spawn(
    resolve("../../target/debug/examples/remote_web_fixture"),
    [mode],
    {
      env: {
        ...process.env,
        CRBYOK_DATA_DIR: dir,
        WEB_BROWSER_APPROVAL: "1",
        WEB_RTC: "1",
      },
      stdio: ["pipe", "pipe", "inherit"],
    },
  );
  const lines = createInterface({ input: processHandle.stdout })[
    Symbol.asyncIterator
  ]();
  const exited = new Promise<void>((done) =>
    processHandle.once("exit", () => done()),
  );
  async function command(cmd?: string): Promise<string> {
    if (cmd) processHandle.stdin.write(cmd + "\n");
    const result = await lines.next();
    if (result.done) throw new Error("Desktop fixture exited");
    return result.value;
  }
  const origin = await command();
  expect(origin).toMatch(/^https:\/\/127\.0\.0\.1:\d+$/);
  async function close() {
    processHandle.stdin.end();
    await exited;
    await rm(dir, { recursive: true, force: true });
  }
  async function login(page: Page, account: "login" | "other" = "login") {
    await page.context().addCookies([
      {
        name: "__Host-crbyok_session",
        value: await command(account),
        url: origin + "/",
        httpOnly: true,
        secure: true,
        sameSite: "Strict",
        expires: Math.floor(Date.now() / 1000) + 3600,
      },
    ]);
    await page.goto(origin);
    await expect(page.getByRole("heading", { name: "我的电脑" })).toBeVisible();
  }
  async function register(page: Page) {
    await page.locator('input[type="file"]').setInputFiles({
      name: "test.crbyok",
      mimeType: "application/octet-stream",
      buffer: Buffer.from(await command("recovery"), "hex"),
    });
    await expect(page.locator('input[type="file"]')).toHaveCount(0);
  }
  async function connect(page: Page, write = false, name = "Main") {
    expect(await command(write ? "write" : "read")).toBe("ok");
    await login(page);
    if (await page.locator('input[type="file"]').count()) await register(page);
    await page
      .locator("article")
      .filter({ hasText: name })
      .getByRole("button", { name: "连接", exact: true })
      .click();
    if (write)
      await expect(
        page.getByRole("status").filter({ hasText: "可操作" }),
      ).toBeVisible();
    else await connected(page);
  }
  return { dir, origin, close, command, login, register, connect };
}
export async function connected(page: Page) {
  await expect(
    page.getByRole("status").filter({ hasText: "只读" }),
  ).toBeVisible();
  await expect(
    page.getByText("/synthetic/work", { exact: true }),
  ).toBeVisible();
  await expect(page.getByText(/synthetic\/other/)).toHaveCount(0);
}
