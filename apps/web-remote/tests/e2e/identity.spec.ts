import { expect, test } from "@playwright/test";

test("trusted identity survives closing a page without persisting plaintext private key", async ({ context }) => {
  const page = await context.newPage();
  await page.goto("/");
  const before = await page.evaluate(async () => {
    const path = "/src/connection/identity.ts";
    const identity = await import(/* @vite-ignore */ path);
    const secret = Uint8Array.from({ length: 160 }, (_, i) => i + 1);
    const publicKey = Uint8Array.from({ length: 32 }, (_, i) => 255 - i);
    await identity.saveIdentity("test-identity", secret, publicKey);
    return Array.from(secret);
  });
  await page.close();
  const reopened = await context.newPage();
  await reopened.goto("/");
  const stored = await reopened.evaluate(async () => {
    const path = "/src/connection/identity.ts";
    const identity = await import(/* @vite-ignore */ path);
    const value = await identity.loadIdentity("test-identity");
    const db = await new Promise<IDBDatabase>((resolve, reject) => {
      const request = indexedDB.open("crbyok-account-v1");
      request.onsuccess = () => resolve(request.result);
      request.onerror = () => reject(request.error);
    });
    const record = await new Promise<any>((resolve, reject) => {
      const request = db.transaction("identities").objectStore("identities").get("test-identity");
      request.onsuccess = () => resolve(request.result);
      request.onerror = () => reject(request.error);
    });
    db.close();
    await identity.removeIdentity("test-identity");
    return { secret: Array.from(value.privateKey), extractable: record.key.extractable, ciphertext: Array.from(new Uint8Array(record.ciphertext)), after: await identity.loadIdentity("test-identity") };
  });
  expect(stored.secret).toEqual(before);
  expect(stored.extractable).toBe(false);
  expect(stored.ciphertext).not.toEqual(before);
  expect(stored.after).toBeUndefined();
});

test("a stored identity cannot be substituted for a different identity id", async ({ page }) => {
  await page.goto("/");
  const rejected = await page.evaluate(async () => {
    const path = "/src/connection/identity.ts";
    const identity = await import(/* @vite-ignore */ path);
    await identity.saveIdentity("source", new Uint8Array(160).fill(7), new Uint8Array(32).fill(9));
    const db = await new Promise<IDBDatabase>((resolve, reject) => {
      const request = indexedDB.open("crbyok-account-v1");
      request.onsuccess = () => resolve(request.result);
      request.onerror = () => reject(request.error);
    });
    const record = await new Promise<any>((resolve, reject) => {
      const request = db.transaction("identities").objectStore("identities").get("source");
      request.onsuccess = () => resolve(request.result);
      request.onerror = () => reject(request.error);
    });
    await new Promise<void>((resolve, reject) => {
      const tx = db.transaction("identities", "readwrite");
      tx.objectStore("identities").put({ ...record, id: "other" });
      tx.oncomplete = () => resolve(); tx.onerror = () => reject(tx.error);
    });
    db.close();
    try { await identity.loadIdentity("other"); return false; } catch { return true; }
  });
  expect(rejected).toBe(true);
});

test("protected identity can be restored after a browser process restart", async () => {
  const { chromium } = await import("@playwright/test");
  const { mkdtempSync, rmSync } = await import("node:fs");
  const { tmpdir } = await import("node:os");
  const { join } = await import("node:path");
  const profile = mkdtempSync(join(tmpdir(), "crbyok-identity-profile-"));
  try {
    let context = await chromium.launchPersistentContext(profile, { headless: true });
    let page = await context.newPage();
    await page.goto("http://127.0.0.1:4173/");
    await page.evaluate(async () => {
      const path = "/src/connection/identity.ts";
      const identity = await import(/* @vite-ignore */ path);
      await identity.saveIdentity("restart", new Uint8Array(160).fill(17), new Uint8Array(32).fill(21));
    });
    await context.close();
    context = await chromium.launchPersistentContext(profile, { headless: true });
    page = await context.newPage();
    await page.goto("http://127.0.0.1:4173/");
    const result = await page.evaluate(async () => {
      const path = "/src/connection/identity.ts";
      const identity = await import(/* @vite-ignore */ path);
      const value = await identity.loadIdentity("restart");
      return Array.from(value.privateKey);
    });
    expect(result).toEqual(Array(160).fill(17));
    await context.close();
  } finally { rmSync(profile, { recursive: true, force: true }); }
});
