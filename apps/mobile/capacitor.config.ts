import type { CapacitorConfig } from "@capacitor/cli";

/**
 * Prism Mobile wraps the shared `@prism/web` UI. Encrypted S3 media is decrypted by the
 * first-party `@prism/mobile-native` plugin on a `127.0.0.1` loopback server, so the WebView
 * must be allowed to load plain-HTTP loopback media from its secure origin.
 */
// `pnpm devios` / `pnpm devandroid` set this to the Vite dev server: the app then loads the live
// web UI (hot reload) instead of the bundled copy. Unset for normal builds.
const devServerUrl = process.env.PRISM_CAP_DEV_SERVER_URL;

const config: CapacitorConfig = {
  appId: "art.arcane.prism",
  appName: "Prism",
  webDir: "../web/dist",
  // The bridge carries login secrets and biometric PINs, even on debug builds.
  loggingBehavior: "none",
  server: devServerUrl
    ? { url: devServerUrl, cleartext: true, androidScheme: "https" }
    : { androidScheme: "https" },
  ios: {
    // The web UI pads itself with env(safe-area-inset-*) (viewport-fit=cover).
    contentInset: "never",
    backgroundColor: "#09090b",
  },
  android: {
    // Loopback decryptor (http://127.0.0.1:<port>) media inside the https://localhost WebView.
    allowMixedContent: true,
    backgroundColor: "#09090b",
  },
};

export default config;
