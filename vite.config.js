import { defineConfig } from "vite";
import { svelte } from "@sveltejs/vite-plugin-svelte";
// @ts-expect-error type error without @types/node package
import process from "node:process";
const host = process.env.TAURI_DEV_HOST;

// https://vite.dev/config/
export default defineConfig(() => ({
  // Svelte 5 without SvelteKit: the app has a single screen, no router needed
  // (37 KB less JS to load at startup). Configuration in svelte.config.js.
  plugins: [svelte()],
  publicDir: "static",

  // WebKitGTK 2.4x, WKWebView and WebView2 run ES2022 natively: no transforms
  // for old browsers, a smaller bundle that is faster to parse
  build: {
    target: ["es2022", "safari16", "chrome110"],
    outDir: "build",
    emptyOutDir: true,
  },

  // Vite options tailored for Tauri development and only applied in `tauri dev` or `tauri build`
  //
  // 1. prevent Vite from obscuring rust errors
  clearScreen: false,
  // 2. tauri expects a fixed port, fail if that port is not available
  server: {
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
