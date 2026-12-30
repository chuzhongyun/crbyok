import { expect, test, type Page } from "@playwright/test";
import { startDesktop } from "./desktop";
import { shot } from "./shots";
test.use({ ignoreHTTPSErrors: true });

async function observe(page: Page, blocked = false) {
  await page.addInitScript((blocked) => {
    const w = window as Window & {
      peers?: RTCPeerConnection[];
      channels?: RTCDataChannel[];
    };
    const peers: RTCPeerConnection[] = [],
      channels: RTCDataChannel[] = [];
    w.peers = peers;
    w.channels = channels;
    window.RTCPeerConnection = class extends RTCPeerConnection {
      constructor(config?: RTCConfiguration) {
        super(config);
        peers.push(this);
      }
      override createDataChannel(label: string, options?: RTCDataChannelInit) {
        const c = super.createDataChannel(label, options);
        channels.push(c);
        return c;
      }
      override async setRemoteDescription(answer: RTCSessionDescriptionInit) {
        if (blocked) throw new DOMException("UDP blocked", "NetworkError");
        await super.setRemoteDescription(answer);
      }
    };
  }, blocked);
}
async function start(page: Page, blocked = false) {
  const d = await startDesktop();
  try {
    await observe(page, blocked);
    await d.command("write");
    await d.login(page);
    await d.register(page);
    await page.getByLabel("优先直连，失败时中继").check();
    await shot(page, "direct-grant");
    await page.getByRole("button", { name: "连接", exact: true }).click();
    await expect(
      page.getByRole("status").filter({ hasText: "可操作" }),
    ).toBeVisible({ timeout: 14000 });
    return d;
  } catch (e) {
    await d.close();
    throw e;
  }
}

test("no direct consent never constructs a peer", async ({ page }) => {
  const d = await startDesktop();
  try {
    await observe(page);
    await d.connect(page, true);
    await expect(page.getByText("加密中继", { exact: true })).toBeVisible();
    expect(await page.evaluate(() => (window as any).peers.length)).toBe(0);
  } finally {
    await d.close();
  }
});

test("unavailable ICE selects relay before granting RPC", async ({ page }) => {
  const d = await start(page, true);
  try {
    await page.getByText("加密中继", { exact: true }).click();
    await expect(page.getByText(/直连不可用/)).toBeVisible();
    expect(
      await page.evaluate(() =>
        (window as any).peers.map((p: RTCPeerConnection) => p.connectionState),
      ),
    ).toEqual(["closed"]);
  } finally {
    await d.close();
  }
});

test("real data channel carries an operation and control loss reauthenticates without replay", async ({
  page,
}) => {
  let relayBytes = 0;
  page.on("websocket", (s) => {
    if (s.url().includes("/v1/browser")) {
      s.on("framesent", ({ payload }) => (relayBytes += payload.length));
      s.on("framereceived", ({ payload }) => (relayBytes += payload.length));
    }
  });
  const d = await start(page);
  try {
    await expect(page.getByText("WebRTC 直连", { exact: true })).toBeVisible();
    await shot(page, "direct");
    const bytes = relayBytes;
    await page.getByLabel("消息", { exact: true }).fill("x".repeat(12000));
    await page.getByRole("button", { name: "发送", exact: true }).click();
    await expect(page.getByText("已送达电脑")).toBeVisible();
    expect(relayBytes - bytes).toBeLessThan(2000);
    const stats = await page.evaluate(async () => {
      const peer: RTCPeerConnection = (window as any).peers[0];
      return Array.from((await peer.getStats()).values() as Iterable<any>)
        .filter(
          (s) =>
            s.type === "candidate-pair" &&
            s.state === "succeeded" &&
            s.nominated,
        )
        .map((s) => [s.bytesSent, s.bytesReceived]);
    });
    expect(stats.length).toBeGreaterThan(0);
    expect(stats[0][0]).toBeGreaterThan(12000);
    expect(stats[0][1]).toBeGreaterThan(0);
    await page.getByLabel("消息", { exact: true }).fill("do not replay");
    await d.command("gateway");
    await expect(page.getByText("加密中继", { exact: true })).toBeVisible({
      timeout: 22000,
    });
    await expect(page.getByLabel("消息", { exact: true })).toHaveValue(
      "do not replay",
    );
    expect(JSON.parse(await d.command("actions"))).toHaveLength(1);
    expect(await page.evaluate(() => (window as any).peers.length)).toBe(1);
  } finally {
    await d.close();
  }
});

test("direct session loses access on revocation", async ({ page }) => {
  const d = await start(page);
  try {
    await expect(page.getByText("WebRTC 直连", { exact: true })).toBeVisible();
    await d.command("revoke");
    await expect(page.getByRole("heading", { name: "我的电脑" })).toBeVisible({
      timeout: 15000,
    });
    expect(
      await page.evaluate(() => (window as any).channels[0].readyState),
    ).toBe("closed");
    await expect(page.getByText(/synthetic/)).toHaveCount(0);
  } finally {
    await d.close();
  }
});

test("direct survives two encrypted heartbeat cycles and drops on data loss", async ({
  page,
}) => {
  const d = await start(page);
  try {
    const direct = page.getByText("WebRTC 直连", { exact: true });
    await expect(direct).toBeVisible();
    await page.waitForTimeout(10400);
    await expect(direct).toBeVisible();
    await page.evaluate(() => (window as any).channels[0].close());
    await expect(page.getByText("加密中继", { exact: true })).toBeVisible({
      timeout: 14000,
    });
    expect(await page.evaluate(() => (window as any).peers.length)).toBe(1);
    expect(await d.command("actions")).toBe("[]");
  } finally {
    await d.close();
  }
});

test("direct upload delivers 10 MiB of images once without relaying file content", async ({
  page,
}) => {
  test.setTimeout(90000);
  let bytes = 0;
  page.on("websocket", (ws) => {
    if (ws.url().includes("/v1/browser")) {
      ws.on("framesent", ({ payload }) => (bytes += payload.length));
      ws.on("framereceived", ({ payload }) => (bytes += payload.length));
    }
  });
  const d = await start(page);
  try {
    await expect(page.getByText("WebRTC 直连", { exact: true })).toBeVisible();
    await page.getByRole("button", { name: /新会话/ }).click();
    await expect(page.getByLabel("添加图片")).toBeEnabled();
    const total = await page.getByLabel("添加图片").evaluate(async (el) => {
      const input = el as HTMLInputElement;
      const canvas = document.createElement("canvas");
      canvas.width = 1200;
      canvas.height = 1150;
      const ctx = canvas.getContext("2d")!;
      const pixels = ctx.createImageData(canvas.width, canvas.height);
      const files = new DataTransfer();
      for (let n = 0; n < 2; n++) {
        for (let off = 0; off < pixels.data.length; off += 65536)
          crypto.getRandomValues(pixels.data.subarray(off, off + 65536));
        ctx.putImageData(pixels, 0, 0);
        const png = await new Promise<Blob>((resolve) =>
          canvas.toBlob((blob) => resolve(blob!), "image/png"),
        );
        files.items.add(new File([png], n + ".png", { type: "image/png" }));
      }
      const size = Array.from(files.files).reduce(
        (v, file) => v + file.size,
        0,
      );
      // Hold the exact same PNG pair in the test page for the relay comparison.
      (window as any).testFiles = Array.from(files.files);
      input.files = files.files;
      input.dispatchEvent(new Event("change", { bubbles: true }));
      return size;
    });
    expect(total).toBeGreaterThanOrEqual(10 * 1024 * 1024);
    await expect(page.getByAltText("预览 2")).toBeVisible();
    const before = bytes;
    await page.getByRole("button", { name: "发送", exact: true }).click();
    await expect(page.getByText("已送达电脑")).toBeVisible({ timeout: 45000 });
    await expect(page.getByText("WebRTC 直连", { exact: true })).toBeVisible();
    const directBytes = await page.evaluate(async () => {
      const pc: RTCPeerConnection = (window as any).peers[0];
      const reports = Array.from(
        (await pc.getStats()).values() as Iterable<any>,
      );
      return reports.find(
        (s) => s.type === "data-channel" && s.label === "crbyok",
      )?.bytesSent;
    });
    expect(directBytes).toBeGreaterThan(total);
    const controlBytes = bytes - before;
    expect(controlBytes).toBeLessThan(64 * 1024);
    const actions = JSON.parse(await d.command("actions"));
    expect(actions).toHaveLength(2);
    expect(actions[0].created).toBeTruthy();
    expect(actions[1]).toMatchObject({
      session: actions[0].created,
      images: 2,
    });

    await page.getByRole("button", { name: "断开", exact: true }).click();
    await expect(page.getByLabel("优先直连，失败时中继")).not.toBeChecked();
    await page.getByRole("button", { name: "连接", exact: true }).click();
    await expect(page.getByText("加密中继", { exact: true })).toBeVisible();
    // Use a fresh chat so the relay baseline does not include the first
    // upload being mirrored into the existing conversation.
    await page.getByRole("button", { name: /新会话/ }).click();
    await expect(page.getByLabel("添加图片")).toBeEnabled();
    await page.getByLabel("添加图片").evaluate((el) => {
      const pair = new DataTransfer();
      for (const f of (window as any).testFiles) pair.items.add(f);
      delete (window as any).testFiles;
      (el as HTMLInputElement).files = pair.files;
      el.dispatchEvent(new Event("change", { bubbles: true }));
    });
    await expect(page.getByAltText("预览 2")).toBeVisible();
    const relayStart = bytes;
    await page.getByRole("button", { name: "发送", exact: true }).click();
    await expect(page.getByText("已送达电脑").last()).toBeVisible({
      timeout: 45000,
    });
    const relayBytes = bytes - relayStart;
    expect(relayBytes).toBeGreaterThan(total);
    expect(controlBytes / relayBytes).toBeLessThan(0.05);
    const all = JSON.parse(await d.command("actions"));
    expect(all).toHaveLength(4);
    expect(all[2].created).toBeTruthy();
    expect(all[2].created).not.toBe(actions[0].created);
    expect(all[3]).toMatchObject({ session: all[2].created, images: 2 });
    console.log("Upload comparison", {
      total,
      directBytes,
      controlBytes,
      relayBytes,
    });
  } finally {
    await d.close();
  }
});
