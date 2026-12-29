#!/usr/bin/env node
import { execFileSync } from "node:child_process";
import { buildCargoEnv, REPO_ROOT, TAURI_DIR } from "./build-env.mjs";

function run(label, cmd, args, options = {}) {
  console.log(`\n==> ${label}`);
  execFileSync(cmd, args, { stdio: "inherit", ...options });
}

const isWin = process.platform === "win32";
const npmCmd = isWin ? "cmd.exe" : "npm";
const buildArgs = isWin ? ["/c", "npm", "run", "build"] : ["run", "build"];

run("TypeScript + Vite production build (npm run build)", npmCmd, buildArgs, { cwd: REPO_ROOT });
run("Secret guardrail unit tests", process.execPath, ["--test", "scripts/check-secrets.test.mjs"], {
  cwd: REPO_ROOT,
});
run("Secret guardrail scan (tracked files)", process.execPath, ["scripts/check-secrets.mjs"], {
  cwd: REPO_ROOT,
});
run("Glossary guardrail unit tests", process.execPath, ["--test", "scripts/check-glossary.test.mjs"], {
  cwd: REPO_ROOT,
});
run("Glossary guardrail scan", process.execPath, ["scripts/check-glossary.mjs"], {
  cwd: REPO_ROOT,
});
run("Model-ID locality guardrail unit tests", process.execPath, ["--test", "scripts/check-model-locality.test.mjs"], {
  cwd: REPO_ROOT,
});
run("Model-ID locality guardrail scan", process.execPath, ["scripts/check-model-locality.mjs"], {
  cwd: REPO_ROOT,
});
run("UI helper unit tests", process.execPath, ["--test", "scripts/check-ui-helpers.test.mjs"], {
  cwd: REPO_ROOT,
});
run("KothaBridge unit tests", process.execPath, ["--test", "scripts/check-bridge.test.mjs"], {
  cwd: REPO_ROOT,
});

const cargoEnv = {
  ...buildCargoEnv(),
  RUSTFLAGS: [process.env.RUSTFLAGS, "-D warnings"].filter(Boolean).join(" "),
};
run("Rust unit tests (cargo test, -D warnings)", "cargo", ["test"], {
  cwd: TAURI_DIR,
  env: cargoEnv,
});

console.log("\nAll checks passed!");
