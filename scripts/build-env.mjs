import fs from "node:fs";
import os from "node:os";
import path from "node:path";

export const REPO_ROOT = path.resolve(import.meta.dirname, "..");
export const TAURI_DIR = path.join(REPO_ROOT, "src-tauri");

function detectVulkanSdk(env) {
  if (env.VULKAN_SDK && fs.existsSync(env.VULKAN_SDK)) {
    return env.VULKAN_SDK;
  }
  const base = "C:\\VulkanSDK";
  if (fs.existsSync(base)) {
    const versions = fs
      .readdirSync(base, { withFileTypes: true })
      .filter((d) => d.isDirectory())
      .map((d) => d.name)
      .sort()
      .reverse();
    if (versions.length > 0) {
      return path.join(base, versions[0]);
    }
  }
  return "";
}

function detectLibclang(env) {
  if (env.LIBCLANG_PATH && fs.existsSync(env.LIBCLANG_PATH)) {
    return env.LIBCLANG_PATH;
  }
  const candidates = [
    "C:\\Program Files\\LLVM\\bin",
    "C:\\Program Files (x86)\\Microsoft Visual Studio\\2022\\BuildTools\\VC\\Tools\\Llvm\\x64\\bin",
  ];
  return candidates.find((p) => fs.existsSync(path.join(p, "libclang.dll"))) || "";
}

function detectShortTargetDir(env) {
  if (env.CARGO_TARGET_DIR) {
    return env.CARGO_TARGET_DIR;
  }
  if (process.platform === "win32") {
    // Keep nested CMake / MSBuild ggml-vulkan paths under Windows 260-char MAX_PATH (avoids FTK1011).
    const driveRoot = path.parse(REPO_ROOT).root || "C:\\";
    return path.join(driveRoot, "t", "kotha").replaceAll("\\", "/");
  }
  return path.join(os.tmpdir(), "kotha-target");
}

export function buildCargoEnv(baseEnv = process.env) {
  const env = { ...baseEnv };
  const vulkanSdk = detectVulkanSdk(env);
  const libclang = detectLibclang(env);

  if (vulkanSdk) env.VULKAN_SDK = vulkanSdk;
  if (libclang) env.LIBCLANG_PATH = libclang;

  // Forward slashes are required so CMake's try_compile does not choke on backslash escapes.
  env.CMAKE_TOOLCHAIN_FILE = path
    .join(REPO_ROOT, "scripts", "vulkan-toolchain.cmake")
    .replaceAll("\\", "/");
  env.CARGO_TARGET_DIR = detectShortTargetDir(env);

  if (process.platform === "win32") {
    const extraPaths = [
      path.join(env.USERPROFILE || os.homedir(), ".cargo", "bin"),
      "C:\\Program Files\\CMake\\bin",
      vulkanSdk ? path.join(vulkanSdk, "Bin") : "",
      libclang,
    ].filter((p) => p && fs.existsSync(p));
    env.PATH = `${extraPaths.join(";")};${env.PATH || ""}`;
  }

  return env;
}
