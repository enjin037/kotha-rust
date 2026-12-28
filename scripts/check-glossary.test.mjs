import test from "node:test";
import assert from "node:assert/strict";
import { scanTextForForbiddenTerms } from "./check-glossary.mjs";

test("flags forbidden GLOSSARY.md _Avoid_ term Banglish", () => {
  const hits = scanTextForForbiddenTerms('name: "Offline Banglish Mode"', "src/test.ts");
  assert.equal(hits.length, 1);
  assert.equal(hits[0].term, "Banglish");
  assert.equal(hits[0].line, 1);
});

test("allows canonical Mixed-Script Output phrasing", () => {
  const hits = scanTextForForbiddenTerms('name: "Mixed-Script Output"', "src/test.ts");
  assert.equal(hits.length, 0);
});
