import { defineConfig } from "vite";
import { svelte } from "@sveltejs/vite-plugin-svelte";

// In a browser the UI talks to axon-devserver; on a device, to the host over Tauri IPC.
const api = process.env.AXON_API ?? "http://127.0.0.1:8130";

export default defineConfig({
  root: "ui",
  base: "./",
  plugins: [svelte()],
  build: { outDir: "../dist", emptyOutDir: true, target: "es2022" },
  server: {
    port: 5183,
    strictPort: true,
    host: "127.0.0.1",
    proxy: { "/rpc": api, "/events": api },
    // The message files are shared with the kernel and live outside ui/.
    fs: { allow: [".."] },
  },
  clearScreen: false,
});
