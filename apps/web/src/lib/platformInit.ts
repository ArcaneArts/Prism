import { initDesktopBridge } from "./desktopBridge";
import { initMobileBridge } from "./mobileBridge";

// Side-effect module imported first by main.tsx so the native PlatformAdapter (and the mobile
// default server URL) exist before `store.ts` reads them at module evaluation time.
initDesktopBridge();
initMobileBridge();
