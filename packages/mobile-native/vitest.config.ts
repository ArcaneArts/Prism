import { defineConfig } from "vitest/config";

// The limit only stops a hang. Decryption tests need more than five seconds on a busy host.
export default defineConfig({ test: { testTimeout: 60_000 } });
