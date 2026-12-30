#!/usr/bin/env node
import { execFileSync } from "node:child_process";
import { buildCargoEnv, REPO_ROOT, TAURI_DIR } from "./build-env.mjs";

const env = buildCargoEnv();
const isWin = process.platform === "win32";

console.log("==> Building Tauri NSIS/MSI release bundles");
if (isWin) {
  execFileSync("cmd.exe", ["/c", "npx", "tauri", "build"], {
    cwd: REPO_ROOT,
    env,
    stdio: "inherit",
  });
} else {
  execFileSync("npx", ["tauri", "build"], {
    cwd: REPO_ROOT,
    env,
    stdio: "inherit",
  });
}

console.log("\n==> Building release worker binaries (kotha-whisper-worker + kotha-tinyasr-worker)");
execFileSync(
  "cargo",
  ["build", "--release", "--bin", "kotha-whisper-worker", "--bin", "kotha-tinyasr-worker"],
  {
    cwd: TAURI_DIR,
    env,
    stdio: "inherit",
  },
);

console.log("\nRelease build complete (installers + kotha-whisper-worker + kotha-tinyasr-worker).");
