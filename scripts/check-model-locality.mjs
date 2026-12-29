#!/usr/bin/env node
/**
 * Model-ID Locality Guardrail: asserts that `"custom:"` and built-in catalog
 * model ID literals live exclusively in `src-tauri/src/models.rs` (plus
 * Rust `#[cfg(test)]` fixtures and explicitly allowlisted default constants),
 * preventing model-ID branching from leaking into callers or worker binaries.
 */

import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { REPO_ROOT } from "./build-env.mjs";

export const MODELS_RS_REL_PATH = "src-tauri/src/models.rs";
export const CUSTOM_PREFIX_LITERAL = "custom:";

export const ALLOWLISTED_DEFAULT_FIXTURES = [
  {
    path: "src/utils.ts",
    pattern: /^export const DEFAULT_LOCAL_MODEL_ID\s*=\s*"large-v3-turbo-q5_0";$/,
  },
];

const TARGET_DIRS = [
  path.join(REPO_ROOT, "src"),
  path.join(REPO_ROOT, "src-tauri", "src"),
];

function escapeRegex(value) {
  return value.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

/**
 * Extract all built-in catalog model IDs declared inside `const CATALOG: &[CatalogSpec] = &[...]`.
 */
export function extractCatalogModelIds(modelsRsText) {
  const startMatch = /const\s+CATALOG\s*:\s*&\[CatalogSpec\]\s*=\s*&\[/.exec(modelsRsText);
  if (!startMatch) {
    throw new Error(`Could not locate CATALOG table in ${MODELS_RS_REL_PATH}`);
  }
  const rest = modelsRsText.slice(startMatch.index + startMatch[0].length);
  const endIdx = rest.indexOf("];");
  if (endIdx === -1) {
    throw new Error(`Could not locate end of CATALOG table in ${MODELS_RS_REL_PATH}`);
  }
  const catalogBlock = rest.slice(0, endIdx);
  const ids = [];
  const idRegex = /\bid\s*:\s*"([^"]+)"/g;
  let match;
  while ((match = idRegex.exec(catalogBlock)) !== null) {
    ids.push(match[1]);
  }
  if (ids.length === 0) {
    throw new Error(`No catalog model IDs extracted from ${MODELS_RS_REL_PATH}`);
  }
  return [...new Set(ids)];
}

/**
 * Blank out Rust `#[cfg(test)]` items while preserving 1-based line numbers
 * so test fixtures in other Rust modules do not trigger false positives while
 * production code before or after test blocks is still scanned.
 */
export function stripRustTestModules(rustSource) {
  const lines = rustSource.split(/\r?\n/);
  const out = [];
  let inCfgTest = false;
  let sawBrace = false;
  let braceDepth = 0;

  for (const line of lines) {
    if (!inCfgTest && /^\s*#\[cfg\(test\)\]/.test(line)) {
      inCfgTest = true;
      sawBrace = false;
      braceDepth = 0;
    }

    if (!inCfgTest) {
      out.push(line);
      continue;
    }

    // Strip line comments and quoted string/char literals before counting braces.
    const sanitized = line
      .replace(/\/\/.*$/, "")
      .replace(/"(?:\\.|[^"\\])*"/g, '""')
      .replace(/'(?:\\.|[^'\\])'/g, "''");

    for (const ch of sanitized) {
      if (ch === "{") {
        braceDepth += 1;
        sawBrace = true;
      } else if (ch === "}") {
        braceDepth -= 1;
      }
    }

    out.push("");

    if ((sawBrace && braceDepth <= 0) || (!sawBrace && sanitized.includes(";"))) {
      inCfgTest = false;
    }
  }

  return out.join("\n");
}

function isAllowlistedLine(relPath, trimmedLine, allowlist) {
  return allowlist.some(
    (entry) => entry.path === relPath && entry.pattern.test(trimmedLine),
  );
}

/**
 * Scan source text for leaked `"custom:"` or built-in catalog model ID string literals.
 */
export function scanTextForLeakedModelIds(
  text,
  relPath,
  catalogIds,
  allowlist = ALLOWLISTED_DEFAULT_FIXTURES,
) {
  const normalizedPath = relPath.replaceAll("\\", "/");
  if (normalizedPath === MODELS_RS_REL_PATH) {
    return [];
  }

  const scannable = normalizedPath.endsWith(".rs") ? stripRustTestModules(text) : text;
  const sortedIds = [...catalogIds].sort((a, b) => b.length - a.length);
  const customLiteralRegex = /["'`]custom:/;
  const catalogMatchers = sortedIds.map((id) => ({
    id,
    regex: new RegExp(`["'\`][^"'\`\\r\\n]*(?<![A-Za-z0-9._-])${escapeRegex(id)}(?![A-Za-z0-9._-])[^"'\`\\r\\n]*["'\`]`),
  }));

  const hits = [];
  const lines = scannable.split(/\r?\n/);
  for (let i = 0; i < lines.length; i += 1) {
    const rawLine = lines[i];
    const trimmed = rawLine.trim();
    if (!trimmed || trimmed.startsWith("//") || trimmed.startsWith("/*") || trimmed.startsWith("*")) {
      continue;
    }
    if (isAllowlistedLine(normalizedPath, trimmed, allowlist)) {
      continue;
    }

    const codeOnly = rawLine.replace(/\/\/.*$/, "");

    if (customLiteralRegex.test(codeOnly)) {
      hits.push({
        file: normalizedPath,
        line: i + 1,
        token: CUSTOM_PREFIX_LITERAL,
        text: trimmed,
      });
      continue;
    }

    for (const { id, regex } of catalogMatchers) {
      if (regex.test(codeOnly)) {
        hits.push({
          file: normalizedPath,
          line: i + 1,
          token: id,
          text: trimmed,
        });
        break;
      }
    }
  }

  return hits;
}

function collectFiles(target) {
  if (!fs.existsSync(target)) return [];
  const stat = fs.statSync(target);
  if (stat.isFile()) return [target];
  const out = [];
  for (const entry of fs.readdirSync(target, { withFileTypes: true })) {
    const full = path.join(target, entry.name);
    if (entry.isDirectory()) {
      out.push(...collectFiles(full));
    } else if (/\.(ts|tsx|rs)$/i.test(entry.name)) {
      out.push(full);
    }
  }
  return out;
}

export function runModelLocalityCheck(repoRoot = REPO_ROOT) {
  const modelsPath = path.join(repoRoot, MODELS_RS_REL_PATH);
  const modelsRsText = fs.readFileSync(modelsPath, "utf8");
  const catalogIds = extractCatalogModelIds(modelsRsText);

  const dirs = repoRoot === REPO_ROOT
    ? TARGET_DIRS
    : [path.join(repoRoot, "src"), path.join(repoRoot, "src-tauri", "src")];
  const files = dirs.flatMap(collectFiles);
  const hits = [];

  for (const file of files) {
    const rel = path.relative(repoRoot, file).replaceAll("\\", "/");
    const content = fs.readFileSync(file, "utf8");
    hits.push(...scanTextForLeakedModelIds(content, rel, catalogIds));
  }

  return { scanned: files.length, catalogIds, hits };
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const { scanned, catalogIds, hits } = runModelLocalityCheck();
  if (hits.length > 0) {
    console.error(
      "Model-ID locality guardrail failed (model IDs must stay localized in src-tauri/src/models.rs):",
    );
    for (const hit of hits) {
      console.error(`  - ${hit.file}:${hit.line} (${hit.token}): ${hit.text}`);
    }
    process.exit(1);
  }
  console.log(
    `Model-ID locality guardrail OK (${scanned} file(s) scanned against ${catalogIds.length} catalog IDs + "${CUSTOM_PREFIX_LITERAL}").`,
  );
}
