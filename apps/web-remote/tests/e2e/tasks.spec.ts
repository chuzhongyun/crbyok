import { expect, test } from "@playwright/test";
import { startDesktop } from "./desktop";
test.use({ ignoreHTTPSErrors: true });
test("watch and close one task output then stop only that task", async ({
  page,
}) => {
  const d = await startDesktop("tasks");
  try {
    await d.connect(page, true);
    await page.getByText("查看输出").click();
    await expect(page.getByText("fixture output")).toBeVisible();
    const connectedAgain = page.waitForEvent("websocket");
    expect(await d.command("gateway")).toBe("ok");
    await connectedAgain;
    await expect(page.getByText("fixture output")).toBeVisible();
    await page.getByText("暂停滚动").click();
    await expect(page.getByText("跟随输出")).toBeVisible();
    await page.getByLabel("搜索当前输出").fill("absent");
    await expect(page.getByText("没有匹配的输出")).toBeVisible();
    await page.getByLabel("搜索当前输出").fill("FIXTURE");
    await expect(page.getByText("fixture output")).toBeVisible();
    await page.getByLabel("搜索当前输出").clear();
    await page.getByText("跟随输出").click();
    await expect(page.getByText("复制当前片段")).toBeEnabled();
    await page.getByText("关闭输出").click();
    await expect(page.getByText("fixture output")).toHaveCount(0);
    page.once("dialog", (dialog) => dialog.accept());
    await page.getByText("停止任务").click();
    await expect
      .poll(async () => JSON.parse(await d.command("actions")))
      .toEqual([{ abort: "build-task" }]);
  } finally {
    await d.close();
  }
});

type Harness = ReturnType<typeof import("./taskHarness").mountTask>;
declare global {
  interface Window {
    taskTest: Harness;
  }
}
test("long output, exit status and reused task id retain distinct subscriptions", async ({
  page,
}) => {
  await page.goto("/");
  await page.evaluate(async () => {
    const url = "/tests/e2e/taskHarness.tsx";
    const { mountTask } = await import(/* @vite-ignore */ url);
    window.taskTest = mountTask();
  });
  const watch = page.getByRole("button", { name: "查看输出" });
  await watch.click();
  const methods = () =>
    page.evaluate(() => window.taskTest.calls.map((c) => c.method));
  await expect.poll(methods).toEqual(["watchOutput"]);
  await page.evaluate(() =>
    window.taskTest.emit(0, "discarded" + "z".repeat(9000), 17),
  );
  await expect(page.getByText("部分输出缺失")).toBeVisible();
  await expect(page.getByText(/退出码 17/)).toBeVisible();
  await expect(page.locator(".task-log pre")).toHaveText("z".repeat(8192));
  await page.evaluate(() => window.taskTest.render(11));
  await expect.poll(methods).toEqual(["watchOutput", "unwatchOutput"]);
  await watch.click();
  await expect
    .poll(methods)
    .toEqual(["watchOutput", "unwatchOutput", "watchOutput"]);
  await page.evaluate(() => {
    window.taskTest.emit(2, "new task");
    window.taskTest.emit(0, "delayed old frame");
  });
  await expect(page.locator(".task-log pre")).toHaveText("new task");
  await page.evaluate(() => window.taskTest.render(11, 2));
  await expect
    .poll(methods)
    .toEqual(["watchOutput", "unwatchOutput", "watchOutput", "unwatchOutput"]);
  await expect(page.locator(".task-log")).toHaveCount(0);
});
