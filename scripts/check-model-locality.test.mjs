import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { REPO_ROOT } from "./build-env.mjs";
import {
  buildAllowlistedDefaultConstants,
  extractCatalogModelIds,
  extractDefaultLocalModelId,
  MODELS_RS_REL_PATH,
  scanTextForLeakedModelIds,
  stripRustTestModules,
} from "./check-model-locality.mjs";

const MODELS_RS = fs.readFileSync(path.join(REPO_ROOT, MODELS_RS_REL_PATH), "utf8");
const CATALOG_IDS = extractCatalogModelIds(MODELS_RS);
const DEFAULT_MODEL_ID = extractDefaultLocalModelId(MODELS_RS);
const ALLOWLIST = buildAllowlistedDefaultConstants(DEFAULT_MODEL_ID);

test("extracts built-in catalog model IDs and default ID directly from models.rs", () => {
  assert.equal(DEFAULT_MODEL_ID, "large-v3-turbo-q5_0");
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

  const rustHits = scanTextForLeakedModelIds(
    rustLeak,
    "src-tauri/src/settings.rs",
    CATALOG_IDS,
    ALLOWLIST,
  );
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
    ALLOWLIST,
  );
  assert.equal(workerHits.length, 1);
  assert.equal(workerHits[0].token, "bengaliai-whisper-medium-f16");

  const tsLeak = 'if (settings.localModelId === "gemma-4-e2b-audio") return true;';
  const tsHits = scanTextForLeakedModelIds(
    tsLeak,
    "src/components/SettingsView.tsx",
    CATALOG_IDS,
    ALLOWLIST,
  );
  assert.equal(tsHits.length, 1);
  assert.equal(tsHits[0].token, "gemma-4-e2b-audio");
});

test("catches leaks inside or after https:// URL string literals (quote-aware comment stripping)", () => {
  const urlLeak =
    'const url = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/large-v3-turbo-q5_0";';
  const urlHits = scanTextForLeakedModelIds(urlLeak, "src/App.tsx", CATALOG_IDS, ALLOWLIST);
  assert.equal(urlHits.length, 1);
  assert.equal(urlHits[0].token, "large-v3-turbo-q5_0");

  const tupleLeak = 'let x = ("https://example.com", "custom:foo");';
  const tupleHits = scanTextForLeakedModelIds(
    tupleLeak,
    "src-tauri/src/dictation.rs",
    CATALOG_IDS,
    ALLOWLIST,
  );
  assert.equal(tupleHits.length, 1);
  assert.equal(tupleHits[0].token, "custom:");
});

test("allows models.rs, allowlisted frontend default constant, and Rust #[cfg(test)] fixtures", () => {
  assert.equal(
    scanTextForLeakedModelIds(
      'if id.starts_with("custom:") || id == "large-v3-turbo-q5_0" {}',
      MODELS_RS_REL_PATH,
      CATALOG_IDS,
      ALLOWLIST,
    ).length,
    0,
  );

  assert.equal(
    scanTextForLeakedModelIds(
      `export const DEFAULT_LOCAL_MODEL_ID = "${DEFAULT_MODEL_ID}";`,
      "src/utils.ts",
      CATALOG_IDS,
      ALLOWLIST,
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
    scanTextForLeakedModelIds(
      rustWithTests,
      "src-tauri/src/dictation_policy.rs",
      CATALOG_IDS,
      ALLOWLIST,
    ).length,
    0,
  );
});

test("stripRustTestModules handles URLs with braces and comma-delimited #[cfg(test)] variants", () => {
  const withUrlAndProdAfter = [
    "fn ok() {}",
    "#[cfg(test)]",
    'fn helper() { for ch in "https://github".chars() { let _ = ch; } }',
    'fn leaked_after() -> &\'static str { "small-en-q5_1" }',
  ].join("\n");

  const strippedUrl = stripRustTestModules(withUrlAndProdAfter);
  assert.equal(strippedUrl.split("\n").length, 4);
  const urlAfterHits = scanTextForLeakedModelIds(
    withUrlAndProdAfter,
    "src-tauri/src/dictation.rs",
    CATALOG_IDS,
    ALLOWLIST,
  );
  assert.equal(urlAfterHits.length, 1);
  assert.equal(urlAfterHits[0].line, 4);
  assert.equal(urlAfterHits[0].token, "small-en-q5_1");

  const withCommaVariant = [
    "enum SessionRecorder {",
    "    Live(u8),",
    "    #[cfg(test)]",
    "    TestHook(std::sync::Arc<std::sync::atomic::AtomicBool>),",
    "}",
    'const LEAK: &str = "large-v3-turbo-q5_0";',
  ].join("\n");

  const variantHits = scanTextForLeakedModelIds(
    withCommaVariant,
    "src-tauri/src/dictation.rs",
    CATALOG_IDS,
    ALLOWLIST,
  );
  assert.equal(variantHits.length, 1);
  assert.equal(variantHits[0].line, 6);
  assert.equal(variantHits[0].token, "large-v3-turbo-q5_0");

  const withMultilineRawJson = [
    "#[cfg(test)]",
    "mod tests {",
    "    fn fixture() {",
    '        let j = r#"{',
    '            "localModelId": "large-v3-turbo-q5_0"',
    '        }"#;',
    '        assert_eq!(j.len() > 0, true);',
    "    }",
    '    fn second() { let _ = "custom:test"; }',
    "}",
  ].join("\n");
  assert.equal(
    scanTextForLeakedModelIds(
      withMultilineRawJson,
      "src-tauri/src/settings.rs",
      CATALOG_IDS,
      ALLOWLIST,
    ).length,
    0,
  );
});
