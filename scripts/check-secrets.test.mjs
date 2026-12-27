import test from "node:test";
import assert from "node:assert/strict";
import {
  isForbiddenEnvFile,
  isPlaceholder,
  scanText,
} from "./check-secrets.mjs";

test("blocks real .env files and allows templates", () => {
  assert.equal(isForbiddenEnvFile(".env"), true);
  assert.equal(isForbiddenEnvFile(".env.local"), true);
  assert.equal(isForbiddenEnvFile("config/.env.production"), true);
  assert.equal(isForbiddenEnvFile(".env.example"), false);
  assert.equal(isForbiddenEnvFile(".env.sample"), false);
  assert.equal(isForbiddenEnvFile(".env.template"), false);
});

test("detects AQ, AIza, and hf_ secrets while ignoring placeholders", () => {
  const fakeAq = "AQ." + "AbCdEf1234567890_xyz12345";
  const fakeAiza = "AIza" + "SyD1234567890abcdefGHIJKLMN";
  const fakeHf = "hf_" + "AbCdEf1234567890abcdef1234";
  const placeholderHf = "hf_your_token_here_placeholder_value";
  const repeatedAiza = "AIza" + "xxxxxxxxxxxxxxxxxxxxxxxx";

  const sample = [
    `GEMINI_KEY=${fakeAq}`,
    `GOOGLE_KEY=${fakeAiza}`,
    `HF_TOKEN=${fakeHf}`,
    `DOC_PLACEHOLDER=${placeholderHf}`,
    `DOC_REPEATED=${repeatedAiza}`,
  ].join("\n");

  const findings = scanText(sample, "test.txt");
  assert.equal(findings.length, 3);
  assert.deepEqual(
    findings.map((f) => f.kind),
    ["Google AQ key", "Google AIza key", "Hugging Face token"],
  );
  assert.equal(isPlaceholder(placeholderHf), true);
  assert.equal(isPlaceholder(repeatedAiza), true);
});
