#!/usr/bin/env node
/**
 * Pre-publish release gate for GitHub Release drafts.
 * Validates the normalized Tauri updater manifest (`latest.json`) and SHA256SUMS.txt
 * before flipping a draft release to published/latest.
 */
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

const REQUIRED_PLATFORMS = [
  "linux-x86_64",
  "windows-x86_64",
  "darwin-aarch64",
  "darwin-x86_64",
];

export function validateReleaseArtifacts({ version, manifest, checksumsText }) {
  const errors = [];
  if (!version || typeof version !== "string") {
    errors.push("version must be a non-empty string");
  }
  if (!manifest || typeof manifest !== "object") {
    errors.push("latest.json must be a JSON object");
  } else {
    if (manifest.version !== version) {
      errors.push(`latest.json version mismatch: expected ${version}, got ${manifest.version}`);
    }
    const platforms = manifest.platforms ?? {};
    for (const platform of REQUIRED_PLATFORMS) {
      const entry = platforms[platform];
      if (!entry) {
        errors.push(`latest.json missing required platform: ${platform}`);
        continue;
      }
      if (!entry.url || !entry.url.startsWith("https://")) {
        errors.push(`latest.json platform ${platform} has invalid url: ${entry.url}`);
      }
      if (!entry.signature || typeof entry.signature !== "string" || entry.signature.length < 32) {
        errors.push(`latest.json platform ${platform} is missing a valid updater signature`);
      }
    }
  }
  const lines = String(checksumsText ?? "")
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter(Boolean);
  if (lines.length === 0) {
    errors.push("SHA256SUMS.txt is empty");
  }
  for (const line of lines) {
    if (!/^[a-f0-9]{64}\s{2}\S+$/i.test(line)) {
      errors.push(`malformed SHA256SUMS.txt line: ${line}`);
    }
  }
  return errors;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const args = new Map();
  for (let i = 2; i < process.argv.length; i += 2) {
    args.set(process.argv[i], process.argv[i + 1]);
  }
  const version = args.get("--version");
  const manifestPath = args.get("--manifest");
  const checksumsPath = args.get("--checksums");
  if (!version || !manifestPath || !checksumsPath) {
    console.error("Usage: verify-release-assets.mjs --version <ver> --manifest <latest.json> --checksums <SHA256SUMS.txt>");
    process.exit(2);
  }
  const manifest = JSON.parse(readFileSync(manifestPath, "utf8"));
  const checksumsText = readFileSync(checksumsPath, "utf8");
  const errors = validateReleaseArtifacts({ version, manifest, checksumsText });
  if (errors.length > 0) {
    for (const err of errors) console.error(`RELEASE VERIFICATION FAILED: ${err}`);
    process.exit(1);
  }
  console.log(`Release artifacts verified for v${version} (${REQUIRED_PLATFORMS.length} platforms + SHA256SUMS.txt).`);
}
