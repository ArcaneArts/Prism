import type { CapacitorConfig } from "@capacitor/cli";

/**
 * Prism Mobile wraps the shared `@prism/web` UI. Encrypted S3 media is decrypted by the
 * first-party `@prism/mobile-native` plugin on a `127.0.0.1` loopback server, so the WebView
 * must be allowed to load plain-HTTP loopback media from its secure origin.
 */
const config: CapacitorConfig = {
  appId: "art.arcane.prism",
  appName: "Prism",
  webDir: "../web/dist",
  server: {
    androidScheme: "https",
  },
  ios: {
    contentInset: "automatic",
    backgroundColor: "#09090b",
  },
  android: {
    // Loopback decryptor (http://127.0.0.1:<port>) media inside the https://localhost WebView.
    allowMixedContent: true,
    backgroundColor: "#09090b",
  },
};

export default config;
