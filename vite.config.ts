import { fileURLToPath, URL } from "node:url";
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";

export default defineConfig({
  plugins: [react(), tailwindcss()],
  resolve: {
    alias: {
      "@": fileURLToPath(new URL("./src", import.meta.url)),
    },
  },
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    watch: {
      ignored: ["**/src-tauri/**"],
    },
  },
  envPrefix: ["VITE_", "TAURI_ENV_*"],
  build: {
    rollupOptions: {
      output: {
        manualChunks(id) {
          const normalized = id.replace(/\\/g, "/");
          if (
            /\/node_modules\/(react|react-dom|scheduler|zustand)\//.test(
              normalized,
            )
          ) {
            return "vendor-react";
          }
          if (normalized.includes("/node_modules/@radix-ui/")) {
            return "vendor-radix";
          }
          if (
            /\/node_modules\/(motion|framer-motion)\//.test(normalized)
          ) {
            return "vendor-motion";
          }
          if (normalized.includes("/node_modules/morphicons/")) {
            return "vendor-icons";
          }
          return undefined;
        },
      },
    },
  },
});
