#!/usr/bin/env node
import fs from "node:fs";
import path from "node:path";
import { REPO_ROOT } from "./build-env.mjs";

const FORBIDDEN_PATTERNS = [
  { term: "Banglish", regex: /\bbanglish\b/i },
  { term: "transliteration mode", regex: /\btransliteration mode\b/i },
  { term: "script preset", regex: /\bscript preset\b/i },
  { term: "eco mode", regex: /\beco mode\b/i },
  { term: "Avro clone", regex: /\bavro clone\b/i },
  { term: "AI recap", regex: /\bai recap\b/i },
  { term: "app profile", regex: /\bapp profile\b/i },
];

const TARGET_PATHS = [
  path.join(REPO_ROOT, "src"),
  path.join(REPO_ROOT, "src-tauri", "src", "models.rs"),
  path.join(REPO_ROOT, "src-tauri", "src", "dictation_pipeline.rs"),
];

export function scanTextForForbiddenTerms(text, relPath) {
  const hits = [];
  const lines = text.split(/\r?\n/);
  for (let i = 0; i < lines.length; i += 1) {
    for (const { term, regex } of FORBIDDEN_PATTERNS) {
      if (regex.test(lines[i])) {
        hits.push({ file: relPath, line: i + 1, term, text: lines[i].trim() });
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
    } else if (/\.(ts|tsx|rs|html)$/i.test(entry.name)) {
      out.push(full);
    }
  }
  return out;
}

export function runGlossaryCheck() {
  const files = TARGET_PATHS.flatMap(collectFiles);
  const allHits = [];
  for (const file of files) {
    const rel = path.relative(REPO_ROOT, file).replaceAll("\\", "/");
    const content = fs.readFileSync(file, "utf8");
    allHits.push(...scanTextForForbiddenTerms(content, rel));
  }
  return { scanned: files.length, hits: allHits };
}

if (import.meta.url === `file://${process.argv[1].replaceAll("\\", "/")}` || process.argv[1]?.endsWith("check-glossary.mjs")) {
  const { scanned, hits } = runGlossaryCheck();
  if (hits.length > 0) {
    console.error("Glossary guardrail failed (forbidden GLOSSARY.md _Avoid_ terms found):");
    for (const hit of hits) {
      console.error(`  - ${hit.file}:${hit.line} (${hit.term}): ${hit.text}`);
    }
    process.exit(1);
  }
  console.log(`Glossary guardrail OK (${scanned} file(s) scanned).`);
}
