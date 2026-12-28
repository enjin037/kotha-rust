#!/usr/bin/env node
import fs from "node:fs";
import path from "node:path";
import { buildCargoEnv } from "./build-env.mjs";

const env = buildCargoEnv();
const targetDir = env.CARGO_TARGET_DIR;

for (const sub of ["debug", "release"]) {
  const full = path.join(targetDir, sub);
  if (fs.existsSync(full)) {
    console.log(`Removing ${full}...`);
    fs.rmSync(full, { recursive: true, force: true });
  }
}

console.log(`Cleaned debug/ and release/ under ${targetDir} (preserved sherpa-onnx-prebuilt).`);
