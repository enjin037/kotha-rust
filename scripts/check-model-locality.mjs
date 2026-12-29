#!/usr/bin/env node
/**
 * Model-ID Locality Guardrail: asserts that `"custom:"` and built-in catalog
 * model ID literals live exclusively in `src-tauri/src/models.rs` (plus
 * Rust `#[cfg(test)]` items and explicitly allowlisted default constants),
 * preventing model-ID branching from leaking into callers or worker binaries.
 */

import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { REPO_ROOT } from "./build-env.mjs";

export const MODELS_RS_REL_PATH = "src-tauri/src/models.rs";
export const CUSTOM_PREFIX_LITERAL = "custom:";

function escapeRegex(value) {
  return value.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

/**
 * Extract `DEFAULT_LOCAL_MODEL_ID` from `src-tauri/src/models.rs`.
 */
export function extractDefaultLocalModelId(modelsRsText) {
  const match = /pub\s+const\s+DEFAULT_LOCAL_MODEL_ID\s*:\s*&str\s*=\s*"([^"]+)"\s*;/.exec(
    modelsRsText,
  );
  if (!match) {
    throw new Error(`Could not locate DEFAULT_LOCAL_MODEL_ID in ${MODELS_RS_REL_PATH}`);
  }
  return match[1];
}

/**
 * Build allowlisted frontend default constant patterns derived from `models.rs`.
 */
export function buildAllowlistedDefaultConstants(defaultModelId) {
  return [
    {
      path: "src/utils.ts",
      pattern: new RegExp(
        `^export const DEFAULT_LOCAL_MODEL_ID\\s*=\\s*"${escapeRegex(defaultModelId)}";$`,
      ),
    },
  ];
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
 * Strip an unquoted `//` trailing line comment while preserving `//` inside
 * double-quoted, single-quoted, or template-quoted string literals.
 */
export function stripLineCommentQuoteAware(line, { rust = false } = {}) {
  let quote = null;
  for (let i = 0; i < line.length; i += 1) {
    const ch = line[i];
    if (quote) {
      if (ch === "\\" && i + 1 < line.length) {
        i += 1;
        continue;
      }
      if (ch === quote) {
        quote = null;
      }
      continue;
    }

    if (ch === '"' || (!rust && (ch === "'" || ch === "`"))) {
      quote = ch;
      continue;
    }

    // In Rust, only treat single-quoted char literals (`'x'`, `'\n'`) as quotes,
    // not lifetime tokens (`'a`, `'static`).
    if (rust && ch === "'") {
      if (i + 2 < line.length && line[i + 1] !== "\\" && line[i + 2] === "'") {
        i += 2;
        continue;
      }
      if (i + 3 < line.length && line[i + 1] === "\\" && line[i + 3] === "'") {
        i += 3;
        continue;
      }
    }

    if (ch === "/" && line[i + 1] === "/") {
      return line.slice(0, i);
    }
  }
  return line;
}

/**
 * Mask quoted string/char/raw-string literals and comments from a Rust line,
 * carrying multiline raw-string (`r#"..."#`) and block-comment state across
 * lines so delimiter counting (`{`, `}`, `(`, `)`, `[`, `]`, `;`, `,`)
 * is never corrupted by `https://` or JSON braces inside raw strings.
 */
function maskRustLineStateful(line, state) {
  let out = "";
  let inDouble = false;

  for (let i = 0; i < line.length; i += 1) {
    const ch = line[i];

    if (state.rawHashes !== null) {
      if (ch === '"') {
        let hashes = 0;
        while (hashes < state.rawHashes && line[i + 1 + hashes] === "#") {
          hashes += 1;
        }
        if (hashes === state.rawHashes) {
          i += hashes;
          state.rawHashes = null;
        }
      }
      continue;
    }

    if (state.blockCommentDepth > 0) {
      if (ch === "/" && line[i + 1] === "*") {
        state.blockCommentDepth += 1;
        i += 1;
      } else if (ch === "*" && line[i + 1] === "/") {
        state.blockCommentDepth -= 1;
        i += 1;
      }
      continue;
    }

    if (inDouble) {
      if (ch === "\\" && i + 1 < line.length) {
        i += 1;
        continue;
      }
      if (ch === '"') {
        inDouble = false;
      }
      continue;
    }

    // Raw string start: r"...", r#"..."#, br#"..."#, etc.
    if (ch === "r" && (i === 0 || !/[A-Za-z0-9_]/.test(line[i - 1]) || (line[i - 1] === "b" && (i === 1 || !/[A-Za-z0-9_]/.test(line[i - 2]))))) {
      let j = i + 1;
      while (j < line.length && line[j] === "#") {
        j += 1;
      }
      if (line[j] === '"') {
        state.rawHashes = j - (i + 1);
        i = j;
        continue;
      }
    }

    if (ch === '"') {
      inDouble = true;
      continue;
    }

    if (ch === "'") {
      if (i + 2 < line.length && line[i + 1] !== "\\" && line[i + 2] === "'") {
        i += 2;
        continue;
      }
      if (i + 3 < line.length && line[i + 1] === "\\" && line[i + 3] === "'") {
        i += 3;
        continue;
      }
    }

    if (ch === "/" && line[i + 1] === "/") {
      break;
    }

    if (ch === "/" && line[i + 1] === "*") {
      state.blockCommentDepth += 1;
      i += 1;
      continue;
    }

    out += ch;
  }
  return out;
}

/**
 * Blank out Rust `#[cfg(test)]` items (blocks, `;`-terminated items, and
 * `,`-terminated enum variants/fields/match arms) while preserving 1-based line
 * numbers so test fixtures do not trigger false positives while production code
 * before or after test items is still scanned.
 */
export function stripRustTestModules(rustSource) {
  const lines = rustSource.split(/\r?\n/);
  const out = [];
  const lexState = { rawHashes: null, blockCommentDepth: 0 };
  let inCfgTest = false;
  let sawItemLine = false;
  let sawBrace = false;
  let braceDepth = 0;
  let parenDepth = 0;
  let bracketDepth = 0;

  for (const line of lines) {
    const insideMultilineToken = lexState.rawHashes !== null || lexState.blockCommentDepth > 0;
    if (!inCfgTest && !insideMultilineToken && /^\s*#\[cfg\(test\)\]/.test(line)) {
      inCfgTest = true;
      sawItemLine = false;
      sawBrace = false;
      braceDepth = 0;
      parenDepth = 0;
      bracketDepth = 0;
    }

    const sanitized = maskRustLineStateful(line, lexState);

    if (!inCfgTest) {
      out.push(line);
      continue;
    }

    // Track whether we have moved past pure attribute lines (`#[cfg(test)]`, `#[allow(...)]`).
    const withoutAttr = sanitized.replace(/#\[[^\]]*\]/g, "").trim();
    if (withoutAttr.length > 0) {
      sawItemLine = true;
    }

    let terminated = false;
    if (sawItemLine) {
      for (const ch of withoutAttr) {
        if (ch === "{") {
          braceDepth += 1;
          sawBrace = true;
        } else if (ch === "}") {
          braceDepth -= 1;
          if (sawBrace && braceDepth <= 0) {
            terminated = true;
          }
        } else if (ch === "(") {
          parenDepth += 1;
        } else if (ch === ")") {
          parenDepth = Math.max(0, parenDepth - 1);
        } else if (ch === "[") {
          bracketDepth += 1;
        } else if (ch === "]") {
          bracketDepth = Math.max(0, bracketDepth - 1);
        } else if (
          !sawBrace &&
          parenDepth === 0 &&
          bracketDepth === 0 &&
          (ch === ";" || ch === ",")
        ) {
          terminated = true;
        }
      }
    }

    out.push("");

    if (terminated) {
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
  allowlist = [],
) {
  const normalizedPath = relPath.replaceAll("\\", "/");
  if (normalizedPath === MODELS_RS_REL_PATH) {
    return [];
  }

  const isRust = normalizedPath.endsWith(".rs");
  const scannable = isRust ? stripRustTestModules(text) : text;
  const sortedIds = [...catalogIds].sort((a, b) => b.length - a.length);
  const customLiteralRegex = /["'`]custom:/;
  const catalogMatchers = sortedIds.map((id) => ({
    id,
    regex: new RegExp(
      `["'\`][^"'\`\\r\\n]*(?<![A-Za-z0-9._-])${escapeRegex(id)}(?![A-Za-z0-9._-])[^"'\`\\r\\n]*["'\`]`,
    ),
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

    const codeOnly = stripLineCommentQuoteAware(rawLine, { rust: isRust });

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
  const defaultModelId = extractDefaultLocalModelId(modelsRsText);
  const allowlist = buildAllowlistedDefaultConstants(defaultModelId);

  const dirs = [path.join(repoRoot, "src"), path.join(repoRoot, "src-tauri", "src")];
  const files = dirs.flatMap(collectFiles);
  const hits = [];

  for (const file of files) {
    const rel = path.relative(repoRoot, file).replaceAll("\\", "/");
    const content = fs.readFileSync(file, "utf8");
    hits.push(...scanTextForLeakedModelIds(content, rel, catalogIds, allowlist));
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
