import { initDesktopBridge } from "./desktopBridge";
import { installMediaSessionHandlers } from "./mediaSession";
import { audioRemoteCommandTarget, initMobileBridge } from "./mobileBridge";

// Side-effect module imported first by main.tsx so the native PlatformAdapter (and the mobile
// default server URL) exist before `store.ts` reads them at module evaluation time.
initDesktopBridge();
initMobileBridge();
// Browsers (and the desktop app) get Listen's controls on the Media Session; the mobile shells
// already route the same commands natively.
installMediaSessionHandlers(audioRemoteCommandTarget);
