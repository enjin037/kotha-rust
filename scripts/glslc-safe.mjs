import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";

const sdk = process.env.VULKAN_SDK || "C:\\VulkanSDK\\1.4.370.0";
const candidate = path.join(sdk, "Bin", "glslc.exe");
const glslc = fs.existsSync(candidate) ? candidate : "glslc.exe";
const args = process.argv.slice(2);

const first = spawnSync(glslc, args, { encoding: "utf8" });
if (first.status === 0) {
  if (first.stdout) process.stdout.write(first.stdout);
  if (first.stderr) process.stderr.write(first.stderr);
  process.exit(0);
}

// Retry without -O when Vulkan SDK's spirv-opt hits the RoundingModeRTE regression.
if (args.includes("-O")) {
  const withoutOpt = args.filter((a) => a !== "-O");
  const retry = spawnSync(glslc, withoutOpt, { encoding: "utf8" });
  if (retry.stdout) process.stdout.write(retry.stdout);
  if (retry.stderr) process.stderr.write(retry.stderr);
  process.exit(retry.status ?? 1);
}

if (first.stdout) process.stdout.write(first.stdout);
if (first.stderr) process.stderr.write(first.stderr);
process.exit(first.status ?? 1);
