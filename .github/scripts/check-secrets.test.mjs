import assert from "node:assert/strict";
import test from "node:test";
import { scanContent } from "./check-secrets.mjs";

test("detects PEM private keys and forbidden key file paths", () => {
  const pem = "-----BEGIN PRIVATE KEY-----\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIB\n-----END PRIVATE KEY-----";
  assert.equal(scanContent("config/secret.txt", pem).length, 1);
  assert.equal(scanContent(".tauri/signing.key", "anything").length, 1);
  assert.equal(scanContent("certs/release.p12", null).length, 1);
});

test("allows normal source files and documentation", () => {
  assert.deepEqual(scanContent("server/src/main.rs", "fn main() {}\n"), []);
  assert.deepEqual(scanContent("docs/2.0-plan.md", "Use OS credential vault.\n"), []);
});
