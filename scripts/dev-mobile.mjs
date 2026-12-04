// Mobile half of `pnpm devios` / `pnpm devandroid` (driven by scripts/dev.mjs, which already runs
// the worker and the Vite dev server):
//
//   1. points the Capacitor app at the Vite dev server (live reload) with `cap sync`,
//   2. builds it (xcodebuild for the iOS Simulator / Gradle for Android),
//   3. picks a simulator / device (booting an iOS Simulator, or creating and starting an Android
//      emulator when none is connected), installs and launches the app, and streams its console.
//
// Everything it starts or changes is undone on Ctrl+C: the app is stopped, a simulator / emulator
// it booted is shut down, `adb reverse` ports are removed and the native projects get the bundled
// (non-live-reload) config back.
//
// Environment: PRISM_IOS_SIMULATOR (UDID or name), PRISM_ANDROID_SERIAL, PRISM_ANDROID_AVD,
// ANDROID_HOME / ANDROID_SDK_ROOT.

import { spawn } from "node:child_process";
import { existsSync, readdirSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";

const APP_ID = "art.arcane.prism";
const AVD_NAME = "Prism_Dev";

/** Runs a short command to completion (Ctrl+C reaches it directly), collecting its output. */
export function exec(cmd, args, { cwd, env, input, allowFail = false } = {}) {
  return new Promise((resolve, reject) => {
    const child = spawn(cmd, args, { cwd, env: { ...process.env, ...env }, stdio: ["pipe", "pipe", "pipe"] });
    let stdout = "";
    let stderr = "";
    child.stdout.on("data", (d) => (stdout += d));
    child.stderr.on("data", (d) => (stderr += d));
    child.on("error", (e) => (allowFail ? resolve({ code: 1, stdout, stderr: String(e) }) : reject(e)));
    child.on("exit", (code) => {
      if (code !== 0 && !allowFail) reject(new Error(`${cmd} ${args.join(" ")} failed (${code}): ${(stderr || stdout).trim().slice(-800)}`));
      else resolve({ code, stdout, stderr });
    });
    if (input) child.stdin.end(input);
    else child.stdin.end();
  });
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

/**
 * @param {object} ctx  helpers from dev.mjs: root, log, color, step(name, cmd, args, opts) -> bool,
 *                      run(name, cmd, args, opts), onCleanup(fn), isShuttingDown(), devServerUrl
 */
export async function runMobile(platform, ctx) {
  const { root, log } = ctx;
  const mobileDir = path.join(root, "apps/mobile");

  // Capacitor copies the web build too, so it has to exist even though live reload ignores it.
  if (!existsSync(path.join(root, "apps/web/dist/index.html"))) {
    if (!(await ctx.step("web build", "pnpm", ["--filter", "@prism/web", "build"]))) return;
  }

  log(`pointing the ${platform} app at ${ctx.devServerUrl} (live reload)…`);
  await exec("pnpm", ["exec", "cap", "sync", platform], { cwd: mobileDir, env: { PRISM_CAP_DEV_SERVER_URL: ctx.devServerUrl } });
  ctx.onCleanup(async () => {
    log(`restoring the bundled ${platform} app config`);
    await exec("pnpm", ["exec", "cap", "copy", platform], { cwd: mobileDir, allowFail: true });
  });
  if (ctx.isShuttingDown()) return;

  if (platform === "ios") await runIos(ctx, mobileDir);
  else await runAndroid(ctx, mobileDir);
}

// ---------------------------------------------------------------------------------------- iOS

async function pickSimulator() {
  const { stdout } = await exec("xcrun", ["simctl", "list", "devices", "available", "-j"]);
  const runtimes = Object.entries(JSON.parse(stdout).devices)
    .filter(([rt]) => rt.includes("iOS"))
    .sort(([a], [b]) => b.localeCompare(a, undefined, { numeric: true }));
  const all = runtimes.flatMap(([, devs]) => devs);
  const wanted = process.env.PRISM_IOS_SIMULATOR;
  if (wanted) {
    const hit = all.find((d) => d.udid === wanted || d.name === wanted);
    if (!hit) throw new Error(`no available simulator matches PRISM_IOS_SIMULATOR=${wanted}`);
    return hit;
  }
  const iphones = all.filter((d) => d.name.startsWith("iPhone"));
  const sim = iphones.find((d) => d.state === "Booted") ?? iphones[0];
  if (!sim) throw new Error("no iPhone simulator is installed (Xcode > Settings > Components)");
  return sim;
}

async function runIos(ctx, mobileDir) {
  const { log, color } = ctx;
  const sim = await pickSimulator();
  const derived = path.join(mobileDir, "ios/DerivedData");
  log(`building the iOS app for the Simulator (${sim.name})…`);
  const built = await ctx.step("xcodebuild", "xcodebuild", [
    "-project", "App/App.xcodeproj", "-scheme", "App", "-configuration", "Debug", "-sdk", "iphonesimulator",
    "-destination", "generic/platform=iOS Simulator", "-derivedDataPath", derived, "-quiet", "CODE_SIGNING_ALLOWED=NO", "build",
  ], { cwd: path.join(mobileDir, "ios"), prefix: color("90", "[xcode]") });
  if (!built) return;
  const appPath = path.join(derived, "Build/Products/Debug-iphonesimulator/App.app");

  if (sim.state !== "Booted") {
    log(`booting ${sim.name} (${sim.udid})…`);
    await exec("xcrun", ["simctl", "boot", sim.udid]);
    ctx.onCleanup(async () => {
      log(`shutting down ${sim.name}`);
      await exec("xcrun", ["simctl", "shutdown", sim.udid], { allowFail: true });
    });
  }
  // Show the Simulator window on this device.
  await exec("open", ["-a", "Simulator", "--args", "-CurrentDeviceUDID", sim.udid], { allowFail: true });
  await exec("xcrun", ["simctl", "bootstatus", sim.udid, "-b"]);
  if (ctx.isShuttingDown()) return;

  log(`installing on ${sim.name}…`);
  await exec("xcrun", ["simctl", "install", sim.udid, appPath]);
  ctx.onCleanup(() => exec("xcrun", ["simctl", "terminate", sim.udid, APP_ID], { allowFail: true }));
  // --console-pty keeps streaming the app's output (Capacitor prints the web console there).
  const app = ctx.run("ios-app", "xcrun", ["simctl", "launch", "--console-pty", "--terminate-running-process", sim.udid, APP_ID], {
    prefix: color("34", "[ios]"),
  });
  app.exited.then(() => {
    if (!ctx.isShuttingDown()) log("the app closed on the Simulator (the dev servers keep running)");
  });
  log(`Prism is running on ${sim.name}; web edits reload live (Ctrl+C stops everything)`);
}

// ------------------------------------------------------------------------------------ Android

function androidSdk() {
  return process.env.ANDROID_HOME || process.env.ANDROID_SDK_ROOT || path.join(os.homedir(), "Library/Android/sdk");
}

async function connectedDevices(adb) {
  const { stdout } = await exec(adb, ["devices"]);
  return stdout
    .split("\n")
    .slice(1)
    .map((l) => l.trim().split(/\s+/))
    .filter(([serial, state]) => serial && state === "device")
    .map(([serial]) => serial);
}

/** The newest installed system image for this machine's CPU, as an sdkmanager package id. */
function newestSystemImage(sdk) {
  const abi = process.arch === "arm64" ? "arm64-v8a" : "x86_64";
  const base = path.join(sdk, "system-images");
  if (!existsSync(base)) return null;
  const found = [];
  for (const api of readdirSync(base)) {
    for (const tag of readdirSync(path.join(base, api))) {
      if (existsSync(path.join(base, api, tag, abi))) found.push({ api, tag, n: Number(api.replace(/\D/g, "")) || 0 });
    }
  }
  found.sort((a, b) => b.n - a.n || (a.tag === "google_apis" ? -1 : 1));
  return found[0] ? `system-images;${found[0].api};${found[0].tag};${abi}` : null;
}

async function ensureAvd(ctx, sdk, emulator) {
  const { stdout } = await exec(emulator, ["-list-avds"], { allowFail: true });
  const avds = stdout.split("\n").map((s) => s.trim()).filter((s) => s && !s.startsWith("INFO"));
  const wanted = process.env.PRISM_ANDROID_AVD;
  if (wanted) {
    if (!avds.includes(wanted)) throw new Error(`no emulator named PRISM_ANDROID_AVD=${wanted} (have: ${avds.join(", ") || "none"})`);
    return wanted;
  }
  if (avds.length) return avds.includes(AVD_NAME) ? AVD_NAME : avds[0];
  const image = newestSystemImage(sdk);
  if (!image) throw new Error("no Android emulator system image is installed (Android Studio > SDK Manager)");
  ctx.log(`creating the ${AVD_NAME} emulator from ${image}…`);
  const avdmanager = path.join(sdk, "cmdline-tools/latest/bin/avdmanager");
  await exec(avdmanager, ["create", "avd", "-n", AVD_NAME, "-k", image, "-d", "pixel_7"], { input: "no\n" });
  return AVD_NAME;
}

async function runAndroid(ctx, mobileDir) {
  const { log, color } = ctx;
  const sdk = androidSdk();
  const adb = path.join(sdk, "platform-tools/adb");
  const emulator = path.join(sdk, "emulator/emulator");
  const androidDir = path.join(mobileDir, "android");
  if (!existsSync(path.join(androidDir, "local.properties"))) {
    writeFileSync(path.join(androidDir, "local.properties"), `sdk.dir=${sdk}\n`);
  }

  log("building the Android app…");
  const built = await ctx.step("gradle", "./gradlew", ["--no-daemon", "--console=plain", "-q", ":app:assembleDebug"], {
    cwd: androidDir,
    prefix: color("90", "[gradle]"),
  });
  if (!built) return;
  const apk = path.join(androidDir, "app/build/outputs/apk/debug/app-debug.apk");

  let serial = process.env.PRISM_ANDROID_SERIAL ?? (await connectedDevices(adb))[0];
  if (!serial) {
    const avd = await ensureAvd(ctx, sdk, emulator);
    log(`starting the ${avd} emulator…`);
    const before = new Set(await connectedDevices(adb));
    const emu = ctx.run("emulator", emulator, ["-avd", avd, "-no-boot-anim", "-no-snapshot-save"], {
      prefix: color("90", "[emulator]"),
      group: true,
    });
    const deadline = Date.now() + 180_000;
    while (!serial) {
      if (ctx.isShuttingDown() || emu.child.exitCode !== null) return;
      if (Date.now() > deadline) throw new Error("the emulator did not come up within 3 minutes");
      serial = (await connectedDevices(adb)).find((s) => !before.has(s) && s.startsWith("emulator-"));
      if (!serial) await sleep(1000);
    }
    ctx.onCleanup(() => exec(adb, ["-s", serial, "emu", "kill"], { allowFail: true }));
  }
  log(`waiting for ${serial} to finish booting…`);
  for (;;) {
    if (ctx.isShuttingDown()) return;
    const { stdout } = await exec(adb, ["-s", serial, "shell", "getprop", "sys.boot_completed"], { allowFail: true });
    if (stdout.trim() === "1") break;
    await sleep(1000);
  }

  // The device reaches the dev servers on the host's localhost.
  const port = new URL(ctx.devServerUrl).port;
  await exec(adb, ["-s", serial, "reverse", `tcp:${port}`, `tcp:${port}`]);
  ctx.onCleanup(() => exec(adb, ["-s", serial, "reverse", "--remove", `tcp:${port}`], { allowFail: true }));

  log(`installing on ${serial}…`);
  await exec(adb, ["-s", serial, "install", "-r", apk]);
  ctx.onCleanup(() => exec(adb, ["-s", serial, "shell", "am", "force-stop", APP_ID], { allowFail: true }));
  await exec(adb, ["-s", serial, "logcat", "-c"], { allowFail: true });
  ctx.run("logcat", adb, ["-s", serial, "logcat", "-v", "brief", "Capacitor/Console:V", "Capacitor:I", "*:S"], {
    prefix: color("34", "[android]"),
  });
  await exec(adb, ["-s", serial, "shell", "am", "start", "-n", `${APP_ID}/.MainActivity`]);
  log(`Prism is running on ${serial}; web edits reload live (Ctrl+C stops everything)`);
}
