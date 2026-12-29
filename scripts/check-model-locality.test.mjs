import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { REPO_ROOT } from "./build-env.mjs";
import {
  extractCatalogModelIds,
  MODELS_RS_REL_PATH,
  scanTextForLeakedModelIds,
  stripRustTestModules,
} from "./check-model-locality.mjs";

const MODELS_RS = fs.readFileSync(path.join(REPO_ROOT, MODELS_RS_REL_PATH), "utf8");
const CATALOG_IDS = extractCatalogModelIds(MODELS_RS);

test("extracts built-in catalog model IDs directly from models.rs", () => {
  assert.ok(CATALOG_IDS.includes("large-v3-turbo-q5_0"));
  assert.ok(CATALOG_IDS.includes("whisper-medium-bn-en-cs-q8_0"));
  assert.ok(CATALOG_IDS.includes("gemma-4-e2b-audio"));
  assert.ok(CATALOG_IDS.includes("small-en-q5_1"));
});

test("flags leaked custom: prefix and catalog IDs in production Rust and TS files", () => {
  const rustLeak = [
    "fn check(id: &str) -> bool {",
    '    if id.starts_with("custom:") {',
    "        return true;",
    "    }",
    '    id == "large-v3-turbo-q5_0"',
    "}",
  ].join("\n");

  const rustHits = scanTextForLeakedModelIds(rustLeak, "src-tauri/src/settings.rs", CATALOG_IDS);
  assert.deepEqual(
    rustHits.map((h) => ({ line: h.line, token: h.token })),
    [
      { line: 2, token: "custom:" },
      { line: 5, token: "large-v3-turbo-q5_0" },
    ],
  );

  const workerLeak = 'if model_id == "bengaliai-whisper-medium-f16" { /* bad */ }';
  const workerHits = scanTextForLeakedModelIds(
    workerLeak,
    "src-tauri/src/bin/kotha_whisper_worker.rs",
    CATALOG_IDS,
  );
  assert.equal(workerHits.length, 1);
  assert.equal(workerHits[0].token, "bengaliai-whisper-medium-f16");

  const tsLeak = 'if (settings.localModelId === "gemma-4-e2b-audio") return true;';
  const tsHits = scanTextForLeakedModelIds(tsLeak, "src/components/SettingsView.tsx", CATALOG_IDS);
  assert.equal(tsHits.length, 1);
  assert.equal(tsHits[0].token, "gemma-4-e2b-audio");
});

test("allows models.rs, allowlisted frontend default constant, and Rust #[cfg(test)] fixtures", () => {
  assert.equal(
    scanTextForLeakedModelIds(
      'if id.starts_with("custom:") || id == "large-v3-turbo-q5_0" {}',
      MODELS_RS_REL_PATH,
      CATALOG_IDS,
    ).length,
    0,
  );

  assert.equal(
    scanTextForLeakedModelIds(
      'export const DEFAULT_LOCAL_MODEL_ID = "large-v3-turbo-q5_0";',
      "src/utils.ts",
      CATALOG_IDS,
    ).length,
    0,
  );

  const rustWithTests = [
    "pub fn clean_id(id: &str) -> &str { id }",
    "#[cfg(test)]",
    "mod tests {",
    "    #[test]",
    "    fn fixture_allows_ids() {",
    '        let _ = ("custom:my-model", "large-v3-q5_0");',
    "    }",
    "}",
  ].join("\n");

  assert.equal(
    scanTextForLeakedModelIds(rustWithTests, "src-tauri/src/dictation_policy.rs", CATALOG_IDS).length,
    0,
  );
});

test("stripRustTestModules preserves line numbers and still catches production code after tests", () => {
  const mixed = [
    "fn ok() {}",
    "#[cfg(test)]",
    "mod tests {",
    '    const X: &str = "small-en-q5_1";',
    "}",
    'fn leaked_after() -> &\'static str { "small-en-q5_1" }',
  ].join("\n");

  const stripped = stripRustTestModules(mixed);
  assert.equal(stripped.split("\n").length, 6);

  const hits = scanTextForLeakedModelIds(mixed, "src-tauri/src/dictation.rs", CATALOG_IDS);
  assert.equal(hits.length, 1);
  assert.equal(hits[0].line, 6);
  assert.equal(hits[0].token, "small-en-q5_1");
});
