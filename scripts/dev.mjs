#!/usr/bin/env node
// `pnpm dev`: local development stack.
//
//   1. installs JS dependencies if they are missing
//   2. builds and starts prism-worker (embedded PostgreSQL, data in .prism-dev/)
//   3. starts the Vite dev server (hot reload) once the worker answers; it proxies /api to the worker
//
// Ctrl+C (or SIGTERM / SIGHUP) stops everything: the worker gets SIGTERM so it shuts down its
// embedded PostgreSQL cleanly, Vite gets SIGTERM, and whatever is still alive after a grace period
// is SIGKILLed by process group. If either service exits on its own, the other is stopped too.
//
// Options: `pnpm dev --release` builds the worker in release mode.
// Environment: PRISM_DATA_DIR, PRISM_BIND_ADDR and any other PRISM_* variable pass through.

import { spawn, spawnSync } from "node:child_process";
import { existsSync } from "node:fs";
import path from "node:path";
import readline from "node:readline";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const release = process.argv.includes("--release");
const bind = process.env.PRISM_BIND_ADDR ?? "127.0.0.1:8420";
const dataDir = path.resolve(root, process.env.PRISM_DATA_DIR ?? ".prism-dev");
const GRACE_MS = 15_000;

const color = (code, s) => (process.stdout.isTTY ? `\x1b[${code}m${s}\x1b[0m` : s);
const log = (msg) => console.log(`${color("1;35", "[dev]")} ${msg}`);

/** Running children, each the leader of its own process group. */
const children = new Map();
let shuttingDown = false;
let exitCode = 0;

function run(name, cmd, args, { cwd = root, env = {}, prefix = null } = {}) {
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
    // Vite closes its esbuild service, so neither has helpers killed out from under it. cargo
    // (still building) has nothing to clean up, so its whole group is signalled.
    if (name === "cargo") {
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

async function waitForWorker(workerExited) {
  const url = `http://${bind.replace(/^(0\.0\.0\.0|\[::\]):/, "127.0.0.1:")}/api/v1/info`;
  let gone = false;
  workerExited.then(() => (gone = true));
  while (!gone && !shuttingDown) {
    try {
      const r = await fetch(url, { signal: AbortSignal.timeout(2000) });
      if (r.ok) return true;
    } catch {}
    await new Promise((r) => setTimeout(r, 300));
  }
  return false;
}

async function main() {
  if (!existsSync(path.join(root, "apps/web/node_modules"))) {
    log("installing JS dependencies (pnpm install)…");
    const r = spawnSync("pnpm", ["install"], { cwd: root, stdio: "inherit" });
    if (r.status !== 0) process.exit(r.status ?? 1);
  }

  log(`building prism-worker${release ? " (release)" : ""}…`);
  const build = run("cargo", "cargo", ["build", "--bin", "prism-worker", ...(release ? ["--release"] : [])]);
  const built = await build.exited;
  if (shuttingDown) return;
  if (built.code !== 0) {
    log("cargo build failed");
    process.exit(built.code ?? 1);
  }

  const bin = path.join(root, "target", release ? "release" : "debug", "prism-worker");
  const shownDataDir = path.relative(root, dataDir);
  log(`starting prism-worker on ${bind} (data: ${shownDataDir.startsWith("..") ? dataDir : shownDataDir})`);
  const worker = run("worker", bin, [], {
    env: { PRISM_BIND_ADDR: bind, PRISM_DATA_DIR: dataDir, PRISM_DISPLAY_NAME: process.env.PRISM_DISPLAY_NAME ?? "Prism Dev" },
    prefix: color("36", "[worker]"),
  });
  worker.exited.then(({ code, signal }) => {
    if (!shuttingDown) void shutdown(`worker exited (${signal ?? `code ${code}`})`, code || 1);
  });

  if (!(await waitForWorker(worker.exited))) return;
  log("worker is up; starting the web dev server…");
  const workerUrl = `http://${bind.replace(/^(0\.0\.0\.0|\[::\]):/, "127.0.0.1:")}`;
  const web = run("web", process.execPath, [path.join(root, "apps/web/node_modules/vite/bin/vite.js"), "--strictPort"], {
    cwd: path.join(root, "apps/web"),
    env: { PRISM_WORKER_URL: workerUrl },
    prefix: color("32", "[web]"),
  });
  web.exited.then(({ code, signal }) => {
    if (!shuttingDown) void shutdown(`web dev server exited (${signal ?? `code ${code}`})`, code || 1);
  });
  log(`open ${color("1", "http://localhost:5173")} (Ctrl+C stops everything)`);
}

main().catch((err) => {
  console.error(err);
  void shutdown("error", 1);
});
