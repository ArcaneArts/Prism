#!/usr/bin/env node
// `pnpm dev`: local development stack.
//
//   1. installs JS dependencies if they are missing
//   2. builds and starts prism-worker (embedded PostgreSQL, data in .prism-dev/)
//   3. starts the Vite dev server (hot reload) once the worker answers; it proxies /api to the worker
//
// `pnpm devtop` (`--desktop`): the same, but instead of a standalone worker it builds and opens the
// Tauri desktop app, which runs the worker inside itself (same .prism-dev/ data) and puts Prism in
// the system tray. Its window shows the Vite dev server, so web changes still hot-reload.
//
// `pnpm devios` / `pnpm devandroid` (`--mobile=ios|android`): the worker and Vite as in `pnpm dev`,
// plus the Capacitor app built, installed and launched on an iOS Simulator / Android emulator or
// device, loading the Vite dev server (live reload). See scripts/dev-mobile.mjs.
//
// Ctrl+C (or SIGTERM / SIGHUP) stops everything: the worker gets SIGTERM so it shuts down its
// embedded PostgreSQL cleanly, Vite gets SIGTERM, and whatever is still alive after a grace period
// is SIGKILLed by process group. If either service exits on its own, the other is stopped too.
// Cleanup steps registered along the way (mobile: stop the app, shut down a simulator / emulator
// this script booted, restore the native app config) run after that, newest first.
//
// Options: `--release` builds the worker / desktop app in release mode.
// Environment: PRISM_DATA_DIR, PRISM_BIND_ADDR and any other PRISM_* variable pass through.
// A `.env` at the repo root (gitignored; see .env.example) is read first, for API keys like
// PRISM_TMDB_API_KEY that the worker stores on every start. Variables already set in the shell win.

import { spawn, spawnSync } from "node:child_process";
import { existsSync } from "node:fs";
import path from "node:path";
import readline from "node:readline";
import { fileURLToPath } from "node:url";
import { runMobile } from "./dev-mobile.mjs";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const envFile = path.join(root, ".env");
if (existsSync(envFile)) process.loadEnvFile(envFile);
const release = process.argv.includes("--release");
const desktop = process.argv.includes("--desktop");
const mobile = process.argv.find((a) => a.startsWith("--mobile="))?.slice("--mobile=".length) ?? null;
if (mobile && !["ios", "android"].includes(mobile)) {
  console.error(`--mobile must be ios or android (got ${mobile})`);
  process.exit(2);
}
const desktopManifest = path.join(root, "apps/desktop/src-tauri/Cargo.toml");
const bind = process.env.PRISM_BIND_ADDR ?? "127.0.0.1:8420";
const dataDir = path.resolve(root, process.env.PRISM_DATA_DIR ?? ".prism-dev");
const GRACE_MS = 15_000;

const color = (code, s) => (process.stdout.isTTY ? `\x1b[${code}m${s}\x1b[0m` : s);
const log = (msg) => console.log(`${color("1;35", "[dev]")} ${msg}`);

/** Running children, each the leader of its own process group. */
const children = new Map();
/** Children whose whole process group gets the first SIGTERM (nothing in them needs an orderly stop). */
const groupKill = new Set(["cargo"]);
/** Cleanup steps, run newest first once the children have exited. */
const cleanups = [];
let shuttingDown = false;
let exitCode = 0;

function run(name, cmd, args, { cwd = root, env = {}, prefix = null, group = false } = {}) {
  if (group) groupKill.add(name);
  const child = spawn(cmd, args, {
    cwd,
    env: { ...process.env, FORCE_COLOR: "1", ...env },
    // Own process group, so the whole subtree can be signalled; the terminal's Ctrl+C only
    // reaches this script, which then shuts the children down in order.
    detached: true,
    stdio: prefix ? ["ignore", "pipe", "pipe"] : ["ignore", "inherit", "inherit"],
  });
  if (prefix) {
    for (const stream of [child.stdout, child.stderr]) {
      readline.createInterface({ input: stream }).on("line", (line) => console.log(`${prefix} ${line}`));
    }
  }
  children.set(name, child);
  const exited = new Promise((resolve) => {
    child.on("exit", (code, signal) => {
      children.delete(name);
      resolve({ code, signal });
    });
    child.on("error", (err) => {
      children.delete(name);
      log(`${name} failed to start: ${err.message}`);
      resolve({ code: 1, signal: null });
    });
  });
  return { child, exited };
}

function signalGroup(child, sig) {
  try {
    process.kill(-child.pid, sig);
  } catch {
    // already gone
  }
}

async function shutdown(reason, code = 0) {
  if (shuttingDown) return;
  shuttingDown = true;
  exitCode = code;
  log(children.size ? `${reason}; stopping ${[...children.keys()].join(", ")}…` : reason);
  const waits = [...children.entries()].map(([name, child]) => {
    const done = new Promise((resolve) => (child.exitCode !== null || child.signalCode !== null ? resolve() : child.once("exit", resolve)));
    // Signal only the group leader first: the worker stops its embedded PostgreSQL on SIGTERM and
    // Vite closes its esbuild service, so neither has helpers killed out from under it. Builds
    // (cargo, xcodebuild, gradle) have nothing to clean up, so their whole group is signalled.
    if (groupKill.has(name)) {
      signalGroup(child, "SIGTERM");
    } else {
      try {
        child.kill("SIGTERM");
      } catch {}
    }
    return done.then(() => name);
  });
  const timer = setTimeout(() => {
    for (const [name, child] of children) {
      log(`${name} did not exit in ${GRACE_MS / 1000}s; killing`);
      signalGroup(child, "SIGKILL");
    }
  }, GRACE_MS);
  await Promise.all(waits);
  clearTimeout(timer);
  for (const fn of cleanups.reverse()) {
    try {
      await fn();
    } catch (err) {
      log(`cleanup failed: ${err.message}`);
    }
  }
  process.exit(exitCode);
}

// pnpm forwards the terminal's SIGINT to this script, which also receives it directly as part of
// the foreground process group, so one Ctrl+C can arrive twice. Only a Ctrl+C pressed again
// (more than a second later) escalates to SIGKILL.
let firstSignalAt = 0;
for (const sig of ["SIGINT", "SIGTERM", "SIGHUP"]) {
  process.on(sig, () => {
    const now = Date.now();
    if (!firstSignalAt) firstSignalAt = now;
    else if (sig === "SIGINT" && now - firstSignalAt > 1000) {
      log("second Ctrl+C; killing everything now");
      for (const child of children.values()) signalGroup(child, "SIGKILL");
      process.exit(1);
    }
    // A requested stop is a normal exit (pnpm would otherwise report ELIFECYCLE).
    void shutdown(`received ${sig}`, 0);
  });
}
// Last resort if this script dies some other way.
process.on("exit", () => {
  for (const child of children.values()) signalGroup(child, "SIGKILL");
});

/** Polls `url` until it answers, the process behind `exited` stops, or shutdown starts. */
async function waitForUrl(url, exited) {
  let gone = false;
  exited.then(() => (gone = true));
  while (!gone && !shuttingDown) {
    try {
      const r = await fetch(url, { signal: AbortSignal.timeout(2000) });
      if (r.ok) return true;
    } catch {}
    await new Promise((r) => setTimeout(r, 300));
  }
  return false;
}

/** Stops everything when a long-running service exits on its own. */
function stopWhenExited(name, exited) {
  exited.then(({ code, signal }) => {
    if (!shuttingDown) void shutdown(`${name} exited (${signal ?? `code ${code}`})`, code || 1);
  });
}

async function build(label, args) {
  log(`building ${label}${release ? " (release)" : ""}…`);
  const b = run("cargo", "cargo", ["build", ...args, ...(release ? ["--release"] : [])]);
  const built = await b.exited;
  if (shuttingDown) return false;
  if (built.code !== 0) {
    log(`building ${label} failed`);
    process.exit(built.code ?? 1);
  }
  return true;
}

/** Runs a build-like command to completion; false if it failed (everything is then stopped) or a stop began. */
async function step(name, cmd, args, { cwd = root, env = {}, prefix = null } = {}) {
  const s = run(name, cmd, args, { cwd, env, prefix, group: true });
  const { code, signal } = await s.exited;
  if (shuttingDown) return false;
  if (code !== 0) {
    void shutdown(`${name} failed (${signal ?? `code ${code}`})`, code || 1);
    return false;
  }
  return true;
}

function startWeb(workerUrl, extraArgs = []) {
  const vite = path.join(root, "apps/web/node_modules/vite/bin/vite.js");
  const web = run("web", process.execPath, [vite, "--strictPort", ...extraArgs], {
    cwd: path.join(root, "apps/web"),
    env: { PRISM_WORKER_URL: workerUrl },
    prefix: color("32", "[web]"),
  });
  stopWhenExited("web dev server", web.exited);
  return web;
}

async function main() {
  if (!existsSync(path.join(root, "apps/web/node_modules"))) {
    log("installing JS dependencies (pnpm install)…");
    const r = spawnSync("pnpm", ["install"], { cwd: root, stdio: "inherit" });
    if (r.status !== 0) process.exit(r.status ?? 1);
  }

  const localBind = bind.replace(/^(0\.0\.0\.0|\[::\]):/, "127.0.0.1:");
  const workerUrl = `http://${localBind}`;
  const shownDataDir = path.relative(root, dataDir).startsWith("..") ? dataDir : path.relative(root, dataDir);

  if (desktop) {
    if (!(await build("the desktop app", ["--manifest-path", desktopManifest]))) return;
    // The desktop window loads the Vite dev server, so Vite comes up first.
    log("starting the web dev server…");
    const web = startWeb(workerUrl);
    if (!(await waitForUrl("http://localhost:5173/", web.exited))) return;
    const bin = path.join(root, "apps/desktop/src-tauri/target", release ? "release" : "debug", "prism-desktop");
    log(`opening the desktop app (worker on ${bind}, data: ${shownDataDir})`);
    const app = run("desktop", bin, [], {
      env: { PRISM_BIND_ADDR: bind, PRISM_DATA_DIR: dataDir, PRISM_WORKER_DATA_DIR: dataDir },
      prefix: color("36", "[desktop]"),
    });
    stopWhenExited("desktop app", app.exited);
    if (!(await waitForUrl(`${workerUrl}/api/v1/info`, app.exited))) return;
    log("desktop app is running; Prism is also in the menu bar / system tray (Ctrl+C stops everything)");
    return;
  }

  if (!(await build("prism-worker", ["--bin", "prism-worker"]))) return;
  const bin = path.join(root, "target", release ? "release" : "debug", "prism-worker");
  log(`starting prism-worker on ${bind} (data: ${shownDataDir})`);
  const worker = run("worker", bin, [], {
    env: { PRISM_BIND_ADDR: bind, PRISM_DATA_DIR: dataDir, PRISM_DISPLAY_NAME: process.env.PRISM_DISPLAY_NAME ?? "Prism Dev" },
    prefix: color("36", "[worker]"),
  });
  stopWhenExited("worker", worker.exited);

  if (!(await waitForUrl(`${workerUrl}/api/v1/info`, worker.exited))) return;
  log("worker is up; starting the web dev server…");
  if (!mobile) {
    startWeb(workerUrl);
    log(`open ${color("1", "http://localhost:5173")} (Ctrl+C stops everything)`);
    return;
  }

  // Simulators and emulators (through `adb reverse`) reach Vite on the host's IPv4 loopback;
  // Vite's /api proxy forwards to the worker.
  const devServerUrl = "http://127.0.0.1:5173";
  const web = startWeb(workerUrl, ["--host", "127.0.0.1"]);
  if (!(await waitForUrl(`${devServerUrl}/`, web.exited))) return;
  await runMobile(mobile, {
    root,
    log,
    color,
    run,
    step,
    devServerUrl,
    onCleanup: (fn) => cleanups.push(fn),
    isShuttingDown: () => shuttingDown,
  });
}

main().catch((err) => {
  log(color("31", err instanceof Error ? err.message : String(err)));
  void shutdown("error", 1);
});
