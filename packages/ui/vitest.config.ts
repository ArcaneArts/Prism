import { defineConfig } from "vitest/config";

export default defineConfig({
  esbuild: { jsx: "automatic" },
  test: {
    testTimeout: 60_000,
    environment: "jsdom",
    include: ["src/**/*.test.tsx"],
  },
});
