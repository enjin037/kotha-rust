#!/usr/bin/env node
/**
 * Secret Guardrail (zero-Python): scans tracked or staged git files for leaked
 * API keys (AQ.*, AIza*, hf_*) and forbidden .env* files.
 */

import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

export const SECRET_PATTERNS = [
  { kind: "Google AQ key", regex: /AQ\.[A-Za-z0-9_-]{20,}/g },
  { kind: "Google AIza key", regex: /AIza[0-9A-Za-z_-]{20,}/g },
  { kind: "Hugging Face token", regex: /hf_[A-Za-z0-9]{20,}/g },
];

const EXACT_PLACEHOLDERS = new Set([
  "hf_your_token_here",
  "your_gemini_api_key_here",
]);

const PLACEHOLDER_MARKERS = [
  "your_token",
  "your_key",
  "your_gemini_api_key",
  "placeholder",
];

const ALLOWED_ENV_FILES = new Set([
  ".env.example",
  ".env.sample",
  ".env.template",
]);

export function isForbiddenEnvFile(relPath) {
  const name = path.basename(relPath).toLowerCase();
  if (ALLOWED_ENV_FILES.has(name)) {
    return false;
  }
  return name === ".env" || name.startsWith(".env.");
}

export function isPlaceholder(token) {
  const lower = token.toLowerCase();
  if (EXACT_PLACEHOLDERS.has(lower)) {
    return true;
  }
  if (PLACEHOLDER_MARKERS.some((marker) => lower.includes(marker))) {
    return true;
  }
  let body = lower;
  for (const prefix of ["aq.", "aiza", "hf_"]) {
    if (lower.startsWith(prefix)) {
      body = lower.slice(prefix.length);
      break;
    }
  }
  return body.length === 0 || new Set(body).size === 1;
}

export function redactSecret(token) {
  const visible = token.length > 6 ? token.slice(0, 6) : token.slice(0, 2);
  return `${visible}...[redacted]`;
}

export function formatFinding(finding) {
  const location = finding.line > 0 ? `${finding.path}:${finding.line}` : finding.path;
  return `  - ${location} [${finding.kind}]: ${finding.redacted}`;
}

export function scanText(text, relPath) {
  const findings = [];
  const lines = text.split(/\r?\n/);
  for (let i = 0; i < lines.length; i += 1) {
    const line = lines[i];
    for (const { kind, regex } of SECRET_PATTERNS) {
      regex.lastIndex = 0;
      let match;
      while ((match = regex.exec(line)) !== null) {
        const token = match[0];
        if (isPlaceholder(token)) {
          continue;
        }
        findings.push({
          path: relPath,
          line: i + 1,
          kind,
          redacted: redactSecret(token),
        });
      }
    }
  }
  return findings;
}

function gitOutput(repoRoot, args) {
  return execFileSync("git", args, { cwd: repoRoot, stdio: ["ignore", "pipe", "pipe"] });
}

function listFiles(repoRoot, staged) {
  const args = staged
    ? ["diff", "--cached", "--name-only", "--diff-filter=ACMRT", "-z"]
    : ["ls-files", "-z"];
  const raw = gitOutput(repoRoot, args).toString("utf8");
  return raw.split("\0").filter(Boolean);
}

function readFileBytes(repoRoot, relPath, staged) {
  if (staged) {
    try {
      return gitOutput(repoRoot, ["show", `:${relPath}`]);
    } catch {
      return null;
    }
  }
  const target = path.join(repoRoot, relPath);
  if (!fs.existsSync(target) || !fs.statSync(target).isFile()) {
    return null;
  }
  return fs.readFileSync(target);
}

export function runCheck(repoRoot, { staged = false } = {}) {
  const files = listFiles(repoRoot, staged);
  const findings = [];

  for (const relPath of files) {
    if (isForbiddenEnvFile(relPath)) {
      findings.push({
        path: relPath,
        line: 0,
        kind: "forbidden .env file",
        redacted: `${path.basename(relPath)} must never be staged or tracked in git`,
      });
      continue;
    }
    const raw = readFileBytes(repoRoot, relPath, staged);
    if (!raw || raw.includes(0)) {
      continue;
    }
    const text = raw.toString("utf8");
    findings.push(...scanText(text, relPath));
  }

  return { scanned: files.length, findings };
}

function main() {
  const args = process.argv.slice(2);
  const staged = args.includes("--staged");
  const repoIdx = args.indexOf("--repo-root");
  const scriptDir = path.dirname(fileURLToPath(import.meta.url));
  const repoRoot = repoIdx !== -1 && args[repoIdx + 1]
    ? path.resolve(args[repoIdx + 1])
    : path.resolve(scriptDir, "..");

  const { scanned, findings } = runCheck(repoRoot, { staged });
  const mode = staged ? "staged" : "tracked";
  if (findings.length > 0) {
    console.error(
      `SECRET GUARDRAIL FAILED (${findings.length} finding(s) across ${scanned} ${mode} file(s)):`,
    );
    for (const finding of findings) {
      console.error(formatFinding(finding));
    }
    process.exit(1);
  }

  console.log(`Secret guardrail OK (${scanned} ${mode} file(s) scanned).`);
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main();
}
