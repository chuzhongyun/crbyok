// Local-only Chromium benchmark. Run after building dist and remote_web_fixture.
// Force an ICE setup failure in the test page only, without changing production behavior.
import { chromium } from "playwright";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { createInterface } from "node:readline";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import assert from "node:assert/strict";

const executable = fileURLToPath(
  new URL("../../../target/debug/examples/remote_web_fixture", import.meta.url),
);
const modes = ["relay", "direct", "fallback"];
const samples = Object.fromEntries(modes.map((mode) => [mode, []]));

async function measure(browser, group) {
  const dir = await mkdtemp(join(tmpdir(), "remote-benchmark-"));
  const child = spawn(executable, ["default"], {
    env: {
      ...process.env,
      CRBYOK_DATA_DIR: dir,
      WEB_RTC: "1",
      WEB_BROWSER_APPROVAL: "1",
    },
    stdio: ["pipe", "pipe", "inherit"],
  });
  const exited = once(child, "close");
  const lines = createInterface({ input: child.stdout })[
    Symbol.asyncIterator
  ]();
  async function command(input) {
    if (input) child.stdin.write(input + "\n");
    const line = await lines.next();
    if (line.done) throw new Error("Fixture exited");
    return line.value;
  }
  const ctx = await browser.newContext({
    ignoreHTTPSErrors: true,
    locale: "zh-CN",
  });
  try {
    const origin = await command();
    assert.match(origin, /^https:\/\/127\.0\.0\.1:\d+$/);
    const page = await ctx.newPage();
    page.setDefaultTimeout(13000);
    await page.addInitScript(() => {
      window.peers = [];
      window.RTCPeerConnection = class extends RTCPeerConnection {
        constructor(c) {
          super(c);
          window.peers.push(this);
        }
        async setRemoteDescription(sdp) {
          if (window.block) throw new DOMException("No UDP", "NetworkError");
          return super.setRemoteDescription(sdp);
        }
      };
    });
    await command("write");
    await ctx.addCookies([
      {
        name: "__Host-crbyok_session",
        value: await command("login"),
        url: origin + "/",
        httpOnly: true,
        secure: true,
        sameSite: "Strict",
      },
    ]);
    await page.goto(origin);
    await page.locator("input[type=file]").setInputFiles({
      name: "test.crbyok",
      mimeType: "application/octet-stream",
      buffer: Buffer.from(await command("recovery"), "hex"),
    });
    const connect = page.getByRole("button", { name: "连接", exact: true });
    const check = page.getByLabel("优先直连，失败时中继");
    for (let n = 0; n < 3; n++) {
      for (let i = 0; i < 3; i++) {
        const name = modes[(group + n + i) % 3];
        await check.waitFor();
        await check.setChecked(name !== "relay");
        const initial = await page.evaluate((block) => {
          window.block = block;
          return window.peers.length;
        }, name === "fallback");
        const t = performance.now();
        await connect.click();
        await page
          .getByText(name === "direct" ? "WebRTC 直连" : "加密中继", {
            exact: true,
          })
          .waitFor();
        await page.getByText("/synthetic/work", { exact: true }).waitFor();
        const elapsed = Math.round(performance.now() - t);
        assert.equal(
          (await page.evaluate(() => window.peers.length)) - initial,
          name === "relay" ? 0 : 1,
        );
        if (name === "direct")
          assert(
            await page.evaluate(async () =>
              Array.from((await window.peers.at(-1).getStats()).values()).some(
                (x) =>
                  x.type === "candidate-pair" &&
                  x.nominated &&
                  x.state === "succeeded" &&
                  x.bytesReceived > 0,
              ),
            ),
          );
        await page.getByRole("button", { name: "断开", exact: true }).click();
        await check.waitFor();
        assert(
          await page.evaluate(() =>
            window.peers.every((p) => p.connectionState === "closed"),
          ),
        );
        samples[name].push(elapsed);
      }
    }
  } finally {
    await ctx.close();
    child.stdin.end();
    await exited;
    await rm(dir, { recursive: true, force: true });
  }
}
const browser = await chromium.launch();
try {
  for (let group = 0; group < 10; group++) await measure(browser, group);
  for (const [mode, t] of Object.entries(samples)) {
    assert.equal(t.length, 30);
    t.sort((a, b) => a - b);
    console.log(
      JSON.stringify({
        mode,
        medianMs: (t[14] + t[15]) / 2,
        p95Ms: t[28],
        milliseconds: t,
      }),
    );
  }
  assert(samples.fallback[28] - samples.relay[28] <= 5000);
} finally {
  await browser.close();
}
