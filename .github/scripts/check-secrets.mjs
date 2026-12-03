#!/usr/bin/env node
/**
 * Scans git-tracked files for accidentally committed private keys or signing secrets.
 * Fails with a non-zero exit code if any forbidden file or secret marker is detected.
 */
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const FORBIDDEN_PATH_PATTERNS = [
  /(^|\/)\.tauri\/.*\.key$/i,
  /(^|\/)id_(rsa|ed25519|ecdsa)$/i,
  /(^|\/)[^/]+\.(p12|pfx|keystore)$/i,
];

const FORBIDDEN_CONTENT_PATTERNS = [
  {
    name: "PEM private key",
    regex: /-----BEGIN (?:RSA |EC |OPENSSH |ENCRYPTED )?PRIVATE KEY-----\r?\n[A-Za-z0-9+/=\r\n]{32,}-----END /,
  },
  {
    name: "Tauri minisign secret key",
    regex: /untrusted comment: minisign encrypted secret key\r?\n[A-Za-z0-9+/=]{32,}/i,
  },
];

export function scanContent(filePath, content) {
  const findings = [];
  for (const pattern of FORBIDDEN_PATH_PATTERNS) {
    if (pattern.test(filePath)) {
      findings.push({ filePath, reason: `forbidden key path (${pattern})` });
    }
  }
  if (content !== null) {
    for (const { name, regex } of FORBIDDEN_CONTENT_PATTERNS) {
      if (regex.test(content)) {
        findings.push({ filePath, reason: name });
      }
    }
  }
  return findings;
}

export function scanTrackedFiles(repoRoot) {
  const output = execFileSync("git", ["ls-files", "-z"], {
    cwd: repoRoot,
    encoding: "buffer",
  });
  const files = output
    .toString("utf8")
    .split("\0")
    .filter((entry) => entry.length > 0);
  const findings = [];
  for (const relPath of files) {
    const absPath = path.join(repoRoot, relPath);
    let content = null;
    try {
      const buf = readFileSync(absPath);
      // Skip binary blobs (>2 MiB or containing NUL bytes).
      if (buf.byteLength <= 2 * 1024 * 1024 && !buf.includes(0)) {
        content = buf.toString("utf8");
      }
    } catch {
      // Deleted in working tree but still tracked in index.
      continue;
    }
    // Exclude this scanner and its own unit test from matching its literal detection strings.
    if (
      relPath === ".github/scripts/check-secrets.mjs"
      || relPath === ".github/scripts/check-secrets.test.mjs"
    ) {
      continue;
    }
    findings.push(...scanContent(relPath, content));
  }
  return findings;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..", "..");
  const findings = scanTrackedFiles(root);
  if (findings.length > 0) {
    for (const finding of findings) {
      console.error(`SECRET SCAN FAILED: ${finding.filePath}: ${finding.reason}`);
    }
    process.exit(1);
  }
  console.log("Secret scan passed: no private keys or signing secrets found in tracked files.");
}
