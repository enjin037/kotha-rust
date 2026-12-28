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

test("flags forbidden v0.5.0 GLOSSARY.md _Avoid_ phrases", () => {
  const sample = [
    "toggle transliteration mode here",
    "choose a script preset",
    "enable eco mode on laptop",
    "built-in Avro clone",
    "generate an AI recap",
    "select an app profile",
  ].join("\n");
  const hits = scanTextForForbiddenTerms(sample, "src/v05-test.tsx");
  assert.deepEqual(
    hits.map((h) => h.term),
    [
      "transliteration mode",
      "script preset",
      "eco mode",
      "Avro clone",
      "AI recap",
      "app profile",
    ],
  );

  const canonical =
    "Output Style, Battery Saver, Phonetic Keyboard, Meeting Moments, Cursor Mode";
  assert.equal(scanTextForForbiddenTerms(canonical, "src/canonical.tsx").length, 0);
});
