import { registerPlugin } from "@capacitor/core";
import type { PrismNativePlugin } from "./definitions";

/**
 * Native-only plugin: there is intentionally no web implementation. On the plain web build the
 * WebCrypto decryptor in `@prism/player` is used instead and this bridge is never installed.
 */
export const PrismNative = registerPlugin<PrismNativePlugin>("PrismNative");

export * from "./definitions";
export {
  createMobilePlatformAdapter,
  dispatchRemoteCommand,
  syncCarSession,
  linkCarAccount,
  carLinkKey,
  type CompanionAuth,
  wireRemoteCommands,
  type RemoteCommandTarget,
} from "./adapter";
