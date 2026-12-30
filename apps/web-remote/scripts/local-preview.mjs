// Isolated synthetic desktop, local WSS and compiled Web site. No external targets.
import { chromium } from "playwright";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { access, mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { createInterface as terminal } from "node:readline/promises";
import { fileURLToPath } from "node:url";

if (!process.stdin.isTTY || !process.stdout.isTTY)
  throw new Error("请使用交互终端");
const bin = fileURLToPath(
  new URL("../../../target/debug/examples/remote_web_fixture", import.meta.url),
);
await access(bin);
const scratch = await mkdtemp(join(tmpdir(), "web-preview-"));
const fixture = spawn(bin, ["default"], {
  env: { ...process.env, CRBYOK_DATA_DIR: scratch, TMPDIR: scratch },
  stdio: ["pipe", "pipe", "ignore"],
});
const output = createInterface({ input: fixture.stdout })[
  Symbol.asyncIterator
]();
const ui = terminal({ input: process.stdin, output: process.stdout });
const cancel = new AbortController();
const stop = () => cancel.abort();
ui.once("SIGINT", stop);
ui.once("close", stop);
process.once("SIGTERM", stop);
process.once("SIGINT", stop);
fixture.once("exit", stop);
const exited = once(fixture, "exit");
async function command(text) {
  if (text) fixture.stdin.write(text + "\n");
  const next = await output.next();
  if (next.done) throw new Error("fixture stopped");
  return next.value;
}
const ask = (prompt) => ui.question(prompt, { signal: cancel.signal });
let context;
try {
  const origin = await command();
  if (!/^https:\/\/127\.0\.0\.1:\d+$/.test(origin))
    throw new Error("Unexpected origin");
  context = await chromium.launchPersistentContext(join(scratch, "profile"), {
    headless: false,
    ignoreHTTPSErrors: true,
  });
  context.once("close", stop);
  const page = context.pages()[0];
  page.once("close", stop);
  await context.route("**/*", (route) =>
    new URL(route.request().url()).origin === origin
      ? route.continue()
      : route.abort(),
  );
  const cdp = await context.newCDPSession(page);
  await cdp.send("Browser.grantPermissions", {
    origin,
    permissions: ["durableStorage"],
  });
  console.log("隔离预览，仅限合成数据。关闭窗口或按 Ctrl+C 退出。", origin);
  const choice = await ask(
    "输入 read 测试只读或 write 测试消息，其他输入退出。\n> ",
  );
  if (choice === "read" || choice === "write") {
    await command(choice);
    await context.addCookies([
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
    await page
      .locator('input[type="file"]')
      .setInputFiles({
        name: "preview.crbyok",
        mimeType: "application/octet-stream",
        buffer: Buffer.from(await command("recovery"), "hex"),
      });
    if (
      (await ask(
        "点击网页上的连接按钮。输入 revoke 移除电脑，回车退出。\n> ",
      )) === "revoke"
    ) {
      await command("revoke");
      await ask("已撤销，回车退出。");
    }
  }
} catch {
  if (!cancel.signal.aborted) {
    console.error(
      "预览启动或登记失败。请检查本地构建、Chromium 和 PostgreSQL。",
    );
    process.exitCode = 1;
  }
} finally {
  ui.close();
  if (context) await context.close();
  fixture.stdin.end();
  await exited;
  await rm(scratch, { recursive: true, force: true });
}
