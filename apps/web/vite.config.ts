import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";

export default defineConfig({
  plugins: [react(), tailwindcss()],
  server: {
    port: 5173,
    proxy: {
      "/api": {
        target: process.env.PRISM_WORKER_URL ?? "http://127.0.0.1:8420",
        changeOrigin: true,
        ws: true,
      },
    },
  },
});
