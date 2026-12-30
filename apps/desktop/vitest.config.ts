import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";
import { staticI18nPlugin } from "./plugins/static-i18n-plugin.ts";

// Component and unit tests run through the same Vite pipeline as the app so
// `t()` is rewritten exactly as it is in a production build.
export default defineConfig({
  plugins: [staticI18nPlugin(), react()],
  server: { fs: { allow: [".", "../../LICENSE", "../../LICENSE?raw", "../../NOTICE", "../../NOTICE?raw"] } },
  test: {
    environment: "jsdom",
    include: ["tests/**/*.test.{ts,tsx}"],
    setupFiles: ["tests/setup.ts"],
    restoreMocks: true,
    clearMocks: true,
  },
});
