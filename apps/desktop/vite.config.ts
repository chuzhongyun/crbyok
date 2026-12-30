import { codeInspectorPlugin } from "code-inspector-plugin";
import { createHash } from "node:crypto";
import { relative } from "node:path";
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import { compactLocaleKeys, staticI18nPlugin } from "./plugins/static-i18n-plugin.ts";

// Keep scoped selectors compact, extending the digest on a collision.
const names = new Map<string, string>();
function scopedName(name: string, file: string) {
  const key = relative(process.cwd(), file).replaceAll("\\", "/") + ":" + name;
  const digest = createHash("sha256").update(key).digest("base64url");
  let size = 3;
  while (names.has(digest.slice(0, size)) && names.get(digest.slice(0, size)) !== key) size++;
  const id = digest.slice(0, size);
  names.set(id, key);
  return "c" + id;
}

const host = process.env.TAURI_DEV_HOST;

// https://vite.dev/config/
export default defineConfig(async ({ command }) => ({
  // The packaged window loads these assets from the app's own origin, so
  // assets are referenced relatively. The dev server keeps the prefixed base
  // because the backend proxies `/__byok-api__/` to it.
  base: command === "serve" ? "/__byok-api__/" : "./",
  css: {
    modules: command === "build" ? { generateScopedName: scopedName } : {},
  },
  plugins: [
    staticI18nPlugin(),
    compactLocaleKeys(),
    // Monaco's JSON worker imports the full workbench registration list.
    // Drop unused IDE contributions while keeping JSON, folding, search and formatting.
    {
      name: "crbyok-json-editor",
      apply: "build",
      transform(code: string, id: string) {
        if (
          /\/monaco-editor\/esm\/vs\/editor\/contrib\/(inlineCompletions|inlayHints|codelens|parameterHints|gpu|diffEditorBreadcrumbs|rename|semanticTokens|colorPicker)\//.test(
            id,
          )
        )
          return { code, moduleSideEffects: false };
        return null;
      },
    },
    ...(command === "serve"
      ? [
          codeInspectorPlugin({
            bundler: "vite",
            editor: "cursor",
            hotKeys: ["ctrlKey"],
            pathType: "absolute",
            ...(process.platform === "darwin" ? { launchType: "open" as const } : {}),
          }),
        ]
      : []),
    react(),
  ],

  // Vite options tailored for Tauri development and only applied in `tauri dev` or `tauri build`
  //
  // 1. prevent Vite from obscuring rust errors
  clearScreen: false,
  build: {
    manifest: true,
  },
  // 2. tauri expects a fixed port, fail if that port is not available
  server: {
    fs: { allow: [".", "../../LICENSE", "../../LICENSE?raw", "../../NOTICE", "../../NOTICE?raw"] },
    port: 1420,
    strictPort: true,
    host: host || "127.0.0.1",
    hmr: host
      ? {
          protocol: "ws",
          host,
          port: 1421,
        }
      : undefined,
    watch: {
      // 3. tell Vite to ignore watching `src-tauri`
      ignored: ["**/src-tauri/**"],
    },
  },
}));
