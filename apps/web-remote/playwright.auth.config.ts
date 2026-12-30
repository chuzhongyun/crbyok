import { defineConfig } from "@playwright/test";
import config from "./playwright.config";

// Keep browser-only login tests separate from CDP and native transport fixtures.
const baseURL = "http://127.0.0.1:4176";
export default defineConfig({
  ...config,
  testMatch: /(?:auth-tabs|console)\.spec\.ts$/,
  use: { ...config.use, baseURL },
  webServer: {
    command:
      "npm exec vite -- --host 127.0.0.1 --mode e2e --port 4176 --strictPort",
    url: baseURL,
    reuseExistingServer: false,
  },
  projects: [
    { name: "chromium", use: { browserName: "chromium" } },
    { name: "firefox", use: { browserName: "firefox" } },
    { name: "webkit", use: { browserName: "webkit" } },
  ],
});
