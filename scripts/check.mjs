#!/usr/bin/env node
import { execFileSync } from "node:child_process";
import { buildCargoEnv, REPO_ROOT, TAURI_DIR } from "./build-env.mjs";

function run(label, cmd, args, options = {}) {
  console.log(`\n==> ${label}`);
  execFileSync(cmd, args, { stdio: "inherit", ...options });
}

const isWin = process.platform === "win32";
const npmCmd = isWin ? "cmd.exe" : "npx";
const tscArgs = isWin ? ["/c", "npx", "tsc", "--noEmit"] : ["tsc", "--noEmit"];

run("TypeScript typecheck (tsc --noEmit)", npmCmd, tscArgs, { cwd: REPO_ROOT });
run("Secret guardrail unit tests", process.execPath, ["--test", "scripts/check-secrets.test.mjs"], {
  cwd: REPO_ROOT,
});
run("Secret guardrail scan (tracked files)", process.execPath, ["scripts/check-secrets.mjs"], {
  cwd: REPO_ROOT,
});

const cargoEnv = buildCargoEnv();
run("Rust unit tests (cargo test)", "cargo", ["test"], {
  cwd: TAURI_DIR,
  env: cargoEnv,
});

console.log("\nAll checks passed!");
