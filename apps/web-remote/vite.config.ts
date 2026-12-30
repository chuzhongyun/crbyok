import { defineConfig } from "vite";
export default defineConfig(({ mode }) => ({
  build: {
    rollupOptions: { input: { web: "index.html", console: "console.html" } },
  },
  resolve: { dedupe: ["react", "react-dom"] },
  server: { host: "127.0.0.1", hmr: mode !== "e2e" },
}));
