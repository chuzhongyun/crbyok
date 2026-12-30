import { defineConfig } from "@playwright/test";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
export default defineConfig({
  workers: 1,
  testDir: "tests/e2e",
  outputDir: mkdtempSync(join(tmpdir(), "crbyok-playwright-")),
  use: { locale: "zh-CN", baseURL: "http://127.0.0.1:4173" },
  webServer: {
    command:
      "npm exec vite -- --host 127.0.0.1 --mode e2e --port 4173 --strictPort",
    url: "http://127.0.0.1:4173",
    reuseExistingServer: false,
  },
});
