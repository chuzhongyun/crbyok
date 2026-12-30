import path from "node:path";
import { fileURLToPath } from "node:url";
import { defineConfig, devices } from "@playwright/test";
import { E2E_PORT, E2E_TOKEN } from "./e2e/env";

const root = path.dirname(fileURLToPath(import.meta.url));
const testRoot = process.env.CRBYOK_E2E_ROOT || root;
const server = path.join(
  root,
  "..",
  "..",
  "target",
  "debug",
  process.platform === "win32" ? "crbyok-server.exe" : "crbyok-server",
);

export default defineConfig({
  testDir: "./e2e",
  outputDir: path.join(testRoot, "test-results"),
  timeout: 60_000,
  expect: { timeout: 10_000 },
  fullyParallel: false,
  workers: 1,
  reporter: [["list"]],
  use: {
    baseURL: `http://127.0.0.1:${E2E_PORT}/__byok-api__/`,
    locale: "zh-CN",
    trace: "retain-on-failure",
  },
  projects: [{ name: "chromium", use: { ...devices["Desktop Chrome"] } }],
  webServer: {
    command: server,
    url: `http://127.0.0.1:${E2E_PORT}/__byok-api__/`,
    reuseExistingServer: false,
    timeout: 120_000,
    stdout: "pipe",
    stderr: "pipe",
    env: {
      ...(process.env as Record<string, string>),
      CRBYOK_LISTEN_ADDR: `127.0.0.1:${E2E_PORT}`,
      CRBYOK_CONSOLE_DIR: path.join(root, "dist"),
      CRBYOK_DATA_DIR: path.join(testRoot, ".e2e-data"),
      CRBYOK_CONTROL_TOKEN: E2E_TOKEN,
      // Secrets stay in this process: the suite never touches the developer's
      // real OS credential store.
      CRBYOK_SECRET_VAULT: "memory",
      RUST_LOG: "warn",
    },
  },
});
