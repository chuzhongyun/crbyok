import { chromium, expect, test } from "@playwright/test";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";

test("a frozen page invalidates its connection and must reconnect on resume", async ({ baseURL }) => {
  // Playwright forces focus on ordinary contexts. Use the default context of
  // an isolated full Chromium process with no emulation to allow real tab hiding.
  const profile = await mkdtemp(join(tmpdir(), "crbyok-lifecycle-"));
  const process = spawn(chromium.executablePath(), [
    "--headless", "--no-first-run", "--no-default-browser-check",
    "--remote-debugging-port=0", "--user-data-dir=" + profile, "about:blank",
  ], { stdio: ["ignore", "ignore", "pipe"] });
  const exited = once(process, "exit");
  const timeout = setTimeout(() => process.kill(), 20000);
  try {
    const lines = createInterface({ input: process.stderr });
    let endpoint = "";
    for await (const line of lines) {
      endpoint = line.match(/DevTools listening on (ws:\/\/127\.0\.0\.1:\d+\/\S+)/)?.[1] ?? "";
      if (endpoint) break;
    }
    expect(endpoint).toBeTruthy();
    const browser = await chromium.connectOverCDP(endpoint, { noDefaults: true });
    try {
      const context = browser.contexts()[0];
      const page = await context.newPage();
      await page.goto(baseURL!);
      // Capture the events in the original document. A later evaluate() can
      // race Chromium's execution context replacement when the page thaws.
      const events: string[] = [];
      page.on("console", message => {
        if (message.text().startsWith("cycle:")) events.push(message.text().slice(6));
      });
      await page.evaluate(async () => {
        const path = "/src/connection/lifecycle.ts";
        const lifecycle = await import(/* @vite-ignore */ path);
        let invalidations = 0;
        lifecycle.watchPageLifecycle(() => { invalidations++; });
        for (const event of ["freeze", "resume", "visibilitychange"]) {
          document.addEventListener(event, e => {
            if (!e.isTrusted) return;
            console.info("cycle:" + (e.type === "visibilitychange" ? document.visibilityState : e.type));
            if (e.type === "visibilitychange" && !document.hidden) {
              console.info("cycle:invalidations=" + invalidations);
            }
          });
        }
      });
      const cdp = await context.newCDPSession(page);
      const other = await context.newPage();
      await other.bringToFront();
      await expect.poll(() => events[0]).toBe("hidden");
      await cdp.send("Page.setWebLifecycleState", { state: "frozen" });
      await expect.poll(() => events[1]).toBe("freeze");
      await cdp.send("Page.setWebLifecycleState", { state: "active" });
      await page.bringToFront();
      await expect.poll(() => events.length).toBe(5);
      expect(events.slice(0, 4)).toEqual(["hidden", "freeze", "resume", "visible"]);
      expect(events[4]).toBe("invalidations=1");
    } finally {
      await browser.close();
    }
  } finally {
    clearTimeout(timeout);
    if (process.exitCode === null) process.kill();
    await exited;
    await rm(profile, { recursive: true, force: true });
  }
});

test("an offline transition retires the connection even when the tab stays visible", async ({ page, context }) => {
  await page.goto("/");
  await page.evaluate(async () => {
    const path = "/src/connection/lifecycle.ts";
    const { watchPageLifecycle } = await import(/* @vite-ignore */ path);
    (window as any).invalidations = 0;
    watchPageLifecycle(() => { (window as any).invalidations++; });
  });
  await context.setOffline(true);
  await expect.poll(() => page.evaluate(() => navigator.onLine)).toBe(false);
  await context.setOffline(false);
  await expect.poll(() => page.evaluate(() => navigator.onLine)).toBe(true);
  expect(await page.evaluate(() => (window as any).invalidations)).toBe(1);
});
