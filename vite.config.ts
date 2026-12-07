import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import { resolve } from "node:path";

// Tauri expects a fixed dev port and no screen clearing.
export default defineConfig({
  root: resolve(__dirname, "ui"),
  plugins: [react()],
  clearScreen: false,
  server: { port: 1420, strictPort: true },
  build: {
    outDir: "dist",
    emptyOutDir: true,
    target: "es2022",
    rollupOptions: {
      input: {
        main: resolve(__dirname, "ui/index.html"),
        overlay: resolve(__dirname, "ui/overlay.html"),
      },
    },
  },
  test: { root: resolve(__dirname, "ui"), environment: "node" },
});
