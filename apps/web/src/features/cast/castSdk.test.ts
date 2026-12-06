import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ensureCastFramework, resetCastConfigurationForTests } from "./castSdk";

/** Installs a stubbed sender SDK on a fake `window`, so the real Google SDK never loads. */
function installStub() {
  const setOptions = vi.fn();
  const win = {
    cast: { framework: { CastContext: { getInstance: () => ({ setOptions }) } } },
    chrome: { cast: { AutoJoinPolicy: { ORIGIN_SCOPED: "origin_scoped" }, media: { DEFAULT_MEDIA_RECEIVER_APP_ID: "CC1AD845" } } },
  };
  vi.stubGlobal("window", win);
  return setOptions;
}

describe("ensureCastFramework", () => {
  beforeEach(() => resetCastConfigurationForTests());
  afterEach(() => vi.unstubAllGlobals());

  it("uses the Default Media Receiver when no app ID is configured", async () => {
    const setOptions = installStub();
    await ensureCastFramework(null);
    expect(setOptions).toHaveBeenCalledWith({ receiverApplicationId: "CC1AD845", autoJoinPolicy: "origin_scoped" });
  });

  it("launches Prism's receiver when an app ID is configured, and re-points when it changes", async () => {
    const setOptions = installStub();
    await ensureCastFramework("1A2B3C4D");
    await ensureCastFramework("1A2B3C4D");
    expect(setOptions).toHaveBeenCalledTimes(1);
    expect(setOptions).toHaveBeenLastCalledWith({ receiverApplicationId: "1A2B3C4D", autoJoinPolicy: "origin_scoped" });
    await ensureCastFramework(null);
    expect(setOptions).toHaveBeenCalledTimes(2);
    expect(setOptions).toHaveBeenLastCalledWith({ receiverApplicationId: "CC1AD845", autoJoinPolicy: "origin_scoped" });
  });
});
