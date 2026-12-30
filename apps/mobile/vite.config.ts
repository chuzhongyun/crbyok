import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

export default defineConfig({
  plugins: [react()],
  resolve: { dedupe: ["react", "react-dom"] },
  build: { target: "safari14" },
  // react-markdown calls Object.hasOwn, which is missing in iOS 14 WebKit.
  define: { "Object.hasOwn": "Object.prototype.hasOwnProperty.call" },
  clearScreen: false,
  server: {
    port: 1421,
    strictPort: true,
    host: "0.0.0.0",
  },
});
