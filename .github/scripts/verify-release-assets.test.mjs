import assert from "node:assert/strict";
import test from "node:test";
import { validateReleaseArtifacts } from "./verify-release-assets.mjs";

const validSig = "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRhdXJpIHNlY3JldCBrZXk=";

test("accepts a complete multi-platform manifest and valid SHA256SUMS", () => {
  const manifest = {
    version: "2.0.0",
    platforms: {
      "linux-x86_64": { url: "https://github.com/o/r/releases/download/v2.0.0/app.AppImage.tar.gz", signature: validSig },
      "windows-x86_64": { url: "https://github.com/o/r/releases/download/v2.0.0/app.nsis.zip", signature: validSig },
      "darwin-aarch64": { url: "https://github.com/o/r/releases/download/v2.0.0/app-arm64.app.tar.gz", signature: validSig },
      "darwin-x86_64": { url: "https://github.com/o/r/releases/download/v2.0.0/app-x64.app.tar.gz", signature: validSig },
    },
  };
  const checksums = `${"a".repeat(64)}  crbyok-2.0.0.dmg\n${"b".repeat(64)}  latest.json\n`;
  assert.deepEqual(validateReleaseArtifacts({ version: "2.0.0", manifest, checksumsText: checksums }), []);
});

test("rejects missing platforms, empty checksums, and bad signatures", () => {
  const errors = validateReleaseArtifacts({
    version: "2.0.0",
    manifest: { version: "1.9.0", platforms: { "linux-x86_64": { url: "http://insecure", signature: "short" } } },
    checksumsText: "",
  });
  assert.ok(errors.length >= 5);
});
