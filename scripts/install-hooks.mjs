#!/usr/bin/env node
/**
 * Install Kotha's fast local git pre-commit hook (~150 ms total):
 *   1. Secret guardrail on staged files
 *   2. Glossary guardrail on tracked UI/domain sources
 *   3. Model-ID locality guardrail
 */

import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { REPO_ROOT } from "./build-env.mjs";

const PRE_COMMIT_SCRIPT = `#!/bin/sh
set -e
node scripts/check-secrets.mjs --staged
node scripts/check-glossary.mjs
node scripts/check-model-locality.mjs
`;

function resolveHooksDir() {
  const raw = execFileSync("git", ["rev-parse", "--git-path", "hooks"], {
    cwd: REPO_ROOT,
    encoding: "utf8",
  }).trim();
  return path.isAbsolute(raw) ? raw : path.resolve(REPO_ROOT, raw);
}

const hooksDir = resolveHooksDir();
fs.mkdirSync(hooksDir, { recursive: true });
const hookPath = path.join(hooksDir, "pre-commit");
fs.writeFileSync(hookPath, PRE_COMMIT_SCRIPT, { encoding: "utf8", mode: 0o755 });
if (process.platform !== "win32") {
  fs.chmodSync(hookPath, 0o755);
}

console.log(`Installed pre-commit hook at ${hookPath}`);
