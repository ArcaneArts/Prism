import path from "node:path";
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";

export default defineConfig({
  plugins: [react(), tailwindcss()],
  build: {
    rollupOptions: {
      // The app, and Prism's Cast receiver page (served at /cast-receiver/).
      input: {
        main: path.resolve(__dirname, "index.html"),
        castReceiver: path.resolve(__dirname, "cast-receiver/index.html"),
      },
    },
  },
  resolve: {
    alias: {
      "@": path.resolve(__dirname, "./src"),
    },
  },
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
