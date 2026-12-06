import path from "node:path";
import { defineConfig } from "vite";

/** Builds the Cast receiver's service worker as one classic script at dist/cast-receiver/sw.js. */
export default defineConfig({
  resolve: { alias: { "@": path.resolve(__dirname, "./src") } },
  build: {
    emptyOutDir: false,
    outDir: "dist/cast-receiver",
    copyPublicDir: false,
    lib: {
      entry: path.resolve(__dirname, "src/castReceiver/sw.ts"),
      formats: ["iife"],
      name: "PrismCastReceiverSw",
      fileName: () => "sw.js",
    },
  },
});
