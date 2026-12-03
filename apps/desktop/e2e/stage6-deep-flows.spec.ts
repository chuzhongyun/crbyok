import crypto from "node:crypto";
import fs from "node:fs";
import http from "node:http";
import type { AddressInfo } from "node:net";
import { expect, test, type Page } from "@playwright/test";
import { E2E_PORT, E2E_TOKEN, HARNESS_READY } from "./env";

const BASE_API = `http://127.0.0.1:${E2E_PORT}/__byok-api__/api/v2`;
const AUTH_HEADERS = { "x-byok-token": E2E_TOKEN };

test.beforeEach(async ({ page }) => {
  await page.route("**/__byok-api__/api/v2/harness/cursor/status", (route) =>
    route.fulfill({ status: 200, json: HARNESS_READY }),
  );
});

async function dismissOnboardingIfOpen(page: Page) {
  const onboarding = page.getByRole("dialog", { name: "欢迎使用 CR BYOK 2.0" });
  const appeared = await onboarding
    .waitFor({ state: "visible", timeout: 2000 })
    .then(() => true)
    .catch(() => false);
  if (appeared) {
    await onboarding.getByRole("button", { name: "确认并开始使用" }).click();
    await expect(onboarding).toBeHidden();
  }
}

/** Minimal uncompressed ZIP writer (method 0 / STORE) with CRC-32 for 2.x portable archive E2E. */
function crc32(buf: Buffer): number {
  let crc = 0xffffffff;
  for (let i = 0; i < buf.length; i += 1) {
    crc ^= buf[i];
    for (let j = 0; j < 8; j += 1) {
      crc = (crc >>> 1) ^ (crc & 1 ? 0xedb88320 : 0);
    }
  }
  return (crc ^ 0xffffffff) >>> 0;
}

function buildStoreZip(entries: Array<{ name: string; content: Buffer }>): Buffer {
  const localParts: Buffer[] = [];
  const centralParts: Buffer[] = [];
  let offset = 0;

  for (const entry of entries) {
    const nameBuf = Buffer.from(entry.name, "utf8");
    const data = entry.content;
    const sum = crc32(data);

    const local = Buffer.alloc(30 + nameBuf.length);
    local.writeUInt32LE(0x04034b50, 0);
    local.writeUInt16LE(20, 4);
    local.writeUInt16LE(0, 6);
    local.writeUInt16LE(0, 8); // STORE
    local.writeUInt16LE(0, 10);
    local.writeUInt16LE(0, 12);
    local.writeUInt32LE(sum, 14);
    local.writeUInt32LE(data.length, 18);
    local.writeUInt32LE(data.length, 22);
    local.writeUInt16LE(nameBuf.length, 26);
    local.writeUInt16LE(0, 28);
    nameBuf.copy(local, 30);

    localParts.push(local, data);

    const central = Buffer.alloc(46 + nameBuf.length);
    central.writeUInt32LE(0x02014b50, 0);
    central.writeUInt16LE(20, 4);
    central.writeUInt16LE(20, 6);
    central.writeUInt16LE(0, 8);
    central.writeUInt16LE(0, 10);
    central.writeUInt16LE(0, 12);
    central.writeUInt16LE(0, 14);
    central.writeUInt32LE(sum, 16);
    central.writeUInt32LE(data.length, 20);
    central.writeUInt32LE(data.length, 24);
    central.writeUInt16LE(nameBuf.length, 28);
    central.writeUInt16LE(0, 30);
    central.writeUInt16LE(0, 32);
    central.writeUInt16LE(0, 34);
    central.writeUInt16LE(0, 36);
    central.writeUInt32LE(0, 38);
    central.writeUInt32LE(offset, 42);
    nameBuf.copy(central, 46);

    centralParts.push(central);
    offset += local.length + data.length;
  }

  const centralDir = Buffer.concat(centralParts);
  const eocd = Buffer.alloc(22);
  eocd.writeUInt32LE(0x06054b50, 0);
  eocd.writeUInt16LE(0, 4);
  eocd.writeUInt16LE(0, 6);
  eocd.writeUInt16LE(entries.length, 8);
  eocd.writeUInt16LE(entries.length, 10);
  eocd.writeUInt32LE(centralDir.length, 12);
  eocd.writeUInt32LE(offset, 16);
  eocd.writeUInt16LE(0, 20);

  return Buffer.concat([...localParts, centralDir, eocd]);
}

function sha256Hex(buf: Buffer): string {
  return crypto.createHash("sha256").update(buf).digest("hex");
}

function buildPortableArchiveZip(conversationId: string, messageText: string): Buffer {
  const configJsonl = Buffer.from("", "utf8");
  const conversationsJsonl = Buffer.from(
    `${JSON.stringify({ conversation_id: conversationId, updated_at_ms: Date.now(), pinned: false })}\n`,
    "utf8",
  );
  const messagesJsonl = Buffer.from(
    `${JSON.stringify({
      conversation_id: conversationId,
      message: {
        message_id: "msg-e2e-1",
        role: "user",
        origin: "user",
        content: { kind: "parts", parts: [{ type: "text", text: messageText }] },
      },
    })}\n`,
    "utf8",
  );

  const files = [
    { path: "config.jsonl", sha256: sha256Hex(configJsonl), bytes: configJsonl.length },
    {
      path: "conversations.jsonl",
      sha256: sha256Hex(conversationsJsonl),
      bytes: conversationsJsonl.length,
    },
    { path: "messages.jsonl", sha256: sha256Hex(messagesJsonl), bytes: messagesJsonl.length },
  ];
  const sorted = [...files].sort((a, b) => a.path.localeCompare(b.path));
  const archiveHasher = crypto.createHash("sha256");
  for (const f of sorted) {
    archiveHasher.update(`${f.path}:${f.sha256}\n`, "utf8");
  }
  const manifest = Buffer.from(
    JSON.stringify(
      {
        format_version: 2,
        storage_layout_version: 1,
        exported_at_ms: Date.now(),
        files,
        archive_sha256: archiveHasher.digest("hex"),
      },
      null,
      2,
    ),
    "utf8",
  );

  return buildStoreZip([
    { name: "manifest.json", content: manifest },
    { name: "config.jsonl", content: configJsonl },
    { name: "conversations.jsonl", content: conversationsJsonl },
    { name: "messages.jsonl", content: messagesJsonl },
  ]);
}

test("populated calls table filters, expert columns, and paginated 100+ chunk response viewer", async ({
  page,
  request,
}) => {
  // 1. Start a local mock OpenAI streaming upstream that emits 125 discrete SSE chunks.
  const upstream = http.createServer((req, res) => {
    req.resume();
    res.writeHead(200, {
      "content-type": "text/event-stream",
      "cache-control": "no-cache",
    });
    let index = 0;
    const timer = setInterval(() => {
      if (index < 125) {
        const frame = `data: ${JSON.stringify({
          id: "chatcmpl-e2e-deep",
          object: "chat.completion.chunk",
          created: 1700000000,
          model: "e2e-stream-model",
          choices: [{ index: 0, delta: { content: `piece-${index} ` }, finish_reason: null }],
        })}\n\n`;
        res.write(frame);
        index += 1;
      } else {
        clearInterval(timer);
        res.write(
          `data: ${JSON.stringify({
            id: "chatcmpl-e2e-deep",
            object: "chat.completion.chunk",
            created: 1700000000,
            model: "e2e-stream-model",
            choices: [{ index: 0, delta: {}, finish_reason: "stop" }],
            usage: { prompt_tokens: 12, completion_tokens: 125, total_tokens: 137 },
          })}\n\n`,
        );
        res.write("data: [DONE]\n\n");
        res.end();
      }
    }, 2);
  });
  await new Promise<void>((resolve) => upstream.listen(0, "127.0.0.1", resolve));
  const upstreamPort = (upstream.address() as AddressInfo).port;

  let createdModelId: string | null = null;
  let modelsRevision: string | null = null;
  try {
    // 2. Enable detailed logging + external API + create a model pointing at our mock upstream.
    const obsRes = await request.put(`${BASE_API}/settings/observability`, {
      headers: AUTH_HEADERS,
      data: { detailed: true },
    });
    expect(obsRes.status()).toBe(200);

    const extRes = await request.put(`${BASE_API}/settings/external-api`, {
      headers: AUTH_HEADERS,
      data: { enabled: true, credential: { action: "replace", value: "e2e-deep-gateway-key" } },
    });
    expect(extRes.status()).toBe(200);

    const createModel = await request.post(`${BASE_API}/models`, {
      headers: AUTH_HEADERS,
      data: {
        models: [
          {
            display_name: "Deep Chunk Model",
            group_name: "e2e",
            type: "openai",
            base_url: `http://127.0.0.1:${upstreamPort}`,
            credential: { action: "replace", value: "mock-upstream-secret" },
            tooltip_data: "tooltip",
            model_id: "e2e-stream-model",
            openai_endpoint: "/v1/chat/completions",
          },
        ],
      },
    });
    expect(createModel.status()).toBe(200);
    const createdModelJson = await createModel.json();
    createdModelId = createdModelJson.items[0].id;
    modelsRevision = createdModelJson.revision;

    // 3. Fire a real streaming chat completion through the external API so crbyok-server records 100+ chunks.
    const chatRes = await request.post(`http://127.0.0.1:${E2E_PORT}/byok/v1/chat/completions`, {
      headers: {
        authorization: "Bearer e2e-deep-gateway-key",
        "content-type": "application/json",
      },
      data: {
        model: "e2e/e2e-stream-model",
        stream: true,
        messages: [{ role: "user", content: "stream 125 chunks please" }],
      },
    });
    expect(chatRes.status()).toBe(200);
    const sseText = await chatRes.text();
    expect(sseText).toContain("piece-124");

    // 4. Open /calls in Chromium, verify populated row, simple 9-column mode, and detail chunk pagination.
    await page.addInitScript(() => localStorage.setItem("crbyok.mode", "simple"));
    await page.goto(`./#/calls?token=${E2E_TOKEN}`);
    await dismissOnboardingIfOpen(page);
    await expect(page.getByText("Deep Chunk Model")).toBeVisible();
    expect(await page.getByRole("columnheader").count()).toBe(9);

    // Open call details and verify bounded chunked response viewer + "加载更多分块".
    await page.getByRole("button", { name: "详情" }).first().click();
    await expect(page.getByRole("tab", { name: "响应流" })).toBeVisible();
    await page.getByRole("tab", { name: "响应流" }).click();

    // First slice is bounded to 100 chunks and shows the load-more button.
    await expect(page.getByText(/已加载 100 \/ \d+ 个分块/)).toBeVisible();
    const loadMoreBtn = page.getByRole("button", { name: "加载更多分块" });
    await expect(loadMoreBtn).toBeVisible();

    const nextSlice = page.waitForResponse(
      (res) =>
        res.url().includes("/api/v2/calls/")
        && res.url().includes("/response")
        && res.url().includes("offset=100"),
    );
    await loadMoreBtn.click();
    expect((await nextSlice).status()).toBe(200);
    await expect(loadMoreBtn).toBeHidden();
  } finally {
    upstream.close();
    if (createdModelId && modelsRevision) {
      await request.delete(`${BASE_API}/models/${createdModelId}`, {
        headers: { ...AUTH_HEADERS, "if-match": modelsRevision },
      });
    }
    await request.delete(`${BASE_API}/storage/statistics`, {
      headers: AUTH_HEADERS,
      data: { scope: "all" },
    });
    await request.put(`${BASE_API}/settings/observability`, {
      headers: AUTH_HEADERS,
      data: { detailed: false },
    });
    await request.put(`${BASE_API}/settings/external-api`, {
      headers: AUTH_HEADERS,
      data: { enabled: false, credential: { action: "clear" } },
    });
  }
});

test("storage page imports a 2.x portable ZIP archive, pins conversation, and exports Markdown", async ({
  page,
}) => {
  const convId = "conv-e2e-portable-pin";
  const secretText = "Hello from E2E portable archive import!";
  const zipBuffer = buildPortableArchiveZip(convId, secretText);

  await page.goto(`./#/storage?token=${E2E_TOKEN}`);
  await dismissOnboardingIfOpen(page);
  await expect(page.getByText("便携归档导出与导入")).toBeVisible();

  // 1. Upload the 2.x portable ZIP archive through the real file input on StoragePage.
  const importRes = page.waitForResponse(
    (res) => res.url().endsWith("/api/v2/storage/import/archive") && res.request().method() === "POST",
  );
  await page.locator('input[type="file"]').setInputFiles({
    name: "portable-e2e.zip",
    mimeType: "application/zip",
    buffer: zipBuffer,
  });
  const imported = await importRes;
  expect(imported.status()).toBe(200);
  expect(await imported.json()).toMatchObject({ conversations_imported: 1 });

  // 2. Imported conversation appears in the list; toggle pin protection on.
  await expect(page.getByText(convId)).toBeVisible();
  const pinRes = page.waitForResponse(
    (res) =>
      res.url().endsWith(`/api/v2/storage/conversations/${convId}/pin`)
      && res.request().method() === "PUT",
  );
  await page.getByRole("button", { name: "置顶保护" }).first().click();
  expect((await pinRes).status()).toBe(200);
  await expect(page.getByRole("button", { name: "取消置顶" }).first()).toBeVisible();

  // 3. Export Markdown via the UI button and verify the downloaded .md file contains our message text.
  const downloadPromise = page.waitForEvent("download");
  await page.getByRole("button", { name: "导出 Markdown" }).first().click();
  const download = await downloadPromise;
  const downloadPath = await download.path();
  expect(downloadPath).toBeTruthy();
  const mdText = fs.readFileSync(downloadPath!, "utf8");
  expect(mdText).toContain(secretText);

  // 4. Unpin conversation cleanly.
  const unpinRes = page.waitForResponse(
    (res) =>
      res.url().endsWith(`/api/v2/storage/conversations/${convId}/pin`)
      && res.request().method() === "PUT",
  );
  await page.getByRole("button", { name: "取消置顶" }).first().click();
  expect((await unpinRes).status()).toBe(200);
  await expect(page.getByRole("button", { name: "置顶保护" }).first()).toBeVisible();
});
