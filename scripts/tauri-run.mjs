#!/usr/bin/env node
import { execFileSync } from "node:child_process";
import { buildCargoEnv, REPO_ROOT } from "./build-env.mjs";

const args = process.argv.slice(2);
const env = buildCargoEnv();
const isWin = process.platform === "win32";

if (isWin) {
  execFileSync("cmd.exe", ["/c", "npx", "tauri", ...args], {
    cwd: REPO_ROOT,
    env,
    stdio: "inherit",
  });
} else {
  execFileSync("npx", ["tauri", ...args], {
    cwd: REPO_ROOT,
    env,
    stdio: "inherit",
  });
}
